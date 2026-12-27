//! The task list that Claude Code keeps beside a conversation, one small file
//! for each task. Another program writes them, so nothing in them is trusted.
use crate::Todo;
use rustix::fs::{open, Mode, OFlags};
use serde::Deserialize;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

/// Beyond this no list appears, since a part of one says something wrong.
const MAX_FILES: usize = 5000;
const MAX_FILE: u64 = 64 * 1024;
const MAX_TODOS: usize = 200;
const MAX_SUBJECT: usize = 200;

#[derive(Default, PartialEq)]
pub(super) struct Todos {
    pub list: Vec<Todo>,
    /// How many more are done.
    pub done_beyond: usize,
}

#[derive(Deserialize)]
struct Record {
    subject: String,
    status: String,
}

/// The tasks of a conversation. Empty as soon as all of them are done.
pub(super) fn list(session: &str) -> Todos {
    let profile = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    let home = || std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".claude"));
    profile
        .or_else(home)
        .map(|root| read(&root.join("tasks"), session))
        .unwrap_or_default()
}

fn read(root: &Path, session: &str) -> Todos {
    let is_name = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    if session.is_empty() || !session.bytes().all(is_name) {
        return Todos::default();
    }
    let dir = root.join(session);
    let is_own = std::fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir());
    let Some(files) = is_own.then(|| std::fs::read_dir(&dir).ok()).flatten() else {
        return Todos::default();
    };
    let files: Vec<_> = files.take(MAX_FILES + 1).flatten().collect();
    if files.len() > MAX_FILES {
        return Todos::default();
    }
    let mut todos: Vec<_> = files
        .into_iter()
        .filter_map(|file| {
            let name = file.file_name();
            let id = name.to_str()?.strip_suffix(".json")?.parse::<u64>().ok()?;
            Some((id, todo(&file.path())?))
        })
        .collect();
    if todos.iter().all(|(_, todo)| todo.done) {
        return Todos::default();
    }
    // What goes on first, then what is open. Only done ones are left out.
    todos.sort_by_key(|(id, todo)| (todo.done, !todo.started, *id));
    let open = todos.iter().filter(|(_, todo)| !todo.done).count();
    let beyond = todos.len().saturating_sub(open.max(MAX_TODOS));
    todos.truncate(todos.len() - beyond);
    Todos {
        list: todos.into_iter().map(|(_, todo)| todo).collect(),
        done_beyond: beyond,
    }
}

fn todo(path: &Path) -> Option<Todo> {
    // A link or a pipe is no task, and a pipe must not hold up the reader.
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = File::from(open(path, flags, Mode::empty()).ok()?);
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_FILE).read_to_string(&mut text).ok()?;
    let record: Record = serde_json::from_str(&text).ok()?;
    let (started, done) = match record.status.as_str() {
        "pending" => (false, false),
        "in_progress" => (true, false),
        "completed" => (false, true),
        _ => return None,
    };
    let subject = record.subject.split_whitespace().collect::<Vec<_>>();
    let subject: String = subject.join(" ").chars().take(MAX_SUBJECT).collect();
    (!subject.is_empty()).then_some(Todo {
        subject,
        started,
        done,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_are_listed_until_all_are_done() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("a-1");
        std::fs::create_dir(&dir).unwrap();
        let write = |id: &str, status: &str| {
            let text = format!(r#"{{"id":"{id}","subject":"Task\n{id}","status":"{status}"}}"#);
            std::fs::write(dir.join(format!("{id}.json")), text).unwrap();
        };
        let subjects = || {
            let todos = read(root.path(), "a-1").list.into_iter();
            todos.map(|todo| todo.subject).collect::<Vec<_>>()
        };
        write("1", "completed");
        write("2", "pending");
        write("10", "in_progress");
        write("9", "in_progress");
        write("3", "deleted");
        std::fs::write(dir.join("4.json"), "{\"subject\":").unwrap();
        std::fs::write(dir.join(".lock"), "").unwrap();
        std::os::unix::fs::symlink(dir.join("2.json"), dir.join("5.json")).unwrap();
        assert_eq!(subjects(), ["Task 9", "Task 10", "Task 2", "Task 1"]);
        std::os::unix::fs::symlink(&dir, root.path().join("link")).unwrap();
        for other in ["", "..", "a-1/../a-1", "missing", "link"] {
            assert!(read(root.path(), other).list.is_empty(), "{other}");
        }
        for id in 100..350 {
            write(&id.to_string(), "completed");
        }
        let long = read(root.path(), "a-1");
        assert_eq!((long.list.len(), long.done_beyond), (200, 54));
        for id in ["2", "9", "10"] {
            write(id, "completed");
        }
        assert!(subjects().is_empty());
    }
}

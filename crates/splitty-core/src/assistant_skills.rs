//! The skills of the assistant: what the user has written down for it about
//! their own tools. Each one is a folder with a `SKILL.md`, whose head has a
//! name and a description. The assistant knows those of all skills, and reads
//! the rest of one when it needs it. A folder whose name begins with `_` or `.`
//! is left out. Links do not count: what they lead to, such as a project, could
//! tell the assistant something else tomorrow.
use serde::{Deserialize, Serialize};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "SKILL.md";
/// So many of them are read.
pub const MAX_SKILLS: usize = 50;
/// A longer text is none that the assistant could follow while the user waits.
pub const MAX_TEXT: usize = 16 * 1024;
pub const MAX_NAME: usize = 64;
pub const MAX_DESCRIPTION: usize = 1024;

const LINK: &str = "It is a link, and those do not count. Copy it instead";
const EXAMPLE: &str = "_example";
const EXAMPLE_TEXT: &str = "\
---
name: mail
description: Read my mail. When I ask for new messages or what somebody has written.
---
This is an example, and the assistant does not see it: a folder whose name
begins with _ is left out. Copy it, call the copy \"mail\", and write here what
your tool needs.

New messages: `himalaya envelope list`
Read one: `himalaya message read <id>`
Never send or delete anything unless I have said so.
";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    /// Its folder has this name.
    pub name: String,
    /// When the assistant is to use it.
    pub description: String,
    pub text: String,
}

/// A folder that is no skill, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub folder: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skills {
    /// Where they are, whether that exists or not.
    pub folder: String,
    /// The same place without links, where it has another name then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real: Option<String>,
    pub skills: Vec<Skill>,
    #[serde(default)]
    pub problems: Vec<Problem>,
}

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("{0}")]
    Invalid(String),
    #[error("There is a skill of this name already")]
    Exists,
    #[error("The skill was not written: {0}")]
    Io(#[from] io::Error),
}

/// Where the skills are, beside the other settings in this folder.
pub fn folder(config_dir: &Path) -> PathBuf {
    config_dir.join("assistant").join("skills")
}

/// The same place without links, also where the last of it does not exist yet.
fn without_links(folder: &Path) -> Option<PathBuf> {
    let (there, real) = folder
        .ancestors()
        .find_map(|there| Some((there, there.canonicalize().ok()?)))?;
    Some(real.join(folder.strip_prefix(there).ok()?))
}

/// All skills in this folder, by name. One that does not exist has none.
pub fn read(folder: &Path) -> Skills {
    let real = without_links(folder).filter(|real| real != folder);
    let mut found = Skills {
        folder: folder.to_string_lossy().into_owned(),
        real: real.map(|real| real.to_string_lossy().into_owned()),
        ..Skills::default()
    };
    if is_linked(folder) {
        found.problems.push(Problem {
            folder: String::new(),
            reason: LINK.into(),
        });
        return found;
    }
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return found,
        Err(error) => {
            found.problems.push(Problem {
                folder: String::new(),
                reason: format!("The folder cannot be read: {error}"),
            });
            return found;
        }
    };
    let mut folders: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter_map(|path| Some((path.file_name()?.to_string_lossy().into_owned(), path)))
        .filter(|(name, _)| !name.starts_with(['.', '_']))
        .collect();
    folders.sort();
    for (n, (name, path)) in folders.into_iter().enumerate() {
        let skill = match n < MAX_SKILLS {
            true => read_one(&name, &path),
            false => Err(format!("Only the first {MAX_SKILLS} skills count")),
        };
        match skill {
            Ok(skill) => found.skills.push(skill),
            Err(reason) => found.problems.push(Problem {
                folder: name,
                reason,
            }),
        }
    }
    found
}

fn read_one(folder: &str, path: &Path) -> Result<Skill, String> {
    check_name(folder)?;
    let is_link = path.is_symlink();
    let path = path.join(FILE_NAME);
    if is_link || path.is_symlink() {
        return Err(LINK.into());
    }
    let file = match std::fs::metadata(&path) {
        Ok(about) if about.is_file() => std::fs::File::open(&path),
        Ok(_) => return Err(format!("{FILE_NAME} is no file")),
        Err(error) => Err(error),
    };
    let file = file.map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => format!("It has no {FILE_NAME}"),
        _ => format!("{FILE_NAME} cannot be read: {error}"),
    })?;
    // Its head comes on top of the text.
    let limit = MAX_TEXT + 4 * MAX_DESCRIPTION;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{FILE_NAME} cannot be read: {error}"))?;
    if bytes.len() > limit {
        return Err(too_long());
    }
    let content = String::from_utf8(bytes).map_err(|_| format!("{FILE_NAME} is no text"))?;
    parse(folder, &content)
}

fn too_long() -> String {
    format!("The text is longer than {} KiB", MAX_TEXT / 1024)
}

/// The head is that of the skills of coding agents, which can have more in it.
#[derive(Deserialize)]
struct Head {
    #[serde(default)]
    description: Option<String>,
}

fn parse(name: &str, content: &str) -> Result<Skill, String> {
    let content = content.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let no_head = || "It does not begin with a name and a description between two lines of ---";
    let rest = content.strip_prefix("---\n").ok_or_else(no_head)?;
    let (head, text) = match rest.split_once("\n---\n") {
        Some(parts) => parts,
        None => (rest.strip_suffix("\n---").ok_or_else(no_head)?, ""),
    };
    let head: Head = serde_yaml::from_str(head)
        .map_err(|error| format!("Its name and description cannot be read: {error}"))?;
    let words = head.description.unwrap_or_default();
    let description = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let skill = Skill {
        name: name.to_owned(),
        description,
        text: text.trim().to_owned(),
    };
    check(&skill)?;
    Ok(skill)
}

fn check_name(name: &str) -> Result<(), String> {
    let is_plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.');
    let is_name = !name.is_empty() && !name.starts_with(['.', '_']) && name.trim() == name;
    match is_name && name.len() <= MAX_NAME && name.chars().all(is_plain) {
        true => Ok(()),
        false => Err("A name has letters, digits, spaces, - and _, and no more than 64".into()),
    }
}

/// Whether it can be written, and read again after that.
pub fn check(skill: &Skill) -> Result<(), String> {
    check_name(&skill.name)?;
    if skill.description.trim().is_empty() {
        return Err("It has no description that says when to use it".into());
    }
    if skill.description.len() > MAX_DESCRIPTION {
        return Err("Its description is too long".into());
    }
    if skill.text.trim().is_empty() {
        return Err("It has no text below its description".into());
    }
    match skill.text.len() > MAX_TEXT {
        true => Err(too_long()),
        false => Ok(()),
    }
}

/// The folder, with an example where there was none.
pub fn prepare(folder: &Path) -> io::Result<()> {
    if folder.is_dir() {
        return Ok(());
    }
    crate::config::ensure_private_dir(folder)?;
    let example = folder.join(EXAMPLE).join(FILE_NAME);
    crate::config::write_private_file(&example, EXAMPLE_TEXT.as_bytes())
}

/// Write a skill. One of this name is replaced only if the user wants that.
pub fn save(folder: &Path, skill: &Skill, replaces: bool) -> Result<(), SaveError> {
    check(skill).map_err(SaveError::Invalid)?;
    if is_linked(folder) {
        return Err(SaveError::Invalid(LINK.into()));
    }
    crate::config::ensure_private_dir(folder)?;
    // A second service of this user could save the same one.
    crate::config::with_lock(folder, || Ok(save_alone(folder, skill, replaces)))?
}

/// Whether what lies there is somebody else's. The configuration folder itself
/// may be a link, as those have it who keep it in a repository of their own.
fn is_linked(folder: &Path) -> bool {
    folder.is_symlink() || folder.parent().is_some_and(Path::is_symlink)
}

fn save_alone(folder: &Path, skill: &Skill, replaces: bool) -> Result<(), SaveError> {
    let own = folder.join(&skill.name);
    let path = own.join(FILE_NAME);
    if own.is_symlink() || path.is_symlink() {
        return Err(SaveError::Invalid(LINK.into()));
    }
    if !replaces && own.exists() {
        return Err(SaveError::Exists);
    }
    #[derive(Serialize)]
    struct Written<'a> {
        name: &'a str,
        description: &'a str,
    }
    let head = serde_yaml::to_string(&Written {
        name: &skill.name,
        description: skill.description.trim(),
    })
    .map_err(|error| SaveError::Invalid(error.to_string()))?;
    let content = format!("---\n{head}---\n{}\n", skill.text.trim());
    Ok(crate::config::write_private_file(
        &path,
        content.as_bytes(),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(folder: &Path, name: &str, content: &str) {
        std::fs::create_dir_all(folder.join(name)).unwrap();
        std::fs::write(folder.join(name).join(FILE_NAME), content).unwrap();
    }

    #[test]
    fn skills_are_read_with_their_problems() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("skills");
        assert!(read(&folder).skills.is_empty() && read(&folder).problems.is_empty());
        write(
            &folder,
            "mail",
            "---\r\nname: other\r\ndescription: >\r\n  Read\r\n  mail.\r\nallowed-tools: [Bash]\r\n---\r\n\r\nlist: `himalaya`\r\n",
        );
        write(&folder, "bare", "list: himalaya");
        write(&folder, "silent", "---\nname: silent\n---\nlist");
        write(&folder, "empty", "---\ndescription: Empty.\n---");
        let long = format!("---\ndescription: Long.\n---\n{}", "x".repeat(MAX_TEXT + 1));
        write(&folder, "long", &long);
        std::fs::create_dir_all(folder.join("nothing")).unwrap();
        std::fs::create_dir_all(folder.join(".git")).unwrap();
        std::fs::write(folder.join("notes.txt"), "no skill").unwrap();
        let found = read(&folder);
        let mail = Skill {
            name: "mail".into(),
            description: "Read mail.".into(),
            text: "list: `himalaya`".into(),
        };
        assert_eq!(found.skills, [mail]);
        let problems = found.problems.iter().map(|it| it.folder.as_str());
        let expected = ["bare", "empty", "long", "nothing", "silent"];
        assert_eq!(problems.collect::<Vec<_>>(), expected, "{found:?}");
    }

    /// Whoever keeps their settings in a repository of their own has a link there.
    #[cfg(unix)]
    #[test]
    fn a_folder_behind_a_link_is_told_by_both_names() {
        let directory = tempfile::tempdir().unwrap();
        let directory = directory.path().canonicalize().unwrap();
        let (linked, own) = (directory.join("config"), directory.join("dotfiles"));
        std::fs::create_dir(&own).unwrap();
        assert_eq!(read(&folder(&own)).real, None);
        std::os::unix::fs::symlink(&own, &linked).unwrap();
        let real = |folder: &Path| read(folder).real.map(PathBuf::from);
        assert_eq!(real(&folder(&linked)), Some(folder(&own)));
        prepare(&folder(&own)).unwrap();
        assert_eq!(real(&folder(&linked)), Some(folder(&own)));
        // So does one that is written in another way.
        let dotted = directory.join("dotfiles/../config/.");
        assert_eq!(real(&folder(&dotted)), Some(folder(&own)));
    }

    /// A link could lead to a project, which says something else after a pull.
    #[cfg(unix)]
    #[test]
    fn links_lead_to_no_skill_and_are_not_written_through() {
        use std::os::unix::fs::{symlink, PermissionsExt as _};
        let directory = tempfile::tempdir().unwrap();
        let (folder, project) = (
            directory.path().join("skills"),
            directory.path().join("project"),
        );
        let text = "---\ndescription: Mail.\n---\nlist";
        write(&project, "mail", text);
        std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir_all(folder.join("file")).unwrap();
        symlink(project.join("mail"), folder.join("mail")).unwrap();
        let linked = project.join("mail").join(FILE_NAME);
        symlink(&linked, folder.join("file").join(FILE_NAME)).unwrap();
        let found = read(&folder);
        assert!(
            found.skills.is_empty() && found.problems.len() == 2,
            "{found:?}"
        );
        for name in ["mail", "file"] {
            let skill = Skill {
                name: name.into(),
                description: "Other".into(),
                text: "other".into(),
            };
            let refused = save(&folder, &skill, true);
            assert!(matches!(refused, Err(SaveError::Invalid(_))), "{refused:?}");
        }
        assert_eq!(std::fs::read_to_string(linked).unwrap(), text);
        let mode = std::fs::metadata(&project).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        let all = directory.path().join("all");
        symlink(&project, &all).unwrap();
        let skill = Skill {
            name: "new".into(),
            description: "New".into(),
            text: "new".into(),
        };
        // Also one above it.
        let outer = directory.path().join("outer");
        symlink(directory.path(), &outer).unwrap();
        for all in [all, outer.join("skills"), outer.join("none")] {
            assert!(read(&all).skills.is_empty() && read(&all).problems.len() == 1);
            assert!(matches!(
                save(&all, &skill, false),
                Err(SaveError::Invalid(_))
            ));
        }
        assert!(!project.join("new").exists() && !directory.path().join("none").exists());
    }

    #[test]
    fn two_who_write_the_same_skill_make_one() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("skills");
        let saved = std::thread::scope(|scope| {
            let save = |n: usize| {
                let skill = Skill {
                    name: "mail".into(),
                    description: "Mail".into(),
                    text: n.to_string(),
                };
                let folder = &folder;
                scope.spawn(move || save(folder, &skill, false).is_ok())
            };
            let all: Vec<_> = (0..8).map(save).collect();
            let all = all.into_iter().map(|one| one.join().unwrap());
            all.filter(|is_saved| *is_saved).count()
        });
        assert_eq!(saved, 1);
        assert_eq!(read(&folder).skills.len(), 1);
    }

    #[test]
    fn a_new_folder_has_an_example_and_one_that_exists_stays_as_it_is() {
        let directory = tempfile::tempdir().unwrap();
        // That of macOS is behind a link.
        let directory = directory.path().canonicalize().unwrap();
        let folder = directory.join("assistant").join("skills");
        prepare(&folder).unwrap();
        let none = Skills {
            folder: folder.to_string_lossy().into_owned(),
            ..Skills::default()
        };
        assert_eq!(read(&folder), none, "nobody takes the example for a skill");
        std::fs::rename(folder.join(EXAMPLE), folder.join("mail")).unwrap();
        assert_eq!(read(&folder).skills.len(), 1);
        prepare(&folder).unwrap();
        assert!(!folder.join(EXAMPLE).exists());
    }

    #[test]
    fn a_saved_skill_is_read_as_it_was_and_replaces_none_by_itself() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("skills");
        let mut skill = Skill {
            name: "mail".into(),
            description: "When they say: \"new mail\" # or so".into(),
            text: "---\nlist".into(),
        };
        save(&folder, &skill, false).unwrap();
        assert_eq!(read(&folder).skills, [skill.clone()]);
        skill.text = "read".into();
        let again = save(&folder, &skill, false);
        assert!(matches!(again, Err(SaveError::Exists)), "{again:?}");
        save(&folder, &skill, true).unwrap();
        assert_eq!(read(&folder).skills, [skill.clone()]);
        for name in ["", "..", "../x", "a/b", "a\\b", ".a", "_a", " mail", "a\nb"] {
            skill.name = name.into();
            let refused = save(&folder, &skill, true);
            assert!(matches!(refused, Err(SaveError::Invalid(_))), "{name:?}");
        }
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        // Beside it is what two services take turns with.
        let names = std::fs::read_dir(directory.path()).unwrap();
        let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["skills", "skills.lock"]);
    }
}

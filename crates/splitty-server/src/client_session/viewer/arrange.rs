//! `viewer.files`: move, rename and create entries of a folder that a pane
//! shows, as the user has asked in its window. Nothing that is there is
//! replaced, and nothing is deleted.
use super::{viewer_path_is_valid, write::code_of, Answer, Code, ViewerSource, MAX_REQUEST_ID};
use serde::Deserialize;
use serde_json::Value;
use splitty_core::protocol::entries::{split, Action, Outcome, Refused, Step};
use splitty_core::protocol::folders::child;
use splitty_core::protocol::rename::rename_new;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

#[derive(Debug)]
pub(super) struct Request {
    pub(super) request_id: String,
    pub(super) pane_id: String,
    action: Action,
}

impl Request {
    /// The request, or the `requestId` to answer `invalid` with.
    pub(super) fn parse(value: &Value) -> Result<Self, String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Incoming {
            request_id: String,
            pane_id: String,
            action: Action,
        }
        match Incoming::deserialize(value) {
            Ok(it) if it.request_id.len() <= MAX_REQUEST_ID && it.action.is_valid() => Ok(Self {
                request_id: it.request_id,
                pane_id: it.pane_id,
                action: it.action,
            }),
            _ => Err(value["requestId"]
                .as_str()
                .filter(|id| id.len() <= MAX_REQUEST_ID)
                .unwrap_or_default()
                .to_owned()),
        }
    }

    /// Blocking: call it off the runtime's workers.
    pub(super) fn answer(&self, source: &ViewerSource) -> Answer {
        match source {
            ViewerSource::File { path, more } if more.is_empty() && viewer_path_is_valid(path) => {
                match Path::new(path).is_dir() {
                    true => Answer::Arranged(carry_out(&self.action)),
                    false => Answer::Failed(Code::NotAFile),
                }
            }
            _ => Answer::Failed(Code::Invalid),
        }
    }
}

fn carry_out(action: &Action) -> Outcome<Code> {
    let mut all = Outcome::default();
    let mut note = |from: Option<&str>, to: Option<String>, result: Result<(), Code>| {
        let named = || from.map(str::to_owned).or_else(|| to.clone());
        match (result, &to) {
            (Ok(()), Some(to)) => all.done.push(Step {
                from: from.map(str::to_owned),
                to: to.clone(),
            }),
            (result, _) => all.failed.push(Refused {
                path: named().unwrap_or_default(),
                code: result.err().unwrap_or(Code::Invalid),
            }),
        }
    };
    match action {
        Action::Move { entries, directory } => {
            for from in entries {
                let to = split(from).and_then(|(_, name)| child(directory, name));
                let moved = to.as_deref().map_or(Err(Code::Invalid), |to| {
                    if is_within(Path::new(directory), Path::new(from)) {
                        return Err(Code::Invalid);
                    }
                    give_name(from, to)
                });
                note(Some(from), to, moved);
            }
        }
        Action::Rename { path, name } => {
            let to = split(path).and_then(|(folder, _)| child(folder, name));
            let renamed = to
                .as_deref()
                .map_or(Err(Code::Invalid), |to| give_name(path, to));
            note(Some(path), to, renamed);
        }
        Action::CreateFolder {
            directory,
            name,
            existing,
        } => {
            let to = child(directory, name);
            let made = to
                .as_deref()
                .map_or(Err(Code::Invalid), |to| create(Path::new(to), *existing));
            note(None, to, made);
        }
    }
    all
}

/// Whether `folder` is the real folder `entry` or lies in it.
fn is_within(folder: &Path, entry: &Path) -> bool {
    let is_folder = fs::symlink_metadata(entry).is_ok_and(|entry| entry.is_dir());
    let real = || {
        let (folder, entry) = (
            fs::canonicalize(folder).ok()?,
            fs::canonicalize(entry).ok()?,
        );
        Some(folder.starts_with(entry))
    };
    is_folder && real() == Some(true)
}

fn give_name(from: &str, to: &str) -> Result<(), Code> {
    let (from, to) = (Path::new(from), Path::new(to));
    let renamed = rename_new(from, to).or_else(|error| {
        // Where case does not count, the entry itself has the other name.
        if error.kind() == ErrorKind::AlreadyExists && differs_in_case_only(from, to) {
            return fs::rename(from, to);
        }
        Err(error)
    });
    renamed.map_err(|error| code_of(&error))
}

#[cfg(unix)]
fn differs_in_case_only(from: &Path, to: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let lower = |path: &Path| path.as_os_str().to_string_lossy().to_lowercase();
    let entry = |path: &Path| {
        let entry = fs::symlink_metadata(path).ok()?;
        Some((entry.dev(), entry.ino()))
    };
    let is_same = lower(from) == lower(to) && entry(from).is_some() && entry(from) == entry(to);
    // A file can have both names where case counts.
    let has_both = || {
        let mut names = fs::read_dir(to.parent()?).ok()?.flatten();
        Some(names.any(|other| Some(other.file_name().as_os_str()) == to.file_name()))
    };
    from != to && is_same && has_both() == Some(false)
}

#[cfg(not(unix))]
fn differs_in_case_only(_: &Path, _: &Path) -> bool {
    false
}

fn create(folder: &Path, existing: bool) -> Result<(), Code> {
    match fs::create_dir(folder) {
        Err(error) if existing && error.kind() == ErrorKind::AlreadyExists && folder.is_dir() => {
            Ok(())
        }
        result => result.map_err(|error| code_of(&error)),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn refused(outcome: &Outcome<Code>) -> Vec<(&str, Code)> {
        let failed = outcome.failed.iter();
        failed.map(|it| (it.path.as_str(), it.code)).collect()
    }

    #[test]
    fn entries_move_one_by_one_and_replace_nothing() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let at = |name: &str| root.join(name).to_str().unwrap().to_owned();
        for folder in ["docs", "src/inner"] {
            fs::create_dir_all(at(folder)).unwrap();
        }
        for (name, text) in [("a", "a"), ("b", "b"), ("docs/b", "kept")] {
            fs::write(at(name), text).unwrap();
        }
        symlink("src", at("link")).unwrap();
        let moved = carry_out(&Action::Move {
            entries: ["a", "b", "link", "gone", "docs"].map(at).to_vec(),
            directory: at("docs"),
        });
        let done: Vec<_> = moved.done.iter().map(|step| step.to.as_str()).collect();
        assert_eq!(done, [at("docs/a"), at("docs/link")]);
        assert_eq!(moved.done[0].from, Some(at("a")));
        let (b, gone, docs) = (at("b"), at("gone"), at("docs"));
        assert_eq!(
            refused(&moved),
            [
                (b.as_str(), Code::Exists),
                (gone.as_str(), Code::NotFound),
                (docs.as_str(), Code::Invalid)
            ]
        );
        assert_eq!(fs::read_to_string(at("docs/b")).unwrap(), "kept");
        assert_eq!(fs::read_to_string(at("b")).unwrap(), "b");
        assert!(Path::new(&at("docs/link")).is_symlink());

        // A folder does not go below itself, also not by way of a link.
        symlink("src/inner", at("way")).unwrap();
        for directory in ["src/inner", "way"] {
            let inside = carry_out(&Action::Move {
                entries: vec![at("src")],
                directory: at(directory),
            });
            assert_eq!(refused(&inside), [(at("src").as_str(), Code::Invalid)]);
        }
        assert!(Path::new(&at("src/inner")).is_dir());
    }

    #[test]
    fn a_new_name_and_a_new_folder_take_no_others_place() {
        let root = tempfile::tempdir().unwrap();
        let at = |name: &str| root.path().join(name).to_str().unwrap().to_owned();
        fs::write(at("a"), "a").unwrap();
        fs::write(at("b"), "b").unwrap();
        let rename = |path: &str, name: &str| {
            carry_out(&Action::Rename {
                path: at(path),
                name: name.into(),
            })
        };
        assert_eq!(
            refused(&rename("a", "b")),
            [(at("a").as_str(), Code::Exists)]
        );
        assert_eq!(rename("a", "A").done[0].to, at("A"));
        assert_eq!(fs::read_to_string(at("A")).unwrap(), "a");
        // Where case counts, a file can have both names already.
        if fs::hard_link(at("b"), at("B")).is_ok() {
            assert_eq!(
                refused(&rename("b", "B")),
                [(at("b").as_str(), Code::Exists)]
            );
            fs::remove_file(at("B")).unwrap();
        }

        let create = |name: &str, existing| {
            carry_out(&Action::CreateFolder {
                directory: at(""),
                name: name.into(),
                existing,
            })
        };
        let made = create("new", false);
        assert_eq!((made.done[0].from.clone(), made.failed.len()), (None, 0));
        assert_eq!(create("new", false).failed[0].code, Code::Exists);
        assert_eq!(create("new", true).done.len(), 1);
        assert_eq!(create("b", true).failed[0].code, Code::Exists);
    }
}

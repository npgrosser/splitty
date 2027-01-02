//! What differs from the last commit, or from where the branch left another
//! one: one file as a patch, or the changed files below a folder. Paths are
//! relative and use the service's syntax; a client only joins them after
//! checking every component.
use super::folders::{child, Browse, Entry, Kind, MAX_NAMES};
use crate::mux::diff::{branch_name_is_valid, Standing};
use crate::mux::viewer_path_is_valid;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// The most changed files one answer names.
pub const MAX_CHANGES: usize = 2048;

/// The `changes` part of a `viewer.read`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    /// The version of the file the reader shows. The answer describes that
    /// version or fails with `changed`. A deleted file has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_version: Option<String>,
    /// Begin where the branch left another one, not at the last commit. Behind
    /// `branch-changes-v1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Fork>,
}

/// Where the branch left the one that `base` names, or without it the nearest
/// main branch, as in a comparison with `branch`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(deny_unknown_fields)]
pub struct Fork {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

impl Fork {
    pub fn is_valid(&self) -> bool {
        self.base.as_deref().is_none_or(branch_name_is_valid)
    }
}

/// A file in the working tree against the commit that the changes begin with.
/// Commits since then, staged and unstaged changes count alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// As in that commit, or ignored by the repository.
    Unchanged,
    Modified,
    /// Not in that commit, whether or not it is staged.
    New,
    Deleted,
    /// A merge has left it with conflicts.
    Conflicted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub status: Status,
    /// A unified patch of this file alone, unless it is unchanged or new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    /// Relative to the folder asked for. A repository inside this one that it
    /// does not track is named as a folder, with a slash at its end.
    pub path: String,
    pub status: Status,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderChanges {
    pub entries: Vec<Changed>,
    pub incomplete: bool,
    /// What these entries compare with. `since` is absent where that is the last
    /// commit.
    #[serde(flatten)]
    pub standing: Standing,
}

/// How an entry of a folder is marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Is(Status),
    /// A folder with changed files somewhere below it.
    Holds,
}

/// The folder and the name of a changed path below `directory`.
pub fn locate(directory: &str, path: &str) -> Option<Browse> {
    let path = path.strip_suffix('/').unwrap_or(path);
    let (folder, name) = match path.rsplit_once('/') {
        Some((parents, name)) => {
            if parents.split('/').any(|part| child("/", part).is_none()) {
                return None;
            }
            let folder = format!("{}/{parents}", directory.trim_end_matches('/'));
            (folder, name)
        }
        None => (directory.to_owned(), path),
    };
    child(&folder, name)?;
    Some(Browse {
        directory: folder,
        name: Some(name.to_owned()),
    })
}

impl FolderChanges {
    pub fn valid_for(&self, directory: &str) -> bool {
        let mut paths = HashSet::new();
        self.standing.is_valid()
            && self.entries.len() <= MAX_CHANGES
            && self.entries.iter().map(|e| e.path.len()).sum::<usize>() <= MAX_NAMES
            && viewer_path_is_valid(directory)
            && self.entries.iter().all(|entry| {
                entry.status != Status::Unchanged
                    && paths.insert(entry.path.as_str())
                    && locate(directory, &entry.path).is_some()
            })
    }

    /// The marks of the folder's direct entries, by name.
    pub fn marks(&self) -> HashMap<String, Mark> {
        let mut marks = HashMap::new();
        for entry in &self.entries {
            match entry.path.split_once('/') {
                Some((folder, below)) if !below.is_empty() => {
                    marks.entry(folder.to_owned()).or_insert(Mark::Holds);
                }
                Some((name, _)) => {
                    marks.insert(name.to_owned(), Mark::Is(entry.status));
                }
                None => {
                    marks.insert(entry.path.clone(), Mark::Is(entry.status));
                }
            }
        }
        marks
    }

    /// The changed files as rows of a folder, named by their relative path.
    pub fn rows(&self) -> Vec<Entry> {
        self.entries
            .iter()
            .map(|entry| {
                let folder = entry.path.strip_suffix('/');
                Entry {
                    name: folder.unwrap_or(&entry.path).to_owned(),
                    kind: if folder.is_some() {
                        Kind::Folder
                    } else {
                        Kind::File
                    },
                    size: 0,
                    link: false,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(entries: &[(&str, Status)]) -> FolderChanges {
        FolderChanges {
            entries: entries
                .iter()
                .map(|(path, status)| Changed {
                    path: (*path).into(),
                    status: *status,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_changed_path_is_joined_component_by_component() {
        let found = locate("/repo/", "src/deep/a b.rs").unwrap();
        assert_eq!(found.directory, "/repo/src/deep");
        assert_eq!(found.name.as_deref(), Some("a b.rs"));
        assert_eq!(locate("/", "top").unwrap().path().as_deref(), Some("/top"));
        assert_eq!(
            locate("/repo", "nested/").unwrap().path().as_deref(),
            Some("/repo/nested")
        );
        for path in [
            "",
            "/",
            "/etc/passwd",
            "../x",
            "a/../x",
            "a//b",
            "a/./b",
            "a/b//",
            "a/b\nc",
        ] {
            assert!(locate("/repo", path).is_none(), "{path:?}");
            assert!(!changes(&[(path, Status::New)]).valid_for("/repo"));
        }
    }

    #[test]
    fn direct_entries_are_marked_by_themselves_or_by_what_they_hold() {
        let list = changes(&[
            ("a", Status::Modified),
            ("src/b", Status::Deleted),
            ("src/deep/c", Status::New),
            ("nested/", Status::New),
        ]);
        assert!(list.valid_for("/repo"));
        let marks = list.marks();
        assert_eq!(marks["a"], Mark::Is(Status::Modified));
        assert_eq!(marks["src"], Mark::Holds);
        assert_eq!(marks["nested"], Mark::Is(Status::New));
        assert_eq!(marks.len(), 3);
        let rows = list.rows();
        assert_eq!(rows[2].name, "src/deep/c");
        assert_eq!(
            (rows[3].name.as_str(), rows[3].kind),
            ("nested", Kind::Folder)
        );
        assert!(!changes(&[("a", Status::New), ("a", Status::New)]).valid_for("/repo"));
        assert!(!changes(&[("a", Status::Unchanged)]).valid_for("/repo"));
    }

    /// viewer-panes, Changes Since The Last Commit: what an earlier version
    /// answers and what it can read.
    #[test]
    fn answers_say_what_they_compare_with_beside_the_entries() {
        let mut list = changes(&[("a", Status::Modified)]);
        let plain = serde_json::json!({"entries": [{"path": "a", "status": "modified"}],
            "incomplete": false});
        assert_eq!(serde_json::to_value(&list).unwrap(), plain);
        assert_eq!(
            serde_json::from_value::<FolderChanges>(plain).unwrap(),
            list
        );
        list.standing.branch = Some("fix/login".into());
        assert!(list.valid_for("/repo"));
        assert_eq!(serde_json::to_value(&list).unwrap()["branch"], "fix/login");
        list.standing.branch = Some("fix\u{202e}".into());
        assert!(!list.valid_for("/repo"));

        let request = Request {
            since: Some(Fork::default()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            serde_json::json!({"since": {}})
        );
        assert_eq!(
            serde_json::to_value(Request::default()).unwrap(),
            serde_json::json!({})
        );
    }
}

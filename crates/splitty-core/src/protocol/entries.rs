//! What a window asks to be done with the entries of a shown folder
//! (`viewer.files`), and what has become of each. Paths use the service's
//! syntax, as in `folders`.
use super::folders::child;
use crate::mux::viewer_path_is_valid;
use serde::{Deserialize, Serialize};

/// The most entries of one move.
pub const MAX_MOVED: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Action {
    /// Put these entries into a folder, under the names that they have.
    Move {
        entries: Vec<String>,
        directory: String,
    },
    Rename {
        path: String,
        name: String,
    },
    CreateFolder {
        directory: String,
        name: String,
        /// A folder that is there already is fine.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        existing: bool,
    },
}

/// The folder of an entry and its name; none for the root.
pub fn split(path: &str) -> Option<(&str, &str)> {
    if !viewer_path_is_valid(path) {
        return None;
    }
    let (folder, name) = path.trim_end_matches('/').rsplit_once('/')?;
    let folder = if folder.is_empty() { "/" } else { folder };
    (!name.is_empty()).then_some((folder, name))
}

impl Action {
    /// Every path is absolute, and every new name a single one that a listing
    /// would show.
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Move { entries, directory } => {
                (1..=MAX_MOVED).contains(&entries.len())
                    && viewer_path_is_valid(directory)
                    && entries.iter().all(|path| split(path).is_some())
            }
            Self::Rename { path, name } => {
                split(path).is_some_and(|(folder, _)| child(folder, name).is_some())
            }
            Self::CreateFolder {
                directory, name, ..
            } => child(directory, name).is_some(),
        }
    }
}

/// An entry and where it is now. One that is new comes from nowhere.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub to: String,
}

/// An entry that stayed as it was, with a code of `viewer.failed`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused<Code = String> {
    pub path: String,
    pub code: Code,
}

/// What has happened. After a refusal the others are moved all the same.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome<Code = String> {
    pub done: Vec<Step>,
    pub failed: Vec<Refused<Code>>,
}

impl<Code> Default for Outcome<Code> {
    fn default() -> Self {
        Self {
            done: Vec::new(),
            failed: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parsed(value: serde_json::Value) -> Option<Action> {
        serde_json::from_value::<Action>(value)
            .ok()
            .filter(Action::is_valid)
    }

    #[test]
    fn an_action_names_entries_by_absolute_paths_and_plain_names() {
        for valid in [
            json!({"move": {"entries": ["/w/a b", "/c"], "directory": "/"}}),
            json!({"rename": {"path": "/w/a", "name": ".env"}}),
            json!({"rename": {"path": "/a/", "name": "b"}}),
            json!({"createFolder": {"directory": "/w", "name": "new"}}),
            json!({"createFolder": {"directory": "/w", "name": "new", "existing": true}}),
        ] {
            assert!(parsed(valid.clone()).is_some(), "{valid}");
        }
        let many = vec!["/w/a"; MAX_MOVED + 1];
        for invalid in [
            json!({"move": {"entries": [], "directory": "/w"}}),
            json!({"move": {"entries": many, "directory": "/w"}}),
            json!({"move": {"entries": ["/"], "directory": "/w"}}),
            json!({"move": {"entries": ["a"], "directory": "/w"}}),
            json!({"move": {"entries": ["/w/../a"], "directory": "/w"}}),
            json!({"move": {"entries": ["/w/a"], "directory": "w"}}),
            json!({"rename": {"path": "/w/a", "name": "x/b"}}),
            json!({"rename": {"path": "/w/a", "name": ".."}}),
            json!({"rename": {"path": "/w/a", "name": ""}}),
            json!({"rename": {"path": "/w/a", "name": "a\u{202e}b"}}),
            json!({"rename": {"path": "/", "name": "b"}}),
            json!({"createFolder": {"directory": "/w", "name": "a\nb"}}),
            json!({"rename": {"path": "/w/a", "name": "b"},
                "createFolder": {"directory": "/w", "name": "c"}}),
            json!({"delete": {"path": "/w/a"}}),
            json!({}),
        ] {
            assert!(parsed(invalid.clone()).is_none(), "{invalid}");
        }
    }

    #[test]
    fn an_entry_is_split_into_its_folder_and_name() {
        assert_eq!(split("/w/a/b"), Some(("/w/a", "b")));
        assert_eq!(split("/a"), Some(("/", "a")));
        assert_eq!(split("/"), None);
        assert_eq!(split("a"), None);
    }
}

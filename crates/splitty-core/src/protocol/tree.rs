//! All that is below a folder, for a copy of it on another machine.
use super::changes::locate;
use super::folders::{Browse, Kind};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// The most files and folders of one answer.
pub const MAX_ENTRIES: usize = 20_000;
/// The most bytes of their paths. With the fields around them that stays
/// below the limit of a document.
pub const MAX_PATHS: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Relative to the folder asked for, in the service's syntax.
    pub path: String,
    /// A folder or a regular file.
    pub kind: Kind,
    /// In bytes; zero for a folder.
    pub size: u64,
    /// The version of a file, for an upload that is to replace it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tree {
    /// A folder comes before what it holds.
    pub entries: Vec<Entry>,
    /// Links, special files, folders that cannot be read and names that a
    /// listing would not show.
    pub left_out: u64,
    /// There is more than one answer holds.
    pub incomplete: bool,
}

impl Tree {
    /// Whether every path can be joined to `directory`, no two are the same,
    /// and each follows the folder that holds it.
    pub fn valid_for(&self, directory: &str) -> bool {
        let mut seen = HashSet::new();
        let mut folders = HashSet::new();
        self.entries.len() <= MAX_ENTRIES
            && self.entries.iter().map(|e| e.path.len()).sum::<usize>() <= MAX_PATHS
            && self.entries.iter().all(|entry| {
                let parent = entry.path.rsplit_once('/').map(|(parent, _)| parent);
                let is_placed = parent.is_none_or(|parent| folders.contains(parent));
                if entry.kind == Kind::Folder {
                    folders.insert(entry.path.as_str());
                }
                is_placed
                    && entry.kind != Kind::Other
                    && entry.version.as_ref().is_none_or(|it| it.len() <= 128)
                    && !entry.path.ends_with('/')
                    && seen.insert(entry.path.as_str())
                    && locate(directory, &entry.path).is_some()
            })
    }

    /// The bytes of all files.
    pub fn size(&self) -> u64 {
        self.entries.iter().map(|entry| entry.size).sum()
    }

    /// What a read of this entry names.
    pub fn target(directory: &str, entry: &Entry) -> Option<Browse> {
        locate(directory, &entry.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(entries: &[(&str, Kind)]) -> Tree {
        let entry = |(path, kind): &(&str, Kind)| Entry {
            path: (*path).into(),
            kind: *kind,
            size: 1,
            version: None,
        };
        Tree {
            entries: entries.iter().map(entry).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_tree_of_a_host_stays_below_its_folder() {
        use Kind::{File, Folder, Other};
        let whole = tree(&[("a", Folder), ("a/b c", Folder), ("a/b c/.d", File)]);
        assert!(whole.valid_for("/w"));
        let target = Tree::target("/w", &whole.entries[2]).unwrap();
        assert_eq!(target.path().as_deref(), Some("/w/a/b c/.d"));
        for bad in [
            tree(&[("../a", File)]),
            tree(&[("/a", File)]),
            tree(&[("a", File), ("a", File)]),
            tree(&[("a/b", File)]),
            tree(&[("a", File), ("a/b", File)]),
            tree(&[("a/", Folder)]),
            tree(&[("a", Other)]),
            tree(&[("", File)]),
            tree(&[("a\nb", File)]),
        ] {
            assert!(!bad.valid_for("/w"), "{bad:?}");
        }
    }
}

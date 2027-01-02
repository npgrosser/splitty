//! Optional folder reads inside a single-file viewer. Paths use the service's
//! syntax on every platform, including a Windows client of a Linux service.
use crate::mux::viewer_path_is_valid;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_STREAM_BYTES: u64 = (1 << 53) - 1;
pub const MAX_ENTRIES: usize = 2048;
/// Leave room in one chunk for JSON fields and escaping double quotes.
pub const MAX_NAMES: usize = 384 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Browse {
    pub directory: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Browse {
    pub fn path(&self) -> Option<String> {
        if !viewer_path_is_valid(&self.directory) {
            return None;
        }
        match &self.name {
            Some(name) => child(&self.directory, name),
            None => Some(self.directory.clone()),
        }
    }
}

/// `f-<size>-<mtime ns>-<inode>`: the version of a file as reads name it.
pub fn file_version(metadata: &std::fs::Metadata) -> String {
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(metadata);
    #[cfg(not(unix))]
    let inode = 0_u64;
    format!("f-{}-{modified}-{inode}", metadata.len())
}

/// A listing supplies a basename only. Never let a peer append a second
/// component, even if the resulting path would pass an absolute path check.
pub fn child(directory: &str, name: &str) -> Option<String> {
    if !viewer_path_is_valid(directory)
        || name.is_empty()
        || name.contains('/')
        || name.len() > 4096
    {
        return None;
    }
    let path = format!("{}/{}", directory.trim_end_matches('/'), name);
    viewer_path_is_valid(&path).then_some(path)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Folder,
    File,
    Other,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub link: bool,
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub incomplete: bool,
    /// The home folder of the account that the service runs as, without links.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
}

impl Listing {
    pub fn valid_for(&self, directory: &str) -> bool {
        let mut names = HashSet::new();
        self.entries.len() <= MAX_ENTRIES
            && self.entries.iter().map(|e| e.name.len()).sum::<usize>() <= MAX_NAMES
            && viewer_path_is_valid(directory)
            && self.home.as_deref().is_none_or(viewer_path_is_valid)
            && self
                .entries
                .iter()
                .all(|e| names.insert(e.name.as_str()) && child(directory, &e.name).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_single_safe_component_is_joined_to_a_service_directory() {
        assert_eq!(child("/", ".env").as_deref(), Some("/.env"));
        assert_eq!(
            child("/p/", "résumé a.txt").as_deref(),
            Some("/p/résumé a.txt")
        );
        assert!(child("", "file").is_none());
        for name in [
            "",
            "/",
            "../other",
            ".",
            "..",
            "a/b",
            r"a\b",
            "a\nb",
            "a\u{202e}b",
        ] {
            assert!(child("/dir", name).is_none());
        }
    }

    #[test]
    fn listings_reject_repeated_unsafe_or_too_many_names() {
        let entry = |name| Entry {
            name,
            kind: Kind::File,
            size: 0,
            link: false,
        };
        let mut list = Listing {
            entries: vec![entry("file".into())],
            incomplete: true,
            home: None,
        };
        assert!(list.valid_for("/p"));
        // A service from before this says nothing of a home.
        let json = serde_json::to_string(&list).unwrap();
        assert!(!json.contains("home"), "{json}");
        let read: Listing = serde_json::from_str(&json).unwrap();
        assert_eq!(read.home, None);
        for (home, is_valid) in [("/home/me", true), ("home", false), ("/a\nb", false)] {
            list.home = Some(home.into());
            assert_eq!(list.valid_for("/p"), is_valid, "{home:?}");
        }
        list.home = None;
        list.entries.push(entry("file".into()));
        assert!(!list.valid_for("/p"));
        list.entries[1].name = "../file".into();
        assert!(!list.valid_for("/p"));
        list.entries = (0..=MAX_ENTRIES).map(|i| entry(i.to_string())).collect();
        assert!(!list.valid_for("/p"));
        list.entries = (0..MAX_ENTRIES)
            .map(|i| entry(format!("{i:0200}")))
            .collect();
        assert!(!list.valid_for("/p"));
    }
}

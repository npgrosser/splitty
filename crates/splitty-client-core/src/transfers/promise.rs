//! Entries of the other machine that another program takes, such as the file
//! manager in which a drag ends: which there are, under names that this computer
//! accepts, and their parts. Nothing is read before something has taken them.
use super::{local::local_name, Link, Wanted};
use crate::document::{Browse, DOWNLOAD_BYTES};
use splitty_core::protocol::folders::Kind;
use splitty_core::protocol::rename::numbered;
use splitty_core::protocol::tree::Tree;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// An entry as it is to be called here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Promised {
    /// Relative, with `/` between the names.
    pub path: String,
    pub is_folder: bool,
    pub size: u64,
}

pub struct Promise {
    link: Link,
    wanted: Vec<Wanted>,
    /// The files in the order of `entries`, none for a folder.
    files: Mutex<Vec<Option<Arc<Source>>>>,
}

/// A file in the version that is promised.
struct Source {
    from: Browse,
    size: usize,
    version: String,
}

/// The names that each folder has here. Two that differ only in case are one
/// on most systems.
#[derive(Default)]
struct Names(HashMap<String, HashSet<String>>);

impl Names {
    /// The path of a new entry in `folder`, which the other machine calls `name`.
    fn take(&mut self, folder: &str, name: &str, is_folder: bool) -> Option<String> {
        let wanted = local_name(name)?;
        let taken = self.0.entry(folder.to_owned()).or_default();
        let name = (1..=taken.len() as u32 + 1)
            .map(|number| match number {
                1 => wanted.clone(),
                number => numbered(&wanted, number, is_folder),
            })
            .find(|name| !taken.contains(&name.to_lowercase()))?;
        taken.insert(name.to_lowercase());
        Some(match folder {
            "" => name,
            folder => format!("{folder}/{name}"),
        })
    }
}

impl Promise {
    pub fn new(link: Link, wanted: Vec<Wanted>) -> Self {
        Self {
            link,
            wanted,
            files: Mutex::default(),
        }
    }

    fn roots(&self, names: &mut Names) -> Result<Vec<Promised>, String> {
        let roots = self.wanted.iter().map(|entry| {
            Some(Promised {
                path: names.take("", &entry.name, entry.is_folder)?,
                is_folder: entry.is_folder,
                size: if entry.is_folder { 0 } else { entry.size },
            })
        });
        roots
            .collect::<Option<_>>()
            .ok_or_else(|| "invalid".to_owned())
    }

    /// What was dragged, without what is below its folders. Asks nobody.
    pub fn items(&self) -> Vec<Promised> {
        self.roots(&mut Names::default()).unwrap_or_default()
    }

    /// The same in the same order, each folder followed by all below it, and how
    /// many links and special files are left out.
    pub async fn entries(&self) -> Result<(Vec<Promised>, u64), String> {
        let mut names = Names::default();
        let (mut all, mut files, mut left_out) = (Vec::new(), Vec::new(), 0);
        for (entry, mut root) in self.wanted.iter().zip(self.roots(&mut names)?) {
            let from = Browse {
                directory: entry.directory.clone(),
                name: Some(entry.name.clone()),
            };
            if !entry.is_folder {
                // The listing can be older than the file.
                let (size, part) = self.link.part(&from, 0, None, 0).await?;
                root.size = size as u64;
                all.push(root);
                files.push(Some(Arc::new(Source {
                    from,
                    size,
                    version: part.version().to_owned(),
                })));
                continue;
            }
            let path = from.path().ok_or("invalid")?;
            let tree = self.link.tree(&path).await?;
            if tree.incomplete {
                return Err("incomplete".into());
            }
            left_out += tree.left_out;
            let mut here = HashMap::from([("", root.path.clone())]);
            all.push(root);
            files.push(None);
            for entry in &tree.entries {
                let (parent, name) = entry.path.rsplit_once('/').unwrap_or(("", &entry.path));
                let within = here.get(parent).ok_or("invalid")?;
                let is_folder = entry.kind == Kind::Folder;
                let named = names.take(within, name, is_folder).ok_or("invalid")?;
                files.push(match is_folder {
                    true => {
                        here.insert(&entry.path, named.clone());
                        None
                    }
                    false => Some(Arc::new(Source {
                        from: Tree::target(&path, entry).ok_or("invalid")?,
                        size: usize::try_from(entry.size).map_err(|_| "too_large")?,
                        version: entry.version.clone().ok_or("invalid")?,
                    })),
                });
                all.push(Promised {
                    path: named,
                    is_folder,
                    size: entry.size,
                });
            }
        }
        if all.iter().any(|entry| entry.size > DOWNLOAD_BYTES) {
            return Err("too_large".into());
        }
        *self.files.lock().expect("promised files") = files;
        Ok((all, left_out))
    }

    /// Up to `length` bytes of a file from `offset`, fewer at its end. `entry`
    /// is its place among the `entries`, which have to be known by then. A file
    /// that has changed since fails.
    pub async fn read(&self, entry: usize, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        let file = {
            let files = self.files.lock().expect("promised files");
            files.get(entry).cloned().flatten().ok_or("invalid")?
        };
        let offset = usize::try_from(offset).map_err(|_| "too_large")?;
        if offset >= file.size || length == 0 {
            return Ok(Vec::new());
        }
        let known = Some((file.size, file.version.clone()));
        let (_, part) = self.link.part(&file.from, offset, known, length).await?;
        Ok(part.bytes().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_told_apart_in_each_folder() {
        let mut names = Names::default();
        for (folder, name, is_folder, expected) in [
            ("", "a.txt", false, "a.txt"),
            ("", "A.txt", false, "A (2).txt"),
            ("", "a.TXT", false, "a (3).TXT"),
            ("", "a (2).txt", false, "a (2) (2).txt"),
            ("", "docs", true, "docs"),
            ("docs", "a.txt", false, "docs/a.txt"),
            ("docs", "DOCS", true, "docs/DOCS"),
            ("", "Docs", true, "Docs (2)"),
        ] {
            let named = names.take(folder, name, is_folder);
            assert_eq!(named.as_deref(), Some(expected));
        }
        assert_eq!(names.take("", "..", true), None);
    }
}

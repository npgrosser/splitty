//! Writes promised files, for a system that names the place instead of reading
//! them itself.
use super::Promised;
use std::{
    fs::{self, File, Metadata},
    io::{self, Write as _},
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// A file or folder that was made here.
struct Made {
    path: PathBuf,
    is_folder: bool,
    identity: Identity,
}

/// Tells it from another one that has its path by now. A system gives the number
/// of what was deleted to something new.
#[derive(PartialEq, Eq)]
struct Identity {
    device: u64,
    number: u64,
    created: Option<SystemTime>,
}

impl From<Metadata> for Identity {
    fn from(about: Metadata) -> Self {
        Self {
            device: about.dev(),
            number: about.ino(),
            created: about.created().ok(),
        }
    }
}

impl Made {
    /// Leaves what others have put in its place, or into a folder.
    fn remove(&self) {
        let there = fs::symlink_metadata(&self.path).map(Identity::from);
        if there.is_ok_and(|there| there == self.identity) {
            let _ = if self.is_folder {
                fs::remove_dir(&self.path)
            } else {
                fs::remove_file(&self.path)
            };
        }
    }
}

impl Promised {
    /// Writes a dragged item to `to`, a folder with all below it. Replaces
    /// nothing, and takes back what it has made when it fails.
    pub(super) fn write(&self, item: usize, to: &Path) -> Result<(), String> {
        let item = self.items.get(item).ok_or("There is no such item.")?;
        let mut made = Vec::new();
        let written = self.write_below(&item.path, to, &mut made);
        if written.is_err() {
            made.iter().rev().for_each(Made::remove);
        }
        written
    }

    fn write_below(&self, item: &str, to: &Path, made: &mut Vec<Made>) -> Result<(), String> {
        for (place, entry) in self.entries()?.iter().enumerate() {
            let path = match entry.path.strip_prefix(item) {
                Some("") => to.to_owned(),
                Some(below) => match below.strip_prefix('/') {
                    Some(below) => to.join(below),
                    // Another item, whose name begins like this one.
                    None => continue,
                },
                None => continue,
            };
            let failed = |error: io::Error| format!("\u{201c}{}\u{201d}: {error}", entry.path);
            if entry.is_folder {
                fs::create_dir(&path).map_err(failed)?;
                let about = fs::symlink_metadata(&path).map_err(failed)?;
                made.push(Made {
                    path,
                    is_folder: true,
                    identity: about.into(),
                });
                continue;
            }
            let mut file = File::create_new(&path).map_err(failed)?;
            let about = file.metadata().map_err(failed)?;
            made.push(Made {
                path,
                is_folder: false,
                identity: about.into(),
            });
            let mut position = 0;
            loop {
                let part = self.part(place, position)?;
                file.write_all(&part.bytes).map_err(failed)?;
                position += part.bytes.len() as u64;
                if part.is_last {
                    break;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{super::*, *};
    use std::{thread, time::Duration};

    /// Entries with what is in them. One that ends early fails in the middle.
    struct Files {
        entries: Vec<(Entry, Vec<u8>)>,
        /// Happens before a part of this entry is read.
        meanwhile: Option<(usize, Box<dyn Fn() + Send + Sync>)>,
    }

    fn promised(entries: Vec<(Entry, Vec<u8>)>) -> Promised {
        Promised::new(Arc::new(Files {
            entries,
            meanwhile: None,
        }))
    }

    impl Promise for Files {
        fn items(&self) -> Vec<Entry> {
            let items = self.entries.iter().map(|(entry, _)| entry.clone());
            items.filter(|entry| !entry.path.contains('/')).collect()
        }

        fn entries(&self) -> Result<Vec<Entry>, String> {
            let entries = self.entries.iter().map(|(entry, _)| entry.clone());
            Ok(entries.collect())
        }

        fn read(&self, entry: usize, offset: u64, length: usize) -> Result<Vec<u8>, String> {
            if let Some((_, happen)) = self.meanwhile.as_ref().filter(|(at, _)| *at == entry) {
                happen();
            }
            let rest = &self.entries[entry].1[offset as usize..];
            Ok(rest[..rest.len().min(length)].to_vec())
        }
    }

    fn file(path: &str, size: usize) -> (Entry, Vec<u8>) {
        let bytes = (0..size).map(|at| (at % 251) as u8).collect();
        let entry = Entry {
            path: path.to_owned(),
            is_folder: false,
            size: size as u64,
        };
        (entry, bytes)
    }

    fn folder(path: &str) -> (Entry, Vec<u8>) {
        let entry = Entry {
            path: path.to_owned(),
            is_folder: true,
            size: 0,
        };
        (entry, Vec::new())
    }

    fn project() -> Vec<(Entry, Vec<u8>)> {
        vec![
            folder("Projekt"),
            folder("Projekt/leer"),
            folder("Projekt/tief"),
            file("Projekt/tief/größe (1).bin", 2 * PART + 5),
            file("Projekt/leere Datei.txt", 0),
            file("Projekt 2", 3),
        ]
    }

    #[test]
    fn an_item_is_written_with_all_below_it() {
        let home = tempfile::tempdir().unwrap();
        let files = project();
        let promised = promised(files.clone());
        // The system chooses the name when there is one already.
        let (first, second) = (home.path().join("Projekt 3"), home.path().join("Projekt 2"));
        promised.write(0, &first).unwrap();
        promised.write(1, &second).unwrap();
        for (entry, contents) in &files[..5] {
            let path = first.join(
                entry
                    .path
                    .strip_prefix("Projekt")
                    .unwrap()
                    .trim_matches('/'),
            );
            assert_eq!(path.is_dir(), entry.is_folder, "{path:?}");
            if !entry.is_folder {
                assert!(fs::read(&path).unwrap() == *contents, "{path:?}");
            }
        }
        assert_eq!(fs::read(&second).unwrap(), files[5].1);
        assert_eq!(fs::read_dir(&first).unwrap().count(), 3);
    }

    #[test]
    fn nothing_is_replaced_and_no_part_stays() {
        let home = tempfile::tempdir().unwrap();
        let mut files = project();
        // It ends before it should, after some of it has been written.
        files[3].1.truncate(PART + 1);
        let promised = promised(files);
        let to = home.path().join("Projekt");
        assert_eq!(
            promised.write(0, &to),
            Err("The file has changed meanwhile.".to_owned())
        );
        assert!(!to.exists());

        let there = home.path().join("b");
        fs::write(&there, "mine").unwrap();
        assert!(promised.write(1, &there).is_err());
        assert_eq!(fs::read(&there).unwrap(), b"mine");
        let there = home.path().join("c");
        fs::create_dir(&there).unwrap();
        assert!(promised.write(0, &there).is_err());
        assert!(there.exists());
    }

    #[test]
    fn a_failure_leaves_what_others_have_put_there() {
        type Replace = fn(&Path, &Path);
        let ways: [Replace; 2] = [
            |other, at| fs::rename(other, at).unwrap(),
            // The new file can get the number of the old one. It is not as old,
            // but the clock of a file system ticks only every few milliseconds.
            |other, at| {
                fs::remove_file(at).unwrap();
                thread::sleep(Duration::from_millis(20));
                fs::copy(other, at).map(|_| ()).unwrap();
            },
        ];
        for replace in ways {
            let home = tempfile::tempdir().unwrap();
            let to = home.path().join("docs");
            let (notes, other) = (to.join("notes.txt"), home.path().join("other"));
            fs::write(&other, "mine").unwrap();
            let mut entries = vec![
                folder("docs"),
                file("docs/notes.txt", 9),
                folder("docs/deep"),
                file("docs/deep/large.bin", 2 * PART),
            ];
            // The host goes away in the middle of the large file.
            entries[3].1.truncate(PART + 1);
            let happen = {
                let notes = notes.clone();
                move || {
                    if other.exists() {
                        replace(&other, &notes);
                        let _ = fs::remove_file(&other);
                    }
                }
            };
            let promised = Promised::new(Arc::new(Files {
                entries,
                meanwhile: Some((3, Box::new(happen))),
            }));
            assert!(promised.write(0, &to).is_err());
            assert_eq!(fs::read(&notes).unwrap(), b"mine");
            // And nothing else.
            assert_eq!(fs::read_dir(&to).unwrap().count(), 1);
        }
    }
}

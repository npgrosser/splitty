//! Writes promised files, for a system that names the place instead of reading
//! them itself.
use super::Promised;
use std::{
    fs::{self, File},
    io::{self, Write as _},
    path::{Path, PathBuf},
};

impl Promised {
    /// Writes a dragged item to `to`, a folder with all below it. Replaces
    /// nothing, and leaves nothing behind when it fails.
    pub(super) fn write(&self, item: usize, to: &Path) -> Result<(), String> {
        let item = self.items.get(item).ok_or("There is no such item.")?;
        let mut made = Vec::new();
        let written = self.write_below(&item.path, to, &mut made);
        if written.is_err() {
            // One by one, in case something else has been put there meanwhile.
            for (path, is_folder) in made.iter().rev() {
                let _ = if *is_folder {
                    fs::remove_dir(path)
                } else {
                    fs::remove_file(path)
                };
            }
        }
        written
    }

    fn write_below(
        &self,
        item: &str,
        to: &Path,
        made: &mut Vec<(PathBuf, bool)>,
    ) -> Result<(), String> {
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
                made.push((path, true));
                continue;
            }
            let mut file = File::create_new(&path).map_err(failed)?;
            made.push((path, false));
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

    /// Entries with what is in them. One that ends early fails in the middle.
    struct Files(Vec<(Entry, Vec<u8>)>);

    impl Promise for Files {
        fn items(&self) -> Vec<Entry> {
            let items = self.0.iter().map(|(entry, _)| entry.clone());
            items.filter(|entry| !entry.path.contains('/')).collect()
        }

        fn entries(&self) -> Result<Vec<Entry>, String> {
            Ok(self.0.iter().map(|(entry, _)| entry.clone()).collect())
        }

        fn read(&self, entry: usize, offset: u64, length: usize) -> Result<Vec<u8>, String> {
            let rest = &self.0[entry].1[offset as usize..];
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
        let promised = Promised::new(Arc::new(Files(files.clone())));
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
        let promised = Promised::new(Arc::new(Files(files)));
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
}

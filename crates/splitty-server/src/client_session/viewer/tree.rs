//! All that is below a folder, off the session loop: what a window copies to
//! its own computer. Nothing is followed that leads elsewhere.
use super::{chunk, viewer_path_is_valid, Answer, Browse, Code, ConnectionBudget, Position};
use sha2::{Digest, Sha256};
use splitty_core::protocol::folders::{child, file_version, Kind};
use splitty_core::protocol::tree::{Entry, Tree, MAX_ENTRIES, MAX_PATHS};
use splitty_core::protocol::upload::is_unfinished;
use std::fs;
use std::io::ErrorKind;
use std::time::{Duration, Instant};

/// A folder on a slow disk of the network holds a read no longer than this.
const TIME: Duration = Duration::from_secs(10);

pub(super) fn read(
    root: &str,
    request: &Browse,
    at: &Position,
    budget: &ConnectionBudget,
) -> Answer {
    let Some(path) = request.path() else {
        return Answer::Failed(Code::Invalid);
    };
    if !viewer_path_is_valid(root) || !std::path::Path::new(root).is_dir() {
        return Answer::Failed(Code::NotAFile);
    }
    // The paths, their entries and the JSON.
    let Ok(_scan) = budget.reserve(4 * MAX_PATHS, false) else {
        return Answer::Failed(Code::Busy);
    };
    let bytes = match walk(&path, Instant::now() + TIME, MAX_ENTRIES)
        .and_then(|tree| serde_json::to_vec(&tree).map_err(|_| Code::Unreadable))
    {
        Ok(bytes) if bytes.len() as u64 <= super::MAX_FILE_BYTES => bytes,
        Ok(_) => return Answer::Failed(Code::TooLarge),
        Err(code) => return Answer::Failed(code),
    };
    let version = format!("w-{}", hex::encode(Sha256::digest(&bytes)));
    chunk(at, bytes.len() as u64, version, budget, |offset, len| {
        let start = usize::try_from(offset).map_err(|_| Code::Invalid)?;
        let len = usize::try_from(len).map_err(|_| Code::Invalid)?;
        Ok(bytes[start..start + len].to_vec())
    })
}

/// What a transfer takes of this kind.
fn kind(of: fs::FileType) -> Option<Kind> {
    match of {
        of if of.is_dir() => Some(Kind::Folder),
        of if of.is_file() => Some(Kind::File),
        _ => None,
    }
}

/// An entry as it is now, without following a link. It can have become something
/// else since its folder was read.
fn described(item: &fs::DirEntry) -> Option<(Kind, fs::Metadata)> {
    let meta = item.metadata().ok()?;
    Some((kind(meta.file_type())?, meta))
}

fn walk(root: &str, until: Instant, most: usize) -> Result<Tree, Code> {
    let mut tree = Tree::default();
    let mut room = MAX_PATHS;
    // Folders to read, by their path below the root; the last one is next, so
    // that a folder is followed by what it holds.
    let mut waiting = vec![String::new()];
    while let Some(folder) = waiting.pop() {
        let path = match folder.as_str() {
            "" => root.to_owned(),
            below => format!("{}/{below}", root.trim_end_matches('/')),
        };
        let left = most - tree.entries.len();
        let listed = fs::read_dir(&path).and_then(|all| {
            let (mut items, mut left_out) = (Vec::new(), 0);
            for item in all {
                if Instant::now() > until {
                    return Ok(None);
                }
                let item = item?;
                let name = item.file_name().into_string().ok();
                if name.as_deref().is_some_and(is_unfinished) {
                    continue;
                }
                let name = name.filter(|name| child(&path, name).is_some());
                // Without following a link.
                let is_taken = item.file_type().is_ok_and(|it| kind(it).is_some());
                let Some(name) = name.filter(|_| is_taken) else {
                    left_out += 1;
                    continue;
                };
                if items.len() == left {
                    return Ok(None);
                }
                items.push((name, item));
            }
            Ok(Some((items, left_out)))
        });
        let (mut items, left_out) = match listed {
            Ok(Some(found)) => found,
            // It is read no further than a tree can go.
            Ok(None) => {
                tree.incomplete = true;
                return Ok(tree);
            }
            Err(error) if folder.is_empty() => {
                return Err(match error.kind() {
                    ErrorKind::NotFound => Code::NotFound,
                    ErrorKind::NotADirectory => Code::NotAFile,
                    _ => Code::Unreadable,
                })
            }
            Err(_) => {
                // The folder itself is in the tree, without what it holds.
                tree.left_out += 1;
                continue;
            }
        };
        tree.left_out += left_out;
        items.sort_by(|(one, ..), (other, ..)| one.cmp(other));
        let mut folders = Vec::new();
        for (name, item) in items {
            if Instant::now() > until {
                tree.incomplete = true;
                return Ok(tree);
            }
            let Some((kind, meta)) = described(&item) else {
                tree.left_out += 1;
                continue;
            };
            let below = match folder.as_str() {
                "" => name,
                folder => format!("{folder}/{name}"),
            };
            let Some(left) = room.checked_sub(below.len()) else {
                tree.incomplete = true;
                return Ok(tree);
            };
            room = left;
            if kind == Kind::Folder {
                folders.push(below.clone());
            }
            tree.entries.push(Entry {
                path: below,
                kind,
                size: if kind == Kind::File { meta.len() } else { 0 },
                version: (kind == Kind::File).then(|| file_version(&meta)),
            });
        }
        waiting.extend(folders.into_iter().rev());
    }
    Ok(tree)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt as _};

    fn soon() -> Instant {
        Instant::now() + TIME
    }

    #[test]
    fn a_tree_has_every_file_and_folder_and_follows_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::create_dir_all(at("b/deep/empty")).unwrap();
        fs::create_dir(at("closed")).unwrap();
        for (name, text) in [
            ("a b", "12"),
            ("b/.env", "1"),
            ("b/deep/ü", ""),
            ("z", "123"),
        ] {
            fs::write(at(name), text).unwrap();
        }
        symlink("/", at("way")).unwrap();
        fs::write(at("bad\nname"), "").unwrap();
        fs::create_dir(at(".0123456789abcdef.splitty-upload")).unwrap();
        nix::unistd::mkfifo(&at("fifo"), nix::sys::stat::Mode::S_IRWXU).unwrap();
        let root = dir.path().to_str().unwrap();
        // What is left out takes no room.
        let tree = walk(root, soon(), 8).unwrap();
        assert!(tree.valid_for(root));
        let entries: Vec<_> = tree
            .entries
            .iter()
            .map(|e| (e.path.as_str(), e.size))
            .collect();
        assert_eq!(
            entries,
            [
                ("a b", 2),
                ("b", 0),
                ("closed", 0),
                ("z", 3),
                ("b/.env", 1),
                ("b/deep", 0),
                ("b/deep/empty", 0),
                ("b/deep/ü", 0)
            ]
        );
        assert_eq!((tree.left_out, tree.incomplete, tree.size()), (3, false, 6));
        let now = file_version(&fs::metadata(at("z")).unwrap());
        assert_eq!(tree.entries[3].version, Some(now));
        assert_eq!(tree.entries[1].version, None);

        for most in 0..8 {
            assert!(walk(root, soon(), most).unwrap().incomplete, "{most}");
        }

        // What cannot be read is counted. To root nothing is closed.
        fs::set_permissions(at("closed"), fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_dir(at("closed")).is_err() {
            assert_eq!(walk(root, soon(), 8).unwrap().left_out, 4);
        }
        fs::set_permissions(at("closed"), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(walk(root, Instant::now() - TIME, 8).unwrap().incomplete);
        assert_eq!(walk("/nowhere/at/all", soon(), 8), Err(Code::NotFound));
        let file = at("z");
        assert_eq!(walk(file.to_str().unwrap(), soon(), 8), Err(Code::NotAFile));
    }

    #[test]
    fn an_entry_is_what_it_has_become_since_its_folder_was_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        fs::write(&path, "x").unwrap();
        let item = fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap();
        let kind = || described(&item).map(|(kind, _)| kind);
        assert_eq!(kind(), Some(Kind::File));
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert_eq!(kind(), Some(Kind::Folder));
        fs::remove_dir(&path).unwrap();
        assert_eq!(kind(), None);
        symlink("/", &path).unwrap();
        assert_eq!(kind(), None);
    }
}

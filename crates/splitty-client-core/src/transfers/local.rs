//! Files and folders of this computer: what an upload takes, and the names and
//! places of a download.
use splitty_core::protocol::folders::child;
use splitty_core::protocol::rename::{numbered, rename_new};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// The most files and folders of one upload, as in a tree of the other side.
const MAX_ITEMS: usize = splitty_core::protocol::tree::MAX_ENTRIES;
/// How far a name is counted until a free one is found.
const MAX_NUMBER: u32 = 1000;

/// A file or a folder that an upload takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Which of the chosen files and folders it belongs to. Two that come from
    /// different places can have one name.
    pub of: usize,
    /// The name of that one.
    pub root: String,
    /// Below `root`, with `/`; empty for that itself.
    pub below: String,
    pub is_folder: bool,
    pub from: PathBuf,
    pub size: u64,
    /// Its permissions here, where the system has such.
    pub mode: Option<u32>,
}

impl Item {
    /// Its path below the destination.
    pub fn path(&self) -> String {
        match self.below.as_str() {
            "" => self.root.clone(),
            below => format!("{}/{below}", self.root),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chosen {
    /// A folder comes before what it holds.
    pub items: Vec<Item>,
    /// Links, special files, what cannot be read and names that have no place
    /// on the other side.
    pub left_out: u64,
    /// There is more than one upload takes.
    pub incomplete: bool,
}

impl Chosen {
    pub fn files(&self) -> usize {
        self.items.iter().filter(|item| !item.is_folder).count()
    }

    pub fn size(&self) -> u64 {
        self.items.iter().map(|item| item.size).sum()
    }
}

#[cfg(unix)]
fn mode(metadata: &fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt as _;
    Some(metadata.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn mode(_: &fs::Metadata) -> Option<u32> {
    None
}

/// Everything of these files and folders. A link counts as what it leads to
/// only where the user has chosen it. Blocking.
pub fn chosen(paths: &[PathBuf]) -> Chosen {
    let mut all = Chosen::default();
    for (of, path) in paths.iter().enumerate() {
        let root = path.file_name().and_then(|name| name.to_str());
        let root = root.filter(|name| child("/", name).is_some());
        let (Some(root), Ok(metadata)) = (root, fs::metadata(path)) else {
            all.left_out += 1;
            continue;
        };
        let mut waiting = vec![(path.clone(), String::new(), metadata)];
        while let Some((from, below, metadata)) = waiting.pop() {
            if all.items.len() == MAX_ITEMS {
                all.incomplete = true;
                return all;
            }
            let is_folder = metadata.is_dir();
            if !is_folder && !metadata.is_file() {
                all.left_out += 1;
                continue;
            }
            if is_folder {
                let room = MAX_ITEMS.saturating_sub(all.items.len() + 1 + waiting.len());
                let Some((inside, left_out)) = list(&from, &below, room) else {
                    all.incomplete = true;
                    return all;
                };
                waiting.extend(inside);
                all.left_out += left_out;
            }
            all.items.push(Item {
                of,
                root: root.to_owned(),
                below,
                is_folder,
                from,
                size: if is_folder { 0 } else { metadata.len() },
                mode: mode(&metadata),
            });
        }
    }
    all
}

type Found = (PathBuf, String, fs::Metadata);

/// The files and folders in a folder, last first, and how much of it is left
/// out. None for more of them than there is `room` for.
fn list(folder: &Path, below: &str, room: usize) -> Option<(Vec<Found>, u64)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Some((Vec::new(), 1));
    };
    let mut left_out = 0;
    let mut found = Vec::new();
    for entry in entries {
        let named = entry.ok().and_then(|entry| {
            let name = entry.file_name().into_string().ok()?;
            child("/", &name)?;
            // Without following a link.
            let metadata = entry.metadata().ok()?;
            (metadata.is_dir() || metadata.is_file()).then(|| (entry.path(), name, metadata))
        });
        let Some((path, name, metadata)) = named else {
            left_out += 1;
            continue;
        };
        if found.len() == room {
            return None;
        }
        let below = match below {
            "" => name,
            below => format!("{below}/{name}"),
        };
        found.push((path, below, metadata));
    }
    found.sort_by(|one, other| other.1.cmp(&one.1));
    Some((found, left_out))
}

/// A name of a host for the file system of this computer. None for what would
/// be no single name here.
pub fn local_name(name: &str) -> Option<String> {
    name_for(name, cfg!(windows))
}

fn name_for(name: &str, is_windows: bool) -> Option<String> {
    let mut local: String = match is_windows {
        true => name
            .chars()
            .map(|c| match c {
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
                c if c.is_control() => '_',
                c => c,
            })
            .collect(),
        false => name.replace(['/', '\0'], "_"),
    };
    if is_windows {
        // The system drops these, so that two names would be one.
        let kept = local.trim_end_matches([' ', '.']).len();
        let is_dots = kept == 0;
        local.replace_range(kept.., &"_".repeat(local.len() - kept));
        if is_dots && !local.is_empty() {
            return Some(local);
        }
        let stem = local.split('.').next().unwrap_or_default().trim_end();
        if is_device(stem) {
            local.insert(stem.len(), '_');
        }
    }
    let is_name = !matches!(local.as_str(), "" | "." | "..");
    is_name.then_some(local)
}

/// A name that leads to a device of Windows, whatever its ending.
fn is_device(stem: &str) -> bool {
    let stem = stem.to_ascii_uppercase();
    let numbered = |kind: &str| {
        let number = stem.strip_prefix(kind);
        number.is_some_and(|n| {
            n.chars().count() == 1 && n.contains(|c: char| "0123456789¹²³".contains(c))
        })
    };
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT")
}

/// Do `make` with the first of `name`, `name (2)`, … that is free in `folder`.
/// `make` must fail where something has the name: two names of a host can be
/// one here.
fn free<T>(
    folder: &Path,
    name: &str,
    is_folder: bool,
    make: impl Fn(&Path) -> io::Result<T>,
) -> io::Result<(PathBuf, T)> {
    for number in 1..=MAX_NUMBER {
        let path = match number {
            1 => folder.join(name),
            _ => folder.join(numbered(name, number, is_folder)),
        };
        match make(&path) {
            Err(error) if is_taken(&error, &path) => {}
            result => return result.map(|made| (path, made)),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// Whether making `path` has failed because something has the name. Windows
/// denies a file the name of a folder without saying that.
fn is_taken(error: &io::Error, path: &Path) -> bool {
    match error.kind() {
        ErrorKind::AlreadyExists => true,
        ErrorKind::PermissionDenied => cfg!(windows) && path.symlink_metadata().is_ok(),
        _ => false,
    }
}

/// A folder beside the place of a download, hidden where a dot does that. What
/// has not left it is gone with it.
pub(super) struct Staging {
    folder: PathBuf,
    into: PathBuf,
}

impl Staging {
    pub fn new(into: &Path) -> io::Result<Self> {
        let folder = into.join(format!(".{}.splitty-part", Uuid::new_v4().simple()));
        fs::create_dir(&folder)?;
        Ok(Self {
            folder,
            into: into.to_owned(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.folder
    }

    /// Give a finished file or folder a name of its own in the destination.
    pub fn publish(&self, staged: &Path) -> io::Result<PathBuf> {
        let name = staged.file_name().and_then(|name| name.to_str());
        let name = name.ok_or(ErrorKind::InvalidInput)?;
        let (path, ()) = free(&self.into, name, staged.is_dir(), |path| {
            rename_new(staged, path)
        })?;
        Ok(path)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// A new folder for the one that a host calls `name`.
pub(super) fn make_folder(within: &Path, name: &str) -> io::Result<PathBuf> {
    let name = local_name(name).ok_or(ErrorKind::InvalidInput)?;
    let (path, ()) = free(within, &name, true, |path| fs::create_dir(path))?;
    Ok(path)
}

/// A new file for the one that a host calls `name`.
pub(super) fn make_file(within: &Path, name: &str) -> io::Result<(PathBuf, File)> {
    let name = local_name(name).ok_or(ErrorKind::InvalidInput)?;
    free(within, &name, false, |path| {
        OpenOptions::new().write(true).create_new(true).open(path)
    })
}

/// The code of an error on this computer.
pub(super) fn code(error: &io::Error) -> String {
    match error.kind() {
        ErrorKind::NotFound => "not_found",
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => "read_only",
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::FileTooLarge => "no_space",
        ErrorKind::AlreadyExists => "exists",
        ErrorKind::InvalidInput | ErrorKind::InvalidFilename => "invalid",
        _ => "unreadable",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_of_a_host_is_one_that_this_system_takes() {
        for (name, unix, windows) in [
            (".env", ".env", ".env"),
            ("a b (1).txt", "a b (1).txt", "a b (1).txt"),
            ("12:30?.log", "12:30?.log", "12_30_.log"),
            ("a\\b", "a\\b", "a_b"),
            ("ends. .", "ends. .", "ends___"),
            ("nul", "nul", "nul_"),
            ("Com1.txt", "Com1.txt", "Com1_.txt"),
            ("com10", "com10", "com10"),
            ("console", "console", "console"),
            ("...", "...", "___"),
        ] {
            assert_eq!(name_for(name, false).as_deref(), Some(unix));
            assert_eq!(name_for(name, true).as_deref(), Some(windows));
        }
        for name in ["", ".", ".."] {
            assert_eq!(name_for(name, false), None);
        }
        // Each character of a drive or a way out is gone.
        assert_eq!(name_for("..", true).as_deref(), Some("__"));
        assert_eq!(name_for("C:", true).as_deref(), Some("C_"));
        assert_eq!(name_for("", true), None);
    }

    #[test]
    fn a_taken_name_gets_a_number_and_nothing_is_replaced() {
        let folder = tempfile::tempdir().unwrap();
        for expected in ["a.txt", "a (2).txt", "a (3).txt"] {
            let (path, _) = make_file(folder.path(), "a.txt").unwrap();
            assert_eq!(path, folder.path().join(expected));
        }
        assert_eq!(
            make_folder(folder.path(), "a.txt").unwrap(),
            folder.path().join("a.txt (2)")
        );
        // Of a folder as well.
        make_folder(folder.path(), "build").unwrap();
        let (path, _) = make_file(folder.path(), "build").unwrap();
        assert_eq!(path, folder.path().join("build (2)"));
        let staging = Staging::new(folder.path()).unwrap();
        let (staged, _) = make_file(staging.path(), "a.txt").unwrap();
        fs::write(&staged, "new").unwrap();
        let path = staging.publish(&staged).unwrap();
        assert_eq!(path, folder.path().join("a (4).txt"));
        assert_eq!(fs::read_to_string(path).unwrap(), "new");
        drop(staging);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 7);
    }

    #[cfg(unix)]
    #[test]
    fn an_upload_takes_files_and_folders_and_follows_only_what_was_chosen() {
        use std::os::unix::fs::{symlink, PermissionsExt as _};
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::create_dir_all(at("site/css")).unwrap();
        for (name, text) in [
            ("site/a.html", "12"),
            ("site/css/b.css", "3"),
            ("run", "#!"),
        ] {
            fs::write(at(name), text).unwrap();
        }
        fs::set_permissions(at("run"), fs::Permissions::from_mode(0o750)).unwrap();
        symlink("/", at("site/root")).unwrap();
        symlink("run", at("way")).unwrap();
        fs::write(at("site/bad\nname"), "").unwrap();
        let all = chosen(&[at("site"), at("way"), at("gone")]);
        let found: Vec<_> = all
            .items
            .iter()
            .map(|item| (item.path(), item.size))
            .collect();
        let expected = [
            ("site", 0),
            ("site/a.html", 2),
            ("site/css", 0),
            ("site/css/b.css", 1),
            ("way", 2),
        ];
        assert_eq!(found, expected.map(|(path, size)| (path.to_owned(), size)));
        assert_eq!((all.files(), all.size(), all.left_out), (3, 5, 3));
        assert_eq!(all.items[4].mode, Some(0o750));
        assert!(!all.incomplete);
        // What is left out takes no room.
        let site = |room| list(&at("site"), "", room).map(|(found, out)| (found.len(), out));
        assert_eq!([site(1), site(2)], [None, Some((2, 2))]);
    }
}

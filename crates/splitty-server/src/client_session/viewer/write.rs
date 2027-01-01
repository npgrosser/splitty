//! `viewer.write`: what the user has saved in a window goes into the file that
//! its pane shows, or into a new one in a shown folder. The service writes no
//! other file of the user on request.
//!
//! Agents change the same files, so each write names the version that the
//! window has loaded. The new text takes the place of the old one in one step,
//! and the file is written itself only where a new one would be another than
//! the old one: with several names, of another user, or with an access list.
use super::{file_version, Answer, Browse, Code, ViewerSource, MAX_REQUEST_ID};
use crate::client_session::files::{self, OpenError};
use serde::Deserialize;
use serde_json::Value;
use splitty_core::mux::{viewer_path_is_valid, VIEWER_WRITE_LIMIT};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(super) struct WriteRequest {
    pub(super) request_id: String,
    pub(super) pane_id: String,
    /// The new file in a folder.
    browse: Option<Browse>,
    text: String,
    /// The version that the user has changed; none for a file that is not there.
    version: Option<String>,
}

impl WriteRequest {
    /// The write, or the `requestId` to answer `invalid` with.
    pub(super) fn parse(value: &Value) -> Result<Self, String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Incoming {
            request_id: String,
            pane_id: String,
            browse: Option<Browse>,
            text: String,
            version: Option<String>,
            #[serde(default)]
            create: bool,
        }
        let echo = value["requestId"]
            .as_str()
            .filter(|id| id.len() <= MAX_REQUEST_ID)
            .unwrap_or_default()
            .to_owned();
        match Incoming::deserialize(value) {
            Ok(write)
                if write.request_id.len() <= MAX_REQUEST_ID
                    && write.create == write.version.is_none()
                    && (write.browse.is_none() || write.create)
                    && write.browse.as_ref().is_none_or(|it| it.name.is_some()) =>
            {
                Ok(Self {
                    request_id: write.request_id,
                    pane_id: write.pane_id,
                    browse: write.browse,
                    text: write.text,
                    version: write.version,
                })
            }
            _ => Err(echo),
        }
    }

    /// Blocking: call it off the runtime's workers.
    pub(super) fn answer(&self, source: &ViewerSource) -> Answer {
        let written = self.path(source).and_then(|path| match &self.version {
            _ if self.text.len() > VIEWER_WRITE_LIMIT => Err(Code::TooLarge),
            Some(version) => save(&path, self.text.as_bytes(), version),
            None => create(&path, self.text.as_bytes()),
        });
        match written {
            Ok(version) => Answer::Written { version },
            Err(code) => Answer::Failed(code),
        }
    }

    /// The file that the pane names, or the new one in its folder.
    fn path(&self, source: &ViewerSource) -> Result<PathBuf, Code> {
        let path = match source {
            ViewerSource::File { path, more } if more.is_empty() => path,
            _ => return Err(Code::Invalid),
        };
        if !viewer_path_is_valid(path) {
            return Err(Code::Invalid);
        }
        match &self.browse {
            None => Ok(path.into()),
            Some(_) if !Path::new(path).is_dir() => Err(Code::NotAFile),
            Some(browse) => browse.path().map(PathBuf::from).ok_or(Code::Invalid),
        }
    }
}

/// Put `text` in the place of what the file at `path` holds at `version`, and
/// answer the version that it has then.
fn save(path: &Path, text: &[u8], version: &str) -> Result<String, Code> {
    // Links stay, and the file that they lead to is written.
    let path = fs::canonicalize(path).map_err(|error| code_of(&error))?;
    let (mut file, before) = files::open_regular_to_write(&path).map_err(|error| match error {
        OpenError::Missing => Code::NotFound,
        OpenError::NotAFile => Code::NotAFile,
        OpenError::Unreadable => Code::ReadOnly,
    })?;
    if file_version(&before) != version {
        return Err(Code::Changed);
    }
    if before.len() > VIEWER_WRITE_LIMIT as u64 {
        return Err(Code::TooLarge);
    }
    if is_plain(&file, &before) {
        if let Some(version) = replace(&path, text, &before)? {
            return Ok(version);
        }
    }
    unchanged(&path, version)?;
    write_over(&mut file, text)
}

/// The file at `path` is still the one at `version`.
fn unchanged(path: &Path, version: &str) -> Result<(), Code> {
    match fs::metadata(path) {
        Ok(now) if file_version(&now) == version => Ok(()),
        _ => Err(Code::Changed),
    }
}

/// Whether a new file with the same permissions is the same to everybody.
#[cfg(unix)]
fn is_plain(file: &File, metadata: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    metadata.nlink() == 1
        && metadata.uid() == nix::unistd::geteuid().as_raw()
        && !has_attributes(file)
}

#[cfg(not(unix))]
fn is_plain(_: &File, _: &Metadata) -> bool {
    true
}

/// Whether the file has an access list or something else that a new one lacks.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn has_attributes(file: &File) -> bool {
    use std::os::fd::AsRawFd as _;
    /// Each new file gets these by itself.
    const OF_THE_SYSTEM: [&[u8]; 2] = [b"security.selinux", b"com.apple.provenance"];
    let mut names = vec![0_u8; 4096];
    let (to, room) = (names.as_mut_ptr().cast(), names.len());
    // SAFETY: the descriptor is open, and `to` has `room` bytes.
    #[cfg(target_os = "linux")]
    let size = unsafe { nix::libc::flistxattr(file.as_raw_fd(), to, room) };
    // SAFETY: as above.
    #[cfg(target_os = "macos")]
    let size = unsafe { nix::libc::flistxattr(file.as_raw_fd(), to, room, 0) };
    match usize::try_from(size) {
        Ok(size) => names[..size.min(room)]
            .split(|byte| *byte == 0)
            .any(|name| !name.is_empty() && !OF_THE_SYSTEM.contains(&name)),
        // Too many for the list, or a file system that has none at all.
        Err(_) => io::Error::last_os_error().raw_os_error() == Some(nix::libc::ERANGE),
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn has_attributes(_: &File) -> bool {
    false
}

/// A file that is gone again unless it is kept.
struct Unfinished<'a>(Option<&'a Path>);

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if let Some(path) = self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

/// Write a file beside that at `path` and give it its name. None where the
/// folder does not take one, or not with the same owner and permissions.
fn replace(path: &Path, text: &[u8], before: &Metadata) -> Result<Option<String>, Code> {
    let beside = path.with_file_name(format!(".{:016x}.splitty-save", rand::random::<u64>()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
        options.mode(before.mode() & 0o700);
    }
    let Ok(mut file) = options.open(&beside) else {
        return Ok(None);
    };
    let mut unfinished = Unfinished(Some(&beside));
    // Before there is anything to read in it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let is_same = |made: Metadata| made.gid() == before.gid();
        if !file.metadata().is_ok_and(is_same)
            && std::os::unix::fs::fchown(&file, None, Some(before.gid())).is_err()
        {
            return Ok(None);
        }
    }
    if file.set_permissions(before.permissions()).is_err() {
        return Ok(None);
    }
    file.write_all(text)
        .and_then(|()| file.sync_all())
        .map_err(|error| code_of(&error))?;
    unchanged(path, &file_version(before))?;
    // A single file that is mounted cannot be replaced.
    if fs::rename(&beside, path).is_err() {
        return Ok(None);
    }
    unfinished.0 = None;
    let written = file.metadata().map_err(|_| Code::Unreadable)?;
    Ok(Some(file_version(&written)))
}

/// Write into the file itself. What needs new room comes first, so that a full
/// disk leaves the old text as it was.
fn write_over(file: &mut File, text: &[u8]) -> Result<String, Code> {
    let mut old = Vec::new();
    file.seek(SeekFrom::Start(0))
        .and_then(|_| file.read_to_end(&mut old))
        .map_err(|_| Code::Unreadable)?;
    let both = old.len().min(text.len());
    let mut write = || -> io::Result<()> {
        file.seek(SeekFrom::Start(both as u64))?;
        file.write_all(&text[both..])?;
        file.sync_all()?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&text[..both])?;
        file.set_len(text.len() as u64)?;
        file.sync_all()
    };
    if let Err(error) = write() {
        let back = file
            .seek(SeekFrom::Start(0))
            .and_then(|_| file.write_all(&old))
            .and_then(|()| file.set_len(old.len() as u64));
        if let Err(error) = back {
            tracing::error!(%error, "a file could not be restored after a failed save");
        }
        return Err(code_of(&error));
    }
    let written = file.metadata().map_err(|_| Code::Unreadable)?;
    Ok(file_version(&written))
}

/// Make a file where nothing has that name, not even a link that leads nowhere.
fn create(path: &Path, text: &[u8]) -> Result<String, Code> {
    let mut options = OpenOptions::new();
    let file = options.write(true).create_new(true).open(path);
    let mut file = file.map_err(|error| code_of(&error))?;
    let mut unfinished = Unfinished(Some(path));
    file.write_all(text)
        .and_then(|()| file.sync_all())
        .map_err(|error| code_of(&error))?;
    unfinished.0 = None;
    let written = file.metadata().map_err(|_| Code::Unreadable)?;
    Ok(file_version(&written))
}

fn code_of(error: &io::Error) -> Code {
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => Code::NotFound,
        ErrorKind::AlreadyExists => Code::Exists,
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Code::ReadOnly,
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::FileTooLarge => {
            Code::NoSpace
        }
        ErrorKind::InvalidFilename => Code::Invalid,
        _ => Code::Unreadable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(path: &Path) -> String {
        file_version(&fs::metadata(path).unwrap())
    }

    /// The names in a folder: a save leaves nothing else behind.
    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_save_replaces_the_version_that_was_loaded_and_no_other() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("notes.md");
        fs::write(&path, "old").unwrap();
        let loaded = version(&path);
        let saved = save(&path, b"new and longer", &loaded).unwrap();
        assert_eq!(saved, version(&path));
        assert_eq!(fs::read_to_string(&path).unwrap(), "new and longer");
        assert_eq!(save(&path, b"other", &loaded), Err(Code::Changed));
        assert_eq!(fs::read_to_string(&path).unwrap(), "new and longer");
        assert!(save(&path, b"", &saved).is_ok());
        assert_eq!(fs::read_to_string(&path).unwrap(), "");
        assert_eq!(names(folder.path()), ["notes.md"]);
        fs::remove_file(&path).unwrap();
        assert_eq!(save(&path, b"x", &saved), Err(Code::NotFound));
        assert_eq!(save(folder.path(), b"x", &saved), Err(Code::NotAFile));
        assert!(names(folder.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_save_leaves_links_names_and_permissions_as_they_are() {
        use std::os::unix::fs::{symlink, MetadataExt as _, PermissionsExt as _};
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        fs::write(at("real"), "old").unwrap();
        fs::set_permissions(at("real"), fs::Permissions::from_mode(0o751)).unwrap();
        symlink("real", at("link")).unwrap();
        save(&at("link"), b"one", &version(&at("link"))).unwrap();
        assert!(at("link").is_symlink());
        assert_eq!(fs::read_to_string(at("real")).unwrap(), "one");
        assert_eq!(fs::metadata(at("real")).unwrap().mode() & 0o7777, 0o751);

        // Each of its names shows the new text.
        fs::hard_link(at("real"), at("second")).unwrap();
        for text in ["a longer text", "short"] {
            let saved = save(&at("real"), text.as_bytes(), &version(&at("real"))).unwrap();
            assert_eq!(saved, version(&at("second")));
            assert_eq!(fs::read_to_string(at("second")).unwrap(), text);
        }
        assert_eq!(names(folder.path()), ["link", "real", "second"]);

        symlink("nowhere", at("dead")).unwrap();
        assert_eq!(save(&at("dead"), b"x", "f-0-0-0"), Err(Code::NotFound));
        assert_eq!(create(&at("dead"), b"x"), Err(Code::Exists));
        let fifo = at("fifo");
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
        assert_eq!(save(&fifo, b"x", "f-0-0-0"), Err(Code::NotAFile));
    }

    /// Permissions do not hold for root.
    #[cfg(unix)]
    #[test]
    fn a_save_writes_where_it_may_and_nowhere_else() {
        use std::os::unix::fs::PermissionsExt as _;
        if nix::unistd::geteuid().is_root() {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config");
        let allow = |path: &Path, mode: u32| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        fs::write(&path, "old").unwrap();
        // The folder takes no new file, and the file can be written.
        allow(folder.path(), 0o555);
        let saved = save(&path, b"new", &version(&path)).unwrap();
        assert_eq!(
            (saved, "new".into()),
            (version(&path), fs::read_to_string(&path).unwrap())
        );
        assert_eq!(create(&folder.path().join("x"), b""), Err(Code::ReadOnly));
        // The file says that it is not to be written, though it could be replaced.
        allow(folder.path(), 0o755);
        allow(&path, 0o444);
        assert_eq!(save(&path, b"no", &version(&path)), Err(Code::ReadOnly));
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(names(folder.path()), ["config"]);
    }

    /// An access list would be lost with a new file.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_with_attributes_of_its_own_keeps_them() {
        use std::os::{fd::AsRawFd as _, unix::fs::MetadataExt as _};
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("marked");
        fs::write(&path, "old").unwrap();
        let file = File::open(&path).unwrap();
        assert!(!has_attributes(&file));
        // SAFETY: both names end with a zero, and the value has one byte.
        let set = unsafe {
            nix::libc::fsetxattr(
                file.as_raw_fd(),
                c"user.splitty".as_ptr(),
                c"1".as_ptr().cast(),
                1,
                0,
            )
        };
        if set != 0 {
            return; // This file system has none.
        }
        let inode = fs::metadata(&path).unwrap().ino();
        save(&path, b"new", &version(&path)).unwrap();
        assert!(has_attributes(&File::open(&path).unwrap()));
        assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
    }

    #[test]
    fn a_new_file_replaces_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("new.md");
        let made = create(&path, b"text").unwrap();
        assert_eq!(made, version(&path));
        assert_eq!(create(&path, b"other"), Err(Code::Exists));
        assert_eq!(fs::read_to_string(&path).unwrap(), "text");
        let nowhere = folder.path().join("missing").join("new.md");
        assert_eq!(create(&nowhere, b""), Err(Code::NotFound));
        assert_eq!(names(folder.path()), ["new.md"]);
    }

    /// What does not fit is refused before or while it is written, and the old
    /// text is back.
    #[test]
    fn a_failed_write_into_the_file_itself_restores_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file");
        fs::write(&path, "the old text").unwrap();
        // Reading works and writing does not.
        let mut file = File::open(&path).unwrap();
        assert!(write_over(&mut file, b"new").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "the old text");
    }
}

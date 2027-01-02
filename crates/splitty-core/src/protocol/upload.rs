//! The store of files dropped into a pane (`upload`).
//!
//! A client sends a file in chunks of at most [`MAX_CHUNK_BYTES`] as base64
//! and waits for the answer to each before it sends the next. The server keeps
//! every upload in a new directory `upload-<UTC yyyymmdd-hhmmss>-<8 random
//! hex>/` of the image store's directory (`paste`), as a file only its owner
//! can read, under the client's name made safe ([`sanitize_name`]): the name
//! never selects a directory. An explicit destination stages privately in that
//! directory and publishes by hard link without replacement. A failed, cancelled
//! or abandoned upload is removed.
//!
//! An upload into a folder that the user looks at keeps its name ([`Exact`]).

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use rand::Rng;
use serde::{Deserialize, Serialize};

use super::folders::{child, file_version};
use super::paste::{self, PasteError, MAX_AGE, MAX_KEPT, NAME_ATTEMPTS};
use super::rename::{numbered, rename_new};

/// The most bytes of a file one `upload` message carries, decoded.
pub const MAX_CHUNK_BYTES: usize = 1024 * 1024;

/// The longest base64 text of one chunk. Longer data is refused before it is
/// decoded.
pub const MAX_CHUNK_ENCODED_LEN: usize = MAX_CHUNK_BYTES.div_ceil(3) * 4;

/// The largest file a client may upload.
pub const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

/// How many uploads one connection may have under way at once.
pub const MAX_IN_FLIGHT: usize = 4;

/// The start of every upload directory's name, and of only those.
const PREFIX: &str = "upload-";

/// The longest file name an upload keeps, in bytes.
const MAX_NAME_BYTES: usize = 120;

/// The longest extension [`sanitize_name`] keeps when it shortens a name.
const MAX_EXTENSION_BYTES: usize = 16;

/// How far [`Exact::number`] counts.
const MAX_NUMBER: u32 = 1000;

/// An upload into a chosen folder under the very name that it has
/// (`upload-exact-v1`). Where something has the name the upload fails, unless
/// one of the two ways around it is chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Exact {
    /// The permissions that the file has where it comes from. The mask of the
    /// user for new files takes from them as from any other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<u32>,
    /// Take the first free name of the form `name (2).txt`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub number: bool,
    /// Take the place of the regular file that has this version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
}

impl Exact {
    /// Whether `value` is one: checked before it is decoded, which would
    /// repeat what a peer has sent in an error.
    pub fn is_valid(value: &serde_json::Value) -> bool {
        value.as_object().is_some_and(|fields| {
            let are_known = fields.iter().all(|(name, value)| match name.as_str() {
                "mode" => value.as_u64().is_some_and(|mode| mode <= 0o777),
                "number" => value.is_boolean(),
                "replaces" => value.as_str().is_some_and(|version| version.len() <= 128),
                _ => false,
            });
            // Only one of the two ways around a name that is taken.
            let numbers = fields.get("number").and_then(|it| it.as_bool()) == Some(true);
            are_known && !(numbers && fields.contains_key("replaces"))
        })
    }
}

/// Why an upload failed. The message goes to the client.
#[derive(Debug, thiserror::Error)]
pub enum UploadError {
    #[error("the chunk is not valid base64")]
    InvalidBase64,
    #[error("a chunk holds more than 1 MiB")]
    ChunkTooLarge,
    #[error("the file is larger than 512 MiB")]
    TooLarge,
    #[error("the first chunk names no size")]
    NoSize,
    #[error("the chunk does not continue the upload at byte {0}")]
    OutOfOrder(u64),
    #[error("the chunk does not start an upload")]
    UnknownUpload,
    #[error("the upload holds more bytes than its size")]
    Overrun,
    #[error("too many uploads at once")]
    TooMany,
    #[error("the server has no cache directory for uploads")]
    NoDirectory,
    #[error("choose an existing absolute destination directory")]
    InvalidDirectory,
    #[error("a file named {0} already exists in the destination; rename it before uploading")]
    DestinationExists(String),
    #[error("the file in the destination has changed")]
    DestinationChanged,
    #[error("the destination cannot hold a file of this name")]
    InvalidName,
    #[error("{0}")]
    Directory(#[from] PasteError),
    #[error("could not store the file: {0}")]
    Io(#[from] io::Error),
}

impl UploadError {
    /// What a client tells apart, with the codes of `viewer.failed`.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::DestinationExists(_) => Some("exists"),
            Self::DestinationChanged => Some("changed"),
            Self::InvalidName => Some("invalid"),
            Self::InvalidDirectory => Some("not_found"),
            Self::TooLarge => Some("too_large"),
            Self::TooMany => Some("busy"),
            Self::Io(error) => match error.kind() {
                io::ErrorKind::NotFound => Some("not_found"),
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                    Some("read_only")
                }
                io::ErrorKind::StorageFull
                | io::ErrorKind::QuotaExceeded
                | io::ErrorKind::FileTooLarge => Some("no_space"),
                io::ErrorKind::InvalidFilename => Some("invalid"),
                _ => None,
            },
            _ => None,
        }
    }
}

/// Decode one chunk's base64 text.
pub fn decode_chunk(encoded: &[u8]) -> Result<Vec<u8>, UploadError> {
    if encoded.len() > MAX_CHUNK_ENCODED_LEN {
        return Err(UploadError::ChunkTooLarge);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| UploadError::InvalidBase64)?;
    if bytes.len() > MAX_CHUNK_BYTES {
        return Err(UploadError::ChunkTooLarge);
    }
    Ok(bytes)
}

/// The name an upload is stored under: the last component of `name`, every
/// character that is not a letter, a digit, `.`, `-` or `_` replaced by `_`,
/// without leading dots, at most [`MAX_NAME_BYTES`] long with its extension
/// kept, and `file` when nothing is left. A pasted path then needs no quoting.
pub fn sanitize_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let safe: String = last
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe = safe.trim_start_matches('.');
    if safe.is_empty() {
        return "file".to_owned();
    }
    if safe.len() <= MAX_NAME_BYTES {
        return safe.to_owned();
    }
    let extension = safe
        .rfind('.')
        .map(|dot| &safe[dot..])
        .filter(|ext| ext.len() > 1 && ext.len() <= MAX_EXTENSION_BYTES)
        .unwrap_or("");
    let stem = &safe[..safe.len() - extension.len()];
    format!("{}{extension}", cut(stem, MAX_NAME_BYTES - extension.len()))
}

/// `text` cut to at most `bytes` bytes at a character boundary.
fn cut(text: &str, bytes: usize) -> &str {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// An upload under way: its directory and file, which it removes when it is
/// dropped before it is [finished](Upload::finish).
#[derive(Debug)]
pub struct Upload {
    dir: PathBuf,
    path: PathBuf,
    file: Option<fs::File>,
    size: u64,
    received: u64,
    destination: Option<PathBuf>,
    exact: Option<Exact>,
    /// The folder of the destination, which can get another name meanwhile.
    #[cfg(unix)]
    within: Option<fs::File>,
}

impl Upload {
    /// Start an upload of `size` bytes named `name` in `store`, after removing
    /// old uploads there. Blocking: call it off the async runtime's workers.
    pub fn begin(store: &Path, name: &str, size: u64) -> Result<Self, UploadError> {
        if size > MAX_FILE_BYTES {
            return Err(UploadError::TooLarge);
        }
        let store = paste::prepare_dir(store)?;
        remove_old(&store, SystemTime::now());
        Self::create(&store, name, size, None)
    }

    /// Stage beside the destination, without changing its permissions.
    pub fn begin_in_directory(
        directory: &Path,
        name: &str,
        size: u64,
    ) -> Result<Self, UploadError> {
        if size > MAX_FILE_BYTES {
            return Err(UploadError::TooLarge);
        }
        if !directory.is_absolute() || !directory.is_dir() {
            return Err(UploadError::InvalidDirectory);
        }
        let directory = directory.canonicalize()?;
        let destination = directory.join(sanitize_name(name));
        // Includes dangling links. Publication checks again atomically.
        if destination.symlink_metadata().is_ok() {
            return Err(UploadError::DestinationExists(sanitize_name(name)));
        }
        Self::create(&directory, name, size, Some(destination))
    }

    /// As [`begin_in_directory`](Self::begin_in_directory), with the name as it
    /// is. The file waits in a folder that is hidden and its owner's alone.
    pub fn begin_exact(
        directory: &Path,
        name: &str,
        size: u64,
        exact: Exact,
    ) -> Result<Self, UploadError> {
        if size > MAX_FILE_BYTES {
            return Err(UploadError::TooLarge);
        }
        if !directory.is_absolute() || !directory.is_dir() {
            return Err(UploadError::InvalidDirectory);
        }
        let directory = directory.canonicalize()?;
        let shown = directory.to_str().ok_or(UploadError::InvalidDirectory)?;
        let destination = PathBuf::from(child(shown, name).ok_or(UploadError::InvalidName)?);
        if !exact.number {
            find_room(&destination, exact.replaces.as_deref())?;
        }
        let dir = make_dir(|| directory.join(unfinished_name()))?;
        // As any new file, for the mask of the user to take from.
        let mode = exact.mode.unwrap_or(0o666) & 0o777;
        let mut upload = Self::open(dir, "file", mode, size, Some(destination))?;
        upload.exact = Some(exact);
        Ok(upload)
    }

    fn create(
        store: &Path,
        name: &str,
        size: u64,
        destination: Option<PathBuf>,
    ) -> Result<Self, UploadError> {
        let dir = make_dir(|| store.join(dir_name(SystemTime::now())))?;
        Self::open(dir, &sanitize_name(name), 0o600, size, destination)
    }

    #[cfg_attr(not(unix), allow(unused_variables))]
    fn open(
        dir: PathBuf,
        name: &str,
        mode: u32,
        size: u64,
        destination: Option<PathBuf>,
    ) -> Result<Self, UploadError> {
        let path = dir.join(name);
        let mut options = fs::OpenOptions::new();
        // `create_new` never follows a link; the directory is new anyway.
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(mode);
        }
        let file = match options.open(&path) {
            Ok(file) => file,
            Err(error) => {
                remove_dir(&dir);
                return Err(error.into());
            }
        };
        Ok(Self {
            #[cfg(unix)]
            within: destination.as_ref().and_then(|_| hold(dir.parent()?)),
            dir,
            path,
            file: Some(file),
            size,
            received: 0,
            destination,
            exact: None,
        })
    }

    /// Remove what is staged also where its folder has another name by now.
    #[cfg(unix)]
    fn remove_within(&self) -> Option<()> {
        use nix::unistd::{unlinkat, UnlinkatFlags};
        use std::os::fd::AsRawFd as _;
        let within = Some(self.within.as_ref()?.as_raw_fd());
        let dir = Path::new(self.dir.file_name()?);
        let file = dir.join(self.path.file_name()?);
        // A finished one has left already.
        let _ = unlinkat(within, &file, UnlinkatFlags::NoRemoveDir);
        unlinkat(within, dir, UnlinkatFlags::RemoveDir).ok()
    }

    #[cfg(not(unix))]
    fn remove_within(&self) -> Option<()> {
        None
    }

    /// Write `bytes`, which start at `offset` of the file. Blocking.
    pub fn append(&mut self, offset: u64, bytes: &[u8]) -> Result<(), UploadError> {
        if offset != self.received {
            return Err(UploadError::OutOfOrder(self.received));
        }
        let len = bytes.len() as u64;
        if self.received + len > self.size {
            return Err(UploadError::Overrun);
        }
        let file = self.file.as_mut().ok_or(UploadError::Overrun)?;
        file.write_all(bytes)?;
        self.received += len;
        Ok(())
    }

    /// The bytes received so far.
    pub fn received(&self) -> u64 {
        self.received
    }

    /// Whether every byte of the file arrived.
    pub fn is_complete(&self) -> bool {
        self.received == self.size
    }

    /// Close the file and keep it; returns its absolute path.
    pub fn finish(mut self) -> Result<PathBuf, UploadError> {
        self.file = None;
        if let Some((exact, destination)) = self.exact.take().zip(self.destination.clone()) {
            return publish(&self.path, destination, &exact);
        }
        if let Some(destination) = self.destination.take() {
            // Same filesystem, atomic publication, and never replaces an entry.
            fs::hard_link(&self.path, &destination).map_err(|error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    UploadError::DestinationExists(
                        destination
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    )
                } else {
                    UploadError::Io(error)
                }
            })?;
            // Drop removes only the staging directory, not the published link.
            Ok(destination)
        } else {
            Ok(std::mem::take(&mut self.path))
        }
    }
}

/// A handle of a folder, whatever name it gets. The folder does not have to be
/// readable for that.
#[cfg(unix)]
fn hold(folder: &Path) -> Option<fs::File> {
    use nix::fcntl::{open, OFlag};
    use std::os::fd::FromRawFd as _;
    // Not with `OpenOptions`: it drops the bits of `O_ACCMODE` from the flags,
    // and with musl `O_PATH` is among them.
    let open = |access| {
        let flags = OFlag::from_bits_retain(access) | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC;
        let descriptor = open(folder, flags, nix::sys::stat::Mode::empty()).ok()?;
        // SAFETY: open returned a new descriptor owned by this call.
        Some(unsafe { fs::File::from_raw_fd(descriptor) })
    };
    #[cfg(target_vendor = "apple")]
    return open(nix::libc::O_RDONLY).or_else(|| open(nix::libc::O_SEARCH));
    #[cfg(not(target_vendor = "apple"))]
    return open(nix::libc::O_PATH);
}

impl Drop for Upload {
    fn drop(&mut self) {
        // `finish` takes the path; an upload that still has one is abandoned.
        if !self.path.as_os_str().is_empty() {
            self.file = None;
            if self.remove_within().is_none() {
                remove_dir(&self.dir);
            }
        }
    }
}

/// Whether a file of this upload may have the name `destination`: nothing has
/// it, or the version that it is to replace.
fn find_room(
    destination: &Path,
    replaces: Option<&str>,
) -> Result<Option<fs::Metadata>, UploadError> {
    let there = match destination.symlink_metadata() {
        Ok(there) => there,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    match replaces {
        Some(version) if there.is_file() && file_version(&there) == version => Ok(Some(there)),
        Some(_) if there.is_file() => Err(UploadError::DestinationChanged),
        _ => Err(exists(destination)),
    }
}

fn exists(destination: &Path) -> UploadError {
    let name = destination.file_name().unwrap_or_default();
    UploadError::DestinationExists(name.to_string_lossy().into_owned())
}

/// Give the finished file its name; returns its path.
fn publish(path: &Path, destination: PathBuf, exact: &Exact) -> Result<PathBuf, UploadError> {
    if let Some(before) = find_room(&destination, exact.replaces.as_deref()).or_else(|error| {
        if exact.number {
            Ok(None)
        } else {
            Err(error)
        }
    })? {
        fs::set_permissions(path, before.permissions())?;
        fs::rename(path, &destination)?;
        return Ok(destination);
    }
    let name = destination.file_name().and_then(|name| name.to_str());
    let name = name.ok_or(UploadError::InvalidName)?;
    for number in 1..=MAX_NUMBER {
        let to = match number {
            1 => destination.clone(),
            _ => destination.with_file_name(numbered(name, number, false)),
        };
        match rename_new(path, &to) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && exact.number => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => break,
            result => return Ok(result.map(|()| to)?),
        }
    }
    Err(exists(&destination))
}

/// The end of a hidden folder's name that holds an upload in its destination.
const UNFINISHED: &str = ".splitty-upload";

fn unfinished_name() -> String {
    format!(".{:016x}{UNFINISHED}", rand::random::<u64>())
}

/// Whether a listing leaves out this name: an upload that is not finished.
pub fn is_unfinished(name: &str) -> bool {
    let random = name.strip_prefix('.');
    let random = random.and_then(|name| name.strip_suffix(UNFINISHED));
    let is_digit = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
    random.is_some_and(|it| it.len() == 16 && it.bytes().all(is_digit))
}

/// A new directory for one upload under a name from `path`, mode 0700; a name
/// that is taken is never reused.
fn make_dir(path: impl Fn() -> PathBuf) -> io::Result<PathBuf> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    let mut attempt = 1;
    loop {
        let dir = path();
        match builder.create(&dir) {
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists && attempt < NAME_ATTEMPTS =>
            {
                attempt += 1;
            }
            result => return result.map(|()| dir),
        }
    }
}

/// `upload-<UTC yyyymmdd-hhmmss>-<8 random hex digits>`.
fn dir_name(now: SystemTime) -> String {
    let secs = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let mut random = [0u8; 4];
    rand::thread_rng().fill(&mut random);
    format!("{PREFIX}{}-{}", paste::utc_stamp(secs), hex::encode(random))
}

/// Remove the upload directories in `store` that are older than
/// [`MAX_AGE`], then all but the newest [`MAX_KEPT`]. Only directories (not
/// links to them) whose names start with [`PREFIX`] count. A failure is
/// logged and does not stop the upload.
fn remove_old(store: &Path, now: SystemTime) {
    let entries = match fs::read_dir(store) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(dir = %store.display(), %error, "cannot list the uploads");
            return;
        }
    };
    let mut kept: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        if !entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(PREFIX.as_bytes())
        {
            continue;
        }
        let path = entry.path();
        // Does not follow a link, so a link is not a directory here.
        let modified = match entry.metadata() {
            Ok(meta) if !meta.is_dir() => continue,
            Ok(meta) => meta.modified(),
            Err(error) => Err(error),
        };
        match modified {
            Ok(modified) if now.duration_since(modified).unwrap_or_default() > MAX_AGE => {
                remove_dir(&path);
            }
            Ok(modified) => kept.push((modified, path)),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "cannot read the age of an upload");
            }
        }
    }
    if kept.len() > MAX_KEPT {
        // Newest first; the name, which starts with the time, breaks ties.
        kept.sort_unstable_by(|a, b| b.cmp(a));
        for (_, path) in kept.drain(MAX_KEPT..) {
            remove_dir(&path);
        }
    }
}

fn remove_dir(dir: &Path) {
    if let Err(error) = fs::remove_dir_all(dir) {
        if error.kind() != io::ErrorKind::NotFound {
            tracing::warn!(dir = %dir.display(), %error, "cannot remove an upload");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn uploads(store: &Path) -> Vec<String> {
        let Ok(entries) = fs::read_dir(store) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with(PREFIX))
            .collect();
        names.sort();
        names
    }

    /// terminal-sessions, Chunked File Uploads, Upload in two chunks: the
    /// bytes land in a new `upload-` directory under the file's name, owner
    /// only.
    #[test]
    fn upload_in_two_chunks() {
        let tmp = tempfile::tempdir().unwrap();
        let store = tmp.path().join("splitty").join("paste");
        let first = vec![1u8; MAX_CHUNK_BYTES];
        let second = vec![2u8; MAX_CHUNK_BYTES / 2];
        let size = (first.len() + second.len()) as u64;

        let mut upload = Upload::begin(&store, "notes.txt", size).unwrap();
        upload.append(0, &first).unwrap();
        assert_eq!(upload.received(), MAX_CHUNK_BYTES as u64);
        assert!(!upload.is_complete());
        upload.append(MAX_CHUNK_BYTES as u64, &second).unwrap();
        assert!(upload.is_complete());
        let path = upload.finish().unwrap();

        assert!(path.is_absolute(), "{path:?}");
        assert_eq!(path.file_name().unwrap(), "notes.txt");
        let dir = path.parent().unwrap();
        assert_eq!(dir.parent(), Some(store.as_path()));
        assert!(dir
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with(PREFIX));
        assert_eq!(fs::read(&path).unwrap(), [first, second].concat());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(dir), 0o700);
            assert_eq!(mode(&store), 0o700);
        }
    }

    #[test]
    fn durable_upload_publishes_only_when_complete_and_never_replaces() {
        let tmp = tempfile::tempdir().unwrap();
        let directory = tmp.path().canonicalize().unwrap();
        let target = directory.join("report.pdf");
        let mut upload = Upload::begin_in_directory(&directory, "../report.pdf", 2).unwrap();
        upload.append(0, b"a").unwrap();
        assert!(!target.exists());
        upload.append(1, b"b").unwrap();
        assert_eq!(upload.finish().unwrap(), target);
        assert_eq!(fs::read(&target).unwrap(), b"ab");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        assert!(matches!(
            Upload::begin_in_directory(&directory, "report.pdf", 1),
            Err(UploadError::DestinationExists(_))
        ));
        // A conflict created while the upload runs is also preserved.
        let mut race = Upload::begin_in_directory(&directory, "race.txt", 1).unwrap();
        race.append(0, b"x").unwrap();
        fs::write(directory.join("race.txt"), b"original").unwrap();
        assert!(matches!(
            race.finish(),
            Err(UploadError::DestinationExists(_))
        ));
        assert_eq!(fs::read(directory.join("race.txt")).unwrap(), b"original");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        let partial = Upload::begin_in_directory(&directory, "cancel.txt", 10).unwrap();
        drop(partial);
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        assert!(Upload::begin_in_directory(Path::new("relative"), "x", 0).is_err());
        assert!(Upload::begin_in_directory(&directory.join("missing"), "x", 0).is_err());
        assert!(Upload::begin_in_directory(&target, "x", 0).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::{symlink, PermissionsExt};
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).unwrap();
            let empty = Upload::begin_in_directory(&directory, "empty", 0).unwrap();
            let empty = empty.finish().unwrap();
            assert_eq!(
                fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
                0o755
            );
            assert_eq!(
                fs::metadata(empty).unwrap().permissions().mode() & 0o777,
                0o600
            );
            symlink(directory.join("missing"), directory.join("link")).unwrap();
            assert!(matches!(
                Upload::begin_in_directory(&directory, "link", 0),
                Err(UploadError::DestinationExists(_))
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_exact_upload_keeps_its_name_and_takes_no_others_place() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().canonicalize().unwrap();
        let at = |name: &str| folder.join(name);
        let mode = |name: &str| fs::metadata(at(name)).unwrap().permissions().mode() & 0o777;
        let upload = |name: &str, text: &str, exact: Exact| {
            let mut upload = Upload::begin_exact(&folder, name, text.len() as u64, exact)?;
            upload.append(0, text.as_bytes())?;
            upload.finish()
        };
        let code = |result: Result<PathBuf, UploadError>| result.unwrap_err().code();

        for name in [".env", "My Report (final).pdf", "ü"] {
            assert_eq!(upload(name, "new", Exact::default()).unwrap(), at(name));
            assert_eq!(fs::read_to_string(at(name)).unwrap(), "new");
        }
        // As any new file here, and never more than where it comes from.
        fs::write(at("plain"), "").unwrap();
        assert_eq!(mode(".env"), mode("plain"));
        for private in [0o600, 0o700] {
            let exact = Exact {
                mode: Some(private),
                ..Default::default()
            };
            let name = format!("{private:o}");
            upload(&name, "", exact).unwrap();
            assert_eq!(mode(&name), private);
        }

        assert_eq!(code(upload(".env", "x", Exact::default())), Some("exists"));
        let number = Exact {
            number: true,
            ..Default::default()
        };
        fs::write(at("a.txt"), "first").unwrap();
        fs::write(at("a (2).txt"), "second").unwrap();
        assert_eq!(
            upload("a.txt", "3", number.clone()).unwrap(),
            at("a (3).txt")
        );

        // It replaces the version that the user has seen, and no other.
        let replaces = |version: &str| Exact {
            replaces: Some(version.into()),
            ..Default::default()
        };
        fs::set_permissions(at("a.txt"), fs::Permissions::from_mode(0o751)).unwrap();
        let seen = file_version(&fs::metadata(at("a.txt")).unwrap());
        assert_eq!(
            upload("a.txt", "newer", replaces(&seen)).unwrap(),
            at("a.txt")
        );
        assert_eq!(fs::read_to_string(at("a.txt")).unwrap(), "newer");
        assert_eq!(mode("a.txt"), 0o751);
        assert_eq!(code(upload("a.txt", "x", replaces(&seen))), Some("changed"));
        let now = file_version(&fs::metadata(at("a.txt")).unwrap());
        let mut late = Upload::begin_exact(&folder, "a.txt", 1, replaces(&now)).unwrap();
        late.append(0, b"x").unwrap();
        fs::write(at("a.txt"), "by an agent").unwrap();
        assert_eq!(code(late.finish()), Some("changed"));
        assert_eq!(fs::read_to_string(at("a.txt")).unwrap(), "by an agent");

        fs::create_dir(at("folder")).unwrap();
        symlink("a.txt", at("link")).unwrap();
        for taken in ["folder", "link"] {
            assert_eq!(code(upload(taken, "x", replaces(&now))), Some("exists"));
        }
        for name in ["", "..", "a/b", "a\nb"] {
            assert_eq!(code(upload(name, "x", Exact::default())), Some("invalid"));
        }
        let missing = Upload::begin_exact(&at("gone"), "a", 0, Exact::default());
        assert_eq!(missing.unwrap_err().code(), Some("not_found"));
        let left = fs::read_dir(&folder).unwrap().flatten();
        let left = left.filter(|it| it.file_name().to_string_lossy().ends_with("-upload"));
        assert_eq!(left.count(), 0);
    }

    /// terminal-sessions, Chunked File Uploads, Name with spaces and a path,
    /// and access-control, Upload name with a path.
    #[test]
    fn names_keep_only_their_last_component_made_safe() {
        assert_eq!(
            sanitize_name("../My Report (final).pdf"),
            "My_Report__final_.pdf"
        );
        assert_eq!(
            sanitize_name("../../.ssh/authorized_keys"),
            "authorized_keys"
        );
        assert_eq!(
            sanitize_name("C:\\Users\\me\\Bericht ä.txt"),
            "Bericht_ä.txt"
        );
        assert_eq!(sanitize_name(".bashrc"), "bashrc");
        assert_eq!(sanitize_name(".."), "file");
        assert_eq!(sanitize_name(""), "file");
        assert_eq!(sanitize_name("dir/"), "file");
        assert_eq!(sanitize_name("a\u{202e}b\n.sh"), "a_b_.sh");
        let long = format!("{}.tar.gz", "ö".repeat(100));
        let kept = sanitize_name(&long);
        assert!(kept.len() <= MAX_NAME_BYTES, "{}", kept.len());
        assert!(kept.ends_with(".gz"), "{kept}");
        assert!(kept.starts_with("ööö"), "{kept}");
        let no_extension = "x".repeat(300);
        assert_eq!(sanitize_name(&no_extension).len(), MAX_NAME_BYTES);
    }

    /// An upload stored in a directory of its own: the name cannot reach
    /// another directory, and an existing file of that name is not touched.
    #[test]
    fn an_upload_name_never_selects_a_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let store = tmp.path().join("paste");
        let mut upload = Upload::begin(&store, "../../outside.txt", 1).unwrap();
        upload.append(0, b"x").unwrap();
        let path = upload.finish().unwrap();
        assert_eq!(path.file_name().unwrap(), "outside.txt");
        assert_eq!(path.parent().unwrap().parent(), Some(store.as_path()));
        assert!(!tmp.path().join("outside.txt").exists());
    }

    #[test]
    fn a_name_is_free_or_replaces_a_version_and_not_both() {
        use serde_json::json;
        for (exact, is_valid) in [
            (json!({}), true),
            (json!({"mode": 0o644, "number": true}), true),
            (json!({"number": false, "replaces": "f-1-2-3"}), true),
            (json!({"number": true, "replaces": "f-1-2-3"}), false),
            (json!({"mode": 0o4755}), false),
            (json!({"path": "/etc"}), false),
        ] {
            assert_eq!(Exact::is_valid(&exact), is_valid, "{exact}");
        }
        assert!(is_unfinished(&unfinished_name()));
        for name in [
            ".notes.splitty-upload",
            ".splitty-upload",
            "a.splitty-upload",
        ] {
            assert!(!is_unfinished(name), "{name}");
        }
    }

    /// The folder of an upload has got another name before it ends.
    #[cfg(unix)]
    #[test]
    fn an_upload_leaves_nothing_in_a_folder_that_has_moved() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::tempdir().unwrap();
        let at = |name: &str| tmp.path().join(name);
        fs::create_dir(at("0")).unwrap();
        let closes = cfg!(target_os = "linux");
        for (number, is_complete, is_closed) in [
            (1, false, false),
            (2, true, false),
            (3, false, closes),
            (4, true, closes),
        ] {
            let (docs, moved) = (at(&format!("{}", number - 1)), at(&format!("{number}")));
            // Nobody can list it, and files can be made in it all the same.
            let mode = |mode| fs::Permissions::from_mode(mode);
            fs::set_permissions(&docs, mode(if is_closed { 0o300 } else { 0o700 })).unwrap();
            let mut upload = Upload::begin_exact(&docs, "a", 2, Exact::default()).unwrap();
            upload.append(0, b"1").unwrap();
            fs::rename(&docs, &moved).unwrap();
            if is_complete {
                upload.append(1, b"2").unwrap();
                assert_eq!(upload.finish().unwrap_err().code(), Some("not_found"));
            } else {
                drop(upload);
            }
            fs::set_permissions(&moved, mode(0o700)).unwrap();
            assert_eq!(fs::read_dir(&moved).unwrap().count(), 0, "{number}");
        }
    }

    /// terminal-sessions, Chunked File Uploads, Chunk out of order; more
    /// bytes than the size; an abandoned upload is removed.
    #[test]
    fn a_failed_or_abandoned_upload_leaves_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let store = tmp.path().join("paste");
        let mut upload = Upload::begin(&store, "a.bin", 10).unwrap();
        upload.append(0, &[0; 4]).unwrap();
        assert!(matches!(
            upload.append(0, &[0; 4]),
            Err(UploadError::OutOfOrder(4))
        ));
        assert!(matches!(
            upload.append(4, &[0; 7]),
            Err(UploadError::Overrun)
        ));
        assert_eq!(uploads(&store).len(), 1);
        drop(upload);
        assert!(uploads(&store).is_empty());

        assert!(matches!(
            Upload::begin(&store, "huge", MAX_FILE_BYTES + 1),
            Err(UploadError::TooLarge)
        ));
        assert!(uploads(&store).is_empty());
    }

    #[test]
    fn an_empty_file_is_complete_at_once() {
        let tmp = tempfile::tempdir().unwrap();
        let upload = Upload::begin(tmp.path(), "empty.txt", 0).unwrap();
        assert!(upload.is_complete());
        let path = upload.finish().unwrap();
        assert_eq!(fs::read(path).unwrap(), b"");
    }

    #[test]
    fn chunks_are_bounded_before_and_after_decoding() {
        use base64::engine::general_purpose::STANDARD;
        assert_eq!(
            decode_chunk(STANDARD.encode([5u8; 10]).as_bytes()).unwrap(),
            [5; 10]
        );
        assert!(matches!(
            decode_chunk(b"%%%"),
            Err(UploadError::InvalidBase64)
        ));
        let too_long = STANDARD.encode(vec![0u8; MAX_CHUNK_BYTES + 3]);
        assert!(matches!(
            decode_chunk(too_long.as_bytes()),
            Err(UploadError::ChunkTooLarge)
        ));
        assert!(decode_chunk(STANDARD.encode(vec![0u8; MAX_CHUNK_BYTES]).as_bytes()).is_ok());
    }

    /// Old uploads go before a new one starts: older than a day, then beyond
    /// the newest hundred. Links and other entries stay.
    #[test]
    fn old_uploads_are_removed_before_a_new_one() {
        let tmp = tempfile::tempdir().unwrap();
        let store = tmp.path().join("paste");
        paste::prepare_dir(&store).unwrap();
        let old = store.join("upload-20000101-000000-00000000");
        fs::create_dir(&old).unwrap();
        fs::write(old.join("x"), b"x").unwrap();
        let dir = fs::File::open(&old).unwrap();
        dir.set_modified(SystemTime::now() - MAX_AGE - Duration::from_secs(60))
            .unwrap();
        fs::write(store.join("upload-not-a-dir"), b"x").unwrap();
        fs::write(store.join("paste-image.png"), b"x").unwrap();
        for i in 0..=MAX_KEPT {
            fs::create_dir(store.join(format!("upload-20990101-000000-{i:08}"))).unwrap();
        }

        let upload = Upload::begin(&store, "new.txt", 0).unwrap();
        let path = upload.finish().unwrap();

        assert!(!old.exists());
        assert!(store.join("upload-not-a-dir").exists());
        assert!(store.join("paste-image.png").exists());
        assert!(path.exists());
        // Of the 101 young directories the newest 100 remain, then the new
        // one; the file named like one counts in `uploads` too.
        assert_eq!(uploads(&store).len(), MAX_KEPT + 2);
    }
}

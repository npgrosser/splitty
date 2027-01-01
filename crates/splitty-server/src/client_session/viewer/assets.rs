//! An HTML resource supplement is a separate, bounded read: of several files in
//! one answer, or of a single one. The document name must match the pane, and
//! every open is relative to an already open directory.
use super::{chunk, viewer_path_is_valid, Answer, Code, ConnectionBudget, Position};
#[cfg(unix)]
use nix::errno::Errno;
use splitty_core::protocol::html_assets::{self, Request, Single};
#[cfg(unix)]
use std::fs::File;

#[cfg(unix)]
fn child(parent: &File, name: &str, directory: bool) -> Result<File, Errno> {
    use nix::{
        fcntl::{openat, OFlag},
        sys::stat::Mode,
    };
    use std::os::fd::{AsRawFd, FromRawFd};
    if name.is_empty() || matches!(name, "." | "..") || name.contains('/') {
        return Err(Errno::EINVAL);
    }
    let mut flags = OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW;
    if directory {
        // Traversal need not give permission to list a directory. Keep
        // O_DIRECTORY alongside O_PATH so a link itself cannot be opened.
        flags |= OFlag::O_DIRECTORY;
        #[cfg(target_os = "linux")]
        {
            flags |= OFlag::O_PATH;
        }
        #[cfg(target_os = "macos")]
        {
            flags |= OFlag::O_SEARCH;
        }
    } else {
        flags |= OFlag::O_RDONLY | OFlag::O_NONBLOCK | OFlag::O_NOCTTY;
    }
    let fd = openat(Some(parent.as_raw_fd()), name, flags, Mode::empty())?;
    // SAFETY: openat returned a new descriptor owned by this File alone.
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(unix)]
fn open_below(root: &File, path: &str, directory: bool) -> Result<File, Errno> {
    let mut dir = root.try_clone().map_err(|_| Errno::last())?;
    let mut components = path.split('/').peekable();
    while let Some(part) = components.next() {
        dir = child(&dir, part, directory || components.peek().is_some())?;
    }
    Ok(dir)
}

/// The granted directory, and the document's path below it once that is the
/// version the request names.
#[cfg(unix)]
fn verified(request: &Request) -> Result<(File, &str), Code> {
    let Request {
        document,
        document_version,
        root,
        sources,
        file,
        ..
    } = request;
    let is_too_long = |source: &String| source.len() > html_assets::SRC_LIMIT;
    if !viewer_path_is_valid(root)
        || root.ends_with('/')
        || !viewer_path_is_valid(document)
        || !html_assets::contains(root, document)
        || !document.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")
        })
        || sources.len() > html_assets::COUNT
        || sources.iter().any(is_too_long)
        || file
            .as_ref()
            .is_some_and(|file| !sources.is_empty() || is_too_long(&file.source))
    {
        return Err(Code::Invalid);
    }
    let dir = open_below(
        &File::open("/").map_err(|_| Code::Unreadable)?,
        &root[1..],
        true,
    )
    .map_err(|_| Code::Unreadable)?;
    let relative = &document[root.len() + 1..];
    let metadata = open_below(&dir, relative, false)
        .ok()
        .and_then(|f| f.metadata().ok())
        .filter(|m| m.is_file())
        .ok_or(Code::Unreadable)?;
    if super::file_version(&metadata) != *document_version {
        return Err(Code::Changed);
    }
    Ok((dir, relative))
}

/// The files of `sources` that can be had, as a JSON map.
#[cfg(unix)]
fn supplement(request: &Request) -> Result<Vec<u8>, Code> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use std::collections::BTreeMap;
    let (dir, relative) = verified(request)?;
    let mut assets = BTreeMap::new();
    let mut left = html_assets::TOTAL;
    for src in &request.sources {
        let Ok(path) = html_assets::locate(relative, src) else {
            continue;
        };
        let Ok(file) = open_below(&dir, &path, false) else {
            continue;
        };
        let Ok(meta) = file.metadata() else {
            continue;
        };
        if !meta.is_file() || meta.len() > left.min(html_assets::SINGLE) as u64 {
            continue;
        }
        let Ok(bytes) = super::files::read_at(&file, 0, meta.len()) else {
            continue;
        };
        left -= bytes.len();
        if html_assets::mime(&path, &bytes).is_some() {
            assets.insert(src, STANDARD.encode(bytes));
        }
    }
    serde_json::to_vec(&assets).map_err(|_| Code::Unreadable)
}

/// A chunk of one file. The whole file is read and checked for each: nothing is
/// kept in between, and its content decides whether any of it may be returned.
#[cfg(unix)]
fn single(
    at: &Position,
    request: &Request,
    file: &Single,
    budget: &ConnectionBudget,
) -> Result<Answer, Code> {
    let (dir, relative) = verified(request)?;
    let path = html_assets::locate(relative, &file.source).map_err(|_| Code::Invalid)?;
    let opened = open_below(&dir, &path, false).map_err(|error| match error {
        Errno::ENOENT => Code::NotFound,
        _ => Code::Unreadable,
    })?;
    let metadata = opened.metadata().map_err(|_| Code::Unreadable)?;
    if !metadata.is_file() {
        return Err(Code::NotAFile);
    }
    let size = metadata.len();
    if size > file.max_bytes.min(html_assets::FILE_BYTES as u64) {
        return Err(Code::TooLarge);
    }
    let version = super::file_version(&metadata);
    if at.offset == 0 && at.if_version.as_deref() == Some(version.as_str()) {
        return Ok(Answer::Unchanged { version });
    }
    let _whole = usize::try_from(size)
        .ok()
        .and_then(|size| budget.reserve(size, false).ok())
        .ok_or(Code::Busy)?;
    let bytes = super::files::read_at(&opened, 0, size).map_err(|error| match error.kind() {
        std::io::ErrorKind::UnexpectedEof => Code::Changed,
        _ => Code::Unreadable,
    })?;
    let after = opened.metadata().map_err(|_| Code::Unreadable)?;
    if super::file_version(&after) != version {
        return Err(Code::Changed);
    }
    if html_assets::mime(&path, &bytes).is_none() {
        return Err(Code::Invalid);
    }
    Ok(chunk(at, size, version, budget, |offset, len| {
        let start = offset as usize;
        Ok(bytes[start..start + len as usize].to_vec())
    }))
}

#[cfg(not(unix))]
fn single(_: &Position, _: &Request, _: &Single, _: &ConnectionBudget) -> Result<Answer, Code> {
    Err(Code::Invalid)
}

#[cfg(not(unix))]
fn supplement(_: &Request) -> Result<Vec<u8>, Code> {
    Err(Code::Invalid)
}

pub(super) fn read(at: &Position, request: &Request, budget: &ConnectionBudget) -> Answer {
    use sha2::{Digest, Sha256};
    if let Some(file) = &request.file {
        return single(at, request, file, budget).unwrap_or_else(Answer::Failed);
    }
    let Ok(_lease) = budget.reserve(4 * html_assets::TOTAL, false) else {
        return Answer::Failed(Code::Busy);
    };
    let bytes = match supplement(request) {
        Ok(bytes) => bytes,
        Err(code) => return Answer::Failed(code),
    };
    let version = format!("a-{}", hex::encode(Sha256::digest(&bytes)));
    chunk(at, bytes.len() as u64, version, budget, |offset, len| {
        let start = offset as usize;
        Ok(bytes[start..start + len as usize].to_vec())
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn resources_below_a_searchable_directory_do_not_require_listing_it() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let hidden = temp.path().join("private");
        fs::create_dir(&hidden).unwrap();
        fs::write(hidden.join("style.css"), "html{}").unwrap();
        fs::set_permissions(&hidden, fs::Permissions::from_mode(0o100)).unwrap();
        let resource = open_below(
            &File::open(temp.path()).unwrap(),
            "private/style.css",
            false,
        );
        fs::set_permissions(&hidden, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(resource.is_ok());
    }

    #[test]
    fn limits_apply_across_resource_types() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let file = root.join("page.html");
        std::fs::write(&file, "<p>report").unwrap();
        let bytes = vec![b' '; html_assets::SINGLE];
        std::fs::write(root.join("a.js"), &bytes).unwrap();
        std::fs::write(root.join("b.css"), &bytes).unwrap();
        std::fs::write(root.join("c.woff"), b"wOFFfont").unwrap();
        let read = Request {
            document: file.to_str().unwrap().into(),
            document_version: super::super::file_version(&std::fs::metadata(&file).unwrap()),
            root: root.to_str().unwrap().into(),
            sources: vec!["a.js".into(), "b.css".into(), "c.woff".into()],
            file: None,
            ticket: Default::default(),
        };
        let reply = supplement(&read).unwrap();
        let assets: serde_json::Value = serde_json::from_slice(&reply).unwrap();
        assert!(assets["a.js"].is_string() && assets["b.css"].is_string());
        assert!(assets.get("c.woff").is_none());
    }
}

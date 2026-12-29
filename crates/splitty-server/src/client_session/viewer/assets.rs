//! An HTML resource supplement is a separate, bounded read. The document name
//! must match the pane, and every open is relative to an already open directory.
use super::{chunk, viewer_path_is_valid, Answer, Code, ConnectionBudget, Position};
use splitty_core::protocol::html_assets::{self, Request};
#[cfg(unix)]
use std::fs::File;

#[cfg(unix)]
fn child(parent: &File, name: &str, directory: bool) -> Option<File> {
    use nix::{
        fcntl::{openat, OFlag},
        sys::stat::Mode,
    };
    use std::os::fd::{AsRawFd, FromRawFd};
    if name.is_empty() || matches!(name, "." | "..") || name.contains('/') {
        return None;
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
    let fd = openat(Some(parent.as_raw_fd()), name, flags, Mode::empty()).ok()?;
    // SAFETY: openat returned a new descriptor owned by this File alone.
    Some(unsafe { File::from_raw_fd(fd) })
}

#[cfg(unix)]
fn open_below(root: &File, path: &str, directory: bool) -> Option<File> {
    let mut dir = root.try_clone().ok()?;
    let mut components = path.split('/').peekable();
    while let Some(part) = components.next() {
        dir = child(&dir, part, directory || components.peek().is_some())?;
    }
    Some(dir)
}

#[cfg(unix)]
fn supplement(request: &Request) -> Result<Vec<u8>, Code> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use std::collections::BTreeMap;
    let Request {
        document,
        document_version,
        root,
        sources,
        ..
    } = request;
    if !viewer_path_is_valid(root)
        || root.ends_with('/')
        || !viewer_path_is_valid(document)
        || !html_assets::contains(root, document)
        || !document.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")
        })
        || sources.len() > html_assets::COUNT
        || sources.iter().any(|s| s.len() > html_assets::SRC_LIMIT)
    {
        return Err(Code::Invalid);
    }
    let dir = open_below(
        &File::open("/").map_err(|_| Code::Unreadable)?,
        &root[1..],
        true,
    )
    .ok_or(Code::Unreadable)?;
    let relative = &document[root.len() + 1..];
    let metadata = open_below(&dir, relative, false)
        .and_then(|f| f.metadata().ok())
        .filter(|m| m.is_file())
        .ok_or(Code::Unreadable)?;
    if super::file_version(&metadata) != *document_version {
        return Err(Code::Changed);
    }
    let mut assets = BTreeMap::new();
    let mut left = html_assets::TOTAL;
    for src in sources {
        let Some(path) = resolve(relative, src) else {
            continue;
        };
        let Some(file) = open_below(&dir, &path, false) else {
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

/// Resolve the reference lexically within the grant, before touching disk.
#[cfg(unix)]
fn resolve(document: &str, src: &str) -> Option<String> {
    let path = src.trim().split(['?', '#']).next()?;
    let path = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()?;
    if path.starts_with('/')
        || path.contains([':', '?', '#', '\\'])
        || path.chars().any(char::is_control)
    {
        return None;
    }
    let mut parts: Vec<_> = document.split('/').collect();
    parts.pop();
    for part in path.split('/') {
        match part {
            ".." => {
                parts.pop()?;
            }
            "." => {}
            "" => return None,
            _ => parts.push(part),
        }
    }
    let path = parts.join("/");
    html_assets::kind(&path).map(|_| path)
}

#[cfg(not(unix))]
fn supplement(_: &Request) -> Result<Vec<u8>, Code> {
    Err(Code::Invalid)
}

pub(super) fn read(at: &Position, request: &Request, budget: &ConnectionBudget) -> Answer {
    use sha2::{Digest, Sha256};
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
        assert!(resource.is_some());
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
            generation: 1,
        };
        let reply = supplement(&read).unwrap();
        let assets: serde_json::Value = serde_json::from_slice(&reply).unwrap();
        assert!(assets["a.js"].is_string() && assets["b.css"].is_string());
        assert!(assets.get("c.woff").is_none());
    }

    #[test]
    fn only_relative_references_beneath_the_grant() {
        for src in [
            "../../a.png",
            "%2e%2e/../a.png",
            "//host/a.png",
            "%2Fetc/a.png",
            "file:a.png",
            "a.svg",
            "a.js%3Fother.txt",
            r"..\a.png",
            "https://host/a.png",
        ] {
            assert_eq!(resolve("reports/a.htm", src), None, "{src}");
        }
        assert_eq!(
            resolve("reports/a.htm", "../art/a%20b.PNG?v=2#x").as_deref(),
            Some("art/a b.PNG")
        );
    }
}

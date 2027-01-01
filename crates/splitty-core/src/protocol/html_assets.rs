//! Static resources for a trusted HTML file. All paths here use the service's Unix syntax,
//! including when the window runs on Windows.
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// The limits of an answer that holds several files.
pub const COUNT: usize = 32;
pub const SINGLE: usize = 2 * 1024 * 1024;
pub const TOTAL: usize = 4 * 1024 * 1024;
/// The limits where each file is read by itself: how many a window holds for
/// one document, the largest one, and all of them together.
pub const FILES: usize = 128;
pub const FILE_BYTES: usize = 8 * 1024 * 1024;
pub const DOCUMENT_BYTES: usize = 32 * 1024 * 1024;
pub const SRC_LIMIT: usize = 1024;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub document: String,
    pub document_version: String,
    pub root: String,
    pub sources: Vec<String>,
    /// Asks for this one file in place of `sources`, and for its plain bytes
    /// (`viewer-html-assets-v2`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<Single>,
    /// Identifies the local read for late replies. Never sent to the server.
    #[serde(skip)]
    pub ticket: Ticket,
}

/// One local read, which its reader can give up between two chunks.
#[derive(Clone, Debug, Default)]
pub struct Ticket(Arc<AtomicBool>);

impl Ticket {
    pub fn give_up(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_given_up(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

impl PartialEq for Ticket {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Ticket {}

/// One file that a document names.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Single {
    pub source: String,
    /// A larger file is refused, as is one over [`FILE_BYTES`].
    pub max_bytes: u64,
}

/// Why a reference leads to no file that a document may have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unresolved {
    /// It names no file: another scheme, another host, or nothing.
    NoFile,
    Absolute,
    /// It leaves the granted directory.
    Outside,
    /// Not a kind of file that documents may have, or not a plain name.
    Unsupported,
}

/// Where `source` leads from the document at `document`: both that path and
/// the result are relative to the granted directory. It looks at no disk.
pub fn locate(document: &str, source: &str) -> Result<String, Unresolved> {
    let path = source.trim().split(['?', '#']).next().unwrap_or_default();
    let scheme = path.split('/').next().is_some_and(|it| it.contains(':'));
    if path.is_empty() || scheme || path.starts_with("//") {
        return Err(Unresolved::NoFile);
    }
    let path = percent_decode_str(path)
        .decode_utf8()
        .map_err(|_| Unresolved::Unsupported)?;
    if path.starts_with('/') {
        return Err(Unresolved::Absolute);
    }
    if path.contains([':', '?', '#', '\\']) || path.chars().any(char::is_control) {
        return Err(Unresolved::Unsupported);
    }
    let mut parts: Vec<_> = document.split('/').collect();
    parts.pop();
    for part in path.split('/') {
        match part {
            ".." => {
                parts.pop().ok_or(Unresolved::Outside)?;
            }
            "." => {}
            "" => return Err(Unresolved::Unsupported),
            _ => parts.push(part),
        }
    }
    let path = parts.join("/");
    kind(&path).ok_or(Unresolved::Unsupported)?;
    Ok(path)
}

/// The path that the part of an address below the granted directory names. An
/// engine has resolved it by then.
pub fn requested(address: &str) -> Option<String> {
    let path = address.split(['?', '#']).next()?;
    let path = percent_decode_str(path).decode_utf8().ok()?;
    Some(path.into_owned())
}

/// A path as the part of an address that leads back to it with [`requested`].
pub fn address(path: &str) -> String {
    const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'/')
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    utf8_percent_encode(path, ESCAPED).to_string()
}

pub fn parent(path: &str) -> Option<&str> {
    path.rsplit_once('/')
        .map(|(dir, _)| dir)
        .filter(|dir| !dir.is_empty())
}

pub fn contains(root: &str, path: &str) -> bool {
    !root.is_empty()
        && path
            .strip_prefix(root)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

pub fn raster(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [137, 80, 78, 71, 13, 10, 26, 10, ..] => Some("png"),
        [0xff, 0xd8, 0xff, ..] => Some("jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Script,
    Style,
    Font,
}

/// Of the file itself: a folder's name may hold anything, also `#` and `?`.
fn extension(path: &str) -> Option<String> {
    let name = path.rsplit('/').next()?;
    Some(name.rsplit_once('.')?.1.to_ascii_lowercase())
}

/// What the file at this path is, which is no reference with a query.
pub fn kind(path: &str) -> Option<Kind> {
    match extension(path)?.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" => Some(Kind::Image),
        "js" | "mjs" => Some(Kind::Script),
        "css" => Some(Kind::Style),
        "woff" | "woff2" | "ttf" | "otf" => Some(Kind::Font),
        _ => None,
    }
}

/// Both ends check the declared type before passing bytes to a decoder.
pub fn mime(path: &str, bytes: &[u8]) -> Option<&'static str> {
    let text = || !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok();
    match extension(path)?.as_str() {
        "png" if raster(bytes) == Some("png") => Some("image/png"),
        "jpg" | "jpeg" if raster(bytes) == Some("jpeg") => Some("image/jpeg"),
        "gif" if raster(bytes) == Some("gif") => Some("image/gif"),
        "webp" if raster(bytes) == Some("webp") => Some("image/webp"),
        "js" | "mjs" if text() => Some("text/javascript"),
        "css" if text() => Some("text/css"),
        "woff" if bytes.starts_with(b"wOFF") => Some("font/woff"),
        "woff2" if bytes.starts_with(b"wOF2") => Some("font/woff2"),
        "otf" if bytes.starts_with(b"OTTO") => Some("font/otf"),
        "ttf" if bytes.starts_with(&[0, 1, 0, 0]) || bytes.starts_with(b"true") => Some("font/ttf"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_relative_references_beneath_the_grant() {
        use Unresolved::{Absolute, NoFile, Outside, Unsupported};
        for (source, why) in [
            ("../../a.png", Outside),
            ("%2e%2e/../a.png", Outside),
            ("//host/a.png", NoFile),
            ("https://host/a.png", NoFile),
            ("file:a.png", NoFile),
            ("data:image/png;base64,AA==", NoFile),
            ("#part", NoFile),
            (" ", NoFile),
            ("/etc/a.png", Absolute),
            ("%2Fetc/a.png", Absolute),
            ("a.svg", Unsupported),
            ("secrets.env", Unsupported),
            ("a.js%3Fother.txt", Unsupported),
            (r"..\a.png", Unsupported),
            ("b//a.png", Unsupported),
            ("a%00.png", Unsupported),
        ] {
            assert_eq!(locate("reports/a.htm", source), Err(why), "{source}");
        }
        // The name of a folder above says nothing of the file's kind.
        for folder in ["lib.js#1", "a.png?v"] {
            let document = format!("{folder}/a.htm");
            let found = locate(&document, "example.txt");
            assert_eq!(found, Err(Unsupported), "{folder}");
            let path = format!("{folder}/example.txt");
            assert_eq!(mime(&path, b"text"), None);
            assert_eq!(locate(&document, "b.js"), Ok(format!("{folder}/b.js")));
        }
        let found = locate("reports/a.htm", "../art/a%20b.PNG?v=2#x");
        assert_eq!(found.as_deref(), Ok("art/a b.PNG"));
    }

    #[test]
    fn an_address_leads_back_to_its_file() {
        for path in [
            "a.png",
            "art/Übersicht 100%.png",
            "a&b/c+d='1'.js",
            "b.js#1/c?:.js",
        ] {
            assert_eq!(requested(&address(path)).as_deref(), Some(path));
        }
        assert_eq!(
            address("docs/2027-01_a~b/index.html"),
            "docs/2027-01_a~b/index.html"
        );
    }
}

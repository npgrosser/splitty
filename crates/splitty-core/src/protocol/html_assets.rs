//! Static resources for a trusted HTML file. All paths here use the service's Unix syntax,
//! including when the window runs on Windows.
use serde::{Deserialize, Serialize};

pub const COUNT: usize = 32;
pub const SINGLE: usize = 2 * 1024 * 1024;
pub const TOTAL: usize = 4 * 1024 * 1024;
pub const SRC_LIMIT: usize = 1024;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub document: String,
    pub document_version: String,
    pub root: String,
    pub sources: Vec<String>,
    /// Identifies the local read for late replies. Never sent to the server.
    #[serde(skip)]
    pub generation: u64,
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

fn extension(source: &str) -> Option<String> {
    let path = source.split(['?', '#']).next()?;
    Some(path.rsplit_once('.')?.1.to_ascii_lowercase())
}

pub fn kind(source: &str) -> Option<Kind> {
    match extension(source)?.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" => Some(Kind::Image),
        "js" | "mjs" => Some(Kind::Script),
        "css" => Some(Kind::Style),
        "woff" | "woff2" | "ttf" | "otf" => Some(Kind::Font),
        _ => None,
    }
}

/// Both ends check the declared type before passing bytes to a decoder.
pub fn mime(source: &str, bytes: &[u8]) -> Option<&'static str> {
    let text = || !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok();
    match extension(source)?.as_str() {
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

//! The local files that an HTML document names. They are found in its text, and
//! a linked stylesheet adds images and fonts of its own. The document stays as
//! it is: the engine and the rendered view look the files up by their paths.
use super::*;
use crate::web_view::html::{refer, File, Files, Reference};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use html_assets::{Kind, Unresolved};
use regex::Regex;
use std::{borrow::Cow, collections::BTreeMap};

/// How many missing files are told apart. Further ones change nothing.
const MAX_MISSING: usize = 128;

/// Why a document does without a file that it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace::viewer) enum Why {
    NotFound,
    Unreadable,
    Content,
    Kind,
    Absolute,
    Outside,
    TooLarge,
    /// The files before it have taken the room that a document has.
    NoRoom,
    TooMany,
    /// A service that sends several at once does not say why one is missing.
    NotSent,
}

impl Why {
    fn of(code: &str, had_all_room: bool) -> Self {
        match code {
            "not_found" => Self::NotFound,
            "too_large" if had_all_room => Self::TooLarge,
            "too_large" => Self::NoRoom,
            "invalid" => Self::Content,
            _ => Self::Unreadable,
        }
    }

    pub(super) fn text(self) -> &'static str {
        match self {
            Self::NotFound => "not found",
            Self::Unreadable => "could not be read (links are not followed)",
            Self::Content => "its content does not match its name",
            Self::Kind => "this kind of file is not loaded",
            Self::Absolute => "absolute paths are not loaded",
            Self::Outside => "outside the trusted folder",
            Self::TooLarge => "larger than 8 MiB",
            Self::NoRoom => "over the limit of 32 MiB for one page",
            Self::TooMany => "over the limit of files for one page",
            Self::NotSent => {
                "missing, or over this host's limits of 2 MiB per file and 4 MiB in all"
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workspace::viewer) struct Missing {
    pub source: String,
    pub why: Why,
}

/// A file with the version that the service gave it.
#[derive(Clone)]
pub(super) struct Held {
    version: String,
    file: File,
}
pub(super) type Kept = BTreeMap<String, Held>;

pub(super) fn size(kept: &Kept) -> usize {
    kept.values().map(|held| held.file.bytes().len()).sum()
}

/// The files of two versions of a document, the `newer` ones first, as far as
/// one document has room.
pub(super) fn join(newer: Kept, older: Kept) -> Kept {
    let mut left = html_assets::DOCUMENT_BYTES.saturating_sub(size(&newer));
    let mut all = newer;
    for (path, held) in older {
        let bytes = held.file.bytes().len();
        if all.len() < html_assets::FILES && bytes <= left && !all.contains_key(&path) {
            left -= bytes;
            all.insert(path, held);
        }
    }
    all
}

/// What a document names, and what has come of it so far.
pub(super) struct Collection {
    /// The document's path below the granted folder.
    document: String,
    limit: usize,
    wanted: Vec<Reference>,
    /// How many of them are settled.
    settled: usize,
    left: usize,
    held: Kept,
    missing: Vec<Missing>,
}

impl Collection {
    /// The files that the text names; only its images where no engine runs it.
    pub(super) fn new(document: &str, html: &str, engine: bool, limit: usize) -> Self {
        let mut this = Self {
            document: document.to_owned(),
            limit,
            wanted: Vec::new(),
            settled: 0,
            left: html_assets::DOCUMENT_BYTES,
            held: Kept::new(),
            missing: Vec::new(),
        };
        references(html, engine, &mut |source, kind| this.add(source, kind));
        this
    }

    fn add(&mut self, source: &str, kind: Kind) {
        let why = match refer(&self.document, source, kind) {
            Ok(it) if self.wanted.iter().any(|known| known.path == it.path) => return,
            Ok(it) if self.wanted.len() < self.limit => return self.wanted.push(it),
            Ok(_) => Why::TooMany,
            Err(Unresolved::NoFile) => return,
            Err(Unresolved::Absolute) => Why::Absolute,
            Err(Unresolved::Outside) => Why::Outside,
            Err(Unresolved::Unsupported) => Why::Kind,
        };
        self.miss(source, why);
    }

    fn miss(&mut self, source: &str, why: Why) {
        let is_known = self.missing.iter().any(|it| it.source == source);
        if !is_known && self.missing.len() < MAX_MISSING {
            self.missing.push(Missing {
                source: source.chars().take(200).collect(),
                why,
            });
        }
    }

    pub(super) fn sources(&self) -> Vec<String> {
        self.wanted.iter().map(|it| it.source.clone()).collect()
    }

    /// The file to ask for next, and how large it may be.
    pub(super) fn next(&self) -> Option<html_assets::Single> {
        let next = self.wanted.get(self.settled)?;
        Some(html_assets::Single {
            source: next.source.clone(),
            max_bytes: self.room() as u64,
        })
    }

    pub(super) fn next_path(&self) -> Option<&str> {
        self.wanted.get(self.settled).map(|it| it.path.as_str())
    }

    fn room(&self) -> usize {
        self.left.min(html_assets::FILE_BYTES)
    }

    /// The file that was asked for is there, or is missing because of this.
    pub(super) fn settle(&mut self, result: Result<Held, &str>) {
        let Some(wanted) = self.wanted.get(self.settled).cloned() else {
            return;
        };
        self.settled += 1;
        let room = self.room();
        let why = match result {
            Ok(held) if held.file.bytes().len() <= room => {
                self.left -= held.file.bytes().len();
                if let Some(css) = held.file.stylesheet() {
                    self.follow(&wanted.source, css);
                }
                self.held.insert(wanted.path, held);
                return;
            }
            Ok(_) => Why::NoRoom,
            Err(code) => Why::of(code, room == html_assets::FILE_BYTES),
        };
        self.miss(&wanted.source, why);
    }

    /// Adds what a stylesheet names, which starts from its own place.
    fn follow(&mut self, sheet: &str, css: &str) {
        let parent = sheet
            .split(['?', '#'])
            .next()
            .and_then(|path| path.rsplit_once('/'));
        css_references(css, &mut |source, kind| {
            // Only what names a file has a place to start from.
            let is_relative = html_assets::locate("", source) != Err(Unresolved::NoFile)
                && !source.trim_start().starts_with('/');
            match parent.filter(|_| is_relative) {
                Some((dir, _)) => self.add(&format!("{dir}/{}", source.trim()), kind),
                None => self.add(source, kind),
            }
        });
    }

    /// Settles all files at once by a map of them. Where a stylesheet adds some,
    /// they are left, and take another map of all.
    ///
    /// # Errors
    ///
    /// Fails for what is no such map.
    pub(super) fn settle_map(&mut self, reply: &[u8]) -> Result<(), serde_json::Error> {
        let mut data = serde_json::from_slice::<HashMap<String, String>>(reply)?;
        let asked = self.wanted.len();
        self.left = html_assets::TOTAL;
        // An earlier map lacked what stylesheets have added since.
        self.held.clear();
        self.missing.retain(|it| it.why != Why::NotSent);
        self.settled = 0;
        while self.settled < asked {
            let Reference { source, path } = self.wanted[self.settled].clone();
            let file = data
                .remove(&source)
                .filter(|it| it.len() <= 2 * html_assets::SINGLE)
                .and_then(|it| STANDARD.decode(it).ok())
                .filter(|bytes| bytes.len() <= self.left.min(html_assets::SINGLE))
                .and_then(|bytes| File::new(&path, &bytes));
            match file {
                Some(file) => self.settle(Ok(Held {
                    version: String::new(),
                    file,
                })),
                None => {
                    self.settled += 1;
                    self.miss(&source, Why::NotSent);
                }
            }
        }
        Ok(())
    }

    pub(super) fn is_settled(&self) -> bool {
        self.settled == self.wanted.len()
    }

    pub(super) fn files(&self) -> Files {
        let files = self.held.iter();
        files
            .map(|(path, held)| (path.clone(), held.file.clone()))
            .collect()
    }

    /// What has come so far, for another version of the document.
    pub(super) fn into_parts(self) -> (Kept, Vec<Missing>) {
        (self.held, self.missing)
    }
}

impl Held {
    /// What the service has sent for the file at `path`.
    pub(super) fn new(path: &str, version: String, bytes: &[u8]) -> Option<Self> {
        let file = File::new(path, bytes)?;
        Some(Self { version, file })
    }

    pub(super) fn version(&self) -> &str {
        &self.version
    }
}

fn css_references(css: &str, found: &mut dyn FnMut(&str, Kind)) {
    static URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)/\*.*?\*/|\burl\(\s*(?:"([^"]+)"|'([^']+)'|([^\s"')]+))\s*\)"#).unwrap()
    });
    for matched in URL.captures_iter(css) {
        let Some(value) = (1..=3).find_map(|i| matched.get(i)) else {
            continue;
        };
        let source = value.as_str();
        // An `@import` is not followed. Anything else is an image.
        let path = source.split(['?', '#']).next().unwrap_or_default();
        match html_assets::kind(path.trim_end()) {
            Some(Kind::Style) => {}
            Some(Kind::Font) => found(source, Kind::Font),
            _ => found(source, Kind::Image),
        }
    }
}

/// The value of an attribute, in which characters can be written by name.
fn unescape(value: &str) -> Cow<'_, str> {
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"&(?:(amp|lt|gt|quot|apos)|#([0-9]{1,7})|#[xX]([0-9a-fA-F]{1,6}));").unwrap()
    });
    ENTITY.replace_all(value, |found: &regex::Captures<'_>| {
        let number = |index, radix| {
            let digits = found.get(index)?.as_str();
            char::from_u32(u32::from_str_radix(digits, radix).ok()?)
        };
        let character = match found.get(1).map(|name| name.as_str()) {
            Some("amp") => Some('&'),
            Some("lt") => Some('<'),
            Some("gt") => Some('>'),
            Some("quot") => Some('"'),
            Some(_) => Some('\''),
            None => number(2, 10).or_else(|| number(3, 16)),
        };
        character.map_or_else(|| found[0].to_owned(), String::from)
    })
}

/// Tells of each file that the text names, in its order.
fn references(html: &str, engine: bool, found: &mut dyn FnMut(&str, Kind)) {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)<!--.*?-->|<([a-z][a-z0-9:-]*)\b(?:[^<>"']|"[^"]*"|'[^']*')*>"#).unwrap()
    });
    static ATTR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\s+([^\s=/>]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>\x60]+))"#).unwrap()
    });
    static END_SCRIPT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</script\s*>").unwrap());
    static END_STYLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</style\s*>").unwrap());
    let mut cursor = 0;
    while let Some(tag) = TAG.captures_at(html, cursor) {
        let span = tag.get(0).unwrap();
        cursor = span.end();
        let Some(name) = tag.get(1) else { continue };
        let name = name.as_str().to_ascii_lowercase();
        let mut link = None;
        let mut stylesheet = false;
        for attr in ATTR.captures_iter(span.as_str()) {
            let Some(value) = (2..=4).find_map(|i| attr.get(i)) else {
                continue;
            };
            let attr_name = attr[1].to_ascii_lowercase();
            if attr_name == "style" && engine {
                css_references(&unescape(value.as_str()), found);
            } else if attr_name == "rel" {
                stylesheet = value
                    .as_str()
                    .split_ascii_whitespace()
                    .any(|s| s.eq_ignore_ascii_case("stylesheet"));
            } else if link.is_none()
                && matches!(
                    (name.as_str(), attr_name.as_str()),
                    ("img" | "script", "src") | ("link", "href")
                )
            {
                link = Some(value);
            }
        }
        let kind = match name.as_str() {
            "img" => Some(Kind::Image),
            "script" if engine => Some(Kind::Script),
            "link" if engine && stylesheet => Some(Kind::Style),
            _ => None,
        };
        if let Some((value, kind)) = link.zip(kind) {
            found(&unescape(value.as_str()), kind);
        }
        // Never interpret strings in scripts as extra file requests.
        let end = match name.as_str() {
            "script" => &END_SCRIPT,
            "style" => &END_STYLE,
            _ => continue,
        };
        let Some(close) = end.find_at(html, cursor) else {
            break;
        };
        if name == "style" && engine {
            css_references(&html[cursor..close.start()], found);
        }
        cursor = close.end();
    }
}

#[cfg(test)]
mod tests {
    use super::{html_assets, join, size, Collection, Held, Kept, Why, STANDARD};
    use base64::Engine as _;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

    fn held(path: &str, bytes: &[u8]) -> Held {
        Held::new(path, "f-1".into(), bytes).unwrap()
    }

    fn missing(collection: &Collection) -> Vec<(&str, Why)> {
        let missing = collection.missing.iter();
        missing.map(|it| (it.source.as_str(), it.why)).collect()
    }

    #[test]
    fn only_literal_references_of_the_right_kind_are_requested() {
        let html = r#"<img src='a.png'><IMG alt="src='fake'" SRC = ../b.webp>
          <img data-src="skip"><img src="https://host/c.gif"><img src="/etc/passwd">
          <!-- <img src='comment.png'> --><script>let x="<img src='script.png'>"</script>
          <script src="lib.js?v=3"></script><script src='bad.png'></script>
          <link href="theme/base.css" rel="stylesheet"><link href="ignored.css">
          <style>/*url(skip.png)*/ @font-face {src:url('fonts/a.woff2')}</style>
          <div style="background:url(&quot;art.jpg&quot;)"></div><img src="./a.png?again">
          <img src="c&amp;d&#x2e;png"><img src="chart.svg"><img src="../../up.png">"#;
        let all = Collection::new("pages/a.html", html, true, 128);
        assert_eq!(
            all.sources(),
            [
                "a.png",
                "../b.webp",
                "lib.js?v=3",
                "theme/base.css",
                "fonts/a.woff2",
                "art.jpg",
                "c&d.png"
            ]
        );
        assert_eq!(
            missing(&all),
            [
                ("/etc/passwd", Why::Absolute),
                ("bad.png", Why::Kind),
                ("chart.svg", Why::Kind),
                ("../../up.png", Why::Outside)
            ]
        );
        let images = Collection::new("pages/a.html", html, false, 128);
        assert_eq!(images.sources(), ["a.png", "../b.webp", "c&d.png"]);
        let few = Collection::new("pages/a.html", html, true, 6);
        assert_eq!(few.sources().len(), 6);
        assert!(missing(&few).contains(&("c&d.png", Why::TooMany)));
    }

    #[test]
    fn a_stylesheet_adds_files_from_its_own_place() {
        let html = "<link rel=stylesheet href='../css/main.css?v=1'><img src=a.png>";
        let mut all = Collection::new("pages/a.html", html, true, 128);
        let css = "@import url(more.css); @font-face{src:url(../fonts/a.woff2)}
            p{background:url(data:image/png;base64,AA==)} b{background:url(/abs.png)}
            i{background:url(../pages/a.png)}";
        assert_eq!(all.next_path(), Some("css/main.css"));
        all.settle(Ok(held("css/main.css", css.as_bytes())));
        assert_eq!(all.next_path(), Some("pages/a.png"));
        all.settle(Ok(held("pages/a.png", PNG)));
        assert_eq!(all.next_path(), Some("fonts/a.woff2"));
        assert!(!all.is_settled());
        all.settle(Err("not_found"));
        assert!(all.is_settled() && all.next().is_none());
        assert_eq!(all.files().len(), 2);
        assert_eq!(
            missing(&all),
            [
                ("/abs.png", Why::Absolute),
                ("../css/../fonts/a.woff2", Why::NotFound)
            ]
        );
    }

    #[test]
    fn files_take_their_room_in_turn() {
        let html: String = (0..6).map(|i| format!("<img src={i}.png>")).collect();
        let mut all = Collection::new("a.html", &html, true, 128);
        let mut large = PNG.to_vec();
        large.resize(7 * 1024 * 1024, 0);
        for (index, room) in [8, 8, 8, 8].into_iter().enumerate() {
            assert_eq!(all.next().unwrap().max_bytes, room * 1024 * 1024);
            all.settle(Ok(held(&format!("{index}.png"), &large)));
        }
        // Four of them leave 4 MiB.
        assert_eq!(all.next().unwrap().max_bytes, 4 * 1024 * 1024);
        all.settle(Err("too_large"));
        // A smaller one still fits.
        all.settle(Ok(held("5.png", PNG)));
        assert!(all.is_settled());
        assert_eq!(all.files().len(), 5);
        assert_eq!(missing(&all), [("4.png", Why::NoRoom)]);
        let mut first = Collection::new("a.html", &html, true, 128);
        first.settle(Err("too_large"));
        assert_eq!(missing(&first), [("0.png", Why::TooLarge)]);
    }

    #[test]
    fn versions_that_follow_each_other_keep_no_more_than_one_has_room_for() {
        let mut large = PNG.to_vec();
        large.resize(html_assets::FILE_BYTES, 0);
        let mut kept = Kept::new();
        for version in 0..6 {
            let path = format!("{version}.png");
            let newer = Kept::from([(path.clone(), held(&path, &large))]);
            kept = join(newer, kept);
            assert!(kept.contains_key(&path));
            assert!(size(&kept) <= html_assets::DOCUMENT_BYTES);
        }
        assert_eq!(kept.len(), 4);
    }

    #[test]
    fn a_map_of_an_older_service_is_bounded_and_typed() {
        let html = "<script src=x.js></script><link rel=stylesheet href=m.css><img src=b.png>";
        let mut all = Collection::new("a.html", html, true, html_assets::COUNT);
        let css = STANDARD.encode("p{background:url(c.png)}");
        let mut map = serde_json::json!({"x.js": "/w==", "m.css": css, "extra.js": "YQ=="});
        all.settle_map(map.to_string().as_bytes()).unwrap();
        assert!(!all.is_settled());
        assert_eq!(all.sources(), ["x.js", "m.css", "b.png", "c.png"]);
        map["c.png"] = STANDARD.encode(PNG).into();
        all.settle_map(map.to_string().as_bytes()).unwrap();
        assert!(all.is_settled());
        let files = all.files();
        assert_eq!(files.keys().collect::<Vec<_>>(), ["c.png", "m.css"]);
        assert_eq!(
            missing(&all),
            [("x.js", Why::NotSent), ("b.png", Why::NotSent)]
        );
        assert!(all.settle_map(b"no map").is_err());
    }
}

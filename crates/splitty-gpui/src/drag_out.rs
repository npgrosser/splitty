//! Drags out of the window, into the file manager of the system or another
//! program. Both are only ever offered a copy.
//!
//! Files of this computer go by their paths. Files of a host are promised:
//! whatever takes them reads them through a [`Promise`], on threads that are not
//! the window's. That one never waits for a promise, because what answers it can
//! depend on what the window does meanwhile.
use gpui_kit::{
    point, px, App, Bounds, ExternalDragPayload, FileDragPaths, Modifiers, MouseButton,
    MouseMoveEvent, PlatformInput, Point, Window,
};
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod none;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(any(target_os = "macos", all(test, unix)))]
mod write;

#[cfg(target_os = "macos")]
use macos as system;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use none as system;
#[cfg(target_os = "windows")]
use windows as system;

/// A dragged item, or something below it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Relative, with `/` between its components, each of them a name that this
    /// system keeps as it is.
    pub path: String,
    pub is_folder: bool,
    pub size: u64,
}

/// Files that are read only once something has taken them.
pub(crate) trait Promise: Send + Sync + 'static {
    /// The dragged items alone, as they are on display. The only question on the
    /// window's thread, when the drag leaves the window: it must not wait.
    fn items(&self) -> Vec<Entry>;

    /// The same items in the same order, each folder followed by all below it.
    /// Blocks. It is asked at most once, after something has taken the drag and
    /// before any file is read.
    fn entries(&self) -> Result<Vec<Entry>, String>;

    /// Blocks. Up to `length` bytes of a file from `offset`, fewer only at its
    /// end. `entry` is a place in the list of [`Self::entries`], and `length` at
    /// most [`PART`]. Different files can be asked for at once.
    fn read(&self, entry: usize, offset: u64, length: usize) -> Result<Vec<u8>, String>;

    /// How it ended, once, on any thread. It can come while the others still
    /// wait, who then have nothing more to wait for.
    fn ended(&self, _: End) {}
}

/// What has become of a promise.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows")),
    allow(dead_code, reason = "this system asks for no promise")
)]
pub(crate) enum End {
    /// Something has taken all of it.
    Taken,
    /// Nobody has: the user cancelled the drag or the copy, or let go where
    /// nothing takes it or over the window it came from.
    Cancelled,
    /// It did not arrive as a whole. The app has to say so, because the system
    /// does not always do.
    Failed(String),
}

pub(crate) enum Take {
    /// Each with whether it is a folder.
    Files(Vec<(PathBuf, bool)>),
    Promise(Arc<dyn Promise>),
}

/// How much of a file is asked for at once, which is the most that a host reads.
pub(crate) const PART: usize = 1024 * 1024;

/// Whether this system takes such a drag from this window.
pub(crate) fn is_offered(promised: bool, window: &Window) -> bool {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(_) | RawWindowHandle::AppKit(_)) => true,
            Ok(RawWindowHandle::Wayland(_)) => !promised,
            _ => false,
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (promised, window);
        false
    }
}

/// What GPUI hands to the system. To be called by what
/// `external_drag_payload` is given, when the drag leaves the window.
pub(crate) fn payload(
    take: Take,
    window: &mut Window,
    cx: &mut App,
) -> Option<ExternalDragPayload> {
    match take {
        Take::Files(files) => {
            (!files.is_empty()).then(|| ExternalDragPayload::Files(FileDragPaths::new(files)))
        }
        Take::Promise(promise) => {
            let promised = Arc::new(Promised::new(promise));
            check(&promised.items, &promised.items)
                .and_then(|()| system::hand_over(promised.clone(), window, cx))
                .unwrap_or_else(|why| {
                    promised.end(End::Failed(why));
                    None
                })
        }
    }
}

/// To be called with every move of such a drag.
///
/// GPUI hands it over where the pointer leaves the rectangle of the window. What
/// lies in front of the window is within that, above all where the window fills
/// the screen, and a file that is let go there would land on what is covered.
pub(crate) fn moved(window: &mut Window, cx: &mut App) {
    fn is_inside(window: &Window) -> bool {
        let viewport = Bounds::new(Point::default(), window.viewport_size());
        viewport.contains(&window.mouse_position())
    }
    if is_inside(window) && system::is_covered(window.mouse_position(), window) {
        window.defer(cx, |window, cx| {
            // More than one element can have heard of the same move.
            if !is_inside(window) {
                return;
            }
            let outside = PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(-1.), px(-1.)),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            });
            window.dispatch_event(outside, cx);
        });
    }
}

/// The path that Windows has for an absolute one of a WSL distribution.
pub(crate) fn wsl_path(path: &str, distro: &str) -> Option<PathBuf> {
    let names = path.strip_prefix('/')?.split('/');
    let names = names.filter(|name| !name.is_empty());
    let mut full = String::from(r"\\wsl.localhost");
    for name in std::iter::once(distro).chain(names) {
        // Windows drops these from the end of a name, and finds another file or
        // none. That also keeps `.` and `..` out.
        if name.is_empty() || name.contains('/') || name.ends_with(['.', ' ']) {
            return None;
        }
        full.push('\\');
        full.extend(name.chars().map(|letter| match letter {
            // What no name on Windows can have is shown in the private use area.
            letter if is_illegal_on_windows(letter) => {
                char::from_u32(0xf000 + u32::from(letter)).unwrap_or(letter)
            }
            letter => letter,
        }));
    }
    Some(full.into())
}

/// A promise as the system asks it.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows")),
    allow(dead_code, reason = "this system asks for no promise")
)]
struct Promised {
    promise: Arc<dyn Promise>,
    items: Vec<Entry>,
    entries: OnceLock<Result<Vec<Entry>, String>>,
    has_ended: AtomicBool,
}

/// A part of a file.
#[derive(Debug, PartialEq, Eq)]
struct Part {
    bytes: Vec<u8>,
    /// The file ends with it.
    is_last: bool,
}

#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows")),
    allow(dead_code, reason = "this system asks for no promise")
)]
impl Promised {
    fn new(promise: Arc<dyn Promise>) -> Self {
        Self {
            items: promise.items(),
            promise,
            entries: OnceLock::new(),
            has_ended: AtomicBool::new(false),
        }
    }

    /// All that is promised. The first call blocks.
    fn entries(&self) -> Result<&[Entry], &str> {
        let entries = self.entries.get_or_init(|| {
            let entries = self.promise.entries()?;
            check(&entries, &self.items)?;
            Ok(entries)
        });
        entries.as_deref().map_err(String::as_str)
    }

    /// The part of a file at `position`. Blocks.
    ///
    /// Nothing but exactly the promised size is a whole file. One that ends
    /// before is cut off, and Explorer cuts off one that is longer and calls it
    /// complete.
    fn part(&self, entry: usize, position: u64) -> Result<Part, String> {
        let size = self.entries()?.get(entry).map(|entry| entry.size);
        let left = size.and_then(|size| size.checked_sub(position));
        let left = left.ok_or("There is no such part.")?;
        // One byte more than should be left shows whether the file ends there.
        let length = left.saturating_add(1).min(PART as u64);
        let bytes = self.promise.read(entry, position, length as usize)?;
        let count = bytes.len() as u64;
        let is_last = count == left && count < length;
        if is_last || (count == length && count <= left) {
            Ok(Part { bytes, is_last })
        } else {
            Err("The file has changed meanwhile.".to_owned())
        }
    }

    fn end(&self, end: End) {
        if !self.has_ended.swap(true, Ordering::AcqRel) {
            self.promise.ended(end);
        }
    }
}

/// Whether the system may be asked to make files by these names. They were
/// cleaned before, but the host that gave them is not trusted, so they are
/// looked at once more. A single bad one refuses all.
fn check(entries: &[Entry], items: &[Entry]) -> Result<(), String> {
    let mut items = items.iter();
    let mut known = HashSet::new();
    let mut folders = HashSet::new();
    for entry in entries {
        let refuse = |why: &str| Err(format!("\u{201c}{}\u{201d} {why}", entry.path));
        if !entry.path.split('/').all(is_name) {
            return refuse("cannot be the name of a file here.");
        }
        if !fits(&entry.path) {
            return refuse("is too long a path for a drag.");
        }
        // Names that differ only in case are one file here.
        let path = entry.path.to_lowercase();
        let is_expected = match path.rsplit_once('/') {
            Some((folder, _)) => folders.contains(folder),
            None => items
                .next()
                .is_some_and(|item| (&item.path, item.is_folder) == (&entry.path, entry.is_folder)),
        };
        if !is_expected {
            return refuse("is not what was dragged.");
        }
        if entry.is_folder {
            folders.insert(path.clone());
        }
        if !known.insert(path) {
            return refuse("is there twice.");
        }
    }
    match items.next() {
        Some(item) => Err(format!("\u{201c}{}\u{201d} is no longer there.", item.path)),
        None if known.is_empty() => Err("Nothing was dragged.".to_owned()),
        None => Ok(()),
    }
}

/// Whether this system makes one file of exactly this name, in the folder where
/// it is asked to.
fn is_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.contains('\0')
        && (cfg!(not(target_os = "windows")) || is_windows_name(name))
}

fn is_windows_name(name: &str) -> bool {
    /// Devices, also with an extension.
    const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    const PORTS: [&str; 2] = ["COM", "LPT"];
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_uppercase();
    let is_port = PORTS.iter().any(|port| {
        let mut number = stem.strip_prefix(port).unwrap_or_default().chars();
        matches!(
            (number.next(), number.next()),
            (Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None)
        )
    });
    !name.ends_with(['.', ' '])
        && !name.contains(is_illegal_on_windows)
        && !name.contains('/')
        && !RESERVED.contains(&stem.as_str())
        && !is_port
}

/// Apart from `/`, which no system has in a name.
fn is_illegal_on_windows(letter: char) -> bool {
    letter < ' ' || r#"\:*?"<>|"#.contains(letter)
}

/// Whether a drag can name this path. Windows has room for 260 UTF-16 units,
/// with the zero that ends it.
fn fits(path: &str) -> bool {
    cfg!(not(target_os = "windows")) || path.encode_utf16().count() < 260
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn file(path: &str) -> Entry {
        Entry {
            path: path.to_owned(),
            is_folder: false,
            size: 7,
        }
    }

    fn folder(path: &str) -> Entry {
        Entry {
            path: path.to_owned(),
            is_folder: true,
            size: 0,
        }
    }

    /// One file, and a note of what was asked and told.
    #[derive(Default)]
    struct OneFile {
        size: u64,
        contents: Vec<u8>,
        notes: Mutex<Vec<String>>,
    }

    impl OneFile {
        fn note(&self, what: String) {
            self.notes.lock().unwrap().push(what);
        }
    }

    impl Promise for OneFile {
        fn items(&self) -> Vec<Entry> {
            vec![file("a.bin")]
        }

        fn entries(&self) -> Result<Vec<Entry>, String> {
            self.note("entries".to_owned());
            let size = self.size;
            Ok(vec![Entry {
                size,
                ..file("a.bin")
            }])
        }

        fn read(&self, _: usize, offset: u64, length: usize) -> Result<Vec<u8>, String> {
            assert!(length <= PART);
            self.note(format!("{offset}"));
            let rest = self.contents.get(offset as usize..).unwrap_or_default();
            Ok(rest[..rest.len().min(length)].to_vec())
        }

        fn ended(&self, end: End) {
            self.note(format!("{end:?}"));
        }
    }

    /// The whole file as the system reads it, and how often it was asked for.
    fn read(size: usize, contents: usize) -> (Result<Vec<u8>, String>, usize) {
        let contents: Vec<u8> = (0..contents).map(|at| (at % 251) as u8).collect();
        let promise = Arc::new(OneFile {
            size: size as u64,
            contents,
            ..Default::default()
        });
        let promised = Promised::new(promise.clone());
        let mut all = Vec::new();
        let end = loop {
            match promised.part(0, all.len() as u64) {
                Ok(part) => {
                    all.extend(part.bytes);
                    if part.is_last {
                        break Ok(all);
                    }
                }
                Err(why) => break Err(why),
            }
        };
        let notes = promise.notes.lock().unwrap();
        assert_eq!(notes.iter().filter(|note| *note == "entries").count(), 1);
        if let Ok(all) = &end {
            assert!(*all == promise.contents, "{size}");
        }
        (end, notes.len() - 1)
    }

    #[test]
    fn a_file_comes_in_parts_and_is_asked_for_as_seldom_as_possible() {
        for (size, questions) in [
            (0, 1),
            (1, 1),
            (PART - 1, 1),
            // Whether it ends there is a question of its own.
            (PART, 2),
            (PART + 1, 2),
            (3 * PART - 1, 3),
        ] {
            let (end, asked) = read(size, size);
            assert!(end.is_ok(), "{size}: {end:?}");
            assert_eq!(asked, questions, "{size}");
        }
    }

    #[test]
    fn a_file_of_another_size_than_promised_fails() {
        for (size, real) in [
            (0, 1),
            (1, 0),
            (5, 4),
            (5, 6),
            (PART, PART - 1),
            (PART, PART + 1),
            (PART + 5, PART),
            (PART + 5, 9 * PART),
            (3 * PART, 2 * PART),
        ] {
            let (end, _) = read(size, real);
            assert_eq!(
                end,
                Err("The file has changed meanwhile.".to_owned()),
                "{size} and really {real}"
            );
        }
    }

    #[test]
    fn a_promise_ends_once() {
        let promise = Arc::new(OneFile::default());
        let promised = Promised::new(promise.clone());
        promised.end(End::Failed("The host is gone.".to_owned()));
        promised.end(End::Cancelled);
        assert_eq!(
            *promise.notes.lock().unwrap(),
            [r#"Failed("The host is gone.")"#]
        );
    }

    #[test]
    fn a_drag_brings_what_was_dragged_and_nothing_else() {
        let items = [folder("Über"), file("b.txt")];
        let list = [
            folder("Über"),
            folder("Über/leer"),
            file("Über/leer.txt"),
            file("Über/größe (1) é.bin"),
            file("b.txt"),
        ];
        assert_eq!(check(&list, &items), Ok(()));
        assert!(check(&[], &[]).is_err());

        let with = |at: usize, entry: Entry| {
            let mut list = list.to_vec();
            list.insert(at, entry);
            check(&list, &items)
        };
        for bad in [
            "/etc/passwd",
            "../b.txt",
            "Über/../../b.txt",
            "Über/./b.txt",
            "Über//b.txt",
            "Über/",
            "",
            "Über/b\0.txt",
            // In no folder that came before.
            "other/b.txt",
            "Über/leer.txt/b.txt",
            "Über/spät/b.txt",
            // Not dragged, or there already.
            "c.txt",
            "Über/LEER.txt",
            "über/leer",
        ] {
            assert!(with(4, file(bad)).is_err(), "{bad:?}");
        }

        let changed = |at: usize, entry: Entry| {
            let mut list = list.to_vec();
            list[at] = entry;
            check(&list, &items)
        };
        assert!(changed(4, folder("b.txt")).is_err());
        assert!(changed(4, file("B.txt")).is_err());
        assert!(check(&list[..4], &items).is_err());
        let other_order = [list[4].clone(), list[0].clone()];
        assert!(check(&other_order, &items).is_err());
    }

    #[test]
    fn windows_makes_some_names_to_others() {
        for name in [
            "a",
            ".profile",
            "Größe (1).tar.gz",
            "a b",
            "COM10",
            "console.log",
            "nul1",
            "COM",
            "\u{f03a}",
        ] {
            assert!(is_windows_name(name), "{name:?}");
        }
        for name in [
            "a.",
            "a ",
            "a:b",
            r"a\b",
            "a/b",
            "C:",
            "a*",
            "a?",
            "a\"b",
            "<a>",
            "a|b",
            "a\tb",
            "a\u{1}",
            "NUL",
            "nul.txt",
            "Con",
            "aux .txt",
            "com1",
            "LPT\u{b3}.log",
            "...",
        ] {
            assert!(!is_windows_name(name), "{name:?}");
        }
    }

    #[test]
    fn windows_has_paths_for_most_files_of_a_distribution() {
        let path = |path: &str| wsl_path(path, "Ubuntu-26.04");
        for (linux, windows) in [
            (
                "/home/me/Über b.txt",
                r"\\wsl.localhost\Ubuntu-26.04\home\me\Über b.txt",
            ),
            ("/srv//a/", r"\\wsl.localhost\Ubuntu-26.04\srv\a"),
            (
                "/tmp/12:30 \"a\\b\"?",
                "\\\\wsl.localhost\\Ubuntu-26.04\\tmp\\12\u{f03a}30 \u{f022}a\u{f05c}b\u{f022}\u{f03f}",
            ),
        ] {
            assert_eq!(path(linux), Some(windows.into()));
        }
        for none in [
            "",
            "home/me",
            "~/a",
            "/home/../etc",
            "/a/.",
            "/tmp/end.",
            "/tmp/end ",
            "/tmp/end./a",
        ] {
            assert_eq!(path(none), None, "{none:?}");
        }
        for distro in ["", "..", "a/b"] {
            assert_eq!(wsl_path("/tmp/a", distro), None, "{distro:?}");
        }
    }
}

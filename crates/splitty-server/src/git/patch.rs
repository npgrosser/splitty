//! The patch of a comparison, file by file within the limits of its readers. A
//! file whose changes have no room keeps its name, so one generated file hides
//! no other.
use splitty_core::mux::diff::{Heading, LEFT_OUT, MAX_FILES, MAX_LINES};
use std::borrow::Cow;

/// The most changes of one file, in bytes.
pub(super) const FILE_BYTES: usize = 2 * 1024 * 1024;
/// A comparison is read like a document.
const ALL_BYTES: usize = 8 * 1024 * 1024;
/// Kept for the heading, which is written last.
const HEADING_BYTES: usize = 8 * 1024;
const HEADING_LINES: usize = 16;
/// Kept for the names of files whose changes find no room.
pub(super) const NAMES_BYTES: usize = 1024 * 1024;
const NAMES_LINES: usize = 4 * MAX_FILES;
/// The most changes of all files.
pub(super) const CHANGES_BYTES: usize = ALL_BYTES - HEADING_BYTES - NAMES_BYTES;
const CHANGES_LINES: usize = MAX_LINES - HEADING_LINES - NAMES_LINES;

/// Why a file has no changes in the patch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LeftOut {
    TooLarge,
    NoRoom,
    Unreadable,
    /// A repository inside this one that it does not track.
    Repository,
}

impl LeftOut {
    fn reason(self) -> &'static str {
        match self {
            Self::TooLarge => "this file has more than 2 MiB of changes",
            Self::NoRoom => "the comparison has no room for the changes of this file",
            Self::Unreadable => "this file cannot be read",
            Self::Repository => "this is a repository of its own",
        }
    }
}

/// The file that is being read.
#[derive(Default)]
struct Section {
    text: Vec<u8>,
    lines: usize,
    /// Where its header ends, in bytes and lines, once its changes begin.
    header: Option<(usize, usize)>,
    left_out: Option<LeftOut>,
}

#[derive(Default)]
pub(super) struct Patch {
    text: Vec<u8>,
    lines: usize,
    files: usize,
    unlisted: usize,
    section: Option<Section>,
}

impl Patch {
    /// The next line of what Git writes, with its end. Within a file's changes
    /// every line begins with a character of its own, so that none passes for
    /// the header of another file.
    pub(super) fn line(&mut self, line: &[u8]) {
        let line = &*in_one_piece(line);
        if line.starts_with(b"diff --") {
            self.end_file();
            self.section = Some(Section::default());
        }
        let used = (self.text.len(), self.lines);
        let Some(section) = &mut self.section else {
            // Git names a file with conflicts before the first one with changes.
            self.names(line, 1);
            return;
        };
        let begins = [&b"--- "[..], b"@@", b"Binary files "];
        if section.header.is_none() && begins.iter().any(|begin| line.starts_with(begin)) {
            section.header = Some((section.text.len(), section.lines));
        }
        if section.left_out.is_some() {
            return;
        }
        // A header has room of its own, or the file would lose its name.
        let is_change = section.header.is_some();
        section.left_out = if section.text.len() + line.len() > FILE_BYTES {
            Some(LeftOut::TooLarge)
        } else if is_change
            && (used.0 + section.text.len() + line.len() > CHANGES_BYTES
                || used.1 + section.lines >= CHANGES_LINES)
        {
            Some(LeftOut::NoRoom)
        } else {
            section.text.extend_from_slice(line);
            section.lines += 1;
            return;
        };
        let (bytes, lines) = *(section.header).get_or_insert((section.text.len(), section.lines));
        section.text.truncate(bytes);
        section.lines = lines;
    }

    fn end_file(&mut self) {
        let Some(mut section) = self.section.take() else {
            return;
        };
        if let Some(left_out) = section.left_out {
            let line = format!("{LEFT_OUT}{}\n", left_out.reason());
            section.text.extend_from_slice(line.as_bytes());
            section.lines += 1;
        }
        self.file(&section.text, section.lines);
    }

    fn file(&mut self, text: &[u8], lines: usize) {
        if self.files < MAX_FILES && self.names(text, lines) {
            self.files += 1;
        } else {
            self.unlisted += 1;
        }
    }

    fn names(&mut self, text: &[u8], lines: usize) -> bool {
        let fits = self.text.len() + text.len() <= ALL_BYTES - HEADING_BYTES
            && self.lines + lines <= MAX_LINES - HEADING_LINES;
        if fits {
            self.text.extend_from_slice(text);
            self.lines += lines;
        }
        fits
    }

    /// Names a new file, as it is or as Git has quoted it.
    pub(super) fn new_file(&mut self, name: &[u8], left_out: Option<LeftOut>) {
        self.end_file();
        let mut text = [b"Untracked: ", name, b"\n"].concat();
        if let Some(left_out) = left_out {
            text.extend_from_slice(format!("{LEFT_OUT}{}\n", left_out.reason()).as_bytes());
        }
        self.file(&text, 1 + usize::from(left_out.is_some()));
    }

    pub(super) fn finish(mut self, mut heading: Heading) -> Vec<u8> {
        self.end_file();
        heading.unlisted += self.unlisted;
        let mut text = heading.write().into_bytes();
        text.append(&mut self.text);
        text
    }
}

/// `line` with the pictures of a carriage return and of a NUL in place of both.
/// A reader of the patch would begin another line there, or take all of it for
/// something binary. At the end, a carriage return belongs to the line break.
fn in_one_piece(line: &[u8]) -> Cow<'_, [u8]> {
    let text = line.strip_suffix(b"\r\n").unwrap_or(line);
    if !text.iter().any(|byte| matches!(byte, b'\r' | 0)) {
        return line.into();
    }
    let mut whole = Vec::with_capacity(line.len() + 16);
    for byte in text {
        match byte {
            b'\r' => whole.extend_from_slice("\u{240d}".as_bytes()),
            0 => whole.extend_from_slice("\u{2400}".as_bytes()),
            byte => whole.push(*byte),
        }
    }
    whole.extend_from_slice(&line[text.len()..]);
    whole.into()
}

/// `name` the way Git writes one that holds a quote, a backslash or a control
/// character.
pub(super) fn quoted(name: &[u8]) -> Vec<u8> {
    let is_special = |byte: u8| byte < b' ' || matches!(byte, 0x7f | b'"' | b'\\');
    if !name.iter().copied().any(is_special) {
        return name.to_vec();
    }
    let mut quoted = vec![b'"'];
    for byte in name.iter().copied() {
        match byte {
            b'"' | b'\\' => quoted.extend_from_slice(&[b'\\', byte]),
            b'\n' => quoted.extend_from_slice(b"\\n"),
            b'\t' => quoted.extend_from_slice(b"\\t"),
            _ if is_special(byte) => {
                quoted.extend_from_slice(format!("\\{byte:03o}").as_bytes());
            }
            _ => quoted.push(byte),
        }
    }
    quoted.push(b'"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;
    use splitty_core::mux::diff::Patch as Read;
    use splitty_core::mux::viewer_source_text;

    fn section(name: &str, added: usize, width: usize) -> String {
        let line = format!("+{}\n", "x".repeat(width));
        format!(
            "diff --git a/{name} b/{name}\nindex 1..2 100644\n--- a/{name}\n+++ b/{name}\n\
             @@ -0,0 +1,{added} @@\n{}",
            line.repeat(added)
        )
    }

    fn read(patch: Patch) -> (String, Read, usize) {
        let text = String::from_utf8(patch.finish(Heading::default())).unwrap();
        assert!(text.len() <= ALL_BYTES);
        let (heading, _) = Heading::read(&text);
        let files = Read::parse(&text).expect("readable");
        (text, files, heading.unlisted)
    }

    fn feed(patch: &mut Patch, text: &str) {
        for line in text.split_inclusive('\n') {
            patch.line(line.as_bytes());
        }
    }

    /// viewer-panes, Repository diffs (One file is too large).
    #[test]
    fn a_file_without_room_keeps_its_name_and_hides_no_other() {
        let mut patch = Patch::default();
        feed(&mut patch, &section("before", 2, 10));
        feed(&mut patch, &section("large", 3, FILE_BYTES / 2));
        feed(&mut patch, &section("after", 3, 10));
        let (text, files, unlisted) = read(patch);
        let found: Vec<_> = (files.files.iter())
            .map(|file| (file.name(), file.added, file.left_out))
            .collect();
        assert_eq!(
            found,
            [
                ("before", 2, false),
                ("large", 0, true),
                ("after", 3, false)
            ]
        );
        assert!(text.contains("index 1..2 100644\nNot shown: this file has more than 2 MiB"));
        assert_eq!(unlisted, 0);
    }

    #[test]
    fn beyond_the_lines_and_bytes_of_all_files_only_small_ones_fit() {
        // One file with more lines than a reader takes, in few bytes.
        let mut patch = Patch::default();
        feed(&mut patch, &section("lines", MAX_LINES, 1));
        feed(&mut patch, &section("small", 1, 1));
        let (_, files, _) = read(patch);
        assert_eq!(
            files.files.iter().map(|f| f.left_out).collect::<Vec<_>>(),
            [true, false]
        );

        let mut patch = Patch::default();
        for at in 0..6 {
            feed(&mut patch, &section(&format!("f{at}"), 1, FILE_BYTES - 200));
        }
        feed(&mut patch, &section("small", 1, 1));
        let (text, files, _) = read(patch);
        let left_out = files.files.iter().filter(|file| file.left_out).count();
        assert_eq!((files.files.len(), left_out), (7, 3));
        assert!(text.contains("Not shown: the comparison has no room"));
        assert_eq!(files.files[6].added, 1);
    }

    /// viewer-panes, Repository diffs (More changes than a comparison holds).
    #[test]
    fn a_file_keeps_its_name_where_no_room_for_changes_is_left() {
        let filled = |bytes: bool| {
            let mut patch = Patch::default();
            if bytes {
                for at in 0..3 {
                    feed(&mut patch, &section(&format!("f{at}"), 1, FILE_BYTES - 200));
                }
                patch.end_file();
                let rest = CHANGES_BYTES - patch.text.len() - section("full", 1, 0).len();
                feed(&mut patch, &section("full", 1, rest));
            } else {
                let header = section("full", 0, 0).lines().count();
                feed(&mut patch, &section("full", CHANGES_LINES - header, 1));
            }
            patch
        };
        for bytes in [true, false] {
            let mut patch = filled(bytes);
            feed(&mut patch, &section("next", 1, 1));
            feed(
                &mut patch,
                "diff --git a/mode b/mode\nold mode 100644\nnew mode 100755\n",
            );
            feed(&mut patch, &section("last", 1, 1));
            let (_, files, unlisted) = read(patch);
            let found: Vec<_> = (files.files.iter())
                .map(|file| (file.name(), file.left_out))
                .skip_while(|(name, _)| *name != "full")
                .collect();
            assert_eq!(
                found,
                [
                    ("full", false),
                    ("next", true),
                    ("mode", false),
                    ("last", true)
                ]
            );
            assert_eq!(unlisted, 0);
        }
    }

    #[test]
    fn files_beyond_the_most_are_counted() {
        let mut patch = Patch::default();
        for at in 0..MAX_FILES {
            feed(&mut patch, &section(&format!("f{at}"), 1, 1));
        }
        patch.new_file(b"new", Some(LeftOut::NoRoom));
        patch.new_file(b"newer", None);
        let (_, files, unlisted) = read(patch);
        assert_eq!((files.files.len(), unlisted), (MAX_FILES, 2));
    }

    /// viewer-panes, Reading diffs (A line with control characters).
    #[test]
    fn a_line_stays_in_one_piece_whatever_it_holds() {
        let mut patch = Patch::default();
        feed(
            &mut patch,
            "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1,2 @@\n\
             -one\r\n+one\rtwo\0\r\n+three\r\r\n",
        );
        feed(&mut patch, &section("b", 1, 1));
        let (text, _, _) = read(patch);
        // As whoever shows it has it.
        let text = viewer_source_text(text.as_bytes());
        let lines = "\n-one\n+one\u{240d}two\u{2400}\n+three\u{240d}\ndiff";
        assert!(text.contains(lines), "{text:?}");
        let files = Read::parse(&text).expect("readable");
        let found: Vec<_> = (files.files.iter())
            .map(|file| (file.name(), file.added, file.removed))
            .collect();
        assert_eq!(found, [("a", 2, 1), ("b", 1, 0)]);
    }

    #[test]
    fn lines_that_look_like_headers_stay_changes_of_their_file() {
        let mut patch = Patch::default();
        feed(
            &mut patch,
            "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,1 @@\n\
             -diff --git a/b b/b\n--- old\n+Not shown: x\n",
        );
        let (_, files, _) = read(patch);
        assert_eq!(files.files.len(), 1);
        assert!(!files.files[0].left_out);
        assert_eq!((files.files[0].added, files.files[0].removed), (1, 2));
    }

    #[test]
    fn a_name_without_changes_reads_like_one_of_git() {
        let mut patch = Patch::default();
        patch.new_file(&quoted("a\n\u{1}\"b\\".as_bytes()), None);
        patch.new_file(&quoted("plain ü".as_bytes()), Some(LeftOut::Unreadable));
        let (text, files, _) = read(patch);
        assert!(text.starts_with("Untracked: \"a\\n\\001\\\"b\\\\\"\n"));
        assert_eq!(files.files[0].name(), "a\\n\\001\\\"b\\\\");
        assert_eq!(files.files[1].name(), "plain ü");
        assert!(files.files[1].left_out && !files.files[0].left_out);
    }
}

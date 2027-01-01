//! What a window saves for a viewer pane (`viewer.write`), and how the text of
//! a file becomes one that a field can edit and goes back as it was.
use super::Browse;
use crate::workspace::SourceToken;
pub use splitty_core::mux::VIEWER_WRITE_LIMIT;
use std::sync::Arc;
use uuid::Uuid;

/// A file to write. Its text is in no log: `Debug` leaves it out.
#[derive(Clone)]
pub struct ViewerWrite {
    pub id: Uuid,
    pub pane: String,
    pub text: Arc<str>,
    pub place: WritePlace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WritePlace {
    /// The file of the pane, at the version that the text was made from.
    Version(String),
    /// The file of the pane, which has gone.
    Again,
    /// A new one in the folder of the pane.
    New(Browse),
}

impl std::fmt::Debug for ViewerWrite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewerWrite")
            .field("id", &self.id)
            .field("pane", &self.pane)
            .field("bytes", &self.text.len())
            .field("place", &self.place)
            .finish()
    }
}

/// What has become of a [`ViewerWrite`].
#[derive(Clone, Debug)]
pub struct ViewerWritten {
    pub source: SourceToken,
    pub pane: String,
    pub id: Uuid,
    /// The version of the file now, or the service's code and words.
    pub result: Result<String, WriteFailed>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteFailed {
    pub code: String,
    pub error: String,
}

impl WriteFailed {
    /// It has not reached the service, so nothing was written.
    pub fn not_sent(error: String) -> Self {
        Self {
            code: "not_sent".into(),
            error,
        }
    }
}

/// How a file writes its text. A field knows `\n` alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextForm {
    has_mark: bool,
    is_crlf: bool,
}

const MARK: char = '\u{feff}';

impl TextForm {
    /// The text of a field as the file writes it.
    pub fn write(self, text: &str) -> String {
        // What was pasted can have others.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let text = match self.is_crlf {
            true => text.replace('\n', "\r\n"),
            false => text,
        };
        match self.has_mark {
            true => format!("{MARK}{text}"),
            false => text,
        }
    }
}

/// The text of a file for a field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editable {
    pub form: TextForm,
    pub text: String,
    /// Some of its lines end in another way, and all will end like the first.
    pub is_mixed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotEditable {
    TooLarge,
    /// It is not UTF-8, or has bytes that no text has.
    NotText,
    /// Such as data in a single line. A field lays out a line as a whole, each
    /// time that it changes.
    LongLine,
}

/// The longest line that is edited, in bytes.
const LINE_LIMIT: usize = 20_000;

impl NotEditable {
    pub fn reason(self) -> &'static str {
        match self {
            Self::TooLarge => "Files above 1 MiB are not edited here",
            Self::NotText => "Only UTF-8 text is edited here",
            Self::LongLine => "Files with very long lines are not edited here",
        }
    }
}

impl Editable {
    pub fn of(bytes: &[u8]) -> Result<Self, NotEditable> {
        if bytes.len() > VIEWER_WRITE_LIMIT {
            return Err(NotEditable::TooLarge);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| NotEditable::NotText)?;
        if text.contains('\0') {
            return Err(NotEditable::NotText);
        }
        let bare = text.strip_prefix(MARK).unwrap_or(text);
        let first = bare.find(['\r', '\n']);
        let is_crlf = first.is_some_and(|at| bare[at..].starts_with("\r\n"));
        let form = TextForm {
            has_mark: bare.len() != text.len(),
            is_crlf,
        };
        let plain = bare.replace("\r\n", "\n");
        // A lone one is no line end to anybody but very old files.
        if plain.contains('\r') {
            return Err(NotEditable::NotText);
        }
        if plain.split('\n').any(|line| line.len() > LINE_LIMIT) {
            return Err(NotEditable::LongLine);
        }
        Ok(Self {
            form,
            is_mixed: form.write(&plain) != text,
            text: plain,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_its_line_ends_and_its_mark() {
        for text in [
            "",
            "one",
            "one\n",
            "one\ntwo\n\n",
            "one\r\ntwo\r\n",
            "one\r\ntwo",
            "\u{feff}one\r\n",
            "\u{feff}",
            "ä\n\u{feff}b",
        ] {
            let file = Editable::of(text.as_bytes()).unwrap();
            assert!(!file.is_mixed && !file.text.contains('\r'), "{text:?}");
            assert_eq!(file.form.write(&file.text), text);
        }
        let file = Editable::of(b"one\r\ntwo\nthree").unwrap();
        assert!(file.is_mixed);
        assert_eq!(file.form.write(&file.text), "one\r\ntwo\r\nthree");
        // What is pasted follows the file.
        assert_eq!(file.form.write("a\r\nb\nc\rd"), "a\r\nb\r\nc\r\nd");
        assert_eq!(TextForm::default().write("a\r\nb"), "a\nb");
    }

    #[test]
    fn only_small_utf8_text_is_edited() {
        for bytes in [&b"\xff\xfea"[..], b"a\0b", b"a\xe4", b"old\rmac\r"] {
            assert_eq!(Editable::of(bytes), Err(NotEditable::NotText));
        }
        let mut most = vec![b'a'; VIEWER_WRITE_LIMIT];
        assert_eq!(Editable::of(&most), Err(NotEditable::LongLine));
        most.chunks_mut(LINE_LIMIT + 1)
            .for_each(|line| *line.last_mut().unwrap() = b'\n');
        assert!(Editable::of(&most).is_ok());
        let more = vec![b'a'; VIEWER_WRITE_LIMIT + 1];
        assert_eq!(Editable::of(&more), Err(NotEditable::TooLarge));
    }

    #[test]
    fn what_is_written_is_not_in_a_log() {
        let write = ViewerWrite {
            id: Uuid::nil(),
            pane: "p".into(),
            text: "secret".into(),
            place: WritePlace::Version("v".into()),
        };
        let shown = format!("{write:?}");
        assert!(!shown.contains("secret") && shown.contains("bytes: 6"));
    }
}

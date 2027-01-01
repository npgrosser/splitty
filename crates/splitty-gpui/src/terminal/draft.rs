//! What the user has at a prompt and has not sent yet: what they have typed, or
//! brought back from the history. Nothing else may be typed behind it.

const PASTE: &[u8] = b"\x1b[200~";
/// Enter and Ctrl+C, the latter also as newer shells want it.
const ENDS: [&[u8]; 4] = [b"\r", b"\n", b"\x03", b"\x1b[99;5u"];
/// Ctrl+U. Many a shell keeps what stands behind the cursor.
const CUTS: [&[u8]; 2] = [b"\x15", b"\x1b[117;5u"];
const BACKSPACES: [&[u8]; 2] = [b"\x7f", b"\x08"];
/// Ctrl+L, and what the terminal tells of the window and the mouse.
const NO_KEYS: [&[u8]; 5] = [b"\x0c", b"\x1b[I", b"\x1b[O", b"\x1b[<", b"\x1b[M"];
/// Ctrl with one of these brings text into the line in many a shell: from its
/// history, from what was cut, or what it has suggested.
const BRINGS: &[u8] = b"efnoprsy";
/// So do the arrows up, down and right, and the key End.
const MOVES: &[u8] = b"ABCF";

/// Whether a key can bring text into the line that nobody has typed.
fn brings_text(bytes: &[u8]) -> bool {
    match bytes {
        b"\t" => true,
        [byte] if *byte < b' ' => BRINGS.contains(&(byte | 0x60)),
        [0x1b, b'O', key] => MOVES.contains(key),
        [0x1b, b'[', middle @ .., key] if MOVES.contains(key) => middle
            .iter()
            .all(|byte| byte.is_ascii_digit() || *byte == b';'),
        // As newer shells want them: the letter and what is held with it.
        [0x1b, b'[', middle @ .., b'u'] => {
            let middle = String::from_utf8_lossy(middle);
            let mut parts = middle.split(';').map(|part| {
                let first = part.split(':').next().unwrap_or_default();
                first.parse::<u32>().unwrap_or_default()
            });
            let letter = parts.next().and_then(|code| u8::try_from(code).ok());
            let held = parts.next().unwrap_or(1).saturating_sub(1);
            let (has_alt, has_control) = (held & 2 != 0, held & 4 != 0);
            has_alt || (has_control && letter.is_some_and(|it| BRINGS.contains(&it)))
        }
        // Alt with a letter, such as the last word of the command before.
        [0x1b, key, ..] => !matches!(key, b'[' | b'O' | b']' | b'P'),
        _ => false,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Draft {
    /// So many characters stand there, as far as this window has sent them.
    typed: usize,
    /// There may be more: text that nobody has typed, or a rest behind the
    /// cursor. Only the end of the line makes that certain again.
    has_more: bool,
}

impl Draft {
    pub(super) fn is_empty(&self) -> bool {
        self.typed == 0 && !self.has_more
    }

    /// A program with a screen of its own has no prompt to write behind.
    pub(super) fn follow(&mut self, bytes: &[u8], is_fullscreen: bool) {
        let is_end = |end: &&[u8]| bytes.ends_with(end);
        if is_fullscreen || ENDS.iter().any(is_end) {
            *self = Self::default();
        } else if CUTS.contains(&bytes) {
            self.typed = 0;
        } else if BACKSPACES.contains(&bytes) {
            self.typed = self.typed.saturating_sub(1);
        } else if bytes.starts_with(PASTE) || bytes.first().is_some_and(|byte| *byte >= b' ') {
            self.typed += String::from_utf8_lossy(bytes).chars().count();
        } else if !NO_KEYS.iter().any(|it| bytes.starts_with(it)) {
            // The cursor may be somewhere in the text after any other key.
            self.has_more |= self.typed > 0 || brings_text(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_a_draft_until_it_is_sent_or_gone() {
        let is_draft = |keys: &[&str]| {
            let mut draft = Draft::default();
            keys.iter()
                .for_each(|key| draft.follow(key.as_bytes(), false));
            !draft.is_empty()
        };
        assert!(is_draft(&["l", "s"]));
        assert!(!is_draft(&["l", "s", "\r"]));
        assert!(!is_draft(&["l", "\x7f"]));
        assert!(is_draft(&["l", "s", "\x7f"]));
        assert!(!is_draft(&["git com", "\x03"]));
        assert!(!is_draft(&["git com", "\x0c", "\x1b[I", "\x15"]));
        // Neither the window nor the mouse writes anything.
        for other in [
            "\x0c",
            "\x1b",
            "\x1b[I",
            "\x1b[<0;3;4M",
            "\x1b[5~",
            "\x1b[D",
        ] {
            assert!(!is_draft(&[other]), "{other:?}");
        }
        assert!(is_draft(&["\x1b[200~git status\x1b[201~"]));
        assert!(!is_draft(&["x", "\x1b[200~git status\x1b[201~", "\r"]));
    }

    /// An earlier command stands there again and would run with the next one.
    #[test]
    fn what_a_key_brings_back_is_a_draft_as_well() {
        let up = ["\x1b[A", "\x1bOA", "\x1b[1;2A"];
        let control = ["\x10", "\x12", "\x1b[112;5u", "\x1b[114;5:1u"];
        let others = ["\x1b[C", "\x1b[F", "\x05", "\t", "\x1b.", "\x1b[46;3u"];
        for key in up.into_iter().chain(control).chain(others) {
            let mut draft = Draft::default();
            draft.follow(key.as_bytes(), false);
            assert!(!draft.is_empty(), "{key:?}");
            draft.follow(b"\x7f", false);
            assert!(!draft.is_empty(), "{key:?} brought more than a letter");
            draft.follow(b"\r", false);
            assert!(draft.is_empty(), "{key:?}");
        }
    }

    /// A shell keeps what stands behind the cursor, and runs it with the next
    /// command.
    #[test]
    fn a_rest_behind_the_cursor_is_a_draft_as_well() {
        for (keys, ending) in [
            (vec!["\x1b[A", "\x01", "\x06"], "\x15"),
            (vec!["rm x", "\x1b[D"], "\x15"),
            (vec!["rm x", "\x1bb"], "\x1b[117;5u"),
            // One letter goes, and the other one stays.
            (vec!["ab", "\x1b[D", "\x7f"], "\x7f"),
        ] {
            let mut draft = Draft::default();
            let all = keys.iter().chain([&ending]);
            all.for_each(|key| draft.follow(key.as_bytes(), false));
            assert!(!draft.is_empty(), "{keys:?}, then {ending:?}");
            draft.follow(b"\x03", false);
            assert!(draft.is_empty());
        }
    }

    #[test]
    fn a_key_for_a_program_with_its_own_screen_is_none() {
        let mut draft = Draft::default();
        draft.follow(b"q", true);
        assert!(draft.is_empty());
    }
}

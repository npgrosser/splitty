//! Ctrl and Alt of an on-screen key row. A software keyboard commits text and
//! has no modifier keys, so an armed modifier applies to the next text that the
//! platform types into a terminal.
use gpui_kit::*;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Default)]
pub struct ArmedModifiers {
    pub control: Rc<Cell<bool>>,
    pub alt: Rc<Cell<bool>>,
}
impl Global for ArmedModifiers {}

impl ArmedModifiers {
    /// Applies and releases the armed modifiers to typed text.
    pub(super) fn apply(text: String, cx: &App) -> String {
        match cx.try_global::<Self>() {
            Some(armed) => modified(text, armed.control.take(), armed.alt.take()),
            None => text,
        }
    }
}

fn modified(mut text: String, control: bool, alt: bool) -> String {
    if control {
        if let [byte @ (b'@'..=b'_' | b'a'..=b'z' | b' ')] = text.as_bytes() {
            text = char::from(byte & 0x1f).into();
        }
    }
    if alt {
        text.insert(0, '\x1b');
    }
    text
}

#[cfg(test)]
mod tests {
    // GPUI's glob would replace Rust's `#[test]`.
    use super::modified;

    #[test]
    fn armed_modifiers_change_one_typed_character() {
        assert_eq!(modified("c".into(), true, false), "\x03");
        assert_eq!(modified("C".into(), true, false), "\x03");
        assert_eq!(modified(" ".into(), true, false), "\0");
        assert_eq!(modified("b".into(), false, true), "\x1bb");
        assert_eq!(modified("x".into(), true, true), "\x1b\x18");
        // A word or a character without a control form stays as it is.
        assert_eq!(modified("ls".into(), true, false), "ls");
        assert_eq!(modified("ü".into(), true, false), "ü");
    }
}

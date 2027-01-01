//! A key that can be held or tapped. Its press starts at once, because words
//! follow it closely; how long it stays down decides what its release means.
use std::time::Duration;

/// Shorter than this is a tap: what the press began goes on until the next.
pub const TAP: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// It begins.
    Starts,
    /// The key repeats while it is down.
    Repeats,
    /// It was tapped before and ends with this press.
    Ends,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    /// The key was held as long as it was meant.
    Ends,
    /// It goes on without the key.
    Tapped,
    /// Nothing that this key began.
    Nothing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Off,
    /// Down since then, in the time of the caller.
    Down(Duration),
    /// On after a tap.
    On,
}

/// The state of one such key. Times come from the caller and only grow.
#[derive(Debug, Default)]
pub struct Hold {
    state: State,
    /// The letter is still down although its modifier is up. It would type
    /// itself from now on.
    letter_down: bool,
}

impl Hold {
    /// `repeats` is what the system says of a key that was down already. X11
    /// says nothing, but there the letter has not gone up since. macOS does not
    /// tell that a letter went up beside Command.
    pub fn press(&mut self, now: Duration, repeats: Option<bool>) -> Press {
        let was_down = std::mem::replace(&mut self.letter_down, true);
        if repeats.unwrap_or(was_down) {
            return Press::Repeats;
        }
        match self.state {
            State::Off => {
                self.state = State::Down(now);
                Press::Starts
            }
            State::Down(_) | State::On => {
                self.state = State::Off;
                Press::Ends
            }
        }
    }

    /// The letter or one of its modifiers went up.
    pub fn release(&mut self, now: Duration, letter: bool) -> Release {
        if letter {
            self.letter_down = false;
        }
        let State::Down(since) = self.state else {
            return Release::Nothing;
        };
        if now.saturating_sub(since) < TAP {
            self.state = State::On;
            Release::Tapped
        } else {
            self.state = State::Off;
            Release::Ends
        }
    }

    /// Something else ended it, such as the window losing the keyboard, after
    /// which no release arrives.
    pub fn end(&mut self) {
        *self = Self::default();
    }

    /// It ended, and the letter is still down.
    pub fn stop(&mut self) {
        self.state = State::Off;
    }

    pub fn is_on(&self) -> bool {
        self.state != State::Off
    }

    pub fn is_held(&self) -> bool {
        matches!(self.state, State::Down(_))
    }

    /// Whether the letter without its modifier is the rest of this press.
    pub fn swallows_letter(&self, repeats: Option<bool>) -> bool {
        self.letter_down && repeats.unwrap_or(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    #[test]
    fn a_held_key_ends_with_its_release() {
        let mut hold = Hold::default();
        assert_eq!(hold.press(at(0), Some(false)), Press::Starts);
        assert_eq!(hold.press(at(280), Some(true)), Press::Repeats);
        assert!(hold.is_held());
        assert_eq!(hold.release(at(1800), true), Release::Ends);
        assert!(!hold.is_on());
        assert_eq!(hold.release(at(1810), false), Release::Nothing);
    }

    #[test]
    fn a_tapped_key_goes_on_until_the_next_press() {
        let mut hold = Hold::default();
        hold.press(at(0), None);
        assert_eq!(hold.release(at(120), true), Release::Tapped);
        assert_eq!(hold.release(at(130), false), Release::Nothing);
        assert!(hold.is_on() && !hold.is_held());
        assert_eq!(hold.press(at(4000), None), Press::Ends);
        // X11 sends a key that stays down as further presses.
        assert_eq!(hold.press(at(4050), None), Press::Repeats);
        assert_eq!(hold.release(at(4100), true), Release::Nothing);
        assert_eq!(hold.press(at(5000), None), Press::Starts);
    }

    #[test]
    fn a_modifier_that_goes_up_first_ends_it_and_keeps_the_letter_quiet() {
        let mut hold = Hold::default();
        hold.press(at(0), None);
        assert_eq!(hold.release(at(900), false), Release::Ends);
        assert!(hold.swallows_letter(None));
        assert_eq!(hold.release(at(940), true), Release::Nothing);
        assert!(!hold.swallows_letter(None));
    }

    #[test]
    fn a_letter_whose_release_is_lost_neither_repeats_nor_stays_quiet() {
        let mut hold = Hold::default();
        hold.press(at(0), Some(false));
        assert_eq!(hold.release(at(900), false), Release::Ends);
        assert!(hold.swallows_letter(Some(true)));
        assert!(!hold.swallows_letter(Some(false)));
        assert_eq!(hold.press(at(2000), Some(false)), Press::Starts);
    }

    #[test]
    fn a_lost_keyboard_leaves_nothing_behind() {
        let mut hold = Hold::default();
        hold.press(at(0), None);
        hold.end();
        assert!(!hold.is_on() && !hold.swallows_letter(None));
        assert_eq!(hold.press(at(9000), None), Press::Starts);
    }
}

//! How far a command is that was typed here. The shell integration marks in the
//! output where a command begins, and where it has ended with which status
//! (OSC 133).

/// Each mark begins with this. A letter says which one it is, and BEL or ST
/// ends it.
const MARK: &[u8] = b"\x1b]133;";
/// None that counts here is longer.
const LONGEST: usize = 32;

/// How far a command is, as its shell tells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Progress {
    /// Its shell has told nothing, or not how it has ended.
    #[default]
    Unknown,
    /// Nothing has come from there since it was typed, not even its letters.
    Typed,
    Runs,
    /// With this status. 0 is success.
    Ended(i32),
}

/// Follows the next command that begins. A new shell tells an end before its
/// first prompt already, so one without a begin does not count.
#[derive(Debug, Default)]
pub(super) struct Follower {
    pub(super) progress: Progress,
    is_over: bool,
    /// The end of the output, where a mark may have begun.
    rest: Vec<u8>,
    /// The user has typed something there since.
    pub(super) is_touched: bool,
}

impl Follower {
    /// For a command that is typed now.
    pub(super) fn new() -> Self {
        Self {
            progress: Progress::Typed,
            ..Self::default()
        }
    }

    pub(super) fn feed(&mut self, bytes: &[u8]) {
        if self.is_over || bytes.is_empty() {
            return;
        }
        if self.progress == Progress::Typed {
            self.progress = Progress::Unknown;
        }
        self.rest.extend_from_slice(bytes);
        let mut from = 0;
        while let Some(at) = find(&self.rest[from..]) {
            let begin = from + at;
            let text = &self.rest[begin + MARK.len()..];
            let text = &text[..text.len().min(LONGEST)];
            let is_end = |byte: &u8| matches!(byte, b'\x07' | b'\x1b');
            match text.iter().position(is_end) {
                Some(end) => {
                    let mark = text[..end].to_vec();
                    self.passes(&mark);
                }
                // The rest of it has yet to come.
                None if text.len() < LONGEST => {
                    self.rest.drain(..begin);
                    return;
                }
                None => {}
            }
            from = begin + MARK.len();
        }
        let keeps = self.rest.len().saturating_sub(MARK.len() - 1).max(from);
        self.rest.drain(..keeps);
    }

    fn passes(&mut self, mark: &[u8]) {
        match (self.progress, mark) {
            (Progress::Unknown, [b'C', ..]) => self.progress = Progress::Runs,
            (Progress::Runs, [b'D', rest @ ..]) => {
                let mut parts = rest.split(|byte| *byte == b';').skip(1);
                let status = parts.next().and_then(|it| std::str::from_utf8(it).ok());
                let status = status.and_then(|status| status.parse().ok());
                self.progress = status.map_or(Progress::Unknown, Progress::Ended);
                self.is_over = true;
            }
            _ => {}
        }
    }
}

fn find(bytes: &[u8]) -> Option<usize> {
    let mut parts = bytes.windows(MARK.len());
    parts.position(|part| part == MARK)
}

#[cfg(test)]
mod tests {
    // GPUI's glob would replace Rust's `#[test]`.
    use super::{Follower, Progress};

    /// What a shell with the integration writes for a command.
    const RUN: &[u8] = b"make\r\n\x1b]133;C\x07cc a.c\r\nerror: 1\r\n\x1b]133;D;2\x07\
        \x1b]133;A\x07~ $ \x1b]133;B\x07";

    fn after(parts: &[&[u8]]) -> Progress {
        let mut follower = Follower::new();
        parts.iter().for_each(|part| follower.feed(part));
        follower.progress
    }

    #[test]
    fn a_command_ends_with_its_status_wherever_the_output_is_cut() {
        for cut in 0..=RUN.len() {
            let (first, rest) = RUN.split_at(cut);
            assert_eq!(after(&[first, rest]), Progress::Ended(2), "{cut}");
        }
        let bytes: Vec<_> = RUN.chunks(1).collect();
        assert_eq!(after(&bytes), Progress::Ended(2));
        assert_eq!(after(&[&RUN[..30]]), Progress::Runs);
        // Some shells end a mark with ST, and tell more in it.
        let other = b"\x1b]133;C\x1b\\ok\r\n\x1b]133;D;0;aid=12\x1b\\";
        assert_eq!(after(&[other]), Progress::Ended(0));
        assert_eq!(after(&[b"make\r\nerror: 1\r\n~ $ "]), Progress::Unknown);
        assert_eq!(after(&[b""]), Progress::Typed);
        assert_eq!(after(&[b"m"]), Progress::Unknown);
    }

    #[test]
    fn only_the_command_that_began_then_counts() {
        // The first prompt of a shell tells of an end as well.
        let prompt = b"\x1b]133;D;0\x07\x1b]133;A\x07~ $ ";
        assert_eq!(after(&[prompt]), Progress::Unknown);
        assert_eq!(after(&[prompt, RUN]), Progress::Ended(2));
        let next = b"ls\r\n\x1b]133;C\x07a.c\r\n\x1b]133;D;0\x07";
        assert_eq!(after(&[RUN, next]), Progress::Ended(2));
        // One without a status says nothing, and neither does the next one.
        let silent = b"\x1b]133;C\x07\x1b]133;D\x07";
        assert_eq!(after(&[silent, next]), Progress::Unknown);
    }

    #[test]
    fn a_long_output_is_not_kept() {
        let mut follower = Follower::new();
        for part in [&b"x".repeat(100_000), &b"\x1b]133;".repeat(10_000)] {
            follower.feed(part);
            assert!(follower.rest.len() < 64, "{}", follower.rest.len());
        }
        follower.feed(&b"y".repeat(100));
        follower.feed(RUN);
        assert_eq!(follower.progress, Progress::Ended(2));
    }
}

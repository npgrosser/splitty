//! Session-owned terminal. Only the server interprets unattended output.
//! Snapshots target a fresh client terminal, at the same size, with replay
//! effects suppressed. A legacy subscriber still gets the original bytes.

use super::modes::ModeTracker;
use avt::{
    ansi::{DecMode, EdScope, Function},
    Parser, ScreenKind, Terminal,
};
use std::io::Write;
use unicode_width::UnicodeWidthChar;

const MAX_SNAPSHOT: usize = 4 << 20;
const MAX_COLS: u16 = 1000;
/// Nobody can restore the screen of a taller terminal.
pub(crate) const MAX_ROWS: u16 = 500;

pub(super) struct VirtualTerminal {
    modes: ModeTracker,
    size: (u16, u16),
    screen: Option<Screen>,
}

struct Screen {
    // Execute parsed operations so that a dump contains only generated VT,
    // never attacker-supplied partial OSC/DCS payloads. ModeTracker carries
    // safe sequence prefixes, and utf8 holds at most three trailing bytes.
    parser: Parser,
    terminal: Terminal,
    utf8: Vec<u8>,
    history_bytes: usize,
    // The last operation printed a character. Only then is it defined what a
    // following REP repeats.
    printed: bool,
}

fn supported(cols: u16, rows: u16) -> bool {
    (1..=MAX_COLS).contains(&cols) && (1..=MAX_ROWS).contains(&rows)
}

impl VirtualTerminal {
    pub(super) fn new(cols: u16, rows: u16, history_bytes: usize) -> Self {
        // avt enforces a row limit, even across a resize. Bound it for the
        // widest supported grid and bound the encoded history separately.
        let history_rows = (history_bytes / usize::from(MAX_COLS)).min(1024);
        let screen = supported(cols, rows).then(|| Screen {
            parser: Parser::new(),
            terminal: Terminal::with_scrollback(
                usize::from(cols),
                usize::from(rows),
                Some(history_rows),
            )
            .expect("validated dimensions"),
            utf8: Vec::new(),
            history_bytes: history_bytes.min(MAX_SNAPSHOT / 2),
            printed: false,
        });
        Self {
            modes: ModeTracker::new(),
            size: (cols, rows),
            screen,
        }
    }

    pub(super) fn size(&self) -> (u16, u16) {
        self.size
    }

    pub(super) fn legacy_modes(&self, oldest: u64) -> Vec<u8> {
        self.modes.restore(oldest)
    }

    /// A keeper's retained tail may start mid-sequence or omit screen
    /// changes. Keep tracking legacy replay, but never certify a partial grid.
    pub(super) fn discontinuity(&mut self) {
        self.screen = None;
    }

    pub(super) fn feed(&mut self, data: &[u8], oldest: u64) {
        self.modes.feed(data, oldest);
        if let Some(screen) = &mut self.screen {
            if !screen.feed(data) {
                // A partially applied chunk must never become authoritative.
                self.discontinuity();
            }
        }
    }

    pub(super) fn resize(&mut self, cols: u16, rows: u16) {
        if self.size == (cols, rows) {
            return;
        }
        self.size = (cols, rows);
        if !supported(cols, rows) {
            self.discontinuity();
        } else if let Some(screen) = &mut self.screen {
            let cols = usize::from(cols);
            let (old_cols, _) = screen.terminal.size();
            if cols < old_cols {
                // avt splits rows before evicting excess history. Each
                // split retains its original allocation. A 1000 -> 1
                // column reflow could otherwise allocate gigabytes.
                // Wrapping a double-width glyph can leave one cell unused.
                let pieces = old_cols.div_ceil((cols - 1).max(1));
                let lines = screen.terminal.primary_screen().all_rows().count();
                if lines * old_cols * pieces > 8 << 20 {
                    self.discontinuity();
                    return;
                }
            }
            screen.terminal.resize(cols, usize::from(rows));
        }
    }

    pub(super) fn synchronized(&self) -> bool {
        self.modes.synchronized
    }

    pub(super) fn snapshot(&self) -> Option<Vec<u8>> {
        let screen = self.screen.as_ref()?;
        let terminal = &screen.terminal;
        let alternate = terminal.active_screen_kind() == ScreenKind::Alternate;
        // Check for unsupported modes before allocating the screen or history.
        let mut suffix = Vec::new();
        self.modes.snapshot_suffix(&mut suffix, alternate)?;
        let mut bytes = Vec::new();
        self.modes.snapshot_prefix(&mut bytes);
        screen.history(&mut bytes);
        screen.paint(&mut bytes)?;
        bytes.extend(suffix);
        bytes.extend_from_slice(&screen.utf8);
        (bytes.len() <= MAX_SNAPSHOT).then_some(bytes)
    }
}

impl Screen {
    fn feed(&mut self, data: &[u8]) -> bool {
        let mut complete;
        let data = if self.utf8.is_empty() {
            data
        } else {
            complete = std::mem::take(&mut self.utf8);
            complete.extend_from_slice(data);
            &complete
        };
        let (cols, rows) = self.terminal.size();
        // An input frame can consist entirely of REP 65535 or full-screen
        // erases. Bound expansion and evict scrollback after each operation.
        let mut work = (4usize << 20).saturating_add(data.len().saturating_mul(128));
        let mut chunks = data.utf8_chunks().peekable();
        while let Some(chunk) = chunks.next() {
            for op in self.parser.feed(chunk.valid()) {
                let cells = match &op {
                    // REP may also shift a row per glyph in insert mode.
                    Function::Rep(n) => usize::from(*n) * 128,
                    Function::Su(n) | Function::Sd(n) | Function::Il(n) | Function::Dl(n) => {
                        usize::from(*n).min(rows) * cols
                    }
                    Function::Ed(_) | Function::Decaln | Function::Ris => cols * rows,
                    Function::Decset(modes)
                        if modes.as_slice().iter().any(|mode| {
                            matches!(
                                mode,
                                DecMode::AltScreenBuffer | DecMode::SaveCursorAltScreenBuffer
                            )
                        }) =>
                    {
                        cols * rows
                    }
                    _ => 0,
                };
                let Some(left) = work.checked_sub(cells) else {
                    return false;
                };
                work = left;
                match &op {
                    Function::Print(_) | Function::Rep(_) => self.printed = true,
                    Function::Sgr(_) => {}
                    _ => self.printed = false,
                }
                if let Function::Print(text) = op {
                    // Ghostty keeps presentation selectors on the preceding
                    // cell. avt would advance a column for each one. Keep
                    // the base glyph and the cursor position, even across a
                    // chunk boundary. Live bytes retain the exact styling.
                    for run in text
                        .split(['\u{fe0e}', '\u{fe0f}'])
                        .filter(|s| !s.is_empty())
                    {
                        self.terminal.execute(Function::Print(run.into()));
                    }
                } else if op == Function::Ed(EdScope::SavedLines) {
                    // avt parses ED 3 but leaves history intact. Recreate
                    // its visible state so a resize cannot reveal erased
                    // history. The external parser continues uninterrupted.
                    if self.terminal.primary_screen().all_rows().count() > rows {
                        if !bounded_dump(&self.terminal) {
                            return false;
                        }
                        let visible = self.terminal.dump();
                        self.terminal.execute(Function::Ris);
                        self.terminal.feed(visible);
                    }
                } else {
                    self.terminal.execute(op);
                }
            }
            if !chunk.invalid().is_empty() {
                if chunks.peek().is_none()
                    && std::str::from_utf8(chunk.invalid()).is_err_and(|e| e.error_len().is_none())
                {
                    self.utf8.extend_from_slice(chunk.invalid());
                } else {
                    self.terminal.execute(self.parser.feed("\u{fffd}"));
                    self.printed = true;
                }
            }
        }
        true
    }

    fn history(&self, bytes: &mut Vec<u8>) {
        let (_, rows) = self.terminal.size();
        let screen = self.terminal.primary_screen();
        let count = screen.all_rows().count() - rows;
        if count == 0 {
            return;
        }
        let mut lines = Vec::new();
        let mut remaining = self.history_bytes;
        let history: Vec<_> = screen.all_rows().take(count).collect();
        for row in history.into_iter().rev() {
            let mut line = Vec::new();
            let mut pen = avt::Pen::default();
            let cells = row.cells();
            // A wrapped line must fill its row. The next one must print
            // at least one cell to commit the pending wrap.
            let len = if row.wraps_to_next() {
                cells.len()
            } else {
                cells
                    .iter()
                    .rposition(|cell| *cell != avt::Cell::default())
                    .map_or(1, |i| i + 1)
            };
            for cell in &cells[..len] {
                if cell.width() == 0 {
                    continue;
                }
                if cell.pen() != &pen {
                    pen = *cell.pen();
                    style(&mut line, &pen);
                }
                line.extend_from_slice(cell.char().encode_utf8(&mut [0; 4]).as_bytes());
            }
            if !pen.is_default() {
                line.extend_from_slice(b"\x1b[m");
            }
            if !row.wraps_to_next() {
                line.extend_from_slice(b"\r\n");
            } else if lines.is_empty() {
                line.extend_from_slice(b" \r");
            }
            let Some(left) = remaining.checked_sub(line.len()) else {
                break;
            };
            remaining = left;
            lines.push(line);
        }
        if !lines.is_empty() {
            for line in lines.into_iter().rev() {
                bytes.extend(line);
            }
            // Advance exactly the retained rows into scrollback, then home.
            for _ in 1..rows {
                bytes.extend_from_slice(b"\r\n");
            }
            bytes.extend_from_slice(b"\x1b[H");
        }
    }

    fn paint(&self, out: &mut Vec<u8>) -> Option<()> {
        let primary = self.terminal.primary_screen();
        let alternate = (self.terminal.active_screen_kind() == ScreenKind::Alternate)
            .then(|| self.terminal.screen());
        if !bounded_dump(&self.terminal) {
            return None;
        }
        // avt stores one scalar per head cell. Leave an existing view alone
        // while it displays combining clusters.
        for row in primary
            .visible_rows()
            .chain(alternate.into_iter().flat_map(|s| s.visible_rows()))
        {
            if row.cells().iter().any(|c| c.char().width() == Some(0)) {
                return None;
            }
        }
        // avt encodes cursor positions as DECRSPS, unsupported by libghostty
        // 1.0. Convert the generated records (including saved cursors) to CUP.
        let dump = without_padding(self.terminal.dump(), primary);
        let mut rest = dump.as_str();
        let mut screen = primary;
        while let Some(dcs) = rest.find('\u{90}') {
            let (body, sequence) = rest.split_at(dcs);
            let end = sequence.find('\u{9c}')? + '\u{9c}'.len_utf8();
            let (record, after) = sequence.split_at(end);
            let Function::Decrsps(cursor) = Parser::new().feed(record).next()? else {
                return None;
            };
            if cursor.origin_mode {
                // DECOM makes CUP relative to the scrolling region.
                return None;
            }
            if body.contains("\x1b[?1047h") {
                screen = alternate.unwrap_or(primary);
            }
            if body.contains("\x1b[?1047l") {
                screen = primary;
            }
            out.extend_from_slice(body.as_bytes());
            let row = usize::from(cursor.row);
            let col = usize::from(cursor.col);
            if cursor.pending_wrap {
                // CUP alone loses pending wrap. Repaint the edge cell
                // with its own pen and let the next live glyph wrap.
                let cells = screen.row(row.checked_sub(1)?)?.cells();
                let cell = cells.iter().rfind(|cell| cell.width() != 0)?;
                let start = col + 1 - usize::from(cell.width());
                write!(out, "\x1b[{row};{start}H").ok()?;
                style(out, cell.pen());
                write!(out, "{}", cell.char()).ok()?;
            } else {
                // The live cursor is the last record. The client remembers what
                // it printed last, so print that character again in its place.
                // Without autowrap the cursor can stand on it in the last column.
                let on_edge = col == self.terminal.size().0 && after.contains("\x1b[?7l");
                let last = (self.printed && !on_edge && !after.contains('\u{90}'))
                    .then(|| screen.row(row.checked_sub(1)?))
                    .flatten()
                    .and_then(|line| line.cells().get(..col.checked_sub(1)?))
                    .and_then(|cells| cells.iter().rfind(|cell| cell.width() != 0));
                if let Some(cell) = last {
                    let start = col - usize::from(cell.width());
                    write!(out, "\x1b[{row};{start}H").ok()?;
                    style(out, cell.pen());
                    write!(out, "{}", cell.char()).ok()?;
                } else {
                    write!(out, "\x1b[{row};{col}H").ok()?;
                }
            }
            rest = after;
        }
        out.extend_from_slice(rest.as_bytes());
        Some(())
    }
}

/// avt paints the rows of the primary screen up to their right edge. A client
/// that then shows the terminal narrower would wrap this padding into blank
/// rows. A row without text keeps one blank cell: it commits the wrap of a full
/// row above it.
fn without_padding(dump: String, primary: avt::Screen<'_>) -> String {
    // The primary screen comes first and ends before the first cursor record.
    let end = dump.find('\u{90}').unwrap_or(dump.len());
    let (mut rest, after) = dump.split_at(end);
    let mut out = String::with_capacity(dump.len());
    for row in primary.visible_rows().filter(|row| !row.wraps_to_next()) {
        let blank = row
            .cells()
            .iter()
            .rev()
            .take_while(|cell| {
                // The second half of a wide character is part of the text.
                cell.width() != 0 && cell.char() == ' ' && cell.pen().is_default()
            })
            .count();
        let kept = if blank == row.cells().len() { " " } else { "" };
        // As avt encodes a run of one character.
        let padding = match blank {
            0..=5 => " ".repeat(blank),
            _ => format!(" \x1b[{}b", blank - 1),
        };
        let Some((line, next)) = rest.split_once("\r\n") else {
            // The bottom row has no line break. What follows it are control
            // sequences without a space, so the last padding is this row's.
            if let Some(at) = rest.rfind(&padding).filter(|_| blank > 0) {
                out.push_str(&rest[..at]);
                out.push_str(kept);
                rest = &rest[at + padding.len()..];
            }
            break;
        };
        match line.strip_suffix(&padding).filter(|_| blank > 0) {
            Some(text) => {
                out.push_str(text);
                out.push_str(kept);
            }
            None => out.push_str(line),
        }
        out.push_str("\r\n");
        rest = next;
    }
    out.push_str(rest);
    out.push_str(after);
    out
}

// Limit the temporary operation list built by avt for alternating styles.
fn bounded_dump(terminal: &Terminal) -> bool {
    let active = terminal.screen();
    let primary =
        (terminal.active_screen_kind() == ScreenKind::Alternate).then(|| terminal.primary_screen());
    active
        .visible_rows()
        .chain(primary.into_iter().flat_map(|s| s.visible_rows()))
        .flat_map(|row| row.cells().chunk_by(|a, b| a.pen() == b.pen()))
        .nth(64 * 1024)
        .is_none()
}

fn style(out: &mut Vec<u8>, pen: &avt::Pen) {
    out.extend_from_slice(b"\x1b[0");
    for (enabled, code) in [
        (pen.is_bold(), b'1'),
        (pen.is_faint(), b'2'),
        (pen.is_italic(), b'3'),
        (pen.is_underline(), b'4'),
        (pen.is_blink(), b'5'),
        (pen.is_inverse(), b'7'),
        (pen.is_strikethrough(), b'9'),
    ] {
        if enabled {
            out.extend_from_slice(&[b';', code]);
        }
    }
    for (color, base) in [(pen.foreground(), 38), (pen.background(), 48)] {
        match color {
            Some(avt::Color::Indexed(n)) => write!(out, ";{base};5;{n}").expect("write to Vec"),
            Some(avt::Color::RGB(rgb)) => {
                write!(out, ";{base};2;{};{};{}", rgb.r, rgb.g, rgb.b).expect("write to Vec");
            }
            None => {}
        }
    }
    out.push(b'm');
}

#[cfg(test)]
mod tests;

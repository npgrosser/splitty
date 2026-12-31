//! The input line of an agent CLI, read from the active screen. The chat
//! types only while this line has the cursor. A dialog, a picker, a session
//! list and a shell do not have one.
use crate::terminal_engine::Screen;

/// Marks a line whose text runs in a shell.
const SHELL: char = '!';
/// Rows of text from which on a CLI can scroll its line.
const TALL: usize = 5;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Prompt {
    /// Text in the line that was not sent. Empty while the CLI shows a hint.
    pub draft: String,
    /// The line takes a command for a shell instead of a message.
    shell: bool,
    /// The beginning of the text can be out of sight.
    cut: bool,
    /// Its end is.
    more: bool,
    /// Rows that the CLI counts above the visible part.
    above: usize,
    /// The cursor is at the start, in front of this text. That is a hint or a
    /// draft, and looks the same.
    behind: String,
    /// A faint suggestion still needs the cursor check and a fresh echo.
    faint: bool,
    /// Characters before the cursor while it is in the first row.
    before: Option<usize>,
}

impl Prompt {
    fn new(shell: bool, draft: String) -> Self {
        Self {
            draft,
            shell,
            ..Self::default()
        }
    }

    /// The cursor waits at the start of these rows.
    fn start<'a>(shell: bool, text: impl IntoIterator<Item = &'a str>) -> Self {
        let rows = text.into_iter().map(str::trim);
        let rows = rows.filter(|row| !row.is_empty()).collect::<Vec<_>>();
        let mut prompt = Self::new(shell, String::new());
        if rows != [EDIT_HINT] {
            prompt.behind = rows.join("\n");
        }
        prompt
    }

    /// The cursor is in front of a hint or a draft.
    pub fn is_open(&self) -> bool {
        !self.behind.is_empty()
    }

    /// A delayed move to the end of a draft can look like the first
    /// echo. In particular any folded paste can look like another one.
    pub fn could_echo(&self, first: &Typed) -> bool {
        if self.faint && !self.more && first.images == 0 && self.behind == first.text {
            return false;
        }
        self.is_open()
            && (self.more
                || self.behind.lines().count() >= TALL
                || holds(&Self::new(self.shell, self.behind.clone()), first))
    }

    fn more(mut self, more: bool) -> Self {
        self.more = more;
        self
    }

    /// Without a count, any line of some height can be the end of a longer text.
    fn cut(mut self, cut: bool) -> Self {
        self.cut = cut;
        self
    }

    /// All of this text is in sight, and nothing else.
    pub fn shows(&self, typed: &Typed) -> bool {
        // Terminals change emoji, so any two of them count as alike elsewhere.
        // Here one message must not stand for another.
        let exact = || solid(&unmarked(&self.draft)) == solid(&unmarked(&typed.text));
        let plain = |text: &str| !text.contains(emoji);
        !self.cut
            && !typed.pasted
            && holds(self, typed)
            && (plain(&self.draft) && plain(&typed.text) || exact())
    }

    /// The line shows all of this text and nothing else. For `holds` its end is
    /// enough, or the mark of any paste, and two of the same emoji are one.
    pub fn has_once(&self, typed: &Typed) -> bool {
        let (shown, all) = (signs(&self.draft).0, signs(&typed.text).0);
        let own = all.strip_prefix(SHELL).filter(|_| self.shell);
        let whole = !self.cut && !self.more && !self.is_open();
        whole && holds(self, typed) && shown == own.unwrap_or(&all)
    }

    /// The text behind the cursor can be this one, the beginning of it, or more.
    pub fn hides(&self, typed: &Typed) -> bool {
        let (behind, all) = (signs(&self.behind).0, signs(&typed.text).0);
        self.is_open() && (all.starts_with(&behind) || behind.starts_with(&all))
    }

    /// What is left after some of the text was removed at its end.
    pub fn rest_of(&self, before: &Self) -> bool {
        !self.cut && solid(&before.draft).starts_with(&solid(&self.draft))
    }

    /// Ready for a message.
    pub fn is_empty(&self) -> bool {
        self.draft.is_empty() && !self.shell
    }

    /// Certainly empty, also behind the cursor and out of sight.
    pub fn is_free(&self) -> bool {
        self.is_empty() && !self.is_open() && !self.more
    }
}

/// Stands in the empty line of Claude Code while messages wait.
const EDIT_HINT: &str = "Press up to edit queued messages";

/// None for a CLI whose input line is not known. A visible cursor alone could
/// also be that of the shell after the CLI has ended.
/// Claude Code offers to take up at once what waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Offer {
    /// Its input line is certainly empty.
    Free,
    /// The line has a text, or may have one.
    WithDraft,
}

/// The offer stands below the last message that waits, above the input line.
/// Only the state of the agent comes in between, never a part of the
/// conversation, which can quote the same words.
pub(super) fn offer(screen: &Screen) -> Option<Offer> {
    find("claude", screen)?;
    offer_above_line(screen)
}

/// Codex can leave the ordinary editor active while it has a question.
/// Check the complete footer immediately above the recognized prompt.
pub(super) fn queued_questions(screen: &Screen) -> Option<u16> {
    let rows = screen.rows.get(..=usize::from(screen.cursor.1))?;
    let line = rows.iter().rposition(|r| r.starts_with('›'))?;
    let mut above = rows[..line]
        .iter()
        .rev()
        .map(|r| r.trim_matches(|c: char| c.is_whitespace() || sparkle(c)))
        .skip_while(|r| r.is_empty());
    let key = above.next()?;
    if ![
        "shift+← to answer",
        "shift+left to answer",
        "shift← to answer",
    ]
    .iter()
    .any(|label| key.eq_ignore_ascii_case(label))
    {
        return None;
    }
    let (n, kind) = above.next()?.strip_prefix('?')?.trim().split_once(' ')?;
    let n: u16 = n.parse().ok()?;
    if n == 0 || kind != if n == 1 { "question" } else { "questions" } {
        return None;
    }
    let title = above.next()?.strip_prefix(['•', '●', '·'])?.trim();
    (title == "Queued follow-up inputs").then_some(n)
}

pub(super) fn offer_above_line(screen: &Screen) -> Option<Offer> {
    let (col, line) = (screen.cursor.0, usize::from(screen.cursor.1));
    let above = screen.rows.get(..line)?;
    let offers = |row: &String| {
        let text = row.trim().strip_prefix('⎿').map(str::trim);
        text == Some("Queued · ctrl+enter to send now")
    };
    let at = above.iter().rposition(offers)?;
    // Further rows of a message are indented.
    let said = |row: &String| row.starts_with(['●', '❯']);
    let message = above[..at].iter().rfind(|row| said(row));
    if above[at..].iter().any(said) || !message.is_some_and(|row| row.starts_with('❯')) {
        return None;
    }
    // The line is empty where the cursor waits at the start of the only row,
    // with nothing behind it but the hint for this state.
    let text = screen.rows[line].strip_prefix('❯').map(str::trim);
    let empty = matches!(text, Some("" | EDIT_HINT));
    let only = screen.rows.get(line + 1).is_some_and(|row| border(row))
        && above.last().is_some_and(|row| scrolled(row, '↑').is_none());
    Some(if empty && only && col <= 2 {
        Offer::Free
    } else {
        Offer::WithDraft
    })
}

/// What Claude runs with, as its start screen says. Its record names that only
/// from the first answer on, and its settings can name an effort that does not
/// apply to the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Setup {
    pub model: String,
    pub effort: Option<String>,
    /// The effort comes from the hint that Claude takes away again.
    pub hinted: bool,
}

#[cfg(test)]
fn setup(screen: &Screen) -> Option<Setup> {
    find("claude", screen)?;
    setup_above_line(screen)
}

pub(super) fn setup_above_line(screen: &Screen) -> Option<Setup> {
    const NAME: &str = "Claude Code v";
    /// Cells that the picture beside the name takes. Text of a conversation
    /// is indented, so a quoted start screen has its name further to the right.
    const PICTURE: usize = 11;
    let split = |row: &str| {
        let at = row.char_indices().nth(PICTURE).map(|(i, _)| i);
        at.unwrap_or(row.len())
    };
    let is_picture = |text: &str| text.chars().all(|c| c == ' ' || is_block(c));
    // Further up can be the screen of one that has ended.
    let row = screen.rows.windows(2).rev().find_map(|rows| {
        if !rows[0].contains(NAME) {
            return None;
        }
        let (picture, name) = rows[0].split_at(split(&rows[0]));
        let (more, row) = rows[1].split_at(split(&rows[1]));
        let is_start = name.starts_with(NAME)
            && is_picture(picture)
            && is_picture(more)
            && more.contains(is_block);
        is_start.then_some(row)
    })?;
    let text = row.split(" · ").next()?.trim();
    let (model, with) = text.split_once(" with ").unwrap_or((text, ""));
    if model.is_empty() || model.chars().count() > 60 || model.contains('…') {
        return None;
    }
    // A narrow terminal cuts the end off.
    let stated = with.split_once(' ').and_then(|(word, _)| level(word));
    let hinted = stated.is_none();
    let effort = stated.or_else(|| hint(screen));
    Some(Setup {
        model: model.to_owned(),
        hinted: hinted && effort.is_some(),
        effort,
    })
}

/// For its first seconds Claude names the effort alone in the row above the
/// input line, behind a circle that is filled as far.
fn hint(screen: &Screen) -> Option<String> {
    let line = usize::from(screen.cursor.1);
    let top = screen.rows.get(..line)?.iter().rposition(|r| border(r))?;
    let row = screen.rows[..top].last()?.trim();
    let (sign, word) = row.strip_suffix(" · /effort")?.split_once(' ')?;
    let mut sign = sign.chars();
    let is_sign = matches!(sign.next(), Some('\u{25a0}'..='\u{25ff}')) && sign.next().is_none();
    level(word).filter(|_| is_sign)
}

fn level(word: &str) -> Option<String> {
    let fits = (1..=12).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_lowercase());
    fits.then(|| word.to_owned())
}

fn is_block(c: char) -> bool {
    ('\u{2580}'..='\u{259f}').contains(&c)
}

pub(super) fn find(cli: &str, screen: &Screen) -> Option<Prompt> {
    let mut prompt = match cli {
        "claude" => boxed(screen, '❯')
            .or_else(|| claude_without_rules(screen))
            .filter(|line| !is_subagents(line, screen)),
        "agy" => boxed(screen, '>'),
        "codex" => indented(screen, '›'),
        "opencode" => barred(screen),
        _ => None,
    }?;
    prompt.faint = prompt.is_open() && screen.cursor_faint;
    Some(prompt)
}

/// Some redraws leave both rules blank. Accept only the main single-line
/// editor with Claude's hidden cursor, its own marker and the mode footer
/// immediately below it. A bare chevron could be the shell or a picker.
fn claude_without_rules(screen: &Screen) -> Option<Prompt> {
    let (col, row) = (usize::from(screen.cursor.0), usize::from(screen.cursor.1));
    let rows = &screen.rows;
    if screen.cursor_visible
        || col < 2
        || !rows.get(row.checked_sub(1)?)?.trim().is_empty()
        || !rows.get(row + 1)?.trim().is_empty()
    {
        return None;
    }
    let rest = rows[row].strip_prefix('❯')?;
    let text = if rest.is_empty() {
        ""
    } else {
        rest.strip_prefix('\u{a0}')?
    };
    let footer = rows.get(row + 2..)?;
    let end = footer.iter().rposition(|r| !r.trim().is_empty())?;
    if end > 4
        || !footer[end].contains("(shift+tab to cycle)")
        || footer[..=end]
            .iter()
            .any(|row| row.contains("◯ main") || row.trim_start().starts_with('❯'))
    {
        return None;
    }
    let first = footer[0].trim_start();
    let model = first.strip_prefix('[').and_then(|s| s.split_once(']'));
    let status = model.is_some_and(|(model, _)| {
        matches!(
            model.split_whitespace().next(),
            Some("Opus" | "Sonnet" | "Haiku")
        )
    });
    if !(status || end == 0 && first.starts_with("⏵⏵ ")) {
        return None;
    }
    if col == 2 {
        return Some(Prompt::start(false, [text]));
    }
    if text.is_empty() {
        return None;
    }
    let mut prompt = Prompt::new(false, text.to_owned());
    prompt.before = Some(col - 2);
    Some(prompt)
}

/// The view of a subagent has the same line, for messages to that one. The list
/// below then has the conversation itself as another entry. Where there is no
/// room for it, only the hint tells.
fn is_subagents(line: &Prompt, screen: &Screen) -> bool {
    let entry = |row: &String| row.trim_start_matches(['❯', ' ']) == "◯ main";
    let below = screen.rows.iter().rposition(|row| border(row));
    let hint = line.behind.strip_prefix("Message @");
    let hint = hint.and_then(|rest| rest.strip_suffix('…'));
    hint.is_some_and(|name| !name.contains(char::is_whitespace))
        || below.is_some_and(|end| screen.rows[end..].iter().any(entry))
}

/// The line while the list of subagents below it has the keyboard. A letter
/// would be a command there, such as the one that stops a subagent.
pub(super) fn beside_list(cli: &str, screen: &Screen) -> Option<Prompt> {
    let (col, row) = (screen.cursor.0, usize::from(screen.cursor.1));
    let above = screen
        .rows
        .get(..row)
        .filter(|_| cli == "claude" && col == 0)?;
    let edge = |row: &String| row.starts_with('─') || row.ends_with('─');
    // A list further up is text of the conversation. The line comes after it.
    if screen.rows[row..].iter().any(edge) {
        return None;
    }
    let end = above
        .iter()
        .rposition(edge)
        .filter(|end| border(&above[*end]))?;
    let hint = above.get(end + 1)?.trim_start();
    let lists = ["↑/↓ to select", "enter to view"];
    if !lists.iter().any(|text| hint.starts_with(text)) {
        return None;
    }
    // Further rows of a draft are indented, and it can have a rule as well.
    let sign = |row: &String| row.chars().next().filter(|c| ['❯', SHELL].contains(c));
    let start = |rows: &[String]| edge(&rows[0]) && sign(&rows[1]).is_some();
    let first = above[..end].windows(2).rposition(start)? + 1;
    let sign = sign(&above[first])?;
    let rest = above[first + 1..end].iter().map(String::as_str);
    let text = std::iter::once(&above[first][sign.len_utf8()..]).chain(rest);
    Some(Prompt::start(sign == SHELL, text)).filter(|line| !is_subagents(line, screen))
}

/// OpenCode's line has a bar on the left, a blank row above and below the text
/// and the name of its agent at the end. Suggestions stand right above it and
/// have a second bar. Other text can follow to the right of the line.
fn barred(screen: &Screen) -> Option<Prompt> {
    let lower = |row: &String| row.trim_start().starts_with("╹▀▀▀▀");
    let end = screen.rows.iter().rposition(lower)?;
    let bar = screen.rows[end].chars().position(|c| c == '╹')?;
    let width = screen.rows[end].chars().skip(bar + 1);
    let width = width.take_while(|c| *c == '▀').count();
    let has_bar = |y: &usize| screen.rows[*y].chars().nth(bar) == Some('┃');
    let part = |y: usize| {
        let row = screen.rows[y].chars().skip(bar + 1).take(width);
        row.collect::<String>().trim_end().to_owned()
    };
    let start = (0..end).rev().take_while(has_bar).last()?;
    let blank = (start..end).find(|y| !part(*y).ends_with('┃'))?;
    // Blank row, text, blank row and name.
    if end < blank + 4 || !part(blank).is_empty() || !part(end - 2).is_empty() {
        return None;
    }
    let name = part(end - 1);
    if name.is_empty() {
        return None;
    }
    let shell = name.trim() == "Shell";
    let (col, row) = (usize::from(screen.cursor.0), usize::from(screen.cursor.1));
    let (first, last) = (blank + 1, end - 3);
    if !screen.cursor_visible || !(first..=last).contains(&row) || col <= bar {
        return None;
    }
    let rows = (first..=last).map(part).collect::<Vec<_>>();
    if row == first && col <= bar + 3 {
        return Some(Prompt::start(shell, rows.iter().map(String::as_str)));
    }
    let draft = join(indent(&rows[0]), &rows[1..]);
    let mut prompt = Prompt::new(shell, draft).cut(rows.len() >= TALL);
    prompt.before = (row == first).then(|| col.saturating_sub(bar + 3));
    Some(prompt)
}

/// A border starts in the first column. The text is indented, so a line of
/// the same signs in it is no border.
fn border(row: &str) -> bool {
    row.chars().count() >= 8 && row.chars().all(|c| c == '─')
}

fn indent(row: &str) -> &str {
    let mut chars = row.chars();
    for _ in 0..2 {
        if !matches!(chars.clone().next(), Some(' ' | '\u{a0}')) {
            break;
        }
        chars.next();
    }
    chars.as_str()
}

/// `── ↑ 3 more ──` counts the rows of a long text that are out of sight.
fn scrolled(row: &str, arrow: char) -> Option<usize> {
    let (before, count) = row.split_once(&format!("─ {arrow} "))?;
    let (count, _) = count.split_once(" more ─")?;
    before.chars().all(|c| c == '─').then_some(())?;
    count.parse().ok()
}

/// Two horizontal lines around the marker in the first column.
fn boxed(screen: &Screen, marker: char) -> Option<Prompt> {
    let (col, row) = (usize::from(screen.cursor.0), usize::from(screen.cursor.1));
    let rows = &screen.rows;
    let end =
        (row + 1..rows.len()).find(|y| border(&rows[*y]) || scrolled(&rows[*y], '↓').is_some())?;
    let more = !border(&rows[end]);
    let mut first = row;
    let mut hidden = None;
    let sign = loop {
        let above = &rows[first.checked_sub(1)?];
        let sign = rows[first].chars().next();
        // The name of a session can leave little of the upper border.
        let edge = above.starts_with('─') || above.ends_with('─');
        if edge && sign.is_some_and(|c| [marker, SHELL].contains(&c)) {
            break sign;
        }
        if above.starts_with('─') {
            hidden = Some(scrolled(above, '↑')?);
            break None;
        }
        first -= 1;
    };
    // A hint starts where the cursor waits for the first character.
    if let Some(sign) = sign.filter(|_| first == row && col <= 2) {
        let line = &rows[first][sign.len_utf8()..];
        let rest = rows[first + 1..end].iter().map(String::as_str);
        let text = std::iter::once(line).chain(rest);
        return Some(Prompt::start(sign == SHELL, text).more(more));
    }
    let text = &rows[first];
    let line = sign.map_or_else(
        || indent(text),
        |sign| {
            let line = &text[sign.len_utf8()..];
            line.strip_prefix(['\u{a0}', ' ']).unwrap_or(line)
        },
    );
    let draft = join(line, &rows[first + 1..end]);
    // Blank rows can be all that is in sight of a long text.
    if sign.is_none() && draft.is_empty() {
        return None;
    }
    let mut prompt = Prompt::new(sign == Some(SHELL), draft).cut(hidden.is_some());
    prompt.above = hidden.unwrap_or(0);
    prompt.before = (row == first).then(|| col.saturating_sub(2));
    Some(prompt.more(more))
}

fn join<'a>(first: &'a str, rest: impl IntoIterator<Item = &'a String>) -> String {
    let mut draft = first.to_owned();
    for row in rest {
        draft.push('\n');
        draft.push_str(indent(row));
    }
    draft.trim_end().to_owned()
}

/// Codex shows both the marker and the cursor on a free-text choice. Its
/// submit and skip hints stay in the footer even when the answer wraps or
/// the question scrolls out of sight. A narrow pane can split the hints.
fn answer_footer(below: &[String]) -> bool {
    let footer = below
        .rsplit(String::is_empty)
        .find(|block| !block.is_empty());
    footer.is_some_and(|rows| {
        rows.iter()
            .flat_map(|row| row.split_whitespace())
            .take(4)
            .eq(["enter", "submit", "^]", "skip"])
    })
}

/// A marker with an indented continuation, possibly to the right of a list
/// that ends in `│`.
fn indented(screen: &Screen, marker: char) -> Option<Prompt> {
    let (col, row) = (usize::from(screen.cursor.0), usize::from(screen.cursor.1));
    if !screen.cursor_visible || row >= screen.rows.len() {
        return None;
    }
    let plain = |row: &String| row.replace(sparkle, " ").trim_end().to_owned();
    let rows = &screen.rows.iter().map(plain).collect::<Vec<_>>();
    let part = |y: usize, at: usize| rows[y].chars().skip(at).collect::<String>();
    let blank = |y: usize, at: usize| part(y, at).trim().is_empty();
    let continues = |y: usize, at: usize| blank(y, at) || part(y, at).starts_with("  ");
    // The border of a list goes on above and below. One in a single row is
    // part of a shell's prompt.
    let border = |y: usize, at: usize| {
        let has = |y: Option<usize>| {
            let row = y.and_then(|y| rows.get(y));
            row.is_some_and(|row| row.chars().nth(at) == Some('│'))
        };
        has(y.checked_sub(1)) && has(Some(y + 1))
    };
    let start = |y: usize| {
        let mut free = true;
        rows[y].chars().enumerate().position(|(at, c)| {
            let begins = free && [marker, SHELL].contains(&c);
            free = (free && c == ' ') || (c == '│' && border(y, at));
            begins
        })
    };
    // The text can contain the marker too, but only further to the right.
    let mut found = None;
    for y in (0..=row).rev() {
        let Some(at) = start(y) else { continue };
        let outside = found.is_none_or(|(_, inner)| at < inner);
        if outside && (y + 1..=row).all(|below| continues(below, at)) {
            found = Some((y, at));
        }
    }
    let (first, at) = found?;
    let sign = rows[first].chars().nth(at);
    // Empty lines belong to the text while the cursor is still below.
    let below = (row + 1..rows.len()).take_while(|y| !blank(*y, at) && continues(*y, at));
    let last = below.last().unwrap_or(row);
    if answer_footer(&rows[last + 1..]) {
        return None;
    }
    // Codex has a line of its own below, or arrows at the right edge once the
    // text takes all of the screen. A shell's prompt has neither.
    let arrow = |y: usize, sign| rows[y].strip_suffix(sign).filter(|r| r.ends_with("  "));
    let (up, down) = (arrow(first, '↑'), arrow(last, '↓'));
    let cut = up.is_some() || down.is_some();
    if !cut && !(last + 1..rows.len()).any(|y| !blank(y, at)) {
        return None;
    }
    if first == row && col <= at + 2 {
        let text = (first..=last).map(|y| part(y, at + 1)).collect::<Vec<_>>();
        let text = text.iter().map(String::as_str);
        return Some(Prompt::start(sign == Some(SHELL), text).more(down.is_some()));
    }
    let shown = |y: usize, at: usize| {
        let row = [up.filter(|_| y == first), down.filter(|_| y == last)];
        let row = row.into_iter().flatten().next().unwrap_or(&rows[y]);
        row.trim_end().chars().skip(at).collect::<String>()
    };
    let line = shown(first, at + 1);
    let rest = (first + 1..=last).map(|y| shown(y, at)).collect::<Vec<_>>();
    let draft = join(line.strip_prefix(' ').unwrap_or(&line), &rest);
    let mut prompt = Prompt::new(sign == Some(SHELL), draft).cut(cut);
    prompt.before = (row == first).then(|| col.saturating_sub(at + 2));
    Some(prompt.more(down.is_some()))
}

/// Rows from the upper border of a dialog to the end of the screen. Claude
/// Code draws a solid line across the terminal between it and the history.
pub(super) fn dialog(cli: &str, screen: &Screen) -> Option<usize> {
    let solid = |row: &String| {
        let row = row.trim();
        row.chars().count() >= 8 && row.chars().all(|c| matches!(c, '─' | '━' | '▔' | '▁'))
    };
    let top = screen
        .rows
        .iter()
        .rposition(solid)
        .filter(|_| cli == "claude")?;
    let last = screen.rows.iter().rposition(|row| !row.is_empty())?;
    Some(last + 1 - top)
}

/// What was typed into a line so far.
#[derive(Debug, Default)]
pub(super) struct Typed {
    pub text: String,
    /// Files that became attachments.
    pub images: usize,
    pub pasted: bool,
}

/// Rows are wrapped anywhere.
fn solid(text: &str) -> String {
    text.split_whitespace().collect()
}

/// Without the marks of pictures. The CLI numbers them in its own way.
fn unmarked(text: &str) -> String {
    let mut parts = text.split("[Image #");
    let mut plain = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        plain.push_str(part.split_once(']').map_or(part, |(_, rest)| rest));
    }
    plain
}

impl Typed {
    /// Several messages in one line.
    pub fn joined(all: &[Self]) -> Self {
        let texts = all.iter().map(|t| t.text.as_str()).collect::<Vec<_>>();
        Self {
            text: texts.join("\n"),
            images: all.iter().map(|t| t.images).sum(),
            pasted: all.iter().any(|t| t.pasted),
        }
    }
}

/// Codex plays with these dots around its line until something is typed.
fn sparkle(c: char) -> bool {
    matches!(c, '\u{2800}'..='\u{28ff}')
}

fn emoji(c: char) -> bool {
    matches!(c, '\u{2300}'..='\u{23ff}' | '\u{2600}'..='\u{27bf}' | '\u{2b00}'..='\u{2bff}' | '\u{1f000}'..='\u{1fbff}' | '\u{e0020}'..='\u{e007f}')
}

/// All visible signs, and the number of attachments. Rows are wrapped anywhere,
/// terminals drop signs without a width, and a CLI may compose letters.
fn signs(text: &str) -> (String, usize) {
    let (mut plain, mut images) = (String::new(), 0);
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once("[Image #") {
        plain.push_str(before);
        let number = tail.split_once(']');
        match number.filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            Some((_, tail)) => {
                images += 1;
                rest = tail;
            }
            None => {
                plain.push_str("[Image #");
                rest = tail;
            }
        }
    }
    plain.push_str(rest);
    let hidden = |c: char| {
        c.is_whitespace()
            || sparkle(c)
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{fe00}'..='\u{fe0f}')
    };
    let composed = icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(&plain);
    let signs = composed.chars().filter(|c| !hidden(*c)).collect();
    (signs, images)
}

/// A CLI may take emoji apart, so any of those are alike.
fn alike(signs: &str) -> String {
    let mut result = String::with_capacity(signs.len());
    for c in signs.chars() {
        if !emoji(c) {
            result.push(c);
        } else if !result.ends_with('\u{fffd}') {
            result.push('\u{fffd}');
        }
    }
    result
}

/// The line holds this text and nothing else. A command can have a hint behind
/// it, and a paste can be folded into a marker.
pub(super) fn holds(prompt: &Prompt, typed: &Typed) -> bool {
    let text = typed.text.trim_start();
    if prompt.shell && !text.starts_with(SHELL) {
        return false;
    }
    let (shown, attached) = signs(&prompt.draft);
    let (all, named) = signs(text);
    let (shown, all) = (alike(&shown), alike(&all));
    let all = if prompt.shell {
        &all[SHELL.len_utf8()..]
    } else {
        &all
    };
    let expected = typed.images + named;
    if attached != expected && !(prompt.cut && attached < expected) {
        return false;
    }
    if prompt.is_empty() {
        return false;
    }
    let folded = shown
        .strip_prefix("[Pasted")
        .and_then(|s| s.strip_suffix(']'));
    if typed.pasted && folded.is_some_and(|s| !s.contains(['[', ']'])) {
        return true;
    }
    if shown == all {
        return true;
    }
    if text.starts_with('/') {
        // The cursor stands between them. Behind both, it is all one text.
        let text = text.trim_end();
        let behind = prompt.draft.strip_prefix(text);
        let typed = prompt.before.is_some_and(|n| {
            let before = prompt.draft.chars().take(n).collect::<String>();
            n >= text.chars().count() && before.trim_end() == text
        });
        return typed && behind.is_some_and(|hint| hint.starts_with([' ', '\u{a0}']));
    }
    prompt.cut && shown.chars().count() >= 16 && all.ends_with(&shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(rows: &[&str], cursor: (u16, u16), cursor_visible: bool) -> Screen {
        Screen {
            rows: rows.iter().map(|r| (*r).to_owned()).collect(),
            cursor,
            cursor_visible,
            cursor_faint: false,
        }
    }

    fn draft(cli: &str, screen: &Screen) -> Option<String> {
        find(cli, screen).map(|p| p.draft)
    }

    const LINE: &str = "────────────────────────────────";

    #[test]
    fn a_list_of_subagents_has_the_keyboard_or_the_line() {
        const NAMED: &str = "─────────────────────── Work 0 ─";
        let rows = |edge: &'static str, line: &'static str, list: &[&'static str]| {
            let mut rows = vec!["  ◻ Task 15 of the list", "", edge, line, LINE];
            rows.extend(list);
            rows
        };
        let own = "  ⏵⏵ auto mode on · ↓ to manage";
        let listed = [own, "", "  ● main", "  ◯ general-purpose  Work 0  13s"];
        let at = |rows: &[&str], row: u16| {
            let cursor = (if row == 3 { 2 } else { 0 }, row);
            let screen = screen(rows, cursor, false);
            let draft = |p: Prompt| p.behind + &p.draft;
            let line = find("claude", &screen).map(draft);
            (line, beside_list("claude", &screen).map(draft))
        };
        let some = |text: &str| Some(text.to_owned());
        assert_eq!(at(&rows(LINE, "❯ ", &listed), 3), (some(""), None));

        let main = [
            "  ↑/↓ to select",
            "",
            "❯ ● main",
            "  ◯ general-purpose  Work 0",
        ];
        assert_eq!(at(&rows(LINE, "❯ ", &main), 7), (None, some("")));
        let hint = "  enter to view · x to stop · ctrl+x ctrl+k to stop all agents";
        let other = [hint, "", "  ● main", "❯ ◯ general-purpose  Work 0"];
        assert_eq!(
            at(&rows(NAMED, "❯ a draft", &other), 8),
            (None, some("a draft"))
        );
        assert_eq!(at(&rows(LINE, "  1. Yes", &other), 8), (None, None));
        assert_eq!(
            at(&rows(LINE, "❯ ", &["  Do you want to?", "", "❯ 1. Yes"]), 7),
            (None, None)
        );

        // What stands in the view of a subagent goes to that one.
        let viewed = [own, "", "  ◯ main", "  ● general-purpose  Work 0"];
        assert_eq!(at(&rows(NAMED, "❯ go", &viewed), 3), (None, None));
        let selected = [hint, "", "❯ ◯ main", "  ● general-purpose  Work 0"];
        assert_eq!(at(&rows(NAMED, "❯ go", &selected), 7), (None, None));
        let message = "❯ Message @general-purpose…";
        assert_eq!(at(&rows(NAMED, message, &[own]), 3), (None, None));
        let written = "❯ Message @alice about it";
        assert_eq!(
            at(&rows(NAMED, written, &listed), 3),
            (some("Message @alice about it"), None)
        );

        // A copy of a list in the conversation, with the line below it.
        let mut quoted = rows(LINE, "❯ ", &other);
        quoted.extend([NAMED, "❯ ", LINE, own]);
        assert_eq!(at(&quoted, 10).1, None);
        let cursor = |col| screen(&quoted, (col, 10), false);
        assert!(find("claude", &cursor(2)).is_some());
        assert!(beside_list("claude", &cursor(0)).is_none());
        // A rule in the draft is no border.
        let ruled = [
            "a",
            LINE,
            "❯ one",
            "  ─── two ───",
            LINE,
            hint,
            "",
            "  ● main",
        ];
        assert_eq!(at(&ruled, 7), (None, some("one\n─── two ───")));
    }

    #[test]
    fn a_start_screen_names_the_model_and_the_effort() {
        const CWD: &str = " ▝▝   ▝▝   /w";
        let read = |head: &[&str], hint: &str| {
            let mut rows = head.to_vec();
            rows.extend([CWD, "", hint, LINE, "❯ ", LINE]);
            let line = u16::try_from(rows.len() - 2).unwrap();
            let setup = setup(&screen(&rows, (2, line), true));
            setup.map(|s| (s.model, s.effort.unwrap_or_default()))
        };
        let is = |model: &str, effort: &str| Some((model.to_owned(), effort.to_owned()));
        let name = " ▐▛███▛█   Claude Code v2.1.358";
        let plain = "▝▜██████▀  Opus 5.6 · API Usage Billing";
        let hint = "                    ◐ medium · /effort";
        assert_eq!(read(&[name, plain], hint), is("Opus 5.6", "medium"));
        assert_eq!(read(&[name, plain], ""), is("Opus 5.6", ""));
        let set = "▝▜██████▀  Opus 5.6 with max effort · API Usage Billing";
        assert_eq!(read(&[name, set], ""), is("Opus 5.6", "max"));
        // A narrow terminal has a row for each, and cuts it off.
        let narrow = "           Claude Code v2.1.358";
        for (row, effort) in [
            (" ▐▛███▛█   Opus 5.6 with xhigh effort", "xhigh"),
            (" ▐▛███▛█   Opus 5.6 with xhigh effo…", "xhigh"),
            (" ▐▛███▛█   Opus 5.6 with xhi…", ""),
        ] {
            let head = [narrow, row, "▝▜██████▀  API Usage Billing"];
            assert_eq!(read(&head, ""), is("Opus 5.6", effort), "{row}");
        }
        // The last one counts, and a conversation can quote one.
        let other = "▝▜██████▀  Haiku 5.5 · API Usage Billing";
        assert_eq!(
            read(&[name, set, CWD, name, other], ""),
            is("Haiku 5.5", "")
        );
        let quoted = ["● It says: Claude Code v2.1.358", "           Haiku 5.5"];
        assert_eq!(read(&quoted, hint), None);
        let copied = ["  Claude Code v2.1.358", "  Haiku 5.5 with max effort"];
        let copied = [name, plain, CWD, "❯ It says:", copied[0], copied[1]];
        assert_eq!(read(&copied, ""), is("Opus 5.6", ""));
        let (first, second) = (format!("❯ {name}"), format!("  {other}"));
        assert_eq!(read(&[&first, &second], ""), None);
        for text in [
            "  try high · /effort",
            "◐ try high · /effort",
            "◐◐ high · /effort",
        ] {
            assert_eq!(read(&[name, plain], text), is("Opus 5.6", ""), "{text}");
        }
        // Without its input line it can be over.
        assert_eq!(setup(&screen(&[name, set], (0, 1), true)), None);
    }

    /// With the cursor in front of it a text looks like a hint, except the one
    /// that everybody knows.
    #[test]
    fn a_line_is_free_only_without_any_text() {
        const MORE: &str = "──────── ↓ 2 more ──────────────";
        for (row, end, free, hides) in [
            ("❯", LINE, true, false),
            ("❯\u{a0}Press up to edit queued messages", LINE, true, false),
            ("❯", MORE, false, false),
            ("❯\u{a0}go on", LINE, false, true),
            ("❯\u{a0}go", LINE, false, true),
            ("❯\u{a0}go on there", LINE, false, true),
            ("❯\u{a0}private", LINE, false, false),
        ] {
            let line = find("claude", &screen(&[LINE, row, end], (2, 1), true)).unwrap();
            assert!(line.is_empty());
            assert_eq!(line.is_free(), free, "{row} {end}");
            assert_eq!(line.hides(&text("go on")), hides, "{row}");
        }
    }

    #[test]
    fn a_line_with_more_than_a_text_does_not_have_it_once() {
        let line = |draft: &str| Prompt::new(false, draft.into());
        let long = "the same words again and again";
        for (line, typed, once) in [
            (line("go on"), "go on", true),
            (line("go\n on"), "go on", true),
            (line("go ongo on"), "go on", false),
            (line("👍"), "👍", true),
            (line("👍👍"), "👍", false),
            (line("go on").more(true), "go on", false),
            (line("/model opus"), "/model", false),
            (Prompt::new(true, "ls".into()), "!ls", true),
            (Prompt::new(true, "lsls".into()), "!ls", false),
            (Prompt::start(true, [""]), "!", true),
            (Prompt::start(true, ["private"]), "!", false),
            (line(long), long, true),
            (line(long).cut(true), long, false),
        ] {
            assert_eq!(line.has_once(&text(typed)), once, "{typed}");
        }
        let paste = Typed {
            pasted: true,
            ..text(long)
        };
        assert!(line(long).has_once(&paste));
        // Any other paste has such a mark as well.
        assert!(!line("[Pasted text #1 +18 lines]").has_once(&paste));
    }

    #[test]
    fn claude_offers_to_send_only_below_what_waits() {
        const QUEUED: &str = "  ⎿  Queued · ctrl+enter to send now";
        const HINT: &str = "❯\u{a0}Press up to edit queued messages";
        let offered = |rows: &[&str], line: &[&str], end: &str, col| {
            let rows = [rows, &["", "✻ Working… (9s)", LINE], line, &[end]].concat();
            let row = rows.iter().rposition(|row| row.starts_with('❯')).unwrap();
            offer(&screen(&rows, (col, row as u16), false))
        };
        let waits = ["● Text", "❯ first", "❯ later:", "  ● in two rows", QUEUED];
        for line in ["❯", HINT] {
            assert_eq!(offered(&waits, &[line], LINE, 2), Some(Offer::Free));
        }
        // Text that nobody has sent, whole or in part, with the cursor at its
        // start or end.
        let mixed = "❯\u{a0}private Press up to edit queued messages";
        let more = "──────── ↓ 2 more ──────────────";
        for (line, end, col) in [
            (&["❯\u{a0}secret"][..], LINE, 2),
            (&["❯\u{a0}secret"], LINE, 8),
            (&[mixed], LINE, 2),
            (&[HINT, "  secret"], LINE, 2),
            (&["❯", "  secret"], LINE, 2),
            (&["❯"], more, 2),
            (&["❯", "  ────────────", "  secret"], LINE, 2),
            (&[HINT], LINE, 34),
        ] {
            let found = offered(&waits, line, end, col);
            assert_ne!(found, Some(Offer::Free), "{line:?} {end}");
        }
        // The name of a session in the border.
        let named = [
            "❯ later",
            QUEUED,
            "✻ Working… (9s)",
            " a-rather-long-session-name-for-a-narrow-pa… ─",
            "❯",
            LINE,
        ];
        assert_eq!(offer(&screen(&named, (2, 4), false)), Some(Offer::Free));
        // The same words in the conversation.
        for rows in [
            &["❯ later", "● Try ctrl+enter to send now"][..],
            &["● Example:", QUEUED],
            &["❯ later", QUEUED, "● Done"],
        ] {
            assert_eq!(offered(rows, &["❯"], LINE, 2), None, "{rows:?}");
        }
        let dialog = [
            "❯ later",
            QUEUED,
            LINE,
            " Proceed?",
            " ❯ 1. Yes",
            "   2. No",
        ];
        assert_eq!(offer(&screen(&dialog, (1, 4), false)), None);
    }

    #[test]
    fn claude_shows_its_line_while_idle_working_and_with_a_draft() {
        let empty = screen(
            &["● Done", LINE, "❯", LINE, "  ⏵⏵ auto mode on"],
            (2, 2),
            false,
        );
        assert_eq!(draft("claude", &empty).as_deref(), Some(""));
        let hint = screen(
            &[LINE, "❯\u{a0}Press up to edit queued messages", LINE],
            (2, 1),
            false,
        );
        assert_eq!(draft("claude", &hint).as_deref(), Some(""));
        let typed = screen(
            &[
                LINE,
                "❯\u{a0}a draft",
                "   second line",
                "  third",
                LINE,
                "  Opus | 12%",
            ],
            (7, 3),
            false,
        );
        assert_eq!(
            draft("claude", &typed).as_deref(),
            Some("a draft\n second line\nthird")
        );
        // The marker is out of sight above a long text.
        let above = "── ↑ 12 more ──────────────────";
        let long = screen(&[above, "  many words", "  and more", LINE], (10, 2), false);
        assert_eq!(
            draft("claude", &long).as_deref(),
            Some("many words\nand more")
        );
        let list = screen(&[LINE, "  ↑ 3 more", "  Opus", LINE], (2, 2), false);
        assert_eq!(draft("claude", &list), None);
        let below = "── ↓ 5 more ───────────────────";
        let middle = screen(&[above, "  many words", "  and more", below], (2, 1), false);
        assert_eq!(
            draft("claude", &middle).as_deref(),
            Some("many words\nand more")
        );
        let gap = screen(&[above, "", "", below], (2, 1), false);
        assert_eq!(draft("claude", &gap), None);
        // Copied from a terminal.
        let copied = [
            LINE,
            "❯\u{a0}see",
            "  ────────────",
            "  ❯ old",
            "  ────────────",
            LINE,
        ];
        assert_eq!(
            draft("claude", &screen(&copied, (14, 4), false)).as_deref(),
            Some("see\n────────────\n❯ old\n────────────")
        );
        // The name of a session can fill the border of a narrow pane.
        let named = screen(
            &[" a-rather-long-session-name-for-a-narrow-pa… ─", "❯", LINE],
            (2, 1),
            false,
        );
        assert_eq!(draft("claude", &named).as_deref(), Some(""));
    }

    #[test]
    fn opencode_takes_text_only_in_its_own_line() {
        let end = "  ╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀";
        let name = "  ┃  Build · Lab 1 Lab";
        let line = |text: &[&str], name: &str, cursor| {
            let mut rows = vec!["", "     Build · Lab 1 · 204ms", "", "  ┃"];
            rows.extend(text);
            rows.extend(["  ┃", name, end, "  /work    ctrl+p commands"]);
            screen(&rows, cursor, true)
        };
        let of = |screen: &Screen| draft("opencode", screen);
        let hint = line(&["  ┃  Ask anything… \"Why?\""], name, (5, 4));
        assert_eq!(of(&hint).as_deref(), Some(""));
        // A panel stands to the right of the line in a wide terminal.
        let typed = &[
            "  ┃  check the                     Context",
            "  ┃  exporter",
        ];
        assert_eq!(
            of(&line(typed, name, (13, 5))).as_deref(),
            Some("check the\nexporter")
        );
        let gap = line(&["  ┃  one", "  ┃", "  ┃  two"], name, (8, 6));
        assert_eq!(of(&gap).as_deref(), Some("one\n\ntwo"));
        let menu = screen(
            &[
                "  ┃ /models   Switch model    ┃",
                "  ┃ /effort   Switch variant  ┃",
                "  ┃",
                "  ┃  /mod",
                "  ┃",
                name,
                end,
            ],
            (9, 3),
            true,
        );
        assert_eq!(of(&menu).as_deref(), Some("/mod"));

        // The palette has the cursor.
        assert_eq!(of(&line(&["  ┃  text"], name, (20, 1))), None);
        let permission = screen(
            &[
                "  ┃",
                "  ┃  △ Permission required",
                "  ┃",
                "  ┃   Allow once   Reject",
                "  ┃",
            ],
            (6, 3),
            false,
        );
        assert_eq!(of(&permission), None);
        // It has ended, and the shell shows its cursor.
        let shell = screen(&["~/shop $ opencode", "~/shop $ "], (9, 1), true);
        assert_eq!(of(&shell), None);
        assert_eq!(draft("another", &shell), None);
    }

    #[test]
    fn claude_can_leave_the_rules_blank_around_its_line() {
        let line = "❯\u{a0}continue";
        let mode = "  ⏵⏵ auto mode on (shift+tab to cycle)";
        let rows = [
            "  Done",
            "",
            line,
            "",
            "  [Opus 5] | task",
            "  1",
            "  (shift+tab to cycle)",
        ];
        let idle = screen(&rows, (2, 2), false);
        assert!(find("claude", &idle).unwrap().is_open());
        assert_eq!(
            draft("claude", &screen(&rows, (10, 2), false)).as_deref(),
            Some("continue")
        );
        assert_eq!(
            draft("claude", &screen(&["", "❯", "", mode], (2, 1), false)).as_deref(),
            Some("")
        );
        for invalid in [
            screen(&rows, (2, 2), true),
            screen(&rows, (1, 2), false),
            screen(&rows, (2, 4), false),
            screen(&["", line, ""], (2, 1), false),
            screen(&["", "❯ 1. Yes", "", mode], (2, 1), false),
            screen(&["", line, "", mode, "  ◯ main"], (2, 1), false),
            screen(&["", "❯\u{a0}Message @worker…", "", mode], (2, 1), false),
            screen(&["", line, "  2. No", mode], (2, 1), false),
            screen(&["", line, "", "  press enter to confirm"], (2, 1), false),
        ] {
            assert!(find("claude", &invalid).is_none());
        }
    }

    #[test]
    fn dialogs_pickers_and_shells_take_no_message() {
        let picker = screen(
            &[
                "▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔",
                "  Select model",
                "",
                "  ❯ 1. Default (recommended)",
                "    2. Opus",
                "  enter to save · esc to cancel",
            ],
            (2, 3),
            false,
        );
        assert_eq!(draft("claude", &picker), None);
        assert_eq!(dialog("claude", &picker), Some(6));
        let permission = screen(
            &[
                LINE,
                " Bash command",
                " touch made-by-agent.txt",
                " Do you want to proceed?",
                " ❯ 1. Yes",
                "   2. No",
                " tab to amend · esc to cancel",
            ],
            (1, 4),
            false,
        );
        assert_eq!(draft("claude", &permission), None);
        assert_eq!(dialog("claude", &permission), Some(7));
        assert_eq!(dialog("codex", &permission), None);
        let shell = screen(&[LINE, "❯\u{a0}old", LINE, "", "~/app ❯ "], (8, 4), true);
        assert_eq!(draft("claude", &shell), None);
        let prompt = screen(&["", "❯ "], (2, 1), true);
        assert_eq!(draft("claude", &prompt), None);
        assert_eq!(draft("claude", &screen(&[], (0, 0), false)), None);
        let codex = screen(
            &[
                "› 1. GPT (current)",
                "  2. Other",
                "",
                "  enter select · esc back",
            ],
            (25, 3),
            false,
        );
        assert_eq!(draft("codex", &codex), None);
    }

    #[test]
    fn a_codex_answer_is_not_the_main_editor() {
        let rows = [
            "  Choose a colour?",
            "    1. Red",
            "  › 2. A shade of",
            "       blue",
            "",
            "  enter submit",
            "  ^] skip   option 2/2",
            "  shift+→ main prompt",
            "  shift+← next question",
            "",
        ];
        assert_eq!(draft("codex", &screen(&rows, (11, 3), true)), None);
        // With little height the hints follow the answer without a gap.
        let compact = [
            "  › 2. A shade of",
            "       blue",
            "  enter submit   ^] skip   option 2/2   shift+→ main prompt",
        ];
        assert_eq!(draft("codex", &screen(&compact, (8, 0), true)), None);

        // A numbered draft and a quoted footer are still ordinary input.
        let rows = ["› 2. Other", "", "  enter submit   ^] skip", "", "  ready"];
        assert!(find("codex", &screen(&rows, (10, 0), true)).is_some());
    }

    #[test]
    fn a_queued_question_needs_the_codex_offer_next_to_the_prompt() {
        let rows = [
            "• Queued follow-up inputs",
            "  ? 1 question",
            "    shift+← to answer",
            "",
            "",
            "› Ask Codex to do anything",
            "",
            "  ready",
        ];
        let count = |rows: &[&str]| super::queued_questions(&screen(rows, (2, 5), true));
        assert_eq!(count(&rows), Some(1));
        assert_eq!(
            draft("codex", &screen(&rows, (2, 5), true)).as_deref(),
            Some("")
        );
        let mut more = rows;
        more[1] = "  ? 3 questions";
        assert_eq!(count(&more), Some(3));
        more[4] = "  ⠄      ⠂";
        assert_eq!(count(&more), Some(3));
        for (i, label) in [
            (0, "an example"),
            (1, "? 0 questions"),
            (1, "? 1 command"),
            (2, "enter to accept"),
            (3, "more output"),
            (5, "! command"),
        ] {
            let mut other = rows;
            other[i] = label;
            assert_eq!(count(&other), None);
        }
    }

    #[test]
    fn codex_and_antigravity_lines_are_found_beside_and_below_other_text() {
        let footer = "  GPT default · /work";
        let empty = screen(
            &["", "› Ask Codex to do anything", "", footer],
            (2, 1),
            true,
        );
        assert_eq!(draft("codex", &empty).as_deref(), Some(""));
        let sparkles = [
            "  ⠄      ⠂",
            "› Ask Codex to do anything   ⠈    ⠐",
            "     ⡀        ⠁",
            footer,
            "  ← for agents",
        ];
        assert_eq!(
            draft("codex", &screen(&sparkles, (2, 1), true)).as_deref(),
            Some("")
        );
        let tall = [
            "",
            "› line 10                    ↑",
            "  line 11",
            "  line 12",
        ];
        let tall = find("codex", &screen(&tall, (9, 3), true)).unwrap();
        assert_eq!(
            (tall.draft.as_str(), tall.cut),
            ("line 10\nline 11\nline 12", true)
        );
        let typed = screen(
            &["", "› draft one", "  two", "  three", "", footer],
            (7, 3),
            true,
        );
        assert_eq!(
            draft("codex", &typed).as_deref(),
            Some("draft one\ntwo\nthree")
        );
        let beside = screen(
            &[
                "  one      │",
                "  two      │ › a draft",
                "           │   more",
                "           │",
                "           │   GPT default",
            ],
            (18, 2),
            true,
        );
        assert_eq!(draft("codex", &beside).as_deref(), Some("a draft\nmore"));
        let list = screen(
            &["  one      │ › Ask Codex", "  ? help   │"],
            (10, 1),
            false,
        );
        assert_eq!(draft("codex", &list), None);
        let quoted = screen(&["• see › this", "", "$ "], (2, 2), true);
        assert_eq!(draft("codex", &quoted), None);
        let quote = [
            "› earlier",
            "",
            "› see",
            "  › this",
            "  ! and that",
            "",
            footer,
        ];
        assert_eq!(
            draft("codex", &screen(&quote, (12, 4), true)).as_deref(),
            Some("see\n› this\n! and that")
        );
        let gaps = screen(
            &["", "› one", "", "      two", "", "", "  three", "", footer],
            (7, 6),
            true,
        );
        assert_eq!(
            draft("codex", &gaps).as_deref(),
            Some("one\n\n    two\n\n\nthree")
        );
        // Codex has ended. Its last prompt is still above the shell.
        let ended = screen(&["› earlier", "", "• Done", "", "~/shop $ "], (9, 4), true);
        assert_eq!(draft("codex", &ended), None);
        let ended = screen(&["› earlier", "", "~/shop $ "], (9, 2), true);
        assert_eq!(draft("codex", &ended), None);

        let agy = screen(
            &[LINE, "> one", "  two", LINE, "? for shortcuts"],
            (5, 2),
            true,
        );
        assert_eq!(draft("agy", &agy).as_deref(), Some("one\ntwo"));
        let agy = screen(
            &["⡿ Generating...", LINE, ">", LINE, "esc to cancel"],
            (2, 2),
            true,
        );
        assert_eq!(draft("agy", &agy).as_deref(), Some(""));
    }

    #[test]
    fn a_line_for_shell_commands_takes_no_message() {
        let claude = |text: &str, col| screen(&[LINE, text, LINE], (col, 1), true);
        let codex =
            |text: &str, col| screen(&["", text, "", "  GPT", "  Shell mode"], (col, 1), true);
        let end = "  ╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀";
        let opencode =
            |text: &str, col| screen(&["  ┃", text, "  ┃", "  ┃  Shell", end], (col, 1), true);
        for (cli, empty, typed) in [
            ("claude", claude("!", 2), claude("! ls -la", 8)),
            ("agy", claude("!", 2), claude("! ls -la", 8)),
            ("codex", codex("!", 2), codex("! ls -la", 8)),
            (
                "opencode",
                opencode("  ┃  Run a command… \"pwd\"", 5),
                opencode("  ┃  ls -la", 11),
            ),
        ] {
            let empty = find(cli, &empty).unwrap();
            assert!(!empty.is_empty(), "{cli}");
            assert!(holds(&empty, &text("!")) && !holds(&empty, &text("👍")));
            let typed = find(cli, &typed).unwrap();
            assert_eq!(typed.draft, "ls -la");
            assert!(holds(&typed, &text("!ls -la")));
            assert!(!holds(&typed, &text("ls -la")), "{cli}");
        }
    }

    fn text(text: &str) -> Typed {
        Typed {
            text: text.into(),
            ..Typed::default()
        }
    }

    #[test]
    fn an_echo_is_recognized_wrapped_folded_and_scrolled() {
        let open = |behind| Prompt::start(false, [behind]);
        assert!(open("go").could_echo(&text("go")));
        assert!(!open("Ask anything").could_echo(&text("go")));
        assert!(open("[Pasted text #1 +4 lines]").could_echo(&Typed {
            pasted: true,
            ..text("another paste")
        }));
        let line = |draft: &str| Prompt::new(false, draft.into());
        let whole = |draft: &str, typed: &str| holds(&line(draft), &text(typed));
        let end = |draft: &str, typed: &str| holds(&line(draft).cut(true), &text(typed));
        let long = "Please check the exporter. It should stream, not buffer; äöü 🎉";
        assert!(whole(
            "Please check the exporter. It should stream, not buf\nfer; äöü 🎉",
            long
        ));
        assert!(end("should stream, not buf\nfer; äöü 🎉", long));
        assert!(!whole("should stream, not buf\nfer; äöü 🎉", long));
        assert!(!end("Please check the exp", long) && !end("", long));
        assert!(whole("🎉", "🎉") && !whole("", "🎉"));
        assert!(whole("❤ ok", "❤\u{fe0f} ok") && whole("é ä", "e\u{301} a\u{308}"));
        assert!(whole("👨 family 🇩🇪", "👨\u{200d}👩\u{200d}👧 family 🇩🇪"));
        assert!(!whole("pay £€", "pay £") && !whole("pay €", "pay £"));
        // A command waits for Enter with a hint behind it.
        let at = |cursor| {
            let line = find(
                "claude",
                &screen(&[LINE, "❯ /model  [name]", LINE], cursor, true),
            );
            holds(&line.unwrap(), &text("/model"))
        };
        assert!(at((8, 1)) && at((9, 1)));
        assert!(!at((16, 1)), "an old text with the same beginning");
        assert!(!whole("/models", "/model"));

        let mut typed = text(" What is this?");
        typed.images = 2;
        let holds = |draft: &str, typed: &Typed| holds(&line(draft), typed);
        assert!(!holds("[Image #1]  What is this?", &typed));
        assert!(holds("[Image #1] [Image #2]  What is this?", &typed));
        typed.text.clear();
        assert!(holds("[Image #3] [Image #4]", &typed) && !holds("", &typed));
        assert!(whole("see [Image #1]", "see [Image #1]") && !whole("see", "see [Image #1]"));

        let mut typed = text(long);
        for marker in ["[Pasted Content 1892 chars]", "[Pasted text #1 +12 lines]"] {
            typed.pasted = false;
            assert!(!holds(marker, &typed), "nobody pasted anything");
            typed.pasted = true;
            assert!(holds(marker, &typed));
            assert!(!holds(&format!("{marker} and a draft"), &typed));
        }
    }

    #[test]
    fn another_text_in_the_line_is_not_the_message() {
        let holds = |draft: &str, typed: &str| {
            let line = Prompt::new(false, draft.into()).cut(draft.len() > 8);
            holds(&line, &text(typed))
        };
        // Claude has put back what was there before the message.
        assert!(!holds("do not go yet", "go"));
        assert!(!holds("unsent text", "👍"));
        assert!(!holds("wait, ok?", "ok?"));
        // The cursor stood in front of a text.
        assert!(!holds("check itunsent", "check it"));
        assert!(!holds("go?", "go") && !holds("go👍", "go"));
    }

    #[test]
    fn a_shell_with_the_same_sign_is_not_a_line() {
        let line = |rows: &[&str], cursor| draft("codex", &screen(rows, cursor, true));
        assert_eq!(line(&["work › main │ › "], (16, 0)), None);
        assert_eq!(
            line(&["old │", "work │ › ", "", "~/work"], (9, 1)),
            None,
            "one row is not a list"
        );
        assert_eq!(line(&["• Done", "", "› "], (2, 2)), None);
    }

    #[test]
    fn only_a_text_in_full_sight_can_be_taken_back() {
        let line = |draft: &str| Prompt::new(false, draft.into());
        let text = Typed {
            text: "a message with a few words".into(),
            ..Typed::default()
        };
        assert!(line("a message with a few words").shows(&text));
        // More text can stand above, and a folded paste can be any text.
        assert!(!line("a message with a few words").cut(true).shows(&text));
        let pasted = Typed {
            pasted: true,
            ..Typed::default()
        };
        assert!(!line("[Pasted text #1 +20 lines]").shows(&pasted));
        assert!(line("one\ntw").rest_of(&line("one\ntwo")));
        assert!(line("").rest_of(&line("one")));
        assert!(!line("one x").rest_of(&line("one\ntwo")));
        assert!(!line("one\n[Image #1]").rest_of(&line("one\ntwo")));
        let of = |text: &str| Typed {
            text: text.into(),
            ..Typed::default()
        };
        assert!(line("fine 👍").shows(&of("fine 👍")));
        assert!(!line("👍\n👎").shows(&of("👎")) && !line("👎").shows(&of("👍\n👎")));
        assert!(line("[Image #7] 👍 look").shows(&of("[Image #1] 👍 look")));
    }
}

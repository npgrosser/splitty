//! Sends a message the way a person does: into the input line of the CLI in
//! this terminal, then Enter. The conversation on the screen receives it,
//! whatever history the chat displays.
//!
//! Nothing is typed without an input line. Each part waits until the line shows
//! the one before, and Enter follows only while the line holds this message and
//! nothing else. A question can open at any time, and a message must neither
//! answer it nor be typed twice.
use super::prompt::{self, holds, Prompt, Typed};
use super::{letters, media};
use crate::terminal::Terminal;
use crate::terminal_engine::Screen;
use gpui_kit::{App, AsyncApp, WeakEntity};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// Claude Code treats a large single write as a paste, and marks pasted text
/// as less trusted than typed text.
const CHUNK: usize = 128;
/// Codex folds a longer paste into a mark. Pictures then go in front, so that
/// one paste holds the whole text.
const MAX_PLACED: usize = 900;
/// Longer texts are documents. They go in as the paste they would be.
const MAX_TYPED: usize = 8000;
const POLL: Duration = Duration::from_millis(10);
/// Sooner than that a window knows that a host does not answer, and then the
/// time stands still.
const ECHO: Duration = Duration::from_secs(10);
/// A redraw can hide the line for a moment. A dialog does it for longer.
const LOST: Duration = Duration::from_millis(600);
const ACCEPT: Duration = Duration::from_millis(900);
/// The CLIs move their cursor within a few milliseconds.
const MOVE: Duration = Duration::from_millis(120);
/// A CLI that was busy takes up all that has waited for it at once.
const REST: Duration = Duration::from_millis(300);
/// More rows than any message has that was typed here.
const MAX_ROWS: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Write {
    Text(String),
    Paste(String),
    /// A path that the CLI turns into an attachment.
    Image(String),
}

/// What an attempt to send a message can have left in the terminal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Left {
    #[default]
    Nothing,
    /// The line has changed, or still will.
    Keys,
    /// Enter was pressed. It has arrived, or it still will.
    Enter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// Nothing was typed. It is not allowed, or not yet.
    Early,
    /// Nothing was typed.
    NotReady,
    /// Nothing was typed. The line holds text that nobody has sent.
    Draft,
    /// The text may be in the line.
    Unsent,
    /// Enter went out, but the line did not confirm delivery.
    Unconfirmed,
    /// The terminal is gone, or its connection.
    Lost(Left),
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::Early | Self::NotReady | Self::Lost(Left::Nothing) => {
                "Not sent. The terminal shows something else right now."
            }
            Self::Draft => "Not sent. The terminal has text that was not sent yet.",
            Self::Unsent | Self::Lost(Left::Keys) => {
                "Not sent. Check the input line in the terminal."
            }
            Self::Unconfirmed => "Delivery uncertain. Check the history before sending again.",
            Self::Lost(Left::Enter) => {
                "The connection to the terminal was lost. Check the history before sending again."
            }
        }
    }
}

/// The part of a text that reaches the CLI.
pub(super) fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// Text that ends in the name of a file or skill.
fn ends_in_name(text: &str) -> bool {
    let last = text.split_whitespace().next_back();
    last.is_some_and(|word| word.starts_with(['@', '$']))
}

/// Keep the first `kept` marks of each picture and turn the others into words.
/// The CLI numbers pictures through the whole conversation, so a mark typed as
/// text could name an earlier one.
fn named(text: &str, count: usize, kept: usize) -> String {
    let mut seen = vec![0; count];
    let mut result = String::new();
    for piece in media::pieces(text, count) {
        match piece {
            media::Piece::Text(text) => result.push_str(text),
            media::Piece::Image(i) => {
                seen[i] += 1;
                if seen[i] <= kept {
                    result.push_str(&media::mark(i + 1));
                } else {
                    result.push_str(&format!("(image {})", i + 1));
                }
            }
        }
    }
    result
}

/// What a CLI records of these, as `letters` leaves it.
pub(super) fn recorded(writes: &[Write]) -> String {
    let text = |write: &Write| match write {
        Write::Text(text) | Write::Paste(text) => letters(text),
        Write::Image(_) => String::new(),
    };
    writes.iter().map(text).collect()
}

pub(super) fn plan(cli: &str, text: &str, images: &[String]) -> Vec<Write> {
    let mut text = clean(text);
    // A space closes the menu for files and skills. It also keeps `\` before
    // Enter from starting a new line, and `?` from opening the help. The CLIs
    // trim it.
    if ends_in_name(&text) || text.ends_with('\\') || text == "?" {
        text.push(' ');
    }
    let mut writes = Vec::new();
    if let Some(command) = text.strip_prefix('!').filter(|_| images.is_empty()) {
        // The key for a shell command. In a paste it would be a sign.
        writes.push(Write::Text("!".into()));
        text = command.to_owned();
    }
    let length = text.chars().count();
    let attach = matches!(cli, "claude" | "codex");
    if attach && !images.is_empty() && length <= MAX_PLACED {
        // A picture goes where its mark stands, one without a mark in front.
        let front = media::unplaced(&text, images);
        writes.extend(front.into_iter().map(Write::Image));
        let text = named(&text, images.len(), 1);
        for piece in media::pieces(&text, images.len()) {
            match piece {
                media::Piece::Image(i) => writes.push(Write::Image(images[i].clone())),
                // The CLI puts a blank behind each picture by itself.
                media::Piece::Text(text) if text.trim().is_empty() => {}
                media::Piece::Text(text) => {
                    let blank = !writes.is_empty() && !text.starts_with(char::is_whitespace);
                    let text = format!("{}{text}", if blank { " " } else { "" });
                    writes.push(if cli == "claude" {
                        Write::Text(text.replace('\t', "    "))
                    } else {
                        Write::Paste(text)
                    });
                }
            }
        }
        return writes;
    }
    if attach && !images.is_empty() {
        writes.extend(images.iter().cloned().map(Write::Image));
        text = format!(" {}", named(&text, images.len(), 0));
    } else if !images.is_empty() {
        let rest = media::unplaced(&text, images);
        let placed = media::pieces(&text, images.len());
        let placed = placed.iter().map(|piece| match piece {
            media::Piece::Text(text) => *text,
            media::Piece::Image(i) => &images[*i],
        });
        text = media::with_paths(&placed.collect::<String>(), &rest);
    }
    if text.is_empty() {
        return writes;
    }
    // Other CLIs read some typed characters as keys. Antigravity takes `ß` for
    // Option+S on a Mac.
    let typed = cli == "claude" && !pastes(&text);
    writes.push(if typed {
        // A tab would move the focus or complete a word.
        Write::Text(text.replace('\t', "    "))
    } else {
        Write::Paste(text)
    });
    writes
}

/// Too long to be typed.
pub(super) fn pastes(text: &str) -> bool {
    text.chars().count() > MAX_TYPED
}

fn chunks(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        // Blanks at the end are not visible and never go alone.
        let limit = rest.floor_char_boundary(CHUNK);
        let visible = rest[..limit].trim_end().len();
        let next = rest[visible..].find(|c: char| !c.is_whitespace());
        let end = match next.map(|at| visible + at) {
            None => rest.len(),
            Some(at) if visible == 0 => rest.ceil_char_boundary(at + 1),
            Some(_) => visible,
        };
        let (part, tail) = rest.split_at(end);
        rest = tail;
        Some(part)
    })
}

/// Could the old text behind the cursor pass for the first part we
/// would write? An image can appear as either its path or its marker.
fn ambiguous(line: &Prompt, writes: &[Write]) -> bool {
    if !line.is_open() {
        return false;
    }
    let mut first = Typed::default();
    match writes.first() {
        Some(Write::Text(text)) => first.text = chunks(text).next().unwrap_or_default().into(),
        Some(Write::Paste(text)) => {
            first.text.clone_from(text);
            first.pasted = true;
        }
        Some(Write::Image(path)) => {
            first.images = 1;
            if line.could_echo(&first) {
                return true;
            }
            first.images = 0;
            first.text.clone_from(path);
        }
        None => return false,
    }
    line.could_echo(&first)
}

/// Whether a key may go out. True says that a text begins with it.
type May<'a> = &'a dyn Fn(bool, &mut App) -> bool;

struct Line<'a> {
    terminal: &'a WeakEntity<Terminal>,
    cli: &'a str,
    /// Asked in the same update as every key, so that nothing can change in
    /// between. Once the text has begun it goes on.
    may: May<'a>,
    begun: Cell<bool>,
    left: Cell<Left>,
    /// The connection that all of it goes over.
    connection: Cell<Option<u64>>,
}

impl<'a> Line<'a> {
    fn new(terminal: &'a WeakEntity<Terminal>, cli: &'a str, may: May<'a>) -> Self {
        Self {
            terminal,
            cli,
            may,
            begun: Cell::new(false),
            left: Cell::default(),
            connection: Cell::new(None),
        }
    }

    /// Nobody can tell how much of a text has arrived when its connection ends.
    /// So it never goes on over the next one.
    fn check(&self, terminal: &Terminal) -> Result<(), Refusal> {
        let now = terminal.connection();
        let first = self.connection.get().or(now);
        self.connection.set(first);
        if now.is_some() && now == first {
            Ok(())
        } else {
            Err(self.lost())
        }
    }

    fn lost(&self) -> Refusal {
        Refusal::Lost(self.left.get())
    }

    /// The time that counts between two looks. A host that does not answer can
    /// still do so on the same connection.
    fn step(&self, cx: &mut AsyncApp) -> Duration {
        let silent = self.terminal.update(cx, |terminal, _| terminal.is_silent());
        match silent {
            Ok(true) => Duration::ZERO,
            _ => POLL,
        }
    }

    /// None for a screen without an input line. Nobody can tell while the
    /// terminal lacks output.
    fn read(&self, cx: &mut AsyncApp) -> Result<Option<Prompt>, Refusal> {
        let Some(screen) = self.screen(cx)? else {
            return Err(match self.left.get() {
                Left::Enter => Refusal::Unconfirmed,
                Left::Keys => Refusal::Unsent,
                Left::Nothing => Refusal::Early,
            });
        };
        Ok(prompt::find(self.cli, &screen))
    }

    async fn until(
        &self,
        limit: Duration,
        cx: &mut AsyncApp,
        done: impl Fn(Option<&Prompt>) -> bool,
    ) -> Result<Option<Option<Prompt>>, Refusal> {
        let mut waited = Duration::ZERO;
        let mut lost = Duration::ZERO;
        let mut blind = Duration::ZERO;
        let mut previous = None;
        loop {
            let step = self.step(cx);
            let Some(screen) = self.screen(cx)? else {
                // Mostly the output is there sooner.
                if blind >= ECHO {
                    return Ok(None);
                }
                cx.background_executor().timer(POLL).await;
                blind += step;
                continue;
            };
            // Still check the connection and completeness on every poll.
            // The same screen cannot change the answer to this test.
            let missing = match &previous {
                Some((old, missing)) if Rc::ptr_eq(old, &screen) => *missing,
                _ => {
                    let line = prompt::find(self.cli, &screen);
                    if done(line.as_ref()) {
                        return Ok(Some(line));
                    }
                    previous = Some((screen, line.is_none()));
                    line.is_none()
                }
            };
            lost = if missing { lost + step } else { Duration::ZERO };
            if waited >= limit || lost >= LOST {
                return Ok(None);
            }
            cx.background_executor().timer(POLL).await;
            waited += step;
        }
    }

    /// The line is like this for a while without a break. A redraw can hide it
    /// for a moment.
    async fn stays(
        &self,
        cx: &mut AsyncApp,
        wanted: impl Fn(&Prompt) -> bool,
    ) -> Result<bool, Refusal> {
        for _ in 0..3 {
            self.until(LOST, cx, |p| p.is_some()).await?;
            let other = |p: Option<&Prompt>| !p.is_some_and(&wanted);
            match self.until(REST, cx, other).await? {
                None => return Ok(self.read(cx)?.is_some_and(|p| wanted(&p))),
                Some(Some(_)) => return Ok(false),
                Some(None) => {}
            }
        }
        Ok(false)
    }

    /// The line shows all that was typed so far, and more than `before`. The
    /// end of a repetitive text looks the same without its last part.
    async fn echoed(
        &self,
        typed: &Typed,
        before: &Prompt,
        cx: &mut AsyncApp,
    ) -> Result<Prompt, Refusal> {
        let shown = |p: Option<&Prompt>| p.is_some_and(|p| holds(p, typed) && p != before);
        let line = self.until(ECHO, cx, shown).await?.flatten();
        line.ok_or(Refusal::Unsent)
    }

    fn screen(&self, cx: &mut AsyncApp) -> Result<Option<Rc<Screen>>, Refusal> {
        let screen = self.terminal.update(cx, |terminal, _| {
            self.check(terminal).map(|()| terminal.screen())
        });
        screen.map_err(|_| self.lost())?
    }

    /// Claude Code says so while it keeps a text that it will put back.
    fn stashed(&self, cx: &mut AsyncApp) -> Result<bool, Refusal> {
        let screen = self.screen(cx)?;
        let says = |row: &String| row.trim_end().ends_with("stashed");
        Ok(self.cli == "claude" && screen.is_some_and(|s| s.rows.iter().any(says)))
    }

    fn press(&self, key: &str, control: bool, cx: &mut AsyncApp) -> Result<(), Refusal> {
        self.put(false, |terminal| terminal.press(key, control), cx)
    }

    fn write(&self, text: &str, paste: bool, cx: &mut AsyncApp) -> Result<(), Refusal> {
        self.put(true, |terminal| terminal.type_text(text, paste), cx)?;
        self.left.set(Left::Keys);
        Ok(())
    }

    fn put(
        &self,
        text: bool,
        put: impl FnOnce(&mut Terminal) -> bool,
        cx: &mut AsyncApp,
    ) -> Result<(), Refusal> {
        cx.update(|cx| {
            let connected = self.terminal.update(cx, |terminal, _| self.check(terminal));
            connected.map_err(|_| self.lost())??;
            if !self.begun.get() && !(self.may)(text, cx) {
                return Err(Refusal::Early);
            }
            self.begun.set(self.begun.get() || text);
            match self.terminal.update(cx, |terminal, _| put(terminal)) {
                Ok(true) => Ok(()),
                _ => Err(self.lost()),
            }
        })
    }

    /// Whether the list of subagents has the keyboard. Nobody can tell while the
    /// terminal lacks output.
    fn is_in_list(&self, cx: &mut AsyncApp) -> Result<Option<bool>, Refusal> {
        let screen = self.screen(cx)?;
        Ok(screen.map(|s| prompt::beside_list(self.cli, &s).is_some()))
    }

    /// Lead the keyboard back from the list of subagents to the line. The key does
    /// that from every entry. In the line it would stop the agent, so the terminal
    /// remembers it for everybody who types: it goes out again only once this list
    /// was seen to be gone, or a host that answers has not taken it for long.
    async fn leave_list(&self, cx: &mut AsyncApp) -> Result<(), Refusal> {
        if self.is_in_list(cx)? != Some(true) {
            return Ok(());
        }
        let is_leaving = self.terminal.update(cx, |terminal, _| terminal.leaves_list);
        if !is_leaving.map_err(|_| self.lost())? {
            self.press("escape", false, cx)?;
            self.leaves_list(true, cx)?;
        }
        let mut waited = Duration::ZERO;
        loop {
            let is_in_list = self.is_in_list(cx)?;
            if is_in_list == Some(false) || (waited >= ECHO && is_in_list.is_some()) {
                return self.leaves_list(false, cx);
            }
            if waited >= ECHO {
                return Ok(());
            }
            let step = self.step(cx);
            cx.background_executor().timer(POLL).await;
            waited += step;
        }
    }

    fn leaves_list(&self, leaves: bool, cx: &mut AsyncApp) -> Result<(), Refusal> {
        let set = self
            .terminal
            .update(cx, |terminal, _| terminal.leaves_list = leaves);
        set.map_err(|_| self.lost())
    }

    /// What is in the line, if there is one. A hint and a draft look the same
    /// while the cursor is in front of them.
    async fn look(&self, limit: Duration, cx: &mut AsyncApp) -> Result<Option<Prompt>, Refusal> {
        self.leave_list(cx).await?;
        let prompt = self.read(cx)?;
        if !prompt.as_ref().is_some_and(Prompt::is_open) {
            return Ok(prompt);
        }
        // The key for the end of the line moves the cursor behind a draft and
        // leaves it in front of a hint.
        self.press("e", true, cx)?;
        let moved = |p: Option<&Prompt>| p.is_some_and(|p| !p.is_open());
        self.until(limit, cx, moved).await?;
        // The agent may be asking something by now.
        self.read(cx)
    }

    /// Put unsent text aside where the CLI can bring it back, and return it.
    async fn clear(&self, cx: &mut AsyncApp) -> Result<Prompt, Refusal> {
        let prompt = self.look(MOVE, cx).await?.ok_or(Refusal::NotReady)?;
        self.put_aside(prompt, cx).await
    }

    async fn put_aside(&self, prompt: Prompt, cx: &mut AsyncApp) -> Result<Prompt, Refusal> {
        if prompt.is_empty() {
            return Ok(prompt);
        }
        match self.cli {
            // Stashed, and restored after the next message. There is room for one.
            "claude" if !self.stashed(cx)? => self.press("s", true, cx)?,
            // Kept in the history. On an empty line this key would quit.
            "codex" => self.press("c", true, cx)?,
            _ => return Err(Refusal::Draft),
        }
        self.left.set(Left::Keys);
        let empty = |p: Option<&Prompt>| p.is_some_and(Prompt::is_empty);
        if self.until(ACCEPT, cx, empty).await?.is_some() {
            Ok(prompt)
        } else {
            Err(Refusal::Draft)
        }
    }

    /// The line has this message once and goes on to do so, and nobody else has
    /// sent it in the meantime.
    async fn settles(&self, typed: &Typed, cx: &mut AsyncApp) -> Result<(), Refusal> {
        let alone = self.stays(cx, |p| p.has_once(typed)).await?;
        let may = cx.update(|cx| (self.may)(true, cx));
        (alone && may).then_some(()).ok_or(Refusal::Unsent)
    }

    /// The CLI gives its line back once it has taken a message. An Enter of a
    /// lost connection can also still arrive, and nobody knows what another one
    /// would meet after it. So nothing is pressed here.
    async fn gave_way(&self, cx: &mut AsyncApp) -> Result<(), Refusal> {
        let free = self.stays(cx, Prompt::is_free).await?;
        free.then_some(()).ok_or(Refusal::Unsent)
    }

    async fn enter(&self, typed: &Typed, aside: &Prompt, cx: &mut AsyncApp) -> Result<(), Refusal> {
        let ours = |p: Option<&Prompt>| p.is_some_and(|p| holds(p, typed));
        if !ours(self.read(cx)?.as_ref()) {
            return Err(Refusal::Unsent);
        }
        let stashed = self.stashed(cx)?;
        self.press("enter", false, cx)?;
        self.left.set(Left::Enter);
        if self.taken(typed, ACCEPT, cx).await? {
            return Ok(());
        }
        // The CLI may have put back the same words. They were not sent before
        // and must not follow this message.
        if holds(aside, typed) || (stashed && !self.stashed(cx)?) {
            return Ok(());
        }
        // Even a command still in the line can be a stale echo. A second
        // Enter could select an item in the picker that is opening.
        if self.taken(typed, ECHO, cx).await? {
            return Ok(());
        }
        Err(Refusal::Unconfirmed)
    }

    /// Whether messages still wait after the CLI has taken up some. The screen can
    /// look the same as before then, so the history tells: its `newest` message is
    /// no longer the one from `before`.
    async fn leaves_some(
        &self,
        before: Option<String>,
        newest: impl Fn(&App) -> Option<String>,
        cx: &mut AsyncApp,
    ) -> Result<bool, Refusal> {
        let mut waited = Duration::ZERO;
        let (mut gone, mut stays) = (Duration::ZERO, Duration::ZERO);
        let mut offered = true;
        while waited < ECHO {
            cx.background_executor().timer(POLL).await;
            waited += POLL;
            // Without an input line the screen says nothing: it can be a redraw,
            // or a question of the agent, which stays.
            let screen = self.screen(cx)?;
            let screen = screen.filter(|screen| prompt::find(self.cli, screen).is_some());
            offered = screen.as_ref().is_some_and(|s| prompt::offer(s).is_some());
            gone = match screen {
                Some(_) if !offered => gone + POLL,
                _ => Duration::ZERO,
            };
            if gone >= MOVE {
                return Ok(false);
            }
            // The history can be faster than the screen.
            stays = match offered && cx.update(|cx| newest(cx)) != before {
                true => stays + POLL,
                false => Duration::ZERO,
            };
            if stays >= REST {
                return Ok(true);
            }
        }
        if offered {
            Err(Refusal::Unsent)
        } else {
            Ok(false)
        }
    }

    /// The line shows something else, or gave way to a dialog. A redraw that
    /// hides it for a moment does not count.
    async fn taken(
        &self,
        typed: &Typed,
        limit: Duration,
        cx: &mut AsyncApp,
    ) -> Result<bool, Refusal> {
        let other = |p: Option<&Prompt>| p.is_some_and(|p| !holds(p, typed));
        Ok(self.until(limit, cx, other).await?.is_some() || self.read(cx)?.is_none())
    }
}

/// Types a message and presses Enter. `left` is what an earlier attempt can have
/// left in the terminal when its connection ended.
pub(super) async fn deliver(
    terminal: &WeakEntity<Terminal>,
    cli: &str,
    writes: &[Write],
    left: Left,
    may: May<'_>,
    cx: &mut AsyncApp,
) -> Result<(), Refusal> {
    let line = Line::new(terminal, cli, may);
    // After a loss a redraw can hide the line for a moment, and there is time to
    // wait for the cursor.
    let (again, limit, hidden) = match left {
        Left::Nothing => (false, MOVE, Refusal::NotReady),
        Left::Keys => (true, ACCEPT, Refusal::Early),
        Left::Enter => return line.gave_way(cx).await,
    };
    let mut found = line.look(limit, cx).await?.ok_or(hidden)?;
    if ambiguous(&found, writes) {
        // Wait for the cursor that look() already asked to move. Waiting
        // after the write cannot tell the two echoes apart on a slow link.
        let moved = |p: Option<&Prompt>| p.is_some_and(|p| !p.is_open());
        found = line
            .until(ACCEPT, cx, moved)
            .await?
            .flatten()
            .ok_or(Refusal::Draft)?;
    }
    if again && !found.is_empty() {
        // It can be a part of the message, and as well anything else.
        return Err(Refusal::Unsent);
    }
    let aside = line.put_aside(found.clone(), cx).await?;
    let mut typed = Typed::default();
    let mut shown = Prompt::default();
    for write in writes {
        match write {
            Write::Text(text) => {
                for part in chunks(text) {
                    line.write(part, false, cx)?;
                    typed.text.push_str(part);
                    shown = line.echoed(&typed, &shown, cx).await?;
                }
            }
            Write::Paste(text) => {
                line.write(text, true, cx)?;
                typed.text.push_str(text);
                typed.pasted = true;
                shown = line.echoed(&typed, &shown, cx).await?;
            }
            Write::Image(path) => {
                line.write(path, true, cx)?;
                // `[Image #1]` replaces the path once the file was read.
                typed.images += 1;
                let attached = |p: Option<&Prompt>| p.is_some_and(|p| holds(p, &typed));
                if line.until(ACCEPT, cx, attached).await?.is_none() {
                    // The path stays in the text. The agent can still use it.
                    typed.images -= 1;
                    typed.text.push_str(path);
                }
                shown = line.echoed(&typed, &shown, cx).await?;
            }
        }
    }
    // The first attempt can still arrive as well, and a draft can stand behind a
    // cursor that moves late.
    if again || found.hides(&typed) {
        line.settles(&typed, cx).await?;
    }
    line.enter(&typed, &aside, cx).await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Returned {
    /// The messages from this index on. The line is empty again.
    From(usize),
    /// The same, but the line shows something that nobody expected.
    Partly(usize),
    /// The CLI had taken them up.
    Nothing,
    /// The line holds something else, and it is still there.
    Other,
}

/// Claude Code returns all messages that wait to its input line. `waiting`
/// are the ones that can be there, oldest first. It takes them up in this
/// order, so the first ones can be missing.
pub(super) async fn take_back(
    terminal: WeakEntity<Terminal>,
    waiting: Vec<Typed>,
    cx: &mut AsyncApp,
) -> Result<Returned, Refusal> {
    let line = Line::new(&terminal, "claude", &|_, _| true);
    let queues = (0..waiting.len())
        .map(|from| Typed::joined(&waiting[from..]))
        .collect::<Vec<_>>();
    let found = |p: Option<&Prompt>| p.and_then(|p| queues.iter().position(|q| p.shows(q)));
    line.clear(cx).await?;
    // The messages can be in the line from here on.
    line.begun.set(true);
    line.left.set(Left::Enter);
    line.press("up", false, cx)?;
    let shown = line.until(ACCEPT, cx, |p| found(p).is_some()).await?;
    let shown = shown.flatten();
    let Some((from, mut shown)) = found(shown.as_ref()).zip(shown) else {
        let empty = line.read(cx)?.is_none_or(|p| p.is_empty());
        return Ok(if empty {
            Returned::Nothing
        } else {
            Returned::Other
        });
    };
    // This key removes one row at a time and leaves the agent alone. From the
    // first one on, only the composer has the whole messages.
    for _ in 0..MAX_ROWS {
        if shown.is_empty() {
            return Ok(Returned::From(from));
        }
        if line.press("u", true, cx).is_err() {
            break;
        }
        let less = |p: Option<&Prompt>| p.is_some_and(|p| *p != shown);
        if line.until(MOVE, cx, less).await.is_err() {
            break;
        }
        match line.read(cx) {
            Ok(Some(next)) if next.rest_of(&shown) => shown = next,
            // Somebody types there, or the agent asks something.
            _ => break,
        }
    }
    Ok(Returned::Partly(from))
}

/// Let Claude Code take up what waits. Whether it offered that. It takes a text in
/// its line along, so there must be none. The look at the screen and the key
/// belong together: nothing may change in between.
///
/// It takes up the messages only as far as the next report of a background
/// command among them, so the key goes out again for those behind it. `newest` is
/// the last message to the agent in the history, from wherever it came.
pub(super) async fn send_now(
    terminal: WeakEntity<Terminal>,
    newest: impl Fn(&App) -> Option<String>,
    cx: &mut AsyncApp,
) -> Result<bool, Refusal> {
    let line = Line::new(&terminal, "claude", &|_, _| true);
    loop {
        let screen = line.screen(cx)?.ok_or(Refusal::NotReady)?;
        if prompt::find(line.cli, &screen).is_none() {
            return Err(Refusal::NotReady);
        }
        match prompt::offer(&screen) {
            // Further ones have gone out by themselves.
            None => return Ok(line.left.get() == Left::Enter),
            Some(prompt::Offer::WithDraft) => return Err(Refusal::Draft),
            Some(prompt::Offer::Free) => {}
        }
        let before = cx.update(|cx| newest(cx));
        line.press("enter", true, cx)?;
        line.left.set(Left::Enter);
        if !line.leaves_some(before, &newest, cx).await? {
            return Ok(true);
        }
    }
}

/// Stop the agent. The key does that only in the line.
pub(super) async fn interrupt(
    terminal: WeakEntity<Terminal>,
    cli: &str,
    cx: &mut AsyncApp,
) -> Result<(), Refusal> {
    let line = Line::new(&terminal, cli, &|_, _| true);
    line.leave_list(cx).await?;
    if line.is_in_list(cx)? != Some(false) {
        return Err(Refusal::NotReady);
    }
    line.press("escape", false, cx)
}

/// A key that the CLI understands in an empty line only.
pub(super) async fn press_empty(
    terminal: WeakEntity<Terminal>,
    cli: &str,
    key: &str,
    cx: &mut AsyncApp,
) -> Result<(), Refusal> {
    let line = Line::new(&terminal, cli, &|_, _| true);
    line.clear(cx).await?;
    line.press(key, false, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cli_gets_the_input_it_takes_literally() {
        let text = |t: &str| Write::Text(t.into());
        let paste = |t: &str| Write::Paste(t.into());
        assert_eq!(plan("claude", "one\r\ntwo\n", &[]), [text("one\ntwo")]);
        assert_eq!(plan("claude", "a\tb", &[]), [text("a    b")]);
        assert_eq!(plan("agy", "Straße", &[]), [paste("Straße")]);
        assert_eq!(plan("codex", "a\tb", &[]), [paste("a\tb")]);
        assert_eq!(plan("opencode", "hi", &[]), [paste("hi")]);
        assert_eq!(
            plan("claude", "\u{1b}[201~x\u{7}", &[]),
            [text("[201~x")],
            "no control character reaches the terminal"
        );
        assert_eq!(
            plan("codex", "look at @notes.md", &[]),
            [paste("look at @notes.md ")]
        );
        assert_eq!(plan("codex", "use $report", &[]), [paste("use $report ")]);
        assert_eq!(plan("claude", "?", &[]), [text("? ")]);
        assert_eq!(plan("agy", "C:\\temp\\", &[]), [paste("C:\\temp\\ ")]);
        assert_eq!(plan("claude", "/model", &[]), [text("/model")]);
        assert_eq!(plan("claude", "!ls", &[]), [text("!"), text("ls")]);
        for cli in ["agy", "codex", "opencode"] {
            assert_eq!(plan(cli, "!ls", &[]), [text("!"), paste("ls")]);
            assert_eq!(plan(cli, " !ls", &[]), [paste(" !ls")]);
        }
        let long = "wort ".repeat(MAX_TYPED / 4);
        assert_eq!(plan("claude", &long, &[]), [paste(long.trim_end())]);
        assert!(plan("claude", " \n", &[]).is_empty());
    }

    #[test]
    fn images_become_attachments_where_the_cli_supports_them() {
        let path = "/tmp/shot one.png".to_owned();
        let images = std::slice::from_ref(&path);
        for cli in ["claude", "codex"] {
            let writes = plan(cli, "What is this?", images);
            assert_eq!(writes[0], Write::Image(path.clone()));
            assert!(matches!(&writes[1],
                Write::Text(t) | Write::Paste(t) if t == " What is this?"));
            assert_eq!(plan(cli, "", images), [Write::Image(path.clone())]);
        }
        // At their marks, in the order of the text.
        let two = ["/a.png".to_owned(), "/b.png".to_owned()];
        let (a, b) = (Write::Image(two[0].clone()), Write::Image(two[1].clone()));
        let text = |t: &str| Write::Text(t.into());
        let marked = "Is [Image #2] like [Image #1]?";
        assert_eq!(
            plan("claude", marked, &two),
            [text("Is "), b, text(" like "), a.clone(), text(" ?")]
        );
        assert_eq!(plan("claude", "[Image #1] [Image #2]", &two).len(), 2);
        assert_eq!(
            plan("codex", "See [Image #1]", &two[..1]),
            [Write::Paste("See ".into()), a]
        );
        assert_eq!(
            plan("agy", marked, &two),
            [Write::Paste("Is /b.png like /a.png?".into())]
        );
        let long = format!("[Image #1] {}", "x".repeat(MAX_PLACED));
        assert!(matches!(
            &plan("codex", &long, &two[..1])[..],
            [Write::Image(_), Write::Paste(text)] if text.starts_with(" (image 1) xxx")
        ));
        assert_eq!(
            plan("claude", "[Image #1] is [Image #1]", &two[..1]),
            [Write::Image(two[0].clone()), text(" is (image 1)")]
        );
        assert_eq!(
            plan("agy", "[Image #1] is [Image #1]", &two[..1]),
            [Write::Paste("/a.png is /a.png".into())]
        );
        let [Write::Paste(text)] = &plan("agy", "What is this?", images)[..] else {
            panic!("a path in the text")
        };
        assert!(text.starts_with("What is this?") && text.ends_with("/tmp/shot one.png"));
    }

    #[test]
    fn chunks_keep_characters_whole() {
        let text = "äöü🎉".repeat(90);
        let parts = chunks(&text).collect::<Vec<_>>();
        assert!(parts.iter().all(|p| p.len() <= CHUNK && !p.is_empty()));
        assert_eq!(parts.concat(), text);
        let gaps = format!(
            "{}a{}b{}c ",
            " ".repeat(300),
            " ".repeat(127),
            "x".repeat(127)
        );
        let parts = chunks(&gaps).collect::<Vec<_>>();
        assert_eq!(parts.concat(), gaps);
        assert!(parts.iter().all(|p| !p.trim().is_empty()), "{parts:?}");
        assert_eq!(chunks("").count(), 0);
    }
}

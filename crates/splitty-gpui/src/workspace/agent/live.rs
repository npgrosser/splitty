//! The terminal behind a chat. It stays the only place that takes input, so
//! the chat follows what it shows and brings it into view when the agent
//! needs more than a message.
use super::prompt::{self, Prompt, Setup};
use super::*;
use crate::terminal::{pasted, Entered, Output, Pasted};
use splitty_client_core::workspace::{BlockedKind, ProgramState, ProgramStatus};
use worker::{Facts, Report, Shown};

const SCAN: Duration = Duration::from_millis(60);
/// A redraw can hide the input line for a moment.
const LOST: Duration = Duration::from_millis(350);
/// The host mostly knows the conversation a moment later.
pub(super) const UNCLEAR: Duration = Duration::from_secs(2);
/// The host reads several histories for one comparison.
const COMPARE: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    /// No answer from the agent host yet.
    Looking,
    /// The CLI has just started and draws its screen.
    Starting,
    /// The CLI has not started, or it has ended.
    Nothing,
    /// The CLI's own list of sessions.
    List,
    /// A question, a picker or a start screen.
    Dialog,
    /// The input line is free.
    Chat,
}

/// A start screen may ask something that no rule here knows. So the terminal
/// shows when there is no input line this long after the first change.
const DRAWN: Duration = Duration::from_millis(600);
/// Then the terminal shows why nothing is drawn.
const SLOW: Duration = Duration::from_secs(4);

/// From the start of a CLI to its input line. The chat is there meanwhile and
/// the terminal, with half a screen, is not.
pub(super) struct Starting {
    cli: String,
    /// The terminal as the CLI found it.
    before: Option<Vec<String>>,
    drawn: Option<Task<()>>,
    _slow: Task<()>,
}

impl Starting {
    pub fn cli(&self) -> &str {
        &self.cli
    }

    pub fn new(cli: &str, cx: &mut Context<Panel>) -> Self {
        Self {
            cli: cli.to_owned(),
            before: None,
            drawn: None,
            _slow: Self::over(SLOW, cx),
        }
    }

    fn over(after: Duration, cx: &mut Context<Panel>) -> Task<()> {
        cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(after).await;
            let _ = panel.update(cx, |panel, cx| {
                // The line can be there since the last look.
                panel.scan(cx);
                if panel.starting.take().is_some() {
                    panel.follow_shown(cx);
                    if !panel.live.unread {
                        panel.lose(true, cx);
                    }
                    cx.notify();
                }
            });
        })
    }
}

/// Title and state that a terminal has told.
pub(super) type Reported = (Option<String>, Option<ProgramStatus>);

pub(super) struct Live {
    pub terminal: Entity<Terminal>,
    pub status: Option<ProgramStatus>,
    title: Option<String>,
    facts: tokio::sync::watch::Sender<Option<Facts>>,
    line: Option<Prompt>,
    /// What the start screen of this conversation has said, also once it is out
    /// of sight. A new one has no address at first.
    setup: Option<(Option<Address>, Setup)>,
    /// The line has been missing for longer than a redraw takes.
    lost: bool,
    /// The CLI offers to take up at once what waits.
    pub now: bool,
    /// Number of queued Codex questions and the terminal connection offering them.
    pub questions: Option<(u16, u64)>,
    /// Waiting for the dialog to replace the offer. Once the timer has run,
    /// the user can stop waiting, without sending anything to the CLI.
    pub opening: Option<Option<Task<()>>>,
    /// Kept open by the user.
    pub pinned: bool,
    /// The composer has kept the keyboard in this dialog.
    kept: bool,
    /// Nobody has looked at the screen since the chat has rested, or since the
    /// terminal has lacked output.
    unread: bool,
    /// A question or a list that was on display when the host was lost. It
    /// stays there until the screen can be read again.
    held: Option<Stage>,
    /// Rows of the dialog, where the CLI marks its beginning.
    dialog: Option<usize>,
    /// The user wants to see more or less of this dialog.
    pub tall: Option<bool>,
    /// The user is reading the chat while the input line is unrecognized.
    pub reading: bool,
    /// Whether the terminal inside the chat has the keyboard.
    pub focused: Rc<Cell<bool>>,
    compared: Option<Instant>,
    scan: Option<Task<()>>,
    missing: Option<Task<()>>,
    /// The host leaves something open about its target. None in it once nobody
    /// waits for the answer any more.
    pub unclear: Option<Option<Task<()>>>,
    _watch: [Subscription; 2],
}

impl Live {
    pub fn no_line(&self) -> bool {
        self.line.is_none()
    }

    /// Takes up what the screen says now of this conversation, and tells
    /// whether that is new.
    fn set_up(&mut self, address: Option<&Address>, now: Option<Setup>) -> bool {
        let before = self.setup.take();
        let same = before
            .as_ref()
            .filter(|(of, _)| of.is_none() || of.as_ref() == address);
        let setup = match (now, same) {
            (Some(mut now), Some((_, before))) => {
                // Claude takes the hint away. It belongs to its model.
                if now.effort.is_none() && before.hinted && now.model == before.model {
                    now.clone_from(before);
                }
                Some(now)
            }
            (now, same) => now.or_else(|| same.map(|(_, before)| before.clone())),
        };
        self.setup = setup.map(|setup| (address.cloned(), setup));
        self.setup.as_ref().map(|(_, now)| now) != before.as_ref().map(|(_, before)| before)
    }

    pub fn setup(&self) -> Option<&Setup> {
        self.setup.as_ref().map(|(_, setup)| setup)
    }

    /// The screen has changed while nobody looked. What was on it says nothing
    /// about a question any more.
    pub fn forget(&mut self) {
        self.questions = None;
        self.opening = None;
        self.held = None;
        (self.line, self.dialog, self.tall) = (None, None, None);
        (self.scan, self.missing) = (None, None);
        (self.lost, self.now, self.kept) = (false, false, false);
        self.reading = false;
        self.focused.set(false);
        self.unread = true;
    }

    /// The host is away, with this on display. Its last picture stays.
    pub fn hold(&mut self, stage: Stage) {
        if matches!(stage, Stage::List | Stage::Dialog) {
            self.held = Some(stage);
        } else {
            self.forget();
        }
    }

    /// Whoever takes this up follows the terminal from now on.
    pub fn report_to(&mut self, facts: tokio::sync::watch::Sender<Option<Facts>>) {
        let known = facts_of(self.title.as_deref(), self.status.as_ref());
        facts.send_replace(Some(known));
        self.facts = facts;
        self.compared = None;
    }

    pub fn new(
        terminal: Entity<Terminal>,
        facts: tokio::sync::watch::Sender<Option<Facts>>,
        focused: Rc<Cell<bool>>,
        (title, status): Reported,
        cx: &mut Context<Panel>,
    ) -> Self {
        let look = |panel: &mut Panel, cx: &mut Context<Panel>| {
            // A question that is over must not take another key.
            match panel.live.focused.get() {
                true => panel.scan(cx),
                false => panel.scan_soon(cx),
            }
        };
        let watch = [
            cx.observe(&terminal, move |panel, _, cx| look(panel, cx)),
            cx.subscribe(&terminal, move |panel, _, _: &Output, cx| look(panel, cx)),
        ];
        // The host learns at once that this desktop reports, and what a quiet
        // terminal does not say again.
        facts.send_replace(Some(facts_of(title.as_deref(), status.as_ref())));
        Self {
            terminal,
            status,
            title,
            facts,
            line: None,
            setup: None,
            lost: false,
            now: false,
            questions: None,
            opening: None,
            pinned: false,
            kept: false,
            unread: false,
            held: None,
            dialog: None,
            tall: None,
            reading: false,
            focused,
            compared: None,
            scan: None,
            missing: None,
            unclear: None,
            _watch: watch,
        }
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
impl Live {
    /// Title, state and text as its host knows them.
    pub fn known(&self) -> (Option<String>, Option<String>, Option<String>) {
        let facts = self.facts.borrow().clone().unwrap_or_default();
        let state = facts.status.map(|report| report.state);
        (facts.title, state, facts.screen)
    }
}

pub(super) fn lists_sessions(title: &str) -> bool {
    title == "claude agents" || title.ends_with(" · claude agents")
}

impl Panel {
    /// The CLI in this terminal, also before it has a conversation.
    pub(super) fn cli(&self) -> Option<&str> {
        let frame = Some(&self.frame).filter(|f| f.shown != Some(Shown::Nothing));
        frame
            .and_then(|f| {
                f.foreground
                    .as_deref()
                    .or_else(|| Some(f.selected()?.backend.as_str()))
            })
            // The host's first answer is on its way.
            .or_else(|| Some(self.starting.as_ref()?.cli()))
    }

    /// The chat of a CLI that has started this instant.
    pub(in crate::workspace) fn starts(
        &mut self,
        cli: &str,
        process: Option<worker::Identity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut starting = Starting::new(cli, cx);
        let screen = self.live.terminal.update(cx, |t, _| t.screen());
        starting.before = screen.map(|s| s.rows.clone());
        self.starting = Some(starting);
        self.answered = false;
        self.live.lost = false;
        self.live.missing = None;
        // Nothing of an earlier conversation belongs to this one, and what is
        // typed from now on does. So the composer need not wait for the host.
        self.awaited = self.restoring.take().map(|(seq, _)| seq).or(self.awaited);
        let frame = Frame {
            foreground: Some(cli.to_owned()),
            shown: Some(Shown::New),
            process,
            resume_sequence: self.frame.resume_sequence,
            manual_resume: self.frame.manual_resume,
            ..Frame::default()
        };
        self.receive(Arc::new(frame), window, cx);
        // It may end before the host has told anything.
        self.seen = true;
        self.refocus = true;
        self.scan_soon(cx);
        cx.notify();
    }

    pub(super) fn stage(&self) -> Stage {
        if self.cli().is_none() {
            return if self.frame.ready {
                Stage::Nothing
            } else {
                Stage::Looking
            };
        }
        let title = self.live.title.as_deref().unwrap_or_default();
        if let Some(held) = self.live.held {
            held
        } else if self.checks() && self.starting.is_none() {
            // Until then the keyboard belongs to the composer.
            Stage::Chat
        } else if self.frame.shown == Some(Shown::List) || lists_sessions(title) {
            Stage::List
        } else if self.starting.is_some() && !self.blocked() {
            Stage::Starting
        } else if self.blocked() || (self.live.lost && !self.sending) {
            Stage::Dialog
        } else {
            Stage::Chat
        }
    }

    /// The chat is back and does not know yet what its terminal shows.
    pub(super) fn checks(&self) -> bool {
        self.restoring.is_some() || self.live.unread || self.live.held.is_some()
    }

    /// The host runs this agent and does not know its conversation. A host
    /// without `shown` cannot tell a new conversation from an unknown one.
    pub(super) fn unknown(&self) -> bool {
        match self.frame.shown {
            Some(shown) => shown == Shown::Unclear,
            None => self.cli().is_some() && self.frame.target.is_none(),
        }
    }

    /// The conversation stays unknown. The user can pick its history.
    pub(super) fn unclear(&self) -> bool {
        self.unknown() && self.given_up()
    }

    /// The host may never say which conversation this is, and an older one
    /// not that a history is empty.
    fn undecided(&self) -> bool {
        let f = &self.frame;
        let silent = f.history_read.is_none() && f.problem.is_none();
        let nothing = f.entries.is_empty() && f.tools.is_empty() && f.context.is_none();
        self.unknown() || (silent && nothing && f.selected().is_some_and(|s| s.can_read))
    }

    pub(super) fn given_up(&self) -> bool {
        matches!(self.live.unclear, Some(None))
    }

    /// The history is there, as far as the host can tell.
    pub(super) fn loaded(&self) -> bool {
        self.frame.ready
            && self.frame.history_read != Some(false)
            && (!self.undecided() || self.given_up())
    }

    /// Whether the chat can take the place of its terminal and stay as it is:
    /// with its history, and knowing whether the agent asks something.
    pub(super) fn complete(&self) -> bool {
        self.restoring.is_none()
            && self.loaded()
            && match self.stage() {
                Stage::Chat => !self.live.no_line(),
                Stage::List | Stage::Dialog => true,
                Stage::Looking | Stage::Starting | Stage::Nothing => false,
            }
    }

    pub(super) fn follow_shown(&mut self, cx: &mut Context<Self>) {
        if !self.undecided() || self.starting.is_some() {
            self.live.unclear = None;
        } else if self.live.unclear.is_none() {
            self.live.unclear = Some(Some(cx.spawn(async move |panel, cx| {
                cx.background_executor().timer(UNCLEAR).await;
                let _ = panel.update(cx, |panel, cx| {
                    panel.live.unclear = Some(None);
                    cx.notify();
                });
            })));
        }
    }

    /// The conversation of the terminal, also while one of its subagents is on
    /// display. Only it can wait for the user there.
    fn conversation(&self) -> Option<&Session> {
        let sessions = &self.frame.sessions;
        if self.subagent().is_some() && self.picked().is_some() {
            // The user picked its conversation. That says nothing about the
            // terminal.
            return None;
        }
        let root = worker::root_of(sessions, self.frame.address()?);
        let root = sessions.iter().find(|s| s.address == root);
        root.filter(|s| !worker::is_subagent(s))
    }

    /// The terminal reports a change at once, the session list a moment later.
    pub(super) fn blocked(&self) -> bool {
        match &self.live.status {
            Some(status) => status.state() == ProgramState::Blocked,
            // The list from before a rest does not count.
            None => {
                (self.restoring.is_none() || self.live.held.is_some())
                    && self.conversation().is_some_and(waiting)
            }
        }
    }

    pub(super) fn active(&self) -> bool {
        match &self.live.status {
            Some(status) => status.state() == ProgramState::Working,
            // A terminal that reports nothing. A shell that the agent left
            // running can be a server that never ends.
            None => self
                .conversation()
                .is_some_and(|s| chat::working(s) && !chat::activity::rests(&self.frame, s)),
        }
    }

    /// The keyboard is for the terminal. A line that takes a message has no
    /// question, whatever was reported about one before.
    pub(super) fn asks(&self) -> bool {
        match self.stage() {
            Stage::List => true,
            Stage::Dialog => !self.reading_instead() && self.live.no_line(),
            _ => false,
        }
    }

    /// Whether the program gets what the user has just entered. A question
    /// does only while the screen shows it now. A terminal that the user has
    /// chosen always does, as without a chat.
    fn hears(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.asks() {
            return self.shows_terminal() && !self.refocus;
        }
        // A redraw can leave the question on display for a moment, but
        // it must not take input on the strength of the preceding frame.
        if !self.live.terminal.read(cx).up_to_date() && self.live.held.is_none() {
            self.live.forget();
            cx.notify();
            return false;
        }
        self.scan(cx);
        self.asks() && !self.checks()
    }

    /// The user has entered this into the terminal inside the chat. What is not
    /// for the program is for the composer. It sends nothing there.
    pub(super) fn entered(
        &mut self,
        entered: &Entered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.hears(cx) {
            let terminal = self.live.terminal.clone();
            terminal.update(cx, |t, cx| t.enter(entered.clone(), cx));
            return;
        }
        self.place_focus(window, cx);
        // Nor is it for a question that nobody has confirmed yet.
        if !self.draft.read(cx).focus_handle(cx).is_focused(window) {
            return;
        }
        let text = match entered {
            Entered::Key(_) => None,
            Entered::Text(text) => Some(text.clone()),
            Entered::Paste(item) => match pasted(item) {
                Pasted::Text(text) => Some(text),
                Pasted::Files(files) => {
                    self.stage_images(files, window, cx);
                    None
                }
                Pasted::Nothing => None,
            },
        };
        if let Some(text) = text {
            self.draft.update(cx, |d, cx| d.insert(text, window, cx));
        }
    }

    /// A missing input line can be an incomplete redraw. Let the user
    /// read and draft without turning it into permission to send.
    pub(super) fn unrecognized(&self) -> bool {
        self.stage() == Stage::Dialog
            && !self.blocked()
            && self.live.lost
            && self.live.dialog.is_none()
            && !self.checks()
    }

    pub(super) fn reading_instead(&self) -> bool {
        self.live.reading && self.unrecognized()
    }

    /// The terminal is part of the chat while it needs the user.
    pub(super) fn shows_terminal(&self) -> bool {
        (matches!(self.stage(), Stage::List | Stage::Dialog) && !self.reading_instead())
            || self.ends()
            || ((self.live.pinned || self.inspecting()) && self.stage() == Stage::Chat)
    }

    /// Height of the terminal inside the chat. None fills it. What the user
    /// opened may use the whole screen. A question stands at its end.
    pub(super) fn dialog_height(&self, cx: &App) -> Option<Length> {
        let stage = self.stage();
        let blank = self.frame.entries.is_empty() && self.pending.is_empty();
        if stage == Stage::List || (stage == Stage::Dialog && blank) {
            return None;
        }
        let part = Some(relative(0.46).into());
        if stage == Stage::Chat || self.live.tall == Some(false) {
            return part;
        }
        if self.live.tall == Some(true) {
            return None;
        }
        match self.live.dialog {
            Some(rows) => {
                let row = self.live.terminal.read(cx).row_height();
                let height = row * (rows as f32 + 1.5);
                (height < self.room.get() * 0.7).then(|| height.into())
            }
            None if self.blocked() => part,
            None => None,
        }
    }

    pub(super) fn question(&self) -> (&'static str, Option<&str>) {
        let kind = self.live.status.as_ref().and_then(ProgramStatus::kind);
        let heading = match kind {
            Some(BlockedKind::Permission) => "Needs your approval",
            Some(BlockedKind::Question) => "Has a question",
            Some(BlockedKind::Auth) => "Needs you to sign in",
            None if self.blocked() => "Needs you",
            None => "Dialog open",
        };
        let text = self.live.status.as_ref().filter(|_| self.blocked());
        (heading, text.and_then(ProgramStatus::message))
    }

    /// Called by the workspace whenever the terminal's record may have changed.
    pub(super) fn observe_terminal(
        &mut self,
        title: Option<String>,
        status: Option<ProgramStatus>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.live.title == title && self.live.status == status {
            return;
        }
        let before = self.stage();
        self.live.title = title;
        self.live.status = status;
        self.report(cx);
        self.moved(before, window, cx);
        cx.notify();
    }

    /// Pass on what the terminal reports, with its text only on request.
    pub(super) fn report(&mut self, cx: &mut Context<Self>) {
        let mut facts = facts_of(self.live.title.as_deref(), self.live.status.as_ref());
        let old = self.live.facts.borrow().clone().unwrap_or_default();
        if self.frame.compare {
            let recent = self.live.compared.is_some_and(|at| at.elapsed() < COMPARE);
            if recent && old.title == facts.title && old.status == facts.status {
                return;
            }
            let screen = self.live.terminal.update(cx, |t, _| t.screen());
            // Without one the host still waits for it.
            self.live.compared = screen.is_some().then(Instant::now);
            facts.screen = screen.map(|s| s.rows.join("\n"));
        }
        if facts != old {
            self.live.facts.send_replace(Some(facts));
        }
    }

    pub(super) fn scan_soon(&mut self, cx: &mut Context<Self>) {
        if self.live.scan.is_some() || self.resume.is_some() {
            return;
        }
        self.live.scan = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(SCAN).await;
            let _ = panel.update(cx, |panel, cx| {
                panel.live.scan = None;
                panel.scan(cx);
            });
        }));
    }

    pub(super) fn scan(&mut self, cx: &mut Context<Self>) {
        let before = (self.stage(), self.asks());
        let questions = self.live.questions;
        let opening = self.live.opening.is_some();
        self.read_screen(cx);
        if self.live.questions != questions || opening != self.live.opening.is_some() {
            cx.notify();
        }
        if (self.stage(), self.asks()) != before {
            // Focus needs the window. The next render has it, and no key comes
            // before that.
            self.refocus = true;
            self.review();
            cx.notify();
        }
    }

    fn read_screen(&mut self, cx: &mut Context<Self>) {
        // Only the screen of now counts, and the CLI that is there. The host
        // and the terminal tell when they are as far.
        let terminal = self.live.terminal.read(cx);
        if !terminal.has_all_output() {
            if self.live.held.is_none() {
                self.live.forget();
            }
            return;
        }
        // Keep the last complete view through synchronized output, including
        // the user's choice to read the chat. The next frame is observed too.
        if !terminal.up_to_date() {
            return;
        }
        if self.live.unread && self.checking() {
            return;
        }
        let Some(cli) = self.cli().map(str::to_owned) else {
            self.live.setup = None;
            self.live.questions = None;
            self.live.opening = None;
            return;
        };
        let screen = self.live.terminal.update(cx, |t, _| t.screen());
        let line = screen.as_deref().and_then(|s| prompt::find(&cli, s));
        self.live.questions = screen
            .as_deref()
            .filter(|_| cli == "codex" && line.is_some())
            .and_then(prompt::queued_questions)
            .zip(self.live.terminal.read(cx).connection());
        // A new count, or a briefly absent prompt during a redraw, does
        // not show that the key reached Codex. Wait for the ordinary line
        // without an offer, or for the dialog to take over in lose().
        if cli != "codex" || (line.is_some() && self.live.questions.is_none()) {
            self.live.opening = None;
        }
        let claude = screen
            .as_deref()
            .filter(|_| cli == "claude" && line.is_some());
        if cli == "claude" {
            let setup = claude.and_then(prompt::setup_above_line);
            let address = self.frame.selected().map(|s| &s.address);
            if self.live.set_up(address, setup) {
                cx.notify();
            }
        } else {
            self.live.setup = None;
        }
        let now = claude.and_then(prompt::offer_above_line).is_some();
        // Sending leads back from the list of subagents to the line.
        let line = line.or_else(|| prompt::beside_list(&cli, screen.as_deref()?));
        if std::mem::replace(&mut self.live.now, now) != now {
            self.problem.take_if(|text| !now && text == STILL_WAITS);
            cx.notify();
        }
        let dialog = screen
            .as_deref()
            .filter(|_| line.is_none())
            .and_then(|s| prompt::dialog(&cli, s));
        if line.is_none() && self.live.dialog != dialog {
            self.live.reading = false;
            self.live.dialog = dialog;
            cx.notify();
        }
        if self.frame.compare {
            self.report(cx);
        }
        let found = line.is_some();
        if found && self.live.no_line() {
            cx.notify();
        }
        self.live.line = line;
        if let Some(starting) = &mut self.starting {
            if !found {
                let screen = screen.unwrap_or_default();
                let before = starting.before.get_or_insert_with(|| screen.rows.clone());
                // A CLI that was fast has hidden the cursor of the shell.
                let drawn = *before != screen.rows || !screen.cursor_visible;
                if drawn && starting.drawn.is_none() {
                    starting.drawn = Some(Starting::over(DRAWN, cx));
                }
                return;
            }
            self.starting = None;
            self.follow_shown(cx);
            self.refocus = true;
            cx.notify();
        }
        if found {
            self.live.missing = None;
            if self.checked(true) {
                cx.notify();
            }
            if self.live.lost {
                self.lose(false, cx);
            }
        } else if self.live.lost {
            if self.checked(false) {
                cx.notify();
            }
        } else if self.live.missing.is_none() {
            self.live.missing = Some(cx.spawn(async move |panel, cx| {
                cx.background_executor().timer(LOST).await;
                let _ = panel.update(cx, |panel, cx| {
                    // It can be back since the last look.
                    panel.scan(cx);
                    if panel.live.missing.take().is_some()
                        && panel.live.terminal.read(cx).up_to_date()
                    {
                        panel.lose(true, cx);
                    }
                });
            }));
        }
    }

    /// The chat has read its terminal, with an input line in it or without
    /// one. The answer is whether it has waited for that.
    fn checked(&mut self, line: bool) -> bool {
        if self.is_live() {
            self.gap = None;
        }
        // Without a line it is still up to the host what is on display.
        let over = line || self.is_live();
        let held = over && self.live.held.take().is_some();
        std::mem::take(&mut self.live.unread) || held
    }

    fn lose(&mut self, lost: bool, cx: &mut Context<Self>) {
        self.checked(!lost);
        if lost {
            self.live.opening = None;
        }
        self.live.lost = lost;
        self.live.reading = false;
        self.live.tall = None;
        self.refocus = true;
        self.review();
        cx.notify();
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn in_chat(&self) -> bool {
        self.stage() == Stage::Chat
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn lose_fixture(&mut self, cx: &mut Context<Self>) {
        self.lose(true, cx);
    }

    /// Hand the keyboard over when the terminal takes or returns the turn.
    pub(super) fn moved(&mut self, before: Stage, window: &mut Window, cx: &mut Context<Self>) {
        if before == self.stage() {
            return;
        }
        self.live.tall = None;
        self.live.kept &= self.stage() != Stage::Chat;
        self.review();
        if self.has_focus(window, cx) {
            self.refocus = true;
        }
    }

    pub(super) fn follow_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shows_terminal();
        let room = self.room.get();
        // Others park a hidden cursor anywhere on the screen.
        let marks = self.cli() == Some("claude");
        self.live.terminal.update(cx, |terminal, cx| {
            terminal.set_marks_choice(marks);
            terminal.set_inset(Some(room), cx);
        });
        let typing = shown && self.live.terminal.read(cx).has_focus(window);
        self.live.focused.set(typing);
        if self.viewer.is_some() {
            return;
        }
        if !std::mem::take(&mut self.refocus) || !self.has_focus(window, cx) {
            return;
        }
        // Once the composer has kept the keyboard it does so to the end of the
        // dialog, also after the last word was deleted. A message that waits is
        // about to come back to it.
        let draft = self.draft.read(cx);
        let words = self.live.kept || self.waiting() || !draft.value().is_empty();
        let drafting = words && draft.focus_handle(cx).is_focused(window);
        self.live.kept = shown && drafting;
        // Never move the keyboard away from words that are being written.
        let searching = self.searching && self.stage() == Stage::Chat;
        if !(shown && drafting) && !searching {
            self.place_focus(window, cx);
        }
    }

    /// This shortcut opens a dialog. Only its eventual screen can take an
    /// answer. Keep the composer and its ordinary text selection until then.
    pub(super) fn open_question(
        &mut self,
        offer: (u16, u64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scan(cx);
        if self.stage() != Stage::Chat
            || self.busy()
            || !self.is_live()
            || self.cli() != Some("codex")
            || self.live.questions != Some(offer)
            || self.is_silent(cx)
        {
            return;
        }
        let opened = self.live.terminal.update(cx, |t, _| {
            t.connection() == Some(offer.1) && t.up_to_date() && t.press_key("left", false, true)
        });
        if opened {
            self.focus_draft(window, cx);
            // A timeout cannot tell whether the key reached a slow host.
            self.live.opening = Some(Some(cx.spawn(async move |panel, cx| {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let _ = panel.update(cx, |panel, cx| {
                    panel.live.opening = Some(None);
                    panel.scan(cx);
                    cx.notify();
                });
            })));
            cx.notify();
        }
    }

    pub(super) fn interrupt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active() || self.sending || self.checks() || self.live.opening.is_some() {
            return;
        }
        let Some(cli) = self.cli().map(str::to_owned) else {
            return;
        };
        let Some(screen) = self.live.terminal.update(cx, |t, _| t.screen()) else {
            self.problem = Some("Not stopped. Check the terminal.".into());
            return cx.notify();
        };
        if prompt::beside_list(&cli, &screen).is_none() {
            self.live
                .terminal
                .update(cx, |terminal, _| terminal.press("escape", false));
            return;
        }
        // Nothing else may be typed until the line is back.
        self.sending = true;
        let terminal = self.live.terminal.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let result = super::typing::interrupt(terminal, &cli, cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if result.is_err() {
                    this.problem = Some("Not stopped. Check the terminal.".into());
                }
                this.line_is_free(window, cx);
            });
        })
        .detach();
    }
}

pub(super) fn facts_of(title: Option<&str>, status: Option<&ProgramStatus>) -> Facts {
    // The activity mark in front of a title changes several times a second.
    let title = title.map(|title| drawer::split_title_icon(title.trim()).1.trim().to_owned());
    Facts {
        title: title.filter(|title| !title.is_empty()),
        status: status.map(|status| Report {
            state: status.state().as_str().to_owned(),
            title: status.title().map(str::to_owned),
            updated_at: status.updated_at(),
        }),
        screen: None,
        files: true,
        writing: true,
        ..Facts::default()
    }
}

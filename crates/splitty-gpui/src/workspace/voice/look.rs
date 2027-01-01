//! What becomes of a command. The model is told what a terminal shows once
//! that has settled, and it is called again when something it waits for has
//! ended.
use super::acts::{Before, CameTo, Job, Report, GONE};
use super::scene::folder;
use super::*;
use crate::terminal::Progress;
use crate::voice::Voice;
use crate::workspace::agent::STARTING;
use splitty_client_core::assistant::{self, is_same, Target};
use splitty_client_core::workspace::PaneKey;
use splitty_voice::settings::Asks;
use std::collections::HashSet;
use std::time::Instant;

/// So often a terminal is looked at.
const AGAIN: Duration = Duration::from_millis(80);
/// A terminal has settled once it has shown the same for so long.
const STILL: Duration = Duration::from_millis(350);
/// Its server may tell so much later that a program runs.
const STARTS: Duration = Duration::from_millis(1200);
/// An agent may take so long until it takes messages, or asks something.
const JOINS: Duration = Duration::from_millis(6000);
/// Some draw their input line first and ask a moment later whether they may
/// work in this folder.
const ASKS: Duration = Duration::from_millis(1500);
/// Longer nobody waits for what a terminal shows.
const LONGEST: Duration = Duration::from_secs(7);
/// The terminal itself may take so long until it is there.
const OPENS: Duration = Duration::from_secs(12);
/// What is waited for may take so long until it begins.
const BEGINS: Duration = Duration::from_secs(4);
const WATCHES: Duration = Duration::from_millis(400);
/// A command that fails later than this is news to nobody any more.
const DOUBTS: Duration = Duration::from_secs(10 * 60);
/// So much of it is told.
const MAX_ROWS: usize = 14;
const MAX_SHOWN: usize = 1500;

/// An agent in one of these states takes messages.
const WELL: [&str; 3] = ["ready", "working", "new conversation"];

pub(super) const DRAFT: &str = "The user has begun to type something there. Use another terminal";
const OVERTAKEN: &str = "The user has said more since, so the command was not typed. If it still \
                         stands, `run` it";
const UNREAD: &str = "The user wants to see such a command before it runs by now, so it was not \
                      typed. If it still stands, `run` it, and they are asked";
const RUNS: &str = "A program runs there. Stop it first, or `split`";
const SILENT: &str = "Nothing has come from there since the last command was typed, so nobody \
                      knows whether it runs. `wait` for it, or `split`";

/// What a terminal is like at this moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Look {
    is_busy: bool,
    /// The user has typed something that waits for their Enter.
    has_draft: bool,
    /// The agent in it and its state, in the words of the overview.
    agent: Option<(String, String)>,
    rows: Vec<String>,
    /// The row with the cursor, and what stands there before it.
    row: usize,
    line: String,
    /// The user has cleared all of it, and the prompt with it.
    is_cleared: bool,
    /// How far the command is that was typed there last, as its shell tells.
    progress: Progress,
}

/// How a command has come to rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rest {
    /// An agent is there.
    Agent,
    /// The shell waits for the next command.
    Prompt,
    /// It goes on and shows something.
    Runs,
}

/// What a terminal has been given.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Given {
    /// It has just opened, with its shell alone.
    Shell,
    Command(String),
    Keys,
}

impl Look {
    /// Whether the shell waits at the cursor. A prompt ends with a sign or a
    /// blank. A program leaves the cursor at the begin of a row, and a user
    /// who has begun to type behind a letter.
    fn has_prompt(&self) -> bool {
        let end = self.line.chars().next_back();
        let is_shown = !self.line.trim().is_empty()
            && end.is_some_and(|c| c.is_whitespace() || !c.is_alphanumeric());
        !self.is_busy && (is_shown || self.is_cleared)
    }

    /// The status with which this command has ended, where its shell tells it.
    fn status(&self, given: &Given) -> Option<i32> {
        match (given, self.progress) {
            (Given::Command(_), Progress::Ended(status)) => Some(status),
            _ => None,
        }
    }

    /// Nothing has come from there since this command was typed. What stands
    /// there is the prompt from before, as on a slow line.
    fn is_silent(&self, given: &Given) -> bool {
        let is_command = matches!(given, Given::Command(_));
        is_command && self.progress == Progress::Typed && !self.is_busy
    }

    /// Whether a command can be typed now. Its terminal may still open, and
    /// the error says why nothing will come of it.
    pub(super) fn takes_command(&self) -> Result<bool, &'static str> {
        let is_letter = |c: char| c.is_alphanumeric();
        if self.is_busy {
            return Err(RUNS);
        }
        if self.progress == Progress::Typed {
            return Err(SILENT);
        }
        if self.has_draft || self.line.ends_with(is_letter) {
            return Err(DRAFT);
        }
        Ok(self.has_prompt())
    }

    /// What came after the command, without the prompt that follows it.
    /// `before` is the terminal in which it was typed.
    fn output(&self, given: &Given, before: Option<&Self>) -> Vec<&str> {
        let rows = &self.rows;
        let from = match given {
            Given::Command(command) => {
                // A long one goes over several rows, and its begin is enough.
                let begin: String = command.chars().take(24).collect();
                let typed = before.map(|before| format!("{}{begin}", before.line));
                let echo = typed.and_then(|typed| {
                    let mut rows = rows.iter().enumerate().rev();
                    rows.find(|(_, row)| row.starts_with(&typed))
                });
                // Nobody has seen the prompt of a new terminal, and some shells
                // draw it anew after Enter. An error can repeat the command.
                let first = || {
                    let mut rows = rows.iter().enumerate();
                    rows.find(|(_, row)| row.contains(&begin))
                };
                echo.or_else(first).map_or(0, |(at, _)| at + 1)
            }
            Given::Shell | Given::Keys => 0,
        };
        let to = match self.has_prompt() {
            true => self.row.min(rows.len()),
            false => rows.len(),
        };
        let rows = rows.get(from..to).unwrap_or_default().iter();
        let rows = rows.map(|row| row.trim_end());
        let rows: Vec<_> = rows.filter(|row| !row.is_empty()).collect();
        rows[rows.len().saturating_sub(MAX_ROWS)..].to_vec()
    }
}

/// Follows a terminal until it has settled.
struct Settling {
    since: Instant,
    seen: Look,
    changed: Instant,
    was_busy: bool,
}

impl Settling {
    fn new(now: Instant) -> Self {
        Self {
            since: now,
            seen: Look::default(),
            changed: now,
            was_busy: false,
        }
    }

    fn settled(&mut self, look: &Look, place: &Watched, now: Instant) -> Option<Rest> {
        if *look != self.seen {
            (self.seen, self.changed) = (look.clone(), now);
        }
        self.was_busy |= look.is_busy;
        let still = now.duration_since(self.changed);
        let age = now.duration_since(self.since);
        if let Some((_, state)) = &look.agent {
            // It is there, and its input line comes a moment later.
            let is_new = place.given != Given::Keys && WELL.contains(&state.as_str());
            let has_joined = !["open", STARTING].contains(&state.as_str())
                && still >= if is_new { ASKS } else { STILL };
            return (has_joined || age >= JOINS).then_some(Rest::Agent);
        }
        let has_ended = look.status(&place.given).is_some();
        let is_silent = look.is_silent(&place.given);
        let has_run = match &place.given {
            _ if is_silent => false,
            Given::Shell | Given::Keys => true,
            Given::Command(command) => {
                let has_changed = place.before.as_ref().is_none_or(|it| it.rows != look.rows);
                let mut rows = look.rows.iter();
                let is_echoed = has_changed && rows.any(|row| row.contains(command.as_str()));
                self.was_busy || has_ended || is_echoed || age >= STARTS
            }
        };
        if look.has_prompt() && has_run && still >= STILL {
            return Some(Rest::Prompt);
        }
        let runs = look.is_busy && still >= STILL * 2 && age >= STARTS;
        let is_back = has_ended || (look.has_prompt() && !is_silent);
        (runs || age >= LONGEST).then_some(match is_back {
            true => Rest::Prompt,
            false => Rest::Runs,
        })
    }
}

/// What has yet to happen before a terminal can show what becomes of a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Left {
    Nothing,
    /// The command is typed as soon as there is a prompt.
    Types,
    /// The terminal opens.
    Opens,
}

/// A terminal that shows what becomes of something.
pub(super) struct Watched {
    place: Place,
    given: Given,
    /// The command has yet to be typed.
    types: bool,
    /// It is not typed any more once the user has said something more often
    /// than this.
    unless: Option<usize>,
    /// The user has agreed to it, or nobody has to.
    is_theirs: bool,
    /// The terminal at the moment in which it was.
    before: Option<Look>,
    /// Where it was to open.
    folder: String,
}

enum Place {
    Pane(PaneKey),
    /// The pane of this Screen that is none of these.
    New(ScreenKey, HashSet<PaneKey>),
}

impl Given {
    fn command(command: &str) -> Self {
        match command.is_empty() {
            true => Self::Shell,
            false => Self::Command(command.to_owned()),
        }
    }
}

impl Watched {
    fn new(place: Place, given: Given) -> Self {
        Self {
            place,
            given,
            types: false,
            unless: None,
            is_theirs: true,
            before: None,
            folder: String::new(),
        }
    }

    /// Its pane, where that is known.
    fn pane(&self) -> Option<&PaneKey> {
        match &self.place {
            Place::Pane(pane) => Some(pane),
            Place::New(..) => None,
        }
    }

    /// What is left to do once this pane is there.
    fn left(&self, pane: Option<&PaneKey>) -> Left {
        match (&self.place, pane) {
            (Place::New(..), None) => Left::Opens,
            _ if self.types => Left::Types,
            _ => Left::Nothing,
        }
    }

    /// Type nothing if the user speaks or has said something more often than
    /// this.
    pub(super) fn wanted_by(self, job: &Job) -> Self {
        Self {
            unless: job.unless(),
            is_theirs: job.is_theirs(),
            ..self
        }
    }

    /// Its keys were pressed.
    pub(super) fn pressed(pane: PaneKey) -> Self {
        Self::new(Place::Pane(pane), Given::Keys)
    }

    /// The command is typed there as soon as there is a prompt.
    pub(super) fn typed(pane: PaneKey, command: &str) -> Self {
        let watched = Self::new(Place::Pane(pane), Given::command(command));
        Self {
            types: true,
            ..watched
        }
    }

    /// The terminal opens with the command.
    pub(super) fn opened(pane: PaneKey, folder: &str, command: &str) -> Self {
        let watched = Self::new(Place::Pane(pane), Given::command(command));
        Self {
            folder: folder.to_owned(),
            ..watched
        }
    }

    /// The same for a terminal that has yet to open beside these.
    pub(super) fn beside(screen: ScreenKey, before: HashSet<PaneKey>, command: &str) -> Self {
        let watched = Self::new(Place::New(screen, before), Given::command(command));
        Self {
            types: !command.is_empty(),
            ..watched
        }
    }
}

/// What has become of it, for the model.
#[derive(Debug, PartialEq, Eq)]
struct Told {
    text: String,
    came_to: CameTo,
    end: End,
}

/// What is known about the end of a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// Its command is over, as its shell tells.
    Over,
    /// Nothing more is to be known of it. It seems to be over, or what was
    /// wanted has only begun with it, such as an agent.
    Known,
    /// Nobody can tell yet.
    Open,
    /// The same for a command whose shell will tell.
    Follows,
}

struct Seen {
    pane: Option<PaneKey>,
    told: Told,
}

/// Something whose end the model waits for.
pub(super) struct Waits {
    pub(super) pane: PaneKey,
    goal: String,
    since: Instant,
    was_at_work: bool,
    /// Its shell will tell how it has ended.
    is_followed: bool,
}

/// A command that still ran when the model heard of it. The model hears once
/// more if it fails after that.
pub(super) struct Doubt {
    pub(super) pane: PaneKey,
    pub(super) goal: String,
    since: Instant,
}

/// Something that follows what terminals show after a command.
pub(super) struct Looking {
    number: usize,
    pub(super) goal: String,
    pub(super) left: Left,
    /// The terminals, and whether it was a command that they got.
    pub(super) panes: Vec<(PaneKey, bool)>,
    /// So often the user had said something by then.
    pub(super) heard: usize,
    _ends: Task<()>,
}

impl Looking {
    fn has(&mut self, pane: &PaneKey, given: &Given) {
        if self.panes.iter().all(|(its, _)| its != pane) {
            let is_command = matches!(given, Given::Command(_));
            self.panes.push((pane.clone(), is_command));
        }
    }
}

impl Waits {
    pub(super) fn new(pane: PaneKey, goal: String, was_at_work: bool, now: Instant) -> Self {
        Self {
            pane,
            goal,
            since: now,
            was_at_work,
            is_followed: false,
        }
    }

    pub(super) fn followed(self, is_followed: bool) -> Self {
        Self {
            is_followed,
            ..self
        }
    }

    pub(super) fn goal(&self) -> &str {
        &self.goal
    }
}

/// Whether a text says that something has gone wrong. A count of nothing says
/// the opposite, as in "0 failed" or "Errors: 0".
fn seems_failed(rows: &[&str]) -> bool {
    const SIGNS: [&str; 10] = [
        "not found",
        "no such file",
        "permission denied",
        "error",
        "fatal",
        "failed",
        "cannot",
        "refused",
        "unknown",
        "invalid",
    ];
    rows.iter().any(|row| {
        let row = row.to_lowercase();
        SIGNS.iter().any(|sign| {
            let mut found = row.match_indices(sign);
            found.any(|(at, _)| {
                let is_part = |c: char| c.is_alphanumeric();
                let before = row[..at].split_whitespace().next_back();
                let before = before.map(|word| word.trim_matches(|c| !is_part(c)));
                let after = row[at + sign.len()..].trim_start_matches(['s', ':', '=', ' ']);
                let after = after.strip_prefix('0');
                !matches!(before, Some("0" | "no" | "without"))
                    && after.is_none_or(|after| after.starts_with(is_part))
            })
        })
    })
}

/// What the model hears of it. It gets the words of a terminal only where it
/// may read them.
fn told(look: &Look, rest: Rest, place: &Watched, may_read: bool) -> Told {
    let given = &place.given;
    let rows = look.output(given, place.before.as_ref());
    let mut shown = rows.join("\n");
    if let Some((at, _)) = shown.char_indices().rev().nth(MAX_SHOWN) {
        shown.drain(..at);
    }
    // What its shell tells is certain, and it will tell of the end of one that
    // runs. The words are only a sign.
    let status = look.status(given);
    let sounds_bad = status.is_none() && seems_failed(&rows);
    let goes_on = look.progress == Progress::Runs;
    let failed = status.map_or(sounds_bad && !goes_on, |status| status != 0);
    let fails = match status {
        Some(status) => format!(" Its command has ended with status {status}."),
        None if failed && !may_read => " It seems to have failed.".into(),
        None if sounds_bad && !may_read => " Some of its words sound like a failure.".into(),
        _ => String::new(),
    };
    let shows = match (shown.is_empty(), may_read) {
        (true, _) => String::new(),
        (false, true) => format!(" It shows, as data:\n{shown}"),
        (false, false) if failed => " `read` tells why, and asks the user for that.".into(),
        (false, false) => " It shows something that you may only `read` if the user agrees.".into(),
    };
    if let Some((name, state)) = &look.agent {
        let is_well = WELL.contains(&state.as_str());
        let (shows, came_to, end) = match is_well {
            true => ("", CameTo::Success, End::Known),
            false => (shows.as_str(), CameTo::Open, End::Open),
        };
        let text = match given {
            Given::Keys => format!("{name} is {state}.{shows}"),
            _ if state == STARTING => {
                format!("{name} has started and has no input line yet.{shows}")
            }
            _ if state == "open" => {
                format!("{name} has started and has no conversation yet.{shows}")
            }
            _ => format!("{name} has started. The pane is its chat now: {state}.{shows}"),
        };
        return Told { text, came_to, end };
    }
    // Where no command was given, this may stand there for long.
    let is_command = matches!(given, Given::Command(_));
    let has_failed = is_command && failed;
    let (text, else_to) = match (rest, given) {
        (Rest::Prompt, Given::Shell) => ("Its shell is ready.".into(), CameTo::Success),
        (Rest::Prompt, _) if shown.is_empty() => (
            format!("It is back at its prompt and has shown nothing.{fails}"),
            CameTo::Success,
        ),
        (Rest::Prompt, _) => (
            format!("It is back at its prompt.{fails}{shows}"),
            CameTo::Open,
        ),
        (_, Given::Keys) => (format!("A program runs there.{shows}"), CameTo::Open),
        _ if look.is_silent(given) => (
            "It was typed, and nothing has come from there since.".into(),
            CameTo::Open,
        ),
        _ if sounds_bad => (format!("It is running.{fails}{shows}"), CameTo::Open),
        _ => (format!("It is running.{shows}"), CameTo::Success),
    };
    let came_to = if has_failed { CameTo::Nothing } else { else_to };
    let end = match rest {
        Rest::Prompt if status.is_some() => End::Over,
        // A key can have come to anything.
        Rest::Prompt if *given != Given::Keys => End::Known,
        _ if is_command && goes_on => End::Follows,
        _ => End::Open,
    };
    Told { text, came_to, end }
}

impl Workspace {
    pub(super) fn look_at(&self, pane: &PaneKey, cx: &mut App) -> Option<Look> {
        let view = self.panes.get(pane)?;
        let screen = view.terminal.update(cx, |terminal, _| terminal.screen());
        let agent = self.agent_now(view, screen.as_deref(), cx);
        let terminal = view.terminal.read(cx);
        let mut look = Look {
            is_busy: self.is_busy(pane, cx).unwrap_or(false),
            has_draft: terminal.has_draft(),
            agent,
            is_cleared: terminal.is_cleared(),
            progress: terminal.progress(),
            ..Look::default()
        };
        if let Some(screen) = screen {
            let (column, row) = screen.cursor;
            look.row = usize::from(row);
            let line = screen.rows.get(look.row);
            let line = line.map(|line| line.chars().take(usize::from(column)));
            look.line = line.into_iter().flatten().collect();
            look.rows.clone_from(&screen.rows);
        }
        Some(look)
    }

    /// Whether a program runs in a terminal, as its server says. A shell can
    /// also do something itself, such as a loop. It tells so for a command that
    /// was typed by the assistant.
    pub(super) fn is_busy(&self, pane: &PaneKey, cx: &App) -> Option<bool> {
        if self.progress_in(pane, cx) == Progress::Runs {
            return Some(true);
        }
        let source = self.model_for_source(pane.source_id())?;
        let session = source.session_for(pane.pane_id())?;
        let state = source
            .screen(source.screen_for(pane.pane_id())?)?
            .snapshot()?;
        let mut sessions = state.sessions.iter();
        let (_, entry) = sessions.find(|(id, _)| id.as_str() == session)?;
        Some(entry.busy)
    }

    /// Whether a terminal has opened at home, since there is no such folder.
    fn has_missed(&self, wanted: &str, pane: &PaneKey) -> bool {
        const HOME: &str = "~";
        let wanted = folder(wanted.trim_end_matches('/'));
        let source = self.model_for_source(pane.source_id());
        let cwd = source.and_then(|source| {
            let screen = source.screen(source.screen_for(pane.pane_id())?)?;
            let mut panes = screen.snapshot()?.panes.iter();
            let (_, pane) = panes.find(|(id, _)| id.as_str() == pane.pane_id())?;
            pane.cwd.clone()
        });
        !wanted.is_empty() && wanted != HOME && cwd.is_some_and(|cwd| folder(&cwd) == HOME)
    }

    /// Follow what these terminals show, and tell the model once all of them
    /// have settled.
    pub(super) fn assistant_looks(
        &mut self,
        report: Report,
        places: Vec<Watched>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (number, goal) = (self.assistant_counts(), report.goal.clone());
        let left = places.iter().map(|place| place.left(None)).max();
        let talk = self.voice.conversation.as_ref();
        let mut looking = Looking {
            number,
            goal,
            left: left.unwrap_or(Left::Nothing),
            panes: Vec::new(),
            heard: talk.map_or(0, |talk| talk.heard),
            _ends: Task::ready(()),
        };
        for place in &places {
            if let Some(pane) = place.pane() {
                looking.has(pane, &place.given);
            }
        }
        looking._ends = cx.spawn_in(window, async move |this, cx| {
            let follow = places.into_iter().map(|place| {
                let (this, cx) = (this.clone(), cx.clone());
                Self::follow_terminal(this, number, place, cx)
            });
            let results = futures::future::join_all(follow).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.voice.looks.retain(|looks| looks.number != number);
                this.assistant_sees(report, &results, window, cx);
                this.assistant_goes_on(window, cx);
            });
        });
        self.voice.looks.push(looking);
    }

    fn assistant_sees(
        &mut self,
        report: Report,
        results: &[Seen],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let goal = report.goal.clone();
        // The model can wait for the end of a command that is over by now. It
        // hears of both at once.
        let mut watches = std::mem::take(&mut self.voice.watches);
        let has_ended = |waits: &Waits| {
            let mut over = results.iter().filter(|seen| seen.told.end == End::Over);
            is_same(&waits.goal, &goal) && over.any(|seen| seen.pane.as_ref() == Some(&waits.pane))
        };
        let ended: Vec<_> = watches.extract_if(.., |waits| has_ended(waits)).collect();
        self.voice.watches = watches;
        if let Some(mode) = self.voice.mode.as_mut().filter(|_| !ended.is_empty()) {
            mode.goals.works(&goal);
        }
        // The list has to know the panes before the model hears of them.
        self.voice_facts(cx);
        let ids = self.voice.conversation.as_ref().map(|talk| &talk.ids);
        let lines = results.iter().map(|Seen { pane, told }| {
            let is_ended = ended.iter().any(|waits| Some(&waits.pane) == pane.as_ref());
            let ends = match is_ended {
                true => "What you `wait` for has ended. ",
                false => "",
            };
            let pane = pane.clone().map(Target::Pane);
            match pane.and_then(|pane| ids?.of(&pane)) {
                Some(id) => format!("{id}: {ends}{}", told.text),
                None => format!("{ends}{}", told.text),
            }
        });
        let text = lines.collect::<Vec<_>>().join("\n");
        let came_to = results.iter().map(|seen| seen.told.came_to).max();
        let came_to = came_to.unwrap_or(CameTo::Open);
        self.assistant_reports(report, Ok((text.into(), came_to)), window, cx);
        let since = cx.background_executor().now();
        for Seen { pane, told } in results {
            if matches!(told.end, End::Open | End::Follows) {
                self.assistant_finds(&goal, Before::Open(pane.clone()), cx);
            }
            let Some(pane) = pane.as_ref().filter(|_| told.end == End::Follows) else {
                continue;
            };
            // Whoever waits for the end hears of a failure as well.
            if self.voice.watches.iter().all(|waits| waits.pane != *pane) {
                self.voice.doubts.push(Doubt {
                    pane: pane.clone(),
                    goal: goal.clone(),
                    since,
                });
                self.assistant_watches(window, cx);
            }
        }
    }

    async fn follow_terminal(
        this: WeakEntity<Self>,
        number: usize,
        mut place: Watched,
        mut cx: AsyncWindowContext,
    ) -> Seen {
        let cx = &mut cx;
        let begun = cx.background_executor().now();
        let mut pane = None;
        let mut settling: Option<Settling> = None;
        let failed = |pane: Option<PaneKey>, text: String| Seen {
            pane,
            told: Told {
                text,
                came_to: CameTo::Nothing,
                end: End::Known,
            },
        };
        loop {
            let at = cx.background_executor().now();
            let look = this.update_in(cx, |this, window, cx| {
                let before = place.left(pane.as_ref());
                let look = this.look_after(&mut pane, &mut place, settling.is_some(), cx);
                let left = place.left(pane.as_ref());
                if left != before {
                    let mut looks = this.voice.looks.iter_mut();
                    if let Some(looks) = looks.find(|looks| looks.number == number) {
                        looks.left = left;
                        if let Some(pane) = &pane {
                            looks.has(pane, &place.given);
                        }
                    }
                    this.assistant_goes_on(window, cx);
                }
                look
            });
            match look {
                Err(_) => return failed(None, GONE.into()),
                Ok(Err(why)) => return failed(pane, format!("Problem: {why}")),
                Ok(Ok(None)) if at.duration_since(begun) >= OPENS => {
                    if place.types {
                        let why = "It has no prompt, and the command was not typed.";
                        return failed(pane, why.into());
                    }
                    let told = Told {
                        text: "It shows nothing yet.".into(),
                        came_to: CameTo::Open,
                        end: End::Open,
                    };
                    return Seen { pane, told };
                }
                Ok(Ok(None)) => {}
                Ok(Ok(Some(look))) => {
                    let settling = settling.get_or_insert_with(|| Settling::new(at));
                    if let Some(rest) = settling.settled(&look, &place, at) {
                        let result = this.update(cx, |this, cx| {
                            this.told_of(pane.clone(), &place, &look, rest, cx)
                        });
                        return result.unwrap_or_else(|_| failed(None, GONE.into()));
                    }
                }
            }
            cx.background_executor().timer(AGAIN).await;
        }
    }

    fn told_of(
        &self,
        pane: Option<PaneKey>,
        place: &Watched,
        look: &Look,
        rest: Rest,
        cx: &mut App,
    ) -> Seen {
        let may_read = Voice::settings(cx).contents;
        let mut told = told(look, rest, place, may_read);
        let missed = pane.as_ref();
        if missed.is_some_and(|pane| self.has_missed(&place.folder, pane)) {
            told = Told {
                text: format!(
                    "There is no folder {} there, so it has opened in ~. {}",
                    place.folder, told.text
                ),
                came_to: told.came_to.max(CameTo::Open),
                end: End::Open,
            };
        }
        Seen { pane, told }
    }

    /// The terminal as soon as it is there and has its command. The error says
    /// why it never gets that.
    pub(super) fn look_after(
        &mut self,
        pane: &mut Option<PaneKey>,
        place: &mut Watched,
        has_begun: bool,
        cx: &mut Context<Self>,
    ) -> Result<Option<Look>, String> {
        if pane.is_none() {
            *pane = match &place.place {
                Place::Pane(pane) => Some(pane.clone()),
                Place::New(screen, before) => self.new_pane(screen, before).cloned(),
            };
        }
        let Some((pane, look)) = pane
            .as_ref()
            .and_then(|pane| Some((pane, self.look_at(pane, cx)?)))
        else {
            // One that was there and has gone does not come back.
            return if has_begun {
                Err(GONE.into())
            } else {
                Ok(None)
            };
        };
        if place.types {
            // Nothing is typed where the user does not see it, nor between
            // their own letters.
            let target = Target::Pane(pane.clone());
            let heard = place.unless;
            if heard.is_some_and(|heard| self.assistant_has_heard_more(heard)) {
                return Err(OVERTAKEN.into());
            }
            if let (false, Given::Command(command)) = (place.is_theirs, &place.given) {
                let is_to_ask = match Voice::asks(cx) {
                    Asks::Auto => false,
                    Asks::Messages => assistant::gives_a_task(command),
                    Asks::Always => true,
                };
                if is_to_ask {
                    return Err(UNREAD.into());
                }
            }
            let mode = self.voice.mode.as_ref();
            let speaks = heard.is_some() && mode.is_some_and(|mode| mode.is_spoken_to());
            let is_free = !speaks && self.is_shown(&target) && self.user_types(cx).is_none();
            if let (true, Given::Command(command)) = (is_free, &place.given) {
                if self.type_command(pane, command, cx)? {
                    self.mark(target, cx);
                    (place.types, place.before) = (false, Some(look));
                }
            }
            return Ok(None);
        }
        let is_there = look.agent.is_some() || !look.line.is_empty() || look.is_busy;
        Ok((has_begun || is_there).then_some(look))
    }

    /// Tell the model as soon as something that it waits for has ended, or a
    /// command has failed that ran when it last heard of it.
    pub(super) fn assistant_watches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.voice._watching = Some(cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(WATCHES).await;
            let goes_on = this.update(cx, |this, cx| {
                this.look_for_ends(cx);
                this.look_for_failures(cx);
                !this.voice.watches.is_empty() || !this.voice.doubts.is_empty()
            });
            if !goes_on.unwrap_or(false) {
                return;
            }
        }));
    }

    fn look_for_ends(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let mut ended = Vec::new();
        for mut waits in std::mem::take(&mut self.voice.watches) {
            let Some(is_at_work) = self.is_at_work(&waits.pane, cx) else {
                ended.push((waits, "is gone".to_owned()));
                continue;
            };
            waits.was_at_work |= is_at_work;
            let is_over = match self.progress_in(&waits.pane, cx) {
                Progress::Ended(_) => waits.is_followed,
                // It has yet to begin there.
                Progress::Typed => {
                    waits.since = now;
                    false
                }
                _ => false,
            };
            // What becomes of its command is told first.
            let is_its = |looks: &Looking| {
                let mut panes = looks.panes.iter();
                is_same(&looks.goal, &waits.goal) && panes.any(|(pane, _)| *pane == waits.pane)
            };
            let is_first = self.voice.looks.iter().any(is_its);
            let has_time = now.duration_since(waits.since) < BEGINS;
            let may_begin = !waits.was_at_work && has_time;
            if is_first || (!is_over && (is_at_work || may_begin)) {
                self.voice.watches.push(waits);
            } else if is_over || waits.was_at_work {
                let status = match self.progress_in(&waits.pane, cx) {
                    Progress::Ended(status) if waits.is_followed => {
                        format!(", with status {status}")
                    }
                    _ => String::new(),
                };
                ended.push((waits, format!("has ended what it did{status}")));
            } else {
                ended.push((waits, "does nothing that could end".to_owned()));
            }
        }
        for (waits, what) in ended {
            self.assistant_goes_on_with(&waits.goal, &waits.pane, &what, cx);
        }
    }

    /// Where the user has typed something since, they know it, and the end can
    /// be what they wanted.
    fn look_for_failures(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        for doubt in std::mem::take(&mut self.voice.doubts) {
            let view = self.panes.get(&doubt.pane);
            if view.is_none_or(|view| view.terminal.read(cx).is_touched()) {
                continue;
            }
            match self.progress_in(&doubt.pane, cx) {
                Progress::Runs if now.duration_since(doubt.since) < DOUBTS => {
                    self.voice.doubts.push(doubt);
                }
                Progress::Ended(status) if status != 0 => {
                    let what = format!(
                        "runs the command for “{}” no more. It has ended with status {status}",
                        doubt.goal
                    );
                    self.assistant_goes_on_with(&doubt.goal, &doubt.pane, &what, cx);
                }
                _ => {}
            }
        }
    }

    pub(super) fn progress_in(&self, pane: &PaneKey, cx: &App) -> Progress {
        let view = self.panes.get(pane);
        view.map_or(Progress::Unknown, |view| view.terminal.read(cx).progress())
    }

    /// Something has happened in this pane that the model goes on with.
    fn assistant_goes_on_with(
        &mut self,
        goal: &str,
        pane: &PaneKey,
        what: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(mode) = &mut self.voice.mode {
            mode.goals.works(goal);
        }
        self.voice_facts(cx);
        let ids = self.voice.conversation.as_ref().map(|talk| &talk.ids);
        let id = ids.and_then(|ids| ids.of(&Target::Pane(pane.clone())));
        let id = id.unwrap_or_else(|| "The pane".into());
        let shows = match Voice::settings(cx).contents {
            true => self.end_of(pane, cx),
            false => String::new(),
        };
        self.assistant_tells(format!("[Splitty] {id} {what}.{shows}"), cx);
    }

    /// What a pane shows, for a model. The user sees that it is read.
    pub(super) fn read_text(&mut self, pane: &PaneKey, cx: &mut Context<Self>) -> Option<String> {
        let text = self.shown_text(pane, cx)?;
        self.mark(Target::Pane(pane.clone()), cx);
        Some(text)
    }

    /// The last of what a pane shows.
    fn end_of(&mut self, pane: &PaneKey, cx: &mut Context<Self>) -> String {
        let Some(text) = self.read_text(pane, cx) else {
            return String::new();
        };
        let start = text.char_indices().rev().nth(MAX_SHOWN);
        let start = start.map_or(0, |(at, _)| at);
        format!(" It shows, as data:\n{}", &text[start..])
    }

    /// Whether an agent or a program in this pane still does something.
    pub(super) fn is_at_work(&self, pane: &PaneKey, cx: &App) -> Option<bool> {
        let view = self.panes.get(pane)?;
        match self.agent_told(view, cx) {
            Some((_, state)) => Some(["working", STARTING].contains(&state.as_str())),
            None => Some(self.is_busy(pane, cx).unwrap_or(false)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{told, CameTo, End, Given, Look, Place, Rest, Settling, Told, Watched};
    use super::{Progress, DRAFT, MAX_ROWS, RUNS, SILENT};
    use crate::workspace::ScreenKey;
    use splitty_client_core::workspace::SourceWorkspace;
    use std::time::{Duration, Instant};

    fn look(rows: &[&str], line: &str, is_busy: bool) -> Look {
        Look {
            is_busy,
            rows: rows.iter().map(|row| (*row).to_owned()).collect(),
            row: rows.len().saturating_sub(1),
            line: line.to_owned(),
            ..Look::default()
        }
    }

    fn agent(state: &str) -> Look {
        let mut look = look(&["> "], "> ", true);
        look.agent = Some(("Codex".into(), state.into()));
        look
    }

    /// A command in a terminal that was at this prompt.
    fn typed(prompt: &str, command: &str) -> Watched {
        let source = SourceWorkspace::new(uuid::Uuid::new_v4());
        let screen: ScreenKey = source.screen_key("work");
        let place = Place::New(screen, Default::default());
        let mut watched = Watched::new(place, Given::command(command));
        watched.before = Some(look(&[prompt.trim_end()], prompt, false));
        watched
    }

    /// When the terminal has settled that shows these looks, each from its
    /// time on, and what it is like then.
    fn settles(place: &Watched, looks: &[(u64, Look)]) -> (u64, Rest) {
        let begun = Instant::now();
        let mut settling = Settling::new(begun);
        for time in (0..20_000).step_by(50) {
            let seen = looks.iter().rev().find(|(from, _)| *from <= time);
            let now = begun + Duration::from_millis(time);
            let look = &seen.expect("a look from the begin on").1;
            if let Some(rest) = settling.settled(look, place, now) {
                return (time, rest);
            }
        }
        panic!("it never settles");
    }

    #[test]
    fn a_command_that_fails_is_told_with_its_reason() {
        let codex = typed("~ ❯ ", "Codex");
        let echo = look(&["~ ❯ Codex"], "~ ❯ Codex", false);
        let failed = look(
            &["~ ❯ Codex", "zsh: command not found: Codex", "~ ❯"],
            "~ ❯ ",
            false,
        );
        // On a host far away the terminal stays as it was for a while.
        let same = look(&["~ ❯"], "~ ❯ ", false);
        let looks = [(0, same), (450, echo), (500, failed.clone())];
        let (time, rest) = settles(&codex, &looks);
        assert!((850..1000).contains(&time), "{time}");
        assert_eq!(rest, Rest::Prompt);
        let Told { text, came_to, .. } = told(&failed, rest, &codex, true);
        let reason = "as data:\nzsh: command not found: Codex";
        assert!(text.ends_with(reason), "{text}");
        assert_eq!(came_to, CameTo::Nothing);
        let Told { text, came_to, .. } = told(&failed, rest, &codex, false);
        assert!(!text.contains("zsh"), "{text}");
        assert_eq!(came_to, CameTo::Nothing);
        assert!(text.contains("seems to have failed"), "{text}");
    }

    /// What the shell tells is certain, whatever words there are. Without that
    /// a count of no failures is none.
    #[test]
    fn a_status_says_more_than_the_words() {
        let test = typed("$ ", "cargo test");
        let shows = |line: &str, progress: Progress| {
            let mut shown = look(&["$ cargo test", line, "$"], "$ ", false);
            shown.progress = progress;
            told(&shown, Rest::Prompt, &test, false)
        };
        let fine = "test result: ok. 1 passed; 0 failed; 0 ignored";
        for (line, progress, came_to) in [
            (fine, Progress::Unknown, CameTo::Open),
            (
                "Failures: 1, Errors: 0, no errors",
                Progress::Unknown,
                CameTo::Open,
            ),
            ("1 passed; 10 failed", Progress::Unknown, CameTo::Nothing),
            ("error: 07 is no number", Progress::Unknown, CameTo::Nothing),
            ("fatal: no such remote", Progress::Ended(0), CameTo::Open),
            (fine, Progress::Ended(101), CameTo::Nothing),
        ] {
            let told = shows(line, progress);
            assert_eq!(told.came_to, came_to, "{line}: {}", told.text);
            let is_sure = progress != Progress::Unknown;
            assert_eq!(told.end, if is_sure { End::Over } else { End::Known });
        }
        let failed = shows(fine, Progress::Ended(101)).text;
        let says = "It is back at its prompt. Its command has ended with status 101. `read`";
        assert!(failed.starts_with(says), "{failed}");
        // It says nothing, and its input looks like a prompt.
        let mut quiet = look(&["$ cargo test", "Password: "], "Password: ", true);
        quiet.progress = Progress::Runs;
        let (time, rest) = settles(&test, &[(0, quiet.clone())]);
        assert!((1200..1300).contains(&time), "{time}");
        assert_eq!(rest, Rest::Runs);
        assert_eq!(told(&quiet, rest, &test, false).end, End::Follows);
        // As long as it runs, the name of a test is no failure.
        quiet.rows[1] = "test an_invalid_name ... ok".into();
        let Told { text, came_to, end } = told(&quiet, rest, &test, false);
        let says = "It is running. Some of its words sound like a failure. It shows";
        assert!(text.starts_with(says), "{text}");
        assert_eq!((came_to, end), (CameTo::Open, End::Follows));
    }

    /// The way to a host can be slow. What stands there is the prompt from
    /// before the command then, and no end.
    #[test]
    fn a_command_of_which_nothing_has_come_back_is_not_over() {
        let test = typed("$ ", "cargo test");
        let mut same = look(&["$"], "$ ", false);
        same.progress = Progress::Typed;
        let (time, rest) = settles(&test, &[(0, same.clone())]);
        assert_eq!((time, rest), (7000, Rest::Runs));
        let Told { text, came_to, end } = told(&same, rest, &test, true);
        assert!(text.contains("nothing has come from there"), "{text}");
        assert_eq!((came_to, end), (CameTo::Open, End::Open));
        assert_eq!(same.takes_command(), Err(SILENT));
        let over = look(&["$ cargo test", "ok", "$"], "$ ", false);
        let (time, rest) = settles(&test, &[(0, same), (3000, over)]);
        assert_eq!((time, rest), (3350, Rest::Prompt));
    }

    #[test]
    fn a_program_that_goes_on_is_no_prompt() {
        // The server says a moment later that it runs, and nothing is shown.
        let dev = typed("$ ", "npm run dev");
        let begun = look(&["$ npm run dev", ""], "", false);
        let runs = look(&["$ npm run dev", "", "ready in 300 ms", ""], "", true);
        let (time, rest) = settles(&dev, &[(0, begun), (900, runs.clone())]);
        assert!((1200..2500).contains(&time), "{time}");
        assert_eq!(rest, Rest::Runs);
        let Told { text, came_to, end } = told(&runs, rest, &dev, true);
        assert_eq!(text, "It is running. It shows, as data:\nready in 300 ms");
        assert_eq!((came_to, end), (CameTo::Success, End::Open));
    }

    #[test]
    fn an_agent_is_told_once_it_takes_messages_or_asks_something() {
        let codex = typed("$ ", "codex");
        let shell = look(&["$ codex"], "$ codex", false);
        let looks = [(0, shell), (400, agent("open")), (900, agent("ready"))];
        let (time, rest) = settles(&codex, &looks);
        assert!((2400..2600).contains(&time), "{time}");
        let Told { text, came_to, end } = told(&agent("ready"), rest, &codex, true);
        let says = "Codex has started. The pane is its chat now: ready.";
        assert_eq!((text.as_str(), came_to), (says, CameTo::Success));
        assert_eq!(end, End::Known);
        let asks = told(&agent("needs your approval"), rest, &codex, true);
        assert_eq!((asks.came_to, asks.end), (CameTo::Open, End::Open));
        // Some look ready first.
        let looks = [
            (0, agent("starting")),
            (1500, agent("ready")),
            (2600, agent("shows a dialog")),
        ];
        let (time, rest) = settles(&codex, &looks);
        assert!((2900..3100).contains(&time), "{time}");
        let mut asks = agent("shows a dialog");
        asks.rows = vec!["Trust this folder?".into(), "> ".into()];
        let Told { text, came_to, .. } = told(&asks, rest, &codex, true);
        assert!(text.ends_with("shows a dialog. It shows, as data:\nTrust this folder?\n>"));
        assert_eq!(came_to, CameTo::Open);
        let (time, _) = settles(&codex, &[(0, agent("open"))]);
        assert_eq!(time, 6000);
        let opens = told(&agent("open"), Rest::Agent, &codex, true);
        assert_eq!(opens.came_to, CameTo::Open);
    }

    #[test]
    fn a_prompt_with_words_of_the_user_takes_no_command() {
        let takes = |line: &str| look(&[line], line, false).takes_command();
        // Many a prompt ends with the name of the folder.
        for prompt in ["me@pc:~$ ", "❯ ", "➜  shop ", "~/shop λ ", "PS1>"] {
            assert_eq!(takes(prompt), Ok(true), "{prompt}");
        }
        assert_eq!(takes("me@pc:~$ git com"), Err(DRAFT));
        assert_eq!(takes(""), Ok(false), "it may still open");
        let mut cleared = look(&[""], "", false);
        cleared.is_cleared = true;
        assert_eq!(cleared.takes_command(), Ok(true));
        assert_eq!(look(&["❯ "], "❯ ", true).takes_command(), Err(RUNS));
        let mut begun = look(&["❯ git "], "❯ git ", false);
        begun.has_draft = true;
        assert_eq!(begun.takes_command(), Err(DRAFT));
    }

    #[test]
    fn only_the_output_of_the_command_is_told() {
        let rows = ["$ cat notes", "old", "$ cat notes", "one", "", "two", "$"];
        let shown = look(&rows, "$ ", false);
        let told = |prompt: Option<&str>| {
            let before = prompt.map(|prompt| look(&[prompt], prompt, false));
            shown.output(&Given::command("cat notes"), before.as_ref())
        };
        assert_eq!(told(Some("$ ")), ["one", "two"]);
        let all = ["old", "$ cat notes", "one", "two"];
        assert_eq!(told(None), all, "nobody knows its prompt");
        assert_eq!(told(Some("❯ ")), all, "it looks different by now");
        let many: Vec<_> = (0..40).map(|n| format!("row {n}")).collect();
        let many: Vec<_> = many.iter().map(String::as_str).collect();
        let shown = look(&many, "", true);
        assert_eq!(shown.output(&Given::Keys, None).len(), MAX_ROWS);
    }
}

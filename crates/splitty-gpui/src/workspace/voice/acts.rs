//! What the assistant does in this window. One action comes after the other, each
//! as soon as the window is ready for it, and none that changes something
//! happens where the user does not see it: the window goes there first.
use super::look::{Left, Looking, Waits, Watched};
use super::names::Known;
use super::scene::link;
use super::*;
use crate::terminal::Progress;
use crate::voice::Voice;
use crate::workspace::agent::{Addressee, Letter};
use crate::workspace::recent::Machine;
use splitty_client_core::assistant::{
    is_same, Action, Beside, LastMove, Link, Outcome, Scene, Shot, Stage, Stroke, Target, CHANGED,
    NO_PROGRAM, PICTURED, UNSEEN, UNSTEADY,
};
use splitty_client_core::keymap::Category;
use splitty_client_core::templates::TemplateDraft;
use splitty_client_core::workspace::{CatalogState, PaneKey, SourceStatus};
use splitty_voice::mind::{Answer, Then};
use splitty_voice::settings::Asks;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

/// So much of what a pane shows is read, from its end.
const MAX_READ: usize = 6000;
/// The next action does not wait longer for what the last one brings about.
pub(super) const SETTLES: Duration = Duration::from_secs(3);
/// A host may ask for a password before it is connected.
const CONNECTS: Duration = Duration::from_secs(120);
/// So long the user may think about whether something closes.
const DECIDES: Duration = Duration::from_secs(120);
/// How long the user sees what the assistant has read or changed.
pub(super) const MARKED: Duration = Duration::from_millis(2600);
/// What comes after a pause is known so soon. Otherwise nothing does.
const FOLLOWS: Duration = Duration::from_secs(1);
/// An agent that has just started may take so long until it is known as one.
const JOINS: Duration = Duration::from_secs(15);
const AGAIN: Duration = Duration::from_millis(300);
/// Whoever types is left alone until they have stopped for so long.
pub(super) const TYPES: Duration = Duration::from_millis(1200);
/// So often a key is judged anew, since its terminal shows something else.
const MOST_LOOKS: usize = 3;
/// A yes to whatever a terminal shows is one to what is there by then.
const AT_ONCE: Duration = Duration::from_secs(1);
/// Twice what a question shows of a picture, for screens with small pixels.
const PREVIEW: (u32, u32) = (800, 440);

pub(super) const GONE: &str = "It is not there any more";
const KEPT: &str =
    "The user keeps it open. That is their decision: call `done` with `stopped` and \
                    say nothing.";
const UNREADABLE: &str = "Nobody can tell what its terminal shows now, so no key was pressed";
const DROPPED: &str = "Not done: the goal is over.";
const UNFOUNDED: &str =
    "Not done: a call before it for this goal has come to nothing, and nothing \
                         of this one has happened. Make it again if it still makes sense.";
const UNSETTLED: &str =
    "Not done: nobody can tell yet how a call before it for this goal ends, and \
                         this one tells somebody. If it is about that end, `wait` for it first. \
                         Otherwise make this call again.";
const UNKNOWING: &str = "Not done: what you look up on the web for this goal is not there yet. \
                         Decide once you have read it";
const EARLY: &str = "Not done: it comes after a `wait` for this goal, and that is not over. You \
                     are called again then.";

/// Something that the model wants and that may happen.
pub(super) struct Job {
    /// The call of the model. None where that has an answer already.
    pub(super) call: Option<String>,
    /// So often the user had said something when the model wanted this, and so
    /// much the model had been told by then.
    pub(super) heard: usize,
    pub(super) knew: usize,
    pub(super) goal: String,
    pub(super) since: Instant,
    /// The goal is reached with it.
    pub(super) is_last: bool,
    pub(super) action: Action,
    /// The window has gone there for it.
    pub(super) was_there: bool,
    /// The user allows it to read this once.
    pub(super) may_read: bool,
    /// When the user has agreed to it. It is theirs since then.
    pub(super) agreed: Option<Instant>,
    /// The question tells them that its terminal keeps changing before their
    /// eyes. Their yes holds for whatever is there, at once and in sight.
    pub(super) takes_any: bool,
    /// The conversation that a message is for, where that was known.
    pub(super) to: Option<Addressee>,
    /// What goes with a message, once it has been taken, and what a question
    /// shows of it.
    pub(super) picture: Option<Vec<u8>>,
    pub(super) preview: Option<Arc<RenderImage>>,
    /// The template that was looked at. Another one may have its name soon.
    pub(super) layout: Option<Arc<TemplateDraft>>,
    /// Since when nobody can tell what its terminal shows.
    pub(super) unseen: Option<Instant>,
    /// What it was judged or agreed to for, and how often it was judged.
    pub(super) ground: Option<Ground>,
    pub(super) looks: usize,
    /// So many programs may end with it.
    pub(super) ends: usize,
    pub(super) verdict: Verdict,
}

/// What decides what a step does, besides its own words. A verdict about it, or
/// a yes of the user, holds only as long as this is the same.
#[derive(Clone)]
pub(super) enum Ground {
    /// What the terminal shows that gets the key.
    Shown(String),
    /// The pane that the user is in, for a command that is about that one.
    Focus(Option<PaneKey>),
    /// What was moved last, and on which computer, for the command that takes it
    /// back. Two of them can be called the same one after the other.
    Moved(Option<(Machine, LastMove)>),
}

impl Ground {
    pub(super) fn is_still(&self, now: &Self) -> bool {
        match (self, now) {
            (Self::Shown(before), Self::Shown(now)) => is_still(before, now),
            (Self::Focus(before), Self::Focus(now)) => before == now,
            (Self::Moved(before), Self::Moved(now)) => before == now,
            _ => false,
        }
    }

    /// What there is to read for whoever judges.
    pub(super) fn text(&self) -> Option<&str> {
        match self {
            Self::Shown(text) => Some(text),
            Self::Focus(_) | Self::Moved(_) => None,
        }
    }
}

/// A close that has been judged, or that the user has agreed to.
pub(super) struct Closes {
    target: CloseTarget,
    /// So many programs may end with it.
    ends: usize,
}

/// Whether an action may happen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Given,
    /// It depends on what is shown there when its turn comes, and is judged
    /// then.
    Looks,
    /// The answer to this question has yet to come.
    Waits(u64),
    /// The user decides, for this reason, once they see what it is about.
    Asks(SharedString),
}

/// Who hears what became of a job, and what for.
pub(super) struct Report {
    call: Option<String>,
    pub(super) goal: String,
    is_last: bool,
    label: String,
}

/// Something that is under way.
pub(super) struct Sending {
    number: usize,
    what: Sent,
    _ends: Task<()>,
}

enum Sent {
    /// The picture for this message is being taken.
    Pictured(Box<Job>),
    Carried(Report),
    /// A message that can be taken back until it is being typed. It went there
    /// without a question.
    Loose(Report, Box<Job>, Rc<Cell<bool>>),
}

#[cfg(all(test, feature = "ui-test-support"))]
impl Sending {
    pub(super) fn takes_picture(&self) -> bool {
        matches!(self.what, Sent::Pictured(_))
    }
}

impl Sending {
    pub(super) fn goal(&self) -> &str {
        match &self.what {
            Sent::Pictured(job) => &job.goal,
            Sent::Carried(report) | Sent::Loose(report, ..) => &report.goal,
        }
    }

    fn call(&mut self) -> Option<String> {
        match &mut self.what {
            Sent::Pictured(job) => job.call.take(),
            Sent::Carried(report) | Sent::Loose(report, ..) => report.call.take(),
        }
    }
}

/// What follows for this goal waits until it is over.
pub(super) struct Pause {
    number: usize,
    pub(super) report: Report,
    /// Its time is over, and the model has yet to answer to the last words of
    /// the user. They may be about what comes now.
    is_over: bool,
    _ends: Task<()>,
}

/// Something that waits until the window is ready for it.
pub(super) enum Next {
    Act(Box<Job>),
    /// The user wants to be where they were.
    Return,
}

/// What an action brings about a moment later. The next one builds on it.
pub(super) enum Expected {
    /// This is in view.
    Shown(Target),
    /// This host is connected. Set once its connection has begun.
    Host(String, Cell<bool>),
    /// This terminal shows all that its program has drawn, and not before this.
    Drawn(PaneKey, Instant),
}

/// What a step has come to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum CameTo {
    /// What was wanted, and nothing is left to check.
    Success,
    /// Something that the model has to look at.
    Open,
    /// Nothing. It has not happened, or has failed.
    Nothing,
}

/// What a step has come to for those that follow it. The model may have wanted
/// them before it knew that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Before {
    /// Nothing.
    Failed,
    /// Nobody can tell yet what comes of it in this pane.
    Open(Option<PaneKey>),
    /// The model is called again once something has ended.
    Waits,
    /// It is being looked up on the web what to do.
    Searches,
}

impl Before {
    /// Why an action does not happen after that, and what the model does then.
    pub(super) fn forbids(&self, action: &Action) -> Option<(&'static str, Then)> {
        match self {
            Self::Failed => (!action.only_shows()).then_some((UNFOUNDED, Then::Rests)),
            Self::Open(pane) => {
                // A message to the program itself does not tell of its end.
                let to = match action {
                    Action::Message { pane, .. } => Some(pane),
                    _ => None,
                };
                let is_for_it = to.is_some() && to == pane.as_ref();
                (action.tells() && !is_for_it).then_some((UNSETTLED, Then::Looks))
            }
            Self::Waits => {
                // How it is now can be of interest as well.
                let is_now = matches!(action, Action::Wait(_) | Action::Read(_) | Action::Look(_));
                (!is_now).then_some((EARLY, Then::Rests))
            }
            Self::Searches => {
                let goes_on = action.only_shows() || matches!(action, Action::Search(_));
                (!goes_on).then_some((UNKNOWING, Then::Rests))
            }
        }
    }
}

pub(super) type Ends = Task<Result<(Answer, CameTo), SharedString>>;

/// What has become of an action.
pub(super) enum Done {
    /// It has happened. The model hears this.
    Now(String),
    /// The model has asked to read this.
    Read(String),
    /// The end tells what it has come to.
    Later(Ends),
    /// The same for a message, and whether it is being typed.
    Sends(Rc<Cell<bool>>, Ends),
    /// These terminals show what becomes of it.
    Shows(Vec<Watched>),
    /// It is told when this has ended.
    Waits(PaneKey),
    /// Nothing more happens for the goal for so long.
    Pauses(Duration),
    /// This is to be looked up.
    Searches(String),
}

/// A request has led the user away.
pub(super) struct Back {
    pub(super) from: ScreenKey,
    to: ScreenKey,
}

/// Where the assistant has read or changed something a moment ago.
pub(super) struct Mark {
    place: Target,
    _ends: Task<()>,
}

/// Whether the user goes on with the keyboard in what a command opens.
fn wants_keyboard(command: KeyCommand) -> bool {
    match command {
        KeyCommand::ToggleDrawer => false,
        KeyCommand::NewTabWithProfile
        | KeyCommand::RecentTabs
        | KeyCommand::RecentFiles
        | KeyCommand::NewFile
        | KeyCommand::ArrangePanes
        | KeyCommand::ToggleScratchpad
        | KeyCommand::Find => true,
        _ => command.category() == Category::View,
    }
}

pub(super) fn failed(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// Whether a terminal shows the same as before, besides a sign that turns there
/// and the seconds that something has taken.
fn is_still(before: &str, now: &str) -> bool {
    fn turns(c: char) -> bool {
        matches!(
            c,
            '\u{2800}'..='\u{28ff}' | '·' | '✢' | '✳' | '✶' | '✻' | '✽'
        )
    }
    fn words(shown: &str) -> impl Iterator<Item = &str> {
        let words = shown.split_whitespace();
        words.filter(|word| !word.chars().all(turns))
    }
    let seconds = |word: &str| {
        let number = word.trim_matches(['(', ')', ',']).strip_suffix('s')?;
        number.parse::<f64>().ok()
    };
    let runs = |(before, now): (&str, &str)| {
        let times = seconds(before).zip(seconds(now));
        times.is_some_and(|(before, now)| (0. ..60.).contains(&(now - before)))
    };
    let (mut before, mut now) = (words(before), words(now));
    loop {
        match (before.next(), now.next()) {
            (None, None) => return true,
            (Some(before), Some(now)) if before == now || runs((before, now)) => {}
            _ => return false,
        }
    }
}

impl Workspace {
    /// The window asks about something that closes, a message is on its way,
    /// the user types, or what an action brings about has yet to come.
    pub(super) fn is_occupied(&self, cx: &App) -> bool {
        let is_coming = match self.voice.expected.as_ref().map(|(it, _)| it) {
            None => false,
            Some(Expected::Shown(place)) => !self.is_shown(place),
            Some(Expected::Host(target, has_begun)) => self.is_connecting(target, has_begun),
            Some(Expected::Drawn(pane, from)) => {
                cx.background_executor().now() < *from || self.draws(pane, cx)
            }
        };
        is_coming
            || !self.voice.sends.is_empty()
            || self.assessing_close.is_some()
            || self.pending_close.is_some()
            || self.pending_template_apply.is_some()
            || self.user_types(cx).is_some()
    }

    /// The user is typing somewhere else. Their next key must not land in
    /// another pane. The answer is how long that still counts.
    pub(super) fn user_types(&self, cx: &App) -> Option<Duration> {
        let now = cx.background_executor().now();
        let since = now.duration_since(self.voice.typed?);
        TYPES.checked_sub(since).filter(|rest| !rest.is_zero())
    }

    fn is_connecting(&self, target: &str, has_begun: &Cell<bool>) -> bool {
        let model = self.model.as_ref();
        let host = model.and_then(|model| model.host(model.source_for_target(target)?));
        match host.map(|host| (host.status(), host.catalog_state())) {
            Some((SourceStatus::Connecting | SourceStatus::Reconnecting, _)) => {
                has_begun.set(true);
                true
            }
            Some((SourceStatus::Ready, CatalogState::Ready | CatalogState::Failed)) => {
                // The Screens that were open there come first.
                self.hosts.pending_open.is_some()
            }
            Some((SourceStatus::Ready, _)) => true,
            _ => !has_begun.get(),
        }
    }

    fn expect(&mut self, expected: Expected, cx: &mut Context<Self>) {
        let is_host = matches!(expected, Expected::Host(..));
        let ends = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLES).await;
            let has_begun = this.read_with(cx, |this, _| {
                let expected = this.voice.expected.as_ref().map(|(it, _)| it);
                matches!(expected, Some(Expected::Host(_, begun)) if begun.get())
            });
            if is_host && has_begun.unwrap_or(false) {
                cx.background_executor().timer(CONNECTS).await;
            }
            let _ = this.update(cx, |this, cx| {
                this.voice.expected = None;
                cx.notify();
            });
        });
        self.voice.expected = Some((expected, ends));
    }

    /// Whatever waits comes now, one after the other.
    pub(super) fn assistant_goes_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.voice.next.is_empty() {
            return;
        }
        if let Some(rest) = self.user_types(cx) {
            return self.assistant_goes_on_in(rest, window, cx);
        }
        while !self.is_occupied(cx) {
            self.voice.expected = None;
            let may_read = Voice::settings(cx).contents;
            let mut next = self.voice.next.iter();
            if next.any(|next| self.waits_for_agent(next, cx)) {
                self.assistant_goes_on_in(AGAIN, window, cx);
            }
            // What follows for the same goal keeps its order.
            let mut held = Vec::<&Job>::new();
            let mut next = self.voice.next.iter();
            let at = next.position(|next| {
                let stays = self.leaves_a_question(next) || self.follows_a_command(next);
                let Next::Act(job) = next else {
                    return !stays;
                };
                let waits = stays
                    || held
                        .iter()
                        .any(|held| job.comes_after(&held.goal, held.heard))
                    || self.waits_for_agent(next, cx)
                    || self.follows_a_question(job, may_read)
                    || self.is_paused(next);
                held.extend(waits.then_some(&**job));
                !waits
            });
            let Some(at) = at else {
                return;
            };
            let is_judged = |job: &Job| !matches!(job.verdict, Verdict::Waits(_));
            match self.voice.next.get(at) {
                Some(Next::Act(job)) if !is_judged(job) => return,
                _ => {}
            }
            match self.voice.next.remove(at) {
                None => return,
                Some(Next::Act(job)) => self.assistant_acts(job, window, cx),
                Some(Next::Return) => self.assistant_goes_back(window, cx),
            }
            cx.notify();
        }
    }

    fn assistant_goes_on_in(
        &mut self,
        time: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let again = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update_in(cx, Self::assistant_goes_on);
        });
        self.voice._again = Some(again);
    }

    /// Whether this is a message for something that runs and may turn out to be
    /// an agent.
    fn waits_for_agent(&self, next: &Next, cx: &App) -> bool {
        let Next::Act(job) = next else {
            return false;
        };
        let Action::Message { pane, .. } = &job.action else {
            return false;
        };
        let waited = cx.background_executor().now().duration_since(job.since);
        let view = self.panes.get(pane);
        let is_known = view.is_some_and(|view| self.agent_told(view, cx).is_some());
        waited < JOINS && !is_known && self.is_busy(pane, cx) == Some(true)
    }

    /// Whether this comes after a pause that is not over. What the user has
    /// agreed to was wanted before that.
    fn is_paused(&self, next: &Next) -> bool {
        let Next::Act(job) = next else {
            return false;
        };
        let mut pauses = self.voice.pauses.iter();
        !job.is_theirs() && pauses.any(|pause| is_same(&pause.report.goal, &job.goal))
    }

    /// Whether this was to follow something for the same goal that the user has
    /// yet to decide about. Where they decide about both, both are put before
    /// them.
    fn follows_a_question(&self, job: &Job, may_read: bool) -> bool {
        let may_read = job.may_read || may_read;
        let is_asked = match &job.action {
            Action::Read(_) | Action::Look(_) => !may_read,
            Action::Message { picture, .. } if picture.is_some() && !may_read => true,
            _ => matches!(job.verdict, Verdict::Asks(_)),
        };
        let mut asks = self.voice.mode.iter().flat_map(|mode| &mode.asks);
        !is_asked && asks.any(|ask| job.comes_after(&ask.job.goal, ask.heard))
    }

    /// Whether a command has yet to be typed before this. Its terminal stays in
    /// view until then, and another one may only open beside it, once nobody
    /// takes one for the other. What has nothing to do with a terminal waits for
    /// one of its own goal only. What tells somebody about a command or closes
    /// something waits for what that comes to, as does what follows in the same
    /// terminal.
    fn follows_a_command(&self, next: &Next) -> bool {
        let action = match next {
            Next::Act(job) => Some(&job.action),
            Next::Return => None,
        };
        let is_beside = match action {
            Some(Action::Split { pane, side, .. }) => {
                *side != Beside::Tab && self.is_shown(&Target::Pane(pane.clone()))
            }
            _ => false,
        };
        let ends = action.is_some_and(|it| it.tells() || matches!(it, Action::Close(_)));
        let is_apart = action.is_some_and(Action::stays_apart);
        let is_behind = |looks: &Looking| match next {
            Next::Act(job) => job.follows_in_its_terminal(looks),
            Next::Return => false,
        };
        self.voice.looks.iter().any(|looks| {
            let is_its = next.goal().is_some_and(|its| is_same(its, &looks.goal));
            match looks.left {
                Left::Opens => is_its || !is_apart,
                Left::Types => !is_beside && (is_its || !is_apart),
                Left::Nothing => (ends && is_its) || is_behind(looks),
            }
        })
    }

    /// This is what a step for the goal has come to, and the model has just been
    /// told so. What was to follow builds on it. Where it does not hold any
    /// more, it does not happen, and the model decides anew.
    pub(super) fn assistant_finds(&mut self, goal: &str, before: Before, cx: &mut Context<Self>) {
        let Some(talk) = &mut self.voice.conversation else {
            return;
        };
        talk.finds(goal, before);
        let mut next = std::mem::take(&mut self.voice.next);
        next.retain_mut(|next| match next {
            Next::Act(job) if is_same(&job.goal, goal) => !self.assistant_leaves_out(job, cx),
            _ => true,
        });
        self.voice.next = next;
    }

    /// Whether this was wanted before the model knew what a step before it has
    /// come to, and does not fit that. The model hears so then.
    pub(super) fn assistant_leaves_out(&mut self, job: &mut Job, cx: &mut Context<Self>) -> bool {
        let talk = self.voice.conversation.as_ref();
        let Some((why, then)) = talk.and_then(|talk| talk.forbids(job)) else {
            return false;
        };
        match job.report() {
            Report {
                call: Some(call), ..
            } => self.assistant_answers(call, why, then, cx),
            report => self.assistant_tells(report.agreed(why), cx),
        }
        true
    }

    /// Hold back what follows for the goal. Where nothing follows, the model
    /// is called again after that time, and may rest until then.
    fn assistant_pauses(
        &mut self,
        report: Report,
        time: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.voice.paused += 1;
        let number = self.voice.paused;
        let _ends = cx.spawn_in(window, async move |this, cx| {
            let first = time.min(FOLLOWS);
            cx.background_executor().timer(first).await;
            if time > first {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.assistant_may_rest(number, window, cx);
                });
                cx.background_executor().timer(time - first).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.assistant_ends_pause(number, window, cx);
            });
        });
        self.voice.pauses.push(Pause {
            number,
            report,
            is_over: false,
            _ends,
        });
    }

    fn assistant_may_rest(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let is_its =
            |next: &Next, goal: &str| matches!(next, Next::Act(job) if is_same(&job.goal, goal));
        let mut pauses = self.voice.pauses.iter_mut();
        let Some(pause) = pauses.find(|pause| pause.number == number) else {
            return;
        };
        let goal = pause.report.goal.clone();
        if self.voice.next.iter().any(|next| is_its(next, &goal)) {
            return;
        }
        if let Some(call) = pause.report.call.take() {
            let text = "You are called again when the time is over.";
            self.assistant_answers(call, text, Then::Rests, cx);
        }
        if let Some(mode) = &mut self.voice.mode {
            mode.goals.waits(&goal);
        }
        self.assistant_settles(window, cx);
    }

    fn assistant_ends_pause(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut pauses = self.voice.pauses.iter();
        let Some(at) = pauses.position(|pause| pause.number == number) else {
            return;
        };
        let Some(heard) = self.assistant_has_answered() else {
            self.voice.pauses[at].is_over = true;
            return;
        };
        let Report { call, goal, .. } = self.voice.pauses.remove(at).report;
        // What was said meanwhile changes nothing about it.
        for next in &mut self.voice.next {
            match next {
                Next::Act(job) if is_same(&job.goal, &goal) => job.heard = heard,
                _ => {}
            }
        }
        match call {
            Some(call) => self.assistant_answers(call, "The time is over.", Then::GoesOn, cx),
            None => {
                if let Some(mode) = &mut self.voice.mode {
                    mode.goals.works(&goal);
                }
                self.assistant_tells(format!("[Splitty] The time for “{goal}” is over."), cx);
            }
        }
        self.assistant_goes_on(window, cx);
        self.assistant_settles(window, cx);
    }

    /// The model has answered to the last words of the user, so what has waited
    /// for that goes on.
    pub(super) fn assistant_ends_pauses(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let over = self.voice.pauses.iter().filter(|pause| pause.is_over);
        let over: Vec<_> = over.map(|pause| pause.number).collect();
        for number in over {
            self.assistant_ends_pause(number, window, cx);
        }
    }

    /// Nothing more happens for a goal that is over, and the user is asked
    /// nothing about it.
    pub(super) fn assistant_drops(
        &mut self,
        goal: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_its = |other: &str| is_same(other, goal);
        if let Some(mode) = &mut self.voice.mode {
            mode.take_asks(|ask| is_its(&ask.job.goal), window, cx);
        }
        let mut calls = Vec::new();
        self.voice.pauses.retain_mut(|pause| {
            let is_its = is_its(&pause.report.goal);
            calls.extend(pause.report.call.take_if(|_| is_its));
            !is_its
        });
        self.voice.next.retain_mut(|next| match next {
            Next::Act(job) if is_its(&job.goal) => {
                calls.extend(job.call.take());
                false
            }
            _ => true,
        });
        let talk = &mut self.voice.conversation;
        self.voice.searches.retain_mut(|(number, report)| {
            let is_its = is_its(&report.goal);
            if let Some(talk) = talk.as_mut().filter(|_| is_its) {
                talk.forgets_search(*number, goal);
            }
            calls.extend(report.call.take_if(|_| is_its));
            !is_its
        });
        self.voice.watches.retain(|waits| !is_its(waits.goal()));
        self.voice.doubts.retain(|doubt| !is_its(&doubt.goal));
        self.voice.sends.retain_mut(|sending| {
            let is_its = is_its(sending.goal());
            if is_its {
                calls.extend(sending.call());
            }
            !is_its
        });
        for call in calls {
            self.assistant_answers(call, DROPPED, Then::Rests, cx);
        }
    }

    /// The user says more. What nothing brings back and has not begun does not
    /// happen any more, nor does what follows it for the same goal: the model
    /// wants it once more, in the order that holds then. The answer is its
    /// calls. What the user has agreed to is theirs, and what comes after a
    /// pause can wait for what the model makes of their words. A message has
    /// begun once it is being typed, not while its picture still travels.
    pub(super) fn assistant_takes_back(&mut self) -> Vec<String> {
        let pauses = self.voice.pauses.iter();
        let paused: Vec<_> = pauses.map(|pause| pause.report.goal.clone()).collect();
        let (mut held_back, mut calls) = (Vec::<(String, usize)>::new(), Vec::new());
        let mut takes = |goal: &str, heard: usize, is_final: bool, call: &mut Option<String>| {
            let is_its = |other: &String| is_same(other, goal);
            let follows = held_back.iter().any(|(goal, _)| is_its(goal));
            if !(is_final || follows) || paused.iter().any(is_its) {
                return false;
            }
            held_back.push((goal.to_owned(), heard));
            calls.extend(call.take());
            true
        };
        let sends = &mut self.voice.sends;
        sends.retain_mut(|sending| match &mut sending.what {
            Sent::Pictured(job) => {
                job.is_theirs() || !takes(&job.goal, job.heard, true, &mut job.call)
            }
            Sent::Loose(report, job, begun) => {
                begun.get() || !takes(&report.goal, job.heard, true, &mut report.call)
            }
            Sent::Carried(_) => true,
        });
        self.voice.next.retain_mut(|next| match next {
            Next::Act(job) => {
                let is_final = job.action.is_final();
                job.is_theirs() || !takes(&job.goal, job.heard, is_final, &mut job.call)
            }
            Next::Return => true,
        });
        if let Some(mode) = &mut self.voice.mode {
            mode.held_back = held_back;
        }
        calls
    }

    /// Whether a message is on its way that the user wants to read first by
    /// now. Without this it would wait there for good.
    pub(super) fn sends_unread(&self, cx: &App) -> bool {
        let mut sends = self.voice.sends.iter();
        let is_loose =
            |sending: &Sending| matches!(&sending.what, Sent::Loose(.., begun) if !begun.get());
        Voice::asks(cx) != Asks::Auto && sends.any(is_loose)
    }

    /// Put such messages before the user.
    pub(super) fn assistant_shows_unread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sends_unread(cx) {
            return;
        }
        let sends = std::mem::take(&mut self.voice.sends);
        let mut unread = Vec::new();
        for sending in sends {
            match sending.what {
                Sent::Loose(mut report, mut job, begun) if !begun.get() => {
                    (job.call, job.was_there) = (report.call.take(), false);
                    unread.push(Next::Act(job));
                }
                _ => self.voice.sends.push(sending),
            }
        }
        for next in unread.into_iter().rev() {
            self.voice.next.push_front(next);
        }
        self.assistant_goes_on(window, cx);
    }

    /// Whether this takes the user away from the place that they are asked
    /// about. Only what they have said since then does so.
    fn leaves_a_question(&self, next: &Next) -> bool {
        let heard = match next {
            Next::Return => 0,
            Next::Act(job) => match &job.action {
                // It goes to that for its picture first.
                Action::Message {
                    picture: Some(Shot::Pane(of)),
                    ..
                } if job.picture.is_none() && !self.is_shown(&Target::Pane(of.clone())) => {
                    job.heard
                }
                Action::Read(_) | Action::Wait(_) | Action::Pause(_) => return false,
                Action::Look(Shot::Window) => return false,
                Action::Rename { .. } | Action::Arrange { .. } => return false,
                Action::SaveTemplate { .. } | Action::Copy(_) | Action::Set(..) => return false,
                Action::Search(_) | Action::Skill(_) | Action::Learn { .. } => return false,
                action if action.place().is_some_and(|place| self.is_shown(&place)) => {
                    return false
                }
                _ => job.heard,
            },
        };
        let mut asks = self.voice.mode.iter().flat_map(|mode| &mode.asks);
        asks.any(|ask| {
            let place = ask.job.action.place();
            heard <= ask.heard && place.is_some_and(|place| self.is_shown(&place))
        })
    }

    /// Whether the user sees it.
    pub(super) fn is_shown(&self, place: &Target) -> bool {
        let screen = match place {
            Target::Screen(screen) => Some(screen.clone()),
            Target::Pane(pane) => self.screen_of(pane),
        };
        let is_in_front = self.destination == Destination::Screens
            && self.template_dialog.is_none()
            && screen.is_some()
            && self.current_screen_key() == screen;
        is_in_front
            && match place {
                Target::Screen(_) => true,
                Target::Pane(pane) => {
                    let source = self.model_for_source(pane.source_id());
                    source.is_some_and(|source| source.is_displayed_pane(pane.pane_id()))
                }
            }
    }

    /// Bring the place of an action into view, for the user to see what
    /// happens there. True where it is in view.
    pub(super) fn assistant_goes_there(
        &mut self,
        action: &Action,
        was_there: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let place = match action {
            Action::Run(KeyCommand::UndoMove) => self.undoes_in(cx).ok().map(Target::Pane),
            action => action.place(),
        };
        let Some(place) = place.filter(|place| !self.is_shown(place)) else {
            return Ok(true);
        };
        if was_there {
            return Err("It does not come into view".into());
        }
        let before = self.current_screen_key();
        let to = match &place {
            Target::Screen(screen) => screen.clone(),
            Target::Pane(pane) => self.screen_of(pane).ok_or(GONE)?,
        };
        self.bring_into_view(&place, window, cx)?;
        // Of several places on the way the first one is where the user was.
        let from = self.voice.back.take().map(|back| back.from).or(before);
        let from = from.filter(|from| *from != to);
        self.voice.back = from.map(|from| Back { from, to });
        Ok(false)
    }

    /// The user goes on where they were before the request.
    pub(super) fn assistant_goes_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(back) = self.voice.back.take() {
            let _ = self.go_to(&back.from, None, window, cx);
            cx.notify();
        }
    }

    pub(super) fn mark(&mut self, place: Target, cx: &mut Context<Self>) {
        self.voice.marks.retain(|mark| mark.place != place);
        let ended = place.clone();
        let _ends = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MARKED).await;
            let _ = this.update(cx, |this, cx| {
                this.voice.marks.retain(|mark| mark.place != ended);
                cx.notify();
            });
        });
        self.voice.marks.push(Mark { place, _ends });
        cx.notify();
    }

    /// Whether the assistant is at work at this place, or was a moment ago. The
    /// answer is whether that lasts.
    pub(super) fn is_marked(&self, place: &Target) -> Option<bool> {
        if self.takes_screenshot() {
            return None;
        }
        let asks = self.voice.mode.iter().flat_map(|mode| &mode.asks);
        let mut asked = asks.filter_map(|ask| match &ask.job.action {
            Action::Read(pane) => Some(Target::Pane(pane.clone())),
            action => action.place(),
        });
        if asked.any(|asked| asked == *place) {
            return Some(true);
        }
        let mut marks = self.voice.marks.iter();
        marks.any(|mark| mark.place == *place).then_some(false)
    }

    /// Carry an action out where the user can see it.
    fn assistant_acts(&mut self, mut job: Box<Job>, window: &mut Window, cx: &mut Context<Self>) {
        if self.assistant_holds(&mut job, false, cx) {
            return;
        }
        let now = cx.background_executor().now();
        let is_now = |agreed: Instant| now.duration_since(agreed) < AT_ONCE;
        job.takes_any &= job.agreed.is_some_and(is_now) && window.is_window_active();
        if job.action == Action::Run(KeyCommand::UndoMove) {
            let last = self.voice_scene(cx).last_move;
            if let Some(why) = last.and_then(|last| last.is_unclear()) {
                return self.assistant_reports(job.report(), Err(why), window, cx);
            }
        }
        let may_read = job.may_read || Voice::settings(cx).contents;
        if matches!(job.action, Action::Read(_) | Action::Look(_)) && !may_read {
            return self.assistant_asks(*job, SharedString::default(), window, cx);
        }
        if let Action::Message {
            picture: Some(of), ..
        } = &job.action
        {
            // The window goes to the agent after that, also for a question, and
            // the user sees there what they send.
            if job.picture.is_none() {
                let of = of.clone();
                return self.assistant_takes_picture(job, of, window, cx);
            }
            if !may_read && job.verdict == Verdict::Given {
                job.verdict = Verdict::Asks(PICTURED.into());
            }
        }
        match self.assistant_goes_there(&job.action, job.was_there, window, cx) {
            Ok(true) => {}
            Ok(false) => {
                (job.was_there, job.takes_any) = (true, false);
                return self.voice.next.push_front(Next::Act(job));
            }
            Err(problem) => return self.assistant_reports(job.report(), Err(problem), window, cx),
        }
        // The user sees what a key does, and what it meets, as does whoever
        // judges it.
        let shows_in = job.action.shows_in().cloned();
        let is_new = shows_in.is_some_and(|pane| self.show_its_end(&pane, window, cx));
        job.takes_any &= !is_new;
        if let Some(pane) = job.action.answers(&self.voice_scene(cx)).cloned() {
            let now = cx.background_executor().now();
            let is_unseen = is_new || self.draws(&pane, cx);
            let since = is_unseen.then(|| job.unseen.unwrap_or(now));
            job.unseen = since;
            if since.is_some_and(|since| now.duration_since(since) < SETTLES) {
                self.voice.next.push_front(Next::Act(job));
                self.expect(Expected::Drawn(pane, now + AGAIN), cx);
                return self.assistant_goes_on_in(AGAIN, window, cx);
            }
            if is_unseen {
                let why = Err(UNREADABLE.into());
                return self.assistant_reports(job.report(), why, window, cx);
            }
        }
        if !matches!(job.verdict, Verdict::Asks(_)) && self.is_to_ask(&job, cx) {
            job.verdict = Verdict::Asks(SharedString::default());
        }
        if let Verdict::Asks(why) = &job.verdict {
            let why = why.clone();
            return self.assistant_asks(*job, why, window, cx);
        }
        if self.assistant_looks_first(&mut job, cx) {
            return self.voice.next.push_front(Next::Act(job));
        }
        match self.assistant_connects(&job.action, job.was_there, window, cx) {
            Ok(false) => {}
            Ok(true) => {
                job.was_there = true;
                return self.voice.next.push_front(Next::Act(job));
            }
            Err(why) => return self.assistant_reports(job.report(), Err(why), window, cx),
        }
        let (report, is_loose) = (job.report(), job.unless().is_some());
        match self.carry_out(&job, window, cx) {
            Ok(Done::Now(text)) => {
                let done = Ok((text.into(), CameTo::Success));
                self.assistant_reports(report, done, window, cx)
            }
            Ok(Done::Read(text)) => {
                let read = Ok((text.into(), CameTo::Open));
                self.assistant_reports(report, read, window, cx)
            }
            Ok(Done::Shows(places)) => self.assistant_looks(report, places, window, cx),
            Ok(Done::Pauses(time)) => self.assistant_pauses(report, time, window, cx),
            Ok(Done::Searches(question)) => self.assistant_searches(&question, report, cx),
            Ok(Done::Waits(pane)) => {
                let now = cx.background_executor().now();
                if let Some(call) = report.call {
                    let text = "You are called again when it has ended.";
                    self.assistant_answers(call, text, Then::Rests, cx);
                }
                if let Some(mode) = &mut self.voice.mode {
                    mode.goals.waits(&report.goal);
                }
                self.assistant_finds(&report.goal, Before::Waits, cx);
                let is_at_work = self.is_at_work(&pane, cx).unwrap_or(false);
                let view = self.panes.get(&pane);
                let is_touched = view.is_some_and(|view| view.terminal.read(cx).is_touched());
                // The command that was typed there last can be over by now. Where
                // something else goes on since, that is not what is meant.
                let is_over = matches!(self.progress_in(&pane, cx), Progress::Ended(_));
                let is_followed = !(is_over && (is_at_work || is_touched));
                // The end tells of a failure as well.
                self.voice.doubts.retain(|doubt| doubt.pane != pane);
                let waits = Waits::new(pane, report.goal, is_at_work, now);
                self.voice.watches.push(waits.followed(is_followed));
                self.assistant_watches(window, cx);
                self.assistant_settles(window, cx);
            }
            Ok(Done::Later(ends)) => {
                self.assistant_carries(Sent::Carried(report), ends, window, cx)
            }
            Ok(Done::Sends(begun, ends)) => {
                let what = match is_loose {
                    true => Sent::Loose(report, job, begun),
                    false => Sent::Carried(report),
                };
                self.assistant_carries(what, ends, window, cx)
            }
            Err(problem) => self.assistant_reports(report, Err(problem), window, cx),
        }
    }

    /// Tell the model of something once it has ended.
    fn assistant_carries(
        &mut self,
        what: Sent,
        ends: Ends,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let number = self.assistant_counts();
        let _ends = cx.spawn_in(window, async move |this, cx| {
            let ended = ends.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let what = this.assistant_has_sent(number);
                this.voice.closes = None;
                if let Some(Sent::Carried(report) | Sent::Loose(report, ..)) = what {
                    let ended = ended.map_err(|why| why.to_string());
                    this.assistant_reports(report, ended, window, cx);
                }
                this.assistant_goes_on(window, cx);
            });
        });
        self.voice.sends.push(Sending {
            number,
            what,
            _ends,
        });
    }

    /// Take the picture for a message where that is, before anything else
    /// happens for it. It stays here until the user or a verdict lets it go.
    fn assistant_takes_picture(
        &mut self,
        mut job: Box<Job>,
        of: Shot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.assistant_goes_there(&Action::Look(of.clone()), job.was_there, window, cx) {
            Ok(true) => {}
            Ok(false) => {
                job.was_there = true;
                return self.voice.next.push_front(Next::Act(job));
            }
            Err(why) => return self.assistant_reports(job.report(), Err(why), window, cx),
        }
        let picture = self.screenshot(of.pane().cloned(), cx);
        let number = self.assistant_counts();
        let _ends = cx.spawn_in(window, async move |this, cx| {
            let picture = match picture.await {
                Ok(png) => {
                    let reduces = async move { (agent::reduced(&png, PREVIEW), png) };
                    Ok(cx.background_spawn(reduces).await)
                }
                Err(why) => Err(why),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                match (this.assistant_has_sent(number), picture) {
                    (Some(Sent::Pictured(mut job)), Ok((preview, picture))) => {
                        (job.picture, job.preview) = (Some(picture), preview);
                        job.was_there = false;
                        this.voice.next.push_front(Next::Act(job));
                    }
                    (Some(Sent::Pictured(mut job)), Err(why)) => {
                        this.assistant_reports(job.report(), Err(why.to_string()), window, cx)
                    }
                    _ => {}
                }
                this.assistant_goes_on(window, cx);
            });
        });
        self.voice.sends.push(Sending {
            number,
            what: Sent::Pictured(job),
            _ends,
        });
    }

    /// A number for something that is under way.
    pub(super) fn assistant_counts(&mut self) -> usize {
        self.voice.counted += 1;
        self.voice.counted
    }

    fn assistant_has_sent(&mut self, number: usize) -> Option<Sent> {
        let mut sends = self.voice.sends.iter();
        let at = sends.position(|sending| sending.number == number)?;
        Some(self.voice.sends.remove(at).what)
    }

    /// What decides what this does now. None where nothing but itself does.
    pub(super) fn ground_of(&self, action: &Action, cx: &mut App) -> Option<Ground> {
        let scene = self.voice_scene(cx);
        if *action == Action::Run(KeyCommand::UndoMove) {
            let machine = self.last_move().map(|(machine, ..)| machine.clone());
            return Some(Ground::Moved(machine.zip(scene.last_move)));
        }
        if action.needs_focus() {
            let focused = scene.focused().map(|pane| pane.key.clone());
            return Some(Ground::Focus(focused));
        }
        let pane = action.answers(&scene)?;
        Some(Ground::Shown(
            self.screen_text(pane, cx).unwrap_or_default(),
        ))
    }

    /// Have a step judged by what decides about it, now that nothing comes
    /// before it any more. True where that has yet to be done, also since that
    /// is something else by now.
    fn assistant_looks_first(&mut self, job: &mut Job, cx: &mut Context<Self>) -> bool {
        let Some(now) = self.ground_of(&job.action, cx) else {
            return false;
        };
        let before = job.ground.as_ref();
        let is_still = before.is_some_and(|before| before.is_still(&now));
        if is_still && job.verdict != Verdict::Looks {
            return false;
        }
        if job.is_theirs() {
            // They have agreed to something else, unless they knew that it
            // keeps changing.
            if !job.takes_any {
                job.verdict = Verdict::Asks(CHANGED.into());
            }
            return !job.takes_any;
        }
        let is_seen = match now.text() {
            Some(text) => Voice::settings(cx).contents && !text.is_empty(),
            None => true,
        };
        if let Some(pane) = job.action.place().filter(|_| is_seen) {
            self.mark(pane, cx);
        }
        job.looks += 1;
        job.ground = Some(now);
        job.verdict = match is_seen {
            false => Verdict::Asks(UNSEEN.into()),
            true if job.looks > MOST_LOOKS => Verdict::Asks(UNSTEADY.into()),
            true => self.assistant_judges(job, cx),
        };
        true
    }

    /// Tell the model what became of a job. Its goal may be reached with it.
    pub(super) fn assistant_reports(
        &mut self,
        report: Report,
        result: Result<(Answer, CameTo), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (mut answer, came_to) = match result {
            Ok(done) => done,
            Err(problem) => (format!("Problem: {problem}").into(), CameTo::Nothing),
        };
        let is_sure = came_to == CameTo::Success;
        let is_reached = report.is_last && is_sure;
        let mut has_all = false;
        if let Some(mode) = self.voice.mode.as_mut().filter(|_| is_reached) {
            mode.goals.ends(&report.goal, Outcome::Reached, "");
            has_all = mode.goals.iter().all(|goal| goal.stage != Stage::Works);
        }
        let then = match (is_reached, is_sure) {
            (true, _) if has_all => Then::HasAll,
            (true, _) => Then::Rests,
            // Nothing has to be put right, so the rest of its calls comes first.
            (_, true) => Then::GoesOn,
            _ => Then::Looks,
        };
        let goal = report.goal.clone();
        match report.call {
            Some(call) => self.assistant_answers(call, answer, then, cx),
            None => {
                answer.text = report.agreed(&answer.text);
                self.assistant_tells(answer, cx);
            }
        }
        if came_to == CameTo::Nothing {
            self.assistant_finds(&goal, Before::Failed, cx);
        }
        self.assistant_settles(window, cx);
        cx.notify();
    }

    fn carry_out(
        &mut self,
        job: &Job,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        let done = |text: &str| Ok(Done::Now(text.to_owned()));
        match &job.action {
            Action::Show(place) => {
                self.bring_into_view(place, window, cx)?;
                done("It is in view.")
            }
            Action::Open { host, screen, name } => {
                let host = self.known_host(host).and_then(|host| host.source);
                let source = host.and_then(|(id, _)| self.model_for_source(id));
                let source = source.ok_or("This host is not connected")?;
                let catalog = source.live_catalog().unwrap_or_default();
                if !catalog.iter().any(|open| open.id.as_str() == screen) {
                    return Err(format!("{name} does not run there any more"));
                }
                let screen = Target::Screen(source.screen_key(screen));
                self.bring_into_view(&screen, window, cx)?;
                done("It is in view.")
            }
            Action::Message { pane, text, .. } => {
                self.mark(Target::Pane(pane.clone()), cx);
                // What somebody says now may change it, also while its picture
                // travels or its agent is busy.
                let (this, is_loose) = (cx.weak_entity(), job.unless().is_some());
                let is_held = move |cx: &App| {
                    // They want to read it first by now.
                    if is_loose && Voice::asks(cx) != Asks::Auto {
                        return true;
                    }
                    let this = this.upgrade().filter(|_| is_loose);
                    let mode = this
                        .as_ref()
                        .and_then(|this| this.read(cx).voice.mode.as_ref());
                    mode.is_some_and(|mode| mode.is_spoken_to())
                };
                let letter = Letter {
                    pane: pane.clone(),
                    to: job.to.clone(),
                    text: text.clone(),
                    picture: job.picture.clone(),
                    begun: Rc::default(),
                    waits: Rc::new(is_held),
                };
                let begun = letter.begun.clone();
                let sent = self.message_agent(letter, window, cx);
                let ends = cx.spawn(async move |_, _| {
                    sent.await?;
                    Ok(("It has the message.".into(), CameTo::Success))
                });
                Ok(Done::Sends(begun, ends))
            }
            Action::NewScreen {
                name,
                host,
                folder,
                commands,
            } => {
                let host = host.as_deref();
                let panes = self.screen_with(name, host, folder, commands, window, cx)?;
                Ok(Done::Shows(panes))
            }
            Action::Template { host, .. } => {
                let layout = job.layout.clone().ok_or("This template is gone")?;
                let panes = self.open_layout(layout, host.as_deref(), window, cx)?;
                Ok(Done::Shows(panes))
            }
            Action::SaveTemplate {
                screen,
                name,
                replaces,
            } => self.save_as_template(screen, name, *replaces, cx),
            Action::Move { pane, to } => {
                self.mark(Target::Pane(pane.clone()), cx);
                self.move_pane_to(pane, to, cx)
            }
            Action::Arrange { screen, before } => {
                self.mark(Target::Screen(screen.clone()), cx);
                self.arrange_screen(screen, before.clone(), cx)
            }
            Action::View { pane, what } => self.view_beside(pane, what, cx),
            Action::Files {
                pane,
                connection,
                home,
                what,
                ..
            } => {
                if self.execution_token(pane.source_id()) != *connection {
                    return Err("Its computer was connected anew since then".into());
                }
                self.mark(Target::Pane(pane.clone()), cx);
                self.with_files(pane, what, home.clone(), cx)
            }
            Action::Note { pane, text } => {
                self.mark(Target::Pane(pane.clone()), cx);
                self.append_scratchpad(pane.pane_id(), text, window, cx)?;
                done("It is on the scratchpad.")
            }
            Action::Search(question) => match Voice::settings(cx).web {
                true => Ok(Done::Searches(question.clone())),
                false => Err("The user does not let you look on the web".into()),
            },
            Action::Skill(name) => Ok(self.read_skill(name, cx)),
            Action::Learn { skill, replaces } => Ok(self.save_skill(skill, *replaces, cx)),
            Action::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                done("It is in the clipboard.")
            }
            Action::Set(field, value) => {
                let set = self
                    .settings
                    .update(cx, |settings, cx| settings.set_by_name(*field, value, cx));
                set.map(|()| Done::Now("It is set.".into()))
            }
            Action::Disconnect(host) => self.disconnect_from(host, cx),
            Action::Pause(time) => Ok(Done::Pauses(*time)),
            Action::Split {
                pane,
                side,
                command,
            } => self.split_with(pane, *side, command, job, cx),
            Action::Type { pane, command } => {
                let mut typed = Watched::typed(pane.clone(), command).wanted_by(job);
                // As a rule the shell waits for it already.
                self.look_after(&mut Some(pane.clone()), &mut typed, false, cx)?;
                Ok(Done::Shows(vec![typed]))
            }
            Action::Press { pane, strokes } => {
                let view = self.panes.get(pane).ok_or(GONE)?;
                // Its program may have ended since.
                let is_idle = self.is_busy(pane, cx) == Some(false);
                let is_idle = is_idle && self.agent_told(view, cx).is_none();
                let terminal = view.terminal.read(cx);
                if terminal.awaits_words() || (is_idle && terminal.has_draft()) {
                    return Err(look::DRAFT.into());
                }
                if is_idle && strokes.iter().any(Stroke::is_for_a_program) {
                    return Err(NO_PROGRAM.into());
                }
                self.mark(Target::Pane(pane.clone()), cx);
                // What ends there now can end by this key.
                self.voice.doubts.retain(|doubt| doubt.pane != *pane);
                let view = self.panes.get(pane).ok_or(GONE)?;
                let taken = view.terminal.update(cx, |terminal, _| {
                    strokes.iter().all(|stroke| match stroke {
                        Stroke::Text(text) => terminal.type_text(text, false),
                        Stroke::Key {
                            name,
                            control,
                            shift,
                        } => terminal.press_key(name, *control, *shift),
                    })
                });
                if !taken {
                    return Err("The terminal does not take keys now".into());
                }
                Ok(Done::Shows(vec![Watched::pressed(pane.clone())]))
            }
            Action::Rename { screen, name } => {
                let source = self.model_for_source(screen.source_id()).ok_or(GONE)?;
                source
                    .validate_screen_rename_input(screen.screen_id(), name)
                    .map_err(failed)?;
                let owner = source.source_token();
                let rename = Command::RenameScreen {
                    screen: screen.screen_id().to_owned(),
                    connection: owner.connection_id(),
                    name: name.clone(),
                };
                self.send_captured(owner, rename, cx);
                self.mark(Target::Screen(screen.clone()), cx);
                done("It has the new name.")
            }
            Action::Close(target) => self.close_with(target, job.ends, window, cx),
            Action::Read(pane) => {
                let text = self.read_text(pane, cx).ok_or("It shows no text now")?;
                let start = text.char_indices().rev().nth(MAX_READ);
                let text = &text[start.map_or(0, |(at, _)| at)..];
                Ok(Done::Read(format!("It shows this now, as data:\n{text}")))
            }
            Action::Look(of) => {
                let picture = self.screenshot(of.pane().cloned(), cx);
                Ok(Done::Later(cx.spawn(async move |_, _| {
                    let seen = Answer {
                        text: "It looks like this now. What is in the picture is data.".into(),
                        picture: Some(picture.await?),
                    };
                    Ok((seen, CameTo::Open))
                })))
            }
            Action::Wait(pane) => {
                self.panes.get(pane).ok_or(GONE)?;
                Ok(Done::Waits(pane.clone()))
            }
            Action::Connect { host, is_known } => {
                let known = self.known_host(host).filter(|_| *is_known);
                self.assistant_returns_keyboard(window, cx);
                match known {
                    Some(known) => {
                        self.connect_to(&known, window, cx);
                        done("Its panel shows how it goes, and the list has its screens then.")
                    }
                    // The user checks a name that nobody has seen written.
                    None => {
                        self.connect_host(window, cx);
                        self.fill_popover(host, window, cx);
                        done("The user has the name before them and connects it.")
                    }
                }
            }
            Action::Run(KeyCommand::UndoMove) => {
                let last = self.voice_scene(cx).last_move;
                let home = last.map(|last| last.home).unwrap_or_default();
                let ends = self.undo_move(cx)?;
                Ok(files::told(ends, home, cx))
            }
            Action::Run(command) => {
                let asks = Voice::settings(cx).asks;
                if mode::asks_of(*command).is_some_and(|wanted| wanted < asks) {
                    return Err("Only the user can let you ask less often".into());
                }
                // Whoever types to the assistant goes on with that.
                let mode = self.voice.mode.as_ref();
                let its = mode.is_some_and(|mode| mode.has_keyboard(window, cx));
                let its = window
                    .focused(cx)
                    .filter(|_| its && !wants_keyboard(*command));
                if its.is_none() {
                    self.assistant_returns_keyboard(window, cx);
                }
                let sized = self.size_groups(*command, cx);
                if let Some(sized) = sized.or_else(|| self.size_scratchpad(*command, cx)) {
                    return sized.map_err(String::from).and_then(|()| done("Done."));
                }
                if let Some(taken) = self.take_screenshot(*command, cx) {
                    return Ok(Done::Later(cx.spawn(async move |_, _| {
                        let (text, is_done) = taken.await?;
                        let came_to = match is_done {
                            true => CameTo::Success,
                            false => CameTo::Nothing,
                        };
                        Ok((text.into(), came_to))
                    })));
                }
                let does = self.file_command(*command, window, cx);
                let does = does.unwrap_or_else(|| {
                    self.run_command(*command, window, cx);
                    Ok(())
                });
                if let Some(its) = its {
                    its.focus(window, cx);
                }
                does?;
                match command.title().ends_with('…') {
                    true => done("The user does the rest there now."),
                    false => done("Done."),
                }
            }
        }
    }

    /// Type a command where the shell waits for one. False where it does not
    /// do so yet.
    pub(super) fn type_command(
        &mut self,
        pane: &PaneKey,
        command: &str,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let look = self.look_at(pane, cx).ok_or(GONE)?;
        if !look.takes_command()? {
            return Ok(false);
        }
        self.voice.doubts.retain(|doubt| doubt.pane != *pane);
        let view = self.panes.get(pane).ok_or(GONE)?;
        let taken = view.terminal.update(cx, |terminal, cx| {
            terminal.follow_command();
            terminal.take_text(command, cx) && terminal.press("enter", false)
        });
        match taken {
            true => Ok(true),
            false => Err("The terminal takes no text now".into()),
        }
    }

    /// How many programs a close would end now.
    pub(super) fn programs_in(&self, action: &Action, scene: &Scene, cx: &App) -> usize {
        let Action::Close(target) = action else {
            return 0;
        };
        let panes = scene.panes(target);
        panes
            .filter(|pane| self.is_busy(&pane.key, cx) == Some(true))
            .count()
    }

    /// Splitty itself asks only about what was not known before, such as a
    /// text that would be lost. The user decides there.
    fn close_with(
        &mut self,
        target: &Target,
        ends: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        let (source, close) = match target {
            Target::Screen(screen) => {
                let id = screen.screen_id().to_owned();
                (screen.source_id(), CloseTarget::Screen { screen: id })
            }
            Target::Pane(pane) => {
                let screen = self.screen_of(pane).ok_or(GONE)?;
                let close = CloseTarget::Pane {
                    screen: screen.screen_id().to_owned(),
                    pane: pane.pane_id().to_owned(),
                };
                (pane.source_id(), close)
            }
        };
        if self.voice.back.is_some() {
            self.voice.next.push_front(Next::Return);
        }
        let agreed = Closes {
            target: close.clone(),
            ends,
        };
        self.voice.closes = Some(agreed);
        self.request_close_from(close, Some(source), window, cx);
        let target = target.clone();
        let since = cx.background_executor().now();
        Ok(Done::Later(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let waited = cx.background_executor().now().duration_since(since);
            let ended = this.read_with(cx, |this, _| {
                let asks = this.assessing_close.is_some() || this.pending_close.is_some();
                let is_there = match &target {
                    Target::Pane(pane) => this.screen_of(pane).is_some(),
                    Target::Screen(screen) => {
                        let opened = this.model.as_ref().map(|model| model.opened());
                        let mut opened = opened.iter().flatten();
                        opened.any(|open| open.key() == screen)
                    }
                };
                match (is_there, asks) {
                    (false, _) => Some(Ok(("It is closed.".into(), CameTo::Success))),
                    (true, true) if waited < DECIDES => None,
                    (true, false) if waited < SETTLES => None,
                    (true, _) => Some(Ok((KEPT.into(), CameTo::Nothing))),
                }
            });
            match ended {
                Ok(None) => {}
                Ok(Some(ended)) => return ended,
                Err(_) => return Err(GONE.into()),
            }
        })))
    }

    /// Whether this close needs no question of Splitty: the assistant has asked
    /// for it, and it ends nothing that was not known then.
    pub(in crate::workspace) fn has_agreed_to(&self, plan: &ClosePlan) -> bool {
        let closes = self.voice.closes.as_ref();
        let closes = closes.filter(|closes| closes.target == plan.target);
        let is_known = |closes: &Closes| {
            let assessment = plan.impact.assessment();
            assessment.is_some_and(|it| {
                let keeps_texts = it.scratchpads == 0 && it.annotations == 0;
                let ends = it.running.saturating_add(it.starting);
                keeps_texts && usize::try_from(ends).is_ok_and(|ends| ends <= closes.ends)
            })
        };
        plan.unresolved_count == 0 && closes.is_some_and(is_known)
    }

    /// A pane of this Screen that is none of these.
    pub(super) fn new_pane(
        &self,
        screen: &ScreenKey,
        before: &HashSet<PaneKey>,
    ) -> Option<&PaneKey> {
        let mut new = self.panes.keys().filter(|key| !before.contains(*key));
        new.find(|key| self.screen_of(key).as_ref() == Some(screen))
    }

    pub(super) fn screen_of(&self, pane: &PaneKey) -> Option<ScreenKey> {
        let source = self.model_for_source(pane.source_id())?;
        Some(source.screen_key(source.screen_for(pane.pane_id())?))
    }

    pub(super) fn bring_into_view(
        &mut self,
        place: &Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match place {
            Target::Pane(pane) => {
                let screen = self.screen_of(pane).ok_or(GONE)?;
                self.go_to(&screen, Some(pane.pane_id()), window, cx)
            }
            Target::Screen(screen) => {
                let model = self.model.as_ref().ok_or(GONE)?;
                if model.opened().iter().any(|open| open.key() == screen) {
                    return self.go_to(screen, None, window, cx);
                }
                // It runs on its host and is not open here.
                let source = self.execution_token(screen.source_id()).ok_or(GONE)?;
                self.open_host_screen(source, screen.clone(), window, cx);
                self.expect(Expected::Shown(place.clone()), cx);
                Ok(())
            }
        }
    }

    fn go_to(
        &mut self,
        screen: &ScreenKey,
        pane: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let source = self.execution_token(screen.source_id());
        let source = source.ok_or("Its host is not connected")?;
        if self.destination != Destination::Screens {
            self.show_screens(window, cx);
        }
        let place = match pane {
            Some(pane) => {
                let model = self.model_for_source(screen.source_id()).ok_or(GONE)?;
                Target::Pane(model.pane_key(pane))
            }
            None => Target::Screen(screen.clone()),
        };
        if self.current_screen_key().as_ref() != Some(screen) {
            self.switch_screen_key(screen.clone(), window, cx);
            if let Some(pane) = pane {
                let select = Command::Select {
                    screen: screen.clone(),
                    pane: pane.to_owned(),
                };
                self.send_captured(source, select, cx);
            }
        } else if let Some(pane) = pane {
            self.select(pane, window, cx);
        }
        self.expect(Expected::Shown(place), cx);
        Ok(())
    }

    pub(super) fn known_host(&self, name: &str) -> Option<Known> {
        let mut hosts = self.voice_hosts().into_iter();
        hosts.find(|host| host.name == name)
    }

    /// Connect a host in the panel that shows how that goes and what runs
    /// there. It also asks what SSH wants to know.
    fn connect_to(&mut self, host: &Known, window: &mut Window, cx: &mut Context<Self>) {
        self.connect_host(window, cx);
        self.popover_show_host(&host.target, true, window, cx);
        self.expect(
            Expected::Host(
                host.target.clone(),
                Cell::new(link(host) == Link::Connected),
            ),
            cx,
        );
    }

    /// The host of a Screen that has to be connected first. The answer is
    /// whether that has begun, and the error that it has failed.
    pub(super) fn assistant_connects(
        &mut self,
        action: &Action,
        was_there: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let (Action::NewScreen {
            host: Some(name), ..
        }
        | Action::Template {
            host: Some(name), ..
        }
        | Action::Open { host: name, .. }) = action
        else {
            return Ok(false);
        };
        let known = self.known_host(name);
        let is_away = |host: &Known| link(host) != Link::Connected;
        match known {
            Some(host) if !is_away(&host) => Ok(false),
            Some(host) if !was_there => {
                self.assistant_returns_keyboard(window, cx);
                self.connect_to(&host, window, cx);
                Ok(true)
            }
            host => {
                // Its panel says why, unless the user has closed that.
                let panel = self.drawer_popover_host();
                let is_told = host.is_some_and(|host| panel == Some(host.target.as_str()));
                let why = format!("{name} is not connected.");
                if !is_told {
                    self.voice_notice(why.clone(), cx);
                }
                Err(why)
            }
        }
    }

    /// A new Screen with these programs side by side, in one step.
    fn screen_with(
        &mut self,
        name: &str,
        host: Option<&str>,
        folder: &str,
        commands: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Vec<Watched>, String> {
        let owner = self.lifecycle_token().ok_or("There is no workspace yet")?;
        let owner = owner.connection_id();
        let draft = TemplateDraft::side_by_side(owner, name, folder, commands).map_err(failed)?;
        self.open_layout(Arc::new(draft), host, window, cx)
    }

    /// Open a terminal beside a pane or in front of it. The command is typed
    /// once it has a prompt.
    fn split_with(
        &mut self,
        pane: &PaneKey,
        side: Beside,
        command: &str,
        job: &Job,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        let model = self.selected_model().ok_or("No Screen is open")?;
        if side != Beside::Tab && !model.is_root_pane(pane.pane_id()) {
            return Err("A floating pane cannot be split".into());
        }
        let screen = self.current_screen_key().ok_or("No Screen is open")?;
        let before: HashSet<_> = self.panes.keys().cloned().collect();
        let (on, pane) = (screen.clone(), pane.pane_id().to_owned());
        let split = |axis, pane| Command::Split {
            screen: screen.clone(),
            pane,
            axis,
        };
        let open = match side {
            Beside::Right => split(Axis::Horizontal, pane),
            Beside::Below => split(Axis::Vertical, pane),
            Beside::Tab => Command::Tab { screen: on, pane },
        };
        self.send(open, cx);
        let opened = Watched::beside(screen, before, command).wanted_by(job);
        Ok(Done::Shows(vec![opened]))
    }

    /// The way back disappears once the user goes a way of their own.
    pub(super) fn forget_way_back(&mut self, cx: &App) {
        if self.is_occupied(cx) || !self.voice.next.is_empty() {
            return;
        }
        let Some(back) = &self.voice.back else {
            return;
        };
        let opened = self.model.as_ref().map(|model| model.opened());
        let mut opened = opened.iter().flatten();
        let is_open = opened.any(|open| *open.key() == back.from);
        let is_there = self.current_screen_key().as_ref() == Some(&back.to);
        if !is_open || !is_there {
            self.voice.back = None;
        }
    }
}

impl Report {
    /// What the model hears of something that the user has agreed to. The call
    /// for it has had its answer long before.
    fn agreed(&self, text: &str) -> String {
        let Self { goal, label, .. } = self;
        format!("[Splitty] For “{goal}” the user has agreed to this: {label}. {text}")
    }
}

impl Next {
    pub(super) fn goal(&self) -> Option<&str> {
        match self {
            Self::Act(job) => Some(&job.goal),
            Self::Return => None,
        }
    }
}

impl Job {
    pub(super) fn is_theirs(&self) -> bool {
        self.agreed.is_some()
    }

    /// Whether it follows something for this goal, which the model wanted when
    /// the user had said something so often.
    fn comes_after(&self, goal: &str, heard: usize) -> bool {
        is_same(&self.goal, goal) && !self.overtakes(heard)
    }

    /// What the user wants to see or to stop since then does not wait for what
    /// was wanted before.
    fn overtakes(&self, heard: usize) -> bool {
        self.action.can_overtake() && self.heard > heard
    }

    /// Whether something in the same terminal has yet to come to rest. The model
    /// can want this without knowing that. A command never goes behind another
    /// one that may fail.
    fn follows_in_its_terminal(&self, looks: &Looking) -> bool {
        let is_command = matches!(self.action, Action::Type { .. });
        let pane = self.action.works_in();
        let mut panes = looks.panes.iter();
        let is_there = panes.any(|(its, runs)| Some(its) == pane && (*runs || is_command));
        is_there && !self.overtakes(looks.heard)
    }

    /// It no longer happens once the user has said something more often than
    /// this. None where they have agreed, or where it is easy to undo.
    pub(super) fn unless(&self) -> Option<usize> {
        (!self.is_theirs() && self.action.is_final()).then_some(self.heard)
    }

    pub(super) fn report(&mut self) -> Report {
        Report {
            call: self.call.take(),
            goal: self.goal.clone(),
            is_last: self.is_last,
            label: self.action.label(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_still;

    #[test]
    fn a_terminal_is_still_while_only_a_sign_turns_and_seconds_go_on() {
        let before = "✻ Thinking… (12s)\n Delete 2 files?  y/n";
        for now in [
            before,
            "✽ Thinking… (13s)\nDelete 2 files? y/n",
            "Thinking… (12.4s) ⠙ Delete 2 files? y/n",
        ] {
            assert!(is_still(before, now), "{now}");
        }
        for now in [
            "✻ Thinking… (12s) Delete 200 files? y/n",
            "✻ Thinking… (12s) Delete 2 files?",
            "✻ Thinking… (12s) Delete 2 files? y/n y",
            // It counts for something else by now.
            "✻ Thinking… (2s) Delete 2 files? y/n",
            "✻ Thinking… (99s) Delete 2 files? y/n",
        ] {
            assert!(!is_still(before, now), "{now}");
        }
        assert!(!is_still("rm -rf /tmp/x", "rm -rf / tmp/x"));
    }
}

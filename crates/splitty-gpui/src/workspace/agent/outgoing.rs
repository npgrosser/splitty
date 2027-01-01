//! The one way out of the chat. Enter takes the words and pictures of the
//! composer into a message that waits, and nothing can join that any more. It is
//! for the conversation that its user saw, in the process that showed it. The
//! terminal and the host decide when it goes. What speaks against it in the
//! meantime counts for good and brings it back. A message that the user has
//! confirmed elsewhere in the window goes the same way.
use super::*;
use std::ops::ControlFlow::{self, Break, Continue};
use std::time::SystemTime;
use typing::{Left, Refusal, Write};
use worker::{Age, Identity};

/// Nobody expects a message to go out this long after Enter.
const LIMIT: Duration = Duration::from_secs(60);
pub(super) const RECHECK: Duration = Duration::from_millis(50);
const CHANGED: &str = "Not sent. The conversation in the terminal has changed.";
/// That goes on so where the message is in the composer.
const AGAIN: &str = "Check it and press Enter again.";
/// Any reason goes on so where it is not.
const ELSEWHERE: &str = "The message is a draft in its own conversation.";
const UNCLEAR: &str = "Not sent. Splitty cannot tell which conversation this is. \
     Press Enter again if it is the right one.";
const LATE: &str = "Not sent. The terminal was not ready within a minute.";
pub(super) const LEFT: &str = "Not sent. You went to the terminal first.";
const ANOTHER: &str =
    "The conversation in the terminal has changed. Check it before you send this.";

/// Inspecting the terminal after a failed attempt is independent of the
/// user's choice to keep it open. Hiding it does not authorize another send.
pub(super) struct Inspection {
    open: bool,
    notice: Option<SharedString>,
    returned: Option<ReturnedDraft>,
}

/// Evidence for a late history record. No keys, paths or attachments are
/// retained for replay. Only an untouched return can leave the composer.
struct ReturnedDraft {
    entry: Entry,
    earlier: HashSet<String>,
    process: Option<Identity>,
    until: Instant,
    alone: bool,
}

impl Panel {
    pub(super) fn inspect_line(&mut self) {
        self.inspection = Some(Inspection {
            open: !self.live.pinned,
            notice: self.problem.clone(),
            returned: None,
        });
    }

    pub(super) fn inspecting(&self) -> bool {
        self.inspection.as_ref().is_some_and(|i| i.open)
    }

    pub(super) fn toggle_peek(&mut self) {
        if let Some(i) = self.inspection.as_mut().filter(|i| i.open) {
            i.open = false;
        } else {
            self.live.pinned = !self.live.pinned;
        }
    }

    pub(super) fn end_inspection(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.inspection.take() {
            if self.problem == i.notice {
                self.problem = None;
            }
            self.refocus |= i.open;
            cx.notify();
        }
    }

    pub(super) fn draft_changed(&mut self, cx: &mut Context<Self>) {
        if !self.has_words(cx) {
            if let Some(place) = &self.draft_for {
                self.doubtful.remove(place);
            }
            self.end_inspection(cx);
        } else if let Some(draft) = self.inspection.as_mut().and_then(|i| i.returned.as_mut()) {
            draft.alone &= self.draft.read(cx).value().as_ref() == draft.entry.text;
        }
    }

    /// Once the text is back in the editor even a small difference matters.
    /// A peer, an old prompt, or an answer in another session cannot confirm it.
    pub(super) fn confirm_returned(
        &mut self,
        frame: &Frame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.inspection.as_ref().and_then(|i| i.returned.as_ref()) else {
            return;
        };
        if self.draft_for.as_ref() != Some(&draft.entry.session) || frame.process != draft.process {
            self.end_inspection(cx);
            return;
        }
        if cx.background_executor().now() > draft.until {
            if let Some(inspection) = self.inspection.as_mut() {
                inspection.returned = None;
            }
            return;
        }
        if frame.address() != Some(&draft.entry.session)
            || frame.history_read == Some(false)
            || frame.problem.is_some()
        {
            return;
        }
        let sent = timestamp(draft.entry.at.as_deref());
        let own = draft.entry.text.trim().replace('\t', "    ");
        let Some(found) = frame.entries.iter().find(|e| {
            e.session == draft.entry.session
                && !draft.earlier.contains(&e.id)
                && !self.settled.contains(&e.id)
                && chat::prompt(e)
                && timestamp(e.at.as_deref())
                    .zip(sent)
                    .is_none_or(|(at, sent)| at + CLOCKS >= sent)
                && typing::clean(&chat::recorded_input(e))
                    .trim()
                    .replace('\t', "    ")
                    == own
        }) else {
            return;
        };
        self.settled.insert(found.id.clone());
        if draft.alone
            && self.draft_images().is_empty()
            && self.draft.read(cx).value().as_ref() == draft.entry.text
        {
            self.doubtful.remove(&draft.entry.session);
            self.set_draft("".into(), window, cx);
        }
        self.end_inspection(cx);
    }

    /// The first name and the first record can arrive separately.
    /// settle_in and confirm_returned have checked the draft and process.
    pub(super) fn follows_returned(&self) -> bool {
        self.inspection
            .as_ref()
            .is_some_and(|i| i.returned.is_some())
    }
}

/// Somebody elsewhere in the window who waits for what becomes of a message.
pub(super) struct Told {
    /// Hears once whether it got through, or why not.
    pub answer: tokio::sync::oneshot::Sender<Result<(), SharedString>>,
    /// Set once it is being typed. Until then it can still be withdrawn, and
    /// does not begin while it has to wait.
    pub begun: Rc<Cell<bool>>,
    pub waits: voice::Waits,
}

/// Where a message was written.
pub(super) enum Written {
    /// In the composer, to which it returns if it does not get through.
    Here,
    /// By a button, for the CLI itself.
    Command,
    /// In another part of the window, which keeps the words itself. These
    /// pictures go with them.
    Elsewhere(Told, Vec<media::Photo>),
}

/// What a message knows while it waits. Its entry names the conversation.
#[derive(Default)]
pub(super) struct Ticket {
    /// The CLI that showed it.
    process: Option<Identity>,
    /// The first name that this CLI has shown for its new conversation. There
    /// is no second one: what comes under another name is another one.
    name: Option<Address>,
    /// The chat said that nobody can tell which conversation it is.
    unclear: bool,
    /// When its minute began. The first clock stands still while the machine
    /// sleeps, the second one can be set. None while its pictures travel.
    since: Option<(Instant, SystemTime)>,
    /// Its pictures are still here, since its host was away at Enter.
    to_store: bool,
    /// Paths of its pictures on the agent's host.
    images: Vec<String>,
    /// Why it does not go any more.
    refused: Option<SharedString>,
    /// No history will show it.
    command: bool,
    /// It came from the composer.
    written: bool,
    /// Who else wants to know what becomes of it.
    told: Option<Told>,
    /// Nobody can tell whether it has arrived.
    pub doubtful: bool,
    /// What it has left in the terminal over connections that have ended.
    left: Left,
    /// It goes into the terminal right now.
    under_way: bool,
}

#[derive(PartialEq)]
enum Verdict {
    Go,
    Wait,
    Stop(SharedString),
}

fn stop(why: &'static str) -> Verdict {
    Verdict::Stop(why.into())
}

fn clocks(cx: &App) -> (Instant, SystemTime) {
    (cx.background_executor().now(), SystemTime::now())
}

/// The age of a conversation that shows up where this process had a new one.
/// Whatever is missing or speaks against it makes it an earlier one. None
/// while the host still reads its history.
fn age_beside(process: Option<&Identity>, next: &Frame) -> Option<Age> {
    if process.is_none() || next.process.as_ref() != process {
        return Some(Age::Earlier);
    }
    (next.history_read != Some(false)).then(|| next.age.unwrap_or(Age::Earlier))
}

impl Pending {
    pub(super) fn tell(&mut self, result: Result<(), SharedString>) {
        if let Some(told) = self.ticket.told.take() {
            let _ = told.answer.send(result);
        }
    }

    /// Whoever has sent it from elsewhere wants it no longer. What is being
    /// typed goes on to its end.
    fn is_withdrawn(&self) -> bool {
        let told = self.ticket.told.as_ref();
        told.is_some_and(|told| told.answer.is_closed() && !told.begun.get())
    }

    /// Whoever has sent it from elsewhere may yet change it.
    fn is_held(&self, cx: &App) -> bool {
        let told = self.ticket.told.as_ref();
        told.is_some_and(|told| !told.begun.get() && (told.waits)(cx))
    }

    /// Not on its way into the terminal, or not any more.
    pub(super) fn is_here(&self) -> bool {
        self.sent.is_none() && !self.ticket.under_way
    }

    /// The terminal can tell after the return whether it has arrived.
    pub(super) fn is_in_doubt(&self) -> bool {
        self.ticket.left == Left::Enter
    }

    /// Its conversation, by the name that it has got.
    fn own(&self) -> &Address {
        self.ticket.name.as_ref().unwrap_or(&self.entry.session)
    }
}

impl Panel {
    /// What a frame puts on display. A CLI that starts has no conversation
    /// yet, whatever its host takes for one.
    fn place(&self, frame: &Frame) -> Option<Address> {
        match &self.starting {
            Some(starting) => Address::new(starting.cli(), NEW).ok(),
            None => place(frame),
        }
    }

    /// The composer still belongs to a new conversation, while the host reads
    /// the history of the one that has shown up.
    pub(super) fn unsettled(&self) -> bool {
        let place = self.place(&self.frame);
        place.is_some_and(|place| self.draft_for.as_ref() != Some(&place))
    }

    /// What is written for a new conversation takes the name on display, unless
    /// it has one already.
    fn name_new(&mut self, frame: &Frame) {
        let Some(name) = self.place(frame).filter(|name| name.id() != NEW) else {
            return;
        };
        for p in &mut self.pending {
            if p.entry.session.id() == NEW && p.ticket.process == frame.process {
                p.ticket.name.get_or_insert_with(|| name.clone());
            }
        }
    }

    /// A message waits for the terminal, or is about to come back.
    pub(super) fn waiting(&self) -> bool {
        self.pending.iter().any(Pending::is_here)
    }

    /// Enter counts now, although the message may have to wait.
    pub(super) fn takes_enter(&self) -> bool {
        matches!(self.stage(), Stage::Chat | Stage::Starting)
            && !self.checking()
            && self.subagent().is_none()
            && self.deaf().is_none()
    }

    fn has_words(&self, cx: &App) -> bool {
        !self.draft.read(cx).value().trim().is_empty() || !self.draft_images().is_empty()
    }

    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Words that are still on their way are part of the message.
        match self.dictated(cx) {
            Some((id, _)) => self.send_dictated(id, window, cx),
            None => self.send_draft(window, cx),
        }
    }

    pub(super) fn send_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The next key may already belong to a dialog on the host. Leave
        // the words in the composer, with no pending submission.
        if self.live.opening.is_some() {
            return;
        }
        let place = self.draft_for.clone().filter(|_| self.has_words(cx));
        let Some(place) = place.filter(|_| !self.media.busy()) else {
            return;
        };
        if self.native_draft(cx) && !self.draft_images().is_empty() {
            return;
        }
        // A message that came back can have joined a newer draft.
        let large = self.too_many_images().then_some(media::TOO_LARGE);
        let shut = (!self.takes_enter()).then(|| {
            let closed = Refusal::NotReady.message().into();
            self.deaf().unwrap_or(closed)
        });
        let problem = large.map(Into::into).or(shut);
        if problem.is_some() {
            self.problem = problem;
            return cx.notify();
        }
        self.arrange_images(window, cx);
        let text = typing::clean(&self.draft.read(cx).value());
        self.draft.update(cx, |s, cx| s.set_value("", window, cx));
        self.carried = None;
        self.deliver(place, text, Written::Here, window, cx);
    }

    /// Type a command as if the user had entered it in the terminal.
    pub(super) fn run(&mut self, command: String, window: &mut Window, cx: &mut Context<Self>) {
        let free = self.stage() == Stage::Chat && !self.busy();
        if let Some(place) = self.draft_for.clone().filter(|_| free) {
            self.settings.open = false;
            self.deliver(place, command, Written::Command, window, cx);
        }
    }

    /// `place` is what the composer belongs to.
    pub(super) fn deliver(
        &mut self,
        place: Address,
        text: String,
        origin: Written,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_inspection(cx);
        let cli = self.cli().unwrap_or_default().to_owned();
        let id = Uuid::new_v4().to_string();
        let written = matches!(origin, Written::Here);
        let command = matches!(origin, Written::Command) || self.is_command(&text);
        let (told, photos) = match origin {
            Written::Elsewhere(told, photos) => {
                self.media.goes(&place, &id, &photos);
                (Some(told), photos)
            }
            Written::Here => (None, self.media.submitted(&place, &id)),
            Written::Command => (None, Vec::new()),
        };
        // The window that sends it is busy with that now.
        let to_store = !photos.is_empty() && (!self.is_live() || told.is_some());
        let travels = !photos.is_empty() && !to_store;
        let ticket = Ticket {
            process: match place.id() {
                NEW => self.new_in.clone(),
                _ => self.frame.process.clone(),
            },
            unclear: !self.checks() && self.unclear(),
            since: (!travels).then(|| clocks(cx)),
            to_store,
            command,
            written,
            told,
            doubtful: written && self.doubtful.remove(&place),
            ..Ticket::default()
        };
        if travels {
            self.store(&id, &photos, cx);
        }
        let author = agentctl_protocol::Author::new(AuthorKind::Human, true);
        let mut entry = Entry::new(&id, place, author, text);
        entry.at = OffsetDateTime::now_utc().format(&Rfc3339).ok();
        entry.role = Some(ConversationRole::User);
        // One that has gone out makes room.
        let old = self.pending.iter().position(|p| p.sent.is_some());
        if let Some(old) = old.filter(|_| self.pending.len() >= 32) {
            self.pending.remove(old);
        }
        self.pending.push(Pending {
            entry,
            ticket,
            text: None,
            earlier: HashSet::new(),
            sent: None,
            unconfirmed: false,
            photos,
        });
        // The name on display counts from now on.
        self.review();
        self.command_only = false;
        self.prompts = false;
        self.searching = false;
        self.anchor = None;
        self.problem = None;
        self.scroll.scroll_to_bottom();
        cx.notify();
        let terminal = self.live.terminal.downgrade();
        cx.spawn_in(window, async move |this, cx| loop {
            let next = this.update_in(cx, |this, window, cx| this.next(&id, &cli, window, cx));
            let Ok(Continue(writes)) = next else {
                return;
            };
            if let Some((writes, left)) = writes {
                let recorded = typing::recorded(&writes);
                let may = |begins: bool, cx: &mut App| {
                    let text = begins.then_some(recorded.as_str());
                    let may = this.update(cx, |this, cx| this.may_type(&id, text, cx));
                    may.unwrap_or(false)
                };
                let result = typing::deliver(&terminal, &cli, &writes, left, &may, cx).await;
                let over =
                    this.update_in(cx, |this, window, cx| this.typed(&id, result, window, cx));
                if over.unwrap_or(true) {
                    return;
                }
            }
            cx.background_executor().timer(RECHECK).await;
        })
        .detach();
    }

    /// The pictures of a message set out for the agent's host.
    fn store(&self, id: &str, photos: &[media::Photo], cx: &mut Context<Self>) {
        let (id, stored) = (id.to_owned(), self.store_images(photos, cx));
        cx.spawn(async move |this, cx| {
            let stored = stored.await;
            let _ = this.update(cx, |this, cx| this.stored(&id, stored, cx));
        })
        .detach();
    }

    /// The pictures of a message are on the agent's host, or it ends here.
    fn stored(
        &mut self,
        id: &str,
        stored: Result<Vec<String>, SharedString>,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.pending.iter().position(|p| p.entry.id == id) else {
            return;
        };
        // Those behind it had to wait for them as well.
        for (i, p) in self.pending[at..].iter_mut().enumerate() {
            if i == 0 || p.ticket.since.is_some() {
                p.ticket.since = Some(clocks(cx));
            }
        }
        let p = &mut self.pending[at];
        match stored {
            Ok(images) => {
                self.media.stored(id, &p.entry.text, &images);
                p.ticket.images = images;
            }
            Err(problem) => {
                p.ticket.refused.get_or_insert(problem);
            }
        }
    }

    /// What to type for this message now, and what it has left already, or
    /// nothing yet. Break once it is not here any more.
    fn next(
        &mut self,
        id: &str,
        cli: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ControlFlow<(), Option<(Vec<Write>, Left)>> {
        if self.unsettled() {
            self.settle(window, cx);
        }
        let Some(at) = self.pending.iter().position(|p| p.entry.id == id) else {
            return Break(());
        };
        if self.pending[at].is_withdrawn() && !self.pending[at].is_in_doubt() {
            self.pending.remove(at);
            cx.notify();
            return Break(());
        }
        let first = self.pending[..at].iter().all(|p| p.sent.is_some());
        if !first || self.sending || self.settings.applying {
            return Continue(None);
        }
        let p = &self.pending[at];
        match self.verdict(p, cx) {
            Verdict::Wait => Continue(None),
            Verdict::Go if p.ticket.to_store => {
                self.store(id, &p.photos, cx);
                let ticket = &mut self.pending[at].ticket;
                (ticket.to_store, ticket.since) = (false, None);
                Continue(None)
            }
            Verdict::Go => {
                let writes = typing::plan(cli, &p.entry.text, &p.ticket.images);
                let left = p.ticket.left;
                self.sending = true;
                cx.notify();
                Continue(Some((writes, left)))
            }
            Verdict::Stop(why) => {
                // That it may have arrived is more important.
                let why = match p.is_in_doubt() {
                    true => Refusal::Lost(Left::Enter).message().into(),
                    false => why,
                };
                self.bring_back(at, Some(why), window, cx);
                Break(())
            }
        }
    }

    /// Asked in the same update as every key, until the message begins, which
    /// the history will show as `text`.
    fn may_type(&mut self, id: &str, text: Option<&str>, cx: &mut Context<Self>) -> bool {
        let at = self.pending.iter().position(|p| p.entry.id == id);
        let goes = |at: &usize| {
            let p = &self.pending[*at];
            !p.is_withdrawn() && self.verdict(p, cx) == Verdict::Go
        };
        let Some(at) = at.filter(goes) else {
            return false;
        };
        if let Some(text) = text {
            let p = &mut self.pending[at];
            p.ticket.under_way = true;
            if let Some(told) = &p.ticket.told {
                told.begun.set(true);
            }
            p.earlier = self.frame.entries.iter().map(|e| e.id.clone()).collect();
            p.text = Some(text.to_owned());
        }
        true
    }

    /// Whether a message may go into the terminal now.
    fn verdict(&self, p: &Pending, cx: &Context<Self>) -> Verdict {
        if let Some(why) = &p.ticket.refused {
            return Verdict::Stop(why.clone());
        }
        let Some((awake, at)) = p.ticket.since else {
            return Verdict::Wait;
        };
        let waited = cx.background_executor().now().duration_since(awake);
        // Without its terminal no chat is in a pane.
        if !self.in_pane(cx) {
            stop(LEFT)
        } else if waited >= LIMIT || at.elapsed().is_ok_and(|waited| waited >= LIMIT) {
            stop(LATE)
        } else {
            match self.shows(p) {
                Verdict::Go if self.is_silent(cx) || self.live.opening.is_some() => Verdict::Wait,
                Verdict::Go if p.is_held(cx) => Verdict::Wait,
                verdict => verdict,
            }
        }
    }

    /// Whether the terminal shows what this message is for.
    fn shows(&self, p: &Pending) -> Verdict {
        match self.stage() {
            Stage::Looking | Stage::Starting => return Verdict::Wait,
            // After a question or a list of sessions it is up to the user.
            Stage::Dialog | Stage::List => return stop(Refusal::NotReady.message()),
            Stage::Nothing | Stage::Chat => {}
        }
        if !self.frame.ready {
            return Verdict::Wait;
        }
        let shown = place(&self.frame);
        let other = shown.as_ref() != Some(p.own());
        // This much is certain, also while the chat still checks the terminal.
        if self.frame.shown == Some(Shown::List) {
            return stop(Refusal::NotReady.message());
        } else if self.frame.process != p.ticket.process
            || (other && shown.is_some_and(|shown| shown.id() != NEW))
        {
            return stop(CHANGED);
        }
        // The title of a terminal can come a moment after its agent.
        let title = self.unknown() && !self.given_up() && (p.ticket.unclear || !self.answered);
        if self.checks() || title {
            return Verdict::Wait;
        }
        // The host still reads the history behind this name.
        let open = *p.own() != p.entry.session;
        match (self.unknown(), p.ticket.unclear) {
            _ if other || (open && !self.unsettled()) => stop(CHANGED),
            (true, false) => stop(UNCLEAR),
            (false, true) => stop(CHANGED),
            _ if open || self.frame.history_read == Some(false) => Verdict::Wait,
            _ => Verdict::Go,
        }
    }

    /// The terminal keeps this message waiting.
    pub(super) fn held_up(&self, p: &Pending, cx: &App) -> bool {
        p.is_here() && (self.is_silent(cx) || self.shows(p) == Verdict::Wait)
    }

    /// Whether this conversation shows the message, also while a new one is
    /// about to get this name, or where nobody can tell whether it has.
    pub(super) fn in_sight(&self, p: &Pending, here: &Address, cx: &App) -> bool {
        let written_for = &p.entry.session;
        let own = written_for == here || self.draft_for.as_ref() == Some(written_for);
        let open =
            !p.is_here() && self.frame.age.is_none() && self.frame.process == p.ticket.process;
        // Commands leave nothing behind, but one that has to wait does.
        let stays = !p.ticket.command || self.held_up(p, cx);
        stays && (own || (written_for.id() == NEW && open))
    }

    /// What speaks against a message now does so for good.
    pub(super) fn review(&mut self) {
        self.name_new(&self.frame.clone());
        for at in 0..self.pending.len() {
            let p = &self.pending[at];
            if let (true, Verdict::Stop(why)) = (p.is_here(), self.shows(p)) {
                self.pending[at].ticket.refused.get_or_insert(why);
            }
        }
    }

    /// No message that waits goes out any more.
    pub(super) fn refuse(&mut self, why: impl Into<SharedString>) {
        let why = why.into();
        for p in self.pending.iter_mut().filter(|p| p.is_here()) {
            p.ticket.refused.get_or_insert_with(|| why.clone());
        }
    }

    /// The line in the terminal is free again. A dialog that opened meanwhile
    /// counts from now on.
    pub(super) fn line_is_free(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.stage();
        self.sending = false;
        self.moved(before, window, cx);
        self.scan_soon(cx);
        cx.notify();
    }

    /// Whether that was all for this message.
    fn typed(
        &mut self,
        id: &str,
        result: Result<(), Refusal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.line_is_free(window, cx);
        let Some(at) = self.pending.iter().position(|p| p.entry.id == id) else {
            // Its record was faster.
            return true;
        };
        match result {
            Err(Refusal::Early) => return false,
            Err(Refusal::Lost(left)) => {
                let ticket = &mut self.pending[at].ticket;
                ticket.left = ticket.left.max(left);
                ticket.under_way = false;
                if let Some(told) = &ticket.told {
                    told.begun.set(ticket.left != Left::Nothing);
                }
                return false;
            }
            Ok(()) if self.pending[at].ticket.command => {
                self.pending.remove(at).tell(Ok(()));
            }
            Ok(()) => {
                let sent = Instant::now();
                self.pending[at].tell(Ok(()));
                self.pending[at].sent = Some(sent);
                self.expire(id.to_owned(), sent, cx);
                // The history can have had it for longer than the chat knows.
                self.confirm(&self.frame.clone());
            }
            Err(refusal) => {
                let alone = at + 1 == self.pending.len() && !self.has_words(cx);
                let p = &mut self.pending[at];
                p.ticket.doubtful |= matches!(refusal, Refusal::Unsent | Refusal::Unconfirmed);
                // That it may have arrived is more important.
                let why = match p.is_in_doubt() {
                    true => Refusal::Lost(Left::Enter),
                    false => refusal,
                };
                let returned =
                    (p.ticket.written && !p.ticket.command && p.ticket.doubtful).then(|| {
                        ReturnedDraft {
                            entry: p.entry.clone(),
                            earlier: std::mem::take(&mut p.earlier),
                            process: p.ticket.process.clone(),
                            until: cx.background_executor().now() + CONFIRMED,
                            alone: alone && refusal == Refusal::Unconfirmed && p.photos.is_empty(),
                        }
                    });
                self.bring_back(at, Some(why.message().into()), window, cx);
                // A send may finish after a switch. Leave the notice
                // about the other draft, without opening this terminal.
                if returned.as_ref().is_some_and(|draft| {
                    self.draft_for.as_ref() != Some(&draft.entry.session)
                        || self.frame.process != draft.process
                }) {
                    return true;
                }
                self.inspect_line();
                if let Some(i) = self.inspection.as_mut() {
                    i.returned = returned;
                }
                self.confirm_returned(&self.frame.clone(), window, cx);
            }
        }
        true
    }

    /// What the composer holds: its words, and the keys of its pictures.
    fn held(&self, cx: &App) -> (SharedString, Vec<String>) {
        let pictures = self.draft_images().into_iter();
        let keys = pictures
            .map(|(_, photo)| photo.preview.key.clone())
            .collect();
        (self.draft.read(cx).value(), keys)
    }

    /// This message and those behind it are drafts again. The composer takes
    /// those of the conversation on display, and others only while it is empty.
    /// The rest goes in front of the draft of its own conversation.
    pub(super) fn bring_back(
        &mut self,
        at: usize,
        why: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut elsewhere = false;
        let mut back = self.pending.split_off(at);
        for p in &mut back {
            p.tell(Err(why.clone().unwrap_or_else(|| LEFT.into())));
        }
        back.reverse();
        // The composer is for those of the conversation on display first.
        back.sort_by_key(|p| self.draft_for.as_ref() != Some(p.own()));
        for p in back.into_iter().filter(|p| p.ticket.written) {
            let own = p.own().clone();
            let here = self.draft_for.as_ref() == Some(&own);
            let held = Some((own.clone(), self.held(cx)));
            let alone = !self.has_words(cx) || self.carried == held;
            // In a new one there may be nothing to go back to.
            let away = !here && !alone && p.entry.session.id() != NEW;
            let doubtful = p.ticket.doubtful || p.ticket.left != Left::Nothing;
            let place = away.then(|| own.clone());
            self.give_back(place, p.entry.text, p.photos, doubtful, window, cx);
            if !here && !away {
                self.carried = alone.then(|| (own, self.held(cx)));
            }
            elsewhere |= away;
        }
        let then = match why.as_deref() {
            _ if elsewhere => Some(ELSEWHERE),
            Some(CHANGED) => Some(AGAIN),
            _ => None,
        };
        let notice = why.as_deref().into_iter().chain(then).collect::<Vec<_>>();
        if !notice.is_empty() {
            self.problem = Some(notice.join(" ").into());
        }
        cx.notify();
    }

    /// Return a message to its draft. Words written meanwhile follow it.
    pub(super) fn give_back(
        &mut self,
        place: Option<Address>,
        text: String,
        photos: Vec<media::Photo>,
        doubtful: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = match place.or_else(|| self.draft_for.clone()) {
            // The conversation may have received its address meanwhile.
            Some(place) if place.id() == NEW => self.draft_for.clone().unwrap_or(place),
            Some(place) => place,
            None => return,
        };
        let shown = self.draft_for.as_ref() == Some(&place);
        let newer = if shown {
            self.draft.read(cx).value()
        } else {
            self.drafts.remove(&place).unwrap_or_default()
        };
        // Its pictures come first again.
        let newer = self.media.settle(&place, &newer);
        let back = photos.len();
        let newer = media::renumber(&newer, self.media.count(&place), |n| Some(n + back));
        let draft = self.join(&text, &newer);
        self.media.restore(&place, photos);
        if shown {
            self.set_draft(draft, window, cx);
        } else {
            self.drafts.insert(place.clone(), draft);
        }
        if doubtful {
            self.doubtful.insert(place);
        }
    }

    /// The composer follows also where no frame tells it to, as at the end of
    /// a start.
    pub(super) fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = self.frame.clone();
        let notice = self.settle_in(&frame, window, cx);
        if notice.is_some() && notice != self.problem {
            self.problem = notice;
            cx.notify();
        }
    }

    /// The composer follows the conversation on display. The answer is what
    /// its user has to know about that. It types nothing.
    pub(super) fn settle_in(
        &mut self,
        next: &Frame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SharedString> {
        self.name_new(next);
        // The host may still find another one. A start is known anyway.
        if !next.ready && self.starting.is_none() && self.draft_for.is_some() {
            return None;
        }
        // Words that go along are as unsent as before.
        let unsent = self.problem.clone().filter(|p| p.starts_with(CHANGED));
        let Some(place) = self.place(next) else {
            return unsent;
        };
        let process = self.new_in.clone();
        if place.id() == NEW {
            self.new_in.clone_from(&next.process);
        }
        if self.draft_for.as_ref() == Some(&place) {
            return unsent;
        }
        // Words that went along are back with their own first, unless they are
        // other ones by now.
        if let Some((own, held)) = self.carried.take() {
            if held == self.held(cx) {
                self.carry(&own, window, cx);
            }
        }
        let old = match self.draft_for.clone() {
            Some(old) if old != place => old,
            Some(_) => return unsent,
            None => {
                self.select_draft(&place, window, cx);
                return None;
            }
        };
        let words = self.has_words(cx);
        let own = |p: &Pending| p.entry.session == old && *p.own() == place;
        let under_way = self.pending.iter().any(own);
        let new = old.id() == NEW && place.id() != NEW && (words || under_way);
        // Words have one name as well, once one was on display.
        let before = self.place(&self.frame);
        let first = before.is_none_or(|before| before.id() == NEW || before == place);
        // Without its history nobody knows whether it is the same one.
        let age = if new && first {
            age_beside(process.as_ref(), next)?
        } else {
            Age::Earlier
        };
        if age != Age::Earlier {
            if let Some(returned) = self.inspection.as_mut().and_then(|i| i.returned.as_mut()) {
                if returned.entry.session == old && returned.process == next.process {
                    returned.entry.session = place.clone();
                }
            }
            for p in self.pending.iter_mut().filter(|p| own(p)) {
                p.entry.session = place.clone();
                // One that waits is for a conversation in which nobody has said
                // anything.
                if age != Age::Blank && p.is_here() {
                    p.ticket.refused.get_or_insert(CHANGED.into());
                }
            }
            self.media.rename(&old, &place);
            self.carry(&place, window, cx);
            return unsent;
        }
        // A subagent takes no message.
        if words && new && !next.selected().is_some_and(worker::is_subagent) {
            // Beside others they stay where they are now.
            let joins = self.drafts.contains_key(&place) || self.media.count(&place) > 0;
            self.carry(&place, window, cx);
            self.carried = (!joins).then(|| (old, self.held(cx)));
            return unsent.or(Some(ANOTHER.into()));
        }
        self.select_draft(&place, window, cx);
        None
    }

    /// What the composer holds goes along to this conversation, behind what
    /// was written there before.
    fn carry(&mut self, place: &Address, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = self.draft_for.replace(place.clone()) else {
            return;
        };
        let before = self.media.count(place);
        if before > 0 || self.drafts.contains_key(place) {
            let text = self.media.settle(&old, &self.draft.read(cx).value());
            let own = self.media.count(&old);
            self.media.carry(&old, place);
            let text = media::renumber(&text, own, |n| Some(n + before));
            self.set_draft(text.into(), window, cx);
        } else {
            // It stays as it is, with what undo and the clipboard know.
            self.media.carry(&old, place);
        }
        if self.doubtful.remove(&old) {
            self.doubtful.insert(place.clone());
        }
        if let Some(older) = self.drafts.remove(place) {
            let draft = self.join(&older, &self.draft.read(cx).value());
            self.set_draft(draft, window, cx);
        }
    }

    /// The connection ends when the first message has left this behind.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn loses(&mut self, left: Left, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.pending[0].entry.id.clone();
        self.typed(&id, Err(Refusal::Lost(left)), window, cx);
    }

    /// The machine slept for this long.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn fixture_slept(&mut self, long: Duration) {
        for p in &mut self.pending {
            if let Some((_, at)) = &mut p.ticket.since {
                *at -= long;
            }
        }
    }
}

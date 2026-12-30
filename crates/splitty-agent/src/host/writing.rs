//! Text of answers that the history does not have yet, in memory only. Claude
//! Code hands it over through a plugin (`claude`), whatever is in sight. The
//! other CLIs are followed by their adapter while a chat shows the session.
use super::*;
use crate::recorded::settle;
use libagentctl::{LiveStep, LiveText};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, PoisonError, Weak},
};
use tokio::time::Instant;

pub(crate) mod claude;

/// A longer message goes on when it is complete.
const MAX_TEXT: usize = 256 * 1024;
const MAX_PIECES: usize = 10_000;
/// Pieces of a message can arrive after the next message has begun.
const MAX_MESSAGES: usize = 8;
/// Those of a chat come on top, also while it rests. The open chats limit
/// their number.
const MAX_SESSIONS: usize = 64;
/// Between two updates of a view.
const PACE: Duration = Duration::from_millis(100);
/// Before an adapter that has ended is asked again.
const RETRY: Duration = Duration::from_secs(5);

fn now() -> i64 {
    milliseconds(OffsetDateTime::now_utc())
}

fn milliseconds(at: OffsetDateTime) -> i64 {
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or_default()
}

#[derive(Serialize, Deserialize, Clone)]
struct Message {
    id: String,
    /// The ID that the entries of its turn have in the history.
    turn: Option<String>,
    /// Its place among the messages of the session, whenever a piece arrives.
    order: u64,
    /// By position. The pieces of Claude Code can arrive in any order.
    pieces: BTreeMap<u64, String>,
    size: usize,
    /// Something did not fit. What follows would leave a hole.
    full: bool,
    ended: bool,
    /// When the text last advanced, in milliseconds of the wall clock.
    last: i64,
    #[serde(skip)]
    replay: Replay,
}

#[derive(Clone, Copy, Default)]
enum Replay {
    #[default]
    Live,
    /// Kept for comparison until this item appears on the new Codex stream.
    Retained,
    /// Bytes of the retained text seen again so far.
    Matching(usize),
}

impl Message {
    fn new(id: &str, turn: Option<&str>, order: u64) -> Self {
        Self {
            id: id.to_owned(),
            turn: turn.map(str::to_owned),
            order,
            pieces: BTreeMap::new(),
            size: 0,
            full: false,
            ended: false,
            last: now(),
            replay: Replay::Live,
        }
    }

    fn retained(&self) -> bool {
        matches!(self.replay, Replay::Retained)
    }

    /// A rejoined Codex stream can start with the answer we kept while
    /// the chat rested. Receiving its prefix again says nothing about when
    /// it was written. Only new text may advance its time against history.
    fn resume_codex(&mut self, step: &LiveText) -> bool {
        let LiveStep::Began(prefix) = &step.step else {
            return false;
        };
        if self.turn != step.turn || self.full || self.pieces.len() != 1 {
            return false;
        }
        match self.pieces.first_key_value() {
            Some((0, known)) if known.starts_with(prefix) => {}
            // We joined late last time. Filling in the missing beginning
            // of the same item does not make its last words any newer.
            Some((1, tail))
                if !tail.is_empty() && prefix.len() <= MAX_TEXT && prefix.ends_with(tail) =>
            {
                self.pieces.clear();
                self.pieces.insert(0, prefix.clone());
                self.size = prefix.len();
            }
            _ => return false,
        }
        self.ended = false;
        self.replay = Replay::Matching(prefix.len());
        true
    }

    fn fits(&mut self, text: &str) -> bool {
        self.last = now();
        self.full |= self.size + text.len() > MAX_TEXT || self.pieces.len() >= MAX_PIECES;
        if !self.full {
            self.size += text.len();
        }
        !self.full
    }

    fn piece(&mut self, position: u64, text: String) {
        if !self.pieces.contains_key(&position) && self.fits(&text) {
            self.pieces.insert(position, text);
        }
    }

    /// What an adapter sends is in order. Without a beginning it leaves a gap.
    fn append(&mut self, text: String) {
        if let (Replay::Matching(offset), Some(known)) = (self.replay, self.pieces.get_mut(&0)) {
            if known[offset..].starts_with(&text) {
                self.replay = Replay::Matching(offset + text.len());
                return;
            }
            // This piece extends or corrects the retained answer. The
            // stream is authoritative from the first different piece.
            known.truncate(offset);
            self.size = offset;
            self.replay = Replay::Live;
        }
        if self.pieces.is_empty() {
            self.piece(1, text);
        } else if self.fits(&text) {
            if let Some(mut last) = self.pieces.last_entry() {
                last.get_mut().push_str(&text);
            }
        }
    }

    /// The text up to the first gap, and whether its beginning is missing.
    fn text(&self) -> (String, bool) {
        let start = self.pieces.keys().next().copied().unwrap_or(0);
        let known = (start..).zip(&self.pieces);
        let known = known.take_while(|(expected, (position, _))| expected == *position);
        (known.map(|(_, (_, text))| &**text).collect(), start > 0)
    }

    /// What `entries` lack of it. None means a record or a later turn
    /// superseded the message. An empty suffix can still grow another block.
    fn remaining<'a>(&self, entries: &[Entry], text: &'a str, cut: bool) -> Option<&'a str> {
        // Most CLIs give the entry the same ID.
        if entries.iter().any(|entry| entry.id == self.id) {
            return None;
        }
        let mut left = text;
        if let Some(turn) = self.turn.as_deref() {
            let of = |entry: &Entry| entry.turn_id.as_deref().map(|of| of == turn);
            // An entry without a turn belongs to the one before it.
            let start = entries.iter().rposition(|entry| of(entry) == Some(false));
            let (others, own) = entries.split_at(start.map_or(0, |last| last + 1));
            let recorded = others.last().and_then(|entry| entry.at.as_deref());
            let recorded = recorded.and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok());
            // The history has gone on to another turn. It has what is left of
            // this message, or will never have it.
            if others.iter().any(|entry| of(entry) == Some(true)) {
                return None;
            }
            // A single Codex turn can outgrow the service's recent page
            // during a break in observation. Its later replies have a
            // completion time on this host. A prompt sent while the agent
            // writes, or an earlier reply with the same words, proves nothing.
            let reply = own.iter().rev().find(|entry| {
                entry.session.backend() == "codex"
                    && of(entry) == Some(true)
                    && entry.role == Some(ConversationRole::Assistant)
            });
            let reply = reply.and_then(|entry| entry.at.as_deref());
            let reply = reply.and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok());
            if recorded.is_some_and(|at| milliseconds(at) > self.last)
                || reply
                    .is_some_and(|at| milliseconds(at) > self.last.saturating_add(ROUNDING * 1000))
            {
                // A timestamp alone can be ahead of the live source. It can
                // hide the text for this read, never retire the identity.
                return Some("");
            }
            // Claude Code records each block of text under an ID of its own.
            let own = own.iter().filter(|entry| !entry.is_user_input());
            let own = own.filter(|entry| entry.session.backend() == "claude");
            let own = own.map(|entry| &*entry.text).collect::<Vec<_>>();
            left = settle(left, &own, cut).0;
            // An empty suffix can grow until the final hook and every
            // earlier piece have arrived. Once complete, do not resurrect
            // the text on a shorter page in the same turn.
            if self.ended
                && !self.full
                && left.trim().is_empty()
                && self
                    .pieces
                    .keys()
                    .copied()
                    .zip(0..)
                    .all(|(index, expected)| index == expected)
            {
                return None;
            }
        }
        Some(left)
    }
}

/// The records come in the order of the messages, but Claude Code writes those
/// around a tool only after it, when the next message can have begun. As soon as
/// the history has something of a message, every earlier one is over.
fn unrecorded(
    messages: &[Message],
    entries: &[Entry],
    retired: &mut VecDeque<String>,
) -> Vec<Writing> {
    let mut missing = Vec::new();
    for (at, message) in messages.iter().enumerate().rev() {
        if message.retained() || retired.contains(&message.id) {
            // After a source restart, this old step can follow a newer
            // message that was absent when the old one was retired.
            continue;
        }
        let (text, cut) = message.text();
        if text.trim().is_empty() {
            continue;
        }
        let Some(left) = message.remaining(entries, &text, cut) else {
            // The page can roll past this record before the adapter starts
            // another message. Remember the IDs, also across a source restart.
            for old in &messages[..=at] {
                if !retired.contains(&old.id) {
                    if retired.len() == MAX_MESSAGES {
                        retired.pop_front();
                    }
                    retired.push_back(old.id.clone());
                }
            }
            break;
        };
        if left.trim().is_empty() {
            break;
        }
        let whole = left.len() == text.len();
        missing.push(Writing {
            id: message.id.clone(),
            text: if whole { text } else { left.to_owned() },
            cut: cut && whole,
        });
        if !whole {
            break;
        }
    }
    missing.reverse();
    missing
}

/// Where a message has come to stand.
fn insert(messages: &mut Vec<Message>, message: Message) -> usize {
    let index = messages.partition_point(|earlier| earlier.order <= message.order);
    messages.insert(index, message);
    index
}

/// The message with this ID, known or new.
fn message<'a>(
    messages: &'a mut Vec<Message>,
    id: &str,
    turn: Option<&str>,
    order: Option<u64>,
) -> &'a mut Message {
    let known = messages.iter().position(|message| message.id == id);
    let index = known.unwrap_or_else(|| {
        // The stream of an adapter is in order.
        let last = messages.last().map_or(0, |message| message.order);
        insert(messages, Message::new(id, turn, order.unwrap_or(last)))
    });
    &mut messages[index]
}

/// Follows a session through its adapter until the last chat of it is closed.
struct Source(tokio::task::JoinHandle<()>);
impl Drop for Source {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Default)]
pub(super) struct Store {
    sessions: Mutex<HashMap<Address, watch::Sender<Vec<Message>>>>,
    sources: Mutex<HashMap<Address, Weak<Source>>>,
}

/// Of a session, for its hooks and its chats. Without a chat only Claude Code
/// goes on to report.
fn messages<'a>(
    sessions: &'a mut HashMap<Address, watch::Sender<Vec<Message>>>,
    session: &Address,
) -> &'a watch::Sender<Vec<Message>> {
    sessions.retain(|address, messages| {
        let reported = address.backend() == "claude" && !messages.borrow().is_empty();
        address == session || reported || messages.receiver_count() > 0
    });
    if !sessions.contains_key(session) && sessions.len() >= MAX_SESSIONS {
        let idle = sessions.iter().filter(|(_, s)| s.receiver_count() == 0);
        let oldest = idle.min_by_key(|(_, s)| s.borrow().last().map(|m| m.last));
        if let Some(oldest) = oldest.map(|(address, _)| address.clone()) {
            sessions.remove(&oldest);
        }
    }
    sessions.entry(session.clone()).or_default()
}

impl Store {
    fn change(&self, session: &Address, change: impl FnOnce(&mut Vec<Message>)) {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        messages(&mut sessions, session).send_modify(|messages| {
            change(messages);
            while messages.len() > MAX_MESSAGES {
                let oldest = messages.iter().position(Message::retained).unwrap_or(0);
                messages.remove(oldest);
            }
        });
    }

    fn message(
        &self,
        session: &Address,
        id: &str,
        turn: Option<&str>,
        order: Option<u64>,
        change: impl FnOnce(&mut Message),
    ) {
        self.change(session, |messages| {
            change(message(messages, id, turn, order));
        });
    }

    /// Each Codex item can reappear with its own prefix. Keep the previous
    /// items in their original order, out of sight until they reappear.
    fn step(&self, session: &Address, text: LiveText, fresh: bool) {
        self.change(session, |messages| {
            if fresh {
                if session.backend() == "codex" {
                    for message in messages.iter_mut() {
                        message.replay = Replay::Retained;
                    }
                } else {
                    messages.clear();
                }
            }
            let message = message(messages, &text.message, text.turn.as_deref(), None);
            if message.retained() && text.step != LiveStep::Ended {
                if message.resume_codex(&text) {
                    return;
                }
                // A delta without a beginning could otherwise leave a gap.
                *message = Message::new(&text.message, text.turn.as_deref(), message.order);
            }
            match text.step {
                LiveStep::Began(text) => message.piece(0, text),
                LiveStep::Text(text) => message.append(text),
                LiveStep::Ended => message.ended = true,
            }
        });
    }

    fn follow(&self, session: &Address) -> watch::Receiver<Vec<Message>> {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        messages(&mut sessions, session).subscribe()
    }

    /// All chats of a session share one source.
    fn source(host: &Arc<Host>, session: &Session) -> Option<Arc<Source>> {
        let sources = &host.writing.sources;
        let mut sources = sources.lock().unwrap_or_else(PoisonError::into_inner);
        sources.retain(|_, source| source.strong_count() > 0);
        let current = sources.get(&session.address).and_then(Weak::upgrade);
        if let Some(source) = current.filter(|source| !source.0.is_finished()) {
            return Some(source);
        }
        let mut adapters = host.adapters.iter();
        let adapter = adapters.find(|a| a.kind() == session.backend)?.clone();
        let (host, followed) = (Arc::downgrade(host), session.clone());
        let source = Arc::new(Source(tokio::spawn(async move {
            let Ok(mut steps) = adapter.live_text(&followed).await else {
                return;
            };
            let mut fresh = true;
            while let Some(text) = steps.recv().await {
                let Some(host) = host.upgrade() else { return };
                // An end brings no text that could take the place of another.
                let ended = text.step == LiveStep::Ended;
                host.writing.step(&followed.address, text, fresh && !ended);
                fresh &= ended;
            }
        })));
        sources.insert(session.address.clone(), Arc::downgrade(&source));
        Some(source)
    }
}

/// What one panel shows of it.
pub(super) struct Feed {
    session: Address,
    messages: watch::Receiver<Vec<Message>>,
    /// Per view. Another chat may still be waiting for its own history read.
    retired: VecDeque<String>,
    source: Option<Arc<Source>>,
    asked: Option<Instant>,
    /// When the view may change again.
    due: Instant,
}

impl Feed {
    /// The feed of the session on display, without one for an older desktop.
    pub(super) fn update(feed: &mut Option<Self>, host: &Arc<Host>, frame: &Frame, wanted: bool) {
        let Some(session) = frame.selected().filter(|_| wanted) else {
            *feed = None;
            return;
        };
        if feed.as_ref().is_none_or(|f| f.session != session.address) {
            *feed = Some(Self {
                session: session.address.clone(),
                messages: host.writing.follow(&session.address),
                retired: VecDeque::new(),
                source: None,
                asked: None,
                due: Instant::now(),
            });
        }
        let Some(feed) = feed else { return };
        let ended = |source: &Arc<Source>| source.0.is_finished();
        if session.state.status != Status::Offline
            && feed.source.as_ref().is_none_or(ended)
            && feed.asked.is_none_or(|asked| asked.elapsed() >= RETRY)
        {
            feed.asked = Some(Instant::now());
            feed.source = Store::source(host, session);
        }
    }

    /// The chat is out of sight. Nobody follows the agent for it, but what the
    /// history lacks stays, also if other sessions write meanwhile.
    pub(super) fn rest(feed: &mut Option<Self>) {
        if let Some(feed) = feed {
            (feed.source, feed.asked) = (None, None);
        }
    }

    /// What the history in `frame` lacks.
    pub(super) fn unrecorded(feed: &mut Option<Self>, frame: &Frame) -> Vec<Writing> {
        let Some(feed) = feed.as_mut().filter(|_| frame.problem.is_none()) else {
            return Vec::new();
        };
        unrecorded(&feed.messages.borrow(), &frame.entries, &mut feed.retired)
    }

    /// Pass on what is written, until a message begins or ends. Then the
    /// history has something new. Can be dropped at any time.
    pub(super) async fn relay(
        feed: &mut Option<Self>,
        last: &mut Arc<Frame>,
        frames: &watch::Sender<Arc<Frame>>,
    ) {
        if feed.is_none() {
            return std::future::pending().await;
        }
        let steps = |feed: &Option<Self>| {
            let messages = feed.as_ref().map(|feed| feed.messages.borrow());
            let last = messages
                .as_ref()
                .and_then(|messages| messages.iter().rfind(|m| !m.retained()));
            last.map(|message| (message.id.clone(), message.ended))
        };
        let before = steps(feed);
        loop {
            if let Some(feed) = feed.as_mut() {
                tokio::time::sleep_until(feed.due).await;
                if feed.messages.changed().await.is_err() {
                    return std::future::pending().await;
                }
                feed.messages.borrow_and_update();
                feed.due = Instant::now() + PACE;
            }
            if steps(feed) != before {
                return;
            }
            let writing = Self::unrecorded(feed, last);
            if writing != last.writing {
                Arc::make_mut(last).writing = writing;
                let _ = frames.send(last.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests;

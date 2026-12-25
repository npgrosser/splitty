//! Text of answers that the history does not have yet, in memory only. Claude
//! Code hands it over through a plugin (`claude`), whatever is in sight. The
//! other CLIs are followed by their adapter while a chat shows the session.
use super::*;
use libagentctl::{LiveStep, LiveText};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError, Weak},
};
use tokio::time::Instant;

pub(crate) mod claude;

/// A longer message appears when it is complete.
const MAX_TEXT: usize = 256 * 1024;
const MAX_MESSAGES: usize = 8;
const MAX_SESSIONS: usize = 64;
/// Between two updates of a view.
const PACE: Duration = Duration::from_millis(100);
/// Before an adapter that has ended is asked again.
const RETRY: Duration = Duration::from_secs(5);
/// Milliseconds by which the record of a message can be older than the arrival
/// of its first piece.
const EARLY: i64 = 5000;
/// What is recorded this long after the end of a message has come after it.
const LATER: i64 = 1000;

fn now() -> i64 {
    milliseconds(OffsetDateTime::now_utc())
}

fn milliseconds(at: OffsetDateTime) -> i64 {
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or_default()
}

#[derive(Serialize, Deserialize, Clone)]
struct Message {
    id: String,
    /// By position. The pieces of Claude Code can arrive in any order.
    pieces: BTreeMap<u64, String>,
    size: usize,
    ended: bool,
    /// When a piece arrived, in milliseconds of the wall clock like the times
    /// in the history.
    first: i64,
    last: i64,
}

impl Message {
    fn new(id: &str) -> Self {
        let now = now();
        Self {
            id: id.to_owned(),
            pieces: BTreeMap::new(),
            size: 0,
            ended: false,
            first: now,
            last: now,
        }
    }

    fn piece(&mut self, position: u64, text: String) {
        if self.size + text.len() <= MAX_TEXT {
            self.size += text.len();
            self.pieces.entry(position).or_insert(text);
        }
        self.last = now();
    }

    /// The text up to the first gap, and whether its beginning is missing.
    fn text(&self) -> (String, bool) {
        let start = self.pieces.keys().next().copied().unwrap_or(0);
        let known = (start..).zip(&self.pieces);
        let known = known.take_while(|(expected, (position, _))| expected == *position);
        (known.map(|(_, (_, text))| &**text).collect(), start > 0)
    }

    /// What `entries` lack of it. The history names the messages of most CLIs.
    /// Claude Code records each block of text on its own and under another ID,
    /// so there the text decides. `from` is the first entry that no earlier
    /// message has claimed.
    fn unrecorded(&self, entries: &[Entry], from: &mut usize, busy: bool) -> Option<Writing> {
        let time = |entry: &Entry| {
            let at = OffsetDateTime::parse(entry.at.as_deref()?, &Rfc3339);
            at.ok().map(milliseconds)
        };
        let (text, cut) = self.text();
        let mut left = text.trim_start();
        for (index, entry) in entries.iter().enumerate().skip(*from) {
            if entry.id == self.id {
                return None;
            }
            if entry.session.backend() != "claude"
                || entry.is_user_input()
                || time(entry).is_none_or(|at| at < self.first - EARLY)
            {
                continue;
            }
            if let Some(rest) = after(left, entry.text.trim(), cut) {
                left = rest;
                *from = index + 1;
            }
        }
        // Whatever is recorded later shows that this one is over. The history
        // has it, or will never have it.
        let over = |entry: &Entry| time(entry).is_some_and(|at| at > self.last + LATER);
        if left.trim().is_empty() || (self.ended || !busy) && entries.iter().any(over) {
            return None;
        }
        Some(Writing {
            id: self.id.clone(),
            text: left.to_owned(),
            cut: cut && left.len() == text.trim_start().len(),
        })
    }
}

/// What follows the recorded text in the text of a message. None if they do
/// not belong together.
fn after<'a>(left: &'a str, recorded: &str, cut: bool) -> Option<&'a str> {
    if recorded.is_empty() || left.is_empty() {
        return None;
    }
    if let Some(rest) = left.strip_prefix(recorded) {
        return Some(rest.trim_start());
    }
    // The record can be ahead of the pieces.
    let known = left.trim_end();
    (recorded.starts_with(known) || cut && recorded.contains(known)).then_some("")
}

fn unrecorded(messages: &[Message], entries: &[Entry], busy: bool) -> Vec<Writing> {
    let mut from = 0;
    let last = messages.len().saturating_sub(1);
    let messages = messages.iter().enumerate();
    // Broken off and written again as another message.
    let messages = messages.filter(|(index, message)| message.ended || *index == last);
    messages
        .filter_map(|(_, message)| message.unrecorded(entries, &mut from, busy))
        .collect()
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

impl Store {
    fn change(&self, session: &Address, change: impl FnOnce(&mut Vec<Message>)) {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        if !sessions.contains_key(session) && sessions.len() >= MAX_SESSIONS {
            let idle = sessions.iter().filter(|(_, s)| s.receiver_count() == 0);
            let oldest = idle.min_by_key(|(_, s)| s.borrow().last().map(|m| m.last));
            if let Some(oldest) = oldest.map(|(address, _)| address.clone()) {
                sessions.remove(&oldest);
            }
        }
        let messages = sessions.entry(session.clone()).or_default();
        messages.send_modify(|messages| {
            change(messages);
            let excess = messages.len().saturating_sub(MAX_MESSAGES);
            messages.drain(..excess);
        });
    }

    fn message(&self, session: &Address, id: &str, change: impl FnOnce(&mut Message)) {
        self.change(session, |messages| {
            let known = messages.iter().position(|message| message.id == id);
            let index = known.unwrap_or_else(|| {
                messages.push(Message::new(id));
                messages.len() - 1
            });
            change(&mut messages[index]);
        });
    }

    fn step(&self, session: &Address, text: LiveText) {
        self.message(session, &text.message, |message| match text.step {
            LiveStep::Began(text) => message.piece(0, text),
            LiveStep::Text(text) => {
                let next = message.pieces.keys().next_back().map_or(1, |last| last + 1);
                message.piece(next, text);
            }
            LiveStep::Ended => message.ended = true,
        });
    }

    fn follow(&self, session: &Address) -> watch::Receiver<Vec<Message>> {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.entry(session.clone()).or_default().subscribe()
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
                // A message that went on without us would have a gap.
                if std::mem::take(&mut fresh) {
                    host.writing.change(&followed.address, Vec::clear);
                }
                host.writing.step(&followed.address, text);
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

    /// What the history in `frame` lacks.
    pub(super) fn unrecorded(feed: &Option<Self>, frame: &Frame) -> Vec<Writing> {
        let Some(feed) = feed.as_ref().filter(|_| frame.problem.is_none()) else {
            return Vec::new();
        };
        let busy = frame.selected().map(|s| s.state.status) == Some(Status::Busy);
        unrecorded(&feed.messages.borrow(), &frame.entries, busy)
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
            let last = messages.as_ref().and_then(|messages| messages.last());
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

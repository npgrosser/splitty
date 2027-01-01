//! Local agent views shared by the desktop and its private WSL helper.
use agentctl_protocol::*;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use time::{OffsetDateTime, UtcOffset};
use tokio::sync::{mpsc, oneshot, watch};

/// Use the host offset at the event, including past daylight-saving changes.
/// A missing system zone must not change the instant used to order events.
pub fn local_time(at: OffsetDateTime) -> OffsetDateTime {
    UtcOffset::local_offset_at(at)
        .ok()
        .and_then(|offset| at.checked_to_offset(offset))
        .unwrap_or(at)
}

mod bridge;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod host;
mod recorded;
pub use bridge::Remote;
#[cfg(target_os = "linux")]
pub use bridge::{serve_stdio, Input as RemoteInput, Output as RemoteOutput, RemoteBridge};
/// For Splitty's plugin for Claude Code: the command that its hook runs, and
/// what a daemon does for the agent hosts that come and go.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use host::writing::claude::{keep as keep_text, pass_on as pass_on_text};
pub use recorded::settle;

/// One process, also after its number is used again.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pid: u32,
    start: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub address: Address,
    process: Option<Identity>,
    // A manual destination grants no ownership. Remember the foreground
    // client separately so a reused terminal cannot inherit that choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client: Option<Identity>,
}
impl Target {
    pub fn manual(address: Address) -> Self {
        Self {
            address,
            process: None,
            client: None,
        }
    }
    pub fn automatic(&self) -> bool {
        self.process.is_some()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DeliveryRow {
    pub label: String,
    #[serde(default)]
    pub message_id: String,
    matched: Option<String>,
}

/// Historical fields from the selected conversation, never send authority.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct SessionContext {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permissions: Option<String>,
    pub sandbox: Option<String>,
    pub input_tokens: Option<u64>,
    pub window: Option<u64>,
}

/// Usage limits of the account that the CLI is signed in with on the host.
/// Never its name, a token or an amount of money.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Limits {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Those for all models first, short ones before long ones.
    pub windows: Vec<LimitWindow>,
    /// When the oldest of the numbers was stated, in Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// The host is asking for new numbers.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub asking: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<LimitsProblem>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct LimitWindow {
    /// A model or a group of models. Absent if it applies to all of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// The length of the window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
    /// Whole percent.
    pub used: u8,
    /// Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LimitsProblem {
    /// The account has none, like an API key.
    NoLimits,
    /// The last query brought no numbers. Earlier ones stay.
    #[serde(other)]
    Failed,
}

/// A live OS descendant of the verified worker. No arguments or file paths.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ChildProcess {
    pub pid: u32,
    pub parent: u32,
    pub command: String,
    pub started: i64,
    pub memory_mib: u64,
    pub cpu_seconds: u64,
    pub shell: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct ProcessSnapshot {
    pub children: Vec<ChildProcess>,
    pub truncated: bool,
    pub shells: std::collections::BTreeMap<String, String>,
}

/// The end of what a background shell has printed so far, as plain text.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellOutput {
    pub text: String,
    /// There is more in front of it.
    pub cut: bool,
}

/// A completion hint from the agent's host. Never an executable action.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub token: String,
    pub description: String,
    pub project: bool,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// A task on the list that the CLI keeps for its conversation.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Todo {
    pub subject: String,
    #[serde(default)]
    pub started: bool,
    #[serde(default)]
    pub done: bool,
}

/// What a terminal reports about the program in it. The owner of the terminal
/// passes this on. It holds no input and no scrollback.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Facts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Report>,
    /// Visible text, only while the host asks for a comparison.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    /// The desktop reads `Thumbnail::file`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub files: bool,
    /// The desktop shows `Frame::writing`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub writing: bool,
    /// Only on the way to another machine: what the desktop has of the last
    /// frame (`bridge::shared`).
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub held: std::collections::BTreeSet<String>,
}

/// The program status of the terminal (OSC 7501), by its server's clock.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Report {
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub updated_at: u64,
}

/// What a terminal shows, as its agent host sees it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Shown {
    /// No agent in the foreground.
    #[default]
    Nothing,
    Session,
    /// The CLI's own list of sessions.
    List,
    /// An agent without a conversation.
    New,
    /// An agent whose conversation is not known.
    #[serde(other)]
    Unclear,
}

/// The age of a conversation beside the CLI that shows it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Age {
    /// The host has looked for its history, and there is not one record.
    Blank,
    /// Its first record is from after the start of the CLI.
    Own,
    /// It was there before the CLI.
    #[serde(other)]
    Earlier,
}

/// A repository or worktree, by its branch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkout {
    /// The branch, or the name of the folder where none is checked out.
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
pub struct Frame {
    /// Absent for hosts that do not take `Facts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<Shown>,
    /// The visible text of the terminal would settle or confirm the link.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compare: bool,
    /// The history of the conversation was read, or there is none to read.
    /// Absent for hosts that do not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_read: Option<bool>,
    /// There can be messages before this page. Only then may a desktop
    /// request an earlier page on this connection.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub earlier: bool,
    /// The CLI in the terminal. Absent for hosts that do not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<Identity>,
    /// Absent while the history is still read and where nobody can tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age: Option<Age>,
    /// What is checked out in the folder of the conversation. Absent outside a
    /// repository and for hosts that do not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<Checkout>,
    /// The host sends a picture of this frame in full size on request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pictures: bool,
    /// The host reads the output of a shell in `processes` on request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shell_output: bool,
    /// Presence says that the host takes `Request::Limits`. Absent without a
    /// conversation it is sure of, for a CLI without such numbers and for
    /// legacy hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Limits>,
    /// Presence advertises support for the scoped SetModel control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<ModelCatalog>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<Skill>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_goal: Option<bool>,
    /// The words of an active goal. Absent for legacy hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    /// The task list of the CLI, while something on it is open. Empty for
    /// hosts that do not say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub todos: Vec<Todo>,
    /// How many tasks of a long list are done besides these.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub todos_beyond: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting_for_background: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub foreground_finished: bool,
    /// Incremented after revalidating a suspended view. Absent for legacy hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_sequence: Option<u64>,
    /// Manual choices survive suspend on this host, subject to owner checks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual_resume: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<SessionContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processes: Option<ProcessSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thumbnails: Vec<Arc<Thumbnail>>,
    /// Foreground hints narrow the picker only. Never use them to grant a link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unavailable: Vec<String>,
    pub sessions: Vec<Session>,
    // A suggestion is never a send target, even on older desktops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<Address>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub tool_inputs: std::collections::BTreeMap<String, Activity>,
    /// Only on the way from another machine: names for the details of tools,
    /// by the id of the tool (`bridge::shared`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub tool_keys: std::collections::BTreeMap<String, String>,
    pub target: Option<Target>,
    pub entries: Vec<Entry>,
    /// What the agent writes and `entries` do not have yet, only for desktops
    /// that announce `Facts::writing`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writing: Vec<Writing>,
    pub tools: Vec<Activity>,
    /// Dated child outcomes, separate from text, tool counts and receipts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagent_results: Vec<SubagentResult>,
    /// Optional timeline records for background commands and native transitions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chat_events: Vec<ChatEvent>,
    pub usage: Option<String>,
    pub delivery: Vec<DeliveryRow>,
    pub problem: Option<String>,
    pub ready: bool,
}

/// A dated observation in a conversation. Both optional lists use the same
/// ordering and retention rules, including while the desktop reads further up.
pub trait HistoryEvent {
    fn event_id(&self) -> &str;
    fn recorded_at(&self) -> &str;
    fn ended_turn(&self) -> Option<&str> {
        None
    }

    /// A turn can end with a seconds-only clock while its prompt has
    /// milliseconds. Keep that second only for a matching visible turn.
    fn on_page(&self, at: OffsetDateTime, start: OffsetDateTime, entries: &[Entry]) -> bool {
        at >= start
            || (at.unix_timestamp() == start.unix_timestamp()
                && self
                    .ended_turn()
                    .is_some_and(|id| entries.iter().any(|e| e.turn_id.as_deref() == Some(id))))
    }
}

impl HistoryEvent for ChatEvent {
    fn ended_turn(&self) -> Option<&str> {
        match &self.kind {
            ChatEventKind::Turn { turn_id, .. } => turn_id.as_deref(),
            _ => None,
        }
    }

    fn event_id(&self) -> &str {
        &self.id
    }
    fn recorded_at(&self) -> &str {
        &self.at
    }
}

impl HistoryEvent for SubagentResult {
    fn event_id(&self) -> &str {
        &self.id
    }
    fn recorded_at(&self) -> &str {
        &self.at
    }
}

/// Text of a message before the history has it.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Writing {
    /// The same as long as this message is written.
    pub id: String,
    pub text: String,
    /// The host has not seen its beginning.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// Only bounded raster pixels cross the private adapter pipe.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Thumbnail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste_number: Option<u32>,
    pub entry: String,
    pub key: String,
    pub width: u32,
    pub height: u32,
    /// Width and height of the picture itself. Absent for legacy hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full: Option<(u32, u32)>,
    /// BGRA. Empty where `file` has the picture.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pixels: String,
    /// JPEG or PNG, for desktops that announce `Facts::files`. Absent where
    /// the desktop has it already. A tenth of the
    /// size of the pixels, so it can be larger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<Picture>,
}
impl Thumbnail {
    pub fn file(&self) -> Option<Vec<u8>> {
        self.file.as_ref()?.bytes()
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn weight(&self) -> usize {
        self.pixels.len() + self.file.as_ref().map_or(0, |file| file.data.len())
    }

    pub fn bgra(&self) -> Option<Vec<u8>> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        if !(1..=720).contains(&self.width) || !(1..=480).contains(&self.height) {
            return None;
        }
        let expected = usize::try_from(self.width * self.height * 4).ok()?;
        if self.pixels.len() != expected.div_ceil(3) * 4 {
            return None;
        }
        STANDARD
            .decode(&self.pixels)
            .ok()
            .filter(|v| v.len() == expected)
    }
}

/// One picture in the size its CLI recorded, or as large as the way to the
/// desktop allows. PNG, JPEG or WebP.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Picture {
    data: String,
}
impl Picture {
    pub fn new(bytes: &[u8]) -> Self {
        use base64::{engine::general_purpose::STANDARD, Engine};
        Self {
            data: STANDARD.encode(bytes),
        }
    }

    /// The encoded file. The desktop checks it like any other foreign image.
    pub fn bytes(&self) -> Option<Vec<u8>> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        STANDARD.decode(&self.data).ok()
    }
}

impl Frame {
    pub fn address(&self) -> Option<&Address> {
        self.target
            .as_ref()
            .map(|t| &t.address)
            .or(self.suggestion.as_ref())
    }

    pub fn matches_attempt(&self, entry: &Entry, id: &str) -> bool {
        !id.is_empty()
            && entry.is_user_input()
            && self.address() == Some(&entry.session)
            && (entry.envelope.as_ref().is_some_and(|e| e.id == id)
                || self
                    .delivery
                    .iter()
                    .any(|r| r.message_id == id && r.matched.as_ref() == Some(&entry.id)))
    }

    pub fn sent_here(&self, entry: &Entry) -> bool {
        self.delivery
            .iter()
            .any(|r| r.matched.as_deref() == Some(&entry.id))
    }
    pub fn selected(&self) -> Option<&Session> {
        let addr = self.address()?;
        self.sessions.iter().find(|s| s.address == *addr)
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct ModelOption {
    pub id: String,
    pub label: String,
    pub efforts: Vec<String>,
    pub default_effort: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct ModelCatalog {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub choices: Vec<ModelOption>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct ModelChange {
    pub model: String,
    pub effort: String,
}

impl ModelCatalog {
    pub fn allows(&self, pair: &ModelChange) -> bool {
        self.choices
            .iter()
            .any(|m| m.id == pair.model && m.efforts.contains(&pair.effort))
    }
}

/// Check the encoded size of a page, command or event without allocating
/// another copy. The producer and the transport each set their own limit.
struct Remaining(usize);

impl std::io::Write for Remaining {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or(std::io::ErrorKind::InvalidData)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Recorded messages before an anchor, oldest first. Read independently of
/// the live frame so they cannot affect delivery or the observed session.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Earlier {
    pub entries: Vec<Entry>,
    pub more: bool,
}

pub enum Request {
    SetModel(
        Target,
        ModelChange,
        oneshot::Sender<Result<(), &'static str>>,
    ),
    Choose(Option<Address>),
    Details(bool),
    Suspend(oneshot::Receiver<()>),
    Send(Target, String, oneshot::Sender<Result<(), &'static str>>),
    /// Entry and key of a thumbnail in the current frame. Only for hosts that
    /// announce `Frame::pictures`.
    Picture(String, String, oneshot::Sender<Option<Picture>>),
    /// A shell of the current frame. Only for hosts that announce
    /// `Frame::shell_output`.
    Shell(String, oneshot::Sender<Option<ShellOutput>>),
    /// Displayed conversation and exclusive first record. An empty ID
    /// requests the latest text when the entire page is tools.
    Earlier(Address, String, oneshot::Sender<Option<Earlier>>),
    /// The user sees the limits, or wants new ones (true). The host decides
    /// whether it queries. Only for hosts that announce `Frame::limits`.
    Limits(bool),
}

struct Client {
    shell: Option<u32>,
    /// The latest report replaces an unread one. None from a desktop that does
    /// not report anything. It takes every link for one it can send to.
    facts: watch::Receiver<Option<Facts>>,
    requests: mpsc::Receiver<Request>,
    frames: watch::Sender<Arc<Frame>>,
}

enum Subscriber {
    Panel(Client),
    Index(watch::Receiver<Query>, watch::Sender<Arc<Index>>),
}
pub struct Hub(mpsc::Sender<Subscriber>, watch::Receiver<()>);

/// Requests to a panel that always find room, whatever pictures wait.
const ESSENTIAL: usize = 4;

/// One open conversation view.
pub struct Connection {
    pub requests: mpsc::Sender<Request>,
    pub facts: watch::Sender<Option<Facts>>,
    pub frames: watch::Receiver<Arc<Frame>>,
}

/// Waits for the next report. A dropped sender never reports again.
async fn reported(facts: &mut watch::Receiver<Option<Facts>>) {
    if facts.changed().await.is_err() {
        std::future::pending().await
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Tab {
    pub route: String,
    pub shell: Option<u32>,
    pub link: Option<Target>,
    pub picker: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub open: bool,
    pub tabs: Vec<Tab>,
    /// By `Tab::route`. Older hosts ignore it.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub facts: std::collections::BTreeMap<String, Facts>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Row {
    pub tab: Tab,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<Shown>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compare: bool,
    /// Its arguments start the interface, not a command that prints and ends.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interactive: bool,
    /// Its process started a moment ago. Absent where nobody can tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh: Option<bool>,
    /// As in a `Frame`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<Identity>,
    pub backend: String,
    pub session: Option<Session>,
    pub preview: Option<String>,
    pub at: Option<String>,
}

#[derive(Serialize, Deserialize, Default, PartialEq)]
pub struct Index {
    pub ready: bool,
    pub failed: bool,
    pub rows: Vec<Row>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn background(s: &Session) -> bool {
    s.backend == "claude" && s.ext.get("kind").and_then(|v| v.as_str()) == Some("background")
}

/// The session that started this subagent. Older records of Claude Code name
/// only the conversation at the top.
pub fn starter(s: &Session) -> Option<Address> {
    let root = || s.ext.get("root_session")?.as_str()?.parse().ok();
    s.parent.clone().or_else(root)
}

pub fn is_subagent(s: &Session) -> bool {
    s.parent.is_some() || s.ext.get("kind").and_then(|v| v.as_str()) == Some("subagent")
}

/// The conversation at the top of a subagent, or the session itself.
pub fn root_of(sessions: &[Session], address: &Address) -> Address {
    let mut root = address.clone();
    // Parents come from files. They must not lead in a circle.
    for _ in 0..16 {
        let session = sessions.iter().find(|s| s.address == root);
        let Some(parent) = session.and_then(starter) else {
            break;
        };
        root = parent;
    }
    root
}

/// A running conversation of its own, as far as the last listing knew. A
/// short outage of its service does not end it.
fn listed(s: &Session) -> bool {
    !is_subagent(s) && s.state.status != Status::Offline
}

fn root_session(s: &Session) -> bool {
    listed(s) && s.state.stale != Some(true)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn root(s: &Session) -> bool {
    listed(s) && !background(s)
}

pub fn mode(s: &Session) -> Option<ReceiveMode> {
    if !root_session(s)
        || !s.can_receive
        || s.state.waiting_for.is_some()
        || !matches!(s.state.status, Status::Busy | Status::Idle)
        || s.state.source == Some(StateSource::Cached)
    {
        return None;
    }
    s.receive_mode
        .filter(|m| matches!(m, ReceiveMode::Queue | ReceiveMode::Inbox))
}

pub fn waiting(s: &Session) -> bool {
    s.state.status == Status::Waiting || s.state.waiting_for.is_some()
}

/// The other end of a hub in a test. The host has ended when it is dropped.
#[cfg(feature = "test-util")]
pub struct Script {
    clients: mpsc::Receiver<Subscriber>,
    /// Those who follow the overview, the latest one last.
    pub overviews: Vec<(watch::Receiver<Query>, watch::Sender<Arc<Index>>)>,
    _running: watch::Sender<()>,
}

/// The host's end of a [`Connection`].
#[cfg(feature = "test-util")]
pub struct View {
    pub shell: Option<u32>,
    pub facts: watch::Receiver<Option<Facts>>,
    pub requests: mpsc::Receiver<Request>,
    pub frames: watch::Sender<Arc<Frame>>,
}

#[cfg(feature = "test-util")]
impl Script {
    /// The next conversation view that has connected.
    pub fn view(&mut self) -> Option<View> {
        loop {
            match self.clients.try_recv().ok()? {
                Subscriber::Panel(client) => {
                    return Some(View {
                        shell: client.shell,
                        facts: client.facts,
                        requests: client.requests,
                        frames: client.frames,
                    })
                }
                Subscriber::Index(query, results) => self.overviews.push((query, results)),
            }
        }
    }

    /// Nobody holds the hub any more, so a real host would end.
    pub fn is_left(&self) -> bool {
        self.clients.is_closed()
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use host::locate::{Caller, Terminal};

/// The conversation that each of these terminals of this machine shows, where
/// that is certain. Waits at most `limit` for an agent that has to be asked.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub async fn locate(terminals: &[Terminal], limit: std::time::Duration) -> Vec<Option<Address>> {
    host::locate::locate(terminals, limit).await
}

/// The agent that runs this process, if one does.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn caller() -> Caller {
    host::locate::caller(std::process::id(), |name| std::env::var(name).ok())
}

impl Hub {
    fn run<F: std::future::Future<Output = ()> + Send + 'static>(
        worker: impl FnOnce(mpsc::Receiver<Subscriber>) -> F + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel(16);
        let (running, gone) = watch::channel(());
        let _ = std::thread::Builder::new()
            .name("agent-view".into())
            .spawn(move || {
                if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    runtime.block_on(worker(rx));
                    // Drops what still runs. Only blocking reads can go on.
                    runtime.shutdown_background();
                }
                drop(running);
            });
        Self(tx, gone)
    }

    /// Wait until the last handle is dropped and all work of the hub has ended.
    /// A process waits for its host before it exits. An exit drops nothing, so
    /// a CLI that is just asked for its usage limits could stay.
    pub fn gone(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let mut running = self.1.clone();
        async move { while running.changed().await.is_ok() {} }
    }

    /// Whether the work of the hub has ended. Whoever connects from now on gets
    /// no answer.
    pub fn is_gone(&self) -> bool {
        self.1.has_changed().is_err()
    }

    /// A host that does only what the test does with the script.
    #[cfg(feature = "test-util")]
    pub fn scripted() -> (Self, Script) {
        let (tx, clients) = mpsc::channel(16);
        let (running, gone) = watch::channel(());
        let script = Script {
            clients,
            overviews: Vec::new(),
            _running: running,
        };
        (Self(tx, gone), script)
    }

    #[cfg(feature = "test-util")]
    pub fn start_fake() -> Self {
        Self::run(|mut rx| async move {
            while let Some(subscriber) = rx.recv().await {
                tokio::spawn(async move {
                    match subscriber {
                        Subscriber::Panel(mut client) => {
                            client.frames.send_modify(|f| Arc::make_mut(f).ready = true);
                            while let Some(request) = client.requests.recv().await {
                                if let Request::Send(_, _, ack) | Request::SetModel(_, _, ack) =
                                    request
                                {
                                    let _ = ack.send(Err("Agent service unavailable"));
                                }
                            }
                        }
                        Subscriber::Index(mut query, results) => {
                            results.send_replace(Arc::new(Index {
                                ready: true,
                                ..Default::default()
                            }));
                            while query.changed().await.is_ok() {}
                        }
                    }
                });
            }
        })
    }

    pub fn index(&self, query: Query) -> (watch::Sender<Query>, watch::Receiver<Arc<Index>>) {
        let (tx, requests) = watch::channel(query);
        let (results, rx) = watch::channel(Arc::default());
        let _ = self.0.try_send(Subscriber::Index(requests, results));
        (tx, rx)
    }

    pub fn connect(&self, shell: Option<u32>) -> Connection {
        let (tx, requests) = mpsc::channel(2 * ESSENTIAL);
        let (frames, rx) = watch::channel(Arc::default());
        let (report, facts) = watch::channel(None);
        let _ = self.0.try_send(Subscriber::Panel(Client {
            shell,
            facts,
            requests,
            frames,
        }));
        Connection {
            requests: tx,
            facts: report,
            frames: rx,
        }
    }
}

use crate::Result;
use agentctl_protocol::*;

/// Backend-specific delivery controls. Message text is already rendered.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct DeliverOptions {
    /// Explicitly allow native resume behavior, without starting a daemon.
    pub resume: bool,
    /// Whether the sender is external to any agent session.
    pub external_sender: bool,
}
/// Evidence returned by a successful transport handoff.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Delivered {
    /// Accepted, queued or observed in the target transcript.
    pub delivery: Delivery,
    /// Native queue message ID.
    pub backend_message_id: Option<String>,
}
impl Delivered {
    /// Construct transport evidence without a native message ID.
    pub fn new(delivery: Delivery) -> Self {
        Self {
            delivery,
            backend_message_id: None,
        }
    }
}
/// Normalized text-reading request used by backend implementations.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ReadQuery {
    /// Opaque exclusive starting position.
    pub since: Option<Cursor>,
    /// Last N matching entries; absent with no cursor means full history.
    pub last: Option<usize>,
    /// Maximum returned entries, 1 to 1000.
    pub limit: usize,
    /// Optional author filter. An empty list matches nothing.
    pub authors: Option<Vec<AuthorKind>>,
    /// Case-insensitive literal search.
    pub search: Option<String>,
    /// Include separate native tool/reasoning activity records.
    pub include_activity: bool,
    /// Collect bounded native image references for a local display.
    pub include_images: bool,
    /// Collect observations for a selected conversation only.
    pub include_context: bool,
    /// Load only the newest records where the native service can page them.
    /// The returned cursor then belongs to this page and cannot continue it.
    pub recent: bool,
    /// For a recent page of mixed records, keep a separate tail of text if
    /// it has fewer than this many messages (threshold, requested tail).
    /// Adapters that can do this in the same read report `ReadPage.earlier`.
    pub text_tail: Option<(usize, usize)>,
}
impl Default for ReadQuery {
    fn default() -> Self {
        Self {
            since: None,
            last: None,
            limit: 100,
            authors: None,
            search: None,
            include_activity: false,
            include_images: false,
            include_context: false,
            recent: false,
            text_tail: None,
        }
    }
}
impl ReadQuery {
    /// Test a conversation entry against author and literal search filters.
    pub fn matches_entry(&self, entry: &Entry) -> bool {
        self.authors
            .as_ref()
            .is_none_or(|a| a.contains(&entry.author.kind))
            && self.matches_text(&entry.text)
    }
    /// Test text against the case-insensitive literal search filter.
    pub fn matches_text(&self, text: &str) -> bool {
        self.search
            .as_ref()
            .is_none_or(|s| text.to_lowercase().contains(&s.to_lowercase()))
    }
    /// Select native activity separately from conversation authors.
    pub fn matches_activity(&self, activity: &Activity) -> bool {
        self.include_activity
            && (self.matches_text(&activity.name)
                || activity
                    .detail
                    .as_ref()
                    .is_some_and(|d| self.matches_text(d)))
    }
}
/// Last native turn's completion evidence, independent of assistant text.
pub type TurnCompletion = Completion;

/// Only an unsuccessful execution with its own native identity and clock.
#[cfg(any(feature = "opencode", feature = "codex"))]
pub(crate) fn unsuccessful_turn(completion: &TurnCompletion) -> Option<ChatEvent> {
    if !matches!(completion.outcome, Outcome::Interrupted | Outcome::Failed) {
        return None;
    }
    let id = completion.turn_id.as_deref().filter(|s| !s.is_empty())?;
    Some(ChatEvent {
        id: format!("turn-{id}"),
        at: completion.completed_at.clone()?,
        kind: ChatEventKind::Turn {
            outcome: completion.outcome,
            turn_id: completion.turn_id.clone(),
        },
    })
}
/// Lightweight push/wakeup trigger emitted by an adapter below `Watch`.
///
/// Triggers accelerate observation without becoming a cross-backend guarantee:
/// `Watch` always retains polling reconciliation as a safe fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum WatchTrigger {
    /// Session discovery metadata changed (sessions added, removed, or state changed).
    DiscoveryChanged,
    /// A specific session's state or history likely changed.
    SessionChanged(Address),
    /// The adapter's push source reconnected or overflowed and needs a full reconcile.
    Resynced {
        /// Safe machine-readable reason (e.g. `overflow`, `reconnected`, `lagged`).
        reason: String,
    },
}

/// Private page data, excluded from protocol outputs and diagnostic text.
#[derive(Clone, Default)]
pub struct NativeImages(Vec<(String, String, Option<u32>)>);
impl std::fmt::Debug for NativeImages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("NativeImages").field(&self.0.len()).finish()
    }
}
impl NativeImages {
    /// Recognize a typed Codex clipboard path without resolving or opening it.
    /// The reader must still check ownership, permissions, size and file type.
    pub fn is_codex_clipboard_png(source: &str) -> bool {
        use std::path::Path;
        let path = Path::new(source);
        let Some(name) = path.file_name().and_then(|v| v.to_str()) else {
            return false;
        };
        let Some(token) = name
            .strip_prefix("codex-clipboard-")
            .and_then(|v| v.strip_suffix(".png"))
        else {
            return false;
        };
        if !(6..=32).contains(&token.len()) || !token.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return false;
        }
        let exact = |dir: &Path| dir.join(name).as_os_str() == path.as_os_str();
        if exact(Path::new("/tmp")) {
            return true;
        }
        #[cfg(target_os = "macos")]
        {
            if exact(Path::new("/private/tmp")) {
                return true;
            }
            // Darwin may expose this user's temp directory via the /var
            // alias or the physical /private/var path. Never resolve a
            // path supplied by a transcript to decide eligibility.
            let temp = std::env::temp_dir();
            let Ok(tail) = temp
                .strip_prefix("/var/folders")
                .or_else(|_| temp.strip_prefix("/private/var/folders"))
            else {
                return false;
            };
            !tail.as_os_str().is_empty()
                && tail
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                && (exact(&Path::new("/var/folders").join(tail))
                    || exact(&Path::new("/private/var/folders").join(tail)))
        }
        #[cfg(not(target_os = "macos"))]
        false
    }

    /// Consume references keyed by native entry ID.
    pub fn into_items(self) -> Vec<(String, String)> {
        self.0
            .into_iter()
            .map(|(id, source, _)| (id, source))
            .collect()
    }
    /// Preserve the provider's paste number across eviction and decoding failures.
    pub fn into_numbered_items(self) -> Vec<(String, String, Option<u32>)> {
        self.0
    }
    pub(crate) fn raster(&mut self, entry: &Entry, mime: &str, data: &str) {
        self.numbered_raster(entry, mime, data, None);
    }
    pub(crate) fn numbered_raster(
        &mut self,
        entry: &Entry,
        mime: &str,
        data: &str,
        number: Option<u32>,
    ) {
        if matches!(mime, "image/png" | "image/jpeg" | "image/webp")
            && !data.is_empty()
            && data.len() <= 11 * 1024 * 1024
        {
            self.add(entry, &format!("data:{mime};base64,{data}"), number);
        }
    }

    pub(crate) fn push(&mut self, entry: &Entry, source: &str) {
        self.add(entry, source, None);
    }
    fn add(&mut self, entry: &Entry, source: &str, number: Option<u32>) {
        let allowed = match entry.role {
            Some(ConversationRole::User) => true,
            Some(ConversationRole::Assistant) => source.starts_with("data:image/"),
            _ => false,
        };
        if !allowed
            || entry.id.is_empty()
            || entry.envelope.is_some()
            || entry.author.kind == AuthorKind::Peer
            || source.len() > 12 * 1024 * 1024
        {
            return;
        }
        self.keep((entry.id.clone(), source.to_owned(), number));
    }
    fn keep(&mut self, item: (String, String, Option<u32>)) {
        while self.0.len() >= 8
            || self.0.iter().map(|(_, s, _)| s.len()).sum::<usize>() + item.1.len()
                > 16 * 1024 * 1024
        {
            self.0.remove(0);
        }
        self.0.push(item);
    }
    pub(crate) fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.0.retain(|(id, ..)| keep(id));
    }
    /// Put images of an older page in front, except those known here.
    pub(crate) fn prepend(&mut self, mut older: Self) {
        older
            .0
            .retain(|(id, ..)| !self.0.iter().any(|(own, ..)| own == id));
        for item in std::mem::take(&mut self.0) {
            older.keep(item);
        }
        *self = older;
    }
}

/// Optional evidence from the selected history. No process arguments or reasoning text.
#[derive(Clone, Debug, Default)]
pub struct NativeContext {
    /// Observed model ID.
    pub model: Option<String>,
    /// Reported effort setting.
    pub effort: Option<String>,
    /// Native permission mode or approval policy.
    pub permissions: Option<String>,
    /// Sandbox policy type.
    pub sandbox: Option<String>,
    /// Last model input, not a sum over turns.
    pub input_tokens: Option<u64>,
    /// Reported model window in tokens.
    pub window: Option<u64>,
    /// Task identifiers mapped to short descriptions.
    pub shells: std::collections::BTreeMap<String, String>,
    /// Usage limits of the account, as recorded with the last turns.
    pub limits: NativeLimits,
}

impl NativeContext {
    pub(crate) fn label(value: &serde_json::Value) -> Option<String> {
        value
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 120 && !s.contains(char::is_control))
            .map(str::to_owned)
    }
}

/// What is used of one window of a usage limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeWindow {
    /// A model or a group of models, unless the limit applies to all of them.
    pub scope: Option<String>,
    /// Length of the window.
    pub minutes: Option<u32>,
    /// Whole percent, 0 to 100.
    pub used: u8,
    /// When the window starts anew, in Unix seconds.
    pub resets: Option<i64>,
    /// When the provider stated this, in Unix seconds.
    pub at: i64,
}

/// Usage limits of the subscription that a CLI is signed in with. Never an
/// account name or identifier, a token or an amount of money. Without windows
/// the account has no limits, or none are known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeLimits {
    /// Short native name of the plan.
    pub plan: Option<String>,
    /// In native order.
    pub windows: Vec<NativeWindow>,
}
impl NativeLimits {
    /// Take over what was stated later. It replaces all windows of the limits
    /// that it names, and everything if it names another plan.
    pub fn follow(&mut self, later: Self) {
        let other = later.plan.is_some() && self.plan.is_some() && later.plan != self.plan;
        let named = |old: &NativeWindow| later.windows.iter().any(|new| new.scope == old.scope);
        self.windows.retain(|old| !other && !named(old));
        self.windows.extend(later.windows);
        self.plan = later.plan.or(self.plan.take());
    }
}

/// An available model and its provider-specific reasoning levels.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct NativeModel {
    /// Value to pass back to the same backend when selecting this model.
    pub id: String,
    /// Native display name.
    pub label: String,
    /// Selectable reasoning effort values in native order.
    pub efforts: Vec<String>,
    /// Native default when switching to this model.
    pub default_effort: String,
}

/// Configured selection and available choices for one live session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct NativeModels {
    /// Configured model for subsequent turns, if reported.
    pub model: Option<String>,
    /// Configured effort for subsequent turns, if reported.
    pub effort: Option<String>,
    /// Choices reported for this session's provider.
    pub choices: Vec<NativeModel>,
}

/// A step of a message that the agent is writing. The history gets the message
/// when it is complete, as an entry with the same ID.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LiveText {
    /// Native entry ID.
    pub message: String,
    /// `Entry::turn_id` of the entries of its turn, where the service says it.
    pub turn: Option<String>,
    /// What happened to it.
    pub step: LiveStep,
}
impl LiveText {
    /// Construct a step.
    pub fn new(message: &str, step: LiveStep) -> Self {
        Self {
            message: message.to_owned(),
            turn: None,
            step,
        }
    }
    /// Name the turn of the message.
    #[must_use]
    pub fn in_turn(mut self, turn: Option<&str>) -> Self {
        self.turn = turn.map(str::to_owned);
        self
    }
}
// Never the text: a debug line could end in a log.
impl std::fmt::Debug for LiveText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveText").finish_non_exhaustive()
    }
}

/// See [`LiveText`].
#[derive(Clone, PartialEq, Eq)]
pub enum LiveStep {
    /// The text up to now. A reader that never sees this step came later and
    /// lacks the beginning.
    Began(String),
    /// More text.
    Text(String),
    /// Nothing follows. An interrupted message can end without this step.
    Ended,
}

/// One enabled skill or command advertised by a native CLI or its service. Both
/// strings are display data. Neither the source path nor the instructions are
/// requested from the filesystem.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NativeSkill {
    /// Invocation name without a command prefix.
    pub name: String,
    /// A short, single-line description, or empty when unavailable.
    pub description: String,
    /// The backend says that it belongs to the project of the session.
    pub project: bool,
}

impl std::fmt::Debug for NativeSkill {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeSkill").finish_non_exhaustive()
    }
}

/// What a session works towards until it is met.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Goal {
    /// The agent goes on until it is met.
    pub active: bool,
    /// The words of the user, at most [`Goal::MAX`] characters of them.
    pub objective: Option<String>,
}
impl Goal {
    /// Characters of an objective that are returned.
    pub const MAX: usize = 2000;
    pub(crate) fn new(active: bool, objective: Option<&str>) -> Self {
        let objective = objective.map(str::trim).filter(|text| !text.is_empty());
        Self {
            active,
            objective: objective.map(|text| text.chars().take(Self::MAX).collect()),
        }
    }
}

/// One page of native conversation records and its exclusive cursor.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ReadPage {
    /// Matching text entries in conversation order.
    pub entries: Vec<Entry>,
    /// Position after the consumed page, including skipped non-text records.
    pub cursor: Cursor,
    /// More matching records remain (text or requested activity).
    pub has_more: bool,
    /// For a combined read, whether earlier text may exist. None means
    /// the adapter leaves a separate text read to the caller.
    pub earlier: Option<bool>,
    /// Latest native completion known in this page's history.
    pub completion: Option<TurnCompletion>,
    /// All native turn completions observed within this page's scanned range,
    /// in chronological order, when the backend exposes per-turn history.
    pub completions: Vec<TurnCompletion>,
    /// Dated child outcomes reported in the recent activity window.
    pub subagent_results: Vec<SubagentResult>,
    /// Dated activity events separate from tools, text and subagent runs.
    pub chat_events: Vec<ChatEvent>,
    /// Optional native activity separate from conversation text.
    pub activities: Vec<Activity>,
    /// Native images for opt-in local views.
    pub images: NativeImages,
    /// Historical observations, never a settings authority.
    pub context: NativeContext,
    /// With activity requested, an explicit background wait in the live turn.
    /// A running child alone does not establish this.
    pub waiting_for_background: bool,
    /// With activity requested, a final foreground reply during the current
    /// busy interval. A host may combine this with separate evidence of live
    /// workers. Discard when the session state or its timestamp changes.
    pub foreground_finished: bool,
}
impl ReadPage {
    /// Construct a page without native turn evidence.
    pub fn new(entries: Vec<Entry>, cursor: Cursor, has_more: bool) -> Self {
        Self {
            entries,
            cursor,
            has_more,
            earlier: None,
            completion: None,
            completions: vec![],
            subagent_results: vec![],
            chat_events: vec![],
            activities: vec![],
            images: NativeImages::default(),
            context: NativeContext::default(),
            waiting_for_background: false,
            foreground_finished: false,
        }
    }
}

/// For adapters with forward cursors only. Do not retain an entire transcript
/// to look up a page. An adapter with a native reverse read can do less work.
pub(crate) async fn earlier_pages<B: Backend + ?Sized>(
    backend: &B,
    session: &Session,
    before: &str,
    limit: usize,
) -> Result<Vec<Entry>> {
    let mut query = ReadQuery {
        limit: 1000,
        include_images: true,
        ..ReadQuery::default()
    };
    let mut previous = std::collections::VecDeque::new();
    loop {
        let page = backend.read(session, &query).await?;
        for entry in page.entries {
            if entry.id == before {
                return Ok(previous.into());
            }
            previous.push_back(entry);
            if previous.len() > limit {
                previous.pop_front();
            }
        }
        if !page.has_more || query.since.as_ref() == Some(&page.cursor) {
            return Err(crate::Error::cursor());
        }
        query.since = Some(page.cursor);
    }
}

/// Minimal adapter for a native agent. No terminal I/O or lifecycle management.
///
/// Implementations must not answer approvals, start/stop daemons, infer PIDs from
/// cwd, retry delivery, or log message text. Dropping an operation cancels only
/// that operation; an already submitted message cannot be taken back.
/// Use existing native interfaces and data only: do not install hooks/plugins,
/// inject integration settings/instructions, wrap or instrument agent processes,
/// or require a special launch path. Missing native capabilities are unsupported.
#[async_trait::async_trait]
pub trait Backend: Send + Sync {
    /// Stable lowercase backend identifier.
    fn kind(&self) -> &str;
    /// Whether native status can eventually prove idle or blocked. Passive
    /// history adapters return false so wait/ask fail instead of waiting for
    /// a state transition they cannot observe. Discovery/watch/read still work.
    fn observes_state(&self) -> bool {
        true
    }
    /// Whether `id` can be resolved directly via [`Self::session`] without
    /// enumerating the full catalog first.
    fn supports_direct_lookup(&self, id: &str) -> bool {
        uuid::Uuid::parse_str(id).is_ok()
    }
    /// Current availability and interface diagnostics, rechecked on every call.
    async fn info(&self) -> BackendInfo;
    /// List sessions according to the protocol filters.
    async fn list(&self, input: &SessionListInput) -> Result<Vec<Session>>;
    /// Read a canonical native ID, without fuzzy matching or changing it.
    async fn session(&self, id: &str) -> Result<Session>;
    /// Submit the rendered message exactly once.
    async fn deliver(
        &self,
        session: &Session,
        rendered: &str,
        options: &DeliverOptions,
    ) -> Result<Delivered>;
    /// Save the conversation's current end position.
    async fn position(&self, session: &Session) -> Result<Cursor>;
    /// Read matching text/activity and preserve exclusive cursor semantics,
    /// including skipped rows. Mutable activity may be repeated with the same
    /// ID while the cursor stays before its native record; never consume partial
    /// conversation text or report has_more without cursor progress. A failure
    /// tells by [`Error::is_unrecorded`](crate::Error::is_unrecorded) whether
    /// there surely is no history yet.
    async fn read(&self, session: &Session, query: &ReadQuery) -> Result<ReadPage>;
    /// Up to `limit` messages before a known record, in conversation order.
    /// An absent anchor is an error. A page is text only and never polled.
    async fn earlier(&self, session: &Session, before: &str, limit: usize) -> Result<Vec<Entry>> {
        earlier_pages(self, session, before, limit).await
    }
    /// Experimental, read-only selection and catalog for one loaded session.
    async fn models(&self, _session: &Session) -> Result<NativeModels> {
        Err(crate::Error::new(
            ErrorCode::Unsupported,
            "Model selection is unavailable",
        ))
    }
    /// Experimental, explicit change for subsequent turns of this session only.
    /// An error with `request_sent` set must never be retried automatically.
    async fn set_model(&self, _session: &Session, _model: &str, _effort: &str) -> Result<()> {
        Err(crate::Error::new(
            ErrorCode::Unsupported,
            "Model selection is unavailable",
        ))
    }
    /// Experimental, read-only goal. None means no reliable evidence.
    /// Claude reports the last recorded goal state, which can include a paused
    /// goal. Evaluation text is not returned.
    async fn goal(&self, _session: &Session) -> Result<Option<Goal>> {
        Ok(None)
    }
    /// Experimental, read-only metadata of the skills and commands for the
    /// session's workspace. Claude starts a process in that directory for it,
    /// which loads the settings of the project: only ask where the user already
    /// runs Claude. An empty native list is distinct from an unsupported
    /// operation.
    async fn skills(&self, _session: &Session) -> Result<Vec<NativeSkill>> {
        Err(crate::Error::new(
            ErrorCode::Unsupported,
            "This backend does not report skills",
        ))
    }
    /// Whether [`Self::limits`] has a source. Asks nobody.
    fn reports_limits(&self) -> bool {
        false
    }
    /// Experimental: ask once for the usage limits of the signed-in account.
    /// This may start the native CLI for the question, without a model turn, a
    /// session or the user's hooks, and returns when it is gone. Dropping it
    /// kills the CLI, which could just renew its login. Do not ask often.
    async fn limits(&self) -> Result<NativeLimits> {
        Err(crate::Error::new(
            ErrorCode::Unsupported,
            "This backend does not report usage limits",
        ))
    }
    /// Follow what a running session writes, until the receiver is dropped or
    /// the service ends the connection. Neither changes the session.
    async fn live_text(&self, _session: &Session) -> Result<tokio::sync::mpsc::Receiver<LiveText>> {
        Err(crate::Error::new(
            ErrorCode::Unsupported,
            "This backend does not report text before it is complete",
        ))
    }
    /// Cheap read-only history revision. None means that no reliable change
    /// hint exists; consumers must read normally. Never a conversation cursor.
    /// A hint must change when any observed history or completion can change;
    /// discovery state alone is not sufficient. Returning None is always safe.
    async fn history_revision(&self, _session: &Session) -> Result<Option<String>> {
        Ok(None)
    }
    /// Experimental: read native model token usage after an exclusive usage
    /// cursor. Implementations read existing native records only and return
    /// `Unsupported` when the agent does not record usage.
    async fn usage(
        &self,
        _session: &Session,
        _since: Option<&Cursor>,
    ) -> Result<crate::usage::UsagePage> {
        Err(crate::Error::new(
            ErrorCode::Unsupported,
            "This backend does not report token usage",
        ))
    }
    /// Check read-only whether a previously queued `backend_message_id` is
    /// still waiting in the backend's native queue. `Ok(None)` means queue
    /// inspection is not natively observable.
    async fn is_queued(
        &self,
        _session: &Session,
        _backend_message_id: &str,
    ) -> Result<Option<bool>> {
        Ok(None)
    }
    /// Check read-only whether a vanished or offline session recorded an
    /// explicit native continuation to a successor session address.
    async fn continuation(&self, _session_id: &str) -> Result<Option<Address>> {
        Ok(None)
    }
    /// Optional push/wakeup trigger stream for accelerating `Watch`.
    /// Dropping the returned receiver stops any adapter-owned trigger task.
    fn watch_triggers(&self) -> Option<tokio::sync::mpsc::Receiver<WatchTrigger>> {
        None
    }
    /// Detect the calling session if this backend has native identity evidence.
    async fn identity(&self) -> Result<Option<Session>> {
        Ok(None)
    }
}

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
    /// Latest native completion known in this page's history.
    pub completion: Option<TurnCompletion>,
    /// All native turn completions observed within this page's scanned range,
    /// in chronological order, when the backend exposes per-turn history.
    pub completions: Vec<TurnCompletion>,
    /// Optional native activity separate from conversation text.
    pub activities: Vec<Activity>,
}
impl ReadPage {
    /// Construct a page without native turn evidence.
    pub fn new(entries: Vec<Entry>, cursor: Cursor, has_more: bool) -> Self {
        Self {
            entries,
            cursor,
            has_more,
            completion: None,
            completions: vec![],
            activities: vec![],
        }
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
    /// conversation text or report has_more without cursor progress.
    async fn read(&self, session: &Session, query: &ReadQuery) -> Result<ReadPage>;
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

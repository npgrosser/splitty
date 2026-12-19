use crate::*;
use std::collections::BTreeMap;

/// Selectable data events. Control and error events always remain visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum WatchEventType {
    /// A session appeared.
    #[serde(rename = "session.added")]
    SessionAdded,
    /// A session changed.
    #[serde(rename = "session.changed")]
    SessionChanged,
    /// A session disappeared.
    #[serde(rename = "session.removed")]
    SessionRemoved,
    /// New conversation text.
    #[serde(rename = "entry.added")]
    EntryAdded,
    /// Native tool or reasoning activity.
    #[serde(rename = "activity.added")]
    ActivityAdded,
    /// Native turn completion, including failure and interruption.
    #[serde(rename = "turn.completed")]
    TurnCompleted,
}
/// Strict state filter; unlike output states, typos are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WatchStatus {
    /// Waiting for work.
    Idle,
    /// Working.
    Busy,
    /// Waiting for human input.
    Waiting,
    /// No longer present.
    Offline,
    /// Native failure state.
    Failed,
    /// No native state evidence.
    Unknown,
}
impl WatchStatus {
    /// Corresponding normalized state.
    pub fn status(self) -> Status {
        match self {
            Self::Idle => Status::Idle,
            Self::Busy => Status::Busy,
            Self::Waiting => Status::Waiting,
            Self::Offline => Status::Offline,
            Self::Failed => Status::Failed,
            Self::Unknown => Status::Unknown,
        }
    }
}
/// Strict filter for completed turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WatchOutcome {
    /// Successful native completion.
    Completed,
    /// Native failure.
    Failed,
    /// Native interruption.
    Interrupted,
    /// Completion with an unknown result.
    Unknown,
}
impl WatchOutcome {
    /// Corresponding native outcome.
    pub fn outcome(self) -> Outcome {
        match self {
            Self::Completed => Outcome::Completed,
            Self::Failed => Outcome::Failed,
            Self::Interrupted => Outcome::Interrupted,
            Self::Unknown => Outcome::Unknown,
        }
    }
}

/// Consumer-owned receipt for a single send attempt. Contains no message text.
///
/// Can be persisted by a caller and supplied later to `attempt/inspect` or
/// `attempt/follow` to observe delivery, turn binding and outcome read-only,
/// without ever resending the message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SendReceipt {
    /// Receipt format version.
    pub v: Version,
    /// Exact canonical target session address.
    pub to: Address,
    /// Sender-generated UUIDv7 placed in the envelope.
    pub message_id: String,
    /// Whether an in-band agentctl envelope was rendered.
    pub envelope_used: bool,
    /// UTC RFC 3339 handoff timestamp.
    pub sent_at: String,
    /// Strongest transport evidence recorded at submission time.
    pub transport: TransportEvidence,
    /// Native queue or inbox message ID returned by the backend, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_message_id: Option<String>,
    /// Optional application conversation label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// Exclusive history cursor saved before sending, when readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_send_cursor: Option<Cursor>,
    /// Last native turn ID observed before sending, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_send_turn_id: Option<String>,
    /// Consumer-updated read cursor for resuming read-only observation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_cursor: Option<Cursor>,
    /// Native entry ID once the message was observed in target history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_entry_id: Option<String>,
    /// Native turn ID once the observed entry was bound to a turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_turn_id: Option<String>,
}
impl Default for SendReceipt {
    fn default() -> Self {
        Self {
            v: Version,
            to: Address("unknown:0".into()),
            message_id: String::new(),
            envelope_used: true,
            sent_at: String::new(),
            transport: TransportEvidence::Uncertain,
            backend_message_id: None,
            thread: None,
            pre_send_cursor: None,
            pre_send_turn_id: None,
            resume_cursor: None,
            observed_entry_id: None,
            observed_turn_id: None,
        }
    }
}
impl SendReceipt {
    /// Construct a send receipt without optional correlation anchors.
    pub fn new(
        to: Address,
        message_id: impl Into<String>,
        envelope_used: bool,
        sent_at: impl Into<String>,
        transport: TransportEvidence,
    ) -> Self {
        Self {
            v: Version,
            to,
            message_id: message_id.into(),
            envelope_used,
            sent_at: sent_at.into(),
            transport,
            backend_message_id: None,
            thread: None,
            pre_send_cursor: None,
            pre_send_turn_id: None,
            resume_cursor: None,
            observed_entry_id: None,
            observed_turn_id: None,
        }
    }
    /// Construct a send receipt from a successful `message/send` output.
    pub fn from_send(output: &MessageSendOutput) -> Self {
        let transport = match output.delivery {
            Delivery::Queued | Delivery::Delivered => TransportEvidence::Queued,
            Delivery::Accepted => TransportEvidence::Accepted,
            Delivery::Unknown => TransportEvidence::Uncertain,
        };
        let mut receipt = Self::new(
            output.to.clone(),
            output.message_id.clone(),
            output.envelope_used.unwrap_or(true),
            output.sent_at.clone(),
            transport,
        );
        receipt.backend_message_id = output.backend_message_id.clone();
        receipt.thread = output.thread.clone();
        receipt.pre_send_cursor = output.cursor.clone();
        receipt.pre_send_turn_id = output.pre_send_turn_id.clone();
        receipt
    }
    /// Construct an uncertain receipt from a send error when `request_sent` is true.
    pub fn from_error(error: &Error, envelope_used: bool) -> Option<Self> {
        if !error.request_sent {
            return None;
        }
        let to = error.to.clone()?;
        let message_id = error.message_id.clone()?;
        let sent_at = error.sent_at.clone().filter(|s| !s.is_empty())?;
        let mut receipt = Self::new(
            to,
            message_id,
            envelope_used,
            sent_at,
            TransportEvidence::Uncertain,
        );
        receipt.pre_send_cursor = error.cursor.clone();
        Some(receipt)
    }
}
impl Validate for SendReceipt {
    fn validate(&self) -> Result<(), InputError> {
        if !valid_message_id(&self.message_id) {
            return Err(InputError::new("receipt.message_id", "Expected UUIDv7"));
        }
        if self.sent_at.is_empty() {
            return Err(InputError::new(
                "receipt.sent_at",
                "Timestamp must not be empty",
            ));
        }
        if self.thread.as_ref().is_some_and(|t| !valid_thread(t)) {
            return Err(InputError::new(
                "receipt.thread",
                "Invalid conversation label",
            ));
        }
        if self
            .pre_send_cursor
            .as_ref()
            .is_some_and(|c| c.as_str().len() > 4096)
        {
            return Err(InputError::new(
                "receipt.pre_send_cursor",
                "Cursor exceeds 4096 bytes",
            ));
        }
        if self
            .resume_cursor
            .as_ref()
            .is_some_and(|c| c.as_str().len() > 4096)
        {
            return Err(InputError::new(
                "receipt.resume_cursor",
                "Cursor exceeds 4096 bytes",
            ));
        }
        Ok(())
    }
}

/// Consumer-owned replay position. Contains no message or tool text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct WatchCheckpoint {
    /// Checkpoint format version.
    pub v: Version,
    /// Native per-session history positions.
    pub cursors: BTreeMap<Address, Cursor>,
    /// Last consumed native completion, for deduplication.
    #[serde(default)]
    pub completions: BTreeMap<Address, Completion>,
}

fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}
fn present_authors<'de, D>(deserializer: D) -> Result<Option<Vec<AuthorKind>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let values = Vec::<String>::deserialize(deserializer)?;
    values
        .into_iter()
        .map(|s| match s.as_str() {
            "assistant" => Ok(AuthorKind::Assistant),
            "human" => Ok(AuthorKind::Human),
            "peer" => Ok(AuthorKind::Peer),
            "unknown" => Ok(AuthorKind::Unknown),
            _ => Err(serde::de::Error::custom("Unknown author filter")),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// Policy for sending to a busy session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SendIfBusy {
    /// Queue the message.
    Queue,
    /// Return busy without sending.
    Fail,
}
/// Policy for asking a busy session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AskIfBusy {
    /// Wait before sending.
    Wait,
    /// Queue despite possible response mixing.
    Queue,
    /// Return busy without sending.
    Fail,
}
/// Whether to render a protocol header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EnvelopeMode {
    /// Render an in-band header.
    Auto,
    /// Send unchanged text without delivery correlation.
    None,
}

/// Shared validation for every operation input.
pub trait Validate {
    /// Validate fields and cross-field constraints without I/O.
    fn validate(&self) -> Result<(), InputError>;
}

macro_rules! input {
    ($name:ident, $doc:literal, {$($(#[$attr:meta])* $field:ident : $ty:ty => $fd:literal),* $(,)?}) => {
        #[doc=$doc]
        #[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        #[non_exhaustive]
        pub struct $name {
            /// Optional requested protocol version (only 1 is supported).
            #[serde(default, deserialize_with="present", skip_serializing_if="Option::is_none")]
            pub v: Option<Version>,
            $(#[doc=$fd] $(#[$attr])* pub $field: $ty,)*
        }
        impl fmt::Debug for $name {
            fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {
                let mut out=f.debug_struct(stringify!($name));out.field("v",&self.v);
                $(debug_field!(out,self,$field);)*
                out.finish()
            }
        }
    }
}
macro_rules! debug_field {
    ($out:ident,$this:ident,text) => {
        $out.field("text_bytes", &$this.text.len());
    };
    ($out:ident,$this:ident,$field:ident) => {
        $out.field(stringify!($field), &$this.$field);
    };
}

input!(SessionListInput, "List sessions, tolerating individual backend outages.", {
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] backends: Option<Vec<String>> => "Backend filter; omitted means all configured backends.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] cwd: Option<String> => "Exact working-directory filter.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] include_offline: Option<bool> => "Include offline sessions; default false."
});
input!(SessionGetInput, "Resolve one exact session selector.", {session: String => "Session selector: `[backend:]id-or-name`."});
input!(SessionWaitInput, "Wait for a session to become idle.", {
    session: String => "Exact session selector.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] timeout_ms: Option<u64> => "Deadline in milliseconds; default 600000.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] fail_on_blocked: Option<bool> => "Return blocked instead of waiting for human action."
});
input!(SessionReadInput, "Read conversation text and optional native activity, never reasoning contents.", {
    session: String => "Exact session selector.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] since: Option<Cursor> => "Read after this cursor; mutually exclusive with last.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] last: Option<usize> => "Last N matching native records; defaults to one unless since or search is set.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] limit: Option<usize> => "Page size, 1 to 1000; default 100.",
    #[serde(default,deserialize_with="present_authors",skip_serializing_if="Option::is_none")] authors: Option<Vec<AuthorKind>> => "Optional author filter; omitted means all.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] search: Option<String> => "Case-insensitive literal search in text and requested activity details.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] include_activity: Option<bool> => "Include separate native activity records; default false."
});
input!(SessionWatchInput, "Stream the initial snapshot and subsequent changes.", {
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] backends: Option<Vec<String>> => "Optional backend filter.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] cwd: Option<String> => "Exact working-directory filter.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] include_offline: Option<bool> => "Include offline sessions; default false.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] sessions: Option<Vec<String>> => "Selectors resolved once before the first event.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] include_entries: Option<bool> => "Emit new entry.added events; default false.",
    #[serde(default,deserialize_with="present_authors",skip_serializing_if="Option::is_none")] authors: Option<Vec<AuthorKind>> => "Filter for new entries.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] timeout_ms: Option<u64> => "Optional watch lifetime; omitted means until dropped or cancelled.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] events: Option<Vec<WatchEventType>> => "Data-event filter; control/error events are always emitted.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] statuses: Option<Vec<WatchStatus>> => "Filter data events by the observed session state.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] outcomes: Option<Vec<WatchOutcome>> => "Select turn.completed outcomes; implies completion observation.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] once: Option<bool> => "End after the first matching data event after watch.ready.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] include_completions: Option<bool> => "Observe turn completions without emitting conversation text.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] include_activity: Option<bool> => "Emit separate native activity records.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] include_checkpoints: Option<bool> => "Emit changed consumer-owned checkpoints after drained observation batches.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] checkpoint: Option<WatchCheckpoint> => "Resume retained native history; does not replay unretained state changes."
});
input!(MessageSendInput, "Send once without waiting for a response.", {
    to: String => "Exact destination selector.",
    text: String => "Nonempty message text, without an envelope.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] if_busy: Option<SendIfBusy> => "Busy policy; default queue.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] resume: Option<bool> => "Explicitly allow the backend's resume option.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] envelope: Option<EnvelopeMode> => "Header policy; default auto.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] in_reply_to: Option<String> => "Optional UUIDv7 of the message being answered.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] thread: Option<String> => "Optional conversation label.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] client_message_id: Option<String> => "Optional caller-generated UUIDv7 for write-ahead receipt tracking."
});
input!(AttemptInspectInput, "Inspect the current delivery, turn binding and outcome of a prior send attempt read-only.", {
    receipt: SendReceipt => "Consumer-owned send receipt; never triggers a resend."
});
input!(AttemptFollowInput, "Follow a prior send attempt read-only until terminal outcome, timeout or blocked state.", {
    receipt: SendReceipt => "Consumer-owned send receipt; never triggers a resend.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] timeout_ms: Option<u64> => "Response deadline in milliseconds; default 600000.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] delivery_timeout_ms: Option<u64> => "Delivery observation deadline in milliseconds; default 30000.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] fail_on_blocked: Option<bool> => "Return blocked error when the session waits for human action."
});
input!(MessageAskInput, "Send once, confirm delivery, then wait for the responding turn.", {
    to: String => "Exact destination selector.",
    text: String => "Nonempty message text.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] if_busy: Option<AskIfBusy> => "Busy policy; default wait.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] resume: Option<bool> => "Explicit backend resume option.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] in_reply_to: Option<String> => "Optional UUIDv7 response reference.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] thread: Option<String> => "Optional conversation label.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] timeout_ms: Option<u64> => "Response deadline; default 600000 milliseconds.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] delivery_timeout_ms: Option<u64> => "Delivery confirmation deadline; default 30000 milliseconds.",
    #[serde(default,deserialize_with="present",skip_serializing_if="Option::is_none")] fail_on_blocked: Option<bool> => "Return blocked instead of waiting for human action."
});
input!(
    SelfGetInput,
    "Identify the calling agent session, if any.",
    {}
);
input!(
    SystemInfoInput,
    "Inspect backend availability without sending messages.",
    {}
);

fn selector(s: &str) -> Result<(), InputError> {
    if s.is_empty() {
        Err(InputError::new("session", "Selector must not be empty"))
    } else {
        Ok(())
    }
}
fn filters(backends: &Option<Vec<String>>) -> Result<(), InputError> {
    if backends
        .as_ref()
        .is_some_and(|v| v.iter().any(|s| !valid_backend(s)))
    {
        Err(InputError::new("backends", "Invalid backend identifier"))
    } else {
        Ok(())
    }
}
fn message(
    to: &str,
    text: &str,
    id: &Option<String>,
    thread: &Option<String>,
) -> Result<(), InputError> {
    selector(to)?;
    if text.is_empty() {
        return Err(InputError::new("text", "Message must not be empty"));
    }
    if id.as_ref().is_some_and(|s| !valid_message_id(s)) {
        return Err(InputError::new("in_reply_to", "Expected UUIDv7"));
    }
    if thread.as_ref().is_some_and(|s| !valid_thread(s)) {
        return Err(InputError::new("thread", "Invalid conversation label"));
    }
    Ok(())
}
impl Validate for SessionListInput {
    fn validate(&self) -> Result<(), InputError> {
        filters(&self.backends)
    }
}
impl Validate for SessionGetInput {
    fn validate(&self) -> Result<(), InputError> {
        selector(&self.session)
    }
}
impl Validate for SessionWaitInput {
    fn validate(&self) -> Result<(), InputError> {
        selector(&self.session)
    }
}
impl Validate for SessionReadInput {
    fn validate(&self) -> Result<(), InputError> {
        selector(&self.session)?;
        if self.since.is_some() && self.last.is_some() {
            return Err(InputError::new(
                "since",
                "since and last are mutually exclusive",
            ));
        }
        if self.last == Some(0) {
            return Err(InputError::new("last", "last must be positive"));
        }
        if self.limit.is_some_and(|n| !(1..=1000).contains(&n)) {
            return Err(InputError::new("limit", "limit must be between 1 and 1000"));
        }
        if self
            .search
            .as_ref()
            .is_some_and(|s| s.is_empty() || s.len() > 4096)
        {
            return Err(InputError::new(
                "search",
                "search must contain 1 to 4096 UTF-8 bytes",
            ));
        }
        Ok(())
    }
}
impl Validate for SessionWatchInput {
    fn validate(&self) -> Result<(), InputError> {
        filters(&self.backends)?;
        if let Some(sessions) = &self.sessions {
            if sessions.is_empty() {
                return Err(InputError::new(
                    "sessions",
                    "Expected at least one selector",
                ));
            }
            for s in sessions {
                selector(s)?;
            }
        }
        if self.events.as_ref().is_some_and(Vec::is_empty)
            || self.statuses.as_ref().is_some_and(Vec::is_empty)
            || self.outcomes.as_ref().is_some_and(Vec::is_empty)
        {
            return Err(InputError::new(
                "filters",
                "Watch filter lists must not be empty",
            ));
        }
        if let Some(checkpoint) = &self.checkpoint
            && (checkpoint.cursors.len() > 10_000
                || checkpoint.completions.len() > 10_000
                || checkpoint.cursors.values().any(|c| c.as_str().len() > 4096)
                || checkpoint
                    .completions
                    .keys()
                    .any(|id| !checkpoint.cursors.contains_key(id)))
        {
            return Err(InputError::new(
                "checkpoint",
                "Invalid or oversized watch checkpoint",
            ));
        }
        Ok(())
    }
}
impl Validate for MessageSendInput {
    fn validate(&self) -> Result<(), InputError> {
        message(&self.to, &self.text, &self.in_reply_to, &self.thread)?;
        if self
            .client_message_id
            .as_ref()
            .is_some_and(|s| !valid_message_id(s))
        {
            return Err(InputError::new("client_message_id", "Expected UUIDv7"));
        }
        Ok(())
    }
}
impl Validate for AttemptInspectInput {
    fn validate(&self) -> Result<(), InputError> {
        self.receipt.validate()
    }
}
impl Validate for AttemptFollowInput {
    fn validate(&self) -> Result<(), InputError> {
        self.receipt.validate()
    }
}
impl Validate for MessageAskInput {
    fn validate(&self) -> Result<(), InputError> {
        message(&self.to, &self.text, &self.in_reply_to, &self.thread)
    }
}
impl Validate for SelfGetInput {
    fn validate(&self) -> Result<(), InputError> {
        Ok(())
    }
}
impl Validate for SystemInfoInput {
    fn validate(&self) -> Result<(), InputError> {
        Ok(())
    }
}

impl SessionGetInput {
    /// Select a session by exact selector.
    pub fn new(session: impl Into<String>) -> Self {
        Self {
            session: session.into(),
            ..Self::default()
        }
    }
}
impl SessionWaitInput {
    /// Select a session to await.
    pub fn new(session: impl Into<String>) -> Self {
        Self {
            session: session.into(),
            ..Self::default()
        }
    }
}
impl SessionReadInput {
    /// Select a session to read.
    pub fn new(session: impl Into<String>) -> Self {
        Self {
            session: session.into(),
            ..Self::default()
        }
    }
}
impl SessionWatchInput {
    /// Enable or disable new-entry events.
    pub fn include_entries(mut self, enabled: bool) -> Self {
        self.include_entries = Some(enabled);
        self
    }
}
impl MessageSendInput {
    /// Build a message with the default queue policy.
    pub fn new(to: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            to: to.into(),
            text: text.into(),
            ..Self::default()
        }
    }
}
impl AttemptInspectInput {
    /// Inspect one send receipt read-only.
    pub fn new(receipt: SendReceipt) -> Self {
        Self { v: None, receipt }
    }
}
impl AttemptFollowInput {
    /// Follow one send receipt read-only until completion, timeout or block.
    pub fn new(receipt: SendReceipt) -> Self {
        Self {
            v: None,
            receipt,
            timeout_ms: None,
            delivery_timeout_ms: None,
            fail_on_blocked: None,
        }
    }
    /// Set the overall response deadline in milliseconds.
    pub fn timeout_ms(mut self, ms: u64) -> Self {
        self.timeout_ms = Some(ms);
        self
    }
}
impl MessageAskInput {
    /// Build an ask with the default wait policy and deadlines.
    pub fn new(to: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            to: to.into(),
            text: text.into(),
            ..Self::default()
        }
    }
    /// Set the response timeout in milliseconds.
    pub fn timeout_ms(mut self, ms: u64) -> Self {
        self.timeout_ms = Some(ms);
        self
    }
}

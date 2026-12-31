use crate::*;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Object-valued extensions or error details.
pub type Object = Map<String, Value>;

/// Normalized state, with native text retained for diagnosis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SessionState {
    /// Current status.
    pub status: Status,
    /// Reason for waiting, if known.
    pub waiting_for: Option<WaitingFor>,
    /// Native diagnostic state.
    pub raw: Option<String>,
    /// Provenance of the observed state (direct live, transcript-inferred, cached, unknown).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<StateSource>,
    /// UTC RFC 3339 timestamp when the native state last changed, if reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    /// Safe bounded detail about the current wait or state, when natively available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// True when this state is retained across a backend outage or disconnect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale: Option<bool>,
}
impl SessionState {
    /// Construct a state without a native explanation.
    pub fn new(status: Status) -> Self {
        Self {
            status,
            waiting_for: None,
            raw: None,
            source: None,
            updated_at: None,
            detail: None,
            stale: None,
        }
    }
}

/// One running or retained native agent session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Session {
    /// Canonical identity.
    pub address: Address,
    /// Backend identifier.
    pub backend: String,
    /// Native session ID.
    pub id: String,
    /// Optional display name; never presumed unique.
    pub name: Option<String>,
    /// Native logical parent, not a fork source or OS process ancestor.
    /// None means no parent was established, not that this is definitely a root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Address>,
    /// Native agent nickname, distinct from the conversation title; not unique.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    /// Native agent profile/role, without inventing a cross-backend taxonomy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_role: Option<String>,
    /// Native working directory.
    pub cwd: Option<String>,
    /// Normalized state.
    pub state: SessionState,
    /// Agent process ID, never inferred from cwd.
    pub pid: Option<u32>,
    /// UTC RFC 3339 start time.
    pub started_at: Option<String>,
    /// UTC RFC 3339 update time.
    pub updated_at: Option<String>,
    /// Whether a messaging inbox is available.
    pub can_receive: bool,
    /// Whether conversation text can be read.
    pub can_read: bool,
    /// Native receive semantics when known (inbox vs queue vs none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receive_mode: Option<ReceiveMode>,
    /// Explicit native successor session when a transition replaced this ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continued_in: Option<Address>,
    /// Local observation for a direct child. Outside the agentctl v1 wire.
    #[serde(skip)]
    pub last_completion: Option<Completion>,
    /// Backend extensions, outside compatibility guarantees.
    pub ext: Object,
}
impl Session {
    /// Construct a minimal session. Capabilities default to false.
    pub fn new(address: Address, state: SessionState) -> Self {
        Self {
            backend: address.backend().into(),
            id: address.id().into(),
            address,
            state,
            name: None,
            parent: None,
            agent_name: None,
            agent_role: None,
            cwd: None,
            pid: None,
            started_at: None,
            updated_at: None,
            can_receive: false,
            can_read: false,
            receive_mode: None,
            continued_in: None,
            last_completion: None,
            ext: Object::new(),
        }
    }
}

/// Origin established by the native backend, not by message text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Author {
    /// Normalized origin.
    pub kind: AuthorKind,
    /// Whether the backend verified this origin.
    pub verified: bool,
}
impl Author {
    /// Construct an author classification.
    pub fn new(kind: AuthorKind, verified: bool) -> Self {
        Self { kind, verified }
    }
}

/// In-band unauthenticated sender claim. Never a permission grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Envelope {
    /// Envelope protocol version.
    pub protocol: Version,
    /// Sender-generated UUIDv7.
    pub id: String,
    /// Canonical sender address or `external`.
    pub from: String,
    /// Message being answered.
    pub in_reply_to: Option<String>,
    /// Application conversation label.
    pub thread: Option<String>,
}
impl Envelope {
    /// Construct a header without a response reference or label.
    pub fn new(id: impl Into<String>, from: impl Into<String>) -> Self {
        Self {
            protocol: Version,
            id: id.into(),
            from: from.into(),
            in_reply_to: None,
            thread: None,
        }
    }
}

/// One conversation text entry, excluding tools and reasoning.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Entry {
    /// Native entry ID.
    pub id: String,
    /// Canonical containing session.
    pub session: Address,
    /// Backend-established origin.
    pub author: Author,
    /// Conversation role independently of origin verification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<ConversationRole>,
    /// Assistant phase, if known.
    pub phase: Option<Phase>,
    /// Native turn ID, if known.
    pub turn_id: Option<String>,
    /// Text after native wrapper and envelope removal.
    pub text: String,
    /// UTC RFC 3339 entry time, if known.
    pub at: Option<String>,
    /// Parsed unauthenticated header.
    pub envelope: Option<Envelope>,
}
impl Entry {
    /// Construct an entry without phase, turn, time or envelope.
    pub fn new(
        id: impl Into<String>,
        session: Address,
        author: Author,
        text: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            session,
            author,
            role: None,
            phase: None,
            turn_id: None,
            at: None,
            envelope: None,
            text: text.into(),
        }
    }
    /// Whether this entry represents a user/peer prompt rather than an assistant reply.
    pub fn is_user_input(&self) -> bool {
        match self.role {
            Some(ConversationRole::User) => true,
            Some(ConversationRole::Assistant | ConversationRole::System) => false,
            _ => self.author.kind != AuthorKind::Assistant,
        }
    }
}
impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("id", &self.id)
            .field("session", &self.session)
            .field("author", &self.author)
            .field("phase", &self.phase)
            .field("text_bytes", &self.text.len())
            .finish_non_exhaustive()
    }
}

/// Native turn result, independently of its conversation text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Completion {
    /// Native turn identity, if exposed.
    pub turn_id: Option<String>,
    /// Native outcome; idle alone is not completion.
    pub outcome: Outcome,
    /// Native completion time, if exposed.
    pub completed_at: Option<String>,
}
impl Completion {
    /// Construct native completion evidence.
    pub fn new(turn_id: Option<String>, outcome: Outcome, completed_at: Option<String>) -> Self {
        Self {
            turn_id,
            outcome,
            completed_at,
        }
    }
}

/// A dated native result of work delegated in the selected conversation.
/// Used by Splitty's private frame only. Contains no answer or tool payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentResult {
    /// Native event identity within the conversation, distinct from the child.
    pub id: String,
    /// Exact child identity. Availability and parentage must be checked separately.
    pub agent: Address,
    /// Display label only.
    pub name: String,
    /// UTC RFC 3339 event time.
    pub at: String,
    /// Result of this run.
    pub outcome: Outcome,
    /// Elapsed time reported by the provider for this run, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

/// A provider observation in the recent conversation, outside agentctl v1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatEvent {
    /// Identity of this occurrence within its conversation.
    pub id: String,
    /// Time of the native record in RFC 3339.
    pub at: String,
    /// Only typed metadata. No command, output or error body.
    #[serde(flatten)]
    pub kind: ChatEventKind,
}

/// Recorded transitions that help explain the next chat message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatEventKind {
    /// A background shell command reported its final outcome.
    Background {
        /// Description from the launch, when available.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Native result.
        outcome: Outcome,
        /// Nonzero status reported for a failure.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
    },
    /// The whole turn ended unsuccessfully.
    Turn {
        /// Failure or interruption.
        outcome: Outcome,
        /// Native turn identity for providers with a coarse completion clock.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
    },
    /// A user decision recorded with a tool result.
    Permission {
        /// Whether permission was granted.
        granted: bool,
    },
    /// The provider reported a declined command without identifying the actor.
    CommandDeclined,
    /// The provider reduced the conversation context.
    Compaction,
    /// A review began.
    ReviewStarted,
    /// A review ended.
    ReviewEnded,
    /// A newer host can send kinds this reader does not display.
    #[serde(other)]
    Unknown,
}

/// Tool activity or the presence of native reasoning, separate from text entries.
/// Reasoning content is never exported. Details may contain tool input/output.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Activity {
    /// Stable activity record identity within its session.
    pub id: String,
    /// Native session.
    pub session: Address,
    /// Kind of activity.
    pub kind: ActivityKind,
    /// Native lifecycle evidence.
    pub status: ActivityStatus,
    /// Tool name or a short descriptive label.
    pub name: String,
    /// Related native tool call identity.
    pub call_id: Option<String>,
    /// Native turn identity.
    pub turn_id: Option<String>,
    /// Native timestamp.
    pub at: Option<String>,
    /// Bounded tool input/output; never reasoning content.
    pub detail: Option<String>,
    /// Whether the detail exceeded its retained size limit.
    pub truncated: bool,
}
impl Activity {
    /// Construct an activity without native references or detail.
    pub fn new(
        id: impl Into<String>,
        session: Address,
        kind: ActivityKind,
        status: ActivityStatus,
        name: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            session,
            kind,
            status,
            name: name.into(),
            call_id: None,
            turn_id: None,
            at: None,
            detail: None,
            truncated: false,
        }
    }
    /// Retain at most 64 KiB of detail on a UTF-8 boundary.
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        if self.kind == ActivityKind::Reasoning {
            return self;
        }
        let mut detail = detail.into();
        if detail.len() > 65_536 {
            let mut end = 65_536;
            while !detail.is_char_boundary(end) {
                end -= 1;
            }
            detail.truncate(end);
            self.truncated = true;
        }
        self.detail = Some(detail);
        self
    }
}
impl fmt::Debug for Activity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Activity")
            .field("id", &self.id)
            .field("session", &self.session)
            .field("kind", &self.kind)
            .field("status", &self.status)
            .field("detail_bytes", &self.detail.as_ref().map(String::len))
            .finish_non_exhaustive()
    }
}

/// A responding turn's assistant text and outcome.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Reply {
    /// Last final assistant text, otherwise last assistant text.
    pub text: String,
    /// Native turn result, or unknown.
    pub outcome: Outcome,
    /// New assistant entries after the correlated input.
    pub entries: Vec<Entry>,
    /// Native response turn ID.
    pub turn_id: Option<String>,
    /// UTC RFC 3339 completion time.
    pub completed_at: Option<String>,
}
impl fmt::Debug for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reply")
            .field("text_bytes", &self.text.len())
            .field("outcome", &self.outcome)
            .field("entries", &self.entries)
            .field("turn_id", &self.turn_id)
            .field("completed_at", &self.completed_at)
            .finish()
    }
}
impl Reply {
    /// Construct a response, selecting its text from final entries first.
    pub fn new(
        entries: Vec<Entry>,
        outcome: Outcome,
        turn_id: Option<String>,
        completed_at: Option<String>,
    ) -> Self {
        let text = entries
            .iter()
            .rev()
            .find(|e| e.phase == Some(Phase::Final))
            .or_else(|| entries.last())
            .map(|e| e.text.clone())
            .unwrap_or_default();
        Self {
            text,
            outcome,
            entries,
            turn_id,
            completed_at,
        }
    }
}

/// A backend problem without message contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BackendProblem {
    /// Stable error classification.
    pub code: ErrorCode,
    /// Human-readable diagnosis.
    pub message: String,
}
impl BackendProblem {
    /// Construct a backend diagnosis.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
/// Current backend availability. Rechecked by long-lived library instances.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BackendStatus {
    /// Backend identifier.
    pub backend: String,
    /// Whether this backend currently responds.
    pub available: bool,
    /// Installed version.
    pub version: Option<String>,
    /// Compatibility assessment.
    pub compat: Option<Compat>,
    /// Current failure, if any.
    pub problem: Option<BackendProblem>,
}
impl BackendStatus {
    /// Construct an available backend without a known version.
    pub fn available(backend: impl Into<String>) -> Self {
        Self {
            backend: backend.into(),
            available: true,
            version: None,
            compat: None,
            problem: None,
        }
    }
    /// Construct an unavailable backend.
    pub fn unavailable(
        backend: impl Into<String>,
        code: ErrorCode,
        message: impl Into<String>,
    ) -> Self {
        Self {
            backend: backend.into(),
            available: false,
            version: None,
            compat: None,
            problem: Some(BackendProblem {
                code,
                message: message.into(),
            }),
        }
    }
}
/// Whether an operation exists and the weakest interface it relies on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct OperationInfo {
    /// Whether the backend implements this operation.
    pub supported: bool,
    /// Interface stability.
    pub stability: Option<Stability>,
}
impl OperationInfo {
    /// Describe an implemented operation.
    pub fn supported(stability: Stability) -> Self {
        Self {
            supported: true,
            stability: Some(stability),
        }
    }
}
/// Backend diagnostic details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BackendInfo {
    /// Availability and installed version.
    #[serde(flatten)]
    pub status: BackendStatus,
    /// Executable path or name.
    pub executable: Option<String>,
    /// Exact versions with recorded compatibility checks.
    pub tested_versions: Vec<String>,
    /// Supported operations and their interface levels.
    pub operations: BTreeMap<String, OperationInfo>,
}
impl BackendInfo {
    /// Construct minimal diagnostic information.
    pub fn new(status: BackendStatus) -> Self {
        Self {
            status,
            executable: None,
            tested_versions: vec![],
            operations: BTreeMap::new(),
        }
    }
}
/// Identity of the caller, or explicit absence outside a known session.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SelfInfo {
    /// Whether a native identity was found.
    pub in_session: bool,
    /// Backend identifier.
    pub backend: Option<String>,
    /// Canonical sender address.
    pub address: Option<Address>,
    /// Current session snapshot.
    pub session: Option<Session>,
}
/// Lossless wire representation of a library failure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Error {
    /// Stable classification.
    pub code: ErrorCode,
    /// Human-readable explanation without message or credential contents.
    pub message: String,
    /// A later manually initiated attempt may succeed.
    pub retryable: bool,
    /// Message may already have reached the target; never resend automatically.
    pub request_sent: bool,
    /// Message ID once sending began.
    pub message_id: Option<String>,
    /// Position saved before sending.
    pub cursor: Option<Cursor>,
    /// Canonical target address once resolved and sending began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Address>,
    /// UTC RFC 3339 handoff time once sending began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// Structured diagnostic details.
    pub details: Object,
}
impl Error {
    /// Construct a failure before sending any message.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: false,
            request_sent: false,
            message_id: None,
            cursor: None,
            to: None,
            sent_at: None,
            details: Object::new(),
        }
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

macro_rules! output {
    ($name:ident,$doc:literal,{$($field:ident:$ty:ty=>$fd:literal),* $(,)?})=>{
        #[doc=$doc]
        #[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
        #[non_exhaustive]
        pub struct $name { /// Wire protocol version.
            pub v: Version, $(#[doc=$fd] pub $field:$ty,)* }
        impl $name { /// Construct an output with protocol version 1.
            pub fn new($($field:$ty),*)->Self {Self{v:Version,$($field),*}} }
    }
}
output!(SessionListOutput,"Sessions and per-backend availability.",{sessions:Vec<Session> =>"Matching sessions.",backends:Vec<BackendStatus> =>"Backend availability, including failures."});
output!(SessionGetOutput,"One resolved session.",{session:Session=>"Current session snapshot."});
output!(SessionWaitOutput,"A session that became idle.",{session:Session=>"Idle snapshot.",waited_ms:u64=>"Elapsed waiting time."});
/// A chronological page with optional activity and native completion evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SessionReadOutput {
    /// Protocol version.
    pub v: Version,
    /// Canonical session.
    pub session: Address,
    /// Conversation text, unchanged by activity support.
    pub entries: Vec<Entry>,
    /// Position after the consumed page.
    pub cursor: Cursor,
    /// More matching records remain.
    pub has_more: bool,
    /// Native activity, only included when requested.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub activities: Vec<Activity>,
    /// Latest native turn completion available at this reading position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion: Option<Completion>,
}
impl SessionReadOutput {
    /// Construct a text page.
    pub fn new(session: Address, entries: Vec<Entry>, cursor: Cursor, has_more: bool) -> Self {
        Self {
            v: Version,
            session,
            entries,
            cursor,
            has_more,
            activities: vec![],
            completion: None,
        }
    }
}
output!(SessionWatchOutput,"Final item in a watch stream.",{ended:WatchEnded=>"Normal termination reason.",watched_ms:u64=>"Elapsed lifetime."});
/// A message handed to its transport once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MessageSendOutput {
    /// Wire protocol version.
    pub v: Version,
    /// Sender UUIDv7.
    pub message_id: String,
    /// Canonical target.
    pub to: Address,
    /// Observed delivery evidence.
    pub delivery: Delivery,
    /// Native queue ID, if any.
    pub backend_message_id: Option<String>,
    /// Conversation label.
    pub thread: Option<String>,
    /// Position saved before sending, when readable.
    pub cursor: Option<Cursor>,
    /// UTC RFC 3339 transport handoff time.
    pub sent_at: String,
    /// Whether an in-band agentctl envelope was rendered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope_used: Option<bool>,
    /// Last known native turn ID before sending, if observable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_send_turn_id: Option<String>,
}
impl MessageSendOutput {
    /// Construct a message send output for protocol v1.
    pub fn new(
        message_id: String,
        to: Address,
        delivery: Delivery,
        backend_message_id: Option<String>,
        thread: Option<String>,
        cursor: Option<Cursor>,
        sent_at: String,
    ) -> Self {
        Self {
            v: Version,
            message_id,
            to,
            delivery,
            backend_message_id,
            thread,
            cursor,
            sent_at,
            envelope_used: None,
            pre_send_turn_id: None,
        }
    }
}
/// Confirmed delivery and the responding turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MessageAskOutput {
    /// Wire protocol version.
    pub v: Version,
    /// Sender UUIDv7.
    pub message_id: String,
    /// Canonical target.
    pub to: Address,
    /// Always delivered for successful asks.
    pub delivery: Delivery,
    /// Conversation label.
    pub thread: Option<String>,
    /// Assistant text and outcome.
    pub reply: Reply,
    /// Position after the response.
    pub cursor: Cursor,
    /// Native queue ID returned at submission, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_message_id: Option<String>,
    /// Causal attribution strength of the correlated reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<Attribution>,
    /// Competing user/peer entry IDs observed in the same turn or response window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub competing_entry_ids: Vec<String>,
    /// Updated consumer-owned send receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<SendReceipt>,
}
impl MessageAskOutput {
    /// Construct a message ask output for protocol v1.
    pub fn new(
        message_id: String,
        to: Address,
        delivery: Delivery,
        thread: Option<String>,
        reply: Reply,
        cursor: Cursor,
    ) -> Self {
        Self {
            v: Version,
            message_id,
            to,
            delivery,
            thread,
            reply,
            cursor,
            backend_message_id: None,
            attribution: None,
            competing_entry_ids: vec![],
            receipt: None,
        }
    }
}
/// Read-only inspection result for a prior send attempt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AttemptInspectOutput {
    /// Wire protocol version.
    pub v: Version,
    /// Updated send receipt for future read-only tracking.
    pub receipt: SendReceipt,
    /// Strongest transport submission evidence.
    pub transport: TransportEvidence,
    /// Observed backend queue state, when natively inspectable.
    pub queue: QueueState,
    /// Observed appearance in target history.
    pub history: HistoryEvidence,
    /// Causal strength linking this send attempt to any observed reply.
    pub attribution: Attribution,
    /// Observed turn outcome (separate from whether the underlying task is done).
    pub outcome: AttemptOutcome,
    /// Latest observed target session state, if reachable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_state: Option<SessionState>,
    /// Native entry ID where this message was observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_entry_id: Option<String>,
    /// Native turn ID bound to the observed entry, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_turn_id: Option<String>,
    /// Competing user/peer entries observed in the same turn or response window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub competing_entry_ids: Vec<String>,
    /// Explicit native successor address when a session transition replaced the target ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continued_in: Option<Address>,
    /// Observed assistant reply when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<Reply>,
    /// Human-readable diagnosis without message bodies or credentials.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnosis: Option<String>,
}
impl AttemptInspectOutput {
    /// Construct an initial attempt status snapshot.
    pub fn new(
        receipt: SendReceipt,
        transport: TransportEvidence,
        queue: QueueState,
        history: HistoryEvidence,
        attribution: Attribution,
        outcome: AttemptOutcome,
    ) -> Self {
        Self {
            v: Version,
            receipt,
            transport,
            queue,
            history,
            attribution,
            outcome,
            session_state: None,
            matched_entry_id: None,
            matched_turn_id: None,
            competing_entry_ids: vec![],
            continued_in: None,
            reply: None,
            diagnosis: None,
        }
    }
}
output!(ErrorOutput,"Wire error, used on stderr by the CLI.",{error:Error=>"Structured failure."});

/// Identity output, flattened to the v1 wire shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SelfGetOutput {
    /// Protocol version.
    pub v: Version,
    /// Detected identity.
    #[serde(flatten)]
    pub info: SelfInfo,
}
impl SelfGetOutput {
    /// Construct the versioned identity output.
    pub fn new(info: SelfInfo) -> Self {
        Self { v: Version, info }
    }
}
/// Read-only diagnostic output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SystemInfoOutput {
    /// Protocol version.
    pub v: Version,
    /// Library version.
    pub agentctl_version: String,
    /// Supported wire versions.
    pub protocol_versions: Vec<u8>,
    /// Per-backend diagnostics.
    pub backends: Vec<BackendInfo>,
    /// Caller identity.
    #[serde(rename = "self")]
    pub identity: SelfInfo,
}
impl SystemInfoOutput {
    /// Construct system information for protocol v1.
    pub fn new(version: impl Into<String>, backends: Vec<BackendInfo>, identity: SelfInfo) -> Self {
        Self {
            v: Version,
            agentctl_version: version.into(),
            protocol_versions: vec![VERSION],
            backends,
            identity,
        }
    }
}

/// Common event metadata, with a typed payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Event {
    /// Protocol version.
    pub v: Version,
    /// UTC RFC 3339 observation time.
    pub at: String,
    /// Typed event data.
    #[serde(flatten)]
    pub kind: EventKind,
}
impl Event {
    /// Construct an event with protocol version 1.
    pub fn new(at: impl Into<String>, kind: EventKind) -> Self {
        Self {
            v: Version,
            at: at.into(),
            kind,
        }
    }
    /// Stable event type name.
    pub fn r#type(&self) -> &str {
        self.kind.name()
    }
    /// Session identity for session-scoped events.
    pub fn session(&self) -> Option<&Address> {
        self.kind.session()
    }
}
/// Typed payload of a watch event. Unknown future events can be ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
#[non_exhaustive]
pub enum EventKind {
    /// A backend's availability changed.
    #[serde(rename = "backend.changed")]
    BackendChanged {
        /// Current backend state.
        backend_status: BackendStatus,
    },
    /// A matching session appeared.
    #[serde(rename = "session.added")]
    SessionAdded {
        /// Canonical identity.
        session: Address,
        /// Complete snapshot.
        snapshot: Session,
    },
    /// Relevant session fields changed.
    #[serde(rename = "session.changed")]
    SessionChanged {
        /// Canonical identity.
        session: Address,
        /// Complete snapshot.
        snapshot: Session,
        /// Changed stable fields.
        changed: Vec<SessionField>,
    },
    /// A matching session disappeared.
    #[serde(rename = "session.removed")]
    SessionRemoved {
        /// Canonical identity.
        session: Address,
    },
    /// Initial backend and session snapshot is complete.
    #[serde(rename = "watch.ready")]
    WatchReady,
    /// A message was observed in the conversation.
    #[serde(rename = "message.delivered")]
    MessageDelivered {
        /// Target identity.
        session: Address,
        /// Correlated sender UUIDv7.
        message_id: String,
    },
    /// A new conversation text entry appeared.
    #[serde(rename = "entry.added")]
    EntryAdded {
        /// Session identity.
        session: Address,
        /// New text entry.
        entry: Entry,
    },
    /// Native activity appeared or an in-progress record changed.
    #[serde(rename = "activity.added")]
    ActivityAdded {
        /// Session identity.
        session: Address,
        /// Native activity record.
        activity: Activity,
    },
    /// Safe replay position after all preceding records in a batch.
    #[serde(rename = "watch.checkpoint")]
    WatchCheckpoint {
        /// Consumer-owned checkpoint, with no message text.
        checkpoint: WatchCheckpoint,
    },
    /// Session-specific history failure; never silently resets a cursor.
    #[serde(rename = "session.problem")]
    SessionProblem {
        /// Session whose history could not be read.
        session: Address,
        /// Safe structured diagnosis.
        problem: BackendProblem,
    },
    /// A responding turn ended.
    #[serde(rename = "turn.completed")]
    TurnCompleted {
        /// Session identity.
        session: Address,
        /// Native turn outcome.
        outcome: Outcome,
        /// Native turn identity.
        turn_id: Option<String>,
    },
    /// A push trigger stream reconnected or overflowed and reconciled state.
    #[serde(rename = "watch.resynced")]
    WatchResynced {
        /// Backend whose event/trigger source resynchronized.
        backend: String,
        /// Safe machine-readable reason (e.g. `overflow`, `reconnected`, `lagged`).
        reason: String,
    },
    /// Event introduced by a newer compatible peer.
    #[serde(other)]
    Unknown,
}
impl EventKind {
    /// Stable wire event type.
    pub fn name(&self) -> &str {
        match self {
            Self::BackendChanged { .. } => "backend.changed",
            Self::SessionAdded { .. } => "session.added",
            Self::SessionChanged { .. } => "session.changed",
            Self::SessionRemoved { .. } => "session.removed",
            Self::WatchReady => "watch.ready",
            Self::MessageDelivered { .. } => "message.delivered",
            Self::EntryAdded { .. } => "entry.added",
            Self::ActivityAdded { .. } => "activity.added",
            Self::WatchCheckpoint { .. } => "watch.checkpoint",
            Self::SessionProblem { .. } => "session.problem",
            Self::TurnCompleted { .. } => "turn.completed",
            Self::WatchResynced { .. } => "watch.resynced",
            Self::Unknown => "unknown",
        }
    }
    /// Canonical session when applicable.
    pub fn session(&self) -> Option<&Address> {
        match self {
            Self::SessionAdded { session, .. }
            | Self::SessionChanged { session, .. }
            | Self::SessionRemoved { session }
            | Self::MessageDelivered { session, .. }
            | Self::EntryAdded { session, .. }
            | Self::ActivityAdded { session, .. }
            | Self::SessionProblem { session, .. }
            | Self::TurnCompleted { session, .. } => Some(session),
            _ => None,
        }
    }
}

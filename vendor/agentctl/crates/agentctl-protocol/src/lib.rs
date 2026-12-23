//! Transport-independent agentctl protocol v1. No runtime or I/O dependencies.
//!
//! Input objects reject unknown fields and preserve omitted fields on a JSON
//! round trip. Defaults are applied by the library, rather than by serde.
#![forbid(unsafe_code)]

mod inputs;
mod outputs;
pub use inputs::*;
pub use outputs::*;

use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

/// The supported wire protocol version.
pub const VERSION: u8 = 1;

/// Protocol version 1, serialized as the integer `1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
#[non_exhaustive]
pub struct Version;
impl TryFrom<u8> for Version {
    type Error = InputError;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        if value == VERSION {
            Ok(Self)
        } else {
            Err(InputError::new("v", "Unsupported protocol version"))
        }
    }
}
impl From<Version> for u8 {
    fn from(_: Version) -> Self {
        VERSION
    }
}

/// An invalid protocol value, without message text or credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct InputError {
    /// Field that failed validation.
    pub field: String,
    /// Human-readable explanation.
    pub message: String,
}
impl InputError {
    /// Construct a validation error.
    pub fn new(field: &str, message: &str) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
        }
    }
}
impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}
impl std::error::Error for InputError {}

/// Return whether a backend name has the protocol's ASCII identifier syntax.
pub fn valid_backend(value: &str) -> bool {
    value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A canonical session identity (`backend:native-id`). Never a display name.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
#[non_exhaustive]
pub struct Address(String);
impl Address {
    /// Build a canonical address from a backend and native session ID.
    pub fn new(backend: &str, id: &str) -> Result<Self, InputError> {
        format!("{backend}:{id}").parse()
    }
    /// Backend name.
    pub fn backend(&self) -> &str {
        self.0.split_once(':').expect("validated address").0
    }
    /// Native session ID.
    pub fn id(&self) -> &str {
        self.0.split_once(':').expect("validated address").1
    }
    /// Complete wire representation.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl FromStr for Address {
    type Err = InputError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (backend, id) = s
            .split_once(':')
            .ok_or_else(|| InputError::new("address", "Expected backend:id"))?;
        if !valid_backend(backend)
            || id.is_empty()
            || id.chars().any(|c| c.is_whitespace() || c == ':')
        {
            return Err(InputError::new("address", "Invalid canonical address"));
        }
        Ok(Self(s.into()))
    }
}
impl TryFrom<String> for Address {
    type Error = InputError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}
impl From<Address> for String {
    fn from(a: Address) -> Self {
        a.0
    }
}
impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Address").field(&self.0).finish()
    }
}

/// An opaque backend reading position. Only the originating backend decodes it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
#[non_exhaustive]
pub struct Cursor(String);
impl Cursor {
    /// Construct a nonempty opaque cursor.
    pub fn new(value: impl Into<String>) -> Result<Self, InputError> {
        let value = value.into();
        if value.is_empty() {
            return Err(InputError::new("cursor", "Cursor must not be empty"));
        }
        Ok(Self(value))
    }
    /// Opaque wire representation, suitable for storage or forwarding.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Cursor {
    type Error = InputError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        Self::new(s)
    }
}
impl From<Cursor> for String {
    fn from(c: Cursor) -> Self {
        c.0
    }
}
impl fmt::Debug for Cursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Cursor(..)")
    }
}

macro_rules! wire_enum {
    ($name:ident, $doc:literal, {$($variant:ident => $value:literal),+ $(,)?}) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[non_exhaustive]
        pub enum $name {
            $(#[doc = $value] #[serde(rename = $value)] $variant,)+
            /// A value introduced by a newer compatible peer.
            #[serde(rename="unknown",other)] Unknown,
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(match self { $(Self::$variant => $value,)+ Self::Unknown => "unknown" })
            }
        }
    };
}
wire_enum!(Status, "Normalized session state.", {Idle=>"idle", Busy=>"busy", Waiting=>"waiting", Offline=>"offline", Failed=>"failed"});
wire_enum!(StateSource, "Provenance of the observed session state.", {Direct=>"direct", Transcript=>"transcript", Cached=>"cached"});
wire_enum!(WaitingFor, "Reason a session is blocked.", {Permission=>"permission", UserInput=>"user_input", Other=>"other"});
wire_enum!(ReceiveMode, "Native message delivery mechanism supported by a session.", {None=>"none", Inbox=>"inbox", Queue=>"queue"});
wire_enum!(AuthorKind, "Origin established by the backend, independently of an envelope.", {Assistant=>"assistant", Human=>"human", Peer=>"peer"});
wire_enum!(ConversationRole, "Conversation role independently of origin verification.", {User=>"user", Assistant=>"assistant", System=>"system"});
wire_enum!(Phase, "Assistant text phase.", {Commentary=>"commentary", Partial=>"partial", Final=>"final", Summary=>"summary"});
wire_enum!(Delivery, "Strongest delivery evidence observed.", {Accepted=>"accepted", Queued=>"queued", Delivered=>"delivered"});
wire_enum!(TransportEvidence, "Strongest transport submission evidence for a send attempt.", {Uncertain=>"uncertain", Accepted=>"accepted", Queued=>"queued"});
wire_enum!(QueueState, "Observed presence of a queued send attempt in the backend queue.", {InQueue=>"in_queue", NotInQueue=>"not_in_queue", NotObservable=>"not_observable"});
wire_enum!(HistoryEvidence, "Observed appearance of a send attempt in the target history.", {NotSeen=>"not_seen", SeenQueued=>"seen_queued", SeenDelivered=>"seen_delivered", SeenEmbedded=>"seen_embedded", CursorInvalid=>"cursor_invalid"});
wire_enum!(Attribution, "Causal strength connecting a send attempt to its observed assistant reply.", {Unbound=>"unbound", ExclusiveTurn=>"exclusive_turn", SharedTurn=>"shared_turn", WindowBounded=>"window_bounded", AmbiguousConcurrentInput=>"ambiguous_concurrent_input"});
wire_enum!(AttemptOutcome, "Observed lifecycle outcome of the turn associated with a send attempt. Turn completion does not prove task completion.", {Pending=>"pending", Completed=>"completed", Failed=>"failed", Interrupted=>"interrupted", SessionReplaced=>"session_replaced", SessionGone=>"session_gone", BackendUnavailable=>"backend_unavailable"});
wire_enum!(Outcome, "Result of the responding turn.", {Completed=>"completed", Failed=>"failed", Interrupted=>"interrupted"});
wire_enum!(Compat, "Compatibility of the installed backend version.", {Tested=>"tested", Untested=>"untested", Incompatible=>"incompatible"});
wire_enum!(Stability, "Interface stability used by an operation.", {Public=>"public", Documented=>"documented", Observed=>"observed"});
wire_enum!(SessionField, "Fields that can trigger session.changed.", {State=>"state", Name=>"name", Parent=>"parent", AgentName=>"agent_name", AgentRole=>"agent_role", Cwd=>"cwd", Pid=>"pid", CanReceive=>"can_receive", CanRead=>"can_read", ReceiveMode=>"receive_mode", ContinuedIn=>"continued_in"});
wire_enum!(WatchEnded, "Reason a watch finished normally.", {Timeout=>"timeout", Cancelled=>"cancelled", Matched=>"matched"});
wire_enum!(ActivityKind, "Native activity, separate from conversation text.", {ToolCall=>"tool_call", ToolResult=>"tool_result", Reasoning=>"reasoning"});
wire_enum!(ActivityStatus, "Observed activity lifecycle, not the outcome of the whole turn.", {Started=>"started", Completed=>"completed", Failed=>"failed", Interrupted=>"interrupted", Observed=>"observed"});

/// Stable machine-readable errors, with their CLI binding exit codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ErrorCode {
    /// Unexpected internal failure.
    Internal,
    /// Malformed input.
    InvalidInput,
    /// No exact target match.
    TargetNotFound,
    /// Multiple exact matches.
    TargetAmbiguous,
    /// Backend cannot be reached.
    BackendUnavailable,
    /// Deadline expired.
    Timeout,
    /// Human action is needed.
    Blocked,
    /// Unsupported backend format.
    Incompatible,
    /// Transport accepted a message but delivery was not observed.
    DeliveryUnconfirmed,
    /// Sender loop guard limit reached.
    RateLimited,
    /// Target is not idle.
    Busy,
    /// Target has no inbox.
    SessionCannotReceive,
    /// Message exceeds a transport limit.
    MessageTooLarge,
    /// Cursor belongs elsewhere or is no longer valid.
    CursorInvalid,
    /// Operation is unavailable for this backend.
    Unsupported,
    /// Future error code; handle as an unspecified error.
    #[serde(other)]
    Unknown,
}
impl ErrorCode {
    /// Exit status used by the CLI binding. Libraries should match the code.
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::Internal | Self::Unknown => 1,
            Self::InvalidInput => 2,
            Self::TargetNotFound => 3,
            Self::TargetAmbiguous => 4,
            Self::BackendUnavailable => 5,
            Self::Timeout => 6,
            Self::Blocked => 7,
            Self::Incompatible => 8,
            Self::DeliveryUnconfirmed => 9,
            Self::RateLimited => 10,
            Self::Busy => 11,
            Self::SessionCannotReceive => 12,
            Self::MessageTooLarge => 13,
            Self::CursorInvalid => 14,
            Self::Unsupported => 15,
        }
    }
}

/// Validate a protocol UUIDv7 without bringing UUID or I/O dependencies here.
pub fn valid_message_id(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'7',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}
/// Validate an optional application conversation label.
pub fn valid_thread(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

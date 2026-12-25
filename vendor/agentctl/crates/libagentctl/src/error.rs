use agentctl_protocol::{Address, Cursor, ErrorCode, Object};

/// Library failure with lossless protocol details. No message text is retained.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A classified agentctl failure.
    #[error("{0}")]
    Protocol(Box<agentctl_protocol::Error>),
}
impl Error {
    /// Construct a classified failure before sending.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::Protocol(Box::new(agentctl_protocol::Error::new(code, message)))
    }
    /// Stable machine-readable classification.
    pub fn code(&self) -> ErrorCode {
        self.as_protocol().code
    }
    /// Inspect complete structured error data.
    pub fn as_protocol(&self) -> &agentctl_protocol::Error {
        match self {
            Self::Protocol(e) => e,
        }
    }
    /// Consume the error without losing delivery or recovery information.
    pub fn into_protocol(self) -> agentctl_protocol::Error {
        match self {
            Self::Protocol(e) => *e,
        }
    }
    /// Add diagnostic details that do not contain message text or credentials.
    pub fn with_details(mut self, details: Object) -> Self {
        let Self::Protocol(e) = &mut self;
        e.details = details;
        self
    }
    /// Mark a backend failure after an operation may have submitted bytes.
    /// Backend implementors must set this conservatively. The facade attaches
    /// its message ID and saved cursor without retrying the delivery.
    pub fn possibly_sent(mut self) -> Self {
        let Self::Protocol(e) = &mut self;
        e.request_sent = true;
        e.retryable = false;
        self
    }
    pub(crate) fn sent_full(
        mut self,
        to: Address,
        id: &str,
        cursor: Option<Cursor>,
        sent_at: String,
    ) -> Self {
        let Self::Protocol(e) = &mut self;
        e.request_sent = true;
        e.to = Some(to);
        e.message_id = Some(id.into());
        e.cursor = cursor;
        e.sent_at = Some(sent_at);
        e.retryable = false;
        self
    }
    pub(crate) fn unavailable(backend: &str) -> Self {
        Self::new(
            ErrorCode::BackendUnavailable,
            format!("{backend} is unavailable"),
        )
        .detail("backend", backend)
    }
    /// The history of this conversation surely does not exist yet. Where
    /// anything could hide one, reading it has to fail in another way.
    #[cfg(any(feature = "claude", feature = "agy"))]
    pub(crate) fn unrecorded(backend: &str) -> Self {
        let message = format!("{backend} has not recorded this conversation yet");
        Self::new(ErrorCode::Unsupported, message).detail("recorded", false)
    }
    /// Whether the history could not be read since it surely does not exist.
    pub fn is_unrecorded(&self) -> bool {
        self.as_protocol().details.get("recorded") == Some(&false.into())
    }
    #[cfg(any(
        feature = "claude",
        feature = "codex",
        feature = "opencode",
        feature = "agy"
    ))]
    pub(crate) fn incompatible(backend: &str, operation: &str) -> Self {
        Self::new(
            ErrorCode::Incompatible,
            format!("Unrecognized {backend} format for {operation}"),
        )
        .detail("backend", backend)
        .detail("operation", operation)
    }
    pub(crate) fn detail(mut self, key: &str, value: impl Into<serde_json::Value>) -> Self {
        let Self::Protocol(e) = &mut self;
        e.details.insert(key.into(), value.into());
        self
    }
    pub(crate) fn invalid(field: &str, message: &str) -> Self {
        Self::new(ErrorCode::InvalidInput, message).detail("field", field)
    }
    pub(crate) fn cursor() -> Self {
        Self::new(
            ErrorCode::CursorInvalid,
            "Cursor is invalid, belongs to another session, or its history changed",
        )
    }
}
impl From<agentctl_protocol::InputError> for Error {
    fn from(e: agentctl_protocol::InputError) -> Self {
        Self::invalid(&e.field, &e.message)
    }
}
impl From<agentctl_protocol::Error> for Error {
    fn from(e: agentctl_protocol::Error) -> Self {
        Self::Protocol(Box::new(e))
    }
}

/// Library result type.
pub type Result<T> = std::result::Result<T, Error>;

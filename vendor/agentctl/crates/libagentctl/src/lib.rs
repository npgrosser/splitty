//! Embeddable agent session control. No terminal output or argument parsing.
//!
//! Use one long-lived [`AgentCtl`] and distribute its [`Watch`] events in your
//! application. Hosts that are not themselves agents should set
//! [`Sender::External`] to avoid inheriting a parent agent's identity.
//!
//! ```no_run
//! use libagentctl::{AgentCtl, Sender};
//! use libagentctl::protocol::SessionListInput;
//!
//! # async fn application() -> libagentctl::Result<()> {
//! let ctl = AgentCtl::builder()
//!     .discover_backends()
//!     .sender(Sender::External)
//!     .build()?;
//! let sessions = ctl.list(SessionListInput::default()).await?;
//! # let _ = sessions;
//! # Ok(())
//! # }
//! ```
#![forbid(unsafe_code)]

#[cfg(all(
    not(unix),
    any(
        feature = "claude",
        feature = "codex",
        feature = "opencode",
        feature = "agy"
    )
))]
compile_error!(
    "Native agent backends require a Unix host. Disable default features for the portable core, or use agentctl-protocol for shared wire types."
);

mod attempt;
mod backend;
pub mod backends;
pub mod envelope;
mod error;
mod guard;
pub mod process;
pub mod target;
pub mod usage;
mod watch;
pub use agentctl_protocol as protocol;
pub use backend::*;
#[cfg(all(feature = "agy", unix))]
pub use backends::agy::{AgyBackend, AgyOptions};
#[cfg(all(feature = "claude", unix))]
pub use backends::claude::{ClaudeBackend, ClaudeOptions};
#[cfg(all(feature = "codex", unix))]
pub use backends::codex::{CodexBackend, CodexOptions};
#[cfg(all(feature = "opencode", unix))]
pub use backends::opencode::{OpenCodeBackend, OpenCodeEndpoint, OpenCodeOptions};
pub use error::{Error, Result};
pub use watch::{Watch, WatchItem};

use agentctl_protocol::*;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::time::Instant;

/// How an embedding host identifies the sender of its messages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Sender {
    /// Detect identity from native environment and backend evidence.
    #[default]
    Detect,
    /// Explicitly send as an external application, even inside an agent's env.
    External,
}

/// Configure an independent, long-lived library instance without global state.
/// No agent configuration, process or daemon is changed by this builder.
pub struct AgentCtlBuilder {
    backends: Vec<Arc<dyn Backend>>,
    sender: Sender,
    interval: Duration,
    state_dir: Option<PathBuf>,
    max_sends: Option<usize>,
}
impl Default for AgentCtlBuilder {
    fn default() -> Self {
        Self {
            backends: vec![],
            sender: Sender::Detect,
            interval: Duration::from_secs(2),
            state_dir: None,
            max_sends: None,
        }
    }
}
impl AgentCtlBuilder {
    /// Add enabled native adapters that have not already been configured.
    /// Construction does not probe CLIs, send messages or start services.
    #[allow(unused_mut)] // The mutation is compiled out with no native features.
    pub fn discover_backends(mut self) -> Self {
        #[cfg(all(feature = "claude", unix))]
        if !self.backends.iter().any(|b| b.kind() == "claude") {
            self.backends
                .push(Arc::new(ClaudeBackend::new(ClaudeOptions::default())));
        }
        #[cfg(all(feature = "codex", unix))]
        if !self.backends.iter().any(|b| b.kind() == "codex") {
            self.backends
                .push(Arc::new(CodexBackend::new(CodexOptions::default())));
        }
        #[cfg(all(feature = "opencode", unix))]
        if !self.backends.iter().any(|b| b.kind() == "opencode") {
            self.backends
                .push(Arc::new(OpenCodeBackend::new(OpenCodeOptions::default())));
        }
        #[cfg(all(feature = "agy", unix))]
        if !self.backends.iter().any(|b| b.kind() == "agy") {
            self.backends
                .push(Arc::new(AgyBackend::new(AgyOptions::default())));
        }
        self
    }
    /// Configure a native Claude adapter with explicit paths and timeouts.
    #[cfg(all(feature = "claude", unix))]
    pub fn claude(self, options: ClaudeOptions) -> Self {
        self.backend(ClaudeBackend::new(options))
    }
    /// Configure a native Codex adapter with explicit paths and timeouts.
    #[cfg(all(feature = "codex", unix))]
    pub fn codex(self, options: CodexOptions) -> Self {
        self.backend(CodexBackend::new(options))
    }
    /// Configure OpenCode V2's existing service or an explicit local endpoint.
    #[cfg(all(feature = "opencode", unix))]
    pub fn opencode(self, options: OpenCodeOptions) -> Self {
        self.backend(OpenCodeBackend::new(options))
    }
    /// Configure Antigravity's passive discovery and transcript reader.
    #[cfg(all(feature = "agy", unix))]
    pub fn agy(self, options: AgyOptions) -> Self {
        self.backend(AgyBackend::new(options))
    }
    /// Add a custom adapter. Builders start with no implicitly added backends.
    pub fn backend(mut self, backend: impl Backend + 'static) -> Self {
        self.backends.push(Arc::new(backend));
        self
    }
    /// Add an already shared backend instance.
    pub fn shared_backend(mut self, backend: Arc<dyn Backend>) -> Self {
        self.backends.push(backend);
        self
    }
    /// Select native identity detection or explicit external identity.
    pub fn sender(mut self, sender: Sender) -> Self {
        self.sender = sender;
        self
    }
    /// Set the polling interval. Zero is rejected by build.
    pub fn poll_interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }
    /// Override the private sender rate-limit directory.
    pub fn state_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.state_dir = Some(path.into());
        self
    }
    /// Set the per-sender/target ten-minute limit. Zero prevents agent sends.
    pub fn max_sends(mut self, maximum: usize) -> Self {
        self.max_sends = Some(maximum);
        self
    }
    /// Build without probing availability; backends can appear or recover later.
    pub fn build(self) -> Result<AgentCtl> {
        if self.interval.is_zero() {
            return Err(Error::invalid(
                "poll_interval",
                "Polling interval must be positive",
            ));
        }
        let mut names = std::collections::HashSet::new();
        for b in &self.backends {
            if !valid_backend(b.kind()) || !names.insert(b.kind().to_string()) {
                return Err(Error::invalid(
                    "backends",
                    "Backend names must be valid and unique",
                ));
            }
        }
        let maximum = match self.max_sends {
            Some(n) => n,
            None => match std::env::var("AGENTCTL_MAX_SENDS") {
                Ok(s) => s.parse::<usize>().map_err(|_| {
                    Error::invalid("AGENTCTL_MAX_SENDS", "Expected a nonnegative integer")
                })?,
                Err(std::env::VarError::NotPresent) => 20,
                Err(_) => {
                    return Err(Error::invalid(
                        "AGENTCTL_MAX_SENDS",
                        "Expected a nonnegative integer",
                    ));
                }
            },
        };
        let state_dir = self
            .state_dir
            .or_else(|| {
                std::env::var_os("XDG_STATE_HOME").map(|p| PathBuf::from(p).join("agentctl"))
            })
            .or_else(|| {
                std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/state/agentctl"))
            });
        Ok(AgentCtl {
            inner: Arc::new(Inner {
                backends: self.backends,
                sender: self.sender,
                interval: self.interval,
                state_dir,
                max_sends: maximum,
                exact_addresses: false,
            }),
        })
    }
}
#[derive(Clone)]
struct Inner {
    backends: Vec<Arc<dyn Backend>>,
    sender: Sender,
    interval: Duration,
    state_dir: Option<PathBuf>,
    max_sends: usize,
    exact_addresses: bool,
}

/// Cloneable facade for typed protocol operations. Clones share configuration,
/// not global workers or a background runtime. No method prints to a terminal.
#[derive(Clone)]
pub struct AgentCtl {
    inner: Arc<Inner>,
}
impl AgentCtl {
    /// Require canonical addresses throughout a request, including waits.
    /// A vanished recipient must never resolve to a name or an ID prefix.
    pub fn with_exact_addresses(mut self) -> Self {
        Arc::make_mut(&mut self.inner).exact_addresses = true;
        self
    }
    /// Share adapters and configuration with a different sender policy.
    /// Does not change this instance or perform native I/O.
    pub fn with_sender(&self, sender: Sender) -> Self {
        let mut inner = (*self.inner).clone();
        inner.sender = sender;
        Self {
            inner: Arc::new(inner),
        }
    }
    /// Share adapters and configuration with a different polling interval,
    /// for example a slower watch. Zero is rejected. Does not perform I/O.
    pub fn with_poll_interval(&self, interval: Duration) -> Result<Self> {
        if interval.is_zero() {
            return Err(Error::invalid(
                "poll_interval",
                "Polling interval must be positive",
            ));
        }
        let mut inner = (*self.inner).clone();
        inner.interval = interval;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }
    /// Create an explicit backend builder, suitable for embedding and tests.
    pub fn builder() -> AgentCtlBuilder {
        AgentCtlBuilder::default()
    }
    /// Discover enabled built-in adapters without requiring them to be running.
    pub async fn discover() -> Result<Self> {
        Self::builder().discover_backends().build()
    }
    pub(crate) fn backend(&self, name: &str) -> Result<Arc<dyn Backend>> {
        self.inner
            .backends
            .iter()
            .find(|b| b.kind() == name)
            .cloned()
            .ok_or_else(|| Error::unavailable(name))
    }
    pub(crate) async fn snapshot(&self, input: &SessionListInput) -> SessionListOutput {
        let mut sessions = vec![];
        let mut statuses = vec![];
        let mut tasks = tokio::task::JoinSet::new();
        for backend in &self.inner.backends {
            if input
                .backends
                .as_ref()
                .is_some_and(|v| !v.iter().any(|name| name == backend.kind()))
            {
                continue;
            }
            let backend = backend.clone();
            let input = input.clone();
            tasks.spawn(async move {
                let mut info = backend.info().await;
                let mut found_sessions = vec![];
                if info.status.available {
                    match backend.list(&input).await {
                        Ok(found) => found_sessions.extend(
                            found
                                .into_iter()
                                .filter(|s| {
                                    input.include_offline.unwrap_or(false)
                                        || s.state.status != Status::Offline
                                })
                                .filter(|s| {
                                    input.cwd.as_ref().is_none_or(|p| s.cwd.as_ref() == Some(p))
                                }),
                        ),
                        Err(e) => {
                            info.status =
                                BackendStatus::unavailable(backend.kind(), e.code(), e.to_string())
                        }
                    }
                }
                (found_sessions, info.status)
            });
        }
        while let Some(result) = tasks.join_next().await {
            if let Ok((found, status)) = result {
                sessions.extend(found);
                statuses.push(status);
            }
        }
        if let Some(requested) = &input.backends {
            for name in requested {
                if !statuses.iter().any(|s| s.backend == *name) {
                    statuses.push(BackendStatus::unavailable(
                        name,
                        ErrorCode::BackendUnavailable,
                        "Backend is not configured",
                    ));
                }
            }
        }
        sessions.sort_by(|a, b| a.address.cmp(&b.address));
        statuses.sort_by(|a, b| a.backend.cmp(&b.backend));
        SessionListOutput::new(sessions, statuses)
    }
    /// List sessions. Individual failures are retained in the output.
    pub async fn list(&self, input: SessionListInput) -> Result<SessionListOutput> {
        input.validate()?;
        let output = self.snapshot(&input).await;
        if !output.backends.iter().any(|b| b.available) {
            return Err(Error::new(
                ErrorCode::BackendUnavailable,
                "No configured backend is available",
            )
            .detail(
                "backends",
                serde_json::to_value(output.backends).unwrap_or_default(),
            ));
        }
        Ok(output)
    }
    pub(crate) async fn resolve(&self, selector: &str, offline: bool) -> Result<Session> {
        if self.inner.exact_addresses {
            return self.resolve_exact(selector, offline).await;
        }
        // A qualified native ID already identifies one native session. Reading
        // it must not depend on enumerating an unrelated, potentially large or
        // unavailable stored-session catalog. Names and prefixes still use the
        // complete candidate set below so their ambiguity rules stay intact.
        if let Ok(address) = selector.parse::<Address>()
            && let Ok(backend) = self.backend(address.backend())
            && backend.supports_direct_lookup(address.id())
        {
            match backend.session(address.id()).await {
                Ok(session) => {
                    if session.address != address {
                        return Err(Error::new(
                            ErrorCode::Incompatible,
                            "Backend returned a different session identity",
                        ));
                    }
                    if offline || session.state.status != Status::Offline {
                        return Ok(session);
                    }
                }
                // A native-ID-shaped display name remains a valid exact selector
                // when no native session has that ID.
                Err(error) if error.code() == ErrorCode::TargetNotFound => {}
                Err(error) => return Err(error),
            }
        }
        let mut input = SessionListInput::default();
        input.include_offline = Some(offline);
        if let Some((backend, _)) = selector.split_once(':') {
            input.backends = Some(vec![backend.into()]);
        }
        let output = self.list(input).await?;
        target::resolve(selector, &output.sessions)
    }
    /// Resolve a selector and return its current session snapshot.
    pub async fn get(&self, input: SessionGetInput) -> Result<SessionGetOutput> {
        input.validate()?;
        Ok(SessionGetOutput::new(
            self.resolve(&input.session, true).await?,
        ))
    }
    /// Read a bounded chronological text page. No authors are filtered by default.
    pub async fn read(&self, input: SessionReadInput) -> Result<SessionReadOutput> {
        input.validate()?;
        let session = self.resolve(&input.session, true).await?;
        if !session.can_read {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "Session conversation is not readable",
            )
            .detail("backend", session.backend.clone())
            .detail("operation", "session/read"));
        }
        let last = input.last.or_else(|| {
            if input.since.is_none() && input.search.is_none() {
                Some(1)
            } else {
                None
            }
        });
        let query = ReadQuery {
            include_images: false,
            include_context: false,
            recent: false,
            text_tail: None,
            since: input.since,
            last,
            limit: input.limit.unwrap_or(100),
            authors: input.authors,
            search: input.search,
            include_activity: input.include_activity.unwrap_or(false),
        };
        let page = self
            .backend(&session.backend)?
            .read(&session, &query)
            .await?;
        let mut output =
            SessionReadOutput::new(session.address, page.entries, page.cursor, page.has_more);
        output.activities = page.activities;
        output.completion = page.completion;
        Ok(output)
    }
    /// Experimental: read native token usage for a session snapshot, starting
    /// after an exclusive usage cursor (or from the beginning). Repeat with the
    /// returned cursor while `has_more` is set. Records are evidence the agent
    /// already wrote; this never estimates token counts from text.
    pub async fn usage(
        &self,
        session: &Session,
        since: Option<&Cursor>,
    ) -> Result<usage::UsagePage> {
        if !session.can_read {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "Session records are not readable",
            ));
        }
        self.backend(&session.backend)?.usage(session, since).await
    }
    /// Detect the calling session. External hosts bypass native identity lookup.
    pub async fn self_get(&self, input: SelfGetInput) -> Result<SelfGetOutput> {
        input.validate()?;
        if self.inner.sender != Sender::External {
            for backend in &self.inner.backends {
                if let Some(session) = backend.identity().await? {
                    let mut info = SelfInfo::default();
                    info.in_session = true;
                    info.backend = Some(session.backend.clone());
                    info.address = Some(session.address.clone());
                    info.session = Some(session);
                    return Ok(SelfGetOutput::new(info));
                }
            }
        }
        Ok(SelfGetOutput::new(SelfInfo::default()))
    }
    /// Read-only diagnostics. Never starts daemons or sends agent messages.
    pub async fn system_info(&self, input: SystemInfoInput) -> Result<SystemInfoOutput> {
        input.validate()?;
        let mut backends = vec![];
        for backend in &self.inner.backends {
            backends.push(backend.info().await);
        }
        // Diagnostic identity failures must not hide the backend diagnoses.
        let identity = self
            .self_get(SelfGetInput::default())
            .await
            .map(|o| o.info)
            .unwrap_or_default();
        Ok(SystemInfoOutput::new(
            env!("CARGO_PKG_VERSION"),
            backends,
            identity,
        ))
    }
    /// Create an owned, cancellable asynchronous stream. Dropping it stops work.
    pub async fn watch(&self, input: SessionWatchInput) -> Result<Watch> {
        Watch::create(self.clone(), input).await
    }
    /// Wait until idle using the same watch engine used by embedding hosts.
    pub async fn wait(&self, input: SessionWaitInput) -> Result<SessionWaitOutput> {
        input.validate()?;
        let start = Instant::now();
        let session = self.resolve(&input.session, true).await?;
        if !self.backend(&session.backend)?.observes_state() {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "Backend cannot observe native idle or blocked state",
            )
            .detail("backend", session.backend.clone())
            .detail("operation", "session/wait"));
        }
        let mut watch_input = SessionWatchInput::default();
        watch_input.backends = Some(vec![session.backend.clone()]);
        watch_input.sessions = Some(vec![session.address.to_string()]);
        watch_input.include_offline = Some(true);
        watch_input.timeout_ms = Some(input.timeout_ms.unwrap_or(600_000));
        let mut watch = self.watch(watch_input).await?;
        let mut last_state = session.state.clone();
        while let Some(item) = watch.next().await {
            match item? {
                WatchItem::Event(event) => match event.kind {
                    EventKind::SessionAdded { snapshot, .. }
                    | EventKind::SessionChanged { snapshot, .. } => {
                        last_state = snapshot.state.clone();
                        if snapshot.state.status == Status::Idle {
                            return Ok(SessionWaitOutput::new(snapshot, millis(start.elapsed())));
                        }
                        if input.fail_on_blocked.unwrap_or(false)
                            && snapshot.state.status == Status::Waiting
                        {
                            return Err(state_error(ErrorCode::Blocked, &snapshot));
                        }
                    }
                    EventKind::SessionRemoved { .. } => {
                        return Err(Error::new(
                            ErrorCode::TargetNotFound,
                            "Session disappeared while waiting",
                        ));
                    }
                    _ => {}
                },
                WatchItem::End(_) => break,
            }
        }
        Err(Error::new(
            ErrorCode::Timeout,
            "Session did not become idle before the deadline",
        )
        .detail(
            "state",
            serde_json::to_value(last_state).unwrap_or_default(),
        ))
    }
    /// Render and submit one message. There is no automatic delivery retry.
    pub async fn send(&self, input: MessageSendInput) -> Result<MessageSendOutput> {
        input.validate()?;
        let session = self
            .resolve(&input.to, input.resume.unwrap_or(false))
            .await?;
        self.send_resolved(input, session).await
    }
    /// Send to a canonical address obtained from discovery, without resolving
    /// names or prefixes. A vanished ID must never fall back to another session's
    /// display name. Capabilities are checked again before the transport call.
    pub async fn send_exact(&self, input: MessageSendInput) -> Result<MessageSendOutput> {
        input.validate()?;
        let session = self
            .resolve_exact(&input.to, input.resume.unwrap_or(false))
            .await?;
        self.send_resolved(input, session).await
    }
    async fn resolve_exact(&self, selector: &str, offline: bool) -> Result<Session> {
        let address: Address = selector.parse()?;
        let session = self
            .backend(address.backend())?
            .session(address.id())
            .await?;
        if session.address != address {
            return Err(Error::new(
                ErrorCode::Incompatible,
                "Backend returned a different session identity",
            ));
        }
        if session.state.status == Status::Offline && !offline {
            return Err(Error::new(
                ErrorCode::SessionCannotReceive,
                "Session is offline",
            ));
        }
        Ok(session)
    }
    async fn send_resolved(
        &self,
        input: MessageSendInput,
        session: Session,
    ) -> Result<MessageSendOutput> {
        if input.if_busy == Some(SendIfBusy::Fail) && session.state.status != Status::Idle {
            return Err(state_error(ErrorCode::Busy, &session));
        }
        if !session.can_receive
            && !(session.state.status == Status::Offline && input.resume.unwrap_or(false))
        {
            return Err(Error::new(
                ErrorCode::SessionCannotReceive,
                "Session has no message inbox",
            ));
        }
        let backend = self.backend(&session.backend)?;
        let cursor = if session.can_read {
            Some(backend.position(&session).await?)
        } else {
            None
        };
        let from = self.self_get(SelfGetInput::default()).await?.info.address;
        let id = input
            .client_message_id
            .unwrap_or_else(|| uuid::Uuid::now_v7().to_string());
        let mut header = Envelope::new(
            &id,
            from.as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| "external".into()),
        );
        header.in_reply_to = input.in_reply_to;
        header.thread = input.thread.clone();
        let envelope_used = input.envelope != Some(EnvelopeMode::None);
        let rendered = if !envelope_used {
            input.text
        } else {
            envelope::render(&header, &input.text)?
        };
        if let Some(sender) = &from {
            guard::reserve(self, sender, &session.address).await?;
        }
        let options = DeliverOptions {
            resume: input.resume.unwrap_or(false),
            external_sender: from.is_none(),
        };
        let sent_at = now();
        // Backends classify uncertainty at the transport boundary. Attach the
        // facade's recovery information only after a possible submission.
        let delivered = backend
            .deliver(&session, &rendered, &options)
            .await
            .map_err(|e| {
                if e.as_protocol().request_sent {
                    e.sent_full(
                        session.address.clone(),
                        &id,
                        cursor.clone(),
                        sent_at.clone(),
                    )
                } else {
                    e
                }
            })?;
        let mut out = MessageSendOutput::new(
            id,
            session.address,
            delivered.delivery,
            delivered.backend_message_id,
            input.thread,
            cursor,
            sent_at,
        );
        out.envelope_used = Some(envelope_used);
        Ok(out)
    }
    /// Inspect the delivery, turn binding and outcome of a prior send attempt
    /// read-only. Never resends or mutates the target session.
    pub async fn inspect_attempt(
        &self,
        input: AttemptInspectInput,
    ) -> Result<AttemptInspectOutput> {
        attempt::inspect(self, input).await
    }
    /// Follow a prior send attempt read-only until a terminal outcome, invalid
    /// cursor, block or deadline. Never resends or interrupts the agent.
    pub async fn follow_attempt(&self, input: AttemptFollowInput) -> Result<AttemptInspectOutput> {
        attempt::follow(self, input).await
    }
    /// Confirm one send in the target history and await its responding turn.
    /// A timeout never retracts or resends the request. Concurrent inputs are
    /// reported through attribution and competing entry IDs; retain the receipt
    /// or error cursor to continue reading afterward.
    pub async fn ask(&self, input: MessageAskInput) -> Result<MessageAskOutput> {
        input.validate()?;
        let mut session = self
            .resolve(&input.to, input.resume.unwrap_or(false))
            .await?;
        if !session.can_receive
            && !(session.state.status == Status::Offline && input.resume.unwrap_or(false))
        {
            return Err(Error::new(
                ErrorCode::SessionCannotReceive,
                "Session has no message inbox",
            ));
        }
        if !self.backend(&session.backend)?.observes_state() {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "Backend cannot observe response completion",
            )
            .detail("backend", session.backend.clone())
            .detail("operation", "message/ask"));
        }
        if session.state.status != Status::Idle
            && !(session.state.status == Status::Offline && input.resume.unwrap_or(false))
        {
            match input.if_busy.unwrap_or(AskIfBusy::Wait) {
                AskIfBusy::Fail => return Err(state_error(ErrorCode::Busy, &session)),
                AskIfBusy::Wait => {
                    let mut wait = SessionWaitInput::new(session.address.to_string());
                    wait.timeout_ms = input.timeout_ms;
                    wait.fail_on_blocked = input.fail_on_blocked;
                    session = self.wait(wait).await?.session;
                }
                _ => {}
            }
        }
        if !session.can_read {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "Ask requires a readable conversation",
            ));
        }
        let mut send = MessageSendInput::new(session.address.to_string(), input.text);
        send.resume = input.resume;
        send.in_reply_to = input.in_reply_to;
        send.thread = input.thread.clone();
        let sent = self.send_resolved(send, session).await?;
        let receipt = SendReceipt::from_send(&sent);
        let mut follow = AttemptFollowInput::new(receipt);
        follow.timeout_ms = input.timeout_ms;
        follow.delivery_timeout_ms = input.delivery_timeout_ms;
        follow.fail_on_blocked = input.fail_on_blocked;
        // Even a fresh adapter error during observation is after submission.
        let report = self.follow_attempt(follow).await.map_err(|error| {
            if error.as_protocol().request_sent {
                error
            } else {
                error.sent_full(
                    sent.to.clone(),
                    &sent.message_id,
                    sent.cursor.clone(),
                    sent.sent_at.clone(),
                )
            }
        })?;
        if report.history == HistoryEvidence::CursorInvalid {
            return Err(Error::cursor().sent_full(
                sent.to,
                &sent.message_id,
                sent.cursor,
                sent.sent_at,
            ));
        }
        match report.outcome {
            AttemptOutcome::Completed | AttemptOutcome::Failed | AttemptOutcome::Interrupted => {
                let reply = report.reply.unwrap_or_else(|| {
                    Reply::new(
                        vec![],
                        Outcome::Unknown,
                        report.matched_turn_id.clone(),
                        None,
                    )
                });
                let cursor = report
                    .receipt
                    .resume_cursor
                    .clone()
                    .or(sent.cursor.clone())
                    .ok_or_else(|| {
                        Error::cursor().sent_full(
                            sent.to.clone(),
                            &sent.message_id,
                            None,
                            sent.sent_at.clone(),
                        )
                    })?;
                let mut out = MessageAskOutput::new(
                    sent.message_id,
                    sent.to,
                    Delivery::Delivered,
                    input.thread,
                    reply,
                    cursor,
                );
                out.backend_message_id = sent.backend_message_id;
                out.attribution = Some(report.attribution);
                out.competing_entry_ids = report.competing_entry_ids;
                out.receipt = Some(report.receipt);
                Ok(out)
            }
            AttemptOutcome::SessionReplaced => {
                let mut err = Error::new(
                    ErrorCode::TargetNotFound,
                    "Target session was replaced after sending",
                );
                if let Some(next) = report.continued_in {
                    err = err.detail("continued_in", next.to_string());
                }
                Err(err.sent_full(sent.to, &sent.message_id, sent.cursor, sent.sent_at))
            }
            AttemptOutcome::SessionGone => Err(Error::new(
                ErrorCode::TargetNotFound,
                "Target disappeared after sending",
            )
            .sent_full(sent.to, &sent.message_id, sent.cursor, sent.sent_at)),
            _ => Err(
                Error::new(ErrorCode::Timeout, "Response deadline expired").sent_full(
                    sent.to,
                    &sent.message_id,
                    sent.cursor,
                    sent.sent_at,
                ),
            ),
        }
    }
}
/// Generate a fresh UUIDv7 suitable for `MessageSendInput::client_message_id`.
pub fn new_message_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// Return the current UTC timestamp formatted as RFC 3339.
pub fn now_rfc3339() -> String {
    now()
}

pub(crate) fn now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .expect("current UTC timestamp is representable")
}
pub(crate) fn millis(d: Duration) -> u64 {
    d.as_millis().try_into().unwrap_or(u64::MAX)
}
pub(crate) fn state_error(code: ErrorCode, session: &Session) -> Error {
    Error::new(code, "Target is not ready for this operation").detail(
        "state",
        serde_json::to_value(&session.state).unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests;

//! OpenCode V2's local HTTP API. Never starts a service or answers an approval.
use super::util;
use crate::{
    Backend, DeliverOptions, Delivered, Error, LiveStep, LiveText, ReadPage, ReadQuery, Result,
    TurnCompletion, WatchTrigger, envelope,
};
use agentctl_protocol::*;
use reqwest::{Client, Method, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fmt, net::IpAddr, os::unix::fs::MetadataExt, path::PathBuf, time::Duration};
use tokio::io::AsyncReadExt;

const WATCH_TRIGGER_CHANNEL_CAPACITY: usize = 64;
const LIVE_TEXT_CHANNEL_CAPACITY: usize = 256;
const WATCH_RECONNECT_MIN_BACKOFF: Duration = Duration::from_millis(100);
const WATCH_RECONNECT_MAX_BACKOFF: Duration = Duration::from_secs(5);
const MAX_SSE_LINE_BYTES: usize = 1024 * 1024;

/// An explicit local V2 server, including servers not in the shared registration.
/// Authentication is never included in Debug output.
#[derive(Clone)]
#[non_exhaustive]
pub struct OpenCodeEndpoint {
    /// HTTP origin on a loopback address. Remote hosts and redirects are rejected.
    pub url: String,
    /// Native HTTP Basic password for username `opencode`, if configured.
    pub password: Option<String>,
}
impl OpenCodeEndpoint {
    /// Configure a local server without authentication.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            password: None,
        }
    }
}
impl fmt::Debug for OpenCodeEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenCodeEndpoint")
            .field("authenticated", &self.password.is_some())
            .finish_non_exhaustive()
    }
}
/// Configuration for one existing OpenCode V2 service.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct OpenCodeOptions {
    /// Native service.json. Defaults to AGENTCTL_OPENCODE_REGISTRATION, then
    /// XDG_STATE_HOME/opencode/service.json, then HOME/.local/state/opencode/service.json.
    pub registration: Option<PathBuf>,
    /// Explicit server instead of the registration. No discovery or startup occurs.
    pub endpoint: Option<OpenCodeEndpoint>,
    /// Deadline for a complete HTTP request, including its body; default 5 seconds.
    pub timeout: Duration,
    /// Maximum response body size, including a finite log; default 32 MiB.
    pub max_response_bytes: usize,
}
impl Default for OpenCodeOptions {
    fn default() -> Self {
        Self {
            registration: std::env::var_os("AGENTCTL_OPENCODE_REGISTRATION")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("XDG_STATE_HOME")
                        .map(PathBuf::from)
                        .or_else(|| {
                            std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/state"))
                        })
                        .map(|p| p.join("opencode/service.json"))
                }),
            endpoint: None,
            timeout: Duration::from_secs(5),
            max_response_bytes: 32 * 1024 * 1024,
        }
    }
}
/// Adapter for a local V2 service. Holds a reusable HTTP client pool and owns
/// no service lifecycle.
#[derive(Debug, Clone)]
pub struct OpenCodeBackend {
    options: OpenCodeOptions,
    client: Option<Client>,
    sse_client: Option<Client>,
}
#[derive(Deserialize)]
struct Registration {
    url: String,
    pid: u32,
    version: Option<String>,
    password: Option<String>,
}
struct Connection {
    client: Client,
    url: Url,
    password: Option<String>,
    pid: u32,
    version: String,
    maximum: usize,
}
impl OpenCodeBackend {
    /// Configure without opening files, connecting or spawning a process.
    pub fn new(options: OpenCodeOptions) -> Self {
        let (client, sse_client) = if options.timeout.is_zero() {
            (None, None)
        } else {
            let client = Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .timeout(options.timeout)
                .build()
                .ok();
            let sse_client = Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .connect_timeout(options.timeout)
                .build()
                .ok();
            (client, sse_client)
        };
        Self {
            options,
            client,
            sse_client,
        }
    }
    async fn connection(&self) -> Result<Connection> {
        if self.options.timeout.is_zero() || self.options.max_response_bytes == 0 {
            return Err(Error::invalid(
                "opencode",
                "Timeout and response size must be positive",
            ));
        }
        let (endpoint, expected) = if let Some(endpoint) = &self.options.endpoint {
            (endpoint.clone(), None)
        } else {
            let path = self.options.registration.as_ref().ok_or_else(unavailable)?;
            let mut options = tokio::fs::OpenOptions::new();
            options
                .read(true)
                .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
            let file = options.open(path).await.map_err(|_| unavailable())?;
            let meta = file.metadata().await.map_err(|_| unavailable())?;
            if !meta.is_file()
                || meta.uid() != rustix::process::geteuid().as_raw()
                || meta.mode() & 0o077 != 0
                || meta.len() > 16384
            {
                return Err(Error::incompatible(
                    "opencode",
                    "private service registration",
                ));
            }
            let mut bytes = vec![];
            file.take(16385)
                .read_to_end(&mut bytes)
                .await
                .map_err(|_| unavailable())?;
            if bytes.len() > 16384 {
                return Err(Error::incompatible("opencode", "service registration size"));
            }
            let registration: Registration = serde_json::from_slice(&bytes)
                .map_err(|_| Error::incompatible("opencode", "service registration"))?;
            if registration.pid == 0 {
                return Err(Error::incompatible("opencode", "service registration PID"));
            }
            (
                OpenCodeEndpoint {
                    url: registration.url,
                    password: registration.password,
                },
                Some((registration.pid, registration.version)),
            )
        };
        let mut url = Url::parse(&endpoint.url)
            .map_err(|_| Error::invalid("opencode.endpoint", "Expected a local HTTP origin"))?;
        let local = url.host_str().is_some_and(|host| {
            host == "localhost"
                || host
                    .trim_matches(['[', ']'])
                    .parse::<IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        });
        if url.scheme() != "http"
            || !local
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err(Error::invalid(
                "opencode.endpoint",
                "Expected an HTTP loopback origin without credentials or a path",
            ));
        }
        // Resolve the reserved localhost spelling locally; never forward a password
        // to a DNS answer, environment proxy or redirected host.
        if url.host_str() == Some("localhost") {
            url.set_host(Some("127.0.0.1")).map_err(|_| unavailable())?;
        }
        let client = self.client.clone().ok_or_else(unavailable)?;
        let mut connection = Connection {
            client,
            url,
            password: endpoint.password,
            pid: 0,
            version: String::new(),
            maximum: self.options.max_response_bytes,
        };
        let info = connection.json(Method::GET, "/api/info", &[], None).await?;
        connection.pid = info["pid"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| *v > 0)
            .ok_or_else(|| Error::incompatible("opencode", "server PID"))?;
        connection.version = info["version"]
            .as_str()
            .ok_or_else(|| Error::incompatible("opencode", "server version"))?
            .into();
        if !connection.version.starts_with("2.") {
            return Err(Error::incompatible("opencode", "V2 server version"));
        }
        if let Some((pid, version)) = expected
            && (connection.pid != pid || version.is_some_and(|v| v != connection.version))
        {
            return Err(Error::incompatible(
                "opencode",
                "service registration identity",
            ));
        }
        Ok(connection)
    }
}
fn unavailable() -> Error {
    Error::unavailable("opencode").detail(
        "hint",
        "Start OpenCode explicitly; agentctl never starts its service",
    )
}
fn native_id(id: &str) -> Result<()> {
    if !id.starts_with("ses_")
        || id.len() > 256
        || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return Err(Error::invalid(
            "session",
            "Expected an exact native OpenCode ses_ ID",
        ));
    }
    Ok(())
}
impl Connection {
    fn instance(&self) -> String {
        self.url.to_string()
    }
    async fn body(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        data: Option<&Value>,
    ) -> Result<Vec<u8>> {
        let sending = method == Method::POST;
        let mut url = self.url.join(path).map_err(|_| unavailable())?;
        if !query.is_empty() {
            url.query_pairs_mut()
                .extend_pairs(query.iter().map(|(k, v)| (*k, v.as_str())));
        }
        let mut request = self.client.request(method, url);
        if let Some(password) = &self.password {
            request = request.basic_auth("opencode", Some(password));
        }
        if let Some(data) = data {
            request = request.json(data);
        }
        let mut response = request.send().await.map_err(|e| {
            if sending && !e.is_connect() {
                unavailable().possibly_sent()
            } else {
                unavailable()
            }
        })?;
        let status = response.status();
        if !status.is_success() {
            let error = match status.as_u16() {
                401 | 403 => Error::unavailable("opencode")
                    .detail("hint", "Native HTTP authentication was rejected"),
                404 if path.contains("/session/") => Error::new(
                    ErrorCode::TargetNotFound,
                    "OpenCode session or API route was not found",
                ),
                409 => Error::new(
                    ErrorCode::Busy,
                    "OpenCode rejected the request due to a conflict",
                ),
                400 => Error::incompatible("opencode", "HTTP request"),
                _ => unavailable(),
            };
            return Err(if sending && status.as_u16() >= 500 {
                error.possibly_sent()
            } else {
                error
            });
        }
        let uncertain = || {
            let e = Error::incompatible("opencode", "HTTP response");
            if sending { e.possibly_sent() } else { e }
        };
        if response
            .content_length()
            .is_some_and(|n| n > self.maximum as u64)
        {
            return Err(uncertain());
        }
        let mut body = vec![];
        while let Some(chunk) = response.chunk().await.map_err(|_| uncertain())? {
            if chunk.len() > self.maximum.saturating_sub(body.len()) {
                return Err(uncertain());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
    async fn json(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        data: Option<&Value>,
    ) -> Result<Value> {
        let sending = method == Method::POST;
        let body = self.body(method, path, query, data).await?;
        serde_json::from_slice(&body).map_err(|_| {
            let error = Error::incompatible("opencode", "JSON response");
            if sending {
                error.possibly_sent()
            } else {
                error
            }
        })
    }
    async fn state(&self, id: &str, active: &Value) -> Result<SessionState> {
        let permission = self
            .json(
                Method::GET,
                &format!("/api/session/{id}/permission"),
                &[],
                None,
            )
            .await?;
        let form = self
            .json(Method::GET, &format!("/api/session/{id}/form"), &[], None)
            .await?;
        let permissions = permission["data"]
            .as_array()
            .ok_or_else(|| Error::incompatible("opencode", "permissions"))?;
        let forms = form["data"]
            .as_array()
            .ok_or_else(|| Error::incompatible("opencode", "forms"))?;
        let mut state = SessionState::new(if !permissions.is_empty() || !forms.is_empty() {
            Status::Waiting
        } else if active.get(id).is_some() {
            Status::Busy
        } else {
            Status::Idle
        });
        state.source = Some(StateSource::Direct);
        if state.status == Status::Waiting {
            state.waiting_for = Some(if !permissions.is_empty() {
                WaitingFor::Permission
            } else {
                WaitingFor::UserInput
            });
            if !permissions.is_empty() {
                state.detail = permission_detail(permissions);
            }
        }
        state.raw = Some(
            match state.status {
                Status::Waiting => "pending native permission or form",
                Status::Busy => "running execution",
                _ => "service inbox available; no active execution",
            }
            .into(),
        );
        Ok(state)
    }
    async fn get(&self, id: &str) -> Result<Session> {
        native_id(id)?;
        let value = self
            .json(Method::GET, &format!("/api/session/{id}"), &[], None)
            .await?;
        if value["data"]["id"] != id {
            return Err(Error::incompatible("opencode", "session identity"));
        }
        let active = self
            .json(Method::GET, "/api/session/active", &[], None)
            .await?;
        if !active["data"].is_object() {
            return Err(Error::incompatible("opencode", "active sessions"));
        }
        normalize(&value["data"], self.state(id, &active["data"]).await?)
    }
    async fn messages(&self, id: &str) -> Result<Vec<Value>> {
        native_id(id)?;
        let mut cursor: Option<String> = None;
        let mut seen = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        let mut messages = vec![];
        let mut size = 0usize;
        for page in 0..1000 {
            let mut query = vec![("limit", "100".into())];
            if let Some(cursor) = &cursor {
                query.push(("cursor", cursor.clone()));
            } else {
                query.push(("order", "asc".into()));
            }
            let result = self
                .json(
                    Method::GET,
                    &format!("/api/session/{id}/message"),
                    &query,
                    None,
                )
                .await?;
            let data = result["data"]
                .as_array()
                .ok_or_else(|| Error::incompatible("opencode", "message list"))?;
            if data.is_empty() {
                return Ok(messages);
            }
            for message in data {
                let id = message["id"]
                    .as_str()
                    .ok_or_else(|| Error::incompatible("opencode", "message ID"))?;
                if !ids.insert(id.to_string()) {
                    return Err(Error::incompatible("opencode", "message pagination order"));
                }
                size = size.saturating_add(
                    serde_json::to_vec(message)
                        .map_err(|_| Error::incompatible("opencode", "message size"))?
                        .len(),
                );
                if size > self.maximum {
                    return Err(Error::incompatible("opencode", "bounded message history"));
                }
                messages.push(message.clone());
            }
            match result["cursor"]["next"].as_str() {
                Some(next) if !next.is_empty() => {
                    if !seen.insert(next.to_owned()) || page == 999 {
                        return Err(Error::incompatible("opencode", "message pagination"));
                    }
                    cursor = Some(next.to_owned());
                }
                _ => return Ok(messages),
            }
        }
        Err(Error::incompatible("opencode", "message pagination limit"))
    }
}
#[async_trait::async_trait]
impl Backend for OpenCodeBackend {
    fn kind(&self) -> &str {
        "opencode"
    }
    fn supports_direct_lookup(&self, id: &str) -> bool {
        id.starts_with("ses_")
            && id.len() > 4
            && id.len() <= 256
            && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    }
    async fn info(&self) -> BackendInfo {
        let status = match self.connection().await {
            Ok(connection) => {
                let mut s = BackendStatus::available("opencode");
                s.compat = Some(if connection.version == "2.0.30" {
                    Compat::Tested
                } else {
                    Compat::Untested
                });
                s.version = Some(connection.version);
                s
            }
            Err(e) => BackendStatus::unavailable("opencode", e.code(), e.to_string()),
        };
        let mut info = BackendInfo::new(status);
        info.tested_versions = vec!["2.0.30".into()];
        for (op, stability) in [
            ("session/list", Stability::Public),
            ("session/get", Stability::Public),
            ("message/send", Stability::Public),
            ("session/read", Stability::Public),
            ("self/get", Stability::Observed),
        ] {
            info.operations
                .insert(op.into(), OperationInfo::supported(stability));
        }
        info
    }
    async fn list(&self, input: &SessionListInput) -> Result<Vec<Session>> {
        let c = self.connection().await?;
        let active = c
            .json(Method::GET, "/api/session/active", &[], None)
            .await?;
        if !active["data"].is_object() {
            return Err(Error::incompatible("opencode", "active sessions"));
        }
        let mut cursor: Option<String> = None;
        let mut seen = std::collections::HashSet::new();
        let mut sessions = std::collections::BTreeMap::new();
        for page in 0..1000 {
            let mut query = vec![("limit", "100".into())];
            if let Some(cursor) = &cursor {
                query.push(("cursor", cursor.clone()));
            }
            if let Some(cwd) = &input.cwd {
                query.push(("directory", cwd.clone()));
            }
            let result = c.json(Method::GET, "/api/session", &query, None).await?;
            for item in result["data"]
                .as_array()
                .ok_or_else(|| Error::incompatible("opencode", "session list"))?
            {
                let id = item["id"]
                    .as_str()
                    .ok_or_else(|| Error::incompatible("opencode", "session identity"))?;
                native_id(id)?;
                if !input.include_offline.unwrap_or(false) && item["time"]["archived"].is_number() {
                    continue;
                }
                let session = normalize(item, c.state(id, &active["data"]).await?)?;
                sessions.insert(session.id.clone(), session);
            }
            match result["cursor"]["next"].as_str() {
                Some(next) if !next.is_empty() => {
                    if !seen.insert(next.to_string()) || page == 999 {
                        return Err(Error::incompatible("opencode", "session pagination"));
                    }
                    cursor = Some(next.to_string());
                }
                _ => break,
            }
        }
        Ok(sessions.into_values().collect())
    }
    async fn session(&self, id: &str) -> Result<Session> {
        self.connection().await?.get(id).await
    }
    async fn identity(&self) -> Result<Option<Session>> {
        match std::env::var("OPENCODE_SESSION_ID") {
            Ok(id) => self.session(&id).await.map(Some),
            Err(_) => Ok(None),
        }
    }
    async fn deliver(
        &self,
        session: &Session,
        rendered: &str,
        options: &DeliverOptions,
    ) -> Result<Delivered> {
        if options.resume {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "OpenCode archive/resume behavior is not supported by agentctl",
            )
            .detail("backend", "opencode")
            .detail("operation", "message/send"));
        }
        native_id(&session.id)?;
        if session.backend != "opencode" {
            return Err(Error::invalid("session", "Expected an OpenCode session"));
        }
        if rendered.len() > 1024 * 1024 {
            return Err(Error::new(
                ErrorCode::MessageTooLarge,
                "OpenCode adapter message exceeds 1 MiB",
            )
            .detail("limit_bytes", 1024 * 1024)
            .detail("actual_bytes", rendered.len()));
        }
        let c = self.connection().await?;
        let latest = c.get(&session.id).await?;
        if latest.state.status == Status::Offline {
            return Err(Error::new(
                ErrorCode::SessionCannotReceive,
                "Archived OpenCode session cannot receive messages",
            ));
        }
        let result = c
            .json(
                Method::POST,
                &format!("/api/session/{}/prompt", session.id),
                &[],
                Some(&json!({"text":rendered, "delivery":"queue", "resume":true})),
            )
            .await?;
        let data = &result["data"];
        let id = data["id"].as_str().filter(|id| id.starts_with("msg_"));
        if data["sessionID"] != session.id
            || data["type"] != "user"
            || data["delivery"] != "queue"
            || data["payload"]["text"] != rendered
            || id.is_none()
        {
            return Err(
                Error::incompatible("opencode", "unchanged queue acknowledgement").possibly_sent(),
            );
        }
        let mut delivered = Delivered::new(Delivery::Queued);
        delivered.backend_message_id = id.map(str::to_owned);
        Ok(delivered)
    }
    async fn position(&self, session: &Session) -> Result<Cursor> {
        let c = self.connection().await?;
        let messages = c.messages(&session.id).await?;
        let items = stable_messages(&messages);
        encode_position(&c.instance(), session, items, items.len())
    }
    async fn read(&self, session: &Session, query: &ReadQuery) -> Result<ReadPage> {
        let c = self.connection().await?;
        let messages = c.messages(&session.id).await?;
        read_history(&c.instance(), session, &messages, query)
    }
    async fn earlier(&self, session: &Session, before: &str, limit: usize) -> Result<Vec<Entry>> {
        // The service supplies the whole snapshot. Use it once, even if
        // the anchor is thousands of messages from the beginning.
        let c = self.connection().await?;
        let messages = c.messages(&session.id).await?;
        let at = stable_messages(&messages)
            .iter()
            .position(|message| message["id"] == before)
            .ok_or_else(Error::cursor)?;
        let query = ReadQuery {
            last: Some(limit),
            limit,
            ..ReadQuery::default()
        };
        Ok(read_history(&c.instance(), session, &messages[..at], &query)?.entries)
    }
    async fn is_queued(&self, session: &Session, backend_message_id: &str) -> Result<Option<bool>> {
        if session.backend != "opencode" || native_id(&session.id).is_err() {
            return Ok(None);
        }
        let Ok(c) = self.connection().await else {
            return Ok(None);
        };
        let value = match c
            .json(
                Method::GET,
                &format!("/api/session/{}/inbox", session.id),
                &[],
                None,
            )
            .await
        {
            Ok(v) => v,
            Err(e)
                if matches!(
                    e.code(),
                    ErrorCode::TargetNotFound
                        | ErrorCode::Unsupported
                        | ErrorCode::BackendUnavailable
                        | ErrorCode::Incompatible
                ) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let Some(items) = value["data"].as_array() else {
            return Ok(None);
        };
        let found = items
            .iter()
            .any(|item| item["id"].as_str() == Some(backend_message_id));
        Ok(Some(found))
    }
    async fn skills(&self, session: &Session) -> Result<Vec<crate::NativeSkill>> {
        let cwd = session
            .cwd
            .as_ref()
            .filter(|_| session.backend == "opencode")
            .ok_or_else(|| {
                Error::invalid("cwd", "OpenCode commands require a session directory")
            })?;
        let c = self.connection().await?;
        let query = [("location[directory]", cwd.clone())];
        let mut list = vec![];
        // The name of a skill is for display, its ID is what one types.
        for (path, name) in [("/api/command", "name"), ("/api/skill", "id")] {
            let answer = c.json(Method::GET, path, &query, None).await?;
            let rows = answer["data"]
                .as_array()
                .filter(|_| answer["location"]["directory"] == **cwd)
                .ok_or_else(|| Error::incompatible("opencode", path))?;
            list.extend(rows.iter().take(512).filter_map(|row| {
                let description = row["description"].as_str().unwrap_or_default();
                util::native_skill(row[name].as_str()?, description, false)
            }));
        }
        Ok(list)
    }
    async fn live_text(&self, session: &Session) -> Result<tokio::sync::mpsc::Receiver<LiveText>> {
        native_id(&session.id)?;
        let client = self.sse_client.clone().ok_or_else(unavailable)?;
        let mut events = self
            .connection()
            .await?
            .events(&client)
            .await
            .ok_or_else(unavailable)?;
        let id = session.id.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(LIVE_TEXT_CHANNEL_CAPACITY);
        tokio::spawn(async move {
            let mut last = String::new();
            loop {
                let payload = tokio::select! {
                    biased;
                    _ = tx.closed() => return,
                    payload = events.next() => payload,
                };
                let Some(payload) = payload else {
                    return;
                };
                if let Some(text) = live_text(&payload, &id, &mut last)
                    && tx.send(text).await.is_err()
                {
                    return;
                }
            }
        });
        Ok(rx)
    }
    async fn history_revision(&self, session: &Session) -> Result<Option<String>> {
        if session.backend != "opencode" || native_id(&session.id).is_err() {
            return Ok(None);
        }
        let Ok(c) = self.connection().await else {
            return Ok(None);
        };
        let Ok(body) = c
            .body(
                Method::GET,
                &format!("/api/experimental/session/{}/log", session.id),
                &[("follow", "false".into())],
                None,
            )
            .await
        else {
            return Ok(None);
        };
        let Ok(text) = std::str::from_utf8(&body) else {
            return Ok(None);
        };
        let Some(seq) = parse_log_synced_seq(text, &session.id) else {
            return Ok(None);
        };
        Ok(Some(format!(
            "log:{}:{}:{}:{}:{}",
            c.instance(),
            seq,
            session.updated_at.as_deref().unwrap_or(""),
            session.state.status,
            session.state.raw.as_deref().unwrap_or(""),
        )))
    }
    fn watch_triggers(&self) -> Option<tokio::sync::mpsc::Receiver<WatchTrigger>> {
        let handle = tokio::runtime::Handle::try_current().ok()?;
        let (tx, rx) = tokio::sync::mpsc::channel(WATCH_TRIGGER_CHANNEL_CAPACITY);
        let backend = self.clone();
        handle.spawn(async move {
            run_watch_triggers(backend, tx).await;
        });
        Some(rx)
    }
}
fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
fn permission_detail(permissions: &[Value]) -> Option<String> {
    // Emit only the safe native action category, never raw command arguments or
    // resources that could carry credentials/prompt text into Error.details.
    let first = permissions.first()?;
    let action = first["action"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let sanitized: String = action
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = sanitized.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(truncate_chars(trimmed, 64))
}
fn parse_log_synced_seq(text: &str, session_id: &str) -> Option<u64> {
    let mut synced_seq = None;
    let mut fallback_seq = None;
    let mut inspect = |payload: &str| {
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            return;
        };
        if value["type"] == "log.synced" {
            if let Some(agg) = value["aggregateID"].as_str()
                && agg != session_id
            {
                return;
            }
            if let Some(seq) = value["seq"].as_u64() {
                synced_seq = Some(seq);
            }
        } else if let Some(seq) = value["durable"]["seq"]
            .as_u64()
            .or_else(|| value["seq"].as_u64())
        {
            fallback_seq = Some(seq);
        }
    };
    let mut saw_sse_data = false;
    let mut data_lines = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            if !data_lines.is_empty() {
                let payload = data_lines.join("\n");
                data_lines.clear();
                inspect(&payload);
            }
        } else if let Some(rest) = line.strip_prefix("data:") {
            saw_sse_data = true;
            data_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
        }
    }
    if !data_lines.is_empty() {
        let payload = data_lines.join("\n");
        inspect(&payload);
    }
    if !saw_sse_data {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            inspect(trimmed);
        }
    }
    synced_seq.or(fallback_seq)
}
fn try_emit_trigger(tx: &tokio::sync::mpsc::Sender<WatchTrigger>, trigger: WatchTrigger) -> bool {
    match tx.try_send(trigger) {
        Ok(()) | Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => true,
        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => false,
    }
}
fn sse_event_session_id(value: &Value) -> Option<&str> {
    value["data"]["sessionID"]
        .as_str()
        .or_else(|| value["data"]["session_id"].as_str())
        .or_else(|| {
            value["data"]["id"]
                .as_str()
                .filter(|id| id.starts_with("ses_"))
        })
        .or_else(|| {
            value["durable"]["aggregateID"]
                .as_str()
                .filter(|id| id.starts_with("ses_"))
        })
        .or_else(|| value["sessionID"].as_str())
        .or_else(|| value["session_id"].as_str())
}
fn dispatch_sse_payload(tx: &tokio::sync::mpsc::Sender<WatchTrigger>, payload: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(payload) else {
        return true;
    };
    let Some(kind) = value["type"].as_str() else {
        return true;
    };
    let discovery_event = matches!(kind, "session.created" | "session.deleted");
    let relevant = discovery_event
        || kind.starts_with("session.inbox.")
        || kind.starts_with("session.execution.")
        || kind.starts_with("session.revert.")
        || matches!(
            kind,
            "session.text.ended"
                | "permission.asked"
                | "permission.replied"
                | "session.updated"
                | "form.asked"
                | "form.replied"
        );
    if !relevant {
        return true;
    }
    let addr = sse_event_session_id(&value)
        .filter(|id| native_id(id).is_ok())
        .and_then(|id| Address::new("opencode", id).ok());
    if discovery_event {
        if let Some(addr) = addr
            && !try_emit_trigger(tx, WatchTrigger::SessionChanged(addr))
        {
            return false;
        }
        return try_emit_trigger(tx, WatchTrigger::DiscoveryChanged);
    }
    let trigger = addr
        .map(WatchTrigger::SessionChanged)
        .unwrap_or(WatchTrigger::DiscoveryChanged);
    try_emit_trigger(tx, trigger)
}
/// The payloads of the service's event stream.
struct Events {
    response: reqwest::Response,
    line: Vec<u8>,
    data: Vec<String>,
    oversized: bool,
    ready: std::collections::VecDeque<String>,
}
impl Connection {
    async fn events(&self, client: &Client) -> Option<Events> {
        let mut request = client
            .request(Method::GET, self.url.join("/api/event").ok()?)
            .header(reqwest::header::ACCEPT, "text/event-stream");
        if let Some(password) = &self.password {
            request = request.basic_auth("opencode", Some(password));
        }
        let response = request.send().await.ok()?;
        response.status().is_success().then(|| Events {
            response,
            line: Vec::new(),
            data: Vec::new(),
            oversized: false,
            ready: Default::default(),
        })
    }
}
impl Events {
    /// None at the end of the stream.
    async fn next(&mut self) -> Option<String> {
        loop {
            if let Some(payload) = self.ready.pop_front() {
                return Some(payload);
            }
            match self.response.chunk().await {
                Ok(Some(bytes)) => bytes.iter().for_each(|byte| self.push(*byte)),
                Ok(None) | Err(_) => {
                    self.end_event();
                    return self.ready.pop_front();
                }
            }
        }
    }
    fn end_event(&mut self) {
        if !self.data.is_empty() {
            self.ready.push_back(self.data.join("\n"));
            self.data.clear();
        }
    }
    fn push(&mut self, byte: u8) {
        if byte != b'\n' {
            if self.line.len() >= MAX_SSE_LINE_BYTES {
                self.line.clear();
                self.oversized = true;
            } else if !self.oversized {
                self.line.push(byte);
            }
            return;
        }
        let line = std::mem::take(&mut self.line);
        if std::mem::take(&mut self.oversized) {
            return;
        }
        let Ok(line) = std::str::from_utf8(line.strip_suffix(b"\r").unwrap_or(&line)) else {
            return;
        };
        if line.is_empty() {
            self.end_event();
        } else if let Some(rest) = line.strip_prefix("data:") {
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            if self.data.iter().map(String::len).sum::<usize>() + rest.len() <= MAX_SSE_LINE_BYTES {
                self.data.push(rest.to_owned());
            }
        }
    }
}
/// A step of a message of this session. The entry of a message joins its texts
/// with a line break, `last` is the message of the text before.
fn live_text(payload: &str, id: &str, last: &mut String) -> Option<LiveText> {
    let value: Value = serde_json::from_str(payload).ok()?;
    let kind = value["type"].as_str()?.strip_prefix("session.text.")?;
    let data = &value["data"];
    if data["sessionID"] != id {
        return None;
    }
    let message = data["assistantMessageID"].as_str()?;
    let step = match kind {
        "started" if message == last => LiveStep::Text("\n".into()),
        // The texts before were not seen.
        "started" if data["ordinal"].as_u64() > Some(0) => LiveStep::Text(String::new()),
        "started" => LiveStep::Began(String::new()),
        "delta" => LiveStep::Text(data["delta"].as_str()?.to_owned()),
        "ended" => LiveStep::Ended,
        _ => return None,
    };
    message.clone_into(last);
    Some(LiveText::new(message, step))
}
async fn run_watch_triggers(backend: OpenCodeBackend, tx: tokio::sync::mpsc::Sender<WatchTrigger>) {
    let Some(sse_client) = backend.sse_client.clone() else {
        return;
    };
    let mut had_healthy = false;
    let mut backoff = WATCH_RECONNECT_MIN_BACKOFF;
    loop {
        if tx.is_closed() {
            return;
        }
        let connection = tokio::select! {
            biased;
            _ = tx.closed() => return,
            res = backend.connection() => res,
        };
        let conn = match connection {
            Ok(conn) => conn,
            Err(_) => {
                tokio::select! {
                    biased;
                    _ = tx.closed() => return,
                    _ = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(WATCH_RECONNECT_MAX_BACKOFF);
                continue;
            }
        };
        let opened = tokio::select! {
            biased;
            _ = tx.closed() => return,
            res = conn.events(&sse_client) => res,
        };
        let Some(mut events) = opened else {
            tokio::select! {
                biased;
                _ = tx.closed() => return,
                _ = tokio::time::sleep(backoff) => {}
            }
            backoff = (backoff * 2).min(WATCH_RECONNECT_MAX_BACKOFF);
            continue;
        };
        backoff = WATCH_RECONNECT_MIN_BACKOFF;
        if had_healthy
            && !try_emit_trigger(
                &tx,
                WatchTrigger::Resynced {
                    reason: "reconnected".into(),
                },
            )
        {
            return;
        }
        had_healthy = true;
        loop {
            let payload = tokio::select! {
                biased;
                _ = tx.closed() => return,
                payload = events.next() => payload,
            };
            let Some(payload) = payload else {
                break;
            };
            if !dispatch_sse_payload(&tx, &payload) {
                return;
            }
        }
        tokio::select! {
            biased;
            _ = tx.closed() => return,
            _ = tokio::time::sleep(backoff) => {}
        }
    }
}
fn normalize(value: &Value, mut state: SessionState) -> Result<Session> {
    let id = value["id"]
        .as_str()
        .ok_or_else(|| Error::incompatible("opencode", "session ID"))?;
    native_id(id)?;
    if value["time"]["archived"].is_number() {
        state = SessionState::new(Status::Offline);
    }
    state.source = state.source.or(Some(StateSource::Direct));
    let mut session = Session::new(Address::new("opencode", id)?, state);
    session.name = value["title"].as_str().map(str::to_owned);
    // V2 keeps fork.sessionID separate from the subagent parentID.
    if let Some(parent) = value["parentID"].as_str() {
        native_id(parent)?;
        if parent == id {
            return Err(Error::incompatible("opencode", "self-parent session"));
        }
        session.parent = Some(Address::new("opencode", parent)?);
        if let (Some(outcome), Some(at)) = (
            execution_outcome(value),
            util::timestamp(&value["time"]["idle"]),
        ) {
            session.last_completion = Some(Completion::new(None, outcome, Some(at)));
        }
    }
    session.agent_role = value["agent"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    session.cwd = value["location"]["directory"].as_str().map(str::to_owned);
    session.started_at = util::timestamp(&value["time"]["created"]);
    session.updated_at = util::timestamp(&value["time"]["updated"]);
    session.can_read = true;
    session.can_receive = session.state.status != Status::Offline;
    session.receive_mode = Some(if session.can_receive {
        ReceiveMode::Queue
    } else {
        ReceiveMode::None
    });
    session.ext.insert("frontend_attached".into(), Value::Null);
    session
        .ext
        .insert("runtime".into(), "shared_service".into());
    Ok(session)
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Position {
    v: u8,
    session: Address,
    instance: String,
    index: usize,
    digest: String,
}
// Unfinished assistant projections can still change in place. Stop before them
// rather than consume a partial message or emit the same text twice.
fn stable_messages(messages: &[Value]) -> &[Value] {
    let end = messages
        .iter()
        .position(|m| m["type"] == "assistant" && !m["time"]["completed"].is_number())
        .unwrap_or(messages.len());
    &messages[..end]
}
fn fingerprint(messages: &[Value]) -> Result<String> {
    let mut hash = Sha256::new();
    for message in messages {
        let bytes = serde_json::to_vec(message).map_err(|_| Error::cursor())?;
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn encode_position(
    instance: &str,
    session: &Session,
    messages: &[Value],
    index: usize,
) -> Result<Cursor> {
    let prefix = messages.get(..index).ok_or_else(Error::cursor)?;
    util::encode(&Position {
        v: 1,
        session: session.address.clone(),
        instance: instance.into(),
        index,
        digest: fingerprint(prefix)?,
    })
}
fn inline_images(message: &Value) -> impl Iterator<Item = &str> {
    message["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "file" || b["type"] == "image")
        .filter_map(|b| b["url"].as_str())
        .filter(|url| url.starts_with("data:image/"))
}

fn read_history(
    instance: &str,
    session: &Session,
    messages: &[Value],
    query: &ReadQuery,
) -> Result<ReadPage> {
    if !(1..=1000).contains(&query.limit) {
        return Err(Error::invalid(
            "limit",
            "Read limit must be between 1 and 1000",
        ));
    }
    let all_messages = messages;
    let messages = stable_messages(messages);
    let start = if let Some(cursor) = &query.since {
        let p: Position = util::decode(cursor)?;
        if p.v != 1
            || p.session != session.address
            || p.instance != instance
            || p.index > messages.len()
            || fingerprint(&messages[..p.index])? != p.digest
        {
            return Err(Error::cursor());
        }
        p.index
    } else {
        0
    };
    let mut matching = vec![];
    let mut activities = vec![];
    for (index, message) in messages.iter().enumerate().skip(start) {
        if query.include_activity {
            activities.push((
                index,
                super::activity::opencode(message, session)
                    .into_iter()
                    .filter(|a| query.matches_activity(a))
                    .collect(),
            ));
        }
        let (author, role, text) = match message["type"].as_str() {
            Some("user") => (
                Author::new(AuthorKind::Unknown, false),
                Some(ConversationRole::User),
                message["text"]
                    .as_str()
                    .ok_or_else(|| Error::incompatible("opencode", "user text"))?
                    .to_string(),
            ),
            Some("assistant") => {
                let content = message["content"]
                    .as_array()
                    .ok_or_else(|| Error::incompatible("opencode", "assistant content"))?;
                let mut blocks = vec![];
                for block in content.iter().filter(|b| b["type"] == "text") {
                    blocks.push(
                        block["text"]
                            .as_str()
                            .ok_or_else(|| Error::incompatible("opencode", "text block"))?,
                    );
                }
                if blocks.is_empty() {
                    if !query.include_images || inline_images(message).next().is_none() {
                        continue;
                    }
                    blocks.push("Image");
                }
                (
                    Author::new(AuthorKind::Assistant, true),
                    Some(ConversationRole::Assistant),
                    blocks.join("\n"),
                )
            }
            _ => continue,
        };
        if query
            .authors
            .as_ref()
            .is_some_and(|a| !a.contains(&author.kind))
        {
            continue;
        }
        let id = message["id"]
            .as_str()
            .ok_or_else(|| Error::incompatible("opencode", "message identity"))?;
        let (header, body) = envelope::parse(&text);
        let mut entry = Entry::new(id, session.address.clone(), author, body);
        entry.role = role;
        entry.envelope = header;
        entry.at = util::timestamp(&message["time"]["completed"])
            .or_else(|| util::timestamp(&message["time"]["created"]));
        // A stopped model step does not prove that the execution drain ended:
        // tools or more queued input may follow. Native idle rows prove that.
        if query.matches_entry(&entry) {
            matching.push((index, entry));
        }
    }
    // The first unfinished projection can expose tool state, but the cursor
    // stays before it until stable. Updates retain their native activity IDs.
    if query.include_activity
        && let Some(pending) = all_messages.get(messages.len())
    {
        activities.push((
            messages.len(),
            super::activity::opencode(pending, session)
                .into_iter()
                .filter(|a| query.matches_activity(a))
                .collect(),
        ));
    }
    let selected = util::select_records(matching, activities, query, messages.len());
    let consumed = selected.end.min(messages.len());
    let mut page = ReadPage::new(
        selected.entries,
        encode_position(instance, session, messages, consumed)?,
        selected.has_more,
    );
    page.activities = selected.activities;
    page.earlier = selected.earlier;
    if query.include_context {
        let label = crate::NativeContext::label;
        if let Some(msg) = messages.iter().rev().find(|m| m["type"] == "assistant") {
            page.context.model = label(&msg["model"]["modelID"])
                .or_else(|| label(&msg["modelID"]))
                .or_else(|| label(&msg["model"]));
            page.context.effort =
                label(&msg["model"]["variant"]).or_else(|| label(&msg["variant"]));
            page.context.input_tokens = msg["tokens"]["input"].as_u64();
        }
    }
    if query.include_images {
        for message in messages {
            if let Some(entry) = page.entries.iter().find(|e| message["id"] == e.id) {
                for data in inline_images(message) {
                    page.images.push(entry, data);
                }
            }
        }
    }
    let scan_start = start.min(consumed);
    for message in &messages[scan_start..consumed] {
        if message["type"] != "idle" {
            continue;
        }
        let completion = idle_completion(message)?;
        if query.recent
            && query.include_activity
            && let Some(event) = crate::backend::unsuccessful_turn(&completion)
        {
            page.chat_events.push(event);
        }
        page.completions.push(completion);
    }
    page.completion = page.completions.last().cloned();
    if page.completion.is_none() {
        for message in messages[..scan_start].iter().rev() {
            if message["type"] != "idle" {
                continue;
            }
            page.completion = Some(idle_completion(message)?);
            break;
        }
    }
    Ok(page)
}
#[test]
fn chat_events_only_report_dated_unsuccessful_executions() {
    let session = Session::new(
        Address::new("opencode", "ses_parent").unwrap(),
        SessionState::new(Status::Idle),
    );
    let mut query = ReadQuery::default();
    query.recent = true;
    query.include_activity = true;
    let rows = [
        json!({"type":"idle","id":"a","outcome":"failed","time":{"created":1700000000000_i64}}),
        json!({"type":"idle","id":"b","outcome":"succeeded","time":{"created":1700000001000_i64}}),
        json!({"type":"idle","id":"c","outcome":"interrupted"}),
    ];
    let page = read_history("instance", &session, &rows, &query).unwrap();
    assert_eq!(page.completions.len(), 3);
    assert_eq!(page.chat_events.len(), 1);
    assert!(matches!(
        page.chat_events[0].kind,
        ChatEventKind::Turn {
            outcome: Outcome::Failed,
            ..
        }
    ));
}

#[test]
fn subagent_results_need_parent_outcome_and_idle_time() {
    let row = json!({"id":"ses_child","parentID":"ses_parent","outcome":"failed",
        "time":{"idle":1700000000000_i64,"updated":1700000001000_i64}});
    let read = |row: &Value| normalize(row, SessionState::new(Status::Idle)).unwrap();
    let child = read(&row);
    let result = child.last_completion.as_ref().unwrap();
    assert_eq!(result.outcome, Outcome::Failed);
    assert_eq!(result.completed_at.as_deref(), Some("2023-11-14T22:13:20Z"));
    assert!(json!(child).get("last_completion").is_none());
    for key in ["parentID", "outcome", "time"] {
        let mut missing = row.clone();
        missing[key] = Value::Null;
        assert!(read(&missing).last_completion.is_none());
    }
}

fn execution_outcome(value: &Value) -> Option<Outcome> {
    match value["outcome"].as_str()? {
        "succeeded" => Some(Outcome::Completed),
        "failed" => Some(Outcome::Failed),
        "interrupted" => Some(Outcome::Interrupted),
        _ => None,
    }
}
fn idle_completion(message: &Value) -> Result<TurnCompletion> {
    let outcome = execution_outcome(message)
        .ok_or_else(|| Error::incompatible("opencode", "execution outcome"))?;
    Ok(TurnCompletion::new(
        message["id"].as_str().map(str::to_owned),
        outcome,
        util::timestamp(&message["time"]["created"]),
    ))
}

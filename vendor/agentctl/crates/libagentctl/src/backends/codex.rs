//! Codex's queue CLI, pooled reads, the text of a running thread and an explicit
//! one-shot thread model change.
use super::{limits, util};
use crate::{
    Backend, DeliverOptions, Delivered, Error, LiveStep, LiveText, ReadPage, ReadQuery, Result,
    TurnCompletion, WatchTrigger, envelope,
};
use agentctl_protocol::*;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fmt,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::net::UnixStream;
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message};

/// The largest page that `thread/items/list` returns.
const RECENT_PAGE: usize = 100;
/// Enough for a page of conversation after a long run of tool calls.
const RECENT_ITEMS: usize = 600;
const LIMIT: usize = 100 * 1024;
const LIVE_TEXT_CHANNEL_CAPACITY: usize = 256;
/// Bound the notifications that can precede the reply to thread/resume.
const JOIN_BYTES: usize = 256 * 1024;
const MAX_CACHED_ROLLOUTS: usize = 1024;
const WATCH_TRIGGER_CHANNEL_CAPACITY: usize = 64;
const WATCH_RECONNECT_MIN_BACKOFF: Duration = Duration::from_millis(100);
const WATCH_RECONNECT_MAX_BACKOFF: Duration = Duration::from_secs(5);
/// Explicit Codex adapter configuration. No method starts a daemon.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct CodexOptions {
    /// Program name or path; defaults to AGENTCTL_CODEX_BIN or codex.
    pub executable: PathBuf,
    /// CODEX_HOME or HOME/.codex; None makes this adapter unavailable.
    pub home: Option<PathBuf>,
    /// Override the Unix control socket path, independently of the data home.
    pub socket: Option<PathBuf>,
    /// Timeout for each process, connection and RPC request; default 5 seconds.
    pub timeout: Duration,
}
impl Default for CodexOptions {
    fn default() -> Self {
        Self {
            executable: std::env::var_os("AGENTCTL_CODEX_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|| "codex".into()),
            home: util::home("CODEX_HOME", ".codex"),
            socket: None,
            timeout: Duration::from_secs(5),
        }
    }
}
/// Adapter for a running shared app server and its queue CLI. Holds a pooled
/// read-only WebSocket connection, a cached version check, and validated
/// rollout paths for cheap `history_revision` stats.
#[derive(Debug, Clone)]
pub struct CodexBackend {
    options: CodexOptions,
    version: Arc<util::VersionCache>,
    pool: Arc<tokio::sync::Mutex<Option<WsClient>>>,
    rollout_paths: Arc<std::sync::Mutex<HashMap<String, PathBuf>>>,
}
impl CodexBackend {
    /// Construct without probing the CLI or opening a connection.
    pub fn new(options: CodexOptions) -> Self {
        Self {
            options,
            version: Default::default(),
            pool: Arc::new(tokio::sync::Mutex::new(None)),
            rollout_paths: Arc::new(std::sync::Mutex::new(HashMap::new())),
        }
    }
    fn home(&self) -> Result<&Path> {
        if self.options.timeout.is_zero() || self.options.executable.as_os_str().is_empty() {
            return Err(Error::invalid(
                "codex",
                "Executable and timeout must be nonempty",
            ));
        }
        self.options
            .home
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| Error::unavailable("codex"))
    }
    fn socket_path(&self) -> Result<PathBuf> {
        if self.options.timeout.is_zero() {
            return Err(Error::invalid("codex", "Timeout must be nonempty"));
        }
        if let Some(socket) = &self.options.socket {
            if socket.as_os_str().is_empty() {
                return Err(Error::invalid("codex", "Socket path must be nonempty"));
            }
            return Ok(socket.clone());
        }
        Ok(self
            .home()?
            .join("app-server-control/app-server-control.sock"))
    }
    fn unavailable() -> Error {
        Error::unavailable("codex").detail(
            "hint",
            "Start the daemon explicitly with: codex app-server daemon start",
        )
    }
    async fn command(&self, args: Vec<OsString>, delivery: bool) -> Result<std::process::Output> {
        util::command(
            &self.options.executable,
            &args,
            "CODEX_HOME",
            self.home()?,
            self.options.timeout,
            "codex",
            delivery,
        )
        .await
    }
    async fn client(&self) -> Result<WsClient> {
        self.connect(false).await
    }
    async fn connect(&self, experimental: bool) -> Result<WsClient> {
        let path = self.socket_path()?;
        // Codex intentionally uses a symlink for this path. Check the resolved
        // socket's ownership instead of applying Claude's no-symlink rule.
        let metadata = tokio::fs::metadata(&path)
            .await
            .map_err(|_| Self::unavailable())?;
        if !metadata.file_type().is_socket()
            || metadata.uid() != rustix::process::geteuid().as_raw()
        {
            return Err(Self::unavailable());
        }
        let stream = tokio::time::timeout(self.options.timeout, UnixStream::connect(&path))
            .await
            .map_err(|_| Self::unavailable())?
            .map_err(|_| Self::unavailable())?;
        let (socket, _) = tokio::time::timeout(
            self.options.timeout,
            client_async("ws://localhost/", stream),
        )
        .await
        .map_err(|_| Self::unavailable())?
        .map_err(|_| Self::unavailable())?;
        let mut client = WsClient {
            socket,
            id: 0,
            timeout: self.options.timeout,
        };
        let mut init = json!({"clientInfo":{"name":"agentctl","title":"agentctl session library","version":env!("CARGO_PKG_VERSION")}});
        if experimental {
            init["capabilities"] = json!({"experimentalApi":true});
        }
        client
            .call("initialize", init)
            .await
            .map_err(RpcError::into_error)?;
        tokio::time::timeout(
            self.options.timeout,
            client.socket.send(Message::Text(
                json!({"method":"initialized"}).to_string().into(),
            )),
        )
        .await
        .map_err(|_| Self::unavailable())?
        .map_err(|_| Self::unavailable())?;
        Ok(client)
    }
    async fn rpc(&self, method: &str, params: Value) -> Result<Value> {
        // Take the pooled client out before awaiting so cancelling this future
        // mid-call drops the in-flight socket instead of leaving a poisoned client.
        let (mut client, reused) = {
            let mut guard = self.pool.lock().await;
            match guard.take() {
                Some(existing) => (existing, true),
                None => (self.client().await?, false),
            }
        };
        let first = client.call(method, params.clone()).await;
        match first {
            Ok(value) => {
                *self.pool.lock().await = Some(client);
                Ok(value)
            }
            Err(RpcError::Protocol {
                error,
                drop_connection,
            }) => {
                if !drop_connection {
                    *self.pool.lock().await = Some(client);
                }
                Err(error)
            }
            Err(RpcError::Transport(error)) => {
                drop(client);
                if !reused {
                    return Err(error);
                }
                let mut fresh = self.client().await?;
                match fresh.call(method, params).await {
                    Ok(value) => {
                        *self.pool.lock().await = Some(fresh);
                        Ok(value)
                    }
                    Err(RpcError::Protocol {
                        error,
                        drop_connection,
                    }) => {
                        if !drop_connection {
                            *self.pool.lock().await = Some(fresh);
                        }
                        Err(error)
                    }
                    Err(RpcError::Transport(error)) => Err(error),
                }
            }
        }
    }
    async fn validate_rollout_path(&self, raw: &str) -> Option<PathBuf> {
        if raw.is_empty() {
            return None;
        }
        let home = self
            .options
            .home
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())?;
        let home = tokio::fs::canonicalize(home).await.ok()?;
        let path = tokio::fs::canonicalize(Path::new(raw)).await.ok()?;
        if !path.starts_with(&home) || path.extension().is_none_or(|e| e != "jsonl") {
            return None;
        }
        let meta = tokio::fs::metadata(&path).await.ok()?;
        meta.is_file().then_some(path)
    }
    async fn cache_rollout_path(&self, thread: &Value) {
        let Some(id) = thread["id"].as_str() else {
            return;
        };
        let Some(raw) = thread["path"].as_str().filter(|s| !s.is_empty()) else {
            return;
        };
        if let Some(valid) = self.validate_rollout_path(raw).await {
            let mut map = self
                .rollout_paths
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if map.len() >= MAX_CACHED_ROLLOUTS && !map.contains_key(id) {
                map.clear();
            }
            map.insert(id.to_owned(), valid);
        }
    }
    async fn read_thread(&self, id: &str, turns: bool) -> Result<Value> {
        let address = Address::new("codex", id)?;
        util::native_id(&address, "codex")?;
        let value = self
            .rpc("thread/read", json!({"threadId":id,"includeTurns":turns}))
            .await?;
        let thread = value
            .get("thread")
            .ok_or_else(|| Error::incompatible("codex", "thread/read"))?
            .clone();
        if thread["id"] != id {
            return Err(Error::incompatible("codex", "thread/read identity"));
        }
        self.cache_rollout_path(&thread).await;
        Ok(thread)
    }

    /// The end of a thread. A thread that ran for days has hundreds of
    /// megabytes, too much for one `thread/read`.
    async fn recent_thread(
        &self,
        id: &str,
        messages: usize,
        before: Option<&str>,
    ) -> Result<(Value, bool)> {
        let mut thread = self.read_thread(id, false).await?;
        let mut rows = vec![];
        let mut found = 0;
        let mut scanned = 0;
        let mut seen = HashSet::new();
        let mut cursor = Value::Null;
        // An empty anchor asks for the most recent text when a page
        // contained only tool activity.
        let mut reached = before.is_none_or(str::is_empty);
        // A deliberate read may have to cross a long run of tools to
        // reach its anchor. Keep only the messages of the requested page.
        let budget = if before.is_some() {
            30_000
        } else {
            RECENT_ITEMS
        };
        while found < messages && scanned < budget {
            let page = self
                .rpc(
                    "thread/items/list",
                    json!({"threadId":id,"cursor":cursor,"limit":RECENT_PAGE,"sortDirection":"desc"}),
                )
                .await?;
            let data = page["data"]
                .as_array()
                .ok_or_else(|| Error::incompatible("codex", "thread/items/list"))?;
            // A moving boundary can repeat items. Keep the newest copy.
            // Repeated rows still count towards the read limit.
            for row in data.iter().take(budget - scanned) {
                scanned += 1;
                if let Some(before) = before {
                    if row["item"]["id"] == before {
                        reached = true;
                        continue;
                    }
                    if !reached || !is_message(&row["item"]) {
                        continue;
                    }
                }
                let key = row["turnId"].as_str().zip(row["item"]["id"].as_str());
                if let Some((turn, item)) = key
                    && !seen.insert((turn.to_owned(), item.to_owned()))
                {
                    continue;
                }
                found += usize::from(is_message(&row["item"]));
                rows.push(row.clone());
            }
            let next = page["nextCursor"].clone();
            if !next.is_null() && (next == cursor || data.is_empty()) {
                return Err(Error::cursor());
            }
            cursor = next;
            if cursor.is_null() || data.is_empty() {
                break;
            }
        }
        if !reached || (before.is_some() && found < messages && !cursor.is_null()) {
            return Err(Error::cursor());
        }
        let headers = self
            .rpc(
                "thread/turns/list",
                json!({"threadId":id,"limit":RECENT_PAGE,"sortDirection":"desc","itemsView":"notLoaded"}),
            )
            .await?;
        thread["turns"] = assemble(rows, &headers["data"])?;
        Ok((thread, !cursor.is_null()))
    }
}

fn is_message(item: &Value) -> bool {
    matches!(item["type"].as_str(), Some("userMessage" | "agentMessage")) || is_delegation(item)
}

// An incoming thread message is a completed function output in the
// recipient's history. The same text can occur in an ordinary tool result.
fn is_delegation(item: &Value) -> bool {
    item["type"] == "functionCallOutput"
        && item["kind"] == "delegation"
        && item["namespace"] == "codex_tui"
        && item["name"] == "send_message_to_thread"
        && item["id"].as_str().is_some_and(|id| !id.is_empty())
        && item["output"].as_str().is_some_and(|text| {
            let text = text.trim();
            text.starts_with("<codex_delegation>") && text.ends_with("</codex_delegation>")
        })
}

/// Put items, newest first, back into their turns.
fn assemble(rows: Vec<Value>, headers: &Value) -> Result<Value> {
    let mut turns: Vec<Value> = vec![];
    for mut row in rows.into_iter().rev() {
        let id = row["turnId"]
            .as_str()
            .ok_or_else(|| Error::incompatible("codex", "turn identity"))?
            .to_owned();
        let mut item = row["item"].take();
        if !item.is_object() {
            return Err(Error::incompatible("codex", "turn items"));
        }
        for key in ["startedAtMs", "completedAtMs"] {
            if item.get(key).is_none() {
                item[key] = row[key].take();
            }
        }
        if turns.last().is_none_or(|turn| turn["id"] != id.as_str()) {
            let mut headers = headers.as_array().into_iter().flatten();
            let mut turn = headers
                .find(|h| h["id"] == id.as_str())
                .cloned()
                .unwrap_or_else(|| json!({"id":id,"status":"completed"}));
            turn["items"] = json!([]);
            turns.push(turn);
        }
        if let Some(items) = turns.last_mut().and_then(|t| t["items"].as_array_mut()) {
            items.push(item);
        }
    }
    Ok(Value::Array(turns))
}

struct WsClient {
    socket: WebSocketStream<UnixStream>,
    id: u64,
    timeout: Duration,
}
impl fmt::Debug for WsClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WsClient")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}
enum RpcError {
    Transport(Error),
    Protocol { error: Error, drop_connection: bool },
}
impl RpcError {
    fn into_error(self) -> Error {
        match self {
            Self::Transport(error) | Self::Protocol { error, .. } => error,
        }
    }
}
impl WsClient {
    async fn call(&mut self, method: &str, params: Value) -> std::result::Result<Value, RpcError> {
        if ![
            "initialize",
            "thread/loaded/list",
            "thread/read",
            "thread/list",
            "thread/items/list",
            "thread/turns/list",
            "thread/goal/get",
            "skills/list",
            "model/list",
            "account/rateLimits/read",
        ]
        .contains(&method)
        {
            return Err(RpcError::Protocol {
                error: Error::new(
                    ErrorCode::Unsupported,
                    "RPC method is not in the read-only allowlist",
                ),
                drop_connection: false,
            });
        }
        self.exchange(method, params).await
    }

    // Consumes the freshly initialized connection. No pooled reconnect,
    // retries, generic settings payload, turn mutation or config writes.
    async fn change_model(mut self, id: &str, model: &str, effort: &str) -> Result<()> {
        let result = self
            .exchange(
                "thread/settings/update",
                json!({"threadId":id,"model":model,"effort":effort}),
            )
            .await
            .map_err(|e| e.into_error().possibly_sent())?;
        if !result.is_object() {
            return Err(Error::incompatible("codex", "thread/settings/update").possibly_sent());
        }
        Ok(())
    }

    /// Consumes the connection, which gets the messages of this thread from now
    /// on. Codex sends them only to the clients of a thread, and rejoining a
    /// thread that its service has loaded changes nothing in it. Resuming any
    /// other thread would load it.
    async fn follow(&mut self, id: &str, early: impl FnMut(&str, &Value, usize)) -> Result<()> {
        let response = self
            .call("thread/read", json!({"threadId":id,"includeTurns":false}))
            .await
            .map_err(RpcError::into_error)?;
        if normalize(&response["thread"])?.id != id
            || response["thread"]["status"]["type"] == "notLoaded"
        {
            return Err(CodexBackend::unavailable());
        }
        let params = json!({"threadId":id,"excludeTurns":true});
        let response = self.exchange_with("thread/resume", params, early).await;
        if response.map_err(RpcError::into_error)?["thread"]["id"] != id {
            return Err(Error::incompatible("codex", "thread/resume identity"));
        }
        Ok(())
    }

    /// The next notification. None at the end of the connection. Requests of
    /// the service, such as approvals, belong to the other clients.
    async fn notification(&mut self) -> Option<(String, Value)> {
        loop {
            match self.socket.next().await?.ok()? {
                Message::Text(text) => {
                    let Ok(mut value) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    if value.get("id").is_some() {
                        continue;
                    }
                    if let Some(method) = value["method"].as_str().map(str::to_owned) {
                        return Some((method, value["params"].take()));
                    }
                }
                Message::Ping(data) => {
                    let pong = self.socket.send(Message::Pong(data));
                    tokio::time::timeout(self.timeout, pong).await.ok()?.ok()?;
                }
                Message::Close(_) => return None,
                _ => {}
            }
        }
    }

    async fn exchange(
        &mut self,
        method: &str,
        params: Value,
    ) -> std::result::Result<Value, RpcError> {
        self.exchange_with(method, params, |_, _, _| {}).await
    }

    async fn exchange_with(
        &mut self,
        method: &str,
        params: Value,
        mut notify: impl FnMut(&str, &Value, usize),
    ) -> std::result::Result<Value, RpcError> {
        self.id += 1;
        let id = self.id;
        tokio::time::timeout(self.timeout, async {
            self.socket
                .send(Message::Text(
                    json!({"id":id,"method":method,"params":params})
                        .to_string()
                        .into(),
                ))
                .await
                .map_err(|_| RpcError::Transport(CodexBackend::unavailable()))?;
            while let Some(frame) = self.socket.next().await {
                match frame.map_err(|_| RpcError::Transport(CodexBackend::unavailable()))? {
                    Message::Text(text) => {
                        let value: Value =
                            serde_json::from_str(&text).map_err(|_| RpcError::Protocol {
                                error: Error::incompatible("codex", method),
                                drop_connection: true,
                            })?;
                        if value.get("method").is_some() {
                            if value.get("id").is_none()
                                && let Some(name) = value["method"].as_str()
                            {
                                notify(name, &value["params"], text.len());
                            }
                            continue;
                        }
                        if value.get("id") != Some(&json!(id)) {
                            continue;
                        }
                        if let Some(error) = value.get("error") {
                            // Never forward native error text: it can echo a prompt.
                            let message = error["message"].as_str().unwrap_or("");
                            if method == "thread/read"
                                && (message.contains("no rollout found")
                                    || message.contains("not found"))
                            {
                                return Err(RpcError::Protocol {
                                    error: Error::new(
                                        ErrorCode::TargetNotFound,
                                        "Codex thread was not found",
                                    ),
                                    drop_connection: false,
                                });
                            }
                            // An API key. Without any login it is another text.
                            if method == "account/rateLimits/read"
                                && message.starts_with("chatgpt authentication required")
                            {
                                return Ok(Value::Null);
                            }
                            return Err(RpcError::Protocol {
                                error: match error["code"].as_i64() {
                                    Some(-32601) => Error::new(
                                        ErrorCode::Unsupported,
                                        "Codex RPC method is unsupported",
                                    ),
                                    Some(-32600 | -32602) => Error::incompatible("codex", method),
                                    _ => CodexBackend::unavailable(),
                                },
                                drop_connection: false,
                            });
                        }
                        return value
                            .get("result")
                            .cloned()
                            .ok_or_else(|| RpcError::Protocol {
                                error: Error::incompatible("codex", method),
                                drop_connection: false,
                            });
                    }
                    Message::Ping(data) => self
                        .socket
                        .send(Message::Pong(data))
                        .await
                        .map_err(|_| RpcError::Transport(CodexBackend::unavailable()))?,
                    Message::Close(_) => break,
                    _ => {}
                }
                // No server request is ever answered, including approvals.
            }
            Err(RpcError::Transport(CodexBackend::unavailable()))
        })
        .await
        .map_err(|_| RpcError::Transport(CodexBackend::unavailable()))?
    }
}
#[async_trait::async_trait]
impl Backend for CodexBackend {
    fn kind(&self) -> &str {
        "codex"
    }
    fn reports_limits(&self) -> bool {
        true
    }
    /// Asks the running service on a connection of its own, without a retry.
    async fn limits(&self) -> Result<crate::NativeLimits> {
        let answer = tokio::time::timeout(limits::TIME, async {
            let mut client = self.client().await?;
            client.timeout = limits::TIME;
            let read = client.call("account/rateLimits/read", Value::Null);
            read.await.map_err(RpcError::into_error)
        });
        limits::codex(&answer.await.map_err(|_| Self::unavailable())??)
    }
    async fn info(&self) -> BackendInfo {
        let mut status = BackendStatus::available("codex");
        let version = self.version.output(
            &self.options.executable,
            self.command(vec!["--version".into()], false),
        );
        match version.await {
            Ok(output) if output.status.success() => {
                let version = String::from_utf8_lossy(&output.stdout)
                    .trim()
                    .strip_prefix("codex-cli ")
                    .unwrap_or("")
                    .to_owned();
                if version.is_empty() {
                    status = BackendStatus::unavailable(
                        "codex",
                        ErrorCode::Incompatible,
                        "Unrecognized Codex version output",
                    );
                } else {
                    status.compat = Some(if version == "0.166.0" {
                        Compat::Tested
                    } else {
                        Compat::Untested
                    });
                    status.version = Some(version);
                }
            }
            _ => {
                status = BackendStatus::unavailable(
                    "codex",
                    ErrorCode::BackendUnavailable,
                    "Codex executable is unavailable",
                )
            }
        }
        if status.available {
            let connected = self.rpc("thread/loaded/list", json!({"limit":1})).await;
            if let Err(error) = connected {
                status.available = false;
                status.problem = Some(BackendProblem::new(
                    error.code(),
                    error.to_string() + "; start it explicitly with: codex app-server daemon start",
                ));
            }
        }
        let mut info = BackendInfo::new(status);
        info.executable = Some(self.options.executable.to_string_lossy().into());
        info.tested_versions = vec!["0.166.0".into()];
        for (op, level) in [
            ("message/send", Stability::Public),
            ("session/list", Stability::Observed),
            ("session/get", Stability::Observed),
            ("session/read", Stability::Observed),
            ("self/get", Stability::Observed),
        ] {
            info.operations
                .insert(op.into(), OperationInfo::supported(level));
        }
        info
    }
    async fn list(&self, input: &SessionListInput) -> Result<Vec<Session>> {
        let mut sessions = std::collections::BTreeMap::new();
        let mut cursor = Value::Null;
        for page_number in 0..1000 {
            let page = self
                .rpc("thread/loaded/list", json!({"limit":100,"cursor":cursor}))
                .await?;
            for id in page["data"]
                .as_array()
                .ok_or_else(|| Error::incompatible("codex", "thread/loaded/list"))?
            {
                let id = id
                    .as_str()
                    .ok_or_else(|| Error::incompatible("codex", "loaded thread identity"))?;
                let result = self
                    .rpc("thread/read", json!({"threadId":id,"includeTurns":false}))
                    .await?;
                let thread = &result["thread"];
                self.cache_rollout_path(thread).await;
                let session = normalize(thread)?;
                sessions.insert(session.id.clone(), session);
            }
            let next = page["nextCursor"].clone();
            if next.is_null() {
                break;
            }
            if next == cursor || page_number == 999 {
                return Err(Error::incompatible("codex", "loaded pagination"));
            }
            cursor = next;
        }
        if input.include_offline.unwrap_or(false) {
            let mut cursor = Value::Null;
            for page_number in 0..1000 {
                let mut params = json!({"limit":100,"cursor":cursor,"archived":false});
                if let Some(cwd) = &input.cwd {
                    params["cwd"] = json!(cwd);
                }
                let page = self.rpc("thread/list", params).await?;
                for thread in page["data"]
                    .as_array()
                    .ok_or_else(|| Error::incompatible("codex", "thread/list"))?
                {
                    self.cache_rollout_path(thread).await;
                    let session = normalize(thread)?;
                    sessions.entry(session.id.clone()).or_insert(session);
                }
                let next = page["nextCursor"].clone();
                if next.is_null() {
                    break;
                }
                if next == cursor || page_number == 999 {
                    return Err(Error::incompatible("codex", "thread pagination"));
                }
                cursor = next;
            }
        }
        Ok(sessions
            .into_values()
            .filter(|s| input.cwd.as_ref().is_none_or(|p| s.cwd.as_ref() == Some(p)))
            .collect())
    }
    async fn session(&self, id: &str) -> Result<Session> {
        normalize(&self.read_thread(id, false).await?)
    }
    async fn identity(&self) -> Result<Option<Session>> {
        match std::env::var("CODEX_THREAD_ID") {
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
        util::native_id(&session.address, "codex")?;
        if rendered.contains('\0') {
            return Err(Error::invalid(
                "text",
                "Codex command arguments cannot contain NUL",
            ));
        }
        if rendered.len() > LIMIT {
            return Err(Error::new(
                ErrorCode::MessageTooLarge,
                "Codex message exceeds the 100 KiB UTF-8 argument limit",
            )
            .detail("limit_chars", LIMIT)
            .detail("actual_chars", rendered.chars().count())
            .detail("limit_bytes", LIMIT)
            .detail("actual_bytes", rendered.len()));
        }
        // Verify a pre-existing daemon. The queue command is never used as a
        // startup mechanism, even when --resume was explicitly requested.
        self.rpc("thread/loaded/list", json!({"limit": 1})).await?;
        let mut args = vec![
            "queue".into(),
            "--thread".into(),
            session.id.clone().into(),
            "--message".into(),
            rendered.into(),
        ];
        if options.resume {
            args.push("--resume".into());
        }
        if let Some(socket) = &self.options.socket {
            args.extend([
                "--remote".into(),
                format!("unix://{}", socket.to_string_lossy()).into(),
            ]);
        }
        let output = self.command(args, true).await?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains("no rollout found") || stderr.contains("No active session found") {
                return Err(Error::new(
                    ErrorCode::TargetNotFound,
                    "Codex target disappeared before queueing",
                ));
            }
            return Err(Error::new(
                ErrorCode::Internal,
                "Codex queue command failed; delivery is uncertain",
            )
            .possibly_sent());
        }
        let stdout = std::str::from_utf8(&output.stdout)
            .map_err(|_| Error::incompatible("codex", "queue acknowledgement").possibly_sent())?;
        let mut native_id = None;
        for line in stdout.lines() {
            if let Some((id, target)) = line
                .strip_prefix("Queued message ")
                .and_then(|s| s.split_once(" for thread "))
                && target.trim_end_matches('.') == session.id
                && uuid::Uuid::parse_str(id).is_ok()
            {
                native_id = Some(id.to_string());
            }
        }
        let native_id = native_id
            .ok_or_else(|| Error::incompatible("codex", "queue acknowledgement").possibly_sent())?;
        let mut delivered = Delivered::new(Delivery::Queued);
        delivered.backend_message_id = Some(native_id);
        Ok(delivered)
    }
    async fn position(&self, session: &Session) -> Result<Cursor> {
        let thread = self.read_thread(&session.id, true).await?;
        let items = flatten(&thread)?;
        position(&session.address, &items, stable_index(&items))
    }
    async fn read(&self, session: &Session, query: &ReadQuery) -> Result<ReadPage> {
        let recent = query.last.filter(|_| query.recent && query.since.is_none());
        let paged = match recent {
            // Older services and threads without paged history decline this.
            Some(messages) => self.recent_thread(&session.id, messages, None).await.ok(),
            None => None,
        };
        let (thread, earlier) = match paged {
            Some(thread) => thread,
            None => (self.read_thread(&session.id, true).await?, false),
        };
        let mut page = read_history(&thread, session, query)?;
        page.earlier = page.earlier.map(|more| more || earlier);
        if query.include_context {
            if let Some(raw) = thread["path"].as_str()
                && let Some(path) = self.validate_rollout_path(raw).await
            {
                let id = session.id.clone();
                page.context = tokio::task::spawn_blocking(move || rollout_context(&path, &id))
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
            }
            let label = crate::NativeContext::label;
            page.context.model = label(&thread["model"]).or(page.context.model);
            page.context.effort = label(&thread["reasoningEffort"]).or(page.context.effort);
        }
        Ok(page)
    }
    async fn earlier(&self, session: &Session, before: &str, limit: usize) -> Result<Vec<Entry>> {
        let thread = match self.recent_thread(&session.id, limit, Some(before)).await {
            Ok((thread, _)) => thread,
            Err(error)
                if matches!(
                    error.code(),
                    ErrorCode::Unsupported | ErrorCode::Incompatible
                ) =>
            {
                return crate::backend::earlier_pages(self, session, before, limit).await;
            }
            Err(error) => return Err(error),
        };
        let query = ReadQuery {
            last: Some(limit),
            limit,
            ..ReadQuery::default()
        };
        Ok(read_history(&thread, session, &query)?.entries)
    }
    async fn models(&self, session: &Session) -> Result<crate::NativeModels> {
        check_model_target(session)?;
        self.client().await?.model_catalog(&session.id).await
    }
    async fn set_model(&self, session: &Session, model: &str, effort: &str) -> Result<()> {
        check_model_target(session)?;
        let mut client = self.connect(true).await?;
        // Validate on the same connection that will perform the change.
        let catalog = client.model_catalog(&session.id).await?;
        if !catalog
            .choices
            .iter()
            .any(|choice| choice.id == model && choice.efforts.iter().any(|level| level == effort))
        {
            return Err(Error::invalid(
                "model",
                "Model and effort are unavailable for this thread",
            ));
        }
        client.change_model(&session.id, model, effort).await
    }
    async fn goal(&self, session: &Session) -> Result<Option<crate::Goal>> {
        check_identity(session)?;
        let response = self
            .rpc("thread/goal/get", json!({"threadId": session.id}))
            .await?;
        read_goal(&response, &session.id)
    }
    async fn skills(&self, session: &Session) -> Result<Vec<crate::NativeSkill>> {
        check_identity(session)?;
        let cwd = session
            .cwd
            .as_deref()
            .filter(|s| Path::new(s).is_absolute())
            .ok_or_else(|| Error::invalid("cwd", "Codex skills require a session directory"))?;
        let response = self
            .rpc("skills/list", json!({"cwds": [cwd], "forceReload": false}))
            .await?;
        enabled_skills(&response, cwd)
    }
    async fn live_text(&self, session: &Session) -> Result<tokio::sync::mpsc::Receiver<LiveText>> {
        check_identity(session)?;
        let id = session.id.clone();
        let mut client = self.client().await?;
        // The first item may arrive before the reply. Only release its text
        // once the service has confirmed the identity of the joined thread.
        let (mut early, mut bytes, mut last) = (Vec::new(), 0, None);
        client
            .follow(&id, |method, params, size| {
                if let Some(step) = live_text(method, params, &id, &mut last) {
                    if early.len() >= LIVE_TEXT_CHANNEL_CAPACITY || bytes + size > JOIN_BYTES {
                        // Dropping a prefix makes the next delta a partial answer.
                        early.clear();
                        bytes = 0;
                    }
                    if size <= JOIN_BYTES {
                        bytes += size;
                        early.push(step);
                    }
                }
            })
            .await?;
        let (tx, rx) = tokio::sync::mpsc::channel(LIVE_TEXT_CHANNEL_CAPACITY);
        tokio::spawn(async move {
            for step in early {
                if tx.send(step).await.is_err() {
                    return;
                }
            }
            loop {
                let notification = tokio::select! {
                    biased;
                    _ = tx.closed() => return,
                    notification = client.notification() => notification,
                };
                let Some((method, params)) = notification else {
                    return;
                };
                if let Some(text) = live_text(&method, &params, &id, &mut last)
                    && tx.send(text).await.is_err()
                {
                    return;
                }
            }
        });
        Ok(rx)
    }
    async fn history_revision(&self, session: &Session) -> Result<Option<String>> {
        // Active turns can mutate in-memory `thread/read` items before the
        // rollout file flushes, so only skip reads when the session is idle/offline.
        if !matches!(session.state.status, Status::Idle | Status::Offline) {
            return Ok(None);
        }
        let Some(path) = self
            .rollout_paths
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&session.id)
            .cloned()
        else {
            return Ok(None);
        };
        let Ok(meta) = tokio::fs::metadata(&path).await else {
            return Ok(None);
        };
        if !meta.is_file() {
            return Ok(None);
        }
        Ok(Some(format!(
            "rollout:{}:{}:{}:{}:{}:{}:{}:{}",
            meta.dev(),
            meta.ino(),
            meta.len(),
            meta.mtime(),
            meta.mtime_nsec(),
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
    async fn usage(
        &self,
        session: &Session,
        since: Option<&Cursor>,
    ) -> Result<crate::usage::UsagePage> {
        let home = self.home()?.to_owned();
        let thread = self.read_thread(&session.id, false).await?;
        let path = thread["path"]
            .as_str()
            .map(PathBuf::from)
            .ok_or_else(|| Error::new(ErrorCode::Unsupported, "Codex rollout is not available"))?;
        let address = session.address.clone();
        let since = since.cloned();
        tokio::task::spawn_blocking(move || {
            // Read only a rollout inside this Codex home, never a path elsewhere.
            let path = path.canonicalize().map_err(|_| {
                Error::new(ErrorCode::Unsupported, "Codex rollout is not available")
            })?;
            let home = home
                .canonicalize()
                .map_err(|_| Error::unavailable("codex"))?;
            if !path.starts_with(&home) || path.extension().is_none_or(|e| e != "jsonl") {
                return Err(Error::incompatible("codex", "rollout location"));
            }
            crate::usage::scan(
                &path,
                &address,
                since.as_ref(),
                "codex",
                &[b"\"token_count\"", b"\"turn_context\""],
                usage_record,
            )
        })
        .await
        .map_err(|_| Error::new(ErrorCode::Internal, "Codex usage task failed"))?
    }
}
// Match the native thread before using a bounded tail. A path from a previous
// selection, a partial write or a missing turn context cannot grant authority.
fn rollout_context(path: &Path, id: &str) -> Option<crate::NativeContext> {
    use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(
            (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK)
                .bits()
                .try_into()
                .ok()?,
        )
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.uid() != rustix::process::geteuid().as_raw() {
        return None;
    }
    let mut first = Vec::new();
    BufReader::new((&mut file).take(512 * 1024))
        .read_until(b'\n', &mut first)
        .ok()?;
    let header: Value = serde_json::from_slice(&first).ok()?;
    if header["type"] != "session_meta" || header["payload"]["id"] != id {
        return None;
    }
    let start = meta.len().saturating_sub(1024 * 1024);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = vec![];
    file.take(meta.len() - start).read_to_end(&mut bytes).ok()?;
    let mut obs = crate::NativeContext::default();
    let label = crate::NativeContext::label;
    for line in bytes.split_inclusive(|b| *b == b'\n').skip(1) {
        if !line.ends_with(b"\n") || !line.starts_with(b"{") || line.len() > 256 * 1024 {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let row = &value["payload"];
        if value["type"] == "turn_context" {
            obs.input_tokens = None;
            obs.window = None;
            obs.model = label(&row["model"]);
            obs.effort = label(&row["effort"]);
            obs.permissions = label(&row["approval_policy"]);
            obs.sandbox = label(&row["sandbox_policy"]["type"]);
        } else if value["type"] == "event_msg" && row["type"] == "token_count" {
            if let Some(limits) = limits::codex_record(&value) {
                obs.limits.follow(limits);
            }
            let info = &row["info"];
            if let Some(n) = info["last_token_usage"]["input_tokens"].as_u64() {
                obs.input_tokens = Some(n);
                obs.window = info["model_context_window"].as_u64().filter(|w| *w > 0);
            }
        }
    }
    Some(obs)
}

fn check_model_target(session: &Session) -> Result<()> {
    check_identity(session)?;
    if session.parent.is_some()
        || session.state.stale == Some(true)
        || !session.can_receive
        || !matches!(
            session.state.status,
            Status::Idle | Status::Busy | Status::Waiting
        )
    {
        return Err(Error::new(
            ErrorCode::SessionCannotReceive,
            "Codex needs a live user thread",
        ));
    }
    Ok(())
}

fn model_text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 256 && !s.contains(char::is_control))
}

fn model_choice(row: &Value) -> Option<crate::NativeModel> {
    if row["hidden"] != false {
        return None;
    }
    // Codex uses the model field for selection. The catalog entry ID may differ.
    let id = model_text(&row["model"])?;
    let default_effort = model_text(&row["defaultReasoningEffort"])?;
    let levels = row["supportedReasoningEfforts"].as_array()?;
    if levels.len() > 64 {
        return None;
    }
    let mut efforts = Vec::new();
    for level in levels {
        efforts.push(model_text(&level["reasoningEffort"])?.to_owned());
    }
    if efforts.is_empty() {
        efforts.push(default_effort.to_owned());
    }
    Some(crate::NativeModel {
        id: id.into(),
        label: model_text(&row["displayName"]).unwrap_or(id).into(),
        efforts,
        default_effort: default_effort.into(),
    })
}

impl WsClient {
    async fn model_catalog(&mut self, id: &str) -> Result<crate::NativeModels> {
        let response = self
            .call("thread/read", json!({"threadId":id,"includeTurns":false}))
            .await
            .map_err(RpcError::into_error)?;
        let thread = &response["thread"];
        if thread["id"] != id || thread["threadSource"] == "thread_title" {
            return Err(Error::incompatible("codex", "model thread identity"));
        }
        check_model_target(&normalize(thread)?)?;
        let provider = model_text(&thread["modelProvider"])
            .ok_or_else(|| Error::incompatible("codex", "model provider"))?;
        let mut catalog = crate::NativeModels {
            model: model_text(&thread["model"]).map(str::to_owned),
            effort: model_text(&thread["reasoningEffort"]).map(str::to_owned),
            choices: Vec::new(),
        };
        let mut cursor = Value::Null;
        for _ in 0..16 {
            let page = self
                .call(
                    "model/list",
                    json!({
                        "modelProvider":provider,"includeHidden":false,"limit":128,"cursor":cursor
                    }),
                )
                .await
                .map_err(RpcError::into_error)?;
            let rows = page["data"]
                .as_array()
                .filter(|rows| rows.len() <= 128)
                .ok_or_else(|| Error::incompatible("codex", "model/list"))?;
            catalog.choices.extend(rows.iter().filter_map(model_choice));
            let next = &page["nextCursor"];
            if next.is_null() {
                return Ok(catalog);
            }
            if !next.is_string() || next == &cursor {
                break;
            }
            cursor = next.clone();
        }
        Err(Error::incompatible("codex", "model pagination"))
    }
}

/// `token_count` events carry the last call's usage. Codex can repeat an event
/// without a new call; the cumulative total then repeats too and is the key.
fn usage_record(value: &Value, scan: &mut crate::usage::Scan) -> Option<crate::usage::UsageRecord> {
    use crate::usage::count;
    let payload = &value["payload"];
    if value["type"] == "turn_context" {
        scan.model = payload["model"].as_str().map(str::to_owned);
        return None;
    }
    if value["type"] != "event_msg" || payload["type"] != "token_count" {
        return None;
    }
    let info = &payload["info"];
    let last = info.get("last_token_usage").filter(|u| u.is_object())?;
    let total = info["total_token_usage"]["total_tokens"].as_u64()?;
    let mut record = crate::usage::UsageRecord::new(format!("total:{total}"));
    record.at = util::timestamp(&value["timestamp"]);
    record.model = scan.model.clone();
    let cached = count(&last["cached_input_tokens"]);
    record.input = count(&last["input_tokens"]).saturating_sub(cached);
    record.cache_read = cached;
    record.cache_write = count(&last["cache_write_input_tokens"]);
    record.output = count(&last["output_tokens"]);
    record.reasoning = last["reasoning_output_tokens"].as_u64();
    record.context_window = info["model_context_window"].as_u64();
    (record.total() > 0).then_some(record)
}
fn check_identity(session: &Session) -> Result<()> {
    util::native_id(&session.address, "codex")?;
    if session.backend != "codex" || session.address.id() != session.id {
        return Err(Error::incompatible("codex", "session identity"));
    }
    Ok(())
}

fn read_goal(response: &Value, id: &str) -> Result<Option<crate::Goal>> {
    let Some(goal) = response.get("goal") else {
        return Ok(None);
    };
    if goal.is_null() {
        return Ok(Some(crate::Goal::default()));
    }
    if goal["threadId"] != id {
        return Err(Error::incompatible("codex", "thread/goal/get identity"));
    }
    let active = match goal["status"].as_str() {
        Some("active") => true,
        Some("paused" | "blocked" | "usageLimited" | "budgetLimited" | "complete") => false,
        _ => return Ok(None),
    };
    Ok(Some(crate::Goal::new(active, goal["objective"].as_str())))
}

fn enabled_skills(response: &Value, cwd: &str) -> Result<Vec<crate::NativeSkill>> {
    let [entry] = response["data"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    else {
        return Err(Error::incompatible("codex", "skills/list"));
    };
    if entry["cwd"] != cwd {
        return Err(Error::incompatible("codex", "skills/list directory"));
    }
    let skills = entry["skills"]
        .as_array()
        .ok_or_else(|| Error::incompatible("codex", "skills/list"))?;
    Ok(skills
        .iter()
        .filter_map(|skill| {
            if skill["enabled"] != true {
                return None;
            }
            let name = skill["name"].as_str()?;
            if name.is_empty()
                || name.len() > 128
                || !name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
            {
                return None;
            }
            let description = [
                &skill["interface"]["shortDescription"],
                &skill["shortDescription"],
                &skill["description"],
            ]
            .into_iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .find(|s| !s.is_empty())
            .unwrap_or_default();
            let description = truncate_chars(description, 240)
                .replace(char::is_control, " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            Some(crate::NativeSkill {
                name: name.into(),
                description,
            })
        })
        .take(512)
        .collect())
}

fn normalize(thread: &Value) -> Result<Session> {
    let id = thread["id"]
        .as_str()
        .ok_or_else(|| Error::incompatible("codex", "thread identity"))?;
    let address = Address::new("codex", id)?;
    util::native_id(&address, "codex")?;
    let native = thread["status"]["type"]
        .as_str()
        .ok_or_else(|| Error::incompatible("codex", "thread status"))?;
    let flags = thread["status"]["activeFlags"].as_array();
    let approval = flags.is_some_and(|f| f.iter().any(|v| v == "waitingOnApproval"));
    let input = flags.is_some_and(|f| f.iter().any(|v| v == "waitingOnUserInput"));
    let status = match native {
        "idle" => Status::Idle,
        "notLoaded" => Status::Offline,
        "systemError" => Status::Failed,
        "active" if flags.is_some_and(|f| !f.is_empty()) => Status::Waiting,
        "active" => Status::Busy,
        _ => Status::Unknown,
    };
    let mut state = SessionState::new(status);
    state.source = Some(StateSource::Direct);
    state.raw = Some(thread["status"].to_string());
    if status == Status::Waiting {
        state.waiting_for = Some(if approval {
            WaitingFor::Permission
        } else if input {
            WaitingFor::UserInput
        } else {
            WaitingFor::Other
        });
        if let Some(flags) = flags {
            let joined = flags
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            if !joined.is_empty() {
                state.detail = Some(truncate_chars(&joined, 200));
            }
        }
    }
    let mut session = Session::new(address, state);
    session.name = thread["name"].as_str().map(str::to_owned);
    if session.name.is_none() {
        // The CLI shows the first words of the first message until then.
        let words = thread["preview"].as_str().unwrap_or_default();
        let task = words.split_whitespace().take(200).collect::<Vec<_>>();
        if !task.is_empty() {
            let task = truncate_chars(&task.join(" "), 200);
            session.ext.insert("intent".into(), task.into());
        }
    }
    // forkedFromId describes copied history, not an owning agent.
    if let Some(parent) = thread["parentThreadId"].as_str() {
        let parent = Address::new("codex", parent)?;
        util::native_id(&parent, "codex")?;
        if parent == session.address {
            return Err(Error::incompatible("codex", "self-parent thread"));
        }
        session.parent = Some(parent);
    }
    session.agent_name = thread["agentNickname"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    session.agent_role = thread["agentRole"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    session.cwd = thread["cwd"].as_str().map(str::to_owned);
    session.started_at = util::timestamp(&thread["createdAt"]);
    session.updated_at = util::timestamp(&thread["updatedAt"]);
    // Codex can load a separate parentless thread to generate a title.
    // A blank name or an ephemeral flag alone does not identify this job.
    let title_job = thread["threadSource"] == "thread_title";
    if title_job {
        session
            .ext
            .insert("thread_source".into(), "thread_title".into());
    }
    session.can_receive = !title_job
        && status != Status::Offline
        && status != Status::Failed
        && thread["canAcceptDirectInput"] != false;
    session.receive_mode = Some(if session.can_receive {
        ReceiveMode::Queue
    } else {
        ReceiveMode::None
    });
    session.can_read = true;
    if let Some(version) = thread["cliVersion"].as_str() {
        session.ext.insert("cli_version".into(), version.into());
    }
    Ok(session)
}
fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
fn notification_thread_id(params: &Value) -> Option<&str> {
    params.get("threadId").and_then(Value::as_str).or_else(|| {
        params
            .get("thread")
            .and_then(|t| t.get("id"))
            .and_then(Value::as_str)
    })
}
fn try_emit_trigger(tx: &tokio::sync::mpsc::Sender<WatchTrigger>, trigger: WatchTrigger) -> bool {
    match tx.try_send(trigger) {
        Ok(()) | Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => true,
        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => false,
    }
}
/// A step of a message of this thread, from a notification. An interrupted
/// message ends with its turn, `last` is the message that is written.
fn live_text(
    method: &str,
    params: &Value,
    id: &str,
    last: &mut Option<String>,
) -> Option<LiveText> {
    if notification_thread_id(params) != Some(id) {
        return None;
    }
    let text = live_step(method, params, last)?.in_turn(params["turnId"].as_str());
    *last = (text.step != LiveStep::Ended).then(|| text.message.clone());
    Some(text)
}
fn live_step(method: &str, params: &Value, last: &Option<String>) -> Option<LiveText> {
    let item = &params["item"];
    let message = || {
        item["id"]
            .as_str()
            .filter(|_| item["type"] == "agentMessage")
    };
    match method {
        // A client that joins a thread gets this for the current message.
        "item/started" => {
            let text = item["text"].as_str().unwrap_or_default().to_owned();
            Some(LiveText::new(message()?, LiveStep::Began(text)))
        }
        "item/completed" => Some(LiveText::new(message()?, LiveStep::Ended)),
        "item/agentMessage/delta" => Some(LiveText::new(
            params["itemId"].as_str()?,
            LiveStep::Text(params["delta"].as_str()?.to_owned()),
        )),
        "turn/completed" => Some(LiveText::new(last.as_deref()?, LiveStep::Ended)),
        _ => None,
    }
}
async fn run_watch_triggers(backend: CodexBackend, tx: tokio::sync::mpsc::Sender<WatchTrigger>) {
    let mut had_healthy = false;
    let mut backoff = WATCH_RECONNECT_MIN_BACKOFF;
    loop {
        if tx.is_closed() {
            return;
        }
        let connected = tokio::select! {
            biased;
            _ = tx.closed() => return,
            res = backend.client() => res,
        };
        let mut client = match connected {
            Ok(client) => client,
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
            let notification = tokio::select! {
                biased;
                _ = tx.closed() => return,
                notification = client.notification() => notification,
            };
            let Some((method, params)) = notification else {
                break;
            };
            let thread =
                notification_thread_id(&params).and_then(|id| Address::new("codex", id).ok());
            match method.as_str() {
                "thread/started" => {
                    if let Some(addr) = thread
                        && !try_emit_trigger(&tx, WatchTrigger::SessionChanged(addr))
                    {
                        return;
                    }
                    if !try_emit_trigger(&tx, WatchTrigger::DiscoveryChanged) {
                        return;
                    }
                }
                "thread/status/changed" | "thread/name/updated" => {
                    let trigger = thread
                        .map(WatchTrigger::SessionChanged)
                        .unwrap_or(WatchTrigger::DiscoveryChanged);
                    if !try_emit_trigger(&tx, trigger) {
                        return;
                    }
                }
                _ => {}
            }
        }
        tokio::select! {
            biased;
            _ = tx.closed() => return,
            _ = tokio::time::sleep(backoff) => {}
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Position {
    v: u8,
    session: Address,
    index: usize,
    anchor: Option<(String, String)>,
}
struct Item<'a> {
    turn_index: usize,
    turn: &'a Value,
    item: &'a Value,
}
fn flatten(thread: &Value) -> Result<Vec<Item<'_>>> {
    let mut items = vec![];
    for (turn_index, turn) in thread["turns"]
        .as_array()
        .ok_or_else(|| Error::incompatible("codex", "turn history"))?
        .iter()
        .enumerate()
    {
        for item in turn["items"]
            .as_array()
            .ok_or_else(|| Error::incompatible("codex", "turn items"))?
        {
            if turn["status"] == "inProgress"
                && item["type"] == "agentMessage"
                && item.get("completedAtMs") == Some(&Value::Null)
            {
                return Ok(items);
            }
            items.push(Item {
                turn_index,
                turn,
                item,
            });
            if turn["status"] == "inProgress" && item["status"] == "inProgress" {
                // Expose current activity, but never consume a mutable tool
                // record before its terminal outcome has been observed.
                return Ok(items);
            }
        }
    }
    Ok(items)
}
fn turn_completion(turn: &Value) -> Option<TurnCompletion> {
    let outcome = match turn["status"].as_str() {
        Some("completed") => Outcome::Completed,
        Some("failed") => Outcome::Failed,
        Some("interrupted") => Outcome::Interrupted,
        _ => return None,
    };
    let completed_at = util::timestamp(&turn["completedAt"]).or_else(|| {
        turn["items"].as_array().and_then(|items| {
            items
                .iter()
                .rev()
                .find_map(|item| util::timestamp(&item["completedAtMs"]))
        })
    });
    Some(TurnCompletion::new(
        turn["id"].as_str().map(str::to_owned),
        outcome,
        completed_at,
    ))
}
fn stable_index(items: &[Item<'_>]) -> usize {
    items
        .iter()
        .position(|item| item.turn["status"] == "inProgress" && item.item["status"] == "inProgress")
        .unwrap_or(items.len())
}
fn anchor(items: &[Item<'_>], index: usize) -> Result<Option<(String, String)>> {
    if index == 0 {
        return Ok(None);
    }
    let item = items.get(index - 1).ok_or_else(Error::cursor)?;
    Ok(Some((
        item.turn["id"].as_str().ok_or_else(Error::cursor)?.into(),
        item.item["id"].as_str().ok_or_else(Error::cursor)?.into(),
    )))
}
fn position(address: &Address, items: &[Item<'_>], index: usize) -> Result<Cursor> {
    util::encode(&Position {
        v: 1,
        session: address.clone(),
        index,
        anchor: anchor(items, index)?,
    })
}
fn tool_images(item: &Value) -> impl Iterator<Item = &Value> {
    let blocks = match item["type"].as_str() {
        Some("mcpToolCall") => item["result"]["content"].as_array(),
        Some("dynamicToolCall") => item["contentItems"].as_array(),
        _ => None,
    };
    blocks
        .into_iter()
        .flatten()
        .filter(|b| match b["type"].as_str() {
            Some("image") => b["data"].is_string() && b["mimeType"].is_string(),
            Some("inputImage") => b["imageUrl"]
                .as_str()
                .is_some_and(|s| s.starts_with("data:image/")),
            _ => false,
        })
}

fn chat_event(item: &Value) -> Option<ChatEvent> {
    let item_type = item["type"].as_str()?;
    let kind = match item_type {
        "contextCompaction" => ChatEventKind::Compaction,
        "enteredReviewMode" => ChatEventKind::ReviewStarted,
        "exitedReviewMode" => ChatEventKind::ReviewEnded,
        "commandExecution" if item["status"] == "declined" => ChatEventKind::CommandDeclined,
        _ => return None,
    };
    let at = util::timestamp(&item["completedAtMs"]).or_else(|| {
        // A command start is no evidence for the time of a rejection.
        if kind == ChatEventKind::CommandDeclined {
            return None;
        }
        util::timestamp(&item["startedAtMs"])
    })?;
    // Distinguish both review transitions even with a shared native ID.
    let id = item["id"].as_str().filter(|id| !id.is_empty())?;
    Some(ChatEvent {
        id: format!("{item_type}-{id}"),
        at,
        kind,
    })
}

fn subagent_result(item: &Value, session: &Session) -> Option<SubagentResult> {
    if item["type"] != "subAgentActivity" {
        return None;
    }
    let outcome = match item["kind"].as_str()? {
        "completed" => Outcome::Completed,
        "interrupted" => Outcome::Interrupted,
        _ => return None,
    };
    let agent = Address::new("codex", item["agentThreadId"].as_str()?).ok()?;
    util::native_id(&agent, "codex").ok()?;
    if agent == session.address {
        return None;
    }
    Some(SubagentResult {
        id: item["id"].as_str()?.to_owned(),
        name: item["agentPath"]
            .as_str()?
            .rsplit('/')
            .next()?
            .chars()
            .take(160)
            .collect(),
        agent,
        at: util::timestamp(&item["completedAtMs"])
            .or_else(|| util::timestamp(&item["startedAtMs"]))?,
        outcome,
        duration_ms: None,
    })
}

fn read_history(thread: &Value, session: &Session, query: &ReadQuery) -> Result<ReadPage> {
    if query.limit == 0 || query.limit > 1000 {
        return Err(Error::invalid(
            "limit",
            "Read limit must be between 1 and 1000",
        ));
    }
    let items = flatten(thread)?;
    let start = if let Some(cursor) = &query.since {
        let p: Position = util::decode(cursor)?;
        if p.v != 1
            || p.session != session.address
            || p.index > stable_index(&items)
            || p.anchor != anchor(&items, p.index)?
        {
            return Err(Error::cursor());
        }
        p.index
    } else {
        0
    };
    let mut matching = vec![];
    let mut activities = vec![];
    for (index, native) in items.iter().enumerate().skip(start) {
        let item = native.item;
        if query.include_activity {
            activities.push((
                index,
                super::activity::codex(item, native.turn, session)
                    .into_iter()
                    .filter(|a| query.matches_activity(a))
                    .collect(),
            ));
        }
        let (text, author, role, phase) = match item["type"].as_str() {
            Some("imageGeneration") if query.include_images => (
                if !item["failure"].is_null() || item["status"] == "failed" {
                    "Image generation failed"
                } else if item["result"].as_str().is_some_and(|s| !s.is_empty()) {
                    "Generated image"
                } else {
                    "Generated image · preview unavailable"
                }
                .to_owned(),
                Author::new(AuthorKind::Assistant, true),
                Some(ConversationRole::Assistant),
                None,
            ),
            Some("mcpToolCall" | "dynamicToolCall")
                if query.include_images && tool_images(item).next().is_some() =>
            {
                (
                    "Tool image".to_owned(),
                    Author::new(AuthorKind::Assistant, true),
                    Some(ConversationRole::Assistant),
                    Some(Phase::Commentary),
                )
            }
            Some("agentMessage") => (
                item["text"]
                    .as_str()
                    .ok_or_else(|| Error::incompatible("codex", "agentMessage text"))?
                    .to_string(),
                Author::new(AuthorKind::Assistant, true),
                Some(ConversationRole::Assistant),
                match item["phase"].as_str() {
                    Some("commentary") => Some(Phase::Commentary),
                    Some("partial_answer") => Some(Phase::Partial),
                    Some("final_answer") => Some(Phase::Final),
                    _ => None,
                },
            ),
            Some("functionCallOutput") if is_delegation(item) => (
                item["output"].as_str().unwrap_or_default().to_owned(),
                Author::new(AuthorKind::Peer, false),
                Some(ConversationRole::User),
                None,
            ),
            Some("userMessage") => {
                let content = item["content"]
                    .as_array()
                    .ok_or_else(|| Error::incompatible("codex", "userMessage content"))?;
                (
                    content
                        .iter()
                        .filter(|b| b["type"] == "text")
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    Author::new(AuthorKind::Unknown, false),
                    Some(ConversationRole::User),
                    None,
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
        let id = item["id"]
            .as_str()
            .ok_or_else(|| Error::incompatible("codex", "item identity"))?;
        let (header, body) = envelope::parse(&text);
        let mut entry = Entry::new(id, session.address.clone(), author, body);
        entry.role = role;
        entry.phase = phase;
        entry.envelope = header;
        entry.turn_id = native.turn["id"].as_str().map(str::to_owned);
        entry.at = util::timestamp(&item["completedAtMs"])
            .or_else(|| util::timestamp(&item["startedAtMs"]))
            .or_else(|| util::timestamp(&native.turn["completedAt"]));
        if query.matches_entry(&entry) {
            matching.push((index, entry));
        }
    }
    let selected = util::select_records(matching, activities, query, items.len());
    let offset = selected.end.min(stable_index(&items));
    let mut page = ReadPage::new(
        selected.entries,
        position(&session.address, &items, offset)?,
        selected.has_more,
    );
    page.activities = selected.activities;
    page.earlier = selected.earlier;
    if query.recent && query.include_activity {
        page.subagent_results = items[start..selected.end]
            .iter()
            .rev()
            .filter_map(|native| subagent_result(native.item, session))
            .take(query.limit)
            .collect();
        page.subagent_results.reverse();
        page.chat_events = items[start..selected.end]
            .iter()
            .rev()
            .filter_map(|native| chat_event(native.item))
            .take(query.limit)
            .collect();
        page.chat_events.reverse();
    }
    if query.include_images {
        for native in &items {
            let item = native.item;
            let Some(entry) = page.entries.iter().find(|e| item["id"] == e.id) else {
                continue;
            };
            if item["type"] == "imageGeneration" {
                if let Some(data) = item["result"].as_str() {
                    if data.starts_with("data:image/") {
                        page.images.push(entry, data);
                    } else {
                        page.images.raster(entry, "image/png", data);
                    }
                }
                continue;
            }
            if item["type"] != "userMessage" {
                for block in tool_images(item) {
                    if let Some(data) = block["imageUrl"]
                        .as_str()
                        .filter(|s| s.starts_with("data:image/"))
                    {
                        page.images.push(entry, data);
                    } else if let (Some(mime), Some(data)) =
                        (block["mimeType"].as_str(), block["data"].as_str())
                    {
                        page.images.raster(entry, mime, data);
                    }
                }
                continue;
            }
            for block in item["content"].as_array().into_iter().flatten() {
                let source = match block["type"].as_str() {
                    Some("localImage") => block["path"]
                        .as_str()
                        .filter(|s| crate::NativeImages::is_codex_clipboard_png(s)),
                    Some("image") => block["url"]
                        .as_str()
                        .filter(|s| s.starts_with("data:image/")),
                    _ => None,
                };
                if let Some(source) = source {
                    page.images.push(entry, source);
                }
            }
        }
    }
    let turns = thread["turns"]
        .as_array()
        .ok_or_else(|| Error::incompatible("codex", "turn history"))?;
    // A previous turn can still contain an unfinished tool projection after
    // interruption. Trust the live thread and its current turn together.
    page.waiting_for_background = query.include_activity
        && thread["status"]["type"] == "active"
        && thread["status"]["activeFlags"]
            .as_array()
            .is_none_or(Vec::is_empty)
        && turns.last().is_some_and(|turn| {
            turn["status"] == "inProgress"
                && turn["items"].as_array().is_some_and(|items| {
                    items.iter().any(|item| {
                        item["type"] == "collabAgentToolCall"
                            && item["senderThreadId"] == session.id
                            && item["tool"] == "wait"
                            && item["status"] == "inProgress"
                    })
                })
        });
    let mut turn_spans = vec![(0usize, 0usize); turns.len()];
    let mut cursor_idx = 0usize;
    let mut visited_turns = 0usize;
    for (turn_index, turn) in turns.iter().enumerate() {
        let turn_start = cursor_idx;
        while cursor_idx < items.len() && items[cursor_idx].turn_index == turn_index {
            cursor_idx += 1;
        }
        turn_spans[turn_index] = (turn_start, cursor_idx);
        visited_turns = turn_index + 1;
        if turn["status"] == "inProgress" && cursor_idx == items.len() {
            break;
        }
    }
    // When new items arrived (`start < items.len()`), include the turn of
    // `items[start - 1]` so a turn that finished right before a follow-up turn
    // began is never dropped; when at EOF (`start == items.len()`), keep
    // `completions` empty and let `page.completion` carry `turns.last()`.
    let start_turn = if start == 0 {
        0
    } else if start < items.len() {
        items[start - 1].turn_index
    } else {
        items[start - 1].turn_index + 1
    };
    for (turn_index, &(_, turn_end)) in turn_spans
        .iter()
        .enumerate()
        .take(visited_turns)
        .skip(start_turn)
    {
        if selected.has_more && turn_end > offset {
            break;
        }
        if let Some(completion) = turn_completion(&turns[turn_index]) {
            // The last item's timestamp, used for receipts as a fallback,
            // cannot date an interruption that may have come much later.
            if query.recent
                && query.include_activity
                && util::timestamp(&turns[turn_index]["completedAt"]).is_some()
                && let Some(event) = crate::backend::unsuccessful_turn(&completion)
            {
                page.chat_events.push(event);
            }
            page.completions.push(completion);
        }
    }
    page.completion = page.completions.last().cloned().or_else(|| {
        if !selected.has_more {
            turns.last().and_then(turn_completion)
        } else {
            None
        }
    });
    Ok(page)
}

#[cfg(test)]
mod context_tests {
    use super::*;

    #[test]
    fn chat_events_distinguish_turn_and_command_outcomes_without_guessing_times() {
        let session = Session::new(
            Address::new("codex", "parent").unwrap(),
            SessionState::new(Status::Idle),
        );
        let rows = ["enteredReviewMode","contextCompaction","exitedReviewMode","commandExecution"]
            .into_iter().rev().map(|kind| json!({"turnId":"review","completedAtMs":1700000000000_i64,
                "item":{"type":kind,"id":if kind.ends_with("ReviewMode") {"same"} else {kind},"status":"declined","review":"private","command":"hidden"}})).collect();
        let headers = json!([{"id":"review","completedAt":1700000001,"status":"interrupted"}]);
        let mut thread = json!({"turns":assemble(rows, &headers).unwrap()});
        let mut query = ReadQuery::default();
        query.recent = true;
        query.include_activity = true;
        let events = read_history(&thread, &session, &query).unwrap().chat_events;
        assert_eq!(
            events.iter().map(|e| e.kind.clone()).collect::<Vec<_>>(),
            [
                ChatEventKind::ReviewStarted,
                ChatEventKind::Compaction,
                ChatEventKind::ReviewEnded,
                ChatEventKind::CommandDeclined,
                ChatEventKind::Turn {
                    turn_id: Some("review".into()),
                    outcome: Outcome::Interrupted
                }
            ]
        );
        assert_ne!(events[0].id, events[2].id);
        let wire = json!(events).to_string();
        assert!(!wire.contains("private") && !wire.contains("hidden"));
        thread["turns"][0]["completedAt"] = Value::Null;
        thread["turns"][0]["items"][3]["status"] = json!("failed");
        assert_eq!(
            read_history(&thread, &session, &query)
                .unwrap()
                .chat_events
                .len(),
            3
        );
    }

    #[test]
    fn subagent_results_keep_distinct_native_runs_and_ignore_sends_and_waits() {
        let session = Session::new(
            Address::new("codex", "parent").unwrap(),
            SessionState::new(Status::Busy),
        );
        let child = "019a5f00-1111-7222-8333-444455556666";
        let rows = ["interrupted", "interacted", "completed", "started"]
            .into_iter()
            .map(|kind| {
                json!({"turnId":"t","startedAtMs":1700000000000_i64, "item":{
                "type":"subAgentActivity","id":kind,"kind":kind,
                "agentThreadId":child,"agentPath":"/root/review"}})
            })
            .collect();
        let thread = json!({"turns":assemble(rows, &json!([])).unwrap()});
        let mut query = ReadQuery::default();
        query.recent = true;
        assert!(
            read_history(&thread, &session, &query)
                .unwrap()
                .subagent_results
                .is_empty()
        );
        query.include_activity = true;
        let page = read_history(&thread, &session, &query).unwrap();
        assert!(page.entries.is_empty() && page.activities.is_empty());
        let results = page.subagent_results;
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].name, "review");
        assert_eq!(results[0].agent.id(), child);
        assert_eq!(results[0].outcome, Outcome::Completed);
        assert_eq!(results[1].outcome, Outcome::Interrupted);
        assert!(results[1].duration_ms.is_none());
        let wait = json!({"type":"collabAgentToolCall","kind":"completed","agentsStates":{child:{"status":"completed"}}});
        assert!(subagent_result(&wait, &session).is_none());
    }

    #[tokio::test]
    async fn model_selection_checks_the_live_provider_and_never_retries_a_lost_reply() {
        const ID: &str = "019a5f00-1111-7222-8333-444455556666";
        const REJECT: [(&str, &str, &str); 7] = [
            ("unloaded", "next", "low"),
            ("unknown", "next", "low"),
            ("title", "next", "low"),
            ("provider", "next", "low"),
            ("hidden", "hidden", "low"),
            ("invalid", "next", "max"),
            ("missing", "no-model", "low"),
        ];
        let thread = json!({"id":ID, "status":{"type":"idle"}, "modelProvider":"custom",
            "model":"current", "reasoningEffort":"high", "threadSource":"user"});
        let session = normalize(&thread).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("control.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let backend = CodexBackend::new(CodexOptions {
            socket: Some(path),
            home: Some(dir.path().into()),
            timeout: Duration::from_secs(2),
            ..Default::default()
        });
        for status in [Status::Unknown, Status::Offline, Status::Failed] {
            let mut s = session.clone();
            s.state.status = status;
            assert_eq!(
                backend.models(&s).await.unwrap_err().code(),
                ErrorCode::SessionCannotReceive
            );
            assert!(
                !backend
                    .set_model(&s, "next", "low")
                    .await
                    .unwrap_err()
                    .as_protocol()
                    .request_sent
            );
        }
        let server = tokio::spawn(async move {
            for case in std::iter::once("list")
                .chain(REJECT.map(|(case, _, _)| case))
                .chain(["change", "lost"])
            {
                let (stream, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
                let mut current = thread.clone();
                match case {
                    "unloaded" => current["status"]["type"] = json!("notLoaded"),
                    "unknown" => current["id"] = json!("other"),
                    "title" => current["threadSource"] = json!("thread_title"),
                    "provider" => current["modelProvider"] = Value::Null,
                    _ => {}
                }
                let mut methods = Vec::new();
                while let Some(Ok(Message::Text(text))) = ws.next().await {
                    let request: Value = serde_json::from_str(&text).unwrap();
                    let method = request["method"].as_str().unwrap();
                    let params = &request["params"];
                    methods.push(method.to_owned());
                    let reply = match method {
                        "initialize" => {
                            assert_eq!(
                                params["capabilities"]["experimentalApi"] == true,
                                case != "list"
                            );
                            json!({})
                        }
                        "initialized" => continue,
                        "thread/read" => {
                            assert_eq!(*params, json!({"threadId":ID,"includeTurns":false}));
                            json!({"thread":current})
                        }
                        "model/list" => {
                            assert_eq!(params["modelProvider"], "custom");
                            assert_eq!(params["includeHidden"], false);
                            if params["cursor"].is_null() {
                                json!({"data":[{"hidden":true,"model":"hidden","defaultReasoningEffort":"low",
                                    "supportedReasoningEfforts":[]}],"nextCursor":"more"})
                            } else {
                                assert_eq!(params["cursor"], "more");
                                json!({"data":[{"id":"catalog-entry","hidden":false,"model":"next","displayName":"Next",
                                    "defaultReasoningEffort":"low","supportedReasoningEfforts":[{"reasoningEffort":"low"}]}]})
                            }
                        }
                        "thread/settings/update" => {
                            assert!(matches!(case, "change" | "lost"));
                            assert_eq!(
                                *params,
                                json!({"threadId":ID,"model":"next","effort":"low"})
                            );
                            if case == "lost" {
                                break;
                            }
                            json!({})
                        }
                        _ => panic!("unexpected RPC {method}"),
                    };
                    ws.send(Message::Text(
                        json!({"id":request["id"],"result":reply})
                            .to_string()
                            .into(),
                    ))
                    .await
                    .unwrap();
                }
                let mut expected = vec!["initialize", "initialized", "thread/read"];
                if matches!(
                    case,
                    "list" | "hidden" | "invalid" | "missing" | "change" | "lost"
                ) {
                    expected.extend(["model/list", "model/list"]);
                }
                if matches!(case, "change" | "lost") {
                    expected.push("thread/settings/update");
                }
                assert_eq!(methods, expected);
            }
            assert!(
                tokio::time::timeout(Duration::from_millis(100), listener.accept())
                    .await
                    .is_err()
            );
        });
        let catalog = backend.models(&session).await.unwrap();
        assert_eq!(catalog.model.as_deref(), Some("current"));
        assert_eq!(catalog.effort.as_deref(), Some("high"));
        assert_eq!(catalog.choices.len(), 1);
        assert_eq!(catalog.choices[0].id, "next");
        assert_eq!(catalog.choices[0].efforts, ["low"]);
        for (case, model, effort) in REJECT {
            let err = backend
                .set_model(&session, model, effort)
                .await
                .unwrap_err();
            assert!(!err.as_protocol().request_sent, "{case}");
        }
        backend.set_model(&session, "next", "low").await.unwrap();
        let err = backend
            .set_model(&session, "next", "low")
            .await
            .unwrap_err();
        assert!(err.as_protocol().request_sent);
        assert!(!err.as_protocol().retryable);
        server.await.unwrap();
    }

    /// The CLI shows these words in its title until the thread has a name.
    #[test]
    fn a_thread_without_a_name_carries_the_beginning_of_its_task() {
        let task = |name: Value, preview: &str| {
            let id = "019a5f00-1111-7222-8333-444455556666";
            let thread = json!({"id":id, "status":{"type":"idle"}, "name":name, "preview":preview});
            let session = normalize(&thread).unwrap();
            let task = session.ext.get("intent")?.as_str()?;
            Some(task.to_owned())
        };
        let words = task(Value::Null, " Fix the\n\nbuild ");
        assert_eq!(words.as_deref(), Some("Fix the build"));
        assert_eq!(task(json!("Build"), "Fix the build"), None);
        assert_eq!(task(Value::Null, " \n"), None);
        let long = task(Value::Null, &"word ".repeat(900)).unwrap();
        assert_eq!(long.chars().count(), 200);
    }

    #[tokio::test]
    async fn live_text_follows_a_loaded_thread_and_answers_nothing() {
        const ID: &str = "019a5f00-1111-7222-8333-444455556666";
        const OTHER: &str = "019a5f00-1111-7222-8333-444455557777";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("control.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let backend = CodexBackend::new(CodexOptions {
            socket: Some(path),
            home: Some(dir.path().into()),
            timeout: Duration::from_secs(2),
            ..Default::default()
        });
        let thread = |status: &str| json!({"id":ID,"status":{"type":status}});
        let session = normalize(&thread("active")).unwrap();
        let item = |method: &str, thread: &str, kind: &str| json!({"method":method,"params":{"threadId":thread,"turnId":"t1","item":{"type":kind,"id":"m1","text":""}}});
        let delta = |thread: &str, text: &str| json!({"method":"item/agentMessage/delta","params":{"threadId":thread,"turnId":"t1","itemId":"m1","delta":text}});
        let notifications = [
            item("item/started", OTHER, "agentMessage"),
            item("item/started", ID, "userMessage"),
            json!({"method":"item/started","params":{"threadId":ID,"turnId":"t1","item":{"type":"agentMessage","id":"m1","text":"Up to now: "}}}),
            delta(OTHER, "not here"),
            delta(ID, "One "),
            json!({"id":7,"method":"item/commandExecution/requestApproval","params":{"threadId":ID}}),
            delta(ID, "two"),
            item("item/completed", ID, "agentMessage"),
            json!({"method":"turn/completed","params":{"threadId":ID}}),
            item("item/started", ID, "agentMessage"),
            json!({"method":"turn/completed","params":{"threadId":ID,"turn":{"status":"interrupted"}}}),
        ];
        let server = tokio::spawn(async move {
            for status in ["notLoaded", "active"] {
                let (stream, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
                let mut methods = vec![];
                while let Some(Ok(Message::Text(text))) = ws.next().await {
                    let request: Value = serde_json::from_str(&text).unwrap();
                    let method = request["method"].as_str().expect("no answer").to_owned();
                    if method == "thread/resume" {
                        // No setting of the thread may be part of it.
                        let params = json!({"threadId":ID,"excludeTurns":true});
                        assert_eq!(request["params"], params);
                        // The service can already report text while joining.
                        for early in &notifications[..6] {
                            ws.send(Message::Text(early.to_string().into()))
                                .await
                                .unwrap();
                        }
                    }
                    methods.push(method);
                    if request["id"].is_null() {
                        continue;
                    }
                    let reply = json!({"id":request["id"],"result":{"thread":thread(status)}});
                    ws.send(Message::Text(reply.to_string().into()))
                        .await
                        .unwrap();
                    if methods.last().unwrap() == "thread/resume" {
                        for notification in &notifications[6..] {
                            let text = notification.to_string();
                            ws.send(Message::Text(text.into())).await.unwrap();
                        }
                    }
                }
                let expected = ["initialize", "initialized", "thread/read", "thread/resume"];
                let loaded = status == "active";
                assert_eq!(methods, expected[..if loaded { 4 } else { 3 }]);
            }
        });
        // Resuming it would load it.
        let error = backend.live_text(&session).await.unwrap_err();
        assert_eq!(error.code(), ErrorCode::BackendUnavailable);
        let mut steps = backend.live_text(&session).await.unwrap();
        for step in [
            LiveStep::Began("Up to now: ".into()),
            LiveStep::Text("One ".into()),
            LiveStep::Text("two".into()),
            LiveStep::Ended,
            LiveStep::Began("".into()),
        ] {
            let expected = LiveText::new("m1", step).in_turn(Some("t1"));
            assert!(steps.recv().await.unwrap() == expected);
        }
        // The end of the turn names it elsewhere. The message is known by then.
        assert!(steps.recv().await.unwrap() == LiveText::new("m1", LiveStep::Ended));
        // The connection ends with its reader.
        drop(steps);
        server.await.unwrap();
    }

    #[test]
    fn a_long_run_of_tools_leaves_a_text_tail_in_the_same_read_only_on_request() {
        let session = Session::new(
            Address::new("codex", "019a5f00-1111-7222-8333-444455556666").unwrap(),
            SessionState::new(Status::Busy),
        );
        let mut items = (0..95).map(|i| json!({
            "id":format!("m{i}"),"type":"agentMessage","text":"Progress","completedAtMs":1000
        })).collect::<Vec<_>>();
        items.extend((0..110).map(|i| {
            json!({
                "id":format!("c{i}"),"type":"commandExecution","command":"ls","status":"completed"
            })
        }));
        let thread = json!({"turns":[{"id":"turn","status":"inProgress","items":items}]});
        let mut query = ReadQuery {
            last: Some(100),
            include_activity: true,
            recent: true,
            ..Default::default()
        };
        let tools = read_history(&thread, &session, &query).unwrap();
        assert!(tools.entries.is_empty() && tools.earlier.is_none());
        assert_eq!(tools.activities.len(), 100);
        query.text_tail = Some((40, 80));
        let page = read_history(&thread, &session, &query).unwrap();
        assert_eq!(page.activities, tools.activities);
        assert_eq!(page.entries.len(), 80);
        assert_eq!(page.entries[0].id, "m15");
        assert_eq!(page.earlier, Some(true));
        assert_eq!(page.cursor, tools.cursor);
    }

    fn incoming() -> Value {
        json!({
            "type":"functionCallOutput","id":"peer","namespace":"codex_tui",
            "name":"send_message_to_thread","kind":"delegation","isSteer":true,
            "output":"<codex_delegation>\n  <source_thread_id>019a5f00-1111-7222-8333-444455556667</source_thread_id>\n  <input>Check the export</input>\n</codex_delegation>",
            "completedAtMs": 1_800_000_000_000_i64
        })
    }

    #[test]
    fn only_native_codex_delegations_are_peer_messages() {
        let session = Session::new(
            Address::new("codex", "019a5f00-1111-7222-8333-444455556666").unwrap(),
            SessionState::new(Status::Busy),
        );
        let read = |item: &Value| {
            // The final item anchors the cursor even when the candidate
            // lacks an identity and cannot be a message.
            let thread = json!({"turns":[{"id":"t","status":"completed","items":[
                item, {"id":"end","type":"reasoning"}
            ]}]});
            read_history(&thread, &session, &ReadQuery::default())
                .unwrap()
                .entries
        };
        let native = incoming();
        let entries = read(&native);
        assert_eq!(entries.len(), 1);
        let peer = &entries[0];
        assert_eq!(peer.author, Author::new(AuthorKind::Peer, false));
        assert_eq!(peer.role, Some(ConversationRole::User));
        assert_eq!(peer.turn_id.as_deref(), Some("t"));
        assert_eq!(peer.at, util::timestamp(&native["completedAtMs"]));
        assert!(peer.envelope.is_none());
        assert_eq!(peer.text, native["output"]);
        for field in ["type", "kind", "namespace", "name", "output"] {
            let mut other = native.clone();
            other[field] = json!("other");
            assert!(!is_message(&other), "{field}");
            assert!(read(&other).is_empty(), "{field}");
        }
        for id in [Value::Null, json!("")] {
            let mut other = native.clone();
            other["id"] = id;
            assert!(!is_message(&other));
            assert!(read(&other).is_empty());
        }
        let example = json!({"id":"example","type":"userMessage","content":[
            {"type":"text","text":native["output"]}
        ]});
        assert_eq!(read(&example)[0].author.kind, AuthorKind::Unknown);
    }

    #[tokio::test]
    async fn recent_history_pages_from_the_end_and_older_services_send_everything() {
        const ID: &str = "019a5f00-1111-7222-8333-444455556666";
        let row = |turn: &str, item: Value| json!({"turnId":turn,"item":item,"completedAtMs":1000});
        let message = |id: &str, kind: &str, text: &str| match kind {
            "userMessage" => json!({"id":id,"type":kind,"content":[{"type":"text","text":text}]}),
            _ => json!({"id":id,"type":kind,"text":text}),
        };
        let command =
            json!({"id":"c","type":"commandExecution","command":"ls","status":"completed"});
        // Newest first, over two pages.
        let mut running = row("t3", message("a3", "agentMessage", "unfinished"));
        running["completedAtMs"] = Value::Null;
        let pages = [
            json!({"data":[running, row("t3", message("u3", "userMessage", "third")),
                row("t2", command.clone())],"nextCursor":"more"}),
            // A page boundary can move while more items arrive.
            json!({"data":[row("t3", message("u3", "userMessage", "third")),
                row("t2", command), row("t2", message("a2", "agentMessage", "second reply")),
                row("t2", message("u2", "userMessage", "second")),
                row("t1", message("u1", "userMessage", "first"))],"nextCursor":"older"}),
        ];
        let full = json!({"id":ID,"turns":[{"id":"t1","status":"completed","items":[
            message("u1", "userMessage", "first")]}]});
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("control.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let backend = CodexBackend::new(CodexOptions {
            socket: Some(path),
            home: Some(dir.path().into()),
            timeout: Duration::from_secs(2),
            ..Default::default()
        });
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let mut reads = 0;
            let mut declined = [-32601, -32601, -32600, -32602].into_iter();
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let request: Value = serde_json::from_str(&text).unwrap();
                let params = &request["params"];
                let reply = match request["method"].as_str().unwrap() {
                    "initialize" => json!({}),
                    "initialized" => continue,
                    "thread/read" if params["includeTurns"] == true => {
                        assert!(reads >= 3, "a paged thread is never loaded whole");
                        json!({"thread":full})
                    }
                    "thread/read" => json!({"thread":{"id":ID}}),
                    "thread/items/list" if (1..3).contains(&reads) => {
                        // One ongoing turn spans more than the automatic
                        // read budget. A deliberate read may cross it.
                        let page = params["cursor"].as_u64().unwrap_or_default();
                        if page < 6 {
                            let items = (0..100)
                                .map(|i| {
                                    let id = format!("c-{page}-{i}");
                                    row("t3", json!({"id":id,"type":"reasoning"}))
                                })
                                .collect::<Vec<_>>();
                            json!({"data":items,"nextCursor":page + 1})
                        } else {
                            json!({"data":[
                                row("t3", message("u3", "userMessage", "third")),
                                row("t3", message("b", "agentMessage", "same")),
                                row("t3", message("b", "agentMessage", "same")),
                                row("t3", incoming()),
                                row("t3", message("a", "agentMessage", "same"))
                            ]})
                        }
                    }
                    "thread/items/list" if reads == 0 => {
                        assert_eq!(params["sortDirection"], "desc");
                        let second = params["cursor"] == "more";
                        pages[usize::from(second)].clone()
                    }
                    "thread/turns/list" => {
                        reads += 1;
                        json!({"data":[{"id":"t3","status":"inProgress"},{"id":"t2","status":"completed"}]})
                    }
                    _ => Value::Null,
                };
                let mut answer = json!({"id":request["id"]});
                if reply.is_null() {
                    answer["error"] =
                        json!({"code":declined.next().unwrap(),"message":"paging unavailable"});
                } else {
                    answer["result"] = reply;
                }
                ws.send(Message::Text(answer.to_string().into()))
                    .await
                    .unwrap();
            }
        });
        let session = Session::new(
            Address::new("codex", ID).unwrap(),
            SessionState::new(Status::Busy),
        );
        let query = ReadQuery {
            last: Some(4),
            include_activity: true,
            recent: true,
            text_tail: Some((4, 4)),
            ..Default::default()
        };
        let page = backend.read(&session, &query).await.unwrap();
        let texts = page.entries.iter().map(|e| e.text.as_str());
        // The unfinished reply appears once it is complete. The extra
        // prompt comes from the same read as the four most recent records.
        assert_eq!(
            texts.collect::<Vec<_>>(),
            ["first", "second", "second reply", "third"]
        );
        assert_eq!(page.entries[3].turn_id.as_deref(), Some("t3"));
        assert_eq!(page.activities.len(), 1);
        assert_eq!(page.activities[0].turn_id.as_deref(), Some("t2"));
        let sparse = backend.read(&session, &query).await.unwrap();
        assert!(sparse.earlier == Some(true) && sparse.entries.is_empty());
        let earlier = backend.earlier(&session, "u3", 3).await.unwrap();
        let ids = earlier.iter().map(|e| e.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids, ["a", "peer", "b"]);
        assert_eq!(earlier[1].author.kind, AuthorKind::Peer);
        let page = backend.read(&session, &query).await.unwrap();
        assert_eq!(page.entries.len(), 1);
        assert_eq!(page.entries[0].text, "first");
        for _ in 0..3 {
            assert!(backend.earlier(&session, "u1", 3).await.unwrap().is_empty());
        }
        drop(backend);
        server.await.unwrap();
    }

    #[test]
    fn rollout_context_verifies_identity_and_ignores_partial_or_previous_turn_usage() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("thread.jsonl");
        let text = concat!(
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"thread\"}}\n",
            "{\"type\":\"turn_context\",\"payload\":{\"model\":\"test\",\"effort\":\"high\",\"approval_policy\":\"on-request\",\"sandbox_policy\":{\"type\":\"workspace-write\"}}}\n",
            "{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"model_context_window\":1000,\"last_token_usage\":{\"input_tokens\":30},\"total_token_usage\":{\"input_tokens\":9345}}}}\n"
        );
        let other = r#"{"type":"turn_context","payload":{"model":"new"}}"#;
        std::fs::write(&path, format!("{text}{other}")).unwrap();
        assert!(rollout_context(&path, "unrelated").is_none());
        let obs = rollout_context(&path, "thread").unwrap();
        assert_eq!(obs.model.as_deref(), Some("test"));
        assert_eq!(obs.effort.as_deref(), Some("high"));
        assert_eq!(obs.permissions.as_deref(), Some("on-request"));
        assert_eq!(obs.sandbox.as_deref(), Some("workspace-write"));
        assert_eq!((obs.input_tokens, obs.window), (Some(30), Some(1000)));
        std::fs::write(&path, format!("{text}{other}\n")).unwrap();
        let obs = rollout_context(&path, "thread").unwrap();
        assert_eq!(obs.model.as_deref(), Some("new"));
        assert_eq!((obs.input_tokens, obs.window), (None, None));
        assert!(obs.permissions.is_none());
        assert_eq!(obs.limits, Default::default());

        // The last record of each limit counts, also after a new turn.
        let part = |used: f64, minutes: u32| json!({"used_percent":used,"window_minutes":minutes,"resets_at":1_762_700_000});
        let limit = |id: &str, name: Value, primary: Value, secondary: Value| json!({"limit_id":id,"limit_name":name,"primary":primary,"secondary":secondary,"plan_type":"pro"});
        let records = [
            limit("codex", Value::Null, part(6.4, 300), part(2., 10_080)),
            limit("other", json!("Other"), part(80., 10_080), Value::Null),
            limit("codex", Value::Null, part(7.5, 300), part(3., 10_080)),
            Value::Null,
        ];
        let mut text = format!("{text}{other}\n");
        for (second, limits) in records.iter().enumerate() {
            let row = json!({"type":"event_msg","timestamp":format!("2025-11-08T11:06:4{second}.5Z"),
                "payload":{"type":"token_count","info":null,"rate_limits":limits}});
            text += &format!("{row}\n");
        }
        std::fs::write(&path, format!("{text}{other}\n")).unwrap();
        let limits = rollout_context(&path, "thread").unwrap().limits;
        assert_eq!(limits.plan.as_deref(), Some("pro"));
        let window = |scope: Option<&str>, minutes, used, at| crate::NativeWindow {
            scope: scope.map(str::to_owned),
            minutes: Some(minutes),
            used,
            resets: Some(1_762_700_000),
            at,
        };
        assert_eq!(
            limits.windows,
            [
                window(Some("Other"), 10_080, 80, 1_762_600_001),
                window(None, 300, 8, 1_762_600_002),
                window(None, 10_080, 3, 1_762_600_002),
            ]
        );
        // Another plan belongs to another account.
        let mut moved = limit("codex", Value::Null, part(1., 300), Value::Null);
        moved["plan_type"] = json!("plus");
        let row = json!({"type":"event_msg","timestamp":"2025-11-08T11:06:45Z",
            "payload":{"type":"token_count","info":null,"rate_limits":moved}});
        // A record with a time ahead of the clock does not replace a valid one.
        let ahead = json!({"type":"event_msg","timestamp":i64::MAX,
            "payload":{"type":"token_count","info":null,"rate_limits":records[0]}});
        std::fs::write(&path, format!("{text}{row}\n{ahead}\n")).unwrap();
        let limits = rollout_context(&path, "thread").unwrap().limits;
        assert_eq!(limits.plan.as_deref(), Some("plus"));
        assert_eq!(limits.windows, [window(None, 300, 1, 1_762_600_005)]);
    }

    #[tokio::test]
    async fn usage_limits_take_one_call_on_a_connection_of_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("control.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let backend = CodexBackend::new(CodexOptions {
            socket: Some(path),
            home: Some(dir.path().into()),
            timeout: Duration::from_secs(2),
            ..Default::default()
        });
        let part = |used: u8, minutes: u32| json!({"usedPercent":used,"windowDurationMins":minutes,"resetsAt":1_762_700_000});
        let main = json!({"limitId":"codex","limitName":"All","primary":part(6, 300),
            "secondary":part(120, 10_080),"planType":"plus","credits":{"balance":"12.34"}});
        let refusal = |text: &str| json!({"error":{"code":-32600,"message":text}});
        let many = (0..20).map(|n| {
            (
                format!("l{n}"),
                json!({"limitId":"l","primary":part(1, 60)}),
            )
        });
        let many: serde_json::Map<_, _> = many.collect();
        let answers = [
            json!({"result":{"accountId":"account-1","rateLimits":main,"rateLimitsByLimitId":{
                "codex":main,
                "unnamed":{"limitId":"unnamed","primary":part(1, 60)},
                "x":{"limitId":"x","limitName":"person@example.test","primary":part(2, 60)},
                "y":{"limitId":"person@example.test","primary":part(3, 60)},
                "broken":{"limitId":"broken","primary":{"windowDurationMins":300}}}}}),
            json!({"result":{"rateLimits":{"primary":part(7, 300),"planType":"unknown"}}}),
            json!({"result":{"rateLimits":{"primary":part(7, 300),"planType":"person@example.test"}}}),
            json!({"result":{"rateLimitsByLimitId":many}}),
            refusal("chatgpt authentication required to read rate limits"),
            json!({"result":{"rateLimits":{"primary":null}}}),
            refusal("codex account authentication required to read rate limits"),
            Value::Null,
        ];
        let server = tokio::spawn(async move {
            for answer in answers {
                let (stream, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
                let mut methods = vec![];
                while let Some(Ok(Message::Text(text))) = ws.next().await {
                    let request: Value = serde_json::from_str(&text).unwrap();
                    methods.push(request["method"].as_str().unwrap().to_owned());
                    let mut reply = match methods.len() {
                        1 => json!({"result":{}}),
                        2 => continue,
                        // The service is gone before it answers.
                        _ if answer.is_null() => break,
                        _ => answer.clone(),
                    };
                    assert!(methods.len() == 1 || request["params"].is_null());
                    reply["id"] = request["id"].clone();
                    ws.send(Message::Text(reply.to_string().into()))
                        .await
                        .unwrap();
                }
                assert_eq!(
                    methods,
                    ["initialize", "initialized", "account/rateLimits/read"]
                );
            }
            let again = tokio::time::timeout(Duration::from_millis(100), listener.accept());
            assert!(again.await.is_err());
        });
        let limits = backend.limits().await.unwrap();
        assert_eq!(limits.plan.as_deref(), Some("plus"));
        let shown = |limits: &crate::NativeLimits| -> Vec<_> {
            let windows = limits.windows.iter();
            windows
                .map(|w| (w.scope.clone(), w.minutes.unwrap(), w.used))
                .collect()
        };
        assert_eq!(
            shown(&limits),
            [
                (None, 300, 6),
                (None, 10_080, 100),
                (Some("unnamed".into()), 60, 1),
                (Some("x".into()), 60, 2)
            ]
        );
        // An older service knows one limit only.
        for _ in ["unknown", "person@example.test"] {
            let limits = backend.limits().await.unwrap();
            assert_eq!((shown(&limits), limits.plan), (vec![(None, 300, 7)], None));
        }
        assert_eq!(backend.limits().await.unwrap().windows.len(), 16);
        assert_eq!(backend.limits().await.unwrap(), Default::default());
        for code in [
            ErrorCode::Incompatible,
            ErrorCode::Incompatible,
            ErrorCode::BackendUnavailable,
        ] {
            assert_eq!(backend.limits().await.unwrap_err().code(), code);
        }
        server.await.unwrap();
    }
}

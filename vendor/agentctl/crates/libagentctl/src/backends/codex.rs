//! Codex's public queue command and read-only local app-server RPC.
use super::util;
use crate::{
    Backend, DeliverOptions, Delivered, Error, ReadPage, ReadQuery, Result, TurnCompletion,
    WatchTrigger, envelope,
};
use agentctl_protocol::*;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::OsString,
    fmt,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::net::UnixStream;
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message};

const LIMIT: usize = 100 * 1024;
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
        client
            .call(
                "initialize",
                json!({"clientInfo":{"name":"agentctl","title":"agentctl session library","version":env!("CARGO_PKG_VERSION")}}),
            )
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
        let thread = self.read_thread(&session.id, true).await?;
        read_history(&thread, session, query)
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
    session.can_receive = status != Status::Offline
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
            let frame = tokio::select! {
                biased;
                _ = tx.closed() => return,
                frame = client.socket.next() => frame,
            };
            match frame {
                Some(Ok(Message::Text(text))) => {
                    let Ok(value) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    // Strictly read-only: ignore server requests (messages with an `id`).
                    if value.get("id").is_some() {
                        continue;
                    }
                    let Some(method) = value.get("method").and_then(Value::as_str) else {
                        continue;
                    };
                    let params = value.get("params").unwrap_or(&Value::Null);
                    match method {
                        "thread/started" => {
                            if let Some(id) = notification_thread_id(params)
                                && let Ok(addr) = Address::new("codex", id)
                                && !try_emit_trigger(&tx, WatchTrigger::SessionChanged(addr))
                            {
                                return;
                            }
                            if !try_emit_trigger(&tx, WatchTrigger::DiscoveryChanged) {
                                return;
                            }
                        }
                        "thread/status/changed" | "thread/name/updated" => {
                            let trigger = notification_thread_id(params)
                                .and_then(|id| Address::new("codex", id).ok())
                                .map(WatchTrigger::SessionChanged)
                                .unwrap_or(WatchTrigger::DiscoveryChanged);
                            if !try_emit_trigger(&tx, trigger) {
                                return;
                            }
                        }
                        _ => {}
                    }
                }
                Some(Ok(Message::Ping(data))) => {
                    let pong = tokio::select! {
                        biased;
                        _ = tx.closed() => return,
                        res = tokio::time::timeout(
                            backend.options.timeout,
                            client.socket.send(Message::Pong(data)),
                        ) => res,
                    };
                    if !matches!(pong, Ok(Ok(()))) {
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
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
    let turns = thread["turns"]
        .as_array()
        .ok_or_else(|| Error::incompatible("codex", "turn history"))?;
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

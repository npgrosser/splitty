//! Passive Antigravity CLI discovery and text reading. Starts `agy` only for a
//! question about its usage limits.
//!
//! Observed with Linux CLI 1.5.1. ACP load/resume opens another executor and is
//! deliberately excluded: it is not a transport to an existing ordinary TUI.
use super::{limits, util};
use crate::{Backend, DeliverOptions, Delivered, Error, ReadPage, ReadQuery, Result, envelope};
use agentctl_protocol::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MAX_CACHE: u64 = 16 * 1024 * 1024;
const MAX_TRANSCRIPT: u64 = 128 * 1024 * 1024;
const MAX_SESSIONS: usize = 100_000;

/// Native data location. No credentials, hooks or API are used.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AgyOptions {
    /// Program for the usage limits; default AGENTCTL_AGY_BIN. None reports none.
    pub executable: Option<PathBuf>,
    /// Bounds a query for the usage limits; default 15 seconds.
    pub limits_timeout: Duration,
    /// AGENTCTL_AGY_DATA_DIR, otherwise HOME/.gemini/antigravity-cli.
    /// Set explicitly for a CLI using a different native app-data directory.
    pub data_dir: Option<PathBuf>,
}
impl Default for AgyOptions {
    fn default() -> Self {
        Self {
            executable: std::env::var_os("AGENTCTL_AGY_BIN").map(PathBuf::from),
            limits_timeout: limits::TIME,
            data_dir: std::env::var_os("AGENTCTL_AGY_DATA_DIR")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME")
                        .map(|home| PathBuf::from(home).join(".gemini/antigravity-cli"))
                }),
        }
    }
}

/// Read-only adapter. Every call rechecks native files and process presence.
#[derive(Debug, Clone)]
pub struct AgyBackend {
    options: AgyOptions,
}
impl AgyBackend {
    /// Construct without I/O. Availability is checked on each operation.
    pub fn new(options: AgyOptions) -> Self {
        Self { options }
    }
    fn root(&self) -> Result<PathBuf> {
        let root = self
            .options
            .data_dir
            .as_deref()
            .filter(|path| !path.as_os_str().is_empty())
            .ok_or_else(|| Error::unavailable("agy"))?;
        let root = root.canonicalize().map_err(|_| Error::unavailable("agy"))?;
        let metadata = root.metadata().map_err(|_| Error::unavailable("agy"))?;
        if !metadata.is_dir() || metadata.uid() != rustix::process::geteuid().as_raw() {
            return Err(Error::unavailable("agy"));
        }
        Ok(root)
    }
}

#[async_trait::async_trait]
impl Backend for AgyBackend {
    fn kind(&self) -> &str {
        "agy"
    }
    fn reports_limits(&self) -> bool {
        self.options.executable.is_some()
    }
    async fn limits(&self) -> Result<crate::NativeLimits> {
        let program = self.options.executable.as_deref();
        let question = limits::Question {
            directory: Path::new("/"),
            backend: "agy",
            program: program.ok_or_else(|| Error::unavailable("agy"))?,
            // Without it a shared server can start and stay.
            args: &["--no-server", "usage", "--json"],
            env: vec![],
            input: None,
            limit: self.options.limits_timeout,
        };
        question.ask(limits::agy).await
    }
    fn observes_state(&self) -> bool {
        false
    }
    fn supports_direct_lookup(&self, id: &str) -> bool {
        validate_id(id).is_ok()
    }

    async fn info(&self) -> BackendInfo {
        let status = match self.root() {
            Ok(_) => {
                let mut status = BackendStatus::available("agy");
                // There is no passive, established installed-version source.
                status.compat = Some(Compat::Untested);
                status
            }
            Err(error) => BackendStatus::unavailable("agy", error.code(), error.to_string()),
        };
        let mut info = BackendInfo::new(status);
        info.tested_versions = vec!["1.5.1".into()];
        for operation in [
            "session/list",
            "session/get",
            "session/read",
            "session/watch",
        ] {
            info.operations.insert(
                operation.into(),
                OperationInfo::supported(Stability::Observed),
            );
        }
        for operation in ["message/send", "message/ask", "session/wait", "self/get"] {
            let mut capability = OperationInfo::supported(Stability::Observed);
            capability.supported = false;
            capability.stability = None;
            info.operations.insert(operation.into(), capability);
        }
        info
    }

    async fn list(&self, input: &SessionListInput) -> Result<Vec<Session>> {
        let root = self.root()?;
        let input = input.clone();
        tokio::task::spawn_blocking(move || list_sessions(&root, &input))
            .await
            .map_err(|_| Error::new(ErrorCode::Internal, "Antigravity discovery task failed"))?
    }

    async fn session(&self, id: &str) -> Result<Session> {
        if validate_id(id).is_err() {
            return Err(Error::new(
                ErrorCode::TargetNotFound,
                "Antigravity session not found",
            ));
        }
        let root = self.root()?;
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || get_session(&root, &id))
            .await
            .map_err(|_| Error::new(ErrorCode::Internal, "Antigravity discovery task failed"))?
    }

    async fn deliver(
        &self,
        _session: &Session,
        _rendered: &str,
        _options: &DeliverOptions,
    ) -> Result<Delivered> {
        Err(Error::new(
            ErrorCode::Unsupported,
            "Antigravity is read-only; no verified transport to an existing TUI",
        ))
    }

    async fn position(&self, session: &Session) -> Result<Cursor> {
        validate_session(session)?;
        let root = self.root()?;
        let address = session.address.clone();
        tokio::task::spawn_blocking(move || {
            let snapshot = Snapshot::open(&root, address.id())?;
            snapshot.cursor(&root, &address, snapshot.stable_end()?)
        })
        .await
        .map_err(|_| Error::new(ErrorCode::Internal, "Antigravity position task failed"))?
    }

    async fn read(&self, session: &Session, query: &ReadQuery) -> Result<ReadPage> {
        validate_session(session)?;
        let root = self.root()?;
        let session = session.clone();
        let query = query.clone();
        tokio::task::spawn_blocking(move || read_transcript(&root, &session, &query))
            .await
            .map_err(|_| Error::new(ErrorCode::Internal, "Antigravity transcript task failed"))?
    }
    async fn history_revision(&self, session: &Session) -> Result<Option<String>> {
        validate_session(session)?;
        let root = self.root()?;
        let id = session.id.clone();
        tokio::task::spawn_blocking(move || {
            let file = open_native(&transcript_path(&root, &id)?)?;
            Ok(Some(util::file_revision(
                &file.metadata().map_err(|_| Error::unavailable("agy"))?,
            )))
        })
        .await
        .map_err(|_| Error::new(ErrorCode::Internal, "Antigravity revision task failed"))?
    }
    // No ordinary shell-tool session identity has been established.
}

fn validate_id(id: &str) -> Result<()> {
    if uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.hyphenated().to_string() == id) {
        Ok(())
    } else {
        Err(Error::incompatible("agy", "session/id"))
    }
}
fn validate_session(session: &Session) -> Result<()> {
    if session.address.backend() != "agy"
        || session.address.id() != session.id
        || session.backend != "agy"
    {
        return Err(Error::incompatible("agy", "session/id"));
    }
    validate_id(&session.id)
}

/// Child components must be native directories/files, not symlinks to other data.
fn native_path(root: &Path, relative: &Path) -> Result<PathBuf> {
    let mut path = root.to_path_buf();
    for component in relative.components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return Err(Error::incompatible("agy", "native path"));
        }
        path.push(component);
        let metadata = fs::symlink_metadata(&path).map_err(|_| Error::unavailable("agy"))?;
        if metadata.file_type().is_symlink()
            || metadata.uid() != rustix::process::geteuid().as_raw()
        {
            return Err(Error::incompatible("agy", "native path"));
        }
    }
    Ok(path)
}
fn open_native(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
        .map_err(|_| Error::unavailable("agy"))?;
    let metadata = file.metadata().map_err(|_| Error::unavailable("agy"))?;
    if !metadata.is_file() || metadata.uid() != rustix::process::geteuid().as_raw() {
        return Err(Error::incompatible("agy", "native file"));
    }
    Ok(file)
}
fn optional_json(root: &Path, relative: &str) -> Result<Option<Value>> {
    if !root
        .join(relative)
        .try_exists()
        .map_err(|_| Error::unavailable("agy"))?
    {
        return Ok(None);
    }
    let file = open_native(&native_path(root, Path::new(relative))?)?;
    if file
        .metadata()
        .map_err(|_| Error::unavailable("agy"))?
        .len()
        > MAX_CACHE
    {
        return Err(Error::incompatible("agy", "metadata cache size"));
    }
    // Without a buffer the parser reads each byte with a system call.
    let mut bytes = Vec::new();
    file.take(MAX_CACHE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::unavailable("agy"))?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| Error::incompatible("agy", "metadata cache"))
}

fn validate_cache_row(id: &str, value: &Value) -> Result<()> {
    let row = value
        .as_object()
        .ok_or_else(|| Error::incompatible("agy", "metadata cache entry"))?;
    // Native internal/cache-placeholder rows can omit the summary.
    // The canonical map key still identifies retained data; only the
    // independently verified presence lock can establish liveness.
    // A supplied summary must agree with that key before using it.
    if let Some(summary) = row.get("summary").filter(|summary| !summary.is_null())
        && summary["ID"].as_str() != Some(id)
    {
        return Err(Error::incompatible("agy", "metadata session identity"));
    }
    Ok(())
}

fn build_session(
    root: &Path,
    id: &str,
    presence: Presence,
    summary_row: Option<&Summary>,
    cache_value: Option<&Value>,
    relationship_problem: Option<&str>,
) -> Result<Session> {
    let mut state = SessionState::new(Status::Unknown);
    state.source = Some(StateSource::Unknown);
    state.raw = Some(if presence.present {
        "native CLI presence; execution state unavailable".into()
    } else {
        "retained conversation; execution state unavailable".into()
    });
    let mut session = Session::new(Address::new("agy", id)?, state);
    session.pid = presence.pid;
    session.receive_mode = Some(ReceiveMode::None);
    session.ext.insert(
        "presence".into(),
        if presence.present {
            "present"
        } else if presence.known {
            "absent"
        } else {
            "unknown"
        }
        .into(),
    );
    session
        .ext
        .insert("activity_supported".into(), false.into());
    if let Some(problem) = relationship_problem {
        session
            .ext
            .insert("hierarchy_problem".into(), problem.to_owned().into());
    }
    if let Some(row) = summary_row {
        session.parent = row
            .parent
            .as_deref()
            .map(|p| Address::new("agy", p))
            .transpose()?;
        // agent_name identifies the native profile (e.g. research), not a nickname.
        session.agent_role = row.role.clone();
        session.name = row.title.clone();
        session.cwd = row.cwd.clone();
    }
    if let Some(value) = cache_value {
        let summary = &value["summary"];
        session.name = summary["Title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or(session.name);
        session.cwd = summary["WorkspaceURIs"]
            .as_array()
            .and_then(|uris| uris.first())
            .and_then(Value::as_str)
            .and_then(file_uri)
            .or(session.cwd);
        session.updated_at = util::timestamp(&summary["UpdatedAt"]);
    }
    session.can_read = transcript_path(root, id)
        .and_then(|path| open_native(&path))
        .is_ok();
    Ok(session)
}

fn get_session(root: &Path, id: &str) -> Result<Session> {
    let metadata = optional_json(root, "cache/conversation_metadata.json")?;
    let summaries = metadata
        .as_ref()
        .map(|value| {
            value["conversations"]
                .as_object()
                .ok_or_else(|| Error::incompatible("agy", "metadata cache"))
        })
        .transpose()?;
    let cache_value = summaries.and_then(|map| map.get(id));
    if let Some(value) = cache_value {
        validate_cache_row(id, value)?;
    }
    let (summary_row, relationship_problem) = match read_summary_one(root, id) {
        Ok(row) => (row, None),
        Err(error) => (None, Some(error.to_string())),
    };
    let has_presence = {
        let dir = root.join("presence");
        if dir.try_exists().map_err(|_| Error::unavailable("agy"))? {
            let dir = native_path(root, Path::new("presence"))?;
            fs::symlink_metadata(dir.join(format!("{id}.lock"))).is_ok()
        } else {
            false
        }
    };
    let has_brain = {
        let dir = root.join("brain");
        if dir.try_exists().map_err(|_| Error::unavailable("agy"))? {
            let dir = native_path(root, Path::new("brain"))?;
            fs::symlink_metadata(dir.join(id)).is_ok()
        } else {
            false
        }
    };
    if summary_row.is_none() && cache_value.is_none() && !has_presence && !has_brain {
        return Err(Error::new(
            ErrorCode::TargetNotFound,
            "Antigravity session not found",
        ));
    }
    let presence = presence(root, id, &Locks::read())?;
    build_session(
        root,
        id,
        presence,
        summary_row.as_ref(),
        cache_value,
        relationship_problem.as_deref(),
    )
}

/// Conversations with an entry in a native directory, named by id and suffix.
fn recorded(root: &Path, directory: &str, suffix: &str, ids: &mut BTreeSet<String>) -> Result<()> {
    if !root
        .join(directory)
        .try_exists()
        .map_err(|_| Error::unavailable("agy"))?
    {
        return Ok(());
    }
    let path = native_path(root, Path::new(directory))?;
    for entry in fs::read_dir(path).map_err(|_| Error::unavailable("agy"))? {
        let entry = entry.map_err(|_| Error::unavailable("agy"))?;
        let name = entry.file_name();
        if let Some(id) = name.to_str().and_then(|name| name.strip_suffix(suffix))
            && validate_id(id).is_ok()
        {
            ids.insert(id.to_string());
        }
        if ids.len() > MAX_SESSIONS {
            return Err(Error::incompatible("agy", "session count"));
        }
    }
    Ok(())
}

fn list_sessions(root: &Path, input: &SessionListInput) -> Result<Vec<Session>> {
    let offline = input.include_offline.unwrap_or(false);
    let mut ids = BTreeSet::new();
    recorded(root, "presence", ".lock", &mut ids)?;
    let locks = Locks::read();
    let mut presences = BTreeMap::new();
    for id in &ids {
        presences.insert(id.clone(), presence(root, id, &locks)?);
    }
    // Watches ask every few seconds, also while no CLI runs. The rest is
    // megabytes of retained conversations.
    if !offline && !presences.values().any(|presence| presence.present) {
        return Ok(vec![]);
    }
    let metadata = optional_json(root, "cache/conversation_metadata.json")?;
    let summaries = metadata
        .as_ref()
        .map(|value| {
            value["conversations"]
                .as_object()
                .ok_or_else(|| Error::incompatible("agy", "metadata cache"))
        })
        .transpose()?;
    // The CLI's JSON cache omits parent IDs and summaries for internal children.
    // An absent/unsupported optional database must not hide ordinary sessions.
    let (relationships, relationship_problem) = match read_summaries(root) {
        Ok(rows) => (rows, None),
        Err(error) => (BTreeMap::new(), Some(error.to_string())),
    };
    ids.extend(relationships.keys().cloned());
    if let Some(summaries) = summaries {
        for (id, value) in summaries {
            validate_id(id)?;
            validate_cache_row(id, value)?;
            ids.insert(id.clone());
            if ids.len() > MAX_SESSIONS {
                return Err(Error::incompatible("agy", "session count"));
            }
        }
    }
    recorded(root, "brain", "", &mut ids)?;
    for id in ids {
        presences.entry(id).or_insert(Presence {
            present: false,
            pid: None,
            known: true,
        });
    }
    let mut visible: BTreeSet<_> = presences
        .iter()
        .filter(|(_, p)| p.present)
        .map(|(id, _)| id.clone())
        .collect();
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (id, row) in &relationships {
        if let Some(parent) = &row.parent {
            children.entry(parent).or_default().push(id);
        }
    }
    let mut pending: VecDeque<_> = visible.iter().cloned().collect();
    while let Some(parent) = pending.pop_front() {
        for child in children.get(parent.as_str()).into_iter().flatten() {
            if visible.insert((*child).into()) {
                pending.push_back((*child).into());
            }
        }
    }
    let mut sessions = Vec::new();
    for (id, presence) in presences {
        if !offline && !visible.contains(&id) {
            continue;
        }
        let session = build_session(
            root,
            &id,
            presence,
            relationships.get(&id),
            summaries.and_then(|summaries| summaries.get(&id)),
            relationship_problem.as_deref(),
        )?;
        if input
            .cwd
            .as_ref()
            .is_none_or(|cwd| session.cwd.as_ref() == Some(cwd))
        {
            sessions.push(session);
        }
    }
    Ok(sessions)
}

#[derive(Debug)]
struct Summary {
    parent: Option<String>,
    role: Option<String>,
    title: Option<String>,
    cwd: Option<String>,
}

fn open_summaries_db(root: &Path) -> Result<Option<rusqlite::Connection>> {
    let relative = Path::new("conversation_summaries.db");
    if !root
        .join(relative)
        .try_exists()
        .map_err(|_| Error::unavailable("agy"))?
    {
        return Ok(None);
    }
    let path = native_path(root, relative)?;
    // Reject symlinks/foreign files, including SQLite sidecars. Never create a DB,
    // change journal mode, migrate tables, or request a write transaction.
    open_native(&path)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = format!("conversation_summaries.db{suffix}");
        if root
            .join(&sidecar)
            .try_exists()
            .map_err(|_| Error::unavailable("agy"))?
        {
            open_native(&native_path(root, Path::new(&sidecar))?)?;
        }
    }
    let invalid = |_| Error::incompatible("agy", "subagent summary database");
    let mut db = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
            | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(invalid)?;
    db.busy_timeout(Duration::from_millis(50))
        .map_err(invalid)?;
    let started = Instant::now();
    db.progress_handler(
        1000,
        Some(move || started.elapsed() > Duration::from_millis(250)),
    )
    .map_err(invalid)?;
    Ok(Some(db))
}

fn parse_summary_row(row: &rusqlite::Row<'_>) -> Result<(String, Summary)> {
    let invalid = |_| Error::incompatible("agy", "subagent summary database");
    let id: String = row.get(0).map_err(invalid)?;
    validate_id(&id)?;
    let parent: String = row.get(1).map_err(invalid)?;
    let parent = (!parent.is_empty()).then_some(parent);
    if let Some(parent) = &parent {
        validate_id(parent)?;
        if parent == &id {
            return Err(Error::incompatible("agy", "self-parent conversation"));
        }
    }
    let role: String = row.get(2).map_err(invalid)?;
    let title: String = row.get(3).map_err(invalid)?;
    let uris: String = row.get(4).map_err(invalid)?;
    let cwd = serde_json::from_str::<Vec<String>>(&uris)
        .ok()
        .and_then(|uris| uris.first().and_then(|uri| file_uri(uri)));
    Ok((
        id,
        Summary {
            parent,
            role: (!role.is_empty()).then_some(role),
            title: (!title.is_empty()).then_some(title),
            cwd,
        },
    ))
}

fn read_summary_one(root: &Path, id: &str) -> Result<Option<Summary>> {
    let Some(db) = open_summaries_db(root)? else {
        return Ok(None);
    };
    let invalid = |_| Error::incompatible("agy", "subagent summary database");
    let mut query = db
        .prepare("SELECT conversation_id, parent_conversation_id, agent_name, title, workspace_uris FROM conversation_summaries WHERE conversation_id = ?1 LIMIT 1")
        .map_err(invalid)?;
    let mut rows = query.query([id]).map_err(invalid)?;
    match rows.next().map_err(invalid)? {
        Some(row) => {
            let (row_id, summary) = parse_summary_row(row)?;
            if row_id != id {
                return Err(Error::incompatible("agy", "subagent summary database"));
            }
            Ok(Some(summary))
        }
        None => Ok(None),
    }
}

fn read_summaries(root: &Path) -> Result<BTreeMap<String, Summary>> {
    let Some(db) = open_summaries_db(root)? else {
        return Ok(BTreeMap::new());
    };
    let invalid = |_| Error::incompatible("agy", "subagent summary database");
    let mut query = db
        .prepare("SELECT conversation_id, parent_conversation_id, agent_name, title, workspace_uris FROM conversation_summaries LIMIT 100001")
        .map_err(invalid)?;
    let mut rows = query.query([]).map_err(invalid)?;
    let mut result = BTreeMap::new();
    while let Some(row) = rows.next().map_err(invalid)? {
        let (id, summary) = parse_summary_row(row)?;
        result.insert(id, summary);
        if result.len() > MAX_SESSIONS {
            return Err(Error::incompatible("agy", "session count"));
        }
    }
    Ok(result)
}

fn file_uri(uri: &str) -> Option<String> {
    let path = uri.strip_prefix("file://")?;
    let path = path.strip_prefix("localhost").unwrap_or(path);
    if !path.starts_with('/') {
        return None;
    }
    let mut decoded = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let a = (bytes.next()? as char).to_digit(16)?;
            let b = (bytes.next()? as char).to_digit(16)?;
            decoded.push((a * 16 + b) as u8);
        } else {
            decoded.push(byte);
        }
    }
    let decoded = String::from_utf8(decoded).ok()?;
    (!decoded.contains('\0')).then_some(decoded)
}

struct Presence {
    present: bool,
    pid: Option<u32>,
    known: bool,
}
/// The reader never takes even a temporary lock on a native presence file.
/// Such a lock could exclude a concurrently starting CLI instance.
fn presence(root: &Path, id: &str, locks: &Locks) -> Result<Presence> {
    let path = root.join("presence").join(format!("{id}.lock"));
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Presence {
                present: false,
                pid: None,
                known: true,
            });
        }
        Err(_) => return Err(Error::unavailable("agy")),
    };
    if !metadata.is_file() || metadata.uid() != rustix::process::geteuid().as_raw() {
        return Err(Error::incompatible("agy", "native file"));
    }
    Ok(lock_presence(&metadata, locks))
}

/// Who holds a write lock on which whole file, from one read of the kernel's
/// table. The CLI keeps the presence file of every session it ever had, so a
/// listing reads the table once and not for each file.
struct Locks {
    /// By device and inode; a file that several processes seem to lock has no
    /// owner. None where the table cannot be read.
    #[cfg(target_os = "linux")]
    owners: Option<std::collections::HashMap<(u32, u32, u64), Option<u32>>>,
}

#[cfg(target_os = "linux")]
impl Locks {
    fn read() -> Self {
        Self {
            owners: read_proc_locks().ok().map(|records| lock_owners(&records)),
        }
    }
    /// `None` when the table is unknown.
    fn owner(&self, file: &fs::Metadata) -> Option<Option<u32>> {
        let device = file.dev();
        let key = (
            rustix::fs::major(device),
            rustix::fs::minor(device),
            file.ino(),
        );
        let owners = self.owners.as_ref()?;
        Some(owners.get(&key).copied().flatten())
    }
}
#[cfg(not(target_os = "linux"))]
impl Locks {
    fn read() -> Self {
        Self {}
    }
}

#[cfg(target_os = "linux")]
fn read_proc_locks() -> std::io::Result<String> {
    // `/proc/locks` reports st_size == 0, so `fs::read_to_string` starts with a
    // tiny buffer and issues multiple `read` syscalls, across which concurrent
    // lock releases can shift seq_file indices and skip a live entry. A 64 KiB
    // initial buffer lets the kernel render typical lock tables in one syscall.
    let mut file = File::open("/proc/locks")?;
    let mut out = String::with_capacity(64 * 1024);
    file.read_to_string(&mut out)?;
    Ok(out)
}

#[cfg(target_os = "linux")]
fn lock_presence(metadata: &fs::Metadata, locks: &Locks) -> Presence {
    let unknown = || Presence {
        present: false,
        pid: None,
        known: false,
    };
    let Some(owner) = locks.owner(metadata) else {
        return unknown();
    };
    let Some(pid) = owner else {
        return Presence {
            present: false,
            pid: None,
            known: true,
        };
    };
    // Recheck the kernel record after checking the live owner's file descriptor;
    // never attach a PID guessed from its working directory or command line.
    let Ok(descriptors) = fs::read_dir(format!("/proc/{pid}/fd")) else {
        return unknown();
    };
    let owns = descriptors.flatten().any(|entry| {
        fs::metadata(entry.path())
            .is_ok_and(|meta| meta.dev() == metadata.dev() && meta.ino() == metadata.ino())
    });
    if !owns || Locks::read().owner(metadata) != Some(Some(pid)) {
        return unknown();
    }
    Presence {
        present: true,
        pid: Some(pid),
        known: true,
    }
}
#[cfg(not(target_os = "linux"))]
fn lock_presence(_metadata: &fs::Metadata, _locks: &Locks) -> Presence {
    Presence {
        present: false,
        pid: None,
        known: false,
    }
}

#[cfg(target_os = "linux")]
fn lock_owners(records: &str) -> std::collections::HashMap<(u32, u32, u64), Option<u32>> {
    let mut owners = std::collections::HashMap::new();
    for record in records.lines() {
        let fields: Vec<_> = record.split_whitespace().collect();
        if fields.len() != 8
            || fields[1..4] != ["FLOCK", "ADVISORY", "WRITE"]
            || fields[6..] != ["0", "EOF"]
        {
            continue;
        }
        let parsed = (|| {
            let mut identity = fields[5].split(':');
            let major = u32::from_str_radix(identity.next()?, 16).ok()?;
            let minor = u32::from_str_radix(identity.next()?, 16).ok()?;
            let inode: u64 = identity.next()?.parse().ok()?;
            if identity.next().is_some() {
                return None;
            }
            let pid = fields[4].parse::<u32>().ok().filter(|pid| *pid > 0)?;
            Some(((major, minor, inode), pid))
        })();
        let Some((file, pid)) = parsed else {
            continue;
        };
        owners
            .entry(file)
            .and_modify(|owner| {
                if *owner != Some(pid) {
                    *owner = None;
                }
            })
            .or_insert(Some(pid));
    }
    owners
}

fn transcript_path(root: &Path, id: &str) -> Result<PathBuf> {
    let relative = Path::new("brain")
        .join(id)
        .join(".system_generated/logs/transcript.jsonl");
    let path = root.join(&relative);
    // A link can lead nowhere.
    if matches!(path.try_exists(), Ok(false)) && !path.ancestors().any(Path::is_symlink) {
        return Err(Error::unrecorded("agy"));
    }
    native_path(root, &relative)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Position {
    v: u8,
    session: Address,
    root: String,
    device: u64,
    inode: u64,
    offset: usize,
    prefix_sha256: String,
}
struct Snapshot {
    bytes: Vec<u8>,
    device: u64,
    inode: u64,
}
impl Snapshot {
    fn open(root: &Path, id: &str) -> Result<Self> {
        let path = transcript_path(root, id)?;
        let mut file = open_native(&path)?;
        let metadata = file.metadata().map_err(|_| Error::unavailable("agy"))?;
        if metadata.len() > MAX_TRANSCRIPT {
            return Err(Error::incompatible("agy", "transcript size"));
        }
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        (&mut file)
            .take(metadata.len())
            .read_to_end(&mut bytes)
            .map_err(|_| Error::unavailable("agy"))?;
        if bytes.len() != metadata.len() as usize {
            return Err(Error::cursor());
        }
        let complete = bytes
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |index| index + 1);
        bytes.truncate(complete);
        // Verify inode stability and detect a concurrent compaction/rewrite racing
        // the read. When metadata is unchanged, avoid a redundant second read;
        // if a concurrent write raced the read, stream-verify the snapshot prefix
        // so harmless appends still succeed while rewrites fail.
        let current = open_native(&path)?;
        let now = current.metadata().map_err(|_| Error::unavailable("agy"))?;
        if now.dev() != metadata.dev() || now.ino() != metadata.ino() || now.len() < complete as u64
        {
            return Err(Error::cursor());
        }
        let unchanged = now.len() == metadata.len()
            && now.mtime() == metadata.mtime()
            && now.mtime_nsec() == metadata.mtime_nsec()
            && now.ctime() == metadata.ctime()
            && now.ctime_nsec() == metadata.ctime_nsec();
        if !unchanged {
            verify_prefix(current, &bytes)?;
        }
        Ok(Self {
            bytes,
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
    fn cursor(&self, root: &Path, session: &Address, offset: usize) -> Result<Cursor> {
        util::encode(&Position {
            v: 1,
            session: session.clone(),
            root: digest(root.as_os_str().as_bytes()),
            device: self.device,
            inode: self.inode,
            offset,
            prefix_sha256: digest(&self.bytes[..offset]),
        })
    }
    fn stable_end(&self) -> Result<usize> {
        let mut offset = 0;
        for line in self.bytes.split_inclusive(|byte| *byte == b'\n') {
            let value: Value = serde_json::from_slice(line)
                .map_err(|_| Error::incompatible("agy", "transcript JSONL"))?;
            // Native 1.5.1 exports only terminal rows in the observed busy run.
            // If another version persists an unfinished row, retain its start
            // until it becomes terminal; its final text must not be skipped.
            let status = value["status"]
                .as_str()
                .ok_or_else(|| Error::incompatible("agy", "step status"))?;
            if !matches!(status, "DONE" | "ERROR" | "CANCELLED") {
                break;
            }
            offset += line.len();
        }
        Ok(offset)
    }
    fn start(&self, root: &Path, session: &Address, cursor: &Cursor) -> Result<usize> {
        let position: Position = util::decode(cursor)?;
        if position.v != 1
            || &position.session != session
            || position.root != digest(root.as_os_str().as_bytes())
            || position.device != self.device
            || position.inode != self.inode
            || position.offset > self.bytes.len()
            || (position.offset > 0 && self.bytes[position.offset - 1] != b'\n')
            || position.prefix_sha256 != digest(&self.bytes[..position.offset])
        {
            return Err(Error::cursor());
        }
        Ok(position.offset)
    }
}
fn verify_prefix(mut file: File, expected: &[u8]) -> Result<()> {
    let mut buf = [0u8; 8192];
    let mut offset = 0;
    while offset < expected.len() {
        let want = (expected.len() - offset).min(buf.len());
        let n = file
            .read(&mut buf[..want])
            .map_err(|_| Error::unavailable("agy"))?;
        if n == 0 || buf[..n] != expected[offset..offset + n] {
            return Err(Error::cursor());
        }
        offset += n;
    }
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

struct MatchedRow {
    offset: usize,
    entry: Option<Entry>,
    activity: Vec<Activity>,
}

fn read_transcript(root: &Path, session: &Session, query: &ReadQuery) -> Result<ReadPage> {
    if query.limit == 0
        || query.limit > 1000
        || query.last == Some(0)
        || (query.since.is_some() && query.last.is_some())
    {
        return Err(Error::invalid(
            "read",
            "Invalid read limit or conflicting cursor/tail options",
        ));
    }
    let snapshot = Snapshot::open(root, &session.id)?;
    let since_start = query
        .since
        .as_ref()
        .map(|cursor| snapshot.start(root, &session.address, cursor))
        .transpose()?;

    let mut context = crate::NativeContext::default();
    let scan_start = since_start.unwrap_or(0);
    let mut previous = None;
    if scan_start > 0 {
        // Validate the single line immediately preceding the exclusive cursor so
        // monotonic step_index checks remain continuous without reparsing the
        // already-verified prefix.
        let prev_start = snapshot.bytes[..scan_start - 1]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |index| index + 1);
        let prev_value: Value = serde_json::from_slice(&snapshot.bytes[prev_start..scan_start])
            .map_err(|_| Error::cursor())?;
        let status = prev_value["status"].as_str().ok_or_else(Error::cursor)?;
        if !matches!(status, "DONE" | "ERROR" | "CANCELLED") {
            return Err(Error::cursor());
        }
        previous = Some(
            prev_value["step_index"]
                .as_u64()
                .ok_or_else(|| Error::incompatible("agy", "step index"))?,
        );
    }

    let mut entries = Vec::new();
    let mut activities = Vec::new();
    let mut tail: Option<VecDeque<MatchedRow>> =
        query.last.map(|n| VecDeque::with_capacity(n.min(1024)));
    let mut records = 0usize;
    let mut offset = scan_start;
    let mut stable_end = scan_start;
    let mut cursor_offset = None;
    let mut has_more = false;

    for line in snapshot.bytes[scan_start..].split_inclusive(|byte| *byte == b'\n') {
        let value: Value = serde_json::from_slice(line)
            .map_err(|_| Error::incompatible("agy", "transcript JSONL"))?;
        // Native 1.5.1 exports only terminal rows in the observed busy run.
        // If another version persists an unfinished row, retain its start
        // until it becomes terminal; its final text must not be skipped.
        let status = value["status"]
            .as_str()
            .ok_or_else(|| Error::incompatible("agy", "step status"))?;
        if !matches!(status, "DONE" | "ERROR" | "CANCELLED") {
            break;
        }
        let index = value["step_index"]
            .as_u64()
            .ok_or_else(|| Error::incompatible("agy", "step index"))?;
        if previous.is_some_and(|previous| previous >= index) {
            return Err(Error::incompatible("agy", "step order"));
        }
        previous = Some(index);
        let entry = parse_entry(&value, session)?.filter(|entry| query.matches_entry(entry));
        if query.include_context
            && value["type"] == "PLANNER_RESPONSE"
            && value["status"] == "DONE"
            && let Some(model) = crate::NativeContext::label(&value["model"])
        {
            context.model = Some(model);
            context.input_tokens = value["input_tokens"].as_u64();
        }
        let activity: Vec<_> = if query.include_activity {
            super::activity::agy(&value, session)
                .into_iter()
                .filter(|a| query.matches_activity(a))
                .collect()
        } else {
            vec![]
        };
        let matched = entry.is_some() || !activity.is_empty();
        if let Some(tail) = &mut tail {
            if matched {
                if tail.len() == query.last.expect("tail implies last") {
                    tail.pop_front();
                }
                tail.push_back(MatchedRow {
                    offset,
                    entry,
                    activity,
                });
            }
        } else if matched {
            if records == query.limit {
                cursor_offset = Some(offset);
                has_more = true;
                break;
            }
            records += 1;
            if let Some(entry) = entry {
                entries.push(entry);
            }
            activities.extend(activity);
        }
        offset += line.len();
        stable_end = offset;
    }

    let cursor = if let Some(tail) = tail {
        let mut cursor = stable_end;
        for row in tail {
            if records == query.limit {
                cursor = row.offset;
                has_more = true;
                break;
            }
            records += 1;
            if let Some(entry) = row.entry {
                entries.push(entry);
            }
            activities.extend(row.activity);
        }
        cursor
    } else {
        cursor_offset.unwrap_or(stable_end)
    };

    // DONE planner text does not prove a final turn; no phase or completion is
    // invented from prose or from the last row of the transcript.
    let mut page = ReadPage::new(
        entries,
        snapshot.cursor(root, &session.address, cursor)?,
        has_more,
    );
    page.activities = activities;
    page.context = context;
    Ok(page)
}

fn parse_entry(value: &Value, session: &Session) -> Result<Option<Entry>> {
    if value["status"] != "DONE" {
        return Ok(None);
    }
    let (author, role, text) = match (value["type"].as_str(), value["source"].as_str()) {
        (Some("USER_INPUT"), Some("USER_EXPLICIT")) => {
            let content = value["content"]
                .as_str()
                .ok_or_else(|| Error::incompatible("agy", "user text"))?;
            (
                Author::new(AuthorKind::Unknown, false),
                ConversationRole::User,
                unwrap_user(content)?,
            )
        }
        (Some("PLANNER_RESPONSE"), Some("MODEL")) => {
            // Native tool-only planner steps omit content. They are not text
            // entries; consuming their offset must not hide the later answer.
            if value.get("content").is_none_or(Value::is_null)
                && value["tool_calls"]
                    .as_array()
                    .is_some_and(|calls| !calls.is_empty())
            {
                return Ok(None);
            }
            let content = value["content"]
                .as_str()
                .ok_or_else(|| Error::incompatible("agy", "assistant text"))?;
            (
                Author::new(AuthorKind::Assistant, true),
                ConversationRole::Assistant,
                content,
            )
        }
        _ => return Ok(None),
    };
    if text.is_empty() {
        return Ok(None);
    }
    let (header, body) = envelope::parse(text);
    let index = value["step_index"]
        .as_u64()
        .ok_or_else(|| Error::incompatible("agy", "step index"))?;
    let mut entry = Entry::new(
        format!("step:{index}"),
        session.address.clone(),
        author,
        body,
    );
    entry.role = Some(role);
    entry.envelope = header;
    entry.at = util::timestamp(&value["created_at"]);
    Ok(Some(entry))
}
fn unwrap_user(content: &str) -> Result<&str> {
    let fail = || Error::incompatible("agy", "user wrapper");
    let content = content.strip_prefix("<USER_REQUEST>\n").ok_or_else(fail)?;
    let (body, metadata) = content
        .rsplit_once("\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: ")
        .ok_or_else(fail)?;
    let (timestamp, rest) = metadata.split_once('\n').ok_or_else(fail)?;
    if util::timestamp(&Value::String(timestamp.trim_end_matches('.').into())).is_none()
        || !rest.contains("</ADDITIONAL_METADATA>")
    {
        return Err(fail());
    }
    Ok(body)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_done_planner_step_does_not_establish_a_subagent_result() {
        let root = tempfile::tempdir().unwrap();
        let id = "44ccc99d-3001-4ad3-8800-000000000001";
        let dir = root
            .path()
            .join("brain")
            .join(id)
            .join(".system_generated/logs");
        fs::create_dir_all(&dir).unwrap();
        let entry = serde_json::json!({"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL",
            "status":"DONE","content":"Done","created_at":"2026-01-01T10:00:00Z"});
        fs::write(dir.join("transcript.jsonl"), format!("{entry}\n")).unwrap();
        let session = Session::new(
            Address::new("agy", id).unwrap(),
            SessionState::new(Status::Idle),
        );
        let mut query = ReadQuery::default();
        query.recent = true;
        query.include_activity = true;
        let page = read_transcript(root.path(), &session, &query).unwrap();
        assert_eq!(page.entries.len(), 1);
        assert!(page.subagent_results.is_empty());
    }

    #[test]
    fn lock_table_names_the_one_owner_of_a_whole_file_write_lock() {
        let owners = lock_owners(
            "1: FLOCK  ADVISORY  WRITE 100 08:20:7 0 EOF\n\
             1: -> FLOCK  ADVISORY  WRITE 101 08:20:7 0 EOF\n\
             2: FLOCK  ADVISORY  READ 102 08:20:8 0 EOF\n\
             3: POSIX  ADVISORY  WRITE 103 08:20:9 0 EOF\n\
             4: FLOCK  ADVISORY  WRITE 104 08:20:10 0 EOF\n\
             5: FLOCK  ADVISORY  WRITE 105 08:20:10 0 EOF\n\
             6: FLOCK  ADVISORY  WRITE -1 08:20:11 0 EOF\n\
             7: FLOCK  ADVISORY  WRITE 106 08:20:12 0 99\n\
             8: FLOCK  ADVISORY  WRITE 107 103:02:7 0 EOF\n\
             8: FLOCK  ADVISORY  WRITE 107 103:02:7 0 EOF\n",
        );
        let expected = [
            ((0x08, 0x20, 7), Some(100)),
            ((0x08, 0x20, 10), None),
            ((0x103, 0x02, 7), Some(107)),
        ];
        assert_eq!(owners, expected.into_iter().collect());
    }

    #[test]
    fn sessions_are_present_while_their_process_holds_the_lock() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        fs::create_dir(root.join("presence")).unwrap();
        let id = |n: u32| format!("44ccc99d-3001-4ad3-8800-{n:012}");
        let lock = |n: u32| File::create(root.join(format!("presence/{}.lock", id(n)))).unwrap();
        // Sessions that ended leave their files behind.
        for ended in 1..=50 {
            lock(ended);
        }
        let held = lock(51);
        held.lock().unwrap();
        let listed = |all: bool| {
            let mut input = SessionListInput::default();
            input.include_offline = Some(all);
            list_sessions(&root, &input).unwrap()
        };
        let present = listed(false);
        assert_eq!(present.len(), 1);
        assert_eq!(present[0].id, id(51));
        assert_eq!(present[0].pid, Some(std::process::id()));
        assert_eq!(listed(true).len(), 51);
        // A child without a lock of its own belongs to the session that runs.
        let summaries = rusqlite::Connection::open(root.join("conversation_summaries.db")).unwrap();
        summaries
            .execute_batch(&format!(
                "CREATE TABLE conversation_summaries (conversation_id TEXT, parent_conversation_id
                 TEXT, agent_name TEXT, title TEXT, workspace_uris TEXT);
                 INSERT INTO conversation_summaries VALUES ('{}', '{}', '', '', '[]');",
                id(60),
                id(51)
            ))
            .unwrap();
        drop(summaries);
        let ids: Vec<_> = listed(false).into_iter().map(|s| s.id).collect();
        assert_eq!(ids, [id(51), id(60)]);
        held.unlock().unwrap();
        assert!(listed(false).is_empty());
        // Not a file of the CLI.
        std::os::unix::fs::symlink("/dev/null", root.join(format!("presence/{}.lock", id(52))))
            .unwrap();
        assert!(list_sessions(&root, &SessionListInput::default()).is_err());
    }
}

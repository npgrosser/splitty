//! Claude's public session list, private inbox transport and observed transcript.
use super::{limits, util};
#[path = "claude_registry.rs"]
mod registry;
use crate::{
    Backend, DeliverOptions, Delivered, Error, ReadPage, ReadQuery, Result, TurnCompletion,
    WatchTrigger, envelope,
};
use agentctl_protocol::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom},
    os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::io::AsyncWriteExt;

const LIMIT: usize = 900_000;
const TRANSCRIPT_CACHE_CAPACITY: usize = 2048;
const ANCHOR_MAX_LEN: usize = 4096;
const CONTINUATION_TAIL_BYTES: u64 = 256 * 1024;
const DETAIL_MAX_BYTES: usize = 256;
const TURN_MAP_LIMIT: usize = 65_536;
/// Background moves followed to find a history.
const MOVES: usize = 8;
/// Settings in front of the first message take far less than this.
const SETTINGS_LIMIT: u64 = 4 * 1024 * 1024;
/// How long a listing waits for Claude to print a new name.
const NAME_WAIT: Duration = Duration::from_millis(400);
/// How long what the command listed is good for, as a multiple of the time it
/// took: it starts a whole Claude and runs for at most a tenth of the time.
const LISTED_REST: u32 = 9;
const LISTED_REST_LIMIT: Duration = Duration::from_secs(30);
/// Explicit Claude adapter configuration. Defaults respect native environment.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ClaudeOptions {
    /// Program name or executable path; default AGENTCTL_CLAUDE_BIN or claude.
    pub executable: PathBuf,
    /// CLAUDE_CONFIG_DIR or HOME/.claude; None makes the adapter unavailable.
    pub config_dir: Option<PathBuf>,
    /// Bounds each subprocess and transport operation; default 5 seconds.
    pub timeout: Duration,
    /// Bounds a query for the usage limits or the commands; default 15 seconds.
    pub limits_timeout: Duration,
}
impl Default for ClaudeOptions {
    fn default() -> Self {
        Self {
            executable: std::env::var_os("AGENTCTL_CLAUDE_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|| "claude".into()),
            config_dir: util::home("CLAUDE_CONFIG_DIR", ".claude"),
            timeout: Duration::from_secs(5),
            limits_timeout: limits::TIME,
        }
    }
}
/// Availability and the session registry are never cached. Kept state: what
/// Claude printed for session names already seen (ten minutes, keyed by a
/// hash, so names keep Claude's redaction), subagents whose files have not
/// changed, and the version check while the executable is unchanged (one
/// minute). Where only the command can list the sessions, its answer is
/// reused for a time that follows from how long it took.
#[derive(Debug, Clone)]
pub struct ClaudeBackend {
    options: ClaudeOptions,
    names: Arc<Mutex<registry::Names>>,
    children: Arc<Mutex<Children>>,
    transcripts: Arc<Mutex<HashMap<String, PathBuf>>>,
    version: Arc<util::VersionCache>,
    listed: Arc<Mutex<HashMap<Question, Arc<tokio::sync::Mutex<Option<Listed>>>>>>,
}
/// `--all` and `--cwd` of a listing.
type Question = (bool, Option<String>);
/// What the command printed, and until when it is not asked again.
#[derive(Debug)]
struct Listed {
    rows: Result<Vec<Value>>,
    until: std::time::Instant,
}
impl ClaudeBackend {
    /// Construct without I/O. Invalid or missing configuration is diagnosed by operations.
    pub fn new(options: ClaudeOptions) -> Self {
        Self {
            options,
            names: Default::default(),
            children: Default::default(),
            transcripts: Default::default(),
            version: Default::default(),
            listed: Default::default(),
        }
    }
    fn names(&self) -> std::sync::MutexGuard<'_, registry::Names> {
        self.names
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    fn children(&self) -> std::sync::MutexGuard<'_, Children> {
        self.children
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    /// For a process that answers one question.
    fn question_env(&self) -> Result<Vec<(&'static str, OsString)>> {
        let root = self.root()?;
        let mut env = vec![
            ("DISABLE_AUTOUPDATER", "1".into()),
            ("DISABLE_ERROR_REPORTING", "1".into()),
        ];
        // Set, even to the default directory, it selects another login.
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if home.is_none_or(|home| root != home.join(".claude")) {
            env.push(("CLAUDE_CONFIG_DIR", root.into()));
        }
        Ok(env)
    }
    fn root(&self) -> Result<&Path> {
        if self.options.timeout.is_zero() || self.options.executable.as_os_str().is_empty() {
            return Err(Error::invalid(
                "claude",
                "Executable and timeout must be nonempty",
            ));
        }
        self.options
            .config_dir
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| Error::unavailable("claude"))
    }
    async fn command(&self, args: Vec<OsString>) -> Result<std::process::Output> {
        util::command(
            &self.options.executable,
            &args,
            "CLAUDE_CONFIG_DIR",
            self.root()?,
            self.options.timeout,
            "claude",
            false,
        )
        .await
    }
    /// Rows from `claude agents --json`, for records the direct reader declines.
    async fn listed(&self, input: &SessionListInput) -> Result<Vec<Value>> {
        let mut args = vec!["agents".into(), "--json".into()];
        if input.include_offline.unwrap_or(false) {
            args.push("--all".into());
        }
        if let Some(cwd) = &input.cwd {
            args.extend(["--cwd".into(), cwd.into()]);
        }
        let output = self.command(args).await?;
        if !output.status.success() {
            return Err(Error::unavailable("claude"));
        }
        let mut rows: Vec<Value> = serde_json::from_slice(&output.stdout)
            .map_err(|_| Error::incompatible("claude", "session/list"))?;
        rows.retain(|row| !row["sessionId"].as_str().is_some_and(limits::is_query));
        Ok(rows)
    }
    /// The command's listing where Claude's records do not tell. Watches ask
    /// every few seconds, so an answer serves all who ask while it is good.
    async fn listed_sparingly(&self, input: &SessionListInput) -> Result<Vec<Value>> {
        let question = (input.include_offline.unwrap_or(false), input.cwd.clone());
        let answer = {
            let mut listed = self
                .listed
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let now = std::time::Instant::now();
            // One in use is being asked for.
            listed.retain(|_, answer| {
                let good = |a: &Option<Listed>| a.as_ref().is_some_and(|a| now < a.until);
                Arc::strong_count(answer) > 1 || answer.try_lock().is_ok_and(|a| good(&a))
            });
            listed.entry(question).or_default().clone()
        };
        let mut answer = answer.lock().await;
        let started = std::time::Instant::now();
        if let Some(listed) = answer.as_ref().filter(|listed| started < listed.until) {
            return listed.rows.clone();
        }
        let rows = self.listed(input).await;
        let now = std::time::Instant::now();
        let rest = (now - started) * LISTED_REST;
        *answer = Some(Listed {
            rows: rows.clone(),
            until: now + rest.min(LISTED_REST_LIMIT),
        });
        rows
    }
    /// Let Claude print names that have no redacted form yet. The records
    /// already tell which sessions exist, and the command can wait seconds for
    /// Claude's background service. It then teaches the names to a later
    /// listing, and no session is missing meanwhile.
    async fn printed_names(
        &self,
        input: &SessionListInput,
        rows: &[registry::Row],
    ) -> Option<Vec<Value>> {
        if !self.names().ask(std::time::Instant::now()) {
            return None;
        }
        let (this, input, rows) = (self.clone(), input.clone(), rows.to_vec());
        let run = tokio::spawn(async move {
            let printed = this.listed(&input).await.ok();
            let now = std::time::Instant::now();
            this.names().answer(&rows, printed.as_deref(), now);
            printed
        });
        tokio::time::timeout(NAME_WAIT, run).await.ok()?.ok()?
    }
    async fn registry(&self, session: &Session) -> Result<Value> {
        let pid = session.pid.ok_or_else(|| {
            Error::new(
                ErrorCode::SessionCannotReceive,
                "Claude session has no active process",
            )
        })?;
        let bytes = tokio::fs::read(self.root()?.join("sessions").join(format!("{pid}.json")))
            .await
            .map_err(|_| {
                Error::new(
                    ErrorCode::SessionCannotReceive,
                    "Claude session registry is not available",
                )
            })?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| Error::incompatible("claude", "registry"))?;
        if value["pid"].as_u64() != Some(u64::from(pid))
            || value["sessionId"].as_str() != Some(&session.id)
        {
            return Err(Error::incompatible("claude", "registry identity"));
        }
        Ok(value)
    }
    /// Find the session's transcript and use it, in one blocking task: a
    /// watch asks for every session's transcript on every poll.
    async fn find_and_use<T: Send + 'static>(
        &self,
        session: &Session,
        use_it: impl FnOnce(Found) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (root_id, child) = transcript_identity(session)?;
        let key = session.id.clone();
        let (root_id, child) = (root_id.to_owned(), child.map(str::to_owned));
        let root = self.root()?.to_owned();
        let cache = Arc::clone(&self.transcripts);
        tokio::task::spawn_blocking(move || {
            let projects = root.join("projects");
            let own = lookup_transcript_cached(&cache, &projects, &key, &root_id, child.as_deref());
            // The next prompt can bring the session's own history at any time.
            let known = own.as_ref().ok().map(PathBuf::as_path);
            if child.is_none()
                && !known.is_some_and(|path| head(path).messages)
                && let Some(found) = earlier_messages(&root, &root_id)?
            {
                return use_it(found);
            }
            use_it(Found {
                path: own?,
                own: true,
                until: None,
            })
        })
        .await
        .map_err(|_| Error::new(ErrorCode::Internal, "Claude transcript task failed"))?
    }

    async fn with_transcript<T: Send + 'static>(
        &self,
        session: &Session,
        use_it: impl FnOnce(PathBuf) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.find_and_use(session, |found| use_it(found.path)).await
    }
}

/// What Claude's supervisor keeps about a background session. None where it
/// surely keeps nothing: what cannot be read could tell of a past.
fn job(root: &Path, id: &str) -> Result<Option<Value>> {
    let unreadable = || Error::unavailable("claude");
    let Some(name) = id.get(..8).filter(|_| uuid::Uuid::parse_str(id).is_ok()) else {
        return Ok(None);
    };
    let path = root.join("jobs").join(name).join("state.json");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        // A link can lead nowhere.
        Err(e)
            if e.kind() == ErrorKind::NotFound
                && !path.ancestors().take(3).any(Path::is_symlink) =>
        {
            return Ok(None);
        }
        Err(_) => return Err(unreadable()),
    };
    let state: Value = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
    // Another session can begin with the same characters.
    let own = state["sessionId"].as_str().ok_or_else(unreadable)? == id;
    Ok(own.then_some(state))
}

/// The task of a background session. Claude's own list shows it until the
/// session has a name.
fn intent(root: &Path, id: &str) -> Option<String> {
    let state = job(root, id).ok()??;
    let text = state["displayIntent"]
        .as_str()
        .or(state["intent"].as_str())?;
    let line = text.lines().find(|l| !l.trim().is_empty())?;
    Some(truncate_utf8(line.trim(), 160))
}

/// A transcript with the messages of a session.
struct Found {
    path: PathBuf,
    own: bool,
    /// The session left this transcript then. What follows belongs to others.
    until: Option<OffsetDateTime>,
}

/// The words between two steps that Claude Code shows as "summary". It keeps
/// them in a thinking block and says that they are for display. Thinking of
/// any other kind stays private.
fn summary(value: &Value) -> Option<&str> {
    if value["thinkingDisplay"] != "updates" {
        return None;
    }
    let blocks = value["message"]["content"].as_array()?;
    let mut texts = blocks.iter().filter(|b| b["type"] == "thinking");
    let text = texts.find_map(|b| b["thinking"].as_str().filter(|t| !t.trim().is_empty()));
    text.filter(|_| !blocks.iter().any(|b| b["type"] == "text"))
}

fn time_of(value: &Value) -> Option<OffsetDateTime> {
    parse_time(&util::timestamp(value)?)
}

fn parse_time(text: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(text, &Rfc3339).ok()
}

/// What stands in front of the first message of a transcript.
#[derive(Default)]
struct Head {
    messages: bool,
    first: Option<OffsetDateTime>,
    /// The transcript goes on after a compaction at this time. What was said
    /// before is only in the one it comes from.
    compacted: Option<OffsetDateTime>,
    /// The session whose compaction this is, unless it is its own.
    from: Option<String>,
}

impl Head {
    /// Whether the transcript has messages from before `until`.
    fn reaches(&self, until: OffsetDateTime) -> bool {
        self.messages && self.first.is_none_or(|first| first <= until)
    }
}

/// Claude starts the transcript of a moved or reopened session with its title,
/// mode and other settings. The messages follow with the next prompt.
fn head(path: &Path) -> Head {
    let mut head = Head::default();
    let Ok(file) = File::open(path) else {
        // For the reader to judge.
        head.messages = true;
        return head;
    };
    let mut reader = BufReader::new(file.take(SETTINGS_LIMIT));
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line);
        if !matches!(read, Ok(1..)) {
            head.messages = read.is_err() || reader.get_ref().limit() == 0;
            return head;
        }
        let Some(row) = parse_row(&line) else {
            continue;
        };
        match row["type"].as_str().unwrap_or_default() {
            "user" | "assistant" => {
                head.messages = true;
                head.first = time_of(&row["timestamp"]);
                return head;
            }
            "attachment" if row["attachment"]["type"] == "queued_command" => {
                head.messages = true;
                head.first = time_of(&row["timestamp"]);
                return head;
            }
            "system" if row["subtype"] == "compact_boundary" => {
                head.compacted = time_of(&row["timestamp"]);
            }
            "derived-from" => {
                let own = path.file_stem().and_then(|id| id.to_str());
                let ids = row["sessions"].as_array().into_iter().flatten();
                let ids = ids.filter(|s| s["via"] == "compact");
                let last = ids.filter_map(|s| s["id"].as_str()).last();
                // A session that compacted itself says so. Its origin may have
                // gone on since they parted, and nothing tells when that was.
                head.from = last.filter(|id| Some(*id) != own).map(str::to_owned);
            }
            _ => {}
        }
    }
}

/// The way back through the sessions that a session was before.
struct Origins<'a> {
    root: &'a Path,
    id: String,
    head: Head,
    /// Nothing later belongs to the session.
    until: Option<OffsetDateTime>,
    left: usize,
}

impl<'a> Origins<'a> {
    fn new(root: &'a Path, id: &str, head: Head, until: Option<OffsetDateTime>) -> Self {
        Self {
            root,
            id: id.to_owned(),
            head,
            until,
            left: MOVES,
        }
    }

    /// The session before this one and when they parted. A move is in the job
    /// of a background session. Claude drops it when that restarts, but a
    /// compaction that came along stays in the transcript. Without a time, a
    /// copy cannot be told from what its origin did next.
    fn origin(&self) -> Option<(String, OffsetDateTime)> {
        let moved = job(self.root, &self.id).ok().flatten().and_then(|state| {
            let from = state["movedFromSessionId"].as_str()?.to_owned();
            Some((from, time_of(&state["createdAt"])?))
        });
        let (from, at) = moved.or_else(|| self.head.from.clone().zip(self.head.compacted))?;
        // Its ID names files.
        uuid::Uuid::parse_str(&from).ok()?;
        let known = [self.head.compacted, self.until];
        Some((from, known.into_iter().flatten().fold(at, Ord::min)))
    }
}

impl Iterator for Origins<'_> {
    type Item = (PathBuf, OffsetDateTime);

    /// The next transcript with messages that belong to the session.
    fn next(&mut self) -> Option<Self::Item> {
        while self.left > 0 {
            self.left -= 1;
            let (id, until) = self.origin()?;
            self.until = Some(until);
            let path = match find_transcript(&self.root.join("projects"), &id, None) {
                // What was before cannot stand for what nobody can reach.
                Err(e) if !e.is_unrecorded() => return None,
                found => found.ok(),
            };
            self.head = path.as_deref().map(head).unwrap_or_default();
            self.id = id;
            if let Some(path) = path.filter(|_| self.head.reaches(until)) {
                if self.head.compacted.is_none() {
                    // It has everything from the start.
                    self.left = 0;
                }
                return Some((path, until));
            }
        }
        None
    }
}

/// Moving a session to the background gives it a new ID, but no messages
/// until its next prompt. Until then it shows the history it came from. None
/// where there surely is none, and an error where nobody can tell or find it.
fn earlier_messages(root: &Path, id: &str) -> Result<Option<Found>> {
    let own = find_transcript(&root.join("projects"), id, None);
    let head = own.map(|path| head(&path)).unwrap_or_default();
    if let Some((path, until)) = Origins::new(root, id, head, None).next() {
        return Ok(Some(Found {
            path,
            own: false,
            until: Some(until),
        }));
    }
    match job(root, id)? {
        Some(state) if !state["movedFromSessionId"].is_null() => Err(Error::unavailable("claude")),
        _ => Ok(None),
    }
}

/// Complete a page with the messages before a compaction, as long as the
/// session has them in transcripts it moved away from.
fn read_compacted(
    page: &mut ReadPage,
    root: &Path,
    found: &Found,
    session: &Session,
    query: &ReadQuery,
    last: usize,
) {
    let head = head(&found.path);
    let id = found.path.file_stem().and_then(|id| id.to_str());
    let Some(id) = id.filter(|_| head.compacted.is_some()) else {
        return;
    };
    let mut origins = Origins::new(root, id, head, found.until);
    while !page.has_more && page.entries.len() + page.activities.len() < last {
        // The newer part is good without the older one.
        let Some(Ok(older)) = origins
            .next()
            .map(|(path, until)| read_file(&path, session, query, Some(until)))
        else {
            return;
        };
        prepend(page, older, last);
    }
}

/// Both pages hold the messages that the compaction kept, so the clock decides
/// about the order.
fn prepend(page: &mut ReadPage, older: ReadPage, last: usize) {
    let time = |at: &Option<String>| at.as_deref().and_then(parse_time);
    let mut entries = older.entries;
    entries.retain(|e| !page.entries.iter().any(|own| own.id == e.id));
    entries.append(&mut page.entries);
    entries.sort_by_cached_key(|e| time(&e.at));
    let mut activities = older.activities;
    activities.retain(|a| {
        let own = &mut page.activities.iter();
        !own.any(|own| own.id == a.id && own.kind == a.kind)
    });
    activities.append(&mut page.activities);
    activities.sort_by_cached_key(|a| time(&a.at));
    let mut times = entries.iter().map(|e| time(&e.at)).collect::<Vec<_>>();
    times.extend(activities.iter().map(|a| time(&a.at)));
    if times.len() > last {
        times.sort();
        let first = times[times.len() - last];
        entries.retain(|e| time(&e.at) >= first);
        activities.retain(|a| time(&a.at) >= first);
    }
    (page.entries, page.activities) = (entries, activities);
    page.images.prepend(older.images);
    let entries = &page.entries;
    page.images.retain(|id| entries.iter().any(|e| e.id == id));
}

fn lookup_transcript_cached(
    cache: &Mutex<HashMap<String, PathBuf>>,
    projects: &Path,
    key: &str,
    root_id: &str,
    child: Option<&str>,
) -> Result<PathBuf> {
    let cached = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(key)
        .cloned();
    if let Some(path) = cached {
        if fs::metadata(&path).is_ok_and(|m| m.is_file()) {
            return Ok(path);
        }
        cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }
    let path = find_transcript(projects, root_id, child)?;
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.len() >= TRANSCRIPT_CACHE_CAPACITY {
        guard.clear();
    }
    guard.insert(key.to_owned(), path.clone());
    Ok(path)
}

/// The one project directory's transcript of a session or subagent; a
/// transcript in two projects is ambiguous. One in a directory that cannot be
/// searched, or behind a link that leads nowhere, is not known to be missing.
fn find_transcript(projects: &Path, root_id: &str, child: Option<&str>) -> Result<PathBuf> {
    let entries = std::fs::read_dir(projects).map_err(|e| {
        // The first transcript creates it.
        let home = projects.parent().is_some_and(Path::is_dir);
        match e.kind() {
            ErrorKind::NotFound if home && !projects.is_symlink() => Error::unrecorded("claude"),
            _ => Error::unavailable("claude"),
        }
    })?;
    let mut missing = Error::unrecorded("claude");
    let mut found = None;
    for project in entries {
        let project = project.map_err(|_| Error::unavailable("claude"))?.path();
        let candidate = match child {
            Some(child) => project
                .join(root_id)
                .join("subagents")
                .join(format!("agent-{child}.jsonl")),
            None => project.join(format!("{root_id}.jsonl")),
        };
        match candidate.symlink_metadata() {
            Ok(_) if found.is_some() => {
                return Err(Error::incompatible("claude", "transcript location"));
            }
            Ok(_) => found = Some(candidate),
            Err(e) if e.kind() == ErrorKind::NotFound && project.is_dir() => {}
            // Not a project.
            Err(e) if e.kind() == ErrorKind::NotADirectory => {}
            Err(_) => missing = Error::unavailable("claude"),
        }
    }
    found.ok_or(missing)
}
/// The question that [`commands`] reads the answer to. It starts no turn.
const COMMANDS: &str = concat!(
    r#"{"type":"control_request","request_id":"commands","#,
    r#""request":{"subtype":"initialize"}}"#,
    "\n"
);

/// What Claude would offer itself: its own commands, and those of the user, the
/// project and plugins. Those that exist only in its terminal are missing.
fn commands(line: &[u8]) -> Option<Result<Vec<crate::NativeSkill>>> {
    let answer: Value = serde_json::from_slice(line).ok()?;
    let response = &answer["response"];
    if answer["type"] != "control_response" || response["request_id"] != "commands" {
        return None;
    }
    let Some(list) = response["response"]["commands"].as_array() else {
        return Some(Err(Error::incompatible("claude", "commands")));
    };
    let list = list.iter().filter_map(|command| {
        let description = [&command["menuDescription"], &command["description"]];
        let description = description.into_iter().find_map(Value::as_str);
        util::native_skill(
            command["name"].as_str()?,
            description.unwrap_or_default(),
            command["source"] == "project",
        )
    });
    Some(Ok(list.take(512).collect()))
}

#[async_trait::async_trait]
impl Backend for ClaudeBackend {
    fn kind(&self) -> &str {
        "claude"
    }
    fn reports_limits(&self) -> bool {
        true
    }
    async fn limits(&self) -> Result<crate::NativeLimits> {
        let mut env = self.question_env()?;
        env.push(("DISABLE_TELEMETRY", "1".into()));
        let question = limits::Question {
            directory: Path::new("/"),
            backend: "claude",
            program: &self.options.executable,
            args: &[
                "--safe-mode",
                "--print",
                "--no-session-persistence",
                "--session-id",
                &limits::query_id(),
                "--verbose",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--strict-mcp-config",
                "--tools",
                "",
            ],
            env,
            input: Some(limits::CLAUDE),
            limit: self.options.limits_timeout,
        };
        question.ask(limits::claude).await
    }
    async fn skills(&self, session: &Session) -> Result<Vec<crate::NativeSkill>> {
        let directory = session.cwd.as_deref().map(Path::new);
        let directory = directory
            .filter(|cwd| session.backend == "claude" && cwd.is_absolute())
            .ok_or_else(|| Error::invalid("cwd", "Claude commands require a session directory"))?;
        // Without telemetry Claude leaves out some of its commands, so that is
        // up to the settings of the user.
        let question = limits::Question {
            backend: "claude",
            program: &self.options.executable,
            // Plugins count, but no MCP server starts and no hook runs, except
            // one that an administrator has put into every start of Claude.
            args: &[
                "--print",
                "--no-session-persistence",
                "--session-id",
                &limits::query_id(),
                "--verbose",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--strict-mcp-config",
                "--settings",
                r#"{"disableAllHooks":true}"#,
                "--tools",
                "",
            ],
            env: self.question_env()?,
            directory,
            input: Some(COMMANDS),
            limit: self.options.limits_timeout,
        };
        question.ask(commands).await
    }
    fn supports_direct_lookup(&self, id: &str) -> bool {
        if let Some((root, child)) = id.split_once("/subagent/") {
            uuid::Uuid::parse_str(root).is_ok() && valid_agent_id(child)
        } else {
            uuid::Uuid::parse_str(id).is_ok()
        }
    }
    async fn info(&self) -> BackendInfo {
        let result = self
            .version
            .output(
                &self.options.executable,
                self.command(vec!["--version".into()]),
            )
            .await;
        let status = match result {
            Ok(output) if output.status.success() => {
                let version = String::from_utf8_lossy(&output.stdout)
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_string();
                let mut status = BackendStatus::available("claude");
                status.compat = Some(if version == "2.1.318" {
                    Compat::Tested
                } else {
                    Compat::Untested
                });
                status.version = Some(version);
                status
            }
            Err(e) => BackendStatus::unavailable("claude", e.code(), e.to_string()),
            _ => BackendStatus::unavailable(
                "claude",
                ErrorCode::BackendUnavailable,
                "Claude version command failed",
            ),
        };
        let mut info = BackendInfo::new(status);
        info.executable = Some(self.options.executable.to_string_lossy().into());
        info.tested_versions = vec!["2.1.318".into()];
        for (op, level) in [
            ("session/list", Stability::Public),
            ("session/get", Stability::Public),
            ("session/read", Stability::Observed),
            ("message/send", Stability::Observed),
            ("self/get", Stability::Observed),
        ] {
            info.operations
                .insert(op.into(), OperationInfo::supported(level));
        }
        info
    }
    async fn list(&self, input: &SessionListInput) -> Result<Vec<Session>> {
        let all = input.include_offline.unwrap_or(false);
        let root = self.root()?.to_owned();
        let filter = input.cwd.clone().map(PathBuf::from);
        let native = tokio::task::spawn_blocking(move || {
            registry::agents(&root, all, filter.as_deref(), registry::now_ms())
        })
        .await
        .ok()
        .flatten();
        // Names appear only as the command printed them; a new name costs one run.
        let shown = native
            .as_ref()
            .and_then(|rows| self.names().show(rows, std::time::Instant::now()));
        let rows = match shown {
            Some(rows) => rows,
            None => match &native {
                None => self.listed_sparingly(input).await?,
                Some(rows) => match self.printed_names(input, rows).await {
                    Some(printed) => printed,
                    None => self.names().show_known(rows),
                },
            },
        };
        let mut sessions = vec![];
        for row in rows {
            let native_row = native.as_ref().and_then(|list| {
                let id = registry::identity(&row);
                list.iter().find(|r| registry::identity(&r.value) == id)
            });
            let id = row["sessionId"]
                .as_str()
                .ok_or_else(|| Error::incompatible("claude", "session/list"))?;
            let address = Address::new("claude", id)?;
            util::native_id(&address, "claude")?;
            let native_status = row["status"]
                .as_str()
                .or_else(|| row["state"].as_str())
                .unwrap_or("unknown");
            let waiting = row["waitingFor"].as_str().filter(|w| !w.is_empty());
            let status = if waiting.is_some() {
                Status::Waiting
            } else {
                match native_status {
                    "idle" => Status::Idle,
                    "busy" | "working" => Status::Busy,
                    "waiting" | "blocked" => Status::Waiting,
                    "done" | "stopped" | "offline" => Status::Offline,
                    "failed" => Status::Failed,
                    _ => Status::Unknown,
                }
            };
            let mut state = SessionState::new(status);
            state.source = Some(StateSource::Direct);
            state.raw = Some(
                waiting
                    .map(|w| format!("{native_status}: {w}"))
                    .unwrap_or_else(|| native_status.into()),
            );
            state.detail = waiting.map(|w| truncate_utf8(w, DETAIL_MAX_BYTES));
            if status == Status::Waiting {
                state.waiting_for = Some(match waiting {
                    Some("permission prompt" | "sandbox request") => WaitingFor::Permission,
                    Some("input needed") => WaitingFor::UserInput,
                    _ => WaitingFor::Other,
                });
            }
            let mut session = Session::new(address, state);
            session.name = row["name"].as_str().map(str::to_owned);
            session.cwd = row["cwd"].as_str().map(str::to_owned);
            session.pid = if status == Status::Offline {
                None
            } else {
                row["pid"].as_u64().and_then(|n| n.try_into().ok())
            };
            session.started_at = parse_timestamp(&row["startedAt"]);
            if let Some(kind) = row["kind"].as_str() {
                session.ext.insert("kind".into(), kind.into());
            }
            if let Some(id) = row["id"].as_str() {
                session.ext.insert("background_id".into(), id.into());
                if session.name.as_deref().is_none_or(|name| name == id) {
                    // Native text without Claude's redaction, so not a name.
                    if let Some(text) = intent(self.root()?, &session.id) {
                        session.ext.insert("intent".into(), text.into());
                    }
                }
            }
            let reg = self.registry(&session).await.ok();
            let status_updated_at = native_row
                .and_then(|r| r.status_updated_at.as_ref())
                .and_then(parse_timestamp)
                .or_else(|| parse_timestamp(&row["statusUpdatedAt"]))
                .or_else(|| {
                    reg.as_ref()
                        .and_then(|r| parse_timestamp(&r["statusUpdatedAt"]))
                });
            let updated_at = native_row
                .and_then(|r| r.updated_at.as_ref())
                .and_then(parse_timestamp)
                .or_else(|| parse_timestamp(&row["updatedAt"]))
                .or_else(|| reg.as_ref().and_then(|r| parse_timestamp(&r["updatedAt"])));
            session.updated_at = updated_at.clone().or_else(|| status_updated_at.clone());
            session.state.updated_at = status_updated_at.or(updated_at);
            session.can_receive = reg
                .and_then(|r| r["messagingSocketPath"].as_str().map(str::to_owned))
                .is_some_and(|p| {
                    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_socket())
                });
            session.receive_mode = Some(if session.can_receive {
                ReceiveMode::Inbox
            } else {
                ReceiveMode::None
            });
            let transcript = self.find_and_use(&session, |f| Ok((f.path, f.own)));
            let transcript = transcript.await.ok();
            session.can_read = transcript.is_some();
            // Subagents belong to the session that started them.
            if let Some((path, true)) = transcript {
                let parent = session.clone();
                let check_continuation = session.state.status == Status::Offline;
                let directory = path.with_extension("").join("subagents");
                let mut known = self.children().take(&directory);
                let (children, known, continued_in) = tokio::task::spawn_blocking(move || {
                    let children = child_sessions(&parent, &path, &mut known);
                    let continued_in = if check_continuation {
                        find_continuation(&path, &parent.id).ok().flatten()
                    } else {
                        None
                    };
                    (children, known, continued_in)
                })
                .await
                .map_err(|_| {
                    Error::new(ErrorCode::Internal, "Claude subagent discovery task failed")
                })?;
                self.children().put(directory, known);
                if continued_in.is_some() {
                    session.continued_in = continued_in;
                }
                match children {
                    Ok(children) => sessions.extend(children),
                    Err(error) => {
                        session
                            .ext
                            .insert("hierarchy_problem".into(), error.to_string().into());
                    }
                }
            }
            sessions.push(session);
        }
        Ok(sessions)
    }
    async fn session(&self, id: &str) -> Result<Session> {
        let mut input = SessionListInput::default();
        input.include_offline = Some(true);
        let mut session = self
            .list(&input)
            .await?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| Error::new(ErrorCode::TargetNotFound, "Claude session not found"))?;
        if session.continued_in.is_none()
            && session.can_read
            && !session.id.contains("/subagent/")
            && let Ok(Some(next)) = self.continuation(&session.id).await
        {
            session.continued_in = Some(next);
        }
        Ok(session)
    }
    async fn identity(&self) -> Result<Option<Session>> {
        let Some(own) = std::env::var_os("CLAUDE_CODE_MESSAGING_SOCKET") else {
            return Ok(None);
        };
        let mut registries = tokio::fs::read_dir(self.root()?.join("sessions"))
            .await
            .map_err(|_| Error::unavailable("claude"))?;
        while let Some(entry) = registries
            .next_entry()
            .await
            .map_err(|_| Error::unavailable("claude"))?
        {
            if entry.path().extension().is_none_or(|s| s != "json") {
                continue;
            }
            let bytes = tokio::fs::read(entry.path())
                .await
                .map_err(|_| Error::unavailable("claude"))?;
            let registry: Value = serde_json::from_slice(&bytes)
                .map_err(|_| Error::incompatible("claude", "self/get"))?;
            if registry["messagingSocketPath"]
                .as_str()
                .is_some_and(|p| Path::new(p) == Path::new(&own))
            {
                let id = registry["sessionId"]
                    .as_str()
                    .ok_or_else(|| Error::incompatible("claude", "self/get"))?;
                return self.session(id).await.map(Some);
            }
        }
        Ok(None)
    }
    async fn deliver(
        &self,
        session: &Session,
        rendered: &str,
        options: &DeliverOptions,
    ) -> Result<Delivered> {
        let actual = rendered.chars().count();
        if actual > LIMIT {
            return Err(Error::new(
                ErrorCode::MessageTooLarge,
                "Claude message exceeds the character limit",
            )
            .detail("limit_chars", LIMIT)
            .detail("actual_chars", actual));
        }
        if options.resume {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "Claude does not support explicit session resume through agentctl",
            )
            .detail("backend", "claude")
            .detail("operation", "message/send"));
        }
        let registry = self.registry(session).await?;
        if registry["peerProtocol"].as_u64() != Some(1) {
            return Err(Error::incompatible("claude", "message/send peerProtocol"));
        }
        let path = registry["messagingSocketPath"].as_str().ok_or_else(|| {
            Error::new(
                ErrorCode::SessionCannotReceive,
                "Claude has no messaging socket",
            )
        })?;
        let metadata = tokio::fs::symlink_metadata(path).await.map_err(|_| {
            Error::new(
                ErrorCode::SessionCannotReceive,
                "Claude messaging socket is unavailable",
            )
        })?;
        if !metadata.file_type().is_socket()
            || metadata.uid() != rustix::process::geteuid().as_raw()
        {
            return Err(Error::new(
                ErrorCode::SessionCannotReceive,
                "Claude socket must be a real socket owned by the current user",
            ));
        }
        let mut payload = Vec::new();
        if !options.external_sender
            && std::env::var_os("CLAUDE_CODE_MESSAGING_SOCKET")
                .is_some_and(|p| Path::new(&p) == Path::new(path))
            && let Ok(token) = std::env::var("CLAUDE_CODE_MESSAGING_TOKEN")
        {
            serde_json::to_writer(
                &mut payload,
                &serde_json::json!({"type":"auth","token":token}),
            )
            .map_err(|_| Error::new(ErrorCode::Internal, "Cannot encode socket auth"))?;
            payload.push(b'\n');
        }
        serde_json::to_writer(
            &mut payload,
            &serde_json::json!({"type":"user","message":{"role":"user","content":rendered}}),
        )
        .map_err(|_| Error::new(ErrorCode::Internal, "Cannot encode Claude message"))?;
        payload.push(b'\n');
        let mut socket =
            tokio::time::timeout(self.options.timeout, tokio::net::UnixStream::connect(path))
                .await
                .map_err(|_| Error::unavailable("claude"))?
                .map_err(|_| Error::unavailable("claude"))?;
        tokio::time::timeout(self.options.timeout, async {
            socket.write_all(&payload).await?;
            socket.shutdown().await
        })
        .await
        .map_err(|_| {
            Error::new(
                ErrorCode::BackendUnavailable,
                "Claude socket write timed out",
            )
            .possibly_sent()
        })?
        .map_err(|_| {
            Error::new(ErrorCode::BackendUnavailable, "Claude socket write failed").possibly_sent()
        })?;
        Ok(Delivered::new(Delivery::Accepted))
    }
    async fn position(&self, session: &Session) -> Result<Cursor> {
        let address = session.address.clone();
        self.with_transcript(session, move |path| {
            let mut file = File::open(path).map_err(|_| Error::unavailable("claude"))?;
            let metadata = file.metadata().map_err(|_| Error::unavailable("claude"))?;
            let end = complete_end(&mut file, metadata.len())?;
            make_position(&mut file, &metadata, address, end)
        })
        .await
    }
    async fn read(&self, session: &Session, query: &ReadQuery) -> Result<ReadPage> {
        let owned = session.clone();
        let query = query.clone();
        let root = self.root()?.to_owned();
        self.find_and_use(session, move |found| {
            let mut page = read_file(&found.path, &owned, &query, found.until)?;
            let child = transcript_identity(&owned)?.1;
            if let (Some(last), None, None) = (query.last, &query.since, child) {
                read_compacted(&mut page, &root, &found, &owned, &query, last);
            }
            Ok(page)
        })
        .await
    }
    async fn earlier(&self, session: &Session, before: &str, limit: usize) -> Result<Vec<Entry>> {
        let owned = session.clone();
        let root = self.root()?.to_owned();
        let before = before.to_string();
        // Dropping the future on timeout cannot abort a blocking task.
        // Stop the backwards scan at the next record in that case.
        let (reader, _waiting) = tokio::sync::oneshot::channel::<()>();
        self.find_and_use(session, move |found| {
            let child = transcript_identity(&owned)?.1;
            let id = found.path.file_stem().and_then(|id| id.to_str());
            let origins = id.filter(|_| child.is_none()).and_then(|id| {
                let head = head(&found.path);
                head.compacted?;
                Some(Origins::new(&root, id, head, found.until))
            });
            let own = std::iter::once((found.path.clone(), found.until));
            let mut entries = Vec::new();
            let mut anchor = false;
            let mut cutoff = None;
            let origins = origins.into_iter().flatten().map(|(p, t)| (p, Some(t)));
            let time = |e: &Entry| e.at.as_deref().and_then(parse_time);
            for (path, until) in own.chain(origins) {
                if entries.len() >= limit && entries.last().and_then(time) > until {
                    break;
                }
                let mut file = File::open(path).map_err(|_| Error::unavailable("claude"))?;
                let size = file
                    .metadata()
                    .map_err(|_| Error::unavailable("claude"))?
                    .len();
                let end = complete_end(&mut file, size)?;
                let until = until.into_iter().chain(cutoff).min();
                let start = entries.len();
                backwards(&mut file, end, |line| {
                    if reader.is_closed() {
                        return Err(Error::unavailable("claude"));
                    }
                    let Some(row) = parse_row(line) else {
                        return Ok(false);
                    };
                    let at = time_of(&row["timestamp"]);
                    if until.is_some_and(|t| at.is_none_or(|at| at > t)) {
                        return Ok(false);
                    }
                    let Some(entry) = parse_value(&row, &owned, true)? else {
                        return Ok(false);
                    };
                    // Compaction can retain records, including the anchor.
                    if entry.id == before {
                        // The file order resolves ties with the anchor.
                        // Drop same-time rows that came after it here.
                        entries.truncate(start);
                        anchor = true;
                        cutoff = at;
                    } else if anchor
                        && entries.len() - start < limit
                        && !entries.iter().any(|e| e.id == entry.id)
                    {
                        entries.push(entry);
                    }
                    Ok(anchor
                        && entries.len() - start >= limit
                        && (cutoff.is_none() || at != cutoff))
                })?;
                // Retained messages can have gaps. Merge only the nearest
                // page from each origin, just like the normal history read.
                if until.is_some() {
                    entries.sort_by_cached_key(|e| std::cmp::Reverse(time(e)));
                    entries.truncate(limit);
                }
            }
            if !anchor {
                return Err(Error::cursor());
            }
            entries.reverse();
            Ok(entries)
        })
        .await
    }
    async fn goal(&self, session: &Session) -> Result<Option<crate::Goal>> {
        let (root, child) = transcript_identity(session)?;
        if child.is_some() || session.continued_in.is_some() {
            return Ok(None);
        }
        let id = root.to_owned();
        self.with_transcript(session, move |path| read_goal(&path, &id))
            .await
    }
    async fn usage(
        &self,
        session: &Session,
        since: Option<&Cursor>,
    ) -> Result<crate::usage::UsagePage> {
        let child = transcript_identity(session)?.1.is_some();
        let address = session.address.clone();
        let since = since.cloned();
        self.with_transcript(session, move |path| {
            crate::usage::scan(
                &path,
                &address,
                since.as_ref(),
                "claude",
                &[b"\"usage\""],
                |value, _| usage_record(value, child),
            )
        })
        .await
    }
    async fn history_revision(&self, session: &Session) -> Result<Option<String>> {
        self.with_transcript(session, |path| {
            let metadata = std::fs::metadata(path).map_err(|_| Error::unavailable("claude"))?;
            Ok(Some(util::file_revision(&metadata)))
        })
        .await
    }
    async fn continuation(&self, session_id: &str) -> Result<Option<Address>> {
        if session_id.contains("/subagent/") || uuid::Uuid::parse_str(session_id).is_err() {
            return Ok(None);
        }
        let projects = self.root()?.join("projects");
        let cache = Arc::clone(&self.transcripts);
        let id = session_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let path = match lookup_transcript_cached(&cache, &projects, &id, &id, None) {
                Ok(path) => path,
                Err(err) if err.code() == ErrorCode::Unsupported => return Ok(None),
                Err(err) => return Err(err),
            };
            find_continuation(&path, &id)
        })
        .await
        .map_err(|_| Error::new(ErrorCode::Internal, "Claude continuation task failed"))?
    }
    fn watch_triggers(&self) -> Option<tokio::sync::mpsc::Receiver<WatchTrigger>> {
        #[cfg(target_os = "linux")]
        {
            let root = self.root().ok()?.to_owned();
            spawn_inotify_triggers(root, Arc::clone(&self.transcripts))
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }
}

/// One API response is written as several rows (one per content block) that
/// repeat its usage; the message ID makes later rows supersede earlier ones.
fn usage_record(value: &Value, child: bool) -> Option<crate::usage::UsageRecord> {
    use crate::usage::count;
    let message = &value["message"];
    let usage = message.get("usage").filter(|u| u.is_object())?;
    if value["type"] != "assistant" || (!child && value["isSidechain"] == true) {
        return None;
    }
    let model = message["model"].as_str().filter(|m| !m.starts_with('<'));
    let id = message["id"].as_str().or(value["uuid"].as_str())?;
    let mut record = crate::usage::UsageRecord::new(id);
    record.at = util::timestamp(&value["timestamp"]);
    record.model = model.map(str::to_owned);
    record.input = count(&usage["input_tokens"]);
    record.cache_read = count(&usage["cache_read_input_tokens"]);
    record.cache_write = count(&usage["cache_creation_input_tokens"]);
    record.output = count(&usage["output_tokens"]);
    record.reasoning = usage["output_tokens_details"]["thinking_tokens"].as_u64();
    (record.total() > 0).then_some(record)
}
fn valid_agent_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn transcript_identity(session: &Session) -> Result<(&str, Option<&str>)> {
    if session.backend != "claude"
        || session.address.backend() != "claude"
        || session.address.id() != session.id
    {
        return Err(Error::incompatible("claude", "transcript identity"));
    }
    if let Some((root, child)) = session.id.split_once("/subagent/") {
        util::native_id(&Address::new("claude", root)?, "claude")?;
        if !valid_agent_id(child) {
            return Err(Error::incompatible("claude", "subagent ID"));
        }
        Ok((root, Some(child)))
    } else {
        util::native_id(&session.address, "claude")?;
        Ok((&session.id, None))
    }
}

fn child_address(root: &str, child: &str) -> Result<Address> {
    if !valid_agent_id(child) {
        return Err(Error::incompatible("claude", "subagent ID"));
    }
    Ok(Address::new("claude", &format!("{root}/subagent/{child}"))?)
}

fn open_owned_file(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
        .map_err(|_| Error::unavailable("claude"))?;
    let metadata = file.metadata().map_err(|_| Error::unavailable("claude"))?;
    if !metadata.is_file() || metadata.uid() != rustix::process::geteuid().as_raw() {
        return Err(Error::incompatible("claude", "transcript file"));
    }
    Ok(file)
}

/// Where a subagent's current turn stands, by its last transcript record.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Turn {
    /// Its final answer is written; the parent can still wake it with a message.
    Finished,
    /// The person stopped it mid-turn.
    Interrupted,
    /// Claude noted its end, but it gave no final answer: it failed, or its
    /// parent stopped it.
    Ended,
    /// Between a prompt or tool result and its final answer.
    Running,
}

/// Bound the entire search, including any trailing bookkeeping.
const TURN_RECORD_LIMIT: usize = 1 << 20;

/// Shows the complete records from the last one on backwards, until `more` says
/// no or one of them cannot be read.
fn records_back(file: &mut File, mut more: impl FnMut(&Value) -> bool) -> Option<()> {
    let length = file.metadata().ok()?.len();
    let mut end = complete_end(file, length).ok()?.checked_sub(1)?;
    let mut budget = TURN_RECORD_LIMIT;
    let mut tail = Vec::new();
    while end > 0 && budget > 0 {
        let start = end.saturating_sub(u64::try_from(budget.min(16 * 1024)).ok()?);
        let size = usize::try_from(end - start).ok()?;
        let mut chunk = vec![0; size];
        file.seek(SeekFrom::Start(start)).ok()?;
        file.read_exact(&mut chunk).ok()?;
        chunk.append(&mut tail);
        budget -= size;
        end = start;
        loop {
            let at = chunk.iter().rposition(|b| *b == b'\n');
            if at.is_none() && start != 0 {
                tail = chunk;
                break;
            }
            let row = &chunk[at.map_or(0, |i| i + 1)..];
            if !more(&serde_json::from_slice(row).ok()?) {
                return Some(());
            }
            chunk.truncate(at?);
        }
    }
    None
}

fn answered(record: &Value) -> bool {
    record["type"] == "assistant" && is_final_stop_reason(record["message"]["stop_reason"].as_str())
}

/// The turn, and the effort of the last answer.
fn last_turn(file: &mut File) -> (Option<Turn>, Option<String>) {
    let (mut turn, mut level) = (None, None);
    // An attachment (e.g. prompt_snapshot) often follows the final answer.
    // A later user row can wake the same agent even after a finished flag.
    records_back(file, |record| match record["type"].as_str() {
        Some("assistant") => {
            turn.get_or_insert(if answered(record) {
                Turn::Finished
            } else {
                Turn::Running
            });
            level = effort(record);
            false
        }
        Some("user") => {
            turn.get_or_insert(if interrupted(&record["message"]["content"]) {
                Turn::Interrupted
            } else {
                Turn::Running
            });
            true
        }
        kind => kind.is_some(),
    });
    (turn, level)
}

/// Claude's marker for a turn the person stopped.
fn interrupted(content: &Value) -> bool {
    let text = match content {
        Value::String(text) => Some(text.as_str()),
        Value::Array(parts) => parts.first().and_then(|part| part["text"].as_str()),
        _ => None,
    };
    text.is_some_and(|text| text.starts_with("[Request interrupted by user"))
}

/// How far apart Claude's note of a subagent's end and its last records can be.
const SAME_MOMENT: Duration = Duration::from_secs(5);

fn long_after(later: SystemTime, earlier: SystemTime) -> bool {
    later
        .duration_since(earlier)
        .is_ok_and(|between| between > SAME_MOMENT)
}

/// Whether Claude's `note` of an end belongs to the last turn, which has no
/// final answer. Its parent can wake a subagent at once, and the note is then
/// still that of the turn before. `written` is the time of the last record.
fn ended(file: &mut File, note: SystemTime, written: SystemTime) -> bool {
    if long_after(written, note) {
        return false;
    }
    let mut woken = false;
    records_back(file, |record| {
        let earlier = time_of(&record["timestamp"]).is_none_or(|at| long_after(note, at.into()));
        woken = !earlier && answered(record);
        !earlier && !woken
    });
    !woken
}

/// Subagents run inside their parent's process: none works once it has ended.
/// The first answer, which tells the `effort`, counts as a change, since a watch
/// says nothing about a change in `ext` alone.
fn child_state(parent: &Session, turn: Option<Turn>, effort: bool) -> SessionState {
    let running = !matches!(parent.state.status, Status::Offline | Status::Failed);
    let (status, raw) = match (running, turn) {
        (_, None) => (
            Status::Unknown,
            "subagent transcript; last record unreadable",
        ),
        (false, Some(_)) => (Status::Offline, "subagent transcript; parent session ended"),
        (true, Some(Turn::Finished)) => (Status::Idle, "subagent transcript; final answer written"),
        (true, Some(Turn::Interrupted)) => (Status::Idle, "subagent transcript; interrupted"),
        (true, Some(Turn::Ended)) => (Status::Idle, "subagent transcript; ended without an answer"),
        (true, Some(Turn::Running)) if effort => {
            (Status::Busy, "subagent transcript; turn in progress")
        }
        (true, Some(Turn::Running)) => (Status::Busy, "subagent transcript; effort not known yet"),
    };
    let mut state = SessionState::new(status);
    state.source = Some(StateSource::Transcript);
    state.raw = Some(raw.into());
    state
}

/// How long the subagents of a parent no longer listed stay remembered.
const CHILDREN_IDLE: Duration = Duration::from_secs(600);

/// Subagents already read, per `subagents` directory, reused while their
/// transcript and metadata are unchanged. Finished subagents never change, so
/// a parent with hundreds of them costs one directory scan per listing.
#[derive(Debug, Default)]
struct Children {
    directories: std::collections::HashMap<PathBuf, (std::time::Instant, Known)>,
}
type Known = std::collections::HashMap<String, KnownChild>;
#[derive(Debug, Clone)]
struct KnownChild {
    transcript: util::FileIdentity,
    meta: Option<util::FileIdentity>,
    /// The subagent without its state, which also depends on the parent.
    child: Session,
    turn: Option<Turn>,
}
impl Children {
    fn take(&mut self, directory: &Path) -> Known {
        self.directories
            .retain(|_, (used, _)| used.elapsed() < CHILDREN_IDLE);
        self.directories
            .remove(directory)
            .map(|(_, known)| known)
            .unwrap_or_default()
    }
    fn put(&mut self, directory: PathBuf, known: Known) {
        self.directories
            .insert(directory, (std::time::Instant::now(), known));
    }
}

/// The subagents of `parent`, reading only files that changed since `known`
/// was filled; `known` is replaced by what this scan saw.
fn child_sessions(parent: &Session, transcript: &Path, known: &mut Known) -> Result<Vec<Session>> {
    let directory = transcript.with_extension("").join("subagents");
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            known.clear();
            return Ok(vec![]);
        }
        Err(_) => return Err(Error::unavailable("claude")),
    };
    let mut children = vec![];
    let mut seen = Known::new();
    for entry in entries {
        let entry = entry.map_err(|_| Error::unavailable("claude"))?;
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_prefix("agent-"))
            .and_then(|name| name.strip_suffix(".jsonl"))
        else {
            continue;
        };
        if !valid_agent_id(id) {
            continue;
        }
        // A resumed session links the subagent transcripts of the session it
        // continues; they belong to that session, and links are never followed.
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        if children.len() >= 10000 {
            return Err(Error::incompatible("claude", "subagent count"));
        }
        let meta_path = directory.join(format!("agent-{id}.meta.json"));
        let metadata = entry.metadata().map_err(|_| Error::unavailable("claude"))?;
        let identity = util::FileIdentity::from(&metadata);
        let note = fs::symlink_metadata(&meta_path).ok();
        let meta_identity = note.as_ref().map(util::FileIdentity::from);
        let owned = metadata.uid() == rustix::process::geteuid().as_raw();
        if let Some(cached) = known
            .get(id)
            .filter(|k| owned && k.transcript == identity && k.meta == meta_identity)
        {
            let mut child = cached.child.clone();
            child.state = child_state(parent, cached.turn, child.ext.contains_key("effort"));
            children.push(child);
            seen.insert(id.to_owned(), cached.clone());
            continue;
        }
        // A directory name alone is insufficient: verify the native transcript identity.
        let mut file = open_owned_file(&entry.path())?;
        let mut first = String::new();
        BufReader::new((&mut file).take(1024 * 1024))
            .read_line(&mut first)
            .map_err(|_| Error::unavailable("claude"))?;
        if !first.ends_with('\n') {
            continue;
        } // A new transcript may still be being written.
        let value: Value = serde_json::from_str(&first)
            .map_err(|_| Error::incompatible("claude", "subagent transcript"))?;
        if value["sessionId"] != parent.id || value["agentId"] != id || value["isSidechain"] != true
        {
            return Err(Error::incompatible(
                "claude",
                "subagent transcript identity",
            ));
        }
        let meta: Value = match open_owned_file(&meta_path) {
            Ok(file) => {
                let mut bytes = vec![];
                file.take(65537)
                    .read_to_end(&mut bytes)
                    .map_err(|_| Error::unavailable("claude"))?;
                if bytes.len() > 65536 {
                    return Err(Error::incompatible("claude", "subagent metadata size"));
                }
                serde_json::from_slice(&bytes)
                    .map_err(|_| Error::incompatible("claude", "subagent metadata"))?
            }
            Err(_) if !meta_path.exists() => Value::Null,
            Err(error) => return Err(error),
        };
        let note = note.filter(|_| meta["finished"] == true);
        let note = note.and_then(|note| note.modified().ok().zip(metadata.modified().ok()));
        let (turn, effort) = last_turn(&mut file);
        // Large results can hide the last answer.
        let before = || {
            known
                .get(id)?
                .child
                .ext
                .get("effort")?
                .as_str()
                .map(str::to_owned)
        };
        let effort = effort.or_else(before);
        let turn = match (turn, note) {
            (Some(Turn::Running), Some((note, written))) if ended(&mut file, note, written) => {
                Some(Turn::Ended)
            }
            (None, Some((note, written))) if !long_after(written, note) => Some(Turn::Finished),
            (turn, _) => turn,
        };
        let state = child_state(parent, turn, effort.is_some());
        let mut child = Session::new(child_address(&parent.id, id)?, state);
        child.parent = if let Some(ancestor) = meta["parentAgentId"].as_str() {
            if ancestor == id {
                return Err(Error::incompatible("claude", "self-parent subagent"));
            }
            Some(child_address(&parent.id, ancestor)?)
        } else if meta["spawnDepth"].as_u64() == Some(1) {
            Some(parent.address.clone())
        } else {
            None
        }; // Older metadata may not establish the immediate parent.
        child.name = meta["description"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        child.agent_role = meta["agentType"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        child.cwd = value["cwd"].as_str().map(str::to_owned);
        child.started_at = util::timestamp(&value["timestamp"]);
        child.can_read = true;
        child.receive_mode = Some(ReceiveMode::None);
        child.ext.insert("kind".into(), "subagent".into());
        if let Some(model) = crate::NativeContext::label(&meta["model"]) {
            child.ext.insert("model".into(), model.into());
        }
        if let Some(effort) = effort {
            child.ext.insert("effort".into(), effort.into());
        }
        child
            .ext
            .insert("root_session".into(), parent.address.to_string().into());
        child.ext.insert("activity_supported".into(), false.into());
        child.ext.insert("state_source".into(), "transcript".into());
        seen.insert(
            id.to_owned(),
            KnownChild {
                transcript: identity,
                meta: meta_identity,
                child: child.clone(),
                turn,
            },
        );
        children.push(child);
    }
    *known = seen;
    Ok(children)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Position {
    v: u8,
    session: Address,
    device: u64,
    inode: u64,
    offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchor_len: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchor_sha256: Option<String>,
}

fn anchor_hash(file: &mut File, offset: u64, anchor_len: usize) -> Result<String> {
    let start = offset
        .checked_sub(anchor_len as u64)
        .ok_or_else(Error::cursor)?;
    let mut buf = vec![0u8; anchor_len];
    file.seek(SeekFrom::Start(start))
        .and_then(|_| file.read_exact(&mut buf))
        .map_err(|_| Error::unavailable("claude"))?;
    Ok(format!("{:x}", Sha256::digest(&buf)))
}

fn make_position(
    file: &mut File,
    metadata: &fs::Metadata,
    session: Address,
    offset: u64,
) -> Result<Cursor> {
    let anchor_len = usize::try_from(offset.min(ANCHOR_MAX_LEN as u64)).unwrap_or(ANCHOR_MAX_LEN);
    let anchor_sha256 = if anchor_len > 0 {
        Some(anchor_hash(file, offset, anchor_len)?)
    } else {
        None
    };
    util::encode(&Position {
        v: 2,
        session,
        device: metadata.dev(),
        inode: metadata.ino(),
        offset,
        anchor_len: Some(anchor_len as u32),
        anchor_sha256,
    })
}

fn verify_position(
    file: &mut File,
    metadata: &fs::Metadata,
    session: &Session,
    end: u64,
    cursor: &Cursor,
) -> Result<u64> {
    let p: Position = util::decode(cursor)?;
    if p.session != session.address
        || p.device != metadata.dev()
        || p.inode != metadata.ino()
        || p.offset > end
    {
        return Err(Error::cursor());
    }
    match p.v {
        1 => {
            if p.anchor_len.is_some() || p.anchor_sha256.is_some() {
                return Err(Error::cursor());
            }
            Ok(p.offset)
        }
        2 => {
            let Some(anchor_len) = p.anchor_len else {
                return Err(Error::cursor());
            };
            let anchor_len_usize = anchor_len as usize;
            if anchor_len_usize > ANCHOR_MAX_LEN || u64::from(anchor_len) > p.offset {
                return Err(Error::cursor());
            }
            if anchor_len == 0 {
                if p.offset != 0 || p.anchor_sha256.is_some() {
                    return Err(Error::cursor());
                }
            } else {
                let Some(expected) = p.anchor_sha256.as_deref() else {
                    return Err(Error::cursor());
                };
                if anchor_hash(file, p.offset, anchor_len_usize)? != expected {
                    return Err(Error::cursor());
                }
            }
            Ok(p.offset)
        }
        _ => Err(Error::cursor()),
    }
}

fn parse_timestamp(value: &Value) -> Option<String> {
    util::timestamp(value).or_else(|| {
        let n = value
            .as_f64()
            .filter(|n| n.is_finite() && n.fract() == 0.0)?;
        util::timestamp(&Value::from(n as i64))
    })
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

fn is_final_stop_reason(reason: Option<&str>) -> bool {
    matches!(reason, Some("end_turn" | "stop_sequence" | "refusal"))
}

fn is_internal_user_wrapper(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("<task-notification>")
}

fn record_prompt_id(value: &Value) -> Option<&str> {
    value["promptId"]
        .as_str()
        .or_else(|| value["attachment"]["promptId"].as_str())
        .filter(|s| !s.is_empty())
}

// Claude Code 2.1.353 writes goal_status on set, evaluation and clear.
// Only inspect complete, recent records. The goal can predate a chat page.
fn read_goal(path: &Path, id: &str) -> Result<Option<crate::Goal>> {
    const LIMIT: u64 = 4 << 20;
    let mut file = open_owned_file(path)?;
    let length = file
        .metadata()
        .map_err(|_| Error::unavailable("claude"))?
        .len();
    let start = length.saturating_sub(LIMIT + 1);
    let mut tail = vec![0; (length - start) as usize];
    file.seek(SeekFrom::Start(start))
        .and_then(|_| file.read_exact(&mut tail))
        .map_err(|_| Error::unavailable("claude"))?;
    let tail = String::from_utf8_lossy(&tail);
    let tail = if start == 0 {
        &*tail
    } else {
        tail.split_once('\n').map_or("", |(_, after)| after)
    };
    // Drop the unfinished suffix even if it happens to be valid JSON.
    for line in tail.rsplit('\n').skip(1) {
        if ![
            "\"goal_status\"",
            "\"isApiErrorMessage\"",
            "[Request interrupted by user",
            "\"continued-in\"",
            "\"max_turns_reached\"",
            "\"hook_non_blocking_error\"",
        ]
        .iter()
        .any(|key| line.contains(key))
        {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return Ok(None);
        };
        if value["sessionId"] != id || value["isSidechain"] == true || !value["agentId"].is_null() {
            continue;
        }
        let attachment = &value["attachment"];
        match value["type"].as_str() {
            Some("continued-in") => return Ok(None),
            Some("user") if interrupted(&value["message"]["content"]) => return Ok(None),
            Some("assistant") if value["isApiErrorMessage"] == true => return Ok(None),
            Some("attachment") => match attachment["type"].as_str() {
                Some("goal_status") => {
                    return Ok(attachment["met"].as_bool().map(|met| {
                        let active =
                            !met && attachment["failed"] != true && attachment["paused"] != true;
                        crate::Goal::new(active, attachment["condition"].as_str())
                    }));
                }
                Some("max_turns_reached" | "hook_non_blocking_error") => return Ok(None),
                _ => {}
            },
            _ => {}
        }
    }
    Ok(None)
}

#[derive(Default)]
enum Foreground {
    #[default]
    Unknown,
    Waiting,
    Finished,
}

// A busy Claude process may stay busy after its own final answer while a
// worker runs. An earlier turn's answer must never classify a new busy interval.
fn foreground(value: &Value, state: &SessionState) -> Foreground {
    let at = |s: &str| OffsetDateTime::parse(s, &Rfc3339).ok();
    let current = state
        .updated_at
        .as_deref()
        .and_then(at)
        .zip(value["timestamp"].as_str().and_then(at))
        .is_some_and(|(since, written)| written >= since);
    if !current || value["isApiErrorMessage"] == true {
        return Foreground::Unknown;
    }
    let message = &value["message"];
    if is_final_stop_reason(message["stop_reason"].as_str()) {
        Foreground::Finished
    } else if message["stop_reason"] == "tool_use"
        && message["content"].as_array().is_some_and(|blocks| {
            blocks.iter().any(|block| {
                block["type"] == "tool_use"
                    && block["name"] == "TaskOutput"
                    && block["input"]["block"] == true
                    && block["input"]["task_id"]
                        .as_str()
                        .is_some_and(|id| !id.is_empty())
            })
        })
    {
        Foreground::Waiting
    } else {
        Foreground::Unknown
    }
}

fn find_continuation(path: &Path, expected_session_id: &str) -> Result<Option<Address>> {
    let mut file = File::open(path).map_err(|_| Error::unavailable("claude"))?;
    let length = file
        .metadata()
        .map_err(|_| Error::unavailable("claude"))?
        .len();
    let end = complete_end(&mut file, length)?;
    if end == 0 {
        return Ok(None);
    }
    let from = end.saturating_sub(CONTINUATION_TAIL_BYTES);
    file.seek(SeekFrom::Start(from))
        .map_err(|_| Error::unavailable("claude"))?;
    let mut buf = vec![0u8; (end - from) as usize];
    file.read_exact(&mut buf)
        .map_err(|_| Error::unavailable("claude"))?;
    let slice = if from > 0 {
        match buf.iter().position(|&b| b == b'\n') {
            Some(pos) => &buf[pos + 1..],
            None => return Ok(None),
        }
    } else {
        &buf[..]
    };
    let mut found = None;
    for line in slice.split(|&b| b == b'\n') {
        if line.is_empty() || !line.windows(12).any(|w| w == b"continued-in") {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if value["type"].as_str() != Some("continued-in") {
            continue;
        }
        if let Some(sid) = value["sessionId"].as_str()
            && sid != expected_session_id
        {
            continue;
        }
        let Some(next_id) = value["continuedInSessionId"].as_str() else {
            continue;
        };
        if next_id == expected_session_id || uuid::Uuid::parse_str(next_id).is_err() {
            continue;
        }
        found = Some(Address::new("claude", next_id)?);
    }
    Ok(found)
}
fn complete_end(file: &mut File, length: u64) -> Result<u64> {
    let mut end = length;
    let mut buffer = vec![0u8; 65536];
    while end > 0 {
        let start = end.saturating_sub(buffer.len() as u64);
        let n = (end - start) as usize;
        file.seek(SeekFrom::Start(start))
            .and_then(|_| file.read_exact(&mut buffer[..n]))
            .map_err(|_| Error::unavailable("claude"))?;
        if let Some(index) = buffer[..n].iter().rposition(|b| *b == b'\n') {
            return Ok(start + index as u64 + 1);
        }
        end = start;
    }
    Ok(0)
}
/// With which effort an answer was given.
fn effort(answer: &Value) -> Option<String> {
    let label = crate::NativeContext::label;
    label(&answer["perTurnEffort"]).or_else(|| label(&answer["effort"]))
}

fn observe_context(
    obs: &mut crate::NativeContext,
    titles: &mut HashMap<String, String>,
    value: &Value,
    session: &Session,
) {
    // The records of a subagent name the session that it belongs to.
    let own = match session.id.split_once("/subagent/") {
        Some((root, child)) => value["sessionId"] == root && value["agentId"] == child,
        None => value["sessionId"] == session.id && value["isSidechain"] != true,
    };
    if !own {
        return;
    }
    let label = crate::NativeContext::label;
    if value["type"] == "user" {
        if let Some(mode) = label(&value["permissionMode"]) {
            obs.permissions = Some(mode);
        }
        // A setting counts from its command on, not only from the next answer.
        if value["origin"].is_null()
            && let Some(output) = value["message"]["content"]
                .as_str()
                .and_then(|text| text.trim_start().strip_prefix("<local-command-stdout>"))
        {
            if let Some(level) = output
                .strip_prefix("Set effort level to ")
                .and_then(|rest| rest.split([' ', ':', '<']).next())
                .filter(|level| !level.is_empty() && level.bytes().all(|b| b.is_ascii_lowercase()))
            {
                obs.effort = Some(level.to_owned());
            } else if let Some((model, _)) = output
                .strip_prefix("Set model to `")
                .and_then(|rest| rest.split_once('`'))
            {
                let model = model.strip_suffix(" (default)").unwrap_or(model);
                obs.model = label(&model.into()).or_else(|| obs.model.take());
            }
        }
        // A successful background tool result means the job was launched.
        // Keep only its description. Liveness comes from the worker on the host.
        if let Some(task) =
            label(&value["toolUseResult"]["backgroundTaskId"]).filter(|id| valid_agent_id(id))
            && let Some([result]) = value["message"]["content"].as_array().map(Vec::as_slice)
            && result["type"] == "tool_result"
            && let Some(call) = result["tool_use_id"].as_str()
            && let Some(title) = titles.remove(call)
            && obs.shells.len() < 64
        {
            obs.shells.insert(task, title);
        }
    } else if value["type"] == "assistant" {
        for block in value["message"]["content"].as_array().into_iter().flatten() {
            if block["type"] == "tool_use"
                && block["name"] == "Bash"
                && let Some(call) = label(&block["id"])
                && let Some(title) = label(&block["input"]["description"])
                && titles.len() < 128
            {
                titles.insert(call, title);
            }
        }
        if let Some(model) = label(&value["message"]["model"]).filter(|s| !s.starts_with('<')) {
            obs.model = Some(model);
            obs.effort = effort(value);
            obs.input_tokens = usage_record(value, true).map(|u| {
                u.input
                    .saturating_add(u.cache_read)
                    .saturating_add(u.cache_write)
            });
        }
    } else if value["type"] == "attachment" {
        let task = &value["attachment"];
        if task["type"] == "task_status"
            && task["taskType"] == "local_bash"
            && let Some(id) = label(&task["taskId"]).filter(|s| valid_agent_id(s))
            && let Some(title) = label(&task["description"])
            && obs.shells.len() < 64
        {
            obs.shells.insert(id, title);
        }
    }
}

/// Visit complete lines newest first. Return the start of the first matching
/// line, or zero when the caller has seen the whole file.
fn backwards(
    file: &mut File,
    mut end: u64,
    mut stop: impl FnMut(&[u8]) -> Result<bool>,
) -> Result<u64> {
    // A single record can hold a large image. Accumulate a split line in
    // reverse order so each chunk is copied at most once to join it.
    let mut tail = Vec::new();
    let mut buffer = vec![0; 65536];
    while end > 0 {
        let start = end.saturating_sub(65536);
        let chunk = &mut buffer[..(end - start) as usize];
        file.seek(SeekFrom::Start(start))
            .and_then(|_| file.read_exact(chunk))
            .map_err(|_| Error::unavailable("claude"))?;
        let mut to = chunk.len();
        while to > 0 {
            let search = if tail.is_empty() { to - 1 } else { to };
            let at = chunk[..search].iter().rposition(|b| *b == b'\n');
            if at.is_none() && start > 0 {
                tail.extend(chunk[..to].iter().rev().copied());
                break;
            }
            let from = at.map_or(0, |i| i + 1);
            let line = &chunk[from..to];
            let matched = if tail.is_empty() {
                stop(line)?
            } else {
                tail.extend(line.iter().rev().copied());
                tail.reverse();
                let result = stop(&tail)?;
                tail.clear();
                result
            };
            if matched {
                return Ok(start + from as u64);
            }
            to = from;
        }
        end = start;
    }
    Ok(0)
}

// Consume the ordered notification header only. The untrusted answer can
// itself contain examples of notifications, summaries and usage blocks.
fn notification_field<'a>(input: &mut &'a str, tag: &str) -> Option<&'a str> {
    let (value, rest) = input
        .trim_start()
        .strip_prefix(&format!("<{tag}>"))?
        .split_once(&format!("</{tag}>"))?;
    *input = rest;
    Some(value)
}

enum Notice {
    Agent(SubagentResult),
    Event(ChatEvent),
}

fn history_notice(
    value: &Value,
    session: &Session,
    context: &crate::NativeContext,
) -> Option<Notice> {
    if value["sessionId"] != session.id || value["isSidechain"] == true {
        return None;
    }
    let event = |id: &Value, kind| {
        Some(Notice::Event(ChatEvent {
            id: id.as_str()?.to_owned(),
            at: util::timestamp(&value["timestamp"])?,
            kind,
        }))
    };
    if value["type"] == "system" && value["subtype"] == "compact_boundary" {
        return event(&value["uuid"], ChatEventKind::Compaction);
    }
    if value["type"] == "user"
        && value["origin"].is_null()
        && let Some([block]) = value["message"]["content"].as_array().map(Vec::as_slice)
    {
        if block["type"] == "tool_result" && block["tool_use_id"].is_string() {
            // Permanent approvals also describe later cache hits. Only a
            // one-time approval or an explicit refusal identifies a choice.
            let permission = &value["permissionDecision"];
            let granted = match (
                permission["source"].as_str()?,
                permission["decision"].as_str()?,
            ) {
                ("user_temporary", "accept") => true,
                ("user_reject", "reject") => false,
                _ => return None,
            };
            return event(&value["uuid"], ChatEventKind::Permission { granted });
        }
        // The native interruption marker is normally hidden from messages.
        if block["type"] == "text"
            && matches!(
                block["text"].as_str(),
                Some(
                    "[Request interrupted by user]" | "[Request interrupted by user for tool use]"
                )
            )
        {
            return event(
                &value["uuid"],
                ChatEventKind::Turn {
                    outcome: Outcome::Interrupted,
                    turn_id: None,
                },
            );
        }
    }
    let attachment = &value["attachment"];
    let (origin, body, id) = match value["type"].as_str()? {
        "user" => (
            &value["origin"],
            &value["message"]["content"],
            &value["uuid"],
        ),
        "attachment" if attachment["type"] == "queued_command" => (
            &attachment["origin"],
            &attachment["prompt"],
            attachment.get("source_uuid").unwrap_or(&value["uuid"]),
        ),
        _ => return None,
    };
    if origin["kind"] != "task-notification" || origin["producer"] != "session-task" {
        return None;
    }
    let body = match body.as_array().map(Vec::as_slice) {
        Some([block]) if block["type"] == "text" => block["text"].as_str()?,
        None => body.as_str()?,
        _ => return None,
    };
    let (mut header, _) = body
        .trim_start()
        .strip_prefix("<task-notification>")?
        .rsplit_once("</task-notification>")?;
    let task = notification_field(&mut header, "task-id")?;
    if !valid_agent_id(task) {
        return None;
    }
    if header.trim_start().starts_with("<tool-use-id>") {
        notification_field(&mut header, "tool-use-id")?;
    }
    notification_field(&mut header, "output-file")?;
    let status = notification_field(&mut header, "status")?;
    let summary = notification_field(&mut header, "summary")?;
    if let Some(command) = summary.strip_prefix("Background command \"") {
        // The quoted part can contain a literal command. Only the launch's
        // own description is safe to use as the display label.
        let (_, action) = command.rsplit_once('"')?;
        let (outcome, exit_code) = match (status, action.trim()) {
            ("completed", "completed (exit code 0)") => (Outcome::Completed, None),
            ("failed", action) => {
                let code = action
                    .strip_prefix("failed with exit code ")?
                    .parse::<i32>()
                    .ok()?;
                if code == 0 {
                    return None;
                }
                (Outcome::Failed, Some(code))
            }
            ("killed", action) if action.starts_with("was stopped") => (Outcome::Interrupted, None),
            _ => return None,
        };
        return event(
            id,
            ChatEventKind::Background {
                name: context.shells.get(task).cloned(),
                outcome,
                exit_code,
            },
        );
    }
    let agent = child_address(&session.id, task).ok()?;
    let summary = summary.strip_prefix("Agent \"")?;
    // Error details can contain quotes. Stop before them even when the
    // error ends in text resembling another agent summary.
    let (name, action) = if status == "failed" {
        summary
            .split_once("\" failed")
            .filter(|(_, detail)| detail.is_empty() || detail.starts_with(':'))
            .map(|(name, _)| (name, "failed"))?
    } else {
        summary.rsplit_once('"')?
    };
    let outcome = match (status, action.trim()) {
        ("completed", "finished" | "completed") => Outcome::Completed,
        ("failed", "failed") => Outcome::Failed,
        (
            "killed" | "stopped" | "interrupted",
            "stopped" | "was stopped" | "interrupted" | "was interrupted",
        ) => Outcome::Interrupted,
        // Even a notification about waiting for more work can say "completed".
        _ => return None,
    };
    let duration_ms = header.rsplit_once("</result>").and_then(|(_, mut tail)| {
        let usage = notification_field(&mut tail, "usage")?;
        let (_, digits) = usage.rsplit_once("<duration_ms>")?;
        digits.split_once("</duration_ms>")?.0.parse().ok()
    });
    Some(Notice::Agent(SubagentResult {
        id: id.as_str()?.to_owned(),
        agent,
        name: name.chars().take(160).collect(),
        at: util::timestamp(&value["timestamp"])?,
        outcome,
        duration_ms,
    }))
}

/// Records after `until` are left out as if they were not there.
fn read_file(
    path: &Path,
    session: &Session,
    query: &ReadQuery,
    until: Option<OffsetDateTime>,
) -> Result<ReadPage> {
    let outside = |value: &Value| {
        until.is_some_and(|until| match time_of(&value["timestamp"]) {
            Some(at) => at > until,
            // Settings have no time. A message without one proves nothing.
            None => matches!(
                value["type"].as_str(),
                Some("user" | "assistant" | "attachment")
            ),
        })
    };
    if query.limit == 0 || query.limit > 1000 {
        return Err(Error::invalid(
            "limit",
            "Read limit must be between 1 and 1000",
        ));
    }
    let mut file = File::open(path).map_err(|_| Error::unavailable("claude"))?;
    let metadata = file.metadata().map_err(|_| Error::unavailable("claude"))?;
    let end = complete_end(&mut file, metadata.len())?;
    let mut start = 0;
    if let Some(cursor) = &query.since {
        start = verify_position(&mut file, &metadata, session, end, cursor)?;
    } else if let Some(last) = query.last {
        // Locate only the last N matching text entries by scanning backwards in
        // chunks, rather than loading a large transcript on every tail read.
        let mut found = 0;
        start = backwards(&mut file, end, |row| {
            found += usize::from(row_matches(row, session, query, &outside)?);
            Ok(found == last)
        })?;
    }
    let is_child = session.id.contains("/subagent/");
    file.seek(SeekFrom::Start(start))
        .map_err(|_| Error::unavailable("claude"))?;
    let mut entries = vec![];
    let mut context = crate::NativeContext::default();
    let mut titles = HashMap::new();
    let mut images = crate::backend::NativeImages::default();
    let mut activities = vec![];
    let mut records = 0;
    let mut cursor = end;
    let mut more = false;
    let mut completion = None;
    let mut completions = vec![];
    let mut latest = Foreground::Unknown;
    let mut results = std::collections::VecDeque::new();
    let mut events = std::collections::VecDeque::new();
    let mut turn_by_uuid: HashMap<String, String> = HashMap::new();
    // Seed parentUuid -> promptId chain from a bounded window before `start` so
    // `since` polls and multi-page reads preserve native promptId attribution.
    if start > 0 {
        let seed_start = start.saturating_sub(256 * 1024);
        if file.seek(SeekFrom::Start(seed_start)).is_ok() {
            let mut seed_reader = BufReader::new((&mut file).take(start - seed_start));
            let mut seed_buf = Vec::new();
            if seed_start > 0 {
                let _ = seed_reader.read_until(b'\n', &mut seed_buf);
            }
            loop {
                seed_buf.clear();
                match seed_reader.read_until(b'\n', &mut seed_buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let Ok(value) = serde_json::from_slice::<Value>(&seed_buf) else {
                            continue;
                        };
                        if query.include_context {
                            observe_context(&mut context, &mut titles, &value, session);
                        }
                        let seed_in_scope = is_child || value["isSidechain"] != true;
                        if !seed_in_scope {
                            continue;
                        }
                        let raw_entry = parse_value(&value, session, false).ok().flatten();
                        let tid = if let Some(pid) = record_prompt_id(&value) {
                            Some(pid.to_owned())
                        } else if raw_entry.as_ref().is_some_and(Entry::is_user_input) {
                            None
                        } else {
                            value["parentUuid"]
                                .as_str()
                                .and_then(|parent| turn_by_uuid.get(parent).cloned())
                        };
                        if let Some(tid) = tid {
                            if turn_by_uuid.len() >= TURN_MAP_LIMIT {
                                turn_by_uuid.clear();
                            }
                            if let Some(uuid) = value["uuid"].as_str().filter(|s| !s.is_empty()) {
                                turn_by_uuid.insert(uuid.to_owned(), tid.clone());
                            }
                            if let Some(source_uuid) = value["attachment"]["source_uuid"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                            {
                                turn_by_uuid.insert(source_uuid.to_owned(), tid);
                            }
                        }
                    }
                }
            }
        }
        file.seek(SeekFrom::Start(start))
            .map_err(|_| Error::unavailable("claude"))?;
    }
    {
        let mut reader = BufReader::new((&mut file).take(end - start));
        let mut bytes = vec![];
        let mut offset = start;
        loop {
            bytes.clear();
            let read = reader
                .read_until(b'\n', &mut bytes)
                .map_err(|_| Error::unavailable("claude"))?;
            if read == 0 {
                break;
            }
            let row_start = offset;
            offset += read as u64;
            let Some(value) = parse_row(&bytes).filter(|value| !outside(value)) else {
                continue;
            };
            let in_scope = is_child || value["isSidechain"] != true;
            // Validate native child/root identity even for activity-only records.
            let mut raw_entry = parse_value(&value, session, query.include_images)?;
            let turn_id = if !in_scope {
                None
            } else if let Some(pid) = record_prompt_id(&value) {
                Some(pid.to_owned())
            } else if raw_entry.as_ref().is_some_and(Entry::is_user_input) {
                None
            } else {
                value["parentUuid"]
                    .as_str()
                    .and_then(|parent| turn_by_uuid.get(parent).cloned())
            };
            if let Some(entry) = raw_entry.as_mut()
                && entry.turn_id.is_none()
            {
                entry.turn_id = turn_id.clone();
            }
            let entry = raw_entry.filter(|entry| query.matches_entry(entry));
            let row_activity: Vec<_> = if query.include_activity && in_scope {
                super::activity::claude(&value, session)
                    .into_iter()
                    .map(|mut a| {
                        if a.turn_id.is_none() {
                            a.turn_id = turn_id.clone();
                        }
                        a
                    })
                    .filter(|a| query.matches_activity(a))
                    .collect()
            } else {
                vec![]
            };
            let matching = entry.is_some() || !row_activity.is_empty();
            if matching && records == query.limit {
                more = true;
                cursor = row_start;
                break;
            }
            if query.recent
                && query.include_activity
                && !is_child
                && let Some(notice) = history_notice(&value, session, &context)
            {
                match notice {
                    Notice::Agent(result) => {
                        if results.len() == query.limit {
                            results.pop_front();
                        }
                        results.push_back(result);
                    }
                    Notice::Event(event) => {
                        if events.len() == query.limit {
                            events.pop_front();
                        }
                        events.push_back(event);
                    }
                }
            }
            if query.include_context {
                observe_context(&mut context, &mut titles, &value, session);
            }
            if query.include_activity
                && in_scope
                && !is_child
                && session.state.status == Status::Busy
                && session.state.stale != Some(true)
                && value["sessionId"] == session.id
            {
                match value["type"].as_str() {
                    Some("assistant") => latest = foreground(&value, &session.state),
                    Some("user") if image_companion(&value) => {}
                    Some("user" | "continued-in") => latest = Foreground::Unknown,
                    _ => {}
                }
            }
            if in_scope && let Some(tid) = &turn_id {
                if turn_by_uuid.len() >= TURN_MAP_LIMIT {
                    turn_by_uuid.clear();
                }
                if let Some(uuid) = value["uuid"].as_str().filter(|s| !s.is_empty()) {
                    turn_by_uuid.insert(uuid.to_owned(), tid.clone());
                }
                if let Some(source_uuid) = value["attachment"]["source_uuid"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                {
                    turn_by_uuid.insert(source_uuid.to_owned(), tid.clone());
                }
            }
            if in_scope {
                let outcome = match value["type"].as_str() {
                    Some("assistant")
                        if is_final_stop_reason(value["message"]["stop_reason"].as_str()) =>
                    {
                        Some(Outcome::Completed)
                    }
                    Some("user") if interrupted(&value["message"]["content"]) => {
                        Some(Outcome::Interrupted)
                    }
                    _ => None,
                };
                if let Some(outcome) = outcome {
                    let item = TurnCompletion::new(
                        turn_id.clone(),
                        outcome,
                        util::timestamp(&value["timestamp"]),
                    );
                    completion = Some(item.clone());
                    completions.push(item);
                }
            }
            if matching {
                records += 1;
            }
            if let Some(entry) = entry {
                if query.include_images {
                    let numbers = paste_numbers(&value);
                    for (i, source) in image_sources(&value).enumerate() {
                        images.numbered_raster(
                            &entry,
                            source["media_type"].as_str().unwrap_or_default(),
                            source["data"].as_str().unwrap_or_default(),
                            numbers.get(i).copied(),
                        );
                    }
                }
                entries.push(entry);
            }
            activities.extend(row_activity);
        }
    }
    let cursor = make_position(&mut file, &metadata, session.address.clone(), cursor)?;
    let mut page = ReadPage::new(entries, cursor, more);
    if !more {
        page.foreground_finished = matches!(latest, Foreground::Finished);
        page.waiting_for_background = matches!(latest, Foreground::Waiting);
    }
    page.completion = completion;
    page.completions = completions;
    page.subagent_results = results.into();
    page.chat_events = events.into();
    page.activities = activities;
    page.images = images;
    page.context = context;
    Ok(page)
}
const PREFIX: &str = "Another Claude session sent a message:\n";

/// The message of a peer without what Claude writes around it for the model.
/// That differs between another session and a subagent, and changes with
/// versions, so only its place counts: a paragraph behind the last closing tag.
fn unwrapped(text: &str) -> Option<&str> {
    let body = text.strip_prefix(PREFIX)?;
    ["cross-session-message", "agent-message"]
        .iter()
        .find_map(|tag| {
            body.strip_prefix(&format!("<{tag} "))?;
            let close = format!("</{tag}>");
            let end = body.rfind(&close)? + close.len();
            let rest = &body[end..];
            (rest.is_empty() || rest.starts_with("\n\n")).then_some(&body[..end])
        })
}

/// A complete line of a transcript. A computer that stops while Claude writes
/// can leave a torn one or zeros, and Claude goes on behind them. The rest of
/// the conversation is still good.
fn parse_row(line: &[u8]) -> Option<Value> {
    let start = line.iter().position(|b| *b != 0)?;
    serde_json::from_slice(&line[start..]).ok()
}

fn row_matches(
    line: &[u8],
    session: &Session,
    query: &ReadQuery,
    outside: &impl Fn(&Value) -> bool,
) -> Result<bool> {
    let Some(value) = parse_row(line).filter(|value| !outside(value)) else {
        return Ok(false);
    };
    let entry = parse_value(&value, session, query.include_images)?;
    Ok(entry
        .as_ref()
        .is_some_and(|entry| query.matches_entry(entry))
        || (query.include_activity
            && (value["isSidechain"] != true || session.id.contains("/subagent/"))
            && super::activity::claude(&value, session)
                .iter()
                .any(|a| query.matches_activity(a))))
}
// Source-path companions are separate user-shaped records, even on a
// page whose first row follows the prompt. Never classify by text alone.
fn image_companion(value: &Value) -> bool {
    value["isMeta"] == true
        && value["turnCompanion"] == true
        && value["origin"].is_null()
        && value["message"]["content"]
            .as_array()
            .is_some_and(|blocks| {
                !blocks.is_empty()
                    && blocks.iter().all(|block| {
                        block["type"] == "text"
                            && block["text"].as_str().is_some_and(|s| {
                                s.strip_prefix("[Image: source: ")
                                    .and_then(|path| path.strip_suffix(']'))
                                    .is_some_and(|path| {
                                        !path.is_empty() && !path.contains(['\n', '\r'])
                                    })
                            })
                    })
            })
}

// Only number a one-to-one set of direct user attachments. A missing
// source or tool result must not shift numbers onto unrelated images.
fn paste_numbers(value: &Value) -> Vec<u32> {
    let queued = value["type"] == "attachment";
    let record = if queued { &value["attachment"] } else { value };
    let Some(ids) = record["imagePasteIds"].as_array() else {
        return vec![];
    };
    let Some(blocks) = content(value).as_array() else {
        return vec![];
    };
    if !(queued || value["type"] == "user")
        || ids.len() > 128
        || blocks.iter().any(|b| b["type"] == "tool_result")
        || blocks.iter().filter(|b| b["type"] == "image").count() != ids.len()
        || image_sources(value).count() != ids.len()
    {
        return vec![];
    }
    let mut numbers = Vec::new();
    for id in ids {
        let Some(n) = id.as_u64().and_then(|n| u32::try_from(n).ok()) else {
            return vec![];
        };
        if numbers.contains(&n) {
            return vec![];
        }
        numbers.push(n);
    }
    numbers
}

fn content(value: &Value) -> &Value {
    if value["type"] == "attachment" {
        &value["attachment"]["prompt"]
    } else {
        &value["message"]["content"]
    }
}

fn image_sources(value: &Value) -> impl Iterator<Item = &Value> {
    content(value)
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|block| {
            let nested = (block["type"] == "tool_result")
                .then(|| block["content"].as_array())
                .flatten();
            std::iter::once(block).chain(nested.into_iter().flatten())
        })
        .filter(|b| b["type"] == "image" && b["source"]["type"] == "base64")
        .map(|b| &b["source"])
}

fn parse_value(value: &Value, session: &Session, images: bool) -> Result<Option<Entry>> {
    let (_, child) = transcript_identity(session)?;
    if let Some(child) = child {
        let (root, _) = transcript_identity(session)?;
        // Ignore non-message bookkeeping records, reject a different child's text.
        if matches!(
            value["type"].as_str(),
            Some("user" | "assistant" | "attachment")
        ) && (value["sessionId"] != root
            || value["agentId"] != child
            || value["isSidechain"] != true)
        {
            return Err(Error::incompatible("claude", "subagent entry identity"));
        }
    } else if value["isSidechain"] == true {
        return Ok(None);
    }
    let kind = value["type"].as_str().unwrap_or("");
    // Auto-compaction writes its context recap with a synthetic user role.
    // Loaded skills, reminders and image paths are context for the model too.
    if kind == "user"
        && (value["isCompactSummary"] == true
            || (value["isMeta"] == true && value["origin"].is_null()))
    {
        return Ok(None);
    }
    let attachment = &value["attachment"];
    let (text, author, role, id, phase) = match kind {
        "assistant" => {
            let content = value["message"]["content"]
                .as_array()
                .ok_or_else(|| Error::incompatible("claude", "assistant content"))?;
            let mut text = content
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let summary = summary(value);
            if text.is_empty() {
                text = summary.unwrap_or_default().to_owned();
            }
            // Claude Code completes an interrupted turn with this on resume
            // and does not show it.
            if value["message"]["model"] == "<synthetic>" && text == "No response requested." {
                return Ok(None);
            }
            if text.is_empty() {
                if !images || image_sources(value).next().is_none() {
                    return Ok(None);
                }
                text.push_str("Image");
            }
            (
                text,
                Author::new(AuthorKind::Assistant, true),
                Some(ConversationRole::Assistant),
                value["uuid"].as_str(),
                Some(if summary.is_some() {
                    Phase::Summary
                } else if is_final_stop_reason(value["message"]["stop_reason"].as_str()) {
                    Phase::Final
                } else {
                    Phase::Commentary
                }),
            )
        }
        // Claude puts tool output into user-role rows. Never turn those into
        // human prompts or include them in normal receipt / reply queries.
        "user"
            if images
                && value["origin"].is_null()
                && value["message"]["content"]
                    .as_array()
                    .is_some_and(|blocks| blocks.iter().all(|b| b["type"] == "tool_result"))
                && image_sources(value).next().is_some() =>
        {
            (
                "Tool image".to_owned(),
                Author::new(AuthorKind::Assistant, true),
                Some(ConversationRole::Assistant),
                value["uuid"].as_str(),
                Some(Phase::Commentary),
            )
        }
        "user" => {
            let origin = &value["origin"];
            let author = match origin["kind"].as_str() {
                Some("human") => Author::new(AuthorKind::Human, true),
                Some("peer") => Author::new(
                    AuthorKind::Peer,
                    origin["verifiedPeerPid"].as_u64().is_some(),
                ),
                None if origin.is_null() => Author::new(AuthorKind::Unknown, false),
                _ if child.is_some()
                    && !matches!(
                        origin["kind"].as_str(),
                        Some("task-notification" | "auto-continuation")
                    ) =>
                {
                    Author::new(AuthorKind::Unknown, false)
                }
                _ => return Ok(None),
            };
            let content = &value["message"]["content"];
            if origin.is_null() && interrupted(content) {
                return Ok(None);
            }
            let mut text = if let Some(text) = content.as_str() {
                text.to_string()
            } else if let Some(blocks) = content.as_array() {
                blocks
                    .iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                return Err(Error::incompatible("claude", "user content"));
            };
            if text.is_empty() {
                if content
                    .as_array()
                    .is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "image"))
                {
                    text.push_str("[Image]");
                } else {
                    return Ok(None);
                }
            }
            if origin.is_null() && is_internal_user_wrapper(&text) {
                return Ok(None);
            }
            if author.kind == AuthorKind::Peer
                && let Some(body) = unwrapped(&text)
            {
                text = body.to_owned();
            }
            (
                text,
                author,
                Some(ConversationRole::User),
                value["uuid"].as_str(),
                None,
            )
        }
        "attachment" if attachment["type"] == "queued_command" => {
            let author = match attachment["origin"]["kind"].as_str() {
                Some("human") => Author::new(AuthorKind::Human, true),
                Some("peer") => Author::new(
                    AuthorKind::Peer,
                    attachment["origin"]["verifiedPeerPid"].as_u64().is_some(),
                ),
                _ => return Ok(None),
            };
            // A message sent during a turn has the same blocks as any other.
            let text = match &attachment["prompt"] {
                Value::String(text) => text.clone(),
                Value::Array(blocks) => {
                    let text = blocks
                        .iter()
                        .filter(|b| b["type"] == "text")
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if text.is_empty() && blocks.iter().any(|b| b["type"] == "image") {
                        "[Image]".to_owned()
                    } else {
                        text
                    }
                }
                _ => return Err(Error::incompatible("claude", "queued command")),
            };
            if text.is_empty() {
                return Ok(None);
            }
            (
                text,
                author,
                Some(ConversationRole::User),
                attachment["source_uuid"]
                    .as_str()
                    .or_else(|| value["uuid"].as_str()),
                None,
            )
        }
        _ => return Ok(None),
    };
    let id = id
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::incompatible("claude", "entry identity"))?;
    let (header, body) = envelope::parse(&text);
    let mut entry = Entry::new(id, session.address.clone(), author, body);
    entry.role = role;
    entry.turn_id = record_prompt_id(value).map(str::to_owned);
    entry.envelope = header;
    entry.phase = phase;
    entry.at = util::timestamp(&value["timestamp"]);
    Ok(Some(entry))
}

#[cfg(target_os = "linux")]
fn spawn_inotify_triggers(
    root: PathBuf,
    transcripts: Arc<Mutex<HashMap<String, PathBuf>>>,
) -> Option<tokio::sync::mpsc::Receiver<WatchTrigger>> {
    use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
    use std::collections::HashSet;
    use tokio::io::{Interest, unix::AsyncFd};
    use tokio::sync::mpsc::error::TrySendError;

    const MAX_WATCHES: usize = 256;
    const RESCAN_INTERVAL: Duration = Duration::from_secs(10);

    #[derive(Clone)]
    enum WatchKind {
        Root,
        Sessions,
        Jobs,
        JobDir,
        ProjectsRoot,
        ProjectDir,
    }

    fn add_dir(
        fd: &std::os::fd::OwnedFd,
        path: PathBuf,
        kind: WatchKind,
        flags: WatchFlags,
        watches: &mut HashMap<i32, (PathBuf, WatchKind)>,
        path_to_wd: &mut HashMap<PathBuf, i32>,
    ) {
        if path_to_wd.contains_key(&path) || watches.len() >= MAX_WATCHES {
            return;
        }
        if let Ok(wd) = inotify::add_watch(fd, &path, flags) {
            if let Some((old_path, _)) = watches.insert(wd, (path.clone(), kind)) {
                path_to_wd.remove(&old_path);
            }
            path_to_wd.insert(path, wd);
        }
    }

    fn sync_watches(
        fd: &std::os::fd::OwnedFd,
        root: &Path,
        transcripts: &Mutex<HashMap<String, PathBuf>>,
        watches: &mut HashMap<i32, (PathBuf, WatchKind)>,
        path_to_wd: &mut HashMap<PathBuf, i32>,
    ) {
        let dir_events = WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_TO
            | WatchFlags::MOVED_FROM
            | WatchFlags::ONLYDIR;
        let content_events = dir_events | WatchFlags::MODIFY | WatchFlags::CLOSE_WRITE;

        add_dir(
            fd,
            root.to_path_buf(),
            WatchKind::Root,
            dir_events,
            watches,
            path_to_wd,
        );
        add_dir(
            fd,
            root.join("sessions"),
            WatchKind::Sessions,
            content_events,
            watches,
            path_to_wd,
        );
        let jobs_dir = root.join("jobs");
        add_dir(
            fd,
            jobs_dir.clone(),
            WatchKind::Jobs,
            dir_events,
            watches,
            path_to_wd,
        );
        let projects_dir = root.join("projects");
        add_dir(
            fd,
            projects_dir.clone(),
            WatchKind::ProjectsRoot,
            dir_events,
            watches,
            path_to_wd,
        );

        let cached_dirs: Vec<PathBuf> = {
            let guard = transcripts
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard
                .values()
                .filter_map(|p| p.parent().map(Path::to_path_buf))
                .collect()
        };
        for dir in cached_dirs {
            if dir.starts_with(&projects_dir) {
                add_dir(
                    fd,
                    dir,
                    WatchKind::ProjectDir,
                    content_events,
                    watches,
                    path_to_wd,
                );
            }
        }
        if let Ok(entries) = fs::read_dir(&projects_dir) {
            for entry in entries.flatten() {
                if watches.len() >= MAX_WATCHES {
                    break;
                }
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    add_dir(
                        fd,
                        entry.path(),
                        WatchKind::ProjectDir,
                        content_events,
                        watches,
                        path_to_wd,
                    );
                }
            }
        }
        if let Ok(entries) = fs::read_dir(&jobs_dir) {
            for entry in entries.flatten() {
                if watches.len() >= MAX_WATCHES {
                    break;
                }
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    add_dir(
                        fd,
                        entry.path(),
                        WatchKind::JobDir,
                        content_events,
                        watches,
                        path_to_wd,
                    );
                }
            }
        }
    }

    let handle = tokio::runtime::Handle::try_current().ok()?;
    let fd = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).ok()?;
    // `fd` is an `OwnedFd`, so it remains valid and open for the lifetime of `AsyncFd`.
    // Tokio 1.54 deprecated the safe `AsyncFd::with_interest` constructor in favor of
    // an `unsafe` method while this crate enforces `#![forbid(unsafe_code)]`.
    let async_fd = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        #[allow(deprecated)]
        AsyncFd::with_interest(fd, Interest::READABLE)
    }))
    .ok()?
    .ok()?;
    let mut watches = HashMap::new();
    let mut path_to_wd = HashMap::new();
    sync_watches(
        async_fd.get_ref(),
        &root,
        &transcripts,
        &mut watches,
        &mut path_to_wd,
    );

    let (tx, rx) = tokio::sync::mpsc::channel(64);
    handle.spawn(async move {
        let mut rescan = tokio::time::interval(RESCAN_INTERVAL);
        rescan.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        rescan.tick().await;
        let mut buf = [std::mem::MaybeUninit::uninit(); 4096];

        loop {
            tokio::select! {
                biased;
                _ = tx.closed() => break,
                _ = rescan.tick() => {
                    sync_watches(async_fd.get_ref(), &root, &transcripts, &mut watches, &mut path_to_wd);
                }
                ready = async_fd.readable() => {
                    let Ok(mut guard) = ready else {
                        break;
                    };
                    let mut saw_overflow = false;
                    let mut saw_discovery = false;
                    let mut need_resync = false;
                    let mut changed_sessions: Vec<Address> = Vec::new();
                    let mut seen_sessions: HashSet<Address> = HashSet::new();
                    let mut fatal = false;

                    {
                        let mut reader = inotify::Reader::new(async_fd.get_ref(), &mut buf);
                        loop {
                            match reader.next() {
                                Ok(event) => {
                                    let wd = event.wd();
                                    let flags = event.events();
                                    let name = event
                                        .file_name()
                                        .and_then(|c| c.to_str().ok())
                                        .map(str::to_owned);
                                    if flags.contains(ReadFlags::QUEUE_OVERFLOW) {
                                        saw_overflow = true;
                                        need_resync = true;
                                        continue;
                                    }
                                    if flags.contains(ReadFlags::IGNORED) {
                                        if let Some((old_path, _)) = watches.remove(&wd) {
                                            path_to_wd.remove(&old_path);
                                        }
                                        continue;
                                    }
                                    let Some((_, kind)) = watches.get(&wd) else {
                                        continue;
                                    };
                                    match kind {
                                        WatchKind::Root => {
                                            if matches!(
                                                name.as_deref(),
                                                Some("sessions" | "jobs" | "projects")
                                            ) {
                                                need_resync = true;
                                                saw_discovery = true;
                                            }
                                        }
                                        WatchKind::Sessions | WatchKind::JobDir => {
                                            saw_discovery = true;
                                        }
                                        WatchKind::Jobs => {
                                            saw_discovery = true;
                                            if flags.intersects(
                                                ReadFlags::CREATE
                                                    | ReadFlags::MOVED_TO
                                                    | ReadFlags::ISDIR,
                                            ) {
                                                need_resync = true;
                                            }
                                        }
                                        WatchKind::ProjectsRoot => {
                                            need_resync = true;
                                            saw_discovery = true;
                                        }
                                        WatchKind::ProjectDir => {
                                            if let Some(stem) = name
                                                .as_deref()
                                                .and_then(|n| n.strip_suffix(".jsonl"))
                                                .filter(|s| uuid::Uuid::parse_str(s).is_ok())
                                            {
                                                if let Ok(addr) = Address::new("claude", stem)
                                                    && seen_sessions.insert(addr.clone())
                                                {
                                                    changed_sessions.push(addr);
                                                }
                                            } else {
                                                saw_discovery = true;
                                            }
                                        }
                                    }
                                }
                                Err(rustix::io::Errno::AGAIN) => {
                                    guard.clear_ready();
                                    break;
                                }
                                Err(rustix::io::Errno::INTR) => continue,
                                Err(_) => {
                                    fatal = true;
                                    break;
                                }
                            }
                        }
                    }

                    if fatal {
                        break;
                    }
                    if need_resync {
                        sync_watches(
                            async_fd.get_ref(),
                            &root,
                            &transcripts,
                            &mut watches,
                            &mut path_to_wd,
                        );
                    }
                    let mut triggers = Vec::new();
                    if saw_overflow {
                        triggers.push(WatchTrigger::Resynced {
                            reason: "overflow".into(),
                        });
                    }
                    if saw_discovery {
                        triggers.push(WatchTrigger::DiscoveryChanged);
                    }
                    for addr in changed_sessions {
                        triggers.push(WatchTrigger::SessionChanged(addr));
                    }
                    for trigger in triggers {
                        match tx.try_send(trigger) {
                            Ok(()) | Err(TrySendError::Full(_)) => {}
                            Err(TrySendError::Closed(_)) => return,
                        }
                    }
                }
            }
        }
    });

    Some(rx)
}

#[cfg(test)]
mod activity_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn chat_events_use_only_dated_native_records_and_explicit_decisions() {
        use serde_json::json;
        let session = Session::new(
            Address::new("claude", "root").unwrap(),
            SessionState::new(Status::Idle),
        );
        let mut context = crate::NativeContext::default();
        context.shells.insert("b1".into(), "Run tests".into());
        let read = |record: &Value| match history_notice(record, &session, &context)? {
            Notice::Event(event) => Some(event),
            _ => None,
        };
        let base = json!({"uuid":"record","timestamp":"2026-01-02T18:00:00Z","sessionId":"root","type":"user"});
        let mut command = base.clone();
        command["origin"] = json!({"kind":"task-notification","producer":"session-task"});
        for (status, action, outcome, exit_code) in [
            (
                "completed",
                "completed (exit code 0)",
                Outcome::Completed,
                None,
            ),
            (
                "failed",
                "failed with exit code 19",
                Outcome::Failed,
                Some(19),
            ),
            ("killed", "was stopped", Outcome::Interrupted, None),
        ] {
            command["message"] = json!({"content":format!("<task-notification><task-id>b1</task-id><output-file>hidden</output-file><status>{status}</status><summary>Background command \"secret\" {action}</summary></task-notification>")});
            let event = read(&command).unwrap();
            assert_eq!(
                event.kind,
                ChatEventKind::Background {
                    name: Some("Run tests".into()),
                    outcome,
                    exit_code
                }
            );
            let wire = json!(event).to_string();
            assert!(!wire.contains("hidden") && !wire.contains("secret"));
        }
        command["origin"] = Value::Null;
        assert!(read(&command).is_none());
        let mut row = base.clone();
        row["message"] = json!({"content":[{"type":"tool_result","tool_use_id":"call"}]});
        for (source, decision, granted) in [
            ("user_temporary", "accept", true),
            ("user_reject", "reject", false),
        ] {
            for automatic in ["config", "user_permanent", "user_abort"] {
                row["permissionDecision"] = json!({"source":automatic,"decision":decision});
                assert!(read(&row).is_none());
            }
            row["permissionDecision"]["source"] = json!(source);
            assert_eq!(
                read(&row).unwrap().kind,
                ChatEventKind::Permission { granted }
            );
        }
        let mut row = base;
        row["message"] =
            json!({"content":[{"type":"text","text":"[Request interrupted by user]"}]});
        assert!(matches!(
            read(&row).unwrap().kind,
            ChatEventKind::Turn {
                outcome: Outcome::Interrupted,
                ..
            }
        ));
        row["message"]["content"][0]["text"] = json!("[Request interrupted by user] is an example");
        assert!(read(&row).is_none());
        row["type"] = json!("system");
        row["subtype"] = json!("compact_boundary");
        assert_eq!(read(&row).unwrap().kind, ChatEventKind::Compaction);
        row["timestamp"] = Value::Null;
        assert!(read(&row).is_none());
    }

    #[test]
    fn subagent_results_require_an_owned_terminal_notification() {
        let subagent_result = |v: &Value, s: &Session| match history_notice(
            v,
            s,
            &crate::NativeContext::default(),
        )? {
            Notice::Agent(result) => Some(result),
            Notice::Event(_) => None,
        };
        use serde_json::json;
        let session = Session::new(
            Address::new("claude", "root").unwrap(),
            SessionState::new(Status::Busy),
        );
        let text = concat!(
            "<task-notification>\n<task-id>a123</task-id>\n<output-file>hidden</output-file>",
            "<status>completed</status><summary>Agent \"Review\" finished</summary>",
            "<note>private</note><result><summary>Agent \"Fake\" failed</summary></result>\n",
            "<usage><subagent_tokens>1</subagent_tokens><duration_ms>5507000</duration_ms></usage>",
            "</task-notification>\nPrivate instructions"
        );
        let origin = json!({"kind":"task-notification","producer":"session-task"});
        let notice = json!({"type":"user","uuid":"event","sessionId":"root","origin":origin,
            "timestamp":"2026-01-01T10:00:00Z","message":{"content":text}});
        let result = subagent_result(&notice, &session).unwrap();
        assert_eq!(result.agent.id(), "root/subagent/a123");
        assert_eq!(result.name, "Review");
        assert_eq!(result.duration_ms, Some(5507000));
        assert_eq!(result.outcome, Outcome::Completed);
        let mut queued = notice.clone();
        queued["type"] = json!("attachment");
        queued["attachment"] = json!({"type":"queued_command", "source_uuid":"event", "origin":origin,
            "prompt":[{"type":"text","text":text.replace("finished","failed").replace("completed","failed")}]});
        assert_eq!(
            subagent_result(&queued, &session).unwrap().outcome,
            Outcome::Failed
        );
        let failure = text
            .replace("completed", "failed")
            .replace("finished", "failed: process \"hidden\" failed");
        queued["attachment"]["prompt"] = json!(failure);
        let failed = subagent_result(&queued, &session).unwrap();
        assert_eq!(failed.name, "Review");
        assert_eq!(failed.outcome, Outcome::Failed);
        for (key, value) in [
            ("type", json!("queue-operation")),
            ("sessionId", json!("foreign")),
            ("isSidechain", json!(true)),
            ("origin", Value::Null),
            ("timestamp", Value::Null),
            (
                "message",
                json!({"content":text.replace("finished","is waiting on its own background work")}),
            ),
            (
                "message",
                json!({"content":text.replace("Agent ", "Background command ")}),
            ),
            (
                "message",
                json!({"content":text.replace("a123", "../child")}),
            ),
        ] {
            let mut other = notice.clone();
            other[key] = value;
            assert!(subagent_result(&other, &session).is_none());
        }
    }

    #[test]
    fn a_peer_message_loses_what_is_written_around_it() {
        let session = "<cross-session-message from=\"uds:/s\" from-name=\"web\">\nHi\n</cross-session-message>";
        let agent =
            "<agent-message from=\"a7\">\nA </agent-message> tag\n\nand more\n</agent-message>";
        for body in [session, agent] {
            for rest in [
                "",
                "\n\nThis came from another session.",
                "\n\nThat is an agent.\n\nMore",
            ] {
                assert_eq!(unwrapped(&format!("{PREFIX}{body}{rest}")), Some(body));
            }
        }
        for other in [
            session.to_owned(),
            format!("{PREFIX}Hi"),
            format!("{PREFIX}{agent} and"),
            format!("{PREFIX}<agent-message from=\"a7\">cut off"),
        ] {
            assert_eq!(unwrapped(&other), None, "{other}");
        }
    }

    #[test]
    fn child_snapshot_after_final_answer_and_later_input() {
        let mut file = tempfile::tempfile().unwrap();
        writeln!(
            file,
            "{}",
            serde_json::json!({"type":"user","message":{"content":"go"}})
        )
        .unwrap();
        assert_eq!(last_turn(&mut file).0, Some(Turn::Running));
        file.seek(SeekFrom::End(0)).unwrap();
        for row in [
            serde_json::json!({"type":"assistant","message":{"stop_reason":"end_turn"}}),
            serde_json::json!({"type":"attachment","attachment":{"type":"prompt_snapshot","text":"x".repeat(17000)}}),
        ] {
            writeln!(file, "{row}").unwrap();
        }
        assert_eq!(last_turn(&mut file).0, Some(Turn::Finished));
        file.seek(SeekFrom::End(0)).unwrap();
        write!(
            file,
            "{}",
            serde_json::json!({"type":"user","message":{"content":"more"}})
        )
        .unwrap();
        assert_eq!(last_turn(&mut file).0, Some(Turn::Finished));
        file.seek(SeekFrom::End(0)).unwrap();
        writeln!(file).unwrap();
        assert_eq!(last_turn(&mut file).0, Some(Turn::Running));
    }
}

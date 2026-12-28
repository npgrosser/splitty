//! Claude's live-session records, read the way `claude agents --json` reads
//! them (observed in Claude Code 2.1.318, 2.1.319 and 2.1.358): one
//! `sessions/<pid>.json` per running process, whose PID must still carry the
//! recorded start time, and one `jobs/<id>/state.json` per background job.
//!
//! The command starts a full Claude process for every listing. Reading the
//! records directly costs a few small file reads, so the adapter runs the
//! command only when this reader declines (a record it does not recognize, a
//! platform without `/proc`, or a background job whose state only Claude's
//! background service knows) or when a name has no redacted form yet.
//!
//! Names are free text that can repeat a prompt, so Claude redacts anything
//! resembling a credential before printing them. This reader never shows a
//! native name: [`Names`] shows only what the command printed for it.
use super::limits;
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

/// A background job younger than this keeps its recorded state (Claude's grace period).
const JOB_GRACE_MS: i64 = 5_000;
/// Claude's marker for a background session that waits for its first prompt.
const AWAITING_PROMPT: &str = "send a prompt to start";
const SESSION_LIMIT: u64 = 1 << 20;
/// Claude skips a larger job state.
const JOB_LIMIT: u64 = 8 << 20;
/// How long a name's redacted form is reused before the command is asked
/// again, so changed redaction rules apply within this time.
const NAME_TTL: Duration = Duration::from_secs(600);
const NAME_CAPACITY: usize = 1024;

/// How long the command is left alone after it did not print the names.
const NAME_RETRY: Duration = Duration::from_secs(10);

/// A row as the command prints it, except for its name.
#[derive(Clone)]
pub(super) struct Row {
    /// Every field the command prints, except `name`.
    pub(super) value: Value,
    /// The native name, before Claude's whitespace cleanup and redaction.
    pub(super) name: Option<String>,
    /// Native `statusUpdatedAt` from `sessions/<pid>.json`, if present.
    pub(super) status_updated_at: Option<Value>,
    /// Native `updatedAt` from `sessions/<pid>.json` or `jobs/<id>/state.json`, if present.
    pub(super) updated_at: Option<Value>,
}

/// Claude's printed form of names seen before, keyed by a hash of the native
/// name so that no native name is kept.
#[derive(Debug, Default)]
pub(super) struct Names {
    known: HashMap<u64, (Option<String>, Instant)>,
    /// The command runs, or it failed and may run again at this time.
    paused: Option<Option<Instant>>,
}

impl Names {
    /// The rows with the names the command printed for them, or `None` when
    /// a name has no recent printed form.
    pub(super) fn show(&self, rows: &[Row], now: Instant) -> Option<Vec<Value>> {
        rows.iter()
            .map(|row| {
                let mut value = row.value.clone();
                if let Some(name) = &row.name {
                    let (printed, at) = self.known.get(&fingerprint(name))?;
                    if now.saturating_duration_since(*at) > NAME_TTL {
                        return None;
                    }
                    if let (Some(printed), Value::Object(fields)) = (printed, &mut value) {
                        fields.insert("name".into(), printed.as_str().into());
                    }
                }
                Some(value)
            })
            .collect()
    }

    /// The rows with every name whose printed form is known, however old.
    pub(super) fn show_known(&self, rows: &[Row]) -> Vec<Value> {
        let known = |row: &Row| {
            let mut value = row.value.clone();
            let printed = row.name.as_ref();
            let printed = printed.and_then(|name| self.known.get(&fingerprint(name)));
            if let (Some((Some(name), _)), Value::Object(fields)) = (printed, &mut value) {
                fields.insert("name".into(), name.as_str().into());
            }
            value
        };
        rows.iter().map(known).collect()
    }

    /// Whether the caller should run the command for the names now.
    pub(super) fn ask(&mut self, now: Instant) -> bool {
        let free = match self.paused {
            None => true,
            Some(None) => false,
            Some(Some(until)) => now >= until,
        };
        if free {
            self.paused = Some(None);
        }
        free
    }

    pub(super) fn answer(&mut self, rows: &[Row], printed: Option<&[Value]>, now: Instant) {
        self.paused = match printed {
            Some(printed) => {
                self.learn(rows, printed, now);
                None
            }
            None => Some(Some(now + NAME_RETRY)),
        };
    }

    /// Learns what the command printed for the same rows. A row the command
    /// did not list identically teaches nothing.
    pub(super) fn learn(&mut self, rows: &[Row], printed: &[Value], now: Instant) {
        self.known
            .retain(|_, (_, at)| now.saturating_duration_since(*at) <= NAME_TTL);
        for row in rows {
            let Some(name) = &row.name else { continue };
            let Some(listed) = printed.iter().find(|p| identity(p) == identity(&row.value)) else {
                continue;
            };
            if self.known.len() >= NAME_CAPACITY {
                self.known.clear();
            }
            let shown = listed["name"].as_str().map(str::to_owned);
            self.known.insert(fingerprint(name), (shown, now));
        }
    }
}

pub(super) fn identity(row: &Value) -> (Option<&str>, Option<u64>, Option<&str>) {
    (
        row["id"].as_str(),
        row["pid"].as_u64(),
        row["sessionId"].as_str(),
    )
}

fn fingerprint(name: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    hasher.finish()
}

/// One record from `sessions/`, after Claude's liveness check.
struct Live {
    pid: u32,
    kind: String,
    session_id: Option<String>,
    status: Option<String>,
    waiting_for: Option<String>,
    name: Option<String>,
    cwd: Option<String>,
    started_at: Value,
    status_updated_at: Option<Value>,
    updated_at: Option<Value>,
    job_id: Option<String>,
    parked: bool,
}

/// One background job, as Claude's state schema accepts it.
struct Job {
    id: String,
    state: String,
    /// The recorded tempo, or the one Claude derives when it is missing.
    tempo: &'static str,
    created_ms: i64,
    updated_at: String,
    cwd: String,
    origin_cwd: Option<String>,
    session_id: String,
    name: Option<String>,
    display_intent: Option<String>,
    intent: String,
    initial_prompt: Option<String>,
    needs: Option<String>,
    kept: bool,
    routine: bool,
    self_wake: bool,
    cron: bool,
}

/// Rows as `claude agents --json [--all] [--cwd]` prints them, with native
/// names apart, or `None` when only the command can answer.
pub(super) fn agents(root: &Path, all: bool, cwd: Option<&Path>, now_ms: i64) -> Option<Vec<Row>> {
    let live = live_sessions(&root.join("sessions"))?;
    let jobs = jobs(&root.join("jobs"))?;
    let filter = cwd.map(absolute);
    let inside = |path: &str| {
        filter
            .as_ref()
            .is_none_or(|d| normal(Path::new(path)).starts_with(d))
    };
    let by_job: HashMap<&str, &Live> = live
        .iter()
        .filter(|l| l.kind == "bg")
        .filter_map(|l| Some((l.job_id.as_deref()?, l)))
        .collect();
    let mut rows = vec![];
    let mut claimed = HashSet::new();
    for job in &jobs {
        let entry = by_job.get(job.id.as_str()).copied();
        if let Some(e) = entry {
            claimed.insert(e.pid);
        }
        if !inside(job.project()) {
            continue;
        }
        // Without a live process, Claude asks its background service whether
        // the job still runs; only the command can answer that.
        if entry.is_none()
            && !(job.ended()
                || (job.kept && job.awaiting_prompt())
                || now_ms - job.created_ms < JOB_GRACE_MS)
        {
            return None;
        }
        let status = entry.and_then(|e| e.status.as_deref());
        let state = job.state_for(status);
        if !all && entry.is_none() && state != "working" && state != "blocked" {
            continue;
        }
        let mut row = Map::new();
        if let Some(e) = entry {
            row.insert("pid".into(), e.pid.into());
        }
        row.insert("id".into(), job.id.as_str().into());
        let cwd = entry.and_then(|e| e.cwd.as_deref()).unwrap_or(&job.cwd);
        row.insert("cwd".into(), cwd.into());
        row.insert("kind".into(), "background".into());
        let started = entry.map_or_else(|| job.created_ms.into(), |e| e.started_at.clone());
        row.insert("startedAt".into(), started);
        let session = entry
            .and_then(|e| e.session_id.as_deref())
            .unwrap_or(&job.session_id);
        row.insert("sessionId".into(), session.into());
        let name = entry
            .and_then(|e| e.name.as_deref())
            .or(job.name.as_deref())
            .or(job.display_intent.as_deref())
            .unwrap_or(&job.intent);
        if let Some(status) = status {
            row.insert("status".into(), public_status(status).into());
            if let Some(waiting) = entry
                .and_then(|e| e.waiting_for.as_deref())
                .filter(|w| status == "waiting" && !w.is_empty())
            {
                row.insert("waitingFor".into(), waiting.into());
            }
        }
        row.insert("state".into(), state.into());
        rows.push(Row {
            value: Value::Object(row),
            name: Some(name.to_owned()).filter(|n| !n.is_empty()),
            status_updated_at: entry.and_then(|e| e.status_updated_at.clone()),
            updated_at: entry
                .and_then(|e| e.updated_at.clone())
                .or_else(|| Some(Value::String(job.updated_at.clone()))),
        });
    }
    for l in &live {
        if (l.kind != "interactive" && l.kind != "bg") || claimed.contains(&l.pid) {
            continue;
        }
        if (l.kind == "bg" && l.job_id.is_some())
            || l.parked
            || !l.cwd.as_deref().is_some_and(inside)
        {
            continue;
        }
        let mut row = Map::new();
        row.insert("pid".into(), l.pid.into());
        if let Some(cwd) = &l.cwd {
            row.insert("cwd".into(), cwd.as_str().into());
        }
        let kind = if l.kind == "bg" {
            "background"
        } else {
            "interactive"
        };
        row.insert("kind".into(), kind.into());
        row.insert("startedAt".into(), l.started_at.clone());
        if let Some(id) = l.session_id.as_deref().filter(|id| !id.is_empty()) {
            row.insert("sessionId".into(), id.into());
        }
        if let Some(status) = l.status.as_deref().filter(|s| !s.is_empty()) {
            row.insert("status".into(), public_status(status).into());
            if let Some(waiting) = l
                .waiting_for
                .as_deref()
                .filter(|w| status == "waiting" && !w.is_empty())
            {
                row.insert("waitingFor".into(), waiting.into());
            }
        }
        rows.push(Row {
            value: Value::Object(row),
            name: l.name.clone().filter(|n| !n.is_empty()),
            status_updated_at: l.status_updated_at.clone(),
            updated_at: l.updated_at.clone(),
        });
    }
    rows.sort_by(|a, b| {
        let start = |row: &Row| row.value["startedAt"].as_f64().unwrap_or(f64::NAN);
        start(a).total_cmp(&start(b))
    });
    Some(rows)
}

pub(super) fn now_ms() -> i64 {
    i64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000)
        .unwrap_or(i64::MAX)
}

fn live_sessions(dir: &Path) -> Option<Vec<Live>> {
    let mut live = vec![];
    for entry in fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".json"))
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        if !entry.file_type().ok()?.is_file() {
            return None;
        }
        let pid: u32 = pid.parse().ok()?;
        let record = serde_json::from_slice::<Value>(&read(&entry.path(), SESSION_LIMIT)?).ok()?;
        let record = record.as_object()?;
        let session = record.get("sessionId").and_then(Value::as_str);
        if session.is_some_and(limits::is_query) {
            continue;
        }
        if record.get("pid")?.as_u64()? != u64::from(pid) {
            return None;
        }
        // The command checks the recorded start time; another format is unknown here.
        if record.get("procStartFt").is_some_and(|v| !v.is_null()) {
            return None;
        }
        let recorded: u64 = record.get("procStart")?.as_str()?.parse().ok()?;
        match start_ticks(pid)? {
            Some(ticks) if ticks == recorded => {}
            _ => continue, // Ended, or the PID now belongs to another process.
        }
        let status = text(record, "status")?;
        // The command prints `shell` as `busy`, see `public_status`.
        if status
            .as_deref()
            .is_some_and(|s| !matches!(s, "busy" | "idle" | "waiting" | "shell"))
        {
            return None;
        }
        let started_at = record.get("startedAt")?;
        if !started_at.is_number() {
            return None;
        }
        live.push(Live {
            pid,
            kind: record.get("kind")?.as_str()?.to_owned(),
            session_id: text(record, "sessionId")?,
            status,
            waiting_for: text(record, "waitingFor")?,
            name: text(record, "name")?,
            cwd: text(record, "cwd")?,
            started_at: started_at.clone(),
            status_updated_at: timestamp_value(record, "statusUpdatedAt"),
            updated_at: timestamp_value(record, "updatedAt"),
            job_id: text(record, "jobId")?,
            parked: record.contains_key("parkedJobId"),
        });
    }
    Some(live)
}

fn jobs(dir: &Path) -> Option<Vec<Job>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(vec![]),
        Err(_) => return None,
    };
    let mut jobs = vec![];
    for entry in entries {
        let entry = entry.ok()?;
        if !entry.file_type().ok()?.is_dir() {
            continue;
        }
        // Claude names jobs by eight hex digits; others it may list or ignore.
        let id = entry.file_name().into_string().ok()?;
        if id.len() != 8 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        let path = entry.path().join("state.json");
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        if !metadata.is_file() {
            return None;
        }
        if metadata.len() > JOB_LIMIT {
            continue;
        }
        // Claude skips a job whose state it cannot read or its schema rejects.
        let Ok(Value::Object(record)) = serde_json::from_slice(&read(&path, JOB_LIMIT)?) else {
            continue;
        };
        let Ok(job) = Job::parse(id, &record) else {
            continue;
        };
        jobs.push(job?);
    }
    Some(jobs)
}

impl Job {
    /// `Err` when Claude's schema rejects the record; `Ok(None)` when it is
    /// accepted but this reader cannot follow it.
    fn parse(id: String, r: &Map<String, Value>) -> Result<Option<Self>, ()> {
        let string = |key: &str| {
            r.get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or(())
        };
        let optional = |key: &str| match r.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(()),
        };
        for key in ["detail", "template"] {
            string(key)?;
        }
        let updated_at = string("updatedAt")?;
        let needs_you = match r.get("needs_you") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(()),
        };
        // An unknown tempo counts as none, and none is derived from `needs_you`.
        let tempo = match r.get("tempo").and_then(Value::as_str) {
            Some("active") => "active",
            Some("idle") => "idle",
            Some("blocked") => "blocked",
            _ if needs_you => "blocked",
            _ => "idle",
        };
        let cron = match r.get("inFlight") {
            None => false,
            Some(Value::Object(flight)) => {
                let counted = |key: &str| flight.get(key).is_some_and(Value::is_number);
                let kinds = flight.get("kinds").and_then(Value::as_array).ok_or(())?;
                if !counted("tasks") || !counted("queued") || !kinds.iter().all(Value::is_string) {
                    return Err(());
                }
                kinds.iter().any(|k| k == "session_cron")
            }
            Some(_) => return Err(()),
        };
        let kept = match r.get("keptBy") {
            None => false,
            Some(Value::Object(kept)) => {
                let pid = kept.get("pid").and_then(Value::as_f64);
                let start = match kept.get("procStart") {
                    None => true,
                    Some(Value::String(s)) => s.encode_utf16().count() <= 64,
                    Some(_) => false,
                };
                if !pid.is_some_and(|p| p > 0.0 && p.fract() == 0.0) || !start {
                    return Err(());
                }
                true
            }
            Some(_) => return Err(()),
        };
        let created = string("createdAt")?;
        let job = Self {
            id,
            state: string("state")?,
            tempo,
            created_ms: 0,
            updated_at,
            cwd: string("cwd")?,
            origin_cwd: optional("originCwd")?,
            session_id: string("sessionId")?,
            name: optional("name")?,
            display_intent: optional("displayIntent")?,
            intent: string("intent")?,
            initial_prompt: optional("initialPrompt")?,
            needs: optional("needs")?,
            kept,
            routine: optional("routine")?.is_some(),
            self_wake: r.get("selfWake") == Some(&Value::Bool(true)),
            cron,
        };
        let Some(created_ms) = parse_time(&created) else {
            return Ok(None); // Claude reads other date formats too.
        };
        Ok(Some(Self { created_ms, ..job }))
    }

    fn outcome(&self) -> Option<&'static str> {
        match self.state.as_str() {
            "done" => Some("done"),
            "failed" => Some("failed"),
            "stopped" => Some("stopped"),
            _ => None,
        }
    }

    /// Ended for good: a terminal state that is no longer active.
    fn ended(&self) -> bool {
        self.outcome().is_some() && self.tempo != "active"
    }

    /// Runs again on its own, such as a routine or a `/loop`.
    fn recurring(&self) -> bool {
        let looping = |s: &Option<String>| {
            s.as_deref()
                .is_some_and(|s| s.trim().to_lowercase().starts_with("/loop"))
        };
        self.routine
            || self.self_wake
            || self.cron
            || looping(&Some(self.intent.clone()))
            || looping(&self.initial_prompt)
    }

    fn awaiting_prompt(&self) -> bool {
        self.intent.is_empty()
            && self.needs.as_deref() == Some(AWAITING_PROMPT)
            && self.tempo == "blocked"
            && !self.ended()
    }

    /// The command's `state`, given the live status of the job's process.
    fn state_for(&self, status: Option<&str>) -> &'static str {
        if status == Some("busy") {
            return "working";
        }
        if let Some(outcome) = self.outcome().filter(|_| self.ended())
            && !(outcome == "done" && self.recurring())
        {
            return outcome;
        }
        if self.tempo == "blocked" || status == Some("waiting") {
            "blocked"
        } else {
            "working"
        }
    }

    /// The project a job belongs to: its origin, or the one its worktree was made from.
    fn project(&self) -> &str {
        if let Some(origin) = self.origin_cwd.as_deref().filter(|o| !o.is_empty()) {
            return origin;
        }
        let b = self.cwd.as_bytes();
        let sep = |c: u8| c == b'/' || c == b'\\';
        for at in 1..b.len() {
            let rest = &b[at..];
            if rest.len() >= 19
                && sep(rest[0])
                && &rest[1..8] == b".claude"
                && sep(rest[8])
                && &rest[9..18] == b"worktrees"
                && sep(rest[18])
            {
                return &self.cwd[..at];
            }
        }
        &self.cwd
    }
}

fn read(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = vec![];
    fs::File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

/// Start time in clock ticks: `Some(None)` when the process is gone, `None`
/// when this platform cannot tell.
#[cfg(target_os = "linux")]
fn start_ticks(pid: u32) -> Option<Option<u64>> {
    let stat = match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(None),
        Err(_) => return None,
    };
    // Fields after the command name: 3 state … 22 starttime.
    let fields = stat.rsplit_once(')')?.1;
    Some(Some(fields.split_whitespace().nth(19)?.parse().ok()?))
}
#[cfg(not(target_os = "linux"))]
fn start_ticks(_pid: u32) -> Option<Option<u64>> {
    None
}

/// An optional string field: `Some(None)` when absent or null, `None` when it
/// holds anything other than a string.
fn text(record: &Map<String, Value>, key: &str) -> Option<Option<String>> {
    match record.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.clone())),
        Some(_) => None,
    }
}

fn timestamp_value(record: &Map<String, Value>, key: &str) -> Option<Value> {
    record
        .get(key)
        .filter(|v| v.is_number() || v.is_string())
        .cloned()
}

fn public_status(status: &str) -> &'static str {
    match status {
        "idle" => "idle",
        "waiting" => "waiting",
        _ => "busy",
    }
}

fn parse_time(at: &str) -> Option<i64> {
    let at =
        time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339).ok()?;
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        normal(path)
    } else {
        normal(&std::env::current_dir().unwrap_or_default().join(path))
    }
}

/// Lexical normalization, as path resolution does without touching the disk.
fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_762_600_000_000; // 2025-11-08T11:06:40Z

    struct Root(tempfile::TempDir);
    impl Root {
        fn new() -> Self {
            let root = Self(tempfile::tempdir().unwrap());
            fs::create_dir(root.path().join("sessions")).unwrap();
            root
        }
        fn path(&self) -> &Path {
            self.0.path()
        }
        /// A record for this test process, which is certainly alive.
        fn live(&self, fields: Value) -> u32 {
            let pid = std::process::id();
            let mut record = json!({
                "pid": pid, "sessionId": "s-live", "cwd": "/work/app", "kind": "interactive",
                "startedAt": NOW - 60_000, "procStart": start_ticks(pid).unwrap().unwrap().to_string(),
                "status": "idle", "version": "2.1.319", "updatedAt": NOW,
            });
            record
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            self.session(pid, &record);
            pid
        }
        fn session(&self, pid: u32, record: &Value) {
            fs::write(
                self.path().join(format!("sessions/{pid}.json")),
                record.to_string(),
            )
            .unwrap();
        }
        /// A job state with every field Claude's schema requires.
        fn job(&self, id: &str, fields: Value) {
            let mut state = json!({
                "state": "working", "detail": "", "intent": "Fix the build", "template": "bg",
                "sessionId": "s-job", "cwd": "/work/app", "createdAt": "2025-11-08T10:00:00.250Z",
                "updatedAt": "2025-11-08T10:30:00Z",
            });
            state
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            let dir = self.path().join("jobs").join(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("state.json"), state.to_string()).unwrap();
        }
        fn agents(&self, all: bool) -> Option<Vec<Row>> {
            agents(self.path(), all, None, NOW)
        }
        fn values(&self, all: bool) -> Option<Vec<Value>> {
            Some(self.agents(all)?.into_iter().map(|r| r.value).collect())
        }
    }

    #[test]
    fn live_sessions_become_rows_like_the_command_prints() {
        let root = Root::new();
        let pid = root.live(json!({"status": "waiting", "waitingFor": "permission prompt", "name": " Review  PR #12 "}));
        let rows = root.agents(false).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].value,
            json!({
                "pid": pid, "cwd": "/work/app", "kind": "interactive", "startedAt": NOW - 60_000,
                "sessionId": "s-live", "status": "waiting", "waitingFor": "permission prompt",
            })
        );
        // The native name is kept apart until the command has printed it.
        assert_eq!(rows[0].name.as_deref(), Some(" Review  PR #12 "));
        assert_eq!(rows[0].updated_at, Some(json!(NOW)));
        assert_eq!(rows[0].status_updated_at, None);

        // Both numeric ms epochs and RFC 3339 strings are preserved for statusUpdatedAt / updatedAt.
        root.live(json!({"statusUpdatedAt": "2025-11-08T11:06:45Z", "updatedAt": NOW + 1000}));
        let rows = root.agents(false).unwrap();
        assert_eq!(
            rows[0].status_updated_at,
            Some(json!("2025-11-08T11:06:45Z"))
        );
        assert_eq!(rows[0].updated_at, Some(json!(NOW + 1000)));
    }

    #[test]
    fn ended_and_recycled_processes_are_skipped() {
        let root = Root::new();
        let pid = std::process::id();
        let ticks = start_ticks(pid).unwrap().unwrap();
        let record = |pid: u32, start: u64| json!({"pid": pid, "kind": "interactive", "startedAt": NOW, "procStart": start.to_string()});
        root.session(pid, &record(pid, ticks + 1)); // The PID now belongs to another process.
        root.session(4_194_304, &record(4_194_304, 1)); // Above Linux's PID limit: never alive.
        assert_eq!(root.values(true).unwrap(), Vec::<Value>::new());
    }

    /// Claude Code 2.1.358 lists a session with `shell` as busy, and its job
    /// as blocked where the job says so.
    #[test]
    fn a_session_with_a_running_shell_is_busy() {
        let root = Root::new();
        root.live(json!({"status": "shell"}));
        assert_eq!(root.values(false).unwrap()[0]["status"], "busy");
        root.live(json!({"kind": "bg", "jobId": "0a1b2c3d", "status": "shell"}));
        for (tempo, state) in [("idle", "working"), ("blocked", "blocked")] {
            root.job("0a1b2c3d", json!({"tempo": tempo}));
            let row = root.values(false).unwrap().remove(0);
            assert_eq!(
                (&row["status"], &row["state"]),
                (&json!("busy"), &json!(state))
            );
        }
    }

    #[test]
    fn unrecognized_records_defer_to_the_command() {
        for fields in [
            json!({"status": "thinking"}),
            json!({"procStartFt": "123"}),
            json!({"startedAt": "yesterday"}),
            json!({"name": 7}),
        ] {
            let root = Root::new();
            root.live(fields.clone());
            assert!(root.agents(true).is_none(), "{fields}");
        }
        let root = Root::new();
        root.live(json!({}));
        fs::write(root.path().join("sessions/1.json"), "{").unwrap();
        assert!(root.agents(true).is_none());
        let root = Root::new();
        root.job("not-hex!", json!({"state": "done"}));
        assert!(root.agents(true).is_none());
    }

    #[test]
    fn background_jobs_join_their_live_process() {
        let root = Root::new();
        let pid =
            root.live(json!({"kind": "bg", "jobId": "0a1b2c3d", "status": "busy", "name": null}));
        root.job(
            "0a1b2c3d",
            json!({
                "tempo": "active", "cwd": "/work/app/.claude/worktrees/0a1b2c3d", "displayIntent": "Store measurements",
            }),
        );
        let rows = root.agents(false).unwrap();
        assert_eq!(
            rows[0].value,
            json!({
                "pid": pid, "id": "0a1b2c3d", "cwd": "/work/app", "kind": "background",
                "startedAt": NOW - 60_000, "sessionId": "s-live", "status": "busy", "state": "working",
            })
        );
        assert_eq!(rows[0].name.as_deref(), Some("Store measurements"));
        // The job belongs to the project its worktree was made from.
        let listed = |cwd: &str| {
            agents(root.path(), false, Some(Path::new(cwd)), NOW)
                .unwrap()
                .len()
        };
        assert_eq!(listed("/work/app"), 1);
        assert_eq!(listed("/elsewhere"), 0);
    }

    #[test]
    fn finished_jobs_appear_only_in_full_listings() {
        let root = Root::new();
        root.job(
            "00000001",
            json!({"state": "done", "tempo": "idle", "name": "Nightly report"}),
        );
        assert_eq!(root.values(false).unwrap(), Vec::<Value>::new());
        assert_eq!(
            root.values(true).unwrap(),
            vec![json!({
                "id": "00000001", "cwd": "/work/app", "kind": "background",
                "startedAt": 1_762_596_000_250_i64, "sessionId": "s-job", "state": "done",
            })]
        );
        // A routine or a loop that finished a run is still working.
        root.job("00000001", json!({"state": "done", "routine": "r1"}));
        root.job(
            "00000002",
            json!({"state": "done", "intent": "  /LOOP check CI"}),
        );
        let states: Vec<_> = root
            .values(false)
            .unwrap()
            .iter()
            .map(|r| r["state"].clone())
            .collect();
        assert_eq!(states, ["working", "working"]);
    }

    #[test]
    fn jobs_claudes_schema_rejects_are_skipped_with_their_process() {
        let root = Root::new();
        root.live(json!({"kind": "bg", "jobId": "0a1b2c3d", "status": "busy"}));
        for invalid in [
            json!({"detail": null}),
            json!({"name": 7}),
            json!({"routine": {"id": "r"}}),
        ] {
            root.job("0a1b2c3d", invalid.clone());
            assert_eq!(root.values(true).unwrap(), Vec::<Value>::new(), "{invalid}");
        }
    }

    #[test]
    fn jobs_only_claudes_background_service_knows_defer_to_the_command() {
        let root = Root::new();
        root.job("00000001", json!({"tempo": "active"}));
        assert!(root.agents(true).is_none());
        // A fresh job keeps its recorded state; a missing tempo follows `needs_you`.
        root.job(
            "00000001",
            json!({"createdAt": "2025-11-08T11:06:38Z", "needs_you": true}),
        );
        assert_eq!(root.values(false).unwrap()[0]["state"], "blocked");
        // So does a job its owner keeps until the first prompt.
        root.job(
            "00000001",
            json!({
                "intent": "", "needs": AWAITING_PROMPT, "tempo": "blocked", "keptBy": {"pid": 1},
            }),
        );
        let rows = root.agents(false).unwrap();
        assert_eq!(rows[0].value["state"], "blocked");
        assert_eq!(rows[0].name, None); // An empty intent names nothing.
    }

    #[test]
    fn parked_and_job_owned_processes_are_not_listed_twice() {
        let root = Root::new();
        root.live(json!({"parkedJobId": "p1"}));
        assert_eq!(root.values(true).unwrap(), Vec::<Value>::new());
        let root = Root::new();
        root.live(json!({"kind": "bg", "jobId": "0a1b2c3d"}));
        assert_eq!(root.values(true).unwrap(), Vec::<Value>::new());
    }

    #[test]
    fn names_show_only_what_the_command_printed() {
        let row = |pid: u64, session: &str, name: Option<&str>| Row {
            value: json!({"pid": pid, "kind": "interactive", "sessionId": session, "startedAt": 1}),
            name: name.map(str::to_owned),
            status_updated_at: None,
            updated_at: None,
        };
        let rows = [
            row(1, "a", Some("deploy  sk-ant-api03-secret")),
            row(2, "b", Some("   ")),
            row(3, "c", None),
        ];
        let now = Instant::now();
        let mut names = Names::default();
        // Without the command's answer, no native name is shown.
        assert_eq!(names.show(&rows, now), None);
        assert!(names.show(&rows[2..], now).is_some());
        // A row the command lists differently teaches nothing.
        names.learn(
            &rows[..1],
            &[json!({"pid": 1, "sessionId": "other", "name": "x"})],
            now,
        );
        assert_eq!(names.show(&rows[..1], now), None);
        let printed = [
            json!({"pid": 1, "kind": "interactive", "sessionId": "a", "startedAt": 1, "name": "deploy [REDACTED]"}),
            json!({"pid": 2, "kind": "interactive", "sessionId": "b", "startedAt": 1}),
            json!({"pid": 3, "kind": "interactive", "sessionId": "c", "startedAt": 1}),
        ];
        names.learn(&rows, &printed, now);
        assert_eq!(names.show(&rows, now).unwrap(), printed);
        // The printed form is not reused forever, in case the redaction rules change.
        assert_eq!(
            names.show(&rows, now + NAME_TTL + Duration::from_secs(1)),
            None
        );
    }

    #[test]
    fn sessions_do_not_wait_for_a_slow_command() {
        let row = |pid: u64, name: &str| Row {
            value: json!({"pid": pid, "sessionId": pid.to_string()}),
            name: Some(name.to_owned()),
            status_updated_at: None,
            updated_at: None,
        };
        let rows = [row(1, "known"), row(2, "sk-ant-api03-secret")];
        let printed = [json!({"pid": 1, "sessionId": "1", "name": "known"})];
        let start = Instant::now();
        let mut names = Names::default();
        names.answer(&rows[..1], Some(&printed), start);
        // An old form is better than none while the command is busy.
        let later = start + NAME_TTL * 2;
        assert_eq!(names.show(&rows, later), None);
        let shown = names.show_known(&rows);
        assert_eq!(shown, [printed[0].clone(), rows[1].value.clone()]);
        // One run at a time, and a pause after a failure.
        assert!(names.ask(later) && !names.ask(later));
        names.answer(&rows, None, later);
        assert!(!names.ask(later + NAME_RETRY / 2) && names.ask(later + NAME_RETRY));
        names.answer(&rows, Some(&printed), later);
        assert!(names.ask(later));
    }

    /// `cargo test -p libagentctl --features claude -- --ignored matches_the_command`
    /// compares against the installed Claude Code, for `~/.claude` or the
    /// configuration directory in `AGENTCTL_CLAUDE_ROOT`.
    #[test]
    #[ignore = "needs an installed Claude Code and live sessions"]
    fn matches_the_command() {
        let root = std::env::var_os("AGENTCTL_CLAUDE_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".claude"));
        for all in [false, true] {
            let mut args = vec!["agents", "--json"];
            if all {
                args.push("--all");
            }
            let output = std::process::Command::new("claude")
                .args(&args)
                .env("CLAUDE_CONFIG_DIR", &root)
                .output()
                .unwrap();
            let command: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
            let rows = agents(&root, all, None, now_ms()).expect("the reader declined");
            let unnamed: Vec<Value> = command
                .iter()
                .map(|row| {
                    let mut row = row.clone();
                    row.as_object_mut().unwrap().remove("name");
                    row
                })
                .collect();
            let values: Vec<Value> = rows.iter().map(|r| r.value.clone()).collect();
            assert_eq!(values, unnamed, "all={all}");
            let now = Instant::now();
            let mut names = Names::default();
            names.learn(&rows, &command, now);
            assert_eq!(names.show(&rows, now).unwrap(), command, "all={all}");
        }
    }
}

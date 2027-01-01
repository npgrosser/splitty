//! In-memory adapter for deterministic library and embedding-host tests.
//! This module is absent from production unless `test-util` is enabled.
use crate::{
    Backend, DeliverOptions, Delivered, Error, ReadPage, ReadQuery, Result, TurnCompletion,
    envelope, now,
};
use agentctl_protocol::*;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct State {
    sessions: BTreeMap<String, Session>,
    entries: BTreeMap<String, Vec<Record>>,
    completions: BTreeMap<String, TurnCompletion>,
    completion_log: BTreeMap<String, Vec<(usize, TurnCompletion)>>,
    queued: BTreeMap<String, Vec<String>>,
    continuations: BTreeMap<String, Address>,
    history_epoch: BTreeMap<String, u64>,
    usage: BTreeMap<String, Vec<crate::usage::UsageRecord>>,
    available: bool,
    reply: Option<String>,
    sends: usize,
    reads: usize,
    identity: Option<String>,
    hide_delivery: bool,
    delivery_error: Option<Error>,
    context: crate::NativeContext,
    limits: Option<Result<crate::NativeLimits>>,
    limit_queries: usize,
    skills: Option<Vec<crate::NativeSkill>>,
    skill_queries: Vec<Option<String>>,
    live: Option<tokio::sync::mpsc::Receiver<crate::LiveText>>,
}
enum Record {
    Text(Entry),
    Activity(Activity),
}
impl Record {
    fn matches(&self, query: &ReadQuery) -> bool {
        match self {
            Self::Text(entry) => query.matches_entry(entry),
            Self::Activity(activity) => query.matches_activity(activity),
        }
    }
}
/// Cloneable in-memory backend. Clones share state, with no spawned tasks.
#[derive(Clone)]
pub struct FakeBackend {
    kind: String,
    state: Arc<Mutex<State>>,
    limits_gate: Arc<tokio::sync::Mutex<()>>,
}
impl FakeBackend {
    /// Construct an available test adapter.
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            state: Arc::new(Mutex::new(State {
                available: true,
                ..State::default()
            })),
            limits_gate: Default::default(),
        }
    }
    /// Insert or update a session snapshot without changing its history.
    pub fn upsert(&self, session: Session) {
        self.state
            .lock()
            .unwrap()
            .sessions
            .insert(session.id.clone(), session);
    }
    /// Remove a session from discovery.
    pub fn remove(&self, id: &str) {
        self.state.lock().unwrap().sessions.remove(id);
    }
    /// Simulate a backend outage or recovery.
    pub fn set_available(&self, available: bool) {
        self.state.lock().unwrap().available = available;
    }
    /// Append a native text entry, as if the agent wrote it.
    pub fn push(&self, entry: Entry) {
        self.state
            .lock()
            .unwrap()
            .entries
            .entry(entry.session.id().into())
            .or_default()
            .push(Record::Text(entry));
    }
    /// Append a native tool record independently of conversation text.
    pub fn push_activity(&self, activity: Activity) {
        self.state
            .lock()
            .unwrap()
            .entries
            .entry(activity.session.id().into())
            .or_default()
            .push(Record::Activity(activity));
    }
    /// Append a native token usage record for a session.
    pub fn push_usage(&self, id: &str, record: crate::usage::UsageRecord) {
        self.state
            .lock()
            .unwrap()
            .usage
            .entry(id.into())
            .or_default()
            .push(record);
    }
    /// Set a turn completion independently of its text.
    pub fn complete(&self, id: &str, completion: TurnCompletion) {
        let mut s = self.state.lock().unwrap();
        let pos = s.entries.get(id).map_or(0, Vec::len);
        s.completions.insert(id.into(), completion.clone());
        s.completion_log
            .entry(id.into())
            .or_default()
            .push((pos, completion));
    }
    /// Simulate queued backend message IDs visible to read-only queue inspection.
    pub fn set_queued(&self, id: &str, ids: Vec<String>) {
        self.state.lock().unwrap().queued.insert(id.into(), ids);
    }
    /// Simulate an explicit native continuation for a replaced/vanished session.
    pub fn set_continuation(&self, id: &str, successor: Address) {
        self.state
            .lock()
            .unwrap()
            .continuations
            .insert(id.into(), successor);
    }
    /// Simulate history compaction/revert that invalidates all prior cursors for `id`.
    pub fn invalidate_cursors(&self, id: &str) {
        let mut s = self.state.lock().unwrap();
        let entry = s.history_epoch.entry(id.into()).or_insert(0);
        *entry += 1;
    }
    /// Set an immediate final answer for each delivered message; None leaves it busy.
    pub fn auto_reply(&self, text: Option<String>) {
        self.state.lock().unwrap().reply = text;
    }
    /// Simulate accepted but held or discarded inbound messages.
    pub fn hide_delivery(&self, hide: bool) {
        self.state.lock().unwrap().hide_delivery = hide;
    }
    /// Simulate a transport failure, including uncertain delivery evidence.
    pub fn fail_delivery(&self, error: Option<Error>) {
        self.state.lock().unwrap().delivery_error = error;
    }
    /// Simulate a detected sender session for identity and loop-guard tests.
    pub fn set_identity(&self, id: Option<String>) {
        self.state.lock().unwrap().identity = id;
    }
    /// Set the observations that a read with context returns.
    pub fn set_context(&self, context: crate::NativeContext) {
        self.state.lock().unwrap().context = context;
    }
    /// Set the answer to a query for usage limits. None for no source. A query
    /// that is running then panics.
    pub fn set_limits(&self, limits: Option<Result<crate::NativeLimits>>) {
        self.state.lock().unwrap().limits = limits;
    }
    /// Set the names that a query for skills and commands gets. None for no
    /// answer.
    pub fn set_skills(&self, names: Option<&[&str]>) {
        let skill = |name: &&str| super::util::native_skill(name, "", false);
        let skills = names.map(|names| names.iter().filter_map(skill).collect());
        self.state.lock().unwrap().skills = skills;
    }
    /// The directories of these queries.
    pub fn skill_queries(&self) -> Vec<Option<String>> {
        self.state.lock().unwrap().skill_queries.clone()
    }
    /// Let queries for usage limits wait until the guard is dropped.
    pub fn hold_limits(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.limits_gate.clone().try_lock_owned().unwrap()
    }
    /// What the next reader of live text gets. Dropping the sender ends it.
    pub fn write_live(&self) -> tokio::sync::mpsc::Sender<crate::LiveText> {
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        self.state.lock().unwrap().live = Some(rx);
        tx
    }
    /// Count queries for usage limits.
    pub fn limit_queries(&self) -> usize {
        self.state.lock().unwrap().limit_queries
    }
    /// Count actual transport calls, useful for detecting accidental resends.
    pub fn sends(&self) -> usize {
        self.state.lock().unwrap().sends
    }
    /// Count actual history reads to test revision-based observation.
    pub fn reads(&self) -> usize {
        self.state.lock().unwrap().reads
    }
    fn cursor(&self, id: &str, epoch: u64, offset: usize) -> Cursor {
        if epoch == 0 {
            Cursor::new(format!("fake:{}:{id}:{offset}", self.kind)).expect("nonempty fake cursor")
        } else {
            Cursor::new(format!("fake:{}:{id}:e{epoch}:{offset}", self.kind))
                .expect("nonempty fake cursor")
        }
    }
}
#[async_trait::async_trait]
impl Backend for FakeBackend {
    fn kind(&self) -> &str {
        &self.kind
    }
    async fn live_text(
        &self,
        _session: &Session,
    ) -> Result<tokio::sync::mpsc::Receiver<crate::LiveText>> {
        let live = self.state.lock().unwrap().live.take();
        live.ok_or_else(|| Error::unavailable(&self.kind))
    }
    async fn skills(&self, session: &Session) -> Result<Vec<crate::NativeSkill>> {
        let mut state = self.state.lock().unwrap();
        state.skill_queries.push(session.cwd.clone());
        let skills = state.skills.clone();
        skills.ok_or_else(|| Error::unavailable(&self.kind))
    }
    fn reports_limits(&self) -> bool {
        self.state.lock().unwrap().limits.is_some()
    }
    async fn limits(&self) -> Result<crate::NativeLimits> {
        self.state.lock().unwrap().limit_queries += 1;
        drop(self.limits_gate.lock().await);
        let limits = self.state.lock().unwrap().limits.clone();
        limits.expect("an answer")
    }
    async fn info(&self) -> BackendInfo {
        let available = self.state.lock().unwrap().available;
        let status = if available {
            BackendStatus::available(&self.kind)
        } else {
            BackendStatus::unavailable(
                &self.kind,
                ErrorCode::BackendUnavailable,
                "Test backend is offline",
            )
        };
        let mut info = BackendInfo::new(status);
        for op in [
            "session/list",
            "session/get",
            "session/read",
            "message/send",
        ] {
            info.operations
                .insert(op.into(), OperationInfo::supported(Stability::Public));
        }
        info
    }
    async fn list(&self, input: &SessionListInput) -> Result<Vec<Session>> {
        let s = self.state.lock().unwrap();
        if !s.available {
            return Err(Error::unavailable(&self.kind));
        }
        Ok(s.sessions
            .values()
            .filter(|s| input.include_offline.unwrap_or(false) || s.state.status != Status::Offline)
            .filter(|s| input.cwd.as_ref().is_none_or(|p| s.cwd.as_ref() == Some(p)))
            .cloned()
            .collect())
    }
    async fn session(&self, id: &str) -> Result<Session> {
        let s = self.state.lock().unwrap();
        if !s.available {
            return Err(Error::unavailable(&self.kind));
        }
        s.sessions
            .get(id)
            .cloned()
            .ok_or_else(|| Error::new(ErrorCode::TargetNotFound, "Test session not found"))
    }
    async fn identity(&self) -> Result<Option<Session>> {
        let s = self.state.lock().unwrap();
        Ok(s.identity
            .as_ref()
            .and_then(|id| s.sessions.get(id))
            .cloned())
    }
    async fn position(&self, session: &Session) -> Result<Cursor> {
        let s = self.state.lock().unwrap();
        let epoch = s.history_epoch.get(&session.id).copied().unwrap_or(0);
        let offset = s.entries.get(&session.id).map_or(0, Vec::len);
        Ok(self.cursor(&session.id, epoch, offset))
    }
    async fn is_queued(&self, session: &Session, backend_message_id: &str) -> Result<Option<bool>> {
        let s = self.state.lock().unwrap();
        if !s.available {
            return Err(Error::unavailable(&self.kind));
        }
        Ok(s.queued
            .get(&session.id)
            .map(|ids| ids.iter().any(|id| id == backend_message_id)))
    }
    async fn continuation(&self, session_id: &str) -> Result<Option<Address>> {
        let s = self.state.lock().unwrap();
        Ok(s.continuations.get(session_id).cloned())
    }
    async fn history_revision(&self, session: &Session) -> Result<Option<String>> {
        let state = self.state.lock().unwrap();
        Ok(Some(format!(
            "{}:{}",
            state.entries.get(&session.id).map_or(0, Vec::len),
            serde_json::to_string(&state.completions.get(&session.id)).unwrap()
        )))
    }
    async fn usage(
        &self,
        session: &Session,
        since: Option<&Cursor>,
    ) -> Result<crate::usage::UsagePage> {
        let s = self.state.lock().unwrap();
        if !s.available {
            return Err(Error::unavailable(&self.kind));
        }
        let Some(all) = s.usage.get(&session.id) else {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "This fake session reports no token usage",
            ));
        };
        let prefix = format!("fake-usage:{}:{}:", self.kind, session.id);
        let start = match since {
            Some(cursor) => cursor
                .as_str()
                .strip_prefix(&prefix)
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| *n <= all.len())
                .ok_or_else(Error::cursor)?,
            None => 0,
        };
        let cursor = Cursor::new(format!("{prefix}{}", all.len())).expect("nonempty fake cursor");
        Ok(crate::usage::UsagePage::new(
            all[start..].to_vec(),
            cursor,
            false,
        ))
    }
    async fn read(&self, session: &Session, query: &ReadQuery) -> Result<ReadPage> {
        let mut s = self.state.lock().unwrap();
        s.reads += 1;
        if !s.available {
            return Err(Error::unavailable(&self.kind));
        }
        let epoch = s.history_epoch.get(&session.id).copied().unwrap_or(0);
        let all = s.entries.get(&session.id).map(Vec::as_slice).unwrap_or(&[]);
        let start = if let Some(cursor) = &query.since {
            let prefix = if epoch == 0 {
                format!("fake:{}:{}:", self.kind, session.id)
            } else {
                format!("fake:{}:{}:e{epoch}:", self.kind, session.id)
            };
            let offset = cursor
                .as_str()
                .strip_prefix(&prefix)
                .ok_or_else(Error::cursor)?
                .parse::<usize>()
                .map_err(|_| Error::cursor())?;
            if offset > all.len() {
                return Err(Error::cursor());
            }
            offset
        } else {
            0
        };
        let mut selected: Vec<_> = all
            .iter()
            .enumerate()
            .skip(start)
            .filter(|(_, record)| record.matches(query))
            .collect();
        if query.since.is_none()
            && let Some(last) = query.last
        {
            selected = selected.into_iter().rev().take(last).collect();
            selected.reverse();
        }
        let has_more = selected.len() > query.limit;
        selected.truncate(query.limit);
        let offset = if has_more {
            selected.last().map(|(i, _)| i + 1).unwrap_or(start)
        } else {
            all.len()
        };
        let mut page = ReadPage::new(
            selected
                .iter()
                .filter_map(|(_, record)| match record {
                    Record::Text(entry) => Some(entry.clone()),
                    _ => None,
                })
                .collect(),
            self.cursor(&session.id, epoch, offset),
            has_more,
        );
        page.activities = selected
            .iter()
            .filter_map(|(_, record)| match record {
                Record::Activity(activity) => Some(activity.clone()),
                _ => None,
            })
            .collect();
        if query.include_context {
            page.context = s.context.clone();
        }
        page.completion = s.completions.get(&session.id).cloned();
        if let Some(log) = s.completion_log.get(&session.id) {
            page.completions = log
                .iter()
                .filter(|(pos, _)| *pos >= start && *pos <= offset)
                .map(|(_, c)| c.clone())
                .collect();
        }
        Ok(page)
    }
    async fn deliver(
        &self,
        session: &Session,
        rendered: &str,
        _options: &DeliverOptions,
    ) -> Result<Delivered> {
        let mut s = self.state.lock().unwrap();
        if !s.available {
            return Err(Error::unavailable(&self.kind));
        }
        s.sends += 1;
        if let Some(error) = &s.delivery_error {
            return Err(error.clone());
        }
        let number = s.sends;
        let turn = format!("turn-{number}");
        if s.hide_delivery {
            return Ok(Delivered::new(Delivery::Accepted));
        }
        let (header, body) = envelope::parse(rendered);
        let mut input = Entry::new(
            format!("input-{number}"),
            session.address.clone(),
            Author::new(AuthorKind::Unknown, false),
            body,
        );
        input.role = Some(ConversationRole::User);
        input.envelope = header;
        input.turn_id = Some(turn.clone());
        s.entries
            .entry(session.id.clone())
            .or_default()
            .push(Record::Text(input));
        if let Some(reply) = s.reply.clone() {
            let mut entry = Entry::new(
                format!("reply-{number}"),
                session.address.clone(),
                Author::new(AuthorKind::Assistant, true),
                reply,
            );
            entry.role = Some(ConversationRole::Assistant);
            entry.phase = Some(Phase::Final);
            entry.turn_id = Some(turn.clone());
            s.entries
                .entry(session.id.clone())
                .or_default()
                .push(Record::Text(entry));
            let pos = s.entries.get(&session.id).map_or(0, Vec::len);
            let completion = TurnCompletion::new(Some(turn), Outcome::Completed, Some(now()));
            s.completions.insert(session.id.clone(), completion.clone());
            s.completion_log
                .entry(session.id.clone())
                .or_default()
                .push((pos, completion));
            if let Some(snapshot) = s.sessions.get_mut(&session.id) {
                snapshot.state = SessionState::new(Status::Idle);
            }
        } else if let Some(snapshot) = s.sessions.get_mut(&session.id) {
            snapshot.state = SessionState::new(Status::Busy);
        }
        let mut delivered = Delivered::new(Delivery::Queued);
        delivered.backend_message_id = Some(format!("fake-queue-{number}"));
        Ok(delivered)
    }
}

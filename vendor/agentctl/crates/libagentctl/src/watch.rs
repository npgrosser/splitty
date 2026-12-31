use crate::{AgentCtl, Error, ReadQuery, Result, TurnCompletion, WatchTrigger, millis, now};
use agentctl_protocol::*;
use futures_core::Stream;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    future::Future,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{sync::mpsc, time::Instant};

/// One item in an owned watch stream. A normal end is emitted exactly once.
#[derive(Debug, Clone)]
#[non_exhaustive]
// Almost every item is an event; keep it inline rather than adding an
// allocation to each event for the one final end marker.
#[allow(clippy::large_enum_variant)]
pub enum WatchItem {
    /// Initial snapshot or subsequent change.
    Event(Event),
    /// Watch timed out, was explicitly cancelled, or matched a one-shot filter.
    End(SessionWatchOutput),
}

type Pending = Pin<Box<dyn Future<Output = (WatchState, Option<Result<WatchItem>>)> + Send>>;

/// An owned asynchronous stream with no spawned background tasks.
///
/// Implements [`Stream`] and provides an inherent [`next`](Self::next) method.
/// Dropping a `next` future keeps its in-flight read inside the watch; dropping
/// the watch cancels it. No new work occurs while the stream is not polled.
pub struct Watch {
    state: Option<WatchState>,
    pending: Option<Pending>,
    started: Instant,
    ended: bool,
    cancelled: bool,
    delivered_checkpoint: Option<WatchCheckpoint>,
}
impl Watch {
    pub(crate) async fn create(ctl: AgentCtl, input: SessionWatchInput) -> Result<Self> {
        input.validate()?;
        let started = Instant::now();
        let mut selected = None;
        if let Some(selectors) = &input.sessions {
            let mut ids = HashSet::new();
            for selector in selectors {
                ids.insert(ctl.resolve(selector, true).await?.address);
            }
            selected = Some(ids);
        }
        let checkpoint = input.checkpoint.clone().unwrap_or_default();
        let mut triggers = Vec::new();
        for backend in &ctl.inner.backends {
            let kind = backend.kind();
            if input
                .backends
                .as_ref()
                .is_some_and(|v| !v.iter().any(|name| name == kind))
            {
                continue;
            }
            if selected
                .as_ref()
                .is_some_and(|addrs| !addrs.iter().any(|a| a.backend() == kind))
            {
                continue;
            }
            if let Some(rx) = backend.watch_triggers() {
                triggers.push((kind.to_owned(), rx));
            }
        }
        let mut state = WatchState {
            ctl,
            input,
            selected,
            triggers,
            sessions: BTreeMap::new(),
            backends: BTreeMap::new(),
            cursors: checkpoint.cursors,
            completions: checkpoint.completions,
            revisions: BTreeMap::new(),
            activity_seen: BTreeMap::new(),
            observed_states: BTreeMap::new(),
            problems: BTreeMap::new(),
            checkpoint_emitted: None,
            ready: false,
            matched: false,
            queue: VecDeque::new(),
            read_backlog: false,
            started,
            last_poll: started,
        };
        state.poll(true).await;
        Ok(Self {
            state: Some(state),
            pending: None,
            started,
            ended: false,
            cancelled: false,
            delivered_checkpoint: None,
        })
    }
    /// Await one event or the final output. Cancellation-safe with `select!`.
    pub async fn next(&mut self) -> Option<Result<WatchItem>> {
        std::future::poll_fn(|cx| Pin::new(&mut *self).poll_next(cx)).await
    }
    /// Cancel this stream. The next item is one `ended: cancelled` output.
    /// An in-flight native read is dropped immediately; no agent is stopped.
    pub fn cancel(&mut self) {
        self.pending = None;
        self.state = None;
        self.cancelled = true;
    }
    /// Last checkpoint delivered to the consumer. Never advances past buffered
    /// events. Request include_checkpoints to receive safe batch boundaries.
    pub fn checkpoint(&self) -> Option<&WatchCheckpoint> {
        self.delivered_checkpoint.as_ref()
    }
    fn delivered(&mut self, item: &Option<Result<WatchItem>>) {
        if let Some(Ok(WatchItem::Event(Event {
            kind: EventKind::WatchCheckpoint { checkpoint },
            ..
        }))) = item
        {
            self.delivered_checkpoint = Some(checkpoint.clone());
        }
    }
    #[cfg(test)]
    pub(crate) fn has_pending(&self) -> bool {
        self.pending.is_some()
            || self
                .state
                .as_ref()
                .is_some_and(|s| !s.queue.is_empty() || s.read_backlog)
    }
}
impl Stream for Watch {
    type Item = Result<WatchItem>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.ended {
            return Poll::Ready(None);
        }
        if self.cancelled {
            self.ended = true;
            return Poll::Ready(Some(Ok(WatchItem::End(SessionWatchOutput::new(
                WatchEnded::Cancelled,
                millis(self.started.elapsed()),
            )))));
        }
        if let Some(item) = self
            .state
            .as_mut()
            .and_then(|state| state.queue.pop_front())
        {
            let item = Some(item);
            self.delivered(&item);
            return Poll::Ready(item);
        }
        if self.pending.is_none() {
            let Some(mut state) = self.state.take() else {
                return Poll::Ready(None);
            };
            self.pending = Some(Box::pin(async move {
                let item = state.next().await;
                (state, item)
            }));
        }
        match self
            .pending
            .as_mut()
            .expect("pending watch read")
            .as_mut()
            .poll(cx)
        {
            Poll::Pending => Poll::Pending,
            Poll::Ready((state, item)) => {
                self.pending = None;
                self.state = Some(state);
                self.delivered(&item);
                if item
                    .as_ref()
                    .is_none_or(|item| matches!(item, Ok(WatchItem::End(_))))
                {
                    self.ended = true;
                }
                Poll::Ready(item)
            }
        }
    }
}

struct WatchState {
    ctl: AgentCtl,
    input: SessionWatchInput,
    selected: Option<HashSet<Address>>,
    triggers: Vec<(String, mpsc::Receiver<WatchTrigger>)>,
    sessions: BTreeMap<Address, Session>,
    backends: BTreeMap<String, BackendStatus>,
    cursors: BTreeMap<Address, Cursor>,
    completions: BTreeMap<Address, TurnCompletion>,
    revisions: BTreeMap<Address, String>,
    // Keep small fingerprints instead of retaining tool output for every
    // session (256 full 64-KiB details would cost 16 MiB per watched session).
    activity_seen: BTreeMap<Address, VecDeque<(String, [u8; 32])>>,
    observed_states: BTreeMap<Address, Status>,
    problems: BTreeMap<Address, BackendProblem>,
    checkpoint_emitted: Option<WatchCheckpoint>,
    ready: bool,
    matched: bool,
    queue: VecDeque<Result<WatchItem>>,
    read_backlog: bool,
    started: Instant,
    last_poll: Instant,
}
impl WatchState {
    fn wants(&self, kind: WatchEventType) -> bool {
        self.input
            .events
            .as_ref()
            .is_some_and(|events| events.contains(&kind))
    }
    fn reads_entries(&self) -> bool {
        self.input.include_entries.unwrap_or(false) || self.wants(WatchEventType::EntryAdded)
    }
    fn reads_activity(&self) -> bool {
        self.input.include_activity.unwrap_or(false) || self.wants(WatchEventType::ActivityAdded)
    }
    fn reads_completions(&self) -> bool {
        self.reads_entries()
            || self.input.include_completions.unwrap_or(false)
            || self.wants(WatchEventType::TurnCompleted)
            || self.input.outcomes.is_some()
    }
    fn emit(&mut self, kind: EventKind) {
        let event_type = match &kind {
            EventKind::SessionAdded { .. } => Some(WatchEventType::SessionAdded),
            EventKind::SessionChanged { .. } => Some(WatchEventType::SessionChanged),
            EventKind::SessionRemoved { .. } => Some(WatchEventType::SessionRemoved),
            EventKind::EntryAdded { .. } => Some(WatchEventType::EntryAdded),
            EventKind::ActivityAdded { .. } => Some(WatchEventType::ActivityAdded),
            EventKind::TurnCompleted { .. } => Some(WatchEventType::TurnCompleted),
            _ => None,
        };
        if let Some(event_type) = event_type {
            if self.matched
                || self
                    .input
                    .events
                    .as_ref()
                    .is_some_and(|types| !types.contains(&event_type))
            {
                return;
            }
            if let Some(outcomes) = &self.input.outcomes
                && !matches!(&kind, EventKind::TurnCompleted { outcome, .. } if outcomes.iter().any(|o| o.outcome() == *outcome))
            {
                return;
            }
            if let Some(statuses) = &self.input.statuses {
                let state = match &kind {
                    EventKind::SessionAdded { snapshot, .. }
                    | EventKind::SessionChanged { snapshot, .. } => snapshot.state.status,
                    EventKind::SessionRemoved { .. } => Status::Offline,
                    _ => kind
                        .session()
                        .and_then(|id| self.observed_states.get(id))
                        .copied()
                        .unwrap_or(Status::Unknown),
                };
                if !statuses.iter().any(|s| s.status() == state) {
                    return;
                }
            }
            if self.input.once.unwrap_or(false) {
                if !self.ready {
                    return;
                }
                self.matched = true;
            }
        }
        self.queue
            .push_back(Ok(WatchItem::Event(Event::new(now(), kind))));
    }
    async fn next(&mut self) -> Option<Result<WatchItem>> {
        loop {
            if let Some(item) = self.queue.pop_front() {
                return Some(item);
            }
            if self.matched {
                return Some(Ok(WatchItem::End(SessionWatchOutput::new(
                    WatchEnded::Matched,
                    millis(self.started.elapsed()),
                ))));
            }
            let timeout = self.input.timeout_ms.map(Duration::from_millis);
            if timeout.is_some_and(|d| self.started.elapsed() >= d) {
                return Some(Ok(WatchItem::End(SessionWatchOutput::new(
                    WatchEnded::Timeout,
                    millis(self.started.elapsed()),
                ))));
            }
            if self.read_backlog {
                self.poll(false).await;
                continue;
            }
            if self.wait_until_next_poll(timeout).await {
                self.poll(false).await;
            }
        }
    }
    fn trigger_relevant(&self, trigger: &WatchTrigger) -> bool {
        match trigger {
            WatchTrigger::SessionChanged(addr) => {
                self.selected.as_ref().is_none_or(|ids| ids.contains(addr))
            }
            _ => true,
        }
    }
    fn drain_triggers(&mut self, resynced: &mut Vec<(String, String)>, relevant: &mut bool) {
        let mut i = 0;
        while i < self.triggers.len() {
            let mut closed = false;
            loop {
                match self.triggers[i].1.try_recv() {
                    Ok(trigger) => {
                        if self.trigger_relevant(&trigger) {
                            *relevant = true;
                        }
                        if let WatchTrigger::Resynced { reason } = trigger {
                            let entry = (self.triggers[i].0.clone(), reason);
                            if !resynced.contains(&entry) {
                                resynced.push(entry);
                            }
                            *relevant = true;
                        }
                    }
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        closed = true;
                        break;
                    }
                }
            }
            if closed {
                self.triggers.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }
    async fn wait_until_next_poll(&mut self, timeout: Option<Duration>) -> bool {
        loop {
            if timeout.is_some_and(|d| self.started.elapsed() >= d) {
                return false;
            }
            let remaining_interval = self
                .ctl
                .inner
                .interval
                .saturating_sub(self.last_poll.elapsed());
            let delay = timeout
                .map(|d| remaining_interval.min(d.saturating_sub(self.started.elapsed())))
                .unwrap_or(remaining_interval);
            if self.triggers.is_empty() {
                tokio::time::sleep(delay).await;
                return !timeout.is_some_and(|d| self.started.elapsed() >= d);
            }
            enum Wake {
                Timer,
                Closed(usize),
                Trigger(String, WatchTrigger),
            }
            let sleep = tokio::time::sleep(delay);
            tokio::pin!(sleep);
            let wake = tokio::select! {
                _ = &mut sleep => Wake::Timer,
                (idx, backend, item) = recv_any_trigger(&mut self.triggers) => match item {
                    None => Wake::Closed(idx),
                    Some(trigger) => Wake::Trigger(backend, trigger),
                },
            };
            match wake {
                Wake::Timer => {
                    return !timeout.is_some_and(|d| self.started.elapsed() >= d);
                }
                Wake::Closed(idx) => {
                    self.triggers.swap_remove(idx);
                }
                Wake::Trigger(backend, trigger) => {
                    let mut resynced = Vec::new();
                    let mut relevant = self.trigger_relevant(&trigger);
                    if let WatchTrigger::Resynced { reason } = trigger {
                        resynced.push((backend, reason));
                        relevant = true;
                    }
                    if !relevant {
                        self.drain_triggers(&mut resynced, &mut relevant);
                        if !relevant {
                            continue;
                        }
                    }
                    let mut coalesce = Duration::from_millis(25);
                    if let Some(d) = timeout {
                        coalesce = coalesce.min(d.saturating_sub(self.started.elapsed()));
                    }
                    coalesce = coalesce.min(
                        self.ctl
                            .inner
                            .interval
                            .saturating_sub(self.last_poll.elapsed()),
                    );
                    if !coalesce.is_zero() {
                        tokio::time::sleep(coalesce).await;
                    }
                    self.drain_triggers(&mut resynced, &mut relevant);
                    for (backend, reason) in resynced {
                        self.revisions.retain(|addr, _| addr.backend() != backend);
                        self.emit(EventKind::WatchResynced { backend, reason });
                    }
                    return !timeout.is_some_and(|d| self.started.elapsed() >= d);
                }
            }
        }
    }
    async fn fetch_snapshot(&self, initial: bool) -> SessionListOutput {
        let direct_targets = self.selected.as_ref().filter(|selected| {
            !selected.is_empty()
                && selected.iter().all(|addr| {
                    self.ctl
                        .backend(addr.backend())
                        .is_ok_and(|b| b.supports_direct_lookup(addr.id()))
                })
        });
        let Some(selected) = direct_targets else {
            let mut input = SessionListInput::default();
            input.backends = self.input.backends.clone();
            input.cwd = self.input.cwd.clone();
            input.include_offline = self.input.include_offline;
            return self.ctl.snapshot(&input).await;
        };

        let mut grouped: BTreeMap<String, Vec<Address>> = BTreeMap::new();
        for addr in selected {
            if self
                .input
                .backends
                .as_ref()
                .is_some_and(|v| !v.iter().any(|name| name == addr.backend()))
            {
                continue;
            }
            grouped
                .entry(addr.backend().to_owned())
                .or_default()
                .push(addr.clone());
        }

        let include_offline = self.input.include_offline.unwrap_or(false);
        let cwd = self.input.cwd.clone();
        let mut tasks = tokio::task::JoinSet::new();
        for (backend_name, addrs) in grouped {
            let Ok(backend) = self.ctl.backend(&backend_name) else {
                continue;
            };
            let cached_status = self.backends.get(&backend_name).cloned();
            let was_available = cached_status.as_ref().is_some_and(|s| s.available);
            let cwd = cwd.clone();
            tasks.spawn(async move {
                let mut found_sessions = Vec::new();
                if initial {
                    let mut info = backend.info().await;
                    if info.status.available {
                        for addr in addrs {
                            match backend.session(addr.id()).await {
                                Ok(session) => {
                                    if session.address != addr {
                                        found_sessions.clear();
                                        info.status = BackendStatus::unavailable(
                                            &backend_name,
                                            ErrorCode::Incompatible,
                                            "Backend returned a different session identity",
                                        );
                                        break;
                                    }
                                    if (include_offline || session.state.status != Status::Offline)
                                        && cwd
                                            .as_ref()
                                            .is_none_or(|p| session.cwd.as_ref() == Some(p))
                                    {
                                        found_sessions.push(session);
                                    }
                                }
                                Err(e) if e.code() == ErrorCode::TargetNotFound => {}
                                Err(e) => {
                                    found_sessions.clear();
                                    info.status = BackendStatus::unavailable(
                                        &backend_name,
                                        e.code(),
                                        e.to_string(),
                                    );
                                    break;
                                }
                            }
                        }
                    }
                    return (found_sessions, info.status);
                }

                let mut failure: Option<Error> = None;
                for addr in addrs {
                    match backend.session(addr.id()).await {
                        Ok(session) => {
                            if session.address != addr {
                                found_sessions.clear();
                                failure = Some(Error::new(
                                    ErrorCode::Incompatible,
                                    "Backend returned a different session identity",
                                ));
                                break;
                            }
                            if (include_offline || session.state.status != Status::Offline)
                                && cwd.as_ref().is_none_or(|p| session.cwd.as_ref() == Some(p))
                            {
                                found_sessions.push(session);
                            }
                        }
                        Err(e) if e.code() == ErrorCode::TargetNotFound => {}
                        Err(e) => {
                            found_sessions.clear();
                            failure = Some(e);
                            break;
                        }
                    }
                }
                let status = if let Some(error) = failure {
                    let info = backend.info().await;
                    if !info.status.available {
                        info.status
                    } else {
                        BackendStatus::unavailable(&backend_name, error.code(), error.to_string())
                    }
                } else if let Some(status) = cached_status
                    && was_available
                {
                    status
                } else {
                    let info = backend.info().await;
                    if !info.status.available {
                        found_sessions.clear();
                    }
                    info.status
                };
                (found_sessions, status)
            });
        }

        let mut sessions = Vec::new();
        let mut statuses = Vec::new();
        while let Some(result) = tasks.join_next().await {
            if let Ok((found, status)) = result {
                sessions.extend(found);
                statuses.push(status);
            }
        }
        if let Some(requested) = &self.input.backends {
            for name in requested {
                if !statuses.iter().any(|s| s.backend == *name) {
                    if let Ok(backend) = self.ctl.backend(name) {
                        statuses.push(backend.info().await.status);
                    } else {
                        statuses.push(BackendStatus::unavailable(
                            name,
                            ErrorCode::BackendUnavailable,
                            "Backend is not configured",
                        ));
                    }
                }
            }
        }
        sessions.sort_by(|a, b| a.address.cmp(&b.address));
        statuses.sort_by(|a, b| a.backend.cmp(&b.backend));
        SessionListOutput::new(sessions, statuses)
    }
    async fn poll(&mut self, initial: bool) {
        self.read_backlog = false;
        let snapshot = self.fetch_snapshot(initial).await;
        let failed: HashSet<_> = snapshot
            .backends
            .iter()
            .filter(|b| !b.available)
            .map(|b| b.backend.clone())
            .collect();
        for status in snapshot.backends {
            if self.backends.get(&status.backend) != Some(&status) {
                self.emit(EventKind::BackendChanged {
                    backend_status: status.clone(),
                });
            }
            self.backends.insert(status.backend.clone(), status);
        }
        let mut next: BTreeMap<_, _> = snapshot
            .sessions
            .into_iter()
            .filter(|s| {
                self.selected
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&s.address))
            })
            .map(|s| (s.address.clone(), s))
            .collect();
        for (address, session) in &self.sessions {
            if failed.contains(&session.backend) {
                let mut retained = session.clone();
                retained.state.stale = Some(true);
                next.insert(address.clone(), retained);
            }
        }
        self.observed_states = next
            .iter()
            .map(|(id, s)| (id.clone(), s.state.status))
            .collect();
        let removed: Vec<_> = self
            .sessions
            .keys()
            .filter(|id| !next.contains_key(*id))
            .cloned()
            .collect();
        for address in removed {
            self.emit(EventKind::SessionRemoved {
                session: address.clone(),
            });
            self.cursors.remove(&address);
            self.completions.remove(&address);
            self.revisions.remove(&address);
            self.activity_seen.remove(&address);
            self.problems.remove(&address);
        }
        for (address, session) in &next {
            let previous = self.sessions.get(address);
            let fresh = previous.is_none();
            if fresh {
                self.emit(EventKind::SessionAdded {
                    session: address.clone(),
                    snapshot: session.clone(),
                });
            } else if let Some(previous) = previous {
                let changed = changed_fields(previous, session);
                if !changed.is_empty() {
                    self.emit(EventKind::SessionChanged {
                        session: address.clone(),
                        snapshot: session.clone(),
                        changed,
                    });
                }
            }
        }
        if initial {
            self.emit(EventKind::WatchReady);
            self.ready = true;
        }
        for (address, session) in &next {
            if !(self.reads_entries()
                || self.reads_activity()
                || self.reads_completions()
                || self.input.include_checkpoints.unwrap_or(false)
                || self.input.checkpoint.is_some())
                || !session.can_read
                || failed.contains(&session.backend)
            {
                continue;
            }
            let backend = match self.ctl.backend(&session.backend) {
                Ok(b) => b,
                Err(e) => {
                    self.read_failure(session, e);
                    continue;
                }
            };
            let revision = match backend.history_revision(session).await {
                Ok(revision) => revision,
                Err(error) => {
                    self.read_failure(session, error);
                    continue;
                }
            };
            if !initial
                && revision
                    .as_ref()
                    .is_some_and(|r| self.revisions.get(address) == Some(r))
            {
                continue;
            }
            if !self.cursors.contains_key(address) {
                match backend.position(session).await {
                    Ok(cursor) => {
                        let query = ReadQuery {
                            since: Some(cursor.clone()),
                            limit: 1000,
                            ..ReadQuery::default()
                        };
                        match backend.read(session, &query).await {
                            Ok(page) => {
                                if let Some(completion) =
                                    page.completions.into_iter().last().or(page.completion)
                                {
                                    self.completions.insert(address.clone(), completion);
                                }
                            }
                            Err(e) => {
                                self.read_failure(session, e);
                                continue;
                            }
                        }
                        self.cursors.insert(address.clone(), cursor);
                        // Keep the pre-read revision: a concurrent append must
                        // still be observed on the next pass.
                        if let Some(revision) = revision {
                            self.revisions.insert(address.clone(), revision);
                        }
                    }
                    Err(e) => self.read_failure(session, e),
                }
                continue;
            }
            // Bound queued history to one page per session per poll. A slow
            // embedding host controls progress by polling the stream.
            {
                let old_cursor = self.cursors.get(address).cloned();
                let query = ReadQuery {
                    since: old_cursor.clone(),
                    limit: 1000,
                    include_activity: self.reads_activity(),
                    ..ReadQuery::default()
                };
                let page = match backend.read(session, &query).await {
                    Ok(p) => p,
                    Err(e) => {
                        self.read_failure(session, e);
                        continue;
                    }
                };
                if page.has_more && old_cursor.as_ref() == Some(&page.cursor) {
                    self.read_failure(session, Error::cursor());
                    continue;
                }
                self.cursors.insert(address.clone(), page.cursor);
                self.problems.remove(address);
                for entry in page.entries {
                    if let Some(envelope) = &entry.envelope
                        && !self.matched
                        && self.input.events.is_none()
                        && self.input.outcomes.is_none()
                        && self.input.statuses.is_none()
                    {
                        self.emit(EventKind::MessageDelivered {
                            session: address.clone(),
                            message_id: envelope.id.clone(),
                        });
                    }
                    if self.reads_entries()
                        && self
                            .input
                            .authors
                            .as_ref()
                            .is_none_or(|authors| authors.contains(&entry.author.kind))
                    {
                        self.emit(EventKind::EntryAdded {
                            session: address.clone(),
                            entry,
                        });
                    }
                }
                for activity in page.activities {
                    let fingerprint: [u8; 32] = Sha256::digest(
                        serde_json::to_vec(&activity).expect("serializable activity"),
                    )
                    .into();
                    let seen = self.activity_seen.entry(address.clone()).or_default();
                    if seen
                        .iter()
                        .any(|(id, digest)| id == &activity.id && digest == &fingerprint)
                    {
                        continue;
                    }
                    seen.retain(|(id, _)| id != &activity.id);
                    seen.push_back((activity.id.clone(), fingerprint));
                    while seen.len() > 256 {
                        seen.pop_front();
                    }
                    self.emit(EventKind::ActivityAdded {
                        session: address.clone(),
                        activity,
                    });
                }
                if !page.completions.is_empty() {
                    let start_idx = self
                        .completions
                        .get(address)
                        .and_then(|last| page.completions.iter().rposition(|c| c == last))
                        .map_or(0, |idx| idx + 1);
                    for completion in &page.completions[start_idx..] {
                        if self.completions.get(address) != Some(completion) {
                            if self.reads_completions() {
                                self.emit(EventKind::TurnCompleted {
                                    session: address.clone(),
                                    outcome: completion.outcome,
                                    turn_id: completion.turn_id.clone(),
                                });
                            }
                            self.completions.insert(address.clone(), completion.clone());
                        }
                    }
                } else if !page.has_more
                    && let Some(completion) = page.completion
                    && self.completions.get(address) != Some(&completion)
                {
                    if self.reads_completions() {
                        self.emit(EventKind::TurnCompleted {
                            session: address.clone(),
                            outcome: completion.outcome,
                            turn_id: completion.turn_id.clone(),
                        });
                    }
                    self.completions.insert(address.clone(), completion);
                }
                if !page.has_more {
                    if let Some(revision) = revision {
                        self.revisions.insert(address.clone(), revision);
                    }
                } else {
                    self.revisions.remove(address);
                    self.read_backlog = true;
                }
            }
        }
        self.sessions = next;
        self.last_poll = Instant::now();
        if self.input.include_checkpoints.unwrap_or(false) && !self.matched {
            // This event follows every data event in this batch. Persisting it
            // acknowledges only already-consumed output, including filters.
            let mut checkpoint = WatchCheckpoint::default();
            checkpoint.cursors = self.cursors.clone();
            checkpoint.completions = self.completions.clone();
            if self.checkpoint_emitted.as_ref() != Some(&checkpoint) {
                self.checkpoint_emitted = Some(checkpoint.clone());
                self.emit(EventKind::WatchCheckpoint { checkpoint });
            }
        }
    }
    fn read_failure(&mut self, session: &Session, error: Error) {
        let problem = BackendProblem::new(error.code(), error.to_string());
        if self.problems.get(&session.address) != Some(&problem) {
            self.emit(EventKind::SessionProblem {
                session: session.address.clone(),
                problem: problem.clone(),
            });
            self.problems.insert(session.address.clone(), problem);
        }
        self.revisions.remove(&session.address);
        // A broken transcript/cursor belongs to this session. Discovery remains
        // authoritative for backend availability; do not oscillate the entire
        // backend between available and unavailable on every poll.
    }
}
async fn recv_any_trigger(
    triggers: &mut [(String, mpsc::Receiver<WatchTrigger>)],
) -> (usize, String, Option<WatchTrigger>) {
    std::future::poll_fn(|cx| {
        for (idx, (backend, rx)) in triggers.iter_mut().enumerate() {
            if let Poll::Ready(item) = rx.poll_recv(cx) {
                return Poll::Ready((idx, backend.clone(), item));
            }
        }
        Poll::Pending
    })
    .await
}

fn state_changed(a: &SessionState, b: &SessionState) -> bool {
    a.status != b.status
        || a.waiting_for != b.waiting_for
        || a.raw != b.raw
        || a.source != b.source
        || a.detail != b.detail
        || a.stale != b.stale
}

fn changed_fields(a: &Session, b: &Session) -> Vec<SessionField> {
    let mut out = vec![];
    if state_changed(&a.state, &b.state) || a.last_completion != b.last_completion {
        out.push(SessionField::State);
    }
    if a.name != b.name {
        out.push(SessionField::Name);
    }
    if a.parent != b.parent {
        out.push(SessionField::Parent);
    }
    if a.agent_name != b.agent_name {
        out.push(SessionField::AgentName);
    }
    if a.agent_role != b.agent_role {
        out.push(SessionField::AgentRole);
    }
    if a.cwd != b.cwd {
        out.push(SessionField::Cwd);
    }
    if a.pid != b.pid {
        out.push(SessionField::Pid);
    }
    if a.can_receive != b.can_receive {
        out.push(SessionField::CanReceive);
    }
    if a.can_read != b.can_read {
        out.push(SessionField::CanRead);
    }
    if a.receive_mode != b.receive_mode {
        out.push(SessionField::ReceiveMode);
    }
    if a.continued_in != b.continued_in {
        out.push(SessionField::ContinuedIn);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Backend, DeliverOptions, Delivered, ReadPage, Sender, backends::fake::FakeBackend,
    };
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    const UUID_1: &str = "a08d586d-bfda-57f4-b650-d812b66cf95f";
    const UUID_2: &str = "a08d586d-0000-7000-8000-000000000002";

    #[derive(Clone)]
    struct TriggerBackend {
        inner: FakeBackend,
        rx: Arc<Mutex<Option<mpsc::Receiver<WatchTrigger>>>>,
        list_calls: Arc<AtomicUsize>,
        session_calls: Arc<AtomicUsize>,
    }
    impl TriggerBackend {
        fn new(kind: &str) -> (Self, mpsc::Sender<WatchTrigger>) {
            let (tx, rx) = mpsc::channel(64);
            (
                Self {
                    inner: FakeBackend::new(kind),
                    rx: Arc::new(Mutex::new(Some(rx))),
                    list_calls: Arc::new(AtomicUsize::new(0)),
                    session_calls: Arc::new(AtomicUsize::new(0)),
                },
                tx,
            )
        }
    }
    #[async_trait::async_trait]
    impl Backend for TriggerBackend {
        fn kind(&self) -> &str {
            self.inner.kind()
        }
        async fn info(&self) -> BackendInfo {
            self.inner.info().await
        }
        async fn list(&self, input: &SessionListInput) -> Result<Vec<Session>> {
            self.list_calls.fetch_add(1, Ordering::SeqCst);
            self.inner.list(input).await
        }
        async fn session(&self, id: &str) -> Result<Session> {
            self.session_calls.fetch_add(1, Ordering::SeqCst);
            self.inner.session(id).await
        }
        async fn deliver(
            &self,
            session: &Session,
            rendered: &str,
            options: &DeliverOptions,
        ) -> Result<Delivered> {
            self.inner.deliver(session, rendered, options).await
        }
        async fn position(&self, session: &Session) -> Result<Cursor> {
            self.inner.position(session).await
        }
        async fn read(&self, session: &Session, query: &ReadQuery) -> Result<ReadPage> {
            self.inner.read(session, query).await
        }
        async fn history_revision(&self, session: &Session) -> Result<Option<String>> {
            self.inner.history_revision(session).await
        }
        fn watch_triggers(&self) -> Option<mpsc::Receiver<WatchTrigger>> {
            self.rx.lock().unwrap().take()
        }
    }

    fn make_session(backend: &str, id: &str, status: Status) -> Session {
        let mut s = Session::new(
            Address::new(backend, id).unwrap(),
            SessionState::new(status),
        );
        s.can_read = true;
        s.can_receive = true;
        s
    }

    async fn drain_initial(watch: &mut Watch) {
        while let Some(item) = watch.next().await {
            if let WatchItem::Event(event) = item.unwrap()
                && event.r#type() == "watch.ready"
            {
                break;
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn push_trigger_wakes_fast_coalesces_bursts_and_emits_resynced() {
        let (backend, tx) = TriggerBackend::new("push");
        let mut s = make_session("push", UUID_1, Status::Idle);
        backend.inner.upsert(s.clone());
        let ctl = AgentCtl::builder()
            .backend(backend.clone())
            .sender(Sender::External)
            .poll_interval(Duration::from_secs(60))
            .build()
            .unwrap();
        let mut watch = ctl
            .watch(SessionWatchInput::default().include_entries(true))
            .await
            .unwrap();
        drain_initial(&mut watch).await;
        let lists_after_init = backend.list_calls.load(Ordering::SeqCst);

        // Send a burst of 10 triggers after a state change; watch must wake well
        // under the 60s poll interval and coalesce into a single poll.
        s.state.status = Status::Busy;
        backend.inner.upsert(s.clone());
        let before = Instant::now();
        for _ in 0..10 {
            tx.send(WatchTrigger::DiscoveryChanged).await.unwrap();
        }
        let WatchItem::Event(event) = watch.next().await.unwrap().unwrap() else {
            panic!("expected session.changed");
        };
        assert!(matches!(
            event.kind,
            EventKind::SessionChanged { ref changed, .. } if changed == &[SessionField::State]
        ));
        assert!(
            before.elapsed() < Duration::from_secs(1),
            "push trigger must wake far faster than 60s poll interval (elapsed: {:?})",
            before.elapsed()
        );
        assert_eq!(
            backend.list_calls.load(Ordering::SeqCst),
            lists_after_init + 1,
            "burst triggers must coalesce into one poll"
        );

        // Resynced trigger emits WatchResynced and forces a reconcile poll.
        backend.inner.push(Entry::new(
            "e1",
            s.address.clone(),
            Author::new(AuthorKind::Assistant, true),
            "after resync",
        ));
        tx.send(WatchTrigger::Resynced {
            reason: "overflow".into(),
        })
        .await
        .unwrap();
        let WatchItem::Event(resync) = watch.next().await.unwrap().unwrap() else {
            panic!("expected watch.resynced");
        };
        assert_eq!(
            resync.kind,
            EventKind::WatchResynced {
                backend: "push".into(),
                reason: "overflow".into(),
            }
        );
        let WatchItem::Event(entry_ev) = watch.next().await.unwrap().unwrap() else {
            panic!("expected entry.added");
        };
        assert!(matches!(
            entry_ev.kind,
            EventKind::EntryAdded { ref entry, .. } if entry.id == "e1"
        ));

        // Dropping the watch drops trigger receivers so adapter tasks shut down.
        drop(watch);
        assert!(tx.is_closed());
    }

    #[tokio::test(start_paused = true)]
    async fn closed_trigger_channel_falls_back_to_reconciliation_without_spinning() {
        let (backend, tx) = TriggerBackend::new("push");
        let mut s = make_session("push", UUID_1, Status::Idle);
        backend.inner.upsert(s.clone());
        let ctl = AgentCtl::builder()
            .backend(backend.clone())
            .sender(Sender::External)
            .poll_interval(Duration::from_millis(50))
            .build()
            .unwrap();
        let mut watch = ctl.watch(SessionWatchInput::default()).await.unwrap();
        drain_initial(&mut watch).await;
        drop(tx);
        s.state.status = Status::Busy;
        backend.inner.upsert(s);
        let WatchItem::Event(event) = watch.next().await.unwrap().unwrap() else {
            panic!("expected session.changed");
        };
        assert_eq!(event.r#type(), "session.changed");
    }

    #[tokio::test(start_paused = true)]
    async fn read_backlog_drains_multiple_pages_without_sleeping_poll_interval() {
        let fake = FakeBackend::new("fake");
        let s = make_session("fake", UUID_1, Status::Idle);
        fake.upsert(s.clone());
        let ctl = AgentCtl::builder()
            .backend(fake.clone())
            .sender(Sender::External)
            .poll_interval(Duration::from_secs(60))
            .build()
            .unwrap();
        let mut watch = ctl
            .watch(SessionWatchInput::default().include_entries(true))
            .await
            .unwrap();
        drain_initial(&mut watch).await;
        for i in 0..2500 {
            fake.push(Entry::new(
                format!("e-{i}"),
                s.address.clone(),
                Author::new(AuthorKind::Assistant, true),
                "text",
            ));
        }
        // First page arrives on the first 60s poll.
        let first = watch.next().await.unwrap().unwrap();
        assert!(matches!(first, WatchItem::Event(e) if e.r#type() == "entry.added"));
        // Remaining 2499 entries span two additional pages and must drain immediately.
        let after_first_page_start = Instant::now();
        for i in 1..2500 {
            let WatchItem::Event(event) = watch.next().await.unwrap().unwrap() else {
                panic!("expected entry-{i}");
            };
            let EventKind::EntryAdded { entry, .. } = event.kind else {
                panic!("expected entry.added");
            };
            assert_eq!(entry.id, format!("e-{i}"));
        }
        assert!(
            after_first_page_start.elapsed() < Duration::from_secs(1),
            "backlog pages must drain immediately without sleeping 60s (elapsed: {:?})",
            after_first_page_start.elapsed()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn backend_outage_marks_retained_session_stale_and_clears_on_recovery() {
        let fake = FakeBackend::new("fake");
        let s = make_session("fake", UUID_1, Status::Busy);
        fake.upsert(s.clone());
        let ctl = AgentCtl::builder()
            .backend(fake.clone())
            .sender(Sender::External)
            .poll_interval(Duration::from_millis(10))
            .build()
            .unwrap();
        let mut watch = ctl.watch(SessionWatchInput::default()).await.unwrap();
        drain_initial(&mut watch).await;

        fake.set_available(false);
        let WatchItem::Event(e1) = watch.next().await.unwrap().unwrap() else {
            panic!();
        };
        assert!(matches!(
            e1.kind,
            EventKind::BackendChanged { ref backend_status } if !backend_status.available
        ));
        let WatchItem::Event(e2) = watch.next().await.unwrap().unwrap() else {
            panic!();
        };
        assert!(matches!(
            e2.kind,
            EventKind::SessionChanged { ref snapshot, ref changed, .. }
                if changed == &[SessionField::State] && snapshot.state.stale == Some(true)
        ));

        // Staying unavailable must not re-emit duplicate stale SessionChanged events.
        assert!(
            tokio::time::timeout(Duration::from_millis(35), watch.next())
                .await
                .is_err()
        );

        // Recovery clears stale back to None and emits SessionChanged once.
        fake.set_available(true);
        let WatchItem::Event(e3) = watch.next().await.unwrap().unwrap() else {
            panic!();
        };
        assert!(matches!(
            e3.kind,
            EventKind::BackendChanged { ref backend_status } if backend_status.available
        ));
        let WatchItem::Event(e4) = watch.next().await.unwrap().unwrap() else {
            panic!();
        };
        assert!(matches!(
            e4.kind,
            EventKind::SessionChanged { ref snapshot, ref changed, .. }
                if changed == &[SessionField::State] && snapshot.state.stale.is_none()
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn state_updated_at_alone_does_not_spam_session_changed() {
        let fake = FakeBackend::new("fake");
        let mut s = make_session("fake", UUID_1, Status::Idle);
        s.state.updated_at = Some("2026-01-01T00:00:00Z".into());
        fake.upsert(s.clone());
        let ctl = AgentCtl::builder()
            .backend(fake.clone())
            .sender(Sender::External)
            .poll_interval(Duration::from_millis(10))
            .build()
            .unwrap();
        let mut watch = ctl.watch(SessionWatchInput::default()).await.unwrap();
        drain_initial(&mut watch).await;

        s.state.updated_at = Some("2026-01-01T00:00:05Z".into());
        fake.upsert(s.clone());
        assert!(
            tokio::time::timeout(Duration::from_millis(40), watch.next())
                .await
                .is_err(),
            "state.updated_at alone must not trigger session.changed"
        );

        // A whole subagent run can pass between two idle snapshots.
        for at in ["2026-01-01T00:00:06Z", "2026-01-01T00:00:07Z"] {
            s.last_completion = Some(Completion::new(None, Outcome::Completed, Some(at.into())));
            fake.upsert(s.clone());
            let next = tokio::time::timeout(Duration::from_millis(40), watch.next()).await;
            assert!(matches!(
                next.unwrap().unwrap().unwrap(),
                WatchItem::Event(event) if matches!(event.kind,
                    EventKind::SessionChanged { ref changed, .. } if changed == &[SessionField::State])
            ));
        }

        s.receive_mode = Some(ReceiveMode::Queue);
        s.continued_in = Some(Address::new("fake", UUID_2).unwrap());
        fake.upsert(s);
        let WatchItem::Event(event) = watch.next().await.unwrap().unwrap() else {
            panic!();
        };
        assert!(matches!(
            event.kind,
            EventKind::SessionChanged { ref changed, .. }
                if changed == &[SessionField::ReceiveMode, SessionField::ContinuedIn]
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn message_delivered_and_multiple_completions_between_polls_are_emitted() {
        let fake = FakeBackend::new("fake");
        let s = make_session("fake", UUID_1, Status::Idle);
        fake.upsert(s.clone());
        let ctl = AgentCtl::builder()
            .backend(fake.clone())
            .sender(Sender::External)
            .poll_interval(Duration::from_millis(10))
            .build()
            .unwrap();
        let mut watch = ctl
            .watch(SessionWatchInput::default().include_entries(true))
            .await
            .unwrap();
        drain_initial(&mut watch).await;

        let msg_id = "019a5f00-1111-7222-8333-444455556666";
        let mut entry = Entry::new(
            "u-1",
            s.address.clone(),
            Author::new(AuthorKind::Unknown, false),
            "hello",
        );
        entry.envelope = Some(Envelope::new(msg_id, "external"));
        fake.push(entry);
        fake.complete(
            &s.id,
            TurnCompletion::new(Some("t-1".into()), Outcome::Completed, None),
        );
        fake.complete(
            &s.id,
            TurnCompletion::new(Some("t-2".into()), Outcome::Failed, None),
        );

        let WatchItem::Event(e1) = watch.next().await.unwrap().unwrap() else {
            panic!();
        };
        assert_eq!(
            e1.kind,
            EventKind::MessageDelivered {
                session: s.address.clone(),
                message_id: msg_id.into(),
            }
        );
        let WatchItem::Event(e2) = watch.next().await.unwrap().unwrap() else {
            panic!();
        };
        assert!(matches!(e2.kind, EventKind::EntryAdded { .. }));
        let WatchItem::Event(e3) = watch.next().await.unwrap().unwrap() else {
            panic!();
        };
        assert_eq!(
            e3.kind,
            EventKind::TurnCompleted {
                session: s.address.clone(),
                outcome: Outcome::Completed,
                turn_id: Some("t-1".into()),
            }
        );
        let WatchItem::Event(e4) = watch.next().await.unwrap().unwrap() else {
            panic!();
        };
        assert_eq!(
            e4.kind,
            EventKind::TurnCompleted {
                session: s.address.clone(),
                outcome: Outcome::Failed,
                turn_id: Some("t-2".into()),
            }
        );
        // No duplicates on subsequent polls.
        assert!(
            tokio::time::timeout(Duration::from_millis(30), watch.next())
                .await
                .is_err()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn sessions_filtered_watch_uses_direct_lookup_without_listing() {
        let (backend, _tx) = TriggerBackend::new("push");
        let mut s = make_session("push", UUID_1, Status::Idle);
        backend.inner.upsert(s.clone());
        let ctl = AgentCtl::builder()
            .backend(backend.clone())
            .sender(Sender::External)
            .poll_interval(Duration::from_millis(10))
            .build()
            .unwrap();
        let mut input = SessionWatchInput::default();
        input.sessions = Some(vec![s.address.to_string()]);
        let mut watch = ctl.watch(input).await.unwrap();
        drain_initial(&mut watch).await;
        assert_eq!(backend.list_calls.load(Ordering::SeqCst), 0);
        assert!(backend.session_calls.load(Ordering::SeqCst) >= 1);

        s.state.status = Status::Busy;
        backend.inner.upsert(s.clone());
        let WatchItem::Event(e1) = watch.next().await.unwrap().unwrap() else {
            panic!();
        };
        assert_eq!(e1.r#type(), "session.changed");
        assert_eq!(backend.list_calls.load(Ordering::SeqCst), 0);

        backend.inner.remove(&s.id);
        let WatchItem::Event(e2) = watch.next().await.unwrap().unwrap() else {
            panic!();
        };
        assert_eq!(e2.r#type(), "session.removed");
        assert_eq!(backend.list_calls.load(Ordering::SeqCst), 0);
    }
}

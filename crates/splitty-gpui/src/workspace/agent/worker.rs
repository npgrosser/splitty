//! Shared local watches for status and chat, with bounded subscriptions.
//! No terminal commands, hooks or approval handling cross this boundary.
use agentctl_protocol::*;
use libagentctl::{process, AgentCtl, Backend, ReadQuery, Sender, WatchItem};
#[cfg(not(test))]
use libagentctl::{AgyBackend, ClaudeBackend, CodexBackend, OpenCodeBackend};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot, watch};

mod index;
mod receipts;
pub(super) use index::{Index, Query, Row, Tab};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    pid: u32,
    start: u64,
}

async fn ancestry(pid: u32) -> Vec<Identity> {
    process::inspect(pid)
        .await
        .ok()
        .flatten()
        .map(|tree| {
            tree.chain
                .into_iter()
                .map(|p| Identity {
                    pid: p.pid,
                    start: p.start_ticks,
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workspace) struct Target {
    pub address: Address,
    process: Option<Identity>,
}
impl Target {
    pub fn manual(address: Address) -> Self {
        Self {
            address,
            process: None,
        }
    }
    pub fn automatic(&self) -> bool {
        self.process.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct DeliveryRow {
    pub label: String,
    matched: Option<String>,
}

#[derive(Default, Clone, PartialEq)]
pub(super) struct Frame {
    pub sessions: Vec<Session>,
    pub target: Option<Target>,
    pub entries: Vec<Entry>,
    pub tools: Vec<Activity>,
    pub usage: Option<String>,
    pub delivery: Vec<DeliveryRow>,
    pub problem: Option<&'static str>,
    pub ready: bool,
}

impl Frame {
    pub fn sent_here(&self, entry: &Entry) -> bool {
        self.delivery
            .iter()
            .any(|r| r.matched.as_deref() == Some(&entry.id))
    }
    pub fn selected(&self) -> Option<&Session> {
        let addr = &self.target.as_ref()?.address;
        self.sessions.iter().find(|s| s.address == *addr)
    }
}

pub(in crate::workspace) enum Request {
    Choose(Option<Address>),
    Details(bool),
    Suspend(oneshot::Receiver<()>),
    Send(Target, String, oneshot::Sender<Result<(), &'static str>>),
}

struct Client {
    shell: Option<u32>,
    requests: mpsc::Receiver<Request>,
    frames: watch::Sender<Arc<Frame>>,
}

enum Subscriber {
    Panel(Client),
    Index(watch::Receiver<Query>, watch::Sender<Arc<Index>>),
}
pub(super) struct Hub(mpsc::Sender<Subscriber>);

struct Host {
    ctl: AgentCtl,
    adapters: Vec<Arc<dyn Backend>>,
    store: receipts::Store,
    stream: tokio::sync::Mutex<Option<watch::Sender<Catalog>>>,
    status: tokio::sync::Mutex<Option<watch::Sender<Catalog>>>,
}
impl Host {
    fn new(adapters: Vec<Arc<dyn Backend>>, store: receipts::Store) -> libagentctl::Result<Self> {
        let mut builder = AgentCtl::builder().sender(Sender::External);
        for adapter in &adapters {
            builder = builder.shared_backend(adapter.clone());
        }
        Ok(Self {
            ctl: builder.build()?,
            adapters,
            store,
            stream: Default::default(),
            status: Default::default(),
        })
    }
    async fn subscribe(&self, history: bool) -> watch::Receiver<Catalog> {
        let mut stream = if history { &self.stream } else { &self.status }
            .lock()
            .await;
        if let Some(active) = stream.as_ref().filter(|s| s.receiver_count() > 0) {
            return active.subscribe();
        }
        let (catalog, events) = watch::channel(Catalog::default());
        tokio::spawn(observe(self.ctl.clone(), catalog.clone(), history));
        *stream = Some(catalog);
        events
    }

    fn adapter(&self, backend: &str) -> Option<&dyn Backend> {
        self.adapters
            .iter()
            .find(|a| a.kind() == backend)
            .map(Arc::as_ref)
    }
}
impl Hub {
    pub fn start() -> Self {
        let (tx, mut rx) = mpsc::channel::<Subscriber>(16);
        let _ = std::thread::Builder::new()
            .name("agent-view".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(async move {
                    #[cfg(not(test))]
                    let adapters: Vec<Arc<dyn Backend>> = vec![
                        Arc::new(ClaudeBackend::new(Default::default())),
                        Arc::new(CodexBackend::new(Default::default())),
                        Arc::new(AgyBackend::new(Default::default())),
                        Arc::new(OpenCodeBackend::new(Default::default())),
                    ];
                    #[cfg(test)]
                    let adapters: Vec<Arc<dyn Backend>> = vec![Arc::new(
                        libagentctl::backends::fake::FakeBackend::new("fake"),
                    )];
                    let Ok(host) = Host::new(adapters, receipts::Store::local()) else {
                        return;
                    };
                    let host = Arc::new(host);
                    while let Some(client) = rx.recv().await {
                        match client {
                            Subscriber::Panel(client) => {
                                let events = host.subscribe(true).await;
                                tokio::spawn(panel(client, host.clone(), events));
                            }
                            Subscriber::Index(query, results) => {
                                tokio::spawn(index::run(query, results, host.clone()));
                            }
                        }
                    }
                });
            });
        Self(tx)
    }

    pub fn index(&self, query: Query) -> (watch::Sender<Query>, watch::Receiver<Arc<Index>>) {
        let (tx, requests) = watch::channel(query);
        let (results, rx) = watch::channel(Arc::default());
        let _ = self.0.try_send(Subscriber::Index(requests, results));
        (tx, rx)
    }

    pub fn connect(
        &self,
        shell: Option<u32>,
    ) -> (mpsc::Sender<Request>, watch::Receiver<Arc<Frame>>) {
        let (tx, requests) = mpsc::channel(4);
        let (frames, rx) = watch::channel(Arc::default());
        let _ = self.0.try_send(Subscriber::Panel(Client {
            shell,
            requests,
            frames,
        }));
        (tx, rx)
    }
}

#[derive(Default, Clone)]
struct Catalog {
    sessions: BTreeMap<Address, Session>,
    ready: bool,
    failed: bool,
}

impl Catalog {
    fn apply(&mut self, kind: EventKind) -> bool {
        match kind {
            EventKind::SessionAdded { session, snapshot }
            | EventKind::SessionChanged {
                session, snapshot, ..
            } => {
                self.sessions.insert(session, snapshot);
            }
            EventKind::SessionRemoved { session } => {
                self.sessions.remove(&session);
            }
            EventKind::BackendChanged { backend_status } if !backend_status.available => {
                for s in self
                    .sessions
                    .values_mut()
                    .filter(|s| s.backend == backend_status.backend)
                {
                    s.state.stale = Some(true);
                }
            }
            EventKind::WatchReady => self.ready = true,
            EventKind::EntryAdded { .. }
            | EventKind::ActivityAdded { .. }
            | EventKind::WatchResynced { .. }
            | EventKind::TurnCompleted { .. } => {}
            _ => return false,
        }
        self.ready
    }
}

async fn observe(ctl: AgentCtl, catalog: watch::Sender<Catalog>, history: bool) {
    loop {
        let mut input = SessionWatchInput::default().include_entries(history);
        input.include_activity = Some(history);
        if let Ok(mut stream) = ctl.watch(input).await {
            loop {
                tokio::select! {
                    _=catalog.closed()=>return,
                    item=stream.next()=> match item {
                        Some(Ok(WatchItem::Event(event)))=>{catalog.send_if_modified(|c|c.apply(event.kind));}
                        _=>break,
                    }
                }
            }
        }
        catalog.send_replace(Catalog {
            failed: true,
            ..Catalog::default()
        });
        tokio::select! {
            _=catalog.closed()=>return,
            _=tokio::time::sleep(Duration::from_secs(3))=>{catalog.send_replace(Catalog::default());}
        }
    }
}

fn root(s: &Session) -> bool {
    s.parent.is_none()
        && s.state.status != Status::Offline
        && s.state.stale != Some(true)
        && s.ext.get("kind").and_then(|v| v.as_str()) != Some("background")
}

pub(super) fn mode(s: &Session) -> Option<ReceiveMode> {
    if !root(s)
        || !s.can_receive
        || s.state.waiting_for.is_some()
        || !matches!(s.state.status, Status::Busy | Status::Idle)
        || s.state.source == Some(StateSource::Cached)
    {
        return None;
    }
    s.receive_mode
        .filter(|m| matches!(m, ReceiveMode::Queue | ReceiveMode::Inbox))
}

async fn candidates(sessions: &[Session]) -> Vec<(&Session, Vec<Identity>)> {
    let mut candidates = Vec::new();
    for s in sessions
        .iter()
        .filter(|s| root(s) && matches!(s.backend.as_str(), "claude" | "agy"))
    {
        let Some(pid) = s.pid else { continue };
        candidates.push((s, ancestry(pid).await));
    }
    candidates
}

async fn automatic(shell: &Identity, sessions: &[Session]) -> Option<Target> {
    match_shell(shell, &candidates(sessions).await)
}

fn match_shell(shell: &Identity, agents: &[(&Session, Vec<Identity>)]) -> Option<Target> {
    let mut found = None;
    for (s, chain) in agents {
        if chain.contains(shell) {
            if found.is_some() {
                return None;
            }
            found = Some(Target {
                address: s.address.clone(),
                process: chain.first().cloned(),
            });
        }
    }
    found
}

#[derive(Default)]
enum Selection {
    #[default]
    Detect,
    Picker,
    Bound(Target),
}

impl Selection {
    // An explicit switch from the terminal requests its current agent.
    // Keep manual choices. An already open chat still requires continuity
    // evidence in resolve before following a different conversation.
    fn reopen(&mut self) {
        if !matches!(self, Self::Bound(target) if !target.automatic()) {
            *self = Self::Detect;
        }
    }

    async fn resolve(
        &mut self,
        host: &Host,
        shell: Option<&Identity>,
        sessions: &[Session],
    ) -> Option<Target> {
        if let Self::Picker = self {
            return None;
        }
        if let Self::Bound(target) = self {
            if !target.automatic() {
                return Some(target.clone());
            }
            if sessions
                .iter()
                .any(|s| s.address == target.address && s.state.stale == Some(true))
            {
                return Some(target.clone());
            }
        }
        let current = automatic(shell?, sessions).await?;
        if let Self::Bound(old) = self {
            if old != &current {
                // A new conversation in the same shell may be unrelated.
                if old.process != current.process || old.address.backend() != "claude" {
                    return None;
                }
                let next = host
                    .adapter("claude")?
                    .continuation(old.address.id())
                    .await
                    .ok()??;
                if next != current.address {
                    return None;
                }
            }
        }
        *self = Self::Bound(current.clone());
        Some(current)
    }
}

fn paired_tools(records: Vec<Activity>) -> Vec<Activity> {
    let mut paired: Vec<Activity> = Vec::new();
    for mut record in records {
        if record.kind == ActivityKind::Reasoning {
            continue;
        }
        if record.kind == ActivityKind::ToolResult && record.call_id.is_some() {
            if let Some(call) = paired.iter_mut().rev().find(|call| {
                call.kind == ActivityKind::ToolCall
                    && call.call_id == record.call_id
                    && call.turn_id == record.turn_id
            }) {
                record.name.clone_from(&call.name);
                *call = record;
                continue;
            }
        }
        paired.push(record);
    }
    paired
}

async fn history(host: &Host, frame: &mut Frame, details: bool) {
    let Some(s) = frame.selected().cloned() else {
        return;
    };
    if !s.can_read {
        frame.problem = Some("History unavailable");
        return;
    }
    let Some(backend) = host.adapter(&s.backend) else {
        return;
    };
    // Prefer a single native read. A separate text tail keeps tool bursts
    // from pushing the last prompt or final answer out of sight.
    let mut query = ReadQuery::default();
    query.last = Some(100);
    query.include_activity = true;
    let Ok(page) = backend.read(&s, &query).await else {
        frame.problem = Some("History unavailable");
        return;
    };
    let records = page.entries.len() + page.activities.len();
    frame.tools = paired_tools(page.activities);
    frame.entries = page.entries;
    if records >= 100 && frame.entries.len() < 40 {
        query.last = Some(80);
        query.include_activity = false;
        if let Ok(text) = backend.read(&s, &query).await {
            frame.entries = text.entries;
        }
    }
    if details {
        if let Ok(page) = host.ctl.usage(&s, None).await {
            if let Some(record) = page.records.last().filter(|_| !page.has_more) {
                frame.usage = Some(format!(
                    "Last usage · {} input · {} cached · {} output",
                    record.input, record.cache_read, record.output
                ));
            }
        }
    }
}

async fn submit(
    ctl: &AgentCtl,
    store: &receipts::Store,
    target: &Target,
    shell: Option<&Identity>,
    text: String,
) -> Result<(), &'static str> {
    const CHANGED: &str = "Session changed. Check the target.";
    let s = ctl
        .get(SessionGetInput::new(target.address.to_string()))
        .await
        .map_err(|_| CHANGED)?
        .session;
    if s.address != target.address || mode(&s).is_none() || text.trim().is_empty() {
        return Err(CHANGED);
    }
    if target.automatic() {
        let mut input = SessionListInput::default();
        input.backends = Some(vec!["claude".into(), "agy".into()]);
        let candidates = ctl.list(input).await.map_err(|_| CHANGED)?.sessions;
        if automatic(shell.ok_or(CHANGED)?, &candidates).await.as_ref() != Some(target) {
            return Err(CHANGED);
        }
    }
    store.submit(ctl, &target.address, text).await
}

async fn panel(mut client: Client, host: Arc<Host>, mut events: watch::Receiver<Catalog>) {
    let mut details = false;
    let shell = match client.shell {
        Some(pid) => ancestry(pid).await.into_iter().next(),
        None => None,
    };
    let mut choice = Selection::Detect;
    let mut last = Arc::<Frame>::default();
    let mut last_inspection = None;
    let mut force_inspect = true;
    loop {
        let mut frame = Frame::default();
        {
            let cat = events.borrow_and_update();
            frame.ready = cat.ready;
            frame.sessions = cat.sessions.values().cloned().collect();
            if cat.failed {
                frame.problem = Some("Agent service unavailable. Retrying…");
            }
        }
        if frame.ready {
            frame.target = choice.resolve(&host, shell.as_ref(), &frame.sessions).await;
            if frame.target != last.target {
                details = false;
                force_inspect = true;
            }
            if let Some(target) = frame.target.clone() {
                if frame.selected().is_none() {
                    frame.problem = Some("Session no longer available");
                }
                // Status and waits must not wait for transcript parsing or inspection.
                if frame.selected() != last.selected() || frame.target != last.target {
                    let mut early = frame.clone();
                    if frame.target == last.target {
                        early.entries.clone_from(&last.entries);
                        early.tools.clone_from(&last.tools);
                        early.delivery.clone_from(&last.delivery);
                    }
                    last = Arc::new(early);
                    if client.frames.send(last.clone()).is_err() {
                        break;
                    }
                }
                // Keep slow receipt inspection out of the hot history path.
                if force_inspect
                    || last_inspection
                        .is_none_or(|t: std::time::Instant| t.elapsed() >= Duration::from_secs(3))
                {
                    let ((), delivery) = tokio::join!(
                        history(&host, &mut frame, details),
                        host.store.inspect(&host.ctl, &target.address)
                    );
                    frame.delivery = delivery;
                    last_inspection = Some(std::time::Instant::now());
                    force_inspect = false;
                } else {
                    history(&host, &mut frame, details).await;
                    frame.delivery.clone_from(&last.delivery);
                }
            }
        }
        if frame != *last || frame.selected().is_some_and(super::waiting) {
            last = Arc::new(frame);
            if client.frames.send(last.clone()).is_err() {
                break;
            }
        }
        tokio::select! {
            biased;
            _=client.frames.closed()=>break,
            request=client.requests.recv()=>match request {
                None=>break,
                Some(Request::Suspend(resume))=>{
                    // The last suspended panel releases the shared chat watch.
                    drop(events);
                    tokio::select!{
                        _=client.frames.closed()=>return,
                        result=resume=>if result.is_err(){return},
                    }
                    choice.reopen();
                    last = Arc::default();
                    force_inspect = true;
                    events = host.subscribe(true).await;
                }
                Some(Request::Details(show))=>details=show,
                Some(Request::Choose(addr))=>choice=match addr {
                    Some(address)=>Selection::Bound(Target::manual(address)),
                    None=>Selection::Picker,
                },
                Some(Request::Send(target,text,answer))=>{
                    let valid = last.target.as_ref() == Some(&target)
                        && events.borrow().sessions.get(&target.address).and_then(mode).is_some();
                    let result = if valid {
                        submit(&host.ctl, &host.store, &target, shell.as_ref(), text).await
                    } else {
                        Err("Session changed. Check the target.")
                    };
                    force_inspect=true;
                    let _=answer.send(result);
                }
            },
            result=events.changed()=>{if result.is_err(){break}
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            _=tokio::time::sleep(Duration::from_secs(3)),if last.target.is_some()=>{}
        }
    }
}

#[cfg(test)]
mod tests;

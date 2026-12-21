use super::*;
use libagentctl::{
    process, AgentCtl, AgyBackend, Backend, ClaudeBackend, CodexBackend, OpenCodeBackend,
    ReadQuery, Sender, WatchItem,
};
use splitty_core::mux::{effect_runner::installed_agent_path, AgentCli};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use time::format_description::well_known::Rfc3339;
mod activity;
mod claude;
mod hints;
mod images;
mod index;
mod receipts;
mod skills;

fn terminal_id(p: &process::Process) -> Option<(u32, u32)> {
    p.terminal.as_ref().map(|t| (t.major, t.minor))
}

async fn ancestry(pid: u32) -> Vec<Identity> {
    let Ok(Some(tree)) = process::inspect(pid).await else {
        return Vec::new();
    };
    let terminal = tree.chain.first().and_then(terminal_id);
    tree.chain
        .into_iter()
        .take_while(|p| terminal_id(p) == terminal)
        .map(|p| Identity {
            pid: p.pid,
            start: p.start_ticks,
        })
        .collect()
}

// Only a foreground job can own an automatic link. A shell can have
// several interactive children, including a suspended agent of the same kind.
async fn foreground_job(pid: u32) -> bool {
    let Ok(line) = tokio::fs::read_to_string(format!("/proc/{pid}/stat")).await else {
        return false;
    };
    index::owns_foreground(&line)
}

struct Host {
    ctl: AgentCtl,
    adapters: Vec<Arc<dyn Backend>>,
    store: receipts::Store,
    status: tokio::sync::Mutex<Option<watch::Sender<Catalog>>>,
    carrier: bool,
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
            carrier: false,
            status: Default::default(),
        })
    }
    async fn subscribe(&self) -> watch::Receiver<Catalog> {
        // A newly opened chat can use the live terminal index immediately.
        // Never block discovery on reading every other conversation's history.
        let mut stream = self.status.lock().await;
        if let Some(active) = stream.as_ref().filter(|s| s.receiver_count() > 0) {
            return active.subscribe();
        }
        // The slowest native service must not pace the other providers.
        // Each stream is shared by every pane and the overview.
        let providers: BTreeSet<_> = self.adapters.iter().map(|a| a.kind().to_owned()).collect();
        let (catalog, events) = watch::channel(Catalog {
            loading: providers.clone(),
            ..Catalog::default()
        });
        for provider in providers {
            tokio::spawn(observe(self.ctl.clone(), catalog.clone(), provider));
        }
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
fn adapters() -> Vec<Arc<dyn Backend>> {
    let mut claude = libagentctl::ClaudeOptions::default();
    let mut codex = libagentctl::CodexOptions::default();
    for (cli, override_key, executable) in [
        (
            AgentCli::Claude,
            "AGENTCTL_CLAUDE_BIN",
            &mut claude.executable,
        ),
        (AgentCli::Codex, "AGENTCTL_CODEX_BIN", &mut codex.executable),
    ] {
        if std::env::var_os(override_key).is_none() {
            if let Some(path) = installed_agent_path(cli) {
                *executable = path.to_owned();
            }
        }
    }
    vec![
        Arc::new(ClaudeBackend::new(claude)),
        Arc::new(CodexBackend::new(codex)),
        Arc::new(AgyBackend::new(Default::default())),
        Arc::new(OpenCodeBackend::new(Default::default())),
    ]
}

impl Hub {
    pub fn start() -> Self {
        Self::start_host(false)
    }

    pub(crate) fn start_carrier() -> Self {
        Self::start_host(true)
    }

    fn start_host(carrier: bool) -> Self {
        Self::run(move |mut rx| async move {
            let Ok(mut host) = Host::new(adapters(), receipts::Store::local()) else {
                return;
            };
            host.carrier = carrier;
            let host = Arc::new(host);
            while let Some(client) = rx.recv().await {
                match client {
                    Subscriber::Panel(client) => {
                        let events = host.subscribe().await;
                        tokio::spawn(panel(client, host.clone(), events));
                    }
                    Subscriber::Index(query, results) => {
                        tokio::spawn(index::run(query, results, host.clone()));
                    }
                }
            }
        })
    }
}

#[derive(Default, Clone)]
struct Catalog {
    sessions: BTreeMap<Address, Session>,
    ready: bool,
    loading: BTreeSet<String>,
    unavailable: BTreeSet<String>,
}

impl Catalog {
    fn apply(&mut self, kind: EventKind) -> bool {
        match kind {
            EventKind::SessionAdded { session, snapshot }
            | EventKind::SessionChanged {
                session, snapshot, ..
            } => {
                if snapshot.backend == "codex"
                    && snapshot.ext.get("thread_source").and_then(|v| v.as_str())
                        == Some("thread_title")
                {
                    return self.sessions.remove(&session).is_some();
                }
                self.sessions.insert(session, snapshot);
            }
            EventKind::SessionRemoved { session } => {
                self.sessions.remove(&session);
            }
            EventKind::BackendChanged { backend_status } if backend_status.available => {
                self.unavailable.remove(&backend_status.backend);
            }
            EventKind::BackendChanged { backend_status } => {
                self.unavailable.insert(backend_status.backend.clone());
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

async fn observe(ctl: AgentCtl, catalog: watch::Sender<Catalog>, provider: String) {
    loop {
        let mut input = SessionWatchInput::default();
        input.backends = Some(vec![provider.clone()]);
        // Stage each initial snapshot privately. Even polling consumers
        // must never infer uniqueness from half of a provider's rows.
        let mut initial = Some(Catalog::default());
        if let Ok(mut stream) = ctl.watch(input).await {
            loop {
                tokio::select! {
                    _=catalog.closed()=>return,
                    item=stream.next()=> match item {
                        Some(Ok(WatchItem::Event(event)))=>{
                            if let Some(snapshot)=initial.as_mut() {
                                snapshot.apply(event.kind);
                                if snapshot.ready {
                                    let snapshot=initial.take().expect("initial snapshot");
                                    catalog.send_modify(|c|{
                                        c.loading.remove(&provider);
                                        c.unavailable.remove(&provider);
                                        c.unavailable.extend(snapshot.unavailable);
                                        c.sessions.extend(snapshot.sessions);
                                        c.ready=true;
                                    });
                                }
                            } else {
                                catalog.send_if_modified(|c|c.apply(event.kind));
                            }
                        }
                        _=>break,
                    }
                }
            }
        }
        catalog.send_modify(|c| {
            c.sessions.retain(|_, s| s.backend != provider);
            c.loading.remove(&provider);
            c.unavailable.insert(provider.clone());
            c.ready = true;
        });
        tokio::select! {
            _=catalog.closed()=>return,
            _=tokio::time::sleep(Duration::from_secs(3))=>{}
        }
    }
}

async fn candidates(sessions: &[Session]) -> Vec<(&Session, Vec<Identity>)> {
    let mut candidates = Vec::new();
    for s in sessions
        .iter()
        .filter(|s| root(s) && matches!(s.backend.as_str(), "claude" | "agy"))
    {
        let Some(pid) = s.pid else { continue };
        let chain = ancestry(pid).await;
        if !chain.is_empty() && foreground_job(pid).await {
            candidates.push((s, chain));
        }
    }
    for (client, addr) in claude::attachments(sessions).await {
        let chain = ancestry(client.pid).await;
        if chain.first() == Some(&client) {
            if let Some(s) = sessions.iter().find(|s| s.address == addr) {
                candidates.push((s, chain));
            }
        }
    }
    candidates
}

// A shared daemon has no terminal PID. A resume notice is usable only
// while its sender is still the Codex job in this particular terminal.
struct CodexResume {
    owner: Identity,
    thread: Option<String>,
}

impl CodexResume {
    async fn read(shell: Option<&Identity>) -> Option<Self> {
        let shell = shell?;
        let pid = shell.pid;
        let (pid, start, thread) =
            tokio::task::spawn_blocking(move || splitty_core::pty::codex_binding(pid))
                .await
                .ok()??;
        let owner = Identity { pid, start };
        let (cli, frontend) = index::frontend(Some(shell)).await?;
        if cli != "codex" {
            return None;
        }
        // A Node shim can be the first recognized client in the group.
        if owner != frontend {
            let chain = ancestry(pid).await;
            if chain.first() != Some(&owner) || !chain.contains(&frontend) || !chain.contains(shell)
            {
                return None;
            }
        }
        index::live_codex(&owner).then_some(Self { owner, thread })
    }

    fn target(&self, sessions: &[Session]) -> Option<Target> {
        let id = self.thread.as_deref()?;
        let session = sessions.iter().find(|s| {
            s.backend == "codex"
                && s.address.id() == id
                && root(s)
                && s.can_read
                && s.state.source == Some(StateSource::Direct)
                && s.ext.get("thread_source").and_then(|v| v.as_str()) != Some("thread_title")
        })?;
        Some(Target {
            address: session.address.clone(),
            process: Some(self.owner.clone()),
            client: None,
        })
    }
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
                client: None,
            });
        }
    }
    found
}

impl Target {
    async fn current(&self, shell: Option<&Identity>) -> bool {
        let Some(client) = &self.client else {
            return true;
        };
        index::frontend(shell)
            .await
            .is_some_and(|(cli, owner)| cli == self.address.backend() && &owner == client)
    }
}

#[derive(Default)]
enum Selection {
    #[default]
    Detect,
    Picker,
    Bound(Target),
}

impl Selection {
    // Manual means the user picked a destination. Recheck its owner in
    // resolve_with_notice. A current thread report (including clear) wins.
    fn reopen(&mut self) {
        if !matches!(self, Self::Bound(target) if !target.automatic()) {
            *self = Self::Detect;
        }
    }

    #[cfg(test)]
    async fn resolve(
        &mut self,
        host: &Host,
        shell: Option<&Identity>,
        sessions: &[Session],
    ) -> Option<Target> {
        let notice = CodexResume::read(shell).await;
        self.resolve_with_notice(host, shell, sessions, notice.as_ref())
            .await
    }

    async fn resolve_with_notice(
        &mut self,
        host: &Host,
        shell: Option<&Identity>,
        sessions: &[Session],
        notice: Option<&CodexResume>,
    ) -> Option<Target> {
        if let Self::Picker = self {
            return None;
        }
        if let Some(notice) = notice {
            let target = notice.target(sessions);
            *self = target.clone().map_or(Self::Detect, Self::Bound);
            return target;
        }
        if let Self::Bound(target) = self {
            if !target.current(shell).await {
                *self = Self::Detect;
            }
        }
        if let Self::Bound(target) = self {
            if !target.automatic() {
                return Some(target.clone());
            }
            if target.address.backend() == "codex" {
                *self = Self::Detect;
            } else if sessions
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
                if old.process != current.process {
                    // A second observation must establish a new foreground
                    // owner before handing the view to the replacement.
                    *self = Self::Detect;
                    return None;
                }
                if old.address.backend() != "claude" {
                    return None;
                }
                let resumed = if let (Some(owner), Some(s)) = (
                    &current.process,
                    sessions.iter().find(|s| s.address == current.address),
                ) {
                    background(s) || claude::resumed(owner, s).await
                } else {
                    false
                };
                if !resumed {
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
        }
        *self = Self::Bound(current.clone());
        Some(current)
    }
}

// A prompt can arrive long after startup. Use the thread creation time,
// never last activity, to narrow previews in a shared working directory.
// Wall-clock adjustments may defeat this hint. It grants no send authority.
fn launch_time(start: u64) -> Option<i64> {
    let ticks = rustix::param::clock_ticks_per_second();
    let uptime = rustix::time::clock_gettime(rustix::time::ClockId::Boottime).tv_sec;
    let elapsed = uptime.checked_sub(i64::try_from(start.checked_div(ticks)?).ok()?)?;
    OffsetDateTime::now_utc()
        .unix_timestamp()
        .checked_sub(elapsed)
}

fn suggest(sessions: &[Session], cli: &str, cwd: &str, launch: Option<i64>) -> Option<Address> {
    if !matches!(cli, "codex" | "opencode") || !cwd.starts_with('/') {
        return None;
    }
    let mut matches = sessions.iter().filter(|s| {
        root(s)
            && s.backend == cli
            && s.cwd.as_deref() == Some(cwd)
            && s.can_read
            && matches!(
                s.state.status,
                Status::Idle | Status::Busy | Status::Waiting
            )
            && s.state.source != Some(StateSource::Cached)
    });
    let first = matches.next()?;
    let multiple = matches.clone().next().is_some();
    if let Some(start) = launch.filter(|_| cli == "codex") {
        let mut fresh = std::iter::once(first).chain(matches).filter(|s| {
            s.started_at
                .as_deref()
                .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok())
                .is_some_and(|at| (-1..=4).contains(&(at.unix_timestamp() - start)))
        });
        if let Some(s) = fresh.next() {
            return fresh.next().is_none().then(|| s.address.clone());
        }
        // Do not pin another tab's old thread while this CLI registers.
        if OffsetDateTime::now_utc().unix_timestamp() - start < 5 {
            return None;
        }
    }
    (!multiple).then(|| first.address.clone())
}

fn paired_tools(records: Vec<Activity>, inputs: &mut BTreeMap<String, Activity>) -> Vec<Activity> {
    let mut paired: Vec<Activity> = Vec::new();
    for mut record in records {
        if record.kind == ActivityKind::Reasoning {
            continue;
        }
        if record.kind == ActivityKind::ToolResult && record.call_id.is_some() {
            if let Some(call) = paired.iter_mut().rev().find(|call| {
                call.kind == ActivityKind::ToolCall
                    && call.session == record.session
                    && call.call_id == record.call_id
                    && call.turn_id == record.turn_id
            }) {
                record.name.clone_from(&call.name);
                let id = record.id.clone();
                inputs.insert(id, std::mem::replace(call, record));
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
        // A new conversation can have a live owner and inbox before any JSONL.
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
    query.include_images = true;
    query.include_context = true;
    let Ok(page) = backend.read(&s, &query).await else {
        frame.problem = Some("History unavailable".into());
        return;
    };
    frame.waiting_for_background = page.waiting_for_background;
    frame.foreground_finished = page.foreground_finished;
    let obs = page.context;
    let context = SessionContext {
        model: obs.model,
        effort: obs.effort,
        permissions: obs.permissions,
        sandbox: obs.sandbox,
        input_tokens: obs.input_tokens,
        window: obs.window,
    };
    frame.context = (context != SessionContext::default()).then_some(context);
    if let Some(tree) = frame.processes.as_mut() {
        for (id, label) in &mut tree.shells {
            if let Some(description) = obs.shells.get(id) {
                label.clone_from(description);
            }
        }
    }
    let records = page.entries.len() + page.activities.len();
    frame.tools = paired_tools(page.activities, &mut frame.tool_inputs);
    frame.entries = page.entries;
    let mut media = page.images;
    if records >= 100 && frame.entries.len() < 40 {
        query.last = Some(80);
        query.include_activity = false;
        query.include_context = false;
        if let Ok(text) = backend.read(&s, &query).await {
            frame.entries = text.entries;
            media = text.images;
        }
    }
    let items = media.into_numbered_items();
    let carrier = host.carrier;
    if !items.is_empty() {
        let cached = std::mem::take(&mut frame.thumbnails);
        frame.thumbnails =
            tokio::task::spawn_blocking(move || images::render(items, &cached, carrier))
                .await
                .unwrap_or_default();
    } else {
        frame.thumbnails.clear();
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

// Only reuse a successful native read for the same selection and display mode.
// Sample *before* reading so a concurrent append always invalidates this page.
async fn refresh_history(
    host: &Host,
    frame: &mut Frame,
    last: &Frame,
    details: bool,
    previous: &mut Option<(String, bool)>,
) {
    if frame.address() == last.address() && frame.selected().is_some_and(|s| s.can_read) {
        frame.thumbnails.clone_from(&last.thumbnails);
    }
    let revision = match frame.selected().filter(|s| s.can_read) {
        Some(s) => match host.adapter(&s.backend) {
            Some(backend) => backend.history_revision(s).await.ok().flatten(),
            None => None,
        },
        None => None,
    }
    .map(|r| (r, details));
    if revision.is_some()
        && revision == *previous
        && frame.target == last.target
        && frame.suggestion == last.suggestion
        && last.problem.is_none()
        && (!details || last.usage.is_some())
    {
        frame.entries.clone_from(&last.entries);
        frame.tools.clone_from(&last.tools);
        frame.tool_inputs.clone_from(&last.tool_inputs);
        frame.usage.clone_from(&last.usage);
        frame.context.clone_from(&last.context);
        frame.waiting_for_background = last.waiting_for_background;
        frame.foreground_finished = last.foreground_finished;
        if let (Some(tree), Some(old)) = (&mut frame.processes, &last.processes) {
            for (id, label) in &mut tree.shells {
                if let Some(previous) = old.shells.get(id) {
                    label.clone_from(previous);
                }
            }
        }
    } else {
        history(host, frame, details).await;
    }
    *previous = revision.filter(|_| frame.problem.is_none());
}

async fn current_recipient(
    ctl: &AgentCtl,
    target: &Target,
    shell: Option<&Identity>,
) -> Result<Session, &'static str> {
    const CHANGED: &str = "Session changed. Check the target.";
    let s = ctl
        .get(SessionGetInput::new(target.address.to_string()))
        .await
        .map_err(|_| CHANGED)?
        .session;
    if s.address != target.address || mode(&s).is_none() {
        return Err(CHANGED);
    }
    if !target.current(shell).await || (background(&s) && !target.automatic()) {
        return Err(CHANGED);
    }
    if target.address.backend() == "codex" {
        let notice = CodexResume::read(shell).await;
        if (target.automatic() || notice.is_some())
            && notice
                .and_then(|n| n.target(std::slice::from_ref(&s)))
                .as_ref()
                != Some(target)
        {
            return Err(CHANGED);
        }
    } else if target.automatic() {
        let mut input = SessionListInput::default();
        input.backends = Some(vec!["claude".into(), "agy".into()]);
        let candidates = ctl.list(input).await.map_err(|_| CHANGED)?.sessions;
        if automatic(shell.ok_or(CHANGED)?, &candidates).await.as_ref() != Some(target) {
            return Err(CHANGED);
        }
    }
    Ok(s)
}

// Never apply settings to a preview, a stale pane or another thread. This
// path does not send a message and is never retried, even on a lost reply.
async fn set_model(
    host: &Host,
    frame: &Frame,
    shell: Option<&Identity>,
    target: &Target,
    change: &ModelChange,
) -> Result<(), &'static str> {
    const FAILED: &str = "Model unavailable. Check the session.";
    const UNKNOWN: &str = "Model change uncertain. Check /status before trying again.";
    if target.address.backend() != "codex"
        || frame.target.as_ref() != Some(target)
        || !frame.models.as_ref().is_some_and(|c| c.allows(change))
    {
        return Err(FAILED);
    }
    let session = current_recipient(&host.ctl, target, shell).await?;
    if session.state.source != Some(StateSource::Direct) {
        return Err(FAILED);
    }
    let backend = host.adapter("codex").ok_or(FAILED)?;
    tokio::time::timeout(
        Duration::from_secs(6),
        backend.set_model(&session, &change.model, &change.effort),
    )
    .await
    .map_err(|_| UNKNOWN)?
    .map_err(|error| {
        if error.as_protocol().request_sent {
            UNKNOWN
        } else {
            FAILED
        }
    })
}

async fn submit(
    ctl: &AgentCtl,
    store: &receipts::Store,
    target: &Target,
    shell: Option<&Identity>,
    text: String,
    id: String,
) -> Result<(), &'static str> {
    if text.trim().is_empty() {
        return Err("Session changed. Check the target.");
    }
    current_recipient(ctl, target, shell).await?;
    store.submit(ctl, &target.address, text, id).await
}

async fn panel(mut client: Client, host: Arc<Host>, mut events: watch::Receiver<Catalog>) {
    let mut details = false;
    let shell = match client.shell {
        Some(pid) => ancestry(pid).await.into_iter().next(),
        None => None,
    };
    let mut choice = Selection::Detect;
    let mut preview: Option<(Identity, Address)> = None;
    let mut next_id = libagentctl::new_message_id();
    let mut last = Arc::<Frame>::default();
    let mut history_revision = None;
    let mut last_inspection = None;
    let mut sampler = activity::Sampler::default();
    let mut hints = None;
    let mut resume_sequence = 0u64;
    let mut force_inspect = true;
    loop {
        let mut frame = Frame {
            resume_sequence: Some(resume_sequence),
            manual_resume: true,
            ..Frame::default()
        };
        let loading;
        {
            let cat = events.borrow_and_update();
            loading = cat.loading.clone();
            frame.ready = cat.ready;
            frame.unavailable = cat.unavailable.iter().cloned().collect();
            frame.sessions = cat.sessions.values().cloned().collect();
        }
        // An empty startup catalog is not a negative result for a waking panel.
        if frame.resume_sequence != last.resume_sequence
            && last
                .target
                .as_ref()
                .is_some_and(|t| loading.contains(t.address.backend()))
        {
            tokio::select! {
                _ = client.frames.closed() => break,
                update = events.changed() => if update.is_err() { break },
                _ = tokio::time::sleep(Duration::from_secs(2)) => { last = Arc::default(); }
            }
            continue;
        }
        frame.next_message_id = Some(next_id.clone());
        if frame.ready {
            let notice = CodexResume::read(shell.as_ref()).await;
            frame.target = choice
                .resolve_with_notice(&host, shell.as_ref(), &frame.sessions, notice.as_ref())
                .await;
            frame.sessions.retain(|s| {
                !background(s)
                    || frame
                        .target
                        .as_ref()
                        .is_some_and(|t| t.automatic() && t.address == s.address)
            });
            if frame.target.is_none() {
                if let Some((cli, owner)) = index::frontend(shell.as_ref()).await {
                    frame.foreground = Some(cli.to_owned());
                    frame.ready = !loading.contains(cli);
                    if matches!(choice, Selection::Detect) && notice.is_none() {
                        if preview
                            .as_ref()
                            .is_some_and(|(previous, _)| *previous != owner)
                        {
                            preview = None;
                        }
                        let cwd = tokio::fs::read_link(format!("/proc/{}/cwd", owner.pid))
                            .await
                            .ok();
                        if let Some(candidate) =
                            cwd.as_deref().and_then(|p| p.to_str()).and_then(|p| {
                                suggest(&frame.sessions, cli, p, launch_time(owner.start))
                            })
                        {
                            let (_, pinned) =
                                preview.get_or_insert_with(|| (owner, candidate.clone()));
                            if candidate == *pinned {
                                frame.suggestion = Some(candidate);
                            }
                        }
                    }
                }
            }
            if frame.target != last.target || frame.suggestion != last.suggestion {
                details = false;
                force_inspect = true;
            }
            hints::Hints::project(&mut hints, &host, &mut frame);
            if let Some(address) = frame.address().cloned() {
                if frame.selected().is_none() {
                    frame.problem = Some("Session no longer available".into());
                }
                // Status and waits must not wait for transcript parsing or inspection.
                let reopened = frame.resume_sequence != last.resume_sequence;
                if reopened
                    || frame.selected() != last.selected()
                    || frame.target != last.target
                    || frame.suggestion != last.suggestion
                {
                    if frame.selected() != last.selected()
                        || frame.target != last.target
                        || last.problem.is_some()
                    {
                        history_revision = None;
                    }
                    let mut early = frame.clone();
                    if frame.address() == last.address() && frame.target == last.target {
                        if frame.selected() == last.selected() {
                            early.usage.clone_from(&last.usage);
                            if last.waiting_for_background || last.foreground_finished {
                                history_revision = None;
                            }
                        }
                        early.context.clone_from(&last.context);
                        early.entries.clone_from(&last.entries);
                        early.thumbnails.clone_from(&last.thumbnails);
                        early.tools.clone_from(&last.tools);
                        early.tool_inputs.clone_from(&last.tool_inputs);
                        early.delivery.clone_from(&last.delivery);
                    }
                    last = Arc::new(early);
                    if client.frames.send(last.clone()).is_err() {
                        break;
                    }
                }
                frame.processes = sampler.snapshot(&frame).await;
                // Keep slow receipt inspection out of the hot history path.
                if force_inspect
                    || last_inspection
                        .is_none_or(|t: std::time::Instant| t.elapsed() >= Duration::from_secs(3))
                {
                    let ((), delivery) = tokio::join!(
                        refresh_history(&host, &mut frame, &last, details, &mut history_revision),
                        host.store.inspect(&host.ctl, &address)
                    );
                    frame.delivery = delivery;
                    last_inspection = Some(std::time::Instant::now());
                    force_inspect = false;
                } else {
                    refresh_history(&host, &mut frame, &last, details, &mut history_revision).await;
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
                    // Suspended panels must not poll for history.
                    drop(events);
                    hints = None;
                    tokio::select!{
                        _=client.frames.closed()=>return,
                        result=resume=>if result.is_err(){return},
                    }
                    choice.reopen();
                    sampler = activity::Sampler::default();
                    preview = None;
                    // Preserve the history cache, but re-resolve the terminal before
                    // publishing anything. A resume in the CLI can keep the same PID.
                    resume_sequence = resume_sequence.wrapping_add(1);
                    force_inspect = true;
                    events = host.subscribe().await;
                }
                Some(Request::Details(show))=>details=show,
                Some(Request::Choose(addr))=>choice=match addr {
                    Some(address)=>{
                        let mut target=Target::manual(address);
                        target.client=index::frontend(shell.as_ref()).await.map(|(_,id)|id);
                        Selection::Bound(target)
                    },
                    None=>Selection::Picker,
                },
                Some(Request::SetModel(target, change, answer))=>{
                    let result = set_model(&host, &last, shell.as_ref(), &target, &change).await;
                    // Refresh only the reported settings. Never erase skills, goals
                    // or the active choices between two deliberate edits.
                    if let Some(h) = &hints {
                        h.refresh_models.notify_one();
                    }
                    let _=answer.send(result);
                }
                Some(Request::Send(target,text,answer))=>{
                    // Link & send can be queued before the new frame reaches
                    // the UI. Recheck the host's scoped choice in either case.
                    let displayed = last.target.as_ref().filter(|shown|
                        shown.address==target.address && shown.process==target.process
                        && events.borrow().sessions.get(&target.address).and_then(mode).is_some());
                    let result = if let Some(target)=displayed {
                        let id = std::mem::replace(&mut next_id, libagentctl::new_message_id());
                        submit(&host.ctl, &host.store, target, shell.as_ref(), text, id).await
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
            // The first transcript can appear without a status change. Poll
            // only open panels. Status transitions wake this loop immediately.
            _=tokio::time::sleep(Duration::from_secs(1))=>{}
        }
    }
}

#[cfg(test)]
mod tests;

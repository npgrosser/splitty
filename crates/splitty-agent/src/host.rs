use super::*;
use libagentctl::{
    AgentCtl, AgyBackend, Backend, ClaudeBackend, CodexBackend, OpenCodeBackend, ReadPage,
    ReadQuery, Sender, WatchItem,
};
use splitty_core::mux::{effect_runner::installed_agent_path, AgentCli};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use time::format_description::well_known::Rfc3339;
mod activity;
mod branch;
mod claude;
mod commands;
#[cfg(target_os = "macos")]
mod darwin;
mod hints;
mod identity;
mod images;
mod index;
mod limits;
#[cfg(target_os = "linux")]
mod linux;
pub(crate) mod locate;
mod receipts;
mod skills;
mod todos;
pub(crate) mod writing;

#[cfg(target_os = "macos")]
use darwin as platform;
#[cfg(target_os = "linux")]
use linux as platform;
use platform::{ancestry, foreground_job, launch_time};

/// Columns and rows of another process's terminal, without taking it over.
fn tty_size(path: &std::path::Path) -> Option<(u16, u16)> {
    use rustix::fs::{Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let tty = rustix::fs::open(path, flags, Mode::empty()).ok()?;
    let size = rustix::termios::tcgetwinsize(&tty).ok()?;
    (size.ws_col > 0 && size.ws_row > 0).then_some((size.ws_col, size.ws_row))
}

struct Host {
    ctl: AgentCtl,
    adapters: Vec<Arc<dyn Backend>>,
    store: receipts::Store,
    status: tokio::sync::Mutex<Option<watch::Sender<Catalog>>>,
    limits: limits::Store,
    commands: commands::Store,
    writing: Arc<writing::Store>,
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
            limits: Default::default(),
            commands: Default::default(),
            writing: Default::default(),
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
    // Its commands wait five seconds for Claude's own background service.
    claude.timeout = Duration::from_secs(12);
    let mut codex = libagentctl::CodexOptions::default();
    let mut agy = libagentctl::AgyOptions::default();
    if agy.executable.is_none() {
        agy.executable = installed_agent_path(AgentCli::Agy).map(Into::into);
    }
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
        Arc::new(AgyBackend::new(agy)),
        Arc::new(OpenCodeBackend::new(Default::default())),
    ]
}

impl Hub {
    pub fn start() -> Self {
        Self::start_host(false)
    }

    #[cfg(target_os = "linux")]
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
            writing::claude::listen(host.writing.clone()).await;
            tokio::spawn(writing::claude::offer());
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
        // macOS has no /proc/locks. Retained Antigravity conversations
        // are available for explicit read-only selection, never as live PIDs.
        #[cfg(target_os = "macos")]
        if provider == "agy" {
            input.include_offline = Some(true);
        }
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
        let Some(owner) = chain.first() else { continue };
        if foreground_job(owner).await {
            candidates.push((s, chain));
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

/// Records in one page of a history.
const PAGE: usize = 100;
/// Keep the prompts in view when tools take most of the page.
const TEXT_TAIL: (usize, usize) = (40, 80);
/// Seconds by which times of one second can differ here.
const ROUNDING: i64 = 2;

/// Whether the conversation of this page began in a CLI launched at this time.
fn age(s: &Session, page: &ReadPage, launched: Option<i64>) -> Option<Age> {
    let records = page.entries.len() + page.activities.len();
    if records == 0 {
        // Claude Code begins a transcript with its first message, unless the
        // session was moved or reopened. Then the others are somewhere else.
        return (s.backend != "claude").then_some(Age::Blank);
    }
    // Claude Code dates its process there.
    let created = s.started_at.as_ref().filter(|_| s.backend != "claude");
    let times = page.entries.iter().map(|e| &e.at);
    let times = times.chain(page.activities.iter().map(|a| &a.at)).flatten();
    let first = created
        .into_iter()
        .chain(times)
        .filter_map(|at| OffsetDateTime::parse(at, &Rfc3339).ok())
        .min()?;
    if first.unix_timestamp() + ROUNDING < launched? {
        return Some(Age::Earlier);
    }
    // A full page need not reach back to the beginning.
    (created.is_some() || records < PAGE).then_some(Age::Own)
}

fn subagent_results(frame: &Frame, mut results: Vec<SubagentResult>) -> Vec<SubagentResult> {
    let Some(parent) = frame.address() else {
        return vec![];
    };
    if parent.backend() == "opencode" {
        for child in &frame.sessions {
            if child.backend != "opencode"
                || child.parent.as_ref() != Some(parent)
                || child.state.source != Some(StateSource::Direct)
                || child.state.stale == Some(true)
            {
                continue;
            }
            if let Some(Completion {
                completed_at: Some(at),
                outcome,
                ..
            }) = &child.last_completion
            {
                results.push(SubagentResult {
                    id: format!("{}@{at}", child.id),
                    agent: child.address.clone(),
                    name: child
                        .name
                        .as_ref()
                        .or(child.agent_role.as_ref())
                        .unwrap_or(&child.id)
                        .clone(),
                    at: at.clone(),
                    outcome: *outcome,
                    duration_ms: None,
                });
            }
        }
    }
    results.retain_mut(|result| {
        if result.agent.backend() != parent.backend() || &result.agent == parent {
            return false;
        }
        result.name = result
            .name
            .chars()
            .filter(|c| !c.is_control())
            .take(160)
            .collect();
        !result.name.trim().is_empty()
    });
    recent_events(frame, results)
}

fn recent_events<T: HistoryEvent>(frame: &Frame, records: Vec<T>) -> Vec<T> {
    if records.is_empty() || frame.address().is_none() {
        return Vec::new();
    }
    let first = frame
        .earlier
        .then(|| {
            frame
                .entries
                .iter()
                .map(|e| &e.at)
                .chain(frame.tools.iter().map(|a| &a.at))
                .flatten()
                .filter_map(|at| OffsetDateTime::parse(at, &Rfc3339).ok())
                .min()
        })
        .flatten();
    let mut seen = BTreeSet::new();
    let mut dated = Vec::new();
    for record in records {
        let Ok(at) = OffsetDateTime::parse(record.recorded_at(), &Rfc3339) else {
            continue;
        };
        let id = record.event_id();
        if first.is_some_and(|start| !record.on_page(at, start, &frame.entries))
            || id.is_empty()
            || id.len() > 320
            || id.chars().any(char::is_control)
            || !seen.insert(id.to_owned())
        {
            continue;
        }
        dated.push((at, record));
    }
    dated.sort_by_key(|(at, _)| *at);
    let skip = dated.len().saturating_sub(PAGE);
    dated.into_iter().skip(skip).map(|(_, r)| r).collect()
}

async fn history(host: &Host, frame: &mut Frame, details: bool, shelf: &mut images::Shelf) {
    let Some(s) = frame.selected().cloned() else {
        return;
    };
    let Some(backend) = host.adapter(&s.backend) else {
        return;
    };
    // Prefer a single native read. A separate text tail keeps tool bursts
    // from pushing the last prompt or final answer out of sight.
    let mut query = ReadQuery::default();
    query.recent = true;
    query.last = Some(PAGE);
    query.text_tail = Some(TEXT_TAIL);
    query.include_activity = true;
    query.include_images = true;
    query.include_context = true;
    let page = backend.read(&s, &query).await;
    let launched = frame.process.as_ref().and_then(|p| launch_time(p.start));
    frame.age = match &page {
        Ok(page) => age(&s, page, launched),
        // A new conversation can have a live owner and inbox before any JSONL.
        Err(e) => (!s.can_read && e.is_unrecorded()).then_some(Age::Blank),
    };
    // What was read counts, also if the listing did not know it yet.
    let Ok(page) = page else {
        if frame.age.is_none() {
            frame.problem = Some("History unavailable".into());
        }
        return;
    };
    frame.waiting_for_background = page.waiting_for_background;
    frame.foreground_finished = page.foreground_finished;
    let obs = page.context;
    host.limits.record(&s.backend, obs.limits);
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
    frame.earlier = page.earlier.unwrap_or(records >= PAGE || page.has_more);
    frame.tools = paired_tools(page.activities, &mut frame.tool_inputs);
    frame.entries = page.entries;
    let mut media = page.images;
    if page.earlier.is_none() && records >= PAGE && frame.entries.len() < TEXT_TAIL.0 {
        query.last = Some(TEXT_TAIL.1);
        query.text_tail = None;
        query.include_activity = false;
        query.include_context = false;
        if let Ok(text) = backend.read(&s, &query).await {
            frame.earlier = text.entries.len() >= TEXT_TAIL.1 || text.has_more;
            frame.entries = text.entries;
            media = text.images;
        }
    }
    frame.subagent_results = subagent_results(frame, page.subagent_results);
    frame.chat_events = recent_events(frame, page.chat_events);
    let items = media.into_numbered_items();
    let carrier = host.carrier;
    if !items.is_empty() {
        let cached = std::mem::take(&mut frame.thumbnails);
        let mut own = std::mem::take(shelf);
        let files = own.files;
        let rendered = tokio::task::spawn_blocking(move || {
            let thumbnails = images::render(items, &cached, carrier, &mut own);
            (thumbnails, own)
        });
        (frame.thumbnails, *shelf) = rendered.await.unwrap_or_default();
        shelf.files = files;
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

/// Text only. Leave room for the rest of the event on the 2 MiB carrier.
/// Cut at record boundaries so the new first ID always continues the read.
async fn earlier(host: &Host, session: &Session, before: &str) -> Option<Earlier> {
    const COUNT: usize = 50;
    const BYTES: usize = 1024 * 1024;
    let adapter = host.adapter(&session.backend)?;
    let mut entries = adapter.earlier(session, before, COUNT + 1).await.ok()?;
    let mut budget = Remaining(BYTES);
    let mut kept = 0;
    for entry in entries.iter_mut().rev().take(COUNT) {
        if entry.session != session.address || entry.id == before || entry.id.is_empty() {
            return None;
        }
        if serde_json::to_writer(&mut budget, entry).is_err() {
            if kept > 0 {
                break;
            }
            // This record would block every subsequent request. Keep
            // its ID and a marked preview, even for heavily escaped text.
            let end = entry.text.floor_char_boundary(BYTES / 8);
            entry.text = format!("{}\n\n[Message shortened for history]", &entry.text[..end]);
            budget = Remaining(BYTES);
            serde_json::to_writer(&mut budget, entry).ok()?;
        }
        kept += 1;
    }
    let more = entries.len() > kept;
    entries.drain(..entries.len() - kept);
    Some(Earlier { entries, more })
}

/// Read the picture behind a thumbnail from the history again. The panel
/// keeps only the small one.
async fn picture(host: &Host, s: &Session, entry: String, key: String) -> Option<Picture> {
    let mut query = ReadQuery::default();
    query.recent = true;
    query.last = Some(100);
    query.include_images = true;
    let page = host.adapter(&s.backend)?.read(s, &query).await.ok()?;
    let (items, carrier) = (page.images.into_numbered_items(), host.carrier);
    tokio::task::spawn_blocking(move || images::full(items, &entry, &key, carrier))
        .await
        .ok()?
}

// Only reuse a successful native read for the same selection and display mode.
// Sample *before* reading so a concurrent append always invalidates this page.
async fn refresh_history(
    host: &Host,
    frame: &mut Frame,
    last: &Frame,
    details: bool,
    previous: &mut Option<(String, bool, bool)>,
    shelf: &mut images::Shelf,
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
    // Thumbnails have another form for a desktop that reads files.
    .map(|r| (r, details, shelf.files));
    if revision.is_some()
        && revision == *previous
        && frame.target == last.target
        && frame.suggestion == last.suggestion
        && last.problem.is_none()
    {
        frame.entries.clone_from(&last.entries);
        frame.earlier = last.earlier;
        frame.tools.clone_from(&last.tools);
        frame.chat_events.clone_from(&last.chat_events);
        // The OpenCode revision belongs to the parent log. A child can
        // finish between two identical revisions of that log.
        if frame.address().is_some_and(|s| s.backend() == "opencode") {
            frame.subagent_results = subagent_results(frame, Vec::new());
        } else {
            frame.subagent_results.clone_from(&last.subagent_results);
        }
        frame.tool_inputs.clone_from(&last.tool_inputs);
        frame.usage.clone_from(&last.usage);
        frame.context.clone_from(&last.context);
        frame.age = last.age;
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
        history(host, frame, details, shelf).await;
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
        if notice.is_none() && target.process.is_some() {
            // Linked by the terminal's title. Its client has to be there still.
            let frontend = index::frontend(shell).await;
            if frontend.is_none_or(|(_, owner)| Some(&owner) != target.process.as_ref()) {
                return Err(CHANGED);
            }
        } else if notice.is_some()
            && notice
                .and_then(|n| n.target(std::slice::from_ref(&s)))
                .as_ref()
                != Some(target)
        {
            return Err(CHANGED);
        }
    } else if let Some(client) = target.process.as_ref().filter(|_| background(&s)) {
        // The client displays a session of the background service.
        let chain = ancestry(client.pid).await;
        if chain.first() != Some(client)
            || !shell.is_some_and(|shell| chain.contains(shell))
            || !foreground_job(client).await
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
    let mut memory = identity::Memory::default();
    let mut manual: Option<Target> = None;
    // A subagent on display in place of the conversation that started it.
    let mut subagent: Option<Target> = None;
    // The choice before one that no listing knew yet.
    let mut before: Option<Target> = None;
    let mut sure = false;
    let mut next_id = libagentctl::new_message_id();
    let mut last = Arc::<Frame>::default();
    let mut history_revision = None;
    let mut shelf = images::Shelf::default();
    let mut last_inspection = None;
    let mut sampler = activity::Sampler::default();
    let mut hints = None;
    let mut place = None;
    let mut feed = None;
    let reading = Arc::new(tokio::sync::Semaphore::new(1));
    let mut resume_sequence = 0u64;
    let mut force_inspect = true;
    loop {
        let mut frame = Frame {
            resume_sequence: Some(resume_sequence),
            manual_resume: true,
            history_read: Some(false),
            pictures: true,
            shell_output: true,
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
        let is_child = |target: &Target| {
            let mut sessions = frame.sessions.iter();
            sessions.any(|s| s.address == target.address && is_subagent(s))
        };
        if manual.as_ref().is_some_and(is_child) {
            subagent = manual.take();
            manual = before.take();
        }
        if frame.ready {
            if let Some(target) = &manual {
                if !target.current(shell.as_ref()).await {
                    manual = None;
                }
            }
            let report = client.facts.borrow_and_update().clone();
            let reports = report.is_some();
            let facts = report.unwrap_or_default();
            shelf.files = facts.files;
            let mut look = identity::look(
                &host,
                shell.as_ref(),
                &facts,
                &frame.sessions,
                manual.as_ref(),
                &mut memory,
            )
            .await;
            let root = look.target.as_ref().map(|t| t.address.clone());
            if let (Some(root), Some(child)) = (&root, &subagent) {
                if root_of(&frame.sessions, &child.address) == *root {
                    // Only its history. Nothing may be sent or set there.
                    look.target = Some(child.clone());
                    look.sure = false;
                } else {
                    subagent = None;
                }
            }
            frame.shown = Some(look.shown);
            frame.compare = look.compare;
            frame.process.clone_from(&memory.client);
            sure = look.sure;
            if sure || reports {
                frame.target = look.target;
            } else {
                // An older desktop asks before it sends to a suggestion.
                frame.suggestion = look.target.map(|target| target.address);
            }
            let shown_address = frame.address().cloned();
            frame.sessions.retain(|s| {
                !background(s)
                    || look.shown == Shown::Unclear
                    || shown_address.as_ref() == Some(&s.address)
                    || root.as_ref() == Some(&s.address)
            });
            if let Some(cli) = look.cli {
                frame.foreground = Some(cli.to_owned());
                frame.ready = frame.target.is_some() || !loading.contains(cli);
            }
            if frame.target != last.target || frame.suggestion != last.suggestion {
                details = false;
                force_inspect = true;
            }
            hints::Hints::project(&mut hints, &host, &mut frame);
            branch::Place::project(&mut place, &mut frame);
            writing::Feed::update(&mut feed, &host, &frame, facts.writing);
            limits::project(&host, &mut frame);
            if !sure {
                // A setting must not reach another thread on a guess, and the
                // agent could belong to another account.
                frame.models = None;
                frame.limits = None;
            }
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
                        // The last page counts with what was wrong about it.
                        if last.selected().is_some() && early.problem.is_none() {
                            early.problem.clone_from(&last.problem);
                        }
                        early.history_read = last.history_read;
                        early.earlier = last.earlier;
                        early.age = last.age;
                        early.context.clone_from(&last.context);
                        early.entries.clone_from(&last.entries);
                        early.writing.clone_from(&last.writing);
                        early.thumbnails.clone_from(&last.thumbnails);
                        early.tools.clone_from(&last.tools);
                        early.subagent_results.clone_from(&last.subagent_results);
                        early.chat_events.clone_from(&last.chat_events);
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
                        refresh_history(
                            &host,
                            &mut frame,
                            &last,
                            details,
                            &mut history_revision,
                            &mut shelf
                        ),
                        host.store.inspect(&host.ctl, &address)
                    );
                    frame.delivery = delivery;
                    last_inspection = Some(std::time::Instant::now());
                    force_inspect = false;
                } else {
                    refresh_history(
                        &host,
                        &mut frame,
                        &last,
                        details,
                        &mut history_revision,
                        &mut shelf,
                    )
                    .await;
                    frame.delivery.clone_from(&last.delivery);
                }
                frame.writing = writing::Feed::unrecorded(&mut feed, &frame);
                // The history takes longer than the first look at the folder.
                branch::Place::project(&mut place, &mut frame);
            }
            frame.history_read = Some(frame.ready);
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
                    // Suspended panels must not poll for history or follow the
                    // agent. Pictures can be read again.
                    drop(events);
                    hints = None;
                    place = None;
                    writing::Feed::rest(&mut feed);
                    shelf = images::Shelf::default();
                    tokio::select!{
                        _=client.frames.closed()=>return,
                        result=resume=>if result.is_err(){return},
                    }
                    sampler = activity::Sampler::default();
                    // Preserve the history cache, but re-resolve the terminal before
                    // publishing anything. A resume in the CLI can keep the same PID.
                    resume_sequence = resume_sequence.wrapping_add(1);
                    force_inspect = true;
                    events = host.subscribe().await;
                }
                Some(Request::Details(show))=>details=show,
                Some(Request::Limits(refresh))=>{
                    let offered = last.selected().filter(|_| last.limits.is_some());
                    if let Some(s) = offered {
                        limits::ask(&host, &s.backend, refresh);
                    }
                }
                Some(Request::Earlier(address, before, answer))=>{
                    let allowed = last.earlier && last.problem.is_none()
                        && last.address() == Some(&address)
                        && (last.entries.is_empty() || !before.is_empty())
                        && before.len() <= 4096;
                    if let (Some(session), Ok(permit)) = (
                        last.selected().filter(|_| allowed).cloned(),
                        reading.clone().try_acquire_owned(),
                    ) {
                        let host = host.clone();
                        tokio::spawn(async move {
                            let page = earlier(&host, &session, &before);
                            let result = tokio::time::timeout(Duration::from_secs(20), page).await;
                            drop(permit);
                            let _ = answer.send(result.ok().flatten());
                        });
                    } else {
                        let _ = answer.send(None);
                    }
                }
                Some(Request::Picture(entry, key, answer))=>{
                    // Only what this panel shows, and never in the way of it.
                    let shown = last.thumbnails.iter().any(|t| t.entry==entry && t.key==key);
                    if let Some(session) = last.selected().filter(|_| shown).cloned() {
                        let host = host.clone();
                        let file = shelf.find(&entry, &key);
                        tokio::spawn(async move {
                            let carrier = host.carrier;
                            let found = match file {
                                Some(file) => tokio::task::spawn_blocking(move || {
                                    images::fitting(&file, carrier)
                                })
                                .await
                                .ok()
                                .flatten(),
                                None => picture(&host, &session, entry, key).await,
                            };
                            let _ = answer.send(found);
                        });
                    }
                }
                Some(Request::Shell(shell, answer))=>{
                    // Only of a process that this panel shows.
                    let tree = last.processes.as_ref().map(|tree| &tree.children);
                    let found = tree.into_iter().flatten();
                    let found = found.filter(|p| p.shell.as_ref()==Some(&shell)).map(|p| p.pid);
                    let (found, session) = (found.collect::<Vec<_>>(), last.selected().map(|s| s.id.clone()));
                    tokio::task::spawn_blocking(move || {
                        let output = session.and_then(|session| activity::output(&found, &session, &shell));
                        let _ = answer.send(output);
                    });
                }
                Some(Request::Choose(addr))=>{
                    let child = addr.as_ref().is_some_and(|address| {
                        events.borrow().sessions.get(address).is_some_and(is_subagent)
                    });
                    if child {
                        // It never decides which conversation the terminal has.
                        subagent = addr.map(Target::manual);
                    } else {
                        subagent = None;
                        let known = |address: &Address| {
                            events.borrow().sessions.contains_key(address)
                        };
                        if addr.as_ref().is_none_or(known) {
                            before = None;
                        } else if manual.as_ref().is_some_and(|t| known(&t.address)) {
                            before = manual.take();
                        }
                        manual = match addr {
                            Some(address)=>{
                                let mut target=Target::manual(address);
                                target.client=index::frontend(shell.as_ref()).await.map(|(_,id)|id);
                                Some(target)
                            },
                            None=>None,
                        };
                    }
                }
                Some(Request::SetModel(target, change, answer))=>{
                    // The terminal can have moved on since the last look.
                    let facts = client.facts.borrow().clone().unwrap_or_default();
                    let sessions = events.borrow().sessions.values().cloned().collect::<Vec<_>>();
                    let look = identity::look(
                        &host,
                        shell.as_ref(),
                        &facts,
                        &sessions,
                        manual.as_ref(),
                        &mut memory,
                    )
                    .await;
                    let result = if look.sure && look.target.as_ref() == Some(&target) {
                        set_model(&host, &last, shell.as_ref(), &target, &change).await
                    } else {
                        Err("Session changed. Check the target.")
                    };
                    // Refresh only the reported settings. Never erase skills, goals
                    // or the active choices between two deliberate edits.
                    if let Some(h) = &hints {
                        h.refresh_models.notify_one();
                    }
                    let _=answer.send(result);
                }
                Some(Request::Send(target,text,answer))=>{
                    // Only older desktops send through the native inbox. This one
                    // types into the terminal.
                    let displayed = last.target.as_ref().filter(|shown| sure
                        && shown.address==target.address && shown.process==target.process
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
            _=writing::Feed::relay(&mut feed, &mut last, &client.frames)=>{}
            _=super::reported(&mut client.facts)=>{}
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

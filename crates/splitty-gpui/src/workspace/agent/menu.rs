//! Window-local navigation. Process hints never become native session links.
use super::*;
use splitty_client_core::workspace::{ProgramState, ProgramStatus};
use tokio::sync::watch;
use worker::{Facts, Index, Query, Row, Tab};

struct PendingChat {
    launch: AgentLaunch,
    source: SourceToken,
    screen: String,
    pane: String,
    requested: std::time::Instant,
}

#[derive(Default)]
pub(in crate::workspace) struct Agents {
    pub(in crate::workspace) open: bool,
    revealed_drawer: bool,
    pending: Vec<PendingChat>,
    sources: HashMap<SourceToken, Subscription>,
    /// The agents that the window shows, by the route of their terminal. They
    /// outlast the connection to their host.
    known: HashMap<String, Row>,
    /// Text of terminals whose session needs a comparison, by route.
    screens: HashMap<String, (std::time::Instant, Option<String>)>,
}

#[derive(Default)]
struct Subscription {
    query: Option<watch::Sender<Query>>,
    index: Arc<Index>,
    /// The host had time to find all terminals and their conversations.
    settled: bool,
    _reader: Option<Task<()>>,
    _settles: Option<Task<()>>,
}

const SETTLES: Duration = Duration::from_secs(2);

/// Whether a host that was just reached may still have to find the conversation
/// of this agent. Until its sessions are listed it takes any for a new one.
fn says_less(row: &Row, known: &Row) -> bool {
    row.session.is_none() && known.session.is_some() && row.process == known.process
}

fn strip_state(
    row: Option<&Row>,
    record: Option<&ProgramStatus>,
    cx: &App,
) -> Option<(String, Hsla)> {
    let muted = cx.theme().muted_foreground;
    if row?.shown == Some(Shown::List) {
        return Some(("Session list".into(), muted));
    }
    Some(match record.map(ProgramStatus::state) {
        Some(ProgramState::Blocked) => ("Needs you".into(), cx.theme().warning),
        Some(ProgramState::Working) => ("Working".into(), cx.theme().info),
        Some(ProgramState::Error) => ("Failed".into(), cx.theme().danger),
        Some(_) => ("Ready".into(), cx.theme().success),
        None => {
            let s = row?.session.as_ref()?;
            (status(s), chat::status_color(s, cx))
        }
    })
}

fn group(row: &Row) -> u8 {
    match row.session.as_ref() {
        Some(s) if waiting(s) => 0,
        Some(s) if s.state.status == Status::Busy => 1,
        Some(_) => 2,
        None => 3,
    }
}

impl Workspace {
    pub(in crate::workspace) fn expect_agent_tab(
        &mut self,
        source: SourceToken,
        screen: String,
        pane: Uuid,
        launch: AgentLaunch,
    ) {
        let pending = &mut self.agents.pending;
        if pending.len() >= 32 {
            pending.remove(0);
        }
        pending.push(PendingChat {
            launch,
            source,
            screen,
            pane: pane.to_string(),
            requested: std::time::Instant::now(),
        });
    }

    pub(in crate::workspace) fn open_agent_tabs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.agents.pending.is_empty() {
            return;
        }
        let mut opened = false;
        for pending in std::mem::take(&mut self.agents.pending) {
            let Some(source) = self.model_for_source(pending.source.source_id()) else {
                continue;
            };
            if self.execution_token(pending.source.source_id()) != Some(pending.source)
                || pending.requested.elapsed().as_secs() >= 60
            {
                continue;
            }
            let route = source
                .terminal_token(&pending.pane)
                .filter(|route| source.session_ready(route.session_id()));
            let Some(route) = route else {
                self.agents.pending.push(pending);
                continue;
            };
            if source.screen_for(&pending.pane) != Some(&pending.screen) {
                continue;
            }
            if !self.agent_current(&route) || !self.panes.contains_key(&route.pane_key()) {
                self.agents.pending.push(pending);
                continue;
            }
            if self
                .panes
                .get(&route.pane_key())
                .is_some_and(|view| view.route == route && !view.show_agent && view.agent.is_none())
            {
                self.toggle_agent_surface(&route, window, cx);
                if let Some(panel) = self
                    .panes
                    .get(&route.pane_key())
                    .and_then(|v| v.agent.as_ref())
                {
                    panel.update(cx, |panel, cx| {
                        panel.launch = Some(pending.launch);
                        cx.notify();
                    });
                }
                opened = true;
            }
        }
        if opened
            && self.profile_picker.is_none()
            && self.rename.is_none()
            && self.pending_close.is_none()
        {
            self.focus_current(window, cx);
        }
    }

    fn agent_tab(&self, view: &PaneView, cx: &App) -> Option<(Endpoint, Tab)> {
        let route = &view.route;
        let endpoint = endpoint(self.model.as_ref()?, route)?;
        let panel = view.agent.as_ref().map(|p| p.read(cx));
        // The host finds the session of each terminal. Only a choice of the
        // user has to be passed on.
        let link = panel.and_then(|p| p.picked()).map(worker::Target::manual);
        let tab = Tab {
            route: view.agent_route.clone(),
            shell: endpoint.pid(),
            picker: false,
            link,
        };
        Some((endpoint, tab))
    }

    /// Pass each open chat what its terminal reports about itself.
    pub(in crate::workspace) fn follow_agent_terminals(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self
            .panes
            .values()
            .filter_map(|view| Some((view.agent.clone()?, self.reported(&view.route))))
            .collect::<Vec<_>>();
        for (panel, (title, status)) in open {
            panel.update(cx, |panel, cx| {
                panel.observe_terminal(title, status, window, cx)
            });
        }
    }

    pub(super) fn reported(&self, route: &TerminalToken) -> live::Reported {
        let Some(source) = self.model_for_source(route.source_token().source_id()) else {
            return (None, None);
        };
        // Its Screen need not be the one in sight.
        let screen = source.screen_for(route.pane_id());
        let screen = screen.and_then(|id| source.screen(id)?.snapshot());
        let title = screen.and_then(|state| {
            let mut panes = state.panes.iter();
            let (_, pane) = panes.find(|(id, _)| id.as_str() == route.pane_id())?;
            pane.title.clone()
        });
        let status = source.session_program_status(route.session_id()).cloned();
        (title, status)
    }

    /// The text of a terminal is only read while its host asks for it.
    fn terminal_facts(&mut self, view: &PaneKey, cx: &mut Context<Self>) -> Option<Facts> {
        let view = self.panes.get(view)?;
        let (title, status) = self.reported(&view.route);
        let mut facts = live::facts_of(title.as_deref(), status.as_ref());
        let route = &view.agent_route;
        let asks = self
            .agents
            .sources
            .get(&view.route.source_token())
            .is_some_and(|s| {
                let mut rows = s.index.rows.iter();
                rows.any(|r| r.compare && &r.tab.route == route)
            });
        if !asks {
            self.agents.screens.remove(route);
            return Some(facts);
        }
        let recent = self
            .agents
            .screens
            .get(route)
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(3));
        facts.screen = match recent {
            Some((_, text)) => text.clone(),
            None => {
                let screen = view.terminal.update(cx, |t, _| t.screen());
                let text = screen.map(|s| s.rows.join("\n"));
                let now = std::time::Instant::now();
                self.agents
                    .screens
                    .insert(route.clone(), (now, text.clone()));
                text
            }
        };
        Some(facts)
    }

    pub(in crate::workspace) fn sync_agents(&mut self, cx: &mut Context<Self>) {
        if !self.tab_prefs.agents {
            self.agents = Agents::default();
            return;
        }
        let routes: HashSet<_> = self.panes.values().map(|view| &view.agent_route).collect();
        self.agents.known.retain(|route, _| routes.contains(route));
        // Never send another source's process IDs, links or query to a host.
        let mut queries = HashMap::<SourceToken, (Endpoint, Query)>::new();
        let keys = self.panes.keys().cloned().collect::<Vec<_>>();
        for key in keys {
            let facts = self.terminal_facts(&key, cx);
            let Some(view) = self.panes.get(&key) else {
                continue;
            };
            let Some((endpoint, tab)) = self.agent_tab(view, cx) else {
                let model = self.model.as_ref();
                let missing = model.and_then(|model| link::missing(model, &view.route));
                if missing == Some(link::Loss::Helper) {
                    self.agents.known.remove(&view.agent_route);
                }
                continue;
            };
            if tab.shell.is_none() && tab.link.is_none() && !self.agents.open {
                continue;
            }
            let (_, query) = queries.entry(view.route.source_token()).or_insert_with(|| {
                let query = Query {
                    open: self.agents.open,
                    ..Query::default()
                };
                (endpoint, query)
            });
            query
                .facts
                .extend(facts.map(|facts| (tab.route.clone(), facts)));
            query.tabs.push(tab);
        }
        self.agents
            .sources
            .retain(|source, _| queries.contains_key(source));
        for (source, (endpoint, mut query)) in queries {
            query.tabs.sort_by(|a, b| a.route.cmp(&b.route));
            if let Some(tx) = self
                .agents
                .sources
                .get(&source)
                .and_then(|sub| sub.query.as_ref())
                .filter(|tx| !tx.is_closed())
            {
                tx.send_if_modified(|old| {
                    if *old == query {
                        false
                    } else {
                        *old = query;
                        true
                    }
                });
                continue;
            }
            let Some(hub) = endpoint.hub(cx) else {
                continue;
            };
            let (query, mut updates) = hub.index(query);
            let reader = cx.spawn(async move |owner, cx| {
                let mut closed = false;
                while !closed {
                    closed = updates.changed().await.is_err();
                    let index = if closed {
                        Arc::new(Index {
                            failed: true,
                            ..Default::default()
                        })
                    } else {
                        updates.borrow_and_update().clone()
                    };
                    let noted = owner.update(cx, |this, cx| {
                        if let Some(sub) = this.agents.sources.get_mut(&source) {
                            sub.index = index;
                            this.note_agents(source);
                            cx.notify();
                        }
                        // A host asks for the text of a terminal in its answer.
                        let asks = |s: &Subscription| s.index.rows.iter().any(|r| r.compare);
                        if this.agents.sources.get(&source).is_some_and(asks) {
                            this.sync_agents(cx);
                        }
                    });
                    if noted.is_err() {
                        return;
                    }
                }
                // Mostly another one follows at once and takes the place of this.
                cx.background_executor().timer(SETTLES).await;
                let _ = owner.update(cx, |this, cx| {
                    let views = this.panes.values();
                    for view in views.filter(|view| view.route.source_token() == source) {
                        this.agents.known.remove(&view.agent_route);
                    }
                    cx.notify();
                });
            });
            let settles = cx.spawn(async move |owner, cx| {
                cx.background_executor().timer(SETTLES).await;
                let _ = owner.update(cx, |this, cx| {
                    if let Some(sub) = this.agents.sources.get_mut(&source) {
                        sub.settled = true;
                        this.note_agents(source);
                        cx.notify();
                    }
                });
            });
            self.agents.sources.insert(
                source,
                Subscription {
                    query: Some(query),
                    _reader: Some(reader),
                    _settles: Some(settles),
                    ..Default::default()
                },
            );
        }
    }

    pub(in crate::workspace) fn toggle_agents_overview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tab_prefs.agents {
            return;
        }
        if self.agents.open {
            self.open_agents(false, cx);
            self.focus_current(window, cx);
            return;
        }
        if !self.drawer_visible && !self.drawer_overlay_open {
            self.open_drawer_overlay(cx);
            self.agents.revealed_drawer = true;
        }
        self.open_agents(true, cx);
    }

    fn open_agents(&mut self, open: bool, cx: &mut Context<Self>) {
        if !open && std::mem::take(&mut self.agents.revealed_drawer) {
            self.close_drawer_overlay(cx);
        }
        if open {
            Helper::try_again(cx);
        }
        self.agents.open = open;
        self.sync_agents(cx);
        cx.notify();
    }

    /// A tab that was opened with an agent opens its chat itself.
    pub(super) fn expects_agent_tab(&self, route: &TerminalToken) -> bool {
        let source = route.source_token();
        let mut pending = self.agents.pending.iter();
        pending.any(|p| p.source == source && p.pane == route.pane_id())
    }

    pub(super) fn detected_agent(&self, view: &PaneView, cx: &App) -> Option<&Row> {
        if view.show_agent {
            return None;
        }
        let row = self.known_agent_row(view)?;
        let tab = self.agent_tab(view, cx);
        tab.is_none_or(|(_, tab)| row.tab == tab).then_some(row)
    }

    /// The agent of this terminal, also while its host is away and until it
    /// knows as much again.
    fn known_agent_row(&self, view: &PaneView) -> Option<&Row> {
        self.agents.known.get(&view.agent_route)
    }

    /// How many agents there are, and how many of them need somebody. A loss
    /// that nobody is told about changes neither.
    pub(super) fn agent_numbers(&self) -> (usize, usize) {
        let views = self.panes.values();
        let views = views.filter(|v| !self.is_told_away(v.route.source_token().source_id()));
        let known = views.filter_map(|view| self.known_agent_row(view));
        let groups: Vec<_> = known.map(group).collect();
        (groups.len(), groups.iter().filter(|g| **g == 0).count())
    }

    /// Take over what a host says about the agents of its terminals. The first
    /// answers on a connection can be about fewer terminals and say less.
    fn note_agents(&mut self, source: SourceToken) {
        let Some(sub) = self.agents.sources.get(&source) else {
            return;
        };
        let index = sub.index.clone();
        let sure = sub.settled && index.ready;
        let views = self.panes.values();
        for view in views.filter(|view| view.route.source_token() == source) {
            let known = &mut self.agents.known;
            let route = &view.agent_route;
            match index.rows.iter().find(|row| row.tab.route == *route) {
                Some(row) if sure || !known.get(route).is_some_and(|k| says_less(row, k)) => {
                    known.insert(route.clone(), row.clone());
                }
                None if sure => {
                    known.remove(route);
                }
                _ => {}
            }
        }
    }

    /// Whether an agent runs in this terminal. `None` while its host has no
    /// answer, and where nobody can ask since its process is not known.
    pub(super) fn agent_runs(&self, view: &PaneView) -> Option<bool> {
        let source = self.agents.sources.get(&view.route.source_token())?;
        let index = Some(&source.index).filter(|i| !i.failed)?;
        // A CLI is there before its sessions are listed.
        let runs = self.agent_row(view).is_some();
        let shell = || endpoint(self.model.as_ref()?, &view.route)?.pid();
        (runs || (index.ready && shell().is_some())).then_some(runs)
    }

    /// What the overview says about the agent of this terminal.
    pub(super) fn agent_row(&self, view: &PaneView) -> Option<&Row> {
        let source = self.agents.sources.get(&view.route.source_token())?;
        let mut rows = source.index.rows.iter();
        rows.find(|r| r.tab.route == view.agent_route)
    }

    /// The agent in the foreground of a terminal, whichever surface it shows.
    pub(in crate::workspace) fn pane_agent<'a>(
        &'a self,
        pane: &PaneKey,
        cx: &'a App,
    ) -> Option<&'a str> {
        let view = self.panes.get(pane)?;
        // The host says nothing to a chat that rests.
        let panel = view.agent.as_ref().map(|panel| panel.read(cx));
        let panel = panel.filter(|panel| view.show_agent && panel.resume.is_none());
        if let Some(cli) = panel.and_then(|panel| panel.cli()) {
            return Some(cli);
        }
        let row = self.known_agent_row(view)?;
        Some(row.backend.as_str()).filter(|cli| !cli.is_empty())
    }

    /// Whether the pane's terminal has an agent whose chat can be shown, or
    /// shows it.
    pub(in crate::workspace) fn has_chat(&self, view: &PaneView, cx: &App) -> bool {
        self.agent_current(&view.route)
            && (view.show_agent
                || self.detected_agent(view, cx).is_some()
                || (view.agent.as_ref()).is_some_and(|p| p.read(cx).launch.is_some()))
    }

    pub(in crate::workspace) fn agent_strip(
        &self,
        view: &PaneView,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        // No bar for an instant, before the chat and beside `claude --version`.
        let soon = match view.agent_start {
            Start::Opening | Start::New { brief: true, .. } => true,
            Start::New { .. } | Start::Steady | Start::Preparing { .. } => {
                self.tab_prefs.agent_chat == Some(true)
            }
            _ => false,
        };
        if view.show_agent || soon || !self.tab_prefs.agents {
            return None;
        }
        let row = self.detected_agent(view, cx);
        let launch = view.agent.as_ref().and_then(|p| p.read(cx).launch);
        let backend = row
            .map(|r| r.backend.as_str())
            .or_else(|| launch.map(|l| l.cli.id()))?;
        let (_, status) = self.reported(&view.route);
        let state = strip_state(row, status.as_ref(), cx);
        let session = row.and_then(|r| r.session.as_ref());
        let own = row.is_some_and(|r| r.tab.link.is_none());
        let source = self.model_for_source(view.route.source_token().source_id());
        let host = source.and_then(SourceWorkspace::target);
        let owner = cx.entity().downgrade();
        Some(Fitting::new(1, |words| {
            let session = session.map(|s| (s, own));
            let backend = Some(backend);
            chat::agent_header(
                backend,
                state.clone(),
                session,
                launch,
                host,
                words == 0,
                cx,
            )
            .debug_selector(|| "agent-strip".into())
            .child(mode_switch(
                owner.clone(),
                &view.route,
                false,
                SwitchSize::new(words == 0),
                cx,
            ))
        }))
    }

    fn current_agent_row(
        &self,
        source: SourceToken,
        tab: &Tab,
        cx: &App,
    ) -> Option<(ScreenKey, TerminalToken, String, String)> {
        let model = self.model.as_ref()?;
        let origin = model.source(source.source_id())?;
        let view = self
            .panes
            .values()
            .find(|view| view.route.source_token() == source && view.agent_route == tab.route)?;
        let route = &view.route;
        if self.agent_tab(view, cx)?.1 != *tab {
            return None;
        }
        let key = origin.screen_key(origin.screen_for(route.pane_id())?);
        let opened = model.opened();
        let (i, screen) = opened.iter().enumerate().find(|(_, s)| s.key() == &key)?;
        let label = screen
            .name()
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Screen {}", i + 1));
        let state = origin.screen(key.screen_id())?.snapshot()?;
        let title = state
            .panes
            .iter()
            .find(|(id, _)| id.as_str() == route.pane_id())?
            .1
            .title
            .as_deref()
            .unwrap_or("Terminal");
        let label = match origin.target() {
            Some(target) => format!("{} · {}", hosts::display(target), hosts::display(&label)),
            None => hosts::display(&label),
        };
        Some((key, route.clone(), label, hosts::display(title)))
    }

    fn jump_agent(
        &mut self,
        source: SourceToken,
        tab: &Tab,
        destination: Option<&Address>,
        terminal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((screen, route, _, _)) = self.current_agent_row(source, tab, cx) else {
            return;
        };
        let Some(subscription) = self.agents.sources.get(&source) else {
            return;
        };
        let Some(row) = subscription
            .index
            .rows
            .iter()
            .find(|r| &r.tab == tab && r.session.as_ref().map(|s| &s.address) == destination)
        else {
            return;
        };
        let chat = !terminal && row.session.is_some();
        if self.execution_token(screen.source_id()) != Some(route.source_token())
            || self.pending_close.is_some()
        {
            return;
        }
        self.open_agents(false, cx);
        self.close_drawer_panel(window, cx);
        if self.destination != Destination::Screens || self.template_dialog.is_some() {
            return;
        }
        if self
            .panes
            .get(&route.pane_key())
            .is_some_and(|v| v.show_agent != chat)
        {
            self.toggle_agent_surface(&route, window, cx);
        }
        if self.current_screen_key().as_ref() == Some(&screen) {
            self.select(route.pane_id(), window, cx);
        } else {
            self.switch_screen_key(screen.clone(), window, cx);
            self.send_captured(
                route.source_token(),
                Command::Select {
                    screen,
                    pane: route.pane_id().to_owned(),
                },
                cx,
            );
        }
        self.close_drawer_overlay(cx);
    }

    pub(in crate::workspace) fn agents_navigation(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let open = self.agents.open;
        let failed = self.agents.sources.values().any(|s| s.index.failed);
        let loading = self
            .agents
            .sources
            .values()
            .any(|s| !s.index.ready && !s.index.failed);
        let mut rows = self
            .agents
            .sources
            .iter()
            .flat_map(|(&source, sub)| sub.index.rows.iter().map(move |row| (source, row)))
            .filter_map(|(source, r)| {
                let (_, _, screen, title) = self.current_agent_row(source, &r.tab, cx)?;
                Some((source, r, screen, title))
            })
            .collect::<Vec<_>>();
        rows.sort_by_cached_key(|(_, r, _, _)| {
            (group(r), std::cmp::Reverse(timestamp(r.at.as_deref())))
        });
        let (count, waits) = self.agent_numbers();
        let trigger = self
            .drawer_nav_item(
                "drawer-agents",
                drawer::NavItem {
                    icon: IconName::Bot,
                    label: "Agents",
                    active: open,
                    shortcut: (count > 0)
                        .then(|| {
                            SharedString::from(if waits > 0 {
                                format!("{waits} waiting")
                            } else {
                                count.to_string()
                            })
                        })
                        .or_else(|| drawer::nav_shortcut(KeyCommand::Agents, cx)),
                },
                window,
                cx,
            )
            .accessibility_label("Agent terminals")
            .selected(open)
            .debug_selector(|| "drawer-agents".into());
        let weak = cx.entity().downgrade();
        let owner = self.lifecycle_token();
        let content = if open {
            let muted = cx.theme().muted_foreground;
            let mut list = div()
                .id("agents-list")
                .flex()
                .flex_col()
                .gap_1()
                .min_h_0()
                .overflow_y_scroll();
            if failed {
                list = list.child(
                    div()
                        .px_2()
                        .text_sm()
                        .text_color(cx.theme().warning)
                        .child("Agent status unavailable"),
                );
            }
            if rows.is_empty() {
                let text = if loading {
                    "Looking for agents…".to_owned()
                } else {
                    agent_tooltip(
                        "Start Claude Code, Codex or Antigravity in any terminal",
                        cx,
                    )
                };
                list = list.child(div().p_3().text_sm().text_color(muted).child(text));
            }
            let mut section = None;
            for (source, row, screen, title) in rows {
                let kind = group(row);
                let (heading, color) = match kind {
                    0 => ("Needs you", cx.theme().warning),
                    1 => ("Working", cx.theme().info),
                    2 => ("Recent", cx.theme().success),
                    _ => ("Other", muted),
                };
                if section != Some(kind) {
                    section = Some(kind);
                    list = list.child(
                        div()
                            .flex_none()
                            .px_2()
                            .pt_2()
                            .pb_1()
                            .text_xs()
                            .text_color(muted)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(heading),
                    );
                }
                let tab = row.tab.clone();
                let address = row.session.as_ref().map(|s| s.address.clone());
                let terminal = kind == 3;
                let tip = if terminal {
                    "Open terminal"
                } else {
                    "Open chat"
                };
                let title = format!("{screen}  /  {title}");
                let detail = match (&row.session, row.shown) {
                    (Some(s), _) => status(s),
                    (None, Some(Shown::List)) => "Session list".to_owned(),
                    (None, Some(Shown::New)) => "New conversation".to_owned(),
                    (None, _) => "Open".to_owned(),
                };
                let time = timestamp(row.at.as_deref()).and_then(|t| {
                    if t.date() == worker::local_time(OffsetDateTime::now_utc()).date() {
                        t.format(format_description!("[hour]:[minute]")).ok()
                    } else {
                        t.format(format_description!("[day] [month repr:short]"))
                            .ok()
                    }
                });
                let agent = chat::backend_name(&row.backend);
                let mut body = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .size(chrome_rems(7.))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(color),
                            )
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(agent))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(if kind == 0 { color } else { muted })
                                    .child(detail),
                            )
                            .when_some(time, |d, t| {
                                d.child(div().text_xs().text_color(muted).child(t))
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(title.clone()),
                    );
                if let Some(preview) = row.preview.as_ref() {
                    body = body.child(div().truncate().child(preview.clone()));
                }
                let primary = Button::new(SharedString::from(format!("agents-row-{}", tab.route)))
                    .debug_selector(|| "agents-jump".into())
                    .ghost()
                    .flex_1()
                    .min_w_0()
                    .h(chrome_rems(if row.preview.is_some() { 82. } else { 60. }))
                    .px_2()
                    .accessibility_label(format!("{tip} · {agent} · {title}"))
                    .tooltip(tip)
                    .child(body)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.jump_agent(source, &tab, address.as_ref(), terminal, window, cx);
                    }));
                let tab = row.tab.clone();
                let address = row.session.as_ref().map(|s| s.address.clone());
                list = list.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .gap_1()
                        .child(primary)
                        .child(
                            Button::new(SharedString::from(format!(
                                "agents-terminal-{}",
                                tab.route
                            )))
                            .ghost()
                            .small()
                            .icon(Icon::new(IconName::Terminal))
                            .accessibility_label("Open terminal")
                            .tooltip("Open terminal")
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.jump_agent(
                                        source,
                                        &tab,
                                        address.as_ref(),
                                        true,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        ),
                );
            }
            div()
                .debug_selector(|| "agents-overview".into())
                .flex()
                .flex_col()
                .p_2()
                .w(chrome_rems(390.))
                .max_w(window.viewport_size().width - px(24.))
                .max_h(window.viewport_size().height * 0.68)
                .rounded_xl()
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .shadow_lg()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px_2()
                        .py_2()
                        .gap_2()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(Icon::new(IconName::Bot).size(chrome_rems(17.)))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("Agents"))
                        .child(
                            div()
                                .ml_auto()
                                .text_xs()
                                .text_color(muted)
                                .child("This window"),
                        ),
                )
                .child(list)
        } else {
            div()
        };
        Popover::new("agents")
            .anchor(Anchor::BottomLeft)
            .open(open)
            .trigger(trigger)
            .on_open_change(move |open, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.lifecycle_token() == owner {
                        this.open_agents(*open, cx);
                    }
                });
            })
            .content(move |_, _, _| content)
    }
}

/// The agent of the fixtures, or another one with the same number.
#[cfg(all(test, feature = "ui-test-support"))]
pub(in crate::workspace) fn fixture_process(start: u64) -> worker::Identity {
    serde_json::from_value(serde_json::json!({"pid": 40, "start": start})).unwrap()
}

#[cfg(all(test, feature = "ui-test-support"))]
impl Workspace {
    /// The answer of a host that finds no agent.
    pub(in crate::workspace) fn fixture_no_agents(&mut self, cx: &mut Context<Self>) {
        self.fixture_running(&[], false, cx);
    }

    /// The hosts know this conversation in the terminals of their agents.
    pub(in crate::workspace) fn fixture_conversation(&mut self, id: &str, cx: &mut Context<Self>) {
        let address = Address::new("claude", id).unwrap();
        let session = Session::new(address, SessionState::new(Status::Idle));
        for source in self.agents.sources.values_mut() {
            for row in &mut Arc::get_mut(&mut source.index).unwrap().rows {
                row.session = Some(session.clone());
            }
        }
        self.answered(cx);
    }

    /// The agents in these terminals have no conversation yet.
    pub(in crate::workspace) fn fixture_new(&mut self, cx: &mut Context<Self>) {
        for source in self.agents.sources.values_mut() {
            for row in &mut Arc::get_mut(&mut source.index).unwrap().rows {
                (row.shown, row.session) = (Some(Shown::New), None);
            }
        }
        self.answered(cx);
    }

    /// The window hears about these answers as about any other.
    fn answered(&mut self, cx: &mut Context<Self>) {
        for source in self.agents.sources.keys().copied().collect::<Vec<_>>() {
            self.note_agents(source);
        }
        cx.notify();
    }

    /// An answer of a host that nobody else gives.
    fn fixture_answer(rows: Vec<Row>, cx: &mut Context<Self>) -> Subscription {
        let (query, asked) = watch::channel(Query::default());
        Subscription {
            query: Some(query),
            index: Arc::new(Index {
                ready: true,
                rows,
                ..Default::default()
            }),
            settled: true,
            _reader: Some(cx.spawn(async move |_, _| {
                let _asked = asked;
                std::future::pending().await
            })),
            _settles: None,
        }
    }

    /// The hosts name an agent in these panes, started for its interface, and
    /// none in the others.
    pub(in crate::workspace) fn fixture_running(
        &mut self,
        panes: &[&str],
        fresh: bool,
        cx: &mut Context<Self>,
    ) {
        self.fixture_running_on(panes, Some(fresh), cx);
    }

    /// None for a host that does not say whether the agents have just started.
    pub(in crate::workspace) fn fixture_running_on(
        &mut self,
        panes: &[&str],
        fresh: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let mut sources = HashMap::<SourceToken, Vec<Row>>::new();
        for view in self.panes.values() {
            let rows = sources.entry(view.route.source_token()).or_default();
            if !panes.contains(&view.route.pane_id()) {
                continue;
            }
            rows.push(Row {
                tab: self.agent_tab(view, cx).unwrap().1,
                shown: None,
                compare: false,
                interactive: true,
                fresh,
                process: Some(fixture_process(123)),
                backend: "claude".into(),
                session: None,
                at: None,
                preview: None,
            });
        }
        for (source, rows) in sources {
            let answer = Self::fixture_answer(rows, cx);
            self.agents.sources.insert(source, answer);
        }
        self.answered(cx);
    }

    /// The agent of the fixture was started for its interface.
    pub(in crate::workspace) fn fixture_interactive_agent(&mut self, cx: &mut Context<Self>) {
        for source in self.agents.sources.values_mut() {
            let rows = source.index.rows.iter().cloned();
            let rows = rows.map(|row| Row {
                interactive: true,
                fresh: Some(true),
                ..row
            });
            source.index = Arc::new(Index {
                // Its sessions are not listed yet.
                ready: false,
                rows: rows.collect(),
                ..Default::default()
            });
        }
        self.answered(cx);
    }

    pub(in crate::workspace) fn fixture_agents_menu(
        &mut self,
        pane: &str,
        open: bool,
        cx: &mut Context<Self>,
    ) {
        let view = self
            .panes
            .values()
            .find(|view| view.route.pane_id() == pane)
            .unwrap();
        let (_, tab) = self.agent_tab(view, cx).unwrap();
        assert!(tab.link.is_none());
        let source = view.route.source_token();
        let rows = vec![Row {
            tab,
            shown: None,
            compare: false,
            interactive: false,
            fresh: None,
            process: None,
            backend: "codex".into(),
            session: None,
            at: None,
            preview: None,
        }];
        self.agents = Agents {
            open,
            sources: HashMap::from([(source, Self::fixture_answer(rows, cx))]),
            ..Default::default()
        };
        self.answered(cx);
    }
}

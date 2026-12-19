//! Window-local navigation. Process hints never become native session links.
use super::*;
use tokio::sync::watch;
use worker::{Index, Query, Row, Tab};

struct PendingChat {
    launch: AgentLaunch,
    source: SourceToken,
    screen: String,
    pane: String,
    requested: std::time::Instant,
}

#[derive(Default)]
pub(in crate::workspace) struct Agents {
    open: bool,
    pending: Vec<PendingChat>,
    query: Option<watch::Sender<Query>>,
    index: Arc<Index>,
    reader: Option<Task<()>>,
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
            let Some(local) = self.local_model() else {
                continue;
            };
            if local.source_token() != pending.source || pending.requested.elapsed().as_secs() >= 60
            {
                continue;
            }
            let route = local
                .terminal_token(&pending.pane)
                .filter(|route| local.session_ready(route.session_id()));
            let Some(route) = route else {
                self.agents.pending.push(pending);
                continue;
            };
            if local.screen_for(&pending.pane) != Some(&pending.screen) {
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

    fn agent_tab(&self, view: &PaneView, cx: &App) -> Option<Tab> {
        let local = self.local_model()?;
        let route = &view.route;
        if !local.accepts_terminal(route) || !local.session_ready(route.session_id()) {
            return None;
        }
        let panel = view.agent.as_ref().map(|p| p.read(cx));
        // An automatic link belongs to the live chat. Back in the terminal,
        // report the current process even after the previous CLI has exited.
        let link = panel
            .and_then(|p| p.frame.target.clone())
            .filter(|t| view.show_agent || !t.automatic());
        Some(Tab {
            route: view.agent_route.clone(),
            shell: local.local_shell_pid(route),
            picker: view.show_agent && panel.is_some_and(|p| p.frame.ready && link.is_none()),
            link,
        })
    }

    fn agent_query(&self, cx: &App) -> Query {
        let mut tabs = self
            .panes
            .values()
            .filter_map(|p| self.agent_tab(p, cx))
            .filter(|t| t.shell.is_some() || t.link.is_some() || self.agents.open)
            .collect::<Vec<_>>();
        tabs.sort_by(|a, b| a.route.cmp(&b.route));
        Query {
            open: self.agents.open,
            tabs,
        }
    }

    pub(in crate::workspace) fn sync_agents(&mut self, cx: &mut Context<Self>) {
        let query = self.agent_query(cx);
        if let Some(tx) = self.agents.query.as_ref().filter(|tx| !tx.is_closed()) {
            tx.send_if_modified(|old| {
                if *old == query {
                    false
                } else {
                    *old = query;
                    true
                }
            });
        } else if !query.tabs.is_empty() {
            let (query, mut updates) = cx.default_global::<Hub>().0.index(query);
            self.agents.query = Some(query);
            self.agents.reader = Some(cx.spawn(async move |owner, cx| {
                while updates.changed().await.is_ok() {
                    let index = updates.borrow_and_update().clone();
                    if owner
                        .update(cx, |this, cx| {
                            this.agents.index = index;
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                let _ = owner.update(cx, |this, cx| {
                    this.agents.index = Arc::new(Index {
                        failed: true,
                        ..Default::default()
                    });
                    cx.notify();
                });
            }));
        }
    }

    fn open_agents(&mut self, open: bool, cx: &mut Context<Self>) {
        self.agents.open = open;
        self.sync_agents(cx);
        cx.notify();
    }

    fn detected_agent(&self, view: &PaneView, cx: &App) -> Option<&Row> {
        if view.show_agent {
            return None;
        }
        let tab = self.agent_tab(view, cx)?;
        self.agents.index.rows.iter().find(|r| r.tab == tab)
    }

    pub(in crate::workspace) fn needs_agent_picker(&self, view: &PaneView, cx: &App) -> bool {
        !view.show_agent
            && self.detected_agent(view, cx).is_none()
            && view
                .agent
                .as_ref()
                .and_then(|p| p.read(cx).launch)
                .is_none()
    }

    pub(in crate::workspace) fn agent_strip(
        &self,
        view: &PaneView,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if view.show_agent {
            return None;
        }
        let row = self.detected_agent(view, cx);
        let launch = view.agent.as_ref().and_then(|p| p.read(cx).launch);
        let backend = row
            .map(|r| r.backend.as_str())
            .or_else(|| launch.map(|l| l.cli.id()))?;
        let manual = row
            .and_then(|r| r.tab.link.as_ref())
            .is_some_and(|t| !t.automatic());
        Some(
            chat::agent_header(
                Some(backend),
                row.and_then(|r| r.session.as_ref()),
                manual,
                launch,
                compact,
                cx,
            )
            .debug_selector(|| "agent-strip".into())
            .child(mode_switch(
                cx.entity().downgrade(),
                &view.route,
                false,
                compact,
            )),
        )
    }

    fn current_agent_row(
        &self,
        tab: &Tab,
        cx: &App,
    ) -> Option<(ScreenKey, TerminalToken, String, String)> {
        let model = self.model.as_ref()?;
        let local = model.local_source();
        let view = self
            .panes
            .values()
            .find(|view| view.agent_route == tab.route)?;
        let route = &view.route;
        if self.agent_tab(view, cx).as_ref() != Some(tab) {
            return None;
        }
        let key = local.screen_key(local.screen_for(route.pane_id())?);
        let opened = model.opened();
        let (i, screen) = opened.iter().enumerate().find(|(_, s)| s.key() == &key)?;
        let label = screen
            .name()
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Screen {}", i + 1));
        let state = local.screen(key.screen_id())?.snapshot()?;
        let title = state
            .panes
            .iter()
            .find(|(id, _)| id.as_str() == route.pane_id())?
            .1
            .title
            .as_deref()
            .unwrap_or("Terminal");
        Some((
            key,
            route.clone(),
            hosts::display(&label),
            hosts::display(title),
        ))
    }

    fn jump_agent(
        &mut self,
        tab: &Tab,
        destination: Option<&Address>,
        terminal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((screen, route, _, _)) = self.current_agent_row(tab, cx) else {
            return;
        };
        let Some(row) = self
            .agents
            .index
            .rows
            .iter()
            .find(|r| &r.tab == tab && r.session.as_ref().map(|s| &s.address) == destination)
        else {
            return;
        };
        let chat = !terminal && row.session.as_ref().is_some_and(|s| !waiting(s));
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
        let index = &self.agents.index;
        let mut rows = index
            .rows
            .iter()
            .filter_map(|r| {
                let (_, _, screen, title) = self.current_agent_row(&r.tab, cx)?;
                Some((r, screen, title))
            })
            .collect::<Vec<_>>();
        rows.sort_by_cached_key(|(r, _, _)| {
            (group(r), std::cmp::Reverse(timestamp(r.at.as_deref())))
        });
        let count = rows.len();
        let waits = rows.iter().filter(|(r, _, _)| group(r) == 0).count();
        let trigger = self
            .drawer_nav_item(
                "drawer-agents",
                drawer::NavItem {
                    icon: IconName::Bot,
                    label: "Agents",
                    active: open,
                    shortcut: (count > 0).then(|| {
                        SharedString::from(if waits > 0 {
                            format!("{waits} waiting")
                        } else {
                            count.to_string()
                        })
                    }),
                },
                window,
                cx,
            )
            .accessibility_label("Local agent terminals")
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
            if index.failed {
                list = list.child(
                    div()
                        .px_2()
                        .text_sm()
                        .text_color(cx.theme().warning)
                        .child("Agent status unavailable"),
                );
            }
            if rows.is_empty() {
                let text = if !index.ready && !index.failed {
                    "Looking for local agents…"
                } else {
                    "No agent terminals found. Start a CLI in a local tab or use the chat icon on the tab to link a session."
                };
                list = list.child(div().p_3().text_sm().text_color(muted).child(text));
            }
            let mut section = None;
            for (row, screen, title) in rows {
                let kind = group(row);
                let (heading, color) = match kind {
                    0 => ("Needs you", cx.theme().warning),
                    1 => ("Working", cx.theme().info),
                    2 => ("Recent", cx.theme().success),
                    _ => ("Terminal only", muted),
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
                let terminal = kind == 0 || kind == 3;
                let tip = if terminal {
                    "Open terminal"
                } else {
                    "Open chat"
                };
                let manual = tab.link.as_ref().is_some_and(|t| !t.automatic());
                let title = if manual {
                    format!("Manual link  ·  {screen}  /  {title}")
                } else {
                    format!("{screen}  /  {title}")
                };
                let detail = row
                    .session
                    .as_ref()
                    .map(|s| status(s, None))
                    .unwrap_or_else(|| "Unlinked CLI".to_owned());
                let time = timestamp(row.at.as_deref()).map(|t| {
                    t.format(if t.date_naive() == Local::now().date_naive() {
                        "%H:%M"
                    } else {
                        "%d %b"
                    })
                    .to_string()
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
                        this.jump_agent(&tab, address.as_ref(), terminal, window, cx);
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
                                    this.jump_agent(&tab, address.as_ref(), true, window, cx);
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

#[cfg(all(test, feature = "ui-test-support"))]
impl Workspace {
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
        let tab = self.agent_tab(view, cx).unwrap();
        assert!(tab.link.is_none());
        self.agents = Agents {
            open,
            index: Arc::new(Index {
                ready: true,
                rows: vec![Row {
                    tab,
                    backend: "codex".into(),
                    session: None,
                    at: None,
                    preview: None,
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        cx.notify();
    }
}

//! An alternative surface for a live local terminal. Its subscription and
//! terminal entity remain owned by PaneView in both modes.
mod chat;
mod menu;
use super::*;
use agentctl_protocol::{
    ActivityStatus, Address, AuthorKind, ConversationRole, Entry, Phase, ReceiveMode, Session,
    StateSource, Status,
};
use chrono::{DateTime, Local};
use gpui_kit::base::Selectable as _;
use gpui_kit::component::button::ButtonGroup;
use gpui_kit::component::input::{Textarea, TextareaState};
pub(super) use menu::Agents;
use splitty_client_core::agent as worker;
use splitty_client_core::shell_profiles::AgentLaunch;
#[cfg(all(test, feature = "ui-test-support"))]
pub(super) use worker::Request as TestRequest;
use worker::{waiting, Frame, Request};

struct Hub(worker::Hub);
impl Global for Hub {}

impl Default for Hub {
    fn default() -> Self {
        #[cfg(test)]
        let hub = worker::Hub::start_fake();
        #[cfg(all(target_os = "linux", not(test)))]
        let hub = worker::Hub::start();
        #[cfg(all(windows, not(test)))]
        let hub = worker::Hub::start_wsl(crate::startup::agent_command());
        Self(hub)
    }
}

fn mode_switch(
    owner: WeakEntity<Workspace>,
    route: &TerminalToken,
    chat: bool,
    compact: bool,
) -> ButtonGroup {
    let button = |show_agent: bool, label: &'static str, icon: IconName| {
        let route = route.clone();
        let owner = owner.clone();
        Button::new(label)
            .icon(Icon::new(icon))
            .when(!compact, |b| b.label(label))
            .accessibility_label(format!("Show {label}"))
            .tooltip(if show_agent {
                "Open agent chat"
            } else {
                "Show terminal"
            })
            .selected(chat == show_agent)
            .when(show_agent != chat, |b| {
                b.debug_selector(move || {
                    if show_agent {
                        "agent-toggle".into()
                    } else {
                        "agent-back".into()
                    }
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = owner.update(cx, |workspace, cx| {
                        if workspace
                            .panes
                            .get(&route.pane_key())
                            .is_some_and(|p| p.route == route && p.show_agent != show_agent)
                        {
                            workspace.switch_agent(&route, window, cx);
                        }
                    });
                })
            })
    };
    ButtonGroup::new(SharedString::from(format!(
        "agent-mode-{}",
        route.pane_key()
    )))
    .small()
    .child(button(false, "Terminal", IconName::Terminal))
    .child(button(true, "Chat", IconName::MessageSquare))
}

impl Workspace {
    // When no agent can be detected, keep the manual picker reachable.
    pub(super) fn agent_toggle(&self, view: &PaneView, cx: &mut Context<Self>) -> Button {
        let route = view.route.clone();
        Button::new(SharedString::from(format!("agent-{}", route.pane_key())))
            .debug_selector(|| "agent-toggle".into())
            .icon(Icon::new(IconName::MessageSquare))
            .accessibility_label("Open agent chat")
            .tooltip("Open agent chat or link a session")
            .ghost()
            .xsmall()
            .ml_1()
            .focus_ring(focus_visible(cx))
            .disabled(!self.agent_current(&route))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.switch_agent(&route, window, cx);
            }))
    }

    fn agent_current(&self, route: &TerminalToken) -> bool {
        self.model.as_ref().is_some_and(|window| {
            window.local_source().source_token() == route.source_token()
                && window.accepts_terminal(route)
        }) && self.visible.contains(&route.pane_key())
            && self.destination == Destination::Screens
    }

    fn switch_agent(&mut self, route: &TerminalToken, window: &mut Window, cx: &mut Context<Self>) {
        if !self.agent_current(route) {
            return;
        }
        self.focus(route.pane_id(), cx);
        self.toggle_agent_surface(route, window, cx);
        self.focus_current(window, cx);
    }

    fn toggle_agent_surface(
        &mut self,
        route: &TerminalToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pid = self.local_model().and_then(|m| m.local_shell_pid(route));
        let Some(view) = self
            .panes
            .get_mut(&route.pane_key())
            .filter(|v| v.route == *route)
        else {
            return;
        };
        if !view.show_agent && view.agent.is_none() {
            let owner = cx.entity().downgrade();
            view.agent = Some(cx.new(|cx| Panel::new(owner, route.clone(), pid, window, cx)));
        }
        view.show_agent = !view.show_agent;
        if let Some(panel) = &view.agent {
            panel.update(cx, |panel, cx| {
                if view.show_agent {
                    if let Some(resume) = panel.resume.take() {
                        let _ = resume.send(());
                        panel.frame = Arc::default();
                        panel.waiting = None;
                        cx.notify();
                    }
                } else {
                    let (resume, rx) = tokio::sync::oneshot::channel();
                    if panel.requests.try_send(Request::Suspend(rx)).is_ok() {
                        panel.resume = Some(resume);
                    }
                }
            });
        }
        self.sync_agents(cx);
        cx.notify();
    }
}

pub(super) struct Panel {
    // A window-local display hint. It never authorizes a session link.
    launch: Option<AgentLaunch>,
    owner: WeakEntity<Workspace>,
    route: TerminalToken,
    frame: Arc<Frame>,
    requests: mpsc::Sender<Request>,
    _reader: Task<()>,
    resume: Option<tokio::sync::oneshot::Sender<()>>,
    draft_for: Option<Address>,
    drafts: HashMap<Address, SharedString>,
    focus: FocusHandle,
    search: Entity<InputState>,
    draft: Entity<TextareaState>,
    sending: bool,
    // Failed attempts require an explicit button action for the same draft,
    // even if a held Enter generates repeated submit events.
    failed: HashMap<Address, [u8; 32]>,
    compact: bool,
    problem: Option<&'static str>,
    waiting: Option<Instant>,
    details: bool,
    prompts: bool,
    searching: bool,
    scroll: ScrollHandle,
    // Use the entry identity rather than an index into a rolling history page.
    anchor: Option<String>,
    flash: Option<Task<()>>,
    open_tools: HashSet<String>,
    copied: Option<String>,
    expanded: HashSet<String>,
}

impl Panel {
    fn new(
        owner: WeakEntity<Workspace>,
        route: TerminalToken,
        pid: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (requests, mut frames) = cx.default_global::<Hub>().0.connect(pid);
        let search = cx
            .new(|cx| InputState::new(window, cx).placeholder("Find sessions or recent messages"));
        cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify()
            }
        })
        .detach();
        let draft = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .placeholder("Message the agent…")
        });
        cx.subscribe_in(
            &draft,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { shift: false, .. } if !this.requires_click(cx) => {
                    this.send(window, cx)
                }
                _ => {}
            },
        )
        .detach();
        let reader = cx.spawn_in(window, async move |this, cx| {
            while frames.changed().await.is_ok() {
                let next = frames.borrow_and_update().clone();
                if this
                    .update_in(cx, |this, window, cx| {
                        if let Some(target) = &next.target {
                            this.select_draft(&target.address, window, cx);
                        }
                        if this.frame.target != next.target {
                            this.search.update(cx, |s, cx| s.set_value("", window, cx));
                            this.waiting = None;
                            this.details = false;
                            this.prompts = false;
                            this.searching = false;
                            this.open_tools.clear();
                            this.copied = None;
                            this.scroll = ScrollHandle::new();
                            this.anchor = None;
                            this.flash = None;
                            this.problem = None;
                            this.expanded.clear();
                        }
                        if next.selected().is_some_and(waiting) {
                            this.waiting.get_or_insert_with(Instant::now);
                        } else {
                            this.waiting = None;
                        }
                        this.reconcile_anchor(&next);
                        if next.selected().is_some()
                            && this.anchor.is_none()
                            && !this.searching
                            && !this.prompts
                            && this.scroll.max_offset().y + this.scroll.offset().y <= px(3.)
                            && (this.frame.entries != next.entries
                                || this.frame.tools != next.tools)
                        {
                            this.scroll.scroll_to_bottom();
                        }
                        let changed =
                            this.frame.target != next.target || this.frame.ready != next.ready;
                        this.frame = next;
                        if changed {
                            let owner = this.owner.clone();
                            cx.defer(move |cx| {
                                let _ = owner.update(cx, |workspace, cx| workspace.sync_agents(cx));
                            });
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.problem = Some("Agent service unavailable");
                this.frame = Arc::default();
                cx.notify();
            });
        });
        Self {
            owner,
            launch: None,
            route,
            frame: Arc::default(),
            requests,
            _reader: reader,
            resume: None,
            draft_for: None,
            drafts: HashMap::new(),
            focus: cx.focus_handle(),
            search,
            draft,
            sending: false,
            failed: HashMap::new(),
            compact: false,
            problem: None,
            waiting: None,
            details: false,
            prompts: false,
            searching: false,
            scroll: ScrollHandle::new(),
            anchor: None,
            flash: None,
            open_tools: HashSet::new(),
            copied: None,
            expanded: HashSet::new(),
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if !self.has_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn check_draft_isolation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = Address::new("fake", "first").unwrap();
        let other = Address::new("fake", "other").unwrap();
        self.select_draft(&first, window, cx);
        self.draft
            .update(cx, |draft, cx| draft.set_value("unsubmitted", window, cx));
        self.select_draft(&other, window, cx);
        assert!(self.draft.read(cx).value().is_empty());
        self.select_draft(&first, window, cx);
        assert_eq!(self.draft.read(cx).value(), "unsubmitted");
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn fixture_chat(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> mpsc::Receiver<Request> {
        use agentctl_protocol::{Author, SessionState};
        let address = Address::new("fake", "test").unwrap();
        let mut session = Session::new(address.clone(), SessionState::new(Status::Idle));
        session.can_read = true;
        session.can_receive = true;
        session.receive_mode = Some(ReceiveMode::Inbox);
        let mut prompt = Entry::new(
            "first",
            address.clone(),
            Author::new(AuthorKind::Unknown, false),
            "What changed?",
        );
        prompt.role = Some(ConversationRole::User);
        let mut second = prompt.clone();
        second.id = "second".into();
        second.text = "Show the tests".into();
        let mut reply = Entry::new(
            "answer",
            address.clone(),
            Author::new(AuthorKind::Assistant, true),
            "The result",
        );
        reply.role = Some(ConversationRole::Assistant);
        let mut peer = Entry::new(
            "peer",
            address.clone(),
            Author::new(AuthorKind::Peer, true),
            "From another session",
        );
        peer.role = Some(ConversationRole::User);
        self._reader = cx.spawn(async |_, _| std::future::pending().await);
        let (tx, rx) = mpsc::channel(4);
        self.requests = tx;
        self.frame = Arc::new(Frame {
            sessions: vec![session],
            target: Some(worker::Target::manual(address.clone())),
            entries: vec![prompt, reply, peer, second],
            ready: true,
            ..Default::default()
        });
        self.select_draft(&address, window, cx);
        cx.notify();
        rx
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn selected_message(&self) -> Option<&str> {
        self.anchor.as_deref()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn focus_draft(&self, window: &mut Window, cx: &mut App) {
        self.draft.update(cx, |draft, cx| draft.focus(window, cx));
    }

    fn select_draft(&mut self, address: &Address, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft_for.as_ref() == Some(address) {
            return;
        }
        if let Some(old) = self.draft_for.replace(address.clone()) {
            let text = self.draft.read(cx).value();
            if !text.is_empty() {
                self.drafts.insert(old, text);
            }
        }
        let next = self.drafts.remove(address).unwrap_or_default();
        self.draft.update(cx, |s, cx| s.set_value(next, window, cx));
    }

    fn choose(&mut self, address: Option<Address>, cx: &mut Context<Self>) {
        if self.requests.try_send(Request::Choose(address)).is_err() {
            self.problem = Some("Session selection unavailable");
        }
        cx.notify();
    }

    fn requires_click(&self, cx: &App) -> bool {
        use sha2::{Digest, Sha256};
        self.draft_for
            .as_ref()
            .and_then(|a| self.failed.get(a))
            .is_some_and(|hash| {
                hash == &<[u8; 32]>::from(Sha256::digest(self.draft.read(cx).value().as_bytes()))
            })
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.frame.target.clone() else {
            return;
        };
        let text = self.draft.read(cx).value().to_string();
        if self.sending
            || text.trim().is_empty()
            || self.frame.selected().and_then(worker::mode).is_none()
        {
            return;
        }
        let valid = self.owner.upgrade().is_some_and(|owner| {
            let owner = owner.read(cx);
            owner.agent_current(&self.route)
                && owner
                    .panes
                    .get(&self.route.pane_key())
                    .is_some_and(|p| p.show_agent && p.agent.as_ref() == Some(&cx.entity()))
        });
        if !valid {
            self.problem = Some("Terminal disconnected");
            cx.notify();
            return;
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        if self
            .requests
            .try_send(Request::Send(target.clone(), text.clone(), tx))
            .is_err()
        {
            self.problem = Some("Not sent. Agent service unavailable.");
            cx.notify();
            return;
        }
        self.sending = true;
        self.problem = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = rx
                .await
                .unwrap_or(Err("Delivery unknown. Check history before sending again."));
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = false;
                if result.is_err() {
                    use sha2::{Digest, Sha256};
                    this.failed.insert(
                        target.address.clone(),
                        Sha256::digest(text.as_bytes()).into(),
                    );
                } else {
                    this.failed.remove(&target.address);
                }
                if this.draft_for.as_ref() == Some(&target.address) {
                    if result.is_ok() && this.draft.read(cx).value().as_str() == text {
                        this.draft.update(cx, |s, cx| s.set_value("", window, cx));
                    }
                    this.problem = result.err();
                } else if result.is_ok()
                    && this
                        .drafts
                        .get(&target.address)
                        .is_some_and(|v| v.as_str() == text)
                {
                    this.drafts.remove(&target.address);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let muted = cx.theme().muted_foreground;
        let mut list = div()
            .id("session-picker")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p_4()
            .gap_3();
        if !self.frame.ready {
            return list.child("Looking for agent sessions…").into_any_element();
        }
        if let Some(launch) = self.launch {
            let name = chat::backend_name(launch.cli.id());
            list =
                list.child(format!("Choose a {name} session"))
                    .child(div().text_color(muted).child(
                    "Switch to Terminal to sign in, approve the workspace or start a conversation.",
                ));
        } else {
            list = list.child("Choose a local session");
        }
        list = list.child(
            div()
                .text_color(muted)
                .child("Manual links do not verify which terminal runs the session."),
        );
        let mut count = 0;
        for session in self.frame.sessions.iter().filter(|s| {
            s.parent.is_none()
                && self
                    .launch
                    .is_none_or(|launch| launch.cli.id() == s.backend)
        }) {
            let address = session.address.clone();
            let title = format!(
                "{} · {}",
                session.name.as_deref().unwrap_or(&session.backend),
                session.state.status
            );
            if !format!("{title} {address}").to_lowercase().contains(&query) {
                continue;
            }
            count += 1;
            list = list.child(
                div()
                    .flex_none()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().min_w_0().truncate().child(title))
                            .child(
                                Button::new(SharedString::from(format!("link-{address}")))
                                    .small()
                                    .label("Link")
                                    .accessibility_label(format!("Link {address}"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.choose(Some(address.clone()), cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(session.address.to_string()),
                    ),
            );
            if count == 80 {
                break;
            }
        }
        if count == 0 {
            list = list.child("No matching sessions");
        }
        list.into_any_element()
    }
}

fn excerpt(text: &str, limit: usize) -> &str {
    let end = text
        .char_indices()
        .nth(limit)
        .map_or(text.len(), |(i, _)| i);
    &text[..text[..end]
        .match_indices('\n')
        .nth(4)
        .map_or(end, |(i, _)| i)]
}

fn timestamp(raw: Option<&str>) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(raw?)
        .ok()
        .map(|t| t.with_timezone(&Local))
}

fn status(s: &Session, since: Option<Instant>) -> String {
    let evidence = if s.state.stale == Some(true) {
        "Stale"
    } else {
        match s.state.source {
            Some(StateSource::Direct) => "Live",
            Some(StateSource::Transcript) => "Transcript",
            Some(StateSource::Cached) => "Cached",
            _ => "Unknown",
        }
    };
    let state = match s.state.status {
        Status::Idle => "Idle",
        Status::Busy => "Working",
        Status::Failed => "Failed",
        Status::Waiting => "Waiting",
        Status::Offline => "Offline",
        _ => "Unknown",
    };
    let mut label = if waiting(s) {
        let detail = s.state.detail.as_deref().filter(|v| !v.is_empty());
        let reason = match (s.state.waiting_for, detail) {
            (Some(agentctl_protocol::WaitingFor::Permission), Some("permission prompt") | None) => {
                "Permission required"
            }
            (Some(agentctl_protocol::WaitingFor::UserInput), Some("input needed") | None) => {
                "Your input is needed"
            }
            (_, Some(text)) => excerpt(text, 100),
            _ => "Check the terminal",
        };
        format!("{reason} · {evidence}")
    } else {
        format!("{state} · {evidence}")
    };
    if let Some(start) = since {
        label.push_str(&format!(" · {}s observed", start.elapsed().as_secs()));
    }
    label
}

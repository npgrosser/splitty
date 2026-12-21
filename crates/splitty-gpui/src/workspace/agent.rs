//! An alternative surface for a live terminal. Its subscription and
//! terminal entity remain owned by PaneView in both modes.
mod chat;
mod media;
mod menu;
use super::*;
use agentctl_protocol::{
    ActivityStatus, Address, AuthorKind, ConversationRole, Entry, Phase, ReceiveMode, Session,
    StateSource, Status,
};
use gpui_kit::base::Selectable as _;
use gpui_kit::component::button::ButtonGroup;
use gpui_kit::component::input::{Textarea, TextareaState};
pub(super) use menu::Agents;
use splitty_client_core::agent as worker;
use splitty_client_core::shell_profiles::AgentLaunch;
use time::{format_description::well_known::Rfc3339, macros::format_description, OffsetDateTime};
#[cfg(all(test, feature = "ui-test-support"))]
pub(super) use worker::Request as TestRequest;
use worker::{waiting, Frame, Request};

struct Hub(Arc<worker::Hub>);
impl Global for Hub {}

impl Default for Hub {
    fn default() -> Self {
        #[cfg(test)]
        let hub = worker::Hub::start_fake();
        #[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
        let hub = worker::Hub::start();
        #[cfg(all(windows, not(test)))]
        let hub = worker::Hub::start_wsl(crate::startup::agent_command());
        Self(Arc::new(hub))
    }
}

enum Endpoint {
    Local(Option<u32>),
    Remote(Arc<worker::Hub>, u32),
}

impl Endpoint {
    fn hub(&self, cx: &mut App) -> Arc<worker::Hub> {
        match self {
            Self::Local(_) => cx.default_global::<Hub>().0.clone(),
            Self::Remote(hub, _) => hub.clone(),
        }
    }

    fn pid(&self) -> Option<u32> {
        match self {
            Self::Local(pid) => *pid,
            Self::Remote(_, pid) => Some(*pid),
        }
    }
}

fn endpoint(model: &WindowWorkspace, route: &TerminalToken) -> Option<Endpoint> {
    if !model.accepts_terminal(route) {
        return None;
    }
    let source = model.source(route.source_token().source_id())?;
    if route.source_token() == model.lifecycle_token() {
        Some(Endpoint::Local(source.local_shell_pid(route)))
    } else {
        let (hub, pid) = source.remote_agent_endpoint(route)?;
        Some(Endpoint::Remote(hub, pid))
    }
}

fn agent_tooltip(label: &str, cx: &App) -> String {
    match crate::keys::label(KeyCommand::ToggleAgentChat, cx) {
        Some(key) => format!("{label} ({key})"),
        None => label.to_owned(),
    }
}

fn mode_switch(
    owner: WeakEntity<Workspace>,
    route: &TerminalToken,
    chat: bool,
    compact: bool,
    cx: &App,
) -> ButtonGroup {
    let button = |show_agent: bool, label: &'static str, icon: IconName| {
        let route = route.clone();
        let owner = owner.clone();
        Button::new(label)
            .icon(Icon::new(icon))
            .when(!compact, |b| b.label(label))
            .accessibility_label(format!("Show {label}"))
            .when(show_agent != chat, |b| {
                b.tooltip(agent_tooltip(
                    if show_agent {
                        "Open agent chat"
                    } else {
                        "Show terminal"
                    },
                    cx,
                ))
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
    // An offline screen keeps its terminal pixels. Its chat and outstanding
    // subscriptions must not survive the loss of their execution authority.
    pub(super) fn invalidate_agent_views(&mut self, model: &WindowWorkspace, cx: &App) {
        for view in self.panes.values_mut() {
            if let Some(panel) = &view.agent {
                if endpoint(model, &view.route).is_none_or(|e| panel.read(cx).pid != e.pid()) {
                    view.show_agent = false;
                    view.agent = None;
                    view.agent_route = Uuid::new_v4().to_string();
                }
            }
        }
    }

    pub(super) fn agent_current(&self, route: &TerminalToken) -> bool {
        self.model
            .as_ref()
            .and_then(|model| endpoint(model, route))
            .is_some()
            && self.visible.contains(&route.pane_key())
            && self.destination == Destination::Screens
    }

    pub(super) fn toggle_focused_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = self.selected_model() else {
            return;
        };
        let Some(pane) = model.focused_pane() else {
            return;
        };
        if let Some(view) = self.panes.get(&model.pane_key(pane)) {
            let route = view.route.clone();
            self.switch_agent(&route, window, cx);
        }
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
        let Some(endpoint) = self.model.as_ref().and_then(|model| endpoint(model, route)) else {
            return;
        };
        let host = self
            .model_for_source(route.source_token().source_id())
            .and_then(SourceWorkspace::target)
            .map(str::to_owned);
        // The index continues to observe the foreground while a panel sleeps.
        // A matching row permits a cached paint, never a send or control action.
        let observed = self
            .panes
            .get(&route.pane_key())
            .and_then(|view| self.detected_agent(view, cx))
            .and_then(|row| row.session.as_ref())
            .filter(|s| s.state.stale != Some(true))
            .map(|s| s.address.clone());
        let Some(view) = self
            .panes
            .get_mut(&route.pane_key())
            .filter(|v| v.route == *route)
        else {
            return;
        };
        if !view.show_agent && view.agent.is_none() {
            let owner = cx.entity().downgrade();
            view.agent =
                Some(cx.new(|cx| Panel::new(owner, route.clone(), endpoint, host, window, cx)));
        }
        view.show_agent = !view.show_agent;
        if let Some(panel) = &view.agent {
            panel.update(cx, |panel, cx| {
                if view.show_agent {
                    panel.browse_sessions = false;
                    if let Some(resume) = panel.resume.take() {
                        panel.reopen(observed.as_ref());
                        let _ = resume.send(());
                        cx.notify();
                    }
                } else if panel.can_suspend() {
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

// Keep ownership stable when history arrives before receipt inspection,
// and when an older attempt leaves the three most recent receipts.
#[derive(Default)]
struct OwnMessages(std::collections::VecDeque<(Address, String)>);

impl OwnMessages {
    fn contains(&self, entry: &Entry) -> bool {
        self.0
            .iter()
            .any(|(address, id)| *address == entry.session && *id == entry.id)
    }

    fn reconcile(&mut self, frame: &Frame, pending: &mut Vec<Pending>) {
        for entry in &frame.entries {
            if !entry.is_user_input() {
                continue;
            }
            let before = pending.len();
            pending.retain(|p| {
                p.entry.session != entry.session || !frame.matches_attempt(entry, &p.entry.id)
            });
            if (before != pending.len() || frame.sent_here(entry)) && !self.contains(entry) {
                if self.0.len() >= 256 {
                    self.0.pop_front();
                }
                self.0.push_back((entry.session.clone(), entry.id.clone()));
            }
        }
    }
}

struct Pending {
    entry: Entry,
    label: &'static str,
}

pub(super) struct Panel {
    // A window-local display hint. It never authorizes a session link.
    launch: Option<AgentLaunch>,
    owner: WeakEntity<Workspace>,
    route: TerminalToken,
    host: Option<String>,
    pid: Option<u32>,
    frame: Arc<Frame>,
    requests: mpsc::Sender<Request>,
    _reader: Task<()>,
    resume: Option<tokio::sync::oneshot::Sender<()>>,
    restoring: Option<(u64, bool)>,
    settings: chat::Settings,
    command_only: bool,
    completion: usize,
    dismissed: bool,
    draft_for: Option<Address>,
    drafts: HashMap<Address, SharedString>,
    focus: FocusHandle,
    search: Entity<InputState>,
    draft: Entity<TextareaState>,
    sending: bool,
    media: media::Media,
    pending: Vec<Pending>,
    own: OwnMessages,
    images: HashMap<String, Arc<gpui_kit::RenderImage>>,
    large_images: HashSet<String>,
    // Failed attempts require an explicit button action for the same draft,
    // even if a held Enter generates repeated submit events.
    failed: HashMap<Address, [u8; 32]>,
    compact: bool,
    problem: Option<SharedString>,
    waiting: Option<Instant>,
    details: bool,
    prompts: bool,
    browse_sessions: bool,
    searching: bool,
    scroll: ScrollHandle,
    // Use the entry identity rather than an index into a rolling history page.
    anchor: Option<String>,
    flash: Option<Task<()>>,
    open_tools: HashSet<String>,
    inspected: HashSet<String>,
    copied: Option<String>,
    expanded: HashSet<String>,
}

// Match the tolerance used to follow new messages at fractional scales.
fn at_chat_end(scroll: &ScrollHandle) -> bool {
    scroll.max_offset().y + scroll.offset().y <= px(3.)
}

impl Panel {
    fn new(
        owner: WeakEntity<Workspace>,
        route: TerminalToken,
        endpoint: Endpoint,
        host: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pid = endpoint.pid();
        let (requests, mut frames) = endpoint.hub(cx).connect(pid);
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
                InputEvent::Change => {
                    this.dismissed = false;
                    this.settings.open = false;
                    this.settings.notice = None;
                    this.completion = 0;
                    this.media.changed();
                    cx.notify()
                }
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
                        if let Some((expected, _)) = this.restoring {
                            if next.resume_sequence.is_some_and(|seq| seq != expected) {
                                return;
                            }
                            this.restoring = None;
                        }
                        if let Some(address) = next.address() {
                            this.select_draft(address, window, cx);
                        }
                        this.media.reconcile(&next);
                        this.own.reconcile(&next, &mut this.pending);
                        if this.frame.target != next.target
                            || this.frame.suggestion != next.suggestion
                        {
                            this.media.changed();
                            this.settings = Default::default();
                            this.command_only = false;
                            this.completion = 0;
                            this.dismissed = false;
                        }
                        if this.frame.address() != next.address() {
                            this.search.update(cx, |s, cx| s.set_value("", window, cx));
                            this.waiting = None;
                            this.details = false;
                            this.prompts = false;
                            this.searching = false;
                            this.open_tools.clear();
                            this.large_images.clear();
                            this.inspected.clear();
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
                        this.sync_images(&next);
                        this.reconcile_anchor(&next);
                        if next.selected().is_some()
                            && !this.searching
                            && !this.prompts
                            && at_chat_end(&this.scroll)
                            && (this.frame.entries != next.entries
                                || this.frame.tools != next.tools
                                || this.frame.selected().is_some_and(chat::working)
                                    != next.selected().is_some_and(chat::working)
                                || this.frame.thumbnails.len() != next.thumbnails.len())
                        {
                            this.scroll.scroll_to_bottom();
                        }
                        let changed =
                            this.frame.target != next.target || this.frame.ready != next.ready;
                        this.frame = next;
                        if this.focus.is_focused(window) {
                            this.focus(window, cx);
                        }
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
                this.restoring = None;
                this.problem = Some("Agent service unavailable".into());
                this.frame = Arc::default();
                cx.notify();
            });
        });
        Self {
            owner,
            launch: None,
            route,
            host,
            pid,
            frame: Arc::default(),
            requests,
            _reader: reader,
            resume: None,
            restoring: None,
            settings: Default::default(),
            command_only: false,
            completion: 0,
            dismissed: false,
            draft_for: None,
            drafts: HashMap::new(),
            focus: cx.focus_handle(),
            search,
            draft,
            sending: false,
            media: media::Media::default(),
            pending: Vec::new(),
            own: OwnMessages::default(),
            images: HashMap::new(),
            large_images: HashSet::new(),
            failed: HashMap::new(),
            compact: false,
            problem: None,
            waiting: None,
            details: false,
            prompts: false,
            browse_sessions: false,
            searching: false,
            scroll: ScrollHandle::new(),
            anchor: None,
            flash: None,
            open_tools: HashSet::new(),
            inspected: HashSet::new(),
            copied: None,
            expanded: HashSet::new(),
        }
    }

    fn can_suspend(&self) -> bool {
        // Older helpers either forget manual Codex links on wake, or lack a
        // wake generation entirely. Keep their open conversation subscribed.
        self.frame.target.as_ref().is_none_or(|t| {
            self.frame.resume_sequence.is_some()
                && (t.automatic() || t.address.backend() != "codex" || self.frame.manual_resume)
        })
    }

    fn reopen(&mut self, observed: Option<&Address>) {
        let next = self
            .restoring
            .map(|(seq, _)| seq)
            .or(self.frame.resume_sequence);
        if let Some(seq) = next {
            let paint = self.frame.target.as_ref().is_some_and(|t| {
                Some(&t.address) == observed || (!t.automatic() && self.frame.manual_resume)
            });
            self.restoring = Some((seq.wrapping_add(1), paint));
        } else {
            // A legacy adapter cannot acknowledge a specific wake.
            self.frame = Arc::default();
            self.waiting = None;
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if self.has_focus(window, cx) && !self.focus.is_focused(window) {
            return;
        }
        if self.restoring.is_none()
            && !self.prompts
            && !self.searching
            && self.frame.selected().and_then(worker::mode).is_some()
        {
            self.focus_draft(window, cx);
        } else {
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
        self.pending.clear();
        self.frame =
            Arc::new(Frame {
                sessions: vec![session],
                target: Some(worker::Target::manual(address.clone())),
                entries: vec![prompt, reply, peer, second],
                next_message_id: Some("pending-id".into()),
                thumbnails: vec![Arc::new(serde_json::from_value(serde_json::json!({
                "key":"test", "entry":"second", "width":2, "height":1,"pixels":"AAAA//////8="
            })).unwrap())],
                ready: true,
                ..Default::default()
            });
        self.sync_images(&self.frame.clone());
        self.select_draft(&address, window, cx);
        cx.notify();
        rx
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn preview_fixture(&mut self, cx: &mut Context<Self>) {
        let frame = Arc::make_mut(&mut self.frame);
        frame.suggestion = frame.target.take().map(|target| target.address);
        cx.notify();
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn test_models(&self) -> bool {
        self.frame.models.is_some()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn test_draft_state(&self, window: &Window, cx: &App) -> (bool, bool, bool) {
        (
            self.frame.selected().and_then(worker::mode).is_some(),
            self.frame.target.is_some(),
            self.draft.read(cx).focus_handle(cx).is_focused(window),
        )
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn at_end(&self) -> bool {
        at_chat_end(&self.scroll)
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn draft_text(&self, cx: &App) -> SharedString {
        self.draft.read(cx).value()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn selected_message(&self) -> Option<&str> {
        self.anchor.as_deref()
    }

    pub(super) fn focus_draft(&self, window: &mut Window, cx: &mut App) {
        self.draft.update(cx, |draft, cx| draft.focus(window, cx));
    }

    fn sync_images(&mut self, frame: &Frame) {
        self.images
            .retain(|key, _| frame.thumbnails.iter().any(|t| t.key == *key));
        for t in &frame.thumbnails {
            if self.images.contains_key(&t.key) {
                continue;
            }
            if let Some(pixels) = t
                .bgra()
                .and_then(|bytes| image::RgbaImage::from_raw(t.width, t.height, bytes))
            {
                self.images.insert(
                    t.key.clone(),
                    Arc::new(gpui_kit::RenderImage::new(vec![image::Frame::new(pixels)])),
                );
            }
        }
    }

    fn select_draft(&mut self, address: &Address, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft_for.as_ref() == Some(address) {
            return;
        }
        self.media.changed();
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
        self.media.changed();
        self.browse_sessions = address.is_none();
        if self.requests.try_send(Request::Choose(address)).is_err() {
            self.problem = Some("Session selection unavailable".into());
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

    fn visible_chat(&self, cx: &Context<Self>) -> bool {
        self.owner.upgrade().is_some_and(|owner| {
            let owner = owner.read(cx);
            owner.agent_current(&self.route)
                && owner
                    .panes
                    .get(&self.route.pane_key())
                    .is_some_and(|p| p.show_agent && p.agent.as_ref() == Some(&cx.entity()))
        })
    }

    fn busy(&self) -> bool {
        self.restoring.is_some()
            || self.sending
            || self.settings.applying
            || self.media.busy()
            || self
                .frame
                .next_message_id
                .as_ref()
                .is_some_and(|id| self.pending.iter().any(|p| &p.entry.id == id))
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.native_draft(cx) {
            // Enter can also be generated by an IME. Native actions require a
            // separate, explicit handoff. Never pass a control to delivery.
            return;
        }
        if self.frame.suggestion.is_some() {
            self.problem = Some("Confirm the session with Link & send.".into());
            cx.notify();
            return;
        }
        self.submit_to(None, window, cx);
    }

    fn submit_to(
        &mut self,
        confirm: Option<&Address>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.submit_ready(confirm, None, window, cx);
    }

    fn submit_ready(
        &mut self,
        confirm: Option<&Address>,
        uploaded: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = match (confirm, &self.frame.target, &self.frame.suggestion) {
            (Some(addr), None, Some(current)) if addr == current => {
                worker::Target::manual(addr.clone())
            }
            (None, Some(target), None) => target.clone(),
            _ => return,
        };
        let text = self.draft.read(cx).value().to_string();
        if self.busy()
            || self.native_draft(cx)
            || self.draft_for.as_ref() != Some(&target.address)
            || (text.trim().is_empty() && self.draft_images().is_empty())
            || self.frame.selected().and_then(worker::mode).is_none()
        {
            return;
        }
        if !self.visible_chat(cx) {
            self.problem = Some("Terminal disconnected".into());
            cx.notify();
            return;
        }
        if !self.draft_images().is_empty() && uploaded.is_none() {
            self.store_images(target, confirm.is_some(), window, cx);
            return;
        }
        let wire_text = media::with_paths(&text, uploaded.as_deref().unwrap_or_default());
        let (tx, rx) = tokio::sync::oneshot::channel();
        let request = Request::Send(target.clone(), wire_text, tx);
        let queued = if confirm.is_some() {
            // Reserve both slots together. The worker must process this exact
            // manual selection first, then revalidate native delivery.
            self.requests.try_reserve_many(2).is_ok_and(|mut slots| {
                let (Some(link), Some(send)) = (slots.next(), slots.next()) else {
                    return false;
                };
                link.send(Request::Choose(Some(target.address.clone())));
                send.send(request);
                true
            })
        } else {
            self.requests.try_send(request).is_ok()
        };
        if !queued {
            self.problem = Some("Not sent. Agent service unavailable.".into());
            cx.notify();
            return;
        }
        self.sending = true;
        let id = self.frame.next_message_id.clone().unwrap_or_default();
        let mut entry = Entry::new(
            &id,
            target.address.clone(),
            agentctl_protocol::Author::new(AuthorKind::Human, true),
            text.clone(),
        );
        entry.at = OffsetDateTime::now_utc().format(&Rfc3339).ok();
        entry.role = Some(ConversationRole::User);
        if self.pending.len() >= 32 {
            self.pending.remove(0);
        }
        let photos = self.media.submitted(&target.address, &id, uploaded);
        self.pending.push(Pending {
            entry,
            label: "Sending…",
        });
        self.draft.update(cx, |s, cx| s.set_value("", window, cx));
        self.prompts = false;
        self.searching = false;
        self.anchor = None;
        self.scroll.scroll_to_bottom();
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
                let active = this.draft_for.as_ref() == Some(&target.address);
                if active {
                    this.problem = result.err().map(Into::into);
                }
                if let Some(index) = this
                    .pending
                    .iter()
                    .position(|p| p.entry.session == target.address && p.entry.id == id)
                {
                    if let Err(problem) = result {
                        // Never overwrite text entered during the round trip.
                        let vacant = !this.media.has_draft(&target.address);
                        if active && this.draft.read(cx).value().is_empty() && vacant {
                            this.media.restore(&target.address, photos);
                            this.draft.update(cx, |s, cx| s.set_value(text, window, cx));
                            this.pending.remove(index);
                        } else if !active && !this.drafts.contains_key(&target.address) && vacant {
                            this.media.restore(&target.address, photos);
                            this.drafts.insert(target.address.clone(), text.into());
                            this.pending.remove(index);
                        } else {
                            this.pending[index].label = problem;
                        }
                    } else if id.is_empty() {
                        // Older helpers have no correlation ID.
                        this.pending.remove(index);
                    } else {
                        this.pending[index].label = "Accepted · waiting for history";
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn provider(&self) -> Option<&str> {
        self.launch
            .map(|l| l.cli.id())
            .or(self.frame.foreground.as_deref())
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
            .py_4()
            .gap_3();
        let provider = self.provider();
        let unavailable = provider.is_some_and(|p| self.frame.unavailable.iter().any(|id| id == p));
        let mut sessions = picker_sessions(&self.frame, provider, &query);
        // A title is supplied by the terminal. It can rank a candidate but
        // never authorizes a link, a history read or a write.
        let suggested = if provider == Some("codex") && query.is_empty() {
            self.owner.upgrade().and_then(|owner| {
                let workspace = owner.read(cx);
                let source = workspace.model_for_source(self.route.source_token().source_id())?;
                let (_, pane) = source
                    .snapshot()?
                    .panes
                    .iter()
                    .find(|(id, _)| id.as_str() == self.route.pane_id())?;
                title_candidate(&mut sessions, pane.title.as_deref()?)
            })
        } else {
            None
        };
        let awaiting_owner =
            matches!(provider, Some("claude" | "agy")) && !self.browse_sessions && query.is_empty();
        let empty = sessions.is_empty() || awaiting_owner;
        let heading = match provider {
            Some(id) if unavailable => format!("Cannot reach {}", chat::backend_name(id)),
            _ if !self.frame.ready => "Looking for agent sessions…".to_owned(),
            Some(id) if empty && query.is_empty() => {
                format!("Waiting for a {} session", chat::backend_name(id))
            }
            Some(id) => format!("Choose a {} session", chat::backend_name(id)),
            None => "Choose a session".to_owned(),
        };
        let mut intro = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(heading));
        let hint = if !self.frame.ready {
            "You can keep working in Terminal while Splitty connects."
        } else if unavailable {
            match provider {
                Some("codex") => "Check that Codex is installed and its app server is running. Splitty will check again.",
                _ => "Check the CLI installation and sign-in in Terminal. Splitty will check again.",
            }
        } else if !query.is_empty() && empty {
            "No matching sessions. Try a name, directory or session ID."
        } else if provider == Some("codex") {
            if self.host.is_some() {
                "Codex may omit the thread ID over SSH. Check /status → Session and paste its ID in search. A manual link stays pinned until you change it or the terminal reports a switch."
            } else if empty {
                "Check Terminal for startup choices or sign-in, then send a first prompt. Chat will connect when Codex reports a thread ID."
            } else {
                "Waiting for a thread ID. Send a first prompt in Terminal, or check /status → Session and paste its ID in search to link manually."
            }
        } else if awaiting_owner && provider == Some("agy") {
            "Send your first message in Terminal. Antigravity will share the transcript here when it is ready."
        } else if empty {
            "Finish startup or send the first message in Terminal. This view will update when the agent reports a session."
        } else {
            "Verify the session ID before linking. A manual link does not confirm which terminal owns the conversation."
        };
        intro = intro.child(div().text_color(muted).child(hint));
        if empty || unavailable || provider == Some("codex") {
            let owner = self.owner.clone();
            let route = self.route.clone();
            intro = intro.child(
                div().flex().child(
                    Button::new("picker-terminal")
                        .small()
                        .icon(Icon::new(IconName::Terminal))
                        .label("Open terminal")
                        .on_click(move |_, window, cx| {
                            let _ = owner
                                .update(cx, |owner, cx| owner.switch_agent(&route, window, cx));
                        }),
                ),
            );
        }
        if awaiting_owner && !sessions.is_empty() && !unavailable && self.frame.ready {
            intro = intro.child(
                div().flex().child(
                    Button::new("browse-sessions")
                        .small()
                        .ghost()
                        .label("Browse other sessions")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.browse_sessions = true;
                            cx.notify();
                        })),
                ),
            );
        }
        list = list.child(chat::centered(intro));
        if awaiting_owner || unavailable || !self.frame.ready {
            return list.into_any_element();
        }
        for session in sessions.into_iter().take(80) {
            let address = session.address.clone();
            let title = session
                .name
                .as_deref()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| chat::backend_name(&session.backend));
            let mut item = div().flex().flex_col().gap_1().child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(suggested.as_ref() == Some(&address), |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().primary)
                                .child("Same tab title"),
                        )
                    })
                    .child(div().flex_1().min_w_0().truncate().child(title.to_owned()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(status(session, None)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("link-{address}")))
                            .small()
                            .label("Link")
                            .accessibility_label(format!("Link {address}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose(Some(address.clone()), cx)
                            })),
                    ),
            );
            let when = session_time(session).and_then(|t| {
                t.format(format_description!("[year]-[month]-[day] [hour]:[minute]"))
                    .ok()
            });
            let details = [when.as_deref(), session.cwd.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            if !details.is_empty() {
                item = item.child(div().truncate().text_xs().text_color(muted).child(details));
            }
            list = list.child(chat::centered(
                item.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(session.address.to_string()),
                ),
            ));
        }
        list.into_any_element()
    }
}

fn title_candidate(sessions: &mut [&Session], title: &str) -> Option<Address> {
    let title = drawer::split_title_icon(title.trim()).1.trim();
    if title.is_empty() || title.eq_ignore_ascii_case("codex") {
        return None;
    }
    let mut matching = sessions
        .iter()
        .enumerate()
        .filter(|(_, s)| s.backend == "codex" && s.name.as_deref().map(str::trim) == Some(title));
    let (index, _) = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    sessions[..=index].rotate_right(1);
    Some(sessions[0].address.clone())
}

fn session_time(session: &Session) -> Option<OffsetDateTime> {
    timestamp(session.updated_at.as_deref()).or_else(|| timestamp(session.started_at.as_deref()))
}

fn picker_sessions<'a>(frame: &'a Frame, provider: Option<&str>, query: &str) -> Vec<&'a Session> {
    let mut sessions = frame
        .sessions
        .iter()
        .filter(|s| {
            s.parent.is_none()
                && provider.is_none_or(|p| p == s.backend)
                && (query.is_empty()
                    || format!(
                        "{} {} {}",
                        s.name.as_deref().unwrap_or_default(),
                        s.cwd.as_deref().unwrap_or_default(),
                        s.address
                    )
                    .to_lowercase()
                    .contains(query))
        })
        .collect::<Vec<_>>();
    sessions.sort_by_cached_key(|s| std::cmp::Reverse(session_time(s)));
    sessions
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

fn timestamp(raw: Option<&str>) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(raw?, &Rfc3339)
        .ok()
        .map(worker::local_time)
}

fn status(s: &Session, since: Option<Instant>) -> String {
    if s.state.status == Status::Unknown && s.state.stale != Some(true) && !waiting(s) {
        if s.backend == "agy" {
            return if s.can_read {
                "Read only · Transcript"
            } else {
                "Read only · Waiting for transcript"
            }
            .to_owned();
        }
        return "Status unavailable".to_owned();
    }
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
        Status::Idle if worker::mode(s).is_some() => "Ready",
        Status::Idle => "Idle",
        Status::Busy if s.parent.is_none() => "Turn active",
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

#[cfg(test)]
mod discovery_tests {
    use super::{picker_sessions, status, Address, Frame, Session, Status};
    use agentctl_protocol::SessionState;

    #[test]
    fn a_terminal_title_can_prioritize_one_match_but_grants_no_ownership() {
        let session = |id: &str, name: &str| {
            let mut s = Session::new(
                Address::new("codex", id).unwrap(),
                agentctl_protocol::SessionState::new(Status::Idle),
            );
            s.name = Some(name.into());
            s
        };
        let other = session("one", "Other");
        let right = session("two", "Build");
        let same = session("three", "Build");
        let mut unique = [&other, &right];
        assert_eq!(
            super::title_candidate(&mut unique, "✶ Build"),
            Some(right.address.clone())
        );
        assert_eq!(unique[0].address, right.address);
        assert!(super::title_candidate(&mut [&right, &same], "Build").is_none());
        assert!(super::title_candidate(&mut unique, "Codex").is_none());
    }

    #[test]
    fn picker_filters_by_cli_and_search_without_selecting_the_most_recent_thread() {
        let session = |name, id| {
            Session::new(
                Address::new(name, id).unwrap(),
                SessionState::new(Status::Unknown),
            )
        };
        let mut agy = session("agy", "waiting");
        assert_eq!(status(&agy, None), "Read only · Waiting for transcript");
        agy.can_read = true;
        assert_eq!(status(&agy, None), "Read only · Transcript");
        let mut recent = session("codex", "new");
        recent.updated_at = Some("2026-01-03T00:00:00Z".into());
        let mut older = session("codex", "old");
        older.cwd = Some("/work/Example".into());
        older.started_at = Some("2026-01-01T00:00:00Z".into());
        let frame = Frame {
            foreground: Some("codex".into()),
            sessions: vec![agy, older, recent],
            ..Frame::default()
        };
        let filtered = |query| {
            picker_sessions(&frame, frame.foreground.as_deref(), query)
                .into_iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(filtered(""), ["new", "old"]);
        assert_eq!(filtered("example"), ["old"]);
        assert_eq!(filtered("codex:new"), ["new"]);
        assert!(filtered("waiting").is_empty());
        assert!(frame.selected().is_none());
    }
}

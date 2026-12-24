//! An alternative surface for a live terminal. Its subscription and
//! terminal entity remain owned by PaneView in both modes.
mod chat;
mod held;
mod live;
mod media;
mod menu;
mod moved;
mod picture;
mod prompt;
mod typing;
use super::picture::Shows as _;
use super::*;
use agentctl_protocol::{
    ActivityStatus, Address, AuthorKind, ConversationRole, Entry, Phase, Session, SessionState,
    StateSource, Status,
};
pub(super) use chat::backend_name;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::button::ButtonGroup;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::text::TextViewState;
use held::Held;
use live::{Live, Stage};
#[cfg(all(test, feature = "ui-test-support"))]
pub(super) use menu::fixture_process;
pub(super) use menu::Agents;
pub(crate) use moved::Moved;
use splitty_client_core::agent as worker;
use splitty_client_core::shell_profiles::AgentLaunch;
use time::{format_description::well_known::Rfc3339, macros::format_description, OffsetDateTime};
#[cfg(all(test, feature = "ui-test-support"))]
pub(super) use worker::Request as TestRequest;
use worker::{waiting, Frame, Request, Shown};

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
            Self::Local(_) => {
                // This host is a part of the app and ends with it.
                #[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
                if !cx.has_global::<Hub>() {
                    cx.on_app_quit(|cx| cx.remove_global::<Hub>().0.gone())
                        .detach();
                }
                cx.default_global::<Hub>().0.clone()
            }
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

/// How long an agent has to be gone before the terminal comes back: an update
/// that restarts the CLI is no end. One that may only print something, like
/// `claude --version`, has to run as long before its chat opens by itself.
const STEADY: Duration = Duration::from_secs(1);
/// Whoever has looked at the terminal for this long, without a complete chat,
/// keeps it.
const PATIENCE: Duration = Duration::from_secs(15);
/// After this the next chat out of sight has its turn.
const TURN: Duration = Duration::from_secs(5);
/// With so many chats in a window, no more are loaded before they are wanted.
const AHEAD: usize = 12;

/// The agent in a terminal, for the setting that opens its chat.
#[derive(Default)]
pub(super) enum Start {
    #[default]
    None,
    /// There is none, so the next one starts in sight of this window.
    Free,
    /// It has just appeared.
    New {
        /// It may print something and end.
        brief: bool,
        _wait: gpui::Task<()>,
    },
    /// It runs, and its chat has not opened by itself yet.
    Steady,
    /// Its chat loads behind the terminal.
    Preparing { _limit: gpui::Task<()> },
    /// Its chat is there with the next frame.
    Opening,
    /// The user has the last word until the agent ends.
    Settled,
}

/// The terminal has its pane for itself again.
fn release_terminal(view: &PaneView, cx: &mut App) {
    view.terminal_focused.set(false);
    view.terminal
        .update(cx, |terminal, cx| terminal.set_inset(None, cx));
}

impl Workspace {
    // An offline screen keeps its terminal pixels. Its chat and outstanding
    // subscriptions must not survive the loss of their execution authority.
    pub(super) fn invalidate_agent_views(
        &mut self,
        model: &WindowWorkspace,
        cx: &mut Context<Self>,
    ) {
        for view in self.panes.values_mut() {
            if let Some(panel) = &view.agent {
                if endpoint(model, &view.route).is_none_or(|e| panel.read(cx).pid != e.pid()) {
                    view.show_agent = false;
                    release_terminal(view, cx);
                    view.agent = None;
                    view.agent_route = Uuid::new_v4().to_string();
                }
            }
        }
    }

    /// The integration was turned on or off. Agents go on either way.
    pub(super) fn agents_switched(&mut self, cx: &mut Context<Self>) {
        if !self.tab_prefs.agents {
            for view in self.panes.values_mut().filter(|v| v.agent.is_some()) {
                view.show_agent = false;
                release_terminal(view, cx);
                // Drafts are there again when the integration is.
                if let Some(panel) = view.agent.as_ref().filter(|p| p.read(cx).has_drafts(cx)) {
                    panel.update(cx, |panel, cx| {
                        panel.drop_held(held::LEFT, cx);
                        panel.suspend();
                    });
                } else {
                    view.agent = None;
                    view.agent_route = Uuid::new_v4().to_string();
                }
            }
        }
        self.sync_agents(cx);
        cx.notify();
    }

    fn agent_attached(&self, route: &TerminalToken) -> bool {
        let model = self.model.as_ref();
        model.and_then(|model| endpoint(model, route)).is_some()
    }

    pub(super) fn agent_current(&self, route: &TerminalToken) -> bool {
        self.agent_attached(route)
            && self.tab_prefs.agents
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

    /// With the setting on, an agent opens its chat once: at once when it has
    /// just started, otherwise when the chat is complete.
    pub(super) fn watch_agent_starts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut open: Vec<(TerminalToken, Option<worker::Row>)> = Vec::new();
        let mut prepare: Vec<(bool, PaneKey)> = Vec::new();
        for key in self.panes.keys().cloned().collect::<Vec<_>>() {
            let Some(view) = self.panes.get(&key) else {
                continue;
            };
            let running = self.agent_runs(view);
            let row = self.agent_row(view);
            if let Some(panel) = view.agent.as_ref().filter(|_| view.show_agent) {
                panel.update(cx, |panel, cx| {
                    panel.release_held(window, cx);
                    // The host says nothing to a chat that rests.
                    if panel.resume.is_some() {
                        panel.leave_ended(running == Some(false), window, cx);
                    }
                });
            }
            // Such an agent is there because of what was typed before.
            let starts = matches!(view.agent_start, Start::None | Start::Free)
                && row.is_some_and(|r| r.fresh == Some(true));
            let used = !starts && view.terminal.read(cx).used();
            let next = match (&view.agent_start, running) {
                (Start::Settled, _) if view.show_agent => continue,
                _ if view.show_agent => Start::Settled,
                (Start::Free, Some(false)) | (_, None) => continue,
                (_, Some(false)) => Start::Free,
                (Start::Opening, _) => Start::Settled,
                (Start::Settled, _) => continue,
                (Start::Preparing { .. }, _) => match &view.agent {
                    // Its host was replaced.
                    None => Start::Steady,
                    Some(_) if used || self.tab_prefs.agent_chat == Some(false) => Start::Settled,
                    Some(panel) if panel.read(cx).complete() => {
                        open.push((view.route.clone(), None));
                        Start::Opening
                    }
                    Some(_) => continue,
                },
                (start, _)
                    if matches!(start, Start::Steady)
                        || row.is_some_and(|r| r.interactive || r.fresh == Some(false)) =>
                {
                    let Some(chat) = self.tab_prefs.agent_chat else {
                        continue;
                    };
                    let seen = self.agent_current(&view.route);
                    let new = row.filter(|r| seen && r.interactive && r.fresh == Some(true));
                    match new {
                        _ if !chat || used => Start::Settled,
                        Some(row) => {
                            open.push((view.route.clone(), Some(row.clone())));
                            Start::Opening
                        }
                        None => {
                            prepare.push((!seen, key.clone()));
                            Start::Steady
                        }
                    }
                }
                (Start::None | Start::Free, _) => {
                    let key = key.clone();
                    Start::New {
                        brief: matches!(view.agent_start, Start::Free),
                        _wait: cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(STEADY).await;
                            let _ = this.update(cx, |this, cx| {
                                if let Some(view) = this.panes.get_mut(&key) {
                                    view.agent_start = Start::Steady;
                                    cx.notify();
                                }
                            });
                        }),
                    }
                }
                _ => continue,
            };
            if let Some(view) = self.panes.get_mut(&key) {
                if starts {
                    view.terminal.update(cx, |terminal, _| terminal.unused());
                }
                view.agent_start = next;
            }
        }
        self.take_turns(&mut prepare);
        self.rest_agents(cx);
        if !open.is_empty() || !prepare.is_empty() {
            cx.defer_in(window, move |this, window, cx| {
                for (_, key) in prepare {
                    this.prepare_agent(key, window, cx);
                }
                for (route, new) in open {
                    let typing = this.show_agent_surface(&route, true, window, cx);
                    let view = this.panes.get(&route.pane_key());
                    let panel = view.filter(|v| v.show_agent).and_then(|v| v.agent.clone());
                    if let Some((panel, row)) = panel.zip(new) {
                        panel.update(cx, |panel, cx| {
                            panel.starts(&row.backend, row.process, window, cx)
                        });
                        // Its composer is there only now.
                        if typing {
                            this.focus_current(window, cx);
                        }
                    }
                }
            });
        }
    }

    /// Chats in sight are loaded at once. The others follow one after the
    /// other on each host, those of this Screen first.
    fn take_turns(&self, prepare: &mut Vec<(bool, PaneKey)>) {
        let loading = |view: &&PaneView| matches!(view.agent_start, Start::Preparing { .. });
        let loading = self.panes.values().filter(loading);
        let mut busy: HashSet<_> = loading.map(|view| view.route.source_token()).collect();
        let mut chats = self.panes.values().filter(|v| v.agent.is_some()).count();
        let shown = self.current_screen_key();
        prepare.sort_by_key(|(hidden, key)| {
            let screen = self.panes.get(key).map(|view| &view.capture.screen);
            (*hidden, screen != shown.as_ref(), key.pane_id().to_owned())
        });
        prepare.retain(|(hidden, key)| {
            let Some(view) = self.panes.get(key) else {
                return false;
            };
            let source = view.route.source_token();
            let free = view.agent.is_none() && chats < AHEAD && !busy.contains(&source);
            let turn = !hidden || (free && !self.expects_agent_tab(&view.route));
            if turn {
                chats += 1;
                busy.insert(source);
            }
            turn
        });
    }

    fn prepare_agent(&mut self, key: PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let steady = |view: &&PaneView| matches!(view.agent_start, Start::Steady);
        let view = self.panes.get(&key).filter(steady);
        let Some(route) = view.map(|view| view.route.clone()) else {
            return;
        };
        if self.agent_panel(&route, window, cx).is_none() {
            return;
        }
        let pane = key.clone();
        let _limit = cx.spawn(async move |this, cx| {
            for wait in [TURN, PATIENCE - TURN] {
                cx.background_executor().timer(wait).await;
                let last = wait != TURN;
                let _ = this.update(cx, |this, cx| this.give_up_agent(&pane, last, cx));
            }
        });
        if let Some(view) = self.panes.get_mut(&key) {
            view.agent_start = Start::Preparing { _limit };
        }
        self.rest_agents(cx);
    }

    /// Its chat took too long. Out of sight it gets another chance when
    /// somebody looks.
    fn give_up_agent(&mut self, key: &PaneKey, last: bool, cx: &mut Context<Self>) {
        let Some(view) = self.panes.get(key) else {
            return;
        };
        let seen = self.agent_current(&view.route);
        let complete = view.agent.as_ref().is_some_and(|p| p.read(cx).complete());
        if !matches!(view.agent_start, Start::Preparing { .. }) || complete || (seen && !last) {
            return;
        }
        if let Some(view) = self.panes.get_mut(key) {
            view.agent_start = if seen { Start::Settled } else { Start::Steady };
        }
        cx.notify();
    }

    /// A chat keeps its host busy in sight, until it is complete, and while
    /// something of it is under way. At any other time it rests.
    pub(super) fn rest_agents(&self, cx: &mut Context<Self>) {
        for view in self.panes.values() {
            let Some(panel) = &view.agent else {
                continue;
            };
            let seen = view.show_agent && self.agent_current(&view.route);
            let soon = matches!(view.agent_start, Start::Preparing { .. } | Start::Opening);
            let rests = panel.read(cx).resume.is_some();
            if seen || soon {
                if rests {
                    let row = self.agent_row(view);
                    panel.update(cx, |panel, cx| panel.wake(row, cx));
                }
            } else if !rests && !panel.read(cx).under_way() {
                panel.update(cx, |panel, _| panel.suspend());
            }
        }
    }

    /// Changes the surface without the user. The keyboard follows only where
    /// it was in this pane already, and the answer is whether it was.
    fn show_agent_surface(
        &mut self,
        route: &TerminalToken,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let view = self.panes.get(&route.pane_key());
        let Some(view) = view.filter(|v| v.route == *route && v.show_agent != show) else {
            return false;
        };
        let typing = view.terminal.read(cx).has_focus(window)
            || (view.agent.as_ref()).is_some_and(|p| p.read(cx).has_focus(window, cx));
        self.toggle_agent_surface(route, window, cx);
        if typing {
            self.focus_current(window, cx);
        }
        typing
    }

    fn switch_agent(&mut self, route: &TerminalToken, window: &mut Window, cx: &mut Context<Self>) {
        if !self.agent_current(route) {
            return;
        }
        self.focus(route.pane_id(), cx);
        self.toggle_agent_surface(route, window, cx);
        self.focus_current(window, cx);
    }

    /// The chat of a terminal, shown or not.
    fn agent_panel(
        &mut self,
        route: &TerminalToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Panel>> {
        let model = self.model.as_ref()?;
        let endpoint = endpoint(model, route)?;
        let host = self
            .model_for_source(route.source_token().source_id())
            .and_then(SourceWorkspace::target)
            .map(str::to_owned);
        // Its first frame fits when the width of the group is known.
        let model = self.selected_model();
        let slot = model.and_then(|model| model.slot_for(route.pane_id()));
        let slot = slot.and_then(|slot| self.current_layout_key(slot));
        let bounds = slot.and_then(|slot| self.slot_bounds.get(&slot));
        let narrow = bounds.is_some_and(|b| narrow(b.size.width, window));
        // A quiet terminal reports nothing new.
        let reported = self.reported(route);
        let view = self.panes.get_mut(&route.pane_key());
        let view = view.filter(|v| v.route == *route)?;
        if view.agent.is_none() {
            let owner = cx.entity().downgrade();
            let focused = view.terminal_focused.clone();
            let terminal = (view.terminal.clone(), focused, reported);
            let moved = std::mem::take(&mut view.moved);
            let panel = cx.new(|cx| {
                let route = route.clone();
                let mut panel = Panel::new(owner, route, endpoint, host, terminal, window, cx);
                panel.compact = narrow;
                panel.unpack(moved, window, cx);
                panel
            });
            // Out of sight nothing draws it, so nobody would see it complete
            // or done.
            cx.observe(&panel, |_, _, cx| cx.notify()).detach();
            view.agent = Some(panel);
        }
        view.agent.clone()
    }

    fn toggle_agent_surface(
        &mut self,
        route: &TerminalToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.agent_panel(route, window, cx) else {
            return;
        };
        let Some(view) = self.panes.get_mut(&route.pane_key()) else {
            return;
        };
        view.show_agent = !view.show_agent;
        let shown = view.show_agent;
        if !shown {
            release_terminal(view, cx);
        }
        panel.update(cx, |panel, cx| {
            panel.close_picture(window, cx);
            panel.refocus |= shown;
            if !shown {
                panel.drop_held(held::LEFT, cx);
            }
        });
        self.rest_agents(cx);
        self.follow_limits(cx);
        self.sync_agents(cx);
        cx.notify();
    }
}

const RECHECK: std::time::Duration = std::time::Duration::from_millis(50);

/// A message on its way into the history.
struct Pending {
    entry: Entry,
    /// What the CLI records of it, reduced to letters and digits. None until
    /// it goes into the terminal.
    text: Option<String>,
    /// Older messages with the same text cannot stand for this one.
    earlier: HashSet<String>,
    sent: Option<Instant>,
    /// No history has shown it for so long that its host may rest.
    unconfirmed: bool,
    /// Its pictures, in case it comes back.
    photos: Vec<media::Photo>,
}

/// Allowed difference between the clocks of this machine and the agent's.
const CLOCKS: Duration = Duration::from_secs(5);
/// How long a finished agent may take to record a message.
const RECORDED: Duration = Duration::from_secs(8);
/// How long a delivered message keeps its host busy at most.
const CONFIRMED: Duration = Duration::from_secs(60);

/// CLIs record attachments and references with their own marks.
fn letters(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("[Image #") {
        plain.push_str(&rest[..at]);
        rest = rest[at..].split_once(']').map_or("", |(_, tail)| tail);
    }
    plain.push_str(rest);
    plain
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Drop each message that the history shows, one record per message. A message
/// goes to what the terminal shows, which may be another conversation by now.
/// `used` keeps the records of earlier messages, whatever is on display since.
fn settle(
    pending: &mut Vec<Pending>,
    used: &mut HashSet<String>,
    entries: &[Entry],
) -> Vec<(String, String)> {
    let mut recorded = Vec::new();
    pending.retain(|p| {
        let sent = timestamp(p.entry.at.as_deref());
        let found = entries.iter().find(|e| {
            let here = e.session == p.entry.session;
            let clocks = if here { CLOCKS * 24 } else { CLOCKS };
            let at = timestamp(e.at.as_deref());
            e.is_user_input()
                && at.zip(sent).map_or(here, |(at, sent)| at + clocks >= sent)
                && !p.earlier.contains(&e.id)
                && !used.contains(&e.id)
                && Some(letters(&chat::claude_pastes(&e.text))) == p.text
        });
        let Some(entry) = found else { return true };
        used.insert(entry.id.clone());
        recorded.push((p.entry.id.clone(), entry.id.clone()));
        false
    });
    recorded
}

pub(super) struct Panel {
    // A window-local display hint. It never authorizes a session link.
    launch: Option<AgentLaunch>,
    /// The CLI has just started and has not drawn its input line yet.
    starting: Option<live::Starting>,
    /// The draft goes out as soon as the terminal can take it, unless it
    /// changes before.
    held: Option<Held>,
    owner: WeakEntity<Workspace>,
    route: TerminalToken,
    host: Option<String>,
    pid: Option<u32>,
    frame: Arc<Frame>,
    requests: mpsc::Sender<Request>,
    _reader: Task<()>,
    resume: Option<tokio::sync::oneshot::Sender<()>>,
    restoring: Option<(u64, bool)>,
    /// A CLI has started since the chat woke up. Frames before this wake are
    /// of an earlier one, and nothing else has to wait for it.
    awaited: Option<u64>,
    live: Live,
    refocus: bool,
    /// Height below the header in the last frame. A terminal alone in the
    /// pane has as much.
    room: Rc<Cell<Pixels>>,
    /// The running step in the history. Its sign turns, which must not lay
    /// out the history again.
    running: crate::workspace::working::Place,
    seen: bool,
    /// The whole goal is on display, not only its first line.
    goal_open: bool,
    limits: chat::limits::Watch,
    /// The background shell whose output is on display.
    shell: Option<chat::activity::OpenShell>,
    /// Running while the end of the agent has to prove itself.
    ending: Option<gpui::Task<()>>,
    settings: chat::Settings,
    command_only: bool,
    completion: usize,
    dismissed: bool,
    draft_for: Option<Address>,
    /// The process of the new conversation that the composer belonged to.
    new_in: Option<worker::Identity>,
    /// Where the words in the composer were written, if they went along.
    carried: Option<Address>,
    /// What was on display when each subagent was opened. None stands for the
    /// conversation that the host found in the terminal.
    opened_from: HashMap<Address, Option<Address>>,
    press: Option<chat::Press>,
    /// The messages in the order of the last frame.
    rows: std::cell::RefCell<Vec<String>>,
    texts: std::cell::RefCell<HashMap<String, Entity<TextViewState>>>,
    drafts: HashMap<Address, SharedString>,
    focus: FocusHandle,
    search: Entity<InputState>,
    reading: Entity<chat::Part>,
    turn: Entity<chat::Part>,
    draft: Entity<TextareaState>,
    sending: bool,
    media: media::Media,
    pending: Vec<Pending>,
    images: HashMap<String, Arc<gpui_kit::RenderImage>>,
    viewer: Option<crate::workspace::picture::Viewer>,
    picture_load: Option<gpui::Task<()>>,
    picture_files: picture::Files,
    /// Since the last message left, the terminal has shown something other than
    /// the conversation, or a new one has got a record. Not every conversation
    /// has a name to tell it by.
    strayed: bool,
    /// Records of messages from here.
    settled: HashSet<String>,
    /// Drafts with a message that may have arrived. They need a click until
    /// they are sent or empty, even if a held Enter repeats the submit event.
    doubtful: HashSet<Address>,
    compact: bool,
    problem: Option<SharedString>,
    details: bool,
    prompts: bool,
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

/// Whether the header of a chat has no room for words on its buttons.
fn narrow(width: Pixels, window: &Window) -> bool {
    width < window.rem_size() * 32.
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
        (terminal, focused, reported): (Entity<Terminal>, Rc<Cell<bool>>, live::Reported),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pid = endpoint.pid();
        let worker::Connection {
            requests,
            facts,
            mut frames,
        } = endpoint.hub(cx).connect(pid);
        let live = Live::new(terminal, facts, focused, reported, cx);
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
                .auto_grow(2, 8)
                .placeholder("Message the agent…")
        });
        cx.subscribe_in(
            &draft,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                // The field redraws itself and with it everything but the
                // history, which does not depend on the draft.
                InputEvent::Change => {
                    this.dismissed = false;
                    (this.held, this.carried) = (None, None);
                    this.settings.open = false;
                    this.settings.notice = None;
                    this.completion = 0;
                    if this.draft.read(cx).value().trim().is_empty()
                        && this.draft_images().is_empty()
                    {
                        if let Some(place) = &this.draft_for {
                            this.doubtful.remove(place);
                        }
                    }
                }
                InputEvent::PressEnter { shift: false, .. } if !this.requires_click() => {
                    this.send(window, cx)
                }
                _ => {}
            },
        )
        .detach();
        let focus = cx.focus_handle();
        cx.on_focus_out(&focus, window, |this, _, window, cx| {
            this.leave_picture(window, cx)
        })
        .detach();
        let reader = cx.spawn_in(window, async move |this, cx| {
            while frames.changed().await.is_ok() {
                let next = frames.borrow_and_update().clone();
                if this
                    .update_in(cx, |this, window, cx| {
                        if this.accepts(&next) {
                            this.receive(next, window, cx);
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.restoring = None;
                this.awaited = None;
                let lost = "Chat history is unavailable. The terminal works.";
                this.problem = Some(match this.held.take() {
                    Some(_) => format!("Not sent. {lost}").into(),
                    None => lost.into(),
                });
                this.frame = Arc::default();
                cx.notify();
            });
        });
        Self {
            owner,
            launch: None,
            starting: None,
            held: None,
            route,
            host,
            pid,
            frame: Arc::default(),
            requests,
            _reader: reader,
            resume: None,
            restoring: None,
            awaited: None,
            live,
            refocus: true,
            room: Rc::default(),
            running: Default::default(),
            seen: false,
            goal_open: false,
            limits: Default::default(),
            shell: None,
            ending: None,
            settings: Default::default(),
            command_only: false,
            completion: 0,
            dismissed: false,
            draft_for: None,
            new_in: None,
            carried: None,
            opened_from: HashMap::new(),
            press: None,
            rows: Default::default(),
            texts: Default::default(),
            drafts: HashMap::new(),
            focus,
            search,
            reading: chat::Part::history(&cx.entity(), cx),
            turn: chat::Part::turn(&cx.entity(), cx),
            draft,
            sending: false,
            media: media::Media::default(),
            pending: Vec::new(),
            images: HashMap::new(),
            viewer: None,
            picture_load: None,
            picture_files: Default::default(),
            strayed: false,
            settled: HashSet::new(),
            doubtful: HashSet::new(),
            compact: false,
            problem: None,
            details: false,
            prompts: false,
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

    /// Something of this chat is on its way through the terminal or the host.
    fn under_way(&self) -> bool {
        let waits = self.held.is_some() || self.starting.is_some();
        let waits = waits || self.pending.iter().any(|p| !p.unconfirmed);
        waits || self.sending || self.settings.applying || self.media.busy()
    }

    /// The host has nothing to do for a panel out of sight.
    fn suspend(&mut self) {
        if self.resume.is_some() || !self.can_suspend() {
            return;
        }
        self.shell = None;
        let (resume, rx) = tokio::sync::oneshot::channel();
        if self.requests.try_send(Request::Suspend(rx)).is_ok() {
            self.resume = Some(resume);
            self.live.forget();
        }
    }

    /// Something that nobody has sent yet.
    fn has_drafts(&self, cx: &App) -> bool {
        let text = self.draft.read(cx).value();
        // A message on its way can still come back.
        let coming = self.sending;
        coming || !text.trim().is_empty() || !self.drafts.is_empty() || self.media.has_drafts()
    }

    fn can_suspend(&self) -> bool {
        // Older helpers either forget manual Codex links on wake, or lack a
        // wake generation entirely. Keep their open conversation subscribed.
        self.frame.target.as_ref().is_none_or(|t| {
            self.frame.resume_sequence.is_some()
                && (t.automatic() || t.address.backend() != "codex" || self.frame.manual_resume)
        })
    }

    /// Whether a frame is from after the last wake.
    fn accepts(&mut self, next: &Frame) -> bool {
        let expected = self.restoring.map(|(seq, _)| seq).or(self.awaited);
        let seq = next.resume_sequence;
        if expected.is_some_and(|expected| seq.is_some_and(|seq| seq != expected)) {
            return false;
        }
        self.restoring = None;
        self.awaited = None;
        true
    }

    /// The chat is wanted again. The overview goes on while it rests: the same
    /// conversation there permits a cached paint, never a send or control
    /// action.
    fn wake(&mut self, row: Option<&worker::Row>, cx: &mut Context<Self>) {
        if let Some(resume) = self.resume.take() {
            self.reopen(row);
            let _ = resume.send(());
            self.refocus = true;
            self.scan(cx);
            cx.notify();
        }
    }

    fn reopen(&mut self, row: Option<&worker::Row>) {
        let next = self
            .restoring
            .map(|(seq, _)| seq)
            .or(self.awaited.take())
            .or(self.frame.resume_sequence);
        if let Some(seq) = next {
            let same = match &self.frame.target {
                Some(t) if !t.automatic() && self.frame.manual_resume => true,
                Some(t) => row
                    .and_then(|r| r.session.as_ref())
                    .is_some_and(|s| s.address == t.address && s.state.stale != Some(true)),
                // A new conversation has no address, only its process.
                None => {
                    let new = |r: &worker::Row| {
                        r.shown == Some(Shown::New) && r.process == self.frame.process
                    };
                    self.frame.shown == Some(Shown::New)
                        && self.frame.process.is_some()
                        && row.is_some_and(new)
                }
            };
            self.restoring = Some((seq.wrapping_add(1), same));
        } else {
            // A legacy adapter cannot acknowledge a specific wake.
            self.frame = Arc::default();
        }
    }

    /// A new picture of the session from its agent host.
    fn receive(&mut self, next: Arc<Frame>, window: &mut Window, cx: &mut Context<Self>) {
        // Process samples change every second and concern the activity only.
        let old = Arc::make_mut(&mut self.frame);
        old.processes.clone_from(&next.processes);
        let quiet = *old == *next;
        let before = self.stage();
        let place = place(&next);
        if place.is_some() {
            let new = !self.seen && self.live.no_line();
            if let Some(launch) = self.launch.filter(|_| new) {
                self.starting = Some(live::Starting::new(launch.cli.id(), cx));
            }
            self.seen = true;
        }
        let notice = self.settle_in(&next, window, cx);
        for (id, entry) in settle(&mut self.pending, &mut self.settled, &next.entries) {
            self.media.recorded(&id, &entry);
        }
        if self.frame.target != next.target {
            self.live.unclear = None;
            self.settings = Default::default();
            self.command_only = false;
            self.completion = 0;
            self.dismissed = false;
        }
        let left = crate::workspace::agent::place(&self.frame);
        if place != left {
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
            self.details = false;
            self.prompts = false;
            self.searching = false;
            self.open_tools.clear();
            self.close_picture(window, cx);
            self.inspected.clear();
            self.shell = None;
            self.copied = None;
            self.scroll = ScrollHandle::new();
            self.anchor = None;
            self.flash = None;
            // The first conversation of a panel can come with a notice.
            self.problem.take_if(|_| left.is_some());
            self.expanded.clear();
        }
        if let Some(notice) = notice {
            self.problem = Some(notice.into());
        }
        self.sync_images(&next);
        self.texts
            .borrow_mut()
            .retain(|id, _| next.entries.iter().any(|e| e.id == *id));
        self.reconcile_anchor(&next);
        if next.selected().is_some()
            && !self.searching
            && !self.prompts
            && at_chat_end(&self.scroll)
            && (self.frame.entries != next.entries
                || self.frame.tools != next.tools
                || self.frame.thumbnails.len() != next.thumbnails.len())
        {
            self.scroll.scroll_to_bottom();
        }
        let changed = self.frame.target != next.target || self.frame.ready != next.ready;
        self.frame = next;
        if self.frame.ready && place.is_none() {
            // It has ended before it was up.
            self.starting = None;
        }
        self.follow_shown(cx);
        self.follow_limits();
        self.report(cx);
        self.scan_soon(cx);
        self.moved(before, window, cx);
        self.refocus |= self.focus.is_focused(window);
        self.leave_ended(self.stage() == Stage::Nothing, window, cx);
        if changed {
            let owner = self.owner.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |workspace, cx| workspace.sync_agents(cx));
            });
        }
        if quiet {
            self.turn.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }

    /// The agent that was here has ended, so the pane is a terminal again. A
    /// chat that was opened without an agent stays.
    fn leave_ended(&mut self, ended: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.seen || !ended {
            self.ending = None;
        } else if self.ending.is_none() {
            let (owner, route) = (self.owner.clone(), self.route.clone());
            self.ending = Some(cx.spawn_in(window, async move |panel, cx| {
                cx.background_executor().timer(STEADY).await;
                let _ = panel.update(cx, |panel, _| {
                    panel.seen = false;
                    panel.launch = None;
                });
                let _ = owner.update_in(cx, |owner, window, cx| {
                    owner.show_agent_surface(&route, false, window, cx);
                });
            }));
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        let own = self.focus.is_focused(window)
            || self.draft.read(cx).focus_handle(cx).is_focused(window)
            || self.live.terminal.read(cx).has_focus(window);
        // Keep the search field and buttons.
        if own || !self.has_focus(window, cx) {
            self.place_focus(window, cx);
        }
    }

    /// Whatever had the keyboard may be gone in this stage.
    fn place_focus(&self, window: &mut Window, cx: &mut App) {
        // What is typed while the CLI starts is for its first message.
        let chat = matches!(self.stage(), Stage::Chat | Stage::Starting);
        if self.shows_terminal() && !chat {
            self.live
                .terminal
                .update(cx, |terminal, cx| terminal.focus(window, cx));
        } else if chat
            && !self.checking()
            && !self.prompts
            && !self.searching
            && self.subagent().is_none()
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

    /// Only the test answers this panel from now on.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn fixture_host(&mut self, cx: &mut Context<Self>) -> mpsc::Receiver<Request> {
        self._reader = cx.spawn(async |_, _| std::future::pending().await);
        let (tx, rx) = mpsc::channel(4);
        self.requests = tx;
        rx
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn fixture_chat(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> mpsc::Receiver<Request> {
        use agentctl_protocol::Author;
        let address = Address::new("claude", "test").unwrap();
        let mut session = Session::new(address.clone(), SessionState::new(Status::Idle));
        session.can_read = true;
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
        let rx = self.fixture_host(cx);
        self.pending.clear();
        self.frame =
            Arc::new(Frame {
                shown: Some(Shown::Session),
                foreground: Some("claude".into()),
                sessions: vec![session],
                target: Some(worker::Target::manual(address.clone())),
                entries: vec![prompt, reply, peer, second],
                thumbnails: vec![Arc::new(serde_json::from_value(serde_json::json!({
                "key":"test", "entry":"second", "width":2, "height":1,"pixels":"AAAA//////8="
            })).unwrap())],
                ready: true,
                ..Default::default()
            });
        self.sync_images(&self.frame.clone());
        self.select_draft(&address, window, cx);
        self.scan_soon(cx);
        cx.notify();
        rx
    }

    /// The next frame of the host differs in this.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn frame_fixture(
        &mut self,
        change: impl FnOnce(&mut Frame),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = (*self.frame).clone();
        change(&mut next);
        if let Some((awake, _)) = self.restoring {
            next.resume_sequence = Some(awake);
        }
        assert!(self.accepts(&next));
        self.receive(Arc::new(next), window, cx);
    }

    /// The agent read a picture between other steps and one step failed.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn steps_fixture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use agentctl_protocol::{Activity, ActivityKind};
        let mut next = (*self.frame).clone();
        next.pictures = true;
        let mut read = next.entries[1].clone();
        (read.id, read.text) = ("read".into(), "Tool image".into());
        read.phase = Some(Phase::Commentary);
        next.entries.insert(1, read);
        next.thumbnails.push(Arc::new(
            serde_json::from_value(serde_json::json!({
                "key":"seen", "entry":"read", "width":2, "height":1, "pixels":"AAAA//////8="
            }))
            .unwrap(),
        ));
        for (id, status) in [
            ("one", ActivityStatus::Failed),
            ("two", ActivityStatus::Completed),
        ] {
            let address = next.entries[0].session.clone();
            let mut step = Activity::new(id, address, ActivityKind::ToolCall, status, "Read");
            step.turn_id = Some("turn".into());
            next.tools.push(step);
        }
        for e in &mut next.entries[..3] {
            e.turn_id = Some("turn".into());
        }
        self.receive(Arc::new(next), window, cx);
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn summary_fixture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = (*self.frame).clone();
        next.entries[1].phase = Some(Phase::Summary);
        self.receive(Arc::new(next), window, cx);
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn step_fixture(
        &mut self,
        status: ActivityStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use agentctl_protocol::{Activity, ActivityKind};
        let mut next = (*self.frame).clone();
        let address = next.entries[0].session.clone();
        let step = Activity::new("run", address, ActivityKind::ToolCall, status, "Bash");
        next.tools = vec![step];
        for s in &mut next.sessions {
            s.state.status = agentctl_protocol::Status::Busy;
        }
        self.receive(Arc::new(next), window, cx);
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn turns(&self) -> bool {
        self.running.get().is_some()
    }

    /// A subagent at work, and the history the host shows.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn subagent_fixture(
        &mut self,
        shown: &Address,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = (*self.frame).clone();
        if next.sessions.len() == 1 {
            let address = Address::new("claude", "test/subagent/a1").unwrap();
            let mut child = Session::new(address, SessionState::new(Status::Busy));
            child.parent = Some(next.sessions[0].address.clone());
            child.name = Some("Look through the tests".into());
            child.can_read = true;
            next.sessions.push(child);
        }
        let kind = serde_json::json!("background");
        next.sessions[0].ext.insert("kind".into(), kind);
        next.context = Some(worker::SessionContext {
            input_tokens: Some(80_000),
            window: Some(100_000),
            ..Default::default()
        });
        next.target = Some(worker::Target::manual(shown.clone()));
        self.receive(Arc::new(next), window, cx);
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn subagent_waits_fixture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = (*self.frame).clone();
        next.sessions[1].state = SessionState::new(Status::Waiting);
        self.live.status = None;
        self.receive(Arc::new(next), window, cx);
    }

    /// The host reports one more message in the history.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn record_fixture(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = (*self.frame).clone();
        let mut entry = next.entries[0].clone();
        entry.id = format!("recorded-{}", next.entries.len());
        entry.text = text.into();
        next.entries.push(entry);
        self.receive(Arc::new(next), window, cx);
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn run_fixture(&mut self, cli: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = (*self.frame).clone();
        next.foreground = Some(cli.into());
        self.receive(Arc::new(next), window, cx);
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn fixture_restoring(&mut self, cx: &mut Context<Self>) {
        self.restoring = Some((1, false));
        cx.notify();
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn fixture_accepts(&mut self, resume: u64) -> bool {
        self.accepts(&Frame {
            resume_sequence: Some(resume),
            ..Frame::default()
        })
    }

    /// A shell that the agent started, or none, with the activity in sight.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn fixture_shell(&mut self, runs: bool, cx: &mut Context<Self>) {
        let frame = Arc::make_mut(&mut self.frame);
        let shells = runs.then(|| ("task1".to_owned(), "Start the server".to_owned()));
        frame.shell_output = true;
        frame.processes = Some(worker::ProcessSnapshot {
            shells: shells.into_iter().collect(),
            ..Default::default()
        });
        for target in frame.target.iter_mut() {
            *target = serde_json::from_value(serde_json::json!({
                "address": target.address, "process": {"pid": 40, "start": 123}
            }))
            .unwrap();
        }
        self.details = true;
        cx.notify();
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn show_fixture(
        &mut self,
        shown: Option<Shown>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = (*self.frame).clone();
        (next.shown, next.ready) = (shown, true);
        if matches!(shown, None | Some(Shown::Unclear | Shown::New)) {
            next.target = None;
            next.entries.clear();
        } else if let Some(only) = next.sessions.first() {
            next.target = Some(worker::Target::manual(only.address.clone()));
        }
        // The terminal alone has a header too once its agent is known.
        self.launch = Some(AgentLaunch {
            cli: splitty_client_core::shell_profiles::AgentCli::Claude,
            expert: false,
        });
        self.receive(Arc::new(next), window, cx);
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn test_facts(&self) -> (Option<String>, Option<String>) {
        self.live.known()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn test_models(&self) -> bool {
        self.frame.models.is_some()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn test_draft_state(&self, window: &Window, cx: &App) -> (bool, bool, bool) {
        (
            self.stage() == Stage::Chat,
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
    pub(super) fn frame(&self) -> &Frame {
        &self.frame
    }

    /// What the chat says above its composer.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn notice(&self) -> &str {
        self.problem.as_deref().unwrap_or_default()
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
            let image = match t.file() {
                Some(file) => media::full(&file),
                None => t
                    .bgra()
                    .and_then(|bytes| image::RgbaImage::from_raw(t.width, t.height, bytes))
                    .map(|pixels| {
                        Arc::new(gpui_kit::RenderImage::new(vec![image::Frame::new(pixels)]))
                    }),
            };
            if let Some(image) = image {
                self.images.insert(t.key.clone(), image);
            }
        }
    }

    fn select_draft(&mut self, address: &Address, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft_for.as_ref() == Some(address) {
            return;
        }
        self.held = None;
        if let Some(old) = self.draft_for.replace(address.clone()) {
            let text = self.draft.read(cx).value();
            if !text.is_empty() {
                self.drafts.insert(old, text);
            }
        }
        let next = self.drafts.remove(address).unwrap_or_default();
        self.set_draft(next, window, cx);
    }

    /// Two drafts in one. A command in front of other words would take them
    /// along, and a blank makes it part of a message.
    fn join(&self, first: &str, second: &str) -> SharedString {
        if first.trim().is_empty() {
            return second.to_owned().into();
        }
        if second.trim().is_empty() {
            return first.to_owned().into();
        }
        let blank = if self.is_command(first) { " " } else { "" };
        format!("{blank}{first}\n\n{second}").into()
    }

    /// Put a text into the composer, ready to be continued at its end.
    fn set_draft(&self, text: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let content = media::content(&text, self.draft_images().len());
        self.draft.update(cx, |draft, cx| {
            draft.set_value("", window, cx);
            if content.tokens().is_empty() {
                draft.insert(text, window, cx);
            } else {
                draft.set_value(content, window, cx);
                draft.set_selected_range(text.len()..text.len(), cx);
            }
        });
    }

    /// Pick the history on display. Messages go to the terminal regardless.
    fn choose(&mut self, address: Option<Address>, cx: &mut Context<Self>) {
        if self.requests.try_send(Request::Choose(address)).is_err() {
            self.problem = Some("Cannot change the history right now".into());
        }
        cx.notify();
    }

    /// The subagent whose history is on display.
    fn subagent(&self) -> Option<&Session> {
        self.frame.selected().filter(|s| worker::is_subagent(s))
    }

    fn requires_click(&self) -> bool {
        let doubtful = |a: &Address| self.doubtful.contains(a);
        self.draft_for.as_ref().is_some_and(doubtful)
    }

    /// Whether the pane shows this chat and not its terminal. Its tab may be
    /// out of sight, where nobody changes the conversation.
    fn in_pane(&self, cx: &Context<Self>) -> bool {
        self.owner.upgrade().is_some_and(|owner| {
            let pane = owner.read(cx).panes.get(&self.route.pane_key());
            pane.is_some_and(|p| p.show_agent && p.agent.as_ref() == Some(&cx.entity()))
        })
    }

    fn visible_chat(&self, cx: &Context<Self>) -> bool {
        let owner = self.owner.upgrade();
        self.in_pane(cx) && owner.is_some_and(|o| o.read(cx).agent_current(&self.route))
    }

    /// The conversation in the terminal may be another one than before, so the
    /// last page stays out of sight.
    fn checking(&self) -> bool {
        matches!(self.restoring, Some((_, false)))
    }

    /// Nothing may be typed into the terminal.
    fn busy(&self) -> bool {
        self.checks() || self.locked()
    }

    /// Controls say so. The check of a chat that returns is mostly over before
    /// anybody could use them.
    fn locked(&self) -> bool {
        self.checking() || self.sending || self.settings.applying || self.media.busy()
    }

    /// The CLI's own list of sessions, inside the chat like any dialog.
    fn open_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stage() != Stage::Chat || self.busy() {
            return;
        }
        let Some(cli) = self.cli().map(str::to_owned) else {
            return;
        };
        if !matches!(cli.as_str(), "claude" | "codex") {
            return self.run("/resume".into(), window, cx);
        }
        let terminal = self.live.terminal.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let result = typing::press_empty(terminal, &cli, "left", cx).await;
            let _ = this.update(cx, |this, cx| {
                if let Err(refusal) = result {
                    this.problem = Some(refusal.message().into());
                }
                this.scan_soon(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Type a command as if the user had entered it in the terminal.
    fn run(&mut self, command: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.stage() == Stage::Chat && !self.busy() {
            self.settings.open = false;
            self.deliver(command, None, false, window, cx);
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = typing::clean(&self.draft.read(cx).value());
        let command = self.native_draft(cx);
        let images = !self.draft_images().is_empty();
        if self.busy()
            || self.subagent().is_some()
            || (text.trim().is_empty() && !images)
            || (command && images)
        {
            return;
        }
        let owner = self.owner.upgrade();
        let attached = owner.is_some_and(|o| o.read(cx).agent_attached(&self.route));
        if !attached || !self.in_pane(cx) {
            self.problem = Some("Terminal disconnected".into());
            return cx.notify();
        }
        // A message that came back can have joined a newer draft.
        if self.too_many_images() {
            self.problem = Some(media::TOO_LARGE.into());
            return cx.notify();
        }
        if self.stage() != Stage::Chat {
            self.problem = Some(typing::Refusal::NotReady.message().into());
            return cx.notify();
        }
        self.held = None;
        self.arrange_images(window, cx);
        let text = typing::clean(&self.draft.read(cx).value());
        let place = self.draft_for.clone().filter(|_| !command);
        self.draft.update(cx, |s, cx| s.set_value("", window, cx));
        self.deliver(text, place, true, window, cx);
    }

    /// `place` is the conversation whose history will show the message. What
    /// was `written` in the composer returns there if it does not get through.
    fn deliver(
        &mut self,
        text: String,
        place: Option<Address>,
        written: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cli) = self.cli().map(str::to_owned) else {
            return;
        };
        let id = Uuid::new_v4().to_string();
        // What is known about the draft goes with it.
        let doubtful = written
            && self
                .draft_for
                .as_ref()
                .is_some_and(|place| self.doubtful.remove(place));
        if let Some(place) = &place {
            let mut entry = Entry::new(
                &id,
                place.clone(),
                agentctl_protocol::Author::new(AuthorKind::Human, true),
                text.clone(),
            );
            entry.at = OffsetDateTime::now_utc().format(&Rfc3339).ok();
            entry.role = Some(ConversationRole::User);
            if self.pending.len() >= 32 {
                self.pending.remove(0);
            }
            let photos = self.media.submitted(place, &id);
            self.pending.push(Pending {
                entry,
                earlier: self.frame.entries.iter().map(|e| e.id.clone()).collect(),
                text: None,
                sent: None,
                unconfirmed: false,
                photos,
            });
        }
        self.sending = true;
        self.strayed = false;
        self.command_only = false;
        self.prompts = false;
        self.searching = false;
        self.anchor = None;
        self.problem = None;
        self.scroll.scroll_to_bottom();
        cx.notify();
        let terminal = self.live.terminal.downgrade();
        // The message is in the chat already while its pictures travel.
        let own = self.pending.last().filter(|p| p.entry.id == id);
        let photos = own.map_or(&[][..], |p| p.photos.as_slice());
        let pictures = !photos.is_empty();
        let stored = self.store_images(photos, cx);
        cx.spawn_in(window, async move |this, cx| {
            let stored = stored.await;
            // The host may have to say first which conversation is there.
            let open = |this: &mut Self, _: &mut Context<Self>| this.checks() || this.unsettled();
            let mut waited = Duration::ZERO;
            while pictures && waited < held::LIMIT && matches!(this.update(cx, open), Ok(true)) {
                cx.background_executor().timer(RECHECK).await;
                waited += RECHECK;
            }
            let ready = match stored {
                Ok(_) if waited >= held::LIMIT => Err(held::LATE.into()),
                Ok(images) => this
                    .update(cx, |this, cx| {
                        // Storing takes time, in which the user can go on.
                        if this.stage() != Stage::Chat
                            || (!images.is_empty() && !this.may_deliver(&id, cx))
                        {
                            return Err("Message not sent. The session changed.".into());
                        }
                        let writes = typing::plan(&cli, &text, &images);
                        this.media.stored(&id, &text, &images);
                        if let Some(p) = this.pending.iter_mut().find(|p| p.entry.id == id) {
                            p.text = Some(typing::recorded(&writes));
                        }
                        Ok(writes)
                    })
                    .unwrap_or_else(|_| Err("Terminal disconnected".into())),
                Err(problem) => Err(problem),
            };
            let result = match ready {
                Ok(writes) => typing::deliver(terminal, &cli, writes, cx).await,
                Err(problem) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        let before = this.stage();
                        this.sending = false;
                        this.held = None;
                        this.moved(before, window, cx);
                        this.problem = Some(problem);
                        let photos = this.withdraw(&id);
                        if written {
                            this.give_back(place, text, photos, doubtful, window, cx);
                        }
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                // A dialog that opened meanwhile counts from now on.
                let before = this.stage();
                this.sending = false;
                this.moved(before, window, cx);
                match result {
                    Ok(()) => {
                        if std::mem::take(&mut this.live.failing) {
                            this.live.pinned = false;
                        }
                        let sent = Instant::now();
                        if let Some(p) = this.pending.iter_mut().find(|p| p.entry.id == id) {
                            p.sent = Some(sent);
                            this.expire(id.clone(), sent, cx);
                        }
                    }
                    Err(refusal) => {
                        this.problem = Some(refusal.message().into());
                        this.held = None;
                        // What went wrong is on the screen.
                        this.live.failing |= !this.live.pinned;
                        this.live.pinned = true;
                        let photos = this.withdraw(&id);
                        if written {
                            let doubtful = doubtful
                                || matches!(
                                    refusal,
                                    typing::Refusal::Unsent | typing::Refusal::Gone
                                );
                            this.give_back(place, text, photos, doubtful, window, cx);
                        }
                    }
                }
                this.scan_soon(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether a message whose pictures are stored may still go into the
    /// terminal. The user can have used that directly in the meantime, and a
    /// new conversation can have got its name.
    fn may_deliver(&self, id: &str, cx: &Context<Self>) -> bool {
        let own = self.pending.iter().find(|p| p.entry.id == id);
        let place = own.map(|p| &p.entry.session);
        self.stage() == Stage::Chat
            && !self.strayed
            && self.draft_for.as_ref() == place
            && self.in_pane(cx)
    }

    /// Bring the messages that the agent has not taken up yet back into the
    /// composer, as one draft.
    fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.stage() != Stage::Chat {
            return;
        }
        let sent = self.pending.iter().filter(|p| p.sent.is_some());
        let (ids, waiting): (Vec<_>, Vec<_>) = sent
            .map(|p| {
                let text = typing::clean(&p.entry.text);
                let marked = media::pieces(&text, p.photos.len()).into_iter();
                let marked = marked.filter(|piece| matches!(piece, media::Piece::Image(_)));
                let typed = prompt::Typed {
                    images: p.photos.len().saturating_sub(marked.count()),
                    pasted: typing::pastes(&text),
                    text,
                };
                (p.entry.id.clone(), typed)
            })
            .unzip();
        self.focus_draft(window, cx);
        self.sending = true;
        self.problem = None;
        cx.notify();
        let terminal = self.live.terminal.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let result = typing::take_back(terminal, waiting, cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let before = this.stage();
                this.sending = false;
                this.moved(before, window, cx);
                match result {
                    Ok(
                        returned
                        @ (typing::Returned::From(first) | typing::Returned::Partly(first)),
                    ) => {
                        // The newest first: each one goes in front of the draft.
                        for id in ids[first..].iter().rev() {
                            let at = this.pending.iter().position(|p| p.entry.id == *id);
                            let Some(at) = at else {
                                continue;
                            };
                            let p = this.pending.remove(at);
                            let (place, text) = (p.entry.session, p.entry.text);
                            this.give_back(Some(place), text, p.photos, false, window, cx);
                        }
                        if returned == typing::Returned::Partly(first) {
                            this.live.pinned = true;
                            this.problem = Some("Check the input line of the terminal.".into());
                        }
                    }
                    Ok(typing::Returned::Nothing) => {
                        this.problem = Some("The agent has already taken this up.".into());
                    }
                    Ok(typing::Returned::Other) | Err(typing::Refusal::Unsent) => {
                        this.live.pinned = true;
                        this.problem =
                            Some("The messages are in the input line of the terminal.".into());
                    }
                    Err(refusal) => {
                        this.problem = Some(match refusal {
                            typing::Refusal::Gone => refusal.message().into(),
                            _ => "The terminal shows something else right now.".into(),
                        });
                    }
                }
                this.scan_soon(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// End what the agent is doing, so that it takes up what waits.
    fn send_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.stage() != Stage::Chat {
            return;
        }
        self.focus_draft(window, cx);
        self.sending = true;
        self.problem = None;
        cx.notify();
        let terminal = self.live.terminal.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let result = typing::send_now(terminal, cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let before = this.stage();
                this.sending = false;
                this.moved(before, window, cx);
                this.problem = match result {
                    Ok(true) => None,
                    Ok(false) => Some("Not sent. The terminal does not offer it right now.".into()),
                    Err(typing::Refusal::Draft) => {
                        Some("Not sent. The terminal may have text that was not sent yet.".into())
                    }
                    Err(typing::Refusal::NotReady) => {
                        Some("The terminal shows something else right now.".into())
                    }
                    Err(typing::Refusal::Unsent) => {
                        Some("The terminal still shows a waiting message.".into())
                    }
                    Err(refusal) => Some(refusal.message().into()),
                };
                this.scan_soon(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The CLI took the message. If its record never appears here, it belongs
    /// to a conversation that the terminal no longer shows.
    fn expire(&self, id: String, sent: Instant, cx: &mut Context<Self>) {
        // A message that waits gets a different label, and later one that
        // nothing has confirmed.
        let waits = chat::QUEUED + Duration::from_millis(50);
        for (after, unconfirmed) in [(waits, false), (CONFIRMED, true)] {
            let id = id.clone();
            let after = after.saturating_sub(sent.elapsed());
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(after).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(p) = this.pending.iter_mut().find(|p| p.entry.id == id) {
                        p.unconfirmed |= unconfirmed;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(RECORDED).await;
            let done = this.update(cx, |this, cx| {
                let Some(at) = this.pending.iter().position(|p| p.entry.id == id) else {
                    return true;
                };
                // Only a history that was read can say that it is not there.
                let read = !this.checks() && this.loaded() && this.frame.problem.is_none();
                let readable = read && this.frame.selected().is_some_and(|s| s.can_read);
                if this.active() || this.stage() != Stage::Chat || !readable {
                    return false;
                }
                this.pending.remove(at);
                cx.notify();
                true
            });
            if done.unwrap_or(true) {
                break;
            }
        })
        .detach();
    }

    /// Take a message out that did not get through, and return its pictures.
    fn withdraw(&mut self, id: &str) -> Vec<media::Photo> {
        let at = self.pending.iter().position(|p| p.entry.id == id);
        at.map_or_else(Vec::new, |at| self.pending.remove(at).photos)
    }

    /// Return a message to its draft. Words written meanwhile follow it.
    fn give_back(
        &mut self,
        place: Option<Address>,
        text: String,
        photos: Vec<media::Photo>,
        doubtful: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = match place.or_else(|| self.draft_for.clone()) {
            // The conversation may have received its address meanwhile.
            Some(place) if place.id() == NEW => self.draft_for.clone().unwrap_or(place),
            Some(place) => place,
            None => return,
        };
        let shown = self.draft_for.as_ref() == Some(&place);
        let newer = if shown {
            self.draft.read(cx).value()
        } else {
            self.drafts.remove(&place).unwrap_or_default()
        };
        // Its pictures come first again.
        let back = photos.len();
        let newer = media::renumber(&newer, self.media.count(&place), |n| Some(n + back));
        let draft = self.join(&text, &newer);
        self.media.restore(&place, photos);
        if shown {
            self.set_draft(draft, window, cx);
        } else {
            self.drafts.insert(place.clone(), draft);
        }
        if doubtful {
            self.doubtful.insert(place);
        }
    }

    /// A placeholder until the CLI has recorded the first message, and while
    /// it starts.
    fn session(&self) -> Option<std::borrow::Cow<'_, Session>> {
        if let Some(session) = self.frame.selected().filter(|_| self.starting.is_none()) {
            return Some(std::borrow::Cow::Borrowed(session));
        }
        let mut session = Session::new(
            Address::new(self.cli()?, NEW).ok()?,
            SessionState::new(Status::Idle),
        );
        session.can_read = true;
        Some(std::borrow::Cow::Owned(session))
    }

    fn provider(&self) -> Option<&str> {
        self.cli().or_else(|| self.launch.map(|l| l.cli.id()))
    }
}

/// Stands for a conversation without an address.
const NEW: &str = "new";

/// Where a draft belongs. None while there is no agent.
fn place(frame: &Frame) -> Option<Address> {
    if let Some(address) = frame.address() {
        return Some(address.clone());
    }
    if frame.shown == Some(Shown::Nothing) {
        return None;
    }
    Address::new(frame.foreground.as_deref()?, NEW).ok()
}

fn session_time(session: &Session) -> Option<OffsetDateTime> {
    timestamp(session.updated_at.as_deref()).or_else(|| timestamp(session.started_at.as_deref()))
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

fn status(s: &Session) -> String {
    if waiting(s) {
        let detail = s.state.detail.as_deref().filter(|v| !v.is_empty());
        return match (s.state.waiting_for, detail) {
            (Some(agentctl_protocol::WaitingFor::Permission), Some("permission prompt") | None) => {
                "Needs your approval"
            }
            (Some(agentctl_protocol::WaitingFor::UserInput), Some("input needed") | None) => {
                "Has a question"
            }
            (_, Some(text)) => excerpt(text, 100),
            _ => "Needs you",
        }
        .to_owned();
    }
    match s.state.status {
        _ if s.state.stale == Some(true) => "Not up to date",
        Status::Idle => "Ready",
        Status::Busy => "Working",
        Status::Failed => "Failed",
        Status::Offline => "Ended",
        // Antigravity publishes no status outside its terminal.
        _ => "Open",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::{letters, settle, status, Address, Entry, Pending, Session, SessionState, Status};
    use agentctl_protocol::{Author, AuthorKind, ConversationRole};
    use std::collections::HashSet;

    #[test]
    fn a_sent_message_gives_way_to_its_own_record_only() {
        let address = Address::new("claude", "one").unwrap();
        let entry = |id: &str, text: &str, kind| {
            let mut e = Entry::new(id, address.clone(), Author::new(kind, false), text);
            e.role = Some(if kind == AuthorKind::Assistant {
                ConversationRole::Assistant
            } else {
                ConversationRole::User
            });
            e
        };
        let message = |text: &str, earlier: &[&str]| Pending {
            entry: entry("local", text, AuthorKind::Human),
            text: Some(letters(text)),
            earlier: earlier
                .iter()
                .map(|id| (*id).to_owned())
                .collect::<HashSet<_>>(),
            sent: None,
            unconfirmed: false,
            photos: Vec::new(),
        };
        let old = entry("old", "Continue", AuthorKind::Unknown);
        let echo = entry("echo", "Continue", AuthorKind::Assistant);
        let mut pending = vec![message("Continue", &["old"]), message("continue", &["old"])];
        let mut used = HashSet::new();
        settle(&mut pending, &mut used, &[old.clone(), echo.clone()]);
        assert_eq!(pending.len(), 2, "an older record and a reply do not count");
        let new = entry("new", "Continue ", AuthorKind::Unknown);
        let records = [old, echo, new];
        for _ in 0..2 {
            settle(&mut pending, &mut used, &records);
            assert_eq!(pending.len(), 1, "one record stands for one message");
        }

        // The history went away and came back after the next message.
        let mut later = vec![message("continue", &["old"])];
        settle(&mut later, &mut used, &records);
        assert_eq!(later.len(), 1);
        // An older one with the same words was not on display either.
        later[0].earlier.clear();
        later[0].entry.at = Some("2026-01-01T10:00:00Z".into());
        let mut older = entry("older", "continue", AuthorKind::Unknown);
        older.at = Some("2026-01-01T09:50:00Z".into());
        settle(&mut later, &mut used, &[older]);
        assert_eq!(later.len(), 1);

        // Marks that the CLIs add to attachments, references and pastes.
        for (sent, recorded) in [
            ("What is this?", "[Image #1] What is this? "),
            ("look at @notes.md", "look at @[notes.md]"),
            (
                "one\ntwo",
                "\n\n<pasted_content id=\"52ae\">\none\ntwo\n</pasted_content id=\"52ae\">\n",
            ),
        ] {
            let mut pending = vec![message(sent, &[])];
            settle(
                &mut pending,
                &mut HashSet::new(),
                &[entry("e", recorded, AuthorKind::Unknown)],
            );
            assert!(pending.is_empty(), "{recorded}");
        }
        // The terminal went on to another conversation. Only a record from
        // after the message can be its own.
        let mut other = vec![message("one", &[])];
        other[0].entry.at = Some("2026-01-01T10:00:00Z".into());
        let mut elsewhere = entry("e", "one", AuthorKind::Unknown);
        elsewhere.session = Address::new("claude", "two").unwrap();
        settle(
            &mut other,
            &mut HashSet::new(),
            std::slice::from_ref(&elsewhere),
        );
        elsewhere.at = Some("2026-01-01T09:00:00Z".into());
        settle(
            &mut other,
            &mut HashSet::new(),
            std::slice::from_ref(&elsewhere),
        );
        assert_eq!(other.len(), 1);
        elsewhere.at = Some("2026-01-01T10:00:01Z".into());
        settle(&mut other, &mut HashSet::new(), &[elsewhere]);
        assert!(other.is_empty());
    }

    #[test]
    fn a_session_state_reads_as_what_the_user_can_do() {
        let mut s = Session::new(
            Address::new("claude", "one").unwrap(),
            SessionState::new(Status::Idle),
        );
        assert_eq!(status(&s), "Ready");
        s.state.status = Status::Busy;
        assert_eq!(status(&s), "Working");
        s.state.waiting_for = Some(agentctl_protocol::WaitingFor::Permission);
        s.state.detail = Some("permission prompt".into());
        assert_eq!(status(&s), "Needs your approval");
        s.state.waiting_for = None;
        s.state.stale = Some(true);
        assert_eq!(status(&s), "Not up to date");
    }
}

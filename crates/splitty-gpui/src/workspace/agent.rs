//! An alternative surface for a live terminal. Its subscription and
//! terminal entity remain owned by PaneView in both modes.
mod chat;
mod fitting;
mod helper;
mod link;
mod live;
mod media;
mod menu;
mod moved;
mod outgoing;
mod picture;
mod prompt;
mod reading;
mod typing;
mod voice;
use super::picture::Shows as _;
use super::*;
use agentctl_protocol::{
    ActivityStatus, Address, AuthorKind, ConversationRole, Entry, Phase, Session, SessionState,
    StateSource, Status,
};
pub(super) use chat::{backend_name, clock};
use fitting::Fitting;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::button::ButtonGroup;
use gpui_kit::component::input::{Textarea, TextareaState};
use helper::Helper;
pub(super) use helper::{follow_service, service_ended};
use link::{Gap, Link};
use live::{Live, Stage};
pub(super) use media::reduced;
#[cfg(all(test, feature = "ui-test-support"))]
pub(super) use menu::fixture_process;
pub(super) use menu::Agents;
pub(crate) use moved::Moved;
use splitty_client_core::agent as worker;
use splitty_client_core::shell_profiles::AgentLaunch;
use time::{format_description::well_known::Rfc3339, macros::format_description, OffsetDateTime};
pub(super) use voice::{Addressee, Letter, STARTING};
#[cfg(all(test, feature = "ui-test-support"))]
pub(super) use worker::Request as TestRequest;
use worker::{waiting, Frame, Request, Shown, Todo};

enum Endpoint {
    Local(Option<u32>),
    Remote(Arc<worker::Hub>, u32),
}

impl Endpoint {
    /// None where its helper has ended.
    fn hub(&self, cx: &mut App) -> Option<Arc<worker::Hub>> {
        let hub = match self {
            Self::Local(_) => Helper::hub(cx),
            Self::Remote(hub, _) => Some(hub.clone()),
        };
        hub.filter(|hub| !hub.is_gone())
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

/// How much room the switch between terminal and chat has.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SwitchSize {
    Labels,
    Icons,
    /// Icons a finger can hit.
    Touch,
}
impl SwitchSize {
    fn new(compact: bool) -> Self {
        if compact {
            Self::Icons
        } else {
            Self::Labels
        }
    }
}

pub(super) fn mode_switch(
    owner: WeakEntity<Workspace>,
    route: &TerminalToken,
    chat: bool,
    size: SwitchSize,
    cx: &App,
) -> Div {
    let button = |show_agent: bool, label: &'static str, icon: IconName| {
        let route = route.clone();
        let owner = owner.clone();
        Button::new(label)
            .icon(Icon::new(icon))
            .when(size == SwitchSize::Labels, |b| b.label(label))
            .when(size == SwitchSize::Touch, |b| {
                b.w(chrome_rems(super::compact::TOUCH))
                    .h(chrome_rems(super::compact::TOUCH))
            })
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
    let id = SharedString::from(format!("agent-mode-{}", route.pane_key()));
    let group = ButtonGroup::new(id)
        .small()
        .child(button(false, "Terminal", IconName::Terminal))
        .child(button(true, "Chat", IconName::MessageSquare));
    let switch = div().flex_none().debug_selector(|| "agent-mode".into());
    switch.child(group)
}

/// How long an agent has to be gone before the terminal comes back: an update
/// that restarts the CLI is no end. One that may only print something, like
/// `claude --version`, has to run as long before its chat opens by itself.
const STEADY: Duration = Duration::from_secs(1);
/// Whoever has looked at the terminal for this long, without a complete chat,
/// keeps it.
const PATIENCE: Duration = Duration::from_secs(15);
/// An answer of the overview can be from before this terminal was there. The
/// host looks again every second.
const FREE: Duration = Duration::from_secs(2);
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
    Free { since: std::time::Instant },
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
    /// So it was in another window. The overview of this one can be older than
    /// the terminal here and has to find its agent first.
    Moved,
}

/// The terminal has its pane for itself again.
fn release_terminal(view: &PaneView, cx: &mut App) {
    view.terminal_focused.set(false);
    view.terminal
        .update(cx, |terminal, cx| terminal.set_inset(None, cx));
}

impl Workspace {
    /// The integration was turned on or off. Agents go on either way.
    pub(super) fn agents_switched(&mut self, cx: &mut Context<Self>) {
        if !self.tab_prefs.agents {
            for view in self.panes.values_mut().filter(|v| v.agent.is_some()) {
                view.show_agent = false;
                release_terminal(view, cx);
                // Drafts are there again when the integration is.
                if let Some(panel) = view.agent.as_ref().filter(|p| p.read(cx).has_drafts(cx)) {
                    panel.update(cx, |panel, _| {
                        panel.refuse(outgoing::LEFT);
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

    /// Whether the user sees this terminal or its chat, also while its host is
    /// away. No pane counts as visible then.
    pub(super) fn agent_in_sight(&self, route: &TerminalToken) -> bool {
        let pane = route.pane_key();
        let id = pane.source_id();
        let last = || {
            let model = self.selected_model()?;
            let model = Some(model).filter(|m| m.source_token().source_id() == id)?;
            let panes = model.displayed_panes();
            Some(panes.iter().any(|shown| shown == pane.pane_id()))
        };
        self.tab_prefs.agents
            && self.destination == Destination::Screens
            && (self.visible.contains(&pane)
                || (self.execution_token(id).is_none() && last() == Some(true)))
    }

    /// The same, and its host can be asked.
    pub(super) fn agent_current(&self, route: &TerminalToken) -> bool {
        let model = self.model.as_ref();
        let endpoint = model.and_then(|model| endpoint(model, route));
        endpoint.is_some() && self.agent_in_sight(route)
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
                    if panel.unsettled() {
                        cx.defer_in(window, Panel::settle);
                    }
                    // The host says nothing to a chat that rests or has lost it.
                    if panel.resume.is_some() || panel.loss().is_some() {
                        panel.leave_ended(running == Some(false), window, cx);
                    }
                });
            }
            let now = cx.background_executor().now();
            // An agent that has just started is there because of what was typed
            // before. An older host does not say so, but the window has seen it.
            let starts = match (&view.agent_start, row.map(|r| r.fresh)) {
                (Start::None | Start::Free { .. }, Some(Some(fresh))) => fresh,
                (Start::Free { since }, Some(None)) => now.duration_since(*since) >= FREE,
                _ => false,
            };
            let used = !starts && view.terminal.read(cx).used();
            let next = match (&view.agent_start, running) {
                (Start::Moved, Some(true)) => Start::Settled,
                (Start::Moved, _) => continue,
                (Start::Settled, _) if view.show_agent => continue,
                _ if view.show_agent => Start::Settled,
                (Start::Free { .. }, Some(false)) | (_, None) => continue,
                (_, Some(false)) => Start::Free { since: now },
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
                (Start::None | Start::Free { .. }, _) => {
                    let key = key.clone();
                    Start::New {
                        brief: matches!(view.agent_start, Start::Free { .. }),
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
        self.join_agents(window, cx);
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
            let rests = panel.read(cx).resume.is_some();
            if self.wants_agent(view) {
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
        if !self.agent_in_sight(route) {
            return;
        }
        let view = self.panes.get(&route.pane_key());
        if view.is_none_or(|view| view.agent.is_none()) && !self.agent_current(route) {
            // Only its host can open one.
            return self.tell_away(route.source_token().source_id(), cx);
        }
        self.focus(route.pane_id(), cx);
        self.toggle_agent_surface(route, window, cx);
        self.focus_current(window, cx);
    }

    /// Apply chat preferences on creation, settings changes and visibility changes.
    pub(super) fn sync_chat_settings(&self, cx: &mut Context<Self>) {
        let prefs = self.tab_prefs;
        for (pane, view) in &self.panes {
            let Some(panel) = &view.agent else { continue };
            let visible = view.show_agent && self.view_watch.seen(pane);
            panel.update(cx, |panel, cx| {
                if panel.show_subagent_results != prefs.show_subagent_results
                    || panel.show_chat_events != prefs.show_chat_events
                {
                    panel.show_subagent_results = prefs.show_subagent_results;
                    panel.show_chat_events = prefs.show_chat_events;
                    cx.notify();
                }
                panel.sync_limits(prefs.agent_limits, visible, cx);
                panel.sync_amount(visible, cx);
            });
        }
    }

    /// The chat of a terminal, shown or not.
    fn agent_panel(
        &mut self,
        route: &TerminalToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Panel>> {
        let view = self.panes.get(&route.pane_key());
        let view = view.filter(|view| view.route == *route)?;
        if view.agent.is_some() {
            return view.agent.clone();
        }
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
        let view = self.panes.get_mut(&route.pane_key())?;
        let owner = cx.entity().downgrade();
        let focused = view.terminal_focused.clone();
        let terminal = (view.terminal.clone(), focused, reported);
        let moved = std::mem::take(&mut view.moved);
        let panel = cx.new(|cx| {
            let route = route.clone();
            let mut panel = Panel::new(owner, route, endpoint, host, terminal, window, cx);
            panel.compact = narrow;
            panel.show_subagent_results = self.tab_prefs.show_subagent_results;
            panel.show_chat_events = self.tab_prefs.show_chat_events;
            panel.unpack(moved, window, cx);
            panel
        });
        // Out of sight nothing draws it, so nobody would see it complete or
        // done.
        cx.observe(&panel, |_, _, cx| cx.notify()).detach();
        view.agent = Some(panel);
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
                panel.refuse(outgoing::LEFT);
            }
        });
        self.rest_agents(cx);
        self.sync_chat_settings(cx);
        self.sync_agents(cx);
        cx.notify();
    }
}

/// A message on its way into the history.
struct Pending {
    /// Its session is the conversation that it was written for.
    entry: Entry,
    ticket: outgoing::Ticket,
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
/// Others can write there as well, so until it has gone out only its very text
/// counts, and none that has pictures. `used` keeps the records of earlier
/// messages, whatever is on display since.
fn settle(
    pending: &mut Vec<Pending>,
    used: &mut HashSet<String>,
    entries: &[Entry],
) -> Vec<(String, String)> {
    let mut recorded = Vec::new();
    pending.retain_mut(|p| {
        let sent = timestamp(p.entry.at.as_deref());
        // Nobody can type a tab into the line.
        let exact = |text: &str| typing::clean(text).trim().replace('\t', "    ");
        let own = exact(&p.entry.text);
        let same = |recorded: &str| {
            Some(letters(recorded)) == p.text
                && (p.sent.is_some() || p.photos.is_empty() && exact(recorded) == own)
        };
        let found = entries.iter().find(|e| {
            let here = e.session == p.entry.session;
            let clocks = if here { CLOCKS * 24 } else { CLOCKS };
            let at = timestamp(e.at.as_deref());
            chat::prompt(e)
                && at.zip(sent).map_or(here, |(at, sent)| at + clocks >= sent)
                && !p.earlier.contains(&e.id)
                && !used.contains(&e.id)
                && same(&chat::recorded_input(e))
        });
        let Some(entry) = found else { return true };
        used.insert(entry.id.clone());
        recorded.push((p.entry.id.clone(), entry.id.clone()));
        p.tell(Ok(()));
        false
    });
    recorded
}

pub(super) struct Panel {
    // A window-local display hint. It never authorizes a session link.
    launch: Option<AgentLaunch>,
    /// The CLI has just started and has not drawn its input line yet.
    starting: Option<live::Starting>,
    owner: WeakEntity<Workspace>,
    route: TerminalToken,
    host: Option<String>,
    pid: Option<u32>,
    frame: Arc<Frame>,
    requests: mpsc::Sender<Request>,
    _reader: Task<()>,
    link: Link,
    gap: Option<Gap>,
    resume: Option<tokio::sync::oneshot::Sender<()>>,
    restoring: Option<(u64, bool)>,
    /// A CLI has started since the chat woke up. Frames before this wake are
    /// of an earlier one, and nothing else has to wait for it.
    awaited: Option<u64>,
    /// The host has told which conversation there is, since the CLI started or
    /// the chat came back.
    answered: bool,
    live: Live,
    refocus: bool,
    /// Height below the header in the last frame. A terminal alone in the
    /// pane has as much.
    room: Rc<Cell<Pixels>>,
    /// The width in the last frame and when it changed.
    width: Rc<Cell<(Pixels, Option<Instant>)>>,
    /// Live text can arrive more often than a long history can be laid out.
    last_text_change: Option<Instant>,
    /// The last frame has left out messages far from sight.
    partial: Cell<bool>,
    /// Waits for the pane to keep its size, to lay all of them out again.
    settles: Option<gpui::Task<()>>,
    /// The running step in the history. Its sign turns, which must not lay
    /// out the history again.
    running: crate::workspace::working::Place,
    seen: bool,
    /// The whole goal is on display, not only its first line.
    goal_open: bool,
    todos_open: bool,
    limits: chat::limits::Watch,
    amount: chat::amount::Amount,
    show_subagent_results: bool,
    show_chat_events: bool,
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
    /// Where the words in the composer were written, if they went along, and
    /// what it held then, with the keys of its pictures.
    carried: Option<(Address, (SharedString, Vec<String>))>,
    /// What was on display when each subagent was opened. None stands for the
    /// conversation that the host found in the terminal.
    opened_from: HashMap<Address, Option<Address>>,
    press: Option<chat::Press>,
    /// The messages in the order of the last frame.
    rows: std::cell::RefCell<Vec<String>>,
    /// Text loaded by the reader. Never part of the evidence for a send.
    earlier: reading::Pages,
    texts: std::cell::RefCell<HashMap<String, chat::Text>>,
    /// The message in which the pointer is over the name of a file.
    over_name: Option<String>,
    /// What stays in its place while the history is laid out anew.
    position: Rc<chat::Position>,
    /// Nothing moves any more, and the next frame puts that right.
    rests: Cell<bool>,
    drafts: HashMap<Address, SharedString>,
    focus: FocusHandle,
    search: Entity<InputState>,
    reading: Entity<chat::Part>,
    turn: Entity<chat::Part>,
    draft: Entity<TextareaState>,
    /// The draft takes fewer lines, beside a keyboard that leaves little room.
    cramped: bool,
    sending: bool,
    media: media::Media,
    pending: Vec<Pending>,
    images: HashMap<String, Arc<gpui_kit::RenderImage>>,
    viewer: Option<crate::workspace::picture::Viewer>,
    picture_load: Option<gpui::Task<()>>,
    /// The one in `viewer`, by where it comes from and its key.
    open_picture: Option<picture::Shown>,
    /// The pictures of the chat in the last frame, in their order.
    shown_pictures: RefCell<Vec<picture::Shown>>,
    picture_files: picture::Files,
    /// Records of messages from here.
    settled: HashSet<String>,
    /// What the terminal can have of a draft that was a message before. One
    /// that may have arrived needs a click until it is sent or empty, even if a
    /// held Enter repeats the submit event.
    doubtful: HashSet<Address>,
    /// A temporary look at the terminal after a refusal.
    inspection: Option<outgoing::Inspection>,
    compact: bool,
    problem: Option<SharedString>,
    details: bool,
    /// The details also list the subagents that are over.
    finished: bool,
    prompts: bool,
    hit_cache: std::cell::RefCell<Option<chat::Matches>>,
    search_at: std::cell::Cell<usize>,
    searching: bool,
    scroll: ScrollHandle,
    // Use the entry identity rather than an index into a rolling history page.
    anchor: Option<String>,
    flash: Option<Task<()>>,
    /// Messages in this page's tool records, parsed once across redraws.
    dispatches: HashMap<String, chat::dispatch::Message>,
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
    // A wheel event can push the offset past the top until the next layout.
    scroll.max_offset().y + scroll.offset().y.min(Pixels::ZERO) <= px(3.)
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
            frames,
        } = link::connect(&endpoint, cx);
        cx.subscribe_in(&terminal, window, |this, _, entered, window, cx| {
            this.entered(entered, window, cx)
        })
        .detach();
        let live = Live::new(terminal, facts, focused, reported, cx);
        let search = cx
            .new(|cx| InputState::new(window, cx).placeholder("Find sessions or recent messages"));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_at.set(0);
                this.hit_cache.take();
                cx.notify()
            }
        })
        .detach();
        let draft = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .auto_grow(chat::DRAFT_ROWS.0, chat::DRAFT_ROWS.1)
                .placeholder("Message the agent…")
                // What a software keyboard does for prose. A terminal takes
                // everything as typed.
                .autocorrect(true)
                .autocapitalize(Autocapitalize::Sentences)
        });
        cx.subscribe_in(
            &draft,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                // The field redraws itself and with it everything but the
                // history, which does not depend on the draft.
                InputEvent::Change => {
                    this.dismissed = false;
                    this.settings.open = false;
                    this.settings.notice = None;
                    this.completion = 0;
                    if let Some(place) = &this.draft_for {
                        let text = this.draft.read(cx).value();
                        this.media.marked(place, &text, true);
                    }
                    this.draft_changed(cx);
                }
                InputEvent::PressEnter { shift: false, .. }
                    if !this.requires_click() && !this.reading_instead() =>
                {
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
        let reader = Self::listen(frames, window, cx);
        Self {
            owner,
            launch: None,
            starting: None,
            route,
            host,
            pid,
            frame: Arc::default(),
            requests,
            _reader: reader,
            link: Link::default(),
            gap: None,
            resume: None,
            restoring: None,
            awaited: None,
            answered: false,
            live,
            refocus: true,
            room: Rc::default(),
            width: Rc::default(),
            last_text_change: None,
            partial: Cell::default(),
            settles: None,
            running: Default::default(),
            seen: false,
            goal_open: false,
            todos_open: false,
            limits: Default::default(),
            amount: Default::default(),
            show_subagent_results: true,
            show_chat_events: true,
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
            earlier: Default::default(),
            texts: Default::default(),
            over_name: None,
            position: Rc::default(),
            rests: Cell::default(),
            drafts: HashMap::new(),
            focus,
            search,
            reading: chat::Part::history(&cx.entity(), cx),
            turn: chat::Part::turn(&cx.entity(), cx),
            draft,
            cramped: false,
            sending: false,
            media: media::Media::default(),
            pending: Vec::new(),
            images: HashMap::new(),
            viewer: None,
            picture_load: None,
            open_picture: None,
            shown_pictures: RefCell::default(),
            picture_files: Default::default(),
            settled: HashSet::new(),
            doubtful: HashSet::new(),
            inspection: None,
            compact: false,
            problem: None,
            details: false,
            finished: false,
            prompts: false,
            hit_cache: Default::default(),
            search_at: Default::default(),
            searching: false,
            scroll: ScrollHandle::new(),
            anchor: None,
            flash: None,
            dispatches: HashMap::new(),
            open_tools: HashSet::new(),
            inspected: HashSet::new(),
            copied: None,
            expanded: HashSet::new(),
        }
    }

    /// Something of this chat is on its way through the terminal or the host.
    fn under_way(&self) -> bool {
        let waits = self.starting.is_some() || self.pending.iter().any(|p| !p.unconfirmed);
        waits || self.sending || self.settings.applying || self.media.busy()
    }

    /// The host has nothing to do for a panel out of sight.
    fn suspend(&mut self) {
        if self.resume.is_some() || !self.is_live() || !self.can_suspend() {
            return;
        }
        self.gap = None;
        self.shell = None;
        let (resume, rx) = tokio::sync::oneshot::channel();
        if self.requests.try_send(Request::Suspend(rx)).is_ok() {
            self.resume = Some(resume);
            self.live.forget();
            self.live.unclear = None;
        }
    }

    /// Something that nobody has sent yet.
    fn has_drafts(&self, cx: &App) -> bool {
        let text = self.draft.read(cx).value();
        // A message on its way can still come back.
        let coming = self.sending || self.waiting();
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
        // Questions count from now on.
        self.refocus |= self.restoring.take().is_some();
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
        self.answered = false;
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
            self.dispatches.clear();
        }
    }

    /// Drop the messages that this history shows.
    fn confirm(&mut self, frame: &Frame) {
        for (id, entry) in settle(&mut self.pending, &mut self.settled, &frame.entries) {
            self.media.recorded(&id, &entry);
        }
    }

    /// A new picture of the session from its agent host.
    fn receive(&mut self, mut next: Arc<Frame>, window: &mut Window, cx: &mut Context<Self>) {
        let reads_end = at_chat_end(&self.scroll) && self.flash.is_none();
        let left = place(&self.frame);
        let place = place(&next);
        if place != left {
            self.earlier = Default::default();
        } else if place.is_some() {
            if !reads_end {
                reading::keep(&self.frame, &mut next);
                if self.frame.entries.first().map(|e| &e.id) != next.entries.first().map(|e| &e.id)
                {
                    self.rests.set(true);
                }
            }
            self.earlier.follow(&mut next);
        }
        // Process samples change every second and concern the activity only.
        if self.frame.processes != next.processes {
            Arc::make_mut(&mut self.frame)
                .processes
                .clone_from(&next.processes);
        }
        let text_changed = self.frame.writing != next.writing;
        if text_changed && !next.writing.is_empty() {
            self.last_text_change = Some(cx.background_executor().now());
        }
        let quiet = !text_changed && self.frame == next;
        let before = self.stage();
        if place.is_some() {
            let new = !self.seen && self.live.no_line();
            if let Some(launch) = self.launch.filter(|_| new) {
                self.starting = Some(live::Starting::new(launch.cli.id(), cx));
            }
            self.seen = true;
        }
        let notice = self.settle_in(&next, window, cx);
        self.confirm(&next);
        self.confirm_returned(&next, window, cx);
        if self.frame.target != next.target {
            self.live.unclear = None;
            self.settings = Default::default();
            self.command_only = false;
            self.completion = 0;
            self.dismissed = false;
        }
        if place != left {
            if next.address().is_none() || !self.follows_returned() {
                self.end_inspection(cx);
            }
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
            self.details = false;
            self.finished = false;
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
            self.problem
                .take_if(|_| left.is_some() && self.inspection.is_none());
            self.expanded.clear();
        }
        if notice.is_some() {
            self.problem = notice;
        }
        self.sync_images(&next);
        self.record_writing(&next);
        self.reconcile_anchor(&next);
        let steps_changed =
            self.frame.tools != next.tools || self.frame.tool_inputs != next.tool_inputs;
        if steps_changed || self.frame.address() != next.address() {
            self.dispatches = chat::dispatch::messages(&next);
        }
        if next.selected().is_some()
            && !self.searching
            && !self.prompts
            && reads_end
            && (text_changed
                || self.frame.entries != next.entries
                || steps_changed
                || self.chat_events_changed(&next)
                || (self.show_subagent_results
                    && self.frame.subagent_results != next.subagent_results)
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
        self.answered |= self.frame.ready && !self.unknown();
        self.follow_shown(cx);
        self.follow_limits();
        self.follow_amount(cx);
        self.report(cx);
        self.scan(cx);
        self.review();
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

    /// The agent has ended a moment ago. The pane shows its terminal already,
    /// and the chat stays around it in case the agent is back at once.
    fn ends(&self) -> bool {
        let waits = self.ending.as_ref().is_some_and(|wait| !wait.is_ready());
        waits && self.stage() == Stage::Nothing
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

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = self.focus.is_focused(window)
            || self.draft.read(cx).focus_handle(cx).is_focused(window)
            || self.live.terminal.read(cx).has_focus(window);
        // Keep the search field and buttons.
        if own || !self.has_focus(window, cx) {
            self.place_focus(window, cx);
        }
    }

    /// Whatever had the keyboard may be gone in this stage.
    fn place_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A question can be over since the last look.
        if self.asks() {
            self.scan(cx);
        }
        self.live.focused.set(self.asks());
        // What is typed while the CLI starts is for its first message.
        let chat = !matches!(self.stage(), Stage::Looking | Stage::Nothing);
        if self.asks() {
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

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn entries_fixture(&self) -> Vec<Entry> {
        self.frame.entries.clone()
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

    /// The second message has the same picture twice, or its previews got
    /// smaller since there are more.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn twin_fixture(&mut self, side: u32, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = (*self.frame).clone();
        next.thumbnails.retain(|t| t.entry != "second");
        for _ in 0..2 {
            next.thumbnails.push(Arc::new(
                serde_json::from_value(serde_json::json!({
                    "key":format!("twin-{side}"), "entry":"second", "width":2, "height":1,
                    "pixels":"AAAA//////8="
                }))
                .unwrap(),
            ));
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
            model: Some("Demo".into()),
            effort: Some("high".into()),
            input_tokens: Some(80_000),
            window: Some(100_000),
            ..Default::default()
        });
        next.target = Some(worker::Target::manual(shown.clone()));
        self.receive(Arc::new(next), window, cx);
    }

    /// One subagent for each of these states.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn subagents_fixture(
        &mut self,
        states: &[Status],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = (*self.frame).clone();
        next.sessions.truncate(1);
        for (n, status) in states.iter().enumerate() {
            let address = Address::new("claude", &format!("test/subagent/a{n}")).unwrap();
            let mut child = Session::new(address, SessionState::new(*status));
            child.parent = Some(next.sessions[0].address.clone());
            child.can_read = true;
            next.sessions.push(child);
        }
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
    pub(super) fn problem_fixture(&self) -> Option<SharedString> {
        self.problem.clone()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn run_fixture(&mut self, cli: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = (*self.frame).clone();
        next.foreground = Some(cli.into());
        self.receive(Arc::new(next), window, cx);
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn fixture_restoring(&mut self, same: bool, cx: &mut Context<Self>) {
        self.restoring = Some((1, same));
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
    pub(super) fn test_facts(&self) -> (Option<String>, Option<String>, Option<String>) {
        self.live.known()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn test_models(&self) -> bool {
        self.frame.models.is_some()
    }

    /// What a software keyboard is asked to do for the message.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn test_draft_keyboard(&self, cx: &App) -> TextInputConfiguration {
        self.draft.read(cx).text_input_configuration()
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
        if let Some(old) = self.draft_for.replace(address.clone()) {
            let text = self.media.settle(&old, &self.draft.read(cx).value());
            if !text.is_empty() {
                self.drafts.insert(old, text.into());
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
    fn set_draft(&mut self, text: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.draft_for.as_ref();
        let content = media::content(&text, place.map_or(0, |place| self.media.count(place)));
        if let Some(place) = place {
            self.media.marked(place, &text, false);
        }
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
        let typing = self.sending || self.waiting() || self.settings.applying;
        let away = !self.is_live() && !self.is_quiet();
        away || self.checking() || typing || self.live.opening.is_some() || self.media.busy()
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

    /// Bring the messages that the agent has not taken up yet back into the
    /// composer, as one draft. Those that still wait here come first.
    fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.pending.iter().position(Pending::is_here) {
            self.bring_back(at, None, window, cx);
            return self.focus_draft(window, cx);
        }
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
                this.line_is_free(window, cx);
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
                            this.problem = Some("Check the input line of the terminal.".into());
                            this.inspect_line();
                        }
                    }
                    Ok(typing::Returned::Nothing) => {
                        this.problem = Some("The agent has already taken this up.".into());
                    }
                    Ok(typing::Returned::Other)
                    | Err(typing::Refusal::Unsent | typing::Refusal::Unconfirmed) => {
                        this.problem =
                            Some("The messages are in the input line of the terminal.".into());
                        this.inspect_line();
                    }
                    Err(refusal) => {
                        this.problem = Some(match refusal {
                            typing::Refusal::Lost(typing::Left::Enter) => refusal.message().into(),
                            _ => "The terminal shows something else right now.".into(),
                        });
                    }
                }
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
            let panel = this.clone();
            let newest = move |cx: &App| {
                let entries = &panel.upgrade()?.read(cx).frame.entries;
                let to_agent = |e: &&Entry| e.author.kind != AuthorKind::Assistant;
                entries.iter().rfind(to_agent).map(|e| e.id.clone())
            };
            let result = typing::send_now(terminal, newest, cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.line_is_free(window, cx);
                this.problem = match result {
                    Ok(true) => None,
                    Ok(false) => Some("Not sent. The terminal does not offer it right now.".into()),
                    Err(typing::Refusal::Draft) => {
                        Some("Not sent. The terminal may have text that was not sent yet.".into())
                    }
                    Err(typing::Refusal::NotReady) => {
                        Some("The terminal shows something else right now.".into())
                    }
                    Err(typing::Refusal::Unsent) => Some(STILL_WAITS.into()),
                    Err(refusal) => Some(refusal.message().into()),
                };
            });
        })
        .detach();
    }

    /// The CLI took the message, which stays until its record appears. One that
    /// waits there gets a different label, and later one that nothing has
    /// confirmed.
    fn expire(&self, id: String, sent: Instant, cx: &mut Context<Self>) {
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

/// Holds only as long as the terminal offers to send.
const STILL_WAITS: &str = "The terminal still shows a waiting message.";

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
        // It takes no messages.
        Status::Idle if worker::is_subagent(s) => "Finished",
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
            ticket: Default::default(),
            text: Some(letters(text)),
            earlier: earlier
                .iter()
                .map(|id| (*id).to_owned())
                .collect::<HashSet<_>>(),
            sent: Some(std::time::Instant::now()),
            unconfirmed: false,
            photos: Vec::new(),
        };
        let old = entry("old", "Continue", AuthorKind::Unknown);
        let echo = entry("echo", "Continue", AuthorKind::Assistant);
        let peer = entry("peer", "Continue", AuthorKind::Peer);
        let mut relayed = entry("relayed", "Continue", AuthorKind::Unknown);
        relayed.envelope = Some(agentctl_protocol::Envelope::new("msg", "other"));
        let mut pending = vec![message("Continue", &["old"]), message("continue", &["old"])];
        let mut used = HashSet::new();
        settle(
            &mut pending,
            &mut used,
            &[old.clone(), echo.clone(), peer, relayed],
        );
        assert_eq!(
            pending.len(),
            2,
            "an older record, a reply and peers do not count"
        );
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

        // Nobody else has it yet while it is typed or waits.
        for (text, words, counts) in [
            ("continue?", "Continue! ", false),
            ("continue?", "continue?\n", true),
            ("now here", "nowhere", false),
            ("now  here", "now here", false),
            ("now here", "[Image #1] now here", false),
            ("a\tb", "a    b ", true),
        ] {
            let mut waits = vec![message(text, &[])];
            waits[0].sent = None;
            let record = entry("record", words, AuthorKind::Unknown);
            settle(&mut waits, &mut HashSet::new(), &[record]);
            assert_eq!(waits.is_empty(), counts, "{words}");
        }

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
        // A displayed Codex answer and a Claude-like paste in Codex are
        // both different inputs from the plain text of a pending draft.
        for text in [
            r#"<send_user_message_question_reply>[{"answer":"Yes","question":"Save?","questionItemId":"id"}]</send_user_message_question_reply>"#,
            "<pasted_content id=\"52ae\">\nYes\n</pasted_content id=\"52ae\">",
        ] {
            let mut pending = vec![message("Yes", &[])];
            let mut saved = entry("reply", text, AuthorKind::Unknown);
            saved.session = Address::new("codex", "one").unwrap();
            pending[0].entry.session = saved.session.clone();
            settle(&mut pending, &mut HashSet::new(), &[saved]);
            assert_eq!(pending.len(), 1);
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

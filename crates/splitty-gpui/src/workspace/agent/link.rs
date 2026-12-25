//! A chat outlasts the connection to the host that reads its conversations.
//! What is on display and what is written stay, and nothing is typed. On the
//! next connection the chat goes on as after a rest, but keeps its page until
//! the host knows as much.
use super::*;
use splitty_client_core::workspace::SourceStatus;
use worker::Connection;

/// A loss that is over sooner goes without a word.
const PATIENCE: Duration = Duration::from_millis(500);
/// From the end of a connection until the chat asks its host again.
const PAUSE: Duration = Duration::from_secs(1);
const UNREAD: &str = "Chat history is unavailable. The terminal works.";
const OFFLINE: &str = "Not sent. The terminal is not connected.";

/// Why nobody answers a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Loss {
    /// The connection is being opened again.
    Away,
    /// The host is given up.
    Offline,
    /// The helper that reads the conversations has ended, and none follows.
    Helper,
}

impl Loss {
    /// What a message hears that nobody will take.
    fn refusal(self) -> Option<SharedString> {
        match self {
            Self::Away => None,
            Self::Offline => Some(OFFLINE.into()),
            Self::Helper => Some(format!("Not sent. {UNREAD}").into()),
        }
    }
}

#[derive(Default)]
pub(super) enum Link {
    #[default]
    Live,
    Lost(Loss),
    /// Connected again. The answers so far say less than the page.
    Returning {
        /// What the user had chosen to see. The host learns it only now.
        chosen: Option<Address>,
        /// The last answer, which does not count yet.
        held: Option<Arc<Frame>>,
        /// An unsure answer counts by now.
        late: bool,
        _limit: Task<()>,
    },
}

/// From a loss until the chat knows again what its terminal shows.
pub(super) struct Gap {
    told: bool,
    _patience: Task<()>,
    /// The connection has just ended by itself. Whether its host is gone as
    /// well turns out a moment later, and a host that lets nobody in is not
    /// asked all the time.
    pause: Option<Task<()>>,
}

/// A connection without a host.
fn nobody() -> Connection {
    Connection {
        requests: mpsc::channel(1).0,
        facts: tokio::sync::watch::channel(None).0,
        frames: tokio::sync::watch::channel(Arc::default()).1,
    }
}

/// The host behind an endpoint, unless it has ended.
pub(super) fn connect(endpoint: &Endpoint, cx: &mut App) -> Connection {
    let hub = endpoint.hub(cx);
    hub.map_or_else(nobody, |hub| hub.connect(endpoint.pid()))
}

impl Panel {
    /// Passes on what the host says, as long as the connection lasts.
    pub(super) fn listen(
        mut frames: tokio::sync::watch::Receiver<Arc<Frame>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            while frames.changed().await.is_ok() {
                let next = frames.borrow_and_update().clone();
                let heard = this.update_in(cx, |this, window, cx| this.hear(next, window, cx));
                if heard.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.lose_host(Loss::Away, cx);
                this.pause(cx);
            });
        })
    }

    /// Why nobody answers, if so.
    pub(super) fn loss(&self) -> Option<Loss> {
        match self.link {
            Link::Lost(loss) => Some(loss),
            _ => None,
        }
    }

    pub(super) fn is_live(&self) -> bool {
        matches!(self.link, Link::Live)
    }

    /// Nobody has been told yet that something is missing.
    pub(super) fn is_quiet(&self) -> bool {
        self.gap.as_ref().is_some_and(|gap| !gap.told)
    }

    /// The host does not answer any more, for this reason.
    pub(super) fn lose_host(&mut self, loss: Loss, cx: &mut Context<Self>) {
        if self.loss() == Some(loss) {
            return;
        }
        if self.loss().is_none() {
            self.leave_host(cx);
        }
        self.link = Link::Lost(loss);
        if let Some(refusal) = loss.refusal() {
            self.refuse(refusal);
        }
        self.withdraw();
        if loss == Loss::Helper {
            self.problem = Some(UNREAD.into());
        }
        cx.notify();
    }

    /// What was said about a loss is over with it.
    fn withdraw(&mut self) {
        let over = |problem: &mut SharedString| problem == OFFLINE || problem.ends_with(UNREAD);
        self.problem.take_if(over);
    }

    fn leave_host(&mut self, cx: &mut Context<Self>) {
        // A question stays on display with the last picture of its terminal.
        self.live.hold(self.stage());
        let nobody = nobody();
        self.requests = nobody.requests;
        self.live.report_to(nobody.facts);
        self._reader = Task::ready(());
        self.limits.keep(self.frame.limits.as_ref());
        let same = self.restoring.is_none_or(|(_, same)| same);
        self.restoring = Some((0, same));
        self.resume = None;
        self.awaited = None;
        self.answered = false;
        self.starting = None;
        self.ending = None;
        if self.is_live() {
            self.wait_quietly(cx);
        }
    }

    fn wait_quietly(&mut self, cx: &mut Context<Self>) {
        self.gap = Some(Gap {
            told: false,
            pause: None,
            _patience: cx.spawn(async move |panel, cx| {
                cx.background_executor().timer(PATIENCE).await;
                let _ = panel.update(cx, |panel, cx| {
                    if let Some(gap) = &mut panel.gap {
                        gap.told = true;
                        cx.notify();
                    }
                });
            }),
        });
    }

    fn pause(&mut self, cx: &mut Context<Self>) {
        let Some(gap) = &mut self.gap else {
            return;
        };
        gap.pause = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                this.end_pause();
                cx.notify();
            });
        }));
    }

    fn end_pause(&mut self) {
        if let Some(gap) = &mut self.gap {
            gap.pause = None;
        }
    }

    fn pauses(&self) -> bool {
        self.gap.as_ref().is_some_and(|gap| gap.pause.is_some())
    }

    /// Its host is there again, but nobody looks at this chat.
    pub(super) fn wait_unseen(&mut self) {
        self.gap = None;
    }

    /// The same terminal, on another connection of its host or with another
    /// helper. `row` is what the overview says about it by now.
    pub(super) fn rejoin(
        &mut self,
        connection: Connection,
        row: Option<&worker::Row>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loss().is_none() {
            return;
        }
        // The answer mostly follows at once.
        if self.gap.is_none() || self.is_quiet() {
            self.wait_quietly(cx);
        }
        self.withdraw();
        self.requests = connection.requests;
        self.live.report_to(connection.facts);
        self._reader = Self::listen(connection.frames, window, cx);
        // The overview can know already that it is another conversation.
        let other = |row: &worker::Row| {
            let session = row.session.as_ref().map(|session| &session.address);
            session.is_some_and(|session| self.frame.address() != Some(session))
        };
        let chosen = self.picked();
        if chosen.is_none() && row.is_some_and(other) && self.subagent().is_none() {
            self.restoring = Some((0, false));
        }
        let child = self.subagent().map(|child| child.address.clone());
        for address in [chosen.clone(), child.clone()].into_iter().flatten() {
            let _ = self.requests.try_send(Request::Choose(Some(address)));
        }
        if self.details {
            let _ = self.requests.try_send(Request::Details(true));
        }
        self.link = Link::Returning {
            chosen: child.or(chosen),
            held: None,
            late: false,
            _limit: cx.spawn_in(window, async move |panel, cx| {
                cx.background_executor().timer(live::UNCLEAR).await;
                let _ = panel.update_in(cx, |panel, window, cx| {
                    if let Link::Returning { held, late, .. } = &mut panel.link {
                        *late = true;
                        if let Some(held) = held.take() {
                            panel.hear(held, window, cx);
                        }
                    }
                });
            }),
        };
        cx.notify();
    }

    /// An answer of the host.
    fn hear(&mut self, next: Arc<Frame>, window: &mut Window, cx: &mut Context<Self>) {
        if self.knows_less(&next) {
            if let Link::Returning { held, .. } = &mut self.link {
                *held = Some(next);
            }
            return;
        }
        if self.accepts(&next) {
            self.link = Link::Live;
            self.receive(next, window, cx);
        }
    }

    /// Whether the page says more than an answer of a host that has just come
    /// back. It mostly needs a moment to find the conversation and to read it.
    fn knows_less(&self, next: &Frame) -> bool {
        let Link::Returning { chosen, late, .. } = &self.link else {
            return false;
        };
        if !self.frame.ready {
            // Nothing is on display yet.
            return false;
        }
        let address = next.address();
        let same = address.is_some() && address == self.frame.address();
        let reads = next.history_read == Some(false) && next.problem.is_none();
        let unsure = next.shown == Some(Shown::Unclear)
            || chosen
                .as_ref()
                .is_some_and(|chosen| address != Some(chosen));
        !next.ready || (same && reads) || (unsure && !late)
    }

    /// What the header says instead of the state of the agent.
    pub(super) fn away(&self) -> Option<&'static str> {
        let told = self.gap.as_ref().is_some_and(|gap| gap.told);
        match self.link {
            Link::Live => None,
            Link::Lost(Loss::Offline) => Some("Offline"),
            Link::Lost(Loss::Helper) => Some("Not up to date"),
            _ => told.then_some("Reconnecting…"),
        }
    }

    /// Its host does not answer, although the connection is there.
    pub(super) fn is_silent(&self, cx: &App) -> bool {
        self.live.terminal.read(cx).is_silent()
    }

    /// What the composer says while its host is away.
    pub(super) fn away_hint(&self, empty: bool, cx: &App) -> Option<&'static str> {
        match self.loss() {
            None if self.is_silent(cx) && !empty => {
                Some("Enter sends it when the terminal answers")
            }
            Some(Loss::Offline) => Some("Not connected"),
            Some(Loss::Away) if !self.is_quiet() && !empty => {
                Some("Enter sends it when the connection is back")
            }
            // The header has it, or nobody needs to know.
            Some(_) => Some(""),
            None => self.is_quiet().then_some(""),
        }
    }

    /// The helper of this computer is started again at the user's click. The
    /// one of a host comes with its next connection.
    pub(super) fn helper_retry(&self) -> Option<Button> {
        let is_own = self.loss() == Some(Loss::Helper) && self.host.is_none();
        is_own.then(|| {
            Button::new("agent-try-again")
                .debug_selector(|| "agent-try-again".into())
                .xsmall()
                .label("Try again")
                .on_click(|_, _, cx| Helper::try_again(cx))
        })
    }

    /// Why Enter does not count now.
    pub(super) fn deaf(&self) -> Option<SharedString> {
        self.loss().and_then(Loss::refusal)
    }
}

impl Workspace {
    /// The chats keep what they show while their host is away. One whose
    /// terminal has another shell now has nothing to go on with.
    pub(in crate::workspace) fn follow_agent_hosts(
        &mut self,
        model: &WindowWorkspace,
        cx: &mut Context<Self>,
    ) {
        for view in self.panes.values_mut() {
            let Some(panel) = view.agent.clone() else {
                continue;
            };
            let is_kept = match endpoint(model, &view.route) {
                Some(endpoint) => endpoint.pid() == panel.read(cx).pid,
                None => missing(model, &view.route).is_some_and(|loss| {
                    panel.update(cx, |panel, cx| panel.lose_host(loss, cx));
                    // One that nobody has seen is made anew when it is wanted.
                    view.show_agent || panel.read(cx).has_drafts(cx)
                }),
            };
            if !is_kept {
                view.show_agent = false;
                release_terminal(view, cx);
                view.agent = None;
                if let Start::Preparing { .. } | Start::Opening = view.agent_start {
                    view.agent_start = Start::Steady;
                }
            }
        }
    }

    /// Whether somebody looks at the chat of this terminal, or is about to.
    pub(super) fn wants_agent(&self, view: &PaneView) -> bool {
        let seen = view.show_agent && self.agent_current(&view.route);
        seen || matches!(view.agent_start, Start::Preparing { .. } | Start::Opening)
    }

    /// Chats that have lost their host go on where it is there again. Out of
    /// sight only those do that have something to send.
    pub(in crate::workspace) fn join_agents(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lost: Vec<_> = self
            .panes
            .iter()
            .filter(|(_, view)| {
                view.agent
                    .as_ref()
                    .is_some_and(|p| p.read(cx).loss().is_some())
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in lost {
            self.join_agent(&key, window, cx);
        }
    }

    fn join_agent(&self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(model), Some(view)) = (&self.model, self.panes.get(key)) else {
            return;
        };
        let Some(panel) = &view.agent else {
            return;
        };
        let Some(endpoint) = endpoint(model, &view.route) else {
            let loss = missing(model, &view.route);
            return panel.update(cx, |panel, cx| {
                loss.into_iter().for_each(|loss| panel.lose_host(loss, cx))
            });
        };
        if panel.read(cx).pauses() {
            return;
        }
        if endpoint.hub(cx).is_none() {
            let loss = match endpoint {
                Endpoint::Local(_) => Helper::loss(cx),
                // It is a part of the connection.
                Endpoint::Remote(..) => Loss::Helper,
            };
            return panel.update(cx, |panel, cx| panel.lose_host(loss, cx));
        }
        if !self.wants_agent(view) && !panel.read(cx).under_way() {
            return panel.update(cx, |panel, _| panel.wait_unseen());
        }
        let connection = connect(&endpoint, cx);
        let row = self.agent_row(view);
        panel.update(cx, |panel, cx| panel.rejoin(connection, row, window, cx));
    }
}

impl PaneView {
    /// The same terminal, on another connection of its host.
    pub(in crate::workspace) fn follow_route(&mut self, route: &TerminalToken, cx: &mut App) {
        self.route = route.clone();
        if let Some(panel) = &self.agent {
            panel.update(cx, |panel, _| {
                panel.route = route.clone();
                panel.end_pause();
            });
        }
    }
}

/// Why a terminal has no host that could be asked. None for one that has ended.
pub(super) fn missing(model: &WindowWorkspace, route: &TerminalToken) -> Option<Loss> {
    let (token, id) = (route.source_token(), route.source_token().source_id());
    let source = model.source(id);
    let is_there = source.is_none_or(|source| source.session_ready(route.session_id()));
    if model.execution_token(id) == Some(token) && is_there {
        // It is connected, but nobody there reads the conversations.
        let unread = |s: &SourceWorkspace| model.host(id).is_some() && !s.reads_agents();
        return source.filter(|s| unread(s)).map(|_| Loss::Helper);
    }
    // Its connection is lost, or the next one has not reached it yet.
    Some(match model.host(id).map(|host| host.status()) {
        // The service of this computer is not started again.
        None | Some(SourceStatus::Offline) => Loss::Offline,
        Some(_) => Loss::Away,
    })
}

#[cfg(all(test, feature = "ui-test-support"))]
mod tests;

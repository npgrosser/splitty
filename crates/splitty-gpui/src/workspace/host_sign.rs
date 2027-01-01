//! What a window says where it does not reach a host, or has lost the service of
//! this computer: a sign over the content of a Screen, which keeps its place.
//! Most losses end before anybody has to know about them.
use super::drawer_ports::{self, HostIndicator};
use super::*;
use splitty_client_core::workspace::{HostPresentation, OpenedScreenState, Silence, SourceStatus};

/// A loss that is over sooner goes without a word, unless somebody types.
const PATIENCE: Duration = Duration::from_millis(500);

/// The height of the bar above a chat, which has its own word for the state.
const BAR: f32 = 37.;

/// A host whose Screens show what was there before.
pub(super) struct Away {
    told: bool,
    _patience: Option<Task<()>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Sign {
    /// The service of this computer has ended, and with it every connection.
    Ended,
    Missing,
    Reconnecting,
    Offline,
    /// The app there is closed, or keeps its Screens to itself.
    Closed,
    /// The host is there, but what it has cannot be read.
    Unread,
    Silent(Silence),
}

impl Workspace {
    /// Follow which hosts are away, and which terminals still show what was
    /// there before.
    pub(super) fn follow_hosts(&mut self, cx: &mut Context<Self>) {
        let Some(model) = &self.model else {
            return;
        };
        let mut lost = HashMap::new();
        for host in model.hosts() {
            let id = host.action_target().source_id();
            let open = model.source(id).is_some_and(|s| !s.screens().is_empty());
            if open && model.execution_token(id).is_none() {
                lost.insert(id, host.status() == SourceStatus::Offline);
            }
        }
        for view in self.panes.values() {
            let owner = view.route.source_token();
            let id = owner.source_id();
            let can_be_away = model.host(id).is_some() || model.service_end().is_some();
            let away = can_be_away && model.execution_token(id) != Some(owner);
            if away && !view.terminal.read(cx).is_away() {
                view.terminal.update(cx, |terminal, cx| terminal.lose(cx));
            }
        }
        let shown = self.current_screen_key().map(|key| key.source_id());
        let behind = self.visible.iter().any(|pane| {
            let view = self.panes.get(pane);
            view.is_some_and(|view| view.terminal.read(cx).is_away())
        });
        self.away
            .retain(|id, _| lost.contains_key(id) || behind && shown == Some(*id));
        for (id, offline) in lost {
            let away = self.away.entry(id).or_insert_with(|| Away {
                told: false,
                _patience: Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(PATIENCE).await;
                    let _ = this.update(cx, |this, cx| this.tell_away(id, cx));
                })),
            });
            away.told |= offline;
        }
        for view in self.panes.values() {
            let id = view.route.source_token().source_id();
            let told = self.is_told_away(id);
            if view.terminal.read(cx).dims() != told {
                let terminal = &view.terminal;
                terminal.update(cx, |terminal, cx| terminal.set_dims(told, cx));
            }
            let silent = model.silence(id).is_some();
            view.terminal.update(cx, |t, _| t.set_silent(silent));
        }
    }

    /// The host was lost a moment ago, and nobody has been told yet.
    pub(super) fn is_quietly_away(&self, id: SourceId) -> bool {
        self.away.get(&id).is_some_and(|away| !away.told)
    }

    /// The window says that this host is away.
    pub(super) fn is_told_away(&self, id: SourceId) -> bool {
        self.service_has_ended() || self.away.get(&id).is_some_and(|away| away.told)
    }

    /// Whether the service of this computer has ended under this window.
    pub(super) fn service_has_ended(&self) -> bool {
        let model = self.model.as_ref();
        model.is_some_and(|model| model.service_end().is_some())
    }

    /// Whether the controls of a source look as they do while it is there.
    pub(super) fn looks_ready(&self, source: SourceToken) -> bool {
        let id = source.source_id();
        self.execution_token(id) == Some(source) || self.is_quietly_away(id)
    }

    /// The connection of a host as the drawer shows it.
    pub(super) fn host_indicator(&self, model: &WindowWorkspace, id: SourceId) -> HostIndicator {
        match drawer_ports::host_indicator(model.host(id)) {
            HostIndicator::Reconnecting if self.is_quietly_away(id) => HostIndicator::Connected,
            indicator => indicator,
        }
    }

    /// Say that a host is away: after a moment, or at once when something that
    /// was typed did not arrive.
    pub(super) fn tell_away(&mut self, id: SourceId, cx: &mut Context<Self>) {
        let away = self.away.entry(id).or_insert(Away {
            told: false,
            _patience: None,
        });
        if !std::mem::replace(&mut away.told, true) {
            self.follow_hosts(cx);
            cx.notify();
        }
    }

    /// Whether something has to wait for the host of the shown Screen. The
    /// window says so.
    pub(super) fn misses_host(&mut self, cx: &mut Context<Self>) -> bool {
        let shown = self.current_screen_key().map(|key| key.source_id());
        let missed = shown.filter(|id| self.execution_token(*id).is_none());
        if let Some(id) = missed {
            self.tell_away(id, cx);
        }
        missed.is_some()
    }

    fn host_sign(&self) -> Option<Sign> {
        let model = self.model.as_ref()?;
        if model.service_end().is_some() {
            return Some(Sign::Ended);
        }
        let key = self.current_screen_key()?;
        let id = key.source_id();
        if let Some(silence) = model.silence(id) {
            return Some(Sign::Silent(silence));
        }
        let host = model.host(id)?;
        let opened = model.opened().into_iter().find(|entry| entry.key() == &key);
        match host.status() {
            SourceStatus::Closing => None,
            SourceStatus::Offline if self.desktop_has_closed(host) => Some(Sign::Closed),
            SourceStatus::Offline => Some(Sign::Offline),
            SourceStatus::Ready if host.can_retry_catalog() => Some(Sign::Unread),
            _ if opened?.state() == OpenedScreenState::Missing => Some(Sign::Missing),
            _ => (self.away.get(&id)?.told).then_some(Sign::Reconnecting),
        }
    }

    /// Whether the shown Screen has no content and waits for none.
    pub(super) fn waits_for_nothing(&self) -> bool {
        let sign = self.host_sign();
        let ends = [Sign::Ended, Sign::Offline, Sign::Closed, Sign::Unread];
        sign.is_some_and(|sign| ends.contains(&sign))
    }

    /// What the sign says, with the reason below it.
    fn sign_words(&self, sign: Sign, host: Option<&HostPresentation>) -> (String, Option<String>) {
        let name = host.map(|host| hosts::display(host.action_target().machine()));
        let name = name.unwrap_or_default();
        let words = match sign {
            Sign::Ended => "The terminal service has ended".into(),
            Sign::Missing => "This Screen is missing on its host. Detach it from Screens.".into(),
            Sign::Reconnecting => format!("Reconnecting to {name}…"),
            Sign::Offline => format!("{name} is offline"),
            Sign::Closed => format!("No longer open on {name}"),
            Sign::Unread => format!("The Screens of {name} could not be read"),
            Sign::Silent(Silence::Host) => format!("{name} does not answer"),
            Sign::Silent(Silence::Service) => "The terminal service does not answer".into(),
        };
        let diagnostic = host.and_then(|host| match sign {
            Sign::Offline | Sign::Closed => host.diagnostic(),
            Sign::Unread => host.catalog_error(),
            _ => None,
        });
        let end = self.model.as_ref().and_then(WindowWorkspace::service_end);
        let reason = match sign {
            Sign::Ended => end.map(|reason| &**reason),
            _ => diagnostic.map(|diagnostic| diagnostic.message()),
        };
        (words, reason.map(hosts::display))
    }

    /// The sign lies below the tabs and the bar of a chat, and lets everything
    /// through to what is under it, but for its button.
    pub(super) fn render_host_sign(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sign = self.host_sign()?;
        let model = self.model.as_ref()?;
        let shown = self.current_screen_key();
        let host = shown.and_then(|key| model.host(key.source_id()));
        let (words, reason) = self.sign_words(sign, host);
        // Without a host it is the application that starts again.
        let target = host.map(|host| host.action_target().clone());
        let retry = match (sign, host) {
            (Sign::Ended, _) => Some(("Restart Splitty", !restart::is_starting(cx), None)),
            (Sign::Offline, Some(host)) => Some(("Reconnect", host.can_retry(), target)),
            (Sign::Unread, Some(_)) => Some(("Try again", true, target)),
            // The app may have been started again there.
            (Sign::Closed, Some(_)) => Some(("Show host", true, target)),
            _ => None,
        };
        let waits = matches!(sign, Sign::Reconnecting | Sign::Silent(_));
        let is_closed = sign == Sign::Closed;
        let color = rgb(self.appearance.secondary);
        let sign = menu_style::panel(&self.appearance)
            .debug_selector(|| "host-sign".into())
            .flex_row()
            .items_center()
            .gap_2()
            .min_w_0()
            .max_w_full()
            .px(chrome_rems(12.))
            .py(chrome_rems(5.))
            .when(waits, |sign| {
                sign.child(working::Turning {
                    size: px(14.),
                    color: color.into(),
                })
            })
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(words))
                    .children(reason.map(|reason| {
                        div()
                            .truncate()
                            .max_w(chrome_rems(420.))
                            .text_size(chrome_rems(11.))
                            .text_color(color)
                            .child(reason)
                    })),
            )
            .children(retry.map(|(label, enabled, target)| {
                Button::new("host-sign-retry")
                    .debug_selector(|| "host-sign-retry".into())
                    .focus_ring(focus_visible(cx))
                    .xsmall()
                    .h(chrome_rems(24.))
                    .label(label)
                    .disabled(!enabled)
                    .on_click(cx.listener(move |this, _, window, cx| match &target {
                        Some(host) if is_closed => {
                            this.show_its_host(host.target(), window, cx);
                        }
                        Some(host) => {
                            this.host_action(hosts::HostAction::Retry(host.clone()), cx);
                        }
                        None => {
                            let starts =
                                |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                                    this.start_again(cx)
                                };
                            if !this.asks_before_end(starts, window, cx) {
                                this.start_again(cx);
                            }
                        }
                    }))
            }));
        let place = div()
            .absolute()
            .top(chrome_rems(self.appearance.tab_height + BAR + 8.))
            .left_0()
            .right_0()
            .px(chrome_rems(12.))
            .flex()
            .justify_center();
        let shown = Animation::new(Duration::from_millis(150));
        let sign = sign.with_animation("host-sign-in", shown, |sign, shown| sign.opacity(shown));
        Some(place.child(sign).into_any_element())
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod tests;

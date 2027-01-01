//! A comparison with this app is a reason to look at a connection.
//! The host's current offer still decides whether it can be updated.
use super::*;
use splitty_client_core::hub::OWN_MACHINE;
use splitty_client_core::workspace::{HostPresentation, HostUpdateState};

pub(super) const APP: &str = env!("CARGO_PKG_VERSION");

pub(super) fn older_host(host: &HostPresentation) -> bool {
    host.update_state() == HostUpdateState::Idle && host.daemon_older_than(APP)
}

/// The daemons of other machines. The one of this machine has a notice of its
/// own, which needs no connection. An app that is open on a host is updated there.
pub(super) fn other_hosts(model: &WindowWorkspace) -> impl Iterator<Item = &HostPresentation> {
    let hosts = model
        .hosts()
        .filter(|host| !host.action_target().is_desktop());
    hosts.filter(|host| host.action_target().target() != OWN_MACHINE)
}

/// What is old on this computer itself stands out from a host.
fn notice_here(
    id: &'static str,
    what: &str,
    version: &str,
    detail: String,
    wide: bool,
    cx: &App,
) -> Button {
    let label = match wide && version.len() <= 20 {
        true => format!("{what} · {version}…"),
        false => format!("{what}…"),
    };
    Button::new(id)
        .debug_selector(move || id.into())
        .focus_ring(focus_visible(cx))
        .small()
        .outline()
        .accessibility_label(detail.clone())
        .tooltip(detail)
        .icon(
            Icon::new(IconName::TriangleAlert)
                .small()
                .text_color(cx.theme().warning),
        )
        .label(label)
}

impl Workspace {
    /// Surface every kind of notice even with the drawer hidden. Take a single
    /// row at ordinary widths and let the actions wrap in narrow windows.
    pub(super) fn backend_notices(
        &self,
        inset: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let model = self.model.as_ref()?;
        if model.service_end().is_some() || self.destination != Destination::Screens {
            return None;
        }
        let local = cx
            .try_global::<OwnService>()
            .and_then(|_| model.older_backend(APP));
        let own = self.older_own_daemon();
        let mut offers = 0;
        let mut older = 0;
        for host in other_hosts(model) {
            if host.is_update_available() {
                offers += 1;
            } else if older_host(host) {
                older += 1;
            }
        }
        let visit = self.visit(cx).is_some();
        if local.is_none() && own.is_none() && offers + older == 0 && !visit {
            return None;
        }
        let owner = model.lifecycle_token();
        let blocked = self.hosts_navigation_blocked()
            || self.hosts.has_open_form()
            || self.ports.has_open_form()
            || cx.has_active_drag();
        let mut row = div()
            .id("backend-notices")
            .ml(chrome_rems(inset))
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(self.appearance.raised_bg())
            .text_size(chrome_rems(12.));
        let width = f32::from(window.viewport_size().width) / self.appearance.zoom.window_scale();
        let wide = width - inset > 560.;
        if let Some(version) = local {
            let from = hosts::version_label(version);
            let detail = format!("Local backend {from} is older than Splitty {APP}");
            let version = version.to_owned();
            row = row.child(
                notice_here(
                    "local-backend-notice",
                    "Older local backend",
                    &from,
                    detail,
                    wide,
                    cx,
                )
                .disabled(blocked || restart::is_starting(cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.inspect_backend(owner, &version, window, cx);
                })),
            );
        }
        if let Some(version) = own {
            let from = hosts::version_label(version);
            let detail = format!(
                "The background daemon of this computer runs {from}, older than Splitty {APP}"
            );
            row = row.child(
                notice_here(
                    "own-daemon-notice",
                    "Older background daemon",
                    &from,
                    detail,
                    wide,
                    cx,
                )
                .disabled(blocked)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.lifecycle_token() == Some(owner) {
                        this.review_own_daemon(window, cx);
                    }
                })),
            );
        }
        if offers + older > 0 {
            let label = match (offers, older) {
                (0, 1) => "1 older host".into(),
                (0, n) => format!("{n} older hosts"),
                (1, 0) => "1 host update".into(),
                (n, 0) => format!("{n} host updates"),
                (1, m) => format!("1 update · {} hosts to review", m + 1),
                (n, m) => format!("{n} updates · {} hosts to review", n + m),
            };
            row = row.child(
                Button::new("host-version-notice")
                    .debug_selector(|| "host-version-notice".into())
                    .small()
                    .ghost()
                    .focus_ring(focus_visible(cx))
                    .disabled(blocked)
                    .label(format!("{label}…"))
                    .tooltip("Review host versions and available updates")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.lifecycle_token() == Some(owner) {
                            this.review_host_versions(window, cx);
                        }
                    })),
            );
        }
        Some(row.children(self.render_visit(cx)).into_any_element())
    }

    fn inspect_backend(
        &mut self,
        owner: SourceToken,
        from: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = cx.try_global::<OwnService>().copied() else {
            return;
        };
        if !self.backend_is_current(owner, from) || restart::is_starting(cx) {
            return;
        }
        let from = from.to_owned();
        let title = format!(
            "Local backend {} is older than Splitty {APP}",
            hosts::version_label(&from)
        );
        let (detail, buttons): (_, &[&str]) = match service {
            OwnService::ExplicitWsl => (
                "This desktop uses a custom WSL backend. Supply the updated executable in that distribution and add --fresh-desktop to your WSL launch options. Existing terminals stay here.",
                &["OK"],
            ),
            OwnService::Bundled => (
                "Your terminals still use the backend that started them. Open a separate desktop with the installed backend for new work. Your Screens stay here.\n\nIf you quit this desktop, its Screens end. Those that an earlier version keeps running go on until you close them.",
                &["Cancel", "Open new desktop"],
            ),
        };
        prompt::set_theme(&self.appearance, cx);
        let answer = window.prompt(PromptLevel::Info, &title, Some(detail), buttons, cx);
        cx.spawn_in(window, async move |this, cx| {
            let confirmed = answer.await.ok() == Some(1);
            let _ = this.update_in(cx, |this, window, cx| {
                this.focus_current(window, cx);
                if confirmed
                    && service == OwnService::Bundled
                    && this.backend_is_current(owner, &from)
                {
                    this.open_fresh_desktop(cx);
                }
            });
        })
        .detach();
    }

    fn backend_is_current(&self, owner: SourceToken, version: &str) -> bool {
        self.model.as_ref().is_some_and(|model| {
            model.lifecycle_token() == owner && model.older_backend(APP) == Some(version)
        })
    }
}

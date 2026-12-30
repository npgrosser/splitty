//! A comparison with this app is a reason to look at a connection.
//! The host's current offer still decides whether it can be updated.
use super::*;
use splitty_client_core::workspace::{HostPresentation, HostUpdateState};

pub(super) const APP: &str = env!("CARGO_PKG_VERSION");

pub(super) fn older_host(host: &HostPresentation) -> bool {
    host.update_state() == HostUpdateState::Idle && host.daemon_older_than(APP)
}

impl Workspace {
    /// Surface both kinds of notice even with the drawer hidden. Take a single
    /// row at ordinary widths and let the two actions wrap in narrow windows.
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
            .try_global::<HandoffDesktop>()
            .and_then(|_| model.older_backend(APP));
        let mut offers = 0;
        let mut older = 0;
        for host in model.hosts() {
            if host.is_update_available() {
                offers += 1;
            } else if older_host(host) {
                older += 1;
            }
        }
        if local.is_none() && offers + older == 0 {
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
        if let Some(version) = local {
            let from = hosts::version_label(version);
            let detail = format!("Local backend {from} is older than Splitty {APP}");
            let wide = f32::from(window.viewport_size().width)
                / self.appearance.zoom.window_scale()
                - inset
                > 560.
                && from.len() <= 20;
            let label = if wide {
                format!("Older local backend · {from}")
            } else {
                "Older local backend".into()
            };
            let version = version.to_owned();
            row = row.child(
                Button::new("local-backend-notice")
                    .debug_selector(|| "local-backend-notice".into())
                    .focus_ring(focus_visible(cx))
                    .small()
                    .outline()
                    .accessibility_label(detail.clone())
                    .tooltip(detail)
                    .disabled(blocked || restart::is_starting(cx))
                    .icon(
                        Icon::new(IconName::TriangleAlert)
                            .small()
                            .text_color(cx.theme().warning),
                    )
                    .label(format!("{label}…"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.inspect_backend(owner, &version, window, cx);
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
        Some(row.into_any_element())
    }

    fn inspect_backend(
        &mut self,
        owner: SourceToken,
        from: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(desktop) = cx.try_global::<HandoffDesktop>().copied() else {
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
        let (detail, buttons): (_, &[&str]) = match desktop {
            HandoffDesktop::ExplicitWsl => (
                "This desktop uses a custom WSL backend. Supply the updated executable in that distribution and add --fresh-desktop to your WSL launch options. Existing terminals stay here.",
                &["OK"],
            ),
            HandoffDesktop::Bundled => (
                "Your terminals still use the backend that started them. Open a separate desktop with the installed backend for new work. Your Screens stay here.\n\nIf you quit this desktop, only local Screens marked Kept stay running. Reopening them brings back their original backend.",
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
                    && desktop == HandoffDesktop::Bundled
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

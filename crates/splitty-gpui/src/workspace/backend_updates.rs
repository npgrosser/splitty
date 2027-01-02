//! A comparison with this app is a reason to look at a connection.
//! The host's current offer still decides whether it can be updated.
use super::*;
use crate::updates::Updates;
use splitty_client_core::hub::OWN_MACHINE;
use splitty_client_core::workspace::{HostPresentation, HostUpdateState};

pub(super) use crate::updates::APP;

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
        let release = Updates::news(cx);
        let nothing_old = local.is_none() && own.is_none() && offers + older == 0;
        if nothing_old && release.is_none() && !visit {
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
        if let Some(version) = release {
            let label = match wide && version.len() <= 20 {
                true => format!("Splitty {version} available…"),
                false => "New version…".into(),
            };
            let version = version.to_owned();
            row = row.child(
                Button::new("release-notice")
                    .debug_selector(|| "release-notice".into())
                    .small()
                    .outline()
                    .focus_ring(focus_visible(cx))
                    .disabled(blocked)
                    .label(label)
                    .tooltip(format!("Splitty {version} is out. This is {APP}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.review_release(version.clone(), window, cx);
                    })),
            );
        }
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

    fn review_release(&mut self, version: String, window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("Splitty {version} is available");
        let detail = format!(
            "This is Splitty {APP}. The release page says what is new and has the downloads."
        );
        let buttons = ["Later", "Skip this version", "Open release page"];
        prompt::set_theme(&self.appearance, cx);
        let answer = window.prompt(PromptLevel::Info, &title, Some(&detail), &buttons, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await.ok();
            let _ = this.update_in(cx, |this, window, cx| {
                this.focus_current(window, cx);
                match answer {
                    Some(0) => Updates::later(version, cx),
                    Some(1) => {
                        if let Err(error) = Updates::skip(version, cx) {
                            let text = format!("Could not remember the skipped version: {error}");
                            this.show_notice(text, cx);
                        }
                    }
                    Some(2) => cx.open_url(&splitty_client_core::releases::page(&version)),
                    _ => {}
                }
            });
        })
        .detach();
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

#[cfg(all(test, feature = "ui-test-support"))]
mod tests {
    use super::{Updates, APP};
    use crate::workspace::{chrome::view_tests::with_view, Workspace};
    use gpui_kit::{Entity, Modifiers, VisualTestContext};
    use splitty_client_core::workspace::WindowWorkspace;
    use uuid::Uuid;

    const NOTICE: &str = "release-notice";

    fn with_release(latest: &str, run: impl FnOnce(&mut VisualTestContext, &Entity<Workspace>)) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("updates.json");
        with_view(|window, view| {
            window.update(|_, cx| {
                cx.set_reduce_motion(true);
                view.update(cx, |workspace, cx| {
                    workspace.model = Some(WindowWorkspace::new(Uuid::new_v4()));
                    cx.notify();
                });
                Updates::ui_test_found(path, latest, cx);
            });
            draw(window);
            run(window, &view);
        });
    }

    fn draw(window: &mut VisualTestContext) {
        window.run_until_parked();
        window.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn answer(window: &mut VisualTestContext, answer: &str) {
        let notice = window.debug_bounds(NOTICE).expect("the notice");
        window.simulate_click(notice.center(), Modifiers::default());
        window.run_until_parked();
        let (title, detail) = window.pending_prompt().expect("the question");
        assert!(title.contains("999.0.0") && detail.contains(APP));
        window.simulate_prompt_answer(answer);
        draw(window);
    }

    #[test]
    fn only_a_newer_release_gives_a_notice() {
        for latest in ["0.0.1", APP, "unknown"] {
            with_release(latest, |window, _| {
                assert!(window.debug_bounds(NOTICE).is_none(), "{latest}");
            });
        }
    }

    #[test]
    fn the_notice_opens_the_release_page_and_stays() {
        with_release("999.0.0", |window, _| {
            assert!(window.opened_url().is_none(), "nothing opens by itself");
            answer(window, "Open release page");
            assert_eq!(
                window.opened_url().as_deref(),
                Some("https://github.com/npgrosser/splitty/releases/tag/v999.0.0")
            );
            assert!(window.debug_bounds(NOTICE).is_some());
        });
    }

    #[test]
    fn a_release_that_is_skipped_or_put_off_gives_no_notice_until_the_next_one() {
        for (choice, after_a_start) in [("Skip this version", false), ("Later", true)] {
            with_release("999.0.0", |window, _| {
                answer(window, choice);
                assert!(window.debug_bounds(NOTICE).is_none(), "{choice}");
                let path = window.update(|_, cx| Updates::ui_test_path(cx));
                for (latest, expected) in [("999.0.0", after_a_start), ("999.0.1", true)] {
                    window.update(|_, cx| Updates::ui_test_found(path.clone(), latest, cx));
                    draw(window);
                    let shown = window.debug_bounds(NOTICE).is_some();
                    assert_eq!(shown, expected, "{choice} {latest}");
                }
            });
        }
    }
}

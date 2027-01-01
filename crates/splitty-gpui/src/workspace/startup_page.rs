//! The page a window shows until its local workspace arrives: the phase the
//! start of the local backend is in, as plain text, or why the start failed.
//! On Windows the phases include starting the WSL distribution and
//! installing the backend there; elsewhere the page passes quickly. A
//! failure stays on the page, which offers to start the application again.
use super::*;
use splitty_client_core::owned_service::StartupPhase;

/// Where the start of a window's local backend is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Startup {
    /// No phase reported yet.
    #[default]
    Opening,
    Phase(StartupPhase),
    /// The start failed: the phase it was in and the reason.
    Failed {
        during: Option<StartupPhase>,
        reason: String,
    },
}

/// What the startup page says.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct StartupText {
    pub(super) title: &'static str,
    pub(super) detail: String,
    /// The phase a failure ended, shown under its reason.
    pub(super) during: Option<String>,
    pub(super) failed: bool,
}

/// The phase as one line, the same words the page shows while it runs.
fn describe(phase: &StartupPhase) -> String {
    match phase {
        StartupPhase::FindingDistribution => "Looking for WSL distributions…".to_owned(),
        StartupPhase::StartingDistribution(distro) => {
            format!("Starting the WSL distribution '{distro}'…")
        }
        StartupPhase::InstallingBackend(distro) => {
            format!("Installing the backend in '{distro}'…")
        }
        StartupPhase::StartingBackend(Some(distro)) => {
            format!("Starting the backend in '{distro}'…")
        }
        StartupPhase::StartingBackend(None) => "Starting the backend…".to_owned(),
        StartupPhase::Connecting => "Connecting to the backend…".to_owned(),
    }
}

impl Startup {
    /// The state after `phase` was reported.
    pub(super) fn entered(&mut self, phase: StartupPhase) {
        // A failure is final; a late phase does not hide it.
        if !matches!(self, Self::Failed { .. }) {
            *self = Self::Phase(phase);
        }
    }

    /// The state after the start failed with `reason`.
    pub(super) fn failed(&mut self, reason: String) {
        let during = match std::mem::take(self) {
            Self::Phase(phase) => Some(phase),
            Self::Failed { during, .. } => during,
            Self::Opening => None,
        };
        *self = Self::Failed { during, reason };
    }

    pub(super) fn has_failed(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }

    /// The WSL target is still being prepared: no backend exists yet, so
    /// closing the window needs no answer from one.
    pub(super) fn preparing(&self) -> bool {
        matches!(
            self,
            Self::Phase(
                StartupPhase::FindingDistribution
                    | StartupPhase::StartingDistribution(_)
                    | StartupPhase::InstallingBackend(_)
            )
        )
    }

    /// The backend is being started. That can take several attempts, and
    /// nothing reads what the window asks for meanwhile.
    pub(super) fn starts_backend(&self) -> bool {
        matches!(self, Self::Phase(StartupPhase::StartingBackend(_)))
    }

    pub(super) fn text(&self) -> StartupText {
        match self {
            Self::Opening => StartupText {
                title: "Starting Splitty",
                detail: "Starting…".to_owned(),
                during: None,
                failed: false,
            },
            Self::Phase(phase) => StartupText {
                title: "Starting Splitty",
                detail: describe(phase),
                during: None,
                failed: false,
            },
            Self::Failed { during, reason } => StartupText {
                title: "Splitty could not start",
                detail: reason.trim().to_owned(),
                during: during.as_ref().map(|phase| {
                    format!("Failed while: {}", describe(phase).trim_end_matches('…'))
                }),
                failed: true,
            },
        }
    }
}

/// A failure's reason can span several lines with commands to run; the page
/// is wider for it than for one status line.
const FAILURE_WIDTH: f32 = 520.;

impl Workspace {
    pub(super) fn render_startup_page(&self, cx: &mut Context<Self>) -> Div {
        let text = self.startup.text();
        let appearance = &self.appearance;
        let icon = if text.failed {
            Icon::new(IconName::TriangleAlert)
                .size(chrome_rems(empty_page::ICON))
                .text_color(rgb(appearance.muted))
                .opacity(empty_page::ICON_OPACITY)
                .into_any_element()
        } else {
            gpui_kit::component::spinner::Spinner::new()
                .icon(Icon::new(IconName::Loader))
                .with_size(px(empty_page::ICON))
                .color(rgb(appearance.muted).into())
                .into_any_element()
        };
        let (frame, column) = self.render_page_column(empty_page::PageColumn {
            page_id: if text.failed {
                "startup-failed-page"
            } else {
                "startup-page"
            },
            icon,
            title: text.title.into(),
            detail: text.detail.into(),
            max_width: if text.failed {
                FAILURE_WIDTH
            } else {
                empty_page::MAX_WIDTH
            },
        });
        let again = text.failed.then(|| {
            div().mt(chrome_rems(empty_page::ACTION_GAP)).child(
                Button::new("startup-try-again")
                    .debug_selector(|| "startup-try-again".into())
                    .label("Try again")
                    .primary()
                    .small()
                    .focus_ring(focus_visible(cx))
                    .disabled(restart::is_starting(cx))
                    .on_click(cx.listener(|this, _, _, cx| this.start_again(cx))),
            )
        });
        let column = column.when_some(text.during, |column, during| {
            column.child(
                div()
                    .mt(chrome_rems(empty_page::ACTION_GAP))
                    .text_size(chrome_rems(11.))
                    .text_color(rgb(appearance.muted))
                    .text_center()
                    .child(during),
            )
        });
        frame.child(column.children(again))
    }
}

#[cfg(test)]
mod tests {
    use super::{Startup, StartupPhase};

    #[test]
    fn each_phase_is_one_plain_line_under_one_title() {
        let mut startup = Startup::default();
        assert_eq!(startup.text().title, "Starting Splitty");
        for (phase, line) in [
            (
                StartupPhase::FindingDistribution,
                "Looking for WSL distributions…",
            ),
            (
                StartupPhase::StartingDistribution("Ubuntu 24.04".into()),
                "Starting the WSL distribution 'Ubuntu 24.04'…",
            ),
            (
                StartupPhase::InstallingBackend("Debian".into()),
                "Installing the backend in 'Debian'…",
            ),
            (
                StartupPhase::StartingBackend(Some("Debian".into())),
                "Starting the backend in 'Debian'…",
            ),
            (StartupPhase::StartingBackend(None), "Starting the backend…"),
            (StartupPhase::Connecting, "Connecting to the backend…"),
        ] {
            let preparing = matches!(
                phase,
                StartupPhase::FindingDistribution
                    | StartupPhase::StartingDistribution(_)
                    | StartupPhase::InstallingBackend(_)
            );
            startup.entered(phase);
            let text = startup.text();
            assert_eq!(text.title, "Starting Splitty");
            assert_eq!(text.detail, line);
            assert!(!text.failed && text.during.is_none());
            assert_eq!(startup.preparing(), preparing, "{line}");
        }
        assert!(!Startup::default().preparing());
    }

    #[test]
    fn a_failure_names_its_phase_and_stays() {
        let mut startup = Startup::default();
        startup.entered(StartupPhase::InstallingBackend("Ubuntu".into()));
        startup.failed("The backend could not be installed.\n".into());
        let text = startup.text();
        assert!(text.failed);
        assert_eq!(text.title, "Splitty could not start");
        assert_eq!(text.detail, "The backend could not be installed.");
        assert_eq!(
            text.during.as_deref(),
            Some("Failed while: Installing the backend in 'Ubuntu'")
        );

        // A later phase or failure keeps the phase that failed.
        startup.entered(StartupPhase::Connecting);
        assert!(startup.text().failed);
        startup.failed("second".into());
        assert_eq!(
            startup.text().during.as_deref(),
            Some("Failed while: Installing the backend in 'Ubuntu'")
        );
        assert_eq!(startup.text().detail, "second");

        // Before any phase there is no phase to name.
        let mut early = Startup::default();
        early.failed("Windows workspace requires a WSL backend".into());
        assert!(early.text().during.is_none());
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod view_tests {
    use crate::workspace::{
        chrome::view_tests::{click, with_prepared_view, with_view},
        restart::STARTS,
        Update, Workspace,
    };
    use gpui_kit::component::ActiveTheme as _;
    use gpui_kit::{px, size, Context, Entity, VisualTestContext, Window};
    use splitty_client_core::{
        appearance::{
            test_support::{settings_snapshot, Availability},
            AppearanceMemory, ColorScheme, RememberedAppearance,
        },
        owned_service::StartupPhase,
        workspace::WindowWorkspace,
    };
    use std::sync::{atomic::Ordering, Arc};
    use tokio::sync::mpsc;
    use uuid::Uuid;

    fn deliver(window: &mut VisualTestContext, view: &Entity<Workspace>, update: Update) {
        let (_, mut updates) = mpsc::channel(1);
        window.update(|window, cx| {
            view.update(cx, |workspace, cx| {
                workspace.poll(Some(update), &mut updates, window, cx)
            });
            window.draw(cx).clear(cx);
        });
    }

    #[test]
    fn the_window_shows_the_phase_until_the_workspace_arrives_and_a_failure_stays() {
        with_view(|window, view| {
            window.simulate_resize(size(px(900.), px(560.)));
            window.update(|window, cx| window.draw(cx).clear(cx));
            assert!(window.debug_bounds("startup-page").is_some());
            assert!(window.debug_bounds("startup-try-again").is_none());
            assert!(window.debug_bounds("drawer-connecting").is_some());
            deliver(
                window,
                &view,
                Update::Startup(StartupPhase::StartingDistribution("Ubuntu".into())),
            );
            assert!(window.debug_bounds("startup-page").is_some());
            assert!(window.debug_bounds("workspace-status").is_none());
            window.update(|_, cx| {
                assert_eq!(
                    view.read(cx).startup.text().detail,
                    "Starting the WSL distribution 'Ubuntu'…"
                );
            });

            deliver(
                window,
                &view,
                Update::LocalServiceFailed("WSL is not installed.".into()),
            );
            assert!(window.debug_bounds("startup-page").is_none());
            assert!(window.debug_bounds("startup-failed-page").is_some());
            assert!(window.debug_bounds("drawer-connecting").is_none());
            assert!(
                window.debug_bounds("workspace-status").is_none(),
                "the failure is on the page, not in the status line"
            );
            // The same where the window has read a workspace that is still empty.
            let model = WindowWorkspace::new(Uuid::new_v4());
            deliver(window, &view, Update::Workspace(Box::new(model)));
            window.update(|_, cx| view.update(cx, |view, _| view.startup = Default::default()));
            let failed = Update::LocalServiceFailed("It ended at once.".into());
            deliver(window, &view, failed);
            assert!(window.debug_bounds("startup-failed-page").is_some());
            // The user can start the application again, more than once.
            let failed = std::io::Error::other("it is gone");
            for start in [Err(failed), Ok(())] {
                let starts = start.is_ok();
                window.update(|_, cx| {
                    view.update(cx, |workspace, _| workspace.stopping = Arc::default());
                });
                STARTS.with_borrow_mut(|starts| starts.push_back(start));
                click(window, "startup-try-again");
                window.run_until_parked();
                window.update(|window, cx| window.draw(cx).clear(cx));
                let ends = window.update(|_, cx| {
                    let stopping = &view.read(cx).stopping;
                    stopping.load(Ordering::Acquire)
                });
                assert_eq!(ends, starts);
                assert!(window.debug_bounds("startup-failed-page").is_some());
                assert!(window.debug_bounds("workspace-status").is_some());
            }
        });
    }

    /// settings, Native Appearance Before The Local Service Answers.
    #[test]
    fn the_window_starts_with_the_remembered_appearance_and_remembers_the_services() {
        let directory =
            std::env::temp_dir().join(format!("splitty-appearance-{}", Uuid::new_v4().simple()));
        let path = directory.join("last-appearance.json");
        let remembered = RememberedAppearance {
            interface_style: "theme".into(),
            window_decoration: "system".into(),
            window_buttons: "all".into(),
            title_bar_style: "theme".into(),
            theme_mode: "fixed".into(),
            theme: "splitty-glass-light".into(),
            theme_dark: "splitty-glass".into(),
            theme_light: "splitty-glass-light".into(),
            window_backdrop: "theme".into(),
            background_opacity: 0,
            background_image: String::new(),
            background_blur: "medium".into(),
            font_size: 0,
            font_family: String::new(),
            zoom: 1.25,
            zoom_scope: "window".into(),
            terminal_theme: "default".into(),
            terminal_theme_dark: "default".into(),
            terminal_theme_light: "default".into(),
            terminal_font_family: String::new(),
            terminal_font_size: 18,
        };
        AppearanceMemory::open(path.clone())
            .remember(remembered.clone())
            .unwrap();
        let fallback = crate::appearance::NativeAppearance::fallback("UI").surface;
        let start = path.clone();
        let prepare = move |workspace: &mut Workspace, window: &mut Window, cx: &mut Context<_>| {
            workspace.remember_appearance(AppearanceMemory::open(start), window, cx)
        };
        with_prepared_view(prepare, |window, view| {
            window.simulate_resize(size(px(900.), px(560.)));
            window.update(|window, cx| window.draw(cx).clear(cx));
            // No service has answered: the page shows the remembered look.
            assert!(window.debug_bounds("startup-page").is_some());
            window.update(|_, cx| {
                let appearance = view.read(cx).appearance();
                assert_eq!(appearance.scheme, ColorScheme::Light);
                assert_ne!(appearance.surface, fallback);
                assert_eq!(appearance.zoom.level(), 1.25);
                assert_eq!(appearance.terminal_font_size, 18.);
                assert!(!cx.theme().mode.is_dark());
            });

            // The service's settings replace it and are what the file holds.
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            model.ui_test_local_screen_fixture("Work").unwrap();
            let owner = model.lifecycle_token();
            deliver(window, &view, Update::Workspace(Box::new(model)));
            let snapshot = settings_snapshot(owner.connection_id(), 1, Availability::Full);
            let service = RememberedAppearance::from_snapshot(&snapshot);
            assert_ne!(service, remembered);
            deliver(window, &view, Update::Appearance(snapshot));
            window.update(|_, cx| {
                let appearance = view.read(cx).appearance();
                assert_eq!(appearance.scheme, ColorScheme::Dark);
                assert_eq!(appearance.zoom.level(), 1.);
                assert_eq!(appearance.terminal_font_size, 14.);
            });
            assert_eq!(
                AppearanceMemory::open(path.clone()).stored(),
                Some(&service)
            );
        });
        std::fs::remove_dir_all(directory).unwrap();
    }
}

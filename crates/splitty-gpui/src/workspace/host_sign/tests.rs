//! What a window shows from the loss of a host to its return.
use super::Sign;
use crate::terminal::Terminal;
use crate::web_view::fake::Document;
use crate::workspace::chrome::view_tests::{click, with_view};
use crate::workspace::command_tests::{attached_model, inputs, press, setup};
use crate::workspace::restart::STARTS;
use crate::workspace::{Command, Destination, Update, WorkerCommand, Workspace};
use gpui_kit::{px, size, Context, Entity, VisualTestContext, Window};
use splitty_client_core::appearance::test_support::settings_snapshot_for_html;
use splitty_client_core::native_workspace::{ViewerContent, ViewerUpdate};
use splitty_client_core::workspace::{SourceId, TerminalToken, WindowId, WindowWorkspace};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

type Commands = mpsc::Receiver<WorkerCommand>;

/// A host with the Screen "work", which has two tabs, and the Screen "other".
fn host() -> (WindowWorkspace, SourceId) {
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let screens = [("work", "Work"), ("other", "Other")];
    let screens = model.ui_test_screen_order_fixture(&screens, Some("vm1"));
    let screens = screens.unwrap();
    let id = screens[0].source_id();
    model.ui_test_tabs(id, "work", &["p0", "p1"]).unwrap();
    model.ui_test_tabs(id, "other", &["q0"]).unwrap();
    model.select(model.lifecycle_token(), &screens[0]).unwrap();
    (model, id)
}

fn show(window: &mut VisualTestContext, view: &Entity<Workspace>, model: &WindowWorkspace) {
    let model = model.projection(WindowId::FIRST).unwrap();
    window.update(|window, cx| {
        view.update(cx, |workspace, cx| workspace.reconcile(model, window, cx));
        window.draw(cx).clear(cx);
    });
}

fn poll(window: &mut VisualTestContext, view: &Entity<Workspace>, update: Update) {
    let (_sender, mut receiver) = mpsc::channel(1);
    window.update(|window, cx| {
        view.update(cx, |workspace, cx| {
            workspace.poll(Some(update), &mut receiver, window, cx);
        });
        window.draw(cx).clear(cx);
    });
}

fn wait(window: &mut VisualTestContext, millis: u64) {
    let time = Duration::from_millis(millis);
    window.executor().advance_clock(time);
    window.run_until_parked();
    window.update(|window, cx| window.draw(cx).clear(cx));
}

/// The terminal view of a pane and the route that it acts for.
fn pane(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    id: SourceId,
    pane: &str,
) -> Option<(Entity<Terminal>, TerminalToken)> {
    window.update(|_, cx| {
        let workspace = view.read(cx);
        let mut panes = workspace.panes.iter();
        let found = panes.find(|(key, _)| key.source_id() == id && key.pane_id() == pane);
        found.map(|(_, view)| (view.terminal.clone(), view.route.clone()))
    })
}

fn state(window: &mut VisualTestContext, terminal: &Entity<Terminal>, first: bool, bytes: &[u8]) {
    window.update(|window, cx| {
        terminal.update(cx, |terminal, cx| {
            terminal.begin_snapshot(80, 24, first, false);
            terminal.snapshot_chunk(bytes);
            terminal.finish_snapshot(window, cx);
        });
    });
}

fn first_row(window: &mut VisualTestContext, terminal: &Entity<Terminal>) -> String {
    window.update(|_, cx| {
        let screen = terminal.update(cx, |terminal, _| terminal.ui_test_screen());
        screen.unwrap().rows[0].clone()
    })
}

fn shows(window: &mut VisualTestContext, selector: &'static str) -> bool {
    window.debug_bounds(selector).is_some()
}

fn sent(commands: &mut Commands) -> Vec<WorkerCommand> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

/// The host is lost and there again, and in between the window shows what was
/// there before. Neither a Screen in sight nor another one gets a new view.
#[test]
fn a_terminal_outlasts_the_loss_of_its_host() {
    with_view(|window, view| {
        let (mut model, id) = host();
        let mut commands = setup(window, &view, model.projection(WindowId::FIRST).unwrap());
        let old = model.source(id).unwrap().source_token();
        let panes = ["p0", "p1", "q0"];
        let before = panes.map(|name| pane(window, &view, id, name).unwrap());
        for (index, (terminal, _)) in before.iter().enumerate() {
            state(window, terminal, true, format!("before {index}").as_bytes());
        }
        assert_eq!(inputs(&press(window, &mut commands, "a")).len(), 1);

        model.ui_test_reconnecting(id).unwrap();
        show(window, &view, &model);
        assert!(press(window, &mut commands, "b").is_empty());
        assert!(shows(window, "host-sign"), "somebody types: at once");
        assert!(shows(window, "terminal-dimmed"));

        // Connected again, but its Screens are not there yet.
        let new = model.ui_test_reached(id).unwrap();
        assert_ne!(old, new);
        show(window, &view, &model);
        for (name, before) in panes.iter().zip(&before) {
            assert_eq!(pane(window, &view, id, name).as_ref(), Some(before));
        }
        assert!(sent(&mut commands).is_empty());

        let screens: [(&str, &[&str]); 2] = [("work", &["p0", "p1"]), ("other", &["q0"])];
        model.ui_test_returned(id, &screens).unwrap();
        show(window, &view, &model);
        for (index, name) in panes.iter().enumerate() {
            let (terminal, route) = pane(window, &view, id, name).unwrap();
            assert_eq!(terminal, before[index].0);
            assert_eq!(route.source_token(), new);
            let row = first_row(window, &terminal);
            assert_eq!(row, format!("before {index}"), "until the new one is there");
        }
        let commands_now = sent(&mut commands);
        let shown = |command: &WorkerCommand| matches!(command.kind(), Command::Visible { .. });
        let sized = |command: &WorkerCommand| {
            matches!(command.kind(), Command::ResizePane { route, .. }
                if route.pane_id() == "p0" && route.source_token() == new)
        };
        assert!(commands_now.iter().any(shown));
        assert!(commands_now.iter().any(sized));
        assert!(commands_now.iter().all(|c| c.source_token() == Some(new)));
        assert!(press(window, &mut commands, "c").is_empty());
        assert!(shows(window, "host-sign"), "the terminal has no state yet");

        let terminal = &before[0].0;
        state(window, terminal, true, b"after");
        let session = before[0].1.session_id().to_owned();
        poll(
            window,
            &view,
            Update::Attached {
                source: new,
                session,
            },
        );
        assert_eq!(first_row(window, terminal), "after");
        assert!(!shows(window, "host-sign"));
        assert!(!shows(window, "terminal-dimmed"));
        // The keyboard never left it.
        let typed = press(window, &mut commands, "d");
        assert_eq!(inputs(&typed).len(), 1);
        assert_eq!(typed[0].source_token(), Some(new));
        window.update(|_, cx| assert!(view.read(cx).status.is_empty()));
    });
}

/// What has changed on the host meanwhile comes with its return.
#[test]
fn a_terminal_that_is_gone_goes_and_another_session_starts_over() {
    with_view(|window, view| {
        let (mut model, id) = host();
        setup(window, &view, model.projection(WindowId::FIRST).unwrap());
        let (other, _) = pane(window, &view, id, "q0").unwrap();
        let (first, _) = pane(window, &view, id, "p0").unwrap();
        state(window, &first, true, b"before");
        model.ui_test_reconnecting(id).unwrap();
        model.ui_test_reached(id).unwrap();
        show(window, &view, &model);
        assert!(pane(window, &view, id, "p1").is_some());

        let screens: [(&str, &[&str]); 2] = [("work", &["p0=s-new"]), ("other", &["q0"])];
        model.ui_test_returned(id, &screens).unwrap();
        show(window, &view, &model);
        assert!(pane(window, &view, id, "p1").is_none());
        assert_eq!(pane(window, &view, id, "q0").unwrap().0, other);
        let (now, route) = pane(window, &view, id, "p0").unwrap();
        assert_ne!(now, first);
        assert_eq!(route.session_id(), "s-new");
        assert_eq!(first_row(window, &now), "");
    });
}

/// Most losses are over before anybody has to know. The sign of a longer one
/// moves nothing.
#[test]
fn a_sign_appears_after_a_moment_and_leaves_the_content_in_place() {
    with_view(|window, view| {
        let (mut model, id) = host();
        let mut commands = setup(window, &view, model.projection(WindowId::FIRST).unwrap());
        wait(window, 1000);
        let place = window.debug_bounds("workspace-viewport").unwrap();
        model.ui_test_reconnecting(id).unwrap();
        show(window, &view, &model);
        assert!(!shows(window, "host-sign"));
        wait(window, 400);
        assert!(!shows(window, "host-sign") && !shows(window, "terminal-dimmed"));
        wait(window, 200);
        assert!(shows(window, "host-sign") && shows(window, "terminal-dimmed"));
        assert_eq!(window.debug_bounds("workspace-viewport"), Some(place));

        // The host is given up. Its sign offers to try again.
        model.ui_test_offline(id).unwrap();
        show(window, &view, &model);
        assert!(shows(window, "host-sign") && shows(window, "terminal-dimmed"));
        sent(&mut commands);
        click(window, "host-sign-retry");
        assert!(matches!(
            sent(&mut commands).as_slice(),
            [command] if matches!(command.kind(), Command::RetryHost { target } if target.source_id() == id)
        ));
    });
}

/// An application that was suspended connects again by itself, once, but not
/// where the user declined the login.
#[test]
fn a_return_connects_lost_hosts_again_but_no_declined_ones() {
    with_view(|window, view| {
        let (mut model, id) = host();
        let mut commands = setup(window, &view, model.projection(WindowId::FIRST).unwrap());
        model.ui_test_reconnecting(id).unwrap();
        model.ui_test_offline(id).unwrap();
        let mut retried = |window: &mut VisualTestContext, tried: &mut Vec<String>| {
            window.update(|_, cx| view.update(cx, |view, cx| view.retry_lost_hosts(tried, cx)));
            sent(&mut commands)
                .iter()
                .filter(|sent| matches!(sent.kind(), Command::RetryHost { .. }))
                .count()
        };
        show(window, &view, &model);
        let mut tried = Vec::new();
        assert_eq!(retried(window, &mut tried), 1);
        assert_eq!(retried(window, &mut tried), 0, "once for a return");
        for (code, retryable, attempts) in [("auth", false, 0), ("unreachable", true, 1)] {
            model.ui_test_refused(id, code, retryable).unwrap();
            show(window, &view, &model);
            assert_eq!(retried(window, &mut Vec::new()), attempts, "{code}");
        }
    });
}

/// The way to every host leads through the service of this computer. A window
/// says that it has ended over whatever it shows, and keeps that.
#[test]
fn the_end_of_the_own_service_is_told_over_every_screen() {
    let empty = || {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        model.ui_test_screen_order_fixture(&[], None).unwrap();
        model
    };
    for (name, mut model) in [
        ("here", attached_model()),
        ("on a host", host().0),
        ("nowhere", empty()),
    ] {
        with_view(|window, view| {
            let mut commands = setup(window, &view, model.projection(WindowId::FIRST).unwrap());
            window.simulate_resize(size(px(900.), px(560.)));
            wait(window, 1000);
            assert!(!shows(window, "host-sign"), "{name}");
            let place = window.debug_bounds("workspace-viewport");
            assert_eq!(place.is_some(), name != "nowhere");

            model.ui_test_end_service("killed");
            show(window, &view, &model);
            wait(window, 60_000);
            assert!(shows(window, "host-sign") && shows(window, "host-sign-retry"));
            let words = window.update(|_, cx| view.read(cx).sign_words(Sign::Ended, None));
            assert_eq!(words.1.as_deref(), Some("killed"));
            assert_eq!(window.debug_bounds("workspace-viewport"), place);
            assert_eq!(shows(window, "terminal-dimmed"), place.is_some(), "{name}");
            assert!(!shows(window, "startup-page") && !shows(window, "workspace-status"));
            assert!(inputs(&press(window, &mut commands, "a")).is_empty());
            // What the user looks at is still the user's choice.
            if name == "on a host" {
                window.update(|window, cx| {
                    view.update(cx, |workspace, cx| workspace.select("p1", window, cx));
                });
                let sent = sent(&mut commands);
                let looks = |c: &WorkerCommand| matches!(c.kind(), Command::Select { .. });
                assert!(sent.iter().any(looks));
            }
        });
    }
}

/// A dialog or panel would wait for its answer for ever.
#[test]
fn what_needs_the_own_service_goes_with_it() {
    with_view(|window, view| {
        let mut model = attached_model();
        let _commands = setup(window, &view, model.projection(WindowId::FIRST).unwrap());
        type Opens = fn(&mut Workspace, &mut Window, &mut Context<Workspace>);
        let is_open = |window: &mut VisualTestContext| {
            window.update(|_, cx| {
                let view = view.read(cx);
                let has_panel = view.template_dialog.is_some() || view.drawer_popover.is_some();
                has_panel || view.hosts.has_open_form()
            })
        };
        let running = model.projection(WindowId::FIRST).unwrap();
        model.ui_test_end_service("killed");
        let connects: Opens = |view, window, cx| {
            view.destination = Destination::Hosts;
            view.open_host_connect(window, cx);
        };
        for opens in [
            Workspace::toggle_templates,
            Workspace::toggle_hosts_popover,
            connects,
        ] {
            show(window, &view, &running);
            window.update(|window, cx| view.update(cx, |view, cx| opens(view, window, cx)));
            wait(window, 1000);
            assert!(is_open(window));
            show(window, &view, &model);
            assert!(!is_open(window));
        }
    });
}

/// One click starts one application, and this one stays until that runs.
#[test]
fn the_application_starts_again_from_the_sign() {
    with_view(|window, view| {
        let mut model = attached_model();
        let _commands = setup(window, &view, model.projection(WindowId::FIRST).unwrap());
        model.ui_test_end_service("killed");
        show(window, &view, &model);
        let running = Arc::<AtomicBool>::default();
        window.update(|_, cx| view.update(cx, |w, _| w.stopping = running.clone()));
        let comes_to = |window: &mut VisualTestContext, start| {
            STARTS.with_borrow_mut(|starts| starts.push_back(start));
            click(window, "host-sign-retry");
            wait(window, 0);
            assert!(STARTS.with_borrow(|starts| starts.is_empty()));
            running.load(Ordering::Acquire)
        };
        let gone = std::io::Error::other("it is gone");
        assert!(!comes_to(window, Err(gone)));
        assert!(shows(window, "host-sign") && shows(window, "workspace-status"));
        let said = window.update(|_, cx| view.read(cx).status.clone());
        assert_eq!(said, "Splitty could not be started again: it is gone");

        window.update(|_, cx| {
            STARTS.with_borrow_mut(|starts| starts.push_back(Ok(())));
            view.update(cx, |workspace, cx| {
                workspace.start_again(cx);
                workspace.start_again(cx);
            });
        });
        assert!(!running.load(Ordering::Acquire));
        wait(window, 0);
        assert!(running.load(Ordering::Acquire));
    });
}

/// What the user does with the picture of a host that is away: another tab is
/// the window's own matter, and a new terminal has to wait for the host.
#[test]
fn a_tab_can_be_chosen_while_its_host_is_away_and_a_new_one_brings_the_sign() {
    with_view(|window, view| {
        let (mut model, id) = host();
        let mut commands = setup(window, &view, model.projection(WindowId::FIRST).unwrap());
        let tabs = window.update(|_, cx| {
            let model = view.read(cx).selected_model().unwrap();
            model.displayed_panes()
        });
        assert_eq!(tabs, ["p0"]);
        let plus = window.debug_bounds("group-new-tab-slot-work");
        model.ui_test_reconnecting(id).unwrap();
        show(window, &view, &model);
        assert_eq!(window.debug_bounds("group-new-tab-slot-work"), plus);
        let disabled = |window: &mut VisualTestContext| {
            window.update(|_, cx| {
                let slot = view.read(cx).group_target("slot-work", Some("p0"));
                assert!(slot.0.is_none());
                slot.1
            })
        };
        assert!(!disabled(window), "nobody has to know yet");
        window.update(|window, cx| {
            view.update(cx, |workspace, cx| workspace.select("p1", window, cx));
        });
        let sent_now = sent(&mut commands);
        assert!(matches!(
            sent_now.as_slice(),
            [command] if matches!(command.kind(), Command::Select { pane, .. } if pane == "p1")
        ));
        assert!(!shows(window, "host-sign"));
        window.update(|_, cx| {
            let model = view.read(cx).selected_model().unwrap();
            assert_eq!(model.displayed_panes(), ["p1"]);
        });
        click(window, "group-new-tab-slot-work");
        window.update(|_, cx| assert!(view.read(cx).status.is_empty()));
        assert!(sent(&mut commands).is_empty());
        assert!(shows(window, "host-sign"));
        assert!(disabled(window));
    });
}

/// The connection is there, so what is typed arrives once the host goes on.
#[test]
fn a_host_that_does_not_answer_has_a_sign_and_gets_what_is_typed() {
    with_view(|window, view| {
        let (mut model, id) = host();
        let mut commands = setup(window, &view, model.projection(WindowId::FIRST).unwrap());
        model.ui_test_silent(id, true);
        show(window, &view, &model);
        assert!(shows(window, "host-sign") && !shows(window, "terminal-dimmed"));
        assert_eq!(inputs(&press(window, &mut commands, "a")).len(), 1);
        model.ui_test_silent(id, false);
        show(window, &view, &model);
        assert!(!shows(window, "host-sign"));
    });
}

/// A document keeps what it shows, and with it the state of a running page. It
/// is read again only to learn whether the file has changed.
#[test]
fn a_document_outlasts_the_loss_of_its_host() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let (screen, terminal) = model.ui_test_remote_viewer_fixture("vm1").unwrap();
        let id = terminal.source_token().source_id();
        model.select(model.lifecycle_token(), &screen).unwrap();
        model.source_mut(id).unwrap().select_tab("v1");
        let mut commands = setup(window, &view, model.projection(WindowId::FIRST).unwrap());
        window.update(|window, cx| {
            view.update(cx, |workspace, cx| {
                workspace.notification_window_visible = true;
                let owner = workspace.local_model().unwrap().connection_id();
                let told = settings_snapshot_for_html(owner, 1, true);
                let settings = workspace.settings.clone();
                settings.update(cx, |view, cx| view.set_snapshot(told, window, cx));
                workspace.sync_viewers(cx);
            });
        });
        let read = |commands: &mut Commands| {
            let mut sent = sent(commands).into_iter();
            sent.find_map(|command| match command.kind() {
                Command::ReadViewer { if_version, .. } => Some(if_version.clone()),
                _ => None,
            })
        };
        assert_eq!(read(&mut commands), Some(None));
        let content = ViewerContent::Document {
            version: "v".into(),
            bytes: b"<p>Plan".to_vec().into(),
        };
        let source = terminal.source_token();
        let pane = "v1".to_owned();
        poll(
            window,
            &view,
            Update::Viewer(ViewerUpdate {
                source,
                pane,
                picture: 0,
                content,
            }),
        );
        let text = |window: &mut VisualTestContext| {
            window.update(|_, cx| {
                let mut viewers = view.read(cx).viewers.values();
                let viewer = viewers.next()?;
                viewer.fixture_text().map(str::to_owned)
            })
        };
        assert_eq!(text(window).as_deref(), Some("<p>Plan"));
        // Its scripts run on as well, with what the user has done in it.
        window.run_until_parked();
        let [document] = Document::all().try_into().ok().expect("one document");
        document.show();
        let runs_on = || {
            let is_same =
                matches!(&Document::all()[..], [it] if std::rc::Rc::ptr_eq(it, &document));
            assert!(is_same);
            assert_eq!(*document.versions.borrow(), ["<p>Plan"]);
        };

        model.ui_test_reconnecting(id).unwrap();
        model.ui_test_reached(id).unwrap();
        show(window, &view, &model);
        assert_eq!(text(window).as_deref(), Some("<p>Plan"));
        runs_on();
        model.ui_test_viewer_returned(id).unwrap();
        show(window, &view, &model);
        poll(window, &view, Update::Status(String::new()));
        assert_eq!(text(window).as_deref(), Some("<p>Plan"));
        runs_on();
        assert_eq!(read(&mut commands), Some(Some("v".into())));
    });
}

//! What a window shows of a desktop app that is open on a host.
use crate::workspace::chrome::view_tests::{click, with_view};
use crate::workspace::command_tests::setup;
use crate::workspace::hosts::{HostAction, HostGroupTarget, HostRow};
use crate::workspace::popover::{PopoverAnchor, PopoverKind};
use crate::workspace::{Command, WorkerCommand, Workspace};
use gpui_kit::{
    point, px, size, Bounds, Entity, Modifiers, MouseButton, Pixels, VisualTestContext,
};
use serde_json::{json, Value};
use splitty_client_core::hub::{
    HostDirectorySnapshot, HostDirectoryState, HostManagementAction, HubUpdate,
};
use splitty_client_core::workspace::{ScreenKey, SourceId, WindowId, WindowWorkspace};
use std::sync::Arc;
use tokio::sync::mpsc;
use uuid::Uuid;

const INSTANCE: &str = "0123456789abcdef0123456789abcdef";

fn address() -> String {
    format!("vm1/{INSTANCE}")
}

/// What `vm1` says while the app is open there.
fn open_there() -> Value {
    json!([{
        "instance": INSTANCE, "version": "0.8.0", "protocol": 1, "transportVersion": 1,
        "pid": 7, "startedAt": "2026-01-01T00:00:00Z",
        "screens": [{"id": "desk", "name": "Desk", "panes": 2}],
    }])
}

/// A source with this Screen, which is open here.
fn opened(model: &mut WindowWorkspace, target: &str, screen: &str) -> ScreenKey {
    let keys = model.ui_test_screen_order_fixture(&[(screen, screen)], Some(target));
    let key = keys.unwrap().remove(0);
    let pane = format!("p-{screen}-{}", target.len());
    let tabs = model.ui_test_tabs(key.source_id(), screen, &[&pane]);
    tabs.unwrap();
    key
}

fn show(window: &mut VisualTestContext, view: &Entity<Workspace>, model: &WindowWorkspace) {
    let model = model.projection(WindowId::FIRST).unwrap();
    window.update(|window, cx| {
        view.update(cx, |workspace, cx| workspace.reconcile(model, window, cx));
    });
    draw(window);
}

fn draw(window: &mut VisualTestContext) {
    window.run_until_parked();
    window.update(|window, cx| window.draw(cx).clear(cx));
}

/// A window with the Drawer, which knows the host `vm1`.
fn start(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    model: &WindowWorkspace,
) -> mpsc::Receiver<WorkerCommand> {
    window.simulate_resize(size(px(1000.), px(700.)));
    let commands = setup(window, view, model.projection(WindowId::FIRST).unwrap());
    let owner = model.lifecycle_token().connection_id();
    window.update(|_, cx| {
        cx.set_reduce_motion(true);
        view.update(cx, |workspace, cx| {
            workspace.drawer_visible = true;
            workspace.hosts.set_owner(owner);
            let hosts = HostDirectorySnapshot::ui_test_fixture(owner, 1, &["vm1", "vm2"]);
            assert!(workspace.hosts.accept(HubUpdate {
                connection_id: owner,
                generation: 1,
                state: HostDirectoryState::Ready(Arc::new(hosts.unwrap())),
            }));
            cx.notify();
        });
    });
    draw(window);
    commands
}

fn bounds(window: &mut VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
    window.debug_bounds(Box::leak(selector.into_boxed_str()))
}

fn sent(commands: &mut mpsc::Receiver<WorkerCommand>) -> Vec<WorkerCommand> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

fn panel(window: &mut VisualTestContext, view: &Entity<Workspace>, target: &str) {
    let (kind, at) = (
        PopoverKind::Host(target.to_owned()),
        point(px(300.), px(80.)),
    );
    window.update(|window, cx| {
        view.update(cx, |workspace, cx| {
            let anchor = PopoverAnchor::Pointer(at);
            workspace.open_drawer_popover(kind, anchor, None, window, cx);
        });
    });
    draw(window);
}

fn shown_host(window: &mut VisualTestContext, view: &Entity<Workspace>) -> Option<String> {
    window.update(|_, cx| view.read(cx).drawer_popover_host().map(str::to_owned))
}

/// remote-screens, Screens Of An Open Desktop (Going on from a laptop).
#[test]
fn the_panel_of_a_host_offers_what_is_open_there() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let work = opened(&mut model, "vm1", "work");
        model.ui_test_host_desktops(work.source_id(), &open_there());
        let mut commands = start(window, &view, &model);
        panel(window, &view, "vm1");
        let heading = || "popover-heading-Open in Splitty there".to_owned();
        let screen = format!("popover-screen-{INSTANCE}-desk");
        let row = bounds(window, screen.clone()).expect("the Screen of the app");
        let title = bounds(window, heading()).expect("it is told apart");
        let own = bounds(window, "popover-screen-work".into()).expect("that of the daemon");
        assert!(own.top() < title.top() && title.top() < row.top());

        // It has an address of its own, and the panel stays until it is there.
        sent(&mut commands);
        window.simulate_click(row.center(), Modifiers::default());
        draw(window);
        let connects = |sent: &[WorkerCommand]| -> Vec<String> {
            let targets = sent.iter().filter_map(|command| match command.kind() {
                Command::ConnectHost { target } => Some(target.clone()),
                _ => None,
            });
            targets.collect()
        };
        assert_eq!(connects(&sent(&mut commands)), [address()]);
        assert!(bounds(window, "popover-cancel-open".into()).is_some());
        let desk = opened(&mut model, &address(), "desk");
        show(window, &view, &model);
        let sent = sent(&mut commands);
        assert!(sent.iter().any(|command| matches!(command.kind(),
            Command::OpenRemoteScreen { screen } if *screen == desk)));

        // Its own panel has nothing that is for a host.
        panel(window, &view, &address());
        for (entry, is_there) in [
            ("screen-desk", true),
            ("close-host", true),
            ("new-screen", false),
            ("host-reconnect", false),
            ("host-settings", false),
            ("its-host", true),
            ("all-hosts", true),
        ] {
            let found = bounds(window, format!("popover-{entry}"));
            assert_eq!(found.is_some(), is_there, "{entry}");
        }
        click(window, "popover-its-host");
        draw(window);
        assert_eq!(shown_host(window, &view).as_deref(), Some("vm1"));
    });
}

/// The list of hosts has it below its host, with its Screens alone. It is no
/// host to connect to.
#[test]
fn the_hosts_page_has_an_open_app_below_its_host() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let work = opened(&mut model, "vm1", "work");
        model.ui_test_host_desktops(work.source_id(), &open_there());
        let _commands = start(window, &view, &model);
        let rows = window.update(|_, cx| view.read(cx).project_host_rows());
        let of = |target: &str| -> Vec<&HostRow> {
            let is_its = |row: &&HostRow| match row {
                HostRow::Host { target: row, .. }
                | HostRow::Screen { target: row, .. }
                | HostRow::PortHeader { target: row, .. } => row == target,
                _ => false,
            };
            rows.iter().filter(is_its).collect()
        };
        let hosts = rows.iter().filter_map(|row| match row {
            HostRow::Host { target, .. } => Some(target.as_str()),
            _ => None,
        });
        assert_eq!(hosts.collect::<Vec<_>>(), ["vm1", &address(), "vm2"]);
        let address = address();
        let [HostRow::Host {
            title,
            state,
            saved,
            ..
        }, HostRow::Screen { label, .. }] = of(&address)[..]
        else {
            panic!("its own line and its Screen");
        };
        assert_eq!(
            (title.as_str(), state.as_str()),
            ("Open on vm1", "Open there · v0.8.0")
        );
        assert_eq!((label.as_str(), *saved), ("Desk", false));

        window.update(|window, cx| {
            view.update(cx, |workspace, cx| {
                assert!(workspace.reveal_host("vm1".into(), window, cx));
            });
        });
        draw(window);
        for host in ["vm1", &address, "vm2"] {
            assert!(
                bounds(window, format!("browse-host-{host}")).is_some(),
                "{host}"
            );
        }
        window.update(|window, cx| {
            view.update(cx, |workspace, cx| workspace.connect_host(window, cx));
        });
        draw(window);
        assert!(bounds(window, "popover-host-vm1".into()).is_some());
        assert!(bounds(window, format!("popover-host-{address}")).is_none());
    });
}

/// Its group follows that of its host, also where the user puts it, and ports
/// and new Screens are at the host alone.
#[test]
fn an_open_app_stands_below_its_host_and_goes_along_with_it() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let desk = opened(&mut model, &address(), "desk").source_id();
        let other = opened(&mut model, "vm2", "other").source_id();
        let host = opened(&mut model, "vm1", "work").source_id();
        let mut commands = start(window, &view, &model);
        let part = |window: &mut VisualTestContext, part: &str, id: SourceId| {
            bounds(window, format!("drawer-{part}-{id}"))
        };
        let tops = [host, desk, other].map(|id| part(window, "host", id).unwrap().top());
        assert!(tops.is_sorted(), "{tops:?}");
        for (id, is_host) in [(host, true), (desk, false), (other, true)] {
            for control in ["ports", "host-new"] {
                let found = part(window, control, id).is_some();
                assert_eq!(found, is_host, "{control}");
            }
        }

        // Dragged by its own line.
        let line = part(window, "host", desk).unwrap().center();
        let below = part(window, "group", other).unwrap().bottom_left() + point(px(70.), px(20.));
        window.simulate_mouse_move(line, None, Modifiers::default());
        window.simulate_mouse_down(line, MouseButton::Left, Modifiers::default());
        for at in [line + point(px(0.), px(8.)), below] {
            window.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::default());
            draw(window);
        }
        window.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
        draw(window);
        let sent = sent(&mut commands);
        assert!(sent.iter().any(|command| matches!(command.kind(),
            Command::ManageHost { request, .. }
                if request.action() == HostManagementAction::SetOrder
                    && request.target() == "vm1")));

        // Alone it has the ports, which are those of the host.
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let desk = opened(&mut model, &address(), "desk").source_id();
        let _commands = start(window, &view, &model);
        assert!(part(window, "ports", desk).is_some());
        let group = HostGroupTarget::capture(&model, desk).unwrap();
        assert_eq!((group.machine(), group.is_desktop()), ("vm1", true));
    });
}

/// remote-screens, Screens Of An Open Desktop (Splitty is closed there).
#[test]
fn a_closed_app_says_so_and_leads_to_its_host() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let host = opened(&mut model, "vm1", "work").source_id();
        let desk = opened(&mut model, &address(), "desk");
        let id = desk.source_id();
        model.select(model.lifecycle_token(), &desk).unwrap();
        model.ui_test_reconnecting(id).unwrap();
        model.ui_test_offline(id).unwrap();
        model.ui_test_refused(id, "desktop_closed", false).unwrap();
        let _commands = start(window, &view, &model);
        assert!(bounds(window, format!("drawer-host-{id}-closed")).is_some());
        let action = |window: &mut VisualTestContext| {
            window.update(|_, cx| view.read(cx).host_row_action(&address()))
        };
        assert!(action(window).is_none());
        let leaves = |window: &mut VisualTestContext| {
            window.update(|_, cx| view.read(cx).what_detaching_leaves(&address()))
        };
        assert_eq!(leaves(window), "The app there has closed");
        // It may have been started again, as another one.
        click(window, "host-sign-retry");
        draw(window);
        assert_eq!(shown_host(window, &view).as_deref(), Some("vm1"));
        let offer = || format!("popover-screen-{INSTANCE}-desk");
        assert!(bounds(window, offer()).is_none());

        // The app was not closed: it lets other devices in again.
        model.ui_test_host_desktops(host, &open_there());
        show(window, &view, &model);
        assert!(bounds(window, offer()).is_some());
        assert!(matches!(action(window), Some(HostAction::Retry(_))));
        assert_eq!(leaves(window), "Stays open there");
    });
}

/// remote-screens, Screens Of An Open Desktop (A new Screen).
#[test]
fn a_new_screen_beside_one_of_the_app_is_one_of_its_host() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let desk = opened(&mut model, &address(), "desk").source_id();
        let mut commands = start(window, &view, &model);
        let mut create = |window: &mut VisualTestContext| {
            sent(&mut commands);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    assert!(workspace.create_screen_on(desk, window, cx));
                });
            });
            draw(window);
            sent(&mut commands)
        };
        // Its host is connected first, and its panel has the rest.
        let connects = create(window);
        assert!(connects.iter().any(|command| matches!(command.kind(),
            Command::ConnectHost { target } if target == "vm1")));
        assert_eq!(shown_host(window, &view).as_deref(), Some("vm1"));

        let host = opened(&mut model, "vm1", "work").source_id();
        show(window, &view, &model);
        let creates = create(window);
        assert!(creates.iter().any(|command| matches!(command.kind(),
            Command::CreateRemoteScreen { request } if request.target().source_id() == host)));
    });
}

#[test]
fn a_host_and_what_is_open_on_it_have_names_of_their_own() {
    with_view(|window, view| {
        window.update(|_, cx| {
            let view = view.read(cx);
            let on = |host: &str| view.host_title(&format!("{host}/{INSTANCE}"));
            assert_eq!(view.host_title("me@vm1"), "vm1");
            assert_eq!(on("me@vm1"), "Open on vm1");
            assert_eq!(on("vm1:2222"), "Open on vm1:2222");
            // The bar of a chat says how its terminal is reached.
            assert_eq!(
                super::over_ssh(&format!("me@vm1/{INSTANCE}")),
                "SSH · me@vm1"
            );
        });
    });
}

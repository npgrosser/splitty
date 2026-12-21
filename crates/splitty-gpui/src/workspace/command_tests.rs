//! The keyboard commands that had no key of their own: each runs through
//! the path its pointer control takes.
use crate::workspace::{chrome::view_tests::with_view, Command, Destination, WorkerCommand};
use crate::workspace::{ScreenKey, Workspace};
use gpui_kit::{Entity, Focusable, KeyUpEvent, Keystroke, VisualTestContext};
use splitty_client_core::workspace::WindowWorkspace;
use tokio::sync::mpsc;
use uuid::Uuid;

/// A local Screen "work" with the given tiled layout and floating groups,
/// the pane `focus` focused.
fn model(
    root: serde_json::Value,
    floating: serde_json::Value,
    panes: &[&str],
    focus: &str,
) -> WindowWorkspace {
    let owner = Uuid::new_v4();
    let mut model = WindowWorkspace::new(owner);
    model.ui_test_local_screen_fixture("Work").unwrap();
    let source = model.lifecycle_token();
    let mut pane_states = serde_json::Map::new();
    let mut sessions = serde_json::Map::new();
    for (index, pane) in panes.iter().enumerate() {
        let session = format!("s{index}");
        pane_states.insert(
            (*pane).into(),
            serde_json::json!({"id": pane, "sessionId": session}),
        );
        sessions.insert(
            session.clone(),
            serde_json::json!({"id": session, "status": "running"}),
        );
    }
    {
        let mut local = model.source_mut(source.source_id()).unwrap();
        local
            .apply_snapshot(
                owner,
                &serde_json::json!({"type":"mux.screen_snapshot","screen":{
                    "id":"work","revision":2,"root":root,"floating":floating,
                    "panes":pane_states,"sessions":sessions
                }}),
            )
            .unwrap();
        for (index, pane) in panes.iter().enumerate() {
            local.observe_spawn(owner, pane, &format!("s{index}"));
        }
        local.set_tab_placement_supported(true);
        local.focus_pane(focus);
    }
    model
}

fn tabs(panes: &[&str], active: &str) -> serde_json::Value {
    serde_json::json!({"type":"slot","id":"slot","paneIds":panes,"activePaneId":active})
}

fn side_by_side() -> serde_json::Value {
    serde_json::json!({"type":"split","id":"split","axis":"horizontal","sizes":[1,1],"children":[
        {"type":"slot","id":"left","paneIds":["p0"],"activePaneId":"p0"},
        {"type":"slot","id":"right","paneIds":["p1"],"activePaneId":"p1"}
    ]})
}

fn no_floats() -> serde_json::Value {
    serde_json::json!([])
}

fn setup(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    model: WindowWorkspace,
) -> mpsc::Receiver<WorkerCommand> {
    let (sender, mut receiver) = mpsc::channel(128);
    window.update(|window, cx| {
        view.update(cx, |workspace, cx| {
            workspace.commands = sender.into();
            workspace.destination = Destination::Screens;
            workspace.drawer_visible = false;
            workspace.drawer_overlay_open = false;
            workspace.reconcile(model, window, cx);
        });
        window.draw(cx).clear(cx);
        view.update(cx, |workspace, cx| {
            workspace.focus.focus(window, cx);
            workspace.focus_current(window, cx);
        });
        window.draw(cx).clear(cx);
    });
    while receiver.try_recv().is_ok() {}
    receiver
}

/// The commands a key press sent, after the window drew its result.
fn press(
    window: &mut VisualTestContext,
    receiver: &mut mpsc::Receiver<WorkerCommand>,
    keys: &str,
) -> Vec<WorkerCommand> {
    window.simulate_keystrokes(keys);
    window.update(|window, cx| window.draw(cx).clear(cx));
    std::iter::from_fn(|| receiver.try_recv().ok())
        .filter(|command| !matches!(command.kind(), Command::Visible { .. }))
        .collect()
}

/// The terminal input bytes among `commands`.
fn inputs(commands: &[WorkerCommand]) -> Vec<Vec<u8>> {
    commands
        .iter()
        .filter_map(|command| match command.kind() {
            Command::Input { bytes, .. } => Some(bytes.clone()),
            _ => None,
        })
        .collect()
}

/// `keys` with the platform's command modifier in front.
fn modded(window: &mut VisualTestContext, keys: &str) -> String {
    let mac = window.update(|_, cx| cx.platform_info().is_mac());
    format!("{}-{keys}", if mac { "cmd" } else { "alt" })
}

fn is_mac(window: &mut VisualTestContext) -> bool {
    window.update(|_, cx| cx.platform_info().is_mac())
}

fn update<T>(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    run: impl FnOnce(&mut Workspace, &mut gpui_kit::Window, &mut gpui_kit::Context<Workspace>) -> T,
) -> T {
    window.update(|window, cx| view.update(cx, |workspace, cx| run(workspace, window, cx)))
}

#[test]
fn next_and_previous_screen_wrap_in_drawer_order_across_sources() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let local = model
            .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B")], None)
            .unwrap();
        let remote = model
            .ui_test_screen_order_fixture(&[("c", "C")], Some("host.test"))
            .unwrap();
        let owner = model.lifecycle_token();
        model.select(owner, &remote[0]).unwrap();
        let mut receiver = setup(window, &view, model);
        let switched = |commands: Vec<WorkerCommand>| -> Vec<ScreenKey> {
            commands
                .iter()
                .filter_map(|command| match command.kind() {
                    Command::SwitchScreen(key) => Some(key.clone()),
                    _ => None,
                })
                .collect()
        };
        // The host's Screen is the last one: the next is the first local one.
        assert_eq!(
            switched(press(window, &mut receiver, "ctrl-tab")),
            [local[0].clone()]
        );
        update(window, &view, |workspace, window, cx| {
            let mut model = workspace.model.clone().unwrap();
            model.select(model.lifecycle_token(), &local[0]).unwrap();
            workspace.reconcile(model, window, cx);
            workspace.focus.focus(window, cx);
        });
        while receiver.try_recv().is_ok() {}
        assert_eq!(
            switched(press(window, &mut receiver, "ctrl-shift-tab")),
            [remote[0].clone()]
        );
        assert_eq!(
            switched(press(window, &mut receiver, "ctrl-tab")),
            [local[1].clone()]
        );
    });
}

#[test]
fn close_screen_assesses_a_local_screen_and_detaches_a_hosts_one() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let local = model
            .ui_test_screen_order_fixture(&[("a", "A")], None)
            .unwrap();
        let remote = model
            .ui_test_screen_order_fixture(&[("c", "C")], Some("host.test"))
            .unwrap();
        let owner = model.lifecycle_token();
        model.select(owner, &local[0]).unwrap();
        let mut receiver = setup(window, &view, model);
        let close = modded(window, "shift-w");
        let sent = press(window, &mut receiver, &close);
        assert!(
            sent.iter()
                .any(|command| matches!(command.kind(), Command::AssessClose { .. })),
            "a local Screen is closed after its assessment"
        );
        update(window, &view, |workspace, window, cx| {
            workspace.pending_close = None;
            let mut model = workspace.model.clone().unwrap();
            model.select(model.lifecycle_token(), &remote[0]).unwrap();
            workspace.reconcile(model, window, cx);
            workspace.focus.focus(window, cx);
        });
        while receiver.try_recv().is_ok() {}
        let sent = press(window, &mut receiver, &close);
        assert!(
            sent.iter().any(|command| matches!(
                command.kind(),
                Command::DetachRemoteScreen { screen } if *screen == remote[0]
            )),
            "a host's Screen is detached"
        );
    });
}

#[test]
fn rename_screen_reveals_the_drawer_with_the_field_focused() {
    with_view(|window, view| {
        let model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let mut receiver = setup(window, &view, model);
        let rename = modded(window, "shift-r");
        let sent = press(window, &mut receiver, &rename);
        assert!(inputs(&sent).is_empty(), "the key reaches no terminal");
        update(window, &view, |workspace, window, cx| {
            assert!(workspace.drawer_overlay_open, "the hidden Drawer shows");
            let editor = workspace.rename.as_ref().expect("the rename editor");
            assert!(editor.input.read(cx).focus_handle(cx).is_focused(window));
        });
        window.simulate_keystrokes("escape");
        update(window, &view, |workspace, _, _| {
            assert!(workspace.rename.is_none());
            assert!(
                !workspace.drawer_overlay_open,
                "the Drawer the rename revealed hides again"
            );
        });
    });
}

#[test]
fn move_screen_down_places_it_after_its_neighbor() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let keys = model
            .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B"), ("c", "C")], None)
            .unwrap();
        let mut receiver = setup(window, &view, model);
        let sent: Vec<_> = update(window, &view, |workspace, window, cx| {
            workspace.run_command(
                splitty_client_core::keymap::Command::MoveScreenDown,
                window,
                cx,
            );
            std::iter::from_fn(|| receiver.try_recv().ok()).collect()
        });
        assert!(sent.iter().any(|command| matches!(
            command.kind(),
            Command::MoveScreen { screen, before }
                if *screen == keys[0] && before.as_ref() == Some(&keys[2])
        )));
        // The first Screen cannot move up.
        let sent: Vec<_> = update(window, &view, |workspace, window, cx| {
            workspace.run_command(
                splitty_client_core::keymap::Command::MoveScreenUp,
                window,
                cx,
            );
            std::iter::from_fn(|| receiver.try_recv().ok()).collect()
        });
        assert!(!sent
            .iter()
            .any(|command| matches!(command.kind(), Command::MoveScreen { .. })));
    });
}

#[test]
fn a_tab_moves_one_place_and_stops_at_the_ends() {
    with_view(|window, view| {
        let model = model(
            tabs(&["p0", "p1", "p2"], "p1"),
            no_floats(),
            &["p0", "p1", "p2"],
            "p1",
        );
        let mut receiver = setup(window, &view, model);
        let right = modded(window, "shift-pagedown");
        let left = modded(window, "shift-pageup");
        let placed = |commands: Vec<WorkerCommand>| -> Vec<(String, Option<String>)> {
            commands
                .iter()
                .filter_map(|command| match command.kind() {
                    Command::PlaceTab {
                        drag,
                        target,
                        before,
                    } => {
                        assert_eq!(target, "slot");
                        Some((drag.pane_id().to_owned(), before.clone()))
                    }
                    _ => None,
                })
                .collect()
        };
        let sent = press(window, &mut receiver, &right);
        assert!(inputs(&sent).is_empty());
        assert_eq!(placed(sent), [("p1".to_owned(), None)]);
        assert_eq!(
            placed(press(window, &mut receiver, &left)),
            [("p1".to_owned(), Some("p0".to_owned()))]
        );
        for (pane, key) in [("p2", &right), ("p0", &left)] {
            update(window, &view, |workspace, window, cx| {
                let mut model = workspace.model.clone().unwrap();
                let source = model.lifecycle_token().source_id();
                model.source_mut(source).unwrap().focus_pane(pane);
                workspace.reconcile(model, window, cx);
            });
            while receiver.try_recv().is_ok() {}
            let sent = press(window, &mut receiver, key);
            assert!(placed(sent).is_empty(), "{pane} is at the end");
        }
    });
}

#[test]
fn float_floats_a_docked_tab_and_docks_a_floating_group() {
    with_view(|window, view| {
        let docked = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
        let mut receiver = setup(window, &view, docked);
        let float = modded(window, "shift-f");
        let sent = press(window, &mut receiver, &float);
        assert!(inputs(&sent).is_empty());
        assert!(sent.iter().any(|command| matches!(
            command.kind(),
            Command::FloatPane { source, .. } if source.pane_id == "p0"
        )));

        let floating = model(
            tabs(&["p0"], "p0"),
            serde_json::json!([{"id":"float","root":
                {"type":"slot","id":"float-slot","paneIds":["p1"],"activePaneId":"p1"},
                "bounds":{"x":0.25,"y":0.25,"w":0.5,"h":0.5}}]),
            &["p0", "p1"],
            "p1",
        );
        update(window, &view, |workspace, _, _| {
            workspace.pending_float = None
        });
        let mut receiver = setup(window, &view, floating);
        let sent = press(window, &mut receiver, &float);
        assert!(sent.iter().any(|command| matches!(
            command.kind(),
            Command::DockFloat { target, .. } if target.floating_id() == "float"
        )));
    });
}

#[test]
fn clear_buffer_clears_the_focused_terminals_history() {
    with_view(|window, view| {
        let model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let mut receiver = setup(window, &view, model);
        let terminal = update(window, &view, |workspace, _, _| {
            workspace.focused_terminal().expect("the focused terminal")
        });
        let mut output = Vec::new();
        for line in 0..200 {
            output.extend_from_slice(format!("line {line}\r\n").as_bytes());
        }
        let history = |window: &mut VisualTestContext| {
            window.update(|window, cx| {
                window.draw(cx).clear(cx);
                let scrollback = terminal.read(cx).ui_test_scrollback().expect("scrollback");
                scrollback.total.saturating_sub(scrollback.rows)
            })
        };
        window
            .update(|_, cx| terminal.update(cx, |terminal, cx| terminal.feed(&output, false, cx)));
        assert!(history(window) > 100);
        let clear = modded(window, "k");
        let sent = press(window, &mut receiver, &clear);
        assert!(inputs(&sent).is_empty(), "the key reaches no program");
        assert_eq!(history(window), 0);
    });
}

#[test]
fn history_keys_scroll_the_normal_screen_and_reach_the_program_on_the_alternate_one() {
    with_view(|window, view| {
        let model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let mut receiver = setup(window, &view, model);
        let terminal = update(window, &view, |workspace, _, _| {
            workspace.focused_terminal().expect("the focused terminal")
        });
        let mut output = Vec::new();
        for line in 0..200 {
            output.extend_from_slice(format!("line {line}\r\n").as_bytes());
        }
        window
            .update(|_, cx| terminal.update(cx, |terminal, cx| terminal.feed(&output, false, cx)));
        let behind = |window: &mut VisualTestContext| {
            window.update(|window, cx| {
                window.draw(cx).clear(cx);
                terminal
                    .read(cx)
                    .ui_test_scrollback()
                    .map(|scrollback| scrollback.behind())
            })
        };
        assert_eq!(behind(window), Some(0));
        let sent = press(window, &mut receiver, "shift-pageup");
        assert!(inputs(&sent).is_empty(), "the normal screen scrolls");
        assert!(behind(window).is_some_and(|rows| rows > 0));
        assert!(press(window, &mut receiver, "shift-home").is_empty());
        assert!(press(window, &mut receiver, "shift-end").is_empty());
        assert_eq!(behind(window), Some(0));

        window.update(|_, cx| {
            terminal.update(cx, |terminal, cx| terminal.feed(b"\x1b[?1049h", false, cx))
        });
        let sent = press(window, &mut receiver, "shift-pageup");
        assert_eq!(
            inputs(&sent),
            [b"\x1b[5;2~".to_vec()],
            "the program receives Shift+PageUp"
        );
    });
}

#[test]
fn full_screen_toggles_the_window() {
    with_view(|window, view| {
        let model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let mut receiver = setup(window, &view, model);
        let key = if is_mac(window) { "ctrl-cmd-f" } else { "f11" };
        assert!(!window.update(|window, _| window.is_fullscreen()));
        let sent = press(window, &mut receiver, key);
        assert!(inputs(&sent).is_empty());
        assert!(window.update(|window, _| window.is_fullscreen()));
        press(window, &mut receiver, key);
        assert!(!window.update(|window, _| window.is_fullscreen()));
    });
}

#[test]
fn focus_drawer_moves_the_focus_to_the_shown_row_and_back() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let keys = model
            .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B")], None)
            .unwrap();
        let mut receiver = setup(window, &view, model);
        let focus = modded(window, "e");
        press(window, &mut receiver, &focus);
        update(window, &view, |workspace, window, cx| {
            assert!(workspace.drawer_overlay_open, "the hidden Drawer shows");
            assert!(workspace.drawer_focus.is_focused(window));
            let _ = cx;
        });
        // Down moves to the next row; Enter shows its Screen and returns.
        press(window, &mut receiver, "down");
        assert_eq!(
            window.update(|_, cx| view.read(cx).drawer_focus_row.clone()),
            Some(keys[1].clone())
        );
        let sent = press(window, &mut receiver, "enter");
        // A focused button activates when Enter is released.
        window.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        let sent: Vec<_> = sent
            .into_iter()
            .chain(std::iter::from_fn(|| receiver.try_recv().ok()))
            .collect();
        assert!(sent.iter().any(|command| matches!(
            command.kind(),
            Command::SwitchScreen(key) if *key == keys[1]
        )));
        update(window, &view, |workspace, window, _| {
            assert!(!workspace.drawer_focus.is_focused(window));
            assert!(!workspace.drawer_overlay_open);
        });
        // The same key returns the focus.
        press(window, &mut receiver, &focus);
        assert!(update(window, &view, |workspace, window, _| workspace
            .drawer_focus
            .is_focused(window)));
        press(window, &mut receiver, &focus);
        update(window, &view, |workspace, window, _| {
            assert!(!workspace.drawer_focus.is_focused(window));
            assert!(!workspace.drawer_overlay_open);
        });
    });
}

#[test]
fn new_tab_with_profile_opens_the_focused_groups_picker() {
    with_view(|window, view| {
        let model = model(side_by_side(), no_floats(), &["p0", "p1"], "p1");
        let mut receiver = setup(window, &view, model);
        let key = modded(window, "shift-t");
        let sent = press(window, &mut receiver, &key);
        assert!(inputs(&sent).is_empty());
        assert!(update(window, &view, |workspace, _, _| workspace
            .profile_picker_open_for("right")));
        let sent = press(window, &mut receiver, "escape");
        assert!(inputs(&sent).is_empty(), "Escape closes the picker");
        assert!(update(window, &view, |workspace, _, _| workspace
            .profile_picker
            .is_none()));
        assert_eq!(
            inputs(&press(window, &mut receiver, "x")),
            [b"x".to_vec()],
            "the keyboard returns to the terminal"
        );
    });
}

#[test]
fn close_other_tabs_assesses_the_other_tabs_of_the_group() {
    with_view(|window, view| {
        let model = model(
            tabs(&["p0", "p1", "p2"], "p1"),
            no_floats(),
            &["p0", "p1", "p2"],
            "p1",
        );
        let mut receiver = setup(window, &view, model);
        let sent: Vec<_> = update(window, &view, |workspace, window, cx| {
            workspace.run_command(
                splitty_client_core::keymap::Command::CloseOtherTabs,
                window,
                cx,
            );
            std::iter::from_fn(|| receiver.try_recv().ok()).collect()
        });
        assert!(sent
            .iter()
            .any(|command| matches!(command.kind(), Command::AssessClose { .. })));
    });
}

#[test]
fn move_tab_to_screen_opens_the_chooser_with_the_keyboard_on_it() {
    with_view(|window, view| {
        let model = model(tabs(&["p0", "p1"], "p1"), no_floats(), &["p0", "p1"], "p1");
        let mut receiver = setup(window, &view, model);
        let key = modded(window, "shift-m");
        let sent = press(window, &mut receiver, &key);
        assert!(inputs(&sent).is_empty());
        update(window, &view, |workspace, _, _| {
            let menu = workspace.tab_context_menu.as_ref().expect("the tab menu");
            assert_eq!(menu.source.pane_id, "p1");
            assert!(menu.keyboard_in_transfer(), "the chooser has the keyboard");
        });
        press(window, &mut receiver, "escape");
        press(window, &mut receiver, "escape");
        assert!(update(window, &view, |workspace, _, _| workspace
            .tab_context_menu
            .is_none()));
    });
}

#[test]
fn open_selection_in_viewer_does_nothing_without_a_selection() {
    with_view(|window, view| {
        let model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let mut receiver = setup(window, &view, model);
        let sent: Vec<_> = update(window, &view, |workspace, window, cx| {
            workspace.run_command(
                splitty_client_core::keymap::Command::OpenSelectionInViewer,
                window,
                cx,
            );
            std::iter::from_fn(|| receiver.try_recv().ok()).collect()
        });
        assert!(!sent
            .iter()
            .any(|command| matches!(command.kind(), Command::OpenTextViewer { .. })));
    });
}

#[test]
fn quit_closes_the_window_after_its_assessment() {
    with_view(|window, view| {
        let model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let mut receiver = setup(window, &view, model);
        // The fixture's worker has ended, which would end the app at once.
        let sent: Vec<_> = update(window, &view, |workspace, window, cx| {
            workspace.worker_finished = std::sync::Arc::default();
            workspace.cleanup_complete = std::sync::Arc::default();
            workspace.run_command(splitty_client_core::keymap::Command::Quit, window, cx);
            std::iter::from_fn(|| receiver.try_recv().ok()).collect()
        });
        assert!(sent
            .iter()
            .any(|command| matches!(command.kind(), Command::AssessClose { .. })));
    });
}

#[test]
fn agent_view_preserves_the_terminal_and_does_not_forward_keys() {
    use super::chrome::view_tests::click;
    with_view(|window, view| {
        let mut model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let owner = model.lifecycle_token();
        model
            .source_mut(owner.source_id())
            .unwrap()
            .observe_attached(owner.connection_id(), "s0");
        let mut receiver = setup(window, &view, model);
        let terminal = update(window, &view, |workspace, _, _| {
            workspace.focused_terminal().unwrap()
        });
        assert!(window.debug_bounds("agent-toggle").is_none());
        let toggle = modded(window, "shift-a");
        assert!(inputs(&press(window, &mut receiver, &toggle)).is_empty());
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-panel").is_some());
        assert!(inputs(&press(window, &mut receiver, "a")).is_empty());
        update(window, &view, |workspace, window, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                "not for the PTY".into(),
            ));
            workspace.run_command(super::KeyCommand::Paste, window, cx);
        });
        let sent: Vec<_> = std::iter::from_fn(|| receiver.try_recv().ok()).collect();
        assert!(inputs(&sent).is_empty(), "palette paste reached hidden PTY");
        update(window, &view, |workspace, window, cx| {
            workspace.focus_pane_terminal("p0", window, cx);
            assert!(workspace.focused_terminal().is_none());
            let panel = workspace
                .panes
                .values()
                .find_map(|p| p.agent.clone())
                .unwrap();
            panel.update(cx, |panel, cx| panel.check_draft_isolation(window, cx));
            assert!(workspace.panes.values().any(|pane| pane
                .agent
                .as_ref()
                .is_some_and(|panel| panel.read(cx).has_focus(window, cx))));
        });
        window.update(|_, cx| {
            terminal.update(cx, |terminal, cx| {
                terminal.feed(&b"still running\r\n".repeat(200), false, cx)
            })
        });
        click(window, "agent-back");
        window.update(|window, cx| {
            window.draw(cx).clear(cx);
            let state = terminal.read(cx).ui_test_scrollback().unwrap();
            assert!(state.total > state.rows + 100);
        });
        assert!(window.debug_bounds("agent-panel").is_none());
        assert_eq!(
            terminal,
            update(window, &view, |workspace, _, _| workspace
                .focused_terminal()
                .unwrap())
        );
    });
}

#[test]
fn agent_chat_pastes_images_and_requires_current_session_and_confirmed_storage() {
    use super::agent::TestRequest;
    use super::chrome::view_tests::click;
    use gpui_kit::{ClipboardItem, Image, ImageFormat};
    use splitty_client_core::native_workspace::{FileUpdate, StoreItem};
    with_view(|window, view| {
        let mut model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let owner = model.lifecycle_token();
        model
            .source_mut(owner.source_id())
            .unwrap()
            .observe_attached(owner.connection_id(), "s0");
        let mut receiver = setup(window, &view, model);
        update(window, &view, |workspace, _, cx| {
            workspace.fixture_agents_menu("p0", false, cx)
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-strip").is_some());
        assert!(window.debug_bounds("agents-overview").is_none());
        click(window, "agent-toggle");
        let (panel, mut requests) = update(window, &view, |workspace, window, cx| {
            let panel = workspace
                .panes
                .values()
                .find_map(|p| p.agent.clone())
                .unwrap();
            let requests = panel.update(cx, |panel, cx| panel.fixture_chat(window, cx));
            (panel, requests)
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        let source = owner;
        window.simulate_resize(gpui_kit::size(gpui_kit::px(830.), gpui_kit::px(440.)));
        window.update(|window, cx| window.draw(cx).clear(cx));
        click(window, "agent-latest");
        assert!(window.debug_bounds("agent-user-avatar").is_some());
        window.update(|window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("draft".into()));
            panel.update(cx, |p, cx| p.focus_draft(window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(inputs(&press(window, &mut receiver, "secondary-v")).is_empty());
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "draft"));
        assert!(inputs(&press(window, &mut receiver, "secondary-a backspace")).is_empty());
        let paste = |window: &mut VisualTestContext,
                     receiver: &mut mpsc::Receiver<WorkerCommand>,
                     format,
                     clipboard| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(120, 80, image::Rgba([1, 2, 3, 255]))
                .write_to(&mut bytes, format)
                .unwrap();
            let image = Image::from_bytes(clipboard, bytes.into_inner());
            window.update(|window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_image(&image));
                panel.update(cx, |p, cx| p.focus_draft(window, cx));
                window.draw(cx).clear(cx);
            });
            let commands = press(window, receiver, "secondary-v");
            assert!(inputs(&commands).is_empty());
            assert!(commands
                .iter()
                .all(|c| !matches!(c.kind(), Command::StoreFiles { .. })));
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
            assert!(window.debug_bounds("agent-draft-image").is_some());
            window.update(|_, cx| {
                assert!(panel.read(cx).at_end(), "keep following on composer resize")
            });
        };
        paste(
            window,
            &mut receiver,
            image::ImageFormat::Bmp,
            ImageFormat::Bmp,
        );
        click(window, "agent-remove-image");
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-draft-image").is_none());
        paste(
            window,
            &mut receiver,
            image::ImageFormat::Tiff,
            ImageFormat::Tiff,
        );
        let upload = |window: &mut VisualTestContext,
                      receiver: &mut mpsc::Receiver<WorkerCommand>| {
            click(window, "agent-send");
            let commands: Vec<_> = std::iter::from_fn(|| receiver.try_recv().ok())
                .filter(|c| matches!(c.kind(), Command::StoreFiles { .. } | Command::Input { .. }))
                .collect();
            assert!(inputs(&commands).is_empty());
            assert_eq!(commands.len(), 1);
            let Command::StoreFiles {
                request_id,
                items,
                dropped: false,
                ..
            } = commands[0].kind()
            else {
                panic!("expected a store")
            };
            assert!(
                matches!(items.as_slice(), [StoreItem::Image{extension:"png",bytes}] if bytes.starts_with(b"\x89PNG"))
            );
            *request_id
        };
        let respond = |window: &mut VisualTestContext, event| {
            update(window, &view, |workspace, window, cx| {
                workspace.file_update(event, window, cx)
            });
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        let stored = |request_id| FileUpdate::Stored {
            source,
            request_id,
            paths: vec!["/tmp/test paste.png".into()],
        };
        let id = upload(window, &mut receiver);
        assert!(requests.try_recv().is_err());
        respond(
            window,
            FileUpdate::StoreFailed {
                source,
                request_id: id,
                reason: "disk full".into(),
                needs_update: false,
            },
        );
        assert!(requests.try_recv().is_err());
        assert!(window.debug_bounds("agent-draft-image").is_some());
        let id = upload(window, &mut receiver);
        window.update(|_, cx| panel.update(cx, |p, cx| p.preview_fixture(cx)));
        respond(window, stored(id));
        assert!(requests.try_recv().is_err());
        let mut requests =
            window.update(|window, cx| panel.update(cx, |p, cx| p.fixture_chat(window, cx)));
        window.update(|window, cx| window.draw(cx).clear(cx));
        let id = upload(window, &mut receiver);
        assert!(requests.try_recv().is_err());
        respond(window, stored(id));
        let Ok(TestRequest::Send(target, text, ack)) = requests.try_recv() else {
            panic!("image-only message")
        };
        assert_eq!(target.address.backend(), "fake");
        assert_eq!(text, "Attached images on this host\n/tmp/test paste.png");
        assert!(window.debug_bounds("agent-draft-image").is_none());
        assert!(window.debug_bounds("agent-pending").is_some());
        ack.send(Err("Delivery uncertain")).unwrap();
        window.run_until_parked();
        window.update(|window, cx| {
            panel.update(cx, |p, cx| p.focus_draft(window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(window.debug_bounds("agent-draft-image").is_some());
        let commands = press(window, &mut receiver, "enter");
        assert!(inputs(&commands).is_empty());
        assert!(commands
            .iter()
            .all(|c| !matches!(c.kind(), Command::StoreFiles { .. })));
        assert!(requests.try_recv().is_err());
    });
}

#[test]
fn agent_chat_jumps_to_prompts_and_requires_click_after_uncertain_delivery() {
    use super::agent::TestRequest;
    use super::chrome::view_tests::click;
    use gpui_kit::{point, px, size, ScrollDelta, ScrollEvent};
    with_view(|window, view| {
        let mut model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let owner = model.lifecycle_token();
        model
            .source_mut(owner.source_id())
            .unwrap()
            .observe_attached(owner.connection_id(), "s0");
        let mut receiver = setup(window, &view, model);
        update(window, &view, |workspace, _, cx| {
            workspace.fixture_agents_menu("p0", false, cx)
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-strip").is_some());
        assert!(window.debug_bounds("agents-overview").is_none());
        click(window, "agent-toggle");
        let (panel, mut requests) = update(window, &view, |workspace, window, cx| {
            let panel = workspace
                .panes
                .values()
                .find_map(|p| p.agent.clone())
                .unwrap();
            let requests = panel.update(cx, |panel, cx| panel.fixture_chat(window, cx));
            (panel, requests)
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-thumbnail").is_some());
        click(window, "agent-prompts");
        click(window, "agent-jump");
        window.simulate_resize(size(px(900.), px(420.)));
        window.update(|window, cx| window.draw(cx).clear(cx));
        click(window, "agent-previous");
        window.update(|_, cx| assert_eq!(panel.read(cx).selected_message(), Some("first")));
        window.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.focus_draft(window, cx));
            window.draw(cx).clear(cx);
        });
        click(window, "agent-latest");
        window.update(|window, cx| {
            assert_eq!(panel.read(cx).selected_message(), None);
            panel.update(cx, |panel, cx| panel.focus_draft(window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(inputs(&press(window, &mut receiver, "a alt-up")).is_empty());
        // The last prompt fits at the bottom. Latest must be inert here,
        // even though prompt navigation still has an active selection.
        click(window, "agent-latest");
        window.update(|_, cx| assert_eq!(panel.read(cx).selected_message(), Some("second")));
        let position = window.debug_bounds("agent-thumbnail").unwrap().center();
        window.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(100.))),
            ..Default::default()
        });
        click(window, "agent-latest");
        window.update(|_, cx| assert_eq!(panel.read(cx).selected_message(), None));
        window.simulate_resize(size(px(1000.), px(800.)));
        assert!(inputs(&press(window, &mut receiver, "alt-up alt-up")).is_empty());
        window.update(|_, cx| assert_eq!(panel.read(cx).selected_message(), Some("first")));
        assert!(inputs(&press(window, &mut receiver, "alt-down")).is_empty());
        window.update(|_, cx| assert_eq!(panel.read(cx).selected_message(), Some("second")));
        click(window, "agent-previous");
        window.update(|_, cx| assert_eq!(panel.read(cx).selected_message(), Some("first")));
        click(window, "agent-next");
        window.update(|window, cx| {
            assert_eq!(panel.read(cx).selected_message(), Some("second"));
            panel.update(cx, |panel, cx| panel.focus_draft(window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(inputs(&press(window, &mut receiver, "shift-enter b")).is_empty());
        assert!(requests.try_recv().is_err());
        assert!(inputs(&press(window, &mut receiver, "enter")).is_empty());
        let TestRequest::Send(_, text, reply) = requests.try_recv().unwrap() else {
            panic!("expected message")
        };
        assert_eq!(text, "a\nb");
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-pending").is_some());
        reply.send(Err("Delivery uncertain")).unwrap();
        window.run_until_parked();
        assert!(inputs(&press(window, &mut receiver, "enter enter")).is_empty());
        assert!(requests.try_recv().is_err());
        click(window, "agent-send");
        let Ok(TestRequest::Send(_, retry, ack)) = requests.try_recv() else {
            panic!("explicit retry")
        };
        assert_eq!(retry, text);
        window.update(|window, cx| panel.update(cx, |p, cx| p.focus_draft(window, cx)));
        assert!(inputs(&press(window, &mut receiver, "z")).is_empty());
        ack.send(Err("Delivery uncertain")).unwrap();
        window.run_until_parked();
        let mut preview = window.update(|window, cx| {
            assert_eq!(panel.read(cx).draft_text(cx), "z");
            panel.update(cx, |p, cx| {
                let requests = p.fixture_chat(window, cx);
                p.preview_fixture(cx);
                p.focus_draft(window, cx);
                requests
            })
        });
        assert!(inputs(&press(window, &mut receiver, "enter")).is_empty());
        assert!(preview.try_recv().is_err());
        click(window, "agent-send");
        let Ok(TestRequest::Choose(Some(selected))) = preview.try_recv() else {
            panic!("confirm the preview")
        };
        assert!(
            matches!(preview.try_recv(), Ok(TestRequest::Send(t, msg,_)) if t.address == selected && msg == "z")
        );
    });
}

#[test]
fn agents_menu_jumps_to_an_unlinked_hidden_tab_without_opening_a_chat() {
    use super::chrome::view_tests::click;
    with_view(|window, view| {
        let mut model = model(tabs(&["p0", "p1"], "p0"), no_floats(), &["p0", "p1"], "p0");
        let owner = model.lifecycle_token();
        for session in ["s0", "s1"] {
            model
                .source_mut(owner.source_id())
                .unwrap()
                .observe_attached(owner.connection_id(), session);
        }
        let mut receiver = setup(window, &view, model);
        update(window, &view, |workspace, _, cx| {
            workspace.drawer_visible = false;
            workspace.close_drawer_overlay(cx);
        });
        let overview = if is_mac(window) { "cmd-alt-a" } else { "alt-a" };
        for close_key in [overview, "escape"] {
            assert!(inputs(&press(window, &mut receiver, overview)).is_empty());
            window.update(|window, cx| window.draw(cx).clear(cx));
            assert!(window.debug_bounds("agents-overview").is_some());
            assert!(inputs(&press(window, &mut receiver, close_key)).is_empty());
            window.update(|window, cx| window.draw(cx).clear(cx));
            assert!(
                window.debug_bounds("agents-overview").is_none(),
                "{close_key}"
            );
            update(window, &view, |workspace, _, _| {
                assert!(!workspace.drawer_visible && !workspace.drawer_overlay_open);
            });
        }
        update(window, &view, |workspace, _, cx| {
            workspace.drawer_visible = true;
            workspace.fixture_agents_menu("p1", true, cx);
            // The same pane now hosts a replacement terminal. Ignore the old index.
            workspace
                .panes
                .values_mut()
                .find(|p| p.route.pane_id() == "p1")
                .unwrap()
                .agent_route = Uuid::new_v4().to_string();
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agents-jump").is_none());
        update(window, &view, |workspace, _, cx| {
            workspace.fixture_agents_menu("p1", true, cx);
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        window.update(|window, cx| window.draw(cx).clear(cx));
        click(window, "agents-jump");
        let commands: Vec<_> = std::iter::from_fn(|| receiver.try_recv().ok()).collect();
        assert!(commands
            .iter()
            .any(|c| matches!(c.kind(),Command::Select{pane,..} if pane=="p1")));
        assert!(inputs(&commands).is_empty());
        update(window, &view, |workspace, _, _| {
            assert!(workspace
                .panes
                .values()
                .all(|v| !v.show_agent && v.agent.is_none()));
        });
    });
}

#[test]
fn remote_agent_chat_routes_by_attachment_focuses_delayed_draft_and_expires() {
    use super::chrome::view_tests::click;
    use agentctl_protocol::{Address, ReceiveMode, Session, SessionState, Status};
    use splitty_client_core::{
        agent::{Frame, Hub},
        shell_profiles::{AgentCli, TabProgram},
    };
    use std::time::{Duration, Instant};

    with_view(|window, view| {
        let toggle = modded(window, "shift-a");
        // The real bridge wakes the GPUI scheduler from a separate Tokio thread.
        window.executor().allow_parking();
        let mut model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let (send, wire) = std::sync::mpsc::channel();
        let (hub, stream) =
            Hub::start_remote(move |message| send.send(message).map_err(std::io::Error::other));
        let (screen, terminal) = model
            .ui_test_remote_agent_fixture("ssh.test", 39, hub)
            .unwrap();
        let source = terminal.source_token();
        model.select(model.lifecycle_token(), &screen).unwrap();
        let mut worker = setup(window, &view, model.clone());
        let index = wire.recv_timeout(Duration::from_secs(3)).unwrap();
        let tabs = index["input"]["Index"]["tabs"].as_array().unwrap();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0]["shell"], 39);
        click(window, "shell-profile-trigger-slot");
        click(window, "launch-codex");
        let launch = std::iter::from_fn(|| worker.try_recv().ok())
            .find(|c| matches!(c.kind(), Command::ProfileTab { .. }))
            .expect("remote tab menu sends a launch");
        let Command::ProfileTab {
            program: TabProgram::Agent { launch: agent, .. },
            ..
        } = launch.kind()
        else {
            panic!("expected an agent launcher");
        };
        assert_eq!(agent.cli, AgentCli::Codex);
        assert!(!agent.expert);
        assert_eq!(launch.source_token(), Some(source));
        assert!(window.debug_bounds("agent-toggle").is_none());
        assert!(inputs(&press(window, &mut worker, &toggle)).is_empty());
        let request = wire.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(request["input"]["Open"], 39);
        let panel = window.update(|_, cx| {
            view.read(cx).panes[&terminal.pane_key()]
                .agent
                .clone()
                .unwrap()
        });
        let address = Address::new("codex", "thread").unwrap();
        let mut session = Session::new(address.clone(), SessionState::new(Status::Idle));
        session.can_receive = true;
        session.can_read = true;
        session.receive_mode = Some(ReceiveMode::Inbox);
        let mut frame = Frame {
            sessions: vec![session],
            suggestion: Some(address.clone()),
            ready: true,
            resume_sequence: Some(0),
            ..Default::default()
        };
        let respond = |frame: &Frame| {
            stream
                .event(&serde_json::json!({
                    "type":"agent.event", "route": request["route"],"output":{"Frame":frame}
                }))
                .unwrap()
        };
        let wait_for_draft = |window: &mut VisualTestContext, linked: bool| {
            let start = Instant::now();
            loop {
                window.run_until_parked();
                window.update(|window, cx| window.draw(cx).clear(cx));
                let state = window.update(|window, cx| panel.read(cx).test_draft_state(window, cx));
                if state == (true, linked, true) {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(3),
                    "composer writable, linked, focused: {state:?}, panel {:?}, button {:?}",
                    window.debug_bounds("agent-panel"),
                    window.debug_bounds("agent-send")
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        respond(&frame);
        wait_for_draft(window, false);
        assert!(inputs(&press(window, &mut worker, "a")).is_empty());
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "a"));
        frame.suggestion = None;
        frame.target = Some(
            serde_json::from_value(serde_json::json!({
                "address":address,"process":{"pid":40,"start":123}
            }))
            .unwrap(),
        );
        respond(&frame);
        wait_for_draft(window, true);
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "a"));
        assert!(inputs(&press(window, &mut worker, &toggle)).is_empty());
        assert!(window.debug_bounds("agent-panel").is_none());
        assert_eq!(inputs(&press(window, &mut worker, "x")), [b"x".to_vec()]);
        assert!(inputs(&press(window, &mut worker, &toggle)).is_empty());
        loop {
            let control = wire.recv_timeout(Duration::from_secs(3)).unwrap();
            if control["route"] == request["route"] && control["input"] == "Resume" {
                break;
            }
        }
        // An update in flight before Suspend must not unlock an unverified draft.
        respond(&frame);
        window.run_until_parked();
        assert!(window.debug_bounds("agent-send").is_none());
        frame.resume_sequence = Some(1);
        frame.active_goal = Some(true);
        frame.skills.push(splitty_client_core::agent::Skill {
            token: "$report".into(),
            description: "Summarize test results".into(),
            project: true,
        });
        respond(&frame);
        wait_for_draft(window, true);
        assert!(window.debug_bounds("agent-goal").is_some());
        assert!(inputs(&press(window, &mut worker, "b")).is_empty());
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "ab"));
        assert!(inputs(&press(window, &mut worker, "backspace backspace")).is_empty());
        click(window, "agent-show-commands");
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-commands").is_some());
        assert!(inputs(&press(window, &mut worker, "down tab")).is_empty());
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "/status "));
        assert!(inputs(&press(window, &mut worker, "secondary-a backspace")).is_empty());
        click(window, "agent-show-commands");
        assert!(inputs(&press(window, &mut worker, "r e p")).is_empty());
        click(window, "agent-suggest-$report");
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "$report "));
        assert!(inputs(&press(window, &mut worker, "secondary-a backspace")).is_empty());
        click(window, "agent-show-commands");
        assert!(inputs(&press(window, &mut worker, "m o d enter")).is_empty());
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "/model "));
        // Tab can also complete the argument. Dismiss the choices to keep
        // editing a custom model name. Enter alone must never run it.
        assert!(window.debug_bounds("agent-commands").is_some());
        assert!(inputs(&press(window, &mut worker, "escape enter")).is_empty());
        assert!(window.debug_bounds("agent-panel").is_some());
        click(window, "agent-activity");
        window.update(|window, cx| window.draw(cx).clear(cx));
        click(window, "agent-native-/model");
        window.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some("/model")
            );
        });
        assert!(window.debug_bounds("agent-panel").is_none());
        assert!(inputs(&press(window, &mut worker, &toggle)).is_empty());
        frame.resume_sequence = Some(2);
        frame.active_goal = None;
        respond(&frame);
        wait_for_draft(window, true);
        assert!(window.debug_bounds("agent-goal").is_none());
        assert!(inputs(&press(window, &mut worker, "a")).is_empty());
        click(window, "agent-send");
        window.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some("/model a")
            );
        });
        assert!(window.debug_bounds("agent-panel").is_none());
        let messages: Vec<_> = std::iter::from_fn(|| worker.try_recv().ok()).collect();
        assert!(
            inputs(&messages).is_empty(),
            "Inspecting settings must not write to the PTY"
        );
        for control in wire.try_iter() {
            assert!(control["input"].get("Send").is_none());
        }
        // An older host would drop a manual link when suspended. It sends
        // no fresh frame during these switches. The same draft must be usable.
        assert!(inputs(&press(window, &mut worker, &toggle)).is_empty());
        frame.target = Some(splitty_client_core::agent::Target::manual(address.clone()));
        frame.resume_sequence = None;
        respond(&frame);
        wait_for_draft(window, true);
        assert!(inputs(&press(window, &mut worker, "secondary-a p i n")).is_empty());
        for _ in 0..3 {
            assert!(inputs(&press(window, &mut worker, &toggle)).is_empty());
            assert!(window.debug_bounds("agent-panel").is_none());
            assert!(inputs(&press(window, &mut worker, &toggle)).is_empty());
            wait_for_draft(window, true);
            window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "pin"));
        }
        // A pinned link without selection capability can prepare commands
        // without executing them or switching to the unverified terminal.
        click(window, "agent-model-picker");
        window.update(|window, cx| window.draw(cx).clear(cx));
        click(window, "agent-setting-/model --reasoning=high");
        window.run_until_parked();
        assert_eq!(
            window.read_from_clipboard().unwrap().text().unwrap(),
            "/model --reasoning=high"
        );
        assert!(window.debug_bounds("agent-panel").is_some());
        // A capable host advertises its model/effort pairs. Merely choosing
        // one preserves the draft. Only Apply sends a single typed control.
        frame.models = Some(serde_json::from_value(serde_json::json!({
            "model":"current", "effort":"low",
            "choices":[
                {"id":"current","label":"Original","efforts":["low"],"default_effort":"low"},
                {"id":"next","label":"New","efforts":["medium","high"],"default_effort":"medium"}
            ]
        })).unwrap());
        respond(&frame);
        let start = Instant::now();
        loop {
            window.run_until_parked();
            window.update(|w, c| w.draw(c).clear(c));
            if window.update(|_, cx| panel.read(cx).test_models()) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(5));
        }
        for selector in ["agent-model-picker", "agent-model-1", "agent-effort-1"] {
            click(window, selector);
            window.update(|w, c| w.draw(c).clear(c));
        }
        for control in wire.try_iter() {
            assert!(control["input"].get("SetModel").is_none());
        }
        click(window, "agent-model-apply");
        let requested = loop {
            let cmd = wire.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(cmd["input"].get("Send").is_none());
            if let Some(pair) = cmd["input"].get("SetModel") {
                break pair.clone();
            }
        };
        assert_eq!(requested[1], serde_json::to_value(&frame.target).unwrap());
        assert_eq!(
            requested[2],
            serde_json::json!({"model":"next","effort":"high"})
        );
        stream.event(&serde_json::json!({"type":"agent.event","route":request["route"],"output":{"Ack":[requested[0],{"Ok":null}]}})).unwrap();
        window.run_until_parked();
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "pin"));
        model.disconnect(screen.source_id()).unwrap();
        update(window, &view, |workspace, window, cx| {
            workspace.reconcile(model.clone(), window, cx);
            let pane = &workspace.panes[&terminal.pane_key()];
            assert!(!pane.show_agent && pane.agent.is_none());
        });
        // A legacy reconnect can reuse the same screen, pane and session names.
        let (_, replacement) = model.ui_test_remote_terminal_fixture("ssh.test").unwrap();
        let mut worker = setup(window, &view, model);
        assert!(window.debug_bounds("agent-toggle").is_none());
        assert!(window.debug_bounds("shell-profile-trigger-slot").is_none());
        assert!(inputs(&press(window, &mut worker, &toggle)).is_empty());
        assert!(window.debug_bounds("agent-panel").is_none());
        let sent = press(window, &mut worker, "x");
        assert_eq!(inputs(&sent), [b"x".to_vec()]);
        assert!(sent.iter().any(|command| {
            matches!(command.kind(), Command::Input { route, .. } if route == &replacement)
        }));
    });
}

#[test]
fn agent_chat_selects_plain_and_formatted_passages_and_drags_the_history_thumb() {
    use super::chrome::view_tests::click;
    use gpui_kit::{base::TextSelection, point, px, size, ClipboardItem, Modifiers, MouseButton};

    const PROMPT: &str = "  Keep **literal** indentation\nSecond line";
    const REPLY: &str = "[First](file:///missing) **paragraph** with café\n\nSecond `paragraph` ![image](https://example.invalid/no.png)\n\n| Wofür | Läufe | Zeit | Anteil |\n|---|---|---|---|\n| A long field with enough words to wrap across several lines | 17 | 200 ms | 20% |\n\nAfter the table";

    with_view(|window, view| {
        let mut model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let owner = model.lifecycle_token();
        model
            .source_mut(owner.source_id())
            .unwrap()
            .observe_attached(owner.connection_id(), "s0");
        let mut receiver = setup(window, &view, model);
        update(window, &view, |workspace, _, cx| {
            workspace.fixture_agents_menu("p0", false, cx)
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        click(window, "agent-toggle");
        window.update(|_, cx| {
            cx.http_client().as_fake().replace_handler(|_, _| async {
                panic!("unexpected network request from Markdown");
            });
        });
        let panel = update(window, &view, |workspace, window, cx| {
            let panel = workspace
                .panes
                .values()
                .find_map(|p| p.agent.clone())
                .unwrap();
            panel.update(cx, |panel, cx| {
                panel.fixture_chat(window, cx);
                panel.fixture_text(PROMPT, REPLY, cx);
                panel.focus_draft(window, cx);
            });
            panel
        });
        window.simulate_resize(size(px(740.), px(900.)));
        window.update(|window, cx| window.draw(cx).clear(cx));
        let drag = |window: &mut VisualTestContext, start, end| {
            window.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
            window.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
            window.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        let prompt = window.debug_bounds("agent-body-first").unwrap();
        let reply = window.debug_bounds("agent-body-answer").unwrap();
        let inset = point(px(1.), px(8.));
        let copy = if is_mac(window) { "cmd-c" } else { "ctrl-c" };
        drag(window, prompt.origin + inset, prompt.bottom_right() - inset);
        assert!(inputs(&press(window, &mut receiver, copy)).is_empty());
        assert_eq!(
            window.read_from_clipboard().unwrap().text().unwrap(),
            PROMPT
        );
        drag(
            window,
            prompt.origin + point(px(55.), px(8.)),
            prompt.bottom_left() + point(px(24.), -px(8.)),
        );
        let passage = window.update(TextSelection::selected_text);
        assert!(PROMPT.contains(&passage) && passage.contains('\n'));
        assert!(!passage.starts_with("  Keep") && !passage.ends_with("line"));
        assert!(inputs(&press(window, &mut receiver, copy)).is_empty());
        assert_eq!(
            window.read_from_clipboard().unwrap().text().unwrap(),
            passage
        );
        window.simulate_click(reply.origin + point(px(8.), px(8.)), Modifiers::default());
        assert!(window.opened_url().is_none());

        drag(window, reply.origin + inset, reply.bottom_right() - inset);
        let selected = window.update(TextSelection::selected_text);
        assert!(
            selected.contains("First paragraph with café"),
            "{selected:?}"
        );
        assert!(selected.contains("Second paragraph"), "{selected:?}");
        assert!(
            selected.contains("Wofür") && selected.contains("Läufe"),
            "{selected:?}"
        );
        assert!(
            selected.contains("20%") && selected.contains("After the table"),
            "{selected:?}"
        );
        assert!(!selected.contains("---") && !selected.contains('`'));
        assert!(inputs(&press(window, &mut receiver, copy)).is_empty());
        assert_eq!(
            window.read_from_clipboard().unwrap().text().unwrap(),
            selected
        );

        window.write_to_clipboard(ClipboardItem::new_string("unchanged".into()));
        let target = reply.origin + point(px(60.), px(8.));
        window.simulate_mouse_down(target, MouseButton::Right, Modifiers::default());
        window.simulate_mouse_up(target, MouseButton::Right, Modifiers::default());
        window.simulate_keystrokes("down enter");
        assert_eq!(
            window.read_from_clipboard().unwrap().text().unwrap(),
            selected
        );

        let long = "One more line of the prompt.\n".repeat(36);
        window.simulate_resize(size(px(920.), px(1400.)));
        window.update(|w, cx| {
            panel.update(cx, |panel, cx| panel.fixture_text(&long, "Done", cx));
            w.draw(cx).clear(cx)
        });
        assert!(window.debug_bounds("agent-ellipsis-first").is_some());
        click(window, "agent-copy-first");
        assert_eq!(window.read_from_clipboard().unwrap().text().unwrap(), long);
        for folded in [false, true] {
            click(window, "agent-expand-first");
            window.update(|w, c| w.draw(c).clear(c));
            assert_eq!(
                window.debug_bounds("agent-ellipsis-first").is_some(),
                folded
            );
        }
        window.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.fixture_text(PROMPT, &"A long reply with many lines\n\n".repeat(12), cx);
            })
        });
        window.simulate_resize(size(px(600.), px(480.)));
        window.update(|window, cx| window.draw(cx).clear(cx));
        click(window, "agent-latest");
        window.update(|_, cx| assert!(panel.read(cx).at_end()));
        // A shorter viewport must follow the end only for someone already there.
        let resize = |window: &mut VisualTestContext, height| {
            window.simulate_resize(size(px(600.), px(height)));
            for _ in 0..3 {
                window.update(|w, cx| w.draw(cx).clear(cx));
                window.run_until_parked();
            }
        };
        resize(window, 420.);
        window.update(|_, cx| assert!(panel.read(cx).at_end(), "lost the latest reply"));
        resize(window, 480.);
        let viewport = window.debug_bounds("agent-viewport").unwrap();
        let x = viewport.right() - px(7.);
        assert!(viewport.size.height > px(90.), "{viewport:?}");
        let before = window.debug_bounds("agent-body-answer").unwrap();
        assert!(
            before.size.height > viewport.size.height,
            "{viewport:?} {before:?}"
        );
        drag(
            window,
            point(x, viewport.bottom() - px(10.)),
            point(x, viewport.top() + px(10.)),
        );
        let after = window.debug_bounds("agent-body-answer").unwrap();
        assert!(
            before.top() < after.top(),
            "{before:?} {after:?} {viewport:?}"
        );
        window.update(|_, cx| assert!(!panel.read(cx).at_end()));
        resize(window, 420.);
        resize(window, 480.);
        window.update(|_, cx| assert!(!panel.read(cx).at_end(), "lost the reading position"));
        click(window, "agent-latest");
        window.update(|_, cx| assert!(panel.read(cx).at_end()));

        window.update(|window, _| window.activate_window());
        let anchor = viewport.center();
        window.simulate_mouse_down(anchor, MouseButton::Middle, Modifiers::default());
        window.simulate_mouse_up(anchor, MouseButton::Middle, Modifiers::default());
        assert!(window.debug_bounds("autoscroll-anchor").is_some());
        window.simulate_mouse_move(anchor - point(px(0.), px(65.)), None, Modifiers::default());
        window
            .executor()
            .advance_clock(std::time::Duration::from_millis(100));
        window.run_until_parked();
        window.update(|_, cx| assert!(!panel.read(cx).at_end()));
        assert!(inputs(&press(window, &mut receiver, "escape")).is_empty());
        assert!(window.debug_bounds("autoscroll-anchor").is_none());
    });
}

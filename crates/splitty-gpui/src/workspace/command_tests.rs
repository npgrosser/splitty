//! The keyboard commands that had no key of their own: each runs through
//! the path its pointer control takes.
use crate::workspace::{
    chrome::view_tests::{click, with_view},
    CloseTarget, Command, Destination, FileTab, Update, WorkerCommand,
};
use crate::workspace::{ScreenKey, Workspace};
use gpui_kit::{
    point, px, size, ClipboardItem, Entity, Focusable, KeyUpEvent, Keystroke, Modifiers,
    VisualTestContext,
};
use splitty_client_core::agent::{Age, Frame, Shown};
use splitty_client_core::workspace::{WindowId, WindowWorkspace};
use std::sync::atomic::Ordering;
use tokio::sync::mpsc;
use uuid::Uuid;

/// A local Screen "work" with the given tiled layout and floating groups,
/// the pane `focus` focused.
pub(super) fn model(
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

pub(super) fn tabs(panes: &[&str], active: &str) -> serde_json::Value {
    serde_json::json!({"type":"slot","id":"slot","paneIds":panes,"activePaneId":active})
}

pub(super) fn side_by_side() -> serde_json::Value {
    serde_json::json!({"type":"split","id":"split","axis":"horizontal","sizes":[1,1],"children":[
        {"type":"slot","id":"left","paneIds":["p0"],"activePaneId":"p0"},
        {"type":"slot","id":"right","paneIds":["p1"],"activePaneId":"p1"}
    ]})
}

pub(super) fn no_floats() -> serde_json::Value {
    serde_json::json!([])
}

pub(super) fn setup(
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
pub(super) fn press(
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
pub(super) fn inputs(commands: &[WorkerCommand]) -> Vec<Vec<u8>> {
    commands
        .iter()
        .filter_map(|command| match command.kind() {
            Command::Input { bytes, .. } => Some(bytes.clone()),
            _ => None,
        })
        .collect()
}

/// `keys` with the platform's command modifier in front.
pub(super) fn modded(window: &mut VisualTestContext, keys: &str) -> String {
    let mac = window.update(|_, cx| cx.platform_info().is_mac());
    format!("{}-{keys}", if mac { "cmd" } else { "alt" })
}

fn is_mac(window: &mut VisualTestContext) -> bool {
    window.update(|_, cx| cx.platform_info().is_mac())
}

pub(super) fn update<T>(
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

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn a_screenshot_has_the_window_or_the_focused_pane() {
    use super::screenshot::tests::Draws;
    use futures::FutureExt as _;
    with_view(|window, view| {
        let model = model(tabs(&["p0", "p1"], "p1"), no_floats(), &["p0", "p1"], "p1");
        let _receiver = setup(window, &view, model);
        // The drawer comes to rest.
        pass(window, 1000);
        let pixels = |side: gpui_kit::Pixels, scale: f32| (f32::from(side) * scale).round() as u32;
        let (whole, body) = update(window, &view, |workspace, window, cx| {
            let (room, scale) = (window.viewport_size(), window.scale_factor());
            let (width, height) = (pixels(room.width, scale), pixels(room.height, scale));
            cx.set_global(Draws(width, height, Default::default()));
            let slot = workspace.selected_model().unwrap().slot_for("p1").unwrap();
            let slot = workspace.current_layout_key(slot).unwrap();
            let (slot, header) = (workspace.slot_bounds[&slot], workspace.tab_header_height());
            let body = slot.size.height - header;
            let body = (pixels(slot.size.width, scale), pixels(body, scale));
            ((width, height), body)
        });
        let copied = |window: &mut VisualTestContext| {
            let item = window.read_from_clipboard().unwrap();
            let [gpui_kit::ClipboardEntry::Image(image)] = item.entries() else {
                panic!("a picture")
            };
            let picture = image::load_from_memory(image.bytes()).unwrap();
            window.write_to_clipboard(ClipboardItem::new_string("before".into()));
            (picture.width(), picture.height())
        };
        let mut copies = |command| {
            update(window, &view, |workspace, window, cx| {
                workspace.run_command(command, window, cx);
                assert!(workspace.takes_screenshot(), "the assistant is not in it");
            });
            pass(window, 100);
            update(window, &view, |workspace, _, _| {
                assert!(!workspace.takes_screenshot())
            });
            assert!(window.debug_bounds("file-notice").is_some());
            copied(window)
        };
        assert_eq!(copies(super::KeyCommand::CopyWindowScreenshot), whole);
        let is_body =
            |(width, height): (u32, u32)| width.abs_diff(body.0) < 2 && height.abs_diff(body.1) < 2;
        assert!(is_body(copies(super::KeyCommand::CopyPaneScreenshot)));
        // Two share a frame, and the newer one stays in the clipboard.
        let both = update(window, &view, |workspace, _, cx| {
            use super::KeyCommand::{CopyPaneScreenshot, CopyWindowScreenshot};
            [CopyWindowScreenshot, CopyPaneScreenshot]
                .map(|command| workspace.take_screenshot(command, cx).unwrap())
        });
        pass(window, 100);
        for taken in both {
            assert!(taken.now_or_never().unwrap().is_ok());
        }
        assert!(is_body(copied(window)));
        // The window becomes larger before the frame that it has drawn is there.
        update(window, &view, |workspace, window, cx| {
            let late = std::time::Duration::from_millis(100);
            cx.set_global(Draws(whole.0, whole.1, late));
            let command = super::KeyCommand::CopyPaneScreenshot;
            workspace.run_command(command, window, cx);
        });
        pass(window, 50);
        window.simulate_resize(size(px(1300.), px(900.)));
        pass(window, 60);
        assert!(is_body(copied(window)));
        // A pane behind another tab is not drawn.
        let hidden = update(window, &view, |workspace, _, cx| {
            let pane = workspace.selected_model().unwrap().pane_key("p0");
            workspace.screenshot(Some(pane), cx)
        });
        pass(window, 200);
        assert!(hidden.now_or_never().unwrap().is_err());
    });
}

#[test]
fn a_window_in_full_screen_can_be_restored() {
    with_view(|window, view| {
        let model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let _receiver = setup(window, &view, model);
        let mut fills = |command| {
            update(window, &view, |workspace, window, cx| {
                workspace.run_command(command, window, cx);
                window.is_fullscreen()
            })
        };
        assert!(fills(super::KeyCommand::ToggleFullScreen));
        assert!(!fills(super::KeyCommand::RestoreWindow));
        assert!(!fills(super::KeyCommand::RestoreWindow));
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
        let focus = modded(window, "shift-e");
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

/// viewer-panes, Opening A Viewer: the menu for new tabs opens behind the other
/// tabs, whichever tab it takes the folder from.
#[test]
fn the_file_explorer_of_the_menu_opens_behind_the_other_tabs() {
    with_view(|window, view| {
        let panes = ["p0", "p1", "p2"];
        let mut model = model(tabs(&panes, "p1"), no_floats(), &panes, "p1");
        let source = model.lifecycle_token().source_id();
        model.ui_test_reviews(source);
        let mut receiver = setup(window, &view, model);
        for selector in ["shell-profile-trigger-slot", "file-explorer"] {
            click(window, selector);
            window.update(|window, cx| window.draw(cx).clear(cx));
        }
        let sent: Vec<_> = std::iter::from_fn(|| receiver.try_recv().ok()).collect();
        assert!(sent.iter().any(|command| matches!(command.kind(),
            Command::OpenFile { tab: FileTab::Last, pane, .. } if pane == "p1")));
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
        let screen = CloseTarget::Screen {
            screen: model.shown_key().unwrap().screen_id().to_owned(),
        };
        let mut receiver = setup(window, &view, model);
        // The fixture's worker has ended, which would end the app at once.
        update(window, &view, |workspace, _, _| {
            workspace.worker_finished = std::sync::Arc::default();
            workspace.cleanup_complete = std::sync::Arc::default();
        });
        let mut quits = |pending: Option<(CloseTarget, bool)>| {
            let sent: Vec<_> = update(window, &view, |workspace, window, cx| {
                workspace.pending_close = pending.map(|(target, prompting)| super::PendingClose {
                    plan: workspace
                        .local_model()
                        .unwrap()
                        .assess_close(1, target)
                        .unwrap(),
                    prompting,
                    queued: Default::default(),
                    confirmed: true,
                });
                workspace.run_command(splitty_client_core::keymap::Command::Quit, window, cx);
                std::iter::from_fn(|| receiver.try_recv().ok()).collect()
            });
            sent.iter()
                .any(|command| matches!(command.kind(), Command::AssessClose { .. }))
        };
        assert!(quits(None));
        assert!(
            quits(Some((screen.clone(), false))),
            "a service that stands still never confirms a Screen"
        );
        assert!(!quits(Some((screen, true))), "a question comes first");
        assert!(!quits(Some((CloseTarget::Window, false))));

        // The service ends before it has approved the close, as after a start
        // that failed.
        update(window, &view, |workspace, window, cx| {
            workspace.stopping = std::sync::Arc::default();
            let (worker, mut updates) = mpsc::channel(1);
            let mut ends = |workspace: &mut Workspace| {
                workspace.poll(None, &mut updates, window, cx);
                workspace.stopping.load(Ordering::Acquire)
            };
            assert!(!ends(workspace));
            drop(worker);
            assert!(!ends(workspace), "its cleanup goes on");
            workspace.worker_finished.store(true, Ordering::Release);
            assert!(ends(workspace));

            // The same where the worker goes on to show what is left.
            workspace.stopping = std::sync::Arc::default();
            workspace.worker_finished = std::sync::Arc::default();
            let model = workspace.local_model().unwrap();
            workspace.pending_close = Some(super::PendingClose {
                plan: model.assess_close(1, CloseTarget::Window).unwrap(),
                prompting: false,
                queued: Default::default(),
                confirmed: true,
            });
            let (_worker, mut updates) = mpsc::channel(1);
            workspace.poll(None, &mut updates, window, cx);
            assert!(!workspace.stopping.load(Ordering::Acquire));
            workspace
                .model
                .as_mut()
                .unwrap()
                .ui_test_end_service("ended");
            workspace.poll(None, &mut updates, window, cx);
            assert!(workspace.stopping.load(Ordering::Acquire));
            workspace.stopping = std::sync::Arc::default();
            workspace.request_window_close(window, cx);
            assert!(
                workspace.stopping.load(Ordering::Acquire),
                "without a question"
            );
        });
    });
}

/// The service ends while it is asked what a close would end. A close of the
/// application goes ahead, and one of a tab is forgotten.
#[test]
fn a_close_that_the_service_no_longer_assesses_needs_no_question() {
    use splitty_client_core::keymap::Command as Key;
    for (command, quits) in [(Key::Quit, true), (Key::CloseTab, false)] {
        with_view(|window, view| {
            let mut model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
            let mut receiver = setup(window, &view, model.projection(WindowId::FIRST).unwrap());
            // The fixture's worker has ended.
            update(window, &view, |workspace, window, cx| {
                workspace.stopping = std::sync::Arc::default();
                workspace.worker_finished = std::sync::Arc::default();
                workspace.cleanup_complete = std::sync::Arc::default();
                workspace.run_command(command, window, cx);
            });
            let asked = std::iter::from_fn(|| receiver.try_recv().ok());
            let is_question = |c: &WorkerCommand| matches!(c.kind(), Command::AssessClose { .. });
            assert!(asked.into_iter().any(|command| is_question(&command)));
            model.ui_test_end_service("ended");
            let ended = model.projection(WindowId::FIRST).unwrap();
            let (_worker, mut updates) = mpsc::channel(1);
            update(window, &view, |workspace, window, cx| {
                let update = Update::Workspace(Box::new(ended));
                workspace.poll(Some(update), &mut updates, window, cx);
                assert_eq!(workspace.stopping.load(Ordering::Acquire), quits);
            });
            pass(window, 10_000);
            assert!(!window.has_pending_prompt(), "{command:?}");
            let asks = update(window, &view, |w, _, _| w.pending_close.is_some());
            assert!(!asks, "{command:?}");
        });
    }
}

/// Three tabs are being closed when the user asks to quit, and stays.
#[test]
fn a_cancelled_quit_says_which_tabs_stayed_open() {
    with_view(|window, view| {
        let panes = ["p0", "p1", "p2"];
        let model = model(tabs(&panes, "p0"), no_floats(), &panes, "p0");
        let screen = model.shown_key().unwrap().screen_id().to_owned();
        let _receiver = setup(window, &view, model);
        update(window, &view, |workspace, window, cx| {
            let model = workspace.local_model().unwrap();
            let plan = |target| model.assess_close(1, target).unwrap();
            let [first, second, third] = panes.map(|pane| {
                plan(CloseTarget::Pane {
                    screen: screen.clone(),
                    pane: pane.to_owned(),
                })
            });
            let quit = plan(CloseTarget::Window);
            workspace.pending_close = Some(super::PendingClose {
                plan: first,
                prompting: false,
                queued: [second, third].into(),
                confirmed: true,
            });
            let prompt = super::ClosePrompt {
                title: "Quit",
                detail: "",
                answers: &["Keep open", "Close"],
                saves: Vec::new(),
            };
            workspace.prompt_close(quit, Default::default(), prompt, window, cx);
        });
        window.simulate_prompt_answer("Keep open");
        window.run_until_parked();
        update(window, &view, |workspace, _, _| {
            assert_eq!(workspace.status, "2 tabs stayed open");
            assert!(workspace.pending_close.is_none());
        });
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

/// An agent CLI as its terminal sees it: an input line that echoes text,
/// sends it on Enter and gives way to dialogs. Claude Code unless `codex`.
#[derive(Default)]
pub(super) struct Cli {
    pub(super) codex: bool,
    pub(super) marker: Option<char>,
    pub(super) draft: String,
    pub(super) stash: String,
    pub(super) sent: Vec<String>,
    pub(super) keys: Vec<Vec<u8>>,
    pub(super) dialog: Option<&'static str>,
    /// Opens on the next text, or after some inputs, and takes it.
    surprise: Option<&'static str>,
    calm: usize,
    /// The cursor is in front of the draft.
    pub(super) home: bool,
    /// Claude Code shows only the last rows of a long draft and counts the others.
    pub(super) height: Option<usize>,
    pub(super) has_quit: bool,
    /// Messages wait here while the agent works.
    queue: Option<Vec<String>>,
    /// Somebody types this after the first row was removed.
    typed: Option<&'static str>,
    /// The list of subagents below the line has the keyboard.
    list: bool,
    /// The view of a subagent is open, with a line of its own.
    viewed: bool,
}

/// A background command has ended. Claude Code takes up what waits only as far as
/// this.
const REPORT: &str = "<task-notification>";

impl Cli {
    pub(super) fn screen(&self) -> String {
        let rule = "─".repeat(40);
        let rows = self.draft.split('\n').collect::<Vec<_>>();
        let above = self.height.map_or(0, |n| rows.len().saturating_sub(n));
        let line = rows[above..].join("\r\n  ");
        let home = if self.home { "\r\x1b[2C" } else { "" };
        let kept = match self.stash.is_empty() {
            true => "",
            false => "  draft stashed\r\n",
        };
        let waits = match self.queue.as_deref() {
            None | Some([]) => "",
            Some(_) => "❯ later\r\n  ⎿  Queued · ctrl+enter to send now\r\n",
        };
        match self.dialog {
            None if self.codex => {
                format!("\x1b[2J\x1b[H\r\n› {line}\x1b7\r\n\r\n  ready\x1b8")
            }
            Some(dialog) => {
                format!("\x1b[2J\x1b[H{rule}\r\n {dialog}\r\n ❯ 1. Yes\r\n   2. No\x1b[3;2H")
            }
            None if self.list => format!(
                "\x1b[2J\x1b[H{rule}\r\n❯\u{a0}{line}\r\n{rule}\r\n  enter to view · x to stop\r\n\r\n  ● main\r\n❯ ◯ agent\x1b[7;1H"
            ),
            None if self.viewed => format!(
                "\x1b[2J\x1b[H{rule}\r\n❯\u{a0}{line}\x1b7\r\n{rule}\r\n  ready\r\n\r\n  ◯ main\r\n  ● agent\x1b8"
            ),
            None => {
                let (marker, edge) = match above {
                    0 => (self.marker.unwrap_or('❯'), rule.clone()),
                    _ => (' ', format!("── ↑ {above} more {rule}")),
                };
                format!(
                    "\x1b[2J\x1b[H{waits}{kept}{edge}\r\n{marker}\u{a0}{line}\x1b7\r\n{rule}\r\n  ready\x1b8{home}"
                )
            }
        }
    }

    pub(super) fn paint(&self, window: &mut VisualTestContext, terminal: &Entity<super::Terminal>) {
        window.update(|_, cx| {
            terminal.update(cx, |terminal, cx| {
                terminal.feed(b"\x1b[?2004h", false, cx);
                terminal.feed(self.screen().as_bytes(), false, cx);
            })
        });
    }

    pub(super) fn take(&mut self, bytes: &[u8]) {
        self.keys.push(bytes.to_vec());
        if self.dialog.is_some() {
            self.dialog = None;
            return;
        }
        if self.surprise.is_some() && self.calm == 0 {
            self.dialog = self.surprise.take();
            return;
        }
        self.calm = self.calm.saturating_sub(1);
        match bytes {
            _ if self.list => {
                assert_eq!(bytes, b"\x1b", "a letter is a command in the list");
                self.list = false;
            }
            b"\r" if !self.draft.is_empty() => {
                let message = std::mem::take(&mut self.draft);
                self.queue.as_mut().unwrap_or(&mut self.sent).push(message);
                self.draft = std::mem::take(&mut self.stash);
            }
            b"\x1b[13;5u" => {
                let queue = self.queue.get_or_insert_default();
                let report = queue.iter().position(|m| m == REPORT);
                let taken = queue.drain(..report.unwrap_or(queue.len()));
                self.sent.extend(taken);
                // The report goes to the agent later, in a turn of its own.
                if report.is_some() {
                    queue.remove(0);
                }
            }
            b"\x05" => self.home = false,
            b"\x1b[A" | b"\x1bOA" => {
                let queue = self.queue.as_mut().map(std::mem::take);
                self.draft = queue.unwrap_or_default().join("\n");
            }
            b"\x15" => {
                let start = self.draft.rfind('\n').map_or(0, |at| at + 1);
                let at_start = start == self.draft.len();
                self.draft
                    .truncate(start - usize::from(at_start && start > 0));
                self.draft.push_str(self.typed.take().unwrap_or_default());
            }
            b"\x13" if self.draft.is_empty() => self.draft = std::mem::take(&mut self.stash),
            b"\x13" => self.stash = std::mem::take(&mut self.draft),
            b"\x03" => self.has_quit = std::mem::take(&mut self.draft).is_empty(),
            [first, ..] if *first >= 0x20 || *first == b'\n' => {
                self.draft.push_str(std::str::from_utf8(bytes).unwrap())
            }
            _ => {
                let text = std::str::from_utf8(bytes).unwrap();
                if let Some(path) = text
                    .strip_prefix("\x1b[200~")
                    .and_then(|t| t.strip_suffix("\x1b[201~"))
                {
                    let image = path.ends_with(".png");
                    self.draft.push_str(if image { "[Image #1]" } else { path });
                }
            }
        }
    }

    /// Let the CLI and the chat react to each other for a while.
    pub(super) fn run(
        &mut self,
        window: &mut VisualTestContext,
        receiver: &mut mpsc::Receiver<WorkerCommand>,
        terminal: &Entity<super::Terminal>,
    ) -> Vec<WorkerCommand> {
        let mut others = Vec::new();
        for _ in 0..40 {
            let mut changed = false;
            while let Ok(command) = receiver.try_recv() {
                match command.kind() {
                    Command::Input { bytes, .. } => {
                        self.take(bytes);
                        changed = true;
                    }
                    _ => others.push(command),
                }
            }
            if changed {
                self.paint(window, terminal);
            }
            window
                .executor()
                .advance_clock(std::time::Duration::from_millis(30));
            window.run_until_parked();
        }
        window.update(|window, cx| window.draw(cx).clear(cx));
        others
    }
}

pub(super) type OpenChat = (
    Entity<super::agent::Panel>,
    Entity<super::Terminal>,
    mpsc::Receiver<super::agent::TestRequest>,
);

pub(super) fn open_chat(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    receiver: &mut mpsc::Receiver<WorkerCommand>,
    cli: &mut Cli,
) -> OpenChat {
    use super::chrome::view_tests::click;
    let terminal = update(window, view, |workspace, _, cx| {
        workspace.fixture_agents_menu("p0", false, cx);
        workspace.focused_terminal().unwrap()
    });
    window.update(|window, cx| window.draw(cx).clear(cx));
    assert!(window.debug_bounds("agent-strip").is_some());
    assert!(window.debug_bounds("agents-overview").is_none());
    cli.paint(window, &terminal);
    click(window, "agent-toggle");
    let (panel, requests) = update(window, view, |workspace, window, cx| {
        let panel = workspace
            .panes
            .values()
            .find_map(|p| p.agent.clone())
            .unwrap();
        let requests = panel.update(cx, |panel, cx| panel.fixture_chat(window, cx));
        (panel, requests)
    });
    cli.run(window, receiver, &terminal);
    assert!(cli.keys.is_empty(), "opening a chat types nothing");
    (panel, terminal, requests)
}

pub(super) fn attached_model() -> WindowWorkspace {
    let mut model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
    let owner = model.lifecycle_token();
    model
        .source_mut(owner.source_id())
        .unwrap()
        .observe_attached(owner.connection_id(), "s0");
    model
}

/// As in the app, where the overview can ask about the shell.
pub(super) fn agent_model() -> WindowWorkspace {
    let mut model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
    let source = model.lifecycle_token().source_id();
    model.ui_test_attach(source, "s0", 40).unwrap();
    model
}

/// The program in the terminal tells that it is done.
fn report_done(model: &mut WindowWorkspace) {
    let source = model.lifecycle_token().source_id();
    let status = serde_json::json!({"type":"program_status.changed","id":"status-1",
    "timestamp":1,"sessionId":"s0","paneId":"p0","screenId":"work",
    "status":{"state":"done","updatedAt":1_700_000_000_000_u64},
    "notify":true,"notice":{"kind":"program-status","severity":"success",
        "title":"work: status","setting":"programStatus"}});
    assert!(model.ui_test_program_status(source, &status).unwrap());
}

/// The agent has been quiet since before the chat was opened, by the user or
/// by itself.
#[test]
fn a_new_agent_chat_knows_what_its_terminal_reported_before() {
    for by_itself in [false, true] {
        with_view(|window, view| {
            let mut model = agent_model();
            let owner = model.lifecycle_token();
            let title = serde_json::json!({"type":"mux.screen_snapshot","screen":{
                "id":"work","revision":3,"root":tabs(&["p0"], "p0"),"floating":no_floats(),
                "panes":{"p0":{"id":"p0","sessionId":"s0","title":"check the exporter | shop"}},
                "sessions":{"s0":{"id":"s0","status":"running"}}
            }});
            model
                .source_mut(owner.source_id())
                .unwrap()
                .apply_snapshot(owner.connection_id(), &title)
                .unwrap();
            report_done(&mut model);
            let mut receiver = setup(window, &view, model);
            let panel = if by_itself {
                update(window, &view, |w, _, cx| {
                    w.tab_prefs.agent_chat = Some(true);
                    w.fixture_running(&["p0"], false, cx);
                });
                pass(window, 0);
                chat_of(window, &view, "p0").0.unwrap()
            } else {
                open_chat(window, &view, &mut receiver, &mut Cli::default()).0
            };
            window.update(|_, cx| {
                let (title, state, _) = panel.read(cx).test_facts();
                assert_eq!(title.as_deref(), Some("check the exporter | shop"));
                assert_eq!(state.as_deref(), Some("done"));
            });
        });
    }
}

/// mobile-client, Agents In Both Layouts: the small window has the switch in
/// its header, and the message goes to the shown terminal's agent. A draft
/// outlives the change of the layout.
#[test]
fn a_compact_window_switches_to_the_chat_and_keeps_its_draft() {
    use super::chrome::view_tests::click;
    use gpui_kit::{TouchEvent, TouchId, TouchPhase};
    with_view(|window, view| {
        window.update(|_, cx| {
            cx.set_global(crate::device::RemoteOnly {
                device_key: Some("ecdsa-sha2-nistp256 AAAA test".into()),
            })
        });
        let resize = |window: &mut VisualTestContext, width: f32, height: f32| {
            window.simulate_resize(gpui_kit::size(px(width), px(height)));
            for _ in 0..2 {
                window.update(|window, cx| window.draw(cx).clear(cx));
                window.run_until_parked();
            }
        };
        let mut receiver = setup(window, &view, attached_model());
        resize(window, 412., 892.);
        assert!(window.debug_bounds("compact-layout").is_some());
        assert!(
            window.debug_bounds("agent-toggle").is_none(),
            "no agent yet"
        );
        let terminal = update(window, &view, |workspace, _, cx| {
            workspace.fixture_agents_menu("p0", false, cx);
            workspace.focused_terminal().unwrap()
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        let button = window.debug_bounds("agent-toggle").expect("the switch");
        assert!(button.size.height >= px(44.) && button.size.width >= px(44.));
        assert!(window.debug_bounds("agent-strip").is_none(), "one switch");
        let mut cli = Cli::default();
        cli.paint(window, &terminal);
        click(window, "agent-toggle");
        let (panel, _requests) = update(window, &view, |workspace, window, cx| {
            let panel = workspace
                .panes
                .values()
                .find_map(|pane| pane.agent.clone())
                .unwrap();
            let requests = panel.update(cx, |panel, cx| panel.fixture_chat(window, cx));
            (panel, requests)
        });
        cli.run(window, &mut receiver, &terminal);
        window.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.focus_draft(window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(inputs(&press(window, &mut receiver, "h")).is_empty());
        // A tap on the history leaves the keyboard with the message.
        let history = window.debug_bounds("agent-panel").unwrap().center();
        for phase in [TouchPhase::Started, TouchPhase::Ended] {
            window.simulate_event(TouchEvent {
                id: TouchId(1),
                phase,
                position: history,
                predicted_position: None,
                force: None,
            });
        }
        window.update(|window, cx| assert!(panel.read(cx).test_draft_state(window, cx).2));
        assert!(inputs(&press(window, &mut receiver, "i")).is_empty());

        // Both directions keep the chat, its draft and the keyboard.
        for (width, height, compact) in [(1200., 800., false), (915., 412., true)] {
            resize(window, width, height);
            assert_eq!(window.debug_bounds("compact-layout").is_some(), compact);
            assert!(window.debug_bounds("agent-panel").is_some());
            window.update(|window, cx| {
                let panel = panel.read(cx);
                assert_eq!(panel.draft_text(cx), "hi");
                assert!(panel.has_focus(window, cx));
            });
        }
        window.simulate_keystrokes("enter");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent, ["hi"]);

        click(window, "agent-back");
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-panel").is_none());
        assert_eq!(inputs(&press(window, &mut receiver, "x")), [b"x".to_vec()]);
    });
}

#[test]
fn agent_chat_types_into_its_terminal_and_waits_for_the_record() {
    use super::chrome::view_tests::click;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, mut requests) = open_chat(window, &view, &mut receiver, &mut cli);
        assert!(window.debug_bounds("agent-terminal").is_none());
        window.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.focus_draft(window, cx));
            window.draw(cx).clear(cx);
        });
        // Text waiting in the terminal is put aside and comes back.
        cli.draft = "unsent".into();
        cli.paint(window, &terminal);
        assert!(inputs(&press(window, &mut receiver, "a shift-enter b")).is_empty());
        assert!(cli.keys.is_empty());
        window.simulate_keystrokes("enter");
        window.run_until_parked();
        window.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(panel.read(cx).draft_text(cx), "");
        });
        assert!(window.debug_bounds("agent-pending").is_some());
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent, ["a\nb"]);
        assert_eq!(cli.keys, [&b"\x13"[..], b"a\nb", b"\r"]);
        assert_eq!(cli.draft, "unsent");
        assert!(requests.try_recv().is_err(), "nothing goes to an inbox");
        assert!(window.debug_bounds("agent-pending").is_some());
        window.update(|window, cx| {
            panel.update(cx, |p, cx| p.record_fixture("a\nb", window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(window.debug_bounds("agent-pending").is_none());

        // What comes back can contain the message or be the same text. It was
        // not meant to be sent.
        for unsent in ["do not go yet", "go"] {
            cli.draft = unsent.into();
            cli.paint(window, &terminal);
            cli.run(window, &mut receiver, &terminal);
            window.simulate_keystrokes("g o enter");
            for _ in 0..6 {
                cli.run(window, &mut receiver, &terminal);
            }
            assert_eq!(cli.sent.pop().as_deref(), Some("go"));
            assert_eq!((cli.sent.len(), cli.draft.as_str()), (1, unsent));
            window.update(|window, cx| {
                panel.update(cx, |p, cx| p.record_fixture("go", window, cx));
            });
        }

        // A command runs in the same line and leaves no message behind.
        cli.draft.clear();
        cli.paint(window, &terminal);
        window.simulate_keystrokes("/ m o d e l escape enter");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent.last().map(String::as_str), Some("/model"));
        assert!(window.debug_bounds("agent-pending").is_none());

        // The line vanished between the last look and Enter.
        let keys = cli.keys.len();
        window.update(|_, cx| {
            terminal.update(cx, |t, cx| t.feed(b"\x1b[2J\x1b[H$ ", false, cx));
        });
        window.simulate_keystrokes("l s enter");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.keys.len(), keys, "a shell never gets a message");
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "ls"));
        assert!(window.debug_bounds("agent-terminal").is_some());

        cli.paint(window, &terminal);
        cli.run(window, &mut receiver, &terminal);
        click(window, "agent-send");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent.last().map(String::as_str), Some("ls"));

        window.update(|window, cx| {
            panel.update(cx, |p, cx| p.record_fixture("ls", window, cx));
        });

        // A question opens in the same moment. Enter would answer it.
        cli.surprise = Some("Do you want to proceed?");
        let keys = cli.keys.len();
        window.simulate_keystrokes("g o enter");
        for _ in 0..5 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!(cli.keys[keys..], [b"go".to_vec()]);
        assert!(window.debug_bounds("agent-pending").is_none());
        assert!(window.debug_bounds("agent-terminal").is_some());
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "go"));

        // It may have arrived after all, so a held Enter repeats nothing.
        cli.dialog = None;
        cli.paint(window, &terminal);
        cli.run(window, &mut receiver, &terminal);
        window.simulate_keystrokes("enter");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.keys.len(), keys + 1);
        click(window, "agent-send");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent.last().map(String::as_str), Some("go"));
    });
}

/// agent-session-view, Inspect activity of the selected conversation (A new
/// conversation): its start screen names the model and the effort before the
/// record does, and they are not taken for those of another conversation.
#[test]
fn a_new_conversation_shows_its_model_and_effort() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let show = |window: &mut VisualTestContext, shown| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| p.show_fixture(Some(shown), window, cx));
            });
        };
        let mut start = |window: &mut VisualTestContext, model: &str, hint: &str| {
            let rule = "─".repeat(40);
            let screen = format!(
                "\x1b[2J\x1b[H ▐▛███▛█   Claude Code v2.1.358\r\n▝▜██████▀  {model} · Plan\r\n\r\n{hint}\r\n{rule}\r\n❯\u{a0}\x1b7\r\n{rule}\x1b8"
            );
            window.update(|_, cx| {
                terminal.update(cx, |t, cx| t.feed(screen.as_bytes(), false, cx));
            });
            cli.run(window, &mut receiver, &terminal);
            window.update(|window, cx| window.draw(cx).clear(cx));
            let known = window.update(|_, cx| panel.read(cx).known_context());
            let shown = window.debug_bounds("agent-settings").is_some();
            assert_eq!(shown, known.is_some());
            known.map(|k| (k.model.unwrap(), k.effort.unwrap_or_default()))
        };
        let is = |model: &str, effort: &str| Some((model.to_owned(), effort.to_owned()));
        let all = window.update(|_, cx| panel.read(cx).entries_fixture());
        show(window, Shown::New);
        assert_eq!(start(window, "Opus 5.6", ""), is("Opus 5.6", ""));
        let hint = "◐ medium · /effort";
        assert_eq!(start(window, "Opus 5.6", hint), is("Opus 5.6", "medium"));
        // Claude takes the hint away after some seconds.
        assert_eq!(start(window, "Opus 5.6", ""), is("Opus 5.6", "medium"));
        let set = "Opus 5.6 with max effort";
        assert_eq!(start(window, set, ""), is("Opus 5.6", "max"));
        // One that was stated is not kept once Claude states none any more.
        assert_eq!(start(window, "Opus 5.6", ""), is("Opus 5.6", ""));
        assert_eq!(start(window, "Haiku 5.5", hint), is("Haiku 5.5", "medium"));
        // Another conversation has a setup of its own.
        show(window, Shown::Session);
        assert_eq!(start(window, "Haiku 5.5", ""), None);
        show(window, Shown::New);
        assert_eq!(start(window, "Haiku 5.5", hint), is("Haiku 5.5", "medium"));
        // It gets its address with its first message, before an answer. One that
        // was resumed there has answers.
        let entries = |window: &mut VisualTestContext, count: usize| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let change = |frame: &mut Frame| {
                        let address = frame.sessions[0].address.clone();
                        let process = super::agent::fixture_process(1);
                        let target = serde_json::json!({"address":address, "process":process});
                        frame.target = Some(serde_json::from_value(target).unwrap());
                        frame.shown = Some(Shown::Session);
                        frame.entries = all[..count].to_vec();
                    };
                    p.frame_fixture(change, window, cx);
                });
            });
        };
        entries(window, 1);
        assert_eq!(start(window, "Haiku 5.5", ""), is("Haiku 5.5", "medium"));
        entries(window, 2);
        assert_eq!(start(window, "Haiku 5.5", ""), None);
    });
}

#[test]
fn agent_chat_keeps_all_words_around_an_interrupted_message() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        // A new conversation has no address before its first message.
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.show_fixture(Some(Shown::New), window, cx);
                p.focus_draft(window, cx);
            });
            window.draw(cx).clear(cx);
        });
        let draft = |window: &mut VisualTestContext| {
            window.update(|_, cx| panel.read(cx).draft_text(cx).to_string())
        };
        // Only the first part of a long message is on its way when the agent
        // asks. The rest could contain an answer.
        let long = "a word ".repeat(30) + "y";
        window.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(long.clone())));
        window.simulate_keystrokes("secondary-v");
        cli.surprise = Some("Do you want to proceed?");
        window.simulate_keystrokes("enter");
        // The next message is begun meanwhile.
        window.simulate_keystrokes("n e x");
        for _ in 0..5 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!(cli.keys.len(), 1, "{:?}", cli.keys);
        assert!((100..=128).contains(&cli.keys[0].len()));
        assert_eq!(draft(window), format!("{long}\n\nnex"));
        window.simulate_keystrokes("t");
        assert_eq!(draft(window), format!("{long}\n\nnext"));

        // The conversation gets its address. Repeating still needs a click.
        cli.dialog = None;
        cli.paint(window, &terminal);
        window.update(|window, cx| {
            panel.update(cx, |p, cx| p.show_fixture(Some(Shown::Session), window, cx));
        });
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(draft(window), format!("{long}\n\nnext"));
        window.simulate_keystrokes("enter");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.keys.len(), 1);
        super::chrome::view_tests::click(window, "agent-send");
        for _ in 0..3 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!(cli.sent, [format!("{long}\n\nnext")]);
        assert_eq!(draft(window), "");
    });
}

/// Everything that a message from the chat causes in the terminal.
fn typed_by(cli: &mut Cli, text: &str, meanwhile: &str) -> (Vec<Vec<u8>>, String) {
    typed_with("claude", cli, text, meanwhile)
}

fn typed_with(
    name: &'static str,
    cli: &mut Cli,
    text: &str,
    meanwhile: &str,
) -> (Vec<Vec<u8>>, String) {
    let mut left = String::new();
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, cli);
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                if name != "claude" {
                    p.run_fixture(name, window, cx);
                }
                p.focus_draft(window, cx);
            });
            window.draw(cx).clear(cx);
        });
        cli.run(window, &mut receiver, &terminal);
        window.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.into())));
        window.simulate_keystrokes("secondary-v");
        super::chrome::view_tests::click(window, "agent-send");
        if !meanwhile.is_empty() {
            window.simulate_keystrokes(meanwhile);
        }
        for _ in 0..8 {
            cli.run(window, &mut receiver, &terminal);
        }
        left = window.update(|_, cx| panel.read(cx).draft_text(cx).to_string());
    });
    (std::mem::take(&mut cli.keys), left)
}

#[test]
fn agent_chat_presses_enter_for_its_own_message_only() {
    let enters = |keys: &[Vec<u8>]| keys.iter().filter(|k| *k == b"\r").count();
    // The same words were put aside by hand before. They come back unsent.
    let mut cli = Cli {
        stash: "go".into(),
        ..Cli::default()
    };
    let (keys, left) = typed_by(&mut cli, "go", "");
    assert_eq!((enters(&keys), left.as_str()), (1, ""));
    assert_eq!((cli.sent.len(), cli.draft.as_str()), (1, "go"));

    // An old text behind the cursor looks like a hint.
    let mut cli = Cli {
        marker: Some('>'),
        draft: "€".into(),
        home: true,
        ..Cli::default()
    };
    let (keys, left) = typed_with("agy", &mut cli, "pay £", "");
    assert_eq!((keys, left.as_str()), (vec![b"\x05".to_vec()], "pay £"));

    // A question opens while the chat looks whether it is a hint.
    let mut cli = Cli {
        draft: "Try something".into(),
        home: true,
        surprise: Some("Do you want to proceed?"),
        ..Cli::default()
    };
    let (keys, left) = typed_by(&mut cli, "1", "");
    assert_eq!((keys, left.as_str()), (vec![b"\x05".to_vec()], "1"));
    assert!(cli.dialog.is_some());

    // The second part looks like the first. A question takes it.
    let part = "ab".repeat(64);
    let mut cli = Cli {
        surprise: Some("Do you want to proceed?"),
        calm: 1,
        ..Cli::default()
    };
    let (keys, left) = typed_by(&mut cli, &format!("{part}{part}y"), "");
    assert_eq!(keys.len(), 2);
    assert!(cli.dialog.is_some() && left.ends_with("baby"));

    // A failed command does not take the next words along.
    let mut cli = Cli {
        surprise: Some("Do you want to proceed?"),
        ..Cli::default()
    };
    let (keys, left) = typed_by(&mut cli, "!date", "p w d");
    assert_eq!(keys, [b"!".to_vec()]);
    assert_eq!(left, " !date\n\npwd");
}

/// Claude's list of subagents can have the keyboard, and the view of one has a
/// line of its own. A message goes to the conversation or nowhere.
#[test]
fn a_message_goes_past_the_subagents_of_the_terminal() {
    use super::chrome::view_tests::click;
    let mut cli = Cli {
        list: true,
        ..Cli::default()
    };
    let (keys, left) = typed_by(&mut cli, "go", "");
    assert_eq!(keys, [b"\x1b".to_vec(), b"go".to_vec(), b"\r".to_vec()]);
    assert_eq!(
        (cli.sent.as_slice(), left.as_str()),
        (&["go".to_owned()][..], "")
    );

    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli {
            list: true,
            ..Cli::default()
        };
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let mut in_chat = |window: &mut VisualTestContext, cli: &mut Cli| {
            cli.paint(window, &terminal);
            for _ in 0..2 {
                cli.run(window, &mut receiver, &terminal);
            }
            window.update(|_, cx| panel.read(cx).in_chat())
        };
        assert!(in_chat(window, &mut cli), "the list alone changes nothing");
        cli.list = false;
        cli.viewed = true;
        assert!(
            !in_chat(window, &mut cli),
            "messages would go to the subagent"
        );
        cli.viewed = false;
        assert!(in_chat(window, &mut cli));
        assert!(cli.keys.is_empty());

        // The key that leads out of the list would stop the agent in the line, so
        // it goes out once, whoever needs it.
        cli.list = true;
        assert!(in_chat(window, &mut cli));
        for _ in 0..2 {
            click(window, "agent-sessions");
        }
        assert!(in_chat(window, &mut cli));
        let count = |cli: &Cli, key: &[u8]| cli.keys.iter().filter(|k| *k == key).count();
        assert_eq!(count(&cli, b"\x1b"), 1, "{:?}", cli.keys);

        // Stopping the agent takes both.
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                let busy = |frame: &mut Frame| {
                    frame.sessions[0].state =
                        agentctl_protocol::SessionState::new(agentctl_protocol::Status::Busy);
                };
                p.frame_fixture(busy, window, cx);
            });
        });
        cli.keys.clear();
        cli.list = true;
        assert!(in_chat(window, &mut cli));
        window.update(|_, cx| {
            terminal.update(cx, |t, cx| t.feed(b"\x1b[?2026h", false, cx));
        });
        click(window, "agent-send");
        pass(window, 50);
        window.update(|_, cx| {
            terminal.update(cx, |t, cx| t.feed(b"\x1b[?2026l", false, cx));
        });
        assert!(in_chat(window, &mut cli));
        assert!(
            cli.keys.is_empty(),
            "a partial redraw cannot decide where Escape goes"
        );
        click(window, "agent-send");
        assert!(in_chat(window, &mut cli));
        assert_eq!(cli.keys, [b"\x1b", b"\x1b"]);
        cli.keys.clear();
        click(window, "agent-send");
        assert!(in_chat(window, &mut cli));
        assert_eq!(cli.keys, [b"\x1b"], "nothing to leave");
    });
}

/// The identification can come and go while messages are on their way.
#[test]
fn a_message_that_gets_through_does_not_clear_another_one() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let show = |window: &mut VisualTestContext, shown| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.show_fixture(Some(shown), window, cx);
                    p.focus_draft(window, cx);
                });
                window.draw(cx).clear(cx);
            });
        };
        show(window, Shown::Session);
        cli.surprise = Some("Do you want to proceed?");
        window.simulate_keystrokes("g o enter");
        for _ in 0..3 {
            cli.run(window, &mut receiver, &terminal);
        }
        cli.dialog = None;
        cli.paint(window, &terminal);
        cli.run(window, &mut receiver, &terminal);
        show(window, Shown::New);
        window.simulate_keystrokes("h i enter");
        show(window, Shown::Session);
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent, ["hi"]);
        window.simulate_keystrokes("enter");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent, ["hi"]);
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "go"));
    });
}

/// The command came from the composer, the choice is made in the picker.
#[test]
fn a_picker_that_a_command_opens_has_the_keyboard() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        window.update(|window, cx| panel.update(cx, |p, cx| p.focus_draft(window, cx)));
        for _ in 0..2 {
            cli.surprise = Some("Select model");
            cli.calm = 1;
            cli.keys.clear();
            window.simulate_keystrokes("/ m o d e l escape enter");
            for _ in 0..3 {
                cli.run(window, &mut receiver, &terminal);
            }
            assert!(window.debug_bounds("agent-terminal").is_some());
            assert!(window.debug_bounds("agent-composer").is_none());
            window.simulate_keystrokes("1");
            cli.run(window, &mut receiver, &terminal);
            assert_eq!(cli.keys, [&b"/model"[..], b"\r", b"1"]);
            cli.draft.clear();
            cli.paint(window, &terminal);
            cli.run(window, &mut receiver, &terminal);
        }
    });
}

/// Antigravity has no key that puts its text aside.
#[test]
fn agent_chat_leaves_unsent_text_that_the_agent_cannot_keep() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli {
            marker: Some('>'),
            ..Cli::default()
        };
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        window.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.run_fixture("agy", window, cx);
                panel.focus_draft(window, cx);
            });
            window.draw(cx).clear(cx);
        });
        cli.draft = "unsent".into();
        cli.paint(window, &terminal);
        cli.run(window, &mut receiver, &terminal);
        window.simulate_keystrokes("h i enter");
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.keys.is_empty());
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "hi"));
        assert!(window.debug_bounds("agent-terminal").is_some());

        // Nothing was typed, so the same keys may try again.
        cli.draft.clear();
        cli.paint(window, &terminal);
        cli.run(window, &mut receiver, &terminal);
        window.simulate_keystrokes("enter");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent, ["hi"]);
        assert!(window.debug_bounds("agent-terminal").is_none());
    });
}

#[test]
fn an_unrecognized_screen_allows_reading_but_no_input_to_the_program() {
    use super::chrome::view_tests::click;
    with_view(|window, view| {
        window.update(|_, cx| cx.set_reduce_motion(true));
        let mut chat = Chat::open(window, &view);
        let feed = |window: &mut VisualTestContext, text: &str| {
            window.update(|_, cx| {
                chat.terminal
                    .update(cx, |t, cx| t.feed(text.as_bytes(), false, cx))
            });
            pass(window, 600);
        };
        feed(window, "\x1b[2J\x1b[H\x1b[?25l\r\n❯\u{a0}");
        assert!(window.debug_bounds("agent-terminal").is_some());
        click(window, "agent-read-instead");
        pass(window, 0);
        assert!(window.debug_bounds("agent-terminal").is_none());
        assert!(window.debug_bounds("agent-viewport").is_some());
        window.simulate_keystrokes("n o enter");
        pass(window, 500);
        assert_eq!(chat.text(window), "no");
        let commands: Vec<_> = std::iter::from_fn(|| chat.receiver.try_recv().ok()).collect();
        assert!(inputs(&commands).is_empty());
        // A redraw split across two reads must not reopen what was hidden.
        feed(window, "\x1b[?2026h\x1b[2J\x1b[Hworking");
        assert!(window.debug_bounds("agent-terminal").is_none());
        feed(window, "\x1b[?2026l");
        assert!(window.debug_bounds("agent-terminal").is_none());
        click(window, "agent-read-instead");
        pass(window, 0);
        assert!(window.debug_bounds("agent-terminal").is_some());
        // A redraw with the editor and status line, without either rule.
        feed(window, "\x1b[2J\x1b[H\r\n❯\u{a0}continue\r\n\r\n  [Sonnet 5] | task\r\n  (shift+tab to cycle)\x1b[2;3H");
        assert!(window.debug_bounds("agent-terminal").is_none());
        assert!(window.debug_bounds("agent-call").is_none());
        assert_eq!(chat.text(window), "no");
        chat.cli.dialog = Some("Do you want to proceed?");
        chat.cli.paint(window, &chat.terminal);
        chat.run(window);
        assert!(window.debug_bounds("agent-terminal").is_some());
        assert!(window.debug_bounds("agent-read-instead").is_none());
        assert!(chat.cli.keys.is_empty());
    });
}

#[test]
fn agent_chat_shows_the_terminal_while_the_agent_asks() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        window.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.focus_draft(window, cx));
            window.draw(cx).clear(cx);
        });
        let rows =
            window.update(|_, cx| terminal.update(cx, |t, _| t.screen().unwrap().rows.len()));
        cli.dialog = Some("Do you want to proceed?");
        cli.paint(window, &terminal);
        let resized = cli.run(window, &mut receiver, &terminal);
        assert!(window.debug_bounds("agent-call").is_some());
        assert!(window.debug_bounds("agent-terminal").is_some());
        assert!(window.debug_bounds("agent-send").is_none());
        // The program keeps its size. Its dialog must not be drawn anew.
        assert!(resized.iter().all(|c| match c.kind() {
            Command::ResizePane { rows: now, .. } => usize::from(*now) == rows,
            _ => true,
        }));
        window.update(|_, cx| {
            let now = terminal.update(cx, |t, _| t.screen().unwrap().rows.len());
            assert_eq!(now, rows);
        });
        // The keyboard is where the question is, and returns to the chat.
        window.simulate_keystrokes("1");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.keys, [b"1".to_vec()]);
        assert!(window.debug_bounds("agent-call").is_none());
        assert!(window.debug_bounds("agent-send").is_some());
        assert!(inputs(&press(window, &mut receiver, "x")).is_empty());
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "x"));

        // A question must not pull the keyboard away from a half-written text.
        cli.dialog = Some("Which format?");
        cli.paint(window, &terminal);
        cli.run(window, &mut receiver, &terminal);
        assert!(window.debug_bounds("agent-call").is_some());
        assert!(window.debug_bounds("agent-terminal").is_some());
        let keys = cli.keys.len();
        // The chat hears of the same dialog twice: status and missing line.
        window.simulate_keystrokes("secondary-a backspace");
        window.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.lose_fixture(cx));
            window.draw(cx).clear(cx);
        });
        window.simulate_keystrokes("x");
        window.simulate_keystrokes("1 enter");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.keys.len(), keys, "no word answers the question");
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "x1"));
        // Not even the first one after all others were deleted.
        window.simulate_keystrokes("secondary-a backspace");
        cli.run(window, &mut receiver, &terminal);
        assert!(window.debug_bounds("agent-composer").is_some());
        window.simulate_keystrokes("y 1");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.keys.len(), keys);
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "y1"));
        cli.dialog = None;
        cli.paint(window, &terminal);
        cli.run(window, &mut receiver, &terminal);
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "y1"));
        window.simulate_keystrokes("secondary-a backspace");

        // The session list belongs to the terminal, line or not.
        window.update(|window, cx| {
            panel.update(cx, |p, cx| p.show_fixture(Some(Shown::List), window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(window.debug_bounds("agent-terminal").is_some());
        assert!(window.debug_bounds("agent-send").is_none());
        // A smaller pane counts at once. The top of the list would be out of
        // sight otherwise. The terminal alone has the same size again.
        let sizes = |commands: &[WorkerCommand]| {
            let of = |c: &WorkerCommand| match c.kind() {
                Command::ResizePane { cols, rows, .. } => Some((*cols, *rows)),
                _ => None,
            };
            commands.iter().filter_map(of).collect::<Vec<_>>()
        };
        let whole = window.update(|window, _| window.viewport_size());
        window.simulate_resize(gpui_kit::size(whole.width, whole.height * 0.6));
        let mut resized = cli.run(window, &mut receiver, &terminal);
        window
            .executor()
            .advance_clock(std::time::Duration::from_secs(2));
        resized.extend(cli.run(window, &mut receiver, &terminal));
        let small = *sizes(&resized).last().expect("the pane reports its size");
        assert!(usize::from(small.1) < rows, "{small:?} of {rows}");
        let toggle = modded(window, "shift-a");
        for _ in 0..2 {
            let mut same = press(window, &mut receiver, &toggle);
            window
                .executor()
                .advance_clock(std::time::Duration::from_secs(2));
            same.extend(press(window, &mut receiver, "f5"));
            let same = sizes(&same);
            assert!(same.iter().all(|size| *size == small), "{same:?}");
        }
        window.update(|window, cx| {
            panel.update(cx, |p, cx| p.show_fixture(Some(Shown::Nothing), window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(window.debug_bounds("agent-terminal").is_some());
        assert!(window.debug_bounds("agent-send").is_none());
        // The composer had the keyboard and is gone. Shortcuts still work.
        let toggle = modded(window, "shift-a");
        assert!(inputs(&press(window, &mut receiver, &toggle)).is_empty());
        assert!(window.debug_bounds("agent-panel").is_none());
        let typed = press(window, &mut receiver, "x");
        assert_eq!(inputs(&typed), [b"x".to_vec()]);
    });
}

/// The program behind a chat has the size of its pane before anybody sees it,
/// and a question changes nothing about it.
#[test]
fn a_terminal_behind_its_chat_has_the_size_of_its_pane() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let whole = window.update(|window, _| window.viewport_size());
        let resize = |window: &mut VisualTestContext, part: f32| {
            window.simulate_resize(gpui_kit::size(whole.width * part, whole.height * part));
        };
        let sizes = |window: &mut VisualTestContext,
                     receiver: &mut mpsc::Receiver<WorkerCommand>| {
            for _ in 0..3 {
                pass(window, 1000);
            }
            let sent = std::iter::from_fn(|| receiver.try_recv().ok());
            let size = sent.filter_map(|c| match c.kind() {
                Command::ResizePane { cols, rows, .. } => Some((*cols, *rows)),
                _ => None,
            });
            size.collect::<Vec<_>>()
        };
        resize(window, 0.9);
        let large = *sizes(window, &mut receiver).last().unwrap();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        window.update(|window, cx| {
            // With the bar above the terminal alone.
            panel.update(cx, |p, cx| p.show_fixture(Some(Shown::Session), window, cx));
        });
        sizes(window, &mut receiver);

        resize(window, 0.7);
        let behind = sizes(window, &mut receiver);
        assert!(window.debug_bounds("agent-terminal").is_none());
        let small = *behind.last().expect("the pane reports its size");
        assert!(
            small.0 < large.0 && small.1 < large.1,
            "{small:?} {large:?}"
        );

        cli.dialog = Some("Do you want to proceed?");
        cli.paint(window, &terminal);
        assert_eq!(sizes(window, &mut receiver), []);
        assert!(window.debug_bounds("agent-terminal").is_some());
        update(window, &view, |w, window, cx| {
            w.toggle_focused_agent(window, cx)
        });
        let alone = sizes(window, &mut receiver);
        assert!(alone.iter().all(|size| *size == small), "{alone:?}");
    });
}

/// An older host does not say that it cannot tell.
#[test]
fn an_unknown_conversation_takes_messages_and_offers_histories() {
    use super::chrome::view_tests::click;
    for shown in [Some(Shown::Unclear), None] {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, terminal, mut requests) = open_chat(window, &view, &mut receiver, &mut cli);
            window.update(|window, cx| {
                panel.update(cx, |p, cx| p.show_fixture(shown, window, cx));
                window.draw(cx).clear(cx);
            });
            // Mostly the answer follows at once. No choice flashes up before.
            assert!(window.debug_bounds("agent-candidate").is_none());
            window
                .executor()
                .advance_clock(std::time::Duration::from_secs(3));
            cli.run(window, &mut receiver, &terminal);
            for key in ["h", "i", "enter"] {
                window.simulate_keystrokes(key);
            }
            cli.run(window, &mut receiver, &terminal);
            assert_eq!(cli.sent, ["hi"], "{shown:?}");
            // The choice is about the history on display and types nothing.
            let typed = cli.keys.len();
            while requests.try_recv().is_ok() {}
            window
                .executor()
                .advance_clock(std::time::Duration::from_secs(20));
            cli.run(window, &mut receiver, &terminal);
            click(window, "agent-candidate");
            cli.run(window, &mut receiver, &terminal);
            assert!(matches!(
                requests.try_recv(),
                Ok(super::agent::TestRequest::Choose(Some(address))) if address.id() == "test"
            ));
            assert_eq!(cli.keys.len(), typed);
        });
    }
}

#[test]
fn agent_chat_takes_text_after_a_click_beside_its_field() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let draft = |window: &mut VisualTestContext| {
            window.update(|_, cx| panel.read(cx).draft_text(cx).to_string())
        };
        // The box around the field belongs to it.
        let composer = window.debug_bounds("agent-composer").unwrap();
        let edge = composer.bottom_left() + point(px(160.), px(-6.));
        window.simulate_click(edge, Modifiers::default());
        // A software keyboard corrects prose here, unlike in a terminal.
        window.update(|_, cx| {
            let keyboard = panel.read(cx).test_draft_keyboard(cx);
            assert!(keyboard.autocorrect && keyboard.suggestions);
        });
        assert!(inputs(&press(window, &mut receiver, "a")).is_empty());
        assert_eq!(draft(window), "a");
        // The history takes the click, but nothing there takes text.
        let header = window.debug_bounds("agent-panel").unwrap();
        let blank = header.origin + point(px(6.), header.size.height * 0.5);
        window.simulate_click(blank, Modifiers::default());
        window.update(|window, cx| {
            let (_, _, focused) = panel.read(cx).test_draft_state(window, cx);
            assert!(!focused);
        });
        assert!(inputs(&press(window, &mut receiver, "b")).is_empty());
        press(window, &mut receiver, "c");
        assert_eq!(draft(window), "abc");
        window.simulate_click(blank, Modifiers::default());
        window.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(" pasted".into())));
        press(window, &mut receiver, "secondary-v");
        assert_eq!(draft(window), "abc pasted");
    });
}

#[test]
fn agent_chat_attaches_images_after_confirmed_storage() {
    use super::chrome::view_tests::click;
    use gpui_kit::{ClipboardItem, Image, ImageFormat};
    use splitty_client_core::native_workspace::{FileUpdate, StoreItem};
    with_view(|window, view| {
        let model = attached_model();
        let source = model.lifecycle_token();
        let mut receiver = setup(window, &view, model);
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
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
        let stores = |commands: &[WorkerCommand]| {
            let stores = commands
                .iter()
                .filter(|c| matches!(c.kind(), Command::StoreFiles { .. }));
            stores.map(|_| ()).collect::<Vec<_>>()
        };
        let paste = |window: &mut VisualTestContext,
                     receiver: &mut mpsc::Receiver<WorkerCommand>,
                     format,
                     clipboard| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(1200, 800, image::Rgba([1, 2, 3, 255]))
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
        // It opens at the size that it keeps once the file is there.
        let scale = |window: &mut VisualTestContext| {
            window
                .update(|_, cx| panel.read(cx).picture_state())
                .unwrap()
                .0
        };
        let tile = window.debug_bounds("agent-draft-image").unwrap().center();
        window.simulate_click(tile, gpui_kit::Modifiers::default());
        let first = scale(window);
        pass(window, 2000);
        assert_eq!(scale(window), first);
        window.simulate_keystrokes("escape");
        window.run_until_parked();

        // Its mark in the text goes and comes back as a whole.
        let draft = |window: &mut VisualTestContext| {
            window.update(|_, cx| panel.read(cx).draft_text(cx).to_string())
        };
        assert_eq!(draft(window), "[Image #1] ");
        assert!(window.debug_bounds("agent-draft-mark").is_some());
        // The picture goes and comes back with it.
        press(window, &mut receiver, "backspace");
        press(window, &mut receiver, "backspace");
        assert_eq!(draft(window), "");
        assert!(window.debug_bounds("agent-draft-image").is_none());
        assert!(stores(&press(window, &mut receiver, "enter")).is_empty());
        press(window, &mut receiver, "secondary-z");
        press(window, &mut receiver, "secondary-z");
        assert_eq!(draft(window), "[Image #1] ");
        assert!(window.debug_bounds("agent-draft-mark").is_some());
        assert!(window.debug_bounds("agent-draft-image").is_some());
        press(window, &mut receiver, "secondary-a secondary-x");
        assert!(window.debug_bounds("agent-draft-image").is_none());
        press(window, &mut receiver, "secondary-v");
        assert!(window.debug_bounds("agent-draft-image").is_some());
        // Without the first of two the other one goes out, as the first.
        paste(
            window,
            &mut receiver,
            image::ImageFormat::Bmp,
            ImageFormat::Bmp,
        );
        // A mark from the clipboard is ordinary text.
        press(window, &mut receiver, "home");
        for _ in "[Image #1] ".chars() {
            press(window, &mut receiver, "delete");
        }
        assert_eq!(draft(window), "[Image #2] ");
        window.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                assert_eq!(panel.draft_numbers(), [2]);
                panel.arrange_fixture(window, cx);
                assert_eq!(panel.draft_numbers(), [1]);
            });
            window.draw(cx).clear(cx);
        });
        assert_eq!(draft(window), "[Image #1] ");

        // A number stays with its picture. The button takes out the first of
        // three while the second is in the clipboard and the third deleted.
        for _ in 0..2 {
            paste(
                window,
                &mut receiver,
                image::ImageFormat::Bmp,
                ImageFormat::Bmp,
            );
        }
        let keys =
            |window: &mut VisualTestContext| window.update(|_, cx| panel.read(cx).draft_keys());
        let second = keys(window)[1].clone();
        press(window, &mut receiver, "end backspace backspace");
        press(window, &mut receiver, "shift-left shift-left secondary-x");
        assert_eq!(draft(window), "[Image #1] ");
        click(window, "agent-remove-image");
        assert!(keys(window).is_empty());
        press(window, &mut receiver, "secondary-v");
        assert_eq!(keys(window), [second]);
        window.update(|window, cx| window.draw(cx).clear(cx));

        // Undo beyond the pictures that are kept brings back no other one.
        press(window, &mut receiver, "secondary-a backspace");
        for n in 4..=8 {
            paste(
                window,
                &mut receiver,
                image::ImageFormat::Bmp,
                ImageFormat::Bmp,
            );
            assert_eq!(draft(window), format!("[Image #{n}] "));
            if n < 8 {
                press(window, &mut receiver, "secondary-a backspace");
            }
        }
        let last = keys(window);
        while !draft(window).contains("[Image #4]") {
            press(window, &mut receiver, "secondary-z");
            assert!(draft(window).contains("[Image #8]") || keys(window) != last);
        }
        press(window, &mut receiver, "secondary-a backspace");
        paste(
            window,
            &mut receiver,
            image::ImageFormat::Bmp,
            ImageFormat::Bmp,
        );

        click(window, "agent-remove-image");
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-draft-image").is_none());
        assert!(window.debug_bounds("agent-draft-mark").is_none());
        window.update(|_, cx| assert_eq!(panel.read(cx).picture_state(), None));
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
            // The message is in the chat, whatever its pictures still need.
            window.update(|window, cx| {
                window.draw(cx).clear(cx);
                assert_eq!(panel.read(cx).draft_text(cx), "");
            });
            assert!(window.debug_bounds("agent-pending").is_some());
            assert!(window.debug_bounds("agent-draft-image").is_none());
            assert!(!items.is_empty() && items.iter().all(|item| {
                matches!(item, StoreItem::Image{extension:"png",bytes} if bytes.starts_with(b"\x89PNG"))
            }));
            *request_id
        };
        let respond = |window: &mut VisualTestContext, event| {
            update(window, &view, |workspace, window, cx| {
                workspace.file_update(event, window, cx)
            });
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        let id = upload(window, &mut receiver);
        // A picture that is deleted meanwhile stays so when the message is
        // back.
        paste(
            window,
            &mut receiver,
            image::ImageFormat::Bmp,
            ImageFormat::Bmp,
        );
        press(window, &mut receiver, "secondary-a backspace");
        respond(
            window,
            FileUpdate::StoreFailed {
                source,
                request_id: id,
                reason: "disk full".into(),
                needs_update: false,
            },
        );
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.keys.is_empty());
        assert_eq!(keys(window).len(), 1);
        assert!(window.debug_bounds("agent-draft-image").is_some());
        assert!(window.debug_bounds("agent-pending").is_none());
        let stored = |request_id| FileUpdate::Stored {
            source,
            request_id,
            paths: vec!["/tmp/test paste.png".into()],
        };
        let path = b"\x1b[200~/tmp/test paste.png\x1b[201~";
        // A question takes the path. Enter would answer it.
        cli.surprise = Some("Do you want to proceed?");
        let id = upload(window, &mut receiver);
        respond(window, stored(id));
        for _ in 0..4 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!(cli.keys, [path.to_vec()]);
        cli.dialog = None;
        cli.paint(window, &terminal);
        cli.run(window, &mut receiver, &terminal);
        assert!(window.debug_bounds("agent-draft-image").is_some());
        let send = window.debug_bounds("agent-send").unwrap();
        let bottom = window.update(|window, _| window.viewport_size().height);
        assert!(send.bottom() <= bottom, "the composer stays in sight");
        cli.keys.clear();
        // It may have arrived. New words do not change that.
        let sent = press(window, &mut receiver, "x");
        assert!(inputs(&sent).is_empty());
        for command in press(window, &mut receiver, "enter") {
            assert!(!matches!(command.kind(), Command::StoreFiles { .. }));
        }
        press(window, &mut receiver, "backspace");

        let id = upload(window, &mut receiver);
        respond(window, stored(id));
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.keys, [&path[..], b"\r"]);
        assert_eq!(cli.sent, ["[Image #1]"]);
        assert!(window.debug_bounds("agent-draft-image").is_none());
        assert!(window.debug_bounds("agent-pending").is_some());
        window.update(|window, cx| {
            panel.update(cx, |p, cx| p.record_fixture("[Image #1]", window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(window.debug_bounds("agent-pending").is_none());

        // Pictures named in another order go out with the first click.
        for _ in 0..2 {
            paste(
                window,
                &mut receiver,
                image::ImageFormat::Bmp,
                ImageFormat::Bmp,
            );
        }
        window.update(|_, cx| {
            let text = "compare [Image #2] to [Image #1]";
            cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
        });
        press(window, &mut receiver, "secondary-a secondary-v");
        cli.keys.clear();
        let request_id = upload(window, &mut receiver);
        // The next one can be written and sent meanwhile. It waits.
        assert!(inputs(&press(window, &mut receiver, "o k enter")).is_empty());
        respond(
            window,
            FileUpdate::Stored {
                source,
                request_id,
                paths: vec!["/tmp/b.png".into(), "/tmp/a.png".into()],
            },
        );
        for _ in 0..4 {
            cli.run(window, &mut receiver, &terminal);
        }
        for _ in 0..4 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!(cli.sent.len(), 3, "{:?}", cli.keys);
        assert_eq!(cli.sent[2], "ok");
        let keys = String::from_utf8(cli.keys.concat()).unwrap();
        assert!(keys.find("/tmp/b.png") < keys.find(" to "), "{keys}");
        window.update(|window, cx| {
            for sent in &cli.sent[1..] {
                panel.update(cx, |p, cx| p.record_fixture(sent, window, cx));
            }
            window.draw(cx).clear(cx);
        });

        // Who goes on meanwhile gets the message back. The terminal gets
        // nothing, whatever it shows by then.
        for case in ["hidden", "other", "unclear", "off"] {
            paste(
                window,
                &mut receiver,
                image::ImageFormat::Bmp,
                ImageFormat::Bmp,
            );
            cli.keys.clear();
            let show = |window: &mut VisualTestContext, shown| {
                window.update(|window, cx| {
                    panel.update(cx, |p, cx| p.show_fixture(Some(shown), window, cx));
                });
                pass(window, 0);
            };
            let stays = matches!(case, "hidden" | "off");
            if !stays {
                show(window, Shown::New);
                let images = window.update(|_, cx| panel.read(cx).draft_text(cx));
                assert_eq!(images, "", "each conversation has its draft");
                paste(
                    window,
                    &mut receiver,
                    image::ImageFormat::Bmp,
                    ImageFormat::Bmp,
                );
            }
            let id = upload(window, &mut receiver);
            let switch = |window: &mut VisualTestContext| {
                update(window, &view, |w, window, cx| {
                    w.toggle_focused_agent(window, cx)
                });
                pass(window, 0);
            };
            let integrate = |window: &mut VisualTestContext, on: bool| {
                update(window, &view, |w, _, cx| {
                    w.tab_prefs.agents = on;
                    w.agents_switched(cx);
                });
                pass(window, 0);
            };
            match case {
                "hidden" => switch(window),
                "off" => integrate(window, false),
                _ => show(window, Shown::List),
            }
            match case {
                "other" => show(window, Shown::Session),
                "unclear" => show(window, Shown::Unclear),
                _ => {}
            }
            respond(window, stored(id));
            pass(window, 100);
            for _ in 0..3 {
                cli.run(window, &mut receiver, &terminal);
            }
            assert!(cli.keys.is_empty(), "{case}: {:?}", cli.keys);
            if case == "off" {
                integrate(window, true);
            }
            if stays {
                switch(window);
            }
            show(window, Shown::Session);
            assert!(window.debug_bounds("agent-pending").is_none());
            assert!(window.debug_bounds("agent-draft-image").is_some());
            while window.debug_bounds("agent-draft-image").is_some() {
                click(window, "agent-remove-image");
                window.update(|window, cx| window.draw(cx).clear(cx));
            }
        }

        // The first of two pictures says nothing about the second.
        for _ in 0..2 {
            paste(
                window,
                &mut receiver,
                image::ImageFormat::Bmp,
                ImageFormat::Bmp,
            );
        }
        cli.keys.clear();
        cli.surprise = Some("Do you want to proceed?");
        cli.calm = 1;
        let request_id = upload(window, &mut receiver);
        let mut paths: Vec<String> = vec!["/tmp/test paste.png".into()];
        paths.push(paths[0].clone());
        respond(
            window,
            FileUpdate::Stored {
                source,
                request_id,
                paths,
            },
        );
        for _ in 0..4 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!(cli.keys, [&path[..], &path[..]]);
        assert!(cli.dialog.is_some());
    });
}

#[test]
fn a_code_block_copies_its_code() {
    use super::chrome::view_tests::click;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, ..) = open_chat(window, &view, &mut receiver, &mut cli);
        let reply =
            "Run this:\n\n```sh\necho one\necho two\n```\n\nThen wait:\n\n```\nsleep 1\n```";
        window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_text("How?", reply, cx)));
        pass(window, 0);
        pass(window, 0);
        click(window, "agent-copy-code-echo one\necho two");
        // Without the last line end, which a shell would take for Enter.
        let copied = window.read_from_clipboard().unwrap().text().unwrap();
        assert_eq!(copied, "echo one\necho two");
        // Only this block says so, and only as long as it is what was copied.
        window.update(|window, cx| window.draw(cx).clear(cx));
        let first = "agent-copied-code-echo one\necho two";
        assert!(window.debug_bounds(first).is_some());
        assert!(window.debug_bounds("agent-copy-code-sleep 1").is_some());
        let longer = reply.replace("two", "two three");
        window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_text("How?", &longer, cx)));
        pass(window, 0);
        pass(window, 0);
        let grown = "agent-copy-code-echo one\necho two three";
        assert!(window.debug_bounds(grown).is_some());
        assert!(inputs(&press(window, &mut receiver, "x")).is_empty());
    });
}

#[test]
fn a_summary_is_marked_as_one() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, ..) = open_chat(window, &view, &mut receiver, &mut cli);
        assert!(window.debug_bounds("agent-summary-answer").is_none());
        window.update(|window, cx| {
            panel.update(cx, |p, cx| p.summary_fixture(window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(window.debug_bounds("agent-summary-answer").is_some());
        assert!(window.debug_bounds("agent-summary-peer").is_none());
    });
}

/// The chat of a pane, if it has one, and its terminal.
fn chat_of(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    pane: &str,
) -> (Option<Entity<super::agent::Panel>>, Entity<super::Terminal>) {
    update(window, view, |workspace, _, _| {
        let mut panes = workspace.panes.values();
        let pane = panes.find(|p| p.route.pane_id() == pane).unwrap();
        (pane.agent.clone(), pane.terminal.clone())
    })
}

/// A current host found the conversation in the terminal.
pub(super) fn found(frame: &mut Frame) {
    use agentctl_protocol::{Address, Session, SessionState, Status};
    if frame.sessions.is_empty() {
        let address = Address::new("claude", "test").unwrap();
        let mut session = Session::new(address, SessionState::new(Status::Idle));
        session.can_read = true;
        frame.sessions.push(session);
    }
    frame.ready = true;
    let address = frame.sessions[0].address.clone();
    let target = serde_json::json!({"address": address, "process": {"pid": 40, "start": 123}});
    frame.target = Some(serde_json::from_value(target).unwrap());
    frame.shown = Some(Shown::Session);
    frame.process = Some(super::agent::fixture_process(123));
    frame.age = Some(Age::Earlier);
    frame.resume_sequence = Some(0);
    frame.history_read = Some(true);
}

/// A current host found an agent without a conversation.
pub(super) fn nameless(frame: &mut Frame) {
    found(frame);
    frame.shown = Some(Shown::New);
    (frame.target, frame.age) = (None, None);
    frame.entries.clear();
    frame.thumbnails.clear();
}

/// The new conversation has got its name, and nothing was said in it yet.
pub(super) fn named(frame: &mut Frame) {
    found(frame);
    frame.age = Some(Age::Blank);
    frame.entries.clear();
    frame.thumbnails.clear();
}

/// The chat behind this terminal gets its history, and the terminal shows the
/// input line of the agent.
fn load(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    pane: &str,
) -> mpsc::Receiver<super::agent::TestRequest> {
    let (panel, terminal) = chat_of(window, view, pane);
    let panel = panel.expect("a chat behind the terminal");
    Cli::default().paint(window, &terminal);
    let requests = window.update(|window, cx| {
        panel.update(cx, |p, cx| {
            let requests = p.fixture_chat(window, cx);
            p.frame_fixture(found, window, cx);
            requests
        })
    });
    // The line is read a moment later.
    pass(window, 100);
    pass(window, 0);
    requests
}

pub(super) fn pass(window: &mut VisualTestContext, millis: u64) {
    window
        .executor()
        .advance_clock(std::time::Duration::from_millis(millis));
    window.run_until_parked();
    window.update(|window, cx| window.draw(cx).clear(cx));
    window.run_until_parked();
}

#[test]
fn an_agent_that_starts_opens_its_chat_once_where_the_setting_is_on() {
    for on in [false, true] {
        with_view(|window, view| {
            let _receiver = setup(window, &view, agent_model());
            let shown = |window: &mut VisualTestContext| {
                update(window, &view, |w, _, _| {
                    w.panes.values().any(|p| p.show_agent)
                })
            };
            let agent = |window: &mut VisualTestContext, runs: bool| {
                update(window, &view, |w, _, cx| {
                    w.tab_prefs.agent_chat = Some(on);
                    if runs {
                        w.fixture_agents_menu("p0", false, cx);
                    } else {
                        w.fixture_no_agents(cx);
                    }
                });
                pass(window, 0);
            };
            // A command that ends at once is no agent to talk to.
            agent(window, false);
            agent(window, true);
            pass(window, 500);
            assert!(window.debug_bounds("agent-strip").is_none());
            agent(window, false);
            pass(window, 2000);
            assert!(!shown(window));

            agent(window, true);
            pass(window, 1100);
            assert!(!shown(window), "its history is not there yet");
            if !on {
                pass(window, 100);
                assert!(window.debug_bounds("agent-strip").is_some());
                return;
            }
            assert!(window.debug_bounds("agent-strip").is_none());
            load(window, &view, "p0");
            assert!(shown(window));
            // Back in the terminal, it stays there until the next start.
            update(window, &view, |w, window, cx| {
                w.toggle_focused_agent(window, cx)
            });
            pass(window, 3000);
            assert!(!shown(window));
            agent(window, false);
            agent(window, true);
            pass(window, 1100);
            load(window, &view, "p0");
            assert!(shown(window));

            // Started for its interface, there is nothing to wait for.
            update(window, &view, |w, window, cx| {
                w.toggle_focused_agent(window, cx)
            });
            agent(window, false);
            assert!(!shown(window));
            update(window, &view, |w, _, cx| {
                w.fixture_agents_menu("p0", false, cx);
                w.fixture_interactive_agent(cx);
            });
            pass(window, 0);
            assert!(shown(window));
        });
    }
}

#[test]
fn the_chat_is_there_while_its_agent_starts() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _) = open_chat(window, &view, &mut receiver, &mut cli);
        let feed = |window: &mut VisualTestContext, bytes: &[u8]| {
            window.update(|_, cx| terminal.update(cx, |t, cx| t.feed(bytes, false, cx)));
            pass(window, 100);
        };
        let start = |window: &mut VisualTestContext| {
            feed(window, b"\x1b[2J\x1b[H$ claude\r\n");
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.show_fixture(Some(Shown::New), window, cx);
                    let process = Some(super::agent::fixture_process(123));
                    p.starts("claude", process, window, cx);
                });
            });
            pass(window, 100);
        };
        let answers = |window: &mut VisualTestContext| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| p.frame_fixture(nameless, window, cx));
            });
        };
        let starting = |window: &mut VisualTestContext| {
            pass(window, 0);
            window.debug_bounds("agent-starting").is_some()
        };
        let asks = |window: &mut VisualTestContext| window.debug_bounds("agent-call").is_some();

        // However long it takes, no terminal shows and words are kept.
        start(window);
        pass(window, 3000);
        assert!(starting(window) && !asks(window));
        assert!(inputs(&press(window, &mut receiver, "h i")).is_empty());
        cli.paint(window, &terminal);
        pass(window, 100);
        assert!(!starting(window) && !asks(window));
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "hi"));

        // Enter counts as well, and once, when the host has seen the agent.
        start(window);
        assert!(inputs(&press(window, &mut receiver, "enter")).is_empty());
        assert!(starting(window));
        cli.paint(window, &terminal);
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.keys.is_empty());
        answers(window);
        for _ in 0..3 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!(cli.sent, ["hi"]);

        // The button is no different.
        start(window);
        answers(window);
        press(window, &mut receiver, "o k");
        super::chrome::view_tests::click(window, "agent-send");
        cli.paint(window, &terminal);
        for _ in 0..3 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!(cli.sent, ["hi", "ok"]);

        // With another conversation opened first, it is up to the user, however
        // quickly that went.
        start(window);
        answers(window);
        press(window, &mut receiver, "n o enter");
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.show_fixture(Some(Shown::List), window, cx);
                p.show_fixture(Some(Shown::New), window, cx);
            });
        });
        pass(window, 100);
        cli.paint(window, &terminal);
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent, ["hi", "ok"]);
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "no"));

        // What is typed before the host has answered a reused chat stays.
        feed(window, b"\x1b[2J\x1b[H$ claude\r\n");
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.fixture_restoring(false, cx);
                p.starts("claude", None, window, cx);
            });
        });
        pass(window, 100);
        press(window, &mut receiver, "t");
        // A slow start and a slow host change nothing about it.
        feed(window, b"Loading\r\n");
        pass(window, 700);
        cli.paint(window, &terminal);
        pass(window, 200);
        assert!(!starting(window) && !asks(window));
        press(window, &mut receiver, "e");
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "note"));
        window.update(|_, cx| {
            panel.update(cx, |p, _| {
                assert!(!p.fixture_accepts(0), "of the CLI before");
                assert!(p.fixture_accepts(1));
            })
        });

        // A start screen without an input line needs the user.
        start(window);
        feed(window, b"Do you trust this folder?\r\n");
        assert!(starting(window));
        pass(window, 700);
        assert!(!starting(window) && asks(window));

        // Also one that was there before the chat was.
        feed(window, b"\x1b[2J\x1b[HDo you trust this folder?\x1b[?25l");
        window.update(|window, cx| panel.update(cx, |p, cx| p.starts("claude", None, window, cx)));
        pass(window, 100);
        assert!(starting(window));
        pass(window, 700);
        assert!(!starting(window) && asks(window));
        feed(window, b"\x1b[?25h");

        // So does a CLI that draws nothing.
        cli.paint(window, &terminal);
        pass(window, 500);
        start(window);
        pass(window, 4000);
        assert!(!starting(window));

        // The words of an earlier conversation wait for it. Those for the new
        // one do not depend on how soon the host answers.
        let text =
            |window: &mut VisualTestContext| window.update(|_, cx| panel.read(cx).draft_text(cx));
        cli.paint(window, &terminal);
        window.update(|window, cx| panel.update(cx, |p, cx| p.frame_fixture(found, window, cx)));
        pass(window, 500);
        let notes = press(window, &mut receiver, "secondary-a o l d");
        assert!(inputs(&notes).is_empty());
        window.update(|window, cx| {
            let process = Some(super::agent::fixture_process(124));
            panel.update(cx, |p, cx| p.starts("claude", process, window, cx));
        });
        pass(window, 100);
        assert_eq!(text(window), "");
        press(window, &mut receiver, "n e w");
        answers(window);
        pass(window, 100);
        assert_eq!(text(window), "new");
        window.update(|window, cx| panel.update(cx, |p, cx| p.frame_fixture(found, window, cx)));
        cli.paint(window, &terminal);
        pass(window, 100);
        assert_eq!(text(window), "old\n\nnew");
    });
}

#[test]
fn the_terminal_comes_back_when_the_agent_has_ended() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _) = open_chat(window, &view, &mut receiver, &mut cli);
        let shown = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                w.panes.values().any(|p| p.show_agent)
            })
        };
        let show = |window: &mut VisualTestContext, what: Shown| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| p.show_fixture(Some(what), window, cx));
            });
        };
        let inside = |window: &mut VisualTestContext| {
            window.update(|window, cx| window.draw(cx).clear(cx));
            window.debug_bounds("agent-terminal").is_some()
        };
        // A restart of the CLI is no end. The terminal is in sight meanwhile.
        show(window, Shown::Nothing);
        assert!(inside(window));
        // Words for the agent do not become a command.
        assert!(inputs(&press(window, &mut receiver, "l s enter")).is_empty());
        pass(window, 500);
        assert!(inside(window));
        show(window, Shown::Session);
        assert!(!inside(window));
        pass(window, 2000);
        assert!(shown(window));

        show(window, Shown::Nothing);
        pass(window, 1100);
        assert!(!shown(window));
        assert!(window.update(|window, cx| terminal.read(cx).has_focus(window)));

        // Whoever opens the chat without an agent sees that there is none.
        update(window, &view, |w, window, cx| {
            w.toggle_focused_agent(window, cx)
        });
        show(window, Shown::Nothing);
        pass(window, 3000);
        assert!(shown(window));
        assert!(!inside(window));
    });
}

#[test]
fn a_surface_says_what_it_waits_for_after_a_moment() {
    with_view(|window, view| {
        let waits = |window: &mut VisualTestContext| {
            window.update(|window, cx| window.draw(cx).clear(cx));
            window.debug_bounds("wait").is_some()
        };
        // A terminal that is not attached.
        let mut model = model(tabs(&["p0"], "p0"), no_floats(), &["p0"], "p0");
        let _receiver = setup(window, &view, model.clone());
        pass(window, 100);
        assert!(!waits(window));
        pass(window, 60);
        assert!(waits(window));
        let owner = model.lifecycle_token();
        let mut local = model.source_mut(owner.source_id()).unwrap();
        local.observe_attached(owner.connection_id(), "s0");
        drop(local);
        update(window, &view, |w, window, cx| {
            w.reconcile(model, window, cx)
        });
        assert!(!waits(window), "a shell may take its time to print");

        // A Screen that is not there.
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let screens = model
            .ui_test_screen_order_fixture(&[("a", "A")], None)
            .unwrap();
        model.select(model.lifecycle_token(), &screens[0]).unwrap();
        let _receiver = setup(window, &view, model);
        pass(window, 100);
        assert!(!waits(window));
        pass(window, 60);
        assert!(waits(window));
    });
}

/// The host names a conversation before it has read its history.
#[test]
fn an_unread_history_is_not_empty_and_its_agent_not_ready() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, ..) = open_chat(window, &view, &mut receiver, &mut cli);
        let empty = |window: &mut VisualTestContext, read: Option<bool>| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let change = |f: &mut Frame| {
                        f.entries.clear();
                        f.history_read = read;
                    };
                    p.frame_fixture(change, window, cx);
                });
            });
        };
        let says = |window: &mut VisualTestContext| {
            pass(window, 0);
            pass(window, 0);
            (
                window.debug_bounds("agent-says-No messages yet").is_some(),
                window.debug_bounds("agent-state-Ready").is_some(),
            )
        };
        assert_eq!(says(window), (false, true), "a history with messages");
        empty(window, Some(false));
        pass(window, 5000);
        assert_eq!(says(window), (false, false), "however long it takes");
        empty(window, Some(true));
        assert_eq!(says(window), (true, true));

        // An older host never says that there is nothing to come.
        window.update(|window, cx| panel.update(cx, |p, cx| p.fixture_chat(window, cx)));
        assert_eq!(says(window), (false, true));
        empty(window, None);
        assert_eq!(says(window), (false, false));
        pass(window, 2100);
        assert_eq!(says(window), (true, true));

        // Every conversation has its own time, however long nobody knew which
        // one it is.
        let next = |window: &mut VisualTestContext, change: Answer| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| p.frame_fixture(change, window, cx));
            });
        };
        next(window, |frame| {
            nameless(frame);
            (frame.shown, frame.history_read) = (Some(Shown::Unclear), None);
        });
        pass(window, 2100);
        next(window, |frame| {
            named(frame);
            frame.history_read = None;
        });
        assert_eq!(says(window), (false, false));
        pass(window, 2100);
        assert_eq!(says(window), (true, true));

        // One that could not be read is not empty either.
        next(window, |frame| {
            named(frame);
            (frame.age, frame.problem) = (None, Some("History unavailable".into()));
        });
        assert_eq!(says(window), (false, true));
    });
}

#[test]
fn a_chat_follows_the_title_of_its_terminal_on_any_screen() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let screens = model.ui_test_local_screens_fixture(&["a", "b"]).unwrap();
        let owner = model.lifecycle_token();
        let source = owner.source_id();
        for session in ["s-a", "s-b"] {
            let mut source = model.source_mut(source).unwrap();
            source.observe_attached(owner.connection_id(), session);
        }
        let _receiver = setup(window, &view, model.clone());
        let panel = update(window, &view, |w, window, cx| {
            w.toggle_focused_agent(window, cx);
            w.panes.values().find_map(|p| p.agent.clone()).unwrap()
        });
        // The agent goes on while the user looks at another Screen.
        let title = serde_json::json!({"type":"mux.screen_snapshot","screen":{
            "id":"a","revision":2,
            "root":{"type":"slot","id":"slot-a","paneIds":["p-a"],"activePaneId":"p-a"},
            "panes":{"p-a":{"id":"p-a","sessionId":"s-a","title":"check the exporter"}},
            "sessions":{"s-a":{"id":"s-a","status":"running"}}
        }});
        let mut local = model.source_mut(source).unwrap();
        local.apply_snapshot(owner.connection_id(), &title).unwrap();
        drop(local);
        model.select(owner, &screens[1]).unwrap();
        update(window, &view, |w, window, cx| {
            w.reconcile(model, window, cx)
        });
        pass(window, 0);
        let (title, ..) = window.update(|_, cx| panel.read(cx).test_facts());
        assert_eq!(title.as_deref(), Some("check the exporter"));
    });
}

/// An agent that was there before the window shows its terminal until its chat
/// has everything, unless somebody uses the terminal.
#[test]
fn a_chat_takes_the_place_of_its_terminal_when_it_is_complete() {
    use super::chrome::view_tests::click;
    let ways = [
        "wait", "key", "paste", "click", "scroll", "patience", "hand", "off",
    ];
    for way in ways {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, agent_model());
            update(window, &view, |w, _, cx| {
                w.tab_prefs.agent_chat = Some(true);
                w.fixture_running(&["p0"], false, cx);
            });
            let shown =
                |window: &mut VisualTestContext| window.debug_bounds("agent-panel").is_some();
            pass(window, 0);
            pass(window, 0);
            let (panel, terminal) = chat_of(window, &view, "p0");
            let panel = panel.expect("it is prepared at once");
            // The host knows the conversation and reads its history.
            Cli::default().paint(window, &terminal);
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let _ = p.fixture_chat(window, cx);
                    let unread = |f: &mut Frame| {
                        found(f);
                        f.entries.clear();
                        f.history_read = Some(false);
                    };
                    p.frame_fixture(unread, window, cx);
                });
            });
            pass(window, 6000);
            assert!(!shown(window), "{way}");
            assert!(window.debug_bounds("agent-strip").is_none(), "{way}");
            let middle = window.update(|window, _| window.viewport_size() / 2.);
            let middle = point(middle.width, middle.height);
            match way {
                "key" => assert_eq!(inputs(&press(window, &mut receiver, "x")).len(), 1),
                "paste" => {
                    window.write_to_clipboard(ClipboardItem::new_string("text".into()));
                    let keys = if is_mac(window) {
                        "cmd-v"
                    } else {
                        "ctrl-shift-v"
                    };
                    assert_eq!(inputs(&press(window, &mut receiver, keys)).len(), 1);
                }
                "click" => window.simulate_click(middle, Modifiers::default()),
                "scroll" => {
                    window.simulate_event(gpui_kit::ScrollEvent {
                        position: middle,
                        delta: gpui_kit::ScrollDelta::Lines(point(0., 1.)),
                        ..Default::default()
                    });
                }
                "patience" => pass(window, 9100),
                "off" => update(window, &view, |w, _, cx| {
                    w.tab_prefs.agent_chat = Some(false);
                    cx.notify();
                }),
                "hand" => {
                    let toggle = modded(window, "shift-a");
                    press(window, &mut receiver, &toggle);
                    assert!(shown(window), "whatever is there");
                    assert!(window.debug_bounds("agent-waits").is_some());
                }
                _ => {}
            }
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let _ = p.fixture_chat(window, cx);
                    p.frame_fixture(found, window, cx);
                });
            });
            pass(window, 100);
            pass(window, 0);
            assert_eq!(shown(window), matches!(way, "wait" | "hand"), "{way}");
            if shown(window) {
                assert!(window.debug_bounds("agent-state-Ready").is_some());
                window.update(|window, cx| {
                    assert!(
                        panel.read(cx).test_draft_state(window, cx).2,
                        "the keyboard"
                    );
                });
                continue_typing(window, &mut receiver, &panel);
            } else {
                // The bar offers it from now on.
                pass(window, 0);
                click(window, "agent-toggle");
                window.update(|window, cx| window.draw(cx).clear(cx));
                assert!(shown(window), "{way}");
            }
        });
    }
}

/// The first answer of the overview can be from before anybody asked about
/// this terminal. Only an agent that starts now is there because of what was
/// typed.
#[test]
fn a_terminal_that_was_used_makes_way_only_for_an_agent_that_starts() {
    for fresh in [false, true] {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, agent_model());
            update(window, &view, |w, _, cx| {
                w.tab_prefs.agent_chat = Some(true);
                w.fixture_no_agents(cx);
            });
            pass(window, 0);
            assert_eq!(inputs(&press(window, &mut receiver, "x")).len(), 1);
            update(window, &view, |w, _, cx| {
                w.fixture_running(&["p0"], fresh, cx)
            });
            pass(window, 0);
            pass(window, 0);
            assert_eq!(chat_of(window, &view, "p0").0.is_some(), fresh);
            assert_eq!(window.debug_bounds("agent-panel").is_some(), fresh);
            assert_eq!(window.debug_bounds("agent-toggle").is_some(), !fresh);
        });
    }
}

/// An older host does not say whether an agent has just started. There the
/// window has to have seen the terminal without one for a while.
#[test]
fn an_agent_of_an_older_host_opens_its_chat_too_when_it_starts() {
    for free in [0, 3000] {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, agent_model());
            update(window, &view, |w, _, cx| {
                w.tab_prefs.agent_chat = Some(true);
                w.fixture_no_agents(cx);
            });
            pass(window, free);
            assert_eq!(inputs(&press(window, &mut receiver, "x")).len(), 1);
            update(window, &view, |w, _, cx| {
                w.fixture_running_on(&["p0"], None, cx)
            });
            pass(window, 1000);
            pass(window, 0);
            let (panel, terminal) = chat_of(window, &view, "p0");
            assert_eq!(panel.is_some(), free > 0, "free for {free} ms");
            let Some(panel) = panel else {
                return;
            };
            Cli::default().paint(window, &terminal);
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let _ = p.fixture_chat(window, cx);
                    p.frame_fixture(found, window, cx);
                });
            });
            pass(window, 100);
            pass(window, 0);
            assert!(window.debug_bounds("agent-panel").is_some());
        });
    }
}

/// What is typed next belongs to the message.
fn continue_typing(
    window: &mut VisualTestContext,
    receiver: &mut mpsc::Receiver<WorkerCommand>,
    panel: &Entity<super::agent::Panel>,
) {
    assert!(inputs(&press(window, receiver, "o k")).is_empty());
    window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "ok"));
}

/// A question is there with the chat, not a moment later.
#[test]
fn a_chat_that_opens_by_itself_shows_an_open_question_at_once() {
    with_view(|window, view| {
        let _receiver = setup(window, &view, agent_model());
        update(window, &view, |w, _, cx| {
            w.tab_prefs.agent_chat = Some(true);
            w.fixture_running(&["p0"], false, cx);
        });
        pass(window, 0);
        pass(window, 0);
        let (panel, terminal) = chat_of(window, &view, "p0");
        let cli = Cli {
            dialog: Some("Which theme?"),
            ..Cli::default()
        };
        cli.paint(window, &terminal);
        window.update(|window, cx| {
            panel.unwrap().update(cx, |p, cx| {
                let _ = p.fixture_chat(window, cx);
                p.frame_fixture(found, window, cx);
            });
        });
        // It is not known yet whether the line is only missing for a moment.
        pass(window, 100);
        pass(window, 0);
        assert!(window.debug_bounds("agent-panel").is_none());
        for _ in 0..40 {
            pass(window, 10);
            if window.debug_bounds("agent-panel").is_some() {
                break;
            }
        }
        assert!(window.debug_bounds("agent-terminal").is_some());
    });
}

/// The tabs `z` and `y` stand behind `p-a` on the Screen in sight, `b` is on
/// another one.
fn hidden_tabs() -> (WindowWorkspace, Vec<ScreenKey>) {
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let screens = model.ui_test_local_screens_fixture(&["a", "b"]).unwrap();
    let owner = model.lifecycle_token();
    let connection = owner.connection_id();
    let tabs = serde_json::json!({"type":"mux.screen_snapshot","screen":{
        "id":"a","revision":2,
        "root":{"type":"slot","id":"slot-a","paneIds":["p-a","z","y"],"activePaneId":"p-a"},
        "panes":{
            "p-a":{"id":"p-a","sessionId":"s-a"},
            "z":{"id":"z","sessionId":"s-z"},
            "y":{"id":"y","sessionId":"s-y"}
        },
        "sessions":{
            "s-a":{"id":"s-a","status":"running"},
            "s-z":{"id":"s-z","status":"running"},
            "s-y":{"id":"s-y","status":"running"}
        }
    }});
    let source = owner.source_id();
    let mut local = model.source_mut(source).unwrap();
    local.apply_snapshot(connection, &tabs).unwrap();
    drop(local);
    for (session, pid) in [("s-a", 40), ("s-b", 41), ("s-y", 42), ("s-z", 43)] {
        model.ui_test_attach(source, session, pid).unwrap();
    }
    (model, screens)
}

pub(super) fn rests(
    request: Option<super::agent::TestRequest>,
) -> tokio::sync::oneshot::Receiver<()> {
    match request {
        Some(super::agent::TestRequest::Suspend(wake)) => wake,
        _ => panic!("the host has nothing to do for this chat"),
    }
}

#[test]
fn chats_out_of_sight_are_loaded_in_turn_and_rest() {
    with_view(|window, view| {
        let (model, screens) = hidden_tabs();
        let owner = model.lifecycle_token();
        let _receiver = setup(window, &view, model.clone());
        update(window, &view, |w, _, cx| {
            w.tab_prefs.agent_chat = Some(true);
            w.fixture_running(&["p-a", "p-b", "y", "z"], false, cx);
        });
        let chats = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                let chats = w.panes.values().filter(|p| p.agent.is_some());
                let mut chats = chats
                    .map(|p| (p.route.pane_id().to_owned(), p.show_agent))
                    .collect::<Vec<_>>();
                chats.sort();
                chats
            })
        };
        let have = |list: &[(&str, bool)]| {
            let list = list
                .iter()
                .map(|(pane, shown)| ((*pane).to_owned(), *shown));
            list.collect::<Vec<_>>()
        };
        pass(window, 0);
        pass(window, 0);
        // The one in sight comes first, then those behind it.
        assert_eq!(chats(window), have(&[("p-a", false)]));
        let mut seen = load(window, &view, "p-a");
        pass(window, 0);
        assert_eq!(chats(window), have(&[("p-a", true), ("y", false)]));
        assert!(seen.try_recv().is_err(), "it is in sight");
        let mut y = load(window, &view, "y");
        let mut y_wakes = rests(y.try_recv().ok());
        pass(window, 0);
        assert_eq!(
            chats(window),
            have(&[("p-a", true), ("y", true), ("z", false)])
        );
        // One that takes too long gives way to the next Screen.
        pass(window, 4000);
        assert_eq!(chats(window).len(), 3);
        pass(window, 1100);
        pass(window, 0);
        assert_eq!(
            chats(window),
            have(&[("p-a", true), ("p-b", false), ("y", true), ("z", false)])
        );

        // A tab comes into sight with its last page, and the other one rests.
        let mut model = model;
        {
            let mut local = model.source_mut(owner.source_id()).unwrap();
            local.focus_pane("y");
        }
        update(window, &view, |w, window, cx| {
            w.reconcile(model.clone(), window, cx)
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-panel").is_some());
        y_wakes.try_recv().unwrap();
        let mut wakes = rests(seen.try_recv().ok());
        assert!(wakes.try_recv().is_err());

        // So does every chat of a Screen that is left.
        model.select(owner, &screens[1]).unwrap();
        update(window, &view, |w, window, cx| {
            w.reconcile(model.clone(), window, cx)
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
        rests(y.try_recv().ok());
    });
}

#[test]
fn only_so_many_chats_are_loaded_before_they_are_wanted() {
    with_view(|window, view| {
        let panes = (0..15).map(|n| format!("p{n:02}")).collect::<Vec<_>>();
        let panes = panes.iter().map(String::as_str).collect::<Vec<_>>();
        let mut model = model(tabs(&panes, "p00"), no_floats(), &panes, "p00");
        let source = model.lifecycle_token().source_id();
        for n in 0..15 {
            let session = format!("s{n}");
            model.ui_test_attach(source, &session, 40 + n).unwrap();
        }
        let _receiver = setup(window, &view, model);
        update(window, &view, |w, _, cx| {
            w.tab_prefs.agent_chat = Some(true);
            w.fixture_running(&panes, false, cx);
        });
        for pane in &panes[..12] {
            pass(window, 0);
            pass(window, 0);
            drop(load(window, &view, pane));
        }
        pass(window, 0);
        pass(window, 0);
        assert!(chat_of(window, &view, "p11").0.is_some());
        assert!(chat_of(window, &view, "p12").0.is_none());
    });
}

/// The message goes on out of sight, and the host is needed until it has
/// recorded it.
#[test]
fn a_chat_rests_when_its_message_has_arrived() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, mut requests) = open_chat(window, &view, &mut receiver, &mut cli);
        window.update(|window, cx| panel.update(cx, |p, cx| p.frame_fixture(found, window, cx)));
        press(window, &mut receiver, "h i");
        window.simulate_keystrokes("enter");
        update(window, &view, |w, window, cx| w.show_settings(window, cx));
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent, ["hi"]);
        assert!(requests.try_recv().is_err());
        window.update(|window, cx| panel.update(cx, |p, cx| p.record_fixture("hi", window, cx)));
        pass(window, 0);
        rests(requests.try_recv().ok());
    });
}

/// A chat that has opened by itself, with the side of its agent.
struct Chat {
    panel: Entity<super::agent::Panel>,
    terminal: Entity<super::Terminal>,
    requests: mpsc::Receiver<super::agent::TestRequest>,
    receiver: mpsc::Receiver<WorkerCommand>,
    cli: Cli,
}

impl Chat {
    fn open(window: &mut VisualTestContext, view: &Entity<Workspace>) -> Self {
        let receiver = setup(window, view, agent_model());
        update(window, view, |w, _, cx| {
            w.tab_prefs.agent_chat = Some(true);
            w.fixture_running(&["p0"], false, cx);
            w.fixture_conversation("test", cx);
        });
        pass(window, 0);
        pass(window, 0);
        let requests = load(window, view, "p0");
        let (panel, terminal) = chat_of(window, view, "p0");
        Self {
            panel: panel.unwrap(),
            terminal,
            requests,
            receiver,
            cli: Cli::default(),
        }
    }

    /// The user looks at something else.
    fn leave(&mut self, window: &mut VisualTestContext, view: &Entity<Workspace>) {
        update(window, view, |w, window, cx| w.show_settings(window, cx));
        window.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn come_back(&mut self, window: &mut VisualTestContext, view: &Entity<Workspace>) {
        let mut wake = rests(self.requests.try_recv().ok());
        self.look(window, view);
        wake.try_recv().unwrap();
    }

    /// The chat is in sight again.
    fn look(&self, window: &mut VisualTestContext, view: &Entity<Workspace>) {
        update(window, view, |w, window, cx| {
            w.close_settings(window, cx);
            w.drawer_overlay_open = false;
            w.focus_current(window, cx);
        });
        window.update(|window, cx| window.draw(cx).clear(cx));
    }

    /// Its CLI starts in this moment, as the overview tells it.
    fn starts(&self, window: &mut VisualTestContext) {
        window.update(|window, cx| {
            let screen = b"\x1b[2J\x1b[H$ claude\r\n";
            self.terminal.update(cx, |t, cx| t.feed(screen, false, cx));
            let process = Some(super::agent::fixture_process(123));
            self.panel
                .update(cx, |p, cx| p.starts("claude", process, window, cx));
        });
        pass(window, 0);
    }

    /// The request for pictures that travel to the host, if there is one.
    fn uploads(&mut self) -> Option<Uuid> {
        let commands = std::iter::from_fn(|| self.receiver.try_recv().ok());
        commands.into_iter().find_map(|c| match c.kind() {
            Command::StoreFiles { request_id, .. } => Some(*request_id),
            _ => None,
        })
    }

    fn stored(&self, window: &mut VisualTestContext, view: &Entity<Workspace>, request_id: Uuid) {
        update(window, view, |w, window, cx| {
            let stored = splitty_client_core::native_workspace::FileUpdate::Stored {
                source: w.lifecycle_token().unwrap(),
                request_id,
                paths: vec!["/tmp/a.png".into()],
            };
            w.file_update(stored, window, cx);
        });
    }

    /// The terminal lacks output, although a part of it is there already.
    fn lacks_output(&self, window: &mut VisualTestContext) {
        window.update(|_, cx| {
            self.terminal.update(cx, |t, _| {
                t.begin_snapshot(80, 24, false, true);
                t.snapshot_chunk(self.cli.screen().as_bytes());
            })
        });
    }

    fn has_all_output(&self, window: &mut VisualTestContext) {
        window.update(|window, cx| {
            self.terminal.update(cx, |t, cx| {
                t.snapshot_chunk(self.cli.screen().as_bytes());
                t.finish_snapshot(window, cx);
            })
        });
    }

    /// The next frame of the host differs in this.
    fn answer(&self, window: &mut VisualTestContext, change: impl FnOnce(&mut Frame)) {
        window.update(|window, cx| {
            self.panel
                .update(cx, |p, cx| p.frame_fixture(change, window, cx));
        });
        pass(window, 0);
    }

    fn run(&mut self, window: &mut VisualTestContext) {
        for _ in 0..3 {
            pass(window, 0);
            self.cli.run(window, &mut self.receiver, &self.terminal);
        }
    }

    fn text(&self, window: &mut VisualTestContext) -> String {
        window.update(|_, cx| self.panel.read(cx).draft_text(cx).to_string())
    }

    fn notice(&self, window: &mut VisualTestContext) -> String {
        window.update(|_, cx| self.panel.read(cx).notice().to_owned())
    }

    /// Whether the chat says that a message was not sent.
    fn unsent(&self, window: &mut VisualTestContext) -> bool {
        self.notice(window).starts_with("Not sent.")
    }

    /// Enter has taken all words out of the composer, and the chat shows them.
    fn waits(&self, window: &mut VisualTestContext) -> bool {
        window.update(|window, cx| window.draw(cx).clear(cx));
        self.text(window).is_empty() && window.debug_bounds("agent-pending").is_some()
    }
}

fn writing(id: &str, text: &str) -> splitty_client_core::agent::Writing {
    splitty_client_core::agent::Writing {
        id: id.into(),
        text: text.into(),
        cut: false,
    }
}

/// The first frame shows what the host had before the rest, the next one what
/// the agent has written since.
#[test]
fn a_growing_answer_goes_on_after_a_rest() {
    with_view(|window, view| {
        let mut chat = Chat::open(window, &view);
        let block = "One line of the answer.\n\n".repeat(80);
        chat.answer(window, |f| f.writing = vec![writing("m", &block)]);
        assert!(window.debug_bounds("agent-body-m").is_some());
        chat.leave(window, &view);
        chat.come_back(window, &view);
        assert!(window.debug_bounds("agent-body-m").is_some(), "as it was");
        chat.answer(window, |_| {});
        assert!(window.debug_bounds("agent-body-m").is_some());
        chat.answer(window, |f| {
            let mut entry = f.entries.last().unwrap().clone();
            (entry.id, entry.text) = ("record".into(), format!("{block}The end"));
            entry.author.kind = agentctl_protocol::AuthorKind::Assistant;
            entry.role = Some(agentctl_protocol::ConversationRole::Assistant);
            f.entries.push(entry);
            f.writing = vec![writing("n", "The next one")];
        });
        assert!(window.debug_bounds("agent-body-m").is_none());
        assert!(window.debug_bounds("agent-ellipsis-record").is_none());
        let record = window.debug_bounds("agent-body-record").unwrap();
        let next = window.debug_bounds("agent-body-n").unwrap();
        assert!(record.bottom() < next.top());
        assert!(window.update(|_, cx| chat.panel.read(cx).at_end()));
    });
}

#[test]
fn a_message_that_waits_stays_below_a_growing_answer() {
    with_view(|window, view| {
        let mut chat = Chat::open(window, &view);
        chat.answer(window, |f| f.writing = vec![writing("m", "One")]);
        window.simulate_keystrokes("h i enter");
        chat.run(window);
        assert_eq!(chat.cli.sent, ["hi"]);
        chat.leave(window, &view);
        assert!(
            chat.requests.try_recv().is_err(),
            "the message is under way"
        );
        for text in ["One\ntwo", "One\ntwo\nthree"] {
            chat.answer(window, |f| f.writing = vec![writing("m", text)]);
        }
        chat.look(window, &view);
        pass(window, 0);
        let answer = window.debug_bounds("agent-body-m").unwrap();
        let waits = window.debug_bounds("agent-pending").unwrap();
        assert!(answer.bottom() < waits.top());
    });
}

#[test]
fn a_chat_that_returns_sends_only_after_the_check() {
    with_view(|window, view| {
        let mut chat = Chat::open(window, &view);
        // Away, and back with a few words and Enter.
        let back = |window: &mut VisualTestContext, chat: &mut Chat, words: &str| {
            chat.leave(window, &view);
            chat.come_back(window, &view);
            // Its last page is there, and nothing in it changes for the check.
            for calm in ["agent-body-answer", "agent-state-Ready", "agent-send"] {
                assert!(window.debug_bounds(calm).is_some(), "{calm}");
            }
            assert!(window.debug_bounds("agent-check").is_none());
            window.simulate_keystrokes(words);
        };
        back(window, &mut chat, "h i enter");
        chat.run(window);
        assert!(chat.cli.keys.is_empty(), "the host has not answered yet");
        assert!(window.debug_bounds("agent-check").is_some());
        assert!(chat.waits(window));
        let says = "agent-message-Goes out after a check of the terminal";
        assert!(window.debug_bounds(says).is_some());
        chat.answer(window, |_| {});
        assert!(window.debug_bounds("agent-check").is_none());
        chat.run(window);
        assert_eq!(chat.cli.sent, ["hi"]);
        window.update(|window, cx| {
            let panel = &chat.panel;
            panel.update(cx, |p, cx| p.record_fixture("hi", window, cx));
        });
        pass(window, 0);

        // Whoever leaves at once has sent it all the same.
        back(window, &mut chat, "o k enter");
        chat.leave(window, &view);
        chat.run(window);
        assert_eq!(chat.cli.sent, ["hi"]);
        chat.answer(window, |_| {});
        chat.run(window);
        assert_eq!(chat.cli.sent, ["hi", "ok"]);
        window.update(|window, cx| {
            let panel = &chat.panel;
            panel.update(cx, |p, cx| p.record_fixture("ok", window, cx));
        });
        pass(window, 0);

        // Somebody has opened another conversation in the terminal, be it one
        // without a message.
        back(window, &mut chat, "n o enter");
        let own = window.update(|_, cx| chat.panel.read(cx).frame().sessions[0].clone());
        let open = |window: &mut VisualTestContext, chat: &mut Chat, id: &str| {
            let mut session = own.clone();
            session.address = agentctl_protocol::Address::new("claude", id).unwrap();
            session.id = id.into();
            chat.answer(window, |frame| {
                frame.sessions = vec![session];
                named(frame);
            });
            chat.run(window);
            assert_eq!(chat.cli.sent, ["hi", "ok"]);
            (chat.text(window), chat.unsent(window))
        };
        assert_eq!(open(window, &mut chat, "other"), ("no".into(), true));
        // The words go back with their own, now or later.
        assert_eq!(open(window, &mut chat, "test"), ("no".into(), true));
        assert_eq!(open(window, &mut chat, "third"), (String::new(), false));
        assert_eq!(open(window, &mut chat, "test"), ("no".into(), false));
    });
}

/// No history shows a message whose conversation nobody knows, or whose history
/// cannot be read, and one that can may lack it. The message stays, and its
/// host is not needed for ever because of it.
#[test]
fn a_chat_rests_although_nothing_confirms_its_message() {
    for history in ["unknown", "not readable", "without it"] {
        with_view(|window, view| {
            window.update(|_, cx| cx.set_reduce_motion(true));
            let mut chat = Chat::open(window, &view);
            let says_hi = |frame: &mut Frame, id: &str| {
                let mut entry = agentctl_protocol::Entry::new(
                    id,
                    frame.sessions[0].address.clone(),
                    agentctl_protocol::Author::new(agentctl_protocol::AuthorKind::Human, true),
                    "hi",
                );
                entry.role = Some(agentctl_protocol::ConversationRole::User);
                frame.entries.push(entry);
            };
            chat.answer(window, |frame| match history {
                "unknown" => {
                    nameless(frame);
                    frame.shown = Some(Shown::Unclear);
                }
                "not readable" => frame.problem = Some("History unavailable".into()),
                _ => {
                    found(frame);
                    // The same words from before are not this message.
                    says_hi(frame, "early");
                }
            });
            pass(window, 2100);
            window.simulate_keystrokes("h i enter");
            chat.run(window);
            assert_eq!(chat.cli.sent, ["hi"]);
            let unconfirmed = |window: &mut VisualTestContext| {
                let says = "agent-message-Sent, but the history has not confirmed it";
                assert!(window.debug_bounds("agent-pending").is_some(), "{history}");
                window.debug_bounds(says).is_some()
            };
            assert!(!unconfirmed(window));
            chat.leave(window, &view);
            pass(window, 55_000);
            assert!(chat.requests.try_recv().is_err(), "it can still come");
            pass(window, 5_000);
            chat.come_back(window, &view);
            chat.answer(window, |_| {});
            assert!(unconfirmed(window));
            // A minute later as well, unless its history shows it.
            pass(window, 60_000);
            assert!(unconfirmed(window));
            chat.answer(window, |frame| {
                found(frame);
                frame.problem = None;
                says_hi(frame, "late");
            });
            assert!(window.debug_bounds("agent-pending").is_none());
        });
    }
}

/// An agent can take up a message long after its chat has gone to rest. The
/// last page is there first on the return, with the message in it.
#[test]
fn a_message_that_waits_is_there_when_its_chat_returns() {
    with_view(|window, view| {
        window.update(|_, cx| cx.set_reduce_motion(true));
        let mut chat = Chat::open(window, &view);
        chat.answer(window, |frame| {
            frame.sessions[0].state.status = agentctl_protocol::Status::Busy;
        });
        window.simulate_keystrokes("h i enter");
        chat.run(window);
        assert_eq!(chat.cli.sent, ["hi"]);
        chat.leave(window, &view);
        pass(window, 60_000);
        update(window, &view, |w, window, cx| {
            let mut model = w.model.clone().unwrap();
            report_done(&mut model);
            w.reconcile(model, window, cx);
        });
        pass(window, 10_000);
        chat.come_back(window, &view);
        assert!(window.debug_bounds("agent-body-answer").is_some());
        assert!(window.debug_bounds("agent-pending").is_some());
        window.update(|window, cx| {
            let panel = &chat.panel;
            panel.update(cx, |p, cx| p.record_fixture("hi", window, cx));
        });
        pass(window, 0);
        assert!(window.debug_bounds("agent-pending").is_none());
    });
}

/// What a host can find in a terminal that had no conversation before.
pub(super) type Answer = fn(&mut Frame);

fn recorded(frame: &mut Frame) {
    found(frame);
    frame.age = Some(Age::Own);
}

fn uncertain(frame: &mut Frame) {
    found(frame);
    frame.age = None;
}

fn of_another_agent(frame: &mut Frame) {
    named(frame);
    frame.process = Some(super::agent::fixture_process(124));
}

fn called(frame: &mut Frame, id: &str) {
    frame.sessions[0].id = id.into();
    frame.sessions[0].address = agentctl_protocol::Address::new("claude", id).unwrap();
}

fn another(frame: &mut Frame) {
    called(frame, "another");
    found(frame);
}

/// Another new conversation of the same process.
fn second(frame: &mut Frame) {
    another(frame);
    named(frame);
}

/// The host still reads the history of this conversation.
fn unread(answer: Answer) -> impl Fn(&mut Frame) {
    move |frame| {
        answer(frame);
        if frame.target.is_some() {
            (frame.history_read, frame.age) = (Some(false), None);
        }
    }
}

/// A new conversation gets its name while its agent starts or while nobody
/// looks. Every other one that shows up has not been seen by the user.
#[test]
fn a_message_that_waits_goes_to_the_new_conversation_it_was_written_for() {
    let answers: [(&str, Answer, bool); 9] = [
        ("no name yet", nameless, true),
        ("its name", named, true),
        ("a message is there", recorded, false),
        ("an older one", found, false),
        ("nobody can tell", uncertain, false),
        ("of another agent", of_another_agent, false),
        (
            "another agent without one",
            |frame| {
                nameless(frame);
                frame.process = Some(super::agent::fixture_process(124));
            },
            false,
        ),
        (
            "an older host",
            |frame| {
                named(frame);
                (frame.process, frame.age) = (None, None);
            },
            false,
        ),
        (
            "no agent any more",
            |frame| {
                nameless(frame);
                (frame.shown, frame.process) = (Some(Shown::Nothing), None);
            },
            false,
        ),
    ];
    for way in ["at a start", "with its line on the screen", "on a return"] {
        for (what, answer, goes) in answers {
            with_view(|window, view| {
                let case = format!("{what}, {way}");
                let mut chat = Chat::open(window, &view);
                chat.answer(window, nameless);
                update(window, &view, |w, _, cx| w.fixture_new(cx));
                if way == "on a return" {
                    chat.leave(window, &view);
                    chat.come_back(window, &view);
                } else {
                    chat.starts(window);
                }
                if way == "with its line on the screen" {
                    chat.cli.paint(window, &chat.terminal);
                    pass(window, 100);
                }
                window.simulate_keystrokes("n o enter");
                chat.run(window);
                assert!(chat.cli.keys.is_empty() && chat.waits(window), "{case}");
                chat.answer(window, unread(answer));
                if way == "at a start" {
                    chat.cli.paint(window, &chat.terminal);
                }
                chat.run(window);
                assert!(!goes || !chat.unsent(window), "{case}");
                chat.answer(window, answer);
                chat.run(window);
                assert_eq!(chat.cli.sent.len(), usize::from(goes), "{case}");
                assert_eq!(chat.unsent(window), !goes, "{case}");
                if goes {
                    assert_eq!(chat.text(window), "", "{case}");
                    return;
                }
                assert_eq!(chat.text(window), "no", "{case}");
                if what == "no agent any more" {
                    return;
                }
                // The user knows now where it goes.
                window.simulate_keystrokes("enter");
                chat.run(window);
                assert_eq!(chat.cli.sent, ["no"], "{case}");
            });
        }
    }
}

/// The terminal of some agents names its conversation only by its title. That
/// can take longer than the start. Where nothing names it, its user has to see
/// that first, also after each rest.
#[test]
fn a_message_waits_a_moment_for_the_title_of_its_terminal() {
    for case in ["it comes", "it does not", "it never did"] {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            let unclear = |frame: &mut Frame| {
                nameless(frame);
                frame.shown = Some(Shown::Unclear);
            };
            if case == "it never did" {
                chat.answer(window, unclear);
                pass(window, 2100);
                chat.leave(window, &view);
                chat.come_back(window, &view);
                chat.answer(window, unclear);
                window.simulate_keystrokes("h i enter");
            } else {
                chat.starts(window);
                window.simulate_keystrokes("h i enter");
                chat.answer(window, unclear);
                pass(window, 3000);
                chat.cli.paint(window, &chat.terminal);
            }
            pass(window, 1000);
            assert!(chat.waits(window) && !chat.unsent(window), "{case}");
            let comes = case == "it comes";
            if comes {
                chat.answer(window, nameless);
            } else {
                pass(window, 1500);
            }
            chat.run(window);
            assert_eq!(chat.cli.sent.len(), usize::from(comes), "{case}");
            assert_eq!(chat.unsent(window), !comes, "{case}");
            if !comes {
                window.simulate_keystrokes("enter");
                chat.run(window);
                assert_eq!(chat.cli.sent, ["hi"], "{case}");
            }
        });
    }
}

/// A picture that the next paste puts into the composer.
pub(super) fn copy_picture(window: &mut VisualTestContext) {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 8, image::Rgba([1, 2, 3, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let image = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, png.into_inner());
    window.update(|_, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_image(&image));
    });
}

/// Images are on their way to the host for a moment, in which a new
/// conversation can get its name, and its user go elsewhere.
#[test]
fn a_first_message_with_images_goes_to_its_new_conversation_only() {
    let unclear: Answer = |frame| {
        nameless(frame);
        frame.shown = Some(Shown::Unclear);
    };
    let answers: [(&str, Answer, bool); 11] = [
        ("still new", nameless, true),
        ("its name", named, true),
        ("its name, but late", named, false),
        ("its name, after a slow upload", named, true),
        ("a message is there", recorded, false),
        ("an older one", found, false),
        ("of another agent", of_another_agent, false),
        (
            "another agent without one",
            |frame| {
                nameless(frame);
                frame.process = Some(super::agent::fixture_process(124));
            },
            false,
        ),
        ("nobody can tell", unclear, false),
        ("known in the meantime", nameless, false),
        ("still new, after a look at the terminal", nameless, false),
    ];
    for (what, answer, goes) in answers {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            window.update(|_, cx| cx.set_reduce_motion(true));
            chat.answer(window, nameless);
            if what == "known in the meantime" {
                chat.answer(window, unclear);
                pass(window, 2100);
            }
            copy_picture(window);
            window.simulate_keystrokes("secondary-v");
            pass(window, 0);
            window.simulate_keystrokes("h i enter");
            pass(window, 0);
            let upload = chat.uploads().expect("the picture goes to the host");
            chat.answer(window, unread(answer));
            match what {
                "its name, after a slow upload" => pass(window, 61_000),
                "still new, after a look at the terminal" => {
                    for _ in 0..2 {
                        update(window, &view, |w, window, cx| {
                            w.toggle_focused_agent(window, cx)
                        });
                        pass(window, 0);
                    }
                }
                _ => {}
            }
            chat.stored(window, &view, upload);
            chat.run(window);
            if what != "still new" {
                assert!(chat.cli.keys.is_empty(), "{what}: not known yet");
            }
            if what == "its name, but late" {
                pass(window, 61_000);
                assert!(chat.unsent(window));
                assert!(window.debug_bounds("agent-draft-image").is_some());
            }
            chat.answer(window, answer);
            chat.run(window);
            assert_eq!(chat.cli.sent.len(), usize::from(goes), "{what}");
            assert_eq!(chat.text(window).is_empty(), goes, "{what}");
            assert_eq!(chat.notice(window).is_empty(), goes, "{what}");
        });
    }
}

/// Only pictures that a message has to wait for take time that does not count.
#[test]
fn the_minute_of_a_message_stands_still_while_pictures_before_it_travel() {
    for before in [true, false] {
        with_view(|window, view| {
            window.update(|_, cx| cx.set_reduce_motion(true));
            let mut chat = Chat::open(window, &view);
            chat.leave(window, &view);
            chat.come_back(window, &view);
            let picture = |window: &mut VisualTestContext| {
                copy_picture(window);
                window.simulate_keystrokes("secondary-v");
                pass(window, 0);
                window.simulate_keystrokes("enter");
            };
            if before {
                picture(window);
            }
            window.simulate_keystrokes("h i enter");
            if !before {
                picture(window);
            }
            pass(window, 59_000);
            let upload = chat.uploads().expect("the picture goes to the host");
            chat.stored(window, &view, upload);
            pass(window, 2_000);
            chat.answer(window, |_| {});
            chat.run(window);
            assert_eq!(chat.cli.sent.len(), if before { 2 } else { 0 });
            assert_eq!(chat.unsent(window), !before);
        });
    }
}

/// The input line can be there just when the chat gives up waiting for it, or
/// the terminal can lack the output that shows it.
#[test]
fn a_message_goes_out_although_its_agent_was_slow() {
    for lacks in [false, true] {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            chat.starts(window);
            window.simulate_keystrokes("h i enter");
            pass(window, 3_980);
            if lacks {
                window.update(|_, cx| {
                    let terminal = &chat.terminal;
                    terminal.update(cx, |t, _| t.begin_snapshot(80, 24, false, true));
                });
            } else {
                chat.cli.paint(window, &chat.terminal);
            }
            pass(window, 20);
            chat.answer(window, nameless);
            if lacks {
                window.update(|window, cx| {
                    chat.terminal.update(cx, |t, cx| {
                        t.snapshot_chunk(chat.cli.screen().as_bytes());
                        t.finish_snapshot(window, cx);
                    })
                });
            }
            chat.run(window);
            assert_eq!(chat.cli.sent, ["hi"]);
        });
    }
}

/// Enter is not enough to send it again, also when its conversation has got a
/// name in the meantime.
#[test]
fn a_message_that_may_have_arrived_needs_a_click() {
    with_view(|window, view| {
        let mut chat = Chat::open(window, &view);
        chat.answer(window, nameless);
        window.simulate_keystrokes("h i enter");
        // The CLI does not react.
        pass(window, 11_000);
        assert_eq!(
            (chat.text(window), chat.unsent(window)),
            ("hi".into(), true)
        );
        chat.answer(window, named);
        assert_eq!(chat.text(window), "hi");
        window.simulate_keystrokes("enter");
        pass(window, 1_000);
        let typed: Vec<_> = std::iter::from_fn(|| chat.receiver.try_recv().ok()).collect();
        assert_eq!(inputs(&typed), [b"hi"]);
    });
}

/// The program received Enter but the terminal is still showing its echo.
fn delayed_enter(chat: &mut Chat, window: &mut VisualTestContext, text: &str) {
    let keys = text
        .chars()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    let dismiss = if text.starts_with('/') { "escape " } else { "" };
    window.simulate_keystrokes(&format!("{keys} {dismiss}enter"));
    pass(window, 30);
    chat.cli.draft = text.into();
    chat.cli.paint(window, &chat.terminal);
    pass(window, 40);
    pass(window, 12_000);
    let typed: Vec<_> = std::iter::from_fn(|| chat.receiver.try_recv().ok()).collect();
    assert_eq!(inputs(&typed), [text.as_bytes(), b"\r"]);
    assert_eq!(chat.text(window), text);
    assert!(!chat.unsent(window), "delivery is unknown");
    assert!(window.debug_bounds("agent-terminal").is_some());
}

fn history_prompt(frame: &mut Frame, id: &str, text: &str) {
    let mut entry = agentctl_protocol::Entry::new(
        id,
        frame.sessions[0].address.clone(),
        agentctl_protocol::Author::new(agentctl_protocol::AuthorKind::Human, true),
        text,
    );
    entry.role = Some(agentctl_protocol::ConversationRole::User);
    frame.entries.push(entry);
}

#[test]
fn a_late_record_ends_only_the_inspection_it_confirms() {
    use super::chrome::view_tests::click;
    for action in ["wait", "edit", "hide", "pin", "clear"] {
        with_view(|window, view| {
            window.update(|_, cx| cx.set_reduce_motion(true));
            let mut chat = Chat::open(window, &view);
            chat.answer(window, |f| history_prompt(f, "old", "hi"));
            if action == "pin" {
                click(window, "agent-peek");
            }
            delayed_enter(&mut chat, window, "hi");
            chat.answer(window, |f| {
                history_prompt(f, "peer", "hi");
                f.entries.last_mut().unwrap().author.kind = agentctl_protocol::AuthorKind::Peer;
                history_prompt(f, "punctuation", "hi!");
            });
            assert_eq!(chat.text(window), "hi");
            assert!(window.debug_bounds("agent-terminal").is_some());
            match action {
                "edit" => window.simulate_keystrokes("x enter"),
                "hide" => click(window, "agent-hide-inspection"),
                "clear" => window.simulate_keystrokes("backspace backspace"),
                _ => {}
            }
            pass(window, 30);
            if matches!(action, "hide" | "clear") {
                assert!(window.debug_bounds("agent-terminal").is_none());
            }
            chat.answer(window, |f| history_prompt(f, "new", "hi"));
            assert_eq!(chat.text(window), if action == "edit" { "hix" } else { "" });
            assert_eq!(
                window.debug_bounds("agent-terminal").is_some(),
                action == "pin"
            );
            assert!(chat.notice(window).is_empty());
            let commands: Vec<_> = std::iter::from_fn(|| chat.receiver.try_recv().ok()).collect();
            assert!(inputs(&commands).is_empty(), "nothing is replayed");
        });
    }
}

#[test]
fn a_slow_cursor_does_not_confirm_a_second_copy_of_the_draft() {
    for late in [false, true] {
        with_view(|window, view| {
            window.update(|_, cx| cx.set_reduce_motion(true));
            let mut chat = Chat::open(window, &view);
            chat.cli.draft = "go".into();
            chat.cli.home = true;
            chat.cli.paint(window, &chat.terminal);
            pass(window, 100);
            window.simulate_keystrokes("g o enter");
            pass(window, if late { 1500 } else { 500 });
            let commands: Vec<_> = std::iter::from_fn(|| chat.receiver.try_recv().ok()).collect();
            let keys = inputs(&commands);
            assert_eq!(keys.first().map(Vec::as_slice), Some(&b"\x05"[..]));
            chat.cli.take(&keys[0]);
            chat.cli.paint(window, &chat.terminal);
            // Only the cursor move has reached the terminal. The old text
            // now looks exactly like the echo of a new message.
            pass(window, 500);
            for key in &keys[1..] {
                chat.cli.take(key);
            }
            chat.run(window);
            if late {
                assert!(chat.cli.sent.is_empty());
                assert_eq!(chat.text(window), "go");
            } else {
                assert_eq!(chat.cli.sent, ["go"]);
            }
            assert_eq!(chat.cli.draft, "go");
        });
    }
}

#[test]
fn a_command_does_not_send_another_enter_to_a_slow_terminal() {
    with_view(|window, view| {
        let mut chat = Chat::open(window, &view);
        delayed_enter(&mut chat, window, "/help");
    });
}

#[test]
fn an_unconfirmed_send_keeps_the_notice_for_its_own_draft() {
    with_view(|window, view| {
        let mut chat = Chat::open(window, &view);
        window.simulate_keystrokes("h i enter");
        pass(window, 30);
        chat.cli.draft = "hi".into();
        chat.cli.paint(window, &chat.terminal);
        pass(window, 40);
        chat.answer(window, another);
        window.simulate_keystrokes("n e w");
        pass(window, 12_000);
        assert_eq!(chat.text(window), "new");
        assert!(chat
            .notice(window)
            .contains("draft in its own conversation"));
        assert!(window.debug_bounds("agent-terminal").is_none());
    });
}

#[test]
fn a_returned_first_message_follows_only_its_own_conversation() {
    for (own, late) in [(true, false), (true, true), (false, false), (false, true)] {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            chat.answer(window, nameless);
            delayed_enter(&mut chat, window, "hi");
            if late {
                chat.answer(window, |f| {
                    named(f);
                    f.history_read = Some(false);
                });
            }
            chat.answer(window, |f| {
                named(f);
                f.history_read = Some(true);
                f.age = Some(if own { Age::Own } else { Age::Earlier });
                if !late {
                    history_prompt(f, "first", "hi");
                }
            });
            if late {
                chat.answer(window, |f| history_prompt(f, "first", "hi"));
            }
            assert_eq!(chat.text(window), if own { "" } else { "hi" });
            assert!(window.debug_bounds("agent-terminal").is_none());
        });
    }
}

/// The input line is gone for a moment when the CLI draws its screen again.
/// That is no question.
#[test]
fn a_redraw_of_the_terminal_stops_no_message() {
    with_view(|window, view| {
        window.update(|_, cx| cx.set_reduce_motion(true));
        let mut chat = Chat::open(window, &view);
        copy_picture(window);
        window.simulate_keystrokes("secondary-v");
        pass(window, 0);
        window.simulate_keystrokes("h i enter");
        pass(window, 0);
        let upload = chat.uploads().expect("the picture goes to the host");
        // Meanwhile nothing else uses the line.
        super::chrome::view_tests::click(window, "agent-sessions");
        chat.run(window);
        assert!(chat.cli.keys.is_empty());
        window.update(|_, cx| {
            let terminal = &chat.terminal;
            terminal.update(cx, |t, cx| t.feed(b"\x1b[2J\x1b[H", false, cx));
        });
        // The line is back just before the chat takes it for lost.
        pass(window, 380);
        chat.cli.paint(window, &chat.terminal);
        pass(window, 40);
        chat.stored(window, &view, upload);
        chat.run(window);
        assert_eq!(chat.cli.sent.len(), 1);
    });
}

/// A terminal can lack output for a moment, which nobody has told the chat yet.
/// A message waits for it, and one whose text has begun is completed, unless
/// that takes too long.
#[test]
fn a_message_outlasts_the_output_that_its_terminal_lacks() {
    let ways = [
        ("before its text", 2_000, true),
        ("before its text, with a question", 0, false),
        ("after its text", 2_000, true),
        ("after its text, for long", 11_000, false),
        ("after its Enter", 2_000, true),
        ("after its Enter, for long", 11_000, false),
    ];
    for (when, long, goes) in ways {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            let takes = |chat: &mut Chat| {
                let typed: Vec<_> = std::iter::from_fn(|| chat.receiver.try_recv().ok()).collect();
                let typed = inputs(&typed);
                typed.iter().for_each(|bytes| chat.cli.take(bytes));
                typed
            };
            if when == "before its text, with a question" {
                chat.cli.dialog = Some("Do you want to proceed?");
            }
            if when.starts_with("before") {
                chat.lacks_output(window);
            }
            window.simulate_keystrokes("h i enter");
            window.run_until_parked();
            if when.starts_with("before") {
                assert!(chat.waits(window), "{when}");
            } else {
                assert_eq!(takes(&mut chat), [b"hi"], "{when}");
                if when.starts_with("after its Enter") {
                    chat.cli.paint(window, &chat.terminal);
                    pass(window, 20);
                    assert_eq!(takes(&mut chat), [b"\r"], "{when}");
                }
                chat.lacks_output(window);
            }
            for _ in 0..long / 100 {
                pass(window, 100);
            }
            assert!(takes(&mut chat).is_empty(), "{when}");
            chat.has_all_output(window);
            chat.run(window);
            let sent = usize::from(goes || when.starts_with("after its Enter"));
            assert_eq!(chat.cli.sent.len(), sent, "{when}");
            assert_eq!(chat.unsent(window), sent == 0, "{when}");
            assert_eq!(
                chat.notice(window).starts_with("Delivery uncertain."),
                !goes && sent == 1,
                "{when}"
            );
            assert_eq!(chat.text(window), if goes { "" } else { "hi" }, "{when}");
        });
    }
}

/// The key that leads out of the list of subagents would stop the agent in the
/// line. While output is missing nobody knows whether it has arrived.
#[test]
fn the_list_of_subagents_is_left_once_while_output_is_missing() {
    with_view(|window, view| {
        let mut chat = Chat::open(window, &view);
        let typed = |chat: &mut Chat| {
            let typed: Vec<_> = std::iter::from_fn(|| chat.receiver.try_recv().ok()).collect();
            inputs(&typed)
        };
        chat.cli.list = true;
        chat.cli.paint(window, &chat.terminal);
        pass(window, 100);
        window.simulate_keystrokes("h i enter");
        pass(window, 20);
        assert_eq!(typed(&mut chat), [b"\x1b"]);
        chat.lacks_output(window);
        pass(window, 1_000);
        // What arrives is older than the key.
        chat.has_all_output(window);
        for _ in 0..20 {
            pass(window, 100);
        }
        assert!(typed(&mut chat).is_empty(), "neither a second one nor text");
        chat.cli.take(b"\x1b");
        chat.cli.paint(window, &chat.terminal);
        chat.run(window);
        assert_eq!(chat.cli.sent, ["hi"]);
        assert_eq!(
            chat.cli.keys,
            [b"\x1b".to_vec(), b"hi".to_vec(), b"\r".to_vec()]
        );
    });
}

/// A host that compares terminals by their text gets all of it or nothing, and
/// need not ask a quiet one again.
#[test]
fn a_host_gets_the_text_of_a_terminal_that_has_all_its_output() {
    with_view(|window, view| {
        let chat = Chat::open(window, &view);
        let text = |window: &mut VisualTestContext| {
            window.update(|_, cx| chat.panel.read(cx).test_facts().2)
        };
        chat.lacks_output(window);
        chat.answer(window, |frame| frame.compare = true);
        assert_eq!(text(window), None);
        chat.has_all_output(window);
        pass(window, 100);
        assert!(text(window).is_some_and(|text| text.contains("ready")));
    });
}

/// The composer waits for the host before it changes with the conversation. An
/// Enter meanwhile counts for a new one that has got its name, and for one
/// whose user was warned.
#[test]
fn an_enter_before_the_host_is_sure_does_not_reach_another_conversation() {
    let answers: [(&str, Answer, bool); 5] = [
        ("its name", named, true),
        ("with a message", recorded, false),
        ("an older one", found, false),
        ("nobody can tell", uncertain, false),
        ("of another agent", of_another_agent, true),
    ];
    let known = answers.map(|(what, answer, goes)| (what, nameless as Answer, answer, goes));
    let changed: (&str, Answer, Answer, bool) = ("instead of a known one", found, another, false);
    for (what, before, answer, goes) in known.into_iter().chain([changed]) {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            chat.answer(window, before);
            window.simulate_keystrokes("n o t e");
            chat.answer(window, |frame| {
                unread(answer)(frame);
                frame.ready = what != "instead of a known one";
            });
            let warned = !chat.notice(window).is_empty();
            assert_eq!(warned, what == "of another agent", "{what}");
            window.simulate_keystrokes("enter");
            chat.answer(window, answer);
            chat.run(window);
            assert_eq!(chat.cli.sent.len(), usize::from(goes), "{what}");
            assert_eq!(chat.unsent(window), !goes, "{what}");
            assert_eq!(chat.text(window).is_empty(), goes, "{what}");
        });
    }
}

/// The chat shows already which history its host reads. What is written then is
/// for that one, and waits for it.
#[test]
fn an_enter_while_a_history_is_read_counts_for_its_conversation() {
    let answers: [(&str, Answer, bool); 2] =
        [("the same", found, true), ("another", another, false)];
    for (what, answer, goes) in answers {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            chat.answer(window, nameless);
            chat.answer(window, unread(found));
            assert!(window.debug_bounds("agent-waits").is_some());
            window.simulate_keystrokes("n o enter");
            chat.run(window);
            assert!(chat.cli.keys.is_empty() && chat.waits(window), "{what}");
            chat.answer(window, answer);
            chat.run(window);
            assert_eq!(chat.cli.sent.len(), usize::from(goes), "{what}");
            assert_eq!(chat.unsent(window), !goes, "{what}");
            assert_eq!(chat.text(window).is_empty(), goes, "{what}");
        });
    }
}

/// A new conversation has one name. Nothing that waits for it goes to a second
/// one, however new that is, nor to one that has none. It is in sight again
/// then, with what its user went on writing.
#[test]
fn a_message_for_a_new_conversation_takes_its_first_name_only() {
    let first: Answer = |frame| {
        called(frame, "test");
        named(frame);
    };
    let ways: [(&str, &[Answer], bool); 7] = [
        ("its name", &[first], true),
        ("a second one", &[second], false),
        ("a second one, still read", &[|f| unread(second)(f)], false),
        ("a second one in between", &[second, first], false),
        ("none any more", &[nameless], false),
        ("none in between", &[nameless, first], false),
        ("none, and a second one", &[nameless, second], false),
    ];
    for shown in ["at Enter", "during the wait"] {
        for (what, answers, goes) in ways {
            with_view(|window, view| {
                let case = format!("{what}, {shown}");
                let mut chat = Chat::open(window, &view);
                chat.answer(window, nameless);
                if shown == "at Enter" {
                    // Its record is missing, so the composer waits for it.
                    window.simulate_keystrokes("h i enter");
                    chat.run(window);
                    assert_eq!(std::mem::take(&mut chat.cli.sent), ["hi"]);
                    chat.answer(window, unread(first));
                } else {
                    update(window, &view, |w, _, cx| w.fixture_new(cx));
                    chat.leave(window, &view);
                    chat.come_back(window, &view);
                }
                window.simulate_keystrokes("n o enter");
                chat.run(window);
                chat.answer(window, unread(first));
                chat.run(window);
                assert!(chat.waits(window), "{case}");
                window.simulate_keystrokes("m o r e");
                for answer in answers {
                    chat.answer(window, answer);
                }
                chat.run(window);
                assert_eq!(chat.cli.sent.len(), usize::from(goes), "{case}");
                assert_eq!(chat.unsent(window), !goes, "{case}");
                let text = if goes { "more" } else { "no\n\nmore" };
                assert_eq!(chat.text(window), text, "{case}");
                if what == "none, and a second one" {
                    // What went out before belongs to the first one as well.
                    assert!(window.debug_bounds("agent-pending").is_none(), "{case}");
                }
            });
        }
    }
    // The name on display counts from Enter on, whatever comes right behind.
    with_view(|window, view| {
        let mut chat = Chat::open(window, &view);
        chat.answer(window, nameless);
        window.simulate_keystrokes("h i enter");
        chat.run(window);
        chat.answer(window, unread(first));
        window.simulate_keystrokes("n o");
        let panel = chat.panel.clone();
        window.update(|window, cx| {
            window.dispatch_keystroke(gpui_kit::Keystroke::parse("enter").unwrap(), cx);
            window.defer(cx, move |window, cx| {
                panel.update(cx, |p, cx| p.frame_fixture(second, window, cx));
            });
        });
        chat.run(window);
        assert_eq!(chat.cli.sent, ["hi"]);
        assert!(chat.unsent(window));
        assert_eq!(chat.text(window), "no");
        // So the words go back to it as well.
        chat.answer(window, first);
        assert_eq!(chat.text(window), "no");
    });
}

/// A mark can be in the clipboard while a new conversation gets its name.
#[test]
fn a_picture_that_is_cut_comes_back_in_a_conversation_with_a_name() {
    with_view(|window, view| {
        let chat = Chat::open(window, &view);
        chat.answer(window, nameless);
        copy_picture(window);
        window.simulate_keystrokes("secondary-v");
        pass(window, 0);
        window.simulate_keystrokes("secondary-a secondary-x h i");
        chat.answer(window, named);
        assert_eq!(chat.text(window), "hi");
        assert!(window.debug_bounds("agent-draft-image").is_none());
        window.simulate_keystrokes("secondary-v");
        pass(window, 0);
        assert_eq!(chat.text(window), "hi[Image #1] ");
        assert!(window.debug_bounds("agent-draft-image").is_some());
    });
}

/// Another draft can be there for the conversation that a new one turns out to
/// be, and the next message can be begun already.
#[test]
fn nothing_joins_a_message_that_waits() {
    for picture in [false, true] {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            chat.answer(window, named);
            if picture {
                copy_picture(window);
                window.simulate_keystrokes("secondary-v");
                pass(window, 0);
            } else {
                window.simulate_keystrokes("o l d");
            }
            chat.answer(window, nameless);
            update(window, &view, |w, _, cx| w.fixture_new(cx));
            chat.leave(window, &view);
            chat.come_back(window, &view);
            assert!(window.debug_bounds("agent-draft-image").is_none());
            window.simulate_keystrokes("h i enter n e x t");
            chat.answer(window, named);
            chat.run(window);
            assert_eq!(chat.cli.sent, ["hi"], "a picture: {picture}");
            let old = if picture { "[Image #1] " } else { "old" };
            assert_eq!(chat.text(window), format!("{old}\n\nnext"));
            let image = window.debug_bounds("agent-draft-image");
            assert_eq!(image.is_some(), picture);
            assert!(chat.notice(window).is_empty());
        });
    }
}

/// Several messages can wait. They go out in their order, or come back in it.
#[test]
fn messages_that_wait_keep_their_order() {
    for what in ["they go", "a question", "another conversation", "edit"] {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            chat.leave(window, &view);
            chat.come_back(window, &view);
            window.simulate_keystrokes("o n e enter t w o enter");
            chat.run(window);
            assert!(chat.cli.keys.is_empty() && chat.waits(window), "{what}");
            window.simulate_keystrokes("n e x t");
            match what {
                "a question" => {
                    chat.cli.dialog = Some("Do you want to proceed?");
                    chat.cli.paint(window, &chat.terminal);
                }
                "edit" => {
                    super::chrome::view_tests::click(window, "agent-take-back");
                    chat.run(window);
                    assert!(chat.notice(window).is_empty());
                }
                _ => {}
            }
            let other = what == "another conversation";
            chat.answer(window, if other { another } else { found });
            chat.run(window);
            let (sent, left): (&[&str], _) = match what {
                "they go" => (&["one", "two"], "next"),
                // A draft stays with its conversation.
                "another conversation" => (&[], "one\n\ntwo"),
                _ => (&[], "one\n\ntwo\n\nnext"),
            };
            assert_eq!(chat.cli.sent, sent, "{what}");
            assert_eq!(chat.text(window), left, "{what}");
            let unsent = matches!(what, "a question" | "another conversation");
            assert_eq!(chat.unsent(window), unsent, "{what}");
        });
    }
}

/// A message that comes back while another conversation is on display joins no
/// draft there. It is in front of the draft of its own one, as the notice says.
/// Only an empty composer takes it, so that it stays in sight.
#[test]
fn drafts_of_two_conversations_never_mix() {
    let own: Answer = |frame| {
        called(frame, "test");
        found(frame);
    };
    let picture = |window: &mut VisualTestContext| {
        copy_picture(window);
        window.simulate_keystrokes("secondary-v");
        pass(window, 0);
    };
    // The draft of the other one: its words, and whether it has a picture.
    for (there, pictured) in [("bb", false), ("", true), ("bb", true), ("", false)] {
        with_view(|window, view| {
            window.update(|_, cx| cx.set_reduce_motion(true));
            let case = format!("{there:?}, a picture: {pictured}");
            let mut chat = Chat::open(window, &view);
            let shows_picture =
                |window: &mut VisualTestContext| window.debug_bounds("agent-draft-image").is_some();
            chat.answer(window, another);
            if pictured {
                picture(window);
            }
            if !there.is_empty() {
                window.simulate_keystrokes("b b");
            }
            let there = &*format!("{}{there}", if pictured { "[Image #1] " } else { "" });
            chat.answer(window, own);
            assert_eq!(
                (chat.text(window), shows_picture(window)),
                (String::new(), false)
            );
            chat.answer(window, unread(own));
            window.simulate_keystrokes("o n e enter t w o enter n e x t");
            chat.run(window);
            chat.answer(window, another);
            chat.run(window);
            assert!(chat.cli.keys.is_empty() && chat.unsent(window), "{case}");
            let free = there.is_empty() && !pictured;
            let elsewhere = chat.notice(window).contains("draft");
            assert_eq!(elsewhere, !free, "{case}: {}", chat.notice(window));
            assert_eq!(
                chat.text(window),
                if free { "one\n\ntwo" } else { there },
                "{case}"
            );
            assert_eq!(shows_picture(window), pictured, "{case}");
            chat.answer(window, own);
            let back = if free {
                "next\n\none\n\ntwo"
            } else {
                "one\n\ntwo\n\nnext"
            };
            assert_eq!(chat.text(window), back, "{case}");
            assert!(!shows_picture(window), "{case}");
            window.simulate_keystrokes("enter");
            chat.run(window);
            assert_eq!(chat.cli.sent, [back], "{case}");
            chat.answer(window, another);
            assert_eq!(chat.text(window), there, "{case}");
            assert_eq!(shows_picture(window), pictured, "{case}");
        });
    }
    // Its own pictures go with a message, and one that was added elsewhere
    // stays there with the words.
    for added in [false, true] {
        with_view(|window, view| {
            window.update(|_, cx| cx.set_reduce_motion(true));
            let mut chat = Chat::open(window, &view);
            let pictures = |window: &mut VisualTestContext, chat: &Chat| {
                let shown = window.debug_bounds("agent-draft-image").is_some();
                (chat.text(window), shown)
            };
            if !added {
                chat.answer(window, another);
                window.simulate_keystrokes("b b");
                chat.answer(window, own);
            }
            chat.answer(window, unread(own));
            if !added {
                picture(window);
            }
            window.simulate_keystrokes("a a enter");
            chat.run(window);
            chat.answer(window, another);
            chat.run(window);
            if added {
                assert_eq!(pictures(window, &chat), ("aa".into(), false));
                picture(window);
                assert_eq!(pictures(window, &chat), ("aa[Image #1] ".into(), true));
                chat.answer(window, own);
                assert_eq!(pictures(window, &chat), (String::new(), false));
            } else {
                assert_eq!(pictures(window, &chat), ("bb".into(), false));
                chat.answer(window, own);
                assert_eq!(pictures(window, &chat), ("[Image #1] aa".into(), true));
            }
        });
    }
    // Another picture in the same place makes it another draft.
    with_view(|window, view| {
        window.update(|_, cx| cx.set_reduce_motion(true));
        let mut chat = Chat::open(window, &view);
        chat.answer(window, unread(own));
        picture(window);
        window.simulate_keystrokes("a a enter");
        chat.run(window);
        chat.answer(window, another);
        chat.run(window);
        assert_eq!(chat.text(window), "[Image #1] aa");
        super::chrome::view_tests::click(window, "agent-remove-image");
        pass(window, 0);
        assert_eq!(chat.text(window).trim(), "aa");
        window.simulate_keystrokes("home");
        picture(window);
        assert_eq!(chat.text(window), "[Image #2] aa");
        chat.answer(window, own);
        assert_eq!(chat.text(window), "");
        chat.answer(window, another);
        assert_eq!(chat.text(window), "[Image #1] aa");
    });
}

/// The composer is for the conversation on display, also when messages of two
/// come back at once.
#[test]
fn messages_of_two_conversations_come_back_to_their_own() {
    let own: Answer = |frame| {
        called(frame, "test");
        found(frame);
    };
    for back_at in ["the first", "the second"] {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            chat.answer(window, unread(own));
            window.simulate_keystrokes("o n e enter");
            chat.answer(window, unread(another));
            window.simulate_keystrokes("t w o enter");
            let (here, there) = match back_at {
                "the first" => {
                    chat.answer(window, unread(own));
                    ("one", "two")
                }
                _ => ("two", "one"),
            };
            chat.run(window);
            assert_eq!(chat.text(window), here, "{back_at}");
            assert!(chat.notice(window).contains("draft"), "{back_at}");
            let other = if here == "one" { another } else { own };
            chat.answer(window, other);
            assert_eq!(chat.text(window), there, "{back_at}");
            assert!(chat.cli.keys.is_empty(), "{back_at}");
        });
    }
    // One whose new conversation turns out to be an earlier one belongs there.
    with_view(|window, view| {
        let mut chat = Chat::open(window, &view);
        chat.answer(window, nameless);
        window.simulate_keystrokes("o n");
        chat.answer(window, unread(found));
        window.simulate_keystrokes("e enter");
        for (answer, text) in [(found as Answer, "one"), (another, ""), (own, "one")] {
            chat.answer(window, answer);
            chat.run(window);
            assert_eq!(chat.text(window), text);
        }
        assert!(chat.cli.keys.is_empty());
    });
}

/// Nobody can go back to a new conversation without a name. What was written
/// for it joins the draft in sight, and then stays with that one. Alone in the
/// composer it goes back when nothing has a name again.
#[test]
fn words_for_a_nameless_conversation_stay_where_they_joined_others() {
    for (waits, moves) in [(false, false), (true, false), (true, true)] {
        for there in ["", "bb", "a picture"] {
            with_view(|window, view| {
                let case = format!("a message: {waits}, beside {there:?}, moves: {moves}");
                let mut chat = Chat::open(window, &view);
                chat.answer(window, of_another_agent);
                match there {
                    "" => {}
                    "bb" => window.simulate_keystrokes("b b"),
                    _ => {
                        copy_picture(window);
                        window.simulate_keystrokes("secondary-v");
                        pass(window, 0);
                    }
                }
                chat.answer(window, nameless);
                if waits {
                    update(window, &view, |w, _, cx| w.fixture_new(cx));
                    chat.leave(window, &view);
                    chat.come_back(window, &view);
                }
                window.simulate_keystrokes(if waits { "n o enter" } else { "n o" });
                chat.run(window);
                chat.answer(window, of_another_agent);
                chat.run(window);
                assert!(!chat.notice(window).is_empty(), "{case}");
                let joined = match (there, waits) {
                    // What waited was written before anything in sight.
                    ("bb", true) => "no\n\nbb",
                    ("bb", false) => "bb\n\nno",
                    ("", _) => "no",
                    (_, true) => "no\n\n[Image #1] ",
                    (_, false) => "[Image #1] \n\nno",
                };
                assert_eq!(chat.text(window), joined, "{case}");
                if moves {
                    window.update(|window, cx| {
                        chat.panel.update(cx, |p, cx| p.fixture_moves(window, cx));
                    });
                }
                chat.answer(window, nameless);
                let (back, left) = match there {
                    "" => ("no", ""),
                    _ => ("", joined),
                };
                assert_eq!(chat.text(window), back, "{case}");
                window.simulate_keystrokes("secondary-a backspace");
                chat.answer(window, of_another_agent);
                assert_eq!(chat.text(window), left, "{case}");
                let picture = window.debug_bounds("agent-draft-image").is_some();
                assert_eq!(picture, there == "a picture", "{case}");
                assert!(chat.cli.keys.is_empty(), "{case}");
            });
        }
    }
}

/// With a hint in its line, the terminal gets a key before the text. What
/// changes in that moment counts as well. A text that has begun is completed.
#[test]
fn a_message_is_for_the_same_conversation_until_its_text_begins() {
    let ways: [(&str, &[Answer], bool); 4] = [
        ("the same", &[nameless], true),
        ("another", &[of_another_agent], false),
        (
            "another in between",
            &[|frame| frame.shown = Some(Shown::List), nameless],
            false,
        ),
        ("another, once it has begun", &[of_another_agent], true),
    ];
    for (what, answers, goes) in ways {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            chat.answer(window, nameless);
            let hint = what != "another, once it has begun";
            if hint {
                (chat.cli.draft, chat.cli.home) = ("Try something".into(), true);
                chat.cli.paint(window, &chat.terminal);
                pass(window, 100);
            }
            window.simulate_keystrokes("h i enter");
            window.run_until_parked();
            for answer in answers {
                chat.answer(window, answer);
            }
            chat.run(window);
            let first: &[u8] = if hint { b"\x05" } else { b"hi" };
            assert_eq!(chat.cli.keys[0], first);
            assert_eq!(chat.cli.sent.len(), usize::from(goes), "{what}");
            assert!(goes || chat.cli.keys.len() == 1, "{what}");
            assert_eq!(chat.text(window).is_empty(), goes, "{what}");
            assert_eq!(chat.unsent(window), !goes, "{what}");
        });
    }
}

/// Nobody has pressed Enter. The words stay in sight all the same.
#[test]
fn a_draft_for_a_new_conversation_tells_when_another_one_is_there() {
    let answers: [(&str, Answer, bool); 6] = [
        ("its name", named, true),
        ("with its message", recorded, true),
        ("a second name", second, false),
        ("an older one", found, false),
        ("nobody can tell", uncertain, false),
        ("of another agent", of_another_agent, false),
    ];
    for (what, answer, same) in answers {
        // It can have received the message.
        let message = same || what == "nobody can tell";
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            chat.answer(window, nameless);
            window.simulate_keystrokes("h i enter");
            chat.run(window);
            assert_eq!(chat.cli.sent, ["hi"]);
            window.simulate_keystrokes("n o t e");
            let says = |window: &mut VisualTestContext| {
                pass(window, 0);
                let notice = !chat.notice(window).is_empty();
                let message = window.debug_bounds("agent-pending").is_some();
                (chat.text(window), notice, message)
            };
            if what == "a second name" {
                chat.answer(window, unread(named));
            }
            chat.answer(window, unread(answer));
            if same {
                assert_eq!(says(window), ("note".into(), false, true), "{what}");
            }
            chat.answer(window, answer);
            assert_eq!(says(window), ("note".into(), !same, message), "{what}");
            // The next look finds another one, or that it is the new one still.
            if !same {
                chat.answer(window, another);
                assert_eq!(says(window), ("note".into(), true, false), "{what}");
                chat.answer(window, nameless);
                assert_eq!(says(window), ("note".into(), false, true), "{what}");
            }
        });
    }
}

/// An older host does not say which agent it is. A new conversation that
/// returns is then checked before anybody can write for it.
#[test]
fn a_new_conversation_of_an_unknown_agent_returns_without_its_composer() {
    with_view(|window, view| {
        let mut chat = Chat::open(window, &view);
        let unknown = |frame: &mut Frame| {
            nameless(frame);
            frame.process = None;
        };
        chat.answer(window, unknown);
        update(window, &view, |w, _, cx| w.fixture_new(cx));
        chat.leave(window, &view);
        chat.come_back(window, &view);
        assert!(window.debug_bounds("agent-send").is_none());
        chat.answer(window, unknown);
        assert!(window.debug_bounds("agent-send").is_some());
    });
}

/// A chat that has rested knows nothing about the screen of its terminal. What
/// is typed on its return is for the agent, not for an old question.
#[test]
fn a_question_from_before_a_rest_gets_no_key() {
    use agentctl_protocol::Status;
    let status = |frame: &mut Frame, status| frame.sessions[0].state.status = status;
    let cases = [
        "on the screen",
        "in the session list",
        "on an old screen",
        "behind what somebody reads",
        "before the terminal was attached again",
    ];
    for case in cases {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            let again = case == "before the terminal was attached again";
            let old = !matches!(case, "on the screen" | "in the session list");
            if case == "in the session list" {
                chat.answer(window, |frame| status(frame, Status::Waiting));
            } else {
                chat.cli.dialog = Some("Do you want to proceed?");
                chat.cli.paint(window, &chat.terminal);
            }
            chat.run(window);
            assert!(window.debug_bounds("agent-terminal").is_some(), "{case}");
            chat.leave(window, &view);
            // Somebody has answered it, and the agent waits for a message.
            chat.cli.dialog = None;
            if old {
                window.update(|window, cx| {
                    chat.terminal.update(cx, |t, cx| {
                        if case == "behind what somebody reads" {
                            use crate::terminal::{LocalAction, ScrollStep};
                            t.feed(&b"line\r\n".repeat(60), false, cx);
                            t.local_action(LocalAction::Scroll(ScrollStep::PageUp), window, cx);
                        }
                        t.begin_snapshot(80, 24, again, !again);
                    })
                });
            } else {
                chat.cli.paint(window, &chat.terminal);
            }
            pass(window, 1000);
            chat.come_back(window, &view);
            assert!(window.debug_bounds("agent-terminal").is_none(), "{case}");
            window.simulate_keystrokes("n o enter");
            chat.run(window);
            assert!(chat.waits(window), "{case}");
            chat.answer(window, |frame| status(frame, Status::Idle));
            if old {
                chat.run(window);
                assert!(window.debug_bounds("agent-terminal").is_none(), "{case}");
                assert!(chat.waits(window), "{case}");
                window.update(|window, cx| {
                    chat.terminal.update(cx, |t, cx| {
                        t.snapshot_chunk(chat.cli.screen().as_bytes());
                        t.finish_snapshot(window, cx);
                    })
                });
            }
            assert!(chat.cli.keys.is_empty(), "{case}");
            chat.run(window);
            assert_eq!(chat.cli.sent, ["no"], "{case}");
        });
    }
}

/// A question can be over since the last look, however short ago that was, and
/// before its host has heard of it.
#[test]
fn a_question_that_has_just_been_answered_gets_no_key() {
    use agentctl_protocol::Status;
    let ways = [
        "on a return",
        "in a chat that stayed awake",
        "asked and answered out of sight",
        "in sight",
        "during a redraw",
        "still reported",
        "in output on its way",
        "on a return, in output on its way",
    ];
    for way in ways {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            let reports = |window: &mut VisualTestContext, chat: &Chat, status| {
                chat.answer(window, |frame| frame.sessions[0].state.status = status);
            };
            let away = way == "asked and answered out of sight";
            if away || way == "in a chat that stayed awake" {
                // Nothing has confirmed this one yet.
                window.simulate_keystrokes("h i enter");
                chat.run(window);
                assert_eq!(std::mem::take(&mut chat.cli.sent), ["hi"]);
                chat.cli.keys.clear();
            }
            if away {
                chat.leave(window, &view);
            }
            chat.cli.dialog = Some("Do you want to proceed?");
            chat.cli.paint(window, &chat.terminal);
            if way == "still reported" {
                reports(window, &chat, Status::Waiting);
                pass(window, 100);
            } else {
                pass(window, 500);
            }
            pass(window, 0);
            let shown = window.debug_bounds("agent-terminal").is_some();
            assert!(away || shown, "{way}");
            if matches!(way, "on a return" | "in a chat that stayed awake") {
                chat.leave(window, &view);
            }
            if way == "on a return" {
                chat.come_back(window, &view);
                pass(window, 330);
            }
            let lacks = way.ends_with("in output on its way");
            if way == "on a return, in output on its way" {
                chat.leave(window, &view);
                chat.come_back(window, &view);
                chat.answer(window, |_| {});
                pass(window, 500);
                pass(window, 0);
                assert!(window.debug_bounds("agent-terminal").is_some());
            }
            // Somebody has answered it elsewhere.
            chat.cli.dialog = None;
            if way == "during a redraw" {
                window.update(|_, cx| {
                    chat.terminal
                        .update(cx, |t, cx| t.feed(b"\x1b[?2026h", false, cx))
                });
                pass(window, 100);
                assert!(window.debug_bounds("agent-terminal").is_some());
                window.simulate_keystrokes("n");
                window.update(|_, cx| {
                    chat.terminal
                        .update(cx, |t, cx| t.feed(b"\x1b[2J\x1b[?2026l", false, cx))
                });
            }
            if lacks {
                chat.lacks_output(window);
            } else {
                chat.cli.paint(window, &chat.terminal);
            }
            match way {
                "on a return" => pass(window, 25),
                "in sight" | "still reported" => {}
                _ if lacks => {}
                _ => chat.look(window, &view),
            }
            window.simulate_keystrokes(if way == "during a redraw" { "o" } else { "n o" });
            assert_eq!(chat.text(window), "no", "{way}");
            if way == "still reported" {
                reports(window, &chat, Status::Idle);
            }
            window.simulate_keystrokes("enter");
            if way == "on a return" {
                chat.answer(window, |_| {});
            }
            if lacks {
                chat.run(window);
                assert!(chat.cli.keys.is_empty() && chat.waits(window), "{way}");
                chat.has_all_output(window);
            }
            chat.run(window);
            assert_eq!(chat.cli.keys, [&b"no"[..], b"\r"], "{way}");
        });
    }
}

/// Whatever its user enters for a question that may be over stays in sight in
/// the composer, and sends nothing. A terminal that the user has chosen takes
/// everything, as without a chat.
#[test]
fn what_is_entered_for_a_question_that_may_be_over_is_in_the_composer() {
    use gpui_kit::EntityInputHandler as _;
    let entered = [
        ("enter", ""),
        ("up", ""),
        ("a composed letter", "é"),
        ("a dictated line", "é\nè"),
        ("a paste", "mine"),
        ("a pasted picture", "[Image #1] "),
    ];
    for (what, left) in entered {
        with_view(|window, view| {
            window.update(|_, cx| cx.set_reduce_motion(true));
            let mut chat = Chat::open(window, &view);
            let enter = |window: &mut VisualTestContext, chat: &Chat| match what {
                // No key comes with it.
                "a composed letter" | "a dictated line" => window.update(|window, cx| {
                    let terminal = &chat.terminal;
                    terminal.update(cx, |t, cx| t.replace_text_in_range(None, left, window, cx));
                }),
                "a paste" | "a pasted picture" => {
                    if what == "a paste" {
                        let item = ClipboardItem::new_string(left.into());
                        window.update(|_, cx| cx.write_to_clipboard(item));
                    } else {
                        copy_picture(window);
                    }
                    update(window, &view, |w, window, cx| {
                        w.run_command(super::KeyCommand::Paste, window, cx)
                    });
                }
                key => window.simulate_keystrokes(key),
            };
            window.simulate_keystrokes("n o t e");
            chat.cli.dialog = Some("Do you want to proceed?");
            chat.cli.paint(window, &chat.terminal);
            chat.run(window);
            super::chrome::view_tests::click(window, "agent-terminal");
            pass(window, 0);
            chat.cli.dialog = None;
            chat.lacks_output(window);
            enter(window, &chat);
            pass(window, 0);
            assert_eq!(chat.text(window), format!("note{left}"), "{what}");
            assert!(window.debug_bounds("agent-pending").is_none(), "{what}");
            window.update(|window, cx| {
                let (_, _, writes) = chat.panel.read(cx).test_draft_state(window, cx);
                assert!(writes, "{what}");
            });
            chat.has_all_output(window);
            chat.run(window);
            assert!(chat.cli.keys.is_empty(), "{what}");

            // One that is still open has the keyboard again.
            window.simulate_keystrokes("secondary-a backspace");
            chat.cli.dialog = Some("Do you want to proceed?");
            chat.cli.paint(window, &chat.terminal);
            chat.run(window);
            super::chrome::view_tests::click(window, "agent-terminal");
            pass(window, 0);
            chat.lacks_output(window);
            window.simulate_keystrokes("enter");
            chat.has_all_output(window);
            pass(window, 500);
            pass(window, 0);
            assert!(chat.cli.keys.is_empty(), "{what}");
            enter(window, &chat);
            chat.run(window);
            // The path of a picture follows once it was stored.
            let keys = usize::from(what != "a pasted picture");
            assert_eq!(chat.cli.keys.len(), keys, "{what}");
        });
    }
    // The letter comes with the change that ends a question, before anything
    // is drawn, and the host still reports it.
    with_view(|window, view| {
        let mut chat = Chat::open(window, &view);
        chat.cli.dialog = Some("Do you want to proceed?");
        chat.cli.paint(window, &chat.terminal);
        chat.answer(window, |f| {
            f.sessions[0].state.status = agentctl_protocol::Status::Waiting;
        });
        chat.run(window);
        chat.cli.dialog = None;
        window.update(|window, cx| {
            assert!(chat.terminal.read(cx).has_focus(window));
            chat.terminal.update(cx, |t, cx| {
                t.feed(chat.cli.screen().as_bytes(), false, cx);
                t.replace_text_in_range(None, "é", window, cx);
            });
        });
        chat.run(window);
        assert!(chat.cli.keys.is_empty());
        assert_eq!(chat.text(window), "é");
    });
    // With a list in its place it takes nothing that nobody would see.
    with_view(|window, view| {
        window.update(|_, cx| cx.set_reduce_motion(true));
        let mut chat = Chat::open(window, &view);
        super::chrome::view_tests::click(window, "agent-prompts");
        chat.cli.dialog = Some("Do you want to proceed?");
        chat.cli.paint(window, &chat.terminal);
        chat.run(window);
        super::chrome::view_tests::click(window, "agent-terminal");
        pass(window, 0);
        chat.cli.dialog = None;
        chat.lacks_output(window);
        window.simulate_keystrokes("n o");
        chat.has_all_output(window);
        chat.run(window);
        assert!(chat.cli.keys.is_empty());
        assert_eq!(chat.text(window), "");
    });
    for chosen in ["shown by the user", "still reported"] {
        with_view(|window, view| {
            window.update(|_, cx| cx.set_reduce_motion(true));
            let mut chat = Chat::open(window, &view);
            let lacks = chosen == "shown by the user";
            if lacks {
                super::chrome::view_tests::click(window, "agent-peek");
            } else {
                chat.answer(window, |f| {
                    f.sessions[0].state.status = agentctl_protocol::Status::Waiting;
                });
            }
            pass(window, 0);
            super::chrome::view_tests::click(window, "agent-terminal");
            pass(window, 0);
            if lacks {
                chat.lacks_output(window);
            }
            window.simulate_keystrokes("h i");
            chat.has_all_output(window);
            chat.run(window);
            assert_eq!(chat.cli.keys, [b"h", b"i"], "{chosen}");
            assert_eq!(chat.text(window), "", "{chosen}");
        });
    }
}

/// One that is still open gets the keyboard once the host has answered and the
/// chat has looked, unless somebody writes already.
#[test]
fn an_open_question_has_the_keyboard_again_after_a_look() {
    for writes in [false, true] {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            chat.cli.dialog = Some("Do you want to proceed?");
            chat.cli.paint(window, &chat.terminal);
            chat.run(window);
            chat.leave(window, &view);
            chat.come_back(window, &view);
            pass(window, 1000);
            pass(window, 0);
            assert!(window.debug_bounds("agent-terminal").is_none());
            if writes {
                window.simulate_keystrokes("n o enter");
            }
            chat.answer(window, |_| {});
            pass(window, 500);
            pass(window, 0);
            assert!(window.debug_bounds("agent-terminal").is_some());
            assert_eq!(chat.unsent(window), writes, "it cannot take a message");
            window.simulate_keystrokes("1");
            chat.run(window);
            let typed: &[&[u8]] = if writes { &[] } else { &[b"1"] };
            assert_eq!(chat.cli.keys, typed);
            assert_eq!(chat.text(window), if writes { "no1" } else { "" });
        });
    }
}

/// Enter counts for a minute, and only while its user stays in the chat with
/// the same conversation. That this is so again a moment later does not count.
#[test]
fn what_speaks_against_a_message_that_waits_does_so_for_good() {
    let ways = [
        "terminal",
        "minute",
        "sleep",
        "another conversation",
        "a new conversation",
        "another conversation during the check",
        "another agent during the check",
        "a list during the check",
        "no answer",
        "question",
    ];
    for way in ways {
        with_view(|window, view| {
            let mut chat = Chat::open(window, &view);
            chat.leave(window, &view);
            // Its terminal or its history keeps the message waiting.
            let checks = way.ends_with("during the check");
            if checks {
                chat.lacks_output(window);
            }
            chat.come_back(window, &view);
            window.simulate_keystrokes("n o enter");
            chat.run(window);
            let toggle = |window: &mut VisualTestContext| {
                update(window, &view, |w, window, cx| {
                    w.toggle_focused_agent(window, cx)
                });
                pass(window, 0);
            };
            match way {
                "terminal" => toggle(window),
                "minute" => pass(window, 60_000),
                // Timers stand still while the machine sleeps.
                "sleep" => window.update(|_, cx| {
                    let minute = std::time::Duration::from_secs(60);
                    chat.panel.update(cx, |p, _| p.fixture_slept(minute));
                }),
                _ => {
                    chat.answer(window, |frame| frame.history_read = Some(checks));
                    chat.run(window);
                    assert!(chat.waits(window), "{way}");
                    let before = window.update(|_, cx| chat.panel.read(cx).frame().clone());
                    chat.answer(window, |frame| match way {
                        _ if way.starts_with("another conversation") => another(frame),
                        "a new conversation" => nameless(frame),
                        "another agent during the check" => {
                            frame.process = Some(super::agent::fixture_process(124));
                        }
                        "a list during the check" => frame.shown = Some(Shown::List),
                        "no answer" => {
                            nameless(frame);
                            frame.shown = Some(Shown::Unclear);
                        }
                        _ => {
                            let asks = agentctl_protocol::Status::Waiting;
                            frame.sessions[0].state.status = asks;
                        }
                    });
                    chat.answer(window, |frame| *frame = before);
                    chat.answer(window, |frame| frame.history_read = Some(true));
                    if checks {
                        chat.has_all_output(window);
                    }
                }
            }
            chat.answer(window, |_| {});
            chat.run(window);
            if way == "terminal" {
                rests(chat.requests.try_recv().ok());
                toggle(window);
                chat.answer(window, |_| {});
                chat.run(window);
            }
            assert!(chat.cli.sent.is_empty(), "{way}");
            let left = (chat.text(window), chat.unsent(window));
            assert_eq!(left, ("no".into(), true), "{way}");
        });
    }
}

/// The overview cannot say anything about a terminal whose process nobody
/// knows. That does not mean that its agent has ended.
#[test]
fn the_terminal_is_back_when_the_agent_of_a_resting_chat_has_ended() {
    for known in [true, false] {
        with_view(|window, view| {
            let model = if known {
                agent_model()
            } else {
                attached_model()
            };
            let mut receiver = setup(window, &view, model);
            let mut cli = Cli::default();
            let (panel, _, mut requests) = open_chat(window, &view, &mut receiver, &mut cli);
            window
                .update(|window, cx| panel.update(cx, |p, cx| p.frame_fixture(found, window, cx)));
            update(window, &view, |w, window, cx| w.show_settings(window, cx));
            pass(window, 0);
            let _wake = rests(requests.try_recv().ok());
            let shown = |window: &mut VisualTestContext| {
                update(window, &view, |w, _, _| {
                    w.panes.values().any(|p| p.show_agent)
                })
            };
            // A restart of the CLI is no end, but the tab says that it is gone.
            let named = |window: &mut VisualTestContext| {
                update(window, &view, |w, _, cx| {
                    w.panes.keys().any(|key| w.pane_agent(key, cx).is_some())
                })
            };
            update(window, &view, |w, _, cx| w.fixture_no_agents(cx));
            assert!(!named(window));
            pass(window, 500);
            update(window, &view, |w, _, cx| {
                w.fixture_running(&["p0"], true, cx)
            });
            assert!(named(window));
            pass(window, 1100);
            assert!(shown(window));
            update(window, &view, |w, _, cx| w.fixture_no_agents(cx));
            pass(window, 1100);
            assert_eq!(shown(window), !known);
        });
    }
}

#[test]
fn an_agent_that_has_run_for_long_is_not_shown_as_starting() {
    with_view(|window, view| {
        let _receiver = setup(window, &view, agent_model());
        // This answer was made before the host was asked about the terminal.
        update(window, &view, |w, _, cx| {
            w.tab_prefs.agent_chat = Some(true);
            w.fixture_no_agents(cx);
        });
        pass(window, 0);
        update(window, &view, |w, _, cx| {
            w.fixture_running(&["p0"], false, cx)
        });
        // Before the host of the chat can say anything.
        for _ in 0..3 {
            window.update(|window, cx| window.draw(cx).clear(cx));
            assert!(window.debug_bounds("agent-starting").is_none());
        }
    });
}

#[test]
fn without_the_integration_nothing_of_the_agents_shows() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        open_chat(window, &view, &mut receiver, &mut cli);
        let switch = |window: &mut VisualTestContext, on: bool| {
            update(window, &view, |w, _, cx| {
                w.tab_prefs.agents = on;
                w.agents_switched(cx);
            });
            pass(window, 0);
        };
        assert!(window.debug_bounds("agent-composer").is_some());
        switch(window, false);
        for part in ["agent-composer", "agent-strip", "drawer-agents"] {
            assert!(window.debug_bounds(part).is_none(), "{part}");
        }
        update(window, &view, |w, window, cx| {
            w.toggle_focused_agent(window, cx);
            assert!(w.panes.values().all(|p| p.agent.is_none()));
        });
        // The terminal has the keyboard and all keys of its own.
        cli.keys.clear();
        switch(window, true);
        update(window, &view, |w, window, cx| {
            w.toggle_focused_agent(window, cx);
            assert!(w.panes.values().any(|p| p.show_agent));
        });
        // Words that were not sent wait for the integration to come back.
        pass(window, 0);
        let panel = update(window, &view, |w, window, cx| {
            let panel = w.panes.values().find_map(|p| p.agent.clone()).unwrap();
            panel.update(cx, |p, cx| {
                p.fixture_chat(window, cx);
                p.focus_draft(window, cx);
            });
            panel
        });
        pass(window, 0);
        window.simulate_keystrokes("a b");
        switch(window, false);
        assert!(window.debug_bounds("agent-composer").is_none());
        switch(window, true);
        update(window, &view, |w, window, cx| {
            w.toggle_focused_agent(window, cx);
        });
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "ab"));
        update(window, &view, |w, _, _| {
            assert!(w.panes.values().any(|p| p.agent.as_ref() == Some(&panel)));
        });
    });
}

#[test]
fn a_step_has_a_ring_while_it_runs_and_a_working_agent_keeps_its_rays() {
    use super::shell_profiles::agent_color;
    use super::working::painted::{self, Sign};
    use agentctl_protocol::ActivityStatus;
    use gpui_kit::component::ActiveTheme as _;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, ..) = open_chat(window, &view, &mut receiver, &mut cli);
        // Whether the step runs, and the signs of the next change.
        let signs = |window: &mut VisualTestContext, status| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| p.step_fixture(status, window, cx));
            });
            pass(window, 0);
            painted::take();
            pass(window, 125);
            let runs = window.update(|_, cx| panel.read(cx).turns());
            (runs, painted::take())
        };
        let (rays, ring) = window.update(|_, cx| {
            let accent = agent_color("claude", cx);
            let muted = cx.theme().muted_foreground;
            ((Sign::Rays, accent), (Sign::Ring, muted))
        });
        let (runs, shown) = signs(window, ActivityStatus::Started);
        assert!(runs);
        assert!(window.debug_bounds("agent-working").is_some());
        assert!(shown.contains(&rays) && shown.contains(&ring), "{shown:?}");
        assert!(shown.iter().all(|sign| [rays, ring].contains(sign)));
        // The agent goes on without the step.
        let (runs, shown) = signs(window, ActivityStatus::Completed);
        assert!(!runs);
        assert!(window.debug_bounds("agent-working").is_some());
        assert!(!shown.is_empty() && shown.iter().all(|sign| *sign == rays));
    });
}

/// Its output is read again while it is on display, and stays when it ends.
#[test]
fn a_background_shell_shows_what_it_prints() {
    use super::agent::TestRequest;
    use super::chrome::view_tests::click;
    use splitty_client_core::agent::ShellOutput;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, _, mut requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let shell = |window: &mut VisualTestContext, runs: bool| {
            window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_shell(runs, cx)));
            pass(window, 0);
        };
        let asked = |requests: &mut mpsc::Receiver<_>| {
            std::iter::from_fn(|| requests.try_recv().ok()).find_map(|request| match request {
                TestRequest::Shell(id, answer) => Some((id, answer)),
                _ => None,
            })
        };
        let printed = |text: &str| {
            Some(ShellOutput {
                text: text.into(),
                cut: false,
            })
        };
        let shows = |window: &mut VisualTestContext| {
            pass(window, 0);
            window
                .debug_bounds("agent-shell-output")
                .map(|b| b.size.height)
        };
        shell(window, true);
        assert!(asked(&mut requests).is_none(), "nobody reads it");
        click(window, "agent-shell");
        assert!(shows(window).is_none());
        let (id, answer) = asked(&mut requests).unwrap();
        assert_eq!(id, "task1");
        answer.send(printed("ready")).unwrap();
        let one = shows(window).unwrap();

        pass(window, 1000);
        let (_, answer) = asked(&mut requests).unwrap();
        answer.send(printed("ready\nGET /\nGET /")).unwrap();
        assert!(shows(window).unwrap() > one);

        // The host cannot read it any more.
        shell(window, false);
        pass(window, 1000);
        asked(&mut requests).unwrap().1.send(None).unwrap();
        assert!(shows(window).unwrap() > one);

        pass(window, 3000);
        assert!(asked(&mut requests).is_none(), "it has ended");

        click(window, "agent-shell");
        assert!(shows(window).is_none());
        pass(window, 3000);
        assert!(asked(&mut requests).is_none());
    });
}

#[test]
fn messages_that_wait_come_back_into_the_composer() {
    use super::chrome::view_tests::click;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.step_fixture(agentctl_protocol::ActivityStatus::Started, window, cx);
                p.focus_draft(window, cx);
            });
        });
        let draft = |window: &mut VisualTestContext| {
            window.update(|_, cx| panel.read(cx).draft_text(cx).to_string())
        };
        let send = |window: &mut VisualTestContext,
                    receiver: &mut mpsc::Receiver<WorkerCommand>,
                    cli: &mut Cli,
                    keys: &str| {
            window.simulate_keystrokes(keys);
            for _ in 0..3 {
                cli.run(window, receiver, &terminal);
            }
        };
        cli.queue = Some(Vec::new());
        send(
            window,
            &mut receiver,
            &mut cli,
            "o n e shift-enter t w o enter",
        );
        send(window, &mut receiver, &mut cli, "t h r e e enter");
        assert_eq!(cli.queue.as_deref().unwrap(), ["one\ntwo", "three"]);
        std::thread::sleep(std::time::Duration::from_millis(1600));
        window.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
        pass(window, 0);
        window.simulate_keystrokes("n e w");
        // The first one is taken up in the same moment.
        cli.queue.as_mut().unwrap().remove(0);
        click(window, "agent-take-back");
        for _ in 0..6 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!((cli.draft.as_str(), cli.sent.len()), ("", 0));
        assert_eq!(draft(window), "three\n\nnew");
    });
}

fn codex_thread(frame: &mut Frame) {
    let address = agentctl_protocol::Address::new("codex", "thread").unwrap();
    frame.foreground = Some("codex".into());
    frame.target = Some(splitty_client_core::agent::Target::manual(address.clone()));
    let s = &mut frame.sessions[0];
    s.address = address.clone();
    s.backend = "codex".into();
    s.id = "thread".into();
    s.state.status = agentctl_protocol::Status::Busy;
    for entry in &mut frame.entries {
        entry.session = address.clone();
    }
}

#[test]
fn codex_mode_and_the_saved_goal_follow_separate_reports() {
    use super::chrome::view_tests::click;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        cli.codex = true;
        cli.paint(window, &terminal);
        let report = |window: &mut VisualTestContext, effort: &str, goal: bool, stale: bool| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.frame_fixture(
                        |frame| {
                            codex_thread(frame);
                            frame.sessions[0].state.stale = Some(stale);
                            frame.context.get_or_insert_default().effort = Some(effort.into());
                            frame.active_goal = Some(goal);
                            frame.goal = goal.then(|| "Test the export".into());
                        },
                        window,
                        cx,
                    );
                });
            });
            pass(window, 200);
        };
        let shown = |window: &mut VisualTestContext| {
            (
                window.debug_bounds("agent-session-mode").is_some(),
                window.debug_bounds("agent-goal").is_some(),
            )
        };
        report(window, "persistent", false, false);
        assert_eq!(shown(window), (true, false));
        report(window, "persistent", true, false);
        assert_eq!(shown(window), (true, true));
        report(window, "high", true, false);
        assert_eq!(shown(window), (false, true));
        report(window, "persistent", true, true);
        assert_eq!(shown(window), (false, false));
        report(window, "high", false, false);
        click(window, "agent-show-commands");
        window.simulate_keystrokes("g o a l tab");
        pass(window, 50);
        assert!(window.debug_bounds("agent-command-hint").is_some());
        window.simulate_keystrokes("t e s t");
        pass(window, 50);
        assert!(window.debug_bounds("agent-command-hint").is_some());
        assert_eq!(
            window.update(|_, cx| panel.read(cx).draft_text(cx).to_string()),
            "/goal test"
        );
        assert_eq!(shown(window), (false, false));
        window.simulate_keystrokes("secondary-a backspace");
        pass(window, 50);
        assert!(window.debug_bounds("agent-command-hint").is_none());
        assert!(
            inputs(&std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>()).is_empty()
        );
    });
}

#[test]
fn an_incoming_codex_delegation_is_readable_outside_the_prompt_list() {
    use super::chrome::view_tests::click;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        cli.codex = true;
        cli.paint(window, &terminal);
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.frame_fixture(
                    |frame| {
                        codex_thread(frame);
                        let id = "019a5f00-1111-7222-8333-444455556667";
                        let mut sender = frame.sessions[0].clone();
                        sender.address = agentctl_protocol::Address::new("codex", id).unwrap();
                        sender.id = id.into();
                        sender.name = Some("Export tests".into());
                        frame.sessions.push(sender);
                        let peer = frame.entries.iter_mut().find(|e| e.id == "peer").unwrap();
                        peer.text = format!(
                            "<codex_delegation>\n  <source_thread_id>{id}</source_thread_id>\n  <input>Check the export</input>\n</codex_delegation>"
                        );
                    },
                    window,
                    cx,
                );
            });
        });
        pass(window, 200);
        click(window, "agent-copy-peer");
        assert_eq!(
            window.read_from_clipboard().unwrap().text().unwrap(),
            "Check the export"
        );
        click(window, "agent-prompts");
        pass(window, 100);
        assert!(window.debug_bounds("agent-copy-peer").is_none());
        assert!(window.debug_bounds("agent-copy-first").is_some());
        assert!(
            inputs(&std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>()).is_empty()
        );
    });
}

#[test]
fn a_queued_codex_question_opens_only_on_request_and_keeps_the_draft() {
    use super::chrome::view_tests::click;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        cli.codex = true;
        cli.paint(window, &terminal);
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.frame_fixture(codex_thread, window, cx);
                p.focus_draft(window, cx);
            });
        });
        let feed = |window: &mut VisualTestContext, text: &str| {
            window.update(|_, cx| terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx)));
        };
        let shown = "\x1b[2J\x1b[H• Queued follow-up inputs\r\n  ? 1 question\r\n    shift+← to answer\r\n\r\n\r\n› \x1b7Ask Codex to do anything\r\n\r\n  ready\x1b8";
        let button = "agent-open-question";
        let keys = |rx: &mut mpsc::Receiver<WorkerCommand>| {
            inputs(&std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>())
        };
        window.simulate_keystrokes("n o");
        feed(window, shown);
        pass(window, 200);
        assert!(window.debug_bounds(button).is_some());
        assert!(window.debug_bounds("agent-call").is_none());
        window.simulate_keystrokes("t e shift-left right");
        assert!(keys(&mut receiver).is_empty());
        // The last drawing can still be on screen while the offer goes away.
        feed(window, "\x1b[?2026h\x1b[2J");
        click(window, button);
        assert!(keys(&mut receiver).is_empty());
        feed(window, "\x1b[?2026l");
        cli.paint(window, &terminal);
        pass(window, 200);
        assert!(window.debug_bounds(button).is_none());
        // A complete screen with the same prompt but no offer also
        // invalidates a click before the next scheduled scan.
        feed(window, shown);
        pass(window, 200);
        cli.paint(window, &terminal);
        click(window, button);
        assert!(keys(&mut receiver).is_empty());
        feed(window, shown);
        pass(window, 200);
        click(window, button);
        click(window, button);
        assert_eq!(keys(&mut receiver), [b"\x1b[1;2D"]);
        window.simulate_keystrokes("enter");
        pass(window, 250);
        assert!(keys(&mut receiver).is_empty());
        assert_eq!(
            window.update(|_, cx| panel.read(cx).draft_text(cx).to_string()),
            "note"
        );
        feed(window, &shown.replace("1 question", "2 questions"));
        pass(window, 1500);
        click(window, button);
        assert!(keys(&mut receiver).is_empty());
        pass(window, 2000);
        assert!(window.debug_bounds("agent-stop-waiting").is_some());
        click(window, button);
        window.simulate_keystrokes("enter");
        pass(window, 250);
        assert!(keys(&mut receiver).is_empty());
        cli.dialog = Some("Which option?");
        cli.paint(window, &terminal);
        pass(window, 100);
        pass(window, 500);
        assert!(window.debug_bounds("agent-call").is_some());
        assert!(window.debug_bounds(button).is_none());
        assert!(keys(&mut receiver).is_empty());
        // Codex shows the cursor on the selected option only for free text.
        click(window, "agent-terminal");
        let other = "\x1b[2J\x1b[H• Queued follow-up inputs\r\n\r\n  Which option?\r\n\r\n    1. Yes\r\n  › 2. \x1b7Other\r\n\r\n  enter submit   ^] skip   shift+→ main prompt\x1b8";
        feed(window, other);
        pass(window, 200);
        assert!(window.debug_bounds("agent-call").is_some());
        window.simulate_keystrokes("x");
        assert_eq!(keys(&mut receiver), [b"x"]);
        feed(window, &other.replace("\x1b7Other", "x\x1b7"));
        pass(window, 200);
        window.simulate_keystrokes("enter");
        assert_eq!(keys(&mut receiver), [b"\r"]);
        cli.dialog = None;
        cli.paint(window, &terminal);
        pass(window, 200);
        assert!(window.debug_bounds("agent-call").is_none());
        assert_eq!(
            window.update(|_, cx| panel.read(cx).draft_text(cx).to_string()),
            "note"
        );
        // A recorded answer leaves the draft alone. Copy and search only
        // expose the answer, even when the characters span several bytes.
        let reply = r#"<send_user_message_question_reply>
[{"answer":"Für den Export","question":"Which scope?","questionItemId":"internal"}]
</send_user_message_question_reply>"#;
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.frame_fixture(
                    |frame| {
                        let mut answer = frame.entries[0].clone();
                        answer.id = "reply".into();
                        answer.text = reply.into();
                        frame.entries.push(answer);
                    },
                    window,
                    cx,
                );
            });
        });
        pass(window, 100);
        click(window, "agent-copy-reply");
        assert_eq!(
            window.read_from_clipboard().unwrap().text().unwrap(),
            "Für den Export"
        );
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                assert_eq!(p.entries_fixture().last().unwrap().text, reply);
                assert_eq!(p.draft_text(cx), "note");
                assert!(p.open_find(window, cx));
            });
        });
        window.simulate_keystrokes("i n t e r n a l");
        pass(window, 100);
        assert!(window.debug_bounds("agent-copy-reply").is_none());
        window.simulate_keystrokes("secondary-a e x p o r t");
        pass(window, 100);
        assert!(window.debug_bounds("agent-copy-reply").is_some());
        window.simulate_keystrokes("escape");
        pass(window, 100);
        feed(window, shown);
        pass(window, 200);
        window.update(|_, cx| terminal.update(cx, |t, _| t.set_silent(true)));
        click(window, button);
        assert!(keys(&mut receiver).is_empty());
        window.update(|_, cx| terminal.update(cx, |t, _| t.set_silent(false)));
        window.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
        pass(window, 100);
        click(window, button);
        assert_eq!(keys(&mut receiver), [b"\x1b[1;2D"]);
        pass(window, 3100);
        click(window, "agent-stop-waiting");
        pass(window, 100);
        assert!(window.debug_bounds("agent-stop-waiting").is_none());
        assert_eq!(
            window.update(|_, cx| panel.read(cx).draft_text(cx).to_string()),
            "note"
        );
        assert!(keys(&mut receiver).is_empty());
        window.update(|_, cx| terminal.update(cx, |t, cx| t.lose(cx)));
        click(window, button);
        assert!(keys(&mut receiver).is_empty());
    });
}

#[test]
fn a_message_that_waits_can_go_out_now() {
    use super::chrome::view_tests::click;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.step_fixture(agentctl_protocol::ActivityStatus::Started, window, cx);
                p.focus_draft(window, cx);
            });
        });
        cli.queue = Some(Vec::new());
        window.simulate_keystrokes("w a i t enter");
        for _ in 0..3 {
            cli.run(window, &mut receiver, &terminal);
        }
        // It is paler only where it has to wait, not on its way.
        assert!(window.debug_bounds("agent-pending").is_some());
        assert!(window.debug_bounds("agent-bubble-waits").is_none());
        std::thread::sleep(std::time::Duration::from_millis(1600));
        window.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
        pass(window, 0);
        assert!(window.debug_bounds("agent-bubble-waits").is_some());
        // The CLI reads this key in the newer key protocol only.
        window.update(|_, cx| terminal.update(cx, |t, cx| t.feed(b"\x1b[>1u", false, cx)));
        window.simulate_keystrokes("n e x t");
        // Text in the terminal would go along, so nothing is pressed.
        cli.draft = "secret".into();
        cli.paint(window, &terminal);
        let before = cli.keys.len();
        click(window, "agent-send-now");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!((cli.keys.len(), cli.draft.as_str()), (before, "secret"));
        cli.draft.clear();
        cli.paint(window, &terminal);
        click(window, "agent-send-now");
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent, ["wait"]);
        assert_eq!(cli.keys.last().unwrap(), b"\x1b[13;5u");
        // What the user writes meanwhile stays where it is.
        let draft = window.update(|_, cx| panel.read(cx).draft_text(cx).to_string());
        assert_eq!(draft, "next");
        pass(window, 0);
        assert!(window.debug_bounds("agent-send-now").is_none());
        window.update(|window, cx| panel.update(cx, |p, cx| p.record_fixture("wait", window, cx)));
        pass(window, 0);
        assert!(window.debug_bounds("agent-bubble-waits").is_none());

        // An Enter waits until the CLI has reacted.
        let enter = |window: &mut VisualTestContext| {
            window.update(|window, cx| panel.update(cx, |p, cx| p.focus_draft(window, cx)));
            window.simulate_keystrokes("enter");
            pass(window, 200);
        };
        enter(window);
        for _ in 0..3 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!(cli.queue.as_deref().unwrap(), ["next"]);
        std::thread::sleep(std::time::Duration::from_millis(1600));
        window.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
        pass(window, 0);
        window.simulate_keystrokes("l a s t");
        click(window, "agent-send-now");
        enter(window);
        let typed: Vec<_> = std::iter::from_fn(|| receiver.try_recv().ok()).collect();
        assert_eq!(inputs(&typed), [b"\x1b[13;5u"]);
        let draft = window.update(|_, cx| panel.read(cx).draft_text(cx).to_string());
        assert_eq!(draft, "", "it waits in the chat");
    });
}

#[test]
fn messages_behind_a_report_go_out_now_as_well() {
    use super::chrome::view_tests::click;
    const NOTICE: &str = "The terminal still shows a waiting message.";
    const TYPED: &str = "typed in the terminal";
    for (recorded, last) in [(true, "two"), (true, TYPED), (false, "two")] {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.step_fixture(agentctl_protocol::ActivityStatus::Started, window, cx);
                    p.focus_draft(window, cx);
                });
            });
            window.update(|_, cx| terminal.update(cx, |t, cx| t.feed(b"\x1b[>1u", false, cx)));
            cli.queue = Some(Vec::new());
            for keys in ["o n e enter", "t w o enter"] {
                if last == TYPED && keys.starts_with('t') {
                    continue;
                }
                window.simulate_keystrokes(keys);
                for _ in 0..3 {
                    cli.run(window, &mut receiver, &terminal);
                }
            }
            let queue = cli.queue.as_mut().unwrap();
            if last == TYPED {
                queue.push(TYPED.into());
            }
            assert_eq!(*queue, ["one", last]);
            queue.insert(1, REPORT.into());
            cli.paint(window, &terminal);
            std::thread::sleep(std::time::Duration::from_millis(1600));
            window.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
            pass(window, 0);
            let presses = |cli: &Cli| {
                let keys = cli.keys.iter().filter(|k| *k == b"\x1b[13;5u");
                keys.count()
            };
            let problem = |window: &mut VisualTestContext| {
                window.update(|_, cx| panel.read(cx).problem_fixture())
            };
            click(window, "agent-send-now");
            cli.run(window, &mut receiver, &terminal);
            // The screen looks as before, so nobody knows yet what the key did.
            assert_eq!(cli.sent, ["one"]);
            assert_eq!(presses(&cli), 1);
            if recorded {
                window.update(|window, cx| {
                    panel.update(cx, |p, cx| p.record_fixture("one", window, cx))
                });
                for _ in 0..2 {
                    cli.run(window, &mut receiver, &terminal);
                    assert_eq!(cli.sent, ["one", last]);
                    assert_eq!(presses(&cli), 2);
                }
            } else {
                for _ in 0..10 {
                    cli.run(window, &mut receiver, &terminal);
                }
                assert_eq!(problem(window).as_deref(), Some(NOTICE));
                assert_eq!(presses(&cli), 1);
                // The agent takes them up by itself, and the notice is over.
                cli.queue = Some(Vec::new());
                cli.paint(window, &terminal);
                cli.run(window, &mut receiver, &terminal);
            }
            assert_eq!(problem(window), None);
            assert!(window.debug_bounds("agent-send-now").is_none());
        });
    }
}

#[test]
fn text_from_elsewhere_stays_in_the_terminal() {
    use super::chrome::view_tests::click;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.step_fixture(agentctl_protocol::ActivityStatus::Started, window, cx);
                p.focus_draft(window, cx);
            });
        });
        let draft = |window: &mut VisualTestContext| {
            window.update(|_, cx| panel.read(cx).draft_text(cx).to_string())
        };
        cli.queue = Some(Vec::new());
        window.simulate_keystrokes("o n e shift-enter t w o enter");
        for _ in 0..3 {
            cli.run(window, &mut receiver, &terminal);
        }
        std::thread::sleep(std::time::Duration::from_millis(1600));
        window.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
        pass(window, 0);
        cli.queue = Some(vec!["typed in the terminal".into(), "one\ntwo".into()]);
        click(window, "agent-take-back");
        for _ in 0..6 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!(cli.draft, "typed in the terminal\none\ntwo");
        assert_eq!(draft(window), "");
        // The same where nobody sees what the key has done.
        cli.draft.clear();
        cli.paint(window, &terminal);
        cli.queue = Some(vec!["one\ntwo".into()]);
        click(window, "agent-take-back");
        window.update(|_, cx| terminal.update(cx, |t, _| t.begin_snapshot(80, 24, false, true)));
        for _ in 0..220 {
            pass(window, 50);
        }
        let notice = window.update(|_, cx| panel.read(cx).notice().to_owned());
        assert_eq!(
            notice,
            "The messages are in the input line of the terminal."
        );
        window.update(|window, cx| {
            terminal.update(cx, |t, cx| {
                t.snapshot_chunk(cli.screen().as_bytes());
                t.finish_snapshot(window, cx);
            })
        });
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.draft, "one\ntwo");
        // Somebody types there meanwhile. The message is not lost.
        cli.draft.clear();
        cli.paint(window, &terminal);
        cli.queue = Some(vec!["one\ntwo".into()]);
        cli.typed = Some("other words");
        click(window, "agent-take-back");
        for _ in 0..6 {
            cli.run(window, &mut receiver, &terminal);
        }
        assert_eq!(cli.draft, "one\nother words");
        assert_eq!(draft(window), "one\ntwo");
        assert!(window.debug_bounds("agent-take-back").is_none());
        assert!(window.debug_bounds("agent-terminal").is_some());
    });
}

/// Every move of a drag redraws the whole window.
#[test]
fn a_drag_lays_out_only_the_messages_in_sight() {
    use gpui_kit::{point, px, Modifiers, MouseButton};
    with_view(|window, view| {
        let mut model = attached_model();
        let owner = model.lifecycle_token();
        let title = serde_json::json!({"type":"mux.screen_snapshot","screen":{
            "id":"work","revision":3,"root":tabs(&["p0"], "p0"),"floating":no_floats(),
            "panes":{"p0":{"id":"p0","sessionId":"s0","title":"Demo"}},
            "sessions":{"s0":{"id":"s0","status":"running"}}
        }});
        model
            .source_mut(owner.source_id())
            .unwrap()
            .apply_snapshot(owner.connection_id(), &title)
            .unwrap();
        let mut receiver = setup(window, &view, model);
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let text = "Some **text** with `code` and [a link](https://example.test).\n\n\
                    - one\n- two\n\n```rust\nfn main() {}\n```\n\n"
            .repeat(6);
        window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_long(&text, cx)));
        let draw = |window: &mut VisualTestContext| {
            window.run_until_parked();
            let start = std::time::Instant::now();
            window.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            start.elapsed()
        };
        // The pane has kept its width for a while.
        for _ in 0..3 {
            window
                .executor()
                .advance_clock(std::time::Duration::from_millis(300));
            draw(window);
        }
        let place = |window: &mut VisualTestContext| {
            let offset = window.update(|_, cx| panel.read(cx).fixture_scroll());
            (offset, window.debug_bounds("agent-body-m99").unwrap())
        };
        let before = place(window);
        assert!(window.debug_bounds("agent-body-m0").is_some());
        let whole = draw(window);

        // A platform window move calls bounds_changed even at the same
        // size. It bypasses cached views without starting an in-app drag.
        for _ in 0..3 {
            window.update(|window, cx| window.bounds_changed(cx));
            let moved = draw(window);
            eprintln!("whole {whole:?}, moving the window {moved:?}");
            assert!(window.debug_bounds("agent-body-m0").is_none());
            assert_eq!(place(window), before);
        }
        pass(window, 350);
        draw(window);
        assert!(window.debug_bounds("agent-body-m0").is_some());
        assert_eq!(place(window), before);

        let tab = window.debug_bounds("tab-title-p0-Demo").unwrap().center();
        window.simulate_mouse_down(tab, MouseButton::Left, Modifiers::default());
        for x in [10., 20., 30.] {
            let to = tab + point(px(x), px(0.));
            window.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        }
        window.update(|_, cx| assert!(cx.has_active_drag()));
        draw(window);
        let part = draw(window);
        eprintln!("whole {whole:?}, during a drag {part:?}");
        assert!(window.debug_bounds("agent-body-m0").is_none());
        assert_eq!(place(window), before);

        window.simulate_mouse_up(tab, MouseButton::Left, Modifiers::default());
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-body-m0").is_some());
        assert_eq!(place(window), before, "nothing jumps");

        // Keep following a growing answer without rebuilding the other
        // end of the page on each delta. At rest it is all there again.
        for line in ["One", "One more", "One more line"] {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.frame_fixture(|f| f.writing = vec![writing("live", line)], window, cx);
                });
            });
            pass(window, 80);
            assert!(window.debug_bounds("agent-body-m0").is_none());
            assert!(window.debug_bounds("agent-body-live").is_some());
            assert!(window.update(|_, cx| panel.read(cx).at_end()));
        }
        pass(window, 350);
        assert!(window.debug_bounds("agent-body-m0").is_some());
        assert!(window.update(|_, cx| panel.read(cx).at_end()));
    });
}

/// A new width wraps every text anew, with each move of a divider.
#[test]
fn a_chat_that_changes_its_width_lays_out_only_the_messages_in_sight() {
    use gpui_kit::{point, px, Modifiers, MouseButton};
    with_view(|window, view| {
        window.update(|_, cx| cx.set_reduce_motion(true));
        let group = |id: &str, pane: &str| serde_json::json!({"type":"slot","id":id,"paneIds":[pane],"activePaneId":pane});
        let root = serde_json::json!({"type":"split","id":"split","axis":"horizontal",
            "sizes":[0.5,0.5],"children":[group("left", "p0"), group("right", "p1")]});
        let mut model = model(root, no_floats(), &["p0", "p1"], "p0");
        let owner = model.lifecycle_token();
        model
            .source_mut(owner.source_id())
            .unwrap()
            .observe_attached(owner.connection_id(), "s0");
        window.simulate_resize(size(px(1400.), px(700.)));
        let mut receiver = setup(window, &view, model);
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let text = "Some **text** that is long enough to be wrapped in a pane.\n\n".repeat(6);
        window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_long(&text, cx)));
        let wait = |window: &mut VisualTestContext, millis: u64| {
            window
                .executor()
                .advance_clock(std::time::Duration::from_millis(millis));
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        let whole = |window: &mut VisualTestContext| window.debug_bounds("agent-body-m0").is_some();
        let width = |window: &mut VisualTestContext| {
            window.debug_bounds("agent-body-m99").unwrap().size.width
        };
        wait(window, 1000);
        wait(window, 1000);
        assert!(whole(window));
        let before = width(window);

        let bounds = window.update(|_, cx| {
            let workspace = view.read(cx);
            workspace.slot_bounds[&workspace.current_layout_key("left").unwrap()]
        });
        let divider = point(bounds.right() + px(1.), bounds.center().y);
        let (left, none) = (MouseButton::Left, Modifiers::default());
        window.simulate_mouse_down(divider, left, none);
        for x in [-60., -120., -180.] {
            window.simulate_mouse_move(divider + point(px(x), px(0.)), left, none);
            wait(window, 0);
            assert!(!whole(window), "{x}");
        }
        assert!(width(window) < before - px(100.));
        // Held still, it is a drag all the same.
        wait(window, 1000);
        assert!(!whole(window));
        window.simulate_mouse_up(divider + point(px(-180.), px(0.)), left, none);
        for _ in 0..4 {
            wait(window, 300);
        }
        assert!(whole(window), "all are back once it is over");
        window.update(|_, cx| assert!(panel.read(cx).fixture_at_end(), "and nothing jumps"));

        // As with the window's own border. The first frame cannot know.
        for width in [1380., 1360., 1340.] {
            window.simulate_resize(size(px(width), px(700.)));
            wait(window, 10);
        }
        assert!(!whole(window));
        wait(window, 300);
        wait(window, 0);
        assert!(whole(window));

        // Whoever reads further up keeps the passage, also once the messages
        // above have their new height.
        let scroll_to = |window: &mut VisualTestContext, share: f32| {
            window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_scroll_to(share, cx)))
        };
        let middle =
            |window: &mut VisualTestContext| window.update(|_, cx| panel.read(cx).fixture_middle());
        let offset = |window: &mut VisualTestContext| {
            window.update(|_, cx| panel.read(cx).fixture_scroll().y)
        };
        scroll_to(window, 0.5);
        wait(window, 300);
        let ((row, _), before) = (middle(window), offset(window));
        for (width, millis) in [(1200., 10), (1000., 10), (820., 10), (820., 300)] {
            window.simulate_resize(size(px(width), px(700.)));
            wait(window, millis);
            assert_eq!(middle(window).0, row, "{width}");
        }
        wait(window, 300);
        assert!(whole(window) && (offset(window) - before).abs() > px(1000.));
        assert_eq!(middle(window).0, row);
        // Scrolled meanwhile, that is where the user reads.
        window.simulate_resize(size(px(900.), px(700.)));
        wait(window, 10);
        scroll_to(window, 0.2);
        let there = offset(window);
        wait(window, 10);
        assert!((offset(window) - there).abs() < px(1.));
        let (row, share) = middle(window);
        for _ in 0..3 {
            wait(window, 300);
        }
        let (now, at) = middle(window);
        assert!(whole(window) && now == row, "{now}, {row}");
        assert!((at - share).abs() < 0.05, "{at}, {share}");

        // Text gets longer in a narrow pane, and code does not.
        let prose = "Words that are wrapped in a pane of any width. ".repeat(40);
        let code = |n: usize| format!("```\n{}```\n\n", "a line\n".repeat(n));
        let text = format!("{prose}\n\n```\nhere\n```\n\n{}{prose}", code(43));
        window.simulate_resize(size(px(1400.), px(700.)));
        window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_text("A prompt", &text, cx)));
        for _ in 0..3 {
            wait(window, 300);
        }
        scroll_to(window, 0.);
        wait(window, 300);
        let block = |window: &mut VisualTestContext| {
            window.debug_bounds("agent-copy-code-here").unwrap().top()
        };
        let middle = window.debug_bounds("agent-viewport").unwrap().center().y;
        let below = block(window) - middle;
        window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_scroll_by(below, cx)));
        wait(window, 300);
        let before = block(window);
        for widths in [&[540.][..], &[1400.], &[1200., 1000., 800., 540.]] {
            for width in widths {
                window.simulate_resize(size(px(*width), px(700.)));
                wait(window, 10);
            }
            for _ in 0..3 {
                wait(window, 300);
            }
            // The line that is kept can be the one above, which is three lines
            // in the narrow pane.
            let now = block(window);
            assert!(
                (now - before).abs() < px(70.),
                "{widths:?}: {now}, {before}"
            );
        }
    });
}

/// The switch between a chat and its terminal is there in a pane of any width.
/// The buttons lose their words before anything beside them is shortened.
#[test]
fn the_bar_of_an_agent_fits_into_its_pane() {
    use splitty_client_core::agent::Hub;
    with_view(|window, view| {
        window.update(|_, cx| cx.set_reduce_motion(true));
        let mut model = model(tabs(&["own"], "own"), no_floats(), &["own"], "own");
        let (hub, _host) = Hub::start_remote(|_| Ok(()));
        let host = "build-server.example";
        let (screen, route) = model.ui_test_remote_agent_fixture(host, 39, hub).unwrap();
        model.select(model.lifecycle_token(), &screen).unwrap();
        let _worker = setup(window, &view, model);
        window.executor().allow_parking();
        update(window, &view, |w, _, cx| {
            w.drawer_visible = false;
            w.fixture_running(&[route.pane_id()], false, cx);
            w.fixture_conversation("test", cx);
        });
        // In how many forms the buttons appear from a wide pane to a narrow one.
        let forms = |window: &mut VisualTestContext, bar, parts: &[&'static str]| {
            let mut seen = Vec::new();
            for width in (301..=1401).rev().step_by(20) {
                window.simulate_resize(size(px(width as f32), px(600.)));
                window.run_until_parked();
                window.update(|window, cx| window.draw(cx).clear(cx));
                let mut bounds = |part| window.debug_bounds(part);
                let (bar, switch) = (bounds(bar).unwrap(), bounds("agent-mode").unwrap());
                assert!(bar.left() <= switch.left(), "{width}: {switch:?}");
                assert!(switch.right() <= bar.right(), "{width}: {switch:?}");
                let prompts = bounds("agent-prompts").map(|b| b.size.width);
                let parts = parts.iter().map(|part| bounds(part).unwrap().size.width);
                seen.push(((switch.size.width, prompts), parts.collect::<Vec<_>>()));
            }
            let (whole, shortest) = (seen[0].1.clone(), seen.last().unwrap().0);
            for (buttons, parts) in &seen {
                assert!(*parts == whole || *buttons == shortest, "{seen:?}");
            }
            seen.dedup_by_key(|(buttons, _)| *buttons);
            seen.len()
        };
        let mut parts = vec!["agent-host", "agent-title"];
        assert_eq!(forms(window, "agent-strip", &parts), 2);

        super::chrome::view_tests::click(window, "agent-toggle");
        pass(window, 0);
        let (panel, _) = chat_of(window, &view, route.pane_id());
        window.update(|window, cx| {
            panel.unwrap().update(cx, |p, cx| {
                p.fixture_chat(window, cx);
                let background = |frame: &mut Frame| {
                    frame.foreground = Some("claude".into());
                    let ext = &mut frame.sessions[0].ext;
                    ext.insert("kind".into(), "background".into());
                };
                p.frame_fixture(background, window, cx);
            })
        });
        parts.extend(["agent-state-Ready", "agent-keeps-running"]);
        // The switch keeps its words longer than the other buttons.
        assert_eq!(forms(window, "agent-panel", &parts), 3);
    });
}

#[test]
fn outgoing_messages_keep_their_place_and_disclosure_when_the_result_arrives() {
    use super::chrome::view_tests::click;
    use agentctl_protocol::{Activity, ActivityKind, ActivityStatus};
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let draw = |window: &mut VisualTestContext| {
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.frame_fixture(
                    |frame| {
                        frame.entries.truncate(1);
                        let address = frame.address().unwrap().clone();
                        let call = |id: &str, name: &str| {
                            Activity::new(
                                id,
                                address.clone(),
                                ActivityKind::ToolCall,
                                ActivityStatus::Started,
                                name,
                            )
                        };
                        let mut send = call("first-send", "SendMessage")
                            .with_detail(r#"{"to":"reviewer","message":"Review this"}"#);
                        send.call_id = Some("native".into());
                        frame.tools = vec![
                            call("before", "Read"),
                            send,
                            call("after", "Edit"),
                            call("second-send", "Bash").with_detail(
                                r#"{"command":"agentctl send codex:two --file notes"}"#,
                            ),
                        ];
                    },
                    window,
                    cx,
                )
            });
            window.draw(cx).clear(cx);
        });
        draw(window);
        let mut y = |selector| window.debug_bounds(selector).expect(selector).center().y;
        assert!(y("agent-tools-before") < y("agent-outgoing-first-send"));
        assert!(y("agent-outgoing-first-send") < y("agent-tools-after"));
        assert!(y("agent-tools-after") < y("agent-outgoing-second-send"));
        assert!(window
            .debug_bounds("agent-body-outgoing-first-send")
            .is_none());
        assert!(window.debug_bounds("agent-outgoing-Sent").is_none());
        click(window, "agent-outgoing-first-send");
        draw(window);
        assert!(window
            .debug_bounds("agent-body-outgoing-first-send")
            .is_some());
        assert!(window.debug_bounds("agent-inspect-second-send").is_none());
        click(window, "agent-inspect-first-send");
        draw(window);
        assert!(window.debug_bounds("agent-body-first-send-Input").is_some());
        assert!(window
            .debug_bounds("agent-body-first-send-Output")
            .is_none());

        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.frame_fixture(
                    |frame| {
                        let input = frame.tools[1].clone();
                        let mut result = input.clone().with_detail(r#"{"success":true}"#);
                        result.id = "answer".into();
                        result.kind = ActivityKind::ToolResult;
                        result.status = ActivityStatus::Completed;
                        frame.tool_inputs.insert(result.id.clone(), input);
                        frame.tools[1] = result;
                    },
                    window,
                    cx,
                )
            });
            window.draw(cx).clear(cx);
        });
        draw(window);
        assert!(window.debug_bounds("agent-outgoing-Sent").is_some());
        assert!(window
            .debug_bounds("agent-body-outgoing-first-send")
            .is_some());
        assert!(window.debug_bounds("agent-body-first-send-Input").is_some());
        assert!(window
            .debug_bounds("agent-body-first-send-Output")
            .is_some());
        click(window, "agent-outgoing-first-send");
        draw(window);
        assert!(window
            .debug_bounds("agent-body-outgoing-first-send")
            .is_none());
        assert!(window
            .debug_bounds("agent-body-first-send-Output")
            .is_none());
        assert!(!std::iter::from_fn(|| receiver.try_recv().ok())
            .any(|command| matches!(command.kind(), Command::Input { .. })));
    });
}

#[test]
fn subagent_results_have_a_place_between_steps_and_can_be_hidden_or_folded() {
    use super::chrome::view_tests::click;
    use agentctl_protocol::{
        Activity, ActivityKind, ActivityStatus, Address, ChatEvent, ChatEventKind, Outcome,
        SubagentResult,
    };
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let draw = |window: &mut VisualTestContext| {
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        let result = |id: &str, outcome| SubagentResult {
            id: id.into(),
            name: "Review".into(),
            agent: Address::new("claude", "test/subagent/a1").unwrap(),
            at: "2026-01-02T18:02:00Z".into(),
            outcome,
            duration_ms: Some(5507000),
        };
        for _ in 0..2 {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.frame_fixture(
                        |frame| {
                            frame.entries.truncate(2);
                            frame.entries[0].at = Some("2026-01-02T18:00:00Z".into());
                            frame.entries[1].at = Some("2026-01-02T18:04:00Z".into());
                            let tool = |id: &str, time: &str| {
                                let mut tool = Activity::new(
                                    id,
                                    frame.address().unwrap().clone(),
                                    ActivityKind::ToolCall,
                                    ActivityStatus::Started,
                                    "Read",
                                );
                                tool.at = Some(format!("2026-01-02T18:{time}Z"));
                                tool
                            };
                            frame.tools = vec![
                                tool("before", "01:00"),
                                tool("second", "01:20"),
                                tool("after", "03:00"),
                            ];
                            frame.subagent_results = vec![result("one", Outcome::Completed)];
                            frame.chat_events = vec![
                                ChatEvent {
                                    id: "declined".into(),
                                    at: "2026-01-02T18:01:10Z".into(),
                                    kind: ChatEventKind::CommandDeclined,
                                },
                                ChatEvent {
                                    id: "compact".into(),
                                    at: "2026-01-02T18:01:30Z".into(),
                                    kind: ChatEventKind::Compaction,
                                },
                            ];
                        },
                        window,
                        cx,
                    )
                });
            });
            draw(window);
            let mut y = |selector| window.debug_bounds(selector).expect(selector).center().y;
            assert!(y("agent-copy-first") < y("agent-tools-before"));
            assert!(y("agent-tools-before") < y("agent-event-compact"));
            assert!(y("agent-event-compact") < y("agent-result-one"));
            assert!(y("agent-result-one") < y("agent-tools-after"));
            assert!(y("agent-tools-after") < y("agent-copy-answer"));
            assert!(window.debug_bounds("agent-result-open").is_none());
            assert!(window.debug_bounds("agent-event-declined").is_none());
            assert!(window.debug_bounds("agent-tools-second").is_none());
        }
        click(window, "agent-tools-before");
        draw(window);
        assert!(window.debug_bounds("agent-inspect-before").is_some());
        assert!(window.debug_bounds("agent-inspect-second").is_some());
        click(window, "agent-tools-before");
        for (show, events) in [(false, true), (true, false), (false, false), (true, true)] {
            update(window, &view, |workspace, _, cx| {
                workspace.tab_prefs.show_subagent_results = show;
                workspace.tab_prefs.show_chat_events = events;
                workspace.sync_chat_settings(cx);
            });
            draw(window);
            assert_eq!(window.debug_bounds("agent-result-one").is_some(), show);
            assert_eq!(window.debug_bounds("agent-event-compact").is_some(), events);
            assert!(window.debug_bounds("agent-tools-before").is_some());
            assert!(window.debug_bounds("agent-copy-answer").is_some());
        }
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.frame_fixture(
                    |frame| {
                        frame.subagent_results.extend([
                            result("two", Outcome::Completed),
                            result("three", Outcome::Completed),
                            result("error", Outcome::Failed),
                            result("stopped", Outcome::Interrupted),
                        ]);
                    },
                    window,
                    cx,
                )
            });
        });
        draw(window);
        assert!(window.debug_bounds("agent-result-one").is_none());
        assert!(window.debug_bounds("agent-result-error").is_some());
        assert!(window.debug_bounds("agent-result-stopped").is_some());
        click(window, "agent-results-group");
        draw(window);
        assert!(window.debug_bounds("agent-result-one").is_some());
        assert!(window.debug_bounds("agent-result-three").is_some());
        click(window, "agent-prompts");
        draw(window);
        assert!(window.debug_bounds("agent-event-compact").is_none());
        assert!(window.debug_bounds("agent-result-one").is_none());
        click(window, "agent-prompts");
        draw(window);
        assert!(window.debug_bounds("agent-event-compact").is_some());
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.frame_fixture(
                    |frame| {
                        frame.subagent_results.clear();
                        let command = |id: &str, outcome| agentctl_protocol::ChatEvent {
                            id: id.into(),
                            at: "2026-01-02T18:02:00Z".into(),
                            kind: agentctl_protocol::ChatEventKind::Background {
                                name: None,
                                outcome,
                                exit_code: None,
                            },
                        };
                        frame.chat_events.extend([
                            command("a", Outcome::Completed),
                            command("b", Outcome::Completed),
                            command("c", Outcome::Completed),
                            command("failed", Outcome::Failed),
                        ]);
                    },
                    window,
                    cx,
                )
            });
        });
        draw(window);
        assert!(window.debug_bounds("agent-event-a").is_none());
        assert!(window.debug_bounds("agent-event-failed").is_some());
        click(window, "agent-results-group");
        draw(window);
        assert!(window.debug_bounds("agent-event-a").is_some());
        assert!(window.debug_bounds("agent-event-c").is_some());
    });
}

/// agent-session-view, The branch of a conversation: in sight in a wide and in
/// a narrow chat, whatever its length, and gone outside of a repository.
#[test]
fn the_chat_names_the_branch_where_its_agent_works() {
    use gpui_kit::{px, size};
    use splitty_client_core::agent::{Checkout, SessionContext};
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let show = |window: &mut VisualTestContext, place: Option<(&str, bool)>| {
            let checkout = place.map(|(name, detached)| Checkout {
                name: name.into(),
                detached,
            });
            window.update(|window, cx| {
                let context = SessionContext {
                    model: Some("opus-5-6".into()),
                    input_tokens: Some(36_000),
                    window: Some(200_000),
                    ..Default::default()
                };
                panel.update(cx, |p, cx| {
                    let known = (checkout, Some(context));
                    p.frame_fixture(|f| (f.checkout, f.context) = known, window, cx);
                });
                window.draw(cx).clear(cx);
            });
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
            window.debug_bounds("agent-checkout")
        };
        assert!(show(window, None).is_none());
        let long = "fix/everything-about-this-change-in-one-name".repeat(4);
        for width in [1300., 420., 200.] {
            window.simulate_resize(size(px(width), px(700.)));
            for place in [("fix/export", false), ("export-tree", true), (&long, false)] {
                let shown = show(window, Some(place)).expect("branch");
                let chat = window.debug_bounds("agent-panel").expect("chat");
                assert!(
                    shown.left() >= chat.left() && shown.right() <= chat.right(),
                    "{width}: {shown:?} in {chat:?}"
                );
                assert!(shown.size.width > px(30.), "{width}: {shown:?}");
                // It stands before all that belongs to the model.
                for part in ["agent-settings", "agent-context"] {
                    let part = window.debug_bounds(part).expect(part);
                    assert!(
                        shown.right() <= part.left() || shown.bottom() <= part.top(),
                        "{width}: {shown:?} before {part:?}"
                    );
                }
            }
        }
        assert!(show(window, None).is_none());
    });
}

/// agent-session-view, From the branch to its folder: what the chat names is
/// what opens, also when the terminal knows of another folder.
#[test]
fn the_branch_in_a_chat_leads_to_its_folder() {
    use super::chrome::view_tests::click;
    use splitty_client_core::agent::Checkout;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let work = |window: &mut VisualTestContext, folder: &str| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let change = |f: &mut Frame| {
                        f.sessions[0].cwd = Some(folder.into());
                        f.checkout = Some(Checkout {
                            name: "fix/export".into(),
                            detached: false,
                        });
                    };
                    p.frame_fixture(change, window, cx);
                });
                window.draw(cx).clear(cx);
            });
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        let sent = |receiver: &mut mpsc::Receiver<WorkerCommand>| {
            let all = std::iter::from_fn(|| receiver.try_recv().ok());
            let opens = all.filter_map(|command| match command.kind() {
                Command::SplitInFolder {
                    pane,
                    axis: super::Axis::Horizontal,
                    directory,
                    ..
                } => Some(("split", pane.clone(), directory.clone())),
                Command::TabInFolder {
                    pane, directory, ..
                } => Some(("tab", pane.clone(), directory.clone())),
                Command::OpenDiff {
                    pane, directory, ..
                } => Some(("review", pane.clone(), directory.clone())),
                Command::Split { .. } | Command::Tab { .. } => panic!("not in the folder"),
                _ => None,
            });
            opens.collect::<Vec<_>>()
        };
        let choose = |window: &mut VisualTestContext, row: usize| {
            click(window, "agent-checkout");
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
            for _ in 0..row {
                window.simulate_keystrokes("down");
            }
            window.simulate_keystrokes("enter");
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        let folder = "/w/app/.worktrees/fix";
        work(window, folder);
        sent(&mut receiver);
        for (row, action) in [(1, "split"), (2, "tab"), (3, "review")] {
            choose(window, row);
            let expected = (action, "p0".to_owned(), folder.to_owned());
            assert_eq!(sent(&mut receiver), [expected]);
        }
        choose(window, 4);
        assert_eq!(sent(&mut receiver), []);
        let copied = window.update(|_, cx| cx.read_from_clipboard()?.text());
        assert_eq!(copied.as_deref(), Some(folder));

        // The command of the palette goes to the same place.
        let command = |window: &mut VisualTestContext| {
            update(window, &view, |workspace, window, cx| {
                workspace.run_command(super::KeyCommand::TerminalInAgentFolder, window, cx)
            });
        };
        command(window);
        let expected = ("split", "p0".to_owned(), folder.to_owned());
        assert_eq!(sent(&mut receiver), [expected]);

        // The agent goes elsewhere while the menu is open.
        click(window, "agent-checkout");
        window.run_until_parked();
        let folder = "/w/app/.worktrees/next";
        work(window, folder);
        window.simulate_keystrokes("down enter");
        window.run_until_parked();
        let expected = ("split", "p0".to_owned(), folder.to_owned());
        assert_eq!(sent(&mut receiver), [expected]);

        // A chat that comes back does not know yet which conversation there is,
        // also when it looks like the same one.
        for same in [false, true] {
            window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_restoring(same, cx)));
            command(window);
            assert_eq!(sent(&mut receiver), [], "same: {same}");
            work(window, folder);
            command(window);
            assert_eq!(sent(&mut receiver).len(), 1);
        }

        // A path that could run something when it is pasted is not offered.
        work(window, "/w/a\nrm");
        assert!(window.debug_bounds("agent-checkout").is_some());
        choose(window, 1);
        command(window);
        assert_eq!(sent(&mut receiver), []);
    });
}

/// agent-session-view, The branch of a conversation (The agent has committed
/// its work, A service without branch comparisons).
#[test]
fn the_branch_in_a_chat_says_how_much_has_changed_on_it() {
    use agentctl_protocol::Status;
    use gpui_kit::WindowVisibility;
    use splitty_client_core::agent::Checkout;
    use splitty_client_core::native_workspace::{CheckoutQuestion, Summary};
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let show = |window: &mut VisualTestContext, branch: &str, status: Status| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let change = |f: &mut Frame| {
                        f.sessions[0].cwd = Some("/w/fix".into());
                        f.sessions[0].state.status = status;
                        f.checkout = (!branch.is_empty()).then(|| Checkout {
                            name: branch.into(),
                            detached: false,
                        });
                    };
                    p.frame_fixture(change, window, cx);
                });
                window.draw(cx).clear(cx);
            });
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        let mut asked = || {
            let all = std::iter::from_fn(|| receiver.try_recv().ok());
            all.filter_map(|command| match command.kind() {
                Command::AskCheckout(CheckoutQuestion::Summary {
                    directory,
                    base: None,
                    reply,
                }) => Some((directory.clone(), reply.clone())),
                _ => None,
            })
            .collect::<Vec<_>>()
        };
        let look = |window: &mut VisualTestContext, looks: bool| {
            window.simulate_visibility_change(WindowVisibility::Visible);
            match looks {
                true => window.update(|window, _| window.activate_window()),
                false => window.deactivate_window(),
            }
            pass(window, 2000);
        };
        look(window, true);
        show(window, "fix", Status::Idle);
        assert!(asked().is_empty(), "this service does not count");
        update(window, &view, |workspace, _, _| {
            let source = workspace.selected_model().unwrap().source_token();
            let model = workspace.model.as_mut().unwrap();
            model.ui_test_capabilities(source.source_id(), &["branch-changes-v1"]);
        });
        look(window, false);
        show(window, "feat/other", Status::Idle);
        assert!(asked().is_empty(), "nobody sees the chat");

        // Each occasion is one question: the chat comes on display, another
        // branch and the end of a turn.
        look(window, true);
        let [(folder, reply)] = &asked()[..] else {
            panic!("one question");
        };
        assert_eq!(folder, "/w/fix");
        reply.try_send(Err("busy".to_owned())).unwrap();
        show(window, "feat/other", Status::Idle);
        show(window, "feat/other", Status::Idle);
        let [(_, reply)] = &asked()[..] else {
            panic!("another try");
        };
        let counted = |files| Summary {
            files,
            added: 120,
            removed: 34,
            ..Default::default()
        };
        let answer = |window: &mut VisualTestContext, reply: &mpsc::Sender<_>, answer| {
            reply.try_send(answer).unwrap();
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
            window.debug_bounds("agent-branch-amount").is_some()
        };
        assert!(answer(window, reply, Ok(counted(4))));
        for status in [Status::Busy, Status::Busy] {
            show(window, "feat/other", status);
        }
        assert!(asked().is_empty(), "nobody asks during a turn");
        show(window, "feat/other", Status::Idle);
        let [(_, reply)] = &asked()[..] else {
            panic!("one question");
        };
        assert!(
            window.debug_bounds("agent-branch-amount").is_some(),
            "the last numbers stand meanwhile"
        );
        assert!(!answer(window, reply, Err("git_timeout".to_owned())));
        assert!(window.debug_bounds("agent-checkout").is_some());
        show(window, "main", Status::Idle);
        let [(_, late)] = &asked()[..] else {
            panic!("one question");
        };
        look(window, false);
        show(window, "fix", Status::Idle);
        assert!(late.is_closed(), "this answer is about another branch");
        look(window, true);
        let [(_, reply)] = &asked()[..] else {
            panic!("one question");
        };
        assert!(!answer(window, reply, Ok(counted(0))));

        // A turn ends while nobody knows what is checked out there, as when a
        // chat has come back. What is known from before stands and is no answer.
        for status in [Status::Busy, Status::Idle] {
            show(window, "fix", status);
        }
        let [(_, reply)] = &asked()[..] else {
            panic!("one question");
        };
        assert!(answer(window, reply, Ok(counted(2))));
        for status in [Status::Busy, Status::Idle] {
            show(window, "", status);
        }
        assert!(asked().is_empty(), "there is no branch to ask about");
        show(window, "fix", Status::Idle);
        assert!(window.debug_bounds("agent-branch-amount").is_some());
        assert_eq!(asked().len(), 1);
    });
}

/// agent-session-view, From the branch to its folder (The chat is closed, A
/// floating group).
#[test]
fn a_terminal_opens_in_the_folder_of_an_agent_without_its_chat() {
    with_view(|window, view| {
        let tiled = (tabs(&["p0", "p1"], "p1"), no_floats());
        let float = serde_json::json!([{"id":"float","root":
            {"type":"slot","id":"float-slot","paneIds":["p1"],"activePaneId":"p1"},
            "bounds":{"x":0.25,"y":0.25,"w":0.5,"h":0.5}}]);
        let float = (tabs(&["p0"], "p0"), float);
        for (root, floating) in [tiled, float] {
            let is_tiled = floating == no_floats();
            let mut model = model(root.clone(), floating.clone(), &["p0", "p1"], "p1");
            let source = model.lifecycle_token();
            let snapshot = serde_json::json!({"type":"mux.screen_snapshot","screen":{
                "id":"work","revision":3,"root":root,"floating":floating,
                "panes":{"p0":{"id":"p0","sessionId":"s0"},"p1":{"id":"p1","sessionId":"s1"}},
                "sessions":{"s0":{"id":"s0","status":"running"},
                    "s1":{"id":"s1","status":"running","cwd":"/w/app"}}
            }});
            let mut changed = model.source_mut(source.source_id()).unwrap();
            changed
                .apply_snapshot(source.connection_id(), &snapshot)
                .unwrap();
            drop(changed);
            let mut receiver = setup(window, &view, model);
            while receiver.try_recv().is_ok() {}
            update(window, &view, |workspace, window, cx| {
                workspace.run_command(super::KeyCommand::TerminalInAgentFolder, window, cx)
            });
            let sent = std::iter::from_fn(|| receiver.try_recv().ok());
            let opened = sent.filter(|command| match command.kind() {
                Command::SplitInFolder { directory, .. } => is_tiled && directory == "/w/app",
                Command::TabInFolder { directory, .. } => !is_tiled && directory == "/w/app",
                _ => false,
            });
            assert_eq!(opened.count(), 1, "tiled: {is_tiled}");
        }
    });
}

#[test]
fn a_subagent_opens_in_the_chat_and_takes_no_message() {
    use super::agent::TestRequest;
    use super::chrome::view_tests::click;
    use agentctl_protocol::{Activity, ActivityKind, ActivityStatus, Address};
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, _terminal, mut requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let main = Address::new("claude", "test").unwrap();
        let child = Address::new("claude", "test/subagent/a1").unwrap();
        let show = |window: &mut VisualTestContext, address: &Address| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| p.subagent_fixture(address, window, cx));
                window.draw(cx).clear(cx);
            });
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        let chosen = |requests: &mut mpsc::Receiver<TestRequest>| loop {
            match requests.try_recv() {
                Ok(TestRequest::Choose(address)) => return address,
                Ok(_) => {}
                Err(_) => panic!("no history was asked for"),
            }
        };
        show(window, &main);
        assert!(window.debug_bounds("agent-context").is_some());
        assert!(window.debug_bounds("agent-keeps-running").is_some());
        // A message of this subagent leads to it, one of another session nowhere.
        assert!(window.debug_bounds("agent-sender").is_none());
        for (id, readable, has_link) in [
            ("gone", true, false),
            ("b1", true, false),
            ("a1", false, false),
            ("a1", true, true),
        ] {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let change = |frame: &mut Frame| {
                        // Another conversation has a subagent of its own.
                        let address = |id: &str| Address::new("claude", id).unwrap();
                        let mut other = frame.sessions[1].clone();
                        other.address = address("other/subagent/b1");
                        other.id = "other/subagent/b1".into();
                        other.parent = Some(address("other"));
                        frame.sessions.truncate(2);
                        frame.sessions.push(other);
                        frame.sessions[1].can_read = readable;
                        frame.subagent_results = vec![agentctl_protocol::SubagentResult {
                            id: "run".into(),
                            name: "Review".into(),
                            at: "2026-01-02T18:00:00Z".into(),
                            outcome: agentctl_protocol::Outcome::Completed,
                            duration_ms: None,
                            agent: if id == "b1" {
                                address("other/subagent/b1")
                            } else {
                                address(&format!("test/subagent/{id}"))
                            },
                        }];
                        frame.tools = vec![Activity::new(
                            "outgoing",
                            main.clone(),
                            ActivityKind::ToolCall,
                            ActivityStatus::Started,
                            "SendMessage",
                        )
                        .with_detail(serde_json::json!({"to":id, "message":"Check"}).to_string())];
                        let message =
                            format!("<agent-message from=\"{id}\">\nDone\n</agent-message>");
                        frame
                            .entries
                            .iter_mut()
                            .find(|e| e.id == "peer")
                            .unwrap()
                            .text = message;
                    };
                    p.frame_fixture(change, window, cx);
                });
                window.draw(cx).clear(cx);
            });
            assert_eq!(
                window.debug_bounds("agent-recipient").is_some(),
                has_link,
                "{id}"
            );
            assert_eq!(
                window.debug_bounds("agent-sender").is_some(),
                has_link,
                "{id}"
            );
            assert_eq!(
                window.debug_bounds("agent-result-open").is_some(),
                has_link,
                "{id}"
            );
        }
        click(window, "agent-recipient");
        assert_eq!(chosen(&mut requests).as_ref(), Some(&child));
        show(window, &main);
        window.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.frame_fixture(|frame| frame.tools.clear(), window, cx)
            });
            window.draw(cx).clear(cx);
        });
        click(window, "agent-sender");
        assert_eq!(chosen(&mut requests).as_ref(), Some(&child));
        show(window, &main);
        window.update(|window, cx| panel.update(cx, |p, cx| p.focus_draft(window, cx)));
        assert!(inputs(&press(window, &mut receiver, "d r a f t")).is_empty());

        click(window, "agent-result-run");
        assert_eq!(chosen(&mut requests).as_ref(), Some(&child));
        show(window, &child);
        assert!(window.debug_bounds("agent-composer").is_none());
        click(window, "agent-subagent-back");
        assert_eq!(chosen(&mut requests).as_ref(), Some(&main));
        show(window, &main);
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "draft"));

        click(window, "agent-subagent-chip");
        assert_eq!(chosen(&mut requests).as_ref(), Some(&child));
        show(window, &child);
        assert!(window.debug_bounds("agent-subagent-bar").is_some());
        assert!(window.debug_bounds("agent-subagent-settings").is_some());
        assert!(window.debug_bounds("agent-composer").is_none());
        assert!(inputs(&press(window, &mut receiver, "h i enter")).is_empty());

        assert!(window.debug_bounds("agent-keeps-running").is_none());

        // Its own question is not one of the terminal.
        window.update(|window, cx| {
            panel.update(cx, |p, cx| p.subagent_waits_fixture(window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(window.debug_bounds("agent-terminal").is_none());
        assert!(inputs(&press(window, &mut receiver, "h i enter")).is_empty());

        // A link to what is on display already leaves the way back as it is.
        click(window, "agent-sender");
        assert_eq!(chosen(&mut requests).as_ref(), Some(&child));
        show(window, &child);

        // Back to where it was opened, with the words that waited there. The
        // second click comes before the answer to the first.
        for _ in 0..2 {
            click(window, "agent-subagent-back");
            assert_eq!(chosen(&mut requests).as_ref(), Some(&main));
        }
        show(window, &main);
        assert!(window.debug_bounds("agent-composer").is_some());
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "draft"));

        // The list below Activity opens it as well.
        click(window, "agent-activity");
        window.update(|window, cx| window.draw(cx).clear(cx));
        click(window, "agent-subagent");
        assert_eq!(chosen(&mut requests).as_ref(), Some(&child));
    });
}

#[test]
fn the_activity_line_counts_subagents_at_work_and_folds_those_that_are_over() {
    use super::chrome::view_tests::click;
    use agentctl_protocol::Status;
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let draw = |window: &mut VisualTestContext| {
            window.update(|window, cx| window.draw(cx).clear(cx));
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        let show = |window: &mut VisualTestContext, states: &[Status]| {
            window.update(|window, cx| {
                panel.update(cx, |p, cx| p.subagents_fixture(states, window, cx));
            });
            draw(window);
        };
        let shown = |window: &mut VisualTestContext| {
            [
                "agent-subagents-waiting",
                "agent-subagents-working",
                "agent-subagent",
                "agent-finished-subagents",
                "agent-finished-subagent",
                "agent-subagent-chip",
            ]
            .map(|part| window.debug_bounds(part).is_some())
        };
        show(window, &[Status::Idle, Status::Offline, Status::Failed]);
        assert_eq!(shown(window), [false; 6]);
        show(window, &[Status::Idle, Status::Busy, Status::Idle]);
        assert_eq!(shown(window), [false, true, false, false, false, true]);
        show(window, &[Status::Waiting, Status::Busy]);
        assert_eq!(shown(window), [true, true, false, false, false, true]);

        // The number opens the list, and a click shows those that are over.
        show(window, &[Status::Idle, Status::Busy, Status::Idle]);
        click(window, "agent-subagents-working");
        draw(window);
        assert_eq!(shown(window), [false, true, true, true, false, false]);
        click(window, "agent-finished-subagents");
        draw(window);
        assert_eq!(shown(window), [false, true, true, true, true, false]);
        for open in [false, true] {
            click(window, "agent-activity");
            draw(window);
            assert_eq!(shown(window), [false, true, open, open, false, !open]);
        }
        show(window, &[Status::Idle]);
        assert_eq!(shown(window), [false, false, false, true, false, false]);
    });
}

#[test]
fn a_picture_opens_over_the_window_and_what_the_agent_read_stays_folded() {
    use super::agent::TestRequest;
    use super::chrome::view_tests::click;
    use gpui_kit::{point, px, ScrollDelta, ScrollEvent};
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, mut requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let draw = |window: &mut VisualTestContext| {
            window.update(|window, cx| window.draw(cx).clear(cx));
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        let state =
            |window: &mut VisualTestContext| window.update(|_, cx| panel.read(cx).picture_state());
        window.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.steps_fixture(window, cx));
        });
        draw(window);
        assert!(window.debug_bounds("agent-images-second").is_some());
        assert!(window.debug_bounds("agent-tools-failed").is_some());
        assert!(window.debug_bounds("agent-images-one").is_none(), "folded");
        click(window, "agent-viewed-images");
        draw(window);
        assert!(window.debug_bounds("agent-images-one").is_some());

        // The preview shows at once, and the file replaces it.
        let open = |window: &mut VisualTestContext, requests: &mut mpsc::Receiver<_>| {
            click(window, "agent-thumbnail");
            draw(window);
            loop {
                match requests.try_recv() {
                    Ok(TestRequest::Picture(_, _, answer)) => return answer,
                    Ok(_) => {}
                    Err(_) => panic!("no picture was asked for"),
                }
            }
        };
        let answer = open(window, &mut requests);
        assert_eq!(state(window).unwrap().1, Some("Loading"));
        assert!(window.debug_bounds("agent-picture-loading").is_some());
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(6000, 1200, image::Rgba([9, 9, 9, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let file = splitty_client_core::agent::Picture::new(&png.into_inner());
        assert!(answer.send(Some(file)).is_ok());
        draw(window);
        let (fit, note) = state(window).unwrap();
        assert!(note.is_none() && fit < 1., "{fit}");
        let bounds = window.debug_bounds("agent-picture").unwrap();
        assert!((bounds.size.width / bounds.size.height - 5.).abs() < 0.01);

        // It goes into a file of this computer or to the clipboard, once for
        // each time. Without a place for the file nothing is written.
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("own.png");
        click(window, "picture-save");
        assert!(inputs(&press(window, &mut receiver, "secondary-s")).is_empty());
        window.simulate_new_path_selection(|_| None);
        draw(window);
        assert!(!window.did_prompt_for_new_path());
        assert!(inputs(&press(window, &mut receiver, "secondary-s")).is_empty());
        window.simulate_new_path_selection(|_| Some(path.clone()));
        draw(window);
        let saved = image::open(&path).unwrap();
        assert_eq!((saved.width(), saved.height()), (6000, 1200));
        window.write_to_clipboard(ClipboardItem::new_string("before".into()));
        assert!(inputs(&press(window, &mut receiver, "secondary-c")).is_empty());
        draw(window);
        let copied = window.read_from_clipboard().unwrap();
        let copied = copied.entries();
        assert!(matches!(copied, [gpui_kit::ClipboardEntry::Image(_)]));

        // The wheel, keys and a click zoom. Nothing reaches the composer.
        window.simulate_event(ScrollEvent {
            position: bounds.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(100.))),
            ..Default::default()
        });
        let closer = state(window).unwrap().0;
        assert!(closer > fit);
        assert!(inputs(&press(window, &mut receiver, "+ a")).is_empty());
        assert!(state(window).unwrap().0 > closer);
        press(window, &mut receiver, "0");
        assert_eq!(state(window).unwrap().0, fit);
        draw(window);
        click(window, "agent-picture");
        assert_eq!(state(window).unwrap().0, 1.);
        assert!(inputs(&press(window, &mut receiver, "escape")).is_empty());
        draw(window);
        assert!(state(window).is_none() && window.debug_bounds("agent-picture").is_none());
        // The keys and the bar lead through all that the chat has on display.
        let place = |window: &mut VisualTestContext| {
            draw(window);
            let places = ["picture-1-of-2", "picture-2-of-2"];
            let found = places.map(|place| window.debug_bounds(place).is_some());
            found.iter().position(|found| *found)
        };
        // The last thumbnail.
        click(window, "agent-thumbnail");
        assert_eq!(place(window), Some(1));
        assert!(inputs(&press(window, &mut receiver, "left")).is_empty());
        assert_eq!(place(window), Some(0));
        press(window, &mut receiver, "left");
        assert_eq!(place(window), Some(1), "around");
        press(window, &mut receiver, "right");
        assert_eq!(place(window), Some(0));
        click(window, "picture-next");
        assert_eq!(place(window), Some(1));
        click(window, "picture-previous");
        assert_eq!(place(window), Some(0));
        press(window, &mut receiver, "escape");
        // Two of the same are two, and the keys lead in their direction. The
        // open one is found again when its preview is another.
        let open_one = |window: &mut VisualTestContext| {
            draw(window);
            window.update(|_, cx| panel.read(cx).picture_on_display().unwrap())
        };
        let twin = |window: &mut VisualTestContext, side: u32| {
            window.update(|window, cx| panel.update(cx, |p, cx| p.twin_fixture(side, window, cx)));
            draw(window);
        };
        let mut thumbnails = Vec::new();
        window.update(|window, cx| {
            let keep = |next: &mut Frame| thumbnails.clone_from(&next.thumbnails);
            panel.update(cx, |p, cx| p.frame_fixture(keep, window, cx));
        });
        twin(window, 720);
        click(window, "agent-thumbnail");
        let (read, first, last) = (
            ("read".into(), 0),
            ("second".into(), 0),
            ("second".into(), 1),
        );
        assert_eq!(open_one(window), last);
        press(window, &mut receiver, "right");
        assert_eq!(open_one(window), read);
        press(window, &mut receiver, "right");
        assert_eq!(open_one(window), first);
        twin(window, 536);
        assert!(window.debug_bounds("picture-2-of-3").is_some());
        press(window, &mut receiver, "right");
        assert_eq!(open_one(window), last);
        press(window, &mut receiver, "left");
        press(window, &mut receiver, "left");
        assert_eq!(open_one(window), read);
        press(window, &mut receiver, "escape");
        window.update(|window, cx| {
            let before = |next: &mut Frame| next.thumbnails = thumbnails;
            panel.update(cx, |p, cx| p.frame_fixture(before, window, cx));
        });
        // What is folded is left out, and one alone has nothing beside it.
        click(window, "agent-viewed-images");
        draw(window);
        click(window, "agent-thumbnail");
        assert_eq!(place(window), None);
        assert!(state(window).is_some());
        press(window, &mut receiver, "right");
        assert!(state(window).is_some());
        press(window, &mut receiver, "escape");
        click(window, "agent-viewed-images");
        while requests.try_recv().is_ok() {}
        press(window, &mut receiver, "h i");
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "hi"));

        // The second time it is at hand.
        click(window, "agent-thumbnail");
        draw(window);
        assert_eq!(state(window), Some((fit, None)));
        assert!(window.debug_bounds("agent-picture-loading").is_none());
        while let Ok(request) = requests.try_recv() {
            assert!(!matches!(request, TestRequest::Picture(..)));
        }
        press(window, &mut receiver, "escape");
        window.update(|_, cx| panel.update(cx, |p, _| p.forget_pictures()));

        // A question that opens behind the picture does not get the draft's
        // next key.
        drop(open(window, &mut requests));
        cli.dialog = Some("Do you want to proceed?");
        cli.paint(window, &terminal);
        draw(window);
        press(window, &mut receiver, "escape");
        draw(window);
        assert!(inputs(&press(window, &mut receiver, "1")).is_empty());
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "hi1"));
        cli.dialog = None;
        cli.paint(window, &terminal);
        draw(window);

        // The picture goes when the keyboard does.
        window.update(|window, _| window.activate_window());
        window.run_until_parked();
        drop(open(window, &mut requests));
        window.update(|window, cx| view.read(cx).focus.clone().focus(window, cx));
        draw(window);
        assert!(state(window).is_none());
        window.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.focus_draft(window, cx));
        });
        draw(window);

        // A host that lost the file leaves the preview.
        drop(open(window, &mut requests));
        draw(window);
        assert_eq!(state(window).unwrap().1, Some("Preview only"));
        click(window, "picture-close");
        assert!(state(window).is_none());
    });
}

/// The picture of a file over the window follows its file and its pane.
#[test]
fn the_picture_of_a_viewer_pane_opens_over_the_window() {
    use super::chrome::view_tests::click;
    use super::picture::Shows as _;
    use splitty_client_core::native_workspace::{ViewerContent, ViewerUpdate};
    let png = |width, height| {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(width, height, image::Rgba([9, 90, 9, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        png.into_inner()
    };
    with_view(|window, view| {
        let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
        let source = model.lifecycle_token();
        let connection = source.connection_id();
        model
            .source_mut(source.source_id())
            .unwrap()
            .apply_snapshot(
                connection,
                &serde_json::json!({"type":"mux.screen_snapshot","screen":{
                    "id":"work","revision":3,"root":side_by_side(),"floating":no_floats(),
                    "panes":{
                        "p0":{"id":"p0","sessionId":"s0"},
                        "p1":{"id":"p1","role":"viewer","viewer":{
                            "source":{"kind":"file","path":"/srv/shot.png"},
                            "originPaneId":"p0","revision":1
                        }}
                    },
                    "sessions":{"s0":{"id":"s0","status":"running"}}
                }}),
            )
            .unwrap();
        let mut receiver = setup(window, &view, model);
        let draw = |window: &mut VisualTestContext| {
            for _ in 0..3 {
                window.update(|window, cx| window.draw(cx).clear(cx));
                window.run_until_parked();
            }
        };
        let arrive = |window: &mut VisualTestContext, version: &str, content: Option<Vec<u8>>| {
            window.update(|_, cx| {
                view.update(cx, |view, cx| {
                    view.sync_viewers(cx);
                    let source = view.selected_model().unwrap().source_token();
                    let content = match content {
                        Some(bytes) => ViewerContent::Document {
                            version: version.into(),
                            bytes: bytes.into(),
                        },
                        None => ViewerContent::Failed {
                            code: "not_found".into(),
                            error: String::new(),
                        },
                    };
                    let pane = "p1".into();
                    view.viewer_update(
                        ViewerUpdate {
                            source,
                            pane,
                            picture: 0,
                            content,
                        },
                        cx,
                    );
                });
            });
            draw(window);
        };
        let scale = |window: &mut VisualTestContext| {
            window.update(|_, cx| {
                view.update(cx, |view, _| view.viewer().map(|open| open.view.scale()))
            })
        };
        assert!(!inputs(&press(window, &mut receiver, "a")).is_empty());
        arrive(window, "1", Some(png(6000, 1200)));
        assert!(scale(window).is_none());
        click(window, "viewer-picture");
        draw(window);
        let fit = scale(window).expect("open");
        assert!(fit < 1., "{fit}");

        // A terminal that has the keyboard gets nothing of it.
        let to_terminal = |window: &mut VisualTestContext| {
            window.update(|window, cx| {
                view.update(cx, |view, cx| {
                    let source = view.selected_model().unwrap().source_token();
                    let mut source = view
                        .model
                        .as_mut()
                        .unwrap()
                        .source_mut(source.source_id())
                        .unwrap();
                    source.focus_pane("p0");
                    drop(source);
                    view.focus_current(window, cx);
                });
            });
            draw(window);
        };
        to_terminal(window);
        assert!(inputs(&press(window, &mut receiver, "+ a")).is_empty());
        assert!(scale(window).unwrap() > fit);
        press(window, &mut receiver, "0");
        draw(window);
        click(window, "agent-picture");
        assert_eq!(scale(window), Some(1.));

        // The file is written again, with another shape.
        press(window, &mut receiver, "0");
        arrive(window, "2", Some(png(3000, 3000)));
        let bounds = window.debug_bounds("agent-picture").unwrap();
        assert!((bounds.size.width / bounds.size.height - 1.).abs() < 0.01);

        assert!(inputs(&press(window, &mut receiver, "escape")).is_empty());
        draw(window);
        assert!(scale(window).is_none() && window.debug_bounds("agent-picture").is_none());
        assert!(!inputs(&press(window, &mut receiver, "a")).is_empty());

        // Without its file there is nothing to show.
        click(window, "viewer-picture");
        draw(window);
        assert!(scale(window).is_some());
        arrive(window, "3", None);
        assert!(scale(window).is_none());
    });
}

#[test]
fn agent_chat_jumps_to_prompts() {
    use super::chrome::view_tests::click;
    use gpui_kit::{point, px, size, ScrollDelta, ScrollEvent};
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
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
        // A newly discovered idle terminal belongs only to All.
        assert!(window.debug_bounds("agents-empty").is_some());
        assert!(window.debug_bounds("agents-jump").is_none());
        click(window, "agents-all");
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
fn agents_menu_prioritizes_requests_and_never_types_the_jump_key() {
    use serde_json::json;
    with_view(|window, view| {
        let panes = ["p0", "p1", "p2", "p3"];
        let mut model = model(tabs(&panes, "p0"), no_floats(), &panes, "p0");
        let source = model.lifecycle_token().source_id();
        for (ix, state) in ["working", "done", "blocked", "idle"].iter().enumerate() {
            let session = format!("s{ix}");
            model
                .ui_test_attach(source, &session, 40 + u32::try_from(ix).unwrap())
                .unwrap();
            let mut record = json!({"state":state,"updatedAt":1});
            if *state == "blocked" {
                record["kind"] = json!("question");
            }
            assert!(model
                .ui_test_program_status(
                    source,
                    &json!({
                        "type":"program_status.changed","id":format!("e{ix}"),"timestamp":1,
                        "screenId":"work","paneId":panes[ix],"sessionId":session,"status":record
                    })
                )
                .unwrap());
        }
        let mut receiver = setup(window, &view, model);
        update(window, &view, |w, _, cx| {
            w.drawer_visible = true;
            w.fixture_running(&panes, false, cx);
        });
        let overview = if is_mac(window) { "cmd-alt-a" } else { "alt-a" };
        let open = |window: &mut VisualTestContext,
                    receiver: &mut mpsc::Receiver<WorkerCommand>| {
            assert!(inputs(&press(window, receiver, overview)).is_empty());
            pass(window, 0);
            assert!(window.debug_bounds("agents-overview").is_some());
        };
        open(window, &mut receiver);
        let first = window.debug_bounds("agents-selected").unwrap();
        assert!(inputs(&press(window, &mut receiver, "down")).is_empty());
        let next = window.debug_bounds("agents-selected").unwrap();
        assert!(first.origin.y < next.origin.y);
        assert_eq!(first.size, next.size);
        assert!(inputs(&press(window, &mut receiver, "down")).is_empty());
        assert_eq!(window.debug_bounds("agents-selected"), Some(first));
        for key in ["right", "left", "escape"] {
            assert!(inputs(&press(window, &mut receiver, key)).is_empty());
        }
        open(window, &mut receiver);
        // If a different conversation takes the selected tab, a stale Enter
        // must neither select it nor default to a different pending result.
        update(window, &view, |w, _, cx| {
            w.fixture_conversation("other", cx)
        });
        let stale = press(window, &mut receiver, "enter");
        assert!(inputs(&stale).is_empty());
        assert!(!stale
            .iter()
            .any(|cmd| matches!(cmd.kind(), Command::Select { .. })));
        assert!(window.debug_bounds("agents-overview").is_some());
        assert!(window.debug_bounds("agents-selected").is_none());
        assert!(inputs(&press(window, &mut receiver, "escape")).is_empty());
        update(window, &view, |w, _, cx| {
            w.fixture_running(&panes, false, cx)
        });
        open(window, &mut receiver);
        let go = press(window, &mut receiver, "enter");
        assert!(inputs(&go).is_empty());
        assert!(go
            .iter()
            .any(|cmd| matches!(cmd.kind(), Command::Select { pane, .. } if pane == "p2")));
        assert!(window.debug_bounds("agents-overview").is_none());
    });
}

#[test]
fn remote_agent_chat_routes_by_attachment_focuses_delayed_draft_and_expires() {
    use super::chrome::view_tests::click;
    use agentctl_protocol::{Address, ReceiveMode, Session, SessionState, Status};
    use splitty_client_core::{
        agent::Hub,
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
        frame.goal = Some("Ship the export".into());
        frame.todos = serde_json::from_value(serde_json::json!([
            {"subject":"Write the export", "started":true}, {"subject":"Test it", "done":true}
        ]))
        .unwrap();
        frame.skills.push(splitty_client_core::agent::Skill {
            token: "$report".into(),
            description: "Summarize test results".into(),
            project: true,
        });
        respond(&frame);
        wait_for_draft(window, true);
        assert!(window.debug_bounds("agent-goal-text").is_none());
        click(window, "agent-goal");
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-goal-text").is_some());
        assert!(window.debug_bounds("agent-todo-list").is_none());
        click(window, "agent-todos");
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(window.debug_bounds("agent-todo-list").is_some());
        window.update(|window, cx| panel.update(cx, |p, cx| p.focus_draft(window, cx)));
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
        // editing a custom model name.
        assert!(window.debug_bounds("agent-commands").is_some());
        let shell = window.update(|_, cx| {
            let view = view.read(cx);
            view.panes[&terminal.pane_key()].terminal.clone()
        });
        let mut cli = Cli {
            codex: true,
            ..Cli::default()
        };
        cli.paint(window, &shell);
        window.simulate_keystrokes("escape enter");
        cli.run(window, &mut worker, &shell);
        assert_eq!(cli.sent, ["/model"]);
        click(window, "agent-activity");
        window.update(|window, cx| window.draw(cx).clear(cx));
        click(window, "agent-native-/model");
        cli.run(window, &mut worker, &shell);
        assert_eq!(cli.sent, ["/model", "/model"]);
        assert!(window.debug_bounds("agent-panel").is_some());
        assert!(inputs(&press(window, &mut worker, &toggle)).is_empty());
        assert!(window.debug_bounds("agent-panel").is_none());
        assert!(inputs(&press(window, &mut worker, &toggle)).is_empty());
        frame.resume_sequence = Some(2);
        frame.active_goal = None;
        respond(&frame);
        wait_for_draft(window, true);
        assert!(window.debug_bounds("agent-goal").is_none());
        assert!(inputs(&press(window, &mut worker, "h i")).is_empty());
        click(window, "agent-send");
        cli.run(window, &mut worker, &shell);
        assert_eq!(cli.sent.last().map(String::as_str), Some("hi"));
        assert!(window.debug_bounds("agent-pending").is_some());
        for control in wire.try_iter() {
            assert!(control["input"].get("Send").is_none());
        }
        // An older host would drop a manual link when suspended. It sends
        // no fresh frame during these switches. The same draft must be usable.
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
        window.update(|_, cx| assert_eq!(panel.read(cx).draft_text(cx), "pin"));
        // A message waits for what its agent is about to use.
        window.update(|window, cx| panel.update(cx, |p, cx| p.focus_draft(window, cx)));
        assert!(inputs(&press(window, &mut worker, "enter")).is_empty());
        cli.run(window, &mut worker, &shell);
        assert_eq!(cli.sent.last().map(String::as_str), Some("hi"));
        stream.event(&serde_json::json!({"type":"agent.event","route":request["route"],"output":{"Ack":[requested[0],{"Ok":null}]}})).unwrap();
        cli.run(window, &mut worker, &shell);
        assert_eq!(cli.sent.last().map(String::as_str), Some("pin"));
        model.disconnect(screen.source_id()).unwrap();
        update(window, &view, |workspace, window, cx| {
            workspace.reconcile(model.clone(), window, cx);
            let pane = &workspace.panes[&terminal.pane_key()];
            assert!(pane.show_agent && pane.agent.as_ref() == Some(&panel));
        });
        // A legacy reconnect can reuse the same screen, pane and session names.
        // Nobody can tell there whether it is the same shell.
        let (_, replacement) = model.ui_test_remote_terminal_fixture("ssh.test").unwrap();
        let mut worker = setup(window, &view, model);
        assert!(window.debug_bounds("agent-toggle").is_none());
        assert!(window.debug_bounds("shell-profile-trigger-slot").is_none());
        assert!(inputs(&press(window, &mut worker, &toggle)).is_empty());
        assert!(window.debug_bounds("agent-panel").is_none());
        update(window, &view, |workspace, _, cx| {
            let view = &workspace.panes[&replacement.pane_key()];
            view.terminal
                .update(cx, |terminal, cx| terminal.attached(cx));
        });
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

        // A plain click opens a titled web page or shows a file, also one that
        // is only named, and copies anything else.
        let file = |receiver: &mut mpsc::Receiver<WorkerCommand>| {
            let commands = std::iter::from_fn(|| receiver.try_recv().ok());
            let mut files = commands.filter_map(|command| match command.kind() {
                Command::OpenFile { pane, path, .. } => Some(format!("{pane} {path}")),
                _ => None,
            });
            files.next()
        };
        file(&mut receiver);
        for (link, opened, shown) in [
            (
                "[Release notes](https://example.test/notes)",
                Some("https://example.test/notes"),
                None,
            ),
            // Nobody knows the folder of this agent.
            ("[main.rs](src/main.rs:12)", None, None),
            ("[Release notes](mailto:me@example.test)", None, None),
            (
                "[Release notes](file:///w/notes.md#L3)",
                None,
                Some("p0 /w/notes.md"),
            ),
            (
                "`/w/before-after.png`",
                None,
                Some("p0 /w/before-after.png"),
            ),
        ] {
            window.update(|w, cx| {
                panel.update(cx, |panel, cx| panel.fixture_text(PROMPT, link, cx));
                w.draw(cx).clear(cx)
            });
            window.run_until_parked();
            window.update(|w, cx| w.draw(cx).clear(cx));
            let before = window.opened_url();
            let reply = window.debug_bounds("agent-body-answer").unwrap();
            let at = reply.origin + point(px(12.), px(8.));
            window.simulate_click(at, Modifiers::default());
            window.run_until_parked();
            assert_eq!(file(&mut receiver).as_deref(), shown, "{link}");
            match opened {
                Some(url) => assert_eq!(window.opened_url().as_deref(), Some(url)),
                None if shown.is_some() => assert_eq!(window.opened_url(), before),
                None => {
                    assert_eq!(window.opened_url(), before);
                    let copied = window.read_from_clipboard().unwrap().text().unwrap();
                    assert!(link.contains(&copied), "{copied}");
                }
            }
        }

        // A drag that ends where it began, a click with Shift, the second
        // click of a double click and a link that moved below the pointer.
        let link = "[Release notes](https://example.test/later)";
        let set = |window: &mut VisualTestContext, text: &str| {
            window.update(|w, cx| {
                panel.update(cx, |panel, cx| panel.fixture_text(PROMPT, text, cx));
                w.draw(cx).clear(cx)
            });
            window.run_until_parked();
            window.update(|w, cx| w.draw(cx).clear(cx));
        };
        set(window, link);
        let reply = window.debug_bounds("agent-body-answer").unwrap();
        let at = reply.origin + point(px(12.), px(8.));
        let none = Modifiers::default();
        window.simulate_mouse_down(at, MouseButton::Left, none);
        window.simulate_mouse_move(at + point(px(60.), px(0.)), MouseButton::Left, none);
        window.simulate_mouse_move(at, MouseButton::Left, none);
        window.simulate_mouse_up(at, MouseButton::Left, none);
        window.simulate_click(at, Modifiers::shift());
        let other = "[Release notes](https://example.test/other)";
        for first in [link.to_owned(), format!("{link}\n\n{other}")] {
            set(window, &first);
            window.simulate_mouse_down(at, MouseButton::Left, none);
            set(window, other);
            window.simulate_mouse_up(at, MouseButton::Left, none);
        }
        // A reply that still grows can extend the address.
        set(window, "https://example.test/path");
        window.simulate_mouse_down(at, MouseButton::Left, none);
        set(window, "https://example.test/pathmore");
        window.simulate_mouse_up(at, MouseButton::Left, none);
        window.run_until_parked();
        assert_eq!(
            window.opened_url().as_deref(),
            Some("https://example.test/notes")
        );
        set(window, link);
        window.simulate_click(at, none);
        assert_eq!(
            window.opened_url().as_deref(),
            Some("https://example.test/later")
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

/// By a tenth of its pane, as far as both keep some room, and only where one is
/// open.
#[test]
fn a_command_makes_the_scratchpad_of_the_focused_pane_taller_or_shorter() {
    use splitty_client_core::keymap::Command as KeyCommand;
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let size = |window: &mut VisualTestContext, command: KeyCommand| {
            update(window, &view, |w, _, cx| w.size_scratchpad(command, cx))
        };
        let run = |window: &mut VisualTestContext, command: KeyCommand| {
            update(window, &view, |w, window, cx| {
                w.run_command(command, window, cx)
            });
        };
        let height = |window: &mut VisualTestContext| {
            for _ in 0..2 {
                window.update(|window, cx| window.draw(cx).clear(cx));
            }
            f32::from(window.debug_bounds("scratchpad-p0").unwrap().size.height)
        };
        let (taller, shorter) = (
            KeyCommand::HeightenScratchpad,
            KeyCommand::ShortenScratchpad,
        );
        assert!(size(window, taller).unwrap().is_err(), "none is open");
        assert!(size(window, KeyCommand::WidenGroup).is_none());
        run(window, KeyCommand::ToggleScratchpad);
        let before = height(window);
        run(window, taller);
        let after = height(window);
        assert!((after / before - 1.3).abs() < 0.03, "{before} {after}");
        run(window, shorter);
        assert!((height(window) - before).abs() < 2.);
        while size(window, taller).unwrap().is_ok() {}
        let most = height(window);
        assert!((most / before - 2.4).abs() < 0.05, "{before} {most}");
    });
}

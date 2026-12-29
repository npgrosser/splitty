//! mobile-client, Layout By Window Size and Compact Layout Leaves The Host's
//! Layout Alone, at the window. What the service hears of a change of the
//! pane is tested with a real one in the client core.
use super::{namesakes, Page, TOUCH};
use crate::workspace::{
    chrome::view_tests::{click, with_view},
    command_tests::{inputs, model, no_floats, press, setup, side_by_side, update},
    Command, WorkerCommand, Workspace,
};
use gpui_kit::{px, size, Entity, VisualTestContext};
use splitty_client_core::workspace::WindowWorkspace;
use tokio::sync::mpsc;

/// Makes the window one of a device without terminals of its own.
fn device(window: &mut VisualTestContext) {
    window.update(|_, cx| {
        cx.set_global(crate::device::RemoteOnly {
            device_key: Some("ecdsa-sha2-nistp256 AAAA test".into()),
        })
    });
}

fn resize(window: &mut VisualTestContext, width: f32, height: f32) {
    window.simulate_resize(size(px(width), px(height)));
    draw(window);
}

fn draw(window: &mut VisualTestContext) {
    for _ in 0..2 {
        window.update(|window, cx| window.draw(cx).clear(cx));
        window.run_until_parked();
    }
}

fn tap(window: &mut VisualTestContext, selector: &'static str) {
    click(window, selector);
    draw(window);
}

fn sent(receiver: &mut mpsc::Receiver<WorkerCommand>) -> Vec<WorkerCommand> {
    std::iter::from_fn(|| receiver.try_recv().ok()).collect()
}

/// Two splits, one of them with a second tab, a floating terminal and a
/// document.
fn full_model() -> WindowWorkspace {
    let root = serde_json::json!({"type":"split","id":"split","axis":"horizontal","sizes":[1,1],"children":[
        {"type":"slot","id":"left","paneIds":["p0","p1"],"activePaneId":"p0"},
        {"type":"slot","id":"right","paneIds":["p2","doc"],"activePaneId":"p2"}
    ]});
    let floating = serde_json::json!([{"id":"float","bounds":{"x":0.1,"y":0.1,"w":0.5,"h":0.5},
        "root":{"type":"slot","id":"float-slot","paneIds":["p3"],"activePaneId":"p3"}}]);
    let panes = ["p0", "p1", "p2", "p3"];
    let mut model = model(root.clone(), floating.clone(), &panes, "p0");
    let owner = model.lifecycle_token();
    let mut states: serde_json::Map<_, _> = panes
        .iter()
        .enumerate()
        .map(|(index, pane)| {
            let state = serde_json::json!({"id":pane,"sessionId":format!("s{index}")});
            ((*pane).to_owned(), state)
        })
        .collect();
    states.insert(
        "doc".into(),
        serde_json::json!({"id":"doc","role":"viewer","title":"plan.md","viewer":{
            "source":{"kind":"file","path":"/work/plan.md"},"originPaneId":"p2","revision":1
        }}),
    );
    let sessions: serde_json::Map<_, _> = (0..panes.len())
        .map(|index| {
            let id = format!("s{index}");
            (id.clone(), serde_json::json!({"id":id,"status":"running"}))
        })
        .collect();
    let snapshot = serde_json::json!({"type":"mux.screen_snapshot","screen":{
        "id":"work","revision":3,"root":root,"floating":floating,
        "panes":states,"sessions":sessions
    }});
    let mut source = model.source_mut(owner.source_id()).unwrap();
    source
        .apply_snapshot(owner.connection_id(), &snapshot)
        .unwrap();
    drop(source);
    model
}

fn page(window: &mut VisualTestContext, view: &Entity<Workspace>) -> Page {
    update(window, view, |workspace, _, _| workspace.compact_page())
}

fn focused(window: &mut VisualTestContext, view: &Entity<Workspace>) -> String {
    update(window, view, |workspace, _, _| {
        let model = workspace.selected_model().unwrap();
        model.focused_pane().unwrap().to_owned()
    })
}

#[test]
fn every_pane_is_listed_and_shown_alone() {
    with_view(|window, view| {
        device(window);
        let mut receiver = setup(window, &view, full_model());
        resize(window, 412., 892.);
        assert!(window.debug_bounds("compact-layout").is_some());
        let commands = sent(&mut receiver);
        let told = commands
            .iter()
            .position(|command| matches!(command.kind(), Command::SetCompact(true)))
            .expect("the worker hears of the layout");
        let shown = |commands: &[WorkerCommand]| {
            commands
                .iter()
                .rev()
                .find_map(|command| match command.kind() {
                    Command::Visible { panes, .. } => Some(panes.clone()),
                    _ => None,
                })
        };
        assert_eq!(shown(&commands[told..]), Some(vec!["p0".to_owned()]));

        for (pane, row) in [
            ("p2", "compact-pane-p2"),
            ("p3", "compact-pane-p3"),
            ("p1", "compact-pane-p1"),
            ("p0", "compact-pane-p0"),
        ] {
            tap(window, "compact-list");
            assert_eq!(page(window, &view), Page::List);
            let height = window.debug_bounds(row).expect("a row").size.height;
            assert!(height >= px(44.), "{row} is {height:?} high");
            sent(&mut receiver);
            tap(window, row);
            assert_eq!(page(window, &view), Page::Pane);
            assert_eq!(focused(window, &view), pane);
            let commands = sent(&mut receiver);
            assert_eq!(shown(&commands), Some(vec![pane.to_owned()]));
            // The choice, what is visible and its size: nothing else.
            assert!(commands.iter().all(|command| matches!(
                command.kind(),
                Command::Select { .. } | Command::Visible { .. } | Command::ResizePane { .. }
            )));
        }

        // A document is named, but not opened here.
        tap(window, "compact-list");
        tap(window, "compact-pane-doc");
        assert_eq!(page(window, &view), Page::List);
        assert_eq!(focused(window, &view), "p0");
    });
}

#[test]
fn the_windows_size_chooses_the_layout_and_keeps_the_terminal() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, full_model());
        // The desktop app has one layout, however small its window.
        resize(window, 412., 892.);
        assert!(window.debug_bounds("compact-layout").is_none());
        device(window);
        resize(window, 1280., 800.);
        assert!(window.debug_bounds("compact-layout").is_none());
        let terminal = update(window, &view, |workspace, _, _| {
            workspace.focused_terminal().unwrap().entity_id()
        });
        sent(&mut receiver);

        for (width, height) in [(600., 800.), (915., 412.)] {
            resize(window, width, height);
            assert!(window.debug_bounds("compact-layout").is_some());
            let same = update(window, &view, |workspace, _, _| {
                workspace.focused_terminal().unwrap().entity_id()
            });
            assert_eq!(same, terminal, "the view and its history stay");
        }
        assert_eq!(inputs(&press(window, &mut receiver, "x")), [b"x".to_vec()]);

        tap(window, "compact-title");
        assert_eq!(inputs(&press(window, &mut receiver, "y")), [b"y".to_vec()]);

        // The pane chosen in the small window has the focus in the wide one.
        tap(window, "compact-list");
        tap(window, "compact-pane-p1");
        sent(&mut receiver);
        resize(window, 1200., 800.);
        assert!(window.debug_bounds("compact-layout").is_none());
        assert_eq!(focused(window, &view), "p1");
        let commands = sent(&mut receiver);
        assert!(commands
            .iter()
            .any(|command| matches!(command.kind(), Command::SetCompact(false))));
        assert!(!commands
            .iter()
            .any(|command| matches!(command.kind(), Command::Select { .. })));
        update(window, &view, |workspace, _, _| {
            let model = workspace.selected_model().unwrap();
            assert_eq!(model.displayed_panes(), ["p1", "p2", "p3"]);
        });
    });
}

/// The worker answers with its own view of the window; the window's layout
/// does not go back to the old one meanwhile.
#[test]
fn a_model_from_before_the_change_does_not_bring_the_layout_back() {
    with_view(|window, view| {
        device(window);
        let mut receiver = setup(window, &view, full_model());
        resize(window, 412., 892.);
        tap(window, "compact-list");
        tap(window, "compact-pane-p2");
        sent(&mut receiver);
        update(window, &view, |workspace, window, cx| {
            let mut late = workspace.model.clone().unwrap();
            late.set_compact(false);
            workspace.reconcile(late, window, cx);
        });
        draw(window);
        update(window, &view, |workspace, _, _| {
            let model = workspace.selected_model().unwrap();
            assert_eq!(model.displayed_panes(), ["p2"]);
        });
    });
}

/// What a finger is meant to hit in a menu is as large as in the list.
#[test]
fn a_menus_rows_are_large_enough_for_a_finger() {
    with_view(|window, view| {
        device(window);
        let _receiver = setup(window, &view, full_model());
        resize(window, 412., 892.);
        update(window, &view, |workspace, window, cx| {
            workspace.connect_host(window, cx)
        });
        draw(window);
        let row = window.debug_bounds("popover-manage-hosts").unwrap();
        assert!(row.size.height >= px(TOUCH), "{row:?}");
        let left = row.left();
        let right = px(412.) - row.right();
        assert!((left - right).abs() < px(2.), "centered: {row:?}");
    });
}

#[test]
fn closing_a_terminal_with_a_running_program_asks_first() {
    with_view(|window, view| {
        device(window);
        let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
        let owner = model.lifecycle_token();
        let busy = serde_json::json!({"type":"mux.screen_snapshot","screen":{
            "id":"work","revision":3,"root":side_by_side(),"floating":[],
            "panes":{"p0":{"id":"p0","sessionId":"s0"},"p1":{"id":"p1","sessionId":"s1"}},
            "sessions":{"s0":{"id":"s0","status":"running","busy":true},
                "s1":{"id":"s1","status":"running"}}
        }});
        model
            .source_mut(owner.source_id())
            .unwrap()
            .apply_snapshot(owner.connection_id(), &busy)
            .unwrap();
        let mut receiver = setup(window, &view, model);
        resize(window, 412., 892.);
        sent(&mut receiver);
        tap(window, "compact-actions");
        tap(window, "popover-close-terminal");
        let assess = sent(&mut receiver)
            .into_iter()
            .find(|command| matches!(command.kind(), Command::AssessClose { .. }))
            .expect("the terminal is assessed");
        update(window, &view, |workspace, window, cx| {
            assert!(workspace.answer_close_assessment_for_test(&assess, window, cx));
        });
        assert!(window.has_pending_prompt(), "a running program asks");
        assert!(sent(&mut receiver)
            .iter()
            .all(|command| !matches!(command.kind(), Command::RequestClose { .. })));
    });
}

#[test]
fn terminals_and_screens_are_created_renamed_and_closed() {
    with_view(|window, view| {
        device(window);
        let mut receiver = setup(window, &view, full_model());
        resize(window, 412., 892.);
        sent(&mut receiver);
        tap(window, "compact-actions");
        tap(window, "popover-new-terminal");
        assert!(sent(&mut receiver)
            .iter()
            .any(|command| matches!(command.kind(), Command::Tab { pane, .. } if pane == "p0")));

        tap(window, "compact-list");
        let menu = update(window, &view, |workspace, _, _| {
            let key = workspace.current_screen_key().unwrap();
            &*Box::leak(format!("compact-screen-menu-{key}").into_boxed_str())
        });
        tap(window, menu);
        tap(window, "popover-rename");
        press(window, &mut receiver, "secondary-a N o t e s");
        window.simulate_keystrokes("enter");
        draw(window);
        assert!(sent(&mut receiver).iter().any(|command| matches!(
            command.kind(),
            Command::RenameScreen { name, .. } if name == "Notes"
        )));

        tap(window, menu);
        tap(window, "popover-close");
        assert!(sent(&mut receiver)
            .iter()
            .any(|command| matches!(command.kind(), Command::AssessClose { .. })));

        tap(window, "compact-back");
        tap(window, "compact-actions");
        tap(window, "popover-new-screen");
        // The shown Screen is on no host, so the host is asked for.
        assert!(window.debug_bounds("popover-manage-hosts").is_some());
    });
}

/// Back closes what lies on top, then leaves the pane for the list, and from
/// there it is the system's.
#[test]
fn back_leads_from_a_menu_over_the_pane_to_the_list() {
    with_view(|window, view| {
        device(window);
        let _receiver = setup(window, &view, full_model());
        let back = |window: &mut VisualTestContext| {
            let step = update(window, &view, |workspace, window, cx| {
                let step = workspace.can_go_back(window, cx);
                workspace.go_back(window, cx);
                step
            });
            draw(window);
            step
        };
        resize(window, 1280., 800.);
        assert!(!back(window), "the wide layout has nothing below it");
        resize(window, 412., 892.);
        tap(window, "compact-actions");
        assert!(back(window));
        assert!(window.debug_bounds("popover-new-terminal").is_none());
        assert_eq!(page(window, &view), Page::Pane);
        assert!(back(window));
        assert_eq!(page(window, &view), Page::List);
        assert!(!back(window));

        tap(window, "compact-settings");
        assert_eq!(page(window, &view), Page::Settings);
        assert!(back(window));
        assert_eq!(page(window, &view), Page::List);
        tap(window, "compact-back");
        assert_eq!(page(window, &view), Page::Pane);
    });
}

#[test]
fn panes_with_the_same_title_are_numbered_in_the_order_of_the_list() {
    let screen = serde_json::json!({
        "id":"work","revision":1,
        "root":{"type":"slot","id":"slot","paneIds":["a","b","c","d","e"],"activePaneId":"a"},
        "floating":[{"id":"float","bounds":{"x":0.1,"y":0.1,"w":0.5,"h":0.5},
            "root":{"type":"slot","id":"float-slot","paneIds":["f"],"activePaneId":"f"}}],
        "panes":{
            "a":{"id":"a","title":"bash: ~"},
            "b":{"id":"b","title":"bash: /srv"},
            "c":{"id":"c","title":"\u{2733} bash: ~"},
            "d":{"id":"d"},
            "e":{"id":"e","title":"Terminal"},
            "f":{"id":"f","title":"bash: ~"}
        },
        "sessions":{}
    });
    let screen = serde_json::from_value(screen).unwrap();
    let mut numbers: Vec<_> = namesakes(&screen).into_iter().collect();
    numbers.sort_unstable();
    // The icon before a title is not what tells two panes apart in text, and
    // a pane without a title is listed as a terminal.
    assert_eq!(numbers, [("a", 1), ("c", 2), ("d", 1), ("e", 2), ("f", 3)]);
}

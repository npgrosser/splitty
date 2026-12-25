//! Reviews that a process waits for.
use super::Answering;
use crate::workspace::{
    chrome::view_tests::with_view,
    command_tests::{model, no_floats, setup, side_by_side},
    Workspace,
};
use gpui_kit::{Entity, VisualTestContext};
use splitty_client_core::native_workspace::{ReviewAnswered, ViewerContent, ViewerUpdate};
use splitty_client_core::workspace::WindowWorkspace;

/// The document `p1` of the terminal `p0`, whose review `wait` asks for, in
/// the layout `root`.
fn show(model: &mut WindowWorkspace, root: serde_json::Value, revision: u64, wait: &str) {
    let source = model.local_source().source_token();
    let event = serde_json::json!({"type":"mux.screen_snapshot","screen":{
        "id":"work","revision":revision,"root":root,"floating":no_floats(),
        "panes":{
            "p0":{"id":"p0","sessionId":"s0"},
            "p1":{"id":"p1","role":"viewer","viewer":{
                "source":{"kind":"file","path":"/srv/plan.md"},
                "originPaneId":"p0","revision":1,
                "reviewWait":{"id":wait,"title":"claude"}
            }}
        },
        "sessions":{"s0":{"id":"s0","status":"running"}}
    }});
    let mut local = model.source_mut(source.source_id()).unwrap();
    local
        .apply_snapshot(source.connection_id(), &event)
        .unwrap();
}

fn waiting(root: serde_json::Value) -> WindowWorkspace {
    let mut model = model(root.clone(), no_floats(), &["p0", "p1"], "p0");
    show(&mut model, root, 3, "wait-1");
    model
}

/// Whether the pane says that its document changed since the review was asked
/// for.
fn changed(window: &mut VisualTestContext, view: &Entity<Workspace>) -> bool {
    window.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.sync_viewers(cx);
            let key = view.selected_model().unwrap().pane_key("p1");
            view.refresh_viewer_notes(&key, cx);
            view.viewer_changed_during_wait(&key)
        })
    })
}

#[test]
fn a_review_asked_for_before_the_first_read_is_about_what_that_read_brings() {
    with_view(|window, view| {
        let _commands = setup(window, &view, waiting(side_by_side()));
        let arrive = |window: &mut VisualTestContext, version: &str| {
            window.update(|_, cx| {
                view.update(cx, |view, cx| {
                    let update = ViewerUpdate {
                        source: view.selected_model().unwrap().source_token(),
                        pane: "p1".into(),
                        content: ViewerContent::Document {
                            version: version.into(),
                            bytes: b"# Plan".to_vec().into(),
                        },
                    };
                    view.viewer_update(update, cx);
                })
            });
        };
        assert!(!changed(window, &view));
        arrive(window, "1");
        assert!(!changed(window, &view), "the version that is reviewed");
        arrive(window, "2");
        assert!(changed(window, &view));

        window.update(|_, cx| {
            view.update(cx, |view, _| {
                show(view.model.as_mut().unwrap(), side_by_side(), 4, "wait-2");
            })
        });
        assert!(!changed(window, &view), "another review, of this version");
    });
}

/// viewer-panes, A Document Comes To The Front (The review is answered).
#[test]
fn an_answered_review_brings_the_terminal_behind_it_back() {
    let tabs = serde_json::json!({
        "type":"slot","id":"slot","paneIds":["p0","p1"],"activePaneId":"p1"
    });
    for (root, accepted, after) in [
        (tabs.clone(), true, vec!["p0"]),
        (tabs, false, vec!["p1"]),
        (side_by_side(), true, vec!["p0", "p1"]),
    ] {
        with_view(|window, view| {
            let _commands = setup(window, &view, waiting(root));
            window.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.select("p1", window, cx);
                    view.sync_viewers(cx);
                    let model = view.selected_model().unwrap();
                    let (source, key) = (model.source_token(), model.pane_key("p1"));
                    view.viewers.get_mut(&key).unwrap().answering = Some(Answering {
                        wait_id: "wait-1".into(),
                        entries: Vec::new(),
                    });
                    let answer = ReviewAnswered {
                        source,
                        pane: "p1".into(),
                        wait_id: "wait-1".into(),
                        accepted,
                    };
                    view.review_answered(answer, window, cx);
                    let model = view.selected_model().unwrap();
                    assert_eq!(model.displayed_panes(), after);
                    let focused = if after == ["p0"] { "p0" } else { "p1" };
                    assert_eq!(model.focused_pane(), Some(focused));
                });
            });
        });
    }
}

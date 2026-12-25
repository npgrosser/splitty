//! Reviews that a process waits for.
use crate::workspace::{
    chrome::view_tests::{click, with_view},
    command_tests::{model, no_floats, setup, side_by_side},
    Command, Workspace,
};
use gpui_kit::{Entity, VisualTestContext};
use splitty_client_core::native_workspace::{ViewerContent, ViewerUpdate};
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

#[test]
fn a_document_that_changes_under_its_first_read_is_not_the_one_to_review() {
    let failed = |code: &str| ViewerContent::Failed {
        code: code.into(),
        error: String::new(),
    };
    // The read can fail before the window has looked at the review.
    for is_early in [false, true] {
        with_view(|window, view| {
            let _commands = setup(window, &view, waiting(side_by_side()));
            window.update(|_, cx| view.update(cx, |view, cx| view.sync_viewers(cx)));
            let arrive = |window: &mut VisualTestContext, content| {
                window.update(|_, cx| {
                    view.update(cx, |view, cx| {
                        let update = ViewerUpdate {
                            source: view.selected_model().unwrap().source_token(),
                            pane: "p1".into(),
                            content,
                        };
                        view.viewer_update(update, cx);
                    })
                });
            };
            if !is_early {
                assert!(!changed(window, &view));
                arrive(window, failed("busy"));
                assert!(!changed(window, &view));
            }
            let document = |version: &str| ViewerContent::Document {
                version: version.into(),
                bytes: b"# Another plan".to_vec().into(),
            };
            arrive(window, failed("changed"));
            arrive(window, document("2"));
            assert!(changed(window, &view), "early: {is_early}");

            // What the next review is about was read before it changed.
            window.update(|_, cx| {
                view.update(cx, |view, _| {
                    show(view.model.as_mut().unwrap(), side_by_side(), 4, "wait-2");
                })
            });
            if !is_early {
                assert!(!changed(window, &view));
            }
            arrive(window, failed("changed"));
            arrive(window, document("2"));
            assert!(!changed(window, &view), "it is that version again");
            for content in [document("3"), failed("changed"), document("3")] {
                arrive(window, content);
            }
            assert!(changed(window, &view), "it is still not that version");
        });
    }
}

/// viewer-panes, A Document Comes To The Front: remarks are written in the
/// document, wherever the keyboard was before.
#[test]
fn who_writes_a_remark_writes_in_the_document() {
    with_view(|window, view| {
        let mut model = waiting(side_by_side());
        model.ui_test_reviews(model.lifecycle_token().source_id());
        let mut sent = setup(window, &view, model);
        window.update(|window, cx| {
            window.activate_window();
            view.update(cx, |view, cx| view.sync_viewers(cx));
        });
        window.run_until_parked();
        let has_keyboard = |window: &mut VisualTestContext| {
            window.update(|window, cx| {
                let view = view.read(cx);
                let model = view.selected_model().unwrap();
                let terminal = &view.panes[&model.pane_key("p0")].terminal;
                let terminal = terminal.read(cx).has_focus(window);
                (terminal, view.viewer_field_has_keyboard(window, cx))
            })
        };
        assert_eq!(has_keyboard(window), (true, false));
        click(window, "viewer-notes-toggle");
        click(window, "viewer-note-field");
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(has_keyboard(window), (false, true));
        let mut sent = std::iter::from_fn(|| sent.try_recv().ok());
        assert!(sent.any(|it| matches!(it.kind(), Command::Select { pane, .. } if pane == "p1")));
        window.simulate_keystrokes("a");
        window.update(|window, cx| {
            view.update(cx, |view, cx| {
                let written = view.presence.written(std::time::Instant::now());
                let document = view.selected_model().unwrap().pane_key("p1");
                assert_eq!(written, Some(document));
                // Whatever asks for the usual place leaves the field alone.
                view.focus_current(window, cx);
            })
        });
        assert_eq!(has_keyboard(window), (false, true));
    });
}

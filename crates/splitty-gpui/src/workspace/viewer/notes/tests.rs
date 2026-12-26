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
                        picture: 0,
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
                            picture: 0,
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

/// viewer-annotations, Passages Of A Rendered HTML File.
#[test]
fn a_passage_of_a_rendered_html_file_is_found_in_its_source() {
    use super::super::Shown;
    with_view(|window, view| {
        let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
        let source = model.local_source().source_token();
        let event = serde_json::json!({"type":"mux.screen_snapshot","screen":{
            "id":"work","revision":3,"root":side_by_side(),"floating":no_floats(),
            "panes":{
                "p0":{"id":"p0","sessionId":"s0"},
                "p1":{"id":"p1","role":"viewer","viewer":{
                    "source":{"kind":"file","path":"/srv/page.html"},
                    "originPaneId":"p0","revision":1
                }}
            },
            "sessions":{"s0":{"id":"s0","status":"running"}}
        }});
        let mut local = model.source_mut(source.source_id()).unwrap();
        local
            .apply_snapshot(source.connection_id(), &event)
            .unwrap();
        drop(local);
        let _commands = setup(window, &view, model);
        // Has all of the document selected, as the user would.
        let mut select = |text: &str, version: &str| {
            window.update(|_, cx| {
                view.update(cx, |view, cx| {
                    view.sync_viewers(cx);
                    let update = ViewerUpdate {
                        source: view.selected_model().unwrap().source_token(),
                        pane: "p1".into(),
                        picture: 0,
                        content: ViewerContent::Document {
                            version: version.into(),
                            bytes: text.as_bytes().to_vec().into(),
                        },
                    };
                    view.viewer_update(update, cx);
                })
            });
            for _ in 0..2 {
                window.update(|window, cx| window.draw(cx).clear(cx));
                window.run_until_parked();
            }
            window.update(|_, cx| {
                let entry = view.read(cx).viewers.values().next().unwrap();
                let Some(Shown::Markdown { view: shown, .. }) = &entry.shown else {
                    panic!("it is rendered");
                };
                shown.clone().update(cx, |shown, cx| shown.select_all(cx));
            });
            window
                .executor()
                .advance_clock(std::time::Duration::from_millis(50));
            window.run_until_parked();
            window.update(|_, cx| {
                let view = view.read(cx);
                let key = view.selected_model().unwrap().pane_key("p1");
                let passage = view.viewer_selection(&key, cx);
                (passage, view.viewers[&key].unplaced)
            })
        };
        let title = "<title>Sales</title>\n";
        let (passage, unplaced) = select(&format!("{title}<p>One <b>two</b></p>\n"), "1");
        let passage = passage.unwrap();
        assert_eq!(
            (passage.quote.as_str(), passage.start_line),
            ("One <b>two", 2)
        );
        assert!(unplaced.is_none());
        // The usual parts of a report, as the rendering reads them.
        let report = format!(
            "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">{title}\
             <style>td > b {{ color: red }}</style></head>\n<body><h1>Report &amp; more</h1>\n\
             <!-- by hand -->\n<ul><li>first<li>second <a href=\"#x\">link</a></ul>\n\
             <ol>\n<li><p>one</p></li>\n<li>two</li>\n</ol>\n<pre><code>let a = 1;\nlet b;</code></pre>\n\
             <table><thead><tr><th>Suite</th></tr></thead><tr><td>core<td>7<br>1</table>\n\
             <details><summary>Sum</summary>body</details><button>Click</button> <kbd>K</kbd>\n\
             <svg viewBox=\"0 0 1 1\"><path d=\"M0 0\"/></svg><hr><blockquote>said</blockquote>\n\
             <script>document.title = '<b>no</b>'</script></body></html>\n"
        );
        let (passage, unplaced) = select(&report, "2");
        assert!(unplaced.is_none());
        let passage = passage.unwrap();
        assert!(passage.quote.starts_with("Report &amp;") && passage.quote.ends_with("said"));
        // One of these stands for the other, and the source has it as well.
        let entity = "<p>r&eacute;sum&eacute;</p>\n<script>'</scripture>résumé'</script>";
        for (version, text) in [("3", entity), ("4", "<p>Caf&eacute;</p>\n<p>Café</p>")] {
            let (passage, unplaced) = select(text, version);
            assert!(passage.is_none() && unplaced.is_some(), "{text}");
        }
        // The rendering leaves out the caption, and shows the script.
        let table = "<table><caption>Sales</caption>\n<tr><td><script>Sales</script></table>";
        let (passage, unplaced) = select(table, "6");
        assert!(passage.is_none() && unplaced.is_some());
        // Words that the source has otherwise are no passage.
        let (passage, unplaced) = select(&format!("{title}<p>One &frac12;</p>\n"), "7");
        assert!(passage.is_none() && unplaced.is_some());
    });
}

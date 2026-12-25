//! Running documents in a window, in an engine that only notes what it is told.
use super::super::{Shown, RENDER_LIMIT, REREAD};
use crate::web_view::fake::{hold_next, is_reserved, Document};
use crate::workspace::{
    chrome::view_tests::{click, with_view},
    command_tests::{inputs, modded, model, no_floats, press, setup, side_by_side},
    Command, WorkerCommand, Workspace,
};
use gpui_kit::{Entity, VisualTestContext};
use splitty_client_core::appearance::ColorScheme;
use splitty_client_core::native_workspace::{ViewerContent, ViewerUpdate};
use std::rc::Rc;
use tokio::sync::mpsc;

/// The viewer pane `p1`, to the right of the terminal `p0`.
struct Viewer<'a> {
    window: &'a mut VisualTestContext,
    view: Entity<Workspace>,
    sent: mpsc::Receiver<WorkerCommand>,
}

fn screen(revision: u64, path: &str) -> serde_json::Value {
    serde_json::json!({"type":"mux.screen_snapshot","screen":{
        "id":"work","revision":revision,"root":side_by_side(),"floating":no_floats(),
        "panes":{
            "p0":{"id":"p0","sessionId":"s0"},
            "p1":{"id":"p1","role":"viewer","viewer":{
                "source":{"kind":"file","path":path},
                "originPaneId":"p0","revision":revision
            }}
        },
        "sessions":{"s0":{"id":"s0","status":"running"}}
    }})
}

/// Runs `run` with the file at `path` in the viewer pane, and the keyboard in
/// the terminal.
fn with_viewer(path: &str, run: impl FnOnce(&mut Viewer)) {
    with_view(|window, view| {
        let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
        let source = model.lifecycle_token();
        model
            .source_mut(source.source_id())
            .unwrap()
            .apply_snapshot(source.connection_id(), &screen(3, path))
            .unwrap();
        let sent = setup(window, &view, model);
        run(&mut Viewer { window, view, sent });
    });
}

impl Viewer<'_> {
    fn draw(&mut self) {
        for _ in 0..3 {
            self.window.update(|window, cx| window.draw(cx).clear(cx));
            self.window.run_until_parked();
        }
    }

    /// Has the pane show another file.
    fn change_source(&mut self, revision: u64, path: &str) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, cx| {
                let source = view.selected_model().unwrap().source_token();
                let model = view.model.as_mut().unwrap();
                model
                    .source_mut(source.source_id())
                    .unwrap()
                    .apply_snapshot(source.connection_id(), &screen(revision, path))
                    .unwrap();
                cx.notify();
            })
        });
        self.draw();
    }

    fn arrive(&mut self, version: &str, text: &str) {
        self.read(ViewerContent::Document {
            version: version.into(),
            bytes: text.as_bytes().to_vec().into(),
        });
    }

    /// The service answers a read of the pane's file.
    fn read(&mut self, content: ViewerContent) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, cx| {
                view.sync_viewers(cx);
                let source = view.selected_model().unwrap().source_token();
                view.viewer_update(
                    ViewerUpdate {
                        source,
                        pane: "p1".into(),
                        content,
                    },
                    cx,
                );
            });
        });
        self.draw();
    }

    fn read_missing(&mut self) {
        self.read(ViewerContent::Failed {
            code: "not_found".into(),
            error: String::new(),
        });
    }

    /// Whether the pane asks for its file again once it is time to.
    fn reads_again(&mut self) -> bool {
        while self.sent.try_recv().is_ok() {}
        self.window.update(|_, cx| {
            self.view.update(cx, |view, cx| {
                for entry in view.viewers.values_mut() {
                    entry.last_read = entry.last_read.and_then(|at| at.checked_sub(REREAD));
                }
                view.sync_viewers(cx);
            })
        });
        std::iter::from_fn(|| self.sent.try_recv().ok())
            .any(|command| matches!(command.kind(), Command::ReadViewer { .. }))
    }

    fn click(&mut self, selector: &'static str) {
        click(self.window, selector);
        self.draw();
    }

    fn is_shown(&mut self, selector: &'static str) -> bool {
        self.window.debug_bounds(selector).is_some()
    }

    /// Presses a key, and returns the commands it sent. The document gets the
    /// key instead of the window if it has the keyboard, unless the window has
    /// reserved the key.
    fn press(&mut self, keys: &str) -> Vec<WorkerCommand> {
        let is_for_document = self.types_into_document()
            && !self
                .window
                .update(|window, cx| is_reserved(keys, &window.context_stack(), cx));
        if is_for_document {
            return Vec::new();
        }
        let sent = press(self.window, &mut self.sent, keys);
        self.draw();
        sent
    }

    /// Presses a key with the platform's modifier.
    fn press_modded(&mut self, keys: &str) -> Vec<WorkerCommand> {
        let keys = modded(self.window, keys);
        self.press(&keys)
    }

    fn types_into_terminal(&mut self) -> bool {
        !inputs(&self.press("a")).is_empty()
    }

    fn types_into_document(&mut self) -> bool {
        self.window.update(|window, cx| {
            let view = self.view.read(cx);
            view.viewers.values().any(|entry| {
                entry
                    .running
                    .as_ref()
                    .is_some_and(|running| running.view.read(cx).has_keyboard(window, cx))
            })
        })
    }

    /// Whether the keys of the panes work.
    fn goes_to_terminal_and_back(&mut self) -> bool {
        self.press_modded("shift-left");
        let was_there = self.types_into_terminal();
        self.press_modded("shift-right");
        was_there && !self.types_into_terminal()
    }

    /// Runs the document until it shows something.
    fn run(&mut self) -> Rc<Document> {
        self.click("viewer-run");
        let document = Document::all().pop().expect("a document runs");
        document.show();
        self.draw();
        document
    }
}

#[test]
fn the_title_of_an_html_document_is_no_text_of_it() {
    let shown = |text: &str| {
        let mut shown = String::new();
        with_viewer("/srv/page.html", |viewer| {
            viewer.arrive("1", text);
            viewer.window.update(|_, cx| {
                let entry = viewer.view.read(cx).viewers.values().next().unwrap();
                let Some(Shown::Markdown { view, .. }) = &entry.shown else {
                    panic!("a document is rendered");
                };
                shown = view.read(cx).rendered_text().as_str().trim().to_owned();
                assert_eq!(entry.text.as_deref(), Some(text), "it runs with its title");
            });
        });
        shown
    };
    let body = "<h1>Sales</h1><p>One <title-card>card</title-card></p>";
    let wanted = shown(body);
    assert!(wanted.contains("Sales") && wanted.contains("card"));
    for title in [
        "<title>Größe &amp; Farbe</title>",
        "<html><head><TITLE lang=en>\nChart\n</Title></head>",
        "<title></title>",
    ] {
        assert_eq!(shown(&format!("{title}{body}")), wanted, "{title}");
    }
}

#[test]
fn an_html_document_runs_when_asked_and_follows_its_file() {
    with_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        assert!(Document::all().is_empty(), "a document starts inert");

        let document = viewer.run();
        viewer.arrive("2", "<p>two");
        assert_eq!(*document.versions.borrow(), ["<p>one", "<p>two"]);

        // The source in its place leaves it running.
        viewer.click("viewer-mode");
        assert!(!viewer.types_into_document());
        viewer.click("viewer-mode");
        assert!(viewer.types_into_document() && Document::all().len() == 1);

        viewer.click("viewer-run");
        assert!(Document::all().is_empty());
    });
}

#[test]
fn a_document_too_large_to_render_still_runs() {
    with_viewer("/srv/chart.html", |viewer| {
        let text = "<!-- a library -->\n".repeat(RENDER_LIMIT / 16);
        viewer.arrive("1", &text);
        assert!(
            !viewer.is_shown("viewer-mode"),
            "its source is all there is"
        );
        assert_eq!(*viewer.run().versions.borrow(), [text]);
        // While it runs there is a way to its source and back.
        viewer.click("viewer-mode");
        assert!(!viewer.types_into_document());
        viewer.click("viewer-mode");
        assert!(viewer.types_into_document());
    });
}

#[test]
fn another_document_in_the_pane_starts_inert() {
    with_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        viewer.run();
        viewer.change_source(4, "/srv/other.html");
        viewer.arrive("1", "<p>other");
        assert!(Document::all().is_empty());
        viewer.run();
        viewer.change_source(5, "/srv/missing.html");
        viewer.read_missing();
        assert!(Document::all().is_empty());

        // Only HTML has scripts.
        viewer.change_source(6, "/srv/notes.md");
        viewer.arrive("1", "# Notes");
        assert!(!viewer.is_shown("viewer-run"));
    });
}

#[test]
fn a_running_document_has_the_keyboard_while_its_pane_is_focused() {
    with_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        assert!(viewer.types_into_terminal());

        // Its pane has the keyboard until the document shows something.
        let start = hold_next();
        viewer.click("viewer-run");
        assert!(!viewer.types_into_terminal() && !viewer.types_into_document());
        drop(start);
        viewer.draw();
        assert!(!viewer.types_into_terminal() && !viewer.types_into_document());
        Document::all()[0].show();
        viewer.draw();
        assert!(viewer.types_into_document());

        viewer.press_modded("shift-left");
        assert!(viewer.types_into_terminal() && !viewer.types_into_document());
        let sent = viewer.press_modded("shift-right");
        assert!(sent.iter().any(|command| matches!(
            command.kind(),
            Command::Select { pane, .. } if pane == "p1"
        )));
        assert!(viewer.types_into_document());

        // One that shows late leaves the keyboard where the user has taken it.
        viewer.click("viewer-run");
        viewer.click("viewer-run");
        viewer.press_modded("shift-left");
        Document::all()[0].show();
        viewer.draw();
        assert!(viewer.types_into_terminal() && !viewer.types_into_document());

        // Nor does it get it while its source is shown.
        viewer.click("viewer-run");
        viewer.click("viewer-run");
        viewer.click("viewer-mode");
        Document::all()[0].show();
        viewer.draw();
        assert!(!viewer.types_into_document());
        viewer.click("viewer-mode");
        assert!(viewer.types_into_document());
        viewer.press_modded("shift-left");

        // So does the pane's bar.
        for button in ["viewer-mode", "viewer-mode", "viewer-run"] {
            viewer.click(button);
            assert!(viewer.types_into_terminal(), "{button}");
        }
    });
}

#[test]
fn the_keyboard_comes_back_with_the_document() {
    with_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        let document = viewer.run();
        // Its source, or a file that is gone, in its place.
        viewer.click("viewer-mode");
        assert!(!viewer.types_into_document() && viewer.goes_to_terminal_and_back());
        viewer.click("viewer-mode");
        assert!(viewer.types_into_document());
        viewer.read_missing();
        assert!(!viewer.is_shown("viewer-mode"));
        assert!(!viewer.types_into_document() && viewer.goes_to_terminal_and_back());
        viewer.arrive("2", "<p>two");
        assert!(viewer.types_into_document());

        // Not where the user has taken it elsewhere meanwhile.
        viewer.read_missing();
        viewer.press_modded("shift-left");
        viewer.arrive("3", "<p>three");
        assert!(viewer.types_into_terminal() && !viewer.types_into_document());

        // The pane keeps it when the document does not come back.
        viewer.press_modded("shift-right");
        assert!(viewer.types_into_document());
        document.stop("It has ended.");
        viewer.draw();
        assert!(viewer.goes_to_terminal_and_back());
        viewer.change_source(4, "/srv/other.html");
        viewer.arrive("1", "<p>other");
        assert!(Document::all().is_empty() && viewer.goes_to_terminal_and_back());
    });
}

#[test]
fn a_document_gets_no_key_that_the_window_uses_itself() {
    with_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        viewer.run();
        viewer.press_modded("r");
        assert!(viewer.is_shown("arrange-mark"));
        assert!(!viewer.types_into_document());
        // Not even one that comes back meanwhile.
        viewer.read_missing();
        viewer.arrive("2", "<p>two");
        assert!(viewer.is_shown("arrange-mark"));
        assert!(!viewer.types_into_document());
        viewer.press("escape");
        assert!(!viewer.is_shown("arrange-mark"));
        assert!(viewer.types_into_document());

        // Over the Drawer it types on, and Escape closes the Drawer.
        let is_open = |viewer: &mut Viewer| {
            viewer
                .window
                .update(|_, cx| viewer.view.read(cx).drawer_overlay_open)
        };
        viewer.press_modded("shift-b");
        assert!(is_open(viewer) && viewer.types_into_document());
        viewer.press("escape");
        assert!(!is_open(viewer) && viewer.types_into_document());
    });
}

#[test]
fn a_file_that_is_built_again_runs_again_by_itself() {
    with_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        let document = viewer.run();
        viewer.read_missing();
        assert!(viewer.reads_again());
        viewer.read_missing();
        assert!(viewer.reads_again());
        viewer.arrive("2", "<p>two");
        assert_eq!(*document.versions.borrow(), ["<p>one", "<p>two"]);

        // A hidden window asks for nothing, not even for a newer record.
        let set_visible = |viewer: &mut Viewer, visible| {
            viewer.window.update(|_, cx| {
                viewer
                    .view
                    .update(cx, |view, _| view.notification_window_visible = visible)
            })
        };
        set_visible(viewer, false);
        viewer.change_source(4, "/srv/page.html");
        assert!(!viewer.reads_again());
        set_visible(viewer, true);
        assert!(viewer.reads_again());

        // It can be ended also while there is nothing to show.
        viewer.read_missing();
        viewer.click("viewer-run");
        assert!(Document::all().is_empty() && !viewer.is_shown("viewer-run"));
    });
}

#[test]
fn a_document_that_ended_runs_again_when_asked() {
    with_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        viewer.run().stop("It has ended.");
        viewer.draw();
        assert!(Document::all().is_empty());
        assert!(!viewer.types_into_terminal() && !viewer.types_into_document());

        // Its file has changed meanwhile.
        viewer.arrive("2", "<p>two");
        viewer.click("viewer-run-again");
        let [document] = Document::all().try_into().ok().expect("one document");
        assert_eq!(*document.versions.borrow(), ["<p>two"]);
        document.show();
        viewer.draw();
        assert!(viewer.types_into_document());
    });
}

#[test]
fn a_running_document_follows_the_theme() {
    with_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        let document = viewer.run();
        for (scheme, dark) in [(ColorScheme::Light, false), (ColorScheme::Dark, true)] {
            viewer.window.update(|_, cx| {
                viewer.view.update(cx, |view, cx| {
                    view.appearance.scheme = scheme;
                    view.sync_web_looks(cx);
                })
            });
            assert_eq!(document.look.get().dark, dark);
        }
    });
}

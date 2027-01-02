//! Running documents in a window, in an engine that only notes what it is told.
mod changes;
mod commands;
mod comparisons;
mod files;
use super::super::{Shown, RENDER_LIMIT, REREAD};
use super::{Stage, LIMIT, LONG_SETTLED, SETTLED};
use crate::web_view::{
    fake::{hold_next, is_reserved, Document},
    FIRST_PAINT,
};
use crate::workspace::{
    chrome::view_tests::{click, with_view},
    command_tests::{inputs, modded, model, no_floats, press, setup, side_by_side},
    Command, WorkerCommand, Workspace,
};
use gpui_kit::{Entity, VisualTestContext};
use splitty_client_core::appearance::{test_support::settings_snapshot_for_html, ColorScheme};
use splitty_client_core::native_workspace::{FileTab, HtmlAsset, ViewerContent, ViewerUpdate};
use std::rc::Rc;
use tokio::sync::mpsc;

/// A service's map of the files it was asked for.
fn map(json: &[u8]) -> HtmlAsset {
    HtmlAsset::Map(json.into())
}

/// The viewer pane `p1`, to the right of the terminal `p0`.
struct Viewer<'a> {
    window: &'a mut VisualTestContext,
    view: Entity<Workspace>,
    sent: mpsc::Receiver<WorkerCommand>,
    /// The settings that the service has told of.
    settings: u64,
    verify_inline: bool,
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
    fixture(path, false, run);
}

/// The running-document tests have an existing folder grant and a server
/// that verifies the file. Trust tests exercise those steps explicitly.
fn with_trusted_viewer(path: &str, run: impl FnOnce(&mut Viewer)) {
    fixture(path, true, run);
}

fn fixture(path: &str, verify_inline: bool, run: impl FnOnce(&mut Viewer)) {
    with_view(|window, view| {
        let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
        let source = model.lifecycle_token();
        model
            .source_mut(source.source_id())
            .unwrap()
            .apply_snapshot(source.connection_id(), &screen(3, path))
            .unwrap();
        if verify_inline {
            model.ui_test_reviews(source.source_id());
        }
        let sent = setup(window, &view, model);
        if verify_inline {
            window.update(|_, cx| {
                view.update(cx, |v, _| {
                    let source = v.selected_model().unwrap().source_token();
                    v.html_trust.trust_test_folder(source, "/srv");
                })
            });
        }
        let mut viewer = Viewer {
            window,
            view,
            sent,
            settings: 0,
            verify_inline,
        };
        run(&mut viewer);
        // The next pane of the same test finds no engine of this one.
        let Viewer { window, view, .. } = viewer;
        window.update(|_, cx| view.update(cx, |view, _| view.viewers.clear()));
    });
}

impl Viewer<'_> {
    fn draw(&mut self) {
        for _ in 0..3 {
            self.window.update(|window, cx| {
                self.view
                    .update(cx, |view, cx| view.sync_running(window, cx));
                window.draw(cx).clear(cx)
            });
            self.window.run_until_parked();
        }
    }

    /// The service tells whether HTML files run by themselves.
    fn runs_html(&mut self, runs: bool) {
        self.settings += 1;
        let settings = self.settings;
        self.window.update(|window, cx| {
            self.view.update(cx, |view, cx| {
                let owner = view.local_model().unwrap().connection_id();
                let told = settings_snapshot_for_html(owner, settings, runs);
                view.settings
                    .update(cx, |view, cx| view.set_snapshot(told, window, cx));
            })
        });
        self.draw();
    }

    /// The service has announced this and no more.
    fn announce(&mut self, capabilities: &[&str]) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, cx| {
                let source = view.selected_model().unwrap().source_token().source_id();
                let model = view.model.as_mut().unwrap();
                model.ui_test_capabilities(source, capabilities);
                cx.notify();
            })
        });
    }

    /// Chooses an entry of the menu behind `selector`, the first being 1.
    fn choose(&mut self, selector: &'static str, entry: usize) {
        self.click(selector);
        for _ in 0..entry {
            self.window.simulate_keystrokes("down");
        }
        self.window.simulate_keystrokes("enter");
        self.draw();
    }

    /// Has the pane show another file.
    fn change_source(&mut self, revision: u64, path: &str) {
        self.change_screen(screen(revision, path));
    }

    fn change_screen(&mut self, screen: serde_json::Value) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, cx| {
                let source = view.selected_model().unwrap().source_token();
                let model = view.model.as_mut().unwrap();
                model
                    .source_mut(source.source_id())
                    .unwrap()
                    .apply_snapshot(source.connection_id(), &screen)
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

    /// A new version arrives, and the next read finds the file as it is.
    fn changes(&mut self, version: &str, text: &str) {
        self.arrive(version, text);
        self.rests(SETTLED);
    }

    /// As if nobody had written on the file for this long, as a read finds that
    /// is sent now.
    fn rests(&mut self, time: std::time::Duration) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, cx| {
                let entry = view.viewers.values_mut().next().unwrap();
                let now = cx.background_executor().now();
                entry.last_read = Some(now);
                if let Some(running) = &mut entry.running {
                    let since = now.checked_sub(time);
                    running.unshown = running.unshown.and(since);
                    if let Some(next) = &mut running.next {
                        next.since = since.unwrap();
                    }
                }
            })
        });
        self.read(ViewerContent::Unchanged);
    }

    /// The service answers a read of the pane's file.
    fn read(&mut self, content: ViewerContent) {
        self.read_of("p1", content);
    }

    fn read_of(&mut self, pane: &str, content: ViewerContent) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, cx| {
                view.sync_viewers(cx);
                let source = view.selected_model().unwrap().source_token();
                let verify =
                    self.verify_inline && matches!(content, ViewerContent::Document { .. });
                view.viewer_update(
                    ViewerUpdate {
                        source,
                        pane: pane.into(),
                        picture: 0,
                        content,
                    },
                    cx,
                );
                if verify {
                    let key = view.selected_model().unwrap().pane_key(pane);
                    let entry = view.viewers.get_mut(&key).unwrap();
                    if let Some(request) =
                        entry.asset_request(&view.html_trust, false, cx.background_executor().now())
                    {
                        entry.accept_assets(&request, false, Ok(map(b"{}")), cx);
                    }
                }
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

    /// Whether the pane reads its file again sooner than usual.
    fn reads_soon(&mut self) -> bool {
        self.window.update(|_, cx| {
            let entry = self.view.read(cx).viewers.values().next().unwrap();
            entry.rereads_at() != entry.last_read.map(|at| at + REREAD)
        })
    }

    /// Whether the rendering, or the source, is what the user sees.
    fn is_rendered(&mut self) -> bool {
        self.window.update(|_, cx| {
            let view = self.view.read(cx);
            let entry = view.viewers.values().next().expect("a viewer pane");
            !matches!(entry.stage(cx), Stage::Shown(_))
        })
    }

    /// The document that runs, once it shows something.
    fn shown(&mut self) -> Rc<Document> {
        let document = Document::all().pop().expect("a document runs");
        document.show();
        self.draw();
        document
    }

    /// Runs the document until it shows something.
    fn run(&mut self) -> Rc<Document> {
        self.click("viewer-run");
        self.shown()
    }
}

/// The Screen with this in the record of the viewer pane.
fn screen_with(revision: u64, path: &str, more: serde_json::Value) -> serde_json::Value {
    let mut screen = screen(revision, path);
    let viewer = &mut screen["screen"]["panes"]["p1"]["viewer"];
    let viewer = viewer.as_object_mut().unwrap();
    viewer.extend(more.as_object().unwrap().clone());
    screen
}

fn review(id: &str) -> serde_json::Value {
    serde_json::json!({"reviewWait": {"id": id, "title": "claude"}})
}

/// viewer-panes, Running A Document (A report of an agent, Switched off);
/// settings, Before a window knows the setting.
#[test]
fn a_document_runs_by_itself_behind_its_rendering() {
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        assert!(Document::all().is_empty(), "the setting is not known yet");
        viewer.runs_html(true);
        assert_eq!(*Document::all()[0].versions.borrow(), ["<p>one"]);
        // No sign and nothing empty in between.
        assert!(viewer.is_rendered() && !viewer.is_shown("web-view-wait"));
        assert!(viewer.types_into_terminal());
        // Loaded is not painted yet.
        Document::all()[0].load();
        viewer.draw();
        assert!(viewer.is_rendered());
        viewer.shown();
        assert!(!viewer.is_rendered());
        assert!(viewer.types_into_terminal() && !viewer.types_into_document());
        viewer.press_modded("shift-right");
        assert!(viewer.types_into_document());

        // The user ends it, and it stays so.
        viewer.click("viewer-run");
        viewer.changes("2", "<p>two");
        assert!(Document::all().is_empty() && viewer.is_rendered());
        viewer.run();

        // One that the user has run outlasts the setting, the others do not.
        viewer.runs_html(false);
        assert_eq!(Document::all().len(), 1);
        viewer.change_source(4, "/srv/other.html");
        viewer.arrive("1", "<p>other");
        assert!(Document::all().is_empty());
        viewer.runs_html(true);
        assert_eq!(Document::all().len(), 1);
        viewer.shown();
        viewer.runs_html(false);
        assert!(Document::all().is_empty() && viewer.is_rendered());
        assert!(viewer.goes_to_terminal_and_back());
        viewer.runs_html(true);
        assert_eq!(Document::all().len(), 1);
    });
}

#[test]
fn a_document_without_anything_to_see_is_shown_in_the_end() {
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.runs_html(true);
        viewer.arrive("1", "<script></script>");
        Document::all()[0].load();
        viewer.draw();
        assert!(viewer.is_rendered());
        viewer.window.executor().advance_clock(FIRST_PAINT);
        viewer.draw();
        assert!(!viewer.is_rendered());
    });
}

/// The pane that gets the keyboard hands it on once there is something to have
/// it.
#[test]
fn a_document_that_starts_by_itself_gets_the_keyboard_of_its_pane_only() {
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.press_modded("shift-right");
        let start = hold_next();
        viewer.runs_html(true);
        viewer.arrive("1", "<p>one");
        assert!(!viewer.types_into_terminal() && !viewer.types_into_document());
        drop(start);
        viewer.draw();
        assert!(!viewer.types_into_document());
        viewer.shown();
        assert!(viewer.types_into_document());
    });
}

/// viewer-panes, Running A Document: a document that nobody has asked for fails
/// unseen, and one that has been shown says that it has ended.
#[test]
fn a_document_that_cannot_start_by_itself_stays_rendered() {
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.runs_html(true);
        viewer.arrive("1", "<p>one");
        Document::all()[0].stop("There is no engine.");
        viewer.draw();
        assert!(viewer.is_rendered() && !viewer.is_shown("viewer-run-again"));
        assert!(Document::all().is_empty() && viewer.is_shown("viewer-run"));
        // The user hears why.
        viewer.click("viewer-run");
        Document::all()[0].stop("There is no engine.");
        viewer.draw();
        assert!(viewer.is_shown("viewer-run-again"));
    });
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.runs_html(true);
        viewer.arrive("1", "<p>one");
        viewer.shown().stop("It has ended.");
        viewer.draw();
        assert!(viewer.is_shown("viewer-run-again"));
    });
}

/// viewer-panes, Running A Document (Comments and back).
#[test]
fn comments_show_the_rendering_and_the_document_waits_behind_it() {
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.runs_html(true);
        viewer.arrive("1", "<p>one");
        viewer.shown();
        viewer.press_modded("shift-right");
        for way_back in ["viewer-run", "viewer-notes-toggle"] {
            viewer.click("viewer-notes-toggle");
            assert!(viewer.is_rendered() && !viewer.types_into_document());
            assert!(viewer.goes_to_terminal_and_back());
            assert_eq!(Document::all().len(), 1, "it keeps its state");
            viewer.click(way_back);
            assert!(!viewer.is_rendered(), "{way_back}");
            assert!(viewer.types_into_document(), "{way_back}");
        }
        // Whoever types in the terminal goes on with that.
        viewer.press_modded("shift-left");
        for _ in 0..2 {
            viewer.click("viewer-notes-toggle");
            assert!(viewer.types_into_terminal());
        }
        viewer.press_modded("shift-right");
        // Whoever opens the comments before it is there has it wait as well.
        viewer.click("viewer-run");
        viewer.click("viewer-run");
        viewer.click("viewer-notes-toggle");
        viewer.shown();
        assert!(viewer.is_rendered());
    });
}

/// viewer-panes, Running A Document (A review, A document with open
/// annotations).
#[test]
fn a_document_that_is_to_be_commented_on_starts_rendered() {
    let note = |status: &str| {
        serde_json::json!({"annotations": [{
            "id": "ann-0123456789abcdef", "number": 1, "kind": "comment",
            "body": "Why?", "status": status,
        }]})
    };
    for (more, runs) in [
        (review("wait-1"), false),
        (note("open"), false),
        (note("resolved"), true),
    ] {
        with_trusted_viewer("/srv/page.html", |viewer| {
            viewer.runs_html(true);
            viewer.change_screen(screen_with(4, "/srv/page.html", more));
            viewer.arrive("1", "<p>one");
            assert_eq!(Document::all().len(), usize::from(runs));
            // Nothing changes under the reader once the reason is gone.
            viewer.change_source(5, "/srv/page.html");
            assert_eq!(Document::all().len(), usize::from(runs));
            if !runs {
                viewer.run();
                assert!(!viewer.is_rendered());
            }
        });
    }
    // Nor does it start under somebody who writes a comment or reads its
    // source, and only the source gives way to it later.
    for (reads, back, runs) in [
        ("viewer-notes-toggle", "viewer-notes-toggle", false),
        ("viewer-mode-source", "viewer-mode-document", true),
    ] {
        with_trusted_viewer("/srv/page.html", |viewer| {
            viewer.runs_html(false);
            viewer.arrive("1", "<p>one");
            viewer.click(reads);
            viewer.runs_html(true);
            assert!(Document::all().is_empty(), "{reads}");
            viewer.click(back);
            assert_eq!(Document::all().len(), usize::from(runs), "{reads}");
        });
    }
    // A review that begins while the comments are open keeps its cover.
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.runs_html(true);
        viewer.arrive("1", "<p>one");
        viewer.shown();
        viewer.click("viewer-notes-toggle");
        viewer.change_screen(screen_with(4, "/srv/page.html", review("wait-1")));
        viewer.click("viewer-notes-toggle");
        assert!(viewer.is_rendered());
        viewer.click("viewer-run");
        assert!(!viewer.is_rendered());
    });
    // One that runs already makes room for each review once.
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.runs_html(true);
        viewer.arrive("1", "<p>one");
        viewer.shown();
        for (revision, id) in [(4, "wait-1"), (6, "wait-2")] {
            viewer.change_screen(screen_with(revision, "/srv/page.html", review(id)));
            assert!(viewer.is_rendered() && Document::all().len() == 1);
            // The comments do not lead away from it.
            viewer.click("viewer-notes-toggle");
            viewer.click("viewer-notes-toggle");
            assert!(viewer.is_rendered());
            viewer.click("viewer-run");
            let again = screen_with(revision + 1, "/srv/page.html", review(id));
            viewer.change_screen(again);
            assert!(!viewer.is_rendered(), "{id}");
        }
    });
}

/// viewer-panes, Running A Document (A file that is written in steps).
#[test]
fn a_document_shows_whole_versions_only() {
    let whole = |text: &str| format!("<html>{text}</html>\n");
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", &whole("one"));
        let document = viewer.run();
        let versions = || document.versions.borrow().len();
        assert!(!viewer.reads_soon(), "nothing is written");

        // Its end is missing, so it takes a while even if nothing happens.
        viewer.arrive("2", "<html>tw");
        viewer.rests(SETTLED);
        assert!(!viewer.reads_soon());
        // A write that cuts a read short leaves everything as it is.
        viewer.read(ViewerContent::Failed {
            code: "changed".into(),
            error: String::new(),
        });
        assert!(!viewer.is_rendered() && versions() == 1);
        viewer.arrive("3", &whole("two"));
        assert!(versions() == 1 && viewer.reads_soon());
        // A read that began too early tells nothing, however late its answer.
        viewer.rests(SETTLED / 2);
        assert_eq!(versions(), 1);
        viewer.rests(SETTLED);
        assert_eq!(document.versions.borrow().last(), Some(&whole("two")));

        // One that never gets its end shows as it is in the end.
        let let_pass = |viewer: &mut Viewer| {
            viewer.window.update(|_, cx| {
                viewer.view.update(cx, |view, cx| {
                    let entry = view.viewers.values_mut().next().unwrap();
                    let next = entry.running.as_mut().unwrap().next.as_mut().unwrap();
                    let before = cx
                        .background_executor()
                        .now()
                        .checked_sub(LONG_SETTLED)
                        .unwrap();
                    (next.first, next.since) = (before, before);
                })
            })
        };
        viewer.arrive("4", "<html>three");
        let_pass(viewer);
        viewer.arrive("5", "<html>three and");
        assert_eq!(versions(), 2, "it is still written");
        viewer.rests(LONG_SETTLED);
        assert_eq!(versions(), 3);

        // Whole ones that follow each other show from time to time.
        viewer.arrive("6", &whole("four"));
        viewer.arrive("7", &whole("five"));
        assert_eq!(versions(), 3);
        let_pass(viewer);
        viewer.arrive("8", &whole("six"));
        assert_eq!(document.versions.borrow().last(), Some(&whole("six")));

        // What it was before is no new version.
        viewer.arrive("9", &whole("seven"));
        viewer.changes("10", &whole("six"));
        assert_eq!(versions(), 4);
    });
}

/// viewer-panes, Running A Document (A file that is filled later): what nobody
/// can show is neither shown nor the end of the document.
#[test]
fn a_file_that_is_filled_later_runs_by_itself() {
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.runs_html(true);
        viewer.arrive("1", "<p>one");
        let document = viewer.shown();
        viewer.arrive("2", "\0\0\0");
        assert!(viewer.reads_soon() && !viewer.is_rendered());
        viewer.changes("3", "<p>three");
        assert_eq!(*document.versions.borrow(), ["<p>one", "<p>three"]);
        // It ends when that has come to rest, and the next one starts.
        viewer.arrive("4", "\0\0\0");
        viewer.rests(SETTLED);
        assert!(Document::all().is_empty());
        viewer.arrive("5", "<p>five");
        assert_eq!(*viewer.shown().versions.borrow(), ["<p>five"]);
    });
}

/// viewer-panes, Running A Document (Another file in the pane): bytes run only
/// under the name that they were read for.
#[test]
fn a_document_never_runs_under_the_name_of_another_file() {
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.runs_html(true);
        viewer.arrive("1", "<p>one");
        viewer.shown();
        viewer.click("viewer-run");
        viewer.change_source(4, "/srv/next.html");
        assert!(Document::all().is_empty());
        viewer.arrive("2", "<p>next");
        assert_eq!(*viewer.shown().versions.borrow(), ["<p>next"]);

        // Nor does an answer that comes after its record has gone on.
        viewer.window.update(|_, cx| {
            viewer.view.update(cx, |view, cx| {
                view.viewers.values_mut().next().unwrap().last_read = None;
                view.sync_viewers(cx);
            })
        });
        viewer.change_source(5, "/srv/last.html");
        assert!(Document::all().is_empty());
        viewer.window.update(|_, cx| {
            viewer.view.update(cx, |view, cx| {
                let source = view.selected_model().unwrap().source_token();
                let content = ViewerContent::Document {
                    version: "3".into(),
                    bytes: b"<p>late".to_vec().into(),
                };
                let update = ViewerUpdate {
                    source,
                    pane: "p1".into(),
                    picture: 0,
                    content,
                };
                view.viewer_update(update, cx)
            })
        });
        viewer.draw();
        assert!(Document::all().is_empty());
        viewer.arrive("4", "<p>last");
        assert_eq!(*viewer.shown().versions.borrow(), ["<p>last"]);
    });
}

/// settings, HTML Files That Run By Themselves (Confirmed and not read yet, The
/// confirmation is lost).
#[test]
fn a_document_stays_off_from_the_click_on() {
    with_trusted_viewer("/srv/page.html", |viewer| {
        for is_saved in [true, false] {
            viewer.runs_html(true);
            viewer.arrive("1", "<p>one");
            viewer.shown();
            viewer.window.update(|window, cx| {
                let settings = viewer.view.read(cx).settings.clone();
                settings.update(cx, |view, cx| view.ui_test_stops_html(is_saved, window, cx));
            });
            viewer.draw();
            assert!(Document::all().is_empty(), "{is_saved}");
            if !is_saved {
                viewer.window.update(|_, cx| {
                    let settings = viewer.view.read(cx).settings.clone();
                    settings.update(cx, |view, cx| view.ui_test_reconciled(cx));
                });
                viewer.draw();
                assert!(Document::all().is_empty(), "its answer is still to come");
            }
            viewer.runs_html(false);
            assert!(Document::all().is_empty(), "{is_saved}");
        }
    });
}

/// viewer-panes, Running A Document (Out of sight, One document too many).
#[test]
fn only_documents_in_sight_start_and_the_longest_hidden_makes_room() {
    let panes: Vec<_> = (0..=LIMIT + 1).map(|index| format!("v{index}")).collect();
    let show = |viewer: &mut Viewer, pane: &str| {
        viewer.window.update(|window, cx| {
            viewer
                .view
                .update(cx, |view, cx| view.select(pane, window, cx))
        });
        viewer.draw();
    };
    let runs = |viewer: &mut Viewer, pane: &str| {
        viewer.window.update(|_, cx| {
            let view = viewer.view.read(cx);
            let mut viewers = view.viewers.iter();
            viewers.any(|(key, entry)| key.pane_id() == pane && entry.running.is_some())
        })
    };
    with_trusted_viewer("/srv/page.html", |viewer| {
        let mut records = serde_json::json!({"p0":{"id":"p0","sessionId":"s0"}});
        for pane in &panes {
            records[pane] = serde_json::json!({"id":pane,"role":"viewer","viewer":{
                "source":{"kind":"file","path":format!("/srv/{pane}.html")},
                "originPaneId":"p0","revision":1
            }});
        }
        viewer.change_screen(serde_json::json!({"type":"mux.screen_snapshot","screen":{
            "id":"work","revision":4,"floating":no_floats(),"panes":records,
            "root":{"type":"split","id":"root","axis":"horizontal","sizes":[1,1],
                "children":[
                    {"type":"slot","id":"left","paneIds":["p0"]},
                    {"type":"slot","id":"right","paneIds":panes,"activePaneId":"v0"},
                ]},
            "sessions":{"s0":{"id":"s0","status":"running"}}
        }}));
        viewer.runs_html(true);
        for (index, pane) in panes.iter().enumerate().take(LIMIT) {
            show(viewer, pane);
            viewer.read_of(
                pane,
                ViewerContent::Document {
                    version: "1".into(),
                    bytes: b"<p>one".to_vec().into(),
                },
            );
            assert_eq!(Document::all().len(), index + 1);
        }
        // Nobody but the user ends one that the user has run.
        show(viewer, "v0");
        viewer.click("viewer-run");
        viewer.click("viewer-run");
        assert_eq!(Document::all().len(), LIMIT);
        let next = |viewer: &mut Viewer, pane: &str| {
            show(viewer, pane);
            viewer.read_of(
                pane,
                ViewerContent::Document {
                    version: "1".into(),
                    bytes: b"<p>one".to_vec().into(),
                },
            );
            assert!(runs(viewer, pane) && runs(viewer, "v0"));
        };
        next(viewer, &panes[LIMIT]);
        assert_eq!(
            Document::all().len(),
            LIMIT + 1,
            "the user's does not count"
        );
        // The first one has started before the others, and is seen after them.
        show(viewer, "v1");
        next(viewer, &panes[LIMIT + 1]);
        assert_eq!(Document::all().len(), LIMIT + 1);
        assert!(runs(viewer, "v1") && !runs(viewer, "v2") && runs(viewer, "v3"));
        // It starts again when it is in sight again, but not behind comments.
        show(viewer, "v4");
        viewer.click("viewer-notes-toggle");
        for pane in ["v5", "v6", "v7", &panes[LIMIT], "v1", &panes[LIMIT + 1]] {
            show(viewer, pane);
        }
        show(viewer, "v2");
        assert!(runs(viewer, "v2") && !runs(viewer, "v3") && runs(viewer, "v4"));
        show(viewer, "v3");
        assert!(runs(viewer, "v3") && !runs(viewer, "v4"));
        show(viewer, "v4");
        viewer.click("viewer-notes-toggle");
        assert!(!runs(viewer, "v4"));

        // Nothing starts while the window shows something else.
        viewer.window.update(|_, cx| {
            viewer.view.update(cx, |view, _| {
                view.destination = crate::workspace::Destination::Settings;
                view.viewers.values_mut().for_each(|entry| {
                    entry.running = None;
                    entry.choice.decided = None;
                });
            })
        });
        viewer.draw();
        assert!(Document::all().is_empty());
    });
}

#[test]
fn the_title_of_an_html_document_is_no_text_of_it() {
    let shown = |text: &str| {
        let mut shown = String::new();
        with_trusted_viewer("/srv/page.html", |viewer| {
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
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        assert!(Document::all().is_empty(), "a document starts inert");

        let document = viewer.run();
        viewer.changes("2", "<p>two");
        assert_eq!(*document.versions.borrow(), ["<p>one", "<p>two"]);

        // The source in its place leaves it running.
        viewer.click("viewer-mode-source");
        assert!(!viewer.types_into_document());
        viewer.click("viewer-mode-document");
        assert!(viewer.types_into_document() && Document::all().len() == 1);

        viewer.click("viewer-run");
        assert!(Document::all().is_empty());
    });
}

#[test]
fn a_document_too_large_to_render_still_runs() {
    with_trusted_viewer("/srv/chart.html", |viewer| {
        let text = "<!-- a library -->\n".repeat(RENDER_LIMIT / 16);
        viewer.arrive("1", &text);
        assert!(
            !viewer.is_shown("viewer-mode-source"),
            "its source is all there is"
        );
        assert_eq!(*viewer.run().versions.borrow(), [text]);
        // While it runs there is a way to its source and back.
        viewer.click("viewer-mode-source");
        assert!(!viewer.types_into_document());
        viewer.click("viewer-mode-document");
        assert!(viewer.types_into_document());
    });
}

#[test]
fn another_document_in_the_pane_starts_inert() {
    with_trusted_viewer("/srv/page.html", |viewer| {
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
    with_trusted_viewer("/srv/page.html", |viewer| {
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
        viewer.click("viewer-mode-source");
        Document::all()[0].show();
        viewer.draw();
        assert!(!viewer.types_into_document());
        viewer.click("viewer-mode-document");
        assert!(viewer.types_into_document());
        viewer.press_modded("shift-left");

        // So does the pane's bar.
        for button in ["viewer-mode-source", "viewer-mode-document", "viewer-run"] {
            viewer.click(button);
            assert!(viewer.types_into_terminal(), "{button}");
        }
    });
}

#[test]
fn the_keyboard_comes_back_with_the_document() {
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        let document = viewer.run();
        // Its source, or a file that is gone, in its place.
        viewer.click("viewer-mode-source");
        assert!(!viewer.types_into_document() && viewer.goes_to_terminal_and_back());
        viewer.click("viewer-mode-document");
        assert!(viewer.types_into_document());
        viewer.read_missing();
        assert!(!viewer.is_shown("viewer-mode-source"));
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
    with_trusted_viewer("/srv/page.html", |viewer| {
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
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<p>one");
        let document = viewer.run();
        viewer.read_missing();
        assert!(viewer.reads_again());
        viewer.read_missing();
        assert!(viewer.reads_again());
        viewer.changes("2", "<p>two");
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
    with_trusted_viewer("/srv/page.html", |viewer| {
        viewer.arrive("1", "<html>one</html>");
        viewer.run().stop("It has ended.");
        viewer.draw();
        assert!(Document::all().is_empty());
        assert!(!viewer.types_into_terminal() && !viewer.types_into_document());

        // Its file has changed meanwhile, and there is nothing to wait for.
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
    with_trusted_viewer("/srv/page.html", |viewer| {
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

#[test]
fn find_and_location_follow_the_focused_file() {
    with_viewer("/srv/a.txt", |v| {
        v.arrive("1", "Alpha\nTwo alpha\n");
        assert_eq!(inputs(&v.press("ctrl-f")), vec![vec![6]]);
        v.press_modded("shift-right");
        let primary = v.window.update(|_, cx| {
            if cx.platform_info().is_mac() {
                "cmd"
            } else {
                "ctrl"
            }
        });
        v.press(&format!("{primary}-f"));
        assert!(v.is_shown("file-find"));
        v.press("a l p h a");
        let current = |v: &mut Viewer| v.window.update(|_, cx| v.view.read(cx).find_fixture());
        assert_eq!(current(v), Some((0, 2)));
        v.press("enter");
        assert_eq!(current(v), Some((1, 2)));
        v.read(ViewerContent::Unchanged);
        assert_eq!(current(v), Some((1, 2)));
        v.press("enter");
        assert_eq!(current(v), Some((0, 2)));
        v.press("shift-enter");
        assert_eq!(current(v), Some((1, 2)));
        v.press("escape");
        assert!(!v.is_shown("file-find"));
        v.press(&format!("{primary}-l"));
        v.press("b");
        assert!(!v
            .press("escape")
            .iter()
            .any(|cmd| matches!(cmd.kind(), Command::OpenFile { .. })));
        v.press(&format!("{primary}-l"));
        v.press("b");
        let sent = v.press("enter");
        assert!(sent.iter().any(|cmd|matches!(cmd.kind(),Command::OpenFile{path,pane,..} if path=="/srv/b" && pane=="p1")));
    });
}

#[test]
fn find_returns_the_keyboard_to_a_running_document() {
    with_trusted_viewer("/srv/page.html", |v| {
        v.runs_html(true);
        v.arrive("1", "<p>Text");
        v.shown();
        v.press_modded("shift-right");
        let key = v.window.update(|_, cx| {
            if cx.platform_info().is_mac() {
                "cmd-f"
            } else {
                "ctrl-f"
            }
        });
        v.press(key);
        assert!(v.is_shown("file-find"));
        assert!(!v.types_into_document());
        v.press("escape");
        assert!(v.types_into_document());
    });
}

#[test]
fn the_location_of_a_remote_file_stays_on_its_host() {
    with_view(|window, view| {
        use splitty_client_core::workspace::{WindowId, WindowWorkspace};
        let mut model = WindowWorkspace::new(uuid::Uuid::new_v4());
        let (screen, terminal) = model.ui_test_remote_viewer_fixture("vm1").unwrap();
        model.select(model.lifecycle_token(), &screen).unwrap();
        model
            .source_mut(screen.source_id())
            .unwrap()
            .select_tab("v1");
        let mut sent = setup(window, &view, model.projection(WindowId::FIRST).unwrap());
        window.update(|window, cx| {
            window.activate_window();
            view.update(cx, |workspace, cx| {
                workspace.notification_window_visible = true;
                workspace.sync_viewers(cx);
                let model = workspace.selected_model().unwrap();
                assert_eq!(model.source_token(), terminal.source_token());
                assert_eq!(model.focused_pane(), Some("v1"));
            });
            window.draw(cx).clear(cx);
        });
        let location = window.update(|_, cx| {
            if cx.platform_info().is_mac() {
                "cmd-l"
            } else {
                "ctrl-l"
            }
        });
        press(window, &mut sent, location);
        window.update(|window, cx| assert!(view.read(cx).field_focused(window, cx)));
        window.simulate_input("sibling.txt");
        let sent = press(window, &mut sent, "enter");
        let opened=sent.iter().find(|cmd|matches!(cmd.kind(),Command::OpenFile{path,pane,..} if path=="/srv/sibling.txt" && pane=="v1")).expect("open the sibling");
        assert_eq!(opened.source_token(), Some(terminal.source_token()));
    });
}

#[test]
fn a_player_waits_for_play_seeks_and_stops_with_its_tab() {
    use splitty_client_core::Document as Chunk;
    use std::{cell::Cell, sync::Arc};
    with_trusted_viewer("/srv/demo.mp4", |v| {
        v.runs_html(false);
        let size = 800 * 1024 * 1024;
        v.read(ViewerContent::Media {
            offset: 0,
            size,
            chunk: Arc::new(Chunk::ui_test_chunk("f-v1", b"")),
        });
        let doc = Document::all().pop().expect("player");
        let page = doc.versions.borrow()[0].clone();
        assert!(page.contains("<video") && !page.contains("autoplay") && !page.contains("base64,"));
        let player = doc.player.borrow().clone().unwrap();
        assert!(
            !std::iter::from_fn(|| v.sent.try_recv().ok()).any(|c| matches!(
            c.kind(),Command::ReadViewer{media:Some(pos),..} if pos.range_bytes!=Some(0)))
        );
        for code in ["busy", "not_sent"] {
            v.read(ViewerContent::Failed {
                code: code.into(),
                error: String::new(),
            });
            assert!(
                Document::all().iter().any(|d| Rc::ptr_eq(d, &doc)),
                "{code} during polling closed the player"
            );
        }
        let done = Rc::new(Cell::new(false));
        let received = done.clone();
        player.serve("bytes=500000000-500000002", move |response| {
            assert_eq!(response.status, 206);
            assert_eq!(response.body, b"abc");
            received.set(true);
        });
        v.draw();
        let range = next_range(v);
        assert_eq!(range.version.as_deref(), Some("f-v1"));
        assert_eq!((range.offset, range.range_bytes), (500000000, Some(3)));
        range.reply.unwrap().try_send(Err("busy".into())).unwrap();
        v.draw();
        v.window
            .executor()
            .advance_clock(std::time::Duration::from_millis(200));
        v.draw();
        let retry = next_range(v);
        assert_eq!(retry.offset, range.offset);
        assert_eq!(retry.version, range.version);
        retry
            .reply
            .unwrap()
            .try_send(Ok((size, Chunk::ui_test_chunk("f-v1", b"abc"))))
            .unwrap();
        v.draw();
        assert!(done.get());
        drop(doc);
        v.window.update(|window, cx| {
            v.view.update(cx, |view, cx| {
                view.destination = crate::workspace::Destination::Settings;
                view.sync_running(window, cx);
                assert!(view.viewers.values().all(|e| e.running.is_none()));
            })
        });
        player.serve("bytes=0-1", |response| assert_eq!(response.status, 503));
        v.draw();
        assert!(
            !std::iter::from_fn(|| v.sent.try_recv().ok()).any(|c| matches!(
            c.kind(),Command::ReadViewer{media:Some(pos),..} if pos.reply.is_some()))
        );
    });
}

fn next_range(v: &mut Viewer<'_>) -> splitty_client_core::document::MediaPosition {
    std::iter::from_fn(|| v.sent.try_recv().ok())
        .find_map(|command| match command.kind() {
            Command::ReadViewer {
                media: Some(pos), ..
            } if pos.reply.is_some() => Some(pos.as_ref().clone()),
            _ => None,
        })
        .expect("a range request")
}

#[test]
fn text_clipboard_copies_dragged_rows_and_the_entire_virtual_document() {
    use gpui_kit::{point, px, Modifiers, MouseButton};
    with_viewer("/srv/notes.txt", |v| {
        let source = format!("one\tα\n\nmore\n{}", "off screen\n".repeat(200));
        v.arrive("1", &source);
        v.draw();
        // The drag itself should move the keyboard from the adjacent terminal.
        let primary = v.window.update(|_, cx| {
            if cx.platform_info().is_mac() {
                "cmd"
            } else {
                "ctrl"
            }
        });
        let copy = format!("{primary}-c");
        let start = v.window.debug_bounds("source-text-0").unwrap().origin + point(px(7.), px(7.));
        let end = v.window.debug_bounds("source-text-2").unwrap().origin + point(px(62.), px(7.));
        v.window
            .simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        v.draw();
        let bounds = v.window.debug_bounds("source-text-2").unwrap();
        assert!(bounds.contains(&end), "{end:?} outside {bounds:?}");
        v.window
            .simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
        v.window
            .simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        v.draw();
        v.window.update(|window, cx| {
            let workspace = v.view.read(cx);
            assert_eq!(
                workspace.selected_model().unwrap().focused_pane(),
                Some("p1"),
                "{start:?} .. {end:?}"
            );
            assert!(workspace.focus.is_focused(window));
        });
        assert!(inputs(&v.press(&copy)).is_empty());
        assert_eq!(
            v.window
                .read_from_clipboard()
                .and_then(|i| i.text())
                .as_deref(),
            Some("one\tα\n\nmore")
        );
        v.press(&format!("{primary}-a"));
        v.press(&copy);
        assert_eq!(
            v.window.read_from_clipboard().unwrap().text().unwrap(),
            source
        );
        v.arrive("2", "replacement");
        v.press(&copy);
        assert_eq!(
            v.window.read_from_clipboard().unwrap().text().unwrap(),
            source
        );
        v.press(&format!("{primary}-l"));
        v.press(&copy);
        assert_eq!(
            v.window.read_from_clipboard().unwrap().text().unwrap(),
            "/srv/notes.txt"
        );
    });
}

#[test]
fn leaving_file_find_returns_typing_to_the_adjacent_terminal() {
    with_viewer("/srv/a.txt", |v| {
        v.arrive("1", "Alpha");
        v.press_modded("shift-right");
        let find = v.window.update(|_, cx| {
            if cx.platform_info().is_mac() {
                "cmd-f"
            } else {
                "ctrl-f"
            }
        });
        v.press(find);
        v.press("a");
        v.press_modded("shift-left");
        v.window.update(|window, cx| {
            let view = v.view.read(cx);
            assert_eq!(view.selected_model().unwrap().focused_pane(), Some("p0"));
            assert!(!view.field_focused(window, cx));
        });
        assert_eq!(inputs(&v.press("b")), vec![b"b".to_vec()]);
    });
}

#[test]
fn retrying_an_unrenderable_pdf_finishes_and_reports_the_error_again() {
    with_viewer("/srv/a.pdf", |v| {
        v.arrive("1", "%PDF-1.4\nbroken");
        v.window.update(|_, cx| {
            v.view.update(cx, |workspace, cx| {
                let key = workspace.viewers.keys().next().unwrap().clone();
                assert!(workspace.viewers[&key].failure.is_some());
                workspace.viewer_read_again(&key, cx);
                assert!(workspace.viewers[&key].failure.is_none());
            })
        });
        v.draw();
        v.window.update(|_, cx| {
            let workspace = v.view.read(cx);
            let failure = workspace
                .viewers
                .values()
                .next()
                .unwrap()
                .failure
                .as_deref();
            assert!(failure.is_some_and(|error| error.contains("PDF")));
        });
    });
}

#[test]
fn a_large_recording_names_both_host_limits() {
    with_viewer("/srv/demo.mp4", |v| {
        v.read(ViewerContent::Failed {
            code: "too_large".into(),
            error: String::new(),
        });
        v.window.update(|_, cx| {
            let workspace = v.view.read(cx);
            let error = workspace
                .viewers
                .values()
                .next()
                .unwrap()
                .failure
                .as_deref()
                .unwrap();
            assert!(error.contains("96 MiB") && error.contains("8 MiB"));
        });
    });
}

#[test]
fn images_require_permission_and_revocation_drops_late_answers() {
    with_viewer("/reports/pages/view.html", |viewer| {
        let html = "<p>Report</p><img src='../photo.png'>";
        viewer.window.update(|_, cx| {
            viewer.view.update(cx, |v, _| {
                let id = v.local_model().unwrap().source_token().source_id();
                v.model.as_mut().unwrap().ui_test_reviews(id);
            })
        });
        viewer.runs_html(false);
        viewer.arrive("1", html);
        let asked = |viewer: &mut Viewer<'_>| {
            std::iter::from_fn(|| viewer.sent.try_recv().ok()).find_map(|command| {
                match command.kind() {
                    Command::ReadViewer { html_assets, .. } => html_assets.as_deref().cloned(),
                    _ => None,
                }
            })
        };
        assert!(asked(viewer).is_none());
        viewer.click("html-trust");
        viewer.click("html-parent");
        viewer.rests(SETTLED);
        viewer.click("html-folder");
        let request = asked(viewer).expect("a supplemental read");
        assert_eq!(request.root, "/reports");
        assert_eq!(request.sources, ["../photo.png"]);
        let png="iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        let answer = ViewerContent::HtmlAssets {
            request,
            result: Ok(map(&serde_json::to_vec(
                &serde_json::json!({"../photo.png":png}),
            )
            .unwrap())),
        };
        viewer.read(answer.clone());
        viewer.window.update(|_, cx| {
            let pane = viewer.view.read(cx).viewers.values().next().unwrap();
            assert_eq!(pane.text.as_deref(), Some(html));
            assert!(pane.assets.files["photo.png"].image().is_some());
        });
        let document = viewer.run();
        assert_eq!(*document.versions.borrow(), [html]);
        let given = document.html.borrow().clone().unwrap();
        assert_eq!(&*given.path, "pages/view.html");
        assert!(given.files.contains_key("photo.png"));
        viewer.click("html-trust");
        viewer.click("html-revoke");
        viewer.read(answer);
        viewer.window.update(|_, cx| {
            let pane = viewer.view.read(cx).viewers.values().next().unwrap();
            assert!(pane.assets.files.is_empty());
            assert!(pane.running.is_none());
        });
        viewer.click("html-trust");
        // Answer any normal file poll that was sent during the first round.
        viewer.rests(SETTLED);
        viewer.click("html-file");
        let late = asked(viewer).expect("file read");
        assert_eq!(late.root, "/reports/pages");
        viewer.click("html-trust");
        viewer.click("html-revoke");
        viewer.read(ViewerContent::HtmlAssets {
            request: late,
            result: Ok(map(br#"{"../photo.png":"iVBORw0KGgo="}"#)),
        });
        viewer.window.update(|_, cx| {
            assert!(viewer
                .view
                .read(cx)
                .viewers
                .values()
                .next()
                .unwrap()
                .assets
                .files
                .is_empty())
        });
    });
}

impl Viewer<'_> {
    fn enable_html_verification(&mut self) {
        self.window.update(|_, cx| {
            self.view.update(cx, |v, _| {
                let id = v.selected_model().unwrap().source_token().source_id();
                v.model.as_mut().unwrap().ui_test_reviews(id);
            })
        });
    }

    fn supplement(&mut self) -> Option<splitty_client_core::document::HtmlAssets> {
        self.window
            .update(|_, cx| self.view.update(cx, |v, cx| v.sync_viewers(cx)));
        std::iter::from_fn(|| self.sent.try_recv().ok()).find_map(|command| match command.kind() {
            Command::ReadViewer { html_assets, .. } => html_assets.as_deref().cloned(),
            _ => None,
        })
    }

    fn verified(
        &mut self,
        request: splitty_client_core::document::HtmlAssets,
        data: serde_json::Value,
    ) {
        self.read(ViewerContent::HtmlAssets {
            request,
            result: Ok(map(&serde_json::to_vec(&data).unwrap())),
        });
    }
}

#[test]
fn automatic_start_needs_current_trust_even_for_inline_scripts() {
    with_viewer("/reports/view.html", |v| {
        v.runs_html(true);
        v.arrive("1", "<script>alert(1)</script>");
        // An older host has no way to verify a document.
        assert!(!v.is_shown("html-trust") && !v.is_shown("viewer-run"));
        assert!(Document::all().is_empty());
        v.enable_html_verification();
        v.draw();
        assert!(v.is_shown("html-trust") && !v.is_shown("viewer-run"));
        assert!(v.supplement().is_none());
        v.click("html-trust");
        v.click("html-file");
        let request = v.supplement().expect("verify inline document");
        assert!(request.sources.is_empty());
        assert_eq!(request.document_version, "1");
        assert!(!v.is_shown("viewer-run") && Document::all().is_empty());
        v.verified(request.clone(), serde_json::json!({}));
        assert_eq!(Document::all().len(), 1);
        v.click("html-trust");
        v.click("html-revoke");
        v.verified(request, serde_json::json!({}));
        assert!(Document::all().is_empty() && !v.is_shown("viewer-run"));
        v.click("html-trust");
        v.click("html-file");
        let old = v.supplement().unwrap();
        v.change_source(4, "/reports/other.html");
        v.arrive("2", "<script>two()</script>");
        v.verified(old, serde_json::json!({}));
        assert!(v.supplement().is_none() && Document::all().is_empty());
    });
}

#[test]
fn trusted_scripts_wait_for_stylesheet_resources_and_keep_the_original_source() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    with_viewer("/reports/view.htm", |v| {
        v.enable_html_verification();
        v.runs_html(true);
        let html = "<link rel='stylesheet' href='styles/main.css'><script src='lib.js'></script><img src='gone.png'>";
        v.arrive("1", html);
        assert!(v.supplement().is_none());
        v.click("html-trust");
        v.click("html-folder");
        let first = v.supplement().unwrap();
        assert_eq!(first.sources, ["styles/main.css", "lib.js", "gone.png"]);
        let css = "@font-face{src:url(../fonts/main.woff2)}";
        let mut data = serde_json::json!({"styles/main.css":STANDARD.encode(css),"lib.js":STANDARD.encode("run()")});
        v.verified(first, data.clone());
        assert!(Document::all().is_empty());
        let next = v.supplement().unwrap();
        assert_eq!(next.sources[3], "styles/../fonts/main.woff2");
        data["styles/../fonts/main.woff2"] = serde_json::json!(STANDARD.encode("wOF2face"));
        v.verified(next, data);
        let document = v.shown();
        let versions = document.versions.borrow();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0], html);
        let given = document.html.borrow().clone().unwrap();
        let files = given.files.iter();
        let files: Vec<_> = files
            .map(|(path, file)| (path.as_str(), file.bytes()))
            .collect();
        assert_eq!(
            files,
            [
                ("fonts/main.woff2", &b"wOF2face"[..]),
                ("lib.js", b"run()"),
                ("styles/main.css", css.as_bytes())
            ]
        );
        v.window.update(|_, cx| {
            let pane = v.view.read(cx).viewers.values().next().unwrap();
            assert_eq!(pane.text.as_deref(), Some(html));
        });
        v.change_source(4, "/reports/sub/other.html");
        v.arrive("2", "<script>two()</script>");
        let sub = v.supplement().unwrap();
        assert_eq!(sub.root, "/reports");
        v.verified(sub, serde_json::json!({}));
        v.click("html-trust");
        v.click("html-revoke");
        assert!(Document::all().is_empty());
        v.change_source(5, "/reports/view.htm");
        v.arrive("3", html);
        assert!(v.supplement().is_none() && Document::all().is_empty());
    });
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn one_file(version: &str, bytes: &[u8]) -> HtmlAsset {
    HtmlAsset::File(splitty_client_core::Document::ui_test_chunk(version, bytes).into())
}

/// A service that reads each file by itself.
struct Host {
    /// By the path that the document names: the version and the content.
    files: std::collections::HashMap<&'static str, (&'static str, Vec<u8>)>,
    /// What it was asked for, with the version that the window had.
    asked: Vec<(String, Option<String>)>,
}

impl Host {
    fn new(files: &[(&'static str, &'static str, &[u8])]) -> Self {
        let files = files.iter();
        Self {
            files: files
                .map(|(name, version, bytes)| (*name, (*version, bytes.to_vec())))
                .collect(),
            asked: Vec::new(),
        }
    }

    /// Answers until the window asks for nothing more.
    fn serve(&mut self, v: &mut Viewer<'_>) {
        self.asked.clear();
        while let Some((request, known)) = v.asks_for_files() {
            let Some(file) = &request.file else {
                assert!(request.sources.is_empty());
                v.verified(request, serde_json::json!({}));
                continue;
            };
            self.asked.push((file.source.clone(), known.clone()));
            let result = match self.files.get(file.source.as_str()) {
                None => Err("not_found".into()),
                Some((_, bytes)) if bytes.len() as u64 > file.max_bytes => Err("too_large".into()),
                Some((version, _)) if known.as_deref() == Some(*version) => {
                    Ok(HtmlAsset::Unchanged)
                }
                Some((version, bytes)) => Ok(one_file(version, bytes)),
            };
            v.read(ViewerContent::HtmlAssets { request, result });
        }
    }
}

impl Viewer<'_> {
    fn trusts_folder_of_newer_host(&mut self) {
        self.enable_html_verification();
        self.window.update(|_, cx| {
            self.view.update(cx, |v, _| {
                let source = v.selected_model().unwrap().source_token();
                v.model
                    .as_mut()
                    .unwrap()
                    .ui_test_html_files(source.source_id());
                v.html_trust.trust_test_folder(source, "/reports");
            })
        });
    }

    fn asks_for_files(
        &mut self,
    ) -> Option<(splitty_client_core::document::HtmlAssets, Option<String>)> {
        self.window
            .update(|_, cx| self.view.update(cx, |v, cx| v.sync_viewers(cx)));
        std::iter::from_fn(|| self.sent.try_recv().ok()).find_map(|command| match command.kind() {
            Command::ReadViewer {
                html_assets: Some(request),
                if_version,
                ..
            } => Some((request.as_ref().clone(), if_version.clone())),
            _ => None,
        })
    }
}

#[test]
fn a_report_gets_all_its_screenshots_and_keeps_them_when_it_is_edited() {
    with_viewer("/reports/day/view.html", |v| {
        v.trusts_folder_of_newer_host();
        v.runs_html(true);
        let names: Vec<&'static str> = (0..13)
            .map(|i| &*format!("../shots/{i}.png").leak())
            .collect();
        let mut image = PNG.to_vec();
        image.resize(600 * 1024, 0);
        let files: Vec<_> = names.iter().map(|name| (*name, "f-1", &*image)).collect();
        let mut host = Host::new(&files);
        let page = |title: &str| {
            let images = names.iter().map(|name| format!("<img src='{name}'>"));
            format!("<h1>{title}</h1>{}</html>", images.collect::<String>())
        };
        v.arrive("1", &page("One"));
        host.serve(v);
        assert_eq!(host.asked.len(), 13);
        let document = v.shown();
        assert_eq!(*document.versions.borrow(), [page("One")]);
        let given = document.html.borrow().clone().unwrap();
        assert_eq!(&*given.path, "day/view.html");
        assert_eq!(given.files.len(), 13);
        assert_eq!(given.files["shots/12.png"].bytes(), image);
        // Another text and one other image.
        host.files.insert(names[3], ("f-2", PNG.to_vec()));
        v.arrive("2", &page("Two"));
        host.serve(v);
        assert!(host
            .asked
            .iter()
            .all(|(_, known)| known.as_deref() == Some("f-1")));
        v.rests(SETTLED);
        assert_eq!(*document.versions.borrow(), [page("One"), page("Two")]);
        let given = document.html.borrow().clone().unwrap();
        assert_eq!(given.files.len(), 13);
        assert_eq!(given.files["shots/3.png"].bytes(), PNG);
        // The same text with another image is another version as well.
        host.files.insert(names[4], ("f-2", PNG.to_vec()));
        v.arrive("3", &page("Two"));
        host.serve(v);
        v.rests(SETTLED);
        let given = document.html.borrow().clone().unwrap();
        assert_eq!(given.files["shots/4.png"].bytes(), PNG);
        // Nothing of it outlasts the grant.
        v.click("html-trust");
        v.click("html-revoke");
        assert!(Document::all().is_empty());
        v.click("html-trust");
        v.click("html-folder");
        host.serve(v);
        assert!(host.asked.iter().all(|(_, known)| known.is_none()));
    });
}

#[test]
fn a_page_runs_without_the_files_that_are_missing_and_names_them() {
    with_viewer("/reports/view.html", |v| {
        v.trusts_folder_of_newer_host();
        v.runs_html(true);
        let mut large = PNG.to_vec();
        large.resize(9 * 1024 * 1024, 0);
        let mut host = Host::new(&[
            ("main.css", "f-1", b"p{background:url(art/dot.png)}"),
            ("art/dot.png", "f-1", PNG),
            ("large.png", "f-1", &large),
            ("wrong.png", "f-1", b"<svg>"),
        ]);
        v.arrive(
            "1",
            "<link rel=stylesheet href=main.css><img src=gone.png><img src=large.png>
             <img src=wrong.png><img src=chart.svg><img src=../up.png>",
        );
        host.serve(v);
        let document = v.shown();
        let given = document.html.borrow().clone().unwrap();
        let files: Vec<_> = given.files.keys().map(String::as_str).collect();
        assert_eq!(files, ["art/dot.png", "main.css"]);
        v.window.update(|_, cx| {
            let pane = v.view.read(cx).viewers.values().next().unwrap();
            assert_eq!(
                pane.assets.missing(),
                [
                    ("chart.svg", "this kind of file is not loaded"),
                    ("../up.png", "outside the trusted folder"),
                    ("gone.png", "not found"),
                    ("large.png", "larger than 8 MiB"),
                    ("wrong.png", "its content does not match its name"),
                ]
            );
        });
        v.click("html-trust");
        assert!(v.is_shown("html-missing"));
    });
}

#[test]
fn a_busy_service_is_asked_again_and_a_late_file_changes_nothing() {
    with_viewer("/reports/view.html", |v| {
        v.trusts_folder_of_newer_host();
        v.runs_html(true);
        v.arrive("1", "<img src=a.png>");
        let (document, _) = v.asks_for_files().unwrap();
        v.verified(document, serde_json::json!({}));
        let later = |v: &mut Viewer<'_>| {
            v.window.update(|_, cx| {
                v.view.update(cx, |view, _| {
                    let entry = view.viewers.values_mut().next().unwrap();
                    entry.last_read = entry.last_read.and_then(|at| at.checked_sub(REREAD));
                })
            });
        };
        for _ in 0..3 {
            let (request, _) = v.asks_for_files().expect("the file once more");
            assert!(request.file.is_some() && Document::all().is_empty());
            v.read(ViewerContent::HtmlAssets {
                request,
                result: Err("busy".into()),
            });
            later(v);
        }
        // It runs without the file in the end.
        assert_eq!(Document::all().len(), 1);
        v.arrive("2", "<img src=b.png>");
        let (document, _) = v.asks_for_files().unwrap();
        v.verified(document, serde_json::json!({}));
        let (request, _) = v.asks_for_files().unwrap();
        v.click("html-trust");
        assert!(!request.ticket.is_given_up());
        v.click("html-revoke");
        // A transfer that has begun asks for no further chunk.
        assert!(request.ticket.is_given_up());
        v.read(ViewerContent::HtmlAssets {
            request,
            result: Ok(one_file("f-1", PNG)),
        });
        assert!(Document::all().is_empty() && v.asks_for_files().is_none());
    });
}

#[test]
fn failed_verification_never_enables_manual_start() {
    with_viewer("/reports/view.html", |v| {
        v.enable_html_verification();
        v.runs_html(false);
        v.arrive("1", "<script>run()</script>");
        v.click("html-trust");
        v.click("html-file");
        let request = v.supplement().unwrap();
        v.read(ViewerContent::HtmlAssets {
            request,
            result: Err("unreadable".into()),
        });
        assert!(!v.is_shown("viewer-run") && Document::all().is_empty());
        v.window.update(|window, cx| {
            v.view.update(cx, |view, cx| {
                let key = view.viewers.keys().next().unwrap().clone();
                assert!(!view.run(&key, true, window, cx));
            })
        });
    });
}

#[test]
fn a_rewrite_during_verification_requests_new_html_and_keeps_manual_start() {
    with_viewer("/reports/view.html", |v| {
        v.enable_html_verification();
        v.runs_html(false);
        v.arrive("1", "<p>one");
        v.click("html-trust");
        v.click("html-file");
        let first = v.supplement().unwrap();
        v.verified(first, serde_json::json!({}));
        let running = v.run();
        v.arrive("2", "<p>two");
        let second = v.supplement().unwrap();
        assert_eq!(second.document_version, "2");
        v.read(ViewerContent::HtmlAssets {
            request: second,
            result: Err("changed".into()),
        });
        v.window
            .update(|_, cx| v.view.update(cx, |v, cx| v.sync_viewers(cx)));
        assert!(
            std::iter::from_fn(|| v.sent.try_recv().ok()).any(|command| matches!(
                command.kind(),
                Command::ReadViewer {
                    html_assets: None,
                    if_version: None,
                    ..
                }
            ))
        );
        v.arrive("3", "<p>three");
        let third = v.supplement().unwrap();
        assert_eq!(third.document_version, "3");
        v.verified(third, serde_json::json!({}));
        v.rests(SETTLED);
        assert_eq!(*running.versions.borrow(), ["<p>one", "<p>three"]);
    });
}

#[test]
fn revoke_stays_available_during_a_rewrite_or_read_error() {
    for missing in [true, false] {
        with_trusted_viewer("/srv/page.html", |v| {
            v.arrive("1", "<script>run()</script>");
            v.run();
            v.click("html-trust");
            if missing {
                v.read_missing();
            } else {
                v.arrive("2", "\0\0");
            }
            assert_eq!(Document::all().len(), 1);
            assert!(v.is_shown("html-trust") && v.is_shown("html-revoke"));
            v.click("html-revoke");
            assert!(Document::all().is_empty());
            v.arrive("3", "<script>late()</script>");
            assert!(!v.is_shown("viewer-run") && Document::all().is_empty());
        });
    }
}

fn folder_read(viewer: &mut Viewer<'_>) -> splitty_client_core::document::FolderRead {
    folder_request(viewer).0
}

fn folder_request(
    viewer: &mut Viewer<'_>,
) -> (splitty_client_core::document::FolderRead, Option<String>) {
    std::iter::from_fn(|| viewer.sent.try_recv().ok())
        .find_map(|command| {
            if let Command::ReadViewer {
                browse: Some(read),
                if_version,
                ..
            } = command.kind()
            {
                Some((read.clone(), if_version.clone()))
            } else {
                None
            }
        })
        .expect("a folder read")
}

fn open_folder(viewer: &mut Viewer<'_>) {
    viewer.read(ViewerContent::Failed {
        code: "not_a_file".into(),
        error: String::new(),
    });
    let initial = folder_read(viewer);
    assert_eq!(initial.target.path().as_deref(), Some("/srv"));
    listed(viewer, initial, &["src", ".env", "a.md", "b.html"]);
    assert!(viewer.is_shown("folder-row-src"));
    assert!(!viewer.is_shown("folder-row-.env"));
}

fn listed(
    viewer: &mut Viewer<'_>,
    read: splitty_client_core::document::FolderRead,
    names: &[&str],
) {
    listed_with_size(viewer, read, names, 21);
}

fn listed_with_size(
    viewer: &mut Viewer<'_>,
    read: splitty_client_core::document::FolderRead,
    names: &[&str],
    size: u64,
) {
    use splitty_client_core::document::folders::{Entry, Kind, Listing};
    use splitty_client_core::native_workspace::FolderData;
    assert!(read.target.name.is_none());
    let entries = names
        .iter()
        .map(|&name| Entry {
            name: name.into(),
            kind: if name == "src" {
                Kind::Folder
            } else {
                Kind::File
            },
            size,
            link: false,
        })
        .collect();
    viewer.read(ViewerContent::Folder {
        id: read.id,
        result: Ok(FolderData::Listing(
            Listing {
                entries,
                incomplete: false,
                home: None,
            }
            .into(),
        )),
    });
}

fn preview_file(v: &mut Viewer<'_>, bytes: &[u8]) {
    use splitty_client_core::{document::Document, native_workspace::FolderData};
    v.click("folder-row-b.html");
    let file = folder_read(v);
    v.read(ViewerContent::Folder {
        id: file.id,
        result: Ok(FolderData::Preview(
            Document::ui_test_chunk("f-test", bytes).into(),
        )),
    });
    assert!(v.is_shown("viewer-save-copy"));
}

#[test]
fn folder_navigation_keeps_the_original_file_separate_from_a_namesake() {
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        preview_file(v, b"notes");
        v.click("folder-row-src");
        let next = folder_read(v);
        assert_eq!(next.target.directory, "/srv/src");
        assert!(v.is_shown("folder-preview"));
        for key in ["enter", "right"] {
            assert!(!v
                .press(key)
                .iter()
                .any(|cmd| matches!(cmd.kind(), Command::OpenFile { .. })));
        }
        listed(v, next, &["b.html"]);
        assert!(!v
            .press("right")
            .iter()
            .any(|cmd| matches!(cmd.kind(), Command::OpenFile { .. })));
        assert!(v.is_shown("viewer-save-copy"));
        v.click("folder-terminal");
        assert!(std::iter::from_fn(|| v.sent.try_recv().ok())
            .any(|command| matches!(command.kind(),
            Command::TabInFolder { directory, .. } if directory == "/srv/src")));
        v.click("folder-open");
        assert!(std::iter::from_fn(|| v.sent.try_recv().ok())
            .any(|command| matches!(command.kind(),
            Command::OpenFile { tab: FileTab::Beside, path, .. } if path == "/srv/b.html")));
        v.click("folder-row-b.html");
        assert_eq!(
            folder_read(v).target.path().as_deref(),
            Some("/srv/src/b.html")
        );
        assert!(!v.is_shown("viewer-save-copy"));
    });
}

#[test]
fn folder_media_is_metadata_only_until_play_and_stays_bound_to_the_original_file() {
    use splitty_client_core::native_workspace::FolderData;
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        v.click("folder-refresh");
        let list = folder_read(v);
        listed(v, list, &["src", "clip.wav"]);
        v.click("folder-row-clip.wav");
        let id = std::iter::from_fn(|| v.sent.try_recv().ok())
            .find_map(|command| match command.kind() {
                Command::ReadViewer {
                    browse: Some(b),
                    media: Some(pos),
                    ..
                } => {
                    assert_eq!(pos.range_bytes, Some(0));
                    assert!(pos.reply.is_none());
                    Some(b.id)
                }
                _ => None,
            })
            .unwrap();
        v.read(ViewerContent::Folder {
            id,
            result: Ok(FolderData::Recording {
                size: 9000,
                version: "f-1".into(),
            }),
        });
        let doc = Document::all().pop().expect("audio player");
        assert!(doc.versions.borrow()[0].contains("<audio"));
        let player = doc.player.borrow().clone().unwrap();
        doc.show();
        v.draw();
        v.click("folder-refresh");
        let list = folder_read(v);
        listed(v, list, &["src", "clip.wav"]);
        let (check, version) = folder_request(v);
        assert_eq!(version.as_deref(), Some("f-1"));
        v.read(ViewerContent::Folder {
            id: check.id,
            result: Ok(FolderData::Unchanged),
        });
        assert!(
            Document::all().iter().any(|d| Rc::ptr_eq(d, &doc)),
            "refresh closed the unchanged recording"
        );
        v.click("folder-row-src");
        let next = folder_read(v);
        listed(v, next, &["other"]);
        player.serve("bytes=8-9", |reply| assert_eq!(reply.status, 503));
        v.draw();
        let pending = std::iter::from_fn(|| v.sent.try_recv().ok())
            .find_map(|command| match command.kind() {
                Command::ReadViewer {
                    media: Some(p),
                    browse: Some(read),
                    ..
                } => {
                    assert_eq!(read.target.path().as_deref(), Some("/srv/clip.wav"));
                    p.reply.clone()
                }
                _ => None,
            })
            .unwrap();
        v.click("folder-row-other");
        let _ = folder_read(v);
        pending
            .try_send(Ok((
                9000,
                splitty_client_core::Document::ui_test_chunk("f-1", b"hi"),
            )))
            .unwrap();
        v.draw();
        assert!(Document::all().is_empty());
    })
}

#[test]
fn folder_refresh_updates_the_size_of_a_large_download() {
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        let dir = tempfile::tempdir().unwrap();
        for mb in [12, 14] {
            v.click("folder-refresh");
            let list = folder_read(v);
            listed_with_size(v, list, &["backup.zip"], mb * 1024 * 1024);
            if mb == 12 {
                v.click("folder-row-backup.zip");
            }
            let file = folder_read(v);
            v.read(ViewerContent::Folder {
                id: file.id,
                result: Err("too_large".into()),
            });
        }
        v.click("viewer-download");
        v.window
            .simulate_new_path_selection(|_| Some(dir.path().join("backup.zip")));
        v.draw();
        let first = next_range(v);
        assert!(first.download);
        assert_eq!(first.size, 14 * 1024 * 1024);
        v.click("viewer-cancel-download");
    });
}

#[test]
fn folder_download_requires_a_destination_and_publishes_only_a_complete_version() {
    use splitty_client_core::{native_workspace::FolderData, Document as Chunk};
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        v.click("folder-refresh");
        let list = folder_read(v);
        listed(v, list, &["clip.mp4"]);
        v.click("folder-row-clip.mp4");
        let id = folder_read(v).id;
        let size = 1024 * 1024 + 3;
        v.read(ViewerContent::Folder {
            id,
            result: Ok(FolderData::Recording {
                size,
                version: "f-1".into(),
            }),
        });
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("clip.mp4");
        v.click("viewer-download");
        assert!(v.window.did_prompt_for_new_path());
        assert!(!std::iter::from_fn(||v.sent.try_recv().ok()).any(|command|matches!(command.kind(),Command::ReadViewer {media:Some(part),..} if part.download)));
        v.window.simulate_new_path_selection(|_| None);
        v.draw();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        let chunk = vec![42; 1024 * 1024];
        for action in ["cancel", "changed", "success", "exists"] {
            v.click("viewer-download");
            v.window.simulate_new_path_selection(|_| Some(dest.clone()));
            v.draw();
            let first = next_range(v);
            assert!(first.download && first.offset == 0);
            first
                .reply
                .unwrap()
                .try_send(Ok((size, Chunk::ui_test_chunk("f-1", &chunk))))
                .unwrap();
            v.draw();
            assert!(v.is_shown("viewer-cancel-download"));
            let second = next_range(v);
            assert_eq!(second.offset, 1024 * 1024);
            assert_eq!(second.version.as_deref(), Some("f-1"));
            if action == "cancel" {
                v.click("viewer-cancel-download");
            } else {
                let version = if action == "changed" { "f-2" } else { "f-1" };
                let tail = if action == "exists" { b"bad" } else { b"end" };
                second
                    .reply
                    .unwrap()
                    .try_send(Ok((size, Chunk::ui_test_chunk(version, tail))))
                    .unwrap();
            }
            v.draw();
            if action == "success" || action == "exists" {
                let data = std::fs::read(&dest).unwrap();
                assert_eq!(&data[chunk.len()..], b"end");
                assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
            } else {
                assert!(!dest.exists());
                assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
            }
        }
    })
}

#[test]
fn folder_refresh_keeps_the_last_copy_after_deletion() {
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        preview_file(v, b"rescue\r\n");
        v.click("folder-refresh");
        let listing = folder_read(v);
        assert!(v.is_shown("viewer-save-copy"));
        listed(v, listing, &["a.md"]);
        let check = folder_read(v);
        assert_eq!(check.target.path().as_deref(), Some("/srv/b.html"));
        v.read(ViewerContent::Folder {
            id: check.id,
            result: Err("not_found".into()),
        });
        assert!(v.is_shown("folder-stale"));
        v.click("viewer-save-copy");
        let local = tempfile::tempdir().unwrap();
        let copy = local.path().join("rescue.html");
        v.window.simulate_new_path_selection(|_| Some(copy.clone()));
        v.draw();
        assert_eq!(std::fs::read(copy).unwrap(), b"rescue\r\n");
        v.click("folder-refresh");
        let listing = folder_read(v);
        listed(v, listing, &["b.html"]);
        let restored = folder_read(v);
        v.read(ViewerContent::Folder {
            id: restored.id,
            result: Ok(splitty_client_core::native_workspace::FolderData::Unchanged),
        });
        assert!(!v.is_shown("folder-stale") && v.is_shown("viewer-save-copy"));
        v.press("escape");
        assert!(!v.is_shown("folder-preview"));
    });
}

#[test]
fn folder_refresh_preserves_position_and_selection_and_replaces_changed_bytes() {
    use splitty_client_core::{document::Document, native_workspace::FolderData};
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        let text = "read here\n".repeat(300);
        preview_file(v, text.as_bytes());
        let primary = v.window.update(|_, cx| {
            if cx.platform_info().is_mac() {
                "cmd"
            } else {
                "ctrl"
            }
        });
        v.press(&format!("{primary}-a"));
        let scroll = v.window.update(|_, cx| {
            v.view
                .read(cx)
                .viewers
                .values()
                .next()
                .unwrap()
                .scroll
                .clone()
        });
        scroll.scroll_to_item(122, gpui_kit::ScrollStrategy::Center);
        v.draw();
        let row = v
            .window
            .debug_bounds("source-text-122")
            .expect("scrolled to the chosen line");
        assert!(!v.is_shown("source-text-0"));
        v.click("folder-refresh");
        let (listing, version) = folder_request(v);
        assert!(version.is_none());
        listed(v, listing, &["src", "added", "a.md", "b.html"]);
        let (check, version) = folder_request(v);
        assert_eq!(version.as_deref(), Some("f-test"));
        v.read(ViewerContent::Folder {
            id: check.id,
            result: Ok(FolderData::Unchanged),
        });
        assert_eq!(v.window.debug_bounds("source-text-122"), Some(row));
        v.press(&format!("{primary}-c"));
        assert_eq!(
            v.window
                .read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some(text.as_str())
        );
        v.window.simulate_keystrokes("f5");
        v.draw();
        let listing = folder_read(v);
        listed(v, listing, &["b.html"]);
        let check = folder_read(v);
        v.read(ViewerContent::Folder {
            id: check.id,
            result: Ok(FolderData::Preview(
                Document::ui_test_chunk("f-updated", b"second revision").into(),
            )),
        });
        v.window.update(|_, cx| {
            let item = v.view.read(cx).viewers.values().next().unwrap();
            assert_eq!(item.original.as_deref(), Some(&b"second revision"[..]));
            assert!(!item.html && item.running.is_none());
        });
    });
}

fn enter_location(v: &mut Viewer<'_>, keys: &str) -> splitty_client_core::document::FolderRead {
    let location = v.window.update(|_, cx| {
        if cx.platform_info().is_mac() {
            "cmd-l"
        } else {
            "ctrl-l"
        }
    });
    v.press(location);
    v.window.simulate_keystrokes(keys);
    v.draw();
    folder_read(v)
}

#[test]
fn folder_location_restores_an_interrupted_listing() {
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        v.click("folder-row-src");
        let interrupted = folder_read(v);
        let probe = enter_location(v, "a enter");
        assert_eq!(probe.target.directory, "/srv/src/a");
        v.read(ViewerContent::Folder {
            id: probe.id,
            result: Err("not_a_file".into()),
        });
        let retry = folder_read(v);
        assert_ne!(retry.id, interrupted.id);
        assert_eq!(retry.target.directory, "/srv/src");
        listed(v, interrupted, &["late"]);
        listed(v, retry, &["a"]);
        assert!(v.is_shown("folder-row-a") && !v.is_shown("folder-row-late"));
    });
}

#[test]
fn folder_location_filter_and_history_preserve_the_preview_until_escape() {
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        preview_file(v, b"notes");
        v.click("folder-filter");
        v.window.simulate_keystrokes("s r c");
        v.draw();
        assert!(!v.is_shown("folder-row-b.html") && v.is_shown("viewer-save-copy"));
        v.press("escape");
        let next = enter_location(v, "s r c enter");
        assert_eq!(next.target.directory, "/srv/src");
        listed(v, next, &["b.html"]);
        assert!(v.is_shown("viewer-save-copy"));
        v.click("folder-refresh");
        let listing = folder_read(v);
        listed(v, listing, &["b.html"]);
        let check = folder_read(v);
        assert_eq!(check.target.path().as_deref(), Some("/srv/b.html"));
        v.click("folder-back");
        let first = folder_read(v);
        assert_eq!(first.target.directory, "/srv");
        v.click("folder-close");
        v.read(ViewerContent::Folder {
            id: check.id,
            result: Err("not_found".into()),
        });
        listed(v, first, &["b.html"]);
        assert!(v.is_shown("folder-row-b.html"));
        assert!(!v.is_shown("folder-preview") && !v.is_shown("viewer-save-copy"));
    });
}

#[test]
fn folder_preview_and_list_share_a_narrow_pane() {
    use gpui_kit::{px, size};
    with_trusted_viewer("/srv", |v| {
        v.window.simulate_resize(size(px(750.), px(700.)));
        v.draw();
        open_folder(v);
        preview_file(v, b"notes");
        assert!(v.is_shown("folder-switch"));
        let missing = enter_location(v, "x enter");
        v.read(ViewerContent::Folder {
            id: missing.id,
            result: Err("not_found".into()),
        });
        assert!(v.is_shown("folder-row-src"));
        v.click("folder-row-src");
        let list = folder_read(v);
        listed(v, list, &["a.md"]);
        assert!(v.is_shown("folder-row-a.md"));
        v.click("folder-switch");
        assert!(v.is_shown("viewer-save-copy"));
        v.press("escape");
        assert!(v.is_shown("folder-row-a.md") && !v.is_shown("folder-switch"));
    });
}

#[test]
fn folder_preview_stays_inert_ignores_late_reads_and_opens_only_on_request() {
    use splitty_client_core::{document::Document, native_workspace::FolderData};
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        v.click("folder-hidden");
        assert!(v.is_shown("folder-row-.env"));
        v.click("folder-row-a.md");
        let first = folder_read(v);
        v.click("folder-row-b.html");
        let second = folder_read(v);
        assert!(v.is_shown("folder-preview"));
        assert_ne!(first.id, second.id);
        let preview = |id, bytes: &[u8]| ViewerContent::Folder {
            id,
            result: Ok(FolderData::Preview(
                Document::ui_test_chunk("f-test", bytes).into(),
            )),
        };
        v.read(preview(first.id, b"late"));
        assert!(!v.is_shown("viewer-save-copy"));
        v.read(preview(second.id, b"<script>unsafe()</script>"));
        assert!(v.is_shown("viewer-save-copy"));
        v.window.update(|_, cx| {
            let item = v.view.read(cx).viewers.values().next().unwrap();
            assert!(item.running.is_none() && !item.html);
            assert_eq!(item.name.as_deref(), Some("/srv/b.html"));
        });
        assert!(!v.reads_again());
        v.click("viewer-save-copy");
        assert!(v.window.did_prompt_for_new_path());
        v.click("folder-open");
        assert!(std::iter::from_fn(|| v.sent.try_recv().ok()).any(|command| matches!(command.kind(),
            Command::OpenFile { tab: FileTab::Beside, path, pane, .. } if path == "/srv/b.html" && pane == "p1")));
        v.click("folder-close");
        assert!(!v.is_shown("folder-preview"));
        let local = tempfile::tempdir().unwrap();
        let copy = local.path().join("copy.html");
        v.window.simulate_new_path_selection(|_| Some(copy.clone()));
        v.draw();
        assert_eq!(std::fs::read(copy).unwrap(), b"<script>unsafe()</script>");
        v.click("folder-terminal");
        assert!(std::iter::from_fn(|| v.sent.try_recv().ok())
            .any(|command| matches!(command.kind(),
            Command::TabInFolder { directory, pane, .. } if directory == "/srv" && pane == "p1")));
    });
}

#[test]
fn folder_history_and_filtered_names_are_local_to_the_view() {
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        v.click("folder-filter");
        v.window.simulate_keystrokes("s r c");
        v.draw();
        assert!(!v.is_shown("folder-row-a.md"));
        v.click("folder-row-src");
        assert_eq!(folder_read(v).target.directory, "/srv/src");
        assert!(
            v.goes_to_terminal_and_back(),
            "pane focus keys must leave history alone"
        );
        v.window.simulate_keystrokes("alt-left");
        v.draw();
        assert_eq!(folder_read(v).target.directory, "/srv");
        v.window.simulate_keystrokes("alt-right");
        v.draw();
        assert_eq!(folder_read(v).target.directory, "/srv/src");
        v.click("folder-back");
        assert_eq!(folder_read(v).target.directory, "/srv");
        v.click("folder-forward");
        assert_eq!(folder_read(v).target.directory, "/srv/src");
        v.click("folder-up");
        assert_eq!(folder_read(v).target.directory, "/srv");
    });
}

#[test]
fn a_special_file_is_probed_as_a_folder_once_per_revision() {
    with_trusted_viewer("/srv", |v| {
        let special = || ViewerContent::Failed {
            code: "not_a_file".into(),
            error: String::new(),
        };
        v.read(special());
        let probe = folder_read(v);
        v.read(ViewerContent::Folder {
            id: probe.id,
            result: Err("not_a_file".into()),
        });
        assert!(v.reads_again());
        v.read(special());
        assert!(!v.is_shown("folder-view"));
        v.change_source(4, "/srv");
        v.read(special());
        assert_eq!(folder_read(v).target.directory, "/srv");
    });
}

#[test]
fn a_busy_preview_only_retries_the_current_selection_once() {
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        let after_wait = |v: &mut Viewer<'_>| {
            v.window.executor().advance_clock(REREAD);
            v.window
                .update(|_, cx| v.view.update(cx, |view, cx| view.sync_viewers(cx)));
        };
        let busy = |id| ViewerContent::Folder {
            id,
            result: Err("busy".into()),
        };
        v.click("folder-row-a.md");
        let first = folder_read(v);
        v.read(busy(first.id));
        v.click("folder-row-b.html");
        let second = folder_read(v);
        v.read(busy(second.id));
        after_wait(v);
        let retry = folder_read(v);
        assert_ne!(retry.id, second.id);
        assert_eq!(retry.target, second.target);
        v.read(busy(retry.id));
        after_wait(v);
        assert!(
            !std::iter::from_fn(|| v.sent.try_recv().ok()).any(|command| matches!(
                command.kind(),
                Command::ReadViewer {
                    browse: Some(_),
                    ..
                }
            ))
        );
    });
}

#[test]
fn old_service_keeps_the_ordinary_file_error() {
    with_viewer("/srv", |v| {
        v.read(ViewerContent::Failed {
            code: "not_a_file".into(),
            error: String::new(),
        });
        assert!(!v.is_shown("folder-view"));
        assert!(
            !std::iter::from_fn(|| v.sent.try_recv().ok()).any(|command| matches!(
                command.kind(),
                Command::ReadViewer {
                    browse: Some(_),
                    ..
                }
            ))
        );
    });
}

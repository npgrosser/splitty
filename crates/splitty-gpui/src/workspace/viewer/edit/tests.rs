//! A file that is edited in its pane, against a service that has one file.
use super::*;
use crate::workspace::{
    chrome::view_tests::{click, with_view},
    command_tests::{model, no_floats, setup, side_by_side},
};
use core::prelude::v1::test;
use gpui_kit::VisualTestContext;
use splitty_client_core::document::folders::{Entry, Kind as ItemKind, Listing};
use splitty_client_core::native_workspace::FolderData;
use splitty_client_core::workspace::{CloseAssessment, CloseImpact};
use tokio::sync::mpsc;

const PATH: &str = "/w/notes.txt";

/// The file `PATH` in the pane `p1`, to the right of the terminal `p0`.
struct Desk<'a> {
    window: &'a mut VisualTestContext,
    view: Entity<Workspace>,
    sent: mpsc::Receiver<WorkerCommand>,
    /// What the service has, and how often that was written.
    file: Option<Vec<u8>>,
    version: usize,
    /// Saves get no answer.
    is_silent: bool,
    writes: usize,
    opened: Vec<String>,
    closes: usize,
    is_running: bool,
}

fn screen(revision: u64, viewers: &[(&str, &str)]) -> serde_json::Value {
    let mut panes = serde_json::json!({"p0": {"id": "p0", "sessionId": "s0"}});
    for (pane, path) in viewers {
        panes[pane] = serde_json::json!({"id": pane, "role": "viewer", "viewer": {
            "source": {"kind": "file", "path": path}, "originPaneId": "p0", "revision": 1}});
    }
    let slot = |id: &str, pane: &str| serde_json::json!({"type": "slot", "id": id, "paneIds": [pane], "activePaneId": pane});
    let root = match viewers {
        [] => slot("left", "p0"),
        [(pane, _), ..] => serde_json::json!({"type": "split", "id": "split",
            "axis": "horizontal", "sizes": [1, 1],
            "children": [slot("left", "p0"), slot("right", pane)]}),
    };
    serde_json::json!({"type": "mux.screen_snapshot", "screen": {
        "id": "work", "revision": revision, "root": root, "floating": no_floats(),
        "panes": panes, "sessions": {"s0": {"id": "s0", "status": "running"}}}})
}

fn with_file(path: &str, file: &[u8], saves: bool, run: impl FnOnce(&mut Desk)) {
    with_view(|window, view| {
        let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p1");
        let source = model.lifecycle_token();
        if saves {
            model.ui_test_reviews(source.source_id());
        }
        let shown = screen(3, &[("p1", path)]);
        let mut local = model.source_mut(source.source_id()).unwrap();
        local
            .apply_snapshot(source.connection_id(), &shown)
            .unwrap();
        drop(local);
        let sent = setup(window, &view, model);
        let mut desk = Desk {
            window,
            view,
            sent,
            file: Some(file.to_vec()),
            version: 1,
            is_silent: false,
            writes: 0,
            opened: Vec::new(),
            closes: 0,
            is_running: false,
        };
        desk.goes_on();
        run(&mut desk);
    });
}

impl Desk<'_> {
    fn update<T>(
        &mut self,
        change: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> T,
    ) -> T {
        let view = &self.view;
        self.window
            .update(|window, cx| view.update(cx, |view, cx| change(view, window, cx)))
    }

    /// The window and the service take what each other has sent, and the next
    /// look at the file is due.
    fn goes_on(&mut self) {
        self.window.executor().advance_clock(REREAD);
        for _ in 0..4 {
            self.update(|view, window, cx| {
                view.sync_viewers(cx);
                view.sync_edits(window, cx);
                view.reach_edited_place(window, cx);
            });
            while let Ok(command) = self.sent.try_recv() {
                self.answers(&command);
            }
            self.window.run_until_parked();
            self.window.update(|window, cx| window.draw(cx).clear(cx));
        }
    }

    fn answers(&mut self, command: &WorkerCommand) {
        let source = self.update(|view, _, _| view.selected_model().unwrap().source_token());
        let now = format!("v{}", self.version);
        match command.kind() {
            Command::ReadViewer {
                pane,
                if_version,
                browse,
                ..
            } => {
                let content = match (&self.file, browse) {
                    (_, Some(read)) => ViewerContent::Folder {
                        id: read.id,
                        result: Ok(FolderData::Listing(Arc::new(Listing {
                            entries: vec![Entry {
                                name: "a.txt".into(),
                                kind: ItemKind::File,
                                size: 1,
                                link: false,
                            }],
                            incomplete: false,
                            home: None,
                        }))),
                    },
                    (None, _) => ViewerContent::Failed {
                        code: "not_found".into(),
                        error: "gone".into(),
                    },
                    _ if if_version.as_ref() == Some(&now) => ViewerContent::Unchanged,
                    (Some(file), _) => ViewerContent::Document {
                        version: now,
                        bytes: file.clone().into(),
                    },
                };
                let pane = pane.clone();
                self.update(|view, _, cx| {
                    let update = ViewerUpdate {
                        source,
                        pane,
                        picture: 0,
                        content,
                    };
                    view.viewer_update(update, cx);
                });
            }
            Command::WriteViewer(write) => {
                self.writes += 1;
                let failed = |code: &str| {
                    Err(WriteFailed {
                        code: code.into(),
                        error: String::new(),
                    })
                };
                let result = match (&write.place, &self.file) {
                    (WritePlace::Version(version), Some(_)) if *version == now => Ok(()),
                    (WritePlace::Version(_), Some(_)) => failed("changed"),
                    (WritePlace::Version(_), None) => failed("not_found"),
                    (WritePlace::Again, None) => Ok(()),
                    (WritePlace::New(browse), _) if browse.name.as_deref() != Some("a.txt") => {
                        Ok(())
                    }
                    _ => failed("exists"),
                };
                if result.is_ok() {
                    self.changes(write.text.as_bytes());
                }
                let result = result.map(|()| format!("v{}", self.version));
                if self.is_silent {
                    return;
                }
                let written = ViewerWritten {
                    source,
                    pane: write.pane.clone(),
                    id: write.id,
                    result,
                };
                self.update(|view, window, cx| view.viewer_written(written, window, cx));
            }
            Command::OpenFile { path, .. } => self.opened.push(path.clone()),
            Command::AssessClose { request_id, .. } => {
                let request_id = *request_id;
                let entries = match self.is_running {
                    true => serde_json::json!([{"screenId": "work", "running": true}]),
                    false => serde_json::json!([]),
                };
                let impact = CloseImpact::Assessed(CloseAssessment {
                    entries: serde_json::from_value(entries).unwrap(),
                    ..Default::default()
                });
                self.update(|view, window, cx| {
                    view.close_assessed(source, request_id, impact, window, cx)
                });
            }
            Command::RequestClose { .. } => self.closes += 1,
            _ => {}
        }
    }

    /// Somebody else writes the file, or the service for the window.
    fn changes(&mut self, file: &[u8]) {
        self.file = Some(file.to_vec());
        self.version += 1;
    }

    fn shows(&mut self, revision: u64, viewers: &[(&str, &str)]) {
        let shown = screen(revision, viewers);
        self.update(|view, _, _| {
            let source = view.selected_model().unwrap().source_token();
            let model = view.model.as_mut().unwrap();
            let mut local = model.source_mut(source.source_id()).unwrap();
            local
                .apply_snapshot(source.connection_id(), &shown)
                .unwrap();
        });
        self.goes_on();
    }

    fn clicks(&mut self, what: &'static str) {
        click(self.window, what);
        self.goes_on();
    }

    fn types(&mut self, text: &str) {
        self.window.simulate_input(text);
        self.goes_on();
    }

    fn presses(&mut self, keys: &str) {
        self.window.simulate_keystrokes(keys);
        self.goes_on();
    }

    fn saves(&mut self) {
        self.presses(if cfg!(target_os = "macos") {
            "cmd-s"
        } else {
            "ctrl-s"
        });
    }

    fn sees(&mut self, what: &'static str) -> bool {
        self.window.debug_bounds(what).is_some()
    }

    /// What the field holds, where there is one.
    fn text(&mut self) -> Option<String> {
        self.update(|view, _, cx| {
            let edit = view.edits.panes.values().next()?;
            Some(edit.field.read(cx).value().to_string())
        })
    }

    fn file(&self) -> &str {
        std::str::from_utf8(self.file.as_ref().unwrap()).unwrap()
    }
}

#[test]
fn a_file_is_changed_and_saved_on_the_users_command_alone() {
    with_file(PATH, b"one\r\ntwo\r\n", true, |desk| {
        assert!(!desk.sees("viewer-editor"));
        desk.clicks("viewer-edit");
        assert_eq!(desk.text().unwrap(), "one\ntwo\n");
        assert!(!desk.sees("tab-unsaved-p1"));
        desk.types("# ");
        assert_eq!(desk.text().unwrap(), "# one\ntwo\n");
        assert!(desk.sees("viewer-edit-state-Not saved") && desk.sees("tab-unsaved-p1"));
        desk.window
            .executor()
            .advance_clock(Duration::from_secs(60));
        desk.goes_on();
        assert_eq!((desk.writes, desk.file()), (0, "one\r\ntwo\r\n"));
        desk.saves();
        assert_eq!((desk.writes, desk.file()), (1, "# one\r\ntwo\r\n"));
        assert!(!desk.sees("viewer-edit-state-Not saved") && !desk.sees("viewer-edit-notice"));
        // There is nothing more to save.
        desk.saves();
        assert_eq!(desk.writes, 1);
        desk.clicks("viewer-edit-view");
        assert!(desk.text().is_none() && !desk.window.has_pending_prompt());
        desk.clicks("viewer-edit");
        assert_eq!(desk.text().unwrap(), "# one\ntwo\n");
    });
}

/// viewer-panes, Commands For Files: the command from the palette opens the same
/// search as the key does in the field.
#[test]
fn the_command_to_find_searches_a_text_that_is_edited() {
    with_file(PATH, b"one\ntwo\n", true, |desk| {
        desk.clicks("viewer-edit");
        desk.update(|view, window, cx| {
            view.run_command(crate::workspace::KeyCommand::Find, window, cx)
        });
        desk.goes_on();
        desk.types("two");
        assert_eq!(
            desk.text().unwrap(),
            "one\ntwo\n",
            "it goes into the search"
        );
        desk.presses("escape");
        desk.types("# ");
        assert!(desk.text().unwrap().contains("# "));
    });
}

/// viewer-panes, Opening A File At A Place: the editor stays, and its cursor
/// goes to the line.
#[test]
fn a_link_to_a_line_moves_the_cursor_of_a_text_that_is_edited() {
    let text = "a line\n".repeat(400);
    with_file(PATH, text.as_bytes(), true, |desk| {
        desk.clicks("viewer-edit");
        desk.update(|view, _, cx| {
            let key = view.selected_model().unwrap().pane_key("p1");
            view.show_place(
                &key,
                splitty_client_core::external_links::Place::Lines(300, 310),
                cx,
            )
        });
        desk.goes_on();
        desk.update(|view, _, cx| {
            assert!(view.awaited_place.is_none());
            let field = view.edits.panes.values().next().unwrap().field.read(cx);
            assert_eq!(field.cursor_position().line, 299);
            let rows = field.visible_row_range().unwrap();
            assert!(rows.contains(&299), "{rows:?}");
        });
        desk.types("x");
        assert!(desk.text().unwrap().contains("xa line"));
    });
}

/// A heading is where it is in the text that is not saved yet, and the cursor
/// stays while the pane is behind another one.
#[test]
fn a_link_moves_the_cursor_in_the_text_as_it_is_and_in_sight_only() {
    use splitty_client_core::external_links::Place;
    with_file(
        "/w/notes.md",
        b"one\n\n## The goal\n\ntwo\n",
        true,
        |desk| {
            desk.clicks("viewer-edit");
            for _ in 0..3 {
                desk.presses("enter");
            }
            let leads_to = |desk: &mut Desk, place: Place| {
                desk.update(|view, _, cx| {
                    let key = view.selected_model().unwrap().pane_key("p1");
                    view.show_place(&key, place, cx)
                })
            };
            let cursor = |desk: &mut Desk| {
                desk.goes_on();
                desk.update(|view, _, cx| {
                    let edit = view.edits.panes.values().next().unwrap();
                    edit.field.read(cx).cursor_position().line as usize
                })
            };
            let text = desk.text().unwrap();
            let goal = text.lines().position(|line| line == "## The goal").unwrap();
            assert_eq!(goal, 5, "{text:?}");
            leads_to(desk, Place::Heading("the-goal".into()));
            assert_eq!(cursor(desk), goal);

            let front = |desk: &mut Desk, pane: &str, revision: u64| {
                let mut shown = screen(revision, &[("p1", "/w/notes.md"), ("p2", "/w/b.txt")]);
                shown["screen"]["root"]["children"][1]["paneIds"] = serde_json::json!(["p1", "p2"]);
                desk.update(|view, _, _| {
                    let source = view.selected_model().unwrap().source_token();
                    let model = view.model.as_mut().unwrap();
                    let mut local = model.source_mut(source.source_id()).unwrap();
                    let connection = source.connection_id();
                    local.apply_snapshot(connection, &shown).unwrap();
                    local.select_tab(pane);
                });
            };
            front(desk, "p2", 4);
            leads_to(desk, Place::Lines(2, 2));
            assert_eq!(cursor(desk), goal, "it is out of sight");
            front(desk, "p1", 5);
            assert_eq!(cursor(desk), 1);
            front(desk, "p2", 6);
            leads_to(desk, Place::Lines(4, 4));
            assert_eq!(cursor(desk), 1);
            desk.window
                .executor()
                .advance_clock(ANSWER_TIMEOUT + REREAD);
            front(desk, "p1", 7);
            assert_eq!(cursor(desk), 1, "it took too long");
        },
    );
}

#[test]
fn leaving_the_text_asks_about_what_is_not_saved() {
    with_file(PATH, b"one", true, |desk| {
        for (answer, text, file) in [
            ("Cancel", Some("1one"), "one"),
            ("Save", None, "1one"),
            ("Don’t save", None, "1one"),
        ] {
            if desk.text().is_none() {
                desk.clicks("viewer-edit");
            }
            if desk.text().unwrap() == desk.file() {
                desk.types("1");
            }
            desk.clicks("viewer-edit-view");
            desk.window.simulate_prompt_answer(answer);
            desk.goes_on();
            assert_eq!(desk.text().as_deref(), text, "{answer}");
            assert_eq!(desk.file(), file, "{answer}");
        }
    });
}

/// An agent writes the same file.
#[test]
fn the_text_of_the_user_and_a_new_version_of_the_file_never_mix() {
    with_file(PATH, b"one", true, |desk| {
        desk.clicks("viewer-edit");
        // Without changes of their own they see what is there now.
        desk.changes(b"two");
        desk.goes_on();
        assert_eq!(desk.text().unwrap(), "two");
        assert!(!desk.sees("viewer-edit-notice"));

        desk.types("my ");
        desk.changes(b"three");
        desk.goes_on();
        assert_eq!(desk.text().unwrap(), "my two");
        assert!(desk.sees("viewer-edit-notice"));
        // A save that knows nothing of it does nothing.
        desk.saves();
        assert_eq!((desk.writes, desk.file()), (0, "three"));
        desk.clicks("viewer-take-file");
        assert_eq!(desk.text().unwrap(), "three");
        assert!(!desk.sees("viewer-edit-notice"));

        // The cursor stays where it was.
        desk.types("my ");
        desk.changes(b"four");
        desk.goes_on();
        desk.clicks("viewer-save-over");
        assert_eq!((desk.writes, desk.file()), (1, "thrmy ee"));
        assert!(!desk.sees("viewer-edit-notice"));

        // It changes right before the save, and once more before the choice.
        desk.types("so ");
        desk.changes(b"five");
        desk.saves();
        assert_eq!((desk.writes, desk.file()), (2, "five"));
        assert!(desk.sees("viewer-save-over"));
        desk.update(|view, _, _| assert_eq!(view.edits.panes.values().next().unwrap().news, 1));
        desk.changes(b"5");
        desk.goes_on();
        desk.update(|view, _, _| assert_eq!(view.edits.panes.values().next().unwrap().news, 2));
        desk.changes(b"six");
        desk.clicks("viewer-save-over");
        assert_eq!(desk.file(), "six");
        desk.clicks("viewer-save-over");
        // The cursor was never anywhere else.
        assert_eq!(desk.file(), "thrmy so ee");
        assert_eq!(desk.text().unwrap(), "thrmy so ee");
        assert!(!desk.sees("viewer-edit-notice"));
    });
}

#[test]
fn a_file_that_has_gone_can_be_saved_again() {
    with_file(PATH, b"one", true, |desk| {
        desk.clicks("viewer-edit");
        desk.types("1");
        desk.file = None;
        desk.goes_on();
        assert_eq!(desk.text().unwrap(), "1one");
        desk.saves();
        assert!(desk.file.is_none() && desk.sees("viewer-save-over"));
        desk.clicks("viewer-save-over");
        assert_eq!(desk.file(), "1one");
        assert!(!desk.sees("viewer-edit-notice"));
    });
}

/// Whether the file was written is seen in the file itself.
#[test]
fn a_save_without_an_answer_is_looked_up() {
    for (was_written, more) in [(true, ""), (true, "2"), (false, ""), (false, "2")] {
        with_file(PATH, b"one", true, |desk| {
            desk.clicks("viewer-edit");
            desk.types("1");
            desk.is_silent = true;
            desk.saves();
            assert_eq!(desk.writes, 1);
            assert!(desk.sees("viewer-edit-state-Saving…"));
            if !was_written {
                (desk.file, desk.version) = (Some(b"one".to_vec()), 1);
            }
            // The pane goes on with another connection.
            desk.update(|view, _, _| {
                let other = SourceWorkspace::new(uuid::Uuid::new_v4()).source_token();
                let edit = view.edits.panes.values_mut().next().unwrap();
                edit.saving.as_mut().unwrap().source = other;
            });
            desk.is_silent = false;
            // They go on writing meanwhile.
            desk.window.simulate_input(more);
            desk.goes_on();
            desk.goes_on();
            assert_eq!(desk.text().unwrap(), format!("1{more}one"));
            assert_eq!(desk.sees("viewer-edit-notice"), !was_written);
            let is_saved = was_written && more.is_empty();
            assert_eq!(desk.sees("viewer-edit-state-Not saved"), !is_saved);
            desk.saves();
            assert_eq!(desk.file(), format!("1{more}one"));
            assert_eq!(desk.writes, if is_saved { 1 } else { 2 });
        });
    }
}

#[test]
fn closing_asks_first_and_keeps_the_text_after_a_no() {
    let pane = CloseTarget::Pane {
        screen: "work".into(),
        pane: "p1".into(),
    };
    let screen = CloseTarget::Screen {
        screen: "work".into(),
    };
    for (target, is_served) in [
        (pane, true),
        (screen, true),
        (CloseTarget::Window, true),
        // The application ends also without its service.
        (CloseTarget::Window, false),
    ] {
        with_file(PATH, b"one", true, |desk| {
            desk.update(|view, _, _| {
                view.cleanup_complete.store(!is_served, Ordering::Release);
                view.worker_finished.store(!is_served, Ordering::Release);
                view.stopping.store(false, Ordering::Release);
            });
            desk.clicks("viewer-edit");
            desk.types("1");
            let answers = match is_served {
                true => [("Cancel", false), ("Don’t save", true)],
                false => [("Keep open", false), ("Close", true)],
            };
            for (answer, has_closed) in answers {
                let closes = target.clone();
                desk.update(|view, window, cx| view.request_close(closes, window, cx));
                desk.goes_on();
                let (title, detail) = desk.window.pending_prompt().expect("a question");
                assert_eq!(title, if is_served { SAVES } else { CLOSES_UNSAVED });
                assert!(detail.contains("“notes.txt” has changes"), "{detail}");
                desk.window.simulate_prompt_answer(answer);
                desk.goes_on();
                let ends = desk.update(|view, _, _| view.stopping.load(Ordering::Acquire));
                let closes = (desk.closes, ends);
                let expected = (
                    usize::from(has_closed && is_served),
                    has_closed && !is_served,
                );
                assert_eq!(closes, expected, "{target:?} {is_served} {answer}");
                assert_eq!((desk.writes, desk.text().unwrap()), (0, "1one".into()));
            }
            if target != CloseTarget::Window {
                // They have agreed, so nothing of it comes back.
                desk.shows(4, &[]);
                desk.shows(5, &[("p2", PATH)]);
                assert!(desk.text().is_none());
            }
        });
    }
    // One question for everything that ends.
    for (is_running, answer) in [(false, "Save"), (true, "Save and close")] {
        for is_changed in [false, true] {
            with_file(PATH, b"one", true, |desk| {
                desk.is_running = is_running;
                desk.clicks("viewer-edit");
                desk.types("1");
                let target = CloseTarget::Screen {
                    screen: "work".into(),
                };
                desk.update(|view, window, cx| view.request_close(target, window, cx));
                desk.goes_on();
                if is_changed {
                    desk.changes(b"two");
                }
                desk.window.simulate_prompt_answer(answer);
                desk.goes_on();
                desk.goes_on();
                assert!(!desk.window.has_pending_prompt());
                let status = desk.update(|view, _, _| view.status.clone());
                assert_eq!(desk.closes, usize::from(!is_changed), "{answer}: {status}");
                assert_eq!(desk.file(), if is_changed { "two" } else { "1one" });
                assert_eq!(desk.text().unwrap(), "1one");
                assert_eq!(status.starts_with("Not closed: “notes.txt”"), is_changed);
                assert_eq!(desk.sees("viewer-save-over"), is_changed);
            });
        }
    }
    // Another pane, and one without changes, close as they always did.
    with_file(PATH, b"one", true, |desk| {
        desk.clicks("viewer-edit");
        for (pane, typed) in [("p1", ""), ("p0", "1")] {
            desk.types(typed);
            let target = CloseTarget::Pane {
                screen: "work".into(),
                pane: pane.into(),
            };
            desk.update(|view, window, cx| {
                view.pending_close = None;
                view.request_close(target, window, cx);
            });
            desk.goes_on();
            assert!(!desk.window.has_pending_prompt(), "{pane}");
        }
        assert_eq!(desk.closes, 2);
    });
}

/// Another window or a command has closed the pane.
#[test]
fn text_without_a_pane_is_back_with_its_file() {
    // Also where the file is no text any more.
    for file in [&b"two"[..], b"\xe4h"] {
        with_file(PATH, b"one", true, |desk| {
            desk.clicks("viewer-edit");
            desk.types("1");
            desk.shows(4, &[]);
            assert!(desk.text().is_none());
            desk.window.executor().advance_clock(PARKS * 2);
            desk.goes_on();
            desk.update(|view, _, _| assert!(view.status.contains("notes.txt"), "{}", view.status));
            desk.changes(file);
            desk.shows(5, &[("p2", "/w/other.txt")]);
            assert!(desk.text().is_none());
            desk.shows(6, &[("p3", PATH)]);
            assert_eq!(desk.text().unwrap(), "1one");
            assert!(desk.sees("viewer-save-over"), "the file is another one now");
        });
    }
}

/// Until the answer is there, the file can hold what was sent.
#[test]
fn an_undo_during_a_save_is_not_saved() {
    with_file(PATH, b"one", true, |desk| {
        desk.clicks("viewer-edit");
        desk.types("1");
        desk.is_silent = true;
        desk.saves();
        // They are done with what was sent: that waits for the answer.
        desk.clicks("viewer-edit-view");
        assert!(!desk.window.has_pending_prompt() && desk.text().is_some());
        desk.presses("backspace");
        assert_eq!(desk.text().unwrap(), "one");
        desk.clicks("viewer-edit-view");
        assert_eq!(desk.window.pending_prompt().unwrap().0, SAVES);
        desk.window.simulate_prompt_answer("Cancel");
        desk.is_silent = false;
        desk.window.executor().advance_clock(ANSWER_TIMEOUT);
        desk.goes_on();
        desk.goes_on();
        assert!(desk.sees("viewer-edit-state-Not saved"));
        desk.saves();
        assert_eq!((desk.writes, desk.file()), (2, "one"));
        assert!(!desk.sees("viewer-edit-state-Not saved"));
    });
}

#[test]
fn a_save_under_way_is_known_to_the_next_pane() {
    with_file(PATH, b"one", true, |desk| {
        desk.clicks("viewer-edit");
        desk.types("1");
        desk.is_silent = true;
        desk.saves();
        desk.presses("backspace");
        desk.shows(4, &[]);
        desk.is_silent = false;
        // The next pane reads the file before the slow service has written it.
        (desk.file, desk.version) = (Some(b"one".to_vec()), 1);
        desk.shows(5, &[("p2", PATH)]);
        desk.goes_on();
        assert!(desk.sees("viewer-edit-state-Not saved"));
        desk.changes(b"1one");
        desk.goes_on();
        assert_eq!(desk.file(), "1one");
        assert_eq!(desk.text().unwrap(), "one");
        assert!(desk.sees("viewer-edit-state-Not saved"));
        desk.clicks("viewer-save");
        assert_eq!(desk.file(), "one");
    });
}

/// They have agreed to lose the text with its pane, and the pane stays.
#[test]
fn text_is_kept_when_the_close_that_was_to_take_it_fails() {
    with_file(PATH, b"one", true, |desk| {
        desk.clicks("viewer-edit");
        desk.types("1");
        let target = CloseTarget::Pane {
            screen: "work".into(),
            pane: "p1".into(),
        };
        desk.update(|view, window, cx| view.request_close(target, window, cx));
        desk.goes_on();
        desk.window.simulate_prompt_answer("Don’t save");
        desk.goes_on();
        assert_eq!(desk.closes, 1);
        let (_sender, mut none) = mpsc::channel::<Update>(1);
        desk.update(|view, window, cx| {
            let plan = &view.pending_close.as_ref().unwrap().plan;
            let rejected = Update::CloseRejected {
                request_id: plan.request_id,
                source: plan.source_token(),
                reason: "busy".into(),
            };
            view.poll(Some(rejected), &mut none, window, cx);
        });
        desk.shows(4, &[]);
        desk.shows(5, &[("p2", PATH)]);
        assert_eq!(desk.text().unwrap(), "1one");
    });
}

/// What they have agreed to lose is what was there when they agreed.
#[test]
fn text_from_after_the_answer_is_asked_about_again() {
    for (more, is_asked) in [("", false), ("2", true)] {
        with_file(PATH, b"one", true, |desk| {
            desk.clicks("viewer-edit");
            desk.types("1");
            desk.update(|view, window, cx| {
                for over in [
                    &view.stopping,
                    &view.cleanup_complete,
                    &view.worker_finished,
                ] {
                    over.store(false, Ordering::Release);
                }
                view.request_close(CloseTarget::Window, window, cx)
            });
            desk.goes_on();
            desk.window.simulate_prompt_answer("Don’t save");
            desk.goes_on();
            assert_eq!(desk.closes, 1);
            desk.types(more);
            let (_sender, mut none) = mpsc::channel::<Update>(1);
            desk.update(|view, window, cx| {
                let plan = &view.pending_close.as_ref().unwrap().plan;
                let approved = Update::WindowCloseApproved {
                    request_id: plan.request_id,
                    source: plan.source_token(),
                };
                view.poll(Some(approved), &mut none, window, cx);
            });
            let has_ended = desk.update(|view, _, _| view.stopping.load(Ordering::Acquire));
            assert_eq!(
                (desk.window.has_pending_prompt(), has_ended),
                (is_asked, !is_asked)
            );
        });
    }
}

/// The question is open when the service ends.
#[test]
fn the_end_of_the_service_answers_no_question_about_text() {
    for (answer, ends) in [("Cancel", false), ("Save", false), ("Don’t save", true)] {
        with_file(PATH, b"one", true, |desk| {
            desk.clicks("viewer-edit");
            desk.types("1");
            desk.update(|view, window, cx| {
                for over in [
                    &view.stopping,
                    &view.cleanup_complete,
                    &view.worker_finished,
                ] {
                    over.store(false, Ordering::Release);
                }
                view.request_close(CloseTarget::Window, window, cx)
            });
            desk.goes_on();
            assert!(desk.window.has_pending_prompt());
            let (_sender, mut none) = mpsc::channel::<Update>(1);
            desk.update(|view, window, cx| {
                view.cleanup_complete.store(true, Ordering::Release);
                view.worker_finished.store(true, Ordering::Release);
                let model = view.model.as_mut().unwrap();
                model.ui_test_end_service("ended");
                view.poll(None, &mut none, window, cx);
            });
            let has_ended =
                |desk: &mut Desk| desk.update(|view, _, _| view.stopping.load(Ordering::Acquire));
            assert!(!has_ended(desk) && desk.window.has_pending_prompt());
            desk.window.simulate_prompt_answer(answer);
            desk.goes_on();
            desk.goes_on();
            assert_eq!(has_ended(desk), ends, "{answer}");
            assert_eq!((desk.writes, desk.text().unwrap()), (0, "1one".into()));
        });
    }
}

#[test]
fn only_text_on_a_service_that_saves_is_edited() {
    for (path, file, saves) in [
        (PATH, &b"one"[..], false),
        ("/w/tool", b"\x7fELF\0", true),
        ("/w/a.png", b"\x89PNG\r\n\x1a\n", true),
    ] {
        with_file(path, file, saves, |desk| {
            assert!(!desk.sees("viewer-edit"), "{path}");
        });
    }
    with_file(PATH, b"\xe4h", true, |desk| {
        desk.clicks("viewer-edit");
        desk.update(|view, _, _| assert!(view.status.contains("UTF-8"), "{}", view.status));
        assert!(desk.text().is_none());
    });
}

#[test]
fn a_new_file_in_a_folder_is_named_made_and_opened_for_editing() {
    with_file("/w", b"", true, |desk| {
        let key = desk.update(|view, _, _| view.selected_model().unwrap().pane_key("p1"));
        desk.update(|view, _, cx| {
            let source = view.selected_model().unwrap().source_token();
            let update = ViewerUpdate {
                source,
                pane: "p1".into(),
                picture: 0,
                content: ViewerContent::Failed {
                    code: "not_a_file".into(),
                    error: String::new(),
                },
            };
            view.viewers.get_mut(&key).unwrap().version = None;
            view.viewer_update(update, cx);
        });
        desk.goes_on();
        desk.clicks("folder-new");
        desk.clicks("folder-menu-NewFile");
        desk.types("a.txt");
        desk.presses("enter");
        assert!(desk.sees("folder-new-error") && desk.opened.is_empty());
        desk.types("x");
        assert!(!desk.sees("folder-new-error"));
        desk.presses("enter");
        assert_eq!(desk.opened, ["/w/a.txtx"]);
        desk.shows(4, &[("p2", "/w/a.txtx")]);
        assert_eq!(desk.text().unwrap(), "");
        desk.types("text");
        desk.saves();
        assert_eq!(desk.file(), "text");
    });
}

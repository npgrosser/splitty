//! The lists of the tabs and the files that a window had last, in a window
//! whose worker and service the tests play.
use crate::workspace::{
    chrome::view_tests::{click, with_view},
    command_tests::{
        attached_model, found, modded, no_floats, open_chat, pass, press, setup, update, Cli,
    },
    Command, KeyCommand, PaneKey, ScreenKey, WorkerCommand, Workspace,
};
use gpui_kit::{px, size, Entity, VisualTestContext, WindowVisibility};
use serde_json::{json, Value};
use splitty_client_core::document::{
    changes::{Changed, FolderChanges, Status},
    folders::{Entry, Kind, Listing},
    Document,
};
use splitty_client_core::native_workspace::{ChangesData, FolderData, ViewerContent, ViewerUpdate};
use splitty_client_core::workspace::{SourceToken, WindowWorkspace};
use std::sync::Arc;
use tokio::sync::mpsc;
use uuid::Uuid;

/// The folders of every machine, and what is in them.
const FOLDERS: [(&str, &[&str]); 3] = [
    ("/srv", &["src", ".env", "a.md", "b.md"]),
    ("/srv/src", &["main.rs"]),
    ("/etc", &["hosts"]),
];
/// Until a tab that has the focus counts as used.
const MOMENT: u64 = 1000;

/// A window with the Screens "Work" and "Docs" of this computer and one of the
/// host build.test.
struct Desk<'a> {
    window: &'a mut VisualTestContext,
    view: Entity<Workspace>,
    sent: mpsc::Receiver<WorkerCommand>,
    /// What the worker has.
    model: WindowWorkspace,
    revision: u64,
    work: ScreenKey,
    docs: ScreenKey,
    host: ScreenKey,
}

fn slot(id: &str, tabs: &[&str]) -> Value {
    json!({"type":"slot","id":id,"paneIds":tabs,"activePaneId":tabs[0]})
}

fn beside(left: Value, right: Value) -> Value {
    json!({"type":"split","id":"split","axis":"horizontal","sizes":[1,1],
        "children":[left, right]})
}

/// Two groups of terminals.
fn terminals() -> Value {
    beside(slot("left", &["shell", "test"]), slot("right", &["logs"]))
}

/// A tab has the name of its pane. One that begins with `/` shows this file or
/// folder.
fn pane(name: &str) -> Value {
    match name.starts_with('/') {
        true => json!({"id":name,"title":name,"role":"viewer","viewer":{
            "source":{"kind":"file","path":name},"revision":1}}),
        false => json!({"id":name,"title":name,"sessionId":format!("s-{name}")}),
    }
}

fn tabs_of(layout: &Value, into: &mut Vec<String>) {
    let tabs = layout["paneIds"].as_array().into_iter().flatten();
    into.extend(tabs.map(|tab| tab.as_str().unwrap().to_owned()));
    for part in layout["children"].as_array().into_iter().flatten() {
        tabs_of(part, into);
    }
}

fn with_desk(run: impl FnOnce(&mut Desk)) {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let local = [("work", "Work"), ("docs", "Docs")];
        let local = model.ui_test_screen_order_fixture(&local, None).unwrap();
        let (host, _) = model
            .ui_test_remote_terminal_fixture("me@build.test")
            .unwrap();
        for id in [local[0].source_id(), host.source_id()] {
            model.ui_test_reviews(id);
        }
        let sent = setup(window, &view, model.clone());
        window.update(|window, cx| {
            window.activate_window();
            // Everything is at its place at once.
            cx.set_reduce_motion(true);
        });
        window.simulate_visibility_change(WindowVisibility::Visible);
        window.simulate_resize(size(px(1400.), px(900.)));
        let [work, docs] = <[ScreenKey; 2]>::try_from(local).unwrap();
        let mut desk = Desk {
            window,
            view,
            sent,
            model,
            revision: 5,
            work: work.clone(),
            docs: docs.clone(),
            host: host.clone(),
        };
        desk.has(&docs, slot("only", &["notes"]), no_floats());
        desk.has(&host, slot("only", &["make"]), no_floats());
        desk.has(&work, terminals(), no_floats());
        run(&mut desk);
    });
}

impl Desk<'_> {
    /// A Screen has these tabs from now on.
    fn has(&mut self, screen: &ScreenKey, root: Value, floating: Value) {
        self.revision += 1;
        let mut tabs = Vec::new();
        tabs_of(&root, &mut tabs);
        for group in floating.as_array().unwrap() {
            tabs_of(&group["root"], &mut tabs);
        }
        let panes = tabs.iter().map(|tab| (tab.clone(), pane(tab)));
        let sessions = tabs.iter().map(|tab| {
            let id = format!("s-{tab}");
            (id.clone(), json!({"id":id,"status":"running"}))
        });
        let snapshot = json!({"type":"mux.screen_snapshot","screen":{
            "id":screen.screen_id(),"revision":self.revision,
            "root":root,"floating":floating,
            "panes":Value::Object(panes.collect()),
            "sessions":Value::Object(sessions.collect())}});
        let mut source = self.model.source_mut(screen.source_id()).unwrap();
        let connection = source.connection_id();
        source.apply_snapshot(connection, &snapshot).unwrap();
        drop(source);
        self.tells();
    }

    /// The window hears what the worker has.
    fn tells(&mut self) {
        let model = self.model.clone();
        update(self.window, &self.view, |workspace, window, cx| {
            workspace.reconcile(model, window, cx);
            workspace.sync_viewers(cx);
        });
        self.window.update(|window, cx| window.draw(cx).clear(cx));
        self.window.run_until_parked();
    }

    /// The worker and the services do what the window has asked for. Returns
    /// what that was.
    fn serves(&mut self) -> Vec<String> {
        let mut asked = Vec::new();
        for _ in 0..6 {
            while let Ok(command) = self.sent.try_recv() {
                let source = command.source_token().unwrap();
                asked.extend(self.serve(source, command.kind()));
            }
            self.tells();
        }
        asked
    }

    fn serve(&mut self, source: SourceToken, command: &Command) -> Option<String> {
        let name = |screen: &ScreenKey| match screen {
            screen if *screen == self.host => "build.test",
            screen if *screen == self.docs => "Docs",
            _ => "Work",
        };
        Some(match command {
            Command::SwitchScreen(screen) => {
                let shown = format!("show {}", name(screen));
                let owner = self.model.lifecycle_token();
                self.model.select(owner, screen).unwrap();
                shown
            }
            Command::Select { screen, pane } => {
                let token = self.model.source(screen.source_id()).unwrap();
                assert_eq!(token.source_token(), source, "the connection of the tab");
                let mut source = self.model.source_mut(screen.source_id()).unwrap();
                source.select_tab(pane);
                format!("select {pane}")
            }
            Command::SetMaximized { target, .. } => {
                let mut source = self.model.source_mut(source.source_id()).unwrap();
                source.set_maximized(target.as_ref());
                return None;
            }
            Command::Minimize { slot, pane, .. } => {
                let mut source = self.model.source_mut(source.source_id()).unwrap();
                assert!(source.minimize(slot, pane));
                return None;
            }
            Command::OpenFile {
                tab, pane, path, ..
            } => format!("open {path} from {pane} {tab:?}"),
            Command::Input { bytes, .. } => format!("type {bytes:?}"),
            Command::ReadViewer {
                pane,
                browse,
                if_version,
                ..
            } => {
                let file = Document::ui_test_chunk("v1", b"text");
                let is_known = if_version.as_deref() == Some("v1");
                let (read, content) = match browse {
                    None => {
                        let content = match listing(pane) {
                            _ if is_known => ViewerContent::Unchanged,
                            Some(_) => failed("not_a_file"),
                            None if !is_there(pane) => failed("not_found"),
                            None => ViewerContent::Document {
                                version: "v1".into(),
                                bytes: Arc::from(file.bytes()),
                            },
                        };
                        (pane.clone(), content)
                    }
                    Some(read) => {
                        let path = read.target.path().unwrap();
                        let result = match listing(&path) {
                            Some(listing) => Ok(FolderData::Listing(listing.into())),
                            None if !is_there(&path) => Err("not_found".to_owned()),
                            None if is_known => Ok(FolderData::Unchanged),
                            None => Ok(FolderData::Preview(file.into())),
                        };
                        (
                            path,
                            ViewerContent::Folder {
                                id: read.id,
                                result,
                            },
                        )
                    }
                };
                self.answers(source, pane, content);
                format!("read {read}")
            }
            // Of everything, the last commit has only another "b.md".
            Command::ReadChanges { pane, read, .. } => {
                let folder = read.target.as_ref()?;
                let names = listing(&folder.path()?)?.entries.into_iter();
                let changed = names.filter(|entry| entry.name == "b.md");
                let entries = changed.map(|entry| Changed {
                    path: entry.name,
                    status: Status::Modified,
                });
                let list = FolderChanges {
                    entries: entries.collect(),
                    ..Default::default()
                };
                let content = ViewerContent::Changes {
                    id: read.id,
                    result: Ok(ChangesData::Folder(list.into())),
                };
                self.answers(source, pane, content);
                return None;
            }
            _ => return None,
        })
    }

    fn answers(&mut self, source: SourceToken, pane: &str, content: ViewerContent) {
        let answer = ViewerUpdate {
            source,
            pane: pane.to_owned(),
            picture: 0,
            content,
        };
        update(self.window, &self.view, |workspace, _, cx| {
            workspace.viewer_update(answer, cx);
            workspace.sync_viewers(cx);
        });
    }

    /// The keyboard goes to a tab, as by a click into it.
    fn goes_to(&mut self, screen: &ScreenKey, tab: &str) {
        let owner = self.model.lifecycle_token();
        self.model.select(owner, screen).unwrap();
        let mut source = self.model.source_mut(screen.source_id()).unwrap();
        source.select_tab(tab);
        drop(source);
        self.tells();
        update(self.window, &self.view, |workspace, window, cx| {
            workspace.focus.focus(window, cx);
            workspace.focus_current(window, cx);
        });
        self.window.update(|window, cx| window.draw(cx).clear(cx));
        self.serves();
    }

    /// The same, and it stays there long enough to have used it.
    fn uses(&mut self, screen: &ScreenKey, tab: &str) {
        self.goes_to(screen, tab);
        pass(self.window, MOMENT);
    }

    /// Returns what the keys made the window ask for.
    fn presses(&mut self, keys: &str) -> Vec<String> {
        self.window.simulate_keystrokes(keys);
        self.window.update(|window, cx| window.draw(cx).clear(cx));
        self.serves()
    }

    fn types(&mut self, text: &str) {
        self.window.simulate_input(text);
        self.window.update(|window, cx| window.draw(cx).clear(cx));
    }

    /// Presses the key of the recent tabs.
    fn opens_tabs(&mut self) {
        let key = modded(self.window, "e");
        let asked = self.presses(&key);
        let is_typed = |it: &String| it.starts_with("type");
        assert!(!asked.iter().any(is_typed), "the key reaches no program");
        assert!(self.is_open());
    }

    fn runs(&mut self, command: KeyCommand) -> Vec<String> {
        update(self.window, &self.view, |workspace, window, cx| {
            workspace.run_command(command, window, cx)
        });
        self.window.update(|window, cx| window.draw(cx).clear(cx));
        self.serves()
    }

    fn clicks(&mut self, selector: String) -> Vec<String> {
        click(self.window, Box::leak(selector.into_boxed_str()));
        self.window.update(|window, cx| window.draw(cx).clear(cx));
        self.serves()
    }

    fn sees(&mut self, selector: String) -> bool {
        let selector = Box::leak(selector.into_boxed_str());
        self.window.debug_bounds(selector).is_some()
    }

    fn is_open(&mut self) -> bool {
        self.sees("palette-panel".into())
    }

    /// Each row as `title (place)`, the chosen one with a `>` before it.
    fn rows(&mut self) -> Vec<String> {
        let rows = update(self.window, &self.view, |workspace, _, cx| {
            let rows = workspace.recent_rows(cx);
            let chosen = workspace.palette.as_ref().unwrap().selected;
            let chosen = workspace.recent_at(&rows, chosen);
            let rows = rows.into_iter().enumerate();
            rows.map(|(at, row)| {
                let mark = if at == chosen { "> " } else { "" };
                (
                    row.title.clone(),
                    format!("{mark}{} ({})", row.title, row.place),
                )
            })
            .collect::<Vec<_>>()
        });
        for (at, (title, _)) in rows.iter().enumerate() {
            assert!(self.sees(format!("recent-row-{at}-{title}")), "{title}");
        }
        rows.into_iter().map(|(_, row)| row).collect()
    }

    /// The tab with the focus.
    fn tab(&mut self) -> String {
        let tab = update(self.window, &self.view, |workspace, _, _| {
            workspace.focused_tab()
        });
        tab.as_ref().map(PaneKey::pane_id).unwrap().to_owned()
    }
}

fn listing(path: &str) -> Option<Listing> {
    let (_, names) = FOLDERS.iter().find(|(folder, _)| *folder == path)?;
    let entry = |name: &&str| {
        let is_folder = FOLDERS
            .iter()
            .any(|(it, _)| *it == format!("{path}/{name}"));
        Entry {
            name: (*name).into(),
            kind: if is_folder { Kind::Folder } else { Kind::File },
            size: 4,
            link: false,
        }
    };
    Some(Listing {
        entries: names.iter().map(entry).collect(),
        incomplete: false,
        home: None,
    })
}

fn is_there(path: &str) -> bool {
    let (folder, name) = path.rsplit_once('/').unwrap();
    let folder = FOLDERS.iter().find(|(it, _)| *it == folder);
    folder.is_some_and(|(_, names)| names.contains(&name))
}

fn failed(code: &str) -> ViewerContent {
    ViewerContent::Failed {
        code: code.into(),
        error: String::new(),
    }
}

/// tab.recent, by its key and the Enter key alone.
#[test]
fn the_key_and_enter_go_back_and_forth() {
    with_desk(|desk| {
        let work = desk.work.clone();
        desk.uses(&work, "shell");
        desk.uses(&work, "logs");
        desk.opens_tabs();
        assert_eq!(
            desk.rows(),
            [
                "logs (Work)",
                "> shell (Work)",
                "test (Work)",
                "notes (Docs)",
                "make (work · build.test)",
            ],
            "the tab in use, the one before it, and the others in the Drawer's order"
        );
        assert_eq!(desk.presses("enter"), ["show Work", "select shell"]);
        assert!(!desk.is_open());
        assert_eq!(desk.tab(), "shell");
        // And back at once, before that one counts as used.
        desk.opens_tabs();
        assert_eq!(desk.rows()[..2], ["shell (Work)", "> logs (Work)"]);
        desk.presses("enter");
        assert_eq!(desk.tab(), "logs");
        // The keyboard is in the terminal again.
        assert_eq!(desk.presses("x"), ["type [120]"]);
    });
}

#[test]
fn passing_through_tabs_leaves_the_order_alone() {
    with_desk(|desk| {
        let (work, docs) = (desk.work.clone(), desk.docs.clone());
        desk.uses(&work, "shell");
        for (screen, tab) in [(&work, "test"), (&docs, "notes")] {
            desk.goes_to(screen, tab);
            pass(desk.window, MOMENT - 300);
        }
        desk.uses(&work, "logs");
        desk.opens_tabs();
        assert_eq!(
            desk.rows()[..4],
            [
                "logs (Work)",
                "> shell (Work)",
                "test (Work)",
                "notes (Docs)"
            ]
        );
    });
}

#[test]
fn a_tab_of_a_host_is_found_by_its_name_and_gone_to_while_the_host_is_there() {
    with_desk(|desk| {
        let (work, host) = (desk.work.clone(), desk.host.clone());
        desk.uses(&host, "make");
        desk.uses(&work, "shell");
        desk.opens_tabs();
        assert_eq!(desk.rows()[1], "> make (work · build.test)");
        desk.types("build");
        assert_eq!(desk.rows(), ["> make (work · build.test)"]);
        assert_eq!(desk.presses("enter"), ["show build.test", "select make"]);
        assert_eq!(desk.tab(), "make");

        // Without its host a tab cannot be used.
        desk.uses(&work, "shell");
        desk.model.ui_test_offline(host.source_id()).unwrap();
        desk.tells();
        desk.opens_tabs();
        assert!(!desk.rows().iter().any(|row| row.contains("make")));
    });
}

#[test]
fn a_closed_tab_leaves_the_open_list() {
    with_desk(|desk| {
        let work = desk.work.clone();
        for tab in ["test", "shell", "logs"] {
            desk.uses(&work, tab);
        }
        desk.opens_tabs();
        assert_eq!(
            desk.rows()[..3],
            ["logs (Work)", "> shell (Work)", "test (Work)"]
        );
        let rest = beside(slot("left", &["test"]), slot("right", &["logs"]));
        desk.has(&work, rest, no_floats());
        assert_eq!(desk.rows()[..2], ["logs (Work)", "> test (Work)"]);
        desk.presses("enter");
        assert_eq!(desk.tab(), "test");

        // One above the chosen one goes, and that stays chosen.
        desk.has(&work, terminals(), no_floats());
        for tab in ["test", "shell", "logs"] {
            desk.uses(&work, tab);
        }
        desk.opens_tabs();
        desk.presses("down");
        assert_eq!(desk.rows()[1..3], ["shell (Work)", "> test (Work)"]);
        let rest = beside(slot("left", &["test"]), slot("right", &["logs"]));
        desk.has(&work, rest, no_floats());
        assert_eq!(desk.rows()[..2], ["logs (Work)", "> test (Work)"]);
        desk.presses("enter");
        assert_eq!(desk.tab(), "test");
    });
}

/// The panel asks for what a click on the tab's row in the Drawer asks for, and
/// the tab is in view with the focus then.
#[test]
fn a_tab_comes_forward_as_from_the_drawer() {
    with_desk(|desk| {
        let (work, docs) = (desk.work.clone(), desk.docs.clone());
        update(desk.window, &desk.view, |workspace, _, _| {
            workspace.drawer_visible = true;
        });
        let floating = json!([{"id":"float","root":slot("floating", &["top"]),
            "bounds":{"x":0.3,"y":0.3,"w":0.4,"h":0.4}}]);
        desk.has(&work, terminals(), floating);
        for (tab, before) in [
            ("notes", None),
            ("top", None),
            ("logs", Some(KeyCommand::MinimizeGroup)),
            ("logs", Some(KeyCommand::MaximizePane)),
        ] {
            let screen = if tab == "notes" { &docs } else { &work };
            let mut asked = Vec::new();
            for by_key in [false, true] {
                match before {
                    Some(KeyCommand::MinimizeGroup) => {
                        desk.uses(&work, tab);
                        desk.runs(KeyCommand::MinimizeGroup);
                        desk.uses(&work, "shell");
                    }
                    Some(command) => {
                        desk.uses(&work, "shell");
                        desk.runs(command);
                    }
                    None => desk.uses(&work, "shell"),
                }
                if before.is_some() {
                    let model = desk.model.source(work.source_id()).unwrap();
                    assert!(!model.is_displayed_pane(tab), "{before:?} hides it");
                }
                asked.push(if by_key {
                    desk.opens_tabs();
                    desk.types(tab);
                    desk.presses("enter")
                } else {
                    desk.clicks(format!("drawer-pane-{screen}-{tab}"))
                });
                assert_eq!(desk.tab(), tab, "{before:?}");
                let model = desk.model.source(screen.source_id()).unwrap();
                assert!(model.is_displayed_pane(tab), "{tab} {before:?}");
                // For the next round.
                if before == Some(KeyCommand::MaximizePane) {
                    let mut source = desk.model.source_mut(work.source_id()).unwrap();
                    source.set_maximized(None);
                }
            }
            assert_eq!(asked[0], asked[1]);
            assert_eq!(asked[0].last().unwrap(), &format!("select {tab}"));
        }
    });
}

#[test]
fn the_list_has_the_keys_and_the_clicks_of_the_palette() {
    with_desk(|desk| {
        let work = desk.work.clone();
        desk.uses(&work, "shell");
        desk.uses(&work, "logs");
        let chosen = |desk: &mut Desk| {
            let rows = desk.rows();
            let row = rows.iter().find_map(|row| row.strip_prefix("> "));
            row.unwrap().split(' ').next().unwrap().to_owned()
        };
        desk.opens_tabs();
        // The key that opened the list goes on in it, past the end as well.
        for next in ["test", "notes", "make", "logs", "shell"] {
            desk.opens_tabs();
            assert_eq!(chosen(desk), next);
        }
        for (key, next) in [("down", "test"), ("up", "shell"), ("up", "logs")] {
            assert!(desk.presses(key).is_empty());
            assert_eq!(chosen(desk), next, "{key}");
        }
        // Every word, in the title or the Screen, in any order.
        desk.types("wor sh");
        assert_eq!(desk.rows(), ["> shell (Work)"]);
        desk.types(" nothing");
        assert!(desk.rows().is_empty());
        assert!(
            desk.presses("enter").is_empty(),
            "there is nothing to go to"
        );
        assert!(desk.is_open());
        assert!(desk.presses("escape").is_empty());
        assert!(!desk.is_open());
        assert_eq!(desk.presses("x"), ["type [120]"]);

        desk.opens_tabs();
        let asked = desk.clicks("recent-row-3-notes".into());
        assert_eq!(asked, ["show Docs", "select notes"]);
        assert!(!desk.is_open());
    });
}

/// A program has Ctrl+E, and a document opens the recent files with it.
#[test]
fn ctrl_e_reaches_a_program_and_opens_the_files_of_an_explorer() {
    with_desk(|desk| {
        let work = desk.work.clone();
        let panes = beside(
            slot("left", &["shell"]),
            slot("right", &["/srv", "/srv/a.md"]),
        );
        desk.has(&work, panes, no_floats());
        desk.goes_to(&work, "shell");
        assert_eq!(desk.presses("ctrl-e"), ["type [5]"]);
        assert!(!desk.is_open());

        for document in ["/srv", "/srv/a.md"] {
            desk.goes_to(&work, document);
            assert!(desk.presses("ctrl-e").is_empty());
            assert!(desk.is_open() && desk.sees("recent-Files".into()));
            let files = desk.rows();
            assert_eq!(files.len(), usize::from(document != "/srv"));
            desk.presses("escape");
            assert!(!desk.is_open());
            // It leads there from the list of the tabs, too.
            desk.opens_tabs();
            assert_ne!(desk.rows(), files);
            desk.presses("ctrl-e");
            assert_eq!(desk.rows(), files);
            desk.presses("escape");
        }

        // A text field keeps it, and so does a file that is being edited.
        desk.goes_to(&work, "/srv");
        desk.clicks("folder-filter".into());
        desk.presses("ctrl-e");
        assert!(!desk.is_open());
        desk.goes_to(&work, "/srv/a.md");
        desk.clicks("viewer-edit".into());
        assert!(desk.sees("viewer-editor".into()));
        desk.presses("ctrl-e");
        assert!(!desk.is_open());
    });
}

/// Other names of files on a host that has gone are not those of this computer.
#[test]
fn files_follow_their_own_machine_alone() {
    with_desk(|desk| {
        let work = desk.work.clone();
        let panes = beside(slot("left", &["shell"]), slot("right", &["/srv/a.md"]));
        desk.has(&work, panes, no_floats());
        desk.uses(&work, "/srv/a.md");
        desk.uses(&work, "shell");
        let other = WindowWorkspace::new(Uuid::new_v4());
        let gone = other.local_source().source_token().source_id();
        let here = work.source_id();
        for (source, name) in [(gone, "a.md"), (here, "b.md")] {
            update(desk.window, &desk.view, |workspace, _, _| {
                workspace.follow_files(source, |_| Some("/srv/b.md".into()));
            });
            desk.runs(KeyCommand::RecentFiles);
            assert_eq!(desk.rows(), [format!("> {name} (/srv)")]);
            desk.presses("escape");
        }
    });
}

/// The Tab key and a click lead from one list to the other.
#[test]
fn both_lists_are_in_one_panel() {
    with_desk(|desk| {
        let work = desk.work.clone();
        let panes = beside(
            slot("left", &["shell"]),
            slot("right", &["/srv/a.md", "/srv/b.md", "/srv/gone.md"]),
        );
        desk.has(&work, panes, no_floats());
        for tab in ["/srv/a.md", "/srv/b.md", "/srv/gone.md", "shell"] {
            desk.uses(&work, tab);
        }
        desk.opens_tabs();
        desk.types("a");
        let tabs = desk.rows();
        assert!(tabs.contains(&"make (work · build.test)".to_owned()));
        // For the words that are typed already.
        desk.presses("tab");
        assert_eq!(desk.rows(), ["> a.md (/srv)"]);
        desk.presses("backspace");
        assert_eq!(
            desk.rows(),
            ["> b.md (/srv)", "a.md (/srv)"],
            "only what was there to be shown"
        );
        desk.types("a");
        desk.presses("shift-tab");
        assert_eq!(desk.rows(), tabs);
        desk.clicks("recent-Files".into());
        assert_eq!(desk.rows().len(), 1);
        desk.clicks("recent-Tabs".into());
        assert_eq!(desk.rows(), tabs);
        // The keyboard has stayed in the field, and the key of the other list
        // leads to it as well.
        desk.presses("backspace");
        assert_ne!(desk.rows(), tabs);
        desk.runs(KeyCommand::RecentFiles);
        assert_eq!(desk.rows().len(), 2);
    });
}

#[test]
fn an_explorer_shows_a_recent_file_itself() {
    with_desk(|desk| {
        let work = desk.work.clone();
        let panes = beside(slot("left", &["shell"]), slot("right", &["/srv"]));
        desk.has(&work, panes, no_floats());
        desk.goes_to(&work, "/srv");
        desk.clicks("folder-row-src".into());
        desk.clicks("folder-row-main.rs".into());
        desk.clicks("folder-up".into());
        desk.clicks("folder-row-a.md".into());
        desk.clicks("folder-row-b.md".into());
        desk.presses("ctrl-e");
        assert_eq!(
            desk.rows(),
            ["b.md (/srv)", "> a.md (/srv)", "main.rs (/srv/src)"]
        );
        assert_eq!(desk.presses("enter"), ["read /srv/a.md"]);
        let shown = |desk: &mut Desk| {
            update(desk.window, &desk.view, |workspace, _, _| {
                let key = workspace.focused_tab().unwrap();
                let entry = &workspace.viewers[&key];
                let folder = workspace.folder_path(&key).unwrap();
                (folder.to_owned(), entry.shown_name().unwrap().to_owned())
            })
        };
        assert_eq!(shown(desk), ("/srv".into(), "/srv/a.md".into()));
        // The next key goes on from the row of that file.
        desk.presses("down");
        assert_eq!(shown(desk).1, "/srv/b.md");

        // The list goes along to another folder and back.
        desk.presses("ctrl-e");
        desk.types("main");
        let asked = desk.presses("enter");
        assert_eq!(asked, ["read /srv/src", "read /srv/src/main.rs"]);
        assert_eq!(shown(desk), ("/srv/src".into(), "/srv/src/main.rs".into()));
        desk.presses("ctrl-e enter");
        assert_eq!(shown(desk), ("/srv".into(), "/srv/b.md".into()));

        // The file has its row there, whatever the list was narrowed to.
        desk.clicks("folder-hidden".into());
        desk.clicks("folder-row-.env".into());
        for (narrows, word, file) in [
            ("folder-changed", "", "a.md"),
            ("folder-filter", "src", "a.md"),
            ("folder-hidden", "", ".env"),
        ] {
            desk.clicks(narrows.into());
            desk.types(word);
            assert!(!desk.sees(format!("folder-row-{file}")), "{narrows}");
            desk.goes_to(&work, "shell");
            desk.goes_to(&work, "/srv");
            desk.presses("ctrl-e");
            desk.types(file);
            desk.presses("enter");
            assert_eq!(shown(desk), ("/srv".into(), format!("/srv/{file}")));
            assert!(desk.sees(format!("folder-row-{file}")), "{narrows}");
        }
    });
}

#[test]
fn elsewhere_a_recent_file_opens_as_a_file_does() {
    with_desk(|desk| {
        let (work, host) = (desk.work.clone(), desk.host.clone());
        let panes = beside(
            slot("left", &["shell"]),
            slot("right", &["/srv/a.md", "/srv/b.md"]),
        );
        desk.has(&work, panes, no_floats());
        desk.has(&host, slot("only", &["make", "/etc/hosts"]), no_floats());
        desk.uses(&work, "/srv/b.md");
        desk.uses(&work, "/srv/a.md");
        desk.uses(&work, "shell");
        desk.runs(KeyCommand::RecentFiles);
        assert_eq!(desk.rows(), ["> a.md (/srv)", "b.md (/srv)"]);
        assert_eq!(desk.presses("enter"), ["open /srv/a.md from shell Shown"]);
        assert!(!desk.is_open());

        // A host has its own files.
        desk.uses(&host, "/etc/hosts");
        desk.uses(&host, "make");
        desk.runs(KeyCommand::RecentFiles);
        assert_eq!(desk.rows(), ["> hosts (/etc)"]);
        assert_eq!(desk.presses("enter"), ["open /etc/hosts from make Shown"]);
    });
}

/// It is read again every few seconds.
#[test]
fn a_file_that_stays_open_keeps_its_place() {
    with_desk(|desk| {
        let work = desk.work.clone();
        let files = json!({"type":"split","id":"files","axis":"vertical","sizes":[1,1],
            "children":[slot("up", &["/srv/a.md"]), slot("down", &["/srv/b.md"])]});
        desk.has(&work, beside(slot("left", &["shell"]), files), no_floats());
        for tab in ["/srv/b.md", "/srv/a.md", "shell"] {
            desk.uses(&work, tab);
        }
        for _ in 0..3 {
            pass(desk.window, 2000);
            desk.tells();
            assert_eq!(desk.serves(), ["read /srv/a.md", "read /srv/b.md"]);
        }
        desk.runs(KeyCommand::RecentFiles);
        assert_eq!(desk.rows(), ["> a.md (/srv)", "b.md (/srv)"]);
    });
}

/// A chat has the key for its text. Without a choice it gets the keyboard back.
#[test]
fn a_chat_keeps_ctrl_e_and_gets_the_keyboard_back() {
    with_view(|window, view| {
        let mut sent = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (chat, terminal, _requests) = open_chat(window, &view, &mut sent, &mut cli);
        window
            .update(|window, cx| chat.update(cx, |chat, cx| chat.frame_fixture(found, window, cx)));
        let is_open = |window: &mut VisualTestContext| {
            update(window, &view, |workspace, _, _| workspace.palette.is_some())
        };
        press(window, &mut sent, "ctrl-e");
        assert!(!is_open(window));
        let key = modded(window, "e");
        press(window, &mut sent, &key);
        assert!(is_open(window));
        press(window, &mut sent, "escape");
        assert!(!is_open(window));
        window.simulate_keystrokes("h i enter");
        cli.run(window, &mut sent, &terminal);
        assert_eq!(cli.sent, ["hi"]);
    });
}

/// A small window has room for the list of all tabs or for one of them.
#[test]
fn a_small_window_shows_the_tab_in_place_of_its_list() {
    with_desk(|desk| {
        let work = desk.work.clone();
        desk.uses(&work, "shell");
        desk.uses(&work, "logs");
        desk.window
            .update(|_, cx| cx.set_global(crate::device::RemoteOnly { device_key: None }));
        desk.window.simulate_resize(size(px(400.), px(800.)));
        desk.tells();
        update(desk.window, &desk.view, |workspace, _, _| {
            assert!(workspace.compact);
            workspace.compact_list = true;
        });
        desk.runs(KeyCommand::RecentTabs);
        desk.clicks("recent-row-1-shell".into());
        assert_eq!(desk.tab(), "shell");
        let shows_list = update(desk.window, &desk.view, |it, _, _| it.compact_list);
        assert!(!shows_list);
    });
}

/// From the settings as well, which the tab takes the place of.
#[test]
fn a_recent_tab_is_gone_to_from_the_settings() {
    with_desk(|desk| {
        let work = desk.work.clone();
        desk.uses(&work, "shell");
        desk.uses(&work, "logs");
        update(desk.window, &desk.view, |workspace, _, _| {
            workspace.drawer_visible = true;
        });
        desk.runs(KeyCommand::Settings);
        desk.opens_tabs();
        assert_eq!(desk.presses("enter"), ["show Work", "select shell"]);
        let is_back = update(desk.window, &desk.view, |workspace, _, _| {
            workspace.destination == crate::workspace::Destination::Screens
        });
        assert!(is_back);
        assert_eq!(desk.tab(), "shell");
    });
}

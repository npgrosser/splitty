//! The explorer chooses, moves, names and transfers files.
use super::*;
use gpui_kit::{
    point, px, ClipboardEntry, ClipboardItem, ExternalPaths, FileDropEvent, Modifiers, MouseButton,
    Pixels, Point,
};
use splitty_client_core::capability;
use splitty_client_core::document::entries::{Action, Outcome, Refused, Step};
use splitty_client_core::document::folders::Kind;
use splitty_client_core::document::tree::{Entry, Tree};
use splitty_client_core::document::{FolderAnswer, FolderAsk, FolderRequest};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(super) const ALL: [&str; 3] = [
    capability::VIEWER_FILES,
    capability::VIEWER_TREES,
    capability::UPLOAD_EXACT,
];

/// The explorer of `/srv` on a service with these capabilities.
pub(super) fn with_explorer(capabilities: &[&str], run: impl FnOnce(&mut Viewer)) {
    with_trusted_viewer("/srv", |v| {
        v.window.update(|_, cx| {
            v.view.update(cx, |view, _| {
                let model = view.model.as_mut().unwrap();
                let source = model.lifecycle_token().source_id();
                model.ui_test_capabilities(source, capabilities);
            })
        });
        open_folder(v);
        run(v);
    });
}

fn answers<T>(v: &mut Viewer<'_>, pick: impl Fn(&Command) -> Option<T>) -> Option<T> {
    v.draw();
    std::iter::from_fn(|| v.sent.try_recv().ok()).find_map(|command| pick(command.kind()))
}

/// The next request about the entries of a folder. Nothing has any of the
/// names that are looked at meanwhile.
pub(super) fn asked(v: &mut Viewer<'_>) -> Option<FolderRequest> {
    for _ in 0..50 {
        v.draw();
        while let Ok(command) = v.sent.try_recv() {
            match command.kind() {
                Command::AskFolder(request) => return Some((**request).clone()),
                Command::ReadViewer {
                    media: Some(media), ..
                } => {
                    if let Some(reply) = &media.reply {
                        reply.try_send(Err("not_found".into())).unwrap();
                    }
                }
                _ => {}
            }
        }
    }
    None
}

pub(super) fn arranges(v: &mut Viewer<'_>) -> (Action, FolderRequest) {
    let request = asked(v).expect("a request");
    match &request.ask {
        FolderAsk::Arrange(action) => (action.clone(), request.clone()),
        other => panic!("{other:?}"),
    }
}

pub(super) fn does(
    v: &mut Viewer<'_>,
    request: &FolderRequest,
    answer: Result<FolderAnswer, &str>,
) {
    let answer = answer.map_err(str::to_owned);
    request.reply.try_send(answer).unwrap();
    v.draw();
}

pub(super) fn step(from: Option<&str>, to: &str) -> Step {
    Step {
        from: from.map(str::to_owned),
        to: to.into(),
    }
}

pub(super) fn outcome(done: Vec<Step>, failed: &[(&str, &str)]) -> FolderAnswer {
    let refused = failed.iter().map(|(path, code)| Refused {
        path: (*path).into(),
        code: (*code).into(),
    });
    FolderAnswer::Arranged(Outcome {
        done,
        failed: refused.collect(),
    })
}

pub(super) fn notices(v: &mut Viewer<'_>) -> Vec<String> {
    v.window.update(|_, cx| v.view.read(cx).ui_test_notices())
}

pub(super) fn place(v: &mut Viewer<'_>, selector: &'static str) -> Point<Pixels> {
    let bounds = v.window.debug_bounds(selector);
    bounds.unwrap_or_else(|| panic!("{selector}")).center()
}

pub(super) fn click_with(v: &mut Viewer<'_>, selector: &'static str, held: Modifiers) {
    let at = place(v, selector);
    v.window.simulate_click(at, held);
    v.draw();
}

fn goes_over(v: &mut Viewer<'_>, selector: &'static str) {
    let at = place(v, selector);
    v.window.simulate_mouse_move(at, None, Modifiers::default());
    v.draw();
}

fn rests_for_a_tooltip(v: &mut Viewer<'_>) -> bool {
    v.window.executor().advance_clock(Duration::from_secs(1));
    v.draw();
    v.is_shown("folder-tooltip")
}

fn opens_menu(v: &mut Viewer<'_>, selector: &'static str) {
    let at = place(v, selector);
    let none = Modifiers::default();
    v.window.simulate_mouse_down(at, MouseButton::Right, none);
    v.window.simulate_mouse_up(at, MouseButton::Right, none);
    v.draw();
}

/// Take a row up and hold it over something.
pub(super) fn drags(v: &mut Viewer<'_>, from: &'static str, to: &'static str) -> Point<Pixels> {
    let (from, to) = (place(v, from), place(v, to));
    let none = Modifiers::default();
    v.window.simulate_mouse_down(from, MouseButton::Left, none);
    for at in [from + point(px(9.), px(0.)), to - point(px(1.), px(0.)), to] {
        v.window.simulate_mouse_move(at, MouseButton::Left, none);
        v.draw();
    }
    to
}

pub(super) fn drops(v: &mut Viewer<'_>, at: Point<Pixels>) {
    let none = Modifiers::default();
    v.window.simulate_mouse_up(at, MouseButton::Left, none);
    v.draw();
}

/// Files of the system over something in the window.
fn holds_files(v: &mut Viewer<'_>, paths: &[PathBuf], over: &'static str) -> Point<Pixels> {
    let position = place(v, over);
    let paths = ExternalPaths(paths.iter().cloned().collect());
    v.window
        .simulate_event(FileDropEvent::Entered { position, paths });
    v.draw();
    position
}

fn drops_files(v: &mut Viewer<'_>, paths: &[PathBuf], over: &'static str) {
    let position = holds_files(v, paths, over);
    v.window.simulate_event(FileDropEvent::Submit { position });
    v.draw();
}

/// Keys whose requests the test looks at.
pub(super) fn keys(v: &mut Viewer<'_>, keys: &str) {
    v.window.simulate_keystrokes(keys);
    v.draw();
}

#[test]
fn chosen_files_move_into_a_folder_and_back() {
    with_explorer(&ALL, |v| {
        v.click("folder-row-a.md");
        let held = v.window.update(|_, cx| Modifiers::secondary_key(cx));
        click_with(v, "folder-row-b.html", held);
        while v.sent.try_recv().is_ok() {}

        let at = drags(v, "folder-row-b.html", "folder-row-src");
        assert!(v.is_shown("folder-drop-hint"));
        drops(v, at);
        assert!(!v.is_shown("folder-drop-hint"));
        let (action, request) = arranges(v);
        let expected = Action::Move {
            entries: vec!["/srv/a.md".into(), "/srv/b.html".into()],
            directory: "/srv/src".into(),
        };
        assert_eq!(action, expected);
        let moved = [
            step(Some("/srv/a.md"), "/srv/src/a.md"),
            step(Some("/srv/b.html"), "/srv/src/b.html"),
        ];
        does(v, &request, Ok(outcome(moved.into(), &[])));
        assert_eq!(notices(v), ["Moved 2 items to src|"]);
        // The list is read again, and the preview stays with its file.
        let read = folder_read(v);
        assert_eq!(read.target.path().as_deref(), Some("/srv"));
        listed(v, read, &["src", ".env"]);
        assert!(v.is_shown("folder-preview") && !v.is_shown("folder-row-a.md"));
        let preview = folder_read(v);
        assert_eq!(preview.target.path().as_deref(), Some("/srv/src/a.md"));

        v.click("file-notice-Undo");
        let (action, request) = arranges(v);
        // The last one comes first.
        let expected = Action::Move {
            entries: vec!["/srv/src/b.html".into(), "/srv/src/a.md".into()],
            directory: "/srv".into(),
        };
        assert_eq!(action, expected);
        let back = vec![step(Some("/srv/src/a.md"), "/srv/a.md")];
        let taken = [("/srv/src/b.html", "exists")];
        does(v, &request, Ok(outcome(back, &taken)));
        let told = notices(v);
        assert_eq!(
            told,
            [
                "Moved a.md to srv|",
                "Not everything was moved back|b.html: Something else has this name"
            ]
        );
    });
}

#[test]
fn a_folder_takes_neither_itself_nor_what_is_in_it() {
    with_explorer(&ALL, |v| {
        // Nothing changes by a drop where the entry already is.
        for to in ["folder-row-b.html", "folder-row-src"] {
            let at = drags(v, "folder-row-src", to);
            assert!(!v.is_shown("folder-drop-hint"), "{to}");
            drops(v, at);
            assert!(asked(v).is_none(), "{to}");
        }
        // The button above the list stands for the parent folder.
        let at = drags(v, "folder-row-a.md", "folder-up");
        assert!(v.is_shown("folder-drop-hint"));
        drops(v, at);
        let (action, request) = arranges(v);
        let expected = Action::Move {
            entries: vec!["/srv/a.md".into()],
            directory: "/".into(),
        };
        assert_eq!(action, expected);
        does(
            v,
            &request,
            Ok(outcome(vec![], &[("/srv/a.md", "read_only")])),
        );
        // It does not open under the pointer that has just taken it up.
        let at = drags(v, "folder-row-src", "folder-row-src");
        v.window.executor().advance_clock(Duration::from_secs(1));
        v.draw();
        drops(v, at);
        assert!(v.is_shown("folder-row-src") && asked(v).is_none());
    });
}

#[test]
fn a_folder_opens_under_a_drag_that_rests_on_it() {
    for moves_on in [true, false] {
        with_explorer(&ALL, |v| {
            let at = drags(v, "folder-row-a.md", "folder-row-src");
            v.window
                .executor()
                .advance_clock(Duration::from_millis(600));
            v.draw();
            assert!(v.is_shown("folder-row-a.md"), "not yet");
            v.window
                .executor()
                .advance_clock(Duration::from_millis(200));
            v.draw();
            let read = folder_read(v);
            assert_eq!(read.target.path().as_deref(), Some("/srv/src"));
            listed(v, read, &["deep.rs"]);
            let over = at + point(px(0.), px(1.));
            if moves_on {
                let none = Modifiers::default();
                v.window.simulate_mouse_move(over, MouseButton::Left, none);
                v.draw();
            }
            assert!(v.is_shown("folder-drop-hint"));
            drops(v, over);
            let (action, _) = arranges(v);
            let expected = Action::Move {
                entries: vec!["/srv/a.md".into()],
                directory: "/srv/src".into(),
            };
            assert_eq!(action, expected);
        });
    }
}

#[test]
fn a_file_gets_another_name_in_its_row() {
    with_explorer(&ALL, |v| {
        opens_menu(v, "folder-row-a.md");
        v.click("folder-menu-Rename");
        assert!(v.is_shown("folder-rename"));
        // The ending stays unless the user changes it.
        v.window.simulate_input("notes");
        keys(v, "enter");
        let (action, request) = arranges(v);
        let expected = Action::Rename {
            path: "/srv/a.md".into(),
            name: "notes.md".into(),
        };
        assert_eq!(action, expected);
        let taken = outcome(vec![], &[("/srv/a.md", "exists")]);
        does(v, &request, Ok(taken));
        assert!(v.is_shown("folder-new-error") && v.is_shown("folder-rename"));
        v.window.simulate_input("2");
        v.draw();
        assert!(!v.is_shown("folder-new-error"));
        keys(v, "enter");
        let (_, request) = arranges(v);
        let done = vec![step(Some("/srv/a.md"), "/srv/notes2.md")];
        does(v, &request, Ok(outcome(done, &[])));
        assert!(!v.is_shown("folder-rename"));
        assert_eq!(notices(v), ["Renamed a.md to notes2.md|"]);
        let read = folder_read(v);
        listed(v, read, &["src", "b.html", "notes2.md"]);

        // F2 names what is chosen, and Escape leaves it as it is.
        keys(v, "f2");
        assert!(v.is_shown("folder-rename"));
        keys(v, "escape");
        assert!(!v.is_shown("folder-rename") && asked(v).is_none());

        // A name that the list would hide shows all the same.
        keys(v, "f2");
        v.window.simulate_input(".notes");
        keys(v, "enter");
        let (_, request) = arranges(v);
        let done = vec![step(Some("/srv/notes2.md"), "/srv/.notes.md")];
        does(v, &request, Ok(outcome(done, &[])));
        let read = folder_read(v);
        listed(v, read, &["src", ".notes.md", "b.html"]);
        assert!(v.is_shown("folder-row-.notes.md"));
    });
}

#[test]
fn a_recent_file_is_known_by_its_new_name() {
    with_explorer(&ALL, |v| {
        preview_file(v, b"notes");
        keys(v, "f2");
        v.window.simulate_input("plan");
        keys(v, "enter");
        let (_, request) = arranges(v);
        let done = vec![step(Some("/srv/b.html"), "/srv/plan.html")];
        does(v, &request, Ok(outcome(done, &[])));
        keys(v, "ctrl-e");
        assert!(v.is_shown("recent-row-0-plan.html"));
        assert!(!v.is_shown("recent-row-1-b.html"));
    });
}

#[test]
fn a_menu_is_about_what_is_under_the_pointer() {
    with_explorer(&ALL, |v| {
        opens_menu(v, "folder-row-src");
        assert!(v.is_shown("folder-menu-Terminal") && v.is_shown("folder-menu-UploadFiles"));
        assert!(!v.is_shown("folder-menu-NewFolder"));
        v.click("folder-menu-Copy");
        let copied = |v: &mut Viewer<'_>| {
            let item = v.window.read_from_clipboard();
            item.and_then(|item| item.text()).unwrap_or_default()
        };
        assert_eq!(copied(v), "/srv/src");

        // All that are chosen, if it is one of them.
        v.click("folder-row-a.md");
        click_with(v, "folder-row-b.html", Modifiers::shift());
        opens_menu(v, "folder-row-a.md");
        assert!(!v.is_shown("folder-menu-Rename"));
        v.click("folder-menu-Copy");
        assert_eq!(copied(v), "/srv/a.md\n/srv/b.html");
        keys(v, "secondary-a");
        opens_menu(v, "folder-row-src");
        v.click("folder-menu-Copy");
        assert_eq!(copied(v), "/srv/src\n/srv/a.md\n/srv/b.html");

        // Beside the rows it is the folder itself.
        v.click("folder-new");
        v.click("folder-menu-NewFolder");
        v.window.simulate_input("docs");
        keys(v, "enter");
        let (action, _) = arranges(v);
        let expected = Action::CreateFolder {
            directory: "/srv".into(),
            name: "docs".into(),
            existing: false,
        };
        assert_eq!(action, expected);
    });
}

/// The pointer comes, and the right button goes down before the row has said
/// its name.
#[test]
fn a_tooltip_does_not_cover_the_menu() {
    with_explorer(&ALL, |v| {
        let comes = |v: &mut Viewer<'_>| {
            goes_over(v, "folder-row-a.md");
            goes_over(v, "folder-row-src");
        };
        comes(v);
        assert!(rests_for_a_tooltip(v));
        comes(v);
        opens_menu(v, "folder-row-src");
        assert!(!rests_for_a_tooltip(v) && v.is_shown("folder-menu-Download"));
        keys(v, "escape");
        assert!(!v.is_shown("folder-menu-Download"));
        comes(v);
        assert!(rests_for_a_tooltip(v));
    });
}

#[test]
fn a_menu_does_nothing_once_its_entry_has_gone() {
    with_explorer(&ALL, |v| {
        for stays in [true, false] {
            v.click("folder-refresh");
            let read = folder_read(v);
            opens_menu(v, "folder-row-src");
            let names = ["a.md", "src"];
            listed(v, read, &names[..1 + usize::from(stays)]);
            v.click("folder-menu-Terminal");
            let opened = answers(v, |command| match command {
                Command::TabInFolder { directory, .. } => Some(directory.clone()),
                _ => None,
            });
            assert_eq!(opened.as_deref(), stays.then_some("/srv/src"));
        }
    });
}

#[test]
fn the_keys_go_on_from_what_is_chosen() {
    let choose = |v: &mut Viewer<'_>, row| {
        let held = v.window.update(|_, cx| Modifiers::secondary_key(cx));
        click_with(v, row, held);
    };
    with_explorer(&ALL, |v| {
        choose(v, "folder-row-a.md");
        keys(v, "shift-down");
        opens_menu(v, "folder-row-a.md");
        v.click("folder-menu-Copy");
        let copied = v.window.read_from_clipboard().and_then(|it| it.text());
        assert_eq!(copied.as_deref(), Some("/srv/a.md\n/srv/b.html"));
        // Several do not open at once.
        while v.sent.try_recv().is_ok() {}
        keys(v, "enter");
        let is_read = |command: &Command| matches!(command, Command::ReadViewer { .. });
        assert!(answers(v, |command| is_read(command).then_some(())).is_none());

        keys(v, "escape");
        choose(v, "folder-row-a.md");
        keys(v, "down");
        let next = folder_read(v).target;
        assert_eq!(next.name.as_deref(), Some("b.html"));
    });
    with_explorer(&ALL, |v| {
        choose(v, "folder-row-src");
        keys(v, "enter");
        assert_eq!(folder_read(v).target.directory, "/srv/src");
    });
}

#[test]
fn an_older_service_is_asked_for_none_of_it() {
    with_explorer(&[], |v| {
        opens_menu(v, "folder-row-a.md");
        assert!(v.is_shown("folder-menu-Download") && !v.is_shown("folder-menu-Rename"));
        keys(v, "escape");
        opens_menu(v, "folder-row-src");
        assert!(!v.is_shown("folder-menu-Download") && !v.is_shown("folder-menu-UploadFiles"));
        keys(v, "escape");
        let at = drags(v, "folder-row-a.md", "folder-row-src");
        assert!(!v.is_shown("folder-drop-hint"));
        drops(v, at);
        let file = PathBuf::from("/nowhere/a.txt");
        drops_files(v, &[file], "folder-row-src");
        keys(v, "f2");
        assert!(!v.is_shown("folder-rename") && asked(v).is_none());
    });
}

/// A folder of this computer with a file in it and one below.
fn local(root: &Path) -> PathBuf {
    let docs = root.join("docs");
    std::fs::create_dir_all(docs.join("more")).unwrap();
    std::fs::write(docs.join("a.txt"), "one").unwrap();
    std::fs::write(docs.join("more/b.txt"), "two").unwrap();
    docs
}

/// The folders and files that the service is sent, each with its name there.
fn takes_upload(v: &mut Viewer<'_>) -> Vec<String> {
    let mut taken = Vec::new();
    while let Some(request) = asked(v) {
        let answer = match &request.ask {
            FolderAsk::Arrange(Action::CreateFolder {
                directory,
                name,
                existing,
            }) => {
                let path = format!("{directory}/{name}");
                taken.push(format!("{path}/ {existing}"));
                Ok(outcome(vec![step(None, &path)], &[]))
            }
            FolderAsk::Upload(part) => {
                let head = part.head.as_ref().expect("small files");
                let path = format!("{}/{}", head.directory, head.name);
                taken.push(format!("{path} {:?}", head.exact.replaces));
                Ok(FolderAnswer::Stored(path))
            }
            other => panic!("{other:?}"),
        };
        does(v, &request, answer);
    }
    taken.sort();
    taken
}

#[test]
fn dropped_files_go_into_the_folder_under_the_pointer() {
    let root = tempfile::tempdir().unwrap();
    let docs = local(root.path());
    with_explorer(&ALL, |v| {
        holds_files(v, std::slice::from_ref(&docs), "folder-row-src");
        assert!(v.is_shown("folder-drop-hint"));
        drops_files(v, std::slice::from_ref(&docs), "folder-row-src");
        let request = asked(v).expect("a look at what is there");
        assert!(matches!(&request.ask, FolderAsk::Tree(path) if path == "/srv/src/docs"));
        does(v, &request, Err("not_found"));
        assert!(!v.is_shown("folder-transfer-replace"), "nothing to ask");
        assert!(v.is_shown("folder-transfer-cancel"));
        assert_eq!(
            takes_upload(v),
            [
                "/srv/src/docs/ true",
                "/srv/src/docs/a.txt None",
                "/srv/src/docs/more/ true",
                "/srv/src/docs/more/b.txt None",
            ]
        );
        assert_eq!(notices(v), ["Uploaded 2 files to src|"]);
        assert!(!v.is_shown("folder-transfer"));

        // The list loses the folder while the files are held over it. They do
        // not go into the one that is under the pointer then.
        while v.sent.try_recv().is_ok() {}
        v.click("folder-refresh");
        let read = folder_read(v);
        let position = holds_files(v, std::slice::from_ref(&docs), "folder-row-src");
        listed(v, read, &["a.md"]);
        assert!(!v.is_shown("folder-row-src") && v.is_shown("folder-drop-hint"));
        v.window.simulate_event(FileDropEvent::Submit { position });
        let request = asked(v).expect("a look at what is there");
        assert!(matches!(&request.ask, FolderAsk::Tree(path) if path == "/srv/src/docs"));
    });
}

/// Where the worker has no room for another command just then.
#[test]
fn the_service_is_told_of_an_upload_that_is_cancelled() {
    let root = tempfile::tempdir().unwrap();
    let docs = local(root.path());
    with_explorer(&ALL, |v| {
        drops_files(v, &[docs.join("a.txt")], "folder-list");
        let request = asked(v).expect("the file");
        let FolderAsk::Upload(part) = &request.ask else {
            panic!("{:?}", request.ask)
        };
        v.window.update(|_, cx| {
            let view = v.view.read(cx);
            let source = view.selected_model().unwrap().source_token();
            let other = || Command::CancelFileStore {
                request_id: uuid::Uuid::new_v4(),
            };
            while view
                .commands
                .try_send(WorkerCommand::new(source, other()))
                .is_ok()
            {}
        });
        v.click("folder-transfer-cancel");
        let told = asked(v).expect("the end");
        assert!(matches!(told.ask, FolderAsk::CancelUpload(id) if id == part.id));
    });
}

#[test]
fn files_are_also_pasted_and_chosen_in_a_dialog() {
    let root = tempfile::tempdir().unwrap();
    let docs = local(root.path());
    let goes_to = |v: &mut Viewer<'_>, folder: &str| {
        let request = asked(v).expect("a look at what is there");
        let path = format!("{folder}/docs");
        assert!(matches!(&request.ask, FolderAsk::Tree(it) if *it == path));
        does(v, &request, Err("not_found"));
        assert_eq!(takes_upload(v).len(), 4);
    };
    with_explorer(&ALL, |v| {
        let paths = ExternalPaths([docs.clone()].into_iter().collect());
        let copied = ClipboardItem {
            entries: vec![ClipboardEntry::ExternalPaths(paths)],
        };
        v.window.update(|_, cx| cx.write_to_clipboard(copied));
        v.click("folder-row-a.md");
        while v.sent.try_recv().is_ok() {}
        keys(v, "secondary-v");
        goes_to(v, "/srv");

        opens_menu(v, "folder-row-src");
        v.click("folder-menu-UploadFiles");
        v.window.simulate_path_prompt_response(|options| {
            assert!(options.files && options.multiple && !options.directories);
            Some(vec![docs.clone()])
        });
        goes_to(v, "/srv/src");
    });
}

#[test]
fn a_folder_is_downloaded_as_one_and_says_what_it_lacks() {
    let root = tempfile::tempdir().unwrap();
    with_explorer(&ALL, |v| {
        v.window.update(|_, cx| {
            v.view.update(cx, |view, _| {
                view.explorers.downloads = Some(root.path().into());
            })
        });
        let tree = |incomplete| {
            Ok(FolderAnswer::Tree(Tree {
                entries: vec![Entry {
                    path: "empty".into(),
                    kind: Kind::Folder,
                    size: 0,
                    version: None,
                }],
                left_out: 2,
                incomplete,
            }))
        };
        for incomplete in [true, false] {
            opens_menu(v, "folder-row-src");
            v.click("folder-menu-Download");
            let request = asked(v).expect("all that is in it");
            assert!(matches!(&request.ask, FolderAsk::Tree(path) if path == "/srv/src"));
            assert!(v.is_shown("folder-transfer"));
            does(v, &request, tree(incomplete));
            assert!(!v.is_shown("folder-transfer"));
            assert_eq!(root.path().join("src/empty").is_dir(), !incomplete);
        }
        let saved = format!(
            "Saved src|{}\n2 links or special files left out",
            root.path().display()
        );
        let failed = "src was not downloaded|There are too many files for one transfer";
        assert_eq!(notices(v), [failed, &saved]);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    });
}

#[test]
fn a_drop_over_files_asks_once_and_keeps_to_the_answer() {
    let root = tempfile::tempdir().unwrap();
    let docs = local(root.path());
    let there = || {
        Ok(FolderAnswer::Tree(Tree {
            entries: vec![Entry {
                path: "a.txt".into(),
                kind: Kind::File,
                size: 3,
                version: Some("f-1".into()),
            }],
            ..Default::default()
        }))
    };
    for (answer, expected, says) in [
        (
            "folder-transfer-replace",
            vec![
                "/srv/docs/ true",
                "/srv/docs/a.txt Some(\"f-1\")",
                "/srv/docs/more/ true",
                "/srv/docs/more/b.txt None",
            ],
            "Uploaded 2 files to srv|",
        ),
        (
            "folder-transfer-keep-both",
            vec![
                "/srv/docs (2)/ false",
                "/srv/docs (2)/a.txt None",
                "/srv/docs (2)/more/ true",
                "/srv/docs (2)/more/b.txt None",
            ],
            "Uploaded 2 files to srv|",
        ),
        (
            "folder-transfer-skip",
            vec![
                "/srv/docs/ true",
                "/srv/docs/more/ true",
                "/srv/docs/more/b.txt None",
            ],
            "Uploaded 1 file to srv|1 file skipped",
        ),
        ("folder-transfer-cancel", vec![], ""),
    ] {
        with_explorer(&ALL, |v| {
            drops_files(v, std::slice::from_ref(&docs), "folder-list");
            let request = asked(v).expect("a look at what is there");
            does(v, &request, there());
            assert!(asked(v).is_none(), "{answer} comes first");
            v.click(answer);
            assert_eq!(takes_upload(v), expected, "{answer}");
            let says = (!says.is_empty()).then(|| says.to_owned());
            assert_eq!(notices(v), says.into_iter().collect::<Vec<_>>(), "{answer}");
            assert!(!v.is_shown("folder-transfer"));
        });
    }
}

/// Above a few names the question lists them, and says each one as a whole.
#[test]
fn a_question_shows_every_file_it_is_about() {
    let root = tempfile::tempdir().unwrap();
    let docs = root.path().join("docs");
    std::fs::create_dir(&docs).unwrap();
    let names = (1..=4).map(|n| format!("{}{n}.txt", "long-".repeat(40)));
    let there = names.map(|name| {
        std::fs::write(docs.join(&name), "new").unwrap();
        Entry {
            path: name,
            kind: Kind::File,
            size: 3,
            version: Some("f-1".into()),
        }
    });
    let there = Tree {
        entries: there.collect(),
        ..Default::default()
    };
    with_explorer(&ALL, |v| {
        drops_files(v, std::slice::from_ref(&docs), "folder-list");
        let request = asked(v).expect("a look at what is there");
        does(v, &request, Ok(FolderAnswer::Tree(there)));
        assert!(v.is_shown("folder-transfer-replace"));
        for row in [
            "folder-transfer-taken-0",
            "folder-transfer-taken-1",
            "folder-transfer-taken-2",
            "folder-transfer-taken-3",
        ] {
            goes_over(v, row);
            assert!(rests_for_a_tooltip(v), "{row}");
        }
    });
}

#[test]
fn a_transfer_that_ends_with_the_connection_is_told() {
    let root = tempfile::tempdir().unwrap();
    let docs = local(root.path());
    with_explorer(&ALL, |v| {
        drops_files(v, &[docs], "folder-list");
        let request = asked(v).expect("a look at what is there");
        drop(request);
        v.draw();
        assert!(!v.is_shown("folder-transfer"));
        assert_eq!(
            notices(v),
            ["docs was not uploaded|The connection was interrupted"]
        );
    });
}

#[test]
fn a_terminal_gets_the_path_of_an_entry() {
    with_explorer(&ALL, |v| {
        let terminal = v.window.update(|_, cx| {
            let pane = v.view.read(cx).panes.values().next().unwrap();
            pane.terminal.clone()
        });
        v.click("folder-refresh");
        let read = folder_read(v);
        listed(v, read, &["it's here.md"]);
        drags(v, "folder-row-it's here.md", "folder-row-it's here.md");
        let at = v.window.update(|_, cx| {
            terminal.update(cx, |terminal, cx| {
                let shown = terminal.presentation(cx).expect("measured terminal");
                shown.bounds().center()
            })
        });
        let none = Modifiers::default();
        v.window.simulate_mouse_move(at, MouseButton::Left, none);
        v.draw();
        assert!(v.window.update(|_, cx| cx.has_active_drag()), "{at:?}");
        while v.sent.try_recv().is_ok() {}
        drops(v, at);
        let typed = answers(v, |command| match command {
            Command::Input { bytes, .. } => Some(String::from_utf8(bytes.clone()).unwrap()),
            _ => None,
        });
        assert_eq!(typed.as_deref(), Some("'/srv/it'\"'\"'s here.md'"));
        assert!(v
            .window
            .update(|window, cx| terminal.read(cx).has_focus(window)));
    });
}

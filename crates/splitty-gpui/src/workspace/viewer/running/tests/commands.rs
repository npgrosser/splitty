//! The commands for files: in the explorer that has the focus, from the
//! terminal beside it, and where there is none.
use super::changes::{answer, list, question};
use super::files::{
    arranges, asked, click_with, does, drags, drops, keys, notices, outcome, step, with_explorer,
    ALL,
};
use super::*;
use crate::workspace::command_tests::{attached_model, open_chat, Cli};
use crate::workspace::KeyCommand;
use futures::FutureExt as _;
use gpui_kit::Modifiers;
use serde_json::json;
use splitty_client_core::capability;
use splitty_client_core::document::changes::Status;
use splitty_client_core::document::entries::Action;
use splitty_client_core::document::{FolderAsk, WritePlace};
use splitty_client_core::native_workspace::{CheckoutQuestion, Choices, Worktree};
use std::time::Duration;
use KeyCommand::*;

/// Carries out a command, and returns what the window says about it.
fn runs(v: &mut Viewer<'_>, command: KeyCommand) -> String {
    while v.sent.try_recv().is_ok() {}
    v.window.update(|window, cx| {
        v.view.update(cx, |view, cx| {
            view.status.clear();
            view.run_command(command, window, cx);
        })
    });
    v.draw();
    v.window.update(|_, cx| v.view.read(cx).status.clone())
}

fn says(v: &mut Viewer<'_>, commands: &[KeyCommand], said: &str) {
    for command in commands {
        assert_eq!(runs(v, *command), said, "{command:?}");
    }
}

/// The keyboard is in the terminal beside the explorer.
fn in_terminal(v: &mut Viewer<'_>) {
    v.press_modded("shift-left");
    assert!(v.types_into_terminal());
}

/// Chooses a row beside what is chosen. A plain click goes into a folder.
fn chooses(v: &mut Viewer<'_>, row: &'static str) {
    let held = v.window.update(|_, cx| Modifiers::secondary_key(cx));
    click_with(v, row, held);
}

fn lists_only_changed(v: &mut Viewer<'_>) -> bool {
    !v.is_shown("folder-new")
}

/// viewer-panes, Commands For Files (From the terminal beside it).
#[test]
fn a_command_acts_in_the_explorer_beside_the_terminal() {
    with_explorer(&ALL, |v| {
        in_terminal(v);
        says(v, &[RenameFile, Download], "Choose a file or folder first");
        assert!(v.types_into_terminal());

        assert_eq!(runs(v, NewFolder), "");
        v.window.simulate_input("docs");
        keys(v, "enter");
        let (action, request) = arranges(v);
        let expected = Action::CreateFolder {
            directory: "/srv".into(),
            name: "docs".into(),
            existing: false,
        };
        assert_eq!(action, expected);
        let made = outcome(vec![step(None, "/srv/docs")], &[]);
        does(v, &request, Ok(made));

        in_terminal(v);
        // The field stays for whoever asks twice.
        for _ in 0..2 {
            assert_eq!(runs(v, NewFile), "");
        }
        v.window.simulate_input("new.rs");
        v.window.simulate_keystrokes("enter");
        v.draw();
        let written =
            std::iter::from_fn(|| v.sent.try_recv().ok()).find_map(|command| {
                match command.kind() {
                    Command::WriteViewer(write) => Some(write.place.clone()),
                    _ => None,
                }
            });
        let Some(WritePlace::New(target)) = written else {
            panic!("a new file");
        };
        assert_eq!(target.path().as_deref(), Some("/srv/new.rs"));
        keys(v, "escape");

        // What was chosen there is what they are about.
        v.click("folder-row-a.md");
        in_terminal(v);
        assert_eq!(runs(v, RenameFile), "");
        assert!(v.is_shown("folder-rename"));
        v.window.simulate_input("notes");
        keys(v, "enter");
        let (action, _) = arranges(v);
        let expected = Action::Rename {
            path: "/srv/a.md".into(),
            name: "notes.md".into(),
        };
        assert_eq!(action, expected);
    });
}

#[test]
fn files_come_and_go_by_command() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("a.txt"), "one").unwrap();
    with_explorer(&ALL, |v| {
        chooses(v, "folder-row-src");
        let paths = [root.path().join("a.txt")];
        for (command, are_folders) in [(UploadFiles, false), (UploadFolder, true)] {
            in_terminal(v);
            assert_eq!(runs(v, command), "");
            v.window.simulate_path_prompt_response(|options| {
                assert_eq!(
                    (options.files, options.directories),
                    (!are_folders, are_folders)
                );
                Some(paths.to_vec())
            });
            // Into the folder in view, whatever is chosen there.
            let request = asked(v).expect("the file");
            let FolderAsk::Upload(part) = &request.ask else {
                panic!("{:?}", request.ask)
            };
            assert_eq!(part.head.as_ref().unwrap().directory, "/srv");
            does(v, &request, Err("read_only"));
        }
        v.window.update(|_, cx| {
            v.view.update(cx, |view, _| {
                view.explorers.downloads = Some(root.path().into());
            })
        });
        in_terminal(v);
        assert_eq!(runs(v, Download), "");
        let request = asked(v).expect("all that is in it");
        assert!(matches!(&request.ask, FolderAsk::Tree(path) if path == "/srv/src"));
    });
}

/// A file in a pane of its own is saved as its button does.
#[test]
fn the_file_of_the_focused_pane_is_downloaded() {
    with_viewer("/srv/a.md", |v| {
        v.arrive("f-1", "text");
        v.press_modded("shift-right");
        assert_eq!(runs(v, Download), "");
        assert!(v.window.did_prompt_for_new_path());
        v.window.simulate_new_path_selection(|_| None);
        in_terminal(v);
        let all = [
            NewFile,
            NewFolder,
            RenameFile,
            Download,
            UploadFiles,
            UploadFolder,
            ChangedFilesOnly,
        ];
        says(v, &all, "Open a file explorer first");
        says(
            v,
            &[UndoMove],
            "Nothing was moved or renamed in this window",
        );
    });
}

/// viewer-panes, Commands For Files (Two explorers in view).
#[test]
fn several_explorers_need_a_choice() {
    with_explorer(&ALL, |v| {
        v.click("folder-row-a.md");
        let slot = |id: &str| json!({"type":"slot","id":id,"paneIds":[id],"activePaneId":id});
        let folder = |id: &str, path: &str| {
            json!({"id":id,"role":"viewer","viewer":{
                "source":{"kind":"file","path":path},"revision":3}})
        };
        let screen = json!({"type":"mux.screen_snapshot","screen":{
            "id":"work","revision":7,"floating":no_floats(),
            "root":{"type":"split","id":"split","axis":"horizontal","sizes":[1,1,1],
                "children":[slot("p0"), slot("p1"), slot("p2")]},
            "panes":{"p0":{"id":"p0","sessionId":"s0"},
                "p1":folder("p1", "/srv"), "p2":folder("p2", "/etc")},
            "sessions":{"s0":{"id":"s0","status":"running"}}
        }});
        v.change_screen(screen);
        v.read_of(
            "p2",
            ViewerContent::Failed {
                code: "not_a_file".into(),
                error: String::new(),
            },
        );
        in_terminal(v);
        let several = "Click into one of the file explorers first";
        says(v, &[RenameFile, Download, NewFolder], several);
        assert!(asked(v).is_none());
        // The one with the focus is meant.
        v.press_modded("shift-right");
        assert_eq!(runs(v, RenameFile), "");
        assert!(v.is_shown("folder-rename"));
    });
}

#[test]
fn a_command_says_why_it_cannot_be_carried_out() {
    with_explorer(&[], |v| {
        v.click("folder-row-a.md");
        let all = [NewFolder, RenameFile, UploadFiles, UploadFolder];
        let older = "The Splitty on that computer is too old for this";
        says(v, &all, older);
        chooses(v, "folder-row-src");
        says(v, &[Download], older);
        says(
            v,
            &[ChangedFilesOnly],
            "Git knows nothing about this folder",
        );
    });
    with_explorer(&ALL, |v| {
        let (read, _) = question(v);
        let changed = [("a.md", Status::Modified), ("gone.rs", Status::Deleted)];
        answer(v, &read, list(&changed));
        in_terminal(v);
        assert_eq!(runs(v, ChangedFilesOnly), "");
        assert!(lists_only_changed(v));
        let all = [NewFile, NewFolder, UploadFiles, UploadFolder];
        let changed = "Only changed files are listed. Show all files first";
        says(v, &all, changed);
        v.click("folder-row-gone.rs");
        says(v, &[RenameFile], changed);
        says(v, &[Download], "This file is deleted");
        assert_eq!(runs(v, ChangedFilesOnly), "");
        assert!(!lists_only_changed(v));
        v.click("folder-row-a.md");
        chooses(v, "folder-row-b.html");
        says(v, &[RenameFile], "Choose only one file or folder");
    });
}

/// viewer-panes, Commands For Files (Take back later, Take back without a
/// folder in view).
#[test]
fn a_move_is_taken_back_after_its_notice_has_gone() {
    with_explorer(&ALL, |v| {
        let at = drags(v, "folder-row-a.md", "folder-row-src");
        drops(v, at);
        let (_, request) = arranges(v);
        let moved = vec![step(Some("/srv/a.md"), "/srv/src/a.md")];
        does(v, &request, Ok(outcome(moved.clone(), &[])));
        assert_eq!(notices(v), ["Moved a.md to src|"]);
        v.window
            .update(|_, cx| v.view.update(cx, |view, cx| view.forget_arranged(cx)));

        let back = |from: &str, to: &str| Action::Move {
            entries: vec![from.into()],
            directory: to.into(),
        };
        in_terminal(v);
        assert_eq!(runs(v, UndoMove), "");
        let (action, request) = arranges(v);
        assert_eq!(action, back("/srv/src/a.md", "/srv"));
        // The machine does not answer: there is still something to take back.
        does(v, &request, Err("disconnected"));
        assert_eq!(
            notices(v),
            ["Not everything was moved back|The connection was interrupted"]
        );

        // Without an explorer there is nothing to do it with.
        let folder = v.window.update(|_, cx| {
            v.view.update(cx, |view, _| {
                let entry = view.viewers.values_mut().next().unwrap();
                entry.folder.take()
            })
        });
        let first = "Open the folder again to undo this";
        says(v, &[UndoMove, UndoMove], first);
        v.window.update(|_, cx| {
            v.view.update(cx, |view, _| {
                let entry = view.viewers.values_mut().next().unwrap();
                entry.folder = folder;
            })
        });
        assert_eq!(runs(v, UndoMove), "");
        let (action, request) = arranges(v);
        assert_eq!(action, back("/srv/src/a.md", "/srv"));
        let done = vec![step(Some("/srv/src/a.md"), "/srv/a.md")];
        does(v, &request, Ok(outcome(done, &[])));
        let told = notices(v);
        assert_eq!(told.last().unwrap(), "Moved a.md to srv|");

        // Once more, and it is moved again.
        assert_eq!(runs(v, UndoMove), "");
        let (action, request) = arranges(v);
        assert_eq!(action, back("/srv/a.md", "/srv/src"));
        does(v, &request, Ok(outcome(moved, &[])));
        let told = notices(v);
        assert_eq!(told.last().unwrap(), "Moved a.md to src|");

        // Something has its old name now. It can be tried again later.
        for _ in 0..2 {
            assert_eq!(runs(v, UndoMove), "");
            let (action, request) = arranges(v);
            assert_eq!(action, back("/srv/src/a.md", "/srv"));
            let taken = [("/srv/src/a.md", "exists")];
            does(v, &request, Ok(outcome(vec![], &taken)));
        }
    });
}

/// The assistant can be closed while it waits for the end of a move.
#[test]
fn a_move_comes_to_its_end_also_when_nobody_waits_for_it() {
    with_explorer(&ALL, |v| {
        let moves = Action::Move {
            entries: vec!["/srv/a.md".into()],
            directory: "/srv/src".into(),
        };
        let ends = v.window.update(|_, cx| {
            v.view.update(cx, |view, cx| {
                let explorer = view.viewers.keys().next().unwrap().clone();
                view.arrange_by_path(&explorer, vec![moves], cx).unwrap()
            })
        });
        let (_, request) = arranges(v);
        drop(ends);
        let moved = vec![step(Some("/srv/a.md"), "/srv/src/a.md")];
        does(v, &request, Ok(outcome(moved, &[])));
        assert_eq!(notices(v), ["Moved a.md to src|"]);
        assert_eq!(runs(v, UndoMove), "");
        let (action, _) = arranges(v);
        let back = Action::Move {
            entries: vec!["/srv/src/a.md".into()],
            directory: "/srv".into(),
        };
        assert_eq!(action, back);
    });
}

/// What waits for a list ends where the user leaves the explorer. To take a move
/// back needs no explorer in view, as its notice does not.
#[test]
fn an_explorer_out_of_view_loads_nothing_and_still_takes_back() {
    with_explorer(&ALL, |v| {
        let at = drags(v, "folder-row-a.md", "folder-row-src");
        drops(v, at);
        let (_, request) = arranges(v);
        let moved = vec![step(Some("/srv/a.md"), "/srv/src/a.md")];
        does(v, &request, Ok(outcome(moved, &[])));

        while v.sent.try_recv().is_ok() {}
        let mut begins = v.view.update(v.window, |view, cx| {
            let explorer = view.viewers.keys().next().unwrap().clone();
            let names = vec!["a.md".to_owned()];
            view.download_named(&explorer, "/srv/src".into(), names, cx)
        });
        let read = folder_read(v);
        assert_eq!(read.target.directory, "/srv/src");
        let mut behind = screen_in(9, "/srv");
        behind["screen"]["root"] = json!({"type": "slot", "id": "left",
            "paneIds": ["p0", "p1"], "activePaneId": "p0"});
        v.change_screen(behind);
        assert!(!v.is_shown("folder-row-src"));
        v.window
            .executor()
            .advance_clock(Duration::from_millis(100));
        v.draw();
        let began = (&mut begins).now_or_never();
        let unseen = "The file explorer is not in view any more";
        assert_eq!(began, Some(Err(unseen.to_owned())));
        assert!(asked(v).is_none());

        assert_eq!(runs(v, UndoMove), "");
        let (action, _) = arranges(v);
        let back = Action::Move {
            entries: vec!["/srv/src/a.md".into()],
            directory: "/srv".into(),
        };
        assert_eq!(action, back);
    });
}

/// What the window asks its service to open.
fn opens(v: &mut Viewer<'_>) -> Vec<String> {
    let sent = std::iter::from_fn(|| v.sent.try_recv().ok());
    sent.filter_map(|command| match command.kind() {
        Command::OpenFile {
            path, pane, tab, ..
        } => Some(format!("file {path} from {pane} {tab:?}")),
        Command::OpenDiff {
            directory,
            base,
            pane,
            ..
        } => Some(format!("review {directory} {base:?} from {pane}")),
        Command::SetComparison { base, pane, .. } => Some(format!("compare {base:?} in {pane}")),
        _ => None,
    })
    .collect()
}

fn copied(v: &mut Viewer<'_>) -> String {
    let item = v.window.update(|_, cx| cx.read_from_clipboard());
    item.and_then(|item| item.text()).unwrap_or_default()
}

/// The same pane in a screen as the service sends it, where a pane of a file has
/// the folder that holds the path.
fn screen_in(revision: u64, path: &str) -> serde_json::Value {
    let mut told = screen(revision, path);
    let screen = &mut told["screen"];
    screen["panes"]["p1"]["viewer"]["revision"] = 3.into();
    screen["sessions"]["s0"]["cwd"] = "/home/shop".into();
    let parent = path.rsplit_once('/').unwrap().0;
    screen["panes"]["p1"]["cwd"] = match parent {
        "" => "/".into(),
        parent => parent.into(),
    };
    told
}

/// viewer-panes, The Folder Of A Pane (An explorer that has gone elsewhere).
#[test]
fn a_command_takes_the_folder_that_the_pane_shows() {
    with_explorer(&ALL, |v| {
        v.change_screen(screen_in(4, "/srv"));
        let takes = |v: &mut Viewer<'_>, folder: &str, pane: &str| {
            assert_eq!(runs(v, ReviewChanges), "");
            assert_eq!(opens(v), [format!("review {folder} None from {pane}")]);
            assert_eq!(runs(v, FileExplorer), "");
            assert_eq!(opens(v), [format!("file {folder} from {pane} Last")]);
            assert_eq!(runs(v, CopyWorkingDirectory), "");
            assert_eq!(copied(v), folder);
        };
        v.click("folder-row-a.md");
        takes(v, "/srv", "p1");
        v.click("folder-row-src");
        takes(v, "/srv/src", "p1");
        in_terminal(v);
        takes(v, "/home/shop", "p0");
    });
    with_trusted_viewer("/srv/docs/a.md", |v| {
        v.change_screen(screen_in(4, "/srv/docs/a.md"));
        v.arrive("f-1", "text");
        v.press_modded("shift-right");
        assert_eq!(runs(v, ReviewChanges), "");
        assert_eq!(opens(v), ["review /srv/docs None from p1"]);
    });
}

/// Ctrl+F filters the list of an explorer and searches a text that is edited.
/// The command does the same from the palette.
#[test]
fn find_filters_an_explorer() {
    with_explorer(&ALL, |v| {
        v.click("folder-row-a.md");
        let filters = |v: &mut Viewer<'_>| {
            v.window.update(|window, cx| {
                let view = v.view.read(cx);
                view.folder_filter_focused(window, cx)
            })
        };
        assert!(!filters(v));
        assert_eq!(runs(v, Find), "");
        assert!(filters(v));
        v.window.simulate_input("b.h");
        v.draw();
        assert!(!v.is_shown("folder-row-a.md") && v.is_shown("folder-row-b.html"));
        // And back, as with the key.
        assert_eq!(runs(v, Find), "");
        assert!(!filters(v) && v.is_shown("folder-row-a.md"));
    });
}

/// The question about what there is to compare with.
fn asks_to_compare(v: &mut Viewer<'_>, folder: &str) -> CheckoutQuestion {
    assert_eq!(runs(v, CompareBranch), "");
    let sent = std::iter::from_fn(|| v.sent.try_recv().ok());
    let question = { sent }.find_map(|command| match command.kind() {
        Command::AskCheckout(question) => Some(question.clone()),
        _ => None,
    });
    let question = question.expect("a question");
    let CheckoutQuestion::Choices { directory, .. } = &question else {
        panic!("{question:?}");
    };
    assert_eq!(directory, folder);
    question
}

/// Answers it, and takes what is found by typing.
fn takes(v: &mut Viewer<'_>, question: CheckoutQuestion, typed: &str) -> Vec<String> {
    let CheckoutQuestion::Choices { reply, .. } = question else {
        panic!("{question:?}");
    };
    let found = Choices {
        branches: ["develop", "fix/a"].map(Into::into).into(),
        worktrees: vec![Worktree {
            path: "/w/next".into(),
            branch: Some("feat/next".into()),
        }],
    };
    reply.try_send(Ok(found)).unwrap();
    v.draw();
    assert!(v.is_shown("palette-panel"));
    v.window.simulate_input(typed);
    v.draw();
    v.window.simulate_keystrokes("enter");
    v.draw();
    assert!(!v.is_shown("palette-panel"));
    opens(v)
}

fn compares_with(v: &mut Viewer<'_>, folder: &str, typed: &str) -> Vec<String> {
    let question = asks_to_compare(v, folder);
    takes(v, question, typed)
}

/// viewer-panes, Commands For Files (Compare from a chat): the same from a
/// terminal, an explorer and a review.
#[test]
fn any_pane_is_compared_with_a_branch_or_worktree() {
    let knows = [capability::BRANCH_CHANGES];
    with_explorer(&knows, |v| {
        v.change_screen(screen_in(4, "/srv"));
        in_terminal(v);
        let opened = compares_with(v, "/home/shop", "develop");
        assert_eq!(opened, ["review /home/shop Some(\"develop\") from p0"]);
        in_terminal(v);
        let opened = compares_with(v, "/home/shop", "next");
        assert_eq!(opened, ["review /w/next None from p0"]);

        // The shell goes elsewhere while the list is open. That is about where it
        // was.
        in_terminal(v);
        let question = asks_to_compare(v, "/home/shop");
        let mut elsewhere = screen_in(5, "/srv");
        elsewhere["screen"]["sessions"]["s0"]["cwd"] = "/home/elsewhere".into();
        v.change_screen(elsewhere);
        let opened = takes(v, question, "develop");
        assert_eq!(opened, ["review /home/shop Some(\"develop\") from p0"]);

        // The marks of an explorer begin there, and its review with them.
        v.click("folder-row-a.md");
        assert!(compares_with(v, "/srv", "develop").is_empty());
        assert_eq!(runs(v, ReviewChanges), "");
        assert_eq!(opens(v), ["review /srv Some(\"develop\") from p1"]);
        let opened = compares_with(v, "/srv", "next");
        assert_eq!(opened, ["review /w/next None from p1"]);
        let question = asks_to_compare(v, "/srv");
        v.view.update(v.window, |view, cx| {
            let explorer = view.viewers.keys().next().unwrap().clone();
            view.folder_location(&explorer, "/srv/src".into(), true, cx);
        });
        assert!(takes(v, question, "fix").is_empty());
        let status = v.view.read_with(v.window, |view, _| view.status.clone());
        assert_eq!(status, "The folder has changed; open the list again");

        // A review shows it itself.
        let mut review = screen(8, "/w/fix");
        review["screen"]["panes"]["p1"]["viewer"]["source"] = json!({"kind": "text",
            "title": "Branch changes", "diff": {"directory": "/w/fix"}, "branch": true});
        v.change_screen(review);
        v.press_modded("shift-right");
        let opened = compares_with(v, "/w/fix", "develop");
        assert_eq!(opened, ["compare Some(\"develop\") in p1"]);
    });
    with_explorer(&[], |v| {
        in_terminal(v);
        let older = "The Splitty on that computer is too old for this";
        says(v, &[CompareBranch], older);
        assert!(!v.is_shown("palette-panel"));
    });
}

/// viewer-panes, The Folder Of A Pane (An agent in a worktree) and Commands For
/// Files (Compare from a chat).
#[test]
fn a_chat_stands_for_the_folder_of_its_agent() {
    with_view(|window, view| {
        let mut model = attached_model();
        let source = model.lifecycle_token().source_id();
        model.ui_test_reviews(source);
        model.ui_test_capabilities(source, &[capability::BRANCH_CHANGES]);
        let mut sent = setup(window, &view, model);
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut sent, &mut cli);
        let tree = "/w/app/.worktrees/fix";
        window.update(|window, cx| {
            let works = |frame: &mut splitty_client_core::agent::Frame| {
                frame.sessions[0].cwd = Some(tree.into());
            };
            panel.update(cx, |panel, cx| panel.frame_fixture(works, window, cx));
            window.draw(cx).clear(cx);
        });
        let v = &mut Viewer {
            window,
            view,
            sent,
            settings: 0,
            verify_inline: false,
        };
        assert_eq!(runs(v, ReviewChanges), "");
        assert_eq!(opens(v), [format!("review {tree} None from p0")]);
        assert_eq!(runs(v, FileExplorer), "");
        assert_eq!(opens(v), [format!("file {tree} from p0 Last")]);
        assert_eq!(runs(v, CopyWorkingDirectory), "");
        assert_eq!(copied(v), tree);
        let opened = compares_with(v, tree, "develop");
        assert_eq!(opened, [format!("review {tree} Some(\"develop\") from p0")]);
    });
}

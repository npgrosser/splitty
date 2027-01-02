//! Changes since the last commit, in a file's tab and in the explorer.
use super::*;
use crate::workspace::viewer::changes::Mode;
use splitty_client_core::document::changes::{Changed, FileChange, FolderChanges, Fork, Status};
use splitty_client_core::document::ChangesRead;
use splitty_client_core::external_links::Place;
use splitty_client_core::native_workspace::{ChangesData, FolderData};
use splitty_client_core::workspace::diff::{Since, Standing};
use std::time::Duration;

const PATCH: &str = "diff --git a/main.rs b/main.rs\nindex 1..2 100644\n--- a/main.rs\n+++ b/main.rs\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n";

fn asked(v: &mut Viewer<'_>) -> Vec<(ChangesRead, Option<String>)> {
    v.window
        .update(|_, cx| v.view.update(cx, |view, cx| view.sync_viewers(cx)));
    std::iter::from_fn(|| v.sent.try_recv().ok())
        .filter_map(|command| match command.kind() {
            Command::ReadChanges {
                read, if_version, ..
            } => Some((read.clone(), if_version.clone())),
            _ => None,
        })
        .collect()
}

pub(super) fn question(v: &mut Viewer<'_>) -> (ChangesRead, Option<String>) {
    let mut asked = asked(v);
    assert_eq!(asked.len(), 1, "one question");
    asked.remove(0)
}

pub(super) fn answer(v: &mut Viewer<'_>, read: &ChangesRead, result: Result<ChangesData, &str>) {
    v.read(ViewerContent::Changes {
        id: read.id,
        result: result.map_err(str::to_owned),
    });
}

fn change(version: &str, status: Status, patch: Option<&str>) -> Result<ChangesData, &'static str> {
    Ok(ChangesData::File {
        version: version.into(),
        change: FileChange {
            status,
            patch: patch.map(str::to_owned),
        },
    })
}

fn mode(v: &mut Viewer<'_>) -> Mode {
    v.window.update(|_, cx| {
        let view = v.view.read(cx);
        let key = view.selected_model().unwrap().pane_key("p1");
        view.viewer_mode(&key)
    })
}

#[test]
fn a_file_is_compared_with_the_last_commit_beside_its_source() {
    with_trusted_viewer("/srv/main.rs", |v| {
        v.arrive("f-1", "one\nTWO\nthree\n");
        assert!(!v.is_shown("viewer-mode-source"), "nothing to choose yet");
        let (read, known) = question(v);
        assert!(read.target.is_none() && known.is_none());
        assert_eq!(read.document.as_deref(), Some("f-1"));
        assert!(asked(v).is_empty(), "one question at a time");
        answer(v, &read, change("g-1", Status::Modified, Some(PATCH)));
        assert_eq!(mode(v), Mode::Document);
        assert!(v.is_shown("viewer-change-1"));
        assert!(!v.is_shown("viewer-change-0") && !v.is_shown("viewer-change-2"));

        // The mark leads to the change, and a number there to the line.
        v.click("viewer-change-1");
        assert_eq!(mode(v), Mode::Changes);
        assert!(v.is_shown("diff-Old-6") && !v.is_shown("source-text-1"));
        v.click("diff-Old-6");
        let selection = |v: &mut Viewer<'_>| {
            v.window.update(|_, cx| {
                let view = v.view.read(cx);
                let key = view.selected_model().unwrap().pane_key("p1");
                view.viewer_selection(&key, cx)
            })
        };
        assert!(
            selection(v).is_none(),
            "the removed line is not in the file"
        );
        v.click("diff-layout");
        v.click("diff-New-7");
        let target = selection(v).expect("a line of the file");
        assert_eq!((target.quote.as_str(), target.start_line), ("TWO", 2));
        assert!(target.diff.is_none());

        // It is asked again later, and at once for a new version. What was
        // asked for an earlier one is not shown.
        v.window.executor().advance_clock(Duration::from_secs(6));
        let (again, known) = question(v);
        assert_eq!(known.as_deref(), Some("g-1"));
        v.arrive("f-2", "one\ntwo\nthree\n");
        let (next, _) = question(v);
        assert_eq!(next.document.as_deref(), Some("f-2"));
        answer(v, &again, change("g-late", Status::New, None));
        assert_eq!(mode(v), Mode::Changes);
        answer(v, &next, Err("changed"));
        assert_eq!(mode(v), Mode::Changes, "the last answer stands meanwhile");
        assert!(asked(v).is_empty());
        v.window.executor().advance_clock(REREAD);
        let (next, _) = question(v);
        answer(v, &next, change("g-2", Status::Unchanged, None));
        assert_eq!(mode(v), Mode::Document);
        assert!(!v.is_shown("viewer-change-1") && !v.is_shown("viewer-mode-changes"));

        // A file outside a repository is asked about once per version.
        v.arrive("f-3", "one\n");
        let (next, _) = question(v);
        answer(v, &next, Err("not_a_repository"));
        v.window.executor().advance_clock(Duration::from_secs(60));
        assert!(asked(v).is_empty());
        assert!(!v.is_shown("viewer-status"));
        v.arrive("f-4", "one\n");
        let (next, _) = question(v);
        answer(v, &next, Err("git"));
        assert!(v.is_shown("viewer-status"), "a failure is said");
    });
}

/// viewer-panes, Opening A File At A Place: a line comes into sight in what the
/// pane shows, and in the source where the changes do not hold it.
#[test]
fn a_place_is_shown_in_the_changes_or_else_in_the_source() {
    with_trusted_viewer("/srv/main.rs", |v| {
        v.arrive("f-1", &format!("one\nTWO\nthree\n{}", "more\n".repeat(200)));
        let (read, _) = question(v);
        answer(v, &read, change("g-1", Status::Modified, Some(PATCH)));
        v.click("viewer-mode-changes");
        for (line, shown, chosen) in [
            (2, Mode::Changes, None),
            (150, Mode::Document, Some((149, 149))),
        ] {
            leads_to(v, line);
            assert_eq!(mode(v), shown, "line {line}");
            assert_eq!(place(v), (false, false, chosen), "line {line}");
        }

        // The comparison with a new version comes after that.
        v.click("viewer-mode-changes");
        v.arrive("f-2", "zero\none\nTWO\nthree\n");
        leads_to(v, 3);
        assert_eq!(mode(v), Mode::Changes);
        assert_eq!(place(v), (true, false, None));
        let (read, _) = question(v);
        let patch = PATCH.replace("@@ -1,3 +1,3 @@\n", "@@ -1,3 +1,4 @@\n+zero\n");
        answer(v, &read, change("g-2", Status::Modified, Some(&patch)));
        v.draw();
        assert_eq!(mode(v), Mode::Changes);
        assert_eq!(place(v), (false, false, None));
    });
    // What comes before the first file of a patch is in the source only.
    with_trusted_viewer("/srv/update.patch", |v| {
        v.arrive("f-1", &format!("From: a\nSubject: b\n\n{PATCH}"));
        leads_to(v, 9);
        assert_eq!(place(v), (false, false, None));
        leads_to(v, 2);
        assert_eq!(place(v), (false, true, Some((1, 1))));
    });
}

/// A link in the document of `p1` leads to a line of it.
fn leads_to(v: &mut Viewer<'_>, line: usize) {
    v.window.update(|_, cx| {
        v.view.update(cx, |view, cx| {
            let key = view.selected_model().unwrap().pane_key("p1");
            view.show_place(&key, Place::Lines(line, line), cx)
        })
    });
    v.draw();
}

/// Whether the window still waits to show a place, whether the source is in
/// front by choice, and the lines chosen in it.
fn place(v: &mut Viewer<'_>) -> (bool, bool, Option<(usize, usize)>) {
    v.window.update(|_, cx| {
        let view = v.view.read(cx);
        let entry = view.viewers.values().next().unwrap();
        (view.awaited_place.is_some(), entry.show_source, entry.lines)
    })
}

#[test]
fn an_earlier_versions_changes_lead_to_no_line_of_the_next() {
    with_trusted_viewer("/srv/main.rs", |v| {
        v.arrive("f-1", "one\nTWO\nthree\n");
        let (read, _) = question(v);
        answer(v, &read, change("g-1", Status::Modified, Some(PATCH)));
        v.click("viewer-mode-changes");
        v.arrive("f-2", "zero\none\nTWO\nthree\n");
        assert_eq!(mode(v), Mode::Changes, "no flicker until the answer");
        question(v);
        v.click("diff-New-7");
        let lines = |v: &mut Viewer<'_>| {
            v.window
                .update(|_, cx| v.view.read(cx).viewers.values().next().unwrap().lines)
        };
        assert_eq!(lines(v), None);
        v.click("viewer-mode-source");
        assert!(!v.is_shown("viewer-change-1"));

        // Nothing can be compared with what is no text.
        v.click("viewer-mode-changes");
        v.arrive("f-3", "\0binary");
        assert_eq!(mode(v), Mode::Document);
        assert!(!v.is_shown("viewer-mode-changes") && asked(v).is_empty());
    });
}

#[test]
fn a_preview_written_on_before_its_comparison_is_read_again() {
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        let (read, _) = question(v);
        answer(v, &read, list(&[("a.md", Status::Modified)]));
        v.click("folder-changed");
        v.click("folder-row-a.md");
        previewed(v, "/srv/a.md", "f-1", "one\ntwo\nthree\n");
        let (read, _) = question(v);
        answer(v, &read, Err("changed"));
        previewed(v, "/srv/a.md", "f-2", "one\nTWO\nthree\n");
        v.window.executor().advance_clock(REREAD);
        let (read, _) = question(v);
        assert_eq!(read.document.as_deref(), Some("f-2"));
        answer(v, &read, change("g-1", Status::Modified, Some(PATCH)));
        assert_eq!(mode(v), Mode::Changes);

        // Deleted meanwhile: its last copy is shown instead of a wait.
        v.click("folder-refresh");
        let listing = folder_read(v);
        listed(v, listing, &["a.md", "b.html"]);
        let (read, _) = asked(v)
            .into_iter()
            .find(|(read, _)| read.target.as_ref().unwrap().name.is_none())
            .expect("the folder is compared again");
        answer(
            v,
            &read,
            list(&[("a.md", Status::Modified), ("b.html", Status::Modified)]),
        );
        v.click("folder-row-b.html");
        previewed(v, "/srv/b.html", "f-3", "last words\n");
        let (read, _) = question(v);
        assert!(!v.is_shown("source-text-0"));
        answer(v, &read, Err("changed"));
        let check = folder_read(v);
        v.read(ViewerContent::Folder {
            id: check.id,
            result: Err("not_found".into()),
        });
        assert!(v.is_shown("folder-stale") && v.is_shown("source-text-0"));
        v.window.executor().advance_clock(Duration::from_secs(60));
        assert!(asked(v).is_empty());
    });
}

#[test]
fn a_file_in_the_folder_can_be_read_whatever_its_mark_says() {
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        let (read, _) = question(v);
        answer(v, &read, list(&[("a.md", Status::Deleted)]));
        v.click("folder-row-a.md");
        previewed(v, "/srv/a.md", "f-1", "back again\n");
        assert!(v.is_shown("viewer-save-copy"));
    });
}

#[test]
fn rendered_markdown_has_its_source_and_its_changes_beside_it() {
    with_trusted_viewer("/srv/main.md", |v| {
        v.arrive("f-1", "one\nTWO\nthree\n");
        let (read, _) = question(v);
        answer(v, &read, change("g-1", Status::Modified, Some(PATCH)));
        for (button, expected) in [
            ("viewer-mode-source", Mode::Source),
            ("viewer-mode-changes", Mode::Changes),
            ("viewer-mode-document", Mode::Document),
        ] {
            v.click(button);
            assert_eq!(mode(v), expected);
        }
        // Finding shows the source until it ends.
        v.click("viewer-mode-changes");
        v.press_modded("shift-right");
        v.press_modded("f");
        if v.is_shown("file-find") {
            assert_eq!(mode(v), Mode::Source);
            v.click("viewer-mode-changes");
            assert!(!v.is_shown("file-find"));
        }
        assert_eq!(mode(v), Mode::Changes);
    });
}

#[test]
fn an_older_service_is_not_asked_for_changes() {
    with_viewer("/srv/main.rs", |v| {
        // Preferred while the host still had a newer service.
        v.window.update(|_, cx| {
            v.view.update(cx, |view, cx| {
                view.sync_viewers(cx);
                view.viewers.values_mut().next().unwrap().show_changes = true;
            })
        });
        v.arrive("f-1", "one\n");
        assert!(asked(v).is_empty());
        v.draw();
        assert!(v.is_shown("source-text-0") && !v.is_shown("viewer-mode-source"));
    });
}

#[test]
fn the_source_of_code_says_nothing_about_the_next_document() {
    with_trusted_viewer("/srv/main.rs", |v| {
        v.arrive("f-1", "one\nTWO\nthree\n");
        let (read, _) = question(v);
        answer(v, &read, change("g-1", Status::Modified, Some(PATCH)));
        v.click("viewer-mode-changes");
        v.click("viewer-mode-source");
        v.change_source(4, "/srv/next.md");
        v.arrive("f-2", "# Next");
        assert_eq!(mode(v), Mode::Document);
    });
}

pub(super) fn list(entries: &[(&str, Status)]) -> Result<ChangesData, &'static str> {
    list_of(entries, Standing::default())
}

fn list_of(entries: &[(&str, Status)], standing: Standing) -> Result<ChangesData, &'static str> {
    Ok(ChangesData::Folder(
        FolderChanges {
            entries: entries
                .iter()
                .map(|(path, status)| Changed {
                    path: (*path).into(),
                    status: *status,
                })
                .collect(),
            incomplete: false,
            standing,
        }
        .into(),
    ))
}

/// The preview that was asked for arrives.
fn previewed(v: &mut Viewer<'_>, path: &str, version: &str, text: &str) {
    let read = folder_read(v);
    assert_eq!(read.target.path().as_deref(), Some(path));
    let document = splitty_client_core::document::Document::ui_test_chunk(version, text.as_bytes());
    v.read(ViewerContent::Folder {
        id: read.id,
        result: Ok(FolderData::Preview(document.into())),
    });
}

#[test]
fn the_explorer_marks_changes_and_goes_through_the_changed_files() {
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        let (read, _) = question(v);
        let target = read.target.clone().unwrap();
        assert_eq!((target.directory.as_str(), target.name), ("/srv", None));
        assert!(
            !v.is_shown("folder-changed"),
            "not known to be a repository"
        );
        answer(
            v,
            &read,
            list(&[
                ("a.md", Status::Modified),
                ("src/deep/main.rs", Status::Modified),
                ("src/gone.rs", Status::Deleted),
                ("src/new.rs", Status::New),
            ]),
        );
        // This service knows no comparisons of a branch.
        assert!(!v.is_shown("folder-checkout"));
        assert!(v.is_shown("folder-sign-M") && v.is_shown("folder-sign-•"));
        assert!(!v.is_shown("folder-sign-D"));

        v.click("folder-changed");
        assert!(!v.is_shown("folder-row-b.html"));
        for row in ["folder-row-a.md", "folder-row-src/gone.rs"] {
            assert!(v.is_shown(row), "{row}");
        }

        // Going through them shows the changes, once they are known.
        v.click("folder-row-src/deep/main.rs");
        previewed(v, "/srv/src/deep/main.rs", "f-1", "one\nTWO\nthree\n");
        let (read, _) = question(v);
        let target = read.target.clone().unwrap();
        assert_eq!(target.path().as_deref(), Some("/srv/src/deep/main.rs"));
        assert_eq!(read.document.as_deref(), Some("f-1"));
        assert!(!v.is_shown("source-text-0"));
        answer(v, &read, change("g-1", Status::Modified, Some(PATCH)));
        assert!(v.is_shown("diff-New-7"));
        v.click("diff-layout");

        // A deleted file is only compared, a new one only shown.
        v.click("folder-row-src/gone.rs");
        let (read, _) = question(v);
        assert_eq!(read.document, None);
        assert_eq!(
            read.target.clone().unwrap().path().as_deref(),
            Some("/srv/src/gone.rs")
        );
        let gone = "diff --git a/src/gone.rs b/src/gone.rs\ndeleted file mode 100644\n--- a/src/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-last\n";
        answer(v, &read, change("g-2", Status::Deleted, Some(gone)));
        assert!(v.is_shown("diff-Old-5") && !v.is_shown("viewer-save-copy"));
        assert!(!v.is_shown("viewer-mode-source"), "there is no source");
        v.window.update(|_, cx| {
            let view = v.view.read(cx);
            let patch = view.viewers.values().next().unwrap().changes.patch();
            assert!(patch.unwrap().view.split, "the layout is kept");
        });
        v.click("folder-row-src/new.rs");
        previewed(v, "/srv/src/new.rs", "f-3", "new\n");
        let (read, _) = question(v);
        answer(v, &read, change("g-3", Status::New, None));
        assert!(v.is_shown("source-text-0") && v.is_shown("viewer-status"));

        // Another changed file before it leaves the chosen one chosen.
        v.click("folder-refresh");
        let read = folder_read(v);
        listed(v, read, &["src", "a.md", "b.html"]);
        let (read, _) = asked(v)
            .into_iter()
            .find(|(read, _)| read.target.as_ref().unwrap().name.is_none())
            .expect("the folder is compared again");
        let status = Status::Modified;
        answer(
            v,
            &read,
            list(&[
                ("a.md", status),
                ("b.html", status),
                ("src/new.rs", Status::New),
            ]),
        );
        v.window.update(|_, cx| {
            let view = v.view.read(cx);
            let folder = view.viewers.values().next().unwrap().folder.as_ref();
            assert_eq!(folder.unwrap().chosen_name(), Some("src/new.rs"));
        });

        // The whole folder again: its files as they are.
        v.click("folder-changed");
        assert!(v.is_shown("folder-row-b.html"));
        v.click("folder-row-a.md");
        previewed(v, "/srv/a.md", "f-4", "one\nTWO\nthree\n");
        let (read, _) = question(v);
        answer(v, &read, change("g-4", Status::Modified, Some(PATCH)));
        assert_eq!(mode(v), Mode::Document);

        // A refresh compares the folder and the file that has not changed.
        v.click("folder-refresh");
        let read = folder_read(v);
        listed(v, read, &["src", "a.md"]);
        let mut both = Vec::new();
        let check = std::iter::from_fn(|| v.sent.try_recv().ok())
            .find_map(|command| match command.kind() {
                Command::ReadViewer {
                    browse: Some(read), ..
                } => Some(read.clone()),
                Command::ReadChanges { read, .. } => {
                    both.push(read.clone());
                    None
                }
                _ => None,
            })
            .expect("the file is read");
        v.read(ViewerContent::Folder {
            id: check.id,
            result: Ok(FolderData::Unchanged),
        });
        both.extend(asked(v).into_iter().map(|(read, _)| read));
        let names: Vec<_> = both
            .iter()
            .map(|read| read.target.as_ref().unwrap().name.as_deref())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.contains(&None) && names.contains(&Some("a.md")));
        for read in &both {
            answer(v, read, Err("git"));
        }
        assert!(v.is_shown("folder-changed"), "a failure is said");
        assert!(!v.is_shown("folder-sign-M"));
    });
}

/// viewer-panes, Changes Since The Last Commit (Since the branch began).
#[test]
fn the_marks_of_a_folder_can_begin_where_its_branch_did() {
    let standing = |since: Option<&str>| Standing {
        branch: Some("fix".into()),
        since: since.map(|name| Since {
            name: name.into(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            ahead: 2,
            behind: 0,
        }),
        others: vec!["origin/main".into()],
    };
    let fork = |base: Option<&str>| {
        Some(Fork {
            base: base.map(Into::into),
        })
    };
    let committed = [("a.md", Status::Modified)];
    with_trusted_viewer("/srv", |v| {
        v.announce(&["branch-changes-v1"]);
        open_folder(v);
        let (read, _) = question(v);
        assert_eq!(read.since, None, "the last commit counts at first");
        assert!(
            !v.is_shown("folder-checkout"),
            "maybe there is no repository"
        );
        answer(v, &read, list_of(&[], standing(None)));
        assert!(v.is_shown("folder-checkout") && !v.is_shown("folder-sign-M"));

        // Everything on the branch is committed.
        v.choose("comparison-start", 1);
        let (read, _) = question(v);
        assert_eq!(read.since, fork(None));
        answer(v, &read, list_of(&committed, standing(Some("main"))));
        assert!(v.is_shown("folder-sign-M"));
        v.click("folder-changed");
        v.click("folder-row-a.md");
        previewed(v, "/srv/a.md", "f-1", "one\nTWO\nthree\n");
        let (read, _) = question(v);
        assert_eq!(read.since, fork(None));
        answer(v, &read, change("g-1", Status::Modified, Some(PATCH)));
        assert_eq!(mode(v), Mode::Changes);

        // Another start is another question about the file as well.
        v.choose("comparison-start", 2);
        let asked = asked(v);
        assert_eq!(asked.len(), 2);
        for (read, known) in &asked {
            assert_eq!(read.since, fork(Some("origin/main")));
            assert!(known.is_none());
        }
        answer(
            v,
            &asked[0].0,
            list_of(&committed, standing(Some("origin/main"))),
        );
        let opened = |v: &mut Viewer<'_>| {
            v.click("folder-review");
            let sent = std::iter::from_fn(|| v.sent.try_recv().ok());
            let mut opened = sent.filter_map(|command| match command.kind() {
                Command::OpenDiff {
                    directory, base, ..
                } => Some((directory.clone(), base.clone())),
                _ => None,
            });
            opened.next().expect("a review")
        };
        let review = ("/srv".to_owned(), Some("origin/main".to_owned()));
        assert_eq!(opened(v), review);

        // The choice and the line stay when another folder is shown or the host
        // has been away.
        v.click("folder-changed");
        v.click("folder-row-src");
        assert!(v.is_shown("folder-checkout"));
        let read = folder_read(v);
        listed(v, read, &["a.md"]);
        let (read, _) = question(v);
        assert_eq!(read.since, fork(Some("origin/main")));
        answer(v, &read, Err("revision"));
        assert!(v.is_shown("folder-checkout"), "a failure is said");
        v.window.update(|_, cx| {
            v.view.update(cx, |view, _| {
                let source = view.selected_model().unwrap().source_token();
                let entry = view.viewers.values_mut().next().unwrap();
                *entry = entry.renewed(source);
                assert_eq!(entry.start, fork(Some("origin/main")));
            })
        });
    });
}

#[test]
fn a_folder_outside_a_repository_offers_no_changes() {
    with_trusted_viewer("/srv", |v| {
        open_folder(v);
        let (read, _) = question(v);
        answer(v, &read, Err("busy"));
        assert!(asked(v).is_empty());
        v.window.executor().advance_clock(REREAD);
        let (read, _) = question(v);
        answer(v, &read, Err("not_a_repository"));
        assert!(!v.is_shown("folder-changed") && !v.is_shown("folder-checkout"));
        v.window.executor().advance_clock(Duration::from_secs(60));
        assert!(asked(v).is_empty());
    });
}

//! Comparisons of a branch: what the pane says about them, what else it can
//! compare with, and the files that the user has seen.
use super::*;
use gpui_kit::{px, size, Bounds, Pixels};
use serde_json::{json, Value};
use splitty_client_core::native_workspace::{CheckoutQuestion, Choices, Worktree};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// The record of a comparison of the branch in `/w/fix`.
fn record(revision: u64, base: Option<&str>) -> Value {
    let mut screen = screen(revision, "/w/fix");
    let mut diff = json!({"directory": "/w/fix"});
    if let Some(base) = base {
        diff["base"] = base.into();
    }
    screen["screen"]["panes"]["p1"]["viewer"]["source"] = json!({"kind": "text",
        "title": "Branch changes (fix)", "diff": diff, "branch": true});
    screen
}

fn heading(since: Option<(u32, u32)>) -> String {
    let since = since.map(|(ahead, behind)| {
        format!("Since: main {COMMIT}\nCommits: {ahead}\nBehind: {behind}\n")
    });
    format!(
        "Branch: fix/#1\n{}Other: origin/main\n",
        since.unwrap_or_default()
    )
}

fn file(name: &str, at: u32, line: &str) -> String {
    format!(
        "diff --git a/{name} b/{name}\nindex {at}1..{at}2 100644\n--- a/{name}\n+++ b/{name}\n\
         @@ -{at} +{at} @@\n-old\n+{line}\n"
    )
}

/// Runs `run` with such a comparison, at a service that knows them.
fn with_comparison(run: impl FnOnce(&mut Viewer)) {
    with_viewer("/w/fix", |v| {
        v.announce(&["branch-changes-v1"]);
        v.change_screen(record(4, None));
        run(v)
    });
}

/// A command that has to do with a comparison.
#[derive(Debug)]
enum Sent {
    /// The pane is to begin with this.
    Start(Option<String>),
    /// Another folder is to be compared as well.
    Open(String),
    Asked(CheckoutQuestion),
}

fn sent(v: &mut Viewer<'_>) -> Vec<Sent> {
    let sent = std::iter::from_fn(|| v.sent.try_recv().ok());
    sent.filter_map(|command| match command.kind() {
        Command::SetComparison { screen, pane, base } => {
            assert_eq!((screen.as_str(), pane.as_str()), ("work", "p1"));
            Some(Sent::Start(base.clone()))
        }
        Command::OpenDiff {
            pane,
            directory,
            base,
            ..
        } => {
            assert_eq!((pane.as_str(), base), ("p1", &None));
            Some(Sent::Open(directory.clone()))
        }
        Command::AskCheckout(question) => Some(Sent::Asked(question.clone())),
        _ => None,
    })
    .collect()
}

/// What the pane is to begin with from now on.
fn started(v: &mut Viewer<'_>) -> Option<String> {
    match <[Sent; 1]>::try_from(sent(v)) {
        Ok([Sent::Start(base)]) => base,
        other => panic!("{other:?}"),
    }
}

/// Opens the list of branches and worktrees, for which the service is asked.
fn open_list(v: &mut Viewer<'_>) {
    v.choose("comparison-start", 4);
    let asked = <[Sent; 1]>::try_from(sent(v));
    let Ok([Sent::Asked(CheckoutQuestion::Choices { directory, reply })]) = asked else {
        panic!("{asked:?}");
    };
    assert_eq!(directory, "/w/fix");
    let found = Choices {
        branches: ["fix/#1", "develop", "origin/develop"]
            .map(Into::into)
            .into(),
        worktrees: [("/w/next", "feat/next"), ("/w/app", "develop")]
            .map(|(path, branch)| Worktree {
                path: path.into(),
                branch: Some(branch.into()),
            })
            .into(),
    };
    reply.try_send(Ok(found)).unwrap();
    v.draw();
    assert!(v.is_shown("palette-panel"));
}

/// Takes what is found in it by typing.
fn take(v: &mut Viewer<'_>, typed: &str) {
    v.window.simulate_input(typed);
    v.draw();
    v.window.simulate_keystrokes("enter");
    v.draw();
    assert!(!v.is_shown("palette-panel"));
}

fn bounds(v: &mut Viewer<'_>, selector: &'static str) -> Bounds<Pixels> {
    v.window.debug_bounds(selector).expect(selector)
}

/// The places of the files that count as seen.
fn seen(v: &mut Viewer<'_>) -> Vec<usize> {
    v.window.update(|_, cx| {
        let entry = v.view.read(cx).viewers.values().next().unwrap();
        entry.diff.as_ref().unwrap().seen(&entry.seen).collect()
    })
}

/// viewer-panes, Reading diffs (Only what is not committed) and Comparisons
/// From A Branch (The nearest main branch).
#[test]
fn a_comparison_of_a_branch_can_begin_elsewhere() {
    with_comparison(|v| {
        // Its record alone says enough to change it.
        assert!(v.is_shown("comparison-start"));
        v.arrive(
            "1",
            &format!("{}{}", heading(Some((3, 2))), file("a", 1, "a")),
        );
        assert!(v.is_shown("comparison-branch") && v.is_shown("diff-facts"));
        sent(v);
        for (entry, base) in [(1, None), (2, Some("origin/main")), (3, Some("HEAD"))] {
            v.choose("comparison-start", entry);
            assert_eq!(started(v).as_deref(), base);
        }

        // A branch comes before the worktree that has it.
        open_list(v);
        take(v, "develop");
        assert_eq!(started(v).as_deref(), Some("develop"));
        open_list(v);
        take(v, "/w/next");
        let opened = sent(v);
        assert!(
            matches!(opened.as_slice(), [Sent::Open(folder)] if folder == "/w/next"),
            "{opened:?}"
        );

        // What the pane says follows the patch in view, not its record.
        v.change_screen(record(5, Some("HEAD")));
        v.arrive("2", &format!("{}{}", heading(None), file("a", 1, "a")));
        assert!(!v.is_shown("diff-facts"));

        // A process judges by what it has shown.
        let mut awaited = record(6, Some("HEAD"));
        awaited["screen"]["panes"]["p1"]["viewer"]["reviewWait"] =
            json!({"id": "w1", "title": "claude"});
        v.change_screen(awaited);
        sent(v);
        v.choose("comparison-start", 1);
        assert!(sent(v).is_empty());
    });
}

/// viewer-panes, Comparisons From A Branch (The host comes back): what is listed
/// is of the connection that was asked.
#[test]
fn a_list_from_before_the_host_was_away_starts_nothing() {
    with_view(|window, view| {
        let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
        let (screen, _) = model.ui_test_remote_terminal_fixture("vm1").unwrap();
        model.select(model.lifecycle_token(), &screen).unwrap();
        let host = screen.source_id();
        let local = model.local_source().source_token().source_id();
        let compares = move |view: &mut Workspace| {
            let model = view.model.as_mut().unwrap();
            for id in [local, host] {
                model.ui_test_capabilities(id, &["branch-changes-v1"]);
            }
        };
        let sent_commands = setup(window, &view, model);
        let v = &mut Viewer {
            window,
            view,
            sent: sent_commands,
            settings: 0,
            verify_inline: false,
        };
        let change = |v: &mut Viewer<'_>, change: &dyn Fn(&mut Workspace)| {
            let view = v.view.clone();
            v.window
                .update(|_, cx| view.update(cx, |view, _| change(view)));
        };
        change(v, &compares);
        v.change_screen(record(5, None));
        let patch = format!("{}{}", heading(Some((3, 2))), file("a", 1, "a"));
        v.arrive("1", &patch);
        sent(v);
        open_list(v);
        change(v, &move |view| {
            let model = view.model.as_mut().unwrap();
            model.ui_test_reconnecting(host).unwrap();
            model.ui_test_reached(host).unwrap();
        });
        change(v, &compares);
        v.change_screen(record(6, None));
        v.arrive("1", &patch);
        sent(v);
        take(v, "/w/next");
        assert!(sent(v).is_empty());
        v.window.update(|_, cx| {
            let status = &v.view.read(cx).status;
            assert!(status.contains("open the list again"), "{status}");
        });
        open_list(v);
        take(v, "develop");
        assert_eq!(started(v).as_deref(), Some("develop"));
    });
}

/// viewer-panes, Comparisons From A Branch (Everything is merged, No common
/// commit).
#[test]
fn a_comparison_without_changes_offers_the_other_main_branch() {
    with_comparison(|v| {
        v.arrive("1", &heading(Some((0, 4))));
        assert!(v.is_shown("comparison-unchanged"));
        sent(v);
        v.click("comparison-other-0");
        assert_eq!(started(v).as_deref(), Some("origin/main"));
        assert!(!v.is_shown("comparison-unreadable"));
        v.arrive("2", &format!("{}Unreadable: 1\n", heading(Some((0, 4)))));
        assert!(v.is_shown("comparison-unreadable"), "it is not clean");

        v.read(ViewerContent::Failed {
            code: "no_common_commit".into(),
            error: "x".into(),
        });
        v.click("comparison-instead");
        assert_eq!(started(v).as_deref(), Some("HEAD"));
        // Nothing smaller is left to show then.
        v.change_screen(record(5, Some("HEAD")));
        v.read(ViewerContent::Failed {
            code: "git_timeout".into(),
            error: "x".into(),
        });
        assert!(v.is_shown("comparison-start") && !v.is_shown("comparison-instead"));
    });
}

/// viewer-panes, Ticking Off Files (A second round, The start moves).
#[test]
fn a_tick_holds_as_long_as_the_changes_of_its_file() {
    with_comparison(|v| {
        let left_out = "diff --git a/c b/c\nNot shown: this file has more than 2 MiB of changes\n";
        let patch = |b: &str| {
            let files = [file("a", 1, "a"), file("b", 1, b), left_out.into()];
            format!("{}{}", heading(Some((1, 0))), files.concat())
        };
        v.arrive("1", &patch("b"));
        for tick in ["diff-seen-0", "diff-seen-1", "diff-seen-2"] {
            v.click(tick);
        }
        assert_eq!(seen(v), [0, 1], "nobody has seen what is left out");
        v.arrive("2", &patch("other"));
        assert_eq!(seen(v), [0]);

        // The comparison begins elsewhere, and other lines come before.
        let moved = [file("0", 1, "0"), file("a", 7, "a")].concat();
        v.arrive("3", &format!("{}{moved}", heading(Some((9, 0)))));
        assert_eq!(seen(v), [1]);
        v.click("diff-seen-1");
        assert!(seen(v).is_empty());
        // The same changes as before count as seen again after a failure.
        v.click("diff-seen-0");
        v.read(ViewerContent::Failed {
            code: "busy".into(),
            error: "x".into(),
        });
        v.arrive("4", &format!("{}{moved}", heading(Some((9, 0)))));
        assert_eq!(seen(v), [0]);
    });
}

#[test]
fn the_files_are_beside_the_patch_where_there_is_room() {
    with_comparison(|v| {
        let long = "n".repeat(100);
        v.arrive(
            "1",
            &format!(
                "{}{}{}diff --git a/src/{long} b/src/{long}\nindex 1..2 100644\nNot shown: x\n",
                heading(Some((1, 0))),
                file("src/a", 1, "a"),
                file("src/b", 1, "b")
            ),
        );
        v.window.simulate_resize(size(px(1900.), px(700.)));
        v.draw();
        let (files, patch) = (bounds(v, "diff-file-1"), bounds(v, "diff-layout"));
        assert!(files.right() < patch.left(), "{files:?} {patch:?}");
        let (file, left_out) = (bounds(v, "diff-file-2"), bounds(v, "diff-left-out-2"));
        assert!(left_out.right() <= file.right(), "{left_out:?} {file:?}");
        v.click("diff-file-1");
        v.window.simulate_resize(size(px(900.), px(700.)));
        v.draw();
        let (files, patch) = (bounds(v, "diff-file-1"), bounds(v, "diff-layout"));
        assert!(files.bottom() <= patch.top(), "{files:?} {patch:?}");
        v.click("diff-files");
        assert!(!v.is_shown("diff-file-1") && v.is_shown("diff-layout"));
    });
}

/// viewer-panes, Comparisons From A Branch (An earlier version reads the
/// workspace): a window that is newer than the service changes nothing there.
#[test]
fn without_the_capability_a_comparison_is_only_shown() {
    with_comparison(|v| {
        v.announce(&["viewer-diffs-v1"]);
        v.arrive("1", &heading(Some((0, 0))));
        assert!(!v.is_shown("comparison-other-0"));
        sent(v);
        v.choose("comparison-start", 1);
        assert!(sent(v).is_empty());
    });
}

use super::testing::{ask, Repo};
use super::*;
use splitty_core::mux::diff::Patch as Read;
use splitty_core::mux::diff::Since as Left;
use std::sync::Arc;

fn branch(directory: &Path, base: Option<&str>) -> Comparison {
    Comparison {
        directory: directory.to_str().unwrap().into(),
        base: base.map(str::to_owned),
        branch: true,
        ..Default::default()
    }
}

/// What a comparison of the branch in `directory` says and shows.
fn compared(directory: &Path, base: Option<&str>) -> Result<(Standing, String), Error> {
    let patch = ask(|| compare(&branch(directory, base)))?;
    let text = String::from_utf8(patch).unwrap();
    let (heading, _) = Heading::read(&text);
    assert!(heading.standing.is_valid());
    Ok((heading.standing, text))
}

fn since(standing: &Standing) -> Option<(&str, &str, u32, u32)> {
    let Left {
        name,
        commit,
        ahead,
        behind,
    } = standing.since.as_ref()?;
    Some((name, commit, *ahead, *behind))
}

/// The files of a patch with their added and removed lines.
fn files(text: &str) -> Vec<(String, usize, usize)> {
    let patch = Read::parse(text).unwrap_or_default();
    let counts =
        |file: &splitty_core::mux::diff::File| (file.name().to_owned(), file.added, file.removed);
    patch.files.iter().map(counts).collect()
}

fn listed(directory: &Path, since: Option<&Fork>) -> (Vec<(String, Status)>, Standing) {
    let directory = directory.to_str().unwrap();
    let changes = ask(|| folder_changes(directory, since)).unwrap();
    assert!(changes.valid_for(directory) && !changes.incomplete);
    let entries = changes.entries.into_iter();
    (
        entries.map(|entry| (entry.path, entry.status)).collect(),
        changes.standing,
    )
}

/// viewer-panes, Comparisons From A Branch (The nearest main branch, The other
/// branch goes on, Everything is merged).
#[test]
fn a_branch_is_compared_with_the_main_branch_that_it_left_last() {
    let repo = Repo::new();
    let root = &repo.root;
    // Another checkout publishes two commits. The local main has one of them.
    let first = repo.commit("published", "1\n");
    repo.git(&["update-ref", "refs/remotes/origin/main", "main"]);
    repo.git(&["checkout", "-q", "-b", "upstream"]);
    let second = repo.commit("published", "2\n");
    repo.git(&["update-ref", "refs/remotes/origin/main", "upstream"]);
    repo.git(&["checkout", "-q", "-b", "fix/#1-Übung"]);
    repo.commit("work", "work\n");
    let (standing, text) = compared(root, None).unwrap();
    assert_eq!(since(&standing), Some(("origin/main", &*second, 1, 0)));
    assert_eq!(standing.branch.as_deref(), Some("fix/#1-Übung"));
    assert_eq!(standing.others, ["main"]);
    assert_eq!(files(&text), [("work".into(), 1, 0)]);

    // Where the local one is as near, it counts.
    repo.git(&["branch", "-f", "main", "upstream"]);
    let (standing, _) = compared(root, None).unwrap();
    assert_eq!(since(&standing), Some(("main", &*second, 1, 0)));
    assert_eq!(standing.others, ["origin/main"]);

    // What the other branch does from then on is not undone here.
    repo.git(&["checkout", "-q", "main"]);
    repo.commit("later", "later\n");
    repo.git(&["checkout", "-q", "fix/#1-Übung"]);
    let (standing, text) = compared(root, None).unwrap();
    assert_eq!(since(&standing), Some(("main", &*second, 1, 1)));
    assert_eq!(files(&text), [("work".into(), 1, 0)]);

    // A branch that the user names counts wherever it is.
    let (standing, text) = compared(root, Some("main")).unwrap();
    assert_eq!(since(&standing), Some(("main", &*second, 1, 1)));
    assert_eq!(standing.others, ["origin/main"]);
    assert_eq!(files(&text).len(), 1);
    repo.git(&["branch", "old", &first]);
    let (standing, text) = compared(root, Some("old")).unwrap();
    assert_eq!(since(&standing), Some(("old", &*first, 2, 0)));
    assert_eq!(files(&text).len(), 2);
    repo.git(&["tag", "v1", &first]);
    for unknown in ["gone", "v1", &*first] {
        assert_eq!(
            compared(root, Some(unknown)).unwrap_err(),
            Error::Unknown,
            "{unknown} is no branch"
        );
    }

    // Everything has been merged, and only here.
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["merge", "-q", "--no-edit", "fix/#1-Übung"]);
    repo.git(&["checkout", "-q", "fix/#1-Übung"]);
    let (standing, text) = compared(root, None).unwrap();
    let (name, _, ahead, _) = since(&standing).unwrap();
    assert_eq!((name, ahead), ("main", 0));
    assert!(files(&text).is_empty());
    assert_eq!(standing.others, ["origin/main"]);
    let (_, text) = compared(root, Some("origin/main")).unwrap();
    assert_eq!(files(&text), [("work".into(), 1, 0)]);
}

/// viewer-panes, Comparisons From A Branch: on the main branch, without one, and
/// before the first commit.
#[test]
fn without_another_branch_the_last_commit_is_the_start() {
    let repo = Repo::new();
    repo.commit("published", "1\n");
    repo.git(&["update-ref", "refs/remotes/origin/main", "main~1"]);
    repo.write("base", "edited\n");
    repo.write("new", "new\n");
    let edited = [("base".to_owned(), 1, 1), ("new".to_owned(), 1, 0)];
    let (standing, text) = compared(&repo.root, None).unwrap();
    assert_eq!(standing.branch.as_deref(), Some("main"));
    assert_eq!(standing.since, None);
    assert_eq!(standing.others, ["origin/main"]);
    assert_eq!(files(&text), edited);
    // Also on any other branch, if the user wants only what is not committed.
    repo.git(&["checkout", "-q", "-b", "fix"]);
    repo.git(&["commit", "-q", "--allow-empty", "-m", "empty"]);
    let (standing, text) = compared(&repo.root, Some("HEAD")).unwrap();
    assert_eq!(standing.since, None);
    assert_eq!(files(&text), edited);

    let repo = Repo::unborn("trunk");
    repo.write("staged", "1\n");
    repo.git(&["add", "staged"]);
    repo.write("new", "1\n");
    let (standing, text) = compared(&repo.root, None).unwrap();
    assert_eq!(standing.branch.as_deref(), Some("trunk"));
    assert_eq!(standing.since, None);
    let all = [("new".into(), 1, 0), ("staged".into(), 1, 0)];
    assert_eq!(files(&text), all, "before the first commit all is new");
    repo.commit("staged", "1\n");
    let (standing, text) = compared(&repo.root, None).unwrap();
    assert_eq!((standing.since, files(&text).len()), (None, 1));
    // The main checkout has no branch of a common name. A worktree knows it.
    let linked = repo.beside("linked");
    let path = linked.to_str().unwrap();
    repo.git(&["worktree", "add", "-q", "-b", "fix", path]);
    let (standing, _) = compared(&linked, None).unwrap();
    let (name, _, ahead, behind) = since(&standing).unwrap();
    assert_eq!((name, ahead, behind), ("trunk", 0, 0));
}

/// viewer-panes, Comparisons From A Branch (From a folder inside). Anything else
/// stays as it is.
#[tokio::test]
async fn a_review_names_the_top_folder_of_its_checkout() {
    let repo = Repo::new();
    repo.write("src/deep/file", "1\n");
    let linked = repo.beside("linked");
    let path = linked.to_str().unwrap();
    repo.git(&["worktree", "add", "-q", "-b", "fix", path]);
    std::fs::create_dir(linked.join("below")).unwrap();
    let opened = async |directory: &Path, branch: bool| {
        let source = serde_json::json!({"kind":"diff","directory":directory,"branch":branch});
        let mut op = serde_json::json!({"type":"open_viewer","source":source});
        at_top(&mut op, &Store::new()).await;
        PathBuf::from(op["source"]["directory"].as_str().unwrap())
    };
    let inside = repo.root.join("src/deep");
    assert_eq!(opened(&inside, true).await, repo.root);
    assert_eq!(opened(&repo.root, true).await, repo.root);
    assert_eq!(opened(&linked.join("below"), true).await, linked);
    assert_eq!(opened(&inside, false).await, inside);
    let outside = repo.beside("");
    assert_eq!(opened(&outside, true).await, outside);
    let gone = inside.join("gone");
    assert_eq!(opened(&gone, true).await, gone);
}

/// viewer-panes, Comparisons From A Branch: every way in which Git keeps
/// branches, and no branch.
#[test]
fn packed_detached_and_dangling_names_are_read() {
    let repo = Repo::new();
    repo.git(&["branch", "develop"]);
    repo.git(&["update-ref", "refs/remotes/origin/develop", "develop"]);
    let (head, gone) = ("refs/remotes/origin/HEAD", "refs/remotes/origin/gone");
    repo.git(&["symbolic-ref", head, "refs/remotes/origin/develop"]);
    let fork = repo.commit("base", "on main\n");
    repo.git(&["checkout", "-q", "-b", "fix"]);
    repo.commit("work", "work\n");
    repo.git(&["pack-refs", "--all"]);
    let of = |base| {
        let (standing, _) = compared(&repo.root, base).unwrap();
        let (name, _, ahead, _) = since(&standing).unwrap();
        (name.to_owned(), ahead, standing.branch, standing.others)
    };
    let fix = Some("fix".to_owned());
    // The remote says what its main branch is.
    let others = vec!["origin/develop".to_owned()];
    assert_eq!(of(None), ("develop".into(), 2, fix.clone(), others));
    repo.git(&["symbolic-ref", head, gone]);
    assert_eq!(of(None), ("main".into(), 1, fix, vec![]));
    repo.git(&["checkout", "-q", "--detach"]);
    assert_eq!(of(None), ("main".into(), 1, None, vec![]));
    let (standing, _) = compared(&repo.root, None).unwrap();
    assert_eq!(standing.since.unwrap().commit, fork);

    // A local branch comes before one of a remote with the same name.
    repo.git(&["update-ref", "refs/heads/origin/develop", &fork]);
    assert_eq!(of(Some("origin/develop")).1, 1);
}

/// viewer-panes, Comparisons From A Branch (No common commit).
#[test]
fn a_start_that_git_cannot_know_is_not_guessed() {
    let repo = Repo::new();
    repo.git(&["checkout", "-q", "--orphan", "pages"]);
    // Before its first commit it has left nothing yet.
    let (standing, _) = compared(&repo.root, None).unwrap();
    assert_eq!(standing.since, None);
    repo.commit("page", "page\n");
    assert_eq!(compared(&repo.root, None).unwrap_err(), Error::Unrelated);
    let fork = Fork::default();
    let directory = repo.root.to_str().unwrap();
    let marks = ask(|| folder_changes(directory, Some(&fork)));
    assert_eq!(marks.unwrap_err(), Error::Unrelated);
    assert_eq!(
        ask(|| summary(directory, None)).unwrap_err(),
        Error::Unrelated
    );
    // One with a common commit is found beside it.
    repo.git(&["update-ref", "refs/remotes/origin/main", "pages"]);
    repo.commit("page", "more\n");
    let (standing, _) = compared(&repo.root, None).unwrap();
    assert_eq!(standing.since.unwrap().name, "origin/main");

    // The clone holds only the last commits of both branches.
    let repo = Repo::new();
    repo.git(&["checkout", "-q", "-b", "fix"]);
    repo.commit("work", "1\n");
    repo.git(&["checkout", "-q", "main"]);
    repo.commit("later", "1\n");
    let clone = repo.beside("clone");
    let from = format!("file://{}", repo.root.display());
    let to = clone.to_str().unwrap();
    let args = [
        "clone",
        "-q",
        "--depth=1",
        "--no-single-branch",
        "-b",
        "fix",
    ];
    repo.git(&[&args[..], &[&from, to]].concat());
    assert_eq!(compared(&clone, None).unwrap_err(), Error::Unrelated);
    repo.git_in(&clone, &["fetch", "-q", "--unshallow"]);
    let (standing, _) = compared(&clone, None).unwrap();
    assert_eq!(standing.since.unwrap().name, "origin/main");
    assert_eq!(
        compared(&repo.beside(""), None).unwrap_err(),
        Error::NotARepository
    );
}

/// viewer-panes, Comparisons From A Branch (Commits, edits and new files) and
/// access-control, Read-only comparisons: the repository stays as it is.
#[cfg(unix)]
#[test]
fn a_comparison_holds_all_work_and_leaves_no_trace() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let repo = Repo::new();
    let lines = |from: u32, to: u32| (from..=to).map(|n| format!("{n}\n")).collect::<String>();
    repo.write("moved", lines(1, 30));
    repo.write("gone", "gone\n");
    repo.git(&["add", "."]);
    repo.commit(".gitignore", "ignored\n");
    repo.git(&["checkout", "-q", "-b", "fix"]);
    repo.commit("committed", "1\n");
    repo.write("staged", "1\n");
    repo.git(&["add", "staged"]);
    repo.write("base", "edited\n");
    std::fs::remove_file(repo.root.join("gone")).unwrap();
    std::fs::rename(repo.root.join("moved"), repo.root.join("to")).unwrap();
    repo.write("to", lines(1, 31));
    repo.write("ignored", "x");
    repo.write("new/file", "1\n2\n");
    repo.write("new/quote\"", "1\n");
    repo.write("run", "1\n");
    let mode = |name: &str, mode: u32| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(repo.root.join(name), mode).unwrap();
    };
    mode("run", 0o755);
    symlink("committed", repo.root.join("link")).unwrap();
    repo.write("large", "x".repeat(patch::FILE_BYTES + 1));
    repo.write("secret", "1\n");
    mode("secret", 0);
    std::fs::create_dir(repo.root.join("nested")).unwrap();
    repo.git_in(&repo.root.join("nested"), &["init", "-q"]);
    repo.write("nested/file", "1\n");
    // Whoever may read everything has no unreadable file.
    let all_readable = std::fs::read(repo.root.join("secret")).is_ok();

    // Git renews the time of the shared part of such an index when it reads it.
    repo.git(&["update-index", "--split-index"]);
    // The shared parts of earlier ones stay for weeks.
    for at in 0..1000 {
        repo.write(&format!(".git/sharedindex.{at:040}"), "");
    }
    let before = repo.kept();
    let (_, text) = compared(&repo.root, None).unwrap();
    let found = ask(|| summary(repo.root.to_str().unwrap(), None)).unwrap();
    let (marks, _) = listed(&repo.root, Some(&Fork::default()));
    ask(|| choices(repo.root.to_str().unwrap())).unwrap();
    assert!(repo.kept() == before, "Git's files have changed");

    let secret = if all_readable { 1 } else { 0 };
    let mut expected = vec![
        ("base", 1, 1),
        ("committed", 1, 0),
        ("gone", 0, 1),
        ("link", 1, 0),
        ("new/file", 2, 0),
        ("new/quote\\\"", 1, 0),
        ("run", 1, 0),
        ("staged", 1, 0),
        ("to", 1, 0),
        ("large", 0, 0),
        ("nested/", 0, 0),
        ("secret", secret, 0),
    ];
    let mut shown = files(&text);
    shown.sort();
    expected.sort();
    let named: Vec<_> = (shown.iter())
        .map(|(name, added, removed)| (name.as_str(), *added, *removed))
        .collect();
    assert_eq!(named, expected);
    for line in [
        "rename from moved\nrename to to\n",
        "new file mode 100755\n",
        "new file mode 120000\n",
        "Untracked: large\nNot shown: this file has more than 2 MiB",
        "Untracked: nested/\nNot shown: this is a repository of its own\n",
    ] {
        assert!(text.contains(line), "{line}");
    }
    let unreadable = "Untracked: secret\nNot shown: this file cannot be read\n";
    assert_eq!(text.contains(unreadable), !all_readable);

    // The numbers elsewhere are those of this patch.
    let lines = shown
        .iter()
        .fold((0, 0), |sum, file| (sum.0 + file.1, sum.1 + file.2));
    assert_eq!(
        (found.files, found.added, found.removed),
        (shown.len(), lines.0, lines.1)
    );
    assert_eq!(since(&found.standing).unwrap().2, 1);
    // The marks name both places of a file that has moved.
    let marked: Vec<_> = marks.iter().map(|(name, _)| name.as_str()).collect();
    for name in ["moved", "to", "committed", "large", "nested/", "secret"] {
        assert!(marked.contains(&name), "{name}");
    }
    assert!(!marked.contains(&"ignored"));
}

/// viewer-panes, Reading diffs (A folder that cannot be read). Git passes over it
/// and succeeds.
#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_read_is_told() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new();
    repo.write("closed/new", "1\n");
    let closed = repo.root.join("closed");
    let mode = |mode| fs::set_permissions(&closed, fs::Permissions::from_mode(mode)).unwrap();
    mode(0);
    // Whoever may read everything has no such folder.
    let all_readable = fs::read_dir(&closed).is_ok();
    let directory = repo.root.to_str().unwrap();
    let unstaged = Comparison {
        directory: directory.into(),
        ..Default::default()
    };
    let headings = [branch(&repo.root, None), unstaged].map(|comparison| {
        let patch = ask(|| compare(&comparison)).unwrap();
        Heading::read(std::str::from_utf8(&patch).unwrap())
    });
    let found = ask(|| summary(directory, None)).unwrap();
    let marks = [None, Some(&Fork::default())].map(|since| {
        let changes = ask(|| folder_changes(directory, since)).unwrap();
        (changes.entries.len(), changes.incomplete)
    });
    mode(0o755);
    if all_readable {
        return;
    }
    for (heading, is_all) in headings {
        assert_eq!((heading.unreadable, is_all), (1, true));
    }
    assert_eq!((found.files, found.incomplete), (0, true));
    assert_eq!(marks, [(0, true); 2]);
    // In the open nothing is missing.
    let found = ask(|| summary(directory, None)).unwrap();
    assert_eq!((found.files, found.incomplete), (1, false));
}

/// viewer-panes, Reading diffs (A large file that the index has lost).
#[test]
fn a_large_file_that_the_index_has_lost_counts_once() {
    let repo = Repo::new();
    let large = "line\n".repeat(patch::FILE_BYTES / 5 + 1);
    repo.commit("large", &large);
    repo.git(&["checkout", "-q", "-b", "fix"]);
    repo.git(&["rm", "-q", "--cached", "large"]);
    repo.write("small", "1\n");
    let counted = || {
        let (_, text) = compared(&repo.root, None).unwrap();
        let found = ask(|| summary(repo.root.to_str().unwrap(), None)).unwrap();
        assert_eq!(files(&text).len(), found.files);
        files(&text)
    };
    let small = ("small".to_owned(), 1, 0);
    let only = std::slice::from_ref(&small);
    assert_eq!(counted(), only, "the large one is as it was");
    repo.write("large", large + "more\n");
    assert_eq!(counted(), [("large".into(), 1, 0), small.clone()]);
    // For everybody else it is gone, once it is ignored here.
    repo.write(".gitignore", "large\n");
    let gone = ("large".to_owned(), 0, 0);
    assert_eq!(counted(), [(".gitignore".into(), 1, 0), gone, small]);
}

/// viewer-panes, Reading diffs: names without room are counted, and a large file
/// that the index has lost (the last one here) is none of them.
#[test]
fn the_names_of_new_files_have_a_bound_of_their_own() {
    let repo = Repo::new();
    repo.commit("z", &"line\n".repeat(patch::FILE_BYTES / 5 + 1));
    repo.git(&["checkout", "-q", "-b", "fix"]);
    repo.git(&["rm", "-q", "--cached", "z"]);
    let folder = repo
        .root
        .join(["x"; 3].map(|part| part.repeat(250)).join("/"));
    fs::create_dir_all(&folder).unwrap();
    let count = patch::NAMES_BYTES / 750;
    for at in 0..count {
        let file = fs::File::create(folder.join(at.to_string())).unwrap();
        file.set_len(patch::FILE_BYTES as u64 + 1).unwrap();
    }
    let (_, text) = compared(&repo.root, None).unwrap();
    let (heading, _) = Heading::read(&text);
    let named = files(&text).len();
    assert!(heading.unlisted > 0 && named > 1000);
    assert_eq!(named + heading.unlisted, count);
    let found = ask(|| summary(repo.root.to_str().unwrap(), None)).unwrap();
    assert_eq!(found.files, count);
}

/// access-control, Read-only comparisons: what cannot be counted right fails.
/// Other systems have no paths of this length.
#[cfg(target_os = "linux")]
#[test]
fn more_files_than_an_index_may_lose_are_no_comparison() {
    let repo = Repo::new();
    let folder = ["x"; 13].map(|part| part.repeat(250)).join("/");
    for at in 0..=MAX_LOST_NAMES / folder.len() {
        repo.write(&format!("{folder}/{at}"), "");
    }
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "many"]);
    repo.git(&["rm", "-rq", "--cached", "."]);
    let patch = compared(&repo.root, None).map(|_| ());
    assert_eq!(patch, Err(Error::TooLarge));
    let found = ask(|| summary(repo.root.to_str().unwrap(), None)).map(|_| ());
    assert_eq!(found, Err(Error::TooLarge));
}

/// access-control, Read-only comparisons: looking for the repository counts.
#[test]
fn nothing_is_looked_for_without_room() {
    static FULL: Semaphore = Semaphore::const_new(0);
    let find = || -> Result<Layout, Error> { unreachable!("there is no room") };
    let refused = ask(|| within(&FULL, find, async |_| Ok(())));
    assert_eq!(refused, Err(Error::Busy));
}

#[tokio::test(start_paused = true)]
async fn a_file_system_that_hangs_keeps_its_slot_and_holds_nobody_up() {
    let slots = Arc::new(Semaphore::new(1));
    let slot = slots.clone().try_acquire_owned().unwrap();
    let (answers, hangs) = std::sync::mpsc::channel::<()>();
    let asked = tokio::spawn(in_time(slot, move || hangs.recv()));
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(20)).await;
    assert_eq!(asked.await.unwrap(), Err(Error::TimedOut));
    assert_eq!(slots.available_permits(), 0);
    drop(answers);
    let _free = slots.acquire().await.unwrap();
}

/// viewer-panes, Changes Since The Last Commit (Since the branch began).
#[test]
fn marks_since_the_branch_began_include_what_is_committed() {
    let repo = Repo::new();
    for name in ["edited", "src/gone", "src/kept", "both", "untracked"] {
        repo.write(name, "1\n");
    }
    repo.git(&["add", "."]);
    repo.commit("src/a [1]", "1\n");
    repo.git(&["checkout", "-q", "-b", "fix"]);
    repo.git(&["rm", "-q", "src/gone", "untracked"]);
    repo.commit("src/a [1]", "2\n");
    repo.commit("src/new", "1\n");
    let fork = Fork::default();
    let (clean, standing) = listed(&repo.root, None);
    assert!(clean.is_empty(), "everything is committed");
    assert_eq!(standing.branch.as_deref(), Some("fix"));
    assert_eq!(standing.since, None);
    let (marks, standing) = listed(&repo.root, Some(&fork));
    let named = |name: &str, status| (name.to_owned(), status);
    let committed = [
        named("src/a [1]", Status::Modified),
        named("src/gone", Status::Deleted),
        named("src/new", Status::New),
        named("untracked", Status::Deleted),
    ];
    assert_eq!(marks, committed);
    assert_eq!(standing.since.as_ref().unwrap().name, "main");
    let (below, _) = listed(&repo.root.join("src"), Some(&fork));
    assert_eq!(below.len(), 3);
    assert_eq!(below[0], named("a [1]", Status::Modified));

    // What the working tree holds besides belongs to it.
    repo.git(&["branch", "other", "main"]);
    repo.git(&["checkout", "-q", "-b", "side", "main"]);
    repo.commit("both", "theirs\n");
    repo.git(&["checkout", "-q", "fix"]);
    repo.commit("both", "ours\n");
    repo.write("edited", "2\n");
    repo.write("loose", "1\n");
    repo.write("untracked", "2\n");
    assert!(!repo.try_git(&["merge", "-q", "side"]));
    let (marks, _) = listed(&repo.root, Some(&fork));
    for mark in [
        named("both", Status::Conflicted),
        named("edited", Status::Modified),
        named("loose", Status::New),
        named("src/new", Status::New),
        named("untracked", Status::Modified),
    ] {
        assert!(marks.contains(&mark), "{mark:?} is not in {marks:?}");
    }

    let change = |name: &str, since: Option<&Fork>, known: Option<&str>| {
        ask(|| file_change(&repo.root.join(name), since, known)).unwrap()
    };
    let (stamp, committed) = change("src/a [1]", Some(&fork), None).unwrap();
    assert_eq!(committed.status, Status::Modified);
    assert!(committed.patch.unwrap().contains("-1\n+2\n"));
    let (_, last) = change("src/a [1]", None, None).unwrap();
    assert_eq!(last.status, Status::Unchanged);
    let (_, again) = change("untracked", Some(&fork), None).unwrap();
    assert!(again.patch.unwrap().contains("-1\n+2\n"));
    let (_, gone) = change("src/gone", Some(&fork), None).unwrap();
    assert_eq!(gone.status, Status::Deleted);
    let (_, both) = change("both", Some(&fork), None).unwrap();
    assert_eq!(both.status, Status::Conflicted);
    let (_, kept) = change("src/kept", Some(&fork), None).unwrap();
    assert_eq!(kept.status, Status::Unchanged);

    // Without running Git, a repeated question is answered by its stamp, which
    // is another one for another question and after a fetch.
    assert_eq!(change("src/a [1]", Some(&fork), Some(&stamp)), None);
    let named = Fork {
        base: Some("other".into()),
    };
    assert!(change("src/a [1]", Some(&named), Some(&stamp)).is_some());
    assert!(change("src/a [1]", None, Some(&stamp)).is_some());
    repo.git(&["update-ref", "refs/remotes/origin/main", "side"]);
    assert!(change("src/a [1]", Some(&fork), Some(&stamp)).is_some());
}

/// mux-protocol, Questions About A Checkout (Branches and worktrees).
#[test]
fn choices_are_the_latest_branches_and_the_other_worktrees() {
    let repo = Repo::new();
    repo.git(&["checkout", "-q", "-b", "older"]);
    repo.commit("a", "1\n");
    repo.git(&["checkout", "-q", "-b", "newer"]);
    repo.commit("b", "1\n");
    repo.git(&["update-ref", "refs/remotes/origin/newer", "newer~1"]);
    let head = "refs/remotes/origin/HEAD";
    repo.git(&["symbolic-ref", head, "refs/remotes/origin/newer"]);
    for unsafe_name in ["a\u{202e}b", "a\u{61c}b"] {
        repo.git(&["update-ref", &format!("refs/heads/{unsafe_name}"), "newer"]);
    }
    let (one, two) = (repo.beside("one"), repo.beside("two"));
    for (path, branch) in [(&one, "first"), (&two, "second")] {
        let path = path.to_str().unwrap();
        repo.git(&["worktree", "add", "-q", "-b", branch, path, "main"]);
    }
    let of = |directory: &Path| ask(|| choices(directory.to_str().unwrap())).unwrap();
    let main = of(&repo.root);
    assert!(main.is_valid());
    assert_eq!(main.branches[0], "newer");
    let mut later = main.branches[1..3].to_vec();
    later.sort();
    assert_eq!(later, ["older", "origin/newer"]);
    assert_eq!(main.branches.len(), 6, "{:?}", main.branches);
    let named = |choices: &Choices| {
        (choices.worktrees.iter())
            .map(|worktree| (PathBuf::from(&worktree.path), worktree.branch.clone()))
            .collect::<Vec<_>>()
    };
    let (first, second) = (Some("first".to_owned()), Some("second".to_owned()));
    let linked = vec![(one.clone(), first), (two.clone(), second)];
    assert_eq!(named(&main), linked);
    std::fs::create_dir(one.join("below")).unwrap();
    let expected = vec![
        (repo.root.clone(), Some("newer".to_owned())),
        linked[1].clone(),
    ];
    assert_eq!(named(&of(&one.join("below"))), expected);

    // Git can write a path relative to its own files, and one can be gone.
    let gitdir = repo.root.join(".git/worktrees/two/gitdir");
    std::fs::write(gitdir, "../../../../two/.git\n").unwrap();
    assert_eq!(named(&main)[1], named(&of(&repo.root))[1]);
    std::fs::remove_dir_all(&one).unwrap();
    assert_eq!(named(&of(&repo.root)), linked[1..]);
    // Nor is another repository in its place the one that was there.
    std::fs::rename(&two, repo.beside("moved")).unwrap();
    std::fs::create_dir(&two).unwrap();
    repo.git_in(&two, &["init", "-q"]);
    assert_eq!(named(&of(&repo.root)), []);

    // Worktrees of a bare repository have no main one beside them.
    let bare = repo.beside("bare/.git");
    repo.git(&["clone", "-q", "--bare", ".", bare.to_str().unwrap()]);
    let only = repo.beside("bare/only");
    repo.git_in(
        &bare,
        &["worktree", "add", "-q", only.to_str().unwrap(), "older"],
    );
    assert_eq!(named(&of(&only)), []);
}

/// Git compares whole seconds, and looks into a file that is as new as the
/// index.
#[cfg(unix)]
#[test]
fn an_edit_of_equal_length_in_the_second_of_the_commit_is_found() {
    use std::os::unix::fs::MetadataExt;
    let repo = Repo::unborn("main");
    let file = repo.root.join("tracked");
    let second = |path: &Path| fs::metadata(path).unwrap().mtime();
    let same_second = (0..50).any(|attempt| {
        repo.write("tracked", format!("{attempt:02} one\n"));
        let before = second(&file);
        repo.git(&["add", "."]);
        repo.git(&["commit", "-qm", "base"]);
        repo.write("tracked", format!("{attempt:02} two\n"));
        before == second(&file) && before == second(&repo.root.join(".git/index"))
    });
    assert!(same_second, "no commit and edit within a second");
    // The comparison itself happens later.
    let edited = second(&file);
    let clock = repo.root.join(".git/clock");
    while {
        fs::write(&clock, "").unwrap();
        second(&clock) == edited
    } {
        std::thread::sleep(Duration::from_millis(20));
    }
    let (marks, _) = listed(&repo.root, None);
    assert_eq!(marks, [("tracked".to_owned(), Status::Modified)]);
    let (_, change) = ask(|| file_change(&file, None, None)).unwrap().unwrap();
    assert!(change.patch.unwrap().contains("one\n+"));
}

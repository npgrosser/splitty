//! Which branch is checked out in a folder. Git's own files say so, and no
//! program runs for it: a repository can name programs that Git would start.
use super::*;
use splitty_core::mux::is_invisible;
use splitty_core::pty::plain_title;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// How often an open chat looks again.
const AGAIN: Duration = Duration::from_secs(2);

/// Git's files of this kind hold one line. Whatever is longer is something else.
const LINE: u64 = 4096;
/// How far up a folder can be inside a repository.
const ABOVE: usize = 64;

/// What is checked out where the selected conversation works. Reading it never
/// holds up a panel.
pub(super) struct Place {
    folder: String,
    found: watch::Receiver<Option<Checkout>>,
}

impl Place {
    pub(super) fn project(slot: &mut Option<Self>, frame: &mut Frame) {
        let Some(folder) = frame.selected().and_then(|s| s.cwd.clone()) else {
            *slot = None;
            return;
        };
        if slot.as_ref().is_none_or(|place| place.folder != folder) {
            let (tx, found) = watch::channel(None);
            let path = PathBuf::from(&folder);
            tokio::spawn(async move {
                tokio::select! {
                    _ = tx.closed() => (),
                    _ = follow(path, &tx) => (),
                }
            });
            *slot = Some(Self { folder, found });
        }
        let found = slot.as_ref().map(|place| place.found.borrow().clone());
        frame.checkout = found.flatten();
    }
}

async fn follow(folder: PathBuf, tx: &watch::Sender<Option<Checkout>>) {
    loop {
        let path = folder.clone();
        let Ok(found) = tokio::task::spawn_blocking(move || of(&path)).await else {
            return;
        };
        tx.send_replace(found);
        tokio::time::sleep(AGAIN).await;
    }
}

/// The repository or worktree that holds `folder`.
fn of(folder: &Path) -> Option<Checkout> {
    if !folder.is_absolute() || !folder.is_dir() {
        return None;
    }
    let (root, head) = repository(folder)?;
    let head = line(&head)?;
    let branch = head.strip_prefix("ref:").map(str::trim);
    let name = match branch {
        // Another storage for references keeps a name here that is none.
        Some("refs/heads/.invalid") => return None,
        Some(name) => name.strip_prefix("refs/heads/")?,
        None if commit(&head) => root.file_name()?.to_str()?,
        None => return None,
    };
    // Unlike a title, a name has no use for characters that nobody sees.
    let name = plain_title(&name.replace(is_invisible, ""));
    (!name.is_empty()).then_some(Checkout {
        name,
        detached: branch.is_none(),
    })
}

/// The repository or worktree around `folder` and its `HEAD`, as Git finds them:
/// in a folder `.git`, or where a file of this name points to.
fn repository(folder: &Path) -> Option<(&Path, PathBuf)> {
    // What is there and cannot be read still is the nearest one. The repository
    // around it is another one.
    let missing = |path: &Path| {
        let found = path.symlink_metadata();
        found.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    for dir in folder.ancestors().take(ABOVE) {
        let git = dir.join(".git");
        if git.is_dir() {
            let head = git.join("HEAD");
            // Git passes by a folder that only has this name.
            if !missing(&head) {
                return Some((dir, head));
            }
        } else if !missing(&git) {
            let target = line(&git)?;
            let target = target.strip_prefix("gitdir:")?.trim();
            return (!target.is_empty()).then(|| (dir, dir.join(target).join("HEAD")));
        }
    }
    None
}

/// The first line of a small regular file. Another kind of file is never waited
/// for, however it came there.
fn line(path: &Path) -> Option<String> {
    let at_once = rustix::fs::OFlags::NONBLOCK.bits().try_into().ok()?;
    let file = File::options().read(true).custom_flags(at_once).open(path);
    let file = file.ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(LINE + 1).read_to_string(&mut text).ok()?;
    let short = text.len() as u64 <= LINE;
    short.then(|| text.lines().next().unwrap_or_default().trim().to_owned())
}

fn commit(head: &str) -> bool {
    matches!(head.len(), 40 | 64) && head.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const COMMIT: &str = "9fceb02d0ae598e95dc970b74767f19372d61af8";

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        fs::write(path, text).expect("file");
    }

    /// agent-session-view, The branch of a conversation (An agent in a worktree,
    /// A detached worktree, Another branch is checked out).
    #[test]
    fn a_folder_has_the_branch_of_its_repository_or_worktree() {
        let home = tempfile::tempdir().expect("fixture");
        let at = |path: &str| home.path().join(path);
        write(&at("app/.git/HEAD"), "ref: refs/heads/main\n");
        fs::create_dir_all(at("app/src/deep")).expect("folder");
        let shown = |path: &str| of(&at(path)).map(|place| (place.name, place.detached));
        let branch = |name: &str| Some((name.to_owned(), false));
        let folder = |name: &str| Some((name.to_owned(), true));
        assert_eq!(shown("app"), branch("main"));
        assert_eq!(shown("app/src/deep"), branch("main"));

        // A linked worktree inside the repository, as agents create them.
        let own = at("app/.git/worktrees/fix");
        write(&own.join("HEAD"), "ref: refs/heads/fix/export\n");
        write(
            &at("app/.trees/fix/.git"),
            &format!("gitdir: {}\n", own.display()),
        );
        fs::create_dir_all(at("app/.trees/fix/src")).expect("folder");
        assert_eq!(shown("app/.trees/fix"), branch("fix/export"));
        assert_eq!(shown("app/.trees/fix/src"), branch("fix/export"));
        assert_eq!(shown("app"), branch("main"));
        write(&own.join("HEAD"), "ref: refs/heads/other\n");
        assert_eq!(shown("app/.trees/fix"), branch("other"));
        write(&own.join("HEAD"), COMMIT);
        assert_eq!(shown("app/.trees/fix/src"), folder("fix"));
        // A deleted worktree is not the repository around it.
        fs::remove_dir_all(at("app/.trees/fix")).expect("remove");
        assert_eq!(shown("app/.trees/fix"), None);

        // A submodule names its directory from where it is.
        write(&at("app/.git/modules/lib/HEAD"), "ref: refs/heads/dev\n");
        write(&at("app/lib/.git"), "gitdir: ../.git/modules/lib\n");
        assert_eq!(shown("app/lib"), branch("dev"));
        // An empty repository has a branch before its first commit.
        write(&at("new/.git/HEAD"), "ref: refs/heads/trunk\n");
        assert_eq!(shown("new"), branch("trunk"));
        write(&at("new/.git/HEAD"), &"ab".repeat(32));
        assert_eq!(shown("new"), folder("new"), "SHA-256");
    }

    /// agent-session-view, The branch of a conversation (No repository).
    #[test]
    fn files_that_say_something_else_name_no_branch() {
        let home = tempfile::tempdir().expect("fixture");
        let at = |path: &str| home.path().join(path);
        fs::create_dir_all(at("plain/src")).expect("folder");
        assert_eq!(of(&at("plain/src")), None);
        assert_eq!(of(&at("gone/src")), None);
        assert_eq!(of(Path::new("")), None);
        for head in [
            "",
            "\n",
            "ref: refs/heads/",
            "ref: refs/heads/.invalid",
            "ref: refs/remotes/origin/main",
            "main",
            "9fceb02d",
            &format!("ref: refs/heads/{}", "x".repeat(LINE as usize)),
        ] {
            write(&at("odd/.git/HEAD"), head);
            assert_eq!(of(&at("odd")), None, "{head:.40}");
        }
        fs::write(at("odd/.git/HEAD"), b"ref: refs/heads/\xff").expect("file");
        assert_eq!(of(&at("odd")), None, "no UTF-8");
        // Not even that of the repository around it, which is another one.
        write(&at("outer/.git/HEAD"), "ref: refs/heads/main\n");
        let long = format!("gitdir: {}", "x".repeat(LINE as usize));
        for file in ["", "gitdir:", "gitdir: ../nowhere", "something else", &long] {
            write(&at("outer/link/.git"), file);
            fs::create_dir_all(at("outer/link/src")).expect("folder");
            assert_eq!(of(&at("outer/link/src")), None, "{file:.40}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let closed = |mode| {
                let mode = fs::Permissions::from_mode(mode);
                fs::set_permissions(at("outer/inner/.git"), mode).expect("mode");
            };
            write(&at("outer/inner/.git/HEAD"), "ref: refs/heads/inner\n");
            closed(0);
            // The administrator can read it nevertheless.
            let seen = of(&at("outer/inner")).map(|place| place.name);
            closed(0o755);
            assert_ne!(seen.as_deref(), Some("main"));
            assert_eq!(of(&at("outer/inner")).expect("branch").name, "inner");
        }
        // Git passes by a folder of this name that holds no repository.
        fs::create_dir_all(at("outer/odd/.git/info")).expect("folder");
        assert_eq!(of(&at("outer/odd")).expect("branch").name, "main");
        // The name is shown as it is, without what would change the line or what
        // nobody sees.
        write(
            &at("odd/.git/HEAD"),
            "ref: refs/heads/a\u{202e}\u{61c}\u{200b}b\u{1b}[31mc\n",
        );
        assert_eq!(of(&at("odd")).expect("branch").name, "ab[31mc");
        let long = format!("ref: refs/heads/{}", "ö".repeat(900));
        write(&at("odd/.git/HEAD"), &long);
        let name = of(&at("odd")).expect("branch").name;
        assert_eq!(name.chars().count(), 500);
    }

    /// What is no regular file can keep a reader waiting for ever.
    #[cfg(unix)]
    #[test]
    fn a_pipe_in_place_of_a_file_holds_nobody_up() {
        let home = tempfile::tempdir().expect("fixture");
        let git = home.path().join(".git");
        fs::create_dir(&git).expect("folder");
        let pipe = std::process::Command::new("mkfifo")
            .arg(git.join("HEAD"))
            .status();
        assert!(pipe.expect("mkfifo").success());
        assert_eq!(of(home.path()), None);
        assert_eq!(line(&git.join("HEAD")), None);
    }
}

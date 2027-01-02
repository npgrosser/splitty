//! Repositories for reviews: what a branch is compared with ([`fork`]), the
//! patch of a comparison ([`patch`]), the changed files below a folder, and how
//! much a branch has changed.
//!
//! Git only reads here, on a private copy of its metadata ([`repository`]). It
//! writes nothing to a repository, not even an object, and fetches nothing.
//! Everything blocks: call it within the runtime, off its workers.
use repository::{branch_of, Layout, Repository};
use serde_json::Value;
use splitty_core::mux::diff::{
    branch_name_is_valid, commit_id_is_valid, Comparison, Heading, Standing,
};
use splitty_core::mux::viewer_path_is_valid;
use splitty_core::protocol::changes::{
    locate, Changed, FileChange, FolderChanges, Fork, Status, MAX_CHANGES,
};
use splitty_core::protocol::checkout::{Choices, Summary, MAX_CHOICES};
use splitty_core::protocol::folders::MAX_NAMES;
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::sync::Semaphore;

mod fork;
mod patch;
mod repository;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
mod worktrees;
use patch::{quoted, LeftOut, Patch};

/// The most output of one status or of one file's patch. What a status has
/// beyond it is left out.
pub(crate) const OUTPUT_BYTES: u64 = 2 * 1024 * 1024;
/// The most new files that are compared with their content.
const MAX_NEW: usize = 2048;
static COMPARING: Semaphore = Semaphore::const_new(4);
/// Files and folders with their marks, apart from the comparisons that somebody
/// has opened.
static MARKING: Semaphore = Semaphore::const_new(4);
/// What is asked about a checkout without opening anything.
static ASKING: Semaphore = Semaphore::const_new(4);

/// Why there is no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    /// Git is missing, has failed, or cannot read this repository here.
    Git,
    NotARepository,
    /// No commit or no branch has the name.
    Unknown,
    /// As far as the repository knows, both branches have no commit in common.
    Unrelated,
    TimedOut,
    Busy,
    Missing,
    NotAFolder,
    Unreadable,
    /// The output is larger than what there is room for.
    TooLarge,
}

/// What every comparison says to Git.
const DIFF: [&str; 7] = [
    "--literal-pathspecs",
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    // Show gitlink changes without inspecting a nested working tree.
    "--ignore-submodules=dirty",
    "--submodule=short",
];
/// Besides, where whole repositories are compared.
const RENAMES: [&str; 2] = ["--find-renames", "-l200"];

/// What the files of a checkout are compared with.
enum Since {
    LastCommit,
    Commit(String),
}

impl Since {
    fn revision(&self) -> &str {
        match self {
            Self::LastCommit => "HEAD",
            Self::Commit(id) => id,
        }
    }
}

/// A file that `git status` names.
struct Found {
    status: Status,
    name: String,
    /// Git does not know it yet.
    untracked: bool,
}

/// New files that are only named in a comparison.
type Named = Vec<(Vec<u8>, LeftOut)>;

impl Repository {
    async fn compare(&self, diff: &Comparison) -> Result<Vec<u8>, Error> {
        let mut heading = Heading::default();
        let mut named = Named::new();
        let against = if diff.branch {
            let start = self.start_at(diff.base.as_deref()).await?;
            heading.standing = start.standing;
            named = self.add_new_files().await?;
            Some(start.commit)
        } else if let Some(base) = &diff.base {
            Some(self.commit(base).await?)
        } else {
            diff.staged.then(|| "--cached".to_owned())
        };
        let mut args = DIFF.to_vec();
        args.extend(RENAMES);
        args.extend(against.as_deref());
        args.push("--");
        let mut patch = Patch::default();
        self.each(&args, b'\n', |line| patch.line(line)).await?;
        if !diff.branch && !diff.staged {
            let others = ["ls-files", "--others", "--exclude-standard", "--"];
            self.each(&others, b'\n', |name| {
                patch.new_file(name.strip_suffix(b"\n").unwrap_or(name), None);
            })
            .await?;
        }
        for (name, left_out) in named {
            patch.new_file(&quoted(&name), Some(left_out));
        }
        Ok(patch.finish(heading))
    }

    /// The ID of the commit that a user has named.
    async fn commit(&self, name: &str) -> Result<String, Error> {
        let name = format!("{name}^{{commit}}");
        let args = ["rev-parse", "--verify", "--end-of-options", &name];
        let id = self.run(&args, 256).await.ok();
        id.and_then(|id| String::from_utf8(id).ok())
            .map(|id| id.trim().to_owned())
            .filter(|id| commit_id_is_valid(id))
            .ok_or(Error::Unknown)
    }

    /// Has Git compare the new files too, except for those that are returned.
    async fn add_new_files(&self) -> Result<Named, Error> {
        let (mut new, mut named) = (Vec::new(), Named::new());
        let mut room = patch::CHANGES_BYTES as u64;
        let args = ["ls-files", "--others", "--exclude-standard", "-z", "--"];
        self.each(&args, 0, |name| {
            let name = name.strip_suffix(b"\0").unwrap_or(name);
            let path = self.layout.path(name);
            let Ok(meta) = fs::symlink_metadata(&path) else {
                return;
            };
            let left_out = if meta.is_dir() {
                Some(LeftOut::Repository)
            } else if meta.len() > patch::FILE_BYTES as u64 {
                Some(LeftOut::TooLarge)
            } else if new.len() == MAX_NEW || meta.len() > room {
                Some(LeftOut::NoRoom)
            } else if meta.is_file() && repository::readable(&path).is_none() {
                // Git would give up on all of them.
                Some(LeftOut::Unreadable)
            } else {
                room -= meta.len();
                new.push(name.to_vec());
                None
            };
            named.extend(left_out.map(|left_out| (name.to_vec(), left_out)));
        })
        .await?;
        let new: Vec<_> = new.iter().map(Vec::as_slice).collect();
        self.add(&new).await?;
        Ok(named)
    }

    async fn summary(&self, base: Option<&str>) -> Result<Summary, Error> {
        let start = self.start_at(base).await?;
        let named = self.add_new_files().await?;
        let mut args = DIFF.to_vec();
        args.extend(RENAMES);
        args.extend(["--numstat", "-z", &start.commit, "--"]);
        let mut summary = Summary {
            standing: start.standing,
            files: named.len(),
            ..Default::default()
        };
        // Both names of a file that has moved follow by themselves.
        let mut names = 0;
        self.each(&args, 0, |record| {
            if names > 0 {
                names -= 1;
                return;
            }
            let mut fields = record.splitn(3, |byte| *byte == b'\t');
            // Of a binary file Git counts no lines.
            let mut count = || {
                let number = std::str::from_utf8(fields.next()?).ok()?;
                number.parse::<usize>().ok()
            };
            summary.added += count().unwrap_or_default();
            summary.removed += count().unwrap_or_default();
            summary.files += 1;
            if fields.next() == Some(b"\0") {
                names = 2;
            }
        })
        .await?;
        Ok(summary)
    }

    async fn branches(&self) -> Result<Vec<String>, Error> {
        let args = [
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname) %(symref)",
            "refs/heads",
            "refs/remotes",
        ];
        let mut names = Vec::new();
        self.each(&args, b'\n', |line| {
            let full = std::str::from_utf8(line).unwrap_or_default().trim_end();
            // What only leads to another branch has a second name here.
            let name = full
                .strip_prefix("refs/heads/")
                .or_else(|| full.strip_prefix("refs/remotes/"))
                .filter(|name| branch_name_is_valid(name));
            if names.len() < MAX_CHOICES {
                names.extend(name.map(str::to_owned));
            }
        })
        .await?;
        Ok(names)
    }

    /// What differs from `since` at and below `path`, and whether that is all.
    async fn changed(
        &self,
        since: &Since,
        path: &str,
    ) -> Result<(Vec<(Status, String)>, bool), Error> {
        let (found, mut whole) = self.status(path).await?;
        let Since::Commit(commit) = since else {
            let found = found.into_iter().map(|found| (found.status, found.name));
            return Ok((found.collect(), whole));
        };
        // The status only says what the index has not yet: new files, and those
        // with conflicts. What was committed since differs as well.
        let (mut new, mut changed) = (Vec::new(), Vec::new());
        let mut conflicted = HashSet::new();
        for found in found {
            if found.status == Status::Conflicted {
                conflicted.insert(found.name);
            } else if found.untracked && (found.name.ends_with('/') || new.len() == MAX_NEW) {
                changed.push((Status::New, found.name));
            } else if found.untracked {
                new.push(found.name);
            }
        }
        let new: Vec<_> = new.iter().map(String::as_bytes).collect();
        self.add(&new).await?;
        let mut args = DIFF.to_vec();
        args.extend(["--no-renames", "--name-status", "-z", commit, "--", path]);
        let (list, all) = self.run_up_to(&args, OUTPUT_BYTES, Stdio::null()).await?;
        whole &= all;
        let end = list.iter().rposition(|byte| *byte == 0).unwrap_or(0);
        let mut fields = list[..end].split(|byte| *byte == 0);
        while let (Some(letter), Some(name)) = (fields.next(), fields.next()) {
            let Ok(name) = std::str::from_utf8(name) else {
                whole = false;
                continue;
            };
            let status = match letter {
                _ if conflicted.remove(name) => Status::Conflicted,
                b"A" => Status::New,
                // Taken out of the index and ignored since.
                b"D" if self.is_kept(name) => continue,
                b"D" => Status::Deleted,
                _ => Status::Modified,
            };
            changed.push((status, name.to_owned()));
        }
        changed.extend(
            conflicted
                .into_iter()
                .map(|name| (Status::Conflicted, name)),
        );
        Ok((changed, whole))
    }

    /// The paths at and below `path` that differ from the last commit, and
    /// whether that is all of them. Renames are a deleted and a new file.
    async fn status(&self, path: &str) -> Result<(Vec<Found>, bool), Error> {
        let args = [
            "--literal-pathspecs",
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
            "--",
            path,
        ];
        let (data, mut whole) = self.run_up_to(&args, OUTPUT_BYTES, Stdio::null()).await?;
        let mut found = Vec::new();
        // What follows the last terminator is empty, or cut off by the limit.
        let end = data.iter().rposition(|b| *b == 0).unwrap_or(0);
        for record in data[..end].split(|b| *b == 0) {
            let Some((state, name)) = record.split_first_chunk::<3>() else {
                continue;
            };
            let Some(status) = status_of(state[0], state[1]) else {
                continue;
            };
            let Ok(name) = std::str::from_utf8(name) else {
                whole = false;
                continue;
            };
            // Taken out of the index only. Git names the file once more as
            // untracked, unless it is ignored now.
            if status == Status::Deleted && self.is_kept(name) {
                continue;
            }
            found.push(Found {
                status,
                name: name.to_owned(),
                untracked: state[0] == b'?',
            });
        }
        Ok((found, whole))
    }

    fn is_kept(&self, name: &str) -> bool {
        fs::symlink_metadata(self.layout.root.join(name)).is_ok_and(|meta| !meta.is_dir())
    }

    async fn file_change(&self, since: &Since, path: &str) -> Result<Option<FileChange>, Error> {
        let (found, _) = self.changed(since, path).await?;
        let Some((status, _)) = found.into_iter().find(|(_, name)| name == path) else {
            return Ok(None);
        };
        if status == Status::New {
            return Ok(Some(FileChange {
                status,
                patch: None,
            }));
        }
        let mut args = DIFF.to_vec();
        args.extend(["--no-renames", since.revision(), "--", path]);
        let patch = match self.run(&args, OUTPUT_BYTES).await {
            Ok(patch) => Some(String::from_utf8_lossy(&patch).into_owned()),
            Err(Error::TooLarge) => None,
            Err(error) => return Err(error),
        };
        // What is staged can be undone in the working tree. A conflict stays
        // one until it is resolved, whatever the file holds.
        let patch = patch.filter(|patch| !patch.is_empty() || status != Status::Conflicted);
        Ok((patch.as_deref() != Some("")).then_some(FileChange { status, patch }))
    }

    async fn since(&self, fork: Option<&Fork>) -> Result<(Since, Standing), Error> {
        let Some(fork) = fork else {
            return Ok((Since::LastCommit, Standing::default()));
        };
        let start = self.start_at(fork.base.as_deref()).await?;
        Ok((Since::Commit(start.commit), start.standing))
    }
}

/// The two columns of `git status`: the index against the last commit, and
/// the working tree against the index.
fn status_of(index: u8, tree: u8) -> Option<Status> {
    Some(match (index, tree) {
        (b'?', _) => Status::New,
        (b'!', _) | (b'A', b'D') => return None,
        (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => Status::Conflicted,
        (b'D', _) | (_, b'D') => Status::Deleted,
        (b'A', _) | (_, b'A') => Status::New,
        _ => Status::Modified,
    })
}

/// Follows links like the read of a document does. What no longer exists is
/// placed below the nearest folder that does.
pub(crate) fn real_path(path: &Path) -> Result<PathBuf, Error> {
    for parent in path.ancestors() {
        match fs::canonicalize(parent) {
            Ok(real) => {
                let rest = path.strip_prefix(parent).map_err(|_| Error::Unreadable)?;
                // An empty rest would leave a slash at the end.
                return Ok(if rest.as_os_str().is_empty() {
                    real
                } else {
                    real.join(rest)
                });
            }
            Err(error) if is_absent(&error) => {}
            Err(_) => return Err(Error::Unreadable),
        }
    }
    Err(Error::Missing)
}

/// Also below what is no folder any more.
pub(crate) fn is_absent(error: &io::Error) -> bool {
    use io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

fn folder(directory: &str) -> Result<PathBuf, Error> {
    let path = fs::canonicalize(directory).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => Error::Missing,
        _ => Error::Unreadable,
    })?;
    if path.is_dir() {
        Ok(path)
    } else {
        Err(Error::NotAFolder)
    }
}

/// Does `work` in the repository within ten seconds.
fn within<T>(
    layout: Layout,
    limit: &'static Semaphore,
    work: impl AsyncFnOnce(Repository) -> Result<T, Error>,
) -> Result<T, Error> {
    let _permit = limit.try_acquire().map_err(|_| Error::Busy)?;
    tokio::runtime::Handle::current().block_on(async {
        let work = async { work(Repository::open(layout).await?).await };
        tokio::time::timeout(Duration::from_secs(10), work)
            .await
            .map_err(|_| Error::TimedOut)?
    })
}

/// The top folder of the checkout around `directory`.
pub(crate) fn top(directory: &str) -> Option<String> {
    let top = Layout::find(&folder(directory).ok()?).ok()?.root;
    (top.to_str().map(str::to_owned)).filter(|path| viewer_path_is_valid(path))
}

/// Has an operation that opens the review of a branch name the [`top`] folder,
/// wherever in the checkout it is opened. The review is about all of it, so
/// there is one, with one set of comments.
pub(crate) async fn at_top(op: &mut Value) {
    let source = op.get("source").filter(|source| source["branch"] == true);
    let directory = source.and_then(|source| source["directory"].as_str());
    let Some(directory) = directory.filter(|path| viewer_path_is_valid(path)) else {
        return;
    };
    let directory = directory.to_owned();
    let top = tokio::task::spawn_blocking(move || top(&directory));
    // What is wrong with a folder the comparison says. One that does not answer
    // must not hold up the other operations.
    if let Ok(Ok(Some(top))) = tokio::time::timeout(Duration::from_secs(1), top).await {
        op["source"]["directory"] = top.into();
    }
}

/// The patch of a comparison, which is valid, with its heading.
pub(crate) fn compare(diff: &Comparison) -> Result<Vec<u8>, Error> {
    let layout = Layout::find(&folder(&diff.directory)?)?;
    within(layout, &COMPARING, async |repository| {
        repository.compare(diff).await
    })
}

/// How the file at a [`real_path`] differs from the last commit or from the
/// start of the branch, unless the stamp `known` still holds. With the answer
/// comes its stamp.
pub(crate) fn file_change(
    path: &Path,
    since: Option<&Fork>,
    known: Option<&str>,
) -> Result<Option<(String, FileChange)>, Error> {
    let layout = Layout::find(path.parent().ok_or(Error::NotARepository)?)?;
    let stamp = layout.stamp(path, since)?;
    if known == Some(stamp.as_str()) {
        return Ok(None);
    }
    let name = path
        .strip_prefix(&layout.root)
        .ok()
        .and_then(Path::to_str)
        .ok_or(Error::Unreadable)?;
    let change = within(layout.clone(), &MARKING, async |repository| {
        let (since, _) = repository.since(since).await?;
        repository.file_change(&since, name).await
    })?;
    let unchanged = FileChange {
        status: Status::Unchanged,
        patch: None,
    };
    Ok(Some((stamp, change.unwrap_or(unchanged))))
}

/// The files below a folder that differ from the last commit or from the start
/// of the branch.
pub(crate) fn folder_changes(
    directory: &str,
    since: Option<&Fork>,
) -> Result<FolderChanges, Error> {
    let path = folder(directory)?;
    let layout = Layout::find(&path)?;
    let below = path
        .strip_prefix(&layout.root)
        .ok()
        .and_then(Path::to_str)
        .ok_or(Error::Unreadable)?
        .to_owned();
    let head = layout.head()?;
    let ((found, whole), mut standing) = within(layout, &MARKING, async |repository| {
        let (since, standing) = repository.since(since).await?;
        let path = if below.is_empty() { "." } else { &below };
        Ok((repository.changed(&since, path).await?, standing))
    })?;
    standing.branch = branch_of(&head)
        .filter(|name| branch_name_is_valid(name))
        .map(str::to_owned);
    let mut entries = BTreeMap::new();
    let mut incomplete = !whole;
    let mut left = MAX_NAMES;
    for (status, name) in found {
        let name = if below.is_empty() {
            Some(name.as_str())
        } else {
            name.strip_prefix(&below).and_then(|n| n.strip_prefix('/'))
        };
        // The folder itself is named when it is a repository of its own that
        // this one does not track.
        let Some(name) = name.filter(|name| !name.is_empty()) else {
            continue;
        };
        if locate(directory, name).is_none()
            || name.len() > left
            || (entries.len() == MAX_CHANGES && !entries.contains_key(name))
        {
            incomplete = true;
            continue;
        }
        if entries.insert(name.to_owned(), status).is_none() {
            left -= name.len();
        }
    }
    Ok(FolderChanges {
        entries: entries
            .into_iter()
            .map(|(path, status)| Changed { path, status })
            .collect(),
        incomplete,
        standing,
    })
}

/// How much the comparison of a branch in `directory` would show.
pub(crate) fn summary(directory: &str, base: Option<&str>) -> Result<Summary, Error> {
    let layout = Layout::find(&folder(directory)?)?;
    within(layout, &ASKING, async |repository| {
        repository.summary(base).await
    })
}

/// The branches that the checkout around `directory` can be compared with, and
/// the other worktrees of its repository.
pub(crate) fn choices(directory: &str) -> Result<Choices, Error> {
    let layout = Layout::find(&folder(directory)?)?;
    let worktrees = worktrees::others(&layout);
    let branches = within(layout, &ASKING, async |repository| {
        repository.branches().await
    })?;
    Ok(Choices {
        branches,
        worktrees,
    })
}

//! Run only built-in reads, against a private Git directory. In particular
//! --no-ext-diff and --no-textconv alone would still allow clean filters.
//! Use a private index. Accept only literal repository format and worktree
//! settings. Includes, hooks, attributes from info/, remotes and helpers stay out.
use super::{file_version, files, Code, MAX_FILE_BYTES};
use sha2::{Digest, Sha256};
use splitty_core::mux::diff::Comparison;
use splitty_core::protocol::changes::{
    locate, Changed, FileChange, FolderChanges, Status, MAX_CHANGES,
};
use splitty_core::protocol::folders::MAX_NAMES;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, sync::Semaphore};

const PER_FILE: usize = 2 * 1024 * 1024;
/// The most output of one status or of one file's patch. What a status has
/// beyond it is left out.
pub(super) const OUTPUT_BYTES: u64 = 2 * 1024 * 1024;
static RUNNING: Semaphore = Semaphore::const_new(4);
/// Files and folders shown against the last commit, apart from the
/// comparisons that somebody has opened.
static MARKING: Semaphore = Semaphore::const_new(4);

struct Repository {
    root: PathBuf,
    private: tempfile::TempDir,
    config: Option<fs::File>,
    objects: PathBuf,
}

#[cfg(unix)]
fn optional_file(path: &Path, limit: u64) -> Result<Option<fs::File>, Code> {
    match files::open_regular(path) {
        Ok((file, meta)) if meta.len() <= limit => Ok(Some(file)),
        Err(files::OpenError::Missing) => Ok(None),
        _ => Err(Code::Git),
    }
}

/// Copies `src` with the time of its last change. Git reads the content of a
/// file again only if it is not older than the index: with the time of the copy
/// an edit of equal length in the second of the last commit would be missed.
#[cfg(unix)]
fn snapshot(src: &Path, dst: &Path, limit: u64) -> Result<(), Code> {
    use std::io::{self, Read};
    let Some(file) = optional_file(src, limit)? else {
        return Ok(());
    };
    let changed = file.metadata().and_then(|meta| meta.modified());
    let changed = changed.map_err(|_| Code::Git)?;
    let mut copy = fs::File::create_new(dst).map_err(|_| Code::Git)?;
    let size = io::copy(&mut file.take(limit + 1), &mut copy).map_err(|_| Code::Git)?;
    if size > limit {
        return Err(Code::Git);
    }
    copy.set_modified(changed).map_err(|_| Code::Git)
}

/// Git parses the original config only as data. Reconstruct a fresh config
/// from fixed keys and literal values. No paths or arbitrary text survive.
fn safe_config(bytes: &[u8]) -> String {
    let mut config = String::from("[core]\n");
    let mut sha256 = false;
    for raw in bytes.split(|b| *b == 0) {
        let Ok(item) = std::str::from_utf8(raw) else {
            continue;
        };
        let (key, value) = item.split_once('\n').unwrap_or((item, "true"));
        let value = value.to_ascii_lowercase();
        let boolean = matches!(
            value.as_str(),
            "0" | "1" | "true" | "false" | "yes" | "no" | "on" | "off"
        );
        match key {
            "core.filemode" | "core.symlinks" if boolean => {}
            "core.autocrlf" if boolean || value == "input" => {}
            "core.eol" if matches!(value.as_str(), "lf" | "crlf" | "native") => {}
            "extensions.objectformat" => {
                sha256 = value == "sha256";
                continue;
            }
            _ => continue,
        }
        config.push_str(&format!("{} = {value}\n", &key[5..]));
    }
    if sha256 {
        config.push_str("repositoryformatversion = 1\n[extensions]\nobjectformat = sha256\n");
    }
    config
}

fn small_file(path: &Path) -> Result<String, Code> {
    let (file, meta) = files::open_regular(path).map_err(|_| Code::Git)?;
    if meta.len() > 8192 {
        return Err(Code::Git);
    }
    let bytes = files::read_at(&file, 0, meta.len()).map_err(|_| Code::Git)?;
    String::from_utf8(bytes).map_err(|_| Code::Git)
}

/// Where the repository of a directory keeps what a comparison reads.
struct Layout {
    root: PathBuf,
    git: PathBuf,
    common: PathBuf,
}

impl Layout {
    /// The repository around `directory`, a canonical path.
    fn find(directory: &Path) -> Result<Option<Self>, Code> {
        // Like Git, pass over a folder that only has the name.
        let is_repository = |dot: PathBuf| dot.is_file() || dot.join("HEAD").exists();
        let mut around = directory.ancestors();
        let Some(root) = around.find(|path| is_repository(path.join(".git"))) else {
            return Ok(None);
        };
        let dot = root.join(".git");
        let git = if dot.is_dir() {
            dot
        } else {
            let link = small_file(&dot)?;
            root.join(link.trim_end().strip_prefix("gitdir: ").ok_or(Code::Git)?)
        };
        let common = if git.join("commondir").exists() {
            git.join(small_file(&git.join("commondir"))?.trim_end())
        } else {
            git.clone()
        };
        Ok(Some(Self {
            root: root.to_owned(),
            git,
            common,
        }))
    }

    /// Changes with whatever decides how `file` compares with the last
    /// commit, so a repeated question can be answered without running Git.
    fn stamp(&self, file: &Path) -> Result<String, Code> {
        let mut hash = Sha256::new();
        let mut note = |path: &Path| {
            if let Ok(meta) = fs::metadata(path) {
                hash.update(file_version(&meta));
                // Git compares the executable bit, which leaves the rest as it is.
                #[cfg(unix)]
                hash.update(std::os::unix::fs::MetadataExt::mode(&meta).to_le_bytes());
            }
            hash.update([0]);
        };
        note(file);
        for path in ["packed-refs", "config", "info/exclude"] {
            note(&self.common.join(path));
        }
        note(&self.git.join("index"));
        for folder in file.ancestors().skip(1) {
            note(&folder.join(".gitignore"));
            note(&folder.join(".gitattributes"));
            if folder == self.root {
                break;
            }
        }
        let head = small_file(&self.git.join("HEAD"))?;
        hash.update(&head);
        if let Some(name) = head.trim_end().strip_prefix("ref: refs/") {
            if !name.starts_with('/') && !name.split('/').any(|part| part == "..") {
                // Absent when the branch is packed or has no commit yet.
                let commit = small_file(&self.common.join("refs").join(name));
                hash.update(commit.unwrap_or_default());
            }
        }
        Ok(hex::encode(&hash.finalize()[..16]))
    }
}

impl Repository {
    #[cfg(unix)]
    fn open(layout: Layout) -> Result<Self, Code> {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let Layout { root, git, common } = layout;
        let private = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .map_err(|_| Code::Git)?;
        let tmp = private.path();
        // A stat-only change can make git diff refresh the index even
        // with GIT_OPTIONAL_LOCKS=0. Never point it at the original.
        snapshot(&git.join("index"), &tmp.join("index"), 64 * 1024 * 1024)?;
        fs::create_dir(tmp.join("info")).map_err(|_| Code::Git)?;
        snapshot(
            &common.join("info/exclude"),
            &tmp.join("info/exclude"),
            1024 * 1024,
        )?;
        let config = optional_file(&common.join("config"), 1024 * 1024)?;
        let head = small_file(&git.join("HEAD"))?;
        fs::write(tmp.join("HEAD"), head).map_err(|_| Code::Git)?;
        for entry in ["refs", "packed-refs", "shallow"] {
            if common.join(entry).exists() {
                symlink(common.join(entry), tmp.join(entry)).map_err(|_| Code::Git)?;
            }
        }
        let objects = common.join("objects");
        if !objects.is_dir() || !tmp.join("refs").is_dir() {
            return Err(Code::Git);
        }
        Ok(Self {
            root,
            private,
            config,
            objects,
        })
    }

    // Desktop services on Windows run inside WSL.
    #[cfg(not(unix))]
    fn open(_: Layout) -> Result<Self, Code> {
        Err(Code::Git)
    }

    async fn run(&self, args: &[&str], limit: u64) -> Result<Vec<u8>, Code> {
        self.run_with_input(args, limit, Stdio::null()).await
    }

    async fn run_with_input(
        &self,
        args: &[&str],
        limit: u64,
        input: Stdio,
    ) -> Result<Vec<u8>, Code> {
        match self.run_up_to(args, limit, input).await? {
            (data, true) => Ok(data),
            _ => Err(Code::DiffTooLarge),
        }
    }

    /// The first `limit` bytes of the output, and whether that is all of it.
    async fn run_up_to(
        &self,
        args: &[&str],
        limit: u64,
        input: Stdio,
    ) -> Result<(Vec<u8>, bool), Code> {
        let mut child = Command::new("git")
            .current_dir(&self.root)
            .env_clear()
            .env("PATH", "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_DIR", self.private.path())
            .env("GIT_WORK_TREE", &self.root)
            .env("GIT_OBJECT_DIRECTORY", &self.objects)
            .args([
                "--no-pager",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.quotePath=false",
                "-c",
                "core.bigFileThreshold=2m",
            ])
            .args(args)
            .stdin(input)
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| Code::Git)?;
        let mut data = Vec::new();
        child
            .stdout
            .take()
            .ok_or(Code::Git)?
            .take(limit + 1)
            .read_to_end(&mut data)
            .await
            .map_err(|_| Code::Git)?;
        if data.len() as u64 > limit {
            // Dropping the child ends it.
            data.truncate(usize::try_from(limit).map_err(|_| Code::Git)?);
            return Ok((data, false));
        }
        if !child.wait().await.is_ok_and(|s| s.success()) {
            return Err(Code::Git);
        }
        Ok((data, true))
    }

    async fn configure(&self) -> Result<(), Code> {
        if let Some(config) = &self.config {
            let input = Stdio::from(config.try_clone().map_err(|_| Code::Git)?);
            let bytes = self
                .run_with_input(
                    &["config", "--no-includes", "--null", "--file", "-", "--list"],
                    2 * 1024 * 1024,
                    input,
                )
                .await?;
            fs::write(self.private.path().join("config"), safe_config(&bytes))
                .map_err(|_| Code::Git)?;
        }
        Ok(())
    }

    async fn compare(&self, diff: &Comparison) -> Result<Vec<u8>, Code> {
        self.configure().await?;
        let mut args = vec![
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            // Show gitlink changes without inspecting a nested working tree.
            "--ignore-submodules=dirty",
            "--submodule=short",
            "--find-renames",
            "-l200",
        ];
        let oid;
        if let Some(base) = &diff.base {
            let commit = format!("{base}^{{commit}}");
            let bytes = self
                .run(&["rev-parse", "--verify", "--end-of-options", &commit], 256)
                .await
                .map_err(|_| Code::Revision)?;
            oid = String::from_utf8(bytes).map_err(|_| Code::Revision)?;
            let id = oid.trim();
            if !matches!(id.len(), 40 | 64) || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(Code::Revision);
            }
            args.push(id);
        } else if diff.staged {
            args.push("--cached");
        }
        args.push("--");
        let mut patch = self.run(&args, MAX_FILE_BYTES).await?;
        let mut size = 0;
        for line in patch.split_inclusive(|c| *c == b'\n') {
            if line.starts_with(b"diff --git ") {
                size = 0;
            }
            size += line.len();
            if size > PER_FILE {
                return Err(Code::DiffTooLarge);
            }
        }
        if !diff.staged {
            let other = self
                .run(
                    &["ls-files", "--others", "--exclude-standard", "--"],
                    MAX_FILE_BYTES - patch.len() as u64,
                )
                .await?;
            for path in other.split_inclusive(|c| *c == b'\n') {
                if patch.len() + path.len() + 11 > MAX_FILE_BYTES as usize {
                    return Err(Code::DiffTooLarge);
                }
                patch.extend_from_slice(b"Untracked: ");
                patch.extend_from_slice(path);
            }
        }
        Ok(patch)
    }

    /// The paths at and below `path` that differ from the last commit, and
    /// whether that is all of them. Renames are a deleted and a new file.
    async fn status(&self, path: &str) -> Result<(Vec<(Status, String)>, bool), Code> {
        // With another ref storage HEAD is a placeholder, and every file
        // would pass for a new one.
        if small_file(&self.private.path().join("HEAD"))?.contains("refs/heads/.invalid") {
            return Err(Code::Git);
        }
        self.configure().await?;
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
            let is_kept = || {
                let meta = fs::symlink_metadata(self.root.join(name));
                meta.is_ok_and(|meta| !meta.is_dir())
            };
            if status == Status::Deleted && is_kept() {
                continue;
            }
            found.push((status, name.to_owned()));
        }
        Ok((found, whole))
    }

    async fn file_change(&self, path: &str) -> Result<Option<FileChange>, Code> {
        let (found, _) = self.status(path).await?;
        let Some((status, _)) = found.into_iter().find(|(_, name)| name == path) else {
            return Ok(None);
        };
        if status == Status::New {
            return Ok(Some(FileChange {
                status,
                patch: None,
            }));
        }
        let args = [
            "--literal-pathspecs",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--ignore-submodules=dirty",
            "--submodule=short",
            "HEAD",
            "--",
            path,
        ];
        let patch = match self.run(&args, OUTPUT_BYTES).await {
            Ok(patch) => Some(String::from_utf8_lossy(&patch).into_owned()),
            Err(Code::DiffTooLarge) => None,
            Err(code) => return Err(code),
        };
        // What is staged can be undone in the working tree. A conflict stays
        // one until it is resolved, whatever the file holds.
        let patch = patch.filter(|patch| !patch.is_empty() || status != Status::Conflicted);
        Ok((patch.as_deref() != Some("")).then_some(FileChange { status, patch }))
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

/// Follows links like the read of the document does. What no longer exists
/// is placed below the nearest folder that does.
fn real_path(path: &Path) -> Result<PathBuf, Code> {
    for parent in path.ancestors() {
        match fs::canonicalize(parent) {
            Ok(real) => {
                let rest = path.strip_prefix(parent).map_err(|_| Code::Unreadable)?;
                // An empty rest would leave a slash at the end.
                return Ok(if rest.as_os_str().is_empty() {
                    real
                } else {
                    real.join(rest)
                });
            }
            Err(error) if is_absent(&error) => {}
            Err(_) => return Err(Code::Unreadable),
        }
    }
    Err(Code::NotFound)
}

/// Also below what is no folder any more.
fn is_absent(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

fn wait<T>(work: impl std::future::Future<Output = Result<T, Code>>) -> Result<T, Code> {
    tokio::runtime::Handle::current().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), work)
            .await
            .map_err(|_| Code::GitTimeout)?
    })
}

/// How a file differs from the last commit, unless `known` still holds. With
/// the version of the document shown, the answer is about that version.
pub(super) fn file_change(
    path: &str,
    document: Option<&str>,
    known: Option<&str>,
) -> Result<Option<(String, FileChange)>, Code> {
    let path = real_path(Path::new(path))?;
    let version = || match fs::metadata(&path) {
        Ok(meta) if meta.is_file() => Ok(Some(file_version(&meta))),
        Ok(_) => Err(Code::NotAFile),
        Err(error) if is_absent(&error) => Ok(None),
        Err(_) => Err(Code::Unreadable),
    };
    let before = version()?;
    if document.is_some() && document != before.as_deref() {
        return Err(Code::Changed);
    }
    let parent = path.parent().ok_or(Code::NotARepository)?;
    let layout = Layout::find(parent)?.ok_or(Code::NotARepository)?;
    let stamp = layout.stamp(&path)?;
    if known == Some(stamp.as_str()) {
        return Ok(None);
    }
    let name = path
        .strip_prefix(&layout.root)
        .ok()
        .and_then(Path::to_str)
        .ok_or(Code::Unreadable)?;
    let _permit = MARKING.try_acquire().map_err(|_| Code::Busy)?;
    let repo = Repository::open(layout)?;
    let change = wait(repo.file_change(name))?;
    if version()? != before {
        return Err(Code::Changed);
    }
    let change = match change {
        Some(change) => change,
        None if before.is_none() => return Err(Code::NotFound),
        None => FileChange {
            status: Status::Unchanged,
            patch: None,
        },
    };
    Ok(Some((stamp, change)))
}

/// The files below a folder that differ from the last commit.
pub(super) fn folder_changes(directory: &str) -> Result<FolderChanges, Code> {
    let path = fs::canonicalize(directory).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => Code::NotFound,
        _ => Code::Unreadable,
    })?;
    if !path.is_dir() {
        return Err(Code::NotAFile);
    }
    let layout = Layout::find(&path)?.ok_or(Code::NotARepository)?;
    let below = path
        .strip_prefix(&layout.root)
        .ok()
        .and_then(Path::to_str)
        .ok_or(Code::Unreadable)?
        .to_owned();
    let _permit = MARKING.try_acquire().map_err(|_| Code::Busy)?;
    let repo = Repository::open(layout)?;
    let (found, whole) = wait(repo.status(if below.is_empty() { "." } else { &below }))?;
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
    })
}

/// Called from the blocking viewer worker, also for anchors and reviews.
pub(super) fn read(diff: &Comparison) -> Result<Vec<u8>, Code> {
    if !diff.is_valid() {
        return Err(Code::Invalid);
    }
    let _permit = RUNNING.try_acquire().map_err(|_| Code::Busy)?;
    let directory = fs::canonicalize(&diff.directory).map_err(|_| Code::Git)?;
    let repo = Repository::open(Layout::find(&directory)?.ok_or(Code::Git)?)?;
    wait(repo.compare(diff))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    /// Git compares whole seconds, and looks into a file that is as new as
    /// the index.
    #[tokio::test]
    async fn an_edit_of_equal_length_in_the_second_of_the_commit_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let git = |args: &[&str]| {
            let mut git = std::process::Command::new("git");
            git.current_dir(&root)
                .env_clear()
                .env("PATH", "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args(["-c", "user.name=test"])
                .args(["-c", "user.email=test@example.invalid"])
                .args(args);
            assert!(git.status().unwrap().success(), "{args:?}");
        };
        git(&["init", "-q"]);
        let file = root.join("tracked");
        let second = |path: &Path| fs::metadata(path).unwrap().mtime();
        let same_second = (0..50).any(|attempt| {
            fs::write(&file, format!("{attempt:02} one\n")).unwrap();
            let before = second(&file);
            git(&["add", "."]);
            git(&["commit", "-qm", "base"]);
            fs::write(&file, format!("{attempt:02} two\n")).unwrap();
            before == second(&file) && before == second(&root.join(".git/index"))
        });
        assert!(same_second, "no commit and edit within a second");
        // The comparison itself happens later.
        let edited = second(&file);
        let clock = root.join(".git/clock");
        while {
            fs::write(&clock, "").unwrap();
            second(&clock) == edited
        } {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let repo = Repository::open(Layout::find(&root).unwrap().unwrap()).unwrap();
        let (found, _) = repo.status(".").await.unwrap();
        assert_eq!(found, [(Status::Modified, "tracked".to_owned())]);
        let change = repo.file_change("tracked").await.unwrap().unwrap();
        assert!(change.patch.unwrap().contains("one\n+"));
    }
}

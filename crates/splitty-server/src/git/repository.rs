//! Finding a repository, and running Git on a private copy of its metadata.
//!
//! Only built-in reads run. --no-ext-diff and --no-textconv alone would still
//! allow clean filters, so Git gets a directory with an index, a HEAD and an
//! object directory of its own. Of the configuration it gets the format and
//! how the working tree is written. Includes, hooks, attributes from info/,
//! remotes and helpers stay out.
use super::{patch, Error};
use sha2::{Digest, Sha256};
use splitty_core::mux::diff::branch_name_is_valid;
use splitty_core::protocol::changes::Fork;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdout, Command};
use tokio::task::JoinHandle;

const MAX_INDEX: u64 = 64 * 1024 * 1024;
const MAX_SETTINGS: u64 = 1024 * 1024;
/// HEAD, a loose ref, or a file that leads to another folder.
const MAX_SMALL: u64 = 8192;

/// Opens a regular file without waiting for the other end of a pipe.
fn open(path: &Path) -> io::Result<(fs::File, fs::Metadata)> {
    let no_file = || Err(io::ErrorKind::InvalidInput.into());
    if !fs::metadata(path)?.is_file() {
        return no_file();
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // It may have become a pipe since.
        options.custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOCTTY);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if meta.is_file() {
        Ok((file, meta))
    } else {
        no_file()
    }
}

/// Whether Git can read what is at `path`. Of a link that is where it leads.
pub(super) fn readable(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file() || open(path).is_ok())
}

fn open_if_any(path: &Path, limit: u64) -> Result<Option<fs::File>, Error> {
    match open(path) {
        Ok((file, meta)) if meta.len() <= limit => Ok(Some(file)),
        Err(error) if super::is_absent(&error) => Ok(None),
        _ => Err(Error::Git),
    }
}

/// Copies `src` with the time of its last change. Git reads the content of a
/// file again only if it is not older than the index: with the time of the copy
/// an edit of equal length in the second of the last commit would be missed.
fn snapshot(src: &Path, dst: &Path, limit: u64) -> Result<(), Error> {
    use std::io::Read;
    let Some(file) = open_if_any(src, limit)? else {
        return Ok(());
    };
    let changed = file.metadata().and_then(|meta| meta.modified());
    let changed = changed.map_err(|_| Error::Git)?;
    let mut copy = fs::File::create_new(dst).map_err(|_| Error::Git)?;
    let size = io::copy(&mut file.take(limit + 1), &mut copy).map_err(|_| Error::Git)?;
    if size > limit {
        return Err(Error::Git);
    }
    copy.set_modified(changed).map_err(|_| Error::Git)
}

/// Copies the file that holds most of a split index. The index names it by its
/// hash, and those of earlier ones stay beside it for weeks. Git renews the time
/// of that file, so a link to it would not do.
fn snapshot_shared_index(git: &Path, private: &Path) -> Result<(), Error> {
    let is_shared = |file: fs::DirEntry| {
        let name = file.file_name();
        name.as_encoded_bytes().starts_with(b"sharedindex.")
    };
    let mut files = fs::read_dir(git).map_err(|_| Error::Git)?.flatten();
    if !files.any(is_shared) {
        return Ok(());
    }
    let index = fs::read(private.join("index")).map_err(|_| Error::Git)?;
    let named = (index.windows(4).enumerate())
        .filter(|(_, part)| part == b"link")
        .filter_map(|(at, _)| {
            // The name of the extension and its size come before the hash.
            let (size, data) = index.get(at + 4..)?.split_first_chunk()?;
            data.get(..usize::try_from(u32::from_be_bytes(*size)).ok()?)
        })
        .flat_map(|data| [data.get(..20), data.get(..32)])
        .flatten()
        .map(|hash| format!("sharedindex.{}", hex::encode(hash)))
        .find(|name| git.join(name).exists());
    match named {
        Some(name) => snapshot(&git.join(&name), &private.join(&name), MAX_INDEX),
        None => Ok(()),
    }
}

/// The text of a file of Git's that has to be there.
pub(super) fn small_file(path: &Path) -> Result<String, Error> {
    use std::io::Read;
    let mut text = String::new();
    let file = open_if_any(path, MAX_SMALL)?.ok_or(Error::Git)?;
    file.take(MAX_SMALL)
        .read_to_string(&mut text)
        .map_err(|_| Error::Git)?;
    Ok(text)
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

/// The full name of a ref that a file of Git's leads to.
fn symbolic(text: &str) -> Option<&str> {
    let name = text.trim_end().strip_prefix("ref: ")?;
    let is_inside = name.starts_with("refs/") && !name.split('/').any(|part| part == "..");
    is_inside.then_some(name)
}

/// The name of the branch that HEAD holds, as it is in the file. A commit has
/// none.
pub(super) fn branch_of(head: &str) -> Option<&str> {
    symbolic(head)?.strip_prefix("refs/heads/")
}

/// A branch of the repository or of a remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Branch {
    /// As people write it, such as `origin/main`.
    pub(super) name: String,
    /// As Git keeps it, such as `refs/remotes/origin/main`.
    pub(super) full: String,
}

impl Branch {
    pub(super) fn local(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            full: format!("refs/heads/{name}"),
        }
    }

    pub(super) fn remote(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            full: format!("refs/remotes/{name}"),
        }
    }

    /// What `name` can stand for. A branch of the repository comes first.
    pub(super) fn named(name: &str) -> [Self; 2] {
        [Self::local(name), Self::remote(name)]
    }
}

/// Where the repository of a directory keeps what a comparison reads.
#[derive(Clone, Debug)]
pub(super) struct Layout {
    pub(super) root: PathBuf,
    /// The files of this checkout.
    pub(super) git: PathBuf,
    /// The files that all worktrees share.
    pub(super) common: PathBuf,
}

impl Layout {
    /// The repository around `directory`, a canonical path.
    pub(super) fn find(directory: &Path) -> Result<Self, Error> {
        // Like Git, pass over a folder that only has the name.
        let is_repository = |dot: PathBuf| dot.is_file() || dot.join("HEAD").exists();
        let mut around = directory.ancestors();
        let root = around
            .find(|path| is_repository(path.join(".git")))
            .ok_or(Error::NotARepository)?;
        let dot = root.join(".git");
        let git = if dot.is_dir() {
            dot
        } else {
            let link = small_file(&dot)?;
            root.join(link.trim_end().strip_prefix("gitdir: ").ok_or(Error::Git)?)
        };
        let common = if git.join("commondir").exists() {
            git.join(small_file(&git.join("commondir"))?.trim_end())
        } else {
            git.clone()
        };
        Ok(Self {
            root: root.to_owned(),
            git,
            common,
        })
    }

    pub(super) fn is_linked(&self) -> bool {
        self.git != self.common
    }

    /// The file in the working tree that Git names.
    pub(super) fn path(&self, name: &[u8]) -> PathBuf {
        #[cfg(unix)]
        let name = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(name);
        #[cfg(not(unix))]
        let name = String::from_utf8_lossy(name).into_owned();
        self.root.join(name)
    }

    /// HEAD of this checkout. With another ref storage it is a placeholder, and
    /// every file would pass for a new one.
    pub(super) fn head(&self) -> Result<String, Error> {
        let head = small_file(&self.git.join("HEAD"))?;
        match branch_of(&head) {
            Some(".invalid") => Err(Error::Git),
            _ => Ok(head),
        }
    }

    /// The branches that can be the main one. The first group of which any
    /// exists counts. Nobody fetches, so they are as the last fetch left them.
    pub(super) fn main_branches(&self) -> Vec<Vec<Branch>> {
        let refs = self.common.join("refs/remotes/origin/HEAD");
        let named = small_file(&refs).ok();
        let named = named.as_deref().and_then(symbolic);
        let named = named.and_then(|full| full.strip_prefix("refs/remotes/origin/"));
        let of_remote = |name: &str| Branch::remote(&format!("origin/{name}"));
        let mut groups = Vec::new();
        if let Some(name) = named {
            groups.push(vec![Branch::local(name), of_remote(name)]);
        }
        groups.push(
            (["main", "master"].map(Branch::local).into_iter())
                .chain(["main", "master"].map(of_remote))
                .collect(),
        );
        if self.is_linked() {
            let main = small_file(&self.common.join("HEAD")).ok();
            let main = main.as_deref().and_then(branch_of).map(Branch::local);
            groups.extend(main.map(|main| vec![main]));
        }
        for group in &mut groups {
            group.retain(|branch| branch_name_is_valid(&branch.name));
        }
        groups
    }

    /// Changes with whatever decides how `file` compares with the last commit
    /// or with `since`, so a repeated question can be answered without running
    /// Git.
    pub(super) fn stamp(&self, file: &Path, since: Option<&Fork>) -> Result<String, Error> {
        let mut hash = Sha256::new();
        let mut note = |path: &Path| {
            if let Ok(meta) = fs::metadata(path) {
                let changed = meta.modified().ok();
                hash.update(format!("{} {changed:?}", meta.len()));
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    // Git compares the executable bit, which leaves the rest as it is.
                    hash.update(format!(" {} {}", meta.ino(), meta.mode()));
                }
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
        if since.is_some() {
            note(&self.common.join("shallow"));
        }
        let head = self.head()?;
        hash.update(&head);
        let mut refs: Vec<_> = symbolic(&head).map(str::to_owned).into_iter().collect();
        if let Some(fork) = since {
            hash.update(format!("{fork:?}"));
            refs.extend(match &fork.base {
                Some(base) => Branch::named(base).map(|branch| branch.full).to_vec(),
                None => (self.main_branches().into_iter().flatten())
                    .map(|branch| branch.full)
                    .collect(),
            });
        }
        for name in refs {
            // Absent when the branch is packed or has no commit yet.
            let commit = small_file(&self.common.join(&name)).unwrap_or_default();
            hash.update(format!("{name} {commit}"));
        }
        Ok(hex::encode(&hash.finalize()[..16]))
    }
}

/// The next piece of `input` up to `end` and with it, of which `limit` bytes are
/// kept. There is none at the end.
async fn next(
    input: &mut (impl AsyncBufRead + Unpin),
    end: u8,
    limit: usize,
    piece: &mut Vec<u8>,
) -> io::Result<bool> {
    piece.clear();
    let mut found = false;
    loop {
        let bytes = input.fill_buf().await?;
        if bytes.is_empty() {
            return Ok(found);
        }
        found = true;
        let at = bytes.iter().position(|byte| *byte == end);
        let bytes = &bytes[..at.map_or(bytes.len(), |at| at + 1)];
        piece.extend_from_slice(&bytes[..bytes.len().min(limit - piece.len())]);
        let read = bytes.len();
        input.consume(read);
        if at.is_some() {
            return Ok(true);
        }
    }
}

/// How many folders Git complains that it cannot read. It passes over them, and
/// succeeds. This reads on to the end, so that Git never waits for a reader.
async fn unreadable(complaints: ChildStderr) -> usize {
    const UNREADABLE: &[u8] = b"warning: could not open directory ";
    let mut complaints = BufReader::new(complaints);
    let (mut line, mut count) = (Vec::new(), 0);
    while let Ok(true) = next(&mut complaints, b'\n', UNREADABLE.len(), &mut line).await {
        count += usize::from(line == UNREADABLE);
    }
    count
}

/// Git at work: its output, and what comes of [`unreadable`].
type Running = (Child, ChildStdout, JoinHandle<usize>);

/// A repository with the private files that Git runs on.
pub(super) struct Repository {
    pub(super) layout: Layout,
    private: tempfile::TempDir,
}

impl Repository {
    #[cfg(unix)]
    pub(super) async fn open(layout: Layout) -> Result<Self, Error> {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{symlink, PermissionsExt};
        let Layout { git, common, .. } = &layout;
        let private = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .map_err(|_| Error::Git)?;
        let tmp = private.path();
        // A stat-only change can make git diff refresh the index even
        // with GIT_OPTIONAL_LOCKS=0. Never point it at the original.
        snapshot(&git.join("index"), &tmp.join("index"), MAX_INDEX)?;
        snapshot_shared_index(git, tmp)?;
        for folder in ["info", "objects/info"] {
            fs::create_dir_all(tmp.join(folder)).map_err(|_| Error::Git)?;
        }
        let exclude = "info/exclude";
        snapshot(&common.join(exclude), &tmp.join(exclude), MAX_SETTINGS)?;
        fs::write(tmp.join("HEAD"), layout.head()?).map_err(|_| Error::Git)?;
        for entry in ["refs", "packed-refs", "shallow"] {
            if common.join(entry).exists() {
                symlink(common.join(entry), tmp.join(entry)).map_err(|_| Error::Git)?;
            }
        }
        // Git reads the objects of the repository, and would write here. The
        // path is a line of a file.
        let objects = fs::canonicalize(common.join("objects")).map_err(|_| Error::Git)?;
        let line = objects.as_os_str().as_bytes();
        if !objects.is_dir() || !tmp.join("refs").is_dir() || line.contains(&b'\n') {
            return Err(Error::Git);
        }
        fs::write(tmp.join("objects/info/alternates"), line).map_err(|_| Error::Git)?;
        let config = open_if_any(&common.join("config"), MAX_SETTINGS)?;
        let repository = Self { layout, private };
        if let Some(config) = config {
            let args = ["config", "--no-includes", "--null", "--file", "-", "--list"];
            let (list, whole) = repository
                .run_up_to(&args, 2 * MAX_SETTINGS, Stdio::from(config))
                .await?;
            if !whole {
                return Err(Error::Git);
            }
            fs::write(repository.private("config"), safe_config(&list)).map_err(|_| Error::Git)?;
        }
        Ok(repository)
    }

    // Desktop services on Windows run inside WSL.
    #[cfg(not(unix))]
    pub(super) async fn open(_: Layout) -> Result<Self, Error> {
        Err(Error::Git)
    }

    pub(super) fn private(&self, name: &str) -> PathBuf {
        self.private.path().join(name)
    }

    fn start(&self, args: &[&str], input: Stdio) -> Result<Running, Error> {
        let mut child = Command::new("git")
            .current_dir(&self.layout.root)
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
            .env("GIT_WORK_TREE", &self.layout.root)
            .env("GIT_OBJECT_DIRECTORY", self.private("objects"))
            .args([
                "--no-pager",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.quotePath=false",
                // What is larger passes for binary.
                "-c",
                "core.bigFileThreshold=8m",
            ])
            .args(args)
            .stdin(input)
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| Error::Git)?;
        let output = child.stdout.take().ok_or(Error::Git)?;
        let complaints = child.stderr.take().ok_or(Error::Git)?;
        Ok((child, output, tokio::spawn(unreadable(complaints))))
    }

    /// All of an output that is at most `limit` bytes long.
    pub(super) async fn run(&self, args: &[&str], limit: u64) -> Result<Vec<u8>, Error> {
        match self.run_up_to(args, limit, Stdio::null()).await? {
            (data, true) => Ok(data),
            _ => Err(Error::TooLarge),
        }
    }

    /// The first `limit` bytes of the output, and whether that is everything.
    /// It is not where a folder cannot be read.
    pub(super) async fn run_up_to(
        &self,
        args: &[&str],
        limit: u64,
        input: Stdio,
    ) -> Result<(Vec<u8>, bool), Error> {
        let (mut child, output, unreadable) = self.start(args, input)?;
        let mut data = Vec::new();
        output
            .take(limit + 1)
            .read_to_end(&mut data)
            .await
            .map_err(|_| Error::Git)?;
        if data.len() as u64 > limit {
            // Dropping the child ends it.
            data.truncate(usize::try_from(limit).map_err(|_| Error::Git)?);
            return Ok((data, false));
        }
        if !child.wait().await.is_ok_and(|s| s.success()) {
            return Err(Error::Git);
        }
        Ok((data, matches!(unreadable.await, Ok(0))))
    }

    /// Hands the output on piece by piece, each up to `end` and with it, and
    /// answers with how many folders Git could not read. Nothing but the piece
    /// is kept, and of one that is too large for a patch only so much that it
    /// still is.
    pub(super) async fn each(
        &self,
        args: &[&str],
        end: u8,
        mut take: impl FnMut(&[u8]),
    ) -> Result<usize, Error> {
        const LIMIT: usize = patch::FILE_BYTES + 1;
        let (mut child, output, unreadable) = self.start(args, Stdio::null())?;
        let mut output = BufReader::with_capacity(64 * 1024, output);
        let mut piece = Vec::new();
        while (next(&mut output, end, LIMIT, &mut piece).await).map_err(|_| Error::Git)? {
            take(&piece);
        }
        if !child.wait().await.is_ok_and(|s| s.success()) {
            return Err(Error::Git);
        }
        unreadable.await.map_err(|_| Error::Git)
    }

    /// The one line that Git answers, or none where it answers with 1 because it
    /// has found nothing.
    pub(super) async fn ask(&self, args: &[&str]) -> Result<Option<String>, Error> {
        let (mut child, output, _) = self.start(args, Stdio::null())?;
        let mut line = String::new();
        output
            .take(MAX_SMALL)
            .read_to_string(&mut line)
            .await
            .map_err(|_| Error::Git)?;
        let status = child.wait().await.map_err(|_| Error::Git)?;
        match status.code() {
            Some(0) => Ok(Some(line.trim_end().to_owned())),
            Some(1) => Ok(None),
            _ => Err(Error::Git),
        }
    }

    /// Puts new files into the private index, as empty ones that somebody has
    /// edited since. Git then compares them like any other, and finds the ones
    /// that have only moved. Unlike `git add --intent-to-add` this writes no
    /// object: nobody reads the empty one.
    pub(super) async fn add(&self, names: &[&[u8]]) -> Result<(), Error> {
        const EMPTY: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
        const EMPTY_SHA256: &str =
            "473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813";
        if names.is_empty() {
            return Ok(());
        }
        let empty = match self.is_sha256() {
            true => EMPTY_SHA256,
            false => EMPTY,
        };
        let mut entries = Vec::new();
        for name in names {
            entries.extend_from_slice(format!("100644 {empty}\t").as_bytes());
            entries.extend_from_slice(name);
            entries.push(0);
        }
        let path = self.private("new");
        fs::write(&path, entries).map_err(|_| Error::Git)?;
        let input = fs::File::open(&path).map_err(|_| Error::Git)?;
        let args = ["update-index", "-z", "--index-info"];
        self.run_up_to(&args, MAX_SMALL, Stdio::from(input)).await?;
        Ok(())
    }

    /// The ID of a tree without files, which Git knows everywhere.
    pub(super) fn nothing(&self) -> &'static str {
        match self.is_sha256() {
            true => "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321",
            false => "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
        }
    }

    fn is_sha256(&self) -> bool {
        fs::read_to_string(self.private("config")).is_ok_and(|text| text.contains("sha256"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn of_a_long_piece_only_the_beginning_is_kept() {
        let mut input = BufReader::with_capacity(4, &b"a long one\n\nnext\nend"[..]);
        let (mut piece, mut found) = (Vec::new(), Vec::new());
        while next(&mut input, b'\n', 6, &mut piece).await.unwrap() {
            found.push(String::from_utf8(piece.clone()).unwrap());
        }
        assert_eq!(found, ["a long", "\n", "next\n", "end"]);
    }

    #[test]
    fn only_refs_are_followed() {
        assert_eq!(branch_of("ref: refs/heads/fix/a\n"), Some("fix/a"));
        for head in [
            "0123456789abcdef0123456789abcdef01234567\n",
            "ref: refs/remotes/origin/main\n",
            "ref: refs/heads/../../../etc/passwd\n",
            "ref: ../secret\n",
            "ref: /etc/passwd\n",
        ] {
            assert_eq!(branch_of(head), None, "{head}");
        }
    }

    #[test]
    fn of_the_settings_only_known_ones_with_known_values_remain() {
        let raw = b"core.filemode\nfalse\0core.hookspath\n/x\0core.autocrlf\ninput\0\
            core.eol\nlf\nfsmonitor = x\0extensions.objectformat\nsha256\0core.symlinks\0";
        assert_eq!(
            safe_config(raw),
            "[core]\nfilemode = false\nautocrlf = input\nsymlinks = true\n\
             repositoryformatversion = 1\n[extensions]\nobjectformat = sha256\n"
        );
    }
}

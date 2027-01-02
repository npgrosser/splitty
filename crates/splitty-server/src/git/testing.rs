//! Repositories for tests.
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

/// A repository on the branch `main`, in a folder that goes with it.
pub(crate) struct Repo {
    folder: tempfile::TempDir,
    pub(crate) root: PathBuf,
    minutes: Cell<u32>,
}

/// Runs Git in `folder` without the settings of whoever runs the tests.
fn run(folder: &Path, minutes: u32, args: &[&str]) -> Result<String, String> {
    let date = format!("2026-01-01T{:02}:{:02}:00Z", minutes / 60, minutes % 60);
    let output = Command::new("git")
        .current_dir(folder)
        .env_clear()
        .env("PATH", "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .args(["-c", "user.name=test"])
        .args(["-c", "user.email=test@example.invalid"])
        .args(["-c", "protocol.file.allow=always"])
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    match output.status.success() {
        true => Ok(text),
        false => Err(String::from_utf8_lossy(&output.stderr).into_owned()),
    }
}

impl Repo {
    /// With one commit, which holds the file `base`.
    pub(crate) fn new() -> Self {
        let repo = Self::unborn("main");
        repo.commit("base", "base\n");
        repo
    }

    pub(crate) fn unborn(branch: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap().join("repo");
        std::fs::create_dir(&root).unwrap();
        let repo = Self {
            folder,
            root,
            minutes: Cell::new(0),
        };
        repo.git(&["init", "-q", "-b", branch]);
        repo
    }

    /// Another folder beside the repository.
    pub(crate) fn beside(&self, name: &str) -> PathBuf {
        self.folder.path().canonicalize().unwrap().join(name)
    }

    pub(crate) fn git(&self, args: &[&str]) -> String {
        self.git_in(&self.root, args)
    }

    pub(crate) fn git_in(&self, folder: &Path, args: &[&str]) -> String {
        run(folder, self.minutes.get(), args).unwrap_or_else(|error| panic!("{args:?}: {error}"))
    }

    /// Whether Git has done it.
    pub(crate) fn try_git(&self, args: &[&str]) -> bool {
        run(&self.root, self.minutes.get(), args).is_ok()
    }

    pub(crate) fn write(&self, name: &str, text: impl AsRef<[u8]>) {
        let path = self.root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A commit of this file a minute after the last one, and its ID.
    pub(crate) fn commit(&self, name: &str, text: &str) -> String {
        self.minutes.set(self.minutes.get() + 1);
        self.write(name, text);
        self.git(&["add", name]);
        self.git(&["commit", "-qm", name]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// Everything that Git keeps, with the times of the last changes.
    pub(crate) fn kept(&self) -> BTreeMap<PathBuf, (SystemTime, Vec<u8>)> {
        fn add(folder: &Path, found: &mut BTreeMap<PathBuf, (SystemTime, Vec<u8>)>) {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let changed = path.symlink_metadata().unwrap().modified().unwrap();
                if path.is_dir() {
                    add(&path, found);
                    found.insert(path, (changed, Vec::new()));
                } else {
                    let content = std::fs::read(&path).unwrap();
                    found.insert(path, (changed, content));
                }
            }
        }
        let mut found = BTreeMap::new();
        add(&self.root.join(".git"), &mut found);
        found
    }
}

/// Runs `work` as a worker of the service would. One at a time: the service
/// refuses more than a few at once.
pub(crate) fn ask<T>(work: impl FnOnce() -> T) -> T {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _within = runtime.enter();
    work()
}

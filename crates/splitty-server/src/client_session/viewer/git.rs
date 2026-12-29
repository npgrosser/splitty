//! Run only built-in reads, against a private Git directory. In particular
//! --no-ext-diff and --no-textconv alone would still allow clean filters.
//! Use a private index. Accept only literal repository format and worktree
//! settings. Includes, hooks, attributes from info/, remotes and helpers stay out.
use super::{files, Code, MAX_FILE_BYTES};
use splitty_core::mux::diff::Comparison;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, sync::Semaphore};

const PER_FILE: usize = 2 * 1024 * 1024;
static RUNNING: Semaphore = Semaphore::const_new(4);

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

#[cfg(unix)]
fn snapshot(src: &Path, dst: &Path, limit: u64) -> Result<(), Code> {
    use std::io::{self, Read};
    let Some(file) = optional_file(src, limit)? else {
        return Ok(());
    };
    let mut copy = fs::File::create_new(dst).map_err(|_| Code::Git)?;
    let size = io::copy(&mut file.take(limit + 1), &mut copy).map_err(|_| Code::Git)?;
    if size > limit {
        return Err(Code::Git);
    }
    Ok(())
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

impl Repository {
    #[cfg(unix)]
    fn open(directory: &str) -> Result<Self, Code> {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let cwd = fs::canonicalize(directory).map_err(|_| Code::Git)?;
        let root = cwd
            .ancestors()
            .find(|p| p.join(".git").exists())
            .ok_or(Code::Git)?;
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
            root: root.to_owned(),
            private,
            config,
            objects,
        })
    }

    // Desktop services on Windows run inside WSL.
    #[cfg(not(unix))]
    fn open(_: &str) -> Result<Self, Code> {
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
            return Err(Code::DiffTooLarge);
        }
        if !child.wait().await.is_ok_and(|s| s.success()) {
            return Err(Code::Git);
        }
        Ok(data)
    }

    async fn compare(&self, diff: &Comparison) -> Result<Vec<u8>, Code> {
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
}

/// Called from the blocking viewer worker, also for anchors and reviews.
pub(super) fn read(diff: &Comparison) -> Result<Vec<u8>, Code> {
    if !diff.is_valid() {
        return Err(Code::Invalid);
    }
    let _permit = RUNNING.try_acquire().map_err(|_| Code::Busy)?;
    let repo = Repository::open(&diff.directory)?;
    tokio::runtime::Handle::current().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), repo.compare(diff))
            .await
            .map_err(|_| Code::GitTimeout)?
    })
}

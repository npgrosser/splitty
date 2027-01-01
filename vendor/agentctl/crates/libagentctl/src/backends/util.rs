use crate::{Error, Result};
use agentctl_protocol::Cursor;
#[cfg(any(feature = "claude", feature = "codex"))]
use agentctl_protocol::{Address, ErrorCode};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Serialize, de::DeserializeOwned};
#[cfg(any(feature = "codex", feature = "opencode"))]
pub(super) struct Selection {
    pub entries: Vec<agentctl_protocol::Entry>,
    pub activities: Vec<agentctl_protocol::Activity>,
    pub end: usize,
    pub has_more: bool,
    pub earlier: Option<bool>,
}
/// Page whole native records so text and tool details share an exclusive cursor.
#[cfg(any(feature = "codex", feature = "opencode"))]
pub(super) fn select_records(
    entries: Vec<(usize, agentctl_protocol::Entry)>,
    activities: Vec<(usize, Vec<agentctl_protocol::Activity>)>,
    query: &crate::ReadQuery,
    end: usize,
) -> Selection {
    let mut records = std::collections::BTreeMap::new();
    for (index, entry) in entries {
        records.entry(index).or_insert((None, vec![])).0 = Some(entry);
    }
    for (index, activity) in activities {
        if !activity.is_empty() {
            records.entry(index).or_insert((None, vec![])).1 = activity;
        }
    }
    let mut records: Vec<_> = records.into_iter().collect();
    let mut prefix = Vec::new();
    let mut earlier = None;
    if query.since.is_none()
        && let Some(last) = query.last
    {
        let split = records.len().saturating_sub(last);
        if query.recent
            && last <= query.limit
            && let Some((minimum, count)) = query.text_tail
        {
            // Both the tools and the text belong to this exact snapshot.
            // Additional messages carry no additional activity.
            let shown = records[split..]
                .iter()
                .filter(|(_, (e, _))| e.is_some())
                .count();
            let mut older = records.drain(..split).rev().filter_map(|(_, (e, _))| e);
            if shown < minimum {
                let extra = count.min(query.limit).saturating_sub(shown);
                prefix.extend(older.by_ref().take(extra));
                prefix.reverse();
            }
            earlier = Some(older.next().is_some());
        } else {
            records.drain(..split);
        }
    }
    let has_more = records.len() > query.limit;
    // The next matching record's position also consumes intervening filtered rows.
    let end = records.get(query.limit).map_or(end, |(index, _)| *index);
    records.truncate(query.limit);
    let mut output = Selection {
        entries: prefix,
        activities: vec![],
        end,
        has_more,
        earlier,
    };
    for (_, (entry, activity)) in records {
        if let Some(entry) = entry {
            output.entries.push(entry);
        }
        output.activities.extend(activity);
    }
    output
}
#[cfg(any(feature = "claude", feature = "agy"))]
pub(super) fn file_revision(metadata: &std::fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    format!(
        "{}:{}:{}:{}:{}:{}:{}",
        metadata.dev(),
        metadata.ino(),
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec()
    )
}
#[cfg(any(feature = "claude", feature = "codex"))]
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

#[cfg(any(feature = "claude", feature = "codex"))]
pub(super) fn home(variable: &str, suffix: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(suffix)))
}
pub(super) fn timestamp(value: &serde_json::Value) -> Option<String> {
    let time = if let Some(s) = value.as_str() {
        time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).ok()?
    } else {
        let number = value.as_i64()?;
        if number.unsigned_abs() > 100_000_000_000 {
            time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(number) * 1_000_000).ok()?
        } else {
            time::OffsetDateTime::from_unix_timestamp(number).ok()?
        }
    };
    time.to_offset(time::UtcOffset::UTC)
        .format(&time::format_description::well_known::Rfc3339)
        .ok()
}
/// How long a version check is reused. A wrapper script that runs another
/// program stays unchanged when that program updates, so this bounds how long
/// an update takes to show.
#[cfg(any(feature = "claude", feature = "codex"))]
const VERSION_TTL: std::time::Duration = std::time::Duration::from_secs(60);

/// A successful `--version` result, reused while the executable file is
/// unchanged and for at most [`VERSION_TTL`]. Watching asks for availability
/// on every poll; the program's answer only changes when the program does.
#[cfg(any(feature = "claude", feature = "codex"))]
#[derive(Debug, Default)]
pub(super) struct VersionCache {
    last: std::sync::Mutex<Option<(FileIdentity, std::time::Instant, std::process::Output)>>,
}
#[cfg(any(feature = "claude", feature = "codex"))]
impl VersionCache {
    pub(super) async fn output(
        &self,
        executable: &Path,
        run: impl std::future::Future<Output = Result<std::process::Output>>,
    ) -> Result<std::process::Output> {
        let identity = resolve(executable).and_then(|path| FileIdentity::of(&path));
        let lock = || {
            self.last
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        };
        if let (Some(identity), Some((known, at, output))) = (&identity, lock().as_ref())
            && identity == known
            && at.elapsed() < VERSION_TTL
        {
            return Ok(output.clone());
        }
        let output = run.await?;
        *lock() = identity
            .filter(|_| output.status.success())
            .map(|identity| (identity, std::time::Instant::now(), output.clone()));
        Ok(output)
    }
}

/// A file's identity and last change; any rewrite or replacement changes it.
#[cfg(any(feature = "claude", feature = "codex"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FileIdentity {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
}
#[cfg(any(feature = "claude", feature = "codex"))]
impl FileIdentity {
    pub(super) fn of(path: &Path) -> Option<Self> {
        Some(Self::from(&std::fs::metadata(path).ok()?))
    }
}
#[cfg(any(feature = "claude", feature = "codex"))]
impl From<&std::fs::Metadata> for FileIdentity {
    fn from(metadata: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.size(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
        }
    }
}

/// The file a program name runs, searched in `PATH` like the spawn does.
#[cfg(any(feature = "claude", feature = "codex"))]
fn resolve(executable: &Path) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    if executable.components().count() > 1 {
        return Some(executable.to_owned());
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(executable))
        .find(|candidate| {
            std::fs::metadata(candidate)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// Finder does not load shell profiles. Keep PATH changes private to
/// this command so a resolved npm shim can find its Node interpreter.
#[cfg(target_os = "macos")]
pub(super) fn extend_path(
    command: &mut tokio::process::Command,
    executable: &std::path::Path,
    backend: &str,
) -> Result<()> {
    if let Some(dir) = executable.parent().filter(|dir| dir.is_absolute()) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs = std::env::split_paths(&path)
            .filter(|p| p.is_absolute())
            .chain([
                dir.into(),
                "/opt/homebrew/bin".into(),
                "/usr/local/bin".into(),
            ]);
        let path = std::env::join_paths(dirs).map_err(|_| Error::unavailable(backend))?;
        command.env("PATH", path);
    }
    Ok(())
}

#[cfg(any(feature = "claude", feature = "codex"))]
pub(super) async fn command(
    executable: &Path,
    args: &[OsString],
    variable: &str,
    home: &Path,
    timeout: Duration,
    backend: &str,
    delivery: bool,
) -> Result<std::process::Output> {
    let mut command = tokio::process::Command::new(executable);
    #[cfg(target_os = "macos")]
    extend_path(&mut command, executable, backend)?;
    command
        .args(args)
        .env(variable, home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = command.spawn().map_err(|_| Error::unavailable(backend))?;
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => Ok(output),
        _ => {
            let error = Error::new(
                ErrorCode::BackendUnavailable,
                format!("{backend} command failed or timed out"),
            );
            Err(if delivery {
                error.possibly_sent()
            } else {
                error
            })
        }
    }
}
pub(crate) fn encode<T: Serialize>(data: &T) -> Result<Cursor> {
    let bytes = serde_json::to_vec(data).map_err(|_| Error::cursor())?;
    Cursor::new(URL_SAFE_NO_PAD.encode(bytes)).map_err(Into::into)
}
pub(crate) fn decode<T: DeserializeOwned>(cursor: &Cursor) -> Result<T> {
    if cursor.as_str().len() > 4096 {
        return Err(Error::cursor());
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(cursor.as_str())
        .map_err(|_| Error::cursor())?;
    serde_json::from_slice(&bytes).map_err(|_| Error::cursor())
}
#[cfg(any(feature = "claude", feature = "codex"))]
pub(super) fn native_id(address: &Address, backend: &str) -> Result<()> {
    if address.backend() != backend || uuid::Uuid::parse_str(address.id()).is_err() {
        return Err(Error::incompatible(backend, "session/id"));
    }
    Ok(())
}

/// The names and descriptions of a list come from files of the user, of a
/// project and of plugins.
pub(super) fn native_skill(
    name: &str,
    description: &str,
    project: bool,
) -> Option<crate::NativeSkill> {
    let plain = |c: char| c.is_alphanumeric() || "-_:./".contains(c);
    if name.is_empty() || name.len() > 128 || !name.chars().all(plain) {
        return None;
    }
    let description: String = description.chars().take(240).collect();
    let description = description.replace(char::is_control, " ");
    Some(crate::NativeSkill {
        name: name.into(),
        description: description.split_whitespace().collect::<Vec<_>>().join(" "),
        project,
    })
}

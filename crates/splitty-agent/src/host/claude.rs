//! Claude's own records about its processes. A background session runs in a
//! worker with a private PTY. The terminal only displays it, through a client
//! whose PID says nothing about the conversation.
use super::identity::Viewer;
use super::*;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attachment {
    pid: u32,
    proc_start: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Registration {
    pid: u32,
    proc_start: Option<String>,
    started_at: Option<u64>,
    kind: String,
    /// The conversation went to the background while this process kept its
    /// terminal, which has shown other sessions or their list ever since.
    parked_job_id: Option<String>,
    #[serde(default)]
    session_id: String,
    #[cfg(target_os = "linux")]
    job_id: Option<String>,
    /// No client displays this background session.
    #[serde(default)]
    unwatched: bool,
    #[serde(default)]
    spare: bool,
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(
            (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK)
                .bits()
                .try_into()
                .ok()?,
        )
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.uid() != rustix::process::geteuid().as_raw() || meta.len() > 65536 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// A reused PID must not inherit the record of its predecessor. Linux
/// records start ticks. Elsewhere the recorded time has to follow the birth.
fn same_process(owner: &Identity, ticks: Option<&str>, recorded_ms: Option<u64>) -> bool {
    if cfg!(target_os = "linux") {
        ticks.and_then(|t| t.parse().ok()) == Some(owner.start)
    } else {
        recorded_ms.is_some_and(|ms| ms.saturating_mul(1000) >= owner.start)
    }
}

#[cfg(target_os = "linux")]
pub(super) fn registered(owner: &Identity, s: &Session) -> bool {
    let Some(root) = libagentctl::ClaudeOptions::default().config_dir else {
        return false;
    };
    read::<Registration>(&root.join(format!("sessions/{}.json", owner.pid))).is_some_and(|r| {
        r.pid == owner.pid
            && same_process(owner, r.proc_start.as_deref(), r.started_at)
            && s.pid == Some(owner.pid)
            && r.session_id == s.id
            && r.kind == "bg"
            && !r.spare
            && !r.unwatched
            && r.job_id
                .as_deref()
                .is_some_and(|job| Some(job) == s.ext.get("background_id").and_then(|v| v.as_str()))
    })
}

/// Worker and ID of a background session.
pub(super) type Worker = (Option<u32>, String);

/// The sessions that some client displays. True marks a worker whose private
/// terminal has the size of this client's: it takes the size of the one that
/// shows it.
pub(super) fn displayed(client: u32, workers: &[Worker]) -> Vec<Option<bool>> {
    let root = libagentctl::ClaudeOptions::default().config_dir;
    let own = platform::terminal_size(client);
    let shown = |worker: &Worker| {
        let pid = worker.0.filter(|_| on_display(root.as_deref(), worker))?;
        Some(own.is_some() && platform::terminal_size(pid) == own)
    };
    workers.iter().map(shown).collect()
}

/// Claude marks a session without a client within milliseconds. Without a
/// readable record it may be on display.
fn on_display(root: Option<&Path>, (pid, id): &Worker) -> bool {
    let Some(pid) = *pid else {
        return false;
    };
    let path = root.map(|root| root.join(format!("sessions/{pid}.json")));
    path.and_then(|path| read::<Registration>(&path))
        .filter(|r| r.pid == pid && r.session_id == *id)
        .is_none_or(|r| !r.unwatched && !r.spare)
}

/// The journal lists a client only while it displays a session. It has no
/// entry for a client that shows the list.
fn attached(root: &Path, owner: &Identity) -> bool {
    let Ok(journal) = std::fs::read_dir(root.join("daemon/attach-journal")) else {
        return false;
    };
    journal.flatten().take(256).any(|file| {
        let path = file.path();
        let written = || {
            let time = file.metadata().ok()?.modified().ok()?;
            let ms = time.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
            u64::try_from(ms).ok()
        };
        // One unreadable or stale entry says nothing about this process.
        path.extension().is_some_and(|e| e == "json")
            && read::<Attachment>(&path).is_some_and(|a| {
                a.pid == owner.pid && same_process(owner, a.proc_start.as_deref(), written())
            })
    })
}

/// `claude [options] attach <id|name>` and `claude [options] agents`.
fn started_with(args: &[String]) -> Option<Option<String>> {
    let command = args
        .iter()
        .skip(1)
        .position(|a| a == "attach" || a == "agents")?
        + 1;
    // An ordinary prompt can contain the same word after other arguments.
    if !args[1..command]
        .iter()
        .enumerate()
        .all(|(i, a)| a.starts_with('-') || (i > 0 && args[i].starts_with("--")))
    {
        return None;
    }
    Some(if args[command] == "attach" {
        args[command + 1..]
            .iter()
            .find(|a| !a.starts_with('-') && !a.is_empty())
            .cloned()
    } else {
        None
    })
}

/// The conversation that a process hosts itself, as it registered it.
pub(super) fn own(owner: &Identity) -> Option<String> {
    let root = libagentctl::ClaudeOptions::default().config_dir?;
    own_in(&root, owner)
}

fn own_in(root: &Path, owner: &Identity) -> Option<String> {
    let record = read::<Registration>(&root.join(format!("sessions/{}.json", owner.pid)))?;
    let own = record.pid == owner.pid
        && same_process(owner, record.proc_start.as_deref(), record.started_at)
        && record.kind == "interactive"
        && record.parked_job_id.is_none()
        && !attached(root, owner);
    own.then_some(record.session_id)
        .filter(|session| !session.is_empty())
}

/// `None` for a process that hosts its own conversation or has not
/// registered one yet.
pub(super) fn viewer(owner: &Identity) -> Option<Viewer> {
    let root = libagentctl::ClaudeOptions::default().config_dir?;
    viewer_in(&root, owner, platform::arguments)
}

fn viewer_in(
    root: &Path,
    owner: &Identity,
    arguments: impl FnOnce(&Identity) -> Option<Vec<String>>,
) -> Option<Viewer> {
    let attached = attached(root, owner);
    let record =
        read::<Registration>(&root.join(format!("sessions/{}.json", owner.pid))).filter(|r| {
            r.pid == owner.pid && same_process(owner, r.proc_start.as_deref(), r.started_at)
        });
    let start = match record {
        Some(r) if r.kind == "interactive" => r.parked_job_id,
        Some(_) => return None,
        None => match arguments(owner).as_deref().and_then(started_with) {
            Some(start) => return Some(Viewer { attached, start }),
            None => None,
        },
    };
    (attached || start.is_some()).then_some(Viewer { attached, start })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, name: &str, value: serde_json::Value) {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, value.to_string()).unwrap();
    }

    fn args(line: &[&str]) -> Vec<String> {
        line.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn attach_and_agents_are_found_behind_options_but_not_in_a_prompt() {
        let start = |line: &[&str]| started_with(&args(line));
        assert_eq!(
            start(&["claude", "attach", "a1234567"]),
            Some(Some("a1234567".into()))
        );
        assert_eq!(
            start(&[
                "claude",
                "--dangerously-skip-permissions",
                "attach",
                "fix the export"
            ]),
            Some(Some("fix the export".into()))
        );
        assert_eq!(start(&["claude", "--model", "opus", "agents"]), Some(None));
        assert_eq!(start(&["claude", "attach"]), Some(None));
        assert_eq!(start(&["claude", "how do agents", "agents"]), None);
        assert_eq!(start(&["claude", "--resume"]), None);
    }

    #[test]
    fn a_parked_or_attached_client_no_longer_speaks_for_its_own_session() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Ticks on Linux, microseconds since the epoch on macOS.
        let owner = Identity { pid: 42, start: 91 };
        let record = |extra: serde_json::Value| {
            let mut r = serde_json::json!({"pid":42,"procStart":"91","startedAt":5,
                "kind":"interactive","sessionId":"own"});
            r.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            write(root, "sessions/42.json", r);
        };
        let look = |line: &'static [&str]| viewer_in(root, &owner, |_| Some(args(line)));
        let own = || own_in(root, &owner);
        assert_eq!(look(&["claude"]), None, "starting up");
        assert_eq!(own(), None, "starting up");
        assert_eq!(
            look(&["claude", "agents"]),
            Some(Viewer::default()),
            "a list has no registration"
        );
        record(serde_json::json!({}));
        assert_eq!(look(&["claude"]), None);
        assert_eq!(own().as_deref(), Some("own"));
        record(serde_json::json!({"kind":"bg"}));
        assert_eq!(own(), None, "a worker shows nothing in its terminal");
        record(serde_json::json!({"parkedJobId":"a1234567"}));
        assert_eq!(own(), None, "parked");
        let parked = Viewer {
            attached: false,
            start: Some("a1234567".into()),
        };
        assert_eq!(look(&["claude"]), Some(parked.clone()));
        // A broken neighbor and another client do not hide this one.
        write(root, "daemon/attach-journal/0.json", serde_json::json!("?"));
        write(
            root,
            "daemon/attach-journal/1.json",
            serde_json::json!({"pid":7,"procStart":"1","surface":"fleet"}),
        );
        assert_eq!(look(&["claude"]), Some(parked.clone()));
        write(
            root,
            "daemon/attach-journal/2.json",
            serde_json::json!({"pid":42,"procStart":"91","surface":"fleet"}),
        );
        assert_eq!(
            look(&["claude"]),
            Some(Viewer {
                attached: true,
                ..parked
            })
        );
        record(serde_json::json!({}));
        assert_eq!(own(), None, "attached to another session");
        let worker = |pid, id: &str| on_display(Some(root), &(pid, id.to_owned()));
        assert!(worker(Some(42), "own"));
        for hidden in ["unwatched", "spare"] {
            record(serde_json::json!({hidden:true}));
            assert!(!worker(Some(42), "own"), "{hidden}");
        }
        assert!(!worker(None, "own"), "nothing runs");
        assert!(worker(Some(7), "own"), "no record says otherwise");
        #[cfg(target_os = "linux")]
        {
            let reused = Identity { pid: 42, start: 92 };
            assert_eq!(own_in(root, &reused), None);
            assert_eq!(viewer_in(root, &reused, |_| Some(args(&["claude"]))), None);
        }
    }
}

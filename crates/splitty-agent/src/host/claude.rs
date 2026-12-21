//! A background Claude worker has its own PTY. Its PID must never stand in
//! for the foreground client. Only the client has a terminal ancestry.
use super::*;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientRecord {
    pid: u32,
    proc_start: String,
    surface: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Registration {
    pid: u32,
    proc_start: String,
    session_id: String,
    kind: String,
    job_id: Option<String>,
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
    serde_json::from_reader(file.take(65537)).ok()
}

impl Registration {
    fn matches(&self, owner: &Identity, s: &Session) -> bool {
        self.pid == owner.pid
            && self.proc_start.parse() == Ok(owner.start)
            && s.pid == Some(owner.pid)
            && self.session_id == s.id
    }
}

pub(super) fn registered(owner: &Identity, s: &Session) -> bool {
    let Some(root) = libagentctl::ClaudeOptions::default().config_dir else {
        return false;
    };
    read::<Registration>(&root.join(format!("sessions/{}.json", owner.pid))).is_some_and(|r| {
        r.matches(owner, s)
            && r.kind == "bg"
            && !r.spare
            && !r.unwatched
            && r.job_id
                .as_deref()
                .is_some_and(|job| Some(job) == s.ext.get("background_id").and_then(|v| v.as_str()))
    })
}

pub(super) async fn resumed(owner: &Identity, s: &Session) -> bool {
    let Some(root) = libagentctl::ClaudeOptions::default().config_dir else {
        return false;
    };
    let path = root.join(format!("sessions/{}.json", owner.pid));
    let Ok(Some(record)) = tokio::task::spawn_blocking(move || read::<Registration>(&path)).await
    else {
        return false;
    };
    record.kind == "interactive" && record.matches(owner, s)
}

fn selector(bytes: &[u8]) -> Option<&str> {
    let mut args = bytes.split(|&v| v == 0);
    args.next()?;
    if args.next()? != b"attach" {
        return None;
    }
    let id = args.next()?;
    if args.next()? != b""
        || args.next().is_some()
        || id.len() != 8
        || !id.iter().all(u8::is_ascii_hexdigit)
    {
        return None;
    }
    std::str::from_utf8(id).ok()
}

fn explicit_job(pid: u32) -> Option<String> {
    // Only a journal-confirmed bg_cli can enter here. Keep no command
    // lines, names, options or prompts. Accept only the fixed job ID form.
    let mut buf = [0; 512];
    let len = std::fs::File::open(format!("/proc/{pid}/cmdline"))
        .ok()?
        .read(&mut buf)
        .ok()?;
    if len == buf.len() {
        return None;
    }
    Some(selector(&buf[..len])?.to_owned())
}

fn resolve(
    clients: &[(Identity, Option<String>)],
    workers: &[(String, &Session)],
) -> Vec<(Identity, Address)> {
    // The agents view has no command-line selector. Only a one-to-one
    // journal and watched-worker set can disambiguate it. Never guess by
    // process order, title or project. An explicit ID always has to match.
    let mut links = Vec::new();
    for (client, job) in clients {
        let mut matched = workers.iter().filter(|(id, _)| match job {
            Some(job) => job == id,
            None => clients.len() == 1 && workers.len() == 1,
        });
        if let Some((_, s)) = matched.next().filter(|_| matched.next().is_none()) {
            links.push((client.clone(), s.address.clone()));
        }
    }
    links
}

fn active(root: &Path, sessions: &[Session]) -> Option<Vec<(Identity, Address)>> {
    let journal = std::fs::read_dir(root.join("daemon/attach-journal")).ok()?;
    let mut clients = Vec::new();
    for (i, file) in journal.enumerate() {
        let path = file.ok()?.path();
        if i >= 128 {
            return None;
        }
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let record: ClientRecord = read(&path)?;
        let pid = record.pid;
        let client = Identity {
            pid,
            start: record.proc_start.parse().ok()?,
        };
        if !matches!(record.surface.as_str(), "fleet" | "bg_cli") {
            return None;
        }
        if !index::live_foreground(&client) {
            return None;
        }
        let job = if record.surface == "bg_cli" {
            Some(explicit_job(pid)?)
        } else {
            None
        };
        clients.push((client, job));
    }
    if clients.is_empty() {
        return None;
    }
    let mut workers = Vec::new();
    for (i, file) in std::fs::read_dir(root.join("sessions")).ok()?.enumerate() {
        if i >= 1024 {
            return None;
        }
        let path = file.ok()?.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Ok(pid) = path.file_stem()?.to_str()?.parse::<u32>() else {
            continue;
        };
        if !Path::new(&format!("/proc/{pid}")).exists() {
            continue;
        }
        let rec: Registration = read(&path)?;
        if rec.kind != "bg" || rec.spare || rec.unwatched {
            continue;
        }
        let owner = Identity {
            pid,
            start: rec.proc_start.parse().ok()?,
        };
        if !index::live_foreground(&owner) {
            continue;
        }
        let job = rec.job_id.as_deref()?;
        let s = sessions.iter().find(|s| {
            background(s)
                && root_session(s)
                && rec.matches(&owner, s)
                && s.ext.get("background_id").and_then(|v| v.as_str()) == Some(job)
        })?;
        workers.push((job.to_owned(), s));
    }
    Some(resolve(&clients, &workers))
}

pub(super) async fn attachments(sessions: &[Session]) -> Vec<(Identity, Address)> {
    if !sessions.iter().any(background) {
        return Vec::new();
    }
    let Some(root) = libagentctl::ClaudeOptions::default().config_dir else {
        return Vec::new();
    };
    let sessions = sessions
        .iter()
        .filter(|s| background(s))
        .cloned()
        .collect::<Vec<_>>();
    tokio::task::spawn_blocking(move || active(&root, &sessions))
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_job_or_one_live_attachment_only() {
        let client = Identity { pid: 42, start: 91 };
        let second = Identity { pid: 43, start: 99 };
        let s = Session::new(
            Address::new("claude", "one").unwrap(),
            SessionState::new(Status::Idle),
        );
        let other = Session::new(
            Address::new("claude", "two").unwrap(),
            SessionState::new(Status::Idle),
        );
        let workers = [("a1234567".into(), &s), ("b1234567".into(), &other)];
        let fleet = (client.clone(), None);
        assert!(resolve(std::slice::from_ref(&fleet), &workers).is_empty());
        assert_eq!(
            resolve(std::slice::from_ref(&fleet), &workers[..1]),
            vec![(client.clone(), s.address.clone())]
        );
        let explicit = (second.clone(), Some("b1234567".into()));
        assert!(resolve(&[fleet.clone(), explicit.clone()], &workers[..1]).is_empty());
        assert_eq!(
            resolve(&[fleet, explicit], &workers),
            vec![(second, other.address.clone())]
        );
        assert_eq!(selector(b"claude\0attach\0a1234567\0"), Some("a1234567"));
        assert_eq!(selector(b"claude\0attach\0name\0"), None);
        assert_eq!(selector(b"claude\0attach\0a1234567\0extra\0"), None);
        assert_eq!(selector(b"claude\0resume\0a1234567\0"), None);
    }

    #[test]
    fn resumed_registration_requires_session_and_process_start() {
        let s = Session::new(
            Address::new("claude", "one").unwrap(),
            SessionState::new(Status::Idle),
        );
        let mut s = s;
        s.pid = Some(42);
        let rec: Registration = serde_json::from_str(
            r#"{"sessionId":"one","pid":42,"kind":"interactive","procStart":"91"}"#,
        )
        .unwrap();
        assert!(rec.matches(&Identity { pid: 42, start: 91 }, &s));
        assert!(!rec.matches(&Identity { pid: 42, start: 90 }, &s));
        s.id = "other".into();
        assert!(!rec.matches(&Identity { pid: 42, start: 91 }, &s));
    }
}

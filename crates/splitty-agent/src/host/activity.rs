//! Sample the worker on its own host. A terminal client, a shared app server
//! and a worker are three different things, even when they share a directory.
#[cfg(target_os = "macos")]
use super::platform::current;
use super::*;
use libagentctl::process;
#[cfg(target_os = "linux")]
use std::path::Path;
use std::time::Instant;

#[derive(Default)]
pub(super) struct Sampler {
    last: Option<(Target, u32, Instant, ProcessSnapshot)>,
}

impl Sampler {
    pub(super) async fn snapshot(&mut self, frame: &Frame) -> Option<ProcessSnapshot> {
        let eligible = frame
            .target
            .as_ref()
            .zip(frame.selected())
            .filter(|(t, s)| {
                t.automatic()
                    && root_session(s)
                    && s.state.source != Some(StateSource::Cached)
                    && matches!(s.backend.as_str(), "claude" | "agy")
            });
        let Some((target, session)) = eligible else {
            self.last = None;
            return None;
        };
        let pid = session.pid?;
        if let Some((old, worker, at, tree)) = &self.last {
            if old == target && *worker == pid && at.elapsed() < Duration::from_secs(1) {
                return Some(tree.clone());
            }
        }
        self.last = None;
        let owner = target.process.clone()?;
        #[cfg(target_os = "linux")]
        let tree = process::sample_trees(vec![pid]).await.ok()?.pop()?;
        let session = session.clone();
        let snapshot = tokio::task::spawn_blocking(move || {
            #[cfg(target_os = "macos")]
            let tree = platform::sample_tree(&owner)?;
            project(&session, &owner, tree)
        })
        .await
        .ok()??;
        self.last = Some((target.clone(), pid, Instant::now(), snapshot.clone()));
        Some(snapshot)
    }
}

#[cfg(target_os = "linux")]
fn current(p: &process::ProcessUsage) -> bool {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{}/stat", p.pid)) else {
        return false;
    };
    let Some((_, tail)) = stat.rsplit_once(") ") else {
        return false;
    };
    let mut fields = tail.split_whitespace();
    !matches!(fields.next(), Some("Z" | "X") | None)
        && fields.next().and_then(|v| v.parse().ok()) == Some(p.parent_pid)
        && fields.nth(17).and_then(|v| v.parse().ok()) == Some(p.start_ticks)
}

// Match the native per-user, project and session layout, never a basename
// alone. Only a stream that a process of the agent has open is ever read.
#[cfg(target_os = "linux")]
fn task_id<'a>(path: &'a Path, session: &str) -> Option<&'a str> {
    let tasks = path.parent()?;
    let root = tasks.parent()?;
    let prefix = format!("claude-{}", rustix::process::geteuid().as_raw());
    let dir = root.parent()?.parent()?;
    let id = path.file_stem()?.to_str()?;
    (tasks.file_name()? == "tasks"
        && root.file_name()? == session
        && dir.file_name()? == prefix.as_str()
        && path.extension()? == "output"
        && (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    .then_some(id)
}

/// How much of an output is read, from its end.
#[cfg(target_os = "linux")]
const TAIL: u64 = 32 * 1024;

/// The end of a shell's output, through the process that writes it. That one
/// can change its output at any time, so the opened file itself is checked.
#[cfg(target_os = "linux")]
pub(super) fn output(processes: &[u32], session: &str, shell: &str) -> Option<ShellOutput> {
    use std::io::{Read, Seek, SeekFrom};
    let link = processes.iter().find_map(|pid| {
        [1, 2].into_iter().find_map(|fd| {
            let link = std::path::PathBuf::from(format!("/proc/{pid}/fd/{fd}"));
            let path = std::fs::read_link(&link).ok()?;
            (task_id(&path, session)? == shell).then_some(link)
        })
    })?;
    use rustix::fs::{open, Mode, OFlags};
    use std::os::fd::AsRawFd;
    // Opening a pipe would wait for its other end.
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
    let mut file = std::fs::File::from(open(&link, flags, Mode::empty()).ok()?);
    let opened = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()?;
    if task_id(&opened, session)? != shell || !file.metadata().ok()?.is_file() {
        return None;
    }
    let start = file.metadata().ok()?.len().saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(TAIL).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let text = match text.split_once('\n') {
        Some((_, whole_lines)) if start > 0 && !whole_lines.is_empty() => whole_lines,
        _ => &text,
    };
    Some(ShellOutput {
        text: printed(text),
        cut: start > 0,
    })
}

#[cfg(target_os = "macos")]
pub(super) fn output(_: &[u32], _: &str, _: &str) -> Option<ShellOutput> {
    None
}

/// Text as a terminal would have left it: without colors and other controls,
/// and with the last state of a line that was written several times.
#[cfg(target_os = "linux")]
fn printed(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' if chars.peek() != Some(&'\n') => {
                let line = plain.rfind('\n').map_or(0, |at| at + 1);
                plain.truncate(line);
            }
            '\n' | '\t' => plain.push(c),
            c if c.is_control() => {}
            c => plain.push(c),
        }
    }
    plain
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::printed;

    #[test]
    fn output_is_plain_text() {
        assert_eq!(printed("\x1b[32mok\x1b[0m\ta\r\nb"), "ok\ta\nb");
        assert_eq!(printed("x\n10%\r50%\r100%\ndone\x07"), "x\n100%\ndone");
        assert_eq!(printed("\x1b]8;;http://a\x1b\\link\x1b]8;;\x07!"), "link!");
        assert_eq!(printed("cut \x1b[3"), "cut ");
    }
}

fn project(s: &Session, owner: &Identity, tree: process::ProcessTree) -> Option<ProcessSnapshot> {
    let root = tree.processes.first()?;
    let worker = Identity {
        pid: root.pid,
        start: root.start_ticks,
    };
    if s.pid != Some(worker.pid) || !current(root) {
        return None;
    }
    if background(s) {
        #[cfg(target_os = "macos")]
        return None;
        #[cfg(target_os = "linux")]
        if !claude::registered(&worker, s) {
            return None;
        }
    } else if &worker != owner {
        return None;
    }
    let mut alive = BTreeSet::from([worker.pid]);
    let mut result = ProcessSnapshot::default();
    for p in tree.processes.iter().skip(1) {
        if result.children.len() == 128 {
            result.truncated = true;
            break;
        }
        if !alive.contains(&p.parent_pid) || p.start_ticks < worker.start {
            continue;
        }
        #[cfg(target_os = "macos")]
        let shell: Option<String> = None;
        #[cfg(target_os = "linux")]
        let shell = if s.backend == "claude" {
            [1, 2].into_iter().find_map(|fd| {
                let path = std::fs::read_link(format!("/proc/{}/fd/{fd}", p.pid)).ok()?;
                task_id(&path, &s.id).map(str::to_owned)
            })
        } else {
            None
        };
        if !current(p) {
            continue;
        }
        alive.insert(p.pid);
        if let Some(id) = &shell {
            result.shells.entry(id.clone()).or_default();
        }
        result.children.push(ChildProcess {
            pid: p.pid,
            parent: p.parent_pid,
            command: p.command.replace(char::is_control, " "),
            started: launch_time(p.start_ticks)?,
            memory_mib: p.rss_bytes / (1024 * 1024),
            cpu_seconds: p.cpu_micros / 1_000_000,
            shell,
        });
    }
    current(root).then_some(result)
}

//! Same-user observations from libproc. Process names only reveal the
//! terminal shortcut. Session selection still needs a provider identity.
use super::{
    index::{cli, installed},
    tty_size, Identity,
};
use libagentctl::process::{ProcessTree, ProcessUsage};
use splitty_core::pty::procinfo::{
    darwin_children, darwin_cwd, darwin_path, darwin_process, darwin_usage, DarwinProcess,
};
use std::path::PathBuf;

const LIMIT: usize = 48;

fn identity(p: &DarwinProcess) -> Identity {
    Identity {
        pid: p.pid,
        start: p.start,
    }
}

fn chain(pid: u32) -> Option<Vec<Identity>> {
    let first = darwin_process(pid)?;
    let terminal = first.tty;
    let group = first.foreground;
    let mut processes = vec![first];
    while terminal.is_some() && processes.len() < LIMIT {
        let p = processes.last()?;
        let Some(parent) = darwin_process(p.parent) else {
            break;
        };
        if parent.tty != terminal {
            break;
        }
        if parent.foreground != group || parent.start > p.start || parent.pid == p.pid {
            return None;
        }
        processes.push(parent);
    }
    // A reparenting, exec or foreground change during collection
    // invalidates the observation. Never splice two snapshots together.
    processes
        .iter()
        .rev()
        .all(|p| darwin_process(p.pid).as_ref() == Some(p))
        .then(|| processes.iter().map(identity).collect())
}

pub(super) async fn ancestry(pid: u32) -> Vec<Identity> {
    tokio::task::spawn_blocking(move || chain(pid))
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub(super) async fn foreground_job(owner: &Identity) -> bool {
    live_job(owner, None)
}

pub(super) fn live_job(owner: &Identity, backend: Option<&str>) -> bool {
    darwin_process(owner.pid).is_some_and(|p| {
        p.start == owner.start
            && p.owns_foreground()
            && backend.is_none_or(|b| command(&p) == Some(b))
    })
}

fn command(p: &DarwinProcess) -> Option<&'static str> {
    // Prefer the full kernel name over the shorter, possibly truncated comm.
    let name = if p.name.is_empty() { &p.comm } else { &p.name };
    cli(name).or_else(|| installed(&darwin_path(p.pid)?))
}

/// The parent of a process, and the agent that the process itself is.
pub(super) fn parent(pid: u32) -> Option<(u32, Option<&'static str>)> {
    let process = darwin_process(pid)?;
    Some((process.parent, command(&process)))
}

pub(super) fn foreground_process(shell: u32) -> Option<(&'static str, u32)> {
    let leader = darwin_process(shell)?;
    let tty = leader.tty?;
    let fg = leader.foreground?;
    let mut pending = vec![leader.clone()];
    let mut visited = 0;
    while let Some(p) = pending.pop() {
        visited += 1;
        if p.owns_foreground() {
            if let Some(agent) = command(&p) {
                let parents = chain(p.pid)?;
                if parents.first() == Some(&identity(&p))
                    && parents.contains(&identity(&leader))
                    && darwin_process(p.pid)? == p
                    && darwin_process(shell)? == leader
                {
                    return Some((agent, p.pid));
                }
                return None;
            }
        }
        if visited == LIMIT {
            break;
        }
        // A shell may be waiting for a Node launcher whose native child
        // belongs to the same foreground group.
        let Some(children) = darwin_children(p.pid) else {
            // A sibling may have exited while another candidate is pending.
            continue;
        };
        for child in children {
            if pending.len() + visited >= LIMIT {
                break;
            }
            let Some(c) = darwin_process(child) else {
                continue;
            };
            if c.parent == p.pid
                && c.start >= p.start
                && c.tty == Some(tty)
                && c.group == fg
                && c.foreground == Some(fg)
            {
                pending.push(c);
            }
        }
    }
    None
}

/// When a process started. Only the order of two of them has a meaning.
pub(super) fn started(pid: u32) -> Option<u64> {
    darwin_process(pid).map(|process| process.start)
}

pub(super) fn launch_time(start: u64) -> Option<i64> {
    i64::try_from(start / 1_000_000).ok()
}

/// Columns and rows of the terminal a process belongs to.
pub(super) fn terminal_size(pid: u32) -> Option<(u16, u16)> {
    use std::os::unix::fs::MetadataExt;
    let device = darwin_process(pid)?.tty?;
    let path = PathBuf::from(format!("/dev/ttys{:03}", device & 0xff_ffff));
    let found = std::fs::metadata(&path).ok()?.rdev();
    (found == u64::from(device)).then(|| tty_size(&path))?
}

pub(super) fn cwd(owner: &Identity) -> Option<PathBuf> {
    let path = darwin_cwd(owner.pid)?;
    live_job(owner, None).then_some(path)
}

/// The kernel only reveals arguments through a private, unstable buffer. The
/// terminal title and Claude's journal identify the session without them.
pub(super) fn arguments(_: &Identity) -> Option<Vec<String>> {
    None
}

pub(super) fn current(p: &ProcessUsage) -> bool {
    darwin_process(p.pid)
        .is_some_and(|now| now.start == p.start_ticks && now.parent == p.parent_pid)
}

pub(super) fn sample_tree(owner: &Identity) -> Option<ProcessTree> {
    let root = darwin_process(owner.pid)?;
    if root.start != owner.start {
        return None;
    }
    let mut pending = std::collections::VecDeque::from([root]);
    let mut entries = Vec::new();
    while let Some(p) = pending.pop_front() {
        let Some((memory, cpu)) = darwin_usage(p.pid) else {
            continue;
        };
        if darwin_process(p.pid).as_ref() != Some(&p) {
            continue;
        }
        let name = if p.name.is_empty() { p.comm } else { p.name };
        entries.push(ProcessUsage::new(
            p.pid, p.parent, p.start, name, cpu, memory, 0,
        ));
        for pid in darwin_children(p.pid).unwrap_or_default() {
            // Reserve one extra observation so the view can report truncation.
            if entries.len() + pending.len() >= 130 {
                break;
            }
            if let Some(child) = darwin_process(pid) {
                if child.parent == p.pid && child.start >= p.start {
                    pending.push_back(child);
                }
            }
        }
    }
    Some(ProcessTree::new(owner.pid, entries))
}

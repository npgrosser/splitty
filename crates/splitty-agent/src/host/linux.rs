//! Process evidence from agentctl and the foreground group on Linux.
use super::{index::cli, Identity};
use libagentctl::process;
use std::collections::HashSet;
use std::path::PathBuf;

fn terminal_id(p: &process::Process) -> Option<(u32, u32)> {
    p.terminal.as_ref().map(|t| (t.major, t.minor))
}

pub(super) async fn ancestry(pid: u32) -> Vec<Identity> {
    let Ok(Some(tree)) = process::inspect(pid).await else {
        return Vec::new();
    };
    let terminal = tree.chain.first().and_then(terminal_id);
    tree.chain
        .into_iter()
        .take_while(|p| terminal_id(p) == terminal)
        .map(|p| Identity {
            pid: p.pid,
            start: p.start_ticks,
        })
        .collect()
}

// Only a foreground job can own an automatic link. A shell can have
// several interactive children, including a suspended agent of the same kind.
pub(super) async fn foreground_job(owner: &Identity) -> bool {
    let pid = owner.pid;
    let Ok(line) = tokio::fs::read_to_string(format!("/proc/{pid}/stat")).await else {
        return false;
    };
    owns_foreground(&line)
        && line
            .rsplit_once(") ")
            .and_then(|(_, tail)| tail.split_whitespace().nth(19)?.parse::<u64>().ok())
            == Some(owner.start)
}

pub(super) fn launch_time(start: u64) -> Option<i64> {
    let ticks = rustix::param::clock_ticks_per_second();
    let uptime = rustix::time::clock_gettime(rustix::time::ClockId::Boottime).tv_sec;
    let elapsed = uptime.checked_sub(i64::try_from(start.checked_div(ticks)?).ok()?)?;
    time::OffsetDateTime::now_utc()
        .unix_timestamp()
        .checked_sub(elapsed)
}

// comm may contain a closing parenthesis. Fields 5 and 8 are pgrp and
// tpgid. Do not inspect argv, the environment or terminal text.
fn stat(text: &str) -> Option<(&str, u32, u32)> {
    let (_, rest) = text.split_once(" (")?;
    let (comm, tail) = rest.rsplit_once(") ")?;
    let mut fields = tail.split_whitespace();
    let group = fields.nth(2)?.parse().ok()?;
    let foreground = fields.nth(2)?.parse().ok()?;
    Some((comm, group, foreground))
}

fn owns_foreground(text: &str) -> bool {
    let Some((_, tail)) = text.rsplit_once(") ") else {
        return false;
    };
    // A non-PTY local process (including an embedding host) has no
    // foreground group. A PTY with missing foreground evidence fails closed.
    if tail.split_whitespace().nth(4) == Some("0") {
        return true;
    }
    stat(text).is_some_and(|(_, group, foreground)| group != 0 && group == foreground)
}

pub(super) fn live_job(owner: &Identity, backend: Option<&str>) -> bool {
    let Ok(line) = std::fs::read_to_string(format!("/proc/{}/stat", owner.pid)) else {
        return false;
    };
    stat(&line).is_some_and(|(comm, group, fg)| {
        group != 0 && group == fg && backend.is_none_or(|name| cli(comm) == Some(name))
    }) && line
        .rsplit_once(") ")
        .and_then(|(_, tail)| tail.split_whitespace().nth(19)?.parse::<u64>().ok())
        == Some(owner.start)
}

pub(super) fn foreground_process(shell: u32) -> Option<(&'static str, u32)> {
    let text = std::fs::read_to_string(format!("/proc/{shell}/stat")).ok()?;
    let (_, _, foreground) = stat(&text)?;
    if foreground == 0 {
        return None;
    }
    let mut pending = vec![shell];
    let mut seen = HashSet::new();
    while let Some(pid) = pending.pop() {
        if seen.len() >= 48 || !seen.insert(pid) {
            break;
        }
        let Ok(line) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some((comm, group, tty_group)) = stat(&line) else {
            continue;
        };
        if tty_group != foreground || (pid != shell && group != foreground) {
            continue;
        }
        if group == foreground {
            if let Some(agent) = cli(comm) {
                return Some((agent, pid));
            }
        }
        if let Ok(children) = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")) {
            pending.extend(
                children
                    .split_whitespace()
                    .filter_map(|s| s.parse::<u32>().ok())
                    .take(48),
            );
        }
    }
    None
}

pub(super) fn cwd(owner: &Identity) -> Option<PathBuf> {
    let path = std::fs::read_link(format!("/proc/{}/cwd", owner.pid)).ok()?;
    live_job(owner, None).then_some(path)
}

pub(super) async fn resumed(owner: &Identity, session: &super::Session) -> bool {
    super::background(session) || super::claude::resumed(owner, session).await
}

#[cfg(test)]
mod tests {
    use super::{owns_foreground, stat};
    #[test]
    fn foreground_group_parser_ignores_spaces_and_parentheses_in_comm() {
        assert_eq!(
            stat("391 (foo ) name) S 200 391 391 34819 527 0"),
            Some(("foo ) name", 391, 527))
        );
        assert_eq!(stat("391 (bash) S 200 391 391 0 -1 0"), None);
        assert!(owns_foreground("391 (claude) S 200 391 391 34819 391 0"));
        assert!(!owns_foreground("391 (claude) T 200 391 391 34819 527 0"));
        assert!(!owns_foreground("391 (claude) S 200 391 391 34819 -1 0"));
        assert!(owns_foreground("391 (test) S 200 391 391 0 -1 0"));
    }
}

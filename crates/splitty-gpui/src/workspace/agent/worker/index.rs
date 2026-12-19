//! Only terminal bindings supplied by this window can become navigation rows.
use super::*;
use splitty_client_core::workspace::TerminalToken;
use std::collections::{HashMap, HashSet};

#[derive(Clone, PartialEq, Eq)]
pub(in crate::workspace::agent) struct Tab {
    pub route: TerminalToken,
    pub shell: Option<u32>,
    pub link: Option<Target>,
    pub picker: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(in crate::workspace::agent) struct Query {
    pub open: bool,
    pub tabs: Vec<Tab>,
}

#[derive(Clone, PartialEq)]
pub(in crate::workspace::agent) struct Row {
    pub tab: Tab,
    pub backend: String,
    pub session: Option<Session>,
    pub preview: Option<String>,
    pub at: Option<String>,
}

#[derive(Default, PartialEq)]
pub(in crate::workspace::agent) struct Index {
    pub ready: bool,
    pub failed: bool,
    pub rows: Vec<Row>,
}

fn cli(command: &str) -> Option<&'static str> {
    match command {
        "codex" | "codex-x86_64-un" | "codex-aarch64-u" => Some("codex"),
        "opencode" => Some("opencode"),
        "agy" => Some("agy"),
        "claude" => Some("claude"),
        _ => None,
    }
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

// Visit only descendants of this shell. A Node launcher can have a native
// CLI child. Even an exact name match grants *only* a terminal shortcut.
fn foreground(shell: u32) -> Option<&'static str> {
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
                return Some(agent);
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

fn linked<'a>(
    tab: &Tab,
    shell: Option<&Identity>,
    agents: &[(&Session, Vec<Identity>)],
    sessions: &'a [Session],
) -> Option<&'a Session> {
    if tab.picker {
        return None;
    }
    let target = match &tab.link {
        Some(target) if !target.automatic() => target.clone(),
        known => {
            let detected = match_shell(shell?, agents)?;
            if known.as_ref().is_some_and(|t| t != &detected) {
                return None;
            }
            detected
        }
    };
    sessions
        .iter()
        .find(|s| s.address == target.address && root(s))
}

async fn collect(
    tabs: &[Tab],
    sessions: &[Session],
    identities: &mut HashMap<TerminalToken, Identity>,
) -> Vec<Row> {
    let agents = candidates(sessions).await;
    identities.retain(|route, _| tabs.iter().any(|t| &t.route == route));
    let mut rows = Vec::new();
    for tab in tabs {
        let shell = if let Some(pid) = tab.shell {
            let Some(current) = ancestry(pid).await.into_iter().next() else {
                continue;
            };
            if identities
                .entry(tab.route.clone())
                .or_insert_with(|| current.clone())
                != &current
            {
                continue;
            }
            Some(current)
        } else {
            None
        };
        let session = linked(tab, shell.as_ref(), &agents, sessions);
        let backend = if let Some(s) = session {
            s.backend.clone()
        } else if let Some(pid) = tab.shell {
            let Some(cmd) = tokio::task::spawn_blocking(move || foreground(pid))
                .await
                .ok()
                .flatten()
            else {
                continue;
            };
            cmd.to_owned()
        } else {
            continue;
        };
        rows.push(Row {
            tab: tab.clone(),
            backend,
            session: session.cloned(),
            at: session.and_then(|s| {
                s.updated_at
                    .clone()
                    .or_else(|| s.state.updated_at.clone())
                    .or_else(|| s.started_at.clone())
            }),
            preview: None,
        });
    }
    rows
}

// The menu must stay responsive when one backend stalls. Stop preview
// work on close, cap concurrent reads and avoid refetching unchanged rows
// on unrelated catalog events.
async fn previews(host: &Host, rows: &mut [Row], refresh: bool) {
    use futures::{stream, StreamExt};
    let fetches = stream::iter(
        rows.iter_mut()
            .filter(|r| {
                r.session.as_ref().is_some_and(|s| s.can_read) && (refresh || r.preview.is_none())
            })
            .take(24),
    );
    fetches
        .for_each_concurrent(4, |row| async move {
            let Some(s) = &row.session else { return };
            let Some(backend) = host.adapter(&s.backend) else {
                return;
            };
            let mut query = ReadQuery::default();
            query.last = Some(3);
            let Ok(page) = backend.read(s, &query).await else {
                return;
            };
            if let Some(entry) = page
                .entries
                .iter()
                .rev()
                .find(|e| !e.text.trim().is_empty() && e.role != Some(ConversationRole::System))
            {
                row.preview = Some(
                    entry
                        .text
                        .trim()
                        .chars()
                        .take(160)
                        .collect::<String>()
                        .replace(['\n', '\r'], " "),
                );
                if entry.at.is_some() {
                    row.at.clone_from(&entry.at);
                }
            }
        })
        .await;
}

fn publish(tx: &watch::Sender<Arc<Index>>, index: Index) {
    tx.send_if_modified(|old| {
        if **old == index {
            false
        } else {
            *old = Arc::new(index);
            true
        }
    });
}

pub(super) async fn run(
    mut query: watch::Receiver<Query>,
    tx: watch::Sender<Arc<Index>>,
    host: Arc<Host>,
) {
    let mut identities = HashMap::new();
    let mut stream = None;
    let mut previous: Vec<Row> = Vec::new();
    let mut refresh_at = tokio::time::Instant::now();
    loop {
        let request = query.borrow_and_update().clone();
        if request.tabs.is_empty() {
            stream = None;
            previous.clear();
            identities.clear();
            publish(
                &tx,
                Index {
                    ready: true,
                    ..Default::default()
                },
            );
            if query.changed().await.is_err() {
                return;
            }
            continue;
        }
        if stream.is_none() {
            stream = Some(host.subscribe(false).await);
        }
        let events = stream.as_mut().expect("status subscription");
        let (ready, failed, sessions) = {
            let cat = events.borrow_and_update();
            (
                cat.ready,
                cat.failed,
                cat.sessions.values().cloned().collect::<Vec<_>>(),
            )
        };
        let mut rows = collect(&request.tabs, &sessions, &mut identities).await;
        if request.open {
            for row in &mut rows {
                if let Some(old) = previous
                    .iter()
                    .find(|old| old.tab == row.tab && old.session == row.session)
                {
                    row.preview.clone_from(&old.preview);
                    row.at.clone_from(&old.at);
                }
            }
        }
        publish(
            &tx,
            Index {
                ready,
                failed,
                rows: rows.clone(),
            },
        );
        if request.open {
            let refresh = tokio::time::Instant::now() >= refresh_at;
            tokio::select! {
                _=tx.closed()=>return,
                result=query.changed()=>{if result.is_err(){return;} continue;}
                _=tokio::time::timeout(Duration::from_millis(750), previews(&host,&mut rows,refresh))=>{}
            }
            if refresh {
                refresh_at = tokio::time::Instant::now() + Duration::from_secs(5);
            }
            publish(
                &tx,
                Index {
                    ready,
                    failed,
                    rows: rows.clone(),
                },
            );
        }
        previous = rows;
        // A foreground CLI can come and go without any backend event.
        tokio::select! {
            _=tx.closed()=>return,
            result=query.changed()=>if result.is_err(){return;},
            result=events.changed()=>{if result.is_err(){return;} tokio::time::sleep(Duration::from_millis(120)).await;}
            _=tokio::time::sleep(Duration::from_secs(1))=>{}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cli, stat};

    #[test]
    fn foreground_group_parser_ignores_spaces_and_parentheses_in_comm() {
        assert_eq!(
            stat("391 (foo ) name) S 200 391 391 34819 527 0"),
            Some(("foo ) name", 391, 527))
        );
        assert_eq!(stat("391 (bash) S 200 391 391 0 -1 0"), None);
        assert_eq!(cli("codex"), Some("codex"));
        assert_eq!(cli("opencode"), Some("opencode"));
        assert_eq!(cli("node"), None);
        assert_eq!(cli("codex-server"), None);
    }
}

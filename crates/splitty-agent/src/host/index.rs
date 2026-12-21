use super::platform::{foreground_process, live_job};
use super::*;
use std::collections::HashMap;
pub(super) fn cli(command: &str) -> Option<&'static str> {
    match command {
        "codex"
        | "codex-x86_64-un"
        | "codex-aarch64-u"
        | "codex-aarch64-apple-darwin"
        | "codex-x86_64-apple-darwin" => Some("codex"),
        "opencode" => Some("opencode"),
        "agy" => Some("agy"),
        "claude" => Some("claude"),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
pub(super) fn live_foreground(owner: &Identity) -> bool {
    live_job(owner, None)
}

pub(super) fn live_codex(owner: &Identity) -> bool {
    live_job(owner, Some("codex"))
}

// Visit only descendants of this shell. A Node launcher can have a native
// CLI child. Even an exact name match grants *only* a terminal shortcut.
pub(super) fn foreground(shell: u32) -> Option<&'static str> {
    foreground_process(shell).map(|(name, _)| name)
}

pub(super) async fn frontend(shell: Option<&Identity>) -> Option<(&'static str, Identity)> {
    let shell = shell?;
    let pid = shell.pid;
    let (cli, child) = tokio::task::spawn_blocking(move || foreground_process(pid))
        .await
        .ok()??;
    let chain = ancestry(child).await;
    if !chain.contains(shell) {
        return None;
    }
    let owner = chain.first()?;
    live_job(owner, Some(cli)).then(|| (cli, owner.clone()))
}

async fn linked<'a>(
    tab: &Tab,
    shell: Option<&Identity>,
    agents: &[(&Session, Vec<Identity>)],
    sessions: &'a [Session],
) -> Option<&'a Session> {
    if tab.picker {
        return None;
    }
    let target = if let Some(notice) = CodexResume::read(shell).await {
        notice.target(sessions)?
    } else {
        match &tab.link {
            Some(target) if !target.automatic() && target.current(shell).await => target.clone(),
            Some(target) if !target.automatic() => match_shell(shell?, agents)?,
            known => {
                let detected = match_shell(shell?, agents)?;
                if known.as_ref().is_some_and(|t| t != &detected) {
                    return None;
                }
                detected
            }
        }
    };
    sessions.iter().find(|s| {
        s.address == target.address && root_session(s) && (target.automatic() || !background(s))
    })
}

async fn collect(
    tabs: &[Tab],
    sessions: &[Session],
    identities: &mut HashMap<String, Identity>,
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
        let session = linked(tab, shell.as_ref(), &agents, sessions).await;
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
            stream = Some(host.subscribe().await);
        }
        let events = stream.as_mut().expect("status subscription");
        let (started, loading, sessions) = {
            let cat = events.borrow_and_update();
            (
                cat.ready,
                cat.loading.clone(),
                cat.sessions.values().cloned().collect::<Vec<_>>(),
            )
        };
        let mut rows = collect(&request.tabs, &sessions, &mut identities).await;
        let ready = started && rows.iter().all(|row| !loading.contains(&row.backend));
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
                failed: false,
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
                    failed: false,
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
    use super::cli;

    #[test]
    fn recognized_clients_exclude_wrappers_and_shared_servers() {
        assert_eq!(cli("codex-aarch64-apple-darwin"), Some("codex"));
        assert_eq!(cli("codex-x86_64-apple-darwin"), Some("codex"));
        assert_eq!(cli("codex"), Some("codex"));
        assert_eq!(cli("opencode"), Some("opencode"));
        assert_eq!(cli("node"), None);
        assert_eq!(cli("codex-server"), None);
    }
}

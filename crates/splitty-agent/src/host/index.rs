use super::platform::{arguments, foreground_process, live_job};
use super::*;
use std::collections::HashMap;

/// How soon a CLI that starts or ends is noticed.
const LOOK: Duration = Duration::from_millis(150);
/// Seconds in which a CLI counts as just started.
const FRESH: i64 = 5;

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

/// Claude Code keeps every version as `claude/versions/<number>`. A process
/// started by that path has the number for a name.
pub(super) fn installed(path: &std::path::Path) -> Option<&'static str> {
    let name = |path: &std::path::Path| path.file_name()?.to_str().map(str::to_owned);
    cli(&name(path)?).or_else(|| {
        let versions = path.parent().filter(|p| p.ends_with("versions"))?;
        cli(&name(versions.parent()?)?)
    })
}

#[cfg(target_os = "linux")]
pub(super) fn live_foreground(owner: &Identity) -> bool {
    live_job(owner, None)
}

pub(super) fn live_codex(owner: &Identity) -> bool {
    live_job(owner, Some("codex"))
}

// Visit only descendants of this shell. A Node launcher can have a native
// CLI child.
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

/// Whether a CLI was started for its interface. In doubt it was not.
fn interactive(args: &[String]) -> bool {
    let mut args = args.iter().map(String::as_str).filter(|a| !a.is_empty());
    let program = args.next().and_then(|a| a.rsplit('/').next());
    if matches!(program, Some("node" | "bun")) {
        args.next();
    }
    let args = args.take_while(|a| *a != "--").collect::<Vec<_>>();
    let once = |a: &&str| {
        matches!(
            *a,
            "-p" | "--print" | "-v" | "-V" | "--version" | "-h" | "--help"
        )
    };
    // One word is a subcommand such as `mcp`, several are a first message.
    let word = |a: &&str| a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    !args.iter().any(once)
        && args.first().filter(|a| word(a)).is_none_or(|a| {
            a.starts_with('-') || matches!(*a, "agents" | "attach" | "resume" | "fork")
        })
}

fn fresh(started: i64, now: i64) -> bool {
    now - started < FRESH
}

/// Returns when another program than before is in front in one of the
/// terminals. Reads a few small files per terminal.
async fn moved(shells: Vec<u32>, before: Vec<Option<(&'static str, u32)>>) {
    loop {
        tokio::time::sleep(LOOK).await;
        if fronts(shells.clone()).await != before {
            return;
        }
    }
}

async fn fronts(shells: Vec<u32>) -> Vec<Option<(&'static str, u32)>> {
    tokio::task::spawn_blocking(move || shells.into_iter().map(foreground_process).collect())
        .await
        .unwrap_or_default()
}

async fn collect(
    host: &Host,
    query: &Query,
    sessions: &[Session],
    known: &mut HashMap<String, (Identity, identity::Memory)>,
) -> Vec<Row> {
    let tabs = &query.tabs;
    known.retain(|route, _| tabs.iter().any(|t| &t.route == route));
    let none = Facts::default();
    let mut rows = Vec::new();
    for tab in tabs {
        let Some(pid) = tab.shell else { continue };
        let Some(shell) = ancestry(pid).await.into_iter().next() else {
            continue;
        };
        let (first, memory) = known
            .entry(tab.route.clone())
            .or_insert_with(|| (shell.clone(), identity::Memory::default()));
        if *first != shell {
            continue;
        }
        let facts = query.facts.get(&tab.route).unwrap_or(&none);
        let manual = match &tab.link {
            Some(t) if !t.automatic() && t.current(Some(&shell)).await => Some(t),
            _ => None,
        };
        let look = identity::look(host, Some(&shell), facts, sessions, manual, memory).await;
        let Some(cli) = look.cli else { continue };
        let client = frontend(Some(&shell)).await.map(|(_, client)| client);
        let args = client.as_ref().and_then(arguments);
        let started = client.as_ref().and_then(|client| launch_time(client.start));
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let session = look
            .target
            .as_ref()
            .and_then(|t| sessions.iter().find(|s| s.address == t.address));
        rows.push(Row {
            tab: tab.clone(),
            shown: Some(look.shown),
            compare: look.compare,
            interactive: args.is_some_and(|args| interactive(&args)),
            fresh: started.map(|started| fresh(started, now)),
            process: memory.client.clone(),
            backend: cli.to_owned(),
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
            query.recent = true;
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
    let mut known = HashMap::new();
    let mut stream = None;
    let mut previous: Vec<Row> = Vec::new();
    let mut refresh_at = tokio::time::Instant::now();
    loop {
        let request = query.borrow_and_update().clone();
        if request.tabs.is_empty() {
            stream = None;
            previous.clear();
            known.clear();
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
        let shells = request.tabs.iter().filter_map(|t| t.shell);
        let shells = shells.collect::<Vec<_>>();
        let before = fronts(shells.clone()).await;
        let mut rows = collect(&host, &request, &sessions, &mut known).await;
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
            _=moved(shells, before)=>{}
            _=tokio::time::sleep(Duration::from_secs(1))=>{}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cli, fresh, interactive};

    #[test]
    fn a_cli_has_just_started_for_a_few_seconds() {
        assert!(fresh(100, 100) && fresh(100, 104));
        assert!(!fresh(100, 105) && !fresh(100, 100_000));
        // The clock was set back.
        assert!(fresh(100, 40));
    }

    #[test]
    fn commands_that_print_and_end_are_not_interactive() {
        let starts = |line: &str| {
            let args = line.split(' ').map(|a| a.replace('_', " "));
            interactive(&args.collect::<Vec<_>>())
        };
        for line in [
            "claude",
            "claude --dangerously-skip-permissions",
            "claude --resume 1b9ce2e0",
            "claude agents",
            "claude fix_the_export",
            "claude -- -p",
            "codex resume --last",
            "/usr/bin/node /opt/bin/claude -c",
            "opencode .",
        ] {
            assert!(starts(line), "{line}");
        }
        for line in [
            "claude --version",
            "claude -p hello",
            "claude --model opus --print hello",
            "claude mcp list",
            "codex exec run_it",
            "node /opt/bin/claude update",
        ] {
            assert!(!starts(line), "{line}");
        }
    }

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

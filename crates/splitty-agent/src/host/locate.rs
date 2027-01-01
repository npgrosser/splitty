//! Which conversation a terminal shows, and which one runs this process, for
//! callers without a window. Whoever gets an address writes there, so an answer
//! is given only where it is certain.
use super::*;
use libagentctl::protocol::SessionListInput;

/// A terminal as its server describes it.
#[derive(Clone, Debug, Default)]
pub struct Terminal {
    /// The process at its root.
    pub process: u32,
    pub title: Option<String>,
    pub status: Option<Report>,
}

/// The conversation that each terminal shows. What the agents have written down
/// about their processes is enough for most of them. Only for the others are
/// their conversations listed, for at most `limit`.
pub(crate) async fn locate(terminals: &[Terminal], limit: Duration) -> Vec<Option<Address>> {
    let mut found = vec![None; terminals.len()];
    let mut open = Vec::new();
    for (index, terminal) in terminals.iter().enumerate() {
        let Some(shell) = ancestry(terminal.process).await.into_iter().next() else {
            continue;
        };
        let Some((cli, owner)) = index::frontend(Some(&shell)).await else {
            continue;
        };
        let id = match cli {
            "claude" => tokio::task::spawn_blocking(move || claude::own(&owner))
                .await
                .ok()
                .flatten(),
            "codex" => CodexResume::read(Some(&shell)).await.and_then(|r| r.thread),
            _ => None,
        };
        found[index] = id.and_then(|id| Address::new(cli, &id).ok());
        if found[index].is_none() {
            open.push((index, cli, shell));
        }
    }
    let providers = open.iter().map(|(_, cli, _)| *cli).collect::<BTreeSet<_>>();
    let listings = providers.into_iter().map(|cli| async move {
        let listing = tokio::time::timeout(limit, list(cli)).await;
        Some((cli, listing.ok()??))
    });
    let listings = futures::future::join_all(listings).await;
    let listings = listings.into_iter().flatten().collect::<BTreeMap<_, _>>();
    for (index, cli, shell) in open {
        let Some((host, sessions)) = listings.get(cli) else {
            continue;
        };
        let facts = Facts {
            title: terminals[index].title.clone(),
            status: terminals[index].status.clone(),
            ..Facts::default()
        };
        found[index] = named(host, &shell, &facts, sessions).await;
    }
    found
}

async fn list(cli: &str) -> Option<(Host, Vec<Session>)> {
    let adapters = adapters().into_iter().filter(|a| a.kind() == cli);
    let host = Host::new(adapters.collect(), receipts::Store(None)).ok()?;
    let listing = host.ctl.list(SessionListInput::default()).await.ok()?;
    Some((host, listing.sessions))
}

/// The same look that links a chat to its terminal. A likely conversation is
/// good enough to read, but not to name.
async fn named(
    host: &Host,
    shell: &Identity,
    facts: &Facts,
    sessions: &[Session],
) -> Option<Address> {
    let mut memory = identity::Memory::default();
    let look = identity::look(host, Some(shell), facts, sessions, None, &mut memory).await;
    look.target.filter(|_| look.sure).map(|t| t.address)
}

/// What runs the calling process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caller {
    /// The conversation of the nearest agent above the process.
    pub agent: Option<Address>,
    /// What a terminal shows of it. A subagent of Codex has a thread of its own,
    /// and its terminal shows the one it belongs to.
    pub shown: Vec<Address>,
    /// The processes above it, the nearest first.
    pub ancestors: Vec<u32>,
}

const ABOVE: usize = 64;

/// An environment can hold the marks of several agents, one of which started the
/// other or a service long ago. The nearest process decides whose count.
pub(crate) fn caller(process: u32, variable: impl Fn(&str) -> Option<String>) -> Caller {
    let mut caller = Caller::default();
    let mut agent = None;
    let mut next = Some(process);
    while let Some(pid) = next.take().filter(|_| caller.ancestors.len() < ABOVE) {
        let Some((parent, cli)) = platform::parent(pid) else {
            break;
        };
        if pid != process {
            caller.ancestors.push(pid);
        }
        agent = agent.or(cli);
        next = (parent > 0 && parent != pid).then_some(parent);
    }
    let Some(cli) = agent else {
        return caller;
    };
    let names: &[&str] = match cli {
        "claude" => &["CLAUDE_CODE_SESSION_ID"],
        "codex" => &["CODEX_THREAD_ID", "CODEX_SESSION_ID"],
        "opencode" => &["OPENCODE_SESSION_ID"],
        _ => &[],
    };
    let address = |name: &&str| Address::new(cli, &variable(name)?).ok();
    caller.shown = names.iter().filter_map(address).collect();
    caller.shown.dedup();
    caller.agent = names.first().and_then(address);
    caller
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::tests::{session, Foreground};
    use libagentctl::backends::fake::FakeBackend;

    fn environment(name: &str) -> Option<String> {
        let value = match name {
            "CLAUDE_CODE_SESSION_ID" => "one",
            "CODEX_THREAD_ID" => "two",
            "CODEX_SESSION_ID" => "three",
            _ => return None,
        };
        Some(value.to_owned())
    }

    /// cli, Job Targeting And Retry Identification (Started by an agent): the
    /// nearest agent counts, not every mark in the environment.
    #[tokio::test]
    async fn the_nearest_agent_runs_a_process() {
        // No agent: the marks are left over from somewhere.
        let Some(other) = Foreground::start("vim", true) else {
            return;
        };
        let pid = |program: &Foreground| program.pid();
        let alone = caller(pid(&other), environment);
        assert!(alone.ancestors.contains(&std::process::id()));
        // This test itself can run below an agent.
        let above = caller(std::process::id(), |_| None).ancestors;
        assert!(alone.ancestors.ends_with(&above));
        for (name, agent, shown) in [
            ("claude", "claude:one", &["claude:one"][..]),
            ("codex", "codex:two", &["codex:two", "codex:three"][..]),
        ] {
            let program = Foreground::start(name, true).expect("PTY");
            let shell = ancestry(pid(&program)).await.remove(0);
            let (_, owner) = index::frontend(Some(&shell)).await.expect("agent");
            let found = caller(owner.pid, environment);
            assert_eq!(found.agent.as_ref().map(Address::as_str), Some(agent));
            let addresses = found.shown.iter().map(Address::as_str);
            assert_eq!(addresses.collect::<Vec<_>>(), shown);
            assert_eq!(found.ancestors[0], shell.pid);
            // Without its mark nothing is claimed.
            let silent = caller(owner.pid, |_| None);
            assert_eq!((silent.agent, silent.shown), (None, vec![]));
        }
    }

    /// cli, The Agent Of A Job (No certain conversation).
    #[tokio::test]
    async fn only_a_certain_conversation_gets_an_address() {
        let Some(terminal) = Foreground::start("codex", true) else {
            return;
        };
        let shell = ancestry(terminal.pid()).await.remove(0);
        let thread = |id: &str, name: &str| {
            let mut s = session("codex", id);
            s.name = Some(name.into());
            s.state.source = Some(StateSource::Direct);
            s
        };
        let sessions = [
            thread("one", "alpha question"),
            thread("two", "beta question"),
        ];
        let fake = Arc::new(FakeBackend::new("codex"));
        let host = Host::new(vec![fake], receipts::Store(None)).expect("host");
        let shows = async |title: &str, sessions: &[Session]| {
            let facts = Facts {
                title: Some(title.into()),
                ..Facts::default()
            };
            named(&host, &shell, &facts, sessions).await
        };
        let beta = Some(sessions[1].address.clone());
        assert_eq!(shows("beta question | app", &sessions).await, beta);
        assert_eq!(shows("app", &sessions).await, None, "two threads");
        // The only one is a good guess for a chat, and a guess.
        assert_eq!(shows("app", &sessions[..1]).await, None, "one thread");
        let twins = [thread("one", "same"), thread("two", "same")];
        assert_eq!(shows("same | app", &twins).await, None, "one name");
    }

    /// A terminal without an agent asks nobody, and the order stays.
    #[tokio::test]
    async fn terminals_without_an_agent_have_no_address() {
        let Some(shell) = Foreground::start("sh", true) else {
            return;
        };
        let terminals = [
            Terminal {
                process: shell.pid(),
                ..Terminal::default()
            },
            Terminal {
                process: u32::MAX >> 2,
                ..Terminal::default()
            },
        ];
        let found = locate(&terminals, Duration::ZERO).await;
        assert_eq!(found, [None, None]);
    }
}

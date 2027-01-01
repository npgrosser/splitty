//! The agents in the terminals of this machine: whose address a job's record
//! names, and in which pane the agent runs that called this command.
use serde_json::Value;
use std::time::Duration;

#[cfg(all(feature = "wsl-agents", any(target_os = "linux", target_os = "macos")))]
use splitty_agent::{Report, Terminal};

/// A terminal, for builds that know no agents.
#[cfg(not(all(feature = "wsl-agents", any(target_os = "linux", target_os = "macos"))))]
pub struct Terminal;

/// How long naming the agents may hold up a command, and how long of that one
/// agent has to answer.
const LIMIT: Duration = Duration::from_secs(3);
#[cfg(all(feature = "wsl-agents", any(target_os = "linux", target_os = "macos")))]
const ANSWER: Duration = Duration::from_millis(2500);

/// The agent that runs this command, if one does.
#[derive(Clone, Debug, Default)]
pub struct Caller {
    /// The address of its conversation.
    pub agent: Option<String>,
    /// The addresses under which a terminal can show that conversation.
    pub shown: Vec<String>,
    pub ancestors: Vec<u32>,
}

impl Caller {
    pub fn current() -> Self {
        #[cfg(all(feature = "wsl-agents", any(target_os = "linux", target_os = "macos")))]
        {
            let caller = splitty_agent::caller();
            Self {
                agent: caller.agent.map(String::from),
                shown: caller.shown.into_iter().map(String::from).collect(),
                ancestors: caller.ancestors,
            }
        }
        #[cfg(not(all(feature = "wsl-agents", any(target_os = "linux", target_os = "macos"))))]
        Self::default()
    }

    /// Codex runs the commands of all its terminals in one service. The
    /// environment is that of the terminal which started the service, and that
    /// can have been another one, days ago.
    pub fn in_shared_service(&self) -> bool {
        self.shown
            .iter()
            .any(|address| address.starts_with("codex:"))
    }
}

/// A terminal as a record of the server describes it, while a program runs.
fn terminal(record: &Value, title: &str) -> Option<Terminal> {
    let process = u32::try_from(record["processId"].as_u64()?).ok()?;
    #[cfg(all(feature = "wsl-agents", any(target_os = "linux", target_os = "macos")))]
    {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let status = &record["programStatus"];
        Some(Terminal {
            process,
            title: text(&record[title]),
            status: text(&status["state"]).map(|state| Report {
                state,
                title: text(&status["title"]),
                updated_at: status["updatedAt"].as_u64().unwrap_or_default(),
            }),
        })
    }
    #[cfg(not(all(feature = "wsl-agents", any(target_os = "linux", target_os = "macos"))))]
    {
        let _ = (process, title);
        Some(Terminal)
    }
}

/// The address of the conversation that each terminal shows, where it is
/// certain.
pub async fn locate(terminals: Vec<Terminal>) -> Vec<Option<String>> {
    #[cfg(all(feature = "wsl-agents", any(target_os = "linux", target_os = "macos")))]
    {
        let look = splitty_agent::locate(&terminals, ANSWER);
        let found = tokio::time::timeout(LIMIT, look).await.unwrap_or_default();
        found.into_iter().map(|a| a.map(String::from)).collect()
    }
    #[cfg(not(all(feature = "wsl-agents", any(target_os = "linux", target_os = "macos"))))]
    {
        let _ = LIMIT;
        terminals.into_iter().map(|_| None).collect()
    }
}

/// Name the agent in the terminal of every job that runs.
pub async fn name(jobs: &mut [Value]) {
    let (running, terminals): (Vec<_>, Vec<_>) = jobs
        .iter_mut()
        .filter_map(|job| terminal(job, "title").map(|terminal| (job, terminal)))
        .unzip();
    if terminals.is_empty() {
        return;
    }
    for (job, agent) in running.into_iter().zip(locate(terminals).await) {
        if let Some(agent) = agent {
            job["agent"] = agent.into();
        }
    }
}

/// The screen and the pane in which the caller runs, from the workspace: the
/// one its processes belong to, or else the one that shows its conversation.
pub async fn place(
    workspace: &Value,
    caller: &Caller,
    locate: impl AsyncFnOnce(Vec<Terminal>) -> Vec<Option<String>>,
) -> Option<(String, String)> {
    let mut places = Vec::new();
    let mut terminals = Vec::new();
    for (screen, state) in workspace["screens"].as_object()? {
        for (pane, entry) in state["panes"].as_object().into_iter().flatten() {
            let session = &state["sessions"][entry["sessionId"].as_str().unwrap_or_default()];
            let Some(terminal) = terminal(session, "displayTitle") else {
                continue;
            };
            let place = (screen.clone(), pane.clone());
            let root = session["processId"].as_u64();
            let above = caller.ancestors.iter().map(|pid| u64::from(*pid));
            if above.map(Some).any(|pid| pid == root) {
                return Some(place);
            }
            places.push(place);
            terminals.push(terminal);
        }
    }
    let shown = locate(terminals).await;
    let mut found = places.into_iter().zip(shown).filter(|(_, address)| {
        let address = address.as_ref();
        address.is_some_and(|address| caller.shown.contains(address))
    });
    let (place, _) = found.next()?;
    // Two terminals can show one conversation. Neither is the caller's then.
    found.next().is_none().then_some(place)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// cli, Job Targeting And Retry Identification (Started by Codex from its
    /// shared service, A conversation that no pane shows).
    #[tokio::test]
    async fn the_pane_of_a_caller_is_the_one_it_runs_in_or_that_shows_it() {
        let session = |process: u32| json!({"processId":process,"displayTitle":"codex"});
        let workspace = json!({"screens":{
            "s1":{"panes":{"p1":{"sessionId":"a"},"viewer":{}},"sessions":{"a":session(11)}},
            "s2":{"panes":{"p2":{"sessionId":"b"},"p3":{"sessionId":"c"},"gone":{"sessionId":"d"}},
                "sessions":{"b":session(22),"c":session(33),"d":{"displayTitle":"over"}}},
        }});
        let caller = |ancestors: &[u32]| Caller {
            agent: Some("codex:sub".into()),
            shown: vec!["codex:sub".into(), "codex:root".into()],
            ancestors: ancestors.to_vec(),
        };
        let place = async |ancestors: &[u32], shown: [Option<&str>; 3]| {
            let shown = shown.map(|address| address.map(str::to_owned));
            place(&workspace, &caller(ancestors), async |terminals| {
                assert_eq!(terminals.len(), 3, "only what runs");
                shown.to_vec()
            })
            .await
        };
        let at = |screen: &str, pane: &str| Some((screen.to_owned(), pane.to_owned()));
        // Inside a pane its own process tells, whatever terminals show.
        assert_eq!(place(&[9, 33, 1], [None; 3]).await, at("s2", "p3"));
        let other = Some("codex:other");
        let root = Some("codex:root");
        assert_eq!(place(&[9, 1], [other, root, None]).await, at("s2", "p2"));
        assert_eq!(place(&[9, 1], [other, None, None]).await, None);
        assert_eq!(place(&[9, 1], [root, root, None]).await, None, "two");
        assert!(caller(&[]).in_shared_service());
        assert!(!Caller::default().in_shared_service());
    }
}

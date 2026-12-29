//! One authenticated SSH stream, no local endpoint. Only the daemon can name
//! a shell. A desktop PID is a lookup key into this connection's attachments.
use crate::native::relay::Action;
use serde::{Deserialize, Serialize};
use splitty_agent::{Query, RemoteBridge, RemoteInput as Input, RemoteOutput as Output};
use splitty_transport::{
    codec::{self, Frame},
    peer::Sender,
    wire::Kind,
};
use std::collections::{HashMap, HashSet};
use std::io;
use tokio::sync::oneshot;

const MAX_OUTPUT: usize = 2 * 1024 * 1024;
const MAX_TABS: usize = 256;

#[derive(Default)]
pub(super) struct Agents {
    enabled: bool,
    failed: bool,
    wanted: HashSet<String>,
    attached: HashMap<String, u32>,
    panels: HashMap<u64, u32>,
    indexes: HashMap<u64, Query>,
    highest: u64,
    bridge: Option<RemoteBridge>,
    credit: Option<oneshot::Receiver<()>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionEvent {
    #[serde(rename = "type")]
    kind: String,
    session_id: Option<String>,
    shell_pid: Option<u32>,
}

#[derive(Serialize)]
struct Event<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    route: u64,
    output: &'a Output,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid agent route")
}

impl Agents {
    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    /// Return true if a replacement welcome was sent. An old daemon may not
    /// identify attached PTYs and must not advertise agent support.
    pub(super) fn observe(&mut self, frame: &Frame, sender: &Sender) -> io::Result<bool> {
        if self.failed || frame.kind != Kind::Text {
            return Ok(false);
        }
        let budget = &sender.context().budget;
        let Ok(event) = frame.decode_charged::<SessionEvent>(budget) else {
            return Ok(false);
        };
        if !self.enabled {
            if event.kind == "mux.welcome" {
                let mut welcome = frame.decode_charged::<serde_json::Value>(budget)?;
                if let Some(capabilities) = welcome.value["capabilities"].as_array_mut() {
                    if capabilities.iter().any(|c| c == "agent-tabs-v1") {
                        capabilities.push("agent-bridge-v1".into());
                        sender.json(Kind::Text, &welcome.value)?;
                        self.enabled = true;
                        return Ok(true);
                    }
                }
            }
            return Ok(false);
        }
        if let Some(id) = &event.session_id {
            match event.kind.as_str() {
                "attached" if self.wanted.contains(id) => {
                    let pid = event.shell_pid.filter(|p| *p != 0);
                    if self.attached.get(id).copied() != pid {
                        self.revoke(id, sender)?;
                        if let Some(pid) = pid {
                            self.attached.insert(id.clone(), pid);
                        }
                    }
                }
                "closed" | "session.exited" => {
                    self.wanted.remove(id);
                    self.revoke(id, sender)?;
                }
                _ => {}
            }
        }
        Ok(false)
    }

    fn has_shell(&self, pid: u32) -> bool {
        self.attached.values().any(|attached| *attached == pid)
    }

    fn revoke(&mut self, id: &str, sender: &Sender) -> io::Result<()> {
        let Some(pid) = self.attached.remove(id) else {
            return Ok(());
        };
        let Some(bridge) = &self.bridge else {
            return Ok(());
        };
        for route in self
            .panels
            .iter()
            .filter_map(|(id, p)| (*p == pid).then_some(*id))
            .collect::<Vec<_>>()
        {
            self.panels.remove(&route);
            if bridge.command(route, Input::Close).is_err() {
                return self.disable(sender);
            }
            Self::closed(sender, route)?;
        }
        for (route, query) in &mut self.indexes {
            let count = query.tabs.len();
            query.tabs.retain(|t| t.shell != Some(pid));
            if count != query.tabs.len()
                && bridge.command(*route, Input::Index(query.clone())).is_err()
            {
                return self.disable(sender);
            }
        }
        Ok(())
    }

    /// Consume agent controls even after a failed adapter. No agent failure
    /// grants access to the daemon or changes ordinary terminal routing.
    pub(super) fn handle(&mut self, action: Action, sender: &Sender) -> io::Result<bool> {
        match action {
            Action::Attach(id) if !self.failed && self.wanted.len() < MAX_TABS => {
                self.wanted.insert(id);
            }
            Action::Detach(id) => {
                self.wanted.remove(&id);
                self.revoke(&id, sender)?;
            }
            Action::Control(route, value) => {
                if !self.failed {
                    let result = Input::deserialize(&*value)
                        .map_err(|_| invalid())
                        .and_then(|input| self.control(route, input, sender));
                    if result.is_err() {
                        self.disable(sender)?;
                    }
                }
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }

    fn control(&mut self, route: u64, mut input: Input, sender: &Sender) -> io::Result<()> {
        let panel = self.panels.contains_key(&route);
        let index = self.indexes.contains_key(&route);
        if !panel && !index {
            // In-flight requests can cross revocation, never resurrect it.
            if route <= self.highest {
                return Ok(());
            }
            self.highest = route;
        }
        match &mut input {
            Input::Open(shell) if !panel && !index => {
                let Some(pid) = shell.filter(|p| self.has_shell(*p)) else {
                    return Self::closed(sender, route);
                };
                if self.panels.len() + self.indexes.len() >= MAX_TABS {
                    return Self::closed(sender, route);
                }
                self.panels.insert(route, pid);
            }
            Input::Index(query) if !panel => {
                if query.tabs.len() > MAX_TABS
                    || (!index && self.panels.len() + self.indexes.len() >= MAX_TABS)
                {
                    return Err(invalid());
                }
                query
                    .tabs
                    .retain(|tab| tab.shell.is_some_and(|pid| self.has_shell(pid)));
                self.indexes.insert(route, query.clone());
            }
            Input::Close if index => {
                self.indexes.remove(&route);
            }
            Input::Close if panel => {
                self.panels.remove(&route);
            }
            Input::Choose(_)
            | Input::Details(_)
            | Input::Suspend
            | Input::Resume
            | Input::SetModel(..)
            | Input::Observe(_)
            | Input::Picture(..)
            | Input::Shell(..)
            | Input::Earlier(..)
            | Input::Limits(_)
            | Input::Send(..)
                if panel && self.has_shell(self.panels[&route]) => {}
            _ => return Err(invalid()),
        }
        self.bridge
            .get_or_insert_with(RemoteBridge::start)
            .command(route, input)
    }

    fn closed(sender: &Sender, route: u64) -> io::Result<()> {
        sender.json(
            Kind::Text,
            &Event {
                kind: "agent.event",
                route,
                output: &Output::Closed,
            },
        )
    }

    /// End the agent host, because its process ends next.
    pub(super) async fn finish(self) {
        if let Some(bridge) = self.bridge {
            bridge.finish().await;
        }
    }

    fn disable(&mut self, sender: &Sender) -> io::Result<()> {
        self.failed = true;
        self.bridge = None;
        self.panels.clear();
        self.indexes.clear();
        Self::closed(sender, 0)
    }

    /// At most one data frame outstanding on the SSH hop. Never await
    /// delivery or a backend response in the terminal relay's receive arms.
    pub(super) async fn publish(&mut self, sender: &Sender) -> io::Result<()> {
        if let Some(credit) = &mut self.credit {
            credit.await.map_err(|_| invalid())?;
            self.credit = None;
        }
        let Some(bridge) = &mut self.bridge else {
            return std::future::pending().await;
        };
        let Some((route, mut output)) = bridge.recv().await else {
            return self.disable(sender);
        };
        if let Output::Index(rows) = &output {
            let Some(query) = self.indexes.get(&route) else {
                return Ok(());
            };
            // Discard queued snapshots racing detach or a route replacement.
            if rows.rows.iter().any(|r| !query.tabs.contains(&r.tab)) {
                return Ok(());
            }
        } else if !self.panels.contains_key(&route) {
            return Ok(());
        }
        loop {
            let event = Event {
                kind: "agent.event",
                route,
                output: &output,
            };
            if let Ok(size) = codec::json_size(&event, MAX_OUTPUT) {
                let Ok(_lease) = sender.context().budget.reserve(size, false) else {
                    return self.disable(sender);
                };
                let bytes = codec::json_bytes(&event, size)?;
                self.credit = Some(sender.data_confirmed(Kind::Text, &bytes)?);
                return Ok(());
            }
            if !output.reduce() {
                return self.disable(sender);
            }
        }
    }
}

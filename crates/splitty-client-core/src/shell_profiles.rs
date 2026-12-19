//! Service-owned shell choices. The client presents profiles, never resolves commands.
use splitty_core::shell_profiles::ShellProfilesState;
use splitty_transport::budget::Charged;
use uuid::Uuid;

pub(crate) const MAX_PROFILE_ID_BYTES: usize = 256;

pub use splitty_core::mux::{AgentCli, AgentLaunch};

#[derive(Debug, Clone)]
pub enum TabProgram {
    Shell(String),
    Agent { launch: AgentLaunch, new_pane: Uuid },
}

#[derive(Debug, serde::Deserialize)]
struct Choices {
    #[serde(flatten)]
    shells: ShellProfilesState,
    #[serde(default, rename = "agentLaunchers")]
    agents: Vec<String>,
}

/// Retain the typed decode's allocation lease while a picker holds its snapshot.
#[derive(Debug)]
pub struct ShellProfilesSnapshot {
    connection_id: Uuid,
    generation: u64,
    state: Charged<Choices>,
}

impl ShellProfilesSnapshot {
    pub fn connection_id(&self) -> Uuid {
        self.connection_id
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn state(&self) -> &ShellProfilesState {
        &self.state.shells
    }
    pub fn agents(&self) -> impl Iterator<Item = AgentCli> + '_ {
        AgentCli::ALL
            .into_iter()
            .filter(|cli| self.state.agents.iter().any(|id| id == cli.id()))
    }
}

pub(crate) async fn read(
    client: &mut crate::api_stream::ApiStream,
    connection_id: Uuid,
    generation: u64,
) -> std::io::Result<ShellProfilesSnapshot> {
    let reply = client
        .request(
            splitty_core::native_api::Operation::ShellProfilesGet,
            serde_json::Map::new(),
        )
        .await?;
    let choices = crate::local_service::decode::<Choices>(client, &reply)?;
    let state = &choices.shells;
    if choices.agents.len() > 32
        || choices.agents.iter().any(|id| id.len() > 64)
        || state.profiles.len() > 128
        || state.default_profile_id.len() > MAX_PROFILE_ID_BYTES
        || state.system_default_profile_id.len() > MAX_PROFILE_ID_BYTES
        || state.profiles.iter().any(|profile| {
            profile.id.len() > MAX_PROFILE_ID_BYTES
                || profile.name.len() > 512
                || profile
                    .reason
                    .as_ref()
                    .is_some_and(|reason| reason.len() > 512)
        })
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "shell profiles exceed native presentation limits",
        ));
    }
    Ok(ShellProfilesSnapshot {
        connection_id,
        generation,
        state: choices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_service_provides_shells_without_launcher_choices() {
        let shells = ShellProfilesState::default();
        let mut value = serde_json::to_value(&shells).unwrap();
        let old: Choices = serde_json::from_value(value.clone()).unwrap();
        assert!(old.agents.is_empty());
        assert_eq!(old.shells, shells);
        value["agentLaunchers"] = serde_json::json!(["codex", "future-agent"]);
        let current: Choices = serde_json::from_value(value).unwrap();
        assert_eq!(current.shells, shells);
        assert_eq!(current.agents, ["codex", "future-agent"]);
    }
}

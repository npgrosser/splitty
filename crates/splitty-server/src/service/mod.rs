//! Transport-independent UI operations and their fixed authority boundary.
//!
//! Owner/grant administration belongs to the control socket. A native UI client receives only the operations in [`catalog`].

pub mod catalog;
mod dispatch;
pub(crate) mod jobs;
pub(crate) mod operations;
pub(crate) mod pane_state;
pub mod reply;
pub(crate) mod review;
pub mod runtime;

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

/// Installed only by an opt-in desktop helper. The local UI never selects
/// the target instance or connects to an arbitrary control endpoint.
#[async_trait::async_trait]
pub trait DesktopHandoff: Send + Sync {
    fn retained(&self) -> Vec<String>;
    async fn update(&self, action: HandoffUpdate) -> std::io::Result<()>;
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffUpdate {
    pub screen: String,
    pub session: String,
    pub revision: u64,
    pub keep: bool,
}

/// State of one terminal service, shared by independent native connections
/// and the local control router.
#[derive(Clone)]
pub struct State {
    pub instance: String,
    pub desktop_handoff: Arc<std::sync::OnceLock<Box<dyn DesktopHandoff>>>,
    /// Triggered only by the owner socket after an exact daemon instance check.
    pub owner_shutdown: Arc<tokio::sync::Notify>,
    pub mux_store: Arc<splitty_core::mux::Store>,
    pub client_state: Arc<crate::client_session::ClientState>,
    pub config: Arc<RwLock<splitty_core::config::HomeConfig>>,
    /// The settings file that settings writes replace.
    pub config_path: PathBuf,
    pub shell_profiles: Arc<RwLock<splitty_core::shell_profiles::ShellProfilesState>>,
    pub template_store: Arc<splitty_core::template::FileStore>,
    pub themes_dir: PathBuf,
    pub version: String,
    pub commit: String,
    pub build_time: String,
    pub server_mode: String,
    pub hub: Arc<crate::hub::Hub>,
}

pub fn new_instance() -> String {
    use rand::RngCore;
    let mut bytes = [0; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

//! The remote screen hub: a native host stream gives a window a connection
//! to a host's daemon, so local and remote screens share one window. Desktop
//! clients open these streams directly.
//!
//! For each stream the hub installs its server, performs the handshake with
//! `--ensure-daemon`, checks the daemon's
//! protocol version, starts `splitty remote-bridge` there over SSH and relays
//! the daemon's messages both ways, text as text and binary as binary, without
//! reading them. Until the relay starts it speaks for itself: preparation
//! progress per step, then exactly one `remote.ready` or a `remote.error`
//! (`docs/protocol.ts`). Afterwards it sends nothing of its own, and when the
//! host side ends the stream ends.
//!
//! With `update=1`, a daemon of another version than this server's is stopped
//! before the bridge starts, and the handshake starts this version instead.
//! That ends the daemon's sessions, so a client asks the user first.
//!
//! Every stream has `ssh` processes of its own; closing it ends them,
//! and the host's daemon keeps running. Nothing goes to the host but the
//! commands of the install, the handshake, the update's `daemon stop` and the
//! bridge and the client's relayed messages: no cookie, ticket or token.
//!
//! The hub also keeps the client's list of remote screens across restarts
//! (`remembered`), their last observed directories (`catalog`), forwards
//! ports of hosts on request (`forwards`) and shares ports of this machine
//! with hosts on request (`reverse`), each with an `ssh` of its own that
//! lives until the forward is stopped. With `remote.autoForwardPorts` it
//! reads the `ports.changed` it relays and forwards the ports that appear
//! (`auto_forward`); every other relayed message stays unread.

mod auto_forward;
mod catalog;
mod connector;
mod directory;
mod failure;
mod forwards;
mod native;
mod own;
mod preferences;
mod remembered;
mod reverse;
pub mod steps;
#[cfg(all(test, unix))]
pub(crate) mod testing;

use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use std::{collections::HashMap, io, path::PathBuf};

use futures::future::BoxFuture;
use serde::Serialize;
use splitty_core::protocol::PROTOCOL_VERSION;
use splitty_remote::bridge::{Ended, NativeBridge};
use splitty_remote::handshake::{Handshake, RunningDaemon, Screen};
use splitty_remote::hosts::{self, HostPreferences, KnownHost};
pub use splitty_remote::hosts::{HostOrder, HostPreference, PreferenceError};
use splitty_remote::install::{Prepared, Running, Server};
use splitty_remote::ssh::{self, SshError, SshTarget, OWN_MACHINE};
use splitty_remote::tunnel::PortReservation;
use splitty_remote::tunnel::{migration_offer, update_plan, UpdatePlan};
use splitty_transport::{
    admission,
    budget::Charged,
    peer::Incoming,
    wire::{self, Kind},
};
use tokio::sync::mpsc;

pub use catalog::{Catalog, CatalogError, HostCatalog};
pub use connector::SshConnector;
pub use failure::{compatible, Code, Failure, HubError};
pub use forwards::{ForwardError, ForwardInfo, ForwardState, Forwards, MAX_PER_HOST};
pub use preferences::{Preferences, SavedForward};
pub use remembered::{RememberError, Remembered};
pub use reverse::{ReverseInfo, ReversePreferences, SavedReverse};

/// This server's version: the one it installs on hosts, and the one
/// `update=1` brings a host's daemon to.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How long the bridge may take to deliver the daemon's first message.
const BRIDGE_TIMEOUT: Duration = Duration::from_secs(30);

/// How the hub reaches hosts: [`SshConnector`] with the system `ssh`, a
/// scripted host in tests.
pub trait Connector: Send + Sync {
    /// Whether a daemon can run on this machine, told without asking it.
    fn has_own_daemon(&self) -> bool {
        true
    }

    /// Make sure `target` has a server to run: this client's, installed when
    /// this client carries one for the host, or with [`Running::Keep`] the
    /// one its daemon already runs from. `on_install` gets the host's
    /// architecture before an upload starts.
    fn prepare<'a>(
        &'a self,
        target: &'a SshTarget,
        running: Running,
        on_install: Box<dyn FnOnce(&str) + Send + 'a>,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<Prepared, HubError>>;

    /// The format-2 handshake, which ensures a private daemon without a port
    /// hint unless it only looks for one.
    fn handshake<'a>(
        &'a self,
        target: &'a SshTarget,
        prepared: &'a Prepared,
        ensure_daemon: bool,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<Charged<Handshake>, HubError>>;

    /// Stop only an older daemon whose keepers preserve its sessions.
    fn stop_daemon<'a>(
        &'a self,
        target: &'a SshTarget,
        server: &'a Server,
        daemon: &'a RunningDaemon,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<(), HubError>>;

    /// Apply a positively verified legacy handover after an explicit user action.
    /// Callers never automatically retry this mutation, including exit 75.
    fn migrate_legacy<'a>(
        &'a self,
        target: &'a SshTarget,
        server: &'a Server,
        daemon: &'a RunningDaemon,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<(), HubError>>;

    /// Start `splitty remote-bridge` on the host with `server`. `target` may
    /// name a desktop app that is open there, which is then at the other end
    /// instead of the daemon; everything else gets the target of a machine.
    fn bridge<'a>(
        &'a self,
        target: &'a SshTarget,
        server: &'a Server,
        daemon: &'a RunningDaemon,
        capacity: (admission::Carrier, admission::Opening),
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<NativeBridge, HubError>>;

    /// Whether a forward may listen on `address` here. Asked before the port is
    /// taken.
    fn may_listen(&self, _address: std::net::IpAddr) -> bool {
        true
    }

    /// Forward `127.0.0.1:<port>` here, the port `local` holds until then, to
    /// `localhost:<remote>` on `target`, once the forward is verified.
    fn forward<'a>(
        &'a self,
        target: &'a SshTarget,
        local: PortReservation,
        remote: u16,
    ) -> BoxFuture<'a, Result<Box<dyn Forwarding>, HubError>>;

    /// Admission precedes all installation and SSH. Scripted connectors use
    /// no OS exposure; the real connector must return the durable share token.
    fn reserve_share(
        &self,
        local: u16,
    ) -> BoxFuture<'_, Result<Option<splitty_remote::tunnel::exposure::Share>, HubError>>;

    /// Share `localhost:<local>` here as `localhost:<port>` on `target`
    /// (a reverse forward), once the host's relay listens: the install's
    /// prepare, `remote-relay prepare`, then `ssh -R` with `remote-relay
    /// serve`.
    fn reverse<'a>(
        &'a self,
        target: &'a SshTarget,
        local: u16,
        port: u16,
        share: Option<&'a splitty_remote::tunnel::exposure::Share>,
    ) -> BoxFuture<'a, Result<Box<dyn Forwarding>, HubError>>;
}

/// A forward the hub holds, in either direction: an `ssh` with the system
/// `ssh`, a listener of the test in tests. Dropping it ends it.
pub trait Forwarding: Send {
    /// Resolves when the forward has ended, with why. Cancel-safe.
    fn ended(&mut self) -> BoxFuture<'_, String>;

    /// End the forward and wait until its local port is free.
    fn stop(&mut self) -> BoxFuture<'_, ()>;
}

/// The steps of host preparation, in the order they can occur. A native host
/// stream reports them as the `phase` of transport progress reports; the
/// native client receives them before the host stream is ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    /// The server is being installed on the host.
    Install,
    /// The host is asked for its daemon (and starts a missing one).
    Daemon,
    /// With `update=1`: the host's daemon runs another version and is
    /// stopped, so that this version starts.
    Update,
    /// The host started its daemon for this socket.
    Started,
    /// The bridge is being opened.
    Bridge,
}

impl Step {
    const ALL: [Step; 5] = [
        Step::Install,
        Step::Daemon,
        Step::Update,
        Step::Started,
        Step::Bridge,
    ];

    /// The step's name on the wire, the one place it is spelled.
    pub fn name(self) -> &'static str {
        match self {
            Step::Install => "install",
            Step::Daemon => "daemon",
            Step::Update => "update",
            Step::Started => "started",
            Step::Bridge => "bridge",
        }
    }

    /// The step a progress report's phase names; `None` for a phase that is
    /// no step, such as the transport's own `connecting`.
    pub fn from_name(name: &str) -> Option<Step> {
        Step::ALL.into_iter().find(|step| step.name() == name)
    }
}

/// One preparation step reached, with its message for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Progress {
    step: Step,
    message: String,
}

/// The hub's own messages. All but the last one come before the relay.
#[derive(Debug, Serialize)]
#[serde(tag = "type")]
enum HubMessage<'a> {
    #[serde(rename = "remote.ready")]
    Ready {
        target: &'a str,
        daemon: ReadyDaemon<'a>,
        update: failure::UpdateAvailability,
        screens: &'a [Screen],
        #[serde(flatten)]
        agents: &'a native::AgentSupport,
    },
    #[serde(rename = "remote.error")]
    Error(&'a Failure),
    /// The host sends nothing although it was asked, or it does so again.
    #[serde(rename = "remote.silent")]
    Silent { silent: bool },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadyDaemon<'a> {
    version: &'a str,
    protocol: u32,
    /// Whether its sessions outlive it, so an update ends none.
    keeps_sessions: bool,
    /// Whether this socket's handshake started it.
    started: bool,
}

/// A stream that reached the host: its bridge delivered the first message of the
/// daemon, or of the open desktop app that is meant.
struct Reached {
    target: SshTarget,
    bridge: NativeBridge,
    first: Charged<Incoming>,
    daemon: RunningDaemon,
    update: failure::UpdateAvailability,
    screens: Vec<Screen>,
    _metadata: splitty_transport::budget::Lease,
    _authentication: Arc<splitty_remote::askpass::Session>,
}

/// Coalesced passive invalidation. Receivers read current state after a signal.
#[derive(Clone)]
pub(super) struct Changes(tokio::sync::watch::Sender<()>);
impl Default for Changes {
    fn default() -> Self {
        Self(tokio::sync::watch::channel(()).0)
    }
}
impl Changes {
    fn send(&self) {
        self.0.send_replace(());
    }
}

/// The hub of one server.
pub struct Hub {
    changes: Changes,
    connector: Arc<dyn Connector>,
    /// The configuration directory, where the recent hosts and the
    /// remembered screens and host directories are kept.
    config_dir: PathBuf,
    /// The user's SSH directory, for the configured hosts.
    ssh_dir: Option<PathBuf>,
    open_hosts: Mutex<remembered::OpenHosts>,
    forwards: forwards::Forwards,
    reverses: reverse::Reverses,
    domain: Mutex<Arc<admission::Domain>>,
    backends: Mutex<HashMap<String, Weak<admission::Backend>>>,
    authentication: splitty_remote::askpass::Sessions,
    auto_forwards: auto_forward::AutoForwards,
    own: own::OwnDaemon,
    /// The service's settings, for `remote.autoForwardPorts`; without them
    /// nothing is forwarded automatically.
    settings: Option<Arc<std::sync::RwLock<splitty_core::config::HomeConfig>>>,
}

impl Hub {
    pub fn new(
        connector: Box<dyn Connector>,
        config_dir: PathBuf,
        ssh_dir: Option<PathBuf>,
    ) -> Self {
        let connector: Arc<dyn Connector> = Arc::from(connector);
        let changes = Changes::default();
        Self {
            forwards: forwards::Forwards::with_changes(
                connector.clone(),
                config_dir.clone(),
                changes.clone(),
            ),
            reverses: reverse::Reverses::with_changes(
                connector.clone(),
                config_dir.clone(),
                changes.clone(),
            ),
            changes,
            connector,
            config_dir,
            ssh_dir,
            open_hosts: Mutex::default(),
            domain: Mutex::new(admission::Domain::new()),
            backends: Mutex::default(),
            authentication: splitty_remote::askpass::Sessions::default(),
            auto_forwards: auto_forward::AutoForwards::default(),
            own: own::OwnDaemon::default(),
            settings: None,
        }
    }

    /// The service ends, and its forwards with it, whoever still holds the hub.
    /// Their `ssh` would run on without the process and keep the local port; that
    /// of a host stream or a shared port ends with its standard input.
    pub async fn close(&self) {
        self.forwards.close().await;
    }

    /// Another application has its own limits. What the last one had open may
    /// still be coming to its end. If that one was lost, its hosts are for this
    /// one to open again.
    pub fn next_application(&self) {
        *self
            .domain
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = admission::Domain::new();
        self.open_hosts().hand_on();
    }

    /// Whether the application has a host open, or a lost one had.
    pub(crate) fn has_open_hosts(&self) -> bool {
        !self.open_hosts().is_empty()
    }

    // Only for a moment: whoever waits for the next application asks as well.
    fn open_hosts(&self) -> std::sync::MutexGuard<'_, remembered::OpenHosts> {
        self.open_hosts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Read `remote.autoForwardPorts` from the service's current settings.
    pub fn with_settings(
        mut self,
        settings: Arc<std::sync::RwLock<splitty_core::config::HomeConfig>>,
    ) -> Self {
        self.settings = Some(settings);
        self
    }

    fn auto_forward_enabled(&self) -> bool {
        self.settings.as_ref().is_some_and(|settings| {
            settings
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remote
                .auto_forward_ports
        })
    }

    /// Follow a frame a relay to `target` carries to its client.
    fn observe_ports(
        &self,
        watch: &mut auto_forward::Watch,
        frame: &splitty_transport::codec::Frame,
    ) {
        watch.observe(
            frame,
            || self.auto_forward_enabled(),
            |target, port| self.forwards.open_automatically(target, port),
        );
    }

    /// The hub of the user the server runs as: the system `ssh`, the
    /// configuration directory and `~/.ssh`.
    pub fn system() -> Self {
        Self::new(
            Box::new(SshConnector),
            splitty_core::config::config_dir(),
            hosts::default_ssh_dir(),
        )
    }

    pub fn changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.changes.0.subscribe()
    }

    /// The known hosts in the local directory.
    pub fn known_hosts(&self) -> Vec<KnownHost> {
        hosts::known(&self.config_dir, self.ssh_dir.as_deref())
    }

    pub fn host_preferences(&self) -> HostPreferences {
        hosts::preferences(&self.config_dir)
    }

    pub fn update_host_preference(
        &self,
        document: serde_json::Value,
    ) -> Result<HostPreference, PreferenceError> {
        hosts::update_preference(&self.config_dir, document).inspect(|_| self.changes.send())
    }

    /// The stored order of the client's host groups.
    pub fn host_order(&self) -> HostOrder {
        hosts::host_order(&self.config_dir)
    }

    /// Replace the order of the host groups, for `PUT /api/remote/host-order`.
    pub fn set_host_order(
        &self,
        document: serde_json::Value,
    ) -> Result<HostOrder, PreferenceError> {
        hosts::set_host_order(&self.config_dir, document).inspect(|_| self.changes.send())
    }

    /// Forget metadata only: running connections, screens and forwards remain.
    pub fn forget_host(&self, document: serde_json::Value) -> Result<(), PreferenceError> {
        let object = document
            .as_object()
            .ok_or_else(|| PreferenceError::Invalid("expected a target object".into()))?;
        if object.len() != 1 {
            return Err(PreferenceError::Invalid("only target is accepted".into()));
        }
        let target = hosts::checked_target(object.get("target"))?;
        let _writing = hosts::lock(&self.config_dir)?;
        // Tombstone first: a partial failure cannot resurrect the host through
        // a cached directory or the user's unchanged SSH configuration.
        hosts::forget_locked(&self.config_dir, &target)?;
        self.changes.send();
        catalog::forget(&self.config_dir, &target)?;
        Ok(())
    }

    /// The remembered remote screens, for `GET /api/remote/screens`.
    pub fn remembered_screens(&self) -> Remembered {
        // By itself, since the note would stay locked for a whole expression.
        let lost_hosts = self.open_hosts().lost();
        let remembered = Remembered {
            lost_hosts,
            ..remembered::read(&self.config_dir)
        };
        remembered.set_apart(OWN_MACHINE)
    }

    /// Replace the remembered remote screens with the list a client sent,
    /// for `PUT /api/remote/screens`, and return what is stored.
    pub fn remember_screens(
        &self,
        document: serde_json::Value,
    ) -> Result<Remembered, RememberError> {
        let remembered = remembered::check(document)?;
        let _writing = hosts::lock(&self.config_dir)?;
        remembered::write(&self.config_dir, &remembered)?;
        Ok(remembered.set_apart(OWN_MACHINE))
    }

    /// Replace the remembered Screens of one host with those a client sent,
    /// for `PUT /api/remote/screens/host`, and return the stored list. The
    /// other hosts' entries stay as they are, also those that another service
    /// with this configuration writes at the same time.
    pub fn remember_host_screens(
        &self,
        document: serde_json::Value,
    ) -> Result<Remembered, RememberError> {
        let host = remembered::check_host(document)?;
        self.open_hosts().follow(&host);
        let _writing = hosts::lock(&self.config_dir)?;
        let mut stored = remembered::read(&self.config_dir);
        remembered::replace_host(&mut stored, &host);
        remembered::write(&self.config_dir, &stored)?;
        stored.lost_hosts = self.open_hosts().lost();
        Ok(stored.set_apart(OWN_MACHINE))
    }

    /// The last observed host directories.
    pub fn catalog(&self) -> Catalog {
        catalog::read(&self.config_dir)
    }

    /// Replace only the observed host's directory.
    /// Both catalog methods only access local metadata, never the connector.
    pub fn update_catalog(&self, document: serde_json::Value) -> Result<HostCatalog, CatalogError> {
        let update = catalog::check(document)?;
        let _writing = hosts::lock(&self.config_dir)?;
        catalog::update(&self.config_dir, update).inspect(|_| self.changes.send())
    }

    fn observe_handshake(&self, target: &str, screens: &[Screen]) {
        if screens.len() > 200
            || screens.iter().any(|screen| {
                screen.id.chars().count() > 256
                    || screen
                        .name
                        .as_ref()
                        .is_some_and(|name| name.chars().count() > 200)
            })
        {
            tracing::warn!("host directory exceeds cache limits");
            self.changes.send();
            return;
        }
        let observation = serde_json::json!({"target": target, "screens": screens});
        if let Err(error) = self.update_catalog(observation) {
            tracing::warn!(%error, "could not cache the host screen directory");
        }
        self.changes.send();
    }

    /// Open a forward of `port` on `target`, for `POST /api/remote/forwards`,
    /// or return the one that exists.
    pub async fn open_forward(&self, target: &str, port: i64) -> Result<ForwardInfo, ForwardError> {
        self.forwards.open(target, port, None, false).await
    }

    pub async fn open_forward_preserving_restore(
        &self,
        target: &str,
        port: i64,
        local: Option<i64>,
        automatic: bool,
        preserve_restore: bool,
    ) -> Result<ForwardInfo, ForwardError> {
        self.forwards
            .open_with_restore(target, port, local, automatic, preserve_restore)
            .await
    }

    pub async fn save_forward_with_restore(
        &self,
        target: &str,
        port: i64,
        local: Option<i64>,
        label: Option<String>,
        enabled: Option<bool>,
    ) -> Result<SavedForward, ForwardError> {
        self.forwards
            .save_with_restore(target, port, local, label, enabled)
            .await
    }

    pub async fn open_forward_at(
        &self,
        target: &str,
        port: i64,
        local: Option<i64>,
        automatic: bool,
        preserve_restore: bool,
        options: splitty_core::native_api::forwards::ForwardOptions,
    ) -> Result<ForwardInfo, ForwardError> {
        self.forwards
            .open_with_bind(target, port, local, automatic, preserve_restore, options)
            .await
    }
    pub async fn save_forward_at(
        &self,
        target: &str,
        port: i64,
        local: Option<i64>,
        label: Option<String>,
        enabled: Option<bool>,
        options: splitty_core::native_api::forwards::ForwardOptions,
    ) -> Result<SavedForward, ForwardError> {
        self.forwards
            .save_with_bind(target, port, local, label, enabled, options)
            .await
    }

    pub fn forward_preferences(&self) -> Preferences {
        self.forwards.preferences()
    }

    pub async fn save_forward(
        &self,
        target: &str,
        port: i64,
        local: Option<i64>,
        label: Option<String>,
    ) -> Result<SavedForward, ForwardError> {
        self.forwards.save(target, port, local, label).await
    }

    pub async fn forget_forward(&self, target: &str, port: i64) -> Result<(), ForwardError> {
        self.forwards.forget(target, port).await
    }

    /// Every forward, for `GET /api/remote/forwards`.
    pub fn forwards(&self) -> Vec<ForwardInfo> {
        self.forwards.list()
    }

    /// Stop a forward, for `DELETE /api/remote/forwards`.
    pub async fn stop_forward(&self, target: &str, port: i64) -> Result<(), ForwardError> {
        self.forwards.stop(target, port).await
    }

    /// Share local port `local` as `port` of `target`, for `POST
    /// /api/remote/reverse-forwards`, or return the one that exists.
    pub async fn open_reverse(
        &self,
        target: &str,
        port: i64,
        local: i64,
    ) -> Result<ReverseInfo, ForwardError> {
        self.reverses.open(target, port, local).await
    }

    /// Every reverse forward, for `GET /api/remote/reverse-forwards`.
    pub fn reverses(&self) -> Vec<ReverseInfo> {
        self.reverses.list()
    }

    /// Stop a reverse forward, for `DELETE /api/remote/reverse-forwards`.
    pub async fn stop_reverse(&self, target: &str, port: i64) -> Result<(), ForwardError> {
        self.reverses.stop(target, port).await
    }

    pub fn reverse_preferences(&self) -> ReversePreferences {
        self.reverses.preferences()
    }

    pub async fn save_reverse(
        &self,
        target: &str,
        port: i64,
        local: Option<i64>,
    ) -> Result<SavedReverse, ForwardError> {
        self.reverses.save(target, port, local).await
    }

    pub async fn forget_reverse(&self, target: &str, port: i64) -> Result<(), ForwardError> {
        self.reverses.forget(target, port).await
    }

    /// Install, handshake, the update when asked for, protocol check and
    /// bridge, until the daemon's first message arrived through the bridge.
    async fn reach(
        &self,
        target: SshTarget,
        update: bool,
        progress: mpsc::Sender<Charged<Progress>>,
        context: &splitty_transport::queue::Context,
    ) -> Result<Reached, HubError> {
        let machine = target.machine();
        let authentication = self.authentication.for_target(machine.as_str());
        let own = target.is_own_machine();
        let reached = authentication
            .scope(async {
                let answers = authentication.clone();
                match target.desktop() {
                    Some(_) => {
                        self.reach_desktop(target, &progress, context, answers)
                            .await
                    }
                    None => {
                        self.reach_authenticated(target, update, progress, context, answers)
                            .await
                    }
                }
            })
            .await;
        if reached.is_err() {
            authentication.invalidate();
        }
        // An update may have replaced it, also where the connection to the new
        // one has failed.
        if own && (update || reached.is_ok()) {
            self.observe_own_daemon();
        }
        reached
    }

    /// The server of a host, and what it says about the daemon there.
    async fn discover(
        &self,
        target: &SshTarget,
        running: Running,
        on_install: &(dyn Fn() -> Box<dyn FnOnce(&str) + Send> + Send + Sync),
        asking: &(dyn Fn() -> Result<(), HubError> + Send + Sync),
        context: &splitty_transport::queue::Context,
    ) -> Result<(Prepared, Charged<Handshake>), HubError> {
        let own = target.is_own_machine();
        let mut prepared = self
            .connector
            .prepare(target, running, on_install(), context)
            .await?;
        asking()?;
        // The daemon of the own machine is offered while it runs. One that has
        // ended since has nothing to show.
        let first = self
            .connector
            .handshake(target, &prepared, !own, context)
            .await;
        // A kept server that cannot answer (an older one may not know this
        // handshake), or whose daemon this client cannot use as it is, gives
        // way to this client's own, which decides what is offered.
        let handshake = match first {
            Ok(answer) if prepared.kept.is_none() || usable(target.name(), &answer) => answer,
            Err(error) if prepared.kept.is_none() => return Err(error),
            _ => {
                let running = if own { Running::Ask } else { Running::Install };
                prepared = self
                    .connector
                    .prepare(target, running, on_install(), context)
                    .await?;
                self.connector
                    .handshake(target, &prepared, !own, context)
                    .await?
            }
        };
        Ok((prepared, handshake))
    }

    /// Capacity for one more stream to `target`, which keeps its quota apart
    /// from that of others.
    fn begin(
        &self,
        target: &SshTarget,
    ) -> Result<(admission::Carrier, admission::Opening), HubError> {
        // Trusted hub/domain quota keys, shared by every active stream to a
        // host. Weak entries disappear when the last connection/opening ends.
        let admission = admission::Admission::global();
        let carrier = admission
            .carrier()
            .map_err(|e| HubError::Capacity(e.to_string()))?;
        let backend = {
            let mut backends = self
                .backends
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            backends.retain(|_, value| value.strong_count() != 0);
            match backends.get(target.as_str()).and_then(Weak::upgrade) {
                Some(backend) => backend,
                None => {
                    let backend = admission::Backend::new();
                    backends.insert(target.as_str().into(), Arc::downgrade(&backend));
                    backend
                }
            }
        };
        let domain = self
            .domain
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let opening = admission
            .begin(admission::Assignment::new(backend, domain))
            .map_err(|e| HubError::Capacity(e.to_string()))?;
        Ok((carrier, opening))
    }

    /// The Screens of a desktop app that is open on a host. Nothing is started,
    /// installed or changed for that, neither there nor in what is kept here.
    async fn reach_desktop(
        &self,
        target: SshTarget,
        progress: &mpsc::Sender<Charged<Progress>>,
        context: &splitty_transport::queue::Context,
        authentication: Arc<splitty_remote::askpass::Session>,
    ) -> Result<Reached, HubError> {
        let capacity = self.begin(&target)?;
        let machine = target.machine();
        let host = machine.name().to_owned();
        report(
            progress,
            context,
            Step::Daemon,
            format_args!("Looking for the Splitty that is open on {host}..."),
        )?;
        let (connector, running) = (&self.connector, Running::Find);
        let prepared = connector
            .prepare(&machine, running, Box::new(|_| {}), context)
            .await?;
        let handshake = connector
            .handshake(&machine, &prepared, false, context)
            .await?;
        let (handshake, metadata) = handshake.into_parts();
        let mut open = handshake.desktops.into_iter();
        let desktop = open.find(|open| target.desktop() == Some(&open.instance));
        let desktop = desktop.ok_or_else(|| HubError::DesktopClosed { host: host.clone() })?;
        let daemon = RunningDaemon::from(&desktop);
        if !can_use(&daemon) {
            let version = desktop.version;
            let is_later = is_later(&daemon);
            return Err(HubError::DesktopIncompatible {
                host,
                version,
                is_later,
            });
        }
        report(
            progress,
            context,
            Step::Bridge,
            format_args!("Opening the bridge to {host}..."),
        )?;
        let bridge = connector
            .bridge(&target, &prepared.server, &daemon, capacity, context)
            .await?;
        let (bridge, first) = greeted(&host, bridge).await?;
        Ok(Reached {
            target,
            bridge,
            first,
            daemon,
            update: failure::UpdateAvailability::decided(false, false),
            screens: desktop.screens,
            _metadata: metadata,
            _authentication: authentication,
        })
    }

    async fn reach_authenticated(
        &self,
        target: SshTarget,
        update: bool,
        progress: mpsc::Sender<Charged<Progress>>,
        context: &splitty_transport::queue::Context,
        authentication: Arc<splitty_remote::askpass::Session>,
    ) -> Result<Reached, HubError> {
        let capacity = self.begin(&target)?;
        let host = target.name().to_owned();
        let report =
            |step, message: std::fmt::Arguments<'_>| report(&progress, context, step, message);

        let on_install = || -> Box<dyn FnOnce(&str) + Send> {
            let install_progress = progress.clone();
            let install_host = host.clone();
            let install_context = context.clone();
            Box::new(move |arch: &str| {
                match install_context.budget.display(
                    &format_args!("Installing Splitty {VERSION} on {install_host} ({arch})..."),
                    true,
                ) {
                    Ok(message) => {
                        let _ = install_progress.try_send(message.map(|message| Progress {
                            step: Step::Install,
                            message,
                        }));
                    }
                    Err(_) => install_context.close(),
                }
            })
        };
        // A daemon that runs from an installed server of another version is
        // used with that server, so connecting uploads nothing; a confirmed
        // update installs this client's.
        let server = if update {
            Running::Install
        } else {
            Running::Keep
        };
        let asking = || {
            report(
                Step::Daemon,
                format_args!("Asking {host} for its Splitty daemon..."),
            )
        };
        let (prepared, handshake) = self
            .discover(&target, server, &on_install, &asking, context)
            .await?;
        let (mut handshake, reservation) = handshake.into_parts();
        let mut metadata = Some(reservation);
        let result = async {
            let mut daemon = running(&host, &handshake)?;
            if daemon.legacy {
                let offer = migration_offer(daemon, VERSION, Some(&handshake.server.version));
                let Some(offer) = offer else {
                    let message = match &daemon.legacy_migration {
                        Some(splitty_remote::handshake::LegacyMigration::Blocked { message }) => message.clone(),
                        _ => format!("The legacy Splitty daemon on {host} cannot be migrated safely by this client. Update or restart it explicitly on the host before connecting."),
                    };
                    return Err(HubError::MigrationUnavailable { message });
                };
                if !update {
                    return Err(HubError::MigrationRequired { host, offer });
                }
                report(Step::Update, format_args!("Updating legacy Splitty on {host}; its kept sessions continue running..."))?;
                // This reach owns exactly one explicit intent. Mutation and
                // post-mutation discovery errors are permanent, never replayed.
                self.connector.migrate_legacy(&target, &prepared.server, daemon, context)
                    .await.map_err(|error| HubError::MigrationFailed(Box::new(error)))?;
                let updated = self.connector.handshake(&target, &prepared, true, context)
                    .await.map_err(|error| HubError::MigrationFailed(Box::new(error)))?;
                let (updated, reservation) = updated.into_parts();
                handshake = updated;
                metadata = Some(reservation);
                daemon = running(&host, &handshake)
                    .map_err(|error| HubError::MigrationFailed(Box::new(error)))?;
                if daemon.version != VERSION || !daemon.supports_native() {
                    return Err(HubError::MigrationFailed(Box::new(HubError::MigrationUnavailable {
                        message: "the requested native replacement was not confirmed".into(),
                    })));
                }
            }
            // The update needs the running daemon's version, which this handshake
            // tells: it starts no daemon when one runs, so asking first would cost
            // a call. A daemon it started is the answering server's own.
            if update && !daemon.started && daemon.version != VERSION {
                if let UpdatePlan::Notice(message) =
                    update_plan(daemon, &host, VERSION, Some(&handshake.server.version))
                {
                    return Err(HubError::UpdateRefused { message });
                }
                report(
                    Step::Update,
                    format_args!(
                        "Updating Splitty {} on {host}; its sessions keep running...",
                        daemon.version
                    ),
                )?;
                self.connector
                    .stop_daemon(&target, &prepared.server, daemon, context)
                    .await?;
                let updated = self
                    .connector
                    .handshake(&target, &prepared, true, context)
                    .await?;
                let (updated, reservation) = updated.into_parts();
                handshake = updated;
                metadata = Some(reservation);
                daemon = running(&host, &handshake)?;
                // `daemon stop` waits only briefly for the daemon to end.
                if daemon.version != VERSION {
                    return Err(HubError::NotStopped {
                        host,
                        version: daemon.version.clone(),
                    });
                }
            }
            if daemon.started {
                report(
                    Step::Started,
                    format_args!("Started a private Splitty daemon on {host}."),
                )?;
            }
            // With a kept server the replacement is the one this client
            // carries: a confirmed update installs it first.
            let replacement = if prepared.kept.is_some() && prepared.had_payload {
                VERSION
            } else {
                &handshake.server.version
            };
            let update_availability = failure::UpdateAvailability::new(daemon, replacement);
            // A daemon that this client cannot use keeps running untouched.
            if !can_use(daemon) {
                return Err(HubError::Incompatible {
                    host,
                    version: daemon.version.clone(),
                    protocol: daemon.protocol,
                    keeps_sessions: daemon.keeps_sessions,
                    update_available: update_availability.available,
                    ours: PROTOCOL_VERSION,
                    is_later: is_later(daemon),
                    screens: handshake.screens,
                });
            }
            report(
                Step::Bridge,
                format_args!("Opening the bridge to {host}..."),
            )?;
            let bridge = self
                .connector
                .bridge(
                    &target,
                    &prepared.server,
                    daemon,
                    capacity,
                    context,
                )
                .await?;
            let (bridge, first) = greeted(&host, bridge).await?;
            Ok(Reached {
                target,
                bridge,
                first,
                daemon: handshake.daemon.daemon.expect("validated running daemon"),
                update: update_availability,
                screens: handshake.screens,
                _metadata: metadata.take().expect("metadata reservation"),
                _authentication: authentication,
            })
        }
        .await;
        result.map_err(|error| HubError::Retained {
            error: Box::new(error),
            allocation: Box::new(metadata.take().expect("failed metadata reservation")),
        })
    }
}

/// Tells the client how far its stream has come.
fn report(
    progress: &mpsc::Sender<Charged<Progress>>,
    context: &splitty_transport::queue::Context,
    step: Step,
    message: std::fmt::Arguments<'_>,
) -> Result<(), HubError> {
    let report = context
        .budget
        .display(&message, true)
        .map_err(HubError::NativeBridge)?
        .map(|message| Progress { step, message });
    let _ = progress.try_send(report);
    Ok(())
}

/// The window's protocol is this server's: the UI comes from it.
fn can_use(daemon: &RunningDaemon) -> bool {
    compatible(daemon.protocol, PROTOCOL_VERSION) && daemon.supports_native()
}

/// Whether it speaks a later protocol or transport than this server.
fn is_later(daemon: &RunningDaemon) -> bool {
    let transport = Some(u32::from(wire::VERSION));
    daemon.protocol > PROTOCOL_VERSION || daemon.transport_version > transport
}

/// The bridge with the first message that came through it.
async fn greeted(
    host: &str,
    mut bridge: NativeBridge,
) -> Result<(NativeBridge, Charged<Incoming>), HubError> {
    // The daemon greets every connection with `mux.welcome`. Until it
    // arrives, a bridge that ends failed, and its error output says why.
    let first = match tokio::time::timeout(BRIDGE_TIMEOUT, bridge.recv()).await {
        Ok(Some(frame)) => frame,
        Ok(None) => {
            let (protocol, ended) = bridge.finish().await;
            let protocol = match protocol {
                Err(error) if splitty_remote::bridge::protocol_failure(&error) => {
                    return Err(HubError::NativeBridge(error))
                }
                result => result,
            };
            if ended
                .status
                .as_ref()
                .is_ok_and(|status| status.code() == Some(255))
            {
                return Err(HubError::Bridge(bridge_failure(host, ended)));
            }
            if let Err(error) = protocol {
                return Err(HubError::NativeBridge(error));
            }
            return Err(HubError::Bridge(bridge_failure(host, ended)));
        }
        Err(_) => {
            let _ = bridge.finish().await;
            return Err(HubError::BridgeSilent {
                host: host.to_owned(),
                seconds: BRIDGE_TIMEOUT.as_secs(),
            });
        }
    };
    #[derive(serde::Deserialize)]
    struct Welcome<'a> {
        #[serde(rename = "type")]
        kind: &'a str,
    }
    let welcome = first.frame.kind == Kind::Text
        && first
            .frame
            .application()
            .ok()
            .and_then(|(_, bytes)| serde_json::from_slice::<Welcome<'_>>(bytes).ok())
            .is_some_and(|message| message.kind == "mux.welcome");
    if !welcome {
        let _ = bridge.finish().await;
        return Err(HubError::NativeBridge(io::Error::new(
            io::ErrorKind::InvalidData,
            "the native host did not begin with mux.welcome",
        )));
    }
    Ok((bridge, first))
}

/// The daemon the handshake found running or started.
/// Whether the daemon a kept server answered for can be used as it is: a
/// native one of a protocol this client speaks that already ran. One the kept
/// server had to start means the daemon it was kept for is gone, and a new
/// daemon is this client's to start.
fn usable(host: &str, handshake: &Handshake) -> bool {
    running(host, handshake).is_ok_and(|daemon| {
        !daemon.legacy
            && !daemon.started
            && daemon.supports_native()
            && compatible(daemon.protocol, PROTOCOL_VERSION)
    })
}

fn running<'a>(host: &str, handshake: &'a Handshake) -> Result<&'a RunningDaemon, HubError> {
    match &handshake.daemon.daemon {
        Some(daemon) if handshake.daemon.running => Ok(daemon),
        _ => Err(HubError::NoDaemon {
            host: host.to_owned(),
        }),
    }
}

/// A bridge that ended, as an `ssh` failure: its status and error output.
fn bridge_failure(host: &str, ended: Ended) -> SshError {
    match ended.status {
        Ok(status) => ssh::classify_budgeted(host, status, &ended.stderr, &ended.budget),
        Err(error) => {
            let size = match splitty_transport::budget::display_size(&error)
                .ok()
                .and_then(|bytes| bytes.checked_add(host.len()))
                .and_then(|bytes| bytes.checked_add(ended.stderr.len()))
                .and_then(|bytes| bytes.checked_mul(8))
                .and_then(|bytes| bytes.checked_add(4096))
            {
                Some(size) => size,
                None => {
                    return SshError::Spawn(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "bridge diagnostic capacity exhausted",
                    ))
                }
            };
            let storage = match ended.budget.reserve(size, false) {
                Ok(storage) => storage,
                Err(error) => {
                    return SshError::Spawn(io::Error::new(io::ErrorKind::WouldBlock, error))
                }
            };
            let message = format!("the bridge to {host} could not be watched: {error}");
            let stderr = ended.stderr.to_string();
            let retained = message.capacity()
                + stderr.capacity()
                + std::mem::size_of::<SshError>()
                + std::mem::size_of::<splitty_transport::budget::Lease>();
            SshError::Failed {
                allocation: Some(Box::new(storage.shrink(retained))),
                message,
                status: None,
                stderr,
                hint: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(message: &HubMessage<'_>) -> serde_json::Value {
        serde_json::to_value(message).expect("serialize")
    }

    /// The hub's replies keep the JSON clients have read (`docs/protocol.ts`).
    #[test]
    fn replies_keep_their_json() {
        use preferences::SavedError;
        use serde_json::json;
        fn value(reply: &impl serde::Serialize) -> serde_json::Value {
            serde_json::to_value(reply).expect("serialize")
        }
        let error = SavedError {
            code: "local_port_conflict".into(),
            message: "occupied".into(),
            hint: Some("close it".into()),
        };
        assert_eq!(
            value(&vec![ForwardInfo {
                id: Some("a1".into()),
                target: "vm1".into(),
                remote: 3000,
                local: 4173,
                bind: splitty_core::native_api::forwards::default_bind(),
                url: "http://localhost:4173/".into(),
                state: ForwardState::Up,
            }]),
            json!([{"id":"a1","target":"vm1","remote":3000,"local":4173,
                    "url":"http://localhost:4173/","state":"up"}])
        );
        assert_eq!(
            value(&Preferences {
                version: 1,
                forwards: vec![
                    SavedForward {
                        auto_local: false,
                        target: "vm1".into(),
                        remote: 3000,
                        local: 4173,
                        bind: splitty_core::native_api::forwards::default_bind(),
                        label: "App".into(),
                        enabled: true,
                        last_error: Some(error.clone()),
                    },
                    SavedForward {
                        auto_local: false,
                        target: "vm1".into(),
                        remote: 3001,
                        local: 3001,
                        bind: splitty_core::native_api::forwards::default_bind(),
                        label: String::new(),
                        enabled: false,
                        last_error: None,
                    },
                ],
            }),
            json!({"version":1,"forwards":[
                {"target":"vm1","remote":3000,"local":4173,"label":"App","enabled":true,
                 "lastError":{"code":"local_port_conflict","message":"occupied","hint":"close it"}},
                {"target":"vm1","remote":3001,"local":3001,"label":"","enabled":false}
            ]})
        );
        assert_eq!(
            value(&vec![ReverseInfo {
                target: "vm1".into(),
                remote: 8080,
                local: 9090,
                state: ForwardState::Down,
            }]),
            json!([{"target":"vm1","remote":8080,"local":9090,"state":"down"}])
        );
        assert_eq!(
            value(&ReversePreferences {
                version: 1,
                forwards: vec![SavedReverse {
                    target: "vm1".into(),
                    remote: 8080,
                    local: 9090,
                    enabled: false,
                    last_error: Some(SavedError {
                        hint: None,
                        ..error.clone()
                    }),
                }],
            }),
            json!({"version":1,"forwards":[{"target":"vm1","remote":8080,"local":9090,
                "enabled":false,"lastError":{"code":"local_port_conflict","message":"occupied"}}]})
        );
        let dir = tempfile::tempdir().expect("temporary directory");
        let host = splitty_core::native_api::remembered::HostScreens::new(
            "vm1",
            vec![
                splitty_core::native_api::remembered::HostScreen::new("s1", Some("api".into())),
                splitty_core::native_api::remembered::HostScreen::new("s2", None),
            ],
            true,
        );
        let mut list = remembered::read(dir.path());
        remembered::replace_host(&mut list, &host);
        assert_eq!(
            value(&list),
            json!({"version":1,"screens":[
                {"target":"vm1","screenId":"s1","name":"api","closed":true},
                {"target":"vm1","screenId":"s2","closed":true}
            ]})
        );
    }

    /// Only the hosts that an application had open when it was lost are for the
    /// next one, not all that the list holds.
    #[cfg(unix)]
    #[test]
    fn the_next_application_gets_the_hosts_of_a_lost_one() {
        use serde_json::json;
        let dir = tempfile::tempdir().expect("temporary directory");
        let service = || {
            let host = Box::new(testing::ScriptedHost::new(dir.path()));
            Hub::new(host, dir.path().join("config"), None)
        };
        let write = |hub: &Hub, target: &str, screens: &[&str], closed: bool| {
            let screens: Vec<_> = screens.iter().map(|id| json!({"screenId": id})).collect();
            let host = json!({"target": target, "screens": screens, "closed": closed});
            hub.remember_host_screens(host).expect("a host").lost_hosts
        };
        write(&service(), "earlier", &["a"], false);
        let hub = service();
        assert!(!hub.has_open_hosts());
        for host in ["vm3", "vm1", "closed", "forgotten"] {
            assert!(write(&hub, host, &["a"], false).is_empty());
        }
        write(&hub, "closed", &["a"], true);
        write(&hub, "forgotten", &[], false);
        assert!(hub.remembered_screens().lost_hosts.is_empty());

        hub.next_application();
        assert_eq!(hub.remembered_screens().lost_hosts, ["vm1", "vm3"]);
        // This one is lost before it has connected all of them.
        assert_eq!(write(&hub, "vm2", &["a"], false), ["vm1", "vm3"]);
        assert_eq!(write(&hub, "vm3", &["a"], true), ["vm1"]);
        hub.next_application();
        assert_eq!(hub.remembered_screens().lost_hosts, ["vm1", "vm2"]);
        let file = std::fs::read_to_string(dir.path().join("config").join(remembered::FILE));
        let file: serde_json::Value = serde_json::from_str(&file.expect("a list")).expect("JSON");
        let mut fields: Vec<_> = file.as_object().expect("an object").keys().collect();
        fields.sort();
        assert_eq!(fields, ["screens", "version"]);
        assert!(hub.has_open_hosts());
    }

    #[cfg(unix)]
    #[test]
    fn a_slow_list_does_not_hold_up_the_next_application() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let host = Box::new(testing::ScriptedHost::new(dir.path()));
        let hub = Arc::new(Hub::new(host, dir.path().into(), None));
        let list = dir.path().join(remembered::FILE);
        nix::unistd::mkfifo(&list, nix::sys::stat::Mode::S_IRWXU).expect("fifo");
        let reading = hub.clone();
        let read = std::thread::spawn(move || reading.remembered_screens());
        // It opens once the other side is there, which reads until this closes.
        let slow = std::fs::OpenOptions::new().write(true).open(&list);
        let is_free = hub.open_hosts.try_lock().is_ok();
        drop(slow.expect("the fifo"));
        read.join().expect("a read");
        assert!(is_free);
    }

    /// Each desktop has a service of its own, and all of them write one list.
    /// The helper asks for the open hosts while nobody waits for the file.
    #[cfg(unix)]
    #[test]
    fn a_write_waits_for_another_service_and_keeps_what_that_has_written() {
        use serde_json::json;
        use std::time::Duration;
        let dir = tempfile::tempdir().expect("temporary directory");
        let config = dir.path().join("config");
        let host = Box::new(testing::ScriptedHost::new(dir.path()));
        let hub = Arc::new(Hub::new(host, config.clone(), None));
        let entry = |target: &str, closed: bool| json!({"target": target, "screens": [{"screenId": "a"}], "closed": closed});
        hub.remember_host_screens(entry("vm2", false))
            .expect("a host");

        let other = hosts::lock(&config).expect("the lock");
        let (done, wait) = std::sync::mpsc::channel();
        let (writing, written) = (hub.clone(), done.clone());
        let host = entry("vm1", false);
        std::thread::spawn(move || {
            writing.remember_host_screens(host).expect("a host");
            written.send("written")
        });
        assert!(wait.recv_timeout(Duration::from_millis(100)).is_err());
        let asking = hub.clone();
        std::thread::spawn(move || {
            asking.next_application();
            done.send("handed on")
        });
        let next = || wait.recv_timeout(Duration::from_secs(10));
        assert_eq!(next(), Ok("handed on"));
        let mut list = remembered::read(&config);
        let closed = remembered::check_host(entry("vm2", true)).expect("a host");
        remembered::replace_host(&mut list, &closed);
        remembered::write(&config, &list).expect("a list");
        drop(other);
        assert_eq!(next(), Ok("written"));
        let list = hub.remembered_screens();
        let has = |target: &str, closed| {
            let mut screens = list.screens.iter();
            screens.any(|screen| screen.target == target && screen.closed == closed)
        };
        assert!(has("vm1", false) && has("vm2", true));
        assert_eq!(list.lost_hosts, ["vm1", "vm2"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_compatible_older_daemon_is_used_with_its_own_server_and_offers_the_update() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let host = testing::ScriptedHost::new(dir.path())
            .with_keeping_daemon("0.0.0", PROTOCOL_VERSION)
            .with_daemon_server();
        let hub = Hub::new(Box::new(host.clone()), dir.path().join("config"), None);
        let context = splitty_transport::queue::Context::default();
        let (progress, mut reports) = mpsc::channel(8);
        let reached = match hub
            .reach(
                SshTarget::parse("vm1").expect("target"),
                false,
                progress,
                &context,
            )
            .await
        {
            Ok(reached) => reached,
            Err(error) => panic!("a compatible daemon connects: {error}"),
        };
        assert_eq!(reached.daemon.version, "0.0.0");
        assert!(
            reached.update.available,
            "the update this client carries is offered, not installed"
        );
        assert_eq!(
            host.asked()[..2],
            ["prepare vm1", "handshake"],
            "one preparation: nothing is installed for the connection"
        );
        while let Ok(report) = reports.try_recv() {
            assert_ne!(report.step, Step::Install, "{}", report.message);
        }
    }

    #[tokio::test]
    async fn a_kept_server_whose_daemon_cannot_be_used_gives_way_to_this_clients() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let host = testing::ScriptedHost::new(dir.path())
            .with_keeping_daemon("0.0.0", PROTOCOL_VERSION + 2)
            .with_daemon_server();
        let hub = Hub::new(Box::new(host.clone()), dir.path().join("config"), None);
        let context = splitty_transport::queue::Context::default();
        let (progress, _reports) = mpsc::channel(8);
        let outcome = hub
            .reach(
                SshTarget::parse("vm1").expect("target"),
                false,
                progress,
                &context,
            )
            .await;
        let error = match outcome {
            Err(error) => error,
            Ok(_) => panic!("incompatible daemon must not connect"),
        };
        let failure = error.failure("vm1");
        assert_eq!(failure.code, Code::Incompatible);
        assert!(failure.update.expect("eligibility").available);
        assert_eq!(
            host.asked(),
            ["prepare vm1", "handshake", "prepare vm1", "handshake"],
            "this client's server is installed to decide what is offered"
        );
    }

    #[tokio::test]
    async fn a_kept_server_that_cannot_answer_the_handshake_gives_way_to_this_clients() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let host = testing::ScriptedHost::new(dir.path())
            .with_keeping_daemon("0.0.0", PROTOCOL_VERSION)
            .with_daemon_server()
            .with_silent_daemon_server();
        let hub = Hub::new(Box::new(host.clone()), dir.path().join("config"), None);
        let context = splitty_transport::queue::Context::default();
        let (progress, _reports) = mpsc::channel(8);
        let reached = match hub
            .reach(
                SshTarget::parse("vm1").expect("target"),
                false,
                progress,
                &context,
            )
            .await
        {
            Ok(reached) => reached,
            Err(error) => panic!("the client's own server connects: {error}"),
        };
        assert_eq!(reached.daemon.version, "0.0.0", "the daemon stays");
        assert_eq!(
            host.asked()[..4],
            ["prepare vm1", "handshake", "prepare vm1", "handshake"]
        );
    }

    #[tokio::test]
    async fn incompatible_update_offer_requires_the_discovered_matching_replacement() {
        for replacement in [VERSION, "0.0.0"] {
            let dir = tempfile::tempdir().expect("temporary directory");
            let host = testing::ScriptedHost::new(dir.path())
                .with_keeping_daemon("0.0.0", PROTOCOL_VERSION + 2)
                .with_server_version(replacement);
            let hub = Hub::new(Box::new(host.clone()), dir.path().join("config"), None);
            let context = splitty_transport::queue::Context::default();
            let (progress, _reports) = mpsc::channel(8);
            let outcome = hub
                .reach(
                    SshTarget::parse("vm1").expect("target"),
                    false,
                    progress,
                    &context,
                )
                .await;
            let error = match outcome {
                Err(error) => error,
                Ok(_) => panic!("incompatible daemon must not connect"),
            };
            let failure = error.failure("vm1");
            assert_eq!(failure.code, Code::Incompatible);
            assert_eq!(
                failure.update.expect("eligibility").available,
                replacement == VERSION
            );
            assert_eq!(
                host.asked(),
                ["prepare vm1", "handshake"],
                "eligibility checks never stop a daemon"
            );
        }
    }

    /// The shapes `docs/protocol.ts` names.
    #[test]
    fn the_hubs_messages_encode_as_the_protocol_names_them() {
        for (step, name) in [
            (Step::Install, "install"),
            (Step::Daemon, "daemon"),
            (Step::Update, "update"),
            (Step::Started, "started"),
            (Step::Bridge, "bridge"),
        ] {
            assert_eq!(step.name(), name);
            assert_eq!(Step::from_name(name), Some(step));
        }
        assert!(Step::ALL.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(Step::from_name("connecting"), None);

        let screens = [
            Screen {
                id: "s1".into(),
                name: Some("api".into()),
                panes: 3,
            },
            Screen {
                id: "s2".into(),
                name: None,
                panes: 1,
            },
        ];
        assert_eq!(
            json(&HubMessage::Ready {
                target: "user@vm1",
                daemon: ReadyDaemon {
                    version: "0.1.0",
                    protocol: 1,
                    keeps_sessions: true,
                    started: true
                },
                update: failure::UpdateAvailability::decided(true, true),
                screens: &screens,
                agents: &native::AgentSupport::default(),
            }),
            serde_json::json!({
                "type": "remote.ready",
                "update": {"available": true, "keepsSessions": true, "toVersion": VERSION},
                "target": "user@vm1",
                "daemon": {"version": "0.1.0", "protocol": 1, "keepsSessions": true, "started": true},
                "screens": [{"id": "s1", "name": "api", "panes": 3}, {"id": "s2", "panes": 1}],
            })
        );

        let incompatible = HubError::Incompatible {
            host: "vm1".into(),
            version: "0.9.0".into(),
            protocol: 3,
            keeps_sessions: true,
            update_available: false,
            ours: 1,
            is_later: true,
            screens: vec![Screen {
                id: "s1".into(),
                name: None,
                panes: 2,
            }],
        }
        .failure("vm1");
        assert_eq!(
            json(&HubMessage::Error(&incompatible)),
            serde_json::json!({
                "type": "remote.error",
                "code": "incompatible",
                "retryable": false,
                "update": {"available": splitty_remote::tunnel::older("0.9.0", VERSION), "keepsSessions": true},
                "message": "vm1 runs Splitty 0.9.0 (protocol 3); this Splitty needs protocol 1.",
                "hint": "Update this Splitty to use vm1. Its daemon keeps running.",
                "version": "0.9.0",
                "protocol": 3,
                "keepsSessions": true,
                "screens": [{"id": "s1", "panes": 2}],
            })
        );
        // The plan names no version the host does not get.
        assert_eq!(
            serde_json::to_value(failure::UpdateAvailability::decided(false, true)).unwrap(),
            serde_json::json!({"available": false, "keepsSessions": true})
        );
    }
}

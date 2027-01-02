//! A scripted host for in-process tests of the hub: what preparing it and
//! its handshake answer is set by the test, and its bridge is a local `sh`
//! script, so the relay runs against a real process and real pipes. Its
//! forwards are listeners of the test process on the forward's local port,
//! which answer every connection with `forwarded <port>` and end when the
//! test says their `ssh` exited. Its reverse forwards are listeners on the
//! host's port that relay to the local port, as the host's relay would.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use futures::future::BoxFuture;
use splitty_core::protocol::PROTOCOL_VERSION;
use splitty_remote::bridge::NativeBridge;
use splitty_remote::handshake::{self, Handshake, RunningDaemon};
use splitty_remote::install::{Prepared, Probe, Running, Server};
use splitty_remote::ssh::{SshError, SshTarget};
use splitty_remote::tunnel::{PortReservation, PortTunnelError, ReverseTunnelError};
use splitty_transport::{admission, negotiation, wire};
use tokio::io::AsyncWriteExt;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::{Connector, Forwarding, HubError, VERSION};

/// The daemon's first message on every bridge of a scripted host.
pub const WELCOME: &str = r#"{"type":"mux.welcome","clientId":"c1","screens":[]}"#;

/// A port nothing listens on here, on `127.0.0.1` or `::1`, which a forward
/// therefore takes as asked. The hub's, the relay's and the HTTP tests take
/// their ports from this one pool, each port once and outside the kernel's
/// automatic range: a port that a test frees is not handed to a parallel
/// test, through the pool or through binding port 0, before the test has seen
/// it free again. Test processes start at different places, so that two at
/// once rarely meet.
///
/// Asking by a connection leaves nothing behind. A listener to try the port
/// would be copied into a program that a parallel test starts just then, and
/// would hold the port until that program runs.
pub fn free_port() -> u16 {
    use std::sync::atomic::AtomicU32;
    static TAKEN: AtomicU32 = AtomicU32::new(0);
    let start = std::process::id() % 100 * 100;
    #[cfg(target_os = "linux")]
    let automatic: Vec<u16> = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range")
        .unwrap()
        .split_whitespace()
        .map(|number| number.parse().unwrap())
        .collect();
    loop {
        let taken = TAKEN.fetch_add(1, Ordering::Relaxed);
        assert!(taken < 10000, "fixture port pool exhausted");
        let number = 20000 + (start + taken) % 10000;
        let port = u16::try_from(number).expect("bounded fixture port");
        #[cfg(target_os = "linux")]
        if (automatic[0]..=automatic[1]).contains(&port) {
            continue;
        }
        if !listens(std::net::Ipv4Addr::LOCALHOST.into(), port)
            && !listens(std::net::Ipv6Addr::LOCALHOST.into(), port)
        {
            return port;
        }
    }
}

fn listens(address: std::net::IpAddr, port: u16) -> bool {
    std::net::TcpStream::connect_timeout(&(address, port).into(), Duration::from_secs(1)).is_ok()
}

/// Whether the local `port` is free, or is within a moment: a program that a
/// parallel test starts holds a copy of a closed listener until it runs.
pub fn freed(port: u16) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let waits = || {
        std::thread::sleep(Duration::from_millis(5));
        std::time::Instant::now() < deadline
    };
    while std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
        if !waits() {
            return false;
        }
    }
    // The listener of this look can have such a copy as well.
    while listens(std::net::Ipv4Addr::LOCALHOST.into(), port) {
        if !waits() {
            return false;
        }
    }
    true
}

/// What a scripted host does when the hub prepares it.
#[derive(Clone, Copy)]
pub enum Prepare {
    /// The server is there.
    Installed,
    /// The server is installed for this architecture.
    Installs(&'static str),
    /// `ssh` fails with status 255 and this error output.
    SshFails(&'static str),
    UnsupportedKernel,
    Checksum,
    DaemonFails,
}

/// A daemon on a scripted host.
#[derive(Clone)]
struct Daemon {
    version: String,
    protocol: u32,
    keeps_sessions: bool,
    transport: u16,
    legacy: bool,
    legacy_migration: Option<handshake::LegacyMigration>,
}

/// A host whose answers a test sets. Clones share the host's daemon and what
/// the host was asked.
#[derive(Clone)]
pub struct ScriptedHost {
    prepare: Prepare,
    preparation_gate: Option<Arc<ForwardGate>>,
    preparation_cleanup: Option<Arc<ForwardGate>>,
    /// The version of the server the handshake runs, which also starts the
    /// daemon when none runs.
    server_version: &'static str,
    /// The protocol version of that server.
    protocol: u32,
    /// Whether the running daemon's own server is installed on the host.
    daemon_server: bool,
    /// Whether that server fails the handshake, as one too old for it does.
    daemon_server_silent: bool,
    /// Whether `daemon stop` ends the daemon.
    stops: bool,
    /// An optional failure script, run instead of the native fixture.
    bridge: Option<&'static str>,
    welcome: &'static str,
    has_screens: bool,
    daemon: Arc<Mutex<Option<Daemon>>>,
    /// The desktop apps that are open, as the handshake names them.
    desktops: Arc<Mutex<Vec<serde_json::Value>>>,
    asked: Arc<Mutex<Vec<String>>>,
    bridge_pid: Arc<Mutex<Option<u32>>>,
    /// When set, a forward's `ssh` fails with status 255 and this error
    /// output.
    forward_fails: Option<&'static str>,
    /// How many of the next forwards fail as if the host were unreachable.
    failing_forwards: Arc<AtomicUsize>,
    /// What ends the running forward of each port of the host.
    forwards: Arc<Mutex<HashMap<u16, Arc<Notify>>>>,
    /// Weak witnesses live exactly as long as each real local listener.
    forward_listeners: Arc<Mutex<Vec<ListenerWitness>>>,
    forward_gates: Arc<Mutex<HashMap<u16, Arc<ForwardGate>>>>,
    stop_gates: Arc<Mutex<HashMap<u16, Arc<ForwardGate>>>>,
    /// The kernel the probe reports.
    kernel: &'static str,
    /// Local ports the exposure registry holds for another claim.
    reserved_shares: HashSet<u16>,
    /// The host's ports in use there.
    busy: Arc<Mutex<HashSet<u16>>>,
    /// How many of the next reverse forwards fail as if the host were
    /// unreachable.
    failing_reverses: Arc<AtomicUsize>,
    /// What ends the running reverse forward of each port of the host.
    reverses: Arc<Mutex<HashMap<u16, Arc<Notify>>>>,
}

impl ScriptedHost {
    /// A host without Splitty: this version is installed, the handshake
    /// starts a daemon of it with one screen, and the bridge greets with
    /// [`WELCOME`] and then echoes every frame. `dir` holds its files.
    pub fn new(_dir: &std::path::Path) -> Self {
        Self {
            prepare: Prepare::Installs("x86_64"),
            preparation_gate: None,
            preparation_cleanup: None,
            server_version: VERSION,
            protocol: PROTOCOL_VERSION,
            daemon_server: false,
            daemon_server_silent: false,
            stops: true,
            bridge: None,
            welcome: WELCOME,
            has_screens: true,
            daemon: Arc::default(),
            desktops: Arc::default(),
            asked: Arc::default(),
            bridge_pid: Arc::default(),
            forward_fails: None,
            failing_forwards: Arc::default(),
            forwards: Arc::default(),
            forward_listeners: Arc::default(),
            forward_gates: Arc::default(),
            stop_gates: Arc::default(),
            kernel: "Linux",
            reserved_shares: HashSet::new(),
            busy: Arc::default(),
            failing_reverses: Arc::default(),
            reverses: Arc::default(),
        }
    }

    /// The probe reports `kernel`, such as `Darwin`.
    pub fn with_kernel(mut self, kernel: &'static str) -> Self {
        self.kernel = kernel;
        self
    }

    /// Sharing local `port` is refused as the exposure registry refuses a
    /// port that another claim holds.
    pub fn with_reserved_share(mut self, port: u16) -> Self {
        self.reserved_shares.insert(port);
        self
    }

    pub fn with_preparation_gate(mut self, gate: Arc<ForwardGate>) -> Self {
        self.preparation_gate = Some(gate);
        self
    }
    pub fn with_preparation_cleanup(mut self, gate: Arc<ForwardGate>) -> Self {
        self.preparation_cleanup = Some(gate);
        self
    }

    /// Port `port` of the host is in use there, or free again.
    pub fn set_busy(&self, port: u16, busy: bool) {
        let mut ports = self.busy.lock().expect("busy");
        if busy {
            ports.insert(port);
        } else {
            ports.remove(&port);
        }
    }

    /// The next `count` reverse forwards fail, as if the host were
    /// unreachable.
    pub fn fail_next_reverses(&self, count: usize) {
        self.failing_reverses.store(count, Ordering::SeqCst);
    }

    /// The `ssh` of the reverse forward to the host's `port` exits.
    pub fn end_reverse(&self, port: u16) {
        if let Some(ended) = self.reverses.lock().expect("reverses").get(&port) {
            ended.notify_one();
        }
    }

    pub fn preparing(mut self, prepare: Prepare) -> Self {
        self.prepare = prepare;
        self
    }

    /// The protocol of the server, and so of the daemon it starts.
    pub fn with_protocol(mut self, protocol: u32) -> Self {
        self.protocol = protocol;
        self
    }

    /// The running daemon runs from an installed server of its own version,
    /// which answers the handshake while it is kept.
    pub fn with_daemon_server(mut self) -> Self {
        self.daemon_server = true;
        self
    }

    pub fn runs_a_daemon(&self) -> bool {
        self.daemon.lock().expect("daemon").is_some()
    }

    /// The daemon's own server does not know this client's handshake.
    pub fn with_silent_daemon_server(mut self) -> Self {
        self.daemon_server_silent = true;
        self
    }

    /// The version of the server the handshake runs: another than this
    /// one's when the host has only its own `splitty` in its `PATH`.
    pub fn with_server_version(mut self, version: &'static str) -> Self {
        self.server_version = version;
        self
    }

    /// A daemon of `version` and `protocol` already runs, one whose sessions
    /// end with it.
    pub fn with_daemon(self, version: &str, protocol: u32) -> Self {
        *self.daemon.lock().expect("daemon") = Some(Daemon {
            version: version.to_owned(),
            protocol,
            keeps_sessions: false,
            transport: wire::VERSION,
            legacy: false,
            legacy_migration: None,
        });
        self
    }

    /// A daemon of `version` and `protocol` already runs, one whose sessions
    /// outlive it in keepers.
    pub fn with_keeping_daemon(self, version: &str, protocol: u32) -> Self {
        *self.daemon.lock().expect("daemon") = Some(Daemon {
            version: version.to_owned(),
            protocol,
            keeps_sessions: true,
            transport: wire::VERSION,
            legacy: false,
            legacy_migration: None,
        });
        self
    }

    /// A desktop app is open with the Screen "d1".
    pub fn with_open_desktop(self, instance: &str, protocol: u32) -> Self {
        let desktop = serde_json::json!({"instance":instance,"version":VERSION,
            "protocol":protocol,"transportVersion":wire::VERSION,"pid":5,"startedAt":"1",
            "screens":[{"id":"d1","name":"build","panes":1}]});
        self.desktops.lock().expect("desktops").push(desktop);
        self
    }

    pub fn close_desktops(&self) {
        self.desktops.lock().expect("desktops").clear();
    }

    /// Its daemon has no Screens.
    pub fn without_screens(mut self) -> Self {
        self.has_screens = false;
        self
    }

    /// The daemon that already runs speaks a transport of its own.
    pub fn with_foreign_transport(self) -> Self {
        let mut daemon = self.daemon.lock().expect("daemon");
        daemon.as_mut().expect("a daemon").transport = wire::VERSION + 1;
        drop(daemon);
        self
    }

    pub fn with_legacy_daemon(self, migration: Option<handshake::LegacyMigration>) -> Self {
        *self.daemon.lock().expect("daemon") = Some(Daemon {
            version: "0.1.27".into(),
            protocol: PROTOCOL_VERSION,
            keeps_sessions: true,
            transport: wire::VERSION,
            legacy: true,
            legacy_migration: migration,
        });
        self
    }

    /// `daemon stop` leaves the daemon running, as one that takes longer to
    /// end than the command waits.
    pub fn not_stopping(mut self) -> Self {
        self.stops = false;
        self
    }

    pub fn with_welcome(mut self, welcome: &'static str) -> Self {
        self.welcome = welcome;
        self
    }

    pub fn with_bridge(mut self, script: &'static str) -> Self {
        self.bridge = Some(script);
        self
    }

    /// Every forward's `ssh` fails with status 255 and `stderr`.
    pub fn forwards_failing(mut self, stderr: &'static str) -> Self {
        self.forward_fails = Some(stderr);
        self
    }

    /// Pause one attempt before it binds, for deterministic ordering tests.
    pub fn pause_forward(&self, remote: u16) -> Arc<ForwardGate> {
        let gate = Arc::new(ForwardGate::default());
        self.forward_gates
            .lock()
            .expect("gates")
            .insert(remote, gate.clone());
        gate
    }

    pub fn pause_stop(&self, remote: u16) -> Arc<ForwardGate> {
        let gate = Arc::new(ForwardGate::default());
        self.stop_gates
            .lock()
            .expect("stop gates")
            .insert(remote, gate.clone());
        gate
    }

    /// Counts of (created, still live) listener descriptors for this host's
    /// remote port, including failed setup attempts. This observes owned
    /// sockets, independently of published hub state.
    pub fn forward_listener_counts(&self, remote: u16) -> (usize, usize) {
        self.forward_listeners
            .lock()
            .expect("forward listeners")
            .iter()
            .filter(|witness| witness.remote == remote)
            .fold((0, 0), |(created, live), witness| {
                (
                    created + 1,
                    live + usize::from(witness.alive.strong_count() > 0),
                )
            })
    }

    /// Whether nothing holds `local` for `remote` any more. The forward's own
    /// listeners have to be closed at once; only a copy in a program that a
    /// parallel test starts is waited for.
    pub fn let_go(&self, remote: u16, local: u16) -> bool {
        self.forward_listener_counts(remote).1 == 0 && freed(local)
    }

    /// The next `count` forwards fail, as if the host were unreachable.
    pub fn fail_next_forwards(&self, count: usize) {
        self.failing_forwards.store(count, Ordering::SeqCst);
    }

    /// The `ssh` of the forward of the host's `port` exits, which frees its
    /// local port.
    pub fn end_forward(&self, port: u16) {
        if let Some(ended) = self.forwards.lock().expect("forwards").get(&port) {
            ended.notify_one();
        }
    }

    /// What the hub asked the host, in order: `prepare <target>`,
    /// `handshake`, `stop`, `bridge`, `forward <port> at <local
    /// port>`, `reverse <target> <port> from <local port>`.
    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("asked").clone()
    }

    /// The bridge's process id, once one was started.
    pub fn bridge_pid(&self) -> Option<u32> {
        *self.bridge_pid.lock().expect("bridge pid")
    }

    fn ask(&self, what: String) {
        self.asked.lock().expect("asked").push(what);
    }
}

fn exit_status(code: i32) -> std::process::ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    std::process::ExitStatus::from_raw(code << 8)
}

impl Connector for ScriptedHost {
    fn prepare<'a>(
        &'a self,
        target: &'a SshTarget,
        running: Running,
        on_install: Box<dyn FnOnce(&str) + Send + 'a>,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<Prepared, HubError>> {
        Box::pin(async move {
            self.ask(format!("prepare {}", target.as_str()));
            let kept = (running == Running::Keep && self.daemon_server)
                .then(|| self.daemon.lock().expect("daemon").clone())
                .flatten()
                .map(|daemon| daemon.version)
                .filter(|version| version != VERSION);
            if let Some(version) = kept {
                return Ok(Prepared {
                    server: Server::Installed {
                        path: format!("/home/u/.local/share/splitty/remote/{version}/splitty"),
                        config_dir: None,
                    },
                    probe: Probe {
                        kernel: self.kernel.into(),
                        arch: "x86_64".into(),
                        home: "/home/u".into(),
                        marker: None,
                        daemon: Some(version.clone()),
                    },
                    uploaded: false,
                    had_payload: true,
                    kept: Some(version),
                });
            }
            let arch = match self.prepare {
                Prepare::Installed | Prepare::DaemonFails => "x86_64",
                Prepare::UnsupportedKernel => {
                    return Err(splitty_remote::install::InstallError::UnsupportedKernel {
                        host: target.as_str().into(),
                        kernel: "FreeBSD".into(),
                        allocation: None,
                    }
                    .into())
                }
                Prepare::Checksum => {
                    return Err(splitty_remote::install::InstallError::Checksum {
                        host: target.as_str().into(),
                        allocation: None,
                    }
                    .into())
                }
                Prepare::Installs(arch) => {
                    if running != Running::Find {
                        on_install(arch);
                    }
                    arch
                }
                Prepare::SshFails(stderr) => {
                    let error: SshError =
                        splitty_remote::ssh::classify(target.as_str(), exit_status(255), stderr);
                    return Err(HubError::Install(error.into()));
                }
            };
            if let Some(gate) = &self.preparation_gate {
                gate.entered.notify_one();
                let mut closing = context.closing();
                tokio::select! { biased;
                    _ = async { let _ = closing.wait_for(|closed| *closed).await; } => {
                        if let Some(cleanup) = &self.preparation_cleanup {
                            cleanup.entered.notify_one();
                            cleanup.release.notified().await;
                        }
                        return Err(HubError::NativeBridge(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "setup owner closed")));
                    },
                    _ = gate.release.notified() => {},
                }
            }
            Ok(Prepared {
                server: Server::Installed {
                    path: format!("/home/u/.local/share/splitty/remote/{VERSION}/splitty"),
                    config_dir: None,
                },
                probe: Probe {
                    kernel: self.kernel.into(),
                    arch: arch.into(),
                    home: "/home/u".into(),
                    marker: None,
                    daemon: None,
                },
                uploaded: matches!(self.prepare, Prepare::Installs(_)) && running != Running::Find,
                had_payload: true,
                kept: None,
            })
        })
    }

    fn handshake<'a>(
        &'a self,
        target: &'a SshTarget,
        prepared: &'a Prepared,
        ensure_daemon: bool,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<splitty_transport::budget::Charged<Handshake>, HubError>> {
        Box::pin(async move {
            if context.is_closed() {
                return Err(HubError::NativeBridge(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "setup owner closed",
                )));
            }
            self.ask("handshake".into());
            if matches!(self.prepare, Prepare::DaemonFails)
                || (prepared.kept.is_some() && self.daemon_server_silent)
            {
                return Err(splitty_remote::handshake::HandshakeError::Ssh(
                    splitty_remote::ssh::classify(
                        target.as_str(),
                        exit_status(1),
                        "daemon startup refused",
                    ),
                )
                .into());
            }
            let desktops = self.desktops.lock().expect("desktops").clone();
            if !ensure_daemon && self.daemon.lock().expect("daemon").is_none() {
                let answer = serde_json::json!({
                    "handshake": 2,
                    "server": {"version":"0.1.0","protocol":1,"path":"/p","transportVersions":[1]},
                    "daemon": {"running":false}, "screens": [], "desktops": desktops,
                });
                let answer = serde_json::to_vec(&answer).expect("JSON");
                return Ok(handshake::parse_budgeted(
                    target.as_str(),
                    &answer,
                    &context.budget,
                )?);
            }
            let (daemon, started) = {
                let mut running = self.daemon.lock().expect("daemon");
                let started = running.is_none();
                // A daemon this build starts keeps its sessions.
                let daemon = running.get_or_insert_with(|| Daemon {
                    version: self.server_version.to_owned(),
                    protocol: self.protocol,
                    keeps_sessions: true,
                    transport: wire::VERSION,
                    legacy: false,
                    legacy_migration: None,
                });
                (daemon.clone(), started)
            };
            let screens = match self.has_screens {
                true => serde_json::json!([{"id": "s1", "name": "api", "panes": 3}]),
                false => serde_json::json!([]),
            };
            let answer = serde_json::json!({
                "handshake": 2,
                "server": {"version": prepared.kept.as_deref().unwrap_or(self.server_version), "protocol": self.protocol, "path": "/p", "transportVersions":[1]},
                "daemon": {
                    "running": true, "pid": 4711, "instance": if daemon.legacy { None } else { Some("0123456789abcdef0123456789abcdef") }, "transportVersion": if daemon.legacy { None } else { Some(daemon.transport) }, "version": daemon.version,
                    "legacy": daemon.legacy, "legacyMigration": daemon.legacy_migration,
                    "protocol": daemon.protocol, "startedAt": "1760",
                    "keepsSessions": daemon.keeps_sessions, "started": started,
                },
                "screens": screens,
                "desktops": desktops,
            });
            let answer = serde_json::to_vec(&answer).expect("JSON");
            Ok(handshake::parse_budgeted(
                target.as_str(),
                &answer,
                &context.budget,
            )?)
        })
    }

    fn stop_daemon<'a>(
        &'a self,
        _target: &'a SshTarget,
        _server: &'a Server,
        _daemon: &'a RunningDaemon,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<(), HubError>> {
        Box::pin(async move {
            if context.is_closed() {
                return Err(HubError::NativeBridge(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "setup owner closed",
                )));
            }
            self.ask("stop".to_owned());
            if self.stops {
                *self.daemon.lock().expect("daemon") = None;
            }
            Ok(())
        })
    }

    fn migrate_legacy<'a>(
        &'a self,
        _target: &'a SshTarget,
        _server: &'a Server,
        _daemon: &'a RunningDaemon,
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<(), HubError>> {
        Box::pin(async move {
            if context.is_closed() {
                return Err(HubError::NativeBridge(
                    std::io::ErrorKind::BrokenPipe.into(),
                ));
            }
            self.ask("migrate".into());
            if self.stops {
                *self.daemon.lock().expect("daemon") = None;
            } else {
                return Err(HubError::Stop(SshError::Spawn(
                    std::io::ErrorKind::ConnectionReset.into(),
                )));
            }
            Ok(())
        })
    }

    fn bridge<'a>(
        &'a self,
        target: &'a SshTarget,
        _server: &'a Server,
        daemon: &'a RunningDaemon,
        capacity: (admission::Carrier, admission::Opening),
        context: &'a splitty_transport::queue::Context,
    ) -> BoxFuture<'a, Result<NativeBridge, HubError>> {
        Box::pin(async move {
            self.ask(match target.desktop() {
                Some(_) => format!("bridge {}", target.as_str()),
                None => "bridge".to_owned(),
            });
            let mut command = if let Some(script) = self.bridge {
                let mut command = tokio::process::Command::new("sh");
                command.args(["-c", script]);
                command
            } else {
                let ready = wire::Ready {
                    generation: 1,
                    instance: daemon.instance.clone().unwrap(),
                    mux_protocol: daemon.protocol,
                    purpose: wire::Purpose::Direct,
                    limits: wire::Limits::default(),
                };
                let mut command = tokio::process::Command::new("python3");
                command
                    .args([
                        "-u",
                        "-c",
                        include_str!("../../../splitty-remote/tests/native_bridge.py"),
                    ])
                    .arg(serde_json::to_string(&ready).unwrap())
                    .arg(self.welcome);
                command
            };
            command.kill_on_drop(true);
            let bridge = NativeBridge::spawn_context(
                command,
                capacity,
                negotiation::Expected {
                    instance: daemon.instance.as_deref(),
                    purpose: &wire::Purpose::Direct,
                    mux_protocol: daemon.protocol,
                    preparation: wire::HANDSHAKE_TIMEOUT,
                },
                context.clone(),
                |_| {},
            )
            .await
            .map_err(HubError::NativeBridge)?;
            *self.bridge_pid.lock().expect("bridge pid") = bridge.id();
            Ok(bridge)
        })
    }

    fn forward<'a>(
        &'a self,
        target: &'a SshTarget,
        local: PortReservation,
        remote: u16,
    ) -> BoxFuture<'a, Result<Box<dyn Forwarding>, HubError>> {
        Box::pin(async move {
            let port = local.port();
            self.ask(format!("forward {} {remote} at {port}", target.as_str()));
            let gate = self.forward_gates.lock().expect("gates").remove(&remote);
            if let Some(gate) = gate {
                gate.entered.notify_one();
                gate.release.notified().await;
            }
            // As long as `ssh` takes to log in, so requests can overlap.
            tokio::time::sleep(Duration::from_millis(50)).await;
            let failing = self
                .failing_forwards
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                    count.checked_sub(1)
                })
                .is_ok();
            let stderr = match (self.forward_fails, failing) {
                (Some(stderr), _) => stderr,
                (None, true) => "ssh: connect to host vm port 22: Connection refused",
                (None, false) => "",
            };
            if !stderr.is_empty() {
                let error =
                    splitty_remote::ssh::classify(target.as_str(), exit_status(255), stderr);
                return Err(HubError::Forward(PortTunnelError::Ssh(error)));
            }

            // This in-process fake can inherit the reservation itself. Dropping
            // and rebinding introduced unrelated ephemeral-port races between
            // parallel fixtures; real SSH handoff is covered by process tests.
            let listener = local.into_listener().map_err(HubError::ForwardPort)?;
            listener
                .set_nonblocking(true)
                .map_err(HubError::ForwardPort)?;
            let listener =
                tokio::net::TcpListener::from_std(listener).map_err(HubError::ForwardPort)?;
            let alive = Arc::new(());
            self.forward_listeners
                .lock()
                .expect("forward listeners")
                .push(ListenerWitness {
                    remote,
                    alive: Arc::downgrade(&alive),
                });
            let listener = ObservedListener {
                socket: listener,
                _alive: alive,
            };
            let answer = format!("forwarded {remote}\n");
            let listener = tokio::spawn(listener.serve(answer));
            let ended = Arc::new(Notify::new());
            self.forwards
                .lock()
                .expect("forwards")
                .insert(remote, ended.clone());
            Ok(Box::new(ScriptedForward {
                ended,
                listener,
                remote,
                stop_gates: self.stop_gates.clone(),
            }) as Box<dyn Forwarding>)
        })
    }

    fn reserve_share(
        &self,
        local: u16,
    ) -> BoxFuture<'_, Result<Option<splitty_remote::tunnel::exposure::Share>, HubError>> {
        Box::pin(async move {
            if self.reserved_shares.contains(&local) {
                return Err(HubError::LocalShare {
                    port: local,
                    error: std::io::Error::new(
                        std::io::ErrorKind::AddrInUse,
                        "requested local port is reserved",
                    ),
                });
            }
            Ok(None)
        })
    }

    fn reverse<'a>(
        &'a self,
        target: &'a SshTarget,
        local: u16,
        port: u16,
        _share: Option<&'a splitty_remote::tunnel::exposure::Share>,
    ) -> BoxFuture<'a, Result<Box<dyn Forwarding>, HubError>> {
        Box::pin(self.scripted_reverse(target, local, port))
    }
}

impl ScriptedHost {
    async fn scripted_reverse(
        &self,
        target: &SshTarget,
        local: u16,
        port: u16,
    ) -> Result<Box<dyn Forwarding>, HubError> {
        self.ask(format!("reverse {} {port} from {local}", target.as_str()));
        // As long as `ssh` takes to log in, so requests can overlap.
        tokio::time::sleep(Duration::from_millis(50)).await;
        if self.kernel != "Linux" {
            return Err(HubError::ReverseUnsupported {
                host: target.as_str().to_owned(),
                kernel: self.kernel.to_owned(),
            });
        }
        let failing = self
            .failing_reverses
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                count.checked_sub(1)
            })
            .is_ok();
        if failing {
            let error = splitty_remote::ssh::classify(
                target.as_str(),
                exit_status(255),
                "ssh: connect to host vm port 22: Connection refused",
            );
            return Err(HubError::Reverse(ReverseTunnelError::Ssh(error)));
        }
        if self.busy.lock().expect("busy").contains(&port) {
            return Err(HubError::Reverse(ReverseTunnelError::HostPortConflict {
                port,
                detail: format!("port {port} is already in use on this host (127.0.0.1)"),
            }));
        }
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|error| {
                HubError::Reverse(ReverseTunnelError::HostPortConflict {
                    port,
                    detail: error.to_string(),
                })
            })?;
        let listener = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    if let Ok(mut upstream) =
                        tokio::net::TcpStream::connect(("127.0.0.1", local)).await
                    {
                        let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
                    }
                });
            }
        });
        let ended = Arc::new(Notify::new());
        self.reverses
            .lock()
            .expect("reverses")
            .insert(port, ended.clone());
        Ok(Box::new(ScriptedForward {
            ended,
            listener,
            remote: port,
            stop_gates: Arc::default(),
        }) as Box<dyn Forwarding>)
    }
}

struct ListenerWitness {
    remote: u16,
    alive: Weak<()>,
}

/// Fields drop in declaration order: the descriptor closes before its witness
/// disappears, including when Tokio drops an aborted listener task.
struct ObservedListener {
    socket: tokio::net::TcpListener,
    _alive: Arc<()>,
}

impl ObservedListener {
    async fn serve(self, answer: String) {
        while let Ok((mut stream, _)) = self.socket.accept().await {
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    }
}

/// A forward of a scripted host: the test's listener on its local port.
struct ScriptedForward {
    remote: u16,
    stop_gates: Arc<Mutex<HashMap<u16, Arc<ForwardGate>>>>,
    ended: Arc<Notify>,
    listener: JoinHandle<()>,
}

impl ScriptedForward {
    /// Close the listener and wait until its port is free.
    async fn close(&mut self) {
        self.listener.abort();
        let _ = (&mut self.listener).await;
    }
}

impl Forwarding for ScriptedForward {
    fn ended(&mut self) -> BoxFuture<'_, String> {
        Box::pin(async move {
            self.ended.notified().await;
            self.close().await;
            "ssh exited with exit status: 255".to_owned()
        })
    }

    fn stop(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let gate = self
                .stop_gates
                .lock()
                .expect("stop gates")
                .remove(&self.remote);
            if let Some(gate) = gate {
                gate.entered.notify_one();
                gate.release.notified().await;
            }
            self.close().await;
        })
    }
}

impl Drop for ScriptedForward {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

/// One-shot attempt barrier; no global connector lock spans its wait.
#[derive(Default)]
pub struct ForwardGate {
    entered: Notify,
    release: Notify,
}
impl ForwardGate {
    pub async fn entered(&self) {
        tokio::time::timeout(Duration::from_secs(5), self.entered.notified())
            .await
            .expect("forward operation did not reach its barrier");
    }
    pub fn release(&self) {
        self.release.notify_one();
    }
}

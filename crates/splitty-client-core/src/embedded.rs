//! App ownership of an isolated service, independently of its client streams.
use crate::connection::Client;
use splitty_core::pty::terminal::TerminalFactory;
use splitty_remote::ssh::SshTarget;
use splitty_server::{control, native::client::Connector, service};
use splitty_transport::{admission, budget::Charged, queue, wire};
use std::{io, sync::Arc};
use uuid::Uuid;

/// The embedded service names the app's executable as OpenSSH's askpass
/// program, so that executable is also the helper that hands a question to
/// the service. Call first in `main`: `Some` is the outcome of the helper's
/// run, after which the process ends; `None` is an ordinary start.
pub fn askpass_helper() -> Option<io::Result<()>> {
    (std::env::var_os("SPLITTY_BROWSER_ASKPASS").as_deref() == Some(std::ffi::OsStr::new("1")))
        .then(splitty_remote::askpass::helper)
}

/// What an app without local terminals brings for its service.
pub struct RemoteOnly {
    /// Settings, known hosts and remembered Screens, private to the app.
    pub config_dir: std::path::PathBuf,
    /// How the service's hub reaches hosts.
    pub connector: Box<dyn splitty_server::hub::Connector>,
}
impl std::fmt::Debug for RemoteOnly {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("RemoteOnly").finish_non_exhaustive()
    }
}

/// Starts nothing: every terminal of such a service is one of a host.
struct NoTerminals;
impl TerminalFactory for NoTerminals {
    fn start(
        &self,
        _: &splitty_core::pty::terminal::SessionSpec,
        _: Arc<dyn splitty_core::pty::terminal::Feed>,
    ) -> Result<Box<dyn splitty_core::pty::terminal::Terminal>, splitty_core::pty::PtyError> {
        Err(splitty_core::pty::PtyError::SpawnFailed(
            "this device has no terminals of its own".into(),
        ))
    }
    fn available(&self) -> bool {
        false
    }
}

pub struct EmbeddedService {
    runtime: Option<service::runtime::Runtime>,
    control: Option<control::ControlChannel>,
    connector: Connector,
    /// The private directory of an isolated service, removed after it.
    scratch: Option<std::path::PathBuf>,
}

impl EmbeddedService {
    #[cfg(test)]
    pub(crate) fn from_runtime(runtime: service::runtime::Runtime) -> Self {
        Self {
            runtime: Some(runtime),
            control: None,
            connector: connector(),
            scratch: None,
        }
    }

    /// A service for tests that keeps its settings, metadata and control
    /// socket in a new private directory instead of the user's, and whose
    /// hub never reaches a host. Call inside a Tokio runtime, as `start`.
    #[cfg(any(test, feature = "ui-test-support"))]
    #[doc(hidden)]
    pub fn isolated() -> Self {
        let scratch =
            std::env::temp_dir().join(format!("splitty-test-{}", Uuid::new_v4().simple()));
        let config_dir = scratch.join("config");
        std::fs::create_dir_all(&config_dir).expect("isolated service directory");
        let path = scratch.join("control.sock");
        let runtime = service::runtime::build_in(
            "embedded",
            None,
            Arc::new(splitty_core::pty::terminal::LocalTerminals),
            &path,
            service::runtime::Home {
                config_dir,
                ssh_dir: None,
                connector: Box::new(offline::NoHosts::default()),
            },
        );
        let control = control::spawn_at(runtime.state.clone(), path);
        Self {
            runtime: Some(runtime),
            control: Some(control),
            connector: connector(),
            scratch: Some(scratch),
        }
    }

    /// A separate API stream owned by this service. It never consumes session
    /// frames. Bind returned settings to the workspace's session identity.
    pub async fn local_service_client(
        &self,
        connection_id: Uuid,
        scheme: crate::appearance::ColorScheme,
    ) -> io::Result<crate::local_service::LocalServiceClient> {
        let client = self.api_stream().await?;
        Ok(crate::local_service::LocalServiceClient::new(
            client,
            connection_id,
            scheme,
        ))
    }

    /// Take every opening slot of this service's streams, as the streams a
    /// window opens together at its start do, until the result is dropped.
    #[cfg(test)]
    pub(crate) fn hold_openings(&self) -> Vec<splitty_server::native::client::Pending> {
        std::iter::from_fn(|| self.connector.admit().ok()).collect()
    }

    pub(crate) async fn api_stream(&self) -> io::Result<crate::api_stream::ApiStream> {
        self.api_stream_with_context(self.connector.context()).await
    }

    pub(crate) async fn api_stream_with_context(
        &self,
        context: splitty_transport::queue::Context,
    ) -> io::Result<crate::api_stream::ApiStream> {
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "service closed"))?;
        self.open(runtime, context).await.map(Into::into)
    }

    /// Call inside the Tokio runtime that remains alive until close completes.
    /// No daemon discovery, workspace restoration or network listener is used.
    pub fn start() -> Self {
        let path = control::socket_path()
            .with_file_name(format!("spike-{}.sock", Uuid::new_v4().simple()));
        let runtime = service::runtime::build(
            "embedded",
            None,
            Arc::new(splitty_core::pty::terminal::LocalTerminals),
            &path,
        );
        let control = control::spawn_at(runtime.state.clone(), path);
        Self {
            runtime: Some(runtime),
            control: Some(control),
            connector: connector(),
            scratch: None,
        }
    }

    /// A service for an app without local terminals, which reaches its hosts
    /// with an SSH client of its own. It keeps its files below
    /// `parts.config_dir`, reads no SSH configuration and opens no control
    /// socket, since no program on the device could use one. Call inside the
    /// Tokio runtime, as `start`.
    pub fn remote_only(parts: RemoteOnly) -> Self {
        let runtime = service::runtime::build_in(
            "embedded",
            None,
            Arc::new(NoTerminals),
            &parts.config_dir.join("control.sock"),
            service::runtime::Home {
                config_dir: parts.config_dir,
                ssh_dir: None,
                connector: parts.connector,
            },
        );
        Self {
            runtime: Some(runtime),
            control: None,
            connector: connector(),
            scratch: None,
        }
    }

    /// Whether the service holds Screens of its own.
    pub fn has_terminals(&self) -> bool {
        let runner = |runtime: &service::runtime::Runtime| {
            let client_state = &runtime.state.client_state;
            client_state.effect_runner.has_terminals()
        };
        self.runtime.as_ref().is_none_or(runner)
    }

    pub async fn connect(&self) -> io::Result<Client> {
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "service closed"))?;
        self.open(runtime, self.connector.context())
            .await
            .map(Client::from_service)
    }

    async fn open(
        &self,
        runtime: &service::runtime::Runtime,
        context: queue::Context,
    ) -> io::Result<splitty_server::native::client::Client> {
        admission::retry_opening(&context, || async {
            let pending = self.connector.admit_context(context.clone())?;
            let role = service::catalog::Role::Main;
            self.connector
                .embedded_admitted(runtime.state.clone(), role, pending)
                .await
        })
        .await
    }

    /// Open one explicit host stream through this service's existing hub.
    pub async fn host_stream(
        &self,
        target: SshTarget,
        update: bool,
        context: queue::Context,
        progress: impl FnMut(Charged<wire::Progress>),
    ) -> io::Result<Client> {
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "service closed"))?;
        let progress = tokio::sync::Mutex::new(progress);
        admission::retry_opening(&context, || async {
            // Attempts follow each other, so it is always free.
            let mut progress = progress.lock().await;
            let pending = self.connector.admit_context(context.clone())?;
            let state = runtime.state.clone();
            self.connector
                .host_admitted(state, target.clone(), update, pending, &mut *progress)
                .await
        })
        .await
        .map(Client::from_service)
    }

    /// Close active streams, then await all owned PTYs/jobs. Cancellation of
    /// this wait cannot cancel cleanup or release ownership prematurely.
    pub async fn close(mut self) -> io::Result<()> {
        let runtime = self.runtime.take();
        let control = self.control.take();
        let scratch = self.scratch.take();
        tokio::spawn(async move { shutdown(runtime, control, scratch).await })
            .await
            .map_err(io::Error::other)?
    }
}

/// A service's streams share the process-wide admission and byte budget. The
/// unit tests of this crate run many services concurrently in one process, so
/// there each service gets its own limits and cannot exhaust another test's.
fn connector() -> Connector {
    #[cfg(test)]
    {
        Connector::isolated()
    }
    #[cfg(not(test))]
    {
        Connector::default()
    }
}

async fn shutdown(
    runtime: Option<service::runtime::Runtime>,
    control: Option<control::ControlChannel>,
    scratch: Option<std::path::PathBuf>,
) -> io::Result<()> {
    let result = if let Some(runtime) = runtime {
        runtime.close().await
    } else {
        Ok(())
    };
    if let Some(control) = control {
        control.shutdown();
    }
    if let Some(scratch) = scratch {
        let _ = std::fs::remove_dir_all(scratch);
    }
    result
}

impl Drop for EmbeddedService {
    fn drop(&mut self) {
        if self.runtime.is_none() {
            return;
        }
        let runtime = self.runtime.take();
        let control = self.control.take();
        let scratch = self.scratch.take();
        if let Ok(executor) = tokio::runtime::Handle::try_current() {
            executor.spawn(async move {
                let _ = shutdown(runtime, control, scratch).await;
            });
        } else if let Some(scratch) = scratch {
            let _ = std::fs::remove_dir_all(scratch);
        }
    }
}

#[cfg(any(test, feature = "ui-test-support"))]
pub(crate) mod offline {
    //! A hub connector for isolated test services: every host is unreachable,
    //! or silent, which keeps whoever connects to it waiting until they give up.
    use splitty_remote::{
        bridge::NativeBridge,
        handshake::{Handshake, RunningDaemon},
        install::{Prepared, Server},
        ssh::SshTarget,
        tunnel::{exposure::Share, PortReservation},
    };
    use splitty_server::hub::{Connector, Forwarding, HubError};
    use splitty_transport::{admission, budget::Charged, queue};
    use std::{future::Future, pin::Pin};

    type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

    #[derive(Default)]
    pub(crate) struct NoHosts {
        pub(crate) silent: bool,
    }

    fn unreachable<'a, T: Send + 'a>(target: &SshTarget) -> BoxFuture<'a, Result<T, HubError>> {
        let host = target.as_str().to_owned();
        Box::pin(async move { Err(HubError::NoDaemon { host }) })
    }

    impl Connector for NoHosts {
        fn prepare<'a>(
            &'a self,
            target: &'a SshTarget,
            _: splitty_remote::install::Running,
            _: Box<dyn FnOnce(&str) + Send + 'a>,
            context: &'a queue::Context,
        ) -> BoxFuture<'a, Result<Prepared, HubError>> {
            Box::pin(async move {
                if self.silent {
                    let _ = context.closing().wait_for(|closes| *closes).await;
                }
                unreachable(target).await
            })
        }
        fn handshake<'a>(
            &'a self,
            target: &'a SshTarget,
            _: &'a Prepared,
            _: bool,
            _: &'a queue::Context,
        ) -> BoxFuture<'a, Result<Charged<Handshake>, HubError>> {
            unreachable(target)
        }
        fn stop_daemon<'a>(
            &'a self,
            target: &'a SshTarget,
            _: &'a Server,
            _: &'a RunningDaemon,
            _: &'a queue::Context,
        ) -> BoxFuture<'a, Result<(), HubError>> {
            unreachable(target)
        }
        fn migrate_legacy<'a>(
            &'a self,
            target: &'a SshTarget,
            _: &'a Server,
            _: &'a RunningDaemon,
            _: &'a queue::Context,
        ) -> BoxFuture<'a, Result<(), HubError>> {
            unreachable(target)
        }
        fn bridge<'a>(
            &'a self,
            target: &'a SshTarget,
            _: &'a Server,
            _: &'a RunningDaemon,
            _: (admission::Carrier, admission::Opening),
            _: &'a queue::Context,
        ) -> BoxFuture<'a, Result<NativeBridge, HubError>> {
            unreachable(target)
        }
        fn forward<'a>(
            &'a self,
            target: &'a SshTarget,
            _: PortReservation,
            _: u16,
        ) -> BoxFuture<'a, Result<Box<dyn Forwarding>, HubError>> {
            unreachable(target)
        }
        fn reserve_share(&self, _: u16) -> BoxFuture<'_, Result<Option<Share>, HubError>> {
            Box::pin(async { Ok(None) })
        }
        fn reverse<'a>(
            &'a self,
            target: &'a SshTarget,
            _: u16,
            _: u16,
            _: Option<&'a Share>,
        ) -> BoxFuture<'a, Result<Box<dyn Forwarding>, HubError>> {
            unreachable(target)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{AnnotationDraft, Event, ScreenIds};
    use serde_json::json;
    use splitty_core::protocol::capability;
    use splitty_core::pty::Backend as _;
    use splitty_server::hub;
    use std::time::Duration;

    fn service() -> EmbeddedService {
        let service = EmbeddedService::isolated();
        // An explicit in-memory profile avoids depending on the user's shell
        // startup files. This profile override is memory-only; the production
        // constructor above still loads configuration and may persist migrations.
        *service
            .runtime
            .as_ref()
            .unwrap()
            .state
            .shell_profiles
            .write()
            .unwrap() = serde_json::from_value(json!({"defaultProfileId":"test-sh", "profiles":[{
            "id":"test-sh", "name":"Test shell", "command":"/bin/sh", "args":[],
            "enabled":true, "available":true, "target":"local", "source":"custom"
        }]}))
        .unwrap();
        service
    }

    #[tokio::test]
    async fn streams_that_open_together_take_turns() {
        let service = service();
        let three = || async {
            let open = || service.api_stream();
            tokio::try_join!(open(), open(), open())
        };
        let streams = tokio::try_join!(three(), three(), three(), three()).unwrap();
        drop(streams);
        service.close().await.unwrap();
    }

    /// A connector that knows no host. It keeps the targets it was asked for.
    #[derive(Clone, Default)]
    pub(crate) struct NoHosts(pub Arc<std::sync::Mutex<Vec<String>>>);
    type Answer<'a, T> =
        std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, hub::HubError>> + Send + 'a>>;
    impl hub::Connector for NoHosts {
        fn prepare<'a>(
            &'a self,
            target: &'a SshTarget,
            _: splitty_remote::install::Running,
            _: Box<dyn FnOnce(&str) + Send + 'a>,
            _: &'a queue::Context,
        ) -> Answer<'a, splitty_remote::install::Prepared> {
            self.0.lock().unwrap().push(target.as_str().into());
            let host = target.as_str().into();
            Box::pin(async { Err(hub::HubError::NoDaemon { host }) })
        }
        fn handshake<'a>(
            &'a self,
            _: &'a SshTarget,
            _: &'a splitty_remote::install::Prepared,
            _: bool,
            _: &'a queue::Context,
        ) -> Answer<'a, Charged<splitty_remote::handshake::Handshake>> {
            unreachable!("no host was prepared")
        }
        fn stop_daemon<'a>(
            &'a self,
            _: &'a SshTarget,
            _: &'a splitty_remote::install::Server,
            _: &'a splitty_remote::handshake::RunningDaemon,
            _: &'a queue::Context,
        ) -> Answer<'a, ()> {
            unreachable!("no host was prepared")
        }
        fn migrate_legacy<'a>(
            &'a self,
            _: &'a SshTarget,
            _: &'a splitty_remote::install::Server,
            _: &'a splitty_remote::handshake::RunningDaemon,
            _: &'a queue::Context,
        ) -> Answer<'a, ()> {
            unreachable!("no host was prepared")
        }
        fn bridge<'a>(
            &'a self,
            _: &'a SshTarget,
            _: &'a splitty_remote::install::Server,
            _: &'a splitty_remote::handshake::RunningDaemon,
            _: (
                splitty_transport::admission::Carrier,
                splitty_transport::admission::Opening,
            ),
            _: &'a queue::Context,
        ) -> Answer<'a, splitty_remote::bridge::NativeBridge> {
            unreachable!("no host was prepared")
        }
        fn forward<'a>(
            &'a self,
            _: &'a SshTarget,
            _: splitty_remote::tunnel::PortReservation,
            _: u16,
        ) -> Answer<'a, Box<dyn hub::Forwarding>> {
            unreachable!("nothing is forwarded")
        }
        fn reserve_share(
            &self,
            _: u16,
        ) -> Answer<'_, Option<splitty_remote::tunnel::exposure::Share>> {
            unreachable!("nothing is shared")
        }
        fn reverse<'a>(
            &'a self,
            _: &'a SshTarget,
            _: u16,
            _: u16,
            _: Option<&'a splitty_remote::tunnel::exposure::Share>,
        ) -> Answer<'a, Box<dyn hub::Forwarding>> {
            unreachable!("nothing is shared")
        }
    }

    /// A service without terminals keeps no Screen, whoever asks for one, and
    /// reaches hosts through the connector it was given.
    #[tokio::test]
    async fn a_remote_only_service_has_no_screens_and_uses_its_own_connector() {
        let directory = tempfile::tempdir().unwrap();
        let hosts = NoHosts::default();
        let service = EmbeddedService::remote_only(RemoteOnly {
            config_dir: directory.path().join("config"),
            connector: Box::new(hosts.clone()),
        });
        assert!(!service.has_terminals());
        let mut client = service.connect().await.unwrap();
        kind(&mut client, "mux.welcome").await;
        let ids = client.create_screen("Local").unwrap();
        let refused = kind(&mut client, "mux.op_failed").await;
        let refused = refused.json().unwrap();
        assert_eq!(refused["op"], "create_screen");
        assert_eq!(refused["paneId"], ids.pane_id);
        assert!(refused["error"].as_str().unwrap().contains("no terminals"));
        let state = &service.runtime.as_ref().unwrap().state;
        assert!(state.mux_store.get_workspace_state().screens.is_empty());

        let target = SshTarget::parse("me@host.example").unwrap();
        let opened = service.host_stream(target, false, queue::Context::default(), |_| {});
        let error = opened.await.err().expect("no such host");
        assert!(error.to_string().contains("No Splitty daemon"), "{error}");
        assert_eq!(*hosts.0.lock().unwrap(), ["me@host.example"]);
        assert!(!directory.path().join("config/control.sock").exists());
        service.close().await.unwrap();
    }

    /// The system freezes an app in the background, and all its timers are over
    /// at once when it goes on. In-process: the clock jumps under both ends.
    #[tokio::test]
    async fn an_app_that_was_frozen_keeps_its_service() {
        let directory = tempfile::tempdir().unwrap();
        let service = EmbeddedService::remote_only(RemoteOnly {
            config_dir: directory.path().join("config"),
            connector: Box::new(NoHosts::default()),
        });
        let mut client = service.connect().await.unwrap();
        kind(&mut client, "mux.welcome").await;
        let api = service.api_stream().await.unwrap();

        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(600)).await;
        tokio::time::resume();
        tokio::time::sleep(Duration::from_millis(100)).await;

        assert!(!api.sender().context().is_closed());
        client.create_screen("Local").unwrap();
        kind(&mut client, "mux.op_failed").await;
        service.close().await.unwrap();
    }

    async fn event(client: &mut Client, predicate: impl Fn(&Event) -> bool) -> Event {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let event = client.next_event().await.unwrap().expect("live stream");
                if predicate(&event) {
                    return event;
                }
            }
        })
        .await
        .expect("expected native event")
    }

    async fn kind(client: &mut Client, name: &str) -> Event {
        event(client, |event| {
            event.json().is_some_and(|value| value["type"] == name)
        })
        .await
    }

    async fn screen(client: &mut Client) -> (ScreenIds, String) {
        kind(client, "mux.welcome").await;
        let ids = client.create_screen("Native adapter test").unwrap();
        let spawned = kind(client, "mux.pane_spawned").await;
        let value = spawned.json().unwrap();
        assert_eq!(value["paneId"], ids.pane_id);
        (ids, value["sessionId"].as_str().unwrap().into())
    }

    async fn attach(client: &mut Client, session: &str) {
        client.activity(true).unwrap();
        client.attach(session).unwrap();
        assert_eq!(
            client.input(session, "early").unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(
            client.input_bytes(session, b"\x80").unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        kind(client, "attached").await;
        client.resize(session, 80, 24, true).unwrap();
    }

    async fn output(client: &mut Client, needle: &[u8]) -> Vec<u8> {
        let mut received = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let event = client.next_event().await.unwrap().expect("live stream");
                if let Some(output) = event.output() {
                    assert!(!output.replay);
                    received.extend_from_slice(output.bytes);
                    if received
                        .windows(needle.len())
                        .any(|window| window == needle)
                    {
                        break;
                    }
                }
            }
        })
        .await
        .expect("terminal output");
        received
    }

    /// In-process service behavior; a separate test process isolates the real
    /// constructor's configuration without mutating the test runner's environment.
    #[cfg(unix)]
    #[test]
    fn embedded_managed_jobs_start_and_shutdown_with_the_shared_service() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        if std::env::var_os("SPLITTY_EMBEDDED_TEST_CHILD").is_none() {
            // Keep Unix socket paths below the macOS length limit too.
            let fixture =
                std::path::PathBuf::from("/tmp").join(format!("sp-{}", Uuid::new_v4().simple()));
            std::fs::create_dir_all(&fixture).unwrap();
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args([
                "--exact",
                "embedded::tests::embedded_managed_jobs_start_and_shutdown_with_the_shared_service",
                "--nocapture",
            ]);
            for (key, _) in std::env::vars_os() {
                if key.to_string_lossy().starts_with("SPLITTY_") {
                    child.env_remove(key);
                }
            }
            let result = child
                .env("SPLITTY_EMBEDDED_TEST_CHILD", "1")
                .env("SPLITTY_CONFIG_DIR", &fixture)
                .env("SHELL", "/bin/sh")
                .output()
                .expect("isolated test");
            std::fs::remove_dir_all(fixture).unwrap();
            assert!(
                result.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let config = std::path::PathBuf::from(std::env::var_os("SPLITTY_CONFIG_DIR").unwrap());
            let run = config.join("run");
            std::fs::create_dir_all(run.join("keepers")).unwrap();
            let daemon_socket = run.join("client.sock");
            let keeper_socket = run.join("keepers/independent.sock");
            let daemon = std::os::unix::net::UnixListener::bind(&daemon_socket).unwrap();
            let keeper = std::os::unix::net::UnixListener::bind(&keeper_socket).unwrap();
            use std::os::unix::fs::MetadataExt;
            let daemon_inode = std::fs::symlink_metadata(&daemon_socket).unwrap().ino();
            let keeper_inode = std::fs::symlink_metadata(&keeper_socket).unwrap().ino();
            daemon.set_nonblocking(true).unwrap();
            keeper.set_nonblocking(true).unwrap();
            let discovery = json!({"pid":std::process::id(), "format":2,
                "clientSocket":daemon_socket, "instance":"a".repeat(32), "transportVersion":999,
                "socket":run.join("daemon.sock"), "version":"999.0.0", "protocol":999,
                "keepsSessions":true,"startedAt":"fixture"}).to_string();
            let discovery_path = config.join("daemon.json");
            let token_path = config.join("auth-token");
            let state_path = config.join("state.json");
            let workspace = json!({"screens":{"independent":{
                "id":"independent", "name":"Independent workspace", "revision":1,
                "root":{"type":"slot", "id":"slot", "paneIds":[]},
                "panes":{}, "sessions":{}
            }}, "activeScreenId":"independent", "screenOrder":["independent"]}).to_string();
            std::fs::write(&discovery_path, &discovery).unwrap();
            std::fs::write(&token_path, "independent credential").unwrap();
            std::fs::write(&state_path, &workspace).unwrap();

            let service = EmbeddedService::start();
            let mut client = service.connect().await.unwrap();
            let instance = service.runtime.as_ref().unwrap().state.instance.clone();
            let welcome = kind(&mut client, "mux.welcome").await;
            assert!(welcome.json().unwrap().get("screens").is_none());
            client.request_workspace().unwrap();
            assert_eq!(kind(&mut client, "mux.workspace_snapshot").await.json().unwrap()["screens"], json!([]));
            let ids = client.create_screen("Embedded terminal").unwrap();
            let spawned = kind(&mut client, "mux.pane_spawned").await;
            let session = spawned.json().unwrap()["sessionId"].as_str().unwrap();
            assert_eq!(spawned.json().unwrap()["paneId"], ids.pane_id);
            let terminal = service.runtime.as_ref().unwrap().pty.get(session).unwrap();
            let mut api = service.api_stream().await.unwrap();
            let reply = api.request(serde_json::from_value(json!("job.launch")).unwrap(), json!({"body":{
                "requestId":Uuid::new_v4().to_string(), "cwd":config,
                "argv":["/bin/sh", "-c", "echo $$ > job.pid; read line"],
                "placement":{"kind":"screen"}
            }}).as_object().unwrap().clone()).await.unwrap();
            assert_eq!(reply.status, 201, "{}", reply.body);
            let job: serde_json::Value = serde_json::from_str(&reply.body).unwrap();
            assert_eq!(job["state"], "running");
            let pid_file = config.join("job.pid");
            let pid = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let Ok(text) = std::fs::read_to_string(&pid_file) {
                        if let Ok(pid) = text.trim().parse::<u32>() {
                            break pid;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }).await.unwrap();
            let alive = || std::process::Command::new("/bin/kill")
                .args(["-0", &pid.to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status().unwrap().success();
            assert!(alive());
            assert!(!*terminal.done().borrow());
            api.finish().await.unwrap();
            client.finish().await.unwrap();
            service.close().await.unwrap();
            assert!(!alive(), "service close awaits its managed job");
            assert!(*terminal.done().borrow(), "service close awaits its terminal");

            assert_eq!(std::fs::read_to_string(&discovery_path).unwrap(), discovery);
            assert_eq!(std::fs::read_to_string(&state_path).unwrap(), workspace);

            // Fresh, corrupt, stale and absent discovery all start empty, and
            // none adopts the persisted workspace or contacts either sentinel.
            for discovery_contents in [Some(discovery.as_str()), Some("not valid JSON"), Some(
                r#"{"pid":4294967295,"port":1,"version":"old","protocol":1,"socket":"unused","startedAt":"fixture"}"#
            ), None] {
                if let Some(contents) = discovery_contents {
                    std::fs::write(&discovery_path, contents).unwrap();
                } else {
                    std::fs::remove_file(&discovery_path).unwrap();
                }
                let next = EmbeddedService::start();
                let mut client = next.connect().await.unwrap();
                assert_ne!(next.runtime.as_ref().unwrap().state.instance, instance);
                kind(&mut client, "mux.welcome").await;
                client.request_workspace().unwrap();
                assert_eq!(kind(&mut client, "mux.workspace_snapshot").await.json().unwrap()["screens"], json!([]));
                let mut api = next.api_stream().await.unwrap();
                let jobs = api.request(serde_json::from_value(json!("job.list")).unwrap(), Default::default()).await.unwrap();
                assert_eq!(serde_json::from_str::<serde_json::Value>(&jobs.body).unwrap()["jobs"], json!([]));
                api.finish().await.unwrap();
                client.finish().await.unwrap();
                next.close().await.unwrap();
                assert_eq!(std::fs::read_to_string(&discovery_path).ok().as_deref(), discovery_contents);
                assert_eq!(std::fs::read_to_string(&state_path).unwrap(), workspace);
                assert_eq!(std::fs::read_to_string(&token_path).unwrap(), "independent credential");
                assert_eq!(std::fs::symlink_metadata(&daemon_socket).unwrap().ino(), daemon_inode);
                assert_eq!(std::fs::symlink_metadata(&keeper_socket).unwrap().ino(), keeper_inode);
                assert_eq!(daemon.accept().unwrap_err().kind(), io::ErrorKind::WouldBlock);
                assert_eq!(keeper.accept().unwrap_err().kind(), io::ErrorKind::WouldBlock);
            }
        });
    }

    /// Real PTYs through the real native service, within this process: the
    /// required evidence is session behavior and ownership, not binary startup.
    #[tokio::test]
    async fn real_service_input_resize_reconnect_documents_and_independent_cleanup() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let other_service = service();
        let service = service();
        let mut client = service.connect().await.unwrap();
        let mut other = other_service.connect().await.unwrap();
        let (ids, session) = screen(&mut client).await;
        let (_, other_session) = screen(&mut other).await;
        let pty = service.runtime.as_ref().unwrap().pty.get(&session).unwrap();
        let other_pty = other_service
            .runtime
            .as_ref()
            .unwrap()
            .pty
            .get(&other_session)
            .unwrap();
        let pid = pty.shell_pid();
        assert!(pid.is_some());
        attach(&mut client, &session).await;
        client
            .input(&session, "printf 'CORE_'; printf 'MARKER\\n'\n")
            .unwrap();
        output(&mut client, b"CORE_MARKER").await;
        // The raw reader makes corruption by UTF-8 conversion observable. A
        // whole bracketed paste follows the binary report on the same stream.
        client.input(&session, "stty raw -echo; printf 'RAW_'; printf READY; dd bs=1 count=19 2>/dev/null | od -An -tx1; stty sane; printf 'RAW_DONE\\n'\n").unwrap();
        output(&mut client, b"RAW_READY").await;
        client.input_bytes(&session, b"\x00\x80\xff\x1b").unwrap();
        client
            .input_bytes(&session, b"\x1b[200~abc\x1b[201~")
            .unwrap();
        let raw = output(&mut client, b"RAW_DONE").await;
        let raw = std::str::from_utf8(&raw)
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            raw.contains("00 80 ff 1b 1b 5b 32 30 30 7e 61 62 63 1b 5b 32 30 31 7e"),
            "{raw:?}"
        );
        // A welcome without the extension must revoke it, including after
        // this connection has previously used binary input successfully.
        let mut legacy = splitty_core::protocol::ServerEvent::mux_welcome(false);
        if let splitty_core::protocol::ServerEvent::MuxWelcome { capabilities, .. } = &mut legacy {
            capabilities.retain(|offered| offered != capability::TERMINAL_INPUT_BYTES);
        }
        service
            .runtime
            .as_ref()
            .unwrap()
            .state
            .client_state
            .broadcast_events(&[legacy], None);
        kind(&mut client, "mux.welcome").await;
        assert_eq!(
            client.input_bytes(&session, b"\x80").unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        client
            .input_bytes(&session, b"printf 'LEGACY_'; printf 'TEXT_OK\\n'\n")
            .unwrap();
        output(&mut client, b"LEGACY_TEXT_OK").await;
        client.resize(&session, 111, 37, false).unwrap();
        event(&mut client, |event| {
            event.json().is_some_and(|value| {
                value["type"] == "size" && value["cols"] == 111 && value["rows"] == 37
            })
        })
        .await;
        client.input(&session, "stty size\n").unwrap();
        output(&mut client, b"37 111").await;

        let text = "# Native document\n\nGrüße 世界 — selected passage.\n";
        let pane = client
            .open_markdown(&ids.screen_id, &ids.pane_id, text, "Native probe")
            .unwrap();
        event(&mut client, |event| {
            event.json().is_some_and(|value| {
                value["type"] == "mux.screen_snapshot"
                    && value["screen"]["panes"][&pane]["viewer"].is_object()
            })
        })
        .await;
        let mut read = client.read_document(&pane).unwrap();
        let document = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let event = client.next_event().await.unwrap().unwrap();
                if let Some(document) = read.accept(&client, &event).unwrap() {
                    break document;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(document.bytes(), text.as_bytes());
        assert_eq!(document.connection_id, client.connection_id());
        let annotation = client
            .put_annotation(
                &ids.screen_id,
                &pane,
                AnnotationDraft {
                    quote: "Grüße 世界".into(),
                    prefix: "\n\n".into(),
                    suffix: " — selected passage.".into(),
                    start_line: 3,
                    end_line: 3,
                    body: "Unicode survives the native path".into(),
                },
            )
            .unwrap();
        event(&mut client, |event| {
            event.json().is_some_and(|value| {
                value["type"] == "mux.screen_snapshot"
                    && value["screen"]["panes"][&pane]["viewer"]["annotations"][0]["id"]
                        == annotation
            })
        })
        .await;

        let first_connection = client.connection_id();
        client.finish().await.unwrap();
        assert!(
            !*pty.done().borrow(),
            "stream closure must leave the session running"
        );
        let mut reconnected = service.connect().await.unwrap();
        assert_ne!(first_connection, reconnected.connection_id());
        let welcome = kind(&mut reconnected, "mux.welcome").await;
        assert!(
            read.accept(&reconnected, &welcome).is_err(),
            "pending reads cannot cross connection identities"
        );
        reconnected.resync(&ids.screen_id).unwrap();
        let snapshot = kind(&mut reconnected, "mux.screen_snapshot").await;
        let snapshot = snapshot.json().unwrap();
        assert_eq!(
            snapshot["screen"]["panes"][&ids.pane_id]["sessionId"],
            session
        );
        assert_eq!(
            snapshot["screen"]["panes"][&pane]["viewer"]["annotations"][0]["number"],
            1
        );
        assert_eq!(
            snapshot["screen"]["panes"][&pane]["viewer"]["annotations"][0]["target"]["quote"],
            "Grüße 世界"
        );
        assert_eq!(service.runtime.as_ref().unwrap().pty.sessions().len(), 1);
        assert_eq!(pty.shell_pid(), pid, "reconnect never respawns a process");
        reconnected.attach(&session).unwrap();
        let mut replayed = Vec::new();
        loop {
            let event = reconnected.next_event().await.unwrap().unwrap();
            if let Some(output) = event.output() {
                assert!(output.replay);
                replayed.extend_from_slice(output.bytes);
            }
            if event
                .json()
                .is_some_and(|value| value["type"] == "attached")
            {
                break;
            }
        }
        assert!(replayed
            .windows(b"CORE_MARKER".len())
            .any(|bytes| bytes == b"CORE_MARKER"));
        reconnected
            .input(&session, "printf 'AFTER_'; printf 'RECONNECT\\n'\n")
            .unwrap();
        output(&mut reconnected, b"AFTER_RECONNECT").await;
        drop((document, read));
        reconnected.finish().await.unwrap();
        service.close().await.unwrap();
        assert!(
            *pty.done().borrow(),
            "owned service close awaits terminal exit"
        );
        assert!(
            !*other_pty.done().borrow(),
            "another service remains independent"
        );
        other.finish().await.unwrap();
        other_service.close().await.unwrap();
        assert!(*other_pty.done().borrow());
    }

    #[tokio::test]
    async fn workspace_catalog_uses_the_ordered_native_stream_around_live_session_output() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let service = service();
        let mut client = service.connect().await.unwrap();
        let welcome = kind(&mut client, "mux.welcome").await;
        assert!(welcome.json().unwrap()["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|offered| offered == capability::WORKSPACE_CATALOG));

        client.request_workspace().unwrap();
        let empty = kind(&mut client, "mux.workspace_snapshot").await;
        assert_eq!(empty.json().unwrap()["screens"], json!([]));
        assert!(empty.json().unwrap()["activeScreenId"].is_null());

        let ids = ScreenIds::new();
        client.create_screen_with_ids(&ids, "First").unwrap();
        client.request_workspace().unwrap();
        let spawned = kind(&mut client, "mux.pane_spawned").await;
        assert_eq!(spawned.json().unwrap()["paneId"], ids.pane_id);
        let session = spawned.json().unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_owned();
        let created = kind(&mut client, "mux.workspace_snapshot").await;
        assert_eq!(
            created.json().unwrap()["screens"],
            json!([{"id":ids.screen_id,"name":"First"}])
        );
        assert_eq!(created.json().unwrap()["activeScreenId"], ids.screen_id);

        attach(&mut client, &session).await;
        client
            .input(&session, "printf 'CATALOG_BEFORE_OK\\n'\n")
            .unwrap();
        output(&mut client, b"CATALOG_BEFORE_OK").await;
        client.rename_screen(&ids.screen_id, "Renamed").unwrap();
        client.request_workspace().unwrap();
        let renamed = kind(&mut client, "mux.workspace_snapshot").await;
        assert_eq!(renamed.json().unwrap()["screens"][0]["name"], "Renamed");
        client
            .input(&session, "printf 'CATALOG_AFTER_OK\\n'\n")
            .unwrap();
        output(&mut client, b"CATALOG_AFTER_OK").await;

        client.close_screen(&ids.screen_id).unwrap();
        client.request_workspace().unwrap();
        let closed = kind(&mut client, "mux.workspace_snapshot").await;
        assert_eq!(closed.json().unwrap()["screens"], json!([]));
        assert!(closed.json().unwrap()["activeScreenId"].is_null());
        // Two actual clients submit default creations without sharing a name
        // reservation. The server's application order assigns unique gaps.
        let named = ScreenIds::new();
        client.create_screen_with_ids(&named, "Screen 2").unwrap();
        client.request_workspace().unwrap();
        kind(&mut client, "mux.workspace_snapshot").await;
        let mut other = service.connect().await.unwrap();
        kind(&mut other, "mux.welcome").await;
        let first = ScreenIds::new();
        let second = ScreenIds::new();
        client.create_default_screen_with_ids(&first).unwrap();
        other.create_default_screen_with_ids(&second).unwrap();
        let names = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                other.request_workspace().unwrap();
                let event = kind(&mut other, "mux.workspace_snapshot").await;
                let entries = event.json().unwrap()["screens"].as_array().unwrap();
                if entries.len() == 3 {
                    assert_eq!(
                        entries
                            .iter()
                            .find(|entry| entry["id"] == named.screen_id)
                            .unwrap()["name"],
                        "Screen 2"
                    );
                    break entries
                        .iter()
                        .filter(|entry| {
                            entry["id"] == first.screen_id || entry["id"] == second.screen_id
                        })
                        .map(|entry| entry["name"].as_str().unwrap().to_owned())
                        .collect::<std::collections::BTreeSet<_>>();
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(
            names,
            ["Screen 1".into(), "Screen 3".into()].into_iter().collect()
        );
        other.finish().await.unwrap();
        client.finish().await.unwrap();
        service.close().await.unwrap();
    }

    #[tokio::test]
    async fn retained_events_and_pending_reads_share_the_native_budget() {
        let service = service();
        let mut client = service.connect().await.unwrap();
        let budget = client.sender().context().budget;
        let welcome = kind(&mut client, "mux.welcome").await;
        assert_eq!(welcome.connection_id, client.connection_id());
        let held = budget.used();
        assert!(held > 0);
        // Saturation is explicit and does not allocate a pending read or DOM.
        let available = splitty_transport::wire::CONNECTION_BYTES
            - splitty_transport::wire::CONNECTION_CONTROL_BYTES
            - budget.data.used();
        let saturation = budget.reserve(available, false).unwrap();
        assert!(client.read_document("a-pane").is_err());
        assert!(client.create_screen("cannot allocate").is_err());
        drop(saturation);
        drop(welcome);
        client.finish().await.unwrap();
        service.close().await.unwrap();
        assert_eq!(budget.used(), 0);
    }
}

//! Concrete app-owned local backends. The workspace algorithm is platform-neutral;
//! only creation and final ownership cleanup differ.
use crate::{api_stream::ApiStream, connection::Client};
use splitty_remote::owner::Owner;
use splitty_remote::ssh::SshTarget;
use splitty_transport::{budget::Charged, queue, wire};
use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use uuid::Uuid;

/// How often a backend in WSL is started before its silence is an error.
const WSL_STARTS: usize = 8;

/// Ordinary startup reuses an available private desktop. Test workspaces
/// always start fresh and explicit recovery requires an exact instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopHandoff {
    Open,
    Start,
    Resume(Uuid),
}

impl DesktopHandoff {
    pub fn resume(instance: &str) -> io::Result<Self> {
        Uuid::parse_str(instance)
            .ok()
            .filter(|id| id.simple().to_string() == instance)
            .map(Self::Resume)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--resume-desktop requires an instance ID of 32 lowercase hexadecimal digits",
                )
            })
    }

    fn arguments(self) -> Vec<String> {
        match self {
            Self::Open => vec!["desktop-handoff".into(), "open".into()],
            Self::Start => vec!["desktop-handoff".into(), "start".into()],
            Self::Resume(id) => vec![
                "desktop-handoff".into(),
                "resume".into(),
                id.simple().to_string(),
            ],
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn command(self, executable: &std::path::Path) -> tokio::process::Command {
        // Both native packages put the CLI beside the resolved application.
        // Never search PATH for the process receiving the owner connection.
        let mut command = tokio::process::Command::new(executable.with_file_name("splitty"));
        command.args(self.arguments());
        command
    }
}

/// Startup target of the Windows workspace. Paths are Linux paths in this
/// distro, never host paths or shell fragments. Without a configuration
/// directory the backend keeps the distribution's default one.
#[derive(Clone, Debug)]
pub struct WslLaunch {
    distro: String,
    backend: String,
    config_dir: Option<String>,
    handoff: Option<DesktopHandoff>,
}
impl WslLaunch {
    pub fn new(distro: String, backend: String, config_dir: Option<String>) -> io::Result<Self> {
        if distro.is_empty()
            || distro.len() > 256
            || distro.chars().any(char::is_control)
            || std::iter::once(&backend).chain(&config_dir).any(|path| {
                path.len() > 4096
                    || !path.starts_with('/')
                    || path.len() == 1
                    || path.chars().any(char::is_control)
            })
        {
            return Err(io::Error::new(io::ErrorKind::InvalidInput,
                "WSL startup requires a nonempty distribution and absolute Linux backend/configuration paths"));
        }
        Ok(Self {
            distro,
            backend,
            config_dir,
            handoff: None,
        })
    }
    pub fn with_handoff(mut self, handoff: Option<DesktopHandoff>) -> Self {
        self.handoff = handoff;
        self
    }
    pub fn distro(&self) -> &str {
        &self.distro
    }
    /// The backend asks its SSH questions through its own connection, so it
    /// needs no askpass program from Windows.
    fn prefix(&self) -> Vec<String> {
        let mut arguments = vec![
            "-d".into(),
            self.distro.clone(),
            "--exec".into(),
            "env".into(),
        ];
        if let Some(config_dir) = &self.config_dir {
            arguments.push(format!("SPLITTY_CONFIG_DIR={config_dir}"));
        }
        arguments.push(self.backend.clone());
        arguments
    }
    fn command(args: Vec<String>) -> std::process::Command {
        let mut command = std::process::Command::new("wsl.exe");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        command.args(args);
        command
    }
    /// Run the local agent adapter in the same distribution as the PTYs.
    /// This pipe never owns or resumes a desktop.
    pub fn agent_command(&self) -> std::process::Command {
        let mut args = self.prefix();
        args.push("desktop-agents".into());
        Self::command(args)
    }
    fn arguments(&self) -> Vec<String> {
        let mut arguments = self.prefix();
        if let Some(handoff) = self.handoff {
            arguments.extend(handoff.arguments());
        } else {
            arguments.extend(
                [
                    "desktop-backend",
                    "--transport",
                    "native-v1",
                    "--backend",
                    "embedded",
                    "--owner",
                ]
                .map(String::from),
            );
        }
        arguments
    }
}

#[derive(Debug, Default)]
pub enum LocalBackend {
    /// Existing Unix default. Windows must supply WSL explicitly.
    #[default]
    Embedded,
    /// Starts the sibling CLI on Unix. On Windows startup first resolves
    /// this into a WSL launch in the selected distribution.
    Handoff(DesktopHandoff),
    Wsl(WslLaunch),
    /// A WSL target still being prepared on its own thread.
    Preparing(WslPreparation),
    /// The embedded service of an app without local terminals.
    #[cfg(not(target_os = "windows"))]
    RemoteOnly(crate::embedded::RemoteOnly),
}

impl LocalBackend {
    pub fn handoff(&self) -> Option<DesktopHandoff> {
        match self {
            Self::Handoff(request) => Some(*request),
            Self::Wsl(launch) => launch.handoff,
            Self::Embedded | Self::Preparing(_) => None,
            #[cfg(not(target_os = "windows"))]
            Self::RemoteOnly(_) => None,
        }
    }
}

/// A phase of a window's start before its workspace is ready, in their order.
/// The WSL phases occur only on Windows without an explicit target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartupPhase {
    /// Listing the WSL distributions to choose one.
    FindingDistribution,
    /// Starting the named distribution (WSL boots first when it is not
    /// running) and checking that it can run the backend.
    StartingDistribution(String),
    /// Installing the backend that ships with the app into the distribution.
    InstallingBackend(String),
    /// Starting the local backend, in the named WSL distribution if any.
    StartingBackend(Option<String>),
    /// Opening the workspace's connection to the started backend.
    Connecting,
}

enum PreparationEvent {
    Phase(StartupPhase),
    Done(Result<WslLaunch, String>),
}

/// What a running preparation reports and reads.
pub struct PreparationProgress {
    events: tokio::sync::mpsc::UnboundedSender<PreparationEvent>,
    stop: Arc<AtomicBool>,
}
impl PreparationProgress {
    /// Reports the phase the preparation enters.
    pub fn phase(&self, phase: StartupPhase) {
        let _ = self.events.send(PreparationEvent::Phase(phase));
    }
    /// Set once nobody waits any more: the preparation ends its child
    /// processes and returns.
    pub fn stop(&self) -> &AtomicBool {
        &self.stop
    }
}

/// The WSL launch target, prepared on a thread of its own. It is started
/// before the window opens, so WSL boots while the window is created; its
/// phases reach the window through the workspace worker.
pub struct WslPreparation {
    events: tokio::sync::mpsc::UnboundedReceiver<PreparationEvent>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl std::fmt::Debug for WslPreparation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WslPreparation")
            .finish_non_exhaustive()
    }
}

/// One step of a preparation as the worker sees it.
#[derive(Debug)]
pub(crate) enum Prepared {
    Phase(StartupPhase),
    Ready(WslLaunch),
}

impl WslPreparation {
    /// Runs `prepare` on a new thread. It may block on `wsl.exe` and on
    /// dialogs; it reports its phases and watches the stop flag.
    pub fn spawn(
        prepare: impl FnOnce(&PreparationProgress) -> Result<WslLaunch, String> + Send + 'static,
    ) -> io::Result<Self> {
        let (sender, events) = tokio::sync::mpsc::unbounded_channel();
        let stop = Arc::new(AtomicBool::new(false));
        let progress = PreparationProgress {
            events: sender,
            stop: stop.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("splitty-wsl-preparation".into())
            .spawn(move || {
                let result = prepare(&progress);
                let _ = progress.events.send(PreparationEvent::Done(result));
            })?;
        Ok(Self {
            events,
            stop,
            thread: Some(thread),
        })
    }

    /// The next phase or the prepared target. A failed preparation returns
    /// its message as the error. `stop` ends the preparation and waits for
    /// its thread, so no child process of it outlives the worker.
    pub(crate) async fn next(&mut self, stop: &AtomicBool) -> io::Result<Prepared> {
        loop {
            if stop.load(Ordering::Acquire) {
                self.stop.store(true, Ordering::Release);
                self.join().await;
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "workspace startup cancelled",
                ));
            }
            tokio::select! {
                event = self.events.recv() => {
                    return match event {
                        Some(PreparationEvent::Phase(phase)) => Ok(Prepared::Phase(phase)),
                        Some(PreparationEvent::Done(result)) => {
                            self.join().await;
                            result.map(Prepared::Ready).map_err(io::Error::other)
                        }
                        None => {
                            self.join().await;
                            Err(io::Error::other("The WSL preparation ended without a result"))
                        }
                    };
                }
                _ = tokio::time::sleep(Duration::from_millis(16)) => {}
            }
        }
    }

    /// Ends the preparation and waits for its thread.
    pub(crate) async fn cancel(mut self) {
        self.stop.store(true, Ordering::Release);
        self.join().await;
    }

    async fn join(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
    }
}
impl Drop for WslPreparation {
    fn drop(&mut self) {
        // Not joined here: a drop may happen on the UI thread.
        self.stop.store(true, Ordering::Release);
    }
}

pub(crate) enum OwnedService {
    #[cfg(not(target_os = "windows"))]
    Embedded(crate::EmbeddedService),
    Owned {
        owner: Arc<Owner>,
        handoff: bool,
    },
}
#[cfg(not(target_os = "windows"))]
impl From<crate::EmbeddedService> for OwnedService {
    fn from(service: crate::EmbeddedService) -> Self {
        Self::Embedded(service)
    }
}
impl OwnedService {
    /// An owner-backed workspace supports per-Screen retention. This is
    /// independent of the hub's remembered remote Screens.
    pub fn is_handoff(&self) -> bool {
        matches!(self, Self::Owned { handoff: true, .. })
    }

    /// Whether a workspace that is empty at first gets a local Screen.
    pub fn has_terminals(&self) -> bool {
        match self {
            #[cfg(not(target_os = "windows"))]
            Self::Embedded(service) => service.has_terminals(),
            Self::Owned { .. } => true,
        }
    }

    pub async fn start(backend: LocalBackend, stop: &AtomicBool) -> io::Result<Self> {
        match backend {
            LocalBackend::Preparing(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the WSL target is still being prepared",
            )),
            #[cfg(not(target_os = "windows"))]
            LocalBackend::Embedded => Ok(crate::EmbeddedService::start().into()),
            #[cfg(not(target_os = "windows"))]
            LocalBackend::RemoteOnly(parts) => {
                Ok(crate::EmbeddedService::remote_only(parts).into())
            }
            #[cfg(not(target_os = "windows"))]
            LocalBackend::Handoff(request) => {
                let command = request.command(&std::env::current_exe()?);
                Self::start_owner(command, true, stop).await
            }
            #[cfg(target_os = "windows")]
            LocalBackend::Embedded | LocalBackend::Handoff(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Windows workspace requires a WSL backend",
            )),
            LocalBackend::Wsl(launch) => {
                let command = || WslLaunch::command(launch.arguments()).into();
                Self::start_silent_owner(command, launch.handoff.is_some(), stop).await
            }
        }
    }
    /// A start through WSL can stay without any answer: its way into Linux
    /// needs a large piece of memory there, and where none is free at that
    /// moment nobody hears of it. Another start gets through, a longer wait
    /// does not.
    async fn start_silent_owner(
        command: impl Fn() -> tokio::process::Command,
        handoff: bool,
        stop: &AtomicBool,
    ) -> io::Result<Self> {
        for _ in 1..WSL_STARTS {
            match Self::start_owner(command(), handoff, stop).await {
                Err(error) if error.kind() == io::ErrorKind::TimedOut => {}
                started => return started,
            }
        }
        Self::start_owner(command(), handoff, stop).await
    }
    async fn start_owner(
        command: tokio::process::Command,
        handoff: bool,
        stop: &AtomicBool,
    ) -> io::Result<Self> {
        let context = queue::Context::default();
        if stop.load(Ordering::Acquire) {
            context.close();
        }
        let opening = Owner::spawn_context(
            command,
            splitty_core::protocol::PROTOCOL_VERSION,
            context.clone(),
        );
        tokio::pin!(opening);
        // Closing the preparation context wakes the existing bridge machinery;
        // retain and await the opening future so child reaping cannot be abandoned.
        loop {
            tokio::select! {
                result = &mut opening => {
                    let owner = result?;
                    if stop.load(Ordering::Acquire) {
                        owner.close_result().await?;
                        return Err(io::Error::new(io::ErrorKind::Interrupted, "workspace startup cancelled"));
                    }
                    return Ok(Self::Owned { owner, handoff });
                }
                _ = tokio::time::sleep(Duration::from_millis(16)) => {
                    if stop.load(Ordering::Acquire) { context.close(); }
                }
            }
        }
    }
    pub async fn connect(&self) -> io::Result<Client> {
        match self {
            #[cfg(not(target_os = "windows"))]
            Self::Embedded(service) => service.connect().await,
            Self::Owned { owner, .. } => owner
                .open_context(None, false, queue::Context::default().watched(), |_| {})
                .await
                .map(Client::from_owned),
        }
    }
    /// A service that stands still is waited for, but not once the app ends.
    pub async fn first_client(&self, stop: &AtomicBool) -> io::Result<Client> {
        let stopped = async {
            while !stop.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(16)).await;
            }
        };
        tokio::select! { biased;
            client = self.connect() => client,
            _ = stopped => Err(io::ErrorKind::Interrupted.into()),
        }
    }
    pub async fn host_stream(
        &self,
        target: SshTarget,
        update: bool,
        context: queue::Context,
        progress: impl FnMut(Charged<wire::Progress>),
    ) -> io::Result<Client> {
        match self {
            #[cfg(not(target_os = "windows"))]
            Self::Embedded(service) => service.host_stream(target, update, context, progress).await,
            Self::Owned { owner, .. } => owner
                .open_context(Some(target), update, context, progress)
                .await
                .map(Client::from_owned),
        }
    }
    pub(crate) async fn api_stream(&self) -> io::Result<ApiStream> {
        self.api_stream_with_context(queue::Context::default())
            .await
    }
    pub(crate) async fn api_stream_with_context(
        &self,
        context: queue::Context,
    ) -> io::Result<ApiStream> {
        match self {
            #[cfg(not(target_os = "windows"))]
            Self::Embedded(service) => service.api_stream_with_context(context).await,
            Self::Owned { owner, .. } => owner
                .open_context(None, false, context, |_| {})
                .await
                .map(ApiStream::from),
        }
    }
    /// The app ends, so a service that stands still is no longer waited for.
    pub fn end_soon(&self) {
        if let Self::Owned { owner, .. } = self {
            owner.end_soon();
        }
    }
    /// The app quits, and what the user does not keep ends.
    pub async fn quit(self) -> io::Result<()> {
        match self {
            #[cfg(not(target_os = "windows"))]
            Self::Embedded(service) => service.close().await,
            Self::Owned { owner, .. } => owner.quit().await,
        }
    }
    /// Only the connection ends. A helper that is still there waits for
    /// another app, with all it has.
    pub async fn close(self) -> io::Result<()> {
        match self {
            #[cfg(not(target_os = "windows"))]
            Self::Embedded(service) => service.close().await,
            Self::Owned { owner, .. } => owner.close_result().await,
        }
    }
}

#[cfg(all(test, unix))]
impl OwnedService {
    /// Whose helper is a script. That writes to `heard` which closing frames
    /// have come before the end of its input.
    pub(crate) async fn with_last_words(heard: &std::path::Path) -> Self {
        let ready = wire::Ready {
            generation: 1,
            instance: "a".repeat(32),
            mux_protocol: splitty_core::protocol::PROTOCOL_VERSION,
            purpose: wire::Purpose::Owner,
            limits: wire::Limits::default(),
        };
        let script = include_str!("../../splitty-remote/tests/native_bridge.py");
        let mut command = tokio::process::Command::new("python3");
        command
            .args(["-u", "-c", script])
            .arg(serde_json::to_string(&ready).unwrap())
            .arg("__LAST_WORDS__")
            .arg(heard);
        let stop = AtomicBool::new(false);
        Self::start_owner(command, true, &stop).await.unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const INSTANCE: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    #[cfg(not(target_os = "windows"))]
    fn handoff_uses_only_the_packaged_cli_beside_the_app() {
        let application = std::path::Path::new("/test package/bin/splitty-gpui");
        for (request, expected) in [
            (DesktopHandoff::Open, vec!["desktop-handoff", "open"]),
            (DesktopHandoff::Start, vec!["desktop-handoff", "start"]),
            (
                DesktopHandoff::resume(INSTANCE).unwrap(),
                vec!["desktop-handoff", "resume", INSTANCE],
            ),
        ] {
            let command = request.command(application);
            assert_eq!(command.as_std().get_program(), "/test package/bin/splitty");
            assert_eq!(command.as_std().get_args().collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn handoff_preserves_selected_and_explicit_wsl_launch_targets() {
        let selected = sample_launch().with_handoff(Some(DesktopHandoff::Open));
        assert_eq!(
            selected.arguments(),
            [
                "-d",
                "Ubuntu",
                "--exec",
                "env",
                "/home/a/splitty",
                "desktop-handoff",
                "open",
            ]
        );
        let explicit = WslLaunch::new(
            "Test Linux".into(),
            "/opt/cli $x/splitty".into(),
            Some("/tmp/custom configuration".into()),
        )
        .unwrap()
        .with_handoff(Some(DesktopHandoff::resume(INSTANCE).unwrap()));
        assert_eq!(
            explicit.agent_command().get_args().collect::<Vec<_>>(),
            [
                "-d",
                "Test Linux",
                "--exec",
                "env",
                "SPLITTY_CONFIG_DIR=/tmp/custom configuration",
                "/opt/cli $x/splitty",
                "desktop-agents",
            ]
        );
        assert_eq!(
            explicit.arguments(),
            [
                "-d",
                "Test Linux",
                "--exec",
                "env",
                "SPLITTY_CONFIG_DIR=/tmp/custom configuration",
                "/opt/cli $x/splitty",
                "desktop-handoff",
                "resume",
                INSTANCE,
            ]
        );
    }

    #[test]
    fn explicit_arguments_preserve_values_without_shell_interpolation() {
        let launch = WslLaunch::new(
            "Distro with spaces".into(),
            "/home/a/backend $x".into(),
            Some("/tmp/settings ' preview".into()),
        )
        .unwrap();
        assert_eq!(
            launch.arguments(),
            [
                "-d",
                "Distro with spaces",
                "--exec",
                "env",
                "SPLITTY_CONFIG_DIR=/tmp/settings ' preview",
                "/home/a/backend $x",
                "desktop-backend",
                "--transport",
                "native-v1",
                "--backend",
                "embedded",
                "--owner"
            ]
        );
        let default_config = WslLaunch::new("D".into(), "/home/a/splitty".into(), None).unwrap();
        assert_eq!(default_config.arguments()[3..5], ["env", "/home/a/splitty"]);
        assert!(!default_config
            .arguments()
            .iter()
            .any(|argument| argument.contains("ASKPASS")));
    }

    fn sample_launch() -> WslLaunch {
        WslLaunch::new("Ubuntu".into(), "/home/a/splitty".into(), None).unwrap()
    }

    #[tokio::test]
    async fn a_preparation_reports_its_phases_then_its_target_or_its_failure() {
        let stop = AtomicBool::new(false);
        let mut preparation = WslPreparation::spawn(|progress| {
            progress.phase(StartupPhase::StartingDistribution("Ubuntu".into()));
            progress.phase(StartupPhase::InstallingBackend("Ubuntu".into()));
            Ok(sample_launch())
        })
        .unwrap();
        let mut phases = Vec::new();
        let launch = loop {
            match preparation.next(&stop).await.unwrap() {
                Prepared::Phase(phase) => phases.push(phase),
                Prepared::Ready(launch) => break launch,
            }
        };
        assert_eq!(launch.distro(), "Ubuntu");
        assert_eq!(
            phases,
            [
                StartupPhase::StartingDistribution("Ubuntu".into()),
                StartupPhase::InstallingBackend("Ubuntu".into())
            ]
        );
        assert!(preparation.thread.is_none(), "the thread was joined");

        let mut failing =
            WslPreparation::spawn(|_| Err("WSL is not installed.".to_owned())).unwrap();
        let error = failing.next(&stop).await.unwrap_err();
        assert_eq!(error.to_string(), "WSL is not installed.");
    }

    #[tokio::test]
    async fn a_stopped_worker_stops_the_preparation_and_waits_for_it() {
        let (started, ready) = std::sync::mpsc::channel();
        let ended = Arc::new(AtomicBool::new(false));
        let observed = ended.clone();
        let mut preparation = WslPreparation::spawn(move |progress| {
            let _ = started.send(());
            while !progress.stop().load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            observed.store(true, Ordering::Release);
            Err("The start was cancelled.".to_owned())
        })
        .unwrap();
        ready.recv().unwrap();
        let stop = AtomicBool::new(true);
        let error = tokio::time::timeout(Duration::from_secs(5), preparation.next(&stop))
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert!(ended.load(Ordering::Acquire), "joined before returning");
    }

    #[test]
    fn dropping_a_preparation_tells_it_to_stop() {
        let (sender, stopped) = std::sync::mpsc::channel();
        let preparation = WslPreparation::spawn(move |progress| {
            while !progress.stop().load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let _ = sender.send(());
            Err("stopped".to_owned())
        })
        .unwrap();
        drop(preparation);
        stopped.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn incomplete_or_ambiguous_targets_are_rejected_before_spawn() {
        for (distro, binary, config) in [
            ("", "/bin/s", "/tmp/c"),
            ("D", "bin/s", "/tmp/c"),
            ("D", "/bin/s", ""),
            ("D", "/bin/s", "C:\\tmp"),
            ("D\0", "/bin/s", "/tmp/c"),
            ("D", "/bin/s\n", "/tmp/c"),
        ] {
            assert!(WslLaunch::new(distro.into(), binary.into(), Some(config.into())).is_err());
        }
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn an_app_that_ends_does_not_wait_for_its_first_stream() {
        use splitty_transport::{
            codec::{self, Frame},
            wire::Kind,
        };
        let ready = wire::Ready {
            generation: 1,
            instance: "a".repeat(32),
            mux_protocol: splitty_core::protocol::PROTOCOL_VERSION,
            purpose: wire::Purpose::Owner,
            limits: wire::Limits::default(),
        };
        let hello = wire::Hello {
            transport_version: wire::VERSION,
        };
        // The service accepts the app and then its first stream, in frames that
        // do not depend on what the app says. After that it is silent.
        let mut accepted = wire::MAGIC.to_vec();
        codec::write(&mut accepted, &Frame::json(Kind::Accept, &hello).unwrap())
            .await
            .unwrap();
        let stream = [&1_u32.to_be_bytes()[..], &accepted].concat();
        codec::write(&mut accepted, &Frame::json(Kind::Ready, &ready).unwrap())
            .await
            .unwrap();
        let mut first = Vec::new();
        let chunk = Frame::data(Kind::Binary, wire::Delivery::new(1), &stream).unwrap();
        codec::write(&mut first, &chunk).await.unwrap();

        let scratch = std::env::temp_dir().join(format!("splitty-silent-{}", Uuid::new_v4()));
        std::fs::create_dir(&scratch).unwrap();
        std::fs::write(scratch.join("accepted"), &accepted).unwrap();
        std::fs::write(scratch.join("first"), &first).unwrap();
        let mut command = tokio::process::Command::new("python3");
        let service = "import os, sys
os.chdir(sys.argv[1])
os.write(1, open('accepted', 'rb').read())
seen = b''
while b'\"open\"' not in seen: seen += os.read(0, 4096)
os.write(1, open('first', 'rb').read())
open('silent', 'w').close()
while os.read(0, 4096): pass";
        command.args(["-I", "-c", service]).arg(&scratch);
        let stop = Arc::new(AtomicBool::new(false));
        let service = OwnedService::start_owner(command, false, &stop)
            .await
            .unwrap();
        let ended = async {
            while !scratch.join("silent").exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            // Longer than any deadline of a handshake that has yet to begin.
            tokio::time::sleep(wire::HANDSHAKE_TIMEOUT + Duration::from_millis(500)).await;
            stop.store(true, Ordering::Release);
            tokio::time::Instant::now()
        };
        let (client, asked) = tokio::join!(service.first_client(&stop), ended);
        assert_eq!(client.err().unwrap().kind(), io::ErrorKind::Interrupted);
        service.close().await.unwrap();
        assert!(asked.elapsed() < Duration::from_secs(3));
        std::fs::remove_dir_all(scratch).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_start_without_an_answer_is_made_again() {
        let scratch = tempfile::tempdir().unwrap();
        let starts = scratch.path().join("starts");
        // The first says nothing, and the second ends at once.
        let program = "import os,sys,time\n\
            with open(sys.argv[1], 'a') as f: f.write('x')\n\
            if os.path.getsize(sys.argv[1]) == 1: time.sleep(60)";
        let command = || {
            let mut command = tokio::process::Command::new("python3");
            command.args(["-I", "-c", program]).arg(&starts);
            command
        };
        let stop = AtomicBool::new(false);
        let error = OwnedService::start_silent_owner(command, false, &stop).await;
        assert_ne!(error.err().unwrap().kind(), io::ErrorKind::TimedOut);
        assert_eq!(std::fs::read_to_string(&starts).unwrap(), "xx");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn worker_stop_during_startup_joins_only_its_owned_child() {
        let marker = std::env::temp_dir().join(format!("splitty-owned-start-{}", Uuid::new_v4()));
        let mut command = tokio::process::Command::new("python3");
        command.args(["-c", "import os,sys,time; open(sys.argv[1], 'w').write(str(os.getpid())); time.sleep(30)"]).arg(&marker);
        let stop = Arc::new(AtomicBool::new(false));
        let request_stop = stop.clone();
        let observed_marker = marker.clone();
        let cancel = tokio::spawn(async move {
            loop {
                if tokio::fs::read_to_string(&observed_marker).await.is_ok() {
                    request_stop.store(true, Ordering::Release);
                    break;
                }
                tokio::task::yield_now().await;
            }
        });
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            OwnedService::start_owner(command, false, &stop),
        )
        .await
        .unwrap();
        assert!(result.is_err());
        cancel.await.unwrap();
        let pid = std::fs::read_to_string(&marker).unwrap();
        assert!(
            !std::path::Path::new(&format!("/proc/{pid}")).exists(),
            "startup completion includes child reaping"
        );
        std::fs::remove_file(marker).unwrap();
    }
}

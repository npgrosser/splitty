//! Executes side effects (PTY spawn/kill) produced by the mux reducer.
//!
//! The `EffectRunner` bridges the pure reducer world with the async PTY backend.
//! It processes all effects in order, collecting errors without aborting early.

mod agents;
pub mod claude_plugin;
pub use agents::{agent_path, find_agent, installed_agent_path, installed_agents};
use std::path::Path;
use std::sync::Arc;

use crate::config::HomeConfig;
use crate::pty::{Backend, CreateSessionOpts, PtyError, SessionHandle};

use super::Effect;

/// What a spawned shell learns about its Splitty server.
///
/// Formerly `server_addr` + `token`, i.e. a network address and the master
/// credential for it (security review SR-05). Now a path to the
/// local control socket, which is not usable from anywhere but this machine and
/// reaches only multiplexer operations.
#[derive(Clone, Debug, Default)]
pub struct EnvContext {
    pub control_socket: String,
}

/// Executes side effects produced by the reducer against a PTY backend.
pub struct EffectRunner {
    /// Serializes ordinary layout publication with service-derived metadata.
    /// Callers hold this from dispatch through spawn announcements and nudges.
    pub publication: tokio::sync::Mutex<()>,
    pty_backend: Arc<dyn Backend>,
    settings: Option<Arc<std::sync::RwLock<HomeConfig>>>,
}

/// Errors that can occur during effect execution.
#[derive(Debug, thiserror::Error)]
pub enum EffectError {
    #[error("PTY error: {0}")]
    Pty(#[from] PtyError),
}

/// An outcome retains its target even on failure; callers must not announce
/// sessions merely because a spawn was requested by the reducer.
#[derive(Debug)]
pub struct EffectOutcome {
    pub effect: Effect,
    pub result: Result<(), EffectError>,
}

impl EffectOutcome {
    pub fn spawned(
        &self,
    ) -> Option<(
        crate::ids::ScreenId,
        crate::ids::PaneId,
        crate::ids::SessionId,
    )> {
        if self.result.is_err() {
            return None;
        }
        match &self.effect {
            Effect::SpawnSession {
                screen_id,
                pane_id,
                session_id,
                ..
            } => Some((screen_id.clone(), pane_id.clone(), session_id.clone())),
            Effect::SpawnJob { job } => Some((
                job.screen_id.clone(),
                job.pane_id.clone(),
                job.session_id.clone(),
            )),
            Effect::KillSession { .. } => None,
        }
    }
}

impl EffectRunner {
    pub fn session(&self, id: &str) -> Option<Arc<dyn SessionHandle>> {
        self.pty_backend.get(id)
    }
    /// Whether new panes get a terminal at all.
    pub fn has_terminals(&self) -> bool {
        self.pty_backend.has_terminals()
    }
    /// Create a new effect runner backed by the given PTY backend.
    pub fn new(pty_backend: Arc<dyn Backend>) -> Self {
        Self {
            pty_backend,
            publication: tokio::sync::Mutex::new(()),
            settings: None,
        }
    }

    pub fn with_settings(mut self, settings: Arc<std::sync::RwLock<HomeConfig>>) -> Self {
        self.settings = Some(settings);
        self
    }

    fn agents(&self) -> bool {
        let on = |settings: &Arc<std::sync::RwLock<HomeConfig>>| {
            settings.read().map_or(true, |s| s.agents.enabled)
        };
        self.settings.as_ref().is_none_or(on)
    }

    /// Extract the store's Screen `screen_id`, for `mux.extract_template` and
    /// the deprecated `template.extract` alike (`mux-protocol`, Template
    /// Extraction Over Session Connections).
    pub fn extract_screen(
        &self,
        store: &super::Store,
        screen_id: &crate::ids::ScreenId,
        name: String,
        root: &str,
    ) -> Result<crate::template::Template, super::MuxError> {
        let screen = store
            .get_screen(screen_id)
            .ok_or_else(|| super::MuxError::ScreenNotFound(screen_id.clone()))?;
        self.extract_template(screen, name, root)
    }

    /// Observe process metadata outside the pure conversion before extraction.
    pub fn extract_template(
        &self,
        mut screen: super::ScreenState,
        name: String,
        root: &str,
    ) -> Result<crate::template::Template, super::MuxError> {
        for pane in screen.panes.values_mut() {
            let Some(session_id) = &pane.session_id else {
                continue;
            };
            let Some(handle) = self.pty_backend.get(session_id.as_str()) else {
                continue;
            };
            let title = handle.title();
            if !title.cwd.is_empty() {
                pane.cwd = Some(title.cwd);
            }
            if let Some(session) = screen.sessions.get_mut(session_id) {
                if session.agent_root {
                    session.command = None;
                } else if !title.proc.is_empty() {
                    session.command = if title.base_shell {
                        None
                    } else {
                        Some(if title.cmdline.is_empty() {
                            title.proc
                        } else {
                            title.cmdline
                        })
                    };
                }
                if let Some(profile) = handle.shell_profile_id() {
                    session.shell_profile_id = Some(profile.into());
                }
            }
        }
        super::extract_template(&screen, name, root)
    }

    /// Execute a batch of effects, returning every target and its actual outcome.
    ///
    /// All effects are attempted even if some fail; errors are collected and returned.
    pub async fn execute(&self, effects: Vec<Effect>, env: &EnvContext) -> Vec<EffectOutcome> {
        let mut outcomes = Vec::with_capacity(effects.len());

        for effect in effects {
            let result = self.execute_one(effect.clone(), env).await;
            outcomes.push(EffectOutcome { effect, result });
        }

        outcomes
    }

    async fn execute_one(&self, effect: Effect, env: &EnvContext) -> Result<(), EffectError> {
        match effect {
            Effect::SpawnJob { job } => {
                let socket_key = if job.owner.is_some() {
                    "SPLITTY_AGENT_SOCK"
                } else {
                    "SPLITTY_SOCK"
                };
                let mut extra_env = vec![
                    format!("SPLITTY_PANE_ID={}", job.pane_id),
                    format!("SPLITTY_SCREEN_ID={}", job.screen_id),
                ];
                if !env.control_socket.is_empty() {
                    extra_env.push(format!("{socket_key}={}", env.control_socket));
                }
                let program = job.launch.argv.first().map(Path::new);
                extra_env.extend(claude_plugin::variable(self.agents(), program));
                self.pty_backend
                    .create_program(
                        CreateSessionOpts {
                            id: job.session_id.to_string(),
                            shell_profile_id: String::new(),
                            shell: String::new(),
                            shell_args: vec![],
                            cols: 80,
                            rows: 24,
                            dir: job.launch.cwd,
                            command: String::new(),
                            restore_mode: String::new(),
                            extra_env,
                        },
                        job.launch.argv,
                    )
                    .await?;
                Ok(())
            }
            Effect::SpawnSession {
                session_id,
                pane_id,
                screen_id,
                agent,
                command,
                restore_mode,
                cwd,
                shell_profile_id,
                shell,
            } => {
                // No SPLITTY_TOKEN and no SPLITTY_SERVER here any more
                // (security review SR-05): a process in a pane
                // used to inherit the master credential for the HTTP API, which
                // it could exfiltrate and which also authorised configuration
                // and shell-profile writes. It now gets a socket path instead.
                let mut extra_env = vec![
                    format!("SPLITTY_PANE_ID={pane_id}"),
                    format!("SPLITTY_SCREEN_ID={screen_id}"),
                ];
                if !env.control_socket.is_empty() {
                    extra_env.push(format!("SPLITTY_SOCK={}", env.control_socket));
                }
                let program = agent.and_then(|launch| installed_agent_path(launch.cli));
                extra_env.extend(claude_plugin::variable(self.agents(), program));

                let mut opts = CreateSessionOpts {
                    id: session_id.to_string(),
                    shell_profile_id: shell_profile_id.unwrap_or_default(),
                    shell: shell.unwrap_or_default(),
                    shell_args: vec![],
                    cols: 80,
                    rows: 24,
                    dir: cwd.unwrap_or_default(),
                    command: command.unwrap_or_default(),
                    restore_mode: restore_mode.unwrap_or_default(),
                    extra_env,
                };

                if let Some(launch) = agent {
                    agents::configure(&mut opts, launch)?;
                    self.pty_backend.create_interactive(opts).await?;
                } else {
                    self.pty_backend.create(opts).await?;
                }
                Ok(())
            }
            Effect::KillSession { session_id } => match self.pty_backend.close(session_id.as_str())
            {
                Ok(()) | Err(PtyError::SessionNotFound(_)) => Ok(()),
                Err(error) => Err(EffectError::Pty(error)),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{PaneId, ScreenId, SessionId};
    use crate::mux::{AgentCli, AgentLaunch};
    use crate::pty::{SessionHandle, TitleInfo};
    use std::sync::Mutex;

    /// Records what the mock backend was asked to do.
    #[derive(Debug, Clone)]
    enum MockCall {
        Create {
            id: String,
            extra_env: Vec<String>,
            launch: (String, String, String, String),
        },
        Program {
            id: String,
            argv: Vec<String>,
            dir: String,
            extra_env: Vec<String>,
        },
        Close(String),
    }

    struct MockBackend {
        calls: Mutex<Vec<MockCall>>,
        create_error: Mutex<Option<PtyError>>,
        close_error: Mutex<Option<PtyError>>,
        observation: Mutex<Option<TitleInfo>>,
    }

    impl MockBackend {
        fn new() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                create_error: Mutex::new(None),
                close_error: Mutex::new(None),
                observation: Mutex::new(None),
            }
        }

        fn with_create_error(self, err: PtyError) -> Self {
            *self.create_error.lock().unwrap() = Some(err);
            self
        }

        fn with_close_error(self, err: PtyError) -> Self {
            *self.close_error.lock().unwrap() = Some(err);
            self
        }

        fn calls(&self) -> Vec<MockCall> {
            self.calls.lock().unwrap().clone()
        }
    }

    /// Minimal stub session for the mock backend.
    struct StubSession {
        id: String,
        done_rx: tokio::sync::watch::Receiver<bool>,
        title: TitleInfo,
    }

    impl StubSession {
        fn new(id: &str) -> (Self, tokio::sync::watch::Sender<bool>) {
            let (tx, rx) = tokio::sync::watch::channel(false);
            (
                Self {
                    id: id.to_string(),
                    done_rx: rx,
                    title: TitleInfo::default(),
                },
                tx,
            )
        }
    }

    #[async_trait::async_trait]
    impl SessionHandle for StubSession {
        fn session_id(&self) -> &str {
            &self.id
        }
        fn subscribe_with(
            &self,
            context: splitty_transport::queue::Context,
        ) -> crate::pty::Subscription {
            // The sender is dropped right away: no output, already ended.
            let (_tx, receiver) = context.channel(1);
            crate::pty::Subscription {
                snapshot: Default::default(),
                receiver,
            }
        }
        async fn write(&self, _data: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
        fn resize(&self, _cols: u16, _rows: u16) -> std::io::Result<()> {
            Ok(())
        }
        fn close(&self) -> std::io::Result<()> {
            Ok(())
        }
        fn done(&self) -> tokio::sync::watch::Receiver<bool> {
            self.done_rx.clone()
        }
        fn exit_code(&self) -> i32 {
            0
        }
        fn title(&self) -> TitleInfo {
            self.title.clone()
        }
        fn osc_title_watch(&self) -> tokio::sync::watch::Receiver<crate::pty::OscTitleEvent> {
            tokio::sync::watch::channel(crate::pty::OscTitleEvent::default()).1
        }
        fn semantic_state(&self) -> crate::pty::SemanticState {
            crate::pty::SemanticState::default()
        }
        fn semantic_watch(&self) -> tokio::sync::watch::Receiver<crate::pty::SemanticEvent> {
            tokio::sync::watch::channel(None).1
        }
        fn bell_watch(&self) -> tokio::sync::watch::Receiver<crate::pty::BellEvent> {
            tokio::sync::watch::channel(None).1
        }
        fn scrollback(&self) -> Vec<u8> {
            Vec::new()
        }
        fn stats(&self) -> Option<crate::pty::SessionStats> {
            None
        }
        fn claim_exit_report(&self) -> bool {
            true
        }
    }

    #[async_trait::async_trait]
    impl Backend for MockBackend {
        async fn create_program(
            &self,
            opts: CreateSessionOpts,
            argv: Vec<String>,
        ) -> Result<Arc<dyn SessionHandle>, PtyError> {
            if let Some(error) = self.create_error.lock().unwrap().take() {
                return Err(error);
            }
            self.calls.lock().unwrap().push(MockCall::Program {
                id: opts.id.clone(),
                argv,
                dir: opts.dir,
                extra_env: opts.extra_env,
            });
            let (session, _) = StubSession::new(&opts.id);
            Ok(Arc::new(session))
        }
        async fn create_interactive(
            &self,
            opts: CreateSessionOpts,
        ) -> Result<Arc<dyn SessionHandle>, PtyError> {
            self.create(opts).await
        }
        async fn create(
            &self,
            opts: CreateSessionOpts,
        ) -> Result<Arc<dyn SessionHandle>, PtyError> {
            if let Some(err) = self.create_error.lock().unwrap().take() {
                return Err(err);
            }
            self.calls.lock().unwrap().push(MockCall::Create {
                id: opts.id.clone(),
                extra_env: opts.extra_env.clone(),
                launch: (
                    opts.command.clone(),
                    opts.dir.clone(),
                    opts.shell_profile_id.clone(),
                    opts.restore_mode.clone(),
                ),
            });
            let (session, _tx) = StubSession::new(&opts.id);
            Ok(Arc::new(session))
        }

        fn get(&self, id: &str) -> Option<Arc<dyn SessionHandle>> {
            let title = self.observation.lock().unwrap().clone()?;
            let (mut session, _) = StubSession::new(id);
            session.title = title;
            Some(Arc::new(session))
        }

        fn close(&self, id: &str) -> Result<(), PtyError> {
            if let Some(err) = self.close_error.lock().unwrap().take() {
                return Err(err);
            }
            self.calls
                .lock()
                .unwrap()
                .push(MockCall::Close(id.to_string()));
            Ok(())
        }

        fn close_all(&self) {}

        fn sessions(&self) -> Vec<Arc<dyn SessionHandle>> {
            Vec::new()
        }
    }

    fn test_env() -> EnvContext {
        EnvContext {
            control_socket: "/run/user/1000/splitty/42.sock".to_string(),
        }
    }

    #[test]
    fn template_extraction_observes_foreground_command_and_base_shell_on_the_server() {
        use crate::mux::{ApplyTemplate, Op, Store};
        let request: ApplyTemplate = serde_json::from_value(serde_json::json!({
            "createScreen":true, "paneIds":{"a":"pane"},
            "template":{"name":"T","panes":{"a":{"command":"old-command","restore_mode":"shell","shell_profile":"profile"}},"layout":{"slot":"a"}}
        })).unwrap();
        let store = Store::new();
        store
            .dispatch(Op::ApplyTemplate {
                screen_id: "screen".into(),
                request: Box::new(request),
            })
            .unwrap();
        let screen = store.get_screen(&"screen".into()).unwrap();
        let backend = Arc::new(MockBackend::new());
        *backend.observation.lock().unwrap() = Some(TitleInfo {
            pid: 0,
            proc: "editor".into(),
            cmdline: "editor file.rs".into(),
            cwd: "/project/src".into(),
            base_shell: false,
            shell: None,
        });
        let runner = EffectRunner::new(backend.clone());
        let template = runner
            .extract_template(screen.clone(), "Saved".into(), "/project")
            .unwrap();
        assert_eq!(template.panes["pane"].command, "editor file.rs");
        let mut agent = screen.clone();
        agent.sessions.values_mut().next().unwrap().agent_root = true;
        let extracted = runner
            .extract_template(agent, "Saved".into(), "/project")
            .unwrap();
        assert!(extracted.panes["pane"].command.is_empty());
        assert_eq!(template.panes["pane"].dir, "./src");
        assert_eq!(template.panes["pane"].restore_mode, "shell");
        assert_eq!(template.panes["pane"].shell_profile, "profile");
        backend
            .observation
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .base_shell = true;
        let shell = runner.extract_template(screen, "Saved".into(), "").unwrap();
        assert!(shell.panes["pane"].command.is_empty());
        assert!(shell.panes["pane"].restore_mode.is_empty());
    }

    #[test]
    fn the_plugin_for_agents_follows_the_current_settings() {
        let settings = Arc::new(std::sync::RwLock::new(HomeConfig::default()));
        let runner =
            EffectRunner::new(Arc::new(MockBackend::new())).with_settings(settings.clone());
        assert!(runner.agents());
        settings.write().unwrap().agents.enabled = false;
        assert!(!runner.agents());
    }

    /// In a process of its own, whose environment names the programs.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn the_launcher_names_the_plugin_to_the_program_that_accepted_it() {
        use std::os::unix::fs::PermissionsExt;
        const HOME: &str = "SPLITTY_TEST_LAUNCHER";
        const TEST: &str =
            "mux::effect_runner::tests::the_launcher_names_the_plugin_to_the_program_that_accepted_it";
        let Some(home) = std::env::var_os(HOME).map(std::path::PathBuf::from) else {
            let dir = tempfile::tempdir().unwrap();
            let folders = ["first", "second"].map(|folder| dir.path().join(folder));
            for folder in &folders {
                std::fs::create_dir(folder).unwrap();
            }
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST])
                .env(HOME, dir.path())
                .env("SPLITTY_CONFIG_DIR", dir.path())
                .env("PATH", std::env::join_paths(folders).unwrap())
                .current_dir(dir.path())
                .env_remove("CLAUDE_CODE_PLUGIN_DIRS")
                .status();
            return assert!(status.unwrap().success());
        };
        let program = |folder: &str| {
            let path = home.join(folder).join("claude");
            std::fs::write(&path, folder).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            path
        };
        let accepts = |path: &Path| {
            let identity = claude_plugin::identity(path).unwrap();
            let now = claude_plugin::Moment::now().unwrap();
            claude_plugin::offer(&claude_plugin::folder(), path, identity, now);
        };
        let named = async |effect: Effect| {
            let backend = Arc::new(MockBackend::new());
            let runner = EffectRunner::new(backend.clone());
            let outcomes = runner.execute(vec![effect], &test_env()).await;
            assert!(outcomes[0].result.is_ok());
            let calls = backend.calls();
            let [MockCall::Create { extra_env, .. } | MockCall::Program { extra_env, .. }] =
                &calls[..]
            else {
                panic!("one session");
            };
            let mut variables = extra_env.iter();
            variables.any(|entry| entry.starts_with("CLAUDE_CODE_PLUGIN_DIRS="))
        };
        let session = |agent| Effect::SpawnSession {
            agent,
            session_id: "session".into(),
            pane_id: "pane".into(),
            screen_id: "screen".into(),
            restore_mode: None,
            command: None,
            cwd: None,
            shell_profile_id: None,
            shell: None,
        };
        let job = |program: &Path| {
            let placement = crate::mux::jobs::JobPlacement::Screen {};
            let launch = crate::mux::jobs::JobLaunch {
                request_id: uuid::Uuid::new_v4().to_string(),
                argv: vec![program.to_str().unwrap().into()],
                cwd: "/".into(),
                name: None,
                placement: placement.clone(),
                new_screen_id: Some("screen".into()),
                new_pane_id: Some("pane".into()),
                background: true,
            };
            let admission = crate::mux::jobs::JobAdmission {
                job_id: "job".into(),
                owner: None,
                started_from: None,
                created_at: 1,
                placement,
                launch,
            };
            let op = crate::mux::Op::CreateJob(Box::new(admission));
            crate::mux::Store::new().dispatch(op).unwrap().remove(0)
        };
        let launch = |cli| Some(AgentLaunch { cli, expert: false });
        // The launcher stays with the first program that it has found.
        let started = program("second");
        assert_eq!(installed_agent_path(AgentCli::Claude), Some(&*started));
        let newer = program("first");
        assert_eq!(find_agent(AgentCli::Claude), Some(newer.clone()));
        accepts(&newer);
        assert!(named(session(None)).await, "a shell finds the newer one");
        assert!(!named(session(launch(AgentCli::Claude))).await);
        // A job has another folder and other variables than this process, so
        // a relative path can mean another program there.
        assert!(named(job(&newer)).await && !named(job(&started)).await);
        let renamed = home.join("claude-old");
        std::os::unix::fs::symlink(&started, &renamed).unwrap();
        let renamed = renamed.to_str().unwrap();
        for other in [renamed, "first/claude", "claude", "/bin/sh"] {
            assert!(!named(job(Path::new(other))).await, "{other}");
        }
        accepts(&started);
        assert!(named(session(launch(AgentCli::Claude))).await);
    }

    #[tokio::test]
    async fn spawn_session_calls_create_with_env_vars() {
        let backend = Arc::new(MockBackend::new());
        let runner = EffectRunner::new(backend.clone());
        let env = test_env();

        let effects = vec![Effect::SpawnSession {
            agent: None,
            session_id: SessionId::from("sess-1"),
            pane_id: PaneId::from("pane-1"),
            screen_id: ScreenId::from("screen-1"),
            restore_mode: Some("close".into()),
            command: Some("/bin/bash".to_string()),
            cwd: Some("/home/user".to_string()),
            shell_profile_id: Some("profile".into()),
            shell: None,
        }];

        let errors = runner.execute(effects, &env).await;
        assert!(
            errors.iter().all(|outcome| outcome.result.is_ok()),
            "expected no errors, got: {errors:?}"
        );
        assert_eq!(
            errors[0].spawned(),
            Some((
                ScreenId::from("screen-1"),
                PaneId::from("pane-1"),
                SessionId::from("sess-1")
            ))
        );

        let calls = backend.calls();
        assert_eq!(calls.len(), 1);
        match &calls[0] {
            MockCall::Create {
                id,
                extra_env,
                launch,
            } => {
                assert_eq!(id, "sess-1");
                assert_eq!(
                    launch,
                    &(
                        "/bin/bash".into(),
                        "/home/user".into(),
                        "profile".into(),
                        "close".into()
                    )
                );
                assert!(extra_env.contains(&"SPLITTY_PANE_ID=pane-1".to_string()));
                assert!(extra_env.contains(&"SPLITTY_SCREEN_ID=screen-1".to_string()));
                assert!(
                    extra_env.contains(&"SPLITTY_SOCK=/run/user/1000/splitty/42.sock".to_string())
                );

                // SR-05: a spawned shell must not receive a credential for the
                // HTTP API. A process in a pane could exfiltrate one, and it
                // would authorise configuration and shell-profile writes on top
                // of the multiplexer operations this socket allows.
                for var in extra_env {
                    assert!(
                        !var.starts_with("SPLITTY_TOKEN="),
                        "no token may be inherited, found: {var}",
                    );
                    assert!(
                        !var.starts_with("SPLITTY_SERVER="),
                        "no network address may be inherited, found: {var}",
                    );
                }
            }
            other => panic!("expected Create call, got: {other:?}"),
        }
    }

    #[tokio::test]
    async fn kill_session_calls_close() {
        let backend = Arc::new(MockBackend::new());
        let runner = EffectRunner::new(backend.clone());
        let env = test_env();

        let effects = vec![Effect::KillSession {
            session_id: SessionId::from("sess-2"),
        }];

        let errors = runner.execute(effects, &env).await;
        assert!(errors.iter().all(|outcome| outcome.result.is_ok()));

        let calls = backend.calls();
        assert_eq!(calls.len(), 1);
        match &calls[0] {
            MockCall::Close(id) => assert_eq!(id, "sess-2"),
            other => panic!("expected Close call, got: {other:?}"),
        }
    }

    #[tokio::test]
    async fn multiple_effects_executed_in_order() {
        let backend = Arc::new(MockBackend::new());
        let runner = EffectRunner::new(backend.clone());
        let env = test_env();

        let effects = vec![
            Effect::SpawnSession {
                agent: None,
                session_id: SessionId::from("s1"),
                pane_id: PaneId::from("p1"),
                screen_id: ScreenId::from("sc1"),
                restore_mode: None,
                command: None,
                cwd: None,
                shell_profile_id: None,
                shell: Some("/bin/zsh".to_string()),
            },
            Effect::KillSession {
                session_id: SessionId::from("s1"),
            },
        ];

        let errors = runner.execute(effects, &env).await;
        assert!(errors.iter().all(|outcome| outcome.result.is_ok()));

        let calls = backend.calls();
        assert_eq!(calls.len(), 2);
        assert!(matches!(&calls[0], MockCall::Create { id, .. } if id == "s1"));
        assert!(matches!(&calls[1], MockCall::Close(id) if id == "s1"));
    }

    #[tokio::test]
    async fn errors_collected_without_stopping_execution() {
        let backend = Arc::new(
            MockBackend::new().with_create_error(PtyError::SpawnFailed("oops".to_string())),
        );
        let runner = EffectRunner::new(backend.clone());
        let env = test_env();

        let effects = vec![
            Effect::SpawnSession {
                agent: None,
                session_id: SessionId::from("s-fail"),
                pane_id: PaneId::from("p-fail"),
                screen_id: ScreenId::from("sc-fail"),
                restore_mode: None,
                command: None,
                cwd: None,
                shell_profile_id: None,
                shell: None,
            },
            Effect::KillSession {
                session_id: SessionId::from("s-ok"),
            },
            Effect::SpawnSession {
                agent: None,
                session_id: "s-success".into(),
                pane_id: "p-success".into(),
                screen_id: "sc-fail".into(),
                command: None,
                restore_mode: None,
                cwd: None,
                shell_profile_id: None,
                shell: None,
            },
        ];

        let errors = runner.execute(effects, &env).await;
        assert_eq!(errors.len(), 3);
        assert!(errors[0]
            .result
            .as_ref()
            .expect_err("spawn failed")
            .to_string()
            .contains("oops"));
        assert!(errors[0].spawned().is_none());
        assert!(errors[1].result.is_ok());
        assert_eq!(errors[2].spawned().unwrap().1, PaneId::from("p-success"));

        let calls = backend.calls();
        assert_eq!(calls.len(), 2);
        assert!(matches!(&calls[0], MockCall::Close(id) if id == "s-ok"));
    }

    #[tokio::test]
    async fn kill_session_error_is_reported() {
        let backend = Arc::new(
            MockBackend::new()
                .with_close_error(PtyError::Other("sess-gone: close denied".to_string())),
        );
        let runner = EffectRunner::new(backend.clone());
        let env = test_env();

        let effects = vec![Effect::KillSession {
            session_id: SessionId::from("sess-gone"),
        }];

        let errors = runner.execute(effects, &env).await;
        assert_eq!(errors.len(), 1);
        assert!(errors[0]
            .result
            .as_ref()
            .expect_err("close failed")
            .to_string()
            .contains("sess-gone"));
        assert!(backend.calls().is_empty());
    }

    #[tokio::test]
    async fn empty_effects_returns_no_errors() {
        let backend = Arc::new(MockBackend::new());
        let runner = EffectRunner::new(backend.clone());
        let env = test_env();

        let errors = runner.execute(vec![], &env).await;
        assert!(errors.is_empty());
        assert!(backend.calls().is_empty());
    }

    #[tokio::test]
    async fn job_effect_uses_direct_argv_scoped_environment_and_truthful_mapping() {
        use crate::mux::jobs::{JobAdmission, JobLaunch, JobPlacement};
        use crate::mux::{Op, Store};
        let store = Store::new();
        let effects = store
            .dispatch(Op::CreateJob(Box::new(JobAdmission {
                job_id: "job".into(),
                owner: Some("agent".into()),
                started_from: None,
                created_at: 1,
                placement: JobPlacement::Screen {},
                launch: JobLaunch {
                    request_id: uuid::Uuid::new_v4().to_string(),
                    argv: vec!["program".into(), "two words".into()],
                    cwd: "/project".into(),
                    name: None,
                    placement: JobPlacement::Screen {},
                    new_screen_id: Some("screen".into()),
                    new_pane_id: Some("pane".into()),
                    background: true,
                },
            })))
            .expect("job intent");
        let backend = Arc::new(MockBackend::new());
        let results = EffectRunner::new(backend.clone())
            .execute(effects.clone(), &test_env())
            .await;
        assert!(results[0].result.is_ok());
        let (screen, pane, session) = results[0].spawned().expect("actual mapping");
        assert_eq!(screen, ScreenId::from("screen"));
        assert_eq!(pane, PaneId::from("pane"));
        match backend.calls().as_slice() {
            [MockCall::Program {
                id,
                argv,
                dir,
                extra_env,
            }] => {
                assert_eq!(id, session.as_str());
                assert_eq!(argv, &["program", "two words"]);
                assert_eq!(dir, "/project");
                assert!(extra_env
                    .iter()
                    .any(|e| e.starts_with("SPLITTY_AGENT_SOCK=")));
                assert!(!extra_env
                    .iter()
                    .any(|e| e.starts_with("SPLITTY_SOCK=") || e.starts_with("SPLITTY_TOKEN=")));
            }
            other => panic!("expected one direct launch, got {other:?}"),
        }
        let failing =
            Arc::new(MockBackend::new().with_create_error(PtyError::SpawnFailed("missing".into())));
        let results = EffectRunner::new(failing)
            .execute(effects, &test_env())
            .await;
        assert!(results[0].result.is_err());
        assert!(results[0].spawned().is_none());
    }
}

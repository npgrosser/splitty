//! A native host stream is assigned by its main-window broker. No peer frame
//! can change its host, access a local service or open another SSH connection.
use super::*;
use splitty_transport::{negotiation, peer::Peer, queue};

/// Only the local relay announces support to the desktop, after checking
/// the first message from this specific SSH bridge.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AgentSupport {
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_bridge: Option<u8>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    agent_launchers: Vec<splitty_core::mux::AgentCli>,
}

impl AgentSupport {
    fn from_welcome(
        frame: &splitty_transport::codec::Frame,
        budget: &splitty_transport::budget::ConnectionBudget,
    ) -> Self {
        #[derive(serde::Deserialize)]
        struct Greeting {
            capabilities: Vec<String>,
        }
        if !matches!(frame.application(), Ok((_, bytes)) if bytes.len() <= 16 * 1024) {
            return Self::default();
        }
        let Ok(greeting) = frame.decode_charged::<Greeting>(budget) else {
            return Self::default();
        };
        let has = |name: &str| greeting.capabilities.iter().any(|v| v == name);
        if !has("agent-bridge-v1") {
            return Self::default();
        }
        Self {
            agent_bridge: Some(1),
            agent_launchers: splitty_core::mux::AgentCli::ALL
                .into_iter()
                .filter(|cli| has(&format!("agent-tab-{}-v1", cli.id())))
                .collect(),
        }
    }
}

#[cfg(test)]
#[test]
fn agent_launchers_require_the_bridge_and_use_only_known_identifiers() {
    let welcome = |caps: &[&str]| {
        let frame = splitty_transport::codec::Frame::data_json(
            Kind::Text,
            wire::Delivery::new(1),
            &serde_json::json!({"type":"mux.welcome","capabilities":caps}),
        )
        .unwrap();
        serde_json::to_value(AgentSupport::from_welcome(&frame, &Default::default())).unwrap()
    };
    assert_eq!(welcome(&["agent-tab-claude-v1"]), serde_json::json!({}));
    assert_eq!(
        welcome(&[
            "agent-bridge-v1",
            "agent-tab-codex-v1",
            "agent-tab-unsupported-v1",
            "agent-tab-codex-v1"
        ]),
        serde_json::json!({"agentBridge":1,"agentLaunchers":["codex"]})
    );
}

impl Hub {
    pub async fn serve_native<R, W>(
        &self,
        mut read: R,
        mut write: W,
        target: SshTarget,
        update: bool,
        shutdown: impl std::future::Future<Output = ()>,
    ) -> io::Result<()>
    where
        R: tokio::io::AsyncRead + Unpin + Send + 'static,
        W: tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let carrier = admission::Admission::global()
            .carrier()
            .map_err(io::Error::other)?;
        let context = queue::Context::default();
        negotiation::server(&mut read, &mut write, &context.budget).await?;
        self.serve_native_accepted(
            (read, write),
            target,
            update,
            shutdown,
            (context, carrier, None),
        )
        .await
    }

    /// A main-service broker has already verified framing and the local
    /// service instance. Its capacity remains owned through host preparation.
    pub(crate) async fn serve_native_accepted<R, W>(
        &self,
        (mut read, mut write): (R, W),
        target: SshTarget,
        update: bool,
        shutdown: impl std::future::Future<Output = ()>,
        (context, _carrier, opening): (
            queue::Context,
            admission::Carrier,
            Option<admission::Opening>,
        ),
    ) -> io::Result<()>
    where
        R: tokio::io::AsyncRead + Unpin + Send + 'static,
        W: tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let (reports, mut progress) = mpsc::channel(8);
        let display_host = target.name().to_owned();
        // Keep a completed backend outside the progress writer: a late EOF or
        // failed progress write must still await that backend's cleanup.
        let mut reached = None;
        let prepare = async {
            reached = Some(self.reach(target, update, reports, &context).await);
            Ok(())
        };
        tokio::pin!(shutdown);
        let result = crate::native::relay::prepare(
            &mut read,
            &mut write,
            &context,
            prepare,
            &mut progress,
            |report: Charged<Progress>| {
                let control = context
                    .budget
                    .display(&report.message, true)?
                    .map(|message| wire::Progress {
                        phase: report.step.name().into(),
                        message,
                    });
                Ok(control)
            },
            &mut shutdown,
        )
        .await;
        if !matches!(result, Ok(Some(()))) {
            if let Some(Ok(reached)) = reached {
                let _ = reached.bridge.finish().await;
            }
            return result.map(|_| ());
        }
        let reached = match reached.expect("completed native preparation") {
            Ok(reached) => reached,
            Err(error) => {
                let frame = failure_frame(
                    error.failure_budgeted(&display_host, &context.budget)?,
                    &context.budget,
                )?;
                tokio::time::timeout(
                    wire::HANDSHAKE_TIMEOUT,
                    splitty_transport::codec::write(&mut write, &frame),
                )
                .await
                .map_err(|_| {
                    io::Error::new(io::ErrorKind::TimedOut, "host failure delivery timed out")
                })??;
                return Err(io::Error::other(error));
            }
        };
        let Reached {
            mut bridge,
            first,
            daemon,
            update,
            screens,
            target,
            _metadata,
            _authentication,
        } = reached;
        let mut client = None;
        let mut stream = None;
        let result = async {
        let ready = negotiation::host_ready(bridge.ready(), target.as_str(), &context.budget)?;
        tokio::select! {
            _ = &mut shutdown => return Ok(()),
            result = negotiation::offer(&mut read, &mut write, &context.budget, &ready) => result?,
        }
        stream = opening
            .map(admission::Opening::admit)
            .transpose()
            .map_err(io::Error::other)?;
        let client = client.insert(Peer::start(read, write, &ready, context));
        let agents = AgentSupport::from_welcome(&first.frame, &client.sender.context().budget);
        // Progress went out once, as transport reports during preparation.
        client.sender.json(
            Kind::Text,
            &HubMessage::Ready {
                target: target.as_str(),
                daemon: ReadyDaemon {
                    version: &daemon.version,
                    protocol: daemon.protocol,
                    keeps_sessions: daemon.keeps_sessions,
                    started: daemon.started,
                },
                update,
                screens: &screens,
                agents: &agents,
            },
        )?;
        crate::native::relay::forward(&client.sender, &first.frame)?;
        drop(first);
        // Nothing is kept about a desktop app. Its ports are those of its host.
        let machine = target.machine();
        if !target.is_own_machine() && target.desktop().is_none() {
            if let Err(error) = hosts::record_recent_if_visible(&self.config_dir, &target) {
                tracing::warn!(%error, "could not remember the connected host");
            }
            self.observe_handshake(target.as_str(), &screens);
        }
        self.forwards.restore(machine.as_str());
        self.reverses.restore(machine.as_str());
        let mut ports = self.auto_forwards.watch(machine.as_str());
        let window = client.sender.context();
        let link = bridge.sender().context();
        let mut silence = link.silence();
        loop {
            tokio::select! { biased;
                _ = &mut shutdown => break Ok(()),
                incoming = client.recv() => {
                    let Some(message) = incoming else { break Ok(()); };
                    if let Err(error) = crate::native::relay::validate_input(&message.frame, &client.sender.context().budget, agents.agent_bridge.is_some())
                        .and_then(|_| crate::native::relay::forward(&bridge.sender(), &message.frame)) { break Err(error); }
                }
                Ok(()) = silence.changed() => {
                    let silent = *silence.borrow_and_update();
                    if let Err(error) = client.sender.json(Kind::Text, &HubMessage::Silent { silent }) { break Err(error); }
                }
                // A window that is busy leaves the rest with the host, which then
                // leaves out output instead of losing the connection.
                outgoing = async { window.room().await; bridge.recv().await } => {
                    let Some(message) = outgoing else { break Err(io::Error::new(io::ErrorKind::ConnectionAborted, "host stream ended")); };
                    if !matches!(message.frame.kind, Kind::Text | Kind::Binary | Kind::Reply) {
                        break Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected host event"));
                    }
                    self.observe_ports(&mut ports, &message.frame);
                    if let Err(error) = crate::native::relay::forward(&client.sender, &message.frame) { break Err(error); }
                }
            }

        }
        }.await;
        let client_cleanup = async {
            match client {
                Some(client) => client.finish().await,
                None => Ok(()),
            }
        };
        let (client_result, (bridge_result, _ended)) =
            tokio::join!(client_cleanup, bridge.finish());
        drop(stream);
        result.and(client_result).and(bridge_result)
    }
}

/// A diagnostic stays a valid remote.error within the control-frame ceiling.
/// Large screen lists are omitted as unknown rather than reporting a partial
/// count; session preservation and the typed failure code remain explicit.
fn failure_frame(
    mut failure: impl std::borrow::BorrowMut<Failure>,
    budget: &splitty_transport::budget::ConnectionBudget,
) -> io::Result<splitty_transport::budget::Charged<splitty_transport::codec::Frame>> {
    let failure = failure.borrow_mut();
    let retryable = failure.retryable;
    loop {
        let message = HubMessage::Error(failure);
        match splitty_transport::codec::closed_diagnostic(&message, retryable, budget) {
            Ok(frame) => return Ok(frame),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {}
            Err(error) => return Err(error),
        }
        if failure.screens.take().is_some() {
            continue;
        }
        let mut absent_hint = String::new();
        let mut absent_version = String::new();
        let longest = [
            &mut failure.message,
            failure.hint.as_mut().unwrap_or(&mut absent_hint),
            failure.version.as_mut().unwrap_or(&mut absent_version),
        ];
        // Reduce only diagnostic strings; keep code/protocol/keepsSessions.
        let value = longest
            .into_iter()
            .max_by_key(|value| value.len())
            .expect("message field");
        if value.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "native failure envelope exceeds control limit",
            ));
        }
        let mut end = value.len() / 2;
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        value.truncate(end);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::hub::testing::ScriptedHost;
    use serde_json::{json, Value};
    use splitty_transport::budget::ConnectionBudget;

    #[tokio::test]
    async fn cancelled_preparation_waits_for_owned_cleanup_before_returning() {
        use crate::hub::testing::ForwardGate;
        let dir = tempfile::tempdir().unwrap();
        let preparing = Arc::new(ForwardGate::default());
        let cleanup = Arc::new(ForwardGate::default());
        let host = ScriptedHost::new(dir.path())
            .with_preparation_gate(preparing.clone())
            .with_preparation_cleanup(cleanup.clone());
        let hub = Hub::new(Box::new(host.clone()), dir.path().join("config"), None);
        let context = queue::Context::default();
        let closing = context.clone();
        let task = tokio::spawn(async move {
            let (reports, _received) = mpsc::channel(8);
            hub.reach(SshTarget::parse("vm").unwrap(), false, reports, &context)
                .await
        });
        preparing.entered().await;
        closing.close();
        cleanup.entered().await;
        assert!(!task.is_finished(), "owned cleanup is still pending");
        cleanup.release();
        assert!(tokio::time::timeout(Duration::from_secs(3), task)
            .await
            .unwrap()
            .unwrap()
            .is_err());
        assert_eq!(host.asked(), ["prepare vm"]);
    }

    fn legacy_ready() -> splitty_remote::handshake::LegacyMigration {
        splitty_remote::handshake::LegacyMigration::Ready {
            token: "a".repeat(64),
            sessions: 3,
        }
    }

    #[tokio::test]
    async fn explicit_update_rechecks_policy_and_confirms_a_fresh_daemon() {
        let dir = tempfile::tempdir().unwrap();
        for (version, keeps, replacement, stops, expected_stops, success) in [
            ("0.0.1", true, VERSION, true, 1, true),
            (VERSION, true, VERSION, true, 0, true),
            ("99.0.0", true, VERSION, true, 0, false),
            ("unparseable", true, VERSION, true, 0, false),
            ("0.0.1", false, VERSION, true, 0, false),
            ("0.0.1", true, "0.0.1", true, 0, false),
            ("0.0.1", true, VERSION, false, 1, false),
        ] {
            let host = ScriptedHost::new(dir.path()).with_server_version(replacement);
            let host = if keeps {
                host.with_keeping_daemon(version, PROTOCOL_VERSION)
            } else {
                host.with_daemon(version, PROTOCOL_VERSION)
            };
            let host = if stops { host } else { host.not_stopping() };
            let hub = Hub::new(Box::new(host.clone()), dir.path().join("config"), None);
            let (reports, _received) = tokio::sync::mpsc::channel(16);
            let result = hub
                .reach(
                    SshTarget::parse("vm").unwrap(),
                    true,
                    reports,
                    &Default::default(),
                )
                .await;
            assert_eq!(
                result.is_ok(),
                success,
                "{version}/{keeps}/{replacement}/{stops}"
            );
            let calls = host.asked();
            assert_eq!(
                calls.iter().filter(|call| *call == "stop").count(),
                expected_stops
            );
            assert!(!calls.iter().any(|call| call == "migrate"));
            if let Ok(reached) = result {
                assert_eq!(
                    reached.daemon.version,
                    if expected_stops == 1 {
                        VERSION
                    } else {
                        version
                    }
                );
                assert_eq!(calls.last().unwrap(), "bridge");
                let _ = reached.bridge.finish().await;
            } else {
                assert!(!calls.iter().any(|call| call == "bridge"));
            }
        }
    }

    #[tokio::test]
    async fn legacy_connect_only_offers_migration_and_explicit_update_hands_over_once() {
        let dir = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(dir.path()).with_legacy_daemon(Some(legacy_ready()));
        let hub = Hub::new(Box::new(host.clone()), dir.path().join("config"), None);
        let context = splitty_transport::queue::Context::default();
        let (reports, received) = tokio::sync::mpsc::channel(8);
        let error = hub
            .reach(SshTarget::parse("vm").unwrap(), false, reports, &context)
            .await
            .err()
            .unwrap();
        let failure = error.failure_budgeted("vm", &context.budget).unwrap();
        drop(error);
        drop(received);
        assert!(context.budget.used() > 0, "copied offer remains charged");
        let frame = failure_frame(failure, &context.budget).unwrap();
        let closed: wire::Closed = frame.decode().unwrap();
        assert!(!closed.retryable);
        let diagnostic: Value = serde_json::from_str(&closed.message).unwrap();
        assert_eq!(diagnostic["migration"]["available"], true);
        assert_eq!(diagnostic["migration"]["sessions"], 3);
        assert_eq!(diagnostic["migration"]["fromVersion"], "0.1.27");
        assert_eq!(diagnostic["keepsSessions"], true);
        assert!(!closed.message.contains(&"a".repeat(64)));
        assert_eq!(host.asked(), ["prepare vm", "handshake"]);
        drop(frame);
        assert_eq!(context.budget.used(), 0);
        let (reports, _received) = tokio::sync::mpsc::channel(8);
        let reached = hub
            .reach(SshTarget::parse("vm").unwrap(), true, reports, &context)
            .await
            .unwrap();
        assert!(reached.daemon.supports_native());
        assert_eq!(reached.daemon.version, VERSION);
        assert_eq!(
            host.asked(),
            [
                "prepare vm",
                "handshake",
                "prepare vm",
                "handshake",
                "migrate",
                "handshake",
                "bridge"
            ]
        );
        let _ = reached.bridge.finish().await;
    }

    #[tokio::test]
    async fn blocked_or_ambiguous_legacy_update_has_no_update_offer_and_no_automatic_retry() {
        let dir = tempfile::tempdir().unwrap();
        for (host, mutations) in [
            (ScriptedHost::new(dir.path()).with_legacy_daemon(None), 0),
            (
                ScriptedHost::new(dir.path()).with_legacy_daemon(Some(
                    splitty_remote::handshake::LegacyMigration::Blocked {
                        message: "private owner proof unavailable".into(),
                    },
                )),
                0,
            ),
            (
                ScriptedHost::new(dir.path())
                    .with_legacy_daemon(Some(legacy_ready()))
                    .with_server_version("0.1.29"),
                0,
            ),
            (
                ScriptedHost::new(dir.path())
                    .with_legacy_daemon(Some(legacy_ready()))
                    .not_stopping(),
                1,
            ),
        ] {
            let hub = Hub::new(Box::new(host.clone()), dir.path().join("config"), None);
            let (reports, _received) = tokio::sync::mpsc::channel(8);
            let error = hub
                .reach(
                    SshTarget::parse("vm").unwrap(),
                    true,
                    reports,
                    &Default::default(),
                )
                .await
                .err()
                .unwrap();
            let failure = error.failure("vm");
            assert_eq!(failure.code, Code::MigrationUnavailable);
            assert!(failure.migration.is_none());
            let closed: wire::Closed = failure_frame(failure, &Default::default())
                .unwrap()
                .decode()
                .unwrap();
            assert!(!closed.retryable);
            let asked = host.asked();
            assert_eq!(
                asked.iter().filter(|call| *call == "migrate").count(),
                mutations
            );
            assert!(!asked.iter().any(|call| call == "stop" || call == "bridge"));
        }
    }

    #[test]
    fn exhausted_control_capacity_keeps_failure_delivery_refused() {
        let budget = splitty_transport::budget::ConnectionBudget::default();
        let held = budget
            .reserve(wire::CONNECTION_CONTROL_BYTES, true)
            .unwrap();
        let failure = HubError::NativeTransport { host: "vm".into() }.failure("vm");
        assert_eq!(
            failure_frame(failure, &budget).unwrap_err().kind(),
            io::ErrorKind::OutOfMemory
        );
        assert_eq!(budget.used(), wire::CONNECTION_CONTROL_BYTES);
        drop(held);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn oversized_native_errors_preserve_types_and_mark_screen_counts_unknown() {
        let failure = Failure {
            retryable: false,
            update: None,
            migration: None,
            code: Code::Incompatible,
            message: "\u{0001}🙂".repeat(8192),
            hint: Some("更新🙂".repeat(8192)),
            version: Some("9".repeat(8192)),
            protocol: Some(3),
            keeps_sessions: Some(false),
            screens: Some(
                (0..200)
                    .map(|id| Screen {
                        id: id.to_string(),
                        name: Some("x".repeat(1024)),
                        panes: 2,
                    })
                    .collect(),
            ),
        };
        let frame = failure_frame(failure, &Default::default()).unwrap();
        assert!(frame.size() <= wire::MAX_CONTROL_BYTES);
        let closed: wire::Closed = frame.decode().unwrap();
        assert!(!closed.retryable);
        let error: Value = serde_json::from_str(&closed.message).unwrap();
        assert_eq!(error["type"], "remote.error");
        assert_eq!(error["code"], "incompatible");
        assert_eq!(error["protocol"], 3);
        assert_eq!(error["keepsSessions"], false);
        assert!(
            error.get("screens").is_none(),
            "never present a partial list as the sessions at risk"
        );
        let auth = HubError::NativeTransport { host: "vm".into() }.failure("vm");
        let closed: wire::Closed = failure_frame(auth, &Default::default())
            .unwrap()
            .decode()
            .unwrap();
        assert!(!closed.retryable);
    }

    #[tokio::test]
    async fn native_setup_failures_keep_their_error_code_and_never_admit_application_input() {
        use crate::hub::testing::Prepare;
        let dir = tempfile::tempdir().unwrap();
        let cases = [
            (
                ScriptedHost::new(dir.path()).preparing(Prepare::UnsupportedKernel),
                false,
                "unsupported_host",
                false,
            ),
            (
                ScriptedHost::new(dir.path()).preparing(Prepare::Checksum),
                false,
                "install",
                false,
            ),
            (
                ScriptedHost::new(dir.path()).preparing(Prepare::DaemonFails),
                false,
                "daemon",
                true,
            ),
            (
                ScriptedHost::new(dir.path())
                    .preparing(Prepare::SshFails("Host key verification failed.")),
                false,
                "host_key",
                false,
            ),
            (
                ScriptedHost::new(dir.path())
                    .preparing(Prepare::SshFails("Permission denied (publickey).")),
                false,
                "auth",
                false,
            ),
            (
                ScriptedHost::new(dir.path()).preparing(Prepare::SshFails("Connection refused")),
                false,
                "unreachable",
                true,
            ),
            (
                ScriptedHost::new(dir.path()).with_daemon("0.0.1", 9),
                false,
                "incompatible",
                false,
            ),
            (
                ScriptedHost::new(dir.path()).with_daemon("0.0.1", 1),
                true,
                "incompatible",
                false,
            ),
        ];
        for (host, update, code, retryable) in cases {
            let hub = Arc::new(Hub::new(
                Box::new(host.clone()),
                dir.path().join("config"),
                None,
            ));
            let (client, server) = tokio::io::duplex(8192);
            let (read, write) = tokio::io::split(server);
            let task = tokio::spawn(async move {
                hub.serve_native(
                    read,
                    write,
                    SshTarget::parse("vm").unwrap(),
                    update,
                    std::future::pending(),
                )
                .await
            });
            let (mut read, mut write) = tokio::io::split(client);
            let budget = ConnectionBudget::default();
            negotiation::client(&mut read, &mut write, &budget)
                .await
                .unwrap();
            let error = negotiation::accept(
                &mut read,
                &mut write,
                &budget,
                negotiation::Expected {
                    instance: None,
                    purpose: &wire::Purpose::Host {
                        target: "vm".into(),
                    },
                    mux_protocol: PROTOCOL_VERSION,
                    preparation: Duration::from_secs(3),
                },
                |_| {},
            )
            .await
            .unwrap_err();
            let failure: Value = serde_json::from_str(&error.to_string()).unwrap();
            assert_eq!(failure["type"], "remote.error");
            assert_eq!(failure["code"], code);
            assert_eq!(
                error.kind(),
                if retryable {
                    io::ErrorKind::ConnectionAborted
                } else {
                    io::ErrorKind::PermissionDenied
                }
            );
            assert!(task.await.unwrap().is_err());
            assert!(
                !host
                    .asked()
                    .iter()
                    .any(|call| call == "bridge" || call == "stop"),
                "failed setup cannot bridge or replace an unsafe daemon: {:?}",
                host.asked()
            );
        }
    }

    /// Opens a stream to `target`: what the hub says first, or why not.
    async fn open_stream(
        hub: &Arc<Hub>,
        target: &SshTarget,
    ) -> io::Result<(Value, impl std::future::Future<Output = ()>)> {
        let (client, server) = tokio::io::duplex(8192);
        let (read, write) = tokio::io::split(server);
        let (hub, meant) = (hub.clone(), target.clone());
        let task = tokio::spawn(async move {
            hub.serve_native(read, write, meant, false, std::future::pending())
                .await
        });
        let (mut read, mut write) = tokio::io::split(client);
        let context = queue::Context::default();
        negotiation::client(&mut read, &mut write, &context.budget).await?;
        let purpose = wire::Purpose::Host {
            target: target.as_str().to_owned(),
        };
        let expected = negotiation::Expected {
            instance: target.desktop(),
            purpose: &purpose,
            mux_protocol: PROTOCOL_VERSION,
            preparation: Duration::from_secs(3),
        };
        let ready =
            negotiation::accept(&mut read, &mut write, &context.budget, expected, |_| {}).await?;
        let mut peer = Peer::start(read, write, &ready, context);
        let first = peer.recv().await.expect("what the hub says first");
        let first = first.frame.decode().unwrap();
        let close = async move {
            peer.shutdown().await;
            let _ = task.await.unwrap();
        };
        Ok((first, close))
    }

    /// remote-screens, Screens Of An Open Desktop.
    #[tokio::test]
    async fn a_stream_to_an_open_desktop_starts_installs_and_remembers_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (instance, other) = ("d".repeat(32), "e".repeat(32));
        let host = ScriptedHost::new(dir.path())
            .with_open_desktop(&other, PROTOCOL_VERSION + 9)
            .with_open_desktop(&instance, PROTOCOL_VERSION);
        let config = dir.path().join("config");
        let hub = Arc::new(Hub::new(Box::new(host.clone()), config.clone(), None));
        let vm = SshTarget::parse("me@vm:22").unwrap();
        let desktop = vm.with_desktop(&instance).unwrap();
        let (first, close) = open_stream(&hub, &desktop).await.unwrap();
        assert_eq!(first["type"], "remote.ready");
        assert_eq!(first["target"], format!("me@vm:22/{instance}"));
        assert_eq!(first["screens"][0]["id"], "d1");
        assert_eq!(first["update"]["available"], false);
        assert_eq!(first["daemon"]["started"], false);
        close.await;
        let bridge = format!("bridge {}", desktop.as_str());
        assert_eq!(host.asked(), ["prepare me@vm:22", "handshake", &bridge]);
        assert!(!host.runs_a_daemon());
        assert!(!config.join("recent-hosts.json").exists());
        assert!(hub.directory().hosts.is_empty(), "it is no host");

        // One that cannot be used says so and offers no update.
        let refused = open_stream(&hub, &vm.with_desktop(&other).unwrap()).await;
        let refused = refused.err().expect("another protocol");
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        let refused: Value = serde_json::from_str(&refused.to_string()).unwrap();
        assert_eq!(refused["code"], "incompatible");
        assert_eq!(refused["update"]["available"], false);

        host.close_desktops();
        let closed = open_stream(&hub, &desktop)
            .await
            .err()
            .expect("it is closed");
        assert_eq!(closed.kind(), io::ErrorKind::PermissionDenied, "for good");
        let closed: Value = serde_json::from_str(&closed.to_string()).unwrap();
        assert_eq!(closed["code"], "desktop_closed");
        let asked = host.asked();
        assert_eq!(
            asked
                .iter()
                .filter(|call| call.starts_with("bridge"))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn bridge_hop_authentication_and_protocol_failures_are_permanent() {
        let dir = tempfile::tempdir().unwrap();
        for (host, code) in [
            (
                ScriptedHost::new(dir.path())
                    .with_bridge("echo 'Host key verification failed.' >&2; exit 255"),
                "host_key",
            ),
            (
                ScriptedHost::new(dir.path())
                    .with_bridge("echo 'Permission denied (publickey).' >&2; exit 255"),
                "auth",
            ),
            (
                ScriptedHost::new(dir.path()).with_bridge("printf INVALID!; exit 255"),
                "incompatible",
            ),
            (
                ScriptedHost::new(dir.path()).with_welcome(r#"{"type":"remote.ready"}"#),
                "incompatible",
            ),
            (
                ScriptedHost::new(dir.path()).with_welcome("__INVALID_FRAME_EXIT_255__"),
                "incompatible",
            ),
        ] {
            let hub = Arc::new(Hub::new(
                Box::new(host.clone()),
                dir.path().join("config"),
                None,
            ));
            let (client, server) = tokio::io::duplex(8192);
            let (read, write) = tokio::io::split(server);
            let task = tokio::spawn(async move {
                hub.serve_native(
                    read,
                    write,
                    SshTarget::parse("vm").unwrap(),
                    false,
                    std::future::pending(),
                )
                .await
            });
            let (mut read, mut write) = tokio::io::split(client);
            let budget = ConnectionBudget::default();
            negotiation::client(&mut read, &mut write, &budget)
                .await
                .unwrap();
            let error = negotiation::accept(
                &mut read,
                &mut write,
                &budget,
                negotiation::Expected {
                    instance: None,
                    purpose: &wire::Purpose::Host {
                        target: "vm".into(),
                    },
                    mux_protocol: PROTOCOL_VERSION,
                    preparation: Duration::from_secs(3),
                },
                |_| {},
            )
            .await
            .unwrap_err();
            assert_eq!(
                error.kind(),
                io::ErrorKind::PermissionDenied,
                "{code}: {error}"
            );
            let failure: Value = serde_json::from_str(&error.to_string()).unwrap();
            assert_eq!(failure["code"], code);
            assert!(task.await.unwrap().is_err());
            assert!(host.asked().iter().any(|call| call == "bridge"));
        }
        let stale = HubError::NativeBridge(io::Error::new(
            io::ErrorKind::InvalidData,
            negotiation::StaleInstance,
        ));
        let frame = failure_frame(stale.failure("vm"), &Default::default()).unwrap();
        assert!(frame.decode::<wire::Closed>().unwrap().retryable);
    }

    /// A native host stream for `target`, with the phases of the transport
    /// progress reports its preparation sent.
    async fn open(
        hub: Arc<Hub>,
        target: &str,
    ) -> (Peer, Vec<String>, tokio::task::JoinHandle<io::Result<()>>) {
        let (client, server) = tokio::io::duplex(128 * 1024);
        let (read, write) = tokio::io::split(server);
        let target = SshTarget::parse(target).unwrap();
        let purpose = wire::Purpose::Host {
            target: target.as_str().into(),
        };
        let task = tokio::spawn(async move {
            hub.serve_native(read, write, target, false, std::future::pending())
                .await
        });
        let (mut read, mut write) = tokio::io::split(client);
        let context = queue::Context::default();
        negotiation::client(&mut read, &mut write, &context.budget)
            .await
            .unwrap();
        let mut phases = Vec::new();
        let ready = negotiation::accept(
            &mut read,
            &mut write,
            &context.budget,
            negotiation::Expected {
                instance: Some("0123456789abcdef0123456789abcdef"),
                purpose: &purpose,
                mux_protocol: PROTOCOL_VERSION,
                preparation: Duration::from_secs(10),
            },
            |report| phases.push(report.phase.clone()),
        )
        .await
        .unwrap();
        (Peer::start(read, write, &ready, context), phases, task)
    }

    #[tokio::test]
    async fn failed_progress_and_ready_delivery_wait_for_the_acquired_bridge() {
        use std::{
            pin::Pin,
            task::{Context, Poll},
        };
        use tokio::io::AsyncWrite;
        struct FailLate<W> {
            write: W,
            host: ScriptedHost,
            enabled: bool,
        }
        impl<W: AsyncWrite + Unpin> AsyncWrite for FailLate<W> {
            fn poll_write(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                bytes: &[u8],
            ) -> Poll<io::Result<usize>> {
                if self.enabled && self.host.bridge_pid().is_some() {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "late progress refused",
                    )));
                }
                Pin::new(&mut self.write).poll_write(cx, bytes)
            }
            fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
                Pin::new(&mut self.write).poll_flush(cx)
            }
            fn poll_shutdown(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
            ) -> Poll<io::Result<()>> {
                Pin::new(&mut self.write).poll_shutdown(cx)
            }
        }
        for late_progress in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let host = ScriptedHost::new(dir.path()).with_welcome("__WELCOME_THEN_IGNORE_EOF__");
            let hub = Arc::new(Hub::new(
                Box::new(host.clone()),
                dir.path().join("config"),
                None,
            ));
            let (client, server) = tokio::io::duplex(8192);
            let (read, write) = tokio::io::split(server);
            let write = FailLate {
                write,
                host: host.clone(),
                enabled: late_progress,
            };
            let task = tokio::spawn(async move {
                hub.serve_native(
                    read,
                    write,
                    SshTarget::parse("vm").unwrap(),
                    false,
                    std::future::pending(),
                )
                .await
            });
            let (mut read, mut write) = tokio::io::split(client);
            let budget = ConnectionBudget::default();
            negotiation::client(&mut read, &mut write, &budget)
                .await
                .unwrap();
            loop {
                match tokio::time::timeout(
                    Duration::from_secs(3),
                    splitty_transport::codec::read(&mut read, &budget),
                )
                .await
                .unwrap()
                {
                    Ok(Some(frame)) if frame.kind == Kind::Progress => {}
                    Ok(Some(frame)) => {
                        assert!(!late_progress);
                        assert_eq!(frame.kind, Kind::Ready);
                        break;
                    }
                    Ok(None) | Err(_) => {
                        assert!(late_progress);
                        break;
                    }
                }
            }
            // Reject Ready without acknowledging it, or close after failed
            // final progress. The fixture ignores EOF and requires reaping.
            drop((read, write));
            assert!(tokio::time::timeout(Duration::from_secs(3), task)
                .await
                .unwrap()
                .unwrap()
                .is_err());
            let pid = host.bridge_pid().expect("bridge was acquired");
            assert!(
                !std::process::Command::new("kill")
                    .args(["-0", &pid.to_string()])
                    .stderr(std::process::Stdio::null())
                    .status()
                    .unwrap()
                    .success(),
                "return precedes actual child cleanup"
            );
        }
    }

    async fn json_message(peer: &mut Peer) -> Value {
        let message = tokio::time::timeout(Duration::from_secs(3), peer.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(message.frame.kind, Kind::Text);
        serde_json::from_slice(message.frame.application().unwrap().1).unwrap()
    }

    /// remote-screens, Progress on a native host stream: the steps arrive as
    /// transport progress reports during preparation, and after acceptance
    /// `remote.ready` is the first application message, then the welcome.
    async fn prelude(peer: &mut Peer, phases: &[String], target: &str) {
        let steps: Vec<_> = phases.iter().filter_map(|p| Step::from_name(p)).collect();
        assert!(steps.contains(&Step::Daemon), "{phases:?}");
        assert_eq!(steps.last(), Some(&Step::Bridge), "{phases:?}");
        let ready = json_message(peer).await;
        assert_eq!(
            ready["type"], "remote.ready",
            "no progress repeated as text"
        );
        assert_eq!(ready["target"], target);
        assert_eq!(json_message(peer).await["type"], "mux.welcome");
    }

    #[tokio::test]
    async fn native_host_streams_have_fixed_targets_independent_lifetimes_and_no_hub_authority() {
        let dir = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(dir.path());
        let hub = Arc::new(Hub::new(
            Box::new(host.clone()),
            dir.path().join("config"),
            None,
        ));
        let (mut first, phases, first_task) = open(hub.clone(), "vm1").await;
        prelude(&mut first, &phases, "vm1").await;
        let first_pid = host.bridge_pid().unwrap();
        let (mut second, phases, second_task) = open(hub.clone(), "vm2").await;
        prelude(&mut second, &phases, "vm2").await;
        assert_ne!(first_pid, host.bridge_pid().unwrap());
        first
            .sender
            .json(
                Kind::Request,
                &wire::Request {
                    id: 1,
                    operation: "remote.directory.get".into(),
                    args: serde_json::Map::new(),
                },
            )
            .unwrap();
        assert!(tokio::time::timeout(Duration::from_secs(3), first.recv())
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            first_task.await.unwrap().unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        let resync = json!({"type":"mux.resync"});
        second.sender.json(Kind::Text, &resync).unwrap();
        assert_eq!(
            json_message(&mut second).await,
            resync,
            "the other host remains usable"
        );
        first.shutdown().await;
        second.shutdown().await;
        second_task.await.unwrap().unwrap();
        assert_eq!(
            host.asked()
                .iter()
                .filter(|call| call.starts_with("prepare "))
                .count(),
            2,
            "denied input must never prepare another host"
        );
    }

    /// client-connections, Bounded Delivery. A window is busy while its host
    /// goes on. The relay leaves what has no room with the host.
    #[tokio::test]
    async fn a_busy_window_keeps_its_host_stream() {
        let dir = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(dir.path());
        let hub = Arc::new(Hub::new(Box::new(host), dir.path().join("config"), None));
        let (mut window, phases, task) = open(hub, "vm").await;
        prelude(&mut window, &phases, "vm").await;
        // The scripted host sends each of them back.
        let resync = json!({"type":"mux.resync"});
        let context = window.sender.context();
        let count = queue::QUEUE_ITEMS + 200;
        for _ in 0..count {
            context.room().await;
            window.sender.json(Kind::Text, &resync).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!context.is_closed());
        for _ in 0..count {
            assert_eq!(json_message(&mut window).await, resync);
        }
        window.shutdown().await;
        task.await.unwrap().unwrap();
    }

    /// remote-screens, Remote Screen Reconnect: a host that stands still keeps
    /// its stream. The window learns it within seconds, and when it goes on.
    #[tokio::test]
    async fn a_window_learns_that_its_host_does_not_answer() {
        use nix::sys::signal::{kill, Signal};
        let dir = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(dir.path());
        let hub = Arc::new(Hub::new(
            Box::new(host.clone()),
            dir.path().join("config"),
            None,
        ));
        let (mut window, phases, task) = open(hub, "vm").await;
        prelude(&mut window, &phases, "vm").await;
        let bridge = nix::unistd::Pid::from_raw(host.bridge_pid().unwrap() as i32);
        let report = async |window: &mut Peer| {
            tokio::time::timeout(Duration::from_secs(20), window.recv())
                .await
                .expect("the window is told")
                .map(|m| serde_json::from_slice::<Value>(m.frame.application().unwrap().1).unwrap())
                .unwrap()
        };
        kill(bridge, Signal::SIGSTOP).unwrap();
        let silent = report(&mut window).await;
        kill(bridge, Signal::SIGCONT).unwrap();
        assert_eq!(silent, json!({"type":"remote.silent","silent":true}));
        assert_eq!(
            report(&mut window).await,
            json!({"type":"remote.silent","silent":false})
        );
        // The stream has lasted.
        let resync = json!({"type":"mux.resync"});
        window.sender.json(Kind::Text, &resync).unwrap();
        assert_eq!(json_message(&mut window).await, resync);
        window.shutdown().await;
        task.await.unwrap().unwrap();
    }

    /// What a host's daemon sends, through the scripted bridge.
    async fn host_says(peer: &mut Peer, event: &str) {
        let input = json!({"type":"input","id":"__emit__","data":event});
        peer.sender.json(Kind::Text, &input).unwrap();
        let echoed = json_message(peer).await;
        assert_eq!(echoed, serde_json::from_str::<Value>(event).unwrap());
    }

    /// A `ports.changed` as a daemon writes it, its tag first.
    fn ports(list: &[(u16, &str)]) -> String {
        let ports: Vec<String> = list
            .iter()
            .map(|(port, process)| {
                format!(r#"{{"port":{port},"sessionId":"s1","process":"{process}"}}"#)
            })
            .collect();
        format!(
            r#"{{"type":"ports.changed","id":"e1","timestamp":1,"ports":[{}]}}"#,
            ports.join(",")
        )
    }

    // remote-screens, Automatic Port Forwarding: the hub forwards a port that
    // appears on a host once for all streams of the host, never a paused
    // rule, and nothing while the setting is off.
    #[tokio::test]
    async fn the_hub_forwards_appearing_ports_once_for_all_streams_of_a_host() {
        let dir = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(dir.path());
        let settings = Arc::new(std::sync::RwLock::new(
            splitty_core::config::HomeConfig::default(),
        ));
        settings.write().unwrap().remote.auto_forward_ports = true;
        let hub = Arc::new(
            Hub::new(Box::new(host.clone()), dir.path().join("config"), None)
                .with_settings(settings.clone()),
        );
        let [vite, paused, later] = [(); 3].map(|()| crate::hub::testing::free_port());
        hub.save_forward_with_restore("vm1", paused.into(), None, None, Some(false))
            .await
            .unwrap();
        let (mut first, phases, first_task) = open(hub.clone(), "vm1").await;
        prelude(&mut first, &phases, "vm1").await;
        let (mut second, phases, second_task) = open(hub.clone(), "vm1").await;
        prelude(&mut second, &phases, "vm1").await;
        let forwards = || {
            host.asked()
                .into_iter()
                .filter(|call| call.starts_with("forward "))
                .collect::<Vec<_>>()
        };

        // The first list of each stream is a baseline.
        host_says(&mut first, &ports(&[(22, "sshd")])).await;
        host_says(&mut second, &ports(&[(22, "sshd")])).await;
        let appeared = ports(&[(22, "sshd"), (vite, "vite"), (paused, "api")]);
        host_says(&mut first, &appeared).await;
        host_says(&mut second, &appeared).await;
        tokio::time::timeout(Duration::from_secs(3), async {
            while !hub.forwards().iter().any(|forward| forward.remote == vite) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the appeared port is forwarded");
        assert_eq!(forwards(), [format!("forward vm1 {vite} at {vite}")]);
        assert!(!hub
            .forward_preferences()
            .forwards
            .iter()
            .any(|row| row.enabled));

        // Off: what appears is not forwarded, also not after turning it on.
        settings.write().unwrap().remote.auto_forward_ports = false;
        let off = ports(&[
            (22, "sshd"),
            (vite, "vite"),
            (paused, "api"),
            (later, "ruby"),
        ]);
        host_says(&mut first, &off).await;
        settings.write().unwrap().remote.auto_forward_ports = true;
        host_says(&mut first, &off).await;
        assert_eq!(forwards().len(), 1);

        first.shutdown().await;
        second.shutdown().await;
        first_task.await.unwrap().unwrap();
        second_task.await.unwrap().unwrap();
    }
}

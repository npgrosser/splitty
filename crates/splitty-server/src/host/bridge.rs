//! The host end of `remote-bridge --transport native-v1`. SSH authenticates
//! the owner; only this host resolves the private endpoint of its daemon or of
//! a desktop app that is open on it. Each bridge owns one native client
//! identity, independent of other host connections. One to the daemon also
//! tells its client which desktop apps are open.

#[cfg(all(target_os = "linux", feature = "wsl-agents"))]
mod agents;

use crate::native::{
    client::{Client, Connector},
    relay::{forward, validate_input},
};
use splitty_remote::handshake::OpenDesktop;
use splitty_transport::{admission, negotiation, peer::Peer, queue, wire::Kind};
use std::{io, time::Duration};
use tokio::{sync::mpsc, task::JoinSet, time::MissedTickBehavior};

/// So often the bridge to a daemon asks which desktop apps are open.
const LOOK_FOR_DESKTOPS: Duration = Duration::from_secs(3);

/// Where a bridge leads.
pub enum Service {
    Daemon,
    /// The desktop app of this instance. `device` is what its user sees of the
    /// client, by default the address that the SSH server has seen.
    Desktop {
        instance: String,
        device: Option<String>,
    },
}

#[cfg(unix)]
pub async fn run(service: Service) -> Result<(), String> {
    let (read, write) = (tokio::io::stdin(), tokio::io::stdout());
    let connector = Connector::default();
    let ended = match service {
        Service::Daemon => {
            let info = splitty_core::daemon::read_info_checked()
                .map_err(|e| e.to_string())?
                .filter(|info| splitty_core::daemon::is_running(info.pid))
                .ok_or("No Splitty daemon is running on this host.")?;
            serve(read, write, connector.local(&info), true).await
        }
        Service::Desktop { instance, device } => {
            let device = device.unwrap_or_else(super::client_address);
            serve(read, write, connector.desktop(&instance, &device), false).await
        }
    };
    ended.map_err(|e| e.to_string())
}

#[cfg(not(unix))]
pub async fn run(_service: Service) -> Result<(), String> {
    Err("The native daemon endpoint requires Linux or macOS; use WSL on Windows.".into())
}

/// The open desktop apps, as soon as there are some and whenever they change.
/// Apart from the relay, whose traffic would interrupt the question.
fn watch_desktops(watching: &mut JoinSet<()>) -> mpsc::Receiver<Vec<OpenDesktop>> {
    let (tell, told) = mpsc::channel(1);
    watching.spawn(async move {
        let mut look = tokio::time::interval(LOOK_FOR_DESKTOPS);
        look.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut last = Vec::new();
        loop {
            look.tick().await;
            let open = super::open_desktops().await;
            if open != last {
                last.clone_from(&open);
                if tell.send(open).await.is_err() {
                    return;
                }
            }
        }
    });
    told
}

#[cfg(unix)]
async fn serve<R, W>(
    mut read: R,
    mut write: W,
    connecting: impl std::future::Future<Output = io::Result<Client>>,
    tells_desktops: bool,
) -> io::Result<()>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
    W: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let admission = admission::Admission::global();
    let _carrier = admission.carrier().map_err(io::Error::other)?;
    let opening = admission
        .begin(admission::Assignment::new(
            admission::Backend::new(),
            admission::Domain::new(),
        ))
        .map_err(io::Error::other)?;
    let context = queue::Context::default();
    negotiation::server(&mut read, &mut write, &context.budget).await?;
    let mut daemon = connecting.await?;
    // The verified instance crosses the bridge; the local filesystem path of its
    // endpoint remains local to the host.
    negotiation::offer(&mut read, &mut write, &context.budget, &daemon.ready).await?;
    let _stream = opening.admit().map_err(io::Error::other)?;
    let mut client = Peer::start(read, write, &daemon.ready, context);
    #[cfg(all(target_os = "linux", feature = "wsl-agents"))]
    let mut agents = agents::Agents::default();
    let sender = client.sender.clone();
    let context = sender.context();
    let mut watching = JoinSet::new();
    let mut desktops = tells_desktops.then(|| watch_desktops(&mut watching));
    let mut is_greeted = false;
    let result = async {
        loop {
            tokio::select! {
                incoming = client.recv() => {
                    let Some(message) = incoming else { break; };
                    #[cfg(all(target_os = "linux", feature = "wsl-agents"))]
                    {
                        let action = validate_input(&message.frame, &sender.context().budget, agents.enabled())?;
                        if agents.handle(action, &sender)? { continue; }
                    }
                    #[cfg(not(all(target_os = "linux", feature = "wsl-agents")))]
                    validate_input(&message.frame, &sender.context().budget, false)?;
                    forward(&daemon.sender(), &message.frame)?;
                }
                outgoing = async { context.room().await; daemon.recv().await } => {
                    let Some(message) = outgoing else { break; };
                    if !matches!(message.frame.kind, Kind::Text | Kind::Binary | Kind::Reply) {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected daemon reply"));
                    }
                    is_greeted = true;
                    #[cfg(all(target_os = "linux", feature = "wsl-agents"))]
                    if agents.observe(&message.frame, &sender)? { continue; }
                    forward(&sender, &message.frame)?;
                }
                Some(open) = async { desktops.as_mut()?.recv().await }, if is_greeted => {
                    sender.json(Kind::Text, &serde_json::json!({"type": "host.desktops", "desktops": open}))?;
                }
                result = async {
                    #[cfg(all(target_os = "linux", feature = "wsl-agents"))]
                    { agents.publish(&sender).await }
                    #[cfg(not(all(target_os = "linux", feature = "wsl-agents")))]
                    std::future::pending::<io::Result<()>>().await
                } => result?,
            }
        }
        Ok(())
    }.await;
    #[cfg(all(target_os = "linux", feature = "wsl-agents"))]
    agents.finish().await;
    // Invalid framing remains an error even when the receive queue ended.
    // Both writers/readers finish before their permits are released.
    let (client_result, daemon_result) = tokio::join!(client.finish(), daemon.finish());
    result.and(client_result).and(daemon_result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use splitty_transport::{codec::Frame, wire};
    #[test]
    fn only_ordinary_launches_can_cross_a_negotiated_ssh_bridge() {
        let launch = |expert| {
            Frame::data_json(Kind::Text, wire::Delivery::new(1),
            &serde_json::json!({"type":"mux.op","op":{"type":"new_agent_tab","launch":{"cli":"claude","expert":expert}}})).unwrap()
        };
        assert!(validate_input(&launch(false), &Default::default(), true).is_ok());
        assert!(validate_input(&launch(false), &Default::default(), false).is_err());
        assert!(validate_input(&launch(true), &Default::default(), true).is_err());
    }

    #[test]
    fn agent_control_requires_negotiation_and_rejects_authority_fields() {
        let frame = |value| Frame::data_json(Kind::Text, wire::Delivery::new(1), &value).unwrap();
        let mut control = serde_json::json!({"type":"agent.control","route":1,"input":{"Open":42}});
        let command = frame(control.clone());
        assert!(validate_input(&command, &Default::default(), false).is_err());
        assert!(matches!(
            validate_input(&command, &Default::default(), true),
            Ok(crate::native::relay::Action::Control(1, _))
        ));
        control["target"] = serde_json::json!("another-host");
        assert!(validate_input(&frame(control), &Default::default(), true).is_err());
        let oversized = frame(
            serde_json::json!({"type":"agent.control","route":1,"input":"x".repeat(256 * 1024)}),
        );
        assert!(validate_input(&oversized, &Default::default(), true).is_err());
    }

    #[test]
    fn a_host_stream_cannot_acquire_local_hub_authority() {
        use crate::service::catalog::{Scope, OPERATIONS};
        for description in OPERATIONS
            .iter()
            .filter(|description| description.scope == Scope::LocalHub)
        {
            let args = description
                .arguments
                .iter()
                .filter(|argument| !argument.optional)
                .map(|argument| argument.name)
                .map(|name| {
                    (
                        name.to_owned(),
                        if name == "body" {
                            serde_json::json!({})
                        } else {
                            serde_json::json!("target")
                        },
                    )
                })
                .collect();
            let frame = Frame::data_json(
                Kind::Request,
                wire::Delivery::new(1),
                &wire::Request {
                    id: 1,
                    operation: description.name.into(),
                    args,
                },
            )
            .unwrap();
            assert_eq!(
                validate_input(&frame, &Default::default(), false)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::PermissionDenied,
                "{}",
                description.name
            );
        }
        for operation in ["bootstrap", "proxy", "agent.create"] {
            let frame = Frame::data_json(
                Kind::Request,
                wire::Delivery::new(1),
                &wire::Request {
                    id: 1,
                    operation: operation.into(),
                    args: serde_json::Map::new(),
                },
            )
            .unwrap();
            assert!(
                validate_input(&frame, &Default::default(), false).is_err(),
                "{operation}"
            );
        }
        let frame = Frame::data_json(
            Kind::Request,
            wire::Delivery::new(1),
            &wire::Request {
                id: 1,
                operation: "mux.status".into(),
                args: serde_json::Map::new(),
            },
        )
        .unwrap();
        validate_input(&frame, &Default::default(), false).unwrap();
    }
}

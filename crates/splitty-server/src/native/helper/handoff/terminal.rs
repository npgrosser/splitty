//! An authorized handoff socket carries only a terminal attachment. Use the
//! session dispatcher directly so a workspace connection, its welcome and its
//! API, notification and file channels never exist on this stream.

use crate::native::{busy, invalid};
use splitty_core::protocol::{self, dispatcher::Connection, Request, ServerEvent};
use splitty_transport::{
    admission, negotiation, peer, queue,
    wire::{self, Kind},
};
use std::{io, sync::Arc};
use tokio::net::UnixStream;

/// Covers the CLI's 4 KiB input even when JSON-escaped, and a 32 KiB PTY
/// read including its session header. Enforced before reading a frame body.
const FRAME_BYTES: u32 = 64 * 1024;

pub(super) async fn serve(
    stream: UnixStream,
    state: Arc<crate::service::State>,
    session: String,
) -> io::Result<()> {
    if session.is_empty() || session.len() > u8::MAX as usize {
        return Err(invalid("invalid handoff session"));
    }
    let dispatcher = &state.client_state.dispatcher;
    let selected = dispatcher.backend().get(&session).ok_or_else(denied)?;
    let admission = admission::Admission::global();
    let _carrier = admission.carrier().map_err(busy)?;
    let opening = admission
        .begin(admission::Assignment::new(
            state.client_state.admission.clone(),
            admission::Domain::new(),
        ))
        .map_err(busy)?;
    let context = queue::Context::default();
    let (mut read, mut write) = stream.into_split();
    negotiation::server(&mut read, &mut write, &context.budget).await?;
    let ready = wire::Ready {
        generation: 1,
        instance: state.instance.clone(),
        mux_protocol: protocol::PROTOCOL_VERSION,
        purpose: wire::Purpose::Direct,
        limits: wire::Limits {
            frame_bytes: FRAME_BYTES,
            ..Default::default()
        },
    };
    negotiation::offer(&mut read, &mut write, &context.budget, &ready).await?;
    let _stream = opening.admit().map_err(busy)?;
    let mut peer = peer::Peer::start(read, write, &ready, context.clone());
    let mut connection = dispatcher.new_connection(Arc::new(Output {
        session: session.clone(),
        sender: peer.sender.clone(),
    }));
    connection.mux_managed = true;
    let attached = Attachment(connection);
    peer.sender.data(Kind::Text, br#"{"type":"mux.welcome"}"#)?;
    let mut closing = context.closing();
    let mut started = false;
    while let Some(incoming) = peer.recv().await {
        if incoming.frame.kind != Kind::Text {
            return Err(denied());
        }
        let decoded = incoming.frame.decode_charged::<Command>(&context.budget)?;
        let (command, _lease) = decoded.into_parts();
        let Some(request) = command.request(&session, &mut started)? else {
            break;
        };
        // A stale connection must never start dispatching to a replacement
        // session, even if its identifier happens to be the same.
        let current = dispatcher.backend().get(&session).ok_or_else(denied)?;
        if !Arc::ptr_eq(&selected, &current) {
            return Err(denied());
        }
        tokio::select! { biased;
            _ = closing.wait_for(|closed| *closed) => break,
            _ = attached.0.handle(&request) => {}
        }
    }
    drop(attached);
    peer.shutdown().await;
    Ok(())
}

/// Revocation drops the serving future. Withdraw the size and cancel the
/// dispatcher subscriptions on that path as well as on detach and EOF.
struct Attachment(Connection);

impl Drop for Attachment {
    fn drop(&mut self) {
        self.0.close();
    }
}

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "not a permitted terminal operation",
    )
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Command {
    Activity {
        #[serde(default, rename = "takeover")]
        _takeover: bool,
    },
    Attach {
        id: String,
    },
    Detach {
        id: String,
    },
    Input {
        id: String,
        data: String,
    },
    Resize {
        id: String,
        cols: u16,
        rows: u16,
        #[serde(default)]
        redraw: bool,
    },
}

impl Command {
    fn request(self, session: &str, started: &mut bool) -> io::Result<Option<Request>> {
        let mut request = Request::default();
        let kind = match self {
            // A normal CLI takeover idles every other window, including
            // ones showing private Screens. Only report our own activity.
            Self::Activity { .. } => protocol::MSG_ACTIVITY,
            Self::Attach { id } if id == session && !*started => {
                *started = true;
                protocol::MSG_ATTACH
            }
            Self::Detach { id } if id == session => return Ok(None),
            // The terminal can deliver keystrokes while welcome is in flight.
            Self::Input { id, data } if id == session => {
                request.data = data.into_bytes();
                protocol::MSG_INPUT
            }
            Self::Resize {
                id,
                cols,
                rows,
                redraw,
            } if id == session && *started && cols != 0 && rows != 0 => {
                request.cols = cols;
                request.rows = rows;
                request.redraw = redraw;
                protocol::MSG_RESIZE
            }
            _ => return Err(denied()),
        };
        request.id = session.to_owned();
        request.msg_type = kind.to_owned();
        Ok(Some(request))
    }
}

struct Output {
    session: String,
    sender: peer::Sender,
}

type SendResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

impl protocol::Sender for Output {
    fn delivery_context(&self) -> queue::Context {
        self.sender.context()
    }

    fn close(&self) {
        self.sender.close();
    }

    fn send(&self, event: &ServerEvent) -> SendResult {
        match event {
            ServerEvent::SessionAttached { session_id, .. }
            | ServerEvent::SessionClosed { session_id, .. }
            | ServerEvent::Error {
                session_id: Some(session_id),
                ..
            } if session_id == &self.session => {
                self.sender
                    .json(Kind::Text, event)
                    .inspect_err(|_| self.close())?;
            }
            _ => {}
        }
        Ok(())
    }

    fn send_binary(&self, session_id: &str, data: &[u8]) -> SendResult {
        if session_id != self.session {
            return Err(denied().into());
        }
        let _bytes = self
            .sender
            .context()
            .budget
            .reserve(1 + session_id.len() + data.len(), false)
            .inspect_err(|_| self.close())?;
        let frame = crate::client_session::codec::encode_binary_frame(session_id, data);
        self.sender
            .data(Kind::Binary, &frame)
            .inspect_err(|_| self.close())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{native::client::Connector, service::runtime};
    use serde_json::json;
    use splitty_core::pty::{
        terminal::LocalTerminals,
        testing::{pty_available, sh_opts},
        Backend,
    };

    #[test]
    fn only_a_single_scoped_terminal_can_be_controlled() {
        let request = |text, mut started| {
            serde_json::from_str::<Command>(text)
                .map_err(|_| denied())?
                .request("kept", &mut started)
        };
        for text in [
            r#"{"type":"mux.op"}"#,
            r#"{"type":"close","id":"kept"}"#,
            r#"{"type":"attach","id":"other"}"#,
            r#"{"type":"attach","id":"kept","terminalState":true}"#,
            r#"{"type":"input","id":"kept","id":"other","data":"x"}"#,
            r#"{"type":"input","id":"other","data":"x"}"#,
            r#"{"type":"resize","id":"other","cols":80,"rows":24}"#,
            r#"{"type":"detach","id":"other"}"#,
        ] {
            assert!(request(text, false).is_err(), "{text}");
            assert!(request(text, true).is_err(), "{text}");
        }
        let attach = r#"{"type":"attach","id":"kept"}"#;
        assert!(request(attach, false).is_ok());
        assert!(request(attach, true).is_err());
        assert!(
            !request(r#"{"type":"activity","takeover":true}"#, false)
                .unwrap()
                .unwrap()
                .takeover
        );
    }

    #[tokio::test]
    async fn a_brokered_attach_streams_only_the_selected_pty_and_leaves_it_running() {
        if !pty_available() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let runtime = runtime::build_in(
            "embedded",
            None,
            Arc::new(LocalTerminals),
            &directory.path().join("control.sock"),
            runtime::Home {
                config_dir: directory.path().join("config"),
                ssh_dir: None,
                connector: Box::new(crate::hub::testing::ScriptedHost::new(directory.path())),
            },
        );
        // Manager::create resolves a shell profile and replaces shell_args.
        // Launch a deterministic command for each test terminal instead.
        let program = |id, script: &str| {
            let mut opts = sh_opts(id, "");
            opts.dir = directory.path().to_string_lossy().into_owned();
            runtime
                .pty
                .create_program(opts, vec!["/bin/sh".into(), "-c".into(), script.into()])
        };
        let kept = program(
            "kept",
            "stty -echo; read x; stty size; printf 'got:%s' \"$x\"; read y",
        )
        .await
        .unwrap();
        let private = program("private", "printf secret; read x").await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            let (socket, server) = UnixStream::pair().unwrap();
            let task = tokio::spawn(serve(server, runtime.state.clone(), "kept".into()));
            let mut client = Connector::isolated().handoff(socket).await.unwrap();
            let welcome = client
                .recv()
                .await
                .unwrap()
                .frame
                .decode::<serde_json::Value>()
                .unwrap();
            assert_eq!(welcome, json!({"type": "mux.welcome"}));
            let sender = client.sender();
            for message in [
                json!({"type":"activity","takeover":true}),
                json!({"type":"attach","id":"kept"}),
                json!({"type":"resize","id":"kept","cols":103,"rows":32}),
                json!({"type":"input","id":"kept","data":"value\n"}),
            ] {
                sender.json(Kind::Text, &message).unwrap();
            }
            let mut output = Vec::new();
            let mut attached = false;
            while !String::from_utf8_lossy(&output).contains("got:value") {
                let frame = client.recv().await.unwrap();
                let bytes = frame.frame.application().unwrap().1;
                match frame.frame.kind {
                    Kind::Binary => {
                        let (id, data) =
                            crate::client_session::codec::decode_binary_frame(bytes).unwrap();
                        assert_eq!(id, "kept");
                        output.extend_from_slice(data);
                    }
                    Kind::Text => {
                        let event: serde_json::Value = serde_json::from_slice(bytes).unwrap();
                        assert_eq!(event["type"], "attached");
                        assert_eq!(event["sessionId"], "kept");
                        attached = true;
                    }
                    _ => panic!("unexpected handoff event"),
                }
            }
            assert!(attached);
            let output = String::from_utf8_lossy(&output);
            assert!(output.contains("32 103"), "{output}");
            assert!(!output.contains("secret"));
            assert!(runtime
                .state
                .client_state
                .clients
                .lock()
                .unwrap()
                .is_empty());
            sender
                .json(
                    Kind::Text,
                    &json!({"type":"input","id":"private","data":"forbidden\n"}),
                )
                .unwrap();
            assert_eq!(
                task.await.unwrap().unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            assert!(client.recv().await.is_none());
            client.shutdown().await;
            assert_eq!(kept.size(), Some((103, 32)));

            // A new connection can use a larger size. Revocation cancels the
            // serving future while the peer is still attached and reading.
            let (socket, server) = UnixStream::pair().unwrap();
            let task = tokio::spawn(serve(server, runtime.state.clone(), "kept".into()));
            let mut client = Connector::isolated().handoff(socket).await.unwrap();
            let sender = client.sender();
            sender
                .json(Kind::Text, &json!({"type":"attach","id":"kept"}))
                .unwrap();
            sender
                .json(
                    Kind::Text,
                    &json!({"type":"resize","id":"kept","cols":120,"rows":40}),
                )
                .unwrap();
            while kept.size() != Some((120, 40)) {
                tokio::task::yield_now().await;
            }
            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
            while client.recv().await.is_some() {}
            client.shutdown().await;
            assert!(!*kept.done().borrow());
            assert!(!*private.done().borrow());
        })
        .await
        .unwrap();
        runtime.close().await.unwrap();
    }
}

//! An app owns one embedded runtime, independently of its documents. The
//! inherited owner pipe carries bounded native substreams; there is no listener
//! or filesystem endpoint for these client connections. Only this launcher
//! carrier accepts opens; assigned daemon/host streams retain their own roles.
use crate::native;
use serde::{Deserialize, Serialize};
use splitty_transport::{
    admission,
    budget::Charged,
    negotiation,
    peer::{Incoming, Peer},
    queue,
    wire::{self, Kind},
};
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::Arc,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc,
    task::JoinSet,
};

pub const CHUNK_BYTES: usize = 64 * 1024;
const STREAMS: usize = 32;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum Command {
    Open {
        id: u32,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        update: bool,
    },
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Closed<'a> {
    r#type: &'static str,
    id: u32,
    message: &'a str,
    retryable: bool,
}
struct Stream {
    input: mpsc::Sender<Charged<Incoming>>,
    context: queue::Context,
    routing: queue::Context,
}
impl Stream {
    fn close(&self) {
        self.context.close();
        self.routing.close();
    }
}

/// An app that is gone. What it had open is closed, but may take a moment to
/// end, as the connection to a host that does not answer.
pub(super) struct Gone {
    /// Whether the app has said that it quits.
    pub quits: bool,
    result: io::Result<()>,
    streams: JoinSet<(u32, io::Result<()>)>,
}
impl Gone {
    /// Joins what the app had open. How its connection has ended.
    pub async fn finish(mut self) -> io::Result<()> {
        let ended = async { while self.streams.join_next().await.is_some() {} };
        let ended = tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, ended).await;
        if ended.is_err() {
            self.streams.shutdown().await;
        }
        self.result
    }
}

pub async fn embedded<R, W>(
    mut read: R,
    mut write: W,
    shutdown: impl std::future::Future<Output = ()>,
) -> io::Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let admission = admission::Admission::global();
    let _carrier = admission.carrier().map_err(native::busy)?;
    let context = queue::Context::default().local();
    negotiation::server(&mut read, &mut write, &context.budget).await?;
    #[cfg(unix)]
    let control_path = crate::control::socket_path();
    #[cfg(not(unix))]
    let control_path = std::path::PathBuf::new();
    let runtime = crate::service::runtime::build(
        "embedded",
        None,
        Arc::new(splitty_core::pty::terminal::LocalTerminals),
        &control_path,
    );
    #[cfg(unix)]
    let control = crate::control::spawn_at(runtime.state.clone(), control_path);
    let gone = negotiated(read, write, context, runtime.state.clone(), shutdown, None).await;
    let result = match gone {
        Ok(gone) => gone.finish().await,
        Err(error) => Err(error),
    };
    let cleanup = runtime.close().await;
    #[cfg(unix)]
    control.shutdown();
    cleanup.and(result)
}

/// Serves an app until it is gone.
#[cfg(unix)]
pub(super) async fn attach_desktop(
    stream: tokio::net::UnixStream,
    state: Arc<crate::service::State>,
    active: tokio::sync::oneshot::Sender<()>,
) -> io::Result<Gone> {
    let admission = admission::Admission::global();
    let _carrier = admission.carrier().map_err(native::busy)?;
    let context = queue::Context::default().local();
    let (mut read, mut write) = stream.into_split();
    negotiation::server(&mut read, &mut write, &context.budget).await?;
    negotiated(
        read,
        write,
        context,
        state,
        std::future::pending(),
        Some(active),
    )
    .await
}

async fn negotiated(
    mut read: impl AsyncRead + Unpin + Send + 'static,
    mut write: impl AsyncWrite + Unpin + Send + 'static,
    context: queue::Context,
    state: Arc<crate::service::State>,
    shutdown: impl std::future::Future<Output = ()>,
    active: Option<tokio::sync::oneshot::Sender<()>>,
) -> io::Result<Gone> {
    let ready = wire::Ready {
        generation: 1,
        instance: state.instance.clone(),
        mux_protocol: splitty_core::protocol::PROTOCOL_VERSION,
        purpose: wire::Purpose::Owner,
        limits: wire::Limits {
            frame_bytes: (CHUNK_BYTES + 4 + wire::HEADER_BYTES + wire::DELIVERY_BYTES) as u32,
            ..wire::Limits::default()
        },
    };
    negotiation::offer(&mut read, &mut write, &context.budget, &ready).await?;
    let peer = Peer::start(read, write, &ready, context);
    if let Some(active) = active {
        let _ = active.send(());
    }
    Ok(serve(peer, state, shutdown).await)
}

async fn serve(
    mut peer: Peer,
    state: Arc<crate::service::State>,
    shutdown: impl std::future::Future<Output = ()>,
) -> Gone {
    let mut streams = HashMap::<u32, Stream>::new();
    let mut tasks = JoinSet::new();
    let domain = admission::Domain::new();
    state.hub.next_application();
    let admission = admission::Admission::global();
    let mut last_id = 0;
    let mut cancelled = HashSet::new();
    tokio::pin!(shutdown);
    let result = async {
        loop {
            tokio::select! { biased;
                _ = &mut shutdown => break,
                completed = tasks.join_next(), if !tasks.is_empty() => {
                    let (id, result): (u32, io::Result<()>) = completed.expect("running stream").map_err(io::Error::other)?;
                    streams.remove(&id);
                    peer.sender.json(Kind::Text, &Closed { r#type: "closed", id,
                        retryable: result.is_err(),
                        message: if result.is_ok() { "stream closed" } else { "stream ended" } })?;
                }
                message = peer.recv() => {
                    let Some(message) = message else { break; };
                    match message.frame.kind {
                        Kind::Text => {
                            if message.frame.application()?.1.len() > 4096 { return Err(native::invalid("owner command exceeds limit")); }
                            let (command, _decoded) = message.frame.decode_charged::<Command>(&peer.sender.context().budget)?.into_parts();
                            match command {
                                Command::Open { id, target, update } => {
                                    if id == 0 || id <= last_id { return Err(native::invalid("owner stream ids must increase")); }
                                    last_id = id;
                                    let was_cancelled = cancelled.remove(&id);
                                    cancelled.retain(|cancelled| *cancelled > id);
                                    if was_cancelled {
                                        peer.sender.json(Kind::Text, &Closed { r#type: "closed", id, message: "stream cancelled before opening", retryable: false })?;
                                        continue;
                                    }
                                    let target = match target.map(|target| splitty_remote::ssh::SshTarget::address(&target)).transpose() {
                                        Ok(target) if !update || target.is_some() => target,
                                        _ => { peer.sender.json(Kind::Text, &Closed { r#type: "closed", id, message: "invalid owner host target", retryable: false })?; continue; }
                                    };
                                    let resources = (|| {
                                        if streams.len() >= STREAMS { return Err(admission::Refused::Full.into()); }
                                        let carrier = admission.carrier()?;
                                        let opening = admission.begin(admission::Assignment::new(state.client_state.admission.clone(), domain.clone()))?;
                                        let context = queue::Context::default().local();
                                        // Two duplex ring buffers plus one outgoing read scratch buffer.
                                        let buffers = context.budget.reserve(CHUNK_BYTES * 3 + 4, false).map_err(native::busy)?;
                                        Ok::<_, io::Error>((carrier, opening, context, buffers))
                                    })();
                                    let (carrier, opening, context, buffers) = match resources {
                                        Ok(resources) => resources,
                                        // The owner knows this one by its text and tries again.
                                        Err(error) => { peer.sender.json(Kind::Text, &Closed { r#type: "closed", id, message: &error.to_string(), retryable: true })?; continue; }
                                    };
                                    let (input, incoming) = mpsc::channel(2);
                                    let (service, relay) = tokio::io::duplex(CHUNK_BYTES);
                                    // Service EOF drains its final typed failure before the
                                    // carrier announces closure. Explicit cancellation instead
                                    // revokes both halves immediately.
                                    let routing = queue::Context::new(context.budget.clone());
                                    streams.insert(id, Stream { input, context: context.clone(), routing: routing.clone() });
                                    let sender = peer.sender.clone(); let state = state.clone(); let domain = domain.clone();
                                    tasks.spawn(async move {
                                        let _buffers = buffers;
                                        let (mut read, mut write) = tokio::io::split(service);
                                        let serving = async {
                                            let mut closing = context.closing();
                                            tokio::select! { biased;
                                                _ = closing.wait_for(|closed| *closed) => return Ok(()),
                                                result = negotiation::server(&mut read, &mut write, &context.budget) => result?,
                                            }
                                            if let Some(target) = target {
                                                state.hub.serve_native_accepted((read, write), target, update,
                                                    async { let _ = closing.wait_for(|closed| *closed).await; },
                                                    (context.clone(), carrier, Some(opening))).await
                                            } else {
                                                native::serve_ready(read, write, state,
                                                    native::Assignment { domain, ..native::Assignment::default() },
                                                    context.clone(), opening, carrier).await
                                            }
                                        };
                                        let serving = async { let result = serving.await; context.close(); result };
                                        let relaying = async {
                                            let result = relay_stream(id, relay, incoming, sender, routing).await;
                                            context.close(); result
                                        };
                                        let (served, relayed) = tokio::join!(serving, relaying);
                                        (id, served.and(relayed))
                                    });
                                }
                            }
                        }
                        Kind::Binary => {
                            let bytes = message.frame.application()?.1;
                            if bytes.len() <= 4 || bytes.len() > CHUNK_BYTES + 4 { return Err(native::invalid("invalid owner stream chunk")); }
                            let id = u32::from_be_bytes(bytes[..4].try_into().expect("checked length"));
                            if id == 0 || id > last_id { return Err(native::invalid("unknown owner stream")); }
                            if let Some(stream) = streams.get(&id) {
                                // One frozen stream cannot hold the owner's reader. Its own
                                // ordered input is revoked, not silently truncated and resumed.
                                if stream.input.try_send(message).is_err() { stream.close(); }
                            }
                        }
                        Kind::Cancel => {
                            // Closing a substream uses reserved control capacity,
                            // even when all owner data receipts are outstanding.
                            let cancel = message.frame.decode_control::<wire::Cancel>(&peer.sender.context().budget)?;
                            if cancel.id == 0 { return Err(native::invalid("invalid owner cancellation")); }
                            if cancel.id > last_id {
                                // Reserved controls may overtake the queued Open.
                                // Retain at most one tombstone per possible stream.
                                if !cancelled.contains(&cancel.id) && cancelled.len() >= STREAMS { return Err(native::busy("owner cancellation capacity exhausted")); }
                                cancelled.insert(cancel.id);
                            } else if let Some(stream) = streams.get(&cancel.id) { stream.close(); }
                        }
                        _ => return Err(native::invalid("unsupported owner carrier operation")),
                    }
                }
            }
        }
        Ok(())
    }.await;
    let last_word = peer.closed_reason();
    let quits = last_word.is_some_and(|word| word.code == wire::CloseCode::Closed);
    for stream in streams.values() {
        stream.close();
    }
    peer.shutdown().await;
    Gone {
        quits,
        result,
        streams: tasks,
    }
}

async fn relay_stream(
    id: u32,
    relay: tokio::io::DuplexStream,
    mut incoming: mpsc::Receiver<Charged<Incoming>>,
    sender: splitty_transport::peer::Sender,
    context: queue::Context,
) -> io::Result<()> {
    let (mut read, mut write) = tokio::io::split(relay);
    let mut closing = context.closing();
    let input = async {
        while let Some(message) = incoming.recv().await {
            let bytes = message.frame.application()?.1;
            write.write_all(&bytes[4..]).await?;
            // Drop the outer receipt only after its bytes reached the bounded
            // inner ring buffer, whose allocation has its own retained lease.
        }
        Ok::<_, io::Error>(())
    };
    let output = async {
        let mut bytes = vec![0; CHUNK_BYTES + 4];
        bytes[..4].copy_from_slice(&id.to_be_bytes());
        loop {
            let length = read.read(&mut bytes[4..]).await?;
            if length == 0 {
                break;
            }
            // Without a deadline: the app is on this machine, so its silence
            // means that it stands still.
            sender
                .data_confirmed(Kind::Binary, &bytes[..length + 4])?
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "owner carrier closed"))?;
        }
        Ok::<_, io::Error>(())
    };
    let result = tokio::select! { biased;
        _ = closing.wait_for(|closed| *closed) => Ok(()),
        result = input => result,
        result = output => result,
    };
    context.close();
    result
}

/// The application's end of a connection.
#[cfg(all(test, unix))]
pub(super) async fn test_application(io: impl AsyncRead + AsyncWrite + Send + 'static) -> Peer {
    let context = queue::Context::default().local();
    let (mut read, mut write) = tokio::io::split(io);
    negotiation::client(&mut read, &mut write, &context.budget)
        .await
        .unwrap();
    let expected = negotiation::Expected {
        instance: None,
        purpose: &wire::Purpose::Owner,
        mux_protocol: splitty_core::protocol::PROTOCOL_VERSION,
        preparation: wire::HANDSHAKE_TIMEOUT,
    };
    let ready = negotiation::accept(&mut read, &mut write, &context.budget, expected, |_| {})
        .await
        .unwrap();
    Peer::start(read, write, &ready, context)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn peers() -> (Peer, Peer) {
        let ready = wire::Ready {
            generation: 1,
            instance: "a".repeat(32),
            mux_protocol: 1,
            purpose: wire::Purpose::Owner,
            limits: wire::Limits::default(),
        };
        let (a, b) = tokio::io::duplex(CHUNK_BYTES);
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        (
            Peer::start(ar, aw, &ready, queue::Context::default()),
            Peer::start(br, bw, &ready, queue::Context::default()),
        )
    }
    /// The process between the app and its service stands still for ten
    /// minutes, as in a machine that is out of memory. Ending the link would
    /// end the terminals. In-process: the service side is the real one, and a
    /// byte copy that can be halted takes the place of the process.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_desktop_keeps_its_service_while_the_link_stands_still() {
        use std::time::Duration;
        async fn copy(
            mut from: impl AsyncRead + Unpin,
            mut to: impl AsyncWrite + Unpin,
            mut runs: tokio::sync::watch::Receiver<bool>,
        ) {
            let mut bytes = vec![0; 4096];
            while let Ok(length @ 1..) = from.read(&mut bytes).await {
                let _ = runs.wait_for(|runs| *runs).await;
                if to.write_all(&bytes[..length]).await.is_err() {
                    break;
                }
            }
        }
        let expected = negotiation::Expected {
            instance: None,
            purpose: &wire::Purpose::Direct,
            mux_protocol: splitty_core::protocol::PROTOCOL_VERSION,
            preparation: wire::HANDSHAKE_TIMEOUT,
        };
        let directory = tempfile::tempdir().unwrap();
        let runtime = crate::service::runtime::build(
            "embedded",
            None,
            Arc::new(splitty_core::pty::terminal::LocalTerminals),
            &directory.path().join("control.sock"),
        );
        let (service, link) = tokio::net::UnixStream::pair().unwrap();
        let (app, end) = tokio::io::duplex(CHUNK_BYTES);
        let (runs, halted) = tokio::sync::watch::channel(true);
        let (from_app, to_app) = tokio::io::split(end);
        let (from_service, to_service) = link.into_split();
        let mut tasks = JoinSet::new();
        tasks.spawn(copy(from_app, to_service, halted.clone()));
        tasks.spawn(copy(from_service, to_app, halted));
        let (active, _started) = tokio::sync::oneshot::channel();
        let serving = tokio::spawn(attach_desktop(service, runtime.state.clone(), active));

        // The app's end: the carrier, and one stream of the service in it.
        let mut carrier = test_application(app).await;
        carrier
            .sender
            .json(Kind::Text, &serde_json::json!({"type": "open", "id": 1}))
            .unwrap();
        let (stream, relay) = tokio::io::duplex(CHUNK_BYTES);
        let (input, incoming) = mpsc::channel(2);
        let local = || queue::Context::default().local();
        tasks.spawn({
            let relaying = relay_stream(1, relay, incoming, carrier.sender.clone(), local());
            async move {
                let _ = relaying.await;
            }
        });
        tasks.spawn(async move {
            while let Some(message) = carrier.recv().await {
                if message.frame.kind == Kind::Binary && input.send(message).await.is_err() {
                    break;
                }
            }
        });
        let context = local();
        let (mut read, mut write) = tokio::io::split(stream);
        negotiation::client(&mut read, &mut write, &context.budget)
            .await
            .unwrap();
        let ready = negotiation::accept(&mut read, &mut write, &context.budget, expected, |_| {})
            .await
            .unwrap();
        let mut client = Peer::start(read, write, &ready, context);
        let welcome = client.recv().await.expect("welcome");
        assert_eq!(welcome.frame.kind, Kind::Text);
        drop(welcome);

        tokio::time::pause();
        runs.send_replace(false);
        tokio::time::sleep(Duration::from_secs(600)).await;
        assert!(!serving.is_finished(), "the service gave up its desktop");
        let clients = || runtime.state.client_state.clients.lock().unwrap().len();
        assert_eq!(clients(), 1, "the service gave up the stream");
        runs.send_replace(true);
        client
            .sender
            .json(
                Kind::Text,
                &serde_json::json!({"type": "mux.workspace_resync"}),
            )
            .unwrap();
        let answered = async {
            loop {
                let message = client.recv().await.expect("a living stream");
                let text = message.frame.application().unwrap().1;
                if text.starts_with(br#"{"type":"mux.workspace_snapshot""#) {
                    break;
                }
            }
        };
        let answered = tokio::time::timeout(Duration::from_secs(30), answered);
        answered.await.expect("the service goes on");

        client.shutdown().await;
        tasks.shutdown().await;
        let _ = serving.await;
        runtime.close().await.unwrap();
    }
    #[tokio::test]
    async fn service_eof_drains_final_bytes_before_stream_closure() {
        let (owner, mut consumer) = peers();
        let context = queue::Context::default();
        let (mut service, relay) = tokio::io::duplex(CHUNK_BYTES);
        let (_input, incoming) = mpsc::channel(2);
        let relaying = tokio::spawn(relay_stream(
            7,
            relay,
            incoming,
            owner.sender.clone(),
            context,
        ));
        // Includes a split second chunk and non-UTF-8; a final typed failure
        // uses the same drain path as these bytes after its service returns.
        let expected: Vec<_> = (0..CHUNK_BYTES + 17).map(|index| index as u8).collect();
        let bytes = expected.clone();
        let writing = tokio::spawn(async move {
            service.write_all(&bytes).await.unwrap();
            service.shutdown().await.unwrap();
        });
        let mut received = Vec::new();
        while received.len() < expected.len() {
            let message = tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, consumer.recv())
                .await
                .unwrap()
                .unwrap();
            let bytes = message.frame.application().unwrap().1;
            assert_eq!(&bytes[..4], &7_u32.to_be_bytes());
            received.extend_from_slice(&bytes[4..]);
        }
        assert_eq!(received, expected);
        writing.await.unwrap();
        tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, relaying)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        owner.shutdown().await;
        consumer.shutdown().await;
    }
    #[tokio::test]
    async fn unconsumed_stream_does_not_block_another_stream_or_its_cancellation() {
        let (owner, mut consumer) = peers();
        let first = queue::Context::default();
        let second = queue::Context::default();
        let (mut a, ar) = tokio::io::duplex(CHUNK_BYTES);
        let (mut b, br) = tokio::io::duplex(CHUNK_BYTES);
        let (_at, ai) = mpsc::channel(2);
        let (_bt, bi) = mpsc::channel(2);
        let a_task = tokio::spawn(relay_stream(1, ar, ai, owner.sender.clone(), first.clone()));
        let b_task = tokio::spawn(relay_stream(2, br, bi, owner.sender.clone(), second));
        a.write_all(b"held").await.unwrap();
        let held = consumer.recv().await.unwrap();
        b.write_all(b"independent").await.unwrap();
        b.shutdown().await.unwrap();
        let delivered = tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, consumer.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            delivered.frame.application().unwrap().1,
            b"\0\0\0\x02independent"
        );
        drop(delivered);
        tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, b_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        first.close();
        tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, a_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(!owner.sender.context().is_closed());
        drop(held);
        owner.shutdown().await;
        consumer.shutdown().await;
    }
    #[test]
    fn owner_commands_have_no_renderer_selected_authority_fields() {
        for invalid in [
            r#"{"type":"open","id":1,"role":"main"}"#,
            r#"{"type":"open","id":1,"url":"http://127.0.0.1:80"}"#,
            r#"{"type":"open","id":1,"path":"/tmp/client.sock"}"#,
            r#"{"type":"open","id":1,"command":"ssh vm"}"#,
        ] {
            assert!(serde_json::from_str::<Command>(invalid).is_err());
        }
        assert!(serde_json::from_str::<Command>(
            r#"{"type":"open","id":1,"target":"vm","update":false}"#
        )
        .is_ok());
    }
}

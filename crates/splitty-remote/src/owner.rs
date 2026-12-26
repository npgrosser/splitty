//! App-owned embedded helper with independently negotiated document streams.
use crate::{bridge::NativeBridge, ssh::SshTarget};
use serde::{Deserialize, Serialize};
use splitty_transport::{
    admission,
    budget::Charged,
    negotiation,
    peer::{Incoming, Peer, Sender},
    queue,
    wire::{self, Kind},
};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, OnceLock},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::{mpsc, watch},
    task::JoinHandle,
};

const CHUNK: usize = 64 * 1024;
fn broken() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "embedded owner closed")
}
struct Route {
    input: mpsc::Sender<Charged<Incoming>>,
    context: queue::Context,
    released: watch::Sender<bool>,
    /// Why the helper has not begun with it.
    refused: Arc<OnceLock<String>>,
    _capacity: Arc<Mutex<Capacity>>,
}
struct Capacity {
    opening: Option<admission::Opening>,
    stream: Option<admission::Stream>,
}
#[derive(Default)]
struct Routes {
    next: u32,
    streams: HashMap<u32, Route>,
}
type CleanupResult = Result<(), (io::ErrorKind, String)>;

/// One helper and runtime, shared across document replacement.
pub struct Owner {
    sender: Sender,
    mux: u32,
    pid: Option<u32>,
    routes: Arc<Mutex<Routes>>,
    assignment: admission::Assignment,
    exited: watch::Receiver<bool>,
    completion: Arc<Mutex<Option<CleanupResult>>>,
}
impl Owner {
    pub async fn spawn(command: Command, expected_mux: u32) -> io::Result<Arc<Self>> {
        Self::spawn_context(command, expected_mux, queue::Context::default()).await
    }
    /// Cancellation during preparation returns only after the owned child is reaped.
    pub async fn spawn_context(
        command: Command,
        expected_mux: u32,
        context: queue::Context,
    ) -> io::Result<Arc<Self>> {
        let assignment =
            admission::Assignment::new(admission::Backend::new(), admission::Domain::new());
        let admission = admission::Admission::global();
        let capacity = (
            admission.carrier().map_err(io::Error::other)?,
            admission
                .begin(admission::Assignment::new(
                    admission::Backend::new(),
                    admission::Domain::new(),
                ))
                .map_err(io::Error::other)?,
        );
        let bridge = NativeBridge::spawn_context(
            command,
            capacity,
            negotiation::Expected {
                instance: None,
                purpose: &wire::Purpose::Owner,
                mux_protocol: expected_mux,
                preparation: wire::HANDSHAKE_TIMEOUT,
            },
            context,
            |_| {},
        )
        .await?;
        Ok(Self::start(bridge, expected_mux, assignment))
    }
    fn start(bridge: NativeBridge, mux: u32, assignment: admission::Assignment) -> Arc<Self> {
        let pid = bridge.id();
        let sender = bridge.sender();
        let routes = Arc::new(Mutex::new(Routes::default()));
        let (exited, exit) = watch::channel(false);
        let completion = Arc::new(Mutex::new(None));
        let owner = Arc::new(Self {
            sender,
            mux,
            pid,
            routes: routes.clone(),
            assignment,
            exited: exit,
            completion: completion.clone(),
        });
        tokio::spawn(async move {
            let mut bridge = bridge;
            let mut routing = Ok(());
            while let Some(message) = bridge.recv().await {
                if let Err(error) = route(&routes, message, &bridge.sender().context().budget) {
                    routing = Err(error);
                    break;
                }
            }
            // Cleanup evidence is helper exit, never just a lost carrier.
            let (transport, ended) = bridge.finish().await;
            let result = routing.and(transport).and_then(|()| {
                if ended.forced { return Err(io::Error::other("owned helper required forced termination; graceful backend cleanup is unconfirmed")); }
                ended.status.and_then(|status| {
                    if status.success() {
                        Ok(())
                    } else {
                        Err(io::Error::other(format!(
                            "The helper process stopped ({status})"
                        )))
                    }
                })
            });
            *completion.lock().expect("owner completion") =
                Some(result.map_err(|error| (error.kind(), error.to_string())));
            for (_, stream) in routes.lock().expect("owner routes").streams.drain() {
                stream.context.close();
                stream.released.send_replace(true);
            }
            exited.send_replace(true);
        });
        owner
    }
    /// Owned helper identity, retained for lifecycle diagnostics after exit.
    pub fn id(&self) -> Option<u32> {
        self.pid
    }
    /// Bytes currently retained by the physical carrier's bounded budget.
    pub fn retained_bytes(&self) -> usize {
        self.sender.context().budget.used()
    }
    /// Streams still awaiting helper cleanup confirmation.
    pub fn stream_count(&self) -> usize {
        self.routes.lock().expect("owner routes").streams.len()
    }
    pub fn is_closed(&self) -> bool {
        self.sender.context().is_closed()
    }
    /// The app ends. Until then a helper that stands still is waited for,
    /// since its end would be that of every terminal. From now on it has a
    /// moment for all that is still open, whatever that waits for. Then the
    /// supervisor ends it.
    pub fn end_soon(&self) {
        let sender = self.sender.clone();
        tokio::spawn(async move {
            tokio::time::sleep(wire::HANDSHAKE_TIMEOUT).await;
            sender.close();
        });
    }
    /// Close the carrier and wait for the owned helper to be reaped. Dropping
    /// this wait leaves the supervisor running with its worker/admission slots.
    pub async fn close(&self) {
        self.sender.close();
        let mut exited = self.exited.clone();
        let _ = exited.wait_for(|done| *done).await;
    }
    /// Join the same owned cleanup as `close`, additionally reporting whether
    /// transport shutdown and the observed helper exit succeeded. A killed
    /// bridge is never evidence of graceful backend cleanup.
    pub async fn close_result(&self) -> io::Result<()> {
        self.close().await;
        match self.completion.lock().expect("owner completion").as_ref() {
            Some(Ok(())) => Ok(()),
            Some(Err((kind, message))) => Err(io::Error::new(*kind, message.clone())),
            None => Err(io::Error::other("owned helper cleanup was not observed")),
        }
    }
    /// The same because the app quits. The helper hears of that first, since it
    /// waits for another app where this one is merely gone.
    pub async fn quit(&self) -> io::Result<()> {
        let word = wire::Closed {
            code: wire::CloseCode::Closed,
            message: "The application has quit".into(),
            retryable: false,
        };
        // Closing drops what has not been written.
        let word = self.sender.control(Kind::Closed, &word);
        if let Ok(written) = word.and_then(|()| self.sender.flush()) {
            let _ = tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, written).await;
        }
        self.close_result().await
    }
    pub async fn open_context(
        &self,
        target: Option<SshTarget>,
        update: bool,
        context: queue::Context,
        progress: impl FnMut(Charged<wire::Progress>),
    ) -> io::Result<Connection> {
        let progress = tokio::sync::Mutex::new(progress);
        admission::retry_opening(&context, || async {
            // Attempts follow each other, so it is always free.
            let mut progress = progress.lock().await;
            self.open_once(target.clone(), update, context.clone(), &mut *progress)
                .await
        })
        .await
    }
    async fn open_once(
        &self,
        target: Option<SshTarget>,
        update: bool,
        context: queue::Context,
        progress: impl FnMut(Charged<wire::Progress>),
    ) -> io::Result<Connection> {
        if self.is_closed() || context.is_closed() {
            return Err(broken());
        }
        if target
            .as_ref()
            .is_some_and(|target| target.as_str().len() > 4096)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "owner host target exceeds limit",
            ));
        }
        if update && target.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "update requires host",
            ));
        }
        let opening = admission::Admission::global().begin(self.assignment.clone())?;
        let capacity = Arc::new(Mutex::new(Capacity {
            opening: Some(opening),
            stream: None,
        }));
        let buffers = context
            .budget
            .reserve(CHUNK * 3 + 4, false)
            .map_err(io::Error::other)?;
        let (service, relay) = tokio::io::duplex(CHUNK);
        let (input, incoming) = mpsc::channel(2);
        let (released, release) = watch::channel(false);
        let mut stream_context = context.child().local();
        if context.is_watched() {
            stream_context = stream_context.watched();
        }
        let refused = Arc::new(OnceLock::new());
        let id = {
            let mut routes = self.routes.lock().expect("owner routes");
            if self.is_closed() || routes.streams.len() >= 32 {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "owner stream capacity exhausted",
                ));
            }
            let id = routes
                .next
                .checked_add(1)
                .ok_or_else(|| io::Error::other("owner stream ids exhausted"))?;
            #[derive(Serialize)]
            struct Open<'a> {
                r#type: &'static str,
                id: u32,
                target: Option<&'a str>,
                update: bool,
            }
            let command = Open {
                r#type: "open",
                id,
                target: target.as_ref().map(SshTarget::as_str),
                update,
            };
            if serde_json::to_vec(&command)?.len() > 4096 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "owner command exceeds limit",
                ));
            }
            self.sender.json(Kind::Text, &command)?;
            routes.next = id;
            routes.streams.insert(
                id,
                Route {
                    input,
                    context: stream_context.clone(),
                    released,
                    refused: refused.clone(),
                    _capacity: capacity.clone(),
                },
            );
            id
        };
        let sender = self.sender.clone();
        let relay_context = stream_context.clone();
        let relay = tokio::spawn(async move {
            let _buffers = buffers;
            if relay_stream(
                id,
                relay,
                incoming,
                sender.clone(),
                relay_context.clone(),
                context,
            )
            .await
            .is_err()
            {
                relay_context.close();
            }
            if sender
                .control(
                    Kind::Cancel,
                    &wire::Cancel {
                        generation: sender.generation(),
                        id,
                    },
                )
                .is_err()
            {
                sender.close();
            }
        });
        // This guard survives cancellation while negotiation is pending.
        let mut connection = Connection {
            requests: Default::default(),
            peer: None,
            ready: None,
            context: stream_context.clone(),
            relay: Some(relay),
            released: release,
            capacity: capacity.clone(),
            cleaning: false,
        };
        let (mut read, mut write) = tokio::io::split(service);
        let purpose = target.map_or(wire::Purpose::Direct, |target| wire::Purpose::Host {
            target: target.as_str().to_owned(),
        });
        let mut closing = stream_context.closing();
        let ready = tokio::select! { biased;
            _ = closing.wait_for(|closed| *closed) => Err(broken()),
            result = async {
                negotiation::client(&mut read, &mut write, &stream_context.budget).await?;
                negotiation::accept(&mut read, &mut write, &stream_context.budget, negotiation::Expected {
                    instance: None, purpose: &purpose, mux_protocol: self.mux, preparation: crate::ssh::PREPARE_TIMEOUT,
                }, progress).await
            } => result,
        };
        let ready = match ready {
            Ok(ready) if !stream_context.is_closed() => ready,
            result => {
                let error = result.err().unwrap_or_else(broken);
                drop((read, write));
                // The cleanup goes on without this wait, so that a helper
                // that stands still does not keep the caller from ending.
                let _ = tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, connection.finish()).await;
                // A failure that the stream itself has reported says more.
                return Err(match refused.get() {
                    Some(why) if error.kind() == io::ErrorKind::UnexpectedEof => {
                        if *why == refusal() {
                            admission::Refused::Pending.into()
                        } else {
                            io::Error::new(io::ErrorKind::WouldBlock, why.clone())
                        }
                    }
                    _ => error,
                });
            }
        };
        {
            let mut capacity = capacity.lock().expect("stream capacity");
            capacity.stream = Some(
                capacity
                    .opening
                    .take()
                    .expect("opening capacity")
                    .admit()
                    .map_err(io::Error::other)?,
            );
        }
        connection.peer = Some(Peer::start(read, write, &ready, stream_context));
        connection.ready = Some(ready);
        Ok(connection)
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.sender.close();
    }
}

/// What the helper answers to an open that it has not begun with.
pub fn refusal() -> String {
    admission::Refused::Pending.to_string()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Closed {
    r#type: String,
    id: u32,
    message: String,
    retryable: bool,
}
fn route(
    routes: &Mutex<Routes>,
    message: Charged<Incoming>,
    budget: &splitty_transport::budget::ConnectionBudget,
) -> io::Result<()> {
    let mut routes = routes.lock().expect("owner routes");
    let bytes = message.frame.application()?.1;
    match message.frame.kind {
        Kind::Text => {
            if bytes.len() > 4096 {
                return Err(io::Error::other("oversized owner result"));
            }
            let closed = message.frame.decode_charged::<Closed>(budget)?;
            if closed.r#type != "closed" || closed.id == 0 || closed.id > routes.next {
                return Err(io::Error::other("invalid owner result"));
            }
            if let Some(stream) = routes.streams.remove(&closed.id) {
                // The other retryable end is that of a stream that had begun.
                if closed.retryable && closed.message != "stream ended" {
                    let _ = stream.refused.set(closed.message.clone());
                }
                stream.released.send_replace(true);
            }
        }
        Kind::Binary => {
            if bytes.len() <= 4 || bytes.len() > CHUNK + 4 {
                return Err(io::Error::other("invalid owner chunk"));
            }
            let id = u32::from_be_bytes(bytes[..4].try_into().expect("checked length"));
            if id == 0 || id > routes.next {
                return Err(io::Error::other("unknown owner stream"));
            }
            if let Some(stream) = routes.streams.get(&id) {
                if stream.input.try_send(message).is_err() {
                    stream.context.close();
                }
            }
        }
        _ => return Err(io::Error::other("unsupported owner operation")),
    }
    Ok(())
}
async fn relay_stream(
    id: u32,
    relay: tokio::io::DuplexStream,
    mut incoming: mpsc::Receiver<Charged<Incoming>>,
    sender: Sender,
    context: queue::Context,
    parent: queue::Context,
) -> io::Result<()> {
    let (mut read, mut write) = tokio::io::split(relay);
    let mut closing = context.closing();
    let mut owner = parent.closing();
    let input = async {
        while let Some(message) = incoming.recv().await {
            write
                .write_all(&message.frame.application()?.1[4..])
                .await?;
        }
        Ok::<_, io::Error>(())
    };
    let output = async {
        let mut bytes = vec![0; CHUNK + 4];
        bytes[..4].copy_from_slice(&id.to_be_bytes());
        loop {
            let length = read.read(&mut bytes[4..]).await?;
            if length == 0 {
                return Ok::<_, io::Error>(());
            }
            // Without a deadline: the helper is on this machine, so its silence
            // means that it stands still.
            sender
                .data_confirmed(Kind::Binary, &bytes[..length + 4])?
                .await
                .map_err(io::Error::other)?;
        }
    };
    tokio::select! { biased;
        _ = closing.wait_for(|closed| *closed) => Err(broken()),
        _ = owner.wait_for(|closed| *closed) => Err(broken()),
        result = input => result,
        result = output => result,
    }
}
/// One document's independent native connection. Completion includes the
/// helper's stream cleanup acknowledgement (or observed helper exit).
pub struct Connection {
    requests: splitty_transport::api_request::RequestState,
    peer: Option<Peer>,
    ready: Option<Charged<wire::Ready>>,
    context: queue::Context,
    relay: Option<JoinHandle<()>>,
    released: watch::Receiver<bool>,
    capacity: Arc<Mutex<Capacity>>,
    cleaning: bool,
}
impl Connection {
    pub fn ready(&self) -> &wire::Ready {
        self.ready.as_ref().expect("negotiated owner stream")
    }
    pub fn sender(&self) -> Sender {
        self.peer
            .as_ref()
            .expect("negotiated owner stream")
            .sender
            .clone()
    }
    pub async fn recv(&mut self) -> Option<Charged<Incoming>> {
        self.peer.as_mut()?.recv().await
    }
    pub fn closed_reason(&self) -> Option<Arc<Charged<wire::Closed>>> {
        self.peer.as_ref()?.closed_reason()
    }
    /// API-only stream transaction. Domain authority is validated by the caller.
    pub async fn request(
        &mut self,
        operation: String,
        args: serde_json::Map<String, serde_json::Value>,
        deadline: Option<std::time::Duration>,
    ) -> io::Result<Charged<wire::Reply>> {
        self.requests
            .request(
                self.peer.as_mut().expect("negotiated owner stream"),
                operation,
                args,
                deadline,
            )
            .await
    }
    fn cleanup(&mut self) -> impl std::future::Future<Output = io::Result<()>> + Send + 'static {
        self.cleaning = true;
        self.context.close();
        let peer = self.peer.take();
        let relay = self.relay.take();
        let mut released = self.released.clone();
        let capacity = self.capacity.clone();
        async move {
            let _capacity = capacity;
            let result = match peer {
                Some(peer) => peer.finish().await,
                None => Ok(()),
            };
            if let Some(relay) = relay {
                let _ = relay.await;
            }
            // From the helper, or from the supervisor once it has ended.
            let _ = released.wait_for(|done| *done).await;
            result
        }
    }
    pub async fn finish(mut self) -> io::Result<()> {
        // Cleanup survives cancellation of the caller's finish future.
        tokio::spawn(self.cleanup())
            .await
            .map_err(io::Error::other)?
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        if self.cleaning {
            return;
        }
        self.context.close();
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        runtime.spawn(self.cleanup());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn connection_closed_reason_survives_orderly_drain_and_cleanup() {
        use splitty_transport::codec::{self, Frame};
        let (physical, helper) = peers();
        let context = queue::Context::default();
        let ready = wire::Ready {
            generation: 3,
            instance: "a".repeat(32),
            mux_protocol: 1,
            purpose: wire::Purpose::Host {
                target: "vm".into(),
            },
            limits: wire::Limits::default(),
        };
        let (io, mut raw) = tokio::io::duplex(4096);
        let (read, write) = tokio::io::split(io);
        let (_release, released) = watch::channel(true);
        let mut connection = Connection {
            requests: Default::default(),
            peer: Some(Peer::start(read, write, &ready, context.clone())),
            ready: None,
            context: context.clone(),
            relay: None,
            released,
            capacity: Arc::new(Mutex::new(Capacity {
                opening: None,
                stream: None,
            })),
            cleaning: false,
        };
        codec::write(
            &mut raw,
            &Frame::data(Kind::Text, wire::Delivery::new(3), b"last").unwrap(),
        )
        .await
        .unwrap();
        codec::write(
            &mut raw,
            &Frame::json(
                Kind::Closed,
                &wire::Closed {
                    code: wire::CloseCode::BackendLost,
                    message: "lost".into(),
                    retryable: true,
                },
            )
            .unwrap(),
        )
        .await
        .unwrap();
        let frame = connection.recv().await.unwrap();
        assert_eq!(frame.frame.application().unwrap().1, b"last");
        drop(frame);
        assert!(connection.recv().await.is_none());
        let reason = connection.closed_reason().unwrap();
        assert_eq!(reason.code, wire::CloseCode::BackendLost);
        assert!(reason.retryable);
        connection.finish().await.unwrap();
        assert!(context.budget.control.used() > 0);
        drop(reason);
        assert_eq!(context.budget.used(), 0);
        physical.shutdown().await;
        helper.shutdown().await;
    }
    fn peers() -> (Peer, Peer) {
        let ready = wire::Ready {
            generation: 1,
            instance: "a".repeat(32),
            mux_protocol: 1,
            purpose: wire::Purpose::Owner,
            limits: wire::Limits::default(),
        };
        let (a, b) = tokio::io::duplex(CHUNK);
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        (
            Peer::start(ar, aw, &ready, queue::Context::default()),
            Peer::start(br, bw, &ready, queue::Context::default()),
        )
    }
    /// Whose helper is the other end of `physical`.
    fn owner(physical: &Peer) -> Owner {
        Owner {
            sender: physical.sender.clone(),
            mux: 1,
            pid: None,
            routes: Arc::default(),
            assignment: admission::Assignment::new(
                admission::Backend::new(),
                admission::Domain::new(),
            ),
            exited: watch::channel(true).1,
            completion: Arc::new(Mutex::new(Some(Ok(())))),
        }
    }
    #[tokio::test]
    async fn host_open_carries_only_its_explicit_update_and_keeps_cancellation_owned() {
        let (physical, mut helper) = peers();
        let owner = Arc::new(owner(&physical));
        for update in [false, true, false] {
            let context = queue::Context::default();
            let pending_context = context.clone();
            let opening_owner = owner.clone();
            let opening = tokio::spawn(async move {
                opening_owner
                    .open_context(
                        Some(SshTarget::parse("update.test").unwrap()),
                        update,
                        pending_context,
                        |_| {},
                    )
                    .await
            });
            let message = helper.recv().await.unwrap();
            assert_eq!(message.frame.kind, Kind::Text);
            let command: serde_json::Value =
                serde_json::from_slice(message.frame.application().unwrap().1).unwrap();
            assert_eq!(command["target"], "update.test");
            assert_eq!(command["update"], update);
            let id = u32::try_from(command["id"].as_u64().unwrap()).unwrap();
            drop(message);
            context.close();
            // The fixed-target helper acknowledges cleanup; cancellation itself
            // must not discard the retained route/capacity before this boundary.
            let route = owner.routes.lock().unwrap().streams.remove(&id).unwrap();
            let limit = wire::LIVENESS_TIMEOUT;
            assert!(
                route.context.patience(limit) > limit,
                "the helper relays the host, but is itself on this machine"
            );
            route.context.close();
            route.released.send_replace(true);
            drop(route);
            assert!(opening.await.unwrap().is_err());
            // Drain preparation bytes already admitted to the outer peer.
            while matches!(
                tokio::time::timeout(Duration::from_millis(10), helper.recv()).await,
                Ok(Some(_))
            ) {}
            assert!(!owner.is_closed());
        }
        drop(owner);
        physical.shutdown().await;
        helper.shutdown().await;
    }

    #[tokio::test]
    async fn an_open_that_the_helper_has_not_begun_with_is_asked_again() {
        let (mut physical, mut helper) = peers();
        let owner = owner(&physical);
        let budget = queue::Context::default().budget;
        let answers = async {
            // Others are pending twice, then an older helper has no room.
            for (asked, message) in [
                refusal(),
                refusal(),
                "owner stream capacity exhausted".into(),
            ]
            .into_iter()
            .enumerate()
            {
                let id = loop {
                    let frame = helper.recv().await.unwrap();
                    if frame.frame.kind == Kind::Text {
                        let open: serde_json::Value = frame.frame.decode().unwrap();
                        break open["id"].as_u64().unwrap();
                    }
                };
                assert_eq!(id, asked as u64 + 1);
                let closed = serde_json::json!({
                    "type": "closed", "id": id, "message": message, "retryable": true
                });
                helper.sender.json(Kind::Text, &closed).unwrap();
                let answer = physical.recv().await.unwrap();
                route(&owner.routes, answer, &budget).unwrap();
            }
        };
        let open = owner.open_context(None, false, queue::Context::default(), |_| {});
        let (opened, ()) = tokio::join!(open, answers);
        let error = opened.err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(error.to_string(), "owner stream capacity exhausted");
        assert_eq!(owner.stream_count(), 0);
        drop(owner);
        physical.shutdown().await;
        helper.shutdown().await;
    }

    /// The helper stands still and confirms neither a stream that ends nor
    /// one that never began.
    #[tokio::test(start_paused = true)]
    async fn missing_stream_cleanup_ends_the_helper_only_with_the_app() {
        for drop_connection in [false, true] {
            let (physical, helper) = peers();
            let owner = owner(&physical);
            let started = tokio::time::Instant::now();
            let opened = owner
                .open_context(None, false, queue::Context::default(), |_| {})
                .await;
            assert_eq!(opened.err().unwrap().kind(), io::ErrorKind::TimedOut);
            assert!(started.elapsed() <= 2 * wire::HANDSHAKE_TIMEOUT);
            assert_eq!(owner.stream_count(), 1, "its cleanup goes on");

            let (release, released) = watch::channel(false);
            let capacity = Arc::new(Mutex::new(Capacity {
                opening: None,
                stream: None,
            }));
            let retained = Arc::downgrade(&capacity);
            let connection = Connection {
                requests: Default::default(),
                peer: None,
                ready: None,
                context: queue::Context::default(),
                relay: None,
                released,
                capacity,
                cleaning: false,
            };
            let waiter = tokio::spawn(async move {
                if drop_connection {
                    drop(connection);
                    Ok(())
                } else {
                    connection.finish().await
                }
            });
            // With the helper every terminal it owns would end.
            tokio::time::sleep(Duration::from_secs(600)).await;
            assert!(!physical.sender.context().is_closed());
            // An app that ends waits a little longer, using virtual time.
            owner.end_soon();
            let started = tokio::time::Instant::now();
            let mut closing = physical.sender.context().closing();
            closing.wait_for(|closed| *closed).await.unwrap();
            assert_eq!(started.elapsed(), wire::HANDSHAKE_TIMEOUT);
            assert!(
                retained.upgrade().is_some(),
                "deadline cannot release unconfirmed capacity"
            );
            assert_eq!(waiter.is_finished(), drop_connection);
            // Models the supervisor's notification only after observed helper exit.
            release.send_replace(true);
            waiter.await.unwrap().unwrap();
            while retained.upgrade().is_some() {
                tokio::task::yield_now().await;
            }
            physical.shutdown().await;
            helper.shutdown().await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn acknowledged_stream_cleanup_keeps_the_owner_usable() {
        let (physical, mut helper) = peers();
        let (release, released) = watch::channel(true);
        let connection = Connection {
            requests: Default::default(),
            peer: None,
            ready: None,
            context: queue::Context::default(),
            relay: None,
            released,
            capacity: Arc::new(Mutex::new(Capacity {
                opening: None,
                stream: None,
            })),
            cleaning: false,
        };
        connection.finish().await.unwrap();
        assert!(!physical.sender.context().is_closed());
        physical.sender.data(Kind::Text, b"still usable").unwrap();
        drop(helper.recv().await.unwrap());
        drop(release);
        physical.shutdown().await;
        helper.shutdown().await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn preparation_cancellation_returns_after_child_exit() {
        let directory = tempfile::tempdir().unwrap();
        let pidfile = directory.path().join("pid");
        let mut command = Command::new("sh");
        command.args([
            "-c",
            &format!(
                "echo $$ > {}; exec sleep 30",
                crate::ssh::quote(pidfile.to_str().unwrap())
            ),
        ]);
        let context = queue::Context::default();
        let cancelling = context.clone();
        let observed_pid = pidfile.clone();
        let cancelled = tokio::spawn(async move {
            loop {
                if tokio::fs::read_to_string(&observed_pid).await.is_ok() {
                    cancelling.close();
                    break;
                }
                tokio::task::yield_now().await;
            }
        });
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            Owner::spawn_context(command, 1, context.clone()),
        )
        .await
        .unwrap();
        assert!(result.is_err());
        drop(result);
        cancelled.await.unwrap();
        let pid = std::fs::read_to_string(pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_err());
        assert_eq!(context.budget.used(), 0);
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn owner_close_reaps_an_uncooperative_child_within_three_seconds() {
        let ready = wire::Ready {
            generation: 1,
            instance: "a".repeat(32),
            mux_protocol: 1,
            purpose: wire::Purpose::Owner,
            limits: wire::Limits::default(),
        };
        let mut command = Command::new("python3");
        command
            .args(["-u", "-c", include_str!("../tests/native_bridge.py")])
            .arg(serde_json::to_string(&ready).unwrap())
            .arg("__IGNORE_EOF__");
        let owner = Owner::spawn(command, 1).await.unwrap();
        assert!(!owner.is_closed());
        tokio::time::timeout(Duration::from_secs(3), owner.close())
            .await
            .unwrap();
        assert!(owner.is_closed());
        assert!(
            *owner.exited.borrow(),
            "completion includes observed child exit"
        );
        assert!(
            owner.close_result().await.is_err(),
            "forced exit cannot prove graceful cleanup"
        );
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn cleanup_result_distinguishes_successful_and_unsuccessful_helper_exit() {
        let directory = tempfile::tempdir().unwrap();
        for mode in ["__OWNER_CLEANUP__", "__INVALID_FRAME_EXIT_255__"] {
            let ready = wire::Ready {
                generation: 1,
                instance: "a".repeat(32),
                mux_protocol: 1,
                purpose: wire::Purpose::Owner,
                limits: wire::Limits::default(),
            };
            let marker = directory.path().join("cleanup");
            let mut command = Command::new("python3");
            command
                .args(["-u", "-c", include_str!("../tests/native_bridge.py")])
                .arg(serde_json::to_string(&ready).unwrap())
                .arg(mode)
                .arg(&marker);
            let owner = Owner::spawn(command, 1).await.unwrap();
            let result = owner.close_result().await;
            if mode == "__OWNER_CLEANUP__" {
                result.unwrap();
                assert!(marker.exists());
                owner.close_result().await.unwrap();
            } else {
                assert!(result.is_err());
            }
        }
    }
    /// Only a helper that hears it ends what the user does not keep.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_helper_hears_of_a_quit_before_the_end() {
        let directory = tempfile::tempdir().unwrap();
        let heard = directory.path().join("heard");
        let ready = wire::Ready {
            generation: 1,
            instance: "a".repeat(32),
            mux_protocol: 1,
            purpose: wire::Purpose::Owner,
            limits: wire::Limits::default(),
        };
        for quits in [true, false] {
            let mut command = Command::new("python3");
            command
                .args(["-u", "-c", include_str!("../tests/native_bridge.py")])
                .arg(serde_json::to_string(&ready).unwrap())
                .arg("__LAST_WORDS__")
                .arg(&heard);
            let owner = Owner::spawn(command, 1).await.unwrap();
            if quits {
                owner.quit().await.unwrap();
            } else {
                owner.close_result().await.unwrap();
            }
            let words = std::fs::read(&heard).unwrap();
            let words: Vec<wire::Closed> = serde_json::from_slice(&words).unwrap();
            let codes: Vec<_> = words.into_iter().map(|word| word.code).collect();
            let expected = quits.then_some(wire::CloseCode::Closed);
            assert_eq!(codes, Vec::from_iter(expected));
        }
    }
    /// The helper stands still and reads nothing more.
    #[tokio::test(start_paused = true)]
    async fn a_quit_does_not_wait_for_a_helper_that_stands_still() {
        let ready = wire::Ready {
            generation: 1,
            instance: "a".repeat(32),
            mux_protocol: 1,
            purpose: wire::Purpose::Owner,
            limits: wire::Limits::default(),
        };
        let (io, _unread) = tokio::io::duplex(16);
        let (read, write) = tokio::io::split(io);
        let physical = Peer::start(read, write, &ready, queue::Context::default().local());
        let owner = owner(&physical);
        let started = tokio::time::Instant::now();
        owner.quit().await.unwrap();
        assert_eq!(started.elapsed(), wire::HANDSHAKE_TIMEOUT);
        assert!(owner.is_closed());
        physical.shutdown().await;
    }
    #[tokio::test]
    async fn byte_exact_chunks_wait_for_receipts_and_cancellation_is_independent() {
        let (owner, mut helper) = peers();
        let a = queue::Context::default();
        let b = queue::Context::default();
        let (mut first, first_relay) = tokio::io::duplex(CHUNK);
        let (mut second, second_relay) = tokio::io::duplex(CHUNK);
        let (_a, ai) = mpsc::channel(2);
        let (_b, bi) = mpsc::channel(2);
        let at = tokio::spawn(relay_stream(
            1,
            first_relay,
            ai,
            owner.sender.clone(),
            a.clone(),
            a.clone(),
        ));
        let bt = tokio::spawn(relay_stream(
            2,
            second_relay,
            bi,
            owner.sender.clone(),
            b.clone(),
            b.clone(),
        ));
        first.write_all(b"held receipt").await.unwrap();
        let held = helper.recv().await.unwrap();
        let expected: Vec<_> = (0..CHUNK + 9).map(|i| i.to_le_bytes()[0]).collect();
        let bytes = expected.clone();
        let writer = tokio::spawn(async move {
            second.write_all(&bytes).await.unwrap();
            second
        });
        let mut actual = Vec::new();
        while actual.len() < expected.len() {
            let chunk = tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, helper.recv())
                .await
                .unwrap()
                .unwrap();
            let bytes = chunk.frame.application().unwrap().1;
            assert_eq!(&bytes[..4], &2_u32.to_be_bytes());
            actual.extend_from_slice(&bytes[4..]);
        }
        assert_eq!(actual, expected);
        let _second = writer.await.unwrap();
        a.close();
        assert!(tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, at)
            .await
            .unwrap()
            .unwrap()
            .is_err());
        assert!(!owner.sender.context().is_closed());
        b.close();
        let _ = bt.await;
        drop(held);
        owner.shutdown().await;
        helper.shutdown().await;
    }
    #[tokio::test]
    async fn closed_result_does_not_revoke_buffered_inner_bytes() {
        let (mut owner, helper) = peers();
        let context = queue::Context::default();
        let (mut service, relay) = tokio::io::duplex(CHUNK);
        let (input, incoming) = mpsc::channel(2);
        let (released, mut release) = watch::channel(false);
        let capacity = Arc::new(Mutex::new(Capacity {
            opening: Some(
                admission::Admission::global()
                    .begin(admission::Assignment::new(
                        admission::Backend::new(),
                        admission::Domain::new(),
                    ))
                    .unwrap(),
            ),
            stream: None,
        }));
        let routes = Mutex::new(Routes {
            next: 7,
            streams: HashMap::from([(
                7,
                Route {
                    input,
                    context: context.clone(),
                    released,
                    refused: Arc::default(),
                    _capacity: capacity,
                },
            )]),
        });
        let task = tokio::spawn(relay_stream(
            7,
            relay,
            incoming,
            owner.sender.clone(),
            context.clone(),
            context.clone(),
        ));
        helper
            .sender
            .data(Kind::Binary, b"\0\0\0\x07final\0\xff")
            .unwrap();
        let budget = owner.sender.context().budget;
        route(&routes, owner.recv().await.unwrap(), &budget).unwrap();
        helper
            .sender
            .data(
                Kind::Text,
                br#"{"type":"closed","id":7,"message":"done","retryable":false}"#,
            )
            .unwrap();
        route(&routes, owner.recv().await.unwrap(), &budget).unwrap();
        release.wait_for(|done| *done).await.unwrap();
        assert!(!context.is_closed());
        let mut bytes = Vec::new();
        service.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(bytes, b"final\0\xff");
        task.await.unwrap().unwrap();
        owner.shutdown().await;
        helper.shutdown().await;
    }
    #[tokio::test]
    async fn incoming_receipts_survive_until_bounded_ring_accepts_bytes() {
        let (mut owner, helper) = peers();
        let context = queue::Context::default();
        let (mut service, relay) = tokio::io::duplex(17);
        let (input, incoming) = mpsc::channel(2);
        let task = tokio::spawn(relay_stream(
            7,
            relay,
            incoming,
            owner.sender.clone(),
            context.clone(),
            context.clone(),
        ));
        let bytes = [0_u8, 255, 0, 128, 9].repeat(50);
        let mut payload = 7_u32.to_be_bytes().to_vec();
        payload.extend_from_slice(&bytes);
        let receipt = helper
            .sender
            .data_confirmed(Kind::Binary, &payload)
            .unwrap();
        let mut receipt = Box::pin(receipt);
        input.send(owner.recv().await.unwrap()).await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(20), &mut receipt)
                .await
                .is_err()
        );
        let mut actual = vec![0; bytes.len()];
        service.read_exact(&mut actual).await.unwrap();
        assert_eq!(actual, bytes);
        tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, receipt)
            .await
            .unwrap()
            .unwrap();
        drop(input);
        task.await.unwrap().unwrap();
        // EOF drains the ring rather than revoking an inner peer prematurely.
        assert!(!context.is_closed());
        owner.shutdown().await;
        helper.shutdown().await;
    }
}

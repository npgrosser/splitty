//! Routes protocol requests to the PTY backend and manages per-connection state.
//!
//! `Dispatcher` holds the backend reference, the optional notification engine
//! and the arbiter of PTY sizes. `Connection` represents a single client: it
//! handles attachment, input, sizing and transfers, forwards session output
//! and size to the client, and feeds process metadata to notifications.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use super::messages::*;
use super::notify::NotificationEngine;
use super::paste::{self, PasteError};
use super::sizing::{self, ClientKey, PtySize, SizeArbiter, SizeConfig, SizeState};
use super::upload::{self, Upload, UploadError};
use super::{Sender, ServerEvent};
use crate::pty::session::{
    CatchUp, TerminalInitial, TerminalRecord, TerminalRequests, TerminalSnapshot,
};
use crate::pty::{Backend, SessionHandle};
use splitty_transport::{budget::Charged, queue};

/// Largest binary frame used to replay buffered output.
const REPLAY_CHUNK: usize = 32 * 1024;

/// How long a stream waits, once a session's output has ended or its process
/// has exited, for the other of the two before it sends `closed`. EOF often
/// arrives before the exit status is known, and a process that has exited can
/// leave output still on its way.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// How long a viewer that missed output waits for the end of a synchronized
/// update, whose picture is incomplete. An update takes milliseconds, and a
/// program that ended within one never completes it.
const UPDATE_GRACE: Duration = Duration::from_millis(200);

/// Dispatcher routes protocol requests to the PTY backend.
pub struct Dispatcher {
    backend: Arc<dyn Backend>,
    /// Notification engine. `None` if notifications are not enabled.
    pub notify: Option<Arc<Mutex<NotificationEngine>>>,
    /// Where `save_image` stores pasted images: `splitty/paste/` of the
    /// user's cache directory, `None` without one. Tests point it elsewhere.
    pub paste_dir: Option<PathBuf>,
    /// The PTY size of sessions, from what the connections report.
    sizes: SizeArbiter,
    next_client: AtomicU64,
    /// Set once the tick that finds idle connections runs.
    size_timer: OnceLock<()>,
}

impl Dispatcher {
    /// Make the processes of a session draw their screen again.
    fn redraw(self: &Arc<Self>, sid: &str) {
        if let Err(error) = self.sizes.redraw(sid, Instant::now()) {
            tracing::debug!(session = sid, %error, "redraw failed");
        }
        self.end_redraw(sid);
    }

    /// A redraw holds the PTY one row off for a moment; without a runtime
    /// (a synchronous test) the arbiter's tick sets it back.
    fn end_redraw(self: &Arc<Self>, sid: &str) {
        if !self.sizes.nudged(sid) {
            return;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let dispatcher = Arc::downgrade(self);
            runtime.spawn(async move {
                tokio::time::sleep(sizing::NUDGE).await;
                if let Some(dispatcher) = dispatcher.upgrade() {
                    dispatcher.sizes.restore(Instant::now());
                }
            });
        }
    }

    /// Create a new dispatcher for the given backend.
    pub fn new(backend: Arc<dyn Backend>) -> Self {
        let resizing = Arc::clone(&backend);
        let resize = move |id: &str, size: PtySize| match resizing.get(id) {
            Some(session) => session.resize(size.cols, size.rows),
            None => Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "session not found",
            )),
        };
        Self {
            backend,
            notify: None,
            paste_dir: paste::default_dir(),
            sizes: SizeArbiter::new(SizeConfig::default(), Box::new(resize)),
            next_client: AtomicU64::new(1),
            size_timer: OnceLock::new(),
        }
    }

    /// Apply the size policy and idle time of the settings to every session.
    pub fn configure_sizes(&self, config: SizeConfig) {
        self.sizes.configure(config, Instant::now());
    }

    pub fn size_config(&self) -> SizeConfig {
        self.sizes.config()
    }

    /// Return a reference to the underlying backend.
    pub fn backend(&self) -> &Arc<dyn Backend> {
        &self.backend
    }

    /// Create a new [`Connection`] that sends responses via the given [`Sender`].
    pub fn new_connection(self: &Arc<Self>, sender: Arc<dyn Sender>) -> Connection {
        self.start_size_timer();
        Connection {
            dispatcher: Arc::clone(self),
            sender,
            streams: Mutex::new(HashMap::new()),
            uploads: Mutex::new(HashMap::new()),
            mux_managed: false,
            client: ClientKey(self.next_client.fetch_add(1, Ordering::Relaxed)),
        }
    }

    /// Look for idle connections every [`sizing::TICK`] while the dispatcher
    /// lives; started with the first connection on a Tokio runtime.
    fn start_size_timer(self: &Arc<Self>) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if self.size_timer.set(()).is_err() {
            return;
        }
        let dispatcher = Arc::downgrade(self);
        runtime.spawn(async move {
            let mut interval = tokio::time::interval(sizing::TICK);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let Some(dispatcher) = dispatcher.upgrade() else {
                    break;
                };
                dispatcher.sizes.tick(Instant::now());
            }
        });
    }
}

/// Tracks a cancel token and join handle for a session's output stream.
struct StreamEntry {
    requests: Option<TerminalRequests>,
    cancel: CancellationToken,
    handle: JoinHandle<()>,
}

impl StreamEntry {
    /// Stop the stream and wait until its task has ended. A cancelled task
    /// may still be forwarding a chunk; awaiting it guarantees that nothing
    /// from it reaches the client after whatever the caller sends next. It is
    /// not aborted, since it ends a snapshot that it has begun.
    async fn stop(self) {
        self.cancel.cancel();
        let _ = self.handle.await;
    }
}

/// Connection represents a single client connection's protocol state.
pub struct Connection {
    dispatcher: Arc<Dispatcher>,
    sender: Arc<dyn Sender>,
    streams: Mutex<HashMap<String, StreamEntry>>,
    /// The connection's uploads under way, by request id. One that is dropped
    /// removes what it wrote.
    uploads: Mutex<HashMap<String, Upload>>,
    /// When true, PTY lifecycle is handled by the mux layer.
    /// `close()` will only cancel output streams but NOT kill PTY sessions.
    pub mux_managed: bool,
    /// This connection, for the arbiter of PTY sizes.
    client: ClientKey,
}

impl Connection {
    /// Sessions actively streamed by this connection, for request routing.
    pub fn attached_sessions(&self) -> std::collections::HashSet<String> {
        self.streams
            .lock()
            .expect("session streams")
            .keys()
            .cloned()
            .collect()
    }

    /// Preserve the decoded request's lease when image work leaves the async
    /// handler. Moving its Base64 data avoids a second full-image copy.
    pub async fn handle_charged(&self, request: splitty_transport::budget::Charged<Request>) {
        if request.msg_type == MSG_SAVE_IMAGE {
            let (request, lease) = request.into_parts();
            self.save_image_data(&request.request_id, lease.charge(request.data))
                .await;
        } else {
            self.handle(&request).await;
        }
    }

    /// Route a request to the appropriate handler.
    pub async fn handle(&self, req: &Request) {
        match req.msg_type.as_str() {
            MSG_ATTACH => self.handle_attach(req).await,
            MSG_TERMINAL_RESYNC => {
                if let Some(requests) = self.terminal_requests(&req.id) {
                    requests.resync();
                }
            }
            MSG_DETACH => self.handle_detach(req).await,
            MSG_INPUT => self.write_input(&req.id, &req.data).await,
            MSG_INPUT_BYTES => self.handle_input_bytes(req).await,
            MSG_RESIZE => self.handle_resize(req),
            MSG_SAVE_IMAGE => self.handle_save_image(req).await,
            MSG_UPLOAD => self.handle_upload(req).await,
            MSG_UPLOAD_CANCEL => {
                self.uploads
                    .lock()
                    .expect("uploads")
                    .remove(&req.request_id);
            }
            MSG_ACTIVITY => {
                self.dispatcher
                    .sizes
                    .activity(self.client, req.takeover, Instant::now())
            }
            MSG_IDLE => self.dispatcher.sizes.idle(self.client, Instant::now()),
            MSG_HIDE => self
                .dispatcher
                .sizes
                .withdraw(&req.id, self.client, Instant::now()),
            _ => {
                let _ = self.sender.send(&ServerEvent::error(
                    None,
                    format!("unknown message type: {}", req.msg_type),
                ));
            }
        }
    }

    /// Clean up on disconnect: cancel all output streams and optionally close
    /// sessions; the connection's sizes count no more.
    pub fn close(&self) {
        self.dispatcher
            .sizes
            .disconnect(self.client, Instant::now());
        // Unfinished uploads remove their directories as they are dropped.
        self.uploads.lock().expect("uploads").clear();
        let streams = self.streams.lock().unwrap();
        for (id, entry) in streams.iter() {
            entry.cancel.cancel();
            entry.handle.abort();
            if let Some(ref notify) = self.dispatcher.notify {
                let engine = notify.lock().unwrap();
                engine.untrack_session(id);
            }
            if !self.mux_managed {
                let _ = self.dispatcher.backend.close(id);
            }
        }
    }

    fn terminal_requests(&self, session: &str) -> Option<TerminalRequests> {
        self.streams
            .lock()
            .expect("session streams")
            .get(session)?
            .requests
            .clone()
    }

    async fn handle_attach(&self, req: &Request) {
        let session = match self.dispatcher.backend.get(&req.id) {
            Some(s) => s,
            None => {
                let _ = self.sender.send(&ServerEvent::error(
                    Some(req.id.clone()),
                    "session not found",
                ));
                return;
            }
        };

        let sid = session.session_id().to_string();
        let cancel = CancellationToken::new();
        // Re-attach of a session this connection already streams (e.g. a pane
        // remounted while its first attach was still in flight): the old
        // stream is stopped first, so none of its output follows this replay.
        self.stop_stream(&sid).await;
        let known = session.size().map(|(cols, rows)| PtySize { cols, rows });
        let sizes = self.dispatcher.sizes.subscribe(&sid, known);
        let current = *sizes.borrow();
        let policy = current.map_or_else(|| self.dispatcher.sizes.config().policy, |s| s.policy);
        let context = self.sender.delivery_context();
        let ordered = if req.terminal_state {
            session.subscribe_terminal(context.clone())
        } else {
            None
        };
        // Track in notification engine
        if let Some(ref notify) = self.dispatcher.notify {
            let engine = notify.lock().unwrap();
            engine.track_session(&sid, "");
        }

        // Include semantic state snapshot for reconnection
        let attached = || {
            let sem = session.semantic_state();
            ServerEvent::session_attached(
                sid.clone(),
                Some(sem.phase.as_str().to_string()),
                sem.last_exit_code,
                Some(sem.command_count),
                session.shell_pid(),
            )
        };
        let (beginning, stream, requests) = if let Some(sub) = ordered {
            // The subscription took the size and checkpoint together. A
            // concurrent resize is either in both or queued after them.
            let (cols, rows) = sub.size;
            let beginning = Beginning {
                size: ServerEvent::size(&sid, cols, rows, policy.as_str()),
                state: sub.initial,
                attached: attached(),
            };
            let records = Records::new(sub.receiver, sub.requests.clone());
            (
                Some(beginning),
                OutputStream::Ordered(records),
                Some(sub.requests),
            )
        } else {
            let sub = session.subscribe_with(context);
            if let Some(size) = current {
                let _ = self.sender.send(&size_event(&sid, size));
            }
            self.send_replay(&sid, sub.snapshot);
            let _ = self.sender.send(&attached());
            (None, OutputStream::Bytes(sub.receiver), None)
        };

        self.start_stream(
            &session,
            beginning,
            stream,
            requests.clone(),
            sizes.clone(),
            cancel.clone(),
        );
        self.watch_size(&session, sizes, requests, policy, cancel.clone());

        if let Some(notify) = self.dispatcher.notify.clone() {
            let session_clone = Arc::clone(&session);
            let cancel_clone = cancel.clone();
            let proc_notify = notify.clone();
            tokio::spawn(async move {
                watch_foreground_process(session_clone, cancel_clone, proc_notify).await;
            });

            let session_clone = Arc::clone(&session);
            let cancel_clone = cancel.clone();
            tokio::spawn(async move {
                watch_semantic(session_clone, cancel_clone, notify).await;
            });
        }

        // Spawn bell watcher
        {
            let sender_clone = Arc::clone(&self.sender);
            let session_clone = Arc::clone(&session);
            let cancel_clone = cancel.clone();
            tokio::spawn(async move {
                watch_bell(session_clone, sender_clone, cancel_clone).await;
            });
        }
    }

    async fn handle_detach(&self, req: &Request) {
        self.stop_stream(&req.id).await;
        self.dispatcher
            .sizes
            .withdraw(&req.id, self.client, Instant::now());
    }

    /// Stop this connection's stream of a session, if it has one, and wait
    /// until it can send nothing more.
    async fn stop_stream(&self, sid: &str) {
        let entry = self.streams.lock().unwrap().remove(sid);
        if let Some(entry) = entry {
            entry.stop().await;
        }
    }

    async fn handle_input_bytes(&self, req: &Request) {
        use base64::Engine as _;
        let error = |message: &str| {
            let _ = self
                .sender
                .send(&ServerEvent::error(Some(req.id.clone()), message));
        };
        if req.data.len() > MAX_INPUT_ENCODED_BYTES {
            error("input exceeds the 64 KiB limit");
            return;
        }
        // Base64's decoder allocates at most this estimate. Reserve before the
        // allocation and retain the charge while the PTY write is suspended.
        let decoded_bound = req.data.len().div_ceil(4) * 3;
        let _decoded = match self
            .sender
            .delivery_context()
            .budget
            .reserve(decoded_bound, false)
        {
            Ok(lease) => lease,
            Err(_) => {
                error("terminal input budget exhausted");
                return;
            }
        };
        let bytes = match base64::engine::general_purpose::STANDARD.decode(&req.data) {
            Ok(bytes) if bytes.len() <= MAX_INPUT_BYTES => bytes,
            Ok(_) => {
                error("input exceeds the 64 KiB limit");
                return;
            }
            Err(_) => {
                error("invalid terminal input base64");
                return;
            }
        };
        self.write_input(&req.id, &bytes).await;
    }

    async fn write_input(&self, id: &str, data: &[u8]) {
        let session = match self.dispatcher.backend.get(id) {
            Some(s) => s,
            None => {
                let _ = self.sender.send(&ServerEvent::error(
                    Some(id.to_owned()),
                    "session not found",
                ));
                return;
            }
        };
        if let Err(e) = session.write(data).await {
            let _ = self.sender.send(&ServerEvent::error(
                Some(id.to_owned()),
                format!("write failed: {e}"),
            ));
        }
    }

    /// Record the size at which this connection shows the session; the size
    /// policy sets the PTY. Answered with the session's size, which reaches
    /// this connection's stream on its own when it changed.
    fn handle_resize(&self, req: &Request) {
        if self.dispatcher.backend.get(&req.id).is_none() {
            let _ = self.sender.send(&ServerEvent::error(
                Some(req.id.clone()),
                "session not found",
            ));
            return;
        }
        if req.cols == 0 || req.rows == 0 {
            let _ = self
                .sender
                .send(&ServerEvent::error(Some(req.id.clone()), "invalid size"));
            return;
        }
        let size = PtySize {
            cols: req.cols,
            rows: req.rows,
        };
        let reported =
            self.dispatcher
                .sizes
                .report(&req.id, self.client, size, req.redraw, Instant::now());
        if let Err(e) = reported.result {
            let _ = self.sender.send(&ServerEvent::error(
                Some(req.id.clone()),
                format!("resize failed: {e}"),
            ));
        }
        self.dispatcher.end_redraw(&req.id);
        let streamed = self.streams.lock().unwrap().contains_key(&req.id);
        if !reported.changed || !streamed {
            if let Some(requests) = self.terminal_requests(&req.id) {
                requests.report_size();
            } else {
                let _ = self.sender.send(&size_event(&req.id, reported.state));
            }
        }
    }

    /// Store a pasted image and answer with its path (`image_saved`) or why it
    /// was not stored (`image_failed`), echoing the request's id.
    async fn handle_save_image(&self, req: &Request) {
        if req.data.len() > paste::MAX_ENCODED_LEN {
            self.image_result(&req.request_id, Err(PasteError::TooLarge));
            return;
        }
        let context = self.sender.delivery_context();
        let Ok(encoded) = context
            .budget
            .charge(req.data.len(), false, || req.data.clone())
        else {
            self.sender.close();
            return;
        };
        self.save_image_data(&req.request_id, encoded).await;
    }

    async fn save_image_data(
        &self,
        request_id: &str,
        encoded: splitty_transport::budget::Charged<Vec<u8>>,
    ) {
        // A shared guard also covers metadata still borrowed by this handler
        // when its data buffer moves to a worker. Cancellation cannot release
        // the charge while that worker is still reading it.
        let (encoded, encoded_lease) = encoded.into_parts();
        let encoded_lease = Arc::new(encoded_lease);
        let result = match self.dispatcher.paste_dir.clone() {
            _ if encoded.len() > paste::MAX_ENCODED_LEN => Err(PasteError::TooLarge),
            None => Err(PasteError::NoDirectory),
            Some(dir) => {
                let context = self.sender.delivery_context();
                let Ok(raw_lease) = context.budget.reserve(encoded.len().div_ceil(4) * 3, false)
                else {
                    self.sender.close();
                    return;
                };
                let worker_lease = encoded_lease.clone();
                tokio::task::spawn_blocking(move || {
                    let _leases = (worker_lease, raw_lease);
                    let result = paste::save_base64(&dir, &encoded);
                    drop(encoded);
                    result
                })
                .await
                .unwrap_or_else(|error| Err(PasteError::Io(std::io::Error::other(error))))
            }
        };
        self.image_result(request_id, result);
    }

    fn image_result(&self, request_id: &str, result: Result<PathBuf, PasteError>) {
        let event = match result {
            Ok(path) => ServerEvent::image_saved(request_id, path.to_string_lossy()),
            Err(error) => {
                warn!(%request_id, %error, "a pasted image was not stored");
                ServerEvent::image_failed(request_id, error.to_string())
            }
        };
        let _ = self.sender.send(&event);
    }

    /// Store one chunk of an upload and answer with the bytes received
    /// (`upload_progress`), the stored file's path (`upload_saved`) or why the
    /// upload ended (`upload_failed`), echoing the request's id. A failure
    /// removes what the upload wrote.
    async fn handle_upload(&self, req: &Request) {
        let id = req.request_id.clone();
        let event = match self.upload_chunk(req).await {
            Ok(Some(path)) => ServerEvent::upload_saved(&id, path.to_string_lossy()),
            Ok(None) => {
                let received = self
                    .uploads
                    .lock()
                    .expect("uploads")
                    .get(&id)
                    .map_or(0, Upload::received);
                ServerEvent::upload_progress(&id, received)
            }
            Err(error) => {
                warn!(request_id = %id, %error, "an upload failed");
                ServerEvent::upload_failed(&id, error.to_string(), error.code())
            }
        };
        let _ = self.sender.send(&event);
    }

    /// Write `req`'s chunk; the path once the file is complete.
    async fn upload_chunk(&self, req: &Request) -> Result<Option<PathBuf>, UploadError> {
        // Taken out while it is written; put back unless it failed or ended.
        let current = self
            .uploads
            .lock()
            .expect("uploads")
            .remove(&req.request_id);
        if req.data.len() > upload::MAX_CHUNK_ENCODED_LEN {
            return Err(UploadError::ChunkTooLarge);
        }
        let context = self.sender.delivery_context();
        let raw_lease = context
            .budget
            .reserve(req.data.len().div_ceil(4) * 3, false)
            .map_err(|error| {
                self.sender.close();
                UploadError::Io(std::io::Error::other(error))
            })?;
        let bytes = upload::decode_chunk(&req.data)?;
        let mut upload = match current {
            Some(upload) => upload,
            None if req.offset != 0 => return Err(UploadError::UnknownUpload),
            None => {
                if self.uploads.lock().expect("uploads").len() >= upload::MAX_IN_FLIGHT {
                    return Err(UploadError::TooMany);
                }
                let size = req.size.ok_or(UploadError::NoSize)?;
                if size > upload::MAX_FILE_BYTES {
                    return Err(UploadError::TooLarge);
                }
                let store = self.dispatcher.paste_dir.clone();
                let exact = req.exact.clone();
                let metadata = context
                    .budget
                    .charge(req.name.len().saturating_add(req.dir.len()), false, || {
                        (req.name.clone(), req.dir.clone())
                    })
                    .map_err(|error| {
                        self.sender.close();
                        UploadError::Io(std::io::Error::other(error))
                    })?;
                tokio::task::spawn_blocking(move || {
                    // Capture the whole guard: Rust's disjoint closure capture
                    // would otherwise move only `.value`, leaving its lease
                    // in the cancellable caller.
                    let metadata = metadata;
                    let (name, dir) = &metadata.value;
                    let folder = std::path::Path::new(dir);
                    match exact {
                        Some(exact) => Upload::begin_exact(folder, name, size, exact),
                        None if dir.is_empty() => {
                            Upload::begin(&store.ok_or(UploadError::NoDirectory)?, name, size)
                        }
                        None => Upload::begin_in_directory(folder, name, size),
                    }
                })
                .await
                .map_err(|error| UploadError::Io(std::io::Error::other(error)))??
            }
        };
        let offset = req.offset;
        let upload = tokio::task::spawn_blocking(move || {
            let _raw_lease = raw_lease;
            let result = upload.append(offset, &bytes).map(|()| upload);
            drop(bytes);
            result
        })
        .await
        .map_err(|error| UploadError::Io(std::io::Error::other(error)))??;
        if upload.is_complete() {
            return tokio::task::spawn_blocking(move || upload.finish().map(Some))
                .await
                .map_err(|error| UploadError::Io(std::io::Error::other(error)))?;
        }
        self.uploads
            .lock()
            .expect("uploads")
            .insert(req.request_id.clone(), upload);
        Ok(None)
    }

    /// Replay buffered output in binary frames of at most [`REPLAY_CHUNK`].
    fn send_replay(&self, sid: &str, output: Charged<Vec<u8>>) {
        for chunk in replayable(output).chunks(REPLAY_CHUNK) {
            if self.sender.send_binary(sid, chunk).is_err() {
                self.sender.close();
                break;
            }
        }
    }

    /// Forward live output until the session ends or the stream is cancelled. Replaces a
    /// stream this connection already had for the session.
    fn start_stream(
        &self,
        session: &Arc<dyn SessionHandle>,
        beginning: Option<Beginning>,
        mut stream: OutputStream,
        requests: Option<TerminalRequests>,
        sizes: tokio::sync::watch::Receiver<Option<SizeState>>,
        cancel: CancellationToken,
    ) {
        let sid = session.session_id().to_string();

        let sender = Arc::clone(&self.sender);
        let notify = self.dispatcher.notify.clone();
        let dispatcher = Arc::downgrade(&self.dispatcher);
        let redraw = move |sid: &str| {
            if let Some(dispatcher) = dispatcher.upgrade() {
                dispatcher.redraw(sid);
            }
        };
        let session = Arc::clone(session);
        let task_cancel = cancel.clone();
        let handle = tokio::spawn(async move {
            if let Some(beginning) = beginning {
                let sid = session.session_id();
                let sent = beginning.send(sender.as_ref(), sid, &mut stream, &sizes, &task_cancel);
                if !sent.await {
                    sender.close();
                    return;
                }
            }
            stream_output(session, stream, sizes, sender, task_cancel, notify, redraw).await;
        });

        let mut streams = self.streams.lock().unwrap();
        if let Some(prev) = streams.insert(
            sid,
            StreamEntry {
                requests,
                cancel,
                handle,
            },
        ) {
            // Callers stop the previous stream before subscribing, and one
            // connection handles one message at a time; should one remain,
            // keep only the newer stream, or output would arrive twice.
            prev.cancel.cancel();
            prev.handle.abort();
        }
    }

    /// Send the session's later sizes to this connection while it streams it.
    fn watch_size(
        &self,
        session: &Arc<dyn SessionHandle>,
        mut sizes: tokio::sync::watch::Receiver<Option<SizeState>>,
        requests: Option<TerminalRequests>,
        mut policy: sizing::SizePolicy,
        cancel: CancellationToken,
    ) {
        let sender = Arc::clone(&self.sender);
        let sid = session.session_id().to_string();
        let mut done_rx = session.done();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = done_rx.changed() => break,
                    result = sizes.changed() => {
                        if result.is_err() { break; }
                        let size = *sizes.borrow_and_update();
                        if let Some(size) = size {
                            if let Some(requests) = &requests {
                                // Physical changes already have a record. A policy
                                // change alone still needs an ordered size report.
                                if policy != size.policy {
                                    policy = size.policy;
                                    requests.report_size();
                                }
                            } else {
                                let _ = sender.send(&size_event(&sid, size));
                            }
                        }
                    }
                }
            }
        });
    }
}

fn size_event(session_id: &str, state: SizeState) -> ServerEvent {
    ServerEvent::size(
        session_id,
        state.size.cols,
        state.size.rows,
        state.policy.as_str(),
    )
}

fn replayable(output: Charged<Vec<u8>>) -> Charged<Vec<u8>> {
    output.map(|mut data| {
        crate::pty::replay::filter_in_place(&mut data);
        data
    })
}

/// Send the state of a terminal piece by piece as the connection has room,
/// since many terminals may need theirs at the same time. A stream that is
/// stopped leaves out the rest. `false` where the connection has ended.
async fn send_pieces(
    sender: &dyn Sender,
    sid: &str,
    bytes: &[u8],
    cancel: &CancellationToken,
) -> bool {
    let context = sender.delivery_context();
    for chunk in bytes.chunks(REPLAY_CHUNK) {
        tokio::select! { biased;
            _ = cancel.cancelled() => break,
            _ = context.room() => {}
        }
        if sender.send_binary(sid, chunk).is_err() {
            return false;
        }
    }
    true
}

/// The end marker follows in any case. Without it the client would refuse the
/// snapshot of the stream that replaces this one.
async fn send_checkpoint(
    sender: &dyn Sender,
    sid: &str,
    snapshot: &TerminalSnapshot,
    skipped: bool,
    cancel: &CancellationToken,
) -> bool {
    let size = (snapshot.cols, snapshot.rows);
    let begin = ServerEvent::terminal_snapshot(sid, snapshot.revision, size, skipped);
    sender.send(&begin).is_ok()
        && send_pieces(sender, sid, &snapshot.bytes, cancel).await
        && sender
            .send(&ServerEvent::terminal_ready(sid, snapshot.revision))
            .is_ok()
}

/// What precedes the records of a session. Its stream sends it and not the
/// attach request, since it may have to wait for room, and the client's other
/// requests must not.
struct Beginning {
    size: ServerEvent,
    state: Option<TerminalInitial>,
    attached: ServerEvent,
}

impl Beginning {
    /// `false` where the connection has ended.
    async fn send(
        self,
        sender: &dyn Sender,
        sid: &str,
        stream: &mut OutputStream,
        sizes: &tokio::sync::watch::Receiver<Option<SizeState>>,
        cancel: &CancellationToken,
    ) -> bool {
        if sender.send(&self.size).is_err() {
            return false;
        }
        let sent = match self.state {
            Some(TerminalInitial::Snapshot(state)) => {
                send_checkpoint(sender, sid, &state, false, cancel).await
            }
            Some(TerminalInitial::Replay(output)) => {
                send_pieces(sender, sid, &replayable(output), cancel).await
            }
            None => {
                let state = tokio::select! { biased;
                    _ = cancel.cancelled() => return true,
                    state = stream.next() => state,
                };
                match state {
                    Some(state) => forward(sender, sid, &state, sizes, cancel).await,
                    None => !stream.context().is_closed(),
                }
            }
        };
        sent && (cancel.is_cancelled() || sender.send(&self.attached).is_ok())
    }
}

enum OutputStream {
    /// Raw output. A reader that does not keep pace loses its connection.
    Bytes(queue::Receiver<Arc<[u8]>>),
    Ordered(Records),
}

/// The records of a session for one client. Where it does not keep pace, some
/// are left out, and it gets the state after them instead.
struct Records {
    /// Taken from the queue, but the connection has no room for it yet.
    next: Option<Charged<TerminalRecord>>,
    rx: queue::Receiver<TerminalRecord>,
    requests: TerminalRequests,
}

enum Next {
    Record(TerminalRecord),
    /// In place of the records that were left out.
    Current(TerminalSnapshot),
}

impl OutputStream {
    /// What the client gets next, once the connection has room for it. The
    /// future can be dropped at any time without losing anything.
    async fn next(&mut self) -> Option<Charged<Next>> {
        match self {
            Self::Bytes(rx) => rx
                .recv()
                .await
                .map(|chunk| chunk.map(|bytes| Next::Record(TerminalRecord::Output(bytes)))),
            Self::Ordered(records) => records.next().await,
        }
    }

    /// What is left once the stream ends early: its reader still had no room
    /// for all of it.
    async fn rest(&mut self) -> Option<Charged<Next>> {
        match self {
            Self::Bytes(_) => None,
            Self::Ordered(records) => records.rest().await,
        }
    }

    fn context(&self) -> &queue::Context {
        match self {
            Self::Bytes(rx) => rx.context(),
            Self::Ordered(records) => records.rx.context(),
        }
    }
}

impl Records {
    fn new(rx: queue::Receiver<TerminalRecord>, requests: TerminalRequests) -> Self {
        Self {
            next: None,
            rx,
            requests,
        }
    }

    async fn next(&mut self) -> Option<Charged<Next>> {
        loop {
            if self.requests.is_behind() {
                // Of no more use, and others may need the memory.
                self.discard();
                self.rx.context().room().await;
                return self.current().await;
            }
            if self.next.is_none() {
                tokio::select! { biased;
                    record = self.rx.recv() => self.next = Some(record?),
                    _ = self.requests.fell_behind() => continue,
                }
            }
            tokio::select! { biased;
                _ = self.rx.context().room() => {}
                _ = self.requests.fell_behind() => continue,
            }
            return self.next.take().map(|record| record.map(Next::Record));
        }
    }

    async fn rest(&mut self) -> Option<Charged<Next>> {
        if self.next.is_none() && self.rx.is_empty() && !self.requests.is_behind() {
            return None;
        }
        self.discard();
        self.rx.context().room().await;
        self.current().await
    }

    fn discard(&mut self) {
        self.next = None;
        while self.rx.try_recv().is_ok() {}
    }

    /// The state after everything the queue still holds, which it replaces.
    async fn current(&mut self) -> Option<Charged<Next>> {
        let since = tokio::time::Instant::now();
        loop {
            self.discard();
            match self.requests.catch_up(since.elapsed() >= UPDATE_GRACE) {
                CatchUp::Now(snapshot) => return Some(snapshot.map(Next::Current)),
                CatchUp::Later if !self.rx.context().is_closed() => {
                    tokio::time::sleep(UPDATE_GRACE / 20).await;
                }
                CatchUp::Later | CatchUp::Gone => return None,
            }
        }
    }
}

/// Send one of a session's records. `false` where the connection has ended.
async fn forward(
    sender: &dyn Sender,
    sid: &str,
    next: &Next,
    sizes: &tokio::sync::watch::Receiver<Option<SizeState>>,
    cancel: &CancellationToken,
) -> bool {
    let size = |cols, rows| {
        let policy = sizes
            .borrow()
            .map_or(sizing::SizePolicy::Active, |size| size.policy);
        sender
            .send(&ServerEvent::size(sid, cols, rows, policy.as_str()))
            .is_ok()
    };
    match next {
        Next::Record(TerminalRecord::Output(bytes)) => sender.send_binary(sid, bytes).is_ok(),
        Next::Record(TerminalRecord::Size(cols, rows)) => size(*cols, *rows),
        Next::Record(TerminalRecord::Snapshot(snapshot)) => {
            send_checkpoint(sender, sid, snapshot, false, cancel).await
        }
        Next::Current(snapshot) => {
            size(snapshot.cols, snapshot.rows)
                && send_checkpoint(sender, sid, snapshot, true, cancel).await
        }
    }
}

/// The least time between two redraws for a client that misses output. What a
/// program draws can put the client behind again, and everybody who shows the
/// session sees its PTY change.
const REDRAW_PAUSE: Duration = Duration::from_secs(5);

/// Background task that forwards a session's output subscription to the
/// client and sends `closed` once the session has ended.
///
/// Cancelling it (detach, close, disconnect, a replacing stream) ends only
/// this subscription; the session keeps reading its output.
async fn stream_output(
    session: Arc<dyn SessionHandle>,
    mut receiver: OutputStream,
    sizes: tokio::sync::watch::Receiver<Option<SizeState>>,
    sender: Arc<dyn Sender>,
    cancel: CancellationToken,
    notify: Option<Arc<Mutex<NotificationEngine>>>,
    redraw: impl Fn(&str),
) {
    let sid = session.session_id();
    let mut done_rx = session.done();
    let mut output_ended = false;
    let mut exited = false;
    let mut deadline = None;
    let (mut redraw_at, mut redrawn) = (None, None);

    while !(output_ended && exited) {
        if cancel.is_cancelled() {
            return;
        }
        tokio::select! {
            _ = cancel.cancelled() => return,
            next = receiver.next(), if !output_ended => match next {
                Some(next) => {
                    if !forward(sender.as_ref(), sid, &next, &sizes, &cancel).await {
                        sender.close();
                        return;
                    }
                    // What the program has drawn before that end of its output
                    // is missing on the client, and it will not come by itself.
                    if matches!(&next.value, Next::Current(state) if !state.complete) {
                        let now = tokio::time::Instant::now();
                        let earliest = redrawn.map_or(now, |last| last + REDRAW_PAUSE);
                        redraw_at.get_or_insert(earliest.max(now));
                    }
                }
                None => {
                    if receiver.context().is_closed() { sender.close(); return; }
                    output_ended = true;
                    deadline.get_or_insert_with(|| tokio::time::Instant::now() + EXIT_GRACE);
                }
            },
            // An error means the exit watcher is gone, which it only is once
            // the process has exited.
            _ = async { let _ = done_rx.wait_for(|done| *done).await; }, if !exited => {
                exited = true;
                deadline.get_or_insert_with(|| tokio::time::Instant::now() + EXIT_GRACE);
            }
            _ = tokio::time::sleep_until(redraw_at.unwrap_or_else(tokio::time::Instant::now)),
                if redraw_at.is_some() => {
                redraw_at = None;
                redrawn = Some(tokio::time::Instant::now());
                redraw(sid);
            }
            _ = tokio::time::sleep_until(deadline.unwrap_or_else(tokio::time::Instant::now)),
                if deadline.is_some() => break,
        }
    }

    let rest = tokio::select! { biased;
        _ = cancel.cancelled() => return,
        rest = receiver.rest() => rest,
    };
    if let Some(next) = rest {
        forward(sender.as_ref(), sid, &next, &sizes, &cancel).await;
    }
    if cancel.is_cancelled() {
        return;
    }

    let exit_code = session.exit_code();
    if let Some(ref notify) = notify {
        if session.claim_exit_report() {
            let engine = notify.lock().unwrap();
            engine.on_session_exit(session.session_id(), exit_code, session.closed_on_request());
        }
    }
    let result = session.process_result();
    let _ = sender.send(&ServerEvent::session_closed_result(
        session.session_id(),
        result
            .as_ref()
            .and_then(|r| r.exit_code)
            .and_then(|code| i32::try_from(code).ok()),
        result.and_then(|r| r.signal),
    ));
}

/// Feed foreground-process changes to the notification engine.
async fn watch_foreground_process(
    session: Arc<dyn SessionHandle>,
    cancel: CancellationToken,
    notify: Arc<Mutex<NotificationEngine>>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    let mut done = session.done();
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = done.changed() => break,
            _ = interval.tick() => {
                let info = session.title();
                notify.lock().unwrap().on_proc_update(
                    session.session_id(),
                    &info.proc,
                    &info.cmdline,
                    info.base_shell,
                );
            }
        }
    }
}

/// Background task that hands OSC 133 semantic events to the notification
/// engine. The boundaries are not sent to clients: no window reads them.
async fn watch_semantic(
    session: Arc<dyn SessionHandle>,
    cancel: CancellationToken,
    notify: Arc<Mutex<NotificationEngine>>,
) {
    let mut rx = session.semantic_watch();
    let mut done_rx = session.done();
    let sid = session.session_id().to_string();

    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = done_rx.changed() => break,
            result = rx.changed() => {
                if result.is_err() { break; }
                let event = match rx.borrow_and_update().clone() {
                    Some(e) => e,
                    None => continue, // Skip the initial synthetic None
                };

                // A program that reports its status tells through it instead.
                let reports_status = matches!(
                    event.action,
                    crate::pty::osc::SemanticAction::CommandFinished { .. }
                ) && session.program_status().record.is_some();
                let engine = notify.lock().unwrap();
                engine.on_semantic_event(&sid, &event.action, reports_status);
            }
        }
    }
}

/// Background task that reacts to BEL events and forwards them to clients.
async fn watch_bell(
    session: Arc<dyn SessionHandle>,
    sender: Arc<dyn Sender>,
    cancel: CancellationToken,
) {
    let mut rx = session.bell_watch();
    let mut done_rx = session.done();
    let sid = session.session_id().to_string();

    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = done_rx.changed() => break,
            result = rx.changed() => {
                if result.is_err() { break; }
                let event = *rx.borrow_and_update();
                if event.is_none() { continue; } // Skip initial synthetic None

                let _ = sender.send(&ServerEvent::bell(sid.clone()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ServerEvent;
    use crate::pty::Subscription;
    use crate::pty::{
        BellEvent, CreateSessionOpts, PtyError, SemanticEvent, SemanticState, SessionStats,
        TitleInfo,
    };
    use splitty_transport::budget::ROOM_ITEMS;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use tokio::sync::watch;

    // ---- Mock SessionHandle ----

    struct MockSession {
        id: String,
        written: Mutex<Vec<Vec<u8>>>,
        write_gate: Option<Arc<tokio::sync::Notify>>,
        /// Everything the session has "printed"; doubles as its scrollback.
        output: Mutex<MockOutput>,
        /// Printed by `subscribe` itself, after registering the subscriber,
        /// standing in for a reader thread that records a chunk meanwhile.
        print_on_subscribe: Vec<u8>,
        resizes: Mutex<Vec<(u16, u16)>>,
        title: TitleInfo,
        closed: AtomicBool,
        exit_code: AtomicI32,
        exit_reported: AtomicBool,
        #[expect(
            dead_code,
            reason = "held so the done channel stays open; dropping it would end every output stream at once"
        )]
        done_tx: watch::Sender<bool>,
        done_rx: watch::Receiver<bool>,
    }

    #[derive(Default)]
    struct MockOutput {
        history: Vec<u8>,
        subscribers: Vec<splitty_transport::queue::Sender<Arc<[u8]>>>,
    }

    impl MockSession {
        fn new(id: &str) -> Self {
            let (done_tx, done_rx) = watch::channel(false);
            Self {
                id: id.to_string(),
                written: Mutex::new(Vec::new()),
                write_gate: None,
                output: Mutex::new(MockOutput::default()),
                print_on_subscribe: Vec::new(),
                resizes: Mutex::new(Vec::new()),
                title: TitleInfo::default(),
                closed: AtomicBool::new(false),
                exit_code: AtomicI32::new(0),
                exit_reported: AtomicBool::new(false),
                done_tx,
                done_rx,
            }
        }

        fn with_scrollback(self, data: Vec<u8>) -> Self {
            self.output.lock().unwrap().history = data;
            self
        }

        fn printing_on_subscribe(mut self, data: Vec<u8>) -> Self {
            self.print_on_subscribe = data;
            self
        }

        /// Record output the way the reader thread does.
        fn print(&self, data: &[u8]) {
            let mut output = self.output.lock().unwrap();
            output.history.extend_from_slice(data);
            let chunk: Arc<[u8]> = Arc::from(data);
            output
                .subscribers
                .retain(|tx| tx.send(data.len(), false, || Arc::clone(&chunk)).is_ok());
        }
    }

    #[async_trait::async_trait]
    impl SessionHandle for MockSession {
        fn session_id(&self) -> &str {
            &self.id
        }

        fn subscribe_with(&self, context: splitty_transport::queue::Context) -> Subscription {
            let (tx, receiver) = context.channel(splitty_transport::queue::QUEUE_ITEMS);
            let snapshot = {
                let mut output = self.output.lock().unwrap();
                output.subscribers.push(tx);
                context
                    .budget
                    .charge(output.history.len(), false, || output.history.clone())
                    .unwrap()
            };
            if !self.print_on_subscribe.is_empty() {
                self.print(&self.print_on_subscribe);
            }
            Subscription { snapshot, receiver }
        }

        async fn write(&self, data: &[u8]) -> std::io::Result<()> {
            if let Some(gate) = &self.write_gate {
                gate.notified().await;
            }
            if self.closed.load(Ordering::SeqCst) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "fixture closed",
                ));
            }
            self.written.lock().unwrap().push(data.to_vec());
            Ok(())
        }

        fn resize(&self, cols: u16, rows: u16) -> std::io::Result<()> {
            self.resizes.lock().unwrap().push((cols, rows));
            Ok(())
        }

        fn size(&self) -> Option<(u16, u16)> {
            self.resizes.lock().unwrap().last().copied()
        }

        fn close(&self) -> std::io::Result<()> {
            self.closed.store(true, Ordering::SeqCst);
            Ok(())
        }

        fn done(&self) -> watch::Receiver<bool> {
            self.done_rx.clone()
        }

        fn exit_code(&self) -> i32 {
            self.exit_code.load(Ordering::SeqCst)
        }

        fn title(&self) -> TitleInfo {
            self.title.clone()
        }

        fn osc_title_watch(&self) -> watch::Receiver<crate::pty::OscTitleEvent> {
            watch::channel(crate::pty::OscTitleEvent::default()).1
        }

        fn semantic_state(&self) -> SemanticState {
            SemanticState::default()
        }

        fn semantic_watch(&self) -> watch::Receiver<SemanticEvent> {
            watch::channel(None).1
        }

        fn bell_watch(&self) -> watch::Receiver<BellEvent> {
            watch::channel(None).1
        }

        fn scrollback(&self) -> Vec<u8> {
            self.output.lock().unwrap().history.clone()
        }

        fn stats(&self) -> Option<SessionStats> {
            None
        }

        fn claim_exit_report(&self) -> bool {
            !self.exit_reported.swap(true, Ordering::SeqCst)
        }
    }

    // ---- Mock Backend ----

    struct MockBackend {
        sessions: Mutex<HashMap<String, Arc<MockSession>>>,
        next_id: Mutex<String>,
    }

    impl MockBackend {
        fn new() -> Self {
            Self {
                sessions: Mutex::new(HashMap::new()),
                next_id: Mutex::new("test-session-1".to_string()),
            }
        }

        fn with_session(self, session: Arc<MockSession>) -> Self {
            self.sessions
                .lock()
                .unwrap()
                .insert(session.id.clone(), session);
            self
        }
    }

    #[async_trait::async_trait]
    impl Backend for MockBackend {
        async fn create(
            &self,
            opts: CreateSessionOpts,
        ) -> Result<Arc<dyn SessionHandle>, PtyError> {
            let id = if opts.id.is_empty() {
                self.next_id.lock().unwrap().clone()
            } else {
                opts.id
            };
            let session = Arc::new(MockSession::new(&id));
            self.sessions
                .lock()
                .unwrap()
                .insert(id, Arc::clone(&session));
            Ok(session as Arc<dyn SessionHandle>)
        }

        fn get(&self, id: &str) -> Option<Arc<dyn SessionHandle>> {
            self.sessions
                .lock()
                .unwrap()
                .get(id)
                .map(|s| Arc::clone(s) as Arc<dyn SessionHandle>)
        }

        fn close(&self, id: &str) -> Result<(), PtyError> {
            if let Some(s) = self.sessions.lock().unwrap().remove(id) {
                s.closed.store(true, Ordering::SeqCst);
            }
            Ok(())
        }

        fn close_all(&self) {
            let sessions = self.sessions.lock().unwrap();
            for s in sessions.values() {
                s.closed.store(true, Ordering::SeqCst);
            }
        }

        fn sessions(&self) -> Vec<Arc<dyn SessionHandle>> {
            self.sessions
                .lock()
                .unwrap()
                .values()
                .map(|s| Arc::clone(s) as Arc<dyn SessionHandle>)
                .collect()
        }
    }

    // ---- Mock Sender ----

    struct MockSender {
        context: splitty_transport::queue::Context,
        events: Mutex<Vec<ServerEvent>>,
        binary_chunks: Mutex<Vec<(String, Vec<u8>)>>,
        /// "binary", or the event's wire type, in the order sent.
        order: Mutex<Vec<String>>,
        /// A payload whose send blocks until the paired sender fires, to hold
        /// a stream in the middle of forwarding a chunk.
        hold: Mutex<Option<(Vec<u8>, std::sync::mpsc::Receiver<()>)>>,
        holding: AtomicBool,
    }

    impl MockSender {
        fn new() -> Self {
            Self {
                context: splitty_transport::queue::Context::default(),
                events: Mutex::new(Vec::new()),
                binary_chunks: Mutex::new(Vec::new()),
                order: Mutex::new(Vec::new()),
                hold: Mutex::new(None),
                holding: AtomicBool::new(false),
            }
        }

        /// Block the send of `payload` until `release` fires.
        fn hold_send_of(&self, payload: &[u8], release: std::sync::mpsc::Receiver<()>) {
            *self.hold.lock().unwrap() = Some((payload.to_vec(), release));
        }

        fn order(&self) -> Vec<String> {
            self.order.lock().unwrap().clone()
        }

        /// All binary output for one session, in order.
        fn output(&self, session_id: &str) -> Vec<u8> {
            self.binary_chunks()
                .into_iter()
                .filter(|(sid, _)| sid == session_id)
                .flat_map(|(_, data)| data)
                .collect()
        }

        fn events(&self) -> Vec<ServerEvent> {
            self.events.lock().unwrap().clone()
        }

        fn binary_chunks(&self) -> Vec<(String, Vec<u8>)> {
            self.binary_chunks.lock().unwrap().clone()
        }
    }

    impl Sender for MockSender {
        fn delivery_context(&self) -> splitty_transport::queue::Context {
            self.context.clone()
        }
        fn send(
            &self,
            event: &ServerEvent,
        ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
            let kind = serde_json::to_value(event)
                .ok()
                .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(str::to_string))
                .unwrap_or_default();
            self.order.lock().unwrap().push(kind);
            self.events.lock().unwrap().push(event.clone());
            Ok(())
        }

        fn send_binary(
            &self,
            session_id: &str,
            data: &[u8],
        ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
            let held = {
                let mut hold = self.hold.lock().unwrap();
                match hold.take() {
                    Some((payload, release)) if payload == data => Some(release),
                    other => {
                        *hold = other;
                        None
                    }
                }
            };
            if let Some(release) = held {
                self.holding.store(true, Ordering::SeqCst);
                let _ = release.recv();
            }
            self.order.lock().unwrap().push("binary".to_string());
            self.binary_chunks
                .lock()
                .unwrap()
                .push((session_id.to_string(), data.to_vec()));
            Ok(())
        }
    }

    // ---- Tests ----

    #[tokio::test]
    async fn two_attaches_share_the_started_managed_program() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(crate::pty::manager::Manager::new());
        let mut opts = sh_opts("managed-session", "");
        opts.dir = std::env::temp_dir().to_string_lossy().into_owned();
        let session = backend
            .create_program(
                opts,
                vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    "printf started-once; read line; printf '%s' \"$line\"".into(),
                ],
            )
            .await
            .expect("job");
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));
        let a = Arc::new(MockSender::new());
        let b = Arc::new(MockSender::new());
        let first = dispatcher.new_connection(a.clone());
        let second = dispatcher.new_connection(b.clone());
        let request = attach("managed-session");
        tokio::join!(first.handle(&request), second.handle(&request));
        assert_eq!(backend.sessions().len(), 1);
        session.write(b"finished\n").await.expect("input");
        assert!(
            wait_until(Duration::from_secs(5), || !closed_events(&a).is_empty()
                && !closed_events(&b).is_empty())
            .await
        );
        assert!(text(&a.output("managed-session")).contains("started-once"));
        assert!(text(&b.output("managed-session")).contains("started-once"));
        backend.close_all();
    }

    #[tokio::test]
    async fn removed_session_types_are_unknown() {
        let dispatcher = Arc::new(Dispatcher::new(Arc::new(MockBackend::new())));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());
        for kind in ["create", "close"] {
            conn.handle(&Request {
                msg_type: kind.into(),
                ..Default::default()
            })
            .await;
        }
        for (event, kind) in sender.events().iter().zip(["create", "close"]) {
            assert!(matches!(event, ServerEvent::Error { error, .. }
                if error == &format!("unknown message type: {kind}")));
        }
        assert_eq!(sender.events().len(), 2);
    }

    #[tokio::test]
    async fn foreground_changes_still_notify_without_a_title_event() {
        let mut fixture = MockSession::new("foreground");
        fixture.title = TitleInfo {
            proc: "sh".into(),
            base_shell: true,
            ..Default::default()
        };
        let backend = MockBackend::new().with_session(Arc::new(fixture));
        let sender = Arc::new(MockSender::new());
        let notices = sender.clone();
        let notification = NotificationEngine::new(Box::new(move |event| {
            notices.send(&event).unwrap();
        }));
        let notification = Arc::new(Mutex::new(notification));
        let mut dispatcher = Dispatcher::new(Arc::new(backend));
        dispatcher.notify = Some(notification.clone());
        let connection = Arc::new(dispatcher).new_connection(sender.clone());
        connection.handle(&attach("foreground")).await;
        notification
            .lock()
            .unwrap()
            .on_proc_update("foreground", "editor", "editor file", false);
        assert!(
            wait_until(Duration::from_secs(3), || sender
                .order()
                .iter()
                .any(|kind| kind == "process.finished"))
            .await
        );
        assert!(sender.order().iter().all(|kind| kind != "title"));
    }

    #[tokio::test]
    async fn test_handle_input() {
        let session = Arc::new(MockSession::new("sess-input"));
        let backend = Arc::new(MockBackend::new().with_session(session.clone()));
        let dispatcher = Arc::new(Dispatcher::new(backend));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());

        conn.handle(&Request {
            msg_type: MSG_INPUT.to_string(),
            id: "sess-input".to_string(),
            data: b"hello\n".to_vec(),
            ..Default::default()
        })
        .await;

        let written = session.written.lock().unwrap();
        assert_eq!(written.len(), 1);
        assert_eq!(written[0], b"hello\n");
    }

    #[tokio::test]
    async fn byte_input_preserves_order_authority_limits_and_write_errors() {
        use base64::Engine as _;
        let session = Arc::new(MockSession::new("bytes"));
        let dispatcher = Arc::new(Dispatcher::new(Arc::new(
            MockBackend::new().with_session(session.clone()),
        )));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());
        let encoded = |id: &str, bytes: &[u8]| Request {
            msg_type: MSG_INPUT_BYTES.into(),
            id: id.into(),
            data: base64::engine::general_purpose::STANDARD
                .encode(bytes)
                .into_bytes(),
            ..Default::default()
        };
        conn.handle(&input("bytes", b"before")).await;
        conn.handle(&encoded("bytes", b"\x00\x80\xff\x1b[M")).await;
        conn.handle(&input("bytes", b"\x1b[200~one\ntwo\x1b[201~"))
            .await;
        assert!(conn.attached_sessions().is_empty());
        assert_eq!(
            *session.written.lock().unwrap(),
            [
                b"before".to_vec(),
                b"\x00\x80\xff\x1b[M".to_vec(),
                b"\x1b[200~one\ntwo\x1b[201~".to_vec()
            ]
        );
        conn.handle(&encoded("bytes", &vec![0xff; MAX_INPUT_BYTES]))
            .await;
        assert_eq!(session.written.lock().unwrap()[3].len(), MAX_INPUT_BYTES);
        for data in [
            b"%%%=".to_vec(),
            b"YQ".to_vec(),
            b"YR==".to_vec(),
            vec![b'A'; MAX_INPUT_ENCODED_BYTES + 1],
            encoded("bytes", &vec![0xff; MAX_INPUT_BYTES + 1]).data,
        ] {
            conn.handle(&Request {
                msg_type: MSG_INPUT_BYTES.into(),
                id: "bytes".into(),
                data,
                ..Default::default()
            })
            .await;
        }
        assert_eq!(
            session.written.lock().unwrap().len(),
            4,
            "invalid input must never partially write"
        );
        assert_eq!(sender.events().len(), 5);
        conn.handle(&encoded("absent", b"\xff")).await;
        let last = serde_json::to_value(sender.events().last().unwrap()).unwrap();
        assert_eq!(last["sessionId"], "absent");
        assert_eq!(last["error"], "session not found");
        session.closed.store(true, Ordering::SeqCst);
        conn.handle(&encoded("bytes", b"\xff")).await;
        let last = serde_json::to_value(sender.events().last().unwrap()).unwrap();
        assert_eq!(last["sessionId"], "bytes");
        assert!(last["error"].as_str().unwrap().starts_with("write failed:"));
        assert_eq!(
            sender.context.budget.used(),
            0,
            "decode leases return on every outcome"
        );
    }

    #[tokio::test]
    async fn byte_input_keeps_decoded_storage_charged_through_write_and_cancellation() {
        use base64::Engine as _;
        let gate = Arc::new(tokio::sync::Notify::new());
        let mut fixture = MockSession::new("held");
        fixture.write_gate = Some(gate.clone());
        let session = Arc::new(fixture);
        let dispatcher = Arc::new(Dispatcher::new(Arc::new(
            MockBackend::new().with_session(session.clone()),
        )));
        let sender = Arc::new(MockSender::new());
        let req = Request {
            msg_type: MSG_INPUT_BYTES.into(),
            id: "held".into(),
            data: base64::engine::general_purpose::STANDARD
                .encode([0xff; 48])
                .into_bytes(),
            ..Default::default()
        };
        for cancel in [false, true] {
            let conn = dispatcher.new_connection(sender.clone());
            let req = req.clone();
            let write = tokio::spawn(async move { conn.handle(&req).await });
            tokio::time::timeout(Duration::from_secs(2), async {
                while sender.context.budget.used() == 0 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert_eq!(sender.context.budget.used(), 48);
            if cancel {
                write.abort();
                assert!(write.await.unwrap_err().is_cancelled());
            } else {
                gate.notify_one();
                write.await.unwrap();
            }
            assert_eq!(sender.context.budget.used(), 0);
        }
        assert_eq!(session.written.lock().unwrap().len(), 1);
        let mut sender = MockSender::new();
        sender.context.budget = splitty_transport::budget::ConnectionBudget::new(
            splitty_transport::budget::ProcessBudget::new(32, 0),
            32,
            0,
        );
        let sender = Arc::new(sender);
        dispatcher.new_connection(sender.clone()).handle(&req).await;
        assert_eq!(session.written.lock().unwrap().len(), 1);
        let error = serde_json::to_value(sender.events().last().unwrap()).unwrap();
        assert_eq!(error["error"], "terminal input budget exhausted");
        assert_eq!(sender.context.budget.used(), 0);
    }

    #[tokio::test]
    async fn test_handle_detach() {
        let session = Arc::new(MockSession::new("sess-detach"));
        let backend = Arc::new(MockBackend::new().with_session(session));
        let dispatcher = Arc::new(Dispatcher::new(backend));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());

        conn.handle(&attach("sess-detach")).await;

        tokio::task::yield_now().await;

        // Verify stream exists
        assert!(conn.streams.lock().unwrap().contains_key("sess-detach"));

        // Detach
        conn.handle(&Request {
            msg_type: MSG_DETACH.to_string(),
            id: "sess-detach".to_string(),
            ..Default::default()
        })
        .await;

        // Stream should be removed
        assert!(!conn.streams.lock().unwrap().contains_key("sess-detach"));

        conn.close();
    }

    #[tokio::test]
    async fn replay_filters_queries_and_clipboard_before_attached_but_live_bytes_survive() {
        let mut history = vec![b'x'; REPLAY_CHUNK - 3];
        history.extend_from_slice(b"\x1b]52;c;Y29weQ==\x07\x1b[6n\x1b[31mred\x1b[0m");
        let session = Arc::new(
            MockSession::new("safe-replay")
                .with_scrollback(history)
                .printing_on_subscribe(b"\x1b[6n".to_vec()),
        );
        let backend = Arc::new(MockBackend::new().with_session(session));
        let dispatcher = Arc::new(Dispatcher::new(backend));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());
        conn.handle(&Request {
            msg_type: MSG_ATTACH.into(),
            id: "safe-replay".into(),
            ..Default::default()
        })
        .await;
        tokio::task::yield_now().await;
        let output: Vec<_> = sender
            .binary_chunks()
            .into_iter()
            .flat_map(|(_, bytes)| bytes)
            .collect();
        let mut expected = vec![b'x'; REPLAY_CHUNK - 3];
        expected.extend_from_slice(b"\x1b[31mred\x1b[0m\x1b[6n");
        assert_eq!(output, expected);
        let order = sender.order();
        let attached = order
            .iter()
            .position(|kind| kind == "attached")
            .expect("attached");
        assert_eq!(order.last().map(String::as_str), Some("binary"));
        assert!(attached > 0);
        conn.close();
    }

    #[tokio::test]
    async fn test_scrollback_replay_chunking() {
        // Create scrollback data larger than one chunk (32768 bytes)
        let scrollback_size = 32768 * 2 + 1000; // 2 full chunks + partial
        let scrollback_data = vec![b'x'; scrollback_size];

        let session =
            Arc::new(MockSession::new("sess-scroll").with_scrollback(scrollback_data.clone()));
        let backend = Arc::new(MockBackend::new().with_session(session));
        let dispatcher = Arc::new(Dispatcher::new(backend));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());

        conn.handle(&Request {
            msg_type: MSG_ATTACH.to_string(),
            id: "sess-scroll".to_string(),
            cols: 80,
            rows: 24,
            ..Default::default()
        })
        .await;

        tokio::task::yield_now().await;

        let chunks = sender.binary_chunks();
        assert_eq!(
            chunks.len(),
            3,
            "should send 3 chunks for {} bytes",
            scrollback_size
        );

        // First two chunks should be exactly 32768 bytes
        assert_eq!(chunks[0].1.len(), 32768);
        assert_eq!(chunks[1].1.len(), 32768);
        // Last chunk should be the remainder
        assert_eq!(chunks[2].1.len(), 1000);

        // All chunks should have the correct session ID
        for (sid, _) in &chunks {
            assert_eq!(sid, "sess-scroll");
        }

        // Reassemble and verify data integrity
        let mut reassembled = Vec::new();
        for (_, data) in &chunks {
            reassembled.extend_from_slice(data);
        }
        assert_eq!(reassembled, scrollback_data);

        // The replay comes first, then the "attached" event.
        assert_eq!(sender.order(), ["binary", "binary", "binary", "attached"]);

        conn.close();
    }

    /// terminal-sessions, No gap between replay and live output: output the
    /// session records while the client subscribes arrives exactly once,
    /// after the replay and after `attached`.
    #[tokio::test]
    async fn no_gap_between_replay_and_live_output() {
        let session = Arc::new(
            MockSession::new("sess-gap")
                .with_scrollback(b"replayed;".to_vec())
                .printing_on_subscribe(b"during-subscribe;".to_vec()),
        );
        let backend = Arc::new(MockBackend::new().with_session(session.clone()));
        let dispatcher = Arc::new(Dispatcher::new(backend));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());

        conn.handle(&attach("sess-gap")).await;
        session.print(b"later;");

        let expected = b"replayed;during-subscribe;later;";
        wait_until(Duration::from_secs(5), || {
            sender.output("sess-gap").len() >= expected.len()
        })
        .await;
        assert_eq!(
            String::from_utf8_lossy(&sender.output("sess-gap")),
            String::from_utf8_lossy(expected)
        );
        assert_eq!(sender.order(), ["binary", "attached", "binary", "binary"]);

        conn.close();
    }

    /// A replacing attach waits until the connection's previous stream of the
    /// session has stopped: a chunk that stream is still forwarding arrives
    /// before the new replay, never after it, where it would repeat a byte the
    /// replay already holds.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn replacing_attach_waits_for_the_previous_stream() {
        let session = Arc::new(MockSession::new("sess-replace").with_scrollback(b"old;".to_vec()));
        let backend = Arc::new(MockBackend::new().with_session(session.clone()));
        let dispatcher = Arc::new(Dispatcher::new(backend));
        let sender = Arc::new(MockSender::new());
        let (release, gate) = std::sync::mpsc::channel();
        sender.hold_send_of(b"in-flight;", gate);
        let conn = dispatcher.new_connection(sender.clone());

        conn.handle(&attach("sess-replace")).await;
        session.print(b"in-flight;");
        let held = wait_until(Duration::from_secs(5), || {
            sender.holding.load(Ordering::SeqCst)
        })
        .await;
        assert!(held, "the first stream never started forwarding the chunk");

        // Let the held chunk go only once the second attach has had time to
        // take its snapshot, had it not waited.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            let _ = release.send(());
        });
        conn.handle(&attach("sess-replace")).await;

        let chunks: Vec<String> = sender
            .binary_chunks()
            .into_iter()
            .map(|(_, data)| String::from_utf8_lossy(&data).into_owned())
            .collect();
        assert_eq!(chunks, ["old;", "in-flight;", "old;in-flight;"]);
        assert_eq!(
            sender.order(),
            ["binary", "attached", "binary", "binary", "attached"]
        );

        conn.close();
    }

    #[tokio::test]
    async fn test_close_non_mux_closes_sessions() {
        let session = Arc::new(MockSession::new("sess-nm"));
        let backend = Arc::new(MockBackend::new().with_session(session));
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender);

        conn.handle(&attach("sess-nm")).await;

        tokio::task::yield_now().await;

        // Session should exist
        assert!(backend.get("sess-nm").is_some());

        // Close connection (not mux managed)
        assert!(!conn.mux_managed);
        conn.close();

        // Session should be closed in backend
        assert!(backend.get("sess-nm").is_none());
    }

    #[tokio::test]
    async fn test_close_mux_managed_keeps_sessions() {
        let session = Arc::new(MockSession::new("sess-mux"));
        let backend = Arc::new(MockBackend::new().with_session(session));
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));
        let sender = Arc::new(MockSender::new());
        let mut conn = dispatcher.new_connection(sender);
        conn.mux_managed = true;

        conn.handle(&attach("sess-mux")).await;

        tokio::task::yield_now().await;

        // Session should exist
        assert!(backend.get("sess-mux").is_some());

        // Close connection (mux managed)
        conn.close();

        // Session should still exist in backend
        assert!(backend.get("sess-mux").is_some());
    }

    // ---- Pasted images ----

    const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

    fn save_image(request_id: &str, data: Vec<u8>) -> Request {
        Request {
            msg_type: MSG_SAVE_IMAGE.to_string(),
            request_id: request_id.to_string(),
            data,
            ..Default::default()
        }
    }

    fn encode_base64(bytes: &[u8]) -> Vec<u8> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .encode(bytes)
            .into_bytes()
    }

    /// A connection whose pasted images go to `dir`.
    fn paste_connection(dir: &std::path::Path, sender: Arc<MockSender>) -> Connection {
        let mut dispatcher = Dispatcher::new(Arc::new(MockBackend::new()));
        dispatcher.paste_dir = Some(dir.to_path_buf());
        Arc::new(dispatcher).new_connection(sender)
    }

    #[test]
    fn cancelled_transfer_workers_retain_only_their_live_reservations_until_completion() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            for image in [true, false] {
                let tmp = tempfile::tempdir().unwrap();
                let sender = Arc::new(MockSender::new());
                let budget = sender.context.budget.clone();
                let conn = paste_connection(tmp.path(), sender);
                // Occupy the only blocking thread so the real image task queues.
                // Dropping release on any panic also unblocks runtime cleanup.
                let (release, blocked) = std::sync::mpsc::channel::<()>();
                let (started, starting) = tokio::sync::oneshot::channel();
                let blocker = tokio::task::spawn_blocking(move || {
                    let _ = started.send(());
                    let _ = blocked.recv();
                });
                starting.await.unwrap();
                let encoded = encode_base64(&[PNG_SIGNATURE, &[1; 1024]].concat());
                let encoded_size = encoded.len();
                let mut request = save_image("cancelled", encoded);
                let metadata = if image {
                    0
                } else {
                    request.msg_type = MSG_UPLOAD.into();
                    request.name = "partial.png".into();
                    request.dir = tmp.path().to_str().unwrap().into();
                    request.size = Some(2048);
                    request.name.len() + request.dir.len()
                };
                let expected = encoded_size + encoded_size.div_ceil(4) * 3 + 2 * metadata;
                let request = budget
                    .reserve(encoded_size + metadata, false)
                    .unwrap()
                    .charge(request);
                let task = tokio::spawn(async move {
                    conn.handle_charged(request).await;
                });
                tokio::time::timeout(Duration::from_secs(2), async {
                    while budget.used() != expected {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap();
                task.abort();
                assert!(task.await.unwrap_err().is_cancelled());
                assert_eq!(
                    budget.used(),
                    if image { expected } else { metadata },
                    "only allocations owned by the queued worker survive caller cancellation"
                );
                drop(release);
                blocker.await.unwrap();
                tokio::time::timeout(Duration::from_secs(2), async {
                    while budget.used() != 0 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap();
                assert_eq!(budget.data.high_water(), expected);
            }
        });
    }

    /// terminal-sessions, Image Upload, A screenshot: the PNG is stored with
    /// mode 0600 and the answer carries the request id and the absolute path.
    #[tokio::test]
    async fn save_image_stores_a_png_and_answers_its_path() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("splitty").join("paste");
        let sender = Arc::new(MockSender::new());
        let conn = paste_connection(&dir, sender.clone());
        let png = [PNG_SIGNATURE, &[1u8; 200 * 1024]].concat();

        conn.handle(&save_image("r1", encode_base64(&png))).await;

        let events = sender.events();
        let [event @ ServerEvent::ImageSaved {
            request_id, path, ..
        }] = &events[..]
        else {
            panic!("expected one image_saved, got {events:?}");
        };
        assert_eq!(request_id, "r1");
        let path = std::path::Path::new(path);
        assert!(path.is_absolute(), "{path:?}");
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert_eq!(path.extension().unwrap(), "png");
        assert_eq!(std::fs::read(path).unwrap(), png);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let json = serde_json::to_value(event).unwrap();
        assert_eq!(json["type"], "image_saved");
        assert_eq!(json["requestId"], "r1");
    }

    /// terminal-sessions, Image Upload, Not an image and Too large, and data
    /// that is not base64: `image_failed` with the request id, nothing stored.
    #[tokio::test]
    async fn save_image_refuses_and_stores_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("paste");
        let mut too_large = PNG_SIGNATURE.to_vec();
        too_large.resize(11 * 1024 * 1024, 0);
        let cases = [
            ("not-an-image", encode_base64(b"#!/bin/sh\necho pasted\n")),
            ("invalid-base64", b"%%% not base64 %%%".to_vec()),
            ("too-large", encode_base64(&too_large)),
        ];

        for (request_id, data) in cases {
            let sender = Arc::new(MockSender::new());
            let conn = paste_connection(&dir, sender.clone());

            conn.handle(&save_image(request_id, data)).await;

            let events = sender.events();
            let [event @ ServerEvent::ImageFailed {
                request_id: echoed,
                error,
                ..
            }] = &events[..]
            else {
                panic!("{request_id}: expected one image_failed, got {events:?}");
            };
            assert_eq!(echoed, request_id);
            assert!(!error.is_empty());
            let json = serde_json::to_value(event).unwrap();
            assert_eq!(json["type"], "image_failed");
            assert_eq!(json["requestId"], request_id);
            assert!(!dir.exists(), "{request_id}: something was stored");
        }
    }

    // ---- Uploaded files ----

    fn upload_chunk(
        request_id: &str,
        offset: u64,
        bytes: &[u8],
        first: Option<(&str, u64)>,
    ) -> Request {
        Request {
            msg_type: MSG_UPLOAD.to_string(),
            request_id: request_id.to_string(),
            data: encode_base64(bytes),
            offset,
            name: first.map(|(name, _)| name.to_string()).unwrap_or_default(),
            size: first.map(|(_, size)| size),
            ..Default::default()
        }
    }

    /// The `upload-` directories of `dir`.
    fn upload_dirs(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with("upload-")
            })
            .collect()
    }

    /// terminal-sessions, Chunked File Uploads, Upload in two chunks: the
    /// first answer counts the bytes received, the second names the file.
    #[tokio::test]
    async fn upload_in_two_chunks_answers_progress_then_the_path() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("splitty").join("paste");
        let sender = Arc::new(MockSender::new());
        let conn = paste_connection(&dir, sender.clone());
        let first = vec![3u8; upload::MAX_CHUNK_BYTES];
        let second = vec![4u8; upload::MAX_CHUNK_BYTES / 2];
        let size = (first.len() + second.len()) as u64;

        conn.handle(&upload_chunk("u1", 0, &first, Some(("notes.txt", size))))
            .await;
        conn.handle(&upload_chunk("u1", first.len() as u64, &second, None))
            .await;

        let events = sender.events();
        let [progress, saved] = &events[..] else {
            panic!("expected two answers, got {events:?}");
        };
        let progress = serde_json::to_value(progress).unwrap();
        assert_eq!(progress["type"], "upload_progress");
        assert_eq!(progress["requestId"], "u1");
        assert_eq!(progress["received"], upload::MAX_CHUNK_BYTES as u64);
        let saved = serde_json::to_value(saved).unwrap();
        assert_eq!(saved["type"], "upload_saved");
        assert_eq!(saved["requestId"], "u1");
        let path = std::path::Path::new(saved["path"].as_str().unwrap());
        assert!(path.is_absolute());
        assert!(path.ends_with("notes.txt"), "{path:?}");
        assert_eq!(path.parent().unwrap().parent(), Some(dir.as_path()));
        assert_eq!(std::fs::read(path).unwrap(), [first, second].concat());
    }

    #[tokio::test]
    async fn upload_destination_and_cancel_are_owned_by_the_connection() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("paste");
        let sender = Arc::new(MockSender::new());
        let conn = paste_connection(&dir, sender.clone());
        let other = paste_connection(&dir, Arc::new(MockSender::new()));
        let mut request = upload_chunk("durable", 0, b"a", Some(("file.txt", 2)));
        request.dir = tmp.path().to_string_lossy().into_owned();
        conn.handle(&request).await;
        let cancel = Request {
            msg_type: MSG_UPLOAD_CANCEL.into(),
            request_id: "durable".into(),
            ..Request::default()
        };
        other.handle(&cancel).await;
        assert_eq!(upload_dirs(tmp.path()).len(), 1);
        conn.handle(&cancel).await;
        conn.handle(&cancel).await;
        assert!(upload_dirs(tmp.path()).is_empty());
        assert!(!tmp.path().join("file.txt").exists());
        request.size = Some(1);
        conn.handle(&request).await;
        conn.handle(&cancel).await;
        assert_eq!(std::fs::read(tmp.path().join("file.txt")).unwrap(), b"a");
        let events = sender.events();
        assert!(matches!(
            events.last(),
            Some(ServerEvent::UploadSaved { .. })
        ));
    }

    /// terminal-sessions, Chunked File Uploads, Chunk out of order: the upload
    /// fails and nothing of it remains; a chunk that starts no upload and a
    /// fifth upload at once fail too.
    #[tokio::test]
    async fn an_upload_out_of_order_or_beyond_its_limits_fails_and_leaves_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("paste");
        let sender = Arc::new(MockSender::new());
        let conn = paste_connection(&dir, sender.clone());
        let chunk = vec![1u8; 1024];

        conn.handle(&upload_chunk("u1", 0, &chunk, Some(("a.bin", 4096))))
            .await;
        conn.handle(&upload_chunk("u1", 0, &chunk, None)).await;
        conn.handle(&upload_chunk("nope", 1024, &chunk, None)).await;
        conn.handle(&upload_chunk(
            "big",
            0,
            &chunk,
            Some(("b", upload::MAX_FILE_BYTES + 1)),
        ))
        .await;
        conn.handle(&upload_chunk("nosize", 0, &chunk, None)).await;

        let types: Vec<_> = sender
            .events()
            .iter()
            .map(|e| serde_json::to_value(e).unwrap())
            .map(|v| {
                (
                    v["type"].as_str().unwrap().to_owned(),
                    v["requestId"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            types,
            [
                ("upload_progress".to_owned(), "u1".to_owned()),
                ("upload_failed".to_owned(), "u1".to_owned()),
                ("upload_failed".to_owned(), "nope".to_owned()),
                ("upload_failed".to_owned(), "big".to_owned()),
                ("upload_failed".to_owned(), "nosize".to_owned()),
            ]
        );
        assert!(upload_dirs(&dir).is_empty(), "{:?}", upload_dirs(&dir));

        for i in 0..upload::MAX_IN_FLIGHT {
            conn.handle(&upload_chunk(
                &format!("p{i}"),
                0,
                &chunk,
                Some(("p", 4096)),
            ))
            .await;
        }
        conn.handle(&upload_chunk("fifth", 0, &chunk, Some(("p", 4096))))
            .await;
        let last = serde_json::to_value(sender.events().last().unwrap()).unwrap();
        assert_eq!(last["type"], "upload_failed");
        assert_eq!(last["requestId"], "fifth");
        assert_eq!(upload_dirs(&dir).len(), upload::MAX_IN_FLIGHT);
    }

    /// terminal-sessions, Chunked File Uploads, Connection lost during an
    /// upload: its directory is removed.
    #[tokio::test]
    async fn a_closed_connection_removes_its_unfinished_uploads() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("paste");
        let sender = Arc::new(MockSender::new());
        let conn = paste_connection(&dir, sender.clone());

        conn.handle(&upload_chunk(
            "u1",
            0,
            &[7u8; 2048],
            Some(("half.bin", 4096)),
        ))
        .await;
        assert_eq!(upload_dirs(&dir).len(), 1);
        let mut durable = upload_chunk("durable", 0, b"a", Some(("partial", 2)));
        durable.dir = tmp.path().to_string_lossy().into_owned();
        conn.handle(&durable).await;
        assert_eq!(upload_dirs(tmp.path()).len(), 1);
        conn.close();

        assert!(upload_dirs(&dir).is_empty());
        assert!(upload_dirs(tmp.path()).is_empty());
        assert!(!tmp.path().join("partial").exists());
    }

    /// An empty file is one first chunk with no data.
    #[tokio::test]
    async fn an_empty_file_uploads_in_one_chunk() {
        let tmp = tempfile::tempdir().unwrap();
        let sender = Arc::new(MockSender::new());
        let conn = paste_connection(tmp.path(), sender.clone());

        conn.handle(&upload_chunk("e", 0, b"", Some(("empty.txt", 0))))
            .await;

        let saved = serde_json::to_value(&sender.events()[0]).unwrap();
        assert_eq!(saved["type"], "upload_saved");
        assert_eq!(std::fs::read(saved["path"].as_str().unwrap()).unwrap(), b"");
    }

    // ---- PTY size ----

    fn resize(id: &str, cols: u16, rows: u16) -> Request {
        Request {
            msg_type: MSG_RESIZE.to_string(),
            id: id.to_string(),
            cols,
            rows,
            ..Default::default()
        }
    }

    fn activity() -> Request {
        Request {
            msg_type: MSG_ACTIVITY.to_string(),
            ..Default::default()
        }
    }

    /// The `size` events a connection received for `session`, as (cols, rows).
    fn sizes(sender: &MockSender, session: &str) -> Vec<(u16, u16)> {
        sender
            .events()
            .into_iter()
            .filter_map(|event| match event {
                ServerEvent::Size {
                    session_id,
                    cols,
                    rows,
                    ..
                } if session_id == session => Some((cols, rows)),
                _ => None,
            })
            .collect()
    }

    /// A dispatcher over one mock session and `count` connections that
    /// attached it and had an activity.
    async fn shown_by(
        count: usize,
        scrollback: &[u8],
    ) -> (Arc<MockSession>, Vec<Arc<MockSender>>, Vec<Connection>) {
        let session = Arc::new(MockSession::new("sess-1").with_scrollback(scrollback.to_vec()));
        let backend = Arc::new(MockBackend::new().with_session(session.clone()));
        let dispatcher = Arc::new(Dispatcher::new(backend));
        let mut senders = Vec::new();
        let mut conns = Vec::new();
        for _ in 0..count {
            let sender = Arc::new(MockSender::new());
            let conn = dispatcher.new_connection(sender.clone());
            conn.handle(&activity()).await;
            conn.handle(&attach("sess-1")).await;
            senders.push(sender);
            conns.push(conn);
        }
        (session, senders, conns)
    }

    #[tokio::test]
    async fn resize_applies_to_the_pty_and_is_answered() {
        let (session, senders, conns) = shown_by(1, b"").await;
        conns[0].handle(&resize("sess-1", 100, 30)).await;
        assert_eq!(*session.resizes.lock().unwrap(), [(100, 30)]);
        assert!(
            wait_until(Duration::from_secs(5), || sizes(&senders[0], "sess-1")
                == [(100, 30)])
            .await,
            "events: {:?}",
            senders[0].events()
        );
    }

    #[tokio::test]
    async fn resize_of_an_unknown_session_is_an_error() {
        let (session, senders, conns) = shown_by(1, b"").await;
        conns[0].handle(&resize("nope", 100, 30)).await;
        assert!(session.resizes.lock().unwrap().is_empty());
        assert!(senders[0].events().iter().any(|event| matches!(
            event,
            ServerEvent::Error { session_id: Some(id), error, .. }
                if id == "nope" && error == "session not found"
        )));
    }

    #[tokio::test]
    async fn resize_to_zero_is_refused() {
        let (session, senders, conns) = shown_by(1, b"").await;
        conns[0].handle(&resize("sess-1", 0, 30)).await;
        assert!(session.resizes.lock().unwrap().is_empty());
        assert!(senders[0].events().iter().any(|event| matches!(
            event,
            ServerEvent::Error { error, .. } if error == "invalid size"
        )));
    }

    #[tokio::test]
    async fn an_unchanged_size_is_answered_and_others_learn_a_new_one() {
        let (session, senders, conns) = shown_by(2, b"").await;
        conns[0].handle(&resize("sess-1", 120, 40)).await;
        conns[1].handle(&resize("sess-1", 100, 30)).await;
        assert_eq!(session.resizes.lock().unwrap().last(), Some(&(100, 30)));
        assert!(
            wait_until(Duration::from_secs(5), || sizes(&senders[0], "sess-1")
                .last()
                == Some(&(100, 30)))
            .await,
            "A learns B's smaller size; events: {:?}",
            senders[0].events()
        );

        let before = sizes(&senders[0], "sess-1").len();
        conns[0].handle(&resize("sess-1", 120, 40)).await;
        let answers = sizes(&senders[0], "sess-1");
        assert_eq!(answers.len(), before + 1, "answered right away");
        assert_eq!(answers.last(), Some(&(100, 30)));
        assert_eq!(session.resizes.lock().unwrap().last(), Some(&(100, 30)));
    }

    #[tokio::test]
    async fn redraw_without_a_size_change_nudges_the_pty() {
        let (session, senders, conns) = shown_by(2, b"").await;
        conns[0].handle(&resize("sess-1", 120, 40)).await;
        conns[1].handle(&resize("sess-1", 100, 30)).await;
        session.resizes.lock().unwrap().clear();

        conns[0]
            .handle(&Request {
                redraw: true,
                ..resize("sess-1", 120, 40)
            })
            .await;
        assert_eq!(
            *session.resizes.lock().unwrap(),
            [(100, 31)],
            "one row off, not back at once"
        );
        tokio::time::sleep(sizing::NUDGE * 3).await;
        assert_eq!(*session.resizes.lock().unwrap(), [(100, 31), (100, 30)]);
        for sender in &senders {
            assert!(!sizes(sender, "sess-1").contains(&(100, 31)));
        }
    }

    #[tokio::test]
    async fn an_attach_after_every_connection_left_still_gets_the_size_first() {
        let (session, _senders, mut conns) = shown_by(1, b"replayed").await;
        conns[0].handle(&resize("sess-1", 100, 30)).await;
        let dispatcher = Arc::clone(&conns[0].dispatcher);
        // The connection ends and the session lives on, as a pane's does.
        conns[0].mux_managed = true;
        conns[0].close();
        drop(conns);
        tokio::time::sleep(Duration::from_millis(50)).await;
        dispatcher.sizes.tick(Instant::now());
        assert_eq!(session.size(), Some((100, 30)), "the PTY keeps its size");

        let sender = Arc::new(MockSender::new());
        let late = dispatcher.new_connection(sender.clone());
        late.handle(&attach("sess-1")).await;
        let order = sender.order();
        let size = order.iter().position(|kind| kind == "size");
        let replay = order.iter().position(|kind| kind == "binary");
        assert!(size.is_some() && size < replay, "order: {order:?}");
        assert_eq!(sizes(&sender, "sess-1"), [(100, 30)]);
    }

    #[tokio::test]
    async fn an_attach_gets_the_size_before_the_replay() {
        let (_session, _senders, conns) = shown_by(1, b"replayed").await;
        conns[0].handle(&resize("sess-1", 100, 30)).await;

        let sender = Arc::new(MockSender::new());
        let late = conns[0].dispatcher.new_connection(sender.clone());
        late.handle(&attach("sess-1")).await;
        let order = sender.order();
        let size = order.iter().position(|kind| kind == "size");
        let replay = order.iter().position(|kind| kind == "binary");
        assert!(size.is_some() && size < replay, "order: {order:?}");
        assert_eq!(sizes(&sender, "sess-1"), [(100, 30)]);
    }

    #[tokio::test]
    async fn a_client_that_disconnects_gives_the_size_back() {
        let (session, _senders, conns) = shown_by(2, b"").await;
        conns[0].handle(&resize("sess-1", 120, 40)).await;
        conns[1].handle(&resize("sess-1", 100, 30)).await;
        conns[1].close();
        assert_eq!(session.resizes.lock().unwrap().last(), Some(&(120, 40)));
    }

    #[tokio::test]
    async fn a_hidden_or_detached_session_gives_the_size_back() {
        let (session, _senders, conns) = shown_by(2, b"").await;
        conns[0].handle(&resize("sess-1", 120, 40)).await;
        conns[1].handle(&resize("sess-1", 100, 30)).await;
        conns[1]
            .handle(&Request {
                msg_type: MSG_HIDE.to_string(),
                id: "sess-1".to_string(),
                ..Default::default()
            })
            .await;
        assert_eq!(session.resizes.lock().unwrap().last(), Some(&(120, 40)));

        conns[1].handle(&resize("sess-1", 100, 30)).await;
        assert_eq!(session.resizes.lock().unwrap().last(), Some(&(100, 30)));
        conns[1].handle(&detach("sess-1")).await;
        assert_eq!(session.resizes.lock().unwrap().last(), Some(&(120, 40)));
    }

    #[tokio::test]
    async fn takeover_and_idle_messages_reach_the_arbiter() {
        let (session, _senders, conns) = shown_by(2, b"").await;
        conns[0].handle(&resize("sess-1", 120, 40)).await;
        conns[1].handle(&resize("sess-1", 100, 30)).await;
        conns[0]
            .handle(&Request {
                takeover: true,
                ..activity()
            })
            .await;
        assert_eq!(session.resizes.lock().unwrap().last(), Some(&(120, 40)));
        conns[1].handle(&activity()).await;
        assert_eq!(session.resizes.lock().unwrap().last(), Some(&(100, 30)));
        conns[1]
            .handle(&Request {
                msg_type: MSG_IDLE.to_string(),
                ..Default::default()
            })
            .await;
        assert_eq!(session.resizes.lock().unwrap().last(), Some(&(120, 40)));
    }

    // ---- Real PTYs ----

    use crate::pty::session::Session;
    use crate::pty::testing::{pty_available, sh_opts, wait_until};

    /// Real PTY sessions running exactly the requested argv. `Manager` would
    /// resolve a shell profile instead.
    struct PtyBackend {
        sessions: Mutex<HashMap<String, Arc<dyn SessionHandle>>>,
        /// When set, `create` returns only once the new session has printed
        /// this, so the output predates any subscription.
        settle_on: Option<&'static str>,
    }

    impl PtyBackend {
        fn new() -> Self {
            Self {
                sessions: Mutex::new(HashMap::new()),
                settle_on: None,
            }
        }
    }

    #[async_trait::async_trait]
    impl Backend for PtyBackend {
        async fn create(
            &self,
            opts: CreateSessionOpts,
        ) -> Result<Arc<dyn SessionHandle>, PtyError> {
            let session: Arc<dyn SessionHandle> = Session::new(opts)?;
            if let Some(marker) = self.settle_on {
                let printed = wait_until(Duration::from_secs(5), || {
                    String::from_utf8_lossy(&session.scrollback()).contains(marker)
                })
                .await;
                assert!(printed, "session never printed {marker:?}");
            }
            self.sessions
                .lock()
                .unwrap()
                .insert(session.session_id().to_string(), Arc::clone(&session));
            Ok(session)
        }

        fn get(&self, id: &str) -> Option<Arc<dyn SessionHandle>> {
            self.sessions.lock().unwrap().get(id).cloned()
        }

        fn close(&self, id: &str) -> Result<(), PtyError> {
            let session = self
                .sessions
                .lock()
                .unwrap()
                .remove(id)
                .ok_or_else(|| PtyError::SessionNotFound(id.to_string()))?;
            session.close().map_err(PtyError::WriteFailed)
        }

        fn close_all(&self) {
            for (_, session) in self.sessions.lock().unwrap().drain() {
                let _ = session.close();
            }
        }

        fn sessions(&self) -> Vec<Arc<dyn SessionHandle>> {
            self.sessions.lock().unwrap().values().cloned().collect()
        }
    }

    fn attach(id: &str) -> Request {
        Request {
            msg_type: MSG_ATTACH.to_string(),
            id: id.to_string(),
            ..Default::default()
        }
    }

    fn detach(id: &str) -> Request {
        Request {
            msg_type: MSG_DETACH.to_string(),
            id: id.to_string(),
            ..Default::default()
        }
    }

    fn closed_events(sender: &MockSender) -> Vec<ServerEvent> {
        sender
            .events()
            .into_iter()
            .filter(|e| matches!(e, ServerEvent::SessionClosed { .. }))
            .collect()
    }

    const TICKER: &str = "while :; do echo tick; sleep 0.1; done";

    /// Detaching and attaching again must not end a running session's output.
    /// The PTY reader used to be dropped with the first stream, so the second
    /// attach got `closed` while the process was still running.
    #[tokio::test]
    async fn reattach_keeps_a_real_pty_streaming() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(PtyBackend::new());
        backend
            .create(sh_opts("reattach", TICKER))
            .await
            .expect("spawn sh");
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());

        conn.handle(&attach("reattach")).await;
        let first = wait_until(Duration::from_secs(5), || {
            !sender.binary_chunks().is_empty()
        })
        .await;
        assert!(
            first,
            "no output on the first attach; events: {:?}",
            sender.events()
        );

        conn.handle(&detach("reattach")).await;
        conn.handle(&attach("reattach")).await;
        let after_replay = sender.binary_chunks().len();

        wait_until(Duration::from_secs(5), || {
            sender.binary_chunks().len() > after_replay || !closed_events(&sender).is_empty()
        })
        .await;
        let closed = closed_events(&sender);
        assert!(
            closed.is_empty(),
            "`closed` while the process is running: {closed:?}"
        );
        assert!(
            sender.binary_chunks().len() > after_replay,
            "no live output after re-attach"
        );

        conn.close();
        backend.close_all();
    }

    /// A program that reads the terminal's size a moment after the signal
    /// (a shell runs its trap once the command in the foreground ended) and
    /// draws only when it changed, as editors and prompt toolkits do.
    const REDRAWS_ON_A_NEW_SIZE: &str = r#"last=$(stty size); echo ready; trap 'now=$(stty size); if [ "$now" != "$last" ]; then echo "redraw $now"; last=$now; fi' WINCH; while :; do sleep 0.02; done"#;

    /// After a connection was lost, the next one attaches and asks for a
    /// redraw at the size the PTY already has. A real program on a real PTY
    /// must draw again; resizing there and back at once left it idle.
    #[tokio::test]
    async fn a_program_redraws_for_the_connection_that_follows_a_lost_one() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(PtyBackend::new());
        backend
            .create(sh_opts("redraw", REDRAWS_ON_A_NEW_SIZE))
            .await
            .expect("spawn sh");
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));
        let printed = |sender: &MockSender| {
            let bytes: Vec<u8> = sender
                .binary_chunks()
                .into_iter()
                .flat_map(|(_, bytes)| bytes)
                .collect();
            text(&bytes)
        };

        let first = Arc::new(MockSender::new());
        let mut lost = dispatcher.new_connection(first.clone());
        lost.mux_managed = true;
        lost.handle(&activity()).await;
        lost.handle(&attach("redraw")).await;
        assert!(wait_until(Duration::from_secs(5), || printed(&first).contains("ready")).await);
        lost.handle(&resize("redraw", 100, 30)).await;
        assert!(
            wait_until(Duration::from_secs(5), || printed(&first)
                .contains("redraw 30 100"))
            .await,
            "the first size: {}",
            printed(&first)
        );
        lost.close();
        drop(lost);
        tokio::time::sleep(Duration::from_millis(50)).await;
        dispatcher.sizes.tick(Instant::now());

        let second = Arc::new(MockSender::new());
        let next = dispatcher.new_connection(second.clone());
        next.handle(&activity()).await;
        next.handle(&attach("redraw")).await;
        assert_eq!(
            sizes(&second, "redraw").first(),
            Some(&(100, 30)),
            "the size comes with the attach"
        );
        let replayed = printed(&second).matches("redraw").count();
        next.handle(&Request {
            redraw: true,
            ..resize("redraw", 100, 30)
        })
        .await;
        assert!(
            wait_until(Duration::from_secs(5), || {
                let printed = printed(&second);
                printed.matches("redraw").count() >= replayed + 2
                    && printed.trim_end().ends_with("redraw 30 100")
            })
            .await,
            "the program drew again and ended at its size: {}",
            printed(&second)
        );
        assert!(printed(&second).contains("redraw 31 100"));
        assert!(
            !sizes(&second, "redraw").contains(&(100, 31)),
            "the size in between is not published"
        );

        next.close();
        backend.close_all();
    }

    fn input(id: &str, data: &[u8]) -> Request {
        Request {
            msg_type: MSG_INPUT.to_string(),
            id: id.to_string(),
            data: data.to_vec(),
            ..Default::default()
        }
    }

    fn text(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    /// terminal-sessions, Authoritative terminal state and Background recovery.
    /// A legacy viewer of the same session receives its normal raw replay.
    #[tokio::test]
    async fn terminal_state_opt_in_and_resync_have_ordered_wire_boundaries() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(PtyBackend {
            settle_on: Some("painted"),
            ..PtyBackend::new()
        });
        let session = backend
            .create(sh_opts(
                "state",
                "printf 'erased\\r\\033[2Kpainted'; sleep 60",
            ))
            .await
            .unwrap();
        let sid = session.session_id();
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());
        let legacy = Arc::new(MockSender::new());
        let old = dispatcher.new_connection(legacy.clone());
        old.handle(&attach(sid)).await;
        assert!(text(&legacy.output(sid)).contains("erased"));
        conn.handle(&Request {
            terminal_state: true,
            ..attach(sid)
        })
        .await;
        let attached = || sender.order().last().is_some_and(|e| e == "attached");
        assert!(wait_until(Duration::from_secs(3), attached).await);
        assert_eq!(
            sender.order(),
            [
                "size",
                "terminal.snapshot",
                "binary",
                "terminal.ready",
                "attached"
            ]
        );
        assert!(text(&sender.output(sid)).contains("painted"));
        assert!(!text(&sender.output(sid)).contains("erased"));
        conn.handle(&resize(sid, 117, 34)).await;
        conn.handle(&resize(sid, 117, 34)).await;
        let resync = Request {
            msg_type: MSG_TERMINAL_RESYNC.into(),
            ..attach(sid)
        };
        conn.handle(&resync).await;
        old.handle(&resync).await;
        assert!(
            wait_until(Duration::from_secs(3), || sender
                .events()
                .iter()
                .filter(|e| matches!(e, ServerEvent::TerminalReady { .. }))
                .count()
                == 2)
            .await
        );
        assert_eq!(
            &sender.order()[5..],
            [
                "size",
                "size",
                "terminal.snapshot",
                "binary",
                "terminal.ready"
            ]
        );
        let events = sender.events();
        let [.., ServerEvent::TerminalSnapshot {
            cols: 117,
            rows: 34,
            revision,
            ..
        }, ServerEvent::TerminalReady { revision: end, .. }] = events.as_slice()
        else {
            panic!("wrong checkpoint geometry")
        };
        assert_eq!(revision, end);
        assert!(!legacy.order().iter().any(|e| e.starts_with("terminal.")));
        assert_eq!(session.size(), Some((117, 34)));
        conn.close();
        old.close();
        backend.close_all();
    }

    /// An attach replays output printed before it subscribed.
    #[tokio::test]
    async fn attach_replays_output_printed_before_subscribing() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(PtyBackend {
            settle_on: Some("early-bird"),
            ..PtyBackend::new()
        });
        let session = backend
            .create(sh_opts("replay", "echo early-bird; sleep 5"))
            .await
            .expect("session");
        let sid = session.session_id();
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());

        conn.handle(&attach(sid)).await;

        assert!(text(&sender.output(sid)).contains("early-bird"));
        let events = sender.events();
        let attached = events
            .iter()
            .find(|event| matches!(event, ServerEvent::SessionAttached { .. }))
            .expect("attached");
        let attached = serde_json::to_value(attached).unwrap();
        assert!(attached.get("homeDir").is_none());
        assert_eq!(
            attached["shellPid"].as_u64(),
            session.shell_pid().map(u64::from)
        );

        conn.close();
        backend.close_all();
    }

    /// terminal-sessions, Reconnect keeps the session streaming: a connection
    /// goes away, a new one attaches, and the session keeps streaming.
    #[tokio::test]
    async fn reconnect_keeps_the_session_streaming() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(PtyBackend::new());
        backend
            .create(sh_opts("reconnect", TICKER))
            .await
            .expect("spawn sh");
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));

        let first = Arc::new(MockSender::new());
        let mut conn = dispatcher.new_connection(first.clone());
        conn.mux_managed = true; // Sessions outlive client connections.
        conn.handle(&attach("reconnect")).await;
        assert!(
            wait_until(Duration::from_secs(5), || !first.binary_chunks().is_empty()).await,
            "no output"
        );
        conn.close();

        let second = Arc::new(MockSender::new());
        let mut conn = dispatcher.new_connection(second.clone());
        conn.mux_managed = true;
        conn.handle(&attach("reconnect")).await;
        let after_replay = second.binary_chunks().len();

        let live = wait_until(Duration::from_secs(5), || {
            second.binary_chunks().len() > after_replay
        })
        .await;
        assert!(
            live,
            "no live output after reconnecting; events: {:?}",
            second.events()
        );
        for sender in [&first, &second] {
            let closed = closed_events(sender);
            assert!(
                closed.is_empty(),
                "`closed` while the process is running: {closed:?}"
            );
        }

        conn.close();
        backend.close_all();
    }

    /// terminal-sessions, Two connections stream one session: both receive
    /// the line the process prints.
    #[tokio::test]
    async fn two_connections_stream_one_session() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(PtyBackend::new());
        backend
            .create(sh_opts("shared", "read x; echo \"line:$x\"; sleep 5"))
            .await
            .expect("spawn sh");
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));
        let senders = [Arc::new(MockSender::new()), Arc::new(MockSender::new())];
        let conns: Vec<_> = senders
            .iter()
            .map(|s| dispatcher.new_connection(s.clone()))
            .collect();
        for conn in &conns {
            conn.handle(&attach("shared")).await;
        }

        conns[0].handle(&input("shared", b"hi\n")).await;

        for (i, sender) in senders.iter().enumerate() {
            let got = wait_until(Duration::from_secs(5), || {
                text(&sender.output("shared")).contains("line:hi")
            })
            .await;
            assert!(
                got,
                "connection {i} missed the line; output: {:?}",
                text(&sender.output("shared"))
            );
        }

        for conn in &conns {
            conn.close();
        }
        backend.close_all();
    }

    /// A failing process yields `closed` with a non-zero exit code, although
    /// its output ends before its exit status is known. Repeated, because the
    /// two used to race.
    #[tokio::test]
    async fn closed_carries_the_exit_status_of_a_failed_process() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(PtyBackend::new());
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));

        for run in 0..20 {
            let id = format!("exit-3-{run}");
            backend
                .create(sh_opts(&id, "exit 3"))
                .await
                .expect("spawn sh");
            let sender = Arc::new(MockSender::new());
            let conn = dispatcher.new_connection(sender.clone());
            conn.handle(&attach(&id)).await;

            assert!(
                wait_until(Duration::from_secs(5), || !closed_events(&sender)
                    .is_empty())
                .await,
                "run {run}: no `closed`"
            );
            match &closed_events(&sender)[..] {
                [ServerEvent::SessionClosed {
                    exit_code: Some(code),
                    ..
                }] => {
                    assert_eq!(*code, 3, "run {run}: `closed` lost the actual exit code")
                }
                other => {
                    panic!("run {run}: expected one `closed` with an exit code, got {other:?}")
                }
            }
        }
        backend.close_all();
    }

    #[tokio::test]
    async fn direct_process_stream_drains_before_reporting_the_exact_result() {
        if !pty_available() {
            return;
        }
        for code in [0, 7, 23] {
            let mut opts = sh_opts("direct-exit", "");
            opts.dir = std::env::temp_dir().to_string_lossy().into_owned();
            let session = crate::pty::session::Session::new_program(
                opts,
                vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    format!("printf final-output; exit {code}"),
                ],
            )
            .expect("direct process");
            let sender = Arc::new(MockSender::new());
            let mut sub = session.subscribe();
            sender
                .send_binary(session.session_id(), &std::mem::take(&mut sub.snapshot))
                .expect("replay");
            stream_output(
                session,
                OutputStream::Bytes(sub.receiver),
                watch::channel(None).1,
                sender.clone(),
                CancellationToken::new(),
                None,
                |_| {},
            )
            .await;
            assert!(text(&sender.output("direct-exit")).contains("final-output"));
            assert!(matches!(closed_events(&sender).as_slice(),
                [ServerEvent::SessionClosed {exit_code: Some(actual), signal: None, ..}] if *actual == code));
        }
    }

    /// terminal-sessions, A Viewer That Does Not Keep Pace. The client takes
    /// nothing while the program prints and ends, for longer than a stream
    /// waits for the rest of the output.
    #[tokio::test]
    async fn output_waits_for_room_and_the_last_state_precedes_the_end() {
        if !pty_available() {
            return;
        }
        let mut opts = sh_opts("no-room", "");
        opts.dir = std::env::temp_dir().to_string_lossy().into_owned();
        let script = "i=0; while [ $i -lt 3000 ]; do echo line-$i; i=$((i+1)); done";
        let session = crate::pty::session::Session::new_program(
            opts,
            vec!["/bin/sh".into(), "-c".into(), script.into()],
        )
        .expect("direct process");
        let sender = Arc::new(MockSender::new());
        let (busy, mut taken) = sender.context.outbound(queue::QUEUE_ITEMS);
        for _ in 0..ROOM_ITEMS {
            busy.send(1, false, || ()).unwrap();
        }
        let sub = session.subscribe_terminal(sender.context.clone()).unwrap();
        let streaming = tokio::spawn(stream_output(
            session.clone(),
            OutputStream::Ordered(Records::new(sub.receiver, sub.requests)),
            watch::channel(None).1,
            sender.clone(),
            CancellationToken::new(),
            None,
            |_| {},
        ));
        let _ = session.done().wait_for(|done| *done).await;
        assert!(
            wait_until(Duration::from_secs(5), || text(&session.scrollback())
                .contains("line-2999"))
            .await
        );
        tokio::time::sleep(EXIT_GRACE + Duration::from_millis(200)).await;
        assert!(sender.order().is_empty(), "{:?}", sender.order());
        assert!(!sender.context.is_closed());

        drop(taken.recv().await);
        streaming.await.unwrap();
        assert!(text(&sender.output("no-room")).contains("line-2999"));
        let order = sender.order();
        let order: Vec<_> = order.iter().map(String::as_str).collect();
        assert!(
            matches!(
                order[..],
                ["size", "terminal.snapshot", .., "terminal.ready", "closed"]
            ),
            "{order:?}"
        );
        assert!(sender
            .events()
            .iter()
            .any(|event| matches!(event, ServerEvent::TerminalSnapshot { skipped: true, .. })));
    }

    /// terminal-sessions, A Viewer That Does Not Keep Pace (A session from before
    /// a restart of the service). An image stands for all that keeps the server
    /// from knowing the screen.
    #[tokio::test]
    async fn a_program_redraws_where_a_client_missed_output_and_gets_only_its_end() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(PtyBackend::new());
        let dir = tempfile::tempdir().unwrap();
        let flood = dir.path().join("flood");
        let script = r#"printf '\033Pq~\033\\'; last=$(stty size)
            trap 'now=$(stty size); if [ "$now" != "$last" ]; then echo "redraw $now"; last=$now; fi' WINCH
            echo ready
            while :; do if [ -e FLOOD ]; then echo line; else sleep 0.02; fi; done"#;
        let script = script.replace("FLOOD", flood.to_str().unwrap());
        let session = backend.create(sh_opts("missed", &script)).await.unwrap();
        let printed = || text(&session.scrollback());
        let sender = Arc::new(MockSender::new());
        let conn = Arc::new(Dispatcher::new(backend.clone())).new_connection(sender.clone());
        conn.handle(&Request {
            terminal_state: true,
            ..attach("missed")
        })
        .await;
        assert!(wait_until(Duration::from_secs(5), || printed().contains("ready")).await);
        conn.handle(&resize("missed", 100, 30)).await;
        assert!(
            wait_until(Duration::from_secs(5), || printed()
                .contains("redraw 30 100"))
            .await
        );

        let (busy, mut taken) = sender.context.outbound(queue::QUEUE_ITEMS);
        let mut miss = async || {
            (0..ROOM_ITEMS).for_each(|_| busy.send(1, false, || ()).unwrap());
            std::fs::write(&flood, "").unwrap();
            let is_behind = || conn.terminal_requests("missed").unwrap().is_behind();
            assert!(wait_until(Duration::from_secs(10), is_behind).await);
            std::fs::remove_file(&flood).unwrap();
            for _ in 0..ROOM_ITEMS {
                drop(taken.recv().await);
            }
        };
        let partial = || {
            let events = sender.events();
            let partial = events
                .iter()
                .filter(|e| matches!(e, ServerEvent::TerminalSnapshot { skipped: true, .. }));
            partial.count()
        };
        // The end of the output repeats what was drawn before it.
        let redraws = || {
            let after = text(&sender.output("missed"));
            let last = after.rfind("line").map_or("", |at| &after[at..]).to_owned();
            last.contains("redraw 31 100") && last.trim_end().ends_with("redraw 30 100")
        };
        miss().await;
        assert!(
            wait_until(Duration::from_secs(5), redraws).await,
            "{:?}",
            sender.order()
        );
        let first = Instant::now();
        assert_eq!(partial(), 1);

        // Whatever puts the client behind again, the next one takes its time.
        miss().await;
        assert!(wait_until(Duration::from_secs(5), || partial() == 2).await);
        assert!(!redraws());
        assert!(wait_until(REDRAW_PAUSE * 2, redraws).await);
        assert!(first.elapsed() > REDRAW_PAUSE - Duration::from_secs(1));
        conn.close();
        backend.close_all();
    }

    /// client-connections, Bounded Delivery. The client takes nothing for a
    /// while, first at an attach and then while its terminal is idle.
    #[tokio::test]
    async fn a_connection_without_room_holds_up_output_but_no_request() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(PtyBackend {
            settle_on: Some("ready"),
            ..PtyBackend::new()
        });
        let script = "stty -echo; echo ready; while read line; do echo got-$line; done";
        let session = backend.create(sh_opts("full", script)).await.unwrap();
        let has_printed = async |line: &str| {
            wait_until(Duration::from_secs(5), || {
                text(&session.scrollback()).contains(line)
            })
            .await
        };
        let sender = Arc::new(MockSender::new());
        let conn = Arc::new(Dispatcher::new(backend.clone())).new_connection(sender.clone());
        let (busy, mut taken) = sender.context.outbound(queue::QUEUE_ITEMS);
        let fill = || (0..ROOM_ITEMS).for_each(|_| busy.send(1, false, || ()).unwrap());
        let attach = Request {
            terminal_state: true,
            ..attach("full")
        };

        fill();
        let requests = async {
            conn.handle(&attach).await;
            conn.handle(&input("full", b"one\n")).await;
            assert!(has_printed("got-one").await);
            // Replaces a stream whose snapshot is still incomplete.
            conn.handle(&attach).await;
        };
        tokio::time::timeout(Duration::from_secs(8), requests)
            .await
            .expect("no request waits for room");
        let snapshots = || {
            let order = sender.order();
            order.iter().filter(|e| *e == "terminal.snapshot").count()
        };
        assert!(wait_until(Duration::from_secs(5), || snapshots() == 2).await);
        assert_eq!(
            sender.order(),
            [
                "size",
                "terminal.snapshot",
                "terminal.ready",
                "size",
                "terminal.snapshot"
            ]
        );
        for _ in 0..ROOM_ITEMS {
            drop(taken.recv().await);
        }
        let attached = || sender.order().last().is_some_and(|e| e == "attached");
        assert!(wait_until(Duration::from_secs(5), attached).await);
        assert_eq!(
            sender.order()[5..],
            ["binary", "terminal.ready", "attached"]
        );

        fill();
        conn.handle(&input("full", b"two\n")).await;
        assert!(has_printed("got-two").await);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let shown = || text(&sender.output("full")).contains("got-two");
        assert!(!shown());
        drop(taken.recv().await);
        assert!(wait_until(Duration::from_secs(5), shown).await);

        // While much else is on its way, no state is taken, so that replies
        // keep their allowance.
        while taken.try_recv().is_ok() {}
        let budget = &sender.context.budget;
        let much = budget.reserve(13 << 20, false).unwrap();
        let (before, used) = (sender.order().len(), budget.used());
        conn.handle(&attach).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(sender.order()[before..], ["size"]);
        assert_eq!(budget.used(), used);
        drop(much);
        assert!(wait_until(Duration::from_secs(5), attached).await);
        assert_eq!(
            sender.order()[before + 1..],
            [
                "size",
                "terminal.snapshot",
                "binary",
                "terminal.ready",
                "attached"
            ]
        );
        conn.close();
        backend.close_all();
    }

    /// One exit, one `session.exited` notification: however many streams see
    /// the exit, including one attached after it.
    #[tokio::test]
    async fn session_exit_is_reported_once() {
        if !pty_available() {
            return;
        }
        let notifications = Arc::new(Mutex::new(Vec::new()));
        let collected = notifications.clone();
        let engine =
            NotificationEngine::new(Box::new(move |event| collected.lock().unwrap().push(event)));

        let backend = Arc::new(PtyBackend::new());
        backend
            .create(sh_opts("exits", "sleep 0.5; exit 1"))
            .await
            .expect("spawn sh");
        let mut dispatcher = Dispatcher::new(backend.clone());
        dispatcher.notify = Some(Arc::new(Mutex::new(engine)));
        let dispatcher = Arc::new(dispatcher);

        let senders = [
            Arc::new(MockSender::new()),
            Arc::new(MockSender::new()),
            Arc::new(MockSender::new()),
        ];
        let conns: Vec<_> = senders
            .iter()
            .map(|s| dispatcher.new_connection(s.clone()))
            .collect();
        conns[0].handle(&attach("exits")).await;
        conns[1].handle(&attach("exits")).await;
        for sender in &senders[..2] {
            assert!(
                wait_until(Duration::from_secs(5), || !closed_events(sender).is_empty()).await,
                "no `closed`"
            );
        }
        // A stream started after the exit sees it as well.
        conns[2].handle(&attach("exits")).await;
        assert!(
            wait_until(Duration::from_secs(5), || !closed_events(&senders[2])
                .is_empty())
            .await,
            "no `closed`"
        );

        let exits = notifications
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, ServerEvent::SessionExited { .. }))
            .count();
        assert_eq!(
            exits,
            1,
            "notifications: {:?}",
            notifications.lock().unwrap()
        );
        // It exited by itself.
        assert!(notifications.lock().unwrap().iter().any(|event| matches!(
            event,
            ServerEvent::SessionExited { user_initiated: false, notice: Some(notice), .. }
                if notice.suppressed.is_none()
        )));
        backend.close_all();
    }

    /// mux-protocol, Classified Notification Events (Pane closed by the
    /// user): a session the server closes while its program runs, as a
    /// closed pane does through the backend, exits user-initiated and its
    /// notice is suppressed; closing it after its exit does not mark it.
    #[tokio::test]
    async fn a_session_closed_while_running_exits_user_initiated() {
        use crate::protocol::notice::Suppressed;
        if !pty_available() {
            return;
        }
        let notifications = Arc::new(Mutex::new(Vec::new()));
        let collected = notifications.clone();
        let engine =
            NotificationEngine::new(Box::new(move |event| collected.lock().unwrap().push(event)));
        let backend = Arc::new(PtyBackend::new());
        backend
            .create(sh_opts("running", "sleep 30"))
            .await
            .expect("spawn sh");
        backend
            .create(sh_opts("ended", "exit 3"))
            .await
            .expect("spawn sh");
        let mut dispatcher = Dispatcher::new(backend.clone());
        dispatcher.notify = Some(Arc::new(Mutex::new(engine)));
        let dispatcher = Arc::new(dispatcher);
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());
        conn.handle(&attach("running")).await;
        conn.handle(&attach("ended")).await;
        let ended = backend.get("ended").expect("session");
        assert!(wait_until(Duration::from_secs(5), || *ended.done().borrow()).await);
        backend.close("ended").expect("close");
        backend.close("running").expect("close");

        let exit = |id: &str| {
            notifications
                .lock()
                .unwrap()
                .iter()
                .find_map(|event| match event {
                    ServerEvent::SessionExited {
                        session_id,
                        user_initiated,
                        notice,
                        ..
                    } if session_id == id => Some((*user_initiated, notice.clone())),
                    _ => None,
                })
        };
        assert!(
            wait_until(Duration::from_secs(5), || exit("running").is_some()
                && exit("ended").is_some())
            .await,
            "notifications: {:?}",
            notifications.lock().unwrap()
        );
        let (user_initiated, notice) = exit("running").expect("exit");
        assert!(user_initiated);
        assert_eq!(
            notice.expect("notice").suppressed,
            Some(Suppressed::UserInitiated)
        );
        let (user_initiated, notice) = exit("ended").expect("exit");
        assert!(!user_initiated);
        assert_eq!(notice.expect("notice").suppressed, None);
    }

    fn bells(sender: &MockSender) -> usize {
        sender
            .events()
            .iter()
            .filter(|event| matches!(event, ServerEvent::Bell { .. }))
            .count()
    }

    /// program-status, OSC Sequences Read to Their End (Unknown OSC ended by
    /// BEL, Notification OSC ended by BEL, Bell after an OSC, UTF-8 text
    /// before a bell): the BEL that ends an OSC sends no `bell` event, a BEL
    /// after it and after a UTF-8 character does.
    #[tokio::test]
    async fn only_a_bel_that_ends_no_osc_is_a_bell_event() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(PtyBackend::new());
        backend
            .create(sh_opts(
                "osc-bells",
                "sleep 0.3; printf '\\033]21337;status=working\\007\\033]9;done\\007'; \
                 printf one; sleep 0.5; printf '\\033]8;;https://example.com\\007two\\007'; \
                 sleep 0.5; printf '\\303\\235\\007three'; sleep 5",
            ))
            .await
            .expect("spawn sh");
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());
        conn.handle(&attach("osc-bells")).await;
        let shows = |marker: &str| text(&sender.output("osc-bells")).contains(marker);

        assert!(wait_until(Duration::from_secs(5), || shows("one")).await);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(bells(&sender), 0, "OSC 21337 and OSC 9 ring no bell");
        assert!(wait_until(Duration::from_secs(5), || shows("two")).await);
        assert!(wait_until(Duration::from_secs(5), || bells(&sender) == 1).await);
        assert!(wait_until(Duration::from_secs(5), || shows("three")).await);
        assert!(wait_until(Duration::from_secs(5), || bells(&sender) == 2).await);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(bells(&sender), 2, "{:?}", sender.events());

        conn.close();
        backend.close_all();
    }

    /// program-status, Probe Removed from the Output (Probe not forwarded,
    /// splitty attach) and Probe Answer Order (Client answers the device
    /// attributes request), terminal-sessions, Terminal Output Streaming
    /// (Status probe removed): a client receives the output without the
    /// probe, live and in a later replay, and the program reads the probe's
    /// answer ahead of the client's reply to the `CSI c` that follows it.
    #[tokio::test]
    async fn the_probe_is_not_forwarded_and_its_answer_goes_first() {
        if !pty_available() {
            return;
        }
        let backend = Arc::new(PtyBackend::new());
        backend
            .create(sh_opts(
                "probe-stream",
                "stty -echo; sleep 0.3; printf 'a\\033]7501;?\\007b'; sleep 5",
            ))
            .await
            .expect("spawn sh");
        let dispatcher = Arc::new(Dispatcher::new(backend.clone()));
        let live = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(live.clone());
        conn.handle(&attach("probe-stream")).await;
        assert!(
            wait_until(Duration::from_secs(5), || live.output("probe-stream")
                == b"ab")
            .await,
            "{:?}",
            text(&live.output("probe-stream"))
        );
        let later = Arc::new(MockSender::new());
        let replay = dispatcher.new_connection(later.clone());
        replay.handle(&attach("probe-stream")).await;
        assert_eq!(later.output("probe-stream"), b"ab", "the replay");
        conn.close();
        replay.close();

        backend
            .create(sh_opts(
                "probe-order",
                "stty raw -echo min 0 time 20; printf '\\033]7501;?\\033\\\\\\033[c'; \
                 printf 'GOT:'; cat | od -An -tx1 | tr -d ' \\n'; printf ':END'; sleep 5",
            ))
            .await
            .expect("spawn sh");
        let sender = Arc::new(MockSender::new());
        let conn = dispatcher.new_connection(sender.clone());
        conn.handle(&attach("probe-order")).await;
        assert!(
            wait_until(Duration::from_secs(5), || text(
                &sender.output("probe-order")
            )
            .contains("\x1b[c"))
            .await
        );
        conn.handle(&input("probe-order", b"\x1b[?62c")).await;
        assert!(
            wait_until(Duration::from_secs(10), || text(
                &sender.output("probe-order")
            )
            .contains(":END"))
            .await,
            "{:?}",
            text(&sender.output("probe-order"))
        );
        let output = text(&sender.output("probe-order"));
        assert!(!output.contains("7501"), "{output:?}");
        let got =
            &output[output.find("GOT:").expect("marker") + 4..output.find(":END").expect("marker")];
        assert_eq!(
            got, "1b5d373530313b3f1b5c1b5b3f363263",
            "the answer, then the reply"
        );

        conn.close();
        backend.close_all();
    }
}

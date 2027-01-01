//! Files a process in a pane offers to the windows showing its session
//! (`splitty download`, `POST /api/file/offer`). An offer goes to every client
//! that registered for offers and is attached to the session; nothing is read
//! before one of them accepts, which its user does with Save. The first to
//! accept takes the offer and reads the file, as it was opened at offer time,
//! in chunks at the next offset only.
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::Deserialize;
use serde_json::Value;
use splitty_core::protocol::session::{FileClosedReason, SessionMessage};
use splitty_transport::budget::Lease;
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::editor::Failure;
use super::sender::ClientSender;

/// The largest file that can be offered, as for uploads.
pub const MAX_FILE_BYTES: u64 = splitty_core::protocol::upload::MAX_FILE_BYTES;
/// The most bytes of the file one `file.chunk` carries, decoded.
pub const CHUNK_BYTES: u64 = 1024 * 1024;
/// How long an offer waits for a window to accept it.
const ACCEPT_WITHIN: Duration = Duration::from_secs(60);
/// How long an accepted offer waits for its reader's next `file.read`.
const READ_IDLE: Duration = Duration::from_secs(60);
/// Offers pending on the server, and for one session.
const MAX_PENDING: usize = 8;
const MAX_PER_SESSION: usize = 2;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OfferRequest {
    pub session_id: String,
    pub path: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Saved,
    Declined,
    Expired,
    Disconnected,
    Failed,
}

impl Outcome {
    /// The `reason` of the `file.closed` that tells clients to drop the
    /// offer; a saved offer needs none.
    fn reason(self) -> Option<FileClosedReason> {
        match self {
            Outcome::Saved => None,
            Outcome::Declined => Some(FileClosedReason::Declined),
            Outcome::Expired => Some(FileClosedReason::Expired),
            Outcome::Disconnected => Some(FileClosedReason::Disconnected),
            Outcome::Failed => Some(FileClosedReason::Failed),
        }
    }
}

/// A file opened for an offer.
#[derive(Debug)]
pub struct OfferedFile {
    file: std::fs::File,
    name: String,
    size: u64,
}

/// Why [`open_regular`] opened nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OpenError {
    Missing,
    Unreadable,
    NotAFile,
}

/// Open the regular file at `path` for reading, following links, without
/// blocking on a FIFO or a device; the metadata is the opened file's.
/// Blocking: call it off the async runtime's workers.
pub(super) fn open_regular(path: &Path) -> Result<(std::fs::File, std::fs::Metadata), OpenError> {
    open_existing(path, false)
}

/// The same for reading and writing. It changes nothing in the file yet.
pub(super) fn open_regular_to_write(
    path: &Path,
) -> Result<(std::fs::File, std::fs::Metadata), OpenError> {
    open_existing(path, true)
}

fn open_existing(
    path: &Path,
    writes: bool,
) -> Result<(std::fs::File, std::fs::Metadata), OpenError> {
    let failed = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => OpenError::Missing,
        _ => OpenError::Unreadable,
    };
    if !std::fs::metadata(path).map_err(failed)?.is_file() {
        return Err(OpenError::NotAFile);
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(writes);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Swapped for a FIFO since the check above, it must not hang here.
        options.custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOCTTY);
    }
    let file = options.open(path).map_err(failed)?;
    let metadata = file.metadata().map_err(|_| OpenError::NotAFile)?;
    if !metadata.is_file() {
        return Err(OpenError::NotAFile);
    }
    Ok((file, metadata))
}

/// Open the regular file at `path` for an offer, following links, without
/// blocking on a FIFO. Blocking: call it off the async runtime's workers.
pub fn open(path: &Path) -> Result<OfferedFile, Failure> {
    const NOT_A_FILE: Failure = (400, "invalid_path", "Only regular files can be offered");
    let (file, metadata) = open_regular(path).map_err(|error| match error {
        OpenError::NotAFile => NOT_A_FILE,
        OpenError::Missing | OpenError::Unreadable => (
            400,
            "invalid_path",
            "The requested path does not exist or is inaccessible",
        ),
    })?;
    if metadata.len() > MAX_FILE_BYTES {
        return Err((413, "too_large", "Files over 512 MiB cannot be offered"));
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    Ok(OfferedFile {
        file,
        name,
        size: metadata.len(),
    })
}

struct Client {
    sender: Arc<ClientSender>,
    sessions: HashSet<String>,
}

struct Offer {
    session: String,
    file: Arc<std::fs::File>,
    size: u64,
    /// Who still shows the offer: every recipient until one accepts, then
    /// only the reader.
    recipients: HashSet<String>,
    declined: bool,
    reader: Option<String>,
    /// The offset of the next chunk.
    next: u64,
    /// Until it is accepted, then until the next read.
    deadline: Instant,
    answer: Option<oneshot::Sender<Outcome>>,
}

#[derive(Default)]
struct Registry {
    clients: HashMap<String, Client>,
    offers: HashMap<String, Offer>,
}

impl Registry {
    /// End offer `id` with `outcome`, telling the clients that still show it.
    fn close(&mut self, id: &str, outcome: Outcome) {
        let Some(mut offer) = self.offers.remove(id) else {
            return;
        };
        if let Some(reason) = outcome.reason() {
            let closed = SessionMessage::FileClosed {
                offer_id: id.into(),
                reason,
            };
            for client in &offer.recipients {
                if let Some(c) = self.clients.get(client) {
                    let _ = c.sender.try_send_json(&closed);
                }
            }
        }
        if let Some(answer) = offer.answer.take() {
            let _ = answer.send(outcome);
        }
    }

    /// `client` no longer shows offer `id`: it went away or declined.
    fn leave(&mut self, id: &str, client: &str, declined: bool) {
        let Some(offer) = self.offers.get_mut(id) else {
            return;
        };
        if !offer.recipients.remove(client) {
            return;
        }
        offer.declined |= declined;
        let reader = offer.reader.as_deref() == Some(client);
        if reader || offer.recipients.is_empty() {
            let outcome = if offer.declined {
                Outcome::Declined
            } else {
                Outcome::Disconnected
            };
            self.close(id, outcome);
        }
    }
}

#[derive(Default)]
pub struct FileOffers {
    registry: Mutex<Registry>,
}

struct OfferGuard {
    offers: Arc<FileOffers>,
    id: String,
}
impl Drop for OfferGuard {
    fn drop(&mut self) {
        self.offers
            .registry
            .lock()
            .expect("registration registry")
            .close(&self.id, Outcome::Disconnected);
    }
}

fn offer_id(value: &Value) -> Option<&str> {
    value["offerId"].as_str()
}

impl FileOffers {
    pub(super) async fn register(
        &self,
        id: &str,
        sender: Arc<ClientSender>,
        sessions: HashSet<String>,
    ) {
        self.registry
            .lock()
            .expect("registration registry")
            .clients
            .entry(id.into())
            .or_insert(Client { sender, sessions });
    }

    /// The sessions `id` is attached to changed; it leaves the offers of the
    /// others.
    pub(super) async fn sessions(&self, id: &str, sessions: HashSet<String>) {
        let mut registry = self.registry.lock().expect("registration registry");
        if let Some(client) = registry.clients.get_mut(id) {
            client.sessions = sessions.clone();
        }
        let left: Vec<_> = registry
            .offers
            .iter()
            .filter(|(_, o)| o.recipients.contains(id) && !sessions.contains(&o.session))
            .map(|(key, _)| key.clone())
            .collect();
        for key in left {
            registry.leave(&key, id, false);
        }
    }

    pub(super) async fn disconnect(&self, id: &str) {
        self.sessions(id, HashSet::new()).await;
        self.registry
            .lock()
            .expect("registration registry")
            .clients
            .remove(id);
    }

    /// `file.accept`: the first recipient to accept takes the offer.
    pub(super) async fn accept(&self, client: &str, value: &Value) {
        let Some(id) = offer_id(value) else {
            return;
        };
        let mut registry = self.registry.lock().expect("registration registry");
        let Some(offer) = registry.offers.get_mut(id) else {
            return;
        };
        if offer.reader.is_some() || !offer.recipients.contains(client) {
            return;
        }
        offer.reader = Some(client.into());
        offer.deadline = Instant::now() + READ_IDLE;
        let others: Vec<_> = offer.recipients.drain().filter(|c| c != client).collect();
        offer.recipients.insert(client.into());
        let taken = SessionMessage::FileClosed {
            offer_id: id.into(),
            reason: FileClosedReason::Taken,
        };
        for other in others {
            if let Some(c) = registry.clients.get(&other) {
                let _ = c.sender.try_send_json(&taken);
            }
        }
    }

    /// `file.decline`: the offer is declined once every recipient declined or
    /// went away; its reader declining stops the transfer.
    pub(super) async fn decline(&self, client: &str, value: &Value) {
        let Some(id) = offer_id(value) else {
            return;
        };
        self.registry
            .lock()
            .expect("registration registry")
            .leave(id, client, true);
    }

    /// `file.read`: the reader's next chunk, answered with `file.chunk`.
    pub(super) async fn read(&self, client: &str, value: &Value) {
        let (Some(id), Some(offset)) = (offer_id(value), value["offset"].as_u64()) else {
            return;
        };
        let (file, len, sender) = {
            let registry = self.registry.lock().expect("registration registry");
            let Some(offer) = registry.offers.get(id) else {
                return;
            };
            if offer.reader.as_deref() != Some(client) || offset != offer.next {
                return;
            }
            let Some(recipient) = registry.clients.get(client) else {
                return;
            };
            (
                offer.file.clone(),
                (offer.size - offset).min(CHUNK_BYTES),
                recipient.sender.clone(),
            )
        };
        // Reserve both the raw read and Base64 representation before a worker
        // can allocate them. The lease follows a blocking read even when its
        // caller is cancelled; the serialized output gets its own queue lease.
        let scratch = usize::try_from(len).ok().and_then(|length| {
            length
                .div_ceil(3)
                .checked_mul(4)
                .and_then(|encoded| length.checked_add(encoded))
        });
        let Some(lease) =
            scratch.and_then(|size| sender.context().budget.reserve(size, false).ok())
        else {
            sender.close();
            self.registry
                .lock()
                .expect("registration registry")
                .close(id, Outcome::Disconnected);
            return;
        };
        let read: io::Result<(Vec<u8>, Lease)> =
            tokio::task::spawn_blocking(move || (read_at(&file, offset, len), lease))
                .await
                .map_err(io::Error::other)
                .and_then(|(result, lease)| result.map(|bytes| (bytes, lease)));
        let mut registry = self.registry.lock().expect("registration registry");
        let Some(offer) = registry.offers.get_mut(id) else {
            return;
        };
        if offer.reader.as_deref() != Some(client) || offset != offer.next {
            return;
        }
        let (bytes, _scratch) = match read {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!(offer = id, %error, "an offered file could not be read");
                registry.close(id, Outcome::Failed);
                return;
            }
        };
        offer.next += len;
        offer.deadline = Instant::now() + READ_IDLE;
        let eof = offer.next >= offer.size;
        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Chunk<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            offer_id: &'a str,
            offset: u64,
            data: &'a str,
            eof: bool,
        }
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let chunk = Chunk {
            kind: "file.chunk",
            offer_id: id,
            offset,
            data: &data,
            eof,
        };
        if sender.try_send_json(&chunk).is_err() {
            registry.close(id, Outcome::Disconnected);
            return;
        }
        if eof {
            registry.close(id, Outcome::Saved);
        }
    }

    /// Offer `file` from `input.session_id`'s pane and wait for the outcome.
    pub async fn offer(
        self: &Arc<Self>,
        input: &OfferRequest,
        file: OfferedFile,
    ) -> Result<(), Failure> {
        let (id, answer) = self.admit(input, file).await?;
        let _guard = OfferGuard {
            offers: self.clone(),
            id: id.clone(),
        };
        tokio::pin!(answer);
        let outcome = loop {
            let Some(deadline) = self.deadline(&id).await else {
                break answer.await.unwrap_or(Outcome::Disconnected);
            };
            tokio::select! {
                result = &mut answer => break result.unwrap_or(Outcome::Disconnected),
                _ = tokio::time::sleep_until(deadline) => self.expire().await,
            }
        };
        tracing::debug!(offer = id, ?outcome, "file offer completed");
        match outcome {
            Outcome::Saved => Ok(()),
            Outcome::Declined => Err((409, "declined", "The file was declined in Splitty")),
            Outcome::Expired => Err((
                408,
                "expired",
                "Nobody chose Save in Splitty within 60 seconds",
            )),
            Outcome::Disconnected => Err((
                409,
                "disconnected",
                "The Splitty window that took the file disconnected or stopped reading",
            )),
            Outcome::Failed => Err((500, "read_failed", "The file could not be read to its end")),
        }
    }

    async fn admit(
        &self,
        input: &OfferRequest,
        file: OfferedFile,
    ) -> Result<(String, oneshot::Receiver<Outcome>), Failure> {
        let mut registry = self.registry.lock().expect("registration registry");
        let recipients: HashSet<String> = registry
            .clients
            .iter()
            .filter(|(_, c)| c.sessions.contains(&input.session_id))
            .map(|(id, _)| id.clone())
            .collect();
        if recipients.is_empty() {
            return Err((
                409,
                "no_client",
                "Show this terminal in an updated Splitty window to receive files",
            ));
        }
        let for_session = registry
            .offers
            .values()
            .filter(|o| o.session == input.session_id)
            .count();
        if registry.offers.len() >= MAX_PENDING || for_session >= MAX_PER_SESSION {
            return Err((
                429,
                "busy",
                "Too many files are waiting for Save; finish them before offering more",
            ));
        }
        let id = hex::encode(rand::random::<[u8; 16]>());
        let expires_at = u64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                + ACCEPT_WITHIN.as_millis(),
        )
        .unwrap_or(u64::MAX);
        let event = SessionMessage::FileOffer {
            offer_id: id.clone(),
            session_id: input.session_id.clone(),
            name: file.name.clone(),
            size: file.size,
            expires_at,
        };
        let mut reached = HashSet::new();
        for recipient in recipients {
            if let Some(c) = registry.clients.get(&recipient) {
                if c.sender.try_send_json(&event).is_ok() {
                    reached.insert(recipient);
                }
            }
        }
        if reached.is_empty() {
            return Err((
                409,
                "disconnected",
                "The receiving Splitty window disconnected",
            ));
        }
        let (answer, rx) = oneshot::channel();
        registry.offers.insert(
            id.clone(),
            Offer {
                session: input.session_id.clone(),
                file: Arc::new(file.file),
                size: file.size,
                recipients: reached,
                declined: false,
                reader: None,
                next: 0,
                deadline: Instant::now() + ACCEPT_WITHIN,
                answer: Some(answer),
            },
        );
        Ok((id, rx))
    }

    async fn deadline(&self, id: &str) -> Option<Instant> {
        self.registry
            .lock()
            .expect("registration registry")
            .offers
            .get(id)
            .map(|o| o.deadline)
    }

    /// Close the offers whose deadline passed: not accepted (`expired`), or
    /// accepted and not read (`disconnected`). Called by each offer's own
    /// timer at its deadline.
    pub async fn expire(&self) {
        let mut registry = self.registry.lock().expect("registration registry");
        let now = Instant::now();
        let expired: Vec<_> = registry
            .offers
            .iter()
            .filter(|(_, o)| now >= o.deadline)
            .map(|(id, o)| {
                let outcome = if o.reader.is_some() {
                    Outcome::Disconnected
                } else {
                    Outcome::Expired
                };
                (id.clone(), outcome)
            })
            .collect();
        for (id, outcome) in expired {
            registry.close(&id, outcome);
        }
    }
}

/// `len` bytes of `file` at `offset`; fewer means the file became shorter.
pub(super) fn read_at(file: &std::fs::File, offset: u64, len: u64) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; usize::try_from(len).map_err(io::Error::other)?];
    let mut filled = 0;
    while filled < bytes.len() {
        #[cfg(unix)]
        let read = {
            use std::os::unix::fs::FileExt;
            file.read_at(&mut bytes[filled..], offset + filled as u64)
        };
        #[cfg(windows)]
        let read = {
            use std::os::windows::fs::FileExt;
            file.seek_read(&mut bytes[filled..], offset + filled as u64)
        };
        match read {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the file became shorter",
                ))
            }
            Ok(n) => filled += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client_session::Message;
    use serde_json::json;
    use splitty_transport::queue::Receiver;

    async fn client(offers: &FileOffers, id: &str, sessions: &[&str]) -> Receiver<Message> {
        let (sender, rx) = ClientSender::channel();
        offers
            .register(
                id,
                Arc::new(sender),
                sessions.iter().map(|s| (*s).into()).collect(),
            )
            .await;
        rx
    }

    async fn event(rx: &mut Receiver<Message>) -> Value {
        let Message::Text(text) = rx.recv().await.expect("event").value else {
            panic!("text frame")
        };
        serde_json::from_str(&text).expect("JSON")
    }

    #[tokio::test]
    async fn dropping_an_offer_closes_the_file_and_its_registration_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let offers = Arc::new(FileOffers::default());
        let mut client = client(&offers, "one", &["s1"]).await;
        let file = opened(dir.path(), b"pending");
        let work = offers.clone();
        let task = tokio::spawn(async move { work.offer(&request(), file).await });
        let offered = event(&mut client).await;
        task.abort();
        let _ = task.await;
        assert!(offers.registry.lock().unwrap().offers.is_empty());
        let closed = event(&mut client).await;
        assert_eq!(closed["type"], "file.closed");
        assert_eq!(closed["offerId"], offered["offerId"]);
    }

    #[tokio::test]
    async fn download_scratch_admission_precedes_read_and_failed_final_delivery_is_not_saved() {
        use splitty_transport::{
            budget::{ConnectionBudget, ProcessBudget},
            queue::Context,
        };
        // 101 raw bytes need 136 Base64 bytes. One case cannot admit the read;
        // the other admits scratch but has no room for the final wire frame.
        for (available, truncate_before_read) in [(236, true), (237, false)] {
            let dir = tempfile::tempdir().unwrap();
            let offers = FileOffers::default();
            let process = ProcessBudget::new(8192, 128);
            let budget = ConnectionBudget::new(process.clone(), 8192, 128);
            let context = Context::new(budget.clone());
            let (sender, mut output) = ClientSender::with_context(context.clone());
            offers
                .register("reader", Arc::new(sender), ["s1".into()].into())
                .await;
            let (id, mut answer) = offers
                .admit(&request(), opened(dir.path(), &[0xff; 101]))
                .await
                .unwrap();
            event(&mut output).await;
            offers.accept("reader", &json!({"offerId":id})).await;
            if truncate_before_read {
                std::fs::write(dir.path().join("report.pdf"), []).unwrap();
            }
            let pressure = budget.reserve(8064 - available, false).unwrap();
            offers
                .read("reader", &json!({"offerId":id,"offset":0}))
                .await;
            assert_eq!(answer.try_recv().unwrap(), Outcome::Disconnected,
                "denied scratch must not read the now-truncated file or falsely report a saved final chunk");
            assert!(context.is_closed());
            assert!(output.try_recv().is_err());
            assert!(offers.registry.lock().unwrap().offers.is_empty());
            assert_eq!(
                budget.used(),
                8064 - available,
                "read/encoding scratch released"
            );
            assert!(budget.data.high_water() <= 8064);
            drop(pressure);
            assert_eq!(process.used(), 0);
        }
    }

    /// A file of `bytes` in `dir`, opened for an offer.
    fn opened(dir: &Path, bytes: &[u8]) -> OfferedFile {
        let path = dir.join("report.pdf");
        std::fs::write(&path, bytes).expect("file");
        open(&path).expect("open")
    }

    fn request() -> OfferRequest {
        OfferRequest {
            session_id: "s1".into(),
            path: "/srv/app/report.pdf".into(),
        }
    }

    /// terminal-sessions, File Offers, Two windows show the session: the
    /// first to accept takes it, the other drops it, and only the reader
    /// gets chunks.
    #[tokio::test]
    async fn two_windows_show_the_session() {
        let dir = tempfile::tempdir().expect("dir");
        let offers = FileOffers::default();
        let mut a = client(&offers, "a", &["s1"]).await;
        let mut b = client(&offers, "b", &["s1"]).await;
        let mut c = client(&offers, "c", &["other"]).await;
        let bytes: Vec<u8> = (0..(CHUNK_BYTES + 10)).map(|i| i as u8).collect();
        let (id, mut answer) = offers
            .admit(&request(), opened(dir.path(), &bytes))
            .await
            .expect("admit");
        let offer = event(&mut a).await;
        assert_eq!(offer["type"], "file.offer");
        assert_eq!(offer["offerId"], id);
        assert_eq!(offer["sessionId"], "s1");
        assert_eq!(offer["name"], "report.pdf");
        assert_eq!(offer["size"], bytes.len() as u64);
        assert!(offer["expiresAt"].as_u64().is_some());
        assert_eq!(event(&mut b).await["offerId"], id);
        assert!(c.try_recv().is_err());

        // Nothing is read before an accept.
        offers.read("b", &json!({"offerId":id,"offset":0})).await;
        assert!(b.try_recv().is_err());

        offers.accept("b", &json!({"offerId":id})).await;
        let closed = event(&mut a).await;
        assert_eq!(
            closed,
            json!({"type":"file.closed","offerId":id,"reason":"taken"})
        );
        offers.accept("a", &json!({"offerId":id})).await;
        offers.read("a", &json!({"offerId":id,"offset":0})).await;
        assert!(a.try_recv().is_err());

        offers.read("b", &json!({"offerId":id,"offset":0})).await;
        let first = event(&mut b).await;
        assert_eq!(first["type"], "file.chunk");
        assert_eq!(first["offset"], 0);
        assert_eq!(first["eof"], false);
        offers
            .read("b", &json!({"offerId":id,"offset":CHUNK_BYTES}))
            .await;
        let second = event(&mut b).await;
        assert_eq!(second["eof"], true);
        let decode = |v: &Value| {
            base64::engine::general_purpose::STANDARD
                .decode(v["data"].as_str().expect("data"))
                .expect("base64")
        };
        assert_eq!([decode(&first), decode(&second)].concat(), bytes);
        assert_eq!(answer.try_recv().expect("answer"), Outcome::Saved);
        assert!(offers
            .registry
            .lock()
            .expect("registration registry")
            .offers
            .is_empty());
    }

    /// terminal-sessions, File Offers, Reading past the order: a read at
    /// another offset gets no chunk.
    #[tokio::test]
    async fn reading_past_the_order_gets_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        let offers = FileOffers::default();
        let mut a = client(&offers, "a", &["s1"]).await;
        let (id, _answer) = offers
            .admit(&request(), opened(dir.path(), &[1; 100]))
            .await
            .expect("admit");
        event(&mut a).await;
        offers.accept("a", &json!({"offerId":id})).await;
        for offset in [50, 1, 100] {
            offers
                .read("a", &json!({"offerId":id,"offset":offset}))
                .await;
        }
        assert!(a.try_recv().is_err());
        offers.read("a", &json!({"offerId":id,"offset":0})).await;
        assert_eq!(event(&mut a).await["eof"], true);
    }

    /// Dismiss during a download: the reader's `file.decline` stops the
    /// transfer as `declined`, and nothing more is read.
    #[tokio::test]
    async fn dismiss_during_a_download() {
        let dir = tempfile::tempdir().expect("dir");
        let offers = FileOffers::default();
        let mut a = client(&offers, "a", &["s1"]).await;
        let bytes = vec![9u8; (2 * CHUNK_BYTES) as usize];
        let (id, mut answer) = offers
            .admit(&request(), opened(dir.path(), &bytes))
            .await
            .expect("admit");
        event(&mut a).await;
        offers.accept("a", &json!({"offerId":id})).await;
        offers.read("a", &json!({"offerId":id,"offset":0})).await;
        assert_eq!(event(&mut a).await["eof"], false);

        offers.decline("a", &json!({"offerId":id})).await;

        assert_eq!(answer.try_recv().expect("answer"), Outcome::Declined);
        offers
            .read("a", &json!({"offerId":id,"offset":CHUNK_BYTES}))
            .await;
        assert!(a.try_recv().is_err());
        assert!(offers
            .registry
            .lock()
            .expect("registration registry")
            .offers
            .is_empty());
    }

    /// A zero-size file is one empty chunk with `eof`.
    #[tokio::test]
    async fn an_empty_file_is_one_empty_chunk() {
        let dir = tempfile::tempdir().expect("dir");
        let offers = FileOffers::default();
        let mut a = client(&offers, "a", &["s1"]).await;
        let (id, answer) = offers
            .admit(&request(), opened(dir.path(), b""))
            .await
            .expect("admit");
        event(&mut a).await;
        offers.accept("a", &json!({"offerId":id})).await;
        offers.read("a", &json!({"offerId":id,"offset":0})).await;
        let chunk = event(&mut a).await;
        assert_eq!(chunk["data"], "");
        assert_eq!(chunk["eof"], true);
        assert_eq!(answer.await.expect("answer"), Outcome::Saved);
    }

    /// control-api, File Offer Requests: no recipient, declines, the limits,
    /// a window that detaches.
    #[tokio::test]
    async fn offers_need_a_recipient_end_on_decline_and_are_bounded() {
        let dir = tempfile::tempdir().expect("dir");
        let offers = FileOffers::default();
        let file = || opened(dir.path(), b"x");
        assert_eq!(
            offers
                .admit(&request(), file())
                .await
                .expect_err("no client")
                .1,
            "no_client"
        );
        let mut a = client(&offers, "a", &["s1"]).await;
        let mut b = client(&offers, "b", &["s1"]).await;

        let (id, mut answer) = offers.admit(&request(), file()).await.expect("admit");
        event(&mut a).await;
        event(&mut b).await;
        offers.decline("a", &json!({"offerId":id})).await;
        assert!(answer.try_recv().is_err(), "b still shows it");
        offers.decline("b", &json!({"offerId":id})).await;
        assert_eq!(answer.try_recv().expect("answer"), Outcome::Declined);

        let (_one, _a1) = offers.admit(&request(), file()).await.expect("first");
        let (_two, _a2) = offers.admit(&request(), file()).await.expect("second");
        assert_eq!(
            offers.admit(&request(), file()).await.expect_err("third").1,
            "busy"
        );

        let detached = OfferRequest {
            session_id: "s2".into(),
            ..request()
        };
        let mut d = client(&offers, "d", &["s2"]).await;
        let (id, mut answer) = offers.admit(&detached, file()).await.expect("admit");
        event(&mut d).await;
        offers.accept("d", &json!({"offerId":id})).await;
        offers.sessions("d", HashSet::new()).await;
        assert_eq!(answer.try_recv().expect("answer"), Outcome::Disconnected);
    }

    /// Not accepted within the minute: `expired`, and the windows drop it.
    #[tokio::test(start_paused = true)]
    async fn an_offer_nobody_saves_expires() {
        let dir = tempfile::tempdir().expect("dir");
        let offers = Arc::new(FileOffers::default());
        let mut a = client(&offers, "a", &["s1"]).await;
        let file = opened(dir.path(), b"x");
        let worker = {
            let offers = offers.clone();
            tokio::spawn(async move { offers.offer(&request(), file).await })
        };
        let offer = event(&mut a).await;
        tokio::time::advance(ACCEPT_WITHIN + Duration::from_secs(1)).await;
        assert_eq!(
            worker.await.expect("worker").expect_err("expired").1,
            "expired"
        );
        assert_eq!(
            event(&mut a).await,
            json!({"type":"file.closed","offerId":offer["offerId"],"reason":"expired"})
        );
    }

    #[test]
    fn only_regular_files_within_the_limit_are_opened() {
        let dir = tempfile::tempdir().expect("dir");
        assert_eq!(open(dir.path()).expect_err("folder").1, "invalid_path");
        assert_eq!(
            open(&dir.path().join("missing")).expect_err("missing").1,
            "invalid_path"
        );
        #[cfg(unix)]
        {
            let fifo = dir.path().join("fifo");
            nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).expect("fifo");
            assert_eq!(open(&fifo).expect_err("fifo").1, "invalid_path");
            let target = dir.path().join("target.txt");
            std::fs::write(&target, "linked").expect("file");
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&target, &link).expect("link");
            let opened = open(&link).expect("link");
            assert_eq!(opened.size, 6);
            assert_eq!(opened.name, "link");
        }
        let big = dir.path().join("big");
        let file = std::fs::File::create(&big).expect("big");
        file.set_len(MAX_FILE_BYTES + 1).expect("sparse");
        assert_eq!(open(&big).expect_err("big").1, "too_large");
    }
}

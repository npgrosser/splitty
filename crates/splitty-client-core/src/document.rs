//! Versioned document assembly on the exact connection that owns the pane.
mod requests;
mod write;
use crate::connection::{identifier, invalid, Client, Event};
use base64::Engine as _;
pub use requests::{Answered, FolderAnswer, FolderAsk, FolderRequest, UploadHead, UploadPart};
use serde_json::{json, Value};
pub use splitty_core::protocol::changes;
pub use splitty_core::protocol::entries;
pub use splitty_core::protocol::folders::{self, Browse};
pub use splitty_core::protocol::html_assets::{self, Request as HtmlAssets};
use splitty_core::protocol::message_type::MessageType;
pub use splitty_core::protocol::tree;
use splitty_transport::budget::{ConnectionBudget, Lease};
use std::io;
use uuid::Uuid;
pub use write::{
    Editable, NotEditable, TextForm, ViewerWrite, WriteFailed, WritePlace, VIEWER_WRITE_LIMIT,
};

const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
const MAX_CHUNK_BYTES: usize = 1024 * 1024;

/// Retain this object while its bytes are used by a document view. The native
/// text engine may own its layout, but transport document storage stays charged.
#[derive(Debug)]
pub struct Document {
    pub connection_id: Uuid,
    bytes: Vec<u8>,
    version: String,
    _lease: Lease,
}

impl Document {
    #[cfg(feature = "ui-test-support")]
    #[doc(hidden)]
    pub fn ui_test_chunk(version: &str, bytes: &[u8]) -> Self {
        Self {
            connection_id: Uuid::new_v4(),
            bytes: bytes.to_vec(),
            version: version.into(),
            _lease: ConnectionBudget::default()
                .reserve(bytes.len() + version.len(), false)
                .expect("fixture chunk"),
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn version(&self) -> &str {
        &self.version
    }
}

pub const DOWNLOAD_BYTES: u64 = splitty_core::protocol::upload::MAX_FILE_BYTES;

/// A range consumer gets one charged chunk, independently of document updates.
pub type Part = Result<(usize, Document), String>;

/// A single range for a native player. Later ranges always name the
/// version and total length seen in the first answer.
#[derive(Clone, Debug, Default)]
pub struct MediaPosition {
    pub offset: usize,
    pub version: Option<String>,
    pub size: usize,
    /// Absent on older services. Zero requests metadata only.
    pub range_bytes: Option<usize>,
    pub download: bool,
    pub reply: Option<tokio::sync::mpsc::Sender<Part>>,
}

impl MediaPosition {
    pub fn inspect(ranged: bool) -> Self {
        Self {
            range_bytes: ranged.then_some(0),
            ..Self::default()
        }
    }

    fn max_file_size(&self) -> u64 {
        match (self.range_bytes, self.download) {
            (None, _) => splitty_core::mux::VIEWER_MEDIA_LIMIT as u64,
            (_, true) => DOWNLOAD_BYTES,
            _ => folders::MAX_STREAM_BYTES,
        }
    }
}

/// One generation of this window's folder selection. The token stays local.
#[derive(Clone, Debug)]
pub struct FolderRead {
    pub id: Uuid,
    pub target: Browse,
}

impl FolderRead {
    pub fn new(target: Browse) -> Self {
        Self {
            id: Uuid::new_v4(),
            target,
        }
    }
}

/// What a pane's file or the files below its folder changed since the last
/// commit, or since the branch left another one. The ID stays local and tells
/// late answers apart.
#[derive(Clone, Debug)]
pub struct ChangesRead {
    pub id: Uuid,
    /// A folder, or one of its files. Without it the pane's own file.
    pub target: Option<Browse>,
    /// The version of the file that is shown.
    pub document: Option<String>,
    pub since: Option<changes::Fork>,
}

impl ChangesRead {
    pub fn new(target: Option<Browse>, document: Option<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            target,
            document,
            since: None,
        }
    }

    fn is_folder(&self) -> bool {
        self.target.as_ref().is_some_and(|t| t.name.is_none())
    }
}

/// One pending read. A new connection needs a new read, even for the same pane.
pub struct DocumentRead {
    pub(crate) changes: Option<ChangesRead>,
    /// All that is below the folder of `browse`.
    is_tree: bool,
    pub(crate) browse: Option<FolderRead>,
    pub(crate) html_assets: Option<HtmlAssets>,
    pub(crate) media: Option<MediaPosition>,
    connection_id: Uuid,
    request_id: String,
    pane_id: String,
    picture: usize,
    document: Option<Document>,
    pub(crate) size: usize,
    finished: bool,
    /// The version the reader has; the service answers `viewer.unchanged` for it.
    if_version: Option<String>,
    _lease: Lease,
}

/// How a read ended.
pub enum ReadOutcome {
    Document(Document),
    /// The document is still the version the read named.
    Unchanged,
    Failed {
        code: String,
        error: String,
    },
}

impl Client {
    pub fn read_document(&self, pane_id: &str) -> io::Result<DocumentRead> {
        self.read_document_if(pane_id, 0, None)
    }

    /// Read a document, or the one at this place among a pane's pictures, unless
    /// it still is `if_version`.
    pub fn read_document_if(
        &self,
        pane_id: &str,
        picture: usize,
        if_version: Option<&str>,
    ) -> io::Result<DocumentRead> {
        self.read_preview(pane_id, picture, if_version, None, None, None)
    }

    pub(crate) fn read_preview(
        &self,
        pane_id: &str,
        picture: usize,
        if_version: Option<&str>,
        media: Option<MediaPosition>,
        html_assets: Option<HtmlAssets>,
        browse: Option<FolderRead>,
    ) -> io::Result<DocumentRead> {
        identifier(pane_id)?;
        if let Some(request) = &browse {
            if picture != 0
                || html_assets.is_some()
                || media
                    .as_ref()
                    .is_some_and(|part| part.range_bytes.is_none() || request.target.name.is_none())
                || request.target.path().is_none()
            {
                return Err(invalid("invalid folder request"));
            }
        }
        if let Some(part) = &media {
            if picture != 0
                || html_assets.is_some()
                || part.offset > 0 && part.version.is_none()
                || part
                    .range_bytes
                    .is_some_and(|n| n > MAX_CHUNK_BYTES || n == 0 && part.offset != 0)
                || part.download && (part.range_bytes.is_none() || part.reply.is_none())
                || part
                    .version
                    .as_ref()
                    .is_some_and(|v| v.is_empty() || v.len() > 256 || if_version.is_some())
            {
                return Err(invalid("invalid viewer range"));
            }
        }
        if if_version.is_some_and(|version| version.is_empty() || version.len() > 256) {
            return Err(invalid("invalid document version"));
        }
        let lease = self
            .sender()
            .context()
            .budget
            .reserve(if browse.is_some() { 5120 } else { 1024 }, false)
            .map_err(io::Error::other)?;
        let read = DocumentRead {
            changes: None,
            is_tree: false,
            browse,
            html_assets,
            media,
            connection_id: self.connection_id(),
            request_id: Uuid::new_v4().to_string(),
            pane_id: pane_id.into(),
            picture,
            document: None,
            size: 0,
            finished: false,
            if_version: if_version.map(str::to_owned),
            _lease: lease,
        };
        read.send(self)?;
        Ok(read)
    }

    /// Read all that is below a folder.
    pub(crate) fn read_tree(&self, pane_id: &str, directory: &str) -> io::Result<DocumentRead> {
        identifier(pane_id)?;
        let target = Browse {
            directory: directory.into(),
            name: None,
        };
        if target.path().is_none() {
            return Err(invalid("invalid folder request"));
        }
        let lease = self
            .sender()
            .context()
            .budget
            .reserve(5120, false)
            .map_err(io::Error::other)?;
        let read = DocumentRead {
            changes: None,
            is_tree: true,
            browse: Some(FolderRead::new(target)),
            html_assets: None,
            media: None,
            connection_id: self.connection_id(),
            request_id: Uuid::new_v4().to_string(),
            pane_id: pane_id.into(),
            picture: 0,
            document: None,
            size: 0,
            finished: false,
            if_version: None,
            _lease: lease,
        };
        read.send(self)?;
        Ok(read)
    }

    pub(crate) fn read_changes(
        &self,
        pane_id: &str,
        changes: ChangesRead,
        if_version: Option<&str>,
    ) -> io::Result<DocumentRead> {
        identifier(pane_id)?;
        let too_long = |version: &str| version.is_empty() || version.len() > 256;
        if changes.target.as_ref().is_some_and(|t| t.path().is_none())
            || changes.is_folder() && changes.document.is_some()
            || changes.document.as_deref().is_some_and(too_long)
            || if_version.is_some_and(too_long)
        {
            return Err(invalid("invalid changes request"));
        }
        let lease = self
            .sender()
            .context()
            .budget
            .reserve(5120, false)
            .map_err(io::Error::other)?;
        let read = DocumentRead {
            changes: Some(changes),
            is_tree: false,
            browse: None,
            html_assets: None,
            media: None,
            connection_id: self.connection_id(),
            request_id: Uuid::new_v4().to_string(),
            pane_id: pane_id.into(),
            picture: 0,
            document: None,
            size: 0,
            finished: false,
            if_version: if_version.map(str::to_owned),
            _lease: lease,
        };
        read.send(self)?;
        Ok(read)
    }
}

impl DocumentRead {
    pub(crate) fn request_id(&self) -> &str {
        &self.request_id
    }

    /// Whether `event` answers this read on its connection.
    pub fn answers(&self, event: &Event) -> bool {
        event.connection_id == self.connection_id
            && event.json().is_some_and(|value| {
                value["requestId"].as_str() == Some(self.request_id.as_str())
                    && matches!(
                        MessageType::of(value),
                        MessageType::ViewerChunk
                            | MessageType::ViewerUnchanged
                            | MessageType::ViewerAnchored
                            | MessageType::ViewerReviewed
                            | MessageType::ViewerFailed
                            | MessageType::ViewerReviewAnswered
                    )
            })
    }

    /// Take an answer: None while more chunks are on their way.
    pub fn settle(&mut self, client: &Client, event: &Event) -> Option<ReadOutcome> {
        if !self.answers(event) {
            return None;
        }
        let value = event.json()?;
        let words = |key: &str, limit: usize| -> String {
            value[key]
                .as_str()
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_control())
                .take(limit)
                .collect()
        };
        match MessageType::of(value) {
            MessageType::ViewerUnchanged => {
                self.finished = true;
                if (self.browse.is_some()
                    || self.media.is_some()
                    || self.html_assets.is_some()
                    || self.changes.is_some())
                    && (self.document.is_some()
                        || self.if_version.is_none()
                        || value["version"].as_str() != self.if_version.as_deref())
                {
                    return Some(ReadOutcome::Failed {
                        code: "invalid".into(),
                        error: "Unexpected document version".into(),
                    });
                }
                Some(ReadOutcome::Unchanged)
            }
            MessageType::ViewerFailed => {
                self.finished = true;
                Some(ReadOutcome::Failed {
                    code: words("code", 64),
                    error: words("error", 512),
                })
            }
            _ => match self.accept(client, event) {
                Ok(Some(document)) => Some(ReadOutcome::Document(document)),
                Ok(None) => None,
                Err(error) => Some(ReadOutcome::Failed {
                    code: "invalid".into(),
                    error: error.to_string(),
                }),
            },
        }
    }

    /// Ignore unrelated events; reject another connection before inspecting
    /// any peer-controlled request ID. Successful partial chunks request the
    /// next versioned chunk, never mixing a changed file into retained bytes.
    pub fn accept(&mut self, client: &Client, event: &Event) -> io::Result<Option<Document>> {
        if client.connection_id() != self.connection_id || event.connection_id != self.connection_id
        {
            return Err(invalid("document belongs to another connection"));
        }
        let Some(value) = event.json() else {
            return Ok(None);
        };
        if value["requestId"].as_str() != Some(self.request_id.as_str()) {
            return Ok(None);
        }
        let budget = client.sender().context().budget;
        let result = self.consume(value, &budget);
        match result {
            Ok(Some(document)) => Ok(Some(document)),
            Ok(None) => {
                let sent = self.send(client);
                if sent.is_err() {
                    self.finished = true;
                    self.document = None;
                }
                sent.map(|()| None)
            }
            Err(error) => {
                self.finished = true;
                self.document = None;
                Err(error)
            }
        }
    }

    fn send(&self, client: &Client) -> io::Result<()> {
        if self.finished {
            return Err(invalid("document read already finished"));
        }
        let ticket = self.html_assets.as_ref().map(|request| &request.ticket);
        if ticket.is_some_and(html_assets::Ticket::is_given_up) {
            return Err(invalid("nobody waits for the resource any more"));
        }
        let offset = self.document.as_ref().map_or(0, |doc| doc.bytes.len());
        let version = self.document.as_ref().map(|doc| doc.version.as_str());
        let (offset, version) = match &self.media {
            Some(pos) => (pos.offset, pos.version.as_deref()),
            None => (offset, version),
        };
        let if_version = self.if_version.as_deref().filter(|_| offset == 0);
        let request_size = self.html_assets.as_ref().map_or(0, |request| {
            request.document.len()
                + request.document_version.len()
                + request.root.len()
                + request.sources.iter().map(String::len).sum::<usize>()
                + request.file.as_ref().map_or(0, |file| file.source.len())
        });
        let target = match (&self.browse, &self.changes) {
            (Some(read), _) => Some(&read.target),
            (_, Some(read)) => read.target.as_ref(),
            _ => None,
        };
        let request_size = request_size
            + target.map_or(0, |target| {
                target.directory.len() + target.name.as_ref().map_or(0, String::len)
            });
        client.command(request_size, || {
            let mut message = json!({"type":"viewer.read", "requestId":self.request_id,
            "paneId":self.pane_id, "offset":offset, "version":version});
            if let Some(known) = if_version {
                message["ifVersion"] = json!(known);
            }
            if let Some(target) = target {
                message["browse"] = json!(target);
            }
            if self.is_tree {
                message["tree"] = json!(true);
            }
            if let Some(read) = &self.changes {
                message["changes"] = json!(changes::Request {
                    document_version: read.document.clone(),
                    since: read.since.clone(),
                });
            }
            if let Some(request) = &self.html_assets {
                message["htmlAssets"] = json!(request);
            }
            if let Some(part) = &self.media {
                if !part.download {
                    message["media"] = json!(true);
                }
                if let Some(length) = part.range_bytes {
                    message["rangeBytes"] = json!(length);
                }
            }
            if self.picture > 0 {
                message["picture"] = json!(self.picture);
            }
            message
        })
    }

    fn consume(
        &mut self,
        value: &Value,
        budget: &ConnectionBudget,
    ) -> io::Result<Option<Document>> {
        if self.finished {
            return Err(invalid("document read already finished"));
        }
        match MessageType::of(value) {
            MessageType::ViewerFailed => return Err(invalid("service refused document read")),
            MessageType::ViewerChunk => {}
            _ => return Err(invalid("unexpected document response")),
        }
        let size = value["size"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| {
                *n as u64
                    <= self
                        .media
                        .as_ref()
                        .map_or(MAX_DOCUMENT_BYTES as u64, MediaPosition::max_file_size)
            })
            .ok_or_else(|| invalid("document exceeds limit"))?;
        let offset = value["offset"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| invalid("invalid document offset"))?;
        let version = value["version"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 256)
            .ok_or_else(|| invalid("invalid document version"))?;
        let data = value["data"]
            .as_str()
            .filter(|v| v.len() <= MAX_CHUNK_BYTES.div_ceil(3) * 4)
            .ok_or_else(|| invalid("invalid document chunk"))?;
        let eof = value["eof"]
            .as_bool()
            .ok_or_else(|| invalid("missing document end flag"))?;
        if self.changes.is_some() && !version.starts_with("g-") {
            return Err(invalid("invalid changes response"));
        }
        if let Some(read) = &self.browse {
            let valid = if self.is_tree {
                version.starts_with("w-")
            } else if read.target.name.is_some() {
                version.starts_with("f-")
            } else {
                version.starts_with("l-") && size <= MAX_CHUNK_BYTES && eof
            };
            if !valid {
                return Err(invalid("invalid folder response"));
            }
        }
        let origin = self.media.as_ref().map_or(0, |p| p.offset);
        if self.document.is_none() {
            if offset != origin
                || self.media.as_ref().is_some_and(|p| {
                    p.version.is_some() && (p.version.as_deref() != Some(version) || p.size != size)
                })
            {
                return Err(invalid("document changed during read"));
            }
            // Media requests deliver one charged chunk to the native view.
            // Only the window can request the next one after consuming it.
            let capacity = if self.media.is_some() {
                size.saturating_sub(offset).min(MAX_CHUNK_BYTES)
            } else {
                size
            };
            let lease = budget
                .reserve(capacity + version.len(), false)
                .map_err(io::Error::other)?;
            self.document = Some(Document {
                connection_id: self.connection_id,
                bytes: Vec::with_capacity(capacity),
                version: version.into(),
                _lease: lease,
            });
            self.size = size;
        }
        let document = self.document.as_mut().expect("allocated document");
        if size != self.size
            || version != document.version
            || offset != origin + document.bytes.len()
        {
            return Err(invalid("document changed during read"));
        }
        let _scratch = budget
            .reserve(base64::decoded_len_estimate(data.len()), false)
            .map_err(io::Error::other)?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|_| invalid("invalid document encoding"))?;
        let end = offset
            .checked_add(bytes.len())
            .filter(|end| *end <= size)
            .ok_or_else(|| invalid("document chunk exceeds declared size"))?;
        let requested = self.media.as_ref().and_then(|part| part.range_bytes);
        if bytes.len() > MAX_CHUNK_BYTES
            || eof != (end == size)
            || requested.is_some_and(|limit| bytes.len() != limit.min(size - offset))
            || (!eof && bytes.is_empty() && requested != Some(0))
        {
            return Err(invalid("inconsistent document chunk"));
        }
        document.bytes.extend_from_slice(&bytes);
        if eof || self.media.is_some() {
            self.finished = true;
            Ok(self.document.take())
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use splitty_transport::budget::ProcessBudget;

    fn read(budget: &ConnectionBudget) -> DocumentRead {
        DocumentRead {
            changes: None,
            is_tree: false,
            browse: None,
            html_assets: None,
            media: None,
            connection_id: Uuid::new_v4(),
            request_id: "r".into(),
            pane_id: "p".into(),
            picture: 0,
            document: None,
            size: 0,
            finished: false,
            if_version: None,
            _lease: budget.reserve(1024, false).unwrap(),
        }
    }

    fn chunk(offset: usize, size: usize, version: &str, data: &[u8], eof: bool) -> Value {
        json!({"type":"viewer.chunk", "offset":offset, "size":size, "version":version,
            "data":base64::engine::general_purpose::STANDARD.encode(data), "eof":eof})
    }

    #[test]
    fn folder_replies_distinguish_a_one_chunk_listing_from_a_file() {
        let budget = ConnectionBudget::default();
        for (name, version, eof, valid) in [
            (None, "l-1", true, true),
            (None, "l-1", false, false),
            (None, "f-1", true, false),
            (Some("file"), "f-1", false, true),
            (Some("file"), "l-1", true, false),
        ] {
            let mut pending = read(&budget);
            pending.browse = Some(FolderRead::new(Browse {
                directory: "/dir".into(),
                name: name.map(str::to_owned),
            }));
            let message = chunk(0, if eof { 2 } else { 4 }, version, b"ab", eof);
            assert_eq!(pending.consume(&message, &budget).is_ok(), valid);
        }
    }

    #[test]
    fn a_single_resource_comes_in_chunks_of_one_version() {
        let budget = ConnectionBudget::default();
        let mut pending = read(&budget);
        pending.html_assets = Some(HtmlAssets {
            document: "/dir/a.html".into(),
            document_version: "f-9".into(),
            root: "/dir".into(),
            sources: Vec::new(),
            file: Some(html_assets::Single {
                source: "a.png".into(),
                max_bytes: 4,
            }),
            ticket: Default::default(),
        });
        let sent = serde_json::to_value(pending.html_assets.as_ref().unwrap()).unwrap();
        assert_eq!(sent["file"], json!({"source": "a.png", "maxBytes": 4}));
        assert!(pending
            .consume(&chunk(0, 4, "f-1", b"ab", false), &budget)
            .unwrap()
            .is_none());
        let whole = pending.consume(&chunk(2, 4, "f-1", b"cd", true), &budget);
        let whole = whole.unwrap().unwrap();
        assert_eq!((whole.bytes(), whole.version()), (&b"abcd"[..], "f-1"));
    }

    #[test]
    fn range_metadata_and_seeks_are_bounded_even_at_zero() {
        let budget = ConnectionBudget::default();
        let size = 800 * MAX_CHUNK_BYTES;
        let mut info = read(&budget);
        info.media = Some(MediaPosition::inspect(true));
        assert!(info
            .consume(&chunk(0, size, "f-v", b"", false), &budget)
            .unwrap()
            .unwrap()
            .bytes()
            .is_empty());
        for (at, ver, data, ok) in [
            (0, "f-v", &b"ab"[..], true),
            (0, "f-new", b"ab", false),
            (size - 8, "f-v", b"abc", false),
            (size - 8, "f-v", b"ab", true),
            (size - 8, "f-v", b"", false),
        ] {
            let mut r = read(&budget);
            r.media = Some(MediaPosition {
                offset: at,
                version: Some("f-v".into()),
                size,
                range_bytes: Some(2),
                ..Default::default()
            });
            assert_eq!(
                r.consume(&chunk(at, size, ver, data, false), &budget)
                    .is_ok(),
                ok
            );
            assert!(budget.used() < 2 * MAX_CHUNK_BYTES);
        }
    }

    #[test]
    fn media_is_opt_in_and_versioned() {
        let budget = ConnectionBudget::default();
        let mut pending = read(&budget);
        let size = 56 * 1024 * 1024;
        let first = chunk(0, size, "v1", b"header", false);
        assert!(pending.consume(&first, &budget).is_err());
        pending.media = Some(MediaPosition::default());
        let one = pending.consume(&first, &budget).unwrap().unwrap();
        assert_eq!(one.bytes(), b"header");
        assert!(budget.used() <= MAX_CHUNK_BYTES + 2048);
        drop(one);
        let mut pending = read(&budget);
        pending.media = Some(MediaPosition {
            offset: 6,
            version: Some("v1".into()),
            size,
            ..Default::default()
        });
        assert!(pending
            .consume(&chunk(6, size, "v2", b"data", false), &budget)
            .is_err());
        assert!(budget.used() < 1024 * 1024);
    }

    #[test]
    fn assembly_keeps_its_charge_and_rejects_changed_versions_offsets_and_sizes() {
        let budget = ConnectionBudget::default();
        let mut pending = read(&budget);
        assert!(pending
            .consume(&chunk(0, 4, "v1", b"ab", false), &budget)
            .unwrap()
            .is_none());
        for bad in [
            chunk(2, 4, "v2", b"cd", true),
            chunk(1, 4, "v1", b"cd", true),
            chunk(2, 5, "v1", b"cd", true),
            chunk(2, 4, "v1", b"cd", false),
        ] {
            assert!(pending.consume(&bad, &budget).is_err());
        }
        let document = pending
            .consume(&chunk(2, 4, "v1", b"cd", true), &budget)
            .unwrap()
            .unwrap();
        drop(pending);
        assert_eq!(document.bytes(), b"abcd");
        assert_eq!(budget.used(), 6);
        drop(document);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn announced_storage_is_reserved_before_document_allocation() {
        let budget = ConnectionBudget::new(ProcessBudget::new(4096, 0), 4096, 0);
        let mut pending = read(&budget);
        assert!(pending
            .consume(&chunk(0, 5000, "v", b"a", false), &budget)
            .is_err());
        assert!(pending.document.is_none());
        assert_eq!(budget.used(), 1024);
        assert!(pending
            .consume(&chunk(0, MAX_DOCUMENT_BYTES + 1, "v", b"a", false), &budget)
            .is_err());
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn a_resource_that_is_given_up_asks_for_no_further_chunk() {
        let (runtime, _) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let request = HtmlAssets {
            document: "/dir/a.html".into(),
            document_version: "f-9".into(),
            root: "/dir".into(),
            sources: Vec::new(),
            file: Some(html_assets::Single {
                source: "a.png".into(),
                max_bytes: 4,
            }),
            ticket: Default::default(),
        };
        let start = || client.read_preview("p", 0, None, None, Some(request.clone()), None);
        let mut read = start().unwrap();
        let budget = client.sender().context().budget;
        let first = chunk(0, 4, "f-1", b"ab", false);
        assert!(read.consume(&first, &budget).unwrap().is_none());
        assert!(read.send(&client).is_ok());
        request.ticket.give_up();
        assert!(read.send(&client).is_err() && start().is_err());
        drop(read);
        client.finish().await.unwrap();
        service.close().await.unwrap();
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn reused_request_and_pane_do_not_admit_a_reply_from_another_connection() {
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let mut old_client = service.connect().await.unwrap();
        let current_client = service.connect().await.unwrap();
        let old_read = old_client.read_document("same-pane").unwrap();
        let mut current_read = current_client.read_document("same-pane").unwrap();
        current_read.request_id.clone_from(&old_read.request_id);
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let event = old_client.next_event().await.unwrap().unwrap();
                if event
                    .json()
                    .is_some_and(|json| json["requestId"] == old_read.request_id)
                {
                    break event;
                }
            }
        })
        .await
        .unwrap();
        assert!(current_read.accept(&current_client, &event).is_err());
        assert!(
            !current_read.finished,
            "foreign failure must not settle the current read"
        );
        assert!(current_read.document.is_none());
        assert!(current_read.accept(&old_client, &event).is_err());
        drop(event);
        drop(old_read);
        drop(current_read);
        old_client.finish().await.unwrap();
        current_client.finish().await.unwrap();
        service.close().await.unwrap();
        assert!(!path.exists());
    }
}

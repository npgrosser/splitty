//! `viewer.read`: a viewer pane's document in chunks, over the connection of
//! the window that shows it (`viewer-panes`, Reading A Document). The server
//! keeps nothing between two chunks: every answer names the document's
//! version, and a later chunk names the version of the first, so that a file
//! changed in between fails the read instead of mixing two versions. Reads
//! run off the connection's message loop, at most four at a time.
//!
//! `viewer.anchor` and `viewer.review` read the whole document the same way
//! and answer the anchors of the pane's annotations in its source and the
//! pane's review (`mux-protocol`, Review Texts And Anchors). They take the
//! pane's record when the message arrives, so that the connection's earlier
//! operations are in it, and share the reads in flight.
//!
//! `viewer.write` saves what the user has changed in the file (Writing A
//! Document), one file at a time.
//!
//! `viewer.files` moves, renames and creates entries of a folder (Arranging
//! The Entries Of A Folder), in one line with the saves.
mod arrange;
mod assets;
mod changes;
mod folders;
mod tree;
mod write;
use std::io;
use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use splitty_core::ids::PaneId;
use splitty_core::mux::{
    anchors_in_list_order, build_review, viewer_path_is_valid, viewer_source_text,
    AnnotationAnchor, RenderedPassage, ReviewRequest, SentEntry, Store, Verdict, ViewerSource,
    ViewerState, RENDERED_PASSAGE_LIMIT, VIEWER_TEXT_LIMIT,
};
use splitty_core::protocol::entries;
use splitty_core::protocol::folders::{file_version, Browse};
use splitty_transport::budget::{ConnectionBudget, Lease};
use tokio::sync::Semaphore;

use super::files::{self, OpenError};
use super::sender::ClientSender;
use crate::git;

/// The largest file a viewer pane shows.
pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// The most text a text document holds, in bytes of UTF-8, the most
/// characters of its title, and the longest reply in a thread: the limits the
/// CLI checks its input against before it sends it.
pub const MAX_TEXT_BYTES: usize = VIEWER_TEXT_LIMIT;
pub const MAX_TITLE_CHARS: usize = splitty_core::mux::VIEWER_TITLE_LIMIT;
pub const MAX_REPLY_BYTES: usize = splitty_core::mux::ANNOTATION_TEXT_LIMIT;
/// The most bytes of a document one `viewer.chunk` carries, decoded.
pub const CHUNK_BYTES: u64 = 1024 * 1024;
/// Reads of one connection in flight at once; `busy` beyond.
const MAX_IN_FLIGHT: usize = 4;
/// Comparisons with the last commit, counted apart: Git can take seconds, and
/// a document must not wait for it. A folder and its open file fit.
const MAX_COMPARISONS: usize = 2;
/// Writes of one connection, which run one after the other; `busy` beyond.
const MAX_WRITES: usize = 8;
/// The longest `requestId` a read may carry.
const MAX_REQUEST_ID: usize = 128;

/// The `code` of `viewer.failed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    UnknownPane,
    NotFound,
    NotAFile,
    Git,
    /// The file or folder is in no Git working tree.
    NotARepository,
    Revision,
    /// The branches have none, or the repository does not know it.
    NoCommonCommit,
    GitTimeout,
    TooLarge,
    Unreadable,
    Changed,
    Busy,
    Invalid,
    /// Something has the name of the new file already.
    Exists,
    ReadOnly,
    NoSpace,
    /// The folder is on another file system.
    OtherDisk,
}

impl Code {
    pub(super) fn message(self) -> &'static str {
        match self {
            Code::UnknownPane => "No viewer pane has this ID",
            Code::NotFound => "The file does not exist",
            Code::Git => "Could not read Git changes. Check that Git is installed and this is a working tree.",
            Code::NotARepository => "This is in no Git working tree.",
            Code::Revision => "Git could not resolve the requested commit or branch.",
            Code::NoCommonCommit => "Git knows no commit that both branches have. In a shallow clone the history may be cut off before it.",
            Code::GitTimeout => "The comparison took longer than ten seconds.",
            Code::NotAFile => "Only regular files can be shown",
            Code::TooLarge => "The document is too large to show",
            Code::Unreadable => "The file cannot be read",
            Code::Changed => "The document has changed meanwhile",
            Code::Busy => "Too many requests are in flight; try again later",
            Code::Invalid => "The request is malformed",
            Code::Exists => "There is something with this name already",
            Code::ReadOnly => "The file may not be written",
            Code::NoSpace => "There is no room left for the file",
            Code::OtherDisk => "The folder is on another file system",
        }
    }
}

impl From<git::Error> for Code {
    fn from(error: git::Error) -> Self {
        match error {
            git::Error::Git | git::Error::TooLarge => Self::Git,
            git::Error::NotARepository => Self::NotARepository,
            git::Error::Unknown => Self::Revision,
            git::Error::Unrelated => Self::NoCommonCommit,
            git::Error::TimedOut => Self::GitTimeout,
            git::Error::Busy => Self::Busy,
            git::Error::Missing => Self::NotFound,
            git::Error::NotAFolder => Self::NotAFile,
            git::Error::Unreadable => Self::Unreadable,
        }
    }
}

/// Where a read starts and which version it expects.
#[derive(Debug)]
struct Position {
    media: bool,
    range_bytes: Option<u64>,
    offset: u64,
    /// The version of the first chunk; required after it.
    version: Option<String>,
    /// At offset 0: answer `viewer.unchanged` when the document has it.
    if_version: Option<String>,
}

#[derive(Debug)]
struct ReadRequest {
    request_id: String,
    pane_id: String,
    /// The place of the file among a pane's pictures.
    picture: usize,
    browse: Option<Browse>,
    /// All that is below the folder instead of its entries.
    tree: bool,
    html_assets: Option<splitty_core::protocol::html_assets::Request>,
    changes: Option<splitty_core::protocol::changes::Request>,
    at: Position,
}

impl ReadRequest {
    /// The read, or the `requestId` to answer `invalid` with.
    fn parse(value: &Value) -> Result<Self, String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Incoming {
            request_id: String,
            pane_id: String,
            #[serde(default)]
            picture: usize,
            #[serde(default)]
            media: bool,
            range_bytes: Option<u64>,
            browse: Option<Browse>,
            #[serde(default)]
            tree: bool,
            html_assets: Option<splitty_core::protocol::html_assets::Request>,
            changes: Option<splitty_core::protocol::changes::Request>,
            offset: u64,
            #[serde(default)]
            version: Option<String>,
            #[serde(default)]
            if_version: Option<String>,
        }
        let echo = value["requestId"]
            .as_str()
            .filter(|id| id.len() <= MAX_REQUEST_ID)
            .unwrap_or_default()
            .to_owned();
        match Incoming::deserialize(value) {
            Ok(read)
                if read.request_id.len() <= MAX_REQUEST_ID
                    && (read.offset == 0 || read.version.is_some())
                    && read.range_bytes.is_none_or(|length| {
                        length <= CHUNK_BYTES
                            && (length > 0 || read.offset == 0)
                            && read.picture == 0
                            && read.html_assets.is_none()
                            && read
                                .browse
                                .as_ref()
                                .is_none_or(|target| target.name.is_some())
                            && !(read.version.is_some() && read.if_version.is_some())
                    })
                    && (!read.tree
                        || read.changes.is_none()
                            && !read.media
                            && read.range_bytes.is_none()
                            && read.browse.as_ref().is_some_and(|it| it.name.is_none()))
                    && (read.changes.is_none()
                        || read.picture == 0
                            && !read.media
                            && read.range_bytes.is_none()
                            && read.html_assets.is_none()) =>
            {
                Ok(Self {
                    request_id: read.request_id,
                    pane_id: read.pane_id,
                    picture: read.picture,
                    browse: read.browse,
                    tree: read.tree,
                    html_assets: read.html_assets,
                    changes: read.changes,
                    at: Position {
                        media: read.media,
                        range_bytes: read.range_bytes,
                        offset: read.offset,
                        version: read.version,
                        if_version: read.if_version,
                    },
                })
            }
            _ => Err(echo),
        }
    }
}

/// A read's answer before its `requestId` is added.
#[derive(Debug)]
enum Answer {
    Chunk {
        offset: u64,
        size: u64,
        version: String,
        data: String,
        eof: bool,
        /// The read's bytes and their Base64, until the answer is queued.
        _scratch: Lease,
    },
    Unchanged {
        version: String,
    },
    Written {
        version: String,
    },
    Arranged(entries::Outcome<Code>),
    Anchored {
        pane_id: String,
        version: String,
        anchors: Vec<AnnotationAnchor>,
    },
    Reviewed {
        pane_id: String,
        version: String,
        review: splitty_core::mux::Review,
    },
    Failed(Code),
}

#[derive(Serialize)]
#[serde(tag = "type")]
enum Wire<'a> {
    #[serde(rename = "viewer.chunk", rename_all = "camelCase")]
    Chunk {
        request_id: &'a str,
        offset: u64,
        size: u64,
        version: &'a str,
        data: &'a str,
        eof: bool,
    },
    #[serde(rename = "viewer.unchanged", rename_all = "camelCase")]
    Unchanged {
        request_id: &'a str,
        version: &'a str,
    },
    #[serde(rename = "viewer.written", rename_all = "camelCase")]
    Written {
        request_id: &'a str,
        version: &'a str,
    },
    #[serde(rename = "viewer.files_done", rename_all = "camelCase")]
    Arranged {
        request_id: &'a str,
        #[serde(flatten)]
        outcome: &'a entries::Outcome<Code>,
    },
    #[serde(rename = "viewer.anchored", rename_all = "camelCase")]
    Anchored {
        request_id: &'a str,
        pane_id: &'a str,
        version: &'a str,
        anchors: &'a [AnnotationAnchor],
    },
    #[serde(rename = "viewer.reviewed", rename_all = "camelCase")]
    Reviewed {
        request_id: &'a str,
        pane_id: &'a str,
        version: &'a str,
        text: &'a str,
        count: usize,
        entries: &'a [SentEntry],
    },
    #[serde(rename = "viewer.failed", rename_all = "camelCase")]
    Failed {
        request_id: &'a str,
        code: Code,
        error: &'static str,
    },
}

/// The viewer reads and writes of one connection.
pub(super) struct Reads {
    store: Arc<Store>,
    sender: Arc<ClientSender>,
    in_flight: Arc<Semaphore>,
    comparing: Arc<Semaphore>,
    /// Counted apart as well: a save does not wait for reads.
    writing: Arc<Semaphore>,
    /// Those that are written or wait for it.
    writes: Arc<Semaphore>,
}

impl Reads {
    pub(super) fn new(store: Arc<Store>, sender: Arc<ClientSender>) -> Self {
        Self {
            store,
            sender,
            in_flight: Arc::new(Semaphore::new(MAX_IN_FLIGHT)),
            comparing: Arc::new(Semaphore::new(MAX_COMPARISONS)),
            writing: Arc::new(Semaphore::new(1)),
            writes: Arc::new(Semaphore::new(MAX_WRITES)),
        }
    }

    /// Answer `viewer.read` off the message loop; a malformed read, and one
    /// beyond the reads in flight, at once.
    pub(super) fn read(&self, value: &Value) {
        let request = match ReadRequest::parse(value) {
            Ok(request) => request,
            Err(request_id) => {
                return send(&self.sender, &request_id, Answer::Failed(Code::Invalid))
            }
        };
        let slots = match request.changes {
            Some(_) => &self.comparing,
            None => &self.in_flight,
        };
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            return send(
                &self.sender,
                &request.request_id,
                Answer::Failed(Code::Busy),
            );
        };
        let store = self.store.clone();
        let sender = self.sender.clone();
        tokio::spawn(async move {
            let ReadRequest {
                request_id,
                pane_id,
                picture,
                browse,
                tree,
                html_assets,
                changes,
                at,
            } = request;
            let budget = sender.context().budget;
            let answer = match store.viewer_source(&PaneId::from(pane_id)) {
                None => Answer::Failed(Code::UnknownPane),
                Some(ref source)
                    if at.range_bytes.is_some()
                        && !matches!(source, ViewerSource::File { more, .. } if more.is_empty()) =>
                {
                    Answer::Failed(Code::Invalid)
                }
                Some(source) if changes.is_some() => {
                    let request = changes.expect("changes read");
                    match source {
                        ViewerSource::File { path, more } if more.is_empty() => {
                            git::in_time(permit, move || {
                                changes::read(&path, browse.as_ref(), &request, &at, &budget)
                            })
                            .await
                            .unwrap_or_else(|error| Answer::Failed(error.into()))
                        }
                        _ => Answer::Failed(Code::Invalid),
                    }
                }
                Some(source) if browse.is_some() => {
                    let request = browse.expect("folder request");
                    match source {
                        ViewerSource::File { path, more }
                            if more.is_empty()
                                && picture == 0
                                && (!at.media || at.range_bytes.is_some())
                                && html_assets.is_none() =>
                        {
                            tokio::task::spawn_blocking(move || match tree {
                                true => tree::read(&path, &request, &at, &budget),
                                false => folders::read(&path, &request, &at, &budget),
                            })
                            .await
                            .unwrap_or(Answer::Failed(Code::Unreadable))
                        }
                        _ => Answer::Failed(Code::Invalid),
                    }
                }
                Some(source) if html_assets.is_some() => {
                    let request = html_assets.expect("HTML resource read");
                    if picture != 0
                        || at.media
                        || !matches!(source,ViewerSource::File { ref path, ref more } if path==&request.document && more.is_empty())
                    {
                        Answer::Failed(Code::Invalid)
                    } else {
                        tokio::task::spawn_blocking(move || assets::read(&at, &request, &budget))
                            .await
                            .unwrap_or(Answer::Failed(Code::Unreadable))
                    }
                }
                Some(source @ ViewerSource::Text { diff: Some(_), .. }) if picture == 0 => {
                    git::in_time(permit, move || {
                        let (version, bytes, _lease) = match whole_document(&source, &budget) {
                            Ok(doc) => doc,
                            Err(code) => return Answer::Failed(code),
                        };
                        chunk(&at, bytes.len() as u64, version, &budget, |offset, len| {
                            let start = usize::try_from(offset).map_err(|_| Code::Invalid)?;
                            let len = usize::try_from(len).map_err(|_| Code::Invalid)?;
                            Ok(bytes[start..start + len].to_vec())
                        })
                    })
                    .await
                    .unwrap_or_else(|error| Answer::Failed(error.into()))
                }
                Some(ViewerSource::Text { text, .. }) if picture == 0 => {
                    read_text(&at, &text, &budget)
                }
                Some(source) => match source.files().nth(picture).map(str::to_owned) {
                    None => Answer::Failed(Code::Invalid),
                    Some(path) => {
                        tokio::task::spawn_blocking(move || read_file(&at, &path, &budget))
                            .await
                            .unwrap_or(Answer::Failed(Code::Unreadable))
                    }
                },
            };
            // The permit ends here, or with Git, which can take longer.
            send(&sender, &request_id, answer);
        });
    }
}

impl Reads {
    /// Answer `viewer.write` off the message loop, one after the other.
    pub(super) fn write(&self, value: &Value) {
        match write::WriteRequest::parse(value) {
            Ok(request) => {
                let (id, pane) = (request.request_id.clone(), request.pane_id.clone());
                self.change(id, pane, move |source| request.answer(source));
            }
            Err(id) => send(&self.sender, &id, Answer::Failed(Code::Invalid)),
        }
    }

    /// Answer `viewer.files`, in one line with the saves: a file is not moved
    /// while it is written.
    pub(super) fn arrange(&self, value: &Value) {
        match arrange::Request::parse(value) {
            Ok(request) => {
                let (id, pane) = (request.request_id.clone(), request.pane_id.clone());
                self.change(id, pane, move |source| request.answer(source));
            }
            Err(id) => send(&self.sender, &id, Answer::Failed(Code::Invalid)),
        }
    }

    /// Carry out a change of the user's files for a pane, after those before it.
    fn change(
        &self,
        request_id: String,
        pane_id: String,
        work: impl FnOnce(&ViewerSource) -> Answer + Send + 'static,
    ) {
        let Ok(permit) = self.writes.clone().try_acquire_owned() else {
            return send(&self.sender, &request_id, Answer::Failed(Code::Busy));
        };
        let source = self.store.viewer_source(&PaneId::from(pane_id));
        let (sender, writing) = (self.sender.clone(), self.writing.clone());
        tokio::spawn(async move {
            let _turn = writing.acquire_owned().await;
            let answer = match source {
                None => Answer::Failed(Code::UnknownPane),
                Some(source) => tokio::task::spawn_blocking(move || work(&source))
                    .await
                    .unwrap_or(Answer::Failed(Code::Unreadable)),
            };
            send(&sender, &request_id, answer);
            drop(permit);
        });
    }

    /// Answer `viewer.anchor`: the anchors of the pane's annotations in the
    /// version of its document read now, in the order of the pane's list.
    pub(super) fn anchor(&self, value: &Value) {
        let request = match WholeRequest::parse(value, false) {
            Ok(request) => request,
            Err(request_id) => {
                return send(&self.sender, &request_id, Answer::Failed(Code::Invalid))
            }
        };
        self.whole(request);
    }

    /// Answer `viewer.review`: the pane's review, anchored in the version of
    /// its document read now.
    pub(super) fn review(&self, value: &Value) {
        let request = match WholeRequest::parse(value, true) {
            Ok(request) => request,
            Err(request_id) => {
                return send(&self.sender, &request_id, Answer::Failed(Code::Invalid))
            }
        };
        self.whole(request);
    }

    fn whole(&self, request: WholeRequest) {
        // The record as the connection's earlier operations left it.
        let Some(record) = self.store.viewer(&PaneId::from(request.pane_id.as_str())) else {
            return send(
                &self.sender,
                &request.request_id,
                Answer::Failed(Code::UnknownPane),
            );
        };
        let Ok(permit) = self.in_flight.clone().try_acquire_owned() else {
            return send(
                &self.sender,
                &request.request_id,
                Answer::Failed(Code::Busy),
            );
        };
        let sender = self.sender.clone();
        tokio::spawn(async move {
            let budget = sender.context().budget;
            let request_id = request.request_id.clone();
            let is_comparison = record.source.comparison().is_some();
            let work = move || answer_whole(&request, &record, &budget);
            let answer = if is_comparison {
                let answer = git::in_time(permit, work).await;
                answer.unwrap_or_else(|error| Answer::Failed(error.into()))
            } else {
                let answer = tokio::task::spawn_blocking(work).await;
                answer.unwrap_or(Answer::Failed(Code::Unreadable))
            };
            // The permit ends here, or with Git, which can take longer.
            send(&sender, &request_id, answer);
        });
    }
}

/// A `viewer.anchor` or `viewer.review`.
#[derive(Debug)]
struct WholeRequest {
    request_id: String,
    pane_id: String,
    /// What the review is asked for with; none for anchors.
    review: Option<ReviewAsked>,
}

#[derive(Debug)]
struct ReviewAsked {
    verdict: Option<Verdict>,
    changed_during_wait: bool,
    passages: Vec<RenderedPassage>,
}

impl WholeRequest {
    /// The request, or the `requestId` to answer `invalid` with.
    fn parse(value: &Value, review: bool) -> Result<Self, String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Incoming {
            request_id: String,
            pane_id: String,
            #[serde(default)]
            verdict: Option<Verdict>,
            #[serde(default)]
            changed_during_wait: bool,
            #[serde(default)]
            passages: Vec<RenderedPassage>,
        }
        let echo = value["requestId"]
            .as_str()
            .filter(|id| id.len() <= MAX_REQUEST_ID)
            .unwrap_or_default()
            .to_owned();
        let Ok(incoming) = Incoming::deserialize(value) else {
            return Err(echo);
        };
        let valid = incoming.request_id.len() <= MAX_REQUEST_ID
            && incoming.passages.len() <= RENDERED_PASSAGE_LIMIT
            && incoming.passages.iter().all(RenderedPassage::is_valid)
            && (review
                || (incoming.verdict.is_none()
                    && !incoming.changed_during_wait
                    && incoming.passages.is_empty()));
        if !valid {
            return Err(echo);
        }
        Ok(Self {
            request_id: incoming.request_id,
            pane_id: incoming.pane_id,
            review: review.then_some(ReviewAsked {
                verdict: incoming.verdict,
                changed_during_wait: incoming.changed_during_wait,
                passages: incoming.passages,
            }),
        })
    }
}

/// The anchors or the review of `record`'s pane. Blocking: it reads a file
/// and anchors in it.
fn answer_whole(request: &WholeRequest, record: &ViewerState, budget: &ConnectionBudget) -> Answer {
    let (version, bytes, _scratch) = match whole_document(&record.source, budget) {
        Ok(read) => read,
        Err(code) => return Answer::Failed(code),
    };
    let text = viewer_source_text(&bytes);
    drop(bytes);
    let patch = splitty_core::mux::diff::Patch::for_annotations(&text, &record.annotations);
    let passages = splitty_core::mux::diff::passages(&text, &record.annotations, patch.as_ref());
    match &request.review {
        None => Answer::Anchored {
            pane_id: request.pane_id.clone(),
            version,
            anchors: anchors_in_list_order(&record.annotations, &passages),
        },
        Some(asked) => {
            let review = build_review(
                &record.source,
                &request.pane_id,
                &record.annotations,
                &passages,
                ReviewRequest {
                    patch: patch.as_ref(),
                    verdict: asked.verdict,
                    changed_during_wait: asked.changed_during_wait,
                    passages: &asked.passages,
                },
            );
            Answer::Reviewed {
                pane_id: request.pane_id.clone(),
                version,
                review,
            }
        }
    }
}

/// A document whole, with its version, read as `viewer.read` reads it, and
/// the connection's budget it holds.
fn whole_document(
    source: &ViewerSource,
    budget: &ConnectionBudget,
) -> Result<(String, Vec<u8>, Lease), Code> {
    // The bytes, their text and the answer at once.
    let reserve = |len: u64| {
        usize::try_from(len)
            .ok()
            .and_then(|len| len.checked_mul(3))
            .and_then(|bytes| budget.reserve(bytes, false).ok())
            .ok_or(Code::Busy)
    };
    match source {
        ViewerSource::Text {
            diff: Some(diff), ..
        } => {
            if !diff.is_valid() {
                return Err(Code::Invalid);
            }
            let lease = reserve(MAX_FILE_BYTES)?;
            let bytes = git::compare(diff)?;
            let version = format!("d-{}", hex::encode(Sha256::digest(&bytes)));
            Ok((version, bytes, lease))
        }
        ViewerSource::Text { text, .. } => {
            if text.len() > VIEWER_TEXT_LIMIT {
                return Err(Code::TooLarge);
            }
            let size = u64::try_from(text.len()).map_err(|_| Code::TooLarge)?;
            let lease = reserve(size)?;
            Ok((text_version(text), text.as_bytes().to_vec(), lease))
        }
        ViewerSource::File { path, .. } => {
            if !viewer_path_is_valid(path) {
                return Err(Code::Unreadable);
            }
            let (file, metadata) = match files::open_regular(Path::new(path)) {
                Ok(opened) => opened,
                Err(OpenError::Missing) => return Err(Code::NotFound),
                Err(OpenError::Unreadable) => return Err(Code::Unreadable),
                Err(OpenError::NotAFile) => return Err(Code::NotAFile),
            };
            if metadata.len() > MAX_FILE_BYTES {
                return Err(Code::TooLarge);
            }
            let version = file_version(&metadata);
            let lease = reserve(metadata.len())?;
            let bytes =
                files::read_at(&file, 0, metadata.len()).map_err(|error| match error.kind() {
                    io::ErrorKind::UnexpectedEof => Code::Changed,
                    _ => Code::Unreadable,
                })?;
            match file.metadata() {
                Ok(after) if file_version(&after) == version => Ok((version, bytes, lease)),
                Ok(_) => Err(Code::Changed),
                Err(_) => Err(Code::Unreadable),
            }
        }
    }
}

/// Queue `answer`; a connection without room for it is closed by the sender.
fn send(sender: &ClientSender, request_id: &str, answer: Answer) {
    let wire = match &answer {
        Answer::Chunk {
            offset,
            size,
            version,
            data,
            eof,
            ..
        } => Wire::Chunk {
            request_id,
            offset: *offset,
            size: *size,
            version,
            data,
            eof: *eof,
        },
        Answer::Unchanged { version } => Wire::Unchanged {
            request_id,
            version,
        },
        Answer::Written { version } => Wire::Written {
            request_id,
            version,
        },
        Answer::Arranged(outcome) => Wire::Arranged {
            request_id,
            outcome,
        },
        Answer::Anchored {
            pane_id,
            version,
            anchors,
        } => Wire::Anchored {
            request_id,
            pane_id,
            version,
            anchors,
        },
        Answer::Reviewed {
            pane_id,
            version,
            review,
        } => Wire::Reviewed {
            request_id,
            pane_id,
            version,
            text: &review.text,
            count: review.count,
            entries: &review.entries,
        },
        Answer::Failed(code) => Wire::Failed {
            request_id,
            code: *code,
            error: code.message(),
        },
    };
    if let Err(error) = sender.try_send_json(&wire) {
        tracing::debug!(%error, "a viewer answer was not queued");
    }
}

/// One chunk of the file at `path`, opened anew without waiting on a FIFO or
/// a device. Blocking: call it off the runtime's workers.
fn read_file(at: &Position, path: &str, budget: &ConnectionBudget) -> Answer {
    // `open_viewer` admits no other path; checked again for records that
    // did not pass it.
    if !viewer_path_is_valid(path) {
        return Answer::Failed(Code::Unreadable);
    }
    let (file, metadata) = match files::open_regular(Path::new(path)) {
        Ok(opened) => opened,
        Err(OpenError::Missing) => return Answer::Failed(Code::NotFound),
        Err(OpenError::Unreadable) => return Answer::Failed(Code::Unreadable),
        Err(OpenError::NotAFile) => return Answer::Failed(Code::NotAFile),
    };
    let recording = at.media && splitty_core::mux::viewer_media_type(path).is_some();
    let limit = match (at.range_bytes, recording) {
        (Some(_), true) => splitty_core::protocol::folders::MAX_STREAM_BYTES,
        (Some(_), false) if at.media => return Answer::Failed(Code::Invalid),
        (Some(_), false) => splitty_core::protocol::upload::MAX_FILE_BYTES,
        (None, true) => splitty_core::mux::VIEWER_MEDIA_LIMIT as u64,
        (None, false) => MAX_FILE_BYTES,
    };
    if metadata.len() > limit {
        return Answer::Failed(Code::TooLarge);
    }
    let version = file_version(&metadata);
    let expected = version.clone();
    chunk(at, metadata.len(), version, budget, |offset, len| {
        let bytes = files::read_at(&file, offset, len).map_err(|error| match error.kind() {
            io::ErrorKind::UnexpectedEof => Code::Changed,
            _ => Code::Unreadable,
        })?;
        // A write during the read shows in the opened file's metadata.
        match file.metadata() {
            Ok(after) if file_version(&after) == expected => Ok(bytes),
            Ok(_) => Err(Code::Changed),
            Err(_) => Err(Code::Unreadable),
        }
    })
}

/// One chunk of a `text` document from the pane record.
fn read_text(at: &Position, text: &str, budget: &ConnectionBudget) -> Answer {
    if text.len() > VIEWER_TEXT_LIMIT {
        return Answer::Failed(Code::TooLarge);
    }
    let Ok(size) = u64::try_from(text.len()) else {
        return Answer::Failed(Code::TooLarge);
    };
    let version = text_version(text);
    chunk(at, size, version, budget, |offset, len| {
        let start = usize::try_from(offset).map_err(|_| Code::Invalid)?;
        let len = usize::try_from(len).map_err(|_| Code::Invalid)?;
        start
            .checked_add(len)
            .and_then(|end| text.as_bytes().get(start..end))
            .map(<[u8]>::to_vec)
            .ok_or(Code::Invalid)
    })
}

/// `t-<size>-<16 hex of its SHA-256>` of a text document.
fn text_version(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    format!("t-{}-{}", text.len(), hex::encode(&digest[..8]))
}

/// The answer to a read of a document of `size` bytes at `version`, with
/// `read` giving `len` bytes at an offset.
fn chunk(
    at: &Position,
    size: u64,
    version: String,
    budget: &ConnectionBudget,
    read: impl FnOnce(u64, u64) -> Result<Vec<u8>, Code>,
) -> Answer {
    if at.offset == 0 && at.if_version.as_deref() == Some(version.as_str()) {
        return Answer::Unchanged { version };
    }
    if at
        .version
        .as_ref()
        .is_some_and(|expected| expected != &version)
    {
        return Answer::Failed(Code::Changed);
    }
    let Some(left) = size.checked_sub(at.offset) else {
        return Answer::Failed(Code::Invalid);
    };
    let len = left.min(at.range_bytes.unwrap_or(CHUNK_BYTES));
    // Reserve the raw read and its Base64 before either is allocated; a
    // connection whose output is full is answered `busy`.
    let scratch = usize::try_from(len).ok().and_then(|length| {
        length
            .div_ceil(3)
            .checked_mul(4)
            .and_then(|encoded| length.checked_add(encoded))
    });
    let Some(scratch) = scratch.and_then(|bytes| budget.reserve(bytes, false).ok()) else {
        return Answer::Failed(Code::Busy);
    };
    match read(at.offset, len) {
        Ok(bytes) => Answer::Chunk {
            offset: at.offset,
            size,
            version,
            data: base64::engine::general_purpose::STANDARD.encode(&bytes),
            eof: len == left,
            _scratch: scratch,
        },
        Err(code) => Answer::Failed(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client_session::Message;
    use serde_json::json;
    use splitty_core::ids::ScreenId;
    use splitty_core::mux::{Op, VIEWER_WRITE_LIMIT};
    use splitty_transport::queue::Receiver;
    use std::fs;
    use std::time::Duration;

    /// Screen `s1` with the terminal `p1` and a viewer pane per document.
    fn store_showing(documents: &[(&str, Value)]) -> Arc<Store> {
        let store = Store::new();
        store
            .dispatch(Op::CreateScreen {
                name: None,
                screen_id: Some(ScreenId::from("s1")),
                new_pane_id: Some(PaneId::from("p1")),
                shell_profile_id: None,
            })
            .expect("screen");
        for (pane, source) in documents {
            let op = serde_json::from_value(json!({
                "type": "open_viewer", "paneId": "p1", "placement": "tab",
                "newPaneId": pane, "source": source,
            }))
            .expect("wire op");
            store
                .dispatch_screen(&ScreenId::from("s1"), op)
                .expect("viewer");
        }
        Arc::new(store)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn diff_reads_are_versioned_private_and_ignore_git_commands() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .current_dir(root)
                .env_clear()
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "{args:?}");
        };
        git(&["init", "-q"]);
        let file = root.join("example");
        std::fs::write(&file, "base\n").unwrap();
        git(&["add", "example"]);
        git(&[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "base",
        ]);
        std::fs::write(&file, "index\n").unwrap();
        git(&["add", "example"]);
        let index = std::fs::read(root.join(".git/index")).unwrap();
        // Pure timestamp changes must not refresh the original index. A
        // checkout ignoring executable bits (e.g. a Windows volume under
        // WSL) must not report mode-only changes either.
        let (clean, mut replies) = reads(store_showing(&[(
            "work",
            json!({"kind":"diff","directory":root}),
        )]));
        let poll = || clean.read(&json!({"requestId":"c","paneId":"work","offset":0}));
        std::fs::File::open(&file)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(60))
            .unwrap();
        poll();
        assert_eq!(decoded(&answer(&mut replies).await), b"");
        assert_eq!(std::fs::read(root.join(".git/index")).unwrap(), index);
        use std::os::unix::fs::PermissionsExt;
        git(&["config", "core.filemode", "false"]);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(root.join(".git/info/exclude"), "private-file\n").unwrap();
        std::fs::write(root.join("private-file"), "excluded").unwrap();
        poll();
        assert_eq!(decoded(&answer(&mut replies).await), b"");
        git(&["config", "core.filemode", "true"]);
        poll();
        assert!(String::from_utf8(decoded(&answer(&mut replies).await))
            .unwrap()
            .contains("new mode 100755"));
        git(&["config", "core.filemode", "false"]);
        assert_eq!(std::fs::read(root.join(".git/index")).unwrap(), index);
        std::fs::write(&file, "working\n").unwrap();
        std::fs::write(
            root.join(".gitattributes"),
            "example filter=custom diff=custom\n",
        )
        .unwrap();
        std::fs::write(root.join("another"), "private content").unwrap();
        for setting in [
            "filter.custom.clean",
            "diff.custom.command",
            "diff.custom.textconv",
            "core.fsmonitor",
            "diff.external",
        ] {
            git(&["config", setting, "touch unexpected"]);
        }
        let store = store_showing(&[
            ("work", json!({"kind":"diff","directory":root})),
            (
                "index",
                json!({"kind":"diff","directory":root,"staged":true}),
            ),
            (
                "base",
                json!({"kind":"diff","directory":root,"base":"HEAD"}),
            ),
            (
                "bad",
                json!({"kind":"diff","directory":root,"base":"no-such-ref"}),
            ),
            (
                "branch",
                json!({"kind":"diff","directory":root,"branch":true}),
            ),
        ]);
        let (reads, mut rx) = reads(store);
        let ask = |pane: &str| reads.read(&json!({"requestId":"r","paneId":pane,"offset":0}));
        for (pane, old, new) in [
            ("index", "base", "index"),
            ("work", "index", "working"),
            ("base", "base", "working"),
        ] {
            ask(pane);
            let result = answer(&mut rx).await;
            assert_eq!(result["type"], "viewer.chunk", "{result}");
            let text = String::from_utf8(decoded(&result)).unwrap();
            assert!(text.contains(&format!("-{old}\n+{new}")), "{text}");
            assert_eq!(text.contains("Untracked: another"), pane != "index");
            assert!(!text.contains("private content"));
        }
        ask("bad");
        assert_eq!(answer(&mut rx).await["code"], "revision");
        // A new file comes with its content where a branch is compared.
        ask("branch");
        let text = String::from_utf8(decoded(&answer(&mut rx).await)).unwrap();
        for words in ["-base\n+working", "+++ b/another", "+private content"] {
            assert!(text.contains(words), "{text}");
        }
        // The changes of a file and of a folder take the same care.
        let (changes, mut answers) = super::tests::reads(store_showing(&[("d", self::file(root))]));
        for (name, words) in [
            (json!("example"), "-base\\n+working"),
            (Value::Null, "another"),
        ] {
            let mut browse = json!({"directory": root});
            if name.is_string() {
                browse["name"] = name;
            }
            changes.read(
                &json!({"requestId":"r","paneId":"d","offset":0,"changes":{},"browse":browse}),
            );
            let text = String::from_utf8(decoded(&answer(&mut answers).await)).unwrap();
            assert!(text.contains(words), "{text}");
        }
        assert!(!root.join("unexpected").exists());
        assert_eq!(std::fs::read(root.join(".git/index")).unwrap(), index);
        std::fs::write(&file, "x".repeat(1_100_000)).unwrap();
        ask("work");
        let first = answer(&mut rx).await;
        assert_eq!(first["eof"], false);
        std::fs::write(&file, "new\n").unwrap();
        reads.read(&json!({"requestId":"r","paneId":"work","offset":CHUNK_BYTES,"version":first["version"]}));
        assert_eq!(answer(&mut rx).await["code"], "changed");
        // Both sides below the big-file threshold can still produce a large patch.
        std::fs::write(&file, "y".repeat(1_100_000)).unwrap();
        git(&[
            "-c",
            "filter.custom.clean=",
            "-c",
            "core.fsmonitor=false",
            "add",
            "example",
        ]);
        std::fs::write(&file, "z".repeat(1_100_000)).unwrap();
        ask("work");
        let text = String::from_utf8(decoded(&answer(&mut rx).await)).unwrap();
        for words in [
            "diff --git a/example b/example\n",
            "\nNot shown: this file has more than 2 MiB of changes\n",
            "\nUntracked: another\n",
        ] {
            assert!(text.contains(words), "one file hides no other: {text}");
        }
        assert!(!root.join("unexpected").exists());
    }

    /// viewer-panes, Changes Since The Last Commit (Since the branch began) and
    /// Comparisons From A Branch (Everything is committed), over the wire.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_work_of_a_branch_is_read_although_it_is_committed() {
        use splitty_core::mux::diff::Heading;
        use splitty_core::protocol::changes::{FileChange, FolderChanges, Status};
        let repo = crate::git::testing::Repo::new();
        repo.git(&["checkout", "-q", "-b", "fix"]);
        repo.commit("src/work", "work\n");
        repo.commit("base", "edited\n");
        let of = |branch: bool| json!({"kind":"diff","directory":repo.root,"branch":branch});
        let store = store_showing(&[
            ("d", file(&repo.root)),
            ("f", file(&repo.root.join("base"))),
            ("plain", of(false)),
            ("branch", of(true)),
            (
                "gone",
                json!({"kind":"diff","directory":repo.root,"branch":true,"base":"gone"}),
            ),
        ]);
        let (reads, mut rx) = reads(store);
        macro_rules! answer_to {
            ($pane:expr, $more:tt) => {{
                let mut request = json!({"requestId":"r","paneId":$pane,"offset":0});
                let more = json!($more);
                request.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
                reads.read(&request);
                answer(&mut rx).await
            }};
        }
        assert_eq!(decoded(&answer_to!("plain", {})), b"");
        let text = String::from_utf8(decoded(&answer_to!("branch", {}))).unwrap();
        let (heading, is_all) = Heading::read(&text);
        let since = heading.standing.since.expect("the start of the branch");
        assert_eq!(
            (since.name.as_str(), since.ahead, is_all),
            ("main", 2, false)
        );
        assert!(text.contains("+++ b/src/work"), "{text}");
        assert_eq!(answer_to!("gone", {})["code"], "revision");

        let folder = json!({"directory": repo.root});
        let list = |answer: &Value| -> FolderChanges {
            serde_json::from_slice(&decoded(answer)).expect("a list")
        };
        let last = list(&answer_to!("d", {"browse": folder, "changes": {}}));
        assert!(last.entries.is_empty());
        assert_eq!(last.standing.branch.as_deref(), Some("fix"));
        let since = json!({"since": {}});
        let marks = list(&answer_to!("d", {"browse": folder, "changes": since}));
        assert_eq!(marks.entries.len(), 2);
        assert_eq!(marks.standing.since.expect("the start").name, "main");

        let first = answer_to!("f", {"changes": since});
        let change: FileChange = serde_json::from_slice(&decoded(&first)).unwrap();
        assert_eq!(change.status, Status::Modified);
        let version = &first["version"];
        let again = answer_to!("f", {"changes": since, "ifVersion": version});
        assert_eq!(again["type"], "viewer.unchanged", "{again}");
        let other = json!({"since": {"base": "main"}});
        let other = answer_to!("f", {"changes": other, "ifVersion": version});
        assert_eq!(other["type"], "viewer.chunk", "another question");
        for base in ["--exec=x", "a\u{202e}b"] {
            let wrong = json!({"since": {"base": base}});
            assert_eq!(answer_to!("f", {"changes": wrong})["code"], "invalid");
        }
        let stale = json!({"since": {}, "documentVersion": "f-1-1-1"});
        assert_eq!(answer_to!("f", {"changes": stale})["code"], "changed");
    }

    /// viewer-panes, Changes Since The Last Commit.
    #[cfg(unix)]
    #[tokio::test]
    async fn changes_since_the_last_commit_cover_a_file_and_its_folder() {
        use splitty_core::protocol::changes::{FileChange, FolderChanges, Status};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("repo");
        std::fs::create_dir_all(root.join("src/deep")).unwrap();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .current_dir(&root)
                .env_clear()
                .env("PATH", "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args([
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                ])
                .args(args)
                .output()
                .unwrap()
        };
        let done = |args: &[&str]| assert!(git(args).status.success(), "{args:?}");
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        done(&["init", "-q", "-b", "main"]);
        write("src/a [1].rs", "one\ntwo\nthree\n");
        write("src/deep/gone", "last\n");
        write("kept", "kept\n");
        write("both", "base\n");
        write("huge", &"x".repeat(1_100_000));
        write(".gitignore", "ignored\n");
        done(&["add", "."]);
        done(&["commit", "-qm", "base"]);

        let store = store_showing(&[
            ("d", file(&root)),
            ("f", file(&root.join("src/a [1].rs"))),
            ("out", file(dir.path())),
        ]);
        std::fs::create_dir(root.join("src/.git")).unwrap();
        let (reads, mut rx) = reads(store);
        let folder = |below: &str| json!({"directory": root.join(below)});
        let child = |below: &str, name: &str| json!({"directory": root.join(below), "name": name});
        let ask = |pane: &str, browse: Option<Value>, changes: Value| {
            let mut request = json!({"requestId":"g","paneId":pane,"offset":0,"changes":changes});
            if let Some(browse) = browse {
                request["browse"] = browse;
            }
            request
        };
        macro_rules! answer_to {
            ($request:expr) => {{
                reads.read(&$request);
                answer(&mut rx).await
            }};
        }
        macro_rules! file_change {
            ($request:expr) => {{
                let answer = answer_to!($request);
                assert_eq!(answer["type"], "viewer.chunk", "{answer}");
                serde_json::from_slice::<FileChange>(&decoded(&answer)).unwrap()
            }};
        }
        macro_rules! listed {
            ($below:expr) => {{
                let answer = answer_to!(ask("d", Some(folder($below)), json!({})));
                let list: FolderChanges = serde_json::from_slice(&decoded(&answer)).unwrap();
                assert!(list.valid_for(root.join($below).to_str().unwrap()));
                assert!(!list.incomplete);
                (list.entries.into_iter())
                    .map(|entry| (entry.path, entry.status))
                    .collect::<Vec<_>>()
            }};
        }
        assert!(listed!("").is_empty());
        let clean = file_change!(ask("f", None, json!({})));
        assert_eq!((clean.status, clean.patch), (Status::Unchanged, None));

        // Staged and unstaged edits are one comparison with the commit. A
        // name with a pattern in it selects that file alone.
        write("src/a [1].rs", "one\nTWO\nthree\n");
        done(&["add", "."]);
        write("src/a [1].rs", "one\nTWO\nthree\nfour\n");
        write("src/a 1.rs", "new\n");
        std::fs::remove_dir_all(root.join("src/deep")).unwrap();
        write("ignored", "x");
        write("private\nname", "x");
        std::fs::remove_file(root.join("private\nname")).unwrap();
        write("staged", "x");
        done(&["add", "staged"]);
        done(&["rm", "-q", "--cached", "kept"]);
        let index = std::fs::read(root.join(".git/index")).unwrap();
        assert_eq!(
            listed!(""),
            [
                ("kept".to_owned(), Status::New),
                ("src/a 1.rs".to_owned(), Status::New),
                ("src/a [1].rs".to_owned(), Status::Modified),
                ("src/deep/gone".to_owned(), Status::Deleted),
                ("staged".to_owned(), Status::New),
            ]
        );
        assert_eq!(
            listed!("src"),
            [
                ("a 1.rs".to_owned(), Status::New),
                ("a [1].rs".to_owned(), Status::Modified),
                ("deep/gone".to_owned(), Status::Deleted),
            ]
        );
        let changed = file_change!(ask("f", None, json!({})));
        assert_eq!(changed.status, Status::Modified);
        let patch = changed.patch.unwrap();
        assert!(patch.contains("-two\n+TWO\n three\n+four\n"), "{patch}");
        assert_eq!(patch.matches("diff --git").count(), 1);
        for (browse, status, words) in [
            (child("src", "a [1].rs"), Status::Modified, Some("+four")),
            (child("src/deep", "gone"), Status::Deleted, Some("-last")),
            (child("src", "a 1.rs"), Status::New, None),
            (child("", "staged"), Status::New, None),
            (child("", "kept"), Status::New, None),
            (child("", "ignored"), Status::Unchanged, None),
        ] {
            let found = file_change!(ask("d", Some(browse.clone()), json!({})));
            assert_eq!(found.status, status, "{browse}");
            assert_eq!(found.patch.is_some(), words.is_some(), "{browse}");
            assert!(words.is_none_or(|words| found.patch.unwrap().contains(words)));
        }

        // A repeated question is answered from what decides the result. The
        // working tree, the index and a commit all change it.
        let known = |answer: &Value| {
            let mut request = ask("f", None, json!({}));
            request["ifVersion"] = answer["version"].clone();
            request
        };
        let mut last = answer_to!(ask("f", None, json!({})));
        assert!(last["version"].as_str().unwrap().starts_with("g-"));
        assert_eq!(answer_to!(known(&last))["type"], "viewer.unchanged");
        assert_eq!(std::fs::read(root.join(".git/index")).unwrap(), index);
        done(&["commit", "-qam", "next"]);
        last = answer_to!(known(&last));
        let committed: FileChange = serde_json::from_slice(&decoded(&last)).unwrap();
        assert_eq!(committed.status, Status::Unchanged);
        write("src/a [1].rs", "other\n");
        assert_eq!(answer_to!(known(&last))["type"], "viewer.chunk");

        // The answer is about the version shown, or none.
        let shown = answer_to!(json!({"requestId":"r","paneId":"f","offset":0}));
        let at_version = json!({"documentVersion": shown["version"]});
        assert!(file_change!(ask("f", None, at_version.clone()))
            .patch
            .is_some());
        write("src/a [1].rs", "and another\n");
        assert_eq!(answer_to!(ask("f", None, at_version))["code"], "changed");

        // What Git would print beyond the limit is named without its patch.
        write("huge", &"y".repeat(1_100_000));
        let huge = file_change!(ask("d", Some(child("", "huge")), json!({})));
        assert_eq!((huge.status, huge.patch), (Status::Modified, None));
        write("huge", &"x".repeat(1_100_000));

        // A merge with conflicts.
        write("src/a [1].rs", "main\n");
        done(&["commit", "-qam", "main"]);
        done(&["checkout", "-qb", "side", "HEAD~1"]);
        write("both", "side\n");
        done(&["commit", "-qam", "side"]);
        done(&["checkout", "-q", "main"]);
        write("both", "main\n");
        done(&["commit", "-qam", "both"]);
        assert!(!git(&["merge", "side"]).status.success());
        assert!(listed!("").contains(&("both".to_owned(), Status::Conflicted)));
        let conflict = file_change!(ask("d", Some(child("", "both")), json!({})));
        assert_eq!(conflict.status, Status::Conflicted);
        assert!(conflict.patch.unwrap().contains("+<<<<<<<"));
        // Still unresolved, though the working tree is as committed.
        done(&["checkout", "-q", "--ours", "both"]);
        let ours = file_change!(ask("d", Some(child("", "both")), json!({})));
        assert_eq!((ours.status, ours.patch), (Status::Conflicted, None));
        done(&["add", "both"]);
        done(&["commit", "-qm", "merged"]);

        // Only the executable bit.
        let last = answer_to!(ask("f", None, json!({})));
        use std::os::unix::fs::PermissionsExt;
        let script = root.join("src/a [1].rs");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mode = file_change!(known(&last));
        assert_eq!(mode.status, Status::Modified);
        assert!(mode.patch.unwrap().contains("new mode 100755"));
        done(&["commit", "-qam", "mode"]);

        // Taken out of the index and ignored, the file itself is still there.
        write("tree", "a file\n");
        std::fs::remove_file(root.join("tree")).unwrap();
        std::fs::create_dir(root.join("tree")).unwrap();
        write("tree/nested", "nested\n");
        write("local", "local\n");
        done(&["add", "."]);
        done(&["commit", "-qm", "local"]);
        done(&["rm", "-q", "--cached", "local"]);
        write(".gitignore", "ignored\nlocal\n");
        done(&["commit", "-qm", "ignore", ".gitignore"]);
        // A folder that a file has replaced.
        std::fs::remove_dir_all(root.join("tree")).unwrap();
        write("tree", "now a file\n");
        assert_eq!(
            listed!(""),
            [
                ("tree".to_owned(), Status::New),
                ("tree/nested".to_owned(), Status::Deleted),
            ]
        );
        let local = file_change!(ask("d", Some(child("", "local")), json!({})));
        assert_eq!(local.status, Status::Unchanged);
        let nested = file_change!(ask("d", Some(child("tree", "nested")), json!({})));
        assert_eq!(nested.status, Status::Deleted);
        assert!(nested.patch.unwrap().contains("-nested"));

        for (request, code) in [
            (ask("d", Some(child("", "nothing")), json!({})), "not_found"),
            (
                ask("f", Some(child("src", "a 1.rs")), json!({})),
                "not_a_file",
            ),
            (ask("d", None, json!({})), "not_a_file"),
            (
                ask("d", Some(folder("")), json!({"documentVersion": "f-1"})),
                "invalid",
            ),
            (ask("d", Some(folder("")), json!({"other": 1})), "invalid"),
            (
                ask("out", Some(json!({"directory": dir.path()})), json!({})),
                "not_a_repository",
            ),
        ] {
            assert_eq!(answer_to!(request.clone())["code"], code, "{request}");
        }
        for (field, value) in [
            ("media", json!(true)),
            ("rangeBytes", json!(0)),
            ("picture", json!(1)),
        ] {
            let mut request = ask("f", None, json!({}));
            request[field] = value;
            assert_eq!(answer_to!(request)["code"], "invalid", "{field}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn html_assets_are_separate_and_confined_to_the_record_and_grant() {
        use std::{fs, os::unix::fs::symlink};
        let temp = tempfile::tempdir().unwrap();
        let top = temp.path().canonicalize().unwrap();
        let root = top.join("report");
        let folder = root.join("pages");
        fs::create_dir_all(&folder).unwrap();
        let document = folder.join("a.html");
        fs::write(&document, "<img src='../a.png'>").unwrap();
        let png = b"\x89PNG\r\n\x1a\n";
        fs::write(root.join("a.png"), png).unwrap();
        fs::write(root.join("b.png"), "<svg>").unwrap();
        fs::write(top.join("secret.png"), png).unwrap();
        symlink(&top, folder.join("escape")).unwrap();
        symlink(top.join("secret.png"), folder.join("link.png")).unwrap();
        fs::File::create(folder.join("large.png"))
            .unwrap()
            .set_len(3 * 1024 * 1024)
            .unwrap();
        let (reads, mut rx) = reads(store_showing(&[("report", file(&document))]));
        fs::write(root.join("lib.js"), "run()").unwrap();
        fs::write(root.join("main.css"), "p{}").unwrap();
        fs::write(root.join("face.woff2"), b"wOF2face").unwrap();
        fs::write(root.join("invalid.ttf"), b"plain").unwrap();
        fs::write(root.join("invalid.js"), [0xff]).unwrap();
        fs::write(top.join("secret.js"), "secret").unwrap();
        symlink(top.join("secret.js"), root.join("link.js")).unwrap();
        let version = file_version(&fs::metadata(&document).unwrap());
        let mut read = json!({"requestId":"r","paneId":"report","offset":0,"htmlAssets":{
            "document":document, "documentVersion":version, "root":root, "sources":[
            "../a.png","../b.png","../../secret.png","link.png","escape/secret.png","large.png",
            "../lib.js","../main.css","../face.woff2","../invalid.ttf","../invalid.js","../link.js","escape/secret.js","../../secret.js"]}});
        reads.read(&read);
        let chunk = answer(&mut rx).await;
        let assets: Value = serde_json::from_slice(&decoded(&chunk)).unwrap();
        let base64 = base64::engine::general_purpose::STANDARD;
        assert_eq!(
            assets,
            json!({
                "../a.png":base64.encode(png), "../lib.js":base64.encode("run()"),
                "../main.css":base64.encode("p{}"), "../face.woff2":base64.encode(b"wOF2face")
            })
        );
        read["htmlAssets"]["sources"] = json!(vec!["../lib.js"; 33]);
        reads.read(&read);
        assert_eq!(answer(&mut rx).await["code"], "invalid");
        read["htmlAssets"]["sources"] = json!(["../lib.js"]);
        read["htmlAssets"]["root"] = json!(folder);
        reads.read(&read);
        assert_eq!(decoded(&answer(&mut rx).await), b"{}");
        read["htmlAssets"]["root"] = json!("/");
        reads.read(&read);
        assert_eq!(answer(&mut rx).await["code"], "invalid");
        read["htmlAssets"]["document"] = json!(root.join("other.html"));
        read["htmlAssets"]["root"] = json!(root);
        reads.read(&read);
        assert_eq!(answer(&mut rx).await["code"], "invalid");
        read["htmlAssets"]["document"] = json!(document);
        read["htmlAssets"]["sources"] = json!([]);
        fs::write(&document, "<script>changed()</script>").unwrap();
        reads.read(&read);
        assert_eq!(answer(&mut rx).await["code"], "changed");
        let target = top.join("outside.html");
        fs::rename(&document, &target).unwrap();
        symlink(&target, &document).unwrap();
        read["htmlAssets"]["documentVersion"] =
            json!(file_version(&fs::metadata(&target).unwrap()));
        reads.read(&read);
        assert_eq!(answer(&mut rx).await["code"], "unreadable");
        read.as_object_mut().unwrap().remove("htmlAssets");
        reads.read(&read);
        assert_eq!(decoded(&answer(&mut rx).await), fs::read(document).unwrap());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_single_html_asset_is_an_ordinary_file_within_the_grant() {
        use std::{fs, os::unix::fs::symlink};
        let temp = tempfile::tempdir().unwrap();
        let top = temp.path().canonicalize().unwrap();
        let root = top.join("report");
        let pages = root.join("pages");
        fs::create_dir_all(&pages).unwrap();
        let document = pages.join("a.html");
        fs::write(&document, "<img src='../a.png'>").unwrap();
        // Three chunks.
        let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
        image.resize(2 * CHUNK_BYTES as usize + 7, 5);
        for path in [root.join("a.png"), top.join("secret.png")] {
            fs::write(path, &image).unwrap();
        }
        symlink(top.join("secret.png"), pages.join("link.png")).unwrap();
        symlink(&top, pages.join("escape")).unwrap();
        fs::write(root.join("fake.png"), "password").unwrap();
        fs::write(root.join("notes.txt"), "private").unwrap();
        fs::create_dir(root.join("folder.png")).unwrap();
        let huge = fs::File::create(root.join("huge.png")).unwrap();
        huge.set_len(MAX_FILE_BYTES + 1).unwrap();
        let (reads, mut rx) = reads(store_showing(&[("report", file(&document))]));
        let version = file_version(&fs::metadata(&document).unwrap());
        let ask = |source: &str, max: u64| {
            json!({"requestId":"r","paneId":"report","offset":0,"htmlAssets":{
                "document":document,"documentVersion":version,"root":root,"sources":[],
                "file":{"source":source,"maxBytes":max}}})
        };
        let mut request = ask("../a.png", MAX_FILE_BYTES);
        let mut bytes = Vec::new();
        for _ in 0..3 {
            reads.read(&request);
            let chunk = answer(&mut rx).await;
            bytes.extend(decoded(&chunk));
            assert_eq!(chunk["eof"], bytes.len() == image.len());
            request["version"] = chunk["version"].clone();
            request["offset"] = bytes.len().into();
        }
        assert!(bytes == image);
        let known = request["version"].as_str().unwrap().to_owned();
        assert_eq!(
            known,
            file_version(&fs::metadata(root.join("a.png")).unwrap())
        );
        let mut again = ask("../a.png", MAX_FILE_BYTES);
        again["ifVersion"] = json!(known);
        reads.read(&again);
        assert_eq!(answer(&mut rx).await["type"], "viewer.unchanged");
        for (source, max, code) in [
            ("../a.png", image.len() as u64 - 1, "too_large"),
            ("../huge.png", u64::MAX, "too_large"),
            ("../gone.png", MAX_FILE_BYTES, "not_found"),
            ("../folder.png", MAX_FILE_BYTES, "not_a_file"),
            ("../fake.png", MAX_FILE_BYTES, "invalid"),
            ("../notes.txt", MAX_FILE_BYTES, "invalid"),
            ("../../secret.png", MAX_FILE_BYTES, "invalid"),
            ("/etc/passwd", MAX_FILE_BYTES, "invalid"),
            ("link.png", MAX_FILE_BYTES, "unreadable"),
            ("escape/secret.png", MAX_FILE_BYTES, "unreadable"),
        ] {
            reads.read(&ask(source, max));
            let refused = answer(&mut rx).await;
            assert_eq!(refused["code"], code, "{source}");
            assert!(refused.get("data").is_none());
        }
        let mut both = ask("../a.png", MAX_FILE_BYTES);
        both["htmlAssets"]["sources"] = json!(["../a.png"]);
        reads.read(&both);
        assert_eq!(answer(&mut rx).await["code"], "invalid");
        // Another image between two chunks, and another document.
        request["offset"] = json!(CHUNK_BYTES);
        image.push(1);
        fs::write(root.join("a.png"), &image).unwrap();
        reads.read(&request);
        assert_eq!(answer(&mut rx).await["code"], "changed");
        fs::write(&document, "<p>another").unwrap();
        reads.read(&ask("../a.png", MAX_FILE_BYTES));
        assert_eq!(answer(&mut rx).await["code"], "changed");
    }

    fn file(path: &Path) -> Value {
        json!({"kind": "file", "path": path.to_str().expect("UTF-8 path")})
    }

    fn reads(store: Arc<Store>) -> (Reads, Receiver<Message>) {
        let (sender, rx) = ClientSender::channel();
        (Reads::new(store, Arc::new(sender)), rx)
    }

    async fn answer(rx: &mut Receiver<Message>) -> Value {
        let message = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("an answer in time")
            .expect("the connection is open");
        let Message::Text(text) = message.value else {
            panic!("text frame")
        };
        serde_json::from_str(&text).expect("JSON")
    }

    fn decoded(chunk: &Value) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .decode(chunk["data"].as_str().expect("data"))
            .expect("base64")
    }

    #[tokio::test]
    async fn a_window_saves_the_file_of_its_pane_and_new_ones_in_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (shown, gone) = (dir.path().join("shown.txt"), dir.path().join("gone.txt"));
        fs::write(&shown, "old").unwrap();
        let text = json!({"kind": "text", "title": "Note", "text": "note"});
        let store = store_showing(&[
            ("file", file(&shown)),
            ("gone", file(&gone)),
            ("folder", file(dir.path())),
            ("text", text),
        ]);
        let (reads, mut rx) = reads(store);
        let folder = dir.path().to_str().unwrap();
        let version = |path: &Path| file_version(&fs::metadata(path).unwrap());
        let of = |pane: &str, rest: Value| {
            let mut message = json!({"type": "viewer.write", "requestId": "w1",
                "paneId": pane, "text": "new"});
            let rest = rest.as_object().unwrap().clone();
            message.as_object_mut().unwrap().extend(rest);
            message
        };
        let child = |name: &str| json!({"directory": folder, "name": name});

        reads.write(&of("file", json!({"version": version(&shown)})));
        let saved = answer(&mut rx).await;
        let now = version(&shown);
        assert_eq!(
            saved,
            json!({"type": "viewer.written", "requestId": "w1", "version": now})
        );
        assert_eq!(fs::read_to_string(&shown).unwrap(), "new");
        // What it has answered is what a read knows.
        reads.read(&json!({"requestId": "r1", "paneId": "file", "offset": 0, "ifVersion": now}));
        assert_eq!(answer(&mut rx).await["type"], "viewer.unchanged");

        // The file of a pane can be written again after it has gone.
        reads.write(&of("gone", json!({"create": true})));
        assert_eq!(answer(&mut rx).await["version"], version(&gone));
        assert_eq!(fs::read_to_string(&gone).unwrap(), "new");
        reads.write(&of(
            "folder",
            json!({"browse": child("made.txt"), "create": true}),
        ));
        let made = dir.path().join("made.txt");
        assert_eq!(answer(&mut rx).await["version"], version(&made));

        let large = "x".repeat(VIEWER_WRITE_LIMIT + 1);
        let at = json!(version(&shown));
        for (pane, rest, code) in [
            ("file", json!({"version": "f-3-0-0"}), "changed"),
            ("file", json!({"version": at, "text": large}), "too_large"),
            ("nobody", json!({"version": at}), "unknown_pane"),
            ("text", json!({"version": at}), "invalid"),
            ("folder", json!({"version": at}), "not_a_file"),
            ("file", json!({}), "invalid"),
            ("file", json!({"create": true}), "exists"),
            (
                "folder",
                json!({"browse": child("made.txt"), "version": at}),
                "invalid",
            ),
            (
                "file",
                json!({"browse": child("x"), "create": true}),
                "not_a_file",
            ),
            (
                "folder",
                json!({"browse": child("made.txt"), "create": true}),
                "exists",
            ),
            (
                "folder",
                json!({"browse": child("../x"), "create": true}),
                "invalid",
            ),
            (
                "folder",
                json!({"browse": child("a/x"), "create": true}),
                "invalid",
            ),
            (
                "folder",
                json!({"browse": child(".."), "create": true}),
                "invalid",
            ),
            (
                "folder",
                json!({"browse": {"directory": folder}, "create": true}),
                "invalid",
            ),
            (
                "folder",
                json!({"browse": child("made.txt"), "create": true, "version": at}),
                "invalid",
            ),
        ] {
            let message = of(pane, rest);
            reads.write(&message);
            let failed = answer(&mut rx).await;
            assert_eq!(failed["type"], "viewer.failed", "{pane} {code}: {failed}");
            assert_eq!(failed["code"], code, "{pane}");
        }
        assert_eq!(fs::read_to_string(&shown).unwrap(), "new");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_window_arranges_the_entries_of_a_folder_pane() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
        for name in ["a.txt", "b.txt"] {
            fs::write(at(name), name).unwrap();
        }
        fs::create_dir(at("docs")).unwrap();
        fs::write(at("docs/b.txt"), "kept").unwrap();
        let store = store_showing(&[
            ("folder", file(dir.path())),
            ("file", file(Path::new(&at("a.txt")))),
            (
                "text",
                json!({"kind": "text", "title": "Note", "text": "note"}),
            ),
        ]);
        let (reads, mut rx) = reads(store);
        let ask = |pane: &str, action: Value| {
            reads.arrange(&json!({"type": "viewer.files", "requestId": "f1",
                "paneId": pane, "action": action}));
        };
        let to_docs = json!({"move": {"entries": [at("a.txt"), at("b.txt")],
            "directory": at("docs")}});
        for (pane, code) in [
            ("file", "not_a_file"),
            ("text", "invalid"),
            ("nobody", "unknown_pane"),
        ] {
            ask(pane, to_docs.clone());
            assert_eq!(answer(&mut rx).await["code"], code, "{pane}");
        }
        ask("folder", to_docs);
        assert_eq!(
            answer(&mut rx).await,
            json!({"type": "viewer.files_done", "requestId": "f1",
                "done": [{"from": at("a.txt"), "to": at("docs/a.txt")}],
                "failed": [{"path": at("b.txt"), "code": "exists"}]})
        );
        assert_eq!(fs::read_to_string(at("docs/b.txt")).unwrap(), "kept");

        ask(
            "folder",
            json!({"createFolder": {"directory": at("docs"), "name": "new"}}),
        );
        let made = answer(&mut rx).await;
        assert_eq!(made["done"], json!([{"to": at("docs/new")}]));
        for action in [
            json!({"rename": {"path": at("b.txt"), "name": "../c"}}),
            json!({"remove": {"path": at("b.txt")}}),
            json!(null),
        ] {
            ask("folder", action);
            let failed = answer(&mut rx).await;
            assert_eq!(
                (&failed["type"], &failed["code"]),
                (&json!("viewer.failed"), &json!("invalid"))
            );
        }
        assert!(Path::new(&at("b.txt")).exists());
    }

    #[tokio::test]
    async fn a_folder_pane_reads_all_that_is_below_a_folder_in_chunks() {
        use splitty_core::protocol::tree::Tree;
        let dir = tempfile::tempdir().unwrap();
        let long = "n".repeat(150);
        for folder in 0..3 {
            let folder = dir.path().join(format!("{folder}"));
            fs::create_dir(&folder).unwrap();
            for index in 0..2000 {
                fs::write(folder.join(format!("{index} {long}")), "x").unwrap();
            }
        }
        let root = dir.path().to_str().unwrap();
        let (reads, mut rx) = reads(store_showing(&[("folder", file(dir.path()))]));
        let ask = |tree: Value, version: Option<&str>, offset: usize| {
            let mut read = json!({"requestId": "t", "paneId": "folder", "offset": offset,
                "browse": {"directory": root}, "tree": tree});
            if let Some(version) = version {
                read["version"] = json!(version);
            }
            reads.read(&read);
        };
        let (mut bytes, mut version) = (Vec::new(), None::<String>);
        let mut chunks = 0;
        loop {
            ask(json!(true), version.as_deref(), bytes.len());
            let chunk = answer(&mut rx).await;
            assert_eq!(chunk["type"], "viewer.chunk", "{chunk}");
            version = chunk["version"].as_str().map(str::to_owned);
            bytes.extend(decoded(&chunk));
            chunks += 1;
            if chunk["eof"] == true {
                break;
            }
        }
        // More than a listing may have, so it takes several answers.
        assert!(chunks > 1);
        let tree: Tree = serde_json::from_slice(&bytes).unwrap();
        assert!(tree.valid_for(root) && !tree.incomplete);
        assert_eq!((tree.entries.len(), tree.size()), (3 + 3 * 2000, 6000));

        for read in [
            json!({"requestId": "t", "paneId": "folder", "offset": 0, "tree": true}),
            json!({"requestId": "t", "paneId": "folder", "offset": 0, "tree": true,
                "browse": {"directory": root, "name": "0"}}),
            json!({"requestId": "t", "paneId": "folder", "offset": 0, "tree": "yes",
                "browse": {"directory": root}}),
        ] {
            reads.read(&read);
            assert_eq!(answer(&mut rx).await["code"], "invalid", "{read}");
        }
    }

    #[tokio::test]
    async fn a_folder_viewer_lists_safe_names_and_reads_a_versioned_child() {
        use splitty_core::protocol::folders::{Kind, Listing};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::create_dir(path.join("src")).unwrap();
        std::fs::write(path.join(".hidden"), b"x").unwrap();
        std::fs::write(path.join("bad\nname"), b"x").unwrap();
        let document = path.join("File");
        std::fs::write(&document, vec![42u8; CHUNK_BYTES as usize + 1]).unwrap();
        let (reads, mut rx) = reads(store_showing(&[("d", file(path)), ("f", file(&document))]));
        let mut request = json!({"type":"viewer.read","requestId":"browse","paneId":"d",
            "offset":0,"browse":{"directory":path}});
        reads.read(&request);
        let chunk = answer(&mut rx).await;
        assert_eq!(chunk["eof"], true, "{chunk}");
        assert!(chunk["version"].as_str().unwrap().starts_with("l-"));
        let listing: Listing = serde_json::from_slice(&decoded(&chunk)).unwrap();
        assert!(listing.valid_for(path.to_str().unwrap()));
        assert!(listing.incomplete);
        assert_eq!(listing.entries.len(), 3);
        let home = dirs::home_dir().and_then(|home| home.canonicalize().ok());
        assert_eq!(listing.home.map(Into::into), home);
        assert_eq!(listing.entries[0].kind, Kind::Folder);
        assert_eq!(listing.entries[1].name, ".hidden");
        assert_eq!(listing.entries[2].size, CHUNK_BYTES + 1);

        for (field, value, code) in [
            ("paneId", json!("f"), "not_a_file"),
            ("media", json!(true), "invalid"),
            ("picture", json!(1), "invalid"),
        ] {
            let mut bad = request.clone();
            bad[field] = value;
            reads.read(&bad);
            assert_eq!(answer(&mut rx).await["code"], code);
        }
        request["browse"]["name"] = json!("../File");
        reads.read(&request);
        assert_eq!(answer(&mut rx).await["code"], "invalid");
        request["browse"]["name"] = json!("File");
        reads.read(&request);
        let chunk = answer(&mut rx).await;
        assert_eq!(chunk["eof"], false);
        request["version"] = chunk["version"].clone();
        request["offset"] = json!(CHUNK_BYTES);
        reads.read(&request);
        assert_eq!(decoded(&answer(&mut rx).await), vec![42]);
        std::fs::write(document, b"changed").unwrap();
        reads.read(&request);
        assert_eq!(answer(&mut rx).await["code"], "changed");

        let movie = path.join("long.mp4");
        let end = 640 * CHUNK_BYTES;
        let mut sparse = std::fs::File::create(&movie).unwrap();
        sparse.set_len(end).unwrap();
        use std::io::{Seek, Write};
        sparse.seek(io::SeekFrom::End(-5)).unwrap();
        sparse.write_all(b"movie").unwrap();
        drop(sparse);
        let mut probe = json!({"type":"viewer.read","requestId":"movie","paneId":"d",
            "offset":0,"media":true,"rangeBytes":0,"browse":{"directory":path,"name":"long.mp4"}});
        reads.read(&probe);
        let info = answer(&mut rx).await;
        assert_eq!(info["size"], end, "{info}");
        assert_eq!(info["data"], "");
        assert_eq!(info["eof"], false);
        probe["version"] = info["version"].clone();
        probe["offset"] = json!(end - 5);
        probe["rangeBytes"] = json!(3);
        reads.read(&probe);
        let part = answer(&mut rx).await;
        assert_eq!(decoded(&part), b"mov");
        assert_eq!(part["eof"], false);
        for (field, value, code) in [
            ("rangeBytes", json!(CHUNK_BYTES + 1), "invalid"),
            ("media", json!(false), "too_large"),
            ("browse", json!({"directory":path}), "invalid"),
            ("browse", json!({"directory":path,"name":"File"}), "invalid"),
        ] {
            let mut bad = probe.clone();
            bad[field] = value;
            reads.read(&bad);
            assert_eq!(answer(&mut rx).await["code"], code);
        }
        std::fs::write(&movie, b"new version").unwrap();
        probe["offset"] = json!(0);
        reads.read(&probe);
        assert_eq!(answer(&mut rx).await["code"], "changed");
    }

    /// viewer-panes, Reading A Document (A file in two chunks, Nothing
    /// changed): 1 MiB, then the rest at the next offset with the version.
    #[tokio::test]
    async fn a_file_is_read_in_two_chunks_and_then_unchanged() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("PLAN.md");
        let bytes: Vec<u8> = (0..CHUNK_BYTES + CHUNK_BYTES / 2)
            .map(|i| u8::try_from(i % 251).expect("byte"))
            .collect();
        std::fs::write(&path, &bytes).expect("file");
        let (reads, mut rx) = reads(store_showing(&[("v1", file(&path))]));

        reads.read(&json!({"type": "viewer.read", "requestId": "r1", "paneId": "v1", "offset": 0}));
        let first = answer(&mut rx).await;
        assert_eq!(first["type"], "viewer.chunk", "{first}");
        assert_eq!(first["requestId"], "r1");
        assert_eq!(first["offset"], 0);
        assert_eq!(first["size"], bytes.len());
        assert_eq!(first["eof"], false);
        let version = first["version"].as_str().expect("version").to_owned();
        assert!(
            version.starts_with(&format!("f-{}-", bytes.len())),
            "{version}"
        );
        let mut received = decoded(&first);
        assert_eq!(u64::try_from(received.len()).ok(), Some(CHUNK_BYTES));

        reads.read(&json!({
            "type": "viewer.read", "requestId": "r2", "paneId": "v1",
            "offset": CHUNK_BYTES, "version": version,
        }));
        let second = answer(&mut rx).await;
        assert_eq!(second["type"], "viewer.chunk", "{second}");
        assert_eq!(second["offset"], CHUNK_BYTES);
        assert_eq!(second["eof"], true);
        assert_eq!(second["version"], version.as_str());
        received.extend(decoded(&second));
        assert_eq!(received, bytes);

        reads.read(&json!({
            "type": "viewer.read", "requestId": "r3", "paneId": "v1", "offset": 0, "ifVersion": version,
        }));
        assert_eq!(
            answer(&mut rx).await,
            json!({"type": "viewer.unchanged", "requestId": "r3", "version": version})
        );
    }

    /// viewer-panes, Reading A Document (Changed between two chunks).
    #[tokio::test]
    async fn a_file_replaced_between_two_chunks_fails_the_read() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("PLAN.md");
        std::fs::write(&path, vec![b'a'; 1_500_000]).expect("file");
        let (reads, mut rx) = reads(store_showing(&[("v1", file(&path))]));

        reads.read(&json!({"type": "viewer.read", "requestId": "r1", "paneId": "v1", "offset": 0}));
        let first = answer(&mut rx).await;
        assert_eq!(first["eof"], false, "{first}");
        let replacement = dir.path().join("PLAN.md.new");
        std::fs::write(&replacement, vec![b'b'; 1_500_000]).expect("file");
        std::fs::rename(&replacement, &path).expect("replace");

        reads.read(&json!({
            "type": "viewer.read", "requestId": "r2", "paneId": "v1",
            "offset": CHUNK_BYTES, "version": first["version"],
        }));
        let failed = answer(&mut rx).await;
        assert_eq!(failed["type"], "viewer.failed", "{failed}");
        assert_eq!(failed["requestId"], "r2");
        assert_eq!(failed["code"], "changed");
        assert!(failed.get("data").is_none());

        // A stale `ifVersion` reads the new content in full.
        reads.read(&json!({
            "type": "viewer.read", "requestId": "r3", "paneId": "v1", "offset": 0, "ifVersion": first["version"],
        }));
        let fresh = answer(&mut rx).await;
        assert_eq!(fresh["type"], "viewer.chunk", "{fresh}");
        assert_ne!(fresh["version"], first["version"]);
        assert!(decoded(&fresh).iter().all(|byte| *byte == b'b'));
    }

    /// viewer-panes, Reading A Document (Too large, A FIFO) and the other
    /// file failures, each without data.
    #[tokio::test]
    async fn files_a_viewer_cannot_show_fail_with_their_code() {
        let dir = tempfile::tempdir().expect("dir");
        let large = dir.path().join("app.log");
        std::fs::File::create(&large)
            .and_then(|file| file.set_len(9 * 1024 * 1024))
            .expect("sparse file");
        let missing = dir.path().join("gone.md");
        let at_limit = dir.path().join("limit.log");
        std::fs::File::create(&at_limit)
            .and_then(|file| file.set_len(MAX_FILE_BYTES))
            .expect("sparse file");
        let movie = dir.path().join("clip.MP4");
        std::fs::File::create(&movie)
            .unwrap()
            .set_len(56 * 1024 * 1024)
            .unwrap();
        let mut documents = vec![
            ("movie", file(&movie)),
            ("large", file(&large)),
            ("missing", file(&missing)),
            ("folder", file(dir.path())),
            ("limit", file(&at_limit)),
        ];
        let mut cases = vec![
            ("large", "too_large"),
            ("missing", "not_found"),
            ("folder", "not_a_file"),
            ("dotted", "unreadable"),
            ("p1", "unknown_pane"),
            ("absent", "unknown_pane"),
        ];
        #[cfg(unix)]
        {
            // Answered at once: nothing waits for a writer.
            let fifo = dir.path().join("pipe");
            nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).expect("FIFO");
            documents.push(("fifo", file(&fifo)));
            cases.push(("fifo", "not_a_file"));
        }
        // A path `open_viewer` refuses, in a record that did not pass it, as
        // an edited state.json can hold: the read checks the path itself.
        let mut workspace = store_showing(&documents).get_workspace_state();
        if let Some(screen) = workspace.screens.get_mut(&ScreenId::from("s1")) {
            let mut pane = screen.panes[&PaneId::from("missing")].clone();
            pane.id = PaneId::from("dotted");
            pane.viewer = pane.viewer.map(|mut viewer| {
                viewer.source = ViewerSource::file(format!("{}/./gone.md", dir.path().display()));
                viewer
            });
            screen.panes.insert(pane.id.clone(), pane);
        }
        let (reads, mut rx) = reads(Arc::new(Store::with_state(workspace)));
        for (pane, code) in cases {
            reads.read(
                &json!({"type": "viewer.read", "requestId": pane, "paneId": pane, "offset": 0}),
            );
            let failed = answer(&mut rx).await;
            assert_eq!(failed["type"], "viewer.failed", "{pane}: {failed}");
            assert_eq!(failed["requestId"], pane);
            assert_eq!(failed["code"], code, "{pane}: {failed}");
            assert!(failed["error"]
                .as_str()
                .is_some_and(|error| !error.is_empty()));
            assert!(failed.get("data").is_none());
        }
        reads.read(
            &json!({"type": "viewer.read", "requestId": "limit", "paneId": "limit", "offset": 0}),
        );
        let chunk = answer(&mut rx).await;
        assert_eq!(chunk["type"], "viewer.chunk", "8 MiB itself is shown");
        assert_eq!(chunk["size"], MAX_FILE_BYTES);
        for (pane, media, ok) in [
            ("movie", false, false),
            ("large", true, false),
            ("movie", true, true),
        ] {
            reads.read(&json!({"type":"viewer.read","requestId":"preview","paneId":pane,"offset":0,"media":media}));
            let result = answer(&mut rx).await;
            if ok {
                assert_eq!(result["size"], 56 * 1024 * 1024);
                assert_eq!(decoded(&result).len(), 1024 * 1024);
            } else {
                assert_eq!(result["code"], "too_large");
            }
        }
    }

    /// viewer-panes, Reading A Document (The third picture).
    #[tokio::test]
    async fn a_read_names_one_of_several_pictures() {
        let dir = tempfile::tempdir().expect("fixture");
        let paths = ["a.png", "b.png", "c.png"].map(|name| {
            let path = dir.path().canonicalize().expect("fixture").join(name);
            std::fs::write(&path, name).expect("picture");
            path.to_str().expect("UTF-8").to_owned()
        });
        let text = json!({"kind": "text", "title": "Plan", "text": "1."});
        let store = store_showing(&[
            ("v1", json!({"kind": "pictures", "paths": paths})),
            ("v2", text),
        ]);
        let (reads, mut rx) = reads(store);
        let ask = |pane: &str, picture: Value| {
            reads.read(&json!({
                "type": "viewer.read", "requestId": "r", "paneId": pane, "offset": 0,
                "picture": picture,
            }));
        };
        for (picture, name) in ["a.png", "b.png", "c.png"].into_iter().enumerate() {
            ask("v1", json!(picture));
            assert_eq!(decoded(&answer(&mut rx).await), name.as_bytes());
        }
        for (pane, picture) in [("v1", json!(3)), ("v1", json!(-1)), ("v2", json!(1))] {
            ask(pane, picture);
            let failed = answer(&mut rx).await;
            assert_eq!(failed["code"], "invalid", "{failed}");
        }
    }

    /// viewer-panes, Reading A Document: a `text` document from the record.
    #[tokio::test]
    async fn a_text_document_is_read_from_the_pane_record() {
        let text = "## Answer\n\n- a list";
        let store = store_showing(&[(
            "v1",
            json!({"kind": "text", "title": "Selection from claude", "text": text}),
        )]);
        let (reads, mut rx) = reads(store);
        reads.read(&json!({"type": "viewer.read", "requestId": "r1", "paneId": "v1", "offset": 0}));
        let chunk = answer(&mut rx).await;
        assert_eq!(chunk["type"], "viewer.chunk", "{chunk}");
        assert_eq!(chunk["size"], text.len());
        assert_eq!(chunk["eof"], true);
        assert_eq!(decoded(&chunk), text.as_bytes());
        let version = chunk["version"].as_str().expect("version");
        assert!(
            version.starts_with(&format!("t-{}-", text.len())),
            "{version}"
        );
        assert_eq!(version.len(), format!("t-{}-", text.len()).len() + 16);

        reads.read(&json!({"type": "viewer.read", "requestId": "r2", "paneId": "v1", "offset": 0, "ifVersion": version}));
        assert_eq!(answer(&mut rx).await["type"], "viewer.unchanged");
        reads.read(&json!({
            "type": "viewer.read", "requestId": "r3", "paneId": "v1", "offset": 4, "version": "t-1-0000000000000000",
        }));
        assert_eq!(answer(&mut rx).await["code"], "changed");
    }

    /// viewer-panes, Reading A Document: `invalid` for a malformed read and a
    /// later chunk without `version`, echoing a `requestId` that fits.
    #[tokio::test]
    async fn malformed_reads_are_invalid() {
        let (reads, mut rx) = reads(store_showing(&[]));
        let long = "r".repeat(MAX_REQUEST_ID + 1);
        for (read, echo) in [
            (
                json!({"type": "viewer.read", "requestId": "r1", "paneId": "v1"}),
                "r1",
            ),
            (
                json!({"type": "viewer.read", "requestId": "r2", "paneId": "v1", "offset": -1}),
                "r2",
            ),
            (
                json!({"type": "viewer.read", "requestId": "r3", "paneId": "v1", "offset": 1.5}),
                "r3",
            ),
            (
                json!({"type": "viewer.read", "requestId": "r4", "paneId": "v1", "offset": 10}),
                "r4",
            ),
            (
                json!({"type": "viewer.read", "requestId": "r5", "offset": 0}),
                "r5",
            ),
            (
                json!({"type": "viewer.read", "requestId": 7, "paneId": "v1", "offset": 0}),
                "",
            ),
            (
                json!({"type": "viewer.read", "requestId": long, "paneId": "v1", "offset": 0}),
                "",
            ),
        ] {
            reads.read(&read);
            let failed = answer(&mut rx).await;
            assert_eq!(failed["code"], "invalid", "{read}: {failed}");
            assert_eq!(failed["requestId"], echo, "{read}");
        }
    }

    /// viewer-panes, Reading A Document: `busy` while four reads of the
    /// connection are in flight, and reads again once one is done.
    #[tokio::test]
    async fn a_fifth_read_in_flight_is_busy() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("PLAN.md");
        std::fs::write(&path, "plan").expect("file");
        let (reads, mut rx) = reads(store_showing(&[("v1", file(&path))]));
        let in_flight = reads
            .in_flight
            .clone()
            .try_acquire_many_owned(u32::try_from(MAX_IN_FLIGHT).expect("permits"))
            .expect("four reads");
        let read = json!({"type": "viewer.read", "requestId": "r5", "paneId": "v1", "offset": 0});
        reads.read(&read);
        let busy = answer(&mut rx).await;
        assert_eq!(busy["code"], "busy", "{busy}");
        assert_eq!(busy["requestId"], "r5");
        // Comparisons have places of their own, in both directions.
        let mut changes = read.clone();
        changes["changes"] = json!({});
        reads.read(&changes);
        assert_ne!(answer(&mut rx).await["code"], "busy");
        drop(in_flight);
        let comparing = reads
            .comparing
            .clone()
            .try_acquire_many_owned(u32::try_from(MAX_COMPARISONS).expect("permits"))
            .expect("two comparisons");
        reads.read(&changes);
        assert_eq!(answer(&mut rx).await["code"], "busy");
        reads.read(&read);
        assert_eq!(answer(&mut rx).await["type"], "viewer.chunk");
        drop(comparing);
    }

    /// A connection without room for a chunk's bytes is answered `busy`, and
    /// its budget is free again afterwards.
    #[tokio::test]
    async fn a_read_without_room_in_the_connection_budget_is_busy() {
        use splitty_transport::{
            budget::{ConnectionBudget, ProcessBudget},
            queue::Context,
        };
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("PLAN.md");
        std::fs::write(&path, vec![b'x'; 4096]).expect("file");
        let process = ProcessBudget::new(64 * 1024, 1024);
        let budget = ConnectionBudget::new(process.clone(), 64 * 1024, 1024);
        let (sender, mut rx) = ClientSender::with_context(Context::new(budget.clone()));
        let reads = Reads::new(store_showing(&[("v1", file(&path))]), Arc::new(sender));
        let pressure = budget.reserve(60 * 1024, false).expect("pressure");
        let read = json!({"type": "viewer.read", "requestId": "r1", "paneId": "v1", "offset": 0});
        reads.read(&read);
        assert_eq!(answer(&mut rx).await["code"], "busy");
        drop(pressure);
        reads.read(&read);
        assert_eq!(answer(&mut rx).await["type"], "viewer.chunk");
        assert_eq!(budget.used(), 0, "scratch and frames released");
    }

    /// Put `annotations` into the viewer pane `pane` of screen `s1`.
    fn annotate(store: &Store, pane: &str, annotations: Value) {
        let op = serde_json::from_value(json!({
            "type": "put_annotations", "paneId": pane, "annotations": annotations,
        }))
        .expect("wire op");
        store
            .dispatch_screen(&ScreenId::from("s1"), op)
            .expect("annotations");
    }

    fn source_target(quote: &str, line: u32) -> Value {
        json!({"view": "source", "quote": quote, "prefix": "", "suffix": "", "startLine": line, "endLine": line})
    }

    /// mux-protocol, Review Texts And Anchors: Anchors of a shown file and
    /// Ranges in the source.
    #[tokio::test]
    async fn the_anchors_of_a_shown_file_come_in_list_order_with_their_ranges() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("PLAN.md");
        std::fs::write(&path, "\u{feff}one\r\ntwo\r\nretry three times\r\n").expect("file");
        let store = store_showing(&[("v1", file(&path))]);
        annotate(
            &store,
            "v1",
            json!([
                {"id": "ann-0000000000000001", "kind": "comment", "body": "why?", "target": source_target("retry three times", 3)},
                {"id": "ann-0000000000000002", "kind": "comment", "body": "overall"},
                {"id": "ann-0000000000000003", "kind": "comment", "body": "gone", "target": source_target("nothing like it at all", 1)},
            ]),
        );
        let (reads, mut rx) = reads(store);
        reads.anchor(&json!({"type": "viewer.anchor", "requestId": "a1", "paneId": "v1"}));
        let anchored = answer(&mut rx).await;
        assert_eq!(anchored["type"], "viewer.anchored", "{anchored}");
        assert_eq!(anchored["requestId"], "a1");
        assert_eq!(anchored["paneId"], "v1");
        assert!(anchored["version"]
            .as_str()
            .is_some_and(|version| version.starts_with("f-")));
        assert_eq!(
            anchored["anchors"],
            json!([
                {"id": "ann-0000000000000002", "state": "general"},
                {"id": "ann-0000000000000001", "state": "anchored", "start": 8, "end": 25, "startLine": 3, "endLine": 3},
                {"id": "ann-0000000000000003", "state": "lost"},
            ])
        );
    }

    /// mux-protocol, Review Texts And Anchors: A review on request and
    /// Passages of a rendered view; viewer-annotations, The Review.
    #[tokio::test]
    async fn a_review_is_built_from_the_record_and_the_windows_rendered_passages() {
        let text = "# Plan\n\nRetry **three** times.\n\nShip it.\n";
        let store = store_showing(&[(
            "v1",
            json!({"kind": "text", "title": "Plan", "text": text, "format": "markdown"}),
        )]);
        annotate(
            &store,
            "v1",
            json!([
                {"id": "ann-0000000000000001", "kind": "comment", "body": "Why three?",
                 "target": {"view": "rendered", "quote": "Retry three times.", "prefix": "Plan\n", "suffix": "\nShip", "startLine": 3, "endLine": 3}},
                {"id": "ann-0000000000000002", "kind": "change", "replacement": "Ship it today.", "target": source_target("Ship it.", 5)},
            ]),
        );
        let (reads, mut rx) = reads(store);
        reads.review(&json!({
            "type": "viewer.review", "requestId": "r1", "paneId": "v1", "verdict": "changes_requested",
            "passages": [
                {"id": "ann-0000000000000001", "state": "anchored", "startLine": 3, "endLine": 3, "offset": 5},
                {"id": "ann-00000000000000ff", "state": "lost"},
            ],
        }));
        let reviewed = answer(&mut rx).await;
        assert_eq!(reviewed["type"], "viewer.reviewed", "{reviewed}");
        assert_eq!(reviewed["requestId"], "r1");
        assert!(reviewed["version"]
            .as_str()
            .is_some_and(|version| version.starts_with("t-")));
        assert_eq!(
            reviewed["text"],
            "# Review of Plan\n\nVerdict: changes requested\n\n## #1 Line 3, comment\n> Retry three times.\n\nWhy three?\n\n## #2 Line 5, suggested change\n> Ship it.\n\nReplace with:\n```\nShip it today.\n```\n\nReply in a thread: splitty comments reply v1 <number> '<text>'\n"
        );
        assert_eq!(reviewed["count"], 2);
        assert_eq!(
            reviewed["entries"].as_array().map(|entries| entries
                .iter()
                .map(|entry| entry["id"].clone())
                .collect::<Vec<_>>()),
            Some(vec![
                json!("ann-0000000000000001"),
                json!("ann-0000000000000002")
            ])
        );
        assert_eq!(reviewed["entries"][1]["replacement"], "Ship it today.");
        // Without the window's passage the server anchors in the source,
        // where the marks of the bold word keep the quote from standing.
        reads.review(&json!({"type": "viewer.review", "requestId": "r2", "paneId": "v1"}));
        let reviewed = answer(&mut rx).await;
        assert!(
            reviewed["text"].as_str().is_some_and(|text| text
                .contains("## #1 Line 3, comment (passage changed in the current version)")),
            "{reviewed}"
        );
    }

    /// mux-protocol, Review Texts And Anchors: A pane that is gone, A
    /// malformed request.
    #[tokio::test]
    async fn requests_for_another_pane_or_malformed_ones_fail() {
        let dir = tempfile::tempdir().expect("dir");
        let store = store_showing(&[
            ("v1", json!({"kind": "text", "title": "Plan", "text": "x"})),
            ("v2", file(&dir.path().join("missing.md"))),
        ]);
        let (reads, mut rx) = reads(store);
        reads.review(&json!({"type": "viewer.review", "requestId": "r1", "paneId": "nope"}));
        let failed = answer(&mut rx).await;
        assert_eq!(
            (
                failed["type"].clone(),
                failed["code"].clone(),
                failed["requestId"].clone()
            ),
            (json!("viewer.failed"), json!("unknown_pane"), json!("r1"))
        );
        reads.anchor(&json!({"type": "viewer.anchor", "requestId": "r2", "paneId": "v2"}));
        assert_eq!(answer(&mut rx).await["code"], "not_found");
        for (id, request) in [
            ("m1", json!({"type": "viewer.anchor", "requestId": "m1"})),
            (
                "m2",
                json!({"type": "viewer.review", "requestId": "m2", "paneId": "v1", "verdict": "maybe"}),
            ),
            (
                "m3",
                json!({"type": "viewer.review", "requestId": "m3", "paneId": "v1",
                          "passages": [{"id": "ann-0000000000000001", "state": "anchored", "startLine": 0, "endLine": 1}]}),
            ),
            (
                "m4",
                json!({"type": "viewer.review", "requestId": "m4", "paneId": "v1",
                          "passages": [{"id": "ann-0000000000000001", "state": "anchored", "startLine": 1, "endLine": 1, "extra": 1}]}),
            ),
            (
                "m5",
                json!({"type": "viewer.anchor", "requestId": "m5", "paneId": "v1", "verdict": "approved"}),
            ),
            (
                "",
                json!({"type": "viewer.review", "requestId": 5, "paneId": "v1"}),
            ),
        ] {
            if request["type"] == "viewer.anchor" {
                reads.anchor(&request);
            } else {
                reads.review(&request);
            }
            let failed = answer(&mut rx).await;
            assert_eq!(failed["code"], "invalid", "{request}");
            assert_eq!(failed["requestId"], id, "{request}");
        }
    }
}

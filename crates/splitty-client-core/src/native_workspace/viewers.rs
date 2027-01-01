//! Documents of viewer panes, read over the connection whose Screen holds
//! the pane (`viewer.read`), and the anchors and reviews of their
//! annotations, which that connection's server works out (`viewer.anchor`,
//! `viewer.review`). Each is asked for by the window while the pane is shown;
//! nothing here asks on its own.
use super::*;
use crate::document::{DocumentRead, ReadOutcome};
use crate::Client;

/// A change of a viewer pane's annotations, as the window asks for it.
#[derive(Clone, Debug)]
pub enum AnnotationOp {
    /// Add annotations, or replace those with the same ID.
    Put(Vec<crate::annotations::ViewerAnnotation>),
    Remove(Vec<String>),
    /// Add replies of the user to a thread, or replace those with the same ID.
    PutReplies {
        annotation_id: String,
        replies: Vec<crate::annotations::AnnotationReply>,
    },
    RemoveReplies {
        annotation_id: String,
        ids: Vec<String>,
    },
    /// Mark what a review held as handed over.
    MarkSent(Vec<crate::annotations::SentEntry>),
}
impl AnnotationOp {
    pub(super) fn screen_op(self, pane: &str) -> splitty_core::mux::ScreenOp {
        use splitty_core::{ids::PaneId, mux::ScreenOp};
        let pane_id = PaneId::from(pane);
        match self {
            Self::Put(annotations) => ScreenOp::PutAnnotations {
                pane_id,
                annotations,
            },
            Self::Remove(ids) => ScreenOp::RemoveAnnotations { pane_id, ids },
            Self::PutReplies {
                annotation_id,
                replies,
            } => ScreenOp::PutReplies {
                pane_id,
                annotation_id,
                replies,
            },
            Self::RemoveReplies { annotation_id, ids } => ScreenOp::RemoveReplies {
                pane_id,
                annotation_id,
                ids,
            },
            Self::MarkSent(entries) => ScreenOp::MarkSent { pane_id, entries },
        }
    }
}

/// The service's answer to a verdict on a waiting review.
#[derive(Clone, Debug)]
pub struct ReviewAnswered {
    pub source: SourceToken,
    pub pane: String,
    pub wait_id: String,
    pub accepted: bool,
}

/// Reads under way on one connection at once.
const MAX_READS: usize = 8;
/// Anchor and review requests under way on one connection at once.
const MAX_ASKS: usize = 16;

/// The anchors the server found for a pane's annotations in a version of its
/// document, in the order of the pane's list.
#[derive(Clone, Debug)]
pub struct ViewerAnchors {
    pub source: SourceToken,
    pub pane: String,
    pub version: String,
    pub anchors: Vec<crate::annotations::AnnotationAnchor>,
}

/// The review the server wrote for a pane, for the window's request `token`.
#[derive(Clone, Debug)]
pub struct ViewerReviewed {
    pub source: SourceToken,
    pub pane: String,
    pub token: u64,
    pub version: Option<String>,
    pub review: Result<crate::annotations::Review, String>,
}

/// What a request under way asked for.
#[derive(Debug)]
enum Ask {
    Anchors,
    Review { token: u64 },
}

#[derive(Clone, Debug)]
pub enum FolderData {
    Listing(Arc<crate::document::folders::Listing>),
    Preview(Arc<crate::Document>),
    Recording { size: usize, version: String },
    Unchanged,
}

fn folder_data(
    target: &crate::document::Browse,
    outcome: ReadOutcome,
) -> Result<FolderData, String> {
    match outcome {
        ReadOutcome::Document(document) if target.name.is_some() => {
            Ok(FolderData::Preview(Arc::new(document)))
        }
        ReadOutcome::Document(document) => {
            serde_json::from_slice::<crate::document::folders::Listing>(document.bytes())
                .ok()
                .filter(|list| list.valid_for(&target.directory))
                .map(|list| FolderData::Listing(Arc::new(list)))
                .ok_or_else(|| "invalid".into())
        }
        ReadOutcome::Failed { code, .. } => Err(code),
        ReadOutcome::Unchanged if target.name.is_some() => Ok(FolderData::Unchanged),
        ReadOutcome::Unchanged => Err("invalid".into()),
    }
}

/// What a file or a folder changed since the last commit.
#[derive(Clone, Debug)]
pub enum ChangesData {
    Folder(Arc<crate::document::changes::FolderChanges>),
    File {
        version: String,
        change: crate::document::changes::FileChange,
    },
    /// The answer named by the read still holds.
    Unchanged,
}

fn changes_data(
    target: Option<&crate::document::Browse>,
    outcome: ReadOutcome,
) -> Result<ChangesData, String> {
    use crate::document::changes::FolderChanges;
    let document = match outcome {
        ReadOutcome::Document(document) => document,
        ReadOutcome::Failed { code, .. } => return Err(code),
        ReadOutcome::Unchanged => return Ok(ChangesData::Unchanged),
    };
    let folder = target.filter(|target| target.name.is_none());
    match folder {
        Some(target) => serde_json::from_slice::<FolderChanges>(document.bytes())
            .ok()
            .filter(|changes| changes.valid_for(&target.directory))
            .map(|changes| ChangesData::Folder(Arc::new(changes))),
        None => serde_json::from_slice(document.bytes())
            .ok()
            .map(|change| ChangesData::File {
                version: document.version().to_owned(),
                change,
            }),
    }
    .ok_or_else(|| "invalid".into())
}

/// What a supplement of an HTML file brought.
#[derive(Clone, Debug)]
pub enum HtmlAsset {
    /// The sources that the service had, as a JSON map.
    Map(Arc<[u8]>),
    /// The one file that was asked for. It counts as the connection's until the
    /// window has taken it over.
    File(Arc<crate::Document>),
    /// That file is still the version the window has.
    Unchanged,
}

/// What a read of a viewer pane's document brought.
#[derive(Clone, Debug)]
pub enum ViewerContent {
    Changes {
        id: uuid::Uuid,
        result: Result<ChangesData, String>,
    },
    Folder {
        id: uuid::Uuid,
        result: Result<FolderData, String>,
    },
    HtmlAssets {
        request: crate::document::HtmlAssets,
        /// Preserve the failure code so a rewritten report is read afresh.
        result: Result<HtmlAsset, String>,
    },
    Media {
        offset: usize,
        size: usize,
        chunk: Arc<crate::Document>,
    },
    Document {
        version: String,
        bytes: Arc<[u8]>,
    },
    /// The document is still the version the window has.
    Unchanged,
    /// The service's code (`too_large`, `not_a_file`, `changed`, …) and words.
    Failed {
        code: String,
        error: String,
    },
}

#[derive(Clone, Debug)]
pub struct ViewerUpdate {
    pub source: SourceToken,
    pub pane: String,
    /// The place of what was read among the pane's pictures.
    pub picture: usize,
    pub content: ViewerContent,
}

/// What has become of a [`ViewerWrite`](crate::document::ViewerWrite).
#[derive(Clone, Debug)]
pub struct ViewerWritten {
    pub source: SourceToken,
    pub pane: String,
    pub id: uuid::Uuid,
    /// The version of the file now, or the service's code and words.
    pub result: Result<String, crate::document::WriteFailed>,
}

#[derive(Default)]
pub(super) struct Viewers {
    /// Reads under way: pane, picture, read.
    reads: Vec<(String, usize, DocumentRead)>,
    /// Anchor and review requests under way: request ID, pane, what.
    asks: Vec<(String, String, Ask)>,
    /// Files under way to the service, with their panes.
    writes: Vec<(uuid::Uuid, String)>,
}
pub(super) struct ViewerRead<'a> {
    pub pane: &'a str,
    pub picture: usize,
    pub media: Option<crate::document::MediaPosition>,
    pub html_assets: Option<crate::document::HtmlAssets>,
    pub browse: Option<crate::document::FolderRead>,
    pub if_version: Option<&'a str>,
}

impl Viewers {
    /// Read `pane`'s document; a read of the same pane under way is replaced.
    pub(super) fn read(
        &mut self,
        client: &Client,
        source: SourceToken,
        request: ViewerRead<'_>,
        out: &mut Vec<Update>,
    ) {
        let ViewerRead {
            pane,
            picture,
            media,
            html_assets,
            browse,
            if_version,
        } = request;
        // Engine seeks and save operations have their own bounded reply
        // channel. They must not replace a listing or another seek.
        let reply = media.as_ref().and_then(|part| part.reply.clone());
        self.reads.retain(|(held, _, read)| {
            match read.media.as_ref().and_then(|p| p.reply.as_ref()) {
                Some(channel) => !channel.is_closed(),
                None => reply.is_some() || read.changes.is_some() || held != pane,
            }
        });
        let result = if self.under_way(false) >= MAX_READS {
            Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "Too many documents are being read",
            ))
        } else {
            client.read_preview(
                pane,
                picture,
                if_version,
                media,
                html_assets.clone(),
                browse.clone(),
            )
        };
        match result {
            Ok(read) => self.reads.push((pane.to_owned(), picture, read)),
            Err(_) if reply.is_some() => {
                if let Some(reply) = reply {
                    let _ = reply.try_send(Err("not_sent".into()));
                }
            }
            Err(error) => out.push(Update::Viewer(ViewerUpdate {
                source,
                pane: pane.to_owned(),
                picture,
                content: match (browse, html_assets) {
                    (Some(read), _) => ViewerContent::Folder {
                        id: read.id,
                        result: Err("not_sent".into()),
                    },
                    (_, Some(request)) => ViewerContent::HtmlAssets {
                        request,
                        result: Err("not_sent".into()),
                    },
                    _ => ViewerContent::Failed {
                        code: "not_sent".into(),
                        error: error.to_string(),
                    },
                },
            })),
        }
    }

    /// Comparisons with the last commit, or all other reads. Neither takes the
    /// other's place.
    fn under_way(&self, changes: bool) -> usize {
        let is_kind = |read: &DocumentRead| read.changes.is_some() == changes;
        self.reads.iter().filter(|(.., read)| is_kind(read)).count()
    }

    /// Ask what changed since the last commit. Git may take its time, so this
    /// runs beside the document's reads. A folder and its open file are asked
    /// for apart; a repeated question replaces its predecessor.
    pub(super) fn read_changes(
        &mut self,
        client: &Client,
        source: SourceToken,
        pane: &str,
        changes: crate::document::ChangesRead,
        if_version: Option<&str>,
        out: &mut Vec<Update>,
    ) {
        let id = changes.id;
        let of_folder = |read: &crate::document::ChangesRead| {
            read.target.as_ref().is_some_and(|t| t.name.is_none())
        };
        let kind = of_folder(&changes);
        self.reads.retain(|(held, _, read)| {
            held != pane || read.changes.as_ref().map(of_folder) != Some(kind)
        });
        let read = (self.under_way(true) < MAX_READS)
            .then(|| client.read_changes(pane, changes, if_version).ok())
            .flatten();
        match read {
            Some(read) => self.reads.push((pane.to_owned(), 0, read)),
            None => out.push(Update::Viewer(ViewerUpdate {
                source,
                pane: pane.to_owned(),
                picture: 0,
                content: ViewerContent::Changes {
                    id,
                    result: Err("not_sent".into()),
                },
            })),
        }
    }

    /// Ask for the anchors of `pane`'s annotations; an earlier request for
    /// them is forgotten.
    pub(super) fn ask_anchors(&mut self, client: &Client, pane: &str) -> std::io::Result<()> {
        self.asks
            .retain(|(_, held, ask)| !(held == pane && matches!(ask, Ask::Anchors)));
        self.room()?;
        let request = client.ask_viewer_anchors(pane)?;
        self.asks.push((request, pane.to_owned(), Ask::Anchors));
        Ok(())
    }

    /// Ask for `pane`'s review, answered under `token`.
    pub(super) fn ask_review(
        &mut self,
        client: &Client,
        pane: &str,
        token: u64,
        verdict: Option<crate::annotations::Verdict>,
        changed_during_wait: bool,
    ) -> std::io::Result<()> {
        self.room()?;
        let request = client.ask_viewer_review(pane, verdict, changed_during_wait)?;
        self.asks
            .push((request, pane.to_owned(), Ask::Review { token }));
        Ok(())
    }

    /// Write a file for `pane`.
    pub(super) fn write(
        &mut self,
        client: &Client,
        write: &crate::document::ViewerWrite,
    ) -> std::io::Result<()> {
        use crate::document::WritePlace;
        client.command(write.text.len(), || {
            let mut message = serde_json::json!({"type": "viewer.write",
                "requestId": write.id.to_string(), "paneId": write.pane, "text": &*write.text});
            match &write.place {
                WritePlace::Version(version) => message["version"] = version.as_str().into(),
                WritePlace::Again => message["create"] = true.into(),
                WritePlace::New(browse) => {
                    message["create"] = true.into();
                    message["browse"] = serde_json::json!(browse);
                }
            }
            message
        })?;
        self.writes.push((write.id, write.pane.clone()));
        Ok(())
    }

    /// Take the answer to a write.
    fn written(
        &mut self,
        source: SourceToken,
        value: &serde_json::Value,
        out: &mut Vec<Update>,
    ) -> bool {
        let id = value["requestId"].as_str().unwrap_or_default();
        let mut writes = self.writes.iter();
        let Some(index) = writes.position(|(write, _)| write.to_string() == id) else {
            return false;
        };
        let (id, pane) = self.writes.remove(index);
        let text = |name: &str| {
            let text = value[name].as_str().unwrap_or_default();
            text.chars().filter(|c| !c.is_control()).take(256).collect()
        };
        let version: String = text("version");
        let result = match MessageType::of(value) {
            MessageType::ViewerWritten if !version.is_empty() => Ok(version),
            _ => Err(crate::document::WriteFailed {
                code: text("code"),
                error: text("error"),
            }),
        };
        out.push(Update::ViewerWritten(ViewerWritten {
            source,
            pane,
            id,
            result,
        }));
        true
    }

    fn room(&self) -> std::io::Result<()> {
        if self.asks.len() >= MAX_ASKS {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "Too many requests for annotations are under way",
            ));
        }
        Ok(())
    }

    /// Take the answer to an anchor or review request.
    fn answer(
        &mut self,
        source: SourceToken,
        value: &serde_json::Value,
        out: &mut Vec<Update>,
    ) -> bool {
        let Some(index) = value["requestId"]
            .as_str()
            .and_then(|id| self.asks.iter().position(|(request, ..)| request == id))
        else {
            return false;
        };
        let (_, pane, ask) = self.asks.remove(index);
        let failure = || {
            let error: String = value["error"]
                .as_str()
                .unwrap_or("The server did not answer")
                .chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect();
            error
        };
        match (ask, MessageType::of(value)) {
            (Ask::Anchors, MessageType::ViewerAnchored) => {
                let anchors = value["anchors"]
                    .as_array()
                    .filter(|anchors| anchors.len() <= splitty_core::mux::ANNOTATION_COUNT_LIMIT)
                    .and_then(|anchors| {
                        anchors
                            .iter()
                            .map(|anchor| serde_json::from_value(anchor.clone()).ok())
                            .collect::<Option<Vec<_>>>()
                    });
                if let (Some(version), Some(anchors)) = (value["version"].as_str(), anchors) {
                    out.push(Update::ViewerAnchors(ViewerAnchors {
                        source,
                        pane,
                        version: version.chars().take(256).collect(),
                        anchors,
                    }));
                }
            }
            (Ask::Anchors, _) => {}
            (Ask::Review { token }, kind) => {
                let review = match kind {
                    MessageType::ViewerReviewed => {
                        let entries = value["entries"].as_array().and_then(|entries| {
                            entries
                                .iter()
                                .map(|entry| serde_json::from_value(entry.clone()).ok())
                                .collect::<Option<Vec<_>>>()
                        });
                        match (value["text"].as_str(), value["count"].as_u64(), entries) {
                            (Some(text), Some(count), Some(entries)) => {
                                Ok(crate::annotations::Review {
                                    text: text.to_owned(),
                                    count: usize::try_from(count).unwrap_or(usize::MAX),
                                    entries,
                                })
                            }
                            _ => Err("The server's review could not be read".to_owned()),
                        }
                    }
                    _ => Err(failure()),
                };
                out.push(Update::ViewerReview(ViewerReviewed {
                    source,
                    pane,
                    token,
                    version: value["version"]
                        .as_str()
                        .filter(|v| v.len() <= 256)
                        .map(str::to_owned),
                    review,
                }));
            }
        }
        true
    }

    /// Take an answer to one of the reads; other events pass through.
    pub(super) fn event(
        &mut self,
        client: &Client,
        source: SourceToken,
        event: &Event,
        out: &mut Vec<Update>,
    ) {
        if let Some(value) = event
            .json()
            .filter(|value| MessageType::ViewerReviewAnswered.is(value))
        {
            if let (Some(pane), Some(wait_id)) =
                (value["paneId"].as_str(), value["waitId"].as_str())
            {
                out.push(Update::ReviewAnswered(ReviewAnswered {
                    source,
                    pane: pane.chars().take(256).collect(),
                    wait_id: wait_id.chars().take(256).collect(),
                    accepted: value["accepted"] == true,
                }));
            }
            return;
        }
        if let Some(value) = event.json().filter(|value| {
            matches!(
                MessageType::of(value),
                MessageType::ViewerAnchored
                    | MessageType::ViewerReviewed
                    | MessageType::ViewerWritten
                    | MessageType::ViewerFailed
            )
        }) {
            if self.written(source, value, out) || self.answer(source, value, out) {
                return;
            }
        }
        let Some(index) = self
            .reads
            .iter()
            .position(|(_, _, read)| read.answers(event))
        else {
            return;
        };
        let Some(outcome) = self.reads[index].2.settle(client, event) else {
            return;
        };
        let (pane, picture, read) = self.reads.remove(index);
        if let Some(reply) = read.media.as_ref().and_then(|part| part.reply.as_ref()) {
            let _ = reply.try_send(match outcome {
                ReadOutcome::Document(chunk) => Ok((read.size, chunk)),
                ReadOutcome::Failed { code, .. } => Err(code),
                ReadOutcome::Unchanged => Err("invalid".into()),
            });
            return;
        }
        out.push(Update::Viewer(ViewerUpdate {
            source,
            pane,
            picture,
            content: if let Some(changes) = read.changes {
                ViewerContent::Changes {
                    id: changes.id,
                    result: changes_data(changes.target.as_ref(), outcome),
                }
            } else if let Some(browse) = read.browse {
                ViewerContent::Folder {
                    id: browse.id,
                    result: match outcome {
                        ReadOutcome::Document(document) if read.media.is_some() => {
                            Ok(FolderData::Recording {
                                size: read.size,
                                version: document.version().to_owned(),
                            })
                        }
                        other => folder_data(&browse.target, other),
                    },
                }
            } else if let Some(request) = read.html_assets {
                let result = match (outcome, &request.file) {
                    (ReadOutcome::Document(document), None)
                        if document.version().starts_with("a-") =>
                    {
                        Ok(HtmlAsset::Map(Arc::from(document.bytes())))
                    }
                    (ReadOutcome::Document(document), Some(_))
                        if document.version().starts_with("f-") =>
                    {
                        Ok(HtmlAsset::File(Arc::new(document)))
                    }
                    (ReadOutcome::Unchanged, Some(_)) => Ok(HtmlAsset::Unchanged),
                    (ReadOutcome::Failed { code, .. }, _) => Err(code),
                    _ => Err("invalid".into()),
                };
                ViewerContent::HtmlAssets { request, result }
            } else {
                match outcome {
                    ReadOutcome::Document(document) if read.media.is_some() => {
                        ViewerContent::Media {
                            offset: read.media.map_or(0, |p| p.offset),
                            size: read.size,
                            chunk: Arc::new(document),
                        }
                    }
                    ReadOutcome::Document(document) => ViewerContent::Document {
                        version: document.version().to_owned(),
                        bytes: Arc::from(document.bytes()),
                    },
                    ReadOutcome::Unchanged => ViewerContent::Unchanged,
                    ReadOutcome::Failed { code, error } => ViewerContent::Failed { code, error },
                }
            },
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotations::AnchorState;
    use serde_json::json;

    fn owner() -> SourceToken {
        crate::workspace::SourceWorkspace::new(uuid::Uuid::new_v4()).source_token()
    }

    fn asked(asks: Vec<(&str, &str, Ask)>) -> Viewers {
        Viewers {
            asks: asks
                .into_iter()
                .map(|(request, pane, ask)| (request.to_owned(), pane.to_owned(), ask))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn anchors_answer_the_request_for_them() {
        let mut viewers = asked(vec![("r1", "v1", Ask::Anchors)]);
        let mut out = Vec::new();
        let answer = json!({
            "type": "viewer.anchored", "requestId": "r1", "paneId": "v1", "version": "7",
            "futureField": {"x": 1},
            "anchors": [
                {"id": "a1", "state": "general"},
                {"id": "a2", "state": "anchored", "start": 4, "end": 9, "startLine": 2, "endLine": 2},
            ],
        });
        assert!(viewers.answer(owner(), &answer, &mut out));
        let [Update::ViewerAnchors(anchors)] = out.as_slice() else {
            panic!("expected anchors");
        };
        assert_eq!(
            (anchors.pane.as_str(), anchors.version.as_str()),
            ("v1", "7")
        );
        assert_eq!(anchors.anchors.len(), 2);
        assert_eq!(anchors.anchors[1].state, AnchorState::Anchored);
        assert!(viewers.asks.is_empty());
        // An answer nobody asked for passes through.
        assert!(!viewers.answer(owner(), &answer, &mut out));
    }

    #[test]
    fn malformed_anchors_are_dropped() {
        let mut viewers = asked(vec![("r1", "v1", Ask::Anchors)]);
        let mut out = Vec::new();
        let answer = json!({
            "type": "viewer.anchored", "requestId": "r1", "version": "7",
            "anchors": [{"id": "a1", "state": "somewhere"}],
        });
        assert!(viewers.answer(owner(), &answer, &mut out));
        assert!(out.is_empty());
        assert!(viewers.asks.is_empty());
    }

    #[test]
    fn a_write_is_answered_once_and_by_its_own_request() {
        let (first, second) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let mut viewers = Viewers {
            writes: vec![(first, "v1".into()), (second, "v2".into())],
            ..Default::default()
        };
        let mut out = Vec::new();
        let mut take = |answer: serde_json::Value| {
            let is_taken = viewers.written(owner(), &answer, &mut out);
            let written = out.pop().map(|update| match update {
                Update::ViewerWritten(written) => (written.pane, written.id, written.result),
                _ => panic!("another update"),
            });
            assert_eq!(is_taken, written.is_some());
            written
        };
        let other = json!({"type": "viewer.failed", "requestId": "r1", "code": "busy"});
        assert!(take(other).is_none());
        let failed = json!({"type": "viewer.failed", "requestId": second.to_string(),
            "code": "changed", "error": "It\nhas"});
        let failure = crate::document::WriteFailed {
            code: "changed".into(),
            error: "Ithas".into(),
        };
        assert_eq!(take(failed), Some(("v2".into(), second, Err(failure))));
        let written = json!({"type": "viewer.written", "requestId": first.to_string(),
            "version": "f-1"});
        let done = Some(("v1".into(), first, Ok("f-1".into())));
        assert_eq!(take(written.clone()), done);
        assert!(take(written).is_none());
    }

    #[test]
    fn a_review_answers_its_token() {
        let mut viewers = asked(vec![
            ("r1", "v1", Ask::Anchors),
            ("r2", "v1", Ask::Review { token: 5 }),
        ]);
        let mut out = Vec::new();
        let answer = json!({
            "type": "viewer.reviewed", "requestId": "r2", "paneId": "v1", "version": "7",
            "text": "# Review\n", "count": 1, "futureField": [1],
            "entries": [{"id": "a1", "kind": "comment", "body": "Why?"}],
        });
        assert!(viewers.answer(owner(), &answer, &mut out));
        let [Update::ViewerReview(reviewed)] = out.as_slice() else {
            panic!("expected a review");
        };
        assert_eq!(reviewed.token, 5);
        let review = reviewed.review.as_ref().unwrap();
        assert_eq!((review.text.as_str(), review.count), ("# Review\n", 1));
        assert_eq!(review.entries.len(), 1);
        assert_eq!(viewers.asks.len(), 1);
    }

    #[test]
    fn a_failed_review_reports_the_servers_reason() {
        let mut viewers = asked(vec![("r2", "v1", Ask::Review { token: 5 })]);
        let mut out = Vec::new();
        let answer = json!({
            "type": "viewer.failed", "requestId": "r2", "code": "unknown_pane",
            "error": "no such\u{1b} pane",
        });
        assert!(viewers.answer(owner(), &answer, &mut out));
        let [Update::ViewerReview(reviewed)] = out.as_slice() else {
            panic!("expected a review");
        };
        assert_eq!(reviewed.review.as_ref().unwrap_err(), "no such pane");
        // A review without its text is not taken for one.
        let mut viewers = asked(vec![("r3", "v1", Ask::Review { token: 6 })]);
        let mut out = Vec::new();
        let answer =
            json!({"type": "viewer.reviewed", "requestId": "r3", "count": 0, "entries": []});
        assert!(viewers.answer(owner(), &answer, &mut out));
        let [Update::ViewerReview(reviewed)] = out.as_slice() else {
            panic!("expected a review");
        };
        assert!(reviewed.review.is_err());
    }
}

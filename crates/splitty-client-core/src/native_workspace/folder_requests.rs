//! Requests about the entries of a folder pane on one connection
//! (`document::requests`): each is sent once and answered once.
use super::MessageType;
use crate::document::{Answered, UploadPart};
use crate::document::{DocumentRead, FolderAnswer, FolderAsk, FolderRequest, ReadOutcome};
use crate::{Client, Event};
use base64::Engine as _;
use serde_json::{json, Value};
use splitty_core::mux::viewer_path_is_valid;
use splitty_core::protocol::entries::Outcome;
use splitty_core::protocol::tree::Tree;
use std::io;
use tokio::sync::mpsc;
use uuid::Uuid;

/// Under way on one connection at once.
const MAX_WAITING: usize = 16;

#[derive(Default)]
pub(super) struct FolderRequests {
    waiting: Vec<Waiting>,
}

struct Waiting {
    id: String,
    reply: mpsc::Sender<Answered>,
    tree: Option<(DocumentRead, String)>,
}

impl FolderRequests {
    pub(super) fn send(&mut self, client: &Client, request: &FolderRequest) {
        self.waiting.retain(|it| !it.reply.is_closed());
        if let FolderAsk::CancelUpload(id) = &request.ask {
            let id = id.to_string();
            let _ = client.command(0, || json!({"type": "upload_cancel", "requestId": id}));
            return;
        }
        if request.reply.is_closed() {
            return;
        }
        let sent = match self.waiting.len() {
            MAX_WAITING.. => Err(io::ErrorKind::WouldBlock.into()),
            _ => send(client, request),
        };
        match sent {
            Ok(waiting) => self.waiting.push(waiting),
            Err(_) => drop(request.reply.try_send(Err("not_sent".into()))),
        }
    }

    /// Take the answer to one of them; other events pass through.
    pub(super) fn event(&mut self, client: &Client, event: &Event) {
        let Some(value) = event.json() else {
            return;
        };
        let Some(id) = value["requestId"].as_str() else {
            return;
        };
        let Some(index) = self.waiting.iter().position(|it| it.id == id) else {
            return;
        };
        let answer = match &mut self.waiting[index].tree {
            Some((read, directory)) => match read.settle(client, event) {
                None => return,
                Some(outcome) => tree(outcome, directory),
            },
            None => match answer(value) {
                None => return,
                Some(answer) => answer,
            },
        };
        let waiting = self.waiting.remove(index);
        let _ = waiting.reply.try_send(answer);
    }
}

fn send(client: &Client, request: &FolderRequest) -> io::Result<Waiting> {
    let reply = request.reply.clone();
    let id = Uuid::new_v4().to_string();
    match &request.ask {
        FolderAsk::Tree(directory) => {
            let read = client.read_tree(&request.pane, directory)?;
            return Ok(Waiting {
                id: read.request_id().to_owned(),
                reply,
                tree: Some((read, directory.clone())),
            });
        }
        FolderAsk::Arrange(action) => {
            let size = serde_json::to_vec(action).map_or(0, |bytes| bytes.len());
            client.command(size, || {
                json!({"type": "viewer.files", "requestId": id, "paneId": request.pane,
                    "action": action})
            })?;
        }
        FolderAsk::Upload(part) => return upload(client, part, reply),
        FolderAsk::CancelUpload(_) => {}
    }
    Ok(Waiting {
        id,
        reply,
        tree: None,
    })
}

fn upload(
    client: &Client,
    part: &UploadPart,
    reply: mpsc::Sender<Answered>,
) -> io::Result<Waiting> {
    let id = part.id.to_string();
    client.command(part.bytes.len().div_ceil(3), || {
        let data = base64::engine::general_purpose::STANDARD.encode(&part.bytes);
        let mut message = json!({"type": "upload", "requestId": id, "offset": part.offset,
            "data": data});
        if let Some(head) = &part.head {
            message["name"] = json!(head.name);
            message["size"] = json!(head.size);
            message["dir"] = json!(head.directory);
            message["exact"] = json!(head.exact);
        }
        message
    })?;
    Ok(Waiting {
        id,
        reply,
        tree: None,
    })
}

fn tree(outcome: ReadOutcome, directory: &str) -> Answered {
    match outcome {
        ReadOutcome::Document(document) => serde_json::from_slice::<Tree>(document.bytes())
            .ok()
            .filter(|tree| tree.valid_for(directory))
            .map(FolderAnswer::Tree)
            .ok_or_else(|| "invalid".into()),
        ReadOutcome::Failed { code, .. } => Err(code),
        ReadOutcome::Unchanged => Err("invalid".into()),
    }
}

/// None for what answers another kind of request with this ID.
fn answer(value: &Value) -> Option<Answered> {
    let path = |value: &Value| {
        let path = value.as_str().filter(|path| viewer_path_is_valid(path));
        path.map(str::to_owned)
    };
    Some(match MessageType::of(value) {
        MessageType::ViewerFilesDone => serde_json::from_value::<Outcome>(value.clone())
            .ok()
            .filter(is_plain)
            .map(FolderAnswer::Arranged)
            .ok_or_else(|| "invalid".into()),
        MessageType::UploadProgress => match value["received"].as_u64() {
            Some(received) => Ok(FolderAnswer::Received(received)),
            None => Err("invalid".into()),
        },
        MessageType::UploadSaved => match path(&value["path"]) {
            Some(path) => Ok(FolderAnswer::Stored(path)),
            None => Err("invalid".into()),
        },
        MessageType::ViewerFailed | MessageType::UploadFailed => {
            let code = value["code"].as_str().unwrap_or("refused").chars();
            Err(code.filter(|c| !c.is_control()).take(64).collect())
        }
        _ => return None,
    })
}

/// The window shows these paths and sends them back to undo a move.
fn is_plain(outcome: &Outcome) -> bool {
    let done = outcome.done.iter().all(|step| {
        viewer_path_is_valid(&step.to) && step.from.as_deref().is_none_or(viewer_path_is_valid)
    });
    done && outcome
        .failed
        .iter()
        .all(|it| viewer_path_is_valid(&it.path) && it.code.len() <= 64)
}

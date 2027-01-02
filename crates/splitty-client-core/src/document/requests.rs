//! Requests about the entries of a folder pane that one task waits for. The
//! answer goes to its channel, not through the window, so that a transfer runs
//! beside everything else that the window does.
use splitty_core::protocol::entries::{Action, Outcome};
use splitty_core::protocol::tree::Tree;
use splitty_core::protocol::upload::Exact;
use std::sync::Arc;
use tokio::sync::mpsc;
use uuid::Uuid;

/// An answer, or the code of a refusal.
pub type Answered = Result<FolderAnswer, String>;

#[derive(Clone, Debug)]
pub struct FolderRequest {
    /// The pane that shows the folder.
    pub pane: String,
    pub ask: FolderAsk,
    pub reply: mpsc::Sender<Answered>,
}

#[derive(Clone, Debug)]
pub enum FolderAsk {
    /// All that is below this folder.
    Tree(String),
    /// Move, rename or create entries.
    Arrange(Action),
    Upload(UploadPart),
    /// Forget an upload that is not finished. Nothing answers this.
    CancelUpload(Uuid),
}

/// The next part of a file that goes into a folder.
#[derive(Clone)]
pub struct UploadPart {
    pub id: Uuid,
    pub offset: u64,
    pub bytes: Arc<[u8]>,
    /// With the first part alone.
    pub head: Option<Arc<UploadHead>>,
}

#[derive(Clone, Debug)]
pub struct UploadHead {
    pub directory: String,
    pub name: String,
    pub size: u64,
    pub exact: Exact,
}

/// The bytes are in no log.
impl std::fmt::Debug for UploadPart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadPart")
            .field("id", &self.id)
            .field("offset", &self.offset)
            .field("bytes", &self.bytes.len())
            .field("head", &self.head)
            .finish()
    }
}

#[derive(Debug)]
pub enum FolderAnswer {
    Tree(Tree),
    Arranged(Outcome),
    /// So much of the file has arrived.
    Received(u64),
    /// The file is complete, at this path.
    Stored(String),
}

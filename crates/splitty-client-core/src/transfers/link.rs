//! How a job asks the machine of a folder pane.
use super::PART_BYTES;
use crate::document::{Answered, Browse, FolderAnswer, FolderAsk, FolderRead, FolderRequest};
use crate::document::{MediaPosition, Part};
use crate::native_workspace::CommandKind;
use splitty_core::protocol::entries::{Action, Outcome};
use splitty_core::protocol::tree::Tree;
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::sync::mpsc;

type Wait = Pin<Box<dyn Future<Output = ()> + Send>>;

/// The machine of one folder pane.
#[derive(Clone)]
pub struct Link {
    pane: Arc<str>,
    send: Arc<dyn Fn(CommandKind) -> bool + Send + Sync>,
    wait: Arc<dyn Fn(Duration) -> Wait + Send + Sync>,
}

/// A large folder takes its time.
const ANSWER: Duration = Duration::from_secs(45);
/// How long a request that the other side has no room for is repeated.
const RETRIES: u32 = 40;
const RETRY: Duration = Duration::from_millis(100);

/// Whether nothing has been done yet, so that the request can go out again.
fn can_repeat(code: &str) -> bool {
    matches!(code, "busy" | "not_sent")
}

impl Link {
    /// `send` hands a command to the connection of `pane` and says whether it
    /// was taken.
    pub fn new<W>(
        pane: &str,
        send: impl Fn(CommandKind) -> bool + Send + Sync + 'static,
        wait: impl Fn(Duration) -> W + Send + Sync + 'static,
    ) -> Self
    where
        W: Future<Output = ()> + Send + 'static,
    {
        Self {
            pane: pane.into(),
            send: Arc::new(send),
            wait: Arc::new(move |time| Box::pin(wait(time))),
        }
    }

    /// Send without an answer.
    pub(super) fn tell(&self, ask: FolderAsk) {
        let (reply, _) = mpsc::channel(1);
        (self.send)(CommandKind::AskFolder(Box::new(FolderRequest {
            pane: self.pane.to_string(),
            ask,
            reply,
        })));
    }

    async fn answer<T>(&self, mut answers: mpsc::Receiver<Result<T, String>>) -> Result<T, String> {
        tokio::select! {
            answer = answers.recv() => answer.unwrap_or_else(|| Err("disconnected".into())),
            _ = (self.wait)(ANSWER) => Err("timeout".into()),
        }
    }

    /// Repeat what the other side has no room for yet.
    async fn until_taken<T, F>(&self, ask: impl Fn() -> F) -> Result<T, String>
    where
        F: Future<Output = Result<T, String>>,
    {
        for _ in 0..RETRIES {
            match ask().await {
                Err(code) if can_repeat(&code) => (self.wait)(RETRY).await,
                answer => return answer,
            }
        }
        ask().await
    }

    pub(super) async fn ask(&self, ask: FolderAsk) -> Answered {
        self.until_taken(|| async {
            let (reply, answers) = mpsc::channel(1);
            let request = FolderRequest {
                pane: self.pane.to_string(),
                ask: ask.clone(),
                reply,
            };
            if !(self.send)(CommandKind::AskFolder(Box::new(request))) {
                return Err("not_sent".into());
            }
            self.answer(answers).await
        })
        .await
    }

    /// All that is below a folder.
    pub async fn tree(&self, directory: &str) -> Result<Tree, String> {
        match self.ask(FolderAsk::Tree(directory.into())).await? {
            FolderAnswer::Tree(tree) => Ok(tree),
            _ => Err("invalid".into()),
        }
    }

    /// Move, rename or create entries.
    pub async fn arrange(&self, action: Action) -> Result<Outcome, String> {
        match self.ask(FolderAsk::Arrange(action)).await? {
            FolderAnswer::Arranged(outcome) => Ok(outcome),
            _ => Err("invalid".into()),
        }
    }

    /// Part of a file, of `length` bytes at most. After the first one `known`
    /// has the size and version of that.
    pub async fn part(
        &self,
        file: &Browse,
        offset: usize,
        known: Option<(usize, String)>,
        length: usize,
    ) -> Part {
        let (size, version) = known.unzip();
        self.until_taken(|| async {
            let (reply, answers) = mpsc::channel(1);
            let taken = (self.send)(CommandKind::ReadViewer {
                pane: self.pane.to_string(),
                picture: 0,
                html_assets: None,
                if_version: None,
                browse: Some(FolderRead::new(file.clone())),
                media: Some(Box::new(MediaPosition {
                    offset,
                    size: size.unwrap_or_default(),
                    version: version.clone(),
                    range_bytes: Some(length.min(PART_BYTES)),
                    download: true,
                    reply: Some(reply),
                })),
            });
            if !taken {
                return Err("not_sent".into());
            }
            self.answer(answers).await
        })
        .await
    }
}

/// The version of the regular file with this name, none where nothing has it.
/// Something else that has it is `not_a_file`.
pub async fn inspect(link: &Link, file: &Browse) -> Result<Option<String>, String> {
    match link.part(file, 0, None, 0).await {
        Ok((_, part)) => Ok(Some(part.version().to_owned())),
        Err(code) if code == "not_found" => Ok(None),
        Err(code) => Err(code),
    }
}

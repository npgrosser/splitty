//! A reader belongs to the window, connection and file that created it.
//! It can only read that version, independently of navigation and listing reads.
use super::*;
use crate::web_view::media::Player;
use splitty_client_core::document::{Browse, FolderRead, MediaPosition, Part};

#[derive(Clone)]
pub(super) struct Target {
    pub source: SourceToken,
    pub key: PaneKey,
    pub revision: u64,
    pub child: Option<Browse>,
    pub version: Option<String>,
    pub size: usize,
    pub ranged: bool,
}

impl Target {
    pub(super) async fn part(
        &self,
        commands: &Commands,
        offset: usize,
        length: usize,
        download: bool,
        executor: &BackgroundExecutor,
    ) -> Part {
        let (reply, mut rx) = mpsc::channel(1);
        let command = Command::ReadViewer {
            pane: self.key.pane_id().into(),
            picture: 0,
            html_assets: None,
            if_version: None,
            browse: self.child.clone().map(FolderRead::new),
            media: Some(Box::new(MediaPosition {
                offset,
                size: self.size,
                version: self.version.clone(),
                range_bytes: self.ranged.then_some(length),
                download,
                reply: Some(reply),
            })),
        };
        commands
            .try_send(WorkerCommand::new(self.source, command))
            .map_err(|_| "not_sent".to_owned())?;
        tokio::select! {
            result=rx.recv()=>result.unwrap_or_else(||Err("disconnected".into())),
            _=executor.timer(ANSWER_TIMEOUT)=>Err("timeout".into()),
        }
    }

    pub(super) fn live(&self, window: &Workspace) -> bool {
        window
            .viewer_record(&self.key)
            .is_some_and(|(_, source, record)| {
                self.source == source && record.revision == self.revision
            })
    }
}

impl ViewerPane {
    pub(super) fn show_recording(&mut self, name: String, size: usize, version: String) {
        if splitty_client_core::workspace::viewer_media_type(&name).is_none() {
            return;
        }
        self.name = Some(name);
        self.version = Some(version);
        self.original = None;
        self.failure = None;
        self.text = None;
        self.syntax_task = None;
        self.html = false;
        self.show_source = false;
        self.running = None;
        self.choice = Default::default();
        self.shown = Some(Shown::Media(size));
    }
}

impl Workspace {
    pub(super) fn range_target(&self, key: &PaneKey, size: usize) -> Option<Target> {
        let entry = self.viewers.get(key)?;
        let child = match &entry.folder {
            Some(folder) => Some(folder.recording_target()?),
            None => None,
        };
        let target = Target {
            source: entry.source,
            revision: entry.revision,
            key: key.clone(),
            child,
            version: entry.version.clone(),
            size,
            ranged: self.model_for_source(key.source_id())?.ranges_supported(),
        };
        target.live(self).then_some(target)
    }

    pub(super) fn recording(
        &self,
        key: &PaneKey,
        size: usize,
        id: Uuid,
        cx: &mut Context<Self>,
    ) -> Option<Player> {
        let target = self.range_target(key, size)?;
        let entry = self.viewers.get(key)?;
        let mime = splitty_client_core::workspace::viewer_media_type(entry.name.as_deref()?)?;
        target.version.as_ref()?;
        let owner = cx.weak_entity();
        let app = cx.to_async();
        let commands = self.commands.clone();
        Some(Player::new(mime, size, move |offset, length, finish| {
            let (target, owner, commands) = (target.clone(), owner.clone(), commands.clone());
            app.spawn(async move |cx| {
                let live = |cx: &mut AsyncApp| {
                    owner
                        .update(cx, |window, _| {
                            target.live(window)
                                && window
                                    .viewers
                                    .get(&target.key)
                                    .and_then(|v| v.running.as_ref())
                                    .is_some_and(|r| r.id == id)
                        })
                        .unwrap_or(false)
                };
                if !live(cx) {
                    return finish(None);
                }
                let executor = cx.background_executor().clone();
                let read = || target.part(&commands, offset, length, false, &executor);
                let mut result = read().await;
                if matches!(
                    result.as_ref().err().map(String::as_str),
                    Some("busy" | "not_sent")
                ) {
                    executor.timer(Duration::from_millis(150)).await;
                    if !live(cx) {
                        return finish(None);
                    }
                    result = read().await;
                }
                let data = result.as_ref().ok().filter(|(total, chunk)| {
                    *total == size && Some(chunk.version()) == target.version.as_deref() && live(cx)
                });
                finish(data.map(|(_, chunk)| chunk.bytes()));
            })
            .detach();
        }))
    }
}

//! Copy loaded bytes directly. A large file or recording uses an explicit
//! download pinned to the original source, pane, path and version.
use super::*;
use splitty_client_core::native_workspace::{download_dir, download_name};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(in crate::workspace::viewer) struct Download {
    name: String,
    received: usize,
    size: usize,
    _task: Task<()>,
}

fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("Choose a folder for the copy."))?;
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(path)
        .map_err(|error| error.error)?;
    Ok(())
}

/// Ask where a file goes, from the download folder on. Finding that can wait for
/// a disk. None where the user leaves it.
fn ask_where(name: String, cx: &Context<Workspace>) -> Task<Result<Option<PathBuf>, String>> {
    let folder = cx.background_spawn(async { download_dir().unwrap_or_default() });
    cx.spawn(async move |_, cx| {
        let folder = folder.await;
        let choice = cx.update(|cx| cx.prompt_for_new_path(&folder, Some(&name)));
        let choice = choice.await.unwrap_or(Ok(None));
        choice.map_err(|error| error.to_string())
    })
}

impl ViewerPane {
    pub(in crate::workspace::viewer) fn copy_name(&self) -> Option<String> {
        self.original.as_ref()?;
        if self
            .folder
            .as_ref()
            .is_some_and(|folder| !folder.previewing())
        {
            return None;
        }
        let name = self.name.as_deref()?.rsplit('/').next()?;
        Some(download_name(name).unwrap_or_else(|| "download".into()))
    }
}

impl Workspace {
    pub(in crate::workspace::viewer) fn save_copy_button(
        &self,
        key: &PaneKey,
        label: bool,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let entry = self.viewers.get(key)?;
        if entry.original.is_none() {
            if entry.download.is_some() {
                return None;
            }
            let (target, _) = self.download_target(key)?;
            let over = target.size as u64 > splitty_client_core::document::DOWNLOAD_BYTES;
            let key = key.clone();
            return Some(
                Button::new(SharedString::from(format!("download-recording-{key}")))
                    .debug_selector(|| "viewer-download".into())
                    .ghost()
                    .xsmall()
                    .icon(IconName::Download)
                    .when(label, |b| b.label("Download…"))
                    .accessibility_label("Download file")
                    .tooltip(if over {
                        "Downloads are limited to 512 MiB"
                    } else {
                        "Download this file to your computer…"
                    })
                    .disabled(over)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.save_copy(&key, cx);
                    })),
            );
        }
        let key = key.clone();
        Some(
            Button::new(SharedString::from(format!("save-file-{key}")))
                .debug_selector(|| "viewer-save-copy".into())
                .ghost()
                .xsmall()
                .icon(IconName::Download)
                .when(label, |b| b.label("Save a copy…"))
                .accessibility_label("Save a copy on this computer")
                .tooltip("Save a copy on this computer…")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.save_copy(&key, cx);
                })),
        )
    }

    pub(in crate::workspace::viewer) fn save_copy(
        &mut self,
        key: &PaneKey,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = self.viewers.get(key) else {
            return false;
        };
        let Some((bytes, name)) = entry.original.clone().zip(entry.copy_name()) else {
            return self.start_download(key, cx);
        };
        let source = entry.source;
        let choice = ask_where(name, cx);
        cx.spawn(async move |this, cx| {
            let result = match choice.await {
                Ok(Some(target)) => {
                    cx.background_spawn(async move {
                        match publish(&target, &bytes) {
                            Ok(()) => Taken::Saved(target),
                            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                                Taken::Failed("That file already exists. Choose a new name.".into())
                            }
                            Err(error) => Taken::Failed(error.to_string()),
                        }
                    })
                    .await
                }
                Err(error) => Taken::Failed(error),
                Ok(None) => return,
            };
            let _ = this.update(cx, |this, cx| {
                this.note_saved_file(source, "viewer-copy".into(), result, cx)
            });
        })
        .detach();
        true
    }
}

impl Workspace {
    fn download_target(&self, key: &PaneKey) -> Option<(ranges::Target, String)> {
        let entry = self.viewers.get(key)?;
        let (size, path) = match &entry.shown {
            Some(Shown::Media(size)) => (*size, entry.name.clone()?),
            _ => {
                let file = entry.folder.as_ref()?.preview.as_ref()?;
                if !file.regular || file.size <= 8 * 1024 * 1024 {
                    return None;
                }
                (usize::try_from(file.size).ok()?, file.target.path()?)
            }
        };
        let target = self.range_target(key, size)?;
        let name = download_name(path.rsplit('/').next()?).unwrap_or_else(|| "download".into());
        target.ranged.then_some((target, name))
    }

    pub(in crate::workspace::viewer) fn download_progress(
        &self,
        key: &PaneKey,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let download = self.viewers.get(key)?.download.as_ref()?;
        let percent = 100 * download.received / download.size.max(1);
        let key = key.clone();
        Some(
            Button::new(SharedString::from(format!("cancel-file-{key}")))
                .debug_selector(|| "viewer-cancel-download".into())
                .ghost()
                .xsmall()
                .icon(IconName::X)
                .label(format!("{percent}%"))
                .tooltip(SharedString::from(format!(
                    "Cancel download of {}",
                    download.name
                )))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(entry) = this.viewers.get_mut(&key) {
                        entry.download = None;
                        cx.notify();
                    }
                })),
        )
    }

    fn start_download(&mut self, key: &PaneKey, cx: &mut Context<Self>) -> bool {
        let Some((target, name)) = self.download_target(key) else {
            return false;
        };
        let Some(entry) = self.viewers.get_mut(key) else {
            return false;
        };
        if entry.download.is_some()
            || target.size as u64 > splitty_client_core::document::DOWNLOAD_BYTES
        {
            return false;
        }
        let choice = ask_where(name.clone(), cx);
        let commands = self.commands.clone();
        let size = target.size;
        let task = cx.spawn(async move |this, cx| {
            let source = target.source;
            let key = target.key.clone();
            let saved = match choice.await {
                Ok(Some(path)) => Some(stream(target, path, commands, &this, cx).await),
                Ok(None) => None,
                Err(error) => Some(Err(error)),
            };
            let _ = this.update(cx, |window, cx| {
                if let Some(entry) = window.viewers.get_mut(&key) {
                    entry.download = None;
                }
                if let Some(result) = saved {
                    let result = match result {
                        Ok(path) => Taken::Saved(path),
                        Err(error) => Taken::Failed(error),
                    };
                    window.note_saved_file(source, "viewer-download".into(), result, cx);
                }
                cx.notify();
            });
        });
        entry.download = Some(Download {
            name,
            received: 0,
            size,
            _task: task,
        });
        cx.notify();
        true
    }
}

async fn stream(
    mut target: ranges::Target,
    path: PathBuf,
    commands: Commands,
    owner: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
) -> Result<PathBuf, String> {
    let dir = path
        .parent()
        .ok_or("Choose a folder for the download.")?
        .to_owned();
    let mut file = cx
        .background_spawn(async move { tempfile::NamedTempFile::new_in(dir) })
        .await
        .map_err(|e| e.to_string())?;
    let mut at = 0;
    loop {
        if !owner
            .update(cx, |view, _| target.live(view))
            .unwrap_or(false)
        {
            return Err("The connection or viewer changed.".into());
        }
        let (total, chunk) = target
            .part(&commands, at, 1024 * 1024, true, cx.background_executor())
            .await
            .map_err(|code| {
                if code == "changed" {
                    "The file changed during the download."
                } else {
                    "Download interrupted. Try again."
                }
            })?;
        if total != target.size
            || target
                .version
                .as_deref()
                .is_some_and(|v| v != chunk.version())
            || chunk.bytes().len() != (total - at).min(1024 * 1024)
        {
            return Err("The file changed during the download.".into());
        }
        target
            .version
            .get_or_insert_with(|| chunk.version().to_owned());
        at += chunk.bytes().len();
        file = cx
            .background_spawn(async move {
                file.write_all(chunk.bytes())?;
                if at == total {
                    file.as_file().sync_all()?;
                }
                Ok::<_, io::Error>(file)
            })
            .await
            .map_err(|e| e.to_string())?;
        let active = owner
            .update(cx, |view, cx| {
                if !target.live(view) {
                    return false;
                }
                let Some(progress) = view
                    .viewers
                    .get_mut(&target.key)
                    .and_then(|v| v.download.as_mut())
                else {
                    return false;
                };
                progress.received = at;
                cx.notify();
                true
            })
            .unwrap_or(false);
        if !active {
            return Err("Download cancelled.".into());
        }
        if at == total {
            break;
        }
    }
    file.persist_noclobber(&path)
        .map_err(|e| e.error.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::publish;
    use std::fs;

    #[test]
    fn local_copy_publishes_exact_bytes_once_and_leaves_no_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes");
        let bytes = b"\0a\xff\r\n";
        publish(&file, bytes).unwrap();
        assert!(publish(&file, b"different").is_err());
        assert_eq!(fs::read(&file).unwrap(), bytes);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert!(publish(&link, b"different").is_err());
            assert_eq!(fs::read(&file).unwrap(), bytes);
        }
    }
}

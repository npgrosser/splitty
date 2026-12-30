//! Save only bytes already received, even if a different tab or file is
//! selected by the time the native picker returns.
use super::*;
use splitty_client_core::native_workspace::{download_dir, download_name};
use std::{
    io::{self, Write},
    path::Path,
};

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
        entry.original.as_ref()?;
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
            return false;
        };
        let source = entry.source;
        let choice = cx.prompt_for_new_path(&download_dir().unwrap_or_default(), Some(&name));
        cx.spawn(async move |this, cx| {
            let result = match choice.await {
                Ok(Ok(Some(target))) => {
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
                Ok(Err(error)) => Taken::Failed(error.to_string()),
                _ => return,
            };
            let _ = this.update(cx, |this, cx| {
                this.note_saved_file(source, "viewer-copy".into(), result, cx)
            });
        })
        .detach();
        true
    }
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

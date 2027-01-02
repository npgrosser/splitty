//! An open explorer shows a file that was chosen elsewhere, as in the list of
//! the recent files.
use super::*;

impl Workspace {
    /// Shows the file at `path` in the preview of an explorer, with its folder
    /// in the list. Whether the pane is an explorer.
    pub(in crate::workspace) fn reveal_in_folder(
        &mut self,
        key: &PaneKey,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.folder_path(key).is_none() {
            return false;
        }
        let name = path.rsplit('/').next().map(str::to_owned);
        let Some((directory, _)) = parent(path).zip(self.folder_owner(key)) else {
            return true;
        };
        let target = Browse {
            directory: directory.to_owned(),
            name,
        };
        self.use_pane(key, window, cx);
        self.focus.focus(window, cx);
        let Some(entry) = self.viewers.get_mut(key) else {
            return true;
        };
        let Some(folder) = entry.folder.as_mut() else {
            return true;
        };
        let preview = folder.preview.as_ref();
        let is_same = preview.is_some_and(|preview| preview.target == target && preview.regular);
        folder.close_preview();
        if std::mem::take(&mut folder.only_changed) {
            entry.show_changes = false;
        }
        // The file has its row, whatever the list leaves out so far.
        folder.filter = None;
        let name = target.name.as_deref();
        folder.hidden |= name.is_some_and(|name| name.starts_with('.'));
        if folder.directory != target.directory {
            folder.navigate(target.directory.clone());
        }
        folder.chosen.start_at(target.name.as_deref());
        folder.preview = Some(Preview {
            target,
            regular: true,
            size: 0,
            needs_read: true,
            error: None,
            list_in_front: false,
            deleted: false,
        });
        folder.refilter(cx, true);
        let size = folder.selected().map(|row| row.size);
        if let Some((preview, size)) = folder.preview.as_mut().zip(size) {
            preview.size = size;
        }
        if !is_same {
            entry.clear_preview(cx);
        }
        self.sync_viewers(cx);
        cx.notify();
        true
    }
}

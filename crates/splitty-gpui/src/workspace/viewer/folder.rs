//! A directory is an ordinary viewer record. Only this window knows the
//! current location, its history and the file being skimmed.
mod commands;
mod copy;
pub(super) use copy::Download;
mod drag;
pub(crate) use drag::EntryDrag;
mod menu;
mod moves;
pub(in crate::workspace) use moves::{into_folder, Ended};
mod names;
mod out;
mod reveal;
mod selection;
mod transfer;
mod view;

use super::*;
use crate::workspace::recent::Machine;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::PopupMenu;
use splitty_client_core::document::{
    folders::{Entry, Kind as ItemKind, Listing},
    Browse, FolderRead,
};
use splitty_client_core::native_workspace::{ChangesData, FolderData};

use super::changes::{row_target, sign, ChangedFiles};
use names::Purpose;
use splitty_client_core::document::changes::{Mark, Status};

struct Filter {
    input: Entity<InputState>,
    _subscription: Subscription,
}

/// The preview belongs to a path, even when that path has no row in the
/// current listing. Only a different file or an explicit close replaces it.
struct Preview {
    target: Browse,
    regular: bool,
    size: u64,
    needs_read: bool,
    error: Option<&'static str>,
    list_in_front: bool,
    /// Only the last commit has this file.
    deleted: bool,
}

/// What the explorers of a window share.
#[derive(Default)]
pub(in crate::workspace) struct Explorers {
    /// The field for the name of an entry.
    pub(super) naming: Option<names::Naming>,
    /// What takes the last move or new name back.
    undo: Option<moves::Undo>,
    /// The home of the user on each machine that has told it.
    homes: HashMap<Machine, String>,
    lanes: transfer::Lanes,
    /// Where downloads go in a test.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) downloads: Option<std::path::PathBuf>,
}

impl Explorers {
    /// Finds the folder for downloads. That can wait for a disk.
    fn download_dir(&self) -> impl FnOnce() -> std::io::Result<std::path::PathBuf> + Send {
        #[cfg(all(test, feature = "ui-test-support"))]
        let chosen = self.downloads.clone();
        #[cfg(not(all(test, feature = "ui-test-support")))]
        let chosen: Option<std::path::PathBuf> = None;
        move || chosen.map_or_else(splitty_client_core::native_workspace::download_dir, Ok)
    }
}

impl Workspace {
    /// With a folder its service also tells the home of the user there.
    pub(super) fn keep_home(&mut self, source: SourceId, content: &ViewerContent) {
        let list = match content {
            ViewerContent::Folder {
                result: Ok(FolderData::Listing(list)),
                ..
            } => list,
            _ => return,
        };
        if let Some((machine, home)) = self.machine_of(source).zip(list.home.clone()) {
            self.explorers.homes.insert(machine, home);
        }
    }

    /// The home of the user on a machine, once a folder was listed there.
    pub(in crate::workspace) fn home_on(&self, machine: &Machine) -> Option<&str> {
        self.explorers.homes.get(machine).map(String::as_str)
    }
}

pub(super) enum Reply {
    Handled,
    Document(String, Arc<splitty_client_core::document::Document>),
    OpenFile(String),
    Recording(String, usize, String),
}

pub(super) struct Folder {
    directory: String,
    back: VecDeque<String>,
    forward: Vec<String>,
    listing: Option<Arc<Listing>>,
    visible: Vec<usize>,
    selected: Option<usize>,
    preview: Option<Preview>,
    hidden: bool,
    filter: Option<Filter>,
    scroll: UniformListScrollHandle,
    pending: Option<FolderRead>,
    sent: Option<Instant>,
    /// A fast succession of previews can fill the service's read slots.
    /// Retry this selection once after the earlier reads have had time to finish.
    retry_at: Option<Instant>,
    error: Option<&'static str>,
    pub(super) changed: ChangedFiles,
    /// The list holds the changed files at any depth instead of the entries.
    only_changed: bool,
    chosen: selection::Chosen,
    /// These are chosen as soon as a listing has them.
    awaited: Vec<String>,
    /// Whether the open menu is about what is chosen, or about the folder.
    menu_on: bool,
    /// The menu over the list, until it closes.
    menu: Option<WeakEntity<PopupMenu>>,
    hover: drag::Hover,
    transfers: Vec<transfer::Transfer>,
}

#[derive(Clone, Copy)]
enum Action {
    Changed,
    Back,
    Forward,
    Up,
    Refresh,
    Hidden,
    Filter,
    ClosePreview,
    Terminal,
    SwitchView,
    Open,
}

pub(super) fn parent(path: &str) -> Option<&str> {
    let (parent, _) = path.trim_end_matches('/').rsplit_once('/')?;
    Some(if parent.is_empty() { "/" } else { parent })
}

impl Folder {
    pub(super) fn new(directory: &str) -> Self {
        let directory = directory.trim_end_matches('/');
        let mut folder = Self {
            directory: if directory.is_empty() {
                "/".into()
            } else {
                directory.into()
            },
            back: VecDeque::new(),
            forward: Vec::new(),
            listing: None,
            visible: vec![],
            selected: None,
            preview: None,
            hidden: false,
            filter: None,
            scroll: UniformListScrollHandle::new(),
            pending: None,
            sent: None,
            retry_at: None,
            error: None,
            changed: Default::default(),
            only_changed: false,
            chosen: Default::default(),
            awaited: Vec::new(),
            menu_on: false,
            menu: None,
            hover: Default::default(),
            transfers: Vec::new(),
        };
        folder.refresh();
        folder
    }

    /// The rows to choose from.
    fn items(&self) -> Option<&Arc<Listing>> {
        if self.only_changed {
            self.changed.rows.as_ref()
        } else {
            self.listing.as_ref()
        }
    }

    fn selected(&self) -> Option<&Entry> {
        self.items()?.entries.get(self.selected?)
    }

    /// The rows in view with their places in the list.
    fn rows(&self) -> Vec<(usize, &Entry)> {
        let entries = self.items().map_or(&[][..], |list| &list.entries);
        let visible = self.visible.iter();
        visible
            .filter_map(|&index| Some((index, entries.get(index)?)))
            .collect()
    }

    /// The rows that are chosen: several, or that of the preview.
    fn marked(&self) -> Vec<(usize, &Entry)> {
        let mut rows = self.rows();
        rows.retain(|(index, entry)| self.is_marked(*index, &entry.name));
        rows
    }

    /// The row in view that the keys go on from.
    fn at(&self) -> Option<usize> {
        let rows = self.rows();
        let place = |name: &str| rows.iter().position(|(_, entry)| entry.name == name);
        let chosen = self.chosen.at().and_then(place);
        chosen.or_else(|| place(&self.selected()?.name))
    }

    fn is_marked(&self, index: usize, name: &str) -> bool {
        match self.chosen.is_empty() {
            true => self.selected == Some(index),
            false => self.chosen.has(name),
        }
    }

    fn mark(&self, index: usize) -> Option<Mark> {
        let name = &self.items()?.entries.get(index)?.name;
        self.changed.mark(index, name, self.only_changed)
    }

    /// Whether there is a list of what has changed. Outside a repository there
    /// is none.
    fn can_list_changed(&self) -> bool {
        let changed = &self.changed;
        self.only_changed || changed.count().is_some() || changed.error.is_some()
    }

    /// Only the last commit has the file of this row.
    fn is_deleted(&self, index: usize) -> bool {
        self.only_changed && self.mark(index) == Some(Mark::Is(Status::Deleted))
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn chosen_name(&self) -> Option<&str> {
        Some(&self.selected()?.name)
    }

    pub(super) fn directory(&self) -> &str {
        &self.directory
    }

    pub(super) fn shows_deleted(&self) -> bool {
        self.preview.as_ref().is_some_and(|preview| preview.deleted)
    }

    /// Whether the preview is the file as it is, and not a last copy of it.
    pub(super) fn has_current_preview(&self) -> bool {
        let preview = self.preview.as_ref();
        preview.is_some_and(|it| it.deleted || it.regular && it.error.is_none())
    }

    /// The previewed file, once its text has been read.
    pub(super) fn compared(&self) -> Option<Browse> {
        let preview = self.preview.as_ref()?;
        let is_reading = preview.needs_read
            || self
                .pending
                .as_ref()
                .is_some_and(|read| read.target.name.is_some());
        (preview.deleted || !is_reading).then(|| preview.target.clone())
    }

    pub(super) fn reread_preview(&mut self) {
        if let Some(preview) = &mut self.preview {
            preview.needs_read = preview.regular;
        }
    }

    /// The changes of the folder have arrived. The chosen file stays chosen
    /// when others come before it.
    pub(super) fn take_changes(
        &mut self,
        result: Result<ChangesData, String>,
        now: Instant,
        cx: &App,
    ) {
        let chosen = self.selected().map(|item| item.name.clone());
        self.changed.accept(result, now);
        if self.only_changed {
            self.selected = chosen.and_then(|name| {
                let entries = &self.items()?.entries;
                entries.iter().position(|item| item.name == name)
            });
            self.refilter(cx, false);
        }
    }

    pub(super) fn recording_target(&self) -> Option<Browse> {
        Some(self.preview.as_ref()?.target.clone())
    }

    fn previewing(&self) -> bool {
        self.preview.is_some()
    }

    fn request(&mut self, target: Browse) {
        self.sent = None;
        self.retry_at = None;
        self.pending = Some(FolderRead::new(target));
    }

    // One read per pane. A listing superseding a pending file must arrange
    // to read it again after the list, with a new request ID.
    fn list(&mut self, directory: String) {
        self.error = None;
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.target.name.is_some())
        {
            if let Some(preview) = &mut self.preview {
                preview.needs_read = true;
            }
        }
        self.request(Browse {
            directory,
            name: None,
        });
    }

    pub(super) fn refresh(&mut self) {
        if let Some(preview) = &mut self.preview {
            preview.needs_read = preview.regular;
        }
        self.list(self.directory.clone());
    }

    fn navigate(&mut self, directory: String) {
        if self.directory != directory {
            self.visit(directory);
        }
        self.list(self.directory.clone());
    }

    fn visit(&mut self, directory: String) {
        self.forward.clear();
        if self.back.len() >= 64 {
            self.back.pop_front();
        }
        self.back
            .push_back(std::mem::replace(&mut self.directory, directory));
        self.reset_list();
    }

    fn reset_list(&mut self) {
        self.filter = None;
        self.changed = Default::default();
        self.listing = None;
        self.visible.clear();
        self.selected = None;
        self.chosen = Default::default();
        self.awaited.clear();
        self.scroll = UniformListScrollHandle::new();
        if let Some(preview) = &mut self.preview {
            preview.list_in_front = true;
        }
    }

    fn install(&mut self, listing: Arc<Listing>, cx: &App) {
        // Preserve the row by name when a new entry changes its index.
        if !self.only_changed {
            self.selected = self.selected().and_then(|old| {
                listing
                    .entries
                    .iter()
                    .position(|item| item.name == old.name && item.kind == old.kind)
            });
        }
        // An oversized file has no document to supply its current download size.
        if let Some(preview) = self
            .preview
            .as_mut()
            .filter(|p| p.regular && p.target.directory == self.directory)
        {
            if let Some(item) = listing.entries.iter().find(|item| {
                item.kind == ItemKind::File
                    && Some(item.name.as_str()) == preview.target.name.as_deref()
            }) {
                preview.size = item.size;
            }
        }
        self.listing = Some(listing);
        self.changed.want();
        self.choose_awaited(cx);
    }

    /// Filter a new list, and choose in it what has just come.
    fn choose_awaited(&mut self, cx: &App) {
        let awaited = std::mem::take(&mut self.awaited);
        // Otherwise nobody would see what has become of it.
        let is_hidden = |name: &String| name.starts_with('.');
        self.hidden |= !awaited.is_empty() && awaited.iter().all(is_hidden);
        self.refilter(cx, false);
        if awaited.is_empty() || self.only_changed {
            return;
        }
        let rows = self.rows();
        let place = rows
            .iter()
            .position(|(_, entry)| awaited.contains(&entry.name));
        if let Some(place) = place {
            self.scroll.scroll_to_item(place, ScrollStrategy::Nearest);
            self.chosen.these(awaited.iter().map(String::as_str));
        }
    }

    fn refilter(&mut self, cx: &App, reset_scroll: bool) {
        self.visible.clear();
        let Some(listing) = self.items().cloned() else {
            self.selected = None;
            return;
        };
        let term = self
            .filter
            .as_ref()
            .map(|f| f.input.read(cx).value().to_lowercase())
            .unwrap_or_default();
        self.visible
            .extend(listing.entries.iter().enumerate().filter_map(|(i, entry)| {
                ((self.hidden || self.only_changed || !entry.name.starts_with('.'))
                    && (term.is_empty() || entry.name.to_lowercase().contains(&term)))
                .then_some(i)
            }));
        self.selected = self
            .selected
            .filter(|i| self.visible.contains(i))
            .or_else(|| {
                let target = &self.preview.as_ref()?.target;
                self.visible.iter().copied().find(|&index| {
                    let item = &listing.entries[index];
                    item.kind == ItemKind::File
                        && row_target(&self.directory, &item.name).as_ref() == Some(target)
                })
            });
        let mut chosen = std::mem::take(&mut self.chosen);
        let rows: Vec<&str> = self
            .rows()
            .iter()
            .map(|(_, entry)| entry.name.as_str())
            .collect();
        chosen.keep(&rows);
        self.chosen = chosen;
        if reset_scroll {
            self.scroll = UniformListScrollHandle::new();
            if let Some(position) = self.visible.iter().position(|&i| Some(i) == self.selected) {
                self.scroll.scroll_to_item(position, ScrollStrategy::Center);
            }
        }
    }

    fn close_preview(&mut self) {
        self.preview = None;
        self.selected = None;
        self.chosen = Default::default();
        // Escape while refreshing must leave the listing request alive.
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.target.name.is_some())
        {
            self.pending = None;
            self.sent = None;
            self.retry_at = None;
        }
    }

    // Probing a typed location can supersede the first listing. Resume it
    // if the probe leaves us in the current folder.
    fn resume_listing(&mut self) {
        if self.listing.is_none() {
            self.list(self.directory.clone());
        }
    }

    fn fail_pending(&mut self, error: &'static str) {
        if let Some(read) = self.pending.take() {
            self.failed(&read.target, error);
        }
    }

    fn failed(&mut self, target: &Browse, error: &'static str) {
        if target.name.is_some() {
            if let Some(preview) = &mut self.preview {
                preview.error = Some(error);
            }
        } else {
            if target.directory != self.directory {
                self.resume_listing();
                if let Some(preview) = &mut self.preview {
                    preview.list_in_front = true;
                }
            }
            self.error = Some(error);
        }
    }

    pub(super) fn send_pending(
        &mut self,
        key: &PaneKey,
        source: SourceToken,
        version: Option<&str>,
        ranged: bool,
        commands: &Commands,
        cx: &mut Context<Workspace>,
    ) {
        if self.pending.is_none() {
            let Some(preview) = self.preview.as_mut().filter(|p| p.needs_read) else {
                return;
            };
            preview.needs_read = false;
            let target = preview.target.clone();
            self.request(target);
        }
        let read = self.pending.as_ref().expect("pending read");
        let file = read.target.name.is_some();
        let now = cx.background_executor().now();
        if self.retry_at.is_some_and(|at| now < at) {
            return;
        }
        if let Some(at) = self.sent {
            if now.saturating_duration_since(at) >= ANSWER_TIMEOUT {
                self.fail_pending("The host did not answer. Try again.");
                cx.notify();
            }
            return;
        }
        let recording = read
            .target
            .name
            .as_deref()
            .and_then(splitty_client_core::workspace::viewer_media_type)
            .is_some();
        if recording && !ranged {
            self.fail_pending(
                "Use Open in tab to play this recording. Update the host for inline playback.",
            );
            cx.notify();
            return;
        }
        let command = Command::ReadViewer {
            browse: Some(read.clone()),
            html_assets: None,
            media: recording
                .then(|| Box::new(splitty_client_core::document::MediaPosition::inspect(true))),
            pane: key.pane_id().into(),
            picture: 0,
            if_version: version.filter(|_| file).map(str::to_owned),
        };
        if commands
            .try_send(WorkerCommand::new(source, command))
            .is_ok()
        {
            self.sent = Some(now);
        } else {
            self.fail_pending("The host is busy. Try again.");
        }
        cx.notify();
    }
}

impl ViewerPane {
    pub(super) fn accept_folder(
        &mut self,
        id: Uuid,
        result: Result<FolderData, String>,
        cx: &mut Context<Workspace>,
    ) -> Option<Reply> {
        let folder = self.folder.as_mut()?;
        if folder.pending.as_ref()?.id != id {
            return None;
        }
        let target = folder.pending.take()?.target;
        folder.sent = None;
        let file = target.name.is_some();
        let typed = !file && target.directory != folder.directory;
        match result {
            Ok(FolderData::Listing(list)) if !file => {
                if typed {
                    folder.visit(target.directory);
                }
                folder.install(list, cx);
            }
            Ok(FolderData::Recording { size, version }) if file => {
                let preview = folder.preview.as_mut()?;
                preview.error = None;
                preview.size = size as u64;
                return Some(Reply::Recording(target.path()?, size, version));
            }
            Ok(FolderData::Preview(document)) if file => {
                folder.preview.as_mut()?.error = None;
                return Some(Reply::Document(target.path()?, document));
            }
            Ok(FolderData::Unchanged)
                if file
                    && (self.original.is_some() || matches!(self.shown, Some(Shown::Media(_)))) =>
            {
                folder.preview.as_mut()?.error = None;
                // The repository can have changed all the same.
                self.changes.recheck();
            }
            Err(code) if code == "busy" && file && folder.retry_at.is_none() => {
                folder.pending = Some(FolderRead::new(target));
                folder.retry_at = Some(cx.background_executor().now() + REREAD);
            }
            // The location field accepts both files and folders. Only a
            // submitted path can fall back to a normal file open.
            Err(code) if typed && code == "not_a_file" => {
                folder.resume_listing();
                return Some(Reply::OpenFile(target.directory));
            }
            Err(code)
                if code == "not_a_file"
                    && !file
                    && folder.listing.is_none()
                    && folder.preview.is_none()
                    && folder.back.is_empty()
                    && folder.forward.is_empty() =>
            {
                self.folder = None;
                self.folder_rejected = true;
                self.failure = Some("This is not a regular file or folder.".into());
                self.last_read = Some(cx.background_executor().now());
            }
            Err(code) => {
                let error = match code.as_str() {
                    "too_large" => "Over 8 MiB. Choose Download if available or use splitty download in a terminal.",
                    "not_found" if file => "File moved or deleted.",
                    "not_found" if typed => "Entered path not found.",
                    "not_found" => "Folder not found.",
                    "changed" => "The file changed during the read. Try again.",
                    "busy" | "not_sent" => "The host is busy. Try again.",
                    "not_a_file" => "This item is no longer a file or folder.",
                    "invalid" => "The host returned an invalid response.",
                    _ => "Couldn’t read this item. Check its permissions.",
                };
                folder.failed(&target, error);
            }
            _ => folder.failed(&target, "Unexpected folder response."),
        }
        cx.notify();
        Some(Reply::Handled)
    }

    pub(super) fn clear_preview(&mut self, cx: &mut App) {
        self.pictures.forget(cx);
        self.running = None;
        self.choice = Default::default();
        self.name = None;
        self.shown = None;
        self.original = None;
        self.version = None;
        self.syntax_task = None;
        self.syntax = None;
        self.text = None;
        self.selection = Default::default();
        self.lines = None;
        self.passage = None;
        self.unplaced = None;
        self.scroll = UniformListScrollHandle::new();
        self.failure = None;
        self.show_source = false;
        self.changes.reset();
        self._view_events = None;
    }
}

impl Workspace {
    pub(in crate::workspace) fn folder_path(&self, key: &PaneKey) -> Option<&str> {
        Some(&self.viewers.get(key)?.folder.as_ref()?.directory)
    }

    pub(in crate::workspace) fn viewer_directory(&self, key: &PaneKey) -> Option<String> {
        if let Some(directory) = self.folder_path(key) {
            return Some(directory.to_owned());
        }
        let (_, _, record) = self.viewer_record(key)?;
        let picture = self.viewers.get(key)?.pictures.at;
        let file = record.source.files().nth(picture)?;
        parent(file).map(str::to_owned)
    }

    pub(super) fn folder_owner(&self, key: &PaneKey) -> Option<(ScreenKey, SourceToken)> {
        let model = self.selected_model()?;
        let entry = self.viewers.get(key)?;
        let source = entry.source;
        let screen = model.shown_screen_id()?;
        let revision = model
            .snapshot()?
            .panes
            .values()
            .find(|pane| pane.id.as_str() == key.pane_id())?
            .viewer
            .as_ref()?
            .revision;
        (self.destination == Destination::Screens
            && entry.revision == revision
            && model.source_token() == source
            && self.execution_token(key.source_id()) == Some(source)
            && model.screen_for(key.pane_id()) == Some(screen)
            && model
                .displayed_panes()
                .iter()
                .any(|pane| pane == key.pane_id()))
        .then(|| (model.screen_key(screen), source))
    }

    pub(super) fn folder_location(
        &mut self,
        key: &PaneKey,
        path: String,
        directory: bool,
        cx: &mut Context<Self>,
    ) {
        if self.folder_owner(key).is_none() {
            return;
        }
        let Some(folder) = self.viewers.get_mut(key).and_then(|v| v.folder.as_mut()) else {
            return;
        };
        if path == folder.directory {
            folder.refresh();
        } else if directory {
            folder.navigate(path);
        } else {
            // Probe first so an ordinary file path does not enter history.
            folder.list(path);
        }
        self.sync_viewers(cx);
        cx.notify();
    }

    pub(super) fn open_folder_file(
        &mut self,
        key: &PaneKey,
        path: String,
        tab: FileTab,
        cx: &mut Context<Self>,
    ) {
        let Some((screen, source)) = self.folder_owner(key) else {
            return;
        };
        self.presence.wrote();
        self.send_captured(
            source,
            Command::OpenFile {
                tab,
                screen: screen.screen_id().to_owned(),
                pane: key.pane_id().to_owned(),
                path,
            },
            cx,
        );
    }

    fn folder_row(
        &mut self,
        key: &PaneKey,
        index: usize,
        enter: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.folder_owner(key).is_none() {
            return;
        }
        self.use_pane(key, window, cx);
        self.focus.focus(window, cx);
        let Some(entry) = self.viewers.get_mut(key) else {
            return;
        };
        let Some(folder) = entry.folder.as_mut() else {
            return;
        };
        let Some(item) = folder.items().and_then(|list| list.entries.get(index)) else {
            return;
        };
        let Some(target) = row_target(&folder.directory, &item.name) else {
            return;
        };
        let Some(path) = target.path() else {
            return;
        };
        let (kind, size) = (item.kind, item.size);
        let mark = folder.changed.mark(index, &item.name, folder.only_changed);
        // The folder itself knows better which files it has.
        let deleted = folder.only_changed && mark == Some(Mark::Is(Status::Deleted));
        let name = item.name.clone();
        if kind == ItemKind::Folder {
            if enter {
                folder.navigate(path);
            } else {
                folder.selected = Some(index);
                folder.chosen.start_at(Some(&name));
                if let Some(preview) = &mut folder.preview {
                    preview.list_in_front = true;
                }
            }
        } else {
            let regular = kind == ItemKind::File && !deleted;
            let same = folder
                .preview
                .as_ref()
                .is_some_and(|p| p.target == target && p.regular == regular);
            let warning = folder
                .preview
                .as_ref()
                .filter(|_| same)
                .and_then(|p| p.error);
            folder.close_preview();
            folder.selected = Some(index);
            folder.chosen.start_at(Some(&name));
            folder.preview = Some(Preview {
                target,
                regular,
                size,
                needs_read: regular,
                list_in_front: false,
                deleted,
                error: warning
                    .or((!regular && !deleted).then_some("Only regular files can be previewed.")),
            });
            if !same {
                entry.clear_preview(cx);
            } else if deleted {
                entry.changes.recheck();
            }
            // There is nothing else to see of it.
            entry.show_changes |= deleted;
        }
        self.sync_viewers(cx);
        cx.notify();
    }

    fn folder_action(
        &mut self,
        key: &PaneKey,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((screen, source)) = self.folder_owner(key) else {
            return;
        };
        self.use_pane(key, window, cx);
        self.focus.focus(window, cx);
        let Some(entry) = self.viewers.get_mut(key) else {
            return;
        };
        let Some(folder) = entry.folder.as_mut() else {
            return;
        };
        match action {
            Action::Open => {
                let Some(preview) = folder.preview.as_ref().filter(|p| p.regular) else {
                    return;
                };
                if preview.error.is_some() && entry.original.is_some() {
                    return;
                }
                if let Some(path) = preview.target.path() {
                    self.open_folder_file(key, path, FileTab::Beside, cx);
                }
                return;
            }
            Action::SwitchView => {
                if let Some(preview) = &mut folder.preview {
                    preview.list_in_front = !preview.list_in_front;
                }
            }
            Action::Terminal => {
                if folder.listing.is_none() {
                    return;
                }
                let directory = folder.directory.clone();
                return self.send_captured(
                    source,
                    Command::TabInFolder {
                        screen,
                        pane: key.pane_id().to_owned(),
                        directory,
                    },
                    cx,
                );
            }
            Action::Back | Action::Forward => {
                if matches!(action, Action::Back) {
                    let Some(last) = folder.back.pop_back() else {
                        return;
                    };
                    folder
                        .forward
                        .push(std::mem::replace(&mut folder.directory, last));
                } else {
                    let Some(next) = folder.forward.pop() else {
                        return;
                    };
                    folder
                        .back
                        .push_back(std::mem::replace(&mut folder.directory, next));
                }
                folder.reset_list();
                folder.list(folder.directory.clone());
            }
            Action::Up => {
                let Some(next) = parent(&folder.directory) else {
                    return;
                };
                folder.navigate(next.to_owned());
            }
            Action::Refresh => {
                folder.refresh();
                if folder.shows_deleted() {
                    entry.changes.recheck();
                }
            }
            Action::Changed => {
                folder.only_changed = !folder.only_changed;
                // Whoever goes through the changed files wants the changes.
                entry.show_changes = folder.only_changed || folder.shows_deleted();
                folder.selected = None;
                folder.refilter(cx, true);
            }
            Action::ClosePreview => {
                folder.close_preview();
                entry.clear_preview(cx);
            }
            Action::Hidden => {
                folder.hidden = !folder.hidden;
                folder.refilter(cx, true);
            }
            Action::Filter => {
                if folder.filter.take().is_none() {
                    if let Some(preview) = &mut folder.preview {
                        preview.list_in_front = true;
                    }
                    let input =
                        cx.new(|cx| InputState::new(window, cx).placeholder("Filter files"));
                    let pane = key.clone();
                    let subscription = cx.subscribe_in(
                        &input,
                        window,
                        move |this, field, event: &InputEvent, _, cx| {
                            if !matches!(event, InputEvent::Change) {
                                return;
                            }
                            if let Some(entry) = this.viewers.get_mut(&pane) {
                                if let Some(folder) = &mut entry.folder {
                                    if folder.filter.as_ref().is_some_and(|f| &f.input == field) {
                                        folder.refilter(cx, true);
                                        cx.notify();
                                    }
                                }
                            }
                        },
                    );
                    input.update(cx, |input, cx| input.focus(window, cx));
                    folder.filter = Some(Filter {
                        input,
                        _subscription: subscription,
                    });
                }
                folder.refilter(cx, true);
            }
        }
        self.sync_viewers(cx);
        cx.notify();
    }

    pub(in crate::workspace) fn folder_filter_focused(&self, window: &Window, cx: &App) -> bool {
        self.focused_viewer()
            .and_then(|entry| entry.folder.as_ref())
            .and_then(|folder| folder.filter.as_ref())
            .is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// A click with a key held chooses more than one, and leaves the preview.
    fn choose_row(
        &mut self,
        key: &PaneKey,
        index: usize,
        is_range: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.folder_owner(key).is_none() {
            return;
        }
        self.use_pane(key, window, cx);
        self.focus.focus(window, cx);
        let Some(folder) = self.viewers.get_mut(key).and_then(|it| it.folder.as_mut()) else {
            return;
        };
        let mut chosen = std::mem::take(&mut folder.chosen);
        let shown = folder.selected().map(|entry| entry.name.as_str());
        let rows = folder.rows();
        if let Some((_, entry)) = rows.iter().find(|(row, _)| *row == index) {
            if is_range {
                let names: Vec<_> = rows.iter().map(|(_, entry)| entry.name.as_str()).collect();
                chosen.extend(&entry.name, shown, &names);
            } else {
                chosen.toggle(&entry.name, shown);
            }
        }
        folder.chosen = chosen;
        cx.notify();
    }

    /// The keys that choose entries and name them. None where it is another.
    fn choice_key(
        &mut self,
        pane: &PaneKey,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let is_shift = key.modifiers == Modifiers::shift();
        let is_secondary = key.modifiers == Modifiers::secondary_key(cx);
        let plain = key.modifiers == Modifiers::default();
        let folder = self.viewers.get_mut(pane)?.folder.as_mut()?;
        match key.key.as_str() {
            "a" if is_secondary => {
                // The text of a preview comes first, until several are chosen.
                if folder.chosen.is_empty() && self.source_clipboard(pane, true, cx) {
                    return Some(true);
                }
                let folder = self.viewers.get_mut(pane)?.folder.as_mut()?;
                let names: Vec<_> = folder
                    .rows()
                    .iter()
                    .map(|(_, it)| it.name.clone())
                    .collect();
                let names: Vec<_> = names.iter().map(String::as_str).collect();
                folder.chosen.all(&names);
                cx.notify();
            }
            "v" if is_secondary => return Some(self.paste_into_folder(pane, cx)),
            "up" | "down" if is_shift => {
                let rows = folder.rows();
                let last = rows.len().checked_sub(1)?;
                let next = match (folder.at(), key.key.as_str()) {
                    (None, _) => 0,
                    (Some(at), "down") => (at + 1).min(last),
                    (Some(at), _) => at.saturating_sub(1),
                };
                let index = rows[next].0;
                folder.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
                self.choose_row(pane, index, true, window, cx);
            }
            "enter" | "right" if plain && !folder.chosen.is_empty() => {
                let marked = folder.marked();
                match marked.as_slice() {
                    // The row of the preview opens as ever.
                    [(index, _)] if Some(*index) == folder.selected => return None,
                    [(index, _)] => {
                        let index = *index;
                        self.folder_row(pane, index, true, window, cx);
                    }
                    // There is no single way to open several.
                    _ => {}
                }
            }
            "escape" if plain && !folder.chosen.is_empty() => {
                folder.chosen = Default::default();
                cx.notify();
            }
            "f2" if plain => {
                let marked = folder.marked();
                let [(_, entry)] = marked.as_slice() else {
                    return Some(true);
                };
                let name = entry.name.clone();
                let can_rename = !folder.only_changed;
                if can_rename && self.can(pane, splitty_client_core::capability::VIEWER_FILES) {
                    self.name_entry(pane, Purpose::Rename(name), window, cx);
                }
            }
            _ => return None,
        }
        Some(true)
    }

    pub(super) fn folder_key(
        &mut self,
        pane: &PaneKey,
        key: &Keystroke,
        find: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let filtering = self.folder_filter_focused(window, cx);
        let plain = key.modifiers == Modifiers::default();
        if !filtering && !find && self.focus.is_focused(window) {
            if let Some(is_taken) = self.choice_key(pane, key, window, cx) {
                return is_taken;
            }
        }
        let Some(folder) = self
            .viewers
            .get(pane)
            .and_then(|entry| entry.folder.as_ref())
        else {
            return false;
        };
        let action = if find
            || key.key == "escape" && folder.filter.is_some() && (filtering || !folder.previewing())
        {
            Action::Filter
        } else if (filtering && !matches!(key.key.as_str(), "enter" | "down" | "up"))
            || (!filtering && !self.focus.is_focused(window))
        {
            return false;
        } else if key.modifiers == Modifiers::alt() && key.key == "left" {
            Action::Back
        } else if key.modifiers == Modifiers::alt() && key.key == "right" {
            Action::Forward
        } else if plain {
            match key.key.as_str() {
                "up" | "down" | "home" | "end" => {
                    let Some(last) = folder.visible.len().checked_sub(1) else {
                        return false;
                    };
                    let at = folder.at();
                    let next = match key.key.as_str() {
                        "home" => 0,
                        "end" => last,
                        "down" => at.map_or(0, |i| (i + 1).min(last)),
                        _ => at.map_or(last, |i| i.saturating_sub(1)),
                    };
                    folder.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
                    self.folder_row(pane, folder.visible[next], false, window, cx);
                    return true;
                }
                "enter" if folder.selected.is_none() && !folder.visible.is_empty() => {
                    self.folder_row(pane, folder.visible[0], true, window, cx);
                    return true;
                }
                "enter" | "right"
                    if folder
                        .selected()
                        .is_some_and(|item| item.kind == ItemKind::Folder) =>
                {
                    let index = folder.selected.expect("selected folder");
                    self.folder_row(pane, index, true, window, cx);
                    return true;
                }
                "enter" | "right" if folder.selected().is_some() => Action::Open,
                "escape" if folder.previewing() => Action::ClosePreview,
                "backspace" | "left" => Action::Up,
                "f5" => Action::Refresh,
                _ => return false,
            }
        } else {
            return false;
        };
        self.folder_action(pane, action, window, cx);
        true
    }
}

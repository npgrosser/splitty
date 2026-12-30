//! A directory is an ordinary viewer record. Only this window knows the
//! current location, its history and the file being skimmed.
mod copy;
mod view;

use super::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use splitty_client_core::document::{
    folders::{child, Entry, Kind as ItemKind, Listing},
    Browse, FolderRead,
};
use splitty_client_core::native_workspace::FolderData;

struct Filter {
    input: Entity<InputState>,
    _subscription: Subscription,
}

pub(super) struct Folder {
    directory: String,
    back: VecDeque<String>,
    forward: Vec<String>,
    listing: Option<Arc<Listing>>,
    visible: Vec<usize>,
    selected: Option<usize>,
    hidden: bool,
    filter: Option<Filter>,
    scroll: UniformListScrollHandle,
    pending: Option<FolderRead>,
    sent: Option<Instant>,
    /// A fast succession of previews can fill the service's read slots.
    /// Retry this selection once after the earlier reads have had time to finish.
    retry_at: Option<Instant>,
    error: Option<&'static str>,
}

#[derive(Clone, Copy)]
enum Action {
    Back,
    Forward,
    Up,
    Refresh,
    Hidden,
    Filter,
    ClosePreview,
    Terminal,
    Open,
}

fn parent(path: &str) -> Option<&str> {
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
            hidden: false,
            filter: None,
            scroll: UniformListScrollHandle::new(),
            pending: None,
            sent: None,
            retry_at: None,
            error: None,
        };
        folder.refresh();
        folder
    }

    fn selected(&self) -> Option<&Entry> {
        self.listing.as_ref()?.entries.get(self.selected?)
    }

    fn previewing(&self) -> bool {
        self.selected().is_some_and(|e| e.kind != ItemKind::Folder)
    }

    fn request(&mut self, name: Option<String>) {
        self.error = None;
        self.sent = None;
        self.retry_at = None;
        self.pending = Some(FolderRead::new(Browse {
            directory: self.directory.clone(),
            name,
        }));
    }

    pub(super) fn refresh(&mut self) {
        self.listing = None;
        self.visible.clear();
        self.selected = None;
        self.scroll = UniformListScrollHandle::new();
        self.request(None);
    }

    fn navigate(&mut self, directory: String) {
        if self.directory == directory {
            return;
        }
        self.forward.clear();
        if self.back.len() >= 64 {
            self.back.pop_front();
        }
        self.back
            .push_back(std::mem::replace(&mut self.directory, directory));
        self.filter = None;
        self.refresh();
    }

    fn refilter(&mut self, cx: &App) {
        self.visible.clear();
        let Some(listing) = &self.listing else { return };
        let term = self
            .filter
            .as_ref()
            .map(|f| f.input.read(cx).value().to_lowercase())
            .unwrap_or_default();
        self.visible
            .extend(listing.entries.iter().enumerate().filter_map(|(i, entry)| {
                ((self.hidden || !entry.name.starts_with('.'))
                    && (term.is_empty() || entry.name.to_lowercase().contains(&term)))
                .then_some(i)
            }));
        self.scroll = UniformListScrollHandle::new();
        if let Some(position) = self.visible.iter().position(|&i| Some(i) == self.selected) {
            self.scroll.scroll_to_item(position, ScrollStrategy::Center);
        } else {
            self.deselect();
        }
    }

    fn deselect(&mut self) {
        self.selected = None;
        self.pending = None;
        self.error = None;
        self.sent = None;
        self.retry_at = None;
    }

    pub(super) fn send_pending(
        &mut self,
        key: &PaneKey,
        source: SourceToken,
        commands: &Commands,
        cx: &mut Context<Workspace>,
    ) {
        let Some(read) = self.pending.as_ref() else {
            return;
        };
        let now = cx.background_executor().now();
        if self.retry_at.is_some_and(|at| now < at) {
            return;
        }
        if let Some(at) = self.sent {
            if now.saturating_duration_since(at) >= ANSWER_TIMEOUT {
                self.pending = None;
                self.error = Some("The host did not answer. Try again.");
                cx.notify();
            }
            return;
        }
        let command = Command::ReadViewer {
            browse: Some(read.clone()),
            html_assets: None,
            media: None,
            pane: key.pane_id().into(),
            picture: 0,
            if_version: None,
        };
        if commands
            .try_send(WorkerCommand::new(source, command))
            .is_ok()
        {
            self.sent = Some(now);
        } else {
            self.pending = None;
            self.error = Some("The host is busy. Try again.");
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
    ) -> Option<(String, ViewerContent)> {
        let folder = self.folder.as_mut()?;
        if folder.pending.as_ref()?.id != id {
            return None;
        }
        let target = folder.pending.take()?.target;
        folder.sent = None;
        match result {
            Ok(FolderData::Listing(list)) if target.name.is_none() => {
                folder.listing = Some(list);
                folder.refilter(cx);
            }
            Ok(FolderData::Preview(document)) if target.name.is_some() => {
                return Some((
                    target.path()?,
                    ViewerContent::Document {
                        version: document.version().to_owned(),
                        bytes: Arc::from(document.bytes()),
                    },
                ));
            }
            Err(code) if code == "busy" && target.name.is_some() && folder.retry_at.is_none() => {
                folder.pending = Some(FolderRead::new(target));
                folder.retry_at = Some(cx.background_executor().now() + REREAD);
            }
            Err(code) => {
                if code == "not_a_file" && folder.listing.is_none() && folder.back.is_empty() {
                    self.folder = None;
                    self.folder_rejected = true;
                    self.failure = Some("This is not a regular file or folder.".into());
                    self.last_read = Some(cx.background_executor().now());
                } else {
                    folder.error = Some(match code.as_str() {
                        "too_large" => "Over 8 MiB. Use splitty download in a terminal to save it.",
                        "not_found" => "This item no longer exists. Refresh the folder.",
                        "changed" => "The file changed during the read. Try again.",
                        "busy" | "not_sent" => "The host is busy. Try again.",
                        "not_a_file" => {
                            "This item is no longer a file or folder. Refresh the folder."
                        }
                        "invalid" => "The host returned an invalid response.",
                        _ => "Couldn’t read this item. Check its permissions.",
                    });
                }
            }
            _ => folder.error = Some("Unexpected folder response."),
        }
        cx.notify();
        None
    }

    pub(super) fn clear_preview(&mut self, cx: &mut App) {
        self.pictures.forget(cx);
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

    fn folder_owner(&self, key: &PaneKey) -> Option<(ScreenKey, SourceToken)> {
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
        let Some(item) = folder
            .listing
            .as_ref()
            .and_then(|list| list.entries.get(index))
        else {
            return;
        };
        let Some(path) = child(&folder.directory, &item.name) else {
            return;
        };
        let (kind, name) = (item.kind, item.name.clone());
        folder.deselect();
        if kind == ItemKind::Folder && enter {
            folder.navigate(path);
        } else {
            folder.selected = Some(index);
            match kind {
                ItemKind::File => folder.request(Some(name)),
                ItemKind::Other => folder.error = Some("Only regular files can be previewed."),
                ItemKind::Folder => {}
            }
        }
        entry.clear_preview(cx);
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
                let Some(item) = folder.selected() else {
                    return;
                };
                let Some(path) = child(&folder.directory, &item.name) else {
                    return;
                };
                match item.kind {
                    ItemKind::Folder => folder.navigate(path),
                    ItemKind::File => {
                        self.presence.wrote();
                        return self.send_captured(
                            source,
                            Command::OpenFile {
                                new_tab: true,
                                screen: screen.screen_id().to_owned(),
                                pane: key.pane_id().to_owned(),
                                path,
                            },
                            cx,
                        );
                    }
                    ItemKind::Other => return,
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
                folder.filter = None;
                folder.refresh();
            }
            Action::Up => {
                let Some(next) = parent(&folder.directory) else {
                    return;
                };
                folder.navigate(next.to_owned());
            }
            Action::Refresh => folder.refresh(),
            Action::ClosePreview => folder.deselect(),
            Action::Hidden => {
                folder.hidden = !folder.hidden;
                folder.refilter(cx);
            }
            Action::Filter => {
                if folder.filter.take().is_none() {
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
                                        folder.refilter(cx);
                                        if !folder.previewing() {
                                            entry.clear_preview(cx);
                                        }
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
                folder.refilter(cx);
            }
        }
        if !folder.previewing() {
            entry.clear_preview(cx);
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

    pub(super) fn folder_key(
        &mut self,
        pane: &PaneKey,
        key: &Keystroke,
        find: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(folder) = self
            .viewers
            .get(pane)
            .and_then(|entry| entry.folder.as_ref())
        else {
            return false;
        };
        let filtering = self.folder_filter_focused(window, cx);
        let plain = key.modifiers == Modifiers::default();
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
                    let at = folder
                        .visible
                        .iter()
                        .position(|&i| Some(i) == folder.selected);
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
                "enter" | "right" => Action::Open,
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

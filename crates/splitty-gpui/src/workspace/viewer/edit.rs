//! Changing a small text file where it is shown. The user saves, and nothing
//! else does; the service writes only what they have seen (`viewer.write`).
//! Agents change the same files, so the text of the user and that of the file
//! can part: then the user chooses.
//!
//! What is not saved is kept as long as the application runs: with its pane,
//! and where that is closed elsewhere or its Screen goes to another window,
//! by its host and path until a pane shows the file again.
mod colors;
#[cfg(all(test, feature = "ui-test-support"))]
mod tests;
mod view;

use super::*;
use gpui_kit::component::input::{EditorState, InputEvent, InputState, Position, Search, TabSize};
use splitty_client_core::document::{
    Browse, Editable, TextForm, ViewerWrite, WriteFailed, WritePlace, VIEWER_WRITE_LIMIT,
};
use splitty_client_core::hub::machine_of;
use splitty_client_core::native_workspace::ViewerWritten;

/// So long a file that is to be edited may take until a pane shows it.
const OPENS: Duration = Duration::from_secs(15);
/// A draft that another window has not taken by then is told of.
const PARKS: Duration = Duration::from_secs(1);

/// A close that waits for its saves looks so often.
const SAVE_LOOK: Duration = Duration::from_millis(50);

/// A file: its host, none for this computer, and its path there.
type Place = (Option<String>, String);

/// What the user edits in this window.
#[derive(Default)]
pub(in crate::workspace) struct Edits {
    panes: HashMap<PaneKey, Edit>,
    /// Files to edit as soon as a pane shows them.
    wanted: Vec<(Place, Instant)>,
    /// What this window could not keep in a pane, until it was told.
    parked: Vec<(Place, Instant)>,
    new_file: Option<NewFile>,
}

struct Edit {
    place: Place,
    field: Entity<EditorState>,
    form: TextForm,
    /// Some lines of the file end in another way than the first.
    is_mixed: bool,
    /// The version that the text was made from, and the text of that.
    version: String,
    saved: SharedString,
    is_changed: bool,
    agreed: Agreed,
    /// What the last save has replaced. The pane shows it until the next read.
    before: Vec<String>,
    /// The file has become another one, at this version.
    newer: Option<String>,
    /// So often it has, since the text was made from it.
    news: usize,
    saving: Option<Saving>,
    unsure: Option<Unsure>,
    trouble: Option<Trouble>,
    _events: Subscription,
}

/// Whether the user has agreed to lose the text as it is now.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Agreed {
    No,
    /// They are asked, or what was asked about has yet to close.
    Asked,
    /// It closes now.
    Lost,
}

/// This was sent, and no answer has come.
struct Unsure {
    text: SharedString,
    since: Instant,
    /// The file did not hold it. It still can, once a slow service is done.
    is_told: bool,
}

struct Saving {
    id: uuid::Uuid,
    source: SourceToken,
    text: SharedString,
    since: Instant,
    /// The mode ends with it.
    ends: bool,
}

struct Trouble {
    says: String,
    /// The file is not there any more.
    is_gone: bool,
}

impl Trouble {
    fn new(says: impl Into<String>) -> Self {
        Self {
            says: says.into(),
            is_gone: false,
        }
    }

    fn of(failed: &WriteFailed) -> Self {
        let says = match failed.code.as_str() {
            "changed" => "Not saved: the file has changed meanwhile.",
            "not_found" => "Not saved: the file is not there any more.",
            "read_only" => "Not saved: this file may not be written.",
            "no_space" => "Not saved: there is no room left.",
            "too_large" => "Not saved: files above 1 MiB are not edited here.",
            _ if failed.error.is_empty() => "Not saved.",
            _ => "",
        };
        Self {
            says: match says {
                "" => format!("Not saved: {}", hosts::display(&failed.error)),
                says => says.to_owned(),
            },
            is_gone: failed.code == "not_found",
        }
    }
}

/// A file that is about to be made in a shown folder.
struct NewFile {
    pane: PaneKey,
    directory: String,
    input: Entity<InputState>,
    asked: Option<(uuid::Uuid, Browse, Instant)>,
    error: Option<String>,
    _events: Subscription,
}

/// Unsaved text without a pane.
#[derive(Clone)]
struct Draft {
    place: Place,
    form: TextForm,
    version: String,
    saved: SharedString,
    text: SharedString,
    /// This was sent, and no answer had come.
    sent: Option<SharedString>,
    is_asked: bool,
}

/// Those of all windows.
#[derive(Default)]
struct Drafts(Vec<Draft>);

impl gpui_kit::Global for Drafts {}

fn file_name(place: &Place) -> String {
    let name = place.1.rsplit('/').next().unwrap_or(&place.1);
    hosts::display(name)
}

/// “a”, “b” and 2 more files have changes that are not saved.
fn says_unsaved(names: &[String]) -> Option<String> {
    let quoted = |name: &String| format!("“{name}”");
    let have = "changes that are not saved";
    Some(match names {
        [] => return None,
        [one] => format!("{} has {have}.", quoted(one)),
        [one, two] => format!("{} and {} have {have}.", quoted(one), quoted(two)),
        [one, two, more @ ..] => format!(
            "{}, {} and {} more have {have}.",
            quoted(one),
            quoted(two),
            more.len()
        ),
    })
}

/// How the lines of this text are indented, so that new ones are as well.
fn tab_size(text: &str) -> TabSize {
    let indents = text.lines().take(2000).filter_map(|line| {
        let rest = line.trim_start_matches([' ', '\t']);
        let indent = &line[..line.len() - rest.len()];
        (!indent.is_empty() && !rest.is_empty()).then_some(indent)
    });
    let mut least = None;
    for indent in indents {
        if indent.starts_with('\t') {
            return TabSize {
                tab_size: 4,
                hard_tabs: true,
            };
        }
        if indent.len() > 1 {
            least = Some(least.unwrap_or(8).min(indent.len()));
        }
    }
    TabSize {
        tab_size: least.unwrap_or(4),
        hard_tabs: false,
    }
}

impl Edit {
    /// The file holds this at `version`, and the field goes on from there.
    /// See whether all of this is in the file. Until a save is answered, the
    /// file can hold what was sent as well as what was there before.
    fn compares(&mut self, text: &SharedString) {
        let sent = self.saving.as_ref().map(|saving| &saving.text);
        let sent = sent.or(self.unsure.as_ref().map(|unsure| &unsure.text));
        self.is_changed = *text != self.saved || sent.is_some_and(|sent| sent != text);
    }

    fn follows(&mut self, file: &Editable, version: &str) {
        self.version = version.to_owned();
        self.saved = file.text.clone().into();
        (self.form, self.is_mixed) = (file.form, file.is_mixed);
        (self.newer, self.trouble, self.news) = (None, None, 0);
        self.unsure = None;
        self.before.clear();
    }
}

impl Workspace {
    fn place_of(&self, key: &PaneKey) -> Option<Place> {
        // An app that is open on a host has the files of the host.
        let host = self.model_for_source(key.source_id())?.target();
        let host = host.map(machine_of);
        let (_, _, record) = self.viewer_record(key)?;
        match &record.source {
            ViewerSource::File { path, more } if more.is_empty() => {
                Some((host.map(str::to_owned), path.clone()))
            }
            _ => None,
        }
    }

    pub(super) fn is_edited(&self, key: &PaneKey) -> bool {
        self.edits.panes.contains_key(key)
    }

    /// The pane has text that the file does not have yet.
    pub(in crate::workspace) fn is_unsaved(&self, key: &PaneKey) -> bool {
        self.edits
            .panes
            .get(key)
            .is_some_and(|edit| edit.is_changed)
    }

    /// The document in this pane, or the one that it previews, can be edited.
    fn can_edit(&self, key: &PaneKey) -> bool {
        let model = self.model_for_source(key.source_id());
        let Some(entry) = self.viewers.get(key) else {
            return false;
        };
        let bytes = entry.original.as_ref();
        model.is_some_and(|model| model.writes_supported())
            && entry.failure.is_none()
            && entry.text.is_some()
            && entry.pictures.place().is_none()
            && bytes.is_some_and(|bytes| bytes.len() <= VIEWER_WRITE_LIMIT)
    }

    /// The user wants to edit what this pane shows. A file that a folder
    /// previews gets a tab of its own, where nothing else takes its place.
    fn edit_document(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let previewed = self.viewers.get(key).and_then(|entry| {
            entry.folder.as_ref()?;
            entry.name.clone()
        });
        if let Some(path) = previewed {
            self.edit_when_shown(key, path, cx);
        } else if self.start_edit(key, None, window, cx) {
            self.use_pane(key, window, cx);
            self.focus_edit(window, cx);
        }
    }

    /// Open this file beside the folder in `key`, and edit it there.
    fn edit_when_shown(&mut self, key: &PaneKey, path: String, cx: &mut Context<Self>) {
        let Some(model) = self.model_for_source(key.source_id()) else {
            return;
        };
        let host = model.target().map(machine_of);
        let place = (host.map(str::to_owned), path.clone());
        let now = cx.background_executor().now();
        self.edits.wanted.push((place, now));
        self.open_folder_file(key, path, FileTab::Beside, cx);
    }

    fn start_edit(
        &mut self,
        key: &PaneKey,
        draft: Option<Draft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(place) = self.place_of(key).filter(|_| self.can_edit(key)) else {
            return false;
        };
        let ansi = self.appearance.terminal.ansi;
        let muted = self.appearance.muted;
        let Some(entry) = self.viewers.get_mut(key) else {
            return false;
        };
        let (Some(bytes), Some(version)) = (&entry.original, &entry.version) else {
            return false;
        };
        let now = cx.background_executor().now();
        let sent = draft.as_ref().and_then(|draft| draft.sent.clone());
        let file = Editable::of(bytes);
        let is_mixed = file.as_ref().is_ok_and(|file| file.is_mixed);
        let (form, version, saved, text) = match (draft, file) {
            // Also where the file has become something that is no text.
            (Some(draft), _) => (draft.form, draft.version, draft.saved, draft.text),
            (None, Ok(file)) => {
                let text = SharedString::from(file.text);
                (file.form, version.clone(), text.clone(), text)
            }
            (None, Err(reason)) => {
                self.status = reason.reason().into();
                cx.notify();
                return false;
            }
        };
        // Its source is covered by the field, also where it runs.
        (entry.show_source, entry.show_changes) = (true, false);
        let name = place.1.clone();
        let field = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .tab_size(tab_size(&text))
                .soft_wrap(true)
                .language(name)
                .default_value(text.clone());
            state.set_highlighter_factory(colors::factory(ansi, muted), cx);
            state
        });
        let pane = key.clone();
        let events =
            cx.subscribe_in(
                &field,
                window,
                move |this, field, event, window, cx| match event {
                    InputEvent::Change => {
                        if let Some(edit) = this.edits.panes.get_mut(&pane) {
                            edit.compares(&field.read(cx).value());
                            edit.agreed = Agreed::No;
                            cx.notify();
                        }
                    }
                    InputEvent::Focus => this.use_pane(&pane, window, cx),
                    _ => {}
                },
            );
        let mut edit = Edit {
            place,
            field,
            form,
            is_mixed,
            version,
            is_changed: false,
            saved,
            agreed: Agreed::No,
            before: Vec::new(),
            newer: None,
            news: 0,
            saving: None,
            unsure: sent.map(|text| Unsure {
                text,
                since: now,
                is_told: false,
            }),
            trouble: None,
            _events: events,
        };
        edit.compares(&text);
        self.edits.panes.insert(key.clone(), edit);
        if self.viewer_bar.as_ref().is_some_and(|bar| bar.key == *key) {
            self.clear_field(cx);
        }
        self.follow_edit(key, window, cx);
        cx.notify();
        true
    }

    /// Show the document again as it is in the file.
    fn end_edit(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.edits.panes.remove(key).is_none() {
            return;
        }
        if let Some(entry) = self.viewers.get_mut(key) {
            entry.show_source = false;
        }
        self.focus_current(window, cx);
        cx.notify();
    }

    /// The user is done. What is not saved is asked about first.
    fn finish_edit(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edits.panes.get_mut(key) else {
            return;
        };
        if !edit.is_changed {
            return self.end_edit(key, window, cx);
        }
        let text = edit.field.read(cx).value();
        if let Some(saving) = edit.saving.as_mut().filter(|saving| saving.text == text) {
            // They have just saved it.
            saving.ends = true;
            return;
        }
        let detail = says_unsaved(&[file_name(&edit.place)]).unwrap_or_default();
        prompt::set_theme(&self.appearance, cx);
        let answer = window.prompt(PromptLevel::Info, SAVES, Some(&detail), SAVE_ANSWERS, cx);
        let key = key.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await.ok();
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Some(1) => this.end_edit(&key, window, cx),
                Some(2) => this.save_edit(&key, false, true, window, cx),
                _ => {
                    this.focus_edit(window, cx);
                }
            });
        })
        .detach();
    }

    /// Save what the user has changed. With `ends` the mode ends with it.
    fn save_edit(
        &mut self,
        key: &PaneKey,
        over: bool,
        ends: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.send_edit(key, over, ends, cx) && ends {
            self.end_edit(key, window, cx);
        }
    }

    /// Send the text to the file. `over` replaces what the user was told of:
    /// another version, or that the file has gone. False where there is
    /// nothing to save.
    fn send_edit(&mut self, key: &PaneKey, over: bool, ends: bool, cx: &mut Context<Self>) -> bool {
        let now = cx.background_executor().now();
        let source = self
            .model_for_source(key.source_id())
            .map(SourceWorkspace::source_token);
        let is_connected = source.is_some() && self.execution_token(key.source_id()) == source;
        let Some(edit) = self.edits.panes.get_mut(key) else {
            return true;
        };
        if edit.saving.is_some() || (edit.newer.is_some() && !over) {
            return true;
        }
        let is_gone = edit.trouble.as_ref().is_some_and(|it| it.is_gone);
        if !edit.is_changed && !is_gone {
            return false;
        }
        let text = edit.field.read(cx).value();
        let written = edit.form.write(&text);
        let place = match (over, &edit.newer) {
            (true, Some(newer)) => WritePlace::Version(newer.clone()),
            (true, None) if is_gone => WritePlace::Again,
            _ => WritePlace::Version(edit.version.clone()),
        };
        let trouble = if written.len() > VIEWER_WRITE_LIMIT {
            Some("Not saved: files above 1 MiB are not edited here.".to_owned())
        } else if let Some(source) = source.filter(|_| is_connected) {
            let id = uuid::Uuid::new_v4();
            let write = ViewerWrite {
                id,
                pane: key.pane_id().to_owned(),
                text: written.into(),
                place,
            };
            let command = WorkerCommand::new(source, Command::WriteViewer(write));
            match self.commands.try_send(command) {
                Ok(()) => {
                    edit.saving = Some(Saving {
                        id,
                        source,
                        text,
                        since: now,
                        ends,
                    });
                    None
                }
                Err(error) => Some(format!("Not saved: {error}")),
            }
        } else {
            Some("Not saved: the host is not connected. Your text stays here.".to_owned())
        };
        edit.trouble = trouble.map(Trouble::new);
        cx.notify();
        true
    }

    /// What has become of a save, or of a new file.
    pub(in crate::workspace) fn viewer_written(
        &mut self,
        written: ViewerWritten,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.new_file_made(&written, cx) {
            return;
        }
        let mut edits = self.edits.panes.iter_mut();
        let Some((key, edit)) = edits.find(|(_, edit)| {
            let saving = edit.saving.as_ref();
            saving.is_some_and(|saving| saving.id == written.id)
        }) else {
            return;
        };
        let key = key.clone();
        let saving = edit.saving.take().expect("found by it");
        let has_ended = match &written.result {
            Ok(version) => {
                let replaced = std::mem::replace(&mut edit.version, version.clone());
                edit.before = edit.newer.take().into_iter().chain([replaced]).collect();
                // It says what has become of an earlier one as well.
                (edit.news, edit.unsure) = (0, None);
                edit.saved = saving.text;
                edit.compares(&edit.field.read(cx).value());
                (edit.trouble, edit.is_mixed) = (None, false);
                saving.ends && !edit.is_changed
            }
            Err(failed) => {
                edit.compares(&edit.field.read(cx).value());
                edit.trouble = Some(Trouble::of(failed));
                false
            }
        };
        // What is there now is read at once.
        if let Some(entry) = self.viewers.get_mut(&key) {
            (entry.reading, entry.last_read) = (false, None);
        }
        if has_ended {
            self.end_edit(&key, window, cx);
        }
        self.sync_viewers(cx);
        cx.notify();
    }

    /// The user gives up their text for what the file holds now.
    fn take_file(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some((entry, edit)) = self.viewers.get(key).zip(self.edits.panes.get_mut(key)) else {
            return;
        };
        let (Some(bytes), Some(version)) = (&entry.original, &entry.version) else {
            return;
        };
        let file = match Editable::of(bytes) {
            Ok(file) => file,
            Err(reason) => {
                self.status = format!("{}. Your text stays here.", reason.reason());
                return cx.notify();
            }
        };
        let cursor = edit.field.read(cx).cursor_position();
        edit.field.update(cx, |field, cx| {
            let has_keyboard = field.focus_handle(cx).is_focused(window);
            field.set_value(file.text.clone(), window, cx);
            if has_keyboard {
                field.set_cursor_position(cursor, window, cx);
            }
        });
        edit.follows(&file, version);
        edit.is_changed = false;
        cx.notify();
    }

    /// See what the file has become since the text was made from it.
    fn follow_edit(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let token = self
            .model_for_source(key.source_id())
            .map(SourceWorkspace::source_token);
        let Some((entry, edit)) = self.viewers.get(key).zip(self.edits.panes.get_mut(key)) else {
            return;
        };
        if let Some(saving) = &edit.saving {
            let is_lost = Some(saving.source) != token;
            if !is_lost && now.saturating_duration_since(saving.since) < ANSWER_TIMEOUT {
                return;
            }
            edit.unsure = Some(Unsure {
                text: saving.text.clone(),
                since: now,
                is_told: false,
            });
            edit.saving = None;
            edit.trouble = Some(Trouble::new(
                "No answer has come to the save. Looking at the file…",
            ));
            cx.notify();
        }
        let (Some(bytes), Some(version)) = (&entry.original, &entry.version) else {
            return;
        };
        let is_known = *version == edit.version
            || edit.before.contains(version)
            || edit.newer.as_ref() == Some(version);
        // Only what was read after that says anything.
        let is_early = entry.reading || entry.last_read.is_none();
        let is_early = |unsure: &Unsure| is_early || entry.last_read < Some(unsure.since);
        if edit
            .unsure
            .as_ref()
            .is_some_and(|it| !it.is_told && is_early(it))
        {
            return;
        }
        if let Some(unsure) = edit.unsure.as_mut().filter(|it| !it.is_told || !is_known) {
            let was_written = **bytes == *edit.form.write(&unsure.text).as_bytes();
            if was_written {
                (edit.version, edit.saved) = (version.clone(), unsure.text.clone());
                (edit.newer, edit.news, edit.is_mixed) = (None, 0, false);
                (edit.trouble, edit.unsure) = (None, None);
                edit.before.clear();
            } else if !unsure.is_told {
                unsure.is_told = true;
                edit.trouble = (*version == edit.version)
                    .then(|| Trouble::new("Not saved: the connection was lost. Save it again."));
            }
            // They may have gone on writing since.
            edit.compares(&edit.field.read(cx).value());
            cx.notify();
            if was_written {
                return;
            }
        }
        if is_known {
            return;
        }
        let text = edit.field.read(cx).value();
        match Editable::of(bytes) {
            // Somebody has written the same, or this window has.
            Ok(file) if file.text == *text => {
                edit.follows(&file, version);
                edit.is_changed = false;
            }
            Ok(_) if !edit.is_changed => return self.take_file(key, window, cx),
            _ => {
                edit.news += 1;
                edit.newer = Some(version.clone());
                edit.trouble = None;
            }
        }
        cx.notify();
    }

    /// Keep what is edited with what is shown: each time the window has taken
    /// its updates.
    pub(in crate::workspace) fn sync_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_drafts = |cx: &App| {
            let drafts = cx.try_global::<Drafts>();
            drafts.is_some_and(|drafts| !drafts.0.is_empty())
        };
        let edits = &self.edits;
        if edits.panes.is_empty()
            && edits.wanted.is_empty()
            && edits.parked.is_empty()
            && edits.new_file.is_none()
            && !has_drafts(cx)
        {
            return;
        }
        let now = cx.background_executor().now();
        for key in self.edits.panes.keys().cloned().collect::<Vec<_>>() {
            let model = self.model_for_source(key.source_id());
            let is_there = model.is_some_and(|model| model.screen_for(key.pane_id()).is_some());
            let place = self.place_of(&key);
            let edited = &self.edits.panes[&key].place;
            // While its Screen has yet to come, nobody knows what it shows.
            if is_there && place.as_ref().is_none_or(|place| place == edited) {
                self.follow_edit(&key, window, cx);
            } else {
                self.park_edit(&key, cx);
            }
        }
        self.follow_new_file(now, cx);
        let waits = |since: &Instant| now.saturating_duration_since(*since) < OPENS;
        self.edits.wanted.retain(|(_, since)| waits(since));
        if !self.edits.wanted.is_empty() || has_drafts(cx) {
            self.edit_what_waits(window, cx);
        }
        let is_due = |since: &Instant| now.saturating_duration_since(*since) >= PARKS;
        for (place, _) in self.edits.parked.extract_if(.., |(_, since)| is_due(since)) {
            let drafts = cx.try_global::<Drafts>();
            let is_left = drafts.is_some_and(|all| all.0.iter().any(|it| it.place == place));
            if is_left {
                self.status = format!(
                    "{} was closed with changes that are not saved. They are back when you open it \
                     again.",
                    file_name(&place)
                );
                cx.notify();
            }
        }
    }

    /// Edit the shown files that the user has opened for that, and those with
    /// text that had no pane.
    fn edit_what_waits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown: Vec<PaneKey> = self
            .viewers
            .iter()
            .filter(|(key, entry)| {
                entry.folder.is_none() && entry.original.is_some() && !self.is_edited(key)
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in shown {
            let Some(place) = self.place_of(&key).filter(|_| self.can_edit(&key)) else {
                continue;
            };
            let drafts = &cx.default_global::<Drafts>().0;
            let draft = drafts.iter().find(|draft| draft.place == place).cloned();
            let mut wanted = self.edits.wanted.iter();
            let wanted = wanted.position(|(wanted, _)| *wanted == place);
            if let Some(at) = wanted {
                self.edits.wanted.remove(at);
            }
            if draft.is_none() && wanted.is_none() {
                continue;
            }
            let was_kept = draft.is_some();
            if !self.start_edit(&key, draft, window, cx) {
                continue;
            }
            let drafts = &mut cx.default_global::<Drafts>().0;
            if let Some(at) = drafts.iter().position(|it| was_kept && it.place == place) {
                drafts.remove(at);
            }
            if wanted.is_some() {
                self.use_pane(&key, window, cx);
                self.focus_edit(window, cx);
            }
        }
    }

    /// Its pane has gone. Text that is not saved stays with the application.
    fn park_edit(&mut self, key: &PaneKey, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(edit) = self.edits.panes.remove(key) else {
            return;
        };
        if let Some(entry) = self.viewers.get_mut(key) {
            entry.show_source = false;
        }
        if !edit.is_changed || edit.agreed == Agreed::Lost {
            return;
        }
        let sent = edit.saving.map(|saving| saving.text);
        let draft = Draft {
            place: edit.place.clone(),
            form: edit.form,
            version: edit.version,
            saved: edit.saved,
            text: edit.field.read(cx).value(),
            sent: sent.or(edit.unsure.map(|unsure| unsure.text)),
            is_asked: false,
        };
        cx.default_global::<Drafts>().0.push(draft);
        self.edits.parked.push((edit.place, now));
        cx.notify();
    }

    /// The window goes, and what it holds goes to another one.
    pub(in crate::workspace) fn park_edits(&mut self, cx: &mut Context<Self>) {
        for key in self.edits.panes.keys().cloned().collect::<Vec<_>>() {
            self.park_edit(&key, cx);
        }
    }

    /// The edited panes that close with this.
    fn edits_in(&self, plan: &ClosePlan) -> Vec<PaneKey> {
        let source = plan.source_token().map(|source| source.source_id());
        let is_in = |key: &PaneKey| match &plan.target {
            CloseTarget::Window => true,
            CloseTarget::Pane { pane, .. } => {
                Some(key.source_id()) == source && key.pane_id() == pane
            }
            CloseTarget::Screen { screen } => {
                Some(key.source_id()) == source
                    && self
                        .model_for_source(key.source_id())
                        .and_then(|model| model.screen_for(key.pane_id()))
                        == Some(screen)
            }
        };
        let panes = self.edits.panes.keys();
        panes.filter(|key| is_in(key)).cloned().collect()
    }

    /// What is lost with these closes, in a sentence. The end of the
    /// application takes the other windows along.
    pub(in crate::workspace) fn unsaved_with<'a>(
        &self,
        plans: impl IntoIterator<Item = &'a ClosePlan>,
        cx: &Context<Self>,
    ) -> Option<Unsaved> {
        self.unsaved_in(plans, false, cx)
    }

    /// What of it they have written since they were asked about the rest.
    pub(in crate::workspace) fn edits_since(
        &self,
        plan: &ClosePlan,
        cx: &Context<Self>,
    ) -> Option<Unsaved> {
        self.unsaved_in([plan], true, cx)
    }

    fn unsaved_in<'a>(
        &self,
        plans: impl IntoIterator<Item = &'a ClosePlan>,
        is_new: bool,
        cx: &Context<Self>,
    ) -> Option<Unsaved> {
        let (mut names, mut saves, mut has_draft) = (Vec::new(), Vec::new(), false);
        let mut adds = |this: &Self, view: WeakEntity<Self>, key: PaneKey| {
            let edit = this.edits.panes.get(&key);
            let counts = |edit: &&Edit| edit.is_changed && !(is_new && edit.agreed != Agreed::No);
            if let Some(edit) = edit.filter(counts) {
                names.push(file_name(&edit.place));
                saves.push((view, key));
            }
        };
        for plan in plans {
            for key in self.edits_in(plan) {
                adds(self, cx.weak_entity(), key);
            }
            if plan.target != CloseTarget::Window {
                continue;
            }
            for other in crate::windows::Windows::views(cx) {
                if other.entity_id() != cx.entity_id() {
                    let view = other.read(cx);
                    for key in view.edits.panes.keys() {
                        adds(view, other.downgrade(), key.clone());
                    }
                }
            }
            has_draft = true;
        }
        let drafts = cx.try_global::<Drafts>().filter(|_| has_draft);
        let drafts = drafts.map(|drafts| {
            let drafts = drafts.0.iter();
            let drafts = drafts.filter(|draft| !(is_new && draft.is_asked));
            drafts.map(|draft| file_name(&draft.place))
        });
        let drafts = drafts.into_iter().flatten().collect::<Vec<_>>();
        if !drafts.is_empty() {
            // Only a pane can save.
            saves.clear();
            names.extend(drafts);
        }
        names.sort();
        names.dedup();
        says_unsaved(&names).map(|says| Unsaved { says, saves })
    }

    /// Nobody knows yet what has become of the save in this pane.
    fn awaits_save(&self, key: &PaneKey, now: Instant) -> bool {
        let is_recent = |since: Instant| now.saturating_duration_since(since) < REREAD * 3;
        self.edits.panes.get(key).is_some_and(|edit| {
            let unsure = edit.unsure.as_ref();
            edit.saving.is_some() || unsure.is_some_and(|it| !it.is_told && is_recent(it.since))
        })
    }

    /// The question that is about to be asked names all that is not saved. What
    /// they write from now on is not meant by its answer.
    pub(in crate::workspace) fn asks_about_edits(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = &self.pending_close else {
            return;
        };
        if pending.plan.target == CloseTarget::Window {
            return self.asks_about_all_edits(cx);
        }
        let plans = std::iter::once(&pending.plan).chain(&pending.queued);
        for key in plans
            .flat_map(|plan| self.edits_in(plan))
            .collect::<Vec<_>>()
        {
            if let Some(edit) = self.edits.panes.get_mut(&key) {
                edit.agreed = Agreed::Asked;
            }
        }
    }

    fn asks_about_all_edits(&mut self, cx: &mut Context<Self>) {
        let asks = |view: &mut Self| {
            let edits = view.edits.panes.values_mut();
            edits.for_each(|edit| edit.agreed = Agreed::Asked);
        };
        asks(self);
        for view in crate::windows::Windows::views(cx) {
            if view.entity_id() != cx.entity_id() {
                view.update(cx, |view, _| asks(view));
            }
        }
        if cx.has_global::<Drafts>() {
            let drafts = cx.global_mut::<Drafts>().0.iter_mut();
            drafts.for_each(|draft| draft.is_asked = true);
        }
    }

    /// This closes now with what they were asked about, or stays open after all.
    pub(in crate::workspace) fn give_up_edits(&mut self, plan: &ClosePlan, closes: bool) {
        for key in self.edits_in(plan) {
            if let Some(edit) = self.edits.panes.get_mut(&key) {
                edit.agreed = match closes && edit.agreed == Agreed::Asked {
                    true => Agreed::Lost,
                    false => Agreed::No,
                };
            }
        }
    }

    /// Ask before the application ends without its service, or starts again.
    /// `ends` does that once they have agreed. False where nothing is lost.
    pub(in crate::workspace) fn asks_before_end(
        &mut self,
        ends: fn(&mut Self, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let whole = ClosePlan::startup_window(0);
        let Some(mut unsaved) = self.unsaved_with([&whole], cx) else {
            return false;
        };
        // Nobody is left who could save them.
        unsaved.saves.clear();
        let (title, answers) = unsaved.question();
        self.asks_about_all_edits(cx);
        prompt::set_theme(&self.appearance, cx);
        let answer = window.prompt(
            PromptLevel::Warning,
            title,
            Some(&unsaved.says),
            answers,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() != Some(1) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                match this.edits_since(&whole, cx) {
                    Some(left) => this.status = format!("Not closed: {}", left.says),
                    None => ends(this, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
        true
    }

    pub(in crate::workspace) fn edit_has_keyboard(&self, window: &Window, cx: &App) -> bool {
        let Some(key) = self.focused_viewer_key() else {
            return false;
        };
        let new_file = self.edits.new_file.as_ref().filter(|it| it.pane == key);
        let edit = self.edits.panes.get(&key);
        // The panel that searches the text is a part of the field.
        edit.is_some_and(|edit| edit.field.focus_handle(cx).contains_focused(window, cx))
            || new_file.is_some_and(|it| it.input.focus_handle(cx).is_focused(window))
    }

    fn focused_viewer_key(&self) -> Option<PaneKey> {
        let model = self.selected_model()?;
        Some(model.pane_key(model.focused_pane()?))
    }

    /// The text of a pane that is being edited, as it is now.
    pub(super) fn edited_text(&self, key: &PaneKey, cx: &App) -> Option<Arc<str>> {
        let edit = self.edits.panes.get(key)?;
        Some(Arc::from(edit.field.read(cx).value().to_string()))
    }

    /// Put the cursor at the beginning of a line, from 0. The keyboard stays in
    /// the pane that has it.
    pub(super) fn edit_line(
        &mut self,
        key: &PaneKey,
        line: usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        let is_focused = self.focused_viewer_key().as_ref() == Some(key);
        let Some(edit) = self.edits.panes.get(key) else {
            return;
        };
        let keyboard = window.focused(cx).filter(|_| !is_focused);
        edit.field.update(cx, |field, cx| {
            let line = u32::try_from(line).unwrap_or(u32::MAX);
            field.set_cursor_position(Position::new(line, 0), window, cx)
        });
        if let Some(keyboard) = keyboard {
            keyboard.focus(window, cx);
        }
    }

    /// Give the keyboard to the text of the focused pane. False without one.
    pub(in crate::workspace) fn focus_edit(&self, window: &mut Window, cx: &mut App) -> bool {
        let edit = self
            .focused_viewer_key()
            .and_then(|key| self.edits.panes.get(&key));
        if let Some(edit) = edit {
            edit.field.update(cx, |field, cx| field.focus(window, cx));
        }
        edit.is_some()
    }

    /// A key for the pane with an edited text. Some(false) leaves it to the
    /// field, and none to the document.
    pub(super) fn edit_key(
        &mut self,
        pane: &PaneKey,
        key: &Keystroke,
        (is_primary, finds): (bool, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let new_file = self.edits.new_file.as_ref().filter(|it| it.pane == *pane);
        if new_file.is_some_and(|it| it.input.focus_handle(cx).is_focused(window)) {
            if key.key == "escape" {
                self.edits.new_file = None;
                self.focus_current(window, cx);
                cx.notify();
                return Some(true);
            }
            return Some(false);
        }
        if !self.is_edited(pane) {
            return None;
        }
        if is_primary && key.key == "s" {
            self.save_edit(pane, false, false, window, cx);
            return Some(true);
        }
        if finds && !(is_primary && key.key == "f") {
            self.focus_edit(window, cx);
            window.dispatch_action(Box::new(Search), cx);
            return Some(true);
        }
        Some(false)
    }

    /// Ask for the name of a new file in the folder that `key` shows.
    pub(super) fn name_new_file(
        &mut self,
        key: &PaneKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_open = self.edits.new_file.take().is_some_and(|it| it.pane == *key);
        let directory = self.folder_path(key).map(str::to_owned);
        let Some(directory) = directory.filter(|_| !is_open) else {
            self.focus_current(window, cx);
            return cx.notify();
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Name of the new file"));
        let events = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            InputEvent::PressEnter { .. } => this.make_new_file(cx),
            InputEvent::Change => {
                if let Some(new_file) = &mut this.edits.new_file {
                    new_file.error = None;
                    cx.notify();
                }
            }
            _ => {}
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.edits.new_file = Some(NewFile {
            pane: key.clone(),
            directory,
            input,
            asked: None,
            error: None,
            _events: events,
        });
        cx.notify();
    }

    fn make_new_file(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(new_file) = &self.edits.new_file else {
            return;
        };
        let name = new_file.input.read(cx).value().trim().to_owned();
        if new_file.asked.is_some() || name.is_empty() {
            return;
        }
        let target = Browse {
            directory: new_file.directory.clone(),
            name: Some(name),
        };
        let key = new_file.pane.clone();
        let source = self
            .model_for_source(key.source_id())
            .map(SourceWorkspace::source_token)
            .filter(|source| self.execution_token(key.source_id()) == Some(*source));
        let id = uuid::Uuid::new_v4();
        let sent = if target.path().is_none() {
            Err("This name does not work here".to_owned())
        } else if let Some(source) = source {
            let write = ViewerWrite {
                id,
                pane: key.pane_id().to_owned(),
                text: "".into(),
                place: WritePlace::New(target.clone()),
            };
            let command = WorkerCommand::new(source, Command::WriteViewer(write));
            self.commands.try_send(command).map_err(|it| it.to_string())
        } else {
            Err("The host is not connected".to_owned())
        };
        if let Some(new_file) = &mut self.edits.new_file {
            match sent {
                Ok(()) => new_file.asked = Some((id, target, now)),
                Err(error) => new_file.error = Some(error),
            }
        }
        cx.notify();
    }

    /// The answer to a new file. It is edited at once.
    fn new_file_made(&mut self, written: &ViewerWritten, cx: &mut Context<Self>) -> bool {
        let asked = |new_file: &NewFile| {
            let asked = new_file.asked.as_ref();
            asked.is_some_and(|(id, ..)| *id == written.id)
        };
        let Some(new_file) = self.edits.new_file.as_mut().filter(|it| asked(it)) else {
            return false;
        };
        let (_, target, _) = new_file.asked.take().expect("just seen");
        match (&written.result, target.path()) {
            (Ok(_), Some(path)) => {
                let key = new_file.pane.clone();
                self.edits.new_file = None;
                if let Some(folder) = self.viewers.get_mut(&key).and_then(|it| it.folder.as_mut()) {
                    folder.refresh();
                }
                self.edit_when_shown(&key, path, cx);
                self.sync_viewers(cx);
            }
            (Err(failed), _) => {
                new_file.error = Some(match failed.code.as_str() {
                    "exists" => "There is something with this name already".into(),
                    "read_only" => "No files can be made in this folder".into(),
                    "invalid" => "This name does not work here".into(),
                    _ if failed.error.is_empty() => "The file was not made".into(),
                    _ => hosts::display(&failed.error),
                });
            }
            _ => {}
        }
        cx.notify();
        true
    }

    /// The field for the name goes with its folder, and waits only so long.
    fn follow_new_file(&mut self, now: Instant, cx: &mut Context<Self>) {
        let Some(new_file) = &self.edits.new_file else {
            return;
        };
        if self.folder_path(&new_file.pane) != Some(&new_file.directory) {
            self.edits.new_file = None;
            return cx.notify();
        }
        let Some(new_file) = &mut self.edits.new_file else {
            return;
        };
        let since = new_file.asked.as_ref().map(|(.., since)| *since);
        if since.is_some_and(|since| now.saturating_duration_since(since) >= ANSWER_TIMEOUT) {
            new_file.asked = None;
            new_file.error = Some("No answer has come. Refresh the folder to see".into());
            cx.notify();
        }
    }
}

/// The question where nothing but unsaved text is lost.
const SAVES: &str = "Save your changes?";
const CLOSES_UNSAVED: &str = "Close without saving?";
/// Cancel comes first and the one that loses nothing last, as Enter takes it.
pub(in crate::workspace) const SAVE_ANSWERS: &[&str] = &["Cancel", "Don’t save", "Save"];

/// A pane with changes that are not saved, and its window.
pub(in crate::workspace) type SaveAt = (WeakEntity<Workspace>, PaneKey);

/// What a close would lose.
pub(in crate::workspace) struct Unsaved {
    /// In a sentence.
    pub(in crate::workspace) says: String,
    /// What can be saved first. Empty where that would not save everything.
    pub(in crate::workspace) saves: Vec<SaveAt>,
}

impl Unsaved {
    /// The question and its answers where nothing else ends with it.
    pub(in crate::workspace) fn question(&self) -> (&'static str, &'static [&'static str]) {
        match self.saves.is_empty() {
            true => (CLOSES_UNSAVED, &["Keep open", "Close"]),
            false => (SAVES, SAVE_ANSWERS),
        }
    }
}

/// Save these one after the other, and wait until it is known what has become
/// of each.
pub(in crate::workspace) async fn save_all(saves: &[SaveAt], cx: &mut AsyncWindowContext) {
    for (view, key) in saves {
        // What was already on its way can hold less than the text has now.
        for is_first in [true, false] {
            let _ = view.update(cx, |view, cx| {
                let edit = view.edits.panes.get(key);
                if is_first || edit.is_some_and(|edit| edit.trouble.is_none()) {
                    view.send_edit(key, false, false, cx);
                }
            });
            loop {
                let now = cx.background_executor().now();
                let waits = view.read_with(cx, |view, _| view.awaits_save(key, now));
                if !waits.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(SAVE_LOOK).await;
            }
        }
    }
}

#[cfg(test)]
mod unit {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn unsaved_files_are_named_in_a_sentence() {
        let says = |names: &[&str]| {
            says_unsaved(
                &names
                    .iter()
                    .map(|name| name.to_string())
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(says(&[]), None);
        assert_eq!(says(&["a"]).unwrap(), "“a” has changes that are not saved.");
        assert_eq!(
            says(&["a", "b"]).unwrap(),
            "“a” and “b” have changes that are not saved."
        );
        assert_eq!(
            says(&["a", "b", "c", "d"]).unwrap(),
            "“a”, “b” and 2 more have changes that are not saved."
        );
    }

    #[test]
    fn new_lines_are_indented_like_the_others() {
        for (text, size, hard) in [
            ("", 4, false),
            ("a\nb", 4, false),
            ("all:\n\tmake x", 4, true),
            ("a:\n  b:\n    c", 2, false),
            ("fn a() {\n    b\n        c", 4, false),
            // The stars of a comment say nothing.
            ("/**\n * a\n */\nfn a() {\n    b", 4, false),
        ] {
            let tab = tab_size(text);
            assert_eq!((tab.tab_size, tab.hard_tabs), (size, hard), "{text:?}");
        }
    }
}

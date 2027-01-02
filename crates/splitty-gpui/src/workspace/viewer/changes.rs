//! What the shown file, or the files of the shown folder, changed since the
//! last commit or, in a folder, since the branch began. The service compares;
//! the window asks beside the reads of the document and marks the lines, the
//! folder's rows and the third view.
use super::*;
use gpui_kit::component::tooltip::Tooltip;
use splitty_client_core::document::{
    changes::{locate, FolderChanges, Fork, Mark, Status},
    folders::Listing,
    Browse, ChangesRead,
};
use splitty_client_core::native_workspace::ChangesData;
use splitty_client_core::workspace::diff::{File as PatchFile, Numbers, Standing};

/// How often a shown file is compared again. The service answers from the
/// file's and the repository's metadata unless one of them has changed.
const RECHECK: Duration = Duration::from_secs(5);
/// How often a folder asks again when the service is busy.
const TRIES: u8 = 3;

/// The view in front of the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    /// The rendered document, or the source where there is nothing else.
    Document,
    Source,
    Changes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LineChange {
    Added,
    Modified,
    /// Lines were removed above this one.
    RemovedAbove,
    /// Lines were removed at the end of the file.
    RemovedBelow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LineMark {
    pub(super) change: LineChange,
    /// The first line of this change in the patch.
    pub(super) row: usize,
}

type Marks = HashMap<usize, LineMark>;

/// The marks of a file's lines, both counted from 0.
fn line_marks(file: &PatchFile, patch: &[SharedString], lines: usize) -> Marks {
    let mut marks = Marks::new();
    // The line of the new version that comes next.
    let mut next = 0;
    let mut at = 0;
    while at < file.rows.len() {
        let numbers = file.rows[at];
        if numbers.old != 0 && numbers.new != 0 {
            next = numbers.new as usize;
        }
        if numbers == Numbers::default() || (numbers.old != 0 && numbers.new != 0) {
            at += 1;
            continue;
        }
        let row = file.first + at;
        let (mut removed, mut added) = (false, Vec::new());
        while let Some(numbers) = file.rows.get(at) {
            match (numbers.old, numbers.new) {
                (0, 0) if patch[file.first + at].starts_with('\\') => {}
                (0, 0) => break,
                (_, 0) => removed = true,
                (0, new) => added.push(new as usize - 1),
                _ => break,
            }
            at += 1;
        }
        if let Some(last) = added.last() {
            next = last + 1;
            let change = if removed {
                LineChange::Modified
            } else {
                LineChange::Added
            };
            marks.extend(added.iter().map(|&line| (line, LineMark { change, row })));
        } else if next < lines {
            let change = LineChange::RemovedAbove;
            marks.entry(next).or_insert(LineMark { change, row });
        } else if let Some(last) = lines.checked_sub(1) {
            let change = LineChange::RemovedBelow;
            marks.entry(last).or_insert(LineMark { change, row });
        }
    }
    marks
}

pub(super) struct PatchView {
    pub(super) view: diff::View,
    pub(super) lines: Arc<Vec<SharedString>>,
}

struct Pending {
    id: Uuid,
    sent: Instant,
    document: Option<String>,
}

/// The shown file against the last commit, or against where its branch began.
#[derive(Default)]
pub(super) struct FileChanges {
    /// The file that the rest is about.
    path: String,
    since: Option<Fork>,
    pending: Option<Pending>,
    /// The version of the document that the answer is about, and when it came.
    settled: Option<(Option<String>, Instant)>,
    /// The service was busy, or the file was written on.
    retry_at: Option<Instant>,
    /// The answer's version at the service.
    answer: Option<String>,
    status: Option<Status>,
    /// The version of the document that the patch and the marks are about.
    /// The patch stays in view until the answer about the next one.
    about: Option<String>,
    patch: Option<PatchView>,
    marks: Arc<Marks>,
    /// Why there is no comparison. It is not asked for again for this version.
    error: Option<&'static str>,
    /// It belongs to no repository.
    outside: bool,
    /// Both sides beside each other. The choice holds for the next file too.
    split: bool,
}

impl FileChanges {
    /// Forgets the file.
    pub(super) fn reset(&mut self) {
        *self = Self {
            split: self.split,
            ..Default::default()
        };
    }

    fn turn(&mut self) {
        self.split = !self.split;
        if let Some(patch) = &mut self.patch {
            patch.view.set_split(self.split);
        }
    }

    pub(super) fn patch(&self) -> Option<&PatchView> {
        self.patch.as_ref()
    }

    pub(super) fn patch_mut(&mut self) -> Option<&mut PatchView> {
        self.patch.as_mut()
    }

    /// Whether the changes are those of this version of the document.
    fn describes(&self, document: Option<&str>) -> bool {
        self.about.as_deref() == document
    }

    /// Whether nothing is known about the file yet.
    fn is_open(&self) -> bool {
        self.status.is_none() && self.error.is_none() && !self.outside
    }

    /// Compare again, also what has not changed.
    pub(super) fn recheck(&mut self) {
        self.settled = None;
        self.retry_at = None;
    }

    /// The question that is due for this version of a file; none names one
    /// that is deleted. `follows` a file that is shown on and on.
    fn due(
        &mut self,
        path: &str,
        since: Option<&Fork>,
        document: Option<&str>,
        follows: bool,
        now: Instant,
    ) -> Option<Option<String>> {
        if self.path != path || self.since.as_ref() != since {
            self.reset();
            self.path = path.to_owned();
            self.since = since.cloned();
        }
        if self.pending.as_ref().is_some_and(|pending| {
            pending.document.as_deref() == document
                && now.saturating_duration_since(pending.sent) < ANSWER_TIMEOUT
        }) || self.retry_at.is_some_and(|at| now < at)
        {
            return None;
        }
        let is_due = self.settled.as_ref().is_none_or(|(version, at)| {
            version.as_deref() != document
                || follows
                    && self.error.is_none()
                    && !self.outside
                    && now.saturating_duration_since(*at) >= RECHECK
        });
        is_due.then(|| self.answer.clone())
    }

    /// Takes an answer. Whether it was asked for.
    fn accept(
        &mut self,
        id: Uuid,
        result: Result<ChangesData, String>,
        lines: usize,
        now: Instant,
    ) -> bool {
        let Some(pending) = self.pending.take_if(|pending| pending.id == id) else {
            return false;
        };
        self.retry_at = None;
        let settled = (pending.document, now);
        let (version, change) = match result {
            Ok(ChangesData::File { version, change }) => (version, change),
            Ok(ChangesData::Unchanged) if self.answer.is_some() => {
                self.settled = Some(settled);
                return true;
            }
            // The marks stay until the next answer, which is on its way.
            Err(code) if matches!(code.as_str(), "changed" | "busy" | "not_sent") => {
                self.retry_at = Some(now + REREAD);
                return true;
            }
            other => {
                let of = (std::mem::take(&mut self.path), self.since.take());
                self.reset();
                (self.path, self.since) = of;
                self.settled = Some(settled);
                self.outside = matches!(&other, Err(code) if code == "not_a_repository");
                self.error = (!self.outside).then(|| reason(other.err().as_deref()));
                return true;
            }
        };
        let previous = self.patch.take();
        let split = self.split;
        self.patch = change.patch.and_then(|text| {
            let text = splitty_client_core::annotations::viewer_source_text(text.as_bytes());
            let mut view = diff::View::parse(&text, previous.as_ref().map(|patch| &patch.view))?;
            view.leave_out_names(&text);
            view.set_split(split);
            Some(PatchView {
                view,
                lines: source_lines(&text),
            })
        });
        let file = self.patch.as_ref().and_then(|patch| {
            let file = patch.view.patch.files.first()?;
            Some(line_marks(file, &patch.lines, lines))
        });
        self.marks = Arc::new(file.unwrap_or_default());
        self.about = settled.0.clone();
        self.status = Some(change.status);
        self.answer = Some(version);
        self.settled = Some(settled);
        (self.error, self.outside) = (None, false);
        true
    }
}

fn reason(code: Option<&str>) -> &'static str {
    match code {
        Some("git_timeout") => "Git took longer than ten seconds.",
        Some("no_common_commit") => "Both branches have no commit in common here.",
        Some("revision") => "The other branch does not exist here.",
        Some("not_found") => "The file is neither here nor in the last commit.",
        _ => "Git could not compare this. Check that Git is installed on this machine.",
    }
}

/// The changed files below the shown folder.
#[derive(Default)]
pub(super) struct ChangedFiles {
    wanted: bool,
    tries: u8,
    pending: Option<(Uuid, Instant)>,
    retry_at: Option<Instant>,
    list: Option<Arc<FolderChanges>>,
    marks: HashMap<String, Mark>,
    /// The changed files as a list of their own.
    pub(super) rows: Option<Arc<Listing>>,
    pub(super) error: Option<&'static str>,
}

impl ChangedFiles {
    /// Read the changes again. What is known stays until the answer comes.
    pub(super) fn want(&mut self) {
        self.wanted = true;
        self.tries = 0;
        self.retry_at = None;
        self.pending = None;
    }

    pub(super) fn is_read(&self) -> bool {
        !self.wanted && self.pending.is_none()
    }

    pub(super) fn is_asked(&self, id: Uuid) -> bool {
        self.pending.is_some_and(|(held, _)| held == id)
    }

    /// None outside a repository and while nothing is known.
    pub(super) fn count(&self) -> Option<usize> {
        self.list.as_ref().map(|list| list.entries.len())
    }

    /// Where the checkout stands, and what the marks compare with.
    pub(super) fn standing(&self) -> Option<&Standing> {
        self.list.as_ref().map(|list| &list.standing)
    }

    pub(super) fn is_partial(&self) -> bool {
        self.list.as_ref().is_some_and(|list| list.incomplete)
    }

    /// How a row is marked, in the folder or in the list of changed files.
    pub(super) fn mark(&self, row: usize, name: &str, listed: bool) -> Option<Mark> {
        if listed {
            let entry = self.list.as_ref()?.entries.get(row)?;
            return Some(Mark::Is(entry.status));
        }
        self.marks.get(name).copied()
    }

    pub(super) fn accept(&mut self, result: Result<ChangesData, String>, now: Instant) {
        self.pending = None;
        match result {
            Ok(ChangesData::Folder(list)) => {
                self.marks = list.marks();
                self.rows = Some(Arc::new(Listing {
                    entries: list.rows(),
                    incomplete: list.incomplete,
                    home: None,
                }));
                self.list = Some(list);
                self.error = None;
            }
            Err(code)
                if matches!(code.as_str(), "busy" | "not_sent" | "changed")
                    && self.tries < TRIES =>
            {
                self.tries += 1;
                self.wanted = true;
                self.retry_at = Some(now + REREAD);
            }
            other => {
                let code = other.err();
                let outside = code.as_deref() == Some("not_a_repository");
                *self = Self {
                    error: (!outside).then(|| reason(code.as_deref())),
                    ..Default::default()
                };
            }
        }
    }
}

impl ViewerPane {
    /// The marks beside the document's lines, if they are about this version.
    pub(super) fn line_marks(&self) -> Option<Arc<Marks>> {
        self.has_changed_lines().then(|| self.changes.marks.clone())
    }

    /// Whether the numbers of the changes are lines of the document shown.
    pub(super) fn has_changed_lines(&self) -> bool {
        self.version.is_some() && self.changes.describes(self.version.as_deref())
    }

    /// The changes are what the user wants to see, and there are some.
    pub(super) fn shows_changes(&self) -> bool {
        self.show_changes && self.diff.is_none() && self.changes.patch.is_some()
    }

    /// The document's source lines are in front, or the changes in them.
    pub(super) fn in_source(&self) -> bool {
        self.show_source || self.shows_changes() || self.awaits_changes()
    }

    /// What the changes in view began with, as words after "changed".
    pub(super) fn since(&self) -> String {
        let standing = self.standing.as_ref();
        match standing.and_then(|standing| standing.since.as_ref()) {
            Some(fork) => format!("since this branch left {}", fork.name),
            None => "since the last commit".into(),
        }
    }

    /// Whether what the pane shows is compared with the last commit: the text
    /// of a file as it is, or a file that is deleted. Nobody waits for the
    /// changes of anything else.
    fn is_compared(&self) -> bool {
        let folder = self.folder.as_ref();
        let has_text = self.text.is_some() && self.original.is_some() && self.version.is_some();
        self.failure.is_none()
            && self.diff.is_none()
            && self.pictures.place().is_none()
            && folder.is_none_or(|folder| folder.has_current_preview())
            && (has_text || folder.is_some_and(|folder| folder.shows_deleted()))
    }

    /// The user reads changes, and whether this file has any is still open.
    pub(super) fn awaits_changes(&self) -> bool {
        self.show_changes && self.changes.is_open() && self.is_compared()
    }

    /// The changes in view are those of an earlier version, and what has
    /// changed in this one is still open.
    pub(super) fn compares_again(&self) -> bool {
        let settled = self.changes.settled.as_ref();
        let is_settled = settled.is_some_and(|(version, _)| *version == self.version);
        self.shows_changes() && self.is_compared() && !is_settled
    }

    pub(super) fn accept_changes(
        &mut self,
        id: Uuid,
        result: Result<ChangesData, String>,
        cx: &mut App,
    ) -> bool {
        let now = cx.background_executor().now();
        let lines = match &self.shown {
            Some(Shown::Text(lines) | Shown::Markdown { lines, .. }) => lines.len(),
            _ => 0,
        };
        if let Some(folder) = self.folder.as_mut().filter(|f| f.changed.is_asked(id)) {
            folder.take_changes(result, now, cx);
            // What was heard last stays until there is an answer.
            if folder.changed.is_read() {
                self.standing = folder.changed.standing().cloned();
            }
            return true;
        }
        let has_moved_on = matches!(&result, Err(code) if code == "changed");
        let is_taken = self.changes.accept(id, result, lines, now);
        if let Some(folder) = self.folder.as_mut().filter(|_| is_taken && has_moved_on) {
            // Only a refresh reads a preview again otherwise.
            folder.reread_preview();
        }
        is_taken
    }

    /// Shows a line of the document in the changes, or in the source when it
    /// is in none of them.
    pub(super) fn reveal_changed(&mut self, line: u32) -> bool {
        let is_current = self.has_changed_lines();
        let patch = self.changes.patch_mut().filter(|_| is_current);
        let is_there = patch.is_some_and(|patch| patch.view.reveal_new(line));
        if !is_there {
            self.show_changes = false;
            self.show_source |= matches!(self.shown, Some(Shown::Markdown { .. }));
        }
        is_there
    }
}

impl Workspace {
    /// Asks what has changed in a pane's file and folder, when that is due.
    pub(super) fn ask_changes(&mut self, key: &PaneKey, cx: &mut Context<Self>) {
        let supported = self
            .model_for_source(key.source_id())
            .is_some_and(|model| model.changes_supported());
        let has_forks = self.compares_branches(key);
        let now = cx.background_executor().now();
        // The record can name another file already than the one shown.
        let named = self
            .viewer_record(key)
            .map(|(_, _, record)| describe(&record.source, 0).name);
        let Some(entry) = self.viewers.get_mut(key) else {
            return;
        };
        if !supported {
            // Nothing will come that the user could wait for.
            entry.show_changes = false;
            return;
        }
        // A host that is back can have another service than before.
        let since = entry.start.clone();
        let since = since.filter(|_| has_forks && entry.folder.is_some());
        let mut questions = Vec::new();
        let mut file = None;
        if let Some(folder) = &mut entry.folder {
            let directory = folder.directory().to_owned();
            let changed = &mut folder.changed;
            if changed
                .pending
                .is_some_and(|(_, sent)| now.saturating_duration_since(sent) >= ANSWER_TIMEOUT)
            {
                changed.pending = None;
                changed.wanted = false;
                changed.error = Some("The host did not answer. Refresh to try again.");
            }
            if changed.wanted
                && changed.pending.is_none()
                && changed.retry_at.is_none_or(|at| now >= at)
            {
                let target = Browse {
                    directory,
                    name: None,
                };
                let mut read = ChangesRead::new(Some(target), None);
                read.since = since.clone();
                changed.wanted = false;
                changed.pending = Some((read.id, now));
                questions.push((read, None));
            }
            // A preview follows its file on refresh, as its text does.
            file = folder.compared().map(|target| (Some(target), false));
        } else if entry.name == named {
            file = Some((None, true));
        }
        let deleted = entry.folder.as_ref().is_some_and(|f| f.shows_deleted());
        let version = entry.version.clone().filter(|_| !deleted);
        if let Some((target, follows)) = file.filter(|_| entry.is_compared()) {
            let path = match &target {
                Some(target) => target.path(),
                None => entry.name.clone(),
            };
            // Until the text is that of the file, there is nothing to compare.
            let path = path.filter(|path| deleted || entry.name.as_ref() == Some(path));
            if let Some(path) = path {
                let document = version.as_deref();
                let due = (entry.changes).due(&path, since.as_ref(), document, follows, now);
                if let Some(known) = due {
                    let mut read = ChangesRead::new(target, version.clone());
                    read.since = since;
                    entry.changes.pending = Some(Pending {
                        id: read.id,
                        sent: now,
                        document: version,
                    });
                    questions.push((read, known));
                }
            }
        }
        let source = entry.source;
        for (read, if_version) in questions {
            let id = read.id;
            let command = Command::ReadChanges {
                pane: key.pane_id().to_owned(),
                read,
                if_version,
            };
            if self
                .commands
                .try_send(WorkerCommand::new(source, command))
                .is_err()
            {
                if let Some(entry) = self.viewers.get_mut(key) {
                    entry.accept_changes(id, Err("not_sent".into()), cx);
                }
            }
        }
    }

    pub(super) fn viewer_mode(&self, key: &PaneKey) -> Mode {
        let Some(entry) = self.viewers.get(key) else {
            return Mode::Document;
        };
        if self.find_strip_open(key) {
            Mode::Source
        } else if entry.shows_changes() {
            Mode::Changes
        } else if entry.show_source {
            Mode::Source
        } else {
            Mode::Document
        }
    }

    pub(super) fn viewer_set_mode(
        &mut self,
        key: &PaneKey,
        mode: Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Finding is done in the source.
        if mode != Mode::Source && self.find_strip_open(key) {
            self.clear_field(cx);
        }
        if let Some(entry) = self.viewers.get_mut(key) {
            entry.show_changes = mode == Mode::Changes;
            if mode != Mode::Changes {
                entry.show_source = mode == Mode::Source;
            }
            // The click has taken the keyboard from whoever had it.
            self.focus_current(window, cx);
            cx.notify();
        }
    }

    /// Goes from a mark beside the source to what was there before.
    fn show_change(
        &mut self,
        key: &PaneKey,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.viewer_set_mode(key, Mode::Changes, window, cx);
        if let Some(patch) = self
            .viewers
            .get_mut(key)
            .and_then(|entry| entry.changes.patch_mut())
        {
            patch.view.reveal(row);
        }
    }

    /// The strip before a line's number. It keeps its width without a mark,
    /// so that the text stays where it is when the marks arrive.
    pub(super) fn change_strip(
        &self,
        key: &PaneKey,
        index: usize,
        mark: Option<LineMark>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let strip = div()
            .relative()
            .flex_none()
            .w(chrome_rems(8.))
            .h_full()
            .pl(chrome_rems(2.));
        let Some(LineMark { change, row }) = mark else {
            return strip.into_any_element();
        };
        let colors = &self.appearance;
        let bar = div().bg(rgb(match change {
            LineChange::Added => colors.success,
            LineChange::Modified => colors.accent,
            _ => colors.danger,
        }));
        let edge = || {
            div()
                .absolute()
                .left_0()
                .w_full()
                .h(chrome_rems(3.))
                .bg(rgb(colors.danger))
        };
        let bar = match change {
            LineChange::RemovedAbove => edge().top_0(),
            LineChange::RemovedBelow => edge().bottom_0(),
            _ => bar.w(chrome_rems(3.)).h_full(),
        };
        let says = match change {
            LineChange::Added => "Added",
            LineChange::Modified => "Changed",
            _ => "Lines removed",
        };
        let since = self.viewers.get(key).map(ViewerPane::since);
        let says = format!("{says} {}", since.unwrap_or_default());
        let key = key.clone();
        strip
            .id(("viewer-change", index))
            .debug_selector(move || format!("viewer-change-{index}"))
            .cursor_pointer()
            .tooltip(move |window, cx| Tooltip::new(says.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.show_change(&key, row, window, cx);
            }))
            .child(bar)
            .into_any_element()
    }

    /// The views of a document to choose from, and how the file compares.
    /// `front` names the view beside the source, if there is one.
    pub(super) fn mode_controls(
        &self,
        key: &PaneKey,
        front: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let entry = self.viewers.get(key)?;
        let colors = &self.appearance;
        let file = (entry.failure.is_none() && entry.diff.is_none())
            .then_some(&entry.changes)
            .filter(|changes| changes.path == entry.name.as_deref().unwrap_or(&changes.path));
        let patch = file.and_then(|file| file.patch());
        let mode = self.viewer_mode(key);
        let segment = |id: &'static str, view: Mode, is_current: bool| {
            let key = key.clone();
            div()
                .id(SharedString::from(format!("{id}-{key}")))
                .debug_selector(move || id.into())
                .flex()
                .flex_none()
                .items_center()
                .gap(chrome_rems(5.))
                .px(chrome_rems(7.))
                .py(chrome_rems(1.))
                .rounded(chrome_rems(colors.corner(4.)))
                .cursor_pointer()
                .text_color(rgb(if is_current {
                    colors.text
                } else {
                    colors.secondary
                }))
                .when(is_current, |segment| segment.bg(rgba(colors.hover_overlay)))
                .hover(|style| style.bg(rgba(colors.hover_overlay)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.viewer_set_mode(&key, view, window, cx)
                }))
        };
        let since = entry.since();
        let deleted = file.is_some_and(|file| file.status == Some(Status::Deleted));
        let views = (!deleted && (front.is_some() || patch.is_some())).then(|| {
            // Without a rendering the source is the document's only view. The
            // choice then says nothing about the next document.
            let source = front.map_or(Mode::Document, |_| Mode::Source);
            let is_source = mode == Mode::Source || mode == source;
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(chrome_rems(2.))
                .children(front.map(|label| {
                    segment(
                        "viewer-mode-document",
                        Mode::Document,
                        mode == Mode::Document,
                    )
                    .child(label)
                }))
                .child(segment("viewer-mode-source", source, is_source).child("Source"))
                .children(patch.map(|patch| {
                    let (added, removed) = patch.view.counts();
                    let since = since.clone();
                    segment("viewer-mode-changes", Mode::Changes, mode == Mode::Changes)
                        .child("Diff")
                        .child(
                            div()
                                .text_color(rgb(colors.success))
                                .child(format!("+{added}")),
                        )
                        .child(
                            div()
                                .text_color(rgb(colors.danger))
                                .child(format!("−{removed}")),
                        )
                        .tooltip(move |window, cx| {
                            Tooltip::new(format!("Changes {since}")).build(window, cx)
                        })
                }))
        });
        let chip = file.and_then(|file| {
            let (label, color, says) = match (file.status, file.error) {
                (_, Some(error)) => ("No comparison", colors.muted, error.to_owned()),
                (Some(Status::New), _) => ("New file", colors.success, format!("Added {since}")),
                (Some(Status::Deleted), _) => {
                    ("Deleted", colors.danger, format!("Deleted {since}"))
                }
                (Some(Status::Conflicted), _) => (
                    "Conflict",
                    colors.warning,
                    "A merge has left conflicts in this file".into(),
                ),
                (Some(Status::Modified), _) if patch.is_none() => (
                    "Modified",
                    colors.accent,
                    "The changes are too large to show".into(),
                ),
                _ => return None,
            };
            Some(
                div()
                    .id(SharedString::from(format!("viewer-status-{key}")))
                    .debug_selector(|| "viewer-status".into())
                    .flex_none()
                    .text_color(rgb(color))
                    .child(label)
                    .tooltip(move |window, cx| Tooltip::new(says.clone()).build(window, cx)),
            )
        });
        if views.is_none() && chip.is_none() {
            return None;
        }
        let layout = patch.filter(|_| mode == Mode::Changes).map(|_| {
            let is_split = file.is_some_and(|file| file.split);
            let key = key.clone();
            Button::new(SharedString::from(format!("diff-layout-{key}")))
                .debug_selector(|| "diff-layout".into())
                .xsmall()
                .ghost()
                .icon(if is_split {
                    IconName::Rows2
                } else {
                    IconName::Columns2
                })
                .accessibility_label(if is_split { "Unified" } else { "Side by side" })
                .tooltip(if is_split { "Unified" } else { "Side by side" })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(entry) = this.viewers.get_mut(&key) {
                        entry.changes.turn();
                        cx.notify();
                    }
                }))
        });
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(chrome_rems(8.))
                .children(chip)
                .children(layout)
                .children(views)
                .into_any_element(),
        )
    }
}

/// The letter and the color of a row's mark, and what it says.
pub(super) fn sign(mark: Mark, colors: &NativeAppearance) -> (&'static str, u32, &'static str) {
    match mark {
        Mark::Holds => ("•", colors.accent, "contains changes"),
        Mark::Is(Status::New) => ("N", colors.success, "new"),
        Mark::Is(Status::Deleted) => ("D", colors.danger, "deleted"),
        Mark::Is(Status::Conflicted) => ("!", colors.warning, "conflict"),
        Mark::Is(_) => ("M", colors.accent, "modified"),
    }
}

/// The file or folder of a row, whose name can lead below the folder.
pub(super) fn row_target(directory: &str, name: &str) -> Option<Browse> {
    locate(directory, name)
}

#[cfg(test)]
mod tests {
    use super::{diff, line_marks, source_lines, LineChange};

    fn marks(patch: &str, lines: usize) -> Vec<(usize, LineChange, usize)> {
        let view = diff::View::parse(patch, None).expect("a patch");
        let marks = line_marks(&view.patch.files[0], &source_lines(patch), lines);
        let mut marks: Vec<_> = marks
            .into_iter()
            .map(|(line, mark)| (line, mark.change, mark.row))
            .collect();
        marks.sort_by_key(|(line, ..)| *line);
        marks
    }

    #[test]
    fn lines_are_marked_by_what_became_of_them() {
        use LineChange::*;
        // Two for one, a removal between lines, an addition, one at the end.
        let patch = "--- a/x\n+++ b/x\n@@ -1,6 +1,7 @@\n same\n-old\n+new\n+more\n next\n-gone\n after\n+added\n last\n@@ -20,3 +20,2 @@\n a\n b\n-end\n";
        assert_eq!(
            marks(patch, 21),
            [
                (1, Modified, 4),
                (2, Modified, 4),
                (4, RemovedAbove, 8),
                (5, Added, 10),
                (20, RemovedBelow, 15),
            ]
        );
        // The first lines, and a file that has lost its last newline.
        assert_eq!(
            marks("--- a/x\n+++ b/x\n@@ -1,2 +1 @@\n-a\n b\n", 1),
            [(0, RemovedAbove, 3)]
        );
        let newline = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+a\n\\ No newline at end of file\n";
        assert_eq!(marks(newline, 1), [(0, Modified, 3)]);
        let regained = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+a\n";
        assert_eq!(marks(regained, 1), [(0, Modified, 3)]);
        // Nothing is left to mark.
        assert!(marks("--- a/x\n+++ b/x\n@@ -1 +0,0 @@\n-a\n", 0).is_empty());
        // All of a file that was a link before.
        let was = "diff --git a/x b/x\ndeleted file mode 120000\n--- a/x\n+++ /dev/null\n\
                   @@ -1 +0,0 @@\n-target\n\\ No newline at end of file\n";
        let is = "diff --git a/x b/x\nnew file mode 100644\n--- /dev/null\n+++ b/x\n\
                  @@ -0,0 +1,2 @@\n+one\n+two\n";
        assert_eq!(
            marks(&format!("{was}{is}"), 2),
            [(0, Added, 12), (1, Added, 12)]
        );
    }
}

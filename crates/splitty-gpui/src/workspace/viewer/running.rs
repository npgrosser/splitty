//! An HTML document with its scripts running, in place of its inert rendering.
//!
//! A trusted document runs by itself when its pane is first in sight, unless somebody
//! is to comment on it or the user has turned that off (`viewer.runHtml`). The
//! rendering stays in place until the engine has something to show, and comes
//! back for comments, with the document waiting behind it.
#[cfg(all(test, feature = "ui-test-support"))]
mod tests;

use super::*;
use crate::web_view::{html::HtmlDocument, Content, Focused, Look, WebView};
use crate::workspace::working::Wait;
use splitty_client_core::document::html_assets;

/// How many documents run by themselves in a window. Each has a process of its
/// own in the engine: some 20 MB for a small report, 50 MB for one with 4 MB of
/// data.
const LIMIT: usize = 8;
/// A new version is taken for whole once a read this much later finds the file
/// unchanged.
const SETTLED: Duration = Duration::from_millis(500);
/// How long one has to stay unchanged that lacks the end which the version
/// before had. Whole versions that follow each other are not held up longer.
const LONG_SETTLED: Duration = Duration::from_secs(5);

/// What a pane remembers of how its documents are shown.
#[derive(Default)]
pub(super) struct Choice {
    /// The document for which it is decided whether it runs.
    pub(super) decided: Option<String>,
    /// The wait for a review that has been given the rendered view.
    review: Option<String>,
}

pub(super) struct Running {
    pub(super) id: Uuid,
    /// The document that runs.
    name: String,
    view: Entity<WebView>,
    /// The user has run it, not the setting.
    was_asked: bool,
    /// It has shown something.
    has_shown: bool,
    /// The rendering is in front of it, and why.
    covered: Option<Cover>,
    /// The version that it shows, and one that may still be written on.
    shows: HtmlDocument,
    next: Option<Version>,
    /// Since when the file has something that nobody can show, as while it is
    /// written.
    unshown: Option<Instant>,
    last_seen: Instant,
    _events: [Subscription; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cover {
    Comments,
    Review,
}

/// A version of a file that the document does not show yet.
struct Version {
    document: HtmlDocument,
    /// Since when the document waits for a version, and since when for this.
    first: Instant,
    since: Instant,
}

/// What a pane shows of its running document.
pub(super) enum Stage<'a> {
    /// Nothing: it shows the document otherwise.
    Away,
    /// Nothing yet, but it loads behind what the pane shows.
    Loading(&'a Entity<WebView>),
    Shown(&'a Entity<WebView>),
}

impl Running {
    /// Notes another version of the file.
    fn arrives(&mut self, document: HtmlDocument, now: Instant) {
        if self
            .next
            .as_ref()
            .is_some_and(|next| next.document == document)
        {
            return;
        }
        let first = self.next.as_ref().map_or(now, |next| next.first);
        self.next = (self.shows != document).then_some(Version {
            document,
            first,
            since: now,
        });
    }

    /// Whether the version to come ends like the one before, as far as that
    /// says something.
    fn is_whole(&self, next: &Version) -> bool {
        let ends = |text: &str| {
            let end = text.trim_end().as_bytes();
            let end = &end[end.len().saturating_sub(b"</html>".len())..];
            end.eq_ignore_ascii_case(b"</html>")
        };
        ends(&next.document.text) || !ends(&self.shows.text)
    }

    /// Shows the version to come if nobody writes on it any more. `unchanged_at`
    /// is when a read began that has found the file as it was.
    fn settle(&mut self, unchanged_at: Option<Instant>, now: Instant, cx: &mut App) {
        let Some(next) = &self.next else {
            return;
        };
        let rests = |time| has_rested(next.since, unchanged_at, time);
        let has_settled = match self.is_whole(next) {
            true => rests(SETTLED) || now.saturating_duration_since(next.first) >= LONG_SETTLED,
            false => rests(LONG_SETTLED),
        };
        if has_settled {
            let document = next.document.clone();
            self.show(document, cx);
        }
    }

    fn show(&mut self, document: HtmlDocument, cx: &mut App) {
        self.shows = document.clone();
        self.next = None;
        self.view.update(cx, |view, cx| view.load(document, cx));
    }
}

/// Whether a file has rested for `time` since it was read at `since`: a read
/// that began that much later has found it the same.
fn has_rested(since: Instant, unchanged_at: Option<Instant>, time: Duration) -> bool {
    unchanged_at.is_some_and(|at| at.saturating_duration_since(since) >= time)
}

/// Has the window follow what a pane shows of the engine. A click in it gives
/// it the keyboard, and with it its pane the focus.
pub(super) fn follow(
    pane: &PaneKey,
    view: &Entity<WebView>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> [Subscription; 2] {
    let pane = pane.clone();
    let focused = cx.subscribe_in(view, window, move |this, _, _: &Focused, window, cx| {
        this.use_pane(&pane, window, cx)
    });
    [cx.observe(view, |_, _, cx| cx.notify()), focused]
}

/// What the engine shows, and a sign until there is something.
pub(super) fn started(view: &Entity<WebView>, what: &'static str, cx: &App) -> AnyElement {
    div()
        .relative()
        .size_full()
        .child(view.clone())
        .when(view.read(cx).is_starting(), |place| {
            let wait = div().debug_selector(|| "web-view-wait".into());
            place.child(wait.absolute().inset_0().child(Wait(what.into())))
        })
        .into_any_element()
}

impl ViewerPane {
    /// What the pane shows of its running document. One that nobody has asked
    /// for and that has never shown anything fails unseen.
    pub(super) fn stage(&self, cx: &App) -> Stage<'_> {
        let is_away = self.in_source() || self.failure.is_some();
        let running = self.running.as_ref().filter(|_| !is_away);
        let Some(running) = running.filter(|running| running.covered.is_none()) else {
            return Stage::Away;
        };
        let view = running.view.read(cx);
        if view.is_starting() {
            Stage::Loading(&running.view)
        } else if view.failure().is_none() || running.was_asked || running.has_shown {
            Stage::Shown(&running.view)
        } else {
            Stage::Away
        }
    }

    /// Whether the rendering is in front of the running document.
    pub(super) fn covers_running(&self) -> bool {
        let running = self.running.as_ref();
        running.is_some_and(|running| running.covered.is_some())
    }

    fn awaiting_verification(&self) -> bool {
        self.html && self.text.is_some() && !self.assets.verified()
    }

    /// Hands the running document its new version, and ends it when the pane
    /// shows something else. It waits for a file that cannot be read, and for
    /// one that cannot be shown until that has come to rest.
    pub(super) fn keep_running(&mut self, name: &str, cx: &mut App) {
        let (document, now) = (self.runnable(name), cx.background_executor().now());
        let waiting = self.awaiting_verification();
        let Some(running) = self.running.as_mut().filter(|it| it.name == name) else {
            self.running = None;
            return;
        };
        // The supplement belongs to this read. Keep the first arrival time
        // across successive writes until the verified replacement is ready.
        if waiting {
            return;
        }
        running.unshown = None;
        match document {
            // Nobody sees one that has ended, and it runs again as it is.
            Some(document) if running.view.read(cx).failure().is_some() => {
                running.show(document, cx);
            }
            Some(document) => {
                running.arrives(document, now);
                running.settle(None, now, cx);
            }
            None if self.failure.is_none() => {
                running.next = None;
                running.unshown = Some(now);
            }
            None => {}
        }
    }

    /// The file is as it was read last.
    pub(super) fn is_unchanged(&mut self, cx: &mut App) {
        if self.awaiting_verification() {
            return;
        }
        let Some(running) = &mut self.running else {
            return;
        };
        let asked_at = self.last_read;
        if running
            .unshown
            .is_some_and(|since| has_rested(since, asked_at, SETTLED))
        {
            self.running = None;
            // What comes after it starts like the first one.
            self.choice.decided = None;
        } else {
            running.settle(asked_at, cx.background_executor().now(), cx);
        }
    }

    /// When the file is to be read again, once it has been read.
    pub(super) fn rereads_at(&self) -> Option<Instant> {
        let usual = self.last_read? + REREAD;
        if self.awaiting_verification() {
            return Some(usual);
        }
        let running = self.running.as_ref();
        let since = running.and_then(|running| match &running.next {
            Some(next) => running.is_whole(next).then_some(next.since),
            None => running.unshown,
        });
        Some(since.map_or(usual, |since| since + SETTLED))
    }

    /// Whether a read that a write has cut short changes nothing in the pane.
    pub(super) fn outlasts_write(&self) -> bool {
        self.running.is_some() && self.failure.is_none()
    }

    /// Opening the comments leads to the rendering, and closing them back.
    pub(super) fn cover_for_comments(&mut self) {
        let is_open = self.notes_open;
        if let Some(running) = &mut self.running {
            match running.covered {
                None if is_open => running.covered = Some(Cover::Comments),
                Some(Cover::Comments) if !is_open => running.covered = None,
                _ => {}
            }
        }
    }

    /// The document of this name, if it may have scripts to run. What the pane
    /// has read under another name is not it.
    fn runnable(&self, name: &str) -> Option<HtmlDocument> {
        let is_it = self.html && self.assets.verified() && self.name.as_deref() == Some(name);
        Some(HtmlDocument {
            text: self.text.clone().filter(|_| is_it)?,
            path: self.assets.place(),
            files: self.assets.files.clone(),
        })
    }
}

impl Workspace {
    /// Check the live record again even for a delayed click or engine retry.
    fn html_allowed(&self, key: &PaneKey) -> bool {
        let Some(entry) = self.viewers.get(key) else {
            return false;
        };
        let Some((_, source, record)) = self.viewer_record(key) else {
            return false;
        };
        let ViewerSource::File { path, more } = record.source else {
            return false;
        };
        more.is_empty()
            && entry.html
            && source == entry.source
            && self.execution_token(key.source_id()) == Some(source)
            && entry.name.as_deref() == Some(&path)
            && self.html_trust.root(source, &path).is_some()
    }

    /// How documents and pages look where they say nothing about it.
    pub(super) fn web_look(&self) -> Look {
        Look {
            dark: self.appearance.scheme == ColorScheme::Dark,
            background: rgb(self.appearance.surface).into(),
            zoom: self.appearance.zoom.window_scale(),
        }
    }

    /// The viewer panes in sight.
    fn viewers_in_sight(&self) -> Vec<PaneKey> {
        let is_visible =
            self.notification_window_visible && self.destination == Destination::Screens;
        let Some(model) = self.selected_model().filter(|_| is_visible) else {
            return Vec::new();
        };
        let panes = model.displayed_panes().into_iter();
        panes
            .map(|pane| model.pane_key(&pane))
            .filter(|key| {
                self.viewers.get(key).is_some_and(|entry| {
                    entry
                        .folder
                        .as_ref()
                        .is_none_or(|folder| self.folder_player_visible(key, folder))
                })
            })
            .collect()
    }

    /// Runs the documents that have come in sight, and takes back what no
    /// longer holds.
    pub(in crate::workspace) fn sync_running(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let runs_html = self.settings.read(cx).runs_html(cx);
        let in_sight = self.viewers_in_sight();
        let keys: Vec<_> = self.viewers.keys().cloned().collect();
        for key in &keys {
            let review = self.viewer_wait(key).map(|(id, _)| id);
            let name = self.document_name(key);
            let stop_html = self
                .viewers
                .get(key)
                .is_some_and(|e| e.html && e.running.is_some())
                && !self.html_allowed(key);
            let Some(entry) = self.viewers.get_mut(key) else {
                continue;
            };
            if stop_html {
                entry.revoke_html();
                cx.notify();
            }
            if matches!(entry.shown, Some(Shown::Media(_))) && !in_sight.contains(key) {
                entry.running = None;
                entry.choice.decided = None;
            }
            let is_new = review.is_some() && entry.choice.review != review;
            if is_new {
                entry.choice.review = review;
            }
            if name.is_some() && entry.running.as_ref().map(|it| &it.name) != name.as_ref() {
                // The pane has gone over to another file, or nothing runs.
                entry.running = None;
            }
            let Some(running) = &mut entry.running else {
                continue;
            };
            if is_new && running.covered != Some(Cover::Review) {
                running.covered = Some(Cover::Review);
                cx.notify();
            }
            let view = running.view.read(cx);
            let has_failed = view.failure().is_some();
            running.has_shown |= !has_failed && !view.is_starting();
            let is_unwanted = entry.html && runs_html == Some(false);
            if !running.was_asked && (is_unwanted || has_failed && !running.has_shown) {
                entry.running = None;
                if is_unwanted {
                    entry.choice.decided = None;
                }
                cx.notify();
            }
        }
        self.release_hidden_files(&in_sight);
        let now = Instant::now();
        for key in &in_sight {
            let entry = self.viewers.get_mut(key);
            if let Some(running) = entry.and_then(|entry| entry.running.as_mut()) {
                running.last_seen = now;
            }
        }
        if WebView::is_available() {
            for key in &in_sight {
                if runs_html != Some(true)
                    && !self
                        .viewers
                        .get(key)
                        .is_some_and(|e| matches!(e.shown, Some(Shown::Media(_))))
                {
                    continue;
                }
                self.run_by_itself(key, &in_sight, window, cx);
            }
        }
    }

    /// Lets go of the files of documents that neither run nor are in sight, once
    /// they take more room than one may have. They are read again in sight.
    fn release_hidden_files(&mut self, in_sight: &[PaneKey]) {
        let hidden = |(key, entry): &(&PaneKey, &mut ViewerPane)| {
            entry.html && entry.running.is_none() && !in_sight.contains(key)
        };
        let all = self.viewers.iter_mut().filter(hidden);
        let size: usize = all.map(|(_, entry)| entry.assets.size()).sum();
        if size > html_assets::DOCUMENT_BYTES {
            for (_, entry) in self.viewers.iter_mut().filter(hidden) {
                // An answer on its way belongs to what is there now.
                if entry.assets.pending.is_none() {
                    entry.assets = Default::default();
                }
            }
        }
    }

    /// Runs a document in sight that nothing has been decided about yet.
    fn run_by_itself(
        &mut self,
        key: &PaneKey,
        in_sight: &[PaneKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.document_name(key);
        let is_reviewed = self.viewer_wait(key).is_some() || self.viewer_open_notes(key) > 0;
        let Some(entry) = self.viewers.get_mut(key) else {
            return;
        };
        let is_next = entry.running.is_none()
            && !entry.in_source()
            && entry.failure.is_none()
            && name.as_ref().is_some_and(|name| {
                entry.runnable(name).is_some()
                    || matches!(entry.shown, Some(Shown::Media(_)))
                        && entry.name.as_ref() == Some(name)
            })
            && entry.choice.decided != name;
        if !is_next {
            return;
        }
        if matches!(entry.shown, Some(Shown::Media(_))) {
            if self.has_room(in_sight, cx) {
                self.run(key, true, window, cx);
            }
        } else if is_reviewed || entry.notes_open {
            entry.choice.decided = name;
        } else if self.has_room(in_sight, cx) {
            self.run(key, false, window, cx);
        }
    }

    /// Whether another document may run by itself. The one that has been out of
    /// sight for longest makes room for it.
    fn has_room(&mut self, in_sight: &[PaneKey], cx: &mut Context<Self>) -> bool {
        let by_themselves = self.viewers.iter().filter_map(|(key, entry)| {
            let running = entry.running.as_ref()?;
            (!running.was_asked).then_some((key, running))
        });
        let by_themselves: Vec<_> = by_themselves.collect();
        if by_themselves.len() < LIMIT {
            return true;
        }
        let hidden = by_themselves
            .into_iter()
            .filter(|(key, _)| !in_sight.contains(key));
        let Some(key) = hidden
            .min_by_key(|(_, running)| running.last_seen)
            .map(|(key, _)| key.clone())
        else {
            return false;
        };
        if let Some(entry) = self.viewers.get_mut(&key) {
            entry.running = None;
            entry.choice.decided = None;
        }
        cx.notify();
        true
    }

    pub(super) fn document_name(&self, key: &PaneKey) -> Option<String> {
        let (_, source, record) = self.viewer_record(key)?;
        if let Some(entry) = self
            .viewers
            .get(key)
            .filter(|v| v.folder.is_some() && matches!(v.shown, Some(Shown::Media(_))))
        {
            if source != entry.source || record.revision != entry.revision {
                return None;
            }
            return entry.folder.as_ref()?.recording_target()?.path();
        }
        Some(describe(&record.source, 0).name)
    }

    /// Runs the document of a pane from its beginning. Returns whether there is
    /// one.
    fn run(
        &mut self,
        key: &PaneKey,
        was_asked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .viewers
            .get(key)
            .is_some_and(|e| matches!(e.shown, Some(Shown::Media(_))))
            && !self.html_allowed(key)
        {
            return false;
        }
        let look = self.web_look();
        let name = self.document_name(key);
        let Some((entry, name)) = self.viewers.get(key).zip(name) else {
            return false;
        };
        let id = Uuid::new_v4();
        let (content, document) = if let Some(Shown::Media(size)) = entry.shown {
            let Some(player) = self.recording(key, size, id, cx) else {
                return false;
            };
            (Content::Player(player), HtmlDocument::from(""))
        } else {
            let Some(document) = entry.runnable(&name) else {
                return false;
            };
            (Content::Document(document.clone()), document)
        };
        let view = cx.new(|cx| WebView::new(content, look, window, cx));
        let running = Running {
            id,
            name: name.clone(),
            was_asked,
            has_shown: false,
            covered: None,
            shows: document,
            next: None,
            unshown: None,
            last_seen: Instant::now(),
            _events: follow(key, &view, window, cx),
            view,
        };
        let entry = self.viewers.get_mut(key).expect("looked up above");
        entry.choice.decided = Some(name);
        entry.running = Some(running);
        cx.notify();
        true
    }

    /// Runs the document of a pane, shows it again or ends it, as its button
    /// says.
    fn toggle_running(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.viewers.get_mut(key) else {
            return;
        };
        cx.notify();
        let is_covered = entry.covers_running();
        if !is_covered && entry.running.take().is_some() {
            // The click has taken the keyboard from whoever had it.
            self.focus_current(window, cx);
            return;
        }
        if let Some(running) = &mut entry.running {
            running.covered = None;
        }
        entry.show_source = false;
        entry.show_changes = false;
        entry.notes_open = false;
        if is_covered || self.run(key, true, window, cx) {
            // Whoever wants to see it wants to use it.
            self.select(key.pane_id(), window, cx);
        }
    }

    /// Lets running documents and pages follow the theme and the zoom.
    pub(in crate::workspace) fn sync_web_looks(&self, cx: &mut Context<Self>) {
        let look = self.web_look();
        self.sync_page_looks(look, cx);
        for running in self
            .viewers
            .values()
            .filter_map(|entry| entry.running.as_ref())
        {
            running.view.update(cx, |view, cx| view.set_look(look, cx));
        }
    }

    pub(in crate::workspace) fn focused_viewer(&self) -> Option<&ViewerPane> {
        let model = self.selected_model()?;
        self.viewers.get(&model.pane_key(model.focused_pane()?))
    }

    /// Makes a pane the focused one because something in it got the keyboard.
    pub(super) fn use_pane(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let pane = key.pane_id();
        let is_unfocused = self.selected_model().is_some_and(|model| {
            model.pane_key(pane) == *key && model.focused_pane() != Some(pane)
        });
        if is_unfocused {
            self.select(pane, window, cx);
        }
    }

    /// The running document or the page that the focused pane shows.
    pub(super) fn focused_web_view(&self, cx: &App) -> Option<Entity<WebView>> {
        let running = self.focused_viewer().map(|entry| entry.stage(cx));
        let shown = match running {
            Some(Stage::Shown(view)) if view.read(cx).failure().is_none() => Some(view),
            _ => self.focused_page_view(cx),
        };
        shown.cloned()
    }

    /// Gives the keyboard to the running document or the page of the focused
    /// pane, if it shows one.
    pub(in crate::workspace) fn focus_web_view(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(view) = self.focused_web_view(cx) else {
            return false;
        };
        view.update(cx, |view, cx| view.focus(window, cx));
        true
    }

    /// Whether the window itself uses the keys at present.
    fn uses_keys(&self, cx: &App) -> bool {
        self.destination != Destination::Screens
            || self.arrange.is_some()
            || self.drawer_popover.is_some()
            || self.float_gesture.is_some()
            || self.palette.is_some()
            || self.picture.is_some()
            || self.profile_picker.is_some()
            || self.rename.is_some()
            || self.tab_context_menu.is_some()
            || self.template_dialog.is_some()
            || self.terminal_menu.is_some()
            || cx.has_active_drag()
    }

    /// Keeps the keyboard from a running document or a page while the window
    /// uses the keys itself, since the engine sees them first. Otherwise the
    /// one in the focused pane has it, also after a click beside it, which
    /// leaves the keyboard with the window.
    pub(in crate::workspace) fn settle_web_keyboard(&self, window: &mut Window, cx: &mut App) {
        let Some(view) = self.focused_web_view(cx) else {
            let running = self.focused_viewer().and_then(|it| it.running.as_ref());
            if running.is_some_and(|running| running.view.read(cx).has_keyboard(window, cx)) {
                self.focus.focus(window, cx);
            }
            return self.take_keyboard_from_covered_page(window, cx);
        };
        if self.uses_keys(cx) {
            if view.read(cx).has_keyboard(window, cx) {
                self.focus.focus(window, cx);
            }
        } else if self.focus.is_focused(window) {
            self.focus_web_view(window, cx);
        }
    }

    /// The way to the running document and the end of it, where the pane shows
    /// HTML and the system has an engine for it.
    pub(super) fn render_run_toggle(
        &self,
        key: &PaneKey,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let entry = self.viewers.get(key)?;
        if matches!(entry.shown, Some(Shown::Media(_))) {
            return None;
        }
        let runs = entry.running.is_some();
        let is_covered = entry.covers_running();
        let has_document =
            entry.html && entry.assets.verified() && entry.text.is_some() && self.html_allowed(key);
        if !runs && !(has_document && WebView::is_available()) {
            return None;
        }
        let colors = &self.appearance;
        let toggle = key.clone();
        Some(
            div()
                .id(SharedString::from(format!("viewer-run-{key}")))
                .debug_selector(|| "viewer-run".into())
                .flex_none()
                .px(chrome_rems(6.))
                .py(chrome_rems(2.))
                .rounded(chrome_rems(colors.corner(4.)))
                .cursor_pointer()
                .text_color(rgb(colors.secondary))
                // The way back has to be found.
                .when(is_covered, |button| {
                    button
                        .bg(rgba(colors.hover_overlay))
                        .text_color(rgb(colors.accent))
                })
                .hover(|style| style.bg(rgba(colors.hover_overlay)))
                .child(match (runs, is_covered) {
                    (_, true) => "Show page",
                    (true, false) => "Stop scripts",
                    (false, false) => "Run scripts",
                })
                .on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.toggle_running(&toggle, window, cx)
                    }),
                )
                .into_any_element(),
        )
    }

    /// The document behind `body` while it loads, which it does in its place.
    pub(super) fn render_behind(&self, view: &Entity<WebView>, body: AnyElement) -> AnyElement {
        div()
            .relative()
            .size_full()
            .child(div().absolute().inset_0().child(view.clone()))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(rgb(self.appearance.surface))
                    .child(body),
            )
            .into_any_element()
    }

    pub(super) fn render_running(
        &self,
        key: &PaneKey,
        view: &Entity<WebView>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(failure) = view.read(cx).failure() else {
            return view.clone().into_any_element();
        };
        let colors = &self.appearance;
        let view = view.clone();
        div()
            .flex()
            .flex_col()
            .items_start()
            .child(
                div()
                    .p(chrome_rems(14.))
                    .text_size(chrome_rems(12.))
                    .text_color(rgb(colors.secondary))
                    .child(failure),
            )
            .child(
                div()
                    .id(SharedString::from(format!("viewer-run-again-{key}")))
                    .debug_selector(|| "viewer-run-again".into())
                    .ml(chrome_rems(14.))
                    .px(chrome_rems(8.))
                    .py(chrome_rems(4.))
                    .rounded(chrome_rems(colors.corner(4.)))
                    .edged(colors, Relief::Raised)
                    .text_size(chrome_rems(12.))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(colors.hover_overlay)))
                    .child("Run again")
                    .on_click(move |_, window, cx| {
                        view.update(cx, |view, cx| view.restart(window, cx))
                    }),
            )
            .into_any_element()
    }
}

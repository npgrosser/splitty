//! Links in a rendered document, and the places that links lead to. The
//! document comes from anywhere, so only a click of the user follows one, and
//! only to the browser, to a file that a pane shows, or to a place in the
//! document itself.
use super::*;
use crate::workspace::{
    chrome::{link_click, LinkClick},
    transfer::pane_cwd,
};
use gpui_kit::{base::text::RenderedText, component::tooltip::Tooltip, AnyView, ListOffset};
use markdown::{mdast::Node, to_mdast, ParseOptions};
use splitty_client_core::external_links::{document_link, DocumentLink};
use std::{collections::HashMap, ops::Range};

/// What a tooltip shows of a target before it cuts its end off.
const TARGET: usize = 200;

/// Where and on what the user pressed the button. The view reports a release
/// over a link, wherever the button was pressed. A document that is read again,
/// or scrolls, can have another link there by then.
pub(super) struct Press {
    at: Point<Pixels>,
    selects: bool,
    seen: Seen,
}

/// The text that the view has painted, which can be older than what was read,
/// and how far it was scrolled.
type Seen = (RenderedText, usize, Pixels);

fn seen(entry: &ViewerPane, cx: &App) -> Option<Seen> {
    let Some(Shown::Markdown { view, .. }) = &entry.shown else {
        return None;
    };
    let view = view.read(cx);
    let top = view.list_state().logical_scroll_top();
    Some((view.rendered_text(), top.item_ix, top.offset_in_item))
}

impl Press {
    /// Whether a release at `at` ends a click that began here.
    fn holds(&self, at: Point<Pixels>, entry: &ViewerPane, cx: &App) -> bool {
        let way = at - self.at;
        let stayed = way.x.abs() <= px(4.) && way.y.abs() <= px(4.);
        stayed && !self.selects && seen(entry, cx).as_ref() == Some(&self.seen)
    }
}

/// Where the last link has led, until a pane shows it. The next link replaces
/// it, so that no pane moves for an earlier one.
pub(in crate::workspace) struct AwaitedPlace {
    place: Option<Place>,
    since: Instant,
    /// The file that is being opened for it.
    opening: Option<Opening>,
    /// The pane that has read the document, and the name of that.
    pane: Option<(PaneKey, Option<String>)>,
    /// The search for the heading in that document, and the line it is in.
    search: Option<gpui::Task<()>>,
    line: Option<usize>,
}

/// A file that links open on a Screen. Each time raises the revision of its
/// pane, or gives a new one the first.
struct Opening {
    source: SourceToken,
    screen: String,
    path: String,
    /// The panes that showed it before, with the revisions they had.
    before: Vec<(String, u64)>,
    times: u64,
}

impl AwaitedPlace {
    fn new(place: Option<Place>, now: Instant) -> Self {
        Self {
            place,
            since: now,
            opening: None,
            pane: None,
            search: None,
            line: None,
        }
    }

    fn is_late(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) > ANSWER_TIMEOUT
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn fixture(&self) -> Option<(String, Place)> {
        let path = self.opening.as_ref()?.path.clone();
        Some((path, self.place.clone()?))
    }
}

/// Shows where a link leads, whatever its words say.
pub(super) fn target_tooltip(target: &SharedString, window: &mut Window, cx: &mut App) -> AnyView {
    let shown = crate::workspace::hosts::display(target);
    let cut = shown.char_indices().nth(TARGET).map(|(at, _)| at);
    let shown = cut.map_or(shown.clone(), |at| format!("{}…", &shown[..at]));
    Tooltip::new(shown).build(window, cx)
}

impl Workspace {
    pub(super) fn press_document(&mut self, key: &PaneKey, event: &MouseDownEvent, cx: &App) {
        if let Some(entry) = self.viewers.get_mut(key) {
            let keys = event.modifiers;
            entry.press = seen(entry, cx).map(|seen| Press {
                at: event.position,
                selects: event.click_count > 1 || keys.shift || keys.alt,
                seen,
            });
        }
    }

    pub(super) fn release_document(&mut self, key: &PaneKey) {
        if let Some(entry) = self.viewers.get_mut(key) {
            entry.press = None;
        }
    }

    /// A link of the document in `key` was clicked.
    pub(super) fn click_link(
        &mut self,
        key: &PaneKey,
        target: &str,
        event: &ClickEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.viewers.get_mut(key) else {
            return;
        };
        let press = entry.press.take();
        let follows = match link_click(event) {
            LinkClick::Pointer => {
                press.is_some_and(|press| press.holds(event.position(), entry, cx))
            }
            LinkClick::Key => true,
            LinkClick::None => false,
        };
        if follows {
            self.follow_link(key, target, cx);
        }
    }

    fn follow_link(&mut self, key: &PaneKey, target: &str, cx: &mut Context<Self>) {
        let file = self.document_file(key);
        let folder = match &file {
            Some(file) => folder::parent(file).map(str::to_owned),
            // A text that the service keeps has the folder it was shown from.
            None => self
                .model_for_source(key.source_id())
                .and_then(|model| pane_cwd(model, key.pane_id())),
        };
        match document_link(target, folder.as_deref()) {
            Some(DocumentLink::Web(address)) => {
                self.awaited_place = None;
                self.browse_from(key, &address, cx)
            }
            Some(DocumentLink::Place(place)) => self.show_place(key, place, cx),
            Some(DocumentLink::File(link)) if Some(&link.path) == file.as_ref() => {
                let beginning = || Place::Heading(String::new());
                self.show_place(key, link.place.unwrap_or_else(beginning), cx)
            }
            Some(DocumentLink::File(link)) => {
                let path = link.path.clone();
                if let Some((screen, source)) = self.folder_owner(key) {
                    self.await_place(source, screen.screen_id(), link, cx);
                }
                self.open_folder_file(key, path, FileTab::Shown, cx)
            }
            None => {}
        }
    }

    /// The path of the document in a pane, also of one that a folder previews.
    fn document_file(&self, key: &PaneKey) -> Option<String> {
        let (_, _, record) = self.viewer_record(key)?;
        record.source.files().next()?;
        self.viewers.get(key)?.name.clone()
    }

    /// The file of a link is being opened on `screen`. Its place is shown with
    /// it.
    pub(super) fn await_place(
        &mut self,
        source: SourceToken,
        screen: &str,
        file: LinkedFile,
        cx: &App,
    ) {
        let now = cx.background_executor().now();
        let last = self.awaited_place.take().filter(|last| !last.is_late(now));
        let last = last.and_then(|last| last.opening).filter(|last| {
            last.source == source && last.screen == screen && last.path == file.path
        });
        let mut opening = last.unwrap_or_else(|| Opening {
            source,
            before: self.panes_of_file(source, screen, &file.path),
            screen: screen.to_owned(),
            path: file.path,
            times: 0,
        });
        opening.times += 1;
        self.awaited_place = Some(AwaitedPlace {
            opening: Some(opening),
            ..AwaitedPlace::new(file.place, now)
        });
    }

    /// The panes of a Screen that show a file, with the revisions of their
    /// records.
    fn panes_of_file(&self, source: SourceToken, screen: &str, path: &str) -> Vec<(String, u64)> {
        let model = self.model_for_source(source.source_id());
        let screen = model.and_then(|model| model.screen(screen)?.snapshot());
        let panes = screen.into_iter().flat_map(|screen| screen.panes.values());
        let shown = panes.filter_map(|pane| {
            let viewer = pane.viewer.as_ref()?;
            let has_it = viewer.source.files().any(|file| file == path);
            has_it.then(|| (pane.id.to_string(), viewer.revision))
        });
        shown.collect()
    }

    /// The pane `key` has read its document, maybe the one that a link opened.
    pub(super) fn place_arrives(&mut self, key: &PaneKey, cx: &App) {
        let now = cx.background_executor().now();
        self.awaited_place.take_if(|awaited| awaited.is_late(now));
        let opening = (self.awaited_place.as_ref()).and_then(|awaited| awaited.opening.as_ref());
        let (Some(opening), Some(entry)) = (opening, self.viewers.get(key)) else {
            return;
        };
        let was_there = opening
            .before
            .iter()
            .find(|(pane, _)| pane == key.pane_id());
        let before = was_there.map_or(0, |(_, revision)| *revision);
        let screen = self
            .model_for_source(key.source_id())
            .and_then(|model| model.screen_for(key.pane_id()));
        if entry.source != opening.source
            || screen != Some(opening.screen.as_str())
            || entry.folder.is_some()
            || entry.shown.is_none()
            || entry.revision <= before
            || self.document_file(key).as_ref() != Some(&opening.path)
        {
            return;
        }
        // Until then the document is read once more, and shown from there.
        let is_last = entry.revision >= before + opening.times;
        let name = entry.name.clone();
        if let Some(awaited) = &mut self.awaited_place {
            awaited.pane = Some((key.clone(), name));
            (awaited.search, awaited.line) = (None, None);
            if is_last {
                awaited.opening = None;
            }
        }
    }

    /// Lead to a place in the document of `key`, once the pane has drawn it.
    pub(super) fn show_place(&mut self, key: &PaneKey, place: Place, cx: &mut Context<Self>) {
        if let Some(entry) = self.viewers.get(key) {
            let now = cx.background_executor().now();
            self.awaited_place = Some(AwaitedPlace {
                pane: Some((key.clone(), entry.name.clone())),
                ..AwaitedPlace::new(Some(place), now)
            });
            cx.notify();
        }
    }

    /// Whether the last link leads to a place in the document of `key`.
    pub(super) fn awaits_place(&self, key: &PaneKey) -> bool {
        let pane = self.awaited_place.as_ref().and_then(|it| it.pane.as_ref());
        pane.is_some_and(|(pane, _)| pane == key)
    }

    /// The view of the document in `key` has changed, maybe to what was read.
    pub(super) fn place_can_show(&self, key: &PaneKey, cx: &mut Context<Self>) {
        if self.awaits_place(key) {
            cx.notify();
        }
    }

    /// The pane shows its place now, or never will.
    fn place_is_done(&mut self) {
        if let Some(awaited) = &mut self.awaited_place {
            (awaited.pane, awaited.search, awaited.line) = (None, None, None);
        }
        self.awaited_place.take_if(|it| it.opening.is_none());
    }

    /// The lines in the document of `key` that the last link leads to, from 1,
    /// and 0 for the beginning. A heading has to be found first.
    fn awaited_lines(&mut self, key: &PaneKey, cx: &mut Context<Self>) -> Option<(usize, usize)> {
        let now = cx.background_executor().now();
        self.awaited_place.take_if(|awaited| awaited.is_late(now));
        let awaited = self.awaited_place.as_ref()?;
        let (pane, name) = awaited.pane.as_ref()?;
        if pane != key || awaited.search.is_some() {
            return None;
        }
        let entry = self.viewers.get(key).filter(|entry| entry.name == *name);
        let text = entry.and_then(|_| self.text_in(key, cx));
        let is_markdown = entry.is_some_and(|entry| {
            !entry.html && matches!(entry.shown, Some(Shown::Markdown { .. }))
        });
        match (awaited.place.clone().zip(text), awaited.line) {
            (Some(_), Some(line)) => return Some((line, line)),
            (Some((Place::Lines(first, last), _)), _) => return Some((first, last)),
            (Some((Place::Heading(name), _)), _) if is_beginning(&name) => return Some((0, 0)),
            (Some((Place::Heading(name), text)), _) if is_markdown => {
                self.find_heading(key, name.to_lowercase(), text, cx);
            }
            // Nothing else knows where its parts are.
            _ => self.place_is_done(),
        }
        None
    }

    /// The text that the pane has, which can be one that is not saved yet.
    fn text_in(&self, key: &PaneKey, cx: &App) -> Option<Arc<str>> {
        let edited = self.edited_text(key, cx);
        edited.or_else(|| self.viewers.get(key)?.text.clone())
    }

    fn find_heading(
        &mut self,
        key: &PaneKey,
        name: String,
        text: Arc<str>,
        cx: &mut Context<Self>,
    ) {
        let (pane, searched) = (key.clone(), text.clone());
        let found = cx.background_executor().spawn(async move {
            let (range, _) = headings(&searched).into_iter().find(|it| it.1 == name)?;
            Some(searched[..range.start].matches('\n').count() + 1)
        });
        // It ends with the place, when another link replaces that.
        let search = cx.spawn(async move |this, cx| {
            let line = found.await;
            let _ = this.update(cx, |this, cx| {
                let now = this.text_in(&pane, cx);
                let is_same = now.is_some_and(|now| Arc::ptr_eq(&now, &text) || now == text);
                if let Some(awaited) = &mut this.awaited_place {
                    // Read again meanwhile, it is searched again.
                    (awaited.search, awaited.line) = (None, line.filter(|_| is_same));
                }
                if is_same && line.is_none() {
                    this.place_is_done();
                }
                cx.notify();
            });
        });
        if let Some(awaited) = &mut self.awaited_place {
            awaited.search = Some(search);
        }
    }

    /// The pane has drawn its document, and the last link leads to a place in
    /// it.
    pub(super) fn reach_place(&mut self, key: &PaneKey, cx: &mut Context<Self>) {
        let is_rendered = self.viewer_mode(key) == Mode::Document;
        if let Some(entry) = self.viewers.get(key) {
            // A large document is parsed after it was read.
            let is_parsed = match (&entry.shown, &entry.text) {
                (Some(Shown::Markdown { view, .. }), Some(text)) if !entry.html => {
                    view.read(cx).rendered_text().source() == &**text
                }
                _ => true,
            };
            if is_rendered && !is_parsed || entry.awaits_changes() || entry.compares_again() {
                return;
            }
        }
        let Some((first, last)) = self.awaited_lines(key, cx) else {
            return;
        };
        self.place_is_done();
        cx.notify();
        if first > 0 {
            return self.show_lines(key, first, last, cx);
        }
        match self.viewers.get(key).map(|entry| (entry, &entry.shown)) {
            Some((_, Some(Shown::Markdown { view, .. }))) if is_rendered => {
                let list = view.read(cx).list_state();
                list.scroll_to(ListOffset::default());
            }
            Some((entry, _)) => entry.scroll.scroll_to_item(0, ScrollStrategy::Top),
            None => {}
        }
    }

    /// The same for a document that is being edited: the cursor goes there, once
    /// the pane is in sight.
    pub(in crate::workspace) fn reach_edited_place(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.awaited_place.as_ref().and_then(|it| it.pane.as_ref());
        let is_in_sight = |key: &PaneKey| {
            let model = self
                .selected_model()
                .filter(|_| self.destination == Destination::Screens);
            model.is_some_and(|model| {
                let pane = key.pane_id();
                model.pane_key(pane) == *key && model.is_displayed_pane(pane)
            })
        };
        let pane = pane.filter(|(key, _)| self.is_edited(key) && is_in_sight(key));
        let Some((key, _)) = pane.cloned() else {
            return;
        };
        if let Some((first, _)) = self.awaited_lines(&key, cx) {
            self.place_is_done();
            self.edit_line(&key, first.saturating_sub(1), window, cx);
        }
    }

    /// Bring lines of the document into sight, from 1, in what the pane shows
    /// of it. In the source they are chosen.
    fn show_lines(&mut self, key: &PaneKey, first: usize, last: usize, cx: &mut Context<Self>) {
        let mode = self.viewer_mode(key);
        let Some(entry) = self.viewers.get_mut(key) else {
            return;
        };
        let Some(text) = entry.text.clone() else {
            return;
        };
        // The file can have become shorter than whoever named the line knew.
        let Some(end) = text.lines().count().checked_sub(1) else {
            return;
        };
        let (first, last) = ((first - 1).min(end), (last - 1).min(end));
        if mode == Mode::Changes && entry.reveal_changed(first as u32 + 1) {
            return;
        }
        match &entry.shown {
            // Rendered HTML does not know where its lines are.
            Some(Shown::Markdown { .. }) if mode == Mode::Document && entry.html => {}
            Some(Shown::Markdown { view, .. }) if mode == Mode::Document => {
                let starts = text.split_inclusive('\n').take(first).map(str::len);
                let start = starts.sum::<usize>();
                view.update(cx, |view, cx| {
                    // A line that shows nothing leads to what comes after it.
                    let range = view.rendered_text().range_for_source(start..text.len());
                    // A line comes into sight at the edge that it is nearest to.
                    // Seen from the end that is the upper one.
                    view.list_state().scroll_to_end();
                    if let Some(range) = range {
                        let _ = view.reveal_range(range.start..range.start, cx);
                    }
                });
            }
            Some(Shown::Markdown { .. } | Shown::Text(_)) => {
                if let Some(diff) = &mut entry.diff {
                    if mode == Mode::Document && diff.reveal(first) {
                        return;
                    }
                    // What comes before the first file is in the source only.
                    entry.show_source = true;
                }
                entry.scroll.scroll_to_item(first, ScrollStrategy::Center);
                entry.lines = Some((first, last));
            }
            _ => {}
        }
    }
}

fn is_beginning(heading: &str) -> bool {
    heading.is_empty() || heading.eq_ignore_ascii_case("top")
}

/// The headings of a Markdown text with the names by which links know them, as
/// GitHub gives them.
fn headings(text: &str) -> Vec<(Range<usize>, String)> {
    // The parser panics on some texts, and this one comes from outside.
    let parse = || to_mdast(text, &ParseOptions::gfm());
    let Ok(Ok(tree)) = std::panic::catch_unwind(parse) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    collect(&tree, &mut found);
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (_, name) in &mut found {
        let plain = name.clone();
        while seen.contains_key(name) {
            let count = seen.entry(plain.clone()).or_default();
            *count += 1;
            *name = format!("{plain}-{count}");
        }
        seen.insert(name.clone(), 0);
    }
    found
}

fn collect(node: &Node, found: &mut Vec<(Range<usize>, String)>) {
    if let Node::Heading(heading) = node {
        if let Some(at) = &heading.position {
            let name = heading_name(&node.to_string());
            found.push((at.start.offset..at.end.offset, name));
        }
        return;
    }
    for child in node.children().into_iter().flatten() {
        collect(child, found);
    }
}

fn heading_name(heading: &str) -> String {
    let kept = heading.trim().chars().filter_map(|c| match c {
        c if c.is_whitespace() => Some('-'),
        c if c.is_alphanumeric() || matches!(c, '-' | '_') => Some(c),
        _ => None,
    });
    kept.collect::<String>().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::headings;

    #[test]
    fn headings_have_the_names_that_links_use() {
        let names = |text: &str| -> Vec<String> {
            let found = headings(text).into_iter();
            found
                .map(|(range, name)| {
                    assert!(text.get(range).is_some());
                    name
                })
                .collect()
        };
        let text = "# The Plan: v1.2!\n\nText\n\n## `splitty open` & **more**\n\n\
            Größe ändern\n---\n\n> ### In a quote\n\n```\n# no heading\n```\n\n\
            ## Notes\n## Notes\n## Notes-1\n## Notes\n## snake_case";
        assert_eq!(
            names(text),
            [
                "the-plan-v12",
                "splitty-open--more",
                "größe-ändern",
                "in-a-quote",
                "notes",
                "notes-1",
                "notes-1-1",
                "notes-2",
                "snake_case",
            ]
        );
        assert!(names("No heading, and #none here.").is_empty());
        // The parser panics on this one.
        names("`a.md`\n===\n---\nb\n===");
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod view_tests {
    use crate::workspace::{
        chrome::view_tests::with_view,
        command_tests::{model, no_floats, setup, side_by_side},
        viewer::{Shown, ViewerPane, ANSWER_TIMEOUT, SOURCE_LINE},
        Command, FileTab, WindowWorkspace, WorkerCommand, Workspace,
    };
    use gpui_kit::base::text::TextViewState;
    use gpui_kit::{
        point, px, App, Entity, Modifiers, MouseButton, Pixels, Point, VisualTestContext,
    };
    use splitty_client_core::external_links::{LinkedFile, Place};
    use splitty_client_core::native_workspace::{ViewerContent, ViewerUpdate};
    use splitty_client_core::ports::ForwardAction;
    use tokio::sync::mpsc::Receiver;

    /// The document `p1` of the terminal `p0`, on this computer or a host.
    struct Document<'a> {
        window: &'a mut VisualTestContext,
        view: Entity<Workspace>,
        sent: Receiver<WorkerCommand>,
        source: serde_json::Value,
        version: u32,
    }

    /// The document `p1`, and behind or before it `p2` for a file with the
    /// revision of its record.
    fn screen(
        revision: u64,
        source: &serde_json::Value,
        other: Option<(&str, u64)>,
        front: &str,
    ) -> serde_json::Value {
        let mut event = serde_json::json!({"type":"mux.screen_snapshot","screen":{
            "id":"work","revision":revision,"root":side_by_side(),"floating":no_floats(),
            "panes":{
                "p0":{"id":"p0","sessionId":"s-p0"},
                "p1":{"id":"p1","role":"viewer","cwd":"/work","viewer":{
                    "source":source,"originPaneId":"p0","revision":1}}
            },
            "sessions":{"s-p0":{"id":"s-p0","status":"running"}}
        }});
        if let Some((path, revision)) = other {
            let screen = &mut event["screen"];
            screen["root"]["children"][1]["paneIds"] = serde_json::json!(["p1", "p2"]);
            screen["root"]["children"][1]["activePaneId"] = front.into();
            screen["panes"]["p2"] = serde_json::json!({"id":"p2","role":"viewer","viewer":{
                "source":file(path),"originPaneId":"p0","revision":revision}});
        }
        event
    }

    fn with_document(
        host: Option<&str>,
        source: serde_json::Value,
        run: impl FnOnce(&mut Document),
    ) {
        with_view(|window, view| {
            let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
            if let Some(host) = host {
                let (screen, _) = model.ui_test_remote_terminal_fixture(host).unwrap();
                model.select(model.lifecycle_token(), &screen).unwrap();
            }
            let id = model.shown_key().unwrap().source_id();
            let event = screen(3, &source, None, "p1");
            let mut shown = model.source_mut(id).unwrap();
            let connection = shown.source_token().connection_id();
            shown.apply_snapshot(connection, &event).unwrap();
            drop(shown);
            let owner = model.lifecycle_token();
            let sent = setup(window, &view, model);
            window.update(|_, cx| {
                view.update(cx, |view, cx| {
                    view.ports.set_owner(owner);
                    view.sync_viewers(cx);
                })
            });
            let mut document = Document {
                window,
                view,
                sent,
                source,
                version: 0,
            };
            run(&mut document);
        });
    }

    fn file(path: &str) -> serde_json::Value {
        serde_json::json!({"kind":"file","path":path})
    }

    impl Document<'_> {
        fn draw(&mut self) {
            for _ in 0..4 {
                self.window.run_until_parked();
                self.window.update(|window, cx| window.draw(cx).clear(cx));
            }
        }

        /// The service has put `p2` with the file `path` to the front, or `p1`
        /// before it.
        fn shows_pane(&mut self, path: &str, revision: u64, front: &str) {
            self.version += 1;
            let (number, other) = (10 + u64::from(self.version), Some((path, revision)));
            let event = screen(number, &self.source, other, front);
            self.window.update(|_, cx| {
                self.view.update(cx, |view, cx| {
                    let model = view.model.as_mut().unwrap();
                    let id = model.shown_key().unwrap().source_id();
                    let mut source = model.source_mut(id).unwrap();
                    let connection = source.source_token().connection_id();
                    source.apply_snapshot(connection, &event).unwrap();
                    source.select_tab(front);
                    drop(source);
                    view.sync_viewers(cx);
                    cx.notify();
                })
            });
        }

        /// A click on a link to `target`, as the first words of the document.
        fn follows(&mut self, target: &str) {
            self.says(&format!("[A longer name]({target}) and more"));
            self.click();
        }

        fn says(&mut self, text: &str) {
            self.reads(text);
            self.draw();
            while self.sent.try_recv().is_ok() {}
        }

        /// The document has been read, and the view has not parsed it yet.
        fn reads(&mut self, text: &str) {
            self.reads_in("p1", text)
        }

        fn reads_in(&mut self, pane: &str, text: &str) {
            self.version += 1;
            let version = self.version.to_string();
            self.window.update(|_, cx| {
                self.view.update(cx, |view, cx| {
                    let update = ViewerUpdate {
                        source: view.selected_model().unwrap().source_token(),
                        pane: pane.into(),
                        picture: 0,
                        content: ViewerContent::Document {
                            version,
                            bytes: text.as_bytes().to_vec().into(),
                        },
                    };
                    view.viewer_update(update, cx);
                })
            });
        }

        fn presses(&mut self, at: Point<Pixels>, keys: Modifiers) {
            let left = MouseButton::Left;
            self.window.simulate_mouse_down(at, left, keys);
        }

        fn releases(&mut self, at: Point<Pixels>) {
            let (left, none) = (MouseButton::Left, Modifiers::default());
            self.window.simulate_mouse_up(at, left, none);
            self.draw();
        }

        /// In the first line of the document.
        fn start(&mut self) -> Point<Pixels> {
            let bounds = self.window.debug_bounds("viewer-document").unwrap();
            bounds.origin + point(px(24.), px(20.))
        }

        fn click(&mut self) {
            let at = self.start();
            self.window.simulate_click(at, Modifiers::default());
            self.draw();
        }

        /// The files that the window has asked for since the last time.
        fn opened(&mut self) -> Vec<String> {
            let sent = std::iter::from_fn(|| self.sent.try_recv().ok());
            let files = sent.filter_map(|command| match command.kind() {
                Command::OpenFile {
                    tab: FileTab::Shown,
                    pane,
                    path,
                    ..
                } if pane == "p1" => Some(path.clone()),
                _ => None,
            });
            files.collect()
        }

        fn entry<T>(&mut self, pane: &str, look: impl FnOnce(&ViewerPane, &App) -> T) -> T {
            self.window.update(|_, cx| {
                let mut viewers = self.view.read(cx).viewers.iter();
                let (_, entry) = viewers.find(|(key, _)| key.pane_id() == pane).unwrap();
                look(entry, cx)
            })
        }

        /// The first line in sight of the source of `p2`, and the chosen ones.
        fn source(&mut self) -> (usize, Option<(usize, usize)>) {
            self.entry("p2", |entry, _| {
                let list = entry.scroll.0.borrow();
                let above = -list.base_handle.offset().y / px(SOURCE_LINE);
                (above as usize, entry.lines)
            })
        }

        /// Whether the last link has led to a place in `pane` that is to come.
        fn leads_to(&mut self, pane: &str) -> bool {
            self.window.update(|_, cx| {
                let view = self.view.read(cx);
                view.awaits_place(&view.selected_model().unwrap().pane_key(pane))
            })
        }

        /// The first block in sight of the rendered text of `pane`.
        fn top_of(&mut self, pane: &str) -> usize {
            self.rendered_in(pane, |view| view.list_state().logical_scroll_top().item_ix)
        }

        fn rendered<T>(&mut self, look: impl FnOnce(&TextViewState) -> T) -> T {
            self.rendered_in("p1", look)
        }

        fn rendered_in<T>(&mut self, pane: &str, look: impl FnOnce(&TextViewState) -> T) -> T {
            self.entry(pane, |entry, cx| {
                let Some(Shown::Markdown { view, .. }) = &entry.shown else {
                    panic!("a document is rendered")
                };
                look(view.read(cx))
            })
        }

        fn top(&mut self) -> usize {
            self.top_of("p1")
        }

        /// Whether the view has painted the text with this link.
        fn shows(&mut self, name: &str) -> bool {
            let link = format!("]({name}.md)");
            self.rendered(|view| view.rendered_text().source().contains(&link))
        }
    }

    /// access-control, Rendered Documents Are Inert (A link to a file, A link
    /// to a website).
    #[test]
    fn a_link_opens_a_file_next_to_the_document_or_the_browser() {
        with_document(None, file("/srv/docs/plan.md"), |document| {
            for (target, path) in [
                ("notes.md", "/srv/docs/notes.md"),
                ("../src/main.rs#L12", "/srv/src/main.rs"),
                ("/work/a.md", "/work/a.md"),
                ("../", "/srv"),
            ] {
                document.says(&format!("[A longer name]({target}) and more"));
                document.click();
                assert_eq!(document.opened(), [path], "{target}");
            }
            assert_eq!(document.window.opened_url(), None);
            for target in [
                "javascript:alert(1)",
                "mailto:me@example.com",
                "tel:12345",
                "//example.com/a",
            ] {
                document.says(&format!("[A longer name]({target}) and more"));
                document.click();
                assert!(document.opened().is_empty(), "{target}");
                assert_eq!(document.window.opened_url(), None, "{target}");
            }
            document.says("[A longer name](http://localhost:3000/docs) and more");
            document.click();
            let opened = document.window.opened_url();
            assert_eq!(opened.as_deref(), Some("http://localhost:3000/docs"));
            assert!(document.opened().is_empty());
        });
        // A text has the folder of the program that showed it.
        let text = serde_json::json!({"kind":"text","title":"Plan","text":"","format":"markdown"});
        with_document(None, text, |document| {
            document.says("[A longer name](notes.md) and more");
            document.click();
            assert_eq!(document.opened(), ["/work/notes.md"]);
        });
        with_document(None, file("/srv/page.html"), |document| {
            document.says("<p><a href=\"notes.md\">A longer name</a> and more</p>");
            document.click();
            assert_eq!(document.opened(), ["/srv/notes.md"]);
        });
    }

    /// access-control, Rendered Documents Are Inert (Half a click): no
    /// selection, no press elsewhere, and no document that has changed below the
    /// pointer.
    #[test]
    fn only_a_whole_click_follows_a_link() {
        with_document(None, file("/srv/plan.md"), |document| {
            let none = Modifiers::default();
            let text = "[A longer name](notes.md) and more";
            document.says(text);
            let at = document.start();
            document.window.simulate_click(at, Modifiers::shift());
            document
                .window
                .simulate_mouse_down(at, MouseButton::Right, none);
            document
                .window
                .simulate_mouse_up(at, MouseButton::Right, none);
            let bounds = document.window.debug_bounds("viewer-document").unwrap();
            let outside = point(bounds.left() - px(40.), at.y);
            let blank = point(bounds.left() + px(6.), at.y);
            let below = point(at.x, at.y + px(200.));
            for (from, to) in [(outside, at), (blank, at), (at, outside), (at, below)] {
                document.presses(from, none);
                document.releases(to);
                // The press before is over, wherever it ended.
                document.presses(outside, none);
                document.releases(at);
                assert!(document.opened().is_empty(), "from {from:?} to {to:?}");
            }
            for keys in [Modifiers::shift(), Modifiers::alt()] {
                document.says(text);
                document.presses(at, keys);
                document.releases(at);
                assert!(document.opened().is_empty(), "{keys:?}");
            }
            document.says(text);
            document.click();
            assert_eq!(document.opened(), ["/srv/notes.md"]);
        });
    }

    /// A large document is parsed after it was read. Until then the view shows
    /// the one before.
    #[test]
    fn a_link_that_changes_under_a_press_is_not_followed() {
        with_document(None, file("/srv/plan.md"), |document| {
            let filler = "A paragraph.\n\n".repeat(400);
            let says = |name: &str| format!("[A longer name]({name}.md) and more\n\n{filler}");
            document.says(&says("notes"));
            let at = document.start();
            for read_first in [true, false] {
                let name = if read_first { "other" } else { "third" };
                if read_first {
                    document.reads(&says(name));
                    assert!(!document.shows(name), "it is not parsed yet");
                    document.presses(at, Modifiers::default());
                } else {
                    document.presses(at, Modifiers::default());
                    document.reads(&says(name));
                }
                document.draw();
                assert!(document.shows(name));
                document.releases(at);
                assert!(document.opened().is_empty(), "{name}");
                document.click();
                assert_eq!(document.opened(), [format!("/srv/{name}.md")]);
            }
        });
    }

    /// The browser opens for a document only while its pane is there, also
    /// before the window has dropped what it knows of it.
    #[test]
    fn a_closed_document_opens_no_browser() {
        with_document(Some("vm1"), file("/srv/plan.md"), |document| {
            document.says("[A longer name](http://localhost:3000/docs) and more");
            document.window.update(|_, cx| {
                document.view.update(cx, |view, _| {
                    let key = view.viewers.keys().next().unwrap().clone();
                    assert!(view.has_page_or_document(&key));
                    let model = view.model.as_mut().unwrap();
                    let mut source = model.source_mut(key.source_id()).unwrap();
                    let connection = source.source_token().connection_id();
                    let closed = serde_json::json!({"type":"mux.screen_snapshot","screen":{
                        "id":"work","revision":4,"floating":no_floats(),
                        "root":{"type":"slot","id":"left","paneIds":["p0"],"activePaneId":"p0"},
                        "panes":{"p0":{"id":"p0","sessionId":"s-p0"}},
                        "sessions":{"s-p0":{"id":"s-p0","status":"running"}}
                    }});
                    source.apply_snapshot(connection, &closed).unwrap();
                    drop(source);
                    assert!(view.viewers.contains_key(&key));
                    assert!(!view.has_page_or_document(&key));
                })
            });
        });
    }

    /// access-control, Rendered Documents Are Inert (A link to a heading).
    #[test]
    fn a_link_to_a_heading_brings_it_to_the_top() {
        with_document(None, file("/srv/plan.md"), |document| {
            let filler = "A paragraph.\n\n".repeat(60);
            for target in ["#the-goal", "plan.md#The-Goal"] {
                let link = format!("[A longer name]({target}) and more\n\n");
                document.says(&format!("{link}{filler}## The goal\n\n{filler}"));
                assert_eq!(document.top(), 0);
                document.click();
                assert_eq!(document.top(), 61, "{target}");
                assert!(document.opened().is_empty());
                document.says("Another one.");
            }
            // Back to the beginning, and nowhere for a name that is not there.
            let link = "[A longer name](#nowhere) and more\n\n";
            document.says(&format!("{link}{filler}"));
            document.click();
            assert_eq!(document.top(), 0);
        });
    }

    /// viewer-panes, Opening A File At A Place (A line of a source file).
    #[test]
    fn a_link_to_a_line_shows_it_in_the_file() {
        with_document(None, file("/srv/docs/plan.md"), |document| {
            let code = "let a = 1;\n".repeat(400);
            for (revision, target, lines) in [
                (1, "../src/main.rs:120", (119, 119)),
                (2, "../src/main.rs#L300-L310", (299, 309)),
                // The file is shorter than the link knew.
                (3, "../src/main.rs:900", (399, 399)),
            ] {
                if revision > 1 {
                    document.shows_pane("/srv/src/main.rs", revision - 1, "p1");
                }
                document.follows(target);
                assert_eq!(document.opened(), ["/srv/src/main.rs"]);
                document.shows_pane("/srv/src/main.rs", revision, "p2");
                document.reads_in("p2", &code);
                document.draw();
                let (top, chosen) = document.source();
                assert_eq!(chosen, Some(lines), "{target}");
                assert!(top > lines.0 - 80 && top <= lines.0, "{target}: {top}");
            }
            // It is shown once. What is read later leaves the reader alone.
            document.reads_in("p2", &format!("{code}\n"));
            document.draw();
            assert_eq!(document.source().1, None);
        });
    }

    /// viewer-panes, Opening A File At A Place (A heading of a file that is
    /// open, A file without the heading). The text is large enough to be parsed
    /// after it was read.
    #[test]
    fn a_link_to_a_place_in_another_document_shows_it_there() {
        with_document(None, file("/srv/plan.md"), |document| {
            let filler = "A paragraph.\n\n".repeat(400);
            let goals = format!("{filler}## The goal\n\n{filler}");
            let longer = format!("{filler}{goals}");
            let mut read = String::new();
            let steps = [
                (1, "goals.md#The-Goal", &goals, 400),
                (2, "goals.md:601", &goals, 300),
                (3, "goals.md#", &goals, 0),
                (4, "goals.md#nowhere", &goals, 0),
                // It was elsewhere when the file was read before.
                (5, "goals.md#the-goal", &longer, 800),
                // A link without a place leaves the reader where they are.
                (6, "goals.md", &longer, 800),
            ];
            for (revision, target, text, top) in steps {
                if revision > 1 {
                    document.shows_pane("/srv/goals.md", revision - 1, "p1");
                }
                document.follows(target);
                assert_eq!(document.opened(), ["/srv/goals.md"]);
                if revision > 1 {
                    // The answer to a read from before the click.
                    document.reads_in("p2", &read);
                    assert!(!document.leads_to("p2"));
                }
                document.shows_pane("/srv/goals.md", revision, "p2");
                document.reads_in("p2", text);
                read.clone_from(text);
                if revision == 1 {
                    let parsed = |view: &TextViewState| view.rendered_text().source() == text;
                    assert!(!document.rendered_in("p2", parsed), "it is not parsed yet");
                }
                document.draw();
                assert_eq!(document.top_of("p2"), top, "{target}");
                assert!(!document.leads_to("p2"));
            }
        });
    }

    /// Two links open the file before the window has read it once. The second
    /// place stands through both reads, and for no later one.
    #[test]
    fn the_second_of_two_quick_links_counts() {
        with_document(None, file("/srv/plan.md"), |document| {
            let code = "let a = 1;\n".repeat(400);
            document.follows("a.rs:120");
            document.follows("a.rs:300");
            for (revision, chosen) in [(1, Some((299, 299))), (2, Some((299, 299))), (3, None)] {
                document.shows_pane("/srv/a.rs", revision, "p2");
                document.reads_in("p2", &code);
                document.draw();
                assert_eq!(document.source().1, chosen, "revision {revision}");
            }
        });
    }

    /// viewer-panes, Opening A File At A Place: a link that is followed later
    /// takes the place of one whose pane is out of sight, and so does time.
    #[test]
    fn a_hidden_pane_does_not_jump_for_an_earlier_link() {
        with_document(None, file("/srv/plan.md"), |document| {
            let code = "let a = 1;\n".repeat(400);
            for (revision, later) in [(1, Some("#top")), (2, Some("b.rs:5")), (3, None)] {
                document.follows("a.rs:120");
                document.shows_pane("/srv/a.rs", revision, "p2");
                document.shows_pane("/srv/a.rs", revision, "p1");
                document.reads_in("p2", &code);
                assert!(document.leads_to("p2"));
                match later {
                    Some(later) => document.follows(later),
                    None => {
                        let late = ANSWER_TIMEOUT + std::time::Duration::from_secs(1);
                        document.window.executor().advance_clock(late);
                    }
                }
                document.shows_pane("/srv/a.rs", revision, "p2");
                document.draw();
                assert_eq!(document.source(), (0, None), "{later:?}");
                document.shows_pane("/srv/a.rs", revision, "p1");
            }
            // Nor for one whose file had not come yet.
            document.follows("a.rs:120");
            document.follows("#top");
            document.shows_pane("/srv/a.rs", 4, "p2");
            document.reads_in("p2", &code);
            document.draw();
            assert_eq!(document.source(), (0, None));
        });
    }

    /// Each Screen has its own pane for a file.
    #[test]
    fn a_place_is_for_the_screen_of_the_link() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(uuid::Uuid::new_v4());
            let screens = model.ui_test_local_screens_fixture(&["a", "b"]).unwrap();
            let owner = model.lifecycle_token();
            let shows = |model: &mut WindowWorkspace, screen: &str, revision: u64| {
                let (terminal, pane) = (format!("p-{screen}"), format!("v-{screen}"));
                let session = format!("s-{screen}");
                let event = serde_json::json!({"type":"mux.screen_snapshot","screen":{
                    "id":screen,"revision":revision,
                    "root":{"type":"slot","id":"slot","paneIds":[terminal, pane],
                        "activePaneId":pane},
                    "panes":{
                        terminal.as_str():{"id":terminal,"sessionId":session},
                        pane.as_str():{"id":pane,"role":"viewer","viewer":{
                            "source":file("/srv/a.rs"),"originPaneId":terminal,"revision":1}}
                    },
                    "sessions":{session.as_str():{"id":session,"status":"running"}}
                }});
                let mut source = model.source_mut(owner.source_id()).unwrap();
                source
                    .apply_snapshot(owner.connection_id(), &event)
                    .unwrap();
            };
            shows(&mut model, "b", 2);
            let sent = setup(window, &view, model);
            let mut document = Document {
                window,
                view,
                sent,
                source: file("/srv/a.rs"),
                version: 0,
            };
            let goes_to = |document: &mut Document, screen: usize, pane: &str| {
                document.window.update(|_, cx| {
                    document.view.update(cx, |view, cx| {
                        let model = view.model.as_mut().unwrap();
                        model.select(owner, &screens[screen]).unwrap();
                        let mut source = model.source_mut(owner.source_id()).unwrap();
                        source.select_tab(pane);
                        drop(source);
                        view.sync_viewers(cx);
                    })
                });
                document.reads_in(pane, &"let a = 1;\n".repeat(400));
                document.draw();
                document.entry(pane, |entry, _| entry.lines)
            };
            document.window.update(|_, cx| {
                document.view.update(cx, |view, cx| {
                    let (path, place) = ("/srv/a.rs".to_owned(), Some(Place::Lines(120, 120)));
                    view.await_place(owner, "a", LinkedFile { path, place }, cx)
                })
            });
            assert_eq!(goes_to(&mut document, 1, "v-b"), None);
            document.window.update(|_, cx| {
                document
                    .view
                    .update(cx, |view, _| shows(view.model.as_mut().unwrap(), "a", 2))
            });
            assert_eq!(goes_to(&mut document, 0, "v-a"), Some((119, 119)));
        });
    }

    /// viewer-panes, Opening A File At A Place: only the place of the last
    /// link, and none after a long wait.
    #[test]
    fn a_place_that_is_late_or_replaced_moves_nothing() {
        with_document(None, file("/srv/plan.md"), |document| {
            let code = "let a = 1;\n".repeat(400);
            document.follows("a.rs:120");
            document.follows("b.rs");
            document.shows_pane("/srv/a.rs", 1, "p2");
            document.reads_in("p2", &code);
            document.draw();
            assert_eq!(document.source(), (0, None));

            document.shows_pane("/srv/a.rs", 1, "p1");
            document.follows("a.rs:120");
            let late = ANSWER_TIMEOUT + std::time::Duration::from_secs(1);
            document.window.executor().advance_clock(late);
            document.shows_pane("/srv/a.rs", 2, "p2");
            document.reads_in("p2", &code);
            document.draw();
            assert_eq!(document.source(), (0, None));
        });
    }

    /// On a host `localhost` is that host, and its port needs a forward.
    #[test]
    fn a_link_to_a_port_of_a_host_asks_for_its_forward() {
        with_document(Some("vm1"), file("/srv/plan.md"), |document| {
            document.says("[A longer name](http://localhost:3000/docs) and more");
            document.click();
            assert_eq!(document.window.opened_url(), None);
            let sent = std::iter::from_fn(|| document.sent.try_recv().ok());
            let forwards: Vec<_> = sent
                .filter_map(|command| match command.kind() {
                    Command::ManageForward { request, .. } => Some((
                        request.key().target().to_owned(),
                        request.key().remote(),
                        request.action(),
                    )),
                    _ => None,
                })
                .collect();
            assert_eq!(forwards, [("vm1".to_owned(), 3000, ForwardAction::Open)]);
        });
    }
}

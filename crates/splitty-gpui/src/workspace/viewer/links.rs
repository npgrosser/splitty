//! Links in a rendered document. The document comes from anywhere, so only a
//! click of the user follows one, and only to the browser, to a file that a
//! pane shows, or to a place in the document itself.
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
            Some(DocumentLink::Web(address)) => self.browse_from(key, &address, cx),
            Some(DocumentLink::Place(place)) => self.show_place(key, place, cx),
            Some(DocumentLink::File { path, place }) if Some(&path) == file.as_ref() => {
                self.show_place(key, place.unwrap_or_default(), cx)
            }
            Some(DocumentLink::File { path, .. }) => {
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

    /// Scroll to the heading that `place` names, or to the beginning.
    fn show_place(&mut self, key: &PaneKey, place: String, cx: &mut Context<Self>) {
        let Some(entry) = self.viewers.get_mut(key) else {
            return;
        };
        let Some(Shown::Markdown { view, .. }) = &entry.shown else {
            return;
        };
        if place.is_empty() || place.eq_ignore_ascii_case("top") {
            view.read(cx).list_state().scroll_to(ListOffset::default());
            return cx.notify();
        }
        // A rendered HTML document does not know where its parts are.
        let Some(text) = entry.text.clone().filter(|_| !entry.html) else {
            return;
        };
        let view = view.downgrade();
        entry.place_task = Some(cx.spawn(async move |_, cx| {
            let searched = text.clone();
            let found = cx.background_executor().spawn(async move {
                let place = place.to_lowercase();
                let mut headings = headings(&searched).into_iter();
                headings.find_map(|(range, name)| (name == place).then_some(range))
            });
            let Some(range) = found.await else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                let rendered = view.rendered_text();
                // The document has been read again meanwhile.
                if rendered.source() != &*text {
                    return;
                }
                if let Some(range) = rendered.range_for_source(range) {
                    // A line comes into sight at the edge that it is nearest
                    // to. Seen from the end that is the upper one.
                    view.list_state().scroll_to_end();
                    let _ = view.reveal_range(range.start..range.start, cx);
                }
            });
        }));
    }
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
        viewer::Shown,
        Command, FileTab, WorkerCommand, Workspace,
    };
    use gpui_kit::base::text::TextViewState;
    use gpui_kit::{point, px, Entity, Modifiers, MouseButton, Pixels, Point, VisualTestContext};
    use splitty_client_core::native_workspace::{ViewerContent, ViewerUpdate};
    use splitty_client_core::ports::ForwardAction;
    use tokio::sync::mpsc::Receiver;

    /// The document `p1` of the terminal `p0`, on this computer or a host.
    struct Document<'a> {
        window: &'a mut VisualTestContext,
        view: Entity<Workspace>,
        sent: Receiver<WorkerCommand>,
        version: u32,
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
            let event = serde_json::json!({"type":"mux.screen_snapshot","screen":{
                "id":"work","revision":3,"root":side_by_side(),"floating":no_floats(),
                "panes":{
                    "p0":{"id":"p0","sessionId":"s-p0"},
                    "p1":{"id":"p1","role":"viewer","cwd":"/work","viewer":{
                        "source":source,"originPaneId":"p0","revision":1}}
                },
                "sessions":{"s-p0":{"id":"s-p0","status":"running"}}
            }});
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

        fn says(&mut self, text: &str) {
            self.reads(text);
            self.draw();
            while self.sent.try_recv().is_ok() {}
        }

        /// The document has been read, and the view has not parsed it yet.
        fn reads(&mut self, text: &str) {
            self.version += 1;
            let version = self.version.to_string();
            self.window.update(|_, cx| {
                self.view.update(cx, |view, cx| {
                    let update = ViewerUpdate {
                        source: view.selected_model().unwrap().source_token(),
                        pane: "p1".into(),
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

        fn rendered<T>(&mut self, look: impl FnOnce(&TextViewState) -> T) -> T {
            self.window.update(|_, cx| {
                let entry = self.view.read(cx).viewers.values().next().unwrap();
                let Some(Shown::Markdown { view, .. }) = &entry.shown else {
                    panic!("a document is rendered")
                };
                look(view.read(cx))
            })
        }

        fn top(&mut self) -> usize {
            self.rendered(|view| view.list_state().logical_scroll_top().item_ix)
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

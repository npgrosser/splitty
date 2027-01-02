//! Files that an answer names. Agents set them in code font. The text stays as
//! the agent wrote it: the names have the color of a link, and a click opens
//! the one below the pointer.
use super::*;
use gpui_kit::base::text::{RangeHighlight, RenderedText};
use gpui_kit::component::text::{TextView, TextViewState};
use markdown::{mdast::Node, to_mdast, ParseOptions};
use splitty_client_core::external_links::{linked_file, named_file, names_file, LinkedFile};
use std::ops::Range;

/// The names of files in a text, by their place in its source.
#[derive(Default)]
pub(super) struct Names {
    found: Vec<(Range<usize>, String)>,
    /// The text they were found in, and the color they have there.
    shown: Option<(RenderedText, Hsla)>,
}

impl Names {
    /// Find and color the names in `text`, once the view shows it.
    pub(super) fn mark(&mut self, state: &Entity<TextViewState>, text: &str, cx: &mut App) {
        let shown = (state.read(cx).rendered_text(), cx.theme().link);
        if shown.0.source() != text || self.shown.as_ref() == Some(&shown) {
            return;
        }
        let mut marks = Vec::new();
        self.found.clear();
        for (code, name) in names(text) {
            // The view has a parser with rules of its own. Only what it shows
            // as this very name counts.
            let range = shown.0.range_for_source(code.clone());
            let range = range.filter(|range| shown.0.as_str().get(range.clone()) == Some(&name));
            let start = text[code.clone()].find(&name).map(|at| code.start + at);
            if let Some((range, start)) = range.zip(start) {
                marks.push(RangeHighlight::new(range, Hsla::default()).with_foreground(shown.1));
                self.found.push((start..start + name.len(), name));
            }
        }
        state.update(cx, |state, cx| {
            // They are ranges of the text that the view shows.
            let _ = state.set_range_highlights(marks, cx);
        });
        self.shown = Some(shown);
    }

    /// The name that is drawn at `at`.
    fn at(&self, state: &TextViewState, at: Point<Pixels>) -> Option<&str> {
        let (text, _) = self.shown.as_ref()?;
        if self.found.is_empty() || *text != state.rendered_text() {
            return None;
        }
        // The nearest place in the text, which can be far from the pointer.
        let hit = state.source_offset_for_point(at)?;
        let (range, name) = (self.found.iter())
            .find(|(range, _)| (range.start..=range.end).contains(&hit.offset()))?;
        let caret = state.bounds_for_source_offset(hit.offset(), hit.affinity())?;
        let near = (at.x - caret.left()).abs() <= caret.size.height / 2.;
        let before = hit.offset() == range.start && at.x < caret.left();
        let behind = hit.offset() == range.end && at.x > caret.left();
        let in_row = caret.top() <= at.y && at.y <= caret.bottom();
        (near && in_row && !before && !behind).then_some(name)
    }
}

/// The names of files in code font that are no part of a link, each with the
/// range of its code in `text`.
fn names(text: &str) -> Vec<(Range<usize>, String)> {
    let mut names = Vec::new();
    if text.contains('`') {
        // The parser panics on some texts, and this one comes from outside.
        let parse = || to_mdast(text, &ParseOptions::gfm());
        if let Ok(Ok(tree)) = std::panic::catch_unwind(parse) {
            collect(&tree, &mut names);
        }
    }
    names.retain(|(range, _)| text.get(range.clone()).is_some());
    names
}

fn collect(node: &Node, names: &mut Vec<(Range<usize>, String)>) {
    match node {
        Node::Link(_) | Node::LinkReference(_) => {}
        Node::InlineCode(code) if names_file(&code.value) => {
            if let Some(at) = &code.position {
                names.push((at.start.offset..at.end.offset, code.value.clone()));
            }
        }
        _ => {
            for child in node.children().into_iter().flatten() {
                collect(child, names);
            }
        }
    }
}

impl Panel {
    /// The name of a file that the message `entry` shows at `at`.
    fn name_at(&self, entry: &str, at: Point<Pixels>, cx: &App) -> Option<String> {
        let texts = self.texts.borrow();
        let text = texts.get(entry)?;
        text.names.at(text.state.read(cx), at).map(str::to_owned)
    }

    /// An answer whose names of files open with a click.
    pub(super) fn with_names(&self, entry: &str, view: TextView, cx: &mut Context<Self>) -> Div {
        let (pressed, moved) = (entry.to_owned(), entry.to_owned());
        div()
            .relative()
            .child(view)
            .capture_any_mouse_up(cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                let keys = event.modifiers;
                if event.button != MouseButton::Left
                    || event.click_count > 1
                    || keys.shift
                    || keys.alt
                {
                    return;
                }
                let Some(name) = this.name_at(&pressed, event.position, cx) else {
                    return;
                };
                let (frame, offset) = (&this.frame, this.scroll.offset());
                let press = this.press.take_if(|it| it.holds(&pressed, frame, offset));
                if press.is_some() {
                    this.open_file(&name, |folder| named_file(&name, folder), cx);
                }
            }))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let name = this.name_at(&moved, event.position, cx);
                let over = name.filter(|_| event.pressed_button.is_none());
                let over = over.map(|_| moved.clone());
                if this.over_name != over {
                    this.over_name = over;
                    cx.notify();
                }
            }))
            // The text sets a cursor of its own.
            .when(self.over_name.as_deref() == Some(entry), |text| {
                text.child(div().absolute().inset_0().cursor_pointer())
            })
    }

    /// Open the file that the target of a link stands for.
    pub(super) fn open_linked(&mut self, target: &str, cx: &mut Context<Self>) {
        self.open_file(target, |folder| linked_file(target, folder), cx);
    }

    /// Open a file on the machine of the agent. `file` tells which one it is
    /// from the folder in which the agent works.
    fn open_file(
        &mut self,
        named: &str,
        file: impl FnOnce(Option<&str>) -> Option<LinkedFile>,
        cx: &mut Context<Self>,
    ) {
        let folder = self.session().and_then(|session| session.cwd.clone());
        let route = self.route.clone();
        let opened = self.owner.update(cx, |workspace, cx| {
            workspace.open_file(route.source_token(), route.pane_id(), folder, file, cx)
        });
        if opened.unwrap_or(false) {
            return;
        }
        // A click should never do nothing.
        cx.write_to_clipboard(ClipboardItem::new_string(named.to_owned()));
        let named = excerpt(named, 120);
        self.problem = Some(format!("Neither a web page nor a file. Copied: {named}").into());
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::names;

    #[test]
    fn names_of_files_are_found_in_code_font_only() {
        let found = |text: &str| -> Vec<String> {
            let names = names(text).into_iter();
            names
                .map(|(range, name)| {
                    assert_eq!(text[range].trim_matches('`').trim(), name);
                    name
                })
                .collect()
        };
        let text = "Hier:\n\n`/w/before-after.png`\n\n- **Vorher:** `a.b` ü `docs/plan.md:12`.";
        assert_eq!(found(text), ["/w/before-after.png", "docs/plan.md:12"]);
        let table = "| File |\n| --- |\n| `Cargo.toml` |";
        assert_eq!(found(table), ["Cargo.toml"]);
        assert_eq!(found("**`` a`b.md ``** !`` a.md ``"), ["a.md"]);
        for text in [
            "",
            "A plain docs/plan.md stays.",
            "[`docs/plan.md`](https://example.com/plan.md)",
            "```sh\ncat `docs/plan.md`\n```",
            "Run `cat docs/plan.md` or `/release`.",
            "Not closed yet: `docs/plan.md",
            // The parser panics on this one.
            "`a.md`\n===\n---\nb\n===",
        ] {
            assert!(found(text).is_empty(), "{text}");
        }
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod view_tests {
    use crate::workspace::agent::{Entity, Panel};
    use crate::workspace::chrome::view_tests::with_view;
    use crate::workspace::command_tests::{attached_model, open_chat, pass, setup, Cli};
    use crate::workspace::{Command, WorkerCommand};
    use agentctl_protocol::{Author, AuthorKind};
    use gpui_kit::{base::TextSelection, point, px, size, Modifiers, MouseButton};
    use gpui_kit::{Pixels, Point, VisualTestContext};
    use splitty_client_core::external_links::Place;
    use tokio::sync::mpsc::Receiver;

    fn files(receiver: &mut Receiver<WorkerCommand>) -> Vec<String> {
        let commands = std::iter::from_fn(|| receiver.try_recv().ok());
        let files = commands.filter_map(|command| match command.kind() {
            Command::OpenFile { path, .. } => Some(path.clone()),
            _ => None,
        });
        files.collect()
    }

    /// Where the answer begins.
    fn says(window: &mut VisualTestContext, panel: &Entity<Panel>, text: &str) -> Point<Pixels> {
        window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_text("A prompt", text, cx)));
        for _ in 0..3 {
            pass(window, 0);
        }
        window.debug_bounds("agent-body-answer").unwrap().origin
    }

    fn drag(window: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
        let none = Modifiers::default();
        window.simulate_mouse_down(from, MouseButton::Left, none);
        window.simulate_mouse_move(to, MouseButton::Left, none);
        window.simulate_mouse_up(to, MouseButton::Left, none);
        pass(window, 0);
    }

    fn on(x: f32) -> Point<Pixels> {
        point(px(x), px(8.))
    }

    #[test]
    fn a_click_opens_the_file_that_stands_there_and_the_text_stays_as_it_is() {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, _, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
            window.simulate_resize(size(px(740.), px(900.)));
            let none = Modifiers::default();
            // As written, also where an address would mean another file.
            for (text, path) in [
                ("See `/w/before-after.png`.", "/w/before-after.png"),
                ("See `/w/%2e%2e/a.md` and more", "/w/%2e%2e/a.md"),
                ("See !`/w/private.md`", "/w/private.md"),
                ("See **`/w/plan.md:12`** too", "/w/plan.md"),
            ] {
                let at = says(window, &panel, text);
                files(&mut receiver);
                window.simulate_click(at + on(60.), none);
                window.run_until_parked();
                assert_eq!(files(&mut receiver), [path], "{text}");
                // Neither beside it nor with Shift, and a selection opens nothing.
                window.simulate_click(at + on(10.), none);
                window.simulate_click(at + on(500.), none);
                window.simulate_click(at + on(60.), Modifiers::shift());
                drag(window, at + on(1.), at + on(600.));
                assert!(files(&mut receiver).is_empty(), "{text}");
                let selected = window.update(TextSelection::selected_text);
                assert_eq!(selected.trim_end(), text.replace(['`', '*'], ""));
            }
            // The window keeps the place that was named until the file is there.
            for (text, place) in [
                ("See `/w/before-after.png`.", None),
                ("See `/w/plan.md:12` too", Some(Place::Lines(12, 12))),
                (
                    "See [the plan there](/w/plan.md#goal)",
                    Some(Place::Heading("goal".into())),
                ),
            ] {
                let at = says(window, &panel, text);
                window.simulate_click(at + on(60.), none);
                window.run_until_parked();
                let awaited = window.update(|_, cx| {
                    let awaited = view.read(cx).awaited_place.as_ref();
                    awaited.and_then(|it| it.fixture())
                });
                let path = files(&mut receiver).pop().unwrap();
                assert_eq!(awaited, place.map(|place| (path, place)), "{text}");
            }
            // Plain words and other code are no names.
            let at = says(window, &panel, "A plain /w/plan.md and `self.drag`");
            for x in [80., 170.] {
                window.simulate_click(at + on(x), none);
            }
            assert!(files(&mut receiver).is_empty());
        });
    }

    #[test]
    fn a_name_that_is_completed_keeps_the_selection_and_others_name_nothing() {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, _, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
            window.simulate_resize(size(px(740.), px(900.)));
            let at = says(window, &panel, "The first words.\n\nThen `/w/note.md");
            drag(window, at + on(1.), at + on(600.));
            let selected = window.update(TextSelection::selected_text);
            assert_eq!(selected.trim_end(), "The first words.");
            says(window, &panel, "The first words.\n\nThen `/w/note.md`");
            assert_eq!(window.update(TextSelection::selected_text), selected);

            // What another session writes is no answer of this agent.
            window.update(|window, cx| {
                panel.update(cx, |panel, cx| {
                    let change = |frame: &mut crate::workspace::agent::Frame| {
                        let answer = frame.entries.last_mut().unwrap();
                        answer.author = Author::new(AuthorKind::Peer, true);
                    };
                    panel.frame_fixture(change, window, cx)
                })
            });
            let at = says(window, &panel, "`/w/before-after.png`");
            files(&mut receiver);
            window.simulate_click(at + on(20.), Modifiers::default());
            window.run_until_parked();
            assert!(files(&mut receiver).is_empty());
            // The parser panics on this text, and the chat shows it.
            says(window, &panel, "`a.md`\n===\n---\nb\n===");
        });
    }
}

//! A message that the agent is writing looks like any other. When the history
//! has it, the recorded one takes its place in the same spot.
use super::*;
use worker::Writing;

/// It has no time yet, and its beginning can be missing.
pub(super) fn entry(writing: &Writing, s: &Session) -> Entry {
    let text = match writing.cut {
        true => format!("…\n\n{}", writing.text),
        false => writing.text.clone(),
    };
    let author = agentctl_protocol::Author::new(AuthorKind::Assistant, true);
    let mut entry = Entry::new(&writing.id, s.address.clone(), author, text);
    entry.role = Some(ConversationRole::Assistant);
    entry
}

/// The entry of `next` that has taken the place of this message.
fn successor<'a>(writing: &Writing, before: &Frame, next: &'a Frame) -> Option<&'a Entry> {
    let old = |entry: &Entry| before.entries.iter().any(|e| e.id == entry.id);
    let text = writing.text.trim();
    let mut new = next.entries.iter().filter(|e| !old(e) && !prompt(e));
    new.find(|e| {
        let recorded = e.text.trim();
        e.id == writing.id
            || recorded.starts_with(text)
            || (writing.cut && recorded.contains(text))
            || (!recorded.is_empty() && text.starts_with(recorded))
    })
}

impl Panel {
    /// The recorded message keeps the parsed text, and with it a selection. It
    /// stays unfolded, as it was read until now.
    pub(in crate::workspace::agent) fn record_writing(&mut self, next: &Frame) {
        let mut texts = self.texts.borrow_mut();
        for writing in &self.frame.writing {
            if next.writing.iter().any(|w| w.id == writing.id) {
                continue;
            }
            let Some(entry) = successor(writing, &self.frame, next) else {
                continue;
            };
            if let Some(text) = texts.remove(&writing.id) {
                texts.insert(entry.id.clone(), text);
            }
            self.expanded.insert(entry.id.clone());
        }
        let entries = next.entries.iter().map(|e| &e.id);
        let shown: HashSet<_> = entries.chain(next.writing.iter().map(|w| &w.id)).collect();
        texts.retain(|id, _| shown.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::{entry, successor, Frame, Writing};
    use agentctl_protocol::{Address, Session, SessionState, Status};

    #[test]
    fn a_recorded_message_follows_the_text_it_stands_for() {
        let session = Session::new(
            Address::new("claude", "one").unwrap(),
            SessionState::new(Status::Busy),
        );
        let writing = |id: &str, text: &str, cut| Writing {
            id: id.into(),
            text: text.into(),
            cut,
        };
        let entries = |texts: &[(&str, &str)]| {
            let entry = |(id, text): &(&str, &str)| entry(&writing(id, text, false), &session);
            Frame {
                entries: texts.iter().map(entry).collect(),
                ..Frame::default()
            }
        };
        let before = entries(&[("old", "One.\nTwo.")]);
        let next = entries(&[("old", "One.\nTwo."), ("new", "One.\nTwo.\nThree.")]);
        let follows = |writing: &Writing, next: &Frame| {
            let entry = successor(writing, &before, next);
            entry.map(|entry| entry.id.clone())
        };
        let new = Some("new".to_owned());
        assert_eq!(follows(&writing("w", "One.\nTwo.\n", false), &next), new);
        assert_eq!(follows(&writing("w", "Three.", false), &next), None);
        assert_eq!(follows(&writing("w", "Three.", true), &next), new);
        assert_eq!(follows(&writing("new", "Unlike", false), &next), new);
        assert_eq!(follows(&writing("w", "One.\n", false), &before), None);
        // Only the first block of the message is there.
        let more = writing("w", "One.\nTwo.\nThree.And so on", false);
        assert_eq!(follows(&more, &next), new);
        assert_eq!(entry(&writing("w", "End", true), &session).text, "…\n\nEnd");
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod view_tests {
    use super::{entry, Arc, Entity, Frame, Panel, Writing};
    use crate::workspace::chrome::view_tests::{click, with_view};
    use crate::workspace::command_tests::{attached_model, open_chat, pass, setup, Cli};
    use agentctl_protocol::{Activity, ActivityKind, ActivityStatus};
    use gpui_kit::{base::TextSelection, point, px, size, Modifiers, MouseButton};
    use gpui_kit::{Bounds, Pixels, VisualTestContext};

    fn host(
        window: &mut VisualTestContext,
        panel: &Entity<Panel>,
        change: impl FnOnce(&mut Frame),
    ) {
        window.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let mut next = (*panel.frame).clone();
                change(&mut next);
                panel.receive(Arc::new(next), window, cx);
            })
        });
        for _ in 0..3 {
            pass(window, 0);
            window.update(|window, cx| window.draw(cx).clear(cx));
        }
    }

    fn writes(window: &mut VisualTestContext, panel: &Entity<Panel>, text: &str) {
        let writing = Writing {
            id: "w".into(),
            text: text.into(),
            cut: false,
        };
        host(window, panel, |frame| frame.writing = vec![writing]);
    }

    fn records(window: &mut VisualTestContext, panel: &Entity<Panel>, id: &str) {
        host(window, panel, |frame| {
            let session = frame.sessions[0].clone();
            for writing in std::mem::take(&mut frame.writing) {
                let mut entry = entry(&writing, &session);
                entry.id = id.into();
                entry.at = Some("2099-01-01T12:00:02Z".into());
                frame.entries.push(entry);
            }
        });
    }

    fn body(window: &mut VisualTestContext, id: &'static str) -> Bounds<Pixels> {
        window.debug_bounds(id).expect("the message")
    }

    #[test]
    fn an_answer_grows_and_its_record_takes_the_same_place() {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, _, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
            window.simulate_resize(size(px(700.), px(600.)));
            let at_end =
                |window: &mut VisualTestContext| window.update(|_, cx| panel.read(cx).at_end());
            let offset = |window: &mut VisualTestContext| {
                window.update(|_, cx| panel.read(cx).scroll.offset())
            };
            // A step that ran before the answer, in one item with it.
            host(window, &panel, |frame| {
                let address = frame.sessions[0].address.clone();
                let (kind, done) = (ActivityKind::ToolCall, ActivityStatus::Completed);
                let mut step = Activity::new("step", address, kind, done, "Bash");
                step.at = Some("2099-01-01T12:00:01Z".into());
                frame.tools.push(step);
                // The day stands above the prompt.
                frame.entries.last_mut().unwrap().at = Some("2099-01-01T12:00:00Z".into());
            });
            writes(window, &panel, "Some words\n");
            let short = body(window, "agent-body-w");
            // Longer than what a message in the history shows at first.
            let lines = |n: usize| "One more line of the answer.\n\n".repeat(n);
            let long = format!("Some words\n\n{}", lines(80));
            writes(window, &panel, &long);
            assert!(at_end(window), "whoever reads the end follows it");
            let grown = body(window, "agent-body-w");
            assert!(grown.size.height > short.size.height * 20.);
            assert!(window.debug_bounds("agent-ellipsis-w").is_none());

            // Reading further up and with a selection.
            let up = window.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    let up = panel.scroll.offset() + point(px(0.), px(300.));
                    panel.scroll.set_offset(up);
                    cx.notify();
                    up
                })
            });
            pass(window, 0);
            let view = body(window, "agent-viewport");
            let line = point(view.left() + px(120.), view.top() + px(80.));
            let none = Modifiers::default();
            window.simulate_mouse_down(line, MouseButton::Left, none);
            window.simulate_mouse_move(line + point(px(120.), px(60.)), MouseButton::Left, none);
            window.simulate_mouse_up(line + point(px(120.), px(60.)), MouseButton::Left, none);
            pass(window, 0);
            let selected = window.update(TextSelection::selected_text);
            assert!(selected.contains("answer"), "{selected:?}");
            let longer = format!("{long}{}", lines(3));
            writes(window, &panel, &longer);
            assert_eq!(offset(window), up);
            assert_eq!(window.update(TextSelection::selected_text), selected);

            let last = body(window, "agent-body-w");
            records(window, &panel, "r");
            assert!(window.debug_bounds("agent-body-w").is_none());
            assert_eq!(body(window, "agent-body-r"), last);
            assert_eq!(offset(window), up);
            assert_eq!(window.update(TextSelection::selected_text), selected);
            assert!(window.debug_bounds("agent-ellipsis-r").is_none());
            click(window, "agent-latest");
            assert!(at_end(window));

            // The next conversation begins with an answer of the agent.
            host(window, &panel, |frame| frame.entries.clear());
            writes(window, &panel, "Hello");
            let first = body(window, "agent-body-w");
            assert!(first.top() < body(window, "agent-viewport").top() + px(160.));
        });
    }
}

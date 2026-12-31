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

/// The new entries of `next` that have taken the place of this message or of
/// its beginning: a CLI can record each block of the text on its own.
fn successors<'a>(writing: &Writing, before: &Frame, next: &'a Frame) -> Vec<&'a Entry> {
    let old = |entry: &Entry| before.entries.iter().any(|e| e.id == entry.id);
    let new = next.entries.iter().filter(|e| !old(e) && !prompt(e));
    let new = new.collect::<Vec<_>>();
    if let Some(entry) = new.iter().find(|entry| entry.id == writing.id) {
        return vec![entry];
    }
    let texts = new.iter().map(|entry| &*entry.text).collect::<Vec<_>>();
    // The host can have left out a beginning that equals an earlier message,
    // but the record has it. A wrong match only leaves a message unfolded.
    let (_, parts) = worker::settle(&writing.text, &texts, true);
    parts.into_iter().map(|index| new[index]).collect()
}

impl Panel {
    /// The recorded message keeps the parsed text, and with it a selection. It
    /// stays unfolded, as it was read until now.
    pub(in crate::workspace::agent) fn record_writing(&mut self, next: &Frame) {
        let mut texts = self.texts.borrow_mut();
        for writing in &self.frame.writing {
            let same = |w: &&Writing| w.id == writing.id;
            let now = next.writing.iter().find(same);
            if now.is_some_and(|now| now.text.starts_with(&writing.text)) {
                continue;
            }
            let successors = successors(writing, &self.frame, next);
            if let Some(first) = successors.first() {
                if let Some(text) = texts.remove(&writing.id) {
                    texts.insert(first.id.clone(), text);
                }
            }
            let ids = successors.iter().map(|entry| entry.id.clone());
            self.expanded.extend(ids);
        }
        drop(texts);
        self.retain_texts(next);
    }

    pub(in crate::workspace::agent) fn retain_texts(&self, next: &Frame) {
        let entries = self.earlier.entries().chain(&next.entries).map(|e| &e.id);
        let shown: HashSet<_> = entries.chain(next.writing.iter().map(|w| &w.id)).collect();
        self.texts.borrow_mut().retain(|id, _| shown.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::{entry, successors, Frame, Writing};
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
        let follow = |writing: &Writing, next: &Frame| {
            let entries = successors(writing, &before, next).into_iter();
            entries.map(|entry| entry.id.clone()).collect::<Vec<_>>()
        };
        let none: [&str; 0] = [];
        assert_eq!(follow(&writing("w", "One.\nTwo.\n", false), &next), ["new"]);
        assert_eq!(follow(&writing("w", "Other.", false), &next), none);
        // The host has found the first words in an earlier message.
        assert_eq!(follow(&writing("w", "\nThree.", false), &next), ["new"]);
        assert_eq!(follow(&writing("w", "Three.", true), &next), ["new"]);
        assert_eq!(follow(&writing("new", "Unlike", false), &next), ["new"]);
        assert_eq!(follow(&writing("w", "One.\n", false), &before), none);
        // Blocks of one message, the last one not recorded yet.
        let more = writing("w", "One.\nTwo.\nThree.And so on\nThe end", false);
        assert_eq!(follow(&more, &next), ["new"]);
        let blocks = [("new", "One.\nTwo.\nThree."), ("two", "And so on")];
        assert_eq!(follow(&more, &entries(&blocks)), ["new", "two"]);
        // The same without the beginning of the first block.
        let late = writing("w", "Two.\nThree.And so on\nThe end", true);
        assert_eq!(follow(&late, &next), ["new"]);
        assert_eq!(follow(&late, &entries(&blocks)), ["new", "two"]);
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
    use gpui_kit::{
        Bounds, Pixels, PlatformInput, ScrollDelta, ScrollEvent, TouchPhase, VisualTestContext,
    };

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
            window.simulate_resize(size(px(700.), px(1000.)));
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
            // Check before layout clamps the wheel offset on a short history.
            window.update(|window, cx| {
                assert_eq!(panel.read(cx).scroll.max_offset().y, px(0.));
                let up = ScrollEvent {
                    position: short.center(),
                    delta: ScrollDelta::Lines(point(0., 3.)),
                    touch_phase: TouchPhase::Moved,
                    ..Default::default()
                };
                window.dispatch_event(PlatformInput::Scroll(up), cx);
                assert!(panel.read(cx).at_end(), "Latest must stay disabled");
            });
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

            // The chat rests and returns, first as it was and then with more.
            host(window, &panel, |frame| {
                (frame.resume_sequence, frame.manual_resume) = (Some(0), true);
            });
            window.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.suspend();
                    assert!(panel.resume.is_some());
                    panel.wake(None, cx);
                })
            });
            for more in [3, 4] {
                window.update(|window, cx| {
                    let change = |frame: &mut Frame| {
                        frame.writing[0].text = format!("{long}{}", lines(more));
                    };
                    panel.update(cx, |panel, cx| panel.frame_fixture(change, window, cx))
                });
                for _ in 0..3 {
                    pass(window, 0);
                }
                assert_eq!(offset(window), up);
                assert_eq!(window.update(TextSelection::selected_text), selected);
            }

            let last = body(window, "agent-body-w");
            records(window, &panel, "r");
            assert!(window.debug_bounds("agent-body-w").is_none());
            assert_eq!(body(window, "agent-body-r"), last);
            assert_eq!(offset(window), up);
            assert_eq!(window.update(TextSelection::selected_text), selected);
            assert!(window.debug_bounds("agent-ellipsis-r").is_none());
            click(window, "agent-latest");
            assert!(at_end(window));

            // The first block of a message is recorded, the second goes on.
            let block = lines(80);
            writes(window, &panel, &format!("{block}Second block"));
            let both = body(window, "agent-body-w");
            host(window, &panel, |frame| {
                let mut first = entry(&frame.writing[0], &frame.sessions[0]);
                first.id = "b1".into();
                first.text = block.trim_end().into();
                first.at = Some("2099-01-01T12:00:03Z".into());
                frame.entries.push(first);
                frame.writing[0].text = "Second block".into();
            });
            assert!(window.debug_bounds("agent-ellipsis-b1").is_none());
            let first = body(window, "agent-body-b1");
            assert!(first.size.height > both.size.height - px(60.));
            assert!(at_end(window));
            records(window, &panel, "b2");
            assert!(window.debug_bounds("agent-ellipsis-b1").is_none());

            // The same where the chat has joined after the first line.
            let late = Writing {
                id: "w".into(),
                text: format!("{block}Second block"),
                cut: true,
            };
            host(window, &panel, |frame| frame.writing = vec![late]);
            let both = body(window, "agent-body-w");
            host(window, &panel, |frame| {
                let mut first = entry(&frame.writing[0], &frame.sessions[0]);
                first.id = "b3".into();
                first.text = format!("The first line\n{}", block.trim_end());
                first.at = Some("2099-01-01T12:00:04Z".into());
                frame.entries.push(first);
                frame.writing[0].text = "Second block".into();
                frame.writing[0].cut = false;
            });
            assert!(window.debug_bounds("agent-ellipsis-b3").is_none());
            let first = body(window, "agent-body-b3");
            assert!(first.size.height > both.size.height - px(90.));

            // Or where the host has found the first line in an earlier message.
            writes(window, &panel, &format!("\n{block}"));
            host(window, &panel, |frame| {
                let mut record = entry(&frame.writing.remove(0), &frame.sessions[0]);
                record.id = "b4".into();
                record.text = format!("Checking\n{}", block.trim_end());
                record.at = Some("2099-01-01T12:00:05Z".into());
                frame.entries.push(record);
            });
            assert!(window.debug_bounds("agent-ellipsis-b4").is_none());
            assert!(body(window, "agent-body-b4").size.height > first.size.height - px(60.));

            // The next conversation begins with an answer of the agent.
            host(window, &panel, |frame| frame.entries.clear());
            writes(window, &panel, "Hello");
            let first = body(window, "agent-body-w");
            assert!(first.top() < body(window, "agent-viewport").top() + px(160.));
        });
    }

    #[test]
    fn a_passage_in_a_live_answer_stays_in_view_across_a_resize() {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, _, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
            window.simulate_resize(size(px(1400.), px(700.)));
            let prose = "This paragraph wraps again in a narrower pane. ".repeat(45);
            let text = format!("{prose}\n\n```\nhere\n```\n\n{prose}");
            writes(window, &panel, &text);
            pass(window, 400);
            let block = |window: &mut VisualTestContext| {
                window.debug_bounds("agent-copy-code-here").unwrap().top()
            };
            let by = block(window) - body(window, "agent-viewport").center().y;
            window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_scroll_by(by, cx)));
            pass(window, 350);
            let before = block(window);
            for width in [950., 700., 540.] {
                window.simulate_resize(size(px(width), px(700.)));
                pass(window, 20);
            }
            for _ in 0..3 {
                pass(window, 350);
            }
            let after = block(window);
            assert!((after - before).abs() < px(70.), "{before} to {after}");
        });
    }

    #[test]
    fn loading_an_earlier_page_keeps_the_passage_and_follows_the_latest_again() {
        use splitty_client_core::agent::{Earlier, Request};
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, _, mut requests) = open_chat(window, &view, &mut receiver, &mut cli);
            window.simulate_resize(size(px(850.), px(640.)));
            host(window, &panel, |frame| {
                let mut reply = frame.entries[1].clone();
                reply.text = "A paragraph of a longer answer. ".repeat(9);
                frame.entries = (0..15)
                    .map(|i| {
                        reply.id = format!("current-{i}");
                        reply.clone()
                    })
                    .collect();
            });
            pass(window, 400);
            assert!(window.debug_bounds("agent-earlier").is_none());
            host(window, &panel, |frame| frame.earlier = true);
            let top = |window: &mut VisualTestContext| {
                window.update(|_, cx| panel.update(cx, |p, cx| p.fixture_scroll_to(0., cx)));
                pass(window, 0);
            };
            top(window);
            let before = body(window, "agent-body-current-1").top();
            click(window, "agent-earlier");
            let mut asked = || loop {
                if let Request::Earlier(address, before, answer) = requests.try_recv().unwrap() {
                    return (address, before, answer);
                }
            };
            let (address, first, answer) = asked();
            assert_eq!(first, "current-0");
            host(window, &panel, |frame| {
                let mut latest = frame.entries.remove(0);
                latest.id = "latest".into();
                frame.entries.push(latest);
            });
            let mut earlier = window.update(|_, cx| panel.read(cx).frame.entries[0].clone());
            assert_eq!(earlier.session, address);
            earlier.id = "previous".into();
            answer
                .send(Some(Earlier {
                    entries: vec![earlier.clone()],
                    more: true,
                }))
                .unwrap();
            for _ in 0..3 {
                pass(window, 20);
            }
            assert_eq!(body(window, "agent-body-current-1").top(), before);
            top(window);
            assert!(body(window, "agent-body-previous").size.height > px(0.));
            let saved = window.update(|_, cx| panel.read(cx).frame.entries.clone());
            host(window, &panel, |frame| {
                frame.problem = Some("History unavailable".into());
                frame.earlier = false;
                frame.entries.clear();
            });
            assert!(body(window, "agent-body-previous").size.height > px(0.));
            host(window, &panel, |frame| {
                frame.problem = None;
                frame.earlier = true;
                frame.entries = saved;
            });
            top(window);
            window.update(|_, cx| {
                let panel = panel.read(cx);
                assert_eq!(panel.saved().next().unwrap().id, "previous");
                assert_eq!(panel.frame.entries[0].id, "current-0");
            });
            click(window, "agent-earlier");
            let (_, first, late) = asked();
            assert_eq!(first, "previous");
            click(window, "agent-latest");
            earlier.id = "still-older".into();
            let _ = late.send(Some(Earlier {
                entries: vec![earlier.clone()],
                more: false,
            }));
            pass(window, 400);
            window.update(|_, cx| {
                let panel = panel.read(cx);
                assert!(panel.fixture_at_end());
                assert_eq!(panel.saved().next().unwrap().id, "current-0");
                assert_eq!(panel.saved().next_back().unwrap().id, "latest");
            });
            // Even the same anchor in another conversation cannot take
            // a page from the previous one.
            top(window);
            click(window, "agent-earlier");
            let (_, _, late) = asked();
            host(window, &panel, |frame| {
                let other = agentctl_protocol::Address::new("claude", "elsewhere").unwrap();
                let session = &mut frame.sessions[0];
                session.id = "elsewhere".into();
                session.address = other.clone();
                frame.target = Some(splitty_client_core::agent::Target::manual(other.clone()));
                for entry in &mut frame.entries {
                    entry.session = other.clone();
                }
            });
            let _ = late.send(Some(Earlier {
                entries: vec![earlier],
                more: false,
            }));
            pass(window, 400);
            window.update(|_, cx| {
                let panel = panel.read(cx);
                assert!(panel.earlier.entries().next().is_none());
                assert_eq!(panel.saved().next().unwrap().id, "current-0");
            });
        });
    }

    #[test]
    fn older_pages_can_return_to_a_recent_page_with_only_tools() {
        use splitty_client_core::agent::{Earlier, Request};
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, _, mut requests) = open_chat(window, &view, &mut receiver, &mut cli);
            window.simulate_resize(size(px(850.), px(900.)));
            let mut reply = window.update(|_, cx| panel.read(cx).frame.entries[1].clone());
            host(window, &panel, |frame| {
                frame.entries.clear();
                frame.earlier = true;
                let (kind, done) = (ActivityKind::ToolCall, ActivityStatus::Completed);
                let step = Activity::new("step", reply.session.clone(), kind, done, "Bash");
                frame.tools.push(step);
            });
            pass(window, 400);
            for i in (0..4).rev() {
                click(window, "agent-earlier");
                let (before, answer) = loop {
                    if let Request::Earlier(_, before, answer) = requests.try_recv().unwrap() {
                        break (before, answer);
                    }
                };
                assert_eq!(before.is_empty(), i == 3);
                reply.id = format!("older-{i}");
                answer
                    .send(Some(Earlier {
                        entries: vec![reply.clone()],
                        more: i > 0,
                    }))
                    .unwrap();
                pass(window, 100);
            }
            assert!(window.debug_bounds("agent-newer").is_some());
            click(window, "agent-newer");
            let mut next = std::iter::from_fn(|| requests.try_recv().ok());
            assert!(next.any(|r| matches!(r, Request::Earlier(_, id, _) if id.is_empty())));
            reply.id = "latest".into();
            host(window, &panel, |frame| frame.entries.push(reply));
            assert!(body(window, "agent-body-older-1").size.height > px(0.));
            host(window, &panel, |frame| frame.entries.clear());
            assert!(body(window, "agent-body-older-1").size.height > px(0.));
        });
    }

    /// The host tells the last records only, so a new one can push out the
    /// first. Whoever reads further up keeps the text where it is.
    #[test]
    fn what_is_read_stays_while_the_page_of_the_history_moves_on() {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, _, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
            window.simulate_resize(size(px(700.), px(600.)));
            let text = "Some words of an answer.\n\n".repeat(4);
            window.update(|_, cx| panel.update(cx, |panel, cx| panel.fixture_long(&text, cx)));
            pass(window, 0);
            // What the host has, whatever the panel shows of it.
            let mut page = window.update(|_, cx| panel.read(cx).frame.entries.clone());
            let mut go_on = |window: &mut VisualTestContext, id: &str| {
                let mut entry = page.remove(0);
                entry.id = id.into();
                page.push(entry);
                host(window, &panel, |frame| frame.entries.clone_from(&page));
            };
            for (jumps, ids) in [(false, ["n1", "n2", "n3"]), (true, ["n4", "n5", "n6"])] {
                window.update(|_, cx| {
                    panel.update(cx, |panel, cx| {
                        let at = panel.frame.entries.iter().position(|e| e.id == "m50");
                        panel.jump(at, cx);
                        if !jumps {
                            panel.anchor = None;
                        }
                    })
                });
                pass(window, 0);
                if jumps {
                    // The jump itself holds as well.
                    let there = body(window, "agent-body-m50");
                    go_on(window, "n0");
                    assert_eq!(body(window, "agent-body-m50"), there);
                }
                pass(window, 1200);
                // Reading on from there.
                window.update(|_, cx| {
                    panel.update(cx, |panel, cx| {
                        let further = panel.scroll.offset() - point(px(0.), px(150.));
                        panel.scroll.set_offset(further);
                        cx.notify();
                    })
                });
                pass(window, 0);
                let before = body(window, "agent-body-m51");
                for id in ids {
                    go_on(window, id);
                    assert_eq!(body(window, "agent-body-m51"), before, "{jumps} {id}");
                }
            }
            // Back at the end the chat follows again, whatever was jumped to.
            window.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    let end = point(px(0.), -panel.scroll.max_offset().y);
                    panel.scroll.set_offset(end);
                    cx.notify();
                })
            });
            pass(window, 0);
            for id in ["e1", "e2"] {
                go_on(window, id);
                window.update(|_, cx| {
                    let panel = panel.read(cx);
                    assert!(panel.at_end());
                    assert_eq!(panel.frame.entries.len(), 100);
                });
            }
        });
    }
    #[test]
    fn find_sees_words_before_and_after_the_record() {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, _, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
            writes(window, &panel, "uncommon uncommon");
            let key = window.update(|_, cx| {
                if cx.platform_info().is_mac() {
                    "cmd-f"
                } else {
                    "ctrl-f"
                }
            });
            window.simulate_keystrokes(key);
            window.simulate_keystrokes("u n c o m m o n");
            let check = |window: &mut VisualTestContext, at| {
                window.update(|_, cx| {
                    let p = panel.read(cx);
                    assert!(p.searching);
                    assert_eq!(p.hits(cx).len(), 2);
                    assert_eq!(p.search_at.get(), at);
                })
            };
            check(window, 0);
            window.simulate_keystrokes("enter");
            check(window, 1);
            records(window, &panel, "final");
            check(window, 1);
            writes(window, &panel, "another uncommon answer");
            window.update(|_, cx| {
                let p = panel.read(cx);
                let hits = p.hits(cx);
                assert_eq!(hits.len(), 3);
                assert_eq!(p.search_at.get(), 2);
                assert_eq!(hits[2].0, "final");
            });
            window.simulate_keystrokes("escape");
            window.update(|_, cx| assert!(!panel.read(cx).searching));
        })
    }
}

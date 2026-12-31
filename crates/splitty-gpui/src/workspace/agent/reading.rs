//! The place of whoever reads further up in a chat.
//!
//! A host tells the last records of a conversation only. With each new one the
//! first leaves, and all the text below it would move up. So the beginning of
//! what is shown stays as it is until the reader is back at the end.
use super::*;
use agentctl_protocol::Activity;

/// The messages that are shown at most. The first ones leave again after that.
const KEPT: usize = 600;

/// Keep a few more screens of text in the layout. Further down, keep just
/// the ID needed to ask for a page again, even for very long conversations.
#[derive(Default)]
pub(super) struct Pages {
    blocks: std::collections::VecDeque<(String, Vec<Entry>)>,
    newer: Vec<String>,
    /// The live page moved without an overlap. Leave the passage on
    /// screen until the reader asks for the page beside the live one.
    detached: bool,
    /// A live message can first meet its record in a page read by hand.
    recorded: HashSet<String>,
    complete: bool,
    pub(super) loading: Option<(bool, Task<()>)>,
    pub(super) failed: Option<bool>,
}

impl Pages {
    pub(super) fn entries(&self) -> impl DoubleEndedIterator<Item = &Entry> + Clone {
        self.blocks.iter().flat_map(|(_, entries)| entries)
    }

    pub(super) fn can_read(&self, newer: bool) -> bool {
        if newer {
            self.detached || !self.newer.is_empty()
        } else {
            !self.complete
        }
    }

    fn anchor(&self, newer: bool, frame: &Frame) -> Option<String> {
        if !frame.earlier || !self.can_read(newer) {
            return None;
        }
        let current = || {
            frame
                .entries
                .first()
                .map(|e| e.id.clone())
                .unwrap_or_default()
        };
        Some(if newer {
            self.newer.last().cloned().unwrap_or_else(current)
        } else {
            self.entries()
                .next()
                .map(|e| e.id.clone())
                .unwrap_or_else(current)
        })
    }

    pub(super) fn latest(&mut self) {
        *self = Self {
            recorded: std::mem::take(&mut self.recorded),
            ..Self::default()
        };
    }

    /// Keep a live reply out of the view once a read has found its ID.
    /// Earlier records never enter the host frame or settle a submission.
    fn cover(&mut self, frame: &mut Arc<Frame>) {
        for w in &frame.writing {
            if self.entries().any(|e| e.id == w.id) {
                self.recorded.insert(w.id.clone());
            }
        }
        if frame.writing.iter().any(|w| self.recorded.contains(&w.id)) {
            Arc::make_mut(frame)
                .writing
                .retain(|w| !self.recorded.contains(&w.id));
        }
    }

    pub(super) fn follow(&mut self, next: &mut Arc<Frame>) {
        if next.problem.is_some() || next.history_read == Some(false) {
            self.cover(next);
            return;
        }
        self.recorded
            .retain(|id| next.writing.iter().any(|w| &w.id == id));
        self.cover(next);
        if !next.earlier {
            self.latest();
            return;
        }
        let Some((before, _)) = self.blocks.back() else {
            return;
        };
        let now = next
            .entries
            .first()
            .map(|e| e.id.as_str())
            .unwrap_or_default();
        if self.newer.first().unwrap_or(before) == now {
            return;
        }
        // A page consisting entirely of tools has an empty anchor. When
        // text returns there might be a gap, or already an overlap.
        self.newer.clear();
        self.detached = true;
        let ids = next.entries.iter().map(|e| &e.id).collect::<HashSet<_>>();
        for (index, (_, entries)) in self.blocks.iter_mut().enumerate() {
            if let Some(at) = entries.iter().position(|e| ids.contains(&e.id)) {
                entries.truncate(at);
                self.blocks.truncate(index + usize::from(at > 0));
                self.detached = false;
                break;
            }
        }
        if let Some((before, _)) = self.blocks.back_mut() {
            *before = now.to_owned();
        } else {
            self.complete = false;
        }
    }

    fn add(&mut self, newer: bool, before: String, page: worker::Earlier, frame: &Frame) -> bool {
        const PAGES: usize = 3;
        // When the page nearest the gap has since left the layout, its
        // anchor now heads the stack of requests for newer messages.
        let rejoin = newer && self.detached && self.newer.len() <= 1;
        let mut ids = frame.entries.iter().map(|e| &e.id).collect::<HashSet<_>>();
        if !rejoin {
            ids.extend(self.entries().map(|e| &e.id));
        }
        if page
            .entries
            .iter()
            .any(|e| frame.address() != Some(&e.session) || e.id.is_empty() || !ids.insert(&e.id))
        {
            return false;
        }
        if page.entries.is_empty() {
            if newer || page.more {
                return false;
            }
            self.complete = true;
        } else if newer && !rejoin {
            self.newer.pop();
            self.blocks.push_back((before, page.entries));
            if self.blocks.len() > PAGES {
                self.blocks.pop_front();
                self.complete = false;
            }
        } else {
            if rejoin {
                self.latest();
            }
            self.complete = !page.more;
            self.blocks.push_front((before, page.entries));
            if self.blocks.len() > PAGES {
                if let Some((id, _)) = self.blocks.pop_back() {
                    self.newer.push(id);
                }
            }
        }
        true
    }
}

impl Panel {
    pub(super) fn saved(&self) -> impl DoubleEndedIterator<Item = &Entry> + Clone {
        self.earlier.entries().chain(&self.frame.entries)
    }

    pub(super) fn load_page(&mut self, newer: bool, cx: &mut Context<Self>) {
        let Some(address) = self.frame.address().cloned() else {
            return;
        };
        let Some(before) = self.earlier.anchor(newer, &self.frame) else {
            return;
        };
        if self.earlier.loading.is_some() {
            return;
        }
        let (answer, page) = tokio::sync::oneshot::channel();
        let request = Request::Earlier(address.clone(), before.clone(), answer);
        self.earlier.failed = None;
        if self.requests.try_send(request).is_err() {
            self.earlier.failed = Some(newer);
        } else {
            let task = cx.spawn(async move |panel, cx| {
                let page = page.await.ok().flatten();
                let _ = panel.update(cx, |panel, cx| {
                    let pages = &mut panel.earlier;
                    pages.loading = None;
                    if panel.frame.address() == Some(&address)
                        && pages.anchor(newer, &panel.frame).as_ref() == Some(&before)
                    {
                        if page.is_some_and(|p| pages.add(newer, before, p, &panel.frame)) {
                            pages.cover(&mut panel.frame);
                            panel.hit_cache.take();
                            panel.press = None;
                            panel.rests.set(true);
                            panel.retain_texts(&panel.frame);
                        } else {
                            pages.failed = Some(newer);
                        }
                    }
                    cx.notify();
                });
            });
            self.earlier.loading = Some((newer, task));
        }
        cx.notify();
    }
}

fn keep_events<T: worker::HistoryEvent + Clone>(
    shown: &[T],
    next: &mut Vec<T>,
    entries: &[Entry],
    start: OffsetDateTime,
    end: OffsetDateTime,
) {
    if shown.is_empty() {
        return;
    }
    let current: HashSet<_> = next.iter().map(|r| r.event_id().to_owned()).collect();
    let earlier = shown.iter().filter(|r| {
        !current.contains(r.event_id())
            && timestamp(Some(r.recorded_at()))
                .is_some_and(|at| at < end && r.on_page(at, start, entries))
    });
    next.extend(earlier.cloned());
    next.sort_by_cached_key(|r| timestamp(Some(r.recorded_at())));
    next.drain(..next.len().saturating_sub(KEPT));
}

/// Begins `next` with what `shown` begins with, where the two overlap.
pub(super) fn keep(shown: &Frame, next: &mut Arc<Frame>) {
    let Some(first) = next.entries.first() else {
        return;
    };
    let id = |e: &Entry| e.id.clone();
    let Some(gone) = shown.entries.iter().position(|e| e.id == first.id) else {
        // It can also reach further back than before.
        let begins = shown.entries.first().map(id);
        let before = next.entries.iter().position(|e| Some(id(e)) == begins);
        if let Some(before) = before.filter(|_| next.earlier) {
            Arc::make_mut(next).entries.drain(..before);
        }
        return;
    };
    let from = (gone + next.entries.len()).saturating_sub(KEPT).min(gone);
    let tools = |tools: &[Activity]| {
        let ids = tools.iter().map(|tool| tool.id.clone());
        ids.collect::<HashSet<_>>()
    };
    let told = tools(&next.tools);
    let steps = shown.tools.iter().take_while(|t| !told.contains(&t.id));
    let steps: Vec<_> = steps.cloned().collect();
    if from == gone && steps.is_empty() {
        return;
    }
    let next = Arc::make_mut(next);
    // Keep outcomes between the messages that remain on screen. Inside
    // the new page the current snapshot alone decides what to show.
    if from < gone {
        let start = timestamp(shown.entries[from].at.as_deref());
        let end = timestamp(next.entries[0].at.as_deref());
        if let (Some(start), Some(end)) = (start, end) {
            let entries = &shown.entries[from..gone];
            keep_events(
                &shown.subagent_results,
                &mut next.subagent_results,
                entries,
                start,
                end,
            );
            keep_events(
                &shown.chat_events,
                &mut next.chat_events,
                entries,
                start,
                end,
            );
        }
    }
    next.entries
        .splice(0..0, shown.entries[from..gone].iter().cloned());
    for step in &steps {
        if let Some(input) = shown.tool_inputs.get(&step.id) {
            let inputs = &mut next.tool_inputs;
            inputs.entry(step.id.clone()).or_insert(input.clone());
        }
    }
    next.tools.splice(0..0, steps);
    // The host tells the last pictures only, too.
    let pictures = shown.thumbnails.iter().filter(|old| {
        next.entries.iter().any(|e| e.id == old.entry)
            && next.thumbnails.iter().all(|t| t.entry != old.entry)
    });
    let pictures: Vec<_> = pictures.cloned().collect();
    next.thumbnails.splice(0..0, pictures);
}

#[cfg(test)]
mod tests {
    use super::{keep, Pages, KEPT};
    use agentctl_protocol::{Activity, ActivityKind, ActivityStatus, Address};
    use splitty_client_core::agent::Frame;
    use std::sync::Arc;

    fn frame(entries: std::ops::Range<usize>, tools: std::ops::Range<usize>) -> Arc<Frame> {
        let address = Address::new("claude", "one").unwrap();
        let entry = |n| {
            serde_json::from_value(serde_json::json!({
                "id": format!("m{n}"), "session": address.to_string(), "text": "Text",
                "author": {"kind": "assistant", "verified": false}, "timestamp": "2099-01-01T12:00:00Z",
            }))
            .unwrap()
        };
        let tool = |n| {
            let (kind, done) = (ActivityKind::ToolCall, ActivityStatus::Completed);
            Activity::new(format!("t{n}"), address.clone(), kind, done, "Bash")
        };
        Arc::new(Frame {
            entries: entries.map(entry).collect(),
            tools: tools.map(tool).collect(),
            ..Frame::default()
        })
    }

    fn names(frame: &Frame) -> (Vec<&str>, Vec<&str>) {
        (
            frame.entries.iter().map(|e| &*e.id).collect(),
            frame.tools.iter().map(|t| &*t.id).collect(),
        )
    }

    #[test]
    fn older_pages_can_be_read_in_both_directions_without_keeping_the_whole_conversation() {
        let mut pages = Pages::default();
        let mut live = frame(40..48, 0..0);
        let current = Arc::make_mut(&mut live);
        current.suggestion = Some(current.entries[0].session.clone());
        current.earlier = true;
        let page = |i| splitty_client_core::agent::Earlier {
            entries: frame(i..i + 10, 0..0).entries.clone(),
            more: i > 0,
        };
        for i in [30, 20, 10, 0] {
            let before = pages.anchor(false, &live).unwrap();
            assert_eq!(before, format!("m{}", i + 10));
            assert!(pages.add(false, before, page(i), &live));
        }
        assert!(pages.anchor(false, &live).is_none());
        assert_eq!(pages.entries().count(), 30);
        assert_eq!(pages.entries().next().unwrap().id, "m0");
        let next = pages.anchor(true, &live).unwrap();
        assert_eq!(next, "m40");
        // A changed transcript must not add another copy of visible messages.
        assert!(!pages.add(true, next.clone(), page(20), &live));
        let mut wrong = page(30);
        wrong.entries[0].session = Address::new("claude", "other").unwrap();
        assert!(!pages.add(true, next.clone(), wrong, &live));
        assert!(pages.add(true, next, page(30), &live));
        assert!(pages.anchor(true, &live).is_none());
        assert_eq!(pages.anchor(false, &live).unwrap(), "m10");
        assert_eq!(pages.entries().next_back().unwrap().id, "m39");
        assert_eq!(live.entries[0].id, "m40");

        // A feed that slept through the record can still offer it as live.
        let mut pages = Pages::default();
        let current = Arc::make_mut(&mut live);
        current.entries.clear();
        current.writing.push(splitty_client_core::agent::Writing {
            id: "m39".into(),
            text: "Text".into(),
            cut: false,
        });
        assert!(pages.add(false, String::new(), page(30), &live));
        let mut next = live.clone();
        pages.follow(&mut next);
        assert!(next.writing.is_empty());
        assert!(next.entries.is_empty());
        assert_eq!(pages.entries().next_back().unwrap().id, "m39");
        let mut joined = frame(37..42, 0..0);
        let head = Arc::make_mut(&mut joined);
        head.suggestion = live.suggestion.clone();
        head.earlier = true;
        pages.follow(&mut joined);
        assert_eq!(pages.entries().next_back().unwrap().id, "m36");
        assert!(!pages.can_read(true));
        // A disjoint recent page is no reason to remove the passage.
        let mut gap = frame(50..55, 0..0);
        let head = Arc::make_mut(&mut gap);
        head.suggestion = live.suggestion.clone();
        head.earlier = true;
        pages.follow(&mut gap);
        pages.follow(&mut gap);
        assert_eq!(pages.entries().next_back().unwrap().id, "m36");
        let next = pages.anchor(true, &gap).unwrap();
        assert_eq!(next, "m50");
        assert!(pages.add(true, next, page(40), &gap));
        assert_eq!(pages.entries().next_back().unwrap().id, "m49");
        assert!(!pages.can_read(true));
    }

    #[test]
    fn a_chat_keeps_its_beginning_while_the_page_of_the_host_moves() {
        let after = |shown: &Arc<Frame>, mut next: Arc<Frame>| {
            keep(shown, &mut next);
            next
        };
        let mut shown = frame(0..4, 0..4);
        let initial = Arc::make_mut(&mut shown);
        initial.entries[0].at = Some("2026-01-02T18:00:00.400Z".into());
        initial.entries[0].turn_id = Some("current".into());
        initial.chat_events.push(agentctl_protocol::ChatEvent {
            id: "interrupted".into(),
            at: "2026-01-02T18:00:00Z".into(),
            kind: agentctl_protocol::ChatEventKind::Turn {
                turn_id: Some("current".into()),
                outcome: agentctl_protocol::Outcome::Interrupted,
            },
        });
        initial
            .subagent_results
            .push(agentctl_protocol::SubagentResult {
                id: "one".into(),
                name: "Review".into(),
                at: "2026-01-02T18:01:00Z".into(),
                agent: Address::new("claude", "one/subagent/a1").unwrap(),
                outcome: agentctl_protocol::Outcome::Completed,
                duration_ms: None,
            });
        initial.chat_events.push(agentctl_protocol::ChatEvent {
            id: "compact".into(),
            at: "2026-01-02T18:01:30Z".into(),
            kind: agentctl_protocol::ChatEventKind::Compaction,
        });
        let mut moving = frame(2..6, 3..6);
        Arc::make_mut(&mut moving).entries[0].at = Some("2026-01-02T18:02:00Z".into());
        let kept = after(&shown, moving.clone());
        assert_eq!(kept.subagent_results, shown.subagent_results);
        assert_eq!(kept.chat_events, shown.chat_events);
        Arc::make_mut(&mut moving)
            .chat_events
            .clone_from(&shown.chat_events);
        Arc::make_mut(&mut moving)
            .subagent_results
            .clone_from(&shown.subagent_results);
        let again = after(&kept, moving);
        assert_eq!(again.subagent_results.len(), 1);
        assert_eq!(again.chat_events.len(), 2);
        assert!(after(&shown, frame(8..12, 8..12)).chat_events.is_empty());
        assert!(after(&shown, frame(8..12, 8..12))
            .subagent_results
            .is_empty());
        let next = after(&shown, frame(2..6, 3..6));
        assert_eq!(names(&next), names(&frame(0..6, 0..6)));
        // Again, and with a page of tools alone.
        let next = after(&next, frame(5..7, 9..12));
        let (entries, tools) = names(&next);
        assert_eq!(entries, names(&frame(0..7, 0..0)).0);
        assert_eq!(tools.len(), 6 + 3);
        // A complete read has no button to fetch the extra messages.
        let next = after(&frame(3..6, 0..0), frame(0..7, 0..0));
        assert_eq!(names(&next), names(&frame(0..7, 0..0)));
        // Nothing says what is between the two.
        let next = after(&shown, frame(8..12, 8..12));
        assert_eq!(names(&next), names(&frame(8..12, 8..12)));
        assert!(after(&shown, frame(0..0, 0..0)).entries.is_empty());
        let next = after(&frame(0..KEPT, 0..0), frame(KEPT - 1..KEPT + 9, 0..0));
        assert_eq!(next.entries.len(), KEPT);
        assert_eq!(next.entries[0].id, "m9");
    }
}

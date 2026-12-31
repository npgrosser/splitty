//! Native history events and tools occupy gaps between the recent messages.
use super::*;
use agentctl_protocol::{ChatEvent, ChatEventKind as Kind, Outcome, SubagentResult};

#[derive(Default)]
pub(super) struct Gap<'a> {
    pub(super) tools: Vec<&'a Activity>,
    events: Vec<Event<'a>>,
}

impl<'a> Gap<'a> {
    pub(super) fn append(&mut self, other: &mut Self) {
        self.tools.append(&mut other.tools);
        self.events.append(&mut other.events);
    }

    pub(super) fn has_events(&self) -> bool {
        !self.events.is_empty()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.tools.is_empty() && self.events.is_empty()
    }
}

#[derive(Clone, Copy)]
enum Record<'a> {
    Agent(&'a SubagentResult),
    Activity(&'a ChatEvent),
}

#[derive(Clone, Copy)]
struct Event<'a> {
    at: OffsetDateTime,
    record: Record<'a>,
}

impl<'a> Event<'a> {
    fn id(self) -> &'a str {
        match self.record {
            Record::Agent(r) => &r.id,
            Record::Activity(e) => &e.id,
        }
    }

    fn turn(self) -> Option<&'a str> {
        match self.record {
            Record::Activity(e) => worker::HistoryEvent::ended_turn(e),
            _ => None,
        }
    }

    fn group(self) -> Option<&'static str> {
        match self.record {
            Record::Agent(r) if r.outcome == Outcome::Completed => Some("agents"),
            Record::Activity(ChatEvent {
                kind:
                    Kind::Background {
                        outcome: Outcome::Completed,
                        ..
                    },
                ..
            }) => Some("background commands"),
            _ => None,
        }
    }
}

// Only conversation events can split a group of tools or move the reader.
// Hosts can also send decisions about individual calls in the same list.
fn visible_events(frame: &Frame) -> impl Iterator<Item = &ChatEvent> {
    frame.chat_events.iter().filter(|event| match event.kind {
        Kind::Permission { .. } | Kind::CommandDeclined | Kind::Unknown => false,
        Kind::Turn { outcome, .. } => matches!(outcome, Outcome::Failed | Outcome::Interrupted),
        Kind::Background { outcome, .. } => matches!(
            outcome,
            Outcome::Completed | Outcome::Failed | Outcome::Interrupted
        ),
        Kind::Compaction | Kind::ReviewStarted | Kind::ReviewEnded => true,
    })
}

pub(super) fn slots<'a>(
    frame: &'a Frame,
    times: &[Option<OffsetDateTime>],
    agents: bool,
    activity: bool,
) -> Vec<Gap<'a>> {
    let mut gaps: Vec<_> = (0..=times.len()).map(|_| Gap::default()).collect();
    place_tools(frame, times, &mut gaps);
    let mut add = |time: &str, record: Record<'a>| {
        let Some(at) = timestamp(Some(time)) else {
            return;
        };
        let event = Event { at, record };
        // A turn may have a seconds-resolution end while the individual
        // messages have milliseconds. The end follows its own messages.
        let after_turn = event.turn().and_then(|id| {
            frame
                .entries
                .iter()
                .rposition(|e| e.turn_id.as_deref() == Some(id))
                .map(|i| i + 1)
        });
        let index = after_turn
            .or_else(|| match record {
                // Some providers identify only the end record. It follows an
                // answer recorded in the same millisecond.
                Record::Activity(ChatEvent {
                    kind: Kind::Turn { .. },
                    ..
                }) => times.iter().position(|t| t.is_some_and(|b| b > at)),
                _ => slot_at(frame, times, at),
            })
            .unwrap_or(times.len());
        gaps[index].events.push(event);
    };
    if agents {
        for result in &frame.subagent_results {
            if matches!(
                result.outcome,
                Outcome::Completed | Outcome::Failed | Outcome::Interrupted
            ) {
                add(&result.at, Record::Agent(result));
            }
        }
    }
    if activity {
        for event in visible_events(frame) {
            add(&event.at, Record::Activity(event));
        }
        for gap in &mut gaps {
            gap.events.sort_by_key(|event| event.at);
        }
    }
    gaps
}

// Slots are gaps before messages, followed by a tail. A timestamp orders a
// record on the timeline but doesn't establish who caused it.
fn place_tools<'a>(frame: &'a Frame, times: &[Option<OffsetDateTime>], slots: &mut [Gap<'a>]) {
    let tail = frame.entries.len();
    for tool in &frame.tools {
        let at = timestamp(tool.at.as_deref());
        let index = if let Some(turn) = tool.turn_id.as_ref() {
            let same_turn = |e: &Entry| e.turn_id.as_ref() == Some(turn);
            // Without a clock, keep steps before the final answer. An
            // interrupted turn may have only a prompt and commentary.
            frame
                .entries
                .iter()
                .enumerate()
                .position(|(i, e)| {
                    same_turn(e)
                        && !e.is_user_input()
                        && match (at, times[i]) {
                            (Some(a), Some(b)) => a <= b,
                            _ => !matches!(
                                e.phase,
                                Some(Phase::Commentary | Phase::Partial | Phase::Summary)
                            ),
                        }
                })
                .or_else(|| frame.entries.iter().rposition(same_turn).map(|i| i + 1))
        } else {
            at.and_then(|at| slot_at(frame, times, at))
        };
        slots[index.unwrap_or(tail)].tools.push(tool);
    }
}

fn slot_at(frame: &Frame, times: &[Option<OffsetDateTime>], at: OffsetDateTime) -> Option<usize> {
    times.iter().enumerate().position(|(i, t)| {
        t.is_some_and(|b| b > at || (b == at && !frame.entries[i].is_user_input()))
    })
}

fn elapsed(ms: u64) -> String {
    let seconds = ms / 1_000;
    match seconds {
        0 => "<1s".into(),
        1..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!(
            "{}h {}m {}s",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        ),
    }
}

fn readable(frame: &Frame, agent: &Address) -> bool {
    let Some(parent) = frame.address() else {
        return false;
    };
    agent.backend() == parent.backend()
        && agent != parent
        && frame.sessions.iter().any(|s| {
            &s.address == agent
                && s.can_read
                && worker::is_subagent(s)
                && worker::starter(s).as_ref() == Some(parent)
        })
}

struct Line<'a> {
    label: String,
    status: &'static str,
    color: Hsla,
    detail: Option<String>,
    agent: Option<&'a Address>,
}

impl<'a> Event<'a> {
    fn line(self, cx: &App) -> Line<'a> {
        let theme = cx.theme();
        let plain = |label: &str, status, color| Line {
            label: label.into(),
            status,
            color,
            detail: None,
            agent: None,
        };
        let outcome = |label: &str, result| match result {
            Outcome::Completed => plain(label, "finished", theme.success),
            Outcome::Interrupted => plain(label, "interrupted", theme.warning),
            Outcome::Failed => plain(label, "failed", theme.danger),
            _ => plain(label, "", theme.muted_foreground),
        };
        match self.record {
            Record::Agent(result) => Line {
                detail: result.duration_ms.map(elapsed),
                agent: Some(&result.agent),
                ..outcome(&format!("Agent “{}”", result.name), result.outcome)
            },
            Record::Activity(event) => match &event.kind {
                Kind::Background {
                    name,
                    outcome: result,
                    exit_code,
                } => {
                    let label = name
                        .as_ref()
                        .map(|name| format!("Background command “{name}”"));
                    Line {
                        detail: exit_code.map(|code| format!("exit {code}")),
                        ..outcome(label.as_deref().unwrap_or("Background command"), *result)
                    }
                }
                Kind::Turn {
                    outcome: result, ..
                } => outcome("Turn", *result),
                Kind::Compaction => plain("Context", "compacted", theme.muted_foreground),
                Kind::ReviewStarted => plain("Review", "started", theme.info),
                Kind::ReviewEnded => plain("Review", "ended", theme.info),
                _ => plain("", "", theme.muted_foreground),
            },
        }
    }
}

impl Panel {
    pub(in crate::workspace::agent) fn chat_events_changed(&self, next: &Frame) -> bool {
        self.show_chat_events && visible_events(&self.frame).ne(visible_events(next))
    }

    /// Keep a tool group together up to the next recorded outcome. A tool
    /// without its own clock stays in its native order.
    pub(super) fn steps(&self, gap: &Gap, mut viewed: &[&Entry], cx: &mut Context<Self>) -> Div {
        let mut tools = gap.tools.as_slice();
        let mut events = gap.events.as_slice();
        if events.is_empty() {
            return self.tools(tools, viewed, cx);
        }
        let mut section = column();
        while let Some(first) = events.first() {
            let i = tools
                .iter()
                .position(|t| {
                    first
                        .turn()
                        .is_none_or(|id| t.turn_id.as_deref() != Some(id))
                        && timestamp(t.at.as_deref()).is_some_and(|at| at > first.at)
                })
                .unwrap_or(tools.len());
            if i > 0 {
                section = section.child(self.tools(&tools[..i], std::mem::take(&mut viewed), cx));
                tools = &tools[i..];
            }
            let next_tool = tools.first().and_then(|t| timestamp(t.at.as_deref()));
            let group = first.group();
            let count = events
                .iter()
                .take_while(|e| {
                    group.is_some()
                        && e.group() == group
                        && e.at - first.at < time::Duration::minutes(1)
                        && next_tool.is_none_or(|at| e.at < at)
                })
                .count();
            if let Some(group) = group.filter(|_| count >= 3) {
                let key = format!("finished-{group}-{}", first.id());
                let open = self.expanded.contains(&key);
                section = section.child(
                    row().mb_1().child(
                        Button::new(SharedString::from(key.clone()))
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            }))
                            .label(format!("{count} {group} finished"))
                            .debug_selector(|| "agent-results-group".into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.expanded.remove(&key) {
                                    this.expanded.insert(key.clone());
                                }
                                cx.notify();
                            })),
                    ),
                );
                if open {
                    for event in &events[..count] {
                        section = section.child(self.result_line(*event, cx));
                    }
                }
                events = &events[count..];
            } else {
                section = section.child(self.result_line(*first, cx));
                events = &events[1..];
            }
        }
        if !tools.is_empty() || !viewed.is_empty() {
            section = section.child(self.tools(tools, viewed, cx));
        }
        section
    }

    fn result_line(&self, event: Event<'_>, cx: &mut Context<Self>) -> impl IntoElement {
        let Line {
            label,
            status,
            color,
            detail,
            agent,
        } = event.line(cx);
        let parent = self.frame.address().cloned();
        let id = match event.record {
            Record::Agent(_) => format!("agent-result-{}", event.id()),
            Record::Activity(_) => format!("agent-event-{}", event.id()),
        };
        let agent = agent.filter(|a| readable(&self.frame, a)).cloned();
        let opens = agent.is_some();
        let mut tip = format!("{} · {label} {status}", clock(event.at));
        if let Some(detail) = &detail {
            tip.push_str(&format!(" · {detail}"));
        }
        if opens {
            tip.push_str(" · Open subagent history");
        }
        row()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .gap_2()
            .px_1()
            .mb_2()
            .rounded_md()
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .when_some(agent, |line, agent| {
                line.cursor_pointer()
                    .hover(|line| line.bg(cx.theme().muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.frame.address() == parent.as_ref() && readable(&this.frame, &agent)
                        {
                            this.open_subagent(agent.clone(), cx);
                        }
                    }))
            })
            .child(
                div()
                    .size(chrome_rems(8.))
                    .flex_none()
                    .rounded_full()
                    .bg(color),
            )
            .child(div().text_sm().min_w_0().truncate().child(label))
            .child(div().text_sm().flex_none().child(status))
            .children(detail.map(|text| caption(cx).flex_none().child(format!("· {text}"))))
            .when(!self.compact, |line| {
                line.child(caption(cx).ml_auto().flex_none().child(clock(event.at)))
            })
            .when(opens, |line| {
                line.child(
                    div()
                        .flex_none()
                        .debug_selector(|| "agent-result-open".into())
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .size(chrome_rems(14.))
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        elapsed, slots, timestamp, Address, AuthorKind, ConversationRole, Entry, Frame, Outcome,
        SubagentResult,
    };

    #[test]
    fn only_review_transitions_surround_a_tool_decision() {
        use agentctl_protocol::{ChatEvent, ChatEventKind as Kind};

        let frame = Frame {
            chat_events: [
                ("start", Kind::ReviewStarted),
                ("approved", Kind::Permission { granted: true }),
                ("refused", Kind::Permission { granted: false }),
                ("declined", Kind::CommandDeclined),
                ("end", Kind::ReviewEnded),
            ]
            .into_iter()
            .map(|(id, kind)| ChatEvent {
                id: id.into(),
                at: "2026-02-01T10:13:59Z".into(),
                kind,
            })
            .collect(),
            ..Frame::default()
        };
        let shown = slots(&frame, &[], false, true);
        let ids: Vec<_> = shown[0].events.iter().map(|event| event.id()).collect();
        assert_eq!(ids, ["start", "end"]);
    }

    #[test]
    fn subagent_results_follow_prompts_and_precede_simultaneous_answers() {
        use agentctl_protocol::{Author, ChatEvent, ChatEventKind};
        let parent = Address::new("codex", "one").unwrap();
        let at = "2026-02-01T10:13:59Z";
        let mut prompt = Entry::new(
            "q",
            parent.clone(),
            Author::new(AuthorKind::Unknown, false),
            "Question",
        );
        prompt.role = Some(ConversationRole::User);
        let mut answer = Entry::new(
            "a",
            parent,
            Author::new(AuthorKind::Assistant, true),
            "Answer",
        );
        answer.role = Some(ConversationRole::Assistant);
        let result = SubagentResult {
            id: "one".into(),
            name: "Review".into(),
            at: at.into(),
            agent: Address::new("codex", "two").unwrap(),
            outcome: Outcome::Completed,
            duration_ms: None,
        };
        answer.turn_id = Some("turn".into());
        let mut frame = Frame {
            chat_events: vec![
                ChatEvent {
                    id: "turn:end".into(),
                    at: "2026-02-01T10:13:59Z".into(),
                    kind: ChatEventKind::Turn {
                        turn_id: Some("turn".into()),
                        outcome: Outcome::Interrupted,
                    },
                },
                ChatEvent {
                    id: "future".into(),
                    at: at.into(),
                    kind: ChatEventKind::Unknown,
                },
                ChatEvent {
                    id: "no-time".into(),
                    at: "?".into(),
                    kind: ChatEventKind::Compaction,
                },
            ],
            entries: vec![prompt, answer],
            subagent_results: vec![
                result.clone(),
                SubagentResult {
                    id: "invalid".into(),
                    at: "?".into(),
                    ..result.clone()
                },
                SubagentResult {
                    id: "unknown".into(),
                    outcome: Outcome::Unknown,
                    ..result.clone()
                },
                SubagentResult {
                    id: "again".into(),
                    at: "2026-02-01T10:14:00Z".into(),
                    ..result
                },
            ],
            ..Frame::default()
        };
        let times = [timestamp(Some(at)); 2];
        let shown = slots(&frame, &times, true, true);
        assert_eq!(
            shown.iter().map(|g| g.events.len()).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        assert_eq!(shown[1].events[0].id(), "one");
        assert_eq!(shown[2].events[0].id(), "turn:end");
        assert_eq!(shown[2].events[1].id(), "again");
        assert!(slots(&frame, &times, false, false)
            .iter()
            .all(super::Gap::is_empty));
        // OpenCode's idle record has its own ID. Even without a matching
        // turn ID on the message, a tie places the end after the answer.
        frame.entries[1].turn_id = None;
        let shown = slots(&frame, &times, false, true);
        assert!(shown[1].is_empty());
        assert_eq!(shown[2].events[0].id(), "turn:end");
        assert_eq!(elapsed(60), "<1s");
        assert_eq!(elapsed(12_800), "12s");
        assert_eq!(elapsed(65_000), "1m 5s");
        assert_eq!(elapsed(5_507_000), "1h 31m 47s");
    }
}

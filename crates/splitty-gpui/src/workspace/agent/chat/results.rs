//! Native subagent outcomes occupy the gaps between recent messages.
use super::*;
use agentctl_protocol::{Outcome, SubagentResult};

#[derive(Clone, Copy)]
pub(super) struct Event<'a> {
    at: OffsetDateTime,
    result: &'a SubagentResult,
}

pub(super) fn slots<'a>(
    frame: &'a Frame,
    times: &[Option<OffsetDateTime>],
    show: bool,
) -> Vec<Vec<Event<'a>>> {
    if !show || frame.subagent_results.is_empty() {
        return Vec::new();
    }
    let mut slots = Vec::new();
    for result in &frame.subagent_results {
        if !matches!(
            result.outcome,
            Outcome::Completed | Outcome::Failed | Outcome::Interrupted
        ) {
            continue;
        }
        let Some(at) = timestamp(Some(&result.at)) else {
            continue;
        };
        if slots.is_empty() {
            slots.resize_with(times.len() + 1, Vec::new);
        }
        let index = slot_at(frame, times, at).unwrap_or(times.len());
        slots[index].push(Event { at, result });
    }
    slots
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

impl Panel {
    /// Keep a tool group together up to the next recorded outcome. A tool
    /// without its own clock stays in its native order.
    pub(super) fn steps(
        &self,
        mut tools: &[&Activity],
        mut viewed: &[&Entry],
        mut events: &[Event<'_>],
        cx: &mut Context<Self>,
    ) -> Div {
        if events.is_empty() {
            return self.tools(tools, viewed, cx);
        }
        let mut section = column();
        while let Some(first) = events.first() {
            let i = tools
                .iter()
                .position(|t| timestamp(t.at.as_deref()).is_some_and(|at| at > first.at))
                .unwrap_or(tools.len());
            if i > 0 {
                section = section.child(self.tools(&tools[..i], std::mem::take(&mut viewed), cx));
                tools = &tools[i..];
            }
            let next_tool = tools.first().and_then(|t| timestamp(t.at.as_deref()));
            let count = events
                .iter()
                .take_while(|e| {
                    e.result.outcome == Outcome::Completed
                        && e.at - first.at < time::Duration::minutes(1)
                        && next_tool.is_none_or(|at| e.at < at)
                })
                .count();
            if count >= 3 {
                let key = format!("finished-agents-{}", first.result.id);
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
                            .label(format!("{count} agents finished"))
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
        let result = event.result;
        let (status, color) = match result.outcome {
            Outcome::Completed => ("finished", cx.theme().success),
            Outcome::Failed => ("failed", cx.theme().danger),
            Outcome::Interrupted => ("interrupted", cx.theme().warning),
            _ => ("ended", cx.theme().muted_foreground),
        };
        let duration = result.duration_ms.map(elapsed);
        let agent = result.agent.clone();
        let parent = self.frame.address().cloned();
        let opens = readable(&self.frame, &agent);
        let id = result.id.clone();
        let label = format!("Agent “{}”", result.name);
        let mut tip = format!("{} · {label} {status}", clock(event.at));
        if let Some(duration) = &duration {
            tip.push_str(&format!(" · {duration}"));
        }
        if opens {
            tip.push_str(" · Open subagent history");
        }
        row()
            .id(SharedString::from(format!("agent-result-{id}")))
            .debug_selector(move || format!("agent-result-{id}"))
            .gap_2()
            .px_1()
            .mb_2()
            .rounded_md()
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .when(opens, |line| {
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
            .children(duration.map(|time| caption(cx).flex_none().child(format!("· {time}"))))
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
    fn subagent_results_follow_prompts_and_precede_simultaneous_answers() {
        use agentctl_protocol::Author;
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
        let frame = Frame {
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
        let shown = slots(&frame, &times, true);
        assert_eq!(shown.iter().map(Vec::len).collect::<Vec<_>>(), [0, 1, 1]);
        assert_eq!(shown[1][0].result.id, "one");
        assert_eq!(shown[2][0].result.id, "again");
        assert!(slots(&frame, &times, false).is_empty());
        assert_eq!(elapsed(60), "<1s");
        assert_eq!(elapsed(12_800), "12s");
        assert_eq!(elapsed(65_000), "1m 5s");
        assert_eq!(elapsed(5_507_000), "1h 31m 47s");
    }
}

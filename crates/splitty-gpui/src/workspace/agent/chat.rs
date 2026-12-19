//! Presentation only. Reading, pairing native calls and delivery stay in the worker.
use super::*;
use agentctl_protocol::Activity;
use chrono::NaiveDate;

fn clock(time: DateTime<Local>) -> String {
    time.format("%H:%M").to_string()
}

fn prompt(frame: &Frame, entry: &Entry) -> bool {
    frame.sent_here(entry)
        || (entry.is_user_input()
            && entry.author.kind != AuthorKind::Peer
            && entry.envelope.is_none())
}

#[derive(Default)]
struct PromptSteps {
    previous: Option<usize>,
    next: Option<usize>,
    position: Option<usize>,
    count: usize,
}

fn prompt_steps(frame: &Frame, anchor: Option<&str>) -> PromptSteps {
    let current = anchor
        .and_then(|id| frame.entries.iter().position(|e| e.id == id))
        .unwrap_or(frame.entries.len());
    let mut steps = PromptSteps::default();
    for (i, _) in frame
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| prompt(frame, e))
    {
        steps.count += 1;
        if i < current {
            steps.previous = Some(i);
        } else if i == current {
            steps.position = Some(steps.count);
        } else if steps.next.is_none() {
            steps.next = Some(i);
        }
    }
    steps
}

// Slots are gaps before messages, followed by a tail. A timestamp orders a
// record on the timeline but doesn't establish who caused it.
fn tool_slots<'a>(frame: &'a Frame, times: &[Option<DateTime<Local>>]) -> Vec<Vec<&'a Activity>> {
    let tail = frame.entries.len();
    let mut slots = vec![Vec::new(); tail + 1];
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
                            _ => !matches!(e.phase, Some(Phase::Commentary | Phase::Partial)),
                        }
                })
                .or_else(|| frame.entries.iter().rposition(same_turn).map(|i| i + 1))
        } else {
            at.and_then(|a| {
                times.iter().enumerate().position(|(i, t)| {
                    t.is_some_and(|b| b > a || (b == a && !frame.entries[i].is_user_input()))
                })
            })
        };
        slots[index.unwrap_or(tail)].push(tool);
    }
    slots
}

fn name(s: &Session) -> &'static str {
    backend_name(&s.backend)
}

pub(super) fn backend_name(backend: &str) -> &'static str {
    match backend {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "agy" => "Antigravity",
        "opencode" => "OpenCode",
        _ => "Agent",
    }
}

fn column() -> Div {
    div().flex().flex_col().min_w_0()
}

fn row() -> Div {
    div().flex().items_center().min_w_0()
}

fn centered(child: impl IntoElement) -> Div {
    column()
        .w_full()
        .flex_none()
        .items_center()
        .px_4()
        .child(column().w_full().max_w(chrome_rems(752.)).child(child))
}

fn caption(cx: &App) -> Div {
    div()
        .text_size(chrome_rems(12.))
        .line_height(chrome_rems(18.))
        .text_color(cx.theme().muted_foreground)
}

fn icon_button(id: impl Into<SharedString>, icon: IconName, label: &'static str) -> Button {
    Button::new(id.into())
        .ghost()
        .small()
        .icon(Icon::new(icon))
        .tooltip(label)
        .accessibility_label(label)
}

fn day(date: NaiveDate, today: NaiveDate, cx: &App) -> Div {
    let label = if date == today {
        "Today".to_string()
    } else if Some(date) == today.pred_opt() {
        "Yesterday".to_string()
    } else {
        date.format("%d %b %Y").to_string()
    };
    let rule = || div().flex_1().h(px(1.)).bg(cx.theme().border.opacity(0.55));
    row()
        .gap_3()
        .mb_5()
        .child(rule())
        .child(caption(cx).child(label))
        .child(rule())
}

// Only style paired inline delimiters. Agent output is inert, including
// links, image references and HTML. Copy always takes the native source.
fn inline(text: &str, cx: &App) -> StyledText {
    let mut out = String::new();
    let mut spans = Vec::new();
    let mut fence = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(marker) = fence {
            out.push_str(line);
            if trimmed.trim_end() == marker {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = &trimmed[..1];
            let length = trimmed
                .bytes()
                .take_while(|b| *b == marker.as_bytes()[0])
                .count();
            fence = Some(&trimmed[..length]);
            out.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some(i) = rest.find(['*', '`']) {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            let (mark, style) = if rest.starts_with("**") {
                (
                    "**",
                    HighlightStyle {
                        font_weight: Some(FontWeight::BOLD),
                        ..Default::default()
                    },
                )
            } else if rest.starts_with('`') && !rest.starts_with("``") {
                (
                    "`",
                    HighlightStyle {
                        color: Some(cx.theme().info),
                        background_color: Some(cx.theme().info.opacity(0.09)),
                        ..Default::default()
                    },
                )
            } else {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
                continue;
            };
            let after = &rest[mark.len()..];
            if let Some(end) = after.find(mark).filter(|end| *end > 0) {
                let start = out.len();
                out.push_str(&after[..end]);
                spans.push((start..out.len(), style));
                rest = &after[end + mark.len()..];
            } else {
                out.push_str(mark);
                rest = after;
            }
        }
        out.push_str(rest);
    }
    StyledText::new(out).with_highlights(spans)
}

impl Panel {
    fn message(
        &self,
        e: &Entry,
        s: &Session,
        time: Option<DateTime<Local>>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mine = prompt(&self.frame, e);
        let peer = e.author.kind == AuthorKind::Peer || e.envelope.is_some();
        let system = e.role == Some(ConversationRole::System);
        let progress = matches!(e.phase, Some(Phase::Commentary | Phase::Partial));
        let role = if self.frame.sent_here(e) {
            "Splitty"
        } else if mine {
            "Prompt"
        } else if peer {
            "Peer"
        } else if system {
            "System"
        } else if progress {
            "Progress"
        } else {
            name(s)
        };
        let expanded = self.expanded.contains(&e.id);
        let preview = if mine {
            excerpt(&e.text, 480)
        } else {
            preview_answer(&e.text)
        };
        let long = preview.len() < e.text.len();
        let text = if expanded { &e.text } else { preview };
        let id = e.id.clone();
        let entry = id.clone();
        let frame = self.frame.clone();
        let copied = self.copied.as_ref() == Some(&id);
        let copy = icon_button(
            format!("copy-{entry}"),
            if copied {
                IconName::Check
            } else {
                IconName::Copy
            },
            "Copy message",
        )
        .xsmall()
        .compact()
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(msg) = frame.entries.iter().find(|msg| msg.id == entry) {
                cx.write_to_clipboard(ClipboardItem::new_string(msg.text.clone()));
                this.copied = Some(entry.clone());
                cx.notify();
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(1400))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.copied = None;
                        cx.notify();
                    });
                })
                .detach();
            }
        }));
        let meta = row()
            .gap_2()
            .when(role != "Prompt", |d| {
                d.child(
                    div()
                        .text_size(chrome_rems(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if mine || system || progress || peer {
                            cx.theme().muted_foreground
                        } else {
                            cx.theme().foreground
                        })
                        .child(role),
                )
            })
            .when_some(time, |d, t| d.child(caption(cx).child(clock(t))))
            .when(long, |d| {
                d.child(
                    Button::new(SharedString::from(format!("expand-{id}")))
                        .ghost()
                        .xsmall()
                        .label(if expanded { "Show less" } else { "Show more" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.expanded.remove(&id) {
                                this.expanded.insert(id.clone());
                            }
                            cx.notify();
                        })),
                )
            })
            .when(self.prompts || self.searching, |d| {
                let key = e.id.clone();
                d.child(
                    Button::new(SharedString::from(format!("jump-{key}")))
                        .ghost()
                        .xsmall()
                        .label("In chat")
                        .debug_selector(|| "agent-jump".into())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.back_to_chat(Some(&key), window, cx);
                        })),
                )
            })
            .child(copy);
        let body = div()
            .text_size(chrome_rems(15.))
            .line_height(chrome_rems(23.))
            .min_w_0();
        if mine {
            return column()
                .items_end()
                .gap_1()
                .child(
                    body.max_w(relative(0.85))
                        .px_4()
                        .py_2p5()
                        .rounded(chrome_rems(17.))
                        .rounded_br(chrome_rems(5.))
                        .bg(cx.theme().info.opacity(
                            if self.flash.is_some() && self.anchor.as_ref() == Some(&e.id) {
                                0.40
                            } else {
                                0.15
                            },
                        ))
                        .child(text.to_owned()),
                )
                .child(meta);
        }
        let accent = agent_color(&s.backend, cx);
        row()
            .items_start()
            .gap_3()
            .child(
                row()
                    .flex_none()
                    .justify_center()
                    .rounded_full()
                    .size(chrome_rems(30.))
                    .bg(accent.opacity(0.13))
                    .child(
                        Icon::new(if peer || system {
                            IconName::MessageSquare
                        } else {
                            IconName::Sparkles
                        })
                        .size(chrome_rems(17.))
                        .text_color(accent),
                    ),
            )
            .child(
                column().flex_1().gap_1().child(meta).child(
                    body.when(progress || system, |d| {
                        d.text_color(cx.theme().muted_foreground)
                    })
                    .child(inline(text, cx)),
                ),
            )
    }

    fn tools(&self, tools: &[&Activity], cx: &mut Context<Self>) -> Div {
        let id = tools[0].id.clone();
        let open = self.open_tools.contains(&id);
        let failed = tools.iter().any(|t| t.status == ActivityStatus::Failed);
        let complete = tools.iter().all(|t| t.status == ActivityStatus::Completed);
        let color = if failed {
            cx.theme().danger
        } else if complete {
            cx.theme().success
        } else {
            cx.theme().muted_foreground
        };
        let icon = if failed {
            IconName::TriangleAlert
        } else if complete {
            IconName::CircleCheck
        } else {
            IconName::Wrench
        };
        let names = tools
            .iter()
            .take(3)
            .map(|t| excerpt(&t.name, 28))
            .collect::<Vec<_>>()
            .join(" · ");
        let count = if tools.len() == 1 {
            "1 tool".into()
        } else {
            format!("{} tools", tools.len())
        };
        let mut section = column().gap_1().mb_2();
        section = section.child(
            row()
                .gap_2()
                .pl_1()
                .child(Icon::new(icon).size(chrome_rems(15.)).text_color(color))
                .child(
                    Button::new(SharedString::from(format!("tools-{id}")))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        }))
                        .label(count)
                        .accessibility_label("Toggle tool activity")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.open_tools.remove(&id) {
                                this.open_tools.insert(id.clone());
                            }
                            cx.notify();
                        })),
                )
                .child(caption(cx).flex_1().truncate().child(names)),
        );
        if open {
            let mut steps = column()
                .gap_1()
                .ml_3()
                .border_l_1()
                .border_color(cx.theme().border)
                .pl_6();
            for tool in tools {
                steps =
                    steps.child(
                        row()
                            .gap_3()
                            .child(caption(cx).w(chrome_rems(38.)).child(
                                timestamp(tool.at.as_deref()).map(clock).unwrap_or_default(),
                            ))
                            .child(div().text_sm().flex_1().truncate().child(tool.name.clone()))
                            .child(
                                caption(cx)
                                    .text_color(match tool.status {
                                        ActivityStatus::Completed => cx.theme().success,
                                        ActivityStatus::Failed => cx.theme().danger,
                                        _ => cx.theme().muted_foreground,
                                    })
                                    .child(tool.status.to_string()),
                            ),
                    );
            }
            section = section.child(steps);
        }
        section
    }

    pub(super) fn reconcile_anchor(&mut self, next: &Frame) {
        let Some(id) = self.anchor.as_ref() else {
            return;
        };
        let index = next.entries.iter().position(|e| &e.id == id);
        if let Some(i) = index {
            if !self.prompts
                && !self.searching
                && self.frame.entries.get(i).is_none_or(|e| &e.id != id)
            {
                self.scroll.scroll_to_top_of_item(i);
            }
        } else {
            self.anchor = None;
            self.flash = None;
        }
    }

    fn jump(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.flash = None;
        self.anchor = index
            .and_then(|i| self.frame.entries.get(i))
            .map(|e| e.id.clone());
        if let Some(i) = index {
            self.scroll.scroll_to_top_of_item(i);
            self.flash = Some(cx.spawn(async move |panel, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1100))
                    .await;
                let _ = panel.update(cx, |panel, cx| {
                    panel.flash = None;
                    cx.notify();
                });
            }));
        } else {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn step_prompt(&mut self, forward: bool, cx: &mut Context<Self>) {
        let steps = prompt_steps(&self.frame, self.anchor.as_deref());
        if let Some(i) = if forward { steps.next } else { steps.previous } {
            self.jump(Some(i), cx);
        }
    }

    fn prompt_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers != Modifiers::alt()
            || !matches!(key.key.as_str(), "up" | "down")
            || self.prompts
            || self.searching
            || self.frame.selected().is_none()
            || GlobalState::is_in_deferred_context(cx)
            || self.owner.upgrade().is_none_or(|owner| {
                let owner = owner.read(cx);
                !owner.agent_current(&self.route) || owner.key_command(key, window, cx).is_some()
            })
        {
            return;
        }
        cx.stop_propagation();
        self.step_prompt(key.key == "down", cx);
    }

    fn prompt_navigation(&self, cx: &mut Context<Self>) -> Div {
        let steps = prompt_steps(&self.frame, self.anchor.as_deref());
        let mut nav = row().justify_end().gap_2();
        if steps.count > 0 {
            let label = match steps.position {
                Some(i) => format!("{i} / {}", steps.count),
                None if steps.count == 1 => "1 prompt".to_owned(),
                None => format!("{} prompts", steps.count),
            };
            nav = nav.child(
                row()
                    .gap_1()
                    .rounded_full()
                    .px_1()
                    .bg(cx.theme().muted.opacity(0.52))
                    .child(
                        icon_button(
                            "prev-prompt",
                            IconName::ChevronUp,
                            "Previous prompt · Alt+↑",
                        )
                        .debug_selector(|| "agent-previous".into())
                        .disabled(steps.previous.is_none())
                        .on_click(cx.listener(|this, _, _, cx| this.step_prompt(false, cx))),
                    )
                    .child(
                        caption(cx)
                            .text_center()
                            .min_w(chrome_rems(55.))
                            .child(label),
                    )
                    .child(
                        icon_button("next-prompt", IconName::ChevronDown, "Next prompt · Alt+↓")
                            .debug_selector(|| "agent-next".into())
                            .disabled(steps.next.is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.step_prompt(true, cx))),
                    ),
            );
        }
        nav.child(
            icon_button("latest", IconName::ArrowDownToLine, "Latest message")
                .label("Latest")
                .debug_selector(|| "agent-latest".into())
                .on_click(cx.listener(|this, _, _, cx| this.jump(None, cx))),
        )
    }

    fn back_to_chat(&mut self, entry: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.searching = false;
        self.prompts = false;
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        let index = entry.and_then(|id| self.frame.entries.iter().position(|e| e.id == id));
        self.jump(index, cx);
        self.focus.focus(window, cx);
    }

    fn history(&self, s: &Session, cx: &mut Context<Self>) -> AnyElement {
        let filtered = self.searching || self.prompts;
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut list = column()
            .id(if self.prompts {
                "agent-prompts-list"
            } else if filtered {
                "agent-results"
            } else {
                "agent-history"
            })
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_5()
            .gap_5()
            .when(!filtered, |list| list.track_scroll(&self.scroll));
        let times = self
            .frame
            .entries
            .iter()
            .map(|e| timestamp(e.at.as_deref()))
            .collect::<Vec<_>>();
        let slots = tool_slots(&self.frame, &times);
        let mut previous = None;
        let today = Local::now().date_naive();
        let mut empty = true;
        let n = self.frame.entries.len();
        for row in 0..n {
            let i = if filtered { n - row - 1 } else { row };
            let e = &self.frame.entries[i];
            if (self.prompts && !prompt(&self.frame, e))
                || (self.searching && !query.is_empty() && !e.text.to_lowercase().contains(&query))
            {
                continue;
            }
            empty = false;
            let mut item = column();
            if let Some(date) = times[i].map(|t| t.date_naive()) {
                if previous != Some(date) {
                    item = item.child(day(date, today, cx));
                    previous = Some(date);
                }
            }
            if !filtered && !slots[i].is_empty() {
                item = item.child(self.tools(&slots[i], cx));
            }
            list = list.child(centered(item.child(self.message(e, s, times[i], cx))));
        }
        if empty {
            list = list.child(centered(caption(cx).child(if filtered {
                "No matching messages"
            } else {
                "No messages yet"
            })));
        }
        let tail = &slots[self.frame.entries.len()];
        if !filtered && !tail.is_empty() {
            list = list.child(centered(self.tools(tail, cx)));
        }
        list.into_any_element()
    }

    fn header(&self, session: Option<&Session>, cx: &mut Context<Self>) -> Div {
        let owner = self.owner.clone();
        let route = self.route.clone();
        let mut head = agent_header(
            session
                .map(|s| s.backend.as_str())
                .or_else(|| self.launch.map(|l| l.cli.id())),
            session,
            self.frame.target.as_ref().is_some_and(|t| !t.automatic()),
            self.launch,
            self.compact,
            cx,
        );
        if session.is_some() {
            head = head
                .child(
                    icon_button("prompts", IconName::MessagesSquare, "Recent prompts")
                        .when(!self.compact, |b| b.label("Prompts"))
                        .debug_selector(|| "agent-prompts".into())
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.prompts {
                                this.back_to_chat(None, window, cx);
                            } else {
                                this.searching = false;
                                this.prompts = true;
                                this.focus.focus(window, cx);
                                cx.notify();
                            }
                        })),
                )
                .child(
                    icon_button("find", IconName::Search, "Find a message").on_click(cx.listener(
                        |this, _, window, cx| {
                            if this.searching {
                                this.back_to_chat(None, window, cx);
                            } else {
                                this.prompts = false;
                                this.searching = true;
                                this.search.update(cx, |s, cx| s.focus(window, cx));
                                cx.notify();
                            }
                        },
                    )),
                );
        }
        head.when_some(self.frame.target.as_ref(), |head, t| {
            head.child(
                icon_button("change", IconName::ArrowLeftRight, "Change session")
                    .disabled(self.sending)
                    .tooltip(format!("Change session · {}", t.address))
                    .on_click(cx.listener(|this, _, _, cx| this.choose(None, cx))),
            )
        })
        .child(mode_switch(owner, &route, true, self.compact))
    }

    fn footer(&self, s: &Session, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let children = self
            .frame
            .sessions
            .iter()
            .filter(|child| child.parent.as_ref() == Some(&s.address))
            .collect::<Vec<_>>();
        let count = children.len();
        let mode = worker::mode(s);
        let mut area = column().pt_1().pb_4().gap_2().when(
            !self.prompts && !self.searching && !self.frame.entries.is_empty(),
            |d| d.child(self.prompt_navigation(cx)),
        );
        let mut details = column().gap_1();
        if self.details {
            for child in children {
                let name = child
                    .agent_name
                    .as_ref()
                    .or(child.agent_role.as_ref())
                    .or(child.name.as_ref())
                    .unwrap_or(&child.id)
                    .clone();
                details = details.child(
                    row()
                        .gap_2()
                        .child(
                            Icon::new(IconName::GitFork)
                                .size(chrome_rems(14.))
                                .text_color(muted),
                        )
                        .child(div().flex_1().truncate().child(name))
                        .child(caption(cx).child(child.state.status.to_string())),
                );
            }
            if let Some(usage) = &self.frame.usage {
                details = details.child(caption(cx).child(usage.clone()));
            }
            for receipt in self.frame.delivery.iter().skip(1) {
                details = details.child(caption(cx).child(receipt.label.clone()));
            }
        }
        if let Some(t) = &self.frame.target {
            if !t.automatic() || self.details {
                area = area.child(caption(cx).child(format!(
                    "{} · {}",
                    if t.automatic() {
                        "Linked by process"
                    } else {
                        "Linked manually"
                    },
                    t.address
                )));
            }
        }
        if self.details {
            area = area.child(
                div()
                    .id("session-details")
                    .max_h(chrome_rems(115.))
                    .overflow_y_scroll()
                    .child(details),
            );
        }
        if let Some(last) = self.frame.delivery.first() {
            area = area.child(caption(cx).child(last.label.clone()));
        }
        let toggle = Button::new("activity")
            .ghost()
            .xsmall()
            .icon(Icon::new(if self.details {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .label(match count {
                0 => "Details".to_string(),
                1 => "1 subagent".to_string(),
                _ => format!("{count} subagents"),
            })
            .tooltip("Session details, subagents and token usage")
            .on_click(cx.listener(|this, _, _, cx| {
                this.details = !this.details;
                let _ = this.requests.try_send(Request::Details(this.details));
                cx.notify();
            }));
        if let Some(mode) = mode {
            let queue = mode == ReceiveMode::Queue;
            let disabled = self.sending || self.draft.read(cx).value().trim().is_empty();
            let retry = self.requires_click(cx);
            if retry {
                area = area.child(
                    caption(cx)
                        .text_color(cx.theme().warning)
                        .child("Check history before retrying. Click the arrow to send again."),
                );
            }
            let action = if retry {
                "Retry message"
            } else if queue {
                "Queue message"
            } else {
                "Send to inbox"
            };
            let label = if self.sending {
                "Sending…"
            } else if queue {
                "Queue"
            } else {
                "Native inbox"
            };
            area = area.child(
                column()
                    .rounded(chrome_rems(18.))
                    .px_3()
                    .py_2()
                    .gap_1()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted.opacity(0.58))
                    .child(
                        div()
                            .h(chrome_rems(48.))
                            // The textarea emits PressEnter and propagates the action on submit.
                            // Consume it here so platform fallback cannot also insert a newline.
                            .on_action(|_: &gpui_kit::base::input::Enter, _, cx| {
                                cx.stop_propagation()
                            })
                            .child(
                                Textarea::new(&self.draft)
                                    .appearance(false)
                                    .bordered(false)
                                    .size_full()
                                    .aria_label("Message the agent"),
                            ),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(
                                Icon::new(IconName::Inbox)
                                    .size(chrome_rems(15.))
                                    .text_color(muted),
                            )
                            .child(caption(cx).truncate().child(label))
                            .child(toggle)
                            .child(div().flex_1())
                            .child(
                                Button::new("send")
                                    .debug_selector(|| "agent-send".into())
                                    .primary()
                                    .rounded(px(24.))
                                    .icon(Icon::new(IconName::ArrowUp))
                                    .accessibility_label(action)
                                    .tooltip(if retry {
                                        action.to_string()
                                    } else {
                                        format!("{action} · Enter   /   New line · Shift+Enter")
                                    })
                                    .disabled(disabled)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.send(window, cx)),
                                    ),
                            ),
                    ),
            );
        } else {
            let wait = waiting(s);
            let color = if wait { cx.theme().warning } else { muted };
            let owner = self.owner.clone();
            let route = self.route.clone();
            area = area.child(
                row()
                    .rounded_lg()
                    .p_3()
                    .gap_2()
                    .bg(color.opacity(0.10))
                    .child(
                        Icon::new(if wait {
                            IconName::Clock
                        } else {
                            IconName::MessageSquare
                        })
                        .size(chrome_rems(16.))
                        .text_color(color),
                    )
                    .child(div().flex_1().min_w_0().text_color(color).child(if wait {
                        status(s, self.waiting)
                    } else {
                        "Read only".to_owned()
                    }))
                    .child(toggle)
                    .child(
                        Button::new("continue")
                            .small()
                            .icon(Icon::new(IconName::Terminal))
                            .when(!self.compact, |b| b.label("Open terminal"))
                            .accessibility_label("Open terminal")
                            .tooltip("Open terminal")
                            .on_click(move |_, window, cx| {
                                let _ = owner
                                    .update(cx, |owner, cx| owner.switch_agent(&route, window, cx));
                            }),
                    ),
            );
        }
        centered(area)
    }
}

// Shared geometry keeps the switch in place across both surfaces.
pub(super) fn agent_header(
    backend: Option<&str>,
    session: Option<&Session>,
    manual: bool,
    launch: Option<AgentLaunch>,
    compact: bool,
    cx: &App,
) -> Div {
    let mut head = row()
        .px(if compact {
            chrome_rems(8.)
        } else {
            chrome_rems(12.)
        })
        .py_1p5()
        .gap_2()
        .flex_none()
        .bg(cx.theme().background)
        .border_b_1()
        .border_color(cx.theme().border.opacity(0.65));
    let Some(backend) = backend else {
        return head.child(
            div()
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .child("Agent sessions"),
        );
    };
    let (label, color) = match session {
        Some(s) => {
            let state = status(s, None);
            (
                if manual {
                    format!("Manual link · {state}")
                } else {
                    state
                },
                status_color(s, cx),
            )
        }
        None if launch.is_some() => ("Unlinked".to_string(), cx.theme().muted_foreground),
        None => ("CLI detected".to_string(), cx.theme().muted_foreground),
    };
    head = head.when(!compact, |h| {
        h.child(
            Icon::new(IconName::Sparkles)
                .size(chrome_rems(16.))
                .text_color(agent_color(backend, cx)),
        )
    });
    head.when(launch.is_some_and(|l| l.expert), |head| {
        head.child(
            caption(cx)
                .text_color(cx.theme().danger)
                .flex_none()
                .child("YOLO launch"),
        )
    })
    .child(
        div()
            .truncate()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(backend_name(backend)),
    )
    .child(
        div()
            .flex_none()
            .rounded_full()
            .size(chrome_rems(6.))
            .bg(color),
    )
    .child(
        caption(cx)
            .min_w_0()
            .flex_1()
            .truncate()
            .text_color(color)
            .child(label),
    )
}

fn status_color(s: &Session, cx: &App) -> Hsla {
    if s.state.stale == Some(true) {
        cx.theme().muted_foreground
    } else if waiting(s) {
        cx.theme().warning
    } else {
        match s.state.status {
            Status::Idle => cx.theme().success,
            Status::Busy => cx.theme().info,
            Status::Failed => cx.theme().danger,
            _ => cx.theme().muted_foreground,
        }
    }
}

fn agent_color(backend: &str, cx: &App) -> Hsla {
    if backend == "claude" {
        rgb(0xe88761).into()
    } else {
        cx.theme().info
    }
}

fn preview_answer(text: &str) -> &str {
    let end = text.char_indices().nth(1600).map_or(text.len(), |(i, _)| i);
    &text[..text[..end]
        .match_indices('\n')
        .nth(15)
        .map_or(end, |(i, _)| i)]
}

impl Render for Panel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.frame.selected();
        let owner = cx.entity().downgrade();
        let compact = self.compact;
        let mut root = column()
            .on_children_prepainted(move |children, window, _| {
                let Some(header) = children.first() else {
                    return;
                };
                let narrow = header.size.width < window.rem_size() * 32.;
                if narrow != compact {
                    let owner = owner.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = owner.update(cx, |panel, cx| {
                            panel.compact = narrow;
                            if panel.anchor.is_none()
                                && panel.scroll.max_offset().y + panel.scroll.offset().y <= px(3.)
                            {
                                panel.scroll.scroll_to_bottom();
                            }
                            cx.notify();
                        });
                    });
                }
            })
            .id("agent-view")
            .debug_selector(|| "agent-panel".into())
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::prompt_key))
            .size_full()
            .min_h_0()
            .text_sm()
            .text_color(cx.theme().foreground)
            .bg(cx.theme().background)
            .child(self.header(session, cx));
        if session.is_none() || self.searching || self.prompts {
            let mut strip = row().gap_2().py_2();
            if !self.prompts {
                strip = strip
                    .child(
                        Icon::new(IconName::Search)
                            .size(chrome_rems(15.))
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(div().flex_1().min_w_0().child(Input::new(&self.search)));
            } else {
                strip = strip.child(div().flex_1().child("Recent prompts"));
            }
            if session.is_some() {
                strip = strip.child(
                    Button::new("close-filter")
                        .small()
                        .ghost()
                        .label("Back to chat")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.back_to_chat(None, window, cx)),
                        ),
                );
            }
            root = root.child(centered(strip));
        }
        if let Some(problem) = self.problem.or(self.frame.problem.as_deref()) {
            root = root.child(centered(
                div()
                    .text_color(cx.theme().warning)
                    .child(problem.to_owned()),
            ));
        }
        if let Some(s) = session {
            root.child(self.history(s, cx)).child(self.footer(s, cx))
        } else {
            root.child(self.picker(cx))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        clock, timestamp, tool_slots, Activity, ActivityStatus, Address, AuthorKind,
        ConversationRole, Entry, Frame, Local, Phase,
    };
    use agentctl_protocol::{ActivityKind, Author};
    #[test]
    fn native_clocks_are_local_and_never_fabricated() {
        let instant = timestamp(Some("2026-03-01T04:05:06+02:00")).unwrap();
        assert_eq!(Some(instant), timestamp(Some("2026-03-01T02:05:06Z")));
        assert_eq!(
            clock(instant),
            instant.with_timezone(&Local).format("%H:%M").to_string()
        );
        assert_eq!(timestamp(None), None);
        assert_eq!(timestamp(Some("invalid")), None);
    }

    #[test]
    fn tool_placement_respects_interruption_unbound_records_and_native_times() {
        let address = Address::new("fake", "test").unwrap();
        let mut frame = Frame::default();
        for (i, turn) in ["a", "a", "b", "b"].into_iter().enumerate() {
            let mut entry = Entry::new(
                format!("e{i}"),
                address.clone(),
                Author::new(AuthorKind::Unknown, false),
                "text",
            );
            entry.turn_id = Some(turn.into());
            entry.role = Some(if i % 2 == 0 {
                ConversationRole::User
            } else {
                ConversationRole::Assistant
            });
            entry.at = Some(format!("2026-01-02T18:0{i}:00Z"));
            frame.entries.push(entry);
        }
        frame.entries[1].phase = Some(Phase::Commentary);
        for (id, turn, at) in [
            ("interrupted", Some("a"), Some("2026-01-02T18:01:35Z")),
            ("time", None, Some("2026-01-02T18:02:00Z")),
            ("unrelated", Some("z"), Some("2026-01-02T18:02:20Z")),
            ("no time", Some("b"), None),
        ] {
            let mut tool = Activity::new(
                id,
                address.clone(),
                ActivityKind::ToolCall,
                ActivityStatus::Started,
                "Read",
            );
            tool.turn_id = turn.map(str::to_string);
            tool.at = at.map(str::to_string);
            frame.tools.push(tool);
        }
        let times: Vec<_> = frame
            .entries
            .iter()
            .map(|e| timestamp(e.at.as_deref()))
            .collect();
        let slots = tool_slots(&frame, &times);
        assert_eq!(slots[2][0].id, "interrupted");
        assert_eq!(slots[3][0].id, "time");
        assert_eq!(slots[3][1].id, "no time");
        assert_eq!(slots[4][0].id, "unrelated");
    }
}

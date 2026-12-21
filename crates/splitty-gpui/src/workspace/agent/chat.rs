//! Presentation only. Reading, pairing native calls and delivery stay in the worker.
mod activity;
mod completion;
mod settings;
pub(super) use settings::Settings;
mod text;
mod tools;
use super::*;
use crate::terminal::{pasted, Pasted, PastedFile};
use crate::workspace::shell_profiles::agent_color;
use agentctl_protocol::Activity;
use gpui_kit::component::input::Paste;
use time::Date;

// Only unwrap exact, paired Claude CLI paste boundaries. Never interpret
// arbitrary tags, partial records or examples in assistant output.
fn claude_pastes(text: &str) -> std::borrow::Cow<'_, str> {
    let mut clean = String::new();
    let mut start = 0;
    let mut offset = 0;
    let mut pending = None;
    for line in text.split_inclusive('\n') {
        let marker = line.trim_end_matches(['\r', '\n']);
        if let Some(id) = marker
            .strip_prefix("<pasted_content id=\"")
            .and_then(|s| s.strip_suffix("\">"))
            .filter(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            pending = Some((id, offset, offset + line.len()));
        } else if let Some((id, opening, content)) = pending {
            if marker
                .strip_prefix("</pasted_content id=\"")
                .and_then(|s| s.strip_suffix("\">"))
                == Some(id)
            {
                clean.push_str(&text[start..opening]);
                clean.push_str(&text[content..offset]);
                start = offset + line.len();
                pending = None;
            }
        }
        offset += line.len();
    }
    if start == 0 {
        return text.into();
    }
    if start == text.len() && !text.ends_with('\n') {
        // The delimiter owns the last line break.
        if clean.ends_with('\n') {
            clean.pop();
        }
        if clean.ends_with('\r') {
            clean.pop();
        }
    }
    clean.push_str(&text[start..]);
    clean.into()
}

fn avatar(icon: IconName, accent: Hsla) -> Div {
    row()
        .flex_none()
        .justify_center()
        .rounded_full()
        .size(chrome_rems(30.))
        .bg(accent.opacity(0.13))
        .child(Icon::new(icon).size(chrome_rems(17.)).text_color(accent))
}

// Keep the placeholder if the corresponding native image was unavailable.
fn codex_caption(mut text: &str, count: usize) -> &str {
    for index in 1..=count {
        let marker = format!("[Image #{index}]");
        let Some(rest) = text.strip_prefix(&marker) else {
            break;
        };
        text = rest.trim_start();
    }
    text
}

pub(super) fn working(s: &Session) -> bool {
    s.state.status == Status::Busy
        && !waiting(s)
        && s.state.stale != Some(true)
        && s.state.source != Some(StateSource::Cached)
}

fn clock(time: OffsetDateTime) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}

fn prompt(own: &OwnMessages, entry: &Entry) -> bool {
    own.contains(entry)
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

fn prompt_steps(frame: &Frame, own: &OwnMessages, anchor: Option<&str>) -> PromptSteps {
    let current = anchor
        .and_then(|id| frame.entries.iter().position(|e| e.id == id))
        .unwrap_or(frame.entries.len());
    let mut steps = PromptSteps::default();
    for (i, _) in frame
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| prompt(own, e))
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
fn tool_slots<'a>(frame: &'a Frame, times: &[Option<OffsetDateTime>]) -> Vec<Vec<&'a Activity>> {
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

pub(super) fn centered(child: impl IntoElement) -> Div {
    column()
        .w_full()
        .flex_none()
        .items_center()
        .px_4()
        .child(column().w_full().max_w(chrome_rems(904.)).child(child))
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

fn day(date: Date, today: Date, cx: &App) -> Div {
    let label = if date == today {
        "Today".to_string()
    } else if Some(date) == today.previous_day() {
        "Yesterday".to_string()
    } else {
        date.format(format_description!("[day] [month repr:short] [year]"))
            .unwrap_or_else(|_| date.to_string())
    };
    let rule = || div().flex_1().h(px(1.)).bg(cx.theme().border.opacity(0.55));
    row()
        .gap_3()
        .mb_5()
        .child(rule())
        .child(caption(cx).child(label))
        .child(rule())
}

impl Panel {
    fn message(
        &self,
        e: &Entry,
        s: &Session,
        time: Option<OffsetDateTime>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mine = prompt(&self.own, e);
        let peer = e.author.kind == AuthorKind::Peer || e.envelope.is_some();
        let system = e.role == Some(ConversationRole::System);
        let progress = matches!(e.phase, Some(Phase::Commentary | Phase::Partial));
        let role = if self.own.contains(e) {
            "Splitty"
        } else if mine {
            "Prompt"
        } else if peer {
            "Peer"
        } else if system {
            "System"
        } else {
            name(s)
        };
        let expanded = self.expanded.contains(&e.id);
        let (source, sent) = self.media.message(e);
        let clean = if mine && !peer && e.session.backend() == "claude" {
            claude_pastes(source)
        } else if mine && !peer && e.session.backend() == "codex" {
            let count = self
                .frame
                .thumbnails
                .iter()
                .filter(|t| t.entry == e.id && self.images.contains_key(&t.key))
                .count();
            codex_caption(source, count).into()
        } else {
            source.into()
        };
        let source = clean.as_ref();
        let preview = message_preview(source, mine);
        let long = preview.len() < source.len();
        let text = if expanded { source } else { preview };
        let id = e.id.clone();
        let entry = id.clone();
        let full = SharedString::from(if source.is_empty() { &e.text } else { source }.to_owned());
        let copy_text = full.clone();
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
        .debug_selector(|| format!("agent-copy-{}", e.id))
        .xsmall()
        .compact()
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copy_text.to_string()));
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
        }));
        let meta = row()
            .max_w_full()
            .flex_wrap()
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
        let mut body = div()
            .text_size(chrome_rems(15.))
            .line_height(chrome_rems(23.))
            .min_w_0();
        if !text.is_empty() {
            let content = if mine {
                text::plain(text.to_owned()).into_any_element()
            } else {
                text::markdown(text).into_any_element()
            };
            body = body.child(text::selectable(&e.id, full, "Copy message", content));
        }
        if long {
            // Keep the affordance outside selectable text. An ellipsis in
            // Markdown can become part of the final code block or table cell.
            let (icon, label) = if expanded {
                (IconName::ChevronUp, "Show less".to_owned())
            } else {
                (
                    IconName::ChevronDown,
                    disclosure_label(&source[preview.len()..]),
                )
            };
            body = body.child(
                row()
                    .mt_1()
                    .flex_wrap()
                    .gap_2()
                    .when(!expanded, |row| {
                        row.child(
                            div()
                                .debug_selector(|| format!("agent-ellipsis-{id}"))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child("…"),
                        )
                    })
                    .child(
                        Button::new(SharedString::from(format!("expand-{id}")))
                            .debug_selector(|| format!("agent-expand-{id}"))
                            .small()
                            .compact()
                            .icon(Icon::new(icon))
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.expanded.remove(&id) {
                                    this.expanded.insert(id.clone());
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        let native = self
            .frame
            .thumbnails
            .iter()
            .filter(|t| t.entry == e.id)
            .filter_map(|t| {
                Some((
                    media::Preview {
                        key: t.key.clone(),
                        width: t.width,
                        height: t.height,
                        image: self.images.get(&t.key)?.clone(),
                    },
                    t.paste_number,
                ))
            });
        let images = sent
            .iter()
            .cloned()
            .map(|t| (t, None))
            .chain(native)
            .collect::<Vec<_>>();
        let count = images.len();
        let mut pictures = row()
            .debug_selector(|| format!("agent-images-{}", e.id))
            .w_full()
            .flex_wrap()
            .gap_2()
            .when(mine, |row| row.justify_end());
        for (index, (t, number)) in images.into_iter().enumerate() {
            let key = format!("image-{}-{index}-{}", e.id, t.key);
            let large = self.large_images.contains(&key);
            let (width, height) = picture_size(t.width, t.height, count > 1, large);
            pictures = pictures.child(
                div()
                    .id(SharedString::from(key.clone()))
                    .debug_selector(|| "agent-thumbnail".into())
                    .relative()
                    .flex_none()
                    .cursor_pointer()
                    .rounded_lg()
                    .overflow_hidden()
                    .max_w_full()
                    .w(chrome_rems(width))
                    .h(chrome_rems(height))
                    .child(
                        gpui_kit::img(t.image)
                            .size_full()
                            .object_fit(gpui_kit::ObjectFit::Contain),
                    )
                    .when_some(number, |image, n| {
                        image.child(
                            caption(cx)
                                .debug_selector(|| format!("agent-image-{n}"))
                                .absolute()
                                .bottom_1()
                                .left_1()
                                .px_1()
                                .rounded_md()
                                .bg(cx.theme().background.opacity(0.94))
                                .text_color(cx.theme().foreground)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("#{n}")),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.large_images.remove(&key) {
                            this.large_images.insert(key.clone());
                        }
                        cx.notify();
                    })),
            );
        }
        let pictures = (count > 0).then_some(pictures);
        if mine {
            let bubble = column()
                .flex_1()
                .items_end()
                .gap_1()
                .children(pictures)
                .when(!source.is_empty(), |bubble| {
                    bubble.child(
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
                            )),
                    )
                })
                .child(meta);
            return row().items_start().gap_3().child(bubble).child(
                avatar(IconName::UserRound, cx.theme().info)
                    .debug_selector(|| "agent-user-avatar".into()),
            );
        }
        let accent = agent_color(&s.backend, cx);
        row()
            .items_start()
            .gap_3()
            .child(avatar(
                if peer || system {
                    IconName::MessageSquare
                } else {
                    IconName::Sparkles
                },
                accent,
            ))
            .child(
                column()
                    .flex_1()
                    .gap_1()
                    .child(meta)
                    .children(pictures)
                    .when(!source.is_empty(), |column| {
                        column.child(body.when(progress || system, |d| {
                            d.text_color(cx.theme().muted_foreground)
                        }))
                    }),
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
            .rev()
            .take(2)
            .map(|t| self.tool_summary(t))
            .collect::<Vec<_>>()
            .join("   ·   ");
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
                steps = steps.child(self.inspect_tool(tool, tools.len() == 1, cx));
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
        let steps = prompt_steps(&self.frame, &self.own, self.anchor.as_deref());
        if let Some(i) = if forward { steps.next } else { steps.previous } {
            self.jump(Some(i), cx);
        }
    }

    fn prompt_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if self.settings.open
            && key.key == "escape"
            && key.modifiers == Modifiers::default()
            && !GlobalState::is_in_deferred_context(cx)
        {
            self.close_settings(window, cx);
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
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
        let steps = prompt_steps(&self.frame, &self.own, self.anchor.as_deref());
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
                .disabled(at_chat_end(&self.scroll))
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
        let mode = if self.prompts {
            "agent-prompts-list"
        } else if filtered {
            "agent-results"
        } else {
            "agent-history"
        };
        let mut list = column()
            .id(mode)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_5()
            .gap_5();
        let times = self
            .frame
            .entries
            .iter()
            .map(|e| timestamp(e.at.as_deref()))
            .collect::<Vec<_>>();
        let slots = tool_slots(&self.frame, &times);
        let mut previous = None;
        let today = worker::local_time(OffsetDateTime::now_utc()).date();
        let mut empty = true;
        let n = self.frame.entries.len();
        for row in 0..n {
            let i = if filtered { n - row - 1 } else { row };
            let e = &self.frame.entries[i];
            if (self.prompts && !prompt(&self.own, e))
                || (self.searching && !query.is_empty() && !e.text.to_lowercase().contains(&query))
            {
                continue;
            }
            empty = false;
            let mut item = column();
            if let Some(date) = times[i].map(|t| t.date()) {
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
        let pending = self.pending.iter().filter(|p| p.entry.session == s.address);
        if empty && (filtered || pending.clone().next().is_none()) {
            list = list.child(centered(caption(cx).child(if filtered {
                "No matching messages"
            } else if !s.can_read && s.backend == "agy" {
                "Send a message in Terminal. Antigravity history will appear here when the CLI writes its transcript."
            } else if !s.can_read && worker::mode(s).is_some() {
                "Start a conversation below. The transcript will appear here when the agent writes it."
            } else if !s.can_read {
                "No transcript yet. Check Terminal to continue."
            } else {
                "No messages yet"
            })));
        }
        let tail = &slots[self.frame.entries.len()];
        if !filtered && !tail.is_empty() {
            list = list.child(centered(self.tools(tail, cx)));
        }
        if !filtered {
            for p in pending {
                list = list.child(centered(
                    column()
                        .debug_selector(|| "agent-pending".into())
                        .child(self.message(&p.entry, s, timestamp(p.entry.at.as_deref()), cx))
                        .child(row().justify_end().child(caption(cx).child(p.label))),
                ));
            }
        }
        if !filtered {
            if let Some(line) = self.turn_indication(s, cx) {
                list = list.child(centered(line));
            }
        }
        text::History {
            mode,
            session: s.address.clone(),
            list,
            scroll: (!filtered).then(|| self.scroll.clone()),
        }
        .into_any_element()
    }

    fn header(&self, session: Option<&Session>, cx: &mut Context<Self>) -> Div {
        let owner = self.owner.clone();
        let route = self.route.clone();
        let mut head = agent_header(
            session
                .map(|s| s.backend.as_str())
                .or_else(|| self.provider()),
            session.map(|s| {
                let label = if self.restoring.is_some() {
                    "Checking session…".into()
                } else {
                    activity::turn_label(&self.frame, s)
                };
                (s, label)
            }),
            self.frame.target.as_ref().is_some_and(|t| !t.automatic()),
            self.launch,
            self.host.as_deref(),
            self.compact,
            cx,
        );
        if self.restoring.is_none()
            && self.frame.active_goal == Some(true)
            && session.is_some_and(|s| {
                s.state.stale != Some(true) && s.state.source != Some(StateSource::Cached)
            })
        {
            let transcript = session.is_some_and(|s| s.backend == "claude");
            head = head.child(
                caption(cx)
                    .debug_selector(|| "agent-goal".into())
                    .text_color(cx.theme().info)
                    .child(if transcript {
                        "Goal · transcript"
                    } else {
                        "Goal active"
                    }),
            );
        }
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
        head.when(self.frame.suggestion.is_some(), |head| {
            head.child(caption(cx).child("Preview"))
        })
        .when_some(self.frame.address(), |head, address| {
            head.child(
                icon_button("change", IconName::ArrowLeftRight, "Change session")
                    .disabled(self.sending)
                    .tooltip(format!("Change session · {address}"))
                    .on_click(cx.listener(|this, _, _, cx| this.choose(None, cx))),
            )
        })
        .child(mode_switch(owner, &route, true, self.compact, cx))
    }

    fn footer(&self, s: &Session, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let mode = worker::mode(s);
        let mut area = column().pt_1().pb_4().gap_2().when(
            !self.prompts && !self.searching && !self.frame.entries.is_empty(),
            |d| d.child(self.prompt_navigation(cx)),
        );
        if let Some(address) = &self.frame.suggestion {
            let addr = address.clone();
            area = area.child(
                row()
                    .gap_2()
                    .child(caption(cx).flex_1().child(format!(
                        "Preview · {} · {address}",
                        s.cwd.as_deref().unwrap_or_default()
                    )))
                    .child(
                        Button::new("link-preview")
                            .small()
                            .label("Link session")
                            .disabled(self.sending)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.frame.suggestion.as_ref() == Some(&addr) {
                                    this.problem = None;
                                    this.choose(Some(addr.clone()), cx);
                                }
                            })),
                    ),
            );
        }
        if let Some(t) = &self.frame.target {
            if !t.automatic() || self.details {
                area = area.child(caption(cx).child(format!(
                    "{} · {}",
                    if t.automatic() {
                        "Linked by process"
                    } else {
                        "Pinned manually"
                    },
                    t.address
                )));
            }
        }
        area = area.child(self.activity(s, cx));
        if let Some(notice) = &self.settings.notice {
            area = area.child(
                row()
                    .gap_1()
                    .child(caption(cx).min_w_0().truncate().child(notice.clone()))
                    .child(
                        icon_button("dismiss-setting", IconName::X, "Dismiss").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.settings.notice = None;
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        if let Some(last) = self.frame.delivery.first() {
            area = area.child(caption(cx).child(last.label.clone()));
        }
        let commands = !completion::builtin(&s.backend).is_empty()
            && !waiting(s)
            && self.frame.target.is_some()
            && s.state.stale != Some(true)
            && s.state.source != Some(StateSource::Cached);
        if self.settings.open && commands {
            area = area.child(self.settings_view(s, cx));
        }
        if mode.is_some() || (commands && self.command_only) {
            let queue = mode == Some(ReceiveMode::Queue);
            let native = self.native_draft(cx);
            let empty = self.draft.read(cx).value().is_empty();
            if let Some(choices) = self.choices_view(cx) {
                area = area.child(choices);
            }
            let photos = self.draft_images();
            let disabled = if native {
                !self.handoff_ready(cx)
            } else {
                self.busy() || (photos.is_empty() && self.draft.read(cx).value().trim().is_empty())
            };
            let retry = self.requires_click(cx);
            if retry {
                area = area.child(
                    caption(cx)
                        .text_color(cx.theme().warning)
                        .child("Check history before retrying. Click the arrow to send again."),
                );
            }
            let suggestion = self.frame.suggestion.clone();
            let manual = self.frame.target.as_ref().is_some_and(|t| !t.automatic());
            let action = if native && manual {
                "Copy command. Check the thread in Terminal before pasting."
            } else if native {
                "Copy command and open Terminal. Paste there to run."
            } else if suggestion.is_some() {
                "Link & send"
            } else if retry {
                "Retry message"
            } else if queue {
                "Queue message"
            } else {
                "Send to inbox"
            };
            let label = if self.media.reading {
                "Reading images…"
            } else if self.media.uploading {
                "Uploading…"
            } else if self.sending {
                "Sending…"
            } else if self.restoring.is_some() {
                "Checking session…"
            } else if native {
                if !commands {
                    "Link the terminal to use commands"
                } else if !photos.is_empty() {
                    "Remove images to use commands"
                } else if manual {
                    "Check the thread before pasting"
                } else {
                    "Paste in Terminal to run"
                }
            } else if queue {
                if working(s) {
                    "Can queue"
                } else {
                    "Ready · Queue"
                }
            } else if working(s) {
                "Inbox open"
            } else {
                "Ready · Inbox"
            };
            area = area.child(
                column()
                    .drag_over::<ExternalPaths>(|el, _, _, _| el.opacity(0.75))
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                        cx.stop_propagation();
                        this.stage_images(
                            paths
                                .paths()
                                .iter()
                                .cloned()
                                .map(PastedFile::Path)
                                .collect(),
                            cx,
                        );
                    }))
                    .capture_action(cx.listener(|this, _: &Paste, _, cx| {
                        if let Some(Pasted::Files(files)) =
                            cx.read_from_clipboard().map(|item| pasted(&item))
                        {
                            cx.stop_propagation();
                            this.stage_images(files, cx);
                        }
                    }))
                    .rounded(chrome_rems(18.))
                    .px_3()
                    .py_2()
                    .gap_1()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted.opacity(0.58))
                    .when(!photos.is_empty(), |composer| {
                        let mut strip = row().gap_2().flex_wrap();
                        for photo in photos {
                            let key = photo.preview.key.clone();
                            let expand = key.clone();
                            let large = self.large_images.contains(&key);
                            let scale = if large {
                                (260_f32, 150_f32)
                            } else {
                                (64., 44.)
                            };
                            let width = photo.preview.width as f32;
                            let height = photo.preview.height as f32;
                            let fit = (scale.0 / width).min(scale.1 / height);
                            strip = strip.child(
                                row()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(SharedString::from(key.clone()))
                                            .debug_selector(|| "agent-draft-image".into())
                                            .rounded_md()
                                            .overflow_hidden()
                                            .cursor_pointer()
                                            .w(chrome_rems((fit * width).max(1.)))
                                            .max_w_full()
                                            .h(chrome_rems((fit * height).max(1.)))
                                            .child(
                                                gpui_kit::img(photo.preview.image.clone())
                                                    .size_full()
                                                    .object_fit(gpui_kit::ObjectFit::Contain),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.follow_draft_resize();
                                                if !this.large_images.remove(&expand) {
                                                    this.large_images.insert(expand.clone());
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        icon_button(
                                            format!("remove-{key}"),
                                            IconName::X,
                                            "Remove image",
                                        )
                                        .debug_selector(|| "agent-remove-image".into())
                                        .xsmall()
                                        .compact()
                                        .disabled(self.media.busy())
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.remove_image(&key, cx);
                                                this.focus_draft(window, cx);
                                            }),
                                        ),
                                    ),
                            );
                        }
                        composer.child(strip).child(caption(cx).child(
                            "Images will be saved on the agent host and sent as file paths.",
                        ))
                    })
                    .child(
                        div()
                            .h(chrome_rems(48.))
                            // These actions run before raw keys reach the textarea.
                            .capture_action(cx.listener(
                                |this, _: &gpui_kit::base::input::MoveUp, window, cx| {
                                    this.completion_key("up", window, cx)
                                },
                            ))
                            .capture_action(cx.listener(
                                |this, _: &gpui_kit::base::input::MoveDown, window, cx| {
                                    this.completion_key("down", window, cx)
                                },
                            ))
                            .capture_action(cx.listener(
                                |this, _: &gpui_kit::base::input::IndentInline, window, cx| {
                                    this.completion_key("tab", window, cx)
                                },
                            ))
                            .capture_action(cx.listener(
                                |this, _: &gpui_kit::base::input::Escape, window, cx| {
                                    this.completion_key("escape", window, cx)
                                },
                            ))
                            .capture_action(cx.listener(
                                |this, event: &gpui_kit::base::input::Enter, window, cx| {
                                    if !event.shift && !event.secondary {
                                        this.completion_key("enter", window, cx)
                                    }
                                },
                            ))
                            // The textarea emits PressEnter and propagates the action on submit.
                            // Consume it here so platform fallback cannot also insert a newline.
                            .on_action(|_: &gpui_kit::base::input::Enter, _, cx| {
                                cx.stop_propagation()
                            })
                            .child(
                                Textarea::new(&self.draft)
                                    .disabled(self.restoring.is_some())
                                    .appearance(false)
                                    .bordered(false)
                                    .size_full()
                                    .aria_label("Message the agent"),
                            ),
                    )
                    .child(
                        row()
                            .gap_2()
                            .when(
                                commands && empty && !self.command_only && photos.is_empty(),
                                |r| {
                                    r.child(
                                        Button::new("commands")
                                            .xsmall()
                                            .ghost()
                                            .label("/")
                                            .debug_selector(|| "agent-show-commands".into())
                                            .tooltip("Browse commands and skills")
                                            .accessibility_label("Browse commands and skills")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_commands(window, cx)
                                            })),
                                    )
                                },
                            )
                            .when(self.command_only, |r| {
                                r.child(
                                    icon_button("close-commands", IconName::X, "Close commands")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.command_only = false;
                                            this.focus.focus(window, cx);
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(!native, |r| {
                                r.child(
                                    icon_button(
                                        "attach-image",
                                        IconName::Plus,
                                        "Attach images · PNG, JPEG or WebP",
                                    )
                                    .debug_selector(|| "agent-attach".into())
                                    .label("Image")
                                    .disabled(self.media.busy() || photos.len() >= media::MAX_COUNT)
                                    .on_click(cx.listener(|this, _, _, cx| this.pick_images(cx))),
                                )
                            })
                            .child(
                                Icon::new(if native {
                                    IconName::Terminal
                                } else {
                                    IconName::Inbox
                                })
                                .size(chrome_rems(15.))
                                .text_color(muted),
                            )
                            .child(caption(cx).min_w_0().truncate().child(label))
                            .child(div().flex_1())
                            .when(commands && !native, |r| {
                                r.child(self.settings_button(s, cx))
                            })
                            .child(
                                Button::new("send")
                                    .debug_selector(|| "agent-send".into())
                                    .primary()
                                    .rounded(px(24.))
                                    .when(suggestion.is_some() && !native, |b| {
                                        b.label("Link & send")
                                    })
                                    .when(native && !self.compact, |b| {
                                        b.label(if manual { "Copy" } else { "Copy & open" })
                                    })
                                    .icon(Icon::new(if native && manual {
                                        IconName::Copy
                                    } else if native {
                                        IconName::Terminal
                                    } else {
                                        IconName::ArrowUp
                                    }))
                                    .accessibility_label(action)
                                    .tooltip(if native || retry || suggestion.is_some() {
                                        action.to_string()
                                    } else {
                                        format!("{action} · Enter   /   New line · Shift+Enter")
                                    })
                                    .disabled(disabled)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if native {
                                            this.handoff(window, cx);
                                        } else {
                                            this.submit_to(suggestion.as_ref(), window, cx);
                                        }
                                    })),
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
                    .when(commands, |r| {
                        r.child(self.settings_button(s, cx)).child(
                            Button::new("commands")
                                .small()
                                .ghost()
                                .label("/ Commands")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_commands(window, cx)
                                })),
                        )
                    })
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
    session: Option<(&Session, String)>,
    manual: bool,
    launch: Option<AgentLaunch>,
    host: Option<&str>,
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
    if let Some(host) = host {
        head = head.child(
            caption(cx)
                .max_w(chrome_rems(156.))
                .truncate()
                .child(format!("SSH · {}", hosts::display(host))),
        );
    }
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
        Some((s, state)) => (
            if manual {
                format!("Manual link · {state}")
            } else {
                state
            },
            status_color(s, cx),
        ),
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

fn picture_size(width: u32, height: u32, multiple: bool, large: bool) -> (f32, f32) {
    let (max_w, max_h) = if large {
        (720., 480.)
    } else if multiple {
        (148., 92.)
    } else {
        (340., 145.)
    };
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let scale = (max_w / w).min(max_h / h).min(1.);
    // The image itself uses Contain. Keep a useful hit target for panoramas
    // and very narrow screenshots, with room for the original paste number.
    ((w * scale).max(44.), (h * scale).max(40.))
}

fn preview_end(text: &str, chars: usize, lines: usize) -> usize {
    let end = text
        .char_indices()
        .nth(chars)
        .map_or(text.len(), |(i, _)| i);
    text[..end]
        .match_indices('\n')
        .nth(lines - 1)
        .map_or(end, |(i, _)| i)
}

fn disclosure_label(rest: &str) -> String {
    // Count complete hidden lines only. A character limit can cut a line in two.
    if let Some(tail) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    {
        match tail.lines().count() {
            0 => (),
            1 => return "Show 1 more line".to_owned(),
            count => return format!("Show {count} more lines"),
        }
    }
    "Show full message".to_owned()
}

fn message_preview(text: &str, prompt: bool) -> &str {
    // Don't fold a message just to hide a short closing paragraph.
    let (chars, lines, slack_chars, slack_lines) = if prompt {
        (2400, 28, 300, 4)
    } else {
        (4600, 54, 600, 6)
    };
    let limit = preview_end(text, chars + slack_chars, lines + slack_lines);
    if matches!(&text[limit..], "" | "\n" | "\r\n") {
        return text;
    }
    let mut end = preview_end(text, chars, lines);
    if !prompt {
        // Prefer a complete Markdown block near the cutoff. For a table
        // or fenced block longer than the budget, keep complete rows.
        let mut boundary = None;
        let mut offset = 0;
        for line in text[..limit].split_inclusive('\n') {
            if line.trim().is_empty() && offset >= end * 3 / 4 {
                boundary = Some(offset);
                if offset >= end {
                    break;
                }
            }
            offset += line.len();
        }
        if let Some(block) = boundary {
            end = block;
        } else if let Some(next) = text[end..limit].find('\n') {
            end += next;
        } else if let Some(previous) = text[..end].rfind('\n').filter(|i| *i >= end / 2) {
            end = previous;
        }
    }
    text[..end].trim_end()
}

impl Render for Panel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let checking = matches!(self.restoring, Some((_, false)));
        let session = self.frame.selected().filter(|_| !checking);
        let owner = cx.entity().downgrade();
        let compact = self.compact;
        let scroll = self.scroll.clone();
        let was_at_end = at_chat_end(&scroll);
        let viewport = scroll.bounds().size;
        let following = was_at_end && session.is_some() && !self.prompts && !self.searching;
        let mut root = column()
            .on_children_prepainted(move |children, window, cx| {
                let Some(header) = children.first() else {
                    return;
                };
                let narrow = header.size.width < window.rem_size() * 32.;
                // Jumps, content changes and resizes clamp the scroll position
                // during layout, after the Latest button has been rendered.
                let at_end = at_chat_end(&scroll);
                let follow_resize = following && viewport != scroll.bounds().size && !at_end;
                if narrow != compact || was_at_end != at_end {
                    let owner = owner.clone();
                    let offset = scroll.offset();
                    cx.defer(move |cx| {
                        let _ = owner.update(cx, |panel, cx| {
                            // Reflow can move the last reply below the viewport.
                            // Never undo a jump or wheel event between frames.
                            if !panel.prompts
                                && !panel.searching
                                && panel.flash.is_none()
                                && panel.scroll.offset() == offset
                                && (follow_resize
                                    || (narrow != compact && at_chat_end(&panel.scroll)))
                            {
                                panel.scroll.scroll_to_bottom();
                            }
                            panel.compact = narrow;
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
        if checking {
            return root.child(centered(caption(cx).py_3().child("Checking terminal…")));
        }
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
        if let Some(problem) = self.problem.as_deref().or(self.frame.problem.as_deref()) {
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
        ConversationRole, Entry, Frame, Phase,
    };
    use agentctl_protocol::{ActivityKind, Author};
    #[test]
    fn message_preview_leaves_typical_prompts_and_short_tails_intact() {
        use super::{disclosure_label, message_preview};
        assert_eq!(disclosure_label("rest of line\nmore"), "Show full message");
        assert_eq!(disclosure_label("\nlast\n"), "Show 1 more line");
        let line = format!("{}\n", "ü".repeat(63));
        let prompt = line.repeat(14) + &"x".repeat(61);
        assert_eq!(prompt.chars().count(), 957);
        assert_eq!(prompt.lines().count(), 15);
        assert_eq!(message_preview(&prompt, true), prompt);
        assert_eq!(message_preview("", true), "");
        for (mine, chars, rows) in [(true, 2400, 28), (false, 4600, 54)] {
            let close = "ü".repeat(chars + 1);
            assert_eq!(message_preview(&close, mine), close);
            let close = "Line\n".repeat(rows + 1);
            assert_eq!(message_preview(&close, mine), close);
            let long = "🦀".repeat(chars + 900);
            assert_eq!(message_preview(&long, mine).chars().count(), chars);
            let long = "Line\r\n".repeat(rows + 12);
            let preview = message_preview(&long, mine);
            assert_eq!(preview.lines().count(), rows);
            assert_eq!(
                disclosure_label(&long[preview.len()..]),
                "Show 12 more lines"
            );
            assert!(!preview.ends_with(['\r', '\n']));
            assert!(long.starts_with(preview));
        }
    }

    #[test]
    fn message_preview_keeps_markdown_blocks_and_table_rows_together() {
        use super::message_preview;
        let intro = "Intro\n".repeat(51);
        let table =
            "| Wofür | Läufe | Zeit | Anteil |\n|---|---|---|---|\n| A | 17 | 200 ms | 20% |\n";
        let code = "```rust\nlet answer = 42;\nassert_eq!(answer, 42);\n```\n";
        for block in [table, code] {
            let text = format!("{intro}\n{block}\n{}", "More\n".repeat(20));
            assert!(message_preview(&text, false).ends_with(block.trim_end()));
        }
        let row = format!("| {} | 17 | 200 ms | 20% |\n", "wide cell ".repeat(20));
        let long = format!("{table}{}", row.repeat(40));
        let preview = message_preview(&long, false);
        assert!(preview.starts_with(table));
        assert!(preview.ends_with(row.trim_end()));
        assert!(preview.len() <= 5200);
    }

    #[test]
    fn picture_strip_fits_two_landscapes_and_keeps_extreme_aspects_clickable() {
        use super::picture_size;
        let (w, h) = picture_size(720, 480, true, false);
        assert!(w * 2. + 8. <= 320. && h <= 92.);
        assert!(h < picture_size(720, 480, false, false).1);
        assert_eq!(picture_size(720, 480, true, true), (720., 480.));
        for (w, h) in [(1, 480), (720, 1), (12, 12)] {
            let (width, height) = picture_size(w, h, true, false);
            assert!((44.0..=148.).contains(&width));
            assert!((40.0..=92.).contains(&height));
        }
    }

    #[test]
    fn native_paste_markers_and_agent_activity_are_scoped() {
        use super::{claude_pastes, codex_caption, working, Session, Status};
        let original =
            "Intro\n<pasted_content id=\"a1b2\">\nPasted\n</pasted_content id=\"a1b2\">\nEnd";
        assert_eq!(claude_pastes(original), "Intro\nPasted\nEnd");
        assert_eq!(
            claude_pastes(original.strip_suffix("\nEnd").unwrap()),
            "Intro\nPasted"
        );
        let incomplete = original.replace("</pasted_content", "</example");
        assert_eq!(claude_pastes(&incomplete), incomplete);
        assert_eq!(codex_caption("[Image #1] Look", 0), "[Image #1] Look");
        assert_eq!(codex_caption("[Image #1] [Image #2] Look", 2), "Look");
        let mut session = Session::new(
            Address::new("fake", "demo").unwrap(),
            agentctl_protocol::SessionState::new(Status::Busy),
        );
        assert!(working(&session));
        session.state.stale = Some(true);
        assert!(!working(&session));
        session.state.stale = None;
        session.state.waiting_for = Some(agentctl_protocol::WaitingFor::Permission);
        assert!(!working(&session));
        session.state.waiting_for = None;
        session.state.status = Status::Idle;
        assert!(!working(&session));
    }

    #[test]
    fn envelope_before_inspection_keeps_the_optimistic_prompt_on_the_right() {
        use super::{prompt, prompt_steps, worker, OwnMessages, Pending};
        let address = Address::new("claude", "session").unwrap();
        let mut native = Entry::new(
            "native",
            address.clone(),
            Author::new(AuthorKind::Peer, false),
            "hello",
        );
        native.role = Some(ConversationRole::User);
        native.envelope = Some(agentctl_protocol::Envelope::new("attempt", "external"));
        let mut local = native.clone();
        local.id = "attempt".into();
        let mut pending = vec![Pending {
            entry: local,
            label: "Sending…",
        }];
        let frame = Frame {
            target: Some(worker::Target::manual(address)),
            entries: vec![native.clone()],
            ..Default::default()
        };
        let mut own = OwnMessages::default();
        assert!(!prompt(&own, &native));
        own.reconcile(&frame, &mut pending);
        assert!(pending.is_empty());
        assert!(prompt(&own, &native));
        own.reconcile(&frame, &mut pending);
        assert_eq!(prompt_steps(&frame, &own, None).count, 1);
        native.session = Address::new("claude", "other").unwrap();
        assert!(!prompt(&own, &native));
    }

    #[test]
    fn native_clocks_are_local_and_never_fabricated() {
        for (local, utc) in [
            ("2026-01-01T00:05:06.789+02:00", "2025-12-31T22:05:06.789Z"),
            ("2026-07-01T23:59:06-03:00", "2026-07-02T02:59:06Z"),
        ] {
            let at = timestamp(Some(local)).unwrap();
            let expected = time::OffsetDateTime::parse(utc, &super::Rfc3339).unwrap();
            assert_eq!(at.unix_timestamp_nanos(), expected.unix_timestamp_nanos());
            assert_eq!(
                at.offset(),
                time::UtcOffset::local_offset_at(expected).unwrap()
            );
            assert_eq!(
                clock(at),
                at.format(time::macros::format_description!("[hour]:[minute]"))
                    .unwrap()
            );
        }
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

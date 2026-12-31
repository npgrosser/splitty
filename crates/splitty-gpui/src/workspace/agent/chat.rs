//! Presentation only. The worker reads and pairs native records. Messages go
//! through the terminal.
pub(super) mod activity;
mod completion;
pub(super) mod dispatch;
mod files;
pub(super) mod limits;
mod reading;
mod records;
mod results;
mod settings;
pub(super) use settings::Settings;
mod text;
pub(super) use reading::Position;
pub(super) use text::{Press, Text};
mod tools;
mod writing;
use super::*;
use crate::terminal::{pasted, Pasted, PastedFile};
use crate::workspace::shell_profiles::agent_color;
use agentctl_protocol::Activity;
use gpui_kit::component::input::{InlineTokenClickEvent, Paste};
use gpui_kit::component::menu::ContextMenuExt as _;
use records::{record, Record};
use time::Date;

// Only unwrap exact, paired Claude CLI paste boundaries. Never interpret
// arbitrary tags, partial records or examples in assistant output.
pub(super) fn claude_pastes(text: &str) -> std::borrow::Cow<'_, str> {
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
fn without_markers(mut text: &str, count: usize) -> &str {
    for _ in 0..count {
        let rest = text
            .trim_start()
            .strip_prefix("[Image #")
            .and_then(|rest| rest.split_once(']'))
            .filter(|(n, _)| n.bytes().all(|b| b.is_ascii_digit()));
        let Some((_, rest)) = rest else { break };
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

pub(super) fn prompt(entry: &Entry) -> bool {
    entry.is_user_input()
        && entry.author.kind != AuthorKind::Peer
        && entry.envelope.is_none()
        && matches!(record(entry), Record::Message | Record::Prompt(_))
}

/// Claude Code names a background session after its ID until it has a title.
/// An unnamed background session of Claude has its task instead, as in
/// Claude's own list.
pub(super) fn session_name(s: &Session) -> Option<&str> {
    s.name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty() && !s.id.starts_with(name))
        .or_else(|| s.ext.get("intent")?.as_str())
}

#[derive(Default)]
struct PromptSteps {
    previous: Option<usize>,
    next: Option<usize>,
    position: Option<usize>,
    count: usize,
}

fn prompt_steps<'a>(
    entries: impl Iterator<Item = &'a Entry> + Clone,
    anchor: Option<&str>,
) -> PromptSteps {
    let current = anchor
        .and_then(|id| entries.clone().position(|e| e.id == id))
        .unwrap_or(usize::MAX);
    let mut steps = PromptSteps::default();
    for (i, _) in entries.enumerate().filter(|(_, e)| prompt(e)) {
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
        slots[index.unwrap_or(tail)].push(tool);
    }
    slots
}

fn slot_at(frame: &Frame, times: &[Option<OffsetDateTime>], at: OffsetDateTime) -> Option<usize> {
    times.iter().enumerate().position(|(i, t)| {
        t.is_some_and(|b| b > at || (b == at && !frame.entries[i].is_user_input()))
    })
}

/// A picture that a tool returned to the agent. Adapters give it this text.
/// What an agent makes for the user has another one.
fn viewed_image(e: &Entry) -> bool {
    e.text == "Tool image" && !e.is_user_input() && e.phase == Some(Phase::Commentary)
}

/// Without a row of its own in the history.
fn aside(e: &Entry) -> bool {
    viewed_image(e) || record(e) == Record::Hidden
}

pub(super) const QUEUED: Duration = Duration::from_millis(1500);

fn name(s: &Session) -> &'static str {
    backend_name(&s.backend)
}

pub(in crate::workspace) fn backend_name(backend: &str) -> &'static str {
    match backend {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "agy" => "Antigravity",
        "opencode" => "OpenCode",
        _ => "Agent",
    }
}

/// The least and the most lines of the draft that show.
pub(super) const DRAFT_ROWS: (usize, usize) = (2, 8);
const CRAMPED_ROWS: (usize, usize) = (1, 3);

fn column() -> Div {
    div().flex().flex_col().min_w_0()
}

pub(super) fn row() -> Div {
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

pub(super) fn caption(cx: &App) -> Div {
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

type Hits = std::rc::Rc<Vec<(String, std::ops::Range<usize>)>>;
pub(super) struct Matches {
    frame: std::sync::Weak<Frame>,
    query: String,
    hits: Hits,
}

impl Panel {
    fn message(
        &self,
        e: &Entry,
        s: &Session,
        time: Option<OffsetDateTime>,
        cx: &mut Context<Self>,
    ) -> Div {
        let record = record(e);
        match &record {
            Record::Command(line) => return self.note(e, true, line, cx),
            Record::Output(text) => return self.note(e, false, text, cx),
            Record::Hidden => return column(),
            Record::Message | Record::Prompt(_) | Record::From(..) | Record::FromAgent(..) => {}
        }
        let mine = prompt(e);
        let peer = e.author.kind == AuthorKind::Peer || e.envelope.is_some();
        let system = e.role == Some(ConversationRole::System);
        let progress = matches!(
            e.phase,
            Some(Phase::Commentary | Phase::Partial | Phase::Summary)
        );
        let sender = match record {
            Record::FromAgent(id, _) => self.subagent_by_id(id),
            _ => None,
        };
        let role = if mine {
            "Prompt"
        } else if let Record::From(name, _) = record {
            name
        } else if let Record::FromAgent(id, _) = record {
            sender.map_or(id, activity::name)
        } else if peer {
            "Peer"
        } else if system {
            "System"
        } else {
            name(s)
        };
        // What is written goes on at its end, so that stays in sight.
        let writing = self.frame.writing.iter().any(|w| w.id == e.id);
        let expanded = writing || self.expanded.contains(&e.id);
        let (source, sent) = self.media.message(e);
        let source = match &record {
            Record::Prompt(line) => line.as_str(),
            Record::From(_, text) | Record::FromAgent(_, text) => text,
            _ => &source,
        };
        let recorded = self
            .frame
            .thumbnails
            .iter()
            .filter(|t| t.entry == e.id && self.images.contains_key(&t.key))
            .count();
        // The recorded images replace the ones kept while sending.
        let sent = if recorded > 0 { &[] } else { sent };
        let clean = if mine && e.session.backend() == "claude" {
            claude_pastes(source)
        } else {
            source.into()
        };
        let source = if mine {
            without_markers(&clean, recorded.max(sent.len()))
        } else {
            clean.as_ref()
        };
        let preview = message_preview(source, mine);
        let long = !writing && preview.len() < source.len();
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
                        .child(role.to_owned()),
                )
            })
            .when(peer, |d| {
                let within = matches!(record, Record::FromAgent(..));
                let whose = match (sender.is_some(), within) {
                    (true, _) => "· from a subagent",
                    (_, true) => "· from another agent",
                    _ => "· from another session",
                };
                d.child(caption(cx).flex_none().child(whose))
            })
            .when_some(sender.filter(|a| a.can_read), |d, a| {
                let address = a.address.clone();
                d.child(
                    Button::new(SharedString::from(format!("sender-{}", e.id)))
                        .ghost()
                        .xsmall()
                        .label("Open")
                        .tooltip("Open the history of this subagent")
                        .debug_selector(|| "agent-sender".into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_subagent(address.clone(), cx);
                        })),
                )
            })
            .when_some(time, |d, t| d.child(caption(cx).child(clock(t))))
            .when(e.phase == Some(Phase::Summary), |d| {
                d.child(
                    caption(cx)
                        .id("summary")
                        .debug_selector(|| format!("agent-summary-{}", e.id))
                        .flex_none()
                        .child("· summary")
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(
                                "A summary of what the agent was thinking between two steps. \
                                 Claude Code does not record the full text.",
                            )
                            .build(window, cx)
                        }),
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
        let mut body = div()
            .text_size(chrome_rems(15.))
            .line_height(chrome_rems(23.))
            .min_w_0();
        if !text.is_empty() {
            let content = if self.searching && !self.search.read(cx).value().trim().is_empty() {
                let hits = self.hits(cx);
                let current = hits.get(self.search_at.get() % hits.len().max(1));
                let source = if writing {
                    self.frame
                        .writing
                        .iter()
                        .find(|w| w.id == e.id)
                        .map_or(&*e.text, |w| w.text.as_str())
                } else {
                    &*e.text
                };
                let start = current.map_or(0, |(_, range)| {
                    source.floor_char_boundary(range.start.saturating_sub(320))
                });
                let end = current.map_or(source.len(), |(_, range)| {
                    source.ceil_char_boundary((range.end + 480).min(source.len()))
                });
                let ranges = hits
                    .iter()
                    .filter(|(id, r)| *id == e.id && r.start >= start && r.end <= end)
                    .map(|pair| {
                        let active = Some(pair) == current;
                        (
                            pair.1.start - start..pair.1.end - start,
                            HighlightStyle {
                                background_color: Some(cx.theme().primary.opacity(if active {
                                    1.
                                } else {
                                    0.25
                                })),
                                color: active.then_some(cx.theme().primary_foreground),
                                ..Default::default()
                            },
                        )
                    });
                StyledText::new(source[start..end].to_owned())
                    .with_highlights(ranges)
                    .into_any_element()
            } else if mine {
                text::plain(text.to_owned()).into_any_element()
            } else {
                let answer = !(peer || system || writing);
                self.markdown(text, &e.id, answer, cx)
            };
            let pages = Some((self.owner.clone(), self.route.clone()));
            body = body.child(text::selectable(
                &e.id,
                full,
                "Copy message",
                content,
                pages,
            ));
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
        let numbers = media::numbers(source, sent.len());
        let images = sent
            .iter()
            .enumerate()
            .map(|(i, t)| (t.clone(), numbers.get(i).copied(), picture::Source::Preview))
            .chain(self.recorded_images(e))
            .collect::<Vec<_>>();
        let count = images.len();
        let pictures = self
            .pictures(&e.id, images, cx)
            .when(mine, |row| row.justify_end());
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
        // Neither the user nor this agent wrote it. It has a bubble like the
        // user's, on the side of what comes in and without a color.
        let accent = if peer {
            cx.theme().muted_foreground
        } else {
            agent_color(&s.backend, cx)
        };
        let body = body.when(peer, |body| {
            body.debug_selector(|| "agent-peer".into())
                .max_w(relative(0.85))
                .px_4()
                .py_2p5()
                .rounded(chrome_rems(17.))
                .rounded_tl(chrome_rems(5.))
                .bg(cx.theme().foreground.opacity(0.07))
        });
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
                    .when(peer, |column| column.items_start())
                    .child(meta)
                    .children(pictures)
                    .when(!source.is_empty(), |column| {
                        column.child(body.when(progress || system, |d| {
                            d.text_color(cx.theme().muted_foreground)
                        }))
                    }),
            )
    }

    fn recorded_images<'a>(
        &'a self,
        e: &'a Entry,
    ) -> impl Iterator<Item = (media::Preview, Option<u32>, picture::Source)> + 'a {
        let images = self.frame.thumbnails.iter().filter(|t| t.entry == e.id);
        images.filter_map(|t| {
            let preview = media::Preview {
                key: t.key.clone(),
                width: t.width,
                height: t.height,
                full: t.full,
                image: self.images.get(&t.key)?.clone(),
            };
            let source = picture::Source::History(t.entry.clone(), t.key.clone());
            Some((preview, t.paste_number, source))
        })
    }

    fn pictures(
        &self,
        id: &str,
        images: Vec<(media::Preview, Option<u32>, picture::Source)>,
        cx: &mut Context<Self>,
    ) -> Div {
        let several = images.len() > 1;
        let selector = format!("agent-images-{id}");
        let mut pictures = row()
            .debug_selector(move || selector)
            .w_full()
            .flex_wrap()
            .gap_2();
        for (index, (t, number, source)) in images.into_iter().enumerate() {
            let (width, height) = picture_size(t.width, t.height, several);
            let expected = source.clone();
            let offered = self.has_source(&source).then(|| source.clone());
            let panel = cx.weak_entity();
            let shown = picture::Shown::new(t.clone(), source).after(&self.shown_pictures.borrow());
            self.shown_pictures.borrow_mut().push(shown.clone());
            pictures = pictures.child(
                div()
                    .id(SharedString::from(format!("image-{id}-{index}-{}", t.key)))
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
                            .object_fit(gpui_kit::ObjectFit::Cover),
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
                    .on_hover(cx.listener(move |this, rests: &bool, _, cx| {
                        this.expect_picture(&expected, *rests, cx)
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_picture(shown.clone(), window, cx)
                    }))
                    .map(|image| match offered {
                        None => image.into_any_element(),
                        Some(source) => image
                            .context_menu(move |menu, _, _| {
                                let (panel, source) = (panel.clone(), source.clone());
                                crate::workspace::picture::take_menu(menu, move |what, cx| {
                                    let _ = panel.update(cx, |panel, cx| {
                                        panel.take_shown(&source, what, cx);
                                    });
                                })
                            })
                            .into_any_element(),
                    }),
            );
        }
        pictures
    }

    /// A command that ran in the CLI, or what it printed.
    fn note(&self, e: &Entry, command: bool, text: &str, cx: &mut Context<Self>) -> Div {
        const LINES: usize = 8;
        let cut = text.match_indices('\n').nth(LINES - 1);
        let long = cut.filter(|_| !command).map(|(end, _)| end);
        let expanded = self.expanded.contains(&e.id);
        let shown = &text[..long.filter(|_| !expanded).unwrap_or(text.len())];
        let id = e.id.clone();
        let muted = cx.theme().muted_foreground;
        let body = text::selectable(
            &e.id,
            text.to_owned().into(),
            "Copy",
            text::plain(shown.to_owned()),
            None,
        );
        row()
            .items_start()
            .gap_2()
            .pl_1()
            // Output belongs to the command right above it.
            .when(!command, |d| d.mt(chrome_rems(-14.)))
            .child(
                div()
                    .flex_none()
                    .w(chrome_rems(15.))
                    .pt(chrome_rems(2.))
                    .when(command, |d| {
                        d.child(
                            Icon::new(IconName::Terminal)
                                .size(chrome_rems(15.))
                                .text_color(muted),
                        )
                    }),
            )
            .child(
                column()
                    .flex_1()
                    .gap_1()
                    .child(
                        caption(cx)
                            .when(command, |d| d.text_color(cx.theme().foreground))
                            .child(body),
                    )
                    .when_some(long, |d, end| {
                        let label = if expanded {
                            "Show less".to_owned()
                        } else {
                            disclosure_label(&text[end..])
                        };
                        d.child(
                            row().child(
                                Button::new(SharedString::from(format!("expand-{id}")))
                                    .ghost()
                                    .xsmall()
                                    .label(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.expanded.remove(&id) {
                                            this.expanded.insert(id.clone());
                                        }
                                        cx.notify();
                                    })),
                            ),
                        )
                    }),
            )
    }

    /// The steps between two messages, with the pictures the agent looked at.
    fn tools(&self, tools: &[&Activity], mut viewed: &[&Entry], cx: &mut Context<Self>) -> Div {
        let mut section = column();
        let mut start = 0;
        for (i, tool) in tools.iter().enumerate() {
            if let Some(message) = self.dispatches.get(&tool.id) {
                if start < i {
                    section = section.child(self.tool_group(
                        &tools[start..i],
                        std::mem::take(&mut viewed),
                        cx,
                    ));
                }
                section = section.child(self.dispatch(tool, message, cx));
                start = i + 1;
            }
        }
        if start == 0 {
            return self.tool_group(tools, viewed, cx);
        }
        if start < tools.len() || !viewed.is_empty() {
            section = section.child(self.tool_group(&tools[start..], viewed, cx));
        }
        section
    }

    fn tool_group(&self, tools: &[&Activity], viewed: &[&Entry], cx: &mut Context<Self>) -> Div {
        let images = viewed
            .iter()
            .flat_map(|e| self.recorded_images(e))
            .collect::<Vec<_>>();
        let Some(first) = tools.first() else {
            // Their steps are no longer in the page.
            return match viewed.first() {
                Some(e) if !images.is_empty() => column()
                    .mb_2()
                    .child(
                        row()
                            .pl_1()
                            .child(self.images_button(&e.id, images.len(), cx)),
                    )
                    .children(self.viewed_images(&e.id, images, cx)),
                _ => column(),
            };
        };
        let id = first.id.clone();
        let toggle = id.clone();
        let open = self.open_tools.contains(&id);
        let count = |status| tools.iter().filter(|t| t.status == status).count();
        let failed = count(ActivityStatus::Failed);
        // Agents try things and go on. A failed step is a detail of the group
        // unless nothing in it worked.
        let (icon, color) = if failed == tools.len() {
            (IconName::TriangleAlert, cx.theme().warning)
        } else if failed + count(ActivityStatus::Completed) == tools.len() {
            (IconName::CircleCheck, cx.theme().success)
        } else {
            (IconName::Wrench, cx.theme().muted_foreground)
        };
        let names = tools
            .iter()
            .rev()
            .take(2)
            .map(|t| self.tool_summary(t))
            .collect::<Vec<_>>()
            .join("   ·   ");
        let label = if tools.len() == 1 {
            "1 tool".into()
        } else {
            format!("{} tools", tools.len())
        };
        let mut section = column().gap_1().mb_2();
        section = section.child(
            row()
                .gap_2()
                .pl_1()
                .child(if self.steps_run(tools) {
                    let place = self.running.clone();
                    crate::workspace::working::ring_room(chrome_rems(15.), place).into_any_element()
                } else {
                    Icon::new(icon)
                        .size(chrome_rems(15.))
                        .text_color(color)
                        .into_any_element()
                })
                .child(
                    Button::new(SharedString::from(format!("tools-{id}")))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        }))
                        .label(label)
                        .debug_selector(|| format!("agent-tools-{id}"))
                        .accessibility_label("Toggle tool activity")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.open_tools.remove(&toggle) {
                                this.open_tools.insert(toggle.clone());
                            }
                            cx.notify();
                        })),
                )
                .when(failed > 0, |row| {
                    row.child(
                        caption(cx)
                            .debug_selector(|| "agent-tools-failed".into())
                            .flex_none()
                            .child(format!("{failed} failed")),
                    )
                })
                .when(!images.is_empty(), |row| {
                    row.child(self.images_button(&id, images.len(), cx))
                })
                .child(caption(cx).flex_1().truncate().child(names)),
        );
        section = section.children(self.viewed_images(&id, images, cx));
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

    fn images_button(&self, id: &str, count: usize, cx: &mut Context<Self>) -> Button {
        let id = format!("viewed-{id}");
        let label = if count == 1 {
            "Image the agent looked at"
        } else {
            "Images the agent looked at"
        };
        Button::new(SharedString::from(id.clone()))
            .debug_selector(|| "agent-viewed-images".into())
            .ghost()
            .xsmall()
            .icon(Icon::new(IconName::Image))
            .label(count.to_string())
            .selected(self.expanded.contains(&id))
            .accessibility_label(label)
            .tooltip(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.expanded.remove(&id) {
                    this.expanded.insert(id.clone());
                }
                cx.notify();
            }))
    }

    fn viewed_images(
        &self,
        id: &str,
        images: Vec<(media::Preview, Option<u32>, picture::Source)>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let open = !images.is_empty() && self.expanded.contains(&format!("viewed-{id}"));
        open.then(|| self.pictures(id, images, cx).pl_9())
    }

    pub(super) fn reconcile_anchor(&mut self, next: &Frame) {
        let Some(id) = self.anchor.as_ref() else {
            return;
        };
        // Where the reader is by now is another matter: it does not scroll.
        if self
            .earlier
            .entries()
            .chain(&next.entries)
            .all(|e| &e.id != id)
        {
            self.anchor = None;
            self.flash = None;
        }
    }

    fn jump(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.flash = None;
        self.anchor = index
            .and_then(|i| self.saved().nth(i))
            .map(|e| e.id.clone());
        if let Some(i) = index {
            let rows = self.saved().take(i).filter(|e| !aside(e)).count();
            let header = usize::from(self.frame.earlier);
            let gap = self.frame.earlier
                && self.earlier.can_read(true)
                && i >= self.earlier.entries().count();
            self.scroll
                .scroll_to_top_of_item(rows + header + usize::from(gap));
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
            self.earlier.latest();
            self.hit_cache.take();
            self.retain_texts(&self.frame);
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn step_prompt(&mut self, forward: bool, cx: &mut Context<Self>) {
        let steps = prompt_steps(self.saved(), self.anchor.as_deref());
        if let Some(i) = if forward { steps.next } else { steps.previous } {
            self.jump(Some(i), cx);
        }
    }

    /// A click on the history or a button leaves no text field with the
    /// keyboard. What is typed or pasted then belongs to the message.
    fn stray_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let typing = self.draft.read(cx).focus_handle(cx).is_focused(window)
            || self.search.read(cx).focus_handle(cx).is_focused(window);
        if typing
            || self.stage() != Stage::Chat
            || self.checking()
            || self.prompts
            || self.searching
            || self.settings.open
            || GlobalState::is_in_deferred_context(cx)
        {
            return false;
        }
        if key.key == "v" && key.modifiers == Modifiers::secondary_key(cx) {
            self.focus_draft(window, cx);
            window.dispatch_action(Box::new(Paste), cx);
            return true;
        }
        // Option writes characters on macOS. Space and Enter press a button.
        let plain = key.modifiers.is_subset_of(&Modifiers {
            shift: true,
            alt: cfg!(target_os = "macos"),
            ..Modifiers::default()
        });
        let text = key
            .key_char
            .as_deref()
            .filter(|text| plain && !text.trim().is_empty() && !text.chars().any(char::is_control));
        let Some(text) = text else {
            return false;
        };
        self.focus_draft(window, cx);
        self.draft.update(cx, |d, cx| d.insert(text, window, cx));
        true
    }

    fn prompt_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if self.picture_key(key, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.searching
            && self.search.read(cx).focus_handle(cx).is_focused(window)
            && !self.search.read(cx).is_composing()
            && key.key == "enter"
            && key.modifiers.is_subset_of(&Modifiers {
                shift: true,
                ..Default::default()
            })
        {
            self.move_hit(key.modifiers.shift, cx);
            cx.notify();
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.searching && key.key == "escape" {
            self.back_to_chat(None, window, cx);
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.live.focused.get() {
            return;
        }
        if self.stray_key(key, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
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
            || self.saved().next().is_none()
            || GlobalState::is_in_deferred_context(cx)
            || self.owner.upgrade().is_none_or(|owner| {
                let owner = owner.read(cx);
                !owner.agent_in_sight(&self.route) || owner.key_command(key, window, cx).is_some()
            })
        {
            return;
        }
        cx.stop_propagation();
        self.step_prompt(key.key == "down", cx);
    }

    fn prompt_navigation(&self, cx: &mut Context<Self>) -> Div {
        let steps = prompt_steps(self.saved(), self.anchor.as_deref());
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

    pub(in crate::workspace) fn open_find(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.stage() != Stage::Chat || self.settings.open || self.live.focused.get() {
            return false;
        }
        self.prompts = false;
        self.searching = true;
        self.search.update(cx, |field, cx| {
            field.focus(window, cx);
            field.select_all(window, cx)
        });
        cx.notify();
        true
    }

    fn hits(&self, cx: &App) -> Hits {
        let query = self.search.read(cx).value();
        let frame = Arc::downgrade(&self.frame);
        if let Some(cache) = self
            .hit_cache
            .borrow()
            .as_ref()
            .filter(|c| c.frame.ptr_eq(&frame) && c.query == query.trim())
        {
            return cache.hits.clone();
        }
        let Some(re) = crate::workspace::viewer::find::literal(query.trim()) else {
            return Hits::default();
        };
        let live = self
            .frame
            .writing
            .iter()
            .rev()
            .map(|w| (&w.id, w.text.as_str()));
        let saved = self
            .saved()
            .rev()
            .filter(|e| !aside(e))
            .map(|e| (&e.id, e.text.as_str()));
        let hits = std::rc::Rc::new(
            live.chain(saved)
                .flat_map(|(id, text)| re.find_iter(text).map(move |m| (id.clone(), m.range())))
                .take(10001)
                .collect::<Vec<_>>(),
        );
        // Newly streamed matches precede recorded messages. Keep the same
        // occurrence selected when its message is still present.
        if let Some(previous) = self
            .hit_cache
            .borrow()
            .as_ref()
            .filter(|c| c.query == query.trim())
        {
            let at = self.search_at.get();
            let retained = previous
                .hits
                .get(at)
                .and_then(|hit| hits.iter().position(|candidate| candidate == hit));
            self.search_at
                .set(retained.unwrap_or_else(|| at.min(hits.len().saturating_sub(1))));
        }
        self.hit_cache.replace(Some(Matches {
            frame,
            query: query.trim().into(),
            hits: hits.clone(),
        }));
        hits
    }

    fn move_hit(&mut self, back: bool, cx: &App) {
        let n = self.hits(cx).len();
        if n > 0 {
            self.search_at.set(if back {
                (self.search_at.get() + n - 1) % n
            } else {
                (self.search_at.get() + 1) % n
            });
        }
    }

    fn back_to_chat(&mut self, entry: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.searching = false;
        self.prompts = false;
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        let index = entry.and_then(|id| self.saved().position(|e| e.id == id));
        self.jump(index, cx);
        self.focus.focus(window, cx);
    }

    fn page_button(&self, newer: bool, cx: &mut Context<Self>) -> Div {
        let line = row().justify_center();
        if !self.earlier.can_read(newer) {
            return line.child(caption(cx).child("Beginning of available history"));
        }
        let (id, icon, title) = if newer {
            ("agent-newer", IconName::ChevronDown, "Load newer messages")
        } else {
            (
                "agent-earlier",
                IconName::ChevronUp,
                "Load earlier messages",
            )
        };
        let busy = self
            .earlier
            .loading
            .as_ref()
            .map(|(direction, _)| *direction);
        let label = if busy == Some(newer) {
            "Loading messages…"
        } else if self.earlier.failed == Some(newer) {
            "Could not load messages · Retry"
        } else {
            title
        };
        line.child(
            icon_button(id, icon, title)
                .label(label)
                .debug_selector(move || id.into())
                .disabled(busy.is_some())
                .on_click(cx.listener(move |panel, _, _, cx| panel.load_page(newer, cx))),
        )
    }

    fn history(&self, s: &Session, cx: &mut Context<Self>) -> AnyElement {
        let filtered = self.searching || self.prompts;
        self.running.set(None);
        // Whoever reads the end keeps it in view while content grows below.
        if !filtered && self.flash.is_none() && at_chat_end(&self.scroll) {
            self.scroll.scroll_to_bottom();
        }
        let query = self.search.read(cx).value();
        let finding = self.searching && !query.trim().is_empty();
        let hits = if finding {
            self.hits(cx)
        } else {
            Hits::default()
        };
        let hit = hits.get(self.search_at.get() % hits.len().max(1));
        let show = |id: &str| !finding || hit.is_some_and(|(key, _)| key == id);
        let mode = if self.prompts {
            "agent-prompts-list"
        } else if filtered {
            "agent-results"
        } else {
            "agent-history"
        };
        let mut shown = Vec::new();
        let mut list = column()
            .id(mode)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_5()
            .gap_5();
        let earlier = self.earlier.entries().collect::<Vec<_>>();
        let times = self
            .saved()
            .map(|e| timestamp(e.at.as_deref()))
            .collect::<Vec<_>>();
        let recent_times = &times[earlier.len()..];
        let slots = tool_slots(&self.frame, recent_times);
        let results = results::slots(
            &self.frame,
            recent_times,
            self.show_subagent_results && !filtered,
        );
        let mut previous = None;
        // A drag redraws the window with every move of the mouse and passes
        // over all caches, and a pane that changes its width wraps all text
        // anew. What is out of sight only has to keep its place.
        let still = !filtered && self.moves(cx);
        let was_partial = self.partial.replace(false);
        let rests = self.rests.take();
        let goes_on = still || was_partial || rests;
        let keeps = (!filtered).then(|| self.keeps(goes_on, cx));
        let keeps = keeps.flatten();
        let shown_before = self.shown_pictures.take();
        let today = worker::local_time(OffsetDateTime::now_utc()).date();
        let mut empty = results.is_empty();
        let n = times.len();
        if !filtered && self.frame.earlier {
            shown.push(String::new());
            list = list.child(self.page_button(false, cx));
        }
        let (mut steps, mut viewed, mut outcomes) = (Vec::new(), Vec::new(), Vec::new());
        if self.searching {
            for w in self.frame.writing.iter().rev().filter(|w| show(&w.id)) {
                let entry = writing::entry(w, s);
                list = list.child(centered(self.message(&entry, s, None, cx)));
                empty = false;
            }
        }
        // The break between pages can also precede tools alone.
        for row in 0..=n {
            if !filtered
                && row == earlier.len()
                && self.frame.earlier
                && self.earlier.can_read(true)
            {
                shown.push(String::new());
                list = list.child(self.page_button(true, cx));
            }
            if row == n {
                break;
            }
            let i = if filtered { n - row - 1 } else { row };
            let recent = i.checked_sub(earlier.len());
            let e = match recent {
                Some(i) => &self.frame.entries[i],
                None => earlier[i],
            };
            if (self.prompts && !prompt(e)) || !show(&e.id) {
                continue;
            }
            if let Some(i) = recent.filter(|_| !filtered) {
                steps.extend(slots[i].iter().copied());
                if let Some(events) = results.get(i) {
                    outcomes.extend_from_slice(events);
                }
            }
            if aside(e) {
                // What belongs to it appears with the next message.
                if !filtered && viewed_image(e) {
                    viewed.push(e);
                }
                continue;
            }
            empty = false;
            let at = shown.len();
            shown.push(e.id.clone());
            if let Some(height) = still.then(|| self.hidden(at, &e.id)).flatten() {
                previous = times[i].map(|t| t.date()).or(previous);
                steps.clear();
                viewed.clear();
                outcomes.clear();
                list = list.child(div().flex_none().h(height));
                self.partial.set(true);
                continue;
            }
            let mut item = column();
            if let Some(date) = times[i].map(|t| t.date()) {
                if previous != Some(date) {
                    item = item.child(day(date, today, cx));
                    previous = Some(date);
                }
            }
            if !steps.is_empty() || !viewed.is_empty() || !outcomes.is_empty() {
                item = item.child(self.steps(&steps, &viewed, &outcomes, cx));
                steps.clear();
                viewed.clear();
                outcomes.clear();
            }
            let row = centered(item.child(self.message(e, s, times[i], cx)));
            list = list.child(match &keeps {
                Some(keeps) => keeps.mark(&e.id, row),
                None => row.into_any_element(),
            });
        }
        let under_way = match filtered {
            true => Vec::new(),
            false => self.under_way_here(s, cx),
        };
        let empty = empty && (filtered || self.frame.writing.is_empty());
        if empty && (filtered || self.unclear() || under_way.is_empty()) {
            let text = if filtered {
                Some("No matching messages")
            } else if self.unclear() {
                Some("Splitty cannot tell which conversation this is. Messages reach it anyway.")
            } else if !self.loaded() || self.frame.problem.is_some() || self.frame.earlier {
                // What it waits for, or what is wrong, stands elsewhere.
                None
            } else if self.frame.selected().is_none() {
                Some("New conversation")
            } else {
                Some("No messages yet")
            };
            list = list.children(text.map(|text| {
                let line = caption(cx).debug_selector(move || format!("agent-says-{text}"));
                centered(line.child(text))
            }));
            if !filtered && self.unclear() {
                list = list.child(self.candidates(s, cx));
            }
        }
        if !filtered {
            steps.extend(slots[self.frame.entries.len()].iter().copied());
            if let Some(events) = results.last() {
                outcomes.extend_from_slice(events);
            }
            let mut item = column();
            if !steps.is_empty() || !viewed.is_empty() || !outcomes.is_empty() {
                item = item.child(self.steps(&steps, &viewed, &outcomes, cx));
                if self.frame.writing.is_empty() {
                    list = list.child(centered(std::mem::replace(&mut item, column())));
                }
            }
            for writing in &self.frame.writing {
                let at = shown.len();
                shown.push(writing.id.clone());
                if let Some(height) = still.then(|| self.hidden(at, &writing.id)).flatten() {
                    item = column();
                    list = list.child(div().flex_none().h(height));
                    self.partial.set(true);
                    continue;
                }
                let entry = writing::entry(writing, s);
                let row = centered(item.child(self.message(&entry, s, None, cx)));
                list = list.child(match &keeps {
                    Some(keeps) => keeps.mark(&entry.id, row),
                    None => row.into_any_element(),
                });
                item = column();
            }
        }
        list = list.children(under_way);
        if !filtered {
            self.rows.replace(shown);
        }
        // Those left out are still there to leaf through.
        if self.partial.get() {
            self.shown_pictures.replace(shown_before);
        }
        text::History {
            mode,
            session: s.address.clone(),
            list,
            scroll: (!filtered).then(|| self.scroll.clone()),
            keeps,
            position: (!filtered).then(|| self.position.clone()),
        }
        .into_any_element()
    }

    /// Messages of this conversation that its history does not show yet.
    fn under_way_here(&self, s: &Session, cx: &mut Context<Self>) -> Vec<Div> {
        let pending = self.pending.iter();
        let pending = pending.filter(|p| self.in_sight(p, &s.address, cx));
        let pending: Vec<_> = pending.collect();
        let mut list = Vec::new();
        // All that wait go out together, so the last one has the button.
        let last = pending.iter().rfind(|p| self.waits(p));
        let last = last.filter(|_| self.live.now).map(|p| &p.entry.id);
        for p in pending {
            list.push(centered(
                column()
                    .debug_selector(|| "agent-pending".into())
                    .child(self.message(&p.entry, s, timestamp(p.entry.at.as_deref()), cx))
                    .when_some(self.pending_label(p, cx), |d, label| {
                        d.child(
                            row()
                                .justify_end()
                                .gap_1()
                                .pr(chrome_rems(42.))
                                .child(
                                    caption(cx)
                                        .debug_selector(move || format!("agent-message-{label}"))
                                        .child(label),
                                )
                                .when(self.can_take_back(p) && last == Some(&p.entry.id), |line| {
                                    line.child(
                                        Button::new(SharedString::from(format!(
                                            "send-now-{}",
                                            p.entry.id
                                        )))
                                        .ghost()
                                        .xsmall()
                                        .debug_selector(|| "agent-send-now".into())
                                        .icon(Icon::new(IconName::ArrowUp))
                                        .label("Send now")
                                        .tooltip(
                                            "Interrupt the agent, so that it takes up the \
                                             messages that wait",
                                        )
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.send_now(window, cx)
                                            }),
                                        ),
                                    )
                                })
                                .when(self.held_up(p, cx) || self.can_take_back(p), |line| {
                                    let id = format!("take-back-{}", p.entry.id);
                                    line.child(
                                        Button::new(SharedString::from(id))
                                            .ghost()
                                            .xsmall()
                                            .debug_selector(|| "agent-take-back".into())
                                            .icon(Icon::new(IconName::Pencil))
                                            .label("Edit")
                                            .tooltip(
                                                "Take the messages that wait back into the \
                                             input box",
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.take_back(window, cx)
                                            })),
                                    )
                                }),
                        )
                    }),
            ));
        }
        list
    }

    fn pending_label(&self, p: &Pending, cx: &App) -> Option<&'static str> {
        match p.sent {
            None if self.stage() == Stage::Starting => Some("Goes out as soon as the agent is up"),
            None if self.loss().is_some() && p.is_in_doubt() => {
                Some("Checked when the connection is back")
            }
            None if self.loss().is_some() => Some("Goes out when the connection is back"),
            None if p.is_here() && self.is_silent(cx) => Some("Goes out when the terminal answers"),
            None if self.held_up(p, cx) => Some("Goes out after a check of the terminal"),
            None => Some("Sending…"),
            Some(_) if self.waits(p) => Some("Waiting for its turn"),
            Some(_) if p.unconfirmed => Some("Sent, but the history has not confirmed it"),
            Some(_) => None,
        }
    }

    /// The CLI records a message when it takes it up.
    fn waits(&self, p: &Pending) -> bool {
        self.active() && p.sent.is_some_and(|at| at.elapsed() > QUEUED)
    }

    /// Only Claude Code is known to return its queue to the input line.
    fn can_take_back(&self, p: &Pending) -> bool {
        self.waits(p) && self.cli() == Some("claude") && self.stage() == Stage::Chat && !self.busy()
    }

    /// Conversations that could be the one in this terminal.
    fn candidates(&self, s: &Session, cx: &mut Context<Self>) -> Div {
        let mut sessions = self
            .frame
            .sessions
            .iter()
            .filter(|c| c.backend == s.backend && !worker::is_subagent(c) && c.can_read)
            .collect::<Vec<_>>();
        sessions.sort_by_cached_key(|c| std::cmp::Reverse(session_time(c)));
        let mut list = column().gap_1();
        for session in sessions.into_iter().take(12) {
            let address = session.address.clone();
            let title = session_name(session);
            let when = session_time(session).map(clock);
            let place = session.cwd.as_deref().and_then(|p| p.rsplit('/').next());
            let detail = [when.as_deref(), place]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("  ·  ");
            list = list.child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(title.unwrap_or(&session.id).to_owned()),
                    )
                    .child(caption(cx).child(detail))
                    .child(
                        Button::new(SharedString::from(format!("show-{address}")))
                            .xsmall()
                            .label("Show history")
                            .debug_selector(|| "agent-candidate".into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose(Some(address.clone()), cx)
                            })),
                    ),
            );
        }
        centered(list)
    }

    /// What the chat waits for before it has anything to show.
    fn awaits(&self) -> Option<SharedString> {
        let starts = || {
            format!(
                "Starting {}…",
                self.provider().map_or("the agent", backend_name)
            )
        };
        let blank = self.frame.entries.is_empty() && self.pending.is_empty();
        Some(match self.stage() {
            Stage::Starting => starts().into(),
            _ if self.checking() => "Checking the terminal…".into(),
            Stage::Looking if self.deaf().is_some() => return None,
            Stage::Looking => "Looking for the agent…".into(),
            Stage::Nothing if self.launch.is_some() && !self.seen => starts().into(),
            Stage::Chat if blank && !self.loaded() => "Loading the conversation…".into(),
            _ => return None,
        })
    }

    /// None while there is nothing to say. What it waits for stands below.
    fn state(&self, session: Option<&Session>, cx: &App) -> Option<(String, Hsla)> {
        let theme = cx.theme();
        if let Some(away) = self.away() {
            return Some((away.into(), theme.muted_foreground));
        }
        if self.stage() == Stage::Starting {
            return Some(("Starting…".into(), theme.muted_foreground));
        }
        let unread = self.stage() == Stage::Chat && !self.loaded() && !self.active();
        if self.checking() || unread {
            return None;
        }
        if let Some(s) = session.filter(|s| worker::is_subagent(s) && self.stage() == Stage::Chat) {
            return Some((status(s), status_color(s, cx)));
        }
        Some(match self.stage() {
            Stage::Looking => return None,
            Stage::Starting => ("Starting…".into(), theme.muted_foreground),
            Stage::Nothing if self.launch.is_some() && !self.seen => {
                ("Starting…".into(), theme.muted_foreground)
            }
            Stage::Nothing if self.ends() => return None,
            Stage::Nothing => ("Not running".into(), theme.muted_foreground),
            Stage::List => ("Session list".into(), theme.muted_foreground),
            Stage::Dialog if !self.blocked() => (self.question().0.into(), theme.info),
            Stage::Dialog => (self.question().0.into(), theme.warning),
            Stage::Chat if self.active() => {
                let label = session.map_or("Working", |s| self.turn_word(s));
                (label.into(), theme.info)
            }
            Stage::Chat => ("Ready".into(), theme.success),
        })
    }

    /// The buttons that only a chat has lose their words first, so that the
    /// switch keeps its place in most panes when it is used.
    fn header(&self, session: Option<&Session>, cx: &mut Context<Self>) -> Fitting {
        Fitting::new(2, |words| self.header_with(words, session, cx))
    }

    fn header_with(&self, words: u8, session: Option<&Session>, cx: &mut Context<Self>) -> Div {
        let own = self.frame.target.as_ref().is_some_and(|t| t.automatic());
        let alone = (self.owner.upgrade()).is_some_and(|owner| owner.read(cx).compact);
        let head = agent_header(
            self.provider(),
            self.state(session, cx),
            session.map(|s| (s, own)),
            self.launch,
            // The compact layout names the host in its own header.
            self.host.as_deref().filter(|_| !alone),
            words == 0,
            cx,
        );
        let mut buttons = row().flex_none().gap_2();
        if self.stage() == Stage::Chat && matches!(self.cli(), Some("claude" | "codex" | "agy")) {
            buttons = buttons.child(
                icon_button("sessions", IconName::List, "Show the sessions of this CLI")
                    .when(words > 1, |b| b.label("Sessions"))
                    .debug_selector(|| "agent-sessions".into())
                    .disabled(self.locked())
                    .on_click(cx.listener(|this, _, window, cx| this.open_sessions(window, cx))),
            );
        }
        if !self.frame.entries.is_empty() {
            buttons = buttons
                .child(
                    icon_button("prompts", IconName::MessagesSquare, "Recent prompts")
                        .when(words > 1, |b| b.label("Prompts"))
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
                                this.open_find(window, cx);
                            }
                        },
                    )),
                );
        }
        let chosen =
            self.frame.target.as_ref().is_some_and(|t| !t.automatic()) && self.subagent().is_none();
        let buttons = buttons.when(chosen, |buttons| {
            buttons.child(
                icon_button("change", IconName::ArrowLeftRight, "Show another history")
                    .disabled(self.locked())
                    .on_click(cx.listener(|this, _, _, cx| this.choose(None, cx))),
            )
        });
        // The compact layout has the switch in its header too.
        if alone {
            return head.child(buttons);
        }
        let (owner, size) = (self.owner.clone(), SwitchSize::new(words == 0));
        head.child(buttons.child(mode_switch(owner, &self.route, true, size, cx)))
    }

    /// The agent needs more than a message. Its own dialog is right below.
    fn call(&self, cx: &mut Context<Self>) -> Div {
        let (heading, text) = self.question();
        let color = cx.theme().warning;
        let fills = self.dialog_height(cx).is_none();
        let (heading, text) = match self.stage() {
            Stage::List => ("Open a session. Its conversation appears here.", None),
            _ if self.blocked() => (heading, text),
            _ if self.unrecognized() => ("Waiting for the agent’s input line.", None),
            _ => ("The chat returns when this dialog closes.", None),
        };
        centered(
            row()
                .debug_selector(|| "agent-call".into())
                .gap_2()
                .py_2()
                .child(
                    Icon::new(IconName::Terminal)
                        .size(chrome_rems(16.))
                        .text_color(color),
                )
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(heading),
                )
                .children(text.map(|text| {
                    caption(cx)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(excerpt(text, 240).to_owned())
                }))
                .when(self.unrecognized(), |bar| {
                    bar.child(
                        Button::new("agent-read-instead")
                            .debug_selector(|| "agent-read-instead".into())
                            .xsmall()
                            .label(if self.reading_instead() {
                                "Show terminal"
                            } else {
                                "Back to chat"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.unrecognized() {
                                    this.live.reading = !this.live.reading;
                                    this.place_focus(window, cx);
                                    cx.notify();
                                }
                            })),
                    )
                })
                .when(
                    self.stage() == Stage::Dialog && !self.reading_instead(),
                    |bar| {
                        let (icon, tip) = if fills {
                            (IconName::ChevronDown, "Show less of the terminal")
                        } else {
                            (IconName::ChevronUp, "Show the whole terminal")
                        };
                        bar.child(div().flex_1()).child(
                            icon_button("agent-tall", icon, tip)
                                .xsmall()
                                .debug_selector(|| "agent-tall".into())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.live.tall = Some(!fills);
                                    this.place_focus(window, cx);
                                    cx.notify();
                                })),
                        )
                    },
                ),
        )
    }

    fn terminal(&self, height: Option<Length>, cx: &mut Context<Self>) -> Div {
        column()
            .debug_selector(|| "agent-terminal".into())
            .w_full()
            .min_h_0()
            // In a low pane it leaves the composer in sight.
            .map(|d| match height {
                Some(height) => d.h(height),
                None => d.flex_1(),
            })
            .border_t_1()
            .border_color(cx.theme().border.opacity(0.65))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.live.terminal.read(cx).part()),
            )
    }

    fn footer(&self, s: &Session, cramped: bool, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let mut area = column().pt_1().gap_2();
        area = if cramped {
            area.pb_1()
        } else {
            area.pb_4()
                .when(
                    !self.prompts && !self.searching && self.saved().next().is_some(),
                    |d| d.child(self.prompt_navigation(cx)),
                )
                .children(self.goal_text(s, cx))
                .children(self.todo_list(s, cx))
                .children(self.limits_details(false, cx))
                .child(self.activity(s, cx))
        };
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
        if self.settings.open {
            area = area.child(self.settings_view(s, cx));
        }
        {
            let native = self.native_draft(cx);
            let empty = self.draft.read(cx).value().trim().is_empty();
            if let Some(choices) = self.choices_view(cx) {
                area = area.child(choices);
            }
            let panel = cx.entity().downgrade();
            let open_marked =
                move |click: &InlineTokenClickEvent, window: &mut Window, cx: &mut App| {
                    let number = click.token().id().parse::<usize>().unwrap_or_default();
                    let _ = panel.update(cx, |panel, cx| {
                        let photos = panel.draft_images();
                        let photo = photos.iter().find(|(n, _)| *n == number);
                        let Some(preview) = photo.map(|(_, p)| p.preview.clone()) else {
                            return;
                        };
                        let source = picture::Source::Draft(preview.key.clone());
                        panel.open_picture(picture::Shown::new(preview, source), window, cx);
                    });
                };
            let photos = self.draft_images();
            let active = self.active();
            let stop = active && empty && photos.is_empty();
            let starting = self.stage() == Stage::Starting;
            let ready = starting || self.stage() == Stage::Chat;
            let locked = match stop {
                true => self.busy() && !self.is_quiet(),
                false => self.media.busy(),
            };
            let disabled = !ready
                || locked
                || self.live.opening.is_some()
                || (!stop && photos.is_empty() && empty);
            let retry = self.requires_click();
            if retry {
                area = area.child(caption(cx).text_color(cx.theme().warning).child(
                    "Check the history before sending this again. Click the arrow to send.",
                ));
            }
            let action = if stop {
                "Stop"
            } else if native {
                "Run command"
            } else if retry {
                "Send again"
            } else {
                "Send"
            };
            let label = if self.media.reading {
                "Reading images…"
            } else if self.sending {
                "Sending…"
            } else if starting {
                ""
            } else if let Some(hint) = self.away_hint(empty, cx) {
                hint
            } else if self.checks() {
                "Checking the terminal…"
            } else if native && !photos.is_empty() {
                "Remove the images to run a command"
            } else if self.reading_instead() {
                "You can draft while the terminal is busy"
            } else if !ready {
                "Answer in the terminal above first"
            } else if native && super::typing::clean(&self.draft.read(cx).value()).starts_with('!')
            {
                "Runs as a shell command"
            } else if active && !empty {
                "The agent is working and gets this next"
            } else {
                ""
            };
            // Beside a keyboard that leaves little room, the conversation gets
            // the lines of the box that a short message does not need.
            let flat = cramped && photos.is_empty();
            let field = div()
                .map(|field| match flat {
                    true => field.flex_1().min_w_0(),
                    false => field.min_h(chrome_rems(48.)),
                })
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
                .on_action(|_: &gpui_kit::base::input::Enter, _, cx| cx.stop_propagation())
                .child(
                    Textarea::new(&self.draft)
                        .token(|mark, _, cx| {
                            let color = cx.theme().info;
                            div()
                                .debug_selector(|| "agent-draft-mark".into())
                                .h(mark.line_height() * 0.9)
                                .flex()
                                .items_center()
                                .px_1p5()
                                .rounded(chrome_rems(6.))
                                .cursor_pointer()
                                .bg(color.opacity(if mark.is_selected() { 0.45 } else { 0.18 }))
                                .text_color(color)
                                .child(mark.token().label().clone())
                        })
                        .on_token_click(open_marked)
                        .appearance(false)
                        .bordered(false)
                        .w_full()
                        .aria_label("Message the agent"),
                );
            let dictated = self.dictated(cx);
            let stop = stop && dictated.is_none();
            let send = Button::new("send")
                .debug_selector(|| "agent-send".into())
                .when(!stop, |b| b.primary())
                .rounded(px(24.))
                .icon(Icon::new(if stop {
                    IconName::Square
                } else {
                    IconName::ArrowUp
                }))
                .accessibility_label(action)
                .tooltip(if stop {
                    "Stop the agent".to_owned()
                } else if retry {
                    action.to_owned()
                } else {
                    format!("{action} · Enter   /   New line · Shift+Enter")
                })
                .disabled(disabled && dictated.is_none())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some((id, _)) = dictated {
                        this.send_dictated(id, window, cx);
                    } else if stop {
                        this.interrupt(window, cx);
                    } else {
                        this.send(window, cx);
                    }
                }));
            area = area.child(
                column()
                    .drag_over::<ExternalPaths>(|el, _, _, _| el.opacity(0.75))
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                        cx.stop_propagation();
                        this.stage_images(
                            paths
                                .paths()
                                .iter()
                                .cloned()
                                .map(PastedFile::Path)
                                .collect(),
                            window,
                            cx,
                        );
                    }))
                    .capture_action(cx.listener(|this, _: &Paste, window, cx| {
                        if let Some(Pasted::Files(files)) =
                            cx.read_from_clipboard().map(|item| pasted(&item))
                        {
                            cx.stop_propagation();
                            this.stage_images(files, window, cx);
                        }
                    }))
                    // The whole box is the text field, not only its lines.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.focus_draft(window, cx);
                            window.prevent_default();
                        }),
                    )
                    .debug_selector(|| "agent-composer".into())
                    .rounded(chrome_rems(18.))
                    .px_3()
                    .map(|composer| match flat {
                        true => composer.py_1(),
                        false => composer.py_2(),
                    })
                    .gap_1()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted.opacity(0.58))
                    .when(!photos.is_empty(), |composer| {
                        let mut strip = row().gap_2().flex_wrap();
                        for (number, photo) in &photos {
                            let key = photo.preview.key.clone();
                            let source = picture::Source::Draft(key.clone());
                            let shown = picture::Shown::new(photo.preview.clone(), source);
                            // Every picture gets a tile of the same height. A wide or
                            // tall one shows its middle, a click all of it.
                            let shape = photo.preview.width as f32 / photo.preview.height as f32;
                            let width = (TILE * shape).clamp(TILE, TILE * 2.);
                            strip = strip.child(
                                div()
                                    .relative()
                                    .flex_none()
                                    .w(chrome_rems(width))
                                    .child(
                                        div()
                                            .id(SharedString::from(key.clone()))
                                            .debug_selector(|| "agent-draft-image".into())
                                            .w_full()
                                            .h(chrome_rems(TILE))
                                            .rounded(chrome_rems(8.))
                                            .overflow_hidden()
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .bg(cx.theme().background)
                                            .cursor_pointer()
                                            .hover(|d| d.border_color(cx.theme().info))
                                            .child(
                                                gpui_kit::img(photo.preview.image.clone())
                                                    .size_full()
                                                    .rounded(chrome_rems(7.))
                                                    .object_fit(gpui_kit::ObjectFit::Cover),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_picture(shown.clone(), window, cx)
                                            })),
                                    )
                                    .child(
                                        caption(cx).text_center().child(format!("Image #{number}")),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            // Not a click on the picture below.
                                            .occlude()
                                            .top(chrome_rems(3.))
                                            .right(chrome_rems(3.))
                                            .rounded_full()
                                            .bg(cx.theme().background.opacity(0.88))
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
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.remove_image(&key, window, cx);
                                                        this.focus_draft(window, cx);
                                                    },
                                                )),
                                            ),
                                    ),
                            );
                        }
                        composer.child(strip)
                    })
                    .map(|composer| match flat {
                        true => composer.child(row().gap_2().child(field).child(send)),
                        false => composer.child(field).child(
                            row()
                                .gap_2()
                                .when(empty && photos.is_empty(), |r| {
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
                                        .disabled(
                                            self.media.busy() || photos.len() >= media::MAX_COUNT,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.pick_images(window, cx)
                                            }),
                                        ),
                                    )
                                })
                                .child({
                                    let label = caption(cx).min_w_0().truncate().child(label);
                                    if self.checks() {
                                        let label = label.debug_selector(|| "agent-check".into());
                                        let what = label.into_any_element();
                                        let id = "agent-check";
                                        crate::workspace::working::Later { id, what }
                                            .into_any_element()
                                    } else {
                                        label.into_any_element()
                                    }
                                })
                                .child(div().flex_1())
                                .children(
                                    dictated.map(|dictated| self.dictation_status(dictated, cx)),
                                )
                                .when(dictated.is_none(), |row| {
                                    row.child(
                                        icon_button(
                                            "agent-peek",
                                            IconName::Terminal,
                                            if self.live.pinned || self.inspecting() {
                                                "Hide the terminal below"
                                            } else {
                                                "Show the terminal here"
                                            },
                                        )
                                        .xsmall()
                                        .text_color(muted)
                                        .selected(self.live.pinned || self.inspecting())
                                        .debug_selector(|| "agent-peek".into())
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.toggle_peek();
                                                this.focus_draft(window, cx);
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(self.settings_button(s, cx))
                                })
                                .when(!crate::device::remote_only(cx), |row| {
                                    row.child(self.dictation_button(cx))
                                })
                                .child(send),
                        ),
                    }),
            );
        }
        centered(area)
    }
}

/// Whether a session goes on without its terminal, and what that means. None
/// if nothing shows it.
fn lifetime(s: &Session) -> Option<(bool, &'static str)> {
    if worker::is_subagent(s) {
        return None;
    }
    let kind = s.ext.get("kind").and_then(|v| v.as_str());
    match (s.backend.as_str(), kind) {
        ("claude", Some("background")) => Some((
            true,
            "Runs in the background service of the agent. It goes on when you close this tab or \
             quit Splitty, and you can open it again from its session list.",
        )),
        ("claude", Some("interactive")) => Some((
            false,
            "Runs in this terminal and ends with it. /background lets it go on without.",
        )),
        // The service answers for the threads that it runs itself.
        ("codex", _)
            if s.state.source == Some(StateSource::Direct) && s.state.stale != Some(true) =>
        {
            Some((
                true,
                "Runs in the service of Codex. A reply in progress is finished when you close \
                 this tab or quit Splitty, and you can resume the thread.",
            ))
        }
        ("agy", _) => Some((false, "Runs in this terminal and ends with it.")),
        _ => None,
    }
}

/// Only a session that outlives its tab is worth a word in the bar.
fn lifetime_badge(tip: &'static str, cx: &App) -> Stateful<Div> {
    caption(cx)
        .id("agent-lifetime")
        .debug_selector(|| "agent-keeps-running".into())
        .px_1p5()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .child("Keeps running")
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
        })
}

// Shared geometry keeps the switch in place across both surfaces.
/// `session` comes with whether it was found in this terminal. A `compact` bar
/// shortens what does not fit beside its buttons.
pub(super) fn agent_header(
    backend: Option<&str>,
    state: Option<(String, Hsla)>,
    session: Option<(&Session, bool)>,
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
                .debug_selector(|| "agent-host".into())
                // The drawer names it as well, so it gives way first.
                .when(compact, |host| host.flex_shrink(10_000.).truncate())
                .child(format!("SSH · {}", hosts::display(host))),
        );
    }
    let title = backend.map_or("Agent", backend_name);
    // A history that the user picked can belong to another terminal.
    let life = session.and_then(|(s, own)| Some((lifetime(s)?, own)));
    let goes_on = life.and_then(|((outlives, tip), _)| outlives.then_some(tip));
    let ends = life.and_then(|((outlives, tip), own)| (own && !outlives).then_some(tip));
    head.when(!compact, |h| {
        let color = backend.map_or(cx.theme().muted_foreground, |b| agent_color(b, cx));
        h.child(
            Icon::new(IconName::Sparkles)
                .size(chrome_rems(16.))
                .text_color(color),
        )
    })
    .when(launch.is_some_and(|l| l.expert), |head| {
        head.child(
            caption(cx)
                .text_color(cx.theme().danger)
                .when(compact, |launch| launch.truncate())
                .child("YOLO launch"),
        )
    })
    .child(
        div()
            .debug_selector(|| "agent-title".into())
            .when(compact, |title| title.truncate())
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(title),
    )
    .children(state.map(|(label, color)| {
        // The dot is enough for what needs nobody.
        let calm = color == cx.theme().info || color == cx.theme().success;
        let text = if calm {
            cx.theme().muted_foreground
        } else {
            color
        };
        row()
            .id("agent-state")
            .when(cfg!(all(test, feature = "ui-test-support")), |state| {
                let label = label.clone();
                state.debug_selector(move || format!("agent-state-{label}"))
            })
            .when_some(ends, |state, tip| {
                state.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                })
            })
            .gap_1p5()
            .child(
                div()
                    .flex_none()
                    .rounded_full()
                    .size(chrome_rems(6.))
                    .bg(color),
            )
            .child(
                caption(cx)
                    .text_color(text)
                    .when(compact, |label| label.truncate())
                    .child(label),
            )
    }))
    .children(goes_on.map(|tip| lifetime_badge(tip, cx).when(compact, |badge| badge.truncate())))
    .child(
        // Whatever is left, so that a long name takes no word from a button.
        caption(cx)
            .flex_grow(1.)
            .flex_basis(px(0.))
            .truncate()
            .child(
                session
                    // The tab has the name of what its terminal shows.
                    .filter(|(_, own)| !own && !compact)
                    .and_then(|(s, _)| session_name(s))
                    .unwrap_or_default()
                    .to_owned(),
            ),
    )
}

pub(super) fn status_color(s: &Session, cx: &App) -> Hsla {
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

fn picture_size(width: u32, height: u32, multiple: bool) -> (f32, f32) {
    let (max_w, max_h) = if multiple { (148., 92.) } else { (340., 145.) };
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let scale = (max_w / w).min(max_h / h).min(1.);
    // A panorama or a very narrow screenshot would shrink to a line. It gets
    // more room and shows its middle, a click all of it.
    ((w * scale).max(56.), (h * scale).max(56.))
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

type Content = fn(&Panel, &Session, &mut Context<Panel>) -> Option<AnyElement>;

/// The height of a picture that waits in the composer.
const TILE: f32 = 64.;

/// A part of the panel with a view of its own. The history keeps its pixels
/// while the caret blinks, a key is typed or the sign of a working agent
/// turns: laying out a long one for each of them is slow. Any other change of
/// the panel redraws all parts.
pub(super) struct Part {
    panel: WeakEntity<Panel>,
    content: Content,
    _watch: Subscription,
}

impl Part {
    fn new(panel: &Entity<Panel>, content: Content, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            panel: panel.downgrade(),
            content,
            _watch: cx.observe(panel, |_, _, cx| cx.notify()),
        })
    }

    pub(super) fn history(panel: &Entity<Panel>, cx: &mut App) -> Entity<Self> {
        Self::new(panel, |panel, s, cx| Some(panel.history(s, cx)), cx)
    }

    /// The history can be scrolled. What the agent does stays in sight.
    pub(super) fn turn(panel: &Entity<Panel>, cx: &mut App) -> Entity<Self> {
        let content: Content = |panel, s, cx| {
            let line = panel.turn_indication(s, cx)?;
            Some(centered(line.pt_2()).into_any_element())
        };
        Self::new(panel, content, cx)
    }
}

/// How long a pane keeps its width before it counts as settled.
const SETTLED: Duration = Duration::from_millis(150);

impl Panel {
    /// Whether the next frames follow at once and each lays out the history:
    /// something is dragged, the window moves, the pane changes its width
    /// or the reader follows the end of a growing answer.
    fn moves(&self, cx: &App) -> bool {
        let now = cx.background_executor().now();
        let recent = |at| now.duration_since(at) < SETTLED;
        cx.has_active_drag()
            || self.width.get().1.is_some_and(recent)
            || (self.last_text_change.is_some_and(recent) && at_chat_end(&self.scroll))
            || self.owner.upgrade().is_some_and(|owner| {
                let workspace = owner.read(cx);
                workspace.resizes_panes() || workspace.last_bounds_change.is_some_and(recent)
            })
    }

    /// Lay out what the frames have left out, once nothing moves any more, and
    /// put what is read exactly where it was.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        if self.settles.is_some() {
            return;
        }
        self.settles = Some(cx.spawn(async move |panel, cx| loop {
            cx.background_executor().timer(SETTLED).await;
            let goes_on = panel.update(cx, |panel, cx| {
                let moves = panel.moves(cx);
                if !moves {
                    panel.settles = None;
                    panel.rests.set(true);
                    cx.notify();
                }
                moves
            });
            if !goes_on.unwrap_or(false) {
                break;
            }
        }));
    }
}

impl Render for Part {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.content;
        let shown = self.panel.update(cx, |panel, cx| {
            let session = panel.session()?.into_owned();
            let content = content(panel, &session, cx);
            if panel.partial.get() {
                panel.catch_up(cx);
            }
            content
        });
        column().size_full().children(shown.ok().flatten())
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_focus(window, cx);
        let session = self.session().filter(|_| !self.checking());
        let session = session.map(|s| s.into_owned());
        let session = session.as_ref();
        let owner = cx.entity().downgrade();
        let compact = self.compact;
        // Beside a phone's keyboard in landscape only the composer and a line or
        // two of the conversation have room.
        let cramped = crate::device::cramped(window);
        if self.cramped != cramped {
            self.cramped = cramped;
            let (least, most) = if cramped { CRAMPED_ROWS } else { DRAFT_ROWS };
            let draft = self.draft.clone();
            draft.update(cx, |draft, cx| draft.set_auto_grow(least, most, cx));
        }
        let scroll = self.scroll.clone();
        let was_at_end = at_chat_end(&scroll);
        let room = self.room.clone();
        let width = self.width.clone();
        let viewport = scroll.bounds().size;
        let following = was_at_end && session.is_some() && !self.prompts && !self.searching;
        let covered = (!self.shows_terminal()).then(|| self.live.terminal.clone());
        let mut root = column()
            .on_children_prepainted(move |children, window, cx| {
                let (Some(header), Some(view)) = (children.first(), children.get(1)) else {
                    return;
                };
                let height = view.size.height - header.size.height;
                let resized = room.replace(height) != height;
                // It learns a new height with the next frame.
                if let Some(terminal) = covered.as_ref().filter(|_| !resized) {
                    let mut pane = *view;
                    pane.origin.y += header.size.height;
                    pane.size.height = height;
                    terminal.update(cx, |terminal, cx| terminal.cover(pane, window, cx));
                }
                let (before, _) = width.get();
                if before != view.size.width {
                    let now = cx.background_executor().now();
                    let is_new = before == Pixels::ZERO;
                    width.set((view.size.width, (!is_new).then_some(now)));
                    let owner = owner.clone();
                    cx.defer(move |cx| {
                        let _ = owner.update(cx, |panel, cx| panel.catch_up(cx));
                    });
                }
                let narrow = narrow(header.size.width, window);
                // Jumps, content changes and resizes clamp the scroll position
                // during layout, after the Latest button has been rendered.
                let at_end = at_chat_end(&scroll);
                let follow_resize = following && viewport != scroll.bounds().size && !at_end;
                if narrow != compact || was_at_end != at_end || resized {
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
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                this.press = Some(text::Press::new(
                    event.position,
                    this.scroll.offset(),
                    this.frame.clone(),
                ));
                // A tap on the history leaves the software keyboard with the
                // message.
                if window.last_input_was_touch()
                    && this.scroll.bounds().contains(&event.position)
                    && this.draft.read(cx).focus_handle(cx).is_focused(window)
                {
                    window.prevent_default();
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, _| {
                if let Some(press) = &mut this.press {
                    press.moved(event);
                }
            }))
            .size_full()
            .min_h_0()
            .text_sm()
            .text_color(cx.theme().foreground)
            .bg(cx.theme().background)
            .child(match cramped {
                true => div().w_full().into_any_element(),
                false => self.header(session, cx).into_any_element(),
            })
            .child(div().absolute().inset_0());
        let stage = self.stage();
        let awaits = self.awaits();
        // In the middle of the pane, with or without a composer.
        root = root.children(awaits.clone().map(|reason| {
            div()
                .debug_selector(move || match stage {
                    Stage::Starting => "agent-starting".into(),
                    _ => "agent-waits".into(),
                })
                .absolute()
                .inset_0()
                .child(crate::workspace::working::Wait(reason))
        }));
        if stage == Stage::Starting {
            // What is written already waits where it will stand later.
            let waits = session.map(|s| self.under_way_here(s, cx));
            return root
                .child(
                    column()
                        .id("agent-first")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .py_5()
                        .gap_5()
                        .children(waits.into_iter().flatten()),
                )
                .children(session.map(|s| self.footer(s, cramped, cx)));
        }
        if session.is_some() && (self.searching || self.prompts) {
            let mut strip = row().gap_2().py_2();
            if !self.prompts {
                strip = strip
                    .child(
                        Icon::new(IconName::Search)
                            .size(chrome_rems(15.))
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(div().flex_1().min_w_0().child(Input::new(&self.search)));
                let n = self.hits(cx).len();
                let count = if n > 10000 {
                    "Too many matches".to_owned()
                } else {
                    format!(
                        "{} / {n}",
                        if n > 0 {
                            self.search_at.get() % n + 1
                        } else {
                            0
                        }
                    )
                };
                strip = strip.child(count);
                for (id, icon, label, back) in [
                    ("prev-match", IconName::ChevronUp, "Previous match", true),
                    ("next-match", IconName::ChevronDown, "Next match", false),
                ] {
                    strip = strip.child(icon_button(id, icon, label).disabled(n == 0).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.move_hit(back, cx);
                            cx.notify()
                        }),
                    ));
                }
            } else {
                strip = strip.child(div().flex_1().child("Recent prompts"));
            }
            root = root.child(centered(
                strip.child(
                    Button::new("close-filter")
                        .small()
                        .ghost()
                        .label("Back to chat")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.back_to_chat(None, window, cx)),
                        ),
                ),
            ));
        }
        let Some(s) = session else {
            if awaits.is_some() {
                return root;
            }
            if self.ends() {
                return root.child(self.terminal(None, cx));
            }
            let owner = self.owner.clone();
            let route = self.route.clone();
            let unread = self.problem.clone().filter(|_| self.deaf().is_some());
            let reason = unread.unwrap_or("No agent is running in this terminal.".into());
            return root.child(centered(
                column()
                    .py_4()
                    .gap_2()
                    .items_start()
                    .child(caption(cx).child(reason))
                    .children(self.helper_retry())
                    .child(
                        Button::new("open-terminal")
                            .small()
                            .icon(Icon::new(IconName::Terminal))
                            .label("Open terminal")
                            .on_click(move |_, window, cx| {
                                let _ = owner
                                    .update(cx, |owner, cx| owner.switch_agent(&route, window, cx));
                            }),
                    ),
            ));
        };
        let height = self.dialog_height(cx);
        if stage == Stage::Chat || height.is_some() || self.reading_instead() {
            let fill = StyleRefinement::default().flex_1().min_h_0().w_full();
            root = root.child(self.reading.clone().cached(fill));
            if stage == Stage::Chat && !self.prompts && !self.searching {
                root = root.child(div().flex_none().w_full().child(self.turn.clone()));
                if let Some(offer) = self.live.questions.filter(|_| {
                    self.is_live()
                        && !self.checks()
                        && !worker::is_subagent(s)
                        && self.cli() == Some("codex")
                }) {
                    let process = self.frame.process.clone();
                    let address = self.frame.address().cloned();
                    let label = match (self.live.opening.is_some(), offer.0) {
                        (true, _) => "Opening question…".to_owned(),
                        (false, 1) => "Open question".to_owned(),
                        (false, n) => format!("Open {n} questions"),
                    };
                    let mut bar = row().py_1().child(
                        icon_button(
                            "agent-open-question",
                            IconName::MessageSquare,
                            "Show the queued question in Codex · Shift+←",
                        )
                        .debug_selector(|| "agent-open-question".into())
                        .label(label)
                        .text_color(cx.theme().warning)
                        .disabled(self.busy() || self.is_silent(cx))
                        .on_click(cx.listener(
                            move |panel, _, window, cx| {
                                if panel.frame.process == process
                                    && panel.frame.address() == address.as_ref()
                                {
                                    panel.open_question(offer, window, cx);
                                }
                            },
                        )),
                    );
                    if matches!(self.live.opening, Some(None)) {
                        bar = bar.child(
                            Button::new("stop-waiting")
                                .debug_selector(|| "agent-stop-waiting".into())
                                .small()
                                .ghost()
                                .label("Stop waiting")
                                .tooltip("Resume sending without pressing a key in Codex")
                                .on_click(cx.listener(|panel, _, window, cx| {
                                    if matches!(panel.live.opening, Some(None)) {
                                        panel.live.opening = None;
                                        panel.focus_draft(window, cx);
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    root = root.child(centered(bar));
                }
            }
        }
        if let Some(problem) = self.problem.as_deref().or(self.frame.problem.as_deref()) {
            root = root.child(centered(
                row()
                    .py_1()
                    .gap_2()
                    .flex_wrap()
                    .text_color(cx.theme().warning)
                    .child(div().min_w_0().child(problem.to_owned()))
                    .when(stage == Stage::Chat && self.inspecting(), |row| {
                        row.child(
                            Button::new("agent-hide-inspection")
                                .debug_selector(|| "agent-hide-inspection".into())
                                .xsmall()
                                .label("Hide terminal")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_peek();
                                    this.focus_draft(window, cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .children(self.helper_retry()),
            ));
        }
        if stage != Stage::Chat {
            root = root.child(self.call(cx));
        }
        if self.shows_terminal() {
            root = root.child(self.terminal(height, cx));
        }
        if worker::is_subagent(s) {
            return root
                .child(self.subagent_bar(s, cx))
                .children(self.picture_viewer(window, cx));
        }
        // A dialog can open in the middle of a sentence. The words stay in
        // sight and keep the keyboard, so that none of them answers it. This
        // includes the first letter after the last word was deleted.
        let draft = self.draft.read(cx);
        let writing = stage == Stage::Chat
            || self.reading_instead()
            || draft.focus_handle(cx).is_focused(window)
            || !draft.value().is_empty()
            || !self.draft_images().is_empty();
        root.when(writing, |root| root.child(self.footer(s, cramped, cx)))
            .children(self.picture_viewer(window, cx))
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
    fn a_lifetime_needs_evidence() {
        use super::{lifetime, Session, StateSource, Status};
        use agentctl_protocol::SessionState;
        let session = |cli| {
            let address = Address::new(cli, "one").unwrap();
            Session::new(address, SessionState::new(Status::Idle))
        };
        let label = |s: &Session| lifetime(s).map(|(outlives, _)| outlives);
        let mut claude = session("claude");
        assert_eq!(label(&claude), None);
        for (kind, shown) in [
            ("background", Some(true)),
            ("interactive", Some(false)),
            ("later", None),
        ] {
            claude.ext.insert("kind".into(), kind.into());
            assert_eq!(label(&claude), shown);
        }
        // Only the service itself knows which threads it runs.
        let mut codex = session("codex");
        assert_eq!(label(&codex), None);
        codex.state.source = Some(StateSource::Direct);
        assert_eq!(label(&codex), Some(true));
        codex.state.stale = Some(true);
        assert_eq!(label(&codex), None);
        assert_eq!(label(&session("opencode")), None);
    }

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
        let (w, h) = picture_size(720, 480, true);
        assert!(w * 2. + 8. <= 320. && h <= 92.);
        assert!(h < picture_size(720, 480, false).1);
        for (w, h) in [(1, 480), (720, 1), (12, 12)] {
            let (width, height) = picture_size(w, h, true);
            assert!((44.0..=148.).contains(&width));
            assert!((40.0..=92.).contains(&height));
        }
    }

    #[test]
    fn native_paste_markers_and_agent_activity_are_scoped() {
        use super::{claude_pastes, without_markers, working, Session, Status};
        let original =
            "Intro\n<pasted_content id=\"a1b2\">\nPasted\n</pasted_content id=\"a1b2\">\nEnd";
        assert_eq!(claude_pastes(original), "Intro\nPasted\nEnd");
        assert_eq!(
            claude_pastes(original.strip_suffix("\nEnd").unwrap()),
            "Intro\nPasted"
        );
        let incomplete = original.replace("</pasted_content", "</example");
        assert_eq!(claude_pastes(&incomplete), incomplete);
        assert_eq!(without_markers("[Image #1] Look", 0), "[Image #1] Look");
        assert_eq!(without_markers("[Image #7] [Image #8] Look", 2), "Look");
        assert_eq!(without_markers("[Image #x] Look", 1), "[Image #x] Look");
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
    fn messages_of_other_agents_are_not_prompts() {
        use super::{prompt, prompt_steps};
        let address = Address::new("claude", "session").unwrap();
        let mut own = Entry::new(
            "own",
            address,
            Author::new(AuthorKind::Unknown, false),
            "hello",
        );
        own.role = Some(ConversationRole::User);
        let mut peer = own.clone();
        peer.id = "peer".into();
        peer.envelope = Some(agentctl_protocol::Envelope::new("attempt", "external"));
        assert!(prompt(&own) && !prompt(&peer));
        let frame = Frame {
            entries: vec![own, peer],
            ..Default::default()
        };
        assert_eq!(prompt_steps(frame.entries.iter(), None).count, 1);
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

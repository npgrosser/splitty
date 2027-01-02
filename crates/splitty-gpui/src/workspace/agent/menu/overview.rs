//! A short queue of requests and unseen outcomes, with the full switcher one key away.
use super::*;
use splitty_client_core::workspace::BlockedKind;

#[derive(Default)]
pub(super) struct Overview {
    all: bool,
    selected: Option<Jump>,
    scroll: ScrollHandle,
}

/// Never retarget an action by position, pane title or conversation alone.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Jump {
    pub source: SourceToken,
    pub tab: Tab,
    process: Option<worker::Identity>,
    address: Option<Address>,
}

impl Jump {
    pub fn matches(&self, source: SourceToken, row: &Row) -> bool {
        self.source == source
            && self.tab == row.tab
            && self.process == row.process
            && self.address.as_ref() == row.session.as_ref().map(|s| &s.address)
    }
}

struct Item<'a> {
    pane: PaneKey,
    source: SourceToken,
    row: &'a Row,
    screen: String,
    title: String,
    activity: Activity,
    report: Option<&'a ProgramStatus>,
    connected: bool,
}

impl Item<'_> {
    fn jump(&self) -> Jump {
        Jump {
            source: self.source,
            tab: self.row.tab.clone(),
            process: self.row.process.clone(),
            address: self.row.session.as_ref().map(|s| s.address.clone()),
        }
    }

    /// Avoid substituting the last chat message for an actual request.
    fn message(&self) -> Option<&str> {
        if let Some(report) = self.report {
            return report.message().filter(|s| !s.trim().is_empty());
        }
        let session = self.row.session.as_ref()?;
        if !matches!(self.activity, Activity::Request(_) | Activity::Failed) {
            return None;
        }
        let text = session.state.detail.as_deref()?.trim();
        (!matches!(text, "" | "permission prompt" | "input needed")).then_some(text)
    }

    fn priority(&self) -> u8 {
        if !self.connected {
            return 5;
        }
        match self.activity {
            Activity::Request(_) => 0,
            Activity::Failed => 1,
            Activity::Done => 2,
            Activity::Working => 3,
            Activity::Quiet => 4,
        }
    }

    fn appearance(&self, cx: &App) -> (IconName, Hsla, &'static str) {
        use IconName::{
            Circle, CircleCheck, CircleDashed, Clock, KeyRound, MessageCircleQuestionMark,
            MessageSquare, ShieldCheck, TriangleAlert,
        };
        let theme = cx.theme();
        if !self.connected {
            return (Clock, theme.muted_foreground, "Reconnecting");
        }
        match self.activity {
            Activity::Request(kind) => match kind {
                Some(BlockedKind::Question) => {
                    (MessageCircleQuestionMark, theme.warning, "Question")
                }
                Some(BlockedKind::Permission) => (ShieldCheck, theme.warning, "Approval"),
                Some(BlockedKind::Auth) => (KeyRound, theme.warning, "Sign in"),
                None => (MessageSquare, theme.warning, "Needs you"),
            },
            Activity::Failed => (TriangleAlert, theme.danger, "Failed"),
            Activity::Done => (CircleCheck, theme.success, "Finished"),
            Activity::Working => (CircleDashed, theme.info, "Working"),
            Activity::Quiet => {
                let state = match self.row.session.as_ref() {
                    _ if self
                        .report
                        .is_some_and(|r| r.state() == ProgramState::Error) =>
                    {
                        "Failed"
                    }
                    _ if self.report.is_some() => "Ready",
                    Some(s) if s.state.stale == Some(true) => "Out of date",
                    Some(s) if s.state.status == Status::Failed => "Failed",
                    Some(s) if s.state.status == Status::Idle => "Ready",
                    Some(s) if s.state.status == Status::Offline => "Ended",
                    _ if self.row.shown == Some(Shown::List) => "Sessions",
                    _ => "Open",
                };
                (Circle, theme.muted_foreground, state)
            }
        }
    }
}

impl Workspace {
    fn overview_items(&self, cx: &App) -> Vec<Item<'_>> {
        let mut items = self
            .panes
            .values()
            .filter_map(|view| {
                let known = self.agents.known.get(&view.agent_route)?;
                let row = &known.row;
                let source = view.route.source_token();
                if self.is_told_away(source.source_id()) {
                    return None;
                }
                let origin = self.model_for_source(source.source_id())?;
                let (_, _, screen, title) = self.agent_location(origin, &view.route)?;
                let connected = self
                    .agent_tab(view, cx)
                    .is_some_and(|(_, tab)| tab == row.tab)
                    && self.agent_row(view).is_some_and(|live| {
                        live.tab == row.tab
                            && live.process == row.process
                            && live.session.as_ref().map(|s| &s.address)
                                == row.session.as_ref().map(|s| &s.address)
                    });
                let report = origin.session_program_status(view.route.session_id());
                let activity = self.agent_activity(view, known);
                Some(Item {
                    pane: view.route.pane_key(),
                    source,
                    row,
                    screen,
                    title,
                    activity,
                    report,
                    connected,
                })
            })
            .collect::<Vec<_>>();
        items.sort_by(|a, b| {
            a.priority()
                .cmp(&b.priority())
                .then_with(|| a.screen.cmp(&b.screen))
                .then_with(|| a.title.cmp(&b.title))
                .then_with(|| a.row.tab.route.cmp(&b.row.tab.route))
        });
        items
    }

    /// The agents in the inbox, in its order, each with the reason that it shows.
    pub(in crate::workspace) fn agent_inbox(&self, cx: &App) -> Vec<(PaneKey, String)> {
        let items = self.overview_items(cx).into_iter();
        items
            .filter(|item| item.activity.in_inbox())
            .map(|item| {
                let (_, _, reason) = item.appearance(cx);
                (item.pane, reason.to_lowercase())
            })
            .collect()
    }

    /// Keep a deliberate selection tied to its agent through live reordering.
    fn overview_selection(&self, items: &[Item<'_>]) -> Option<usize> {
        let selected = self.agents.overview.selected.as_ref();
        items.iter().position(|item| {
            item.connected && selected.is_none_or(|jump| jump.matches(item.source, item.row))
        })
    }

    pub(super) fn show_all_agents(&mut self, all: bool, cx: &mut Context<Self>) {
        let selected = self
            .overview_items(cx)
            .iter()
            .find(|i| i.connected && (all || i.activity.in_inbox()))
            .map(Item::jump);
        self.agents.overview = Overview {
            all,
            selected,
            ..Default::default()
        };
        cx.notify();
    }

    pub(in crate::workspace) fn agent_overview_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let shift = key.modifiers.shift;
        if key.modifiers
            != (Modifiers {
                shift,
                ..Default::default()
            })
        {
            return false;
        }
        let name = key.key.as_str();
        let all = self.agents.overview.all;
        match name {
            "tab" | "left" | "right" => {
                self.show_all_agents(if name == "tab" { !all } else { name == "right" }, cx);
                return true;
            }
            "enter" | "return" if event.is_held => return true,
            "enter" | "return" | "up" | "down" => {}
            _ => return false,
        }
        let mut items = self.overview_items(cx);
        items.retain(|i| all || i.activity.in_inbox());
        let selected = self.overview_selection(&items);
        if matches!(name, "enter" | "return") {
            if let Some(ix) = selected {
                let target = items[ix].jump();
                self.jump_agent(&target, shift, window, cx);
            }
            return true;
        }
        let next = (1..=items.len())
            .map(|step| {
                let len = items.len();
                if name == "down" {
                    (selected.unwrap_or(len - 1) + step) % len
                } else {
                    (selected.unwrap_or(0) + len - step) % len
                }
            })
            .find(|&ix| items[ix].connected);
        if let Some(ix) = next {
            self.agents.overview.selected = Some(items[ix].jump());
            self.agents.overview.scroll.scroll_to_item(ix);
            cx.notify();
        }
        true
    }

    fn overview_row(
        &self,
        item: &Item<'_>,
        selected: bool,
        multiple_screens: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let (icon, color, reason) = item.appearance(cx);
        let muted = cx.theme().muted_foreground;
        let row = item.row;
        let agent = chat::backend_name(&row.backend);
        let linked = row.session.is_some();
        let target = item.jump();
        let open = if linked { "Open chat" } else { "Open terminal" };
        let title = &item.title;
        let context = format!("{} · {agent}", item.screen);
        let mut tip = format!("{title}\n{context} · {reason}");
        let message = item.message();
        if let Some(text) = message.or(row.preview.as_deref()) {
            tip.push('\n');
            tip.push_str(&hosts::display(excerpt(text, 160)));
        }
        let detail = item.activity.in_inbox() && !self.agents.overview.all;
        let heading = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title.clone()),
            )
            .when(multiple_screens, |line| {
                line.child(
                    div()
                        .max_w(relative(0.28))
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(item.screen.clone()),
                )
            })
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(if item.activity.in_inbox() {
                        color
                    } else {
                        muted
                    })
                    .child(reason),
            );
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(heading)
            .when(detail, |b| {
                let summary = message
                    .map(|s| hosts::display(excerpt(s, 160)))
                    .unwrap_or_else(|| {
                        if multiple_screens {
                            agent.to_owned()
                        } else {
                            context.clone()
                        }
                    });
                b.child(
                    div()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(muted)
                        .child(summary),
                )
            });
        let primary = Button::new(SharedString::from(format!("agents-row-{}", row.tab.route)))
            .debug_selector(|| "agents-jump".into())
            .ghost()
            .small()
            .flex_1()
            .min_w_0()
            .px_2()
            .h(chrome_rems(if detail { 48. } else { 32. }))
            .tab_stop(false)
            .disabled(!item.connected)
            .selected(selected)
            .accessibility_label(format!("{open} · {title} · {context} · {reason}"))
            .tooltip(tip)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Icon::new(icon).size_4().text_color(color))
                    .child(body),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.jump_agent(&target, false, window, cx);
            }));
        let terminal = item.jump();
        div()
            .flex_none()
            .flex()
            .items_center()
            .min_w_0()
            .gap_1()
            .when(selected, |d| d.debug_selector(|| "agents-selected".into()))
            .child(primary)
            .when(linked, |d| {
                d.child(
                    Button::new(SharedString::from(format!(
                        "agents-terminal-{}",
                        row.tab.route
                    )))
                    .ghost()
                    .small()
                    .tab_stop(false)
                    .disabled(!item.connected)
                    .icon(Icon::new(IconName::Terminal))
                    .accessibility_label(format!("Open terminal · {title}"))
                    .tooltip("Open terminal (Shift+Enter)")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.jump_agent(&terminal, true, window, cx);
                    })),
                )
            })
    }

    pub(super) fn agent_overview(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let all = self.agents.overview.all;
        let mut items = self.overview_items(cx);
        let total = items.len();
        let inbox = items.iter().filter(|i| i.activity.in_inbox()).count();
        let working = items
            .iter()
            .filter(|i| i.connected && i.activity == Activity::Working)
            .count();
        let failed = self.agents.sources.values().any(|s| s.index.failed);
        let loading = self
            .agents
            .sources
            .values()
            .any(|s| !s.index.ready && !s.index.failed);
        let muted = cx.theme().muted_foreground;
        let filter = |id: &'static str, label: String, show_all: bool| {
            Button::new(id)
                .ghost()
                .small()
                .tab_stop(false)
                .selected(show_all == all)
                .debug_selector(move || id.to_owned())
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.show_all_agents(show_all, cx);
                }))
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .pb_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(filter("agents-inbox", format!("Inbox  {inbox}"), false))
            .child(filter("agents-all", format!("All  {total}"), true))
            .when(working > 0, |d| {
                d.child(
                    div()
                        .ml_auto()
                        .min_w_0()
                        .truncate()
                        .pr_2()
                        .text_xs()
                        .text_color(muted)
                        .child(format!("{working} working")),
                )
            });
        if !all {
            items.retain(|i| i.activity.in_inbox());
        }
        let selected = self.overview_selection(&items);
        let mut list = div()
            .id("agents-list")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.agents.overview.scroll);
        let multiple_screens = items
            .windows(2)
            .any(|pair| pair[0].screen != pair[1].screen);
        for (ix, item) in items.iter().enumerate() {
            list = list.child(self.overview_row(item, selected == Some(ix), multiple_screens, cx));
        }
        if failed || items.is_empty() {
            let message = if failed {
                "Agent status unavailable"
            } else if loading {
                "Looking for agents…"
            } else if total == 0 {
                "Start an agent in a terminal to see it here."
            } else {
                "You're all caught up"
            };
            list = list.child(
                div()
                    .debug_selector(|| "agents-empty".into())
                    .px_3()
                    .py_4()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .text_color(if failed { cx.theme().warning } else { muted })
                    .child(
                        Icon::new(if failed {
                            IconName::TriangleAlert
                        } else {
                            IconName::Inbox
                        })
                        .size_4(),
                    )
                    .child(message),
            );
        }
        menu_style::panel(&self.appearance)
            .debug_selector(|| "agents-overview".into())
            .w(chrome_rems(368.))
            .max_w(window.viewport_size().width - window.rem_size())
            .max_h((window.viewport_size().height * 0.6).min(window.rem_size() * 26.))
            .gap_1()
            .child(header)
            .child(list)
    }
}

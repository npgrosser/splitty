//! Conversation-scoped activity. OS parentage and the native delegation
//! graph are independent, and neither implies that a turn is still running.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

fn current(s: &Session) -> bool {
    s.state.stale != Some(true)
        && s.state.source != Some(StateSource::Cached)
        && s.state.status != Status::Offline
}

fn children<'a>(s: &'a Session, sessions: &'a [Session]) -> Vec<(&'a Session, &'a Session)> {
    let mut by_parent = BTreeMap::<_, Vec<_>>::new();
    for child in sessions {
        if let Some(parent) = &child.parent {
            if child.backend == s.backend {
                by_parent.entry(parent).or_default().push(child);
            }
        }
    }
    let mut result = Vec::new();
    let mut pending = vec![s];
    let mut seen = BTreeSet::from([&s.address]);
    while let Some(parent) = pending.pop() {
        for child in by_parent.remove(&parent.address).unwrap_or_default() {
            if seen.insert(&child.address) {
                result.push((parent, child));
                pending.push(child);
            }
        }
    }
    result.sort_by_key(|(_, child)| {
        if !current(child) {
            3
        } else if waiting(child) {
            0
        } else if working(child) {
            1
        } else {
            2
        }
    });
    result
}

fn name(s: &Session) -> &str {
    s.agent_name
        .as_deref()
        .or(s.name.as_deref())
        .or(s.agent_role.as_deref())
        .unwrap_or(&s.id)
}

fn settings(s: &Session, info: &worker::SessionContext) -> String {
    let mut fields = Vec::new();
    if let Some(model) = &info.model {
        fields.push(model.clone());
    }
    if let Some(effort) = &info.effort {
        fields.push(format!("Effort {effort}"));
    }
    if let Some(n) = info.input_tokens {
        fields.push(match info.window {
            Some(w) => format!("{n} input · {w} window"),
            None => format!("{n} input"),
        });
    }
    if let Some(mode) = &info.permissions {
        fields.push(if s.backend == "codex" {
            format!("Approval {mode}")
        } else {
            format!("Mode {mode}")
        });
    }
    if let Some(mode) = &info.sandbox {
        fields.push(format!("Sandbox {mode}"));
    }
    fields.join("  ·  ")
}

fn commands(backend: &str) -> &'static [&'static str] {
    match backend {
        "claude" => &["/tasks", "/model", "/effort", "/context", "/permissions"],
        "codex" => &["/ps", "/agents", "/model", "/status", "/permissions"],
        "agy" => &["/agents", "/model", "/effort", "/context", "/permissions"],
        "opencode" => &["/agents", "/models", "/sessions"],
        _ => &[],
    }
}

fn section(label: impl Into<SharedString>, cx: &App) -> Div {
    caption(cx)
        .pt_1()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().foreground)
        .child(label.into())
}

fn process_line(p: &worker::ChildProcess, cx: &App) -> Div {
    let time = OffsetDateTime::from_unix_timestamp(p.started)
        .ok()
        .map(worker::local_time)
        .and_then(|d| {
            d.format(format_description!("[hour]:[minute]:[second]"))
                .ok()
        })
        .unwrap_or_default();
    row()
        .gap_2()
        .flex_wrap()
        .child(
            caption(cx)
                .text_color(cx.theme().foreground)
                .child(format!("{}  ·  PID {}", p.command, p.pid)),
        )
        .child(caption(cx).child(format!(
            "Parent {}  ·  Started {time}  ·  {} MiB  ·  CPU {}s",
            p.parent, p.memory_mib, p.cpu_seconds
        )))
}

fn processes(mut area: Div, tree: &worker::ProcessSnapshot, cx: &App) -> Div {
    for (id, title) in &tree.shells {
        let label = if title.is_empty() {
            format!("Shell {id}")
        } else {
            format!("Shell {id}  ·  {title}")
        };
        area = area.child(section(label, cx));
        for p in tree
            .children
            .iter()
            .filter(|p| p.shell.as_ref() == Some(id))
        {
            area = area.child(process_line(p, cx));
        }
    }
    let mut rest = tree
        .children
        .iter()
        .filter(|p| p.shell.is_none())
        .peekable();
    if rest.peek().is_some() {
        area = area.child(section(
            if tree.shells.is_empty() {
                "Child processes"
            } else {
                "Other child processes"
            },
            cx,
        ));
        for p in rest {
            area = area.child(process_line(p, cx));
        }
    } else if tree.children.is_empty() {
        area = area.child(caption(cx).child("No child processes observed"));
    }
    if tree.truncated {
        area = area.child(caption(cx).child("Showing the first 128 processes"));
    }
    area
}

fn observed_command(t: &Activity) -> bool {
    matches!(
        (t.session.backend(), t.name.as_str()),
        ("codex", "Command") | ("opencode", "bash" | "shell") | ("agy", "run_command" | "bash")
    )
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Turn {
    Active,
    WaitingForWork,
    Background,
    Quiet,
}

fn turn(frame: &Frame, s: &Session) -> Turn {
    if !working(s) {
        return Turn::Quiet;
    }
    if frame.waiting_for_background {
        return Turn::WaitingForWork;
    }
    if frame.foreground_finished
        && (frame
            .processes
            .as_ref()
            .is_some_and(|p| !p.shells.is_empty())
            || children(s, &frame.sessions)
                .iter()
                .any(|(_, child)| current(child) && (working(child) || waiting(child))))
    {
        return Turn::Background;
    }
    Turn::Active
}

pub(super) fn turn_label(frame: &Frame, s: &Session) -> String {
    match turn(frame, s) {
        Turn::Background => "Main reply finished · Background work".into(),
        Turn::WaitingForWork => "Waiting for background work".into(),
        Turn::Active | Turn::Quiet => status(s, None),
    }
}

impl Panel {
    pub(super) fn turn_indication(&self, s: &Session, cx: &App) -> Option<Div> {
        if self.restoring.is_some() {
            return None;
        }
        let line = row().gap_2().items_center();
        let accent = agent_color(&s.backend, cx);
        Some(match turn(&self.frame, s) {
            Turn::Quiet => return None,
            Turn::Active => line
                .debug_selector(|| "agent-working".into())
                .child(
                    gpui_kit::component::spinner::Spinner::new()
                        .icon(Icon::new(IconName::Loader))
                        .with_size(px(14.))
                        .color(accent),
                )
                .child(caption(cx).child(format!("{} · Turn in progress", super::name(s)))),
            Turn::WaitingForWork | Turn::Background => line
                .debug_selector(|| "agent-background".into())
                .child(
                    Icon::new(IconName::Clock)
                        .size(chrome_rems(14.))
                        .text_color(accent),
                )
                .child(caption(cx).child(if self.frame.waiting_for_background {
                    "Waiting for background work"
                } else {
                    "Main reply finished · Background work continues"
                })),
        })
    }

    pub(super) fn activity(&self, s: &Session, cx: &mut Context<Self>) -> Div {
        let agents = children(s, &self.frame.sessions);
        let mut summary = Vec::new();
        let tree =
            self.frame.processes.as_ref().filter(|_| {
                current(s) && self.frame.target.as_ref().is_some_and(|t| t.automatic())
            });
        let native = self
            .frame
            .tools
            .iter()
            .rev()
            .filter(|t| t.session == s.address && observed_command(t))
            .collect::<Vec<_>>();
        let running = native
            .iter()
            .filter(|t| t.status == ActivityStatus::Started)
            .count();
        if let Some(tree) = tree {
            if !tree.shells.is_empty() {
                summary.push(count(tree.shells.len(), "shell", "shells"));
            }
            if !tree.children.is_empty() {
                summary.push(count(tree.children.len(), "process", "processes"));
            }
        }
        if current(s) && running > 0 {
            summary.push(format!("{running} commands in progress"));
        }
        if !agents.is_empty() {
            let busy = agents
                .iter()
                .filter(|(_, a)| current(s) && current(a) && working(a))
                .count();
            let wait = agents
                .iter()
                .filter(|(_, a)| current(s) && current(a) && waiting(a))
                .count();
            summary.push(count(agents.len(), "subagent", "subagents"));
            if busy > 0 {
                summary.push(format!("{busy} working"));
            }
            if wait > 0 {
                summary.push(format!("{wait} waiting"));
            }
        }
        let info = self.frame.context.as_ref().map(|ctx| settings(s, ctx));
        let toggle = Button::new("activity")
            .ghost()
            .xsmall()
            .debug_selector(|| "agent-activity".into())
            .icon(Icon::new(if self.details {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .label("Activity")
            .tooltip("Processes, subagents and session details")
            .on_click(cx.listener(|this, _, _, cx| {
                this.settings.open = false;
                this.details = !this.details;
                let _ = this.requests.try_send(Request::Details(this.details));
                cx.notify();
            }));
        let summary = summary.join("  ·  ");
        let room_for_settings = !self.compact || summary.is_empty();
        let mut bar = row().gap_2().child(toggle);
        if !summary.is_empty() {
            bar = bar.child(
                caption(cx)
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().foreground)
                    .child(summary),
            );
        }
        if let Some(text) = info.as_ref().filter(|_| room_for_settings && !self.details) {
            bar = bar.child(div().flex_1()).child(
                caption(cx)
                    .min_w_0()
                    .truncate()
                    .child(format!("Last · {text}")),
            );
        }
        if !self.details {
            return bar;
        }
        let mut body = column().gap_1().px_2().pb_2();
        if !current(s) {
            body = body.child(
                caption(cx)
                    .text_color(cx.theme().warning)
                    .child("Live activity unavailable · last observations only"),
            );
        }
        for (index, (parent, child)) in agents.iter().take(100).enumerate() {
            if index == 0 {
                body = body.child(section("Subagents", cx));
            }
            let mut label = excerpt(name(child), 90).to_owned();
            if let Some(role) = child.agent_role.as_deref().filter(|v| *v != name(child)) {
                label.push_str(&format!(" · {}", excerpt(role, 40)));
            }
            if let Some(model) = child.ext.get("model").and_then(|v| v.as_str()) {
                label.push_str(&format!(" · {}", excerpt(model, 50)));
            }
            if parent.address != s.address {
                label.push_str(&format!(" · via {}", excerpt(name(parent), 45)));
            }
            let state = if !current(s) || child.state.stale == Some(true) {
                "Last known · stale".to_string()
            } else if child.state.status == Status::Unknown {
                "Activity unknown".to_string()
            } else {
                status(child, None)
            };
            body = body.child(
                row()
                    .gap_2()
                    .child(
                        Icon::new(IconName::GitFork)
                            .size(chrome_rems(14.))
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(div().text_sm().flex_1().min_w_0().child(label))
                    .child(caption(cx).child(state)),
            );
        }
        if agents.len() > 100 {
            body = body.child(caption(cx).child("Showing the first 100 subagents"));
        }
        if let Some(tree) = tree {
            body = processes(body, tree, cx);
        } else {
            body = body.child(caption(cx).child("No verified process tree for this session"));
        }
        if !native.is_empty() {
            body = body.child(section("Recent commands", cx));
            for t in native.iter().take(12) {
                body = body.child(caption(cx).child(format!(
                    "{} · {}",
                    t.status,
                    self.tool_summary(t)
                )));
            }
        }
        if let Some(text) = info {
            body = body
                .child(section("Last observed settings and input tokens", cx))
                .child(caption(cx).child(text));
        }
        if let Some(usage) = &self.frame.usage {
            body = body.child(caption(cx).child(usage.clone()));
        }
        for receipt in self.frame.delivery.iter().skip(1) {
            body = body.child(caption(cx).child(receipt.label.clone()));
        }
        let inspector = column().gap_1().child(bar).child(
            div()
                .id("session-details")
                .max_h(chrome_rems(185.))
                .overflow_y_scroll()
                .child(body),
        );
        if self.frame.target.as_ref().is_some_and(|t| t.automatic())
            && !commands(&s.backend).is_empty()
        {
            let mut actions = row()
                .flex_wrap()
                .gap_1()
                .child(caption(cx).child("Copy and open Terminal"));
            for &cmd in commands(&s.backend) {
                let owner = self.owner.clone();
                let route = self.route.clone();
                let target = self.frame.target.clone();
                actions = actions.child(
                    Button::new(cmd)
                        .xsmall()
                        .outline()
                        .label(cmd)
                        .debug_selector(move || format!("agent-native-{cmd}"))
                        .tooltip(format!("Copy {cmd} and open Terminal. Paste to use it."))
                        .on_click(move |_, window, cx| {
                            // Switching suspends the panel. Release its read before the
                            // workspace updates it and ignore clicks on expired routes.
                            let _ = owner.update(cx, |owner, cx| {
                                let valid = owner.agent_current(&route)
                                    && owner
                                        .panes
                                        .get(&route.pane_key())
                                        .filter(|pane| pane.show_agent && pane.route == route)
                                        .and_then(|pane| pane.agent.as_ref())
                                        .is_some_and(|panel| {
                                            panel.read(cx).restoring.is_none()
                                                && panel.read(cx).frame.target == target
                                        });
                                if valid {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        cmd.to_owned(),
                                    ));
                                    owner.switch_agent(&route, window, cx);
                                }
                            });
                        }),
                );
            }
            return inspector.child(actions);
        }
        inspector
    }
}

#[cfg(test)]
mod tests {
    use super::{
        children, commands, current, settings, status, worker, working, Address, Session,
        StateSource, Status,
    };
    use agentctl_protocol::SessionState;

    #[test]
    fn nested_agents_include_only_the_selected_branch_and_separate_stale_evidence() {
        let session = |id, status, parent: Option<&Session>| {
            let mut s = Session::new(
                Address::new("claude", id).unwrap(),
                SessionState::new(status),
            );
            s.parent = parent.map(|p| p.address.clone());
            s
        };
        let mut root = session("root", Status::Busy, None);
        let done = session("done", Status::Idle, Some(&root));
        let mut stale = session("lost", Status::Busy, Some(&root));
        stale.state.stale = Some(true);
        let mut busy = session("writer", Status::Busy, Some(&done));
        busy.state.source = Some(StateSource::Transcript);
        let awaiting = session("waiting", Status::Waiting, Some(&busy));
        let other = session("different", Status::Busy, None);
        let unrelated = session("not-selected", Status::Busy, Some(&other));
        // Also tolerate a cycle coming from a provider.
        root.parent = Some(awaiting.address.clone());
        let rows = [root.clone(), done, stale, busy, awaiting, other, unrelated];
        let found = children(&root, &rows);
        assert_eq!(
            found.iter().map(|(_, s)| s.id.as_str()).collect::<Vec<_>>(),
            ["waiting", "writer", "done", "lost"]
        );
        assert_eq!(found[0].0.id, "writer");
        assert_eq!(
            found
                .iter()
                .filter(|(_, s)| current(s) && working(s))
                .count(),
            1
        );
        assert_eq!(status(found[1].1, None), "Working · Transcript");
        let ctx = worker::SessionContext {
            model: Some("Demo".into()),
            effort: Some("high".into()),
            permissions: Some("plan".into()),
            input_tokens: Some(100),
            ..Default::default()
        };
        assert_eq!(
            settings(&root, &ctx),
            "Demo  ·  Effort high  ·  100 input  ·  Mode plan"
        );
        assert!(commands("unknown").is_empty());
    }
}

#[cfg(test)]
mod turn_tests {
    use super::{turn, worker, Address, Frame, ReceiveMode, Session, StateSource, Status, Turn};
    use agentctl_protocol::SessionState;
    #[test]
    fn idle_turns_stay_ready_with_live_children_and_waits_need_evidence() {
        let mut parent = Session::new(
            Address::new("claude", "parent").unwrap(),
            SessionState::new(Status::Idle),
        );
        parent.can_receive = true;
        parent.receive_mode = Some(ReceiveMode::Inbox);
        let mut child = Session::new(
            Address::new("claude", "child").unwrap(),
            SessionState::new(Status::Busy),
        );
        child.parent = Some(parent.address.clone());
        let mut f = Frame {
            sessions: vec![child],
            ..Default::default()
        };
        assert_eq!(turn(&f, &parent), Turn::Quiet);
        assert_eq!(worker::mode(&parent), Some(ReceiveMode::Inbox));
        parent.state.status = Status::Busy;
        assert_eq!(turn(&f, &parent), Turn::Active);
        f.foreground_finished = true;
        assert_eq!(turn(&f, &parent), Turn::Background);
        assert!(super::turn_label(&f, &parent).starts_with("Main reply finished"));
        f.sessions[0].state.stale = Some(true);
        assert_eq!(turn(&f, &parent), Turn::Active);
        f.waiting_for_background = true;
        assert_eq!(turn(&f, &parent), Turn::WaitingForWork);
        assert_eq!(worker::mode(&parent), Some(ReceiveMode::Inbox));
        parent.state.status = Status::Waiting;
        assert_eq!(turn(&f, &parent), Turn::Quiet);
        assert_eq!(worker::mode(&parent), None);
        parent.state.status = Status::Busy;
        parent.state.source = Some(StateSource::Cached);
        assert_eq!(turn(&f, &parent), Turn::Quiet);
    }
}

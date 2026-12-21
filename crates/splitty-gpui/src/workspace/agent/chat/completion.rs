//! Native controls are interpreted by a CLI, outside message delivery.
//! The menu edits the draft. Only an explicit handoff copies it to the clipboard.
use super::*;

struct Choice<'a> {
    token: String,
    description: &'a str,
    source: &'static str,
}

pub(super) fn builtin(backend: &str) -> &'static [(&'static str, &'static str)] {
    match backend {
        "claude" => &[
            ("/model", "Choose the model for this conversation"),
            ("/effort", "Adjust reasoning effort"),
            ("/context", "Inspect context usage"),
            ("/tasks", "Inspect background shells and subagents"),
            ("/goal", "Inspect or set a goal"),
            ("/permissions", "Review tool permissions"),
            ("/skills", "Browse available skills"),
            ("/resume", "Resume a conversation"),
            ("/plan", "Switch to planning"),
            ("/compact", "Summarize earlier messages"),
            ("/usage", "Check account usage"),
            ("/help", "Browse Claude Code commands"),
        ],
        "codex" => &[
            ("/model", "Choose model and reasoning effort"),
            ("/status", "Show session, context and limits"),
            ("/goal", "Inspect or set the current goal"),
            ("/agents", "Inspect subagents"),
            ("/ps", "Inspect background terminals"),
            ("/permissions", "Review sandbox and approval settings"),
            ("/skills", "Browse available skills"),
            ("/resume", "Resume a thread"),
            ("/plan", "Switch to planning"),
            ("/review", "Review changes"),
            ("/diff", "Inspect workspace changes"),
            ("/compact", "Summarize earlier messages"),
            ("/new", "Start a new thread"),
        ],
        "agy" => &[
            (
                "/model",
                "Choose a model · a model name changes the default",
            ),
            ("/effort", "Adjust reasoning effort"),
            ("/goal", "Inspect or set a goal"),
            ("/context", "Inspect context usage"),
            ("/agents", "Inspect agents"),
            ("/permissions", "Review tool permissions"),
            ("/resume", "Resume a conversation"),
            ("/plan", "Switch to planning"),
            ("/compact", "Summarize earlier messages"),
            ("/usage", "Inspect usage"),
            ("/diff", "Inspect workspace changes"),
        ],
        "opencode" => &[
            ("/models", "Choose a model"),
            ("/agents", "Choose an agent"),
            ("/sessions", "Browse sessions"),
            ("/new", "Start a new session"),
            ("/editor", "Edit in your configured editor"),
            ("/undo", "Undo the previous change"),
            ("/redo", "Reapply an undone change"),
        ],
        _ => &[],
    }
}

fn choices<'a>(frame: &'a Frame, query: &str) -> Vec<Choice<'a>> {
    let Some(s) = frame.selected() else {
        return vec![];
    };
    if !query.starts_with(['/', '$']) || query.len() > 96 || query.contains(char::is_control) {
        return vec![];
    }
    if let Some((command, value)) = query.split_once(' ') {
        if value.contains(char::is_whitespace) {
            return vec![];
        }
        let mut args = vec![];
        if command == "/model" && s.backend == "codex" {
            if let Some(list) = &frame.models {
                args.extend(
                    list.choices
                        .iter()
                        .filter(|m| {
                            m.id.starts_with(value)
                                && m.id.bytes().all(|c| {
                                    c.is_ascii_alphanumeric()
                                        || matches!(c, b'-' | b'.' | b'_' | b'/')
                                })
                        })
                        .map(|m| Choice {
                            token: format!("/model {}", m.id),
                            description: &m.label,
                            source: "CLI",
                        }),
                );
            }
        }
        for &(name, options) in settings::native_options(&s.backend) {
            if name == command {
                for arg in options.iter().filter(|arg| arg.starts_with(value)) {
                    args.push(Choice {
                        token: format!("{command} {arg}"),
                        description: if command == "/effort" || arg.starts_with("--reasoning=") {
                            "Reasoning effort in Terminal"
                        } else {
                            "Model in Terminal"
                        },
                        source: "CLI",
                    });
                }
            }
        }
        return args;
    }
    let builtins = builtin(&s.backend);
    let known = builtins.iter().map(|(token, description)| Choice {
        token: (*token).to_owned(),
        description,
        source: "CLI",
    });
    let discovered = frame
        .skills
        .iter()
        .filter(|skill| {
            let t = &skill.token;
            t.starts_with(['/', '$'])
                && t.len() > 1
                && t.len() <= 96
                && t[1..].bytes().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-' | b'/')
                })
                && !builtins.iter().any(|(token, _)| token == t)
        })
        .map(|skill| Choice {
            token: skill.token.clone(),
            description: &skill.description,
            source: if skill.project { "Project" } else { "Skill" },
        });
    let needle = query[1..].to_ascii_lowercase();
    let mut list = known
        .chain(discovered)
        .filter(|c| {
            (query.starts_with('/') || c.token.starts_with('$'))
                && (c.token[1..].to_ascii_lowercase().contains(&needle)
                    || c.description.to_ascii_lowercase().contains(&needle))
        })
        .collect::<Vec<_>>();
    list.sort_by_key(|c| {
        if query.eq_ignore_ascii_case(&c.token) {
            0
        } else if c.token[1..].to_ascii_lowercase().starts_with(&needle) {
            1
        } else {
            2
        }
    });
    list
}

fn control(frame: &Frame, draft: &str) -> bool {
    let Some(s) = frame.selected() else {
        return false;
    };
    if builtin(&s.backend).is_empty() {
        return false;
    }
    let token = draft.split_whitespace().next().unwrap_or_default();
    if frame.skills.iter().any(|skill| skill.token == token) {
        return true;
    }
    if s.backend == "codex"
        && token.starts_with('$')
        && token[1..]
            .bytes()
            .next()
            .is_none_or(|b| b.is_ascii_lowercase())
    {
        return token[1..]
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-'));
    }
    // A native command may exist even when its plugin wasn't discovered.
    // Keep absolute paths and ordinary prose on the normal message route.
    token.starts_with('/')
        && !token[1..].contains('/')
        && token[1..]
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':'))
}

impl Panel {
    pub(in crate::workspace::agent) fn native_draft(&self, cx: &App) -> bool {
        self.command_only || control(&self.frame, self.draft.read(cx).value().as_ref())
    }

    pub(super) fn handoff_ready(&self, cx: &App) -> bool {
        let text = self.draft.read(cx).value();
        let text = text.trim();
        !self.busy()
            && self.draft_images().is_empty()
            && self
                .frame
                .target
                .as_ref()
                .is_some_and(|t| self.draft_for.as_ref() == Some(&t.address))
            && self.frame.selected().is_some_and(|s| {
                !waiting(s)
                    && s.state.stale != Some(true)
                    && s.state.source != Some(StateSource::Cached)
            })
            && text.len() > 1
            && !text.contains(char::is_control)
            && control(&self.frame, text)
    }

    fn suggestions(&self, cx: &App) -> Vec<Choice<'_>> {
        let draft = self.draft.read(cx);
        if self.settings.open
            || self.dismissed
            || self.restoring.is_some()
            || !draft.selected_range().is_empty()
            || draft.cursor() != draft.value().len()
        {
            return vec![];
        }
        choices(&self.frame, &draft.value())
    }

    fn pick(&mut self, token: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.suggestions(cx).iter().any(|c| c.token == token) {
            return;
        }
        self.draft.update(cx, |draft, cx| {
            draft.select_all(window, cx);
            draft.replace(format!("{token} "), window, cx);
            draft.focus(window, cx);
        });
        self.media.changed();
        self.dismissed = !matches!(token, "/model" | "/effort");
        self.completion = 0;
        self.follow_draft_resize();
        cx.notify();
    }

    pub(super) fn completion_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choices = self.suggestions(cx);
        let len = choices.len();
        if len == 0 {
            return;
        }
        let at = self.completion.min(len - 1);
        match key {
            "up" => self.completion = (at + len - 1) % len,
            "down" => self.completion = (at + 1) % len,
            "escape" => self.dismissed = true,
            _ => {
                // Release the borrow of this panel before editing its draft.
                let token = choices[at].token.to_owned();
                self.pick(&token, window, cx);
            }
        }
        cx.stop_propagation();
        window.prevent_default();
        cx.notify();
    }

    pub(super) fn choices_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let choices = self.suggestions(cx);
        let n = choices.len();
        if n == 0 {
            return None;
        }
        let at = self.completion.min(n - 1);
        let size = if self.compact { 3 } else { 5 };
        let start = at.saturating_sub(size - 1);
        let mut menu = column()
            .id("native-commands")
            .debug_selector(|| "agent-commands".into())
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .p_1()
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                let up = e.delta.pixel_delta(px(16.)).y > px(0.);
                this.completion = if up {
                    at.saturating_sub(1)
                } else {
                    (at + 1).min(n - 1)
                };
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                row()
                    .px_2()
                    .py_1()
                    .child(caption(cx).child("Commands & skills"))
                    .child(div().flex_1())
                    .child(caption(cx).child(format!("{} / {n}   ·   ↑ ↓   Tab   Esc", at + 1))),
            );
        for (i, c) in choices.iter().enumerate().skip(start).take(size) {
            let token = c.token.to_owned();
            let id = token.clone();
            let description = if c.description.is_empty() {
                "Open in Terminal"
            } else {
                c.description
            };
            menu = menu.child(
                row()
                    .id(SharedString::from(format!("suggest-{}", c.token)))
                    .debug_selector(move || format!("agent-suggest-{id}"))
                    .px_2()
                    .py_1()
                    .gap_2()
                    .rounded_md()
                    .when(i == at, |d| d.bg(cx.theme().info.opacity(0.16)))
                    .hover(|d| d.bg(cx.theme().muted))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .max_w(relative(0.44))
                            .truncate()
                            .child(token.clone()),
                    )
                    .child(
                        caption(cx)
                            .flex_1()
                            .truncate()
                            .child(description.to_owned()),
                    )
                    .when(!self.compact, |d| d.child(caption(cx).child(c.source)))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.pick(&token, window, cx)),
                    ),
            );
        }
        Some(column().child(menu))
    }

    pub(super) fn open_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.open = false;
        self.command_only = self.frame.selected().and_then(worker::mode).is_none();
        if self.draft.read(cx).value().is_empty() {
            self.draft.update(cx, |d, cx| d.insert("/", window, cx));
        }
        self.dismissed = false;
        self.completion = 0;
        self.focus_draft(window, cx);
        self.follow_draft_resize();
        cx.notify();
    }

    pub(in crate::workspace::agent) fn handoff(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.handoff_ready(cx) {
            return;
        }
        let draft = self.draft.read(cx).value();
        let owner = self.owner.clone();
        let route = self.route.clone();
        let target = self.frame.target.clone();
        // Switching updates this panel. Run outside the current panel borrow.
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |owner, cx| {
                if !owner.agent_current(&route) {
                    return;
                }
                let Some(panel) = owner
                    .panes
                    .get(&route.pane_key())
                    .filter(|pane| pane.show_agent && pane.route == route)
                    .and_then(|pane| pane.agent.as_ref())
                    .cloned()
                else {
                    return;
                };
                let p = panel.read(cx);
                if p.frame.target != target
                    || p.draft.read(cx).value() != draft
                    || !p.handoff_ready(cx)
                {
                    return;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(draft.trim().to_owned()));
                if target.is_some_and(|t| !t.automatic()) {
                    // A pinned destination need not own this terminal.
                    panel.update(cx, |p, cx| {
                        p.show_command_copied(cx);
                    });
                    return;
                }
                panel.update(cx, |p, cx| {
                    p.command_only = false;
                    p.draft.update(cx, |d, cx| d.set_value("", window, cx));
                });
                owner.switch_agent(&route, window, cx);
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{choices, control, worker, Address, Frame, Session, Status};
    use agentctl_protocol::SessionState;

    #[test]
    fn native_controls_are_separate_from_paths_and_messages() {
        let address = Address::new("codex", "one").unwrap();
        let mut frame = Frame {
            sessions: vec![Session::new(
                address.clone(),
                SessionState::new(Status::Idle),
            )],
            target: Some(worker::Target::manual(address)),
            skills: vec![
                worker::Skill {
                    token: "$report".into(),
                    description: "Summarize tests".into(),
                    project: true,
                },
                worker::Skill {
                    token: "/model".into(),
                    description: "Spoof".into(),
                    project: false,
                },
                worker::Skill {
                    token: "/other\nthing".into(),
                    description: "Invalid".into(),
                    project: false,
                },
            ],
            ..Default::default()
        };
        assert_eq!(choices(&frame, "/model")[0].source, "CLI");
        assert_eq!(choices(&frame, "/rep")[0].token, "$report");
        assert_eq!(choices(&frame, "$sum")[0].description, "Summarize tests");
        assert!(choices(&frame, "/other").is_empty());
        assert!(choices(&frame, "/model arg").is_empty());
        for command in ["/model", "$report example", "/internal-foo arg"] {
            assert!(control(&frame, command));
        }
        for text in ["/home/me/demo", "Describe /model", "hello", "$HOME"] {
            assert!(!control(&frame, text));
        }
        assert_eq!(
            choices(&frame, "/model --reasoning=h")[0].token,
            "/model --reasoning=high"
        );
        assert!(choices(&frame, "/model --reasoning=h\n").is_empty());
        frame.target = None;
        assert!(choices(&frame, "/").is_empty());
    }
}

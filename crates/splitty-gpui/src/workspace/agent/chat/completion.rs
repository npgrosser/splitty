//! Commands and skills of the CLI. The menu only edits the draft. A command
//! runs like any other message: typed into the terminal.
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

fn choices<'a>(frame: &'a Frame, cli: &str, query: &str) -> Vec<Choice<'a>> {
    if !query.starts_with(['/', '$']) || query.len() > 96 || query.contains(char::is_control) {
        return vec![];
    }
    if let Some((command, value)) = query.split_once(' ') {
        if value.contains(char::is_whitespace) {
            return vec![];
        }
        let mut args = vec![];
        if command == "/model" && cli == "codex" {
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
        for &(name, options) in settings::native_options(cli) {
            if name == command {
                for arg in options.iter().filter(|arg| arg.starts_with(value)) {
                    args.push(Choice {
                        token: format!("{command} {arg}"),
                        description: if command == "/effort" || arg.starts_with("--reasoning=") {
                            "Reasoning effort"
                        } else {
                            "Model"
                        },
                        source: "CLI",
                    });
                }
            }
        }
        return args;
    }
    let builtins = builtin(cli);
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

fn control(cli: &str, draft: &str) -> bool {
    if builtin(cli).is_empty() {
        return false;
    }
    // For the shell. It works like that only at the very beginning.
    if draft.starts_with('!') {
        return true;
    }
    let token = draft.split_whitespace().next().unwrap_or_default();
    // A skill is part of a message, and the history records it as one.
    if token.starts_with('$') {
        return false;
    }
    // A native command may exist even when its plugin wasn't discovered.
    // Absolute paths and ordinary prose are messages.
    token.starts_with('/')
        && !token[1..].contains('/')
        && token[1..]
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':'))
}

impl Panel {
    pub(in crate::workspace::agent) fn native_draft(&self, cx: &App) -> bool {
        self.is_command(&self.draft.read(cx).value())
    }

    /// Judged by what reaches the CLI.
    pub(in crate::workspace::agent) fn is_command(&self, draft: &str) -> bool {
        let text = crate::workspace::agent::typing::clean(draft);
        self.cli().is_some_and(|cli| control(cli, &text))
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
        self.cli()
            .map(|cli| choices(&self.frame, cli, &draft.value()))
            .unwrap_or_default()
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
                "Run in the terminal"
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
        if self.draft.read(cx).value().is_empty() {
            self.draft.update(cx, |d, cx| d.insert("/", window, cx));
        }
        self.dismissed = false;
        self.completion = 0;
        self.focus_draft(window, cx);
        self.follow_draft_resize();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_command_is_judged_by_what_reaches_the_cli() {
        let is = |draft: &str| {
            let text = crate::workspace::agent::typing::clean(draft);
            super::control("codex", &text)
        };
        assert!(is("!pwd") && is("\u{7}!pwd") && is("/model") && is("\u{7}/model"));
        assert!(!is(" !pwd") && !is("\n!pwd") && !is("a !pwd"));
    }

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
        assert_eq!(choices(&frame, "codex", "/model")[0].source, "CLI");
        assert_eq!(choices(&frame, "codex", "/rep")[0].token, "$report");
        assert_eq!(
            choices(&frame, "codex", "$sum")[0].description,
            "Summarize tests"
        );
        assert!(choices(&frame, "codex", "/other").is_empty());
        assert!(choices(&frame, "codex", "/model arg").is_empty());
        for command in ["/model", "/internal-foo arg"] {
            assert!(control("codex", command));
        }
        for text in [
            "/home/me/demo",
            "Describe /model",
            "hello",
            "$HOME",
            "$report x",
        ] {
            assert!(!control("codex", text));
        }
        assert_eq!(
            choices(&frame, "codex", "/model --reasoning=h")[0].token,
            "/model --reasoning=high"
        );
        assert!(choices(&frame, "codex", "/model --reasoning=h\n").is_empty());
        // The commands do not depend on a known conversation.
        frame.target = None;
        assert!(!choices(&frame, "codex", "/").is_empty());
    }
}

//! Session controls. Only a live catalog authorizes a typed model change.
//! Commands on other hosts remain clipboard text until pasted in the CLI.
use super::*;
use worker::{ModelCatalog, ModelChange, Target};

#[derive(Default)]
pub(in crate::workspace::agent) struct Settings {
    pub(in crate::workspace::agent) open: bool,
    pub(in crate::workspace::agent) applying: bool,
    staged: Option<ModelChange>,
    pub(in crate::workspace::agent) notice: Option<SharedString>,
}

fn select(catalog: &ModelCatalog, model: &str, effort: Option<&str>) -> Option<ModelChange> {
    let choice = catalog.choices.iter().find(|c| c.id == model)?;
    let effort = effort
        .filter(|e| choice.efforts.iter().any(|a| a == e))
        .or_else(|| {
            choice
                .efforts
                .iter()
                .find(|e| **e == choice.default_effort)
                .map(String::as_str)
        })
        .or_else(|| choice.efforts.first().map(String::as_str))?;
    Some(ModelChange {
        model: model.to_owned(),
        effort: effort.to_owned(),
    })
}

pub(super) fn native_options(backend: &str) -> &'static [(&'static str, &'static [&'static str])] {
    match backend {
        "claude" => &[
            ("/model", &["default", "opus", "sonnet", "haiku", "fable"]),
            (
                "/effort",
                &["auto", "low", "medium", "high", "xhigh", "max"],
            ),
        ],
        "agy" => &[
            ("/model", &[]),
            (
                "/effort",
                &["none", "low", "medium", "high", "xhigh", "max"],
            ),
        ],
        "codex" => &[(
            "/model",
            &[
                "--reasoning=low",
                "--reasoning=medium",
                "--reasoning=high",
                "--reasoning=xhigh",
            ],
        )],
        "opencode" => &[("/models", &[])],
        _ => &[],
    }
}

impl Panel {
    pub(super) fn settings_button(&self, s: &Session, cx: &mut Context<Self>) -> Button {
        let catalog = self.frame.models.as_ref();
        let model = catalog.and_then(|m| m.model.as_deref());
        let effort = catalog.and_then(|m| m.effort.as_deref());
        let label = if self.settings.applying {
            "Applying…".to_owned()
        } else if let Some(name) = model.filter(|n| !self.compact && n.chars().count() <= 22) {
            format!(
                "{}{}",
                name,
                effort.map(|e| format!(" · {e}")).unwrap_or_default()
            )
        } else if catalog.is_none() {
            if s.backend == "opencode" {
                "CLI /models"
            } else {
                "CLI /model"
            }
            .to_owned()
        } else {
            "Model".to_owned()
        };
        let direct = catalog.is_some();
        let id = s.address.clone();
        Button::new("agent-model-picker")
            .xsmall()
            .ghost()
            .label(label)
            .icon(Icon::new(if self.settings.open {
                IconName::ChevronDown
            } else {
                IconName::ChevronUp
            }))
            .debug_selector(|| "agent-model-picker".into())
            .accessibility_label("Model and reasoning effort")
            .tooltip(if direct {
                "Choose model and reasoning effort for this thread"
            } else {
                "Model and effort commands for Terminal"
            })
            .disabled(self.busy())
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.frame.address() != Some(&id) || this.busy() {
                    return;
                }
                this.settings = Settings {
                    open: !this.settings.open,
                    ..Default::default()
                };
                if this.settings.open && this.details {
                    this.details = false;
                    let _ = this.requests.try_send(Request::Details(false));
                }
                this.follow_draft_resize();
                cx.notify();
            }))
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.open = false;
        if self.frame.selected().and_then(worker::mode).is_some() {
            self.focus_draft(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn show_command_copied(&mut self, cx: &mut Context<Self>) {
        self.settings.notice =
            Some("Copied · Check the session in Terminal before pasting.".into());
        cx.notify();
    }

    fn copy_setting(
        &self,
        cmd: String,
        target: Option<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = self.owner.clone();
        let route = self.route.clone();
        let panel = cx.entity().downgrade();
        let Some(target) = target else { return };
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |owner, cx| {
                let Some(current) = owner
                    .panes
                    .get(&route.pane_key())
                    .filter(|p| p.show_agent && p.route == route)
                    .and_then(|p| p.agent.clone())
                    .filter(|p| Some(p) == panel.upgrade().as_ref() && owner.agent_current(&route))
                else {
                    return;
                };
                let view = current.read(cx);
                if view.frame.target.as_ref() != Some(&target)
                    || !view.settings.open
                    || view.busy()
                    || view.frame.models.is_some()
                    || !view
                        .frame
                        .selected()
                        .is_some_and(|s| !waiting(s) && s.state.stale != Some(true))
                {
                    return;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                current.update(cx, |this, cx| {
                    this.settings.open = false;
                    if !target.automatic() {
                        this.show_command_copied(cx);
                    }
                });
                if target.automatic() {
                    owner.switch_agent(&route, window, cx);
                }
            });
        });
    }

    fn apply_model(&mut self, target: Option<Target>, pair: ModelChange, cx: &mut Context<Self>) {
        let Some(target) = target else { return };
        if !self.settings.open
            || !self.visible_chat(cx)
            || self.busy()
            || self.frame.target.as_ref() != Some(&target)
            || self.frame.selected().and_then(worker::mode).is_none()
            || !self.frame.models.as_ref().is_some_and(|m| m.allows(&pair))
        {
            return;
        }
        let (ack, result) = tokio::sync::oneshot::channel();
        if self
            .requests
            .try_send(Request::SetModel(target.clone(), pair.clone(), ack))
            .is_err()
        {
            self.settings.notice = Some("Model change unavailable. Check the connection.".into());
            cx.notify();
            return;
        }
        self.settings = Settings {
            applying: true,
            ..Default::default()
        };
        cx.notify();
        cx.spawn(async move |panel, cx| {
            let outcome = result.await.unwrap_or(Err(
                "Model change uncertain. Check /status before trying again.",
            ));
            let _ = panel.update(cx, |this, cx| {
                if !this.settings.applying || this.frame.target.as_ref() != Some(&target) {
                    return;
                }
                this.settings.applying = false;
                this.settings.notice = Some(match outcome {
                    Ok(()) => {
                        format!("Accepted for next turn · {} · {}", pair.model, pair.effort).into()
                    }
                    Err(problem) => problem.into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn settings_view(&self, s: &Session, cx: &mut Context<Self>) -> Div {
        let target = self.frame.target.clone();
        let direct = self.frame.models.as_ref();
        let verb = if target.as_ref().is_some_and(Target::automatic) {
            "Copy command & open Terminal"
        } else {
            "Copy command for Terminal"
        };
        let heading = if direct.is_some() {
            "Next turn · This Codex thread"
        } else {
            verb
        };
        let mut panel = column()
            .gap_1()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .p_2()
            .child(
                row()
                    .child(caption(cx).child(heading))
                    .child(div().flex_1())
                    .child(
                        icon_button("close-settings", IconName::X, "Close settings").on_click(
                            cx.listener(|this, _, window, cx| {
                                this.close_settings(window, cx);
                            }),
                        ),
                    ),
            );
        let mut options = column()
            .id("model-choices")
            .max_h(chrome_rems(if self.compact { 100. } else { 145. }))
            .overflow_y_scroll()
            .gap_1();
        if let Some(catalog) = direct {
            let staged = self
                .settings
                .staged
                .as_ref()
                .filter(|p| catalog.allows(p))
                .cloned()
                .or_else(|| {
                    select(
                        catalog,
                        catalog.model.as_deref()?,
                        catalog.effort.as_deref(),
                    )
                });
            let mut list = row().gap_1().flex_wrap();
            for (index, m) in catalog.choices.iter().enumerate() {
                let id = m.id.clone();
                let next = select(catalog, &id, staged.as_ref().map(|p| p.effort.as_str()));
                let label = if m.label.chars().count() > 30 {
                    format!("{}…", m.label.chars().take(29).collect::<String>())
                } else {
                    m.label.clone()
                };
                list = list.child(
                    Button::new(("set-model", index))
                        .xsmall()
                        .outline()
                        .selected(staged.as_ref().is_some_and(|p| p.model == id))
                        .label(label)
                        .tooltip(id)
                        .debug_selector(move || format!("agent-model-{index}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.settings.staged = next.clone();
                            cx.notify();
                        })),
                );
            }
            options = options.child(list);
            panel = panel.child(options);
            if let Some(pair) = staged {
                let mut efforts = row()
                    .flex_wrap()
                    .gap_1()
                    .child(caption(cx).child("Reasoning"));
                for (i, e) in catalog
                    .choices
                    .iter()
                    .find(|m| m.id == pair.model)
                    .into_iter()
                    .flat_map(|m| &m.efforts)
                    .enumerate()
                {
                    let pick = ModelChange {
                        model: pair.model.clone(),
                        effort: e.clone(),
                    };
                    efforts = efforts.child(
                        Button::new(("set-effort", i))
                            .xsmall()
                            .outline()
                            .selected(*e == pair.effort)
                            .label(e.clone())
                            .debug_selector(move || format!("agent-effort-{i}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings.staged = Some(pick.clone());
                                cx.notify();
                            })),
                    );
                }
                let changed = catalog.model.as_ref() != Some(&pair.model)
                    || catalog.effort.as_ref() != Some(&pair.effort);
                panel = panel.child(
                    efforts.child(div().flex_1()).child(
                        Button::new("apply-model")
                            .small()
                            .primary()
                            .label("Apply")
                            .debug_selector(|| "agent-model-apply".into())
                            .tooltip(format!(
                                "Apply {} · {} to {}",
                                pair.model, pair.effort, s.address
                            ))
                            .disabled(self.busy() || !changed || self.settings.staged.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_model(target.clone(), pair.clone(), cx)
                            })),
                    ),
                );
            }
        } else {
            for &(command, values) in native_options(&s.backend) {
                let mut line = row().gap_1().flex_wrap();
                for arg in std::iter::once("").chain(values.iter().copied()) {
                    let text = format!("{command} {arg}").trim().to_owned();
                    let label = if arg.is_empty() {
                        command
                    } else {
                        arg.strip_prefix("--reasoning=").unwrap_or(arg)
                    };
                    let target = target.clone();
                    let selector = text.clone();
                    line = line.child(
                        Button::new(SharedString::from(format!("choose-{text}")))
                            .outline()
                            .xsmall()
                            .label(label)
                            .tooltip(format!("{verb} · {text}"))
                            .debug_selector(move || format!("agent-setting-{selector}"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.copy_setting(text.clone(), target.clone(), window, cx)
                            })),
                    );
                }
                options = options.child(line);
            }
            panel = panel.child(options).child(
                caption(cx).child("Paste to run. Available options depend on the CLI and model."),
            );
        }
        panel
    }
}

//! Project only native activity fields. Preserve raw detail for unknown or
//! truncated shapes, including results whose call fell outside the page.
use super::*;
use agentctl_protocol::ActivityKind;
use serde_json::Value;

fn value(v: &Value) -> String {
    if let Some(text) = v.as_str() {
        text.to_owned()
    } else {
        serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
    }
}

fn parts(tool: &Activity, input: Option<&Activity>) -> Vec<(&'static str, String)> {
    let mut fields = Vec::new();
    if let Some(detail) = input.and_then(|i| i.detail.as_ref()) {
        fields.push(("Input", detail.clone()));
    }
    let Some(raw) = &tool.detail else {
        return fields;
    };
    if tool.kind == ActivityKind::ToolResult {
        fields.push(("Output", raw.clone()));
        return fields;
    }
    if let Ok(v) = serde_json::from_str::<Value>(raw) {
        let keys: &[(&str, &str)] = match tool.session.backend() {
            "codex" if v.get("exit_code").is_some() && v.get("command").is_some() => &[
                ("command", "Input"),
                ("output", "Output"),
                ("exit_code", "Exit code"),
            ],
            "codex" if v.get("server").is_some() && v.get("arguments").is_some() => &[
                ("server", "Server"),
                ("arguments", "Input"),
                ("result", "Output"),
                ("error", "Error"),
            ],
            "opencode" => &[
                ("input", "Input"),
                ("content", "Output"),
                ("error", "Error"),
            ],
            _ => &[],
        };
        for &(key, label) in keys {
            if !v[key].is_null() {
                fields.push((label, value(&v[key])));
            }
        }
        if !fields.is_empty() {
            return fields;
        }
    }
    fields.push((
        if tool.truncated {
            "Partial detail"
        } else {
            "Input"
        },
        raw.clone(),
    ));
    fields
}

fn summary(tool: &Activity, input: Option<&Activity>) -> String {
    let Some(raw) = input.unwrap_or(tool).detail.as_deref() else {
        return tool.name.clone();
    };
    let parsed = serde_json::from_str::<Value>(raw).ok();
    let preview = parsed
        .as_ref()
        .and_then(|v| {
            let object = v
                .get("input")
                .or_else(|| v.get("arguments"))
                .or_else(|| v.get(0))
                .unwrap_or(v);
            let object = object["questions"].get(0).unwrap_or(object);
            [
                "command",
                "file_path",
                "filePath",
                "path",
                "query",
                "pattern",
                "url",
                "question",
                "skill",
                "subject",
                "description",
                "text",
                "message",
                "prompt",
            ]
            .iter()
            .find_map(|k| object[*k].as_str())
        })
        // Structured input without a telling field is one click away.
        .unwrap_or(if parsed.is_some() { "" } else { raw });
    let sample = excerpt(preview, 105)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let name = match tool.name.strip_prefix("mcp__") {
        Some(name) => name.replacen("__", " · ", 1),
        None => tool.name.clone(),
    };
    if sample.is_empty() {
        name
    } else {
        format!("{name} · {sample}")
    }
}

impl Panel {
    pub(super) fn tool_summary(&self, tool: &Activity) -> String {
        summary(tool, self.frame.tool_inputs.get(&tool.id))
    }

    pub(super) fn inspect_tool(
        &self,
        tool: &Activity,
        single: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = self.frame.tool_inputs.get(&tool.id);
        let id = tool.id.clone();
        let open = single || self.inspected.contains(&id);
        let title = self.tool_summary(tool);
        let mut step = column().gap_1().child(
            row()
                .gap_2()
                .child(
                    caption(cx).child(timestamp(tool.at.as_deref()).map(clock).unwrap_or_default()),
                )
                .when(!single, |r| {
                    r.child(
                        icon_button(
                            format!("inspect-{id}"),
                            if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                            "Inspect tool",
                        )
                        .xsmall()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.inspected.remove(&id) {
                                this.inspected.insert(id.clone());
                            }
                            cx.notify();
                        })),
                    )
                })
                .child(div().text_sm().flex_1().truncate().child(title))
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
        if !open {
            return step;
        }
        let fields = parts(tool, input);
        if fields.is_empty() {
            step = step.child(caption(cx).child("No details recorded"));
        }
        if tool.truncated || input.is_some_and(|i| i.truncated) {
            step = step.child(
                caption(cx)
                    .text_color(cx.theme().warning)
                    .child("Truncated by the adapter"),
            );
        }
        for (label, text) in fields {
            let key = format!("{}-{label}", tool.id);
            let full = SharedString::from(text);
            let copy = full.clone();
            step = step.child(
                column()
                    .bg(cx.theme().muted.opacity(0.42))
                    .rounded_lg()
                    .p_2()
                    .child(
                        row()
                            .justify_between()
                            .child(caption(cx).child(label))
                            .child(
                                icon_button(
                                    format!("copy-tool-{key}"),
                                    IconName::Copy,
                                    "Copy detail",
                                )
                                .xsmall()
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy.to_string(),
                                    ))
                                }),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("detail-{key}")))
                            .max_h(chrome_rems(240.))
                            .overflow_y_scroll()
                            .text_sm()
                            .child(text::selectable(
                                &key,
                                full.clone(),
                                "Copy detail",
                                text::plain(full),
                                None,
                            )),
                    ),
            );
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::{parts, summary, Activity, ActivityKind, ActivityStatus, Address};
    #[test]
    fn native_detail_separates_input_output_and_keeps_unparseable_data() {
        let mut tool = Activity::new(
            "one",
            Address::new("codex", "s").unwrap(),
            ActivityKind::ToolCall,
            ActivityStatus::Completed,
            "Command",
        )
        .with_detail(r#"{"command":"pwd","output":"/work","exit_code":0}"#);
        assert_eq!(summary(&tool, None), "Command · pwd");
        assert_eq!(
            parts(&tool, None),
            [
                ("Input", "pwd".into()),
                ("Output", "/work".into()),
                ("Exit code", "0".into())
            ]
        );
        tool.session = Address::new("opencode", "s").unwrap();
        tool.detail = Some(r#"{"input":{"path":"lib.rs"},"error":"denied"}"#.into());
        assert_eq!(summary(&tool, None), "Command · lib.rs");
        assert_eq!(parts(&tool, None)[1], ("Error", "denied".into()));
        tool.detail = Some(r#"{"questions":[{"question":"Which format?","options":[]}]}"#.into());
        assert_eq!(summary(&tool, None), "Command · Which format?");
        tool.name = "mcp__tracker__list_issues".into();
        tool.detail = Some(r#"{"limit":5}"#.into());
        assert_eq!(summary(&tool, None), "tracker · list_issues");
        tool.truncated = true;
        tool.detail = Some("{partial".into());
        assert_eq!(parts(&tool, None), [("Partial detail", "{partial".into())]);
    }
}

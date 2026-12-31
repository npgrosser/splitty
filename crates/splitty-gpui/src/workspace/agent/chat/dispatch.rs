//! Outgoing peer messages are a view of tool activity in this conversation.
//! They never become prompts, delivery receipts for drafts or terminal routes.
mod command;

use super::*;
use agentctl_protocol::ActivityKind;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Unconfirmed,
    Failed,
    Interrupted,
    Queued,
    Sent,
    Delivered,
}

pub(in crate::workspace::agent) struct Message {
    pub(super) to: String,
    body: Option<String>,
    state: State,
}

fn block_text(value: &Value) -> Option<&str> {
    if let Some(text) = value.as_str() {
        return Some(text);
    }
    let [block] = value.as_array()?.as_slice() else {
        return None;
    };
    (block["type"] == "text").then(|| block["text"].as_str())?
}

/// Claude can return one text block around the tool's JSON or plain output.
fn result_text(raw: &str) -> Option<String> {
    if !raw.trim_start().starts_with('[') {
        return Some(raw.to_owned());
    }
    let blocks = serde_json::from_str::<Value>(raw).ok()?;
    block_text(&blocks).map(str::to_owned)
}

fn claude(input: &Value, output: Option<&str>) -> Option<Message> {
    // Structured shutdown and permission requests also use SendMessage.
    if input.get("type").is_some() && input["type"] != "message" {
        return None;
    }
    let (to, text) = match input.get("to") {
        Some(to) => (to.as_str()?, input["message"].as_str()?),
        None => (input["recipient"].as_str()?, input["content"].as_str()?),
    };
    let result = output.and_then(|s| serde_json::from_str::<Value>(s).ok());
    let state = match result.and_then(|v| v["success"].as_bool()) {
        Some(true) => State::Sent,
        Some(false) => State::Failed,
        None => State::Unconfirmed,
    };
    Some(Message {
        to: to.into(),
        body: Some(text.into()),
        state,
    })
}

fn shell(line: &str, output: Option<&str>) -> Option<Message> {
    let cmd = command::parse(line)?;
    let receipt = output.and_then(|s| cmd.receipt(s));
    let (to, state) = match receipt {
        Some((to, state)) => (to.to_string(), state),
        None => (cmd.to, State::Unconfirmed),
    };
    Some(Message {
        to,
        body: cmd.message,
        state,
    })
}

fn message(tool: &Activity, input: Option<&Activity>) -> Option<Message> {
    let call = input.unwrap_or(tool);
    if input.is_some() && (tool.kind != ActivityKind::ToolResult || call.session != tool.session) {
        return None;
    }
    if call.kind != ActivityKind::ToolCall || call.truncated {
        return None;
    }
    let raw = call.detail.as_deref()?;
    let kind = (call.session.backend(), call.name.as_str());
    if !matches!(kind, ("claude", "SendMessage") | ("codex", "Agent message"))
        && !raw.contains("agentctl")
    {
        return None;
    }
    let args = serde_json::from_str::<Value>(raw).ok()?;
    let complete = tool.status == ActivityStatus::Completed && !tool.truncated;
    let claude_result = || {
        (complete && tool.kind == ActivityKind::ToolResult)
            .then(|| result_text(tool.detail.as_deref()?))?
    };
    let mut m = match kind {
        ("claude", "SendMessage") => claude(&args, claude_result().as_deref())?,
        ("codex", "Agent message")
            if matches!(
                args["tool"].as_str(),
                Some("sendMessage" | "sendInput" | "followupTask")
            ) =>
        {
            Message {
                to: args["to"].as_str()?.into(),
                body: args["message"].as_str().map(str::to_owned),
                state: if complete {
                    State::Sent
                } else {
                    State::Unconfirmed
                },
            }
        }
        ("claude", "Bash") => shell(args["command"].as_str()?, claude_result().as_deref())?,
        ("codex", "Command") => {
            let code = args["exit_code"].as_i64();
            let mut m = shell(
                args["command"].as_str()?,
                args["output"]
                    .as_str()
                    .filter(|_| complete && code == Some(0)),
            )?;
            if code.is_some_and(|c| c != 0) {
                m.state = State::Failed;
            }
            m
        }
        ("opencode", "bash" | "shell") => {
            let mut m = shell(
                args["input"]["command"].as_str()?,
                block_text(&args["content"]).filter(|_| complete),
            )?;
            if !args["error"].is_null() {
                m.state = State::Failed;
            }
            m
        }
        // DONE describes the planner step. There is no paired command result.
        ("agy", "run_command" | "bash") => {
            let line = args["CommandLine"]
                .as_str()
                .or_else(|| args["command"].as_str())?;
            shell(line, None)?
        }
        _ => return None,
    };
    if m.to.trim().is_empty() || m.to.chars().any(char::is_control) {
        return None;
    }
    match tool.status {
        ActivityStatus::Failed => m.state = State::Failed,
        ActivityStatus::Interrupted => m.state = State::Interrupted,
        _ => {}
    }
    Some(m)
}

pub(in crate::workspace::agent) fn messages(frame: &Frame) -> HashMap<String, Message> {
    frame
        .tools
        .iter()
        .filter(|tool| Some(&tool.session) == frame.address())
        .filter_map(|tool| {
            let input = frame.tool_inputs.get(&tool.id);
            let m = message(tool, input)?;
            Some((tool.id.clone(), m))
        })
        .collect()
}

impl Panel {
    pub(super) fn dispatch(
        &self,
        tool: &Activity,
        message: &Message,
        cx: &mut Context<Self>,
    ) -> Div {
        // A paired result takes the call's place and has a different record ID.
        let call = self.frame.tool_inputs.get(&tool.id).unwrap_or(tool);
        let key = format!("outgoing-{}", call.id);
        let open = self.expanded.contains(&key);
        let target = match call.name.as_str() {
            "SendMessage" | "Agent message" => self
                .subagent_by_id(&message.to)
                .filter(|s| s.can_read && s.address != call.session),
            _ => None,
        };
        let name =
            target
                .map(activity::name)
                .unwrap_or_else(|| match message.to.strip_prefix("uds:") {
                    Some(path) => path.rsplit('/').next().unwrap_or(path),
                    None => &message.to,
                });
        let (status, color) = match message.state {
            State::Unconfirmed => ("Unconfirmed", cx.theme().muted_foreground),
            State::Failed => ("Call failed", cx.theme().danger),
            State::Interrupted => ("Interrupted", cx.theme().warning),
            State::Queued => ("Queued", cx.theme().muted_foreground),
            State::Sent => ("Sent", cx.theme().success),
            State::Delivered => ("Delivered", cx.theme().success),
        };
        let toggle = key.clone();
        let mut header = row()
            .gap_2()
            .pl_1()
            .child(
                Icon::new(IconName::ArrowRight)
                    .size(chrome_rems(15.))
                    .text_color(cx.theme().info),
            )
            .child(
                Button::new(SharedString::from(key.clone()))
                    .ghost()
                    .xsmall()
                    .min_w_0()
                    .flex_shrink(1.)
                    .icon(Icon::new(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    }))
                    .label(format!(
                        "Message to {}",
                        activity::shortened(name, if self.compact { 16 } else { 42 })
                    ))
                    .tooltip(format!("Message to {}", message.to))
                    .accessibility_label(format!("Toggle message to {name}, {status}"))
                    .debug_selector(|| format!("agent-{key}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.expanded.remove(&toggle) {
                            this.expanded.insert(toggle.clone());
                        }
                        cx.notify();
                    })),
            )
            .child(
                caption(cx)
                    .flex_none()
                    .text_color(color)
                    .debug_selector(|| format!("agent-outgoing-{status}"))
                    .child(status),
            );
        if let Some(agent) = target {
            let address = agent.address.clone();
            let id = message.to.clone();
            header = header.child(
                Button::new(SharedString::from(format!("recipient-{}", call.id)))
                    .xsmall()
                    .ghost()
                    .label("Open")
                    .tooltip("Open subagent history")
                    .accessibility_label(format!("Open history of {name}"))
                    .debug_selector(|| "agent-recipient".into())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this
                            .subagent_by_id(&id)
                            .is_some_and(|s| s.can_read && s.address == address)
                        {
                            this.open_subagent(address.clone(), cx);
                        }
                    })),
            );
        }
        let section = column().gap_1().mb_2().child(header);
        if !open {
            return section;
        }
        let body = match &message.body {
            Some(text) => tools::detail(key, "Message", text.clone(), cx),
            None => caption(cx).child("Message text unavailable in this history"),
        };
        section.child(
            column()
                .gap_1()
                .ml_3()
                .border_l_1()
                .border_color(cx.theme().border)
                .pl_6()
                .child(body)
                .child(self.inspect_tool(tool, false, cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{message, Activity, ActivityKind, ActivityStatus, Address, State, Value};
    use serde_json::json;

    const ID: &str = "0195523a-d837-78aa-99a6-66a13f771993";

    fn call(cli: &str, name: &str, args: Value) -> Activity {
        let mut call = Activity::new(
            "call",
            Address::new(cli, "source").unwrap(),
            ActivityKind::ToolCall,
            ActivityStatus::Completed,
            name,
        )
        .with_detail(args.to_string());
        call.call_id = Some("native".into());
        call
    }

    fn result(input: &Activity, text: &str) -> Activity {
        let mut result = input.clone();
        result.kind = ActivityKind::ToolResult;
        result.id = "result".into();
        result.with_detail(json!([{"type":"text","text":text}]).to_string())
    }

    #[test]
    fn native_messages_need_a_result_from_the_right_tool() {
        let text = "<command-name>example</command-name>\nHello";
        let mut input = call(
            "claude",
            "SendMessage",
            json!({
                "to":"agent", "type":"message", "message":text, "summary":"brief"
            }),
        );
        input.status = ActivityStatus::Started;
        let pending = message(&input, None).unwrap();
        assert_eq!(pending.state, State::Unconfirmed);
        assert_eq!(pending.body.as_deref(), Some(text));
        for (output, state) in [
            (r#"{"success":true}"#, State::Sent),
            (r#"{"success":false}"#, State::Failed),
            ("sent", State::Unconfirmed),
        ] {
            let mut tool = result(&input, output);
            tool.status = ActivityStatus::Completed;
            assert_eq!(message(&tool, Some(&input)).unwrap().state, state);
            assert!(message(&tool, None).is_none());
            tool.truncated = true;
            assert_eq!(
                message(&tool, Some(&input)).unwrap().state,
                State::Unconfirmed
            );
            tool.status = ActivityStatus::Failed;
            assert_eq!(message(&tool, Some(&input)).unwrap().state, State::Failed);
        }
        let legacy = call(
            "claude",
            "SendMessage",
            json!({"recipient":"agent", "type":"message", "content":"Work"}),
        );
        assert_eq!(
            message(&legacy, None).unwrap().body.as_deref(),
            Some("Work")
        );
        let mut unrelated = result(&legacy, r#"{"success":true}"#);
        unrelated.session = Address::new("claude", "elsewhere").unwrap();
        assert!(message(&unrelated, Some(&legacy)).is_none());
        let other = call(
            "claude",
            "SendMessage",
            json!({"type":"shutdown_request", "to":"a", "message":"stop"}),
        );
        assert!(message(&other, None).is_none());
        let mut codex = call(
            "codex",
            "Agent message",
            json!({"tool":"sendInput","to":"thread","message":text}),
        );
        assert_eq!(message(&codex, None).unwrap().state, State::Sent);
        codex.status = ActivityStatus::Interrupted;
        assert_eq!(message(&codex, None).unwrap().state, State::Interrupted);
        codex.truncated = true;
        assert!(message(&codex, None).is_none());
    }

    #[test]
    fn a_send_in_each_shell_uses_only_the_recorded_evidence() {
        let line =
            format!("agentctl send claude:worker --in-reply-to {ID} 'Check this & that\nnext'");
        let output = format!("queued {ID} -> claude:worker\n");
        let claude = call("claude", "Bash", json!({"command":line}));
        let codex = call(
            "codex",
            "Command",
            json!({
                "command":shell_words::join(["/bin/zsh", "-lc", &format!("/bin/splitty {line}")]),"output":output,"exit_code":0
            }),
        );
        let open = call(
            "opencode",
            "bash",
            json!({
                "input":{"command":line}, "content":[{"type":"text","text":output}], "error":null
            }),
        );
        let mut failure = open.clone();
        failure.detail = Some(
            json!({
                "input":{"command":line}, "content":output, "error":"failed"
            })
            .to_string(),
        );
        assert_eq!(message(&failure, None).unwrap().state, State::Failed);
        let mut agy = call("agy", "run_command", json!({"CommandLine":line}));
        agy.status = ActivityStatus::Observed;
        for (tool, input, state) in [
            (result(&claude, &output), Some(&claude), State::Queued),
            (codex, None, State::Queued),
            (open, None, State::Queued),
            (agy, None, State::Unconfirmed),
        ] {
            let sent = message(&tool, input).unwrap();
            assert_eq!(sent.to, "claude:worker");
            assert_eq!(sent.body.as_deref(), Some("Check this & that\nnext"));
            assert_eq!(sent.state, state);
        }
    }

    #[test]
    fn receipts_do_not_come_from_arbitrary_command_output_or_examples() {
        let output = format!("accepted {ID} -> codex:one");
        let command = |line: &str, out: &str, code: i32| {
            let tool = call(
                "codex",
                "Command",
                json!({"command":line,"output":out,"exit_code":code}),
            );
            message(&tool, None)
        };
        for line in [
            "echo 'agentctl send codex:one example'",
            "echo 'splitty agentctl send codex:one example'",
            "splitty run -- agentctl send codex:one hi",
            "splitty ./agentctl send codex:one hi",
            "splitty agentctl send codex:one \"$MESSAGE\"",
            "splitty agentctl guide",
            "cat README | grep 'agentctl send'",
            "agentctl read codex:one",
            "agentctl send codex:one hi; echo ok",
            "agentctl send codex:one hi\npwd",
            "agentctl send codex:one --file",
            "agentctl send codex:one --help",
            "agentctl send codex:one \"$MESSAGE\"",
            "agentctl send codex:one $(cat body)",
            "agentctl send codex:one 'broken",
            "agentctl send codex:one --stdin extra",
        ] {
            assert!(command(line, &output, 0).is_none(), "{line}");
        }
        let file = "agentctl send codex:one --receipt-file receipt --file body";
        let sent = command(file, &output, 0).unwrap();
        assert_eq!(sent.state, State::Sent);
        assert_eq!(sent.body, None);
        assert_eq!(command(file, &output, 1).unwrap().state, State::Failed);
        for out in [
            "",
            "accepted invalid -> codex:one",
            &output.replace("one", "two"),
            &format!("example\n{output}"),
        ] {
            assert_eq!(command(file, out, 0).unwrap().state, State::Unconfirmed);
        }
        let ask = "agentctl ask codex:one --stdin";
        assert_eq!(command(ask, &output, 0).unwrap().state, State::Unconfirmed);
        let bundled = command("splitty agentctl send codex:one --file notes", &output, 0).unwrap();
        assert_eq!(bundled.state, State::Sent);
        assert_eq!(bundled.body, None);
        let send = json!({"v":1,"message_id":ID,"to":"codex:one","delivery":"accepted","sent_at":"2026-01-01T00:00:00Z"});
        let line = "agentctl --json send codex:one \"abc\" --thread=notes";
        assert_eq!(
            command(line, &send.to_string(), 0).unwrap().state,
            State::Sent
        );
        let ask = "agentctl ask --json codex:one 'hello'";
        let reply = json!({"v":1,"message_id":ID,"to":"codex:one","delivery":"delivered","reply":{"text":"ok","outcome":"completed","entries":[]},"cursor":"cursor"});
        assert_eq!(
            command(ask, &reply.to_string(), 0).unwrap().state,
            State::Delivered
        );
        assert_eq!(
            command(&format!("splitty {ask}"), &reply.to_string(), 0)
                .unwrap()
                .state,
            State::Delivered
        );
    }
}

//! Conservative native activity projections. Never exports reasoning contents.
use super::util;
use agentctl_protocol::*;
use serde_json::Value;

#[cfg(any(feature = "claude", feature = "codex", feature = "agy"))]
fn detail(value: &Value) -> Option<String> {
    if value.is_null() {
        None
    } else {
        Some(
            value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string()),
        )
    }
}
#[cfg(any(feature = "codex", feature = "opencode"))]
fn status(value: &Value) -> ActivityStatus {
    match value.as_str() {
        Some("inProgress" | "running" | "pending" | "streaming") => ActivityStatus::Started,
        Some("completed" | "success" | "DONE") => ActivityStatus::Completed,
        Some("failed" | "error" | "ERROR") => ActivityStatus::Failed,
        Some("interrupted" | "declined" | "CANCELLED") => ActivityStatus::Interrupted,
        _ => ActivityStatus::Observed,
    }
}

#[cfg(feature = "claude")]
pub(super) fn claude(value: &Value, session: &Session) -> Vec<Activity> {
    let Some(id) = value["uuid"].as_str() else {
        return vec![];
    };
    value["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, block)| {
            let (kind, state, name, body, call_id) = match block["type"].as_str()? {
                "tool_use" => (
                    ActivityKind::ToolCall,
                    ActivityStatus::Started,
                    block["name"].as_str().unwrap_or("Tool"),
                    detail(&block["input"]),
                    block["id"].as_str(),
                ),
                "tool_result" => (
                    ActivityKind::ToolResult,
                    if block["is_error"] == true {
                        ActivityStatus::Failed
                    } else {
                        ActivityStatus::Completed
                    },
                    "Tool result",
                    detail(&block["content"]),
                    block["tool_use_id"].as_str(),
                ),
                "thinking" | "redacted_thinking" => (
                    ActivityKind::Reasoning,
                    ActivityStatus::Observed,
                    "Reasoning",
                    None,
                    None,
                ),
                _ => return None,
            };
            let mut activity = Activity::new(
                format!("{id}:{index}"),
                session.address.clone(),
                kind,
                state,
                name,
            );
            activity.call_id = call_id.map(str::to_owned);
            activity.at = util::timestamp(&value["timestamp"]);
            if let Some(body) = body {
                activity = activity.with_detail(body);
            }
            Some(activity)
        })
        .collect()
}

#[cfg(feature = "codex")]
pub(super) fn codex(item: &Value, turn: &Value, session: &Session) -> Vec<Activity> {
    let Some(id) = item["id"].as_str() else {
        return vec![];
    };
    let Some(kind) = item["type"].as_str() else {
        return vec![];
    };
    let (activity_kind, name, body) = match kind {
        "reasoning" => (ActivityKind::Reasoning, "Reasoning", None),
        "commandExecution" => (ActivityKind::ToolCall, "Command", Some(serde_json::json!({
            "command": item["command"], "output": item["aggregatedOutput"], "exit_code": item["exitCode"]
        }).to_string())),
        // A message to an existing agent belongs to the sender's history.
        // agentsStates can contain other threads' answers. Keep it out.
        "collabAgentToolCall" if item["senderThreadId"] == session.id
            && matches!(item["tool"].as_str(), Some("sendMessage" | "sendInput" | "followupTask")) =>
        {
            let Some([Value::String(to)]) = item["receiverThreadIds"].as_array().map(Vec::as_slice) else {
                return vec![];
            };
            if to.is_empty() || to == &session.id {
                return vec![];
            }
            (ActivityKind::ToolCall, "Agent message", Some(serde_json::json!({
                "tool": item["tool"], "to": to, "message": item["prompt"].as_str()
            }).to_string()))
        }
        "mcpToolCall" => (ActivityKind::ToolCall, item["tool"].as_str().unwrap_or("MCP tool"), Some(serde_json::json!({
            "server": item["server"], "arguments": item["arguments"], "result": item["result"], "error": item["error"]
        }).to_string())),
        "dynamicToolCall" => (ActivityKind::ToolCall, item["tool"].as_str().unwrap_or("Tool"), detail(&item["arguments"])),
        "fileChange" => (ActivityKind::ToolCall, "File change", detail(&item["changes"])),
        "webSearch" => (ActivityKind::ToolCall, "Web search", detail(&item["query"])),
        _ => return vec![],
    };
    let state = if activity_kind == ActivityKind::Reasoning {
        ActivityStatus::Observed
    } else {
        status(&item["status"])
    };
    let mut activity = Activity::new(id, session.address.clone(), activity_kind, state, name);
    activity.call_id = Some(id.into());
    activity.turn_id = turn["id"].as_str().map(str::to_owned);
    activity.at = util::timestamp(&item["completedAtMs"]);
    if let Some(body) = body {
        activity = activity.with_detail(body);
    }
    vec![activity]
}

#[cfg(feature = "opencode")]
pub(super) fn opencode(message: &Value, session: &Session) -> Vec<Activity> {
    let Some(id) = message["id"].as_str() else {
        return vec![];
    };
    message["content"].as_array().into_iter().flatten().enumerate().filter_map(|(index, block)| {
        let (kind, state, name, body) = match block["type"].as_str()? {
            "reasoning" => (ActivityKind::Reasoning, ActivityStatus::Observed, "Reasoning", None),
            // OpenCode 2.x Session.Message.Assistant.Tool, not the provider's
            // tool-call delta or the older 1.x part protocol.
            "tool" => (ActivityKind::ToolCall, status(&block["state"]["status"]),
                block["name"].as_str().unwrap_or("Tool"), Some(serde_json::json!({
                    "input": block["state"]["input"], "content": block["state"]["content"], "error": block["state"]["error"]
                }).to_string())),
            _ => return None,
        };
        let mut activity = Activity::new(format!("{id}:{index}"), session.address.clone(), kind, state, name);
        activity.call_id = block["id"].as_str().map(str::to_owned);
        activity.at = util::timestamp(&block["time"]["completed"]).or_else(|| util::timestamp(&block["time"]["created"]))
            .or_else(|| util::timestamp(&message["time"]["created"]));
        if let Some(body) = body { activity = activity.with_detail(body); }
        Some(activity)
    }).collect()
}

#[cfg(feature = "agy")]
pub(super) fn agy(value: &Value, session: &Session) -> Vec<Activity> {
    let Some(step) = value["step_index"].as_u64() else {
        return vec![];
    };
    let mut activities = vec![];
    for (index, call) in value["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let name = call["name"]
            .as_str()
            .or_else(|| call["function"]["name"].as_str())
            .unwrap_or("Tool");
        let mut activity = Activity::new(
            format!("step-{step}:tool-{index}"),
            session.address.clone(),
            ActivityKind::ToolCall,
            ActivityStatus::Observed,
            name,
        );
        activity.call_id = call["id"].as_str().map(str::to_owned);
        activity.at = util::timestamp(&value["created_at"]);
        if let Some(body) = detail(&call["args"])
            .or_else(|| detail(&call["arguments"]))
            .or_else(|| detail(&call["function"]["arguments"]))
        {
            activity = activity.with_detail(body);
        }
        activities.push(activity);
    }
    activities
}

#[cfg(test)]
mod tests {
    use super::*;
    fn session(kind: &str) -> Session {
        Session::new(
            Address::new(kind, "test").unwrap(),
            SessionState::new(Status::Unknown),
        )
    }

    #[cfg(feature = "claude")]
    #[test]
    fn claude_pairs_results_and_never_exports_thinking_or_signatures() {
        let value = serde_json::json!({"uuid":"message", "message":{"content":[
            {"type":"thinking","thinking":"PRIVATE","signature":"PRIVATE"},
            {"type":"tool_use","id":"call","name":"Bash","input":{"command":"pwd"}},
            {"type":"tool_result","tool_use_id":"call","content":"denied","is_error":true}
        ]}});
        let rows = claude(&value, &session("claude"));
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].call_id, rows[2].call_id);
        assert_eq!(rows[2].status, ActivityStatus::Failed);
        assert!(!serde_json::to_string(&rows).unwrap().contains("PRIVATE"));
    }
    #[cfg(feature = "opencode")]
    #[test]
    fn opencode_v2_tool_state_preserves_input_result_and_native_identity() {
        let value = serde_json::json!({"id":"m", "content":[{"type":"tool","id":"call","name":"shell","time":{"created":1793920000000i64},
            "state":{"status":"error","input":{"command":"pwd"},"error":{"message":"denied"}}},
            {"type":"reasoning","text":"PRIVATE"}]});
        let rows = opencode(&value, &session("opencode"));
        assert_eq!(rows[0].call_id.as_deref(), Some("call"));
        assert_eq!(rows[0].status, ActivityStatus::Failed);
        assert!(rows[0].detail.as_ref().unwrap().contains("denied"));
        assert!(rows[0].at.is_some());
        assert!(!serde_json::to_string(&rows).unwrap().contains("PRIVATE"));
    }
    #[cfg(feature = "agy")]
    #[test]
    fn agy_planner_done_is_not_proof_of_tool_completion() {
        let value = serde_json::json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE",
            "created_at":"2026-11-06T00:00:00Z","tool_calls":[{"name":"view_file","args":{"path":"file"}}]});
        let rows = agy(&value, &session("agy"));
        assert_eq!(rows[0].status, ActivityStatus::Observed);
        assert!(rows[0].detail.as_ref().unwrap().contains("file"));
        assert!(rows[0].at.is_some());
    }
    #[cfg(feature = "codex")]
    #[test]
    fn codex_tools_report_native_outcome_without_exporting_reasoning() {
        let item = serde_json::json!({"id":"c","type":"commandExecution","command":"pwd","status":"completed","aggregatedOutput":"/tmp","exitCode":0});
        let rows = codex(&item, &serde_json::json!({"id":"turn"}), &session("codex"));
        assert_eq!(rows[0].status, ActivityStatus::Completed);
        assert_eq!(rows[0].turn_id.as_deref(), Some("turn"));
        let thought = serde_json::json!({"id":"r","type":"reasoning","content":["PRIVATE"],"summary":["PRIVATE"]});
        assert!(
            codex(&thought, &serde_json::json!({}), &session("codex"))[0]
                .detail
                .is_none()
        );
    }

    #[cfg(feature = "codex")]
    #[test]
    fn codex_messages_only_expose_the_senders_call() {
        use serde_json::json;
        let session = session("codex");
        let turn = json!({"id":"turn"});
        let mut item = json!({
            "id":"call", "type":"collabAgentToolCall", "status":"completed",
            "senderThreadId":"test", "receiverThreadIds":["child"], "prompt":"Check this",
            "agentsStates":{"child":{"message":"PRIVATE"}}, "reasoningEffort":"PRIVATE"
        });
        for tool in ["sendInput", "followupTask", "sendMessage"] {
            item["tool"] = json!(tool);
            let rows = codex(&item, &turn, &session);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].name, "Agent message");
            assert_eq!(rows[0].status, ActivityStatus::Completed);
            assert_eq!(rows[0].call_id.as_deref(), Some("call"));
            let detail: Value = serde_json::from_str(rows[0].detail.as_ref().unwrap()).unwrap();
            assert_eq!(
                detail,
                json!({"tool":tool,"to":"child","message":"Check this"})
            );
        }
        item["status"] = json!("failed");
        assert_eq!(
            codex(&item, &turn, &session)[0].status,
            ActivityStatus::Failed
        );
        for (field, value) in [
            ("tool", json!("spawnAgent")),
            ("tool", json!("wait")),
            ("senderThreadId", json!("another")),
            ("receiverThreadIds", json!([])),
            ("receiverThreadIds", json!(["test"])),
            ("receiverThreadIds", json!(["child", "other"])),
        ] {
            let mut other = item.clone();
            other[field] = value;
            assert!(codex(&other, &turn, &session).is_empty());
        }
    }
}

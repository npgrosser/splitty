use super::*;

pub(super) const CHAT: Provider = Provider {
    name: "Codex",
    commands: &[
        ("/model", "Choose model and reasoning effort"),
        ("/status", "Show session, context and limits"),
        (
            "/goal",
            "Start Persistent mode where supported, or manage a saved goal",
        ),
        ("/persistent", "Toggle Persistent mode where supported"),
        ("/agents", "Open the agent command center"),
        ("/subagents", "Switch between subagents"),
        ("/ps", "Inspect background terminals"),
        ("/permissions", "Review sandbox and approval settings"),
        ("/skills", "Browse available skills"),
        ("/resume", "Resume a thread"),
        ("/plan", "Switch to planning"),
        ("/review", "Review changes"),
        ("/diff", "Inspect workspace changes"),
        ("/compact", "Summarize earlier messages"),
        ("/new", "Start a new thread"),
        ("/approve", "Retry a recent automatic denial once"),
        ("/apps", "Manage apps"),
        ("/archive", "Archive this session"),
        ("/btw", "Ask a side question"),
        ("/cd", "Change the working directory"),
        ("/clear", "Clear the terminal and start a new thread"),
        ("/config", "Configure Codex"),
        ("/copy", "Copy the last answer"),
        ("/daemon", "Manage the background service"),
        ("/debug-config", "Show where settings come from"),
        ("/delete", "Permanently delete this session"),
        ("/exit", "Exit Codex (also /quit)"),
        ("/experimental", "Toggle experimental features"),
        ("/export", "Export the conversation as Markdown"),
        ("/feedback", "Send feedback and logs"),
        ("/fork", "Fork this thread"),
        ("/hooks", "Inspect and manage hooks"),
        ("/ide", "Include context from your IDE"),
        ("/import", "Import a setup from Claude Code"),
        ("/init", "Create an AGENTS.md for the project"),
        ("/keymap", "Change keyboard shortcuts"),
        ("/logout", "Sign out"),
        ("/mcp", "List MCP tools"),
        ("/memories", "Configure memories"),
        ("/mention", "Mention a file"),
        ("/pets", "Choose or hide the terminal pet"),
        ("/plugins", "Browse plugins"),
        ("/presets", "Run or save reusable prompts"),
        ("/pwd", "Show the working directory"),
        ("/raw", "Toggle raw scrollback for copying"),
        ("/rc", "Manage remote control"),
        ("/recap", "Summarize the conversation so far"),
        ("/rename", "Rename this thread"),
        ("/side", "Start a side conversation"),
        ("/statusline", "Configure the status line"),
        ("/stop", "Stop all background terminals"),
        ("/theme", "Choose a syntax theme"),
        ("/title", "Configure the terminal title"),
        ("/tui", "Choose the terminal mode for the next start"),
        ("/usage", "Inspect account usage"),
        ("/vim", "Toggle Vim mode"),
        ("/voice", "Start or stop voice"),
        ("/warnings", "Review warnings"),
        ("/worktree", "Continue in a new worktree"),
    ],
    shortcuts: &["/ps", "/agents", "/model", "/status", "/permissions"],
    settings: &[Setting {
        command: "/model",
        description: "Reasoning effort",
        prefix: "--reasoning=",
        values: &["low", "medium", "high", "xhigh"],
        catalog: true,
    }],
    sessions: true,
    permissions: "Approval",
    record,
    lifetime,
    draft_hint,
    effort_mode: Some(("persistent", "∞ Persistent")),
    ..DEFAULT
};

fn lifetime(s: &Session) -> Option<(bool, &'static str)> {
    // The service answers for the threads that it runs itself.
    (s.state.source == Some(StateSource::Direct) && s.state.stale != Some(true)).then_some((
        true,
        "Runs in the service of Codex. A reply in progress is finished when you close \
         this tab or quit Splitty, and you can resume the thread.",
    ))
}

fn draft_hint(draft: &str) -> Option<&'static str> {
    let mut parts = draft.split_whitespace();
    if parts.next()? != "/goal" {
        return None;
    }
    match parts.next() {
        Some("clear" | "edit" | "pause" | "resume") if parts.next().is_none() => None,
        None => Some("For Persistent mode, send /goal by itself, then send your task."),
        Some(_) => Some("Where Persistent is available, /goal with text sends a regular message. Send /goal by itself first, then your task."),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Reply {
    question: String,
    answer: String,
    question_item_id: String,
}

// The transcript records all answers to one request in a single user message.
// Keep examples, unrecognized formats and incomplete replies intact.
fn answers(text: &str) -> Option<String> {
    let json = text
        .trim()
        .strip_prefix("<send_user_message_question_reply>")?
        .strip_suffix("</send_user_message_question_reply>")?;
    let replies: Vec<Reply> = serde_json::from_str(json).ok()?;
    if replies.is_empty()
        || replies.iter().any(|r| {
            r.question.trim().is_empty()
                || r.answer.trim().is_empty()
                || r.question_item_id.trim().is_empty()
        })
    {
        return None;
    }
    if replies.len() == 1 {
        return Some(replies.into_iter().next()?.answer);
    }
    Some(
        replies
            .into_iter()
            .map(|r| format!("{}\n{}", r.question, r.answer))
            .collect::<Vec<_>>()
            .join("\n\n"),
    )
}

// Codex wraps literal input, which can include examples of the closing
// tags. Only the enclosing pair belongs to the provider.
fn delegation(text: &str) -> Option<Record<'_>> {
    let payload = text
        .trim()
        .strip_prefix("<codex_delegation>")?
        .strip_suffix("</codex_delegation>")?
        .trim();
    let (source, input) = payload
        .strip_prefix("<source_thread_id>")?
        .split_once("</source_thread_id>")?;
    uuid::Uuid::try_parse(source).ok()?;
    let body = input
        .trim()
        .strip_prefix("<input>")?
        .strip_suffix("</input>")?;
    (!body.trim().is_empty()).then_some(Record::FromSession(source, body))
}

fn record(entry: &Entry) -> Record<'_> {
    if entry.author.kind == AuthorKind::Peer {
        return delegation(&entry.text).unwrap_or(Record::Message);
    }
    if entry.role == Some(ConversationRole::User) && entry.author.kind == AuthorKind::Unknown {
        if let Some(text) = answers(&entry.text) {
            return Record::Prompt(text);
        }
    }
    Record::Message
}

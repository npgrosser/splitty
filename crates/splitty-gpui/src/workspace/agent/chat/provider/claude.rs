use super::*;

pub(super) const CHAT: Provider = Provider {
    name: "Claude Code",
    commands: &[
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
    shortcuts: &["/tasks", "/model", "/effort", "/context", "/permissions"],
    settings: &[
        Setting {
            command: "/model",
            description: "Model",
            prefix: "",
            values: &["default", "opus", "sonnet", "haiku", "fable"],
            catalog: false,
        },
        Setting {
            command: "/effort",
            description: "Reasoning effort",
            prefix: "",
            values: &["auto", "low", "medium", "high", "xhigh", "max"],
            catalog: false,
        },
    ],
    sessions: true,
    input: pastes,
    record,
    lifetime,
    ..DEFAULT
};

fn lifetime(s: &Session) -> Option<(bool, &'static str)> {
    match s.ext.get("kind")?.as_str()? {
        "background" => Some((
            true,
            "Runs in the background service of the agent. It goes on when you close this tab or \
             quit Splitty, and you can open it again from its session list.",
        )),
        "interactive" => Some((
            false,
            "Runs in this terminal and ends with it. /background lets it go on without.",
        )),
        _ => None,
    }
}

// Only unwrap exact, paired Claude CLI paste boundaries. Never interpret
// arbitrary tags, partial records or examples in assistant output.
fn pastes(text: &str) -> std::borrow::Cow<'_, str> {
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

fn between<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(&format!("<{tag}>"))?;
    rest.split_once(&format!("</{tag}>"))
        .map(|(inner, _)| inner)
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
    rest.split_once('"').map(|(value, _)| value)
}

/// Drop colors and other terminal sequences.
fn plain(text: &str) -> String {
    let mut clean = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            clean.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            chars.by_ref().find(|c| ('@'..='~').contains(c));
        }
    }
    clean.trim().to_owned()
}

fn output(parts: &[Option<&str>]) -> Record<'static> {
    let text = parts.iter().flatten().map(|part| plain(part));
    let text = text
        .filter(|part| !part.is_empty() && part != "(no content)")
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        Record::Hidden
    } else {
        Record::Output(text)
    }
}

fn record(entry: &Entry) -> Record<'_> {
    let text = entry.text.trim();
    if !text.starts_with('<') {
        return Record::Message;
    }
    if entry.author.kind == AuthorKind::Peer {
        for tag in ["cross-session-message", "agent-message"] {
            let body = text
                .strip_prefix(&format!("<{tag}"))
                .and_then(|rest| rest.strip_suffix(&format!("</{tag}>")));
            if let Some((head, body)) = body.and_then(|rest| rest.split_once('>')) {
                // An agent of the same session is looked up by its ID.
                let names = match tag {
                    "agent-message" => ["from", "from-name"],
                    _ => ["from-name", "from"],
                };
                let name = names.iter().find_map(|name| attribute(head, name));
                let name = name.unwrap_or("Another agent");
                return if tag == "agent-message" {
                    Record::FromAgent(name, body.trim())
                } else {
                    Record::From(name, body.trim())
                };
            }
        }
        return Record::Message;
    }
    let starts = |tag: &str| text.starts_with(&format!("<{tag}>"));
    if starts("command-name") || starts("command-message") {
        let name = between(text, "command-name").unwrap_or_default().trim();
        let args = between(text, "command-args").unwrap_or_default().trim();
        if name.is_empty() {
            return Record::Message;
        }
        let line = format!("{name} {args}").trim_end().to_owned();
        return if entry.author.kind == AuthorKind::Human {
            Record::Prompt(line)
        } else {
            Record::Command(line)
        };
    }
    if starts("local-command-caveat") {
        return Record::Hidden;
    }
    if starts("local-command-stdout") || starts("local-command-stderr") {
        return output(&[
            between(text, "local-command-stdout"),
            between(text, "local-command-stderr"),
        ]);
    }
    if starts("bash-input") {
        let line = between(text, "bash-input").unwrap_or_default();
        return Record::Command(format!("! {}", line.trim()));
    }
    if starts("bash-stdout") || starts("bash-stderr") {
        return output(&[between(text, "bash-stdout"), between(text, "bash-stderr")]);
    }
    Record::Message
}

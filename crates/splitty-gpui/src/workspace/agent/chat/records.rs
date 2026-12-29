//! Claude Code keeps commands, their output and the wrappers around messages
//! of other agents in the same list as messages. Tell them apart, so the chat
//! shows what a person would see in the terminal.
use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Record<'a> {
    Message,
    /// A prompt that a command or skill expands to.
    Prompt(String),
    /// Name and text of another session's message.
    From(&'a str, &'a str),
    /// Name or ID and text of a message of an agent in the same session.
    FromAgent(&'a str, &'a str),
    Command(String),
    Output(String),
    Hidden,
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

pub(super) fn record(entry: &Entry) -> Record<'_> {
    if let Some(envelope) = &entry.envelope {
        return Record::From(&envelope.from, &entry.text);
    }
    let text = entry.text.trim();
    if entry.session.backend() != "claude" || !entry.is_user_input() || !text.starts_with('<') {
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

#[cfg(test)]
mod tests {
    use super::{record, Address, AuthorKind, Entry, Record};
    use agentctl_protocol::{Author, ConversationRole};

    fn entry(backend: &str, kind: AuthorKind, text: &str) -> Entry {
        let address = Address::new(backend, "s").unwrap();
        let mut entry = Entry::new("e", address, Author::new(kind, false), text);
        entry.role = Some(ConversationRole::User);
        entry
    }

    #[test]
    fn commands_and_their_output_are_not_messages() {
        let claude = |text: &str| entry("claude", AuthorKind::Unknown, text);
        let command = claude(
            "<command-name>/model</command-name>\n  <command-message>model</command-message>\n  <command-args>opus</command-args>",
        );
        assert_eq!(record(&command), Record::Command("/model opus".into()));
        let shown = claude(
            "<local-command-stdout>Set model to \u{1b}[1mOpus\u{1b}[22m</local-command-stdout>",
        );
        assert_eq!(record(&shown), Record::Output("Set model to Opus".into()));
        for nothing in [
            "<local-command-stdout>(no content)</local-command-stdout>",
            "<local-command-stdout></local-command-stdout>",
            "<local-command-caveat>The command below was run</local-command-caveat>",
        ] {
            assert_eq!(record(&claude(nothing)), Record::Hidden, "{nothing}");
        }
        let shell = claude("<bash-input>ls</bash-input>");
        assert_eq!(record(&shell), Record::Command("! ls".into()));
        let both = claude("<bash-stdout>a.txt</bash-stdout><bash-stderr>denied</bash-stderr>");
        assert_eq!(record(&both), Record::Output("a.txt\ndenied".into()));
        // A skill reaches the model like any prompt.
        let skill = entry(
            "claude",
            AuthorKind::Human,
            "<command-message>review</command-message>\n<command-name>/review</command-name>\n<command-args>lib.rs</command-args>",
        );
        assert_eq!(record(&skill), Record::Prompt("/review lib.rs".into()));
    }

    #[test]
    fn messages_stay_what_their_author_wrote() {
        for backend in ["claude", "codex", "agy", "opencode"] {
            let text = "<local-command-caveat>example</local-command-caveat>";
            let mut relayed = entry(backend, AuthorKind::Peer, text);
            relayed.envelope = Some(agentctl_protocol::Envelope::new("msg", "sender"));
            assert_eq!(record(&relayed), Record::From("sender", text));
        }
        for text in [
            "hello",
            "<b>bold</b>",
            "Look at <command-name>x</command-name>",
        ] {
            let own = entry("claude", AuthorKind::Human, text);
            assert_eq!(record(&own), Record::Message, "{text}");
        }
        let other = entry(
            "codex",
            AuthorKind::Unknown,
            "<command-name>x</command-name>",
        );
        assert_eq!(record(&other), Record::Message);
        let peer = |text: &str| entry("claude", AuthorKind::Peer, text);
        let named = peer("<cross-session-message from=\"a1\" from-name=\"lead\">\nCheck <this>\n</cross-session-message>");
        assert_eq!(record(&named), Record::From("lead", "Check <this>"));
        let bare = peer("<agent-message from=\"worker\">done</agent-message>");
        assert_eq!(record(&bare), Record::FromAgent("worker", "done"));
        assert_eq!(
            record(&peer("<agent-message from=\"x\">cut off")),
            Record::Message
        );
    }
}

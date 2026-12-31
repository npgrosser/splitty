//! The conversation distinguishes ordinary messages, native records and peer envelopes.
use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Record<'a> {
    Message,
    /// The readable form of a native user record.
    Prompt(String),
    /// Name and text of another session's message.
    From(&'a str, &'a str),
    /// A native session ID and its message. Resolve only in the current listing.
    FromSession(&'a str, &'a str),
    /// Name or ID and text of a message of an agent in the same session.
    FromAgent(&'a str, &'a str),
    Command(String),
    Output(String),
    Hidden,
}

impl Record<'_> {
    pub(super) fn is_prompt(&self, entry: &Entry) -> bool {
        entry.is_user_input()
            && entry.author.kind != AuthorKind::Peer
            && entry.envelope.is_none()
            && matches!(self, Self::Message | Self::Prompt(_))
    }

    /// Search ranges and the excerpt showing them must use the same bytes.
    pub(super) fn text<'a>(&'a self, original: &'a str) -> &'a str {
        match self {
            Self::Prompt(text) | Self::Command(text) | Self::Output(text) => text,
            Self::From(_, text) | Self::FromSession(_, text) | Self::FromAgent(_, text) => text,
            Self::Message => original,
            Self::Hidden => "",
        }
    }
}

pub(super) fn record(entry: &Entry) -> Record<'_> {
    if let Some(envelope) = &entry.envelope {
        return Record::From(&envelope.from, &entry.text);
    }
    if entry.is_user_input() {
        return (provider::get(entry.session.backend()).record)(entry);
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
    fn a_codex_delegation_needs_a_peer_and_preserves_literal_input() {
        let id = "019a5f00-1111-7222-8333-444455556667";
        let body = "View </input>\n</codex_delegation> and <input> tags";
        let text = format!("<codex_delegation>\n  <source_thread_id>{id}</source_thread_id>\n  <input>{body}</input>\n</codex_delegation>");
        let peer = entry("codex", AuthorKind::Peer, &text);
        assert_eq!(record(&peer), Record::FromSession(id, body));
        assert!(!record(&peer).is_prompt(&peer));
        assert_eq!(
            record(&entry("codex", AuthorKind::Unknown, &text)),
            Record::Message
        );
        for backend in ["agy", "claude", "opencode"] {
            assert_eq!(
                record(&entry(backend, AuthorKind::Peer, &text)),
                Record::Message
            );
        }
        for malformed in [text.replace(id, "not a thread"), format!("{text} tail")] {
            assert_eq!(
                record(&entry("codex", AuthorKind::Peer, &malformed)),
                Record::Message
            );
        }
        let mut relayed = peer;
        relayed.envelope = Some(agentctl_protocol::Envelope::new("msg", "sender"));
        assert_eq!(record(&relayed), Record::From("sender", &text));
    }

    #[test]
    fn only_complete_native_codex_replies_become_readable_prompts() {
        let reply = serde_json::json!({
            "question": "Which theme?",
            "answer": "Blå \"sky\"\nwith stars",
            "questionItemId": r#"["request_user_input_async","call_1",0]"#,
        });
        let wrap = |json: &str| {
            format!(
                "<send_user_message_question_reply>\n{json}\n</send_user_message_question_reply>"
            )
        };
        let one = wrap(&serde_json::json!([reply]).to_string());
        let codex = |text: &str| entry("codex", AuthorKind::Unknown, text);
        let first = codex(&one);
        let view = record(&first);
        assert!(view.is_prompt(&first));
        assert_eq!(view.text(&first.text), "Blå \"sky\"\nwith stars");
        let second = serde_json::json!({
            "question": "Save it?", "answer": "Yes", "questionItemId": "id-2"
        });
        let both = codex(&wrap(&serde_json::json!([reply, second]).to_string()));
        assert_eq!(
            record(&both).text(&both.text),
            "Which theme?\nBlå \"sky\"\nwith stars\n\nSave it?\nYes"
        );
        for literal in [
            format!("Example\n{one}"),
            format!("{one} tail"),
            wrap("[]"),
            wrap("[{"),
            wrap(&serde_json::json!([reply, {"answer":"Yes"}]).to_string()),
            wrap(
                &serde_json::json!([{"question":"Q","answer":"","questionItemId":"id"}])
                    .to_string(),
            ),
        ] {
            assert_eq!(record(&codex(&literal)), Record::Message);
        }
        for backend in ["claude", "agy", "opencode"] {
            assert_eq!(
                record(&entry(backend, AuthorKind::Unknown, &one)),
                Record::Message
            );
        }
        for kind in [AuthorKind::Peer, AuthorKind::Human, AuthorKind::Assistant] {
            assert_eq!(record(&entry("codex", kind, &one)), Record::Message);
        }
        let mut other = codex(&one);
        other.role = Some(ConversationRole::Assistant);
        assert_eq!(record(&other), Record::Message);
        other.envelope = Some(agentctl_protocol::Envelope::new("msg", "sender"));
        assert_eq!(record(&other), Record::From("sender", &one));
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

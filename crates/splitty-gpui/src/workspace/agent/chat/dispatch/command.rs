//! A literal agentctl invocation recorded by a shell tool. Never evaluate a
//! command, follow a path or search a script for something that looks like a send.
use super::State;
use agentctl_protocol::{valid_message_id, Address, Delivery, MessageAskOutput, MessageSendOutput};
use regex::Regex;
use std::sync::LazyLock;

pub(super) struct Command {
    pub to: String,
    pub message: Option<String>,
    ask: bool,
    json: bool,
}

fn literal_words(command: &str) -> Option<Vec<String>> {
    // shell_words removes quoting but would also accept operators, comments
    // and expansions as literal arguments. Admit only simple words first.
    static LITERAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"\A(?:[a-zA-Z0-9_./%+=,:@ \t-]|\\(?s:.)|'[^']*'|"(?:[^"$\x60\\]|\\(?s:.))*")+\z"#,
        )
        .expect("literal shell words")
    });
    let command = command.trim_matches([' ', '\t', '\n']);
    LITERAL
        .is_match(command)
        .then(|| shell_words::split(command).ok())?
}

fn program(word: &str) -> &str {
    if word.starts_with('/') || word.starts_with("./") {
        word.rsplit('/').next().unwrap_or_default()
    } else {
        word
    }
}

pub(super) fn parse(line: &str) -> Option<Command> {
    let mut words = literal_words(line)?;
    // Codex can include the shell that ran the command.
    if let [shell, flag, script] = words.as_slice() {
        if matches!(program(shell), "sh" | "bash" | "zsh") && matches!(flag.as_str(), "-c" | "-lc")
        {
            words = literal_words(script)?;
        }
    }
    let mut words = words.into_iter().peekable();
    match program(&words.next()?) {
        "agentctl" => {}
        "splitty" if words.next()? == "agentctl" => {}
        _ => return None,
    }
    let mut json = words.next_if(|w| w == "--json").is_some();
    let ask = match words.next()?.as_str() {
        "send" => false,
        "ask" => true,
        _ => return None,
    };
    let mut args = Vec::new();
    let mut external = false;
    while let Some(word) = words.next() {
        let (key, value) = word
            .split_once('=')
            .map_or((word.as_str(), None), |(k, v)| (k, Some(v)));
        match key {
            "--" if value.is_none() => {
                args.extend(words);
                break;
            }
            "--json" if value.is_none() => json = true,
            "--resume" | "--no-envelope" | "--fail-on-blocked" if value.is_none() => {}
            "--stdin" if value.is_none() && !external => external = true,
            "--file" | "--thread" | "--if-busy" | "--receipt-file" | "--in-reply-to"
            | "--timeout" | "--delivery-timeout" => {
                if key == "--file" {
                    if external {
                        return None;
                    }
                    external = true;
                }
                if value.is_none() {
                    words.next().filter(|w| !w.starts_with('-'))?;
                }
            }
            _ if word.starts_with('-') => return None,
            _ => args.push(word),
        }
    }
    if args.len() != if external { 1 } else { 2 } {
        return None;
    }
    let mut args = args.into_iter();
    Some(Command {
        to: args.next()?,
        message: args.next(),
        ask,
        json,
    })
}

impl Command {
    // A successful plain ask prints only reply text. It can say anything,
    // including what looks like a send receipt.
    pub(super) fn receipt(&self, output: &str) -> Option<(Address, State)> {
        let (id, to, delivery) = match (self.ask, self.json) {
            (true, false) => return None,
            (true, true) => {
                let r = serde_json::from_str::<MessageAskOutput>(output).ok()?;
                (r.message_id, r.to, r.delivery)
            }
            (false, true) => {
                let r = serde_json::from_str::<MessageSendOutput>(output).ok()?;
                (r.message_id, r.to, r.delivery)
            }
            (false, false) => {
                let (delivery, rest) = output.trim().split_once(' ')?;
                let (id, to) = rest.split_once(" -> ")?;
                let state = match delivery {
                    "accepted" => Delivery::Accepted,
                    "queued" => Delivery::Queued,
                    "delivered" => Delivery::Delivered,
                    _ => return None,
                };
                (id.to_owned(), to.parse().ok()?, state)
            }
        };
        if !valid_message_id(&id) || (self.to != to.as_str() && self.to != to.id()) {
            return None;
        }
        let state = match delivery {
            Delivery::Accepted => State::Sent,
            Delivery::Queued => State::Queued,
            Delivery::Delivered => State::Delivered,
            _ => return None,
        };
        Some((to, state))
    }
}

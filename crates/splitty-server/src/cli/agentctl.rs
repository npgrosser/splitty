//! The messaging part of agentctl, local to the host running this CLI.
use super::display_cell;
use clap::{Args, Parser, Subcommand};
use libagentctl::protocol::{
    Address, AskIfBusy, ErrorCode, ErrorOutput, MessageAskInput, MessageSendInput, SendIfBusy,
    Session, SessionGetInput, SessionListInput,
};
use libagentctl::{AgentCtl, Error, Result};
use serde::Serialize;
use std::io::Read;
use std::path::PathBuf;

#[derive(Parser)]
pub struct Options {
    /// Print structured results.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the offline guide to messaging across different agent tools.
    Guide,
    /// List running sessions on this host and their full addresses.
    List {
        /// Limit discovery to these providers (repeatable).
        #[arg(long = "backend")]
        backends: Vec<String>,
        /// Match the exact working directory.
        #[arg(long)]
        cwd: Option<String>,
    },
    /// Show the detected caller's address, or external.
    Whoami,
    /// Show one session by its full address.
    Status { address: Address },
    /// Submit one message and print its receipt.
    #[command(
        override_usage = "splitty agentctl send [OPTIONS] <ADDRESS> <TEXT|--stdin|--file <FILE>>"
    )]
    Send {
        #[command(flatten)]
        message: Message,
        #[arg(long, default_value = "queue", value_parser = ["queue", "fail"])]
        if_busy: String,
    },
    /// Submit one message and wait for the responding turn.
    #[command(
        override_usage = "splitty agentctl ask [OPTIONS] <ADDRESS> <TEXT|--stdin|--file <FILE>>"
    )]
    Ask {
        #[command(flatten)]
        message: Message,
        #[arg(long, default_value = "wait", value_parser = ["wait", "queue", "fail"])]
        if_busy: String,
        /// How long to wait for readiness and for the response.
        #[arg(long, default_value = "10m", value_parser = duration_ms)]
        timeout: u64,
        /// How long to wait for evidence of delivery.
        #[arg(long, default_value = "30s", value_parser = duration_ms)]
        delivery_timeout: u64,
        /// Stop waiting if the recipient needs human input.
        #[arg(long)]
        fail_on_blocked: bool,
    },
}

#[derive(Args)]
struct Message {
    /// Full backend:id from the session list.
    address: Address,
    #[command(flatten)]
    body: Body,
    /// Message ID to reply to.
    #[arg(long)]
    in_reply_to: Option<String>,
    /// Optional conversation label.
    #[arg(long)]
    thread: Option<String>,
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct Body {
    /// Literal message, unless --stdin or --file supplies it.
    text: Option<String>,
    /// Read UTF-8 text from standard input.
    #[arg(long)]
    stdin: bool,
    /// Read UTF-8 text from a file.
    #[arg(long)]
    file: Option<PathBuf>,
}

impl Body {
    fn load(self) -> Result<String> {
        if let Some(text) = self.text {
            return Ok(text);
        }
        let input: Box<dyn Read> = if let Some(path) = self.file {
            Box::new(
                std::fs::File::open(path)
                    .map_err(|_| Error::new(ErrorCode::InvalidInput, "Cannot open message file"))?,
            )
        } else {
            Box::new(std::io::stdin().lock())
        };
        // Apply the standalone CLI's stdin bound to files as well.
        let mut input = input.take(16 * 1024 * 1024 + 1);
        let mut text = String::new();
        input
            .read_to_string(&mut text)
            .map_err(|_| Error::new(ErrorCode::InvalidInput, "Cannot read UTF-8 message"))?;
        if input.limit() == 0 {
            return Err(Error::new(
                ErrorCode::MessageTooLarge,
                "Message exceeds 16 MiB",
            ));
        }
        Ok(text)
    }
}

/// Milliseconds of a duration such as `30s`, `1.5h`, `1h 30m` or `2 hours`.
fn duration_ms(value: &str) -> std::result::Result<u64, String> {
    /// The text up to the first character that `belongs` refuses, and the rest.
    fn split(text: &str, belongs: impl Fn(char) -> bool) -> (&str, &str) {
        text.split_at(text.find(|c| !belongs(c)).unwrap_or(text.len()))
    }
    let mut rest = value.trim();
    if rest == "0" {
        return Ok(0);
    }
    let mut total = 0_u64;
    loop {
        let (number, after) = split(rest, |c| c.is_ascii_digit() || c == '.');
        let (unit, after) = split(after.trim_start(), char::is_alphabetic);
        let unit: u64 = match unit {
            "ms" | "msec" | "millis" => 1,
            "s" | "sec" | "secs" | "second" | "seconds" => 1_000,
            "m" | "min" | "mins" | "minute" | "minutes" => 60_000,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3_600_000,
            "d" | "day" | "days" => 86_400_000,
            _ => return Err("Give a number with ms, s, m, h or d, such as 30s or 10m".to_owned()),
        };
        let (whole, fraction) = number.split_once('.').unwrap_or((number, "0"));
        if whole.is_empty() || fraction.is_empty() || fraction.contains('.') {
            return Err(format!("{number:?} is not a number"));
        }
        // Digits beyond these are far below a millisecond, also of a day.
        let fraction = format!("{fraction:0<9.9}");
        let part = fraction.parse::<u64>().unwrap_or(0) * unit / 1_000_000_000;
        total = whole
            .parse::<u64>()
            .ok()
            .and_then(|whole| whole.checked_mul(unit)?.checked_add(part))
            .and_then(|milliseconds| total.checked_add(milliseconds))
            .ok_or("Duration is too long")?;
        rest = after.trim_start();
        if rest.is_empty() {
            return Ok(total);
        }
    }
}

fn session_line(session: &Session) -> String {
    format!(
        "{}\t{}\t{}\t{}",
        display_cell(session.address.as_str()),
        session.state.status,
        if session.can_receive {
            "can receive"
        } else {
            "read only"
        },
        display_cell(session.name.as_deref().unwrap_or_default())
    )
}

impl Options {
    pub fn is_guide(&self) -> bool {
        matches!(self.command, Command::Guide)
    }

    pub async fn run(self) -> i32 {
        let json = self.json;
        match self.execute(AgentCtl::discover).await {
            Ok(text) => {
                if !text.is_empty() {
                    println!("{text}");
                }
                0
            }
            Err(error) => {
                let code = error.code().exit_code();
                if json {
                    println!(
                        "{}",
                        serde_json::json!(ErrorOutput::new(error.into_protocol()))
                    );
                } else {
                    eprintln!("Error: {}", display_cell(&error.to_string()));
                    if error.as_protocol().request_sent {
                        eprintln!("The message may have been sent. Do not retry automatically.");
                    }
                }
                i32::from(code)
            }
        }
    }

    async fn execute(self, discover: impl AsyncFnOnce() -> Result<AgentCtl>) -> Result<String> {
        if self.is_guide() {
            let guide = include_str!("agentctl_guide.md").trim_end();
            return Ok(if self.json {
                serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"guide":guide}).to_string()
            } else {
                guide.to_owned()
            });
        }
        let ctl = discover().await?.with_exact_addresses();
        let json = self.json;
        match self.command {
            Command::Guide => unreachable!("offline guide handled before discovery"),
            Command::List { backends, cwd } => {
                let mut input = SessionListInput::default();
                input.backends = (!backends.is_empty()).then_some(backends);
                input.cwd = cwd;
                let output = ctl.list(input).await?;
                render(json, &output, || {
                    for backend in &output.backends {
                        if let Some(problem) = &backend.problem {
                            eprintln!("{}: {}", backend.backend, display_cell(&problem.message));
                        }
                    }
                    output
                        .sessions
                        .iter()
                        .map(session_line)
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            }
            Command::Whoami => {
                let output = ctl.self_get(Default::default()).await?;
                render(json, &output, || {
                    display_cell(
                        output
                            .info
                            .address
                            .as_ref()
                            .map_or("external", Address::as_str),
                    )
                })
            }
            Command::Status { address } => {
                let output = ctl.get(SessionGetInput::new(address)).await?;
                render(json, &output, || session_line(&output.session))
            }
            Command::Send { message, if_busy } => {
                let mut input = MessageSendInput::new(message.address, message.body.load()?);
                input.in_reply_to = message.in_reply_to;
                input.thread = message.thread;
                input.if_busy = Some(if if_busy == "fail" {
                    SendIfBusy::Fail
                } else {
                    SendIfBusy::Queue
                });
                let sent = ctl.send(input).await?;
                render(json, &sent, || {
                    format!(
                        "{} {} -> {}",
                        sent.delivery,
                        sent.message_id,
                        display_cell(sent.to.as_str())
                    )
                })
            }
            Command::Ask {
                message,
                if_busy,
                timeout,
                delivery_timeout,
                fail_on_blocked,
            } => {
                let mut input = MessageAskInput::new(message.address, message.body.load()?);
                input.in_reply_to = message.in_reply_to;
                input.thread = message.thread;
                input.if_busy = Some(match if_busy.as_str() {
                    "fail" => AskIfBusy::Fail,
                    "queue" => AskIfBusy::Queue,
                    _ => AskIfBusy::Wait,
                });
                input.timeout_ms = Some(timeout);
                input.delivery_timeout_ms = Some(delivery_timeout);
                input.fail_on_blocked = Some(fail_on_blocked);
                let answer = ctl.ask(input).await?;
                render(json, &answer, || {
                    answer
                        .reply
                        .text
                        .split('\n')
                        .map(display_cell)
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            }
        }
    }
}

fn render(json: bool, result: &impl Serialize, plain: impl FnOnce() -> String) -> Result<String> {
    if json {
        serde_json::to_string(result)
            .map_err(|_| Error::new(ErrorCode::Internal, "Cannot serialize agentctl result"))
    } else {
        Ok(plain())
    }
}

#[cfg(test)]
mod tests;

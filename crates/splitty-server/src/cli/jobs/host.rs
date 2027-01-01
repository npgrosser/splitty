//! Job commands on another machine. The Splitty of the host runs the same
//! command there, so that whatever depends on the machine is right by itself:
//! its paths, its socket and the agents in its terminals.
use super::{plain, usage, wait, Commands, Failure, Outcome};
use crate::hub::{Code, HubError};
use serde_json::{json, Value};
use splitty_core::ids::JobId;
use splitty_core::mux::jobs;
use splitty_remote::handshake::{self, HandshakeError};
use splitty_remote::install::{self, InstallError, Running};
use splitty_remote::ssh::{self, Answer, Ssh, SshError, SshTarget};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::time::Instant;

/// The longest answer, like that of the local server.
const ANSWER: usize = 16 * 1024 * 1024;
const RETRY: Duration = Duration::from_secs(1);
/// What a host may need beyond the time of a wait to say that it is over.
const LATE: Duration = Duration::from_secs(20);

pub fn target(host: &str) -> Result<SshTarget, Failure> {
    let target = SshTarget::parse(host).map_err(usage)?;
    if target.is_own_machine() {
        return Err(usage("--host names another machine"));
    }
    Ok(target)
}

/// A command that could run programs on other machines is more than a grant
/// for jobs on this one.
pub fn scope_denied() -> Failure {
    Failure {
        value: json!({"code":"scope_denied","error":"--host is unavailable under an agent grant"}),
        exit: 2,
    }
}

/// Resolves when this process is told to end, with the status to end with. Its
/// `ssh` ends with the command that is dropped then.
pub async fn ended() -> i32 {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let of = |kind| signal(kind).ok();
        let signals = (
            of(SignalKind::interrupt()),
            of(SignalKind::terminate()),
            of(SignalKind::hangup()),
        );
        if let (Some(mut interrupt), Some(mut terminate), Some(mut hangup)) = signals {
            return tokio::select! {
                _ = interrupt.recv() => 130,
                _ = terminate.recv() => 143,
                _ = hangup.recv() => 129,
            };
        }
    }
    std::future::pending().await
}

/// `~`, `~/x` and a relative path are below `home`.
pub fn at_home(path: &Path, home: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) if rest.as_os_str().is_empty() => home.to_owned(),
        Ok(rest) => home.join(rest),
        Err(_) => home.join(path),
    }
}

fn option(name: &str, value: Option<impl std::fmt::Display>) -> Option<String> {
    value.map(|value| format!("--{name}={value}"))
}

fn flag(name: &str, on: bool) -> Option<String> {
    on.then(|| format!("--{name}"))
}

/// The command for the host. Every option has its `--name=value` form, and no
/// pattern leaves one out, so that a new one cannot be forgotten.
fn arguments(command: &Commands) -> Result<Vec<String>, Failure> {
    let (name, options, rest) = match command {
        Commands::Run {
            on: _,
            tab,
            split,
            new_screen,
            background,
            name,
            cwd,
            screen,
            pane,
            request_id,
            argv,
        } => {
            let cwd = cwd.as_ref().map(|cwd| cwd.to_str());
            if cwd == Some(None) {
                return Err(usage("--cwd is not UTF-8"));
            }
            let options = vec![
                flag("tab", *tab),
                option("split", split.as_ref()),
                flag("new-screen", *new_screen),
                flag("background", *background),
                option("name", name.as_ref()),
                option("cwd", cwd.flatten()),
                option("screen", screen.as_ref()),
                option("pane", pane.as_ref()),
                option("request-id", request_id.as_ref()),
            ];
            ("run", options, argv.as_slice())
        }
        Commands::Jobs { on: _ } => ("jobs", vec![], &[][..]),
        Commands::Inspect { on: _, id } => ("inspect", vec![], std::slice::from_ref(id)),
        Commands::Wait {
            on: _,
            id,
            since,
            timeout,
        } => {
            let timeout = timeout.map(|time| format!("{}ms", time.as_millis()));
            let options = vec![option("since", since.as_ref()), option("timeout", timeout)];
            ("wait", options, std::slice::from_ref(id))
        }
        Commands::Logs {
            on: _,
            id,
            tail,
            since,
            limit,
            wait,
            format,
        } => {
            let options = vec![
                option("tail", tail.as_ref()),
                option("since", since.as_ref()),
                option("limit", Some(limit)),
                option("wait", Some(format!("{wait}ms"))),
                option("format", Some(format)),
            ];
            ("logs", options, std::slice::from_ref(id))
        }
        Commands::Input { on: _, id } => ("input", vec![], std::slice::from_ref(id)),
        Commands::Stop { on: _, id } => ("stop", vec![], std::slice::from_ref(id)),
        Commands::Forget { on: _, id } => ("forget", vec![], std::slice::from_ref(id)),
        Commands::Agent { .. } => return Err(usage("--host is for job commands")),
    };
    let mut words = vec![name.to_owned(), "--json".to_owned()];
    words.extend(options.into_iter().flatten());
    if !rest.is_empty() {
        words.push("--".to_owned());
        words.extend_from_slice(rest);
    }
    Ok(words)
}

/// Why the host gave no answer.
enum Gap {
    /// The connection is gone, and the host may be back soon.
    Lost(Failure),
    /// What came back is no answer. It says nothing about what happened.
    Unclear(Failure),
    Final(Failure),
}

fn failure(host: &str, code: &str, error: String, hint: Option<String>) -> Failure {
    let mut value = json!({"code":code,"error":error,"host":host});
    if let Some(hint) = hint {
        value["hint"] = json!(hint);
    }
    Failure { value, exit: 1 }
}

fn missing(host: &str) -> Gap {
    Gap::Final(failure(
        host,
        "not_installed",
        format!("Splitty is not installed on {host}."),
        Some(format!("Open {host} in Splitty once, which installs it.")),
    ))
}

/// What the window says about the same failure.
fn refused(host: &str, error: impl Into<HubError>) -> Gap {
    let error = error.into();
    let failed = error.failure(host);
    let code = failed.code.as_str();
    match failed.code {
        Code::Unreachable => {
            let check = || format!("Check the connection with `ssh {host}`.");
            let hint = failed.hint.unwrap_or_else(check);
            Gap::Lost(failure(host, code, failed.message, Some(hint)))
        }
        // The window tried to install Splitty then, and says so.
        Code::Install => unclear(host, &error.to_string()),
        _ => Gap::Final(failure(host, code, failed.message, failed.hint)),
    }
}

fn unclear(host: &str, said: &str) -> Gap {
    let said: String = said.chars().take(500).collect();
    let error = format!("{host} gave an unexpected answer: {said}");
    Gap::Unclear(failure(host, "invalid_answer", error, None))
}

/// The Splitty there is older than this command.
fn outdated(host: &str, error: String) -> Gap {
    let update = format!("Open {host} in Splitty, which offers the update.");
    Gap::Final(failure(host, "unsupported", error, Some(update)))
}

/// Find the Splitty of the host, and for a launch its folder and its daemon.
/// Returns the words that run it.
async fn connect(ssh: &Ssh, host: &str, command: &mut Commands) -> Result<Vec<String>, Gap> {
    let version = env!("CARGO_PKG_VERSION");
    let keep = Running::Keep;
    let prepared = install::prepare(ssh, version, keep, |_, _| Ok(None), |_| {}).await;
    let prepared = prepared.map_err(|error| refused(host, error))?;
    if let Commands::Run {
        cwd, request_id, ..
    } = command
    {
        let id = request_id.take();
        let id = id.unwrap_or_else(|| JobId::new().to_string());
        // The answer names it like this. What is none is refused there.
        *request_id = Some(jobs::request_id(&id).unwrap_or(id));
        let home = Path::new(&prepared.probe.home);
        *cwd = Some(at_home(cwd.as_deref().unwrap_or(Path::new("~")), home));
        if prepared.probe.daemon.is_none() {
            let answer = handshake::handshake(ssh, &prepared.server, true).await;
            answer.map_err(|error| match error {
                HandshakeError::Ssh(SshError::NotFound { .. }) => missing(host),
                error => refused(host, error),
            })?;
        }
    }
    Ok(prepared.server.words())
}

/// Whether this answers the command: its form, what it is about and the status
/// that belongs to it. Other JSON says as little about what happened as none.
fn answers(command: &Commands, value: &Value, status: i32) -> bool {
    let text = |field: &str| value[field].is_string();
    let job = text("jobId") && text("state");
    let (form, asked) = match command {
        Commands::Jobs { .. } => (value["jobs"].is_array(), None),
        Commands::Run { request_id, .. } => {
            let same = |id: &String| value["requestId"] == **id;
            (job && request_id.as_ref().is_some_and(same), None)
        }
        Commands::Inspect { id, .. } | Commands::Stop { id, .. } => (job, Some(id)),
        Commands::Wait { id, .. } => (job && text("outcome"), Some(id)),
        Commands::Logs { id, .. } => (text("data") && text("state"), Some(id)),
        // The answer to an input names no job.
        Commands::Input { id, .. } => (value["ok"] == true, Some(id)),
        Commands::Forget { id, .. } => (value["ok"] == true && text("jobId"), Some(id)),
        Commands::Agent { .. } => (false, None),
    };
    // Whatever names a job has to name the one that was asked for.
    let about = asked.is_none_or(|id| value["jobId"].is_null() || value["jobId"] == **id);
    let expected = match command {
        Commands::Wait { .. } => wait::status(value),
        _ => 0,
    };
    form && about && status == expected
}

/// Read the answer of a command. 255 is the status of `ssh` itself.
fn read(host: &str, command: &Commands, answer: Answer) -> Result<(Value, i32), Gap> {
    let code = match answer.status.code() {
        Some(127) => return Err(missing(host)),
        Some(code) if code != 255 => code,
        _ => {
            let error = ssh::classify(host, answer.status, &answer.stderr);
            return Err(match refused(host, InstallError::Ssh(error)) {
                Gap::Lost(mut failure) => {
                    failure.value["code"] = json!("connection_lost");
                    Gap::Lost(failure)
                }
                gap => gap,
            });
        }
    };
    if let Ok(mut value) = serde_json::from_slice::<Value>(&answer.stdout) {
        if answers(command, &value, code) {
            return Ok((value, code));
        }
        // A failure always has a code, and its status says that it is one.
        let Some(reason) = value["code"].as_str().filter(|_| code != 0) else {
            return Err(unclear(host, &value.to_string()));
        };
        let error = value["error"].as_str().unwrap_or("the command failed");
        // This side writes only what a Splitty of its own version knows.
        let unknown = ["unrecognized subcommand", "unexpected argument"];
        if reason == "usage" && unknown.iter().any(|text| error.contains(text)) {
            let error = format!("The Splitty on {host} does not know this command.");
            return Err(outdated(host, error));
        }
        if reason == "unsupported" {
            return Err(outdated(host, format!("{host}: {error}")));
        }
        if error.contains("no running Splitty server found") {
            let host = host.to_owned();
            return Err(refused(&host.clone(), HubError::NoDaemon { host }));
        }
        value["error"] = json!(format!("{host}: {error}"));
        value["host"] = json!(host);
        return Err(Gap::Final(Failure { value, exit: code }));
    }
    // Its error output can hold a banner of the host as well.
    let output = String::from_utf8_lossy(&answer.stdout);
    let said = [output.trim(), answer.stderr.as_str(), "nothing"];
    let said = said.into_iter().find(|text| !text.is_empty());
    Err(unclear(host, said.unwrap_or_default()))
}

/// Since when a wait has looked for a host that it has lost.
#[derive(Default)]
struct Outage(Option<Instant>);

impl Outage {
    const LONGEST: Duration = Duration::from_secs(30);
    /// A command that ran for so long had a connection, and its end is the
    /// start of another outage.
    const CONNECTED: Duration = Duration::from_secs(20);

    /// Whether to look once more, after a command that ran for `ran`.
    fn goes_on(&mut self, ran: Duration) -> bool {
        if ran >= Self::CONNECTED {
            self.0 = None;
        }
        self.0.get_or_insert_with(Instant::now).elapsed() < Self::LONGEST
    }
}

/// Run `command` once. A wait ends on the host after `left`.
async fn attempt(
    ssh: &Ssh,
    host: &str,
    server: &[String],
    command: &mut Commands,
    input: Option<Vec<u8>>,
    left: Option<Duration>,
) -> Result<(Value, i32), Gap> {
    if let Commands::Wait { timeout, .. } = command {
        *timeout = left;
    }
    let mut words = server.to_vec();
    words.extend(arguments(command).map_err(Gap::Final)?);
    let call = ssh.call(&words, input, ANSWER);
    let answer = match left {
        Some(left) => match tokio::time::timeout(left + LATE, call).await {
            Ok(answer) => answer,
            Err(_) => {
                let error = format!("{host} does not answer any more.");
                return Err(Gap::Final(failure(host, "connection_lost", error, None)));
            }
        },
        None => call.await,
    };
    let answer = answer.map_err(|error| match error.kind() {
        // Nothing was sent.
        std::io::ErrorKind::InvalidInput => Gap::Final(usage(error)),
        _ => unclear(host, &error.to_string()),
    })?;
    // Warnings of `ssh` are for who reads the errors of this command.
    if !answer.stderr.is_empty() && !matches!(answer.status.code(), None | Some(255)) {
        eprintln!("{}", plain(&answer.stderr));
    }
    read(host, command, answer)
}

pub async fn execute(
    ssh: &Ssh,
    mut command: Commands,
    input: Option<Vec<u8>>,
) -> Result<Outcome, Failure> {
    let started = Instant::now();
    let host = ssh.target().name().to_owned();
    let limit = match &command {
        Commands::Wait { timeout, .. } => *timeout,
        _ => None,
    };
    let left = || limit.map(|limit| limit.saturating_sub(started.elapsed()));
    let mut reached = false;
    let mut outage = Outage::default();
    loop {
        // Only the command itself: a host with several addresses takes long to
        // turn out to be away.
        let mut ran = Duration::ZERO;
        // Whether the command may have reached the host.
        let mut sent = false;
        // After an outage another version can run there.
        let answer = match connect(ssh, &host, &mut command).await {
            Ok(server) => {
                (reached, sent) = (true, true);
                let begun = Instant::now();
                let input = input.clone();
                let answer = attempt(ssh, &host, &server, &mut command, input, left()).await;
                ran = begun.elapsed();
                answer
            }
            Err(gap) => Err(gap),
        };
        let (failure, unknown) = match answer {
            Ok((value, exit)) => return Ok(outcome(&command, value, exit)),
            Err(Gap::Lost(failure)) if reached && matches!(command, Commands::Wait { .. }) => {
                let over = left().is_some_and(|left| left.is_zero());
                if outage.goes_on(ran) && !over {
                    tokio::time::sleep(RETRY).await;
                    continue;
                }
                (failure, false)
            }
            Err(Gap::Lost(failure) | Gap::Unclear(failure)) => (failure, sent),
            Err(Gap::Final(failure)) => (failure, false),
        };
        return Err(unfinished(&command, failure, unknown));
    }
}

fn outcome(command: &Commands, value: Value, exit: i32) -> Outcome {
    // What a person reads are the logs, not their description.
    let text = match command {
        Commands::Logs { .. } => value["data"].as_str().map(str::to_owned),
        _ => None,
    };
    (value, exit, text)
}

/// A launch names its attempt, and whoever changes something on the host hears
/// when nobody knows whether it happened.
fn unfinished(command: &Commands, mut failure: Failure, unknown: bool) -> Failure {
    if let Commands::Run {
        request_id: Some(id),
        ..
    } = command
    {
        failure.value["requestId"] = json!(id);
    }
    let reads = matches!(
        command,
        Commands::Jobs { .. }
            | Commands::Inspect { .. }
            | Commands::Wait { .. }
            | Commands::Logs { .. }
    );
    if unknown && !reads {
        failure.value["outcome"] = json!("unknown");
    }
    failure
}

#[cfg(all(test, unix))]
mod tests;

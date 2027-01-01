//! User-facing job commands. CLI invocations are clients, never job supervisors.
use super::{CliError, ServerInfo};
use agents::Caller;
use clap::{Args, Subcommand};
use serde_json::{json, Value};
use splitty_core::ids::{JobId, PaneId};
use splitty_core::mux::jobs::StartedFrom;
use splitty_core::protocol::capability;
use splitty_remote::ssh::Ssh;

mod agents;
mod host;
mod wait;

#[derive(Args, Clone)]
pub struct Common {
    #[arg(long, global = true)]
    json: bool,
}
/// Where a job command acts.
#[derive(Args, Clone)]
pub struct Place {
    #[command(flatten)]
    common: Common,
    /// Act on the Splitty of another machine, by its SSH name or user@host.
    #[arg(long, value_name = "TARGET")]
    host: Option<String>,
}
#[derive(Subcommand)]
pub enum Commands {
    /// Run a server-owned program in a background terminal.
    Run {
        #[command(flatten)]
        on: Place,
        #[arg(long, group = "placement")]
        tab: bool,
        #[arg(long,group="placement",value_parser=["left","right","above","below"])]
        split: Option<String>,
        #[arg(long, group = "placement")]
        new_screen: bool,
        #[arg(long)]
        background: bool,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        cwd: Option<std::path::PathBuf>,
        #[arg(long)]
        screen: Option<String>,
        #[arg(long)]
        pane: Option<String>,
        #[arg(long)]
        request_id: Option<String>,
        #[arg(last=true,required=true,num_args=1..)]
        argv: Vec<String>,
    },
    /// List visible managed jobs.
    Jobs {
        #[command(flatten)]
        on: Place,
    },
    Inspect {
        #[command(flatten)]
        on: Place,
        id: String,
    },
    /// Wait until the program of a job has finished its turn, needs an answer
    /// or has ended.
    #[command(
        after_help = "Status: 0 done, 3 waits for input, 4 failed, 124 timeout. The answer's \
                      `cursor` makes a later wait skip this outcome (--since)."
    )]
    Wait {
        #[command(flatten)]
        on: Place,
        id: String,
        /// Skip the outcome of an earlier wait, by the `cursor` of its answer.
        #[arg(long)]
        since: Option<String>,
        /// Give up after this time, such as 90s, 10m or 2h.
        #[arg(long, value_parser = wait::duration)]
        timeout: Option<std::time::Duration>,
    },
    Logs {
        #[command(flatten)]
        on: Place,
        id: String,
        #[arg(long, conflicts_with = "since")]
        tail: Option<usize>,
        #[arg(long)]
        since: Option<String>,
        #[arg(long, default_value = "65536")]
        limit: usize,
        #[arg(long,default_value="0s",value_parser=wait_ms)]
        wait: u64,
        #[arg(long,default_value="text",value_parser=["text","raw"])]
        format: String,
    },
    /// Send exact UTF-8 stdin (at most 16 KiB) to a job.
    Input {
        #[command(flatten)]
        on: Place,
        id: String,
    },
    Stop {
        #[command(flatten)]
        on: Place,
        id: String,
    },
    Forget {
        #[command(flatten)]
        on: Place,
        id: String,
    },
    /// Print the agent guide or skill, manage grants or launch a scoped client.
    Agent {
        #[command(flatten)]
        common: Common,
        #[command(subcommand)]
        action: AgentCommand,
    },
}
#[derive(Subcommand)]
pub enum AgentCommand {
    /// Print the built-in agent workflow guide (offline; no server required).
    Guide,
    /// Print a SKILL.md that loads the installed guide on demand (offline).
    Skill,
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        screen: Option<String>,
        #[arg(long)]
        pane: Option<String>,
    },
    List,
    Revoke {
        id: String,
    },
    Assign {
        id: String,
        #[arg(long)]
        job: String,
    },
    Reclaim {
        #[arg(long)]
        job: String,
    },
    Exec {
        id: String,
        #[arg(last=true,required=true,num_args=1..)]
        argv: Vec<String>,
    },
}
fn wait_ms(value: &str) -> Result<u64, String> {
    let (number, factor) = if let Some(n) = value.strip_suffix("ms") {
        (n, 1)
    } else {
        (value.strip_suffix('s').unwrap_or(value), 1000)
    };
    number
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(factor))
        .filter(|n| *n <= 30000)
        .ok_or_else(|| "wait must be 0..30s (or milliseconds with ms)".into())
}
fn usage(error: impl ToString) -> Failure {
    Failure {
        value: json!({"code":"usage","error":error.to_string()}),
        exit: 2,
    }
}
/// The answer, the status of the command and what it prints without `--json` in
/// place of the answer.
type Outcome = (Value, i32, Option<String>);

#[derive(Debug)]
struct Failure {
    value: Value,
    exit: i32,
}
impl From<CliError> for Failure {
    fn from(error: CliError) -> Self {
        let exit = if matches!(error, CliError::Usage(_)) {
            2
        } else {
            1
        };
        Self {
            value: json!({"code":if exit==2{"usage"}else{"request_failed"},"error":error.to_string()}),
            exit,
        }
    }
}
async fn request(
    server: &ServerInfo,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Result<Value, Failure> {
    let (status, mut value) = super::request(server, method, path, body).await?;
    if !(200..300).contains(&status) {
        value["status"] = json!(status);
        if value.get("code").is_none() {
            value["code"] = json!("api_error");
        }
        return Err(Failure { value, exit: 1 });
    }
    Ok(value)
}
fn path(id: &str, suffix: &str) -> Result<String, Failure> {
    if id.is_empty()
        || id.len() > 256
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(usage("invalid job or grant ID"));
    }
    Ok(format!("/{id}{suffix}"))
}
fn anchor(screen: Option<String>, pane: Option<String>) -> Result<Option<Value>, Failure> {
    match (screen, pane) {
        (Some(s), Some(p)) => Ok(Some(json!({"screenId":s,"paneId":p}))),
        (None, None) => Ok(None),
        _ => Err(usage("--screen and --pane must be supplied together")),
    }
}
impl Commands {
    fn common(&self) -> &Common {
        match (self, self.place()) {
            (Self::Agent { common, .. }, _) => common,
            (_, place) => &place.expect("a job command").common,
        }
    }
    fn place(&self) -> Option<&Place> {
        match self {
            Self::Run { on, .. }
            | Self::Jobs { on }
            | Self::Inspect { on, .. }
            | Self::Wait { on, .. }
            | Self::Logs { on, .. }
            | Self::Input { on, .. }
            | Self::Stop { on, .. }
            | Self::Forget { on, .. } => Some(on),
            Self::Agent { .. } => None,
        }
    }
    pub fn is_admin(&self) -> bool {
        matches!(self, Self::Agent { action, .. } if !matches!(action, AgentCommand::Guide | AgentCommand::Skill))
    }
}
pub async fn run(command: Commands) -> i32 {
    let json_output = command.common().json;
    let waits = matches!(command, Commands::Wait { .. });
    let away = command.place().is_some_and(|place| place.host.is_some());
    let result = tokio::select! {
        result = execute(command) => result,
        () = wait::unread(), if waits => return 1,
        status = host::ended(), if away => return status,
    };
    let (output, errors, exit) = printed(result, json_output);
    print!("{output}");
    eprint!("{errors}");
    exit
}

/// What a command writes to its output and to its error output. Both can hold
/// what a program in a terminal or another machine has said.
fn printed(result: Result<Outcome, Failure>, json: bool) -> (String, String, i32) {
    match result {
        Ok((Value::Null, exit, _)) => (String::new(), String::new(), exit),
        Ok((value, exit, _)) if json => (format!("{}\n", escaped(&value)), String::new(), exit),
        Ok((_, exit, Some(text))) => (plain(&text), String::new(), exit),
        Ok((value, exit, None)) => (format!("{:#}\n", escaped(&value)), String::new(), exit),
        Err(failure) if json => {
            let text = format!("{}\n", escaped(&failure.value));
            (text, String::new(), failure.exit)
        }
        Err(failure) => {
            let said = |part: &str| failure.value[part].as_str().map(plain);
            let error = said("error").unwrap_or_else(|| "command failed".into());
            let mut text = format!("Error: {error}\n");
            text.extend(said("hint").map(|hint| format!("{hint}\n")));
            text.extend(said("requestId").map(|id| {
                format!("Request ID: {id} (retry this ID if the launch outcome is unknown)\n")
            }));
            (String::new(), text, failure.exit)
        }
    }
}

/// Text without what a terminal would act on.
fn plain(text: &str) -> String {
    let harmless = |c: &char| !c.is_control() || matches!(c, '\n' | '\t');
    text.chars().filter(harmless).collect()
}

/// JSON that is written with an escape for each control character. By itself it
/// escapes only those of ASCII, and a terminal acts on the others as well.
struct Escaped<'a>(&'a Value);

fn escaped(value: &Value) -> Escaped<'_> {
    Escaped(value)
}

impl std::fmt::Display for Escaped<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use std::fmt::Write;
        let json = match f.alternate() {
            true => format!("{:#}", self.0),
            false => self.0.to_string(),
        };
        json.chars().try_for_each(|c| match c {
            '\u{7f}'..='\u{9f}' => write!(f, "\\u{:04x}", u32::from(c)),
            _ => f.write_char(c),
        })
    }
}

async fn execute(command: Commands) -> Result<Outcome, Failure> {
    if let Commands::Agent {
        action: action @ (AgentCommand::Guide | AgentCommand::Skill),
        ..
    } = &command
    {
        let (key, text) = if matches!(action, AgentCommand::Skill) {
            ("skill", include_str!("agent_skill.md").to_owned())
        } else {
            ("guide", super::agent_guide::text())
        };
        return Ok((
            json!({"version":env!("CARGO_PKG_VERSION"),(key):text}),
            0,
            Some(text),
        ));
    }
    let common = command.common().clone();
    if let Commands::Logs { format, tail, .. } = &command {
        if format == "raw" && (!common.json || tail.is_some()) {
            return Err(usage("raw logs require --json and cannot use --tail"));
        }
    }
    if let Commands::Run {
        tab,
        split,
        screen,
        pane,
        ..
    } = &command
    {
        if !tab && split.is_none() && (screen.is_some() || pane.is_some()) {
            return Err(usage("--screen/--pane require tab or split placement"));
        }
    }
    if let Some(name) = command.place().and_then(|place| place.host.clone()) {
        let granted = std::env::var_os("SPLITTY_AGENT_SOCK");
        if granted.is_some_and(|socket| !socket.is_empty()) {
            return Err(host::scope_denied());
        }
        let ssh = Ssh::stdio_only(host::target(&name)?);
        let input = match &command {
            Commands::Input { .. } => Some(typed().await?.into_bytes()),
            _ => None,
        };
        return host::execute(&ssh, command, input).await;
    }
    let server = super::discover()?;
    execute_at(command, server, &Caller::current()).await
}

/// Where a command runs by its environment.
fn surroundings() -> Option<(String, String)> {
    let variable = |name| std::env::var(name).ok().filter(|value| !value.is_empty());
    variable("SPLITTY_SCREEN_ID").zip(variable("SPLITTY_PANE_ID"))
}

/// The label of a launch, without what a server would refuse in it.
fn started_from(pane: Option<&str>, agent: Option<&str>) -> Option<StartedFrom> {
    let valid = |from: &StartedFrom| from.validate().is_ok();
    let pane = pane.map(|pane| StartedFrom {
        pane_id: Some(PaneId::from(pane)),
        agent: None,
    });
    let agent = agent.map(|agent| StartedFrom {
        pane_id: None,
        agent: Some(agent.to_owned()),
    });
    let (pane, agent) = (pane.filter(valid), agent.filter(valid));
    (pane.is_some() || agent.is_some()).then(|| StartedFrom {
        pane_id: pane.and_then(|from| from.pane_id),
        agent: agent.and_then(|from| from.agent),
    })
}

async fn execute_at(
    command: Commands,
    server: ServerInfo,
    caller: &Caller,
) -> Result<Outcome, Failure> {
    let common = command.common().clone();
    if command.is_admin() && server.source == "agent" {
        return Err(usage(
            "agent administration requires the owner control socket",
        ));
    }
    // A grant sees its jobs, not the agents of this machine.
    let owner = server.source != "agent";
    let begun = tokio::time::Instant::now();
    let mut waits = false;
    if !command.is_admin() {
        let listed = request(&server, "GET", "/api/jobs", None).await;
        let mut listed=listed.map_err(|mut e|{if e.value["status"]==404{e.value=json!({"code":"unsupported","error":"server does not support managed jobs; update Splitty"});}e})?;
        let supports = |name: &str| {
            let capabilities = listed["capabilities"].as_array();
            capabilities.is_some_and(|list| list.iter().any(|c| c == name))
        };
        let missing = |error: &str| Failure {
            value: json!({"code":"unsupported","error":error}),
            exit: 1,
        };
        if !supports(capability::MANAGED_JOBS) {
            return Err(missing("server does not support managed jobs"));
        }
        waits = supports(capability::JOB_WAIT);
        if !waits && matches!(command, Commands::Wait { .. }) {
            return Err(missing(
                "server does not support waiting for jobs; update Splitty",
            ));
        }
        if matches!(command, Commands::Jobs { .. }) {
            if let Some(jobs) = listed["jobs"].as_array_mut().filter(|_| owner) {
                agents::name(jobs).await;
            }
            return Ok((listed, 0, None));
        }
    }
    let value = match command {
        Commands::Run {
            tab,
            split,
            name,
            cwd,
            screen,
            pane,
            request_id,
            argv,
            ..
        } => {
            let id = request_id.unwrap_or_else(|| JobId::new().to_string());
            let here = std::env::current_dir().map_err(usage)?;
            let cwd = match (cwd, dirs::home_dir()) {
                (Some(cwd), Some(home)) if cwd.starts_with("~") => host::at_home(&cwd, &home),
                (Some(cwd), _) => here.join(cwd),
                (None, _) => here,
            };
            let mut placement = if tab {
                json!({"kind":"tab"})
            } else if let Some(direction) = split {
                json!({"kind":"split","direction":direction})
            } else {
                json!({"kind":"screen"})
            };
            // The environment is that of another terminal then, whatever the
            // server can tell about it.
            let elsewhere = owner && caller.in_shared_service();
            let named = screen.is_some() || pane.is_some();
            let place = if elsewhere {
                match request(&server, "GET", "/api/mux/state", None).await {
                    Ok(workspace) => agents::place(&workspace, caller, agents::locate).await,
                    // Only a label then, which a launch can do without.
                    Err(_) if named || placement["kind"] == "screen" => None,
                    Err(failure) => return Err(failure),
                }
            } else {
                surroundings().filter(|_| owner)
            };
            if placement["kind"] != "screen" {
                let (screen, pane) = if screen.is_some() || pane.is_some() {
                    (screen, pane)
                } else {
                    place.clone().unzip()
                };
                if let Some(anchor) = anchor(screen, pane)? {
                    placement["screenId"] = anchor["screenId"].clone();
                    placement["paneId"] = anchor["paneId"].clone();
                } else if elsewhere {
                    return Err(usage(
                        "Codex runs this command in a service for all its terminals, and none of \
                         them shows this conversation here; name the place with --screen and --pane",
                    ));
                } else if owner {
                    return Err(usage("tab/split requires a pane and screen"));
                }
            }
            let mut body = json!({"requestId":id,"argv":argv,"cwd":cwd,"name":name,"placement":placement,"background":true});
            let pane = place.as_ref().map(|(_, pane)| pane.as_str());
            let from = started_from(pane, caller.agent.as_deref()).filter(|_| owner && waits);
            if let Some(from) = from {
                body["startedFrom"] = json!(from);
            }
            request(&server, "POST", "/api/jobs", Some(body))
                .await
                .map_err(|mut e| {
                    e.value["requestId"] = json!(id);
                    if e.value["code"] == "request_failed" {
                        e.value["outcome"] = json!("unknown");
                    }
                    e
                })?
        }
        Commands::Inspect { id, .. } => {
            let route = format!("/api/jobs{}", path(&id, "")?);
            let mut job = request(&server, "GET", &route, None).await?;
            if owner {
                agents::name(std::slice::from_mut(&mut job)).await;
            }
            job
        }
        Commands::Wait {
            id, since, timeout, ..
        } => {
            let timeout = timeout.map(|timeout| timeout.saturating_sub(begun.elapsed()));
            let mut job = wait::wait(&server, &id, since.as_deref(), timeout).await?;
            if owner {
                agents::name(std::slice::from_mut(&mut job)).await;
            }
            let status = wait::status(&job);
            return Ok((job, status, None));
        }
        Commands::Logs {
            id,
            tail,
            since,
            limit,
            wait,
            format,
            ..
        } => {
            if format == "raw" && (!common.json || tail.is_some()) {
                return Err(usage("raw logs require --json and cannot use --tail"));
            }
            let mut url =
                reqwest::Url::parse(&format!("http://localhost/api/jobs{}", path(&id, "/logs")?))
                    .map_err(usage)?;
            {
                let mut params = url.query_pairs_mut();
                params
                    .append_pair("limit", &limit.to_string())
                    .append_pair("waitMs", &wait.to_string())
                    .append_pair("format", &format);
                if let Some(tail) = tail {
                    params.append_pair("tail", &tail.to_string());
                }
                if let Some(cursor) = since {
                    params.append_pair("cursor", &cursor);
                }
            }
            let value = request(
                &server,
                "GET",
                &format!("{}?{}", url.path(), url.query().unwrap_or("")),
                None,
            )
            .await?;
            if !common.json {
                return Ok((
                    value.clone(),
                    0,
                    Some(value["data"].as_str().unwrap_or("").to_owned()),
                ));
            }
            value
        }
        Commands::Input { id, .. } => {
            let data = typed().await?;
            request(
                &server,
                "POST",
                &format!("/api/jobs{}", path(&id, "/input")?),
                Some(json!({"data":data})),
            )
            .await?
        }
        Commands::Stop { id, .. } => {
            request(
                &server,
                "POST",
                &format!("/api/jobs{}", path(&id, "/stop")?),
                Some(json!({})),
            )
            .await?
        }
        Commands::Forget { id, .. } => {
            request(
                &server,
                "POST",
                &format!("/api/jobs{}", path(&id, "/forget")?),
                Some(json!({})),
            )
            .await?
        }
        Commands::Agent { action, .. } => match action {
            AgentCommand::Guide | AgentCommand::Skill => {
                unreachable!("local instructions are handled before server discovery")
            }
            AgentCommand::List => request(&server, "GET", "/api/agents", None).await?,
            AgentCommand::Create { name, screen, pane } => {
                let (screen, pane) = if screen.is_none() && pane.is_none() {
                    (
                        std::env::var("SPLITTY_SCREEN_ID").ok(),
                        std::env::var("SPLITTY_PANE_ID").ok(),
                    )
                } else {
                    (screen, pane)
                };
                request(
                    &server,
                    "POST",
                    "/api/agents",
                    Some(json!({"name":name,"anchor":anchor(screen,pane)?})),
                )
                .await?
            }
            AgentCommand::Revoke { id } => {
                request(
                    &server,
                    "POST",
                    &format!("/api/agents{}", path(&id, "/revoke")?),
                    Some(json!({})),
                )
                .await?
            }
            AgentCommand::Assign { id, job } => {
                request(
                    &server,
                    "POST",
                    &format!("/api/jobs{}", path(&job, "/owner")?),
                    Some(json!({"agentId":id})),
                )
                .await?
            }
            AgentCommand::Reclaim { job } => {
                request(
                    &server,
                    "POST",
                    &format!("/api/jobs{}", path(&job, "/owner")?),
                    Some(json!({"agentId":null})),
                )
                .await?
            }
            AgentCommand::Exec { id, argv } => {
                if common.json {
                    return Err(usage(
                        "agent exec forwards the client's terminal; --json is not supported",
                    ));
                }
                let grant = request(
                    &server,
                    "GET",
                    &format!("/api/agents{}", path(&id, "")?),
                    None,
                )
                .await?;
                let socket = grant["socket"]
                    .as_str()
                    .ok_or_else(|| usage("grant has no socket"))?;
                let directory = splitty_core::pty::cli_path::current_cli_dir();
                let mut child = agent_client(
                    &argv,
                    socket,
                    directory.as_deref(),
                    std::env::var_os("PATH").as_deref(),
                )?;
                let status = child.status().await.map_err(usage)?;
                return Ok((Value::Null, status.code().unwrap_or(1), None));
            }
        },
        Commands::Jobs { .. } => unreachable!("list handled with capabilities"),
    };
    Ok((value, 0, None))
}

/// What somebody types or pipes into `splitty input`.
async fn typed() -> Result<String, Failure> {
    use tokio::io::AsyncReadExt;
    let mut bytes = Vec::new();
    let mut stdin = tokio::io::stdin().take(16385);
    stdin.read_to_end(&mut bytes).await.map_err(usage)?;
    input_data(bytes)
}

fn input_data(bytes: Vec<u8>) -> Result<String, Failure> {
    if bytes.len() > 16384 {
        return Err(usage("input exceeds 16 KiB"));
    }
    String::from_utf8(bytes).map_err(usage)
}

fn agent_client(
    argv: &[String],
    socket: &str,
    directory: Option<&std::path::Path>,
    path: Option<&std::ffi::OsStr>,
) -> Result<tokio::process::Command, Failure> {
    let mut child = tokio::process::Command::new(&argv[0]);
    child.args(&argv[1..]);
    for variable in [
        "SPLITTY_SOCK",
        "SPLITTY_TOKEN",
        "SPLITTY_SERVER",
        "SPLITTY_ADDR",
        "SPLITTY_BOOTSTRAP",
        "SPLITTY_TICKET",
        "SPLITTY_URL",
        "SPLITTY_CLI_DIR",
    ] {
        child.env_remove(variable);
    }
    child.env("SPLITTY_AGENT_SOCK", socket);
    if let Some(directory) = directory {
        child
            .env(
                "PATH",
                splitty_core::pty::cli_path::prepend(directory, path).map_err(usage)?,
            )
            .env("SPLITTY_CLI_DIR", directory);
    }
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::sync::{Arc, Mutex};
    #[derive(Parser)]
    struct TestCli {
        #[command(subcommand)]
        command: Commands,
    }

    /// A server on a socket of its own, for as long as it is held.
    pub(super) struct Served {
        pub(super) server: ServerInfo,
        task: tokio::task::JoinHandle<()>,
        _directory: Option<tempfile::TempDir>,
    }
    impl Served {
        pub(super) fn new(router: axum::Router) -> Self {
            let directory = tempfile::tempdir().expect("fixture");
            let socket = directory.path().join("api.sock");
            let mut served = Self::at(&socket, router);
            served._directory = Some(directory);
            served
        }
        pub(super) fn at(socket: &std::path::Path, router: axum::Router) -> Self {
            let _ = std::fs::remove_file(socket);
            let listener = tokio::net::UnixListener::bind(socket).expect("listener");
            let task = tokio::spawn(async move {
                axum::serve(listener, router).await.expect("serve");
            });
            Self {
                server: ServerInfo {
                    socket: socket.to_string_lossy().into_owned(),
                    source: "test",
                },
                task,
                _directory: None,
            }
        }
    }
    impl Drop for Served {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    pub(super) fn command(line: &[&str]) -> Commands {
        let line = ["splitty"].iter().chain(line);
        TestCli::try_parse_from(line).expect("command").command
    }

    /// A server that keeps every launch and answers it with its body.
    fn launches(capabilities: Value, workspace: Value) -> (axum::Router, Arc<Mutex<Vec<Value>>>) {
        use axum::{routing::get, Json, Router};
        let launches = Arc::new(Mutex::new(Vec::new()));
        let capture = launches.clone();
        let list = json!({"capabilities":capabilities,"jobs":[]});
        let launch = move |Json(body): Json<Value>| async move {
            capture.lock().expect("launches").push(body.clone());
            Json(body)
        };
        let router = Router::new()
            .route(
                "/api/jobs",
                get(move || async move { Json(list) }).post(launch),
            )
            .route(
                "/api/mux/state",
                get(move || async move { Json(workspace) }),
            );
        (router, launches)
    }

    /// cli, Job Targeting And Retry Identification (Started by Codex from its
    /// shared service, A conversation that no pane shows); control-api, Managed
    /// Job Capability Discovery (Server without waits).
    #[tokio::test]
    async fn a_launch_names_its_starter_and_finds_the_pane_of_codex() {
        let session = json!({"processId":4242,"displayTitle":"codex"});
        let workspace =
            json!({"screens":{"s2":{"panes":{"p2":{"sessionId":"a"}},"sessions":{"a":session}}}});
        let codex = |ancestors: &[u32]| Caller {
            agent: Some("codex:two".into()),
            shown: vec!["codex:two".into()],
            ancestors: ancestors.to_vec(),
        };
        let run = |placement: &[&str]| {
            let line = ["run"].iter().chain(placement);
            command(&line.chain(&["--", "make"]).copied().collect::<Vec<_>>())
        };
        let new = json!(["managed-jobs-v1", "job-wait-v1"]);
        let (router, launched) = launches(new, workspace.clone());
        let served = Served::new(router);
        let last = || launched.lock().expect("launches").pop();

        let inside = codex(&[7, 4242]);
        execute_at(run(&["--tab"]), served.server.clone(), &inside)
            .await
            .expect("tab");
        let body = last().expect("launch");
        assert_eq!(
            body["placement"],
            json!({"kind":"tab","screenId":"s2","paneId":"p2"})
        );
        let from = json!({"paneId":"p2","agent":"codex:two"});
        assert_eq!(body["startedFrom"], from);

        // No terminal shows the conversation: nothing is guessed.
        let nowhere = codex(&[7]);
        let error = execute_at(run(&["--split", "right"]), served.server.clone(), &nowhere)
            .await
            .expect_err("no pane");
        assert_eq!((error.exit, &error.value["code"]), (2, &json!("usage")));
        let text = error.value["error"].as_str().expect("error");
        assert!(text.contains("--screen") && text.contains("--pane"));
        assert!(last().is_none(), "no launch");
        execute_at(run(&[]), served.server.clone(), &nowhere)
            .await
            .expect("screen");
        let body = last().expect("launch");
        assert_eq!(body["placement"], json!({"kind":"screen"}));
        assert_eq!(body["startedFrom"], json!({"agent":"codex:two"}));
        let place = ["--tab", "--screen", "s1", "--pane", "p1"];
        execute_at(run(&place), served.server.clone(), &nowhere)
            .await
            .expect("named");
        assert_eq!(last().expect("launch")["placement"]["paneId"], "p1");

        // A grant names its creator itself, and an older server knows none.
        let mut grant = served.server.clone();
        grant.source = "agent";
        execute_at(run(&["--tab"]), grant, &inside)
            .await
            .expect("grant");
        let body = last().expect("launch");
        assert_eq!(body["placement"], json!({"kind":"tab"}));
        assert!(body.get("startedFrom").is_none());
        let mut workspace = workspace;
        workspace["screens"]["s2"]["sessions"]["a"] = json!({"displayTitle":"codex"});
        let (router, launched) = launches(json!(["managed-jobs-v1"]), workspace);
        let older = Served::new(router);
        let last = || launched.lock().expect("launches").pop();
        execute_at(run(&[]), older.server.clone(), &inside)
            .await
            .expect("older");
        assert!(last().expect("launch").get("startedFrom").is_none());
        // It does not say which process a terminal runs, so the pane has to be
        // named.
        let error = execute_at(run(&["--tab"]), older.server.clone(), &inside).await;
        let error = error.expect_err("no pane").value["error"].to_string();
        assert!(error.contains("a service for all its terminals"), "{error}");
        assert!(last().is_none(), "no launch");

        // With a named pane nobody has to be asked.
        let launched = Arc::new(Mutex::new(Vec::new()));
        let keep = launched.clone();
        let launch = move |axum::Json(body): axum::Json<Value>| async move {
            keep.lock().expect("launches").push(body.clone());
            axum::Json(body)
        };
        let list = json!({"capabilities":["managed-jobs-v1","job-wait-v1"],"jobs":[]});
        let list = axum::routing::get(move || async move { axum::Json(list) });
        let silent = Served::new(axum::Router::new().route("/api/jobs", list.post(launch)));
        execute_at(run(&place), silent.server.clone(), &nowhere)
            .await
            .expect("named");
        let body = launched.lock().expect("launches").pop().expect("launch");
        assert_eq!(body["placement"]["paneId"], "p1");
    }

    /// access-control, Jobs On A Host Through The CLI (Hostile answers).
    #[test]
    fn nothing_that_is_printed_acts_on_a_terminal() {
        let odd = "\u{1b}]0;x\u{7}\u{9b}31m\u{7f}ö\r\n\tend";
        let value = json!({"error":odd,"hint":odd,"requestId":odd,"data":odd});
        let text = || Some(odd.to_owned());
        let failure = || Failure {
            value: value.clone(),
            exit: 7,
        };
        for json in [true, false] {
            for result in [
                Ok((value.clone(), 7, text())),
                Ok((value.clone(), 7, None)),
                Err(failure()),
            ] {
                let (output, errors, exit) = printed(result, json);
                assert_eq!(exit, 7);
                let all = output.clone() + &errors;
                let acts = |c: char| c.is_control() && !matches!(c, '\n' | '\t');
                assert!(!all.contains(acts), "{all:?}");
                assert!(all.contains('ö') && all.ends_with(['\n', 'd']));
                if json {
                    assert!(errors.is_empty());
                    let again: Value = serde_json::from_str(&output).expect("JSON");
                    assert_eq!(again, value, "nothing is lost");
                }
            }
        }
        assert_eq!(printed(Err(failure()), false).1.matches("end").count(), 3);
        assert_eq!(printed(Ok((Value::Null, 0, None)), false).0, "");
    }

    #[test]
    fn a_starter_leaves_out_what_a_server_would_refuse() {
        let from = |pane, agent| started_from(pane, agent).map(|from| json!(from));
        assert_eq!(
            from(Some("p1"), Some("claude:one")),
            Some(json!({"paneId":"p1","agent":"claude:one"}))
        );
        assert_eq!(from(Some("p\n1"), None), None);
        let long = "p".repeat(300);
        assert_eq!(
            from(Some(&long), Some("claude:one")),
            Some(json!({"agent":"claude:one"}))
        );
        assert_eq!(from(None, None), None);
    }

    #[test]
    fn agent_client_preserves_literal_argv_cwd_and_grant_without_inheriting_owner_authority() {
        use std::ffi::{OsStr, OsString};
        let argv = vec!["program".into(), "two words".into(), "$(literal)".into()];
        let directory = std::path::Path::new("/CLI with spaces ö");
        let previous =
            std::env::join_paths([std::path::Path::new("/one"), std::path::Path::new("/two")])
                .expect("PATH");
        let child = agent_client(
            &argv,
            "/selected-grant.sock",
            Some(directory),
            Some(&previous),
        )
        .expect("child");
        let command = child.as_std();
        assert_eq!(command.get_program(), OsStr::new("program"));
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec![OsStr::new("two words"), OsStr::new("$(literal)")]
        );
        assert!(
            command.get_current_dir().is_none(),
            "inherit the caller's cwd"
        );
        let env: std::collections::HashMap<_, _> = command
            .get_envs()
            .map(|(key, value)| (key.to_os_string(), value.map(OsStr::to_os_string)))
            .collect();
        assert_eq!(
            env.get(OsStr::new("SPLITTY_AGENT_SOCK")),
            Some(&Some(OsString::from("/selected-grant.sock")))
        );
        assert_eq!(
            env.get(OsStr::new("SPLITTY_CLI_DIR")),
            Some(&Some(directory.as_os_str().to_os_string()))
        );
        for name in [
            "SPLITTY_SOCK",
            "SPLITTY_TOKEN",
            "SPLITTY_SERVER",
            "SPLITTY_ADDR",
            "SPLITTY_BOOTSTRAP",
            "SPLITTY_TICKET",
            "SPLITTY_URL",
        ] {
            assert_eq!(env.get(OsStr::new(name)), Some(&None), "removed {name}");
        }
        let path = env[OsStr::new("PATH")].as_ref().expect("PATH");
        assert_eq!(
            std::env::split_paths(path).collect::<Vec<_>>(),
            vec![
                directory,
                std::path::Path::new("/one"),
                std::path::Path::new("/two")
            ]
        );
    }

    #[tokio::test]
    async fn guide_parses_as_local_information_and_returns_one_versioned_document() {
        for args in [
            vec!["splitty", "agent", "guide"],
            vec!["splitty", "agent", "guide", "--json"],
            vec!["splitty", "agent", "skill"],
            vec!["splitty", "agent", "skill", "--json"],
        ] {
            let key = args[2];
            let command = TestCli::try_parse_from(args).expect("guide").command;
            assert!(!command.is_admin());
            let (value, status, text) = execute(command).await.expect("offline guide");
            assert_eq!(status, 0);
            assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
            assert_eq!(value[key].as_str(), text.as_deref());
            assert_eq!(value.as_object().expect("object").len(), 2);
            if key == "skill" {
                let skill = text.expect("skill");
                assert!(skill.starts_with("---\nname: splitty\ndescription: "));
                assert!(skill.contains("explicitly requests Splitty"));
                assert!(skill.contains("\n---\n\nRun `splitty agent guide`"));
                assert!(!skill.contains("agentctl"));
            }
        }
        for args in [
            vec!["splitty", "agent", "list"],
            vec!["splitty", "agent", "create", "--name", "a"],
            vec!["splitty", "agent", "revoke", "id"],
            vec!["splitty", "agent", "assign", "id", "--job", "job"],
            vec!["splitty", "agent", "reclaim", "--job", "job"],
            vec!["splitty", "agent", "exec", "id", "--", "program"],
        ] {
            assert!(TestCli::try_parse_from(args)
                .expect("admin")
                .command
                .is_admin());
        }
    }

    #[test]
    fn guide_examples_parse_as_the_existing_command_surface() {
        // These are the command lines in the guide (stdin's printf is not CLI argv).
        for args in [
            vec!["splitty", "jobs", "--json"],
            vec![
                "splitty",
                "run",
                "--tab",
                "--background",
                "--name",
                "http-demo",
                "--json",
                "--",
                "python3",
                "-m",
                "http.server",
                "8000",
                "--bind",
                "127.0.0.1",
            ],
            vec!["splitty", "inspect", "JOB_ID", "--json"],
            vec!["splitty", "wait", "JOB_ID", "--json"],
            vec![
                "splitty",
                "wait",
                "JOB_ID",
                "--since",
                "CURSOR",
                "--timeout",
                "10m",
                "--json",
            ],
            vec!["splitty", "logs", "JOB_ID", "--tail", "50", "--json"],
            vec![
                "splitty",
                "logs",
                "JOB_ID",
                "--since",
                "NEXT_CURSOR",
                "--limit",
                "65536",
                "--wait",
                "5s",
                "--json",
            ],
            vec!["splitty", "input", "JOB_ID", "--json"],
            vec!["splitty", "stop", "JOB_ID", "--json"],
            vec!["splitty", "forget", "JOB_ID", "--json"],
        ] {
            assert!(TestCli::try_parse_from(args).is_ok());
        }
    }
    #[test]
    fn argv_is_literal_and_conflicting_placements_and_log_selections_are_usage_errors() {
        let parsed = TestCli::try_parse_from([
            "splitty",
            "run",
            "--tab",
            "--background",
            "--json",
            "--",
            "printf",
            "two words",
            "$(literal)",
        ])
        .expect("parse");
        match parsed.command {
            Commands::Run { argv, tab, on, .. } => {
                assert!(tab && on.common.json);
                assert_eq!(argv, ["printf", "two words", "$(literal)"]);
            }
            _ => panic!("run"),
        }
        assert!(TestCli::try_parse_from([
            "splitty", "run", "--tab", "--split", "right", "--", "program"
        ])
        .is_err());
        assert!(TestCli::try_parse_from([
            "splitty", "logs", "job", "--tail", "10", "--since", "cursor"
        ])
        .is_err());
        assert_eq!(wait_ms("5s").expect("seconds"), 5000);
        assert_eq!(wait_ms("20ms").expect("millis"), 20);
        assert!(wait_ms("31s").is_err());
        assert!(anchor(Some("screen".into()), None).is_err());
        assert!(path("../agents", "").is_err());
        assert_eq!(input_data(br"\n".to_vec()).ok().as_deref(), Some(r"\n"));
        assert!(input_data(vec![0xff]).is_err());
        assert!(input_data(vec![b'x'; 16385]).is_err());
        for direction in ["left", "right", "above", "below"] {
            assert!(
                matches!(TestCli::try_parse_from(["splitty","run","--split",direction,"--","program"]).expect("direction").command,Commands::Run{split:Some(ref d),..} if d==direction)
            );
        }
    }

    #[tokio::test]
    async fn old_servers_are_refused_and_uncertain_starts_report_the_original_request_key() {
        use axum::{routing::get, Json, Router};
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let capture = requests.clone();
        let router = Router::new().route(
            "/api/jobs",
            get(|| async { Json(json!({"jobs":[]})) }).post(
                move |Json(body): Json<Value>| async move {
                    capture.lock().expect("requests").push(body);
                    "not JSON"
                },
            ),
        );
        let directory = tempfile::tempdir().expect("fixture");
        let socket = directory.path().join("api.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("listener");
        let server = ServerInfo {
            socket: socket.to_string_lossy().into_owned(),
            source: "test",
        };
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.expect("serve");
        });
        let command = || {
            TestCli::try_parse_from(["splitty", "run", "--json", "--", "program", "two words"])
                .expect("run")
                .command
        };
        let old = execute_at(command(), server, &Caller::default())
            .await
            .expect_err("unsupported");
        assert_eq!(old.value["code"], "unsupported");
        assert!(requests.lock().expect("requests").is_empty());
        task.abort();
        // Managed jobs without waits: the route is not even asked for.
        let (router, _) = launches(json!(["managed-jobs-v1"]), Value::Null);
        let served = Served::new(router);
        let wait = super::tests::command(&["wait", "job", "--json"]);
        let old = execute_at(wait, served.server.clone(), &Caller::default())
            .await
            .expect_err("unsupported");
        assert_eq!((&old.value["code"], old.exit), (&json!("unsupported"), 1));
        let capture = requests.clone();
        let router = Router::new().route(
            "/api/jobs",
            get(|| async { Json(json!({"capabilities":["managed-jobs-v1"],"jobs":[]})) }).post(
                move |Json(body): Json<Value>| async move {
                    capture.lock().expect("requests").push(body);
                    "not JSON"
                },
            ),
        );
        let directory = tempfile::tempdir().expect("fixture");
        let socket = directory.path().join("api.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("listener");
        let server = ServerInfo {
            socket: socket.to_string_lossy().into_owned(),
            source: "test",
        };
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.expect("serve");
        });
        let error = execute_at(command(), server, &Caller::default())
            .await
            .expect_err("uncertain");
        assert_eq!(error.value["outcome"], "unknown");
        let captured = requests.lock().expect("requests");
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0]["requestId"], error.value["requestId"]);
        assert_eq!(captured[0]["argv"], json!(["program", "two words"]));
        assert!(captured[0]["cwd"].as_str().expect("cwd").starts_with('/'));
        task.abort();
    }
}

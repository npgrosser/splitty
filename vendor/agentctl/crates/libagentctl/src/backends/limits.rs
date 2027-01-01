//! Usage limits of the subscription that a native CLI is signed in with. One
//! question, plain numbers: nothing here retries, caches or logs, and nothing
//! that names an account leaves this module.
#![cfg_attr(
    not(all(feature = "claude", feature = "codex", feature = "agy")),
    expect(dead_code, reason = "each adapter uses its own part")
)]
use crate::{Error, NativeLimits, NativeWindow, Result};
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use serde_json::Value;
use std::{ffi::OsString, path::Path, process::Stdio, time::Duration};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    task::JoinSet,
    time::{sleep, timeout},
};

/// How long a CLI or service may take to answer.
pub(super) const TIME: Duration = Duration::from_secs(15);
/// How long a CLI may take to end by itself, and again after a signal.
const END: Duration = Duration::from_secs(1);
/// How much of its output, and of its errors, is looked at. Limits have a few
/// kilobytes, the commands of many plugins some hundred.
const OUTPUT: u64 = 1024 * 1024;
/// How many limits are looked at, and windows of each. A plan has a few.
const MOST: usize = 16;
const WEEK: u32 = 7 * 24 * 60;

/// Claude lists each of its processes as a session. The ID of a query begins
/// like this, whatever host it comes from.
const QUERY: &str = "73706c69-7474-4979-8";

pub(super) fn query_id() -> String {
    format!(
        "{QUERY}{}",
        &uuid::Uuid::now_v7().to_string()[QUERY.len()..]
    )
}

pub(super) fn is_query(session: &str) -> bool {
    session.starts_with(QUERY)
}

/// A native CLI that is started for one question.
pub(super) struct Question<'a> {
    pub(super) backend: &'a str,
    pub(super) program: &'a Path,
    pub(super) args: &'a [&'a str],
    pub(super) env: Vec<(&'a str, OsString)>,
    /// A CLI may keep a record per directory. What does not depend on one asks
    /// in `/`.
    pub(super) directory: &'a Path,
    /// Its input, open until the answer is there. Without one the CLI ends by
    /// itself, and its error output is read too.
    pub(super) input: Option<&'a str>,
    pub(super) limit: Duration,
}

impl Question<'_> {
    /// `read` gets the output line by line and returns the answer once it has
    /// it. The CLI is gone when this returns, and also when this is dropped.
    pub(super) async fn ask<T>(
        self,
        mut read: impl FnMut(&[u8]) -> Option<Result<T>>,
    ) -> Result<T> {
        let mut command = Command::new(self.program);
        #[cfg(target_os = "macos")]
        super::util::extend_path(&mut command, self.program, self.backend)?;
        let (input, errors) = match self.input {
            Some(_) => (Stdio::piped(), Stdio::null()),
            None => (Stdio::null(), Stdio::piped()),
        };
        let failed = || Error::unavailable(self.backend);
        let mut child = command
            .args(self.args)
            .envs(self.env)
            .current_dir(self.directory)
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(errors)
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| failed())?;
        // Declared after the CLI and so dropped before it.
        let group = Group::of(&child).ok_or_else(failed)?;
        // Read them all meanwhile, or the CLI could wait for room to print.
        let mut errors = JoinSet::new();
        if let Some(mut stderr) = child.stderr.take() {
            errors.spawn(async move {
                let mut start = Vec::new();
                let _ = (&mut stderr).take(OUTPUT).read_to_end(&mut start).await;
                let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
                start
            });
        }
        // Stays open until the CLI is gone, which could otherwise fail to print.
        let mut output = BufReader::new(child.stdout.take().ok_or_else(failed)?);
        let answer = timeout(self.limit, async {
            if let Some((input, text)) = child.stdin.as_mut().zip(self.input) {
                // It can have ended already. Its output tells the rest.
                let _ = input.write_all(text.as_bytes()).await;
            }
            let mut lines = (&mut output).take(OUTPUT).split(b'\n');
            while let Some(line) = lines.next_segment().await.ok()? {
                if let Some(answer) = read(&line) {
                    return Some(answer);
                }
            }
            // More than that is no answer, but the CLI has to get rid of it.
            let rest = async {
                let _ = tokio::io::copy(&mut output, &mut tokio::io::sink()).await;
                std::future::pending().await
            };
            let errors = tokio::select! {
                errors = errors.join_next() => errors?.ok()?,
                () = rest => return None,
            };
            errors.split(|byte| *byte == b'\n').find_map(read)
        })
        .await;
        end(&mut child, group).await;
        answer.ok().flatten().ok_or_else(failed)?
    }
}

/// The process group of a CLI, so also what it has started. Dropping it ends
/// them all, on every way out of a question. The CLI must not be reaped before
/// that, because the number of its group could then belong to another.
struct Group(Pid);

impl Group {
    fn of(child: &Child) -> Option<Self> {
        let id = child.id()?.try_into().ok()?;
        Pid::from_raw(id).map(Self)
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let _ = kill_process_group(self.0, Signal::KILL);
    }
}

/// Give the CLI the time to end by itself first. It may be renewing its login.
async fn end(child: &mut Child, group: Group) {
    drop(child.stdin.take());
    let look = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    let ended = || {
        timeout(END, async {
            while let Ok(None) = waitid(WaitId::Pid(group.0), look) {
                sleep(Duration::from_millis(20)).await;
            }
        })
    };
    if ended().await.is_err() {
        let _ = kill_process_group(group.0, Signal::TERM);
        let _ = ended().await;
    }
    drop(group);
    let _ = child.wait().await;
}

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

/// Unix seconds or RFC 3339.
fn seconds(value: &Value) -> Option<i64> {
    let text = || OffsetDateTime::parse(value.as_str()?, &Rfc3339).ok();
    value.as_i64().or_else(|| Some(text()?.unix_timestamp()))
}

/// The name of a plan, a model or a group of models. Anything that could be
/// more than that does not pass: an address or an identifier tells whose
/// account it is, and some characters turn around the text beside them. A
/// window whose scope has no such name is left out, because it would look like
/// one for all models.
fn name(value: &Value) -> Option<String> {
    let text = value.as_str().filter(|text| text.len() <= 40)?.trim();
    let plain = |c: char| c.is_ascii_alphanumeric() || " .-_+()/".contains(c);
    // Eight or more hexadecimal digits in a row, not all of them letters.
    let id = |run: &str| run.len() >= 8 && run.contains(|c: char| c.is_ascii_digit());
    let mut runs = text.split(|c: char| !c.is_ascii_hexdigit());
    (!text.is_empty() && text.chars().all(plain) && !runs.any(id)).then(|| text.to_owned())
}

fn window(
    scope: Option<String>,
    minutes: Option<u32>,
    percent: Option<f64>,
    resets: &Value,
    at: i64,
) -> Option<NativeWindow> {
    Some(NativeWindow {
        scope,
        minutes,
        used: percent.filter(|p| *p >= 0.)?.min(100.).round() as u8,
        resets: seconds(resets),
        at,
    })
}

/// No row that can be read is a failure. Only an account without limits, like
/// an API key, has empty ones.
fn found(backend: &str, plan: &Value, windows: Vec<NativeWindow>) -> Result<NativeLimits> {
    if windows.is_empty() {
        return Err(Error::incompatible(backend, "usage limits"));
    }
    let plan = name(plan).filter(|plan| plan != "unknown");
    Ok(NativeLimits { plan, windows })
}

/// The question that [`claude`] reads the answer to. The CLI would otherwise
/// scan the transcripts of a week for a part that nobody needs here.
pub(super) const CLAUDE: &str = concat!(
    r#"{"type":"control_request","request_id":"limits","#,
    r#""request":{"subtype":"get_usage","skip_behaviors":true}}"#,
    "\n"
);

pub(super) fn claude(line: &[u8]) -> Option<Result<NativeLimits>> {
    let answer: Value = serde_json::from_slice(line).ok()?;
    let response = &answer["response"];
    if answer["type"] != "control_response" || response["request_id"] != "limits" {
        return None;
    }
    let usage = &response["response"];
    if usage["rate_limits_available"] == false {
        return Some(Ok(NativeLimits::default()));
    }
    let (limits, at) = (&usage["rate_limits"], now());
    let rows = limits["limits"].as_array().into_iter().flatten().take(MOST);
    let mut windows: Vec<_> = rows
        .filter_map(|row| {
            let minutes = match row["group"].as_str() {
                Some("session") => Some(300),
                Some("weekly") => Some(WEEK),
                _ => None,
            };
            // What it applies to, if not to everything.
            let scoped = match &row["scope"] {
                Value::Object(parts) => parts.values().any(|part| !part.is_null()),
                scope => !scope.is_null(),
            };
            let mut parts = ["model", "surface"].iter();
            let scope = parts.find_map(|part| name(&row["scope"][part]["display_name"]));
            if scoped && scope.is_none() {
                return None;
            }
            let percent = row["percent"].as_f64();
            window(scope, minutes, percent, &row["resets_at"], at)
        })
        .collect();
    if windows.is_empty() {
        // Servers from before the rows.
        for (name, minutes) in [("five_hour", 300), ("seven_day", WEEK)] {
            let limit = &limits[name];
            let percent = limit["utilization"].as_f64();
            let old = window(None, Some(minutes), percent, &limit["resets_at"], at);
            windows.extend(old);
        }
    }
    Some(found("claude", &usage["subscription_type"], windows))
}

/// The service of Codex answers in camel case, its session files record the
/// same in snake case.
fn either<'a>(value: &'a Value, service: &str, record: &str) -> &'a Value {
    value.get(service).unwrap_or(&value[record])
}

fn codex_windows(limit: &Value, at: i64) -> Vec<NativeWindow> {
    let id = either(limit, "limitId", "limit_id");
    let label = either(limit, "limitName", "limit_name");
    // The limit of the plan itself. An older service knows no other.
    let own = *id == "codex" || (id.is_null() && label.is_null());
    let scope = name(label).or_else(|| name(id)).filter(|_| !own);
    if scope.is_none() && !own {
        return vec![];
    }
    let windows = ["primary", "secondary"].into_iter().map(|key| &limit[key]);
    windows
        .filter_map(|part| {
            let minutes = either(part, "windowDurationMins", "window_minutes").as_u64();
            let percent = either(part, "usedPercent", "used_percent").as_f64();
            let resets = either(part, "resetsAt", "resets_at");
            let minutes = minutes.and_then(|m| m.try_into().ok());
            window(scope.clone(), minutes, percent, resets, at)
        })
        .collect()
}

/// Null for an account without limits.
pub(super) fn codex(answer: &Value) -> Result<NativeLimits> {
    if answer.is_null() {
        return Ok(NativeLimits::default());
    }
    let main = &answer["rateLimits"];
    let all = answer["rateLimitsByLimitId"].as_object();
    let all = all.filter(|all| !all.is_empty());
    let limits = all.map_or_else(|| vec![main], |all| all.values().take(MOST).collect());
    let at = now();
    let windows = limits.into_iter().flat_map(|l| codex_windows(l, at));
    found("codex", &main["planType"], windows.collect())
}

/// What a `token_count` record says about the limit of its turn.
pub(super) fn codex_record(record: &Value) -> Option<NativeLimits> {
    let limit = &record["payload"]["rate_limits"];
    // Ahead of the clock it is wrong, and would replace a valid one.
    let at = seconds(&record["timestamp"]).filter(|at| *at <= now())?;
    found("codex", &limit["plan_type"], codex_windows(limit, at)).ok()
}

pub(super) fn agy(line: &[u8]) -> Option<Result<NativeLimits>> {
    // Two wordings, "no quota summary …" and "No account quota summary …".
    if String::from_utf8_lossy(line).contains("quota summary is available for this account") {
        return Some(Ok(NativeLimits::default()));
    }
    let answer: Value = serde_json::from_slice(line).ok()?;
    let at = now();
    let mut windows = Vec::new();
    let groups = answer["command"]["data"]["groups"].as_array()?;
    for group in groups.iter().take(MOST) {
        let name = name(&group["name"]);
        let buckets = group["buckets"].as_array().into_iter().flatten();
        for bucket in buckets.take(MOST) {
            // Small quotas for the models of other providers.
            if bucket["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("3p-"))
            {
                continue;
            }
            let minutes = match bucket["window"].as_str() {
                Some("5h") => Some(300),
                Some("weekly") => Some(WEEK),
                _ => None,
            };
            let used = bucket["remaining_fraction"].as_f64();
            let used = used.map(|rest| 100. - rest * 100.);
            let resets = &bucket["reset_time"];
            windows.extend(window(name.clone(), minutes, used, resets, at));
        }
    }
    // A name says something only beside another one, and is needed there.
    if windows.windows(2).all(|two| two[0].scope == two[1].scope) {
        windows.iter_mut().for_each(|window| window.scope = None);
    } else {
        windows.retain(|window| window.scope.is_some());
    }
    Some(found("agy", &Value::Null, windows))
}

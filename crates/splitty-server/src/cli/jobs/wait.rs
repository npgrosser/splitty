//! `splitty wait`: repeats the server's bounded waits until the job has an
//! outcome, over a restart of the server and no longer than somebody reads the
//! answer.
use super::{path, request, Failure, ServerInfo};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::Instant;

/// The longest wait the server takes.
const LONGEST: Duration = Duration::from_secs(30);
/// How long the server may be out of reach.
const OUTAGE: Duration = Duration::from_secs(30);
const RETRY: Duration = Duration::from_millis(500);

/// `90`, `90s`, `500ms`, `10m` or `2h`.
pub fn duration(value: &str) -> Result<Duration, String> {
    let units = [("ms", 1), ("s", 1000), ("m", 60_000), ("h", 3_600_000)];
    let (number, factor) = units
        .iter()
        .find_map(|(unit, factor)| Some((value.strip_suffix(unit)?, *factor)))
        .unwrap_or((value, 1000));
    let milliseconds = number.parse::<u64>().ok().filter(|_| !number.is_empty());
    milliseconds
        .and_then(|number| number.checked_mul(factor))
        // Within what a clock can hold, a week is as good as no limit.
        .filter(|ms| *ms <= 7 * 24 * 3_600_000)
        .map(Duration::from_millis)
        .ok_or_else(|| "a duration is a whole number with ms, s, m or h, up to 168h".into())
}

/// What the status of the command says about the outcome.
pub fn status(job: &Value) -> i32 {
    match job["outcome"].as_str() {
        Some("done") => 0,
        Some("ended") if job["state"] == "exited" && job["exitCode"] == 0 => 0,
        Some("blocked" | "idle") => 3,
        Some("timeout") => 124,
        _ => 4,
    }
}

/// Whether the server may be back soon: it did not answer, or it is stopping.
fn away(failure: &Failure) -> bool {
    failure.value["code"] == "request_failed" || failure.value["code"] == "shutting_down"
}

/// The jobs of a server that a wait finds while it starts again.
pub async fn list(server: &ServerInfo, timeout: Option<Duration>) -> Result<Value, Failure> {
    let longest = timeout.map_or(OUTAGE, |timeout| timeout.min(OUTAGE));
    let begun = Instant::now();
    loop {
        match request(server, "GET", "/api/jobs", None).await {
            Err(failure) if away(&failure) && begun.elapsed() < longest => {
                tokio::time::sleep(RETRY.min(longest)).await;
            }
            answer => return answer,
        }
    }
}

pub async fn wait(
    server: &ServerInfo,
    id: &str,
    since: Option<&str>,
    timeout: Option<Duration>,
) -> Result<Value, Failure> {
    let route = format!("/api/jobs{}", path(id, "/wait")?);
    let end = timeout.map(|timeout| Instant::now() + timeout);
    let left = || end.map(|end| end.saturating_duration_since(Instant::now()));
    let mut lost = None;
    loop {
        let wait = left().unwrap_or(LONGEST).min(LONGEST);
        let mut query = vec![("waitMs", wait.as_millis().to_string())];
        query.extend(since.map(|since| ("since", since.to_owned())));
        let url = reqwest::Url::parse_with_params(&format!("http://localhost{route}"), &query)
            .map_err(super::usage)?;
        let target = format!("{route}?{}", url.query().unwrap_or_default());
        match request(server, "GET", &target, None).await {
            Ok(mut job) => {
                lost = None;
                if !job["outcome"].is_null() {
                    return Ok(job);
                }
                if left().is_some_and(|left| left.is_zero()) {
                    job["outcome"] = json!("timeout");
                    return Ok(job);
                }
            }
            Err(failure) if away(&failure) => {
                let since = *lost.get_or_insert_with(Instant::now);
                if since.elapsed() >= OUTAGE || left().is_some_and(|left| left.is_zero()) {
                    return Err(failure);
                }
                tokio::time::sleep(left().unwrap_or(RETRY).min(RETRY)).await;
            }
            Err(failure) => return Err(failure),
        }
    }
}

/// Resolves once nobody reads the output of this process any more, as after
/// the end of the agent that waits for it.
pub async fn unread() {
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        while !closed(std::io::stdout().as_fd()) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
    #[cfg(not(unix))]
    std::future::pending::<()>().await;
}

/// Whether the other end of a pipe, a socket or a terminal is gone.
#[cfg(unix)]
pub fn closed(output: std::os::fd::BorrowedFd<'_>) -> bool {
    use nix::poll::{poll, PollFd, PollFlags, PollTimeout};
    let mut state = [PollFd::new(output, PollFlags::empty())];
    let gone = PollFlags::POLLERR | PollFlags::POLLHUP | PollFlags::POLLNVAL;
    poll(&mut state, PollTimeout::ZERO).is_ok()
        && state[0]
            .revents()
            .is_some_and(|found| found.intersects(gone))
}

#[cfg(test)]
mod tests {
    use super::super::tests::Served;
    use super::*;
    use axum::{extract::Query, routing::get, Json, Router};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    type Asked = Arc<Mutex<Vec<HashMap<String, String>>>>;

    /// Waits as a server does, and answers with the next outcome.
    fn answers(outcomes: &[Value]) -> (Router, Asked) {
        let asked = Asked::default();
        let (seen, outcomes) = (asked.clone(), Arc::new(Mutex::new(outcomes.to_vec())));
        let wait = move |Query(query): Query<HashMap<String, String>>| async move {
            let limit = query["waitMs"].parse().expect("waitMs");
            seen.lock().expect("asked").push(query);
            tokio::time::sleep(Duration::from_millis(limit).min(RETRY / 10)).await;
            let mut outcomes = outcomes.lock().expect("outcomes");
            let outcome = match outcomes.len() {
                0 => Value::Null,
                _ => outcomes.remove(0),
            };
            Json(json!({"jobId":"job","state":"running","outcome":outcome,"cursor":"c2"}))
        };
        (Router::new().route("/api/jobs/job/wait", get(wait)), asked)
    }

    /// cli, Wait For A Job (Wait for the answer to a follow-up) and Statuses Of
    /// A Wait (Out of time).
    #[tokio::test]
    async fn a_wait_is_repeated_until_there_is_an_outcome_or_no_time() {
        let (router, asked) = answers(&[Value::Null, Value::Null, json!("blocked")]);
        let served = Served::new(router);
        let job = wait(&served.server, "job", Some("a+b/c="), None).await;
        assert_eq!(job.expect("outcome")["outcome"], "blocked");
        let asked = std::mem::take(&mut *asked.lock().expect("asked"));
        assert_eq!(asked.len(), 3);
        for query in asked {
            assert_eq!(query["since"], "a+b/c=");
            assert_eq!(query["waitMs"], "30000");
        }

        let (router, asked) = answers(&[]);
        let served = Served::new(router);
        let started = Instant::now();
        let limit = Duration::from_millis(300);
        let job = wait(&served.server, "job", None, Some(limit)).await;
        let job = job.expect("the job as it is");
        assert_eq!((&job["outcome"], status(&job)), (&json!("timeout"), 124));
        assert_eq!(job["cursor"], "c2");
        assert!(started.elapsed() >= limit);
        for query in asked.lock().expect("asked").iter() {
            assert!(query["waitMs"].parse::<u64>().expect("waitMs") <= 300);
            assert!(!query.contains_key("since"));
        }
    }

    /// cli, A Wait Outlasts Interruptions (Daemon restarted).
    #[tokio::test]
    async fn a_wait_goes_on_after_a_restart_of_the_server() {
        let directory = tempfile::tempdir().expect("fixture");
        let socket = directory.path().join("api.sock");
        let (router, asked) = answers(&[]);
        let first = Served::at(&socket, router);
        let server = first.server.clone();
        let waiting = tokio::spawn(async move { wait(&server, "job", Some("c1"), None).await });
        while asked.lock().expect("asked").is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        drop(first);
        std::fs::remove_file(&socket).expect("socket");
        tokio::time::sleep(RETRY * 2).await;
        assert!(!waiting.is_finished());
        // A server that is going away says so, and another one takes over.
        let stopping = || async {
            let body = json!({"code":"shutting_down","error":"server is stopping"});
            (axum::http::StatusCode::SERVICE_UNAVAILABLE, Json(body))
        };
        let second = Served::at(
            &socket,
            Router::new().route("/api/jobs/job/wait", get(stopping)),
        );
        tokio::time::sleep(RETRY * 2).await;
        assert!(!waiting.is_finished());
        drop(second);
        let (router, asked) = answers(&[json!("done")]);
        let _third = Served::at(&socket, router);
        let job = waiting.await.expect("task").expect("outcome");
        assert_eq!(job["outcome"], "done");
        assert_eq!(asked.lock().expect("asked")[0]["since"], "c1");
    }

    /// cli, A Wait Outlasts Interruptions (Started during a restart).
    #[tokio::test]
    async fn a_wait_finds_a_server_that_is_just_starting() {
        use super::super::{execute_at, tests::command, Caller};
        let directory = tempfile::tempdir().expect("fixture");
        let socket = directory.path().join("api.sock");
        let gone = Served::at(&socket, Router::new());
        let server = gone.server.clone();
        drop(gone);
        std::fs::remove_file(&socket).expect("socket");
        let run = |line: &'static [&'static str]| {
            let server = server.clone();
            async move { execute_at(command(line), server, &Caller::default()).await }
        };
        let started = Instant::now();
        let error = run(&["wait", "job", "--timeout", "1s"]).await;
        let error = error.expect_err("nobody came");
        assert_eq!(error.value["code"], "request_failed");
        assert!(started.elapsed() >= Duration::from_secs(1), "it looked");

        let waiting = tokio::spawn(run(&["wait", "job", "--timeout", "25s"]));
        tokio::time::sleep(RETRY * 2).await;
        assert!(!waiting.is_finished());
        let (router, asked) = answers(&[json!("done")]);
        let list = json!({"capabilities":["managed-jobs-v1","job-wait-v1"],"jobs":[]});
        let router = router.route("/api/jobs", get(move || async move { Json(list) }));
        let _served = Served::at(&socket, router);
        let (job, exit, _) = waiting.await.expect("task").expect("outcome");
        assert_eq!((&job["outcome"], exit), (&json!("done"), 0));
        // The time until then counts.
        let left = asked.lock().expect("asked")[0]["waitMs"].parse::<u64>();
        assert!(left.expect("waitMs") <= 24_000);
    }

    /// An answer that refuses is none that is missing.
    #[tokio::test]
    async fn a_refusal_ends_a_wait_at_once() {
        let refuse = || async {
            let body = json!({"code":"not_found","error":"job or grant not found"});
            (axum::http::StatusCode::NOT_FOUND, Json(body))
        };
        let served = Served::new(Router::new().route("/api/jobs/job/wait", get(refuse)));
        let started = Instant::now();
        let error = wait(&served.server, "job", None, None).await;
        let error = error.expect_err("refused");
        assert_eq!((&error.value["code"], error.exit), (&json!("not_found"), 1));
        assert!(started.elapsed() < OUTAGE / 2);
        let error = wait(&served.server, "../agents", None, None).await;
        assert_eq!(error.expect_err("no job ID").exit, 2);
    }

    #[test]
    fn durations_have_a_unit_or_are_seconds() {
        for (text, ms) in [
            ("0", 0),
            ("2", 2000),
            ("500ms", 500),
            ("90s", 90_000),
            ("10m", 600_000),
            ("2h", 7_200_000),
            ("168h", 604_800_000),
        ] {
            assert_eq!(duration(text), Ok(Duration::from_millis(ms)), "{text}");
        }
        for text in [
            "",
            "s",
            "-1s",
            "1.5h",
            "1d",
            "169h",
            "99999999999999999999h",
        ] {
            assert!(duration(text).is_err(), "{text}");
        }
    }

    /// cli, Statuses Of A Wait.
    #[test]
    fn the_status_says_what_to_do_about_the_outcome() {
        for (job, expected) in [
            (json!({"outcome":"done","state":"running"}), 0),
            (json!({"outcome":"ended","state":"exited","exitCode":0}), 0),
            (json!({"outcome":"blocked","state":"running"}), 3),
            (json!({"outcome":"idle","state":"running"}), 3),
            (json!({"outcome":"error","state":"running"}), 4),
            (json!({"outcome":"ended","state":"exited","exitCode":7}), 4),
            (
                json!({"outcome":"ended","state":"exited","exitCode":null,"signal":"KILL"}),
                4,
            ),
            (
                json!({"outcome":"ended","state":"interrupted","exitCode":null}),
                4,
            ),
            (json!({"outcome":"timeout","state":"running"}), 124),
        ] {
            assert_eq!(status(&job), expected, "{job}");
        }
    }

    /// cli, A Wait Outlasts Interruptions (Nobody reads the answer).
    #[cfg(unix)]
    #[test]
    fn an_output_without_a_reader_is_closed() {
        use std::os::fd::AsFd;
        let (reader, writer) = std::io::pipe().expect("pipe");
        assert!(!closed(writer.as_fd()));
        drop(reader);
        assert!(closed(writer.as_fd()));
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().expect("pair");
        assert!(!closed(ours.as_fd()));
        drop(theirs);
        assert!(closed(ours.as_fd()));
        let file = tempfile::tempfile().expect("file");
        assert!(!closed(file.as_fd()), "a file is read later");
    }
}

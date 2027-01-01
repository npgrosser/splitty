//! In-process: waits for the program of a job, over real PTYs.

use super::*;
use base64::Engine;
use std::time::Instant;

/// Reports each line it reads, as an agent reports its status. `exit <code>`
/// ends it.
const AGENT: &str = r#"stty -echo; while read -r line; do case $line in exit*) exit "${line#exit }";; *) printf '\033]7501;%s\007' "$line";; esac; done"#;
/// Longer than any wait here needs, for a busy computer.
const LONG: Duration = Duration::from_secs(30);

impl Fixture {
    async fn agent(&self, actor: &Actor) -> JobId {
        self.start(actor.clone(), AGENT).await
    }
    async fn say(&self, id: &JobId, lines: &[&str]) {
        let input = lines.iter().map(|line| format!("{line}\n")).collect();
        let sent = self.jobs.input(&Actor::User, id, input).await;
        assert!(sent.is_ok(), "{:?}", sent.err());
    }
    async fn wait(&self, actor: &Actor, id: &JobId, since: Option<&str>, wait: Duration) -> Value {
        let access = self.jobs.wait(actor, id, since, wait).await;
        access.expect("wait").value.clone()
    }
    /// A wait that runs beside the test.
    fn waiting(&self, actor: &Actor, id: &JobId) -> tokio::task::JoinHandle<Result<Value>> {
        let (jobs, actor, id) = (self.jobs.clone(), actor.clone(), id.clone());
        tokio::spawn(async move {
            let access = jobs.wait(&actor, &id, None, LONG).await;
            access.map(|access| access.value.clone())
        })
    }
    async fn waits(&self, count: usize) -> bool {
        wait_until(Duration::from_secs(5), || self.jobs.waits() == count).await
    }
}

fn cursor(value: &Value) -> &str {
    value["cursor"].as_str().expect("cursor")
}

/// managed-jobs, Waiting For A Job (An agent finishes its turn, An agent needs
/// permission, A dialog before the first prompt).
#[tokio::test]
async fn a_wait_ends_with_the_status_that_stands() {
    if !pty_available() {
        return;
    }
    let f = Fixture::new();
    let user = Actor::User;
    let id = f.agent(&user).await;
    let waiting = f.waiting(&user, &id);
    assert!(f.waits(1).await);
    f.say(&id, &["state=working", "state=done"]).await;
    let done = waiting.await.expect("task").expect("wait");
    assert_eq!(done["outcome"], "done");
    assert_eq!(done["jobId"], id.as_str());
    assert_eq!(done["programStatus"]["state"], "done");
    assert!(f.waits(0).await);
    // One that has been over for a while is answered at once.
    let again = f.wait(&user, &id, None, Duration::ZERO).await;
    assert_eq!(again["outcome"], "done");
    assert_eq!(cursor(&again), cursor(&done));

    let question = base64::engine::general_purpose::STANDARD.encode("approve Bash: make");
    let question = format!("state=blocked:kind=permission:msg={question}");
    f.say(&id, &["state=working", &question]).await;
    let blocked = f.wait(&user, &id, Some(cursor(&done)), LONG).await;
    assert_eq!(blocked["outcome"], "blocked");
    assert_eq!(blocked["programStatus"]["kind"], "permission");
    assert_eq!(blocked["programStatus"]["msg"], "approve Bash: make");

    let id = f.agent(&user).await;
    f.say(&id, &["id=startup/trust:state=blocked:kind=permission"])
        .await;
    let dialog = f.wait(&user, &id, None, LONG).await;
    assert_eq!(dialog["outcome"], "blocked");
    assert_eq!(dialog["programStatus"]["kind"], "permission");
    let job = f.jobs.inspect(&user, &id).await.expect("inspect");
    assert_eq!(job.value["programStatus"], Value::Null, "no root record");
}

/// managed-jobs, Waiting For A Job (Idle before the first turn, The next
/// message was queued) and control-api, Job Wait Responses (Nothing happened in
/// time).
#[tokio::test]
async fn a_turn_that_goes_on_is_no_outcome() {
    if !pty_available() {
        return;
    }
    let f = Fixture::new();
    let id = f.agent(&Actor::User).await;
    let waiting = f.waiting(&Actor::User, &id);
    f.say(&id, &["state=idle"]).await;
    tokio::time::sleep(Duration::from_millis(1300)).await;
    f.say(&id, &["state=working", "state=done", "state=working"])
        .await;
    tokio::time::sleep(Duration::from_millis(1300)).await;
    assert!(!waiting.is_finished());
    let started = Instant::now();
    let working = f
        .wait(&Actor::User, &id, None, Duration::from_millis(400))
        .await;
    assert!(started.elapsed() >= Duration::from_millis(400));
    assert_eq!(working["outcome"], Value::Null);
    assert_eq!(working["programStatus"]["state"], "working");
    f.say(&id, &["state=error"]).await;
    let error = waiting.await.expect("task").expect("wait");
    assert_eq!(error["outcome"], "error");
}

/// managed-jobs, Waiting For A Job (A program without a status, A tool reports
/// its result and exits).
#[tokio::test]
async fn the_end_of_the_program_ends_a_wait() {
    if !pty_available() {
        return;
    }
    let f = Fixture::new();
    let user = Actor::User;
    let id = f.agent(&user).await;
    let waiting = f.waiting(&user, &id);
    f.say(&id, &["exit 7"]).await;
    let ended = waiting.await.expect("task").expect("wait");
    assert_eq!(
        (&ended["outcome"], &ended["state"], &ended["exitCode"]),
        (&json!("ended"), &json!("exited"), &json!(7))
    );
    // Also for whoever knows that already, since nothing follows.
    let again = f.wait(&user, &id, Some(cursor(&ended)), LONG).await;
    assert_eq!(again["outcome"], "ended");

    let id = f.agent(&user).await;
    f.say(&id, &["state=done", "exit 0"]).await;
    let ended = f.wait(&user, &id, None, LONG).await;
    assert_eq!(
        (&ended["outcome"], &ended["exitCode"]),
        (&json!("ended"), &json!(0))
    );
    assert_eq!(ended["programStatus"]["state"], "done");
    assert_eq!(ended["processId"], Value::Null);
}

/// managed-jobs, Waiting For What Comes Next (A follow-up, A short follow-up,
/// Somebody looks at the result, Cursor of another job).
#[tokio::test]
async fn a_cursor_waits_for_what_comes_next() {
    if !pty_available() {
        return;
    }
    let f = Fixture::new();
    let user = Actor::User;
    let id = f.agent(&user).await;
    f.say(&id, &["state=working", "state=done"]).await;
    let first = f.wait(&user, &id, None, LONG).await;
    let known = Some(cursor(&first));
    let short = Duration::from_millis(300);
    let same = f.wait(&user, &id, known, short).await;
    assert_eq!(same["outcome"], Value::Null);
    assert_eq!(same["cursor"], first["cursor"]);

    // A key press turns the result into idle, and it is still the result.
    f.say(&id, &["state=idle"]).await;
    let status = || {
        let job = f.jobs.store.job(&id).expect("job");
        f.jobs.view(&Actor::User, &job)["programStatus"]["state"] == "idle"
    };
    assert!(wait_until(Duration::from_secs(5), status).await);
    let seen = f.wait(&user, &id, known, Duration::from_millis(1300)).await;
    assert_eq!(seen["outcome"], Value::Null);
    let seen = f.wait(&user, &id, None, Duration::ZERO).await;
    assert_eq!(seen["outcome"], "done");

    // The second turn is over before anybody waits for it.
    f.say(&id, &["state=working", "state=done"]).await;
    tokio::time::sleep(Duration::from_millis(1300)).await;
    let second = f.wait(&user, &id, known, Duration::ZERO).await;
    assert_eq!(second["outcome"], "done");
    assert_ne!(second["cursor"], first["cursor"]);

    let other = f.agent(&user).await;
    for (id, since) in [(&other, cursor(&first)), (&id, "no cursor")] {
        let error = f.jobs.wait(&user, id, Some(since), LONG).await;
        let error = error.err().expect("refused");
        assert_eq!((error.status, error.code), (400, "invalid_cursor"));
    }
    let error = f.jobs.wait(&user, &id, None, LONG + short).await;
    assert_eq!(error.err().expect("too long").code, "invalid_request");
}

/// managed-jobs, Waiting For What Comes Next (A question that comes and goes,
/// Out of time beside a question).
#[tokio::test]
async fn a_question_that_comes_and_goes_disturbs_nobody() {
    if !pty_available() {
        return;
    }
    let f = Fixture::new();
    let user = Actor::User;
    let id = f.agent(&user).await;
    let (stays, goes) = (
        "id=beta:state=blocked:kind=permission",
        "id=alpha:state=blocked:kind=permission",
    );
    f.say(&id, &[stays]).await;
    let waiting = f.waiting(&user, &id);
    let started = Instant::now();
    while !waiting.is_finished() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "it never counts"
        );
        for report in [goes, "id=alpha:state=clear"] {
            f.say(&id, &[report]).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    let first = waiting.await.expect("task").expect("wait");
    assert_eq!(first["outcome"], "blocked");
    let short = Duration::from_millis(1300);
    let same = f.wait(&user, &id, Some(cursor(&first)), short).await;
    assert_eq!(same["outcome"], Value::Null);
    assert_eq!(same["cursor"], first["cursor"]);

    // A wait runs out just after the next question, which the one after finds.
    f.say(&id, &["id=beta:state=clear", "state=blocked:kind=question"])
        .await;
    let short = Duration::from_millis(300);
    let late = f.wait(&user, &id, Some(cursor(&first)), short).await;
    assert_eq!(late["outcome"], Value::Null);
    let next = f.wait(&user, &id, Some(cursor(&late)), LONG).await;
    assert_eq!(next["outcome"], "blocked");
    assert_eq!(next["programStatus"]["kind"], "question");
}

/// managed-jobs, Waiting For A Job (The user interrupts the agent).
#[tokio::test]
async fn an_agent_that_stays_idle_waits_for_input() {
    if !pty_available() {
        return;
    }
    let f = Fixture::new();
    let id = f.agent(&Actor::User).await;
    let started = Instant::now();
    f.say(&id, &["state=working", "state=idle"]).await;
    let idle = f.wait(&Actor::User, &id, None, LONG).await;
    assert_eq!(idle["outcome"], "idle");
    assert!(started.elapsed() >= Duration::from_secs(15));
}

/// access-control, Own Jobs Only (Agent guesses another job's identifiers) and
/// Revocation Applies To In-Flight Work (Revoke during a wait for a job);
/// managed-jobs, Bounded Admission (Waits beside log readers).
#[tokio::test]
async fn a_grant_waits_for_its_own_job_while_it_has_it() {
    if !pty_available() {
        return;
    }
    let f = Fixture::new();
    let (a, b) = (f.grant("a"), f.grant("b"));
    let id = f.agent(&a).await;
    let refused = |result: Result<Access>| {
        let error = result.err().expect("refused");
        (error.status, error.code)
    };
    let missing = (404, "not_found");
    assert_eq!(refused(f.jobs.wait(&b, &id, None, LONG).await), missing);
    // Whose job it is comes before what the cursor says.
    let bad = f.jobs.wait(&b, &id, Some("no cursor"), LONG).await;
    assert_eq!(refused(bad), missing);

    let mut readers = Vec::new();
    for _ in 0..8 {
        let (jobs, actor, id) = (f.jobs.clone(), a.clone(), id.clone());
        readers.push(tokio::spawn(async move {
            let query = OutputQuery::default();
            jobs.logs(&actor, &id, query, LONG).await.map(|_| ())
        }));
    }
    let free = || f.jobs.readers.available_permits();
    assert!(wait_until(Duration::from_secs(5), || free() == 120).await);
    let waits: Vec<_> = (0..16).map(|_| f.waiting(&a, &id)).collect();
    assert!(f.waits(16).await);
    let full = f.jobs.wait(&a, &id, None, Duration::ZERO).await;
    assert_eq!(refused(full), (429, "capacity_exceeded"));
    // The user is not held up by what the grant waits for.
    let working = f.wait(&Actor::User, &id, None, Duration::ZERO).await;
    assert_eq!(working["outcome"], Value::Null);

    f.jobs.transfer(&id, b.owner()).await.expect("transfer");
    for wait in waits {
        let error = wait.await.expect("task").expect_err("old owner");
        assert_eq!(error.status, 404);
    }
    assert!(f.waits(0).await);

    let waiting = f.waiting(&b, &id);
    assert!(f.waits(1).await);
    f.jobs
        .revoke(&b.owner().expect("grant"))
        .await
        .expect("revoke");
    let error = waiting.await.expect("task").expect_err("revoked");
    assert_eq!(error.status, 404);
    let job = f.jobs.inspect(&Actor::User, &id).await.expect("inspect");
    assert_eq!(job.value["state"], "running");
}

/// A dropped request frees its place (control-api, Job Wait Responses,
/// Disconnected caller), and an ending service ends the waits.
#[tokio::test]
async fn waits_end_with_their_caller_and_with_the_service() {
    if !pty_available() {
        return;
    }
    let f = Fixture::new();
    let id = f.agent(&Actor::User).await;
    let waiting = f.waiting(&Actor::User, &id);
    assert!(f.waits(1).await);
    waiting.abort();
    assert!(f.waits(0).await);
    let waiting = f.waiting(&Actor::User, &id);
    assert!(f.waits(1).await);
    f.jobs.shutdown().await;
    let ended = waiting.await.expect("task").expect("wait");
    assert_eq!(ended["outcome"], "ended");
}

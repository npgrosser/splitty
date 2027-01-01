use super::*;
use libagentctl::backends::fake::FakeBackend;
use libagentctl::protocol::{
    Delivery, MessageAskOutput, SessionListOutput, SessionReadInput, SessionState, Status,
};
use std::time::Duration;

fn session(address: &str) -> Session {
    let mut snapshot = Session::new(address.parse().unwrap(), SessionState::new(Status::Idle));
    snapshot.can_read = true;
    snapshot.can_receive = true;
    snapshot
}

async fn invoke(ctl: &AgentCtl, args: &[&str]) -> Result<String> {
    let options = Options::try_parse_from(std::iter::once("agentctl").chain(args.iter().copied()))
        .expect("messaging arguments");
    options.execute(async || Ok(ctl.clone())).await
}

#[tokio::test]
async fn cross_tool_messages_keep_the_sender_and_the_reply_reference() {
    let home = tempfile::tempdir().unwrap();
    let codex = FakeBackend::new("codex");
    codex.upsert(session("codex:source"));
    codex.set_identity(Some("source".into()));
    let claude = FakeBackend::new("claude");
    claude.upsert(session("claude:target"));
    claude.auto_reply(Some("Looks good.".into()));
    let ctl = AgentCtl::builder()
        .backend(codex)
        .backend(claude.clone())
        .state_dir(home.path().join("state"))
        .max_sends(5)
        .build()
        .unwrap();
    assert_eq!(invoke(&ctl, &["whoami"]).await.unwrap(), "codex:source");
    let list = invoke(&ctl, &["list", "--backend", "claude", "--json"])
        .await
        .unwrap();
    let list: SessionListOutput = serde_json::from_str(&list).unwrap();
    assert_eq!(list.sessions.len(), 1);
    let to = list.sessions[0].address.as_str();
    assert_eq!(to, "claude:target");
    assert!(invoke(&ctl, &["status", to])
        .await
        .unwrap()
        .starts_with("claude:target\tidle"));
    let question = invoke(&ctl, &["--json", "ask", to, "Review?", "--timeout", "1s"])
        .await
        .unwrap();
    let answer: MessageAskOutput = serde_json::from_str(&question).unwrap();
    assert_eq!(answer.delivery, Delivery::Delivered);
    assert_eq!(answer.reply.text, "Looks good.");
    assert_eq!(claude.sends(), 1);

    let path = home.path().join("reply");
    std::fs::write(&path, "Details\n$HOME\n").unwrap();
    let receipt = invoke(
        &ctl,
        &[
            "send",
            to,
            "--in-reply-to",
            &answer.message_id,
            "--file",
            path.to_str().unwrap(),
        ],
    )
    .await
    .unwrap();
    assert_eq!(claude.sends(), 2);
    let mut read = SessionReadInput::new(to);
    read.last = Some(4);
    let records = ctl.read(read).await.unwrap().entries;
    let sent = &records[2];
    let header = sent.envelope.as_ref().unwrap();
    assert_eq!(receipt, format!("queued {} -> {to}", header.id));
    assert_eq!(header.from, "codex:source");
    assert_eq!(header.in_reply_to.as_ref(), Some(&answer.message_id));
    assert_eq!(sent.text, "Details\n$HOME\n");
    assert_eq!(records[0].text, "Review?");
}

#[tokio::test(start_paused = true)]
async fn no_redirection_or_retry_even_if_delivery_is_uncertain() {
    let fake = FakeBackend::new("claude");
    let mut other = session("claude:other");
    other.name = Some("gone".into());
    fake.upsert(other);
    let mut unavailable = session("claude:offline");
    unavailable.state.status = Status::Offline;
    fake.upsert(unavailable);
    let mut read_only = session("claude:reader");
    read_only.can_receive = false;
    fake.upsert(read_only);
    let ctl = AgentCtl::builder()
        .backend(fake.clone())
        .poll_interval(Duration::from_millis(5))
        .build()
        .unwrap();
    for command in ["send", "ask"] {
        for (target, code) in [
            ("claude:gone", ErrorCode::TargetNotFound),
            ("claude:reader", ErrorCode::SessionCannotReceive),
            ("claude:offline", ErrorCode::SessionCannotReceive),
        ] {
            let error = invoke(&ctl, &[command, target, "hello"]).await.unwrap_err();
            assert_eq!(error.code(), code);
            assert!(!error.as_protocol().request_sent);
        }
    }
    assert_eq!(fake.sends(), 0);

    let error = invoke(&ctl, &["ask", "claude:other", "hello", "--timeout", "20ms"])
        .await
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::Timeout);
    assert!(error.as_protocol().request_sent);
    assert_eq!(fake.sends(), 1);
    fake.fail_delivery(Some(
        Error::new(ErrorCode::BackendUnavailable, "lost").possibly_sent(),
    ));
    let error = invoke(&ctl, &["send", "claude:other", "private text"])
        .await
        .unwrap_err();
    assert!(error.as_protocol().request_sent);
    assert!(error.as_protocol().message_id.is_some());
    assert!(!serde_json::to_string(error.as_protocol())
        .unwrap()
        .contains("private text"));
    assert_eq!(fake.sends(), 2);
}

#[test]
fn messaging_takes_one_text_and_never_resumes_or_impersonates() {
    for command in ["send", "ask"] {
        for invalid in [
            vec![],
            vec!["--stdin", "text"],
            vec!["--file", "path", "--stdin"],
            vec!["--resume", "text"],
            vec!["--no-envelope", "text"],
        ] {
            let args = ["agentctl", command, "claude:target"]
                .into_iter()
                .chain(invalid);
            assert!(Options::try_parse_from(args).is_err());
        }
        assert!(Options::try_parse_from(["agentctl", command, "unqualified", "text"]).is_err());
        assert!(Options::try_parse_from(["agentctl", command, "claude:target", "--stdin"]).is_ok());
    }
}

#[tokio::test(start_paused = true)]
async fn an_observation_error_after_asking_keeps_the_submission_evidence() {
    let fake = FakeBackend::new("claude");
    fake.upsert(session("claude:target"));
    let ctl = AgentCtl::builder().backend(fake.clone()).build().unwrap();
    // Let the first poll submit and enter the wait. On the next lookup the
    // provider returns the same local ID under a different backend.
    let (result, ()) = tokio::join!(
        biased;
        invoke(&ctl, &["ask", "claude:target", "hello"]),
        async {
            assert_eq!(fake.sends(), 1);
            fake.upsert(session("codex:target"));
        }
    );
    let error = result.unwrap_err().into_protocol();
    assert_eq!(error.code, ErrorCode::Incompatible);
    assert!(error.request_sent);
    assert_eq!(error.to.unwrap().as_str(), "claude:target");
    assert!(error.message_id.is_some());
    assert_eq!(fake.sends(), 1);
}

#[test]
fn durations_are_read_as_people_write_them() {
    for (written, milliseconds) in [
        ("30s", 30_000),
        ("10m", 600_000),
        ("1h 30m", 5_400_000),
        ("1h30m", 5_400_000),
        ("2 hours", 7_200_000),
        ("250ms", 250),
        ("1day", 86_400_000),
        ("0s", 0),
        ("0", 0),
        ("0.5s", 500),
        ("1.5h", 5_400_000),
        ("0.25d 1ms", 21_600_001),
    ] {
        assert_eq!(duration_ms(written), Ok(milliseconds), "{written}");
    }
    let too_long = ["99999999999999999999s", "999999999999999999d"];
    for written in [
        "",
        "10",
        "s",
        "-1s",
        ".5s",
        "1.s",
        "1.2.3s",
        "10 parsecs",
        "10m x",
    ]
    .into_iter()
    .chain(too_long)
    {
        assert!(duration_ms(written).is_err(), "{written}");
    }
}

use super::*;
use libagentctl::backends::fake::FakeBackend;

fn session(backend: &str, id: &str) -> Session {
    let mut s = Session::new(
        Address::new(backend, id).unwrap(),
        SessionState::new(Status::Idle),
    );
    s.can_read = true;
    s.can_receive = true;
    s.receive_mode = Some(ReceiveMode::Inbox);
    s
}

fn fixture() -> (AgentCtl, FakeBackend, Session, Target) {
    let fake = FakeBackend::new("fake");
    let s = session("fake", "a08d586d-bfda-57f4-b650-d812b66cf95f");
    fake.upsert(s.clone());
    let ctl = AgentCtl::builder()
        .backend(fake.clone())
        .sender(Sender::External)
        .build()
        .unwrap();
    let target = Target {
        address: s.address.clone(),
        process: None,
    };
    (ctl, fake, s, target)
}

#[tokio::test]
async fn process_identity_requires_unique_live_ancestry_and_start_time() {
    let pid = std::process::id();
    let mut shell = ancestry(pid).await.remove(0);
    let mut claude = session("claude", "one");
    claude.pid = Some(pid);
    let mut other = session("claude", "two");
    other.pid = Some(pid);
    let mut codex = session("codex", "thread");
    codex.cwd = claude.cwd.clone();
    let mut shared = session("opencode", "ses_one");
    shared.pid = Some(pid);
    assert!(automatic(&shell, &[codex, shared]).await.is_none());
    assert_eq!(
        automatic(&shell, &[claude.clone()]).await.unwrap().address,
        claude.address
    );
    assert!(automatic(&shell, &[claude.clone(), other]).await.is_none());
    shell.start += 1;
    assert!(automatic(&shell, &[claude]).await.is_none());
}

#[tokio::test]
async fn explicit_reopen_detects_a_restarted_agent_but_preserves_manual_links() {
    let pid = std::process::id();
    let shell = ancestry(pid).await.remove(0);
    let host = Host::new(
        vec![Arc::new(FakeBackend::new("claude"))],
        receipts::Store(None),
    )
    .unwrap();
    let mut restarted = session("claude", "new");
    restarted.pid = Some(pid);
    let sessions = [restarted];
    let mut selection = Selection::Bound(Target {
        address: Address::new("claude", "old").unwrap(),
        process: Some(Identity {
            pid,
            start: shell.start + 1,
        }),
    });
    assert!(selection
        .resolve(&host, Some(&shell), &sessions)
        .await
        .is_none());
    selection.reopen();
    assert_eq!(
        selection
            .resolve(&host, Some(&shell), &sessions)
            .await
            .unwrap()
            .address,
        sessions[0].address
    );
    let manual = Target::manual(Address::new("codex", "chosen").unwrap());
    let mut selection = Selection::Bound(manual.clone());
    selection.reopen();
    assert_eq!(
        selection.resolve(&host, Some(&shell), &sessions).await,
        Some(manual)
    );
}

#[tokio::test]
async fn clear_needs_both_continuation_and_same_process() {
    let pid = std::process::id();
    let shell = ancestry(pid).await.remove(0);
    let fake = FakeBackend::new("claude");
    let host = Host::new(vec![Arc::new(fake.clone())], receipts::Store(None)).unwrap();
    let mut old = session("claude", "one");
    old.pid = Some(pid);
    let mut next = session("claude", "two");
    next.pid = Some(pid);
    let mut choice = Selection::Detect;
    assert!(choice
        .resolve(&host, Some(&shell), &[old.clone()])
        .await
        .is_some());
    old.state.status = Status::Offline;
    fake.upsert(old.clone());
    assert!(choice
        .resolve(&host, Some(&shell), &[next.clone()])
        .await
        .is_none());
    fake.set_continuation(&old.id, next.address.clone());
    fake.remove(&old.id);
    assert_eq!(
        choice
            .resolve(&host, Some(&shell), &[next.clone()])
            .await
            .unwrap()
            .address,
        next.address
    );
}

#[tokio::test]
async fn exact_send_recovers_without_text_or_retry() {
    let (ctl, fake, s, target) = fixture();
    let tmp = tempfile::tempdir().unwrap();
    let store = receipts::Store(Some(tmp.path().into()));
    fake.auto_reply(Some("Result".into()));
    submit(&ctl, &store, &target, None, "Secret prompt".into())
        .await
        .unwrap();
    let reopened = receipts::Store(Some(tmp.path().into()));
    let rows = reopened.inspect(&ctl, &s.address).await;
    assert!(rows[0].label.contains("completed"), "{rows:?}");
    let file = std::fs::read_dir(tmp.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let path = std::fs::read_dir(file)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let stored = std::fs::read_to_string(path).unwrap();
    assert!(!stored.contains("Secret prompt") && !stored.contains("Result"));
    fake.invalidate_cursors(&s.id);
    assert!(reopened.inspect(&ctl, &s.address).await[0]
        .label
        .contains("cursor invalid"));
    assert_eq!(fake.sends(), 1);
}

#[tokio::test]
async fn possible_submission_never_retries_and_waits_prevent_sends() {
    let (ctl, fake, mut s, target) = fixture();
    let tmp = tempfile::tempdir().unwrap();
    let store = receipts::Store(Some(tmp.path().into()));
    fake.fail_delivery(Some(
        libagentctl::Error::new(ErrorCode::Timeout, "timeout").possibly_sent(),
    ));
    let message = submit(&ctl, &store, &target, None, "Test".into())
        .await
        .unwrap_err();
    assert!(message.contains("uncertain"));
    for _ in 0..2 {
        assert!(store.inspect(&ctl, &s.address).await[0]
            .label
            .contains("uncertain"));
    }
    s.state.waiting_for = Some(WaitingFor::Permission);
    fake.upsert(s.clone());
    assert!(submit(&ctl, &store, &target, None, "Again".into())
        .await
        .is_err());
    s.state.waiting_for = None;
    s.state.stale = Some(true);
    fake.upsert(s.clone());
    assert!(submit(&ctl, &store, &target, None, "Again".into())
        .await
        .is_err());
    assert_eq!(fake.sends(), 1);
}

#[test]
fn pair_calls_only_in_the_same_turn_and_hide_reasoning() {
    let address = Address::new("fake", "s").unwrap();
    let mut call = Activity::new(
        "call",
        address.clone(),
        ActivityKind::ToolCall,
        ActivityStatus::Started,
        "Read",
    );
    call.call_id = Some("id".into());
    let mut result = Activity::new(
        "result",
        address.clone(),
        ActivityKind::ToolResult,
        ActivityStatus::Failed,
        "Output",
    );
    result.call_id = call.call_id.clone();
    let mut other = result.clone();
    other.turn_id = Some("another".into());
    let hidden = Activity::new(
        "hidden",
        address,
        ActivityKind::Reasoning,
        ActivityStatus::Observed,
        "reasoning",
    );
    let paired = paired_tools(vec![call, other, result, hidden]);
    assert_eq!(paired.len(), 2);
    assert_eq!(paired[0].status, ActivityStatus::Failed);
    assert_eq!(paired[0].name, "Read");
}

#[tokio::test]
async fn claude_native_transcript_and_clear_without_a_live_service() {
    use serde_json::json;
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("projects/example");
    std::fs::create_dir_all(&dir).unwrap();
    let mut options = libagentctl::ClaudeOptions::default();
    options.config_dir = Some(home.path().to_owned());
    options.executable = home.path().join("absent");
    let host = Host::new(
        vec![Arc::new(libagentctl::ClaudeBackend::new(options))],
        receipts::Store(None),
    )
    .unwrap();
    let pid = std::process::id();
    let shell = ancestry(pid).await.remove(0);
    let mut old = session("claude", "a08d586d-bfda-57f4-b650-d812b66cf95f");
    old.pid = Some(pid);
    let mut next = session("claude", "729ba819-79e1-4ac4-a08b-42859a11e99b");
    next.pid = Some(pid);
    let records = [
        json!({"type":"user","uuid":"p","sessionId":old.id,"message":{"role":"user","content":"Hello"}}),
        json!({"type":"assistant","uuid":"r","sessionId":old.id,"message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Done"}]}}),
        json!({"type":"continued-in","sessionId":old.id,"continuedInSessionId":next.id}),
    ];
    let data = records
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    std::fs::write(dir.join(format!("{}.jsonl", old.id)), data).unwrap();
    let mut selection = Selection::Detect;
    let mut frame = Frame {
        sessions: vec![old],
        ..Frame::default()
    };
    frame.target = selection
        .resolve(&host, Some(&shell), &frame.sessions)
        .await;
    history(&host, &mut frame, false).await;
    assert_eq!(frame.problem, None);
    assert_eq!(frame.entries.len(), 2);
    assert!(frame.entries[0].is_user_input());
    assert_eq!(frame.entries[1].phase, Some(Phase::Final));
    assert_eq!(
        selection
            .resolve(&host, Some(&shell), std::slice::from_ref(&next))
            .await
            .unwrap()
            .address,
        next.address
    );
}

#[tokio::test]
async fn manual_picker_and_watch_route_only_to_the_displayed_session() {
    let (_, fake, s, target) = fixture();
    let tmp = tempfile::tempdir().unwrap();
    let host = Arc::new(
        Host::new(
            vec![Arc::new(fake.clone())],
            receipts::Store(Some(tmp.path().into())),
        )
        .unwrap(),
    );
    let (catalog, events) = watch::channel(Catalog::default());
    let observer = tokio::spawn(observe(host.ctl.clone(), catalog, true));
    let (tx, requests) = mpsc::channel(4);
    let (frames, mut rx) = watch::channel(Arc::default());
    let worker = tokio::spawn(panel(
        Client {
            shell: None,
            requests,
            frames,
        },
        host,
        events,
    ));
    tokio::time::timeout(Duration::from_secs(5), async {
        rx.wait_for(|f| f.ready).await.unwrap();
        assert!(rx.borrow().target.is_none());
        tx.send(Request::Choose(Some(s.address.clone())))
            .await
            .unwrap();
        rx.wait_for(|f| f.target.as_ref() == Some(&target))
            .await
            .unwrap();
        let (answer, result) = oneshot::channel();
        tx.send(Request::Send(target.clone(), "First".into(), answer))
            .await
            .unwrap();
        result.await.unwrap().unwrap();
        rx.wait_for(|f| !f.entries.is_empty() && !f.delivery.is_empty())
            .await
            .unwrap();
        assert!(rx.borrow().sent_here(&rx.borrow().entries[0]));
        let (resume, paused) = oneshot::channel();
        tx.send(Request::Suspend(paused)).await.unwrap();
        observer.await.unwrap();
        resume.send(()).unwrap();
        rx.changed().await.unwrap();
        rx.wait_for(|f| f.target.as_ref() == Some(&target) && !f.delivery.is_empty())
            .await
            .unwrap();
        assert_eq!(fake.sends(), 1);
        tx.send(Request::Choose(None)).await.unwrap();
        rx.wait_for(|f| f.target.is_none()).await.unwrap();
        let (answer, result) = oneshot::channel();
        tx.send(Request::Send(target, "Stale click".into(), answer))
            .await
            .unwrap();
        assert!(result.await.unwrap().is_err());
        assert_eq!(fake.sends(), 1);
        drop(rx);
        worker.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn another_process_match_before_submission_requires_a_new_choice() {
    let fake = FakeBackend::new("claude");
    let ctl = AgentCtl::builder()
        .backend(fake.clone())
        .sender(Sender::External)
        .build()
        .unwrap();
    let mut first = session("claude", "a08d586d-bfda-57f4-b650-d812b66cf95f");
    first.pid = Some(std::process::id());
    fake.upsert(first.clone());
    let shell = ancestry(std::process::id()).await.remove(0);
    let target = automatic(&shell, &[first]).await.unwrap();
    let mut second = session("claude", "729ba819-79e1-4ac4-a08b-42859a11e99b");
    second.pid = Some(std::process::id());
    fake.upsert(second);
    let tmp = tempfile::tempdir().unwrap();
    let store = receipts::Store(Some(tmp.path().into()));
    assert!(submit(&ctl, &store, &target, Some(&shell), "Hello".into())
        .await
        .is_err());
    assert_eq!(fake.sends(), 0);
    fake.remove("729ba819-79e1-4ac4-a08b-42859a11e99b");
    submit(&ctl, &store, &target, Some(&shell), "Hello".into())
        .await
        .unwrap();
    assert_eq!(fake.sends(), 1);
}

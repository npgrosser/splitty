use super::*;
use libagentctl::backends::fake::FakeBackend;

use splitty_core::pty::{terminal, testing::pty_available};

// The test process itself has no controlling terminal on a CI worker.
// Give the observer the same PTY and foreground job it sees in an app tab.
struct Foreground {
    program: terminal::Spawned,
    dir: tempfile::TempDir,
}

impl Drop for Foreground {
    fn drop(&mut self) {
        let _ = self.program.child.kill();
        let _ = self.program.child.wait();
    }
}

impl Foreground {
    fn start(name: &str, through_shell: bool) -> Option<Self> {
        if !pty_available() {
            assert!(std::env::var_os("SPLITTY_TEST_REQUIRE_AGENT_PTY").is_none());
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        // macOS /bin/sh can exec another program. Use a shell that will
        // keep the fixture's executable name and wait on its private PTY.
        let shell = if cfg!(target_os = "macos") {
            "/bin/bash"
        } else {
            "/bin/sh"
        };
        std::fs::copy(shell, &path).unwrap();
        let mut argv = vec![
            path.to_str().unwrap().to_string(),
            "-c".into(),
            ": > ready; read -r line".into(),
        ];
        if through_shell {
            // Keep the shell alive as an ancestor, like an npm shim. Execute
            // the isolated binary directly via positional arguments.
            argv.splice(
                0..0,
                [
                    "/bin/sh".into(),
                    "-c".into(),
                    r#""$@"; exit $?"#.into(),
                    "fixture".into(),
                ],
            );
        }
        let program = terminal::spawn(&terminal::SessionSpec {
            session_id: "agent-test".into(),
            pane_id: None,
            screen_id: None,
            argv,
            env: vec![],
            cwd: Some(dir.path().to_str().unwrap().to_owned()),
            cols: 80,
            rows: 24,
            managed: false,
            buffer_size: 4096,
        })
        .unwrap();
        let mut this = Self { program, dir };
        let start = std::time::Instant::now();
        // Wait for exec and PTY setup before taking a birth snapshot.
        while !this.dir.path().join("ready").exists() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "fixture startup timed out"
            );
            assert!(
                this.program.child.try_wait().unwrap().is_none(),
                "fixture exited during setup"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        Some(this)
    }

    fn pid(&self) -> u32 {
        self.program.pid.unwrap()
    }
}

#[tokio::test]
async fn codex_in_a_normal_terminal_appears_even_without_a_resume_notice() {
    let Some(terminal) = Foreground::start("codex", true) else {
        return;
    };
    let pid = terminal.pid();
    let shell = ancestry(pid).await.remove(0);
    let fake = FakeBackend::new("codex");
    let mut thread = session("codex", "one");
    thread.state.source = Some(StateSource::Direct);
    fake.upsert(thread.clone());
    let host = Arc::new(Host::new(vec![Arc::new(fake.clone())], receipts::Store(None)).unwrap());
    let (_query, tabs) = watch::channel(Query {
        open: false,
        tabs: vec![Tab {
            route: "local".into(),
            shell: Some(pid),
            link: None,
            picker: false,
        }],
    });
    let (results, mut index) = watch::channel(Arc::default());
    let observer = tokio::spawn(index::run(tabs, results, host.clone()));
    let (requests, commands) = mpsc::channel(4);
    let (frames, mut rx) = watch::channel(Arc::default());
    let events = host.subscribe().await;
    let worker = tokio::spawn(panel(
        Client {
            shell: Some(pid),
            requests: commands,
            frames,
        },
        host,
        events,
    ));
    tokio::time::timeout(Duration::from_secs(12), async {
        index
            .wait_for(|i| {
                i.rows
                    .first()
                    .is_some_and(|r| r.backend == "codex" && r.session.is_none())
            })
            .await
            .unwrap();
        rx.wait_for(|f| f.ready && f.foreground.as_deref() == Some("codex"))
            .await
            .unwrap();
        assert!(
            rx.borrow().target.is_none(),
            "one thread alone grants no link"
        );
        let (backend, owner) = index::frontend(Some(&shell)).await.unwrap();
        assert_eq!(backend, "codex");
        assert_ne!(owner.pid, pid);
        let mut wrong = shell.clone();
        wrong.start += 1;
        assert!(index::frontend(Some(&wrong)).await.is_none());
        requests
            .send(Request::Choose(Some(thread.address.clone())))
            .await
            .unwrap();
        rx.wait_for(|f| f.target.is_some()).await.unwrap();
        let target = rx.borrow().target.clone().unwrap();
        assert_eq!(target.client, Some(owner));
        assert!(!target.automatic());
        let (resume, paused) = oneshot::channel();
        requests.send(Request::Suspend(paused)).await.unwrap();
        resume.send(()).unwrap();
        rx.wait_for(|f| f.resume_sequence == Some(1)).await.unwrap();
        assert_eq!(rx.borrow().target.as_ref(), Some(&target));
        drop(terminal);
        let (answer, result) = oneshot::channel();
        requests
            .send(Request::Send(target, "obsolete".into(), answer))
            .await
            .unwrap();
        assert!(result.await.unwrap().is_err());
        assert_eq!(fake.sends(), 0);
        rx.wait_for(|f| f.target.is_none()).await.unwrap();
        index.wait_for(|i| i.rows.is_empty()).await.unwrap();
        drop(index);
        drop(rx);
        worker.await.unwrap();
        observer.await.unwrap();
    })
    .await
    .unwrap();
}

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
    let target = Target::manual(s.address.clone());
    (ctl, fake, s, target)
}

#[tokio::test]
async fn process_identity_requires_unique_live_ancestry_and_start_time() {
    let Some(terminal) = Foreground::start("claude", false) else {
        return;
    };
    let pid = terminal.pid();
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
    let Some(terminal) = Foreground::start("claude", false) else {
        return;
    };
    let pid = terminal.pid();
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
        client: None,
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

#[cfg(target_os = "macos")]
#[tokio::test]
async fn claude_resume_uses_the_live_registration_even_with_a_node_launcher() {
    let Some(terminal) = Foreground::start("node", false) else {
        return;
    };
    let owner = ancestry(terminal.pid()).await.remove(0);
    assert!(!platform::live_job(&owner, Some("claude")));
    let host = Host::new(
        vec![Arc::new(FakeBackend::new("claude"))],
        receipts::Store(None),
    )
    .unwrap();
    let registered = |id| {
        let mut s = session("claude", id);
        s.pid = Some(owner.pid);
        s.state.source = Some(StateSource::Direct);
        s.ext.insert("kind".into(), "interactive".into());
        s
    };
    let mut choice = Selection::Detect;
    let first = registered("one");
    let second = registered("two");
    for current in [&first, &second] {
        let target = choice
            .resolve(&host, Some(&owner), std::slice::from_ref(current))
            .await
            .unwrap();
        assert_eq!(target.address, current.address);
    }
    let mut wrong = owner.clone();
    wrong.start += 1;
    assert!(!platform::resumed(&wrong, &second).await);
    let mut cached = second.clone();
    cached.state.source = Some(StateSource::Cached);
    assert!(!platform::resumed(&owner, &cached).await);
    let mut stale = second.clone();
    stale.state.stale = Some(true);
    assert!(!platform::resumed(&owner, &stale).await);
    drop(terminal);
    assert!(!platform::resumed(&owner, &second).await);
}

#[tokio::test]
async fn clear_needs_both_continuation_and_same_process() {
    let Some(terminal) = Foreground::start("claude", false) else {
        return;
    };
    let pid = terminal.pid();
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
    submit(
        &ctl,
        &store,
        &target,
        None,
        "Secret prompt".into(),
        libagentctl::new_message_id(),
    )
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
    let message = submit(
        &ctl,
        &store,
        &target,
        None,
        "Test".into(),
        libagentctl::new_message_id(),
    )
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
    assert!(submit(
        &ctl,
        &store,
        &target,
        None,
        "Again".into(),
        libagentctl::new_message_id()
    )
    .await
    .is_err());
    s.state.waiting_for = None;
    s.state.stale = Some(true);
    fake.upsert(s.clone());
    assert!(submit(
        &ctl,
        &store,
        &target,
        None,
        "Again".into(),
        libagentctl::new_message_id()
    )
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
    let mut inputs = BTreeMap::new();
    call.detail = Some("input".into());
    result.detail = Some("output".into());
    let paired = paired_tools(vec![call, other, result, hidden], &mut inputs);
    assert_eq!(paired[0].detail.as_deref(), Some("output"));
    assert_eq!(inputs[&paired[0].id].detail.as_deref(), Some("input"));
    assert_eq!(paired.len(), 2);
    assert_eq!(paired[0].status, ActivityStatus::Failed);
    assert_eq!(paired[0].name, "Read");
}

#[tokio::test]
async fn claude_native_transcript_and_clear_without_a_live_service() {
    let Some(terminal) = Foreground::start("claude", false) else {
        return;
    };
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
    let pid = terminal.pid();
    let shell = ancestry(pid).await.remove(0);
    let mut old = session("claude", "a08d586d-bfda-57f4-b650-d812b66cf95f");
    old.pid = Some(pid);
    let mut next = session("claude", "729ba819-79e1-4ac4-a08b-42859a11e99b");
    next.pid = Some(pid);
    let image = json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="}});
    let records = [
        json!({"type":"user","uuid":"p","permissionMode":"plan","sessionId":old.id,"promptId":"one","imagePasteIds":[31,32],"message":{"role":"user","content":[{"type":"text","text":"Hello [Image #31] and [Image #32]"},image,image]}}),
        json!({"type":"user","uuid":"echo","sessionId":old.id,"promptId":"one","parentUuid":"p","isMeta":true,"turnCompanion":true,"message":{"role":"user","content":[{"type":"text","text":"[Image: source: /test/first.png]"},{"type":"text","text":"[Image: source: /test/second.png]"}]}}),
        json!({"type":"user","uuid":"compact","isCompactSummary":true,"sessionId":old.id,"message":{"role":"user","content":"Automatic recap"}}),
        json!({"type":"user","uuid":"tool","sessionId":old.id,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"img","content":[image]}]}}),
        json!({"type":"assistant","uuid":"output","sessionId":old.id,"message":{"role":"assistant","content":[image]}}),
        json!({"type":"assistant","uuid":"r","effort":"medium","perTurnEffort":"high","sessionId":old.id,"message":{"model":"demo","usage":{"input_tokens":2,"cache_read_input_tokens":9,"cache_creation_input_tokens":3},"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Done"},{"type":"image","source":{"type":"url","url":"file:///tmp/secret"}}]}}),
        json!({"type":"continued-in","sessionId":old.id,"continuedInSessionId":next.id}),
    ];
    let data = records
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    std::fs::write(dir.join(format!("{}.jsonl", old.id)), data).unwrap();
    let mut selection = Selection::Detect;
    let mut frame = Frame {
        sessions: vec![old.clone()],
        ..Frame::default()
    };
    frame.target = selection
        .resolve(&host, Some(&shell), &frame.sessions)
        .await;
    history(&host, &mut frame, false).await;
    assert_eq!(frame.problem, None);
    let observed = frame.context.as_ref().unwrap();
    assert_eq!(observed.input_tokens, Some(14));
    assert_eq!(observed.model.as_deref(), Some("demo"));
    assert_eq!(observed.effort.as_deref(), Some("high"));
    assert_eq!(observed.permissions.as_deref(), Some("plan"));
    assert_eq!(observed.window, None);
    assert_eq!(frame.entries.len(), 4);
    assert!(frame.entries[0].is_user_input());
    assert!(frame.entries[1..].iter().all(|e| !e.is_user_input()));
    assert_eq!(
        frame
            .thumbnails
            .iter()
            .map(|t| t.entry.as_str())
            .collect::<Vec<_>>(),
        ["p", "p", "tool", "output"]
    );
    assert_eq!(
        frame
            .thumbnails
            .iter()
            .map(|t| t.paste_number)
            .collect::<Vec<_>>(),
        [Some(31), Some(32), None, None]
    );
    assert_eq!(frame.entries[3].phase, Some(Phase::Final));
    assert_eq!(
        selection
            .resolve(&host, Some(&shell), std::slice::from_ref(&next))
            .await
            .unwrap()
            .address,
        next.address
    );
    // Preserve literal examples and mixed content even when the path
    // looks identical to the CLI's image bookkeeping.
    let mut literal = records[1].clone();
    literal["isMeta"] = json!(false);
    literal["uuid"] = json!("literal");
    let mut mixed = records[1].clone();
    mixed["message"]["content"][1]["text"] = json!("user text");
    mixed["uuid"] = json!("mixed");
    let mut partial = records[0].clone();
    partial["imagePasteIds"] = json!([11]);
    std::fs::write(
        dir.join(format!("{}.jsonl", old.id)),
        format!("{partial}\n{literal}\n{mixed}\n"),
    )
    .unwrap();
    history(&host, &mut frame, false).await;
    assert_eq!(frame.entries.len(), 3);
    assert!(frame.entries[1].text.starts_with("[Image: source: "));
    assert!(frame.entries[2].text.ends_with("user text"));
    assert!(frame.thumbnails.iter().all(|t| t.paste_number.is_none()));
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
    let observer = tokio::spawn(observe(host.ctl.clone(), catalog, "fake".into()));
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
        let nonce = rx.borrow().next_message_id.clone().unwrap();
        tx.send(Request::Send(target.clone(), "First".into(), answer))
            .await
            .unwrap();
        result.await.unwrap().unwrap();
        rx.wait_for(|f| !f.entries.is_empty() && !f.delivery.is_empty())
            .await
            .unwrap();
        assert!(rx.borrow().sent_here(&rx.borrow().entries[0]));
        assert_eq!(rx.borrow().delivery[0].message_id, nonce);
        assert_ne!(rx.borrow().next_message_id.as_ref(), Some(&nonce));
        assert!(rx.borrow().matches_attempt(&rx.borrow().entries[0], &nonce));
        let (resume, paused) = oneshot::channel();
        tx.send(Request::Suspend(paused)).await.unwrap();
        observer.await.unwrap();
        resume.send(()).unwrap();
        rx.wait_for(|f| f.resume_sequence == Some(1)).await.unwrap();
        // Reopening never emits an intermediate empty picker for this live session.
        assert_eq!(rx.borrow().target.as_ref(), Some(&target));
        assert_eq!(rx.borrow().entries.len(), 1);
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
    let Some(terminal) = Foreground::start("claude", false) else {
        return;
    };
    let fake = FakeBackend::new("claude");
    let ctl = AgentCtl::builder()
        .backend(fake.clone())
        .sender(Sender::External)
        .build()
        .unwrap();
    let mut first = session("claude", "a08d586d-bfda-57f4-b650-d812b66cf95f");
    first.pid = Some(terminal.pid());
    fake.upsert(first.clone());
    let shell = ancestry(terminal.pid()).await.remove(0);
    let target = automatic(&shell, &[first]).await.unwrap();
    let mut second = session("claude", "729ba819-79e1-4ac4-a08b-42859a11e99b");
    second.pid = Some(terminal.pid());
    fake.upsert(second);
    let tmp = tempfile::tempdir().unwrap();
    let store = receipts::Store(Some(tmp.path().into()));
    assert!(submit(
        &ctl,
        &store,
        &target,
        Some(&shell),
        "Hello".into(),
        libagentctl::new_message_id()
    )
    .await
    .is_err());
    assert_eq!(fake.sends(), 0);
    fake.remove("729ba819-79e1-4ac4-a08b-42859a11e99b");
    submit(
        &ctl,
        &store,
        &target,
        Some(&shell),
        "Hello".into(),
        libagentctl::new_message_id(),
    )
    .await
    .unwrap();
    assert_eq!(fake.sends(), 1);
}

#[test]
fn adapter_outage_and_recovery_require_new_session_evidence() {
    let mut catalog = Catalog {
        ready: true,
        ..Default::default()
    };
    let s = session("claude", "live");
    catalog.sessions.insert(s.address.clone(), s.clone());
    assert!(catalog.apply(EventKind::BackendChanged {
        backend_status: BackendStatus::unavailable("claude", ErrorCode::BackendUnavailable, "down"),
    }));
    assert!(catalog.unavailable.contains("claude"));
    assert!(mode(&catalog.sessions[&s.address]).is_none());
    assert!(catalog.apply(EventKind::BackendChanged {
        backend_status: BackendStatus::available("claude"),
    }));
    assert!(catalog.unavailable.is_empty());
    assert!(mode(&catalog.sessions[&s.address]).is_none());
    catalog.apply(EventKind::SessionAdded {
        session: s.address.clone(),
        snapshot: s.clone(),
    });
    assert_eq!(
        mode(&catalog.sessions[&s.address]),
        Some(ReceiveMode::Inbox)
    );
}

#[tokio::test]
async fn agy_presence_before_history_follows_first_and_later_entries_without_sends() {
    use serde_json::json;
    use std::{fs, io::Write};
    let tmp = tempfile::tempdir().unwrap();
    let id = "44ccc99d-3001-4ad3-8800-6a576bf56ec9";
    let presence = tmp.path().join("presence");
    fs::create_dir(&presence).unwrap();
    let lock = fs::File::create(presence.join(format!("{id}.lock"))).unwrap();
    lock.lock().unwrap();
    let mut options = libagentctl::AgyOptions::default();
    options.data_dir = Some(tmp.path().into());
    let host = Arc::new(
        Host::new(
            vec![Arc::new(AgyBackend::new(options))],
            receipts::Store(None),
        )
        .unwrap(),
    );
    let events = host.subscribe().await;
    let (tx, requests) = mpsc::channel(4);
    let (frames, mut rx) = watch::channel(Arc::default());
    let worker = tokio::spawn(panel(
        Client {
            shell: Some(std::process::id()),
            requests,
            frames,
        },
        host,
        events,
    ));
    tokio::time::timeout(Duration::from_secs(12), async {
        #[cfg(target_os = "macos")]
        {
            rx.wait_for(|f| f.ready && !f.sessions.is_empty())
                .await
                .unwrap();
            assert!(rx.borrow().target.is_none());
            assert!(rx.borrow().sessions[0].pid.is_none());
            tx.send(Request::Choose(Some(Address::new("agy", id).unwrap())))
                .await
                .unwrap();
        }
        rx.wait_for(|f| f.selected().is_some()).await.unwrap();
        {
            let frame = rx.borrow();
            assert!(frame.problem.is_none());
            assert_eq!(
                frame.target.as_ref().unwrap().automatic(),
                cfg!(target_os = "linux")
            );
            assert!(!frame.selected().unwrap().can_read);
            assert!(mode(frame.selected().unwrap()).is_none());
        }
        let dir = tmp
            .path()
            .join("brain")
            .join(id)
            .join(".system_generated/logs");
        fs::create_dir_all(&dir).unwrap();
        let mut file = fs::File::create(dir.join("transcript.jsonl")).unwrap();
        for (i, text) in ["First", "Second"].iter().enumerate() {
            let entry = json!({"step_index": i, "type":"PLANNER_RESPONSE",
                "source":"MODEL", "status":"DONE", "content":text});
            writeln!(file, "{entry}").unwrap();
            rx.wait_for(|f| f.entries.len() > i).await.unwrap();
            let frame = rx.borrow();
            assert_eq!(frame.entries[i].text, *text);
            assert!(frame.problem.is_none());
            assert!(mode(frame.selected().unwrap()).is_none());
        }
        drop(tx);
        worker.await.unwrap();
    })
    .await
    .unwrap();
}

#[test]
fn preview_requires_unique_live_root_and_does_not_grant_a_target() {
    for cli in ["codex", "opencode"] {
        let mut s = session(cli, "first");
        s.cwd = Some("/project".into());
        let addr = s.address.clone();
        let mut other = session(cli, "second");
        other.cwd.clone_from(&s.cwd);
        assert!(suggest(&[s.clone(), other.clone()], cli, "/project", None).is_none());
        other.parent = Some(addr.clone());
        assert_eq!(
            suggest(&[s.clone(), other], cli, "/project", None),
            Some(addr.clone())
        );
        assert!(suggest(&[s.clone()], cli, "/other", None).is_none());
        assert!(suggest(&[s.clone()], "claude", "/project", None).is_none());
        let frame = Frame {
            suggestion: Some(addr.clone()),
            sessions: vec![s.clone()],
            ..Default::default()
        };
        let mut wire = serde_json::to_value(frame).unwrap();
        assert!(wire["target"].is_null());
        for key in ["suggestion", "next_message_id", "tool_inputs", "thumbnails"] {
            wire.as_object_mut().unwrap().remove(key);
        }
        let legacy: Frame = serde_json::from_value(wire).unwrap();
        assert!(legacy.selected().is_none());
        s.state.stale = Some(true);
        assert!(suggest(&[s], cli, "/project", None).is_none());
    }
}

#[test]
fn equal_prompt_text_never_reconciles_other_attempts_or_sessions() {
    let a = Address::new("codex", "a").unwrap();
    let frame = Frame {
        target: Some(Target::manual(a.clone())),
        ..Default::default()
    };
    let mut entry = Entry::new("e", a, Author::new(AuthorKind::Unknown, false), "hello");
    let id = libagentctl::new_message_id();
    assert!(!frame.matches_attempt(&entry, &id));
    entry.envelope = Some(Envelope::new(&id, "external"));
    assert!(frame.matches_attempt(&entry, &id));
    assert!(!frame.matches_attempt(&entry, &libagentctl::new_message_id()));
    entry.session = Address::new("codex", "b").unwrap();
    assert!(!frame.matches_attempt(&entry, &id));
}

#[test]
fn codex_title_generation_cannot_compete_with_an_unnamed_user_thread() {
    let mut catalog = Catalog::default();
    let mut user = session("codex", "user");
    user.cwd = Some("/project".into());
    let mut title = session("codex", "title");
    title.cwd.clone_from(&user.cwd);
    title
        .ext
        .insert("thread_source".into(), "thread_title".into());
    for snapshot in [title, user.clone()] {
        catalog.apply(EventKind::SessionAdded {
            session: snapshot.address.clone(),
            snapshot,
        });
    }
    let sessions: Vec<_> = catalog.sessions.into_values().collect();
    assert_eq!(sessions.len(), 1);
    assert_eq!(
        suggest(&sessions, "codex", "/project", None),
        Some(user.address)
    );
}

#[test]
fn shared_directory_narrows_codex_preview_without_overriding_ambiguity() {
    let at = 1_700_000_000;
    let thread = |id, time| {
        let mut s = session("codex", id);
        s.cwd = Some("/project".into());
        s.started_at = Some(
            OffsetDateTime::from_unix_timestamp(time)
                .unwrap()
                .format(&Rfc3339)
                .unwrap(),
        );
        s
    };
    let a = thread("a", at);
    let b = thread("b", at + 30);
    let mut both = vec![a.clone(), b.clone()];
    assert_eq!(
        suggest(&both, "codex", "/project", Some(at)),
        Some(a.address)
    );
    assert_eq!(
        suggest(&both, "codex", "/project", Some(at + 30)),
        Some(b.address)
    );
    assert_eq!(suggest(&both, "codex", "/project", Some(at + 15)), None);
    both.push(thread("c", at + 1));
    assert_eq!(suggest(&both, "codex", "/project", Some(at)), None);
    assert_eq!(
        suggest(
            &both[..1],
            "codex",
            "/project",
            Some(OffsetDateTime::now_utc().unix_timestamp())
        ),
        None
    );
}

#[tokio::test]
async fn stale_manual_client_cannot_send_or_hide_the_new_owner() {
    let Some(terminal) = Foreground::start("claude", false) else {
        return;
    };
    let (ctl, fake, _, mut target) = fixture();
    let shell = ancestry(terminal.pid()).await.remove(0);
    target.client = Some(Identity {
        pid: shell.pid,
        start: shell.start + 1,
    });
    let store = receipts::Store(None);
    assert!(submit(
        &ctl,
        &store,
        &target,
        Some(&shell),
        "Hello".into(),
        libagentctl::new_message_id()
    )
    .await
    .is_err());
    assert_eq!(fake.sends(), 0);
    let mut selection = Selection::Bound(target);
    selection.reopen();
    let mut next = session("claude", "new");
    next.pid = Some(shell.pid);
    let host = Host::new(vec![Arc::new(fake)], store).unwrap();
    let resolved = selection
        .resolve(&host, Some(&shell), std::slice::from_ref(&next))
        .await
        .unwrap();
    assert!(resolved.automatic());
    assert_eq!(resolved.address, next.address);
}

#[tokio::test]
async fn detached_background_worker_does_not_authorize_delivery() {
    let (ctl, fake, mut s, target) = fixture();
    s.backend = "claude".into();
    s.ext.insert("kind".into(), "background".into());
    s.pid = Some(std::process::id());
    assert!(!root(&s));
    fake.upsert(s);
    assert!(submit(
        &ctl,
        &receipts::Store(None),
        &target,
        None,
        "Hello".into(),
        libagentctl::new_message_id()
    )
    .await
    .is_err());
    assert_eq!(fake.sends(), 0);
}

#[tokio::test]
async fn independent_provider_publishes_while_another_is_still_starting() {
    let (_, fake, s, _) = fixture();
    let ctl = AgentCtl::builder()
        .backend(fake)
        .backend(FakeBackend::new("other"))
        .build()
        .unwrap();
    let (catalog, mut events) = watch::channel(Catalog {
        loading: BTreeSet::from(["fake".into(), "other".into()]),
        ..Catalog::default()
    });
    let worker = tokio::spawn(observe(ctl, catalog, "fake".into()));
    tokio::time::timeout(Duration::from_secs(3), async {
        let c = events.wait_for(|c| c.ready).await.unwrap();
        assert_eq!(c.loading, BTreeSet::from(["other".into()]));
        assert!(c.sessions.contains_key(&s.address));
    })
    .await
    .unwrap();
    drop(events);
    tokio::time::timeout(Duration::from_secs(2), worker)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn codex_resume_overrides_a_manual_link_without_reusing_it_on_clear() {
    let owner = Identity { pid: 44, start: 5 };
    let mut previous = session("codex", "previous");
    previous.state.source = Some(StateSource::Direct);
    previous.cwd = Some("/same".into());
    let mut current = session("codex", "current");
    current.state.source = Some(StateSource::Direct);
    current.cwd = previous.cwd.clone();
    let mut manual = Target::manual(previous.address.clone());
    manual.client = Some(owner.clone());
    let mut selection = Selection::Bound(manual.clone());
    selection.reopen();
    assert!(matches!(&selection, Selection::Bound(kept) if kept == &manual));
    let mut notice = CodexResume {
        owner,
        thread: Some("current".into()),
    };
    let host = Host::new(
        vec![Arc::new(FakeBackend::new("codex"))],
        receipts::Store(None),
    )
    .unwrap();
    let sessions = [previous, current];
    for i in [1, 0, 1] {
        notice.thread = Some(sessions[i].id.clone());
        let target = selection
            .resolve_with_notice(&host, None, &sessions, Some(&notice))
            .await
            .unwrap();
        assert_eq!(target.address, sessions[i].address);
        assert!(target.automatic());
    }
    notice.thread = None;
    assert!(selection
        .resolve_with_notice(&host, None, &sessions, Some(&notice))
        .await
        .is_none());
    assert!(matches!(selection, Selection::Detect));
    notice.thread = Some("missing".into());
    assert!(notice.target(&sessions).is_none());
    notice.thread = Some("previous".into());
    let mut stale = sessions[0].clone();
    stale.state.stale = Some(true);
    assert!(notice.target(&[stale]).is_none());
    let mut child = sessions[0].clone();
    child.parent = Some(sessions[1].address.clone());
    assert!(notice.target(&[child]).is_none());
}

#[tokio::test]
async fn codex_lost_notice_blocks_submit_to_a_still_loaded_thread() {
    let fake = FakeBackend::new("codex");
    let mut current = session("codex", "a08d586d-bfda-57f4-b650-d812b66cf95f");
    current.state.source = Some(StateSource::Direct);
    fake.upsert(current.clone());
    let ctl = AgentCtl::builder()
        .backend(fake.clone())
        .sender(Sender::External)
        .build()
        .unwrap();
    let owner = ancestry(std::process::id()).await.remove(0);
    let target = CodexResume {
        owner: owner.clone(),
        thread: Some(current.id.clone()),
    }
    .target(&[current])
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let store = receipts::Store(Some(tmp.path().into()));
    assert_eq!(
        submit(
            &ctl,
            &store,
            &target,
            Some(&owner),
            "stale".into(),
            libagentctl::new_message_id()
        )
        .await,
        Err("Session changed. Check the target.")
    );
    assert_eq!(fake.sends(), 0);
}

#[tokio::test]
async fn process_snapshots_group_task_streams_and_reject_wrong_or_stale_owners() {
    use std::process::Command;
    let tmp = tempfile::tempdir().unwrap();
    let mut s = session("claude", "my-session");
    let pid = std::process::id();
    s.pid = Some(pid);
    let owner = ancestry(pid).await.remove(0);
    let target = Target {
        address: s.address.clone(),
        process: Some(owner),
        client: None,
    };
    let mut frame = Frame {
        target: Some(target),
        sessions: vec![s],
        ..Default::default()
    };
    let dir = tmp
        .path()
        .join(format!("claude-{}", rustix::process::geteuid().as_raw()))
        .join("project");
    let mut children = Vec::new();
    for sid in ["my-session", "my-session", "other-session"] {
        let path = dir.join(sid).join("tasks");
        std::fs::create_dir_all(&path).unwrap();
        let file = std::fs::File::create(path.join("task1.output")).unwrap();
        children.push(
            Command::new("sleep")
                .arg("10")
                .stdout(file)
                .spawn()
                .unwrap(),
        );
    }
    let mut sampler = activity::Sampler::default();
    let sample = sampler.snapshot(&frame).await;
    for c in &mut children {
        let _ = c.kill();
        c.wait().unwrap();
    }
    let tree = sample.unwrap();
    #[cfg(target_os = "linux")]
    assert_eq!(tree.shells.keys().collect::<Vec<_>>(), ["task1"]);
    #[cfg(target_os = "macos")]
    assert!(tree.shells.is_empty());
    for (i, c) in children.iter().enumerate() {
        let process = tree.children.iter().find(|p| p.pid == c.id()).unwrap();
        assert_eq!(
            process.shell.as_deref(),
            (cfg!(target_os = "linux") && i < 2).then_some("task1")
        );
        assert!(!process.command.contains("10"));
    }
    frame.sessions[0].state.stale = Some(true);
    assert!(sampler.snapshot(&frame).await.is_none());
    frame.sessions[0].state.stale = None;
    let after = sampler.snapshot(&frame).await.unwrap();
    assert!(after.shells.is_empty());
    frame
        .target
        .as_mut()
        .unwrap()
        .process
        .as_mut()
        .unwrap()
        .start += 1;
    assert!(sampler.snapshot(&frame).await.is_none());
    frame.target.as_mut().unwrap().process = None;
    assert!(sampler.snapshot(&frame).await.is_none());
    let legacy = serde_json::to_value(&frame).unwrap();
    assert!(legacy.get("processes").is_none() && legacy.get("context").is_none());
    let mut restored: Frame = serde_json::from_value(legacy).unwrap();
    assert!(restored.resume_sequence.is_none() && restored.active_goal.is_none());
    assert!(
        restored.skills.is_empty()
            && !restored.waiting_for_background
            && !restored.foreground_finished
    );
    restored.processes = Some(tree);
    let raw = serde_json::to_string(&restored).unwrap();
    assert!(!raw.contains("task1.output"));
    assert!(serde_json::from_str::<Frame>(&raw).unwrap() == restored);
}

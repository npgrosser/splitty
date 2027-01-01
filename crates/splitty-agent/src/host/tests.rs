use super::*;
use libagentctl::backends::fake::FakeBackend;

use splitty_core::pty::{terminal, testing::pty_available};

// The test process itself has no controlling terminal on a CI worker.
// Give the observer the same PTY and foreground job it sees in an app tab.
pub(super) struct Foreground {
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
    pub(super) fn start(name: &str, through_shell: bool) -> Option<Self> {
        if !pty_available() {
            assert!(std::env::var_os("SPLITTY_TEST_REQUIRE_AGENT_PTY").is_none());
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // macOS /bin/sh can exec another program. Use a shell that will
        // keep the fixture's executable name and wait on its private PTY.
        let shell = if cfg!(target_os = "macos") {
            "/bin/bash"
        } else {
            "/bin/sh"
        };
        // By another process. While this one has the file open for writing, so
        // has every program that another test starts, and nobody can run it.
        let copy = std::process::Command::new("cp")
            .arg(shell)
            .arg(&path)
            .status();
        assert!(copy.unwrap().success());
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

    pub(super) fn pid(&self) -> u32 {
        self.program.pid.unwrap()
    }
}

#[tokio::test]
async fn the_title_of_a_codex_terminal_links_and_follows_its_thread() {
    let Some(terminal) = Foreground::start("codex", true) else {
        return;
    };
    let pid = terminal.pid();
    let shell = ancestry(pid).await.remove(0);
    let fake = FakeBackend::new("codex");
    let thread = |id: &str, name: &str| {
        let mut s = session("codex", id);
        s.name = Some(name.into());
        s.state.source = Some(StateSource::Direct);
        fake.upsert(s.clone());
        s.address
    };
    let alpha = thread("one", "alpha question");
    let beta = thread("two", "beta question");
    fake.set_limits(Some(Ok(used(6))));
    let host = Arc::new(Host::new(vec![Arc::new(fake.clone())], receipts::Store(None)).unwrap());
    let titled = |title: &str| Facts {
        title: Some(title.into()),
        ..Facts::default()
    };
    let shows = |title: &str| Some(titled(title));
    let (query, tabs) = watch::channel(Query {
        tabs: vec![Tab {
            route: "local".into(),
            shell: Some(pid),
            link: None,
            picker: false,
        }],
        ..Query::default()
    });
    let (results, mut index) = watch::channel(Arc::default());
    let observer = tokio::spawn(index::run(tabs, results, host.clone()));
    let (requests, commands) = mpsc::channel(4);
    let (report, facts) = watch::channel(Some(Facts::default()));
    let (frames, mut rx) = watch::channel(Arc::default());
    let events = host.subscribe().await;
    let worker = tokio::spawn(panel(
        Client {
            shell: Some(pid),
            facts,
            requests: commands,
            frames,
        },
        host,
        events,
    ));
    let linked = |address: &Address| {
        let address = address.clone();
        move |f: &Arc<Frame>| {
            f.shown == Some(Shown::Session)
                && f.target.as_ref().is_some_and(|t| t.address == address)
        }
    };
    tokio::time::timeout(Duration::from_secs(12), async {
        rx.wait_for(|f| f.ready && f.shown == Some(Shown::Unclear) && f.compare)
            .await
            .unwrap();
        assert!(rx.borrow().target.is_none(), "two threads, no evidence");
        let row = index
            .wait_for(|i| i.rows.first().is_some_and(|r| r.session.is_none()))
            .await
            .unwrap()
            .clone();
        assert_eq!(row.rows[0].fresh, Some(true));
        let (backend, owner) = index::frontend(Some(&shell)).await.unwrap();
        assert_eq!(backend, "codex");
        assert_ne!(owner.pid, pid);
        assert_eq!(row.rows[0].process.as_ref(), Some(&owner));
        assert_eq!(rx.borrow().process.as_ref(), Some(&owner));
        let mut wrong = shell.clone();
        wrong.start += 1;
        assert!(index::frontend(Some(&wrong)).await.is_none());

        report.send_replace(shows("⠸ beta question | app"));
        rx.wait_for(linked(&beta)).await.unwrap();
        assert_eq!(rx.borrow().target.as_ref().unwrap().process, Some(owner));
        assert!(!rx.borrow().compare);
        assert!(rx.borrow().limits.is_some(), "its name is evidence");
        // `/resume` changes the thread inside the same process.
        report.send_replace(shows("alpha question | app"));
        rx.wait_for(linked(&alpha)).await.unwrap();
        query.send_modify(|q| {
            q.facts
                .insert("local".into(), titled("alpha question | app"));
        });
        index
            .wait_for(|i| {
                let row = i.rows.first().and_then(|r| r.session.as_ref());
                row.is_some_and(|s| s.address == alpha)
            })
            .await
            .unwrap();
        // The other view is open meanwhile. A change is there on return.
        let (resume, paused) = oneshot::channel();
        requests.send(Request::Suspend(paused)).await.unwrap();
        report.send_replace(shows("beta question | app"));
        resume.send(()).unwrap();
        rx.wait_for(|f| f.resume_sequence == Some(1)).await.unwrap();
        assert!(linked(&beta)(&rx.borrow()));

        let target = rx.borrow().target.clone().unwrap();
        drop(terminal);
        let (answer, result) = oneshot::channel();
        requests
            .send(Request::Send(target, "obsolete".into(), answer))
            .await
            .unwrap();
        assert!(result.await.unwrap().is_err());
        assert_eq!(fake.sends(), 0);
        rx.wait_for(|f| f.shown == Some(Shown::Nothing) && f.target.is_none())
            .await
            .unwrap();
        index.wait_for(|i| i.rows.is_empty()).await.unwrap();
        drop(index);
        drop(rx);
        worker.await.unwrap();
        observer.await.unwrap();
    })
    .await
    .unwrap();
}

/// A likely conversation is good enough to read. An older desktop would send
/// there, and a setting would change another thread.
#[tokio::test]
async fn a_guess_authorizes_nothing_and_a_choice_outweighs_it() {
    let Some(terminal) = Foreground::start("codex", true) else {
        return;
    };
    let pid = terminal.pid();
    let fake = FakeBackend::new("codex");
    let mut only = session("codex", "one");
    only.state.source = Some(StateSource::Direct);
    fake.upsert(only.clone());
    fake.set_limits(Some(Ok(used(6))));
    let tmp = tempfile::tempdir().unwrap();
    let store = receipts::Store(Some(tmp.path().into()));
    let host = Arc::new(Host::new(vec![Arc::new(fake.clone())], store).unwrap());
    let open = |report: Option<Facts>| {
        let (requests, commands) = mpsc::channel(4);
        let (frames, rx) = watch::channel(Arc::<Frame>::default());
        let client = Client {
            shell: Some(pid),
            facts: watch::channel(report).1,
            requests: commands,
            frames,
        };
        let host = host.clone();
        tokio::spawn(async move {
            let events = host.subscribe().await;
            panel(client, host, events).await;
        });
        (requests, rx)
    };
    let send = |requests: mpsc::Sender<Request>, target: Target| async move {
        let (answer, result) = oneshot::channel();
        let request = Request::Send(target, "hello".into(), answer);
        requests.send(request).await.unwrap();
        result.await.unwrap()
    };
    tokio::time::timeout(Duration::from_secs(12), async {
        let (requests, mut rx) = open(Some(Facts::default()));
        rx.wait_for(|f| f.target.is_some()).await.unwrap();
        let guess = rx.borrow().target.clone().unwrap();
        assert_eq!(guess.address, only.address);
        assert!(send(requests.clone(), guess.clone()).await.is_err());
        let (answer, result) = oneshot::channel();
        let change = ModelChange {
            model: "any".into(),
            effort: "low".into(),
        };
        let request = Request::SetModel(guess.clone(), change, answer);
        requests.send(request).await.unwrap();
        assert_eq!(
            result.await.unwrap(),
            Err("Session changed. Check the target.")
        );
        // The agent can have another configuration directory and account.
        assert_eq!(rx.borrow().limits, None);
        ask_limits(&requests, true).await;

        let (requests, mut rx) = open(None);
        rx.wait_for(|f| f.suggestion.as_ref() == Some(&only.address))
            .await
            .unwrap();
        assert!(rx.borrow().target.is_none());
        assert_eq!(rx.borrow().limits, None);
        ask_limits(&requests, true).await;
        assert_eq!(fake.limit_queries(), 0);
        assert!(send(requests.clone(), guess).await.is_err());
        assert_eq!(fake.sends(), 0);
        let choice = Request::Choose(Some(only.address.clone()));
        requests.send(choice).await.unwrap();
        rx.wait_for(|f| f.target.is_some()).await.unwrap();
        let chosen = rx.borrow().target.clone().unwrap();
        assert!(!chosen.automatic());
        assert!(rx.borrow().limits.is_some());
        assert_eq!(send(requests, chosen).await, Ok(()));
        assert_eq!(fake.sends(), 1);
    })
    .await
    .unwrap();
}

pub(super) fn session(backend: &str, id: &str) -> Session {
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

#[test]
fn subagent_results_only_take_dated_direct_children_and_bound_the_page() {
    let parent = session("opencode", "ses_parent");
    let mut child = session("opencode", "ses_child");
    child.parent = Some(parent.address.clone());
    child.state.source = Some(StateSource::Direct);
    child.last_completion = Some(Completion::new(
        None,
        Outcome::Interrupted,
        Some("2026-01-01T10:00:00Z".into()),
    ));
    let mut sibling = child.clone();
    sibling.parent = Some(Address::new("opencode", "ses_other").unwrap());
    sibling.id = "ses_otherchild".into();
    sibling.address = Address::new("opencode", &sibling.id).unwrap();
    let mut frame = Frame {
        suggestion: Some(parent.address.clone()),
        sessions: vec![parent, sibling, child],
        ..Frame::default()
    };
    let results = subagent_results(&frame, vec![]);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].outcome, Outcome::Interrupted);
    assert_eq!(results[0].agent.id(), "ses_child");
    frame.sessions[2].state.stale = Some(true);
    assert!(subagent_results(&frame, vec![]).is_empty());
    let events = (0..=PAGE)
        .map(|i| SubagentResult {
            id: i.to_string(),
            ..results[0].clone()
        })
        .collect();
    let recent = subagent_results(&frame, events);
    assert_eq!(recent.len(), PAGE);
    assert_eq!(recent[0].id, "1");
    frame.earlier = true;
    let mut entry = Entry::new(
        "prompt",
        frame.address().unwrap().clone(),
        Author::new(AuthorKind::Unknown, false),
        "Hello",
    );
    entry.at = Some("2026-01-01T11:00:01+01:00".into());
    frame.entries.push(entry);
    assert!(subagent_results(&frame, recent).is_empty());
}

#[test]
fn chat_events_keep_the_turn_of_the_first_visible_message_with_a_coarse_clock() {
    let parent = session("codex", "parent");
    let mut entry = Entry::new(
        "prompt",
        parent.address.clone(),
        Author::new(AuthorKind::Unknown, false),
        "Hello",
    );
    entry.at = Some("2026-01-01T10:00:00.400Z".into());
    entry.turn_id = Some("current".into());
    let frame = Frame {
        earlier: true,
        suggestion: Some(parent.address.clone()),
        sessions: vec![parent],
        entries: vec![entry],
        ..Frame::default()
    };
    let end = |id: &str| ChatEvent {
        id: id.into(),
        at: "2026-01-01T10:00:00Z".into(),
        kind: ChatEventKind::Turn {
            turn_id: Some(id.into()),
            outcome: Outcome::Interrupted,
        },
    };
    assert_eq!(
        recent_events(&frame, vec![end("old"), end("current")]),
        vec![end("current")]
    );
}

#[tokio::test]
async fn claude_native_transcript_without_a_live_service() {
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
    let next = session("claude", "729ba819-79e1-4ac4-a08b-42859a11e99b");
    let image = json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="}});
    let result = json!({"type":"user","uuid":"event","sessionId":old.id,
        "timestamp":"2026-01-01T10:00:00Z","origin":{"kind":"task-notification","producer":"session-task"},
        "message":{"role":"user","content":"<task-notification><task-id>a123</task-id><output-file>hidden</output-file><status>completed</status><summary>Agent \"Review\" finished</summary><result>private</result></task-notification>"}});
    let records = [
        json!({"type":"user","uuid":"p","permissionMode":"plan","sessionId":old.id,"promptId":"one","imagePasteIds":[31,32],"message":{"role":"user","content":[{"type":"text","text":"Hello [Image #31] and [Image #32]"},image,image]}}),
        json!({"type":"user","uuid":"echo","sessionId":old.id,"promptId":"one","parentUuid":"p","isMeta":true,"turnCompanion":true,"message":{"role":"user","content":[{"type":"text","text":"[Image: source: /test/first.png]"},{"type":"text","text":"[Image: source: /test/second.png]"}]}}),
        json!({"type":"user","uuid":"compact","isCompactSummary":true,"sessionId":old.id,"message":{"role":"user","content":"Automatic recap"}}),
        json!({"type":"user","uuid":"tool","sessionId":old.id,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"img","content":[image]}]}}),
        json!({"type":"assistant","uuid":"output","sessionId":old.id,"message":{"role":"assistant","content":[image]}}),
        json!({"type":"assistant","uuid":"r","effort":"medium","perTurnEffort":"high","sessionId":old.id,"message":{"model":"demo","usage":{"input_tokens":2,"cache_read_input_tokens":9,"cache_creation_input_tokens":3},"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Done"},{"type":"image","source":{"type":"url","url":"file:///tmp/secret"}}]}}),
        json!({"type":"assistant","uuid":"resumed","sessionId":old.id,"message":{"model":"<synthetic>","role":"assistant","content":[{"type":"text","text":"No response requested."}]}}),
        result.clone(),
        result,
        json!({"type":"system","subtype":"compact_boundary","sessionId":old.id,
            "uuid":"compact-1","timestamp":"2026-01-01T10:01:00Z"}),
        json!({"type":"continued-in","sessionId":old.id,"continuedInSessionId":next.id}),
    ];
    let data = records
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    std::fs::write(dir.join(format!("{}.jsonl", old.id)), data).unwrap();
    let mut frame = Frame {
        sessions: vec![old.clone()],
        ..Frame::default()
    };
    frame.target = automatic(&shell, &frame.sessions).await;
    history(&host, &mut frame, false, &mut images::Shelf::default()).await;
    assert_eq!(frame.problem, None);
    let observed = frame.context.as_ref().unwrap();
    assert_eq!(observed.input_tokens, Some(14));
    assert_eq!(observed.model.as_deref(), Some("demo"));
    assert_eq!(observed.effort.as_deref(), Some("high"));
    assert_eq!(observed.permissions.as_deref(), Some("plan"));
    assert_eq!(observed.window, None);
    assert_eq!(frame.subagent_results.len(), 1);
    assert_eq!(frame.subagent_results[0].name, "Review");
    assert_eq!(frame.chat_events.len(), 1);
    assert_eq!(frame.chat_events[0].kind, ChatEventKind::Compaction);
    let wire = serde_json::to_string(&frame.subagent_results).unwrap();
    assert!(!wire.contains("hidden") && !wire.contains("private"));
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
    // A setting counts from its command on.
    let said = |text: &str| {
        let text = format!("<local-command-stdout>{text}</local-command-stdout>");
        json!({"type":"user","uuid":text,"sessionId":old.id,
            "message":{"role":"user","content":text}})
    };
    let set = [
        said("Set effort level to max (this session only): Deepest reasoning."),
        said("Set model to `Demo 2 (default)` and saved as your default for new sessions"),
        said("Set effort level to `x`"),
    ];
    let data = records[5..6].iter().chain(&set);
    let data = data.map(|line| format!("{line}\n")).collect::<String>();
    std::fs::write(dir.join(format!("{}.jsonl", old.id)), data).unwrap();
    history(&host, &mut frame, false, &mut images::Shelf::default()).await;
    let observed = frame.context.as_ref().unwrap();
    assert_eq!(observed.effort.as_deref(), Some("max"));
    assert_eq!(observed.model.as_deref(), Some("Demo 2"));
    assert!(frame.subagent_results.is_empty());
    assert!(frame.chat_events.is_empty());
    // Preserve literal examples even when the path looks identical to the
    // CLI's image bookkeeping. Context added by the CLI is no message.
    let mut literal = records[1].clone();
    literal["isMeta"] = json!(false);
    literal["uuid"] = json!("literal");
    let mut skill = records[1].clone();
    skill["message"]["content"] = json!("Base directory for this skill: /test");
    skill["turnCompanion"] = json!(null);
    skill["uuid"] = json!("skill");
    // A message sent while the CLI works carries its blocks as an attachment.
    let queued = json!({"type":"attachment","uuid":"queued","sessionId":old.id,"attachment":{
        "type":"queued_command","source_uuid":"during","origin":{"kind":"human"},
        "imagePasteIds":[7],"prompt":[image,{"type":"text","text":"[Image #7] And this?"}]}});
    let mut partial = records[0].clone();
    partial["imagePasteIds"] = json!([11]);
    std::fs::write(
        dir.join(format!("{}.jsonl", old.id)),
        format!("{partial}\n{literal}\n{skill}\n{queued}\n"),
    )
    .unwrap();
    history(&host, &mut frame, false, &mut images::Shelf::default()).await;
    assert_eq!(frame.entries.len(), 3);
    assert!(frame.entries[1].text.starts_with("[Image: source: "));
    assert_eq!(frame.entries[2].text, "[Image #7] And this?");
    assert_eq!(frame.entries[2].id, "during");
    let numbers = frame.thumbnails.iter().map(|t| t.paste_number);
    assert_eq!(numbers.collect::<Vec<_>>(), [None, None, Some(7)]);
}

/// Returning to the session list restarts Claude Code by the path of its
/// version. The process is then called after the number. The size of its
/// terminal tells which background session it displays.
#[tokio::test]
async fn a_cli_started_by_its_version_is_recognized() {
    let Some(terminal) = Foreground::start("claude/versions/2.1.356", false) else {
        return;
    };
    let shell = ancestry(terminal.pid()).await.remove(0);
    let (cli, owner) = index::frontend(Some(&shell)).await.unwrap();
    assert_eq!(platform::terminal_size(owner.pid), Some((80, 24)));
    assert_eq!((cli, owner), ("claude", shell));
    for (path, expected) in [
        (
            "/home/me/.local/share/claude/versions/2.1.356",
            Some("claude"),
        ),
        ("/opt/claude/versions/2.1.356 (deleted)", Some("claude")),
        ("/home/me/.local/bin/codex", Some("codex")),
        ("/home/me/claude/bin/python3", None),
        ("/home/me/python/versions/3.14", None),
        ("/claude", Some("claude")),
        ("/", None),
    ] {
        assert_eq!(
            index::installed(std::path::Path::new(path)),
            expected,
            "{path}"
        );
    }
}

/// Claude's command can wait seconds for its background service. Its records
/// already name the sessions.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn claude_sessions_are_listed_and_linked_while_its_command_fails() {
    use serde_json::json;
    let Some(terminal) = Foreground::start("claude", false) else {
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let owner = ancestry(terminal.pid()).await.remove(0);
    let id = "a08d586d-bfda-57f4-b650-d812b66cf95f";
    let record = json!({"pid":owner.pid,"procStart":owner.start.to_string(),"sessionId":id,
        "cwd":"/work/app","startedAt":1,"kind":"interactive","status":"idle","name":"not redacted"});
    std::fs::create_dir(home.path().join("sessions")).unwrap();
    let path = home.path().join(format!("sessions/{}.json", owner.pid));
    std::fs::write(path, record.to_string()).unwrap();
    let mut options = libagentctl::ClaudeOptions::default();
    options.config_dir = Some(home.path().to_owned());
    // It reports a version and knows no `agents`.
    options.executable = "/bin/bash".into();
    let host = Host::new(
        vec![Arc::new(libagentctl::ClaudeBackend::new(options))],
        receipts::Store(None),
    )
    .unwrap();
    for _ in 0..2 {
        let list = host.ctl.list(SessionListInput::default()).await.unwrap();
        let mut sessions = list.sessions;
        assert_eq!(sessions.len(), 1);
        assert_eq!(
            (sessions[0].id.as_str(), sessions[0].name.as_deref()),
            (id, None)
        );
        let linked = automatic(&owner, &sessions).await;
        assert!(linked.is_some());
        // An outage ends neither the process nor its conversation. Only
        // sending through the service needs a fresh answer.
        sessions[0].state.stale = Some(true);
        assert_eq!(automatic(&owner, &sessions).await, linked);
        assert_eq!(mode(&sessions[0]), None);
    }
}

/// A subagent that was stopped leaves no final answer. Claude's note beside its
/// transcript names the end, and stays when its parent wakes it, at times at
/// once. Its records name the model and the effort.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_claude_subagent_tells_whether_it_works_and_with_which_effort() {
    use serde_json::json;
    let Some(terminal) = Foreground::start("claude", false) else {
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let owner = ancestry(terminal.pid()).await.remove(0);
    let id = "a08d586d-bfda-57f4-b650-d812b66cf95f";
    let record = json!({"pid":owner.pid,"procStart":owner.start.to_string(),"sessionId":id,
        "cwd":"/work/app","startedAt":1,"kind":"interactive","status":"busy"});
    let subagents = home.path().join(format!("projects/example/{id}/subagents"));
    std::fs::create_dir_all(&subagents).unwrap();
    std::fs::create_dir(home.path().join("sessions")).unwrap();
    let path = home.path().join(format!("sessions/{}.json", owner.pid));
    std::fs::write(path, record.to_string()).unwrap();
    let prompt = json!({"type":"user","uuid":"one","sessionId":id,"message":{"content":"go"}});
    let path = home.path().join(format!("projects/example/{id}.jsonl"));
    std::fs::write(path, format!("{prompt}\n")).unwrap();
    let step = json!({"type":"user","message":{"role":"user",
        "content":[{"type":"tool_result","tool_use_id":"call","content":"done"}]}});
    let answer = json!({"type":"assistant","perTurnEffort":"high","message":{"role":"assistant",
        "model":"claude-one","stop_reason":"end_turn","content":[{"type":"text","text":"Done"}],
        "usage":{"input_tokens":10,"cache_read_input_tokens":90,"output_tokens":1}}});
    let mut call = answer.clone();
    call["message"]["stop_reason"] = "tool_use".into();
    let prompt = json!({"type":"user","message":{"role":"user","content":"go"}});
    let written = OffsetDateTime::parse("2026-01-01T12:00:00Z", &Rfc3339).unwrap();
    // The records with their age in seconds, and the age of the note.
    let cases = [
        ("a1", vec![(9, &call), (0, &answer)], Some(0), Status::Idle),
        ("a2", vec![(9, &call), (0, &step)], None, Status::Busy),
        // The last records can come a moment after the note.
        ("a3", vec![(9, &call), (0, &step)], Some(1), Status::Idle),
        ("a4", vec![(9, &call), (0, &step)], Some(60), Status::Busy),
        // Woken before the note was written, and three seconds after it.
        (
            "a5",
            vec![(1, &answer), (0, &prompt)],
            Some(0),
            Status::Busy,
        ),
        (
            "a6",
            vec![(3, &answer), (2, &prompt), (0, &call)],
            Some(3),
            Status::Busy,
        ),
        // Stopped in its second turn, and right at the beginning of it.
        (
            "a8",
            vec![(20, &answer), (0, &prompt)],
            Some(0),
            Status::Idle,
        ),
        (
            "a7",
            vec![(90, &answer), (80, &prompt), (0, &call)],
            Some(0),
            Status::Idle,
        ),
    ];
    let write = |name: &str, rows: &[(u64, &serde_json::Value)], ended: Option<u64>| {
        let first = [(99, &prompt)];
        let rows = first.iter().chain(rows).enumerate();
        let rows = rows.map(|(n, (age, row))| {
            let mut row = (*row).clone();
            let at = written - Duration::from_secs(*age);
            row["uuid"] = format!("{name}-{n}").into();
            row["sessionId"] = id.into();
            row["agentId"] = name.into();
            row["isSidechain"] = true.into();
            row["timestamp"] = at.format(&Rfc3339).unwrap().into();
            format!("{row}\n")
        });
        let transcript = subagents.join(format!("agent-{name}.jsonl"));
        std::fs::write(&transcript, rows.collect::<String>()).unwrap();
        let note = subagents.join(format!("agent-{name}.meta.json"));
        let mut meta = json!({"agentType":"general-purpose","spawnDepth":1});
        if ended.is_some() {
            meta["finished"] = true.into();
        }
        std::fs::write(&note, meta.to_string()).unwrap();
        let before = Duration::from_secs(ended.unwrap_or(60));
        for (path, at) in [(transcript, written), (note, written - before)] {
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_modified(at.into()).unwrap();
        }
    };
    for (name, rows, ended, _) in &cases {
        write(name, rows, *ended);
    }
    let mut options = libagentctl::ClaudeOptions::default();
    options.config_dir = Some(home.path().to_owned());
    options.executable = "/bin/bash".into();
    let host = Host::new(
        vec![Arc::new(libagentctl::ClaudeBackend::new(options))],
        receipts::Store(None),
    )
    .unwrap();
    let list = host.ctl.list(SessionListInput::default()).await.unwrap();
    for (name, .., status) in cases {
        let child = |s: &&Session| s.id == format!("{id}/subagent/{name}");
        let found = list.sessions.iter().find(child).unwrap();
        assert!(is_subagent(found));
        assert_eq!(found.state.status, status, "{name}");
        assert_eq!(found.ext["effort"], "high", "{name}");
        let mut query = ReadQuery::default();
        query.include_context = true;
        let page = host.adapter("claude").unwrap().read(found, &query).await;
        let context = page.unwrap().context;
        assert_eq!(context.model.as_deref(), Some("claude-one"), "{name}");
        assert_eq!(context.effort.as_deref(), Some("high"), "{name}");
        assert_eq!(context.input_tokens, Some(100), "{name}");
    }

    // Large results hide the last answer. What it told stays.
    let mut large = step.clone();
    large["message"]["content"][0]["content"] = "x".repeat(600 << 10).into();
    write("a2", &[(9, &call), (1, &large), (0, &large)], None);
    let list = host.ctl.list(SessionListInput::default()).await.unwrap();
    let hidden = |s: &&Session| s.id == format!("{id}/subagent/a2");
    let hidden = list.sessions.iter().find(hidden).unwrap();
    assert_eq!(hidden.state.status, Status::Busy);
    assert_eq!(hidden.ext["effort"], "high");

    // Its first answer tells the effort, and it goes on to work.
    let mut silent = call.clone();
    silent["perTurnEffort"].take();
    let (catalog, mut events) = watch::channel(Catalog::default());
    let observer = tokio::spawn(observe(host.ctl.clone(), catalog, "claude".into()));
    for (rows, effort) in [
        (vec![], None),
        (vec![(1, &silent)], None),
        (vec![(1, &silent), (0, &call)], Some("high")),
    ] {
        write("b1", &rows, None);
        let known = events.wait_for(|c| {
            let mut sessions = c.sessions.values();
            let child = sessions.find(|s| s.id == format!("{id}/subagent/b1"));
            child.is_some_and(|child| {
                assert_eq!(child.state.status, Status::Busy);
                child.ext.get("effort").and_then(|v| v.as_str()) == effort
            })
        });
        let known = tokio::time::timeout(Duration::from_secs(10), known).await;
        assert!(known.is_ok(), "{effort:?}");
    }
    observer.abort();
}

/// `←` in Claude Code moves the conversation to the background under a new
/// ID. The new session has no transcript before its next prompt.
#[tokio::test]
async fn a_moved_session_shows_its_earlier_history_until_it_has_its_own() {
    use serde_json::json;
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("projects/example");
    std::fs::create_dir_all(&project).unwrap();
    let mut options = libagentctl::ClaudeOptions::default();
    options.config_dir = Some(home.path().to_owned());
    let host = Host::new(
        vec![Arc::new(libagentctl::ClaudeBackend::new(options))],
        receipts::Store(None),
    )
    .unwrap();
    let first = "a08d586d-bfda-57f4-b650-d812b66cf95f";
    let second = "729ba819-79e1-4ac4-a08b-42859a11e99b";
    let third = "5b1f8a5e-1f0e-4c55-9f3e-0a4f2f9b7c11";
    let write = |id: &str, text: &str| {
        let line = json!({"type":"user","uuid":text,"sessionId":id,"origin":{"kind":"human"},
            "timestamp":"2026-01-01T00:00:00.000Z",
            "message":{"role":"user","content":text}});
        std::fs::write(project.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
    };
    let moved = |id: &str, from: &str| {
        let job = home.path().join("jobs").join(&id[..8]);
        std::fs::create_dir_all(&job).unwrap();
        let state = json!({"sessionId":id,"movedFromSessionId":from,
            "createdAt":"2026-01-01T00:00:01.000Z"});
        std::fs::write(job.join("state.json"), state.to_string()).unwrap();
    };
    let mut frame = Frame {
        sessions: vec![session("claude", third)],
        target: Some(Target::manual(Address::new("claude", third).unwrap())),
        ..Frame::default()
    };
    let mut seen = None;
    let mut read = async |frame: &mut Frame| {
        let last = std::mem::take(frame);
        frame.sessions.clone_from(&last.sessions);
        frame.target.clone_from(&last.target);
        refresh_history(
            &host,
            frame,
            &last,
            false,
            &mut seen,
            &mut images::Shelf::default(),
        )
        .await;
        frame
            .entries
            .iter()
            .map(|e| e.text.clone())
            .collect::<Vec<_>>()
    };
    write(first, "before the move");
    moved(third, second);
    assert!(read(&mut frame).await.is_empty(), "an unknown origin");
    moved(second, first);
    assert_eq!(read(&mut frame).await, ["before the move"]);
    assert_eq!(frame.entries[0].session.id(), third);
    // Claude names a moved or reopened session before it has a message.
    for id in [second, third] {
        let title = json!({"type":"ai-title","aiTitle":"Export","sessionId":id});
        let mode = json!({"type":"mode","mode":"normal","sessionId":id});
        std::fs::write(
            project.join(format!("{id}.jsonl")),
            format!("{title}\n{mode}\n"),
        )
        .unwrap();
        assert_eq!(read(&mut frame).await, ["before the move"]);
    }
    write(third, "after the move");
    assert_eq!(read(&mut frame).await, ["after the move"]);
    // A compaction before the move keeps the last messages under their IDs
    // and leaves the others in the old transcript.
    let row = |id: &str, n: u32| {
        let text = format!("message {n}");
        json!({"type":"user","uuid":text,"sessionId":id,"origin":{"kind":"human"},
            "timestamp":format!("2026-01-01T00:{n:02}:00.000Z"),
            "message":{"role":"user","content":text}})
    };
    let lines = |rows: Vec<serde_json::Value>| {
        let lines = rows.iter().map(|row| format!("{row}\n"));
        lines.collect::<String>()
    };
    let first_rows = (1..=6).chain([9]).map(|n| row(first, n)).collect();
    std::fs::write(project.join(format!("{first}.jsonl")), lines(first_rows)).unwrap();
    let origin = json!({"type":"derived-from","sessionId":third,"sessions":[
        {"type":"claude_code_session","id":first,"via":"compact"}]});
    let boundary = json!({"type":"system","subtype":"compact_boundary","sessionId":third,
        "timestamp":"2026-01-01T00:06:30.000Z"});
    let kept = [2, 6, 7].map(|n| row(third, n));
    let moved_rows = lines([vec![origin.clone(), boundary], kept.to_vec()].concat());
    std::fs::write(project.join(format!("{third}.jsonl")), &moved_rows).unwrap();
    // The job of a restarted session no longer names its origin.
    std::fs::write(
        home.path()
            .join("jobs")
            .join(&third[..8])
            .join("state.json"),
        json!({"sessionId":third}).to_string(),
    )
    .unwrap();
    let whole = (1..=7).map(|n| format!("message {n}")).collect::<Vec<_>>();
    assert_eq!(read(&mut frame).await, whole);
    // The computer stopped while Claude wrote.
    let path = project.join(format!("{first}.jsonl"));
    let data = std::fs::read_to_string(&path).unwrap();
    let torn = data.replacen("\n", "\n{\"type\":\"us\n\0\0\0\0\n\0\0", 1);
    std::fs::write(&path, torn).unwrap();
    std::fs::write(project.join(format!("{third}.jsonl")), &moved_rows).unwrap();
    assert_eq!(read(&mut frame).await, whole);
    // A branch has its own copy. Its origin goes on without it.
    let rows = [vec![origin], kept.to_vec()].concat();
    std::fs::write(project.join(format!("{third}.jsonl")), lines(rows)).unwrap();
    assert_eq!(
        read(&mut frame).await,
        ["message 2", "message 6", "message 7"]
    );
    // Only session IDs name files.
    std::fs::remove_file(project.join(format!("{third}.jsonl"))).unwrap();
    moved(third, "../../elsewhere");
    assert!(read(&mut frame).await.is_empty());
}

/// The origin of a moved or copied session can go on without it.
#[tokio::test]
async fn a_history_ends_where_the_session_left_its_origin() {
    use serde_json::{json, Value};
    const A: &str = "a08d586d-bfda-57f4-b650-d812b66cf95f";
    const B: &str = "729ba819-79e1-4ac4-a08b-42859a11e99b";
    const C: &str = "5b1f8a5e-1f0e-4c55-9f3e-0a4f2f9b7c11";
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("projects/example");
    std::fs::create_dir_all(&project).unwrap();
    let mut options = libagentctl::ClaudeOptions::default();
    options.config_dir = Some(home.path().to_owned());
    let backend = libagentctl::ClaudeBackend::new(options);
    let at = |ms: u64| {
        let (s, ms) = (ms / 1000, ms % 1000);
        format!(
            "2026-01-01T{:02}:{:02}:{:02}.{ms:03}Z",
            s / 3600,
            s / 60 % 60,
            s % 60
        )
    };
    let said = |id: &str, ms: u64| {
        json!({"type":"user","uuid":format!("m{ms}"),"sessionId":id,"timestamp":at(ms),
            "origin":{"kind":"human"},"message":{"role":"user","content":format!("m{ms}")}})
    };
    let image = |id: &str, ms: u64| {
        let mut row = said(id, ms);
        row["message"]["content"] = json!([{"type":"text","text":"look"},{"type":"image",
            "source":{"type":"base64","media_type":"image/png","data":"AAAA"}}]);
        row
    };
    let boundary =
        |ms: u64| json!({"type":"system","subtype":"compact_boundary","timestamp":at(ms)});
    let from = |id: &str| json!({"type":"derived-from","sessions":[{"id":id,"via":"compact"}]});
    let title = || json!({"type":"ai-title","aiTitle":"Export"});
    let write = |id: &str, rows: &[Value]| {
        let rows = rows
            .iter()
            .map(|row| format!("{row}\n"))
            .collect::<String>();
        std::fs::write(project.join(format!("{id}.jsonl")), rows).unwrap();
    };
    let job = |id: &str, state: Value| {
        let dir = home.path().join("jobs").join(&id[..8]);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("state.json"), state.to_string()).unwrap();
    };
    let read = async |id: &str| {
        let mut query = ReadQuery::default();
        query.recent = true;
        query.last = Some(100);
        query.include_images = true;
        let page = backend.read(&session("claude", id), &query).await.unwrap();
        let ids = page
            .entries
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>();
        (ids.join(" "), page.images.into_items().len())
    };

    // Two messages in the second of the compaction, then the origin fills
    // more than a page, with a picture at its end.
    let mut origin = vec![said(A, 1000), said(A, 5100), said(A, 5101)];
    origin.extend((0..150).map(|n| said(A, 60_000 + n)));
    origin.push(image(A, 70_000));
    write(A, &origin);
    write(B, &[from(A), boundary(5105), said(B, 9000)]);
    assert_eq!(read(B).await, ("m1000 m5100 m5101 m9000".into(), 0));

    // The start of the displayed page is already in the new transcript.
    // Walking back past it must not admit later work of the origin,
    // present retained messages twice or stop at a second compaction.
    let before = async |id: &str, first: &str, limit| {
        let session = session("claude", id);
        let page = backend.earlier(&session, first, limit).await.unwrap();
        assert!(page.iter().all(|e| e.session == session.address));
        page.into_iter().map(|e| e.id).collect::<Vec<_>>().join(" ")
    };
    let mut rows = vec![from(A), boundary(5105), said(A, 5100), said(A, 5101)];
    rows.extend((0..180).map(|i| said(B, 9000 + i)));
    write(B, &rows);
    write(C, &[from(B), boundary(9500), said(C, 10000)]);
    assert_eq!(before(C, "m10000", 2).await, "m9178 m9179");
    assert_eq!(before(C, "m9001", 6).await, "m1000 m5100 m5101 m9000");
    assert_eq!(before(C, "m5101", 6).await, "m1000 m5100");
    assert_eq!(before(B, "m5100", 6).await, "m1000");
    assert_eq!(before(B, "m1000", 6).await, "");
    let s = session("claude", C);
    assert!(backend.earlier(&s, "m70000", 6).await.is_err());
    // Not all retained records are adjacent. The origin fills a gap
    // even if the new transcript already contains a whole page of text.
    write(
        B,
        &[
            from(A),
            boundary(5105),
            said(A, 1000),
            said(A, 5101),
            said(B, 9000),
        ],
    );
    assert_eq!(before(B, "m9000", 2).await, "m5100 m5101");
    // Equal timestamps do not erase the order of the records. The row
    // following the anchor in both files belongs to the page already shown.
    let mut later = said(A, 5101);
    later["uuid"] = json!("later");
    origin.insert(3, later.clone());
    write(A, &origin);
    write(B, &[from(A), boundary(5105), said(A, 5101), later]);
    assert_eq!(before(B, "m5101", 1).await, "m5100");
    origin.remove(3);
    write(A, &origin);
    // A row can span several chunks of the reverse reader.
    let mut large = said(B, 8000);
    large["message"]["content"] = json!("é".repeat(155_000));
    write(B, &[from(A), boundary(5105), large, said(B, 9000)]);
    assert_eq!(before(B, "m9000", 3).await, "m5100 m5101 m8000");
    assert_eq!(read(B).await.0, "m1000 m5100 m5101 m8000 m9000");
    write(B, &[from(A), boundary(5105), said(B, 9000)]);

    // Moved, without a message of its own.
    job(
        C,
        json!({"sessionId":C,"movedFromSessionId":A,"createdAt":at(6000)}),
    );
    write(C, &[title()]);
    assert_eq!(read(C).await.0, "m1000 m5100 m5101");
    // A copy alone says nothing about the time.
    std::fs::remove_dir_all(home.path().join("jobs")).unwrap();
    write(C, &[from(A), title()]);
    assert_eq!(read(C).await.0, "");

    // Moved twice before the next message.
    job(
        B,
        json!({"sessionId":B,"movedFromSessionId":A,"createdAt":at(6000)}),
    );
    job(
        C,
        json!({"sessionId":C,"movedFromSessionId":B,"createdAt":at(7000)}),
    );
    write(B, &[title()]);
    write(C, &[title()]);
    assert_eq!(read(C).await.0, "m1000 m5100 m5101");
    write(C, &[title(), boundary(5200), said(C, 9000)]);
    assert_eq!(read(C).await.0, "m1000 m5100 m5101 m9000");

    // The session in between went on alone. So did the first one, and the
    // compaction came later than both moves.
    write(B, &[title(), said(B, 8000)]);
    write(C, &[title(), boundary(75_000), said(C, 80_000)]);
    assert_eq!(read(C).await, ("m1000 m5100 m5101 m80000".into(), 0));

    // The same before the first prompt after the compaction.
    write(C, &[title(), boundary(75_000)]);
    assert_eq!(read(C).await.0, "m1000 m5100 m5101");
    // A move without its time.
    job(C, json!({"sessionId":C,"movedFromSessionId":B}));
    write(C, &[title(), boundary(75_000), said(C, 80_000)]);
    assert_eq!(read(C).await, ("m80000".into(), 0));
    // A copy that compacted itself, long after its origin went on.
    std::fs::remove_dir_all(home.path().join("jobs")).unwrap();
    for via in [
        json!([{"id":A,"via":"fork"}]),
        json!([{"id":A,"via":"compact"},{"id":A,"via":"fork"},{"id":C,"via":"compact"}]),
    ] {
        let mut own = boundary(75_000);
        own["timestamp"] = json!(1_767_225_675_000_u64);
        write(
            C,
            &[
                json!({"type":"derived-from","sessions":via}),
                own,
                said(C, 80_000),
            ],
        );
        assert_eq!(read(C).await, ("m80000".into(), 0));
    }

    // The first own message, behind zeros or sent during a turn.
    let path = project.join(format!("{C}.jsonl"));
    std::fs::write(&path, format!("{}\n\0\0{}\n", title(), said(C, 9000))).unwrap();
    assert_eq!(read(C).await.0, "m9000");
    let queued = json!({"type":"attachment","uuid":"q","sessionId":C,"timestamp":at(9000),
        "attachment":{"type":"queued_command","origin":{"kind":"human"},"prompt":"also this"}});
    write(C, &[title(), queued]);
    assert_eq!(read(C).await.0, "q");
}

#[tokio::test]
async fn an_opencode_subagent_finishes_without_changing_parent_history() {
    let fake = FakeBackend::new("opencode");
    let parent = session("opencode", "ses_parent");
    fake.upsert(parent.clone());
    let mut child = session("opencode", "ses_child");
    child.parent = Some(parent.address.clone());
    child.state.source = Some(StateSource::Direct);
    let host = Host::new(vec![Arc::new(fake.clone())], receipts::Store(None)).unwrap();
    let mut last = Frame::default();
    let mut revision = None;
    let mut shelf = images::Shelf::default();
    for outcome in [None, Some(Outcome::Completed), Some(Outcome::Failed), None] {
        child.last_completion = outcome
            .map(|outcome| Completion::new(None, outcome, Some("2026-01-01T10:00:00Z".into())));
        let mut frame = Frame {
            sessions: vec![parent.clone(), child.clone()],
            target: Some(Target::manual(parent.address.clone())),
            ..Frame::default()
        };
        refresh_history(&host, &mut frame, &last, false, &mut revision, &mut shelf).await;
        assert_eq!(frame.subagent_results.first().map(|r| r.outcome), outcome);
        assert_eq!(fake.reads(), 1);
        last = frame;
    }
}

/// Some histories have no figures about their usage, however often one asks.
#[tokio::test]
async fn open_details_read_an_unchanged_history_once() {
    let (_, fake, session, target) = fixture();
    let host = Host::new(vec![Arc::new(fake.clone())], receipts::Store(None)).unwrap();
    let mut last = Frame::default();
    let mut revision = None;
    let mut shelf = images::Shelf::default();
    for round in 0..4 {
        // The desktop tells late that it reads files.
        shelf.files = round == 3;
        let mut frame = Frame {
            sessions: vec![session.clone()],
            target: Some(target.clone()),
            ..Frame::default()
        };
        refresh_history(&host, &mut frame, &last, true, &mut revision, &mut shelf).await;
        if round == 0 {
            frame.chat_events.push(ChatEvent {
                id: "c".into(),
                at: "2026-01-01T10:01:00Z".into(),
                kind: ChatEventKind::Compaction,
            });
            frame.subagent_results.push(SubagentResult {
                id: "1".into(),
                name: "Review".into(),
                agent: Address::new("fake", "child").unwrap(),
                outcome: Outcome::Completed,
                at: "2026-01-01T10:00:00Z".into(),
                duration_ms: None,
            });
        }
        assert_eq!(frame.subagent_results.len(), usize::from(round < 3));
        assert_eq!(frame.chat_events.len(), usize::from(round < 3));
        assert_eq!(
            (frame.problem.as_deref(), frame.usage.as_deref()),
            (None, None)
        );
        last = frame;
        assert_eq!(fake.reads(), if round == 3 { 2 } else { 1 });
    }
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
            facts: watch::channel(None).1,
            requests,
            frames,
        },
        host,
        events,
    ));
    // What each update says about the history.
    let mut updates = rx.clone();
    let (note, mut notes) = mpsc::unbounded_channel();
    let witness = tokio::spawn(async move {
        while updates.changed().await.is_ok() {
            let f = updates.borrow_and_update();
            let page = f.address().is_some().then_some(f.entries.len());
            let _ = note.send((f.resume_sequence, page, f.history_read));
        }
    });
    let mut said = move || {
        let mut said: Vec<_> = std::iter::from_fn(|| notes.try_recv().ok()).collect();
        said.dedup();
        said
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        rx.wait_for(|f| f.ready).await.unwrap();
        assert!(rx.borrow().target.is_none());
        assert_eq!(rx.borrow().history_read, Some(true), "none to read");
        said();
        tx.send(Request::Choose(Some(s.address.clone())))
            .await
            .unwrap();
        rx.wait_for(|f| f.target.as_ref() == Some(&target) && f.history_read == Some(true))
            .await
            .unwrap();
        // It names the conversation before it reads it.
        assert_eq!(
            said(),
            [
                (Some(0), Some(0), Some(false)),
                (Some(0), Some(0), Some(true))
            ]
        );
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
        said();
        resume.send(()).unwrap();
        rx.wait_for(|f| f.resume_sequence == Some(1)).await.unwrap();
        // Reopening never emits an intermediate empty picker for this live session.
        assert_eq!(rx.borrow().target.as_ref(), Some(&target));
        assert_eq!(rx.borrow().entries.len(), 1);
        rx.wait_for(|f| f.target.as_ref() == Some(&target) && !f.delivery.is_empty())
            .await
            .unwrap();
        // The page from before is one that was read.
        let back = said();
        assert!(!back.is_empty());
        for update in back {
            assert_eq!(update, (Some(1), Some(1), Some(true)));
        }
        assert_eq!(fake.sends(), 1);
        tx.send(Request::Choose(None)).await.unwrap();
        rx.wait_for(|f| f.target.is_none()).await.unwrap();
        let (answer, result) = oneshot::channel();
        tx.send(Request::Send(target, "Stale click".into(), answer))
            .await
            .unwrap();
        assert!(result.await.unwrap().is_err());
        assert_eq!(fake.sends(), 1);
        witness.abort();
        drop(rx);
        worker.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_goal_comes_with_its_words_until_it_is_met() {
    use serde_json::json;
    let id = "a08d586d-bfda-57f4-b650-d812b66cf95f";
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("projects/example");
    std::fs::create_dir_all(&project).unwrap();
    let mut options = libagentctl::ClaudeOptions::default();
    options.config_dir = Some(home.path().to_owned());
    let backend = libagentctl::ClaudeBackend::new(options);
    let mut rows = String::new();
    for met in [false, true] {
        let row = json!({"type":"attachment","sessionId":id,"timestamp":"2026-01-01T00:00:00.000Z",
            "attachment":{"type":"goal_status","met":met,"condition":" All tests pass "}});
        rows.push_str(&format!("{row}\n"));
        std::fs::write(project.join(format!("{id}.jsonl")), &rows).unwrap();
        let goal = backend.goal(&session("claude", id)).await.unwrap().unwrap();
        assert_eq!(goal.active, !met);
        assert_eq!(goal.objective.as_deref(), Some("All tests pass"));
    }
}

/// Claude Code shows some words between its steps as a summary and keeps them
/// with its thinking.
#[tokio::test]
async fn a_summary_is_read_and_other_thinking_is_not() {
    use serde_json::json;
    let id = "a08d586d-bfda-57f4-b650-d812b66cf95f";
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("projects/example");
    std::fs::create_dir_all(&project).unwrap();
    let thought = |uuid: &str, display: Option<&str>, text: &str| {
        let mut row = json!({"type":"assistant","uuid":uuid,"sessionId":id,
            "timestamp":"2026-01-01T00:00:00.000Z","message":{"role":"assistant",
            "stop_reason":"end_turn","content":[
                {"type":"thinking","thinking":text,"signature":"PRIVATE"}]}});
        if let Some(display) = display {
            row["thinkingDisplay"] = display.into();
        }
        format!("{row}\n")
    };
    let rows = [
        thought("shown", Some("updates"), "Both checks found it."),
        thought("empty", Some("updates"), ""),
        thought("omitted", Some("omitted"), "PRIVATE"),
        thought("older", None, "PRIVATE"),
    ];
    std::fs::write(project.join(format!("{id}.jsonl")), rows.concat()).unwrap();
    let mut options = libagentctl::ClaudeOptions::default();
    options.config_dir = Some(home.path().to_owned());
    let backend = libagentctl::ClaudeBackend::new(options);
    let mut query = ReadQuery::default();
    query.recent = true;
    query.last = Some(100);
    let page = backend.read(&session("claude", id), &query).await.unwrap();
    let [entry] = &page.entries[..] else {
        panic!("{:?}", page.entries)
    };
    assert_eq!(
        (entry.id.as_str(), entry.text.as_str()),
        ("shown", "Both checks found it.")
    );
    // It ends no turn, whatever stands in its record.
    assert_eq!(entry.phase, Some(Phase::Summary));
    assert!(!format!("{page:?}").contains("PRIVATE"));
}

/// Nothing says which conversation the terminal has, so the user picked one.
#[tokio::test]
async fn a_foreign_subagent_does_not_replace_a_picked_conversation() {
    let fake = FakeBackend::new("claude");
    let (own, other) = (session("claude", "own"), session("claude", "other"));
    let mut foreign = session("claude", "foreign");
    // As older versions of Claude Code record it.
    let root = other.address.to_string();
    foreign.ext.insert("kind".into(), "subagent".into());
    foreign.ext.insert("root_session".into(), root.into());
    assert!(is_subagent(&foreign) && !listed(&foreign));
    for s in [&own, &other, &foreign] {
        fake.upsert(s.clone());
    }
    let listing = fake.clone();
    let host = Host::new(vec![Arc::new(fake)], receipts::Store(None)).unwrap();
    let host = Arc::new(host);
    let (catalog, events) = watch::channel(Catalog::default());
    let observer = tokio::spawn(observe(host.ctl.clone(), catalog, "claude".into()));
    let (tx, requests) = mpsc::channel(4);
    let (frames, mut rx) = watch::channel(Arc::default());
    let (_facts, facts) = watch::channel(Some(Facts::default()));
    let client = Client {
        shell: None,
        facts,
        requests,
        frames,
    };
    let worker = tokio::spawn(panel(client, host, events));
    tokio::time::timeout(Duration::from_secs(10), async {
        let shows = |f: &Arc<Frame>, s: &Session| f.address() == Some(&s.address);
        rx.wait_for(|f| f.ready).await.unwrap();
        for (choice, shown) in [(&own, &own), (&foreign, &own), (&other, &other)] {
            let choice = Request::Choose(Some(choice.address.clone()));
            tx.send(choice).await.unwrap();
            rx.wait_for(|f| shows(f, shown)).await.unwrap();
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(shows(&rx.borrow(), shown));
        }
        let choice = Request::Choose(Some(foreign.address.clone()));
        tx.send(choice).await.unwrap();
        rx.wait_for(|f| shows(f, &foreign)).await.unwrap();

        // The listing learns later whose subagent it is.
        let choice = Request::Choose(Some(own.address.clone()));
        tx.send(choice).await.unwrap();
        rx.wait_for(|f| shows(f, &own)).await.unwrap();
        let mut late = foreign.clone();
        late.address = Address::new("claude", "late").unwrap();
        late.id = "late".into();
        for _ in 0..2 {
            let choice = Request::Choose(Some(late.address.clone()));
            tx.send(choice).await.unwrap();
        }
        rx.wait_for(|f| !shows(f, &own)).await.unwrap();
        listing.upsert(late.clone());
        let listed = |f: &Arc<Frame>| f.sessions.iter().any(|s| s.address == late.address);
        rx.wait_for(|f| listed(f) && shows(f, &own)).await.unwrap();
        drop(rx);
        worker.await.unwrap();
    })
    .await
    .unwrap();
    observer.abort();
}

/// The terminal's own conversation is certain. Its subagents can be read all
/// the same, those of another one cannot.
#[tokio::test]
async fn a_subagent_is_shown_only_for_the_conversation_of_its_terminal() {
    let Some(terminal) = Foreground::start("claude", false) else {
        return;
    };
    let pid = terminal.pid();
    let fake = FakeBackend::new("claude");
    let mut own = session("claude", "own");
    own.pid = Some(pid);
    let other = session("claude", "other");
    let child = |id, parent: &Session| {
        let mut s = session("claude", id);
        s.parent = Some(parent.address.clone());
        s
    };
    let helper = child("helper", &own);
    let nested = child("nested", &helper);
    let foreign = child("foreign", &other);
    for s in [&own, &other, &helper, &nested, &foreign] {
        fake.upsert((*s).clone());
    }
    let host = Host::new(vec![Arc::new(fake)], receipts::Store(None)).unwrap();
    let host = Arc::new(host);
    let (catalog, events) = watch::channel(Catalog::default());
    let observer = tokio::spawn(observe(host.ctl.clone(), catalog, "claude".into()));
    let (tx, requests) = mpsc::channel(4);
    let (frames, mut rx) = watch::channel(Arc::default());
    let (_facts, facts) = watch::channel(Some(Facts::default()));
    let client = Client {
        shell: Some(pid),
        facts,
        requests,
        frames,
    };
    let worker = tokio::spawn(panel(client, host, events));
    tokio::time::timeout(Duration::from_secs(10), async {
        let shows = |f: &Arc<Frame>, s: &Session| f.address() == Some(&s.address);
        rx.wait_for(|f| shows(f, &own)).await.unwrap();
        for s in [&helper, &nested] {
            let choice = Request::Choose(Some(s.address.clone()));
            tx.send(choice).await.unwrap();
            let frame = rx.wait_for(|f| shows(f, s)).await.unwrap().clone();
            assert!(!frame.target.as_ref().unwrap().automatic());
            assert!(frame.models.is_none());
            let (answer, result) = oneshot::channel();
            let target = frame.target.clone().unwrap();
            let send = Request::Send(target, "Not for it".into(), answer);
            tx.send(send).await.unwrap();
            assert!(result.await.unwrap().is_err());
        }
        let choice = Request::Choose(Some(foreign.address.clone()));
        tx.send(choice).await.unwrap();
        rx.wait_for(|f| shows(f, &own)).await.unwrap();
        drop(rx);
        worker.await.unwrap();
    })
    .await
    .unwrap();
    observer.abort();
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
    let (frames, mut rx) = watch::channel(Arc::<Frame>::default());
    let mut updates = rx.clone();
    let worker = tokio::spawn(panel(
        Client {
            shell: Some(std::process::id()),
            facts: watch::channel(None).1,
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
        rx.wait_for(|f| f.selected().is_some() && f.history_read == Some(true))
            .await
            .unwrap();
        {
            let frame = rx.borrow();
            assert!(frame.problem.is_none());
            assert_eq!(frame.age, Some(Age::Blank), "nothing recorded yet");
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
                "source":"MODEL", "status":"DONE", "content":text,
                "created_at":"2026-01-01T00:00:00Z"});
            writeln!(file, "{entry}").unwrap();
            rx.wait_for(|f| f.entries.len() > i).await.unwrap();
            let frame = rx.borrow();
            assert_eq!(frame.entries[i].text, *text);
            assert!(frame.problem.is_none());
            assert!(mode(frame.selected().unwrap()).is_none());
            // macOS does not say which process this is.
            let earlier = cfg!(target_os = "linux").then_some(Age::Earlier);
            assert_eq!(frame.age, earlier);
        }
        for i in 2..PAGE + 2 {
            let entry = json!({"step_index": i, "type":"PLANNER_RESPONSE",
                "source":"MODEL", "status":"DONE", "content":"Continued",
                "created_at":"2026-01-01T00:00:00Z"});
            writeln!(file, "{entry}").unwrap();
        }
        rx.wait_for(|f| f.earlier && f.entries.len() == PAGE && f.entries[0].text == "Continued")
            .await
            .unwrap();
        let before = rx.borrow().entries[0].id.clone();
        let (answer, page) = oneshot::channel();
        tx.send(Request::Earlier(
            Address::new("agy", id).unwrap(),
            before,
            answer,
        ))
        .await
        .unwrap();
        let page = page.await.unwrap().unwrap();
        assert!(!page.more);
        assert_eq!(
            page.entries
                .iter()
                .map(|e| e.text.as_str())
                .collect::<Vec<_>>(),
            ["First", "Second"]
        );
        // A history that could not be read is not an empty one, nor is it
        // before the next attempt.
        writeln!(file, "{{}}").unwrap();
        rx.wait_for(|f| f.problem.is_some()).await.unwrap();
        assert!(rx.borrow().entries.is_empty() && rx.borrow().age.is_none());
        let (resume, paused) = oneshot::channel();
        tx.send(Request::Suspend(paused)).await.unwrap();
        resume.send(()).unwrap();
        // The processes come with a second frame, and macOS knows of none here.
        let awaited = if cfg!(target_os = "linux") { 2 } else { 1 };
        let mut back = 0;
        while back < awaited {
            updates.changed().await.unwrap();
            let frame = updates.borrow_and_update();
            if frame.resume_sequence == Some(1) {
                back += 1;
                assert!(frame.problem.is_some() || frame.history_read != Some(true));
            }
        }
        drop(tx);
        worker.await.unwrap();
    })
    .await
    .unwrap();
}

/// Only a history that is surely not there belongs to a new conversation, and
/// one that was read counts, however old the listing is.
#[tokio::test]
async fn a_history_out_of_reach_makes_no_conversation_new() {
    use std::{fs, os::unix::fs::symlink};
    async fn read(backend: Arc<dyn Backend>, listed: Session) -> Frame {
        let host = Host::new(vec![backend], receipts::Store(None)).unwrap();
        let mut frame = Frame {
            target: Some(Target::manual(listed.address.clone())),
            sessions: vec![listed],
            ..Frame::default()
        };
        history(&host, &mut frame, false, &mut images::Shelf::default()).await;
        frame
    }
    let id = "a08d586d-bfda-57f4-b650-d812b66cf95f";
    let line = serde_json::json!({"type":"user","uuid":"one","sessionId":id,
        "timestamp":"2026-01-01T00:00:00Z","message":{"role":"user","content":"Earlier"}});
    let title = serde_json::json!({"type":"ai-title","aiTitle":"Export","sessionId":id});
    for (case, blank, entries, problem) in [
        ("no conversation has a history", true, 0, false),
        ("this one has none", true, 0, false),
        ("an old listing", false, 1, false),
        ("one has gone since the listing", false, 0, true),
        // Only a session that was moved or reopened has these before a message.
        ("settings", false, 0, false),
        ("moved from elsewhere", false, 0, true),
        ("one project out of reach", false, 0, true),
        ("all projects out of reach", false, 0, true),
        ("a link to one leads nowhere", false, 0, true),
        ("a link to all leads nowhere", false, 0, true),
        ("a link to it leads nowhere", false, 0, true),
        ("no home", false, 0, true),
        ("no file", false, 0, true),
    ] {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join("projects");
        let file = projects.join(format!("example/{id}.jsonl"));
        let mut listed = session("claude", id);
        listed.can_read = case == "one has gone since the listing";
        if !matches!(case, "no conversation has a history" | "no home") {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(projects.join("notes"), "").unwrap();
        }
        // A loop is out of reach for every user.
        match case {
            "an old listing" => fs::write(&file, format!("{line}\n")).unwrap(),
            "settings" => fs::write(&file, format!("{title}\n")).unwrap(),
            "moved from elsewhere" => {
                let job = home.path().join("jobs").join(&id[..8]);
                let from = "729ba819-79e1-4ac4-a08b-42859a11e99b";
                let state = serde_json::json!({"sessionId":id,"movedFromSessionId":from});
                fs::create_dir_all(&job).unwrap();
                fs::write(job.join("state.json"), state.to_string()).unwrap();
            }
            "one project out of reach" => symlink("other", projects.join("other")).unwrap(),
            "a link to one leads nowhere" => symlink("gone", projects.join("other")).unwrap(),
            "a link to it leads nowhere" => symlink("gone", &file).unwrap(),
            "all projects out of reach" | "a link to all leads nowhere" => {
                fs::remove_dir_all(&projects).unwrap();
                let loops = case == "all projects out of reach";
                symlink(if loops { "projects" } else { "gone" }, &projects).unwrap();
            }
            "no home" => fs::remove_dir(home.path()).unwrap(),
            "no file" => fs::create_dir(&file).unwrap(),
            _ => {}
        }
        let mut options = libagentctl::ClaudeOptions::default();
        options.config_dir = Some(home.path().to_owned());
        let frame = read(Arc::new(ClaudeBackend::new(options)), listed).await;
        assert_eq!(frame.age, blank.then_some(Age::Blank), "{case}");
        assert_eq!(frame.entries.len(), entries, "{case}");
        assert_eq!(frame.problem.is_some(), problem, "{case}");
    }
    // Its state says where a session was before. Who cannot read it does not
    // know that there was nothing.
    let (origin, first) = (
        "729ba819-79e1-4ac4-a08b-42859a11e99b",
        "44ccc99d-3001-4ad3-8800-6a576bf56ec9",
    );
    for (state, blank, entries) in [
        ("of a session that stayed", true, 0),
        ("of another session", true, 0),
        ("of a moved one", false, 1),
        ("out of reach", false, 0),
        ("behind a link that leads nowhere", false, 0),
        ("in a folder that leads nowhere", false, 0),
        ("torn", false, 0),
        ("of nobody", false, 0),
        ("torn, beside settings", false, 0),
        ("of a moved one whose own history is out of reach", false, 0),
        ("of one moved twice, beside a lost project", false, 0),
    ] {
        let home = tempfile::tempdir().unwrap();
        let (jobs, projects) = (home.path().join("jobs"), home.path().join("projects"));
        let history = |id: &str| projects.join(format!("example/{id}.jsonl"));
        let file = |id: &str| jobs.join(&id[..8]).join("state.json");
        let write = |id: &str, from: Option<&str>| {
            let state = serde_json::json!({"sessionId":id,"movedFromSessionId":from,
                "createdAt":"2026-01-02T00:00:00Z"});
            fs::write(file(id), state.to_string()).unwrap();
        };
        fs::create_dir_all(projects.join("example")).unwrap();
        for id in [id, origin] {
            fs::create_dir_all(file(id).parent().unwrap()).unwrap();
        }
        fs::write(history(origin), format!("{line}\n")).unwrap();
        match state {
            "of a session that stayed" => write(id, None),
            "of another session" => {
                write(origin, Some(id));
                fs::rename(file(origin), file(id)).unwrap();
            }
            "of a moved one" => write(id, Some(origin)),
            "out of reach" => symlink("state.json", file(id)).unwrap(),
            "behind a link that leads nowhere" => symlink("gone", file(id)).unwrap(),
            "in a folder that leads nowhere" => {
                fs::remove_dir_all(&jobs).unwrap();
                symlink("gone", &jobs).unwrap();
            }
            "of nobody" => fs::write(file(id), "{}").unwrap(),
            "of a moved one whose own history is out of reach" => {
                write(id, Some(origin));
                fs::create_dir(history(id)).unwrap();
            }
            "of one moved twice, beside a lost project" => {
                write(id, Some(origin));
                write(origin, Some(first));
                fs::rename(history(origin), history(first)).unwrap();
                symlink("gone", projects.join("other")).unwrap();
            }
            torn => {
                fs::write(file(id), format!("{{\"sessionId\":\"{id}\",")).unwrap();
                if torn.ends_with("settings") {
                    fs::write(history(id), format!("{title}\n")).unwrap();
                }
            }
        }
        let mut listed = session("claude", id);
        listed.can_read = false;
        let mut options = libagentctl::ClaudeOptions::default();
        options.config_dir = Some(home.path().to_owned());
        let frame = read(Arc::new(ClaudeBackend::new(options)), listed).await;
        assert_eq!(frame.age, blank.then_some(Age::Blank), "a state {state}");
        assert_eq!(frame.entries.len(), entries, "a state {state}");
        let problem = !blank && entries == 0;
        assert_eq!(frame.problem.is_some(), problem, "a state {state}");
    }
    for (leads, blank) in [(None, true), (Some("gone"), false), (Some("brain"), false)] {
        let home = tempfile::tempdir().unwrap();
        if let Some(leads) = leads {
            symlink(leads, home.path().join("brain")).unwrap();
        }
        let mut listed = session("agy", id);
        listed.can_read = false;
        let mut options = libagentctl::AgyOptions::default();
        options.data_dir = Some(home.path().to_owned());
        let frame = read(Arc::new(AgyBackend::new(options)), listed).await;
        assert_eq!(frame.age, blank.then_some(Age::Blank), "{leads:?}");
        assert_eq!(frame.problem.is_some(), !blank, "{leads:?}");
    }
}

/// What was written for a new conversation only goes to one that began here.
#[test]
fn a_conversation_is_as_old_as_its_first_record() {
    let launched = OffsetDateTime::parse("2026-01-01T10:00:00Z", &Rfc3339).unwrap();
    let launched = Some(launched.unix_timestamp());
    let (old, new) = ("2026-01-01T09:00:00Z", "2026-01-01T10:00:05Z");
    let page = |times: &[Option<&str>]| {
        let entries = times.iter().enumerate().map(|(i, at)| {
            let (address, author) = (
                Address::new("claude", "one").unwrap(),
                Author::new(AuthorKind::Human, true),
            );
            let mut entry = Entry::new(i.to_string(), address, author, "text");
            entry.at = at.map(str::to_owned);
            entry
        });
        ReadPage::new(entries.collect(), Cursor::new("end").unwrap(), false)
    };
    let mut claude = session("claude", "one");
    // This is when its process started.
    claude.started_at = Some(new.into());
    for (times, launched, expected) in [
        (vec![Some(new)], launched, Some(Age::Own)),
        (
            vec![Some("2026-01-01T09:59:58.500Z")],
            launched,
            Some(Age::Own),
        ),
        (vec![Some(old), Some(new)], launched, Some(Age::Earlier)),
        (vec![None], launched, None),
        (vec![Some(new)], None, None),
        // It may have begun before this page.
        (vec![Some(new); 100], launched, None),
    ] {
        assert_eq!(age(&claude, &page(&times), launched), expected, "{times:?}");
    }
    let mut codex = session("codex", "one");
    assert_eq!(age(&codex, &page(&[]), None), Some(Age::Blank));
    for (created, expected) in [(new, Age::Own), (old, Age::Earlier)] {
        codex.started_at = Some(created.into());
        let long = page(&vec![Some(new); 100]);
        assert_eq!(age(&codex, &long, launched), Some(expected));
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
    let sessions: Vec<_> = catalog.sessions.into_keys().collect();
    assert_eq!(sessions, [user.address]);
}

#[tokio::test]
async fn stale_manual_client_cannot_send() {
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
        let file = path.join("task1.output");
        let line = format!("line of {sid}\n");
        std::fs::write(&file, line.repeat(4000)).unwrap();
        let file = std::fs::OpenOptions::new().append(true).open(file).unwrap();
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
    let pids = children
        .iter()
        .map(std::process::Child::id)
        .collect::<Vec<_>>();
    let read = activity::output(&pids, "my-session", "task1");
    let foreign = activity::output(&pids[2..], "my-session", "task1");
    let unknown = activity::output(&pids, "my-session", "task2");
    // One endless line has no whole one to begin with.
    std::fs::write(
        dir.join("my-session/tasks/task1.output"),
        "x".repeat(40 * 1024) + "\n",
    )
    .unwrap();
    let endless = activity::output(&pids, "my-session", "task1");
    for c in &mut children {
        let _ = c.kill();
        c.wait().unwrap();
    }
    let tree = sample.unwrap();
    #[cfg(target_os = "linux")]
    {
        assert_eq!(tree.shells.keys().collect::<Vec<_>>(), ["task1"]);
        let read = read.unwrap();
        assert!(read.cut && read.text.len() <= 32 * 1024);
        assert!(read.text.lines().all(|line| line == "line of my-session"));
        assert!(endless.unwrap().text.len() > 30 * 1024);
    }
    assert!(foreign.is_none() && unknown.is_none());
    #[cfg(target_os = "macos")]
    assert!(tree.shells.is_empty() && read.is_none() && endless.is_none());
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
    assert!(legacy.get("checkout").is_none());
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

async fn open(
    host: &Arc<Host>,
    shell: Option<u32>,
) -> (mpsc::Sender<Request>, watch::Receiver<Arc<Frame>>) {
    let (tx, requests) = mpsc::channel(8);
    let (frames, rx) = watch::channel(Arc::default());
    let client = Client {
        shell,
        facts: watch::channel(None).1,
        requests,
        frames,
    };
    tokio::spawn(panel(client, host.clone(), host.subscribe().await));
    (tx, rx)
}

/// Ask for the limits and wait until the panel and a query have seen to it.
async fn ask_limits(panel: &mpsc::Sender<Request>, refresh: bool) {
    panel.send(Request::Limits(refresh)).await.unwrap();
    while panel.capacity() < panel.max_capacity() {
        tokio::task::yield_now().await;
    }
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
}

fn used(used: u8) -> libagentctl::NativeLimits {
    libagentctl::NativeLimits {
        plan: Some("pro".into()),
        windows: vec![libagentctl::NativeWindow {
            scope: None,
            minutes: Some(300),
            used,
            resets: None,
            at: OffsetDateTime::now_utc().unix_timestamp(),
        }],
    }
}

/// agent-session-view, The branch of a conversation (Another branch is checked
/// out, No repository): the frames of an open chat say what is checked out in
/// the folder of its conversation, and follow both.
#[tokio::test]
async fn frames_name_the_branch_where_the_conversation_works() {
    let home = tempfile::tempdir().unwrap();
    let head = home.path().join(".git/HEAD");
    std::fs::create_dir(head.parent().unwrap()).unwrap();
    let switch = |branch: &str| {
        let line = format!("ref: refs/heads/{branch}\n");
        std::fs::write(&head, line).unwrap();
    };
    switch("main");
    let (_, fake, mut s, _) = fixture();
    s.cwd = home.path().to_str().map(str::to_owned);
    fake.upsert(s.clone());
    let host = Host::new(vec![Arc::new(fake.clone())], receipts::Store(None)).unwrap();
    let (panel, mut frames) = open(&Arc::new(host), None).await;
    let choose = Request::Choose(Some(s.address.clone()));
    panel.send(choose).await.unwrap();
    let on = |branch: &'static str| {
        move |frame: &Arc<Frame>| {
            let checkout = frame.checkout.as_ref();
            checkout.is_some_and(|place| place.name == branch && !place.detached)
        }
    };
    let limit = Duration::from_secs(20);
    for branch in ["main", "fix/export"] {
        switch(branch);
        let shown = tokio::time::timeout(limit, frames.wait_for(on(branch))).await;
        assert!(shown.is_ok_and(|frame| frame.is_ok()), "{branch}");
    }
    // The conversation goes on outside of any repository.
    s.cwd = Some("/".into());
    fake.upsert(s);
    let none = |frame: &Arc<Frame>| frame.selected().is_some() && frame.checkout.is_none();
    let shown = tokio::time::timeout(limit, frames.wait_for(none)).await;
    assert!(shown.is_ok_and(|frame| frame.is_ok()));
}

fn limits_where(test: impl Fn(&Limits) -> bool) -> impl Fn(&Arc<Frame>) -> bool {
    move |frame| frame.limits.as_ref().is_some_and(&test)
}

#[tokio::test(start_paused = true)]
async fn panels_share_one_query_for_usage_limits() {
    let (_, fake, s, _) = fixture();
    let host = Host::new(vec![Arc::new(fake.clone())], receipts::Store(None)).unwrap();
    let host = Arc::new(host);
    let (one, mut first) = open(&host, None).await;
    let (two, mut second) = open(&host, None).await;
    for (panel, frames) in [(&one, &mut first), (&two, &mut second)] {
        let choose = Request::Choose(Some(s.address.clone()));
        panel.send(choose).await.unwrap();
        frames.wait_for(|f| f.selected().is_some()).await.unwrap();
        // Like OpenCode, whose adapter has no source for them.
        assert_eq!(frames.borrow().limits, None);
    }
    ask_limits(&one, true).await;
    fake.set_limits(Some(Ok(used(6))));
    for frames in [&mut first, &mut second] {
        let nothing = limits_where(|limits| *limits == Limits::default());
        frames.wait_for(nothing).await.unwrap();
    }
    assert_eq!(fake.limit_queries(), 0, "nothing starts by itself");

    let hold = fake.hold_limits();
    ask_limits(&one, false).await;
    ask_limits(&two, false).await;
    for frames in [&mut first, &mut second] {
        let running = limits_where(|limits| limits.asking);
        frames.wait_for(running).await.unwrap();
    }
    ask_limits(&two, true).await;
    drop(hold);
    for frames in [&mut first, &mut second] {
        let done = limits_where(|limits| !limits.asking && limits.windows.len() == 1);
        let limits = frames.wait_for(done).await.unwrap().limits.clone();
        assert_eq!(limits.unwrap().plan.as_deref(), Some("pro"));
    }
    ask_limits(&two, false).await;
    assert_eq!(fake.limit_queries(), 1);

    // A failure keeps the numbers.
    let offline = libagentctl::Error::new(ErrorCode::BackendUnavailable, "offline");
    fake.set_limits(Some(Err(offline)));
    ask_limits(&one, true).await;
    let failed = limits_where(|limits| limits.problem == Some(LimitsProblem::Failed));
    let limits = second.wait_for(&failed).await.unwrap().limits.clone();
    assert_eq!(limits.unwrap().windows[0].used, 6);
    // A query that ends without any result does not block the next one.
    let hold = fake.hold_limits();
    ask_limits(&one, true).await;
    fake.set_limits(None);
    drop(hold);
    second.wait_for(|f| f.limits.is_none()).await.unwrap();
    fake.set_limits(Some(Ok(Default::default())));
    let free = limits_where(|limits| !limits.asking);
    first.wait_for(free).await.unwrap();
    ask_limits(&one, true).await;
    let none = limits_where(|limits| limits.problem == Some(LimitsProblem::NoLimits));
    let limits = second.wait_for(none).await.unwrap().limits.clone();
    assert!(limits.unwrap().windows.is_empty());
    assert_eq!(fake.limit_queries(), 4);
}

#[tokio::test(start_paused = true)]
async fn usage_limits_in_a_sessions_records_need_no_query() {
    let (_, fake, s, _) = fixture();
    let host = Host::new(vec![Arc::new(fake.clone())], receipts::Store(None)).unwrap();
    let (panel, mut frames) = open(&Arc::new(host), None).await;
    fake.set_limits(Some(Ok(Default::default())));
    for (turn, percent) in [("one", 41), ("two", 60)] {
        fake.set_context(libagentctl::NativeContext {
            limits: used(percent),
            ..Default::default()
        });
        let author = Author::new(AuthorKind::Assistant, true);
        fake.push(Entry::new(turn, s.address.clone(), author, "Done"));
        let choose = Request::Choose(Some(s.address.clone()));
        panel.send(choose).await.unwrap();
        let news = limits_where(|l| l.windows.first().is_some_and(|w| w.used == percent));
        frames.wait_for(news).await.unwrap();
        ask_limits(&panel, false).await;
    }
    assert_eq!(fake.limit_queries(), 0);
    // Another plan is another account, whose other limits nobody has told yet.
    let mut limits = used(5);
    limits.plan = Some("plus".into());
    fake.set_context(libagentctl::NativeContext {
        limits,
        ..Default::default()
    });
    let author = Author::new(AuthorKind::Assistant, true);
    fake.push(Entry::new("three", s.address.clone(), author, "Done"));
    let moved = limits_where(|limits| limits.plan.as_deref() == Some("plus"));
    frames.wait_for(moved).await.unwrap();
    ask_limits(&panel, false).await;
    assert_eq!(fake.limit_queries(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_cli_without_a_known_session_has_no_usage_limits() {
    let Some(terminal) = Foreground::start("claude", false) else {
        return;
    };
    let fake = FakeBackend::new("claude");
    fake.set_limits(Some(Ok(used(6))));
    let host = Host::new(vec![Arc::new(fake.clone())], receipts::Store(None)).unwrap();
    let (panel, mut frames) = open(&Arc::new(host), Some(terminal.pid())).await;
    let named = |f: &Arc<Frame>| f.foreground.as_deref() == Some("claude");
    assert_eq!(frames.wait_for(named).await.unwrap().limits, None);
    ask_limits(&panel, true).await;
    assert_eq!(fake.limit_queries(), 0);
}

/// A program that does what `run` says. It is a link to a script of the
/// repository, because a file can still be busy when it was just written.
pub(super) fn stand_in(dir: &std::path::Path, run: &str) -> std::path::PathBuf {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/src/host/tests/stand-in.sh");
    let program = dir.join("program");
    std::fs::write(dir.join("run"), run).unwrap();
    std::os::unix::fs::symlink(script, &program).unwrap();
    program
}

#[tokio::test]
async fn claude_code_answers_one_question_about_its_limits() {
    use serde_json::{json, Value};
    let home = tempfile::tempdir().unwrap();
    let read = |name: &str| std::fs::read_to_string(home.path().join(name)).unwrap();
    let mut options = libagentctl::ClaudeOptions::default();
    options.config_dir = Some(home.path().to_owned());
    options.executable = stand_in(
        home.path(),
        r#"printf '%s\n' "$@" > "$here/args"; env > "$here/env"; pwd > "$here/cwd"
        read -r question; echo "$question" > "$here/question"
        cat "$here/answer"; cat > "$here/rest""#,
    );
    let claude = libagentctl::ClaudeBackend::new(options.clone());
    let ask = async |usage: Value| {
        let answer = |id: &str, usage: &Value| json!({"type":"control_response","response":{"subtype":"success","request_id":id,"response":usage}});
        let lines = [
            json!({"type":"system","subtype":"ui_invalidate"}),
            answer("other", &json!({"rate_limits_available":false})),
            answer("limits", &usage),
        ];
        let lines = lines.map(|line| format!("{line}\n")).concat();
        std::fs::write(home.path().join("answer"), lines).unwrap();
        claude.limits().await
    };
    let row = |group: &str, kind: &str, percent: u8, scope: Value| {
        json!({"group":group,"kind":kind,"percent":percent,"scope":scope,
            "resets_at":"2025-11-08T11:06:40.123456+00:00"})
    };
    let mut usage = json!({"subscription_type":"max","rate_limits_available":true,
        "account":{"uuid":"PRIVATE","email":"PRIVATE"},
        "rate_limits":{"five_hour":{"utilization":99},"extra_usage":{"used":"PRIVATE"},"limits":[
            row("session", "session", 12, Value::Null),
            row("weekly", "weekly_all", 6, Value::Null),
            row("weekly", "weekly_scoped", 40, json!({"model":{"id":"m","display_name":"Demo"}})),
            row("monthly", "monthly_all", 3, Value::Null),
            row("weekly", "weekly_all", 7, json!({"model":null,"surface":null})),
            row("weekly", "weekly_scoped", 90, json!({"region":{"display_name":"Demo"}})),
            {"group":"weekly","kind":"weekly_all","percent":null}]}});
    let limits = ask(usage.clone()).await.unwrap();
    let shown = |limits: &libagentctl::NativeLimits| {
        let windows = limits.windows.clone().into_iter();
        windows
            .map(|w| (w.scope, w.minutes, w.used, w.resets))
            .collect::<Vec<_>>()
    };
    let reset = Some(1_762_600_000);
    assert_eq!(
        shown(&limits),
        [
            (None, Some(300), 12, reset),
            (None, Some(10_080), 6, reset),
            (Some("Demo".into()), Some(10_080), 40, reset),
            (None, None, 3, reset),
            (None, Some(10_080), 7, reset),
        ]
    );
    assert_eq!(limits.plan.as_deref(), Some("max"));
    assert!(!format!("{limits:?}").contains("PRIVATE"));

    // Nothing of the user's setup is loaded, and nothing stays.
    let args = read("args");
    let (before, after) = args.split_once("--session-id\n").unwrap();
    let (id, after) = after.split_once('\n').unwrap();
    assert_eq!(before, "--safe-mode\n--print\n--no-session-persistence\n");
    assert_eq!(
        after,
        "--verbose\n--input-format\nstream-json\n--output-format\nstream-json\n\
         --strict-mcp-config\n--tools\n\n"
    );
    assert!(id.starts_with("73706c69-7474-4979-8") && id.len() == 36);
    assert_eq!(read("cwd"), "/\n");
    let asked: Value = serde_json::from_str(&read("question")).unwrap();
    assert_eq!(
        asked,
        json!({"type":"control_request","request_id":"limits",
            "request":{"subtype":"get_usage","skip_behaviors":true}})
    );
    assert_eq!(read("rest"), "");
    let env = read("env");
    for name in [
        "DISABLE_AUTOUPDATER=1",
        "DISABLE_TELEMETRY=1",
        "DISABLE_ERROR_REPORTING=1",
        &format!("CLAUDE_CONFIG_DIR={}", home.path().display()),
    ] {
        assert!(env.lines().any(|line| line == name), "{name}");
    }

    // An older server names two windows only.
    usage["rate_limits"] = json!({"five_hour":{"utilization":12.4},"seven_day":null});
    assert_eq!(
        shown(&ask(usage.clone()).await.unwrap()),
        [(None, Some(300), 12, None)]
    );
    usage["rate_limits"] = Value::Null;
    assert!(ask(usage.clone()).await.is_err());
    usage["rate_limits_available"] = json!(false);
    assert_eq!(ask(usage.clone()).await.unwrap(), Default::default());

    // Naming even the default directory would select another login.
    let default = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join(".claude");
    options.config_dir = Some(default);
    let own = libagentctl::ClaudeBackend::new(options).limits().await;
    assert_eq!(own.unwrap(), Default::default());
    let named = read("env").contains("\nCLAUDE_CONFIG_DIR=");
    assert_eq!(named, std::env::var_os("CLAUDE_CONFIG_DIR").is_some());
}

/// Claude Code as a stand-in. Every process of it holds a pipe open, so the end
/// of the pipe is that of the last one.
struct Watched {
    home: tempfile::TempDir,
    pipe: std::os::fd::OwnedFd,
}

impl Watched {
    fn start(run: &str) -> (Self, libagentctl::ClaudeOptions) {
        let home = tempfile::tempdir().unwrap();
        let alive = home.path().join("alive");
        let made = std::process::Command::new("mkfifo").arg(&alive).status();
        assert!(made.unwrap().success());
        let mut options = libagentctl::ClaudeOptions::default();
        options.config_dir = Some(home.path().to_owned());
        options.executable = stand_in(home.path(), "");
        let flags = rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NONBLOCK;
        let pipe = rustix::fs::open(&alive, flags, rustix::fs::Mode::empty()).unwrap();
        let this = Self { home, pipe };
        this.runs(run);
        (this, options)
    }

    fn runs(&self, run: &str) {
        let held = format!("exec 3> \"$here/alive\"; echo >&3; {run}");
        std::fs::write(self.home.path().join("run"), held).unwrap();
    }

    async fn until(&self, done: impl Fn(rustix::io::Result<usize>) -> bool) {
        for _ in 0..250 {
            let read = rustix::io::read(&self.pipe, &mut [0; 1]);
            if done(read) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!(
            "{:?}",
            std::fs::read_to_string(self.home.path().join("run"))
        );
    }

    async fn started(&self) {
        self.until(|read| read == Ok(1)).await;
    }

    async fn gone(&self) {
        self.until(|read| read == Ok(0)).await;
    }
}

const NO_LIMITS: &str = r#"echo '{"type":"control_response","response":{"request_id":"limits","response":{"rate_limits_available":false}}}'"#;

#[tokio::test]
async fn a_query_for_limits_leaves_no_process_behind() {
    let cases = [
        // It ends by itself, but not what it has started.
        (format!("sleep 60 & {NO_LIMITS}"), true),
        ("sleep 60 & wait".into(), false),
        // Neither closed input nor the first signal ends it.
        ("trap '' TERM; sleep 60 & wait".into(), false),
        ("while :; do echo '{}'; done".into(), false),
    ];
    let checks = cases.map(|(run, answers)| async move {
        let (cli, mut options) = Watched::start(&run);
        options.limits_timeout = Duration::from_millis(500);
        let claude = libagentctl::ClaudeBackend::new(options);
        assert_eq!(claude.limits().await.is_ok(), answers, "{run}");
        cli.started().await;
        cli.gone().await;
        // A failure does not keep the next query from its answer.
        cli.runs(NO_LIMITS);
        assert!(claude.limits().await.is_ok(), "after {run}");
    });
    futures::future::join_all(checks).await;

    let mut options = libagentctl::ClaudeOptions::default();
    options.executable = "/nonexistent/claude".into();
    let claude = libagentctl::ClaudeBackend::new(options);
    assert!(claude.limits().await.is_err());
}

/// The host ends when nobody is connected any more, whatever still runs.
#[tokio::test]
async fn a_host_that_ends_takes_its_queries_along() {
    let (cli, options) = Watched::start("trap '' TERM; sleep 60 & wait");
    let work = Arc::new(());
    let running = work.clone();
    let hub = Hub::run(|mut clients| async move {
        let claude = Arc::new(libagentctl::ClaudeBackend::new(options));
        let host = Host::new(vec![claude], receipts::Store(None)).unwrap();
        limits::ask(&Arc::new(host), "claude", false);
        tokio::spawn(async move {
            std::future::pending::<()>().await;
            drop(running);
        });
        clients.recv().await;
    });
    cli.started().await;
    let gone = hub.gone();
    drop(hub);
    tokio::time::timeout(Duration::from_secs(5), gone)
        .await
        .unwrap();
    assert_eq!(Arc::strong_count(&work), 1);
    cli.gone().await;
}

#[tokio::test]
async fn a_query_for_limits_is_no_session() {
    use serde_json::json;
    let home = tempfile::tempdir().unwrap();
    let mut options = libagentctl::ClaudeOptions::default();
    options.config_dir = Some(home.path().to_owned());
    options.executable = stand_in(
        home.path(),
        r#"if [ "$1" = agents ]; then echo run >> "$here/runs"; cat "$here/agents"; fi"#,
    );
    let host = Host::new(
        vec![Arc::new(libagentctl::ClaudeBackend::new(options))],
        receipts::Store(None),
    )
    .unwrap();
    let pid = std::process::id();
    let query = "73706c69-7474-4979-8abc-0123456789ab";
    let record = |id: &str, start: u64| {
        json!({"pid":pid,"procStart":start.to_string(),"sessionId":id,"cwd":"/work/app",
            "startedAt":1,"kind":"interactive","status":"idle","name":"app-1f"})
    };
    let sessions = home.path().join("sessions");
    std::fs::create_dir(&sessions).unwrap();
    #[cfg(target_os = "linux")]
    {
        let start = ancestry(pid).await.remove(0).start;
        let path = sessions.join(format!("{pid}.json"));
        std::fs::write(path, record(query, start).to_string()).unwrap();
        let list = host.ctl.list(SessionListInput::default()).await.unwrap();
        assert!(list.sessions.is_empty());
        assert!(!home.path().join("runs").exists(), "its name is not needed");
    }
    // The command lists it too, wherever the records cannot be read.
    std::fs::write(sessions.join("1.json"), "another form").unwrap();
    let own = "a08d586d-bfda-57f4-b650-d812b66cf95f";
    let rows = json!([record(query, 1), record(own, 1)]).to_string();
    std::fs::write(home.path().join("agents"), rows).unwrap();
    let list = host.ctl.list(SessionListInput::default()).await.unwrap();
    let ids: Vec<_> = list.sessions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [own]);
}

/// The command starts a whole Claude, and every watch asks every few seconds.
#[tokio::test]
async fn where_only_the_command_lists_sessions_it_seldom_runs() {
    use serde_json::json;
    let home = tempfile::tempdir().unwrap();
    let mut options = libagentctl::ClaudeOptions::default();
    options.config_dir = Some(home.path().to_owned());
    options.executable = stand_in(
        home.path(),
        r#"echo run >> "$here/runs"; sleep 0.2; cat "$here/agents""#,
    );
    let claude = libagentctl::ClaudeBackend::new(options);
    std::fs::create_dir(home.path().join("sessions")).unwrap();
    std::fs::write(home.path().join("sessions/1.json"), "another form").unwrap();
    let printed = |id: &str| {
        let rows = json!([{"pid":1,"sessionId":id,"kind":"interactive","startedAt":1}]);
        std::fs::write(home.path().join("agents"), rows.to_string()).unwrap();
    };
    let runs = || {
        std::fs::read_to_string(home.path().join("runs"))
            .unwrap()
            .lines()
            .count()
    };
    let input = SessionListInput::default();
    let (first, second) = (
        "a08d586d-bfda-57f4-b650-d812b66cf95f",
        "b18d586d-bfda-57f4-b650-d812b66cf95f",
    );
    printed(first);
    let (a, b) = tokio::join!(claude.list(&input), claude.list(&input));
    printed(second);
    for list in [a, b, claude.list(&input).await] {
        assert_eq!(list.unwrap()[0].id, first);
    }
    assert_eq!(runs(), 1);
    // Another question has another answer.
    let mut all = SessionListInput::default();
    all.include_offline = Some(true);
    assert_eq!(claude.list(&all).await.unwrap()[0].id, second);
    assert_eq!(runs(), 2);
    tokio::time::timeout(Duration::from_secs(30), async {
        while claude.list(&input).await.unwrap()[0].id != second {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(runs(), 3);
}

/// A broken CLI could put its account where a plan or a model has its name.
#[tokio::test]
async fn only_plain_names_leave_an_answer_about_limits() {
    use serde_json::json;
    let home = tempfile::tempdir().unwrap();
    let answer = home.path().join("answer");
    let mut claude = libagentctl::ClaudeOptions::default();
    claude.config_dir = Some(home.path().to_owned());
    claude.executable = stand_in(home.path(), r#"cat "$here/answer""#);
    let mut agy = libagentctl::AgyOptions::default();
    agy.executable = Some(claude.executable.clone());
    let (claude, agy) = (
        libagentctl::ClaudeBackend::new(claude),
        AgyBackend::new(agy),
    );
    let (longest, longer) = ("x".repeat(40), "x".repeat(41));
    for (name, plain) in [
        // As the CLIs name plans, models and groups of models.
        ("max", true),
        ("self_serve_business_usage_based", true),
        ("enterprise_cbp_usage_based", true),
        ("Opus 4.5", true),
        ("GPT-5.3-Codex-Spark", true),
        ("codex_bengalfox", true),
        ("Claude and GPT models", true),
        ("Gemini 3.1 Pro (high) a/b_c+d", true),
        // Identifiers, whole or cut.
        ("a08d586d-bfda-57f4-b650-d812b66cf95f", false),
        ("A08D586D-BFDA-57F4-B650-D812B66CF95F", false),
        ("bfda-57f4-b650-d812b66cf95f", false),
        ("org 1b4e28ba", false),
        // A run of seven, and a word that only looks like one.
        ("1b4e28b", true),
        ("beadedfacade", true),
        (longest.as_str(), true),
        (longer.as_str(), false),
        ("person@example.test", false),
        ("a\u{202e}b", false),
        ("a\u{1b}b", false),
        (" ", false),
    ] {
        let row = |scope| json!({"group":"weekly","kind":"weekly","percent":6,"scope":scope});
        let usage = json!({"subscription_type":name,"rate_limits":{"limits":[
            row(json!(null)),
            row(json!({"model":{"display_name":name}})),
            row(json!({"surface":{"display_name":name}}))]}});
        let line =
            json!({"type":"control_response","response":{"request_id":"limits","response":usage}});
        std::fs::write(&answer, format!("{line}\n")).unwrap();
        let limits = claude.limits().await.unwrap();
        let named = |limits: libagentctl::NativeLimits| {
            let windows = limits.windows.into_iter();
            windows.map(|w| w.scope).collect::<Vec<_>>()
        };
        let own = plain.then(|| name.to_owned());
        assert_eq!(limits.plan, own, "{name:?}");
        // Without its name a window would look like one for all models.
        let mut expected = vec![None];
        expected.extend(
            own.iter()
                .flat_map(|own| [Some(own.clone()), Some(own.clone())]),
        );
        assert_eq!(named(limits), expected, "{name:?}");

        let bucket = json!([{"id":"week","window":"weekly","remaining_fraction":0.5}]);
        let groups = json!([{"name":"Demo","buckets":bucket},{"name":name,"buckets":bucket}]);
        let line = json!({"command":{"data":{"groups":groups}}});
        std::fs::write(&answer, format!("{line}\n")).unwrap();
        let mut expected = vec![Some("Demo".to_owned())];
        expected.extend(own.map(Some));
        assert_eq!(named(agy.limits().await.unwrap()), expected, "{name:?}");
    }
}

#[tokio::test]
async fn no_output_of_a_cli_holds_up_the_host() {
    use serde_json::json;
    let home = tempfile::tempdir().unwrap();
    let mut options = libagentctl::AgyOptions::default();
    options.executable = Some(stand_in(
        home.path(),
        r#". "$here/before"; cat "$here/answer""#,
    ));
    let agy = AgyBackend::new(options);
    let ask = async |before: &str, name: &str, buckets: usize, bucket: serde_json::Value| {
        let groups = json!([{"name":name,"buckets":vec![bucket; buckets]}]);
        let line = json!({"command":{"data":{"groups":groups}}});
        std::fs::write(home.path().join("before"), before).unwrap();
        std::fs::write(home.path().join("answer"), format!("{line}\n")).unwrap();
        let start = std::time::Instant::now();
        let limits = agy.limits().await;
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{before} {buckets}"
        );
        limits
    };
    let bucket = json!({"window":"5h","remaining_fraction":0.5});
    // More errors than any pipe holds, from a program that needs to print them.
    let errors = "head -c 4194304 /dev/zero >&2 || exit";
    let limits = ask(errors, "Demo", 1, bucket.clone()).await.unwrap();
    assert_eq!(limits.windows.len(), 1);
    // Many windows, and a name whose length would count for each of them.
    let limits = ask("", "Demo", 3000, bucket.clone()).await.unwrap();
    assert_eq!(limits.windows.len(), 16);
    let name = format!("{}Demo", " ".repeat(100_000));
    assert!(ask("", &name, 40_000, json!({})).await.is_err());
    // Far more than is read and than any pipe holds.
    let limits = ask("", "Demo", 100_000, bucket).await;
    assert!(limits.is_err(), "too long");

    let mut options = libagentctl::ClaudeOptions::default();
    options.config_dir = Some(home.path().to_owned());
    options.executable = home.path().join("program");
    let row = json!({"group":"session","percent":1});
    let usage = json!({"rate_limits":{"limits":vec![row; 3000]}});
    let line =
        json!({"type":"control_response","response":{"request_id":"limits","response":usage}});
    std::fs::write(home.path().join("answer"), format!("{line}\n")).unwrap();
    let limits = libagentctl::ClaudeBackend::new(options).limits().await;
    assert_eq!(limits.unwrap().windows.len(), 16);
}

#[tokio::test]
async fn antigravity_prints_its_limits_without_a_server() {
    use serde_json::json;
    let home = tempfile::tempdir().unwrap();
    let mut options = libagentctl::AgyOptions::default();
    options.executable = None;
    assert!(!AgyBackend::new(options.clone()).reports_limits());
    let run = r#"printf '%s\n' "$@" > "$here/args"; . "$here/answer""#;
    options.executable = Some(stand_in(home.path(), run));
    let agy = AgyBackend::new(options);
    assert!(agy.reports_limits());
    let bucket = |id: &str, window: &str, rest: f64| json!({"id":id,"window":window,"remaining_fraction":rest,"reset_time":"2025-11-08T11:06:40Z"});
    let others = json!({"name":"Others","buckets":[bucket("3p-weekly", "weekly", 0.1)]});
    let print = |groups: serde_json::Value| {
        let answer = json!({"status":"SUCCESS","command":{"data":{"groups":groups}}});
        format!("echo '{answer}'")
    };
    let demo = json!({"name":"Demo","buckets":[bucket("d-weekly", "weekly", 0.941), bucket("d-5h", "5h", 1.)]});
    let more = json!({"name":"More","buckets":[bucket("m-weekly", "weekly", 0.2)]});
    let named = |name: &str| Some(name.to_owned());
    for (answer, expected) in [
        (
            print(json!([demo, others])),
            Some(vec![(None, Some(10_080), 6), (None, Some(300), 0)]),
        ),
        (
            print(json!([demo, more, others])),
            Some(vec![
                (named("Demo"), Some(10_080), 6),
                (named("Demo"), Some(300), 0),
                (named("More"), Some(10_080), 80),
            ]),
        ),
        (
            "echo 'Error: no quota summary is available for this account' >&2; exit 1".into(),
            Some(vec![]),
        ),
        ("echo 'Error: Please sign in' >&2; exit 1".into(), None),
    ] {
        std::fs::write(home.path().join("answer"), &answer).unwrap();
        let limits = agy.limits().await.ok();
        let windows = limits.map(|limits| {
            let windows = limits.windows.into_iter();
            windows.map(|w| (w.scope, w.minutes, w.used)).collect()
        });
        assert_eq!(windows, expected, "{answer}");
    }
    let args = std::fs::read_to_string(home.path().join("args")).unwrap();
    assert_eq!(args, "--no-server\nusage\n--json\n");
}

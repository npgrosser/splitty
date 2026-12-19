use super::*;
use backends::fake::FakeBackend;

async fn checkpoint(watch: &mut Watch) -> WatchCheckpoint {
    loop {
        let Some(Ok(WatchItem::Event(event))) = watch.next().await else {
            panic!("checkpoint expected")
        };
        if let EventKind::WatchCheckpoint { checkpoint } = event.kind {
            return checkpoint;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn outcome_wait_ignores_snapshot_and_does_not_confuse_idle_with_success() {
    let (ctl, fake, mut s) = setup();
    let mut input = SessionWatchInput::default();
    input.once = Some(true);
    input.outcomes = Some(vec![WatchOutcome::Interrupted]);
    input.timeout_ms = Some(500);
    let mut watch = ctl.watch(input).await.unwrap();
    assert_eq!(
        initial(&mut watch).await,
        ["backend.changed", "watch.ready"]
    );
    fake.complete(
        &s.id,
        TurnCompletion::new(Some("failed".into()), Outcome::Failed, None),
    );
    s.state.status = Status::Idle;
    fake.upsert(s.clone());
    assert!(
        tokio::time::timeout(Duration::from_millis(20), watch.next())
            .await
            .is_err()
    );
    fake.complete(
        &s.id,
        TurnCompletion::new(Some("cancelled".into()), Outcome::Interrupted, None),
    );
    let Some(Ok(WatchItem::Event(event))) = watch.next().await else {
        panic!()
    };
    assert!(matches!(
        event.kind,
        EventKind::TurnCompleted {
            outcome: Outcome::Interrupted,
            ..
        }
    ));
    assert!(
        matches!(watch.next().await, Some(Ok(WatchItem::End(end))) if end.ended == WatchEnded::Matched)
    );
    assert_eq!(fake.sends(), 0);
}

#[tokio::test(start_paused = true)]
async fn status_filter_waits_for_a_future_matching_change() {
    let (ctl, fake, mut s) = setup();
    let mut input = SessionWatchInput::default();
    input.once = Some(true);
    input.events = Some(vec![WatchEventType::SessionChanged]);
    input.statuses = Some(vec![WatchStatus::Waiting]);
    input.timeout_ms = Some(200);
    let mut watch = ctl.watch(input).await.unwrap();
    initial(&mut watch).await;
    s.state.status = Status::Busy;
    fake.upsert(s.clone());
    assert!(
        tokio::time::timeout(Duration::from_millis(20), watch.next())
            .await
            .is_err()
    );
    s.state.status = Status::Waiting;
    s.state.waiting_for = Some(WaitingFor::Permission);
    fake.upsert(s);
    assert!(
        matches!(watch.next().await, Some(Ok(WatchItem::Event(event))) if event.r#type() == "session.changed")
    );
    assert!(
        matches!(watch.next().await, Some(Ok(WatchItem::End(end))) if end.ended == WatchEnded::Matched)
    );
}

#[tokio::test(start_paused = true)]
async fn checkpoints_never_acknowledge_buffered_or_once_discarded_entries() {
    let (ctl, fake, s) = setup();
    let mut input = SessionWatchInput::default().include_entries(true);
    input.include_checkpoints = Some(true);
    let mut watch = ctl.watch(input.clone()).await.unwrap();
    let before = checkpoint(&mut watch).await;
    for i in 0..1100 {
        fake.push(Entry::new(
            format!("entry-{i}"),
            s.address.clone(),
            Author::new(AuthorKind::Assistant, true),
            "answer",
        ));
    }
    for _ in 0..1000 {
        assert!(
            matches!(watch.next().await, Some(Ok(WatchItem::Event(event))) if event.r#type() == "entry.added")
        );
    }
    assert_eq!(watch.checkpoint(), Some(&before));
    let middle = checkpoint(&mut watch).await;
    assert_ne!(middle, before);
    drop(watch);
    input.checkpoint = Some(middle.clone());
    let mut resumed = ctl.watch(input.clone()).await.unwrap();
    initial(&mut resumed).await;
    for i in 1000..1100 {
        let Some(Ok(WatchItem::Event(Event {
            kind: EventKind::EntryAdded { entry, .. },
            ..
        }))) = resumed.next().await
        else {
            panic!()
        };
        assert_eq!(entry.id, format!("entry-{i}"));
    }
    checkpoint(&mut resumed).await;
    input.once = Some(true);
    let mut once = ctl.watch(input).await.unwrap();
    initial(&mut once).await;
    assert!(
        matches!(once.next().await, Some(Ok(WatchItem::Event(event))) if event.r#type() == "entry.added")
    );
    assert!(
        matches!(once.next().await, Some(Ok(WatchItem::End(end))) if end.ended == WatchEnded::Matched)
    );
    assert!(
        once.checkpoint().is_none(),
        "No checkpoint may acknowledge discarded data"
    );
}

#[tokio::test(start_paused = true)]
async fn invalid_resume_is_reported_per_session_without_resetting_the_cursor() {
    let (ctl, _, s) = setup();
    let mut saved = WatchCheckpoint::default();
    let bad = Cursor::new("not-a-native-cursor").unwrap();
    saved.cursors.insert(s.address.clone(), bad.clone());
    let mut input = SessionWatchInput::default().include_entries(true);
    input.checkpoint = Some(saved);
    input.include_checkpoints = Some(true);
    input.timeout_ms = Some(30);
    let mut watch = ctl.watch(input).await.unwrap();
    initial(&mut watch).await;
    assert!(
        matches!(watch.next().await, Some(Ok(WatchItem::Event(Event { kind: EventKind::SessionProblem { problem, .. }, .. }))) if problem.code == ErrorCode::CursorInvalid)
    );
    assert_eq!(checkpoint(&mut watch).await.cursors[&s.address], bad);
    while let Some(Ok(item)) = watch.next().await {
        if let WatchItem::Event(event) = item {
            assert_eq!(event.r#type(), "watch.checkpoint");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn activity_only_records_advance_and_literal_search_does_not_change_plain_reads() {
    let (ctl, fake, s) = setup();
    let mut input = SessionWatchInput::default();
    input.events = Some(vec![WatchEventType::ActivityAdded]);
    let mut watch = ctl.watch(input).await.unwrap();
    initial(&mut watch).await;
    fake.push_activity(
        Activity::new(
            "tool-1",
            s.address.clone(),
            ActivityKind::ToolCall,
            ActivityStatus::Started,
            "shell",
        )
        .with_detail("printf ÜBER [test]"),
    );
    assert!(
        matches!(watch.next().await, Some(Ok(WatchItem::Event(event))) if event.r#type() == "activity.added")
    );
    let plain = ctl
        .read(SessionReadInput::new(s.address.to_string()))
        .await
        .unwrap();
    assert!(plain.entries.is_empty() && plain.activities.is_empty());
    let mut read = SessionReadInput::new(s.address.to_string());
    read.include_activity = Some(true);
    read.search = Some("über [test]".into());
    let found = ctl.read(read.clone()).await.unwrap();
    assert_eq!(found.activities.len(), 1);
    read.since = Some(found.cursor);
    assert!(ctl.read(read).await.unwrap().activities.is_empty());
}

#[tokio::test(start_paused = true)]
async fn unchanged_revisions_skip_history_reads_but_completion_changes_are_observed() {
    let (ctl, fake, s) = setup();
    let mut input = SessionWatchInput::default().include_entries(true);
    input.timeout_ms = Some(200);
    let mut watch = ctl.watch(input).await.unwrap();
    initial(&mut watch).await;
    assert_eq!(fake.reads(), 1);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), watch.next())
            .await
            .is_err()
    );
    assert_eq!(
        fake.reads(),
        1,
        "Unchanged transcript must not be reread each poll"
    );
    fake.complete(
        &s.id,
        TurnCompletion::new(Some("turn".into()), Outcome::Completed, None),
    );
    assert!(
        matches!(watch.next().await, Some(Ok(WatchItem::Event(event))) if event.r#type() == "turn.completed")
    );
    assert_eq!(fake.reads(), 2);
}

#[tokio::test(start_paused = true)]
async fn activity_deduplication_emits_changed_details_with_the_same_native_id() {
    let (ctl, fake, s) = setup();
    let mut input = SessionWatchInput::default();
    input.include_activity = Some(true);
    input.timeout_ms = Some(200);
    let mut watch = ctl.watch(input).await.unwrap();
    initial(&mut watch).await;
    let activity = Activity::new(
        "call",
        s.address.clone(),
        ActivityKind::ToolCall,
        ActivityStatus::Started,
        "shell",
    )
    .with_detail("first");
    fake.push_activity(activity.clone());
    assert!(
        matches!(watch.next().await, Some(Ok(WatchItem::Event(event))) if event.r#type() == "activity.added")
    );
    fake.push_activity(activity.clone());
    assert!(
        tokio::time::timeout(Duration::from_millis(30), watch.next())
            .await
            .is_err()
    );
    fake.push_activity(activity.with_detail("other"));
    let Some(Ok(WatchItem::Event(Event {
        kind: EventKind::ActivityAdded { activity, .. },
        ..
    }))) = watch.next().await
    else {
        panic!()
    };
    assert_eq!(activity.detail.as_deref(), Some("other"));
}

fn session(id: &str, status: Status) -> Session {
    let mut s = Session::new(Address::new("fake", id).unwrap(), SessionState::new(status));
    s.name = Some("review".into());
    s.can_read = true;
    s.can_receive = true;
    s
}
fn setup() -> (AgentCtl, FakeBackend, Session) {
    let fake = FakeBackend::new("fake");
    let s = session("a08d586d-bfda-57f4-b650-d812b66cf95f", Status::Idle);
    fake.upsert(s.clone());
    let ctl = AgentCtl::builder()
        .backend(fake.clone())
        .sender(Sender::External)
        .poll_interval(Duration::from_millis(10))
        .build()
        .unwrap();
    (ctl, fake, s)
}
async fn initial(watch: &mut Watch) -> Vec<String> {
    let mut names = vec![];
    while let Some(item) = watch.next().await {
        if let WatchItem::Event(event) = item.unwrap() {
            let ready = event.r#type() == "watch.ready";
            names.push(event.r#type().into());
            if ready {
                break;
            }
        }
    }
    names
}

#[tokio::test]
async fn exact_send_never_falls_back_to_names_or_changes_host_sender_policy() {
    let (_, fake, mut session) = setup();
    fake.set_identity(Some(session.id.clone()));
    let host = AgentCtl::builder().backend(fake.clone()).build().unwrap();
    let external = host.with_sender(Sender::External);
    assert!(
        host.self_get(SelfGetInput::default())
            .await
            .unwrap()
            .info
            .address
            .is_some()
    );
    assert!(
        external
            .self_get(SelfGetInput::default())
            .await
            .unwrap()
            .info
            .address
            .is_none()
    );
    let input = MessageSendInput::new(session.address.to_string(), "literal message");
    session.state.status = Status::Offline;
    fake.upsert(session.clone());
    assert_eq!(
        external.send_exact(input.clone()).await.unwrap_err().code(),
        ErrorCode::SessionCannotReceive
    );
    fake.remove(&session.id);
    let mut alias = Session::new(
        Address::new("fake", "different-id").unwrap(),
        SessionState::new(Status::Idle),
    );
    alias.name = Some(session.id);
    alias.can_receive = true;
    fake.upsert(alias);
    assert_eq!(
        external.send_exact(input).await.unwrap_err().code(),
        ErrorCode::TargetNotFound
    );
    assert_eq!(fake.sends(), 0);
}

#[tokio::test(start_paused = true)]
async fn watch_reports_native_hierarchy_changes() {
    let (ctl, fake, mut s) = setup();
    let mut watch = ctl.watch(SessionWatchInput::default()).await.unwrap();
    initial(&mut watch).await;
    s.parent = Some(Address::new("fake", "parent").unwrap());
    s.agent_name = Some("Halley".into());
    s.agent_role = Some("explorer".into());
    fake.upsert(s.clone());
    let WatchItem::Event(event) = watch.next().await.unwrap().unwrap() else {
        panic!()
    };
    assert!(
        matches!(event.kind, EventKind::SessionChanged { changed, snapshot, .. }
        if changed == vec![SessionField::Parent, SessionField::AgentName, SessionField::AgentRole] && snapshot == s)
    );
}
#[test]
fn exact_target_resolution_never_guesses() {
    let first = session("a08d586d-bfda-57f4-b650-d812b66cf95f", Status::Idle);
    let second = session("a08d586d-0000-7000-8000-000000000000", Status::Idle);
    assert_eq!(
        target::resolve(&first.id, &[first.clone(), second.clone()])
            .unwrap()
            .id,
        first.id
    );
    assert_eq!(
        target::resolve("fake:review", &[first.clone(), second.clone()])
            .unwrap_err()
            .code(),
        ErrorCode::TargetAmbiguous
    );
    assert_eq!(
        target::resolve("a08d586d", &[first.clone(), second])
            .unwrap_err()
            .code(),
        ErrorCode::TargetAmbiguous
    );
    assert_eq!(
        target::resolve("rev", &[first]).unwrap_err().code(),
        ErrorCode::TargetNotFound
    );
}
#[tokio::test]
async fn direct_uuid_lookup_preserves_offline_and_selector_rules() {
    let (ctl, fake, mut first) = setup();
    let address = first.address.to_string();
    assert_eq!(
        ctl.resolve(&address, false).await.unwrap().address,
        first.address
    );
    first.state.status = Status::Offline;
    fake.upsert(first.clone());
    assert_eq!(
        ctl.resolve(&address, false).await.unwrap_err().code(),
        ErrorCode::TargetNotFound
    );
    assert_eq!(
        ctl.resolve(&address, true).await.unwrap().state.status,
        Status::Offline
    );
    let second = session("a08d586d-0000-7000-8000-000000000000", Status::Idle);
    fake.upsert(second.clone());
    assert_eq!(
        ctl.resolve("fake:review", true).await.unwrap_err().code(),
        ErrorCode::TargetAmbiguous
    );
    assert_eq!(
        ctl.resolve("fake:a08d586d", true).await.unwrap_err().code(),
        ErrorCode::TargetAmbiguous
    );
    // An exact ID takes precedence over somebody else's UUID-shaped name.
    first.name = Some(second.id.clone());
    fake.upsert(first);
    assert_eq!(
        ctl.resolve(&second.address.to_string(), true)
            .await
            .unwrap()
            .address,
        second.address
    );
    fake.remove(&second.id);
    assert_eq!(
        ctl.resolve(&second.address.to_string(), true)
            .await
            .unwrap()
            .address
            .to_string(),
        address
    );
}

#[tokio::test(start_paused = true)]
async fn watch_snapshot_changes_outage_recovery_and_cancel() {
    let (ctl, fake, mut s) = setup();
    let mut watch = ctl.watch(SessionWatchInput::default()).await.unwrap();
    assert_eq!(
        initial(&mut watch).await,
        ["backend.changed", "session.added", "watch.ready"]
    );
    s.state = SessionState::new(Status::Busy);
    fake.upsert(s.clone());
    let WatchItem::Event(e) = watch.next().await.unwrap().unwrap() else {
        panic!()
    };
    assert!(
        matches!(e.kind,EventKind::SessionChanged{changed,..} if changed==vec![SessionField::State])
    );
    fake.set_available(false);
    assert_eq!(
        match watch.next().await.unwrap().unwrap() {
            WatchItem::Event(e) => e.r#type().to_string(),
            _ => panic!(),
        },
        "backend.changed"
    );
    let WatchItem::Event(stale_ev) = watch.next().await.unwrap().unwrap() else {
        panic!()
    };
    assert!(matches!(
        stale_ev.kind,
        EventKind::SessionChanged { ref snapshot, ref changed, .. }
            if changed == &vec![SessionField::State] && snapshot.state.stale == Some(true)
    ));
    fake.set_available(true);
    assert_eq!(
        match watch.next().await.unwrap().unwrap() {
            WatchItem::Event(e) => e.r#type().to_string(),
            _ => panic!(),
        },
        "backend.changed"
    );
    let WatchItem::Event(fresh_ev) = watch.next().await.unwrap().unwrap() else {
        panic!()
    };
    assert!(matches!(
        fresh_ev.kind,
        EventKind::SessionChanged { ref snapshot, ref changed, .. }
            if changed == &vec![SessionField::State] && snapshot.state.stale.is_none()
    ));
    fake.remove(&s.id);
    assert_eq!(
        match watch.next().await.unwrap().unwrap() {
            WatchItem::Event(e) => e.r#type().to_string(),
            _ => panic!(),
        },
        "session.removed"
    );
    watch.cancel();
    assert!(
        matches!(watch.next().await,Some(Ok(WatchItem::End(o))) if o.ended==WatchEnded::Cancelled)
    );
    assert!(watch.next().await.is_none());
}
#[tokio::test(start_paused = true)]
async fn watch_ignores_old_entries_ext_and_updated_time() {
    let (ctl, fake, mut s) = setup();
    fake.push(Entry::new(
        "old",
        s.address.clone(),
        Author::new(AuthorKind::Assistant, true),
        "old text",
    ));
    let mut input = SessionWatchInput::default().include_entries(true);
    input.timeout_ms = Some(50);
    let mut watch = ctl.watch(input).await.unwrap();
    initial(&mut watch).await;
    s.updated_at = Some(now());
    s.ext.insert("unstable".into(), true.into());
    fake.upsert(s);
    assert!(
        matches!(watch.next().await,Some(Ok(WatchItem::End(o))) if o.ended==WatchEnded::Timeout)
    );
}
#[tokio::test(start_paused = true)]
async fn watch_future_cancellation_keeps_the_stream_usable() {
    let (ctl, fake, mut s) = setup();
    let mut watch = ctl.watch(SessionWatchInput::default()).await.unwrap();
    initial(&mut watch).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(1), watch.next())
            .await
            .is_err()
    );
    s.name = Some("new".into());
    fake.upsert(s);
    assert!(
        matches!(watch.next().await,Some(Ok(WatchItem::Event(e))) if e.r#type()=="session.changed")
    );
}
#[tokio::test(start_paused = true)]
async fn ask_correlates_delivery_and_never_resends_on_timeout() {
    let (ctl, fake, s) = setup();
    fake.auto_reply(Some("Reviewed.".into()));
    let answer = ctl
        .ask(MessageAskInput::new(s.address.to_string(), "Review this"))
        .await
        .unwrap();
    assert_eq!(answer.reply.text, "Reviewed.");
    assert_eq!(answer.delivery, Delivery::Delivered);
    assert_eq!(fake.sends(), 1);
    fake.auto_reply(None);
    let error = ctl
        .ask(MessageAskInput::new(s.address.to_string(), "Another question").timeout_ms(100))
        .await
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::Timeout);
    assert!(error.as_protocol().request_sent);
    assert!(error.as_protocol().message_id.is_some());
    assert!(error.as_protocol().cursor.is_some());
    assert_eq!(fake.sends(), 2);
}
#[tokio::test(start_paused = true)]
async fn held_delivery_has_distinct_error_and_recovery_cursor() {
    let (ctl, fake, s) = setup();
    fake.hide_delivery(true);
    let mut input = MessageAskInput::new(s.address.to_string(), "Question");
    input.timeout_ms = Some(1000);
    input.delivery_timeout_ms = Some(50);
    let error = ctl.ask(input).await.unwrap_err();
    assert_eq!(error.code(), ErrorCode::DeliveryUnconfirmed);
    assert!(error.as_protocol().request_sent);
    assert_eq!(fake.sends(), 1);
}
#[tokio::test(start_paused = true)]
async fn blocked_and_busy_errors_before_sending() {
    let (ctl, fake, mut s) = setup();
    s.state = SessionState::new(Status::Waiting);
    s.state.waiting_for = Some(WaitingFor::Permission);
    fake.upsert(s.clone());
    let mut wait = SessionWaitInput::new(s.address.to_string());
    wait.fail_on_blocked = Some(true);
    assert_eq!(ctl.wait(wait).await.unwrap_err().code(), ErrorCode::Blocked);
    let mut ask = MessageAskInput::new(s.address.to_string(), "Question");
    ask.if_busy = Some(AskIfBusy::Fail);
    assert_eq!(ctl.ask(ask).await.unwrap_err().code(), ErrorCode::Busy);
    assert_eq!(fake.sends(), 0);
}
#[tokio::test]
async fn partial_backend_failure_and_external_identity() {
    let (ctl, fake, s) = setup();
    fake.set_identity(Some(s.id.clone()));
    assert!(
        !ctl.self_get(SelfGetInput::default())
            .await
            .unwrap()
            .info
            .in_session
    );
    let missing = FakeBackend::new("missing");
    missing.set_available(false);
    let ctl = AgentCtl::builder()
        .backend(fake)
        .backend(missing)
        .build()
        .unwrap();
    let listed = ctl.list(SessionListInput::default()).await.unwrap();
    assert_eq!(listed.sessions.len(), 1);
    assert_eq!(listed.backends.len(), 2);
    assert!(!listed.backends[1].available);
}

#[test]
fn embedding_types_move_to_host_owned_tasks() {
    fn send_sync<T: Send + Sync>() {}
    fn send<T: Send + 'static>() {}
    send_sync::<AgentCtl>();
    send::<Watch>();
    send::<Error>();
}
#[tokio::test]
async fn persistent_guard_serializes_concurrent_senders_and_exempts_external_hosts() {
    let (_, fake, s) = setup();
    fake.set_identity(Some(s.id.clone()));
    let state = tempfile::tempdir().unwrap();
    let ledger_dir = state.path().join("private-ledger");
    let ctl = AgentCtl::builder()
        .backend(fake.clone())
        .state_dir(&ledger_dir)
        .max_sends(1)
        .build()
        .unwrap();
    let (a, b) = tokio::join!(
        ctl.send(MessageSendInput::new(
            s.address.to_string(),
            "NeverStoreThisBody"
        )),
        ctl.send(MessageSendInput::new(
            s.address.to_string(),
            "NeverStoreThisBody"
        ))
    );
    assert_ne!(
        a.is_ok(),
        b.is_ok(),
        "Unexpected guard results: {a:?} {b:?}"
    );
    let error = a.err().or(b.err()).unwrap();
    assert_eq!(error.code(), ErrorCode::RateLimited);
    assert_eq!(fake.sends(), 1);
    let ledger = std::fs::read_to_string(ledger_dir.join("sends.json")).unwrap();
    assert!(!ledger.contains("NeverStoreThisBody"));
    let external = AgentCtl::builder()
        .backend(fake.clone())
        .sender(Sender::External)
        .state_dir(&ledger_dir)
        .max_sends(0)
        .build()
        .unwrap();
    external
        .send(MessageSendInput::new(
            s.address.to_string(),
            "external request",
        ))
        .await
        .unwrap();
    assert_eq!(fake.sends(), 2);
}
#[tokio::test(start_paused = true)]
async fn responding_turn_without_final_phase_uses_native_completion() {
    let (ctl, fake, s) = setup();
    let producer = fake.clone();
    let target = s.clone();
    let (reply, _) = tokio::join!(
        ctl.ask(MessageAskInput::new(s.address.to_string(), "Question").timeout_ms(1000)),
        async move {
            while producer.sends() == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            let mut entry = Entry::new(
                "without-phase",
                target.address.clone(),
                Author::new(AuthorKind::Assistant, true),
                "Last text without phase",
            );
            entry.turn_id = Some("turn-1".into());
            producer.push(entry);
            producer.complete(
                &target.id,
                TurnCompletion::new(Some("turn-1".into()), Outcome::Completed, Some(now())),
            );
            producer.upsert(target);
        }
    );
    assert_eq!(reply.unwrap().reply.text, "Last text without phase");
    assert_eq!(fake.sends(), 1);
}
#[tokio::test(start_paused = true)]
async fn watch_drains_large_deltas_one_bounded_page_at_a_time() {
    let (ctl, fake, s) = setup();
    let mut watch = ctl
        .watch(SessionWatchInput::default().include_entries(true))
        .await
        .unwrap();
    initial(&mut watch).await;
    for i in 0..1100 {
        fake.push(Entry::new(
            format!("entry-{i}"),
            s.address.clone(),
            Author::new(AuthorKind::Assistant, true),
            "text",
        ));
    }
    for i in 0..1100 {
        let Some(Ok(WatchItem::Event(event))) = watch.next().await else {
            panic!()
        };
        let EventKind::EntryAdded { entry, .. } = event.kind else {
            panic!()
        };
        assert_eq!(entry.id, format!("entry-{i}"));
        if i == 999 {
            assert!(watch.has_pending());
        }
    }
    assert!(!watch.has_pending());
}

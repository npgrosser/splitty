use super::*;
use splitty_core::{
    ids::{PaneId, ScreenId, SessionId},
    mux::{Op, SessionStatus},
    pty::testing::{pty_available, wait_until},
};

#[tokio::test]
async fn unattended_exit_uses_the_host_policy_and_removes_an_emptied_screen() {
    if !pty_available() {
        return;
    }
    for (policy, code, removed) in [
        ("always", 23, true),
        ("graceful", 0, true),
        ("graceful", 23, false),
        ("never", 0, false),
    ] {
        let temp = tempfile::tempdir().expect("temporary directory");
        let app = state(ADDR, temp.path());
        app.config.write().expect("settings").terminal.close_on_exit = policy.into();
        app.mux_store
            .dispatch(Op::CreateScreen {
                name: None,
                screen_id: Some("screen".into()),
                new_pane_id: Some("pane".into()),
                shell_profile_id: None,
            })
            .expect("screen");
        let sid = app
            .mux_store
            .get_screen(&ScreenId::from("screen"))
            .expect("screen")
            .panes[&PaneId::from("pane")]
            .session_id
            .clone()
            .expect("session");
        let backend = app.client_state.dispatcher.backend();
        let session = backend
            .create(command_opts(
                sid.as_str(),
                &format!("printf 'final output'; exit {code}"),
            ))
            .await
            .expect("PTY");
        assert!(
            wait_until(WAIT, || *session.done().borrow()
                && session.output_complete())
            .await
        );
        // Move after process exit but before observation: ownership follows its session.
        app.mux_store
            .dispatch(Op::MovePaneToScreen {
                screen_id: "screen".into(),
                pane_id: "pane".into(),
                target_screen_id: "moved".into(),
                create_screen: true,
                screen_name: None,
            })
            .expect("move");
        // An exit the observer did not see happen, as one while no daemon
        // ran, keeps its pane through the final-output grace.
        let mut observer = crate::service::pane_state::Observer::default();
        let now = std::time::Instant::now();
        observer.refresh(&app.service, now).await;
        assert!(
            app.mux_store
                .get_screen(&"moved".into())
                .expect("screen")
                .panes
                .contains_key(&"pane".into()),
            "final-output grace"
        );
        let (event_sender, mut events) = crate::client_session::sender::ClientSender::channel();
        let _subscription = app.client_state.notify_tx.subscribe(Arc::new(event_sender));
        observer
            .refresh(&app.service, now + Duration::from_secs(4))
            .await;
        let screen = app.mux_store.get_screen(&"moved".into());
        assert_eq!(screen.is_none(), removed, "{policy}/{code}");
        assert_eq!(backend.get(sid.as_str()).is_none(), removed);
        // Clients learn of the removed screen by a nudge without a screen ID.
        let mut workspace_nudges = 0;
        while let Ok(event) = events.try_recv() {
            let crate::client_session::Message::Text(text) = &event.value else {
                panic!("text event");
            };
            let event: serde_json::Value = serde_json::from_str(text).expect("event");
            if event["type"] == "mux.nudge" && event.get("screenId").is_none() {
                workspace_nudges += 1;
            }
        }
        assert_eq!(workspace_nudges, usize::from(removed), "{policy}/{code}");
        if let Some(screen) = screen {
            assert_eq!(screen.sessions[&sid].status, SessionStatus::Exited);
            assert_eq!(screen.sessions[&sid].exit_code, Some(code));
            assert!(!screen.sessions[&sid].busy);
            assert!(String::from_utf8_lossy(&session.scrollback()).contains("final output"));
            backend.close(sid.as_str()).expect("cleanup");
        }
    }
}

/// The session of a new screen's only pane, running `script`.
async fn screen_session(
    app: &TestState,
    screen: &str,
    script: &str,
) -> (SessionId, Arc<dyn splitty_core::pty::SessionHandle>) {
    app.mux_store
        .dispatch(Op::CreateScreen {
            name: None,
            screen_id: Some(screen.into()),
            new_pane_id: Some(format!("{screen}-pane").as_str().into()),
            shell_profile_id: None,
        })
        .expect("screen");
    let sid = app
        .mux_store
        .session_id_for_pane(&PaneId::from(format!("{screen}-pane").as_str()))
        .expect("session");
    let session = app
        .client_state
        .dispatcher
        .backend()
        .create(command_opts(sid.as_str(), script))
        .await
        .expect("PTY");
    (sid, session)
}

/// terminal-sessions, Process Exit (Pane closes with its exit): the running
/// observer applies the exit policy when the program's exit and the end of its
/// output are seen, not at its next metadata read: with reads an hour apart,
/// the pane and its screen go well within the final-output grace, with the
/// last output recorded.
#[tokio::test]
async fn an_exit_whose_output_ended_closes_its_pane_at_once() {
    if !pty_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temporary directory");
    let app = state(ADDR, temp.path());
    let (sid, session) =
        screen_session(&app, "screen", "read line; printf 'final output'; exit 0").await;
    crate::service::pane_state::start_every(&app.service, Duration::from_secs(3600));
    let observed = || {
        app.mux_store
            .get_screen(&"screen".into())
            .is_some_and(|screen| screen.sessions[&sid].display_title.is_some())
    };
    assert!(wait_until(WAIT, observed).await, "the first metadata read");
    session.write(b"\n").await.expect("input");
    assert!(
        wait_until(WAIT, || *session.done().borrow()).await,
        "exited"
    );
    let exited = std::time::Instant::now();
    assert!(
        wait_until(WAIT, || app
            .mux_store
            .get_screen(&"screen".into())
            .is_none())
        .await,
        "the pane closed without another metadata read"
    );
    let latency = exited.elapsed();
    assert!(latency < Duration::from_secs(1), "closed after {latency:?}");
    let backend = app.client_state.dispatcher.backend();
    assert!(backend.get(sid.as_str()).is_none(), "session closed");
    assert!(String::from_utf8_lossy(&session.scrollback()).contains("final output"));
}

/// terminal-sessions, Process Exit (Terminal held open after the exit): a
/// program seen to exit whose terminal a surviving process holds open keeps
/// its pane through the final-output grace, then the policy applies anyway.
#[tokio::test]
async fn an_exit_whose_output_continues_closes_after_the_grace() {
    if !pty_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temporary directory");
    let app = state(ADDR, temp.path());
    // The background process ignores the hangup at the shell's exit and keeps
    // the terminal open.
    let (sid, session) = screen_session(
        &app,
        "screen",
        "read line; (trap '' HUP; exec sleep 5) & printf 'final output'; exit 0",
    )
    .await;
    let mut observer = crate::service::pane_state::Observer::default();
    observer
        .refresh(&app.service, std::time::Instant::now())
        .await;
    session.write(b"\n").await.expect("input");
    assert!(
        wait_until(WAIT, || *session.done().borrow()).await,
        "exited"
    );
    assert!(!session.output_complete(), "the terminal is still open");
    let now = std::time::Instant::now();
    observer.refresh(&app.service, now).await;
    let screen = app.mux_store.get_screen(&"screen".into()).expect("screen");
    assert_eq!(screen.sessions[&sid].status, SessionStatus::Exited);
    observer
        .refresh(&app.service, now + Duration::from_secs(4))
        .await;
    assert!(app.mux_store.get_screen(&"screen".into()).is_none());
    assert!(String::from_utf8_lossy(&session.scrollback()).contains("final output"));
}

/// workspace-model, Split Session Inheritance (Split beside an agent in a
/// worktree, Split beside a shell that moved, Split beside a shell in a shell).
#[tokio::test]
async fn a_split_starts_where_the_shell_is_and_not_where_its_program_went() {
    if !pty_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temporary directory");
    let root = temp.path().canonicalize().expect("path");
    for folder in ["app/tree", "other"] {
        std::fs::create_dir_all(root.join(folder)).expect("folder");
    }
    let app = state(ADDR, temp.path());
    use_test_shell(&app);
    let router = super::super::build_control_router(app.service.clone());
    app.mux_store
        .dispatch(Op::CreateScreen {
            name: None,
            screen_id: Some("screen".into()),
            new_pane_id: Some("pane".into()),
            shell_profile_id: None,
        })
        .expect("screen");
    let sid = app
        .mux_store
        .session_id_for_pane(&"pane".into())
        .expect("session");
    let backend = app.client_state.dispatcher.backend();
    let mut opts = splitty_core::pty::testing::sh_opts(sid.as_str(), "");
    opts.shell_args = vec!["-i".into()];
    opts.dir = root.join("app").to_str().expect("path").into();
    let session = backend.create(opts).await.expect("PTY");
    let mut observer = crate::service::pane_state::Observer::default();
    let in_tree = "sh -c 'cd /ROOT/app/tree; exec sleep 300'\n";
    for (input, program, program_folder, shell_folder) in [
        ("", None, "app", "app"),
        (in_tree, Some("sleep"), "app/tree", "app"),
        // The interrupt key ends the program.
        ("\x03", None, "app", "app"),
        ("cd /ROOT/other\n", None, "other", "other"),
        ("sh -i\n", Some("sh"), "other", "other"),
        ("cd /ROOT/app\n", Some("sh"), "app", "app"),
        (in_tree, Some("sleep"), "app/tree", "app"),
    ] {
        let input = input.replace("/ROOT", root.to_str().expect("path"));
        session.write(input.as_bytes()).await.expect("input");
        let there = || {
            let title = session.title();
            let runs = program.map_or(title.base_shell, |name| {
                !title.base_shell && (title.proc == name || (name == "sh" && title.is_shell()))
            });
            runs && Path::new(&title.cwd) == root.join(program_folder)
        };
        assert!(wait_until(WAIT, there).await, "{input:?}");
        observer
            .refresh(&app.service, std::time::Instant::now())
            .await;
        let screen = app.mux_store.get_screen(&"screen".into()).expect("screen");
        let pane = &screen.panes[&PaneId::from("pane")];
        assert_eq!(
            pane.cwd.as_deref().map(Path::new),
            Some(root.join(program_folder).as_path()),
            "the pane names the folder of the program, {input:?}"
        );
        let op = json!({"type":"split_pane","paneId":"pane","axis":"horizontal"});
        let body = json!({"screenId":"screen","op":op});
        let (status, answer) = exchange(&router, api("POST", "/api/mux/op", Some(&body))).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let created = answer["created"][0]["sessionId"].as_str().expect("session");
        let beside = backend.get(created).expect("session");
        let there = || Path::new(&beside.title().cwd) == root.join(shell_folder);
        assert!(wait_until(WAIT, there).await, "{input:?}");
    }
    backend.close_all();
}

#[tokio::test]
async fn unattended_metadata_populates_snapshots_and_cli_pane_titles() {
    if !pty_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temporary directory");
    let app = state(ADDR, temp.path());
    app.mux_store
        .dispatch(Op::CreateScreen {
            name: None,
            screen_id: Some("screen".into()),
            new_pane_id: Some("pane".into()),
            shell_profile_id: None,
        })
        .expect("screen");
    let sid = app
        .mux_store
        .get_screen(&"screen".into())
        .expect("screen")
        .panes[&PaneId::from("pane")]
        .session_id
        .clone()
        .expect("session");
    let backend = app.client_state.dispatcher.backend();
    let session = backend
        .create(command_opts(
            sid.as_str(),
            r"read line; printf '\033]2;Live title\007'; sleep 30",
        ))
        .await
        .expect("PTY");
    let (mut peer, task) = conformance::framed(&app, splitty_core::native_api::Role::Main).await;
    conformance::next_text(&mut peer, "mux.welcome").await;
    use splitty_transport::wire::Kind;
    peer.sender
        .json(Kind::Text, &json!({"type":"attach","id":sid}))
        .unwrap();
    conformance::next_text(&mut peer, "attached").await;
    peer.sender
        .json(Kind::Text, &json!({"type":"input","id":sid,"data":"go\n"}))
        .unwrap();
    assert!(
        wait_until(WAIT, || session.osc_title_watch().borrow().title
            == "Live title")
        .await
    );
    let mut observer = crate::service::pane_state::Observer::default();
    let publication = app.client_state.effect_runner.publication.lock().await;
    let mut refresh = Box::pin(observer.refresh(&app.service, std::time::Instant::now()));
    assert!(
        tokio::time::timeout(Duration::from_millis(10), &mut refresh)
            .await
            .is_err(),
        "metadata waits until spawn publication is complete"
    );
    drop(publication);
    refresh.await;
    let screen = app.mux_store.get_screen(&"screen".into()).expect("screen");
    let entry = &screen.sessions[&sid];
    assert!(entry.display_title.is_some());
    assert_eq!(
        screen.panes[&PaneId::from("pane")].title,
        entry.display_title
    );
    assert_eq!(entry.busy, session.title().busy());
    assert_eq!(entry.status, SessionStatus::Running);
    let no_title = tokio::time::timeout(Duration::from_millis(1100), async {
        while let Some(frame) = peer.recv().await {
            if frame.frame.kind == Kind::Text {
                let message = frame.frame.decode::<serde_json::Value>().unwrap();
                assert_ne!(message["type"], "title");
            }
        }
    })
    .await;
    assert!(no_title.is_err(), "the connection remains open");
    peer.shutdown().await;
    task.await.unwrap().unwrap();
    backend.close(sid.as_str()).expect("cleanup");
}

/// session-keepers, Adoption On Daemon Start (The title outlives the output
/// that set it): the recorded title of a program stays although its session has
/// never seen it, until the program sets another or ends. No other program gets
/// it, and an older record, which does not name the program, gives it only to
/// one whose title Splitty cannot have made itself.
#[tokio::test]
async fn a_program_keeps_its_title_when_its_session_is_taken_over() {
    if !pty_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temporary directory");
    let app = state(ADDR, temp.path());
    let home = dirs::home_dir().unwrap_or_default();
    let home = home.to_string_lossy();
    // Programs that are not the shell of their terminal.
    let shell = r#"set -m; sh -c "read line; printf '\033]2;New name\007'; sleep 30"; read line"#;
    let plain = "set -m; cat; cat; read line";
    for (name, script, recorded, stays) in [
        ("same", shell, Some(0), true),
        ("other", shell, Some(1), false),
        ("old-shell", shell, None, false),
        ("old", plain, None, true),
    ] {
        let (sid, session) = screen_session(&app, name, script).await;
        assert!(wait_until(WAIT, || session.title().busy()).await);
        let info = session.title();
        app.mux_store
            .dispatch(Op::UpdateSessionMetadata {
                session_id: sid.clone(),
                display_title: "Old name".into(),
                title_process: recorded.map(|other: u32| info.pid + other),
                cwd: String::new(),
                shell_cwd: None,
                busy: true,
                exited: false,
                exit_code: None,
                close: false,
            })
            .expect("the record of an earlier service");
        let mut observer = crate::service::pane_state::Observer::default();
        let title = || {
            let screen = app.mux_store.get_screen(&name.into()).expect("screen");
            screen.sessions[&sid].display_title.clone().expect("title")
        };
        let made = info.display_title("", &home);
        for _ in 0..2 {
            observer
                .refresh(&app.service, std::time::Instant::now())
                .await;
            assert_eq!(title(), if stays { "Old name" } else { &made }, "{name}");
        }
        if script == shell {
            session.write(b"\n").await.expect("input");
            let set = || session.osc_title_watch().borrow().title == "New name";
            assert!(wait_until(WAIT, set).await);
        } else {
            session.write(b"\x04").await.expect("end of input");
            let next = || Some(session.title()).is_some_and(|t| t.busy() && t.pid != info.pid);
            assert!(wait_until(WAIT, next).await);
        }
        observer
            .refresh(&app.service, std::time::Instant::now())
            .await;
        assert_eq!(title(), if script == shell { "New name" } else { "cat" });
        let backend = app.client_state.dispatcher.backend();
        backend.close(sid.as_str()).expect("cleanup");
    }
}

/// session-keepers, Adoption On Daemon Start (The title outlives the output
/// that set it): a title belongs to the program that was in front when it was
/// set, not to one that is in front later.
#[tokio::test]
async fn a_title_belongs_to_the_program_that_set_it() {
    if !pty_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temporary directory");
    let app = state(ADDR, temp.path());
    // A program that puts another one in front and comes back.
    let script = r#"set -m; sh -mc "read a; printf '\033]2;Outer\007'; read a; sh -c \"read b; printf '\033]2;Inner\007'\"; read a; sleep 30"; read a"#;
    let (sid, session) = screen_session(&app, "screen", script).await;
    let mut observer = crate::service::pane_state::Observer::default();
    let mut look = async || {
        observer
            .refresh(&app.service, std::time::Instant::now())
            .await;
        let screen = app.mux_store.get_screen(&"screen".into()).expect("screen");
        let entry = &screen.sessions[&sid];
        (entry.display_title.clone(), entry.title_process)
    };
    let title = || session.osc_title_watch().borrow().title.clone();
    let front = || Some(session.title()).filter(|t| t.busy()).map(|t| t.pid);
    assert!(wait_until(WAIT, || front().is_some()).await);
    let outer = front().expect("program");
    look().await;
    session.write(b"\n").await.expect("input");
    assert!(wait_until(WAIT, || title() == "Outer").await);
    assert_eq!(look().await, (Some("Outer".into()), Some(outer)));
    session.write(b"\n").await.expect("input");
    let other = || front().is_some_and(|pid| pid != outer);
    assert!(wait_until(WAIT, other).await);
    assert_eq!(look().await, (Some("Outer".into()), Some(0)));
    session.write(b"\n").await.expect("input");
    let back = || title() == "Inner" && front() == Some(outer);
    assert!(wait_until(WAIT, back).await);
    assert_eq!(look().await, (Some("Inner".into()), Some(0)));
    let backend = app.client_state.dispatcher.backend();
    backend.close(sid.as_str()).expect("cleanup");
}

/// program-status, Status Record Lifetime (Agent killed without clearing,
/// Done survives the prompt): a program started from a pane's shell reports
/// and is killed; once the observer sees the shell in the foreground again,
/// a `blocked` record is gone, while a `done` record of a second pane
/// survives the same sequence and the shell's prompt mark.
#[tokio::test]
async fn a_killed_programs_block_ends_when_its_shell_is_back_but_done_stays() {
    use splitty_core::pty::status::StatusState;
    if !pty_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temporary directory");
    let app = state(ADDR, temp.path());
    let backend = app.client_state.dispatcher.backend();
    let mut sessions = Vec::new();
    // The shell of the first pane has no integration and marks no prompt.
    for (pane, report, prompt) in [
        ("blocked", "state=blocked:kind=permission", ""),
        ("done", "state=done", "printf '\\033]133;A\\007'; "),
    ] {
        app.mux_store
            .dispatch(Op::CreateScreen {
                name: None,
                screen_id: Some(format!("screen-{pane}").as_str().into()),
                new_pane_id: Some(pane.into()),
                shell_profile_id: None,
            })
            .expect("screen");
        let sid = app
            .mux_store
            .get_screen(&ScreenId::from(format!("screen-{pane}").as_str()))
            .expect("screen")
            .panes[&PaneId::from(pane)]
            .session_id
            .clone()
            .expect("session");
        // Job control puts the program in a process group of its own, the
        // terminal's foreground, as an interactive shell does.
        let script = format!(
            "set -m; sh -c 'printf \"\\033]7501;{report}\\007\"; sleep 1.5; kill -9 $$'; \
             {prompt}read line"
        );
        let session = backend
            .create(command_opts(sid.as_str(), &script))
            .await
            .expect("PTY");
        sessions.push((sid, session));
    }
    for (_, session) in &sessions {
        assert!(
            wait_until(WAIT, || session.program_status().record.is_some()
                && session.title().busy())
            .await,
            "the program reported and runs in the foreground"
        );
    }
    let mut observer = crate::service::pane_state::Observer::default();
    observer
        .refresh(&app.service, std::time::Instant::now())
        .await;
    for (sid, _) in &sessions {
        let screen = app
            .mux_store
            .get_workspace_state()
            .screens
            .into_values()
            .find(|screen| screen.sessions.contains_key(sid))
            .expect("screen");
        assert!(screen.sessions[sid].busy, "the observer saw it busy");
    }
    for (_, session) in &sessions {
        assert!(wait_until(WAIT, || !session.title().busy()).await, "killed");
    }
    let state = |index: usize| {
        let session: &Arc<dyn splitty_core::pty::SessionHandle> = &sessions[index].1;
        session.program_status().record.map(|record| record.state)
    };
    assert_eq!(
        state(0),
        Some(StatusState::Blocked),
        "until the observer sees it"
    );
    observer
        .refresh(&app.service, std::time::Instant::now())
        .await;
    assert_eq!(state(0), None, "the block ended with the program");
    assert_eq!(state(1), Some(StatusState::Done), "done survives");
    for (sid, _) in &sessions {
        backend.close(sid.as_str()).expect("cleanup");
    }
}

/// control-api, Workspace and Screen Queries (Program status included), on
/// both channels: the session whose program reported `working` carries its
/// root record, a session without one carries none.
#[tokio::test]
async fn the_mux_state_replies_carry_the_root_program_status() {
    if !pty_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temporary directory");
    let host = ScriptedHost::new(temp.path());
    let app = state(ADDR, temp.path());
    let backend = app.client_state.dispatcher.backend();
    let mut sessions = Vec::new();
    for (screen, script) in [
        (
            "working",
            r"printf '\033]7501;state=working:app=claude-code\007'; read line",
        ),
        ("quiet", "read line"),
    ] {
        app.mux_store
            .dispatch(Op::CreateScreen {
                name: None,
                screen_id: Some(screen.into()),
                new_pane_id: Some(screen.into()),
                shell_profile_id: None,
            })
            .expect("screen");
        let sid = app
            .mux_store
            .session_id_for_pane(&PaneId::from(screen))
            .expect("session");
        let session = backend
            .create(command_opts(sid.as_str(), script))
            .await
            .expect("PTY");
        sessions.push((sid, session));
    }
    assert!(
        wait_until(WAIT, || sessions[0].1.program_status().record.is_some()).await,
        "the program reported"
    );
    let channels = [
        ("HTTP", router(&app, hub(&host, temp.path()))),
        (
            "control socket",
            crate::control::build_control_router(app.service.clone()),
        ),
    ];
    for (channel, router) in channels {
        let (code, workspace) = exchange(&router, api("GET", "/api/mux/state", None)).await;
        assert_eq!(code, StatusCode::OK, "{channel}: {workspace}");
        for (screen, (sid, _)) in ["working", "quiet"].into_iter().zip(&sessions) {
            let path = format!("/api/mux/screen/{screen}");
            let (code, reply) = exchange(&router, api("GET", &path, None)).await;
            assert_eq!(code, StatusCode::OK, "{channel}: {reply}");
            for record in [
                &workspace["screens"][screen]["sessions"][sid.as_str()],
                &reply["sessions"][sid.as_str()],
            ] {
                assert!(record.is_object(), "{channel}: {record}");
                let session = backend.get(sid.as_str()).expect("session");
                assert_eq!(record["processId"], json!(session.shell_pid()));
                assert!(record["processId"].is_u64(), "{channel}: {record}");
                let status = record.get("programStatus");
                if screen == "working" {
                    let status = status.expect("programStatus");
                    assert_eq!(status["state"], "working", "{channel}");
                    assert_eq!(status["app"], "claude-code", "{channel}");
                    assert!(status["updatedAt"].is_u64(), "{channel}: {status}");
                } else {
                    assert!(status.is_none(), "{channel}: {record}");
                }
            }
        }
    }
    for (sid, _) in &sessions {
        backend.close(sid.as_str()).expect("cleanup");
    }
}

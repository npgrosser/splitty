use super::*;
use crate::jobs::Actor;
use splitty_core::ids::{AgentId, JobId};
use splitty_core::pty::testing::{pty_available, wait_until};

fn job_state(dir: &Path) -> TestState {
    let mut state = state(ADDR, dir);
    let old = &state.client_state;
    let events = splitty_core::protocol::notify::NotificationBus::default();
    let ws = crate::client_session::ClientState::new(
        state.mux_store.clone(),
        old.dispatcher.clone(),
        state.shell_profiles.clone(),
        old.effect_runner.clone(),
        splitty_core::mux::effect_runner::EnvContext {
            control_socket: dir.join("run/owner.sock").to_string_lossy().into_owned(),
        },
        events,
    );
    Arc::make_mut(&mut state.service).client_state = Arc::new(ws);
    *state.shell_profiles.write().expect("profiles") =
        splitty_core::shell_profiles::state_from_settings(&Default::default());
    state
}
fn launch(dir: &Path, script: &str) -> serde_json::Value {
    json!({"requestId":JobId::new(),"argv":["/bin/sh","-c",script],"cwd":dir,"placement":{"kind":"screen"},"background":true})
}
async fn call(
    router: &axum::Router,
    method: &str,
    path: &str,
    body: Option<&serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    exchange(router, api(method, path, body)).await
}

#[tokio::test]
async fn managed_jobs_routes_enforce_transport_scope_and_payload_bounds() {
    if !pty_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("fixture");
    let state = job_state(dir.path());
    let owner = super::super::build_control_router(state.service.clone());
    let (status, grant) = call(
        &owner,
        "POST",
        "/api/agents",
        Some(&json!({"name":"agent"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{grant}");
    let id = AgentId::from(grant["agentId"].as_str().expect("grant"));
    let scoped: axum::Router = super::super::jobs::routes(
        Arc::downgrade(&state.client_state.jobs),
        Actor::Agent(id.clone()),
    );
    for path in [
        "/api/mux/state",
        "/api/session/session/send",
        "/api/bootstrap",
        "/api/ws-ticket",
        "/api/agents",
        "/ws",
    ] {
        let method =
            if path.contains("send") || path.contains("bootstrap") || path.contains("ticket") {
                "POST"
            } else {
                "GET"
            };
        assert_eq!(
            call(&scoped, method, path, Some(&json!({}))).await.0,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    let mut bad = launch(dir.path(), "exit 0");
    bad["owner"] = json!("forged");
    assert_eq!(
        call(&scoped, "POST", "/api/jobs", Some(&bad)).await.0,
        StatusCode::BAD_REQUEST
    );
    bad = launch(dir.path(), "exit 0");
    bad["startedFrom"] = json!({"agent":"claude:forged"});
    assert_eq!(
        call(&scoped, "POST", "/api/jobs", Some(&bad)).await.0,
        StatusCode::BAD_REQUEST
    );
    for starter in [
        json!({}),
        json!({"agent":"claude"}),
        json!({"paneId":"p1","owner":"me"}),
    ] {
        bad["startedFrom"] = starter;
        assert_eq!(
            call(&owner, "POST", "/api/jobs", Some(&bad)).await.0,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    assert!(state.mux_store.jobs().is_empty());
    bad = launch(dir.path(), "exit 0");
    bad["argv"] = json!(["nul\0program"]);
    assert_eq!(
        call(&scoped, "POST", "/api/jobs", Some(&bad)).await.0,
        StatusCode::BAD_REQUEST
    );
    bad = launch(dir.path(), "exit 0");
    bad["cwd"] = json!(dir.path().join("missing"));
    assert_eq!(
        call(&scoped, "POST", "/api/jobs", Some(&bad)).await.0,
        StatusCode::BAD_REQUEST
    );
    bad = launch(dir.path(), "exit 0");
    bad["name"] = json!("x".repeat(201));
    assert_eq!(
        call(&scoped, "POST", "/api/jobs", Some(&bad)).await.0,
        StatusCode::BAD_REQUEST
    );
    let (status, job) = call(
        &scoped,
        "POST",
        "/api/jobs",
        Some(&launch(
            dir.path(),
            "printf READY; read line; printf DONE; exit 23",
        )),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{job}");
    let job_id = job["jobId"].as_str().expect("job");
    let base = format!("/api/jobs/{job_id}");
    assert_eq!(
        call(
            &scoped,
            "POST",
            &format!("{base}/input"),
            Some(&json!({"data":"x".repeat(16385)}))
        )
        .await
        .0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    for query in [
        "limit=0",
        "limit=999999",
        "cursor=wrong",
        "waitMs=30001",
        "format=raw&tail=1",
        "tail=10001",
    ] {
        assert_eq!(
            call(&scoped, "GET", &format!("{base}/logs?{query}"), None)
                .await
                .0,
            StatusCode::BAD_REQUEST,
            "{query}"
        );
    }
    for query in ["waitMs=30001", "waitMs=soon", "since=wrong", "limit=1"] {
        assert_eq!(
            call(&scoped, "GET", &format!("{base}/wait?{query}"), None)
                .await
                .0,
            StatusCode::BAD_REQUEST,
            "{query}"
        );
    }
    let (status, waited) = call(&scoped, "GET", &format!("{base}/wait"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(waited["outcome"], json!(null));
    let since = waited["cursor"].as_str().expect("cursor").to_owned();
    let (status, _) = call(
        &scoped,
        "POST",
        &format!("{base}/input"),
        Some(&json!({"data":"finish\n"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let path = format!("{base}/wait?since={since}&waitMs=30000");
    let (_, ended) = call(&scoped, "GET", &path, None).await;
    assert_eq!(ended["outcome"], "ended");
    assert_eq!(ended["exitCode"], 23);
    let key = JobId::from(job_id);
    assert!(
        wait_until(WAIT, || state.mux_store.job(&key).is_some_and(
            |j| j.state == splitty_core::mux::jobs::JobState::Exited
        ))
        .await
    );
    assert_eq!(call(&scoped, "GET", &base, None).await.1["exitCode"], 23);
    assert_eq!(
        call(
            &scoped,
            "POST",
            &format!("{base}/input"),
            Some(&json!({"data":"again"}))
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let logs = call(&scoped, "GET", &format!("{base}/logs"), None).await.1;
    assert!(logs["data"].as_str().expect("text").contains("DONE"));
    let list = call(&scoped, "GET", "/api/jobs", None).await.1;
    assert_eq!(list["jobs"].as_array().expect("list").len(), 1);
    assert_eq!(
        list["capabilities"],
        json!(["managed-jobs-v1", "job-wait-v1"])
    );
    let raw = call(&scoped, "GET", &format!("{base}/logs?format=raw"), None)
        .await
        .1;
    assert_eq!(raw["encoding"], "base64");
    state.client_state.jobs.shutdown().await;
    assert!(!Path::new(grant["socket"].as_str().expect("socket")).exists());
}

#[tokio::test]
async fn managed_job_spawn_events_and_mux_queries_use_actual_ids_and_outcomes() {
    if !pty_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("fixture");
    let state = job_state(dir.path());
    let app = super::super::build_control_router(state.service.clone());
    let (_, ordinary) = call(
        &app,
        "POST",
        "/api/mux/op",
        Some(&json!({"screenId":"","op":{"type":"create_screen","name":"user"}})),
    )
    .await;
    assert_eq!(ordinary["revision"], 1);
    assert!(ordinary["screenId"].as_str().is_some_and(|s| !s.is_empty()));
    let (event_sender, mut events) = crate::client_session::sender::ClientSender::channel();
    let _subscription = state
        .client_state
        .notify_tx
        .subscribe(Arc::new(event_sender));
    let request = launch(dir.path(), "printf END; exit 7");
    let (status, job) = call(&app, "POST", "/api/jobs", Some(&request)).await;
    assert_eq!(status, StatusCode::CREATED);
    let mut wire = Vec::new();
    while let Ok(event) = events.try_recv() {
        let crate::client_session::Message::Text(text) = &event.value else {
            panic!("text event");
        };
        wire.push(serde_json::from_str::<serde_json::Value>(text).expect("event"));
    }
    assert_eq!(wire[0]["type"], "mux.pane_spawned");
    assert_eq!(wire[1]["type"], "mux.nudge");
    assert_eq!(wire[1]["screenId"], job["screenId"]);
    let mut op = request.clone();
    op["type"] = json!("create_job");
    let (status, replay) = call(
        &app,
        "POST",
        "/api/mux/op",
        Some(&json!({"screenId":"","op":op})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay["jobId"], job["jobId"]);
    let mut failed = launch(dir.path(), "");
    failed["argv"] = json!(["/no/such/program-for-splitty-test"]);
    let (status, failure) = call(&app, "POST", "/api/jobs", Some(&failed)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(failure["code"], "spawn_failed");
    let snapshot = call(
        &app,
        "GET",
        &format!(
            "/api/mux/screen/{}",
            failure["screenId"].as_str().expect("screen")
        ),
        None,
    )
    .await
    .1;
    assert_eq!(
        snapshot["jobs"][failure["jobId"].as_str().expect("job")]["state"],
        "failed"
    );
    state.client_state.jobs.shutdown().await;
    state.client_state.dispatcher.backend().close_all();
}

/// managed-jobs, What A Job Record Tells About Its Program (An agent at work,
/// After the exit), Where A Job Was Started From (An agent starts another one,
/// Retry from elsewhere); mux-protocol, Pane State From Session Snapshots (The
/// program of a job sets a title).
#[tokio::test]
async fn a_job_tells_about_its_program_and_where_it_was_started_from() {
    if !pty_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("fixture");
    let state = job_state(dir.path());
    let app = super::super::build_control_router(state.service.clone());
    // A program that is no shell by its name, as agents are none.
    let program = dir.path().join("agent");
    let copied = std::process::Command::new("cp")
        .arg("/bin/sh")
        .arg(&program)
        .status();
    assert!(copied.expect("cp").success());
    let script = r"printf '\033]2;Fix the export\007\033]7501;state=working\007'; read line; printf '\033]7501;state=done\007'";
    let mut request = launch(dir.path(), script);
    request["argv"][0] = json!(program);
    request["startedFrom"] = json!({"paneId":"p1","agent":"claude:one"});
    let (status, job) = call(&app, "POST", "/api/jobs", Some(&request)).await;
    assert_eq!(status, StatusCode::CREATED, "{job}");
    assert_eq!(job["startedFrom"], request["startedFrom"]);
    let path = format!("/api/jobs/{}", job["jobId"].as_str().expect("id"));
    let inspect = async || call(&app, "GET", &path, None).await.1;
    let backend = state.client_state.dispatcher.backend();
    let session = backend.get(job["sessionId"].as_str().expect("session"));
    let session = session.expect("session");
    assert!(wait_until(WAIT, || session.program_status().record.is_some()).await);
    let working = inspect().await;
    assert_eq!(working["programStatus"]["state"], "working");
    assert_eq!(working["title"], "Fix the export");
    assert_eq!(working["processId"], json!(session.shell_pid()));
    assert!(working["processId"].is_u64());
    crate::service::pane_state::Observer::default()
        .refresh(&state.service, std::time::Instant::now())
        .await;
    let screen = format!("/api/mux/screen/{}", job["screenId"].as_str().expect("id"));
    let (_, screen) = call(&app, "GET", &screen, None).await;
    let entry = &screen["sessions"][job["sessionId"].as_str().expect("session")];
    assert_eq!(entry["displayTitle"], "Fix the export");
    assert_ne!(entry["busy"], json!(true));
    assert_eq!(entry["processId"], working["processId"]);

    // The same attempt from somewhere else, also over a connection that names
    // no starter.
    request["startedFrom"] = json!({"paneId":"p2"});
    for other in [request.clone(), {
        let mut plain = request.clone();
        plain.as_object_mut().expect("launch").remove("startedFrom");
        plain
    }] {
        let (status, replay) = call(&app, "POST", "/api/jobs", Some(&other)).await;
        assert_eq!(status, StatusCode::OK, "{replay}");
        assert_eq!(replay["jobId"], job["jobId"]);
        assert_eq!(replay["startedFrom"], job["startedFrom"]);
    }

    let input = json!({"data":"\n"});
    call(&app, "POST", &format!("{path}/input"), Some(&input)).await;
    let (_, ended) = call(&app, "GET", &format!("{path}/wait?waitMs=30000"), None).await;
    assert_eq!(ended["outcome"], "ended");
    let ended = inspect().await;
    assert_eq!(ended["processId"], json!(null));
    assert_eq!(ended["programStatus"]["state"], "done");
    assert_eq!(ended["title"], "Fix the export");

    // Without a starter the record says so.
    let (_, plain) = call(
        &app,
        "POST",
        "/api/jobs",
        Some(&launch(dir.path(), "exit 0")),
    )
    .await;
    assert_eq!(plain["startedFrom"], json!(null));
    state.client_state.jobs.shutdown().await;
    backend.close_all();
}

/// mux-protocol, Folder Of A Terminal (The program of a job changes the folder,
/// The worktree is deleted), workspace-model, Split Session Inheritance (Split
/// beside a job without a shell) and terminal-sessions, Working Directory
/// (Deleted worktree).
#[tokio::test]
async fn a_split_beside_a_job_starts_where_its_shell_is_or_where_it_was_launched() {
    if !pty_available() {
        return;
    }
    // The shell goes to the worktree itself, or becomes a program there.
    beside_a_job("read line", ["trees/fix", "trees"]).await;
    beside_a_job("exec cat", ["", ""]).await;
}

/// Splits beside a job that goes to `trees/fix` and runs `then` start in the
/// folders of `beside`: while that folder is there, and after it is deleted.
async fn beside_a_job(then: &str, beside: [&str; 2]) {
    let dir = tempfile::tempdir().expect("fixture");
    let root = dir.path().canonicalize().expect("path");
    let tree = root.join("trees/fix");
    std::fs::create_dir_all(&tree).expect("folder");
    let state = job_state(&root);
    let app = super::super::build_control_router(state.service.clone());
    let script = format!("read line; cd trees/fix; {then}");
    let (_, job) = call(&app, "POST", "/api/jobs", Some(&launch(&root, &script))).await;
    let id = |name: &str| job[name].as_str().expect("id").to_owned();
    let backend = state.client_state.dispatcher.backend();
    let session = backend.get(&id("sessionId")).expect("session");
    let (sender, mut events) = crate::client_session::sender::ClientSender::channel();
    let bus = &state.client_state.notify_tx;
    let _subscription = bus.subscribe(Arc::new(sender));
    let mut nudged = || {
        let mut count = 0;
        while let Ok(event) = events.try_recv() {
            let crate::client_session::Message::Text(text) = &event.value else {
                panic!("text event");
            };
            let event: serde_json::Value = serde_json::from_str(text).expect("event");
            count += usize::from(event["reason"] == "session_metadata");
        }
        count
    };
    let mut observer = crate::service::pane_state::Observer::default();
    let mut look = async || {
        let now = std::time::Instant::now();
        observer.refresh(&state.service, now).await;
        let screen = state.mux_store.get_screen(&id("screenId").into());
        let screen = screen.expect("screen");
        let pane = &screen.panes[&id("paneId").into()];
        let folder = pane.cwd.clone().expect("folder");
        let entry = &screen.sessions[&id("sessionId").into()];
        assert_eq!(entry.cwd.as_deref(), Some(folder.as_str()));
        std::path::PathBuf::from(folder)
    };
    let split_starts_in = async |folder: &std::path::Path| {
        let op = json!({"type":"split_pane","paneId":job["paneId"],"axis":"horizontal"});
        let body = json!({"screenId":job["screenId"],"op":op});
        let (status, answer) = call(&app, "POST", "/api/mux/op", Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let created = answer["created"][0]["sessionId"].as_str();
        let session = backend.get(created.expect("session")).expect("session");
        // A shell that finds out its own path can walk up from there and back.
        let there = || std::path::Path::new(&session.title().cwd) == folder;
        wait_until(WAIT, there).await
    };
    assert_eq!(look().await, root);
    assert_eq!(nudged(), 0, "nothing has moved");

    let input = json!({"data":"\n"});
    let path = format!("/api/jobs/{}", id("jobId"));
    call(&app, "POST", &format!("{path}/input"), Some(&input)).await;
    let running = then.rsplit(' ').next().expect("program");
    let there = || {
        let title = session.title();
        std::path::Path::new(&title.cwd) == tree && (title.is_shell() || title.proc == running)
    };
    assert!(wait_until(WAIT, there).await);
    assert_eq!(look().await, tree);
    assert_eq!(look().await, tree);
    assert_eq!(nudged(), 1, "the windows hear of it once");
    let (_, record) = call(&app, "GET", &path, None).await;
    assert_eq!(record["cwd"], json!(root), "the launch stays what it was");
    let [present, deleted] = beside.map(|folder| match folder {
        "" => root.clone(),
        folder => root.join(folder),
    });
    assert!(split_starts_in(&present).await);

    std::fs::remove_dir(&tree).expect("remove");
    assert_eq!(look().await, tree, "its path stays");
    assert!(split_starts_in(&deleted).await);
    state.client_state.jobs.shutdown().await;
    backend.close_all();
}

#[tokio::test]
async fn managed_grant_socket_is_private_resumable_and_never_promotes_to_owner() {
    if !pty_available() {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("fixture");
    let state = job_state(dir.path());
    let grant =
        crate::control::spawn_grant(&state.client_state.jobs, "agent".into(), None).expect("grant");
    let path = grant["socket"].as_str().expect("socket");
    assert_eq!(
        std::fs::metadata(path)
            .expect("socket mode")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(Path::new(path).parent().expect("parent"))
            .expect("dir mode")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let server = crate::cli::ServerInfo {
        socket: path.into(),
        source: "agent",
    };
    assert_eq!(
        crate::cli::request(
            &server,
            "POST",
            "/api/editor/open",
            Some(json!({"sessionId":"s","path":"/tmp"}))
        )
        .await
        .expect("editor route denied")
        .0,
        404
    );
    // access-control, File offer on the owner socket: not on a grant socket.
    assert_eq!(
        crate::cli::request(
            &server,
            "POST",
            "/api/file/offer",
            Some(json!({"sessionId":"s","path":"/tmp/x"}))
        )
        .await
        .expect("file offer route denied")
        .0,
        404
    );
    // access-control, Viewer Documents Stay With Their Connection (Grant
    // socket): no viewer through a grant, though the pane exists.
    state
        .mux_store
        .dispatch(splitty_core::mux::Op::CreateScreen {
            name: None,
            screen_id: Some("s1".into()),
            new_pane_id: Some("p1".into()),
            shell_profile_id: None,
        })
        .expect("screen");
    assert_eq!(
        crate::cli::request(
            &server,
            "POST",
            "/api/mux/op",
            Some(json!({"screenId":"s1","op":{"type":"open_viewer","paneId":"p1","source":{"kind":"file","path":"/tmp/x"}}}))
        )
        .await
        .expect("mux route denied")
        .0,
        404
    );
    assert_eq!(
        state
            .mux_store
            .get_screen(&"s1".into())
            .expect("screen")
            .panes
            .len(),
        1,
        "no viewer pane"
    );
    // access-control, Comments on the owner socket: neither the comments, a
    // reply nor a wait for a review through a grant.
    for (method, path, body) in [
        ("GET", "/api/viewer/comments?screenId=s1&paneId=p1", None),
        (
            "POST",
            "/api/viewer/comments/reply",
            Some(json!({"screenId":"s1","paneId":"p1","document":"/tmp/x","number":1,"body":"x"})),
        ),
        (
            "POST",
            "/api/viewer/review/wait",
            Some(json!({"screenId":"s1","paneId":"p1","viewerPaneId":"v1"})),
        ),
    ] {
        assert_eq!(
            crate::cli::request(&server, method, path, body)
                .await
                .expect("viewer route denied")
                .0,
            404,
            "{method} {path}"
        );
    }
    let (status, list) = crate::cli::request(&server, "GET", "/api/jobs", None)
        .await
        .expect("first client");
    assert_eq!(status, 200);
    assert_eq!(list["jobs"], json!([]));
    assert_eq!(
        crate::cli::request(&server, "GET", "/api/jobs", None)
            .await
            .expect("fresh client")
            .0,
        200
    );
    assert_eq!(
        crate::cli::request(&server, "GET", "/api/mux/state", None)
            .await
            .expect("route denied")
            .0,
        404
    );
    state
        .client_state
        .jobs
        .revoke(&AgentId::from(grant["agentId"].as_str().expect("id")))
        .await
        .expect("revoke");
    assert!(!Path::new(path).exists());
    assert!(crate::cli::request(&server, "GET", "/api/jobs", None)
        .await
        .is_err());
    state.client_state.jobs.shutdown().await;
}

#[tokio::test]
async fn invalid_launches_and_rejected_closes_have_no_effects() {
    if !pty_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("fixture");
    let state = job_state(dir.path());
    let app = super::super::build_control_router(state.service.clone());
    let base = launch(dir.path(), "read line");
    for (field, value) in [
        ("argv", json!([])),
        ("argv", json!([""])),
        ("argv", json!(vec!["arg"; 257])),
        ("argv", json!(["x".repeat(65537)])),
        ("cwd", json!(format!("/{}", "x".repeat(4096)))),
        ("newPaneId", json!("nul\0id")),
        ("background", json!(false)),
        ("placement", json!({"kind":"screen","direction":"left"})),
        ("placement", json!({"kind":"tab","screenId":"s"})),
    ] {
        let mut bad = base.clone();
        bad[field] = value;
        let (status, error) = call(&app, "POST", "/api/jobs", Some(&bad)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}: {error}");
        assert_eq!(error["code"], "invalid_request");
    }
    let malformed = Request::post("/api/jobs")
        .header("content-type", "application/json")
        .body(Body::from("{not json"))
        .expect("request");
    assert_eq!(exchange(&app, malformed).await.0, StatusCode::BAD_REQUEST);
    let oversized = Request::post("/api/jobs")
        .header("content-type", "application/json")
        .body(Body::from(" ".repeat(128 * 1024 + 1)))
        .expect("request");
    let (status, error) = exchange(&app, oversized).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(error["code"], "invalid_request");
    assert!(state.mux_store.jobs().is_empty());
    assert!(state
        .client_state
        .dispatcher
        .backend()
        .sessions()
        .is_empty());
    let (_, job) = call(&app, "POST", "/api/jobs", Some(&base)).await;
    let id = JobId::from(job["jobId"].as_str().expect("job"));
    let before = serde_json::to_value(state.mux_store.get_workspace_state()).expect("state");
    let (event_sender, mut events) = crate::client_session::sender::ClientSender::channel();
    let _subscription = state
        .client_state
        .notify_tx
        .subscribe(Arc::new(event_sender));
    let (status, _) = call(
        &app,
        "POST",
        "/api/mux/op",
        Some(&json!({"screenId":"wrong-screen","op":{"type":"close_pane","paneId":job["paneId"]}})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::to_value(state.mux_store.get_workspace_state()).expect("state"),
        before
    );
    assert!(events.try_recv().is_err());
    assert_eq!(
        state.mux_store.job(&id).expect("job").state,
        splitty_core::mux::jobs::JobState::Running
    );
    call(
        &app,
        "POST",
        "/api/mux/op",
        Some(
            &json!({"screenId":job["screenId"],"op":{"type":"close_pane","paneId":job["paneId"]}}),
        ),
    )
    .await;
    assert_eq!(
        state.mux_store.job(&id).expect("job").state,
        splitty_core::mux::jobs::JobState::Exited
    );
    state.client_state.jobs.shutdown().await;
}

#[tokio::test]
async fn log_handlers_page_independently_report_loss_and_keep_draining_output() {
    if !pty_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("fixture");
    let state = job_state(dir.path());
    let app = super::super::build_control_router(state.service.clone());
    let (_,job)=call(&app,"POST","/api/jobs",Some(&launch(dir.path(),"stty -echo; printf READY; read line; head -c 1100000 /dev/zero | tr '\\000' x; printf '\\nTAIL\\n'; read line"))).await;
    let id = job["jobId"].as_str().expect("id");
    let url = format!("/api/jobs/{id}/logs");
    let (_, first) = call(&app, "GET", &format!("{url}?waitMs=5000"), None).await;
    assert_eq!(first["data"], "READY");
    let old = first["nextCursor"].as_str().expect("cursor");
    call(
        &app,
        "POST",
        &format!("/api/jobs/{id}/input"),
        Some(&json!({"data":"go\n"})),
    )
    .await;
    let session = state
        .client_state
        .dispatcher
        .backend()
        .get(job["sessionId"].as_str().expect("session"))
        .expect("live");
    assert!(wait_until(WAIT, || session.scrollback().ends_with(b"TAIL\r\n")).await);
    let (_, a) = call(&app, "GET", &format!("{url}?cursor={old}&limit=64"), None).await;
    let (_, b) = call(&app, "GET", &format!("{url}?cursor={old}&limit=64"), None).await;
    assert_eq!(a, b);
    assert_eq!(a["data"].as_str().expect("data").len(), 64);
    assert_eq!(a["hasMore"], true);
    assert!(a["lostBytes"].as_u64().expect("loss") > 0);
    let (_, next) = call(
        &app,
        "GET",
        &format!(
            "{url}?cursor={}&limit=64",
            a["nextCursor"].as_str().expect("next")
        ),
        None,
    )
    .await;
    assert_eq!(next["lostBytes"], 0);
    assert_ne!(next["nextCursor"], a["nextCursor"]);
    let (_, tail) = call(&app, "GET", &format!("{url}?tail=1"), None).await;
    assert_eq!(tail["data"], "TAIL\n");
    assert_eq!(
        call(&app, "GET", &format!("{url}?format=raw&cursor={old}"), None)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (_, raw) = call(&app, "GET", &format!("{url}?format=raw&limit=64"), None).await;
    use base64::Engine;
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(raw["data"].as_str().expect("base64"))
            .expect("decode"),
        vec![b'x'; 64]
    );
    let cursor = tail["nextCursor"].as_str().expect("end");
    let started = tokio::time::Instant::now();
    let (_, empty) = call(
        &app,
        "GET",
        &format!("{url}?cursor={cursor}&waitMs=10"),
        None,
    )
    .await;
    assert_eq!(empty["data"], "");
    assert!(!empty["outputComplete"].as_bool().expect("completion"));
    assert!(started.elapsed() >= Duration::from_millis(10));
    state.client_state.jobs.shutdown().await;
}

#[tokio::test]
async fn grants_filter_every_route_and_anchors_never_grant_terminal_access() {
    if !pty_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("fixture");
    let state = job_state(dir.path());
    let app = super::super::build_control_router(state.service.clone());
    let (_, anchor) = call(
        &app,
        "POST",
        "/api/jobs",
        Some(&launch(dir.path(), "printf PRIVATE_ANCHOR; read line")),
    )
    .await;
    let grant = crate::control::spawn_grant(
        &state.client_state.jobs,
        "same-label".into(),
        Some(crate::jobs::Anchor {
            screen_id: anchor["screenId"].as_str().expect("screen").into(),
            pane_id: anchor["paneId"].as_str().expect("pane").into(),
        }),
    )
    .expect("grant");
    let other = crate::control::spawn_grant(&state.client_state.jobs, "same-label".into(), None)
        .expect("other grant");
    let actor = Actor::Agent(grant["agentId"].as_str().expect("grant").into());
    let scoped: axum::Router =
        super::super::jobs::routes(Arc::downgrade(&state.client_state.jobs), actor);
    let second: axum::Router = super::super::jobs::routes(
        Arc::downgrade(&state.client_state.jobs),
        Actor::Agent(other["agentId"].as_str().expect("grant").into()),
    );
    for router in [&scoped, &second] {
        for (method, suffix) in [
            ("GET", ""),
            ("GET", "/logs"),
            ("GET", "/wait"),
            ("POST", "/input"),
            ("POST", "/stop"),
            ("POST", "/forget"),
        ] {
            let (status, error) = call(
                router,
                method,
                &format!(
                    "/api/jobs/{}{suffix}",
                    anchor["jobId"].as_str().expect("anchor")
                ),
                Some(&json!({"data":"forbidden"})),
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert!(error.get("jobId").is_none());
        }
        assert_eq!(
            call(router, "GET", "/api/jobs", None).await.1["jobs"],
            json!([])
        );
    }
    let mut request = launch(dir.path(), "printf PUBLIC_JOB; read line");
    request["placement"] = json!({"kind":"tab"});
    let (status, job) = call(&scoped, "POST", "/api/jobs", Some(&request)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(job["screenId"], anchor["screenId"]);
    assert_eq!(
        call(&scoped, "GET", "/api/jobs", None).await.1["jobs"]
            .as_array()
            .expect("list")
            .len(),
        1
    );
    let id = job["jobId"].as_str().expect("id");
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/api/jobs/{id}/owner"),
            Some(&json!({"agentId":other["agentId"]}))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        call(&scoped, "POST", "/api/jobs", Some(&request)).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&second, "GET", &format!("/api/jobs/{id}"), None)
            .await
            .1["sessionId"],
        job["sessionId"]
    );
    call(&app,"POST","/api/mux/op",Some(&json!({"screenId":anchor["screenId"],"op":{"type":"close_pane","paneId":anchor["paneId"]}}))).await;
    request["requestId"] = json!(JobId::new());
    assert_eq!(
        call(&scoped, "POST", "/api/jobs", Some(&request)).await.0,
        StatusCode::NOT_FOUND
    );
    request["placement"] = json!({"kind":"screen"});
    assert_eq!(
        call(&scoped, "POST", "/api/jobs", Some(&request)).await.0,
        StatusCode::CREATED
    );

    // managed-jobs, Where A Job Was Started From (A job given to a grant).
    let mut request = launch(dir.path(), "read line");
    request["startedFrom"] = json!({"paneId":"p1","agent":"claude:one"});
    let (_, given) = call(&app, "POST", "/api/jobs", Some(&request)).await;
    let id = given["jobId"].as_str().expect("id");
    let path = format!("/api/jobs/{id}");
    let (wait, stop) = (format!("{path}/wait?waitMs=0"), format!("{path}/stop"));
    let grant = json!({"agentId":other["agentId"]});
    let (status, _) = call(&app, "POST", &format!("{path}/owner"), Some(&grant)).await;
    assert_eq!(status, StatusCode::OK);
    for (method, path) in [
        ("GET", "/api/jobs"),
        ("GET", &path),
        ("GET", &wait),
        ("POST", &stop),
    ] {
        let (status, answer) = call(&second, method, path, Some(&json!({}))).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        let text = answer.to_string();
        assert!(text.contains(id), "{path}: {text}");
        assert!(!text.contains("claude:one"), "{path}: {text}");
    }
    let (_, seen) = call(&app, "GET", &path, None).await;
    assert_eq!(seen["startedFrom"], request["startedFrom"]);
    state.client_state.jobs.shutdown().await;
}

#[tokio::test]
async fn grant_bind_failures_rollback_and_shared_services_restart_empty() {
    let dir = tempfile::tempdir().expect("fixture");
    let too_long = dir.path().join("x".repeat(100));
    let state = job_state(&too_long);
    assert!(crate::control::spawn_grant(&state.client_state.jobs, "long".into(), None).is_err());
    assert_eq!(state.client_state.jobs.grants()["agents"], json!([]));
    let state = job_state(dir.path());
    assert!(crate::control::spawn_grant(
        &state.client_state.jobs,
        "bad".into(),
        Some(crate::jobs::Anchor {
            screen_id: "missing".into(),
            pane_id: "missing".into()
        })
    )
    .is_err());
    assert_eq!(
        std::fs::read_dir(dir.path().join("run"))
            .expect("runtime")
            .count(),
        0
    );
    let grant = crate::control::spawn_grant(&state.client_state.jobs, "lifetime".into(), None)
        .expect("grant");
    let old_path = grant["socket"].as_str().expect("path");
    state.client_state.jobs.shutdown().await;
    assert!(!Path::new(old_path).exists());
    drop(state);
    let replacement = job_state(dir.path());
    let new = crate::control::spawn_grant(&replacement.client_state.jobs, "lifetime".into(), None)
        .expect("new grant");
    assert_ne!(grant["agentId"], new["agentId"]);
    assert_ne!(grant["socket"], new["socket"]);
    assert!(replacement.mux_store.jobs().is_empty());
    assert!(tokio::net::UnixStream::connect(old_path).await.is_err());
    replacement.client_state.jobs.shutdown().await;
}

#[tokio::test]
async fn disconnected_router_reads_release_quota_without_stopping_the_job() {
    if !pty_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("fixture");
    let state = job_state(dir.path());
    let app = super::super::build_control_router(state.service.clone());
    let (_, job) = call(
        &app,
        "POST",
        "/api/jobs",
        Some(&launch(dir.path(), "read line")),
    )
    .await;
    let jobs = &state.client_state.jobs;
    for (route, waiting) in [
        ("logs", &(|| jobs.waiting_reads()) as &dyn Fn() -> usize),
        ("wait", &|| jobs.waits()),
    ] {
        let router = app.clone();
        let id = job["jobId"].as_str().expect("id").to_owned();
        let read = tokio::spawn(async move {
            let path = format!("/api/jobs/{id}/{route}?waitMs=30000");
            call(&router, "GET", &path, None).await
        });
        assert!(wait_until(WAIT, || waiting() == 1).await, "{route}");
        read.abort();
        let _ = read.await;
        assert_eq!(waiting(), 0, "{route}");
    }
    assert_eq!(
        state
            .mux_store
            .job(&job["jobId"].as_str().expect("id").into())
            .expect("job")
            .state,
        splitty_core::mux::jobs::JobState::Running
    );
    state.client_state.jobs.shutdown().await;
}

#[tokio::test]
async fn native_session_job_spawns_precede_the_next_resync_and_failures_name_allocated_ids() {
    run_native_session_job_spawns_precede_the_next_resync_and_failures_name_allocated_ids().await;
}

async fn run_native_session_job_spawns_precede_the_next_resync_and_failures_name_allocated_ids() {
    if !pty_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("fixture");
    let host = ScriptedHost::new(dir.path());
    let served = Served::start_with(hub(&host, dir.path()), |addr| {
        let mut state = job_state(dir.path());
        state.listen_addr = addr.into();
        state
    })
    .await;
    let mut socket = served.open_local().await;
    let welcome = json_of(next(&mut socket).await);
    assert!(welcome["capabilities"]
        .as_array()
        .expect("capabilities")
        .contains(&json!("managed-jobs-v1")));
    let owner = super::super::build_control_router(served.state.service.clone());
    assert_eq!(
        call(&owner, "GET", "/api/mux/status", None).await.1["capabilities"],
        json!(["managed-jobs-v1", "job-wait-v1"])
    );
    let mut request = launch(dir.path(), "read line");
    request["newScreenId"] = json!("ordered-job-screen");
    request["type"] = json!("create_job");
    socket
        .send(Message::Text(
            json!({"type":"mux.op","screenId":"","op":request}).to_string(),
        ))
        .await
        .expect("launch");
    socket
        .send(Message::Text(
            json!({"type":"mux.resync","screenId":"ordered-job-screen"}).to_string(),
        ))
        .await
        .expect("immediate resync");
    let mut kinds = Vec::new();
    loop {
        let message = next(&mut socket).await;
        if !matches!(message, Message::Text(_)) {
            continue;
        }
        let event = json_of(message);
        if event["type"]
            .as_str()
            .is_some_and(|s| s.starts_with("mux."))
        {
            kinds.push(event["type"].as_str().expect("type").to_owned());
        }
        if event["type"] == "mux.screen_snapshot" {
            break;
        }
    }
    assert_eq!(
        kinds,
        ["mux.pane_spawned", "mux.nudge", "mux.screen_snapshot"]
    );
    let mut failed = launch(dir.path(), "");
    failed["argv"] = json!(["/no/such/splitty-program"]);
    failed["type"] = json!("create_job");
    socket
        .send(Message::Text(
            json!({"type":"mux.op","screenId":"","op":failed}).to_string(),
        ))
        .await
        .expect("failed start");
    loop {
        let message = next(&mut socket).await;
        if !matches!(message, Message::Text(_)) {
            continue;
        }
        let event = json_of(message);
        assert_ne!(event["type"], "mux.pane_spawned");
        if event["type"] == "mux.op_failed" {
            assert!(event["screenId"].as_str().is_some_and(|s| !s.is_empty()));
            assert!(event["paneId"].as_str().is_some_and(|s| !s.is_empty()));
            break;
        }
    }
    let (status, ordinary) = call(
        &owner,
        "POST",
        "/api/mux/op",
        Some(&json!({"screenId":"ignored-envelope","op":{"type":"create_screen"}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ordinary["revision"], 1);
    let first = loop {
        let message = next(&mut socket).await;
        if matches!(message, Message::Text(_)) {
            break json_of(message);
        }
    };
    assert_eq!(first["type"], "mux.pane_spawned");
    let nudge = json_of(next(&mut socket).await);
    assert_eq!(nudge["screenId"], ordinary["screenId"]);
    assert_eq!(nudge["reason"], "cli_op");
    let (_,split)=call(&owner,"POST","/api/mux/op",Some(&json!({"screenId":ordinary["screenId"],"op":{"type":"split_pane","paneId":ordinary["created"][0]["paneId"],"axis":"horizontal"}}))).await;
    assert_eq!(split["revision"], 2);
    assert_eq!(split["created"].as_array().expect("mapping").len(), 1);
    assert_eq!(
        json_of(next(&mut socket).await)["paneId"],
        split["created"][0]["paneId"]
    );
    assert_eq!(json_of(next(&mut socket).await)["type"], "mux.nudge");
    call(&owner,"POST","/api/mux/op",Some(&json!({"screenId":ordinary["screenId"],"op":{"type":"rename_screen","name":"Renamed"}}))).await;
    assert_eq!(json_of(next(&mut socket).await)["type"], "mux.nudge");
    assert_eq!(
        served
            .state
            .mux_store
            .get_screen(&ordinary["screenId"].as_str().expect("screen").into())
            .expect("screen")
            .name
            .as_deref(),
        Some("Renamed")
    );
    let profile = {
        let mut profiles = served.state.shell_profiles.write().expect("profiles");
        let profile = profiles
            .profiles
            .iter_mut()
            .find(|p| p.enabled && p.available)
            .expect("default profile");
        profile.command = "/no/such/ordinary-test-shell".into();
        profile.id.clone()
    };
    let (status, failed) = call(
        &owner,
        "POST",
        "/api/mux/op",
        Some(&json!({"screenId":"","op":{"type":"create_screen","shellProfileId":profile}})),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(failed["code"], "spawn_failed");
    assert_eq!(json_of(next(&mut socket).await)["type"], "mux.nudge");
    served.state.client_state.jobs.shutdown().await;
    served.state.client_state.dispatcher.backend().close_all();
    let _ = socket.close().await;
}

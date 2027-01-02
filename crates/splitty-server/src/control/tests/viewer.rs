//! Viewer panes through the control API, a window's connection and
//! `splitty open` (`viewer-panes`, `control-api`, `cli`): `open_viewer`
//! answers the pane it showed the document in, the control API leaves the
//! text of a `text` document out, and a window reads a document over its own
//! connection. Screens are built in the store directly; no shell is started.
use super::*;
use base64::Engine as _;
use splitty_core::ids::{PaneId, ScreenId};
use splitty_core::mux::{Axis, LayoutNode, Op, ScreenOp, ViewerSource};

const PLAN: &str = "/home/me/app/PLAN.md";

/// Screen `s1` with the terminal pane `p1`.
fn with_screen(state: &TestState) {
    state
        .mux_store
        .dispatch(Op::CreateScreen {
            name: None,
            screen_id: Some(ScreenId::from("s1")),
            new_pane_id: Some(PaneId::from("p1")),
            shell_profile_id: None,
        })
        .expect("screen");
}

/// Open a viewer on `s1` as a window does, with the op's wire form.
fn open_viewer(state: &TestState, op: serde_json::Value) {
    let op: ScreenOp = serde_json::from_value(op).expect("wire op");
    state
        .mux_store
        .dispatch_screen(&ScreenId::from("s1"), op)
        .expect("viewer");
}

fn viewer_panes(state: &TestState) -> usize {
    state
        .mux_store
        .get_workspace_state()
        .screens
        .values()
        .flat_map(|screen| screen.panes.values())
        .filter(|pane| pane.viewer.is_some())
        .count()
}

/// control-api, Submitting Layout Operations (Open a viewer, Open the same
/// file again), over native framing and the owner control socket, with the
/// viewer's revision each opening showed.
#[tokio::test]
async fn open_viewer_answers_its_pane_and_shows_the_same_file_there_again() {
    let dir = tempfile::tempdir().expect("dir");
    async fn submit(
        state: &TestState,
        control: Option<&axum::Router>,
        op: &serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        match control {
            Some(app) => exchange(app, api("POST", "/api/mux/op", Some(op))).await,
            None => conformance::framed_mux_op(state, op.clone()).await,
        }
    }
    for channel in ["native", "control socket"] {
        let state = state(ADDR, dir.path());
        with_screen(&state);
        let control = (channel == "control socket")
            .then(|| crate::control::build_control_router(state.service.clone()));
        let op = json!({"screenId": "s1", "op": {"type": "open_viewer", "paneId": "p1", "source": {"kind": "file", "path": PLAN}}});

        let (code, first) = submit(&state, control.as_ref(), &op).await;
        assert_eq!(code, StatusCode::OK, "{channel}: {first}");
        assert_eq!(first["ok"], true, "{channel}: {first}");
        assert_eq!(first["screenId"], "s1");
        assert_eq!(first["created"], json!([]), "no session");
        assert_eq!(first["reused"], false);
        assert_eq!(first["viewerRevision"], 1, "{channel}: {first}");
        let pane = first["paneId"].as_str().expect("paneId").to_owned();
        let screen = state
            .mux_store
            .get_screen(&ScreenId::from("s1"))
            .expect("screen");
        assert_eq!(first["revision"], screen.revision);
        assert_eq!(screen.sessions.len(), 1, "{channel}");
        assert_eq!(
            screen.panes[&PaneId::from(pane.as_str())]
                .viewer
                .as_ref()
                .map(|viewer| viewer.source.clone()),
            Some(ViewerSource::file(PLAN))
        );

        let (code, again) = submit(&state, control.as_ref(), &op).await;
        assert_eq!(code, StatusCode::OK, "{channel}: {again}");
        assert_eq!(again["paneId"], pane.as_str());
        assert_eq!(again["reused"], true);
        assert_eq!(
            again["viewerRevision"], 2,
            "{channel}: the revision shown now"
        );
        assert_eq!(viewer_panes(&state), 1, "{channel}: no new pane");

        let relative = json!({"screenId": "s1", "op": {"type": "open_viewer", "paneId": "p1", "source": {"kind": "file", "path": "docs/plan.md"}}});
        let (code, body) = submit(&state, control.as_ref(), &relative).await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{channel}: {body}");
        assert_eq!(body["ok"], false);
        assert_eq!(viewer_panes(&state), 1);
    }
}

/// control-api, Workspace and Screen Queries (Viewer text omitted), and
/// access-control, Viewer Documents Stay With Their Connection (A process in
/// a pane reads the workspace): the record without the selected text, and a
/// page without what its address holds beyond its title.
#[tokio::test]
async fn the_control_api_leaves_out_the_text_a_viewer_shows() {
    let dir = tempfile::tempdir().expect("dir");
    let host = ScriptedHost::new(dir.path());
    let state = state(ADDR, dir.path());
    with_screen(&state);
    open_viewer(
        &state,
        json!({
            "type": "open_viewer", "paneId": "p1", "newPaneId": "v1", "cwd": "/home/me/app",
            "source": {"kind": "text", "title": "Selection from claude", "text": "the selected answer"},
        }),
    );
    open_viewer(
        &state,
        json!({
            "type": "open_viewer", "paneId": "p1", "newPaneId": "v2",
            "source": {"kind": "page", "address": "http://localhost:8888/lab?token=secret#login"},
        }),
    );
    let record = json!({
        "source": {"kind": "text", "title": "Selection from claude"},
        "originPaneId": "p1",
        "revision": 1,
    });
    let page = json!({
        "source": {"kind": "text", "title": "localhost:8888/lab", "page": true},
        "originPaneId": "p1",
        "revision": 1,
    });
    let channels = [
        ("HTTP", router(&state, hub(&host, dir.path()))),
        (
            "control socket",
            crate::control::build_control_router(state.service.clone()),
        ),
    ];
    for (channel, app) in channels {
        let (code, workspace) = exchange(&app, api("GET", "/api/mux/state", None)).await;
        assert_eq!(code, StatusCode::OK, "{channel}: {workspace}");
        assert_eq!(
            workspace["screens"]["s1"]["panes"]["v1"]["viewer"], record,
            "{channel}"
        );
        assert_eq!(
            workspace["screens"]["s1"]["panes"]["v2"]["viewer"], page,
            "{channel}"
        );
        assert!(!workspace.to_string().contains("the selected answer"));
        assert!(!workspace.to_string().contains("secret"));

        let (code, screen) = exchange(&app, api("GET", "/api/mux/screen/s1", None)).await;
        assert_eq!(code, StatusCode::OK, "{channel}: {screen}");
        assert_eq!(screen["panes"]["v1"]["viewer"], record, "{channel}");
        assert_eq!(screen["panes"]["v2"]["viewer"], page, "{channel}");
        assert!(!screen.to_string().contains("the selected answer"));
        assert!(!screen.to_string().contains("secret"));
    }
    assert_eq!(
        state.mux_store.viewer_source(&PaneId::from("v1")),
        Some(ViewerSource::Text {
            title: "Selection from claude".into(),
            text: "the selected answer".into(),
            format: None,
            diff: None,
            page: false,
        }),
        "the record keeps the text"
    );
}

async fn message_type(socket: &mut Socket, expected: &str) -> serde_json::Value {
    loop {
        if let Message::Text(text) = next(socket).await {
            let value: serde_json::Value = serde_json::from_str(&text).expect("JSON");
            if value["type"] == expected {
                return value;
            }
        }
    }
}

async fn read(socket: &mut Socket, read: serde_json::Value) -> serde_json::Value {
    socket
        .send(Message::Text(read.to_string()))
        .await
        .expect("send");
    loop {
        let answer = json_of(next(socket).await);
        if answer["type"]
            .as_str()
            .is_some_and(|kind| kind.starts_with("viewer.") || kind.starts_with("git."))
        {
            assert_eq!(answer["requestId"], read["requestId"], "{answer}");
            return answer;
        }
    }
}

/// viewer-panes, Reading A Document (A file in two chunks, Nothing changed)
/// and Viewer Capability, through independent native session connections.
#[tokio::test]
async fn a_window_reads_a_document_over_its_own_connection() {
    for connection in 0..2 {
        let dir = tempfile::tempdir().expect("dir");
        let host = ScriptedHost::new(dir.path());
        let served = Served::start(hub(&host, dir.path()), dir.path()).await;
        with_screen(&served.state);
        let path = dir.path().join("PLAN.md");
        let bytes: Vec<u8> = (0..1_500_000u32)
            .map(|i| u8::try_from(i % 251).expect("byte"))
            .collect();
        std::fs::write(&path, &bytes).expect("file");
        let path = path.to_str().expect("UTF-8 path");
        open_viewer(
            &served.state,
            json!({"type": "open_viewer", "paneId": "p1", "newPaneId": "v1", "source": {"kind": "file", "path": path}}),
        );
        open_viewer(
            &served.state,
            json!({"type": "open_viewer", "paneId": "p1", "newPaneId": "v2", "source": {"kind": "text", "title": "Selection", "text": "an answer"}}),
        );
        let mut socket = served.open_local().await;
        let welcome = message_type(&mut socket, "mux.welcome").await;
        for capability in ["viewer-v1", "branch-changes-v1"] {
            assert!(
                welcome["capabilities"]
                    .as_array()
                    .is_some_and(|all| all.contains(&json!(capability))),
                "{welcome}"
            );
        }

        let first = read(
            &mut socket,
            json!({"type": "viewer.read", "requestId": "r1", "paneId": "v1", "offset": 0}),
        )
        .await;
        assert_eq!(
            first["type"], "viewer.chunk",
            "connection {connection}: {first}"
        );
        assert_eq!(first["size"], bytes.len());
        assert_eq!(first["eof"], false);
        let decode = |chunk: &serde_json::Value| {
            base64::engine::general_purpose::STANDARD
                .decode(chunk["data"].as_str().expect("data"))
                .expect("base64")
        };
        let mut received = decode(&first);
        let second = read(
            &mut socket,
            json!({
                "type": "viewer.read", "requestId": "r2", "paneId": "v1",
                "offset": received.len(), "version": first["version"],
            }),
        )
        .await;
        assert_eq!(second["eof"], true, "{second}");
        received.extend(decode(&second));
        assert_eq!(received, bytes);

        let unchanged = read(
            &mut socket,
            json!({"type": "viewer.read", "requestId": "r3", "paneId": "v1", "offset": 0, "ifVersion": first["version"]}),
        )
        .await;
        assert_eq!(unchanged["type"], "viewer.unchanged", "{unchanged}");
        assert!(unchanged.get("data").is_none());

        let text = read(
            &mut socket,
            json!({"type": "viewer.read", "requestId": "r4", "paneId": "v2", "offset": 0}),
        )
        .await;
        assert_eq!(decode(&text), b"an answer");
        let terminal = read(
            &mut socket,
            json!({"type": "viewer.read", "requestId": "r5", "paneId": "p1", "offset": 0}),
        )
        .await;
        assert_eq!(terminal["code"], "unknown_pane");
        // mux-protocol, Questions About A Checkout (No repository).
        for kind in ["git.summary", "git.choices"] {
            let question = json!({"type": kind, "requestId": "r6", "directory": dir.path()});
            let answer = read(&mut socket, question).await;
            assert_eq!(answer["type"], "git.failed", "{answer}");
            assert_eq!(answer["code"], "not_a_repository");
        }
        assert_eq!(
            served
                .state
                .mux_store
                .get_screen(&ScreenId::from("s1"))
                .expect("screen")
                .revision,
            3,
            "reading changes nothing"
        );
    }
}

/// The owner control router on a Unix socket of `dir`, as a pane's process
/// reaches it.
fn control_socket(dir: &Path, app: axum::Router) -> crate::cli::ServerInfo {
    let socket = dir.join("control.sock");
    let listener = tokio::net::UnixListener::bind(&socket).expect("control socket");
    tokio::spawn(async move { axum::serve(listener, app).await });
    crate::cli::ServerInfo {
        socket: socket.to_string_lossy().into_owned(),
        source: "test",
    }
}

/// cli, Open In A Viewer Pane (A plan next to the agent, Opened again after
/// an edit, Beside the terminal): the command's request through the control
/// router.
#[tokio::test]
async fn splitty_open_shows_a_file_as_a_tab_again_in_the_same_pane_or_beside_its_terminal() {
    let dir = tempfile::tempdir().expect("dir");
    let state = state(ADDR, dir.path());
    with_screen(&state);
    let server = control_socket(
        dir.path(),
        crate::control::build_control_router(state.service.clone()),
    );
    let file = |name: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, "# Plan").expect("file");
        path
    };
    let open = |path: std::path::PathBuf, split: bool| {
        let request = crate::cli::viewer::prepare(&path, "s1", "p1", split).expect("request");
        let (server, state) = (&server, &state);
        async move {
            crate::cli::viewer::submit(server, &request)
                .await
                .expect("opened");
            let id = ScreenId::from("s1");
            state.mux_store.get_screen(&id).expect("screen")
        }
    };
    let plan = file("PLAN.md");
    let resolved = crate::cli::viewer::resolve(&plan).expect("resolved");

    let screen = open(plan.clone(), false).await;
    let LayoutNode::Slot {
        pane_ids,
        active_pane_id: Some(viewer),
        ..
    } = &screen.root
    else {
        panic!("one slot: {:?}", screen.root);
    };
    assert_eq!(pane_ids, &[PaneId::from("p1"), viewer.clone()]);
    assert_eq!(
        screen.panes[viewer]
            .viewer
            .as_ref()
            .map(|viewer| (viewer.source.clone(), viewer.revision)),
        Some((ViewerSource::file(resolved), 1))
    );

    let again = open(plan, false).await;
    assert_eq!(again.panes.len(), 2, "no further pane");
    assert_eq!(
        again.panes[viewer].viewer.as_ref().map(|v| v.revision),
        Some(2)
    );

    let screen = open(file("notes.txt"), true).await;
    let LayoutNode::Split { axis, children, .. } = &screen.root else {
        panic!("a split: {:?}", screen.root);
    };
    assert_eq!(axis, &Axis::Horizontal);
    assert_eq!(&children[0].collect_pane_ids(), pane_ids);
    let beside = children[1].collect_pane_ids();
    assert!(screen.panes[&beside[0]].viewer.is_some());
}

/// viewer-panes, Comparisons From A Branch (From a folder inside): a command, a
/// window, and a pane that compared something else in that folder.
#[tokio::test]
async fn a_checkout_has_one_review_wherever_it_is_opened() {
    let repo = crate::git::testing::Repo::new();
    repo.write("src/file", "1\n");
    let dir = tempfile::tempdir().expect("dir");
    let host = ScriptedHost::new(dir.path());
    let served = Served::start(hub(&host, dir.path()), dir.path()).await;
    with_screen(&served.state);
    let server = control_socket(
        dir.path(),
        crate::control::build_control_router(served.state.service.clone()),
    );
    let inside = repo.root.join("src");
    let command = async |branch: bool| {
        let prepare = crate::cli::viewer::prepare_diff;
        let request = prepare(&inside, None, false, branch, "s1", "p1", false).expect("request");
        let sent = crate::cli::viewer::submit(&server, &request);
        sent.await.expect("opened");
    };
    let mut socket = served.open_local().await;
    let mut window = async |op: serde_json::Value| {
        let op = json!({"type": "mux.op", "screenId": "s1", "op": op});
        let op = Message::Text(op.to_string());
        socket.send(op).await.expect("send");
        // The answer comes after the operation.
        let question = json!({"type": "git.summary", "requestId": "s", "directory": inside});
        let summary = read(&mut socket, question).await;
        assert_eq!(summary["type"], "git.summarized", "{summary}");
    };
    let reviews = || {
        let screen = served.state.mux_store.get_screen(&ScreenId::from("s1"));
        let panes = screen.expect("screen").panes.into_values();
        panes
            .filter_map(|pane| Some((pane.id, pane.viewer?)))
            .map(|(pane, viewer)| {
                let comparison = viewer.source.comparison().expect("a comparison");
                let directory = std::path::PathBuf::from(&comparison.directory);
                (pane, directory, viewer.revision)
            })
            .collect::<Vec<_>>()
    };
    command(false).await;
    let (pane, directory, _) = reviews().remove(0);
    assert_eq!(directory, inside);
    // Of which folder is not for the window to say.
    window(json!({"type": "set_comparison", "paneId": pane, "branch": true, "directory": "/x"}))
        .await;
    assert_eq!(reviews(), [(pane.clone(), repo.root.clone(), 2)]);
    command(true).await;
    let source = json!({"kind": "diff", "directory": repo.root, "branch": true});
    window(json!({"type": "open_viewer", "paneId": "p1", "source": source})).await;
    assert_eq!(reviews(), [(pane, repo.root.clone(), 4)]);
}

/// cli, Open In A Viewer Pane: a server that does not know `open_viewer`
/// answers as an older server does, and the command says to update it.
#[tokio::test]
async fn splitty_open_against_an_older_server_asks_for_an_update() {
    let dir = tempfile::tempdir().expect("dir");
    let older = axum::Router::new().route(
        "/api/mux/op",
        axum::routing::post(|| async {
            (
                StatusCode::BAD_REQUEST,
                axum::Json(json!({"ok": false, "error": "invalid op: unknown variant `open_viewer`, expected one of `split_pane`, `new_tab`"})),
            )
        }),
    );
    let server = control_socket(dir.path(), older);
    let plan = dir.path().join("PLAN.md");
    std::fs::write(&plan, "# Plan").expect("file");
    let request = crate::cli::viewer::prepare(&plan, "s1", "p1", false).expect("request");
    match crate::cli::viewer::submit(&server, &request).await {
        Err(crate::cli::CliError::Failed(message)) => {
            assert!(message.contains("Update"), "{message}");
        }
        other => panic!("not an update hint: {other:?}"),
    }
}

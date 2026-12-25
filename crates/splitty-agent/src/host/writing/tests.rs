use super::*;
use crate::host::tests::{session, stand_in};
use libagentctl::backends::fake::FakeBackend;
use serde_json::json;
use std::slice;

const CLAUDE: &str = "a08d586d-bfda-57f4-b650-d812b66cf95f";

/// A record of Claude Code, some seconds after now.
fn recorded(id: &str, text: &str, seconds: i64) -> Entry {
    let session = Address::new("claude", CLAUDE).unwrap();
    let author = Author::new(AuthorKind::Assistant, true);
    let mut entry = Entry::new(id, session, author, text);
    entry.role = Some(ConversationRole::Assistant);
    let at = OffsetDateTime::now_utc() + time::Duration::seconds(seconds);
    entry.at = Some(at.format(&Rfc3339).unwrap());
    entry
}

fn prompt(text: &str, seconds: i64) -> Entry {
    let mut entry = recorded("prompt", text, seconds);
    entry.role = Some(ConversationRole::User);
    entry
}

fn message(id: &str, pieces: &[(u64, &str)], ended: bool) -> Message {
    let mut message = Message::new(id);
    for (position, text) in pieces {
        message.piece(*position, (*text).into());
    }
    message.ended = ended;
    message
}

/// The texts on display, with a mark where the beginning is missing.
fn shown(messages: &[Message], entries: &[Entry]) -> Vec<String> {
    let writing = unrecorded(messages, entries, true);
    let mark = |w: Writing| format!("{}{}", if w.cut { "…" } else { "" }, w.text);
    writing.into_iter().map(mark).collect()
}

#[test]
fn pieces_come_in_any_order_and_a_gap_holds_back_what_follows() {
    let text = |pieces| message("m", pieces, false).text();
    let whole = ("one\ntwo\nthree".to_owned(), false);
    assert_eq!(text(&[(0, "one\n"), (2, "three"), (1, "two\n")]), whole);
    assert_eq!(text(&[(0, "one\n"), (2, "three")]).0, "one\n");
    // Another host may hand over the same piece again.
    assert_eq!(text(&[(0, "one\n"), (0, "one\n")]).0, "one\n");
    let late = ("two\nthree".to_owned(), true);
    assert_eq!(text(&[(1, "two\n"), (2, "three")]), late);
    // A text without end stops where the memory for it does.
    let large = "x".repeat(MAX_TEXT / 2 + 1);
    assert_eq!(text(&[(0, &large), (1, &large)]).0.len(), large.len());
}

#[test]
fn the_record_takes_the_place_of_the_text() {
    let first = |ended| message("a", &[(0, "Let me look.\n"), (1, "Now.")], ended);
    let nothing: [&str; 0] = [];
    assert_eq!(shown(&[first(false)], &[]), ["Let me look.\nNow."]);
    let record = recorded("r1", "Let me look.\nNow.", 0);
    assert_eq!(shown(&[first(true)], slice::from_ref(&record)), nothing);
    // The record of an interrupted answer has words that were never displayed.
    let ahead = recorded("r1", "Let me look.\nNow. And th", 0);
    assert_eq!(shown(&[first(false)], &[ahead]), nothing);
    // The same words of an earlier turn stand for themselves.
    let old = recorded("r0", "Let me look.\nNow.", -60);
    assert_eq!(shown(&[first(false)], &[old]).len(), 1);
    // Each record stands for one message only.
    let again = [
        first(true),
        message("b", &[(0, "Let me look.\nNow.")], true),
    ];
    assert_eq!(shown(&again, slice::from_ref(&record)).len(), 1);
    // Claude Code hands two blocks of one message over without a break.
    let blocks = message("c", &[(0, "One.\n"), (1, "Two.Three.\n"), (2, "Fo")], false);
    let one = recorded("r2", "One.\nTwo.", 0);
    assert_eq!(
        shown(slice::from_ref(&blocks), slice::from_ref(&one)),
        ["Three.\nFo"]
    );
    let two = recorded("r3", "Three.\nFour.", 0);
    assert_eq!(shown(&[blocks], &[one, two]), nothing);
    // A host that came late knows the end only.
    let late = |ended| message("d", &[(3, "Some lines.\n"), (4, "The end.")], ended);
    assert_eq!(shown(&[late(false)], &[]), ["…Some lines.\nThe end."]);
    let whole = recorded("r4", "A start.\nSome lines.\nThe end.", 0);
    assert_eq!(shown(&[late(true)], &[whole]), nothing);
}

#[test]
fn a_text_without_a_record_leaves_when_something_follows() {
    let broken = message("a", &[(0, "One line.\n")], false);
    let again = message("b", &[(0, "One line.\n"), (1, "Two.")], false);
    assert_eq!(shown(&[broken.clone(), again], &[]), ["One line.\nTwo."]);
    // Another prompt can wait in the history while the agent still writes.
    let next = [prompt("Go on", 5)];
    assert_eq!(shown(slice::from_ref(&broken), &next), ["One line.\n"]);
    assert!(unrecorded(&[broken], &next, false).is_empty());
    let interrupted = message("a", &[(0, "One line.\n")], true);
    assert_eq!(shown(slice::from_ref(&interrupted), &[]).len(), 1);
    assert!(shown(&[interrupted], &next).is_empty());
    // Codex and OpenCode name the message in their history.
    let mut entry = recorded("a", "Other words", 0);
    entry.session = Address::new("codex", CLAUDE).unwrap();
    let named = |entry: &Entry| {
        shown(
            &[message("a", &[(0, "Text")], true)],
            slice::from_ref(entry),
        )
    };
    assert!(named(&entry).is_empty());
    entry.id = "b".into();
    entry.text = "Text".into();
    assert_eq!(named(&entry), ["Text"]);
}

fn host(fake: &FakeBackend) -> Arc<Host> {
    let adapters: Vec<Arc<dyn Backend>> = vec![Arc::new(fake.clone())];
    Arc::new(Host::new(adapters, receipts::Store(None)).unwrap())
}

struct Chat {
    requests: mpsc::Sender<Request>,
    frames: watch::Receiver<Arc<Frame>>,
    _facts: watch::Sender<Option<Facts>>,
}

impl Chat {
    async fn open(host: &Arc<Host>, session: &Session, writing: bool) -> Self {
        let (requests, wanted) = mpsc::channel(8);
        let (frames, rx) = watch::channel(Arc::default());
        let facts = Facts {
            writing,
            ..Facts::default()
        };
        let (report, facts) = watch::channel(Some(facts));
        let client = Client {
            shell: None,
            facts,
            requests: wanted,
            frames,
        };
        tokio::spawn(panel(client, host.clone(), host.subscribe().await));
        let choose = Request::Choose(Some(session.address.clone()));
        requests.send(choose).await.unwrap();
        let mut this = Self {
            requests,
            frames: rx,
            _facts: report,
        };
        this.until(|frame| frame.selected().is_some()).await;
        this
    }

    async fn until(&mut self, test: impl FnMut(&Arc<Frame>) -> bool) -> Arc<Frame> {
        let frame = tokio::time::timeout(Duration::from_secs(60), self.frames.wait_for(test));
        frame.await.expect("in time").unwrap().clone()
    }

    async fn writes(&mut self, text: &str) -> Arc<Frame> {
        self.until(|frame| match &*frame.writing {
            [] => text.is_empty(),
            [writing] => writing.text == text,
            _ => false,
        })
        .await
    }
}

fn hook(index: u64, last: bool, delta: &str) -> Vec<u8> {
    let piece = json!({"session_id":CLAUDE,"transcript_path":"/x","cwd":"/","hook_event_name":"MessageDisplay",
        "turn_id":"t","message_id":"m","index":index,"final":last,"delta":delta});
    serde_json::to_vec(&piece).unwrap()
}

#[tokio::test]
async fn an_answer_of_claude_code_grows_in_the_chat_until_it_is_recorded() {
    let fake = FakeBackend::new("claude");
    let mut session = session("claude", CLAUDE);
    session.state.status = Status::Busy;
    fake.upsert(session.clone());
    let host = host(&fake);
    let dir = tempfile::tempdir().unwrap();
    let sockets = dir.path().join("agent-text");
    let (listener, socket) = claude::bind(&sockets).unwrap();
    let mode = |path: &std::path::Path| {
        use std::os::unix::fs::PermissionsExt;
        path.metadata().unwrap().permissions().mode() & 0o777
    };
    let own = splitty_core::keeper::dir::sockets(&sockets);
    assert_eq!((mode(&sockets), mode(&own[0])), (0o700, 0o600));
    let store = host.writing.clone();
    let service = tokio::spawn(async move { claude::serve(&listener, &store).await });
    let hand_over = async |piece: Vec<u8>| {
        let sockets = sockets.clone();
        let send = tokio::task::spawn_blocking(move || claude::hand_over(&sockets, &piece));
        send.await.unwrap();
    };
    // Before anybody looks. Nonsense, other hooks and the text of an agent
    // inside this one change nothing.
    hand_over(b"{".to_vec()).await;
    let inner = String::from_utf8(hook(0, false, "Inner")).unwrap();
    hand_over(inner.replace(CLAUDE, "another").into_bytes()).await;
    let other = String::from_utf8(hook(0, false, "Other")).unwrap();
    hand_over(other.replace("MessageDisplay", "Stop").into_bytes()).await;
    hand_over(hook(0, false, "One.\n")).await;
    let mut chat = Chat::open(&host, &session, true).await;
    let mut older = Chat::open(&host, &session, false).await;
    chat.writes("One.\n").await;
    hand_over(hook(1, false, "Two.\n")).await;
    chat.writes("One.\nTwo.\n").await;
    // Another host starts in the middle of the answer. It hears the next piece
    // before the first ones.
    let another = Store::default();
    another.piece(&hook(2, false, "Three.\n"));
    claude::learn(&sockets, std::path::Path::new("/own"), &another).await;
    let messages = another.follow(&session.address).borrow().clone();
    assert_eq!(shown(&messages, &[]), ["One.\nTwo.\nThree.\n"]);
    // The terminal is in front for a while.
    let (resume, paused) = oneshot::channel();
    chat.requests.send(Request::Suspend(paused)).await.unwrap();
    hand_over(hook(2, false, "Three.\n")).await;
    resume.send(()).unwrap();
    chat.until(|frame| frame.resume_sequence == Some(1)).await;
    chat.writes("One.\nTwo.\nThree.\n").await;
    // The record and the end of the text change places in one update.
    fake.push(recorded("r", "One.\nTwo.\nThree.\nEnd.", 0));
    hand_over(hook(3, true, "End.")).await;
    let mut seen = Vec::new();
    chat.until(|frame| {
        seen.push((frame.writing.len(), frame.entries.len()));
        frame.entries.len() == 1
    })
    .await;
    assert!(seen.iter().all(|(writing, entries)| writing + entries == 1));
    let frame = older.until(|frame| frame.entries.len() == 1).await;
    assert!(frame.writing.is_empty(), "an older desktop asked for none");

    service.abort();
    drop(socket);
    assert!(splitty_core::keeper::dir::sockets(&sockets).is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_adapter_follows_the_text_of_the_session_in_sight() {
    let fake = FakeBackend::new("fake");
    let session = session("fake", CLAUDE);
    fake.upsert(session.clone());
    let host = host(&fake);
    let text = fake.write_live();
    let step = async |text: &mpsc::Sender<LiveText>, step| {
        text.send(LiveText::new("m", step)).await.unwrap();
    };
    let mut one = Chat::open(&host, &session, true).await;
    let mut two = Chat::open(&host, &session, true).await;
    step(&text, LiveStep::Began("Now: ".into())).await;
    for word in ["One ", "two"] {
        step(&text, LiveStep::Text(word.into())).await;
    }
    for chat in [&mut one, &mut two] {
        assert!(!chat.writes("Now: One two").await.writing[0].cut);
    }
    // The service starts again. What was written meanwhile is unknown.
    let again = fake.write_live();
    drop(text);
    step(&again, LiveStep::Text(" five".into())).await;
    assert!(one.writes("five").await.writing[0].cut);
    step(&again, LiveStep::Ended).await;
    let mut entry = Entry::new(
        "m",
        session.address.clone(),
        Author::new(AuthorKind::Assistant, true),
        "One two three four five",
    );
    entry.role = Some(ConversationRole::Assistant);
    fake.push(entry);
    for chat in [&mut one, &mut two] {
        let frame = chat.until(|frame| frame.entries.len() == 1).await;
        assert!(frame.writing.is_empty());
    }
    // Nobody looks any more.
    drop((one, two));
    tokio::time::timeout(Duration::from_secs(60), again.closed())
        .await
        .unwrap();
}

#[tokio::test]
async fn the_plugin_is_there_while_claude_code_accepts_it() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = dir.path().join("claude-plugin");
    let claude = stand_in(
        dir.path(),
        r#"echo "$* $CLAUDE_CODE_PLUGIN_DIRS" > "$here/asked"; exit "$(cat "$here/exit")""#,
    );
    let answer = |status: &str| std::fs::write(dir.path().join("exit"), status).unwrap();
    let there = || plugin.join("hooks/hooks.json").is_file();
    // A policy forbids plugins that it does not know.
    answer("1");
    claude::ask(&claude, &plugin).await;
    let asked = std::fs::read_to_string(dir.path().join("asked")).unwrap();
    assert_eq!(asked, format!("agents --json {}\n", plugin.display()));
    assert!(!there());
    answer("0");
    claude::ask(&claude, &plugin).await;
    assert!(there() && plugin.join(".claude-plugin/plugin.json").is_file());
    // Claude Code is gone for a moment, for example during an update.
    claude::ask(&dir.path().join("nothing"), &plugin).await;
    assert!(there());
    // A file of an earlier version of Splitty.
    std::fs::write(plugin.join("hooks/hooks.json"), "{}").unwrap();
    claude::ask(&claude, &plugin).await;
    let hooks = std::fs::read(plugin.join("hooks/hooks.json")).unwrap();
    let hooks: serde_json::Value = serde_json::from_slice(&hooks).unwrap();
    let hooks = hooks["hooks"].as_object().unwrap();
    // Every version that reads the variable knows this event. An unknown one
    // could open a dialog at the start.
    assert_eq!(hooks.keys().collect::<Vec<_>>(), ["MessageDisplay"]);
    answer("1");
    claude::ask(&claude, &plugin).await;
    assert!(!plugin.exists());
}

/// One service that answers over plain HTTP.
#[tokio::test]
async fn opencode_streams_the_texts_of_its_messages() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const SESSION: &str = "ses_d5561f184ffetWMsY0z6pMqIvd";
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let event = |session: &str, kind: &str, more: serde_json::Value| {
        let mut data = json!({"sessionID":session,"assistantMessageID":"msg_1"});
        data.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        format!("data: {}\n\n", json!({"type":kind,"data":data}))
    };
    let delta = |text: &str| json!({"delta":text,"ordinal":0});
    let events = [
        event("ses_other", "session.text.delta", delta("not here")),
        event(SESSION, "session.text.started", json!({"ordinal":0})),
        event(SESSION, "session.text.delta", delta("One\ntwo")),
        event(SESSION, "session.text.ended", json!({"text":"One\ntwo"})),
        event(SESSION, "session.text.started", json!({"ordinal":1})),
        event(SESSION, "session.text.delta", delta("three")),
        event(SESSION, "session.text.ended", json!({"text":"three"})),
    ]
    .concat();
    let service = tokio::spawn(async move {
        for stream in ["/api/info", "/api/event"] {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut request = vec![0; 4096];
            let read = client.read(&mut request).await.unwrap();
            let request = String::from_utf8_lossy(&request[..read]).into_owned();
            assert!(request.starts_with(&format!("GET {stream} ")), "{request}");
            let (kind, body) = match stream {
                "/api/info" => ("application/json", r#"{"pid":1,"version":"2.0.29"}"#),
                _ => ("text/event-stream", &*events),
            };
            let head =
                format!("HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\nconnection: close\r\n\r\n");
            client.write_all(head.as_bytes()).await.unwrap();
            // Pieces of the stream do not end where its lines do.
            for part in body.as_bytes().chunks(50) {
                client.write_all(part).await.unwrap();
                client.flush().await.unwrap();
            }
        }
    });
    let mut options = libagentctl::OpenCodeOptions::default();
    options.endpoint = Some(libagentctl::OpenCodeEndpoint::new(url));
    let backend = OpenCodeBackend::new(options);
    let session = session("opencode", SESSION);
    let mut steps = backend.live_text(&session).await.unwrap();
    let text = |text: &str| LiveStep::Text(text.into());
    // As the history joins the texts of a message.
    for step in [
        LiveStep::Began(String::new()),
        text("One\ntwo"),
        LiveStep::Ended,
        text("\n"),
        text("three"),
        LiveStep::Ended,
    ] {
        assert!(steps.recv().await.unwrap() == LiveText::new("msg_1", step));
    }
    assert!(steps.recv().await.is_none(), "the service has ended");
    service.await.unwrap();
}

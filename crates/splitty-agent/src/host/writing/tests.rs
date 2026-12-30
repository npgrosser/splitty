use super::*;
use crate::host::tests::{session, stand_in};
use libagentctl::backends::fake::FakeBackend;
use serde_json::json;
use std::slice;

const CLAUDE: &str = "a08d586d-bfda-57f4-b650-d812b66cf95f";

/// A text of Claude Code in the history.
fn recorded(id: &str, turn: Option<&str>, text: &str) -> Entry {
    let session = Address::new("claude", CLAUDE).unwrap();
    let author = Author::new(AuthorKind::Assistant, true);
    let mut entry = Entry::new(id, session, author, text);
    entry.role = Some(ConversationRole::Assistant);
    entry.turn_id = turn.map(str::to_owned);
    entry
}

fn prompt(turn: Option<&str>) -> Entry {
    let mut entry = recorded("prompt", turn, "Go on");
    entry.role = Some(ConversationRole::User);
    entry
}

/// A message of the turn "t".
fn message(id: &str, pieces: &[(u64, &str)]) -> Message {
    let mut message = Message::new(id, Some("t"), 0);
    for (position, text) in pieces {
        message.piece(*position, (*text).into());
    }
    message
}

/// The text on display, with a mark where the beginning is missing.
fn shown(message: &Message, entries: &[Entry]) -> String {
    let writing = unrecorded(slice::from_ref(message), entries, &mut VecDeque::new()).pop();
    let mark = |w: Writing| format!("{}{}", if w.cut { "…" } else { "" }, w.text);
    writing.map(mark).unwrap_or_default()
}

#[test]
fn pieces_come_in_any_order_and_a_gap_holds_back_what_follows() {
    let text = |pieces| message("m", pieces).text();
    let whole = ("one\ntwo\nthree".to_owned(), false);
    assert_eq!(text(&[(0, "one\n"), (2, "three"), (1, "two\n")]), whole);
    assert_eq!(text(&[(0, "one\n"), (2, "three")]).0, "one\n");
    let late = ("two\nthree".to_owned(), true);
    assert_eq!(text(&[(1, "two\n"), (2, "three")]), late);
}

#[test]
fn a_message_ends_at_the_first_text_that_does_not_fit() {
    let half = "x".repeat(MAX_TEXT / 2);
    let mut pieces = message("m", &[]);
    // Another host may hand over the same piece again.
    for _ in 0..3 {
        pieces.piece(0, half.clone());
    }
    let mut appended = pieces.clone();
    for text in [&half[1..], "é", "!"] {
        pieces.piece(pieces.pieces.len() as u64, text.into());
        appended.append(text.into());
    }
    for message in [pieces, appended] {
        assert!(message.text().0 == "x".repeat(MAX_TEXT - 1));
    }
    let mut many = message("m", &[]);
    (0..2 * MAX_PIECES as u64).for_each(|position| many.piece(position, String::new()));
    assert_eq!(many.pieces.len(), MAX_PIECES);
    // What an adapter sends in small parts is not limited in their number.
    let mut words = message("m", &[(0, "")]);
    (0..2 * MAX_PIECES).for_each(|_| words.append("word ".into()));
    assert_eq!(words.text().0.len(), 10 * MAX_PIECES);
}

#[test]
fn the_record_takes_the_place_of_the_text() {
    let t = Some("t");
    let one = message("a", &[(0, "Let me look.\n"), (1, "Now.")]);
    let words = "Let me look.\nNow.";
    assert_eq!(shown(&one, &[]), words);
    assert_eq!(shown(&one, &[prompt(t)]), words);
    let record = recorded("r1", t, words);
    assert_eq!(shown(&one, &[prompt(t), record.clone()]), "");
    // A prompt that waited for its turn is recorded without one, and so is
    // what follows it.
    let waited = [prompt(t), prompt(None), recorded("r1", None, words)];
    assert_eq!(shown(&one, &waited), "");
    // The record of an interrupted answer has words that were never displayed.
    let ahead = recorded("r1", t, "Let me look.\nNow. And th");
    assert_eq!(shown(&one, &[prompt(t), ahead]), "");
    // The same words of an earlier turn stand for themselves, however short
    // the time between them.
    let earlier = [recorded("r0", Some("s"), words), prompt(t)];
    assert_eq!(shown(&one, &earlier), words);
    let longer = message("b", &[(0, "OK\n"), (1, "Next")]);
    let again = [
        recorded("r0", Some("s"), "OK"),
        prompt(t),
        recorded("r1", t, "OK"),
        recorded("r2", t, "OK\nNext"),
    ];
    assert_eq!(shown(&longer, &again[..2]), "OK\nNext");
    assert_eq!(shown(&longer, &again), "");
    // Claude Code hands two blocks of one message over without a break.
    let blocks = message("c", &[(0, "One.\n"), (1, "Two.Three.\n"), (2, "Fo")]);
    let records = [
        recorded("r2", t, "One.\nTwo."),
        recorded("r3", t, "Three.\nFour."),
    ];
    assert_eq!(shown(&blocks, &records[..1]), "Three.\nFo");
    assert_eq!(shown(&blocks, &records), "");
    let code = message("e", &[(0, "    let x;\n")]);
    assert_eq!(shown(&code, &[]), "    let x;\n");
    // A host that came late knows the end only, here of the first block.
    let late = message("d", &[(3, "Two.Three.\n"), (4, "Four.")]);
    assert_eq!(shown(&late, &[]), "…Two.Three.\nFour.");
    assert_eq!(shown(&late, &records[..1]), "Three.\nFour.");
    assert_eq!(shown(&late, &records), "");

    // The record can leave the page in the same turn. Only a final,
    // uninterrupted set of hooks is evidence that no block can follow.
    let mut retired = VecDeque::new();
    let mut visible = |m: &Message, page: &[Entry]| {
        !unrecorded(slice::from_ref(m), page, &mut retired).is_empty()
    };
    assert!(!visible(&blocks, &records));
    assert!(visible(&blocks, &[]));
    let mut complete = blocks;
    complete.ended = true;
    assert!(!visible(&complete, &records));
    assert!(!visible(&complete, &[]));
    let mut gap = message("gap", &[(0, "One."), (2, "Three.")]);
    gap.ended = true;
    assert!(!visible(&gap, &records));
    gap.piece(1, "Two.".into());
    assert!(visible(&gap, &[]));
}

#[test]
fn a_text_without_a_record_leaves_with_the_next_turn_or_message() {
    // Codex names the message in its history, but never records this one.
    let codex = |mut entry: Entry| {
        entry.session = Address::new("codex", CLAUDE).unwrap();
        entry
    };
    let t = Some("t");
    let broken = message("a", &[(0, "Partial reply")]);
    assert_eq!(shown(&broken, &[codex(prompt(t))]), "Partial reply");
    let mut history = vec![codex(prompt(t)), codex(prompt(Some("u")))];
    assert_eq!(shown(&broken, &history), "", "at once, without a clock");
    // Its turn is no longer on the page.
    let mut later = history.pop().unwrap();
    later.at = Some("2099-01-01T00:00:00Z".into());
    assert_eq!(shown(&broken, slice::from_ref(&later)), "");
    later.at = Some("2001-01-01T00:00:00Z".into());
    assert_eq!(shown(&broken, slice::from_ref(&later)), "Partial reply");
    // As soon as the history has a part of the next message, too.
    let both = [broken.clone(), message("b", &[(0, "Fresh\n"), (1, "air")])];
    let texts = |entries: &[Entry]| {
        let writing = unrecorded(&both, entries, &mut VecDeque::new()).into_iter();
        writing.map(|writing| writing.text).collect::<Vec<_>>()
    };
    assert_eq!(texts(&history), ["Partial reply", "Fresh\nair"]);
    history.push(recorded("r", t, "Fresh"));
    assert_eq!(texts(&history), ["\nair"]);
    let entry = |id: &str| codex(recorded(id, t, "Partial reply"));
    assert_eq!(shown(&broken, &[entry("a")]), "");
    assert_eq!(shown(&broken, &[entry("other")]), "Partial reply");
    // The source was interrupted and its record is already off the page.
    // The reply after it is in the very same turn. A later question from
    // the user while the answer is streaming does not count.
    let mut after = entry("next");
    after.at = Some("2099-01-01T00:00:00Z".into());
    assert_eq!(shown(&broken, slice::from_ref(&after)), "");
    after.role = Some(ConversationRole::User);
    assert_eq!(shown(&broken, &[after]), "Partial reply");

    let mut retired = VecDeque::new();
    let mut shown = |messages: &[Message], entries: &[Entry]| {
        unrecorded(messages, entries, &mut retired)
            .into_iter()
            .map(|w| w.id)
            .collect::<Vec<_>>()
    };
    later.at = Some("2099-01-01T00:00:00Z".into());
    assert!(shown(&both, &[later]).is_empty());
    assert_eq!(shown(&both, &[]), ["a", "b"], "a clock is not an ID");
    assert_eq!(shown(&both, &[entry("a")]), ["b"]);
    assert_eq!(shown(&both, &[]), ["b"]);
    assert!(shown(&both, &[entry("b")]).is_empty());
    assert!(shown(slice::from_ref(&broken), &[]).is_empty());
    let repeated = message("c", &[(0, "Partial reply")]);
    assert_eq!(shown(slice::from_ref(&repeated), &[]), ["c"]);
    // The source has rejoined with a different message, then replayed
    // a final step of the old one.
    assert_eq!(shown(&[repeated, broken], &[]), ["c"]);
}

#[test]
fn a_rejoined_codex_stream_advances_only_when_the_answer_changes() {
    let store = Store::default();
    let session = Address::new("codex", CLAUDE).unwrap();
    let live = store.follow(&session);
    let send = |step, fresh| {
        store.step(&session, LiveText::new("m", step).in_turn(Some("t")), fresh);
    };
    let begin = |text: &str| send(LiveStep::Began(text.into()), true);
    let more = |text: &str| send(LiveStep::Text(text.into()), false);
    let mut later = recorded("later", Some("t"), "Later reply");
    later.session = session.clone();
    later.at = Some("2001-01-01T00:00:00Z".into());
    let page = [later];
    let visible = || shown(&live.borrow()[0], &page);

    begin("One ");
    more("👋 two");
    store.change(&session, |messages| messages[0].last = 0);
    assert_eq!(visible(), "");
    begin("One ");
    more("👋");
    assert_eq!(visible(), "");
    // Another reconnect, with different piece boundaries.
    begin("");
    more("One 👋 two");
    assert_eq!(visible(), "");
    assert_eq!(live.borrow()[0].last, 0);
    more(" three");
    assert_eq!(visible(), "One 👋 two three");

    begin("One 👋");
    more(" two three four");
    assert_eq!(visible(), "One 👋 two three four");
    begin("One ");
    more("changed");
    assert_eq!(visible(), "One changed");
    begin("One changed meanwhile");
    assert_eq!(visible(), "One changed meanwhile");
    send(LiveStep::Text("tail".into()), true);
    assert_eq!(visible(), "…tail");
    // Rejoining can supply the missing beginning without adding anything
    // after the last words the reader saw.
    store.change(&session, |messages| messages[0].last = 0);
    begin("From head to tail");
    assert_eq!(visible(), "");
    more(".");
    assert_eq!(visible(), "From head to tail.");
}

#[test]
fn each_codex_item_reconciles_its_own_text_on_rejoin() {
    let store = Store::default();
    let session = Address::new("codex", CLAUDE).unwrap();
    let live = store.follow(&session);
    let send = |id, step, fresh| {
        store.step(&session, LiveText::new(id, step).in_turn(Some("t")), fresh);
    };
    let begin = |id, text: &str, fresh| send(id, LiveStep::Began(text.into()), fresh);
    let more = |id, text: &str| send(id, LiveStep::Text(text.into()), false);
    let visible = || {
        unrecorded(&live.borrow(), &[], &mut VecDeque::new())
            .into_iter()
            .map(|w| w.text)
            .collect::<Vec<_>>()
    };
    begin("first", "One", true);
    begin("next", "Two ", false);
    store.change(&session, |messages| messages[1].last = 0);

    begin("first", "One", true);
    assert_eq!(visible(), ["One"]);
    begin("next", "", false);
    more("next", "Two ");
    assert_eq!(visible(), ["One", "Two "]);
    assert_eq!(live.borrow()[1].last, 0);

    begin("first", "One", true);
    begin("next", "Two three four", false);
    more("next", " five");
    assert_eq!(visible(), ["One", "Two three four five"]);

    begin("first", "One", true);
    more("next", "tail");
    assert_eq!(visible(), ["One", "tail"]);
    assert!(live.borrow()[1].text().1);

    // Replaying the older item last must not put it below the new one.
    begin("new", "Three", true);
    begin("first", "One", false);
    assert_eq!(visible(), ["One", "Three"]);
}

#[test]
fn sessions_without_a_chat_are_let_go() {
    let store = Store::default();
    let session = |backend, n| Address::new(backend, &format!("s{n}")).unwrap();
    let kept = || store.sessions.lock().unwrap().len();
    for n in 0..100 {
        drop(store.follow(&session("codex", n)));
        store.step(
            &session("codex", n),
            LiveText::new("m", LiveStep::Began("Text".into())),
            false,
        );
        drop(store.follow(&session("claude", n)));
    }
    assert_eq!(kept(), 1);
    // The hooks of Claude Code report without a chat, too.
    let open = store.follow(&session("claude", 0));
    for n in 0..100 {
        store.message(&session("claude", n), "m", None, None, |message| {
            message.piece(0, "a".into())
        });
    }
    assert_eq!(kept(), MAX_SESSIONS);
    assert_eq!(open.borrow().len(), 1, "a chat keeps its session");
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

/// What the hook sends of a message whose hooks were started at `order`.
fn sent(message: &str, order: u64, index: u64, last: bool, delta: &str) -> Vec<u8> {
    let piece = json!({"session_id":CLAUDE,"transcript_path":"/x","cwd":"/","hook_event_name":"MessageDisplay",
        "prompt_id":"t","message_id":message,"index":index,"final":last,"delta":delta});
    format!("{order}\n{piece}").into_bytes()
}

fn hook(index: u64, last: bool, delta: &str) -> Vec<u8> {
    sent("m", 100 + index, index, last, delta)
}

#[test]
fn an_answer_stays_until_its_record_although_the_next_one_has_begun() {
    // The history gets the answer before a tool together with its result.
    let empty = message("d", &[(1, "")]);
    let messages = [
        message("a", &[(0, "Earlier")]),
        message("b", &[(0, "One\n"), (1, "two")]),
        message("c", &[(0, "After the tool")]),
        empty,
    ];
    let texts = |entries: &[Entry]| {
        let writing = unrecorded(&messages, entries, &mut VecDeque::new()).into_iter();
        writing.map(|writing| writing.text).collect::<Vec<_>>()
    };
    let t = Some("t");
    let mut history = vec![prompt(t), recorded("1", t, "Earlier")];
    assert_eq!(texts(&history), ["One\ntwo", "After the tool"]);
    history.push(recorded("2", t, "One\ntwo"));
    assert_eq!(texts(&history), ["After the tool"]);
    history.push(recorded("3", t, "After the tool"));
    assert!(texts(&history).is_empty());
}

#[test]
fn a_message_keeps_its_place_whenever_it_arrives() {
    let session = Address::new("claude", CLAUDE).unwrap();
    let history = [prompt(Some("t")), recorded("r", Some("t"), "First")];
    let writes = |store: &Store| {
        let messages = store.follow(&session).borrow().clone();
        let writing = unrecorded(&messages, &history, &mut VecDeque::new()).into_iter();
        writing.map(|writing| writing.text).collect::<String>()
    };
    // The only hook of the first message is slower than one of the second.
    let store = Store::default();
    store.piece(&sent("two", 20, 0, false, "Second\n"));
    store.piece(&sent("one", 10, 0, true, "First"));
    assert_eq!(writes(&store), "Second\n");
    store.piece(&sent("two", 21, 1, false, "more\n"));
    assert_eq!(writes(&store), "Second\nmore\n");
    // A host that starts learns the same from others, in any order.
    let less = Store::default();
    less.piece(&sent("one", 10, 0, true, "First"));
    for known in [[&less, &store], [&store, &less]] {
        let host = Store::default();
        known.iter().for_each(|other| host.learn(other.known()));
        assert_eq!(writes(&host), "Second\nmore\n");
    }
    // Without a known order the last one to arrive counts.
    store.piece(&sent("three", 0, 0, false, "Third\n")[1..]);
    assert_eq!(writes(&store), "Second\nmore\nThird\n");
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
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&sockets, &link).unwrap();
    assert!(
        claude::bind(&link).is_err(),
        "a link leads to another folder"
    );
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
    assert_eq!(shown(&messages[0], &[]), "One.\nTwo.\nThree.\n");
    // The terminal is in front for a while.
    let (resume, paused) = oneshot::channel();
    chat.requests.send(Request::Suspend(paused)).await.unwrap();
    hand_over(hook(2, false, "Three.\n")).await;
    resume.send(()).unwrap();
    chat.until(|frame| frame.resume_sequence == Some(1)).await;
    chat.writes("One.\nTwo.\nThree.\n").await;
    // The record and the end of the text change places in one update.
    fake.push(recorded("r", Some("t"), "One.\nTwo.\nThree.\nEnd."));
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

#[tokio::test]
async fn a_host_that_hangs_does_not_hold_up_another_one() {
    let dir = tempfile::tempdir().unwrap();
    let hangs = tokio::net::UnixSocket::new_stream().unwrap();
    let path = dir.path().join("hangs.sock");
    hangs.bind(&path).unwrap();
    let _hangs = hangs.listen(1).unwrap();
    let mut waiting = Vec::new();
    while let Ok(stream) = tokio::net::UnixStream::connect(&path).await {
        waiting.push(stream);
    }
    let own = dir.path().to_owned();
    let start = tokio::task::spawn_blocking(move || {
        tokio::runtime::Handle::current().block_on(async {
            let (listener, socket) = claude::bind(&own).unwrap();
            claude::learn(&own, std::path::Path::new("/own"), &Store::default()).await;
            drop((listener, socket));
        });
    });
    let start = tokio::time::timeout(Duration::from_secs(5), start).await;
    drop(waiting);
    start.expect("in time").unwrap();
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
    // Another state comes first with what the last frame had.
    let mut waits = session.clone();
    waits.state.status = agentctl_protocol::Status::Waiting;
    fake.upsert(waits.clone());
    let state = |frame: &Arc<Frame>| frame.selected().map(|s| s.state.status);
    let early = one.until(|f| state(f) == Some(waits.state.status)).await;
    assert_eq!(early.writing[0].text, "Now: One two");
    fake.upsert(session.clone());
    // The service starts again. What was written meanwhile is unknown.
    let again = fake.write_live();
    drop(text);
    step(&again, LiveStep::Text(" five".into())).await;
    assert!(one.writes(" five").await.writing[0].cut);
    step(&again, LiveStep::Ended).await;
    let mut entry = Entry::new(
        "m",
        session.address.clone(),
        Author::new(AuthorKind::Assistant, true),
        "One two three four five",
    );
    entry.role = Some(ConversationRole::Assistant);
    fake.push(entry.clone());
    for chat in [&mut one, &mut two] {
        let frame = chat.until(|frame| frame.entries.len() == 1).await;
        assert!(frame.writing.is_empty());
    }
    // Its record leaves the page. A late step must not put the same
    // answer at the end again, even for a backend without turn IDs.
    for n in 0..PAGE {
        entry.id = format!("more-{n}");
        fake.push(entry.clone());
    }
    for chat in [&mut one, &mut two] {
        let frame = chat.until(|frame| frame.entries.len() == PAGE).await;
        assert!(frame.entries.iter().all(|e| e.id != "m"));
        assert!(frame.writing.is_empty());
    }
    step(&again, LiveStep::Text(" late".into())).await;
    let repeated = LiveText::new("other", LiveStep::Began(entry.text.clone()));
    again.send(repeated).await.unwrap();
    for chat in [&mut one, &mut two] {
        let frame = chat.writes(&entry.text).await;
        assert_eq!(frame.writing[0].id, "other");
    }
    // Nobody looks any more: one is closed, the other out of sight.
    drop(two);
    let (resume, paused) = oneshot::channel();
    one.requests.send(Request::Suspend(paused)).await.unwrap();
    tokio::time::timeout(Duration::from_secs(60), again.closed())
        .await
        .unwrap();
    // Back in sight.
    let text = fake.write_live();
    resume.send(()).unwrap();
    text.send(LiveText::new("n", LiveStep::Began("More".into())))
        .await
        .unwrap();
    one.writes("More").await;
}

#[tokio::test(start_paused = true)]
async fn earlier_messages_belong_only_to_the_chosen_history_and_never_change_the_live_page() {
    let fake = FakeBackend::new("fake");
    let session = session("fake", CLAUDE);
    fake.upsert(session.clone());
    let host = host(&fake);
    let address = session.address.clone();
    for i in 0..PAGE + 70 {
        let mut entry = recorded(&format!("m{i}"), None, "A reply");
        entry.session = address.clone();
        fake.push(entry);
    }
    let mut chat = Chat::open(&host, &session, false).await;
    let latest = chat.until(|f| f.entries.len() == PAGE).await;
    assert!(latest.earlier);
    let ask = async |address: &Address, before: &str| {
        let (answer, page) = oneshot::channel();
        let request = Request::Earlier(address.clone(), before.to_owned(), answer);
        chat.requests.send(request).await.unwrap();
        page.await.unwrap()
    };
    assert!(ask(&Address::new("fake", "other").unwrap(), "m70")
        .await
        .is_none());
    assert!(ask(&address, "absent").await.is_none());
    let page = ask(&address, &latest.entries[0].id).await.unwrap();
    assert!(page.more);
    assert_eq!(page.entries[0].id, "m20");
    assert_eq!(page.entries.last().unwrap().id, "m69");
    let page = ask(&address, &page.entries[0].id).await.unwrap();
    assert!(!page.more);
    assert_eq!(page.entries.len(), 20);
    assert_eq!(chat.frames.borrow().entries, latest.entries);
    // One large record must not put every earlier message out of reach.
    for (id, text) in [("large", "👋".repeat(300_000)), ("after", "Done".into())] {
        let mut entry = recorded(id, None, &text);
        entry.session = address.clone();
        fake.push(entry);
    }
    let page = earlier(&host, &session, "after").await.unwrap();
    let preview = page.entries.last().unwrap();
    assert_eq!(preview.id, "large");
    assert!(preview.text.starts_with('👋'));
    assert!(preview.text.contains("shortened"));
    assert!(serde_json::to_vec(&page).unwrap().len() < 1024 * 1024);
    let page = earlier(&host, &session, "large").await.unwrap();
    assert_eq!(
        page.entries.last().unwrap().id,
        latest.entries.last().unwrap().id
    );
}

#[tokio::test(start_paused = true)]
async fn a_chat_can_miss_the_record_of_a_live_codex_answer_while_at_rest() {
    let fake = FakeBackend::new("codex");
    let session = session("codex", CLAUDE);
    fake.upsert(session.clone());
    let host = host(&fake);
    let text = fake.write_live();
    let mut chat = Chat::open(&host, &session, true).await;
    let reply = |id| LiveText::new(id, LiveStep::Began("Progress".into())).in_turn(Some("t"));
    text.send(reply("first")).await.unwrap();
    chat.writes("Progress").await;
    let (wake, rest) = oneshot::channel();
    chat.requests.send(Request::Suspend(rest)).await.unwrap();
    tokio::time::timeout(Duration::from_secs(60), text.closed())
        .await
        .unwrap();
    host.writing.change(&session.address, |messages| {
        messages[0].last -= 6 * 3_600_000;
    });
    // Even the extra read for text has moved past the first reply.
    let at = (OffsetDateTime::now_utc() - Duration::from_secs(30))
        .format(&Rfc3339)
        .unwrap();
    for i in 0..=PAGE {
        let id = if i == 0 {
            "first".into()
        } else {
            format!("m{i}")
        };
        let mut entry = recorded(&id, Some("t"), "Progress");
        entry.session = session.address.clone();
        entry.at = Some(at.clone());
        fake.push(entry);
    }
    let again = fake.write_live();
    wake.send(()).unwrap();
    let frame = chat.until(|f| f.entries.len() == PAGE).await;
    assert!(frame.entries.iter().all(|e| e.id != "first"));
    assert!(frame.writing.is_empty());
    // On rejoining, Codex can send the same item again before the next
    // one. Only the new ID is a new answer, even with identical words.
    again.send(reply("first")).await.unwrap();
    again.send(reply("next")).await.unwrap();
    let frame = chat
        .until(|f| {
            assert!(f.writing.iter().all(|w| w.id != "first"));
            f.writing.iter().any(|w| w.id == "next")
        })
        .await;
    assert_eq!(frame.writing.len(), 1);
    assert_eq!(frame.writing[0].text, "Progress");
}

#[tokio::test(start_paused = true)]
async fn a_chat_that_rests_keeps_what_the_history_lacks() {
    let fake = FakeBackend::new("fake");
    let session = session("fake", CLAUDE);
    let other = self::session("fake", "0198c0de-0000-7000-8000-00000000abcd");
    fake.upsert(session.clone());
    fake.upsert(other.clone());
    let host = host(&fake);
    let send = async |text: &mpsc::Sender<LiveText>, step| {
        text.send(LiveText::new("m", step)).await.unwrap();
    };
    let long = Duration::from_secs(30);
    let text = fake.write_live();
    let mut chat = Chat::open(&host, &session, true).await;
    send(&text, LiveStep::Began("First part".into())).await;
    chat.writes("First part").await;
    // It is out of sight while another session has a chat and writes. The
    // answer is there on return, before the adapter says anything.
    let away = async |chat: &mut Chat, text: &mpsc::Sender<LiveText>, meanwhile: &dyn Fn()| {
        let (resume, paused) = oneshot::channel();
        chat.requests.send(Request::Suspend(paused)).await.unwrap();
        tokio::time::timeout(long, text.closed()).await.unwrap();
        let elsewhere = fake.write_live();
        let mut second = Chat::open(&host, &other, true).await;
        send(&elsewhere, LiveStep::Began("Elsewhere".into())).await;
        second.writes("Elsewhere").await;
        drop(second);
        tokio::time::timeout(long, elsewhere.closed())
            .await
            .unwrap();
        meanwhile();
        let text = fake.write_live();
        resume.send(()).unwrap();
        tokio::time::sleep(long).await;
        text
    };
    let shown = |chat: &Chat| {
        let writing = chat.frames.borrow().writing.clone();
        let writing = writing.into_iter().map(|w| (w.text, w.cut));
        writing.collect::<Vec<_>>()
    };
    let text = away(&mut chat, &text, &|| {}).await;
    assert_eq!(shown(&chat), [("First part".to_owned(), false)]);
    // It takes the place of what was there.
    send(&text, LiveStep::Began("First part and more".into())).await;
    tokio::time::sleep(long).await;
    assert_eq!(shown(&chat), [("First part and more".to_owned(), false)]);
    // The answer ends without a record. Nothing comes from the adapter then.
    let text = away(&mut chat, &text, &|| {}).await;
    send(&text, LiveStep::Ended).await;
    tokio::time::sleep(long).await;
    assert_eq!(shown(&chat), [("First part and more".to_owned(), false)]);
    let text = away(&mut chat, &text, &|| {}).await;
    assert_eq!(shown(&chat), [("First part and more".to_owned(), false)]);
    // What has a record now goes.
    let record = || {
        let author = Author::new(AuthorKind::Assistant, true);
        let whole = "First part and more. The end";
        let mut entry = Entry::new("m", session.address.clone(), author, whole);
        entry.role = Some(ConversationRole::Assistant);
        fake.push(entry);
    };
    away(&mut chat, &text, &record).await;
    assert!(shown(&chat).is_empty());
    assert_eq!(chat.frames.borrow().entries.len(), 1);
    drop(chat);
    tokio::time::sleep(long).await;
    drop(host.writing.follow(&other.address));
    let sessions = host.writing.sessions.lock().unwrap();
    assert!(
        !sessions.contains_key(&session.address),
        "a closed chat holds nothing"
    );
}

#[tokio::test]
async fn the_plugin_is_offered_while_the_installed_claude_code_accepts_it() {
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
    assert!(claude::ask(Some(&claude), &plugin).await);
    let asked = std::fs::read_to_string(dir.path().join("asked")).unwrap();
    assert_eq!(asked, format!("agents --json {}\n", plugin.display()));
    assert!(!there());
    let accepted = async || {
        answer("0");
        assert!(claude::ask(Some(&claude), &plugin).await);
        assert!(there());
    };
    accepted().await;
    let hooks = std::fs::read(plugin.join("hooks/hooks.json")).unwrap();
    let hooks: serde_json::Value = serde_json::from_slice(&hooks).unwrap();
    let hooks = hooks["hooks"].as_object().unwrap();
    // Every version that reads the variable knows this event. An unknown one
    // could open a dialog at the start.
    assert_eq!(hooks.keys().collect::<Vec<_>>(), ["MessageDisplay"]);
    answer("1");
    assert!(claude::ask(Some(&claude), &plugin).await);
    assert!(!plugin.exists());
    accepted().await;
    // Claude Code is not installed any more.
    assert!(claude::ask(None, &plugin).await);
    assert!(!plugin.exists());
    accepted().await;
    // Without the lock an answer could be older than another one.
    std::fs::remove_file(plugin.with_extension("lock")).unwrap();
    std::fs::create_dir(plugin.with_extension("lock")).unwrap();
    answer("0");
    assert!(!claude::ask(Some(&claude), &plugin).await);
    assert!(!plugin.exists());
    std::fs::remove_dir(plugin.with_extension("lock")).unwrap();
    let other = dir.path().join("other");
    std::fs::write(&other, "mine").unwrap();
    std::os::unix::fs::symlink(&other, plugin.with_extension("lock")).unwrap();
    assert!(!claude::ask(Some(&claude), &plugin).await);
    assert!(!plugin.exists());
    assert_eq!(std::fs::read(&other).unwrap(), b"mine");
    std::fs::remove_file(plugin.with_extension("lock")).unwrap();
    accepted().await;
    // It cannot be asked, so nobody knows.
    let broken = dir.path().join("broken");
    std::fs::write(&broken, "").unwrap();
    assert!(!claude::ask(Some(&broken), &plugin).await);
    assert!(!plugin.exists());
}

#[tokio::test]
async fn a_late_yes_does_not_undo_a_newer_no() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = dir.path().join("claude-plugin");
    let host = |name: &str, script: &str| {
        let home = dir.path().join(name);
        std::fs::create_dir(&home).unwrap();
        stand_in(&home, script)
    };
    let slow = host("slow", r#"touch "$here/../asked"; sleep 0.5; exit 0"#);
    let refuses = host("refuses", "exit 1");
    let later = async {
        while !dir.path().join("asked").exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        claude::ask(Some(&refuses), &plugin).await;
    };
    tokio::join!(claude::ask(Some(&slow), &plugin), later);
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
    // Joined in the middle of a message, after its first text.
    let joined = json!({"assistantMessageID":"msg_0","ordinal":1});
    let events = [
        event("ses_other", "session.text.delta", delta("not here")),
        event(SESSION, "session.text.started", joined),
        event(SESSION, "session.text.started", json!({"ordinal":0})),
        event(SESSION, "session.text.delta", delta("One\ntwo")),
        event(SESSION, "session.text.ended", json!({"text":"One\ntwo"})),
        event(SESSION, "session.text.started", json!({"ordinal":1})),
        event(SESSION, "session.text.delta", delta("three")),
        event(SESSION, "session.text.ended", json!({"text":"three"})),
    ]
    .concat();
    let service = tokio::spawn(async move {
        let path = format!("/api/session/{SESSION}/message?limit=100&order=asc");
        let records = json!({"data":[
            {"id":"msg_old","type":"user","text":"Earlier"},
            {"id":"msg_1","type":"assistant","time":{"completed":1000},
              "content":[{"type":"text","text":"One\ntwo\nthree"}]}
        ]})
        .to_string();
        for stream in ["/api/info", "/api/event", "/api/info", &path] {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut request = vec![0; 4096];
            let read = client.read(&mut request).await.unwrap();
            let request = String::from_utf8_lossy(&request[..read]).into_owned();
            assert!(request.starts_with(&format!("GET {stream} ")), "{request}");
            let (kind, body) = match stream {
                "/api/info" => ("application/json", r#"{"pid":1,"version":"2.0.29"}"#),
                _ if stream == path => ("application/json", &*records),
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
    assert!(steps.recv().await.unwrap() == LiveText::new("msg_0", text("")));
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
    let page = backend.earlier(&session, "msg_1", 10).await.unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].text, "Earlier");
    service.await.unwrap();
}

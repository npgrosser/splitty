use super::*;

/// How long a host may take to end before its process does.
const END: Duration = Duration::from_secs(2);

pub async fn serve_stdio() -> io::Result<()> {
    let hub = Hub::start();
    let gone = hub.gone();
    let result = serve(tokio::io::stdin(), tokio::io::stdout(), hub).await;
    let _ = timeout(END, gone).await;
    result
}

enum Subscription {
    Panel {
        requests: mpsc::Sender<Request>,
        facts: watch::Sender<Option<Facts>>,
        held: watch::Sender<BTreeSet<String>>,
        resume: Option<oneshot::Sender<()>>,
        serial: u64,
    },
    Index(watch::Sender<Query>),
}

type Downstream = mpsc::Sender<(u64, Output)>;

async fn snapshots<T: Send + Sync + 'static>(
    id: u64,
    mut updates: watch::Receiver<Arc<T>>,
    output: fn(Arc<T>) -> Output,
    tx: Downstream,
) -> io::Result<u64> {
    while updates.changed().await.is_ok() {
        let value = updates.borrow_and_update().clone();
        tx.send((id, output(value))).await.map_err(|_| invalid())?;
    }
    Ok(id)
}

/// Frames without what the desktop has of them.
async fn frames(
    id: u64,
    mut updates: watch::Receiver<Arc<Frame>>,
    mut held: watch::Receiver<BTreeSet<String>>,
    tx: Downstream,
) -> io::Result<u64> {
    let mut left_out = Vec::new();
    let mut listens = true;
    // None until the desktop has a frame. It starts every connection with one.
    let mut sent: Option<Arc<Frame>> = None;
    loop {
        let news = tokio::select! {
            result = updates.changed() => match result {
                Ok(()) => true,
                Err(_) => return Ok(id),
            },
            result = held.changed(), if listens => {
                listens = result.is_ok();
                false
            }
        };
        let held = held.borrow_and_update().clone();
        // It may have dropped one while a frame without it was on its way.
        if !news && left_out.iter().all(|key| held.contains(key)) {
            continue;
        }
        let mut frame = updates.borrow_and_update().clone();
        let last = sent.replace(frame.clone());
        let written = last.and_then(|last| shared::written(last, &frame));
        let output = if let Some(news) = written {
            Output::Writing(news)
        } else {
            left_out = shared::leave_out(&mut frame, &held);
            Output::Frame(frame)
        };
        tx.send((id, output)).await.map_err(|_| invalid())?;
    }
}

async fn serve(
    mut reader: impl AsyncRead + Unpin + Send + 'static,
    mut writer: impl AsyncWrite + Unpin,
    hub: Hub,
) -> io::Result<()> {
    handshake(&mut reader, &mut writer).await?;
    let (tx, queue) = mpsc::channel(4);
    tokio::select! {
        result = write(writer, queue) => result,
        result = serve_routes(hub, tx, Incoming::Pipe(Box::new(reader))) => result,
    }
}

/// A host bridge forwards *only* commands authorized for attached terminals.
/// The bounded channels isolate the native carrier from adapter backpressure.
pub struct RemoteBridge {
    commands: mpsc::Sender<(u64, Input)>,
    events: mpsc::Receiver<(u64, Output)>,
    worker: JoinSet<io::Result<()>>,
    gone: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>,
}

impl RemoteBridge {
    pub fn start() -> Self {
        let (commands, rx) = mpsc::channel(16);
        let (tx, events) = mpsc::channel(4);
        let hub = Hub::start_carrier();
        let gone = Box::pin(hub.gone());
        let mut worker = JoinSet::new();
        worker.spawn(serve_routes(hub, tx, Incoming::Carrier(rx)));
        Self {
            commands,
            events,
            worker,
            gone,
        }
    }

    /// End the host. For the end of the process, see [`Hub::gone`].
    pub async fn finish(self) {
        drop(self.worker);
        let _ = timeout(END, self.gone).await;
    }

    pub fn command(&self, route: u64, input: Input) -> io::Result<()> {
        self.commands
            .try_send((route, input))
            .map_err(|_| invalid())
    }

    pub async fn recv(&mut self) -> Option<(u64, Output)> {
        self.events.recv().await
    }
}

async fn serve_routes(
    hub: Hub,
    tx: Downstream,
    mut receive: Incoming<(u64, Input)>,
) -> io::Result<()> {
    let mut tasks = JoinSet::new();
    let mut routes = HashMap::new();
    let mut highest = 0;
    loop {
        let incoming = receive.recv();
        tokio::pin!(incoming);
        let (id, command) = loop {
            tokio::select! {
                message = &mut incoming => match message? {
                    Some(message) => break message,
                    None => return Ok(()),
                },
                Some(done) = tasks.join_next(), if !tasks.is_empty() => {
                    let closed = done.map_err(|_| invalid())??;
                    if routes.contains_key(&closed) { return Err(invalid()); }
                }
            }
        };
        // Include pending acknowledgements and watches still winding down.
        if tasks.len() >= 3 * MAX_ROUTES {
            return Err(invalid());
        }
        let can_open = id > highest && routes.len() < MAX_ROUTES;
        match (routes.get_mut(&id), command) {
            (None, open) if can_open => {
                highest = id;
                let route = match open {
                    Input::Open(shell) => {
                        let panel = hub.connect(shell);
                        let (held, holds) = watch::channel(BTreeSet::new());
                        tasks.spawn(frames(id, panel.frames, holds, tx.clone()));
                        Subscription::Panel {
                            requests: panel.requests,
                            facts: panel.facts,
                            held,
                            resume: None,
                            serial: 0,
                        }
                    }
                    Input::Index(query) => {
                        let (query, results) = hub.index(query);
                        tasks.spawn(snapshots(id, results, Output::Index, tx.clone()));
                        Subscription::Index(query)
                    }
                    _ => return Err(invalid()),
                };
                routes.insert(id, route);
            }
            (Some(_), Input::Close) => {
                routes.remove(&id);
            }
            (Some(Subscription::Index(query)), Input::Index(update)) => {
                query.send(update).map_err(|_| invalid())?;
            }
            (Some(Subscription::Panel { facts, held, .. }), Input::Observe(mut report)) => {
                // No news about the terminal, so the panel does not look again.
                held.send_replace(std::mem::take(&mut report.held));
                facts.send_if_modified(|old| {
                    let news = old.as_ref() != Some(&report);
                    if news {
                        *old = Some(report);
                    }
                    news
                });
            }
            (
                Some(Subscription::Panel {
                    requests,
                    resume,
                    serial,
                    ..
                }),
                command,
            ) => {
                if let Some(signal) = resume.take() {
                    if !matches!(command, Input::Resume) {
                        return Err(invalid());
                    }
                    signal.send(()).map_err(|_| invalid())?;
                    continue;
                }
                let request = match command {
                    Input::Choose(address) => Request::Choose(address),
                    Input::Details(show) => Request::Details(show),
                    Input::Picture(seq, entry, key) => {
                        let (answer, result) = oneshot::channel();
                        let tx = tx.clone();
                        tasks.spawn(async move {
                            let picture = result.await.ok().flatten();
                            tx.send((id, Output::Picture(seq, picture)))
                                .await
                                .map_err(|_| invalid())?;
                            Ok(0)
                        });
                        // A busy panel answers with no picture, and keeps room
                        // for requests that must not get lost.
                        if requests.capacity() > ESSENTIAL {
                            let _ = requests.try_send(Request::Picture(entry, key, answer));
                        }
                        continue;
                    }
                    Input::Shell(seq, shell) => {
                        let (answer, result) = oneshot::channel();
                        let tx = tx.clone();
                        tasks.spawn(async move {
                            let output = result.await.ok().flatten();
                            tx.send((id, Output::Shell(seq, output)))
                                .await
                                .map_err(|_| invalid())?;
                            Ok(0)
                        });
                        if requests.capacity() > ESSENTIAL {
                            let _ = requests.try_send(Request::Shell(shell, answer));
                        }
                        continue;
                    }
                    Input::Earlier(seq, address, before) => {
                        let (answer, result) = oneshot::channel();
                        let tx = tx.clone();
                        tasks.spawn(async move {
                            let page = result.await.ok().flatten();
                            tx.send((id, Output::Earlier(seq, page)))
                                .await
                                .map_err(|_| invalid())?;
                            Ok(0)
                        });
                        if requests.capacity() > ESSENTIAL {
                            let _ = requests.try_send(Request::Earlier(address, before, answer));
                        }
                        continue;
                    }
                    Input::Limits(refresh) => {
                        if requests.capacity() > ESSENTIAL {
                            let _ = requests.try_send(Request::Limits(refresh));
                        }
                        continue;
                    }
                    Input::Suspend => {
                        let (signal, paused) = oneshot::channel();
                        *resume = Some(signal);
                        Request::Suspend(paused)
                    }
                    Input::Send(seq, ..) | Input::SetModel(seq, ..) if seq > *serial => {
                        *serial = seq;
                        let (ack, result) = oneshot::channel::<Result<(), &'static str>>();
                        let tx = tx.clone();
                        tasks.spawn(async move {
                            let outcome =
                                result.await.map_err(|_| invalid())?.map_err(str::to_owned);
                            tx.send((id, Output::Ack(seq, outcome)))
                                .await
                                .map_err(|_| invalid())?;
                            Ok(0)
                        });
                        match command {
                            Input::Send(_, target, text) => Request::Send(target, text, ack),
                            Input::SetModel(_, target, pair) => {
                                Request::SetModel(target, pair, ack)
                            }
                            _ => unreachable!(),
                        }
                    }
                    _ => return Err(invalid()),
                };
                requests.try_send(request).map_err(|_| invalid())?;
            }
            _ => return Err(invalid()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn what_the_desktop_has_does_not_travel_again() {
        let output = "line\n".repeat(100);
        let address: agentctl_protocol::Address = "claude:one".parse().unwrap();
        let tool = |id: &str, output: &str| {
            use agentctl_protocol::{Activity, ActivityKind, ActivityStatus};
            let (kind, status) = (ActivityKind::ToolCall, ActivityStatus::Completed);
            Activity::new(id, address.clone(), kind, status, "Bash").with_detail(output)
        };
        let frame = |keys: &[&str], output: &str| {
            let thumbnail = |key: &&str| Thumbnail {
                paste_number: None,
                entry: "e".into(),
                key: key.to_string(),
                width: 1,
                height: 1,
                full: None,
                pixels: String::new(),
                file: Some(Picture::new(b"file")),
            };
            Arc::new(Frame {
                thumbnails: keys.iter().map(thumbnail).map(Arc::new).collect(),
                tools: vec![tool("t", output), tool("short", "ok")],
                ..Frame::default()
            })
        };
        // Host and desktop with what goes from one to the other.
        let (updates, rx) = watch::channel(Arc::new(Frame::default()));
        let (held, holds) = watch::channel(BTreeSet::new());
        let (tx, mut sent) = mpsc::channel(4);
        let task = tokio::spawn(frames(1, rx, holds, tx));
        let mut desktop = Arc::new(Frame::default());
        let next = async |sent: &mut mpsc::Receiver<(u64, Output)>, last: &mut Arc<Frame>| {
            let Some((1, Output::Frame(mut frame))) = sent.recv().await else {
                panic!("expected a frame")
            };
            let size = serde_json::to_vec(&frame).unwrap().len();
            shared::fill_in(&mut frame, last);
            *last = frame;
            size
        };
        let full = |frame: &Frame, output: &str| {
            assert!(frame.thumbnails.iter().all(|t| t.file().is_some()));
            assert_eq!(frame.tools[0].detail.as_deref(), Some(output));
            assert_eq!(frame.tools[1].detail.as_deref(), Some("ok"));
        };
        updates.send_replace(frame(&["a"], &output));
        let whole = next(&mut sent, &mut desktop).await;
        full(&desktop, &output);
        held.send_replace(shared::holds(&desktop));
        updates.send_replace(frame(&["a", "b"], &output));
        assert!(next(&mut sent, &mut desktop).await + 400 < whole);
        full(&desktop, &output);
        assert_eq!(desktop.thumbnails.len(), 2);
        // Nothing is missing there, so nothing follows.
        held.send_replace(shared::holds(&desktop));
        tokio::task::yield_now().await;
        assert!(sent.try_recv().is_err());

        // An output that goes on is a new one.
        let longer = format!("{output}done");
        updates.send_replace(frame(&["a", "b"], &longer));
        next(&mut sent, &mut desktop).await;
        full(&desktop, &longer);

        // Nothing is left out where it could not be told apart.
        let mut sent_twins = Arc::new(Frame {
            tools: vec![tool("twin", "ok"), tool("twin", &output)],
            ..Frame::default()
        });
        assert!(shared::leave_out(&mut sent_twins, &shared::holds(&desktop)).is_empty());
        assert!(sent_twins.tool_keys.is_empty());

        // A desktop that lost everything gets everything.
        desktop = Arc::new(Frame::default());
        held.send_replace(shared::holds(&desktop));
        next(&mut sent, &mut desktop).await;
        full(&desktop, &longer);
        assert!(*updates.borrow() == frame(&["a", "b"], &longer));
        drop(updates);
        assert_eq!(task.await.unwrap().unwrap(), 1);
    }

    #[tokio::test]
    async fn only_new_text_travels_while_an_answer_grows() {
        timeout(Duration::from_secs(3), async {
            let address: agentctl_protocol::Address = "claude:one".parse().unwrap();
            let entry = |text: &str| {
                use agentctl_protocol::{Author, AuthorKind};
                let author = Author::new(AuthorKind::Assistant, true);
                Entry::new("e", address.clone(), author, text)
            };
            let writing = |id: &str, text: &str| Writing {
                id: id.into(),
                text: text.into(),
                cut: false,
            };
            let frame = |entries: &[Entry], writing: &[Writing]| {
                Arc::new(Frame {
                    entries: entries.to_vec(),
                    writing: writing.to_vec(),
                    ..Frame::default()
                })
            };
            let history = [entry(&"earlier ".repeat(500))];
            // As it goes over the wire, then as the desktop shows it.
            let (updates, rx) = watch::channel(Arc::new(Frame::default()));
            let (_held, holds) = watch::channel(BTreeSet::new());
            let (tx, mut sent) = mpsc::channel(4);
            tokio::spawn(frames(1, rx, holds, tx));
            let mut desktop = Arc::new(Frame::default());
            let mut update = async |frame: Arc<Frame>| {
                updates.send_replace(frame.clone());
                let (_, output) = sent.recv().await.unwrap();
                let size = serde_json::to_vec(&output).unwrap().len();
                desktop = match output {
                    Output::Frame(frame) => frame,
                    Output::Writing(news) => shared::write_on(&desktop, news).unwrap(),
                    _ => panic!("expected an update"),
                };
                assert!(desktop == frame);
                size
            };
            assert!(update(frame(&history, &[])).await > 4000);
            let mut text = String::new();
            for word in ["Grüße, ", "größer ", "wächst ", "der Text."] {
                text.push_str(word);
                assert!(update(frame(&history, &[writing("a", &text)])).await < 100);
            }
            // A front that changes sends the whole text again. Another one begins.
            let late = "Zuerst: ".to_owned() + &text;
            assert!(update(frame(&history, &[writing("a", &late)])).await < 150);
            // A desktop that connects now gets everything at once.
            let (_, holds) = watch::channel(BTreeSet::new());
            let (tx, mut first) = mpsc::channel(4);
            let shown = frame(&history, &[writing("a", &late)]);
            let (again, rx) = watch::channel(Arc::new(Frame::default()));
            tokio::spawn(frames(2, rx, holds, tx));
            again.send_replace(shown.clone());
            let Some((2, Output::Frame(start))) = first.recv().await else {
                panic!("expected a frame")
            };
            assert!(start == shown);
            let two = [writing("a", &late), writing("b", "Und")];
            assert!(update(frame(&history, &two)).await < 150);
            // The history takes over in one update.
            let history = [history[0].clone(), entry(&late)];
            assert!(update(frame(&history, &two[1..])).await > 4000);
            assert!(update(frame(&history, &[])).await < 100);
            // An update that was lost shows, and a repeated one does no harm.
            let one = frame(&[], &[writing("a", "One")]);
            let two = frame(&[], &[writing("a", "One, two")]);
            let three = frame(&[], &[writing("a", "One, two, three")]);
            let ready = |frame: &Arc<Frame>| {
                Arc::new(Frame {
                    ready: true,
                    ..(**frame).clone()
                })
            };
            let [one, two, three] = [&one, &two, &three].map(ready);
            let second = || shared::written(one.clone(), &two).unwrap();
            let third = shared::written(two.clone(), &three).unwrap();
            let unique = Arc::new((*one).clone());
            assert!(shared::written(unique, &two).unwrap() == second());
            assert!(shared::write_on(&one, second()).unwrap() == two);
            assert!(shared::write_on(&two, second()).unwrap() == two);
            assert!(shared::write_on(&one, third).is_none());
            // Nothing continues what another connection has shown, even if the
            // text is the same.
            for news in [second(), vec![(0, writing("a", "One"))]] {
                assert!(shared::write_on(&Frame::default(), news).is_none());
            }
        })
        .await
        .unwrap();
    }

    #[test]
    fn oversized_optional_media_drops_only_from_outbound_copy() {
        let mut frame = Frame::default();
        let legacy = serde_json::to_value(&frame).unwrap();
        assert!(legacy.get("subagent_results").is_none());
        assert!(legacy.get("chat_events").is_none());
        let mut future = legacy.clone();
        future["chat_events"] =
            serde_json::json!([{"id":"one","at":"2026-01-02T18:00:00Z","kind":"newer"}]);
        let future: Frame = serde_json::from_value(future).unwrap();
        assert_eq!(future.chat_events[0].kind, ChatEventKind::Unknown);
        frame.chat_events = future.chat_events;
        assert!(serde_json::from_value::<Frame>(legacy)
            .unwrap()
            .subagent_results
            .is_empty());
        frame.subagent_results.push(SubagentResult {
            id: "1".into(),
            name: "Review".into(),
            agent: "claude:one/subagent/a123".parse().unwrap(),
            at: "2026-01-01T10:00:00Z".into(),
            outcome: Outcome::Completed,
            duration_ms: None,
        });
        frame.thumbnails.push(Arc::new(Thumbnail {
            paste_number: None,
            entry: "prompt".into(),
            key: "test".into(),
            width: 1,
            height: 1,
            full: None,
            pixels: "AAAAAA==".into(),
            file: None,
        }));
        let original = Arc::new(frame);
        let mut output = (1_u64, Output::Frame(original.clone()));
        assert!(output.reduce());
        assert!(output.reduce());
        assert!(output.reduce());
        assert!(!output.reduce());
        assert_eq!(original.chat_events.len(), 1);
        assert_eq!(original.subagent_results.len(), 1);
        assert_eq!(original.thumbnails.len(), 1);
    }

    fn pair() -> (
        Hub,
        mpsc::Receiver<Subscriber>,
        tokio::task::JoinHandle<io::Result<()>>,
    ) {
        let (a, b) = tokio::io::duplex(64);
        let (read_a, write_a) = tokio::io::split(a);
        let (read_b, write_b) = tokio::io::split(b);
        let (tx, rx) = mpsc::channel(16);
        let (host, subscribers) = mpsc::channel(16);
        tokio::spawn(desktop(read_a, write_a, rx));
        let gone = watch::channel(()).1;
        let server = tokio::spawn(serve(read_b, write_b, Hub(host, gone.clone())));
        (Hub(tx, gone), subscribers, server)
    }

    fn titled(title: &str) -> Facts {
        Facts {
            title: Some(title.into()),
            ..Facts::default()
        }
    }

    fn limits(used: u8) -> Limits {
        Limits {
            plan: Some("pro".into()),
            windows: vec![LimitWindow {
                minutes: Some(300),
                used,
                ..Default::default()
            }],
            at: Some(1_766_600_000),
            ..Default::default()
        }
    }

    fn target() -> Target {
        Target::manual(Address::new("fake", "a08d586d-bfda-57f4-b650-d812b66cf95f").unwrap())
    }

    #[tokio::test]
    async fn panel_and_index_share_one_stream_and_close_independently() {
        timeout(Duration::from_secs(3), async {
            let (hub, mut host, server) = pair();
            let Connection {
                requests: tx,
                facts,
                mut frames,
            } = hub.connect(Some(42));
            let (query, mut results) = hub.index(Query::default());
            let Some(Subscriber::Panel(mut client)) = host.recv().await else {
                panic!()
            };
            assert_eq!(client.shell, Some(42));
            let Some(Subscriber::Index(mut queries, output)) = host.recv().await else {
                panic!()
            };
            client.frames.send_replace(Arc::new(Frame {
                target: Some(target()),
                limits: Some(limits(6)),
                ..Default::default()
            }));
            frames.changed().await.unwrap();
            assert_eq!(frames.borrow().target, Some(target()));
            assert_eq!(frames.borrow().limits, Some(limits(6)));
            // An unadvertised input could end a whole legacy stream.
            let ask = || {
                let (answer, page) = oneshot::channel();
                tx.try_send(Request::Earlier(target().address, "first".into(), answer))
                    .unwrap();
                page
            };
            assert!(ask().await.unwrap().is_none());
            client
                .frames
                .send_modify(|f| Arc::make_mut(f).earlier = true);
            frames.wait_for(|f| f.earlier).await.unwrap();
            let page = ask();
            let Some(Request::Earlier(address, before, answer)) = client.requests.recv().await
            else {
                panic!()
            };
            assert_eq!(address, target().address);
            assert_eq!(before, "first");
            let earlier = Earlier {
                entries: vec![Entry::new(
                    "older",
                    address,
                    Author::new(AuthorKind::Assistant, true),
                    "Previous answer",
                )],
                more: true,
            };
            answer.send(Some(earlier.clone())).unwrap();
            assert_eq!(page.await.unwrap().unwrap(), earlier);
            assert!(frames.borrow().entries.is_empty());
            for refresh in [false, true] {
                tx.send(Request::Limits(refresh)).await.unwrap();
                let request = client.requests.recv().await;
                assert!(matches!(request, Some(Request::Limits(r)) if r == refresh));
            }
            // Reports wait until the host announces them, then only the
            // newest one crosses.
            for title in ["one", "two", "three"] {
                facts.send_replace(Some(titled(title)));
            }
            client.frames.send_replace(Arc::new(Frame {
                shown: Some(Shown::Unclear),
                ..Default::default()
            }));
            client.facts.changed().await.unwrap();
            assert_eq!(*client.facts.borrow_and_update(), Some(titled("three")));
            facts.send_replace(Some(titled("four")));
            client.facts.changed().await.unwrap();
            assert_eq!(*client.facts.borrow(), Some(titled("four")));
            frames.borrow_and_update();
            for text in ["One ", "One two"] {
                client.frames.send_modify(|frame| {
                    let writing = Writing {
                        id: "a".into(),
                        text: text.into(),
                        cut: true,
                    };
                    Arc::make_mut(frame).writing = vec![writing];
                });
                frames.changed().await.unwrap();
                assert!(*frames.borrow_and_update() == *client.frames.borrow());
            }
            let (resume, paused) = oneshot::channel();
            tx.send(Request::Suspend(paused)).await.unwrap();
            let Some(Request::Suspend(signal)) = client.requests.recv().await else {
                panic!()
            };
            resume.send(()).unwrap();
            signal.await.unwrap();
            let pair = ModelChange {
                model: "sample".into(),
                effort: "medium".into(),
            };
            let (ack, result) = oneshot::channel();
            tx.send(Request::SetModel(target(), pair.clone(), ack))
                .await
                .unwrap();
            let Some(Request::SetModel(to, requested, answer)) = client.requests.recv().await
            else {
                panic!()
            };
            assert_eq!(to, target());
            assert_eq!(requested, pair);
            answer.send(Err("host diagnostic")).unwrap();
            assert_eq!(
                result.await.unwrap(),
                Err("Model change uncertain. Check /status before trying again.")
            );
            let (ack, result) = oneshot::channel();
            tx.send(Request::Send(target(), "one\ntwo".into(), ack))
                .await
                .unwrap();
            let Some(Request::Send(to, text, answer)) = client.requests.recv().await else {
                panic!()
            };
            assert_eq!(to, target());
            assert_eq!(text, "one\ntwo");
            answer.send(Ok(())).unwrap();
            result.await.unwrap().unwrap();
            // Pictures answer in any order, also between other requests.
            let wanted = |key: &str| {
                let (answer, picture) = oneshot::channel();
                (
                    Request::Picture("entry".into(), key.into(), answer),
                    picture,
                )
            };
            let (first, one) = wanted("one");
            let (second, two) = wanted("two");
            tx.send(first).await.unwrap();
            tx.send(second).await.unwrap();
            let mut answers = Vec::new();
            for expected in ["one", "two"] {
                let Some(Request::Picture(entry, key, answer)) = client.requests.recv().await
                else {
                    panic!()
                };
                assert_eq!((&*entry, &*key), ("entry", expected));
                answers.push(answer);
            }
            let answer = answers.pop().unwrap();
            assert!(answer.send(Some(Picture::new(b"full"))).is_ok());
            assert_eq!(two.await.unwrap().unwrap().bytes().unwrap(), b"full");
            drop(answers);
            assert!(one.await.unwrap().is_none(), "the host has it no longer");
            let (answer, printed_there) = oneshot::channel();
            tx.send(Request::Shell("task1".into(), answer))
                .await
                .unwrap();
            let Some(Request::Shell(shell, answer)) = client.requests.recv().await else {
                panic!()
            };
            assert_eq!(shell, "task1");
            let printed = ShellOutput {
                text: "ready".into(),
                cut: true,
            };
            answer.send(Some(printed.clone())).unwrap();
            assert_eq!(printed_there.await.unwrap(), Some(printed));
            // Impatient clicks on a busy panel end no connection.
            let mut pictures = Vec::new();
            for _ in 0..12 {
                let (request, picture) = wanted("again");
                tx.send(request).await.unwrap();
                tx.send(Request::Limits(true)).await.unwrap();
                pictures.push(picture);
            }
            assert!(pictures.pop().unwrap().await.unwrap().is_none());
            for _ in 0..ESSENTIAL {
                tx.send(Request::Details(true)).await.unwrap();
            }
            let mut details = 0;
            while details < ESSENTIAL {
                match client.requests.recv().await.unwrap() {
                    Request::Details(_) => details += 1,
                    Request::Picture(..) | Request::Limits(_) => {}
                    _ => panic!("nothing else was asked for"),
                }
            }
            drop(frames);
            assert!(client.requests.recv().await.is_none());
            drop(client);
            query.send_modify(|q| q.open = true);
            queries.changed().await.unwrap();
            assert!(queries.borrow().open);
            output.send_replace(Arc::new(Index {
                ready: true,
                ..Default::default()
            }));
            results.changed().await.unwrap();
            assert!(results.borrow().ready);
            drop(results);
            assert!(queries.changed().await.is_err());
            drop(hub);
            let _ = server.await.unwrap();
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn the_limits_of_two_hosts_stay_apart() {
        let mut chats = Vec::new();
        for used in [6, 90] {
            let (hub, mut host, server) = pair();
            let chat = hub.connect(None);
            let Some(Subscriber::Panel(client)) = host.recv().await else {
                panic!()
            };
            client.frames.send_replace(Arc::new(Frame {
                limits: Some(limits(used)),
                ..Default::default()
            }));
            chats.push((used, chat, (hub, host, client, server)));
        }
        for (used, chat, _host) in &mut chats {
            chat.frames.changed().await.unwrap();
            assert_eq!(chat.frames.borrow().limits, Some(limits(*used)));
        }
    }

    #[tokio::test]
    async fn lost_ack_closes_route_without_retry() {
        timeout(Duration::from_secs(3), async {
            let (hub, mut host, server) = pair();
            let Connection {
                requests: tx,
                mut frames,
                facts: _facts,
            } = hub.connect(None);
            let Some(Subscriber::Panel(mut client)) = host.recv().await else {
                panic!()
            };
            let (ack, result) = oneshot::channel();
            tx.send(Request::Send(target(), "once".into(), ack))
                .await
                .unwrap();
            let Some(Request::Send(_, _, _pending)) = client.requests.recv().await else {
                panic!()
            };
            server.abort();
            assert!(result.await.is_err());
            assert!(frames.changed().await.is_err());
            assert!(client.requests.recv().await.is_none());
            assert!(tx.is_closed());
            assert!(host.recv().await.is_none());
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn remote_ends_a_revoked_panel_and_never_resends_on_disconnect() {
        use serde_json::json;
        timeout(Duration::from_secs(3), async {
            let (out, mut controls) = mpsc::channel(8);
            let (hub, remote) =
                Hub::start_remote(move |command| out.try_send(command).map_err(|_| invalid()));
            let Connection {
                requests: tx,
                facts,
                mut frames,
            } = hub.connect(Some(24));
            let Connection {
                requests: other,
                frames: mut other_frames,
                facts: other_facts,
            } = hub.connect(Some(19));
            // Not a word to a host that has not announced it.
            facts.send_replace(Some(titled("early")));
            other_facts.send_replace(Some(titled("legacy")));
            assert_eq!(
                controls.recv().await.unwrap(),
                json!({"type":"agent.control","route":1,"input":{"Open":24}})
            );
            assert_eq!(controls.recv().await.unwrap()["input"], json!({"Open":19}));
            remote
                .event(&json!({"type":"agent.event","route":1,"output":"Closed"}))
                .unwrap();
            assert!(frames.changed().await.is_err());
            tx.closed().await;
            assert_eq!(controls.recv().await.unwrap()["input"], "Close");
            let (too_big, rejected) = oneshot::channel();
            other
                .send(Request::Send(target(), "x".repeat(256 * 1024), too_big))
                .await
                .unwrap();
            assert_eq!(
                rejected.await.unwrap(),
                Err("Message too large. Nothing sent.")
            );
            let (ack, result) = oneshot::channel();
            other
                .send(Request::Send(target(), "once".into(), ack))
                .await
                .unwrap();
            let request = controls.recv().await.unwrap();
            assert_eq!(request["route"], 2);
            assert_eq!(request["input"]["Send"][2], "once");
            drop(remote);
            assert!(result.await.is_err());
            assert!(other_frames.changed().await.is_err());
            assert!(controls.recv().await.is_none());
            assert!(hub.connect(Some(19)).requests.is_closed());
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn large_texts_leave_a_remote_report_before_it_ends_the_connection() {
        timeout(Duration::from_secs(3), async {
            let (out, mut controls) = mpsc::channel(8);
            let (hub, _remote) =
                Hub::start_remote(move |command| out.try_send(command).map_err(|_| invalid()));
            let mut query = Query::default();
            for (route, size) in [("a", 90), ("b", 150), ("c", 100)] {
                let mut facts = titled(route);
                facts.screen = Some("x".repeat(size * 1024));
                query.facts.insert(route.into(), facts);
            }
            let (queries, _results) = hub.index(query.clone());
            let sent = controls.recv().await.unwrap()["input"]["Index"]["facts"].clone();
            let texts = ["a", "b", "c"].map(|route| sent[route]["screen"].is_string());
            assert_eq!(texts, [true, false, true]);
            assert_eq!(sent["b"]["title"], "b");
            query.facts.clear();
            queries.send_replace(query);
            assert!(controls.recv().await.is_some(), "the stream goes on");
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn rejects_wrong_version_and_oversize_before_body() {
        let mut wrong = b"SPLTAG00".as_slice();
        assert!(handshake(&mut wrong, &mut tokio::io::sink()).await.is_err());
        let bytes = (LIMIT as u32 + 1).to_be_bytes();
        assert!(
            matches!(read::<Input>(&mut bytes.as_slice()).await,Err(e) if e.kind()==io::ErrorKind::InvalidData)
        );
    }
}

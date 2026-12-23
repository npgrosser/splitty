use super::*;

pub async fn serve_stdio() -> io::Result<()> {
    serve(tokio::io::stdin(), tokio::io::stdout(), Hub::start()).await
}

enum Subscription {
    Panel {
        requests: mpsc::Sender<Request>,
        facts: watch::Sender<Option<Facts>>,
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
    _worker: JoinSet<io::Result<()>>,
}

impl RemoteBridge {
    pub fn start() -> Self {
        let (commands, rx) = mpsc::channel(16);
        let (tx, events) = mpsc::channel(4);
        let mut worker = JoinSet::new();
        worker.spawn(
            async move { serve_routes(Hub::start_carrier(), tx, Incoming::Carrier(rx)).await },
        );
        Self {
            commands,
            events,
            _worker: worker,
        }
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
                        tasks.spawn(snapshots(id, panel.frames, Output::Frame, tx.clone()));
                        Subscription::Panel {
                            requests: panel.requests,
                            facts: panel.facts,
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
            (Some(Subscription::Panel { facts, .. }), Input::Observe(report)) => {
                facts.send_replace(Some(report));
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

    #[test]
    fn oversized_optional_media_drops_only_from_outbound_copy() {
        let mut frame = Frame::default();
        frame.thumbnails.push(Arc::new(Thumbnail {
            paste_number: None,
            entry: "prompt".into(),
            key: "test".into(),
            width: 1,
            height: 1,
            full: None,
            pixels: "AAAAAA==".into(),
        }));
        let original = Arc::new(frame);
        let mut output = (1_u64, Output::Frame(original.clone()));
        assert!(output.reduce());
        assert!(!output.reduce());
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
        let server = tokio::spawn(serve(read_b, write_b, Hub(host)));
        (Hub(tx), subscribers, server)
    }

    fn titled(title: &str) -> Facts {
        Facts {
            title: Some(title.into()),
            ..Facts::default()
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
                ..Default::default()
            }));
            frames.changed().await.unwrap();
            assert_eq!(frames.borrow().target, Some(target()));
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
            // Impatient clicks on a busy panel end no connection.
            let mut pictures = Vec::new();
            for _ in 0..12 {
                let (request, picture) = wanted("again");
                tx.send(request).await.unwrap();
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
                    other => assert!(matches!(other, Request::Picture(..))),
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

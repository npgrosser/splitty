use super::*;

pub async fn serve_stdio() -> io::Result<()> {
    serve(tokio::io::stdin(), tokio::io::stdout(), Hub::start()).await
}

enum Subscription {
    Panel {
        requests: mpsc::Sender<Request>,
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
    mut reader: impl AsyncRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
    hub: Hub,
) -> io::Result<()> {
    handshake(&mut reader, &mut writer).await?;
    let (tx, queue) = mpsc::channel(4);
    let send = write(writer, queue);
    tokio::pin!(send);
    let mut tasks = JoinSet::new();
    let mut routes = HashMap::new();
    let mut highest = 0;
    loop {
        let incoming = read::<(u64, Input)>(&mut reader);
        tokio::pin!(incoming);
        let (id, command) = loop {
            tokio::select! {
                result = &mut send => return result,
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
                        let (requests, frames) = hub.connect(shell);
                        tasks.spawn(snapshots(id, frames, Output::Frame, tx.clone()));
                        Subscription::Panel {
                            requests,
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
            (
                Some(Subscription::Panel {
                    requests,
                    resume,
                    serial,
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
                    Input::Suspend => {
                        let (signal, paused) = oneshot::channel();
                        *resume = Some(signal);
                        Request::Suspend(paused)
                    }
                    Input::Send(seq, target, text) if seq > *serial => {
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
                        Request::Send(target, text, ack)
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

    fn target() -> Target {
        Target::manual(Address::new("fake", "a08d586d-bfda-57f4-b650-d812b66cf95f").unwrap())
    }

    #[tokio::test]
    async fn panel_and_index_share_one_stream_and_close_independently() {
        timeout(Duration::from_secs(3), async {
            let (hub, mut host, server) = pair();
            let (tx, mut frames) = hub.connect(Some(42));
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
            let (resume, paused) = oneshot::channel();
            tx.send(Request::Suspend(paused)).await.unwrap();
            let Some(Request::Suspend(signal)) = client.requests.recv().await else {
                panic!()
            };
            resume.send(()).unwrap();
            signal.await.unwrap();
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
            let (tx, mut frames) = hub.connect(None);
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
    async fn rejects_wrong_version_and_oversize_before_body() {
        let mut wrong = b"SPLTAG00".as_slice();
        assert!(handshake(&mut wrong, &mut tokio::io::sink()).await.is_err());
        let bytes = (LIMIT as u32 + 1).to_be_bytes();
        assert!(
            matches!(read::<Input>(&mut bytes.as_slice()).await,Err(e) if e.kind()==io::ErrorKind::InvalidData)
        );
    }
}

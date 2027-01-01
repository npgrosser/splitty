//! How long the private service of a desktop app goes on, and who is connected
//! to it. Its application has started it, or has taken it over after another
//! one was lost. Devices come and go beside that.
use super::{
    entrance::{self, Reply, Request},
    *,
};
use crate::service::{self, operations::reaches_open_screens, State};
use splitty_core::pty::terminal::LocalTerminals;
use splitty_remote::handshake::{OpenDesktop, Screen};
use splitty_transport::{admission, negotiation, queue, wire};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{
    sync::oneshot,
    task::{Id, JoinSet},
    time::Instant,
};

/// How long everything goes on after an application is gone that has not quit,
/// and after the last device has left since.
const WAIT: Duration = Duration::from_secs(120);
/// How long another application has to stay for its loss to start that time
/// anew. A Screen may be what brings each of them down.
const STAY: Duration = Duration::from_secs(10);
/// So often the stored setting is read while devices are connected, since
/// another application may have changed it.
const RECHECK: Duration = Duration::from_secs(3);

/// Until when somebody may come back after an application was lost.
#[derive(Default)]
struct Loss {
    until: Option<Instant>,
}
impl Loss {
    /// An application is gone after it was connected for the time `stayed`, or
    /// before it was at all.
    fn of_application(&mut self, stayed: Option<Duration>, quits: bool, until: Instant) {
        self.until = match (self.until, stayed) {
            _ if quits => None,
            (Some(first), Some(stayed)) if stayed < STAY => Some(first),
            (_, Some(_)) => Some(until),
            (first, None) => first,
        };
    }
    /// Somebody who works here from afar cannot see that the application is lost.
    fn of_last_device(&mut self, until: Instant) {
        if self.until.is_some() {
            self.until = Some(until);
        }
    }
}

/// The connections of devices. They end with the desktop, or when the user no
/// longer wants them.
struct Devices {
    connections: JoinSet<()>,
    contexts: HashMap<Id, queue::Context>,
    /// They share one quota, apart from that of the application.
    domain: Arc<admission::Domain>,
}
impl Devices {
    fn new() -> Self {
        Self {
            connections: JoinSet::new(),
            contexts: HashMap::new(),
            domain: admission::Domain::new(),
        }
    }

    fn admit(&mut self, stream: UnixStream, reply: Reply, state: Arc<State>, name: String) {
        let context = queue::Context::default();
        let assignment = Assignment {
            role: Role::Device,
            device: name,
            domain: self.domain.clone(),
            ..Assignment::default()
        };
        let connection = serve_device(stream, reply, state, assignment, context.clone());
        let connection = self.connections.spawn(async move {
            if let Err(error) = connection.await {
                tracing::debug!(%error, "the connection of a device has ended");
            }
        });
        self.contexts.insert(connection.id(), context);
    }

    fn is_empty(&self) -> bool {
        self.connections.is_empty()
    }

    /// Returns when one has left.
    async fn left(&mut self) {
        let Some(ended) = self.connections.join_next_with_id().await else {
            return std::future::pending().await;
        };
        let id = ended.map_or_else(|error| error.id(), |(id, ())| id);
        self.contexts.remove(&id);
    }

    fn disconnect(&self) {
        for context in self.contexts.values() {
            context.close();
        }
    }

    async fn finish(mut self) {
        self.disconnect();
        let ended = async { while self.connections.join_next().await.is_some() {} };
        if tokio::time::timeout(wire::HANDSHAKE_TIMEOUT, ended)
            .await
            .is_err()
        {
            self.connections.shutdown().await;
        }
    }
}

async fn serve_device(
    mut stream: UnixStream,
    reply: Reply,
    state: Arc<State>,
    assignment: Assignment,
    context: queue::Context,
) -> io::Result<()> {
    let admission = admission::Admission::global();
    let admitted = admission.carrier().and_then(|carrier| {
        let backend = state.client_state.admission.clone();
        let assigned = admission::Assignment::new(backend, assignment.domain.clone());
        Ok((carrier, admission.begin(assigned)?))
    });
    let (carrier, opening) = match admitted {
        Ok(admitted) => admitted,
        Err(error) => return entrance::respond(&mut stream, Err(busy(error))).await,
    };
    entrance::respond(&mut stream, Ok(reply)).await?;
    let (mut read, mut write) = stream.into_split();
    let mut closing = context.closing();
    tokio::select! { biased;
        _ = closing.wait_for(|closed| *closed) => return Ok(()),
        result = negotiation::server(&mut read, &mut write, &context.budget) => result?,
    }
    native::serve_ready(read, write, state, assignment, context, opening, carrier).await
}

fn describe(state: &State, started_at: &str) -> OpenDesktop {
    let panes = state.mux_store.inspect(|ws| {
        let screens = ws.screens.iter();
        screens
            .map(|(id, screen)| (id.clone(), screen.panes.len()))
            .collect::<HashMap<_, _>>()
    });
    let screens = state.mux_store.list_screen_infos().into_iter();
    OpenDesktop {
        instance: state.instance.clone(),
        version: state.version.clone(),
        protocol: splitty_core::protocol::PROTOCOL_VERSION,
        transport_version: u32::from(wire::VERSION),
        pid: std::process::id(),
        started_at: started_at.to_owned(),
        screens: screens
            .take(splitty_remote::handshake::MAX_DESKTOP_SCREENS)
            .map(|info| Screen {
                panes: panes.get(&info.id).copied().unwrap_or_default(),
                id: info.id.to_string(),
                name: info.name,
            })
            .collect(),
    }
}

pub(super) async fn run(
    first: UnixStream,
    shutdown: impl std::future::Future<Output = ()>,
) -> io::Result<()> {
    let instance = service::new_instance();
    let dir = desktops().join(&instance);
    let bound = endpoint::bind(&dir.join(SOCKET)).await?;
    let path = dir.join(CONTROL);
    let runtime = service::runtime::build_for_instance(
        "embedded",
        None,
        Arc::new(LocalTerminals),
        &path,
        instance,
    );
    let state = runtime.state.clone();
    let control = crate::control::spawn_at(state.clone(), path);
    if control.path().is_none() {
        return Err(invalid("cannot bind desktop control socket"));
    }
    let result = tokio::select! {
        result = serve(first, bound.listener, state, WAIT, RECHECK) => result,
        () = shutdown => Ok(()),
    };
    let cleanup = runtime.close().await;
    control.shutdown();
    bound.guard.release_ephemeral();
    let _ = std::fs::remove_dir(dir);
    result.and(cleanup)
}

async fn serve(
    first: UnixStream,
    listener: tokio::net::UnixListener,
    state: Arc<State>,
    wait: Duration,
    recheck: Duration,
) -> io::Result<()> {
    let started_at = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    let started_at = started_at.as_secs().to_string();
    let mut retry = None;
    let mut requests = JoinSet::new();
    let mut responses = JoinSet::new();
    let mut owners = JoinSet::new();
    // What applications had open that are gone. The next one does not wait
    // for its end.
    let mut leaving = JoinSet::new();
    let mut devices = Devices::new();
    let (signal, mut started) = oneshot::channel();
    owners.spawn(owner::attach_desktop(first, state.clone(), signal));
    let mut changes = state.mux_store.changes();
    let mut settings = state.config_changes.subscribe();
    let mut recheck = tokio::time::interval(recheck);
    recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Since when an application is connected.
    let mut active = None::<Instant>;
    let mut negotiating = true;
    let mut loss = Loss::default();
    loop {
        // Without a Screen or a host there is nothing to come back to.
        let has_any = state.mux_store.inspect(|ws| !ws.screens.is_empty());
        let has_any = has_any || state.hub.has_open_hosts();
        let until = loss.until.filter(|_| has_any);
        if owners.is_empty() && until.is_none() {
            break;
        }
        let ends = until.filter(|_| owners.is_empty() && devices.is_empty());
        tokio::select! { biased;
            Some(gone) = owners.join_next() => {
                negotiating = false;
                let stayed = active.take().map(|since| since.elapsed());
                let quits = matches!(&gone, Ok(Ok(gone)) if gone.quits);
                if let Ok(Ok(gone)) = gone {
                    leaving.spawn(gone.finish());
                }
                loss.of_application(stayed, quits, Instant::now() + wait);
            }
            Some(_) = leaving.join_next() => {}
            ready = &mut started, if negotiating => {
                negotiating = false;
                if ready.is_ok() {
                    active = Some(Instant::now());
                }
            }
            () = devices.left() => {
                if devices.is_empty() {
                    loss.of_last_device(Instant::now() + wait);
                }
            }
            Ok(()) = settings.changed() => {
                if !reaches_open_screens(&state) {
                    devices.disconnect();
                }
            }
            _ = recheck.tick(), if !devices.is_empty() => {
                if !reaches_open_screens(&state) {
                    devices.disconnect();
                }
            }
            Some(_) = responses.join_next() => {}
            Some(parsed) = requests.join_next() => {
                let Ok(Ok((mut stream, request))) = parsed else { continue };
                let reply = Reply {
                    instance: Some(state.instance.clone()),
                    ..Reply::default()
                };
                let is_here = |instance: &str| instance == state.instance;
                let open = |reply| Reply {
                    desktop: Some(describe(&state, &started_at)),
                    ..reply
                };
                let answer = match request {
                    Request::Describe {} if reaches_open_screens(&state) => Ok(open(reply)),
                    Request::Enter { instance, device }
                        if is_here(&instance) && reaches_open_screens(&state) =>
                    {
                        devices.admit(stream, open(reply), state.clone(), device);
                        continue;
                    }
                    Request::Describe {} | Request::Enter { .. } => {
                        Err(invalid("this desktop admits no other device"))
                    }
                    Request::Resume { instance, .. }
                        if is_here(&instance) && owners.is_empty() && loss.until.is_some() =>
                    {
                        let (signal, ready) = oneshot::channel();
                        started = ready;
                        negotiating = true;
                        let state = state.clone();
                        owners.spawn(async move {
                            entrance::respond(&mut stream, Ok(reply)).await?;
                            owner::attach_desktop(stream, state, signal).await
                        });
                        continue;
                    }
                    Request::Resume { .. } => {
                        Err(invalid("desktop unavailable or already connected"))
                    }
                };
                responses.spawn(async move { entrance::respond(&mut stream, answer).await });
            }
            stream = accept(&listener, &mut retry), if requests.len() + responses.len() < 64 => {
                requests.spawn(entrance::receive(stream));
            }
            // After the claims, so that one that has come in time counts.
            () = tokio::time::sleep_until(ends.unwrap_or_else(Instant::now)), if ends.is_some() => {
                break;
            }
            _ = changes.changed() => {}
        }
    }
    devices.finish().await;
    while leaving.join_next().await.is_some() {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        hub::{
            testing::{ForwardGate, ScriptedHost},
            Hub,
        },
        native::client::{Client, Connector},
        service::{catalog::Operation, operations},
    };
    use serde_json::{json, Value};
    use splitty_core::protocol::session::SessionMessage;
    use splitty_transport::{peer::Peer, wire::Kind};

    const HOUR: Duration = Duration::from_secs(3600);
    const MOMENT: Duration = Duration::from_millis(50);
    const SOON: Duration = Duration::from_secs(20);

    #[test]
    fn the_first_loss_counts_until_an_application_has_stayed() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let (short, long) = (Some(Duration::from_secs(9)), Some(STAY));
        let mut loss = Loss::default();
        // The first one never got through to the desktop.
        loss.of_application(None, false, at(1));
        assert_eq!(loss.until, None);
        loss.of_application(short, false, at(2));
        assert_eq!(loss.until, Some(at(2)));
        for stayed in [short, None] {
            loss.of_application(stayed, false, at(3));
            assert_eq!(loss.until, Some(at(2)));
        }
        loss.of_application(long, false, at(4));
        assert_eq!(loss.until, Some(at(4)));
        loss.of_last_device(at(5));
        assert_eq!(loss.until, Some(at(5)));
        loss.of_application(short, true, at(6));
        assert_eq!(loss.until, None);
        loss.of_last_device(at(7));
        assert_eq!(loss.until, None, "nothing waits after a quit");
    }

    struct Desktop {
        state: Arc<State>,
        runtime: crate::service::runtime::Runtime,
        serving: tokio::task::JoinHandle<io::Result<()>>,
        /// The socket goes with it.
        _bound: endpoint::EndpointGuard,
        directory: tempfile::TempDir,
    }
    impl Desktop {
        /// With an application that has opened `screens`.
        async fn start(screens: &[&str], wait: Duration) -> (Self, Peer) {
            let directory = tempfile::tempdir().unwrap();
            let host = ScriptedHost::new(directory.path());
            Self::with_host(host, directory, screens, wait).await
        }
        async fn with_host(
            host: ScriptedHost,
            directory: tempfile::TempDir,
            screens: &[&str],
            wait: Duration,
        ) -> (Self, Peer) {
            let mut runtime = crate::service::runtime::build(
                "embedded",
                None,
                Arc::new(LocalTerminals),
                &directory.path().join("c"),
            );
            let config = directory.path().join("config");
            let hub = Hub::new(Box::new(host), config.clone(), None);
            let state = Arc::make_mut(&mut runtime.state);
            state.hub = Arc::new(hub);
            state.config_path = config.join("config.toml");
            *state.config.write().unwrap() = Default::default();
            let state = runtime.state.clone();
            let socket = directory.path().join(&state.instance).join(SOCKET);
            let bound = endpoint::bind(&socket).await.unwrap();
            let (application, end) = UnixStream::pair().unwrap();
            let served = serve(end, bound.listener, state.clone(), wait, MOMENT);
            let serving = tokio::spawn(served);
            let application = owner::test_application(application).await;
            let desktop = Self {
                state,
                runtime,
                serving,
                _bound: bound.guard,
                directory,
            };
            for screen in screens {
                assert_eq!(desktop.open(screen).await, 200);
            }
            (desktop, application)
        }
        fn places(&self) -> [PathBuf; 1] {
            [self.directory.path().to_owned()]
        }
        async fn open(&self, screen: &str) -> u16 {
            let op = json!({"screenId":screen,"op":{
                "type":"create_screen","screenId":screen,"newPaneId":screen
            }});
            let op = serde_json::from_value(op).unwrap();
            operations::post_mux_op(&self.state, op).await.status
        }
        /// The application has a Screen of the host open.
        fn open_host(&self, target: &str) {
            let host = json!({"target":target,"screens":[{"screenId":"a"}]});
            self.state.hub.remember_host_screens(host).unwrap();
        }
        fn lost_hosts(&self) -> Vec<String> {
            self.state.hub.remembered_screens().lost_hosts
        }
        fn screens(&self) -> Vec<String> {
            let mut screens: Vec<_> = self.state.mux_store.inspect(|ws| {
                let screens = ws.screens.keys();
                screens.map(ToString::to_string).collect()
            });
            screens.sort();
            screens
        }
        /// What somebody who looks for open desktops gets to see.
        async fn offered(&self) -> Vec<(String, usize)> {
            let open = entrance::open_in(&self.places()).await;
            let screens = open.into_iter().flat_map(|open| open.screens);
            screens.map(|screen| (screen.id, screen.panes)).collect()
        }
        async fn enter(&self, device: &str) -> io::Result<Client> {
            let instance = &self.state.instance;
            let entered = entrance::enter_in(&self.places(), instance, device).await?;
            let mut client = Connector::isolated().entered(entered.0, &entered.1).await?;
            until(&mut client, |message| message["type"] == "mux.welcome").await;
            Ok(client)
        }
        /// As the application is told: the devices with the number of their
        /// sessions, and who was last.
        fn devices(&self) -> (Vec<(String, usize)>, Option<String>) {
            let SessionMessage::DesktopDevices { devices, left } =
                self.state.client_state.devices.message()
            else {
                unreachable!("it makes no other message");
            };
            let devices = devices.into_iter();
            let devices = devices.map(|device| (device.name, device.sessions.len()));
            (devices.collect(), left.map(|left| left.name))
        }
        async fn become_true(&self, what: &str, is_true: impl Fn(&Self) -> bool) {
            let changed = async {
                while !is_true(self) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            let changed = tokio::time::timeout(SOON, changed).await;
            changed.unwrap_or_else(|_| panic!("{what}"));
        }
        /// As soon as the end of the one before has arrived.
        async fn take_over_soon(&self) -> Peer {
            let started = Instant::now();
            loop {
                match self.take_over().await {
                    Ok(application) => return application,
                    Err(error) if started.elapsed() > Duration::from_secs(2) => panic!("{error}"),
                    Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                }
            }
        }
        async fn take_over(&self) -> io::Result<Peer> {
            let claimed = entrance::resume_available(self.directory.path()).await;
            let stream = claimed.ok_or_else(|| invalid("no desktop waits"))?;
            let mut application = owner::test_application(stream).await;
            // An answer shows that it is served.
            let nowhere = json!({"type":"open","id":1,"target":"-"});
            application.sender.json(Kind::Text, &nowhere).unwrap();
            application.recv().await.expect("an answer");
            Ok(application)
        }
        async fn end(self) {
            let served = tokio::time::timeout(SOON, self.serving).await;
            served.expect("a service that ends").unwrap().unwrap();
            self.runtime.close().await.unwrap();
            // The state is still held, as by a loop that has not noticed the end.
            assert!(self.state.hub.forwards().is_empty());
        }
    }

    /// The next message that `is_it`.
    async fn until(client: &mut Client, is_it: impl Fn(&Value) -> bool) -> Value {
        let found = async {
            loop {
                let message = client.recv().await.expect("a live connection");
                if message.frame.kind == Kind::Text {
                    let value: Value = message.frame.decode().unwrap();
                    if is_it(&value) {
                        return value;
                    }
                }
            }
        };
        let found = tokio::time::timeout(SOON, found).await;
        found.expect("a message that was waited for")
    }

    async fn is_disconnected(mut client: Client) {
        let ended = async { while client.recv().await.is_some() {} };
        let ended = tokio::time::timeout(SOON, ended).await;
        ended.expect("a connection that ends");
        client.shutdown().await;
    }

    async fn quit(application: Peer) {
        let word = wire::Closed {
            code: wire::CloseCode::Closed,
            message: String::new(),
            retryable: false,
        };
        let sender = &application.sender;
        sender.control(Kind::Closed, &word).unwrap();
        let _ = sender.flush().unwrap().await;
        application.shutdown().await;
    }

    #[tokio::test]
    async fn everything_goes_on_until_another_application_comes_and_quits() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (desktop, application) = Desktop::start(&["private"], HOUR).await;
        assert!(desktop.take_over().await.is_err(), "there is one already");
        desktop.open_host("vm1");
        let hub = &desktop.state.hub;
        let forward = hub.open_forward("vm1", 5173).await.unwrap();
        application.shutdown().await;
        let application = desktop.take_over_soon().await;
        assert_eq!(desktop.screens(), ["private"]);
        assert_eq!(desktop.lost_hosts(), ["vm1"]);
        assert_eq!(hub.forwards(), [forward]);
        application.shutdown().await;
        // Nobody is there, and a program in a terminal does not notice.
        assert_eq!(desktop.open("another").await, 200);
        let application = desktop.take_over_soon().await;
        assert_eq!(desktop.screens(), ["another", "private"]);
        assert_eq!(desktop.lost_hosts(), ["vm1"]);
        quit(application).await;
        desktop.end().await;
    }

    /// Hosts that do not answer hold up the end of their connections. A launch
    /// finds the desktop free before that, and there is a place for its own.
    #[tokio::test]
    async fn what_the_lost_application_had_open_keeps_nobody_away() {
        use splitty_transport::codec;
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (reached, held_up) = (Arc::default(), Arc::<ForwardGate>::default());
        let directory = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(directory.path())
            .with_preparation_gate(Arc::<ForwardGate>::clone(&reached))
            .with_preparation_cleanup(held_up.clone());
        let (desktop, application) = Desktop::with_host(host, directory, &["private"], HOUR).await;
        let mut hello = wire::MAGIC.to_vec();
        let version = wire::Hello {
            transport_version: wire::VERSION,
        };
        let version = codec::Frame::json(Kind::Hello, &version).unwrap();
        codec::write(&mut hello, &version).await.unwrap();
        let open = |application: &Peer, id: u32| {
            let open = json!({"type":"open","id":id,"target":format!("vm{id}")});
            application.sender.json(Kind::Text, &open).unwrap();
            let hello = [&id.to_be_bytes()[..], &hello].concat();
            application.sender.data(Kind::Binary, &hello).unwrap();
        };
        // As many as may be on their way at once.
        for id in 1..=4 {
            open(&application, id);
            reached.entered().await;
        }
        application.shutdown().await;
        held_up.entered().await;
        let started = Instant::now();
        let application = desktop.take_over_soon().await;
        assert!(started.elapsed() < entrance::CLAIM);
        assert_eq!(desktop.screens(), ["private"]);
        open(&application, 5);
        let host = tokio::time::timeout(Duration::from_secs(5), reached.entered());
        host.await.expect("a place for a host of the next one");
        let releasing = tokio::spawn(async move {
            loop {
                held_up.release();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        quit(application).await;
        desktop.end().await;
        releasing.abort();
    }

    #[tokio::test]
    async fn it_ends_when_nobody_comes_back_or_there_is_nothing_to_come_back_to() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (desktop, application) = Desktop::start(&["private"], MOMENT).await;
        application.shutdown().await;
        desktop.end().await;
        let (desktop, application) = Desktop::start(&[], HOUR).await;
        application.shutdown().await;
        desktop.end().await;
        let (desktop, application) = Desktop::start(&[], HOUR).await;
        desktop.open_host("vm1");
        application.shutdown().await;
        let application = desktop.take_over_soon().await;
        assert_eq!(desktop.lost_hosts(), ["vm1"]);
        quit(application).await;
        desktop.end().await;
    }

    /// server-modes, Open Desktop On Other Devices and Devices Shown In The App.
    #[tokio::test]
    async fn a_device_uses_the_screens_that_are_open_and_the_application_is_told() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (desktop, application) = Desktop::start(&["work"], HOUR).await;
        assert_eq!(desktop.offered().await, [("work".to_owned(), 1)]);
        let another = entrance::enter_in(&desktop.places(), &"0".repeat(32), "laptop").await;
        assert_eq!(another.unwrap_err().kind(), io::ErrorKind::NotFound);

        let mut device = desktop.enter("laptop").await.unwrap();
        assert_eq!(desktop.devices(), (vec![("laptop".into(), 0)], None));
        // What the application opens later is there as well.
        assert_eq!(desktop.open("later").await, 200);
        let reply = device.request(Operation::MuxState, Default::default());
        let reply = reply.await.unwrap();
        let state: Value = serde_json::from_str(&reply.body).unwrap();
        assert!(state["screens"]["work"].is_object() && state["screens"]["later"].is_object());
        let sessions = state["screens"]["work"]["sessions"].as_object().unwrap();
        let session = sessions.keys().next().unwrap().clone();
        let attach = json!({"type":"attach","id":session});
        device.sender().json(Kind::Text, &attach).unwrap();
        let is_told = |desktop: &Desktop| desktop.devices().0 == [("laptop".to_owned(), 1)];
        desktop.become_true("the session is told", is_told).await;
        // What the device changes is changed for the application.
        let close = json!({"type":"mux.op","screenId":"later","op":{"type":"close_screen"}});
        device.sender().json(Kind::Text, &close).unwrap();
        let is_closed = |desktop: &Desktop| desktop.screens() == ["work"];
        desktop.become_true("the Screen is closed", is_closed).await;
        device.shutdown().await;
        let has_left = |desktop: &Desktop| desktop.devices() == (vec![], Some("laptop".into()));
        desktop.become_true("it has left", has_left).await;
        assert_eq!(desktop.screens(), ["work"], "it ends nothing");

        // The Screens end with their application, whoever else uses them.
        let device = desktop.enter("laptop").await.unwrap();
        quit(application).await;
        is_disconnected(device).await;
        desktop.end().await;
    }

    /// settings, Reaching Open Screens From Other Devices.
    #[tokio::test]
    async fn without_the_setting_nobody_gets_in_and_nobody_stays() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (desktop, application) = Desktop::start(&["work"], HOUR).await;
        let set = |on: bool| json!({"remote":{"reachOpenScreens":on}});
        let device = desktop.enter("laptop").await.unwrap();
        let reply = operations::patch_home_settings(&desktop.state, set(false)).await;
        assert_eq!(reply.status, 200);
        is_disconnected(device).await;
        assert!(desktop.offered().await.is_empty());
        assert!(desktop.enter("laptop").await.is_err());

        operations::patch_home_settings(&desktop.state, set(true)).await;
        let device = desktop.enter("laptop").await.unwrap();
        // Another application that is open writes the same settings.
        let path = desktop.state.config_path.clone();
        splitty_core::config::update_at(&path, set(false)).unwrap();
        is_disconnected(device).await;
        assert!(desktop.offered().await.is_empty());
        let shown = || {
            desktop
                .state
                .config
                .read()
                .unwrap()
                .remote
                .reach_open_screens
        };
        assert!(!shown(), "this one shows it as well");
        splitty_core::config::update_at(&path, set(true)).unwrap();
        assert_eq!(desktop.offered().await.len(), 1);
        assert!(shown());
        assert_eq!(desktop.screens(), ["work"]);
        quit(application).await;
        desktop.end().await;
    }

    /// server-modes, Desktop Without Its Application (Someone works there from
    /// afar).
    #[tokio::test]
    async fn a_desktop_waits_as_long_as_a_device_uses_it() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (desktop, application) = Desktop::start(&["work"], MOMENT).await;
        let (one, other) = (desktop.enter("laptop").await, desktop.enter("phone").await);
        application.shutdown().await;
        tokio::time::sleep(6 * MOMENT).await;
        one.unwrap().shutdown().await;
        tokio::time::sleep(6 * MOMENT).await;
        assert!(!desktop.serving.is_finished());
        assert_eq!(desktop.offered().await.len(), 1, "others find it, too");
        // An application takes it over as if nobody were there.
        let application = desktop.take_over().await.unwrap();
        application.shutdown().await;
        tokio::time::sleep(6 * MOMENT).await;
        assert_eq!(desktop.screens(), ["work"]);
        other.unwrap().shutdown().await;
        desktop.end().await;
    }
}

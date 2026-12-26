use super::{
    broker::{self, Reply, Request, Row},
    *,
};
use crate::service::{self, operations, State};
use splitty_core::{
    ids::{ScreenId, SessionId},
    mux::{MuxError, PaneRole, ScreenState, WorkspaceState},
    pty::terminal::LocalTerminals,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{task::JoinSet, time::Instant};

/// How long everything goes on after an application is gone that has not quit.
const WAIT: Duration = Duration::from_secs(120);
/// How long another one has to stay for its loss to start that time anew. A
/// Screen may be what brings each of them down.
const STAY: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Lifetime {
    held: HashSet<ScreenId>,
    /// Nobody comes back to what is not held.
    detached: bool,
    /// Until when an application that was lost may come back to everything.
    waits_until: Option<Instant>,
    attached: HashMap<SessionId, ScreenId>,
}

struct Desktop {
    instance: String,
    policy: Arc<Mutex<Lifetime>>,
}

#[async_trait::async_trait]
impl service::DesktopHandoff for Desktop {
    fn retained(&self) -> Vec<String> {
        let mut ids: Vec<_> = self
            .policy
            .lock()
            .unwrap()
            .held
            .iter()
            .map(ToString::to_string)
            .collect();
        ids.sort();
        ids
    }

    async fn update(&self, action: service::HandoffUpdate) -> io::Result<()> {
        change_retention(
            self.instance.clone(),
            action.screen,
            Some(action.session),
            Some(action.revision),
            action.keep,
        )
        .await
    }
}

fn eligible(s: &ScreenState) -> bool {
    !s.panes.is_empty()
        && s.panes.len() == s.sessions.len()
        && s.panes.values().all(|p| {
            p.job_id.is_none()
                && p.role != Some(PaneRole::Viewer)
                && p.viewer.is_none()
                && p.session_id
                    .as_ref()
                    .and_then(|id| s.sessions.get(id))
                    .is_some_and(|entry| entry.job_id.is_none() && entry.restart_policy.is_shell())
        })
}

impl Lifetime {
    // Always acquire the mux lock first. Reject an unsafe layout before
    // publishing it or running any effects (including spawning a PTY).
    fn transition(&mut self, old: &WorkspaceState, new: &WorkspaceState) -> Result<(), MuxError> {
        if self.detached
            && (new.screens.keys().any(|id| !old.screens.contains_key(id))
                || new.jobs.keys().any(|id| !old.jobs.contains_key(id)))
        {
            return Err(MuxError::RetainedScreen);
        }
        for (id, screen) in &new.screens {
            let previous = old.screens.get(id);
            if self.held.contains(id) && !eligible(screen) {
                return Err(MuxError::RetainedScreen);
            }
            for session in screen.sessions.keys() {
                if previous.is_some_and(|s| s.sessions.contains_key(session)) {
                    continue;
                }
                if self.detached
                    || self.held.contains(id)
                    || self.attached.contains_key(session)
                    || self
                        .held
                        .iter()
                        .any(|key| old.screens[key].sessions.contains_key(session))
                {
                    return Err(MuxError::RetainedScreen);
                }
            }
        }
        self.held.retain(|id| new.screens.contains_key(id));
        Ok(())
    }

    /// An application is gone after it was connected for the time `stayed`, or
    /// before it was at all.
    fn lose(&mut self, stayed: Option<Duration>, quits: bool, until: Instant) {
        self.waits_until = match (self.waits_until, stayed) {
            _ if quits => None,
            (Some(first), Some(stayed)) if stayed < STAY => Some(first),
            (_, Some(_)) => Some(until),
            (first, None) => first,
        };
    }

    fn contains(&self, ws: &WorkspaceState, session: &SessionId) -> Option<ScreenId> {
        self.held
            .iter()
            .find(|id| ws.screens[*id].sessions.contains_key(session))
            .cloned()
    }
    fn decide(
        &mut self,
        ws: &WorkspaceState,
        instance: &str,
        request: &Request,
        active: bool,
    ) -> io::Result<Reply> {
        let mut reply = Reply {
            instance: Some(instance.into()),
            ..Default::default()
        };
        match request {
            Request::List {} => {
                for id in &self.held {
                    let s = &ws.screens[id];
                    let mut sessions: Vec<_> = s.sessions.keys().map(ToString::to_string).collect();
                    sessions.sort();
                    reply.screens.push(Row {
                        instance: instance.into(),
                        screen: id.to_string(),
                        name: s.name.clone(),
                        sessions,
                    });
                }
            }
            Request::Keep {
                instance: target,
                screen,
                origin,
                revision,
            }
            | Request::Take {
                instance: target,
                screen,
                origin,
                revision,
            } if target == instance && active => {
                let id = ScreenId::from(screen.as_str());
                let s = ws
                    .screens
                    .get(&id)
                    .ok_or_else(|| invalid("unknown desktop screen"))?;
                if revision.is_some_and(|seen| seen != s.revision) {
                    return Err(invalid("Screen changed. Reopen the menu and try again."));
                }
                if origin.as_ref().is_some_and(|session| {
                    !s.sessions.contains_key(&SessionId::from(session.as_str()))
                }) {
                    return Err(invalid(if revision.is_some() {
                        "Screen changed. Reopen the menu and try again."
                    } else {
                        "pane has moved, specify the current Screen with --screen"
                    }));
                }
                if matches!(request, Request::Keep { .. }) {
                    if !eligible(s) {
                        return Err(invalid("Only ordinary terminal Screens can be handed off. Managed jobs and viewers are unsupported."));
                    }
                    self.held.insert(id);
                } else {
                    if self.attached.values().any(|key| key == &id) {
                        return Err(invalid("detach remote terminals before taking this screen"));
                    }
                    self.held.remove(&id);
                }
            }
            Request::Attach {
                instance: target,
                session,
            } if target == instance => {
                let session = SessionId::from(session.as_str());
                let screen = self
                    .contains(ws, &session)
                    .ok_or_else(|| invalid("session not handed off"))?;
                if self.attached.contains_key(&session) {
                    return Err(invalid("session already attached"));
                }
                self.attached.insert(session, screen);
            }
            Request::Resume {
                instance: target,
                lost,
            } if target == instance
                && (self.waits_until.is_some()
                    || !lost && self.detached && !self.held.is_empty()) => {}
            _ => {
                return Err(invalid(
                    "desktop identity or owner state does not allow this operation",
                ))
            }
        }
        Ok(reply)
    }
}

/// Ends what is not held. A desktop that holds nothing ends as a whole.
async fn depart(state: &Arc<State>, policy: &Mutex<Lifetime>) -> io::Result<()> {
    state.hub.forget_open_hosts();
    {
        let mut policy = policy.lock().unwrap();
        policy.detached = true;
        policy.waits_until = None;
        if policy.held.is_empty() {
            return Ok(());
        }
    }
    state.client_state.jobs.shutdown().await;
    let private: Vec<_> = state.mux_store.inspect(|ws| {
        let guard = policy.lock().unwrap();
        ws.screens
            .keys()
            .filter(|key| !guard.held.contains(*key))
            .cloned()
            .collect()
    });
    for screen in private {
        let reply = operations::post_mux_op(
            state,
            serde_json::from_value(serde_json::json!({
                "screenId":screen, "op":{"type":"close_screen"}
            }))?,
        )
        .await;
        if reply.status != 200 && state.mux_store.get_screen(&screen).is_some() {
            return Err(io::Error::other("could not close private screen"));
        }
    }
    Ok(())
}

pub(super) async fn run(first: UnixStream) -> io::Result<()> {
    let instance = service::new_instance();
    let dir = directory(&instance)?;
    let bound = endpoint::bind(&dir.join("s")).await?;
    let path = dir.join("c");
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
    let policy = Arc::new(Mutex::new(Lifetime::default()));
    state
        .desktop_handoff
        .set(Box::new(Desktop {
            instance: state.instance.clone(),
            policy: policy.clone(),
        }))
        .map_err(|_| invalid("desktop handoff already registered"))?;
    let guard = policy.clone();
    state
        .mux_store
        .set_transition_guard(move |old, new| guard.lock().unwrap().transition(old, new));
    let result = serve(first, bound.listener, state, policy, WAIT).await;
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
    policy: Arc<Mutex<Lifetime>>,
    wait: Duration,
) -> io::Result<()> {
    let mut retry = None;
    let mut requests = JoinSet::new();
    let mut attachments = JoinSet::new();
    let mut responses = JoinSet::new();
    let mut owners = JoinSet::new();
    // What applications had open that are gone. The next one does not wait
    // for its end.
    let mut leaving = JoinSet::new();
    let (signal, mut started) = tokio::sync::oneshot::channel();
    owners.spawn(super::super::owner::attach_desktop(
        first,
        state.clone(),
        signal,
    ));
    let mut changes = state.mux_store.changes();
    // Since when an application is connected.
    let mut active = None::<Instant>;
    let mut negotiating = true;
    loop {
        let has_hosts = owners.is_empty() && state.hub.has_open_hosts();
        let (waits_until, holds) = state.mux_store.inspect(|ws| {
            let policy = policy.lock().unwrap();
            // Without a Screen or a host there is nothing to come back to.
            let has_any = has_hosts || !ws.screens.is_empty();
            let waits_until = policy.waits_until.filter(|_| has_any);
            (waits_until, !policy.held.is_empty())
        });
        if owners.is_empty() && waits_until.is_none() && !holds {
            break;
        }
        tokio::select! { biased;
            Some(gone) = owners.join_next() => {
                negotiating = false;
                let stayed = active.take().map(|since| since.elapsed());
                let quits = matches!(&gone, Ok(Ok(gone)) if gone.quits);
                if let Ok(Ok(gone)) = gone {
                    leaving.spawn(gone.finish());
                }
                policy.lock().unwrap().lose(stayed, quits, Instant::now() + wait);
                if policy.lock().unwrap().waits_until.is_none() {
                    depart(&state, &policy).await?;
                }
            }
            Some(_) = leaving.join_next() => {}
            ready = &mut started, if negotiating => {
                negotiating = false;
                if ready.is_ok() {
                    policy.lock().unwrap().detached = false;
                    state.client_state.jobs.resume_desktop();
                    active = Some(Instant::now());
                }
            }
            Some(done) = attachments.join_next() => {
                policy.lock().unwrap().attached.remove(&done.map_err(io::Error::other)?);
            }
            Some(_) = responses.join_next() => {}
            Some(parsed) = requests.join_next() => {
                let Ok(Ok((mut stream, request))) = parsed else { continue };
                let reply = decide(&state, &policy, &request, active.is_some());
                match request {
                    Request::Resume { .. } if reply.is_ok() && owners.is_empty() => {
                        let (signal, ready) = tokio::sync::oneshot::channel();
                        started = ready;
                        negotiating = true;
                        let state = state.clone();
                        owners.spawn(async move {
                            broker::respond(&mut stream, reply).await?;
                            super::super::owner::attach_desktop(stream, state, signal).await
                        });
                    }
                    Request::Attach { session, .. } if reply.is_ok() => {
                        attachments.spawn(attach_terminal(stream, reply, session, state.clone(), policy.clone()));
                    }
                    _ => {
                        let reply = if matches!(request, Request::Resume { .. }) {
                            Err(invalid("desktop unavailable or already connected"))
                        } else { reply };
                        responses.spawn(async move { broker::respond(&mut stream, reply).await });
                    }
                }
            }
            stream = accept(&listener, &mut retry), if requests.len() + responses.len() + attachments.len() < 64 => {
                requests.spawn(broker::receive(stream));
            }
            // After the claims, so that one that has come in time counts.
            () = tokio::time::sleep_until(waits_until.unwrap_or_else(Instant::now)),
                if owners.is_empty() && waits_until.is_some() =>
            {
                depart(&state, &policy).await?;
            }
            _ = changes.changed() => {}
        }
    }
    while leaving.join_next().await.is_some() {}
    attachments.shutdown().await;
    Ok(())
}

fn decide(
    state: &State,
    policy: &Mutex<Lifetime>,
    request: &Request,
    active: bool,
) -> io::Result<Reply> {
    state.mux_store.inspect(|ws| {
        if let Request::Keep { screen, .. } = request {
            if let Some(screen) = ws.screens.get(&ScreenId::from(screen.as_str())) {
                let backend = state.client_state.dispatcher.backend();
                if screen.sessions.keys().any(|id| {
                    backend
                        .get(id.as_str())
                        .is_none_or(|pty| pty.is_managed() || *pty.done().borrow())
                }) {
                    return Err(invalid(
                        "Cannot hand off managed jobs or unavailable terminals.",
                    ));
                }
            }
        }
        policy
            .lock()
            .unwrap()
            .decide(ws, &state.instance, request, active)
    })
}

async fn attach_terminal(
    mut stream: UnixStream,
    reply: io::Result<Reply>,
    session: String,
    state: Arc<State>,
    policy: Arc<Mutex<Lifetime>>,
) -> SessionId {
    let id = SessionId::from(session.as_str());
    if broker::respond(&mut stream, reply).await.is_ok() {
        let revoked = async {
            let mut changes = state.mux_store.changes();
            while state
                .mux_store
                .inspect(|ws| policy.lock().unwrap().contains(ws, &id).is_some())
            {
                if changes.changed().await.is_err() {
                    break;
                }
            }
        };
        tokio::select! { biased;
            _ = revoked => {}
            _ = terminal::serve(stream, state.clone(), session) => {}
        }
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::{
        testing::{ForwardGate, ScriptedHost},
        Hub,
    };
    use splitty_core::{
        ids::PaneId,
        mux::{Axis, Op, ScreenOp, Store},
    };

    fn new_screen() -> Op {
        Op::CreateScreen {
            name: None,
            screen_id: Some(ScreenId::from("a")),
            new_pane_id: Some(PaneId::from("p")),
            shell_profile_id: None,
        }
    }

    fn keep() -> Request {
        Request::Keep {
            instance: "helper".into(),
            screen: "a".into(),
            origin: None,
            revision: None,
        }
    }

    #[test]
    fn reject_mixed_or_unavailable_screens_as_a_unit() {
        let store = Store::new();
        store.dispatch(new_screen()).unwrap();
        let mut ws = store.get_workspace_state();
        let mut policy = Lifetime::default();
        let screen = ScreenId::from("a");
        let pane = PaneId::from("p");
        assert!(policy.decide(&ws, "other", &keep(), true).is_err());
        let stale = Request::Keep {
            instance: "helper".into(),
            screen: "a".into(),
            origin: Some("moved".into()),
            revision: None,
        };
        assert!(policy.decide(&ws, "helper", &stale, true).is_err());
        assert!(policy.decide(&ws, "helper", &keep(), false).is_err());
        ws.screens
            .get_mut(&screen)
            .unwrap()
            .panes
            .get_mut(&pane)
            .unwrap()
            .role = Some(PaneRole::Viewer);
        assert!(policy.decide(&ws, "helper", &keep(), true).is_err());
        let target = ws.screens.get_mut(&screen).unwrap();
        target.panes.get_mut(&pane).unwrap().role = None;
        target.sessions.values_mut().next().unwrap().job_id =
            Some(splitty_core::ids::JobId::from("job"));
        assert!(policy.decide(&ws, "helper", &keep(), true).is_err());
        assert!(policy.held.is_empty());
    }

    #[test]
    fn live_attachment_prevents_take_and_a_detached_desktop_cannot_take() {
        let store = Store::new();
        store.dispatch(new_screen()).unwrap();
        let ws = store.get_workspace_state();
        let id = ws.screens[&ScreenId::from("a")]
            .sessions
            .keys()
            .next()
            .unwrap();
        let mut policy = Lifetime::default();
        let attach = Request::Attach {
            instance: "helper".into(),
            session: id.to_string(),
        };
        let take = Request::Take {
            instance: "helper".into(),
            screen: "a".into(),
            origin: None,
            revision: None,
        };
        assert!(policy.decide(&ws, "helper", &attach, true).is_err());
        policy.decide(&ws, "helper", &keep(), true).unwrap();
        policy.decide(&ws, "helper", &attach, true).unwrap();
        assert!(policy.decide(&ws, "helper", &take, true).is_err());
        policy.attached.remove(id);
        assert!(policy.decide(&ws, "helper", &take, false).is_err());
        policy.decide(&ws, "helper", &take, true).unwrap();
        assert!(policy.decide(&ws, "helper", &attach, true).is_err());
    }

    #[test]
    fn no_new_sessions_leak_into_a_retained_screen_or_a_reused_id() {
        let store = Store::new();
        let lifetime = Arc::new(Mutex::new(Lifetime::default()));
        let guard = lifetime.clone();
        store.set_transition_guard(move |old, new| guard.lock().unwrap().transition(old, new));
        store.dispatch(new_screen()).unwrap();
        let screen = ScreenId::from("a");
        store
            .inspect(|ws| lifetime.lock().unwrap().decide(ws, "helper", &keep(), true))
            .unwrap();
        let before = store.change_count();
        let split = ScreenOp::SplitPane {
            pane_id: PaneId::from("p"),
            axis: Axis::Horizontal,
            new_pane_index: None,
            new_pane_id: None,
            resulting_sizes: None,
            cwd: None,
            shell_profile_id: None,
        };
        assert!(matches!(
            store.dispatch_screen(&screen, split),
            Err(MuxError::RetainedScreen)
        ));
        assert_eq!(store.change_count(), before);
        assert_eq!(store.get_screen(&screen).unwrap().sessions.len(), 1);
        store
            .dispatch(Op::CloseScreen { screen_id: screen })
            .unwrap();
        lifetime.lock().unwrap().detached = true;
        assert!(store.dispatch(new_screen()).is_err());
        lifetime.lock().unwrap().detached = false;
        store.dispatch(new_screen()).unwrap();
        assert!(lifetime.lock().unwrap().held.is_empty());
    }
    #[test]
    fn the_first_loss_counts_until_an_application_has_stayed() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let (short, long) = (Some(Duration::from_secs(9)), Some(STAY));
        let mut policy = Lifetime::default();
        // The first one never got through to the desktop.
        policy.lose(None, false, at(1));
        assert_eq!(policy.waits_until, None);
        policy.lose(short, false, at(2));
        assert_eq!(policy.waits_until, Some(at(2)));
        for stayed in [short, None] {
            policy.lose(stayed, false, at(3));
            assert_eq!(policy.waits_until, Some(at(2)));
        }
        policy.lose(long, false, at(4));
        assert_eq!(policy.waits_until, Some(at(4)));
        policy.lose(short, true, at(5));
        assert_eq!(policy.waits_until, None);
    }

    struct Helper {
        state: Arc<State>,
        runtime: crate::service::runtime::Runtime,
        serving: tokio::task::JoinHandle<io::Result<()>>,
        directory: tempfile::TempDir,
    }
    impl Helper {
        /// With an application, that has opened `screens` and holds "held".
        async fn start(screens: &[&str], wait: Duration) -> (Self, splitty_transport::peer::Peer) {
            let directory = tempfile::tempdir().unwrap();
            let host = ScriptedHost::new(directory.path());
            Self::with_host(host, directory, screens, wait).await
        }
        async fn with_host(
            host: ScriptedHost,
            directory: tempfile::TempDir,
            screens: &[&str],
            wait: Duration,
        ) -> (Self, splitty_transport::peer::Peer) {
            let mut runtime = crate::service::runtime::build(
                "embedded",
                None,
                Arc::new(LocalTerminals),
                &directory.path().join("c"),
            );
            let hub = Hub::new(Box::new(host), directory.path().join("config"), None);
            Arc::make_mut(&mut runtime.state).hub = Arc::new(hub);
            let state = runtime.state.clone();
            let policy = Arc::new(Mutex::new(Lifetime::default()));
            let guard = policy.clone();
            state
                .mux_store
                .set_transition_guard(move |old, new| guard.lock().unwrap().transition(old, new));
            let listener = tokio::net::UnixListener::bind(directory.path().join("s")).unwrap();
            let (application, end) = UnixStream::pair().unwrap();
            let served = serve(end, listener, state.clone(), policy.clone(), wait);
            let serving = tokio::spawn(served);
            let application = super::super::super::owner::test_application(application).await;
            let helper = Self {
                state,
                runtime,
                serving,
                directory,
            };
            for screen in screens {
                assert_eq!(helper.open(screen).await, 200);
            }
            if screens.contains(&"held") {
                policy.lock().unwrap().held.insert("held".into());
            }
            (helper, application)
        }
        async fn open(&self, screen: &str) -> u16 {
            let op = serde_json::json!({"screenId":screen,"op":{
                "type":"create_screen","screenId":screen,"newPaneId":screen
            }});
            let op = serde_json::from_value(op).unwrap();
            operations::post_mux_op(&self.state, op).await.status
        }
        /// The application has a Screen of the host open.
        fn open_host(&self, target: &str) {
            let host = serde_json::json!({"target":target,"screens":[{"screenId":"a"}]});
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
        async fn become_only(&self, screens: &[&str]) {
            let changed = async {
                while self.screens() != screens {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            let changed = tokio::time::timeout(Duration::from_secs(20), changed).await;
            changed.unwrap_or_else(|_| panic!("{:?} are left", self.screens()));
        }
        /// As soon as the end of the one before has arrived.
        async fn take_over_soon(&self) -> splitty_transport::peer::Peer {
            let started = Instant::now();
            loop {
                match self.take_over(true).await {
                    Ok(application) => return application,
                    Err(error) if started.elapsed() > Duration::from_secs(2) => panic!("{error}"),
                    Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                }
            }
        }
        async fn take_over(&self, lost: bool) -> io::Result<splitty_transport::peer::Peer> {
            let stream = UnixStream::connect(self.directory.path().join("s")).await?;
            let claim = Request::Resume {
                instance: self.state.instance.clone(),
                lost,
            };
            let (stream, _) = broker::exchange(stream, &claim).await?;
            let mut application = super::super::super::owner::test_application(stream).await;
            // An answer shows that it is served.
            let nowhere = serde_json::json!({"type":"open","id":1,"target":"-"});
            let kind = splitty_transport::wire::Kind::Text;
            application.sender.json(kind, &nowhere).unwrap();
            application.recv().await.expect("an answer");
            Ok(application)
        }
        async fn end(self) {
            let served = tokio::time::timeout(Duration::from_secs(20), self.serving).await;
            served.expect("a helper that ends").unwrap().unwrap();
            self.runtime.close().await.unwrap();
        }
    }
    async fn quit(application: splitty_transport::peer::Peer) {
        use splitty_transport::wire;
        let word = wire::Closed {
            code: wire::CloseCode::Closed,
            message: String::new(),
            retryable: false,
        };
        let sender = &application.sender;
        sender.control(wire::Kind::Closed, &word).unwrap();
        let _ = sender.flush().unwrap().await;
        application.shutdown().await;
    }

    #[tokio::test]
    async fn everything_goes_on_until_another_application_comes_and_quits() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let hour = Duration::from_secs(3600);
        let (helper, application) = Helper::start(&["held", "private"], hour).await;
        for lost in [true, false] {
            let refused = helper.take_over(lost).await.is_err();
            assert!(refused, "there is one already");
        }
        helper.open_host("vm1");
        application.shutdown().await;
        let application = helper.take_over_soon().await;
        assert_eq!(helper.screens(), ["held", "private"]);
        assert_eq!(helper.lost_hosts(), ["vm1"]);
        application.shutdown().await;
        // Nobody is there, and a program in a terminal does not notice.
        assert_eq!(helper.open("another").await, 200);
        let application = helper.take_over_soon().await;
        assert_eq!(helper.screens(), ["another", "held", "private"]);
        assert_eq!(helper.lost_hosts(), ["vm1"]);
        quit(application).await;
        helper.become_only(&["held"]).await;
        assert!(helper.lost_hosts().is_empty());
        assert_ne!(helper.open("late").await, 200);
        let close = serde_json::json!({"screenId":"held","op":{"type":"close_screen"}});
        let close = serde_json::from_value(close).unwrap();
        operations::post_mux_op(&helper.state, close).await;
        helper.end().await;
    }

    /// Hosts that do not answer hold up the end of their connections. A launch
    /// finds the desktop free before that, and there is a place for its own.
    #[tokio::test]
    async fn what_the_lost_application_had_open_keeps_nobody_away() {
        use splitty_transport::{codec, wire};
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (reached, held_up) = (Arc::default(), Arc::<ForwardGate>::default());
        let directory = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(directory.path())
            .with_preparation_gate(Arc::<ForwardGate>::clone(&reached))
            .with_preparation_cleanup(held_up.clone());
        let hour = Duration::from_secs(3600);
        let (helper, application) = Helper::with_host(host, directory, &["private"], hour).await;
        let mut hello = wire::MAGIC.to_vec();
        let version = wire::Hello {
            transport_version: wire::VERSION,
        };
        let version = codec::Frame::json(wire::Kind::Hello, &version).unwrap();
        codec::write(&mut hello, &version).await.unwrap();
        let open = |application: &splitty_transport::peer::Peer, id: u32| {
            let open = serde_json::json!({"type":"open","id":id,"target":format!("vm{id}")});
            application.sender.json(wire::Kind::Text, &open).unwrap();
            let hello = [&id.to_be_bytes()[..], &hello].concat();
            let sent = application.sender.data(wire::Kind::Binary, &hello);
            sent.unwrap();
        };
        // As many as may be on their way at once.
        for id in 1..=4 {
            open(&application, id);
            reached.entered().await;
        }
        application.shutdown().await;
        held_up.entered().await;
        let started = Instant::now();
        let application = helper.take_over_soon().await;
        assert!(started.elapsed() < broker::CLAIM);
        assert_eq!(helper.screens(), ["private"]);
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
        helper.end().await;
        releasing.abort();
    }

    #[tokio::test]
    async fn what_is_not_held_ends_when_nobody_comes() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let moment = Duration::from_millis(50);
        let (helper, application) = Helper::start(&["held", "private"], moment).await;
        helper.open_host("vm1");
        application.shutdown().await;
        helper.become_only(&["held"]).await;
        assert!(helper.take_over(true).await.is_err(), "it waits no more");
        let application = helper.take_over(false).await.unwrap();
        assert!(helper.lost_hosts().is_empty());
        quit(application).await;
        assert_eq!(helper.screens(), ["held"]);
        helper.serving.abort();
        helper.runtime.close().await.unwrap();

        let (helper, application) = Helper::start(&["private"], moment).await;
        application.shutdown().await;
        helper.end().await;
        // There is nothing to come back to.
        let hour = Duration::from_secs(3600);
        let (helper, application) = Helper::start(&[], hour).await;
        application.shutdown().await;
        helper.end().await;
        let (helper, application) = Helper::start(&[], hour).await;
        helper.open_host("vm1");
        application.shutdown().await;
        let application = helper.take_over_soon().await;
        assert_eq!(helper.lost_hosts(), ["vm1"]);
        quit(application).await;
        helper.end().await;
    }
}

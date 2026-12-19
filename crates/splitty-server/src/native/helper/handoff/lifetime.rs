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
};
use tokio::task::JoinSet;

#[derive(Default)]
struct Lifetime {
    held: HashSet<ScreenId>,
    detached: bool,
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
            Request::Resume { instance: target }
                if target == instance && self.detached && !self.held.is_empty() => {}
            _ => {
                return Err(invalid(
                    "desktop identity or owner state does not allow this operation",
                ))
            }
        }
        Ok(reply)
    }
}

async fn depart(state: &Arc<State>, policy: &Mutex<Lifetime>) -> io::Result<()> {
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
    let result = serve(first, bound.listener, state, policy).await;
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
) -> io::Result<()> {
    let mut retry = None;
    let mut requests = JoinSet::new();
    let mut attachments = JoinSet::new();
    let mut responses = JoinSet::new();
    let mut owners = JoinSet::new();
    let (signal, mut started) = tokio::sync::oneshot::channel();
    owners.spawn(super::super::owner::attach_desktop(
        first,
        state.clone(),
        signal,
    ));
    let mut changes = state.mux_store.changes();
    let mut active = false;
    let mut negotiating = true;
    loop {
        if owners.is_empty() && policy.lock().unwrap().held.is_empty() {
            break;
        }
        tokio::select! { biased;
            Some(_) = owners.join_next() => {
                active = false;
                negotiating = false;
                policy.lock().unwrap().detached = true;
                if policy.lock().unwrap().held.is_empty() { break }
                depart(&state, &policy).await?;
            }
            ready = &mut started, if negotiating => {
                negotiating = false;
                if ready.is_ok() {
                    policy.lock().unwrap().detached = false;
                    state.client_state.jobs.resume_desktop();
                    active = true;
                }
            }
            Some(done) = attachments.join_next() => {
                policy.lock().unwrap().attached.remove(&done.map_err(io::Error::other)?);
            }
            Some(_) = responses.join_next() => {}
            Some(parsed) = requests.join_next() => {
                let Ok(Ok((mut stream, request))) = parsed else { continue };
                let reply = decide(&state, &policy, &request, active);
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
            _ = changes.changed() => {}
        }
    }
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
}

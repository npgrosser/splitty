//! Service-owned process metadata and ordinary pane exit policy.
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use splitty_core::{
    ids::SessionId,
    mux::{Op, SessionEntry},
    protocol::ServerEvent,
    pty::SessionHandle,
};
use tokio::sync::Notify;

/// How often the observer reads process metadata.
const INTERVAL: Duration = Duration::from_millis(500);
/// How long an exited pane waits for its output to end before the exit
/// policy applies anyway, as when a process that outlived the program still
/// holds the terminal open.
const DRAIN_GRACE: Duration = Duration::from_secs(3);

/// Weak ownership lets the service and its terminals shut down normally.
pub(super) fn start(state: &Arc<super::State>) {
    start_every(state, INTERVAL);
}

/// [`start`], reading metadata every `interval`.
pub(crate) fn start_every(state: &Arc<super::State>, interval: Duration) {
    let weak = Arc::downgrade(state);
    let wake = Arc::new(Notify::new());
    tokio::spawn(async move {
        let mut observer = Observer::waking(Arc::clone(&wake));
        let mut interval = tokio::time::interval(interval);
        loop {
            // A program's exit and the end of its output are applied at once,
            // not at the next metadata read.
            tokio::select! {
                _ = interval.tick() => {}
                () = wake.notified() => {}
            }
            let Some(state) = weak.upgrade() else {
                break;
            };
            observer.refresh(&state, Instant::now()).await;
        }
    });
}

#[derive(Default)]
pub(crate) struct Observer {
    exits: HashMap<String, Instant>,
    /// Wakes the observer's loop; without it the observer refreshes only
    /// when called.
    wake: Option<Arc<Notify>>,
    /// The sessions seen, whose end wakes the observer.
    seen: HashMap<String, Seen>,
}

struct Seen {
    session: Weak<dyn SessionHandle>,
    /// Whether the observer saw the program run: then it sees the exit
    /// happen. A program that ended unobserved, as one that exited while no
    /// daemon ran, keeps its pane through the grace, for a client to read
    /// its result.
    ran: bool,
    /// The recorded title of a program that ran before this service did. Its
    /// terminal can have been taken over without the output that set it, and
    /// a program does not repeat its title. It belongs to one process, which
    /// can have another in front for a while, and is gone with it.
    title: Option<(String, Option<u32>)>,
    /// When the title was set that was seen last, and by which process.
    titled: Option<Instant>,
    owner: u32,
    /// The program in the foreground at the last look, 0 for the shell.
    front: u32,
}

/// Wake the observer once `session`'s program has ended and again once its
/// output has, holding neither the session nor the observer's service.
fn watch_end(session: &Arc<dyn SessionHandle>, wake: Arc<Notify>) {
    let mut done = session.done();
    let mut output = session.output_watch();
    let session = Arc::downgrade(session);
    tokio::spawn(async move {
        // An error means the exit watcher is gone, which it only is once the
        // process has exited.
        let _ = done.wait_for(|done| *done).await;
        wake.notify_one();
        while session
            .upgrade()
            .is_some_and(|session| !session.output_complete())
        {
            if output.changed().await.is_err() {
                break;
            }
        }
        wake.notify_one();
    });
}

impl Observer {
    /// An observer whose sessions' ends notify `wake`.
    pub(crate) fn waking(wake: Arc<Notify>) -> Self {
        Self {
            wake: Some(wake),
            ..Self::default()
        }
    }

    /// Note the session of `entry`, `exited` or not, watching its end from the
    /// first time it is seen.
    fn see(
        &mut self,
        entry: &SessionEntry,
        session: &Arc<dyn SessionHandle>,
        exited: bool,
    ) -> &mut Seen {
        let id = entry.id.as_str();
        let current = Arc::downgrade(session);
        if !self
            .seen
            .get(id)
            .is_some_and(|seen| Weak::ptr_eq(&seen.session, &current))
        {
            if let Some(wake) = &self.wake {
                watch_end(session, Arc::clone(wake));
            }
            let seen = Seen {
                session: current,
                ran: false,
                title: entry
                    .display_title
                    .clone()
                    .filter(|_| entry.busy)
                    .map(|title| (title, entry.title_process)),
                titled: None,
                owner: 0,
                front: 0,
            };
            self.seen.insert(id.to_owned(), seen);
        }
        let seen = self.seen.get_mut(id).expect("seen session");
        seen.ran |= !exited;
        seen
    }

    pub(crate) async fn refresh(&mut self, state: &super::State, now: Instant) {
        let _publication = state.client_state.effect_runner.publication.lock().await;
        let workspace = state.mux_store.get_workspace_state();
        let backend = state.client_state.dispatcher.backend();
        let home = dirs::home_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let policy = state
            .config
            .read()
            .expect("settings")
            .terminal
            .close_on_exit
            .clone();
        let known = |id: &String| {
            workspace
                .screens
                .values()
                .any(|screen| screen.sessions.contains_key(&SessionId::from(id.as_str())))
        };
        self.exits.retain(|id, _| known(id));
        self.seen.retain(|id, _| known(id));
        for screen in workspace.screens.values() {
            for entry in screen.sessions.values() {
                let Some(session) = backend.get(entry.id.as_str()) else {
                    continue;
                };
                let mut info = session.title();
                let busy = entry.agent_root || info.busy();
                // The program at the root of such a terminal is no shell, and
                // that of a job rarely is: its titles are its own.
                info.base_shell &= !entry.agent_root && (entry.job_id.is_none() || info.is_shell());
                let job = entry.job_id.as_ref().map(|id| workspace.jobs.get(id));
                let shell_cwd = info.shell.take().and_then(|shell| match job {
                    _ if shell.known => Some(shell.path),
                    // Without a shell, what is opened beside it starts where it
                    // did. Where an agent's own tab did is on record already.
                    Some(job) => job.map(|job| job.launch.cwd.clone()),
                    None => (!entry.agent_root).then_some(shell.path),
                });
                let exited = *session.done().borrow();
                let seen = self.see(entry, &session, exited);
                let ran = seen.ran;
                // A keeper names the program after its output, so a title in
                // that is known by now.
                let mut restored = None;
                if !info.proc.is_empty() && !info.busy() {
                    seen.title = None;
                    session.restore_title(None);
                } else if let Some((title, owner)) =
                    seen.title.as_mut().filter(|_| !info.proc.is_empty())
                {
                    // An older record does not name the process. Then it is the
                    // one found first, unless Splitty can have made the title.
                    let owner = *owner.get_or_insert_with(|| {
                        let made = info.display_title("", &home);
                        let set = made == info.proc && *title != made;
                        if set {
                            info.pid
                        } else {
                            0
                        }
                    });
                    let own = owner != 0 && owner == info.pid;
                    restored = own.then_some(title.as_str());
                    session.restore_title(restored);
                }
                let osc = session.osc_title_watch().borrow().clone();
                let display_title = info.display_title(&osc.title, &home);
                let front = if info.busy() { info.pid } else { 0 };
                if !info.proc.is_empty() {
                    if seen.titled != Some(osc.changed_at) {
                        let first = seen.titled.replace(osc.changed_at).is_none();
                        let recorded = entry.title_process.filter(|_| {
                            first && entry.display_title.as_ref() == Some(&display_title)
                        });
                        seen.owner = match recorded {
                            _ if restored == Some(osc.title.as_str()) => front,
                            Some(owner) => owner,
                            // Another program was in front since the last look
                            // and can have set it.
                            None if ![0, front].contains(&seen.front) => 0,
                            None => front,
                        };
                    }
                    // A program sets its title at its start and is known only
                    // behind its first output, however much that is. Until
                    // then the shell counts as the one in front. A title of the
                    // shell itself is shown for the program just the same.
                    if seen.front == 0 && seen.owner == 0 {
                        seen.owner = front;
                    }
                    seen.front = front;
                }
                let own = !osc.title.is_empty() && seen.owner == front;
                let title_process = Some(if own { front } else { 0 });
                let exit_code = session
                    .process_result()
                    .and_then(|result| result.exit_code)
                    .and_then(|code| i32::try_from(code).ok());
                let close = if exited {
                    let since = *self.exits.entry(entry.id.to_string()).or_insert(now);
                    // An exit seen to happen closes once the output has ended,
                    // which it does after its last byte is recorded.
                    ((ran && session.output_complete())
                        || now.saturating_duration_since(since) >= DRAIN_GRACE)
                        && (policy == "always" || (policy == "graceful" && exit_code == Some(0)))
                        && entry.job_id.is_none()
                        && entry.restart_policy != splitty_core::mux::jobs::RestartPolicy::Never
                } else {
                    false
                };
                let busy = !exited && busy;
                if entry.busy && !busy {
                    // The shell is the foreground process again: the program
                    // that ran ended, and its working, blocked and idle status
                    // records end with it (program-status).
                    session.end_program_status();
                }
                let status = if exited {
                    splitty_core::mux::SessionStatus::Exited
                } else {
                    splitty_core::mux::SessionStatus::Running
                };
                let managed = entry.job_id.is_some()
                    || entry.restart_policy == splitty_core::mux::jobs::RestartPolicy::Never;
                if !close
                    && entry.display_title.as_deref() == Some(&display_title)
                    && entry.title_process == title_process
                    && (info.cwd.is_empty() || entry.cwd.as_deref() == Some(&info.cwd))
                    && (shell_cwd.is_none() || entry.shell_cwd == shell_cwd)
                    && entry.busy == busy
                    && (managed || (entry.status == status && entry.exit_code == exit_code))
                {
                    continue;
                }
                let op = Op::UpdateSessionMetadata {
                    session_id: entry.id.clone(),
                    display_title,
                    title_process,
                    cwd: info.cwd.clone(),
                    shell_cwd,
                    busy,
                    exited,
                    exit_code,
                    close,
                };
                let Ok((effects, (screens, removed))) =
                    state.mux_store.dispatch_inspect(op, |before, after| {
                        let changed = after
                            .screens
                            .values()
                            .filter(|screen| {
                                before
                                    .screens
                                    .get(&screen.id)
                                    .is_some_and(|old| old.revision != screen.revision)
                            })
                            .map(|screen| (screen.id.clone(), screen.revision))
                            .collect::<Vec<_>>();
                        // A screen whose last pane closed on exit went with it.
                        let removed = before
                            .screens
                            .keys()
                            .any(|id| !after.screens.contains_key(id));
                        (changed, removed)
                    })
                else {
                    continue;
                };
                state
                    .client_state
                    .effect_runner
                    .execute(effects, &state.client_state.env)
                    .await;
                // Job lifecycle already publishes its own ordered spawn/nudge batch.
                // Only the folder of its program concerns the windows besides.
                let moved = !info.cwd.is_empty() && entry.cwd.as_ref() != Some(&info.cwd);
                for (screen, _) in screens.into_iter().filter(|_| !managed || moved) {
                    state.client_state.notify_tx.send(&ServerEvent::mux_nudge(
                        "session_metadata".into(),
                        Some(screen.to_string()),
                    ));
                }
                if removed {
                    // Without a screen ID: the workspace's screens changed, and
                    // a client reads them again instead of a screen that is gone.
                    state
                        .client_state
                        .notify_tx
                        .send(&ServerEvent::mux_nudge("session_metadata".into(), None));
                }
            }
        }
    }
}

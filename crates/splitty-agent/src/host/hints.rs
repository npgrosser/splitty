//! Optional, read-only hints. No file scan or native RPC may hold up a panel
//! update, a send, or the detach of a previously selected conversation.
use super::*;
use std::time::Instant;

#[derive(Default)]
struct Values {
    goal: Option<(libagentctl::Goal, Instant)>,
    skills: Vec<Skill>,
    todos: todos::Todos,
    models: Option<ModelCatalog>,
}

pub(super) struct Hints {
    target: Target,
    cwd: Option<String>,
    has_models: bool,
    pub(super) refresh_models: Arc<tokio::sync::Notify>,
    values: watch::Receiver<Values>,
}

impl Hints {
    pub(super) fn project(slot: &mut Option<Self>, host: &Arc<Host>, frame: &mut Frame) {
        let Some((target, s)) = frame
            .target
            .as_ref()
            .zip(frame.selected())
            .filter(|(_, s)| root_session(s) && s.state.source != Some(StateSource::Cached))
        else {
            *slot = None;
            return;
        };
        if slot.as_ref().is_none_or(|old| {
            &old.target != target || old.cwd != s.cwd || old.has_models != model_session(s)
        }) {
            let (tx, values) = watch::channel(Values::default());
            if target.automatic() || s.backend == "codex" {
                let owner = target.clone();
                let sender = tx.clone();
                let host = host.clone();
                let session = s.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = sender.closed() => (),
                        _ = skill_list(host, owner, session, &sender) => (),
                    }
                });
            }
            let todo_sender = tx.clone();
            let refresh_models = Arc::new(tokio::sync::Notify::new());
            if model_session(s) {
                let refresh = refresh_models.clone();
                let host = host.clone();
                let session = s.clone();
                let sender = tx.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = sender.closed() => (),
                        _ = models(host, session, &sender, &refresh) => (),
                    }
                });
            }
            if matches!(s.backend.as_str(), "codex" | "claude") {
                let host = host.clone();
                let session = s.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = tx.closed() => (),
                        _ = goals(host, session, &tx) => (),
                    }
                });
            }
            if s.backend == "claude" {
                let id = s.id.clone();
                let sender = todo_sender;
                tokio::spawn(async move {
                    tokio::select! {
                        _ = sender.closed() => (),
                        _ = todo_list(id, &sender) => (),
                    }
                });
            }
            *slot = Some(Self {
                target: target.clone(),
                cwd: s.cwd.clone(),
                has_models: model_session(s),
                refresh_models,
                values,
            });
        }
        if let Some(hints) = slot {
            let values = hints.values.borrow();
            frame.skills.clone_from(&values.skills);
            frame.todos.clone_from(&values.todos.list);
            frame.todos_beyond = values.todos.done_beyond;
            frame.models.clone_from(&values.models);
            let goal = fresh(&values.goal);
            frame.active_goal = goal.map(|g| g.active);
            let active = goal.filter(|g| g.active);
            frame.goal = active.and_then(|g| g.objective.clone());
        }
    }
}

fn model_session(s: &Session) -> bool {
    s.backend == "codex" && s.state.source == Some(StateSource::Direct) && super::mode(s).is_some()
}

async fn models(
    host: Arc<Host>,
    session: Session,
    tx: &watch::Sender<Values>,
    refresh: &tokio::sync::Notify,
) {
    let Some(backend) = host.adapter("codex") else {
        return;
    };
    loop {
        let catalog = tokio::time::timeout(Duration::from_secs(3), backend.models(&session))
            .await
            .ok()
            .and_then(Result::ok)
            .and_then(bounded_models);
        tx.send_modify(|v| v.models = catalog);
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(30)) => (),
            _ = refresh.notified() => (),
        }
    }
}

fn bounded_models(raw: libagentctl::NativeModels) -> Option<ModelCatalog> {
    let mut seen = BTreeSet::new();
    let choices: Vec<_> = raw
        .choices
        .into_iter()
        .filter(|m| {
            m.efforts.len() <= 16
                && !m.efforts.is_empty()
                && m.efforts.iter().all(|e| e.len() <= 32)
                && seen.insert(m.id.clone())
        })
        .take(128)
        .map(|m| ModelOption {
            id: m.id,
            label: m.label,
            efforts: m.efforts,
            default_effort: m.default_effort,
        })
        .collect();
    (!choices.is_empty()).then_some(ModelCatalog {
        model: raw.model,
        effort: raw.effort,
        choices,
    })
}

fn fresh<T>(goal: &Option<(T, Instant)>) -> Option<&T> {
    let goal = goal.as_ref()?;
    (goal.1.elapsed() < Duration::from_secs(8)).then_some(&goal.0)
}

async fn goals(host: Arc<Host>, session: Session, tx: &watch::Sender<Values>) {
    let Some(backend) = host.adapter(&session.backend) else {
        return;
    };
    loop {
        let goal = tokio::time::timeout(Duration::from_secs(2), backend.goal(&session))
            .await
            .ok()
            .and_then(Result::ok)
            .flatten();
        let pause = if goal.is_some() { 3 } else { 6 };
        tx.send_modify(|v| v.goal = goal.map(|value| (value, Instant::now())));
        tokio::time::sleep(Duration::from_secs(pause)).await;
    }
}

async fn todo_list(session: String, tx: &watch::Sender<Values>) {
    loop {
        let id = session.clone();
        let Ok(todos) = tokio::task::spawn_blocking(move || todos::list(&id)).await else {
            return;
        };
        let pause = if todos.list.is_empty() { 6 } else { 3 };
        tx.send_if_modified(|v| {
            let is_new = v.todos != todos;
            v.todos = todos;
            is_new
        });
        tokio::time::sleep(Duration::from_secs(pause)).await;
    }
}

fn project_cwd(target: &Target, s: &Session) -> Option<std::path::PathBuf> {
    let owner = target.process.as_ref()?;
    #[cfg(target_os = "linux")]
    if background(s) {
        let pid = s.pid?;
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (_, tail) = stat.rsplit_once(") ")?;
        let worker = Identity {
            pid,
            start: tail.split_whitespace().nth(19)?.parse().ok()?,
        };
        let cwd = std::fs::read_link(format!("/proc/{pid}/cwd")).ok()?;
        return (index::live_foreground(owner) && claude::registered(&worker, s)).then_some(cwd);
    }
    (!background(s)).then(|| platform::cwd(owner)).flatten()
}

async fn skill_list(host: Arc<Host>, owner: Target, session: Session, tx: &watch::Sender<Values>) {
    loop {
        let t = owner.clone();
        let s = session.clone();
        let result = tokio::task::spawn_blocking(move || {
            if !t.automatic() {
                return vec![];
            }
            let cwd = project_cwd(&t, &s);
            skills::discover(&s.backend, cwd.as_deref())
        })
        .await;
        let Ok(mut list) = result else { return };
        // Codex can make /proc/<pid>/cwd unreadable. Ask its own service about
        // its verified thread directory. Never use that value for a file scan.
        if session.backend == "codex" && session.state.source == Some(StateSource::Direct) {
            if let Some(backend) = host.adapter("codex") {
                if let Ok(Ok(native)) =
                    tokio::time::timeout(Duration::from_secs(2), backend.skills(&session)).await
                {
                    // A supported provider is authoritative even for an empty list.
                    list.retain(|hint| !hint.token.starts_with('$'));
                    list.extend(
                        native
                            .into_iter()
                            .filter_map(|row| skills::codex(&row.name, &row.description, false)),
                    );
                }
            }
        }
        let mut seen = BTreeSet::new();
        list.retain(|hint| seen.insert(hint.token.clone()));
        list.truncate(128);
        tx.send_modify(|v| v.skills = list);
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_goals_are_never_reported_as_active() {
        let now = Instant::now();
        assert_eq!(fresh(&Some((true, now))), Some(&true));
        assert_eq!(fresh(&Some((false, now))), Some(&false));
        assert_eq!(fresh(&Some((true, now - Duration::from_secs(9)))), None);
    }
}

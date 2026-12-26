//! The helper that reads the conversations of this computer, one for all
//! windows. On Windows it is a process of its own. When it ends, another one
//! follows, and the open chats go on with it.
use super::link::Loss;
use super::*;

/// The pauses before each start, as long as every helper ends at once.
const PAUSES: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(10),
];
/// One that has run for this long did start.
const STARTED: Duration = Duration::from_secs(10);

pub(super) enum Helper {
    Runs {
        hub: Arc<worker::Hub>,
        _end: Task<()>,
    },
    Pauses {
        _start: Task<()>,
    },
    GivenUp,
}
impl Global for Helper {}

/// The service of this computer has ended, and its terminals with it.
struct ServiceEnded;
impl Global for ServiceEnded {}

impl Helper {
    /// None while there is none.
    pub fn hub(cx: &mut App) -> Option<Arc<worker::Hub>> {
        if !cx.has_global::<Self>() && !cx.has_global::<ServiceEnded>() {
            // This host is a part of the app and ends with it.
            #[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
            cx.on_app_quit(|cx| {
                let end = match cx.remove_global::<Self>() {
                    Self::Runs { hub, .. } => Some(hub.gone()),
                    _ => None,
                };
                async move {
                    if let Some(end) = end {
                        end.await;
                    }
                }
            })
            .detach();
            Self::start(0, cx);
        }
        match cx.try_global()? {
            Self::Runs { hub, .. } => Some(hub.clone()),
            _ => None,
        }
    }

    /// Why there is none.
    pub fn loss(cx: &App) -> Loss {
        match cx.try_global() {
            _ if cx.has_global::<ServiceEnded>() => Loss::Offline,
            Some(Self::GivenUp) => Loss::Helper,
            _ => Loss::Away,
        }
    }

    /// The user wants to have it once more.
    pub fn try_again(cx: &mut App) {
        if Self::loss(cx) == Loss::Helper {
            Self::start(0, cx);
        }
    }

    /// Starts one after so many `failures` in a row.
    fn start(failures: usize, cx: &mut App) {
        let hub = Arc::new(new_hub());
        let (end, since) = (hub.gone(), cx.background_executor().now());
        let _end = cx.spawn(async move |cx| {
            end.await;
            cx.update(|cx| {
                let now = cx.background_executor().now();
                let has_started = now.duration_since(since) >= STARTED;
                Self::ended(if has_started { 0 } else { failures + 1 }, cx);
            });
        });
        cx.set_global(Self::Runs { hub, _end });
    }

    fn ended(failures: usize, cx: &mut App) {
        let next = match PAUSES.get(failures).copied() {
            _ if cx.has_global::<ServiceEnded>() => Self::GivenUp,
            Some(pause) => Self::Pauses {
                _start: cx.spawn(async move |cx| {
                    cx.background_executor().timer(pause).await;
                    cx.update(|cx| Self::start(failures, cx));
                }),
            },
            None => Self::GivenUp,
        };
        cx.set_global(next);
    }
}

/// Without the service no chat of this computer can go on. Another helper would
/// only bring back a WSL that somebody has shut down.
pub(in crate::workspace) fn service_ended(cx: &mut App) {
    if cx.has_global::<ServiceEnded>() {
        return;
    }
    cx.set_global(ServiceEnded);
    if let Some(Helper::Pauses { .. }) = cx.try_global() {
        cx.set_global(Helper::GivenUp);
    }
}

impl Workspace {
    /// The chats of this computer go on when there is another helper.
    pub(in crate::workspace) fn follow_helper(window: &mut Window, cx: &mut Context<Self>) {
        let follow = cx.observe_global_in::<Helper>(window, |this, window, cx| {
            this.sync_agents(cx);
            this.join_agents(window, cx);
            cx.notify();
        });
        follow.detach();
    }
}

#[cfg(not(test))]
fn new_hub() -> worker::Hub {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let hub = worker::Hub::start();
    #[cfg(windows)]
    let hub = worker::Hub::start_wsl(crate::startup::agent_command());
    hub
}

#[cfg(test)]
thread_local! {
    /// What the next helpers of a test are.
    pub(super) static NEXT: std::cell::RefCell<std::collections::VecDeque<worker::Hub>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

#[cfg(test)]
fn new_hub() -> worker::Hub {
    let next = NEXT.with_borrow_mut(|next| next.pop_front());
    next.unwrap_or_else(worker::Hub::start_fake)
}

//! Start the app after service loss, or alongside a running older desktop.
use super::*;

#[cfg(not(test))]
use crate::startup::{start_again, start_fresh};

/// Another instance of the application is being started. Every window offers
/// it, and one is enough for all of them.
struct Starting;
impl Global for Starting {}

pub(super) fn is_starting(cx: &App) -> bool {
    cx.has_global::<Starting>()
}

/// Ends the application and its worker.
pub(super) fn end_application(stopping: &AtomicBool, cx: &mut App) {
    stopping.store(true, Ordering::Release);
    cx.quit();
}

impl Workspace {
    /// The service of this computer has ended. What the window shows stays, and
    /// what could only be done with the service goes.
    pub(super) fn service_ended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        agent::service_ended(cx);
        self.dismiss_templates(window, cx);
        self.close_drawer_popover(window, cx);
        self.leave_ports(window, cx);
        if self.hosts.drop_form() {
            window.close_dialog(cx);
        }
    }

    /// Starts the application again. This one ends once that runs. Until then it
    /// keeps what it shows.
    pub(super) fn start_again(&mut self, cx: &mut Context<Self>) {
        let hosts = self.model.as_ref().and_then(WindowWorkspace::hosts_left);
        let hosts = hosts.map(<[String]>::to_vec);
        self.launch_desktop(move || start_again(hosts), Some(self.stopping.clone()), cx);
    }

    pub(super) fn open_fresh_desktop(&mut self, cx: &mut Context<Self>) {
        self.launch_desktop(start_fresh, None, cx);
    }

    fn launch_desktop(
        &mut self,
        launch: impl FnOnce() -> std::io::Result<()> + Send + 'static,
        stop_on_success: Option<Arc<AtomicBool>>,
        cx: &mut Context<Self>,
    ) {
        if is_starting(cx) {
            return;
        }
        cx.set_global(Starting);
        cx.refresh_windows();
        let start = cx.background_spawn(async move { launch() });
        let this = cx.weak_entity();
        // This window may close before the other instance runs, so all of them
        // hear of a failure.
        let app: &mut App = cx;
        app.spawn(async move |cx| {
            let started = start.await;
            cx.update(|cx| match (started, stop_on_success) {
                (Ok(()), Some(stopping)) => end_application(&stopping, cx),
                (Ok(()), None) => {
                    cx.remove_global::<Starting>();
                    cx.refresh_windows();
                }
                (Err(error), stop) => {
                    cx.remove_global::<Starting>();
                    cx.refresh_windows();
                    let mut views = crate::windows::Windows::views(cx);
                    views.extend(this.upgrade());
                    for view in views {
                        view.update(cx, |view, cx| {
                            if stop.is_some() {
                                view.status =
                                    format!("Splitty could not be started again: {error}");
                                cx.notify();
                            } else {
                                view.show_handoff_notice(
                                    format!("Could not open a new desktop. {error}"),
                                    cx,
                                );
                            }
                        });
                    }
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static FRESH: RefCell<std::collections::VecDeque<std::io::Result<()>>> =
        const { RefCell::new(std::collections::VecDeque::new()) };
    /// What the next starts of a test come to.
    pub(super) static STARTS: RefCell<std::collections::VecDeque<std::io::Result<()>>> =
        const { RefCell::new(std::collections::VecDeque::new()) };
    /// The hosts that the last start was to open again.
    pub(super) static HOSTS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

#[cfg(test)]
fn start_fresh() -> std::io::Result<()> {
    FRESH
        .with_borrow_mut(|starts| starts.pop_front())
        .expect("expected a fresh desktop")
}

#[cfg(test)]
fn start_again(hosts: Option<Vec<String>>) -> std::io::Result<()> {
    HOSTS.set(hosts);
    let start = STARTS.with_borrow_mut(|starts| starts.pop_front());
    start.expect("a test says what comes of it")
}

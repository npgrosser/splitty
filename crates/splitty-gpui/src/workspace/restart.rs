//! The way on where the service of this computer has ended or could not be
//! started: the application starts again, as an ordinary launch.
use super::*;

#[cfg(not(test))]
use crate::startup::start_again;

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

    /// The hosts that have Screens in any window.
    fn open_hosts(&self, cx: &Context<Self>) -> Vec<String> {
        let mut others = crate::windows::Windows::views(cx);
        others.retain(|view| view.entity_id() != cx.entity_id());
        let others = others.iter().map(|view| &view.read(cx).model);
        let models = others.chain([&self.model]).flatten();
        let hosts = models.flat_map(WindowWorkspace::open_hosts);
        hosts.map(str::to_owned).collect()
    }

    /// Starts the application again. This one ends once that runs. Until then it
    /// keeps what it shows.
    pub(super) fn start_again(&mut self, cx: &mut Context<Self>) {
        if is_starting(cx) {
            return;
        }
        cx.set_global(Starting);
        cx.refresh_windows();
        let hosts = self.open_hosts(cx);
        let start = cx.background_spawn(async move { start_again(hosts) });
        let stopping = self.stopping.clone();
        let this = cx.weak_entity();
        // This window may close before the other instance runs, so all of them
        // hear of a failure.
        let app: &mut App = cx;
        app.spawn(async move |cx| {
            let started = start.await;
            cx.update(|cx| match started {
                Ok(()) => end_application(&stopping, cx),
                Err(error) => {
                    cx.remove_global::<Starting>();
                    let mut views = crate::windows::Windows::views(cx);
                    views.extend(this.upgrade());
                    for view in views {
                        view.update(cx, |view, cx| {
                            view.status = format!("Splitty could not be started again: {error}");
                            cx.notify();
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
    /// What the next starts of a test come to.
    pub(super) static STARTS: RefCell<std::collections::VecDeque<std::io::Result<()>>> =
        const { RefCell::new(std::collections::VecDeque::new()) };
    /// The hosts that the last start was to open again.
    pub(super) static HOSTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn start_again(hosts: Vec<String>) -> std::io::Result<()> {
    HOSTS.set(hosts);
    let start = STARTS.with_borrow_mut(|starts| starts.pop_front());
    start.expect("a test says what comes of it")
}

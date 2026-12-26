//! The way on where the service of this computer has ended or could not be
//! started: the application starts again, as an ordinary launch.
use super::*;

#[cfg(not(test))]
use crate::startup::start_again;

impl Workspace {
    /// Starts the application again. This one ends once that runs. Until then it
    /// keeps what it shows.
    pub(super) fn start_again(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.starts_again, true) {
            return;
        }
        let start = cx.background_spawn(async { start_again() });
        cx.spawn(async move |this, cx| {
            let started = start.await;
            let _ = this.update(cx, |this, cx| match started {
                Ok(()) => {
                    this.stop();
                    cx.quit();
                }
                Err(error) => {
                    this.starts_again = false;
                    this.status = format!("Splitty could not be started again: {error}");
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
thread_local! {
    /// What the next starts of a test come to.
    pub(super) static STARTS: RefCell<std::collections::VecDeque<std::io::Result<()>>> =
        const { RefCell::new(std::collections::VecDeque::new()) };
}

#[cfg(test)]
fn start_again() -> std::io::Result<()> {
    let start = STARTS.with_borrow_mut(|starts| starts.pop_front());
    start.expect("a test says what comes of it")
}

//! The daemon of the machine that the app runs on. Whoever works there over SSH
//! from elsewhere uses it, and the app offers its Screens when the user is back.
use super::{Hub, Running, Screen};
use splitty_core::native_api::directory::{Directory, DirectoryHost, DirectoryScreen};
use splitty_remote::ssh::{SshTarget, OWN_MACHINE};
use std::time::{Duration, Instant};

/// Several windows ask at the same time.
const FRESH: Duration = Duration::from_secs(1);
/// The list of hosts does not wait longer for a daemon that is stuck.
const LIMIT: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct OwnDaemon {
    offered: bool,
    last: tokio::sync::Mutex<Option<(Instant, Vec<Screen>)>>,
}

impl Hub {
    /// For the service of an app. A daemon does not offer itself.
    pub fn with_own_daemon(mut self) -> Self {
        self.own.offered = true;
        self
    }

    /// [`Hub::directory`] with the Screens that the daemon of this machine has
    /// now. It starts none, and one without Screens is left out.
    pub async fn current_directory(&self) -> Directory {
        let screens = self.own_screens().await;
        let mut directory = self.directory();
        if !screens.is_empty() {
            let mut own = DirectoryHost::new(OWN_MACHINE);
            own.screens = screens
                .into_iter()
                .map(|screen| DirectoryScreen::new(screen.id, screen.name, screen.panes as u64))
                .collect();
            directory.hosts.insert(0, own);
        }
        directory
    }

    async fn own_screens(&self) -> Vec<Screen> {
        if !self.own.offered || !self.connector.has_own_daemon() {
            return Vec::new();
        }
        let mut last = self.own.last.lock().await;
        if let Some((_, screens)) = last.as_ref().filter(|(at, _)| at.elapsed() < FRESH) {
            return screens.clone();
        }
        let ask = async {
            let own = SshTarget::own_machine();
            let context = splitty_transport::queue::Context::default();
            let on_install = Box::new(|_: &str| {});
            let prepared = self
                .connector
                .prepare(&own, Running::Keep, on_install, &context)
                .await
                .ok()?;
            let answer = self
                .connector
                .handshake(&own, &prepared, false, &context)
                .await
                .ok()?;
            Some(answer.screens.clone())
        };
        let screens = tokio::time::timeout(LIMIT, ask).await;
        let screens = screens.ok().flatten().unwrap_or_default();
        *last = Some((Instant::now(), screens.clone()));
        screens
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::hub::{failure::Code, testing::ScriptedHost, ForwardError};
    use splitty_core::protocol::PROTOCOL_VERSION;

    fn targets(directory: &Directory) -> Vec<&str> {
        directory.hosts.iter().map(|h| h.target.as_str()).collect()
    }

    #[tokio::test]
    async fn a_running_daemon_is_offered_with_its_screens_and_none_is_started() {
        let dir = tempfile::tempdir().unwrap();
        let hub = |host: &ScriptedHost| Hub::new(Box::new(host.clone()), dir.path().into(), None);
        let idle = ScriptedHost::new(dir.path());
        let none = hub(&idle).with_own_daemon().current_directory().await;
        assert!(none.hosts.is_empty());
        assert!(!idle.runs_a_daemon(), "the offer starts nothing");

        let host = ScriptedHost::new(dir.path()).with_daemon("0.1.0", PROTOCOL_VERSION);
        // The service of a daemon does not offer itself.
        assert!(hub(&host).current_directory().await.hosts.is_empty());
        assert!(host.asked().is_empty());
        let hub = hub(&host).with_own_daemon();
        let offered = hub.current_directory().await;
        assert_eq!(targets(&offered), [OWN_MACHINE]);
        assert_eq!(offered.hosts[0].screens[0].name.as_deref(), Some("api"));
        // What was seen once is no host to connect to later.
        hub.observe_handshake(OWN_MACHINE, &[]);
        assert!(hub.directory().hosts.is_empty());
    }

    #[tokio::test]
    async fn a_daemon_that_ended_since_the_offer_is_not_started_again() {
        let dir = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(dir.path());
        let hub = Hub::new(Box::new(host.clone()), dir.path().into(), None).with_own_daemon();
        let (progress, _reports) = tokio::sync::mpsc::channel(8);
        let context = splitty_transport::queue::Context::default();
        let reached = hub
            .reach(SshTarget::own_machine(), false, progress, &context)
            .await;
        let error = reached.err().expect("no daemon runs");
        assert_eq!(error.failure(OWN_MACHINE).code, Code::Daemon, "{error}");
        assert!(!host.runs_a_daemon());
    }

    #[tokio::test]
    async fn ports_of_the_own_machine_are_neither_forwarded_nor_shared() {
        let dir = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(dir.path()).with_daemon("0.1.0", PROTOCOL_VERSION);
        let hub = Hub::new(Box::new(host.clone()), dir.path().into(), None).with_own_daemon();
        for refused in [
            hub.open_forward(OWN_MACHINE, 5173).await.err(),
            hub.save_forward(OWN_MACHINE, 5173, None, None).await.err(),
            hub.save_reverse(OWN_MACHINE, 5173, None).await.err(),
        ] {
            assert!(matches!(refused, Some(ForwardError::OwnMachine)));
        }
        assert!(!hub.forwards.open_automatically(OWN_MACHINE, 5173));
        assert!(host.asked().is_empty());
    }
}

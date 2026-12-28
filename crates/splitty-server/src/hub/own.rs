//! The daemon of the machine that the app runs on. Whoever works there over SSH
//! from elsewhere uses it, and the app offers its Screens when the user is back.
use super::{usable, Hub, Running, Screen};
use splitty_core::native_api::directory::{Directory, DirectoryHost, DirectoryScreen};
use splitty_core::native_api::remembered::{MAX_ID, MAX_NAME, MAX_SCREENS};
use splitty_remote::ssh::{SshTarget, OWN_MACHINE};
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// Several windows ask at the same time.
const FRESH: Duration = Duration::from_secs(1);
/// The list of hosts does not wait longer for a daemon that is stuck.
const LIMIT: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct OwnDaemon {
    offered: bool,
    last: tokio::sync::Mutex<Option<(Instant, Vec<DirectoryScreen>)>>,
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
            own.screens = screens;
            directory.own_daemon = Some(own);
        }
        directory
    }

    async fn own_screens(&self) -> Vec<DirectoryScreen> {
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
            let on_install = || -> Box<dyn FnOnce(&str) + Send> { Box::new(|_| {}) };
            let answer = self
                .discover(&own, Running::Keep, &on_install, &|| Ok(()), &context)
                .await;
            let (_, answer) = answer.ok()?;
            usable(own.name(), &answer).then(|| offered(&answer.screens))
        };
        let screens = tokio::time::timeout(LIMIT, ask).await;
        let screens = screens.ok().flatten().unwrap_or_default();
        *last = Some((Instant::now(), screens.clone()));
        screens
    }
}

/// The Screens as a directory may have them. The daemon names them freely, and
/// a client refuses a directory that goes beyond its limits.
fn offered(screens: &[Screen]) -> Vec<DirectoryScreen> {
    let mut seen = HashSet::new();
    screens
        .iter()
        .filter(|s| (1..=MAX_ID).contains(&s.id.chars().count()) && seen.insert(s.id.as_str()))
        .take(MAX_SCREENS)
        .map(|s| {
            let name = s.name.as_ref();
            let name = name.map(|name| name.chars().take(MAX_NAME).collect());
            DirectoryScreen::new(s.id.clone(), name, s.panes as u64)
        })
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::hub::{failure::Code, testing::free_port, testing::ScriptedHost, ForwardError};
    use splitty_core::protocol::PROTOCOL_VERSION;

    #[tokio::test]
    async fn a_running_daemon_is_offered_with_its_screens_and_none_is_started() {
        let dir = tempfile::tempdir().unwrap();
        let hub = |host: &ScriptedHost| Hub::new(Box::new(host.clone()), dir.path().into(), None);
        let idle = ScriptedHost::new(dir.path());
        let none = hub(&idle).with_own_daemon().current_directory().await;
        assert_eq!(none.own_daemon, None);
        assert!(!idle.runs_a_daemon(), "the offer starts nothing");

        let host = ScriptedHost::new(dir.path()).with_daemon("0.1.0", PROTOCOL_VERSION);
        // The service of a daemon does not offer itself.
        assert_eq!(hub(&host).current_directory().await.own_daemon, None);
        assert!(host.asked().is_empty());
        let hub = hub(&host).with_own_daemon();
        let offered = hub.current_directory().await;
        let own = offered.own_daemon.expect("the offer");
        assert_eq!(own.target, OWN_MACHINE);
        assert_eq!(own.screens[0].name.as_deref(), Some("api"));
        assert!(offered.hosts.is_empty(), "older clients refuse it there");
        // What was seen once is no host to connect to later.
        hub.observe_handshake(OWN_MACHINE, &[]);
        let order = serde_json::json!({"order": [OWN_MACHINE, "vm1"]});
        hub.set_host_order(order).unwrap();
        assert_eq!(hub.directory().order, ["vm1"]);
        assert!(hub.directory().hosts.is_empty());
    }

    #[tokio::test]
    async fn a_daemon_that_this_app_cannot_use_is_not_offered() {
        let dir = tempfile::tempdir().unwrap();
        for (other, offers) in [
            (
                ScriptedHost::new(dir.path()).with_daemon("9.0.0", 99),
                false,
            ),
            // Its own server is too old to answer, and this one can ask it.
            (
                ScriptedHost::new(dir.path())
                    .with_daemon("0.0.9", PROTOCOL_VERSION)
                    .with_daemon_server()
                    .with_silent_daemon_server(),
                true,
            ),
        ] {
            let hub = Hub::new(Box::new(other), dir.path().into(), None).with_own_daemon();
            let offered = hub.current_directory().await.own_daemon;
            assert_eq!(offered.is_some(), offers);
        }
    }

    #[test]
    fn screens_beyond_the_limits_of_a_directory_are_cut() {
        let screen = |id: String, name: String| Screen {
            id,
            name: Some(name),
            panes: 1,
        };
        let long = "n".repeat(MAX_NAME + 1);
        let mut screens = vec![
            screen("a".into(), long.clone()),
            screen("a".into(), "twice".into()),
            screen(String::new(), "no id".into()),
            screen("i".repeat(MAX_ID + 1), "long id".into()),
        ];
        let first = offered(&screens);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].name.as_deref(), Some(&long[..MAX_NAME]));
        screens.extend((0..MAX_SCREENS).map(|n| screen(n.to_string(), String::new())));
        assert_eq!(offered(&screens).len(), MAX_SCREENS);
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
        // Not by rules in a file either.
        let port = free_port().into();
        hub.save_forward("vm1", port, None, None).await.unwrap();
        hub.save_reverse("vm1", port, Some(3000)).await.unwrap();
        for file in ["remote-forwards.json", "remote-reverse-forwards.json"] {
            let file = dir.path().join(file);
            let rules = std::fs::read_to_string(&file).unwrap();
            assert!(rules.contains("vm1"));
            std::fs::write(file, rules.replace("vm1", OWN_MACHINE)).unwrap();
        }
        let hub = Hub::new(Box::new(host.clone()), dir.path().into(), None);
        assert_eq!(hub.forward_preferences().forwards.len(), 1);
        assert_eq!(hub.reverse_preferences().forwards.len(), 1);
        hub.forwards.restore(OWN_MACHINE);
        hub.reverses.restore(OWN_MACHINE);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(host.asked().is_empty());
    }
}

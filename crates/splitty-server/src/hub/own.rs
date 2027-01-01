//! The daemon of the machine that the app runs on. Whoever works there over SSH
//! from elsewhere uses it, and the app offers its Screens when the user is back.
//! It goes on with its version when the app is updated, so the app names that too.
use super::{running, usable, Hub, Running, Screen, VERSION};
use splitty_core::native_api::directory::{
    valid_version, Directory, DirectoryHost, DirectoryScreen,
};
use splitty_core::native_api::remembered::{MAX_ID, MAX_NAME, MAX_SCREENS};
use splitty_remote::handshake::Handshake;
use splitty_remote::ssh::{SshTarget, OWN_MACHINE};
use splitty_remote::tunnel::older;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Several windows ask at the same time.
const FRESH: Duration = Duration::from_secs(1);
/// The list of hosts does not wait longer for a daemon that is stuck.
const LIMIT: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct OwnDaemon {
    offered: bool,
    /// How many connections have reached it. Each may have replaced it.
    reached: AtomicU64,
    /// The answer, and the count from before it was asked for.
    last: tokio::sync::Mutex<Option<(Instant, u64, Option<DirectoryHost>)>>,
}

impl Hub {
    /// For the service of an app. A daemon does not offer itself.
    pub fn with_own_daemon(mut self) -> Self {
        self.own.offered = true;
        self
    }

    /// [`Hub::directory`] with the daemon that runs on this machine now. It
    /// starts none.
    pub async fn current_directory(&self) -> Directory {
        let own = self.own_daemon().await;
        let mut directory = self.directory();
        directory.own_daemon = own;
        directory
    }

    /// A connection has reached the daemon of this machine. What was known of it
    /// is over, also where somebody is asking just now.
    pub(super) fn observe_own_daemon(&self) {
        self.own.reached.fetch_add(1, Ordering::Relaxed);
        self.changes.send();
    }

    async fn own_daemon(&self) -> Option<DirectoryHost> {
        if !self.own.offered || !self.connector.has_own_daemon() {
            return None;
        }
        let mut last = self.own.last.lock().await;
        let reached = self.own.reached.load(Ordering::Relaxed);
        let fresh = |at: &Instant, seen: &u64| at.elapsed() < FRESH && *seen == reached;
        if let Some((_, _, own)) = last.as_ref().filter(|(at, seen, _)| fresh(at, seen)) {
            return own.clone();
        }
        let ask = async {
            let own = SshTarget::own_machine();
            let context = splitty_transport::queue::Context::default();
            let on_install = || -> Box<dyn FnOnce(&str) + Send> { Box::new(|_| {}) };
            let answer = self
                .discover(&own, Running::Keep, &on_install, &|| Ok(()), &context)
                .await;
            let (_, answer) = answer.ok()?;
            named(own.name(), &answer)
        };
        let own = tokio::time::timeout(LIMIT, ask).await.ok().flatten();
        *last = Some((Instant::now(), reached, own.clone()));
        own
    }
}

/// One that this version cannot use shows none of its Screens. It is named
/// while it is older, since this version can replace it.
fn named(name: &str, answer: &Handshake) -> Option<DirectoryHost> {
    let version = &running(name, answer).ok()?.version;
    let usable = usable(name, answer);
    if !usable && !older(version, VERSION) {
        return None;
    }
    let mut own = DirectoryHost::new(OWN_MACHINE);
    own.version = Some(version.clone()).filter(|version| valid_version(version));
    if usable {
        own.screens = offered(&answer.screens);
    }
    Some(own)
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
        assert_eq!(own.version.as_deref(), Some("0.1.0"));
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
    async fn a_daemon_that_this_app_cannot_use_is_named_while_it_is_older() {
        let dir = tempfile::tempdir().unwrap();
        let host = || ScriptedHost::new(dir.path());
        // Its own server is too old to answer, and this one can ask it.
        let silent = host()
            .with_daemon("0.0.9", PROTOCOL_VERSION)
            .with_daemon_server()
            .with_silent_daemon_server();
        for (other, seen) in [
            (host().with_daemon("9.0.0", 99), None),
            (host().with_daemon("unknown", 99), None),
            (host().with_daemon("0.0.9", 99), Some((Some("0.0.9"), 0))),
            (host().with_legacy_daemon(None), Some((Some("0.1.27"), 0))),
            (silent, Some((Some("0.0.9"), 1))),
            (
                host().with_daemon("0.0.9\n", PROTOCOL_VERSION),
                Some((None, 1)),
            ),
        ] {
            let hub = Hub::new(Box::new(other), dir.path().into(), None).with_own_daemon();
            let own = hub.current_directory().await.own_daemon;
            let own = own.as_ref();
            assert_eq!(
                own.map(|own| (own.version.as_deref(), own.screens.len())),
                seen
            );
        }
    }

    #[tokio::test]
    async fn a_daemon_without_screens_is_named_and_an_answer_ends_with_a_connection() {
        let dir = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(dir.path())
            .with_keeping_daemon("0.0.9", PROTOCOL_VERSION)
            .without_screens();
        let hub = Hub::new(Box::new(host.clone()), dir.path().into(), None).with_own_daemon();
        let own = || async { hub.current_directory().await.own_daemon.expect("named") };
        let seen = own().await;
        assert_eq!(seen.version.as_deref(), Some("0.0.9"));
        assert!(seen.screens.is_empty());
        let asked = host.asked().len();
        assert_eq!(own().await, seen);
        assert_eq!(host.asked().len(), asked, "several windows ask at once");
        let mut changes = hub.changes();
        changes.borrow_and_update();
        let (progress, _reports) = tokio::sync::mpsc::channel(8);
        let context = splitty_transport::queue::Context::default();
        let reached = hub
            .reach(SshTarget::own_machine(), true, progress, &context)
            .await
            .expect("updated");
        assert!(
            changes.has_changed().unwrap(),
            "every window reads it again"
        );
        assert_eq!(own().await.version.as_deref(), Some(VERSION));
        let _ = reached.bridge.finish().await;
    }

    /// The daemon has been replaced, and the connection to the new one fails.
    #[tokio::test]
    async fn a_replaced_daemon_is_read_again_also_without_a_connection() {
        let dir = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(dir.path())
            .with_keeping_daemon("0.0.9", PROTOCOL_VERSION)
            .with_bridge("exit 1");
        let hub = Hub::new(Box::new(host), dir.path().into(), None).with_own_daemon();
        let version = || async { hub.current_directory().await.own_daemon.unwrap().version };
        assert_eq!(version().await.as_deref(), Some("0.0.9"));
        let mut changes = hub.changes();
        changes.borrow_and_update();
        let (progress, _reports) = tokio::sync::mpsc::channel(8);
        let context = splitty_transport::queue::Context::default();
        let reached = hub.reach(SshTarget::own_machine(), true, progress, &context);
        assert!(reached.await.is_err(), "the bridge ends at once");
        assert!(
            changes.has_changed().unwrap(),
            "every window reads it again"
        );
        assert_eq!(version().await.as_deref(), Some(VERSION));
    }

    #[tokio::test]
    async fn a_daemon_of_another_transport_is_named_and_comes_with_its_update() {
        let dir = tempfile::tempdir().unwrap();
        let host = ScriptedHost::new(dir.path())
            .with_keeping_daemon("0.0.9", PROTOCOL_VERSION)
            .with_foreign_transport();
        let hub = Hub::new(Box::new(host), dir.path().into(), None).with_own_daemon();
        let own = hub.current_directory().await.own_daemon.expect("named");
        assert_eq!(own.version.as_deref(), Some("0.0.9"));
        assert!(own.screens.is_empty());
        let reach = |update| {
            let (progress, _reports) = tokio::sync::mpsc::channel(8);
            let context = splitty_transport::queue::Context::default();
            let hub = &hub;
            async move {
                hub.reach(SshTarget::own_machine(), update, progress, &context)
                    .await
            }
        };
        let refused = reach(false).await.err().expect("another transport");
        let failure = refused.failure(OWN_MACHINE);
        assert_eq!(failure.code, Code::Incompatible, "{failure:?}");
        assert_eq!(failure.version.as_deref(), Some("0.0.9"));
        assert!(failure.message.contains("transport"), "{failure:?}");
        let update = failure.update.expect("what an update would do");
        assert!(update.available && update.keeps_sessions);
        let reached = reach(true).await.expect("updated");
        let _ = reached.bridge.finish().await;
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

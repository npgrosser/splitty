//! The names that the user may say, for the recognition of speech: those of
//! this window first, then common programs and what is on other hosts.
use super::*;
use crate::workspace::drawer::split_title_icon;
use splitty_client_core::hub::OWN_MACHINE;
use splitty_client_core::workspace::{SourceId, SourceStatus};

/// A configuration of SSH can name any number of hosts.
const MAX_AWAY: usize = 40;
/// So many screens are named of a host that is not connected.
const MAX_SEEN: usize = 12;
/// Programs that nobody writes as they sound.
const PROGRAMS: [&str; 16] = [
    "htop",
    "nvtop",
    "btop",
    "lazygit",
    "lazydocker",
    "journalctl",
    "docker compose",
    "kubectl",
    "k9s",
    "cargo watch",
    "npm run dev",
    "pnpm",
    "neovim",
    "tail -f",
    "Claude Code",
    "Codex",
];

/// A host without the account on it.
fn machine(target: &str) -> &str {
    target.rsplit('@').next().unwrap_or(target)
}

/// What each host is called: as the user has named it, or else without the
/// account on it. It is the next of these where an earlier one has that name, or
/// where another one is reached by it. In the end the account tells it from
/// another one on the same host, and only there. Otherwise a number does.
fn names_of_their_own(hosts: &[(&str, Option<&str>)]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (target, alias) in hosts {
        let others = hosts.iter().map(|(other, _)| *other);
        let others: Vec<_> = others.filter(|other| other != target).collect();
        let is_free = |name: &String| {
            let reaches = |other: &&str| hosts::display(other) == *name;
            !names.contains(name) && !others.iter().any(reaches)
        };
        let host = machine(target);
        let shorter = alias.iter().copied().chain([host]);
        let name = shorter.map(hosts::display).find(is_free);
        let name = name.unwrap_or_else(|| {
            if others.iter().any(|other| machine(other) == host) {
                return hosts::display(target);
            }
            let numbered = (2..).map(|n| format!("{} ({n})", hosts::display(host)));
            numbered.into_iter().find(is_free).unwrap_or_default()
        });
        names.push(name);
    }
    names
}

/// A host as the user speaks of it.
pub(super) struct Known {
    pub(super) name: String,
    /// Where SSH goes.
    pub(super) target: String,
    /// Its place in this window, where it has one.
    pub(super) source: Option<(SourceId, SourceStatus)>,
}

impl Known {
    fn is_away(&self) -> bool {
        use SourceStatus::{Connecting, Ready, Reconnecting};
        let status = self.source.map(|(_, status)| status);
        !matches!(status, Some(Ready | Connecting | Reconnecting))
    }
}

impl Workspace {
    /// The hosts of this window and then the others that the user knows, each
    /// with a name of its own.
    pub(super) fn voice_hosts(&self) -> Vec<Known> {
        let Some(model) = &self.model else {
            return Vec::new();
        };
        let hosts = model.hosts();
        let near = hosts.filter(|host| !host.action_target().is_desktop());
        let near = near.map(|host| {
            let target = host.action_target();
            let source = (target.source_id(), host.status());
            (target.target(), Some(source))
        });
        let near: Vec<_> = near.collect();
        let saved = self.hosts.snapshot().into_iter();
        let saved = saved.flat_map(|saved| &saved.directory().hosts);
        let saved = saved.map(|host| (host.target.as_str(), None));
        let is_near = |target: &str| near.iter().any(|(near, _)| *near == target);
        let far = saved.filter(|(target, _)| *target != OWN_MACHINE && !is_near(target));
        let far: Vec<_> = far.collect();
        let all: Vec<_> = near.into_iter().chain(far).collect();
        let named = all.iter().map(|(target, _)| {
            let alias = self.hosts.accepted_alias(model.lifecycle_token(), target);
            (*target, alias.filter(|alias| !alias.is_empty()))
        });
        let names = names_of_their_own(&named.collect::<Vec<_>>());
        let hosts = all.into_iter().zip(names);
        let hosts = hosts.map(|((target, source), name)| Known {
            name,
            target: target.to_owned(),
            source,
        });
        hosts.collect()
    }

    /// The Screens that ran on a host when it was last connected, as far as
    /// they have a name: id and name.
    pub(super) fn seen_screens(&self, target: &str) -> Vec<(String, String)> {
        let saved = self.hosts.snapshot().into_iter();
        let mut hosts = saved.flat_map(|saved| &saved.directory().hosts);
        let host = hosts.find(|host| host.target == target);
        let screens = host.into_iter().flat_map(|host| &host.screens);
        let named = screens.filter_map(|screen| {
            let name = screen.name.as_deref().filter(|name| !name.is_empty())?;
            Some((screen.id.clone(), hosts::display(name)))
        });
        named.collect()
    }

    /// The Screens that run on a connected host and are not open here.
    pub(super) fn closed_screens(&self, host: &Known) -> Vec<(ScreenKey, String)> {
        let closed = self.unopened_host_screens(&host.target);
        let source = host.source.and_then(|(id, _)| self.model_for_source(id));
        let catalog = source.and_then(SourceWorkspace::live_catalog);
        let catalog = catalog.unwrap_or_default();
        let named = |key: ScreenKey| {
            let mut all = catalog.iter();
            let screen = all.find(|screen| screen.id.as_str() == key.screen_id())?;
            let name = screen.name.as_deref().filter(|name| !name.is_empty())?;
            Some((key, hosts::display(name)))
        };
        let keys = closed.into_iter().flat_map(|(_, keys)| keys);
        keys.filter_map(named).collect()
    }

    /// The titles that the agents of a Screen have given their sessions.
    fn session_titles(&self, screen: &ScreenKey, cx: &App) -> Vec<String> {
        let source = self.model_for_source(screen.source_id());
        let state = source.and_then(|source| source.screen(screen.screen_id())?.snapshot());
        let Some((source, state)) = source.zip(state) else {
            return Vec::new();
        };
        let panes = state.panes.iter().filter(|(id, _)| {
            let pane = source.pane_key(id.as_str());
            self.pane_agent(&pane, cx).is_some()
        });
        let titles = panes.filter_map(|(_, pane)| pane.title.as_deref());
        let titles = titles.map(|title| split_title_icon(title).1.trim());
        let titles = titles.filter(|title| !title.is_empty());
        titles.map(hosts::display).collect()
    }

    /// All of them, the likeliest first. The service takes only so many.
    pub(super) fn voice_names(&self, cx: &App) -> Vec<String> {
        let Some(model) = &self.model else {
            return Vec::new();
        };
        let (shown, opened) = (model.shown_key(), model.opened());
        let mut opened: Vec<_> = opened.iter().collect();
        opened.sort_by_key(|screen| shown.as_ref() != Some(screen.key()));
        let screens = opened.iter().filter_map(|screen| screen.name());
        let screens = screens.filter(|name| !name.is_empty()).map(hosts::display);
        let titles = opened
            .iter()
            .flat_map(|screen| self.session_titles(screen.key(), cx));
        let (away, near): (Vec<_>, Vec<_>) =
            self.voice_hosts().into_iter().partition(Known::is_away);
        let elsewhere = near.iter().flat_map(|host| self.closed_screens(host));
        let elsewhere = elsewhere.map(|(_, name)| name);
        let seen = away
            .iter()
            .flat_map(|host| self.seen_screens(&host.target).into_iter().take(MAX_SEEN));
        let seen = seen.map(|(_, name)| name);
        // Two hosts of one name are one word, whatever tells them apart.
        let spoken = |host: &Known| machine(&host.name).to_owned();
        let near = near.iter().map(spoken);
        let far = away.iter().map(spoken).take(MAX_AWAY);
        let programs = PROGRAMS.map(String::from);
        let names = screens.chain(near).chain(titles).chain(programs);
        names.chain(far).chain(elsewhere).chain(seen).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{machine, names_of_their_own};

    #[test]
    fn a_host_is_named_without_its_account() {
        assert_eq!(machine("someone@build.example"), "build.example");
        assert_eq!(machine("build"), "build");
    }

    #[test]
    fn no_two_hosts_have_the_same_name() {
        let (mine, root, build) = ("me@build", "root@build", "build");
        for (hosts, names) in [
            (&[(mine, None), (root, None)][..], ["build", root]),
            (&[(mine, None), (build, None)], [mine, build]),
            (&[(build, None), (mine, None)], [build, mine]),
            (&[(mine, Some("ci")), (root, Some("ci"))], ["ci", "build"]),
            // The account is for two on one host only.
            (&[("me@a", Some("b")), ("b", Some("c"))], ["a", "c"]),
            (&[("me@a", Some("x")), ("you@b", Some("x"))], ["x", "b"]),
            (&[("me@a", Some("b")), ("you@b", None)], ["b", "b (2)"]),
            (&[("you@b", None), ("me@a", Some("b"))], ["b", "a"]),
        ] {
            assert_eq!(names_of_their_own(hosts), names, "{hosts:?}");
        }
    }
}

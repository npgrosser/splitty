//! What the assistant is told about this window: names, titles, folders and
//! states, in the words that the user sees. What chats and terminals show is
//! not in it.
use super::names::Known;
use super::*;
use crate::workspace::drawer::split_title_icon;
use crate::workspace::recent::Machine;
use splitty_client_core::assistant::{
    Content, Explorer, Host, LastMove, Link, Pane, Scene, Screen,
};
use splitty_client_core::external_links::home_of;
use splitty_client_core::settings::SettingsField;
use splitty_client_core::workspace::{
    PaneKey, ProgramState, ScreenState, SourceId, SourceStatus, ViewerSource,
};

/// A folder as a shell there takes it, without the name of the user: the home
/// of a user is `~`.
pub(super) fn folder(path: &str) -> String {
    let parts: Vec<_> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    let homes = |part: &&str| matches!(part.to_ascii_lowercase().as_str(), "home" | "users");
    let own = match parts.first() {
        Some(&"root") => Some(1),
        _ => parts.iter().take(2).position(homes).map(|at| at + 2),
    };
    match own.and_then(|own| parts.get(own..)) {
        Some(rest) => ["~"]
            .iter()
            .chain(rest)
            .copied()
            .collect::<Vec<_>>()
            .join("/"),
        None => path.to_owned(),
    }
}

/// The same for the model, which knows `home` as `~`. The home of somebody else
/// keeps its whole path, so that no two folders look the same.
fn told(path: &str, home: Option<&str>) -> String {
    match home_of(path).zip(home) {
        Some((other, home)) if other != home => path.to_owned(),
        _ => folder(path),
    }
}

/// How this window is connected with a host.
pub(super) fn link(host: &Known) -> Link {
    match host.source.map(|(_, status)| status) {
        Some(SourceStatus::Ready) => Link::Connected,
        Some(SourceStatus::Connecting | SourceStatus::Reconnecting) => Link::Connecting,
        _ => Link::Away,
    }
}

/// The panes of a Screen in the order in which they stand there.
fn panes_of(state: &ScreenState) -> impl Iterator<Item = String> + '_ {
    let floats = state.floating.iter().map(|float| &float.root);
    let nodes = std::iter::once(&state.root).chain(floats);
    let ids = nodes.flat_map(|node| node.collect_pane_ids());
    ids.map(|id| id.as_str().to_owned())
}

impl Workspace {
    pub(super) fn voice_scene(&self, cx: &App) -> Scene {
        let Some(model) = &self.model else {
            return Scene::default();
        };
        let hosts = self.voice_hosts();
        let homes = self.voice_homes(cx);
        let home_on = |machine: &Machine| {
            let mut homes = homes.iter();
            let (_, home) = homes.find(|(known, _)| known == machine)?;
            Some(home.clone())
        };
        let shown = model
            .shown_key()
            .filter(|_| self.destination == Destination::Screens);
        let mut screens = Vec::new();
        for (index, opened) in model.opened().iter().enumerate() {
            let key = opened.key();
            let Some(source) = model.source(key.source_id()) else {
                continue;
            };
            let state = source.screen(key.screen_id()).and_then(|s| s.snapshot());
            let visible = shown.as_ref() == Some(key);
            let name = opened.name().filter(|name| !name.is_empty());
            // One in an app that is open on a host is on that host.
            let machine = model.machine(key.source_id());
            let host = hosts.iter().find(|h| Some(h.target.as_str()) == machine);
            let home = self.machine_of(key.source_id());
            let home = home.and_then(|machine| home_on(&machine));
            screens.push(Screen {
                key: key.clone(),
                name: name.map_or_else(|| format!("Screen {}", index + 1), hosts::display),
                host: host.map(|host| host.name.clone()),
                visible,
                panes: state
                    .map(|state| self.voice_panes(source, state, visible, home.as_deref(), cx))
                    .unwrap_or_default(),
            });
        }
        let last_move = self.last_move().map(|(machine, steps)| LastMove {
            host: match machine {
                Machine::ThisComputer => None,
                Machine::Host(target) => {
                    let known = hosts.iter().find(|known| known.target == *target);
                    Some(
                        known.map_or_else(|| "another computer".into(), |known| known.name.clone()),
                    )
                }
            },
            home: home_on(machine),
            steps: steps.clone(),
        });
        let hosts = hosts.into_iter().map(|known| {
            let link = link(&known);
            let seen = match link {
                Link::Away => self.seen_screens(&known.target),
                Link::Connected | Link::Connecting => Vec::new(),
            };
            let source = known.source.and_then(|(id, _)| model.source(id));
            // Those that are open here are in the list already.
            let is_open = |id: &str| source.is_some_and(|source| source.screen(id).is_some());
            Host {
                closed: self.closed_screens(&known),
                seen: seen.into_iter().filter(|(id, _)| !is_open(id)).collect(),
                name: known.name,
                link,
            }
        });
        Scene {
            screens,
            hosts: hosts.collect(),
            templates: self.voice.library.templates(),
            skills: self.voice.library.known_skills(),
            skills_folder: self.voice.library.skills_folder(),
            settings: self.voice_settings(cx),
            back: self.voice.back.as_ref().map(|back| back.from.clone()),
            last_move,
        }
    }

    /// The home that the model knows as `~` on each computer: the first one that
    /// it was told of there. It stays the same for as long as they talk.
    pub(super) fn voice_homes(&self, cx: &App) -> Vec<(Machine, String)> {
        let talk = self.voice.conversation.as_ref();
        let mut homes = talk.map_or_else(Vec::new, |talk| talk.homes.clone());
        let opened = self.model.iter().flat_map(|model| model.opened());
        for key in opened.map(|opened| opened.key().clone()) {
            let machine = self.machine_of(key.source_id());
            let machine = machine.filter(|machine| homes.iter().all(|(known, _)| known != machine));
            let source = self.model_for_source(key.source_id());
            let state = source.and_then(|source| source.screen(key.screen_id())?.snapshot());
            let Some(((machine, source), state)) = machine.zip(source).zip(state) else {
                continue;
            };
            let mut folders = panes_of(state).filter_map(|id| {
                let folder = self.folder_of(&source.pane_key(&id), cx)?;
                home_of(&folder).map(str::to_owned)
            });
            if let Some(home) = folders.next() {
                homes.push((machine, home));
            }
        }
        homes
    }

    /// The one of them that is for the computer of a pane.
    pub(super) fn home_on(&self, source: SourceId, cx: &App) -> Option<String> {
        let machine = self.machine_of(source)?;
        let mut homes = self.voice_homes(cx).into_iter();
        homes
            .find(|(known, _)| *known == machine)
            .map(|(_, home)| home)
    }

    /// The settings that somebody may want to have a little different.
    fn voice_settings(&self, cx: &App) -> Vec<(SettingsField, String)> {
        use SettingsField::*;
        let fields = [
            ThemeMode,
            Theme,
            ThemeDark,
            ThemeLight,
            WindowBackdrop,
            BackgroundOpacity,
            FontSize,
            Zoom,
            TerminalTheme,
            TerminalFontSize,
        ];
        let settings = self.settings.read(cx);
        let named = |field| Some((field, settings.named(field)?));
        fields.into_iter().filter_map(named).collect()
    }

    /// The panes in the order in which they stand on the screen.
    fn voice_panes(
        &self,
        source: &SourceWorkspace,
        state: &ScreenState,
        visible: bool,
        home: Option<&str>,
        cx: &App,
    ) -> Vec<Pane> {
        let displayed = match visible {
            true => source.displayed_panes(),
            false => Vec::new(),
        };
        let focused = source.focused_pane().filter(|_| visible);
        let panes = panes_of(state).map(|id| {
            let key = source.pane_key(&id);
            Pane {
                visible: displayed.contains(&id),
                focused: focused == Some(id.as_str()),
                content: self.voice_content(source, state, &key, home, cx),
                key,
            }
        });
        panes.collect()
    }

    /// What an explorer shows, for a model that knows `home` as `~` there.
    pub(super) fn explorer(&self, key: &PaneKey, home: Option<&str>) -> Option<Explorer> {
        let chosen = self.chosen_entries(key).into_iter();
        Some(Explorer {
            directory: self.folder_path(key)?.to_owned(),
            home: home.map(str::to_owned),
            chosen: chosen.map(Into::into).collect(),
            only_changed: self.lists_only_changed(key),
        })
    }

    fn voice_content(
        &self,
        source: &SourceWorkspace,
        state: &ScreenState,
        key: &PaneKey,
        home: Option<&str>,
        cx: &App,
    ) -> Content {
        let mut panes = state.panes.iter();
        let pane = panes.find(|(id, _)| id.as_str() == key.pane_id());
        let pane = pane.map(|(_, pane)| pane);
        if let Some(explorer) = self.explorer(key, home) {
            return Content::Explorer(explorer);
        }
        let viewer = pane.and_then(|pane| pane.viewer.as_ref());
        if let Some(viewer) = viewer {
            let title = match &viewer.source {
                ViewerSource::File { path, .. } => {
                    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
                }
                ViewerSource::Text { title, .. } => title.clone(),
            };
            return Content::Document { title };
        }
        let title = pane.and_then(|pane| pane.title.as_deref());
        let title = title.map(|title| split_title_icon(title).1.trim());
        let title = title.filter(|title| !title.is_empty()).map(hosts::display);
        let directory = self.folder_of(key, cx);
        let directory = directory.or_else(|| pane.and_then(|pane| pane.cwd.clone()));
        let directory = directory.as_deref().map(|path| told(path, home));
        let agent = self.panes.get(key);
        let agent = agent.and_then(|view| self.agent_told(view, cx));
        if let Some((name, state)) = agent {
            return Content::Agent {
                name,
                title,
                directory,
                state,
            };
        }
        let status = source.pane_program_status(key.pane_id());
        let status = status.filter(|status| status.state() != ProgramState::Idle);
        Content::Terminal {
            title,
            directory,
            is_busy: self.is_busy(key, cx).unwrap_or(false),
            state: status.map(|status| status.label().to_lowercase()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{folder, told};

    #[test]
    fn a_folder_is_told_without_the_name_of_the_user() {
        for (path, told) in [
            ("/home/someone/code/shop", "~/code/shop"),
            ("/Users/someone", "~"),
            ("/root/shop", "~/shop"),
            ("C:\\Users\\someone\\shop", "~/shop"),
            ("/var/lib/shop", "/var/lib/shop"),
            ("/home", "/home"),
            ("/", "/"),
            ("~/tmp", "~/tmp"),
        ] {
            assert_eq!(folder(path), told, "{path}");
        }
    }

    #[test]
    fn only_one_home_on_a_computer_is_told_as_such() {
        let home = Some("/home/me");
        for (path, expected) in [
            ("/home/me/shop", "~/shop"),
            ("/home/you/shop", "/home/you/shop"),
            ("/root", "/root"),
            ("/srv/shop", "/srv/shop"),
        ] {
            assert_eq!(told(path, home), expected, "{path}");
        }
        assert_eq!(told("/home/you/shop", None), "~/shop");
    }
}

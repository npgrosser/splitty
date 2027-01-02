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
use splitty_client_core::external_links::{from_home, home_of};
use splitty_client_core::settings::SettingsField;
use splitty_client_core::workspace::{
    PaneKey, ProgramState, ScreenState, SourceStatus, ViewerSource,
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

/// The same where the home of the user there is known. Only that is `~` then, and
/// that of somebody else keeps its whole path.
fn told(path: &str, home: Option<&str>) -> String {
    match home.filter(|_| path.starts_with('/')) {
        Some(home) => from_home(path, Some(home)),
        None => folder(path),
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

impl Workspace {
    pub(super) fn voice_scene(&self, cx: &App) -> Scene {
        let Some(model) = &self.model else {
            return Scene::default();
        };
        let hosts = self.voice_hosts();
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
            let home = home.and_then(|machine| self.home_on(&machine));
            screens.push(Screen {
                key: key.clone(),
                name: name.map_or_else(|| format!("Screen {}", index + 1), hosts::display),
                host: host.map(|host| host.name.clone()),
                visible,
                panes: state
                    .map(|state| self.voice_panes(source, state, visible, home, cx))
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
            home: self.home_on(machine).map(str::to_owned),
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
            inbox: self.agent_inbox(cx),
            hosts: hosts.collect(),
            templates: self.voice.library.templates(),
            skills: self.voice.library.known_skills(),
            skills_folders: self.voice.library.skills_folders(),
            settings: self.voice_settings(cx),
            back: self.voice.back.as_ref().map(|back| back.from.clone()),
            last_move,
        }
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
        let floats = state.floating.iter().map(|float| &float.root);
        let nodes = std::iter::once(&state.root).chain(floats);
        let ids = nodes.flat_map(|node| node.collect_pane_ids());
        ids.map(|id| {
            let key = source.pane_key(id.as_str());
            Pane {
                visible: displayed.iter().any(|shown| shown == id.as_str()),
                focused: focused == Some(id.as_str()),
                content: self.voice_content(source, state, &key, home, cx),
                key,
            }
        })
        .collect()
    }

    /// What an explorer shows. `home` is that of the user there. A service that
    /// does not tell it changes no files either.
    pub(super) fn explorer(&self, key: &PaneKey, home: Option<&str>) -> Option<Explorer> {
        let chosen = self.chosen_entries(key).into_iter();
        let directory = self.folder_path(key)?;
        Some(Explorer {
            directory: directory.to_owned(),
            home: home.or_else(|| home_of(directory)).map(str::to_owned),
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
        // As long as nobody has said which one that is, it can be any.
        assert_eq!(told("/home/you/shop", None), "~/shop");
        assert_eq!(told("C:\\Users\\me\\shop", home), "~/shop");
    }
}

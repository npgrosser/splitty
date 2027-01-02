//! What the assistant knows of a window: the list of screens, panes and hosts
//! that the model gets.
use super::files::holds_skills;
use super::{Explorer, LastMove, Target};
use crate::settings::SettingsField;
use crate::workspace::{PaneKey, ScreenKey};
use splitty_core::mux::is_invisible;

/// Titles come from programs.
const MAX_TITLE: usize = 80;
/// Half a folder is of no use for anybody.
const MAX_FOLDER: usize = 300;
/// A configuration of SSH can name any number of hosts.
const MAX_AWAY: usize = 40;
/// So many screens are listed of a host that is not connected.
const MAX_SEEN: usize = 12;
/// A library can hold any number of templates.
const MAX_TEMPLATES: usize = 30;
/// The rest of a description is in the skill.
const MAX_ABOUT: usize = 300;

/// The window as it is now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scene {
    pub screens: Vec<Screen>,
    /// The inbox of the Agents menu in its order: the pane of each agent, and
    /// why it is there.
    pub inbox: Vec<(PaneKey, String)>,
    pub hosts: Vec<Host>,
    /// The library of layouts.
    pub templates: Vec<Template>,
    /// What the user has written down about their own tools: the name of each
    /// skill, and when to use it.
    pub skills: Vec<(String, String)>,
    /// Where these are on this computer, in each way to write that. Nothing as
    /// long as it has not said so.
    pub skills_folders: Vec<String>,
    /// How the window looks, where a change builds on it.
    pub settings: Vec<(SettingsField, String)>,
    /// Where the user was before the last action went somewhere else.
    pub back: Option<ScreenKey>,
    /// What a command of the user would take back. The model is not told of it.
    pub last_move: Option<LastMove>,
}

/// A saved layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub name: String,
    /// What it runs.
    pub commands: Vec<String>,
}

/// A host that the user knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    /// As the user calls it.
    pub name: String,
    pub link: Link,
    /// The screens that run there and are not open here.
    pub closed: Vec<(ScreenKey, String)>,
    /// Those that ran there when it was last connected, by their id there.
    pub seen: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Connected,
    Connecting,
    /// It can be connected.
    Away,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub key: ScreenKey,
    pub name: String,
    /// None for this computer.
    pub host: Option<String>,
    pub visible: bool,
    pub panes: Vec<Pane>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pane {
    pub key: PaneKey,
    pub visible: bool,
    pub focused: bool,
    pub content: Content,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Agent {
        /// As the user calls it, such as Claude Code.
        name: String,
        title: Option<String>,
        directory: Option<String>,
        state: String,
    },
    Terminal {
        title: Option<String>,
        directory: Option<String>,
        /// A program runs in it. Otherwise the shell waits for a command.
        is_busy: bool,
        state: Option<String>,
    },
    /// A folder, and what the user can do with the files in it.
    Explorer(Explorer),
    /// An explorer that the model had not been told of when it made a call. It
    /// cannot know what its words mean there.
    Unseen,
    Document {
        title: String,
    },
}

/// Short names for screens and panes. One keeps its name for as long as the
/// conversation lasts, since the model may still speak of it.
#[derive(Debug, Default)]
pub struct Ids {
    pub(super) screens: Vec<Listed>,
    pub(super) panes: Vec<PaneKey>,
}

/// One line of the list, which has a name for as long as it is about the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub name: String,
    /// The line that it stands under.
    pub under: Option<String>,
    pub text: String,
}

/// A screen of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Listed {
    Here(ScreenKey),
    /// The host that had it, and its id there.
    Away(String, String),
}

fn number<K: Clone + PartialEq>(keys: &mut Vec<K>, key: &K) -> usize {
    let known = keys.iter().position(|known| known == key);
    known.unwrap_or_else(|| {
        keys.push(key.clone());
        keys.len() - 1
    }) + 1
}

impl Ids {
    /// What the model calls it, once it was in the list.
    pub fn of(&self, target: &Target) -> Option<String> {
        match target {
            Target::Screen(key) => {
                let here = Listed::Here(key.clone());
                let at = self.screens.iter().position(|known| *known == here)?;
                Some(format!("s{}", at + 1))
            }
            Target::Pane(key) => {
                let at = self.panes.iter().position(|known| known == key)?;
                Some(format!("p{}", at + 1))
            }
        }
    }
}

/// Text from elsewhere as data: in quotes, in one line, and so that JSON reads
/// back what it was. Two names that are different never look the same.
pub fn exact(text: &str) -> String {
    let is_odd = |ch: char| {
        let is_blank = ch.is_whitespace() && ch != ' ';
        is_blank || ch.is_control() || is_invisible(ch)
    };
    let mut line = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' | '\\' => line.extend(['\\', ch]),
            ch if is_odd(ch) => {
                for unit in ch.encode_utf16(&mut [0; 2]) {
                    line += &format!("\\u{unit:04x}");
                }
            }
            ch => line.push(ch),
        }
    }
    line + "\""
}

/// Text of a program or a user in one line, in quotes of its own.
pub(super) fn quoted(text: &str) -> String {
    shortened(text, MAX_TITLE)
}

/// The same for a path, of which the end counts as well.
pub(super) fn one_path(path: &str) -> String {
    shortened(path, MAX_FOLDER)
}

fn shortened(text: &str, most: usize) -> String {
    let words = text.replace(|c: char| c.is_control() || c == '"', " ");
    let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = line.chars().take(most).collect();
    format!("\"{}\"", short.trim_end())
}

impl Scene {
    /// What the file explorers show.
    pub fn explorers(&self) -> Vec<(PaneKey, Explorer)> {
        let panes = self.screens.iter().flat_map(|screen| &screen.panes);
        let explorers = panes.filter_map(|pane| match &pane.content {
            Content::Explorer(explorer) => Some((pane.key.clone(), explorer.clone())),
            _ => None,
        });
        explorers.collect()
    }

    /// The same window with what the file explorers showed when the model was
    /// told of them, for a call that it has made since.
    pub fn with_explorers(mut self, known: &[(PaneKey, Explorer)]) -> Self {
        let panes = self.screens.iter_mut().flat_map(|screen| &mut screen.panes);
        for pane in panes {
            let Content::Explorer(now) = &pane.content else {
                continue;
            };
            let is_it = |(key, it): &&(PaneKey, Explorer)| {
                *key == pane.key && it.connection == now.connection
            };
            pane.content = match known.iter().find(is_it) {
                Some((_, known)) => Content::Explorer(known.clone()),
                None => Content::Unseen,
            };
        }
        self
    }

    /// Whether the skills that the assistant follows can change with one of
    /// these entries on a host, or on this computer.
    pub(super) fn teaches(&self, host: Option<&str>, touched: &[String]) -> bool {
        let skills = match host {
            Some(_) => &[][..],
            // It can be any of them as long as nobody has said where they are.
            None if self.skills_folders.is_empty() => return !touched.is_empty(),
            None => &self.skills_folders,
        };
        touched.iter().any(|path| holds_skills(path, skills))
    }

    /// The list that the model gets.
    pub fn facts(&self, ids: &mut Ids) -> Vec<Fact> {
        let mut facts = Vec::new();
        let mut add = |name: String, under: Option<&str>, text: String| {
            facts.push(Fact {
                name,
                under: under.map(str::to_owned),
                text,
            });
        };
        for screen in &self.screens {
            let id = number(&mut ids.screens, &Listed::Here(screen.key.clone()));
            let id = format!("s{id}");
            let mut text = format!("screen {id} {}", quoted(&screen.name));
            if let Some(host) = &screen.host {
                text += &format!(" on {host}");
            }
            if screen.visible {
                text += " (visible)";
            }
            add(id.clone(), None, text);
            for pane in &screen.panes {
                let number = number(&mut ids.panes, &pane.key);
                let mark = match (pane.visible, pane.focused) {
                    (true, true) => " (visible, focused)",
                    (true, false) => " (visible)",
                    _ => "",
                };
                let text = format!("pane p{number} {}{mark}", pane.content.describe());
                add(format!("p{number}"), Some(&id), text);
            }
        }
        let inbox = self.inbox.iter();
        let inbox = inbox.filter(|(key, _)| self.pane(key).is_some());
        let inbox = inbox.map(|(key, why)| format!("p{} ({why})", number(&mut ids.panes, key)));
        let inbox = inbox.collect::<Vec<_>>().join(", ");
        // Left out, it would look as if nothing had changed.
        let inbox = match inbox.is_empty() {
            true => "empty",
            false => &inbox,
        };
        add("inbox".into(), None, format!("inbox of agents: {inbox}"));
        for host in &self.hosts {
            let closed = host.closed.iter();
            let closed = closed.map(|(key, name)| (Listed::Here(key.clone()), name));
            let seen = host.seen.iter().take(MAX_SEEN);
            let seen = seen.map(|(id, name)| (Listed::Away(host.name.clone(), id.clone()), name));
            let mut has_screens = false;
            for (screen, name) in closed.chain(seen) {
                has_screens = true;
                let state = match &screen {
                    Listed::Here(_) => "runs there, not open here",
                    Listed::Away(..) => "ran there before",
                };
                let id = number(&mut ids.screens, &screen);
                let (name, host) = (quoted(name), &host.name);
                add(
                    format!("s{id}"),
                    None,
                    format!("screen s{id} {name} on {host} ({state})"),
                );
            }
            let link = match host.link {
                Link::Connected => "connected",
                Link::Connecting => "connecting",
                Link::Away if has_screens => "not connected",
                Link::Away => continue,
            };
            add(
                format!("host {}", host.name),
                None,
                format!("host {}, {link}", host.name),
            );
        }
        let away = self.hosts.iter();
        let away = away.filter(|host| host.link == Link::Away && host.seen.is_empty());
        let away: Vec<_> = away.take(MAX_AWAY).map(|host| host.name.as_str()).collect();
        if !away.is_empty() {
            let text = format!("hosts that are not connected: {}", away.join(", "));
            add("other hosts".into(), None, text);
        }
        if !self.templates.is_empty() {
            let templates = self.templates.iter().take(MAX_TEMPLATES).map(|saved| {
                let commands: Vec<_> = saved.commands.iter().map(|it| quoted(it)).collect();
                match commands.is_empty() {
                    true => quoted(&saved.name),
                    false => format!("{} (runs {})", quoted(&saved.name), commands.join(", ")),
                }
            });
            let templates = templates.collect::<Vec<_>>().join("; ");
            add(
                "templates".into(),
                None,
                format!("saved templates: {templates}"),
            );
        }
        for (name, about) in &self.skills {
            let text = format!("skill {}: {}", quoted(name), shortened(about, MAX_ABOUT));
            add(format!("skill {name}"), None, text);
        }
        if !self.settings.is_empty() {
            let settings = self.settings.iter();
            let settings = settings.map(|(field, it)| format!("{} {}", field.path(), quoted(it)));
            let settings = settings.collect::<Vec<_>>().join(", ");
            add("settings".into(), None, format!("settings now: {settings}"));
        }
        if let Some(back) = &self.back {
            let id = number(&mut ids.screens, &Listed::Here(back.clone()));
            let text = format!("the user was on screen s{id} before");
            add("the way back".into(), None, text);
        }
        facts
    }

    pub(super) fn screen(&self, key: &ScreenKey) -> Option<&Screen> {
        self.screens.iter().find(|screen| screen.key == *key)
    }

    /// Whether the user sees it.
    pub fn is_in_view(&self, target: &Target) -> bool {
        match target {
            Target::Screen(key) => self.screen(key).is_some_and(|screen| screen.visible),
            Target::Pane(key) => self.pane(key).is_some_and(|(_, pane)| pane.visible),
        }
    }

    /// The panes that belong to this.
    pub fn panes<'a>(&'a self, target: &'a Target) -> impl Iterator<Item = &'a Pane> {
        let is_it = move |screen: &Screen, pane: &Pane| match target {
            Target::Screen(key) => screen.key == *key,
            Target::Pane(key) => pane.key == *key,
        };
        self.screens.iter().flat_map(move |screen| {
            let panes = screen.panes.iter();
            panes.filter(move |pane| is_it(screen, pane))
        })
    }

    /// The pane that has the keyboard.
    pub fn focused(&self) -> Option<&Pane> {
        let mut panes = self.screens.iter().flat_map(|screen| &screen.panes);
        panes.find(|pane| pane.visible && pane.focused)
    }

    /// The pane and its screen.
    pub fn pane(&self, key: &PaneKey) -> Option<(&Screen, &Pane)> {
        self.screens.iter().find_map(|screen| {
            let pane = screen.panes.iter().find(|pane| pane.key == *key)?;
            Some((screen, pane))
        })
    }

    pub(super) fn is_agent(&self, key: &PaneKey) -> bool {
        let content = self.pane(key).map(|(_, pane)| &pane.content);
        matches!(content, Some(Content::Agent { .. }))
    }

    /// A pane as the user knows it, such as `Codex · Slow test run · api`.
    pub fn name_of(&self, key: &PaneKey) -> String {
        let Some((screen, pane)) = self.pane(key) else {
            return "a pane that is gone".into();
        };
        let (what, title) = match &pane.content {
            Content::Agent { name, title, .. } => (Some(name.as_str()), title.as_deref()),
            Content::Terminal { title, .. } => {
                (title.is_none().then_some("Terminal"), title.as_deref())
            }
            Content::Explorer(explorer) => {
                let directory = explorer.directory.as_str();
                let folder = directory.rsplit('/').find(|part| !part.is_empty());
                (Some("File Explorer"), folder.or(Some(directory)))
            }
            Content::Unseen => (Some("File Explorer"), None),
            Content::Document { title } => (None, Some(title.as_str())),
        };
        let parts = what.into_iter().chain(title).chain([screen.name.as_str()]);
        let mut parts: Vec<_> = parts.chain(screen.host.as_deref()).collect();
        // Many a Screen is called like the folder in it.
        parts.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        parts.join(" · ")
    }

    /// Who is in a pane, such as `Codex`, or the title of what else is there.
    pub fn who(&self, key: &PaneKey) -> String {
        match self.pane(key).map(|(_, pane)| &pane.content) {
            Some(Content::Agent { name, .. }) => name.clone(),
            Some(Content::Terminal { title, .. }) => {
                title.clone().unwrap_or_else(|| "the terminal".into())
            }
            Some(Content::Explorer(_) | Content::Unseen) => "the file explorer".into(),
            Some(Content::Document { title }) => title.clone(),
            None => "a pane that is gone".into(),
        }
    }

    /// The name of a screen, and its host.
    pub fn screen_name(&self, key: &ScreenKey) -> (String, String) {
        let screen = self.screen(key);
        let host = screen.and_then(|screen| screen.host.clone());
        let host = host.unwrap_or_else(|| "this computer".into());
        (screen.map(|it| it.name.clone()).unwrap_or_default(), host)
    }

    /// Where a pane is: the title of a chat, its screen and its host.
    pub fn place_of(&self, key: &PaneKey) -> String {
        let Some((screen, pane)) = self.pane(key) else {
            return String::new();
        };
        let title = match &pane.content {
            Content::Agent { title, .. } => title.as_deref(),
            _ => None,
        };
        let host = screen.host.as_deref().unwrap_or("this computer");
        let mut parts: Vec<_> = title
            .into_iter()
            .chain([screen.name.as_str(), host])
            .collect();
        parts.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        parts.join(" · ")
    }

    pub fn is_connected(&self, host: &str) -> bool {
        let host = self.host(host);
        host.is_some_and(|host| host.link == Link::Connected)
    }

    /// The host that this name means, whatever its case.
    pub(super) fn host(&self, name: &str) -> Option<&Host> {
        let name = name.trim();
        let mut hosts = self.hosts.iter();
        hosts.find(|host| host.name.eq_ignore_ascii_case(name))
    }

    pub(super) fn is_known(&self, key: &ScreenKey) -> bool {
        let mut closed = self.hosts.iter().flat_map(|host| &host.closed);
        self.screen(key).is_some() || closed.any(|(screen, _)| screen == key)
    }
}

impl Content {
    pub(super) fn describe(&self) -> String {
        let folder = |path: &str| format!("in {}", one_path(path));
        let mut parts = Vec::new();
        match self {
            Self::Agent {
                name,
                title,
                directory,
                state,
            } => {
                parts.push(format!("chat, {name}"));
                parts.extend(title.as_deref().map(quoted));
                parts.extend(directory.as_deref().map(folder));
                parts.push(state.clone());
            }
            Self::Terminal {
                title,
                directory,
                is_busy,
                state,
            } => {
                parts.push("terminal".into());
                parts.extend(directory.as_deref().map(folder));
                // At its prompt a terminal has the title of the shell, which
                // is mostly the account and the folder.
                parts.push(match (is_busy, title) {
                    (true, Some(title)) => format!("runs {}", quoted(title)),
                    (true, None) => "runs a program".into(),
                    (false, _) => "at its shell prompt".into(),
                });
                parts.extend(state.clone());
            }
            Self::Explorer(explorer) => parts.push(explorer.describe()),
            Self::Unseen => parts.push("file explorer".into()),
            Self::Document { title } => parts.push(format!("document {}", quoted(title))),
        }
        parts.join(", ")
    }
}

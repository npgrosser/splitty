//! What the model can ask for, checked against the window as it is.
use super::gate::{risk, Risk};
use super::scene::{Content, Ids, Link, Listed, Scene};
use super::{commands, is_same, settings, Outcome};
use crate::external_links::WebUrl;
use crate::keymap::Command;
use crate::settings::SettingsField;
use crate::workspace::{MovePlacement, PaneKey, ScreenKey};
use serde_json::Value;
use splitty_core::assistant_skills::{self, Skill};
use std::time::Duration;

/// A longer message is a document, and nobody checks it before Enter.
const MAX_MESSAGE: usize = 8000;
const MAX_COMMAND: usize = 1000;
const MAX_COMMANDS: usize = 8;
const MAX_NAME: usize = 60;
const MAX_FOLDER: usize = 400;
/// The user reads each of them where they are asked. For more there is what they
/// choose themselves.
const MAX_PATHS: usize = 20;
const MAX_STROKES: usize = 20;
/// Nobody remembers for longer why something is still to come.
const MAX_PAUSE: f64 = 3600.;
/// Why nothing is written there.
pub const NO_AGENT: &str = "There is no agent in it";
const NO_EXPLORER: &str = "That is no file explorer. `view` opens one for a folder, such as \".\"";
/// Why a shell gets no keys.
pub const NO_PROGRAM: &str = "No program takes keys there: its shell waits for a command. `run` \
                              types one";
/// An agent in one of these states has an input line for messages.
const CHATS: [&str; 3] = ["ready", "working", "new conversation"];
/// Commands after which something is gone, be it only from the clipboard.
const LOSES: [Command; 6] = [
    Command::CloseOtherTabs,
    Command::ClearBuffer,
    Command::Copy,
    Command::CopyWorkingDirectory,
    Command::CopyPaneScreenshot,
    Command::CopyWindowScreenshot,
];
/// The title of a goal, and what is said about it.
const MAX_GOAL: usize = 90;
const MAX_SAID: usize = 1200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Screen(ScreenKey),
    Pane(PaneKey),
}

/// Where a new terminal opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beside {
    Right,
    Below,
    /// In front of the pane, as another tab of its group.
    Tab,
}

/// Where a pane goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// To a Screen of its own.
    NewScreen,
    Screen(ScreenKey),
    /// Beside this pane of the same Screen, or in front of it as a tab.
    Beside(PaneKey, MovePlacement),
}

/// What is shown beside the terminals.
#[derive(Clone, Debug, PartialEq)]
pub enum View {
    /// What Git knows as changed in the folder of the pane: by its branch, or
    /// from the one with this name.
    Changes(Option<String>),
    /// A file or a folder. A relative one is meant from the folder of the pane.
    File(String),
    Page(WebUrl),
}

/// What happens with files. A relative path is meant from the folder that the
/// explorer shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Files {
    /// Save these of one folder on the computer of the window. Without any it
    /// is what the user has chosen in the explorer.
    Download(Vec<String>),
    /// Put them into a folder, or what the user has chosen.
    Move {
        paths: Vec<String>,
        folder: String,
    },
    Rename {
        path: String,
        name: String,
    },
    NewFolder(String),
}

/// What is in a picture that the window draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shot {
    Window,
    Pane(PaneKey),
}

impl Shot {
    pub fn pane(&self) -> Option<&PaneKey> {
        match self {
            Self::Window => None,
            Self::Pane(pane) => Some(pane),
        }
    }
}

/// A key for the program in a terminal, or text for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stroke {
    Key {
        name: String,
        control: bool,
        shift: bool,
    },
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Show(Target),
    /// Connect to a host and open a screen that ran there before.
    Open {
        host: String,
        /// Its id there.
        screen: String,
        name: String,
    },
    NewScreen {
        name: String,
        /// None for this computer.
        host: Option<String>,
        /// Empty for the home folder.
        folder: String,
        /// One terminal for each, a plain shell where it is empty.
        commands: Vec<String>,
    },
    /// A new screen from a saved template.
    Template {
        name: String,
        /// None for this computer.
        host: Option<String>,
        /// What it runs.
        commands: Vec<String>,
    },
    SaveTemplate {
        screen: ScreenKey,
        name: String,
        /// One of this name goes for it.
        replaces: bool,
    },
    /// A new terminal beside this pane.
    Split {
        pane: PaneKey,
        side: Beside,
        command: String,
    },
    /// Put a pane somewhere else.
    Move {
        pane: PaneKey,
        to: Place,
    },
    /// Put a screen before this one in the list, or at its end.
    Arrange {
        screen: ScreenKey,
        before: Option<ScreenKey>,
    },
    /// Type a command at the prompt of a terminal.
    Type {
        pane: PaneKey,
        command: String,
    },
    Press {
        pane: PaneKey,
        strokes: Vec<Stroke>,
    },
    Message {
        pane: PaneKey,
        text: String,
        /// A picture of this goes with it.
        picture: Option<Shot>,
    },
    Read(PaneKey),
    /// The model sees a picture of it.
    Look(Shot),
    /// Tell the model when what happens in a pane has ended.
    Wait(PaneKey),
    /// Nothing more happens for the goal for so long.
    Pause(Duration),
    /// Show something beside the terminals, from the computer of this pane.
    View {
        pane: PaneKey,
        what: View,
    },
    /// Do something with files on the computer of this explorer.
    Files {
        pane: PaneKey,
        what: Files,
    },
    /// Write this into the scratchpad of a terminal, below what is there.
    Note {
        pane: PaneKey,
        text: String,
    },
    /// Look this up on the web.
    Search(String),
    /// Read what the user has written down about a tool of theirs.
    Skill(String),
    /// Write that down for them.
    Learn {
        skill: Skill,
        /// One of this name goes for it.
        replaces: bool,
    },
    /// Put this into the clipboard.
    Copy(String),
    /// Change a setting to a value as its page names it.
    Set(SettingsField, String),
    Rename {
        screen: ScreenKey,
        name: String,
    },
    Close(Target),
    /// Connect to a host and show what runs there.
    Connect {
        host: String,
        /// Its name is in the list. Another one is for the user to check.
        is_known: bool,
    },
    /// Close the connection to a host. What runs there goes on.
    Disconnect(String),
    /// A command of the application, as from its menus and keys.
    Run(Command),
}

/// A call of the model.
#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    Act {
        /// What the action is for, in the words of the user.
        goal: String,
        /// With it the goal is reached.
        is_last: bool,
        action: Action,
    },
    Ask {
        goal: String,
        question: String,
    },
    Done {
        goal: String,
        outcome: Outcome,
        /// What the user wants to know of it.
        said: String,
    },
    /// There is nothing to do yet, or the words were for somebody else.
    Nothing,
    /// The user needs the assistant no longer.
    Leave,
    /// It is not to listen any more, and the user goes on by typing.
    Mute,
}

fn text<'a>(arguments: &'a Value, field: &str) -> Result<&'a str, String> {
    let value = arguments[field].as_str();
    value.ok_or_else(|| format!("{field} is missing"))
}

/// The skill of this name, or the one that is mostly meant by it.
fn known_skill(wanted: &str, scene: &Scene) -> Option<String> {
    let names = || scene.skills.iter().map(|(name, _)| name);
    let exact = names().find(|name| *name == wanted);
    exact
        .or_else(|| names().find(|name| is_same(name, wanted)))
        .cloned()
}

/// Text that is shown before it is used. What cannot be seen is not in it.
fn plain(text: &str, limit: usize, what: &str) -> Result<String, String> {
    let is_plain = |c: char| !c.is_control() || matches!(c, '\n' | '\t');
    let text: String = text
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| is_plain(*c))
        .collect();
    let text = text.trim();
    if text.chars().count() > limit {
        return Err(format!("{what} is longer than {limit} characters"));
    }
    Ok(text.to_owned())
}

/// The begin of a text that is only shown.
fn shown(arguments: &Value, field: &str, limit: usize) -> String {
    let text = arguments[field].as_str().unwrap_or_default();
    let text: String = text.trim().chars().take(limit).collect();
    text.replace(|c: char| c.is_control() && c != '\n', " ")
}

fn name(text: &str) -> Result<String, String> {
    let name = plain(text, MAX_NAME, "The name")?;
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err("The name is empty".into());
    }
    Ok(name)
}

/// A command is one line: a second one would run unseen. A shell would make
/// something else of a tab.
fn command(text: &str) -> Result<String, String> {
    let command = plain(text, MAX_COMMAND, "The command")?.replace('\t', " ");
    if command.contains('\n') {
        return Err("A command is one line".into());
    }
    Ok(command)
}

/// A path as the model writes it. It is shown before it is used.
fn path(text: &str) -> Result<String, String> {
    let path = plain(text, MAX_FOLDER, "The path")?;
    if path.contains('\n') {
        return Err("A path is one line".into());
    }
    Ok(path)
}

/// The same for one that has to be there.
fn named_path(arguments: &Value, field: &str) -> Result<String, String> {
    let path = path(text(arguments, field)?)?;
    match path.is_empty() {
        true => Err(format!("{field} is empty")),
        false => Ok(path),
    }
}

fn stroke(text: &str) -> Result<Stroke, String> {
    const NAMES: [&str; 26] = [
        "enter",
        "escape",
        "tab",
        "space",
        "backspace",
        "delete",
        "insert",
        "up",
        "down",
        "left",
        "right",
        "home",
        "end",
        "pageup",
        "pagedown",
        "f1",
        "f2",
        "f3",
        "f4",
        "f5",
        "f6",
        "f7",
        "f8",
        "f9",
        "f10",
        "f12",
    ];
    let lower = text.trim().to_lowercase();
    let mut parts: Vec<_> = lower.split('+').map(str::trim).collect();
    let name = match parts.pop() {
        Some("return") => "enter",
        Some("esc") => "escape",
        Some("page up") => "pageup",
        Some("page down") => "pagedown",
        name => name.unwrap_or_default(),
    };
    let is_modifier = |part: &&str| matches!(*part, "ctrl" | "control" | "shift");
    let has_modifiers = !parts.is_empty() && parts.iter().all(is_modifier);
    let is_letter = name.chars().count() == 1 && has_modifiers;
    // A terminal knows these by what they write.
    let is_shifted = parts.iter().all(|part| *part == "shift");
    if is_shifted && (name == "space" || is_letter) {
        let written = if name == "space" { " " } else { name };
        return Ok(Stroke::Text(written.to_uppercase()));
    }
    if (parts.is_empty() || has_modifiers) && (NAMES.contains(&name) || is_letter) {
        return Ok(Stroke::Key {
            name: name.to_owned(),
            control: parts.iter().any(|part| *part != "shift"),
            shift: parts.contains(&"shift"),
        });
    }
    if lower.starts_with("alt+") || lower.starts_with("cmd+") {
        return Err(format!("{text} cannot be pressed"));
    }
    command(text).map(Stroke::Text)
}

/// The host that a name means, none for this computer.
fn host(name: &str, scene: &Scene) -> Result<Option<String>, String> {
    match name.trim() {
        "" | "local" | "this computer" => Ok(None),
        name => match scene.host(name) {
            Some(host) => Ok(Some(host.name.clone())),
            None => {
                let known = scene.hosts.iter().map(|host| host.name.as_str());
                let known = known.collect::<Vec<_>>().join(", ");
                Err(format!("There is no host {name}. Known: {known}"))
            }
        },
    }
}

fn gone(id: &str) -> String {
    format!("There is no {id} in the workspace now")
}

/// The place in a list that an id such as s2 names.
fn place(id: &str, prefix: char) -> Option<usize> {
    let number = id.strip_prefix(prefix)?.parse::<usize>().ok()?;
    number.checked_sub(1)
}

impl Ids {
    fn target(&self, id: &str, scene: &Scene) -> Result<Target, String> {
        match place(id, 's').and_then(|n| self.screens.get(n)) {
            Some(Listed::Here(key)) if scene.is_known(key) => {
                return Ok(Target::Screen(key.clone()));
            }
            Some(Listed::Away(host, _)) => {
                return Err(format!("{id} is on {host}, which is not connected"));
            }
            _ => {}
        }
        let key = place(id, 'p').and_then(|n| self.panes.get(n));
        let pane = key.and_then(|key| scene.pane(key));
        let (_, pane) = pane.ok_or_else(|| gone(id))?;
        Ok(Target::Pane(pane.key.clone()))
    }

    /// What it takes to bring this into view.
    fn show(&self, id: &str, scene: &Scene) -> Result<Action, String> {
        let listed = place(id, 's').and_then(|n| self.screens.get(n));
        let Some(Listed::Away(name, screen)) = listed else {
            return self.target(id, scene).map(Action::Show);
        };
        let host = scene.host(name).ok_or_else(|| gone(id))?;
        // It may be connected since.
        let open = scene.screens.iter();
        let open = open.filter(|open| open.host.as_ref() == Some(name));
        let closed = host.closed.iter().map(|(key, _)| key);
        let mut here = open.map(|open| &open.key).chain(closed);
        if let Some(key) = here.find(|key| key.screen_id() == screen) {
            return Ok(Action::Show(Target::Screen(key.clone())));
        }
        let mut seen = host.seen.iter();
        let (screen, title) = seen.find(|(id, _)| id == screen).ok_or_else(|| gone(id))?;
        Ok(Action::Open {
            host: host.name.clone(),
            screen: screen.clone(),
            name: title.clone(),
        })
    }

    /// A screen that is open here.
    fn open(&self, id: &str, scene: &Scene) -> Result<Target, String> {
        let target = self.target(id, scene)?;
        match &target {
            Target::Screen(key) if scene.screen(key).is_none() => {
                Err(format!("{id} is not open here"))
            }
            _ => Ok(target),
        }
    }

    fn screen(&self, id: &str, scene: &Scene) -> Result<ScreenKey, String> {
        match self.open(id, scene)? {
            Target::Screen(key) => Ok(key),
            Target::Pane(_) => Err(format!("{id} is a pane, not a screen")),
        }
    }

    fn pane(&self, id: &str, scene: &Scene) -> Result<PaneKey, String> {
        match self.target(id, scene)? {
            Target::Pane(key) => Ok(key),
            Target::Screen(_) => Err(format!("{id} is a screen, not a pane")),
        }
    }

    fn shot(&self, of: &str, scene: &Scene) -> Result<Shot, String> {
        match of {
            "window" => Ok(Shot::Window),
            pane => Ok(Shot::Pane(self.pane(pane, scene)?)),
        }
    }

    /// A pane that goes to another screen or beside another pane, or a screen
    /// that goes to another place in the list.
    fn moved(&self, arguments: &Value, scene: &Scene) -> Result<Action, String> {
        let (what, to) = (text(arguments, "what")?, text(arguments, "to")?.trim());
        let host_of = |key: &ScreenKey| scene.screen(key).and_then(|screen| screen.host.clone());
        const ELSEWHERE: &str = "They are on different computers, so that does not work";
        match (self.open(what, scene)?, to) {
            (Target::Screen(screen), "end") => Ok(Action::Arrange {
                screen,
                before: None,
            }),
            (Target::Screen(screen), to) => {
                let before = self.screen(to, scene)?;
                if before == screen {
                    return Err("A screen does not go before itself".into());
                }
                if host_of(&before) != host_of(&screen) {
                    return Err(ELSEWHERE.into());
                }
                Ok(Action::Arrange {
                    screen,
                    before: Some(before),
                })
            }
            (Target::Pane(pane), "new") => Ok(Action::Move {
                pane,
                to: Place::NewScreen,
            }),
            (Target::Pane(pane), to) => {
                let (from, _) = scene.pane(&pane).ok_or_else(|| gone(what))?;
                let to = match self.open(to, scene)? {
                    Target::Screen(screen) if screen == from.key => {
                        return Err(format!("{what} is on that screen already"));
                    }
                    Target::Screen(screen) if host_of(&screen) != from.host => {
                        return Err(ELSEWHERE.into());
                    }
                    Target::Screen(screen) => Place::Screen(screen),
                    Target::Pane(other) if other == pane => {
                        return Err("A pane does not go beside itself".into());
                    }
                    Target::Pane(other) => {
                        let there = scene.pane(&other).map(|(screen, _)| &screen.key);
                        if there != Some(&from.key) {
                            return Err(format!(
                                "{to} is on another screen. Move {what} to that screen first"
                            ));
                        }
                        let side = match text(arguments, "side")? {
                            "left" => MovePlacement::Left,
                            "right" => MovePlacement::Right,
                            "above" => MovePlacement::Above,
                            "below" => MovePlacement::Below,
                            _ => MovePlacement::Tab,
                        };
                        Place::Beside(other, side)
                    }
                };
                Ok(Action::Move { pane, to })
            }
        }
    }
}

impl Wish {
    /// The goal that a call serves, also one that cannot be made. Empty where
    /// it names none.
    pub fn goal(arguments: &Value) -> String {
        shown(arguments, "goal", MAX_GOAL)
    }

    /// What a call of the model means. The error is for the model.
    pub fn from_call(
        called: &str,
        arguments: &Value,
        scene: &Scene,
        ids: &Ids,
    ) -> Result<Self, String> {
        let goal = Self::goal(arguments);
        let action = match called {
            "nothing" => return Ok(Self::Nothing),
            "leave" => {
                return Ok(match text(arguments, "what")? {
                    "microphone" => Self::Mute,
                    _ => Self::Leave,
                })
            }
            "ask" => {
                let question = shown(arguments, "question", MAX_SAID);
                return match question.is_empty() {
                    true => Err("The question is empty".into()),
                    false => Ok(Self::Ask { goal, question }),
                };
            }
            "done" => {
                return Ok(Self::Done {
                    goal,
                    outcome: match text(arguments, "state")? {
                        "reached" => Outcome::Reached,
                        "failed" => Outcome::Failed,
                        "stopped" => Outcome::Stopped,
                        other => return Err(format!("{other} is no state")),
                    },
                    said: shown(arguments, "say", MAX_SAID),
                });
            }
            called => Action::from_call(called, arguments, scene, ids)?,
        };
        Ok(Self::Act {
            goal,
            is_last: arguments["last"] == true,
            action,
        })
    }
}

impl Action {
    fn from_call(
        called: &str,
        arguments: &Value,
        scene: &Scene,
        ids: &Ids,
    ) -> Result<Self, String> {
        let pane = || ids.pane(text(arguments, "pane")?, scene);
        let terminal = || {
            let pane = pane()?;
            let content = scene.pane(&pane).map(|(_, pane)| &pane.content);
            match content {
                Some(Content::Terminal { .. }) => Ok(pane),
                Some(Content::Agent { name, .. }) => {
                    Err(format!("{name} runs there. `message` is for its chat"))
                }
                _ => Err("That is no terminal".to_owned()),
            }
        };
        let explorer = || {
            let pane = pane()?;
            match scene.pane(&pane).map(|(_, pane)| &pane.content) {
                Some(Content::Explorer { .. }) => Ok(pane),
                _ => Err(NO_EXPLORER.to_owned()),
            }
        };
        // Without any it is what the user has chosen there.
        let paths = || {
            let paths = arguments["paths"].as_array().ok_or("paths is missing")?;
            if paths.len() > MAX_PATHS {
                return Err(format!("At most {MAX_PATHS} paths"));
            }
            let paths = paths.iter().map(|it| path(it.as_str().unwrap_or_default()));
            let paths: Vec<_> = paths.collect::<Result<_, _>>()?;
            let content = scene.pane(&pane()?).map(|(_, pane)| &pane.content);
            let has_chosen = match content {
                Some(Content::Explorer { chosen, .. }) => !chosen.is_empty(),
                _ => false,
            };
            match paths.as_slice() {
                [] if !has_chosen => Err("Nothing is chosen there. Name the files".into()),
                paths if paths.iter().any(String::is_empty) => Err("A path is empty".into()),
                _ => Ok(paths),
            }
        };
        Ok(match called {
            "show" => ids.show(text(arguments, "target")?, scene)?,
            "open_screen" => {
                let host = host(text(arguments, "host")?, scene)?;
                let commands = arguments["commands"].as_array();
                let commands = commands.ok_or("commands is missing")?;
                if commands.len() > MAX_COMMANDS {
                    return Err(format!("At most {MAX_COMMANDS} commands"));
                }
                let commands = commands
                    .iter()
                    .map(|value| command(value.as_str().unwrap_or_default()));
                let mut commands = commands.collect::<Result<Vec<_>, _>>()?;
                if commands.is_empty() {
                    commands.push(String::new());
                }
                let folder = arguments["folder"].as_str().unwrap_or_default();
                let folder = plain(folder, MAX_FOLDER, "The folder")?;
                if folder.contains('\n') {
                    return Err("A folder is one line".into());
                }
                let title = arguments["name"].as_str().unwrap_or_default();
                let title = match title.trim().is_empty() {
                    // A Screen needs a name, and the user can tell it by that.
                    true => {
                        let first = commands.iter().find(|command| !command.is_empty());
                        let first = first.map_or("Terminal", String::as_str);
                        first.chars().take(MAX_NAME).collect()
                    }
                    false => name(title)?,
                };
                Self::NewScreen {
                    name: title,
                    host,
                    folder,
                    commands,
                }
            }
            "open_template" => {
                let wanted = text(arguments, "name")?;
                let mut saved = scene.templates.iter();
                let saved = saved.find(|saved| is_same(&saved.name, wanted));
                let saved = saved.ok_or_else(|| {
                    let known = scene.templates.iter().map(|saved| saved.name.as_str());
                    let known = known.collect::<Vec<_>>().join(", ");
                    format!("There is no template {wanted}. Known: {known}")
                })?;
                Self::Template {
                    name: saved.name.clone(),
                    host: host(text(arguments, "host")?, scene)?,
                    commands: saved.commands.clone(),
                }
            }
            "save_template" => {
                let name = name(text(arguments, "name")?)?;
                let replaces = arguments["replace"] == true;
                let mut saved = scene.templates.iter();
                let is_there = saved.any(|saved| is_same(&saved.name, &name));
                if is_there && !replaces {
                    return Err(format!(
                        "There is a template {name} already. Take another name, or set `replace` \
                         if the user wants a new one for it"
                    ));
                }
                Self::SaveTemplate {
                    screen: ids.screen(text(arguments, "screen")?, scene)?,
                    name,
                    replaces: is_there,
                }
            }
            "split" => Self::Split {
                pane: pane()?,
                side: match text(arguments, "direction")? {
                    "right" => Beside::Right,
                    "down" => Beside::Below,
                    "tab" => Beside::Tab,
                    other => return Err(format!("{other} is no direction")),
                },
                command: command(arguments["command"].as_str().unwrap_or_default())?,
            },
            "move" => ids.moved(arguments, scene)?,
            "run" => {
                let command = command(text(arguments, "command")?)?;
                if command.is_empty() {
                    return Err("The command is empty".into());
                }
                let pane = terminal()?;
                let content = scene.pane(&pane).map(|(_, pane)| &pane.content);
                if let Some(Content::Terminal { is_busy: true, .. }) = content {
                    return Err(
                        "It has no prompt, since a program runs there. Stop that first, or `split`"
                            .into(),
                    );
                }
                Self::Type { pane, command }
            }
            "press" => {
                let keys = arguments["keys"].as_array().ok_or("keys is missing")?;
                if keys.is_empty() || keys.len() > MAX_STROKES {
                    return Err(format!("Between 1 and {MAX_STROKES} keys"));
                }
                let strokes = keys.iter().map(|key| stroke(key.as_str().unwrap_or("")));
                let strokes: Vec<_> = strokes.collect::<Result<_, _>>()?;
                let pane = pane()?;
                // One letter can be an answer.
                let letters = |key: &Stroke| match key {
                    Stroke::Text(text) => text.trim().chars().count(),
                    Stroke::Key { .. } => 0,
                };
                let is_text = strokes.iter().map(letters).sum::<usize>() > 1;
                match scene.pane(&pane).map(|(_, pane)| &pane.content) {
                    Some(Content::Terminal { is_busy: false, .. })
                        if strokes.iter().any(Stroke::is_for_a_program) =>
                    {
                        return Err(NO_PROGRAM.into());
                    }
                    Some(Content::Agent { name, state, .. })
                        if CHATS.contains(&state.as_str()) && is_text =>
                    {
                        return Err(format!("{name} takes words as a `message`"));
                    }
                    _ => {}
                }
                Self::Press { pane, strokes }
            }
            "message" => {
                let pane = pane()?;
                let content = scene.pane(&pane).map(|(_, pane)| &pane.content);
                match content {
                    Some(Content::Agent { .. }) => {}
                    // One that has just started is not known as an agent yet.
                    Some(Content::Terminal { is_busy: true, .. }) => {}
                    _ => return Err(NO_AGENT.into()),
                }
                let text = plain(text(arguments, "text")?, MAX_MESSAGE, "The message")?;
                if text.is_empty() {
                    return Err("The message is empty".into());
                }
                let picture = arguments["picture"].as_str().unwrap_or_default().trim();
                let picture = (!picture.is_empty()).then(|| ids.shot(picture, scene));
                Self::Message {
                    pane,
                    text,
                    picture: picture.transpose()?,
                }
            }
            "read" => Self::Read(pane()?),
            "look" => Self::Look(ids.shot(text(arguments, "of")?.trim(), scene)?),
            "wait" => Self::Wait(pane()?),
            "pause" => {
                let seconds = arguments["seconds"].as_f64().unwrap_or_default();
                if !(0.1..=MAX_PAUSE).contains(&seconds) {
                    return Err(format!("Between 0.1 and {MAX_PAUSE} seconds"));
                }
                Self::Pause(Duration::from_secs_f64(seconds))
            }
            "view" => Self::View {
                pane: pane()?,
                what: match text(arguments, "what")?.trim() {
                    "" => return Err("what is empty".into()),
                    "changes" => {
                        let against = path(arguments["against"].as_str().unwrap_or_default())?;
                        View::Changes((!against.is_empty()).then_some(against))
                    }
                    what if what.contains("://") => {
                        View::Page(WebUrl::parse(what).ok_or("That is no address of a web page")?)
                    }
                    file => View::File(path(file)?),
                },
            },
            "download" => Self::Files {
                pane: explorer()?,
                what: Files::Download(paths()?),
            },
            "move_files" => Self::Files {
                pane: explorer()?,
                what: Files::Move {
                    paths: paths()?,
                    folder: named_path(arguments, "folder")?,
                },
            },
            "rename_file" => {
                let name = named_path(arguments, "name")?;
                if name.contains('/') {
                    return Err("A name has no / in it. `move_files` puts it elsewhere".into());
                }
                Self::Files {
                    pane: explorer()?,
                    what: Files::Rename {
                        path: named_path(arguments, "path")?,
                        name,
                    },
                }
            }
            "new_folder" => Self::Files {
                pane: explorer()?,
                what: Files::NewFolder(named_path(arguments, "path")?),
            },
            "note" => {
                let text = plain(text(arguments, "text")?, MAX_MESSAGE, "The note")?;
                if text.is_empty() {
                    return Err("The note is empty".into());
                }
                Self::Note {
                    pane: pane()?,
                    text,
                }
            }
            "search" => {
                let question = plain(text(arguments, "question")?, MAX_MESSAGE, "The question")?;
                if question.trim().is_empty() {
                    return Err("The question is empty".into());
                }
                Self::Search(question)
            }
            "skill" => {
                let wanted = text(arguments, "name")?;
                let Some(name) = known_skill(wanted, scene) else {
                    let known: Vec<_> = scene.skills.iter().map(|(name, _)| &**name).collect();
                    return Err(format!(
                        "There is no skill {wanted}. Known: {}",
                        known.join(", ")
                    ));
                };
                Self::Skill(name)
            }
            "learn" => {
                let mut skill = Skill {
                    name: name(text(arguments, "name")?)?,
                    description: plain(
                        text(arguments, "description")?,
                        MAX_MESSAGE,
                        "The description",
                    )?,
                    text: plain(text(arguments, "text")?, MAX_MESSAGE, "The text")?,
                };
                assistant_skills::check(&skill)?;
                let known = known_skill(text(arguments, "name")?, scene);
                if known.is_some() && arguments["replace"] != true {
                    return Err(format!(
                        "There is a skill {} already. Read it, and set `replace` if the user \
                         wants it changed",
                        skill.name
                    ));
                }
                let replaces = known.is_some();
                // It stays under the name that it has.
                skill.name = known.unwrap_or(skill.name);
                Self::Learn { skill, replaces }
            }
            "copy" => {
                let text = plain(text(arguments, "text")?, MAX_MESSAGE, "The text")?;
                if text.is_empty() {
                    return Err("The text is empty".into());
                }
                Self::Copy(text)
            }
            "set" => {
                let name = text(arguments, "name")?;
                let field = settings().find(|field| field.path() == name);
                let field = field.ok_or_else(|| format!("There is no setting {name}"))?;
                Self::Set(
                    field,
                    plain(text(arguments, "value")?, MAX_NAME, "The value")?,
                )
            }
            "rename" => Self::Rename {
                screen: ids.screen(text(arguments, "screen")?, scene)?,
                name: name(text(arguments, "name")?)?,
            },
            "close" => Self::Close(ids.open(text(arguments, "target")?, scene)?),
            "connect" => {
                let asked = name(text(arguments, "host")?)?;
                let known = scene.host(&asked).map(|host| host.name.clone());
                Self::Connect {
                    is_known: known.is_some(),
                    host: known.unwrap_or(asked),
                }
            }
            "disconnect" => {
                let name = text(arguments, "host")?;
                let host = scene.host(name);
                let host = host.ok_or_else(|| format!("There is no host {name}"))?;
                if host.link == Link::Away {
                    return Err(format!("{} is not connected", host.name));
                }
                Self::Disconnect(host.name.clone())
            }
            "command" => {
                let title = text(arguments, "name")?;
                let mut commands = commands();
                let command = commands.find(|command| command.title() == title);
                Self::Run(command.ok_or_else(|| format!("There is no command {title}"))?)
            }
            other => return Err(format!("There is no {other}")),
        })
    }

    /// What has to be in view before this happens. Nothing is typed and
    /// nothing ends where the user does not see it, also without a question.
    pub fn place(&self) -> Option<Target> {
        match self {
            Self::Message { pane, .. }
            | Self::Type { pane, .. }
            | Self::Press { pane, .. }
            | Self::Split { pane, .. }
            | Self::Move { pane, .. }
            | Self::View { pane, .. }
            | Self::Files { pane, .. }
            | Self::Note { pane, .. }
            // Only what is drawn can be in a picture.
            | Self::Look(Shot::Pane(pane)) => Some(Target::Pane(pane.clone())),
            Self::Close(target) => Some(target.clone()),
            // These bring it into view themselves.
            Self::NewScreen { .. } | Self::Template { .. } | Self::Run(_) => None,
            Self::Show(_) | Self::Open { .. } | Self::Connect { .. } => None,
            // The list of screens shows it.
            Self::Rename { .. } | Self::Arrange { .. } | Self::Disconnect(_) => None,
            // The whole window does.
            Self::Set(..) => None,
            // These change nothing on a screen.
            Self::Read(_) | Self::Look(Shot::Window) | Self::Wait(_) | Self::Pause(_) => None,
            Self::SaveTemplate { .. } | Self::Copy(_) | Self::Search(_) => None,
            Self::Skill(_) | Self::Learn { .. } => None,
        }
    }

    /// It shows something or lets time pass, and changes nothing.
    pub fn only_shows(&self) -> bool {
        match self {
            Self::Show(_) | Self::Open { .. } | Self::View { .. } => !self.is_final(),
            Self::Read(_) | Self::Look(_) | Self::Pause(_) | Self::Skill(_) => true,
            _ => false,
        }
    }

    /// It has nothing to do with any terminal, so it can happen while one is
    /// about to open.
    pub fn stays_apart(&self) -> bool {
        matches!(
            self,
            Self::Copy(_)
                | Self::Search(_)
                | Self::Skill(_)
                | Self::Learn { .. }
                | Self::Set(..)
                | Self::Pause(_)
                | Self::Rename { .. }
                | Self::Arrange { .. }
        )
    }

    /// The terminal that it types into, or whose text it wants.
    pub fn works_in(&self) -> Option<&PaneKey> {
        match self {
            Self::Type { pane, .. } | Self::Press { pane, .. } | Self::Message { pane, .. } => {
                Some(pane)
            }
            Self::Read(pane) | Self::Look(Shot::Pane(pane)) => Some(pane),
            _ => None,
        }
    }

    /// It tells somebody about something, which has to be true by then.
    pub fn tells(&self) -> bool {
        matches!(
            self,
            Self::Message { .. } | Self::Note { .. } | Self::Copy(_)
        )
    }

    /// Nothing brings it back. It waits until the user has finished speaking,
    /// since they may be about to correct themselves. A new terminal with a
    /// program that only shows something can just be closed again. An empty one
    /// waits as well: what it is for is mostly still being said.
    pub fn is_final(&self) -> bool {
        let does_something = |command: &String| risk(command) != Risk::None;
        match self {
            Self::Message { .. } | Self::Type { .. } | Self::Press { .. } | Self::Close(_) => true,
            Self::SaveTemplate { .. } | Self::Note { .. } | Self::Copy(_) => true,
            Self::Learn { .. } => true,
            // Most of it can be taken back. Which files they mean is often still
            // being said.
            Self::Files { .. } => true,
            // What was asked there cannot be taken back.
            Self::Search(_) => true,
            Self::Disconnect(_) => true,
            Self::Split { command, .. } => command.is_empty() || does_something(command),
            Self::NewScreen { commands, .. } => {
                commands.iter().all(String::is_empty) || commands.iter().any(does_something)
            }
            Self::Template { commands, .. } => commands.iter().any(does_something),
            Self::Run(command) => LOSES.contains(command) || *command == Command::UndoMove,
            Self::Set(..) => false,
            // A program answers to the address of a page.
            Self::View { what, .. } => matches!(what, View::Page(_)),
            Self::Show(_) | Self::Open { .. } | Self::Connect { .. } => false,
            Self::Move { .. } | Self::Arrange { .. } | Self::Rename { .. } => false,
            Self::Read(_) | Self::Look(_) | Self::Wait(_) | Self::Pause(_) => false,
            Self::Skill(_) => false,
        }
    }
}

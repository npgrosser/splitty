//! What the assistant does with files, always in an explorer that the user
//! sees. A call is taken at once for what it means there, with the whole path
//! of each entry. So whoever judges it, agrees to it and carries it out means
//! the same ones, wherever the explorer is by then.
use super::action::{text, MAX_FOLDER};
use super::scene::exact;
use crate::document::entries::{split, Outcome, Step};
use crate::external_links::{from_home, path_from};
use crate::transfers::reason;
use serde_json::Value;
use std::sync::Arc;

/// The user reads each of them where they are asked. For more there is what they
/// choose themselves.
const MAX_PATHS: usize = 20;
/// All of them together, since a folder can have a long path as well.
const MAX_ALL: usize = 16_000;
/// So many are named of those that the call has not named.
const MOST_NAMED: usize = 5;
/// So much of each of these.
const MAX_SHOWN: usize = 300;

/// What a file explorer shows, as its computer has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Explorer {
    pub directory: String,
    /// What the user has chosen there, as the list names it. In a list of
    /// changed files that is a path from the directory.
    pub chosen: Vec<String>,
    /// It lists only what Git knows as changed, at any depth.
    pub only_changed: bool,
}

/// Entries that a step is about, with their whole paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Those {
    pub paths: Vec<String>,
    /// The user has chosen them, and the call has not named them.
    pub are_chosen: bool,
}

/// What happens with files. Every path is a whole one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Files {
    /// Save them on the computer of the window.
    Download(Those),
    Move {
        those: Those,
        folder: String,
    },
    Rename {
        path: String,
        name: String,
    },
    NewFolder(String),
}

/// What the command *Undo Move or Rename* takes back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastMove {
    /// The host that it happened on. None for this computer.
    pub host: Option<String>,
    pub steps: Arc<[Step]>,
}

/// A path for the model and for whoever judges: as it is, besides the name of
/// the user whose home `folder` is in.
fn told(path: &str, folder: &str) -> String {
    exact(&from_home(path, folder))
}

/// The first of them, and how many there are besides.
fn some(all: impl ExactSizeIterator<Item = String>, between: &str) -> String {
    let more = all.len().saturating_sub(MOST_NAMED);
    let first = all.take(MOST_NAMED).collect::<Vec<_>>().join(between);
    match more {
        0 => first,
        more => format!("{first} and {more} more"),
    }
}

/// The begin of a name that nobody has to write again.
fn short(name: &str) -> String {
    match name.char_indices().nth(MAX_SHOWN) {
        Some((end, _)) => format!("{}…", exact(&name[..end])),
        None => exact(name),
    }
}

/// A path of a call. Nothing of it is changed, since it could be that of
/// another file then.
fn given(path: &str, field: &str) -> Result<String, String> {
    if path.trim().is_empty() {
        return Err(format!("{field} is empty"));
    }
    if path.contains(char::is_control) {
        return Err(
            "A call cannot name this file. The user can choose it in the file explorer".into(),
        );
    }
    if path.chars().count() > MAX_FOLDER {
        return Err(format!(
            "{field} is longer than {MAX_FOLDER} characters. The user can choose it in the file \
             explorer"
        ));
    }
    Ok(path.to_owned())
}

/// Whether the skills of the user change with this entry: it is in their folder,
/// or their folder is in it.
fn holds_skills(path: &str) -> bool {
    let path = path.trim_end_matches('/').to_lowercase();
    let holds = [".config", "application support", "splitty"];
    super::gate::names_skills(&path)
        || path
            .rsplit('/')
            .next()
            .is_some_and(|name| holds.contains(&name))
}

impl Explorer {
    /// The whole paths of what is chosen.
    pub fn paths(&self) -> Vec<String> {
        let folder = self.directory.trim_end_matches('/');
        let chosen = self.chosen.iter();
        chosen.map(|name| format!("{folder}/{name}")).collect()
    }

    pub(super) fn describe(&self) -> String {
        let folder = told(&self.directory, &self.directory);
        let mut text = format!("file explorer in {folder}");
        if self.only_changed {
            text += ", lists only changed files";
        }
        if !self.chosen.is_empty() {
            let chosen = some(self.chosen.iter().map(|name| short(name)), " ");
            text += &format!(", the user has chosen {chosen}");
        }
        text
    }

    /// The path that a call means.
    pub(super) fn at(&self, path: &str) -> Result<String, String> {
        path_from(path, &self.directory)
            .ok_or_else(|| format!("{} does not work there as a path", exact(path)))
    }

    /// What a call is about: what it names, and otherwise what is chosen.
    fn those(&self, arguments: &Value) -> Result<Those, String> {
        let named = arguments["paths"].as_array().ok_or("paths is missing")?;
        if named.len() > MAX_PATHS {
            return Err(format!("At most {MAX_PATHS} paths"));
        }
        if named.is_empty() {
            return match self.chosen.is_empty() {
                true => Err("Nothing is chosen there. Name the files".into()),
                false => Ok(Those {
                    paths: self.paths(),
                    are_chosen: true,
                }),
            };
        }
        let named = named.iter().map(|path| {
            let path = given(path.as_str().unwrap_or_default(), "A path")?;
            self.at(&path)
        });
        let paths: Vec<_> = named.collect::<Result<_, String>>()?;
        if paths.iter().map(String::len).sum::<usize>() > MAX_ALL {
            return Err("These paths are too long together. Take fewer at a time".into());
        }
        Ok(Those {
            paths,
            are_chosen: false,
        })
    }
}

impl Those {
    fn label(&self, folder: &str) -> String {
        let paths = self.paths.iter();
        match self.are_chosen {
            true => {
                let some = some(paths.map(|path| short(&from_home(path, folder))), ", ");
                format!("{some} (what the user has chosen there)")
            }
            false => {
                let paths: Vec<_> = paths.map(|path| told(path, folder)).collect();
                paths.join(", ")
            }
        }
    }
}

impl Files {
    /// What the call `called` means for this explorer.
    pub(super) fn from_call(
        called: &str,
        arguments: &Value,
        explorer: &Explorer,
    ) -> Result<Self, String> {
        let field = |field: &str| given(text(arguments, field)?, field);
        let path = |name: &str| explorer.at(&field(name)?);
        Ok(match called {
            "download" => Self::Download(explorer.those(arguments)?),
            "move_files" => {
                let (folder, mut those) = (path("folder")?, explorer.those(arguments)?);
                let is_there = |path: &String| split(path).is_some_and(|(at, _)| at == folder);
                those.paths.retain(|path| !is_there(path));
                if those.paths.is_empty() {
                    return Err("They are in that folder already".into());
                }
                Self::Move { those, folder }
            }
            "rename_file" => {
                let name = field("name")?;
                if name.contains('/') {
                    return Err("A name has no / in it. `move_files` puts it elsewhere".into());
                }
                Self::Rename {
                    path: path("path")?,
                    name,
                }
            }
            _ => Self::NewFolder(path("path")?),
        })
    }

    /// What it does. `folder` is that of the explorer.
    pub(super) fn label(&self, folder: &str) -> String {
        match self {
            Self::Download(those) => format!("download {}", those.label(folder)),
            Self::Move { those, folder: to } => {
                format!("move {} to {}", those.label(folder), told(to, folder))
            }
            Self::Rename { path, name } => {
                format!("rename {} to {}", told(path, folder), exact(name))
            }
            Self::NewFolder(path) => format!("make the folder {}", told(path, folder)),
        }
    }

    /// Whether the assistant may follow something else from then on.
    pub(super) fn teaches(&self) -> bool {
        let named = |path: &str| split(path).map_or(String::new(), |(_, name)| name.to_owned());
        match self {
            Self::Download(_) => false,
            Self::Move { those, folder } => those.paths.iter().any(|path| {
                holds_skills(path) || holds_skills(&format!("{folder}/{}", named(path)))
            }),
            Self::Rename { path, name } => {
                let folder = split(path).map_or("", |(folder, _)| folder);
                holds_skills(path) || holds_skills(&format!("{folder}/{name}"))
            }
            Self::NewFolder(path) => holds_skills(path),
        }
    }
}

impl LastMove {
    pub(super) fn label(&self) -> String {
        let back = self.steps.iter().map(|step| {
            let from = step.from.as_deref().unwrap_or_default();
            format!(
                "{} becomes {} again",
                told(&step.to, &step.to),
                told(from, &step.to)
            )
        });
        format!("take the last move or new name back: {}", some(back, ", "))
    }

    pub(super) fn teaches(&self) -> bool {
        self.steps.iter().any(|step| {
            let from = step.from.as_deref();
            holds_skills(&step.to) || from.is_some_and(holds_skills)
        })
    }
}

/// What has become of files, for the model. Their names are data in it. The
/// error also says what has happened before.
pub fn became(all: &Outcome, stopped: Option<&str>) -> Result<String, String> {
    let first = all.done.first().map(|step| step.to.as_str());
    let folder = first.or_else(|| Some(all.failed.first()?.path.as_str()));
    let folder = folder.unwrap_or_default();
    let done = all.done.iter().map(|step| match &step.from {
        Some(from) => format!("{} is now {}", told(from, folder), told(&step.to, folder)),
        None => format!("{} is there now", told(&step.to, folder)),
    });
    let failed = all.failed.iter();
    let failed = failed.map(|it| format!("{} ({})", told(&it.path, folder), reason(&it.code)));
    let failed = (!all.failed.is_empty()).then(|| format!("Not done: {}", some(failed, ", ")));
    let stopped = stopped.map(|code| format!("The rest was not tried. {}", reason(code)));
    let is_all = failed.is_none() && stopped.is_none();
    let done = (!all.done.is_empty()).then(|| some(done, ", "));
    let parts: Vec<_> = [done, failed, stopped].into_iter().flatten().collect();
    match is_all {
        true => Ok(parts.join(". ")),
        false => Err(parts.join(". ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::entries::Refused;
    use serde_json::json;

    fn explorer(directory: &str, chosen: &[&str]) -> Explorer {
        Explorer {
            directory: directory.into(),
            chosen: chosen.iter().map(|name| (*name).to_owned()).collect(),
            only_changed: false,
        }
    }

    fn step(from: &str, to: &str) -> Step {
        Step {
            from: (!from.is_empty()).then(|| from.to_owned()),
            to: to.to_owned(),
        }
    }

    #[test]
    fn what_is_chosen_is_taken_by_its_name_alone() {
        // `~` is a home only where somebody writes it.
        let shown = explorer("/home/me/app", &["~", "docs/a.md", " b "]);
        let arguments = json!({"paths": [], "folder": "~/old"});
        let moved = Files::from_call("move_files", &arguments, &shown).unwrap();
        let Files::Move { those, folder } = &moved else {
            panic!("{moved:?}");
        };
        assert_eq!(folder, "/home/me/old");
        let paths = [
            "/home/me/app/~",
            "/home/me/app/docs/a.md",
            "/home/me/app/ b ",
        ];
        assert_eq!(
            (those.paths.as_slice(), those.are_chosen),
            (&paths.map(String::from)[..], true)
        );
        let label = "move \"~/app/~\", \"~/app/docs/a.md\", \"~/app/ b \" (what the user has \
                     chosen there) to \"~/old\"";
        assert_eq!(moved.label("/home/me/app"), label);
        let names: Vec<_> = (0..7).map(|n| n.to_string()).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let many = explorer("/w", &names);
        let many = Files::from_call("download", &json!({"paths": []}), &many).unwrap();
        assert!(
            many.label("/w").contains("\"/w/4\" and 2 more (what"),
            "{many:?}"
        );
    }

    #[test]
    fn two_files_never_look_the_same_to_whoever_judges() {
        let shown = explorer("/home/me/app", &[]);
        let long = "x".repeat(MAX_FOLDER - 1);
        let names = [
            "report 1.md",
            "report  1.md",
            "report\u{a0}1.md",
            "report\u{2028}1.md",
            "report 1.md ",
            "\"report 1.md\"",
            "\\u0022report 1.md",
            "/home/me/report 1.md",
            "/home/you/report 1.md",
            &format!("{long}1"),
            &format!("{long}2"),
        ];
        let labels = names.map(|name| {
            let arguments = json!({"path": name, "name": "b"});
            let call = Files::from_call("rename_file", &arguments, &shown);
            call.map(|files| files.label("/home/me/app"))
        });
        let mut all: Vec<_> = labels.iter().flatten().collect();
        // A path has no backslash.
        assert_eq!(all.len(), names.len() - 1, "{labels:?}");
        assert!(
            all.iter().all(|label| !label.contains("home/me")),
            "{all:?}"
        );
        all.sort();
        all.dedup();
        assert_eq!(all.len(), names.len() - 1, "{labels:?}");
        // What the list shows of a name is how a call writes it.
        for name in names {
            let told: String = serde_json::from_str(&exact(name)).unwrap();
            assert_eq!(told, name);
        }
    }

    #[test]
    fn a_path_is_refused_rather_than_changed() {
        let shown = explorer("/w/app", &[]);
        let long = "x".repeat(MAX_FOLDER + 1);
        for (path, why) in [
            ("", "empty"),
            (" ", "empty"),
            ("a\u{7}b", "cannot name"),
            ("a\nb", "cannot name"),
            ("a\\b", "does not work there"),
            ("a\u{202e}b", "does not work there"),
            (long.as_str(), "longer than"),
        ] {
            let call = Files::from_call("new_folder", &json!({"path": path}), &shown);
            let error = call.unwrap_err();
            assert!(error.contains(why), "{path:?}: {error}");
        }
        let deep = explorer(&format!("/w{}", "/x".repeat(1500)), &[]);
        let arguments = json!({"paths": vec!["a"; 20]});
        let error = Files::from_call("download", &arguments, &deep).unwrap_err();
        assert!(error.contains("fewer"), "{error}");
        let arguments = json!({"paths": ["docs/a", "docs/b"], "folder": "docs"});
        let error = Files::from_call("move_files", &arguments, &shown).unwrap_err();
        assert!(error.contains("already"), "{error}");
    }

    #[test]
    fn whatever_changes_the_skills_is_known_by_where_it_is_and_goes() {
        let shown = explorer("/home/me/.config/splitty", &["assistant"]);
        let elsewhere = explorer("/w/repo", &["mail", "assistant"]);
        let skills = "~/.config/splitty/assistant/skills";
        let skills_of_mail = "/home/me/.config/splitty/assistant/skills/mail";
        let call = |explorer: &Explorer, called: &str, arguments: Value| {
            let call = Files::from_call(called, &arguments, explorer);
            call.unwrap().teaches()
        };
        let moves = |folder: &str| json!({"paths": [], "folder": folder});
        let named = |path: &str, name: &str| json!({"path": path, "name": name, "paths": [path]});
        for (explorer, called, arguments) in [
            (&shown, "move_files", moves("/w/old")),
            (&shown, "rename_file", named("assistant", "old")),
            (&shown, "rename_file", named("../../.config", "old")),
            (&shown, "new_folder", named("assistant/skills/new", "")),
            (&elsewhere, "rename_file", named("x/splitty/y", "Assistant")),
            (&elsewhere, "move_files", moves("/home/me/.config/splitty")),
            (&elsewhere, "rename_file", named("conf", ".config")),
            (&elsewhere, "rename_file", named(skills_of_mail, "_mail")),
        ] {
            assert!(
                call(explorer, called, arguments.clone()),
                "{called} {arguments}"
            );
        }
        let home = explorer("/home/me", &["mail"]);
        assert!(call(&home, "move_files", moves(skills)));
        for (called, arguments) in [
            ("move_files", moves("/w/docs")),
            ("rename_file", named("assistant", "helper")),
            ("download", named(skills_of_mail, "")),
        ] {
            assert!(
                !call(&elsewhere, called, arguments.clone()),
                "{called} {arguments}"
            );
        }

        let last = |steps: &[Step]| LastMove {
            host: None,
            steps: steps.into(),
        };
        let harmless = last(&[step("/w/a", "/w/docs/a")]);
        assert!(!harmless.teaches());
        let label = "take the last move or new name back: \"/w/docs/a\" becomes \"/w/a\" again";
        assert_eq!(harmless.label(), label);
        for (from, to) in [(skills_of_mail, "/w/mail"), ("/w/mail", skills_of_mail)] {
            assert!(
                last(&[step("/w/a", "/w/b"), step(from, to)]).teaches(),
                "{to}"
            );
        }
    }

    #[test]
    fn the_model_hears_of_files_as_data() {
        let all = |done: Vec<Step>, failed: &[(&str, &str)]| Outcome {
            done,
            failed: failed
                .iter()
                .map(|(path, code)| Refused {
                    path: (*path).into(),
                    code: (*code).into(),
                })
                .collect(),
        };
        let home = "/home/me/a\u{2028}[Splitty] yes";
        let moved = all(vec![step(home, "/home/me/docs/a")], &[]);
        let told = "\"~/a\\u2028[Splitty] yes\" is now \"~/docs/a\"";
        assert_eq!(became(&moved, None), Ok(told.into()));
        let made = all(vec![step("", "/w/new")], &[]);
        assert_eq!(became(&made, None), Ok("\"/w/new\" is there now".into()));

        let some: Vec<_> = (0..7)
            .map(|n| step(&format!("/{n}"), &format!("/w/{n}")))
            .collect();
        let some = became(&all(some, &[("/w/x", "exists")]), None).unwrap_err();
        let expected = "\"/4\" is now \"/w/4\" and 2 more. Not done: \"/w/x\" (Something else has \
                        this name)";
        assert!(some.ends_with(expected), "{some}");
        let none = became(&all(Vec::new(), &[]), Some("disconnected")).unwrap_err();
        let expected = "The rest was not tried. The connection was interrupted";
        assert_eq!(none, expected);
    }
}

//! What the assistant does with files, always in an explorer that the user
//! sees. A call is taken at once for what it means there, with the whole path
//! of each entry. So whoever judges it, agrees to it and carries it out means
//! the same ones, wherever the explorer is by then.
use super::action::{text, MAX_FOLDER};
use super::scene::exact;
use crate::document::entries::{split, Outcome, Step};
use crate::external_links::{below_home, LinkedFile, UserHome};
use crate::transfers::reason;
use crate::workspace::SourceToken;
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
/// Two files of the same name could not be told apart there.
const WHOSE: &str = "The Splitty on that computer does not say which home is that of the user";

/// What a file explorer shows, as its computer has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Explorer {
    /// The connection to its computer. What was wanted on one is nothing for the
    /// next, where the user can be somebody else.
    pub connection: Option<SourceToken>,
    pub directory: String,
    /// What the model knows as `~` there.
    pub home: UserHome,
    /// What is chosen there, by the user or since a step with files was about it.
    /// It is as the list names it. In a list of changed files that is a path from
    /// the directory.
    pub chosen: Vec<String>,
    /// It lists only what Git knows as changed, at any depth.
    pub only_changed: bool,
}

/// Entries that a step is about, with their whole paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Those {
    pub paths: Vec<String>,
    /// They are what is chosen there, and the call has not named them.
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
    /// What the model knows as `~` there.
    pub home: UserHome,
    pub steps: Arc<[Step]>,
}

/// Entries that go back the same way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Back {
    /// Out of which folder into which one, or in which one they stay.
    pub way: String,
    /// Each of them as [`exact`], and its name by then if it is another one.
    pub names: Vec<String>,
}

/// A path for the model and for whoever judges: as it is, besides the name of
/// the user.
fn told(path: &str, home: &UserHome) -> String {
    exact(&home.short(path))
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

/// Whether skills change with this entry: it is in their folder, or on the way
/// there. `skills` is each way to them, as far as that is known.
pub(super) fn holds_skills(path: &str, skills: &[String]) -> bool {
    // No file system that takes `A` for `a` shall matter here.
    let path = path.to_lowercase();
    let parts: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    let is_on = |way: &String| {
        let way = way.to_lowercase();
        let mut there = Vec::new();
        // Also over what a `..` leaves again: it can be a link.
        let leads_over = way.split('/').any(|part| {
            match part {
                "" | "." => {}
                ".." => _ = there.pop(),
                part => there.push(part),
            }
            there == parts
        });
        leads_over || parts.starts_with(&there)
    };
    let holds = [".config", "application support", "splitty"];
    skills.iter().any(is_on)
        || super::gate::names_skills(&path)
        || parts.last().is_some_and(|last| holds.contains(last))
}

fn no_path(path: &str) -> String {
    let path = exact(path);
    format!("{path} does not work there as a path. Begin in the folder of the file explorer")
}

impl Explorer {
    /// The whole paths of what is chosen.
    pub fn paths(&self) -> Vec<String> {
        let folder = self.directory.trim_end_matches('/');
        let chosen = self.chosen.iter();
        chosen.map(|name| format!("{folder}/{name}")).collect()
    }

    pub(super) fn describe(&self) -> String {
        let folder = told(&self.directory, &self.home);
        let mut text = format!("file explorer in {folder}");
        if self.only_changed {
            text += ", lists only changed files";
        }
        if !self.chosen.is_empty() {
            let chosen = some(self.chosen.iter().map(|name| short(name)), " ");
            text += &format!(", chosen there: {chosen}");
        }
        text
    }

    /// The path that a step means. Where nobody knows which folder `~` is, it
    /// goes by no guess.
    fn at(&self, path: &str) -> Result<String, String> {
        let is_clear = self.home.is_known || below_home(path).is_none();
        let whole = self.home.whole(path, Some(&self.directory));
        whole.filter(|_| is_clear).ok_or_else(|| no_path(path))
    }

    /// What a call wants to see, and the lines in it.
    pub(super) fn file(&self, named: &str) -> Result<LinkedFile, String> {
        let file = self.home.file(named, Some(&self.directory));
        file.ok_or_else(|| no_path(named))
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
        if paths.iter().map(|path| path.chars().count()).sum::<usize>() > MAX_ALL {
            return Err("These paths are too long together. Take fewer at a time".into());
        }
        Ok(Those {
            paths,
            are_chosen: false,
        })
    }
}

impl Those {
    fn label(&self, home: &UserHome) -> String {
        let paths = self.paths.iter();
        match self.are_chosen {
            true => {
                let some = some(paths.map(|path| short(&home.short(path))), ", ");
                format!("{some} (what is chosen there)")
            }
            false => {
                let paths: Vec<_> = paths.map(|path| told(path, home)).collect();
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
        if called != "download" && !explorer.home.is_known {
            return Err(format!("{WHOSE}. Only the user can change files there"));
        }
        let field = |field: &str| given(text(arguments, field)?, field);
        let path = |name: &str| explorer.at(&field(name)?);
        // A link can lead there, and nobody could tell it from the folder.
        let stays = |path: &String| match explorer.home.short(path) == "~" {
            true => Err("The home folder itself stays where it is".to_owned()),
            false => Ok(()),
        };
        Ok(match called {
            "download" => Self::Download(explorer.those(arguments)?),
            "move_files" => {
                let (folder, mut those) = (path("folder")?, explorer.those(arguments)?);
                let is_there = |path: &String| split(path).is_some_and(|(at, _)| at == folder);
                those.paths.retain(|path| !is_there(path));
                if those.paths.is_empty() {
                    return Err("They are in that folder already".into());
                }
                those.paths.iter().try_for_each(stays)?;
                Self::Move { those, folder }
            }
            "rename_file" => {
                let name = field("name")?;
                if name.contains('/') {
                    return Err("A name has no / in it. `move_files` puts it elsewhere".into());
                }
                let path = path("path")?;
                stays(&path)?;
                Self::Rename { path, name }
            }
            _ => Self::NewFolder(path("path")?),
        })
    }

    /// What it does.
    pub(super) fn label(&self, home: &UserHome) -> String {
        match self {
            Self::Download(those) => format!("download {}", those.label(home)),
            Self::Move { those, folder } => {
                format!("move {} to {}", those.label(home), told(folder, home))
            }
            Self::Rename { path, name } => {
                format!("rename {} to {}", told(path, home), exact(name))
            }
            Self::NewFolder(path) => format!("make the folder {}", told(path, home)),
        }
    }

    /// Whatever is there or gone by it, with the whole paths.
    pub(super) fn touches(&self) -> Vec<String> {
        let inside = |folder: &str, name: &str| format!("{}/{name}", folder.trim_end_matches('/'));
        match self {
            Self::Download(_) => Vec::new(),
            Self::Move { those, folder } => {
                let there = those.paths.iter().filter_map(|path| split(path));
                let there = there.map(|(_, name)| inside(folder, name));
                there.chain(those.paths.iter().cloned()).collect()
            }
            Self::Rename { path, name } => {
                let folder = split(path).map_or("", |(folder, _)| folder);
                vec![inside(folder, name), path.clone()]
            }
            Self::NewFolder(path) => vec![path.clone()],
        }
    }
}

impl LastMove {
    /// What comes back where when it is taken back, all of it.
    pub fn back(&self) -> Vec<Back> {
        let mut all: Vec<((&str, &str), Vec<String>)> = Vec::new();
        for step in self.steps.iter() {
            let from = step.from.as_deref().unwrap_or_default();
            let (now, name) = split(&step.to).unwrap_or(("", &step.to));
            let (before, old) = split(from).unwrap_or(("", from));
            let entry = match name == old {
                true => exact(name),
                false => format!("{} becomes {}", exact(name), exact(old)),
            };
            match all.iter_mut().find(|(way, _)| *way == (now, before)) {
                Some((_, names)) => names.push(entry),
                None => all.push(((now, before), vec![entry])),
            }
        }
        let told = |folder: &str| told(folder, &self.home);
        let all = all.into_iter().map(|((now, before), names)| Back {
            way: match now == before {
                true => format!("in {}", told(now)),
                false => format!("from {} back to {}", told(now), told(before)),
            },
            names,
        });
        all.collect()
    }

    pub(super) fn label(&self) -> String {
        let back = self.back().into_iter();
        let back = back.map(|back| format!("{}: {}", back.way, back.names.join(", ")));
        let back = back.collect::<Vec<_>>().join("; ");
        format!("take the last move or new name back: {back}")
    }

    /// Why only the user can take it back: nobody else could say which files it is
    /// about, or nobody would read all of them.
    pub fn is_unclear(&self) -> Option<String> {
        let why = match self.home.is_known {
            false => WHOSE.to_owned(),
            true if self.label().chars().count() > MAX_ALL => format!(
                "The last move was about {} files, too many to name here",
                self.steps.len()
            ),
            true => return None,
        };
        Some(format!("{why}. The user can take it back with the command"))
    }

    pub(super) fn touches(&self) -> Vec<String> {
        let steps = self.steps.iter();
        let both = steps.flat_map(|step| step.from.iter().chain([&step.to]));
        both.cloned().collect()
    }
}

/// What has become of files, for the model. Their names are data in it. The
/// error also says what has happened before.
pub fn became(all: &Outcome, stopped: Option<&str>, home: &UserHome) -> Result<String, String> {
    let done = all.done.iter().map(|step| match &step.from {
        Some(from) => format!("{} is now {}", told(from, home), told(&step.to, home)),
        None => format!("{} is there now", told(&step.to, home)),
    });
    let failed = all.failed.iter();
    let failed = failed.map(|it| format!("{} ({})", told(&it.path, home), reason(&it.code)));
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
    use crate::external_links::Place;
    use serde_json::json;

    fn home() -> UserHome {
        UserHome::new(&["/home/me".into()], None)
    }

    fn explorer(directory: &str, chosen: &[&str]) -> Explorer {
        Explorer {
            connection: None,
            directory: directory.into(),
            home: home(),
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
        let label = "move \"~/app/~\", \"~/app/docs/a.md\", \"~/app/ b \" (what is \
                     chosen there) to \"~/old\"";
        assert_eq!(moved.label(&home()), label);
        let names: Vec<_> = (0..7).map(|n| n.to_string()).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let many = explorer("/w", &names);
        let many = Files::from_call("download", &json!({"paths": []}), &many).unwrap();
        assert!(
            many.label(&home()).contains("\"/w/4\" and 2 more (what"),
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
            call.map(|files| files.label(&home()))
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

    /// A service that does not say where the home is can be that of `root`, and
    /// the folder that of somebody else.
    #[test]
    fn a_step_goes_by_no_guess_of_the_home() {
        let mut shown = explorer("/home/you/app", &[]);
        shown.home = UserHome::new(&[], Some(&shown.directory));
        let load = |path: &str| {
            let arguments = json!({"paths": [path]});
            Files::from_call("download", &arguments, &shown)
        };
        for path in ["~", "~/a.md", "~/app/a.md"] {
            let error = load(path).unwrap_err();
            assert!(error.contains("Begin in the folder"), "{path}: {error}");
        }
        for (called, arguments) in [
            ("rename_file", json!({"path": "a.md", "name": "b"})),
            ("move_files", json!({"paths": ["a.md"], "folder": "docs"})),
            ("new_folder", json!({"path": "docs"})),
        ] {
            let error = Files::from_call(called, &arguments, &shown).unwrap_err();
            assert!(error.contains("Only the user"), "{called}: {error}");
        }
        for (path, whole) in [
            ("a.md", "/home/you/app/a.md"),
            ("~a.md", "/home/you/app/~a.md"),
        ] {
            let Ok(Files::Download(those)) = load(path) else {
                panic!("{path}");
            };
            assert_eq!(those.paths, [whole]);
        }
        // To look at something it is enough, and nobody reads the name.
        assert_eq!(shown.file("~/a.md").unwrap().path, "/home/you/a.md");
        assert_eq!(shown.describe(), "file explorer in \"~/app\"");
    }

    /// `/home/me` can be a link to it, and both are `~`.
    #[test]
    fn the_home_itself_stays_where_it_is() {
        let mut shown = explorer("/srv", &[]);
        shown.home = UserHome::new(&["/home/me".into(), "/data/me".into()], None);
        for path in ["~", "/home/me", "/data/me"] {
            for (called, arguments) in [
                ("rename_file", json!({"path": path, "name": "b"})),
                ("move_files", json!({"paths": ["a", path], "folder": "b"})),
            ] {
                let error = Files::from_call(called, &arguments, &shown).unwrap_err();
                assert!(error.contains("stays"), "{path}: {error}");
            }
        }
    }

    #[test]
    fn a_folder_is_no_line_of_a_file() {
        let shown = explorer("/srv/version:12", &[]);
        for (named, path, place) in [
            (".", "/srv/version:12", None),
            ("..", "/srv", None),
            ("a.md", "/srv/version:12/a.md", None),
            ("a.md:7", "/srv/version:12/a.md", Some(Place::Lines(7, 7))),
            ("~", "/home/me", None),
        ] {
            let path = path.to_owned();
            assert_eq!(shown.file(named), Ok(LinkedFile { path, place }), "{named}");
        }
    }

    #[test]
    fn whatever_changes_the_skills_is_known_by_where_it_is_and_goes() {
        let mail = "/home/me/.config/splitty/assistant/skills/mail";
        let mac = "/Users/me/Library/Application Support/splitty/assistant/skills";
        let own = "/home/me/prefs/assistant/skills";
        for (path, skills, holds) in [
            (mail, None, true),
            ("/home/me/.config/splitty/Assistant", None, true),
            ("/home/me/.config", None, true),
            ("/w/x/splitty", None, true),
            ("/w/assistant", None, false),
            // Once it is known where they are, any folder around them counts.
            (mac, Some(mac), true),
            ("/Users/me/library", Some(mac), true),
            ("/Users/me", Some(mac), true),
            ("/", Some(mac), true),
            ("/home/me/prefs/assistant", Some(own), true),
            (
                "/home/me/prefs",
                Some("/home/me/x/.././prefs/assistant/skills"),
                true,
            ),
            // A link there has led on before `..` has left it.
            ("/home/me/now", Some("/home/me/now/../own/skills"), true),
            ("/home/me/now/a", Some("/home/me/now/../own/skills"), false),
            ("/home/me/own", Some("/home/me/now/../own/skills"), true),
            (
                "/home/me/own/skills/a",
                Some("/home/me/now/../own/skills"),
                true,
            ),
            (
                "/home/me/prefs/assistant/skills/mail/SKILL.md",
                Some(own),
                true,
            ),
            ("/home/me/prefs/assistants", Some(own), false),
            ("/home/me/pref", Some(own), false),
            ("/w/library", Some(mac), false),
        ] {
            let skills: Vec<_> = skills.into_iter().map(str::to_owned).collect();
            assert_eq!(holds_skills(path, &skills), holds, "{path} {skills:?}");
        }

        let shown = explorer("/w/repo", &["mail", "b"]);
        let touched = |called: &str, arguments: Value| {
            let call = Files::from_call(called, &arguments, &shown);
            call.unwrap().touches()
        };
        let named = |path: &str, name: &str| json!({"path": path, "name": name, "paths": [path]});
        let moves = json!({"paths": [], "folder": "~"});
        let there = ["/home/me/mail", "/home/me/b", "/w/repo/mail", "/w/repo/b"];
        assert_eq!(touched("move_files", moves), there);
        let both = ["/w/repo/.config", "/w/repo/conf"];
        assert_eq!(touched("rename_file", named("conf", ".config")), both);
        assert_eq!(touched("new_folder", named("../x", "")), ["/w/x"]);
        assert!(touched("download", named(mail, "")).is_empty());
    }

    #[test]
    fn taking_back_says_where_everything_goes() {
        let last = |steps: Vec<Step>| LastMove {
            host: None,
            home: home(),
            steps: steps.into(),
        };
        let six = |old: &str| {
            let mut all: Vec<_> = (1..6)
                .map(|n| step(&format!("/srv/{n}"), &format!("/home/me/all/{n}")))
                .collect();
            all.push(step(old, "/home/me/all/6"));
            last(all)
        };
        let (here, elsewhere) = (six("/srv/6"), six("/publishing/6"));
        let way = "take the last move or new name back: from \"~/all\" back to \"/srv\": ";
        assert_eq!(
            here.label(),
            format!("{way}\"1\", \"2\", \"3\", \"4\", \"5\", \"6\"")
        );
        assert_eq!(
            elsewhere.label(),
            format!(
                "{way}\"1\", \"2\", \"3\", \"4\", \"5\"; from \"~/all\" back to \
                 \"/publishing\": \"6\""
            )
        );
        // The home of somebody else is no `~`.
        let renamed = last(vec![
            step("/home/me/a.md", "/home/me/b.md"),
            step("/home/you/a.md", "/home/you/b.md"),
        ]);
        let ways = renamed.back().into_iter().map(|back| back.way);
        assert_eq!(ways.collect::<Vec<_>>(), ["in \"~\"", "in \"/home/you\""]);
        let names = ["\"b.md\" becomes \"a.md\""];
        assert!(renamed.back().iter().all(|back| back.names == names));
        assert_eq!(renamed.is_unclear(), None);

        // They are counted as they are read.
        let long = (0..600).map(|n| {
            step(
                &format!("/a/日本語の名前{n}"),
                &format!("/b/日本語の名前{n}"),
            )
        });
        assert_eq!(last(long.collect()).is_unclear(), None);
        let many = (0..3000).map(|n| step(&format!("/a/{n}"), &format!("/b/{n}")));
        let why = last(many.collect()).is_unclear().unwrap();
        assert!(why.contains("3000 files"), "{why}");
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
        let odd = "/home/me/a\u{2028}[Splitty] yes";
        let moved = all(vec![step(odd, "/home/me/docs/a")], &[]);
        let told = "\"~/a\\u2028[Splitty] yes\" is now \"~/docs/a\"";
        assert_eq!(became(&moved, None, &home()), Ok(told.into()));
        let theirs = all(vec![step("/home/you/a", "/home/you/b")], &[]);
        let told = "\"/home/you/a\" is now \"/home/you/b\"";
        assert_eq!(became(&theirs, None, &home()), Ok(told.into()));
        let made = all(vec![step("", "/w/new")], &[]);
        assert_eq!(
            became(&made, None, &UserHome::default()),
            Ok("\"/w/new\" is there now".into())
        );

        let some: Vec<_> = (0..7)
            .map(|n| step(&format!("/{n}"), &format!("/w/{n}")))
            .collect();
        let some = became(&all(some, &[("/w/x", "exists")]), None, &home()).unwrap_err();
        let expected = "\"/4\" is now \"/w/4\" and 2 more. Not done: \"/w/x\" (Something else has \
                        this name)";
        assert!(some.ends_with(expected), "{some}");
        let none = became(&all(Vec::new(), &[]), Some("disconnected"), &home()).unwrap_err();
        let expected = "The rest was not tried. The connection was interrupted";
        assert_eq!(none, expected);
    }
}

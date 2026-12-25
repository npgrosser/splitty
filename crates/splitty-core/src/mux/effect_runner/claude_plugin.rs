//! Splitty's plugin for Claude Code. The agent host offers it while Claude Code
//! accepts it, and new terminals name it.
//!
//! With a policy against such plugins Claude Code does not start while the
//! variable has a value. So an offer needs a recent yes of the program that is
//! installed now. Without a renewal it ends by itself.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use std::{fs, io};

const VARIABLE: &str = "CLAUDE_CODE_PLUGIN_DIRS";
const FILES: [(&str, &str, &str); 2] = [
    (
        ".claude-plugin",
        "plugin.json",
        include_str!("claude-plugin/plugin.json"),
    ),
    (
        "hooks",
        "hooks.json",
        include_str!("claude-plugin/hooks.json"),
    ),
];
/// Claude Code reads a policy again after the same time.
pub const RENEWAL: Duration = Duration::from_secs(30 * 60);
/// Two renewals and some time for the answers.
const VALID: Duration = Duration::from_secs(65 * 60);

/// A time that all processes share, that goes on while the machine sleeps and
/// that nobody can set. It ends with the boot.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Moment {
    boot: String,
    seconds: u64,
}

impl Moment {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn now() -> Option<Self> {
        use nix::time::{clock_gettime, ClockId};
        #[cfg(target_os = "linux")]
        let clock = ClockId::CLOCK_BOOTTIME;
        // The one of macOS goes on during sleep.
        #[cfg(target_os = "macos")]
        let clock = ClockId::CLOCK_MONOTONIC;
        Some(Self {
            boot: crate::pty::boot_id()?.to_string(),
            seconds: clock_gettime(clock).ok()?.tv_sec().try_into().ok()?,
        })
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub fn now() -> Option<Self> {
        None
    }

    /// None if `earlier` is of another boot or not earlier.
    pub fn since(&self, earlier: &Self) -> Option<Duration> {
        let passed = self.seconds.checked_sub(earlier.seconds)?;
        (self.boot == earlier.boot).then_some(Duration::from_secs(passed))
    }
}

/// Stands beside the folder, which holds nothing but the plugin.
#[derive(Serialize, Deserialize)]
struct Offer {
    asked: Moment,
    program: PathBuf,
    identity: String,
}

pub fn folder() -> PathBuf {
    crate::config::run_dir().join("claude-plugin")
}

/// Changes with every update of the program.
pub fn identity(program: &Path) -> Option<String> {
    let file = fs::canonicalize(program).ok()?;
    let meta = file.metadata().ok()?;
    let changed = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!(
        "{} {} {}",
        file.display(),
        meta.len(),
        changed.as_nanos()
    ))
}

/// `program` has accepted the plugin, which was asked at this time.
pub fn offer(plugin: &Path, program: &Path, identity: String, asked: Moment) {
    let offer = Offer {
        asked,
        program: program.to_owned(),
        identity,
    };
    let publish = || -> io::Result<()> {
        if !real_folders(plugin) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        for (folder, file, content) in FILES {
            let file = plugin.join(folder).join(file);
            crate::config::write_private_file(&file, content.as_bytes())?;
        }
        crate::config::write_private_file(&stamp(plugin), &serde_json::to_vec(&offer)?)
    };
    if publish().is_err() {
        withdraw(plugin);
    }
}

/// Removes only what Splitty wrote.
pub fn withdraw(plugin: &Path) {
    let _ = fs::remove_file(stamp(plugin));
    if !real_folders(plugin) {
        return;
    }
    for (folder, file, content) in FILES {
        let folder = plugin.join(folder);
        let file = folder.join(file);
        if is_file_with(&file, content) {
            let _ = fs::remove_file(file);
        }
        // Fails while something else is there.
        let _ = fs::remove_dir(folder);
    }
    let _ = fs::remove_dir(plugin);
}

fn stamp(plugin: &Path) -> PathBuf {
    plugin.with_extension("json")
}

/// No link leads out of the folder, as far as it exists.
fn real_folders(plugin: &Path) -> bool {
    let folders = FILES.map(|(folder, ..)| plugin.join(folder));
    let mut all = folders.iter().map(PathBuf::as_path).chain([plugin]);
    all.all(|folder| match folder.symlink_metadata() {
        Ok(meta) => meta.is_dir(),
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    })
}

fn is_file_with(file: &Path, content: &str) -> bool {
    file.symlink_metadata().is_ok_and(|meta| meta.is_file())
        && fs::read(file).is_ok_and(|found| found == content.as_bytes())
}

fn holds_only(folder: &Path, expected: &[&str]) -> bool {
    let names = |entries: fs::ReadDir| {
        let names = entries.map(|entry| Ok(entry?.file_name()));
        names.collect::<io::Result<BTreeSet<_>>>()
    };
    let expected = expected.iter().map(|name| (*name).into()).collect();
    fs::read_dir(folder).and_then(names).ok() == Some(expected)
}

/// Whether the installed Claude Code has accepted the plugin a short time ago,
/// and nothing else is in its folder. `starts` is what the terminal starts in
/// place of a shell. The folder and the variables of the terminal decide what
/// a relative path means, so only an absolute one can be that Claude Code.
fn offered(plugin: &Path, now: &Moment, starts: Option<&Path>) -> bool {
    let offer = fs::read(stamp(plugin)).ok();
    let Some(offer) = offer.and_then(|offer| serde_json::from_slice::<Offer>(&offer).ok()) else {
        return false;
    };
    let accepted = |program: &Path| identity(program).as_ref() == Some(&offer.identity);
    now.since(&offer.asked).is_some_and(|age| age <= VALID)
        && accepted(&offer.program)
        && starts.is_none_or(|program| program.is_absolute() && accepted(program))
        && real_folders(plugin)
        && holds_only(plugin, &FILES.map(|(folder, ..)| folder))
        && FILES.iter().all(|(folder, file, content)| {
            let folder = plugin.join(folder);
            holds_only(&folder, &[file]) && is_file_with(&folder.join(file), content)
        })
}

/// The variable for a new terminal, if it differs from what the terminal
/// inherits. `agents` is the setting for the integration of agents, `program`
/// what the terminal starts in place of a shell.
pub(super) fn variable(agents: bool, program: Option<&Path>) -> Option<String> {
    let inherited = std::env::var_os(VARIABLE);
    let plugin = folder();
    let offered = agents && Moment::now().is_some_and(|now| offered(&plugin, &now, program));
    let value = value(inherited.as_deref(), &plugin, offered)?;
    Some(format!("{VARIABLE}={value}"))
}

/// The folders of the user in their order, then the plugin. A terminal of
/// Splitty can have started this process, so the plugin can be there already,
/// even if Claude Code no longer accepts it.
fn value(inherited: Option<&OsStr>, plugin: &Path, offered: bool) -> Option<String> {
    let inherited = inherited.filter(|value| !value.is_empty());
    let folders = inherited.map(std::env::split_paths).into_iter().flatten();
    let (own, mut folders): (Vec<_>, Vec<_>) = folders.partition(|folder| folder == plugin);
    if offered != own.is_empty() {
        return None;
    }
    folders.extend(offered.then(|| plugin.to_owned()));
    let value = std::env::join_paths(folders).ok()?;
    // An empty value names no folder, and Claude Code ignores it.
    value.into_string().ok()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_plugin_follows_the_folders_of_the_user() {
        let plugin = Path::new("/run/claude-plugin");
        let value =
            |inherited: Option<&str>, offered| value(inherited.map(OsStr::new), plugin, offered);
        assert_eq!(value(None, true).unwrap(), "/run/claude-plugin");
        let users = "~/one:/opt/two words";
        let both = format!("{users}:/run/claude-plugin");
        assert_eq!(value(Some(users), true).unwrap(), both);
        // Nothing to change in what a terminal inherits.
        assert_eq!(value(Some(&both), true), None);
        assert_eq!(value(Some(users), false), None);
        assert_eq!(value(None, false), None);
        // Claude Code accepts it no longer.
        assert_eq!(value(Some(&both), false).unwrap(), users);
        assert_eq!(value(Some("/run/claude-plugin"), false).unwrap(), "");
        // Then a terminal inherits the empty value.
        assert_eq!(value(Some(""), true).unwrap(), "/run/claude-plugin");
        assert_eq!(value(Some(""), false), None);
    }

    /// A folder for the plugin and a program that has accepted it just now.
    fn accepted() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, program) = (dir.path().join("claude-plugin"), dir.path().join("claude"));
        fs::write(&program, "one").unwrap();
        accept(&plugin, &program, &at(0));
        assert!(offered(&plugin, &at(0), None));
        (dir, plugin, program)
    }

    fn accept(plugin: &Path, program: &Path, asked: &Moment) {
        let identity = identity(program).unwrap();
        offer(plugin, program, identity, asked.clone());
    }

    /// Minutes before or after the question of a test.
    fn at(minutes: i64) -> Moment {
        Moment {
            boot: "one".into(),
            seconds: (100_000 + 60 * minutes).try_into().unwrap(),
        }
    }

    #[test]
    fn an_offer_needs_a_recent_yes_of_the_installed_program() {
        let (_dir, plugin, program) = accepted();
        let now = &at(0);
        let offered = |plugin: &Path, now: &Moment| offered(plugin, now, None);
        assert!(offered(&plugin, &at(65)));
        assert!(!offered(&plugin, &at(66)), "nobody has renewed it");
        assert!(!offered(&plugin, &at(-1)), "never from the future");
        let boot = "two".into();
        assert!(
            !offered(&plugin, &Moment { boot, ..at(1) }),
            "started again"
        );
        fs::write(&program, "another version").unwrap();
        assert!(!offered(&plugin, now));
        accept(&plugin, &program, now);
        assert!(offered(&plugin, now));
        fs::remove_file(&program).unwrap();
        assert!(!offered(&plugin, now));
        // An older Splitty had no more than the folder.
        fs::write(&program, "one").unwrap();
        accept(&plugin, &program, now);
        fs::remove_file(stamp(&plugin)).unwrap();
        assert!(!offered(&plugin, now));
    }

    #[test]
    fn a_direct_start_needs_the_yes_of_that_program() {
        let (dir, plugin, program) = accepted();
        let same = dir.path().join("link");
        std::os::unix::fs::symlink(&program, &same).unwrap();
        for starts in [&program, &same] {
            assert!(offered(&plugin, &at(0), Some(starts)));
        }
        let other = dir.path().join("other");
        fs::write(&other, "one").unwrap();
        assert!(!offered(&plugin, &at(0), Some(&other)));
        assert!(!offered(&plugin, &at(0), Some(Path::new("claude"))));
    }

    #[test]
    fn all_processes_share_a_time_that_goes_on() {
        let (one, two) = (Moment::now().unwrap(), Moment::now().unwrap());
        assert!(two.since(&one).unwrap() < Duration::from_secs(60));
    }

    #[test]
    fn the_folder_is_named_only_as_splitty_wrote_it_and_nothing_else_is_removed() {
        let (dir, plugin, program) = accepted();
        let now = &at(0);
        let offered = |plugin: &Path, now: &Moment| offered(plugin, now, None);
        let hooks = plugin.join("hooks/hooks.json");
        // A changed file, for example of another version, is written again.
        fs::write(&hooks, "{}").unwrap();
        assert!(!offered(&plugin, now));
        accept(&plugin, &program, now);
        assert!(offered(&plugin, now));
        for other in [plugin.join("notes"), plugin.join("hooks/notes")] {
            fs::write(&other, "mine").unwrap();
            assert!(!offered(&plugin, now));
            withdraw(&plugin);
            assert_eq!(fs::read(&other).unwrap(), b"mine");
            assert!(!hooks.exists());
            fs::remove_file(&other).unwrap();
            accept(&plugin, &program, now);
        }
        withdraw(&plugin);
        assert!(!plugin.exists());
        // A link leads to a folder that is not ours.
        let other = dir.path().join("other");
        fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, &plugin).unwrap();
        accept(&plugin, &program, now);
        assert!(!offered(&plugin, now));
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
    }
}

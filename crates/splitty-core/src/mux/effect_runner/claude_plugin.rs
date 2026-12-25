//! Names Splitty's plugin for Claude Code to new terminals. The agent host puts
//! the plugin there while Claude Code accepts it.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const VARIABLE: &str = "CLAUDE_CODE_PLUGIN_DIRS";

pub fn claude_plugin_dir() -> PathBuf {
    crate::config::run_dir().join("claude-plugin")
}

/// The variable for a new terminal, if it differs from what the terminal
/// inherits. `agents` is the setting for the integration of agents.
pub(super) fn variable(agents: bool) -> Option<String> {
    let inherited = std::env::var_os(VARIABLE);
    let plugin = claude_plugin_dir();
    let offered = agents && plugin.join("hooks/hooks.json").is_file();
    let value = value(inherited.as_deref(), &plugin, offered)?;
    Some(format!("{VARIABLE}={value}"))
}

/// The folders of the user in their order, then the plugin. A terminal of
/// Splitty can have started this process, so the plugin can be there already,
/// even if Claude Code no longer accepts it.
fn value(inherited: Option<&OsStr>, plugin: &Path, offered: bool) -> Option<String> {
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

#[cfg(test)]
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
    }
}

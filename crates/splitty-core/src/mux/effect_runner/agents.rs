//! Discovery never runs an agent. The picker gets identifiers only.
use crate::mux::{AgentCli, AgentLaunch};
use crate::pty::{CreateSessionOpts, PtyError};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.is_file()
            && path
                .metadata()
                .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

fn discover(paths: &[PathBuf]) -> Vec<(AgentCli, PathBuf)> {
    AgentCli::ALL
        .into_iter()
        .filter_map(|cli| {
            let path = paths
                .iter()
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(cli.id()))
                .find(|path| path.to_str().is_some() && executable(path))?;
            Some((cli, path))
        })
        .collect()
}

fn search_paths(path: &std::ffi::OsStr, home: Option<&Path>, mac: bool) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .collect();
    if let Some(home) = home.filter(|dir| dir.is_absolute()) {
        paths.push(home.join(".local/bin"));
    }
    // A Finder launch usually has no shell profile and no Homebrew PATH.
    if mac {
        paths.extend([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ]);
    }
    paths
}

fn own_search_paths() -> Vec<PathBuf> {
    search_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
        dirs::home_dir().as_deref(),
        cfg!(target_os = "macos"),
    )
}

/// The `PATH` for a CLI that is started without a shell. A '#!/usr/bin/env
/// node' shim must find its interpreter even from the app bundle.
pub fn agent_path() -> Option<String> {
    let paths = std::env::join_paths(own_search_paths()).ok()?;
    paths.into_string().ok()
}

fn installed() -> &'static [(AgentCli, PathBuf)] {
    static CACHE: OnceLock<Vec<(AgentCli, PathBuf)>> = OnceLock::new();
    CACHE.get_or_init(|| {
        if !cfg!(any(target_os = "linux", target_os = "macos")) {
            return Vec::new();
        }
        discover(&own_search_paths())
    })
}

/// As installed now. A program can come and go while this process runs.
pub fn find_agent(cli: AgentCli) -> Option<PathBuf> {
    let found = discover(&own_search_paths()).into_iter();
    found
        .filter(|(found, _)| *found == cli)
        .map(|(_, path)| path)
        .next()
}

/// The observer and launcher must agree even when WSL starts without a login shell.
pub fn installed_agent_path(cli: AgentCli) -> Option<&'static Path> {
    installed()
        .iter()
        .find(|(candidate, _)| *candidate == cli)
        .map(|(_, path)| path.as_path())
}

pub fn installed_agents() -> Vec<AgentCli> {
    installed().iter().map(|(cli, _)| *cli).collect()
}

pub(super) fn configure(opts: &mut CreateSessionOpts, launch: AgentLaunch) -> Result<(), PtyError> {
    let path = installed_agent_path(launch.cli)
        .ok_or_else(|| PtyError::SpawnFailed("agent is not installed".into()))?;
    configure_at(opts, launch, path)
}

fn configure_at(
    opts: &mut CreateSessionOpts,
    launch: AgentLaunch,
    path: &Path,
) -> Result<(), PtyError> {
    if !executable(path) {
        return Err(PtyError::SpawnFailed(
            "agent executable is unavailable".into(),
        ));
    }
    if !opts.dir.is_empty()
        && (!Path::new(&opts.dir).is_absolute() || !Path::new(&opts.dir).is_dir())
    {
        return Err(PtyError::SpawnFailed(
            "agent working directory is unavailable".into(),
        ));
    }
    // The resolved path bypasses profile execution. Keep the inherited ID
    // on the handle for the server's spawn announcement and future tabs.
    opts.command.clear();
    opts.restore_mode.clear();
    opts.shell = path
        .to_str()
        .ok_or_else(|| PtyError::SpawnFailed("invalid executable path".into()))?
        .into();
    #[cfg(target_os = "macos")]
    {
        let path =
            agent_path().ok_or_else(|| PtyError::SpawnFailed("invalid agent PATH".into()))?;
        opts.extra_env.retain(|entry| !entry.starts_with("PATH="));
        opts.extra_env.push(format!("PATH={path}"));
    }
    opts.shell_args.clear();
    if launch.expert {
        opts.shell_args.push(
            match launch.cli {
                AgentCli::Claude | AgentCli::Agy => "--dangerously-skip-permissions",
                AgentCli::Codex => "--dangerously-bypass-approvals-and-sandbox",
            }
            .into(),
        );
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn mac_agent_discovery_includes_both_homebrew_prefixes_without_shell_startup() {
        let home = Path::new("/Users/example");
        let path = std::ffi::OsStr::new(":/usr/bin:.:/bin:relative");
        let paths = search_paths(path, Some(home), true);
        let expected = [
            "/usr/bin",
            "/bin",
            "/Users/example/.local/bin",
            "/opt/homebrew/bin",
            "/usr/local/bin",
        ]
        .map(PathBuf::from);
        assert_eq!(paths, expected);
        assert_eq!(search_paths(path, Some(home), false), expected[..3]);
    }

    #[test]
    fn only_installed_agents_use_one_shot_arguments() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        for cli in AgentCli::ALL {
            fs::write(dir.join(cli.id()), b"fixture").unwrap();
            fs::set_permissions(dir.join(cli.id()), fs::Permissions::from_mode(0o600)).unwrap();
        }
        let paths = [PathBuf::from("."), dir.into(), dir.into()];
        assert!(discover(&paths).is_empty());
        for cli in AgentCli::ALL {
            fs::set_permissions(dir.join(cli.id()), fs::Permissions::from_mode(0o700)).unwrap();
        }
        let choices = discover(&paths);
        assert_eq!(choices.len(), 3);
        for (cli, path) in choices {
            let mut opts = CreateSessionOpts {
                id: "s".into(),
                shell_profile_id: "old".into(),
                shell: "old".into(),
                shell_args: vec!["old".into()],
                cols: 80,
                rows: 24,
                dir: dir.to_string_lossy().into(),
                command: "old".into(),
                restore_mode: "replay".into(),
                extra_env: vec![],
            };
            let mut launch = AgentLaunch { cli, expert: true };
            configure_at(&mut opts, launch, &path).unwrap();
            assert_eq!(opts.shell, path.to_str().unwrap());
            assert!(
                opts.command.is_empty()
                    && opts.shell_profile_id == "old"
                    && opts.restore_mode.is_empty()
            );
            let flag = if cli == AgentCli::Codex {
                "--dangerously-bypass-approvals-and-sandbox"
            } else {
                "--dangerously-skip-permissions"
            };
            assert_eq!(opts.shell_args, [flag]);
            launch.expert = false;
            configure_at(&mut opts, launch, &path).unwrap();
            #[cfg(target_os = "macos")]
            {
                let paths: Vec<_> = opts
                    .extra_env
                    .iter()
                    .filter_map(|v| v.strip_prefix("PATH="))
                    .collect();
                assert_eq!(paths.len(), 1);
                assert!(
                    std::env::split_paths(paths[0]).any(|p| p == Path::new("/opt/homebrew/bin"))
                );
            }
            assert!(opts.shell_args.is_empty());
            fs::remove_file(&path).unwrap();
            assert!(configure_at(&mut opts, launch, &path).is_err());
        }
    }
}

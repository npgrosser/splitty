//! Process startup configuration, parsed before creating a window.
use splitty_client_core::owned_service::{DesktopHandoff, LocalBackend, WslLaunch};
use std::ffi::OsString;
use std::io::{self, IsTerminal as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Options {
    pub smoke: bool,
    pub probe: bool,
    pub workspace_smoke: bool,
    pub web: bool,
    pub screenshot: Option<PathBuf>,
    pub backend: LocalBackend,
    /// The hosts that an application had open which has started this one.
    pub hosts: Vec<String>,
    pub help: bool,
}

#[cfg(any(target_os = "windows", test))]
pub mod wsl;

/// Compatibility guard. Earlier versions ran this executable as OpenSSH's
/// askpass dialog when started with `SPLITTY_SSH_ASKPASS=1`, and processes
/// they started (a long-running terminal multiplexer, an older CLI) may still
/// name it as their askpass program. Such a call must not open a second app:
/// it exits at once without a window and without an answer, so ssh treats
/// the question as unanswered. `var` reads the environment.
pub fn stale_askpass_call(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> bool {
    var("SPLITTY_SSH_ASKPASS").is_some_and(|value| value == "1")
}

static EXECUTABLE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Call it at the start: Linux no longer names a file that an update has
/// replaced since.
pub fn remember_executable() {
    if let Ok(executable) = std::env::current_exe() {
        let _ = EXECUTABLE.set(executable);
    }
}

/// Starts the application once more beside this one, as an ordinary launch in
/// the same place that opens the Screens of `hosts` again, or of those that
/// this one was to open if it has not come to it. Returns once it runs.
#[cfg_attr(
    test,
    expect(dead_code, reason = "a test must not start the application")
)]
pub fn start_again(hosts: Option<Vec<String>>) -> io::Result<()> {
    launch(options_again(std::env::args_os().skip(1), hosts))
}

/// Open a separate desktop. Do not copy a recovery ID, host list or
/// custom backend from the process that stays open.
#[cfg(not(test))]
pub fn start_fresh() -> io::Result<()> {
    launch(vec![FRESH.into()])
}

#[cfg_attr(test, expect(dead_code, reason = "tests never start the application"))]
fn launch(options: Vec<OsString>) -> io::Result<()> {
    let executable = EXECUTABLE.get();
    let executable = executable.ok_or_else(|| io::Error::other("its file is unknown"))?;
    let is_macos = cfg!(target_os = "macos");
    let mut command = command_again(executable, options, is_macos);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    // The terminal of this one may be closed under the new one.
    if io::stderr().is_terminal() {
        command.stderr(Stdio::null());
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    if command.get_program() == OPEN {
        let status = command.status()?;
        return status
            .success()
            .then_some(())
            .ok_or_else(|| io::Error::other(format!("the system could not open it ({status})")));
    }
    let child = command.spawn()?;
    // A fresh desktop may close before the desktop that launched it. Reap
    // the child without tying either desktop's lifetime to the other.
    #[cfg(unix)]
    let _ = std::thread::Builder::new()
        .name("desktop-wait".into())
        .spawn(move || {
            let mut child = child;
            let _ = child.wait();
        });
    #[cfg(not(unix))]
    drop(child);
    Ok(())
}

const RECONNECT: &str = "--reconnect-host";
const FRESH: &str = "--fresh-desktop";

/// A desktop that was resumed by its identity has ended with its service. An
/// ordinary launch takes what is left of it.
fn options_again(
    options: impl IntoIterator<Item = OsString>,
    hosts: Option<Vec<String>>,
) -> Vec<OsString> {
    let mut options = options.into_iter();
    let mut again = Vec::new();
    while let Some(option) = options.next() {
        if option == "--resume-desktop" || option == RECONNECT && hosts.is_some() {
            options.next();
        } else if option != FRESH {
            again.push(option);
        }
    }
    let hosts = hosts.into_iter().flatten();
    again.extend(hosts.flat_map(|host| [RECONNECT.into(), host.into()]));
    again
}

/// How macOS starts what is in a bundle: as an application of its own that
/// comes to the front.
const OPEN: &str = "/usr/bin/open";

fn command_again(executable: &Path, options: Vec<OsString>, is_macos: bool) -> Command {
    let is_bundle = |path: &&Path| path.extension().is_some_and(|kind| kind == "app");
    let bundle = executable.ancestors().find(is_bundle);
    let Some(bundle) = bundle.filter(|_| is_macos) else {
        let mut command = Command::new(executable);
        command.args(options);
        return command;
    };
    let mut command = Command::new(OPEN);
    command.arg("-n").arg(bundle);
    if !options.is_empty() {
        command.arg("--args").args(options);
    }
    command
}

static WSL_LAUNCH: std::sync::OnceLock<WslLaunch> = std::sync::OnceLock::new();

/// Keep the running backend target independent of settings for the next start.
pub fn set_wsl_launch(launch: &WslLaunch) {
    let _ = WSL_LAUNCH.set(launch.clone());
}

/// The WSL distribution of the local backend, when it runs in one; local
/// paths are then paths of that distribution.
pub fn wsl_distro() -> Option<&'static str> {
    WSL_LAUNCH.get().map(WslLaunch::distro)
}

#[cfg(all(windows, not(test)))]
pub fn agent_command() -> std::process::Command {
    WSL_LAUNCH
        .get()
        .expect("local terminals require a prepared WSL backend")
        .agent_command()
}

/// The WSL distributions the settings offer for local terminals. Blocks on
/// `wsl.exe`; call it off the UI thread.
pub fn wsl_distributions() -> Vec<String> {
    #[cfg(target_os = "windows")]
    return wsl::distributions();
    #[cfg(not(target_os = "windows"))]
    Vec::new()
}

/// Remembers a supported distribution for the next start. Blocks on
/// `wsl.exe`; call it off the UI thread.
pub fn select_wsl_distribution(distro: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    return wsl::select(distro);
    #[cfg(not(target_os = "windows"))]
    Err(format!(
        "'{distro}' is not a WSL distribution of this system."
    ))
}

impl Options {
    pub fn parse(
        arguments: impl IntoIterator<Item = String>,
        is_windows: bool,
        capture_enabled: bool,
    ) -> anyhow::Result<Self> {
        let mut result = Self {
            smoke: false,
            probe: false,
            workspace_smoke: false,
            web: false,
            screenshot: None,
            backend: LocalBackend::Embedded,
            hosts: Vec::new(),
            help: false,
        };
        let mut distro = None;
        let mut backend = None;
        let mut config = None;
        let mut handoff = None;
        let mut arguments = arguments.into_iter();
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--smoke" => {
                    result.smoke = true;
                    result.probe = true;
                }
                "--probe" => result.probe = true,
                "--workspace-smoke" => result.workspace_smoke = true,
                "--handoff" | "--resume-desktop" | FRESH => {
                    anyhow::ensure!(
                        handoff.is_none(),
                        "Specify only one of --handoff, --fresh-desktop or --resume-desktop"
                    );
                    handoff = Some(match argument.as_str() {
                        // Old Start menu shortcuts open the same workspace as a normal launch.
                        "--handoff" => DesktopHandoff::Open,
                        FRESH => DesktopHandoff::Start,
                        _ => DesktopHandoff::resume(&value(&mut arguments, &argument)?)?,
                    });
                }
                "--web-spike" => {
                    result.web = true;
                    result.probe = true;
                }
                "--screenshot" => {
                    result.screenshot = Some(PathBuf::from(value(&mut arguments, &argument)?));
                }
                RECONNECT => result.hosts.push(value(&mut arguments, &argument)?),
                "--wsl-distro" => {
                    assign(&mut distro, value(&mut arguments, &argument)?, &argument)?
                }
                "--wsl-backend" => {
                    assign(&mut backend, value(&mut arguments, &argument)?, &argument)?
                }
                "--wsl-config-dir" => {
                    assign(&mut config, value(&mut arguments, &argument)?, &argument)?
                }
                "--help" | "-h" => {
                    result.help = true;
                    return Ok(result);
                }
                other => anyhow::bail!("Unknown native preview argument: {other}"),
            }
        }
        if result.workspace_smoke && result.probe {
            anyhow::bail!("--workspace-smoke cannot be combined with probe flags");
        }
        if handoff.is_some() && result.probe {
            anyhow::bail!(
                "Desktop handoff requires the workspace and cannot be combined with probe flags"
            );
        }
        if result.workspace_smoke && matches!(handoff, Some(DesktopHandoff::Resume(_))) {
            anyhow::bail!("--workspace-smoke cannot run against a resumed desktop");
        }
        if result.screenshot.is_some() && (!result.smoke || !capture_enabled) {
            anyhow::bail!("--screenshot requires --smoke and a build with --features capture");
        }
        // Test probes never claim a user's running desktop. A workspace
        // smoke exercises the real helper in a new private workspace.
        let handoff = if result.probe {
            None
        } else if result.workspace_smoke {
            Some(DesktopHandoff::Start)
        } else {
            Some(handoff.unwrap_or(DesktopHandoff::Open))
        };
        let configured = distro.is_some() || backend.is_some() || config.is_some();
        if configured && (!is_windows || result.probe) {
            anyhow::bail!("WSL options are supported only by the Windows workspace");
        }
        // Without WSL options the Windows workspace chooses a distribution and
        // installs its backend (`wsl::prepare`) before launching the workspace.
        if configured {
            let (Some(distro), Some(backend), Some(config)) = (distro, backend, config) else {
                anyhow::bail!(
                    "An explicit WSL target requires --wsl-distro NAME --wsl-backend /absolute/path/to/splitty --wsl-config-dir /absolute/config"
                );
            };
            result.backend = LocalBackend::Wsl(
                WslLaunch::new(distro, backend, Some(config))?.with_handoff(handoff),
            );
        } else if let Some(request) = handoff {
            result.backend = LocalBackend::Handoff(request);
        }
        Ok(result)
    }
}

fn value(arguments: &mut impl Iterator<Item = String>, flag: &str) -> anyhow::Result<String> {
    let value = arguments
        .next()
        .ok_or_else(|| anyhow::anyhow!("{flag} requires a value"))?;
    anyhow::ensure!(!value.starts_with("--"), "{flag} requires a value");
    Ok(value)
}

fn assign(target: &mut Option<String>, value: String, flag: &str) -> anyhow::Result<()> {
    anyhow::ensure!(target.is_none(), "{flag} may only be specified once");
    *target = Some(value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{stale_askpass_call, Options};
    use splitty_client_core::owned_service::{DesktopHandoff, LocalBackend};

    #[test]
    fn an_askpass_call_of_an_earlier_version_is_recognised() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| {
                pairs
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| value.into())
            }
        };
        assert!(stale_askpass_call(env(&[("SPLITTY_SSH_ASKPASS", "1")])));
        assert!(stale_askpass_call(env(&[
            ("SPLITTY_SSH_ASKPASS", "1"),
            ("SSH_ASKPASS_PROMPT", "confirm"),
        ])));
        assert!(!stale_askpass_call(env(&[])));
        assert!(!stale_askpass_call(env(&[("SPLITTY_SSH_ASKPASS", "0")])));
        assert!(!stale_askpass_call(env(&[("SPLITTY_SSH_ASKPASS", "")])));
    }

    #[test]
    fn the_application_starts_again_as_an_ordinary_launch_in_the_same_place() {
        let with_hosts = |options: &[&str], hosts: Option<&[&str]>| -> Vec<String> {
            let hosts = hosts.map(|hosts| hosts.iter().map(ToString::to_string).collect());
            let options = super::options_again(options.iter().map(Into::into), hosts);
            let options = options.into_iter().map(|option| option.into_string());
            options.map(Result::unwrap).collect()
        };
        let again = |options: &[&str]| with_hosts(options, None);
        let instance = "0123456789abcdef0123456789abcdef";
        let target = [
            "--wsl-distro",
            "Ubuntu 24.04",
            "--wsl-backend",
            "/opt/splitty",
            "--wsl-config-dir",
            "/tmp/config",
        ];
        assert!(again(&[]).is_empty());
        assert!(again(&["--fresh-desktop"]).is_empty());
        assert_eq!(again(&target), target);
        let fresh = [&target[..], &["--fresh-desktop"]].concat();
        assert_eq!(
            parse(&fresh, true).unwrap().backend.handoff(),
            Some(DesktopHandoff::Start)
        );
        assert_eq!(again(&fresh), target);
        let resumed = [&target[..2], &["--resume-desktop", instance], &target[2..]];
        assert_eq!(again(&resumed.concat()), target);
        let launch = parse(&target, true).unwrap().backend.handoff();
        assert_eq!(launch, Some(DesktopHandoff::Open));

        // Those that were open, else those that it was to open itself.
        let first = with_hosts(&target, Some(&["vm2", "me@vm1:2222"]));
        assert_eq!(first[..target.len()], target);
        let first: Vec<_> = first.iter().map(String::as_str).collect();
        let hosts = |options: &[String]| {
            let options: Vec<_> = options.iter().map(String::as_str).collect();
            parse(&options, true).unwrap().hosts
        };
        assert_eq!(hosts(&again(&first)), ["vm2", "me@vm1:2222"]);
        assert_eq!(hosts(&with_hosts(&first, Some(&["vm3"]))), ["vm3"]);
        assert_eq!(with_hosts(&first, Some(&[])), target);
        assert!(parse(&["--reconnect-host"], true).is_err());
    }

    #[test]
    fn a_bundle_is_opened_by_its_system_and_any_other_file_is_run() {
        let command = |file: &str, options: &[&str], is_macos| {
            let options = options.iter().map(Into::into).collect();
            let command = super::command_again(std::path::Path::new(file), options, is_macos);
            let words = std::iter::once(command.get_program()).chain(command.get_args());
            let words: Vec<_> = words
                .map(|word| word.to_str().unwrap().to_owned())
                .collect();
            words
        };
        let bundled = "/Applications/My Splitty.app/Contents/MacOS/splitty-gpui";
        let bundle = "/Applications/My Splitty.app";
        assert_eq!(command(bundled, &[], true), ["/usr/bin/open", "-n", bundle]);
        assert_eq!(
            command(bundled, &["--handoff"], true),
            ["/usr/bin/open", "-n", bundle, "--args", "--handoff"]
        );
        for (file, is_macos) in [("/opt/splitty-gpui", true), (bundled, false)] {
            let run = command(file, &["--handoff", "a b"], is_macos);
            assert_eq!(run, [file, "--handoff", "a b"]);
        }
    }

    fn parse(args: &[&str], windows: bool) -> anyhow::Result<Options> {
        Options::parse(args.iter().map(|arg| (*arg).to_owned()), windows, false)
    }

    #[test]
    fn regular_launch_and_legacy_shortcut_restore_while_smoke_is_always_fresh() {
        let instance = "0123456789abcdef0123456789abcdef";
        let resume = DesktopHandoff::resume(instance).unwrap();
        for windows in [false, true] {
            assert_eq!(
                parse(&[], windows).unwrap().backend.handoff(),
                Some(DesktopHandoff::Open)
            );
            assert_eq!(
                parse(&["--probe"], windows).unwrap().backend.handoff(),
                None
            );
            for args in [
                vec!["--fresh-desktop"],
                vec!["--workspace-smoke"],
                vec!["--handoff", "--workspace-smoke"],
            ] {
                assert_eq!(
                    parse(&args, windows).unwrap().backend.handoff(),
                    Some(DesktopHandoff::Start)
                );
            }
            assert_eq!(
                parse(&["--handoff"], windows).unwrap().backend.handoff(),
                Some(DesktopHandoff::Open)
            );
            assert_eq!(
                parse(&["--resume-desktop", instance], windows)
                    .unwrap()
                    .backend
                    .handoff(),
                Some(resume)
            );
        }
        let explicit = parse(
            &[
                "--resume-desktop",
                instance,
                "--wsl-distro",
                "Test Linux",
                "--wsl-backend",
                "/opt/splitty",
                "--wsl-config-dir",
                "/tmp/settings",
            ],
            true,
        )
        .unwrap();
        assert_eq!(explicit.backend.handoff(), Some(resume));
        assert!(
            matches!(explicit.backend, LocalBackend::Wsl(launch) if launch.distro() == "Test Linux")
        );
    }

    #[test]
    fn handoff_rejects_ambiguous_instances_and_fixture_work_on_a_resumed_desktop() {
        let id = "0123456789abcdef0123456789abcdef";
        for args in [
            vec!["--fresh-desktop", "--resume-desktop", id],
            vec!["--fresh-desktop", "--handoff"],
            vec!["--fresh-desktop", "--probe"],
            vec!["--resume-desktop"],
            vec!["--resume-desktop", ""],
            vec!["--resume-desktop", &id[1..]],
            vec!["--resume-desktop", "0123456789ABCDEF0123456789ABCDEF"],
            vec!["--resume-desktop", "0123456789abcdef0123456789abcdeg"],
            vec!["--resume-desktop", "01234567-89ab-cdef-0123-456789abcdef"],
            vec!["--resume-desktop", id, "--resume-desktop", id],
            vec!["--handoff", "--handoff"],
            vec!["--handoff", "--resume-desktop", id],
            vec!["--resume-desktop", id, "--handoff"],
            vec!["--resume-desktop", id, "--workspace-smoke"],
            vec!["--handoff", "--probe"],
            vec!["--smoke", "--resume-desktop", id],
        ] {
            assert!(parse(&args, false).is_err(), "{args:?}");
        }
    }

    #[test]
    fn an_explicit_windows_target_is_complete_and_no_options_leave_the_choice_to_startup() {
        assert!(matches!(
            parse(&[], true).unwrap().backend,
            LocalBackend::Handoff(DesktopHandoff::Open)
        ));
        assert!(parse(&["--wsl-distro", "Test Linux"], true).is_err());
        let args = [
            "--wsl-distro",
            "Test Linux",
            "--wsl-backend",
            "/tmp/preview backend/splitty",
            "--wsl-config-dir",
            "/tmp/preview configuration",
        ];
        assert_eq!(
            parse(&args, true).unwrap().backend.handoff(),
            Some(DesktopHandoff::Open)
        );
        assert!(matches!(
            parse(&args, true).unwrap().backend,
            LocalBackend::Wsl(_)
        ));
        assert!(parse(&args, false).is_err());
        let mut repeated = args.to_vec();
        repeated.extend(["--wsl-distro", "Another Linux"]);
        assert!(parse(&repeated, true).is_err());
        let mut relative = args;
        relative[3] = "relative/splitty";
        assert!(parse(&relative, true).is_err());
    }

    #[test]
    fn help_and_unix_defaults_work_without_wsl_and_probe_flags_remain_scoped() {
        assert!(parse(&["--help"], true).unwrap().help);
        assert!(matches!(
            parse(&[], false).unwrap().backend,
            LocalBackend::Handoff(DesktopHandoff::Open)
        ));
        assert!(
            parse(&["--workspace-smoke"], false)
                .unwrap()
                .workspace_smoke
        );
        assert!(parse(&["--workspace-smoke", "--probe"], false).is_err());
        assert!(parse(&["--screenshot", "capture.png"], false).is_err());
        assert!(parse(&["--unknown"], false).is_err());
        assert!(parse(&["--wsl-distro", "--wsl-backend"], true).is_err());
    }
}

//! Installing the client's own server on a host.
//!
//! One probe tells the host's kernel (Linux or macOS), architecture, home
//! directory and whether this version is installed. When it is not, the
//! payload goes over the SSH connection's standard input into an owner-only
//! directory, its checksum is verified on the host before anything is
//! unpacked, and the server is moved to
//! `~/.local/share/splitty/remote/<version>/` only once it has been seen to
//! run there. Nothing is downloaded by the host.
//!
//! Both scripts are constant single lines without single quotes, run as
//! `sh -c '<script>' <name> <quoted values>`: the host's login shell, which may
//! be fish or csh, only parses that outer line.

use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use splitty_transport::budget::{ConnectionBudget, Lease};

use crate::ssh::{is_sha256, is_version, run_checked, CommandLine, Executor, SshError};

/// Where versions are installed, below the host's home directory.
pub const REMOTE_DIR: &str = ".local/share/splitty/remote";

/// The environment variable that names a payload archive (development, tests).
pub const PAYLOAD_VARIABLE: &str = "SPLITTY_REMOTE_PAYLOAD";

/// The kernels a host may run, as `uname -s` names them.
pub const KERNELS: [&str; 2] = ["Linux", "Darwin"];

pub use crate::ssh::CONFIG_DIR_VARIABLE;

/// The configuration directory of the server installed on a macOS host,
/// below the host's home directory: apart from the desktop app's
/// `~/Library/Application Support/splitty`.
pub const MACOS_CONFIG_DIR: &str = ".config/splitty";

/// The archives built into this client (`build.rs`).
mod built_in {
    include!(concat!(env!("OUT_DIR"), "/payloads.rs"));
}

/// `uname -m` as payloads name architectures.
pub fn normalize_arch(machine: &str) -> &str {
    match machine {
        "amd64" => "x86_64",
        "arm64" => "aarch64",
        other => other,
    }
}

/// Prints the kernel, the architecture, `$HOME`, the marker of version `$1`
/// when that version's server is installed, and `daemon=<version>` when a
/// daemon runs from an installed server (the first found, read from `ps`).
const PROBE: &str = r#"printf "%s\n" "$(uname -s)" "$(uname -m)" "$HOME"; base="$HOME/.local/share/splitty/remote"; d="$base/$1"; if [ -x "$d/splitty" ] && [ -f "$d/.payload-sha256" ]; then cat "$d/.payload-sha256"; fi; procs=$(ps -axo args= 2>/dev/null || true); for r in "$base"/*/; do r=${r%/}; [ -x "$r/splitty" ] && [ -f "$r/.payload-sha256" ] || continue; case "$procs" in *"$r/splitty daemon run"*) printf "daemon=%s\n" "${r##*/}"; break;; esac; done"#;

/// Prints the installed versions of a host whose `PATH` has no `splitty`.
const INSTALLED: &str = r#"command -v splitty >/dev/null 2>&1 && exit 0; for r in "$HOME/.local/share/splitty/remote"/*/; do r=${r%/}; if [ -x "$r/splitty" ] && [ -f "$r/.payload-sha256" ]; then printf "%s\n" "${r##*/}"; fi; done"#;

/// Installs version `$1` from the archive on standard input, whose SHA-256 is
/// `$2`, checked with `sha256sum` or, where that is missing, `shasum -a 256`.
/// Exits with 3 when the checksum does not match, with 4 when the unpacked
/// server does not run and with 5 when the host has neither tool; then nothing
/// is moved into place. The versions processes run are kept, read from
/// `/proc` or, on a host without it (macOS), from `ps`.
const INSTALL: &str = r#"set -e; umask 077; base="$HOME/.local/share/splitty/remote"; mkdir -p "$base"; tmp=$(mktemp -d "$base/.install.XXXXXX"); cleanup() { rm -rf "$tmp" "$tmp.old"; }; trap cleanup EXIT; cat > "$tmp/payload"; if command -v sha256sum >/dev/null 2>&1; then sum=sha256sum; elif command -v shasum >/dev/null 2>&1; then sum="shasum -a 256"; else exit 5; fi; printf "%s  %s\n" "$2" "$tmp/payload" | $sum -c - >/dev/null 2>&1 || exit 3; tar -xzf "$tmp/payload" -C "$tmp"; rm -f "$tmp/payload"; chmod 755 "$tmp/splitty"; "$tmp/splitty" --version >/dev/null 2>&1 || exit 4; printf "%s\n" "$2" > "$tmp/.payload-sha256"; final="$base/$1"; if [ -e "$final" ]; then mv "$final" "$tmp.old"; fi; mv "$tmp" "$final"; rm -rf "$tmp.old"; trap - EXIT; if [ -d /proc/self ]; then exes=$(ls -l /proc/[0-9]*/exe 2>/dev/null || true); else exes=$(ps -axo comm= 2>/dev/null || true); fi; for d in "$base"/*/; do d=${d%/}; [ -d "$d" ] || continue; [ "$d" = "$final" ] && continue; case "$exes" in *"$d/splitty"*) continue;; esac; rm -rf "$d"; done"#;

/// Why the server could not be installed.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error(transparent)]
    Ssh(#[from] SshError),

    #[error("{host} runs {kernel}; Splitty supports Linux and macOS hosts only")]
    UnsupportedKernel {
        host: String,
        kernel: String,
        allocation: Option<Box<Lease>>,
    },

    #[error("{host} gave an unexpected answer to the probe: {detail}")]
    InvalidProbe {
        host: String,
        detail: String,
        allocation: Option<Box<Lease>>,
    },

    #[error("version {0:?} cannot be installed (unexpected characters)")]
    InvalidVersion(String),

    #[error("the payload {path} could not be read: {source}")]
    PayloadUnreadable { path: PathBuf, source: io::Error },

    #[error("this client could not pack itself as a server: {0}")]
    SelfPayload(String),

    #[error("the server arrived corrupted on {host} (checksum mismatch); nothing was installed")]
    Checksum {
        host: String,
        allocation: Option<Box<Lease>>,
    },

    #[error(
        "{host} has neither sha256sum nor shasum to verify the server's checksum; \
         nothing was installed"
    )]
    NoChecksumTool {
        host: String,
        allocation: Option<Box<Lease>>,
    },

    #[error(
        "the server does not run on {host} ({arch}); nothing was installed. \
         Is the payload built for that architecture?"
    )]
    DoesNotRun {
        host: String,
        arch: String,
        allocation: Option<Box<Lease>>,
    },
}

/// What begins the probe's line about a running daemon.
const DAEMON_LINE: &str = "daemon=";

/// What the probe found on the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub kernel: String,
    pub arch: String,
    pub home: String,
    /// The checksum marker of the probed version, when it is installed.
    pub marker: Option<String>,
    /// The version of an installed server a daemon runs from.
    pub daemon: Option<String>,
}

/// Parse the probe's output, checking `$HOME` before it is ever used.
pub fn parse_probe(host: &str, stdout: &[u8]) -> Result<Probe, InstallError> {
    parse_probe_budgeted(host, stdout, &ConnectionBudget::default())
}

fn diagnostic_storage(budget: &ConnectionBudget, bytes: usize) -> Result<Box<Lease>, InstallError> {
    budget
        .reserve(
            bytes + std::mem::size_of::<InstallError>() + std::mem::size_of::<Lease>(),
            false,
        )
        .map(Box::new)
        .map_err(|error| SshError::Spawn(io::Error::new(io::ErrorKind::WouldBlock, error)).into())
}

fn parse_probe_budgeted(
    host: &str,
    stdout: &[u8],
    budget: &ConnectionBudget,
) -> Result<Probe, InstallError> {
    let invalid = |detail: &str| {
        let allocation = match diagnostic_storage(budget, host.len() + detail.len()) {
            Ok(storage) => storage,
            Err(error) => return error,
        };
        InstallError::InvalidProbe {
            host: host.to_owned(),
            detail: detail.to_owned(),
            allocation: Some(allocation),
        }
    };
    let text = std::str::from_utf8(stdout).map_err(|_| invalid("not UTF-8"))?;
    let mut lines = text.strip_suffix('\n').unwrap_or(text).split('\n');
    let (Some(kernel), Some(arch), Some(home)) = (lines.next(), lines.next(), lines.next()) else {
        return Err(invalid("expected three to five lines"));
    };
    let mut marker = lines.next();
    let mut daemon = marker.and_then(|line| line.strip_prefix(DAEMON_LINE));
    if daemon.is_some() {
        marker = None;
    } else {
        daemon = match lines.next() {
            None => None,
            Some(line) => match line.strip_prefix(DAEMON_LINE) {
                Some(version) => Some(version),
                None => return Err(invalid("expected three to five lines")),
            },
        };
    }
    if lines.next().is_some() {
        return Err(invalid("expected three to five lines"));
    }
    if daemon.is_some_and(|version| !is_version(version)) {
        return Err(invalid("invalid daemon version"));
    }
    if kernel.is_empty() || arch.is_empty() || kernel.len() > 256 || arch.len() > 256 {
        return Err(invalid("invalid kernel or architecture"));
    }
    if marker.is_some_and(|marker| marker.len() > 64) {
        return Err(invalid("invalid checksum marker"));
    }
    if !home.starts_with('/') || home.len() > 4096 || home.chars().any(char::is_control) {
        return Err(invalid("the home directory is not an absolute path"));
    }
    Ok(Probe {
        kernel: kernel.to_owned(),
        arch: arch.to_owned(),
        home: home.to_owned(),
        marker: marker.map(str::to_owned),
        daemon: daemon.map(str::to_owned),
    })
}

/// Where a payload comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PayloadSource {
    /// The archive named by [`PAYLOAD_VARIABLE`].
    Environment(PathBuf),
    /// An archive built into this client, checksum computed at build time.
    BuiltIn,
    /// This client, a static Linux build of the host's architecture.
    Itself,
}

/// A server archive and the checksum of exactly these bytes.
pub struct Payload {
    pub bytes: Vec<u8>,
    pub sha256: String,
    pub source: PayloadSource,
}

impl Payload {
    pub fn new(bytes: Vec<u8>, source: PayloadSource) -> Self {
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        Self {
            bytes,
            sha256,
            source,
        }
    }
}

/// The payload for a host of kernel `kernel` (`uname -s`) and architecture
/// `arch` (`uname -m`), if this client has one: [`PAYLOAD_VARIABLE`] first,
/// then an archive built in, then the client itself.
pub fn payload_for(kernel: &str, arch: &str) -> Result<Option<Payload>, InstallError> {
    choose_payload(
        kernel,
        arch,
        std::env::var_os(PAYLOAD_VARIABLE),
        built_in::BUILT_IN,
        itself,
    )
}

/// The order of the payload sources, with each source passed in.
fn choose_payload(
    kernel: &str,
    arch: &str,
    environment: Option<std::ffi::OsString>,
    built_in: &[(&str, &str, &[u8], &str)],
    itself: impl FnOnce(&str) -> Result<Option<Payload>, InstallError>,
) -> Result<Option<Payload>, InstallError> {
    if let Some(path) = environment.filter(|v| !v.is_empty()) {
        let path = PathBuf::from(path);
        let bytes = std::fs::read(&path).map_err(|source| InstallError::PayloadUnreadable {
            path: path.clone(),
            source,
        })?;
        return Ok(Some(Payload::new(bytes, PayloadSource::Environment(path))));
    }
    let arch = normalize_arch(arch);
    if let Some((.., bytes, sha256)) = built_in
        .iter()
        .find(|(for_kernel, for_arch, ..)| *for_kernel == kernel && *for_arch == arch)
    {
        return Ok(Some(Payload {
            bytes: bytes.to_vec(),
            sha256: (*sha256).to_owned(),
            source: PayloadSource::BuiltIn,
        }));
    }
    // A static Linux client serves only Linux hosts.
    if kernel != "Linux" {
        return Ok(None);
    }
    itself(arch)
}

/// This client as a payload, when it is a static Linux build for `arch`.
fn itself(arch: &str) -> Result<Option<Payload>, InstallError> {
    #[cfg(all(target_os = "linux", target_env = "musl"))]
    if arch == std::env::consts::ARCH {
        let executable =
            std::env::current_exe().map_err(|e| InstallError::SelfPayload(e.to_string()))?;
        let integration = executable
            .parent()
            .map(|dir| dir.join("shell-integration"))
            .filter(|dir| dir.is_dir());
        let bytes = pack(&executable, integration.as_deref())
            .map_err(|e| InstallError::SelfPayload(e.to_string()))?;
        return Ok(Some(Payload::new(bytes, PayloadSource::Itself)));
    }
    #[cfg(not(all(target_os = "linux", target_env = "musl")))]
    let _ = arch;
    Ok(None)
}

/// A server archive in the layout the WSL payload uses: `splitty` and
/// `shell-integration/` at the top level, packed with the local `tar`.
#[cfg(unix)]
pub fn pack(
    executable: &std::path::Path,
    shell_integration: Option<&std::path::Path>,
) -> io::Result<Vec<u8>> {
    let staging = tempfile_dir()?;
    let result = (|| {
        std::os::unix::fs::symlink(executable, staging.join("splitty"))?;
        let mut entries = vec!["splitty"];
        if let Some(dir) = shell_integration {
            std::os::unix::fs::symlink(dir, staging.join("shell-integration"))?;
            entries.push("shell-integration");
        }
        // -h archives what the symlinks point to.
        let output = std::process::Command::new("tar")
            .args(["-czhf", "-", "-C"])
            .arg(&staging)
            .args(&entries)
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "tar failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(output.stdout)
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// A fresh private directory below the system's temporary directory.
#[cfg(unix)]
fn tempfile_dir() -> io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let base = std::env::temp_dir();
    for attempt in 0..100u32 {
        let dir = base.join(format!("splitty-pack-{}-{attempt}", std::process::id()));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free temporary directory"))
}

/// The command that runs the host's server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Server {
    /// The server installed below [`REMOTE_DIR`], by its absolute path, and
    /// on a macOS host the configuration directory of its own it runs with.
    Installed {
        path: String,
        config_dir: Option<String>,
    },
    /// `splitty` from the host's `PATH`.
    Path,
}

impl Server {
    /// A command line that starts with this server.
    pub fn command(&self) -> CommandLine {
        match self {
            // `env` is a program, so the line works in any login shell, and
            // the daemon and its panes inherit the variable.
            Server::Installed {
                path,
                config_dir: Some(dir),
            } => CommandLine::new("env")
                .value(&format!("{CONFIG_DIR_VARIABLE}={dir}"))
                .value(path),
            Server::Installed {
                path,
                config_dir: None,
            } => CommandLine::program(path),
            Server::Path => CommandLine::new("splitty"),
        }
    }

    /// The same as words, for a command with values of any content
    /// ([`crate::ssh::Ssh::call`]).
    pub fn words(&self) -> Vec<String> {
        match self {
            Server::Installed { path, config_dir } => {
                let environment = config_dir.as_ref().map(|dir| {
                    let variable = format!("{CONFIG_DIR_VARIABLE}={dir}");
                    ["env".to_owned(), variable]
                });
                let words = environment.into_iter().flatten();
                words.chain([path.clone()]).collect()
            }
            Server::Path => vec!["splitty".to_owned()],
        }
    }

    /// How to name it in a hint to the user.
    pub fn display(&self) -> &str {
        match self {
            Server::Installed { path, .. } => path,
            Server::Path => "splitty",
        }
    }
}

/// What [`prepare`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub server: Server,
    pub probe: Probe,
    /// Whether a payload was uploaded now.
    pub uploaded: bool,
    /// Whether this client had a payload for the host.
    pub had_payload: bool,
    /// The version of the running daemon's own server, when that is used in
    /// place of this client's.
    pub kept: Option<String>,
}

/// What [`prepare`] does on a host whose daemon runs from an installed
/// server of another version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Running {
    /// Use that server and upload nothing.
    Keep,
    /// Install this client's server beside it.
    Install,
    /// Use this client's server and install nothing: for the own machine
    /// ([`prepare_own`]).
    Ask,
    /// Use the server that a connection to the host uses and install nothing:
    /// for a desktop app that is open there.
    Find,
}

/// The server for the own machine: the one its daemon runs from, as on a host,
/// or this client's own `cli`. Only an update that the user has confirmed
/// installs one, where clients that come over SSH find it later.
pub async fn prepare_own<E: Executor>(
    executor: &E,
    version: &str,
    running: Running,
    cli: Option<&Path>,
    payload_for: impl FnOnce(&str, &str) -> Result<Option<Payload>, InstallError>,
    on_install: impl FnOnce(&Probe),
) -> Result<Prepared, InstallError> {
    let payload_for = |kernel: &str, arch: &str| match running {
        Running::Install => payload_for(kernel, arch),
        Running::Keep | Running::Ask | Running::Find => Ok(None),
    };
    let mut prepared = prepare(executor, version, running, payload_for, on_install).await?;
    // An update without a server to install is left to the one in the `PATH`, as
    // on a host: a daemon must not come to run from the program of the app. For
    // a question that program comes before a server that was installed once. The
    // only one may be that of the daemon that could not answer.
    let asks = running != Running::Install && prepared.kept.is_none();
    if let Some(cli) = cli.filter(|_| asks).and_then(Path::to_str) {
        // The daemon of SSH clients has a directory of its own on macOS.
        let probe = &prepared.probe;
        let is_mac = probe.kernel == "Darwin";
        prepared.server = Server::Installed {
            path: cli.to_owned(),
            config_dir: is_mac.then(|| format!("{}/{MACOS_CONFIG_DIR}", probe.home)),
        };
    }
    // This client can replace an older daemon by its own server.
    prepared.had_payload |= cli.is_some();
    Ok(prepared)
}

/// The newest server that some client installed, where the host's `PATH` has
/// none.
async fn newest_installed<E: Executor>(executor: &E) -> Result<Option<String>, InstallError> {
    let line = CommandLine::new("sh").word("-c").value(INSTALLED);
    let output = run_checked(executor, &line, None).await?;
    let listed = String::from_utf8_lossy(&output.stdout);
    let versions = listed.lines().take(256).filter(|name| is_version(name));
    let newest = versions
        .filter_map(|name| Some((semver::Version::parse(name).ok()?, name)))
        .max_by(|(a, _), (b, _)| a.cmp_precedence(b));
    Ok(newest.map(|(_, name)| name.to_owned()))
}

/// Make sure the host has a server to run and say how to run it: this
/// client's, installed when a payload for the host is available, or with
/// [`Running::Keep`] the one its daemon already runs from.
pub async fn prepare<E: Executor>(
    executor: &E,
    version: &str,
    running: Running,
    payload_for: impl FnOnce(&str, &str) -> Result<Option<Payload>, InstallError>,
    on_install: impl FnOnce(&Probe),
) -> Result<Prepared, InstallError> {
    if !is_version(version) {
        return Err(InstallError::InvalidVersion(version.to_owned()));
    }
    let probe_line = CommandLine::new("sh")
        .word("-c")
        .value(PROBE)
        .word("splitty-probe")
        .value(version);
    let output = run_checked(executor, &probe_line, None).await?;
    let budget = executor.budget();
    let probe = parse_probe_budgeted(executor.host(), &output.stdout, &budget)?;
    if !KERNELS.contains(&probe.kernel.as_str()) {
        let allocation =
            diagnostic_storage(&budget, executor.host().len() + probe.kernel.capacity())?;
        return Err(InstallError::UnsupportedKernel {
            host: executor.host().to_owned(),
            kernel: probe.kernel,
            allocation: Some(allocation),
        });
    }
    let server = |version: &str| Server::Installed {
        path: format!("{}/{REMOTE_DIR}/{version}/splitty", probe.home),
        config_dir: (probe.kernel == "Darwin")
            .then(|| format!("{}/{MACOS_CONFIG_DIR}", probe.home)),
    };
    let installed = server(version);
    // The running daemon's own server, where it is another version's.
    let kept = match running {
        Running::Keep | Running::Find => probe.daemon.clone().filter(|running| running != version),
        Running::Install | Running::Ask => None,
    };

    let payload = match running {
        Running::Find => None,
        _ => payload_for(&probe.kernel, &probe.arch)?,
    };
    let Some(payload) = payload else {
        // Without a payload, a server of this version that another client
        // installed (and verified) is still the best choice.
        let (server, kept) = if probe.marker.as_deref().is_some_and(is_sha256) {
            (installed, None)
        } else if let Some(running) = kept {
            (server(&running), Some(running))
        } else {
            // Any other version serves as well, since the handshake checks
            // what it speaks.
            let other = newest_installed(executor).await?;
            (other.map_or(Server::Path, |version| server(&version)), None)
        };
        return Ok(Prepared {
            server,
            probe,
            uploaded: false,
            had_payload: false,
            kept,
        });
    };
    if probe.marker.as_deref() == Some(payload.sha256.as_str()) {
        return Ok(Prepared {
            server: installed,
            probe,
            uploaded: false,
            had_payload: true,
            kept: None,
        });
    }
    if let Some(running) = kept {
        return Ok(Prepared {
            server: server(&running),
            probe,
            uploaded: false,
            had_payload: true,
            kept: Some(running),
        });
    }

    on_install(&probe);
    let install_line = CommandLine::new("sh")
        .word("-c")
        .value(INSTALL)
        .word("splitty-install")
        .value(version)
        .value(&payload.sha256);
    match run_checked(executor, &install_line, Some(payload.bytes)).await {
        Ok(_) => Ok(Prepared {
            server: installed,
            probe,
            uploaded: true,
            had_payload: true,
            kept: None,
        }),
        Err(
            source @ SshError::Failed {
                status: Some(3..=5),
                ..
            },
        ) => {
            let status = match &source {
                SshError::Failed { status, .. } => *status,
                _ => unreachable!(),
            };
            let allocation = Some(diagnostic_storage(
                &budget,
                executor.host().len()
                    + if status == Some(4) {
                        probe.arch.capacity()
                    } else {
                        0
                    },
            )?);
            let host = executor.host().to_owned();
            let error = match status {
                Some(3) => InstallError::Checksum { host, allocation },
                Some(4) => InstallError::DoesNotRun {
                    host,
                    arch: probe.arch,
                    allocation,
                },
                Some(5) => InstallError::NoChecksumTool { host, allocation },
                _ => unreachable!(),
            };
            drop(source);
            Err(error)
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A "host" that is this machine's `sh` with its own `HOME`: the real
    /// scripts and the quoting run against a real POSIX shell.
    struct LocalShell {
        home: PathBuf,
        uploads: AtomicUsize,
        /// Replaces the payload in transit, to simulate corruption.
        corrupt: bool,
        /// A directory put first in `PATH`, for a fake `uname`.
        bin: Option<PathBuf>,
        /// Replaces `PATH` altogether, for a host that lacks a tool.
        path: Option<PathBuf>,
    }

    impl LocalShell {
        fn new(home: PathBuf) -> Self {
            Self {
                home,
                uploads: AtomicUsize::new(0),
                corrupt: false,
                bin: None,
                path: None,
            }
        }
    }

    impl Executor for LocalShell {
        fn host(&self) -> &str {
            "user@vm"
        }

        async fn run(
            &self,
            line: &CommandLine,
            input: Option<Vec<u8>>,
        ) -> io::Result<crate::ssh::CapturedOutput> {
            let input = input.map(|mut bytes| {
                self.uploads.fetch_add(1, Ordering::SeqCst);
                if self.corrupt {
                    bytes.push(0);
                }
                bytes
            });
            let mut command = tokio::process::Command::new("sh");
            command.arg("-c").arg(line.as_str()).env("HOME", &self.home);
            if let Some(bin) = &self.bin {
                let mut path = vec![bin.clone()];
                path.extend(std::env::split_paths(
                    &std::env::var_os("PATH").unwrap_or_default(),
                ));
                command.env("PATH", std::env::join_paths(path).expect("PATH"));
            }
            if let Some(path) = &self.path {
                command.env("PATH", path);
            }
            crate::ssh::run_with_input(command, input).await
        }
    }

    /// An archive with a `splitty` script that runs (`ok`) or fails.
    fn archive(ok: bool) -> Vec<u8> {
        archive_of(if ok {
            "#!/bin/sh\necho splitty 0.0.0-test\n"
        } else {
            "#!/bin/sh\nexit 1\n"
        })
    }

    /// An archive whose `splitty` is `script`.
    fn archive_of(script: &str) -> Vec<u8> {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("server");
        fs::write(&exe, script).expect("write");
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod");
        let integration = dir.path().join("shell-integration");
        fs::create_dir_all(integration.join("bash")).expect("mkdir");
        fs::write(integration.join("bash/splitty.bash"), "# hook\n").expect("write");
        pack(&exe, Some(&integration)).expect("pack")
    }

    fn payload(ok: bool) -> Payload {
        Payload::new(archive(ok), PayloadSource::Itself)
    }

    fn home() -> tempfile::TempDir {
        tempfile::tempdir().expect("home")
    }

    fn version_dir(home: &Path, version: &str) -> PathBuf {
        home.join(REMOTE_DIR).join(version)
    }

    #[test]
    fn malformed_probe_line_floods_and_oversized_identity_fields_are_rejected() {
        assert!(parse_probe("vm", &vec![b'\n'; 1024 * 1024]).is_err());
        for stdout in [
            format!("{}\nx86_64\n/home/me\n", "K".repeat(257)),
            format!("Linux\n{}\n/home/me\n", "a".repeat(257)),
            format!("Linux\nx86_64\n/home/me\n{}\n", "m".repeat(65)),
        ] {
            assert!(parse_probe("vm", stdout.as_bytes()).is_err());
        }
    }

    #[test]
    fn the_scripts_are_single_lines_without_single_quotes() {
        for script in [PROBE, INSTALL] {
            assert!(!script.contains('\n'), "one line");
            assert!(!script.contains('\''), "no single quotes");
            for (i, _) in script.match_indices('\\') {
                assert_eq!(&script[i..i + 2], "\\n", "only \\n escapes: {script}");
            }
        }
    }

    #[test]
    fn the_probe_names_kernel_architecture_home_and_marker() {
        let probe = parse_probe("vm", b"Linux\nx86_64\n/home/user\n").expect("probe");
        assert_eq!(
            probe,
            Probe {
                kernel: "Linux".into(),
                arch: "x86_64".into(),
                home: "/home/user".into(),
                marker: None,
                daemon: None
            }
        );
        let sum = "a".repeat(64);
        let probe =
            parse_probe("vm", format!("Linux\naarch64\n/root\n{sum}\n").as_bytes()).expect("probe");
        assert_eq!(probe.marker.as_deref(), Some(sum.as_str()));
        for (text, marker, daemon) in [
            (
                "Linux\nx86_64\n/root\ndaemon=0.5.0\n".to_string(),
                None,
                "0.5.0",
            ),
            (
                format!("Linux\nx86_64\n/root\n{sum}\ndaemon=0.6.0-rc.1\n"),
                Some(sum.as_str()),
                "0.6.0-rc.1",
            ),
        ] {
            let probe = parse_probe("vm", text.as_bytes()).expect("probe");
            assert_eq!(probe.marker.as_deref(), marker);
            assert_eq!(probe.daemon.as_deref(), Some(daemon));
        }

        for bad in [
            &b"Linux\nx86_64\n"[..],
            b"Linux\nx86_64\nrelative/home\n",
            b"Linux\nx86_64\n/home/a\rb\n",
            b"Linux\nx86_64\n/home/user\nmarker\nextra\n",
            b"Linux\nx86_64\n/home/user\ndaemon=0.5.0\nmarker\n",
            b"Linux\nx86_64\n/home/user\ndaemon=../etc\n",
            b"\nx86_64\n/home/user\n",
        ] {
            assert!(
                matches!(
                    parse_probe("vm", bad),
                    Err(InstallError::InvalidProbe { .. })
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_packed_server_holds_the_binary_and_its_shell_integration() {
        let bytes = archive(true);
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("payload.tar.gz");
        fs::write(&file, &bytes).expect("write");
        let listing = std::process::Command::new("tar")
            .arg("-tzf")
            .arg(&file)
            .output()
            .expect("tar");
        let listing = String::from_utf8_lossy(&listing.stdout);
        assert!(listing.lines().any(|l| l == "splitty"), "{listing}");
        assert!(
            listing.contains("shell-integration/bash/splitty.bash"),
            "{listing}"
        );
        let payload = Payload::new(bytes.clone(), PayloadSource::Itself);
        assert_eq!(payload.sha256, format!("{:x}", Sha256::digest(&bytes)));
        assert!(is_sha256(&payload.sha256));
    }

    #[tokio::test]
    async fn a_host_without_splitty_gets_the_server_installed() {
        for shared in [false, true] {
            let home = home();
            if shared {
                for name in [".local", ".local/share", ".config"] {
                    let path = home.path().join(name);
                    fs::create_dir_all(&path).unwrap();
                    fs::set_permissions(path, fs::Permissions::from_mode(0o775)).unwrap();
                }
            }
            let host = LocalShell::new(home.path().to_path_buf());
            let mut announced = false;
            let prepared = prepare(
                &host,
                "0.1.0",
                Running::Install,
                |_, _| Ok(Some(payload(true))),
                |_| announced = true,
            )
            .await
            .expect("prepare");
            assert!(prepared.uploaded && announced);
            let dir = version_dir(home.path(), "0.1.0");
            assert_eq!(
                prepared.server,
                Server::Installed {
                    path: dir.join("splitty").display().to_string(),
                    config_dir: None,
                }
            );
            assert!(dir.join("shell-integration/bash/splitty.bash").is_file());
            let mode = fs::metadata(home.path().join(REMOTE_DIR))
                .expect("dir")
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0, "owner-only: {mode:o}");
            let leftovers: Vec<_> = fs::read_dir(home.path().join(REMOTE_DIR))
                .expect("dir")
                .filter_map(|e| e.ok().map(|e| e.file_name()))
                .collect();
            assert_eq!(leftovers, ["0.1.0"], "no temporary directories left");
            let run = std::process::Command::new(dir.join("splitty"))
                .output()
                .expect("run");
            assert_eq!(String::from_utf8_lossy(&run.stdout), "splitty 0.0.0-test\n");
            if shared {
                for name in [".local", ".local/share", ".config"] {
                    assert_eq!(
                        fs::metadata(home.path().join(name))
                            .unwrap()
                            .permissions()
                            .mode()
                            & 0o777,
                        0o775
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn an_installed_version_is_reused_without_an_upload() {
        let home = home();
        let host = LocalShell::new(home.path().to_path_buf());
        let bytes = archive(true);
        let first = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |_, _| Ok(Some(Payload::new(bytes.clone(), PayloadSource::Itself))),
            |_| {},
        )
        .await
        .expect("install");
        let second = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |_, _| Ok(Some(Payload::new(bytes, PayloadSource::Itself))),
            |_| panic!("no second install"),
        )
        .await
        .expect("reuse");
        assert!(first.uploaded && !second.uploaded);
        assert_eq!(first.server, second.server);
        assert_eq!(host.uploads.load(Ordering::SeqCst), 1);

        // A client of the same version without a payload uses it too.
        let third = prepare(&host, "0.1.0", Running::Install, |_, _| Ok(None), |_| {})
            .await
            .expect("no payload");
        assert_eq!(third.server, first.server);
    }

    #[tokio::test]
    async fn a_corrupted_upload_installs_nothing() {
        let home = home();
        let mut host = LocalShell::new(home.path().to_path_buf());
        host.corrupt = true;
        let error = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |_, _| Ok(Some(payload(true))),
            |_| {},
        )
        .await
        .expect_err("checksum failure");
        assert!(matches!(error, InstallError::Checksum { .. }), "{error:?}");
        let entries = fs::read_dir(home.path().join(REMOTE_DIR))
            .expect("dir")
            .count();
        assert_eq!(
            entries, 0,
            "nothing moved into place, no temporary directory left"
        );
    }

    #[tokio::test]
    async fn a_server_that_does_not_run_is_not_moved_into_place() {
        let home = home();
        let host = LocalShell::new(home.path().to_path_buf());
        let error = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |_, _| Ok(Some(payload(false))),
            |_| {},
        )
        .await
        .expect_err("does not run");
        assert!(
            matches!(error, InstallError::DoesNotRun { .. }),
            "{error:?}"
        );
        assert!(!version_dir(home.path(), "0.1.0").exists());
    }

    #[tokio::test]
    async fn a_broken_install_of_the_same_version_is_replaced() {
        let home = home();
        let dir = version_dir(home.path(), "0.1.0");
        fs::create_dir_all(&dir).expect("mkdir");
        fs::write(dir.join(".payload-sha256"), "0".repeat(64)).expect("marker");
        let host = LocalShell::new(home.path().to_path_buf());
        let prepared = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |_, _| Ok(Some(payload(true))),
            |_| {},
        )
        .await
        .expect("install");
        assert!(prepared.uploaded);
        assert!(dir.join("splitty").is_file());
    }

    #[tokio::test]
    async fn versions_no_process_runs_are_removed_and_running_ones_kept() {
        let home = home();
        // A copy of `sh` runs under any name; `; :` keeps it from exec'ing
        // `sleep`, so /proc/<pid>/exe stays the copy.
        let shell = which("sh");
        let mut running = None;
        for version in ["0.1.30", "0.2.0-dev.0"] {
            let dir = version_dir(home.path(), version);
            fs::create_dir_all(&dir).expect("mkdir");
            fs::copy(&shell, dir.join("splitty")).expect("copy sh");
            if version == "0.1.30" {
                // The daemon of an older version keeps running from here.
                running = Some(spawn_copied(&dir.join("splitty"), &["-c", "sleep 30; :"]));
            }
        }
        let host = LocalShell::new(home.path().to_path_buf());
        let result = prepare(
            &host,
            "0.2.0-dev.1",
            Running::Install,
            |_, _| Ok(Some(payload(true))),
            |_| {},
        )
        .await;
        let mut running = running.expect("running");
        let _ = running.kill();
        let _ = running.wait();
        result.expect("install");
        assert!(
            version_dir(home.path(), "0.1.30").join("splitty").exists(),
            "in use: kept"
        );
        assert!(
            !version_dir(home.path(), "0.2.0-dev.0").exists(),
            "unused: removed"
        );
        assert!(version_dir(home.path(), "0.2.0-dev.1")
            .join("splitty")
            .exists());
    }

    /// Start a just-copied executable. Another test thread may fork while the
    /// copy is still open for writing; the child then holds that descriptor
    /// for a moment and exec fails with ETXTBSY, so retry briefly.
    fn spawn_copied(path: &Path, args: &[&str]) -> std::process::Child {
        const ETXTBSY: i32 = 26;
        for _ in 0..100 {
            match std::process::Command::new(path).args(args).spawn() {
                Ok(child) => return child,
                Err(e) if e.raw_os_error() == Some(ETXTBSY) => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => panic!("start {}: {e}", path.display()),
            }
        }
        panic!("{} stayed busy", path.display());
    }

    fn which(name: &str) -> PathBuf {
        std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
            .map(|dir| dir.join(name))
            .find(|path| path.is_file())
            .unwrap_or_else(|| panic!("{name} not found"))
    }

    #[tokio::test]
    async fn a_hostile_home_directory_is_only_ever_used_quoted() {
        let base = tempfile::tempdir().expect("base");
        let marker = base.path().join("pwned");
        let hostile = base.path().join(format!(
            "it's $(touch {m}) `touch {m}` \"x\" -n",
            m = marker.display()
        ));
        fs::create_dir_all(&hostile).expect("hostile home");
        let host = LocalShell::new(hostile.clone());
        let prepared = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |_, _| Ok(Some(payload(true))),
            |_| {},
        )
        .await
        .expect("install");
        assert!(!marker.exists(), "nothing from $HOME was executed");
        let line = prepared.server.command().word("--version");
        let output = host.run(&line, None).await.expect("run installed server");
        assert!(output.status.success(), "{:?}", output);
        assert!(!marker.exists(), "nothing from $HOME was executed");
    }

    /// A daemon that runs from an installed server of another version is
    /// used as it is: nothing is uploaded, until an install is asked for.
    #[tokio::test]
    async fn a_running_daemons_own_server_is_kept_instead_of_an_upload() {
        let home = home();
        let old = version_dir(home.path(), "0.0.9");
        fs::create_dir_all(&old).expect("mkdir");
        fs::write(old.join("splitty"), "#!/bin/sh\n").expect("server");
        fs::set_permissions(old.join("splitty"), fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::write(old.join(".payload-sha256"), "a".repeat(64)).expect("marker");
        let bin = tempfile::tempdir().expect("bin");
        let ps = bin.path().join("ps");
        fs::write(
            &ps,
            format!(
                "#!/bin/sh\necho \"{} daemon run --lock-fd 10\"\n",
                old.join("splitty").display()
            ),
        )
        .expect("fake ps");
        fs::set_permissions(&ps, fs::Permissions::from_mode(0o755)).expect("chmod");
        // Nothing of the machine that runs the test, which may have a `splitty`.
        let system = [bin.path().to_str().expect("path"), "/usr/bin", "/bin"];
        let mut host = LocalShell::new(home.path().to_path_buf());
        host.path = Some(system.join(":").into());

        let kept = prepare(
            &host,
            "0.1.0",
            Running::Keep,
            |_, _| Ok(Some(payload(true))),
            |_| panic!("nothing to install"),
        )
        .await
        .expect("kept");
        assert_eq!(kept.kept.as_deref(), Some("0.0.9"));
        assert!(!kept.uploaded && kept.had_payload);
        assert_eq!(
            kept.server.display(),
            old.join("splitty").to_str().expect("path")
        );
        // On the own machine that is the same, and this client's own program
        // stands in for an install, also where the only server that is
        // installed is the older one.
        let app = tempfile::tempdir().expect("app");
        let program = app.path().join("splitty");
        fs::copy(old.join("splitty"), &program).expect("this client's program");
        let cli = Some(program.as_path());
        let none = |_: &str, _: &str| -> Result<Option<Payload>, InstallError> {
            panic!("nothing is installed for an offer")
        };
        let own = prepare_own(&host, "0.1.0", Running::Keep, cli, none, |_| {}).await;
        assert_eq!(own.expect("own daemon").server, kept.server);
        let own = prepare_own(&host, "0.1.0", Running::Ask, cli, none, |_| {}).await;
        let own = own.expect("own program");
        assert_eq!(own.server.display(), program.to_str().expect("path"));
        assert!(own.had_payload && !own.uploaded && own.kept.is_none());
        assert_eq!(host.uploads.load(Ordering::SeqCst), 0);

        // An update without a payload does not fall back to that program. A
        // server on PATH takes precedence over older installed versions.
        fs::copy(&program, bin.path().join("splitty")).expect("host CLI");
        let update = prepare_own(
            &host,
            "0.1.0",
            Running::Install,
            cli,
            |_, _| Ok(None),
            |_| {},
        );
        assert_eq!(update.await.expect("no payload").server, Server::Path);

        // An explicit install puts this client's version on the host.
        let bytes = archive(true);
        let installed = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |_, _| Ok(Some(Payload::new(bytes.clone(), PayloadSource::Itself))),
            |_| {},
        )
        .await
        .expect("installed");
        assert!(installed.uploaded && installed.kept.is_none());
        // A confirmed update of the own daemon uses the same place.
        let same = |_: &str, _: &str| Ok(Some(Payload::new(bytes.clone(), PayloadSource::Itself)));
        let own = prepare_own(&host, "0.1.0", Running::Install, cli, same, |_| {}).await;
        assert_eq!(own.expect("own update").server, installed.server);
        assert!(version_dir(home.path(), "0.1.0").join("splitty").exists());

        // Once this version is installed, it is the one that is used.
        let own = prepare(
            &host,
            "0.1.0",
            Running::Keep,
            |_, _| Ok(Some(Payload::new(bytes, PayloadSource::Itself))),
            |_| panic!("already installed"),
        )
        .await
        .expect("own");
        assert_eq!(own.kept, None);
        assert_eq!(own.server, installed.server);
    }

    /// A directory with a fake `uname` for a host of `kernel` and `machine`.
    fn fake_uname(kernel: &str, machine: &str) -> tempfile::TempDir {
        let bin = tempfile::tempdir().expect("bin");
        let uname = bin.path().join("uname");
        fs::write(
            &uname,
            format!("#!/bin/sh\ncase \"$1\" in -s) echo {kernel};; -m) echo {machine};; esac\n"),
        )
        .expect("fake uname");
        fs::set_permissions(&uname, fs::Permissions::from_mode(0o755)).expect("chmod");
        bin
    }

    /// A Mac gets the macOS server, which then runs with a configuration
    /// directory of its own, quoted however odd the home directory is.
    #[tokio::test]
    async fn a_mac_gets_its_server_with_a_configuration_directory_of_its_own() {
        let base = tempfile::tempdir().expect("base");
        let marker = base.path().join("pwned");
        let home = base
            .path()
            .join(format!("it's $(touch {m}) me", m = marker.display()));
        fs::create_dir_all(&home).expect("home");
        let bin = fake_uname("Darwin", "arm64");
        let mut host = LocalShell::new(home.clone());
        host.bin = Some(bin.path().to_path_buf());

        let bytes = archive_of("#!/bin/sh\nprintf \"%s\\n\" \"$SPLITTY_CONFIG_DIR\"\n");
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        let linux = archive(false);
        let built_in: &[(&str, &str, &[u8], &str)] = &[
            ("Linux", "aarch64", linux.as_slice(), "0".repeat(64).leak()),
            ("Darwin", "aarch64", bytes.as_slice(), sha256.as_str()),
        ];
        let prepared = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |kernel, arch| choose_payload(kernel, arch, None, built_in, |_| Ok(None)),
            |_| {},
        )
        .await
        .expect("install");
        let config_dir = home.join(".config/splitty").display().to_string();
        assert_eq!(
            prepared.server,
            Server::Installed {
                path: version_dir(&home, "0.1.0")
                    .join("splitty")
                    .display()
                    .to_string(),
                config_dir: Some(config_dir.clone()),
            }
        );
        let output = host
            .run(&prepared.server.command().word("--version"), None)
            .await
            .expect("run the installed server");
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!("{config_dir}\n")
        );
        assert!(!marker.exists(), "nothing from $HOME was executed");
    }

    #[tokio::test]
    async fn the_own_mac_is_asked_for_the_daemon_of_ssh_clients() {
        let home = home();
        let mut host = LocalShell::new(home.path().to_path_buf());
        let bin = fake_uname("Darwin", "arm64");
        host.bin = Some(bin.path().to_path_buf());
        let cli = Some(Path::new("/opt/splitty/splitty"));
        let none = |_: &str, _: &str| -> Result<Option<Payload>, InstallError> {
            panic!("nothing is installed for an offer")
        };
        let own = prepare_own(&host, "0.1.0", Running::Keep, cli, none, |_| {}).await;
        let config_dir = home.path().join(MACOS_CONFIG_DIR);
        assert_eq!(
            own.expect("own daemon").server,
            Server::Installed {
                path: "/opt/splitty/splitty".into(),
                config_dir: config_dir.to_str().map(str::to_owned),
            }
        );
    }

    #[tokio::test]
    async fn a_linux_host_gets_no_configuration_directory() {
        let home = home();
        let host = LocalShell::new(home.path().to_path_buf());
        let prepared = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |_, _| Ok(Some(payload(true))),
            |_| {},
        )
        .await
        .expect("install");
        assert!(
            matches!(
                prepared.server,
                Server::Installed {
                    config_dir: None,
                    ..
                }
            ),
            "{:?}",
            prepared.server
        );
        assert!(!prepared
            .server
            .command()
            .as_str()
            .contains(CONFIG_DIR_VARIABLE));
    }

    /// A `PATH` with the tools the scripts need and, when given, `extra`;
    /// without `sha256sum`.
    fn tools_without_sha256sum(extra: &[(&str, &str)]) -> tempfile::TempDir {
        let bin = tempfile::tempdir().expect("bin");
        for tool in [
            "sh", "uname", "mkdir", "mktemp", "cat", "tar", "gzip", "rm", "mv", "chmod", "ls",
        ] {
            std::os::unix::fs::symlink(which(tool), bin.path().join(tool)).expect("link tool");
        }
        for (name, script) in extra {
            let path = bin.path().join(name);
            fs::write(&path, script).expect("write tool");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        bin
    }

    #[tokio::test]
    async fn shasum_verifies_the_upload_where_sha256sum_is_missing() {
        let home = home();
        let used = home.path().join("shasum-used");
        // `shasum -a 256` as macOS has it, by way of this machine's sha256sum.
        let shasum = format!(
            "#!/bin/sh\n[ \"$1 $2\" = \"-a 256\" ] || exit 9\nshift 2\n: > {used}\nexec {sum} \"$@\"\n",
            used = used.display(),
            sum = which("sha256sum").display()
        );
        let bin = tools_without_sha256sum(&[("shasum", &shasum)]);
        let mut host = LocalShell::new(home.path().to_path_buf());
        host.path = Some(bin.path().to_path_buf());
        let prepared = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |_, _| Ok(Some(payload(true))),
            |_| {},
        )
        .await
        .expect("install");
        assert!(prepared.uploaded);
        assert!(used.exists(), "verified with shasum");
        assert!(version_dir(home.path(), "0.1.0").join("splitty").is_file());
    }

    #[tokio::test]
    async fn a_host_without_a_checksum_tool_gets_nothing_installed() {
        let home = home();
        let bin = tools_without_sha256sum(&[]);
        let mut host = LocalShell::new(home.path().to_path_buf());
        host.path = Some(bin.path().to_path_buf());
        let error = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |_, _| Ok(Some(payload(true))),
            |_| {},
        )
        .await
        .expect_err("no tool");
        assert!(
            matches!(error, InstallError::NoChecksumTool { .. }),
            "{error:?}"
        );
        assert!(!version_dir(home.path(), "0.1.0").exists());
    }

    /// A host whose `uname -s` is neither Linux nor Darwin.
    struct OtherKernel;

    struct InstallationFailure {
        budget: ConnectionBudget,
        status: i32,
    }
    impl Executor for InstallationFailure {
        fn host(&self) -> &str {
            "vm"
        }
        fn budget(&self) -> ConnectionBudget {
            self.budget.clone()
        }
        async fn run(
            &self,
            line: &CommandLine,
            _: Option<Vec<u8>>,
        ) -> io::Result<crate::ssh::CapturedOutput> {
            use std::os::unix::process::ExitStatusExt;
            self.budget
                .charge(256, false, || {
                    let probe = line.as_str().contains("splitty-probe");
                    std::process::Output {
                        status: std::process::ExitStatus::from_raw(if probe {
                            0
                        } else {
                            self.status << 8
                        }),
                        stdout: if probe {
                            b"Linux\nx86_64\n/fixture\n".to_vec()
                        } else {
                            Vec::new()
                        },
                        stderr: if probe {
                            Vec::new()
                        } else {
                            b"installation refused".to_vec()
                        },
                    }
                })
                .map_err(io::Error::other)
        }
    }

    #[tokio::test]
    async fn installation_status_errors_keep_owner_reservations_after_capture_drops() {
        for status in [3, 4, 5] {
            let budget = ConnectionBudget::default();
            let error = prepare(
                &InstallationFailure {
                    budget: budget.clone(),
                    status,
                },
                "0.1.0",
                Running::Install,
                |_, _| Ok(Some(payload(true))),
                |_| {},
            )
            .await
            .unwrap_err();
            assert!(matches!(
                (&error, status),
                (
                    InstallError::Checksum {
                        allocation: Some(_),
                        ..
                    },
                    3
                ) | (
                    InstallError::DoesNotRun {
                        allocation: Some(_),
                        ..
                    },
                    4
                ) | (
                    InstallError::NoChecksumTool {
                        allocation: Some(_),
                        ..
                    },
                    5
                )
            ));
            assert!(budget.used() > 0);
            drop(error);
            assert_eq!(budget.used(), 0);
        }
    }

    #[test]
    fn probe_errors_keep_their_owner_budget_and_refuse_exhaustion() {
        let budget = ConnectionBudget::default();
        let error = parse_probe_budgeted("vm", b"invalid", &budget).unwrap_err();
        assert!(matches!(
            &error,
            InstallError::InvalidProbe {
                allocation: Some(_),
                ..
            }
        ));
        assert!(budget.used() > 0);
        drop(error);
        assert_eq!(budget.used(), 0);
        let held = budget
            .reserve(
                splitty_transport::wire::CONNECTION_BYTES
                    - splitty_transport::wire::CONNECTION_CONTROL_BYTES,
                false,
            )
            .unwrap();
        assert!(
            matches!(parse_probe_budgeted("vm", b"invalid", &budget), Err(InstallError::Ssh(SshError::Spawn(error))) if error.kind() == io::ErrorKind::WouldBlock)
        );
        drop(held);
        assert_eq!(budget.used(), 0);
    }

    impl Executor for OtherKernel {
        fn host(&self) -> &str {
            "mac"
        }

        async fn run(
            &self,
            line: &CommandLine,
            input: Option<Vec<u8>>,
        ) -> io::Result<crate::ssh::CapturedOutput> {
            assert!(input.is_none(), "nothing may be uploaded");
            assert!(line.as_str().contains("splitty-probe"));
            let mut command = tokio::process::Command::new("printf");
            command.arg("FreeBSD\\namd64\\n/home/user\\n");
            crate::ssh::run_with_input(command, None).await
        }
    }

    #[tokio::test]
    async fn another_kernel_is_reported_before_anything_is_uploaded() {
        let error = prepare(
            &OtherKernel,
            "0.1.0",
            Running::Install,
            |_, _| Ok(Some(payload(true))),
            |_| {},
        )
        .await
        .expect_err("unsupported");
        assert!(
            matches!(error, InstallError::UnsupportedKernel { .. }),
            "{error:?}"
        );
        assert!(error.to_string().contains("FreeBSD"), "{error}");
        assert!(error.to_string().contains("Linux and macOS"), "{error}");
    }

    #[tokio::test]
    async fn without_a_payload_the_hosts_path_is_used() {
        let home = home();
        let host = LocalShell::new(home.path().to_path_buf());
        let prepared = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |_, _| Ok(None),
            |_| panic!("nothing to install"),
        )
        .await
        .expect("prepare");
        assert_eq!(prepared.server, Server::Path);
        assert!(!prepared.had_payload);
    }

    /// remote-hosts, Payload Sources (Another version is installed).
    #[tokio::test]
    async fn without_a_payload_and_a_server_in_the_path_the_newest_installed_one_runs() {
        let home = home();
        let mut host = LocalShell::new(home.path().to_path_buf());
        let base = home.path().join(REMOTE_DIR);
        let install = |version: &str, marked: bool| {
            let directory = base.join(version);
            fs::create_dir_all(&directory).expect("version directory");
            fs::write(directory.join("splitty"), "#!/bin/sh\n").expect("server");
            let mode = fs::Permissions::from_mode(0o755);
            fs::set_permissions(directory.join("splitty"), mode).expect("mode");
            if marked {
                let marker = directory.join(".payload-sha256");
                fs::write(marker, "a".repeat(64)).expect("marker");
            }
        };
        for version in ["0.9.0", "0.10.0", "0.10.0-rc.1"] {
            install(version, true);
        }
        // Not verified by a client, or no version at all.
        install("0.11.0", false);
        install("latest", true);
        let tools = tools_without_sha256sum(&[]);
        host.path = Some(tools.path().to_owned());
        let prepared = prepare(
            &host,
            "0.1.0",
            Running::Keep,
            |_, _| Ok(None),
            |_| panic!("nothing to install"),
        )
        .await
        .expect("prepare");
        let path = format!("{}/{REMOTE_DIR}/0.10.0/splitty", home.path().display());
        let config_dir = None;
        assert_eq!(prepared.server, Server::Installed { path, config_dir });

        // One in the PATH is the host's own choice.
        let tools = tools_without_sha256sum(&[("splitty", "#!/bin/sh\n")]);
        host.path = Some(tools.path().to_owned());
        assert_eq!(newest_installed(&host).await.expect("listing"), None);
    }

    #[test]
    fn uname_aliases_name_the_payload_architectures() {
        assert_eq!(normalize_arch("x86_64"), "x86_64");
        assert_eq!(normalize_arch("amd64"), "x86_64");
        assert_eq!(normalize_arch("aarch64"), "aarch64");
        assert_eq!(normalize_arch("arm64"), "aarch64");
        assert_eq!(normalize_arch("riscv64"), "riscv64");
    }

    #[test]
    fn the_payload_sources_come_in_order() {
        let built_in: &[(&str, &str, &[u8], &str)] =
            &[("Linux", "aarch64", b"built-in", "b".repeat(64).leak())];
        let file = tempfile::NamedTempFile::new().expect("file");
        fs::write(file.path(), b"from the environment").expect("write");

        let environment =
            choose_payload("Linux", "arm64", Some(file.path().into()), built_in, |_| {
                panic!("the environment comes first")
            })
            .expect("payload")
            .expect("some");
        assert_eq!(
            environment.source,
            PayloadSource::Environment(file.path().to_path_buf())
        );
        assert_eq!(environment.bytes, b"from the environment");

        let built = choose_payload("Linux", "arm64", None, built_in, |_| {
            panic!("built-in comes second")
        })
        .expect("payload")
        .expect("some");
        assert_eq!(
            (built.source, built.bytes.as_slice()),
            (PayloadSource::BuiltIn, &b"built-in"[..])
        );
        assert_eq!(built.sha256, "b".repeat(64), "the build-time checksum");

        let mut asked = None;
        let none = choose_payload("Linux", "x86_64", None, built_in, |arch| {
            asked = Some(arch.to_owned());
            Ok(None)
        })
        .expect("no payload");
        assert!(none.is_none());
        assert_eq!(asked.as_deref(), Some("x86_64"), "then the client itself");
    }

    #[test]
    fn a_linux_server_is_not_offered_to_a_mac() {
        let built_in: &[(&str, &str, &[u8], &str)] = &[
            ("Linux", "aarch64", b"linux", "l".repeat(64).leak()),
            ("Darwin", "aarch64", b"darwin", "d".repeat(64).leak()),
        ];
        let mac = choose_payload("Darwin", "arm64", None, built_in, |_| {
            panic!("a Linux client is no server for a Mac")
        })
        .expect("payload")
        .expect("some");
        assert_eq!(mac.bytes, b"darwin");
        let none = choose_payload("Darwin", "x86_64", None, built_in, |_| {
            panic!("a Linux client is no server for a Mac")
        })
        .expect("no payload");
        assert!(none.is_none());
    }

    #[tokio::test]
    async fn an_aarch64_host_gets_the_aarch64_payload() {
        let home = home();
        let bin = fake_uname("Linux", "arm64");
        let mut host = LocalShell::new(home.path().to_path_buf());
        host.bin = Some(bin.path().to_path_buf());

        let bytes = archive(true);
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        let built_in: &[(&str, &str, &[u8], &str)] =
            &[("Linux", "aarch64", bytes.as_slice(), sha256.as_str())];
        let prepared = prepare(
            &host,
            "0.1.0",
            Running::Install,
            |kernel, arch| choose_payload(kernel, arch, None, built_in, |_| Ok(None)),
            |_| {},
        )
        .await
        .expect("install");
        assert!(prepared.uploaded);
        assert_eq!(prepared.probe.arch, "arm64");
        assert!(version_dir(home.path(), "0.1.0").join("splitty").is_file());
    }
}

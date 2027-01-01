//! Platform-specific process info lookups (name, cwd, cmdline, RSS).
//!
//! The macOS identity queries use libproc independently of the title
//! lookups, which can read command lines with `ps`.

#[cfg(target_os = "macos")]
mod darwin;
#[cfg(target_os = "macos")]
pub use darwin::{
    darwin_children, darwin_cwd, darwin_path, darwin_process, darwin_usage, DarwinProcess,
};

/// Information about a running process.
#[derive(Clone, Debug, Default)]
pub struct ProcessInfo {
    pub name: String,
    pub cmdline: String,
    pub cwd: String,
}

/// How many processes lie at most between a program and the shell it came from.
const ANCESTRY: usize = 32;

/// Where the shell stands that the program `front` was started from: the
/// innermost one at or above it in the terminal whose first process is `root`.
/// Without any shell it is the folder of `root`, which may be one of a name
/// that is not known. Nothing is known while `front` itself is gone or the
/// folder of that shell cannot be read, as when another user runs it.
pub fn shell_folder(front: u32, root: u32) -> Option<super::ShellFolder> {
    let mut pid = front;
    let (mut name, mut parent) = name_and_parent(pid)?;
    for _ in 0..ANCESTRY {
        if super::shell_name(&name).is_some() {
            let path = folder_of(pid)?;
            return Some(super::ShellFolder { path, known: true });
        }
        if pid == root || parent <= 1 {
            break;
        }
        pid = parent;
        let Some(next) = name_and_parent(pid) else {
            break;
        };
        (name, parent) = next;
    }
    Some(super::ShellFolder {
        path: folder_of(root)?,
        known: super::shell_name(&name_and_parent(root)?.0).is_some(),
    })
}

#[cfg(target_os = "linux")]
fn name_and_parent(pid: u32) -> Option<(String, u32)> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    // A name can hold parentheses itself.
    let (head, rest) = stat.rsplit_once(')')?;
    let (_, name) = head.split_once('(')?;
    let parent = rest.split_whitespace().nth(1)?.parse().ok()?;
    Some((name.to_owned(), parent))
}

#[cfg(target_os = "linux")]
fn folder_of(pid: u32) -> Option<String> {
    folder(format!("/proc/{pid}/cwd").as_ref())
}

#[cfg(target_os = "macos")]
fn name_and_parent(pid: u32) -> Option<(String, u32)> {
    darwin_process(pid).map(|process| (process.comm, process.parent))
}

#[cfg(target_os = "macos")]
fn folder_of(pid: u32) -> Option<String> {
    darwin_cwd(pid)?.into_os_string().into_string().ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn name_and_parent(_pid: u32) -> Option<(String, u32)> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn folder_of(_pid: u32) -> Option<String> {
    None
}

/// Checks whether a cmdline plausibly belongs to the process identified by comm.
///
/// Compares against the basename of argv\[0\] (not the full cmdline string) to
/// avoid false positives from directory names. Also handles comm modified via
/// prctl(PR_SET_NAME) (e.g. Node.js threads set comm to "node-MainThread")
/// by checking the prefix before the hyphen.
pub fn cmdline_matches_comm(cmdline: &str, comm: &str) -> bool {
    let argv0 = match cmdline.find(' ') {
        Some(i) => &cmdline[..i],
        None => cmdline,
    };
    let base = match argv0.rfind(['/', '\\']) {
        Some(i) => &argv0[i + 1..],
        None => argv0,
    };

    // Direct match: basename of argv[0] contains comm or vice versa.
    if base == comm || base.contains(comm) || comm.contains(base) {
        return true;
    }

    // Thread-name suffix: comm="node-MainThread" -> check "node" against base.
    if let Some(i) = comm.find('-') {
        let prefix = &comm[..i];
        if base == prefix || base.contains(prefix) {
            return true;
        }
    }

    false
}

/// Read process info (name, cwd, cmdline) for the given PID.
///
/// Platform-specific: uses `ps`/`lsof` on macOS and `/proc` on Linux.
#[cfg(target_os = "macos")]
pub fn process_info(pid: u32) -> Option<ProcessInfo> {
    use std::process::Command;

    let pid_str = pid.to_string();

    let out = Command::new("ps")
        .args(["-o", "comm=", "-p", &pid_str])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if name.is_empty() {
        return None;
    }

    let cmdline = match Command::new("ps")
        .args(["-o", "args=", "-p", &pid_str])
        .output()
    {
        Ok(cmd_out) if cmd_out.status.success() => {
            let raw = String::from_utf8_lossy(&cmd_out.stdout).trim().to_string();
            if cmdline_matches_comm(&raw, &name) {
                raw
            } else {
                name.clone()
            }
        }
        _ => name.clone(),
    };

    let cwd = match Command::new("lsof")
        .args(["-a", "-p", &pid_str, "-d", "cwd", "-Fn"])
        .output()
    {
        Ok(lsof_out) if lsof_out.status.success() => {
            let text = String::from_utf8_lossy(&lsof_out.stdout);
            text.lines()
                .find(|line| line.starts_with('n'))
                .map(|line| line[1..].to_string())
                .unwrap_or_default()
        }
        _ => String::new(),
    };

    Some(ProcessInfo { name, cmdline, cwd })
}

#[cfg(target_os = "linux")]
pub fn process_info(pid: u32) -> Option<ProcessInfo> {
    use std::fs;

    let comm_data = fs::read_to_string(format!("/proc/{}/comm", pid)).ok()?;
    let name = comm_data.trim().to_string();

    let cmdline = match fs::read(format!("/proc/{}/cmdline", pid)) {
        Ok(data) if !data.is_empty() => {
            let raw = String::from_utf8_lossy(&data)
                .replace('\0', " ")
                .trim_end()
                .to_string();
            if cmdline_matches_comm(&raw, &name) {
                raw
            } else {
                name.clone()
            }
        }
        _ => name.clone(),
    };

    let cwd = folder_of(pid).unwrap_or_default();

    Some(ProcessInfo { name, cmdline, cwd })
}

/// The folder behind a link of `/proc`, which marks one that was deleted. A
/// folder that is there can have a name that ends like the mark, also beside the
/// one that was deleted. The link still leads to that one, which nothing names
/// any more. Not every file system counts names, so the path counts as well.
#[cfg(target_os = "linux")]
fn folder(link: &std::path::Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let target = std::fs::read_link(link).ok()?;
    let path = target.to_str()?;
    let unnamed = || std::fs::metadata(link).is_ok_and(|folder| folder.nlink() == 0);
    let gone = path.strip_suffix(" (deleted)");
    let gone = gone.filter(|_| unnamed() || !target.exists());
    Some(gone.unwrap_or(path).to_owned())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn process_info(_pid: u32) -> Option<ProcessInfo> {
    None
}

/// Read the resident set size (in bytes) of a process.
#[cfg(target_os = "linux")]
pub fn read_rss(pid: u32) -> i64 {
    let data = match std::fs::read_to_string(format!("/proc/{}/statm", pid)) {
        Ok(d) => d,
        Err(_) => return 0,
    };
    let fields: Vec<&str> = data.split_whitespace().collect();
    if fields.len() < 2 {
        return 0;
    }
    match fields[1].parse::<i64>() {
        Ok(pages) => pages * 4096,
        Err(_) => 0,
    }
}

#[cfg(not(target_os = "linux"))]
pub fn read_rss(_pid: u32) -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// mux-protocol, Folder Of A Terminal (The worktree is deleted).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_deleted_folder_keeps_its_path_and_no_mark() {
        let home = tempfile::tempdir().expect("fixture");
        std::fs::create_dir(home.path().join("tree (deleted)")).expect("folder");
        for name in ["fix", "odd (deleted)", "tree"] {
            let path = home.path().join(name);
            std::fs::create_dir(&path).expect("folder");
            let mut program = std::process::Command::new("sleep")
                .arg("30")
                .current_dir(&path)
                .spawn()
                .expect("program");
            let seen = || process_info(program.id()).expect("process").cwd;
            let path = path.to_str().expect("path");
            assert_eq!(seen(), path, "while it is there");
            std::fs::remove_dir(path).expect("remove");
            assert_eq!(seen(), path, "after that");
            program.kill().expect("kill");
            program.wait().expect("wait");
        }
    }

    /// workspace-model, Split Session Inheritance: of the shells in
    /// `outer` and `inner`, the program in `tree` was started from the latter.
    #[cfg(unix)]
    #[test]
    fn the_innermost_shell_above_a_program_names_the_folder() {
        use std::io::BufRead;
        let home = tempfile::tempdir().expect("fixture");
        let home = home.path().canonicalize().expect("path");
        for name in ["outer", "inner", "tree"] {
            std::fs::create_dir(home.join(name)).expect("folder");
        }
        let shell = |path: &str, known| {
            let path = home.join(path).to_str().expect("path").to_owned();
            Some(super::super::ShellFolder { path, known })
        };
        let inner = "cd ../inner; (cd ../tree; exec sleep 30) & echo $!; wait; \
                     cd \"$(printf \"../\\\\377\")\" && echo $$; read line";
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::ffi::OsStrExt;
            let odd = std::ffi::OsStr::from_bytes(b"\xff");
            std::fs::create_dir(home.join(odd)).expect("folder");
        }
        let outer = format!("sh -c '{inner}'; true");
        let mut root = std::process::Command::new("sh")
            .args(["-c", &outer])
            .current_dir(home.join("outer"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("program");
        let mut lines = std::io::BufReader::new(root.stdout.take().expect("output")).lines();
        let mut process = || -> u32 {
            let line = lines.next().expect("line").expect("output");
            line.parse().expect("process ID")
        };
        let program = process();
        // It is a shell itself until it has become the program.
        let named = || name_and_parent(program).is_some_and(|(name, _)| name == "sleep");
        for _ in 0..500 {
            if named() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(named());
        assert_eq!(shell_folder(program, root.id()), shell("inner", true));
        assert_eq!(shell_folder(root.id(), root.id()), shell("outer", true));
        nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(program.try_into().expect("process ID")),
            nix::sys::signal::Signal::SIGKILL,
        )
        .expect("kill");
        // The outer shell does not stand in for one whose folder has no text.
        #[cfg(target_os = "linux")]
        assert_eq!(shell_folder(process(), root.id()), None);
        // The end of its input ends the inner shell, and that the outer one.
        root.wait().expect("wait");
        assert_eq!(shell_folder(program, root.id()), None, "both are gone");

        let mut alone = std::process::Command::new("sleep")
            .arg("30")
            .current_dir(home.join("tree"))
            .spawn()
            .expect("program");
        assert_eq!(shell_folder(alone.id(), alone.id()), shell("tree", false));
        alone.kill().expect("kill");
        alone.wait().expect("wait");
    }

    #[test]
    fn test_cmdline_matches_comm_direct() {
        assert!(cmdline_matches_comm("vim", "vim"));
    }

    #[test]
    fn test_cmdline_matches_comm_path() {
        assert!(cmdline_matches_comm("/usr/bin/vim", "vim"));
    }

    #[test]
    fn test_cmdline_matches_comm_thread_name() {
        assert!(cmdline_matches_comm("node", "node-MainThread"));
    }

    #[test]
    fn test_cmdline_matches_comm_no_match() {
        assert!(!cmdline_matches_comm("vim", "emacs"));
    }
}

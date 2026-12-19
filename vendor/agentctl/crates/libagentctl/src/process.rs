//! Read-only OS process evidence for matching a native session to a terminal.
//!
//! Call [`inspect`] with a PID supplied by a trusted native adapter. This does
//! not discover agent identity or infer it from a directory/command name. The
//! snapshot is momentary: compare both PID and start ticks when retaining a
//! match. Linux is supported; other platforms return `ErrorKind::Unsupported`.
use serde::Serialize;
use std::io;

/// Kernel identity of a controlling terminal, independent of stdio redirection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Terminal {
    /// Linux device major number.
    pub major: u32,
    /// Linux device minor number.
    pub minor: u32,
    /// Device path, only if a stdio descriptor names this exact terminal.
    pub path: Option<String>,
}

/// One observed process. Command names are display information, not identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Process {
    /// Process ID in the current PID namespace.
    pub pid: u32,
    /// Parent process ID at observation time.
    pub parent_pid: u32,
    /// Process group, useful for foreground-job matching.
    pub process_group: u32,
    /// OS session ID (unrelated to an agent conversation ID).
    pub os_session: u32,
    /// Start time in clock ticks since boot, to disambiguate reused PIDs.
    pub start_ticks: u64,
    /// Kernel command name; deliberately excludes command-line arguments.
    pub command: String,
    /// Controlling terminal, or None for a process without one.
    pub terminal: Option<Terminal>,
}

/// A rechecked ancestry chain, starting with the requested process.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct ProcessSnapshot {
    /// Agent process followed by successive parents (at most 64 processes).
    pub chain: Vec<Process>,
    /// False when access restrictions or the depth limit stopped traversal.
    pub complete: bool,
}

/// Inspect a process without reading terminal contents, taking locks or signaling.
///
/// A disappeared process or an inconsistent/reparented chain returns None.
/// Permission errors on the requested process are returned; inaccessible
/// ancestors produce a partial snapshot. Host applications own pane identities
/// and can compare their known shell PID/start ticks against `chain`.
pub async fn inspect(pid: u32) -> io::Result<Option<ProcessSnapshot>> {
    #[cfg(target_os = "linux")]
    return tokio::task::spawn_blocking(move || linux::inspect(pid))
        .await
        .map_err(io::Error::other)?;
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Process inspection requires Linux",
        ))
    }
}

/// Cumulative CPU time and current memory of one process, for resource views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ProcessUsage {
    /// Process ID in the current PID namespace.
    pub pid: u32,
    /// Parent process ID at observation time.
    pub parent_pid: u32,
    /// Start time in clock ticks since boot; compare with `pid` across samples.
    pub start_ticks: u64,
    /// Kernel command name, without arguments.
    pub command: String,
    /// User + system CPU time of this process itself, in microseconds.
    pub cpu_micros: u64,
    /// CPU time of children this process has reaped, in microseconds. A child
    /// that exits moves its whole lifetime here at once.
    pub reaped_cpu_micros: u64,
    /// Resident memory in bytes (shared pages count in every process).
    pub rss_bytes: u64,
    /// Thread count.
    pub threads: u32,
}

impl ProcessUsage {
    /// Construct a process observation, e.g. for tests or custom samplers.
    pub fn new(
        pid: u32,
        parent_pid: u32,
        start_ticks: u64,
        command: impl Into<String>,
        cpu_micros: u64,
        rss_bytes: u64,
        threads: u32,
    ) -> Self {
        Self {
            pid,
            parent_pid,
            start_ticks,
            command: command.into(),
            cpu_micros,
            reaped_cpu_micros: 0,
            rss_bytes,
            threads,
        }
    }
    /// Set CPU time of reaped children.
    pub fn with_reaped_cpu(mut self, micros: u64) -> Self {
        self.reaped_cpu_micros = micros;
        self
    }
}

/// A root process and its live descendants observed in one `/proc` pass.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct ProcessTree {
    /// Requested root PID.
    pub root: u32,
    /// Root first, then descendants (at most 512 processes per tree).
    pub processes: Vec<ProcessUsage>,
}
impl ProcessTree {
    /// Construct a tree; `processes` starts with the root process.
    pub fn new(root: u32, processes: Vec<ProcessUsage>) -> Self {
        Self { root, processes }
    }
    /// Cumulative CPU time of the tree, including children it reaped, in
    /// microseconds. Continuous while children exit inside the tree; drops
    /// when a process leaves it (for example, reparented to init).
    pub fn cpu_micros(&self) -> u64 {
        self.processes
            .iter()
            .map(|p| p.cpu_micros + p.reaped_cpu_micros)
            .sum()
    }
    /// Sum of resident memory over the observed tree, in bytes.
    pub fn rss_bytes(&self) -> u64 {
        self.processes.iter().map(|p| p.rss_bytes).sum()
    }
}

/// Sample CPU time and memory for each root PID and all of its descendants.
///
/// One read-only pass over `/proc` serves every root. Roots that no longer
/// exist are omitted. A descendant that is itself a requested root starts its
/// own tree instead of being counted twice, so trees never overlap. A process reaped outside the tree takes its CPU time
/// with it, so consumers computing rates should clamp negative deltas.
/// Only PIDs supplied by native adapters should be passed; this never infers
/// agent identity from command names. Linux only, like [`inspect`].
pub async fn sample_trees(roots: Vec<u32>) -> io::Result<Vec<ProcessTree>> {
    #[cfg(target_os = "linux")]
    return tokio::task::spawn_blocking(move || linux::sample_trees(&roots))
        .await
        .map_err(io::Error::other)?;
    #[cfg(not(target_os = "linux"))]
    {
        let _ = roots;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Process sampling requires Linux",
        ))
    }
}

/// Total physical memory in bytes, when the platform reports it (Linux).
pub fn memory_total() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
        let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kib.saturating_mul(1024))
    }
    #[cfg(not(target_os = "linux"))]
    None
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{FileTypeExt, MetadataExt},
    };

    fn device(raw: u64) -> (u32, u32) {
        (
            ((raw >> 8) & 0xfff) as u32,
            ((raw & 0xff) | ((raw >> 12) & 0xfff00)) as u32,
        )
    }

    fn parse(stat: &str) -> Option<Process> {
        let (pid, rest) = stat.split_once(" (")?;
        // comm may contain spaces, newlines and closing parentheses.
        let (command, tail) = rest.rsplit_once(") ")?;
        let fields: Vec<_> = tail.split_whitespace().collect();
        if fields.len() < 20 {
            return None;
        }
        let raw = fields[4].parse::<i32>().ok()? as u32;
        let (major, minor) = device(u64::from(raw));
        Some(Process {
            pid: pid.parse().ok()?,
            parent_pid: fields[1].parse().ok()?,
            process_group: fields[2].parse().ok()?,
            os_session: fields[3].parse().ok()?,
            start_ticks: fields[19].parse().ok()?,
            command: command.into(),
            terminal: (raw != 0).then_some(Terminal {
                major,
                minor,
                path: None,
            }),
        })
    }

    fn read(pid: u32) -> io::Result<Process> {
        let text = fs::read_to_string(format!("/proc/{pid}/stat"))?;
        let process = parse(&text)
            .filter(|p| p.pid == pid)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid process stat"))?;
        Ok(process)
    }

    pub(super) fn inspect(pid: u32) -> io::Result<Option<ProcessSnapshot>> {
        let first = match read(pid) {
            Ok(p) => p,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut chain = vec![first];
        let mut complete = false;
        while chain.len() < 64 {
            let parent = chain.last().expect("first process").parent_pid;
            if parent == 0 {
                complete = true;
                break;
            }
            if chain.iter().any(|p| p.pid == parent) {
                return Ok(None);
            }
            match read(parent) {
                Ok(p) => chain.push(p),
                Err(_) => break,
            }
        }
        // Recheck identities and parent edges after collecting the chain.
        for process in &chain {
            if read(process.pid).ok().as_ref() != Some(process) {
                return Ok(None);
            }
        }
        for process in &mut chain {
            if let Some(tty) = &mut process.terminal {
                for fd in 0..3 {
                    let path = format!("/proc/{}/fd/{fd}", process.pid);
                    if let Ok(meta) = fs::metadata(&path)
                        && meta.file_type().is_char_device()
                        && device(meta.rdev()) == (tty.major, tty.minor)
                        && let Ok(name) = fs::read_link(&path)
                        && name.starts_with("/dev")
                        && let Ok(named) = fs::metadata(&name)
                        && named.file_type().is_char_device()
                        && device(named.rdev()) == (tty.major, tty.minor)
                    {
                        tty.path = Some(name.to_string_lossy().into_owned());
                        break;
                    }
                }
            }
        }
        // Device-path reads also race with exit/reuse. Recheck all identities.
        for process in &chain {
            let mut expected = process.clone();
            if let Some(tty) = &mut expected.terminal {
                tty.path = None;
            }
            if read(process.pid).ok().as_ref() != Some(&expected) {
                return Ok(None);
            }
        }
        Ok(Some(ProcessSnapshot { chain, complete }))
    }

    fn usage(pid: u32, ticks_per_second: u64, page: u64) -> Option<ProcessUsage> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (_, rest) = stat.split_once(" (")?;
        let (command, tail) = rest.rsplit_once(") ")?;
        let fields: Vec<_> = tail.split_whitespace().collect();
        if fields.len() < 22 {
            return None;
        }
        // Fields after comm, zero-based: 1 ppid, 11 utime, 12 stime, 13 cutime,
        // 14 cstime, 17 num_threads, 19 starttime, 21 rss pages.
        let number = |i: usize| fields[i].parse::<u64>().ok();
        let micros = |ticks: u64| ticks.saturating_mul(1_000_000) / ticks_per_second.max(1);
        Some(ProcessUsage {
            pid,
            parent_pid: fields[1].parse().ok()?,
            start_ticks: number(19)?,
            command: command.into(),
            cpu_micros: micros(number(11)? + number(12)?),
            reaped_cpu_micros: micros(number(13)? + number(14)?),
            rss_bytes: number(21)?.saturating_mul(page),
            threads: fields[17].parse().ok()?,
        })
    }

    pub(super) fn sample_trees(roots: &[u32]) -> io::Result<Vec<ProcessTree>> {
        let ticks = rustix::param::clock_ticks_per_second();
        let page = rustix::param::page_size() as u64;
        let mut all = std::collections::HashMap::new();
        let mut children = std::collections::HashMap::<u32, Vec<u32>>::new();
        for entry in fs::read_dir("/proc")?.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<u32>().ok())
            else {
                continue;
            };
            // Processes can exit during the pass; skip them.
            if let Some(process) = usage(pid, ticks, page) {
                children.entry(process.parent_pid).or_default().push(pid);
                all.insert(pid, process);
            }
        }
        let mut trees = Vec::new();
        for &root in roots {
            if !all.contains_key(&root) {
                continue;
            }
            let mut processes = Vec::new();
            let mut pending = std::collections::VecDeque::from([root]);
            let mut seen = std::collections::HashSet::new();
            while let Some(pid) = pending.pop_front() {
                if processes.len() == 512 || !seen.insert(pid) {
                    continue;
                }
                if let Some(process) = all.get(&pid) {
                    processes.push(process.clone());
                    pending.extend(
                        children
                            .get(&pid)
                            .into_iter()
                            .flatten()
                            .filter(|child| !roots.contains(child)),
                    );
                }
            }
            trees.push(ProcessTree { root, processes });
        }
        Ok(trees)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn samples_own_tree_with_descendants() {
            let mut child = std::process::Command::new("sleep")
                .arg("5")
                .spawn()
                .unwrap();
            let own = std::process::id();
            let trees = sample_trees(&[own, u32::MAX]).unwrap();
            child.kill().unwrap();
            child.wait().unwrap();
            assert_eq!(trees.len(), 1);
            assert_eq!(trees[0].root, own);
            assert_eq!(trees[0].processes[0].pid, own);
            assert!(trees[0].processes.iter().any(|p| p.pid == child.id()));
            assert!(trees[0].rss_bytes() > 0);
            assert!(trees[0].processes[0].threads >= 1);
            assert!(super::super::memory_total().unwrap() > 0);
        }
        #[test]
        fn nested_roots_are_not_counted_twice() {
            let mut child = std::process::Command::new("sleep")
                .arg("5")
                .spawn()
                .unwrap();
            let own = std::process::id();
            let trees = sample_trees(&[own, child.id()]).unwrap();
            child.kill().unwrap();
            child.wait().unwrap();
            assert_eq!(trees.len(), 2);
            assert!(!trees[0].processes.iter().any(|p| p.pid == child.id()));
            assert_eq!(trees[1].processes[0].pid, child.id());
        }
        #[test]
        fn parses_comm_and_controlling_terminal_without_using_stdio() {
            let mut fields = vec!["0"; 20];
            fields[0] = "S";
            fields[1] = "12";
            fields[2] = "34";
            fields[3] = "56";
            fields[4] = "34823";
            fields[19] = "123456789";
            let process = parse(&format!("78 (name ) with\nspaces) {}", fields.join(" "))).unwrap();
            assert_eq!(process.pid, 78);
            assert_eq!(process.command, "name ) with\nspaces");
            assert_eq!(process.parent_pid, 12);
            assert_eq!(process.start_ticks, 123456789);
            assert_eq!(
                process.terminal.unwrap(),
                Terminal {
                    major: 136,
                    minor: 7,
                    path: None
                }
            );
            fields[4] = "0";
            assert!(
                parse(&format!("78 (x) {}", fields.join(" ")))
                    .unwrap()
                    .terminal
                    .is_none()
            );
            assert!(parse("78 (truncated) S 1").is_none());
        }
        #[tokio::test]
        async fn observes_own_identity_and_handles_absent_pid() {
            let snapshot = super::super::inspect(std::process::id())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(snapshot.chain[0].pid, std::process::id());
            assert!(snapshot.chain[0].start_ticks > 0);
            assert!(super::super::inspect(u32::MAX).await.unwrap().is_none());
        }
    }
}

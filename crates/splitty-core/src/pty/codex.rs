//! Observe Codex's OSC 7577 Program Resume registrations at the PTY, before
//! replay. Only a thread hint crosses to the local agent helper. The shell
//! knows the nonce too, so this cannot grant permission to send or execute.
use crate::config::PrivateDir;
use base64::{engine::general_purpose::STANDARD, Engine};
use nix::{fcntl::OFlag, sys::stat::Mode, unistd::geteuid};
use portable_pty::CommandBuilder;
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use uuid::Uuid;

const PREFIX: &[u8] = b"\x1b]7577;";
const MAX_FRAME: usize = 2048;

/// A token of its own for every terminal, also that of a managed job.
pub(super) fn configure(cmd: &mut CommandBuilder) -> String {
    cmd.env_remove("PROGRAM_RESUME_TOKEN");
    let nonce = hex::encode(rand::random::<[u8; 32]>());
    cmd.env("OSC7577_TOKEN", &nonce);
    nonce
}

fn directory() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache/splitty/codex"))
}

// Linux /proc/<pid>/stat fields 3, 5–8 and 22. comm may contain ')' and spaces.
#[cfg(target_os = "linux")]
fn identity(pid: u32, shell: u32, foreground: bool) -> Option<u64> {
    let line = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = line.rsplit_once(") ")?.1.split_whitespace();
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    let group = fields.nth(1)?;
    let session = fields.next()?.parse::<u32>().ok()?;
    let tty = fields.next()?;
    let active = fields.next()?;
    if session != shell || tty == "0" || (foreground && group != active) {
        return None;
    }
    fields.nth(13)?.parse().ok()
}

#[cfg(target_os = "macos")]
fn identity(pid: u32, shell: u32, foreground: bool) -> Option<u64> {
    use super::procinfo::darwin_process;
    use nix::unistd::{getsid, Pid};

    let process = darwin_process(pid)?;
    let tty = process.tty?;
    let session = getsid(Some(Pid::from_raw(i32::try_from(pid).ok()?))).ok()?;
    if u32::try_from(session.as_raw()).ok()? != shell || (foreground && !process.owns_foreground())
    {
        return None;
    }
    if pid != shell {
        let leader = darwin_process(shell)?;
        if leader.tty != Some(tty) || leader.foreground != process.foreground {
            return None;
        }
    }
    // The session query is separate from the BSD process snapshot.
    (darwin_process(pid)? == process).then_some(process.start)
}

#[cfg(target_os = "linux")]
pub(crate) fn boot_id() -> Option<Uuid> {
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Uuid::parse_str(boot.trim()).ok()
}

#[cfg(target_os = "macos")]
pub(crate) fn boot_id() -> Option<Uuid> {
    let mut bytes = [0u8; 128];
    let mut size = bytes.len();
    // SAFETY: this read-only sysctl receives a NUL-terminated key and the
    // exact capacity of the output. A failed or truncated query cannot bind.
    let result = unsafe {
        nix::libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            bytes.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return None;
    }
    let value = std::ffi::CStr::from_bytes_with_nul(bytes.get(..size)?).ok()?;
    let uuid = Uuid::parse_str(value.to_str().ok()?).ok()?;
    (!uuid.is_nil()).then_some(uuid)
}

fn key(shell: u32) -> Option<String> {
    let start = identity(shell, shell, false)?;
    let boot = boot_id()?;
    Some(format!("{boot}-{shell}-{start}"))
}

fn thread_id(text: &str) -> Option<Uuid> {
    let id = Uuid::parse_str(text).ok()?;
    (!id.is_nil() && id.to_string() == text).then_some(id)
}

/// Read an active local Codex registration. The caller must independently
/// verify the frontend and the registered thread against its live catalog.
/// An absent thread in a valid record explicitly revokes a previous link.
pub fn codex_binding(shell: u32) -> Option<(u32, u64, Option<String>)> {
    let dir = PrivateDir::open(&directory()?, false).ok()?;
    read_binding(&dir, shell)
}

fn read_binding(dir: &PrivateDir, shell: u32) -> Option<(u32, u64, Option<String>)> {
    let record: (u32, u64, Option<String>) = read(dir, &key(shell)?, 128)?;
    let (pid, start, id) = record;
    if let Some(thread) = &id {
        thread_id(thread)?;
    }
    (identity(pid, shell, true)? == start).then_some((pid, start, id))
}

/// Where the conversation works that Codex reports in the foreground of this
/// terminal. Its process stays where it was started, also when it works in
/// another worktree.
pub(super) fn folder(shell: u32) -> Option<String> {
    let dir = PrivateDir::open(&directory()?, false).ok()?;
    read_folder(&dir, shell)
}

fn read_folder(dir: &PrivateDir, shell: u32) -> Option<String> {
    let (pid, start, thread) = read_binding(dir, shell)?;
    let record: Folder = read(dir, &folder_key(&key(shell)?), 4 * MAX_FRAME as u64)?;
    // An older version that took over the terminal leaves this file as it was.
    (record.0 == pid && record.1 == start && Some(record.2) == thread).then_some(record.3)
}

/// A file of its own beside the registration, in which older versions accept no
/// further field: process, its start, thread and folder.
type Folder = (u32, u64, String, String);

fn folder_key(key: &str) -> String {
    format!("{key}.cwd")
}

fn read<T: DeserializeOwned>(dir: &PrivateDir, name: &str, limit: u64) -> Option<T> {
    let flags = OFlag::O_RDONLY | OFlag::O_NONBLOCK;
    let file = dir.open_file(name.as_ref(), flags, Mode::empty()).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.len() >= limit
        || meta.uid() != geteuid().as_raw()
        || meta.mode() & 0o077 != 0
    {
        return None;
    }
    serde_json::from_reader(file.take(limit)).ok()
}

struct Registration {
    dir: PrivateDir,
    key: String,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let _ = self.dir.remove_file(self.key.as_ref());
        let _ = self.dir.remove_file(folder_key(&self.key).as_ref());
    }
}

impl Registration {
    /// The folder goes first. It counts only together with its thread.
    fn publish(&self, report: &Report, start: u64) -> io::Result<()> {
        let id = report.thread.map(|id| id.to_string());
        let name = folder_key(&self.key);
        match id.as_ref().zip(report.folder.as_ref()) {
            Some((id, folder)) => self.write(&name, &(report.pid, start, id, folder))?,
            None => {
                let _ = self.dir.remove_file(name.as_ref());
            }
        }
        self.write(&self.key, &(report.pid, start, id))
    }

    fn write(&self, name: &str, data: &impl Serialize) -> io::Result<()> {
        let tmp = Uuid::new_v4().to_string();
        let mut file = self.dir.open_file(
            tmp.as_ref(),
            OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_WRONLY,
            Mode::S_IRUSR | Mode::S_IWUSR,
        )?;
        let result = serde_json::to_writer(&mut file, data)
            .map_err(io::Error::from)
            .and_then(|_| self.dir.rename(tmp.as_ref(), name.as_ref()));
        if result.is_err() {
            let _ = self.dir.remove_file(tmp.as_ref());
        }
        result
    }
}

struct Report {
    pid: u32,
    thread: Option<Uuid>,
    folder: Option<String>,
}

/// A folder of this machine whose path a window can show. Codex can also work
/// on another one.
fn usable(path: Vec<u8>) -> Option<String> {
    let path = String::from_utf8(path).ok()?;
    let plain = !path.chars().any(char::is_control);
    (plain && Path::new(&path).is_dir()).then_some(path)
}

// Codex 0.179 tui/src/app/terminal_resume.rs (Reporter::publish). Never
// interpret the supplied command as shell syntax or use it to start a CLI.
fn parse(payload: &[u8], nonce: &str, now: u64) -> Option<Report> {
    let (body, mac) = std::str::from_utf8(payload).ok()?.rsplit_once(":mac=")?;
    let expected = Sha256::new_with_prefix(body)
        .chain_update(b":")
        .chain_update(nonce)
        .finalize();
    if !bool::from(expected.as_slice().ct_eq(&hex::decode(mac).ok()?)) {
        return None;
    }
    let (pid, rest) = body.strip_prefix("pid=")?.split_once(":time=")?;
    let pid = pid.parse::<u32>().ok()?;
    let (time, action) = rest.split_once(':')?;
    if pid == 0 || time.parse::<u64>().ok()?.abs_diff(now) > 60 {
        return None;
    }
    if action == "clear=1" {
        return Some(Report {
            pid,
            thread: None,
            folder: None,
        });
    }
    let argv = action.strip_prefix("argv=")?;
    let (argv, cwd) = match argv.split_once(":cwd=") {
        Some((argv, cwd)) => (argv, Some(STANDARD.decode(cwd).ok()?)),
        None => (argv, None),
    };
    if cwd.as_ref().is_some_and(|cwd| !cwd.starts_with(b"/")) {
        return None;
    }
    let mut args = argv.split(',');
    if !STANDARD.decode(args.next()?).ok()?.starts_with(b"/")
        || STANDARD.decode(args.next()?).ok()? != b"resume"
    {
        return None;
    }
    let id = STANDARD.decode(args.next()?).ok()?;
    let thread = thread_id(std::str::from_utf8(&id).ok()?)?;
    if let Some(flag) = args.next() {
        if STANDARD.decode(flag).ok()? != b"--no-daemon" || args.next().is_some() {
            return None;
        }
    }
    Some(Report {
        pid,
        thread: Some(thread),
        folder: cwd.and_then(usable),
    })
}

// Keep the raw stream unchanged. A new ESC cancels a partial report unless
// it introduces ST. Skip ordinary bytes outside a possible report.
#[derive(Default)]
struct Scanner(Vec<u8>);

impl Scanner {
    fn scan(&mut self, mut bytes: &[u8], mut report: impl FnMut(&[u8])) {
        while !bytes.is_empty() {
            if self.0.is_empty() {
                let Some(i) = bytes.iter().position(|&b| b == 0x1b) else {
                    break;
                };
                bytes = &bytes[i..];
            }
            let byte = bytes[0];
            bytes = &bytes[1..];
            if self.0.len() > PREFIX.len() && self.0.last() == Some(&0x1b) {
                if byte == b'\\' {
                    report(&self.0[PREFIX.len()..self.0.len() - 1]);
                }
                // The ESC can also be the start of the next report.
                self.0.truncate(1);
            }
            if self.0.len() < PREFIX.len() {
                if PREFIX[self.0.len()] == byte {
                    self.0.push(byte);
                } else {
                    self.0.clear();
                    if byte == 0x1b {
                        self.0.push(byte);
                    }
                }
            } else if byte == 0x1b || (byte.is_ascii_graphic() && self.0.len() < MAX_FRAME - 2) {
                self.0.push(byte);
            } else {
                self.0.clear();
            }
        }
    }
}

type Reader = Box<dyn Read + Send>;

struct Observer {
    inner: Reader,
    shell: u32,
    nonce: String,
    path: PathBuf,
    scanner: Scanner,
    current: Option<Registration>,
}

pub(super) fn observe(inner: Reader, shell: Option<u32>, nonce: String) -> Reader {
    let (Some(shell), Some(path)) = (shell, directory()) else {
        return inner;
    };
    Box::new(Observer {
        inner,
        shell,
        nonce,
        path,
        scanner: Scanner::default(),
        current: None,
    })
}

fn register(current: &mut Option<Registration>, path: &Path, shell: u32, report: Report) {
    let Some(start) = identity(report.pid, shell, true) else {
        return;
    };
    let Some(key) = key(shell) else { return };
    if current.is_none() {
        let Ok(dir) = PrivateDir::open(path, true) else {
            return;
        };
        *current = Some(Registration {
            dir,
            key: key.clone(),
        });
    }
    if let Some(registration) = current {
        if registration.key != key || registration.publish(&report, start).is_err() {
            *current = None;
        }
    }
}

impl Read for Observer {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.scanner.scan(&buf[..n], |payload| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let Some(report) = parse(payload, &self.nonce, now) else {
                return;
            };
            register(&mut self.current, &self.path, self.shell, report);
        });
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pty::{terminal, testing};

    fn frame(pid: u32, at: u64, action: &str) -> String {
        let body = format!("pid={pid}:time={at}:{action}");
        let mac = Sha256::digest(format!("{body}:test-key"));
        format!("\x1b]7577;{body}:mac={mac:x}\x1b\\")
    }

    fn action(id: Uuid) -> String {
        format!(
            "argv=L29wdC9jb2RleA==,cmVzdW1l,{}",
            STANDARD.encode(id.to_string())
        )
    }

    #[test]
    fn only_a_current_pane_report_with_exact_resume_argv_is_accepted() {
        let id = Uuid::new_v4();
        let args = action(id);
        for valid in [args.clone(), format!("{args},LS1uby1kYWVtb24=:cwd=Lw==")] {
            let frame = frame(123, 80, &valid);
            let payload = &frame.as_bytes()[PREFIX.len()..frame.len() - 2];
            let registration = parse(payload, "test-key", 80).unwrap();
            assert_eq!(registration.pid, 123);
            assert_eq!(registration.thread, Some(id));
            let folder = valid.contains(":cwd=").then(|| "/".to_owned());
            assert_eq!(registration.folder, folder);
            assert!(parse(payload, "wrong", 80).is_none());
            assert!(parse(payload, "test-key", 141).is_none());
            assert!(parse(payload, "test-key", 19).is_none());
        }
        for invalid in [
            args.replace("cmVzdW1l", "ZXhlYw=="),
            format!("{args},ZXhlYw=="),
            "argv=Lw==,cmVzdW1l,dGVzdA==".into(),
            "clear=1:argv=".into(),
            format!("{args}:cwd={}", STANDARD.encode("relative")),
            format!("{args}:cwd=no base64"),
        ] {
            let bad = frame(123, 80, &invalid);
            let payload = &bad.as_bytes()[PREFIX.len()..bad.len() - 2];
            assert!(parse(payload, "test-key", 80).is_none());
        }
    }

    /// mux-protocol, Folder Of A Terminal: a folder that does not help is no
    /// reason to refuse the conversation.
    #[test]
    fn a_report_names_a_folder_only_if_it_is_one_here() {
        let home = tempfile::tempdir().unwrap();
        let folder = |name: &str| home.path().join(name).to_str().unwrap().to_owned();
        std::fs::create_dir(folder("trees ö")).unwrap();
        std::fs::create_dir(folder("two\nlines")).unwrap();
        std::fs::write(folder("file"), []).unwrap();
        let reported = |cwd: &[u8]| {
            let action = format!("{}:cwd={}", action(Uuid::new_v4()), STANDARD.encode(cwd));
            let frame = frame(123, 80, &action);
            let payload = &frame.as_bytes()[PREFIX.len()..frame.len() - 2];
            let report = parse(payload, "test-key", 80).unwrap();
            assert!(report.thread.is_some());
            report.folder
        };
        let good = folder("trees ö");
        assert_eq!(reported(good.as_bytes()), Some(good.clone()));
        for other in ["gone", "file", "two\nlines"] {
            assert_eq!(reported(folder(other).as_bytes()), None, "{other}");
        }
        assert_eq!(reported(b"/\xff"), None);
    }

    #[test]
    fn reports_survive_arbitrary_boundaries_and_discard_oversized_or_interrupted_frames() {
        let report = frame(42, 100, "clear=1");
        let text = format!(
            "\x1b]7577;{}\x1b\\\x1b]7577;partial{report}{report}\x1b[0m",
            "a".repeat(MAX_FRAME)
        );
        for split in 0..=text.len() {
            let mut scanner = Scanner::default();
            let mut count = 0;
            let mut check = |payload: &[u8]| {
                assert!(parse(payload, "test-key", 100).unwrap().thread.is_none());
                count += 1;
            };
            scanner.scan(&text.as_bytes()[..split], &mut check);
            scanner.scan(&text.as_bytes()[split..], &mut check);
            assert_eq!(count, 2);
        }
    }

    #[test]
    fn launch_nonces_are_distinct_and_replace_an_inherited_one() {
        let mut cmd = terminal::command("/bin/sh");
        cmd.env("PROGRAM_RESUME_TOKEN", "inherited");
        let first = configure(&mut cmd);
        let second = configure(&mut cmd);
        assert_ne!(first, second);
        assert_eq!(second.len(), 64);
        let env = |name| {
            let mut all = cmd.iter_full_env_as_str();
            all.find_map(|(key, value)| (key == name).then(|| value.to_owned()))
        };
        assert_eq!(env("OSC7577_TOKEN"), Some(second));
        assert_eq!(env("PROGRAM_RESUME_TOKEN"), None);
    }

    fn terminal_spec() -> terminal::SessionSpec {
        terminal::SessionSpec {
            session_id: "registration".into(),
            pane_id: None,
            screen_id: None,
            argv: vec!["/bin/cat".into()],
            env: vec![],
            cwd: None,
            cols: 80,
            rows: 24,
            managed: false,
            buffer_size: 8192,
        }
    }

    /// agent-session-view, Associate by evidence (Codex in a managed job): the
    /// program gets a token of its own, whoever started the terminal.
    #[test]
    fn managed_and_ordinary_terminals_get_a_token() {
        if !testing::pty_available() {
            return;
        }
        let mut tokens = Vec::new();
        for managed in [false, true] {
            let mut spec = terminal_spec();
            spec.managed = managed;
            spec.argv = ["/bin/sh", "-c", r#"printf '<%s>' "$OSC7577_TOKEN""#]
                .map(String::from)
                .to_vec();
            spec.env = vec![("OSC7577_TOKEN".into(), "from-the-server".into())];
            let mut pty = terminal::spawn(&spec).unwrap();
            let mut output = Vec::new();
            let mut part = [0; 256];
            loop {
                match pty.reader.read(&mut part) {
                    Ok(n @ 1..) => output.extend_from_slice(&part[..n]),
                    // That of a managed terminal does not wait for output.
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Ok(_) | Err(_) => break,
                }
            }
            let _ = pty.child.wait();
            let output = String::from_utf8_lossy(&output).into_owned();
            let token = output.split(['<', '>']).nth(1).unwrap_or_default();
            assert_eq!(token.len(), 64, "{managed}: {output}");
            tokens.push(token.to_owned());
        }
        assert_ne!(tokens[0], tokens[1]);
    }

    #[test]
    fn active_pty_registers_switches_clears_and_cleans_up_its_record() {
        if !testing::pty_available() {
            return;
        }
        let mut pty = terminal::spawn(&terminal_spec()).unwrap();
        let shell = pty.pid.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().canonicalize().unwrap().join("cache");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut observer = Observer {
            inner: Box::new(io::empty()),
            shell,
            nonce: "test-key".into(),
            path: cache.clone(),
            scanner: Scanner::default(),
            current: None,
        };
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let work = dir.path().join("tree").to_str().unwrap().to_owned();
        std::fs::create_dir(&work).unwrap();
        let other = dir.path().to_str().unwrap();
        let at = |cwd: &str| format!(":cwd={}", STANDARD.encode(cwd));
        for (command, expected, folder) in [
            (action(first), Some(first), None),
            (action(first) + &at(&work), Some(first), Some(work.as_str())),
            (action(first) + &at(other), Some(first), Some(other)),
            (action(first), Some(first), None),
            (action(first) + &at(&work), Some(first), Some(&work)),
            ("clear=1".into(), None, None),
            (action(second) + &at(&work), Some(second), Some(&work)),
        ] {
            let bytes = frame(shell, now, &command).into_bytes();
            observer.inner = Box::new(io::Cursor::new(bytes.clone()));
            let mut raw = Vec::new();
            observer.read_to_end(&mut raw).unwrap();
            assert_eq!(raw, bytes);
            let dir = PrivateDir::open(&cache, false).unwrap();
            let (pid, start, thread) = read_binding(&dir, shell).unwrap();
            assert_eq!(pid, shell);
            assert_eq!(Some(start), identity(pid, shell, true));
            assert_eq!(thread, expected.map(|id| id.to_string()));
            assert_eq!(read_folder(&dir, shell).as_deref(), folder);
        }
        let dir = PrivateDir::open(&cache, false).unwrap();
        let name = key(shell).unwrap();
        let path = cache.join(&name);
        let beside = cache.join(folder_key(&name));
        for path in [&path, &beside] {
            assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
        }
        // The worktree can go while Codex still works there.
        std::fs::remove_dir(&work).unwrap();
        assert_eq!(read_folder(&dir, shell), Some(work));
        // The folder of another conversation is not that of this one.
        let registration = observer.current.as_ref().unwrap();
        let start = identity(shell, shell, true).unwrap();
        let stale = (shell, start, first.to_string(), "/");
        registration.write(&folder_key(&name), &stale).unwrap();
        assert_eq!(read_folder(&dir, shell), None);
        assert!(read_binding(&dir, shell).is_some());
        let mut other = terminal::spawn(&terminal_spec()).unwrap();
        let foreign = other.pid.unwrap();
        let start = identity(foreign, foreign, true).unwrap();
        std::fs::write(&path, format!("[{foreign},{start},null]")).unwrap();
        assert!(read_binding(&dir, shell).is_none());
        let _ = other.child.kill();
        let _ = other.child.wait();
        std::fs::write(&path, format!("[{shell},0,null]")).unwrap();
        assert!(read_binding(&dir, shell).is_none());
        drop(observer);
        assert!(!path.exists() && !beside.exists());
        let _ = pty.child.kill();
        let _ = pty.child.wait();
    }

    #[tokio::test]
    async fn only_the_current_foreground_job_can_keep_a_registration() {
        use std::{fs, time::Duration};
        if !testing::pty_available() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let cache = root.join("cache");
        // Keep job control on the real PTY, but never block the test on
        // terminal input or waitpid. Removing the tempdir also releases both
        // gates on assertion failure. On Darwin use interactive zsh with
        // startup files off. Noninteractive zsh can ignore monitor mode.
        let job = root.join("run-job");
        let hold = root.join("hold-shell");
        fs::write(&job, []).unwrap();
        fs::write(&hold, []).unwrap();
        let mut spec = terminal_spec();
        spec.argv = vec![
            #[cfg(target_os = "macos")]
            "/bin/zsh".into(),
            #[cfg(target_os = "macos")]
            "-if".into(),
            #[cfg(not(target_os = "macos"))]
            "/bin/sh".into(),
            "-mc".into(),
            "/bin/sh -c 'echo $$ > client; while test -e run-job; do /bin/sleep 0.05; done'; \
             set +m; : > returned; while test -e hold-shell; do /bin/sleep 0.05; done"
                .into(),
        ];
        spec.cwd = Some(root.to_str().unwrap().into());
        let mut pty = terminal::spawn(&spec).unwrap();
        let shell = pty.pid.unwrap();
        let client = || {
            fs::read_to_string(root.join("client"))
                .ok()?
                .trim()
                .parse::<u32>()
                .ok()
        };
        let timeout = Duration::from_secs(5);
        assert!(
            testing::wait_until(timeout, || {
                client().is_some_and(|pid| identity(pid, shell, true).is_some())
                    && identity(shell, shell, true).is_none()
            })
            .await,
            "the client must take the foreground from its shell"
        );
        let pid = client().unwrap();
        assert!(identity(shell, shell, true).is_none());
        let start = identity(pid, shell, true).unwrap();
        #[cfg(target_os = "macos")]
        {
            use crate::pty::procinfo::*;
            let process = darwin_process(pid).unwrap();
            assert_eq!(process.parent, shell);
            assert_eq!(process.start, start);
            assert!(process.owns_foreground());
            assert!(darwin_children(shell).unwrap().contains(&pid));
            assert_eq!(darwin_cwd(pid).as_ref(), Some(&root));
            assert!(darwin_usage(pid).is_some_and(|(rss, _)| rss > 0));
        }
        let mut registration = None;
        let thread = Uuid::new_v4();
        register(
            &mut registration,
            &cache,
            shell,
            Report {
                pid,
                thread: Some(thread),
                folder: Some("/".into()),
            },
        );
        let dir = PrivateDir::open(&cache, false).unwrap();
        assert_eq!(
            read_binding(&dir, shell),
            Some((pid, start, Some(thread.to_string())))
        );
        assert_eq!(read_folder(&dir, shell).as_deref(), Some("/"));
        fs::remove_file(job).unwrap();
        assert!(
            testing::wait_until(timeout, || {
                root.join("returned").exists() && identity(shell, shell, true).is_some()
            })
            .await,
            "the shell must regain the foreground when its client exits"
        );
        assert!(identity(shell, shell, true).is_some());
        assert!(read_binding(&dir, shell).is_none());
        assert!(read_folder(&dir, shell).is_none());
        fs::remove_file(hold).unwrap();
        assert!(
            testing::wait_until(timeout, || pty.child.try_wait().unwrap().is_some()).await,
            "job-control shell did not exit"
        );
    }
}

//! Observe Codex's OSC 7577 Program Resume registrations at the PTY, before
//! replay. Only a thread hint crosses to the local agent helper. The shell
//! knows the nonce too, so this cannot grant permission to send or execute.
use crate::config::PrivateDir;
use base64::{engine::general_purpose::STANDARD, Engine};
use nix::{fcntl::OFlag, sys::stat::Mode, unistd::geteuid};
use portable_pty::CommandBuilder;
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use uuid::Uuid;

const PREFIX: &[u8] = b"\x1b]7577;";
const MAX_FRAME: usize = 2048;

pub(super) fn configure(cmd: &mut CommandBuilder, managed: bool) -> Option<String> {
    cmd.env_remove("OSC7577_TOKEN");
    cmd.env_remove("PROGRAM_RESUME_TOKEN");
    if managed {
        return None;
    }
    let nonce = hex::encode(rand::random::<[u8; 32]>());
    cmd.env("OSC7577_TOKEN", &nonce);
    Some(nonce)
}

fn directory() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache/splitty/codex"))
}

// Linux /proc/<pid>/stat fields 3, 5–8 and 22. comm may contain ')' and spaces.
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

fn key(shell: u32) -> Option<String> {
    let start = identity(shell, shell, false)?;
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let boot = Uuid::parse_str(boot.trim()).ok()?;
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
    let file = dir
        .open_file(
            key(shell)?.as_ref(),
            OFlag::O_RDONLY | OFlag::O_NONBLOCK,
            Mode::empty(),
        )
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.len() >= 128
        || meta.uid() != geteuid().as_raw()
        || meta.mode() & 0o077 != 0
    {
        return None;
    }
    let (pid, start, id): (u32, u64, Option<String>) =
        serde_json::from_reader(file.take(128)).ok()?;
    if let Some(thread) = &id {
        thread_id(thread)?;
    }
    (identity(pid, shell, true)? == start).then_some((pid, start, id))
}

struct Registration {
    dir: PrivateDir,
    key: String,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let _ = self.dir.remove_file(self.key.as_ref());
    }
}

impl Registration {
    fn publish(&self, pid: u32, start: u64, id: Option<Uuid>) -> io::Result<()> {
        let tmp = Uuid::new_v4().to_string();
        let mut file = self.dir.open_file(
            tmp.as_ref(),
            OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_WRONLY,
            Mode::S_IRUSR | Mode::S_IWUSR,
        )?;
        let data = (pid, start, id.map(|id| id.to_string()));
        let result = serde_json::to_writer(&mut file, &data)
            .map_err(io::Error::from)
            .and_then(|_| self.dir.rename(tmp.as_ref(), self.key.as_ref()));
        if result.is_err() {
            let _ = self.dir.remove_file(tmp.as_ref());
        }
        result
    }
}

struct Report {
    pid: u32,
    thread: Option<Uuid>,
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
        return Some(Report { pid, thread: None });
    }
    let argv = action.strip_prefix("argv=")?;
    let argv = match argv.split_once(":cwd=") {
        Some((argv, cwd)) if STANDARD.decode(cwd).ok()?.starts_with(b"/") => argv,
        Some(_) => return None,
        None => argv,
    };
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

pub(super) fn observe(inner: Reader, shell: Option<u32>, nonce: Option<String>) -> Reader {
    let (Some(shell), Some(nonce), Some(path)) = (shell, nonce, directory()) else {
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
        if registration.key != key
            || registration
                .publish(report.pid, start, report.thread)
                .is_err()
        {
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
            assert!(parse(payload, "wrong", 80).is_none());
            assert!(parse(payload, "test-key", 141).is_none());
            assert!(parse(payload, "test-key", 19).is_none());
        }
        for invalid in [
            args.replace("cmVzdW1l", "ZXhlYw=="),
            format!("{args},ZXhlYw=="),
            "argv=Lw==,cmVzdW1l,dGVzdA==".into(),
            "clear=1:argv=".into(),
        ] {
            let bad = frame(123, 80, &invalid);
            let payload = &bad.as_bytes()[PREFIX.len()..bad.len() - 2];
            assert!(parse(payload, "test-key", 80).is_none());
        }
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
    fn launch_nonces_are_distinct_and_never_given_to_managed_jobs() {
        let mut cmd = terminal::command("/bin/sh");
        let first = configure(&mut cmd, false).unwrap();
        let second = configure(&mut cmd, false).unwrap();
        assert_ne!(first, second);
        assert_eq!(second.len(), 64);
        assert!(configure(&mut cmd, true).is_none());
        assert!(!cmd
            .iter_full_env_as_str()
            .any(|(k, _)| k == "OSC7577_TOKEN"));
    }

    #[test]
    fn active_pty_registers_switches_clears_and_cleans_up_its_record() {
        if !testing::pty_available() {
            return;
        }
        let spec = terminal::SessionSpec {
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
        };
        let mut pty = terminal::spawn(&spec).unwrap();
        let shell = pty.pid.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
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
        for (command, expected) in [
            (action(first), Some(first)),
            ("clear=1".into(), None),
            (action(second), Some(second)),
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
        }
        let dir = PrivateDir::open(&cache, false).unwrap();
        let name = key(shell).unwrap();
        let path = cache.join(name);
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
        std::fs::write(&path, format!("[{shell},0,null]")).unwrap();
        assert!(read_binding(&dir, shell).is_none());
        drop(observer);
        assert!(!path.exists());
        let _ = pty.child.kill();
        let _ = pty.child.wait();
    }
}

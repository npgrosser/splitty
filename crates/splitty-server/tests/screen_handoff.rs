//! Smoke tests for desktop Screen handoff. Only a separate launcher, helper
//! and daemon can show which shells survive launcher death and a broker restart.
#![cfg(target_os = "linux")]

use nix::{
    fcntl::{fcntl, FcntlArg, FdFlag, OFlag},
    sys::signal::{kill, Signal},
    unistd::Pid,
};
use serde_json::{json, Value};
use splitty_remote::owner::{Connection, Owner};
use splitty_server::client_session::codec::decode_binary_frame;
use splitty_transport::wire::Kind;
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::{fd::AsRawFd, unix::fs::symlink},
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    time::{sleep, timeout},
};

const LIMIT: Duration = Duration::from_secs(15);
const BIN: &str = env!("CARGO_BIN_EXE_splitty");
const WORK: &str = "retained-work";

struct Sandbox {
    home: TempDir,
    config: PathBuf,
    control: Option<PathBuf>,
}

impl Sandbox {
    fn new() -> Self {
        let home = tempfile::Builder::new()
            .prefix("sh")
            .tempdir_in("/tmp")
            .unwrap();
        let config = home.path().join("config");
        splitty_core::config::ensure_private_dir(&config).unwrap();
        symlink(BIN, home.path().join("splitty")).unwrap();
        Self {
            home,
            config,
            control: None,
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(BIN);
        let home = self.home.path();
        cmd.env_clear()
            .current_dir(home)
            .env("HOME", home)
            .env("PATH", format!("{}:/usr/bin:/bin", home.display()))
            .env("SHELL", "/bin/sh")
            .env("LANG", "C.UTF-8")
            .env("SPLITTY_CONFIG_DIR", &self.config)
            .stdin(Stdio::null())
            .args(args);
        cmd
    }

    fn cli(&self, args: &[&str]) -> Vec<u8> {
        let output = self.command(args).output().unwrap();
        assert!(output.status.success(), "{args:?} failed: {output:?}");
        output.stdout
    }

    fn list(&self) -> Value {
        serde_json::from_slice(&self.cli(&["handoff", "list"])).unwrap()
    }

    fn assert_work(&self, instance: &str, shells: &[Shell]) {
        let catalog = self.list();
        assert_eq!(catalog.as_array().unwrap().len(), 1, "{catalog}");
        let row = &catalog[0];
        assert_eq!(row["instance"], instance);
        assert_eq!(row["screen"], WORK);
        assert_eq!(row["name"], WORK);
        let sessions = row["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), shells.len());
        for shell in shells {
            assert!(sessions.contains(&json!(shell.session)), "{catalog}");
            assert!(shell.alive());
        }
    }

    fn daemon_instance(&self) -> String {
        let discovery: Value =
            serde_json::from_slice(&fs::read(self.config.join("daemon.json")).unwrap()).unwrap();
        discovery["instance"].as_str().unwrap().to_owned()
    }

    async fn launch(&self, args: &[&str]) -> std::io::Result<Arc<Owner>> {
        let launch = self.command(args);
        // Opt in from inside WSL to exercise the Windows interop process
        // and pipe lifetime. Keep both ends in the disposable test home.
        let launch = if std::env::var_os("SPLITTY_TEST_WSL_LAUNCHER").is_some() {
            let mut windows = Command::new("wsl.exe");
            windows
                .arg("--distribution")
                .arg(std::env::var_os("WSL_DISTRO_NAME").unwrap())
                .arg("--cd")
                .arg(self.home.path())
                .args(["--exec", "/usr/bin/env", "-i"]);
            for (key, value) in launch.get_envs() {
                let mut assignment = key.to_owned();
                assignment.push("=");
                assignment.push(value.unwrap());
                windows.arg(assignment);
            }
            windows.arg(BIN).args(args);
            windows
        } else {
            launch
        };
        Owner::spawn(launch.into(), splitty_core::protocol::PROTOCOL_VERSION).await
    }

    async fn start(&mut self) -> (Arc<Owner>, Connection) {
        let owner = self.launch(&["desktop-handoff", "open"]).await.unwrap();
        let client = connect(&owner).await;
        let instance = &client.ready().instance;
        assert_eq!(instance.len(), 32);
        assert!(instance.bytes().all(|b| b.is_ascii_hexdigit()));
        self.control = Some(self.config.join("run/d").join(instance).join("c"));
        (owner, client)
    }

    // Run in the real interactive shell, including its original control
    // environment. Use a completion file so terminal echo cannot pass a check.
    async fn run(&self, client: &mut Connection, session: &str, line: &str) -> String {
        let out = self.home.path().join("result");
        let done = self.home.path().join("status");
        let _ = fs::remove_file(&done);
        let script = self.home.path().join("run.sh");
        fs::write(
            &script,
            format!(
                "{{ {line}; }} > {} 2>&1\necho $? > {}\n",
                out.display(),
                done.display()
            ),
        )
        .unwrap();
        request(
            client,
            "session.send",
            json!({
                "id":session, "body":{"data":format!(". {}\n", script.display())}
            }),
        )
        .await;
        wait("shell completion", || {
            fs::read_to_string(&done).is_ok_and(|s| s.ends_with('\n'))
        })
        .await;
        let result = fs::read_to_string(out).unwrap();
        assert_eq!(fs::read_to_string(done).unwrap(), "0\n", "{line}: {result}");
        result.trim().to_owned()
    }

    async fn handoff(&self, client: &mut Connection, shell: &Shell, action: &str) {
        self.run(
            client,
            &shell.session,
            &format!("{}/splitty handoff {action}", self.home.path().display()),
        )
        .await;
    }

    async fn spawn(&self, client: &mut Connection, screen: &str, op: Value) -> Shell {
        let reply = request(
            client,
            "mux.op",
            json!({"body":{"screenId":screen,"op":op}}),
        )
        .await;
        let session = reply["created"][0]["sessionId"]
            .as_str()
            .unwrap()
            .to_owned();
        let identity = self.run(client, &session, IDENTITY).await;
        let (pid, socket) = identity.split_once(' ').unwrap();
        assert_eq!(self.control.as_ref().unwrap().to_str().unwrap(), socket);
        Shell {
            session,
            pid: Pid::from_raw(pid.parse().unwrap()),
        }
    }

    async fn create(&self, client: &mut Connection, screen: &str) -> Shell {
        self.spawn(
            client,
            screen,
            json!({
                "type":"create_screen", "screenId":screen, "name":screen, "newPaneId":screen
            }),
        )
        .await
    }

    async fn lose_keep_reply(&self, instance: &str) {
        let mut broker = UnixStream::connect(self.config.join("run/h/b"))
            .await
            .unwrap();
        let keep =
            serde_json::to_vec(&json!({"op":"keep","instance":instance,"screen":WORK})).unwrap();
        broker
            .write_u32(keep.len().try_into().unwrap())
            .await
            .unwrap();
        broker.write_all(&keep).await.unwrap();
        // Leave the entire reply unread. A separate client must be able to
        // distinguish a committed keep from a request lost before admission.
        drop(broker);
        wait("keep after lost reply", || self.list()[0]["screen"] == WORK).await;
    }

    async fn attach(&self, instance: &str, shell: &Shell, permitted: bool) {
        let pty = nix::pty::openpty(None, None).unwrap();
        let mut master = File::from(pty.master);
        fcntl(master.as_raw_fd(), FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).unwrap();
        fcntl(master.as_raw_fd(), FcntlArg::F_SETFL(OFlag::O_NONBLOCK)).unwrap();
        let slave = File::from(pty.slave);
        let mut cmd = self.command(&["handoff", "attach", instance, &shell.session]);
        cmd.stdin(slave.try_clone().unwrap())
            .stdout(slave.try_clone().unwrap())
            .stderr(slave);
        let mut cli = tokio::process::Command::from(cmd)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        if permitted {
            let mut input = master.try_clone().unwrap();
            let mut output = Vec::new();
            let mut expect = |text: &str| {
                let mut buf = [0; 4096];
                match master.read(&mut buf) {
                    Ok(n) => output.extend_from_slice(&buf[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => panic!("attach read: {e}: {}", String::from_utf8_lossy(&output)),
                }
                String::from_utf8_lossy(&output).contains(text)
            };
            wait("replay through broker", || expect("retained-42")).await;
            input.write_all(b"echo from-attach-$$\r").unwrap();
            let answer = format!("from-attach-{}", shell.pid);
            wait("input reached the original shell", || expect(&answer)).await;
            input.write_all(b"\x1c").unwrap();
        }
        let status = timeout(LIMIT, cli.wait())
            .await
            .expect("attach exit")
            .unwrap();
        assert!(status.code().is_some(), "attach: {status}");
        assert_eq!(status.success(), permitted, "attach: {status}");
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // Even a failed assertion after keep must release the detached helpers.
        let desktops = fs::read_dir(self.config.join("run/d"))
            .into_iter()
            .flatten();
        let controls = desktops.flatten().map(|entry| entry.path().join("c"));
        for path in controls.filter(|path| path.exists()) {
            for screen in [WORK, "second", "private"] {
                let _ = self
                    .command(&["close-screen", "--screen", screen])
                    .env("SPLITTY_SOCK", &path)
                    .output();
            }
        }
        if self.config.join("daemon.json").exists() {
            let _ = self.command(&["daemon", "stop", "--end-sessions"]).output();
        }
    }
}

const IDENTITY: &str = r#"echo "$$ $SPLITTY_SOCK""#;
struct Shell {
    session: String,
    pid: Pid,
}

impl Shell {
    fn alive(&self) -> bool {
        kill(self.pid, None).is_ok()
    }
}

async fn wait(what: &str, mut ready: impl FnMut() -> bool) {
    timeout(LIMIT, async {
        while !ready() {
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

async fn connect(owner: &Owner) -> Connection {
    owner
        .open_context(None, false, Default::default(), |_| {})
        .await
        .unwrap()
}

async fn request(client: &mut Connection, operation: &str, args: Value) -> Value {
    let reply = client
        .request(
            operation.into(),
            args.as_object().unwrap().clone(),
            Some(LIMIT),
        )
        .await
        .unwrap();
    assert_eq!(reply.status, 200, "{operation}: {}", reply.body);
    serde_json::from_str(&reply.body).unwrap()
}

// Both sides of the launcher loss must be in the same terminal checkpoint.
async fn snapshot(owner: &Owner, session: &str) -> Vec<u8> {
    let mut stream = connect(owner).await;
    stream
        .sender()
        .json(
            Kind::Text,
            &json!({
                "type":"attach", "id":session, "terminalState":true
            }),
        )
        .unwrap();
    let mut bytes = Vec::new();
    let mut revision = None;
    loop {
        let message = stream.recv().await.expect("terminal stream");
        match message.frame.kind {
            Kind::Binary => {
                let (id, data) =
                    decode_binary_frame(message.frame.application().unwrap().1).unwrap();
                assert_eq!(id, session);
                assert!(revision.is_some(), "expected a snapshot before output");
                bytes.extend_from_slice(data);
            }
            Kind::Text => {
                let event: Value = message.frame.decode().unwrap();
                match event["type"].as_str() {
                    Some("terminal.snapshot") => revision = event["revision"].as_u64(),
                    Some("terminal.ready") => {
                        assert_eq!(revision, event["revision"].as_u64());
                        break;
                    }
                    Some("attached" | "error") => panic!("missing snapshot: {event}"),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    stream.finish().await.unwrap();
    bytes
}

async fn assert_snapshot(owner: &Owner, shell: &Shell) {
    let bytes = snapshot(owner, &shell.session).await;
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("retained-42"), "{text:?}");
    assert!(
        text.contains(&format!("from-attach-{}", shell.pid)),
        "{text:?}"
    );
}

/// Only the peer of a socket in this disposable home is affected. Restore
/// its original limit even if the request times out or the test panics.
struct DescriptorLimit {
    pid: i32,
    original: nix::libc::rlimit,
    process: File,
}

impl DescriptorLimit {
    fn exhaust(socket: &UnixStream) -> Self {
        let peer = socket.peer_cred().unwrap();
        let pid = peer.pid().unwrap();
        assert_eq!(peer.uid(), nix::unistd::geteuid().as_raw());
        assert!(pid > 1 && pid != Pid::this().as_raw());
        let process = File::open(format!("/proc/{pid}")).unwrap();
        assert_eq!(
            fs::read_link(format!("/proc/{pid}/exe")).unwrap(),
            fs::canonicalize(BIN).unwrap()
        );
        let mut original = nix::libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: the kernel writes the fixture peer's limits to a live value.
        let result = unsafe {
            nix::libc::prlimit(
                pid,
                nix::libc::RLIMIT_NOFILE,
                std::ptr::null(),
                &mut original,
            )
        };
        assert_eq!(result, 0, "{}", std::io::Error::last_os_error());
        let guard = Self {
            pid,
            original,
            process,
        };
        guard.set(0).unwrap();
        guard
    }

    fn set(&self, soft: nix::libc::rlim_t) -> std::io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        // The open proc directory identifies this process even after a crash.
        // Never restore a limit onto an unrelated process that reused its PID.
        if self.process.metadata()?.ino() != fs::metadata(format!("/proc/{}", self.pid))?.ino() {
            return Err(std::io::Error::other("listener process changed"));
        }
        let limit = nix::libc::rlimit {
            rlim_cur: soft,
            rlim_max: self.original.rlim_max,
        };
        // SAFETY: the initialized limit stays live for the syscall. Only the
        // selected process's soft limit changes, never the hard limit.
        let result = unsafe {
            nix::libc::prlimit(
                self.pid,
                nix::libc::RLIMIT_NOFILE,
                &limit,
                std::ptr::null_mut(),
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
}

impl Drop for DescriptorLimit {
    fn drop(&mut self) {
        let _ = self.set(self.original.rlim_cur);
    }
}

/// A real connection queued during EMFILE must complete on the original
/// listener after the limit is restored. A fresh client alone could miss
/// a restarted broker or replaced socket.
async fn exhaust_listener(path: PathBuf, instance: &str) {
    let probe = UnixStream::connect(&path).await.unwrap();
    let limit = DescriptorLimit::exhaust(&probe);
    let mut pending = UnixStream::connect(&path).await.unwrap();
    assert_eq!(pending.peer_cred().unwrap().pid(), Some(limit.pid));
    let list = br#"{"op":"list"}"#;
    pending
        .write_u32(list.len().try_into().unwrap())
        .await
        .unwrap();
    pending.write_all(list).await.unwrap();
    assert!(
        timeout(Duration::from_millis(250), pending.readable())
            .await
            .is_err(),
        "the queued request must remain open and unanswered during descriptor exhaustion"
    );
    drop(limit);
    drop(probe);
    let reply: Value = timeout(LIMIT, async {
        let size = pending.read_u32().await.unwrap() as usize;
        assert!(size <= 1024 * 1024);
        let mut bytes = vec![0; size];
        pending.read_exact(&mut bytes).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    })
    .await
    .expect("same listener to recover after EMFILE");
    assert_eq!(reply["screens"][0]["instance"], instance, "{reply}");
    assert_eq!(reply["screens"][0]["screen"], WORK, "{reply}");
}

async fn crash(owner: &Owner) {
    // Owner::id is the launcher this test just spawned, never a PID from
    // discovery, shell output or the detached helper.
    let launcher = Pid::from_raw(owner.id().unwrap().try_into().unwrap());
    assert!(launcher.as_raw() > 0 && !owner.is_closed());
    kill(launcher, Signal::SIGKILL).unwrap();
    timeout(LIMIT, owner.close()).await.expect("reap launcher");
}

#[tokio::test]
async fn private_shells_wait_for_another_launch_after_a_crash_and_end_with_a_quit() {
    if !splitty_core::pty::testing::pty_available() {
        return;
    }
    let mut sandbox = Sandbox::new();
    let (owner, mut client) = sandbox.start().await;
    let instance = client.ready().instance.clone();
    let private = sandbox.create(&mut client, "private").await;
    let layout = request(&mut client, "mux.screen", json!({"id":"private"})).await;
    crash(&owner).await;
    drop(client);

    let second = sandbox.launch(&["desktop-handoff", "open"]).await.unwrap();
    let mut resumed = connect(&second).await;
    assert_eq!(resumed.ready().instance, instance);
    let restored = request(&mut resumed, "mux.screen", json!({"id":"private"})).await;
    assert_eq!(restored, layout);
    let control = sandbox.control.as_ref().unwrap();
    let identity = format!("{} {}", private.pid, control.display());
    assert_eq!(
        sandbox.run(&mut resumed, &private.session, IDENTITY).await,
        identity
    );
    assert!(!sandbox.config.join("daemon.json").exists());
    resumed.finish().await.unwrap();
    timeout(LIMIT, second.quit()).await.unwrap().unwrap();
    wait("private shell and control socket to end", || {
        !private.alive() && !control.exists()
    })
    .await;
}

#[tokio::test]
async fn a_launch_takes_a_desktop_that_waits_before_one_that_was_left() {
    if !splitty_core::pty::testing::pty_available() {
        return;
    }
    let mut sandbox = Sandbox::new();
    let mut desktops = Vec::new();
    for _ in 0..2 {
        let owner = sandbox.launch(&["desktop-handoff", "start"]).await.unwrap();
        let client = connect(&owner).await;
        desktops.push((client.ready().instance.clone(), owner, client));
    }
    // By identity the one that was left would come first.
    desktops.sort_by(|a, b| a.0.cmp(&b.0));
    let (lost, lost_owner, mut lost_client) = desktops.pop().unwrap();
    let (left, left_owner, mut left_client) = desktops.pop().unwrap();
    let control = |instance: &str| sandbox.config.join("run/d").join(instance).join("c");
    let (left_control, lost_control) = (control(&left), control(&lost));
    sandbox.control = Some(left_control);
    let kept = sandbox.create(&mut left_client, WORK).await;
    sandbox.handoff(&mut left_client, &kept, "keep").await;
    left_client.finish().await.unwrap();
    left_owner.quit().await.unwrap();
    sandbox.control = Some(lost_control);
    let private = sandbox.create(&mut lost_client, "private").await;
    crash(&lost_owner).await;
    drop(lost_client);

    for instance in [&lost, &left] {
        let owner = sandbox.launch(&["desktop-handoff", "open"]).await.unwrap();
        let client = connect(&owner).await;
        assert_eq!(&client.ready().instance, instance);
        desktops.push((instance.clone(), owner, client));
    }
    assert!(private.alive() && kept.alive());
    for (_, owner, mut client) in desktops {
        if client.ready().instance == left {
            sandbox.handoff(&mut client, &kept, "take").await;
        }
        client.finish().await.unwrap();
        owner.quit().await.unwrap();
    }
    wait("both desktops to end", || !private.alive() && !kept.alive()).await;
}

#[tokio::test]
async fn keep_survives_launcher_loss_and_broker_restart_until_a_new_desktop_takes_it_back() {
    if !splitty_core::pty::testing::pty_available() {
        return;
    }
    let mut sandbox = Sandbox::new();
    let (first, mut client) = sandbox.start().await;
    let instance = client.ready().instance.clone();
    let resume = ["desktop-handoff", "resume", &instance];
    let shells = [
        sandbox.create(&mut client, WORK).await,
        sandbox
            .spawn(
                &mut client,
                WORK,
                json!({
                    "type":"split_pane","paneId":WORK,"axis":"horizontal","newPaneId":"right"
                }),
            )
            .await,
        sandbox
            .spawn(
                &mut client,
                WORK,
                json!({
                    "type":"new_tab","paneId":"right","newPaneId":"tab"
                }),
            )
            .await,
    ];
    let private = sandbox.create(&mut client, "private").await;
    let layout = request(&mut client, "mux.screen", json!({"id":WORK})).await;
    assert!(!sandbox.config.join("daemon.json").exists());

    sandbox.handoff(&mut client, &shells[0], "keep").await;
    let daemon = sandbox.daemon_instance();
    sandbox.assert_work(&instance, &shells);
    assert!(
        sandbox.launch(&resume).await.is_err(),
        "two simultaneous owners"
    );
    sandbox.attach(&instance, &private, false).await;
    sandbox.handoff(&mut client, &shells[0], "take").await;
    assert_eq!(sandbox.list(), json!([]));
    sandbox.lose_keep_reply(&instance).await;
    sandbox.handoff(&mut client, &shells[0], "keep").await;
    sandbox.assert_work(&instance, &shells);
    request(
        &mut client,
        "session.send",
        json!({
            "id":shells[0].session, "body":{"data":"echo retained-$((40+2))\n"}
        }),
    )
    .await;

    crash(&first).await;
    drop(client);
    sandbox.attach(&instance, &private, false).await;
    sandbox.assert_work(&instance, &shells);
    sandbox.cli(&["daemon", "stop"]);
    let state: Value =
        serde_json::from_slice(&fs::read(sandbox.config.join("state.json")).unwrap()).unwrap();
    assert_eq!(state["screens"], json!({}), "no daemon respawn record");
    sandbox.cli(&["daemon", "start"]);
    let restarted = sandbox.daemon_instance();
    assert_ne!(restarted, daemon);
    sandbox.assert_work(&instance, &shells);
    exhaust_listener(
        sandbox.config.join("run/d").join(&instance).join("s"),
        &instance,
    )
    .await;
    sandbox.assert_work(&instance, &shells);
    exhaust_listener(sandbox.config.join("run/h/b"), &instance).await;
    assert_eq!(sandbox.daemon_instance(), restarted);
    sandbox.assert_work(&instance, &shells);
    sandbox.attach(&instance, &shells[0], true).await;

    let second = sandbox.launch(&resume).await.unwrap();
    let mut resumed = connect(&second).await;
    assert_eq!(resumed.ready().instance, instance);
    assert_eq!(
        request(&mut resumed, "mux.status", json!({})).await["screens"],
        2
    );
    assert!(private.alive());
    timeout(LIMIT, assert_snapshot(&second, &shells[0]))
        .await
        .expect("restored desktop snapshot");
    let restored = request(&mut resumed, "mux.screen", json!({"id":WORK})).await;
    assert_eq!(restored["root"], layout["root"]);
    for (pane, shell) in [WORK, "right", "tab"].into_iter().zip(&shells) {
        assert_eq!(restored["panes"][pane]["sessionId"], shell.session);
        assert_eq!(
            sandbox.run(&mut resumed, &shell.session, IDENTITY).await,
            format!(
                "{} {}",
                shell.pid,
                sandbox.control.as_ref().unwrap().display()
            )
        );
    }
    let screens = sandbox
        .run(
            &mut resumed,
            &shells[0].session,
            &format!(
                "{}/splitty list-screens --json",
                sandbox.home.path().display()
            ),
        )
        .await;
    let screens: Value = serde_json::from_str(&screens).unwrap();
    let ids: Vec<_> = screens.as_array().unwrap().iter().collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().any(|screen| screen["id"] == WORK));
    sandbox.handoff(&mut resumed, &shells[0], "take").await;
    assert_eq!(sandbox.list(), json!([]));
    sandbox.attach(&instance, &shells[0], false).await;
    resumed.finish().await.unwrap();
    timeout(LIMIT, second.quit()).await.unwrap().unwrap();
    wait("returned shells and helper control socket to end", || {
        let mut shells = shells.iter().chain([&private]);
        shells.all(|s| !s.alive()) && !sandbox.control.as_ref().unwrap().exists()
    })
    .await;
    assert!(
        sandbox.launch(&resume).await.is_err(),
        "stale instance resumed"
    );
}

#[tokio::test]
async fn graceful_quit_retains_work_until_the_last_screen_is_explicitly_closed() {
    if !splitty_core::pty::testing::pty_available() {
        return;
    }
    let mut sandbox = Sandbox::new();
    let (owner, mut client) = sandbox.start().await;
    let instance = client.ready().instance.clone();
    let shell = sandbox.create(&mut client, WORK).await;
    let private = sandbox.create(&mut client, "private").await;
    let socket = sandbox.control.as_ref().unwrap();
    let rejected = sandbox
        .command(&["handoff", "keep", "--screen", WORK])
        .env("SPLITTY_SOCK", socket)
        .env("SPLITTY_AGENT_SOCK", socket)
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(!sandbox.config.join("daemon.json").exists());
    sandbox.handoff(&mut client, &shell, "keep").await;
    client.finish().await.unwrap();
    timeout(LIMIT, owner.quit()).await.unwrap().unwrap();
    wait("private shell on orderly exit", || !private.alive()).await;
    let rejected = sandbox
        .command(&["handoff", "take", "--screen", WORK])
        .env("SPLITTY_SOCK", socket)
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    sandbox.assert_work(&instance, std::slice::from_ref(&shell));
    let closed = sandbox
        .command(&["close-screen", "--screen", WORK])
        .env("SPLITTY_SOCK", socket)
        .output()
        .unwrap();
    assert!(closed.status.success(), "{closed:?}");
    wait("last handed screen and helper", || {
        !shell.alive() && !socket.exists()
    })
    .await;
    assert_eq!(sandbox.list(), json!([]));
}

#[tokio::test]
async fn local_desktop_menu_and_cli_share_one_decision_and_reject_stale_targets() {
    if !splitty_core::pty::testing::pty_available() {
        return;
    }
    let mut sandbox = Sandbox::new();
    let (owner, mut client) = sandbox.start().await;
    let instance = client.ready().instance.clone();
    let shell = sandbox.create(&mut client, WORK).await;
    let get = "desktopHandoff.get";
    let update = "desktopHandoff.update";
    let private = json!({"instance":instance, "screens":[]});
    let held = json!({"instance":instance, "screens":[WORK]});
    assert_eq!(request(&mut client, get, json!({})).await, private);
    assert!(
        !sandbox.config.join("daemon.json").exists(),
        "reading menu state must not start a daemon"
    );

    let rev = request(&mut client, "mux.screen", json!({"id":WORK})).await["revision"]
        .as_u64()
        .unwrap();
    let change = |keep: bool, revision: u64, session: &str| {
        json!({
            "body":{"screen":WORK, "keep":keep, "revision":revision, "session":session}
        })
    };
    for stale in [
        change(true, u64::MAX, &shell.session),
        change(true, rev, "unrelated"),
    ] {
        let reply = client
            .request(
                update.into(),
                stale.as_object().unwrap().clone(),
                Some(LIMIT),
            )
            .await
            .unwrap();
        assert_eq!(reply.status, 409, "{}", reply.body);
        assert!(reply.body.contains("Screen changed"), "{}", reply.body);
        assert_eq!(request(&mut client, get, json!({})).await, private);
    }
    let rev = request(&mut client, "mux.screen", json!({"id":WORK})).await["revision"]
        .as_u64()
        .unwrap();
    assert_eq!(
        request(&mut client, update, change(true, rev, &shell.session)).await,
        held
    );
    sandbox.assert_work(&instance, std::slice::from_ref(&shell));
    sandbox.handoff(&mut client, &shell, "take").await;
    assert_eq!(request(&mut client, get, json!({})).await, private);
    sandbox.handoff(&mut client, &shell, "keep").await;
    assert_eq!(request(&mut client, get, json!({})).await, held);
    let rev = request(&mut client, "mux.screen", json!({"id":WORK})).await["revision"]
        .as_u64()
        .unwrap();
    assert_eq!(
        request(&mut client, update, change(false, rev, &shell.session)).await,
        private
    );
    assert_eq!(sandbox.list(), json!([]));
    client.finish().await.unwrap();
    owner.quit().await.unwrap();
    wait("returned menu shell to exit", || !shell.alive()).await;
}

// A standalone executable keeps this test independent of accounts and network.
// The agent is an interactive PTY root. Startup must be a one-time event even
// when the desktop goes away while the agent is writing.
#[tokio::test]
async fn an_interactive_agent_tab_survives_handoff_and_replays_its_unattended_output_once() {
    use std::os::unix::fs::PermissionsExt;
    if !splitty_core::pty::testing::pty_available() {
        return;
    }
    let mut sandbox = Sandbox::new();
    let program = sandbox.home.path().join("codex");
    fs::write(
        &program,
        r#"#!/bin/sh
set -eu
[ "$#" -eq 0 ]
echo "$$ $SPLITTY_SESSION_ID" >> "$HOME/agent-started"
while [ ! -f "$HOME/owner-gone" ]; do sleep 0.05; done
printf 'finished-while-away-%s\r\n' "$$"
echo ready > "$HOME/agent-done"
while read -r line; do printf '%s\n' "$line"; done
"#,
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let (owner, mut client) = sandbox.start().await;
    let instance = client.ready().instance.clone();
    let shell = sandbox.create(&mut client, WORK).await;
    client
        .sender()
        .json(
            Kind::Text,
            &json!({
                "type":"mux.op","screenId":WORK,"op":{
                    "type":"new_agent_tab","paneId":WORK,"sourceSessionId":shell.session,
                    "newPaneId":"agent","launch":{"cli":"codex","expert":false}
                }
            }),
        )
        .unwrap();
    let start = sandbox.home.path().join("agent-started");
    wait("interactive agent launch", || {
        fs::read_to_string(&start).is_ok_and(|s| s.ends_with('\n'))
    })
    .await;
    let identity = fs::read_to_string(&start).unwrap();
    let (pid, session) = identity.trim().split_once(' ').unwrap();
    let agent = Shell {
        session: session.to_owned(),
        pid: Pid::from_raw(pid.parse().unwrap()),
    };
    let private = sandbox.create(&mut client, "private").await;
    sandbox.handoff(&mut client, &shell, "keep").await;
    client.finish().await.unwrap();
    owner.quit().await.unwrap();
    wait("desktop departure", || !private.alive()).await;
    fs::write(sandbox.home.path().join("owner-gone"), b"").unwrap();
    wait("unattended agent output", || {
        sandbox.home.path().join("agent-done").exists()
    })
    .await;
    sandbox.assert_work(&instance, &[shell, agent]);
    let second = sandbox.launch(&["desktop-handoff", "open"]).await.unwrap();
    let mut resumed = connect(&second).await;
    assert_eq!(resumed.ready().instance, instance);
    let restored = request(&mut resumed, "mux.screen", json!({"id":WORK})).await;
    assert_eq!(restored["panes"]["agent"]["sessionId"], session);
    let bytes = timeout(LIMIT, snapshot(&second, session))
        .await
        .expect("agent snapshot");
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!(
        text.matches(&format!("finished-while-away-{pid}")).count(),
        1,
        "{text:?}"
    );
    assert_eq!(fs::read_to_string(start).unwrap(), identity);
    let change = json!({"body":{"screen":WORK,"keep":false,"revision":restored["revision"],"session":session}});
    request(&mut resumed, "desktopHandoff.update", change).await;
    resumed.finish().await.unwrap();
    second.quit().await.unwrap();
    wait("returned agent and helper exit", || {
        !sandbox.control.as_ref().unwrap().exists()
    })
    .await;
}

// Only real concurrent launchers can prove that the private listener
// grants a single owner and that processes survive a broker shutdown.
#[tokio::test]
async fn ordinary_start_reclaims_the_whole_desktop_once_without_a_daemon() {
    if !splitty_core::pty::testing::pty_available() {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let mut sandbox = Sandbox::new();
    let open = ["desktop-handoff", "open"];
    let (owner, mut client) = sandbox.start().await;
    let instance = client.ready().instance.clone();
    let first = sandbox.create(&mut client, WORK).await;
    let second = sandbox.create(&mut client, "second").await;
    let private = sandbox.create(&mut client, "private").await;
    assert!(!sandbox.config.join("daemon.json").exists());
    sandbox.handoff(&mut client, &first, "keep").await;
    sandbox.handoff(&mut client, &second, "keep").await;

    // Launching again while the first desktop is open must not take it over.
    let other = sandbox.launch(&open).await.unwrap();
    let mut independent = connect(&other).await;
    assert_ne!(independent.ready().instance, instance);
    assert_eq!(
        request(&mut independent, "mux.status", json!({})).await["screens"],
        0
    );
    independent.finish().await.unwrap();
    other.quit().await.unwrap();

    sandbox.cli(&["daemon", "stop"]);
    client.finish().await.unwrap();
    owner.quit().await.unwrap();
    wait("private pane shutdown", || !private.alive()).await;
    // A deliberate fresh start skips even a desktop that is available now.
    // Both kept shells must still be there for the next ordinary launch.
    let another = sandbox.launch(&["desktop-handoff", "start"]).await.unwrap();
    let mut separate = connect(&another).await;
    assert_ne!(separate.ready().instance, instance);
    assert_eq!(
        request(&mut separate, "mux.status", json!({})).await["screens"],
        0
    );
    separate.finish().await.unwrap();
    another.quit().await.unwrap();
    // A previous crash may leave an unresponsive or dead socket first.
    let dir = sandbox.config.join("run/d").join("0".repeat(32));
    splitty_core::config::ensure_private_dir(&dir).unwrap();
    let socket = dir.join("s");
    let stalled = tokio::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let (a, b) = tokio::join!(sandbox.launch(&open), sandbox.launch(&open));
    let (a, b) = (a.unwrap(), b.unwrap());
    drop(stalled);
    let mut left = connect(&a).await;
    let mut right = connect(&b).await;
    assert_ne!(
        left.ready().instance == instance,
        right.ready().instance == instance
    );
    let (resumed, fresh) = if left.ready().instance == instance {
        (&mut left, &mut right)
    } else {
        (&mut right, &mut left)
    };
    assert_eq!(request(fresh, "mux.status", json!({})).await["screens"], 0);
    assert_eq!(
        request(resumed, "mux.status", json!({})).await["screens"],
        2
    );
    assert_eq!(
        request(resumed, "desktopHandoff.get", json!({})).await["screens"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    for shell in [&first, &second] {
        assert_eq!(
            sandbox.run(resumed, &shell.session, IDENTITY).await,
            format!(
                "{} {}",
                shell.pid,
                sandbox.control.as_ref().unwrap().display()
            )
        );
        sandbox.handoff(resumed, shell, "take").await;
    }
    assert!(!sandbox.config.join("daemon.json").exists());
    left.finish().await.unwrap();
    right.finish().await.unwrap();
    a.quit().await.unwrap();
    b.quit().await.unwrap();
    wait("ordinary closure after return", || {
        !first.alive() && !second.alive()
    })
    .await;
}

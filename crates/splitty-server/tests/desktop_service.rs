//! Smoke tests for the private service of a desktop app. Only separate
//! processes can show what survives the death of a launcher, and that the bridge
//! of a host and `splitty attach` find the Screens of an open app.
#![cfg(target_os = "linux")]

use nix::{
    fcntl::{fcntl, FcntlArg, FdFlag, OFlag},
    sys::signal::{kill, Signal},
    unistd::Pid,
};
use serde_json::{json, Value};
use splitty_remote::{
    bridge::NativeBridge,
    owner::{Connection, Owner},
};
use splitty_server::client_session::codec::decode_binary_frame;
use splitty_transport::{
    admission, negotiation,
    wire::{self, Kind},
};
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
const WORK: &str = "work";
const OPEN: [&str; 2] = ["desktop-handoff", "open"];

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
        let owner = self.launch(&OPEN).await.unwrap();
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

    /// What a login on this computer sees and does with `splitty attach`.
    async fn attach(&self, shell: &Shell) {
        let pty = nix::pty::openpty(None, None).unwrap();
        let mut master = File::from(pty.master);
        fcntl(master.as_raw_fd(), FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).unwrap();
        fcntl(master.as_raw_fd(), FcntlArg::F_SETFL(OFlag::O_NONBLOCK)).unwrap();
        let slave = File::from(pty.slave);
        let mut cmd = self.command(&["attach", &shell.session]);
        cmd.stdin(slave.try_clone().unwrap())
            .stdout(slave.try_clone().unwrap())
            .stderr(slave);
        let mut cli = tokio::process::Command::from(cmd)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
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
        wait("what the terminal shows", || expect("before-42")).await;
        input.write_all(b"echo from-attach-$$\r").unwrap();
        let answer = format!("from-attach-{}", shell.pid);
        wait("input reached the original shell", || expect(&answer)).await;
        input.write_all(b"\x1c").unwrap();
        let status = timeout(LIMIT, cli.wait())
            .await
            .expect("attach exit")
            .unwrap();
        assert!(status.success(), "attach: {status}");
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // A failed assertion must not leave the services behind.
        let desktops = fs::read_dir(self.config.join("run/d"))
            .into_iter()
            .flatten();
        let controls = desktops.flatten().map(|entry| entry.path().join("c"));
        for path in controls.filter(|path| path.exists()) {
            for screen in [WORK, "second", "late"] {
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
/// listener after the limit is restored. A fresh client alone could miss a
/// replaced socket.
async fn exhaust_listener(path: PathBuf, instance: &str) {
    let probe = UnixStream::connect(&path).await.unwrap();
    let limit = DescriptorLimit::exhaust(&probe);
    let mut pending = UnixStream::connect(&path).await.unwrap();
    assert_eq!(pending.peer_cred().unwrap().pid(), Some(limit.pid));
    let question = br#"{"op":"describe"}"#;
    pending
        .write_u32(question.len().try_into().unwrap())
        .await
        .unwrap();
    pending.write_all(question).await.unwrap();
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
    assert_eq!(reply["desktop"]["instance"], instance, "{reply}");
    assert_eq!(reply["desktop"]["screens"][0]["id"], WORK, "{reply}");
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
    let shell = sandbox.create(&mut client, WORK).await;
    let layout = request(&mut client, "mux.screen", json!({"id":WORK})).await;
    crash(&owner).await;
    drop(client);
    let socket = sandbox.config.join("run/d").join(&instance).join("s");
    exhaust_listener(socket, &instance).await;

    let second = sandbox.launch(&OPEN).await.unwrap();
    let mut resumed = connect(&second).await;
    assert_eq!(resumed.ready().instance, instance);
    let restored = request(&mut resumed, "mux.screen", json!({"id":WORK})).await;
    assert_eq!(restored["root"], layout["root"]);
    assert_eq!(restored["panes"][WORK]["sessionId"], shell.session);
    let control = sandbox.control.as_ref().unwrap();
    let identity = format!("{} {}", shell.pid, control.display());
    assert_eq!(
        sandbox.run(&mut resumed, &shell.session, IDENTITY).await,
        identity
    );
    assert!(!sandbox.config.join("daemon.json").exists());
    resumed.finish().await.unwrap();
    timeout(LIMIT, second.quit()).await.unwrap().unwrap();
    wait("the shell and the control socket to end", || {
        !shell.alive() && !control.exists()
    })
    .await;
}

// Only real concurrent launchers can prove that the private listener grants a
// single owner.
#[tokio::test]
async fn one_of_two_launches_at_once_takes_over_what_a_crash_has_left() {
    use std::os::unix::fs::PermissionsExt;
    if !splitty_core::pty::testing::pty_available() {
        return;
    }
    let mut sandbox = Sandbox::new();
    let (owner, mut client) = sandbox.start().await;
    let instance = client.ready().instance.clone();
    let shell = sandbox.create(&mut client, WORK).await;
    // Launching again while the first desktop is open must not take it over,
    // and neither does a deliberate fresh start later.
    for (args, is_lost) in [(OPEN, false), (["desktop-handoff", "start"], true)] {
        if is_lost {
            crash(&owner).await;
        }
        let other = sandbox.launch(&args).await.unwrap();
        let mut independent = connect(&other).await;
        assert_ne!(independent.ready().instance, instance);
        let status = request(&mut independent, "mux.status", json!({})).await;
        assert_eq!(status["screens"], 0);
        independent.finish().await.unwrap();
        other.quit().await.unwrap();
    }
    drop(client);
    // A previous crash may leave an unresponsive or dead socket first.
    let dir = sandbox.config.join("run/d").join("0".repeat(32));
    splitty_core::config::ensure_private_dir(&dir).unwrap();
    let socket = dir.join("s");
    let stalled = tokio::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let (a, b) = tokio::join!(sandbox.launch(&OPEN), sandbox.launch(&OPEN));
    let (a, b) = (a.unwrap(), b.unwrap());
    drop(stalled);
    let mut screens = Vec::new();
    for owner in [&a, &b] {
        let mut client = connect(owner).await;
        let status = request(&mut client, "mux.status", json!({})).await;
        let is_resumed = client.ready().instance == instance;
        screens.push((is_resumed, status["screens"].as_u64().unwrap()));
        if is_resumed {
            let found = sandbox.run(&mut client, &shell.session, IDENTITY).await;
            assert!(found.starts_with(&shell.pid.to_string()), "{found}");
        }
        client.finish().await.unwrap();
    }
    screens.sort_unstable();
    assert_eq!(screens, [(false, 0), (true, 1)]);
    for owner in [a, b] {
        timeout(LIMIT, owner.quit()).await.unwrap().unwrap();
    }
    wait("the shell to end", || !shell.alive()).await;
}

/// What SSH starts on the host for a client, to the daemon or to the open
/// desktop `instance`.
async fn bridge(sandbox: &Sandbox, desktop: Option<&str>) -> NativeBridge {
    let mut args = vec!["remote-bridge", "--transport", "native-v1"];
    if let Some(instance) = desktop {
        args.extend(["--desktop", instance, "--device", "my laptop"]);
    }
    let mut command = sandbox.command(&args);
    command.stdin(Stdio::piped());
    let assignment =
        admission::Assignment::new(admission::Backend::new(), admission::Domain::new());
    let expected = negotiation::Expected {
        instance: desktop,
        purpose: &wire::Purpose::Direct,
        mux_protocol: splitty_core::protocol::PROTOCOL_VERSION,
        preparation: Duration::from_secs(5),
    };
    let bridge = NativeBridge::spawn(command.into(), assignment, expected, |_| {});
    let mut bridge = bridge.await.unwrap();
    let welcome = told(&mut bridge, |message| message["type"].is_string()).await;
    assert_eq!(welcome["type"], "mux.welcome", "it comes first");
    let can = |what: &str| (welcome["capabilities"].as_array().unwrap()).contains(&json!(what));
    let has_agents = cfg!(feature = "wsl-agents");
    assert_eq!(can("agent-bridge-v1"), has_agents, "{welcome}");
    let has_hub = can("hub-host-decisions-v1");
    assert_eq!(has_hub, desktop.is_none(), "that of an app is its own");
    bridge
}

/// The next message from the host that `is_it`.
async fn told(bridge: &mut NativeBridge, is_it: impl Fn(&Value) -> bool) -> Value {
    timeout(LIMIT, async {
        loop {
            let message = bridge.recv().await.expect("a live bridge");
            if message.frame.kind == Kind::Text {
                let value: Value = message.frame.decode().unwrap();
                if is_it(&value) {
                    return value;
                }
            }
        }
    })
    .await
    .expect("a message that was waited for")
}

/// What the application is told of devices, once it `is_it`.
async fn devices(client: &mut Connection, is_it: impl Fn(&Value) -> bool) {
    timeout(LIMIT, async {
        loop {
            let message = client.recv().await.expect("a live application");
            if message.frame.kind == Kind::Text {
                let value: Value = message.frame.decode().unwrap();
                if value["type"] == "desktop.devices" && is_it(&value) {
                    return;
                }
            }
        }
    })
    .await
    .expect("the application is told");
}

// server-modes, Open Desktop On Other Devices. Everything that a computer does
// for a device with the Screens of its open app, without SSH and the client.
#[tokio::test]
async fn a_login_on_the_computer_uses_the_screens_of_the_open_app() {
    if !splitty_core::pty::testing::pty_available() {
        return;
    }
    let mut sandbox = Sandbox::new();
    let (owner, mut app) = sandbox.start().await;
    let instance = app.ready().instance.clone();
    let shell = sandbox.create(&mut app, WORK).await;
    let line = json!({"id":shell.session,"body":{"data":"echo before-$((40+2))\n"}});
    request(&mut app, "session.send", line).await;

    let handshake = || -> Value {
        serde_json::from_slice(&sandbox.cli(&["remote-handshake", "--json"])).unwrap()
    };
    let found = handshake();
    assert_eq!(found["daemon"]["running"], false, "it starts none");
    assert_eq!(found["desktops"].as_array().unwrap().len(), 1, "{found}");
    assert_eq!(found["desktops"][0]["instance"], instance);
    assert_eq!(found["desktops"][0]["screens"][0]["id"], WORK);

    let mut device = bridge(&sandbox, Some(&instance)).await;
    assert_eq!(device.ready().instance, instance);
    devices(&mut app, |told| {
        told["devices"][0]["name"] == "my laptop" && told["devices"][0]["sessions"] == json!([])
    })
    .await;
    let attach = json!({"type":"attach","id":shell.session});
    device.sender().json(Kind::Text, &attach).unwrap();
    devices(&mut app, |told| {
        told["devices"][0]["sessions"] == json!([shell.session])
    })
    .await;
    let input = json!({"type":"input","id":shell.session,"data":"echo from-afar\r"});
    device.sender().json(Kind::Text, &input).unwrap();
    let (mut shown, mut attached) = (Vec::new(), Value::Null);
    let answered = timeout(LIMIT, async {
        while !String::from_utf8_lossy(&shown).contains("\nfrom-afar") {
            let message = device.recv().await.expect("a live bridge");
            if message.frame.kind == Kind::Text {
                let value: Value = message.frame.decode().unwrap();
                if value["type"] == "attached" {
                    attached = value;
                }
            } else if message.frame.kind == Kind::Binary {
                let frame = message.frame.application().unwrap().1;
                let (id, output) = decode_binary_frame(frame).unwrap();
                assert_eq!(id, shell.session);
                shown.extend_from_slice(output);
            }
        }
    });
    let answered = answered.await;
    assert!(answered.is_ok(), "{:?}", String::from_utf8_lossy(&shown));
    assert!(String::from_utf8_lossy(&shown).contains("before-42"));
    // By its process the bridge finds the agent that runs in a terminal.
    assert_eq!(
        attached["shellPid"],
        json!(shell.pid.as_raw()),
        "{attached}"
    );
    let (transport, ended) = device.finish().await;
    transport.unwrap();
    // A bridge that still has output when the device leaves ends on the closed
    // pipe; any other failure is one.
    assert!(
        ended.status.unwrap().success()
            || ended.stderr.to_string().trim() == "Broken pipe (os error 32)",
        "{}",
        ended.stderr
    );
    devices(&mut app, |told| {
        told["devices"] == json!([]) && told["left"]["name"] == "my laptop"
    })
    .await;
    assert!(shell.alive());

    sandbox.attach(&shell).await;
    let off = json!({"body":{"remote":{"reachOpenScreens":false}}});
    request(&mut app, "home.update", off).await;
    assert_eq!(handshake()["desktops"], Value::Null);
    let closed = sandbox
        .command(&["attach", &shell.session])
        .output()
        .unwrap();
    assert!(!closed.status.success());
    assert!(shell.alive());
    app.finish().await.unwrap();
    timeout(LIMIT, owner.quit()).await.unwrap().unwrap();
}

// remote-hosts, Open Desktops Of A Host (The app is opened later). The bridge
// asks by itself, beside a daemon that knows nothing of it.
#[tokio::test]
async fn the_bridge_to_a_daemon_tells_when_an_app_opens_and_closes() {
    if !splitty_core::pty::testing::pty_available() {
        return;
    }
    let mut sandbox = Sandbox::new();
    sandbox.cli(&["daemon", "start"]);
    let mut host = bridge(&sandbox, None).await;
    let (owner, mut app) = sandbox.start().await;
    let instance = app.ready().instance.clone();
    let desktops = |message: &Value| message["type"] == "host.desktops";
    let open = told(&mut host, desktops).await;
    assert_eq!(open["desktops"][0]["instance"], instance, "{open}");
    sandbox.create(&mut app, WORK).await;
    let open = told(&mut host, |message| {
        desktops(message) && message["desktops"][0]["screens"] != json!([])
    });
    let open = open.await;
    assert_eq!(open["desktops"][0]["screens"][0]["name"], WORK, "{open}");
    app.finish().await.unwrap();
    timeout(LIMIT, owner.quit()).await.unwrap().unwrap();
    let closed = told(&mut host, desktops).await;
    assert_eq!(closed["desktops"], json!([]), "{closed}");
    host.finish().await.0.unwrap();
}

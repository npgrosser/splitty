//! The app's SSH client and its connector against an SSH server in this
//! process, which runs the commands it gets with `sh`.
#[path = "common/software.rs"]
mod software;

use russh::{
    keys::{self, ssh_key, PrivateKey},
    server::{self, Auth, ChannelOpenHandle, Msg, Session},
    Channel, ChannelId, ChannelMsg, MethodKind, MethodSet,
};
use software::{lock, Software, User};
use splitty_mobile::{
    connector::AppConnector,
    device_key::DeviceKey,
    lock::{Lock, Refusal},
    ssh::{Commands, Pins},
    store::Store,
};
use splitty_remote::{
    askpass::{self, Prompt},
    handshake::RunningDaemon,
    install::Server,
    ssh::{run_checked, CommandLine, ConnectionCause, SshError, SshTarget},
    tunnel::PortReservation,
};
use splitty_server::hub::Connector as _;
use splitty_transport::{admission, queue};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    process::Command,
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(10);

fn generate_host_key() -> PrivateKey {
    PrivateKey::random(&mut keys::key::safe_rng(), keys::Algorithm::Ed25519).unwrap()
}

/// The key of a device whose app starts for the first time.
fn device_key(keys: Software) -> Arc<DeviceKey> {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::new(directory.path().into());
    Arc::new(DeviceKey::open(Box::new(keys), Arc::new(store), lock()))
}

/// What the host accepts besides what it is asked.
#[derive(Clone, Default)]
struct Logins {
    key: Option<ssh_key::PublicKey>,
    password: Option<&'static str>,
    /// The answers to `Password:` and `Code:`.
    code: Option<[&'static str; 2]>,
}

struct Host {
    target: SshTarget,
    state: Arc<State>,
    accept: tokio::task::JoinHandle<()>,
}

struct State {
    logins: Logins,
    /// Every login the host was offered, in order.
    offered: Mutex<Vec<String>>,
    /// The commands it was asked to run.
    lines: Mutex<Vec<String>>,
    /// One per connection that logged in.
    sessions: Mutex<Vec<server::Handle>>,
    /// Stops the sockets, as a lost network does.
    sockets: Mutex<Vec<tokio::task::AbortHandle>>,
}

impl Host {
    async fn start(host_key: &PrivateKey, logins: Logins) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        Self::serve(listener, port, host_key, logins)
    }

    fn serve(listener: TcpListener, port: u16, host_key: &PrivateKey, logins: Logins) -> Self {
        let mut config = server::Config::default();
        config.keys = vec![host_key.clone()];
        config.auth_rejection_time = Duration::ZERO;
        config.auth_rejection_time_initial = Some(Duration::ZERO);
        let config = Arc::new(config);
        let state = Arc::new(State {
            logins,
            offered: Mutex::default(),
            lines: Mutex::default(),
            sessions: Mutex::default(),
            sockets: Mutex::default(),
        });
        let shared = state.clone();
        let accept = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let peer = Peer {
                    state: shared.clone(),
                    channels: HashMap::new(),
                };
                let config = config.clone();
                let socket = tokio::spawn(async move {
                    if let Ok(session) = server::run_stream(config, socket, peer).await {
                        let _ = session.await;
                    }
                });
                let mut sockets = shared.sockets.lock().unwrap();
                sockets.push(socket.abort_handle());
            }
        });
        Self {
            target: SshTarget::parse(&format!("me@127.0.0.1:{port}")).unwrap(),
            state,
            accept,
        }
    }

    fn offered(&self) -> Vec<String> {
        self.state.offered.lock().unwrap().clone()
    }

    fn connections(&self) -> usize {
        self.state.sessions.lock().unwrap().len()
    }

    /// Ends every connection, as `sshd` going away does.
    async fn hang_up(&self) {
        let sessions = self.state.sessions.lock().unwrap().clone();
        for session in sessions {
            let _ = session
                .disconnect(
                    russh::Disconnect::ByApplication,
                    String::new(),
                    String::new(),
                )
                .await;
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.accept.abort();
        for socket in self.state.sockets.lock().unwrap().iter() {
            socket.abort();
        }
    }
}

struct Peer {
    state: Arc<State>,
    channels: HashMap<ChannelId, Channel<Msg>>,
}

impl Peer {
    fn offer(&self, what: String) {
        self.state.offered.lock().unwrap().push(what);
    }

    fn refuse(&self) -> Auth {
        let logins = &self.state.logins;
        let mut methods = MethodSet::empty();
        methods.push(MethodKind::PublicKey);
        if logins.password.is_some() {
            methods.push(MethodKind::Password);
        }
        if logins.code.is_some() {
            methods.push(MethodKind::KeyboardInteractive);
        }
        Auth::Reject {
            proceed_with_methods: Some(methods),
            partial_success: false,
        }
    }
}

impl server::Handler for Peer {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        self.offer(format!("key of {user}"));
        let accepted = self.state.logins.key.as_ref();
        Ok(
            if accepted.is_some_and(|known| known.key_data() == key.public_key.key_data()) {
                Auth::Accept
            } else {
                self.refuse()
            },
        )
    }

    async fn auth_password(&mut self, _: &str, password: &str) -> Result<Auth, Self::Error> {
        self.offer(format!("password {password}"));
        Ok(if self.state.logins.password == Some(password) {
            Auth::Accept
        } else {
            self.refuse()
        })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _: &str,
        _: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        let Some(expected) = self.state.logins.code else {
            return Ok(self.refuse());
        };
        let Some(response) = response else {
            return Ok(Auth::Partial {
                name: Cow::Borrowed(""),
                instructions: Cow::Borrowed(""),
                prompts: Cow::Owned(vec![("Password:".into(), false), ("Code:".into(), true)]),
            });
        };
        let answers: Vec<String> = response
            .map(|answer| String::from_utf8_lossy(&answer).into_owned())
            .collect();
        self.offer(format!("answers {}", answers.join(" ")));
        Ok(if answers == expected {
            Auth::Accept
        } else {
            self.refuse()
        })
    }

    async fn auth_succeeded(&mut self, session: &mut Session) -> Result<(), Self::Error> {
        self.state.sessions.lock().unwrap().push(session.handle());
        Ok(())
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        assert_eq!(host, "localhost");
        if let Ok(mut socket) = tokio::net::TcpStream::connect(("127.0.0.1", port as u16)).await {
            reply.accept().await;
            let mut stream = channel.into_stream();
            tokio::spawn(async move {
                let _ = tokio::io::copy_bidirectional(&mut socket, &mut stream).await;
            });
        }
        Ok(())
    }

    async fn exec_request(
        &mut self,
        id: ChannelId,
        line: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let channel = self.channels.remove(&id).expect("an open channel");
        let line = String::from_utf8(line.to_vec()).unwrap();
        self.state.lines.lock().unwrap().push(line.clone());
        session.channel_success(id)?;
        tokio::spawn(run(line, id, channel, session.handle()));
        Ok(())
    }
}

/// `sshd` with a command: its streams over the channel, its end as the status.
async fn run(line: String, id: ChannelId, channel: Channel<Msg>, handle: server::Handle) {
    let mut child = Command::new("sh")
        .arg("-c")
        // One process, so that ending it ends the command.
        .arg(format!("exec {line}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let (mut stdin, mut stdout, mut stderr) = (
        child.stdin.take(),
        child.stdout.take().unwrap(),
        child.stderr.take().unwrap(),
    );
    let (mut read, write) = channel.split();
    let input = async {
        while let Some(message) = read.wait().await {
            match message {
                ChannelMsg::Data { data } => {
                    if let Some(stdin) = &mut stdin {
                        let _ = stdin.write_all(&data).await;
                    }
                }
                ChannelMsg::Eof => stdin = None,
                _ => {}
            }
        }
    };
    let output = async {
        let (mut out, mut err) = (write.make_writer(), write.make_writer_ext(Some(1)));
        let _ = tokio::join!(
            tokio::io::copy(&mut stdout, &mut out),
            tokio::io::copy(&mut stderr, &mut err)
        );
        child.wait().await.unwrap().code().unwrap_or(255) as u32
    };
    tokio::select! {
        // The client closed the channel, which ends the command.
        () = input => {}
        code = output => {
            let _ = handle.exit_status_request(id, code).await;
            let _ = handle.eof(id).await;
            let _ = handle.close(id).await;
        }
    }
}

#[derive(Default)]
struct Memory(Mutex<BTreeMap<String, String>>);
impl Pins for Memory {
    fn pinned(&self, address: &str) -> std::io::Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(address).cloned())
    }
    fn pin(&self, address: &str, fingerprint: &str) -> std::io::Result<()> {
        (self.0.lock().unwrap()).insert(address.into(), fingerprint.into());
        Ok(())
    }
}

struct App {
    connector: AppConnector,
    pins: Arc<Memory>,
    public: ssh_key::PublicKey,
}

impl App {
    fn new() -> Self {
        let key = device_key(Software::default());
        let public = key.public().unwrap();
        let pins = Arc::new(Memory::default());
        Self {
            connector: AppConnector::new(key, pins.clone()),
            pins,
            public,
        }
    }

    /// An app that confirmed the host's key and whose key the host accepts.
    async fn known() -> (Self, Host) {
        let app = Self::new();
        let host_key = generate_host_key();
        let logins = Logins {
            key: Some(app.public.clone()),
            ..Logins::default()
        };
        let host = Host::start(&host_key, logins).await;
        app.trust(&host, &host_key);
        (app, host)
    }

    fn trust(&self, host: &Host, key: &PrivateKey) {
        let fingerprint = key.public_key().fingerprint(keys::HashAlg::Sha256);
        let address = host.target.as_str().trim_start_matches("me@");
        self.pins.pin(address, &fingerprint.to_string()).unwrap();
    }

    async fn run(&self, host: &Host, script: &str) -> Result<(String, String), SshError> {
        let context = queue::Context::default();
        let commands: Commands<'_> = self.connector.commands(&host.target, &context).await?;
        let line = CommandLine::new("sh").word("-c").value(script);
        let output = run_checked(&commands, &line, None).await?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        Ok((text(&output.stdout), text(&output.stderr)))
    }

    /// Runs `true` in the background, while the test answers questions.
    fn connect(
        self: &Arc<Self>,
        host: &Arc<Host>,
    ) -> tokio::task::JoinHandle<Result<(), SshError>> {
        let (app, host) = (self.clone(), host.clone());
        tokio::spawn(async move { app.run(&host, "true").await.map(drop) })
    }
}

/// The question about `host` once it is asked.
async fn question(host: &Host) -> Prompt {
    let mut feed = askpass::changes();
    timeout(WAIT, async {
        loop {
            let asked = askpass::prompts();
            if let Some(prompt) = asked
                .into_iter()
                .find(|prompt| prompt.target == host.target.as_str())
            {
                return prompt;
            }
            feed.changed().await.unwrap();
        }
    })
    .await
    .expect("a question")
}

fn cause(error: SshError) -> ConnectionCause {
    match error {
        SshError::Connection(error) => error.cause,
        error => panic!("no connection failure: {error}"),
    }
}

#[tokio::test]
async fn commands_share_one_connection_and_keep_their_output_and_status() {
    let (app, host) = App::known().await;
    let (out, err) = app.run(&host, "echo out; echo err >&2").await.unwrap();
    assert_eq!((out.as_str(), err.as_str()), ("out\n", "err"));
    let failed = app.run(&host, "echo reason >&2; exit 3").await.unwrap_err();
    assert!(
        matches!(&failed, SshError::Failed { status: Some(3), stderr, .. } if stderr == "reason")
    );
    let missing = app.run(&host, "exit 127").await.unwrap_err();
    assert!(matches!(missing, SshError::NotFound { .. }));
    assert_eq!(host.connections(), 1);
    assert_eq!(host.offered(), ["key of me"], "one login for all of them");
}

#[tokio::test]
async fn a_command_reads_its_whole_input() {
    use splitty_remote::ssh::Executor as _;
    let (app, host) = App::known().await;
    let context = queue::Context::default();
    let commands = app
        .connector
        .commands(&host.target, &context)
        .await
        .unwrap();
    let input = vec![7; 3 * 1024 * 1024];
    let line = CommandLine::new("wc").word("-c");
    let output = commands.run(&line, Some(input)).await.unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "3145728");
    // More than an answer may hold is an error, not a cut answer.
    let line = CommandLine::new("sh")
        .word("-c")
        .value("head -c 2000000 /dev/zero");
    assert!(commands.run(&line, None).await.is_err());
    drop(output);
    assert_eq!(context.budget.used(), 0);
}

#[tokio::test]
async fn streams_of_one_connection_end_by_themselves_and_together() {
    let (app, host) = App::known().await;
    let connection = app.connector.connection(&host.target).await.unwrap();
    let cat = CommandLine::new("cat");
    let mut first = connection.command(&cat).await.unwrap();
    let mut second = connection.command(&cat).await.unwrap();
    for stream in [&mut first, &mut second] {
        stream.input.write_all(b"hello").await.unwrap();
        let mut answer = [0; 5];
        stream.output.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"hello");
    }
    // Closing the input of one ends that command alone.
    drop(first.input);
    let (status, _) = timeout(WAIT, first.ended).await.unwrap();
    assert!(status.unwrap().success());
    second.input.write_all(b"still").await.unwrap();
    let mut answer = [0; 5];
    second.output.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"still");
    // A lost connection ends the rest without a status.
    let third = connection.command(&cat).await.unwrap();
    host.hang_up().await;
    for stream in [second, third] {
        let (status, _) = timeout(WAIT, stream.ended).await.unwrap();
        assert!(status.is_err());
    }
    // The next use opens another connection.
    assert_eq!(app.run(&host, "echo again").await.unwrap().0, "again\n");
    assert_eq!(host.connections(), 2);
}

#[tokio::test]
async fn a_connection_ends_with_its_last_user() {
    let (app, host) = App::known().await;
    let key = device_key(Software::default());
    let logins = Logins {
        key: key.public(),
        ..Logins::default()
    };
    let host_key = generate_host_key();
    let other = Host::start(&host_key, logins).await;
    app.trust(&other, &host_key);
    drop(host);
    let linger = Duration::from_millis(100);
    let connector = AppConnector::lingering(key, app.pins.clone(), linger);
    let connection = connector.connection(&other.target).await.unwrap();
    let mut stream = connection.command(&CommandLine::new("cat")).await.unwrap();
    drop(connection);
    tokio::time::sleep(3 * linger).await;
    let socket = other.state.sockets.lock().unwrap()[0].clone();
    assert!(!socket.is_finished(), "a running command holds it");
    stream.input.write_all(b"on").await.unwrap();
    let mut answer = [0; 2];
    stream.output.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"on");
    drop(stream);
    let ended = async {
        while !socket.is_finished() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(WAIT, ended).await.expect("the connection ended");
}

#[tokio::test]
async fn an_abandoned_attempt_withdraws_its_question() {
    let app = Arc::new(App::new());
    let host_key = generate_host_key();
    let host = Arc::new(Host::start(&host_key, Logins::default()).await);
    let connecting = app.connect(&host);
    let asked = question(&host).await;
    connecting.abort();
    let withdrawn = async {
        while askpass::prompts()
            .iter()
            .any(|prompt| prompt.id == asked.id)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(WAIT, withdrawn).await.expect("no question is left");
    assert!(!askpass::respond(&asked.id, Some("yes".into())));
    assert!(app.pins.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_abandoned_command_is_ended_on_the_host() {
    let (app, host) = App::known().await;
    let directory = tempfile::tempdir().unwrap();
    let pid = directory.path().join("pid");
    let script = format!("echo $$ > {}; exec sleep 60", pid.display());
    assert!(timeout(Duration::from_millis(500), app.run(&host, &script))
        .await
        .is_err());
    let pid = std::fs::read_to_string(pid).expect("the command ran");
    let gone = async {
        // A killed child may wait for its parent as a zombie.
        let stat = format!("/proc/{}/stat", pid.trim());
        while std::fs::read_to_string(&stat).is_ok_and(|stat| !stat.contains(") Z ")) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(WAIT, gone).await.expect("the command ended");
}

#[tokio::test]
async fn a_new_host_key_is_confirmed_once() {
    let app = Arc::new(App::new());
    let host_key = generate_host_key();
    let logins = Logins {
        key: Some(app.public.clone()),
        ..Logins::default()
    };
    let host = Arc::new(Host::start(&host_key, logins).await);
    let connecting = app.connect(&host);
    let asked = question(&host).await;
    let fingerprint = (host_key.public_key()).fingerprint(keys::HashAlg::Sha256);
    assert!(asked.confirm);
    assert!(asked.prompt.contains(&fingerprint.to_string()));
    assert!(host.offered().is_empty(), "nothing before the confirmation");
    assert!(askpass::respond(&asked.id, Some("yes".into())));
    connecting.await.unwrap().unwrap();
    // Another connector with the same pins asks nothing.
    let later = AppConnector::new(device_key(Software::default()), app.pins.clone());
    let refused = later.connection(&host.target).await.err().unwrap();
    assert_eq!(refused.cause, ConnectionCause::Authentication);
}

#[tokio::test]
async fn a_rejected_or_changed_host_key_gets_no_login() {
    let app = Arc::new(App::new());
    let host_key = generate_host_key();
    let logins = Logins {
        key: Some(app.public.clone()),
        password: Some("secret"),
        ..Logins::default()
    };
    let host = Arc::new(Host::start(&host_key, logins).await);
    let connecting = app.connect(&host);
    let asked = question(&host).await;
    assert!(askpass::respond(&asked.id, None));
    let error = connecting.await.unwrap().unwrap_err();
    assert_eq!(cause(error), ConnectionCause::HostKey);
    assert!(app.pins.0.lock().unwrap().is_empty());

    app.trust(&host, &generate_host_key());
    let error = app.run(&host, "true").await.unwrap_err();
    assert!(error.to_string().contains("changed"), "{error}");
    assert_eq!(cause(error), ConnectionCause::HostKey);
    assert!(host.offered().is_empty(), "{:?}", host.offered());
}

#[tokio::test]
async fn a_password_follows_a_refused_key_and_is_not_kept() {
    let app = Arc::new(App::new());
    let host_key = generate_host_key();
    let logins = Logins {
        password: Some("secret"),
        ..Logins::default()
    };
    let host = Arc::new(Host::start(&host_key, logins).await);
    app.trust(&host, &host_key);
    let connecting = app.connect(&host);
    let asked = question(&host).await;
    assert!(!asked.confirm && asked.prompt.ends_with("password:"));
    assert!(askpass::respond(&asked.id, Some("wrong".into())));
    let again = loop {
        let next = question(&host).await;
        if next.id != asked.id {
            break next;
        }
    };
    assert!(again.prompt.contains("not accepted"), "{}", again.prompt);
    assert!(askpass::respond(&again.id, Some("secret".into())));
    connecting.await.unwrap().unwrap();
    assert_eq!(
        host.offered(),
        ["key of me", "password wrong", "password secret"]
    );
    // A second command of the same connection asks nothing.
    app.run(&host, "true").await.unwrap();
    assert_eq!(host.offered().len(), 3);
    // Another connection asks again, and without an answer it ends.
    host.hang_up().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let connecting = app.connect(&host);
    let asked = question(&host).await;
    assert!(askpass::respond(&asked.id, None));
    let error = connecting.await.unwrap().unwrap_err();
    assert!(error.hint().unwrap().contains("authorized_keys of me"));
    assert_eq!(cause(error), ConnectionCause::Authentication);
}

#[tokio::test]
async fn a_device_without_a_key_is_asked_for_a_password_at_once() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::new(directory.path().into()));
    store.remember_key("the key of before");
    let key = Arc::new(DeviceKey::open(Box::<Software>::default(), store, lock()));
    assert!(key.missing().is_some());
    let mut app = App::new();
    app.connector = AppConnector::new(key, app.pins.clone());
    let app = Arc::new(app);
    let host_key = generate_host_key();
    let logins = Logins {
        password: Some("secret"),
        ..Logins::default()
    };
    let host = Arc::new(Host::start(&host_key, logins).await);
    app.trust(&host, &host_key);
    let connecting = app.connect(&host);
    let asked = question(&host).await;
    assert!(askpass::respond(&asked.id, Some("secret".into())));
    connecting.await.unwrap().unwrap();
    assert_eq!(host.offered(), ["password secret"]);
}

#[tokio::test]
async fn a_key_store_that_does_not_sign_ends_the_attempt() {
    let keys = Software {
        broken: true,
        ..Software::default()
    };
    let key = device_key(keys);
    let mut app = App::new();
    app.public = key.public().unwrap();
    app.connector = AppConnector::new(key, app.pins.clone());
    let host_key = generate_host_key();
    let logins = Logins {
        key: Some(app.public.clone()),
        ..Logins::default()
    };
    let host = Host::start(&host_key, logins).await;
    app.trust(&host, &host_key);
    let error = app.run(&host, "true").await.unwrap_err();
    let message = error.to_string();
    assert!(message.contains("the key store is in trouble"), "{message}");
    assert_eq!(cause(error), ConnectionCause::Authentication);
    assert!(host.offered().is_empty(), "{:?}", host.offered());
}

/// Each login that the key store refuses without the user asks once, and only
/// while the app is open.
#[tokio::test]
async fn a_key_that_needs_the_user_asks_before_the_login() {
    let locked = Arc::new(AtomicBool::new(true));
    // Popped from the end: the app's own lock, then two refused logins.
    let answers = vec![Err(Refusal::Interrupted), Err(Refusal::Declined), Ok(())];
    let user = User {
        answers: answers.into(),
        locked: locked.clone(),
    };
    let lock = Lock::new(Box::new(user), Duration::default);
    let keys = Software {
        locked: Some(locked.clone()),
        ..Software::default()
    };
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::new(directory.path().into()));
    let key = Arc::new(DeviceKey::open(Box::new(keys), store, lock.clone()));
    let mut app = App::new();
    app.public = key.public().unwrap();
    app.connector = AppConnector::lingering(key, app.pins.clone(), Duration::ZERO);
    let app = Arc::new(app);
    let host_key = generate_host_key();
    let logins = Logins {
        key: Some(app.public.clone()),
        ..Logins::default()
    };
    let host = Arc::new(Host::start(&host_key, logins).await);
    app.trust(&host, &host_key);

    // A login in a locked app waits, and the answer to the lock serves it too.
    let connecting = app.connect(&host);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!connecting.is_finished() && host.offered().is_empty());
    lock.confirm().await.unwrap();
    connecting.await.unwrap().unwrap();
    assert_eq!(host.offered(), ["key of me"]);

    for cause_of_refusal in [
        ConnectionCause::Authentication,
        // Tried again without the user, who declined nothing.
        ConnectionCause::Unreachable,
    ] {
        host.hang_up().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        locked.store(true, Ordering::SeqCst);
        let error = app.run(&host, "true").await.unwrap_err();
        assert_eq!(cause(error), cause_of_refusal);
        assert_eq!(host.offered().len(), 1, "no login without the user");
    }
    app.run(&host, "true").await.unwrap();
    assert_eq!(host.offered().len(), 2);

    // The key still signs, but nobody is there to log in for.
    lock.left();
    host.hang_up().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    // The hub cancels an attempt and waits for its end.
    let context = Arc::new(queue::Context::default());
    let cancelled = tokio::spawn({
        let (app, host, context) = (app.clone(), host.clone(), context.clone());
        async move {
            let commands = app.connector.commands(&host.target, &context).await;
            commands.map(drop)
        }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!cancelled.is_finished());
    context.close();
    let error = timeout(WAIT, cancelled).await.unwrap().unwrap();
    assert_eq!(cause(error.unwrap_err()), ConnectionCause::Unreachable);
    let connecting = app.connect(&host);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!connecting.is_finished());
    assert_eq!(host.offered().len(), 2, "no login while the app is away");
    lock.returned();
    connecting.await.unwrap().unwrap();
    assert_eq!(host.offered().len(), 3);
}

#[tokio::test]
async fn a_one_time_code_is_asked_for_prompt_by_prompt() {
    let app = Arc::new(App::new());
    let host_key = generate_host_key();
    let logins = Logins {
        code: Some(["secret", "123456"]),
        ..Logins::default()
    };
    let host = Arc::new(Host::start(&host_key, logins).await);
    app.trust(&host, &host_key);
    let connecting = app.connect(&host);
    for (prompt, answer) in [("Password:", "secret"), ("Code:", "123456")] {
        let asked = loop {
            let next = question(&host).await;
            if next.prompt.ends_with(prompt) {
                break next;
            }
            tokio::task::yield_now().await;
        };
        assert!(askpass::respond(&asked.id, Some(answer.into())));
    }
    connecting.await.unwrap().unwrap();
    assert_eq!(host.offered(), ["key of me", "answers secret 123456"]);
}

#[tokio::test]
async fn a_host_opens_nothing_towards_the_app() {
    let (app, host) = App::known().await;
    let connection = app.connector.connection(&host.target).await.unwrap();
    let mut stream = connection.command(&CommandLine::new("cat")).await.unwrap();
    let session = host.state.sessions.lock().unwrap()[0].clone();
    assert!(session.channel_open_agent().await.is_err());
    assert!(session.channel_open_session().await.is_err());
    assert!(session.channel_open_x11("127.0.0.1", 1).await.is_err());
    assert!(session
        .channel_open_forwarded_tcpip("localhost", 80, "127.0.0.1", 1)
        .await
        .is_err());
    stream.input.write_all(b"on").await.unwrap();
    let mut answer = [0; 2];
    stream.output.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"on");
}

#[tokio::test]
async fn a_forward_carries_connections_until_it_is_stopped() {
    let (app, host) = App::known().await;
    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let remote = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = echo.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = socket.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    // A forward asks nobody for a login: the hub would do so again and again.
    let reservation = PortReservation::acquire().unwrap();
    let refused = (app.connector)
        .forward(&host.target, reservation, remote)
        .await;
    assert!(refused.is_err() && host.offered().is_empty());
    assert!(app.connector.may_listen("127.0.0.1".parse().unwrap()));
    assert!(app.connector.may_listen("::1".parse().unwrap()));
    for network in ["0.0.0.0", "::", "192.168.1.5"] {
        assert!(!app.connector.may_listen(network.parse().unwrap()));
    }

    app.run(&host, "true").await.unwrap();
    let reservation = PortReservation::acquire().unwrap();
    let local = reservation.port();
    let mut forward = (app.connector)
        .forward(&host.target, reservation, remote)
        .await
        .unwrap();
    for _ in 0..2 {
        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", local))
            .await
            .unwrap();
        client.write_all(b"ping").await.unwrap();
        let mut answer = [0; 4];
        timeout(WAIT, client.read_exact(&mut answer))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&answer, b"ping");
    }
    forward.stop().await;
    assert!(
        PortReservation::acquire_port(local).is_ok(),
        "the port is free"
    );

    let reservation = PortReservation::acquire().unwrap();
    let mut forward = (app.connector)
        .forward(&host.target, reservation, remote)
        .await
        .unwrap();
    host.hang_up().await;
    let reason = timeout(WAIT, forward.ended()).await.unwrap();
    assert!(reason.contains("connection"), "{reason}");
}

/// remote-screens, Screens Of An Open Desktop.
#[tokio::test]
async fn an_app_that_is_open_on_a_host_is_reached_over_the_login_of_the_host() {
    let (app, host) = App::known().await;
    app.run(&host, "true").await.unwrap();
    // It ends at once. What counts is how it was asked for.
    let server = Server::Installed {
        path: "false".into(),
        config_dir: None,
    };
    let instance = "d".repeat(32);
    let daemon = RunningDaemon {
        pid: 7,
        instance: Some(instance.clone()),
        transport_version: None,
        legacy: false,
        legacy_migration: None,
        version: "0.8.0".into(),
        protocol: 1,
        started_at: String::new(),
        keeps_sessions: false,
        started: false,
    };
    let desktop = host.target.with_desktop(&instance).unwrap();
    for (target, rest) in [
        (
            &desktop,
            format!(" --desktop '{instance}' --device 'Phone'"),
        ),
        (&host.target, String::new()),
    ] {
        let admission = admission::Admission::global();
        let assignment =
            admission::Assignment::new(admission::Backend::new(), admission::Domain::new());
        let capacity = (
            admission.carrier().unwrap(),
            admission.begin(assignment).unwrap(),
        );
        let context = queue::Context::default();
        let bridge = app
            .connector
            .bridge(target, &server, &daemon, capacity, &context);
        assert!(timeout(WAIT, bridge).await.unwrap().is_err());
        let asked = host.state.lines.lock().unwrap().pop().unwrap();
        let line = format!("'false' remote-bridge --transport native-v1{rest}");
        assert_eq!(asked, line);
    }
    assert_eq!(host.connections(), 1, "the user logs in once");
}

#[tokio::test]
async fn nothing_of_the_device_is_shared_with_a_host() {
    let (app, _host) = App::known().await;
    let error = app.connector.reserve_share(8080).await.err().unwrap();
    assert!(error.unsupported_environment());
}

//! SSH inside the app: a phone has no `ssh` program to start.
//!
//! One connection per host carries every command and stream to it, each in a
//! channel of its own. The host key is checked before anything of the user's
//! is sent. Everything a host asks for by itself (forwarded connections, an
//! agent, X11, a session) is refused, which is the library's default.
use crate::{
    device_key::{DeviceKey, LoginSigner, Unusable},
    lock::Refusal,
};
use russh::{
    client::{self, AuthResult, KeyboardInteractiveAuthResponse},
    keys::{HashAlg, PublicKeyOrCertificate},
    ChannelMsg, ChannelWriteHalf, MethodKind, MethodSet,
};
use splitty_remote::{
    askpass,
    bridge::CommandStreams,
    ssh::{
        exit_status, CapturedOutput, CommandLine, ConnectionCause, ConnectionError, Executor,
        SshTarget,
    },
};
use splitty_transport::{budget::ConnectionBudget, queue};
use std::{
    future::Future,
    io,
    pin::Pin,
    process::Output,
    sync::{Arc, Mutex, OnceLock},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    runtime::Runtime,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long the host may take to judge one credential.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(30);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
/// An install carries the server; `PREPARE_TIMEOUT` of the hub is above it.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(8 * 60);
/// What one setup command may answer.
const MAX_OUTPUT: u64 = 1024 * 1024;
/// The end of a command's error output that is kept.
const MAX_STDERR: usize = 8 * 1024;
/// Output of a command that waits for its reader.
const PIPE: usize = 64 * 1024;
/// How often a wrong password may be corrected before the attempt ends.
const PASSWORD_TRIES: usize = 3;

/// Runs the SSH connections. A connection serves whoever asks for the host, so
/// it lives on no runtime of theirs.
fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("splitty-ssh")
            .enable_all()
            .build()
            .expect("runtime")
    })
}

/// Runs `work` where the SSH connections live. Dropping the result ends it.
pub async fn on_runtime<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
) -> io::Result<T> {
    on_runtime_until(std::future::pending(), work).await
}

/// Like [`on_runtime`], until `cancelled` resolves: then it returns once `work`
/// has ended.
pub async fn on_runtime_until<T: Send + 'static>(
    cancelled: impl Future<Output = ()>,
    work: impl Future<Output = T> + Send + 'static,
) -> io::Result<T> {
    let mut task = runtime().spawn(work);
    let _abort = AbortOnDrop(task.abort_handle());
    tokio::select! {
        biased;
        () = cancelled => {
            task.abort();
            let _ = task.await;
            Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"))
        }
        done = &mut task => done.map_err(io::Error::other),
    }
}

struct AbortOnDrop(tokio::task::AbortHandle);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Where the app keeps the confirmed host keys, as fingerprints per address
/// and port.
pub trait Pins: Send + Sync {
    /// `None` for a host that was never confirmed. Pins that cannot be read
    /// are an error: such a host would pass for a new one.
    fn pinned(&self, address: &str) -> io::Result<Option<String>>;
    fn pin(&self, address: &str, fingerprint: &str) -> io::Result<()>;
}

/// Where to log in, from the target the user entered.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Destination {
    user: String,
    host: String,
    port: u16,
}

impl Destination {
    fn new(target: &SshTarget) -> Result<Self, ConnectionError> {
        let destination = target.destination();
        let Some((user, host)) = destination.rsplit_once('@') else {
            return Err(ConnectionError {
                cause: ConnectionCause::Authentication,
                message: format!("{} names no user", target.as_str()),
                hint: Some("Enter the host as user@host or user@host:port.".into()),
            });
        };
        let port = target.port().map_or(Ok(22), str::parse);
        Ok(Self {
            user: user.into(),
            host: host.into(),
            port: port.map_err(|_| unreachable(target.as_str(), "the port is no number"))?,
        })
    }

    /// Host keys are pinned per address and port.
    fn address(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

fn unreachable(host: &str, reason: impl std::fmt::Display) -> ConnectionError {
    ConnectionError {
        cause: ConnectionCause::Unreachable,
        message: format!("{host} cannot be reached: {reason}"),
        hint: None,
    }
}

fn not_pinned(host: &str, what: &str, error: io::Error) -> ConnectionError {
    ConnectionError {
        cause: ConnectionCause::HostKey,
        message: format!(
            "The confirmed key of {host} cannot {what} on this device ({error}). Nothing was sent."
        ),
        hint: None,
    }
}

fn unusable(host: &str, error: Unusable) -> ConnectionError {
    let (cause, reason) = match error {
        // Nobody declined, so the client tries again by itself.
        Unusable::Refused(refusal @ Refusal::Interrupted) => {
            (ConnectionCause::Unreachable, refusal.to_string())
        }
        Unusable::Refused(refusal) => (ConnectionCause::Authentication, refusal.to_string()),
        Unusable::Broken(reason) => (ConnectionCause::Authentication, reason),
    };
    ConnectionError {
        cause,
        message: format!("This device's key was not used for {host}: {reason}"),
        hint: None,
    }
}

struct Verifier {
    expected: Option<String>,
    /// The kind and the fingerprint of the key the host presented.
    presented: Arc<Mutex<Option<(String, String)>>>,
}

impl client::Handler for Verifier {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // Host certificates need a trusted authority, which the app has none of.
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            return Ok(false);
        };
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let known = self.expected.as_ref() == Some(&fingerprint);
        *self.presented.lock().expect("host key") =
            Some((key.algorithm().to_string(), fingerprint));
        Ok(known)
    }
}

/// A connection the host accepted a login on.
pub struct Connection {
    handle: client::Handle<Verifier>,
}

impl Connection {
    /// Connects and logs in as `target` says. Unknown host keys and passwords
    /// are asked for through the local service's questions.
    pub async fn open(
        target: &SshTarget,
        key: Arc<DeviceKey>,
        pins: &dyn Pins,
    ) -> Result<Self, ConnectionError> {
        let destination = Destination::new(target)?;
        let address = destination.address();
        key.available().await;
        let unread = |error| not_pinned(&address, "be read", error);
        let mut expected = pins.pinned(&address).map_err(unread)?;
        loop {
            match Self::reach(&destination, expected.clone()).await? {
                Reached::Host(handle) => {
                    let mut connection = Self { handle };
                    connection.log_in(target, &destination, key).await?;
                    return Ok(connection);
                }
                // Refused before any authentication. A key that differs from
                // the confirmed one is never offered for confirmation.
                Reached::Key(algorithm, fingerprint) => {
                    if let Some(expected) = expected {
                        return Err(ConnectionError {
                            cause: ConnectionCause::HostKey,
                            message: format!(
                                "The key of {address} changed. It is now {fingerprint}; {expected} was confirmed. Nothing was sent."
                            ),
                            hint: Some(
                                "Someone may be intercepting the connection. If the host was \
                                 set up anew, remove its confirmed key and connect again."
                                    .into(),
                            ),
                        });
                    }
                    let question = format!(
                        "The host {address} is not known yet.\n{algorithm} key fingerprint:\n{fingerprint}\n\nConnect only if this is the host's own fingerprint."
                    );
                    if askpass::ask(target.as_str(), question, true)
                        .await
                        .is_none()
                    {
                        return Err(ConnectionError {
                            cause: ConnectionCause::HostKey,
                            message: format!("The key of {address} was not confirmed"),
                            hint: None,
                        });
                    }
                    pins.pin(&address, &fingerprint)
                        .map_err(|error| not_pinned(&address, "be saved", error))?;
                    expected = Some(fingerprint);
                }
            }
        }
    }

    async fn reach(
        destination: &Destination,
        expected: Option<String>,
    ) -> Result<Reached, ConnectionError> {
        let mut config = client::Config::default();
        config.nodelay = true;
        config.keepalive_interval = Some(Duration::from_secs(10));
        config.keepalive_max = 2;
        let config = Arc::new(config);
        let presented = Arc::new(Mutex::new(None));
        let verifier = Verifier {
            expected: expected.clone(),
            presented: presented.clone(),
        };
        let address = (destination.host.as_str(), destination.port);
        let name = destination.address();
        let connected =
            tokio::time::timeout(CONNECT_TIMEOUT, client::connect(config, address, verifier))
                .await
                .map_err(|_| unreachable(&name, "it does not answer"))?;
        match connected {
            Ok(handle) => Ok(Reached::Host(handle)),
            Err(error) => match presented.lock().expect("host key").take() {
                Some((algorithm, fingerprint)) if expected.as_ref() != Some(&fingerprint) => {
                    Ok(Reached::Key(algorithm, fingerprint))
                }
                _ => Err(unreachable(&name, error)),
            },
        }
    }

    async fn log_in(
        &mut self,
        target: &SshTarget,
        destination: &Destination,
        key: Arc<DeviceKey>,
    ) -> Result<(), ConnectionError> {
        let name = destination.address();
        let user = destination.user.as_str();
        let lost = |error: russh::Error| unreachable(&name, error);
        // The app may have been left since the connection started.
        key.available().await;
        if key.public().is_some() {
            // Before the login starts, which the host has to judge in time.
            key.usable().await.map_err(|error| unusable(&name, error))?;
        }
        let result = match key.public() {
            Some(public) => {
                let mut signer = LoginSigner(key.clone());
                let offered =
                    (self.handle).authenticate_publickey_with(user, public, None, &mut signer);
                judged(&name, offered).await?.map_err(|error| {
                    if self.handle.is_closed() {
                        return unreachable(&name, error);
                    }
                    ConnectionError {
                        cause: ConnectionCause::Authentication,
                        message: format!("This device's key did not sign the login: {error:#}"),
                        hint: None,
                    }
                })?
            }
            // The host still says which logins it offers.
            None => judged(&name, self.handle.authenticate_none(user))
                .await?
                .map_err(lost)?,
        };
        let AuthResult::Failure {
            mut remaining_methods,
            ..
        } = result
        else {
            return Ok(());
        };
        let refused = |message: &str| {
            ConnectionError {
            cause: ConnectionCause::Authentication,
            message: format!("{name} {message}"),
            hint: Some(match key.public() {
                Some(_) => format!(
                    "Add this device's key to ~/.ssh/authorized_keys of {user} on the host. The list of hosts has \"Copy This Device's Key\"."
                ),
                None => "This device has no key to log in with.".into(),
            }),
        }
        };
        for attempt in 0..PASSWORD_TRIES {
            let again = if attempt == 0 {
                ""
            } else {
                "That was not accepted.\n"
            };
            if remaining_methods.contains(&MethodKind::Password) {
                let question = format!("{again}{user}@{name}'s password:");
                let Some(answer) = askpass::ask(target.as_str(), question, false).await else {
                    return Err(refused("was not given a password"));
                };
                let offered = self.handle.authenticate_password(user, answer.as_str());
                match judged(&name, offered).await?.map_err(lost)? {
                    AuthResult::Success => return Ok(()),
                    AuthResult::Failure {
                        remaining_methods: left,
                        ..
                    } => remaining_methods = left,
                }
            } else if remaining_methods.contains(&MethodKind::KeyboardInteractive) {
                match self.answer_questions(target, &name, user, again).await? {
                    Interactive::Accepted => return Ok(()),
                    Interactive::Cancelled => return Err(refused("was not given an answer")),
                    Interactive::Refused(left) => remaining_methods = left,
                }
            } else {
                return Err(refused("does not accept this device's key"));
            }
        }
        Err(refused("accepted none of the answers"))
    }

    /// One keyboard-interactive login: the host asks as often as it likes.
    async fn answer_questions(
        &mut self,
        target: &SshTarget,
        name: &str,
        user: &str,
        again: &str,
    ) -> Result<Interactive, ConnectionError> {
        let lost = |error: russh::Error| unreachable(name, error);
        let started = (self.handle).authenticate_keyboard_interactive_start(user, None);
        let mut response = judged(name, started).await?.map_err(lost)?;
        // Bounded: a host that never stops asking gets no more answers.
        for _ in 0..16 {
            let prompts = match response {
                KeyboardInteractiveAuthResponse::Success => return Ok(Interactive::Accepted),
                KeyboardInteractiveAuthResponse::Failure {
                    remaining_methods, ..
                } => return Ok(Interactive::Refused(remaining_methods)),
                KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => prompts,
            };
            let mut answers = Vec::with_capacity(prompts.len());
            for prompt in prompts.into_iter().take(8) {
                let question = format!("{again}{user}@{name}\n{}", prompt.prompt);
                let Some(answer) = askpass::ask(target.as_str(), question, false).await else {
                    return Ok(Interactive::Cancelled);
                };
                answers.push(answer.to_string());
            }
            let sent = (self.handle).authenticate_keyboard_interactive_respond(answers);
            response = judged(name, sent).await?.map_err(lost)?;
        }
        Ok(Interactive::Cancelled)
    }

    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    /// Connects to `localhost:<port>` on the host.
    pub async fn dial(
        &self,
        port: u16,
    ) -> Result<impl AsyncRead + AsyncWrite + Send + Unpin, russh::Error> {
        let channel = self
            .handle
            .channel_open_direct_tcpip("localhost", port.into(), "127.0.0.1", 0)
            .await?;
        Ok(channel.into_stream())
    }

    /// Runs `line` on the host without a PTY. Its streams keep the connection.
    pub async fn command(self: &Arc<Self>, line: &CommandLine) -> io::Result<CommandStreams> {
        let connection = self.clone();
        let line = line.as_str().to_owned();
        on_runtime(async move { connection.start(line).await }).await?
    }

    async fn start(self: Arc<Self>, line: String) -> io::Result<CommandStreams> {
        let channel = (self.handle.channel_open_session().await).map_err(io::Error::other)?;
        channel.exec(true, line).await.map_err(io::Error::other)?;
        let (mut reader, writer) = channel.split();
        let writer = Arc::new(writer);
        let input = Input {
            stream: Box::pin(writer.make_writer()),
            channel: writer.clone(),
        };
        let (output, mut sink) = tokio::io::simplex(PIPE);
        let pump = tokio::spawn(async move {
            let _connection = self;
            let mut status = Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "the connection to the host ended",
            ));
            let mut stderr = Vec::new();
            while let Some(message) = reader.wait().await {
                match message {
                    ChannelMsg::Data { data } => {
                        // Nobody reads any more: the command still ends by itself.
                        let _ = sink.write_all(&data).await;
                    }
                    ChannelMsg::ExtendedData { data, .. } => {
                        stderr.extend_from_slice(&data);
                        let excess = stderr.len().saturating_sub(MAX_STDERR);
                        stderr.drain(..excess);
                    }
                    ChannelMsg::Eof => {
                        let _ = sink.shutdown().await;
                    }
                    ChannelMsg::ExitStatus { exit_status: code } => status = Ok(exit_status(code)),
                    ChannelMsg::ExitSignal { .. } => status = Ok(exit_status(255)),
                    ChannelMsg::Failure => {
                        status = Err(io::Error::other("the host refused to run a command"));
                        break;
                    }
                    _ => {}
                }
            }
            (status, String::from_utf8_lossy(&stderr).trim().to_owned())
        });
        let guard = CloseOnDrop {
            _pump: AbortOnDrop(pump.abort_handle()),
            channel: writer,
        };
        Ok(CommandStreams {
            input: Box::new(input),
            output: Box::new(output),
            ended: Box::pin(async move {
                let _guard = guard;
                pump.await
                    .unwrap_or_else(|error| (Err(io::Error::other(error)), String::new()))
            }),
        })
    }
}

enum Reached {
    Host(client::Handle<Verifier>),
    /// Refused for the kind and fingerprint of its key.
    Key(String, String),
}

enum Interactive {
    Accepted,
    Refused(MethodSet),
    Cancelled,
}

async fn judged<T>(name: &str, answer: impl Future<Output = T>) -> Result<T, ConnectionError> {
    tokio::time::timeout(LOGIN_TIMEOUT, answer)
        .await
        .map_err(|_| unreachable(name, "it does not answer the login"))
}

type WriteHalf = ChannelWriteHalf<client::Msg>;

/// A command's standard input. Dropping it ends the input, as closing a pipe
/// does.
struct Input {
    stream: Pin<Box<dyn AsyncWrite + Send>>,
    channel: Arc<WriteHalf>,
}
impl Drop for Input {
    fn drop(&mut self) {
        let channel = self.channel.clone();
        runtime().spawn(async move {
            let _ = channel.eof().await;
        });
    }
}
impl AsyncWrite for Input {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.stream.as_mut().poll_write(cx, bytes)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.stream.as_mut().poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.stream.as_mut().poll_shutdown(cx)
    }
}

/// Closes the channel, which ends a command that still runs.
struct CloseOnDrop {
    _pump: AbortOnDrop,
    channel: Arc<WriteHalf>,
}
impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        let channel = self.channel.clone();
        runtime().spawn(async move {
            let _ = channel.close().await;
        });
    }
}

/// Runs the setup commands of one host stream over `connection`.
pub struct Commands<'a> {
    pub target: &'a SshTarget,
    pub connection: Arc<Connection>,
    pub context: &'a queue::Context,
}

impl Executor for Commands<'_> {
    fn host(&self) -> &str {
        self.target.as_str()
    }

    fn budget(&self) -> ConnectionBudget {
        self.context.budget.clone()
    }

    async fn run(&self, line: &CommandLine, input: Option<Vec<u8>>) -> io::Result<CapturedOutput> {
        let limit = if input.is_some() {
            UPLOAD_TIMEOUT + COMMAND_TIMEOUT
        } else {
            COMMAND_TIMEOUT
        };
        let full = |error| io::Error::new(io::ErrorKind::WouldBlock, error);
        let storage = (self.context.budget)
            .reserve(MAX_OUTPUT as usize + MAX_STDERR, false)
            .map_err(full)?;
        let run = async {
            let CommandStreams {
                input: mut stdin,
                output,
                ended,
            } = self.connection.command(line).await?;
            let send = async move {
                // A command that ends early leaves the rest unread; its status
                // says why.
                let _ = stdin.write_all(&input.unwrap_or_default()).await;
                let _ = stdin.shutdown().await;
                Ok(())
            };
            let receive = async move {
                let mut stdout = Vec::new();
                let mut output = output.take(MAX_OUTPUT + 1);
                output.read_to_end(&mut stdout).await?;
                if stdout.len() as u64 > MAX_OUTPUT {
                    return Err(io::Error::other("the host's answer is too long"));
                }
                Ok(stdout)
            };
            // An error leaves the others, which ends the command.
            let ((), stdout, (status, stderr)) =
                tokio::try_join!(send, receive, async { Ok(ended.await) })?;
            Ok::<_, io::Error>(Output {
                status: status?,
                stdout,
                stderr: stderr.into_bytes(),
            })
        };
        let output = tokio::time::timeout(limit, run)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the host does not answer"))??;
        let kept = output.stdout.capacity() + output.stderr.capacity();
        Ok(storage.shrink(kept.min(MAX_OUTPUT as usize)).charge(output))
    }
}

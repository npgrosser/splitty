//! Claude Code runs the hook `MessageDisplay` for each batch of lines that it
//! displays. A plugin of Splitty hands the input of the hook to every agent
//! host of this user, over a private socket. Shells name the plugin in
//! `CLAUDE_CODE_PLUGIN_DIRS`.
use super::*;
use splitty_core::keeper::dir;
use splitty_core::mux::effect_runner::claude_plugin::{self, Moment};
use splitty_core::mux::effect_runner::{agent_path, find_agent};
use std::{
    io,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// One batch of lines, with the other fields of a hook.
const LIMIT: u64 = 1024 * 1024;
/// What a new host sends in place of a piece. It then gets what the other one
/// has of messages that are not old.
const KNOWN: &[u8] = b"known";
const KNOWN_LIMIT: u64 = 16 * 1024 * 1024;
const OLD: i64 = 60_000;
/// Between two looks at the program, which can be updated or removed.
const LOOK: Duration = Duration::from_secs(60);
const ANSWER: Duration = Duration::from_secs(20);
/// With the other end of a socket.
const PATIENCE: Duration = Duration::from_secs(2);
/// The first chat waits for this answer.
const LEARN: Duration = Duration::from_millis(300);

fn sockets_dir() -> std::path::PathBuf {
    splitty_core::config::run_dir().join("agent-text")
}

#[derive(Deserialize)]
struct Piece {
    hook_event_name: String,
    session_id: String,
    message_id: String,
    prompt_id: String,
    index: u64,
    #[serde(rename = "final")]
    last: bool,
    delta: String,
}

impl Store {
    /// What `pass_on` sends: the order in a line of its own, then the input of
    /// the hook.
    pub(super) fn piece(&self, sent: &[u8]) {
        let mut lines = sent.splitn(2, |byte| *byte == b'\n');
        let order = lines.next().and_then(|line| str::from_utf8(line).ok());
        let order = order.and_then(|line| line.parse().ok());
        let piece = lines.next().unwrap_or_default();
        let Ok(piece) = serde_json::from_slice::<Piece>(piece) else {
            return;
        };
        let Ok(session) = Address::new("claude", &piece.session_id) else {
            return;
        };
        if piece.hook_event_name == "MessageDisplay" {
            let turn = Some(piece.prompt_id.as_str());
            self.message(&session, &piece.message_id, turn, order, |message| {
                message.piece(piece.index, piece.delta);
                message.ended |= piece.last;
            });
        }
    }

    pub(super) fn known(&self) -> Vec<(Address, Vec<Message>)> {
        let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        let sessions = sessions.iter().filter(|(s, _)| s.backend() == "claude");
        let recent = |messages: &watch::Sender<Vec<Message>>| {
            let mut messages = messages.borrow().clone();
            messages.retain(|message| message.last > now() - OLD);
            messages
        };
        let sessions = sessions.map(|(session, messages)| (session.clone(), recent(messages)));
        sessions.filter(|(_, known)| !known.is_empty()).collect()
    }

    /// Pieces have arrived meanwhile, the first of a message perhaps not here.
    pub(super) fn learn(&self, known: Vec<(Address, Vec<Message>)>) {
        for (session, known) in known {
            self.change(&session, |messages| {
                for older in known {
                    if let Some(message) = messages.iter_mut().find(|m| m.id == older.id) {
                        for (position, text) in older.pieces {
                            message.piece(position, text);
                        }
                        message.ended |= older.ended;
                    } else {
                        insert(messages, older);
                    }
                }
            });
        }
    }
}

pub(super) struct Socket(std::path::PathBuf);
impl Drop for Socket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub(super) fn bind(dir: &Path) -> io::Result<(tokio::net::UnixListener, Socket)> {
    if dir.symlink_metadata().is_ok_and(|dir| !dir.is_dir()) {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    dir::prepare(dir)?;
    let path = dir::socket_path(dir, &libagentctl::new_message_id())?;
    let listener = tokio::net::UnixListener::bind(&path)?;
    let socket = Socket(path);
    std::fs::set_permissions(&socket.0, std::fs::Permissions::from_mode(0o600))?;
    Ok((listener, socket))
}

/// Take pieces from the hooks as long as this process runs. Returns when the
/// store has what others know: this host may have started in the middle of an
/// answer, and the first frame of a chat is to have all of it.
pub(in crate::host) async fn listen(store: Arc<Store>) {
    let dir = sockets_dir();
    let Ok((listener, socket)) = bind(&dir) else {
        return;
    };
    let (own, known) = (socket.0.clone(), store.clone());
    // A host that hangs could hold this up for ever.
    let sockets = dir::sockets(&dir);
    std::thread::spawn(move || {
        sockets
            .iter()
            .for_each(|socket| _ = dir::remove_if_dead(socket))
    });
    // Two that start together ask each other.
    tokio::spawn(async move {
        let _socket = socket;
        serve(&listener, &store).await;
    });
    learn(&dir, &own, &known).await;
}

/// Keep what is written for the host of the next connection. An answer can go
/// on while none is there.
pub async fn keep() {
    listen(Arc::default()).await;
}

pub(super) async fn learn(dir: &Path, own: &Path, store: &Store) {
    for socket in dir::sockets(dir).iter().filter(|socket| *socket != own) {
        let ask = async {
            let mut stream = tokio::net::UnixStream::connect(socket).await.ok()?;
            dir::peer_is_owner(&stream).then_some(())?;
            stream.write_all(KNOWN).await.ok()?;
            stream.shutdown().await.ok()?;
            let mut known = Vec::new();
            let mut stream = stream.take(KNOWN_LIMIT);
            stream.read_to_end(&mut known).await.ok()?;
            serde_json::from_slice(&known).ok()
        };
        if let Ok(Some(known)) = tokio::time::timeout(LEARN, ask).await {
            store.learn(known);
        }
    }
}

pub(super) async fn serve(listener: &tokio::net::UnixListener, store: &Arc<Store>) {
    // More hooks than this wait in the queue of the socket.
    let places = Arc::new(tokio::sync::Semaphore::new(32));
    while let Ok(place) = places.clone().acquire_owned().await {
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(PACE).await;
            continue;
        };
        if !dir::peer_is_owner(&stream) {
            continue;
        }
        let store = store.clone();
        tokio::spawn(async move {
            let _place = place;
            let answer = async {
                let mut piece = Vec::new();
                let mut stream = stream.take(LIMIT);
                stream.read_to_end(&mut piece).await?;
                if piece != KNOWN {
                    store.piece(&piece);
                    return Ok(());
                }
                let known = serde_json::to_vec(&store.known())?;
                stream.get_mut().write_all(&known).await
            };
            let _: Result<io::Result<()>, _> = tokio::time::timeout(PATIENCE, answer).await;
        });
    }
}

/// The command of the hook. Never fails and never says anything: the answer of
/// a hook could change what Claude Code displays.
pub fn pass_on() {
    let (done, end) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        // Claude Code starts the hooks in the order in which it writes. They
        // can arrive in any other. The shell of the hook is its process.
        let started = platform::started(std::os::unix::process::parent_id());
        let order = started.map(|order| order.to_string()).unwrap_or_default();
        let mut piece = format!("{order}\n").into_bytes();
        let input = io::Read::take(io::stdin().lock(), LIMIT);
        if io::Read::read_to_end(&mut { input }, &mut piece).is_ok() {
            hand_over(&sockets_dir(), &piece);
        }
        drop(done);
    });
    // A host that hangs must not keep the program of the hook.
    let _ = end.recv_timeout(PATIENCE);
}

/// At once, because one that hangs must not keep the text from the others.
pub(super) fn hand_over(dir: &Path, piece: &[u8]) {
    std::thread::scope(|scope| {
        for socket in dir::sockets(dir) {
            scope.spawn(move || {
                if let Ok(mut stream) = dir::connect(&socket) {
                    let _ = io::Write::write_all(&mut stream, piece);
                }
            });
        }
    });
}

/// Offer the plugin to new terminals as long as Claude Code agrees.
pub(in crate::host) async fn offer() {
    let plugin = claude_plugin::folder();
    let mut answered = None;
    loop {
        let claude = find_agent(AgentCli::Claude);
        let identity = claude.as_deref().and_then(claude_plugin::identity);
        let now = Moment::now();
        let age = |at: &Moment| now.as_ref().and_then(|now| now.since(at));
        let recent = |(of, at): &(_, Moment)| {
            *of == identity && age(at).is_some_and(|age| age < claude_plugin::RENEWAL)
        };
        if !answered.as_ref().is_some_and(recent) && ask(claude.as_deref(), &plugin).await {
            answered = Some(identity).zip(now);
        }
        tokio::time::sleep(LOOK).await;
    }
}

/// Whether there was an answer. Only a yes keeps the offer. Hosts ask one after
/// the other, so no answer is older than the one before it.
pub(super) async fn ask(claude: Option<&Path>, plugin: &Path) -> bool {
    let (Some(_turn), Some(asked)) = (turn(plugin).await, Moment::now()) else {
        // Nobody could tell how old a yes is.
        claude_plugin::withdraw(plugin);
        return false;
    };
    let identity = claude.and_then(claude_plugin::identity);
    let Some((claude, identity)) = claude.zip(identity) else {
        claude_plugin::withdraw(plugin);
        return true;
    };
    // Every command that a policy concerns answers with a failure.
    let mut command = tokio::process::Command::new(claude);
    command
        .args(["agents", "--json"])
        .env("CLAUDE_CODE_PLUGIN_DIRS", plugin)
        .envs(agent_path().map(|path| ("PATH", path)))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let status = tokio::time::timeout(ANSWER, command.status()).await;
    let accepted = matches!(&status, Ok(Ok(status)) if status.success());
    if accepted {
        claude_plugin::offer(plugin, claude, identity, asked);
    } else {
        claude_plugin::withdraw(plugin);
    }
    matches!(status, Ok(Ok(_)))
}

/// Released when the file is dropped, also by a crash.
async fn turn(plugin: &Path) -> Option<std::fs::File> {
    let path = plugin.with_extension("lock");
    let lock = tokio::task::spawn_blocking(move || {
        splitty_core::config::ensure_private_dir(path.parent()?).ok()?;
        let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(false).mode(0o600);
        let file = options.custom_flags(flags.bits().try_into().ok()?);
        let file = file.open(path).ok()?;
        file.metadata().ok()?.is_file().then_some(())?;
        file.lock().ok()?;
        Some(file)
    });
    lock.await.ok()?
}

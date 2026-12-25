//! Claude Code runs the hook `MessageDisplay` for each batch of lines that it
//! displays. A plugin of Splitty hands the input of the hook to every agent
//! host of this user, over a private socket. Shells name the plugin in
//! `CLAUDE_CODE_PLUGIN_DIRS`.
//!
//! With a policy against such plugins Claude Code does not start at all while
//! that variable is set, whatever it names. So Claude Code is asked first, and
//! the folder of the plugin exists only after it has agreed.
use super::*;
use splitty_core::keeper::dir;
use splitty_core::mux::effect_runner::{agent_path, claude_plugin_dir};
use std::{io, os::unix::fs::PermissionsExt, path::Path};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MANIFEST: &str = include_str!("claude-plugin/plugin.json");
const HOOKS: &str = include_str!("claude-plugin/hooks.json");
/// One batch of lines, with the other fields of a hook.
const LIMIT: u64 = 1024 * 1024;
/// What a new host sends in place of a piece. It then gets what the other one
/// has of messages that are not old.
const KNOWN: &[u8] = b"known";
const KNOWN_LIMIT: u64 = 16 * 1024 * 1024;
const OLD: i64 = 60_000;
/// Claude Code reads a policy again after the same time.
const ASK_AGAIN: Duration = Duration::from_secs(30 * 60);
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
    index: u64,
    #[serde(rename = "final")]
    last: bool,
    delta: String,
}

impl Store {
    pub(super) fn piece(&self, piece: &[u8]) {
        let Ok(piece) = serde_json::from_slice::<Piece>(piece) else {
            return;
        };
        let Ok(session) = Address::new("claude", &piece.session_id) else {
            return;
        };
        if piece.hook_event_name == "MessageDisplay" {
            self.message(&session, &piece.message_id, |message| {
                message.piece(piece.index, piece.delta);
                message.ended |= piece.last;
            });
        }
    }

    fn known(&self) -> Vec<(Address, Vec<Message>)> {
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
    fn learn(&self, known: Vec<(Address, Vec<Message>)>) {
        for (session, known) in known {
            self.change(&session, |messages| {
                for older in known.into_iter().rev() {
                    if let Some(message) = messages.iter_mut().find(|m| m.id == older.id) {
                        for (position, text) in older.pieces {
                            message.piece(position, text);
                        }
                        message.first = older.first;
                        message.ended |= older.ended;
                    } else {
                        messages.insert(0, older);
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
    dir::prepare(dir)?;
    for socket in dir::sockets(dir) {
        dir::remove_if_dead(&socket);
    }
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
        let mut piece = Vec::new();
        let input = io::Read::take(io::stdin().lock(), LIMIT);
        if io::Read::read_to_end(&mut { input }, &mut piece).is_ok() {
            hand_over(&sockets_dir(), &piece);
        }
        drop(done);
    });
    // A host that hangs must not keep the program of the hook.
    let _ = end.recv_timeout(PATIENCE);
}

pub(super) fn hand_over(dir: &Path, piece: &[u8]) {
    for socket in dir::sockets(dir) {
        if let Ok(mut stream) = dir::connect(&socket) {
            let _ = io::Write::write_all(&mut stream, piece);
        }
    }
}

/// Offer the plugin to new shells as long as Claude Code agrees.
pub(in crate::host) async fn offer() {
    let Some(claude) = installed_agent_path(AgentCli::Claude) else {
        return;
    };
    loop {
        ask(claude, &claude_plugin_dir()).await;
        tokio::time::sleep(ASK_AGAIN).await;
    }
}

/// Every command that a policy concerns answers with a failure.
pub(super) async fn ask(claude: &Path, plugin: &Path) {
    let mut command = tokio::process::Command::new(claude);
    command
        .args(["agents", "--json"])
        .env("CLAUDE_CODE_PLUGIN_DIRS", plugin)
        .envs(agent_path().map(|path| ("PATH", path)))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    // Without an answer everything stays as it is.
    let Ok(Ok(status)) = tokio::time::timeout(ANSWER, command.status()).await else {
        return;
    };
    if status.success() {
        let _ = publish(plugin);
    } else {
        let _ = std::fs::remove_dir_all(plugin);
    }
}

fn publish(plugin: &Path) -> io::Result<()> {
    for (file, content) in [
        (".claude-plugin/plugin.json", MANIFEST),
        ("hooks/hooks.json", HOOKS),
    ] {
        let file = plugin.join(file);
        if std::fs::read(&file).is_ok_and(|old| old == content.as_bytes()) {
            continue;
        }
        splitty_core::config::write_private_file(&file, content.as_bytes())?;
    }
    Ok(())
}

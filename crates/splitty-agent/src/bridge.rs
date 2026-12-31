//! One private WSL child or authenticated host stream per hub. Never reconnect or
//! resubmit an unacknowledged message. Subscription ids are never reused.
use super::*;
use std::{
    collections::{BTreeSet, HashMap},
    io,
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    task::JoinSet,
    time::timeout,
};

const VERSION: &[u8; 8] = b"SPLTAG01";
const LIMIT: usize = 16 * 1024 * 1024;
const MAX_ROUTES: usize = 256;
const DEADLINE: Duration = Duration::from_secs(30);

#[derive(Serialize, Deserialize)]
pub enum Input {
    Open(Option<u32>),
    Index(Query),
    Choose(Option<Address>),
    Details(bool),
    Suspend,
    Resume,
    Send(u64, Target, String),
    SetModel(u64, Target, ModelChange),
    Close,
    /// Only for hosts whose frames carry `shown`. Others end the stream on
    /// an input they do not know.
    Observe(Facts),
    /// Number, entry and key. Only for hosts whose frames carry `pictures`.
    Picture(u64, String, String),
    /// Number and shell. Only for hosts whose frames carry `shell_output`.
    Shell(u64, String),
    /// Only on a route with `earlier` in the current frame.
    Earlier(u64, Address, String),
    /// Only for hosts whose frames carry `limits`.
    Limits(bool),
}

#[derive(Serialize, Deserialize)]
pub enum Output {
    Frame(Arc<Frame>),
    Index(Arc<Index>),
    Ack(u64, Result<(), String>),
    Closed,
    Picture(u64, Option<Picture>),
    Shell(u64, Option<ShellOutput>),
    Earlier(u64, Option<Earlier>),
    /// In place of a frame in which nothing but `writing` is new
    /// (`bridge::shared`). Only for desktops that announce `Facts::writing`.
    Writing(Vec<(usize, Writing)>),
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid agent bridge stream")
}

async fn read<T: serde::de::DeserializeOwned>(
    reader: &mut (impl AsyncRead + Unpin),
) -> io::Result<Option<T>> {
    let mut prefix = [0; 4];
    if reader.read(&mut prefix[..1]).await? == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut prefix[1..]).await?;
    let len = u32::from_be_bytes(prefix) as usize;
    if len > LIMIT {
        return Err(invalid());
    }
    let mut buffer = vec![0; len];
    reader.read_exact(&mut buffer).await?;
    serde_json::from_slice(&buffer)
        .map(Some)
        .map_err(|_| invalid())
}

enum Incoming<T> {
    Pipe(Box<dyn AsyncRead + Send + Unpin>),
    Carrier(mpsc::Receiver<T>),
}

impl<T: serde::de::DeserializeOwned> Incoming<T> {
    async fn recv(&mut self) -> io::Result<Option<T>> {
        match self {
            Self::Pipe(reader) => read(reader).await,
            Self::Carrier(rx) => Ok(rx.recv().await),
        }
    }
}

struct Packet(Vec<u8>);

impl io::Write for Packet {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > LIMIT - self.0.len() {
            return Err(invalid());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

trait WireMessage: Serialize {
    fn reduce(&mut self) -> bool {
        false
    }
}

impl WireMessage for (u64, Input) {}

impl WireMessage for (u64, Output) {
    fn reduce(&mut self) -> bool {
        self.1.reduce()
    }
}

impl Output {
    // Drop optional payloads on a crowded history page before failing
    // the shared WSL pipe. Never modify the host's cached frame.
    pub fn reduce(&mut self) -> bool {
        let Output::Frame(frame) = self else {
            return false;
        };
        if !frame.chat_events.is_empty() {
            Arc::make_mut(frame).chat_events.clear();
        } else if !frame.subagent_results.is_empty() {
            Arc::make_mut(frame).subagent_results.clear();
        } else if !frame.skills.is_empty() {
            Arc::make_mut(frame).skills.clear();
        } else if !frame.thumbnails.is_empty() {
            Arc::make_mut(frame).thumbnails.clear();
        } else if !frame.todos.is_empty() {
            Arc::make_mut(frame).todos.clear();
        } else if !frame.tool_inputs.is_empty() {
            Arc::make_mut(frame).tool_inputs.clear();
        } else {
            return false;
        }
        true
    }
}

async fn write<T: WireMessage>(
    mut writer: impl AsyncWrite + Unpin,
    mut queue: mpsc::Receiver<T>,
) -> io::Result<()> {
    while let Some(mut message) = queue.recv().await {
        let mut packet = Packet(Vec::new());
        while serde_json::to_writer(&mut packet, &message).is_err() {
            if !message.reduce() {
                return Err(invalid());
            }
            packet.0.clear();
        }
        let data = packet.0;
        timeout(DEADLINE, async {
            writer.write_u32(data.len() as u32).await?;
            writer.write_all(&data).await?;
            writer.flush().await
        })
        .await??;
    }
    Ok(())
}

async fn handshake(
    reader: &mut (impl AsyncRead + Unpin),
    writer: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    timeout(DEADLINE, async {
        writer.write_all(VERSION).await?;
        writer.flush().await?;
        let mut bytes = [0; 8];
        reader.read_exact(&mut bytes).await?;
        if &bytes != VERSION {
            return Err(invalid());
        }
        Ok(())
    })
    .await?
}

impl Hub {
    /// A hub without agents.
    pub fn unavailable() -> Self {
        Self::run(|_| async {})
    }

    pub fn start_wsl(command: Command) -> Self {
        Self::run(move |rx| async move {
            let Ok(mut child) = tokio::process::Command::from(command)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
            else {
                return;
            };
            let reader = child.stdout.take().unwrap();
            let writer = child.stdin.take().unwrap();
            let _ = desktop(reader, writer, rx).await;
            if timeout(Duration::from_secs(2), child.wait()).await.is_err() {
                let _ = child.kill().await;
            }
        })
    }
}

/// A single negotiated SSH carrier owns this endpoint. Dropping it invalidates
/// all subscribers, even when a window still has a handle to the old Hub.
pub struct Remote {
    output: mpsc::Sender<(u64, Output)>,
    _lifetime: oneshot::Sender<()>,
}

impl Remote {
    pub fn event(&self, evt: &serde_json::Value) -> io::Result<()> {
        if evt["type"] != "agent.event" {
            return Err(invalid());
        }
        let id = evt["route"]
            .as_u64()
            .filter(|id| *id != 0)
            .ok_or_else(invalid)?;
        serde_json::to_writer(Remaining(2 * 1024 * 1024), evt).map_err(|_| invalid())?;
        let output = Output::deserialize(&evt["output"]).map_err(|_| invalid())?;
        self.output.try_send((id, output)).map_err(|_| invalid())
    }
}

/// Visible text only helps to find a conversation. Many large terminals can
/// have too much of it for one message.
fn drop_largest_screen(input: &mut Input) -> bool {
    let facts: Vec<&mut Facts> = match input {
        Input::Observe(facts) => vec![facts],
        Input::Index(query) => query.facts.values_mut().collect(),
        _ => return false,
    };
    facts
        .into_iter()
        .map(|facts| &mut facts.screen)
        .filter(|screen| screen.is_some())
        .max_by_key(|screen| screen.as_ref().map_or(0, String::len))
        .and_then(Option::take)
        .is_some()
}

impl Hub {
    pub fn start_remote(
        send: impl Fn(serde_json::Value) -> io::Result<()> + Send + 'static,
    ) -> (Self, Remote) {
        let (output, rx) = mpsc::channel(16);
        let oversize = output.clone();
        let (lifetime, closed) = oneshot::channel();
        let hub = Self::run(move |clients| async move {
            let (tx, mut controls) = mpsc::channel(16);
            let dispatch = async move {
                while let Some((id, mut input)) = controls.recv().await {
                    let envelope = |input: &Input| {
                        let message =
                            serde_json::json!({"type":"agent.control","route":id,"input":input});
                        let fits = serde_json::to_writer(Remaining(256 * 1024), &message).is_ok();
                        (message, fits)
                    };
                    let (mut message, mut fits) = envelope(&input);
                    while !fits && drop_largest_screen(&mut input) {
                        (message, fits) = envelope(&input);
                    }
                    if !fits {
                        let (Input::Send(seq, _, _) | Input::SetModel(seq, _, _)) = input else {
                            return Err(invalid());
                        };
                        oversize
                            .try_send((
                                id,
                                Output::Ack(seq, Err("Message too large. Nothing sent.".into())),
                            ))
                            .map_err(|_| invalid())?;
                        continue;
                    }
                    send(message)?;
                }
                Ok::<_, io::Error>(())
            };
            tokio::select! { biased;
                _ = closed => {},
                _ = dispatch => {},
                _ = desktop_routes(clients, tx, Incoming::Carrier(rx)) => {},
            }
        });
        (
            hub,
            Remote {
                output,
                _lifetime: lifetime,
            },
        )
    }
}

type Upstream = mpsc::Sender<(u64, Input)>;

async fn desktop(
    mut reader: impl AsyncRead + Unpin + Send + 'static,
    mut writer: impl AsyncWrite + Unpin,
    clients: mpsc::Receiver<Subscriber>,
) -> io::Result<()> {
    handshake(&mut reader, &mut writer).await?;
    let (tx, queue) = mpsc::channel(16);
    tokio::select! {
        result = write(writer, queue) => result,
        result = desktop_routes(clients, tx, Incoming::Pipe(Box::new(reader))) => result,
    }
}

async fn desktop_routes(
    mut clients: mpsc::Receiver<Subscriber>,
    tx: Upstream,
    mut receive: Incoming<(u64, Output)>,
) -> io::Result<()> {
    let mut routes = HashMap::new();
    let mut tasks = JoinSet::new();
    let mut next = 0u64;
    loop {
        // Keep partially read frames across subscriber changes.
        let incoming = receive.recv();
        tokio::pin!(incoming);
        loop {
            tokio::select! {
                message = &mut incoming => {
                    let (id, output) = message?.ok_or_else(invalid)?;
                    match (routes.get(&id), output) {
                        (Some(Route::Panel(frames,_,takes,_)), Output::Frame(mut frame)) => {
                            shared::fill_in(&mut frame, &frames.borrow());
                            let held = frame.shown.is_some().then(|| shared::holds(&frame));
                            takes.send_if_modified(|old| {
                                let news = held.is_some() && *old != held;
                                *old = held;
                                news
                            });
                            let _ = frames.send(frame);
                        }
                        (Some(Route::Panel(frames,..)), Output::Writing(news)) => {
                            let frame = shared::write_on(&frames.borrow(), news).ok_or_else(invalid)?;
                            let _ = frames.send(frame);
                        }
                        (Some(Route::Index(results)), Output::Index(index)) => { let _ = results.send(index); }
                        // Nobody waits for it once the viewer is closed.
                        (Some(Route::Panel(_,_,_,wanted)), Output::Picture(seq,picture)) => {
                            let answer = wanted.lock().unwrap().remove(&seq);
                            if let Some(Answer::Picture(answer)) = answer { let _ = answer.send(picture); }
                        }
                        (Some(Route::Panel(_,_,_,wanted)), Output::Shell(seq,output)) => {
                            let answer = wanted.lock().unwrap().remove(&seq);
                            if let Some(Answer::Shell(answer)) = answer { let _ = answer.send(output); }
                        }
                        (Some(Route::Panel(_,_,_,wanted)), Output::Earlier(seq,page)) => {
                            let answer = wanted.lock().unwrap().remove(&seq);
                            if let Some(Answer::Earlier(answer)) = answer { let _ = answer.send(page); }
                        }
                        (Some(Route::Panel(_,ack,..)), Output::Ack(seq,result)) => {
                            if let Err(mpsc::error::TrySendError::Full(_)) = ack.try_send((seq,result)) { return Err(invalid()); }
                        }
                        (Some(Route::Panel(..)), Output::Closed) => { routes.remove(&id); }
                        // A final update may cross a close on the wire.
                        (None, _) if id > 0 && id <= next => {}
                        _ => return Err(invalid()),
                    }
                    break;
                }
                client = clients.recv() => {
                    let Some(mut client) = client else { return Ok(()) };
                    if routes.len() >= MAX_ROUTES { continue; }
                    next = next.checked_add(1).ok_or_else(invalid)?;
                    // Enqueue opens in id order before spawning concurrent forwarders.
                    let open = match &mut client {
                        Subscriber::Panel(panel) => Input::Open(panel.shell),
                        Subscriber::Index(query,_) => Input::Index(query.borrow_and_update().clone()),
                    };
                    if tx.try_send((next,open)).is_err() { continue; }
                    let route = attach(next, client, tx.clone(), &mut tasks);
                    routes.insert(next,route);
                }
                Some(done) = tasks.join_next(), if !tasks.is_empty() => {
                    routes.remove(&done.map_err(|_|invalid())??);
                }
            }
        }
    }
}

type Ack = (u64, Result<(), String>);
enum Answer {
    Picture(oneshot::Sender<Option<Picture>>),
    Shell(oneshot::Sender<Option<ShellOutput>>),
    Earlier(oneshot::Sender<Option<Earlier>>),
}

impl Answer {
    fn is_closed(&self) -> bool {
        match self {
            Self::Picture(answer) => answer.is_closed(),
            Self::Shell(answer) => answer.is_closed(),
            Self::Earlier(answer) => answer.is_closed(),
        }
    }
}

/// Pictures and outputs on their way, by their number.
type Wanted = Arc<Mutex<HashMap<u64, Answer>>>;
enum Route {
    /// The third part tells the forwarder that this host takes `Facts`, and
    /// what it can leave out of the next frame.
    Panel(
        watch::Sender<Arc<Frame>>,
        mpsc::Sender<Ack>,
        watch::Sender<Option<BTreeSet<String>>>,
        Wanted,
    ),
    Index(watch::Sender<Arc<Index>>),
}

fn attach(
    id: u64,
    client: Subscriber,
    tx: Upstream,
    tasks: &mut JoinSet<io::Result<u64>>,
) -> Route {
    match client {
        Subscriber::Panel(client) => {
            let (ack, replies) = mpsc::channel(1);
            let (takes_facts, takes) = watch::channel(None);
            let wanted = Wanted::default();
            let route = Route::Panel(client.frames.clone(), ack, takes_facts, wanted.clone());
            tasks.spawn(async move {
                forward(id, client, &tx, replies, takes, &wanted).await?;
                tx.send((id, Input::Close)).await.map_err(|_| invalid())?;
                Ok(id)
            });
            route
        }
        Subscriber::Index(mut query, results) => {
            let route = Route::Index(results.clone());
            tasks.spawn(async move {
                loop {
                    tokio::select! {
                        _ = results.closed() => break,
                        result = query.changed() => if result.is_err() { break; }
                    }
                    let request = query.borrow_and_update().clone();
                    tx.send((id, Input::Index(request)))
                        .await
                        .map_err(|_| invalid())?;
                }
                tx.send((id, Input::Close)).await.map_err(|_| invalid())?;
                Ok(id)
            });
            route
        }
    }
}

fn want(wanted: &Wanted, number: u64, answer: Answer) {
    let mut wanted = wanted.lock().unwrap();
    wanted.retain(|_, answer| !answer.is_closed());
    wanted.insert(number, answer);
}

// One outstanding send per panel. A broken pipe drops the oneshot, which
// means delivery is uncertain even if the helper already wrote the receipt.
async fn forward(
    id: u64,
    mut client: Client,
    tx: &Upstream,
    mut replies: mpsc::Receiver<Ack>,
    mut takes: watch::Receiver<Option<BTreeSet<String>>>,
    wanted: &Wanted,
) -> io::Result<()> {
    let send = |input| async move { tx.send((id, input)).await.map_err(|_| invalid()) };

    let mut serial = 0u64;
    let mut asked = 0u64;
    let mut reported = None;
    loop {
        let held = takes.borrow_and_update().clone();
        let takes_facts = held.is_some();
        let facts = client.facts.borrow_and_update().clone();
        if let Some((mut facts, held)) = facts.zip(held) {
            facts.held = held;
            if reported.as_ref() != Some(&facts) {
                send(Input::Observe(facts.clone())).await?;
                reported = Some(facts);
            }
        }
        let request = tokio::select! {
            _ = client.frames.closed() => return Ok(()),
            _ = replies.recv() => return Ok(()),
            request = client.requests.recv() => request,
            _ = super::reported(&mut client.facts), if takes_facts => continue,
            result = takes.changed() => match result {
                Ok(()) => continue,
                Err(_) => return Ok(()),
            },
        };
        match request {
            None => return Ok(()),
            Some(Request::Choose(addr)) => send(Input::Choose(addr)).await?,
            Some(Request::Details(show)) => send(Input::Details(show)).await?,
            Some(Request::Limits(refresh)) => send(Input::Limits(refresh)).await?,
            Some(Request::Picture(entry, key, answer)) => {
                asked += 1;
                want(wanted, asked, Answer::Picture(answer));
                send(Input::Picture(asked, entry, key)).await?;
            }
            Some(Request::Shell(shell, answer)) => {
                asked += 1;
                want(wanted, asked, Answer::Shell(answer));
                send(Input::Shell(asked, shell)).await?;
            }
            Some(Request::Earlier(address, before, answer)) => {
                // A retained desktop page can belong to another helper.
                // An older helper closes the stream on an unknown input.
                let allowed = {
                    let frame = client.frames.borrow();
                    frame.earlier && frame.address() == Some(&address)
                };
                if !allowed || before.len() > 4096 || address.to_string().len() > 4096 {
                    let _ = answer.send(None);
                    continue;
                }
                asked += 1;
                want(wanted, asked, Answer::Earlier(answer));
                send(Input::Earlier(asked, address, before)).await?;
            }
            Some(Request::Suspend(resume)) => {
                send(Input::Suspend).await?;
                tokio::select! {
                    _ = client.frames.closed() => return Ok(()),
                    _ = replies.recv() => return Ok(()),
                    result = resume => if result.is_err() { return Ok(()); }
                }
                send(Input::Resume).await?;
            }
            Some(control @ (Request::Send(..) | Request::SetModel(..))) => {
                serial = serial.checked_add(1).ok_or_else(invalid)?;
                let (input, answer) = match control {
                    Request::Send(t, text, answer) => (Input::Send(serial, t, text), answer),
                    Request::SetModel(t, pair, answer) => {
                        (Input::SetModel(serial, t, pair), answer)
                    }
                    _ => unreachable!(),
                };
                let settings = matches!(input, Input::SetModel(..));
                send(input).await?;
                let Some((seq, result)) = timeout(DEADLINE, replies.recv()).await? else {
                    return Ok(());
                };
                if seq != serial {
                    return Err(invalid());
                }
                let _ = answer.send(result.map_err(|message| match message.as_str() {
                    "Session changed. Check the target." => "Session changed. Check the target.",
                    "Cannot save receipt. Nothing sent." => "Cannot save receipt. Nothing sent.",
                    "Message too large. Nothing sent." => "Message too large. Nothing sent.",
                    "Not sent. Check the session and its inbox." => {
                        "Not sent. Check the session and its inbox."
                    }
                    "Model unavailable. Check the session." => {
                        "Model unavailable. Check the session."
                    }
                    _ if settings => "Model change uncertain. Check /status before trying again.",
                    _ => "Delivery uncertain. Check history before sending again.",
                }));
            }
        }
    }
}

mod shared;

#[cfg(target_os = "linux")]
mod server;
#[cfg(target_os = "linux")]
pub use server::{serve_stdio, RemoteBridge};

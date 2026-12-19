//! One private child per desktop hub. Never reconnect a broken stream or
//! resubmit an unacknowledged message. Subscription ids are never reused.
use super::*;
use std::{
    collections::HashMap,
    io,
    process::{Command, Stdio},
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
enum Input {
    Open(Option<u32>),
    Index(Query),
    Choose(Option<Address>),
    Details(bool),
    Suspend,
    Resume,
    Send(u64, Target, String),
    Close,
}

#[derive(Serialize, Deserialize)]
enum Output {
    Frame(Arc<Frame>),
    Index(Arc<Index>),
    Ack(u64, Result<(), String>),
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

async fn write<T: Serialize>(
    mut writer: impl AsyncWrite + Unpin,
    mut queue: mpsc::Receiver<T>,
) -> io::Result<()> {
    while let Some(message) = queue.recv().await {
        let mut packet = Packet(Vec::new());
        serde_json::to_writer(&mut packet, &message).map_err(|_| invalid())?;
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

type Upstream = mpsc::Sender<(u64, Input)>;

async fn desktop(
    mut reader: impl AsyncRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
    mut clients: mpsc::Receiver<Subscriber>,
) -> io::Result<()> {
    handshake(&mut reader, &mut writer).await?;
    let (tx, queue) = mpsc::channel(16);
    let mut routes = HashMap::new();
    let mut tasks = JoinSet::new();
    let mut next = 0u64;
    let send = write(writer, queue);
    tokio::pin!(send);
    loop {
        // Keep partially read frames across subscriber changes.
        let incoming = read::<(u64, Output)>(&mut reader);
        tokio::pin!(incoming);
        loop {
            tokio::select! {
                result = &mut send => return result,
                message = &mut incoming => {
                    let (id, output) = message?.ok_or_else(invalid)?;
                    match (routes.get(&id), output) {
                        (Some(Route::Panel(frames,_)), Output::Frame(frame)) => { let _ = frames.send(frame); }
                        (Some(Route::Index(results)), Output::Index(index)) => { let _ = results.send(index); }
                        (Some(Route::Panel(_,ack)), Output::Ack(seq,result)) => {
                            if let Err(mpsc::error::TrySendError::Full(_)) = ack.try_send((seq,result)) { return Err(invalid()); }
                        }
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
enum Route {
    Panel(watch::Sender<Arc<Frame>>, mpsc::Sender<Ack>),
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
            let route = Route::Panel(client.frames.clone(), ack);
            tasks.spawn(async move {
                forward(id, client, &tx, replies).await?;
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

// One outstanding send per panel. A broken pipe drops the oneshot, which
// means delivery is uncertain even if the helper already wrote the receipt.
async fn forward(
    id: u64,
    mut client: Client,
    tx: &Upstream,
    mut replies: mpsc::Receiver<Ack>,
) -> io::Result<()> {
    let send = |input| async move { tx.send((id, input)).await.map_err(|_| invalid()) };

    let mut serial = 0u64;
    loop {
        let request = tokio::select! {
            _ = client.frames.closed() => return Ok(()),
            request = client.requests.recv() => request,
        };
        match request {
            None => return Ok(()),
            Some(Request::Choose(addr)) => send(Input::Choose(addr)).await?,
            Some(Request::Details(show)) => send(Input::Details(show)).await?,
            Some(Request::Suspend(resume)) => {
                send(Input::Suspend).await?;
                tokio::select! {
                    _ = client.frames.closed() => return Ok(()),
                    result = resume => if result.is_err() { return Ok(()); }
                }
                send(Input::Resume).await?;
            }
            Some(Request::Send(target, text, answer)) => {
                serial = serial.checked_add(1).ok_or_else(invalid)?;
                send(Input::Send(serial, target, text)).await?;
                let (seq, result) = timeout(DEADLINE, replies.recv())
                    .await?
                    .ok_or_else(invalid)?;
                if seq != serial {
                    return Err(invalid());
                }
                let _ = answer.send(result.map_err(|message| match message.as_str() {
                    "Session changed. Check the target." => "Session changed. Check the target.",
                    "Cannot save receipt. Nothing sent." => "Cannot save receipt. Nothing sent.",
                    "Not sent. Check the session and its inbox." => {
                        "Not sent. Check the session and its inbox."
                    }
                    _ => "Delivery uncertain. Check history before sending again.",
                }));
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod server;
#[cfg(target_os = "linux")]
pub use server::serve_stdio;

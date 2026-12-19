//! Local agent views shared by the desktop and its private WSL helper.
use agentctl_protocol::*;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, watch};

mod bridge;
#[cfg(target_os = "linux")]
mod host;
#[cfg(target_os = "linux")]
pub use bridge::serve_stdio;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Identity {
    pid: u32,
    start: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub address: Address,
    process: Option<Identity>,
}
impl Target {
    pub fn manual(address: Address) -> Self {
        Self {
            address,
            process: None,
        }
    }
    pub fn automatic(&self) -> bool {
        self.process.is_some()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DeliveryRow {
    pub label: String,
    matched: Option<String>,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
pub struct Frame {
    pub sessions: Vec<Session>,
    pub target: Option<Target>,
    pub entries: Vec<Entry>,
    pub tools: Vec<Activity>,
    pub usage: Option<String>,
    pub delivery: Vec<DeliveryRow>,
    pub problem: Option<String>,
    pub ready: bool,
}

impl Frame {
    pub fn sent_here(&self, entry: &Entry) -> bool {
        self.delivery
            .iter()
            .any(|r| r.matched.as_deref() == Some(&entry.id))
    }
    pub fn selected(&self) -> Option<&Session> {
        let addr = &self.target.as_ref()?.address;
        self.sessions.iter().find(|s| s.address == *addr)
    }
}

pub enum Request {
    Choose(Option<Address>),
    Details(bool),
    Suspend(oneshot::Receiver<()>),
    Send(Target, String, oneshot::Sender<Result<(), &'static str>>),
}

struct Client {
    shell: Option<u32>,
    requests: mpsc::Receiver<Request>,
    frames: watch::Sender<Arc<Frame>>,
}

enum Subscriber {
    Panel(Client),
    Index(watch::Receiver<Query>, watch::Sender<Arc<Index>>),
}
pub struct Hub(mpsc::Sender<Subscriber>);

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Tab {
    pub route: String,
    pub shell: Option<u32>,
    pub link: Option<Target>,
    pub picker: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub open: bool,
    pub tabs: Vec<Tab>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Row {
    pub tab: Tab,
    pub backend: String,
    pub session: Option<Session>,
    pub preview: Option<String>,
    pub at: Option<String>,
}

#[derive(Serialize, Deserialize, Default, PartialEq)]
pub struct Index {
    pub ready: bool,
    pub failed: bool,
    pub rows: Vec<Row>,
}

fn root(s: &Session) -> bool {
    s.parent.is_none()
        && s.state.status != Status::Offline
        && s.state.stale != Some(true)
        && s.ext.get("kind").and_then(|v| v.as_str()) != Some("background")
}

pub fn mode(s: &Session) -> Option<ReceiveMode> {
    if !root(s)
        || !s.can_receive
        || s.state.waiting_for.is_some()
        || !matches!(s.state.status, Status::Busy | Status::Idle)
        || s.state.source == Some(StateSource::Cached)
    {
        return None;
    }
    s.receive_mode
        .filter(|m| matches!(m, ReceiveMode::Queue | ReceiveMode::Inbox))
}

pub fn waiting(s: &Session) -> bool {
    s.state.status == Status::Waiting || s.state.waiting_for.is_some()
}

impl Hub {
    fn run<F: std::future::Future<Output = ()> + Send + 'static>(
        worker: impl FnOnce(mpsc::Receiver<Subscriber>) -> F + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel(16);
        let _ = std::thread::Builder::new()
            .name("agent-view".into())
            .spawn(move || {
                if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    runtime.block_on(worker(rx));
                }
            });
        Self(tx)
    }

    #[cfg(feature = "test-util")]
    pub fn start_fake() -> Self {
        Self::run(|mut rx| async move {
            while let Some(subscriber) = rx.recv().await {
                tokio::spawn(async move {
                    match subscriber {
                        Subscriber::Panel(mut client) => {
                            client.frames.send_modify(|f| Arc::make_mut(f).ready = true);
                            while let Some(request) = client.requests.recv().await {
                                if let Request::Send(_, _, ack) = request {
                                    let _ = ack.send(Err("Agent service unavailable"));
                                }
                            }
                        }
                        Subscriber::Index(mut query, results) => {
                            results.send_replace(Arc::new(Index {
                                ready: true,
                                ..Default::default()
                            }));
                            while query.changed().await.is_ok() {}
                        }
                    }
                });
            }
        })
    }

    pub fn index(&self, query: Query) -> (watch::Sender<Query>, watch::Receiver<Arc<Index>>) {
        let (tx, requests) = watch::channel(query);
        let (results, rx) = watch::channel(Arc::default());
        let _ = self.0.try_send(Subscriber::Index(requests, results));
        (tx, rx)
    }

    pub fn connect(
        &self,
        shell: Option<u32>,
    ) -> (mpsc::Sender<Request>, watch::Receiver<Arc<Frame>>) {
        let (tx, requests) = mpsc::channel(4);
        let (frames, rx) = watch::channel(Arc::default());
        let _ = self.0.try_send(Subscriber::Panel(Client {
            shell,
            requests,
            frames,
        }));
        (tx, rx)
    }
}

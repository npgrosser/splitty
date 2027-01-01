//! The speech service: its address, the user's key, one connection, and what
//! can go wrong with it. Whatever the service says is shown and logged only
//! without the key.
use crate::costs::{self, Item, Usage};
use crate::{dictation, worker};
use futures_util::{SinkExt, StreamExt};
use rustls_platform_verifier::BuilderVerifierExt;
use serde_json::Value;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio_rustls::rustls::{self, pki_types::ServerName, ClientConfig};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderValue, Uri};
use tokio_tungstenite::tungstenite::{protocol::WebSocketConfig, Error, Message};
use tokio_tungstenite::WebSocketStream;

/// How long one address of the service may take to answer.
const CONNECT: Duration = Duration::from_secs(4);
/// The place where speech becomes text.
pub(crate) const TRANSCRIPTION: &str = "realtime?intent=transcription";
/// How long all of it may take until the service talks.
const OPEN: Duration = Duration::from_secs(12);
/// More than any event of a session without spoken answers has.
const MAX_EVENT: usize = 4 * 1024 * 1024;
const MAX_REASON: usize = 200;

/// Where the service is.
#[derive(Clone, Debug)]
pub struct Service {
    address: String,
    tls: Option<Arc<ClientConfig>>,
    /// Who hears what is used, and what for.
    meter: Option<(Item, UnboundedSender<Usage>)>,
    /// The plan of the user pays for it, and not their account.
    is_on_a_plan: bool,
}

impl Service {
    pub(crate) fn on_a_plan(self) -> Self {
        let is_on_a_plan = true;
        Self {
            is_on_a_plan,
            ..self
        }
    }

    /// The same one, which tells how much of it is used for this.
    pub fn metered(self, item: Item, meter: UnboundedSender<Usage>) -> Self {
        let meter = Some((item, meter));
        Self { meter, ..self }
    }

    /// The same one and the same meter, for something else.
    pub(crate) fn used_for(mut self, item: Item) -> Self {
        if let Some((its, _)) = &mut self.meter {
            *its = item;
        }
        self
    }

    pub fn openai() -> Self {
        Self {
            address: "wss://api.openai.com/v1".into(),
            tls: None,
            meter: None,
            is_on_a_plan: false,
        }
    }

    /// A service of a test on this computer.
    #[doc(hidden)]
    pub fn local(port: u16) -> Self {
        Self {
            address: format!("ws://127.0.0.1:{port}/v1"),
            tls: None,
            meter: None,
            is_on_a_plan: false,
        }
    }
}

/// The key of the user for the service.
#[derive(Clone, PartialEq, Eq)]
pub struct Key(Arc<str>);

impl Key {
    /// None for text that no key looks like.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let is_key = (16..=512).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic());
        is_key.then(|| Self(text.into()))
    }

    /// What a plan gives for an hour. It is used like a key and never kept.
    pub(crate) fn token(text: &str) -> Option<Self> {
        let is_token =
            (16..=16 * 1024).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic());
        is_token.then(|| Self(text.into()))
    }

    /// For the credential store.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// `text` in one line of a bounded length, without this key and without
    /// anything that looks like one.
    fn redact(&self, text: &str) -> String {
        let text = text.replace(&*self.0, "…");
        let words = text.split_whitespace().map(|word| {
            if word.contains("sk-") || word.contains("Bearer") {
                "…"
            } else {
                word
            }
        });
        let line = words.collect::<Vec<_>>().join(" ");
        match line.char_indices().nth(MAX_REASON) {
            Some((end, _)) => format!("{}…", &line[..end]),
            None => line,
        }
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(…)")
    }
}

/// Why the service has not done its part.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("OpenAI does not accept the key.")]
    Key,
    #[error("You are signed out of ChatGPT. Sign in again in the settings.")]
    SignedOut,
    #[error("Your ChatGPT plan has no usage left for Splitty right now.")]
    PlanUsedUp,
    #[error("Your ChatGPT plan cannot be used here.")]
    NoPlan,
    #[error("The OpenAI account has no credit left.")]
    Credit,
    #[error("OpenAI takes no more requests from this account right now.")]
    Limit,
    #[error("OpenAI cannot be reached.")]
    Unreachable,
    #[error("OpenAI did not answer in time.")]
    Silent,
    #[error("OpenAI: {0}")]
    Other(String),
}

impl Failure {
    /// Only another key or an account with credit helps.
    pub fn is_about_the_key(&self) -> bool {
        matches!(
            self,
            Self::Key | Self::Credit | Self::SignedOut | Self::PlanUsedUp | Self::NoPlan
        )
    }

    fn from_status(status: u16, body: &str, key: &Key) -> Self {
        let error = serde_json::from_str::<Value>(body).unwrap_or_default();
        if let Some(failure) = Self::of_a_plan(&error["error"]) {
            return failure;
        }
        match status {
            401 => Self::Key,
            429 if body.contains("insufficient_quota") => Self::Credit,
            429 => Self::Limit,
            500.. => Self::Unreachable,
            _ => match error["error"]["message"].as_str() {
                Some(message) => Self::Other(key.redact(message)),
                None => Self::Other(format!("refused with status {status}")),
            },
        }
    }

    /// What only a plan can say.
    fn of_a_plan(error: &Value) -> Option<Self> {
        Some(match error["code"].as_str()? {
            "subscription_sharing_usage_limit_exceeded" => Self::PlanUsedUp,
            "subscription_sharing_invalid_user" => Self::Key,
            "subscription_sharing_user_not_eligible"
            | "subscription_sharing_route_not_supported"
            | "chatpass_v2_scope_not_authorized"
            | "chatpass_v2_invalid_authorization_context" => Self::NoPlan,
            "subscription_sharing_usage_unavailable" | "subscription_sharing_user_unavailable" => {
                Self::Unreachable
            }
            _ => return None,
        })
    }

    /// What an `error` event or a response that failed says.
    fn from_error(error: &Value, key: &Key) -> Self {
        if let Some(failure) = Self::of_a_plan(error) {
            return failure;
        }
        let code = error["code"].as_str().unwrap_or_default();
        match code {
            "invalid_api_key" => Self::Key,
            "insufficient_quota" | "billing_hard_limit_reached" => Self::Credit,
            "rate_limit_exceeded" => Self::Limit,
            _ => {
                let message = error["message"].as_str().unwrap_or(code);
                Self::Other(key.redact(if message.is_empty() {
                    "an unknown error"
                } else {
                    message
                }))
            }
        }
    }
}

trait Wire: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Wire for T {}

/// A session with the service. What is sent waits in a queue of its own, so a
/// slow network never holds up the one who sends. The end of the connection
/// ends the queue too: nothing that still waits there leaves the computer.
pub(crate) struct Connection {
    sender: mpsc::UnboundedSender<Message>,
    events: futures_util::stream::SplitStream<WebSocketStream<Box<dyn Wire>>>,
    key: Key,
    meter: Option<(Item, UnboundedSender<Usage>)>,
    is_on_a_plan: bool,
    _queue: Queue,
}

struct Queue(tokio::task::JoinHandle<()>);

impl Drop for Queue {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Connection {
    /// `place` is what follows the address of the service.
    pub async fn open(service: &Service, place: &str, key: &Key) -> Result<Self, Failure> {
        let opening = Self::connect(service, place, key);
        tokio::time::timeout(OPEN, opening)
            .await
            .unwrap_or(Err(Failure::Silent))
    }

    async fn connect(service: &Service, place: &str, key: &Key) -> Result<Self, Failure> {
        let uri: Uri = format!("{}/{place}", service.address)
            .parse()
            .map_err(|_| Failure::Unreachable)?;
        let host = uri.host().ok_or(Failure::Unreachable)?.to_owned();
        let encrypted = uri.scheme_str() == Some("wss");
        let port = uri.port_u16().unwrap_or(443);
        let mut request = uri
            .into_client_request()
            .map_err(|_| Failure::Unreachable)?;
        let mut header =
            HeaderValue::from_str(&format!("Bearer {}", key.expose())).map_err(|_| Failure::Key)?;
        header.set_sensitive(true);
        request.headers_mut().insert("authorization", header);
        let stream = reach(&host, port).await?;
        let stream: Box<dyn Wire> = if encrypted {
            let config = match &service.tls {
                Some(config) => config.clone(),
                None => tls()?,
            };
            let name = ServerName::try_from(host).map_err(|_| Failure::Unreachable)?;
            let stream = TlsConnector::from(config).connect(name, stream).await;
            Box::new(stream.map_err(|_| Failure::Unreachable)?)
        } else {
            Box::new(stream)
        };
        let limits = WebSocketConfig::default()
            .max_message_size(Some(MAX_EVENT))
            .max_frame_size(Some(MAX_EVENT));
        let opened = tokio_tungstenite::client_async_with_config(request, stream, Some(limits));
        let (socket, _) = opened.await.map_err(|error| match error {
            Error::Http(response) => {
                let body = response.body().as_deref().unwrap_or_default();
                let body = String::from_utf8_lossy(body);
                Failure::from_status(response.status().as_u16(), &body, key)
            }
            _ => Failure::Unreachable,
        })?;
        let (mut sink, events) = socket.split();
        let (sender, mut queue) = mpsc::unbounded_channel();
        let queue = tokio::spawn(async move {
            while let Some(message) = queue.recv().await {
                if sink.send(message).await.is_err() {
                    return;
                }
            }
        });
        Ok(Self {
            sender,
            events,
            key: key.clone(),
            meter: service.meter.clone(),
            is_on_a_plan: service.is_on_a_plan,
            _queue: Queue(queue),
        })
    }

    /// Where this no longer arrives, `next` says so.
    pub fn send(&self, event: &Value) {
        let _ = self.sender.send(Message::text(event.to_string()));
    }

    /// The next event. Those of type `error` are among them.
    pub async fn next(&mut self) -> Result<Value, Failure> {
        loop {
            let message = match self.events.next().await {
                Some(Ok(message)) => message,
                Some(Err(_)) | None => return Err(Failure::Unreachable),
            };
            let Message::Text(text) = message else {
                continue;
            };
            if let Ok(event) = serde_json::from_str::<Value>(&text) {
                if let Some((item, meter)) = &self.meter {
                    if let Some(mut usage) = Usage::of(&event, *item, dictation::MODEL) {
                        if self.is_on_a_plan {
                            usage.tier = costs::PLAN.into();
                        }
                        let _ = meter.send(usage);
                    }
                }
                return Ok(event);
            }
        }
    }

    /// Wait for the event of this type, for as long as the service may take.
    pub async fn until(&mut self, kind: &str) -> Result<(), Failure> {
        let waiting = async {
            loop {
                let event = self.next().await?;
                match event["type"].as_str() {
                    Some("error") => return Err(self.failure(&event["error"])),
                    Some(found) if found == kind => return Ok(()),
                    _ => {}
                }
            }
        };
        tokio::time::timeout(OPEN, waiting)
            .await
            .unwrap_or(Err(Failure::Silent))
    }

    /// What the service says about a failure, without the key.
    pub fn failure(&self, error: &Value) -> Failure {
        Failure::from_error(error, &self.key)
    }
}

/// Whether the service takes this key. It opens a session and closes it.
pub fn check(service: Service, key: Key) -> impl Future<Output = Result<(), Failure>> {
    let (done, result) = tokio::sync::oneshot::channel();
    worker::spawn(async move {
        let _ = done.send(open_once(&service, &key).await);
    });
    async move { result.await.unwrap_or(Err(Failure::Unreachable)) }
}

async fn open_once(service: &Service, key: &Key) -> Result<(), Failure> {
    let mut connection = Connection::open(service, TRANSCRIPTION, key).await?;
    connection.until("session.created").await
}

/// One address after the other. A network without IPv6 must not cost more
/// than the wait for one of them.
pub(crate) async fn reach(host: &str, port: u16) -> Result<TcpStream, Failure> {
    let addresses = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| Failure::Unreachable)?;
    let mut addresses: Vec<_> = addresses.collect();
    addresses.sort_by_key(|address| address.is_ipv6());
    for address in addresses {
        if let Ok(Ok(stream)) = tokio::time::timeout(CONNECT, TcpStream::connect(address)).await {
            let _ = stream.set_nodelay(true);
            return Ok(stream);
        }
    }
    Err(Failure::Unreachable)
}

/// The system decides which certificates count. One configuration for all
/// connections, so that a later one can resume the session of an earlier.
pub(crate) fn tls() -> Result<Arc<ClientConfig>, Failure> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .and_then(|builder| builder.with_platform_verifier())
        .map_err(|error| Failure::Other(format!("no encryption: {error}")))?
        .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

#[cfg(test)]
pub(crate) mod tests;

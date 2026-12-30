//! A speech service on this computer that does what a test tells it.
use crate::service::{Key, Service};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::future::Future;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

pub const KEY: &str = "sk-test-0123456789abcdef";

pub fn key() -> Key {
    Key::new(KEY).unwrap()
}

/// One accepted session, seen from the service.
pub struct Session {
    socket: WebSocketStream<TcpStream>,
    /// What the application has opened, below the address of the service.
    pub place: String,
    pub authorization: String,
}

impl Session {
    pub async fn send(&mut self, event: Value) {
        let _ = self.socket.send(Message::text(event.to_string())).await;
    }

    /// The next event of the application, or none once it has gone. A test
    /// that waits for one that never comes shall fail and not hang.
    pub async fn next(&mut self) -> Option<Value> {
        let patience = std::time::Duration::from_secs(30);
        while let Ok(Some(Ok(message))) = tokio::time::timeout(patience, self.socket.next()).await {
            if let Message::Text(text) = message {
                return serde_json::from_str(&text).ok();
            }
        }
        None
    }

    /// Listen until the application has nothing more to say.
    pub async fn rest(&mut self) {
        let pause = std::time::Duration::from_millis(500);
        while let Ok(Some(_)) = tokio::time::timeout(pause, self.next()).await {}
    }

    pub async fn expect(&mut self, kind: &str) -> Value {
        let event = self.next().await.expect("the application has gone");
        assert_eq!(event["type"], kind, "{event}");
        event
    }

    /// Take the settings of the session, which are the answer.
    pub async fn greet(&mut self) -> Value {
        self.send(json!({"type": "session.created"})).await;
        let update = self.expect("session.update").await;
        self.send(json!({"type": "session.updated"})).await;
        update["session"].clone()
    }

    /// Everything until the sound is committed, and how many samples it has.
    pub async fn recording(&mut self) -> (usize, Vec<Value>) {
        let (mut samples, mut others) = (0, Vec::new());
        loop {
            let event = self.next().await.expect("the application has gone");
            match event["type"].as_str().unwrap() {
                "input_audio_buffer.append" => samples += sound(&event).len(),
                "input_audio_buffer.commit" => return (samples, others),
                _ => others.push(event),
            }
        }
    }
}

/// The samples of a message.
pub fn sound(event: &Value) -> Vec<i16> {
    use base64::Engine as _;
    let audio = event["audio"].as_str().unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(audio)
        .unwrap();
    let (samples, _) = bytes.as_chunks();
    samples
        .iter()
        .map(|bytes| i16::from_le_bytes(*bytes))
        .collect()
}

pub struct Fake {
    listener: TcpListener,
    pub service: Service,
}

impl Fake {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let service = Service::local(listener.local_addr().unwrap().port());
        Self { listener, service }
    }

    pub async fn accept(&self) -> Session {
        let (stream, _) = self.listener.accept().await.unwrap();
        let (mut place, mut authorization) = (String::new(), String::new());
        #[allow(clippy::result_large_err)]
        let read = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
            let uri = request.uri().to_string();
            place = uri.trim_start_matches("/v1/").to_owned();
            let header = &request.headers()["authorization"];
            authorization = header.to_str().unwrap().to_owned();
            Ok(response)
        };
        let socket = tokio_tungstenite::accept_hdr_async(stream, read)
            .await
            .unwrap();
        Session {
            socket,
            place,
            authorization,
        }
    }

    /// Answer the next session with this instead of opening it.
    pub async fn refuse(&self, status: u16, body: &str) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut stream, _) = self.listener.accept().await.unwrap();
        let mut request = [0; 4096];
        let _ = stream.read(&mut request).await.unwrap();
        let answer = format!(
            "HTTP/1.1 {status} No\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(answer.as_bytes()).await.unwrap();
        let _ = stream.shutdown().await;
    }
}

/// The service names every recording. One is over before the next begins.
const ITEM: &str = "item";

/// Some words, while the user still speaks.
pub fn heard(words: &str) -> Value {
    json!({
        "type": "conversation.item.input_audio_transcription.delta",
        "item_id": ITEM, "delta": words,
    })
}

/// All words of a recording.
pub fn transcript(text: &str) -> Value {
    json!({
        "type": "conversation.item.input_audio_transcription.completed",
        "item_id": ITEM, "transcript": text,
    })
}

/// A service that follows `script` on a thread of its own, for tests that
/// cannot wait for it. Joining the thread tells whether the script held.
pub fn serve<F: Future<Output = ()>>(
    script: impl FnOnce(Fake) -> F + Send + 'static,
) -> (Service, std::thread::JoinHandle<()>) {
    let (sender, service) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let fake = Fake::start().await;
            sender.send(fake.service.clone()).unwrap();
            script(fake).await;
        });
    });
    (service.recv().unwrap(), thread)
}

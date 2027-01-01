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

    /// The next response that the model shall give. The first look at the
    /// instructions is over at once.
    pub async fn asked(&mut self) -> Value {
        loop {
            let event = self.expect("response.create").await;
            if event["generate"] != false {
                return event;
            }
            self.send(completed("first", 0)).await;
        }
    }

    /// Somebody has to judge an action, and this is the verdict. The answer is
    /// what they were asked.
    pub async fn judged(&mut self, verdict: &Value) -> String {
        let question = self.asked().await;
        self.judge(&question, verdict).await
    }

    /// The same for a question that was asked before.
    pub async fn judge(&mut self, question: &Value, verdict: &Value) -> String {
        let lane = &question["stream_id"];
        assert_ne!(lane, "mind", "{question}");
        let text = verdict.to_string();
        let kind = "response.output_text.done";
        self.send(json!({"type": kind, "stream_id": lane, "text": text}))
            .await;
        self.send(json!({"type": "response.completed", "stream_id": lane}))
            .await;
        question["input"][0]["content"].as_str().unwrap().to_owned()
    }

    /// The model gives this response.
    pub async fn respond(&mut self, id: &str, items: impl IntoIterator<Item = Value>) {
        for item in items {
            self.send(item).await;
        }
        self.send(completed(id, 1000)).await;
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

/// The model wants this.
pub fn call(id: &str, name: &str, arguments: &Value) -> Value {
    json!({"type": "response.output_item.done", "item": {
        "type": "function_call", "call_id": id, "name": name,
        "arguments": arguments.to_string(),
    }})
}

/// The model writes this.
pub fn said(text: &str) -> Value {
    json!({"type": "response.output_item.done", "item": {
        "type": "message", "content": [{"type": "output_text", "text": text}],
    }})
}

/// The model is through with its response, for which it has read so much.
pub fn completed(id: &str, tokens: u64) -> Value {
    json!({"type": "response.completed", "response": {
        "id": id, "usage": {"input_tokens": tokens},
    }})
}

/// What a search sends: each part by itself, and none of them in the end.
pub fn looked_up(parts: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let parts = parts.into_iter();
    let done = parts.map(|item| json!({"type": "response.output_item.done", "item": item}));
    done.chain([json!({"type": "response.completed", "response": {"output": []}})])
        .collect()
}

/// The response ends before the model has said all.
pub fn incomplete() -> Value {
    json!({"type": "response.incomplete", "response": {
        "id": "cut-off", "incomplete_details": {"reason": "max_output_tokens"},
    }})
}

/// The parts of a request: `who: what` for words, and the output of a call.
pub fn told(request: &Value) -> Vec<String> {
    let parts = request["input"].as_array().unwrap().iter();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    parts
        .map(|part| match part["type"].as_str() {
            Some("function_call_output") => {
                format!("{}: {}", text(&part["call_id"]), text(&part["output"]))
            }
            Some(_) => format!("call {}", text(&part["name"])),
            None => format!("{}: {}", text(&part["role"]), text(&part["content"])),
        })
        .collect()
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

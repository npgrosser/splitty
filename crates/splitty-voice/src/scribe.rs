//! Writes down what is said, one piece after the other, for as long as the
//! user may speak. A piece is kept until its text is there, so a connection
//! that breaks costs no word.
use crate::capture::Sound;
use crate::dictation::{append, piece, Hints, SHORTEST};
use crate::service::{Connection, Failure, Key, Service, TRANSCRIPTION};
use crate::{pcm, worker};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::time::{sleep_until, Instant};

/// How long the text of a piece may take once that has been said.
const SILENT: Duration = Duration::from_millis(if cfg!(test) { 600 } else { 10_000 });
/// The words of a piece that is over come in one go. After so long a full stop
/// is its end.
const STOPS: Duration = Duration::from_millis(80);

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The words of the piece at hand so far. They can still change.
    Words(String),
    /// Whole sentences of the piece at hand, once that is over. The service
    /// takes a while longer to confirm the same words.
    Said(String),
    /// The text of the next piece, in the order in which they were said. It has
    /// only what follows on `Said`, and is empty where nobody has said a word.
    Text(String),
    /// The pieces at hand have no text. The next one is tried again.
    Failed(Failure),
}

enum Order {
    Hear(UnboundedReceiver<Sound>),
    Expect(Hints),
}

/// The application's end of it. Dropping it ends it.
pub struct Scribe {
    orders: UnboundedSender<Order>,
}

/// What it writes.
pub struct Events(UnboundedReceiver<Event>);

impl Events {
    pub async fn next(&mut self) -> Option<Event> {
        self.0.recv().await
    }
}

impl Scribe {
    pub fn start(service: Service, key: Key, hints: Hints) -> (Self, Events) {
        let (orders, inbox) = unbounded_channel();
        let (outbox, events) = unbounded_channel();
        let writing = Writing {
            service,
            key,
            hints,
            told: Hints::default(),
            events: outbox,
            pieces: VecDeque::new(),
            line: Line::Closed,
            failures: 0,
        };
        worker::spawn(writing.run(inbox));
        (Self { orders }, Events(events))
    }

    /// The next piece. It is over once nothing more comes of it.
    pub fn hear(&self, piece: UnboundedReceiver<Sound>) {
        let _ = self.orders.send(Order::Hear(piece));
    }

    /// Names that the user may say from now on.
    pub fn expect(&self, hints: Hints) {
        let _ = self.orders.send(Order::Expect(hints));
    }
}

struct Piece {
    /// None once it is over.
    sound: Option<UnboundedReceiver<Sound>>,
    kept: Vec<i16>,
    sent: usize,
    /// When the service got the last of it.
    asked: Option<Instant>,
    /// What the service calls it.
    item: Option<String>,
    words: String,
    /// When the last of them came.
    wrote: Option<Instant>,
    /// What was told before its text was there.
    said: String,
    text: Option<String>,
}

impl Piece {
    /// When its words can be told, unless more of them come.
    fn stops(&self) -> Option<Instant> {
        let is_whole = self.words.trim_end().ends_with(['.', '?', '!', '…']);
        let is_new = self.said.is_empty() && self.text.is_none();
        let asked = self.asked.filter(|_| is_whole && is_new)?;
        Some(self.wrote.map_or(asked, |wrote| wrote.max(asked)) + STOPS)
    }

    /// This without the words that were told before.
    fn rest(&self, text: &str) -> String {
        let said = self.said.split_whitespace().count();
        let words = text.split_whitespace().skip(said);
        words.collect::<Vec<_>>().join(" ")
    }
}

type Opening = Pin<Box<dyn Future<Output = Result<Connection, Failure>> + Send>>;

enum Line {
    Closed,
    Opening(Opening),
    Open(Connection),
}

async fn open(service: Service, key: Key, hints: Hints) -> Result<Connection, Failure> {
    let mut connection = Connection::open(&service, TRANSCRIPTION, &key).await?;
    connection.send(&settings(&hints));
    connection.until("session.updated").await?;
    Ok(connection)
}

fn settings(hints: &Hints) -> Value {
    json!({"type": "session.update", "session": {
        "type": "transcription",
        "audio": {"input": {
            "format": {"type": "audio/pcm", "rate": pcm::RATE},
            "transcription": hints.transcription(),
            "turn_detection": null,
        }},
    }})
}

struct Writing {
    service: Service,
    key: Key,
    hints: Hints,
    /// Those that the connection has been told.
    told: Hints,
    events: UnboundedSender<Event>,
    pieces: VecDeque<Piece>,
    line: Line,
    /// How often the connection has failed since the last text.
    failures: usize,
}

/// More sound of the piece that is being said, or nothing for ever.
async fn more(pieces: &mut VecDeque<Piece>) -> (usize, Option<Vec<i16>>) {
    let open = pieces.iter_mut().enumerate();
    let mut open = open.filter_map(|(n, piece)| Some((n, piece.sound.as_mut()?)));
    match open.next() {
        Some((n, sound)) => match sound.recv().await {
            Some(Sound::Samples(samples)) => (n, Some(samples)),
            Some(Sound::Another) => (n, Some(Vec::new())),
            Some(Sound::Ended(_)) | None => (n, None),
        },
        None => std::future::pending().await,
    }
}

impl Line {
    async fn next(&mut self) -> Result<Option<Value>, Failure> {
        match self {
            Self::Closed => std::future::pending().await,
            Self::Open(connection) => connection.next().await.map(Some),
            Self::Opening(opening) => {
                let connection = opening.await?;
                *self = Self::Open(connection);
                Ok(None)
            }
        }
    }
}

impl Writing {
    fn tell(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn open(&mut self) {
        let (service, key) = (self.service.clone(), self.key.clone());
        self.told = self.hints.clone();
        self.line = Line::Opening(Box::pin(open(service, key, self.hints.clone())));
    }

    async fn run(mut self, mut orders: UnboundedReceiver<Order>) {
        self.open();
        loop {
            if matches!(self.line, Line::Closed) && !self.pieces.is_empty() {
                self.open();
            }
            self.send();
            self.tell_texts();
            self.tell_sentences();
            let asked = self.pieces.iter().find_map(|piece| piece.asked);
            let silent = asked.map(|asked| asked + SILENT);
            let stops = self.pieces.front().and_then(Piece::stops);
            let far = Instant::now() + Duration::from_secs(3600);
            tokio::select! {
                order = orders.recv() => match order {
                    Some(Order::Hear(sound)) => self.pieces.push_back(Piece {
                        sound: Some(sound),
                        kept: Vec::new(),
                        sent: 0,
                        asked: None,
                        item: None,
                        words: String::new(),
                        wrote: None,
                        said: String::new(),
                        text: None,
                    }),
                    Some(Order::Expect(hints)) => self.hints = hints,
                    None => return,
                },
                (n, sound) = more(&mut self.pieces) => match sound {
                    Some(samples) => self.pieces[n].kept.extend(samples),
                    None => self.pieces[n].sound = None,
                },
                event = self.line.next() => match event {
                    Ok(None) => {}
                    Ok(Some(event)) => self.hear(&event),
                    Err(failure) => self.lost(failure),
                },
                () = sleep_until(silent.unwrap_or(far)) => self.lost(Failure::Silent),
                () = sleep_until(stops.unwrap_or(far)) => {}
            }
        }
    }

    /// Everything of the first piece goes out before anything of the next.
    fn send(&mut self) {
        let Line::Open(connection) = &self.line else {
            return;
        };
        if self.told != self.hints {
            self.told = self.hints.clone();
            connection.send(&settings(&self.hints));
        }
        let waiting = |piece: &&mut Piece| piece.asked.is_none() && piece.text.is_none();
        for at in self.pieces.iter_mut().filter(waiting) {
            let is_open = at.sound.is_some();
            while let Some(sound) = piece(&at.kept, at.sent, is_open) {
                connection.send(&append(sound));
                at.sent += sound.len();
            }
            if is_open {
                return;
            }
            // The service refuses less.
            if at.kept.len() < SHORTEST {
                connection.send(&json!({"type": "input_audio_buffer.clear"}));
                at.text = Some(String::new());
            } else {
                connection.send(&json!({"type": "input_audio_buffer.commit"}));
                at.asked = Some(Instant::now());
            }
        }
    }

    fn tell_texts(&mut self) {
        while let Some(piece) = self.pieces.pop_front_if(|it| it.text.is_some()) {
            let text = piece.text.as_deref().unwrap_or_default();
            self.tell(Event::Text(piece.rest(text)));
        }
    }

    /// Whoever waits for them gains the time that the service takes for the
    /// text.
    fn tell_sentences(&mut self) {
        let Some(piece) = self.pieces.front_mut() else {
            return;
        };
        if piece.stops().is_some_and(|stops| stops <= Instant::now()) {
            piece.said = piece.words.trim().to_owned();
            let said = piece.said.clone();
            self.tell(Event::Said(said));
        }
    }

    /// The connection has gone, or the service says nothing. The pieces that
    /// have no text go to another connection, once.
    fn lost(&mut self, failure: Failure) {
        self.line = Line::Closed;
        self.failures += 1;
        // Where whole sentences were told, only their confirmation is lost.
        for piece in self.pieces.iter_mut().filter(|it| !it.said.is_empty()) {
            piece.text.get_or_insert_with(|| piece.words.clone());
        }
        self.tell_texts();
        let is_final = failure.is_about_the_key() || failure == Failure::Limit;
        if self.pieces.is_empty() && !is_final {
            // The next piece opens another one.
            self.failures = 0;
            return;
        }
        if self.failures > 1 || is_final {
            // One that is still being said may be heard in full.
            self.pieces.retain(|piece| piece.sound.is_some());
            self.failures = 0;
            self.tell(Event::Failed(failure));
        }
        for piece in &mut self.pieces {
            (piece.sent, piece.asked, piece.item) = (0, None, None);
            piece.words.clear();
        }
    }

    /// The piece that an event is about. The service names one with its first
    /// word or its end, and they come in their order.
    fn piece(&mut self, event: &Value) -> Option<&mut Piece> {
        let item = event["item_id"].as_str()?;
        let known = |piece: &Piece| piece.item.as_deref() == Some(item);
        let new = |piece: &Piece| piece.item.is_none() && piece.text.is_none();
        let at = self.pieces.iter().position(known);
        let at = at.or_else(|| self.pieces.iter().position(new))?;
        let piece = &mut self.pieces[at];
        piece.item.get_or_insert_with(|| item.to_owned());
        Some(piece)
    }

    fn hear(&mut self, event: &Value) {
        let kind = event["type"].as_str().unwrap_or_default();
        match kind.rsplit_once('.').map_or(kind, |(_, end)| end) {
            "committed" => {
                self.piece(event);
            }
            "delta" => {
                if let Some(piece) = self.piece(event) {
                    piece
                        .words
                        .push_str(event["delta"].as_str().unwrap_or_default());
                    piece.wrote = Some(Instant::now());
                    let words = piece.rest(&piece.words);
                    self.tell(Event::Words(words));
                }
            }
            "completed" => {
                self.failures = 0;
                if let Some(piece) = self.piece(event) {
                    let text = event["transcript"].as_str().unwrap_or(&piece.words);
                    piece.text = Some(text.to_owned());
                    piece.asked = None;
                }
            }
            // Nobody can tell what was said, and the next piece may do.
            "failed" => {
                if let Some(piece) = self.piece(event) {
                    (piece.text, piece.asked) = (Some(String::new()), None);
                }
            }
            "error" => {
                let Line::Open(connection) = &self.line else {
                    return;
                };
                let failure = connection.failure(&event["error"]);
                self.lost(failure);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;

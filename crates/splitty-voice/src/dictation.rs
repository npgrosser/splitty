//! One recording that becomes text. The sound is kept until its text is
//! there, so a slow or broken connection costs no word.
mod silence;

use crate::capture::{Capture, CaptureError, Sound};
use crate::service::{Connection, Failure, Key, Service, TRANSCRIPTION};
use crate::{pcm, worker};
use base64::Engine as _;
use serde_json::{json, Value};
use silence::Silence;
use std::future::Future;
use std::pin::pin;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::time::{sleep_until, Instant};

/// The model that writes along while the user speaks.
pub(crate) const MODEL: &str = "gpt-live-transcribe";
/// A forgotten recording ends by itself.
const LONGEST: Duration = Duration::from_secs(5 * 60);
/// How long the service may say nothing once the recording is over.
const SILENT: Duration = Duration::from_millis(if cfg!(test) { 400 } else { 10_000 });
/// The service refuses less than this.
pub(crate) const SHORTEST: usize = pcm::samples(100);
/// In a long piece the service can stop writing and not tell, and the rest of
/// the words is lost. So a recording ends a piece of this length at a pause of
/// so many milliseconds. The first one is mostly the end of a sentence.
const CUTS: [(usize, usize); 2] = [(pcm::samples(15_000), 700), (pcm::samples(25_000), 300)];
/// One message holds this much, more where some has piled up.
const PIECE: usize = pcm::samples(40);
const HEAP: usize = pcm::samples(1000);
const METER: Duration = Duration::from_millis(50);

/// What the service gets to know besides the sound.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hints {
    pub languages: Vec<String>,
    pub names: Vec<String>,
}

impl Hints {
    pub fn new(languages: &[String], names: impl IntoIterator<Item = String>) -> Self {
        let mut hints = Self {
            languages: languages.to_vec(),
            names: Vec::new(),
        };
        for name in names {
            let Some(name) = hint(&name) else { continue };
            if hints.names.len() < 100 && !hints.names.contains(&name) {
                hints.names.push(name);
            }
        }
        hints
    }

    pub(crate) fn transcription(&self) -> Value {
        let mut options = json!({"model": MODEL});
        if !self.languages.is_empty() {
            options["languages"] = json!(self.languages);
        }
        if !self.names.is_empty() {
            options["keywords"] = json!(self.names);
        }
        options
    }
}

/// A name as a hint: programs set titles, and the service refuses the whole
/// session for a line break or an angle bracket in one of them.
fn hint(name: &str) -> Option<String> {
    let plain = name.replace(['<', '>'], " ");
    let plain = plain.replace(char::is_control, " ");
    let words: Vec<_> = plain.split_whitespace().collect();
    let short: String = words.join(" ").chars().take(60).collect();
    let short = short.trim_end();
    short
        .contains(char::is_alphanumeric)
        .then(|| short.to_owned())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The chosen microphone is not there, and the one that the system prefers
    /// records.
    Another,
    /// The microphone gives sound.
    Listening,
    /// How loud it is, from 0 to 1.
    Level(f32),
    /// All words so far. They can still change.
    Words(String),
    /// The recording is over, for this reason where the user did not end it.
    Over(Option<Ending>),
    /// The text of the whole recording, and the last event.
    Text(String),
    /// No text. The recording is still here. Before its end it goes on, and is
    /// sent again then. After that the user decides.
    Failed(Failure),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    Microphone(CaptureError),
    TooLong,
}

enum Order {
    Finish,
    Retry(Key),
}

/// A recording and what becomes of it. Dropping it discards both.
pub struct Dictation {
    orders: UnboundedSender<Order>,
}

/// What happens to it, up to its text.
pub struct Events(UnboundedReceiver<Event>);

impl Events {
    pub async fn next(&mut self) -> Option<Event> {
        self.0.recv().await
    }
}

impl Dictation {
    /// Opens the microphone and the connection side by side.
    pub fn start(
        service: Service,
        key: Key,
        microphone: Option<String>,
        hints: Hints,
    ) -> (Self, Events) {
        let (sender, sound) = unbounded_channel();
        let capture = Capture::start(microphone, sender);
        Self::of(service, key, hints, sound, Some(capture), LONGEST)
    }

    fn of(
        service: Service,
        key: Key,
        hints: Hints,
        sound: UnboundedReceiver<Sound>,
        capture: Option<Capture>,
        longest: Duration,
    ) -> (Self, Events) {
        let (orders, inbox) = unbounded_channel();
        let (outbox, events) = unbounded_channel();
        let recording = Recording {
            orders: inbox,
            events: outbox,
            sound,
            capture,
            is_open: true,
            kept: Vec::new(),
            ends: Vec::new(),
            silence: Silence::new(),
            until: Instant::now() + longest,
            meter: Meter::default(),
            writes_along: true,
        };
        worker::spawn(recording.run(service, key, hints));
        (Self { orders }, Events(events))
    }

    /// The user is done. The text follows.
    pub fn finish(&self) {
        let _ = self.orders.send(Order::Finish);
    }

    /// Send the recording again after a failure, with the key of now.
    pub fn retry(&self, key: Key) {
        let _ = self.orders.send(Order::Retry(key));
    }
}

/// Reports the level of a microphone, but not for every piece of sound.
#[derive(Default)]
pub(crate) struct Meter {
    loudest: f32,
    told: Option<Instant>,
}

impl Meter {
    /// Whether that is the first sound, and the level where it is time for it.
    pub fn hear(&mut self, sound: &[i16]) -> (bool, Option<f32>) {
        let first = self.told.is_none();
        self.loudest = self.loudest.max(pcm::level(sound));
        let now = Instant::now();
        if self.told.is_some_and(|told| now - told < METER) {
            return (false, None);
        }
        self.told = Some(now);
        (first, Some(std::mem::take(&mut self.loudest)))
    }
}

pub(crate) fn append(sound: &[i16]) -> Value {
    let bytes: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
    let audio = base64::engine::general_purpose::STANDARD.encode(bytes);
    json!({"type": "input_audio_buffer.append", "audio": audio})
}

/// Whether a piece of this many samples ends with a silence of so many
/// milliseconds.
fn is_piece(samples: usize, silence: usize) -> bool {
    let mut cuts = CUTS.iter();
    cuts.any(|(least, pause)| samples >= *least && silence >= *pause)
}

/// The next message of what is not sent yet. The last one may be short.
pub(crate) fn piece(kept: &[i16], sent: usize, is_open: bool) -> Option<&[i16]> {
    let rest = &kept[sent..];
    let enough = if is_open { PIECE } else { 1 };
    (rest.len() >= enough).then(|| &rest[..rest.len().min(HEAP)])
}

struct Recording {
    orders: UnboundedReceiver<Order>,
    events: UnboundedSender<Event>,
    sound: UnboundedReceiver<Sound>,
    capture: Option<Capture>,
    is_open: bool,
    kept: Vec<i16>,
    /// Where the pieces of it end, up to the one that is being spoken.
    ends: Vec<usize>,
    silence: Silence,
    until: Instant,
    meter: Meter,
    /// Whether the user sees the words as they come.
    writes_along: bool,
}

/// What the service has written of a piece.
struct Written {
    /// What the service calls the piece.
    item: String,
    words: String,
    is_final: bool,
}

/// What it has written of all pieces.
fn all_words(pieces: &[Written]) -> String {
    let words = pieces.iter().map(|piece| piece.words.trim());
    let words = words.filter(|words| !words.is_empty());
    words.collect::<Vec<_>>().join(" ")
}

/// Nobody wants the text any more.
struct Discarded;

enum Problem {
    Discarded,
    Failed(Failure),
}

impl From<Discarded> for Problem {
    fn from(_: Discarded) -> Self {
        Self::Discarded
    }
}

impl From<Failure> for Problem {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

impl Recording {
    async fn run(mut self, service: Service, mut key: Key, hints: Hints) {
        loop {
            match self.transcribe(&service, &key, &hints).await {
                Ok(text) => return self.tell(Event::Text(text)),
                Err(Problem::Discarded) => return,
                Err(Problem::Failed(failure)) => self.tell(Event::Failed(failure)),
            }
            // The words so far are on display until the whole text is there.
            self.writes_along = false;
            let was_open = self.is_open;
            loop {
                match self.go_on().await {
                    Err(Discarded) => return,
                    Ok(Some(new)) => {
                        key = new;
                        break;
                    }
                    Ok(None) if was_open && !self.is_open => break,
                    Ok(None) => {}
                }
            }
        }
    }

    fn tell(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn close(&mut self, ending: Option<Ending>) {
        if !std::mem::take(&mut self.is_open) {
            return;
        }
        self.capture = None;
        while let Ok(sound) = self.sound.try_recv() {
            if let Sound::Samples(samples) = sound {
                self.kept.extend(samples);
            }
        }
        self.tell(Event::Over(ending));
    }

    /// The next thing that happens to the recording, and the key where the user
    /// wants another attempt.
    async fn go_on(&mut self) -> Result<Option<Key>, Discarded> {
        tokio::select! {
            order = self.orders.recv() => match order {
                Some(Order::Finish) => self.close(None),
                Some(Order::Retry(key)) => return Ok(Some(key)),
                None => return Err(Discarded),
            },
            sound = self.sound.recv(), if self.is_open => match sound {
                Some(Sound::Another) => self.tell(Event::Another),
                Some(Sound::Samples(samples)) => {
                    let (first, level) = self.meter.hear(&samples);
                    let silence = self.silence.hear(&samples);
                    self.kept.extend(samples);
                    if is_piece(self.rest(), silence) {
                        self.ends.push(self.kept.len());
                    }
                    if first {
                        self.tell(Event::Listening);
                    }
                    if let Some(level) = level {
                        self.tell(Event::Level(level));
                    }
                }
                Some(Sound::Ended(error)) => self.close(Some(Ending::Microphone(error))),
                None => self.close(Some(Ending::Microphone(CaptureError::Lost))),
            },
            () = sleep_until(self.until), if self.is_open => self.close(Some(Ending::TooLong)),
        }
        Ok(None)
    }

    /// Goes on recording until `other` is there. None where the recording is
    /// over before that and holds nothing.
    async fn beside<T>(&mut self, other: impl Future<Output = T>) -> Result<Option<T>, Discarded> {
        let mut other = pin!(other);
        while self.pieces() != Some(0) {
            tokio::select! {
                result = &mut other => return Ok(Some(result)),
                step = self.go_on() => { step?; }
            }
        }
        Ok(None)
    }

    /// How long the piece after the last pause is.
    fn rest(&self) -> usize {
        self.kept.len() - self.ends.last().copied().unwrap_or(0)
    }

    /// How many pieces there are, once the recording is over.
    fn pieces(&self) -> Option<usize> {
        let has_rest = self.rest() >= SHORTEST;
        (!self.is_open).then(|| self.ends.len() + usize::from(has_rest))
    }

    async fn transcribe(
        &mut self,
        service: &Service,
        key: &Key,
        hints: &Hints,
    ) -> Result<String, Problem> {
        let opening = async {
            let mut connection = Connection::open(service, TRANSCRIPTION, key).await?;
            connection.send(&json!({"type": "session.update", "session": {
                "type": "transcription",
                "audio": {"input": {
                    "format": {"type": "audio/pcm", "rate": pcm::RATE},
                    "transcription": hints.transcription(),
                    "turn_detection": null,
                }},
            }}));
            connection.until("session.updated").await?;
            Ok::<_, Failure>(connection)
        };
        let Some(opened) = self.beside(opening).await? else {
            return Ok(String::new());
        };
        let mut connection = opened?;
        let (mut sent, mut asked) = (0, 0);
        // When the service had everything, or last said something after that.
        let mut waits = None;
        let mut written: Vec<Written> = Vec::new();
        loop {
            let all = self.pieces();
            if all == Some(written.iter().filter(|piece| piece.is_final).count()) {
                return Ok(all_words(&written));
            }
            // All of a piece goes out before anything of the next.
            loop {
                let end = self.ends.get(asked).copied();
                let is_over = end.is_some() || all.is_some_and(|all| asked < all);
                let known = &self.kept[..end.unwrap_or(self.kept.len())];
                if let Some(sound) = piece(known, sent, !is_over) {
                    connection.send(&append(sound));
                    sent += sound.len();
                } else if is_over {
                    connection.send(&json!({"type": "input_audio_buffer.commit"}));
                    asked += 1;
                } else {
                    break;
                }
            }
            if all == Some(asked) {
                waits.get_or_insert_with(Instant::now);
            }
            let silent = waits.unwrap_or(self.until) + SILENT;
            let event = tokio::select! {
                event = connection.next() => event?,
                step = self.go_on() => {
                    step?;
                    continue;
                }
                () = sleep_until(silent), if waits.is_some() => {
                    return Err(Failure::Silent.into());
                }
            };
            waits = waits.map(|_| Instant::now());
            let kind = event["type"].as_str().unwrap_or_default();
            if matches!(
                kind,
                "error" | "conversation.item.input_audio_transcription.failed"
            ) {
                return Err(connection.failure(&event["error"]).into());
            }
            // The service names a piece with its first words or its end, and
            // the pieces come in their order.
            let Some(item) = event["item_id"].as_str() else {
                continue;
            };
            let at = written.iter().position(|piece| piece.item == item);
            let at = at.unwrap_or_else(|| {
                written.push(Written {
                    item: item.to_owned(),
                    words: String::new(),
                    is_final: false,
                });
                written.len() - 1
            });
            let piece = &mut written[at];
            match kind {
                "conversation.item.input_audio_transcription.delta" => {
                    let words = event["delta"].as_str().unwrap_or_default();
                    piece.words.push_str(words);
                    if self.writes_along {
                        self.tell(Event::Words(all_words(&written)));
                    }
                }
                "conversation.item.input_audio_transcription.completed" => {
                    if let Some(text) = event["transcript"].as_str() {
                        text.clone_into(&mut piece.words);
                    }
                    piece.is_final = true;
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests;

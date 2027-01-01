//! The open ear of a conversation. It hands over what is said, one piece at a
//! time, and finds on this computer where somebody speaks. Only the one who
//! takes a piece from the events gets its sound, and nothing else that the
//! microphone hears goes anywhere.
use crate::capture::{Capture, CaptureError, Sound};
use crate::dictation::Meter;
use crate::pcm::{self, Resampler};
use std::collections::VecDeque;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

/// What the detector of speech takes at once: 16 ms at 16 kHz.
const FRAME: usize = 256;
/// The same piece at the rate of the service.
const PIECE: usize = pcm::samples(16);

/// How many frames there are in so many milliseconds.
const fn frames(milliseconds: usize) -> usize {
    milliseconds / 16
}

/// So sure the detector has to be that somebody speaks, and that they still do.
const SPEAKS: f32 = 0.5;
const GOES_ON: f32 = 0.3;
/// Shorter silence is a part of a word.
const GAP: usize = frames(100);
/// Shorter sounds are no words.
const WORD: usize = frames(80);
/// A piece is over after this silence. Whoever only takes a breath goes on in
/// the next one, and whoever takes the pieces finds out what belongs together.
const PAUSE: usize = frames(320);
/// So long before the first word that was noticed a piece begins. Now and then
/// the detector misses the begin of a word.
const LEAD: usize = frames(500);
/// The longest way back to the begin of a piece.
const KEPT: usize = LEAD + frames(1500);
/// The service gets no longer piece at once.
const LONGEST: usize = frames(30_000);

#[derive(Debug)]
pub enum Event {
    /// The chosen microphone is not there, and the one that the system prefers
    /// is open.
    Another,
    /// The microphone is open.
    Listens,
    /// How loud it is, from 0 to 1.
    Level(f32),
    /// Somebody speaks, and this is what they say until they pause.
    Speaks(UnboundedReceiver<Sound>),
    Pauses,
    /// The microphone is gone, and this is over.
    Ended(CaptureError),
}

/// An open ear. Dropping it closes the microphone.
pub struct Ear {
    _capture: Capture,
}

/// What it hears.
pub struct Events(UnboundedReceiver<Event>);

impl Events {
    pub async fn next(&mut self) -> Option<Event> {
        self.0.recv().await
    }
}

impl Ear {
    /// Opens the microphone. Everything that is said counts from now on.
    pub fn start(microphone: Option<String>) -> (Self, Events) {
        let (sender, mut sound) = unbounded_channel();
        let capture = Capture::start(microphone, sender);
        let (outbox, events) = unbounded_channel();
        let listening = move || {
            let mut listening = Listening::new(detector());
            while let Some(sound) = sound.blocking_recv() {
                let events = match sound {
                    Sound::Samples(samples) => listening.hear(&samples),
                    Sound::Another => vec![Event::Another],
                    Sound::Ended(error) => {
                        let _ = outbox.send(Event::Ended(error));
                        return;
                    }
                };
                for event in events {
                    if outbox.send(event).is_err() {
                        return;
                    }
                }
            }
        };
        let thread = std::thread::Builder::new().name("splitty-ear".into());
        let _ = thread.spawn(listening);
        (Self { _capture: capture }, Events(events))
    }
}

/// Tells how sure it is that somebody speaks in a frame.
fn detector() -> impl FnMut(&[i16; FRAME]) -> f32 {
    let mut detector = earshot::Detector::default_boxed();
    move |frame| detector.predict(*frame).as_f32()
}

/// Something that is being said.
struct Piece {
    since: usize,
    sound: UnboundedSender<Sound>,
}

struct Listening<S> {
    speech: S,
    lower: Resampler,
    /// Sound at the rate of the service that is no whole piece yet, and the
    /// last pieces.
    rest: Vec<i16>,
    pieces: VecDeque<Vec<i16>>,
    /// The same at 16 kHz that is no frame yet.
    low: Vec<i16>,
    /// The number of this frame.
    now: usize,
    /// Frames since somebody last spoke.
    quiet: usize,
    /// When the words at hand began, and how many frames of them were speech.
    words: Option<(usize, usize)>,
    /// What came before this frame was handed over.
    from: usize,
    piece: Option<Piece>,
    has_begun: bool,
    meter: Meter,
}

impl<S: FnMut(&[i16; FRAME]) -> f32> Listening<S> {
    fn new(speech: S) -> Self {
        Self {
            speech,
            lower: Resampler::new(pcm::RATE, 16_000),
            rest: Vec::new(),
            pieces: VecDeque::new(),
            low: Vec::new(),
            now: 0,
            quiet: PAUSE,
            words: None,
            from: 0,
            piece: None,
            has_begun: false,
            meter: Meter::default(),
        }
    }

    fn hear(&mut self, samples: &[i16]) -> Vec<Event> {
        let mut events = Vec::new();
        if !std::mem::replace(&mut self.has_begun, true) {
            events.push(Event::Listens);
        }
        events.extend(self.meter.hear(samples).1.map(Event::Level));
        self.rest.extend(samples);
        while self.rest.len() >= PIECE {
            let piece: Vec<i16> = self.rest.drain(..PIECE).collect();
            self.low.extend(self.lower.push(&piece));
            self.pieces.push_back(piece);
            if self.pieces.len() > KEPT {
                self.pieces.pop_front();
            }
            if self.low.len() >= FRAME {
                let frame: Vec<i16> = self.low.drain(..FRAME).collect();
                self.frame(&frame, &mut events);
            }
        }
        events
    }

    fn frame(&mut self, frame: &[i16], events: &mut Vec<Event>) {
        self.now += 1;
        let Ok(frame) = frame.try_into() else { return };
        let enough = if self.quiet < GAP { GOES_ON } else { SPEAKS };
        if (self.speech)(frame) >= enough {
            self.quiet = 0;
            self.words.get_or_insert((self.now, 0)).1 += 1;
        } else {
            self.quiet += 1;
            if self.quiet >= GAP {
                self.words = None;
            }
        }
        match &self.piece {
            // Who takes the pieces may have lost interest in this one.
            Some(piece) => {
                let sound = self.pieces.back().cloned().unwrap_or_default();
                let _ = piece.sound.send(Sound::Samples(sound));
            }
            None => {
                let begun = self.words.filter(|(_, spoken)| *spoken >= WORD);
                let Some((since, _)) = begun else { return };
                let first = since.saturating_sub(LEAD).max(self.from);
                let (sound, receiver) = unbounded_channel();
                let back = (self.now - first).min(self.pieces.len());
                for piece in self.pieces.range(self.pieces.len() - back..) {
                    let _ = sound.send(Sound::Samples(piece.clone()));
                }
                events.push(Event::Speaks(receiver));
                let since = self.now;
                self.piece = Some(Piece { since, sound });
            }
        }
        let is_long = |piece: &Piece| self.now >= piece.since + LONGEST;
        if self.quiet >= PAUSE || self.piece.as_ref().is_some_and(is_long) {
            (self.piece, self.from) = (None, self.now);
            events.push(Event::Pauses);
        }
    }
}

#[cfg(test)]
mod tests;

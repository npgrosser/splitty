use super::*;
use tokio::sync::mpsc::error::TryRecvError;

const VOICE: i16 = 1000;

/// Takes the first sample of a piece at its word.
fn told(frame: &[i16; FRAME]) -> f32 {
    f32::from(u8::from(frame.iter().any(|sample| *sample > VOICE / 2)))
}

struct Room {
    ear: Listening<fn(&[i16; FRAME]) -> f32>,
    events: Vec<&'static str>,
    pieces: Vec<UnboundedReceiver<Sound>>,
}

impl Room {
    fn new() -> Self {
        Self {
            ear: Listening::new(told),
            events: Vec::new(),
            pieces: Vec::new(),
        }
    }

    fn takes(&mut self, event: Event) {
        self.events.push(match event {
            Event::Another => "another",
            Event::Listens => "listens",
            Event::Level(_) => return,
            Event::Speaks(piece) => {
                self.pieces.push(piece);
                "speaks"
            }
            Event::Pauses => "pauses",
            Event::Ended(_) => "ended",
        });
    }

    /// So many milliseconds of one sound, in the pieces of a microphone.
    fn hears(&mut self, level: i16, milliseconds: usize) -> &mut Self {
        let sound = vec![level; pcm::samples(milliseconds)];
        for piece in sound.chunks(pcm::samples(10)) {
            for event in self.ear.hear(piece) {
                self.takes(event);
            }
        }
        self
    }

    fn told(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.events)
    }

    /// How many milliseconds of the voice and of silence the first piece has.
    fn piece(&mut self) -> [usize; 2] {
        let mut piece = self.pieces.remove(0);
        let mut samples = Vec::new();
        loop {
            match piece.try_recv() {
                Ok(Sound::Samples(piece)) => samples.extend(piece),
                Ok(other) => panic!("{other:?}"),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        let count = |level| {
            let of_level = samples.iter().filter(|sample| **sample == level);
            of_level.count() * 1000 / pcm::RATE as usize
        };
        [count(VOICE), count(0)]
    }
}

fn is_near(value: usize, expected: usize, room: usize) -> bool {
    value.abs_diff(expected) <= room
}

#[test]
fn a_conversation_comes_in_pieces() {
    let mut room = Room::new();
    room.hears(0, 700).hears(VOICE, 50).hears(0, 500);
    assert_eq!(room.told(), ["listens"], "a click is no word");
    room.hears(VOICE, 800).hears(0, 200).hears(VOICE, 400);
    assert_eq!(room.told(), ["speaks"], "a short pause ends nothing");
    room.hears(0, 400);
    assert_eq!(room.told(), ["pauses"]);
    room.hears(VOICE, 600).hears(0, 1000);
    assert_eq!(room.told(), ["speaks", "pauses"]);
    let [voice, silence] = room.piece();
    assert!(is_near(voice, 800 + 400, 40), "{voice}");
    assert!(is_near(silence, 500 + 200 + 320, 90), "{silence}");
    let [voice, silence] = room.piece();
    assert!(is_near(voice, 600, 40), "{voice}");
    assert!(silence < 500, "{silence}: nothing is heard twice");
}

#[test]
fn whoever_speaks_at_once_is_heard_from_the_first_word_on() {
    let mut room = Room::new();
    room.hears(VOICE, 900).hears(0, 400);
    assert_eq!(room.told(), ["listens", "speaks", "pauses"]);
    let [voice, _] = room.piece();
    assert!(is_near(voice, 900, 40), "{voice}");
}

#[test]
fn a_piece_has_an_end() {
    let mut room = Room::new();
    room.hears(0, 500).hears(VOICE, 40_000);
    assert_eq!(room.told(), ["listens", "speaks", "pauses", "speaks"]);
    let [voice, _] = room.piece();
    assert!(is_near(voice, 30_000, 200), "{voice}");
    let [voice, _] = room.piece();
    assert!(is_near(voice, 10_000, 200), "{voice}");
}

/// The microphone of other tests, where nobody speaks.
#[test]
fn a_quiet_hum_is_no_speech() {
    let hum = crate::capture::hum().repeat(200);
    let events = Listening::new(detector()).hear(&hum);
    let speaks = |event: &Event| matches!(event, Event::Speaks(_));
    assert!(!events.iter().any(speaks));
}

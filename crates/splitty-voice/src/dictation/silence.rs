//! Tells on this computer how long nobody has spoken.
use crate::pcm::{Resampler, RATE};

/// What the detector of speech takes at once: 16 ms at 16 kHz.
const FRAME: usize = 256;
/// So sure it has to be that somebody still speaks.
const SPEAKS: f32 = 0.3;

pub(super) struct Silence {
    detector: Box<earshot::Detector>,
    lower: Resampler,
    /// Sound at 16 kHz that is no whole frame yet.
    rest: Vec<i16>,
    milliseconds: usize,
}

impl Silence {
    pub fn new() -> Self {
        Self {
            detector: earshot::Detector::default_boxed(),
            lower: Resampler::new(RATE, 16_000),
            rest: Vec::new(),
            milliseconds: 0,
        }
    }

    /// How many milliseconds of it there are at the end of this sound.
    pub fn hear(&mut self, sound: &[i16]) -> usize {
        self.rest.extend(self.lower.push(sound));
        let (frames, rest) = self.rest.as_chunks::<FRAME>();
        for frame in frames {
            let speaks = self.detector.predict(*frame).as_f32() >= SPEAKS;
            self.milliseconds = if speaks { 0 } else { self.milliseconds + 16 };
        }
        self.rest = rest.to_vec();
        self.milliseconds
    }
}

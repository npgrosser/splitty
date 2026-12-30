//! Sound as the speech service takes it: 24 kHz, one channel, 16 bits.
use std::f64::consts::PI;

pub const RATE: u32 = 24_000;
/// Zero crossings of the filter on each side; more make its edge steeper.
const CROSSINGS: f64 = 16.;
/// The part of the band that passes. The rest is for the edge of the filter.
const PASSES: f64 = 0.92;

/// How many samples a recording of this many milliseconds has.
pub const fn samples(milliseconds: usize) -> usize {
    RATE as usize * milliseconds / 1000
}

/// How loud a piece of sound is, from 0 for silence to 1 for a loud voice.
pub fn level(sound: &[i16]) -> f32 {
    if sound.is_empty() {
        return 0.;
    }
    let sum: f64 = sound.iter().map(|s| f64::from(*s).powi(2)).sum();
    let loudness = (sum / sound.len() as f64).sqrt() / f64::from(i16::MAX);
    // Speech lies between about -50 and -10 dB of full scale.
    let decibels = 20. * loudness.max(1e-6).log10();
    ((decibels + 50.) / 40.).clamp(0., 1.) as f32
}

/// Turns the interleaved samples of a microphone into that, piece by piece.
pub struct Converter {
    channels: usize,
    /// The channels of a frame that is not complete yet.
    frame: Vec<f32>,
    resampler: Resampler,
}

impl Converter {
    pub fn new(rate: u32, channels: usize) -> Self {
        let channels = channels.max(1);
        Self {
            channels,
            frame: Vec::with_capacity(channels),
            resampler: Resampler::new(rate.max(1), RATE),
        }
    }

    pub fn push(&mut self, samples: impl Iterator<Item = f32>) -> Vec<i16> {
        for sample in samples {
            self.frame.push(sample);
            if self.frame.len() == self.channels {
                let sum: f32 = self.frame.drain(..).sum();
                self.resampler.input.push(sum / self.channels as f32);
            }
        }
        self.resampler.take()
    }
}

/// A filter of its own for each place that a sample of the result can have
/// between two samples of the source.
pub(crate) struct Resampler {
    filters: Vec<Vec<f32>>,
    /// The source moves on by `step / filters.len()` for each sample.
    step: usize,
    /// The place of the next sample, counted from the first of `input`.
    at: usize,
    input: Vec<f32>,
}

impl Resampler {
    pub(crate) fn new(from: u32, to: u32) -> Self {
        let divisor = gcd(from, to);
        let (places, step) = ((to / divisor) as usize, (from / divisor) as usize);
        // Whatever lies above half of the lower rate would come back as noise.
        let cutoff = (f64::from(to) / f64::from(from)).min(1.) * PASSES;
        let reach = (CROSSINGS / cutoff).ceil() as usize;
        let filter = |place: usize| {
            let offset = place as f64 / places as f64;
            let taps: Vec<f64> = (0..2 * reach)
                .map(|tap| {
                    let distance = tap as f64 - (reach - 1) as f64 - offset;
                    let window = 0.5 + 0.5 * (PI * distance / reach as f64).cos();
                    sinc(cutoff * distance) * window
                })
                .collect();
            let sum: f64 = taps.iter().sum();
            taps.iter().map(|tap| (tap / sum) as f32).collect()
        };
        Self {
            filters: (0..places).map(filter).collect(),
            step,
            at: 0,
            // Silence before the first sample, so that it counts in full.
            input: vec![0.; reach - 1],
        }
    }

    /// The next samples at the other rate.
    pub(crate) fn push(&mut self, samples: &[i16]) -> Vec<i16> {
        let samples = samples.iter().map(|s| f32::from(*s) / f32::from(i16::MAX));
        self.input.extend(samples);
        self.take()
    }

    fn take(&mut self) -> Vec<i16> {
        let places = self.filters.len();
        let taps = self.filters[0].len();
        let mut result = Vec::new();
        while self.at / places + taps <= self.input.len() {
            let from = self.at / places;
            let filter = &self.filters[self.at % places];
            let source = &self.input[from..from + taps];
            let sum: f32 = source.iter().zip(filter).map(|(s, f)| s * f).sum();
            result.push((sum.clamp(-1., 1.) * f32::from(i16::MAX)).round() as i16);
            self.at += self.step;
        }
        let used = (self.at / places).min(self.input.len());
        self.input.drain(..used);
        self.at -= used * places;
        result
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0. {
        1.
    } else {
        (PI * x).sin() / (PI * x)
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hertz: f64, seconds: f64) -> Vec<f32> {
        let sample = |n| (2. * PI * hertz * f64::from(n) / f64::from(rate)).sin() as f32 * 0.5;
        (0..(f64::from(rate) * seconds) as u32)
            .map(sample)
            .collect()
    }

    /// The strongest value away from both ends, where the filter has all of it.
    fn peak(sound: &[i16]) -> f32 {
        let inner = &sound[200..sound.len() - 200];
        let peak = inner.iter().map(|s| s.unsigned_abs()).max().unwrap();
        f32::from(peak) / f32::from(i16::MAX)
    }

    #[test]
    fn a_tone_keeps_its_length_and_strength_at_every_rate_of_a_microphone() {
        for rate in [16_000, 24_000, 44_100, 48_000, 96_000] {
            let sound = Converter::new(rate, 1).push(tone(rate, 440., 1.).into_iter());
            let missing = RATE as usize - sound.len();
            assert!(missing < 60, "{rate}: {missing} samples missing");
            assert!(
                (peak(&sound) - 0.5).abs() < 0.01,
                "{rate}: {}",
                peak(&sound)
            );
            let crossings = sound.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
            assert!((438..=441).contains(&crossings), "{rate}: {crossings}");
        }
    }

    #[test]
    fn what_the_lower_rate_cannot_hold_does_not_come_back_as_noise() {
        let sound = Converter::new(48_000, 1).push(tone(48_000, 15_000., 1.).into_iter());
        assert!(peak(&sound) < 0.002, "{}", peak(&sound));
    }

    #[test]
    fn channels_become_one_also_where_a_piece_ends_within_a_frame() {
        let stereo: Vec<f32> = tone(48_000, 440., 0.5)
            .into_iter()
            .flat_map(|s| [s, 0.])
            .collect();
        let whole = Converter::new(48_000, 2).push(stereo.iter().copied());
        assert!((peak(&whole) - 0.25).abs() < 0.01);
        let mut converter = Converter::new(48_000, 2);
        let pieces: Vec<i16> = stereo
            .chunks(333)
            .flat_map(|piece| converter.push(piece.iter().copied()))
            .collect();
        assert_eq!(pieces, whole);
    }

    #[test]
    fn a_level_tells_silence_from_a_voice() {
        assert_eq!(level(&[]), 0.);
        assert_eq!(level(&[0; 480]), 0.);
        let voice: Vec<i16> = tone(RATE, 200., 0.1)
            .iter()
            .map(|s| (s * 6000.) as i16)
            .collect();
        assert!((0.4..0.9).contains(&level(&voice)), "{}", level(&voice));
        assert_eq!(level(&[i16::MAX; 480]), 1.);
    }
}

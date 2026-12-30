//! The microphone. It is open exactly as long as its [`Capture`] exists.
use std::sync::mpsc::{channel, Receiver, Sender};
use tokio::sync::mpsc::UnboundedSender;

// Compiled for tests as well, so that the checks of the workspace see them.
#[cfg(target_os = "linux")]
#[cfg_attr(feature = "test-util", allow(dead_code))]
mod pulse;
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[cfg_attr(feature = "test-util", allow(dead_code))]
mod windows_macos;

#[cfg(all(not(feature = "test-util"), target_os = "linux"))]
use pulse as system;
#[cfg(all(
    not(feature = "test-util"),
    any(target_os = "macos", target_os = "windows")
))]
use windows_macos as system;

/// A quiet hum, so that no test hears what is said beside the computer, or the
/// recording at a path that ends in `.wav`. There is no other microphone. The
/// first sound of the hum is enough for a text.
#[cfg(feature = "test-util")]
mod system {
    use super::*;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    const HUM: &str = "hum";

    pub fn record(
        microphone: Option<&str>,
        output: Output,
        closed: &Receiver<()>,
    ) -> Result<(), CaptureError> {
        let recording = microphone.filter(|path| path.ends_with(".wav"));
        if microphone.is_some_and(|id| recording.is_none() && id != HUM) {
            output.is_another();
        }
        let sound: Vec<_> = match recording {
            Some(path) => {
                let file = std::fs::read(path).map_err(|_| CaptureError::Missing)?;
                let (samples, _) = file.get(44..).unwrap_or_default().as_chunks();
                let samples = samples.iter().map(|bytes| i16::from_le_bytes(*bytes));
                samples.collect()
            }
            None => Vec::new(),
        };
        let mut pieces = sound.chunks(480);
        let hum = hum();
        let mut first = Some(hum.repeat(10));
        let piece = Duration::from_millis(20);
        while closed.recv_timeout(piece) == Err(RecvTimeoutError::Timeout) {
            let piece = pieces.next().map(<[i16]>::to_vec);
            output.send(match (piece, recording) {
                (Some(piece), _) => piece,
                (None, Some(_)) => vec![0; 480],
                (None, None) => first.take().unwrap_or_else(|| hum.clone()),
            });
        }
        Ok(())
    }

    pub fn microphones() -> Vec<Microphone> {
        vec![Microphone {
            id: HUM.into(),
            name: HUM.into(),
        }]
    }
}

#[cfg(not(any(
    feature = "test-util",
    target_os = "linux",
    target_os = "macos",
    target_os = "windows"
)))]
mod system {
    use super::*;
    pub fn record(_: Option<&str>, _: Output, _: &Receiver<()>) -> Result<(), CaptureError> {
        Err(CaptureError::Missing)
    }
    pub fn microphones() -> Vec<Microphone> {
        Vec::new()
    }
}

/// A microphone that the user can choose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Microphone {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CaptureError {
    #[error("There is no microphone.")]
    Missing,
    #[error("The system does not let Splitty use the microphone.")]
    Refused,
    #[error("The microphone is gone.")]
    Lost,
    #[error("The microphone does not open: {0}")]
    Broken(String),
}

/// What the microphone of a test gives again and again.
#[cfg(any(test, feature = "test-util"))]
pub(crate) fn hum() -> Vec<i16> {
    (0..480)
        .map(|n| if n % 48 < 24 { 40 } else { -40 })
        .collect()
}

/// What a microphone gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sound {
    /// The chosen microphone is not there. What follows is from the one that
    /// the system prefers.
    Another,
    /// A piece as [`crate::pcm`] describes it.
    Samples(Vec<i16>),
    /// There is no more.
    Ended(CaptureError),
}

/// Where the samples of a system go.
pub(crate) struct Output(UnboundedSender<Sound>);

impl Output {
    fn is_another(&self) {
        let _ = self.0.send(Sound::Another);
    }

    fn send(&self, samples: Vec<i16>) {
        if !samples.is_empty() {
            let _ = self.0.send(Sound::Samples(samples));
        }
    }
}

/// An open microphone. Dropping it closes the microphone.
pub struct Capture {
    _open: Sender<()>,
}

impl Capture {
    /// Opens the microphone with this ID, or the one the system prefers where
    /// there is none or it is gone. Everything it has to say arrives at `sound`.
    pub fn start(microphone: Option<String>, sound: UnboundedSender<Sound>) -> Self {
        let (open, closed) = channel();
        let output = Output(sound.clone());
        let recording = move || {
            if let Err(error) = system::record(microphone.as_deref(), output, &closed) {
                let _ = sound.send(Sound::Ended(error));
            }
        };
        // Opening a device can take long, and some systems bind it to the
        // thread that did.
        let thread = std::thread::Builder::new().name("splitty-microphone".into());
        let _ = thread.spawn(recording);
        Self { _open: open }
    }
}

/// The microphones of this computer. It can take a moment.
pub fn microphones() -> Vec<Microphone> {
    system::microphones()
}

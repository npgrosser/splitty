//! Linux: the protocol of PulseAudio. The server converts the sound itself.
use super::*;
use crate::pcm;
use futures_executor::block_on as wait;
use pulseaudio::protocol::stream::{BufferAttr, StreamFlags};
use pulseaudio::protocol::{
    ChannelMap, PulseError, RecordStreamParams, SampleFormat, SampleSpec, DEFAULT_SOURCE,
};
use pulseaudio::{Client, ClientError};
use std::ffi::CString;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

/// How much sound comes at once at most, so that words appear while speaking.
const PIECE: usize = pcm::samples(40);
/// How often the recording has to prove that it is still there.
const ALIVE: Duration = Duration::from_secs(1);

impl From<ClientError> for CaptureError {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::ServerUnavailable
            | ClientError::Io(_)
            | ClientError::ServerError(PulseError::NoEntity) => Self::Missing,
            ClientError::ServerError(PulseError::AccessDenied) => Self::Refused,
            ClientError::Disconnected => Self::Lost,
            error => Self::Broken(error.to_string()),
        }
    }
}

/// A monitor plays back what the speakers do. It is no microphone.
fn is_monitor(name: &[u8]) -> bool {
    name.ends_with(b".monitor")
}

pub fn record(
    microphone: Option<&str>,
    output: Output,
    closed: &Receiver<()>,
) -> Result<(), CaptureError> {
    let client = Client::from_env(c"Splitty")?;
    let chosen = microphone.and_then(|id| CString::new(id).ok());
    let sources = wait(client.list_sources())?;
    let source = match chosen {
        Some(id) if sources.iter().any(|source| source.name == id) => id,
        chosen => {
            let preferred = wait(client.server_info())?.default_source_name;
            let is_microphone = |name: &CString| !is_monitor(name.as_bytes());
            if !preferred.as_ref().is_some_and(is_microphone) {
                return Err(CaptureError::Missing);
            }
            if chosen.is_some() {
                output.is_another();
            }
            DEFAULT_SOURCE.to_owned()
        }
    };
    let params = RecordStreamParams {
        sample_spec: SampleSpec {
            format: SampleFormat::S16Le,
            channels: 1,
            sample_rate: pcm::RATE,
        },
        channel_map: ChannelMap::mono(),
        source_name: Some(source),
        buffer_attr: BufferAttr {
            fragment_size: (PIECE * 2) as u32,
            ..Default::default()
        },
        flags: StreamFlags {
            adjust_latency: true,
            // Nobody has chosen another microphone. The recording ends with
            // this one.
            no_move: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut odd: Option<u8> = None;
    let sink = move |bytes: &[u8]| {
        let bytes: Vec<u8> = odd
            .take()
            .into_iter()
            .chain(bytes.iter().copied())
            .collect();
        let (samples, rest) = bytes.as_chunks();
        odd = rest.first().copied();
        output.send(samples.iter().map(|b| i16::from_le_bytes(*b)).collect());
    };
    let stream = wait(client.create_record_stream(params, sink))?;
    loop {
        match closed.recv_timeout(ALIVE) {
            // The library does not tell that the server has ended the stream.
            Err(RecvTimeoutError::Timeout) => {
                if wait(stream.timing_info()).is_err() {
                    return Err(CaptureError::Lost);
                }
            }
            _ => return Ok(()),
        }
    }
}

pub fn microphones() -> Vec<Microphone> {
    let Ok(client) = Client::from_env(c"Splitty") else {
        return Vec::new();
    };
    let sources = wait(client.list_sources()).unwrap_or_default();
    let sources = sources
        .into_iter()
        .filter(|source| !is_monitor(source.name.as_bytes()));
    sources
        .map(|source| {
            let id = source.name.to_string_lossy().into_owned();
            let name = source.description.as_ref();
            Microphone {
                name: name.map_or_else(|| id.clone(), |name| name.to_string_lossy().into_owned()),
                id,
            }
        })
        .collect()
}

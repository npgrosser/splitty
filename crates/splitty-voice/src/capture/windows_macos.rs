//! Windows (WASAPI) and macOS (Core Audio).
use super::*;
use crate::pcm::Converter;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Device, Error, ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig,
    SupportedStreamConfig,
};

impl From<Error> for CaptureError {
    fn from(error: Error) -> Self {
        match error.kind() {
            ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable => Self::Missing,
            ErrorKind::PermissionDenied => Self::Refused,
            ErrorKind::StreamInvalidated => Self::Lost,
            _ => Self::Broken(error.to_string()),
        }
    }
}

pub fn record(
    microphone: Option<&str>,
    output: Output,
    closed: &Receiver<()>,
) -> Result<(), CaptureError> {
    let host = cpal::default_host();
    let chosen = microphone
        .and_then(|id| id.parse().ok())
        .and_then(|id| host.device_by_id(&id));
    let is_another = microphone.is_some() && chosen.is_none();
    let device = chosen
        .or_else(|| host.default_input_device())
        .ok_or(CaptureError::Missing)?;
    let supported = device.default_input_config()?;
    if is_another {
        output.is_another();
    }
    listen(&device, &supported, output, closed)
}

fn listen(
    device: &Device,
    supported: &SupportedStreamConfig,
    output: Output,
    closed: &Receiver<()>,
) -> Result<(), CaptureError> {
    let config = supported.config();
    let (failed, failure) = channel();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => open::<f32>(device, config, output, failed),
        SampleFormat::I16 => open::<i16>(device, config, output, failed),
        SampleFormat::I32 => open::<i32>(device, config, output, failed),
        SampleFormat::U16 => open::<u16>(device, config, output, failed),
        SampleFormat::F64 => open::<f64>(device, config, output, failed),
        format => return Err(CaptureError::Broken(format!("it gives {format}"))),
    }?;
    stream.play()?;
    // Either end closes it.
    loop {
        match closed.recv_timeout(std::time::Duration::from_millis(50)) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(error) = failure.try_recv() {
                    return Err(match error {
                        CaptureError::Missing => CaptureError::Lost,
                        error => error,
                    });
                }
            }
            _ => return Ok(()),
        }
    }
}

fn open<T: SizedSample>(
    device: &Device,
    config: StreamConfig,
    output: Output,
    failed: Sender<CaptureError>,
) -> Result<cpal::Stream, Error>
where
    f32: FromSample<T>,
{
    let mut converter = Converter::new(config.sample_rate, config.channels.into());
    let sound = move |samples: &[T], _: &cpal::InputCallbackInfo| {
        let samples = samples.iter().map(|s| f32::from_sample_(*s));
        output.send(converter.push(samples));
    };
    let problem = move |error: Error| match error.kind() {
        // The sound goes on.
        ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => {}
        _ => {
            let _ = failed.send(error.into());
        }
    };
    device.build_input_stream(config, sound, problem, None)
}

pub fn microphones() -> Vec<Microphone> {
    let Ok(devices) = cpal::default_host().input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|device| {
            Some(Microphone {
                id: device.id().ok()?.to_string(),
                name: device.description().ok()?.name().to_owned(),
            })
        })
        .collect()
}

/// Windows lets a program listen to what the speakers play, in the same way as
/// to a microphone. So this needs neither one nor a sound.
#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use crate::pcm;
    use std::time::Duration;
    use tokio::sync::mpsc::unbounded_channel;

    #[test]
    fn a_device_is_heard_at_the_rate_of_the_service() {
        let Some(speakers) = cpal::default_host().default_output_device() else {
            return;
        };
        let supported = speakers.default_output_config().unwrap();
        assert_eq!(supported.sample_format(), SampleFormat::F32);
        // Without anything to play there is nothing to hear either.
        let silence = |samples: &mut [f32], _: &cpal::OutputCallbackInfo| samples.fill(0.);
        let playing = speakers
            .build_output_stream(supported.config(), silence, |_| {}, None)
            .unwrap();
        playing.play().unwrap();

        let (sender, mut sound) = unbounded_channel();
        let (open, closed) = channel::<()>();
        let listening =
            std::thread::spawn(move || listen(&speakers, &supported, Output(sender), &closed));
        std::thread::sleep(Duration::from_millis(1500));
        drop(open);
        assert_eq!(listening.join().unwrap(), Ok(()));
        let mut heard = 0;
        while let Ok(Sound::Samples(samples)) = sound.try_recv() {
            heard += samples.len();
        }
        assert!(heard > pcm::samples(900), "{heard}");
        assert!(heard < pcm::samples(1700), "{heard}");
    }
}

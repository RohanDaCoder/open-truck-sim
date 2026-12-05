//! Sound card output through `cpal` (Apache-2.0): WASAPI on Windows, ALSA on
//! Linux, CoreAudio on macOS.
//!
//! The device's callback thread is the mixer's thread: each callback calls
//! [`Mixer::render`] and copies the stereo result to the device's channels.
//! The mixer runs at the device's own sample rate, so nothing is resampled
//! twice.

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::mixer::{self, Config, Handle, Mixer};

/// Frames rendered per inner step of a callback (a callback of any size is cut into these).
const CHUNK: usize = 1024;

/// An open output device. Sound stops when this is dropped.
pub struct Output {
    _stream: cpal::Stream,
    pub device_name: String,
    pub rate: u32,
    pub channels: u16,
}

/// Opens the default output device and starts a mixer on its callback
/// thread. `config.rate` is replaced by the device's rate.
pub fn open(config: Config) -> Result<(Handle, Output)> {
    let host = cpal::default_host();
    let device = host.default_output_device().context("no sound output device")?;
    let device_name = device.description().map_or_else(|_| "?".into(), |d| d.name().to_string());
    let supported = device.default_output_config().with_context(|| format!("{device_name}: no default output format"))?;
    let format = supported.sample_format();
    let stream_config: cpal::StreamConfig = supported.into();
    let rate = stream_config.sample_rate;
    let channels = stream_config.channels;
    let (handle, mixer) = mixer::new(Config { rate, ..config });
    let on_error = |e| eprintln!("audio device: {e}");
    let stream = match format {
        cpal::SampleFormat::F32 => {
            let mut feed = Feed::new(mixer, channels);
            device.build_output_stream(stream_config.clone(), move |out: &mut [f32], _: &cpal::OutputCallbackInfo| feed.fill(out, |s| s), on_error, None)
        }
        cpal::SampleFormat::I16 => {
            let mut feed = Feed::new(mixer, channels);
            device.build_output_stream(stream_config.clone(), move |out: &mut [i16], _: &cpal::OutputCallbackInfo| feed.fill(out, |s| (s * 32767.0) as i16), on_error, None)
        }
        cpal::SampleFormat::U16 => {
            let mut feed = Feed::new(mixer, channels);
            device.build_output_stream(stream_config.clone(), move |out: &mut [u16], _: &cpal::OutputCallbackInfo| feed.fill(out, |s| ((s * 32767.0) as i32 + 32768) as u16), on_error, None)
        }
        other => bail!("{device_name}: sample format {other:?} is not supported"),
    }
    .map_err(|e| anyhow!("{device_name}: {e}"))?;
    stream.play().map_err(|e| anyhow!("{device_name}: {e}"))?;
    Ok((handle, Output { _stream: stream, device_name, rate, channels }))
}

/// The mixer plus the scratch buffer the callback renders into.
struct Feed {
    mixer: Mixer,
    channels: usize,
    scratch: Box<[f32]>,
}

impl Feed {
    fn new(mixer: Mixer, channels: u16) -> Feed {
        Feed { mixer, channels: usize::from(channels).max(1), scratch: vec![0.0; CHUNK * 2].into_boxed_slice() }
    }

    /// One device callback: `out` holds `channels` samples per frame.
    fn fill<T: Copy>(&mut self, out: &mut [T], convert: impl Fn(f32) -> T) {
        let ch = self.channels;
        let silence = convert(0.0);
        for part in out.chunks_mut(CHUNK * ch) {
            let frames = part.len() / ch;
            let stereo = &mut self.scratch[..frames * 2];
            self.mixer.render(stereo);
            for (frame, s) in part.chunks_exact_mut(ch).zip(stereo.chunks_exact(2)) {
                if ch == 1 {
                    frame[0] = convert((s[0] + s[1]) * 0.5);
                } else {
                    frame[0] = convert(s[0]);
                    frame[1] = convert(s[1]);
                    for extra in &mut frame[2..] {
                        *extra = silence;
                    }
                }
            }
        }
    }
}

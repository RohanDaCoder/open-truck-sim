//! Sound card output through `cpal` (Apache-2.0): WASAPI on Windows, ALSA on
//! Linux, CoreAudio on macOS.
//!
//! The device's callback thread is the mixer's thread: each callback calls
//! [`Mixer::render`] and copies the stereo result to the device's channels.
//! The mixer runs at the device's own sample rate, so nothing is resampled
//! twice.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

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
    /// How the callbacks ran so far.
    pub timing: Arc<CallbackTiming>,
}

/// Opens the default output device and starts a mixer on its callback
/// thread. `config.rate` is replaced by the device's rate.
pub fn open(config: Config) -> Result<(Handle, Output)> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .context("no sound output device")?;
    let device_name = device
        .description()
        .map_or_else(|_| "?".into(), |d| d.name().to_string());
    let supported = device
        .default_output_config()
        .with_context(|| format!("{device_name}: no default output format"))?;
    let format = supported.sample_format();
    let stream_config: cpal::StreamConfig = supported.into();
    let rate = stream_config.sample_rate;
    let channels = stream_config.channels;
    let (handle, mixer) = mixer::new(Config { rate, ..config });
    let timing = Arc::new(CallbackTiming::default());
    let on_error = {
        let timing = timing.clone();
        move |e| {
            timing.errors.fetch_add(1, Ordering::Relaxed);
            eprintln!("audio device: {e}");
        }
    };
    let stream = match format {
        cpal::SampleFormat::F32 => {
            let mut feed = Feed::new(mixer, channels, rate, timing.clone());
            device.build_output_stream(
                stream_config.clone(),
                move |out: &mut [f32], _: &cpal::OutputCallbackInfo| feed.fill(out, |s| s),
                on_error,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let mut feed = Feed::new(mixer, channels, rate, timing.clone());
            device.build_output_stream(
                stream_config.clone(),
                move |out: &mut [i16], _: &cpal::OutputCallbackInfo| {
                    feed.fill(out, |s| (s * 32767.0) as i16)
                },
                on_error,
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let mut feed = Feed::new(mixer, channels, rate, timing.clone());
            device.build_output_stream(
                stream_config.clone(),
                move |out: &mut [u16], _: &cpal::OutputCallbackInfo| {
                    feed.fill(out, |s| ((s * 32767.0) as i32 + 32768) as u16)
                },
                on_error,
                None,
            )
        }
        other => bail!("{device_name}: sample format {other:?} is not supported"),
    }
    .map_err(|e| anyhow!("{device_name}: {e}"))?;
    stream.play().map_err(|e| anyhow!("{device_name}: {e}"))?;
    Ok((
        handle,
        Output {
            _stream: stream,
            device_name,
            rate,
            channels,
            timing,
        },
    ))
}

/// The mixer plus the scratch buffer the callback renders into.
struct Feed {
    mixer: Mixer,
    channels: usize,
    scratch: Box<[f32]>,
    rate: u32,
    timing: Arc<CallbackTiming>,
    last_start: Option<Instant>,
    last_frames: usize,
}

impl Feed {
    fn new(mixer: Mixer, channels: u16, rate: u32, timing: Arc<CallbackTiming>) -> Feed {
        Feed {
            mixer,
            channels: usize::from(channels).max(1),
            scratch: vec![0.0; CHUNK * 2].into_boxed_slice(),
            rate,
            timing,
            last_start: None,
            last_frames: 0,
        }
    }

    /// One device callback: `out` holds `channels` samples per frame.
    fn fill<T: Copy>(&mut self, out: &mut [T], convert: impl Fn(f32) -> T) {
        let ch = self.channels;
        let silence = convert(0.0);
        let started = Instant::now();
        let rate = u64::from(self.rate);
        let buffer_ns = move |frames: usize| frames as u64 * 1_000_000_000 / rate;
        if let Some(last) = self.last_start {
            let gap = started.duration_since(last).as_nanos() as u64;
            self.timing.worst_gap_ns.fetch_max(gap, Ordering::Relaxed);
            // The device asked later than twice the sound it was last given lasts (plus 5 ms).
            if gap > 2 * buffer_ns(self.last_frames) + 5_000_000 {
                self.timing.late.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.last_start = Some(started);
        self.last_frames = out.len() / ch;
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
        let took = started.elapsed().as_nanos() as u64;
        let t = &self.timing;
        t.callbacks.fetch_add(1, Ordering::Relaxed);
        t.frames
            .fetch_add(self.last_frames as u64, Ordering::Relaxed);
        t.total_ns.fetch_add(took, Ordering::Relaxed);
        t.worst_ns.fetch_max(took, Ordering::Relaxed);
        // Filling the buffer took longer than the buffer plays: the device ran dry.
        if took > buffer_ns(self.last_frames) {
            t.overruns.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// How the device callbacks ran. Written by the audio thread with atomics
/// only; read from any thread.
///
/// WASAPI does not report underruns, so two counts stand in for them:
/// - `overruns`: callbacks that took longer to fill their buffer than the
///   buffer plays for. The device certainly ran dry.
/// - `late`: callbacks that started more than twice the previous buffer's
///   play time plus 5 ms after the previous one. The audio thread was kept
///   from running; the device probably ran dry.
#[derive(Debug, Default)]
pub struct CallbackTiming {
    pub callbacks: AtomicU64,
    pub frames: AtomicU64,
    pub total_ns: AtomicU64,
    pub worst_ns: AtomicU64,
    pub worst_gap_ns: AtomicU64,
    pub overruns: AtomicU64,
    pub late: AtomicU64,
    /// Stream errors the device reported.
    pub errors: AtomicU64,
}

impl std::fmt::Display for CallbackTiming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let get = |a: &AtomicU64| a.load(Ordering::Relaxed);
        let n = get(&self.callbacks).max(1);
        write!(
            f,
            "{} callbacks, {:.1} frames each; callback mean {:.1} us, worst {:.1} us; longest wait between callbacks {:.2} ms; underruns: {} overran their buffer, {} came late; device errors {}",
            get(&self.callbacks),
            get(&self.frames) as f64 / n as f64,
            get(&self.total_ns) as f64 / n as f64 / 1e3,
            get(&self.worst_ns) as f64 / 1e3,
            get(&self.worst_gap_ns) as f64 / 1e6,
            get(&self.overruns),
            get(&self.late),
            get(&self.errors)
        )
    }
}

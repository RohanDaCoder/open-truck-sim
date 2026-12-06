//! Sound for Open Truck Sim. `docs/audio.md` has the survey of the game's
//! sound data and the plan; this crate is the part that does not depend on it.
//!
//! - [`mixer`]: voices (gain, pitch, looping, 3D position, Doppler) mixed to
//!   stereo on the audio thread, fed from the game thread through a wait-free
//!   command queue. No allocation, lock or system call in the callback.
//! - [`limiter`]: the look-ahead limiter on the mixer's output.
//! - [`device`]: sound card output (feature `device`, on by default).
//! - [`decode`]: WAV, Ogg Vorbis and FSB5 sample decoders.
//! - [`fsb5`]: the sample table of an FMOD Studio `.bank` file.
//! - [`vorbis_setup`]: the Vorbis setup headers those samples need.
//!
//! ```no_run
//! use std::sync::Arc;
//! use wts_audio::{Config, Sound, VoiceParams};
//! let (mut audio, _output) = wts_audio::device::open(Config::default()).unwrap();
//! let tone: Vec<f32> = (0..48_000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.2).collect();
//! let tone = Arc::new(Sound::new(48_000, 1, tone));
//! let voice = audio.play(&tone, VoiceParams::default(), true).unwrap();
//! // Each game frame: move it, then take back the voices that ended.
//! audio.set(voice, VoiceParams { pitch: 1.5, ..VoiceParams::default() }).ok();
//! audio.collect();
//! ```

pub mod decode;
#[cfg(feature = "device")]
pub mod device;
pub mod fev;
pub mod fev_play;
pub mod fsb5;
pub mod limiter;
pub mod mixer;
pub mod vorbis_setup;

pub use mixer::{Command, Config, Handle, Listener, Mixer, QueueFull, Sound, Spatial, Stats, VoiceId, VoiceParams};

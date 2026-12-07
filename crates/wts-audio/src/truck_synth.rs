//! The truck sound that works today: synthesized loops driven by the truck's
//! state, with a few real one-shot samples from the player's install where a
//! sample can be picked by its name alone.
//!
//! Nothing in this file comes from the game. The loops are sums of sine waves
//! and filtered noise made at start-up:
//!
//! | Layer | What it is | Follows |
//! |---|---|---|
//! | engine, light load | firing frequency and 9 soft overtones | rpm (pitch), load (level down) |
//! | engine, full load | 40 strong overtones | rpm, load (level up): the brightness |
//! | idle roughness | one pulse per firing, each cylinder and each firing a little different | strongest at idle, fades by 1,100 rev/min |
//! | turbo whine | a 2 kHz whistle with a slow beat and hiss | boost (pitch and level) |
//! | exhaust brake | 30 flat overtones of the firing frequency | `engine_brake`, rpm |
//! | tires | band noise 120 Hz to 1.8 kHz | speed, surface |
//! | wind | low noise | speed squared |
//! | horn, blinker, gear clunk, air hiss, parking brake | short synthesized sounds | their events |
//!
//! The engine fires `cylinders / 2` times per turn (four-stroke), so the
//! loops are made at [`REF_RPM`] where every partial is a whole number of Hz
//! and a one-second loop has no seam. Playing a loop at pitch `rpm / REF_RPM`
//! puts its firing frequency where the engine's is.
//!
//! In the cab every loop is swapped for a low-passed, quieter copy (the
//! mixer has no filters yet, so the copies are made at start-up; their
//! corner moves with the pitch). The swap is a 0.12 s crossfade.
//!
//! Real samples ([`RealSamples`]) are decoded on a loader thread and replace
//! the synthesized one-shots from the moment they arrive.

use std::sync::{Arc, OnceLock};

use crate::decode;
use crate::fsb5::{Fsb5, bank_fsb5};
use crate::mixer::{Handle, Sound, VoiceId, VoiceParams};
use crate::truck_sound::{Surface, TruckSound, TruckSoundState, TurnSignal};

/// Frames per second of every synthesized sound.
pub const RATE: u32 = 48_000;
/// Engine speed the engine loops are made at: 20 turns a second.
pub const REF_RPM: f32 = 1200.0;
/// Blinker period, seconds (about 85 flashes a minute).
pub const BLINK_SECONDS: f32 = 0.7;

const MPH: f32 = 2.236_936;

/// A deterministic stream of numbers in 0..1, so the loops are the same every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    /// -1..1.
    fn signed(&mut self) -> f32 {
        self.next() * 2.0 - 1.0
    }
}

/// A second-order filter (the "Audio EQ Cookbook" forms).
#[derive(Clone, Copy)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
}

impl Biquad {
    fn lowpass(hz: f32, q: f32) -> Biquad {
        let w = std::f32::consts::TAU * hz / RATE as f32;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Biquad { b: [(1.0 - cos) * 0.5 / a0, (1.0 - cos) / a0, (1.0 - cos) * 0.5 / a0], a: [-2.0 * cos / a0, (1.0 - alpha) / a0] }
    }

    fn highpass(hz: f32, q: f32) -> Biquad {
        let w = std::f32::consts::TAU * hz / RATE as f32;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Biquad { b: [(1.0 + cos) * 0.5 / a0, -(1.0 + cos) / a0, (1.0 + cos) * 0.5 / a0], a: [-2.0 * cos / a0, (1.0 - alpha) / a0] }
    }

    /// Filters `x` in place. With `looped` the filter first runs once over the
    /// whole of `x` to settle, so the result still loops without a seam.
    fn run(&self, x: &mut [f32], looped: bool) {
        let (mut z1, mut z2) = (0.0f32, 0.0f32);
        let mut step = |s: f32| {
            let y = self.b[0] * s + z1;
            z1 = self.b[1] * s - self.a[0] * y + z2;
            z2 = self.b[2] * s - self.a[1] * y;
            y
        };
        if looped {
            for s in x.iter() {
                step(*s);
            }
        }
        for s in x.iter_mut() {
            *s = step(*s);
        }
    }
}

fn normalize(data: &mut [f32], peak: f32) {
    let top = data.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-9);
    for s in data {
        *s *= peak / top;
    }
}

fn sound(data: Vec<f32>) -> Arc<Sound> {
    Arc::new(Sound::new(RATE, 1, data))
}

/// `seconds` of sine waves at whole-number frequencies: it loops without a
/// seam. `partials` are (Hz, amplitude, phase in turns).
fn sines(partials: &[(u32, f32, f32)], seconds: u32) -> Vec<f32> {
    let mut data = vec![0.0f32; (RATE * seconds) as usize];
    for &(hz, amp, phase) in partials {
        let w = std::f64::consts::TAU * f64::from(hz) / f64::from(RATE);
        let p = f64::from(phase) * std::f64::consts::TAU;
        for (i, s) in data.iter_mut().enumerate() {
            *s += amp * (w * i as f64 + p).sin() as f32;
        }
    }
    data
}

/// `seconds` of white noise through `filters`, with its end faded into its
/// start (equal power, 50 ms) so that it loops.
fn noise_loop(rng: &mut Rng, seconds: f32, filters: &[Biquad]) -> Vec<f32> {
    let len = (RATE as f32 * seconds) as usize;
    let fade = RATE as usize / 20;
    let mut x: Vec<f32> = (0..len + fade).map(|_| rng.signed()).collect();
    for f in filters {
        f.run(&mut x, false);
    }
    // The first 50 ms also hold the filters' start-up; they are faded in.
    for i in 0..fade {
        let t = i as f32 / fade as f32;
        x[i] = x[i] * t.sqrt() + x[len + i] * (1.0 - t).sqrt();
    }
    x.truncate(len);
    x
}

/// A low-passed copy of a loop.
fn muffled(loop_: &Arc<Sound>, hz: f32) -> Arc<Sound> {
    let mut data = loop_.data.to_vec();
    Biquad::lowpass(hz, 0.7).run(&mut data, true);
    sound(data)
}

// Indices into `SynthBank::loops`: outside copy, then the cab's copy.
const LOW: usize = 0;
const HIGH: usize = 2;
const ROUGH: usize = 4;
const JAKE: usize = 6;
const TIRE: usize = 8;
const WIND: usize = 10;
const TURBO: usize = 12;
const LOOPS: usize = 13;

/// Every synthesized sound. Made once, shared by every [`SynthTruck`].
pub struct SynthBank {
    pub cylinders: u32,
    loops: [Arc<Sound>; LOOPS],
    clunk: Arc<Sound>,
    hiss: Arc<Sound>,
    parking: Arc<Sound>,
    blinker: Arc<Sound>,
    horn: Arc<Sound>,
}

impl SynthBank {
    /// Firings per engine turn of a four-stroke engine.
    pub fn firings_per_turn(cylinders: u32) -> f32 {
        cylinders.max(1) as f32 * 0.5
    }

    /// Builds the loops for an engine of `cylinders` (6 for the trucks' inline sixes).
    pub fn new(cylinders: u32) -> SynthBank {
        let cylinders = cylinders.clamp(1, 16);
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        // At 1200 rev/min: 20 turns a second, half that per cylinder.
        let fire = 10 * cylinders;

        // Light load: the firing note and soft overtones.
        let low: Vec<_> = (1..=10u32).map(|n| (fire * n, 1.0 / (n * n) as f32, rng.next())).collect();
        // Full load: many strong overtones, and a little between them.
        let mut high: Vec<_> = (1..=40u32).map(|n| (fire * n, 1.0 / (n as f32).powf(1.1) * if n == 1 { 1.6 } else { 1.0 }, rng.next())).collect();
        high.extend((1..=5u32).map(|n| (fire * n + fire / 2, 0.05, rng.next())));
        // Exhaust brake: a flat, harsh row of overtones.
        let jake: Vec<_> = (1..=30u32).map(|n| (fire * n, 1.0 / (n as f32).powf(0.6) * if n == 1 { 1.5 } else { 1.0 }, rng.next())).collect();
        let mut low = sines(&low, 1);
        let mut high = sines(&high, 1);
        let mut jake = sines(&jake, 1);
        normalize(&mut low, 0.5);
        normalize(&mut high, 0.5);
        normalize(&mut jake, 0.5);

        // Idle roughness: four seconds of firings. Each cylinder has its own
        // strength and each firing varies a little more, which is what puts
        // energy between the firing overtones and makes an idle lumpy.
        let rough = {
            let seconds = 4u32;
            let len = (RATE * seconds) as usize;
            let mut data = vec![0.0f32; len];
            let per_cylinder: Vec<f32> = (0..cylinders).map(|_| 1.0 + 0.22 * rng.signed()).collect();
            let ring = std::f32::consts::TAU * (fire * 2) as f32 / RATE as f32;
            let pulse = RATE as usize * 3 / 100;
            for k in 0..fire * seconds {
                let amp = per_cylinder[(k % cylinders) as usize] * (1.0 + 0.3 * rng.signed());
                let at = (u64::from(k) * u64::from(RATE) / u64::from(fire)) as usize;
                for j in 0..pulse {
                    let t = j as f32;
                    data[(at + j) % len] += amp * (-t / (0.006 * RATE as f32)).exp() * (ring * t).sin();
                }
            }
            normalize(&mut data, 0.5);
            data
        };

        // Turbo: a whistle with a 13 Hz beat, and hiss above 3 kHz.
        let turbo = {
            let mut data = sines(&[(2000, 1.0, 0.0), (2013, 0.3, 0.3), (4000, 0.25, 0.6)], 1);
            let hiss = noise_loop(&mut rng, 1.0, &[Biquad::highpass(3000.0, 0.7)]);
            for (s, h) in data.iter_mut().zip(&hiss) {
                *s += 0.35 * h;
            }
            normalize(&mut data, 0.5);
            data
        };
        let mut tire = noise_loop(&mut rng, 3.0, &[Biquad::highpass(120.0, 0.7), Biquad::lowpass(1800.0, 0.7)]);
        normalize(&mut tire, 0.5);
        let mut wind = noise_loop(&mut rng, 4.0, &[Biquad::highpass(60.0, 0.7), Biquad::lowpass(900.0, 0.5), Biquad::lowpass(2500.0, 0.7)]);
        normalize(&mut wind, 0.5);

        let (low, high, rough, jake, tire, wind) = (sound(low), sound(high), sound(rough), sound(jake), sound(tire), sound(wind));
        let loops = [
            low.clone(),
            muffled(&low, 500.0),
            high.clone(),
            muffled(&high, 500.0),
            rough.clone(),
            muffled(&rough, 500.0),
            jake.clone(),
            muffled(&jake, 500.0),
            tire.clone(),
            muffled(&tire, 400.0),
            wind.clone(),
            muffled(&wind, 600.0),
            sound(turbo),
        ];

        // One-shots.
        let burst = |rng: &mut Rng, seconds: f32, decay: f32, hz: f32| -> Vec<f32> {
            let mut x: Vec<f32> = (0..(RATE as f32 * seconds) as usize).map(|_| rng.signed()).collect();
            Biquad::highpass(hz, 0.7).run(&mut x, false);
            for (i, s) in x.iter_mut().enumerate() {
                let t = i as f32 / RATE as f32;
                *s *= (t / 0.004).min(1.0) * (-t / decay).exp() * ((seconds - t) / 0.02).clamp(0.0, 1.0);
            }
            x
        };
        let thump = |rng: &mut Rng, seconds: f32| -> Vec<f32> {
            let mut x: Vec<f32> = (0..(RATE as f32 * seconds) as usize)
                .map(|i| {
                    let t = i as f32 / RATE as f32;
                    (std::f32::consts::TAU * 95.0 * t).sin() * (-t / 0.03).exp() + 0.4 * rng.signed() * (-t / 0.004).exp()
                })
                .collect();
            Biquad::lowpass(1800.0, 0.7).run(&mut x, false);
            x
        };
        let mut clunk = thump(&mut rng, 0.16);
        normalize(&mut clunk, 0.5);
        let mut hiss = burst(&mut rng, 0.45, 0.11, 2500.0);
        normalize(&mut hiss, 0.5);
        // Parking brake: the valve's clunk, then a longer rush of air.
        let mut parking = burst(&mut rng, 0.9, 0.25, 1800.0);
        normalize(&mut parking, 0.4);
        for (p, c) in parking.iter_mut().zip(&clunk) {
            *p += c;
        }
        normalize(&mut parking, 0.5);
        // Blinker: a tick, and a lower tock half a period later.
        let blinker = {
            let mut data = vec![0.0f32; (RATE as f32 * BLINK_SECONDS) as usize];
            for (at, hz) in [(0usize, 2400.0f32), (data.len() / 2, 1700.0)] {
                for j in 0..RATE as usize / 50 {
                    let t = j as f32 / RATE as f32;
                    data[at + j] += (std::f32::consts::TAU * hz * t).sin() * (-t / 0.0015).exp();
                }
            }
            normalize(&mut data, 0.5);
            data
        };
        // Horn: two notes a major third apart, each with 12 overtones.
        let horn = {
            let mut partials = Vec::new();
            for base in [311u32, 392] {
                partials.extend((1..=12u32).map(|n| (base * n, 1.0 / (n as f32).powf(0.8), rng.next())));
            }
            let mut data = sines(&partials, 1);
            normalize(&mut data, 0.5);
            data
        };
        SynthBank { cylinders, loops, clunk: sound(clunk), hiss: sound(hiss), parking: sound(parking), blinker: sound(blinker), horn: sound(horn) }
    }
}

/// A real sample and the gain that brings its peak to the level the
/// synthesized one-shot it replaces has.
pub type Sample = (Arc<Sound>, f32);

/// One-shot samples decoded from the player's own install at run time. Any
/// of them may be missing; the synthesized sound plays then.
#[derive(Default)]
pub struct RealSamples {
    /// `air_brake_1` .. `air_brake_7` of `sound/truck/effects.bank`.
    pub air: Vec<Sample>,
    /// `gear_air_1` .. `gear_air_3` of the same bank.
    pub gear: Vec<Sample>,
    /// `handbrake_1` of the truck's own bank.
    pub parking: Option<Sample>,
    /// `blinker_on` and `blinker_off` of `sound/truck/interior_blinkers.bank`, laid into one loop.
    pub blinker: Option<Sample>,
    /// The first sample named `*horn*` in the bank `sound/truck/default/horn_default.soundref` points at.
    pub horn: Option<Sample>,
    /// `reverse` of `sound/truck/effects.bank` (event `effects/reverse`): the backing-up beeper, looped.
    pub reverse: Option<Sample>,
    /// `clunk`, `clunk_off` and `trailer_cables_connecting` of the same bank
    /// (events `effects/hook_attach`, `effects/hook_detach`, `effects/trailer_cables`).
    pub hook_attach: Option<Sample>,
    pub hook_detach: Option<Sample>,
    pub cables: Option<Sample>,
    /// `start` and `stop` of the truck's own bank (events `engine/engine`, tracks of the engine's play parameter).
    pub engine_start: Option<Sample>,
    pub engine_stop: Option<Sample>,
    /// `wiper_up` and `wiper_down` of `sound/truck/interior_wipers.bank` (events `interior/wipers_up`, `interior/wipers_down`).
    pub wiper_up: Option<Sample>,
    pub wiper_down: Option<Sample>,
    /// `ahorn_w900_start`, `ahorn_w900_loop`, `ahorn_w900_stop` of the bank `sound/truck/default/air_horn_default.soundref`
    /// points at (event `horn_air/default`): the start, the looped note while N is held, the tail after it.
    pub air_horn: Option<[Sample; 3]>,
    /// One line for the log: what was found where.
    pub summary: String,
}

/// Every named sample of a bank that `want` accepts, decoded.
fn bank_samples(bank: &[u8], want: &dyn Fn(&str) -> bool) -> Vec<(String, Sound)> {
    let mut out = Vec::new();
    for range in bank_fsb5(bank).unwrap_or_default() {
        let image = &bank[range];
        let Ok(fsb) = Fsb5::parse(image) else { continue };
        for (k, s) in fsb.samples.iter().enumerate() {
            let Some(name) = s.name.as_deref() else { continue };
            if want(name) {
                if let Ok(sound) = decode::fsb5_sample(image, &fsb, k) {
                    out.push((name.to_string(), sound));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The first channel of a sound.
fn mono(s: &Sound) -> Vec<f32> {
    s.data.iter().step_by(s.channels as usize).copied().collect()
}

/// Peak level (linear, full scale 1) each real one-shot plays at before the cab factor: the peak of the game's
/// own event rendered from its bank with the event's volume and sample choice applied (`bank_levels` example),
/// The numbers below are the sample level set here (before the mixer), 1.43 times the post-mixer dBFS in the comments,
/// because the mixer's centre pan takes 3 dB off a mono sample (checked: ours then reads within 0.5 dB of the bank
/// render, `wav_events`;
/// `docs/sound.md` "Levels from the bank data", 2026-12-07). The event renders hold no bus or distance, so a
/// sound of the outside bus is scaled by `CAB_OUTSIDE` when the camera is in the cab (`interior_sound_volume`
/// 0.25 of `def/game_data.sii`).
mod peak {
    pub const HORN: f32 = 0.77; // -5.3 dBFS, horn/default
    pub const AIR_HORN: f32 = 1.0; // -0.2 dBFS, horn_air/default (start, loop and stop together; each sample is at most this)
    pub const AIR_BRAKE: f32 = 0.58; // -7.8 dBFS, effects/air_brake
    pub const GEAR: f32 = 0.23; // -16.1 dBFS, effects/air_gear_3 (air_gear and air_gear_2 render silent in the reader)
    pub const REVERSE: f32 = 0.14; // -20.4 dBFS, effects/reverse
    pub const HOOK_ATTACH: f32 = 0.64; // -6.9 dBFS, effects/hook_attach
    pub const CABLES: f32 = 0.93; // -3.8 dBFS, effects/trailer_cables
    pub const HOOK_DETACH: f32 = 0.63; // -7.1 dBFS, effects/hook_detach
    pub const WIPER_UP: f32 = 0.14; // -20.2 dBFS, interior/wipers_up
    pub const WIPER_DOWN: f32 = 0.16; // -19.1 dBFS, interior/wipers_down
    pub const BLINKER: f32 = 0.36; // -12.0 dBFS, interior/blinker_on (the off tick is -15.7)
    pub const PARKING: f32 = 0.50; // -9.0 dBFS, interior/stick_park_brake (off: -10.7)
    pub const ENGINE_START: f32 = 0.44; // -10.1 dBFS, engine/engine with play at 1
    pub const ENGINE_STOP: f32 = 0.44; // same as the start (the stop is the same event)
    /// Outside-bus sounds heard from the cab.
    pub const CAB_OUTSIDE: f32 = 0.25;
}

fn leveled(s: Sound, peak: f32) -> Sample {
    let top = s.data.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-4);
    (Arc::new(s), (peak / top).min(4.0))
}

impl RealSamples {
    /// Reads and decodes what can be found. `read` returns a file of the
    /// game's archives by path (no leading slash), or `None`. `truck_bank` is
    /// the truck's own bank, for example `sound/truck/kenworth_w900.bank`.
    /// Slow (file reads, Vorbis decoding): call it on a loader thread.
    pub fn load(read: &dyn Fn(&str) -> Option<Vec<u8>>, truck_bank: &str) -> RealSamples {
        let mut r = RealSamples::default();
        let mut found: Vec<String> = Vec::new();
        let mut missing: Vec<&str> = Vec::new();
        if let Some(bank) = read("sound/truck/effects.bank") {
            let numbered = |name: &str, stem: &str, max: u32| name.strip_prefix(stem).and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| (1..=max).contains(&n));
            r.air = bank_samples(&bank, &|n| numbered(n, "air_brake_", 7)).into_iter().map(|(_, s)| leveled(s, peak::AIR_BRAKE)).collect();
            r.gear = bank_samples(&bank, &|n| numbered(n, "gear_air_", 3)).into_iter().map(|(_, s)| leveled(s, peak::GEAR)).collect();
            // No synthesized stand-in for these four: silent when the bank lacks them.
            for (slot, sample, name, level) in [(&mut r.reverse, "reverse", "reverse beeper", peak::REVERSE), (&mut r.hook_attach, "clunk", "trailer couple", peak::HOOK_ATTACH), (&mut r.hook_detach, "clunk_off", "trailer uncouple", peak::HOOK_DETACH), (&mut r.cables, "trailer_cables_connecting", "trailer cables", peak::CABLES)] {
                if let Some((_, s)) = bank_samples(&bank, &|n| n == sample).pop() {
                    *slot = Some(leveled(s, level));
                    found.push(format!("{name} ({sample}, effects.bank)"));
                }
            }
        }
        for (list, name) in [(&r.air, "air release"), (&r.gear, "gear change")] {
            if list.is_empty() {
                missing.push(name);
            } else {
                found.push(format!("{name} ({} samples, effects.bank)", list.len()));
            }
        }
        match read(truck_bank).and_then(|b| bank_samples(&b, &|n| n == "handbrake_1").pop()) {
            Some((_, s)) => {
                r.parking = Some(leveled(s, peak::PARKING));
                found.push(format!("parking brake (handbrake_1, {})", truck_bank.rsplit('/').next().unwrap_or(truck_bank)));
            }
            None => missing.push("parking brake"),
        }
        if let Some(bank) = read("sound/truck/interior_wipers.bank") {
            for (slot, sample, name, level) in [(&mut r.wiper_up, "wiper_up", "wipers out", peak::WIPER_UP), (&mut r.wiper_down, "wiper_down", "wipers back", peak::WIPER_DOWN)] {
                if let Some((_, s)) = bank_samples(&bank, &|n| n == sample).pop() {
                    *slot = Some(leveled(s, level));
                    found.push(format!("{name} ({sample}, interior_wipers.bank)"));
                }
            }
        }
        for (slot, sample, name, level) in [(&mut r.engine_start, "start", "engine start", peak::ENGINE_START), (&mut r.engine_stop, "stop", "engine stop", peak::ENGINE_STOP)] {
            if let Some((_, s)) = read(truck_bank).and_then(|b| bank_samples(&b, &|n| n == sample).pop()) {
                *slot = Some(leveled(s, level));
                found.push(format!("{name} ({sample}, {})", truck_bank.rsplit('/').next().unwrap_or(truck_bank)));
            }
        }
        let ticks = read("sound/truck/interior_blinkers.bank").map(|b| bank_samples(&b, &|n| n == "blinker_on" || n == "blinker_off")).unwrap_or_default();
        match (ticks.iter().find(|t| t.0 == "blinker_on"), ticks.iter().find(|t| t.0 == "blinker_off")) {
            (Some((_, on)), Some((_, off))) if on.rate == off.rate => {
                let mut data = vec![0.0f32; (on.rate as f32 * BLINK_SECONDS) as usize];
                let half = data.len() / 2;
                for (at, tick) in [(0, mono(on)), (half, mono(off))] {
                    for (d, s) in data[at..at + half].iter_mut().zip(&tick) {
                        *d += s;
                    }
                }
                r.blinker = Some(leveled(Sound::new(on.rate, 1, data), peak::BLINKER));
                found.push("turn signal (blinker_on, blinker_off, interior_blinkers.bank)".into());
            }
            _ => missing.push("turn signal"),
        }
        // The horn's bank is named by its .soundref: source="/path.bank#event".
        let horn_bank = read("sound/truck/default/horn_default.soundref").and_then(|b| {
            let text = String::from_utf8_lossy(&b).into_owned();
            let rest = text.split("source=\"").nth(1)?;
            Some(rest.split(['#', '"']).next()?.trim_start_matches('/').to_string())
        });
        match horn_bank.as_deref().and_then(|p| Some((p, read(p)?))).and_then(|(p, b)| Some((p, bank_samples(&b, &|n| n.contains("horn")).into_iter().next()?))) {
            Some((path, (name, s))) => {
                r.horn = Some(leveled(s, peak::HORN));
                found.push(format!("horn ({name}, {})", path.rsplit('/').next().unwrap_or(path)));
            }
            None => missing.push("horn"),
        }
        let air_bank = read("sound/truck/default/air_horn_default.soundref").and_then(|b| {
            let text = String::from_utf8_lossy(&b).into_owned();
            let rest = text.split("source=\"").nth(1)?;
            Some(rest.split(['#', '"']).next()?.trim_start_matches('/').to_string())
        });
        if let Some((path, bank)) = air_bank.and_then(|p| Some((p.clone(), read(&p)?))) {
            let pick = |part: &str| bank_samples(&bank, &|n| n.ends_with(part)).pop().map(|(_, s)| leveled(s, peak::AIR_HORN));
            if let (Some(a), Some(b), Some(c)) = (pick("_start"), pick("_loop"), pick("_stop")) {
                r.air_horn = Some([a, b, c]);
                found.push(format!("air horn (start, loop, stop, {})", path.rsplit('/').next().unwrap_or(&path)));
            }
        }
        r.summary = format!("real samples: {}; synthesized instead: {}", if found.is_empty() { "none".into() } else { found.join(", ") }, if missing.is_empty() { "nothing".into() } else { missing.join(", ") });
        r
    }
}

/// How many one-shots played from real samples and from the synthesizer.
#[derive(Debug, Default, Clone, Copy)]
pub struct ShotCounts {
    pub real: u32,
    pub synth: u32,
}

/// Selectable layers for offline measurement (`level_compare`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SynthLayer {
    Engine,
    Tire,
    Wind,
    Turbo,
    Jake,
}

/// Shared one-shot playback (gear clunk, parking brake, air hiss, blinker, horn).
pub(crate) struct OneShots {
    bank: Arc<SynthBank>,
    real: Arc<OnceLock<RealSamples>>,
    blinker: Option<VoiceId>,
    horn: Option<VoiceId>,
    reverse: Option<VoiceId>,
    air_horn: Option<VoiceId>,
    last_coupled: bool,
    last_engine: bool,
    last_cranking: bool,
    last_wiper: f32,
    started: bool,
    last_gear: i32,
    last_parking: bool,
    brake_peak: f32,
    since_hiss: f32,
    variant: usize,
    pub shots: ShotCounts,
}

impl OneShots {
    pub fn new(bank: Arc<SynthBank>, real: Arc<OnceLock<RealSamples>>) -> Self {
        Self {
            bank,
            real,
            blinker: None,
            horn: None,
            reverse: None,
            air_horn: None,
            last_coupled: false,
            last_engine: true,
            last_cranking: false,
            last_wiper: 0.0,
            started: false,
            last_gear: 0,
            last_parking: false,
            brake_peak: 0.0,
            since_hiss: 10.0,
            variant: 0,
            shots: ShotCounts::default(),
        }
    }

    fn shot(&mut self, audio: &mut Handle, real: Option<Sample>, synth: &Arc<Sound>, gain: f32) {
        let (sound, level) = match &real {
            Some((s, g)) => {
                self.shots.real += 1;
                (s, *g)
            }
            None => {
                self.shots.synth += 1;
                (synth, 1.0)
            }
        };
        audio.play(sound, VoiceParams { gain: gain * level, ..VoiceParams::default() }, false);
    }

    pub fn update(&mut self, audio: &mut Handle, s: &TruckSoundState, dt: f32, cab: f32) {
        let seat = |out: f32, ins: f32| out + (ins - out) * cab;
        if !self.started {
            self.started = true;
            (self.last_gear, self.last_parking, self.last_coupled, self.last_engine, self.last_cranking) = (s.gear, s.parking_brake, s.trailer_coupled, s.engine_on, s.cranking);
        }
        self.since_hiss += dt;
        if s.gear != self.last_gear {
            self.last_gear = s.gear;
            self.variant = self.variant.wrapping_add(1);
            let real = self.real.get().and_then(|r| if r.gear.is_empty() { None } else { Some(r.gear[self.variant % r.gear.len()].clone()) });
            let clunk = self.bank.clunk.clone();
            self.shot(audio, real, &clunk, seat(1.0, peak::CAB_OUTSIDE));
        }
        if s.parking_brake != self.last_parking {
            self.last_parking = s.parking_brake;
            let real = self.real.get().and_then(|r| r.parking.clone());
            let parking = self.bank.parking.clone();
            self.shot(audio, real, &parking, seat(0.3, 1.0));
        }
        let brake = s.brake.clamp(0.0, 1.0);
        self.brake_peak = if brake > 0.05 { self.brake_peak.max(brake) } else { self.brake_peak };
        let released = brake <= 0.05 && self.brake_peak >= 0.25;
        if (released || s.air_release) && self.since_hiss > 0.4 {
            let gain = if s.air_release { 1.0 } else { 0.45 + 0.55 * self.brake_peak };
            self.variant = self.variant.wrapping_add(1);
            let real = self.real.get().and_then(|r| if r.air.is_empty() { None } else { Some(r.air[self.variant % r.air.len()].clone()) });
            let hiss = self.bank.hiss.clone();
            self.shot(audio, real, &hiss, gain * s.air_pressure.clamp(0.0, 1.0) * seat(1.0, peak::CAB_OUTSIDE));
            self.since_hiss = 0.0;
        }
        if brake <= 0.05 {
            self.brake_peak = 0.0;
        }
        let blink_gain = seat(0.05, 1.0);
        match (s.turn_signal != TurnSignal::Off, self.blinker) {
            (true, None) => {
                let (sound, level) = self.real.get().and_then(|r| r.blinker.clone()).unwrap_or_else(|| (self.bank.blinker.clone(), 1.0));
                self.blinker = audio.play(&sound, VoiceParams { gain: blink_gain * level, ..VoiceParams::default() }, true);
            }
            (false, Some(id)) => {
                audio.stop(id, 0.01).ok();
                self.blinker = None;
            }
            _ => {}
        }
        // Starter when the crank begins (the sample holds the crank, the catch at about 1.05 s and the
        // run-up to idle; `engine_on` only turns true when the crank ends), shut-off when the engine stops.
        let starting = s.cranking && !self.last_cranking;
        let stopping = self.last_engine && !s.engine_on && !s.cranking;
        (self.last_cranking, self.last_engine) = (s.cranking, s.engine_on);
        if starting || stopping {
            let pick = self.real.get().and_then(|r| if starting { r.engine_start.clone() } else { r.engine_stop.clone() });
            if let Some((sound, level)) = pick {
                self.shots.real += 1;
                audio.play(&sound, VoiceParams { gain: level * seat(1.0, peak::CAB_OUTSIDE), ..VoiceParams::default() }, false);
            }
        }
        // Wipers: the out stroke starts when the sweep leaves its park, the back stroke at the outer edge.
        // The sound is the cab's (the bank routes both events to the interior bus), so outside it is faint.
        let (w0, w1) = (self.last_wiper, s.wiper_phase);
        self.last_wiper = w1;
        let (out, back) = ((w0 <= 0.0 && w1 > 0.0), (w0 < 0.5 && w1 >= 0.5));
        if out || back {
            let pick = self.real.get().and_then(|r| if out { r.wiper_up.clone() } else { r.wiper_down.clone() });
            if let Some((sound, level)) = pick {
                self.shots.real += 1;
                audio.play(&sound, VoiceParams { gain: level * seat(0.08, 1.0), ..VoiceParams::default() }, false);
            }
        }
        // Backing-up beeper: loops while reverse is selected and the engine runs. Outside the cab; quieter inside.
        match (s.gear < 0 && s.engine_on, self.reverse) {
            (true, None) => {
                if let Some((sound, level)) = self.real.get().and_then(|r| r.reverse.clone()) {
                    self.reverse = audio.play(&sound, VoiceParams { gain: level * seat(1.0, peak::CAB_OUTSIDE), ..VoiceParams::default() }, true);
                }
            }
            (false, Some(id)) => {
                audio.stop(id, 0.03).ok();
                self.reverse = None;
            }
            _ => {}
        }
        // Trailer: the fifth wheel's clunk and the cables on coupling, the release clunk on uncoupling.
        if s.trailer_coupled != self.last_coupled {
            self.last_coupled = s.trailer_coupled;
            let picks = self.real.get().map(|r| if s.trailer_coupled { [r.hook_attach.clone(), r.cables.clone()] } else { [r.hook_detach.clone(), None] });
            for (sound, level) in picks.into_iter().flatten().flatten() {
                self.shots.real += 1;
                audio.play(&sound, VoiceParams { gain: level * seat(1.0, peak::CAB_OUTSIDE), ..VoiceParams::default() }, false);
            }
        }
        // Air horn (N): the start, then the looped note while held, then the stop tail.
        match (s.air_horn, self.air_horn) {
            (true, None) => {
                if let Some([start, looped, _]) = self.real.get().and_then(|r| r.air_horn.clone()) {
                    self.shots.real += 1;
                    audio.play(&start.0, VoiceParams { gain: start.1 * seat(1.0, peak::CAB_OUTSIDE), ..VoiceParams::default() }, false);
                    self.air_horn = audio.play(&looped.0, VoiceParams { gain: looped.1 * seat(1.0, peak::CAB_OUTSIDE), ..VoiceParams::default() }, true);
                }
            }
            (false, Some(id)) => {
                audio.stop(id, 0.02).ok();
                self.air_horn = None;
                if let Some([_, _, stop]) = self.real.get().and_then(|r| r.air_horn.clone()) {
                    self.shots.real += 1;
                    audio.play(&stop.0, VoiceParams { gain: stop.1 * seat(1.0, peak::CAB_OUTSIDE), ..VoiceParams::default() }, false);
                }
            }
            _ => {}
        }
        match (s.horn, self.horn) {
            (true, None) => {
                let (sound, level) = self.real.get().and_then(|r| r.horn.clone()).unwrap_or_else(|| (self.bank.horn.clone(), 1.0));
                self.horn = audio.play(&sound, VoiceParams { gain: level * seat(1.0, peak::CAB_OUTSIDE), ..VoiceParams::default() }, true);
            }
            (false, Some(id)) => {
                audio.stop(id, 0.06).ok();
                self.horn = None;
            }
            _ => {}
        }
    }

    pub fn stop(&mut self, audio: &mut Handle) {
        for id in self.blinker.take().into_iter().chain(self.horn.take()).chain(self.reverse.take()).chain(self.air_horn.take()) {
            audio.stop(id, 0.05).ok();
        }
    }

    pub fn report(&self) -> String {
        format!("one-shots played: {} from real samples, {} synthesized", self.shots.real, self.shots.synth)
    }
}

/// The synthesized truck. See the module text for what each layer follows.
pub struct SynthTruck {
    bank: Arc<SynthBank>,
    voices: Option<[VoiceId; LOOPS]>,
    sent: [(f32, f32); LOOPS],
    oneshots: OneShots,
    /// Followers of the state: engine load, cab (0 outside, 1 inside), turbo speed.
    load: f32,
    cab: f32,
    spool: f32,
    started: bool,
    pub shots: ShotCounts,
    solo: Option<SynthLayer>,
}

impl SynthTruck {
    /// `real` is filled by a loader thread whenever it is done (or never).
    pub fn new(bank: Arc<SynthBank>, real: Arc<OnceLock<RealSamples>>) -> SynthTruck {
        SynthTruck {
            bank: bank.clone(),
            voices: None,
            sent: [(-1.0, -1.0); LOOPS],
            oneshots: OneShots::new(bank, real),
            load: 0.0,
            cab: 0.0,
            spool: 0.0,
            started: false,
            shots: ShotCounts::default(),
            solo: None,
        }
    }

    /// Isolates a single synthesized layer for offline measurement.
    pub fn set_solo(&mut self, solo: Option<SynthLayer>) {
        self.solo = solo;
    }

    /// A level that differs between the cab and outside.
    fn seat(&self, outside: f32, inside: f32) -> f32 {
        outside + (inside - outside) * self.cab
    }
}

impl TruckSound for SynthTruck {
    fn name(&self) -> &'static str {
        "synth"
    }

    fn update(&mut self, audio: &mut Handle, s: &TruckSoundState, dt: f32) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.25) } else { 0.0 };
        let toward = |tau: f32| 1.0 - (-dt / tau).exp();
        let rpm = if s.rpm.is_finite() { s.rpm.clamp(0.0, 4000.0) } else { 0.0 };
        let load_now = s.engine_load.clamp(0.0, 1.0);
        let cab_now = f32::from(u8::from(s.in_cab));
        if !self.started {
            self.started = true;
            (self.load, self.cab) = (load_now, cab_now);
        }
        // The pedal moves faster than an engine's sound does.
        self.load += (load_now - self.load) * toward(0.15);
        self.cab += (cab_now - self.cab) * toward(0.12);
        let boost = if s.turbo >= 0.0 { s.turbo.min(1.0) } else { self.load * ((rpm - 900.0) / 800.0).clamp(0.0, 1.0) };
        self.spool += (boost - self.spool) * toward(if boost > self.spool { 0.7 } else { 0.35 });

        // ---- the loops
        let running = if s.engine_on { (rpm / 300.0).min(1.0) } else { 0.0 };
        let pitch = (rpm / REF_RPM).max(0.05);
        // Louder as it turns faster.
        let level = (0.35 + 0.65 * rpm / 2000.0).min(1.2) * running;
        let mph = s.speed.abs() * MPH;
        let (tire_level, tire_pitch) = match s.surface {
            Surface::Asphalt => (1.0, 1.0),
            Surface::Gravel => (1.6, 0.75),
            Surface::Grass => (0.7, 0.6),
            Surface::Rumble => (2.2, 0.5),
        };
        let jake = s.engine_brake.clamp(0.0, 1.0) * ((rpm - 800.0) / 400.0).clamp(0.0, 1.0) * running;
        // (gain outside, cab attenuation factor, pitch) per layer.
        // Calibrated against ATS FMOD banks (`level_compare`) and `interior_sound_volume = 0.25`.
        let layers = [
            (LOW, 1.57 * level * (1.0 - 0.6 * self.load), 0.28, pitch),
            (HIGH, 2.14 * level * self.load, 0.28, pitch),
            (ROUGH, 0.85 * running * ((1100.0 - rpm) / 450.0).clamp(0.12, 1.0) * (1.0 - 0.5 * self.load), 0.28, pitch),
            (JAKE, 0.7 * jake, 0.30, pitch),
            (TIRE, 0.235 * (mph / 60.0).clamp(0.0, 2.0).sqrt() * tire_level, 0.60, (0.6 + mph / 100.0) * tire_pitch),
            (WIND, 0.312 * (mph / 60.0).clamp(0.0, 2.0).powf(0.90), 0.30, 0.8 + mph / 150.0),
        ];
        let mut want = [(0.0f32, 1.0f32); LOOPS];
        for (at, gain, cab_level, pitch) in layers {
            want[at] = (gain * (1.0 - self.cab), pitch);
            want[at + 1] = (gain * cab_level * self.cab, pitch);
        }
        want[TURBO] = (0.10 * self.spool * self.spool * running * self.seat(1.0, 0.35), 0.5 + 1.5 * self.spool * (rpm / 1800.0).min(1.3));
        if let Some(solo) = self.solo {
            let keep = |idx: usize| match solo {
                SynthLayer::Engine => matches!(idx, LOW | 1 | HIGH | 3 | ROUGH | 5),
                SynthLayer::Jake => matches!(idx, JAKE | 7),
                SynthLayer::Tire => matches!(idx, TIRE | 9),
                SynthLayer::Wind => matches!(idx, WIND | 11),
                SynthLayer::Turbo => idx == TURBO,
            };
            for (k, w) in want.iter_mut().enumerate() {
                if !keep(k) {
                    w.0 = 0.0;
                }
            }
        }
        let params = |(gain, pitch): (f32, f32)| VoiceParams { gain, pitch, ..VoiceParams::default() };
        match self.voices {
            None => {
                // All or nothing: the loops start together or the next update tries again.
                if audio.free_voices() >= LOOPS + 8 {
                    let mut ids = [None; LOOPS];
                    for (k, id) in ids.iter_mut().enumerate() {
                        *id = audio.play(&self.bank.loops[k], params(want[k]), true);
                    }
                    if ids.iter().all(Option::is_some) {
                        self.voices = Some(ids.map(|id| id.expect("checked")));
                        self.sent = want;
                    } else {
                        for id in ids.into_iter().flatten() {
                            audio.stop(id, 0.0).ok();
                        }
                    }
                }
            }
            Some(ids) => {
                for k in 0..LOOPS {
                    if want[k] != self.sent[k] && audio.set(ids[k], params(want[k])).is_ok() {
                        self.sent[k] = want[k];
                    }
                }
            }
        }

        if self.solo.is_none() {
            self.oneshots.update(audio, s, dt, self.cab);
            self.shots = self.oneshots.shots;
        }
    }

    fn report(&self) -> String {
        self.oneshots.report()
    }

    fn stop(&mut self, audio: &mut Handle) {
        for id in self.voices.take().into_iter().flatten() {
            audio.stop(id, 0.05).ok();
        }
        self.oneshots.stop(audio);
        self.sent = [(-1.0, -1.0); LOOPS];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixer::{self, Config};
    use crate::truck_sound::Surface;

    fn render_rms_and_peak(mph: f32, in_cab: bool, solo: Option<SynthLayer>) -> (f32, f32) {
        let bank = Arc::new(SynthBank::new(6));
        let real = Arc::new(OnceLock::new());
        let mut truck = SynthTruck::new(bank, real);
        truck.set_solo(solo);
        let (mut audio, mut mix) = mixer::new(Config { rate: RATE, ..Config::default() });
        let speed = mph / MPH;
        let state = TruckSoundState {
            engine_on: true,
            rpm: if mph < 45.0 { 1150.0 } else { 1400.0 },
            throttle: 0.4,
            engine_load: 0.4,
            turbo: 0.35,
            speed,
            gear: 10,
            surface: Surface::Asphalt,
            in_cab,
            ..TruckSoundState::default()
        };
        let per_tick = (RATE / 60) as usize;
        let mut pcm = vec![0.0f32; 180 * per_tick * 2];
        for i in 0..180 {
            truck.update(&mut audio, &state, 1.0 / 60.0);
            mix.render(&mut pcm[i * per_tick * 2..(i + 1) * per_tick * 2]);
            audio.collect();
        }
        truck.stop(&mut audio);
        let tail = &pcm[(60 * per_tick * 2)..];
        let mut sum2 = 0.0f64;
        let mut peak = 0.0f32;
        for &s in tail {
            sum2 += f64::from(s) * f64::from(s);
            peak = peak.max(s.abs());
        }
        let rms_db = (20.0 * (sum2 / tail.len() as f64).sqrt().max(1e-6).log10()) as f32;
        (rms_db, peak)
    }

    #[test]
    fn calibrated_layers_scale_and_attenuate_without_clipping() {
        for solo in [None, Some(SynthLayer::Engine), Some(SynthLayer::Tire), Some(SynthLayer::Wind)] {
            let (ext_30, pk_30) = render_rms_and_peak(30.0, false, solo);
            let (ext_60, pk_60) = render_rms_and_peak(60.0, false, solo);
            let (cab_60, _) = render_rms_and_peak(60.0, true, solo);
            assert!(pk_30 < 0.99 && pk_60 < 0.99, "clipped at solo={solo:?}: pk_30={pk_30} pk_60={pk_60}");
            assert!(ext_60 > ext_30, "60 mph must exceed 30 mph for solo={solo:?}: {ext_60} vs {ext_30}");
            assert!(ext_60 - cab_60 >= 8.0, "cab attenuation < 8 dB for solo={solo:?}: ext={ext_60} cab={cab_60}");
        }
    }
}

//! Plays the game's authored FMOD Studio events (`engine`, `exhaust`, `turbo`,
//! `tires`, and `aero_noise`) scaled by the `master.bank` mixer bus hierarchy
//! and `def/game_data.sii` cab attenuation (`interior_sound_volume`,
//! `interior_sound_pitch`).
//!
//! Public sources:
//! - FMOD Studio User Manual 2.03 (events, parameters, buses, auto-pitch).
//! - vgmstream `src/meta/fsb5_fev.c` (RIFF/FEV + FSB5 layout).
//! - SCS Modding Wiki (`Documentation/Engine/Sound`).

use std::sync::{Arc, OnceLock};

use crate::decode;
use crate::fev::{Bank, db_to_gain};
use crate::fev_play::EventInstance;
use crate::fsb5::{Fsb5, bank_fsb5};
use crate::mixer::{Handle, Sound, VoiceParams};
use crate::truck_buses::{Bus, bus_gain, event_rolloff, window_gain};
use crate::truck_sound::{Surface, TruckSound, TruckSoundState};
use crate::truck_synth::{OneShots, RealSamples, SynthBank, SynthTruck};

/// Speed conversion: `speed` in `tires.bank` and `noise.bank` is km/h (`0..200`).
const KMH: f32 = 3.6;

/// Selectable layers for offline measurement (`level_compare`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventLayer {
    Engine,
    Tire,
    Wind,
}

/// Bus linear gains loaded from `sound/master/master.bank`.
#[derive(Debug, Clone, Copy)]
pub struct BusGains {
    pub engine: f32,
    pub exhaust: f32,
    pub turbo: f32,
    pub noise: f32,
    pub interior_vol: f32,
    pub interior_pitch: f32,
}

impl Default for BusGains {
    fn default() -> Self {
        Self {
            engine: 1.0,
            exhaust: 1.0,
            turbo: 1.0,
            noise: 1.0,
            interior_vol: 0.25,
            interior_pitch: 0.8,
        }
    }
}

/// Pre-decoded events and bus gains ready to instantiate an [`EventTruck`].
pub struct LoadedEvents {
    pub bank_bytes: Vec<u8>,
    pub bank_guids: String,
    pub tire_bytes: Vec<u8>,
    pub tire_guids: String,
    pub noise_bytes: Vec<u8>,
    pub noise_guids: String,
    pub buses: BusGains,
}

/// Loads event bank bytes + `master.bank` bus gains + `def/game_data.sii` settings off-thread.
pub fn load_event_data(
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    truck_bank: &str,
) -> Option<LoadedEvents> {
    let bank_bytes = read(truck_bank)?;
    let bank_guids = String::from_utf8_lossy(&read(&format!("{truck_bank}.guids"))?).into_owned();
    let tire_bytes = read("sound/tires/tires.bank")?;
    let tire_guids = String::from_utf8_lossy(&read("sound/tires/tires.bank.guids")?).into_owned();
    let noise_bytes = read("sound/truck/noise.bank")?;
    let noise_guids = String::from_utf8_lossy(&read("sound/truck/noise.bank.guids")?).into_owned();

    let mut buses = BusGains::default();
    if let (Some(mb), Some(mg)) = (
        read("sound/master/master.bank"),
        read("sound/master/master.bank.guids"),
    ) && let Ok(mut master) = Bank::parse(&mb)
    {
        master.apply_guids(&String::from_utf8_lossy(&mg));
        if let Some(db) = master.bus_chain_db("bus:/outside/exterior/truck_engine") {
            buses.engine = db_to_gain(db);
        }
        if let Some(db) = master.bus_chain_db("bus:/outside/exterior/truck_exhaust") {
            buses.exhaust = db_to_gain(db);
        }
        if let Some(db) = master.bus_chain_db("bus:/outside/exterior/truck_turbo") {
            buses.turbo = db_to_gain(db);
        }
        if let Some(db) = master.bus_chain_db("bus:/outside/exterior/truck_noise") {
            buses.noise = db_to_gain(db);
        }
    }
    if let Some(gd) = read("def/game_data.sii") {
        let text = String::from_utf8_lossy(&gd);
        if let Some(v) = parse_sii_float(&text, "interior_sound_volume") {
            buses.interior_vol = v.clamp(0.05, 1.0);
        }
        if let Some(v) = parse_sii_float(&text, "interior_sound_pitch") {
            buses.interior_pitch = v.clamp(0.5, 1.2);
        }
    }
    Some(LoadedEvents {
        bank_bytes,
        bank_guids,
        tire_bytes,
        tire_guids,
        noise_bytes,
        noise_guids,
        buses,
    })
}

fn parse_sii_float(text: &str, key: &str) -> Option<f32> {
    for line in text.lines() {
        let l = line.split("//").next().unwrap_or("").trim();
        if let Some(rest) = l.strip_prefix(key)
            && let Some(val) = rest.trim_start().strip_prefix(':')
        {
            return val.trim().parse().ok();
        }
    }
    None
}

fn parse_bank_with_cache(
    bytes: &[u8],
    guids: &str,
    paths: &[&str],
) -> Option<Vec<Option<EventInstance>>> {
    let mut bank = Bank::parse(bytes).ok()?;
    bank.apply_guids(guids);
    let image = bank_fsb5(bytes).ok()?.into_iter().next()?;
    let fsb = Fsb5::parse(&bytes[image.clone()]).ok()?;
    let mut cache: Vec<Option<Option<Arc<Sound>>>> = vec![None; fsb.samples.len()];
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        let inst = bank.event_by_path(p).cloned().and_then(|ev| {
            let mut loader = |i: u32| -> Option<Arc<Sound>> {
                let slot = cache.get_mut(i as usize)?;
                if slot.is_none() {
                    *slot = Some(
                        decode::fsb5_sample(&bytes[image.clone()], &fsb, i as usize)
                            .ok()
                            .map(Arc::new),
                    );
                }
                slot.as_ref().and_then(|s| s.clone())
            };
            EventInstance::new(&bank, &ev, &mut loader).ok()
        });
        out.push(inst);
    }
    Some(out)
}

/// Real-event truck sound player implementing [`TruckSound`]. Zero heap allocation in `update`.
pub struct EventTruck {
    engine: Option<EventInstance>,
    exhaust: Option<EventInstance>,
    turbo: Option<EventInstance>,
    tire_asphalt: Option<EventInstance>,
    tire_gravel: Option<EventInstance>,
    tire_grass: Option<EventInstance>,
    tire_rumble: Option<EventInstance>,
    wind: Option<EventInstance>,
    buses: BusGains,
    oneshots: OneShots,
    load: f32,
    /// The smoothed normalized torque the `load` parameter is made from (`sound-rules` section 7).
    torque_smooth: f32,
    last_throttle: f32,
    cab: f32,
    spool: f32,
    started: bool,
    solo: Option<EventLayer>,
}

impl EventTruck {
    /// Decodes only the required event samples once; caller may invoke on a worker thread.
    pub fn from_loaded(
        data: &LoadedEvents,
        synth: Arc<SynthBank>,
        real: Arc<OnceLock<RealSamples>>,
    ) -> Option<Self> {
        let mut eng = parse_bank_with_cache(
            &data.bank_bytes,
            &data.bank_guids,
            &[
                "event:/engine/engine",
                "event:/engine/exhaust",
                "event:/engine/turbo",
            ],
        )?;
        let mut tires = parse_bank_with_cache(
            &data.tire_bytes,
            &data.tire_guids,
            &[
                "event:/asphalt",
                "event:/gravel",
                "event:/grass",
                "event:/rumble",
            ],
        )?;
        let mut wind = parse_bank_with_cache(
            &data.noise_bytes,
            &data.noise_guids,
            &["event:/noise/aero_noise"],
        )?;
        Some(Self {
            engine: eng[0].take(),
            exhaust: eng[1].take(),
            turbo: eng[2].take(),
            tire_asphalt: tires[0].take(),
            tire_gravel: tires[1].take(),
            tire_grass: tires[2].take(),
            tire_rumble: tires[3].take(),
            wind: wind[0].take(),
            buses: data.buses,
            oneshots: OneShots::new(synth, real),
            load: 0.0,
            torque_smooth: 0.0,
            last_throttle: 0.0,
            cab: 0.0,
            spool: 0.0,
            started: false,
            solo: None,
        })
    }

    pub fn buses(&self) -> BusGains {
        self.buses
    }

    pub fn set_solo(&mut self, solo: Option<EventLayer>) {
        self.solo = solo;
    }

    /// Advances timeline past the initial engine start-up clip for steady-state benching.
    pub fn settle_steady(&mut self, rpm: f32, load: f32, kmh: f32) {
        for ev in [&mut self.engine, &mut self.exhaust, &mut self.turbo]
            .into_iter()
            .flatten()
        {
            ev.set_parameter("play", 1.0);
            ev.set_parameter("rpm", rpm);
            ev.set_parameter("load", load);
            ev.set_parameter("brake", 0.0);
            ev.set_parameter("turbo", load);
            ev.advance(1.5);
        }
        if let Some(t) = &mut self.tire_asphalt {
            t.set_parameter("speed", kmh);
            t.advance(0.1);
        }
        if let Some(w) = &mut self.wind {
            w.set_parameter("aero_speed", kmh);
            w.advance(0.1);
        }
    }
}

impl TruckSound for EventTruck {
    fn name(&self) -> &'static str {
        "events"
    }

    fn update(&mut self, audio: &mut Handle, s: &TruckSoundState, dt: f32) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let toward = |tau: f32| 1.0 - (-dt / tau).exp();
        let rpm = if s.rpm.is_finite() {
            s.rpm.clamp(350.0, 3000.0)
        } else {
            350.0
        };
        let load_now = s.engine_load.clamp(0.0, 1.0);
        let cab_now = f32::from(u8::from(s.in_cab));
        if !self.started {
            self.started = true;
            (self.load, self.cab) = (load_now, cab_now);
            self.torque_smooth = s.torque_x.max(0.0);
            self.last_throttle = s.throttle;
        }
        if s.torque_x >= 0.0 {
            // `load` (`sound-rules` section 7, `[code]`): smooth the normalized engine torque x per update, running
            // `s = 0.8 s + 0.2 x`, shutting down `s = 0.07 x + 0.93 s`; with A the zero-load torque level, s >= A gives
            // `(s - A) / (1 - A) * 0.95 + 0.05` and s < A gives `s / A * 0.05`. The game's update has no dt; ours runs
            // the step at 60 Hz (`[inferred]` rate), as many times as the frame holds. The normalization of x is `[inferred]`.
            let (keep, take) = if s.engine_on || s.cranking {
                (0.8, 0.2)
            } else {
                (0.93, 0.07)
            };
            let x = s.torque_x.clamp(0.0, 1.0);
            let a = s.torque_zero.clamp(0.001, 0.999);
            for _ in 0..((dt * 60.0).round() as usize).clamp(1, 15) {
                self.torque_smooth = keep * self.torque_smooth + take * x;
            }
            let t = self.torque_smooth;
            self.load = if t >= a {
                (t - a) / (1.0 - a) * 0.95 + 0.05
            } else {
                t / a * 0.05
            };
        } else {
            self.load += (load_now - self.load) * toward(0.15);
        }
        // `brake` (`[inferred]`): (1 - throttle) times the engine brake level. `thr_change` (`[inferred]`): the rate of
        // change of the throttle per second. This truck's engine and exhaust events have no `thr_change` input (the
        // bank lists rpm, load, brake, turbo and play), so it is set for banks that do.
        let brake =
            ((1.0 - s.throttle.clamp(0.0, 1.0)) * s.engine_brake.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        let thr_change = if dt > 1e-4 {
            ((s.throttle - self.last_throttle) / dt).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        self.last_throttle = s.throttle;
        self.cab += (cab_now - self.cab) * toward(0.12);
        let boost = if s.turbo >= 0.0 {
            s.turbo.min(1.0)
        } else {
            self.load * ((rpm - 900.0) / 800.0).clamp(0.0, 1.0)
        };
        self.spool += (boost - self.spool) * toward(if boost > self.spool { 0.7 } else { 0.35 });

        // Buses (`truck_buses`, spec section 2): the outside buses reach the cab through the window returns at
        // `interior_sound_volume` (0.25, kept) times their gain; per-event distance roll-off is a placeholder (0 m: none).
        let window = window_gain(s.cabin_out, s.wnd_left, s.wnd_right);
        let cab_gain = bus_gain(Bus::Engine, self.cab, self.buses.interior_vol, window);
        let far = |event: &str| event_rolloff(event, s.source_distance);
        // Apply a mild pitch-down (`interior_sound_pitch`) only slightly on exterior noise in cab.
        let cab_pitch = 1.0 + (self.buses.interior_pitch - 1.0) * 0.25 * self.cab;
        let kmh = (s.speed.abs() * KMH).min(200.0);
        let play = if s.engine_on { 1.0 } else { 0.0 };

        let en_on = matches!(self.solo, None | Some(EventLayer::Engine));
        let ti_on = matches!(self.solo, None | Some(EventLayer::Tire));
        let wi_on = matches!(self.solo, None | Some(EventLayer::Wind));

        if let Some(ev) = &mut self.engine {
            ev.set_parameter("rpm", rpm);
            ev.set_parameter("load", self.load);
            ev.set_parameter("brake", brake);
            ev.set_parameter("thr_change", thr_change);
            ev.set_parameter("turbo", self.spool); // this truck's engine event reads `turbo` as well (the idle layers' turbo whine)
            ev.set_parameter("play", play);
            ev.advance(dt);
            let bus = self.buses.engine
                * cab_gain
                * far("engine/engine")
                * f32::from(u8::from(en_on))
                * play;
            ev.apply(audio, &|gain, pitch| VoiceParams {
                gain: gain * bus,
                pitch: pitch * cab_pitch,
                ..VoiceParams::default()
            });
        }
        if let Some(ev) = &mut self.exhaust {
            ev.set_parameter("rpm", rpm);
            ev.set_parameter("load", self.load);
            ev.set_parameter("thr_change", thr_change);
            ev.set_parameter("play", play);
            ev.advance(dt);
            let bus = self.buses.exhaust
                * cab_gain
                * far("engine/exhaust")
                * f32::from(u8::from(en_on))
                * play;
            ev.apply(audio, &|gain, pitch| VoiceParams {
                gain: gain * bus,
                pitch: pitch * cab_pitch,
                ..VoiceParams::default()
            });
        }
        if let Some(ev) = &mut self.turbo {
            ev.set_parameter("turbo", self.spool);
            ev.set_parameter("load", self.load);
            ev.set_parameter("play", play);
            ev.advance(dt);
            let bus = self.buses.turbo
                * cab_gain
                * far("engine/turbo")
                * f32::from(u8::from(en_on))
                * play;
            ev.apply(audio, &|gain, pitch| VoiceParams {
                gain: gain * bus,
                pitch: pitch * cab_pitch,
                ..VoiceParams::default()
            });
        }

        let tires = [
            (Surface::Asphalt, &mut self.tire_asphalt),
            (Surface::Gravel, &mut self.tire_gravel),
            (Surface::Grass, &mut self.tire_grass),
            (Surface::Rumble, &mut self.tire_rumble),
        ];
        for (surf, slot) in tires {
            if let Some(ev) = slot {
                ev.set_parameter("speed", if s.surface == surf { kmh } else { 0.0 });
                ev.set_parameter("skid_speed", 0.0);
                ev.set_parameter("wetness", 0.0);
                ev.set_parameter("note", 1.0);
                ev.advance(dt);
                let active = f32::from(u8::from(ti_on && s.surface == surf && kmh > 0.2));
                let bus = self.buses.noise * cab_gain * far("noise/aero_noise") * active;
                ev.apply(audio, &|gain, pitch| VoiceParams {
                    gain: gain * bus,
                    pitch: pitch * cab_pitch,
                    ..VoiceParams::default()
                });
            }
        }

        if let Some(ev) = &mut self.wind {
            ev.set_parameter("aero_speed", kmh);
            ev.set_parameter("aero_wnd", 0.0);
            ev.advance(dt);
            let active = f32::from(u8::from(wi_on && kmh > 0.5));
            let bus = self.buses.noise * cab_gain * far("noise/aero_noise") * active;
            ev.apply(audio, &|gain, pitch| VoiceParams {
                gain: gain * bus,
                pitch: pitch * cab_pitch,
                ..VoiceParams::default()
            });
        }

        if self.solo.is_none() {
            self.oneshots.update(audio, s, dt, self.cab);
        }
    }

    fn report(&self) -> String {
        format!(
            "FMOD events (engine/exhaust/turbo + tires + aero_noise); {}",
            self.oneshots.report()
        )
    }

    fn stop(&mut self, audio: &mut Handle) {
        for ev in [
            &mut self.engine,
            &mut self.exhaust,
            &mut self.turbo,
            &mut self.tire_asphalt,
            &mut self.tire_gravel,
            &mut self.tire_grass,
            &mut self.tire_rumble,
            &mut self.wind,
        ]
        .into_iter()
        .flatten()
        {
            ev.stop(audio, 0.05);
        }
        self.oneshots.stop(audio);
    }
}

/// Starts with `SynthTruck` immediately and swaps seamlessly to `EventTruck`
/// once background bank decoding finishes (zero main-thread blocking).
pub struct SwitchTruck {
    synth_bank: Arc<SynthBank>,
    real: Arc<OnceLock<RealSamples>>,
    loaded: Arc<OnceLock<LoadedEvents>>,
    synth: Option<SynthTruck>,
    events: Option<EventTruck>,
}

impl TruckSound for SwitchTruck {
    fn name(&self) -> &'static str {
        if self.events.is_some() {
            "events"
        } else {
            "synth"
        }
    }

    fn update(&mut self, audio: &mut Handle, state: &TruckSoundState, dt: f32) {
        if self.events.is_none()
            && let Some(data) = self.loaded.get()
            && let Some(ev) =
                EventTruck::from_loaded(data, self.synth_bank.clone(), self.real.clone())
        {
            if let Some(mut s) = self.synth.take() {
                s.stop(audio);
            }
            self.events = Some(ev);
        }
        if let Some(ev) = &mut self.events {
            ev.update(audio, state, dt);
        } else if let Some(s) = &mut self.synth {
            s.update(audio, state, dt);
        }
    }

    fn report(&self) -> String {
        if let Some(ev) = &self.events {
            ev.report()
        } else if let Some(s) = &self.synth {
            s.report()
        } else {
            String::new()
        }
    }

    fn stop(&mut self, audio: &mut Handle) {
        if let Some(ev) = &mut self.events {
            ev.stop(audio);
        }
        if let Some(s) = &mut self.synth {
            s.stop(audio);
        }
    }
}

/// Builds either the calibrated procedural truck or a background-upgrading FMOD event player.
pub fn make_truck(
    synth: Arc<SynthBank>,
    real: Arc<OnceLock<RealSamples>>,
    events: Option<Arc<OnceLock<LoadedEvents>>>,
) -> Box<dyn TruckSound> {
    let s = SynthTruck::new(synth.clone(), real.clone());
    match events {
        Some(loaded) => Box::new(SwitchTruck {
            synth_bank: synth,
            real,
            loaded,
            synth: Some(s),
            events: None,
        }),
        None => Box::new(s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fev::{Bus, BusKind, Guid, Routing};

    #[test]
    fn bus_chain_sums_parent_volumes() {
        let mut bank = Bank::default();
        let root = Guid([1; 16]);
        let mid = Guid([2; 16]);
        let leaf = Guid([3; 16]);
        bank.names.insert(root, "bus:/".into());
        bank.names.insert(mid, "bus:/outside".into());
        bank.names
            .insert(leaf, "bus:/outside/exterior/truck_noise".into());
        bank.buses.insert(
            root,
            Bus {
                guid: root,
                kind: BusKind::Master,
                routing: Routing::default(),
                volume_db: -2.0,
                unknown_f: 0.0,
                unknown_head: [0; 2],
                unknown: Vec::new(),
                properties: Vec::new(),
                pre_effects: Vec::new(),
                effect_chain: Vec::new(),
            },
        );
        bank.buses.insert(
            mid,
            Bus {
                guid: mid,
                kind: BusKind::Group,
                routing: Routing {
                    output: root,
                    unknown: [0; 2],
                },
                volume_db: -3.0,
                unknown_f: 0.0,
                unknown_head: [0; 2],
                unknown: Vec::new(),
                properties: Vec::new(),
                pre_effects: Vec::new(),
                effect_chain: Vec::new(),
            },
        );
        bank.buses.insert(
            leaf,
            Bus {
                guid: leaf,
                kind: BusKind::Group,
                routing: Routing {
                    output: mid,
                    unknown: [0; 2],
                },
                volume_db: -6.0,
                unknown_f: 0.0,
                unknown_head: [0; 2],
                unknown: Vec::new(),
                properties: Vec::new(),
                pre_effects: Vec::new(),
                effect_chain: Vec::new(),
            },
        );
        let db = bank
            .bus_chain_db("bus:/outside/exterior/truck_noise")
            .unwrap();
        assert!((db - (-11.0)).abs() < 1e-5, "{db}");
    }
}

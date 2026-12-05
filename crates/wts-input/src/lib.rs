//! Driving input.
//!
//! - [`Controls`]: what the truck simulation reads each fixed tick.
//! - [`Frame`] / [`InputLog`] / [`InputPlayer`]: the input log. A frame is the
//!   quantized form of `Controls` (5 bytes). The simulation is only ever fed
//!   values that went through a frame ([`Controls::snapped`], which
//!   [`InputLog::push`] returns), so a replay of the log feeds bit-identical
//!   inputs.
//! - [`Bindings`] / [`InputMapper`]: a plain-text bindings file that maps
//!   named sources (`key:KeyW`, `pad:RightTrigger2`, `dev:wheel.steer`) to
//!   actions, with dead zones and keyboard ramps.
//! - With the `devices` feature (default): `winit` key events and `gilrs`
//!   gamepads feed the mapper ([`devices`]). Steering wheels over raw HID are
//!   not here; they plug in through [`AxisDevice`] with `dev:` sources.
//!
//! The crate without default features has no dependencies besides `anyhow`,
//! so the simulation can use the log types without pulling in a window
//! library.

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

#[cfg(feature = "devices")]
pub mod devices;

/// One tick of driver input. `steer` is -1 (full left) to 1 (full right),
/// pedals are 0 to 1. The three buttons are true for the one tick they were
/// pressed on; `parking_brake` is a held state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Controls {
    pub throttle: f32,
    pub brake: f32,
    pub steer: f32,
    pub gear_up: bool,
    pub gear_down: bool,
    pub camera_next: bool,
    pub parking_brake: bool,
}

impl Controls {
    /// The same input after a round trip through a log frame.
    pub fn snapped(self) -> Controls {
        Frame::from(self).controls()
    }
}

/// A log record: `Controls` quantized (steer to 1/32767, pedals to 1/255).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Frame {
    pub steer: i16,
    pub throttle: u8,
    pub brake: u8,
    /// Bit 0 gear up, 1 gear down, 2 camera, 3 parking brake.
    pub buttons: u8,
}

impl From<Controls> for Frame {
    fn from(c: Controls) -> Frame {
        let pedal = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Frame {
            steer: (c.steer.clamp(-1.0, 1.0) * 32767.0).round() as i16,
            throttle: pedal(c.throttle),
            brake: pedal(c.brake),
            buttons: u8::from(c.gear_up) | u8::from(c.gear_down) << 1 | u8::from(c.camera_next) << 2 | u8::from(c.parking_brake) << 3,
        }
    }
}

impl Frame {
    pub fn controls(self) -> Controls {
        Controls {
            throttle: f32::from(self.throttle) / 255.0,
            brake: f32::from(self.brake) / 255.0,
            steer: f32::from(self.steer) / 32767.0,
            gear_up: self.buttons & 1 != 0,
            gear_down: self.buttons & 2 != 0,
            camera_next: self.buttons & 4 != 0,
            parking_brake: self.buttons & 8 != 0,
        }
    }
}

const LOG_MAGIC: [u8; 4] = *b"WTIL";
const LOG_VERSION: u32 = 1;

/// The recorded input of a run: one frame per simulation tick, from tick 0.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputLog {
    pub tick_hz: u32,
    pub frames: Vec<Frame>,
}

impl InputLog {
    pub fn new(tick_hz: u32) -> Self {
        InputLog { tick_hz, frames: Vec::new() }
    }

    /// Records one tick and returns the input the simulation must use for it.
    pub fn push(&mut self, c: Controls) -> Controls {
        let f = Frame::from(c);
        self.frames.push(f);
        f.controls()
    }

    /// File layout: `WTIL`, version, tick rate, frame count (u64), then
    /// 5 bytes a frame (steer i16, throttle, brake, buttons), little endian.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(20 + self.frames.len() * 5);
        b.extend_from_slice(&LOG_MAGIC);
        b.extend_from_slice(&LOG_VERSION.to_le_bytes());
        b.extend_from_slice(&self.tick_hz.to_le_bytes());
        b.extend_from_slice(&(self.frames.len() as u64).to_le_bytes());
        for f in &self.frames {
            b.extend_from_slice(&f.steer.to_le_bytes());
            b.extend_from_slice(&[f.throttle, f.brake, f.buttons]);
        }
        b
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self> {
        ensure!(b.len() >= 20 && b[0..4] == LOG_MAGIC, "not an input log");
        let u32_at = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        ensure!(u32_at(4) == LOG_VERSION, "input log version {}", u32_at(4));
        let n = u64::from_le_bytes(b[12..20].try_into()?) as usize;
        ensure!(b.len() == 20 + n * 5, "input log cut short");
        let frames = b[20..].chunks_exact(5).map(|r| Frame { steer: i16::from_le_bytes([r[0], r[1]]), throttle: r[2], brake: r[3], buttons: r[4] }).collect();
        Ok(InputLog { tick_hz: u32_at(8), frames })
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        std::fs::write(path, self.to_bytes()).with_context(|| path.display().to_string())
    }

    pub fn load(path: &Path) -> Result<Self> {
        Self::from_bytes(&std::fs::read(path).with_context(|| path.display().to_string())?)
    }
}

/// Plays a log back, one frame per tick.
#[derive(Debug, Clone)]
pub struct InputPlayer<'a> {
    log: &'a InputLog,
    at: usize,
}

impl<'a> InputPlayer<'a> {
    pub fn new(log: &'a InputLog) -> Self {
        InputPlayer { log, at: 0 }
    }
}

impl Iterator for InputPlayer<'_> {
    type Item = Controls;
    fn next(&mut self) -> Option<Controls> {
        let f = self.log.frames.get(self.at)?;
        self.at += 1;
        Some(f.controls())
    }
}

/// What a binding drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Analog pedal, or a key held.
    Throttle,
    Brake,
    /// Analog axis, -1 left to 1 right.
    Steer,
    /// Keys.
    SteerLeft,
    SteerRight,
    GearUp,
    GearDown,
    CameraNext,
    /// Toggles on press.
    ParkingBrake,
}

impl Action {
    fn parse(s: &str) -> Option<Action> {
        Some(match s {
            "throttle" => Action::Throttle,
            "brake" => Action::Brake,
            "steer" => Action::Steer,
            "steer_left" => Action::SteerLeft,
            "steer_right" => Action::SteerRight,
            "gear_up" => Action::GearUp,
            "gear_down" => Action::GearDown,
            "camera_next" => Action::CameraNext,
            "parking_brake" => Action::ParkingBrake,
            _ => return None,
        })
    }
}

/// Where a source's value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    /// Keyboard key by its `winit` `KeyCode` name (`KeyW`, `ArrowLeft`, `Space`).
    Key,
    /// Gamepad button or axis by its `gilrs` name (`South`, `RightTrigger2`, `LeftStickX`).
    Pad,
    /// Any other device ([`AxisDevice`]), by the name the device gives.
    Dev,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    pub action: Action,
    pub kind: SourceKind,
    pub source: String,
    pub invert: bool,
}

/// The parsed bindings file.
#[derive(Debug, Clone, PartialEq)]
pub struct Bindings {
    pub bindings: Vec<Binding>,
    /// Dead zone of steering axes, as a fraction of full travel.
    pub deadzone_steer: f32,
    /// Dead zone of analog pedals and triggers.
    pub deadzone_pedal: f32,
    /// Keyboard steering: full lock per second while a key is held.
    pub key_steer_rate: f32,
    /// Keyboard steering: return to centre per second with no key held.
    pub key_steer_return: f32,
    /// Keyboard pedals: full travel per second.
    pub key_pedal_rate: f32,
}

/// The bindings used when the player has no file yet.
pub const DEFAULT_BINDINGS: &str = "\
# Open Truck Sim bindings. One per line: action = source [invert]
# Sources: key:<winit KeyCode name>  pad:<gilrs button or axis name>  dev:<device source>
# Actions: throttle brake steer steer_left steer_right gear_up gear_down camera_next parking_brake
throttle = key:KeyW
throttle = key:ArrowUp
brake = key:KeyS
brake = key:ArrowDown
steer_left = key:KeyA
steer_left = key:ArrowLeft
steer_right = key:KeyD
steer_right = key:ArrowRight
gear_up = key:KeyE
gear_down = key:KeyQ
camera_next = key:KeyC
parking_brake = key:Space

throttle = pad:RightTrigger2
brake = pad:LeftTrigger2
steer = pad:LeftStickX
gear_up = pad:RightTrigger
gear_down = pad:LeftTrigger
camera_next = pad:North
parking_brake = pad:South

deadzone.steer = 0.08
deadzone.pedal = 0.05
keyboard.steer_rate = 1.2
keyboard.steer_return = 2.5
keyboard.pedal_rate = 3.0
";

impl Default for Bindings {
    fn default() -> Self {
        Bindings::parse(DEFAULT_BINDINGS).expect("the built-in bindings parse")
    }
}

impl Bindings {
    /// Parses the text form (see [`DEFAULT_BINDINGS`]). `#` starts a comment.
    pub fn parse(text: &str) -> Result<Self> {
        let mut b = Bindings { bindings: Vec::new(), deadzone_steer: 0.08, deadzone_pedal: 0.05, key_steer_rate: 1.2, key_steer_return: 2.5, key_pedal_rate: 3.0 };
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (key, value) = line.split_once('=').with_context(|| format!("bindings line {}: no '='", n + 1))?;
            let (key, value) = (key.trim(), value.trim());
            let number = || value.parse::<f32>().with_context(|| format!("bindings line {}: '{value}' is not a number", n + 1));
            match key {
                "deadzone.steer" => b.deadzone_steer = number()?.clamp(0.0, 0.9),
                "deadzone.pedal" => b.deadzone_pedal = number()?.clamp(0.0, 0.9),
                "keyboard.steer_rate" => b.key_steer_rate = number()?.max(0.01),
                "keyboard.steer_return" => b.key_steer_return = number()?.max(0.01),
                "keyboard.pedal_rate" => b.key_pedal_rate = number()?.max(0.01),
                _ => {
                    let action = Action::parse(key).with_context(|| format!("bindings line {}: unknown action '{key}'", n + 1))?;
                    let mut words = value.split_whitespace();
                    let source = words.next().with_context(|| format!("bindings line {}: no source", n + 1))?;
                    let invert = match words.next() {
                        None => false,
                        Some("invert") => true,
                        Some(w) => bail!("bindings line {}: unknown option '{w}'", n + 1),
                    };
                    let (kind, name) = source.split_once(':').with_context(|| format!("bindings line {}: source '{source}' has no kind", n + 1))?;
                    let kind = match kind {
                        "key" => SourceKind::Key,
                        "pad" => SourceKind::Pad,
                        "dev" => SourceKind::Dev,
                        _ => bail!("bindings line {}: unknown source kind '{kind}'", n + 1),
                    };
                    b.bindings.push(Binding { action, kind, source: name.to_string(), invert });
                }
            }
        }
        Ok(b)
    }

    pub fn load(path: &Path) -> Result<Self> {
        Self::parse(&std::fs::read_to_string(path).with_context(|| path.display().to_string())?)
    }
}

/// A device that reports named sources: what a steering wheel over raw HID
/// (or any other controller) implements to drive `dev:` bindings. `poll`
/// calls `sink(kind, name, value)` for every source it has; buttons report
/// 0 or 1, pedals 0 to 1, steering -1 to 1.
pub trait AxisDevice {
    fn poll(&mut self, sink: &mut dyn FnMut(SourceKind, &str, f32));
}

fn deadzone(v: f32, dz: f32) -> f32 {
    let m = (v.abs() - dz).max(0.0) / (1.0 - dz);
    m.min(1.0).copysign(v)
}

fn approach(v: f32, target: f32, step: f32) -> f32 {
    if (target - v).abs() <= step { target } else { v + step.copysign(target - v) }
}

/// Turns source values into [`Controls`], once per tick.
#[derive(Debug, Clone)]
pub struct InputMapper {
    bindings: Bindings,
    /// Latest value of each binding's source.
    values: Vec<f32>,
    key_steer: f32,
    key_throttle: f32,
    key_brake: f32,
    /// Button state at the previous sample: gear up, gear down, camera, parking.
    held: [bool; 4],
    parking: bool,
}

impl InputMapper {
    pub fn new(bindings: Bindings) -> Self {
        let n = bindings.bindings.len();
        InputMapper { bindings, values: vec![0.0; n], key_steer: 0.0, key_throttle: 0.0, key_brake: 0.0, held: [false; 4], parking: false }
    }

    pub fn bindings(&self) -> &Bindings {
        &self.bindings
    }

    /// Stores the latest value of a source (a key going down is 1, up is 0).
    pub fn set_source(&mut self, kind: SourceKind, name: &str, value: f32) {
        for (b, v) in self.bindings.bindings.iter().zip(&mut self.values) {
            if b.kind == kind && b.source == name {
                *v = if b.invert { -value } else { value };
            }
        }
    }

    /// Reads every source of a device.
    pub fn poll(&mut self, device: &mut dyn AxisDevice) {
        device.poll(&mut |kind, name, value| self.set_source(kind, name, value));
    }

    /// The controls for a tick of `dt` seconds. Does not allocate.
    pub fn sample(&mut self, dt: f32) -> Controls {
        let b = &self.bindings;
        let (mut throttle, mut brake, mut steer) = (0.0f32, 0.0f32, 0.0f32);
        let (mut key_throttle, mut key_brake, mut key_steer) = (0.0f32, 0.0f32, 0.0f32);
        let mut down = [false; 4];
        for (bind, &v) in b.bindings.iter().zip(&self.values) {
            let key = bind.kind == SourceKind::Key;
            match bind.action {
                Action::Throttle if key => key_throttle = key_throttle.max(v),
                Action::Brake if key => key_brake = key_brake.max(v),
                Action::Throttle => throttle = throttle.max(deadzone(v, b.deadzone_pedal)),
                Action::Brake => brake = brake.max(deadzone(v, b.deadzone_pedal)),
                Action::Steer => steer += deadzone(v, b.deadzone_steer),
                Action::SteerLeft => key_steer -= v.clamp(0.0, 1.0),
                Action::SteerRight => key_steer += v.clamp(0.0, 1.0),
                Action::GearUp => down[0] |= v > 0.5,
                Action::GearDown => down[1] |= v > 0.5,
                Action::CameraNext => down[2] |= v > 0.5,
                Action::ParkingBrake => down[3] |= v > 0.5,
            }
        }
        self.key_throttle = approach(self.key_throttle, key_throttle.clamp(0.0, 1.0), b.key_pedal_rate * dt);
        self.key_brake = approach(self.key_brake, key_brake.clamp(0.0, 1.0), b.key_pedal_rate * dt);
        let target = key_steer.clamp(-1.0, 1.0);
        let rate = if target == 0.0 || target * self.key_steer < 0.0 { b.key_steer_return } else { b.key_steer_rate };
        self.key_steer = approach(self.key_steer, target, rate * dt);
        let pressed = [0, 1, 2, 3].map(|i| down[i] && !self.held[i]);
        self.held = down;
        if pressed[3] {
            self.parking = !self.parking;
        }
        Controls {
            throttle: throttle.max(self.key_throttle).clamp(0.0, 1.0),
            brake: brake.max(self.key_brake).clamp(0.0, 1.0),
            steer: (steer + self.key_steer).clamp(-1.0, 1.0),
            gear_up: pressed[0],
            gear_down: pressed[1],
            camera_next: pressed[2],
            parking_brake: self.parking,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_round_trip_is_stable() {
        let c = Controls { throttle: 0.4321, brake: 0.1, steer: -0.777, gear_up: true, parking_brake: true, ..Default::default() };
        let s = c.snapped();
        assert_eq!(s, s.snapped());
        assert!((s.steer - c.steer).abs() < 1e-4 && s.gear_up && s.parking_brake && !s.gear_down);
    }

    #[test]
    fn log_round_trip() {
        let mut log = InputLog::new(120);
        for i in 0..100 {
            log.push(Controls { throttle: i as f32 / 100.0, steer: (i as f32 * 0.1).sin(), gear_down: i == 7, ..Default::default() });
        }
        let back = InputLog::from_bytes(&log.to_bytes()).unwrap();
        assert_eq!(back, log);
        assert_eq!(InputPlayer::new(&back).count(), 100);
        assert!(InputLog::from_bytes(&log.to_bytes()[..50]).is_err());
    }

    #[test]
    fn keys_ramp_and_buttons_pulse() {
        let mut m = InputMapper::new(Bindings::default());
        m.set_source(SourceKind::Key, "KeyW", 1.0);
        m.set_source(SourceKind::Key, "KeyD", 1.0);
        m.set_source(SourceKind::Key, "KeyE", 1.0);
        let a = m.sample(0.1);
        assert!(a.throttle > 0.29 && a.throttle < 0.31 && a.steer > 0.0 && a.gear_up);
        let b = m.sample(0.1);
        assert!(!b.gear_up && b.throttle > a.throttle);
        m.set_source(SourceKind::Pad, "LeftStickX", 0.05);
        assert_eq!(deadzone(0.05, 0.08), 0.0);
        assert!((deadzone(1.0, 0.08) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn bad_lines_are_reported() {
        assert!(Bindings::parse("fly = key:KeyF").is_err());
        assert!(Bindings::parse("steer = LeftStickX").is_err());
        assert!(Bindings::parse("steer = pad:LeftStickX invert").unwrap().bindings[0].invert);
    }
}

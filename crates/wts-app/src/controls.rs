//! The controls a person uses in `ots play`, laid out like the stock game's defaults.
//!
//! Sources for the stock layout (clean room, read as data; nothing is copied here):
//! the game's own `/def/default_input_setup.sii` in the player's install (keyboard keys of the
//! driving actions, the XInput gamepad layout with its short and long presses, dead zones), and
//! SCS's public page on `controls.sii` (<https://eurotrucksimulator2.com/input_config.php>).
//! `docs/controls.md` has the table: stock, ours, missing.
//!
//! What lives here:
//! - [`BINDINGS`]: the driving axes and buttons for `wts_input::InputMapper`.
//! - [`act`]: every other key, as an [`Act`] the frame loop carries out.
//! - Mouse look in the cab ([`device_event`], [`look`]), and the right stick of a gamepad.
//! - The gamepad's buttons with the stock short and long presses ([`Tee`], [`pad_frame`]).
//! - A scripted key-press run for checks ([`script_due`], [`observe`]): `OTS_KEYS`.
//!
//! Nothing here allocates in a frame, except the scripted run, which is a test.

use std::sync::Mutex;

use winit::event::DeviceEvent;
use winit::keyboard::KeyCode;
use wts_input::{AxisDevice, Controls, SourceKind};

/// Driving bindings: stock keyboard defaults, and the stock XInput axes. The gamepad's buttons
/// are not here: stock tells short from long presses, which [`pad_frame`] does.
pub const BINDINGS: &str = "\
throttle = key:KeyW
throttle = key:ArrowUp
brake = key:KeyS
brake = key:ArrowDown
steer_left = key:KeyA
steer_left = key:ArrowLeft
steer_right = key:KeyD
steer_right = key:ArrowRight
gear_up = key:ShiftLeft
gear_up = key:ShiftRight
gear_down = key:ControlLeft
gear_down = key:ControlRight
camera_next = key:Digit9
parking_brake = key:Space

throttle = pad:RightTrigger2
brake = pad:LeftTrigger2
steer = pad:LeftStickX

deadzone.steer = 0.16
deadzone.pedal = 0.1
keyboard.steer_rate = 1.2
keyboard.steer_return = 2.5
keyboard.pedal_rate = 3.0
";

/// The key list shown with F1.
pub const HELP: [&str; 4] = [
    "W/S throttle, brake    A/D steer    Shift/Ctrl range up, down    Space parking brake    T couple trailer",
    "L lights    P wipers    1 cab    2 behind    9 next camera    mouse: look around in the cab    M map    F5 map zoom",
    "J job list    Test keys: F7 back on the road    F9 next city    F8 collision view    , . clock -/+ 30 min    / clock runs, stops",
    "F1 this help    F3 frame time    F6 save    F10 picture    Esc quit",
];

/// What a key or a gamepad button asks for, outside the driving axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Quit,
    /// Back on the nearest lane (test key).
    Reset,
    /// The next city of the list (test key).
    NextCity,
    Shot,
    QuickSave,
    /// A key of the clock (`daynight.rs` takes T, G and Y).
    Day(KeyCode),
    CollideView,
    /// Couple or drop the trailer.
    Hitch,
    Lights,
    Wipers,
    /// Camera 1 (cab) or 2 (behind the truck).
    View(u8),
    /// The other of the two cameras.
    ViewNext,
    /// A key of the HUD (`hud.rs` takes M, F5, PageUp, PageDown, F1, F3).
    Hud(KeyCode),
    ParkingBrake,
}

/// The action of a key press. Stock keys first, then ours where stock has nothing to match.
pub fn act(code: KeyCode) -> Option<Act> {
    Some(match code {
        // Stock defaults.
        KeyCode::Escape => Act::Quit,
        KeyCode::KeyT => Act::Hitch,
        KeyCode::KeyL => Act::Lights,
        KeyCode::KeyP => Act::Wipers,
        KeyCode::Digit1 => Act::View(1),
        KeyCode::Digit2 => Act::View(2),
        KeyCode::KeyM | KeyCode::F5 | KeyCode::F3 => Act::Hud(code),
        KeyCode::F10 | KeyCode::F12 => Act::Shot,
        // Ours: help, saving and test keys, on keys stock leaves alone or uses for things we lack.
        KeyCode::F1 | KeyCode::PageUp | KeyCode::PageDown => Act::Hud(code),
        KeyCode::F6 => Act::QuickSave,
        KeyCode::F7 => Act::Reset,
        KeyCode::F8 => Act::CollideView,
        KeyCode::F9 => Act::NextCity,
        KeyCode::Period => Act::Day(KeyCode::KeyT),
        KeyCode::Comma => Act::Day(KeyCode::KeyG),
        KeyCode::Slash => Act::Day(KeyCode::KeyY),
        _ => return None,
    })
}

// ---- looking around in the cab ------------------------------------------------

/// Degrees the head turns per count of raw mouse motion. Not measured against stock.
const MOUSE_DEG: f64 = 0.08;
/// Degrees a second at full right-stick deflection. Not measured against stock.
const STICK_DEG_S: f64 = 110.0;
const YAW_LIMIT: f64 = 150.0;
const PITCH_LIMIT: (f64, f64) = (-50.0, 35.0);

/// A press shorter than this is a short press, seconds. Stock's own limit is not public.
const LONG_PRESS: f32 = 0.4;
/// Stock dead zone of the look stick.
const LOOK_DEAD: f32 = 0.16;

#[derive(Clone, Copy, Default)]
struct Button {
    down: bool,
    held: f32,
    fired: bool,
}

/// The gamepad buttons with press-length rules, in the order of [`PAD_BUTTONS`].
const PAD_BUTTONS: [(&str, Option<Act>, Option<Act>); 7] = [
    // (gilrs name, short press, long press): stock XInput layout.
    ("DPadUp", Some(Act::ViewNext), Some(Act::View(1))),
    ("DPadDown", Some(Act::Wipers), Some(Act::ParkingBrake)),
    ("DPadLeft", None, Some(Act::Hitch)),
    ("West", Some(Act::Lights), None),
    ("North", Some(Act::Hud(KeyCode::F5)), None),
    ("Select", Some(Act::Hud(KeyCode::KeyM)), None),
    ("Start", Some(Act::Quit), None),
];

struct State {
    /// Mouse look is taken (in the cab, window active).
    looking: bool,
    yaw: f64,
    pitch: f64,
    buttons: [Button; PAD_BUTTONS.len()],
    /// Latest raw values: each button of [`PAD_BUTTONS`], then LB, right stick X and Y.
    raw: [f32; PAD_BUTTONS.len() + 3],
    stick_up: bool,
    stick_down: bool,
    gears: (bool, bool),
    script: Vec<(f64, KeyCode, bool)>,
    script_next: usize,
    watch: [bool; 8],
}

const LB: usize = PAD_BUTTONS.len();
const RX: usize = LB + 1;
const RY: usize = LB + 2;

static STATE: Mutex<State> = Mutex::new(State {
    looking: false,
    yaw: 0.0,
    pitch: 0.0,
    buttons: [Button { down: false, held: 0.0, fired: false }; PAD_BUTTONS.len()],
    raw: [0.0; PAD_BUTTONS.len() + 3],
    stick_up: false,
    stick_down: false,
    gears: (false, false),
    script: Vec::new(),
    script_next: 0,
    watch: [false; 8],
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Raw mouse motion: turns the head while [`set_looking`] is on.
pub fn device_event(event: &DeviceEvent) {
    if let DeviceEvent::MouseMotion { delta } = event {
        let mut s = state();
        if s.looking {
            s.yaw = (s.yaw + delta.0 * MOUSE_DEG).clamp(-YAW_LIMIT, YAW_LIMIT);
            s.pitch = (s.pitch - delta.1 * MOUSE_DEG).clamp(PITCH_LIMIT.0, PITCH_LIMIT.1);
        }
    }
}

/// Whether the mouse and the right stick turn the head: in the cab, with the window active.
/// Leaving the cab puts the head back to straight ahead.
pub fn set_looking(on: bool) {
    let mut s = state();
    if s.looking && !on {
        (s.yaw, s.pitch) = (0.0, 0.0);
    }
    s.looking = on;
}

/// Where the head is turned, degrees: yaw to the right, pitch up.
pub fn look() -> (f64, f64) {
    let s = state();
    (s.yaw, s.pitch)
}

// ---- gamepad buttons ----------------------------------------------------------

/// Passes a device's sources on to the mapper and keeps the gamepad's buttons for
/// [`pad_frame`].
pub struct Tee<'a, D: AxisDevice>(pub &'a mut D);

impl<D: AxisDevice> AxisDevice for Tee<'_, D> {
    fn poll(&mut self, sink: &mut dyn FnMut(SourceKind, &str, f32)) {
        let mut s = state();
        self.0.poll(&mut |kind, name, value| {
            if kind == SourceKind::Pad {
                pad_source(&mut s, name, value);
            }
            sink(kind, name, value);
        });
    }
}

fn pad_source(s: &mut State, name: &str, value: f32) {
    let slot = match name {
        "LeftTrigger" => Some(LB),
        "RightStickX" => Some(RX),
        "RightStickY" => Some(RY),
        _ => PAD_BUTTONS.iter().position(|b| b.0 == name),
    };
    if let Some(i) = slot {
        s.raw[i] = value;
    }
}

/// One frame of the gamepad's buttons: the actions due now. A short press acts on release, a
/// long press once the button has been down for [`LONG_PRESS`]. With LB held, the right stick
/// shifts (up: range up, down: range down); without it the stick turns the head.
pub fn pad_frame(dt: f32) -> [Option<Act>; PAD_BUTTONS.len()] {
    let mut out = [None; PAD_BUTTONS.len()];
    let mut s = state();
    let s = &mut *s;
    for (i, (_, short, long)) in PAD_BUTTONS.iter().enumerate() {
        let down = s.raw[i] > 0.5;
        let b = &mut s.buttons[i];
        if down {
            b.held = if b.down { b.held + dt } else { 0.0 };
            if b.held >= LONG_PRESS && !b.fired && long.is_some() {
                b.fired = true;
                out[i] = *long;
            }
        } else if b.down {
            if !b.fired {
                out[i] = *short;
            }
            b.fired = false;
        }
        b.down = down;
    }
    let (x, y) = (s.raw[RX], s.raw[RY]);
    if s.raw[LB] > 0.5 {
        let (up, down) = (y > 0.5, y < -0.5);
        s.gears = (s.gears.0 | (up && !s.stick_up), s.gears.1 | (down && !s.stick_down));
        (s.stick_up, s.stick_down) = (up, down);
    } else {
        (s.stick_up, s.stick_down) = (false, false);
        if s.looking {
            let dead = |v: f32| if v.abs() < LOOK_DEAD { 0.0 } else { f64::from((v.abs() - LOOK_DEAD) / (1.0 - LOOK_DEAD) * v.signum()) };
            s.yaw = (s.yaw + dead(x) * STICK_DEG_S * f64::from(dt)).clamp(-YAW_LIMIT, YAW_LIMIT);
            s.pitch = (s.pitch + dead(y) * STICK_DEG_S * f64::from(dt)).clamp(PITCH_LIMIT.0, PITCH_LIMIT.1);
        }
    }
    out
}

/// Adds the gamepad's shifts (LB with the right stick) to this tick's controls.
pub fn pad_gears(c: &mut Controls) {
    let mut s = state();
    c.gear_up |= s.gears.0;
    c.gear_down |= s.gears.1;
    s.gears = (false, false);
}

// ---- scripted key presses (a check, not play) ----------------------------------

const KEYS: [(&str, KeyCode); 35] = [
    ("Escape", KeyCode::Escape),
    ("KeyW", KeyCode::KeyW),
    ("KeyS", KeyCode::KeyS),
    ("KeyA", KeyCode::KeyA),
    ("KeyD", KeyCode::KeyD),
    ("ArrowUp", KeyCode::ArrowUp),
    ("ArrowDown", KeyCode::ArrowDown),
    ("ArrowLeft", KeyCode::ArrowLeft),
    ("ArrowRight", KeyCode::ArrowRight),
    ("ShiftLeft", KeyCode::ShiftLeft),
    ("ShiftRight", KeyCode::ShiftRight),
    ("ControlLeft", KeyCode::ControlLeft),
    ("ControlRight", KeyCode::ControlRight),
    ("Space", KeyCode::Space),
    ("KeyT", KeyCode::KeyT),
    ("KeyL", KeyCode::KeyL),
    ("KeyP", KeyCode::KeyP),
    ("KeyM", KeyCode::KeyM),
    ("Digit1", KeyCode::Digit1),
    ("Digit2", KeyCode::Digit2),
    ("Digit9", KeyCode::Digit9),
    ("F1", KeyCode::F1),
    ("F3", KeyCode::F3),
    ("F5", KeyCode::F5),
    ("F6", KeyCode::F6),
    ("F7", KeyCode::F7),
    ("F8", KeyCode::F8),
    ("F9", KeyCode::F9),
    ("F10", KeyCode::F10),
    ("F12", KeyCode::F12),
    ("Comma", KeyCode::Comma),
    ("Period", KeyCode::Period),
    ("Slash", KeyCode::Slash),
    ("PageUp", KeyCode::PageUp),
    ("PageDown", KeyCode::PageDown),
];

/// Reads `OTS_KEYS`: `seconds:Key[:held seconds]`, separated by commas, for example
/// `2:KeyW:3,6:KeyT`. A key is held 0.15 s unless told. Call once before the first frame.
pub fn script_start() {
    let Ok(text) = std::env::var("OTS_KEYS") else { return };
    let mut list = Vec::new();
    for item in text.split(',').map(str::trim).filter(|i| !i.is_empty()) {
        let mut parts = item.split(':');
        let at = parts.next().and_then(|t| t.parse::<f64>().ok());
        let key = parts.next().and_then(|n| KEYS.iter().find(|k| k.0 == n)).map(|k| k.1);
        let held = parts.next().map_or(Some(0.15), |h| h.parse::<f64>().ok());
        match (at, key, held) {
            (Some(at), Some(key), Some(held)) => {
                list.push((at, key, true));
                list.push((at + held, key, false));
            }
            _ => eprintln!("OTS_KEYS: cannot read \"{item}\" (seconds:Key[:held seconds])"),
        }
    }
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!("controls check: {} scripted key presses", list.len() / 2);
    let mut s = state();
    s.script = list;
    s.script_next = 0;
}

/// The next scripted key event due at `time_s` (key, pressed), one per call until none is left.
pub fn script_due(time_s: f64) -> Option<(KeyCode, bool)> {
    let mut s = state();
    let (at, key, pressed) = *s.script.get(s.script_next)?;
    if at > time_s {
        return None;
    }
    s.script_next += 1;
    if pressed {
        println!("controls check: {time_s:6.2} s key {key:?} -> {}", act(key).map_or("driving input".to_string(), |a| format!("{a:?}")));
    }
    Some((key, pressed))
}

/// During a scripted key run, prints each change of what the keys drive, so the run's output
/// shows every binding doing its work. `state_now` is: lights, in the cab, trailer coupled.
pub fn observe(time_s: f64, c: &Controls, gear: i32, state_now: [bool; 3]) {
    let mut s = state();
    if s.script.is_empty() {
        return;
    }
    const NAMES: [&str; 8] = ["throttle", "brake", "steer left", "steer right", "parking brake", "lights", "cab camera", "trailer coupled"];
    let now = [c.throttle > 0.5, c.brake > 0.5, c.steer < -0.5, c.steer > 0.5, c.parking_brake, state_now[0], state_now[1], state_now[2]];
    for i in 0..now.len() {
        if now[i] != s.watch[i] {
            println!("controls check: {time_s:6.2} s {} {}", NAMES[i], if now[i] { "on" } else { "off" });
        }
    }
    s.watch = now;
    if c.gear_up || c.gear_down {
        println!("controls check: {time_s:6.2} s range {} asked (gear now {gear})", if c.gear_up { "up" } else { "down" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(Vec<(&'static str, f32)>);

    impl AxisDevice for Fake {
        fn poll(&mut self, sink: &mut dyn FnMut(SourceKind, &str, f32)) {
            for (n, v) in &self.0 {
                sink(SourceKind::Pad, n, *v);
            }
        }
    }

    fn feed(values: &[(&'static str, f32)]) {
        Tee(&mut Fake(values.to_vec())).poll(&mut |_, _, _| {});
    }

    /// One test, because the state is shared.
    #[test]
    fn pad_presses_keys_and_look() {
        // Short press of d-pad down: wipers, on release.
        feed(&[("DPadDown", 1.0)]);
        assert_eq!(pad_frame(0.1), [None; 7]);
        feed(&[("DPadDown", 0.0)]);
        assert_eq!(pad_frame(0.1)[1], Some(Act::Wipers));
        // Long press: parking brake once, nothing on release.
        feed(&[("DPadDown", 1.0)]);
        let mut seen = Vec::new();
        for _ in 0..8 {
            seen.extend(pad_frame(0.1).into_iter().flatten());
        }
        feed(&[("DPadDown", 0.0)]);
        seen.extend(pad_frame(0.1).into_iter().flatten());
        assert_eq!(seen, vec![Act::ParkingBrake]);
        // A button with no long press still acts when held long, on release.
        feed(&[("West", 1.0)]);
        for _ in 0..8 {
            assert_eq!(pad_frame(0.1), [None; 7]);
        }
        feed(&[("West", 0.0)]);
        assert_eq!(pad_frame(0.1)[3], Some(Act::Lights));
        // LB with the right stick shifts once per push.
        feed(&[("LeftTrigger", 1.0), ("RightStickY", 1.0)]);
        pad_frame(0.1);
        pad_frame(0.1);
        let mut c = Controls::default();
        pad_gears(&mut c);
        assert!(c.gear_up && !c.gear_down);
        let mut c = Controls::default();
        pad_gears(&mut c);
        assert!(!c.gear_up);
        // Without LB the stick turns the head, only in the cab.
        feed(&[("LeftTrigger", 0.0), ("RightStickY", 0.0), ("RightStickX", 1.0)]);
        pad_frame(0.5);
        assert_eq!(look(), (0.0, 0.0));
        set_looking(true);
        pad_frame(0.5);
        assert!((look().0 - 55.0).abs() < 1e-6, "{:?}", look());
        device_event(&DeviceEvent::MouseMotion { delta: (100.0, -50.0) });
        assert!((look().0 - 63.0).abs() < 1e-6 && (look().1 - 4.0).abs() < 1e-6, "{:?}", look());
        set_looking(false);
        assert_eq!(look(), (0.0, 0.0));
        // Stock keys.
        assert_eq!(act(KeyCode::KeyT), Some(Act::Hitch));
        assert_eq!(act(KeyCode::KeyP), Some(Act::Wipers));
        assert_eq!(act(KeyCode::KeyH), None);
        assert!(wts_input::Bindings::parse(BINDINGS).is_ok());
    }
}

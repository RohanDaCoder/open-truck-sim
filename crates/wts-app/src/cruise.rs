//! Cruise control: C holds the speed the truck has when the key is pressed; C again or the
//! brake lets go. Stock key from the install's `/def/default_input_setup.sii` (`cruiectrl`,
//! keyboard C, gamepad B held); stock has no default keys for faster, slower or resume.
//!
//! It works on the driver's pedal, not inside the simulation: each frame it raises the throttle
//! the simulation gets to what holds the set speed. It never brakes, so the truck runs over the
//! set speed downhill.
//!
//! Not measured against stock: the lowest speed it takes (30 km/h here, the figure players
//! report), how hard it pulls back to the set speed, and that only the brake cancels it.

use std::sync::Mutex;

/// Lowest speed cruise control takes, m/s (30 km/h).
const MIN_SPEED: f32 = 30.0 / 3.6;
/// Brake pedal share that cancels it.
const BRAKE_CANCEL: f32 = 0.05;
/// Throttle per m/s under the set speed.
const GAIN: f32 = 0.6;
/// One step of the set speed, km/h: the stock setting `g_cruise_control_grid` is 5 in a fresh
/// profile. The set speed moves to the next multiple of it.
const GRID: f32 = 5.0 / 3.6;
/// Throttle per m/s under the set speed, per second (takes up the load of a hill).
const GAIN_SLOW: f32 = 0.10;
/// Throttle added per second per m/s2 the truck is slowing down: stock's throttle climbs while the truck still
/// runs over the set speed, at about 0.6 per m/s2 per second; 0.8 and an integral gain of 0.10 fit the stock curve of the `cruise` script (docs/controls.md, 2026-12-06).
const GAIN_ACCEL: f32 = 0.8;
/// The most of the pedal at the press that the hold starts from: a steady pedal is the load, a floored one is not.
const HOLD_START_MAX: f32 = 0.35;

struct State {
    /// The key was pressed since the last frame.
    pressed: bool,
    /// Steps asked for since the last frame: up positive.
    step: i8,
    /// The speed held, m/s.
    set: Option<f32>,
    /// The slow part of the throttle, 0 to 1.
    hold: f32,
    /// The truck's speed the frame before, and its acceleration (filtered), m/s and m/s2.
    last_speed: f32,
    accel: f32,
}

static STATE: Mutex<State> = Mutex::new(State {
    pressed: false,
    step: 0,
    set: None,
    hold: 0.0,
    last_speed: 0.0,
    accel: 0.0,
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The cruise control key.
pub fn key() {
    state().pressed = true;
}

/// A set speed step key: up or down one [`GRID`] step. Nothing while cruise control is off.
pub fn step(up: bool) {
    state().step += if up { 1 } else { -1 };
}

/// The speed held, m/s, while it is on.
pub fn set_speed() -> Option<f32> {
    state().set
}

/// Once a frame, before the pedals go to the simulation: `speed` is the truck's, m/s (forward
/// positive); `throttle` and `brake` are the driver's pedals. Gives the throttle to use.
pub fn frame(dt: f32, speed: f32, throttle: f32, brake: f32) -> f32 {
    let mut s = state();
    // Acceleration from the speed change, smoothed over about 0.15 s.
    let raw = if dt > 0.0 && s.last_speed > 0.0 {
        (speed - s.last_speed) / dt
    } else {
        0.0
    };
    s.last_speed = speed;
    s.accel += (raw - s.accel) * (dt / (dt + 0.15)).min(1.0);
    if std::mem::take(&mut s.pressed) {
        match s.set {
            Some(_) => {
                s.set = None;
                println!("cruise control: off (key) at {:.1} mph", speed * 2.236_94);
            }
            None if speed >= MIN_SPEED => {
                s.set = Some(speed);
                s.hold = throttle.min(HOLD_START_MAX);
                println!(
                    "cruise control: holding {:.1} mph ({:.1} km/h)",
                    speed * 2.236_94,
                    speed * 3.6
                );
            }
            None => println!(
                "cruise control: not taken under {:.0} km/h (at {:.1} km/h)",
                MIN_SPEED * 3.6,
                speed * 3.6
            ),
        }
    }
    let step = std::mem::take(&mut s.step);
    if let (Some(set), true) = (s.set, step != 0) {
        let cells = set / GRID;
        let next = (if step > 0 {
            (cells + 0.01).floor() + f32::from(step)
        } else {
            (cells - 0.01).ceil() + f32::from(step)
        } * GRID)
            .max(MIN_SPEED);
        s.set = Some(next);
        println!(
            "cruise control: set speed {:.1} mph ({:.0} km/h)",
            next * 2.236_94,
            next * 3.6
        );
    }
    let Some(set) = s.set else { return throttle };
    if brake > BRAKE_CANCEL {
        s.set = None;
        println!("cruise control: off (brake) at {:.1} mph", speed * 2.236_94);
        return throttle;
    }
    let under = set - speed;
    s.hold = (s.hold + (under * GAIN_SLOW - s.accel * GAIN_ACCEL) * dt).clamp(0.0, 1.0);
    throttle.max((s.hold + under * GAIN).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test: the state is one global.
    #[test]
    fn takes_holds_and_cancels() {
        // Too slow: not taken.
        key();
        assert_eq!(frame(0.016, 5.0, 0.3, 0.0), 0.3);
        assert_eq!(set_speed(), None);
        // Taken at 20 m/s; under the set speed it adds throttle, over it it adds none.
        key();
        frame(0.016, 20.0, 0.0, 0.0);
        assert_eq!(set_speed(), Some(20.0));
        assert!(frame(0.016, 19.0, 0.0, 0.0) > 0.5);
        assert_eq!(frame(0.016, 23.0, 0.0, 0.0), 0.0);
        // The driver's own pedal still counts.
        assert_eq!(frame(0.016, 23.0, 0.8, 0.0), 0.8);
        // The brake cancels.
        frame(0.016, 20.0, 0.0, 0.5);
        assert_eq!(set_speed(), None);
        // Steps go to the next multiple of 5 km/h, and not under the least speed.
        key();
        frame(0.016, 20.0, 0.0, 0.0);
        step(true);
        frame(0.016, 20.0, 0.0, 0.0);
        assert!((set_speed().unwrap() * 3.6 - 75.0).abs() < 0.01);
        step(false);
        step(false);
        frame(0.016, 20.0, 0.0, 0.0);
        assert!((set_speed().unwrap() * 3.6 - 65.0).abs() < 0.01);
        key();
        frame(0.016, 20.0, 0.0, 0.0);
        // The key cancels.
        key();
        frame(0.016, 20.0, 0.0, 0.0);
        key();
        frame(0.016, 20.0, 0.0, 0.0);
        assert_eq!(set_speed(), None);
    }
}

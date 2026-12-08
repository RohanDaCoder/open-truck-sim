//! The parts of the sound state that need more than a field copy: the torque scale of the stock `load`
//! parameter and the stalk and switch positions for the click sounds (`docs/sound.md`, spec
//! `sound-rules.md` sections 7 and 8). `play.rs` calls [`state`] once a frame (sound hook 4).

use wts_audio::truck_sound::TruckSoundState;

/// Engine numbers the torque scale needs, from the truck's spec.
#[derive(Clone, Copy)]
pub struct Engine {
    /// Peak torque, N m.
    pub peak: f32,
    /// `resistance_torque`, N m at 2000 rev/min.
    pub resistance: f32,
}

/// The extra fields: normalized torque `x` and the zero-torque level `A` (`[inferred]` scale: 0 at the engine's own
/// friction torque, 1 at the peak torque, so a free-running engine is at `A`), the stalk and switch positions.
pub fn state(
    engine: Engine,
    rpm: f32,
    torque: f32,
    lights: &crate::truck_lights::Frame,
    lights_on: bool,
    wiper_mode: u8,
) -> TruckSoundState {
    // The engine's friction torque at this speed, the term of the drive model's own friction line (a magnitude).
    let w = rpm.max(0.0) / 9.5493;
    let friction = (0.0015 * w + 0.66) * engine.resistance;
    let span = (engine.peak + friction).max(1.0);
    let level = crate::brakes::retarder_level().0;
    TruckSoundState {
        torque_x: ((torque + friction) / span).clamp(0.0, 1.0),
        torque_zero: (friction / span).clamp(0.0, 1.0),
        stalk: lights.stalk,
        hazard_switch: lights.hazard,
        wiper_mode,
        retarder_level: level,
        lights_stage: if !lights_on {
            0
        } else if crate::truck_lights::low_beam() > 0.0 {
            2
        } else {
            1
        },
        high_beam: lights.high_beam,
        flash_to_pass: false, // no flash-to-pass key in `ots play` yet
        ..Default::default()
    }
}

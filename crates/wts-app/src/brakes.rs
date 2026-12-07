//! Engine brake and retarder keys, on the stock defaults: B held is the engine brake, `;` and `'`
//! step the retarder up and down (key names from the game's `/def/default_input_setup.sii`, read
//! as data). The keys set a few atomics; the simulation thread reads them once a step
//! ([`apply`]) and the sound reads [`sound`]. Nothing here allocates.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

static ENGINE: AtomicBool = AtomicBool::new(false);
static RETARDER: AtomicU8 = AtomicU8::new(0);
/// Retarder levels of the truck in the simulation (0: it has none), written by [`apply`].
static LEVELS: AtomicU8 = AtomicU8::new(0);

/// The engine brake key went down or up.
pub fn engine_brake(down: bool) {
    if ENGINE.swap(down, Relaxed) != down {
        println!("engine brake: {}", if down { "on" } else { "off" });
    }
}

/// A retarder key: one level up or down.
pub fn retarder(up: bool) {
    let levels = LEVELS.load(Relaxed);
    if levels == 0 {
        println!("retarder: this truck's transmission has none");
        return;
    }
    let now = RETARDER.load(Relaxed);
    let next = if up { (now + 1).min(levels) } else { now.saturating_sub(1) };
    RETARDER.store(next, Relaxed);
    println!("retarder: level {next} of {levels}");
}

/// The retarder level and the truck's level count, for a dash or HUD lamp.
#[allow(dead_code)] // read by the HUD when it gets a retarder lamp
pub fn retarder_level() -> (u8, u8) {
    (RETARDER.load(Relaxed), LEVELS.load(Relaxed))
}

/// Once a simulation step: hands the keys' state to the truck.
pub fn apply(truck: &mut wts_drive::Truck) {
    let levels = truck.spec().gearbox.retarder.min(255) as u8;
    LEVELS.store(levels, Relaxed);
    truck.set_engine_brake(f32::from(u8::from(ENGINE.load(Relaxed))));
    truck.set_retarder(if levels == 0 { 0.0 } else { f32::from(RETARDER.load(Relaxed).min(levels)) / f32::from(levels) });
}

/// Engine brake level for the sound, 0 to 1: it only works off the throttle.
pub fn sound(throttle: f32) -> f32 {
    if ENGINE.load(Relaxed) && throttle <= 0.01 { 1.0 } else { 0.0 }
}

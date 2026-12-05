//! The truck, following the M2 drivetrain behavior spec (a plain-language
//! document kept outside the repo; section numbers below are its sections).
//!
//! Stepping (2.1 to 2.3): a fixed step of 16,666 microseconds (60 Hz), at most
//! seven steps a frame ([`FrameClock`]), and three explicit vehicle sub-steps
//! a step. Each sub-step: steering, ground probes, suspension, powertrain
//! (engine torque from the last sub-step's engine speed, brakes, wheel spin
//! solved together with the tire bristles, gearbox speed, engine speed through
//! the clutch), drag, gravity, then the chassis velocity and pose.
//!
//! The chassis is one rigid body integrated here. The wheels are not bodies:
//! each is a suspension force plus a spin state (section 6). There is no
//! constraint pass yet, because nothing is jointed to the chassis (no cabin
//! body, no trailer); `rapier3d` supplies the math types and, through
//! `parry`, the ground ray casts.
//!
//! No wall clock, no threads, no hash-map order and no heap use in a tick:
//! the same inputs give the same states bit for bit.
//!
//! Every value the game files give is read by [`crate::data`]. Every value
//! that is a working assumption (a player setting's default, an open question
//! of the spec's section 9, or something the spec does not cover) is a field
//! of [`Tuning`], with the section and the spec's confidence mark.

use rapier3d::math::{Rotation as Quat, Vector as Vec3};
use wts_input::Controls;

use crate::collision::CollisionView;
use crate::data::{SuspensionClass, TruckSpec};
use crate::state::{MAX_WHEELS, ReplayHash, TruckState};

/// Simulation steps per second (2.1).
pub const TICK_HZ: u32 = 60;
/// Vehicle sub-steps per step (2.3).
pub const SUBSTEPS: u32 = 3;
/// Length of a step, microseconds (2.1).
pub const STEP_US: i64 = 16_666;
/// The most frame time one frame may add, microseconds (2.1).
pub const MAX_FRAME_US: i64 = 100_000;
/// Most steps one frame runs (what the clamp above allows).
pub const MAX_STEPS_PER_FRAME: u32 = 7;

const DT: f32 = STEP_US as f32 * 1e-6;
const H: f32 = DT / SUBSTEPS as f32;
const G: f32 = 9.81;
const RPM: f32 = 30.0 / std::f32::consts::PI;
/// The suspension probe starts this far above the wheel centre at full compression.
const RAY_HEAD: f32 = 0.5;
/// The physics frame is moved when the truck is this far from its origin, metres.
const REBASE_AT: f32 = 256.0;
/// Most entries of a steering table: -70 to 70 degrees.
const STEER_TABLE: usize = 141;

/// Frame time to step count (2.1): frame time is clamped to 100 ms and added
/// to an accumulator; steps run while it is above zero. It may end below
/// zero, so the simulation can be up to one step ahead of real time.
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameClock {
    accumulator_us: i64,
}

impl FrameClock {
    /// How many steps to run for a frame that took `frame_us` microseconds.
    pub fn steps(&mut self, frame_us: u64) -> u32 {
        self.accumulator_us += (frame_us.min(MAX_FRAME_US as u64)) as i64;
        let mut n = 0;
        while self.accumulator_us > 0 {
            self.accumulator_us -= STEP_US;
            n += 1;
        }
        n
    }
}

/// Where the steering command comes from (7.3, 7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteeringMode {
    /// Keyboard or gamepad: the command is a rate, with self-centering.
    Relative,
    /// Steering wheel: the command is the steering value itself.
    Absolute,
}

/// Working assumptions. Nothing here is read from the game files. Marks are
/// the spec's: `[code]` seen in the game, `[inferred]` not confirmed; "ours"
/// means the spec does not cover it at all.
#[derive(Debug, Clone, PartialEq)]
pub struct Tuning {
    /// Share of `tank_size` on board. 6.7 gives 0.832 kg a liter `[code]`; the fill is ours.
    pub fuel_fraction: f32,
    /// `g_truck_stability`. 6.7, section 9 row 19 `[inferred]`: default 0.5.
    pub truck_stability: f32,
    /// `g_suspension_stiffness`. 6.2 `[code]`: default 1.
    pub suspension_stiffness: f32,
    /// Ground friction, longitudinal and lateral: static, then kinetic. 5.2, section 9 row 10 `[inferred]`.
    pub mu_static: [f32; 2],
    pub mu_kinetic: [f32; 2],
    /// Ground rolling resistance over the reference road's. 5.5 `[inferred]`: 1 on a road.
    pub crr_ratio: f32,
    /// Road wetness 0..1 (5.2 `[inferred]`); the tire state value `X` is 0 (section 9 row 11).
    pub wetness: f32,
    /// Ambient temperature for the brakes, degrees C. 5.6 `[inferred]`; the value is ours.
    pub ambient_c: f32,
    /// `g_brake_intensity`. 5.7 `[code]`: default 1.
    pub brake_intensity: f32,
    /// `g_abs`. 5.7, section 9 row 22 `[inferred]`: on.
    pub abs: bool,
    /// Steering value past which the inner wheels get the 0.4 ABS threshold. 5.7 says "in a turn"; the value is ours.
    pub abs_turn_steer: f32,
    /// Adaptive-shift setting `Q`. 4.6 `[inferred]` identity; 0 (off) is ours.
    pub adaptive_shift: f32,
    /// Clutch range setting `q`. 4.1 `[inferred]` identity; 1 is ours.
    pub clutch_range: f32,
    /// Gear the automatic pulls away in. 4.9, section 9 row 8 `[inferred]`: first.
    pub start_gear: i32,
    /// Pedal above which the automatic leaves neutral. Ours (4.9 did not read the rule).
    pub start_throttle: f32,
    /// A stalled engine restarts by itself once it is in neutral. Ours (no starter input yet).
    pub auto_restart: bool,
    /// The unknown per-vehicle engine torque multiplier. 3.6, section 9 row 3 `[inferred]`: 1.
    pub engine_torque_scale: f32,
    /// Engine plus transmission wear `d`. 3.6 `[inferred]`: 0 for M2.
    pub wear: f32,
    /// Steering sensitivity option `S`. 7.3, section 9 row 16 `[inferred]`: 1.
    pub steer_sensitivity: f32,
    /// `g_steer_autocenter`. 7.3 `[inferred]` identity; on is ours.
    pub autocenter: bool,
    /// Rate limit `R` of wheel steering, steering units a second. 7.4 `[inferred]`: unlimited.
    pub wheel_rate: f32,
    /// Sub-steps a wheel still counts as touching after its last probe hit. 5.8 `[code]` gives no count; ours.
    pub contact_hold: u32,
    /// Body corners against the ground: stiffness as body weights per metre, and friction. Ours.
    pub body_stiffness: f32,
    pub body_friction: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            fuel_fraction: 0.5,
            truck_stability: 0.5,
            suspension_stiffness: 1.0,
            mu_static: [0.9, 0.9],
            mu_kinetic: [0.75, 0.75],
            crr_ratio: 1.0,
            wetness: 0.0,
            ambient_c: 20.0,
            brake_intensity: 1.0,
            abs: true,
            abs_turn_steer: 0.05,
            adaptive_shift: 0.0,
            clutch_range: 1.0,
            start_gear: 1,
            start_throttle: 0.02,
            auto_restart: true,
            engine_torque_scale: 1.0,
            wear: 0.0,
            steer_sensitivity: 1.0,
            autocenter: true,
            wheel_rate: f32::INFINITY,
            contact_hold: 3,
            body_stiffness: 20.0,
            body_friction: 0.5,
        }
    }
}

/// D, N, R of the automatic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Range {
    Reverse,
    Neutral,
    Drive,
}

/// Where an automatic shift is (4.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// No shift: the clutch closes (in gear) or stays open (neutral).
    Steady,
    /// The clutch is opening.
    Opening,
    /// Clutch open, old ratio still selected.
    Waiting,
}

/// The spring curve of 6.1: 21 samples from 0 to 1, linear between them.
const SPRING_CURVE: [f32; 21] =
    [0.0, 0.05, 0.10, 0.15, 0.20, 0.251, 0.303, 0.361, 0.413, 0.464, 0.523, 0.592, 0.643, 0.696, 0.748, 0.821, 0.896, 0.962, 1.027, 1.593, 2.159];

fn spring_curve(x: f32) -> f32 {
    let a = x.abs();
    let c = if a >= 0.999 {
        2.159 * a
    } else {
        let t = a * 20.0;
        let i = (t as usize).min(19);
        SPRING_CURVE[i] + (SPRING_CURVE[i + 1] - SPRING_CURVE[i]) * (t - i as f32)
    };
    c.copysign(x)
}

fn approach(v: f32, target: f32, step: f32) -> f32 {
    if (target - v).abs() <= step { target } else { v + step.copysign(target - v) }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Sign with zero for zero.
fn sign(v: f32) -> f32 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Wheel {
    // Fixed.
    /// Wheel centre at kerb weight, chassis frame ("mount" in the spec; that
    /// it is this point is our reading of 5.3 and 6.4).
    mount: Vec3,
    radius: f32,
    /// Free length of the spring, metres (6.2).
    l_free: f32,
    travel: f32,
    /// Spring scale `k`, newtons per unit of the curve (6.2).
    spring: f32,
    /// Damper coefficient, newtons per unit of compression rate (6.2).
    damper: f32,
    inertia: f32,
    /// Base brake torque of the axle times the balance factor (5.6, 5.7).
    brake: f32,
    powered: bool,
    steered: bool,
    parking: bool,
    right: bool,
    // State.
    omega: f32,
    /// Bristle deflection, metres: longitudinal (positive backward), lateral (positive right).
    z: [f32; 2],
    /// Spring compression as a fraction of the free length.
    x: f32,
    rates: [f32; 5],
    rate_at: usize,
    load: f32,
    contact: bool,
    /// Sub-steps since the last probe hit.
    air: u32,
    /// Zero-crossing latch timer, seconds (5.4).
    latch: f32,
    abs_open: bool,
    /// Road-wheel angle, radians, positive right.
    angle: f32,
}

/// Constants worked out once from the spec and the tuning.
#[derive(Debug, Clone, Copy)]
struct Consts {
    mass: f32,
    com: Vec3,
    inv_inertia: Vec3,
    drag: f32,
    // Engine.
    t_max: f32,
    resistance: f32,
    idle: f32,
    i_engine: f32,
    i_trans: f32,
    k_neutral: f32,
    k_gear: f32,
    turbo_rate: f32,
    // Driveline.
    final_drive: f32,
    driven: f32,
    c_trans: f32,
    c_retarder: f32,
    // Tires.
    stiffness: [f32; 2],
    damping: [f32; 2],
    viscous: [f32; 2],
    mu_k: [f32; 2],
    mu_s: [f32; 2],
    rolling: f32,
    wheel_viscous: f32,
    // Suspension.
    rebound: f32,
    high_speed: f32,
    sway: f32,
    // Steering.
    lock_deg: f32,
    table_n: usize,
}

/// One truck in the simulation.
pub struct Truck {
    spec: TruckSpec,
    tuning: Tuning,
    c: Consts,
    /// Torque fraction every 100 rev/min (3.1).
    torque_table: Vec<f32>,
    steer_table: [[f32; STEER_TABLE]; MAX_WHEELS],
    /// World position of the physics frame's origin.
    frame_origin: [f64; 3],
    /// Chassis origin in the physics frame.
    pos: Vec3,
    rot: Quat,
    linvel: Vec3,
    angvel: Vec3,
    wheels: [Wheel; MAX_WHEELS],
    wheel_count: usize,
    /// Chassis-frame points that may touch the ground.
    body_points: [Vec3; 8],
    // Engine.
    engine_omega: f32,
    throttle_eff: f32,
    limiter_cut: bool,
    stalled: bool,
    /// Clutch output-side speed and its filtered copy (3.7).
    w_c: f32,
    w_cf: f32,
    drive_torque: f32,
    engine_brake_level: f32,
    retarder_level: f32,
    // Gearbox.
    range: Range,
    gear: i32,
    target_gear: i32,
    phase: Phase,
    wait: f32,
    /// Clutch pedal value the controller holds: 1 is open.
    clutch: f32,
    lockout: f32,
    /// Controller throttle and its hold timer (4.6).
    ctl_throttle: f32,
    ctl_hold: f32,
    kick_armed: bool,
    prev_speed: f32,
    accel: f32,
    // Brakes and steering.
    brake_temp: f32,
    steer: f32,
    steering_mode: SteeringMode,
    body_touched: bool,
    tick: u64,
    hash: ReplayHash,
}

/// Engine torque at effective throttle `u` and lookup speed `w` (3.6), before wear.
fn engine_torque(table: &[f32], t_max: f32, resistance: f32, u: f32, w: f32) -> f32 {
    let rpm = (w * RPM).max(0.0);
    let at = rpm / 100.0;
    let i = (at as usize).min(table.len() - 1);
    let j = (i + 1).min(table.len() - 1);
    let t_full = t_max * (table[i] + (table[j] - table[i]) * (at - i as f32).min(1.0));
    let t_f = -(0.0015 * w.max(0.0) + 0.66) * resistance;
    let t_low = if t_full < t_f { t_f } else { (176.0 * t_max / (rpm + 0.1) + t_f).clamp(t_f, t_full) };
    let mut t = if u <= 0.1 {
        t_f + (t_low - t_f) * 10.0 * u
    } else {
        let x = (u - 0.1) / 0.9;
        let s = 0.5 * (x + (std::f32::consts::FRAC_PI_2 * x).sin());
        t_low + s * (t_full - t_low)
    };
    if w < 0.0 {
        t += -0.01 * w * t_max;
    }
    t
}

/// The throttle in `[0.0001, 0.8]` at which the engine gives `load` at `w`, to 0.01 (3.5).
fn holding_throttle(table: &[f32], t_max: f32, resistance: f32, w: f32, load: f32) -> f32 {
    let (mut lo, mut hi) = (0.0001f32, 0.8f32);
    while hi - lo > 0.01 {
        let mid = 0.5 * (lo + hi);
        if engine_torque(table, t_max, resistance, mid, w) < load { lo = mid } else { hi = mid }
    }
    0.5 * (lo + hi)
}

impl Truck {
    /// Puts a truck with its origin at `position` (world), facing `heading`
    /// (a direction on the ground plane, x and z), standing still in Drive.
    pub fn new(spec: TruckSpec, tuning: Tuning, position: [f64; 3], heading: [f64; 2]) -> Truck {
        let frame_origin = position.map(f64::floor);
        let pos = Vec3::new((position[0] - frame_origin[0]) as f32, (position[1] - frame_origin[1]) as f32, (position[2] - frame_origin[2]) as f32);
        // The chassis looks along -Z: a yaw of `a` turns that to (-sin a, 0, -cos a).
        let yaw = (-heading[0] as f32).atan2(-heading[1] as f32);
        let rot = Quat::from_scaled_axis(Vec3::new(0.0, yaw, 0.0));
        let ph = spec.physics;
        let e = &spec.engine;

        // Mass and inertia, 6.7. The cabin is not a body of its own here, so
        // its mass rides on the chassis (ours; 6.6 makes it a sprung body).
        let k_cls = if matches!(spec.suspension_class, SuspensionClass::Standard | SuspensionClass::Sport) { 0.3 } else { 1.0 };
        let fuel = if e.electric { 0.0 } else { spec.tank_liters * tuning.fuel_fraction * 0.832 };
        let mass = spec.mass_kg + fuel + ph.cabin_mass;
        let t = tuning.truck_stability;
        let cog = spec.cog_height * (0.5 - k_cls * (t - 0.5));
        let a = ((t - 0.5) * k_cls * spec.cog_height).abs();
        let span = spec.axles.last().map_or(0.0, |x| x.z) - spec.axles.first().map_or(0.0, |x| x.z);
        let len = 1.5 * span;
        let inertia = Vec3::new(mass / 12.0 * (len * len + 1.0) + mass * a * a, mass / 12.0 * (len * len + 6.25), mass / 12.0 * 7.25 + mass * a * a);

        // Engine table, 3.1: one sample every 100 rev/min, scaled by the drivetrain loss.
        let last_point = e.curve.last().map_or(0.0, |p| p.0);
        let reach = (1.1 * e.rpm_limit).max(3000.0).max(last_point);
        let loss = (e.torque_nm - e.drivetrain_loss).max(0.0) / e.torque_nm;
        let torque_table: Vec<f32> = (0..=(reach / 100.0).ceil() as usize).map(|i| (e.torque_at(i as f32 * 100.0) / e.torque_nm).clamp(0.0, 1.0) * loss).collect();
        let resistance = e.resistance_torque * ph.thrust_characteristic_viscosity_factor;
        let idle = e.rpm_idle / RPM;
        let i_engine = e.flywheel_inertia * ph.inertia_scaling_const;

        // Driveline.
        let driven = spec.axles.iter().take(MAX_WHEELS / 2).filter(|x| x.powered).count() as f32 * 2.0;
        let c_trans = 0.18 * ph.transmission_viscosity_factor;
        let rolling = (0.001 * spec.tires.roll_resistance).clamp(0.001, 0.02);
        let wheel_viscous = 0.1 * ph.wheel_viscosity_factor;

        // Holding throttles of the idle governor, 3.5. The in-gear load is
        // rolling resistance plus wheel and transmission drag at idle speed in
        // first gear, seen at the crank (the terms are `[inferred]`).
        let k_neutral = holding_throttle(&torque_table, e.torque_nm, resistance, idle, 0.0);
        let first = spec.gearbox.forward[0] * spec.gearbox.final_drive;
        let drive_radius = spec.axles.iter().find(|x| x.powered).map_or(0.5, |x| x.radius);
        let wheel_w = idle / first;
        let wheels_all = spec.axles.len().min(MAX_WHEELS / 2) as f32 * 2.0;
        let load = (rolling * spec.mass_kg * G * drive_radius + (wheels_all * wheel_viscous + spec.gearbox.final_drive.powi(2) * c_trans) * wheel_w) / first;
        let k_gear = holding_throttle(&torque_table, e.torque_nm, resistance, idle, load);

        // Weather factor, 5.2 (tire state value X = 0).
        let kappa = 0.5 - 0.4 * ((spec.tires.wet_grip - 0.6) / 0.7).clamp(0.0, 1.0);
        let weather = (1.0 - 1.5 * kappa * tuning.wetness).clamp(0.1, 1.0);
        let grip = weather * spec.tires.grip_factor;

        let (rebound, high_speed) = match spec.suspension_class {
            SuspensionClass::Standard => (0.4, 0.7),
            SuspensionClass::Sport => (0.5, 0.5),
            SuspensionClass::Bus => (0.4, 0.8),
            SuspensionClass::Heavy => (1.0, 1.0),
        };
        let table_n = (spec.max_steering_angle.round() as usize).clamp(1, (STEER_TABLE - 1) / 2);
        let c = Consts {
            mass,
            com: Vec3::new(0.0, cog, 0.0),
            inv_inertia: Vec3::new(1.0 / inertia.x, 1.0 / inertia.y, 1.0 / inertia.z),
            drag: spec.air_resistance.unwrap_or(ph.air_resistance),
            t_max: e.torque_nm,
            resistance,
            idle,
            i_engine,
            i_trans: i_engine * ph.transmission_rel_flywheel_inertia,
            k_neutral,
            k_gear,
            turbo_rate: if e.turbo { (12.0 / e.volume).clamp(1.0, 5.0) } else { 0.0 },
            final_drive: spec.gearbox.final_drive,
            driven,
            c_trans,
            c_retarder: 30.0 * ph.transmission_viscosity_retarder_factor,
            stiffness: [247.0 * ph.bristle_stiffness[0], 250.0 * ph.bristle_stiffness[1]],
            damping: [80.0 * ph.bristle_damping[0], 80.0 * ph.bristle_damping[1]],
            viscous: [0.1 * ph.slip[0] * weather, 0.1 * ph.slip[1] * weather],
            mu_k: tuning.mu_kinetic.map(|m| m * grip),
            mu_s: tuning.mu_static.map(|m| m * grip),
            rolling,
            wheel_viscous,
            rebound,
            high_speed,
            sway: spec.sway_bar_stiffness * ph.sway_bar_stiffness_factor,
            lock_deg: table_n as f32,
            table_n,
        };

        // Suspension and brakes per wheel, 6.2 and 5.7.
        let w0 = (0.5 + 4.5e-9 * spec.mass_kg).min(0.68);
        let work = ((1.0 - tuning.suspension_stiffness) * k_cls * (w0 - 0.5) + 0.5).clamp(0.01, 0.99);
        let any_fixed = spec.axles.iter().any(|x| !x.steered);
        let mut wheels = [Wheel::default(); MAX_WHEELS];
        let mut n = 0;
        for axle in spec.axles.iter().take(MAX_WHEELS / 2) {
            let f0 = axle.kerb_load_kg * 4.905;
            let l_free = axle.residual_travel / (1.0 - work);
            let spring = f0 / spring_curve(work);
            let scale = axle.damping_factor.unwrap_or(if axle.steered { ph.damping_scaling_front_factor } else { ph.damping_scaling_rear_factor });
            let f_ax = if axle.steered { 0.24 } else { 0.8 } * scale;
            let damper = f_ax * (spring * f0 / (G * (l_free - axle.residual_travel))).sqrt();
            let base = match axle.brake_rotor_diameter {
                Some(d) => 7680.0 * if axle.disc_brake { 0.7 } else { 0.35 } * std::f32::consts::PI * d,
                None => 21000.0,
            };
            let balance = if axle.steered { ph.brake_balance } else { 2.0 - ph.brake_balance };
            for side in [-1.0f32, 1.0] {
                wheels[n] = Wheel {
                    mount: Vec3::new(side * axle.half_track, axle.y, axle.z),
                    radius: axle.radius,
                    l_free,
                    travel: axle.residual_travel,
                    spring,
                    damper,
                    inertia: 55.0 * std::f32::consts::PI * axle.width * axle.radius.powi(4),
                    brake: ph.brake_torque_factor * base * tuning.brake_intensity * ph.inertia_scaling_const * weather * balance,
                    powered: axle.powered,
                    steered: axle.steered,
                    parking: if any_fixed { !axle.steered } else { axle.powered },
                    right: side > 0.0,
                    x: work,
                    latch: 0.2,
                    abs_open: true,
                    ..Wheel::default()
                };
                n += 1;
            }
        }

        // Ackermann tables, 7.6: each steered wheel's angle at every whole
        // degree of the centerline angle. Right is positive here.
        let fixed: Vec<f32> = spec.axles.iter().filter(|x| !x.steered).map(|x| x.z).collect();
        let steered: Vec<f32> = spec.axles.iter().filter(|x| x.steered).map(|x| x.z).collect();
        let z_ref = if fixed.is_empty() { steered.iter().sum::<f32>() / steered.len().max(1) as f32 } else { fixed.iter().sum::<f32>() / fixed.len() as f32 };
        let base_len = z_ref - steered.iter().copied().fold(f32::MAX, f32::min);
        let mut steer_table = [[0.0f32; STEER_TABLE]; MAX_WHEELS];
        for (w, row) in wheels[..n].iter().zip(steer_table.iter_mut()) {
            if !w.steered {
                continue;
            }
            let d = z_ref - w.mount.z;
            for (k, out) in row.iter_mut().enumerate().take(2 * table_n + 1) {
                let delta = (k as f32 - table_n as f32).to_radians();
                if k == table_n {
                    continue;
                }
                let radius = base_len / delta.tan();
                *out = if radius.abs() <= w.mount.x.abs() { sign(d) * sign(delta) * (table_n as f32).to_radians() } else { (d / (radius - w.mount.x)).atan() };
            }
        }

        let half_w = spec.body_max[0].min(1.25);
        let (z0, z1, top) = (spec.body_min[2], spec.body_max[2], spec.body_max[1]);
        let mut body_points = [Vec3::ZERO; 8];
        let mut k = 0;
        for y in [0.45, top] {
            for z in [z0, z1] {
                for x in [-half_w, half_w] {
                    body_points[k] = Vec3::new(x, y, z);
                    k += 1;
                }
            }
        }
        let ambient = tuning.ambient_c;
        Truck {
            spec,
            tuning,
            c,
            torque_table,
            steer_table,
            frame_origin,
            pos,
            rot,
            linvel: Vec3::ZERO,
            angvel: Vec3::ZERO,
            wheels,
            wheel_count: n,
            body_points,
            engine_omega: idle,
            throttle_eff: 0.0,
            limiter_cut: false,
            stalled: false,
            w_c: 0.0,
            w_cf: 0.0,
            drive_torque: 0.0,
            engine_brake_level: 0.0,
            retarder_level: 0.0,
            range: Range::Drive,
            gear: 0,
            target_gear: 0,
            phase: Phase::Steady,
            wait: 0.0,
            clutch: 1.0,
            lockout: 0.0,
            ctl_throttle: 0.0,
            ctl_hold: 0.0,
            kick_armed: false,
            prev_speed: 0.0,
            accel: 0.0,
            brake_temp: ambient,
            steer: 0.0,
            steering_mode: SteeringMode::Relative,
            body_touched: false,
            tick: 0,
            hash: ReplayHash::default(),
        }
    }

    pub fn spec(&self) -> &TruckSpec {
        &self.spec
    }

    pub fn tuning(&self) -> &Tuning {
        &self.tuning
    }

    pub fn range(&self) -> Range {
        self.range
    }

    /// Chassis mass with fuel and cabin, kg.
    pub fn mass(&self) -> f32 {
        self.c.mass
    }

    /// Keyboard and gamepad (the default) or steering wheel.
    pub fn set_steering_mode(&mut self, mode: SteeringMode) {
        self.steering_mode = mode;
    }

    /// Engine brake level 0..1 (3.8; position over position count, `[inferred]`).
    pub fn set_engine_brake(&mut self, level: f32) {
        self.engine_brake_level = level.clamp(0.0, 1.0);
    }

    /// Retarder level 0..1 (3.9; level over level count, `[inferred]`). Zero without a retarder.
    pub fn set_retarder(&mut self, level: f32) {
        self.retarder_level = if self.spec.gearbox.retarder > 0 { level.clamp(0.0, 1.0) } else { 0.0 };
    }

    /// The hash of every state produced so far.
    pub fn replay_hash(&self) -> ReplayHash {
        self.hash
    }

    /// World position of the chassis origin.
    pub fn position(&self) -> [f64; 3] {
        [self.frame_origin[0] + f64::from(self.pos.x), self.frame_origin[1] + f64::from(self.pos.y), self.frame_origin[2] + f64::from(self.pos.z)]
    }

    /// Suspension compression of wheel `i`, metres from full extension: (at its design load, fully compressed).
    pub fn suspension_limits(&self, i: usize) -> (f32, f32) {
        let w = &self.wheels[i];
        (w.l_free - w.travel, w.l_free)
    }

    /// The centerline road-wheel angle at full steering, radians (7.6). It
    /// does not change with speed; the argument is kept for callers.
    pub fn steer_limit(&self, _speed: f32) -> f32 {
        (self.c.lock_deg - 0.001).to_radians()
    }

    /// Signed ratio of a gear: 0 in neutral, negative in reverse.
    fn ratio(&self, gear: i32) -> f32 {
        let g = &self.spec.gearbox;
        match gear {
            0 => 0.0,
            n if n > 0 => g.forward.get(n as usize - 1).copied().unwrap_or(0.0),
            n => g.reverse.get((-n) as usize - 1).copied().unwrap_or(0.0),
        }
    }

    /// The shift window (down, up) of forward gear `n`, rev/min (4.6).
    fn window(&self, n: i32, f: f32, grade_deg: f32) -> (f32, f32) {
        let e = &self.spec.engine;
        let n_max = self.spec.gearbox.forward.len() as i32;
        let k = if n_max > 1 { ((n - 1) as f32 / (n_max - 1) as f32).clamp(0.0, 1.0) } else { 0.0 };
        let mut down = lerp(e.rpm_range_low_gear.0, e.rpm_range_high_gear.0, k);
        let mut up = lerp(e.rpm_range_low_gear.1, e.rpm_range_high_gear.1, k);
        let (p_down, p_up) = e.rpm_range_power;
        let q = self.tuning.adaptive_shift;
        if q > 0.0 {
            let a = (1.2 * f - 0.2).max(0.0);
            let c = a.powf(q).min(1.0 / (q / 2.0).max(1.0));
            up += c * (p_up - up);
            if e.rpm_limit > 4000.0 {
                down += 0.5 * c * (p_down - down);
            }
        }
        let w_g = (0.125 * grade_deg).clamp(0.0, 1.0).powf(if q > 0.0 { q } else { 2.0 });
        down += w_g * (p_down - down);
        up += w_g * (p_up - up);
        if n < n_max {
            let want = self.ratio(n) / self.ratio(n + 1) + 0.1;
            let have = up / down.max(1.0);
            if have < want {
                let widen = (want / have).sqrt();
                up *= widen;
                down /= widen;
            }
        }
        if up >= e.rpm_limit {
            let s = 0.99 * e.rpm_limit / up;
            up *= s;
            down *= s;
        }
        if self.engine_brake_level > 0.0 {
            up = up.max(e.rpm_range_engine_brake.1);
        }
        (down, up)
    }

    /// The gear search of 4.7 over forward gears `lo..=hi`. Returns the
    /// current gear when no candidate is valid.
    fn search(&self, lo: i32, hi: i32, aim: f32, f: f32, grade: (f32, f32), speed: f32) -> i32 {
        let (sin_grade, grade_deg) = grade;
        let shaft_rpm = (self.c.final_drive * self.driven_omega() * RPM).abs();
        let a_g = -G * sin_grade - 0.04905;
        let after = (speed + (0.75 * a_g + 0.25 * self.accel) * self.spec.gearbox.shift_time).abs();
        let z = if after > 1.5 && speed.abs() > 1.5 { after / speed.abs() } else { 1.0 };
        let (mut best, mut best_d) = (self.gear, f32::MAX);
        for j in lo..=hi {
            let rpm_j = self.ratio(j) * shaft_rpm * z;
            let (down, up) = self.window(j, f, grade_deg);
            if (j == lo || rpm_j >= down) && (j == hi || rpm_j <= up) {
                let d = (rpm_j - (down + aim * (up - down))).abs();
                if d < best_d {
                    (best, best_d) = (j, d);
                }
            }
        }
        best
    }

    fn driven_omega(&self) -> f32 {
        let mut sum = 0.0;
        for w in self.wheels[..self.wheel_count].iter().filter(|w| w.powered) {
            sum += w.omega;
        }
        if self.c.driven > 0.0 { sum / self.c.driven } else { 0.0 }
    }

    fn begin_shift(&mut self, target: i32) {
        self.target_gear = target;
        self.phase = Phase::Opening;
        self.lockout = 1.5;
    }

    /// Range selection and the automatic gearbox's decisions (4.6, 4.7), once a step.
    fn controller(&mut self, input: &Controls, speed: f32, sin_grade: f32) {
        let slow = speed.abs() < 1.0;
        if input.gear_up {
            self.range = match self.range {
                Range::Reverse => Range::Neutral,
                Range::Neutral if slow || speed > 0.0 => Range::Drive,
                r => r,
            };
        }
        if input.gear_down {
            self.range = match self.range {
                Range::Drive => Range::Neutral,
                Range::Neutral if slow => Range::Reverse,
                r => r,
            };
        }
        self.accel += 0.2 * ((speed - self.prev_speed) / DT - self.accel);
        self.prev_speed = speed;
        self.lockout = (self.lockout - DT).max(0.0);

        // Controller throttle and kickdown (4.6).
        let q = self.tuning.adaptive_shift;
        let mut kick = false;
        if q > 0.0 {
            if input.throttle >= self.ctl_throttle {
                self.ctl_throttle = input.throttle;
                self.ctl_hold = 4.0 / q;
            } else {
                self.ctl_hold -= DT;
                if self.ctl_hold <= 0.0 {
                    self.ctl_throttle = input.throttle;
                }
            }
            if self.ctl_throttle < 0.7 {
                self.kick_armed = true;
            } else if self.ctl_throttle > 0.99 && self.kick_armed {
                self.kick_armed = false;
                kick = true;
            }
        } else {
            self.ctl_throttle = input.throttle;
        }
        let f = self.ctl_throttle;

        if self.phase != Phase::Steady {
            return;
        }
        let want = match self.range {
            Range::Drive => 1,
            Range::Reverse => -1,
            Range::Neutral => 0,
        };
        if self.gear != 0 && self.gear.signum() != want {
            self.begin_shift(0);
            return;
        }
        if want == 0 {
            return;
        }
        let n_max = self.spec.gearbox.forward.len() as i32;
        let grade = (sin_grade, sin_grade.clamp(-1.0, 1.0).asin().to_degrees());
        if self.gear == 0 {
            // Leaving neutral: the rule was not read (4.9); this one is ours.
            if input.throttle > self.tuning.start_throttle && !self.stalled {
                let g = if want < 0 {
                    -1
                } else if slow || speed < 0.0 {
                    self.tuning.start_gear.clamp(1, n_max)
                } else {
                    self.gear = 1;
                    let g = self.search(1, n_max, 0.3, f, grade, speed);
                    self.gear = 0;
                    g
                };
                self.begin_shift(g);
            }
            return;
        }
        let rpm = self.engine_omega * RPM;
        let e = &self.spec.engine;
        // Stopping (4.8).
        if rpm < 0.8 * e.rpm_idle {
            self.begin_shift(0);
            return;
        }
        if self.gear < 0 {
            return;
        }
        // No search while the driven wheels slip by more than 10 % of road speed (4.7).
        let radius = self.wheels[..self.wheel_count].iter().find(|w| w.powered).map_or(0.5, |w| w.radius);
        if speed.abs() > 1.0 && (self.driven_omega() * radius - speed).abs() > 0.1 * speed.abs() {
            return;
        }
        let n = self.gear;
        let (down, up) = self.window(n, f, grade.1);
        let mut target = n;
        if kick {
            target = self.search(1, n_max, 0.7, f, grade, speed);
        } else if rpm > up && n < n_max {
            // "Can still accelerate on this grade in this gear": full-throttle
            // drive force against grade, rolling loss and drag (terms `[inferred]`).
            let force = engine_torque(&self.torque_table, self.c.t_max, self.c.resistance, 1.0, self.engine_omega) * self.ratio(n) * self.c.final_drive / radius;
            if force > self.c.mass * (G * sin_grade + 0.04905) + self.c.drag * speed * speed {
                target = self.search(n, n_max, 0.3, f, grade, speed);
            }
        } else if rpm < down && n >= 2 && (self.engine_brake_level > 0.0 || self.accel < 0.0) {
            target = self.search(1, n, 0.8, f, grade, speed);
        }
        if target != n {
            self.begin_shift(target);
        }
    }

    /// Advances one step with `input` against the ground in `view`.
    pub fn tick(&mut self, input: Controls, view: &CollisionView) -> TruckState {
        wts_trace::span!("truck_tick");
        let (up, fwd, right) = (self.rot * Vec3::Y, self.rot * Vec3::NEG_Z, self.rot * Vec3::X);
        let speed = self.linvel.dot(fwd);
        self.controller(&input, speed, fwd.y);

        // ABS gates, one evaluation a step (5.7).
        let com_w = self.pos + self.rot * self.c.com;
        for w in &mut self.wheels[..self.wheel_count] {
            if !self.tuning.abs {
                w.abs_open = true;
                continue;
            }
            let at = self.pos + self.rot * w.mount - up * w.radius;
            let v = self.linvel + self.angvel.cross(at - com_w);
            let v_f = v.dot(fwd * w.angle.cos() + right * w.angle.sin());
            let rho = if v_f.abs() < 0.5 { 1.0 } else { w.omega * w.radius / v_f };
            // The inner side of a turn gets the lower threshold (`[inferred]`).
            let inner = self.steer.abs() > self.tuning.abs_turn_steer && (self.steer > 0.0) == w.right;
            if w.abs_open {
                w.abs_open = rho >= if inner { 0.4 } else { 0.8 };
            } else {
                w.abs_open = rho > 0.95;
            }
        }

        // Ground under the body points, looked up once a step: (point, normal) in the physics frame.
        let mut ground = [None; 8];
        for (g, p) in ground.iter_mut().zip(&self.body_points) {
            let at = self.pos + self.rot * *p + Vec3::Y * 1.5;
            let from = [0, 1, 2].map(|k| self.frame_origin[k] + f64::from(at.to_array()[k]));
            *g = view.cast(from, [0.0, -1.0, 0.0], 2.2).map(|h| (at - Vec3::Y * h.distance, Vec3::from(h.normal)));
        }
        self.body_touched = false;
        for _ in 0..SUBSTEPS {
            self.substep(&input, view, &ground);
        }

        // Keep the physics frame near the truck: whole metres, so nothing is lost.
        let t = self.pos;
        if t.x.abs() > REBASE_AT || t.z.abs() > REBASE_AT || t.y.abs() > REBASE_AT {
            let shift = t.floor();
            for k in 0..3 {
                self.frame_origin[k] += f64::from(shift.to_array()[k]);
            }
            self.pos = t - shift;
        }
        self.tick += 1;
        let state = self.state(&input);
        self.hash.push(&state);
        state
    }

    fn substep(&mut self, input: &Controls, view: &CollisionView, ground: &[Option<(Vec3, Vec3)>; 8]) {
        let c = self.c;
        let n = self.wheel_count;
        let (pos, rot, linvel, angvel) = (self.pos, self.rot, self.linvel, self.angvel);
        let (up, fwd, right) = (rot * Vec3::Y, rot * Vec3::NEG_Z, rot * Vec3::X);
        let com_w = pos + rot * c.com;
        let vel_at = |p: Vec3| linvel + angvel.cross(p - com_w);
        let speed = linvel.dot(fwd);
        let tilt_deg = up.y.clamp(-1.0, 1.0).acos().to_degrees();

        let mut acc = Forces { force: Vec3::ZERO, torque: Vec3::ZERO, com: com_w };

        // 1. Steering (section 7).
        let lock = c.lock_deg;
        match self.steering_mode {
            SteeringMode::Absolute => {
                self.steer = approach(self.steer, input.steer.clamp(-1.0, 1.0), self.tuning.wheel_rate * H);
            }
            SteeringMode::Relative => {
                let u = if input.steer.abs() < 0.01 { 0.0 } else { input.steer.clamp(-1.0, 1.0) };
                let v_kmh = speed.abs() * 3.6;
                let s = self.spec.physics.steering_sensitivity;
                let m = (s[0] + v_kmh / 100.0 * (s[1] - s[0])).clamp(s[2], s[3]);
                // Trucks are heavier than 4000 kg, so the light-vehicle factor is 1 (7.2).
                let r_c = m * self.tuning.steer_sensitivity;
                let r_p = r_c * u.abs();
                if self.tuning.autocenter {
                    // 7.5, with the angle taken in the wheel's own frame
                    // (`[inferred]`, section 9 row 15): the error is the
                    // steering value plus how far the front wheels point away
                    // from where they travel. Right is positive here.
                    let (mut sum, mut count) = (0.0f32, 0.0f32);
                    for w in self.wheels[..n].iter().take(2).filter(|w| w.steered) {
                        let v = vel_at(pos + rot * w.mount - up * w.radius);
                        let (v_f, v_s) = (v.dot(fwd * w.angle.cos() + right * w.angle.sin()), v.dot(right * w.angle.cos() - fwd * w.angle.sin()));
                        sum += if v_f.abs() <= 0.01 { 0.0 } else { (v_s / v_f).atan().to_degrees() };
                        count += 1.0;
                    }
                    let travel = if count > 0.0 { (sum / count / lock).clamp(-1.0, 1.0) } else { 0.0 };
                    let err = self.steer - travel;
                    let ph = &self.spec.physics;
                    let k_s = ph.steering_speed_coef * (v_kmh / 100.0) * ph.steering_angle_coef * err.abs();
                    let center = (-sign(err) * k_s).clamp(-ph.steering_ratio_coef, ph.steering_ratio_coef);
                    self.steer = (self.steer + H * (sign(u) * r_p + center * r_c)).clamp(-1.0, 1.0);
                } else if u != 0.0 {
                    self.steer = approach(self.steer, sign(u), r_p * H);
                }
            }
        }
        let at = self.steer * (lock - 0.001) + c.table_n as f32;
        let ti = (at as usize).min(2 * c.table_n - 1);
        for (w, row) in self.wheels[..n].iter_mut().zip(&self.steer_table) {
            if w.steered {
                w.angle = row[ti] + (row[ti + 1] - row[ti]) * (at - ti as f32);
            }
        }

        // 2. and 3. Ground probes and suspension (5.8, section 6).
        let mut normal = [Vec3::Y; MAX_WHEELS];
        let mut spring_f = [0.0f32; MAX_WHEELS];
        let mut damper_f = [0.0f32; MAX_WHEELS];
        let mut hit_d = [1.0f32; MAX_WHEELS];
        let mut rate = [0.0f32; MAX_WHEELS];
        for i in 0..n {
            let w = &mut self.wheels[i];
            let from = pos + rot * w.mount + up * (w.travel + RAY_HEAD);
            let from64 = [0, 1, 2].map(|k| self.frame_origin[k] + f64::from(from.to_array()[k]));
            let hit = view.cast(from64, (-up).to_array(), RAY_HEAD + w.l_free + w.radius);
            let was = w.contact;
            w.contact = false;
            if let Some(hit) = hit {
                let d = (hit.distance - RAY_HEAD - w.radius) / w.l_free;
                let x = 1.0 - d;
                w.rates[w.rate_at] = if was { (x - w.x) / H } else { 0.0 };
                w.rate_at = (w.rate_at + 1) % 5;
                w.x = x;
                w.contact = true;
                w.air = 0;
                let v_c = w.rates.iter().sum::<f32>() / 5.0;
                // Damper, 6.3.
                let mut v = v_c.abs();
                if v > 0.05 {
                    v = 0.05 + (v - 0.05) * c.high_speed;
                }
                if v_c < 0.0 {
                    v *= c.rebound;
                }
                damper_f[i] = w.damper * v.min(5.0).copysign(v_c);
                spring_f[i] = spring_curve(x) * w.spring;
                normal[i] = Vec3::from(hit.normal);
                hit_d[i] = d;
                rate[i] = v_c;
            } else {
                w.rates = [0.0; 5];
                w.x = 0.0;
                w.air = w.air.saturating_add(1);
            }
        }
        // Anti-roll bar, first axle only (6.5).
        if n >= 2 && self.wheels[0].contact && self.wheels[1].contact {
            let ratio = (5.0 * (self.wheels[0].x - self.wheels[1].x).abs() * c.sway).min(0.6);
            let (small, big) = if spring_f[0] <= spring_f[1] { (0, 1) } else { (1, 0) };
            let moved = ratio * spring_f[small].max(0.0);
            spring_f[small] -= moved;
            spring_f[big] += moved;
        }
        let susp_fade = (1.0 - (tilt_deg - 50.0) / 30.0).clamp(0.0, 1.0);
        for i in 0..n {
            let w = &mut self.wheels[i];
            let mut f = 0.0;
            if w.contact {
                f = (spring_f[i] + damper_f[i]).max(0.0);
                if hit_d[i] < 0.2 && rate[i] > 0.0 {
                    f *= (1.0 + 2.5 * (0.2 - hit_d[i])).powi(2).min(2.25);
                }
                f *= susp_fade;
                acc.add(normal[i] * f, pos + rot * w.mount);
            }
            w.load = f;
        }

        // 4a. Engine torque from last sub-step's engine speed (3.5, 3.6, 3.8).
        let e = &self.spec.engine;
        let g = self.ratio(self.gear);
        let in_gear = g != 0.0;
        let p = self.clutch;
        let rpm_e = self.engine_omega * RPM;
        let k_hold = if in_gear { c.k_gear } else { c.k_neutral };
        let u_idle = (((e.rpm_idle - rpm_e) * 0.1 + 1.0) * k_hold).clamp(0.0, (10.0 * k_hold).min(0.5));
        let mut u = if self.stalled { 0.0 } else { input.throttle.clamp(0.0, 1.0).max(u_idle) };
        let limit = if !in_gear && speed.abs() < 2.0 { e.rpm_limit_neutral } else { e.rpm_limit };
        let hysteresis = if in_gear { e.rpm_limit_hysteresis } else { e.rpm_limit_neutral_hysteresis };
        if hysteresis > 0.0 {
            if rpm_e > limit {
                self.limiter_cut = true;
            } else if rpm_e < limit - hysteresis {
                self.limiter_cut = false;
            }
            if self.limiter_cut {
                u = 0.0;
            }
        } else {
            u = u.min(((limit + 50.0 - rpm_e) * 0.01).clamp(0.0, 1.0));
        }
        if c.turbo_rate > 0.0 && u > self.throttle_eff && u > u_idle && p <= 0.0 {
            self.throttle_eff = (self.throttle_eff + 2.0 * (rpm_e / limit).max(0.2) * c.turbo_rate * H).min(u);
        } else {
            self.throttle_eff = u;
        }
        // Automatic clutch: the lookup speed never drops under idle (3.7).
        let mut t_engine = engine_torque(&self.torque_table, c.t_max, c.resistance, self.throttle_eff, self.engine_omega.max(c.idle));
        t_engine *= (1.0 - 0.4 * self.tuning.wear.clamp(0.0, 1.0)) * self.tuning.engine_torque_scale;
        if self.stalled {
            t_engine = 0.0;
        }
        let t_brake = if p <= 0.0 { ((rpm_e - e.rpm_idle) / 600.0).clamp(0.0, 1.0) * c.t_max * e.engine_brake * self.engine_brake_level } else { 0.0 };
        let t_net = t_engine - t_brake;

        // 4.4: what the driven wheels get. The guard of 4.4 (first reading,
        // section 9 row 5) drops engine braking while the gearbox side of the
        // clutch is more than 10 rad/s slower than the engine; it is applied
        // to the engine-side torque so that it also holds in reverse.
        let engage = (10.0 * (1.0 - p)).min(1.0).max(0.0).sqrt();
        let t_drive = if self.w_c < self.engine_omega - 10.0 { t_net.max(0.0) } else { t_net };
        let fd = c.final_drive;
        let (t_wheel, i_add, b_add) = if c.driven > 0.0 {
            (
                g * fd * engage * t_drive / c.driven,
                (engage * c.i_engine * g * g + c.i_trans) * fd * fd / c.driven,
                fd * fd / c.driven * (c.c_trans + c.c_retarder * self.retarder_level.powf(1.3)),
            )
        } else {
            (0.0, 0.0, 0.0)
        };
        self.drive_torque = engage * t_drive;

        // 4b and 4c. Brakes, tire coefficients, wheel spin with the bristles (section 5).
        let ph = &self.spec.physics;
        let fade = 1.0 - 0.5 * self.brake_temp / ph.max_brake_temperature;
        let pedal = input.brake.clamp(0.0, 1.0);
        let tire_fade = (1.0 - (tilt_deg - 70.0) / 15.0).clamp(0.0, 1.0);
        let [k_x, k_y] = c.stiffness;
        let [d_x, d_y] = c.damping;
        let [c_x, c_y] = c.viscous;
        let ([mkx, mky], [msx, msy]) = (c.mu_k, c.mu_s);
        let mut zy_new = [0.0f32; MAX_WHEELS];
        let mut slip_y = [0.0f32; MAX_WHEELS];
        let mut speed_x = [0.0f32; MAX_WHEELS];
        let mut touching = [false; MAX_WHEELS];
        for i in 0..n {
            let w = &mut self.wheels[i];
            let r = w.radius;
            let curve = 1.0 + (ph.braking_curve_peak_rel - 1.0) / (1.0 + w.omega.abs() * RPM / ph.brake_characteristic_rpm);
            let mut u_i = if w.abs_open { pedal } else { 0.0 };
            if w.parking && input.parking_brake {
                u_i = 1.0;
            }
            let t_b = u_i * w.brake * fade * curve;
            let (t_w, inertia, mut b) = if w.powered { (t_wheel, w.inertia + i_add, c.wheel_viscous + b_add) } else { (0.0, w.inertia, c.wheel_viscous) };
            let slow = w.omega.abs() < 0.01;
            if slow {
                b += 100.0 * t_b;
            }
            let t_c = if slow { 0.0 } else { t_b.copysign(w.omega) };
            w.latch -= H;
            if !(w.contact && w.load > 0.0) {
                // Off the ground (5.3, 5.4).
                if w.air > self.tuning.contact_hold {
                    w.z = [w.z[0] * 0.1, w.z[1] * 0.1];
                }
                let mut w_new = (w.omega + H * (t_w - t_c) / inertia) / (1.0 + H * b / inertia);
                if !w.powered && t_b == 0.0 {
                    w_new = approach(w_new, 0.0, H);
                }
                if w.latch <= 0.0 && w.omega * w_new < 0.0 {
                    w_new = 0.0;
                    w.latch = 0.2;
                }
                w.omega = w_new;
                continue;
            }
            let load = w.load;
            let (sin_a, cos_a) = w.angle.sin_cos();
            let along = fwd * cos_a + right * sin_a;
            let side = right * cos_a - fwd * sin_a;
            let at = pos + rot * w.mount - up * r;
            let v = vel_at(at);
            // The spec's longitudinal axis points backward: v_x = -(forward speed).
            let (v_x, v_y) = (-v.dot(along), v.dot(side));
            let (s_x, s_y) = (v_x + r * w.omega, v_y);
            // Sliding ratio (5.3).
            let (small_x, small_y) = (s_x.abs() <= 0.001, s_y.abs() <= 0.001);
            let q = if small_x && small_y {
                0.0
            } else if small_x {
                mky * mky * s_y.abs() / (mky + (msy - mky) * (-0.25 * s_y.abs()).exp())
            } else if small_y {
                mkx * mkx * s_x.abs() / (mkx + (msx - mkx) * (-0.25 * s_x.abs()).exp())
            } else {
                let n_k = ((mkx * mkx * s_x).powi(2) + (mky * mky * s_y).powi(2)).sqrt();
                let g_k = n_k / ((mkx * s_x).powi(2) + (mky * s_y).powi(2)).sqrt();
                let g_st = ((msx * msx * s_x).powi(2) + (msy * msy * s_y).powi(2)).sqrt() / ((msx * s_x).powi(2) + (msy * s_y).powi(2)).sqrt();
                n_k / (g_k + (g_st - g_k) * (-0.25 * (s_x * s_x + s_y * s_y).sqrt()).exp())
            };
            let (sigma_x, sigma_y) = (k_x * q / (mkx * mkx), k_y * q / (mky * mky));
            zy_new[i] = (w.z[1] + H * s_y) / (1.0 + H * sigma_y);
            slip_y[i] = s_y;
            speed_x[i] = v_x;
            touching[i] = true;

            // Backward Euler on (wheel speed, longitudinal deflection), 5.4.
            let t_rr = sign(w.omega) * (100.0 * w.omega.abs()).min(1.0) * c.rolling * self.tuning.crr_ratio * load * r;
            let cd = c_x + d_x;
            let a11 = 1.0 + H * (r * r * load * cd + b) / inertia;
            let a12 = H * r * load * (k_x - sigma_x * d_x) / inertia;
            let b1 = w.omega + H * (t_w - t_c - t_rr - r * load * v_x * cd) / inertia;
            let (a21, a22) = (-H * r, 1.0 + H * sigma_x);
            let b2 = w.z[0] + H * v_x;
            let det = a11 * a22 - a12 * a21;
            let mut w_new = (b1 * a22 - a12 * b2) / det;
            let mut zx_new = (a11 * b2 - a21 * b1) / det;
            // Zero-crossing latch.
            if w.latch <= 0.0 && w.omega * w_new < 0.0 {
                w_new = 0.0;
                w.latch = 0.2;
                zx_new = if v_x.abs() >= 1.0 && t_b > 0.0 {
                    sign(v_x) * (mkx + (msx - mkx) * (-0.25 * v_x.abs()).exp()) / k_x
                } else if fwd.y.abs() > 0.05 {
                    fwd.y / k_x
                } else {
                    0.0
                };
            }
            let f_x = -load * (k_x * zx_new + d_x * (zx_new - w.z[0]) + c_x * (r * w_new + v_x));
            // Brake hold.
            if t_c != 0.0 && w_new * -v_x < 0.0 && t_b / r > f_x.abs() + t_rr.abs() / r {
                w_new = 0.0;
            }
            w.omega = w_new;
            w.z[0] = zx_new;
            acc.add(along * (-f_x * tire_fade), at);
        }
        // Lateral coupling between the wheels of the non-steered axles, per side (5.3).
        let any_fixed = self.wheels[..n].iter().any(|w| !w.steered);
        for right_side in [false, true] {
            let in_group = |w: &Wheel, i: usize| touching[i] && w.right == right_side && (!w.steered || !any_fixed);
            let (mut sum, mut count) = (0.0f32, 0.0f32);
            for (i, w) in self.wheels[..n].iter().enumerate() {
                if in_group(w, i) {
                    sum += zy_new[i];
                    count += 1.0;
                }
            }
            if count >= 2.0 {
                let mean = sum / count;
                for (i, w) in self.wheels[..n].iter().enumerate() {
                    if in_group(w, i) {
                        zy_new[i] += 0.25 * (mean - zy_new[i]);
                    }
                }
            }
        }
        for i in 0..n {
            if !touching[i] {
                continue;
            }
            let w = &mut self.wheels[i];
            let (sin_a, cos_a) = w.angle.sin_cos();
            let side = right * cos_a - fwd * sin_a;
            let m_y = if zy_new[i].abs() > 0.002 { 1.5 } else { 1.0 };
            let f_y = -w.load * (m_y * k_y * zy_new[i] + d_y * (zy_new[i] - w.z[1]) + c_y * slip_y[i]);
            w.z[1] = zy_new[i];
            acc.add(side * (f_y * tire_fade), pos + rot * w.mount - up * w.radius);
            // Self-aligning torque about the contact normal, restoring (`[inferred]` sign).
            if speed_x[i].abs() >= 1e-4 && slip_y[i].abs() >= 1e-4 {
                let alpha = (-slip_y[i] / speed_x[i]).atan();
                acc.torque += normal[i] * (0.1 * f_y * (-18.0 * alpha * alpha).exp() * tire_fade);
            }
        }
        // Open differential guard (4.5).
        if c.driven > 0.0 {
            let sum: f32 = self.wheels[..n].iter().filter(|w| w.powered).map(|w| w.omega).sum();
            if sum.abs() > 1.0 && self.wheels[..n].iter().any(|w| w.powered && w.omega.abs() < 0.1) {
                let floor = 0.1 * sign(sum);
                let mut after = 0.0;
                for w in self.wheels[..n].iter_mut().filter(|w| w.powered) {
                    if w.omega.abs() < 0.1 {
                        w.omega = floor;
                    }
                    after += w.omega;
                }
                if after.abs() > 1e-6 {
                    for w in self.wheels[..n].iter_mut().filter(|w| w.powered) {
                        w.omega *= sum / after;
                    }
                }
            }
        }

        // 4d and 4e. Gearbox speed, then engine speed through the automatic clutch (4.1, 4.2 path B).
        let w_ds = fd * self.driven_omega();
        self.w_c = g * w_ds;
        let was_running = !self.stalled;
        if self.stalled && !(in_gear && p <= 0.9) {
            self.engine_omega = approach(self.engine_omega, 0.0, 100.0 * H);
        } else {
            let ph = &self.spec.physics;
            let mut v_c = ph.clutch_viscosity_factor + (ph.clutch_connected_viscosity_factor - ph.clutch_viscosity_factor) * (1.0 - p);
            v_c = v_c.min((1.0 + 9.0 * ((0.002 * (rpm_e - e.rpm_idle)).exp() - 1.0)).max(1.0));
            let x = (0.833333 * rpm_e / e.rpm_idle).clamp(0.2, 1.0);
            let k = x.powf(2.5 - 0.4 * self.tuning.clutch_range.clamp(0.1, 1.0)) * v_c * 0.04 * c.t_max;
            let ke = if in_gear { k * (1.0 - p) } else { 0.0 };
            self.engine_omega = (self.engine_omega + H * (t_net / c.i_engine + ke * self.w_c)) / (1.0 + H * ke);
        }
        // Stall (3.7).
        if in_gear && was_running {
            let lag = (self.w_c - self.w_cf) * RPM;
            if (lag * (1.0 - p) < -450.0 && (self.w_c * RPM).abs() < 150.0) || (1.0 - p).powi(2) * self.w_cf * RPM < -300.0 {
                self.stalled = true;
            }
            self.w_cf += 0.2 * (self.w_c - self.w_cf);
        } else {
            self.w_cf = self.w_c;
        }
        if self.stalled && !in_gear && self.engine_omega <= 0.0 && self.tuning.auto_restart {
            self.stalled = false;
            self.engine_omega = c.idle;
        }

        // Shift execution (4.8): the controller moves the clutch.
        let shift_time = self.spec.gearbox.shift_time.max(0.05);
        match self.phase {
            Phase::Opening => {
                let mut rate = 6.0 / shift_time;
                if self.target_gear == 0 {
                    rate *= 100.0;
                } else if self.gear == 0 {
                    rate *= 2.0;
                }
                self.clutch = (self.clutch + rate * H).min(1.0);
                if self.clutch >= 1.0 {
                    self.phase = Phase::Waiting;
                    self.wait = if self.target_gear == 0 { 0.0 } else { 0.5 * shift_time };
                }
            }
            Phase::Waiting => {
                self.wait -= H;
                if self.wait <= 0.0 {
                    self.gear = self.target_gear;
                    self.phase = Phase::Steady;
                }
            }
            Phase::Steady => {
                if self.gear == 0 {
                    self.clutch = 1.0;
                } else {
                    let rpm = self.engine_omega * RPM;
                    let mut rate = 3.0 / shift_time;
                    if rpm < e.rpm_idle + 150.0 {
                        rate *= ((rpm - (e.rpm_idle - 200.0)) / 350.0).clamp(0.0, 1.0);
                    }
                    self.clutch = (self.clutch - rate * H).max(0.0);
                }
            }
        }

        // Brake temperature (5.6).
        let ph = &self.spec.physics;
        let ambient = self.tuning.ambient_c;
        self.brake_temp = (self.brake_temp + H * (linvel.length() * pedal * ph.brake_friction_warming_rate - (self.brake_temp - ambient) * ph.brake_cooling_rate))
            .clamp(ambient, ph.max_brake_temperature.max(ambient));

        // 5. Drag at the centre of mass (8.1), 6. gravity.
        let v_len = linvel.length();
        if v_len > 1e-5 {
            acc.force += linvel * (-c.drag * (speed * speed - 0.1).max(0.0) / v_len);
        }
        acc.force += Vec3::new(0.0, -c.mass * G, 0.0);

        // 7. Body corners against the ground: a stiff spring, damper and friction (ours).
        let weight = c.mass * G;
        let k_body = self.tuning.body_stiffness * weight;
        let c_body = (k_body * c.mass).sqrt();
        for (bp, gr) in self.body_points.iter().zip(ground) {
            let Some((gp, gn)) = gr else { continue };
            let at = pos + rot * *bp;
            let depth = (*gp - at).dot(*gn);
            if depth <= 0.0 {
                continue;
            }
            let v = vel_at(at);
            let vn = v.dot(*gn);
            let push = (k_body * depth - c_body * vn).max(0.0);
            let slide = v - *gn * vn;
            acc.add(*gn * push - slide * (self.tuning.body_friction * push / (slide.length() + 0.1)), at);
            self.body_touched = true;
        }

        // 8. Velocity, then pose, explicitly (2.3).
        self.linvel = linvel + acc.force * (H / c.mass);
        let local = rot.inverse() * acc.torque;
        self.angvel = angvel + rot * (local * c.inv_inertia) * H;
        let com_new = com_w + self.linvel * H;
        self.rot = (Quat::from_scaled_axis(self.angvel * H) * rot).normalize();
        self.pos = com_new - self.rot * c.com;
    }

    fn state(&self, input: &Controls) -> TruckState {
        let mut s = TruckState {
            tick: self.tick,
            position: self.position(),
            orientation: self.rot.to_array(),
            velocity: self.linvel.to_array(),
            angular_velocity: self.angvel.to_array(),
            wheel_count: self.wheel_count as u32,
            gear: self.gear,
            rpm: self.engine_omega * RPM,
            speed: self.linvel.dot(self.rot * Vec3::NEG_Z),
            throttle: input.throttle,
            brake: input.brake,
            steer: input.steer,
            steer_angle: (self.steer * (self.c.lock_deg - 0.001)).to_radians(),
            clutch_torque: self.drive_torque,
            flags: u32::from(self.phase != Phase::Steady) | u32::from(input.parking_brake) << 1 | u32::from(self.body_touched) << 2,
            ..TruckState::default()
        };
        for (i, w) in self.wheels[..self.wheel_count].iter().enumerate() {
            s.wheel_speed[i] = w.omega;
            s.suspension[i] = (w.x * w.l_free).max(0.0);
            s.wheel_load[i] = w.load;
        }
        s
    }
}

/// Force and torque on the chassis, summed over a sub-step.
struct Forces {
    force: Vec3,
    torque: Vec3,
    com: Vec3,
}

impl Forces {
    /// A force acting at a world-frame point.
    fn add(&mut self, f: Vec3, at: Vec3) {
        self.force += f;
        self.torque += (at - self.com).cross(f);
    }
}

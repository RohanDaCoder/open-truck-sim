//! The truck: a `rapier3d` rigid body moved only by forces computed here.
//!
//! Fixed tick: [`TICK_HZ`] (120 Hz) with [`SUBSTEPS`] (4) vehicle substeps a
//! tick, so suspension, tires and powertrain run at 480 Hz ("Fix Your
//! Timestep", G. Fiedler). No wall clock, no threads, no hash-map order: the
//! same inputs give the same states bit for bit.
//!
//! Rapier only integrates the chassis body (and will carry the trailer joint
//! later). Suspension, tire, drag and body-contact forces are all external
//! forces added each substep, so any of these models can be replaced without
//! a caller noticing.
//!
//! Models and their public sources:
//! - Suspension: ray per wheel, linear spring and damper, bump stop, front
//!   anti-roll bar. Spring rate from a ride frequency: `k = m (2 pi f)^2`
//!   (Gillespie, *Fundamentals of Vehicle Dynamics*, ch. 5).
//! - Tire: stretched-string transient model with relaxation lengths
//!   (Pacejka, *Tire and Vehicle Dynamics*, 3rd ed., ch. 7): a deflection
//!   state per wheel, `du/dt = v_slip - |v_x| u / L`. At speed it settles to
//!   the usual slip ratio and slip angle; at rest it is a spring, so the
//!   truck holds still on a slope. Force magnitude from a Magic Formula
//!   curve `sin(C atan(x / C))` of the combined normalized slip, direction
//!   along the slip (the similarity method, same book, ch. 4).
//! - Powertrain: engine inertia with the `.sii` torque curve and an idle
//!   governor, a friction clutch solved implicitly (the torque that locks
//!   engine and gearbox in one step, limited by capacity), ratios and final
//!   drive from the `.sii`, an open differential (equal torque to every
//!   driven wheel), an automatic shifter working on shaft rpm.
//! - Brakes: friction torque per wheel that cannot reverse the wheel, with a
//!   slip-limiting modulation standing in for ABS.
//! - Steering: rate-limited, limited at speed to a lateral acceleration
//!   (`delta = atan(L a / v^2)`, the bicycle model), Ackermann angles.
//! - Drag: `air_resistance * v^2` from `physics.sii`.

use rapier3d::dynamics::{MassProperties, RigidBodyBuilder, RigidBodyHandle};
use rapier3d::math::{Rotation as Quat, Vector as Vec3};
use rapier3d::pipeline::PhysicsWorld;
use wts_input::Controls;

use crate::collision::CollisionView;
use crate::data::TruckSpec;
use crate::state::{MAX_WHEELS, ReplayHash, TruckState};

/// Simulation ticks per second.
pub const TICK_HZ: u32 = 120;
/// Vehicle substeps per tick.
pub const SUBSTEPS: u32 = 4;
const DT: f32 = 1.0 / (TICK_HZ * SUBSTEPS) as f32;
const TICK_DT: f32 = 1.0 / TICK_HZ as f32;
const G: f32 = 9.81;
/// The suspension ray starts this far above the wheel centre at full bump.
const RAY_HEAD: f32 = 0.3;
/// The physics frame is moved when the truck is this far from its origin, metres.
const REBASE_AT: f32 = 256.0;

/// Numbers the game files do not give. Every one is an assumption from
/// public vehicle-dynamics ranges, to be replaced by the drivetrain spec and
/// by fits against the real game.
#[derive(Debug, Clone, PartialEq)]
pub struct Tuning {
    /// Centre of mass above the ground, metres.
    pub com_height: f32,
    /// Box the inertia is taken from (width, height), metres; length is the model's.
    pub inertia_box: [f32; 2],
    /// Ride frequency at kerb weight, Hz: steer axle, drive axles.
    pub ride_hz: [f32; 2],
    /// Damping ratio of the suspension.
    pub damping_ratio: f32,
    /// Bump stop rate as a multiple of the spring rate.
    pub bump_stop: f32,
    /// Front anti-roll bar rate as a multiple of the front spring rate.
    pub anti_roll: f32,
    /// Peak tire friction on dry asphalt.
    pub mu: f32,
    /// Magic Formula shape factor.
    pub tire_shape: f32,
    /// Normalized slip stiffness: longitudinal per unit slip, lateral per radian.
    pub slip_stiffness: [f32; 2],
    /// Relaxation lengths, metres: longitudinal, lateral.
    pub relaxation: [f32; 2],
    /// Damping ratio of the tire spring at rest: longitudinal, lateral.
    pub tire_damping: [f32; 2],
    /// Friction lost per unit of extra load (load sensitivity).
    pub load_sensitivity: f32,
    pub rolling_resistance: f32,
    /// Spin inertia of a wheel position, kg m^2: single, dual.
    pub wheel_inertia: [f32; 2],
    /// Engine and flywheel inertia, kg m^2.
    pub engine_inertia: f32,
    /// Engine friction as fractions of peak torque: at 0 rpm, added at the rpm limit.
    pub engine_friction: [f32; 2],
    /// Idle governor gain, N m per rad/s.
    pub idle_gain: f32,
    /// Clutch capacity as a multiple of peak engine torque.
    pub clutch_capacity: f32,
    /// The clutch closes over this many rpm above idle + 50.
    pub clutch_bite_rpm: f32,
    pub driveline_efficiency: f32,
    /// Seconds without drive during a shift, and the wait before the next one.
    pub shift_time: f32,
    pub shift_dwell: f32,
    /// The automatic pulls away in the lowest gear whose overall ratio is at most this.
    pub start_ratio: f32,
    /// Axle loads the brakes are sized for, kg: steer, each drive axle
    /// (the US legal limits of 12,000 lb and 17,000 lb).
    pub brake_design_load: [f32; 2],
    /// Deceleration the brakes give at that load, in g.
    pub brake_design_g: f32,
    /// Wheel slip where the ABS stand-in starts and finishes releasing.
    pub abs_slip: [f32; 2],
    /// Road-wheel lock, degrees, and how fast it turns, degrees per second.
    pub steer_lock_deg: f32,
    pub steer_rate_deg: f32,
    /// Lateral acceleration the steering limit allows at speed, m/s^2.
    pub steer_lat_accel: f32,
    /// Body contact: stiffness as body weights per metre, and friction.
    pub body_stiffness: f32,
    pub body_friction: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            com_height: 1.05,
            inertia_box: [2.5, 2.4],
            ride_hz: [1.6, 2.2],
            damping_ratio: 0.45,
            bump_stop: 8.0,
            anti_roll: 0.6,
            mu: 0.8,
            tire_shape: 1.5,
            slip_stiffness: [12.0, 7.0],
            relaxation: [0.25, 0.6],
            tire_damping: [0.2, 0.5],
            load_sensitivity: 0.1,
            rolling_resistance: 0.007,
            wheel_inertia: [12.0, 24.0],
            engine_inertia: 3.5,
            engine_friction: [0.03, 0.07],
            idle_gain: 30.0,
            clutch_capacity: 1.5,
            clutch_bite_rpm: 350.0,
            driveline_efficiency: 0.94,
            shift_time: 0.6,
            shift_dwell: 0.6,
            start_ratio: 28.0,
            brake_design_load: [5443.0, 7711.0],
            brake_design_g: 0.6,
            abs_slip: [0.10, 0.18],
            steer_lock_deg: 40.0,
            steer_rate_deg: 35.0,
            steer_lat_accel: 3.5,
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

#[derive(Debug, Clone, Copy, Default)]
struct Wheel {
    // Fixed.
    /// Ray start in the chassis frame.
    mount: Vec3,
    radius: f32,
    /// Compression at kerb weight and at the bump stop, metres from full droop.
    static_x: f32,
    max_x: f32,
    spring: f32,
    damper: f32,
    anti_roll: f32,
    inertia: f32,
    /// Load at kerb weight, newtons.
    static_load: f32,
    brake_torque: f32,
    powered: bool,
    steered: bool,
    /// Tire spring damping at rest, N s/m: longitudinal, lateral.
    tire_damp: [f32; 2],
    // State.
    omega: f32,
    /// Tire deflection, metres: longitudinal, lateral.
    u: [f32; 2],
    compression: f32,
    load: f32,
}

/// One truck in the simulation.
pub struct Truck {
    spec: TruckSpec,
    tuning: Tuning,
    world: PhysicsWorld,
    body: RigidBodyHandle,
    /// World position of the physics frame's origin.
    frame_origin: [f64; 3],
    wheels: [Wheel; MAX_WHEELS],
    wheel_count: usize,
    wheelbase: f32,
    /// Chassis-frame points that may touch the ground.
    body_points: [Vec3; 8],
    engine_omega: f32,
    range: Range,
    gear: i32,
    next_gear: i32,
    shift_timer: f32,
    dwell_timer: f32,
    steer_angle: f32,
    clutch_torque: f32,
    body_touched: bool,
    tick: u64,
    hash: ReplayHash,
}

fn approach(v: f32, target: f32, step: f32) -> f32 {
    if (target - v).abs() <= step { target } else { v + step.copysign(target - v) }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Truck {
    /// Puts a truck with its origin at `position` (world), facing `heading`
    /// (a direction on the ground plane, x and z), standing still in Drive.
    pub fn new(spec: TruckSpec, tuning: Tuning, position: [f64; 3], heading: [f64; 2]) -> Truck {
        let frame_origin = position.map(f64::floor);
        let local = Vec3::new((position[0] - frame_origin[0]) as f32, (position[1] - frame_origin[1]) as f32, (position[2] - frame_origin[2]) as f32);
        // The chassis looks along -Z: a yaw of `a` turns that to (-sin a, 0, -cos a).
        let yaw = (-heading[0] as f32).atan2(-heading[1] as f32);
        let length = spec.body_max[2] - spec.body_min[2];
        let [w, h] = tuning.inertia_box;
        let m = spec.mass_kg;
        let inertia = Vec3::new(m / 12.0 * (h * h + length * length), m / 12.0 * (w * w + length * length), m / 12.0 * (w * w + h * h));
        let com = Vec3::new(0.0, tuning.com_height, spec.com_z());
        let mut world = PhysicsWorld::new();
        world.gravity = Vec3::new(0.0, -G, 0.0);
        world.integration_parameters.dt = DT;
        let body = world.bodies.insert(
            RigidBodyBuilder::dynamic()
                .translation(local)
                .rotation(Vec3::new(0.0, yaw, 0.0))
                .additional_mass_properties(MassProperties::new(com, m, inertia))
                .linear_damping(0.0)
                .angular_damping(0.0)
                .can_sleep(false),
        );

        let mut wheels = [Wheel::default(); MAX_WHEELS];
        let mut n = 0;
        for axle in spec.axles.iter().take(MAX_WHEELS / 2) {
            let ride = tuning.ride_hz[usize::from(!axle.steered)];
            let wheel_mass = axle.kerb_load_kg * 0.5;
            let spring = wheel_mass * (2.0 * std::f32::consts::PI * ride).powi(2);
            let static_x = wheel_mass * G / spring;
            let static_load = wheel_mass * G;
            let design = tuning.brake_design_load[usize::from(!axle.steered)];
            let balance = if axle.steered { spec.physics.brake_balance } else { 1.0 };
            let tire_damp = [0, 1].map(|k| tuning.tire_damping[k] * 2.0 * (static_load * tuning.slip_stiffness[k] / tuning.relaxation[k] * wheel_mass).sqrt());
            for side in [-1.0f32, 1.0] {
                wheels[n] = Wheel {
                    mount: Vec3::new(side * axle.half_track, axle.y + axle.residual_travel + RAY_HEAD, axle.z),
                    radius: axle.radius,
                    static_x,
                    max_x: static_x + axle.residual_travel,
                    spring,
                    damper: 2.0 * tuning.damping_ratio * (spring * wheel_mass).sqrt(),
                    anti_roll: if axle.steered { tuning.anti_roll * spring } else { 0.0 },
                    inertia: tuning.wheel_inertia[usize::from(axle.dual)],
                    static_load,
                    brake_torque: spec.physics.brake_torque_factor * balance * tuning.brake_design_g * G * design * 0.5 * axle.radius,
                    powered: axle.powered,
                    steered: axle.steered,
                    tire_damp,
                    ..Wheel::default()
                };
                n += 1;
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
        let idle = spec.engine.rpm_idle * std::f32::consts::PI / 30.0;
        Truck {
            wheelbase: spec.wheelbase(),
            spec,
            tuning,
            world,
            body,
            frame_origin,
            wheels,
            wheel_count: n,
            body_points,
            engine_omega: idle,
            range: Range::Drive,
            gear: 0,
            next_gear: 0,
            shift_timer: 0.0,
            dwell_timer: 0.0,
            steer_angle: 0.0,
            clutch_torque: 0.0,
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

    /// The hash of every state produced so far.
    pub fn replay_hash(&self) -> ReplayHash {
        self.hash
    }

    /// World position of the chassis origin.
    pub fn position(&self) -> [f64; 3] {
        let t = self.world.bodies[self.body].translation();
        [self.frame_origin[0] + f64::from(t.x), self.frame_origin[1] + f64::from(t.y), self.frame_origin[2] + f64::from(t.z)]
    }

    /// Suspension compression limits of wheel `i`: (at kerb weight, at the bump stop).
    pub fn suspension_limits(&self, i: usize) -> (f32, f32) {
        (self.wheels[i].static_x, self.wheels[i].max_x)
    }

    /// The largest road-wheel angle the steering allows at `speed`, radians.
    pub fn steer_limit(&self, speed: f32) -> f32 {
        let lock = self.tuning.steer_lock_deg.to_radians();
        if speed.abs() < 1.0 { lock } else { lock.min((self.wheelbase * self.tuning.steer_lat_accel / (speed * speed)).atan()) }
    }

    fn overall_ratio(&self, gear: i32) -> f32 {
        let g = &self.spec.gearbox;
        let r = match gear {
            0 => 0.0,
            n if n > 0 => g.forward.get(n as usize - 1).copied().unwrap_or(0.0),
            _ => g.reverse.first().copied().unwrap_or(0.0),
        };
        r * g.final_drive
    }

    fn start_gear(&self) -> i32 {
        let n = self.spec.gearbox.forward.len() as i32;
        (1..=n).find(|&g| self.overall_ratio(g) <= self.tuning.start_ratio).unwrap_or(n)
    }

    fn driven_omega(&self) -> f32 {
        let (mut sum, mut n) = (0.0, 0.0);
        for w in self.wheels[..self.wheel_count].iter().filter(|w| w.powered) {
            sum += w.omega;
            n += 1.0;
        }
        if n > 0.0 { sum / n } else { 0.0 }
    }

    /// Range selection and the automatic shifter, once a tick.
    fn shift_logic(&mut self, input: &Controls, speed: f32) {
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
        match self.range {
            Range::Neutral => {
                self.gear = 0;
                self.shift_timer = 0.0;
                return;
            }
            Range::Reverse => {
                self.gear = -1;
                self.shift_timer = 0.0;
                return;
            }
            Range::Drive => {}
        }
        let start = self.start_gear();
        if self.gear <= 0 {
            self.gear = start;
        }
        if self.shift_timer > 0.0 {
            self.shift_timer -= TICK_DT;
            if self.shift_timer <= 0.0 {
                self.gear = self.next_gear;
                self.dwell_timer = self.tuning.shift_dwell;
            }
            return;
        }
        if self.dwell_timer > 0.0 {
            self.dwell_timer -= TICK_DT;
            return;
        }
        if slow && input.throttle < 0.05 {
            self.gear = start;
            return;
        }
        let e = &self.spec.engine;
        let top = self.spec.gearbox.forward.len() as i32;
        let shaft = self.driven_omega().abs() * 30.0 / std::f32::consts::PI;
        let rpm_in = |g: i32| shaft * self.overall_ratio(g);
        let up_rpm = lerp(e.rpm_range_high_gear.1, e.rpm_range_power.1 * 0.9, input.throttle);
        let down_rpm = lerp(e.rpm_idle * 1.45, e.peak_torque_rpm(), input.throttle);
        let now = rpm_in(self.gear);
        let mut target = self.gear;
        if now > up_rpm && self.gear < top {
            // The highest gear, at most three up, that keeps the engine on its torque.
            let floor = e.peak_torque_rpm().max(down_rpm + 100.0);
            for g in self.gear + 1..=(self.gear + 3).min(top) {
                if rpm_in(g) >= floor || (g == self.gear + 1 && now > e.rpm_limit * 0.97) {
                    target = g;
                }
            }
        } else if now < down_rpm && self.gear > start {
            // Never below the pull-away gear: the clutch slips there instead.
            target = self.gear - 1;
            while target > start && self.gear - target < 3 && rpm_in(target - 1) < up_rpm - 250.0 {
                target -= 1;
            }
        }
        if target != self.gear {
            self.next_gear = target;
            self.shift_timer = self.tuning.shift_time;
        }
    }

    /// Advances one tick with `input` against the ground in `view`.
    pub fn tick(&mut self, input: Controls, view: &CollisionView) -> TruckState {
        wts_trace::span!("truck_tick");
        let (rot, speed) = {
            let b = &self.world.bodies[self.body];
            let rot = *b.rotation();
            (rot, b.linvel().dot(rot * Vec3::NEG_Z))
        };
        self.shift_logic(&input, speed);
        let target = input.steer.clamp(-1.0, 1.0) * self.steer_limit(speed);
        self.steer_angle = approach(self.steer_angle, target, self.tuning.steer_rate_deg.to_radians() * TICK_DT);

        // Ground under the body points, looked up once a tick: (point, normal) in the physics frame.
        let mut ground = [None; 8];
        let pos = self.world.bodies[self.body].translation();
        for (g, p) in ground.iter_mut().zip(&self.body_points) {
            let at = pos + rot * *p + Vec3::Y * 1.5;
            let from = [0, 1, 2].map(|k| self.frame_origin[k] + f64::from(at.to_array()[k]));
            *g = view.cast(from, [0.0, -1.0, 0.0], 2.2).map(|h| (at - Vec3::Y * h.distance, Vec3::from(h.normal)));
        }
        self.body_touched = false;
        for _ in 0..SUBSTEPS {
            self.substep(&input, view, &ground);
        }

        // Keep the physics frame near the truck: whole metres, so nothing is lost.
        let t = self.world.bodies[self.body].translation();
        if t.x.abs() > REBASE_AT || t.z.abs() > REBASE_AT || t.y.abs() > REBASE_AT {
            let shift = t.floor();
            for k in 0..3 {
                self.frame_origin[k] += f64::from(shift.to_array()[k]);
            }
            self.world.bodies[self.body].set_translation(t - shift, true);
        }
        self.tick += 1;
        let state = self.state(&input);
        self.hash.push(&state);
        state
    }

    fn substep(&mut self, input: &Controls, view: &CollisionView, ground: &[Option<(Vec3, Vec3)>; 8]) {
        let tn = &self.tuning;
        let n = self.wheel_count;
        let (pos, rot, linvel, com): (Vec3, Quat, Vec3, Vec3) = {
            let b = &self.world.bodies[self.body];
            (b.translation(), *b.rotation(), b.linvel(), b.center_of_mass())
        };
        let (up, fwd, right) = (rot * Vec3::Y, rot * Vec3::NEG_Z, rot * Vec3::X);
        let speed = linvel.dot(fwd);

        // Forces to apply: (force, point) in the physics frame.
        let mut forces = [(Vec3::ZERO, Vec3::ZERO); MAX_WHEELS + 9];
        let mut nf = 0;

        // Aerodynamic drag at the centre of mass.
        forces[nf] = (-linvel * linvel.length() * self.spec.physics.air_resistance, com);
        nf += 1;

        // Suspension rays.
        let mut contact = [None; MAX_WHEELS];
        let mut susp = [0.0f32; MAX_WHEELS];
        for i in 0..n {
            let w = &mut self.wheels[i];
            let from = pos + rot * w.mount;
            let from64 = [0, 1, 2].map(|k| self.frame_origin[k] + f64::from(from.to_array()[k]));
            let reach = RAY_HEAD + w.max_x + w.radius;
            w.compression = 0.0;
            let Some(hit) = view.cast(from64, (-up).to_array(), reach) else { continue };
            let x = w.max_x - (hit.distance - w.radius - RAY_HEAD);
            let point = from - up * hit.distance;
            let v = self.world.bodies[self.body].velocity_at_point(point);
            let bump = (x - w.max_x).max(0.0) * w.spring * tn.bump_stop;
            w.compression = x.max(0.0);
            susp[i] = w.spring * x + w.damper * -v.dot(up) + bump;
            contact[i] = Some((point, Vec3::from(hit.normal), v));
        }
        // Anti-roll bar: moves load to the side that is compressed more.
        for a in 0..n / 2 {
            let (l, r) = (2 * a, 2 * a + 1);
            if self.wheels[l].anti_roll > 0.0 && contact[l].is_some() && contact[r].is_some() {
                let d = self.wheels[l].anti_roll * (self.wheels[l].compression - self.wheels[r].compression);
                susp[l] += d;
                susp[r] -= d;
            }
        }

        // Tires.
        let mut tire_torque = [0.0f32; MAX_WHEELS];
        let mut slip_ratio = [0.0f32; MAX_WHEELS];
        let radius_of_turn = if self.steer_angle.abs() > 1e-4 { self.wheelbase / self.steer_angle.tan() } else { 0.0 };
        for i in 0..n {
            let w = &mut self.wheels[i];
            let load = susp[i].max(0.0);
            w.load = 0.0;
            let Some((point, normal, v)) = contact[i] else {
                w.u = [0.0; 2];
                continue;
            };
            if load <= 0.0 {
                w.u = [0.0; 2];
                continue;
            }
            w.load = load;
            // Ackermann: each steered wheel points at the turn centre.
            let angle = if w.steered && radius_of_turn != 0.0 { (self.wheelbase / (radius_of_turn - w.mount.x)).atan() } else { 0.0 };
            let heading = fwd * angle.cos() + right * angle.sin();
            let along = (heading - normal * heading.dot(normal)).normalize_or_zero();
            let side = along.cross(normal);
            let (vx, vy) = (v.dot(along), v.dot(side));
            let slip_v = [w.omega * w.radius - vx, -vy];
            for k in 0..2 {
                w.u[k] += DT * (slip_v[k] - vx.abs() / tn.relaxation[k] * w.u[k]);
            }
            let mu = tn.mu * (1.0 - tn.load_sensitivity * (load / w.static_load.max(1.0) - 1.0)).clamp(0.6, 1.15);
            let sigma = [0, 1].map(|k| tn.slip_stiffness[k] * w.u[k] / tn.relaxation[k]);
            let mut rho = (sigma[0] * sigma[0] + sigma[1] * sigma[1]).sqrt();
            // Past this the curve is flat: keep the deflection from winding up.
            let rho_max = 8.0 * mu;
            if rho > rho_max {
                w.u = w.u.map(|u| u * rho_max / rho);
                rho = rho_max;
            }
            let c = tn.tire_shape;
            let magnitude = mu * load * (c * (rho / (c * mu)).atan()).sin();
            let mut f = if rho > 1e-6 { [magnitude * sigma[0] / rho, magnitude * sigma[1] / rho] } else { [0.0; 2] };
            // Damping of the tire spring, fading out as the wheel rolls.
            let fade = 1.0 / (1.0 + vx.abs());
            let scale = load / w.static_load.max(1.0);
            for k in 0..2 {
                f[k] += w.tire_damp[k] * scale.min(1.5) * fade * slip_v[k];
            }
            let total = (f[0] * f[0] + f[1] * f[1]).sqrt();
            if total > mu * load {
                f = f.map(|x| x * mu * load / total);
            }
            tire_torque[i] = -f[0] * w.radius;
            slip_ratio[i] = if vx.abs() > 2.0 { (vx - w.omega * w.radius) / vx.abs() * vx.signum() } else { 0.0 };
            forces[nf] = (normal * load + along * f[0] + side * f[1], point);
            nf += 1;
        }

        // Engine, clutch, gearbox, differential.
        let e = &self.spec.engine;
        let shifting = self.shift_timer > 0.0;
        let ratio = self.overall_ratio(self.gear);
        let rpm = self.engine_omega * 30.0 / std::f32::consts::PI;
        let available = e.torque_at(rpm);
        let friction = e.torque_nm * (tn.engine_friction[0] + tn.engine_friction[1] * rpm / e.rpm_limit);
        let idle = e.rpm_idle * std::f32::consts::PI / 30.0;
        let governor = (friction + tn.idle_gain * (idle - self.engine_omega)).clamp(0.0, available.max(0.0));
        let open = ratio == 0.0 || shifting;
        let limit = if open { e.rpm_limit_neutral } else { e.rpm_limit };
        let limiter = ((limit + 50.0 - rpm) / 50.0).clamp(0.0, 1.0);
        let throttle = if shifting { 0.0 } else { input.throttle };
        let engine_torque = (throttle * available * limiter).max(governor) - friction;
        let engage = if open { 0.0 } else { ((rpm - e.rpm_idle - 50.0) / tn.clutch_bite_rpm).clamp(0.0, 1.0) };
        let capacity = tn.clutch_capacity * e.torque_nm * engage;
        let (mut driven, mut mean_omega, mut mean_torque, mut mean_inertia) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (w, t) in self.wheels[..n].iter().zip(&tire_torque) {
            if w.powered {
                driven += 1.0;
                mean_omega += w.omega;
                mean_torque += t;
                mean_inertia += w.inertia;
            }
        }
        let mut clutch = 0.0;
        if capacity > 0.0 && driven > 0.0 {
            (mean_omega, mean_torque, mean_inertia) = (mean_omega / driven, mean_torque / driven, mean_inertia / driven);
            // The torque that makes engine and gearbox input turn alike after this step.
            let a = 1.0 / tn.engine_inertia;
            let b = ratio * ratio * tn.driveline_efficiency / (driven * mean_inertia);
            let lock = ((self.engine_omega - ratio * mean_omega) / DT + engine_torque * a - ratio * mean_torque / mean_inertia) / (a + b);
            clutch = lock.clamp(-capacity, capacity);
        }
        self.clutch_torque = clutch;
        self.engine_omega = (self.engine_omega + DT * (engine_torque - clutch) / tn.engine_inertia).max(0.0);
        let drive = if driven > 0.0 { clutch * ratio * tn.driveline_efficiency / driven } else { 0.0 };

        // Wheel spin, then brakes and rolling resistance as friction that cannot reverse a wheel.
        for i in 0..n {
            let w = &mut self.wheels[i];
            w.omega += DT * (tire_torque[i] + if w.powered { drive } else { 0.0 }) / w.inertia;
            let abs = if speed.abs() > 2.0 { (1.0 - (slip_ratio[i] - tn.abs_slip[0]) / (tn.abs_slip[1] - tn.abs_slip[0])).clamp(0.0, 1.0) } else { 1.0 };
            let parking = if input.parking_brake && !w.steered { w.brake_torque } else { 0.0 };
            let resist = (input.brake * w.brake_torque * abs).max(parking) + tn.rolling_resistance * w.load * w.radius;
            let step = resist * DT / w.inertia;
            w.omega = if w.omega.abs() <= step { 0.0 } else { w.omega - step.copysign(w.omega) };
        }

        // Body points against the ground: a stiff spring, damper and friction.
        let weight = self.spec.mass_kg * G;
        let k_body = tn.body_stiffness * weight;
        let c_body = (k_body * self.spec.mass_kg).sqrt();
        for (p, g) in self.body_points.iter().zip(ground) {
            let Some((gp, gn)) = g else { continue };
            let at = pos + rot * *p;
            let depth = (*gp - at).dot(*gn);
            if depth <= 0.0 {
                continue;
            }
            let v = self.world.bodies[self.body].velocity_at_point(at);
            let vn = v.dot(*gn);
            let push = (k_body * depth - c_body * vn).max(0.0);
            let slide = v - *gn * vn;
            forces[nf] = (*gn * push - slide * (tn.body_friction * push / (slide.length() + 0.1)), at);
            nf += 1;
            self.body_touched = true;
        }

        let body = &mut self.world.bodies[self.body];
        body.reset_forces(true);
        body.reset_torques(true);
        for (f, p) in &forces[..nf] {
            body.add_force_at_point(*f, *p, true);
        }
        self.world.step();
    }

    fn state(&self, input: &Controls) -> TruckState {
        let b = &self.world.bodies[self.body];
        let rot = *b.rotation();
        let mut s = TruckState {
            tick: self.tick,
            position: self.position(),
            orientation: rot.to_array(),
            velocity: b.linvel().to_array(),
            angular_velocity: b.angvel().to_array(),
            wheel_count: self.wheel_count as u32,
            gear: self.gear,
            rpm: self.engine_omega * 30.0 / std::f32::consts::PI,
            speed: b.linvel().dot(rot * Vec3::NEG_Z),
            throttle: input.throttle,
            brake: input.brake,
            steer: input.steer,
            steer_angle: self.steer_angle,
            clutch_torque: self.clutch_torque,
            flags: u32::from(self.shift_timer > 0.0) | u32::from(input.parking_brake) << 1 | u32::from(self.body_touched) << 2,
            ..TruckState::default()
        };
        for (i, w) in self.wheels[..self.wheel_count].iter().enumerate() {
            s.wheel_speed[i] = w.omega;
            s.suspension[i] = w.compression;
            s.wheel_load[i] = w.load;
        }
        s
    }
}

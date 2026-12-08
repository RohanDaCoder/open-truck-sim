//! The semi-trailer and its fifth-wheel coupling (spec 6.7, 8.3, 8.4).
//!
//! The trailer is one rigid body in the truck's physics frame. Its wheels run
//! the same suspension and tire code as the truck's rear axles ([`crate::wheels`];
//! spec section 9 row 14), with the trailer damping factor, no drive, brake
//! balance 1 and no brake fade (5.7). It adds no drag (8.1).
//!
//! The coupling is a ball joint at the fifth wheel: the three translations are
//! locked, pitch and roll (and yaw, when the chassis sets one) have symmetric
//! hard stops. It is solved on velocities with sequential impulses after both
//! bodies have their new velocities and before their poses move. The spec
//! (2.4, `[inferred]`) says an own solver "can use" one constraint pass per
//! 60 Hz step; this one runs every sub-step, which keeps the pivot error
//! under a millimetre with the stiff explicit suspension on both sides (ours).

use rapier3d::math::{Rotation as Quat, Vector as Vec3};

use crate::collision::CollisionView;
use crate::data::{PhysicsSii, SuspensionClass, TrailerSpec};
use crate::state::{MAX_WHEELS, TrailerState};
use crate::wheels::{self, Forces, G, H, Pose, Wheel, WheelConsts, WheelInput, spring_curve};

/// Share of the pivot's position error taken out per sub-step (ours).
const PIVOT_PULL: f32 = 0.2;
/// Share of a limit overshoot taken out per sub-step (ours).
const LIMIT_PULL: f32 = 0.2;
/// Passes over the joint per sub-step (ours).
const PASSES: usize = 4;

/// One side of the joint: a body's velocities and mass properties.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Body {
    pub rot: Quat,
    pub linvel: Vec3,
    pub angvel: Vec3,
    /// Centre of mass, physics frame.
    pub com_w: Vec3,
    pub inv_mass: f32,
    /// Added to the inverse mass along the body's up axis: for a truck that moves its cabin
    /// along and across but does not carry it (`Truck::substep`, step 8). 0 for a plain body.
    pub inv_mass_up: f32,
    /// Inverse inertia about the body's own axes.
    pub inv_inertia: Vec3,
}

impl Body {
    /// Inverse mass applied to a physics-frame impulse.
    fn inv_m(&self, p: Vec3) -> Vec3 {
        let up = self.rot * Vec3::Y;
        p * self.inv_mass + up * (p.dot(up) * self.inv_mass_up)
    }

    /// Inverse inertia applied to a physics-frame vector.
    fn inv_i(&self, v: Vec3) -> Vec3 {
        self.rot * ((self.rot.inverse() * v) * self.inv_inertia)
    }
}

/// Limits of the joint, radians. A negative yaw limit means free.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
}

/// Yaw, pitch and roll of body `b` (the trailer) against body `a` (the
/// truck), with the axis each angle grows about: yaw about the truck's up
/// axis (positive: the trailer's nose to the left), pitch nose-up, roll about
/// the trailer's forward axis.
fn angles(a: Quat, b: Quat) -> [(f32, Vec3); 3] {
    let (u_a, f_a, r_a) = (a * Vec3::Y, a * Vec3::NEG_Z, a * Vec3::X);
    let (u_b, f_b, r_b) = (b * Vec3::Y, b * Vec3::NEG_Z, b * Vec3::X);
    let yaw = (-f_b.dot(r_a)).atan2(f_b.dot(f_a));
    let pitch = f_b.dot(u_a).clamp(-1.0, 1.0).asin();
    let roll = (-r_b.dot(u_a)).atan2(u_b.dot(u_a));
    [
        (yaw, u_a),
        (pitch, f_b.cross(u_a).normalize_or_zero()),
        (roll, f_b),
    ]
}

/// Yaw, pitch, roll of the trailer against the truck, radians.
pub(crate) fn articulation(a: Quat, b: Quat) -> [f32; 3] {
    angles(a, b).map(|v| v.0)
}

/// Solves the ball joint and its limits on the two bodies' velocities.
/// `ra`, `rb` run from each centre of mass to its pivot point (physics frame).
pub(crate) fn couple(a: &mut Body, b: &mut Body, ra: Vec3, rb: Vec3, limits: &Limits) {
    let gap = (b.com_w + rb) - (a.com_w + ra);
    let bias = gap * (PIVOT_PULL / H);
    // The pivot's effective inverse mass, column by column.
    let k = |e: Vec3| {
        a.inv_m(e) + b.inv_m(e) + a.inv_i(ra.cross(e)).cross(ra) + b.inv_i(rb.cross(e)).cross(rb)
    };
    let (c0, c1, c2) = (k(Vec3::X), k(Vec3::Y), k(Vec3::Z));
    let det = c0.dot(c1.cross(c2));
    let turns = angles(a.rot, b.rot);
    let stops = [limits.yaw, limits.pitch, limits.roll];
    let mut held = [0.0f32; 3];
    for _ in 0..PASSES {
        // Translations.
        let dv = (b.linvel + b.angvel.cross(rb)) - (a.linvel + a.angvel.cross(ra));
        let rhs = -(dv + bias);
        let p = Vec3::new(
            rhs.dot(c1.cross(c2)),
            c0.dot(rhs.cross(c2)),
            c0.dot(c1.cross(rhs)),
        ) / det;
        a.linvel -= a.inv_m(p);
        a.angvel -= a.inv_i(ra.cross(p));
        b.linvel += b.inv_m(p);
        b.angvel += b.inv_i(rb.cross(p));
        // Hard stops.
        for (i, &(angle, axis)) in turns.iter().enumerate() {
            let stop = stops[i];
            if stop < 0.0 || axis == Vec3::ZERO {
                continue;
            }
            // Work on the side the angle is on: `s` flips the axis.
            let s = if angle >= 0.0 { 1.0 } else { -1.0 };
            let n = axis * s;
            let over = angle * s - stop;
            // Inside the stop the angle may close the rest of the way this
            // sub-step; past it, it is pulled back.
            let most = if over <= 0.0 {
                -over / H
            } else {
                -LIMIT_PULL * over / H
            };
            let rate = (b.angvel - a.angvel).dot(n);
            let w = n.dot(a.inv_i(n) + b.inv_i(n));
            let was = held[i];
            held[i] = (was + (most - rate) / w).min(0.0);
            let l = held[i] - was;
            a.angvel -= a.inv_i(n) * l;
            b.angvel += b.inv_i(n) * l;
        }
    }
}

/// The hard lock of spec 3.3: after the sub-steps both bodies have moved, and the pivot's
/// position error of the step is taken out once, by direct projection, split by the bodies'
/// effective inverse masses (`Body::inv_m`, `inv_i`; a few passes since the lever arms turn).
/// `la`, `lb`: each body's pivot point from its centre of mass, body frame. Moves `com_w` and `rot`.
pub(crate) fn project(a: &mut Body, b: &mut Body, la: Vec3, lb: Vec3) {
    for _ in 0..PASSES {
        let (ra, rb) = (a.rot * la, b.rot * lb);
        let gap = (b.com_w + rb) - (a.com_w + ra);
        if gap.length_squared() < 1e-12 {
            return;
        }
        let k = |e: Vec3| {
            a.inv_m(e)
                + b.inv_m(e)
                + a.inv_i(ra.cross(e)).cross(ra)
                + b.inv_i(rb.cross(e)).cross(rb)
        };
        let (c0, c1, c2) = (k(Vec3::X), k(Vec3::Y), k(Vec3::Z));
        let det = c0.dot(c1.cross(c2));
        let rhs = -gap;
        let p = Vec3::new(
            rhs.dot(c1.cross(c2)),
            c0.dot(rhs.cross(c2)),
            c0.dot(c1.cross(rhs)),
        ) / det;
        a.com_w -= a.inv_m(p);
        a.rot = (Quat::from_scaled_axis(-a.inv_i(ra.cross(p))) * a.rot).normalize();
        b.com_w += b.inv_m(p);
        b.rot = (Quat::from_scaled_axis(b.inv_i(rb.cross(p))) * b.rot).normalize();
    }
}

/// A coupled semi-trailer.
pub(crate) struct Trailer {
    pub spec: TrailerSpec,
    pub mass: f32,
    /// Centre of mass, trailer model frame (8.4).
    pub com: Vec3,
    inv_inertia: Vec3,
    wheel: WheelConsts,
    /// Trailer origin in the truck's physics frame.
    pub pos: Vec3,
    pub rot: Quat,
    pub linvel: Vec3,
    pub angvel: Vec3,
    wheels: [Wheel; MAX_WHEELS],
    wheel_count: usize,
    /// Lift axles (spec paint-and-lift-axle 6): the fraction raised, 0 down to 1, of each axle; the state the player asked for;
    /// and each wheel's mount height, spring and damper as built.
    lift: [f32; MAX_WHEELS / 2],
    lift_goal: [bool; MAX_WHEELS / 2],
    lift_base: [[f32; 3]; MAX_WHEELS],
    body_points: [Vec3; 8],
    ground: [Option<(Vec3, Vec3)>; 8],
    /// Coupling point, trailer model frame.
    pub kingpin: Vec3,
    pub limits: Limits,
    /// Static load on the fifth wheel, kg (6.7).
    pub pin_load_kg: f32,
    body: (f32, f32),
    pub body_touched: bool,
}

/// What the truck's setup gives the trailer.
pub(crate) struct Setup<'a> {
    pub physics: &'a PhysicsSii,
    /// The truck's wheel constants: the trailer's tires use the same road and tire values.
    pub wheel: WheelConsts,
    /// `g_trailer_stability`, `g_suspension_stiffness`, `g_brake_intensity`.
    pub stability: f32,
    pub stiffness: f32,
    pub brake_intensity: f32,
    /// Weather factor on the brakes (5.2).
    pub weather: f32,
    /// Body corner stiffness and friction (ours).
    pub body: (f32, f32),
}

impl Trailer {
    /// A trailer carrying `cargo_kg`, level, with its coupling point at
    /// `pivot` (physics frame), turned like `rot`, moving at `linvel`.
    pub fn new(
        spec: TrailerSpec,
        cargo_kg: f32,
        setup: &Setup<'_>,
        pivot: Vec3,
        rot: Quat,
        linvel: Vec3,
    ) -> Trailer {
        let ph = setup.physics;
        let cargo_kg = cargo_kg.max(0.0);
        let mass = spec.mass_kg + cargo_kg;

        // Centre of mass, 8.4.
        let (lo, hi) = spec.cog_cargo_mass;
        let k = if hi > lo {
            ((cargo_kg - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (o0, o1) = (
            Vec3::from(spec.cog_cargo_offset.0),
            Vec3::from(spec.cog_cargo_offset.1),
        );
        let o = o0 + (o1 - o0) * k;
        let com = Vec3::new(
            o.x,
            (o.y + spec.cog_height - setup.stability).max(0.05),
            o.z,
        );

        // Inertia, 6.7: the truck's box with a = |y_cg - H|. The spec did not
        // read the length and assumes 1.5 times the axle span (`[inferred]`,
        // section 9 row 26). On a semi-trailer the axles sit together at the
        // back (1.4 m apart on the 53 ft van), which makes a 2 m box of a
        // 16 m body: a loaded trailer then turns so easily about its centre
        // that its own dampers throw it off the road at rest. Until the real
        // length is read, the body's own length from its model is used, and
        // the spec's assumption only when it is longer.
        let a = (com.y - spec.cog_height).abs();
        let (first, last) = (spec.axles[0].z, spec.axles[spec.axles.len() - 1].z);
        let len = (spec.body_max[2] - spec.body_min[2]).max(1.5 * (last - first));
        let inertia = Vec3::new(
            mass / 12.0 * (len * len + 1.0) + mass * a * a,
            mass / 12.0 * (len * len + 6.25),
            mass / 12.0 * 7.25 + mass * a * a,
        );

        // Static loads, 6.7 (section 9 rows 26 and 27): the lever rule
        // between the coupling point and the middle of the axle group.
        let kingpin = Vec3::from(spec.kingpin);
        let axle_count = spec.axles.len().min(MAX_WHEELS / 2);
        let group_z = spec.axles[..axle_count].iter().map(|x| x.z).sum::<f32>() / axle_count as f32;
        let on_axles = (mass * (com.z - kingpin.z) / (group_z - kingpin.z)).clamp(0.0, mass);
        let pin_load_kg = mass - on_axles;

        // Springs, dampers and brakes: the truck's rear-axle path (6.2, 5.7).
        let k_cls = if matches!(
            spec.suspension_class,
            SuspensionClass::Standard | SuspensionClass::Sport
        ) {
            0.3
        } else {
            1.0
        };
        let w0 = (0.5 + 4.5e-9 * mass).min(0.68);
        let work = ((1.0 - setup.stiffness) * k_cls * (w0 - 0.5) + 0.5).clamp(0.01, 0.99);
        let f0 = on_axles * G / (axle_count as f32 * 2.0);
        let mut wheels = [Wheel::default(); MAX_WHEELS];
        let mut n = 0;
        for axle in &spec.axles[..axle_count] {
            let l_free = axle.residual_travel / (1.0 - work);
            let spring = f0 / spring_curve(work);
            let f_ax = 0.8
                * axle
                    .damping_factor
                    .unwrap_or(ph.damping_scaling_trailer_factor);
            let damper = f_ax * (spring * f0 / (G * (l_free - axle.residual_travel))).sqrt();
            for side in [-1.0f32, 1.0] {
                wheels[n] = Wheel {
                    mount: Vec3::new(side * axle.half_track, axle.y, axle.z),
                    radius: axle.radius,
                    radius_data: axle.radius,
                    l_free,
                    travel: axle.residual_travel,
                    spring,
                    damper,
                    inertia: 55.0 * std::f32::consts::PI * axle.width * axle.radius.powi(4),
                    // Base torque 21000 N m an axle, balance 1 (5.7).
                    brake: ph.brake_torque_factor
                        * 21000.0
                        * setup.brake_intensity
                        * ph.inertia_scaling_const
                        * setup.weather,
                    powered: false,
                    steered: false,
                    parking: true,
                    right: side > 0.0,
                    x: work,
                    omega: linvel.dot(rot * Vec3::NEG_Z) / axle.radius.max(0.1),
                    latch: 0.2,
                    abs_open: true,
                    ..Wheel::default()
                };
                n += 1;
            }
        }
        let (rebound, high_speed) = match spec.suspension_class {
            SuspensionClass::Standard => (0.4, 0.7),
            SuspensionClass::Sport => (0.5, 0.5),
            SuspensionClass::Bus => (0.4, 0.8),
            SuspensionClass::Heavy => (1.0, 1.0),
        };

        let half_w = spec.body_max[0].min(1.25);
        let (z0, z1, top) = (spec.body_min[2], spec.body_max[2], spec.body_max[1]);
        let mut body_points = [Vec3::ZERO; 8];
        let mut at = 0;
        for y in [0.45, top] {
            for z in [z0, z1] {
                for x in [-half_w, half_w] {
                    body_points[at] = Vec3::new(x, y, z);
                    at += 1;
                }
            }
        }
        let stop = |own: Option<f32>, default: f32| own.unwrap_or(default).to_radians();
        Trailer {
            limits: Limits {
                yaw: spec.joint_limits[0].map_or(-1.0, f32::to_radians),
                pitch: stop(spec.joint_limits[1], ph.fifth_wheel_pitch),
                roll: stop(spec.joint_limits[2], ph.fifth_wheel_roll),
            },
            spec,
            mass,
            com,
            inv_inertia: Vec3::new(1.0 / inertia.x, 1.0 / inertia.y, 1.0 / inertia.z),
            wheel: WheelConsts {
                sway: 0.0,
                rebound,
                high_speed,
                ..setup.wheel
            },
            pos: pivot - rot * kingpin,
            rot,
            linvel,
            angvel: Vec3::ZERO,
            lift_base: std::array::from_fn(|i| {
                [wheels[i].mount.y, wheels[i].spring, wheels[i].damper]
            }),
            lift: [0.0; MAX_WHEELS / 2],
            lift_goal: [false; MAX_WHEELS / 2],
            wheels,
            wheel_count: n,
            body_points,
            ground: [None; 8],
            kingpin,
            pin_load_kg,
            body: setup.body,
            body_touched: false,
        }
    }

    /// Once a step, before the sub-steps: ABS gates and the ground under the body.
    pub fn begin_step(&mut self, frame_origin: &[f64; 3], view: &CollisionView, abs: bool) {
        let pose = Pose::new(
            *frame_origin,
            self.pos,
            self.rot,
            self.linvel,
            self.angvel,
            self.com,
        );
        wheels::abs_gates(&mut self.wheels[..self.wheel_count], &pose, abs);
        self.ground =
            wheels::body_ground(&self.body_points, frame_origin, self.pos, self.rot, view);
        self.body_touched = false;
    }

    /// The forces of a sub-step, taken into the velocities. The pose waits
    /// for the joint.
    pub fn substep(
        &mut self,
        frame_origin: &[f64; 3],
        view: &CollisionView,
        pedal: f32,
        parking: bool,
        fade: f32,
    ) {
        let n = self.wheel_count;
        let pose = Pose::new(
            *frame_origin,
            self.pos,
            self.rot,
            self.linvel,
            self.angvel,
            self.com,
        );
        let mut acc = Forces {
            force: Vec3::ZERO,
            torque: Vec3::ZERO,
            com: pose.com_w,
        };
        let normal = wheels::suspension(&mut self.wheels[..n], &pose, view, &self.wheel, &mut acc);
        let input = WheelInput {
            pedal,
            parking,
            fade,
            drive: (0.0, 0.0, 0.0),
            extra: [0.0; MAX_WHEELS],
            rise: 1.0,
        };
        wheels::tires(
            &mut self.wheels[..n],
            &pose,
            &self.wheel,
            &input,
            &normal,
            &mut acc,
        );
        acc.force += Vec3::new(0.0, -self.mass * G, 0.0);
        if wheels::body_contacts(
            &self.body_points,
            &self.ground,
            &pose,
            self.mass,
            self.body.0,
            self.body.1,
            &mut acc,
        ) {
            self.body_touched = true;
        }
        self.linvel += acc.force * (H / self.mass);
        self.angvel += self.rot * ((self.rot.inverse() * acc.torque) * self.inv_inertia) * H;
    }

    /// Lift axles, once a step (spec paint-and-lift-axle 6): `request` is the player's key (`Some(true)` raise,
    /// `Some(false)` lower). A move takes 5 s (0.2 a second). The automatic rule only lowers: above 21,000 kg, or above
    /// 16,000 kg faster than 20 km/h, a raised axle goes down and a raise is refused (returned `true`). Above 0.9 raised an
    /// axle's spring and damper give no force. The raised height is the axle's `residual_travel` (spec 8.6).
    /// PLACEHOLDER (trailer axle load, open question in run/lanes/re-questions.md): load moving to the other axles is not done: spec 8.6 gives the routine for the truck's axles only (the first axle never lifted), not the trailer's. Not called unless a lift axle exists, so a trailer without one is unchanged.
    pub fn lift_step(&mut self, request: Option<bool>, speed: f32, dt: f32) -> bool {
        let heavy = self.mass > 21000.0 || (self.mass > 16000.0 && speed > 20.0 / 3.6);
        let mut refused = false;
        if let Some(raise) = request {
            if raise && heavy {
                refused = true;
            } else {
                for (k, a) in self.spec.axles.iter().enumerate().take(MAX_WHEELS / 2) {
                    if a.liftable {
                        self.lift_goal[k] = raise;
                    }
                }
            }
        }
        for k in 0..self.spec.axles.len().min(MAX_WHEELS / 2) {
            if !self.spec.axles[k].liftable {
                continue;
            }
            if heavy {
                self.lift_goal[k] = false;
            }
            let goal = if self.lift_goal[k] { 1.0 } else { 0.0 };
            self.lift[k] += (goal - self.lift[k]).clamp(-0.2 * dt, 0.2 * dt);
            let up = self.spec.axles[k].residual_travel * self.lift[k];
            let live = if self.lift[k] > 0.9 { 0.0 } else { 1.0 };
            for w in [2 * k, 2 * k + 1] {
                if w < self.wheel_count {
                    let b = self.lift_base[w];
                    self.wheels[w].mount.y = b[0] + up;
                    self.wheels[w].spring = b[1] * live;
                    self.wheels[w].damper = b[2] * live;
                }
            }
        }
        refused
    }

    /// How far each axle is raised, 0 to 1.
    pub fn lift(&self) -> [f32; MAX_WHEELS / 2] {
        self.lift
    }

    pub fn body(&self) -> Body {
        Body {
            rot: self.rot,
            linvel: self.linvel,
            angvel: self.angvel,
            com_w: self.pos + self.rot * self.com,
            inv_mass: 1.0 / self.mass,
            inv_mass_up: 0.0,
            inv_inertia: self.inv_inertia,
        }
    }

    /// Moves the pose with the velocities the joint left (2.3).
    pub fn integrate(&mut self) {
        let com_new = self.pos + self.rot * self.com + self.linvel * H;
        self.rot = (Quat::from_scaled_axis(self.angvel * H) * self.rot).normalize();
        self.pos = com_new - self.rot * self.com;
    }

    pub fn state(
        &self,
        frame_origin: &[f64; 3],
        truck_rot: Quat,
        truck_pivot: Vec3,
    ) -> TrailerState {
        let mut s = TrailerState {
            position: [0, 1, 2].map(|k| frame_origin[k] + f64::from(self.pos.to_array()[k])),
            orientation: self.rot.to_array(),
            velocity: self.linvel.to_array(),
            angular_velocity: self.angvel.to_array(),
            wheel_count: self.wheel_count as u32,
            articulation: articulation(truck_rot, self.rot),
            pivot_gap: (self.pos + self.rot * self.kingpin - truck_pivot).length(),
            flags: u32::from(self.body_touched),
            ..TrailerState::default()
        };
        for (i, w) in self.wheels[..self.wheel_count].iter().enumerate() {
            s.wheel_speed[i] = w.omega;
            s.suspension[i] = (w.x * w.l_free).max(0.0);
            s.wheel_load[i] = w.load;
        }
        s
    }

    /// Lowest and highest suspension compression of wheel `i`, metres, and its design point.
    pub fn suspension_limits(&self, i: usize) -> (f32, f32) {
        let w = &self.wheels[i.min(self.wheel_count.saturating_sub(1))];
        (w.l_free - w.travel, w.l_free)
    }
}

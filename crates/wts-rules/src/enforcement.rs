//! Where offences get their input in the world (spec `enforcement.md`): speed cameras, police
//! detection and weigh stations. Pure functions and one small state; the game feeds the positions.
//!
//! Not specified: the second red-light offset, the per-frame truck speed limit's writer, and
//! the two fine gates at the weigh scale (a setting and a game-mode state, unnamed).

use crate::fines::OffenceKind;

/// A check value `speed` of a map trigger: forward speed in km/h, 0 below 0.06 m/s (spec 1.1).
pub fn trigger_speed_kmh(speed_mps: f32) -> f32 {
    if speed_mps.abs() < 0.06 { 0.0 } else { speed_mps * 3.6 }
}

/// `speed > n`: passes when the value is at least `n + 0.01` (km/h).
pub fn speed_over(n_kmh: f32, speed_mps: f32) -> bool {
    trigger_speed_kmh(speed_mps) >= n_kmh + 0.01
}

/// `speed < n`: passes when the value is at most `n - 0.01` (km/h).
pub fn speed_under(n_kmh: f32, speed_mps: f32) -> bool {
    trigger_speed_kmh(speed_mps) <= n_kmh - 0.01
}

/// The numeric forms of a `speed` check, in km/h: one number matches exactly (to 0.01), two an interval
/// that includes both ends with the same slack.
pub fn trigger_speed_check(values: &[f32], speed_mps: f32) -> bool {
    let v = trigger_speed_kmh(speed_mps);
    match values {
        [n] => (v - *n).abs() <= 0.01,
        [lo, hi] => v >= *lo - 0.01 && v <= *hi + 0.01,
        _ => false,
    }
}

/// A `pole_sc` hookup camera (spec 1.2): fires from 1.1 x the lane limit `limit_mps` for the vehicle's
/// class, up to `max_speed_mps` if the camera has one, when the heading matches. Returns the overspeed
/// `| |v| - L |` the offence report carries; `limit_mps <= 0` means no limit was found, so never.
pub fn pole_camera(limit_mps: f32, truck_limit_mps: f32, speed_mps: f32, max_speed_mps: Option<f32>, heading_matches: bool) -> Option<f32> {
    let v = speed_mps.abs();
    if limit_mps <= 0.0 || !heading_matches || v < 1.1 * limit_mps || max_speed_mps.is_some_and(|m| v > m) {
        return None;
    }
    Some((v - truck_limit_mps).abs())
}

/// The hookup trigger circle: inside below `trigger_distance`, outside again above it plus 2 m.
pub fn in_trigger_circle(was_inside: bool, distance_m: f32, trigger_distance_m: f32) -> bool {
    if was_inside { distance_m <= trigger_distance_m + 2.0 } else { distance_m < trigger_distance_m }
}

/// One police car's view of the player (spec 2.2): within 55 m (leaves above 57 m), under 5 m apart in
/// height, closing slower than 140 km/h, and inside the car's forward cone of +/- fov/2 (fov 60).
/// `forward_dot` is the player's offset from the car, normalized, dotted with the car's forward vector.
pub fn police_near(was_near: bool, distance_m: f32, height_diff_m: f32, rel_speed_mps: f32, forward_dot: f32) -> bool {
    let range = if was_near { 57.0 } else { 55.0 };
    (if was_near { distance_m <= range } else { distance_m < range })
        && height_diff_m.abs() < 5.0
        && rel_speed_mps < 140.0 / 3.6
        && forward_dot >= (30.0f32).to_radians().cos()
}

/// A traffic gate with a semaphore, as the frame's path scan sees it: `d` is the signed distance along
/// the path to its stop point (above 0 is ahead).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gate {
    pub light: u64,
    pub state: u32,
    pub d: f32,
}

const RED: u32 = 2;

/// Pending red-light entries (spec 2.4, offence 5). `red_light_detection_range` is not used.
#[derive(Clone, Debug)]
pub struct RedLights {
    pending: Vec<(u64, f32)>,
}

impl Default for RedLights {
    fn default() -> Self {
        RedLights { pending: Vec::with_capacity(8) }
    }
}

impl RedLights {
    /// One frame. An entry is added for a red gate ahead while the truck moves, keeps its latest `d`,
    /// and goes when its light is gone or no longer red. Offence 5 fires, and the list empties, when
    /// `1 - (p1 - p0)` exceeds an entry's `d` (`p0` the front reference offset, `p1` the second one).
    pub fn frame(&mut self, gates: &[Gate], speed_mps: f32, p0: f32, p1: f32) -> bool {
        self.pending.retain_mut(|(light, d)| match gates.iter().find(|g| g.light == *light) {
            Some(g) if g.state == RED => {
                *d = g.d;
                true
            }
            _ => false,
        });
        for g in gates {
            if g.state == RED && speed_mps > 0.0 && g.d > 0.0 && !self.pending.iter().any(|(l, _)| *l == g.light) {
                self.pending.push((g.light, g.d));
            }
        }
        let fire = self.pending.iter().any(|(_, d)| 1.0 - (p1 - p0) > *d);
        if fire {
            self.pending.clear();
        }
        fire
    }
}

/// A `park_check` trigger (national parks, enforcement.md 9.7, 9.12): in truck mode, with a trailer coupled (that is
/// the qualify test) and no special transport job, offence 13. A bobtail is never fined.
pub fn park_check(truck_mode: bool, trailer_coupled: bool, special_transport: bool) -> Option<OffenceKind> {
    (truck_mode && trailer_coupled && !special_transport).then_some(OffenceKind::IllegalTrailerAtScale)
}

/// What a `park_toll` trigger does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParkToll {
    /// `@@trucking_prohibited@@`, nothing paid.
    Prohibited,
    /// Any other vehicle pays the toll (`trig_action.park_toll` number, 20).
    Pay(i64),
}

pub fn park_toll(truck_mode: bool, trailer_coupled: bool, toll: i64) -> ParkToll {
    if truck_mode && trailer_coupled { ParkToll::Prohibited } else { ParkToll::Pay(toll) }
}

/// The agri-inspection booth (enforcement.md 9.11): its gate trigger adds the state `agri_check` when the player
/// is inside the 3 m circle at 4 km/h or less; the 15 inspection triggers fine offence 9 when the state is absent;
/// the other side (`state remove agri_check`) clears it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AgriCheck {
    count: u32,
    inside: bool,
}

impl AgriCheck {
    pub const TRIGGER_DISTANCE_M: f32 = 3.0;
    pub const MAX_SPEED_MPS: f32 = 4.0 / 3.6;

    /// One frame near a booth: `distance_m` to its hookup point. Adds 1 once per entry that is slow enough.
    pub fn booth(&mut self, distance_m: f32, speed_mps: f32) {
        let inside = if self.inside { distance_m <= Self::TRIGGER_DISTANCE_M + 2.0 } else { distance_m < Self::TRIGGER_DISTANCE_M };
        if inside && !self.inside && speed_mps.abs() <= Self::MAX_SPEED_MPS {
            self.count += 1;
        }
        self.inside = inside;
    }

    /// An inspection trigger: offence 9 when the booth was not used.
    pub fn inspect(&self) -> Option<OffenceKind> {
        (self.count == 0).then_some(OffenceKind::SkippedInspection)
    }

    /// `state remove agri_check` without a number clears the entry whatever its count.
    pub fn clear(&mut self) {
        self.count = 0;
    }
}

/// A weigh station's two flags (spec 6): "at a weigh station" and "weigh required".
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeighStation {
    pub at_station: bool,
    pub required: bool,
}

/// What the scale decided.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WeighResult {
    /// `@@weigh_illegal_trailer@@`, or `_ca` for California's rule; offence 13.
    IllegalTrailer { california: bool },
    /// `@@weigh_damaged_lot@@`, offence 12.
    DamagedHeavy,
    /// `@@weigh_damaged@@`, no fine.
    DamagedWarning,
    /// `@@weigh_gross@@`.
    Plain,
}

/// Thresholds (`police_data`; stock leaves them out, so the compiled defaults apply).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageThresholds {
    pub fine_core: f32,
    pub fine_wheels: f32,
    pub warning_core: f32,
}

impl Default for DamageThresholds {
    fn default() -> Self {
        DamageThresholds { fine_core: 0.2, fine_wheels: 0.6, warning_core: 0.1 }
    }
}

/// One vehicle's damage fractions as the weigh scale reads them (spec 2.5).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleDamage {
    pub chassis: f32,
    pub chassis_unfixable: f32,
    pub wheels_mean: f32,
    pub wheels_unfixable_mean: f32,
}

impl VehicleDamage {
    pub fn chassis_value(&self) -> f32 {
        (self.chassis + self.chassis_unfixable).clamp(0.0, 1.0)
    }

    pub fn wheel_value(&self) -> f32 {
        (self.wheels_mean + self.wheels_unfixable_mean).clamp(0.0, 1.0).max(self.chassis_value())
    }
}

/// The damage test of spec 2.5: the truck alone, or the worse of the truck and the mean of its trailers.
pub fn damage_values(truck: &VehicleDamage, trailers: &[VehicleDamage]) -> (f32, f32) {
    if trailers.is_empty() {
        return (truck.chassis_value(), truck.wheel_value());
    }
    let n = trailers.len() as f32;
    let core = trailers.iter().map(VehicleDamage::chassis_value).sum::<f32>() / n;
    let wheels = trailers.iter().map(VehicleDamage::wheel_value).sum::<f32>() / n;
    (truck.chassis_value().max(core), truck.wheel_value().max(wheels))
}

impl WeighStation {
    /// `weigh_req` on the approach: `roll` is uniform in 0..1, `weigh_chance` the trigger's 0.6. Returns whether
    /// the player must stop to weigh. `qualifies` is the vehicle test: a trailer is coupled, so a bobtail is never asked (enforcement.md 9.12).
    pub fn approach(&mut self, roll: f32, weigh_chance: f32, qualifies: bool) -> bool {
        self.at_station = true;
        self.required = qualifies && roll < weigh_chance;
        self.required
    }

    /// The scale's result step. `trailer_result`: 0 legal, 1 illegal, 2 illegal in California's rule.
    pub fn scale(&mut self, trailer_result: u8, truck: &VehicleDamage, trailers: &[VehicleDamage], t: &DamageThresholds) -> WeighResult {
        self.required = false;
        match trailer_result {
            1 => return WeighResult::IllegalTrailer { california: false },
            2 => return WeighResult::IllegalTrailer { california: true },
            _ => {}
        }
        let (core, wheels) = damage_values(truck, trailers);
        if core > t.fine_core || wheels > t.fine_wheels {
            WeighResult::DamagedHeavy
        } else if core > t.warning_core {
            WeighResult::DamagedWarning
        } else {
            WeighResult::Plain
        }
    }

    /// `weigh_check` on the exit: offence 7 when the player was told to weigh and did not.
    pub fn exit(&mut self) -> Option<OffenceKind> {
        let skipped = self.required;
        self.required = false;
        self.at_station = false;
        skipped.then_some(OffenceKind::SkippedWeighing)
    }
}

impl WeighResult {
    /// The offence the result raises.
    pub fn offence(self) -> Option<OffenceKind> {
        match self {
            WeighResult::IllegalTrailer { .. } => Some(OffenceKind::IllegalTrailerAtScale),
            WeighResult::DamagedHeavy => Some(OffenceKind::DamagedVehicle),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_check_is_in_kmh_and_reverse_never_passes() {
        let mph = 0.44704;
        // Stock camera: speed > 104 km/h. 63 mph = 101.4 km/h passes nothing, 66 mph = 106.2 km/h does.
        assert!(!speed_over(104.0, 63.0 * mph));
        assert!(speed_over(104.0, 66.0 * mph));
        assert!(!speed_over(104.0, -30.0));
        assert_eq!(trigger_speed_kmh(0.05), 0.0);
        assert!(speed_under(10.0, 1.0));
        assert!(trigger_speed_check(&[30.0, 200.0], 31.0 / 3.6));
        assert!(!trigger_speed_check(&[30.0, 200.0], 29.0 / 3.6));
    }

    #[test]
    fn pole_cameras_fire_from_one_point_one_times_the_limit() {
        assert_eq!(pole_camera(20.0, 20.0, 21.9, None, true), None);
        assert!((pole_camera(20.0, 20.0, 23.0, None, true).unwrap() - 3.0).abs() < 1e-5);
        assert_eq!(pole_camera(20.0, 20.0, 23.0, None, false), None);
        assert_eq!(pole_camera(0.0, 20.0, 40.0, None, true), None);
        assert_eq!(pole_camera(20.0, 20.0, 40.0, Some(30.0), true), None);
    }

    #[test]
    fn police_see_a_player_in_range_and_in_the_cone() {
        let c30 = (30.0f32).to_radians().cos();
        assert!(police_near(false, 50.0, 1.0, 10.0, 1.0));
        assert!(!police_near(false, 56.0, 1.0, 10.0, 1.0));
        assert!(police_near(true, 56.0, 1.0, 10.0, 1.0));
        assert!(!police_near(true, 58.0, 1.0, 10.0, 1.0));
        assert!(!police_near(false, 40.0, 6.0, 10.0, 1.0));
        assert!(!police_near(false, 40.0, 1.0, 40.0, 1.0));
        assert!(police_near(false, 50.0, 1.0, 10.0, c30 + 0.001));
        assert!(!police_near(false, 50.0, 1.0, 10.0, (40.0f32).to_radians().cos()));
    }

    #[test]
    fn the_circle_leaves_two_meters_late() {
        assert!(in_trigger_circle(false, 13.9, 14.0));
        assert!(!in_trigger_circle(false, 14.5, 14.0));
        assert!(in_trigger_circle(true, 15.9, 14.0));
        assert!(!in_trigger_circle(true, 16.1, 14.0));
    }

    #[test]
    fn a_red_light_fires_once_the_stop_line_passes_the_margin() {
        let mut r = RedLights::default();
        let gate = |state, d| [Gate { light: 7, state, d }];
        assert!(!r.frame(&gate(RED, 20.0), 10.0, 0.0, 0.0));
        assert!(!r.frame(&gate(RED, 1.5), 10.0, 0.0, 0.0));
        assert!(r.frame(&gate(RED, -0.5), 10.0, 0.0, 0.0));
        assert!(!r.frame(&gate(RED, -1.5), 10.0, 0.0, 0.0));
        // Turning green drops the entry; a standing truck adds none.
        r.frame(&gate(RED, 5.0), 10.0, 0.0, 0.0);
        assert!(!r.frame(&gate(1, 0.5), 10.0, 0.0, 0.0));
        assert!(!r.frame(&gate(RED, 0.5), 0.0, 0.0, 0.0));
    }

    #[test]
    fn national_parks_fine_trucks_and_toll_the_rest() {
        assert_eq!(park_check(true, true, false), Some(OffenceKind::IllegalTrailerAtScale));
        assert_eq!(park_check(true, true, true), None);
        assert_eq!(park_check(true, false, false), None);
        assert_eq!(park_toll(true, true, 20), ParkToll::Prohibited);
        assert_eq!(park_toll(true, false, 20), ParkToll::Pay(20));
    }

    #[test]
    fn a_truck_that_skips_the_booth_is_fined_nine() {
        let mut a = AgriCheck::default();
        assert_eq!(a.inspect(), Some(OffenceKind::SkippedInspection));
        a.booth(2.0, 5.0);
        assert_eq!(a.inspect(), Some(OffenceKind::SkippedInspection), "too fast past it");
        a.booth(10.0, 1.0);
        a.booth(2.0, 1.0);
        assert_eq!(a.inspect(), None);
        a.clear();
        assert!(a.inspect().is_some());
    }

    #[test]
    fn weigh_station_flow() {
        let (t, mut s) = (DamageThresholds::default(), WeighStation::default());
        assert!(s.approach(0.59, 0.6, true));
        assert!(!s.approach(0.61, 0.6, true));
        assert!(s.approach(0.1, 0.6, true));
        // Skipping the scale is offence 7 at the exit.
        assert_eq!(s.exit(), Some(OffenceKind::SkippedWeighing));
        assert_eq!(s.exit(), None);
        // Weighing clears 7, a damaged chassis is 12, heavier trailer errors are 13 and skip the damage test.
        s.approach(0.1, 0.6, true);
        let hurt = VehicleDamage { chassis: 0.25, ..Default::default() };
        assert_eq!(s.scale(0, &hurt, &[], &t), WeighResult::DamagedHeavy);
        assert_eq!(s.exit(), None);
        assert_eq!(s.scale(1, &hurt, &[], &t).offence(), Some(OffenceKind::IllegalTrailerAtScale));
        assert_eq!(s.scale(0, &VehicleDamage { chassis: 0.15, ..Default::default() }, &[], &t), WeighResult::DamagedWarning);
        assert_eq!(s.scale(0, &VehicleDamage::default(), &[], &t), WeighResult::Plain);
        // Wheels over 60 % alone fine it; trailer wheels average.
        let wheels = VehicleDamage { wheels_mean: 0.7, ..Default::default() };
        assert_eq!(s.scale(0, &wheels, &[], &t), WeighResult::DamagedHeavy);
        let (core, w) = damage_values(&VehicleDamage::default(), &[wheels, VehicleDamage::default()]);
        assert!((core - 0.0).abs() < 1e-6 && (w - 0.35).abs() < 1e-6);
    }
}

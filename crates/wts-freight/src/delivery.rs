//! Is the trailer parked in an unloading place, and the state of a delivery.
//!
//! The place is a map node: a position and a direction. The limits are the
//! ones measured in a live ATS 1.62 delivery (clean-room spec
//! `trailer-parking.md` section 4, 12-07): 1.0 m to the side was accepted and
//! 1.5 m refused, 2.5 degrees accepted and 5 refused; the spec's rule takes
//! the middles, 1.25 m and 3.5 degrees. Along the place, 1.5 m deeper than the
//! accepted pose still passed and 1.5 m out failed, which the tail window
//! below (1.5 m past the node to 3.0 m short of it) already gives.
//! What the map itself shows (top views of the docks at Barstow, `docs/jobs.md`):
//! the node of a dock stands within 2 m of the building wall, and the way it
//! faces points away from the wall, out over the lot. So the node is where the
//! trailer's tail goes and the trailer's nose points the way the node faces:
//! the trailer is backed in. The check is the trailer's tail within
//! [`Tolerance::side_m`] of the node's axis and from [`Tolerance::past_m`]
//! beyond the node (into the dock) to [`Tolerance::along_m`] short of it, the
//! trailer's own axis within [`Tolerance::yaw_deg`] of the node's direction
//! with the nose out (a trailer pulled in nose first does not count), the
//! truck standing still.

use crate::sites::Spot;

#[derive(Clone, Copy, Debug)]
pub struct Tolerance {
    pub side_m: f32,
    /// Metres the tail may stand short of the node (outside), along its direction.
    pub along_m: f32,
    /// Metres the tail may stand past the node (into the dock).
    pub past_m: f32,
    pub yaw_deg: f32,
    /// The truck counts as standing below this, m/s.
    pub speed: f32,
}

pub const TOLERANCE: Tolerance = Tolerance {
    side_m: 1.25,
    along_m: 3.0,
    past_m: 1.5,
    yaw_deg: 3.5,
    speed: 0.3,
};

/// The yard counts as reached this close to its unloading place, metres.
pub const ARRIVE_M: f64 = 80.0;

/// How a trailer sits against a place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    /// Metres right (+) or left (-) of the place's axis.
    pub side: f32,
    /// Metres the tail is short of the node (+, outside) or past it (-, in the dock), along the node's direction.
    pub along: f32,
    /// Degrees between the trailer's nose direction and the node's, 0 to 180: 0 is tail in, 180 nose in.
    pub yaw_deg: f32,
}

impl Fit {
    /// `tail` is the middle of the trailer's rear end (x, z), `nose` the direction from the tail to the front (x, z).
    pub fn of(spot: &Spot, tail: [f64; 2], nose: [f64; 2]) -> Fit {
        let (dx, dz) = (tail[0] - spot.position[0], tail[1] - spot.position[2]);
        let [hx, hz] = spot.axis();
        let len = nose[0].hypot(nose[1]).max(1e-9);
        let cos = ((nose[0] * hx + nose[1] * hz) / len).clamp(-1.0, 1.0);
        // Right of a direction (x, z) on a map with z south is (-z, x).
        Fit {
            side: (dx * -hz + dz * hx) as f32,
            along: (dx * hx + dz * hz) as f32,
            yaw_deg: cos.acos().to_degrees() as f32,
        }
    }

    pub fn inside(&self, t: &Tolerance) -> bool {
        self.side.abs() <= t.side_m
            && self.along <= t.along_m
            && self.along >= -t.past_m
            && self.yaw_deg <= t.yaw_deg
    }
}

/// Where a job stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    /// On the way to the destination's yard.
    Driving,
    /// In the yard, trailer not in a place yet.
    Arrived,
    /// Coupled, standing, the trailer inside a place: waiting for the uncoupling.
    Parked,
    /// Uncoupled inside a place.
    Delivered,
}

/// Steps the stage with this frame's facts. `best` is the trailer's fit
/// against the unloading place it is nearest to (none without a trailer or a place).
pub fn step(
    stage: Stage,
    to_place_m: f64,
    best: Option<Fit>,
    coupled: bool,
    truck_speed: f32,
    t: &Tolerance,
) -> Stage {
    let inside = best.is_some_and(|f| f.inside(t));
    match stage {
        Stage::Driving if to_place_m <= ARRIVE_M => Stage::Arrived,
        Stage::Arrived if inside && coupled && truck_speed.abs() <= t.speed => Stage::Parked,
        Stage::Arrived if inside && !coupled => Stage::Delivered,
        Stage::Parked if !coupled && inside => Stage::Delivered,
        Stage::Parked if !inside => Stage::Arrived,
        s => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dock node at (100, 200) facing north (-z): the wall is to the south.
    fn north_spot() -> Spot {
        // `heading` is stored as the opposite of the way the node faces.
        Spot {
            position: [100.0, 5.0, 200.0],
            heading: [0.0, 1.0],
            flags: 2,
        }
    }

    #[test]
    fn fit_measures_side_along_and_yaw() {
        let s = north_spot();
        assert_eq!(s.axis(), [0.0, -1.0]);
        // The tail two metres short of the node (north of it), one metre east of the axis, nose north-east.
        let f = Fit::of(&s, [101.0, 198.0], [1.0, -1.0]);
        assert!(
            (f.side - 1.0).abs() < 1e-5
                && (f.along - 2.0).abs() < 1e-5
                && (f.yaw_deg - 45.0).abs() < 1e-3
        );
        assert!(!f.inside(&TOLERANCE));
        // Backed in: nose north, tail on the node.
        assert!(Fit::of(&s, [100.5, 199.0], [0.05, -1.0]).inside(&TOLERANCE));
        // Pulled in nose first (nose south, into the dock) does not count, nor does lying across the place.
        assert!(!Fit::of(&s, [100.0, 199.0], [0.0, 1.0]).inside(&TOLERANCE));
        assert!(!Fit::of(&s, [100.0, 199.0], [1.0, 0.0]).inside(&TOLERANCE));
        // The tail through the wall, or far short of it.
        assert!(!Fit::of(&s, [100.0, 202.0], [0.0, -1.0]).inside(&TOLERANCE));
        assert!(!Fit::of(&s, [100.0, 190.0], [0.0, -1.0]).inside(&TOLERANCE));
    }

    #[test]
    fn stock_brackets_hold() {
        // Section 4 of the parking spec: each change from an accepted pose, and the game's answer.
        let s = north_spot();
        let at = |side: f64, deg: f64| {
            Fit::of(
                &s,
                [100.0 + side, 199.0],
                [deg.to_radians().sin(), -deg.to_radians().cos()],
            )
            .inside(&TOLERANCE)
        };
        assert!(at(0.0, 0.0));
        assert!(at(1.0, 0.0) && !at(1.5, 0.0));
        assert!(at(-1.0, 0.0) && !at(-1.5, 0.0));
        assert!(at(0.0, 2.5) && !at(0.0, 5.0) && !at(0.0, 10.0));
    }

    #[test]
    fn a_delivery_goes_through_its_stages() {
        let good = Some(Fit::default());
        let bad = Some(Fit {
            side: 6.0,
            ..Fit::default()
        });
        let t = &TOLERANCE;
        assert_eq!(
            step(Stage::Driving, 500.0, None, true, 10.0, t),
            Stage::Driving
        );
        assert_eq!(
            step(Stage::Driving, 60.0, bad, true, 5.0, t),
            Stage::Arrived
        );
        // Rolling through the place is not parked.
        assert_eq!(
            step(Stage::Arrived, 5.0, good, true, 2.0, t),
            Stage::Arrived
        );
        assert_eq!(step(Stage::Arrived, 5.0, good, true, 0.0, t), Stage::Parked);
        // Pulling out again before uncoupling.
        assert_eq!(step(Stage::Parked, 9.0, bad, true, 1.0, t), Stage::Arrived);
        assert_eq!(
            step(Stage::Parked, 5.0, good, false, 0.0, t),
            Stage::Delivered
        );
        assert_eq!(
            step(Stage::Delivered, 900.0, None, false, 20.0, t),
            Stage::Delivered
        );
    }
}

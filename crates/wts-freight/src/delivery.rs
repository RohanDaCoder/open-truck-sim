//! Is the trailer parked in an unloading place, and the state of a delivery.
//!
//! The place is a map node: a position and a direction. How close the game
//! wants the trailer is not in a public source, so the tolerance here is ours:
//! the middle of the trailer's body within [`Tolerance::side_m`] of the
//! place's axis and [`Tolerance::along_m`] of the node along it, the trailer
//! along the node's axis within [`Tolerance::yaw_deg`], nose in or tail in (a
//! trailer pulled in forward counts, so that a run without reversing can
//! deliver), standing still.

use crate::sites::Spot;

#[derive(Clone, Copy, Debug)]
pub struct Tolerance {
    pub side_m: f32,
    pub along_m: f32,
    pub yaw_deg: f32,
    /// The truck counts as standing below this, m/s.
    pub speed: f32,
}

pub const TOLERANCE: Tolerance = Tolerance { side_m: 1.5, along_m: 3.0, yaw_deg: 15.0, speed: 0.3 };

/// The yard counts as reached this close to its unloading place, metres.
pub const ARRIVE_M: f64 = 80.0;

/// How a trailer sits against a place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    /// Metres right (+) or left (-) of the place's axis.
    pub side: f32,
    /// Metres past (+) or short of (-) the node along the place's direction.
    pub along: f32,
    /// Degrees between the trailer's axis and the place's, 0 to 90: either end may lead.
    pub yaw_deg: f32,
}

impl Fit {
    /// `center` is the middle of the trailer's body (x, z), `forward` its direction (x, z).
    pub fn of(spot: &Spot, center: [f64; 2], forward: [f64; 2]) -> Fit {
        let (dx, dz) = (center[0] - spot.position[0], center[1] - spot.position[2]);
        let [hx, hz] = spot.heading;
        let len = forward[0].hypot(forward[1]).max(1e-9);
        let cos = ((forward[0] * hx + forward[1] * hz) / len).clamp(-1.0, 1.0);
        // Right of a direction (x, z) on a map with z south is (-z, x).
        Fit { side: (dx * -hz + dz * hx) as f32, along: (dx * hx + dz * hz) as f32, yaw_deg: cos.abs().acos().to_degrees() as f32 }
    }

    pub fn inside(&self, t: &Tolerance) -> bool {
        self.side.abs() <= t.side_m && self.along.abs() <= t.along_m && self.yaw_deg <= t.yaw_deg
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
pub fn step(stage: Stage, to_place_m: f64, best: Option<Fit>, coupled: bool, truck_speed: f32, t: &Tolerance) -> Stage {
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

    fn north_spot() -> Spot {
        Spot { position: [100.0, 5.0, 200.0], heading: [0.0, -1.0], flags: 2 }
    }

    #[test]
    fn fit_measures_side_along_and_yaw() {
        let s = north_spot();
        // Two metres past the node (north), one metre east of the axis, pointing north-east.
        let f = Fit::of(&s, [101.0, 198.0], [1.0, -1.0]);
        assert!((f.side - 1.0).abs() < 1e-5 && (f.along - 2.0).abs() < 1e-5 && (f.yaw_deg - 45.0).abs() < 1e-3);
        assert!(!f.inside(&TOLERANCE));
        assert!(Fit::of(&s, [100.5, 201.0], [0.1, -1.0]).inside(&TOLERANCE));
        // Either end of the trailer may lead; across the place is not parked.
        assert!(Fit::of(&s, [100.0, 200.0], [0.0, 1.0]).inside(&TOLERANCE));
        assert!(!Fit::of(&s, [100.0, 200.0], [1.0, 0.0]).inside(&TOLERANCE));
    }

    #[test]
    fn a_delivery_goes_through_its_stages() {
        let good = Some(Fit::default());
        let bad = Some(Fit { side: 6.0, ..Fit::default() });
        let t = &TOLERANCE;
        assert_eq!(step(Stage::Driving, 500.0, None, true, 10.0, t), Stage::Driving);
        assert_eq!(step(Stage::Driving, 60.0, bad, true, 5.0, t), Stage::Arrived);
        // Rolling through the place is not parked.
        assert_eq!(step(Stage::Arrived, 5.0, good, true, 2.0, t), Stage::Arrived);
        assert_eq!(step(Stage::Arrived, 5.0, good, true, 0.0, t), Stage::Parked);
        // Pulling out again before uncoupling.
        assert_eq!(step(Stage::Parked, 9.0, bad, true, 1.0, t), Stage::Arrived);
        assert_eq!(step(Stage::Parked, 5.0, good, false, 0.0, t), Stage::Delivered);
        assert_eq!(step(Stage::Delivered, 900.0, None, false, 20.0, t), Stage::Delivered);
    }
}

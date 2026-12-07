//! Standing trains: a depot consist on a rail lane.
//!
//! Stock spawns trains as AI traffic on rail lanes (`docs/world-content.md`, "Trains"). Parked trains are
//! the part a still shows: a locomotive and its cars standing on a rail lane. Rules used, from the game's
//! own definitions (`def/vehicle/traffic_storage_train*.sii`, `traffic_storage_trailer_train*.sii`,
//! `def/world/traffic_rules*.sui`, `traffic_rules_spawn.sui`) as the behavior spec reads them:
//! - locomotive: a `traffic_vehicle` of the `train` storage with the tag the rule names (`cargo`);
//! - cars: `traffic_trailer` units of the `trailer_train` storage with the rule's tag (`depot`, `depot_short`),
//!   each only where its `traffic_spawn_condition` (`type: area`) holds; `slave_trailer` follows the car;
//! - `s_train_dp` (inside a company area): frequency 0.02, at most one consist alive per area,
//!   5 to 8 `depot` cars or 2 to 3 `depot_short`;
//! - a parked train stands head first on the lane, cars behind it along the track.
//!
//! The roll is a hash of the area (stock rolls at spawn time, every load: `docs/world-content.md`).
//! `WTS_FORCE_TRAIN=<x>,<z>` stands a consist at that spot whatever the area and the roll say, so stills can
//! be compared; `WTS_TRAIN_DEBUG=1` prints what was chosen.

use glam::{DVec3, Mat3, Vec3};
use super::{Placer, Vehicle, chance};
use crate::map::Loaded;
use crate::rail::{Kind, RailLane, rail_lanes};

/// `s_train_dp`: chance per area and at most one train alive per area.
const DEPOT_FREQUENCY: f32 = 0.02;
/// Lane ends closer than this are one track continuing (the navigation graph's strict link distance).
const JOIN_M: f64 = 2.25;
/// Space between two coupled units, meters. Not read from any file.
const COUPLER_GAP_M: f64 = 0.5;

/// A path of rail points in the direction of travel.
struct Track {
    pts: Vec<DVec3>,
}

impl Track {
    fn length(&self) -> f64 {
        self.pts.windows(2).map(|w| (w[1] - w[0]).length()).sum()
    }

    /// The point `d` meters back from the end of the track.
    fn back_from_end(&self, d: f64) -> DVec3 {
        let mut left = d.max(0.0);
        for w in self.pts.windows(2).rev() {
            let l = (w[1] - w[0]).length();
            if left <= l {
                return w[1] + (w[0] - w[1]) * if l > 1e-9 { left / l } else { 0.0 };
            }
            left -= l;
        }
        self.pts[0]
    }
}

/// The track that ends at point `s` of lane `i`, with lanes that lead into it added behind until it is
/// `need` meters long (or no lane leads in). A junction takes the lane that arrives straightest.
fn track_to(lanes: &[RailLane], i: usize, s: f64, need: f64) -> Track {
    let lane = &lanes[i];
    let mut pts: Vec<DVec3> = Vec::new();
    let mut run = 0.0;
    for w in lane.points.windows(2) {
        let l = (w[1] - w[0]).length();
        if run >= s {
            break;
        }
        if pts.is_empty() {
            pts.push(w[0]);
        }
        let take = (s - run).min(l);
        pts.push(w[0] + (w[1] - w[0]) * if l > 1e-9 { take / l } else { 0.0 });
        run += l;
    }
    let mut track = Track { pts };
    let mut used = vec![i];
    while track.length() < need && track.pts.len() >= 2 {
        let (start, next) = (track.pts[0], track.pts[1]);
        let dir = (next - start).normalize_or_zero();
        let before = lanes
            .iter()
            .enumerate()
            .filter(|(k, l)| !used.contains(k) && l.points.last().is_some_and(|e| (*e - start).length() < JOIN_M) && l.points.len() >= 2)
            .map(|(k, l)| {
                let n = l.points.len();
                let d = (l.points[n - 1] - l.points[n - 2]).normalize_or_zero();
                (k, d.dot(dir))
            })
            .filter(|(_, c)| *c > 0.5)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((k, _)) = before else { break };
        used.push(k);
        let mut pre: Vec<DVec3> = lanes[k].points.clone();
        pre.pop();
        pre.extend(track.pts);
        track.pts = pre;
    }
    track
}

/// Nearest point of any train lane to `(x, z)`: (lane, meters along it, distance).
fn nearest(lanes: &[RailLane], x: f64, z: f64) -> Option<(usize, f64, f64)> {
    let mut best: Option<(usize, f64, f64)> = None;
    for (i, l) in lanes.iter().enumerate() {
        let mut run = 0.0;
        for w in l.points.windows(2) {
            let (a, b) = (w[0], w[1]);
            let ab = b - a;
            let len2 = ab.x * ab.x + ab.z * ab.z;
            let t = if len2 > 1e-9 { (((x - a.x) * ab.x + (z - a.z) * ab.z) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let d = (a.x + ab.x * t - x).hypot(a.z + ab.z * t - z);
            if best.is_none_or(|b| d < b.2) {
                best = Some((i, run + ab.length() * t, d));
            }
            run += ab.length();
        }
    }
    best
}

/// Whether a car's area conditions hold in an area with these tags: an empty list (no condition) always;
/// else some condition whose parameters name an area tag, a leading `!` meaning none of the rest.
fn car_allowed(v: &Vehicle, area: &[String]) -> bool {
    v.spawn_area.is_empty()
        || v.spawn_area.iter().any(|params| match params.split_first() {
            Some((first, rest)) if first == "!" => !rest.iter().any(|p| area.contains(p)),
            _ => params.iter().any(|p| area.contains(p)),
        })
}

impl Placer<'_> {
    /// Stands one depot consist, its locomotive's front at `s` meters along lane `i`, on the track behind.
    fn stand_consist(&mut self, lanes: &[RailLane], i: usize, s: f64, area: &[String], key: [f64; 3]) {
        let loco_all = self.reg.vehicles(self.vfs, "train");
        let locos: Vec<&Vehicle> = loco_all.iter().filter(|v| v.tags.iter().any(|t| t == "cargo")).collect();
        let car_all = self.reg.vehicles(self.vfs, "trailer_train");
        // `depot 5-8` and `depot_short 2-3` of `s_train_dp`: the group that has a car allowed here.
        let groups: Vec<(&str, usize, usize)> = [("depot", 5, 8), ("depot_short", 2, 3)].into_iter().filter(|(tag, ..)| car_all.iter().any(|v| v.tags.iter().any(|t| t == tag) && car_allowed(v, area))).collect();
        if locos.is_empty() || groups.is_empty() {
            return self.count("train: no locomotive or no car allowed here");
        }
        let (tag, lo, hi) = groups[(chance(key, 11) * groups.len() as f32) as usize % groups.len()];
        let n = lo + ((chance(key, 12) * (hi - lo + 1) as f32) as usize).min(hi - lo);
        let cars: Vec<&Vehicle> = car_all.iter().filter(|v| v.tags.iter().any(|t| t == tag) && car_allowed(v, area)).collect();
        let loco = locos[(chance(key, 13) * locos.len() as f32) as usize % locos.len()];
        // Units front to back: the locomotive, then each car with its `slave_trailer`.
        let mut units: Vec<&Vehicle> = vec![loco];
        for k in 0..n {
            let car = cars[(chance(key, 20 + k as u64) * cars.len() as f32) as usize % cars.len()];
            units.push(car);
            if let Some(slave) = car.slave.as_deref().and_then(|name| car_all.iter().find(|v| v.tags.last().is_some_and(|t| t == name))) {
                units.push(slave);
            }
        }
        let mut lengths = Vec::new();
        for v in &units {
            if (self.sizes)(&v.chassis).is_none() {
                return self.count("train: model not in the cooked store, left out");
            }
            let Some(e) = self.reg.ends(self.vfs, &v.chassis) else { return self.count("train: model does not read") };
            lengths.push(e);
        }
        let total: f64 = lengths.iter().map(|(f, r)| f64::from(r - f) + COUPLER_GAP_M).sum();
        let track = track_to(lanes, i, s, total);
        if track.length() < total * 0.5 {
            return self.count("train: not enough track behind the head");
        }
        if std::env::var_os("WTS_TRAIN_DEBUG").is_some() {
            eprintln!("train: lane {i} {} at s {s:.1} head {:?} consist {} track {:.0} m of {total:.0} m", lanes[i].lane_type, lanes[i].at(s).0, units.iter().map(|v| v.tags.last().cloned().unwrap_or_default()).collect::<Vec<_>>().join(" + "), track.length());
        }
        let mut back = 0.0;
        for (v, (front, rear)) in units.iter().zip(&lengths) {
            let len = f64::from(rear - front);
            // The unit's body spans [back, back + len] behind the head; its model origin is at 0 in z.
            let (head, tail) = (track.back_from_end(back), track.back_from_end(back + len));
            back += len + COUPLER_GAP_M;
            let dir = (head - tail).normalize_or_zero();
            if dir == DVec3::ZERO {
                continue;
            }
            let zax = (-dir).as_vec3();
            let xax = Vec3::Y.cross(zax).normalize_or_zero();
            let yax = zax.cross(xax);
            let rot = Mat3::from_cols(xax, yax, zax);
            // The model's front is at `front` (negative z), so the origin sits `-front` behind the head end.
            let origin = head + dir * f64::from(*front);
            let m = self.reg.model(self.vfs, &v.chassis);
            self.vehicle(v, &m, origin, rot, Vec::new());
        }
        self.count("train placed");
    }

    /// Trains of one sector: the forced one (`WTS_FORCE_TRAIN`), and depot trains in company areas.
    pub(super) fn trains(&mut self, map: &Loaded, holds: &dyn Fn([f64; 3]) -> bool) {
        let forced: Option<(f64, f64)> = std::env::var("WTS_FORCE_TRAIN").ok().and_then(|v| {
            let mut it = v.split(',').filter_map(|p| p.trim().parse::<f64>().ok());
            Some((it.next()?, it.next()?))
        });
        let wants_all = std::env::var_os("WTS_NO_TRAINS").is_none();
        if !wants_all || (forced.is_none() && self.zones.iter().all(|z| !z.tags.iter().any(|t| t == "company"))) {
            return;
        }
        let lanes: Vec<RailLane> = rail_lanes(self.defs, map).into_iter().filter(|l| l.kind == Kind::Cargo).collect();
        if lanes.is_empty() {
            return;
        }
        if let Some((x, z)) = forced
            && let Some((i, s, d)) = nearest(&lanes, x, z)
            && d < 30.0
        {
            let at = lanes[i].at(s).0;
            if holds(at.to_array()) {
                let area = super::zone_tags(&self.zones, at.x, at.z);
                self.stand_consist(&lanes, i, s, &area, at.to_array());
            }
        }
        // One consist per company area at most, rolled once at the area's first node.
        let areas: Vec<usize> = (0..self.zones.len()).filter(|k| self.zones[*k].tags.iter().any(|t| t == "company")).collect();
        for k in areas {
            let (poly, range) = (self.zones[k].poly.clone(), self.zones[k].range);
            let center = [poly.iter().map(|p| p[0]).sum::<f64>() / poly.len() as f64, 0.0, poly.iter().map(|p| p[1]).sum::<f64>() / poly.len() as f64];
            if !holds(center) || chance(center, 30) >= DEPOT_FREQUENCY {
                continue;
            }
            let inside: Vec<usize> = lanes.iter().enumerate().filter(|(_, l)| l.points.first().is_some_and(|p| !super::zone_tags(std::slice::from_ref(&super::Zone { poly: poly.clone(), range, tags: vec!["x".into()] }), p.x, p.z).is_empty())).map(|(i, _)| i).collect();
            if inside.is_empty() {
                continue;
            }
            let i = inside[(chance(center, 31) * inside.len() as f32) as usize % inside.len()];
            let s = lanes[i].length * f64::from(0.5 + 0.5 * chance(center, 32));
            let area = super::zone_tags(&self.zones, center[0], center[2]);
            self.stand_consist(&lanes, i, s, &area, center);
        }
    }
}

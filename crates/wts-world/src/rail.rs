//! Rail lanes: where trains can run.
//!
//! Stock trains are ordinary AI traffic on lanes whose type starts `traffic_lane.rail` (see
//! `docs/world-content.md`, "Trains"). In the shipped maps those lanes belong to `Road` items whose
//! look (`def/world/road_look*.sii`, `lanes_left[]` / `lanes_right[]`) names a rail lane type; prefabs
//! carry only tram curves. The lane layout is the navigation graph's (`wts_nav::build::road_lanes`).

use glam::DVec3;
use wts_formats::defs::WorldDefs;
use wts_formats::map::items::ItemData;
use wts_formats::map::kdop::node_position;

use crate::map::Loaded;

/// What a rail lane carries, from its type name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `traffic_lane.rail.train.cargo` and its low-density variants.
    Cargo,
    /// `traffic_lane.rail.train.passenger`.
    Passenger,
    /// `traffic_lane.rail.train_wire...` (electric lines).
    Wire,
    /// Trams, metro and anything else on rails: not a train.
    Other,
}

impl Kind {
    pub fn of(lane_type: &str) -> Option<Kind> {
        let rest = lane_type.strip_prefix("traffic_lane.rail")?;
        Some(if rest.starts_with(".train_wire") {
            Kind::Wire
        } else if rest.starts_with(".train.passenger") {
            Kind::Passenger
        } else if rest.starts_with(".train") {
            Kind::Cargo
        } else {
            Kind::Other
        })
    }
}

/// One rail lane of a road, in the direction trains run on it.
pub struct RailLane {
    /// The road item.
    pub item: u64,
    pub lane_type: String,
    pub kind: Kind,
    pub points: Vec<DVec3>,
    pub length: f64,
}

impl RailLane {
    /// Point and unit direction at `s` meters from the start (clamped to the lane).
    pub fn at(&self, s: f64) -> (DVec3, DVec3) {
        let mut left = s.max(0.0);
        let last = self.points.len().saturating_sub(2);
        for (i, w) in self.points.windows(2).enumerate() {
            let seg = w[1] - w[0];
            let l = seg.length();
            if left <= l || i == last {
                let d = if l > 1e-9 { seg / l } else { DVec3::NEG_Z };
                return (w[0] + d * left.min(l), d);
            }
            left -= l;
        }
        (
            self.points.first().copied().unwrap_or_default(),
            DVec3::NEG_Z,
        )
    }
}

/// Header flag of a road item: left-hand traffic.
const ROAD_LEFT_HAND: u32 = 1 << 15;

/// Every train lane of the roads in `map` (trams and other rails left out).
pub fn rail_lanes(defs: &WorldDefs, map: &Loaded) -> Vec<RailLane> {
    let mut out = Vec::new();
    for item in &map.items {
        let ItemData::Road(r) = &item.data else {
            continue;
        };
        let Some(look) = defs.road_looks.get(&r.road_look.to_string()) else {
            continue;
        };
        if !look
            .all("lanes_left")
            .chain(look.all("lanes_right"))
            .any(|l| Kind::of(l).is_some_and(|k| k != Kind::Other))
        {
            continue;
        }
        let (Some(a), Some(b)) = (map.node(r.node0_uid), map.node(r.node1_uid)) else {
            continue;
        };
        let lanes = wts_nav::build::road_lanes(
            look,
            item.header.flags & ROAD_LEFT_HAND != 0,
            (node_position(a), a.rotation),
            (node_position(b), b.rotation),
        );
        for l in lanes {
            let Some(kind) = Kind::of(&l.lane_type).filter(|k| *k != Kind::Other) else {
                continue;
            };
            let points: Vec<DVec3> = l.points.iter().map(|p| DVec3::from_array(*p)).collect();
            let length = points.windows(2).map(|w| (w[1] - w[0]).length()).sum();
            out.push(RailLane {
                item: item.header.uid,
                lane_type: l.lane_type,
                kind,
                points,
                length,
            });
        }
    }
    out
}

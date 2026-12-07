//! Road-side models of a Road item: delineator posts and the like (spec `world-content-2.md` section 9).
//!
//! Each Road item stores, per side (right first, then left), two `RoadModel` entries: a `sign.sii` unit token, a lateral
//! `offset` and a `distance` (spacing along the road), all in hundredths of a meter (`docs/formats/map-sectors.md`,
//! side struct). A post is set down every `distance` meters along the item. An entry with an empty token, or no spacing,
//! means none.
//!
//! The lateral frame is the railings' frame (`build.rs` `bend_railing`): `road_offset` of the look plus the entry's
//! offset, out from the center line, to the right on the right side and to the left on the left side.
//!
//! OPEN (spec 9, `Not decoded`): where the first post of an item stands along it, whether `offset` is counted from the
//! center line (placeholder: center line, as railings do) or from the road edge, and the post's yaw (placeholder: along the road). Replace them when RE answers.

use glam::{DQuat, Vec3};
use wts_formats::defs::WorldDefs;
use wts_formats::map::files::DataPayload;
use wts_formats::map::kdop::node_position;
use wts_formats::map::{ItemData, Node};

use crate::bent::CurveRec;
use crate::build::{Instance, ModelWant, Region, basis};
use crate::map::Loaded;

/// PLACEHOLDER (open question): the first post stands at this fraction of `distance` from the item's start. 0 puts one
/// at the start node; the end node's post belongs to the next item.
const FIRST_POST: f64 = 0.0;
/// Most posts one side entry may set down on one item (a corrupt spacing must not flood a sector).
const MAX_POSTS: usize = 4000;

/// Posts of every Road item of `map` whose posts fall inside `area`; how many were placed is `wants.len()` growth.
pub(crate) fn collect(defs: &WorldDefs, map: &Loaded, area: &Region, wants: &mut Vec<ModelWant>) -> usize {
    let before = wants.len();
    for item in &map.items {
        let ItemData::Road(r) = &item.data else { continue };
        let Some(DataPayload::Road(d)) = map.data.get(&item.header.uid) else { continue };
        let (Some(a), Some(b)) = (map.node(r.node0_uid), map.node(r.node1_uid)) else { continue };
        if !area.near_curve(node_position(a), node_position(b)) && !area.holds_curve(node_position(a), node_position(b)) {
            continue;
        }
        let road_offset = defs.road_looks.get(&r.road_look.to_string()).and_then(|l| l.get("road_offset")).and_then(|o| o.trim().parse::<f64>().ok()).unwrap_or(0.0);
        for (sign, side) in [(1.0, &d.right), (-1.0, &d.left)] {
            for m in &side.models {
                let spacing = m.distance.to_f64();
                if m.model.0 == 0 || spacing < 1.0 {
                    continue;
                }
                let Some(unit) = defs.signs.get(&m.model.to_string()) else { continue };
                let Some(pmd) = unit.get("model_desc") else { continue };
                let look = unit.get("look_name").map_or(0, wts_formats::token);
                lay(a, b, f64::from(r.length), spacing, sign * (road_offset + m.offset.to_f64()), pmd, look, area, wants);
            }
        }
    }
    wants.len() - before
}

/// Posts along one item at lateral distance `lateral` (right positive).
#[allow(clippy::too_many_arguments)]
fn lay(a: &Node, b: &Node, length: f64, spacing: f64, lateral: f64, pmd: &str, look: u64, area: &Region, wants: &mut Vec<ModelWant>) {
    let curve = CurveRec::from_nodes(a, b).with_node_roll(a, b);
    // Arc length by 1 m chords, so a post at `s` meters is at the curve parameter that has covered `s`.
    let steps = (length.ceil() as usize).clamp(2, 20000);
    let mut table = Vec::with_capacity(steps + 1);
    let mut prev = curve.at(0.0).0;
    let mut sum = 0.0;
    table.push((0.0, 0.0));
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let p = curve.at(t).0;
        sum += p.distance(prev);
        prev = p;
        table.push((sum, t));
    }
    let mut s = FIRST_POST * spacing;
    let mut n = 0;
    while s < sum - 1e-6 && n < MAX_POSTS {
        let i = table.partition_point(|e| e.0 < s).clamp(1, steps);
        let ((s0, t0), (s1, t1)) = (table[i - 1], table[i]);
        let t = if s1 > s0 { t0 + (t1 - t0) * (s - s0) / (s1 - s0) } else { t0 };
        let (p, right, _up, fwd) = curve.frame_road(t);
        let pos = p + right * lateral;
        s += spacing;
        n += 1;
        if !area.holds(pos.to_array()) {
            continue;
        }
        // PLACEHOLDER (open question): the post's yaw is along the road.
        let rot = DQuat::from_rotation_y(fwd.x.atan2(fwd.z));
        wants.push(ModelWant { pmd: pmd.to_string(), look, variant: 0, parts: Vec::new(), tints: Vec::new(), hide: Vec::new(), instance: Instance { position: pos.to_array(), basis: basis(rot.as_quat(), Vec3::ONE) } });
    }
}

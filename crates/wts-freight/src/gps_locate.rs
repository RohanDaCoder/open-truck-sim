//! Where the truck is on the GPS route's entries (spec `gps-complete.md` 7.3, 7.8 steps 1-6): the truck's graph
//! location, the state and item matches, the position test, the full locate and the off-route test.
//!
//! The app fills a [`TruckIn`] each update from the lane graph (the item and lane under the truck); everything
//! else is read from the GPS graph. Places where the lane graph cannot say what the map's navigation data says
//! are marked "equivalent" below.

use wts_nav::gps::shown::{DIRECTION_SPEED, DROP_M, Entry, MATCH_AHEAD, MATCH_BEHIND};
use wts_nav::gps::{GpsGraph, NONE, ikind, vehicle};

use crate::route::curve_t;

/// Half-size of the box of the nearest graph node (7.8 step 3).
pub const NEAR_BOX_M: f64 = 200.0;

/// The lane under the truck, in its traffic direction: its end point and the tangent at the truck.
/// Equivalent of the prefab navigation curve (and of the road side test): the lane graph's prefab curves and
/// road lanes are the same paths as the map's navigation curves and lanes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Lane {
    pub end: [f64; 3],
    pub tangent: [f64; 3],
}

/// The map item under the truck (uid, road or prefab) and its lane, when the app found one.
#[derive(Clone, Copy, Debug, Default)]
pub struct Under {
    pub uid: u64,
    pub prefab: bool,
    pub lane: Option<Lane>,
}

/// What the app reads from the truck and the lane graph each update.
#[derive(Clone, Copy, Debug, Default)]
pub struct TruckIn {
    pub pos: [f64; 3],
    /// Unit heading in the world.
    pub heading: [f64; 3],
    /// Signed speed along the heading (m/s).
    pub speed: f64,
    pub under: Option<Under>,
}

/// The truck's graph location (7.8 step 3): a graph node with a direction (`None` = any). A prefab's internal
/// navigation node is its vnode in the GPS graph, direction 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loc {
    Node { node: u32, dir: Option<u8> },
    None,
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| a[k] * b[k]).sum()
}

/// The uid of the item a node leads to in `dir` (7.8 step 2b): forward item for direction 0, else backward; a
/// vnode has its prefab.
fn node_item(gps: &GpsGraph, node: u32, dir: Option<u8>) -> u64 {
    let n = &gps.nodes[node as usize];
    if n.vnode != u16::MAX {
        n.uid
    } else if dir == Some(0) {
        n.fwd
    } else {
        n.back
    }
}

/// The road end whose traffic the truck is in (7.8 step 2c): with a lane under the truck on this road, the end that
/// lane runs to; else (equivalent) the side of the road the truck is on, right-hand traffic: the right of the
/// curve runs to its second node. Roads with lanes on one side only, mirrored roads and left-hand traffic are
/// not in the GPS graph's data, so none of those flips is made.
fn road_toward(gps: &GpsGraph, item: u32, t: &TruckIn) -> Option<u32> {
    let it = gps.items.get(item as usize)?;
    if let Some(Under {
        uid, lane: Some(l), ..
    }) = t.under
        && uid == it.uid
    {
        let (a, b) = (gps.node_pos(it.node0), gps.node_pos(it.node1));
        return Some(if dist(a, l.end) <= dist(b, l.end) {
            it.node0
        } else {
            it.node1
        });
    }
    let c = gps.road_curve(item)?;
    let s = curve_t(&c, t.pos);
    let at = |s: f64| {
        let u = 1.0 - s;
        let w = [u * u * u, 3.0 * u * u * s, 3.0 * u * s * s, s * s * s];
        (0..3)
            .map(|i| (0..4).map(|k| w[k] * c[k][i]).sum::<f64>())
            .collect::<Vec<_>>()
    };
    let (p, q) = (at(s), at((s + 1e-3).min(1.0)));
    let (d, r) = (
        [q[0] - p[0], q[2] - p[2]],
        [t.pos[0] - p[0], t.pos[2] - p[2]],
    );
    let d = if d[0] == 0.0 && d[1] == 0.0 {
        let p2 = at((s - 1e-3).max(0.0));
        [p[0] - p2[0], p[2] - p2[2]]
    } else {
        d
    };
    let right = [-d[1], d[0]];
    Some(if r[0] * right[0] + r[1] * right[1] > 0.0 {
        it.node1
    } else {
        it.node0
    })
}

/// 7.8 step 2c: a road is tested (every road: the graph does not say which have lanes); any other item passes.
fn position_ok(gps: &GpsGraph, entry: &Entry, item_uid: u64, t: &TruckIn) -> bool {
    let Some(item) = gps.item_by_uid(item_uid) else {
        return true;
    };
    if gps.items[item as usize].kind != ikind::ROAD {
        return true;
    }
    road_toward(gps, item, t).is_none_or(|n| n == GpsGraph::node_of(entry.state))
}

/// Direction of a map node for a location on `item_uid` (7.8 step 3): 1 when the node has no forward item or its
/// forward item is this one, else 0.
fn dir_for(gps: &GpsGraph, node: u32, item_uid: u64) -> u8 {
    let n = &gps.nodes[node as usize];
    u8::from(n.fwd == 0 || n.fwd == item_uid)
}

/// The truck's graph location (7.8 step 3).
pub fn locate(gps: &GpsGraph, t: &TruckIn) -> Loc {
    let mut pos = t.pos;
    if let Some(u) = t.under {
        let item = gps.item_by_uid(u.uid);
        if let Some(item) = item {
            let kind = gps.items[item as usize].kind;
            if !u.prefab && kind == ikind::ROAD {
                if let Some(node) = road_toward(gps, item, t) {
                    let dir = u8::from(gps.nodes[node as usize].fwd == u.uid);
                    return Loc::Node {
                        node,
                        dir: Some(dir),
                    };
                }
            } else if kind == ikind::PREFAB {
                // The nav curve under the truck: our single lane stands for the curve's group choice.
                if let Some(l) = u.lane {
                    let aligned = dot(l.tangent, t.heading);
                    let with = aligned >= 0.0;
                    let ok = if t.speed > DIRECTION_SPEED {
                        with
                    } else if t.speed < -DIRECTION_SPEED {
                        !with
                    } else {
                        true
                    };
                    if ok {
                        let near = gps.item_nodes(item).iter().copied().min_by(|&a, &b| {
                            dist(gps.node_pos(a), l.end).total_cmp(&dist(gps.node_pos(b), l.end))
                        });
                        if let Some(node) = near {
                            let n = &gps.nodes[node as usize];
                            let dir = if n.vnode != u16::MAX {
                                0
                            } else {
                                dir_for(gps, node, u.uid)
                            };
                            return Loc::Node {
                                node,
                                dir: Some(dir),
                            };
                        }
                    }
                }
                // Fallback position: the prefab's exit point nearest the truck, else its map node with items on
                // both sides nearest the truck, else the truck.
                let exit = gps.exits.get(&u.uid).and_then(|v| {
                    v.iter()
                        .copied()
                        .min_by(|a, b| dist(*a, t.pos).total_cmp(&dist(*b, t.pos)))
                });
                let both = || {
                    gps.item_nodes(item)
                        .iter()
                        .map(|&n| &gps.nodes[n as usize])
                        .filter(|n| n.vnode == u16::MAX && n.fwd != 0 && n.back != 0)
                        .map(|n| n.pos)
                        .min_by(|a, b| dist(*a, t.pos).total_cmp(&dist(*b, t.pos)))
                };
                if let Some(p) = exit.or_else(both) {
                    pos = p;
                }
            }
        }
    }
    // Equivalent: no item under the truck uses the truck position with the 200 m box (the ferry, company-zone and
    // marker-item cases of the spec are not in this data).
    gps.nearest_map_node(pos, NEAR_BOX_M, vehicle::TRUCK)
        .map_or(Loc::None, |node| Loc::Node { node, dir: None })
}

fn dir_matches(state: u32, dir: Option<u8>) -> bool {
    dir.is_none_or(|d| u32::from(d) == state & 1)
}

/// 7.8 step 2: the state match, then the item match, from `cur`. `None` when both miss or the rematch gives up.
pub fn rematch(
    gps: &GpsGraph,
    entries: &[Entry],
    cur: usize,
    loc: Loc,
    t: &TruckIn,
) -> Option<usize> {
    let n = entries.len();
    if n == 0 || cur >= n {
        return None;
    }
    let ahead = || {
        (cur..(cur + MATCH_AHEAD + 1).min(n)).chain((cur.saturating_sub(MATCH_BEHIND)..cur).rev())
    };
    let under_uid = t.under.map_or(0, |u| u.uid);
    let item = match loc {
        Loc::Node { node, dir } => {
            if let Some(k) = ahead().find(|&k| {
                GpsGraph::node_of(entries[k].state) == node && dir_matches(entries[k].state, dir)
            }) {
                return Some(k);
            }
            node_item(gps, node, dir)
        }
        Loc::None => under_uid,
    };
    if item == 0 {
        return None;
    }
    let entry_item = |k: usize| {
        node_item(
            gps,
            GpsGraph::node_of(entries[k].state),
            Some((entries[k].state & 1) as u8),
        )
    };
    let ok = |k: usize| entry_item(k) == item && position_ok(gps, &entries[k], item, t);
    if ok(cur) {
        return Some(cur);
    }
    ahead().find(|&k| k != cur && ok(k))
}

/// The prefab's navigation nodes reached from `from` over the prefab's own edges, nearest first (breadth first).
fn flood_prefab(gps: &GpsGraph, from: u32, prefab: u64) -> Vec<u32> {
    let mut seen = vec![from];
    let mut i = 0;
    while i < seen.len() {
        let node = seen[i];
        i += 1;
        for s in GpsGraph::states_of(node) {
            for e in gps.edges_from(s) {
                if e.item != NONE && gps.item_uid(e.item) == prefab {
                    let to = GpsGraph::node_of(e.to);
                    if !seen.contains(&to) {
                        seen.push(to);
                    }
                }
            }
        }
    }
    seen.remove(0);
    seen
}

/// 7.8 step 5: the location in the whole route from `front`; the largest entry index of the item's points.
pub fn full_locate(
    gps: &GpsGraph,
    entries: &[Entry],
    front: usize,
    loc: Loc,
    t: &TruckIn,
) -> Option<usize> {
    let range = front.min(entries.len())..entries.len();
    let at = |node: u32, dir: Option<u8>| {
        range.clone().find(|&k| {
            GpsGraph::node_of(entries[k].state) == node && dir_matches(entries[k].state, dir)
        })
    };
    if let Loc::Node { node, dir } = loc {
        if let Some(k) = at(node, dir) {
            return Some(k);
        }
        let nd = &gps.nodes[node as usize];
        if nd.vnode != u16::MAX {
            for m in flood_prefab(gps, node, nd.uid) {
                if (m as usize) < gps.map_nodes {
                    let d = dir_for(gps, m, nd.uid);
                    if let Some(k) = at(m, Some(d)) {
                        return Some(k);
                    }
                }
            }
        }
    }
    let item = gps.item_by_uid(t.under?.uid)?;
    let road = gps.items[item as usize].kind == ikind::ROAD;
    let toward = if road {
        road_toward(gps, item, t)
    } else {
        None
    };
    let mut best: Option<usize> = None;
    for &p in gps.item_nodes(item) {
        if road && toward != Some(p) {
            continue;
        }
        if let Some(k) = at(p, None) {
            best = Some(best.map_or(k, |b| b.max(k)));
        }
    }
    best
}

/// A prefab none of whose nodes links to another item (7.8 step 4).
fn isolated(gps: &GpsGraph, uid: u64) -> bool {
    let Some(item) = gps.item_by_uid(uid) else {
        return false;
    };
    gps.item_nodes(item)
        .iter()
        .map(|&n| &gps.nodes[n as usize])
        .filter(|n| n.vnode == u16::MAX)
        .all(|n| [n.fwd, n.back].iter().all(|&o| o == 0 || o == uid))
}

/// The result of one update: the new current entry (or none) and whether the route is to be dropped and searched
/// again from the truck.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Located {
    pub cur: Option<usize>,
    pub drop: bool,
}

/// One update (7.8 steps 2-5, off-route test of 7.3): `plan_item` is the prefab the route was planned on (0 none),
/// `front` the first entry of the list.
pub fn update(
    gps: &GpsGraph,
    entries: &[Entry],
    cur: Option<usize>,
    front: usize,
    plan_item: u64,
    t: &TruckIn,
) -> Located {
    let Some(under) = t.under else {
        // 7.8 step 4: no current map item keeps the route; the match still runs for the location.
        let loc = locate(gps, t);
        let hit = cur
            .and_then(|c| rematch(gps, entries, c, loc, t))
            .or_else(|| full_locate(gps, entries, front, loc, t));
        return Located {
            cur: hit.or(cur),
            drop: false,
        };
    };
    let first = entries.get(front).map_or(t.pos, |e| e.pos);
    if under.prefab
        && isolated(gps, under.uid)
        && under.uid != plan_item
        && dist(t.pos, first).powi(2) > DROP_M * DROP_M
    {
        return Located { cur, drop: true };
    }
    let loc = locate(gps, t);
    let hit = cur
        .and_then(|c| rematch(gps, entries, c, loc, t))
        .or_else(|| full_locate(gps, entries, front, loc, t));
    if hit.is_none() && under.prefab && under.uid == plan_item {
        // 7.3 planning-item exemption: on route before the match. Equivalent: the current entry stays.
        return Located { cur, drop: false };
    }
    Located {
        cur: hit,
        drop: hit.is_none(),
    }
}

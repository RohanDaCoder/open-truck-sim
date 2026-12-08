//! Graph build (spec `gps-complete.md` section 2).
//!
//! Items in: kept roads and prefabs (hidden or secret items are dropped before anything is made, 2.1),
//! ferries. Nodes: the map nodes of kept items, one vnode per prefab nav node that is a curve end (not a
//! control node), one node per ferry item. States: 2 per node. Edges: per road direction that has lanes,
//! per prefab nav-node connection, land ↔ ferry, ferry ↔ ferry, and the U-turn of every map node.

use std::collections::HashMap;

use anyhow::Result;
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;

use super::cost::{self, Params, flag};
use super::length;
use super::load::{self, Defs};
use super::{GEdge, GItem, GNode, GpsGraph, NONE, ekind, ikind};
use crate::build::{self as raw_build, FORWARD, P3, Raw, add, norm, q64, qmul, qrot, sub};

/// Road header flags: secret (bit 16), hidden on the UI map (bit 25), city (bit 23), left-hand (bit 15).
pub const ROAD_SECRET: u32 = 1 << 16;
pub const ROAD_HIDDEN: u32 = 1 << 25;
pub const ROAD_CITY: u32 = 1 << 23;
pub const ROAD_LEFT_HAND: u32 = 1 << 15;
/// Road flag word: GPS avoid (bit 28).
pub const ROAD_GPS_AVOID: u32 = 1 << 28;
/// Prefab header flags: roundabout (3), secret (5), hidden (17), lights count (19), city (20), sides swapped (22).
pub const PREFAB_ROUNDABOUT: u32 = 1 << 3;
pub const PREFAB_SECRET: u32 = 1 << 5;
pub const PREFAB_HIDDEN: u32 = 1 << 17;
pub const PREFAB_LIGHTS: u32 = 1 << 19;
pub const PREFAB_CITY: u32 = 1 << 20;
pub const PREFAB_SWAP_SIDES: u32 = 1 << 22;
/// Nav curve flags: right and left blinker (PNCF, SCS Blender Tools).
pub const CURVE_RIGHT_BLINKER: u32 = 0x08;
pub const CURVE_LEFT_BLINKER: u32 = 0x10;

/// Direction of a state: leaving the node along its forward item (0) or its backward item (1).
pub const FWD: u32 = 0;
pub const BACK: u32 = 1;

/// Position rounded to the 1/256 m grid, half away from zero (2.2).
pub fn fixed(p: P3) -> P3 {
    p.map(|c| (c * 256.0).round() / 256.0)
}

/// Road kept (2.1).
pub fn road_kept(hflags: u32) -> bool {
    hflags & (ROAD_SECRET | ROAD_HIDDEN) == 0
}
/// Prefab kept (2.1).
pub fn prefab_kept(hflags: u32) -> bool {
    hflags & (PREFAB_SECRET | PREFAB_HIDDEN) == 0
}

/// The "closed to" mask of a node side (route-advisor 12.1): bits 5-7 leaving along the forward item,
/// 28-30 along the backward item.
pub fn closed_mask(node_flags: u32, dir: u32) -> u8 {
    (if dir == FWD { node_flags >> 5 } else { node_flags >> 28 } & 7) as u8
}

/// The country byte of a node side: byte 1 forward, byte 2 backward.
pub fn country(node_flags: u32, dir: u32) -> u8 {
    (if dir == FWD { node_flags >> 8 } else { node_flags >> 16 }) as u8
}

/// The four event flags of a prefab connection: OR over the curves of its chain (route-advisor 12.3).
pub fn chain_events(curves: &[load::Curve], chain: &[u16], prefab_flags: u32) -> u32 {
    let mut f = 0;
    for &c in chain {
        let Some(c) = curves.get(usize::from(c)) else { continue };
        if prefab_flags & PREFAB_LIGHTS != 0 && c.semaphore != -1 {
            f |= flag::SEMAPHORE;
        }
        if c.stop {
            f |= flag::STOP;
        }
        let swap = prefab_flags & PREFAB_SWAP_SIDES != 0;
        if c.flags & CURVE_RIGHT_BLINKER != 0 {
            f |= if swap { flag::OPP_TURN } else { flag::OWN_TURN };
        }
        if c.flags & CURVE_LEFT_BLINKER != 0 {
            f |= if swap { flag::OWN_TURN } else { flag::OPP_TURN };
        }
    }
    f
}

/// The world transform of a prefab item: its first map node carries the descriptor's origin node
/// (as `wts-world` places the prefab model). Returns (rotation, translation).
pub fn placement(origin: ([f32; 3], [f32; 3]), node_pos: P3, node_rot: [f32; 4]) -> ([f64; 4], P3) {
    let dir = origin.1.map(f64::from);
    let yaw = (-dir[0]).atan2(-dir[2]);
    let rot = qmul(q64(node_rot), [(-yaw * 0.5).cos(), 0.0, (-yaw * 0.5).sin(), 0.0]);
    let at = sub(node_pos, qrot(rot, origin.0.map(f64::from)));
    (rot, at)
}

struct Builder<'a> {
    raw: &'a Raw,
    defs: &'a Defs,
    p: Params,
    raw_node: HashMap<u64, u32>,
    /// Raw node index → graph node.
    gnode: Vec<u32>,
    nodes: Vec<GNode>,
    edges: Vec<GEdge>,
    /// Counters for the report.
    side_misses: usize,
}

impl Builder<'_> {
    fn node(&self, g: u32) -> &GNode {
        &self.nodes[g as usize]
    }

    /// Which side of map node `g` item `uid` is on; `fallback` when the node lists it on neither.
    fn side(&mut self, g: u32, uid: u64, fallback: u32) -> u32 {
        let n = &self.nodes[g as usize];
        if n.fwd == uid {
            FWD
        } else if n.back == uid {
            BACK
        } else {
            self.side_misses += 1;
            fallback
        }
    }

    fn chord(&self, a: u32, b: u32) -> f32 {
        norm(sub(self.node(b).pos, self.node(a).pos)) as f32
    }

    fn push(&mut self, e: GEdge) {
        self.edges.push(e);
    }

    fn road(&mut self, item: u32, r: &crate::build::RawRoad) {
        let (Some(&ra), Some(&rb)) = (self.raw_node.get(&r.n0), self.raw_node.get(&r.n1)) else { return };
        let (a, b) = (self.gnode[ra as usize], self.gnode[rb as usize]);
        let Some(look) = self.defs.looks.get(&r.look) else { return };
        let (na, nb) = (&self.raw.nodes[ra as usize], &self.raw.nodes[rb as usize]);
        let s = length::road_length(na.pos, qrot(q64(na.rot), FORWARD), nb.pos, qrot(q64(nb.rot), FORWARD));
        let chord = self.chord(a, b);
        let l = (s as f32).max(chord);
        let tc = self.p.tc(na.flags);
        let slow = na.flags & cost::NODE_SLOW != 0;
        let left_hand = r.hflags & ROAD_LEFT_HAND != 0;
        for forward in [true, false] {
            // route-advisor 1.3: lanes_right run first node → second in right-hand traffic.
            let right = forward != left_hand;
            let lanes = side_lanes(look, if right { r.rvar } else { r.lvar }, right);
            if lanes.is_empty() {
                continue;
            }
            let (from, to) = if forward { (a, b) } else { (b, a) };
            let d_from = self.side(from, r.uid, if forward { FWD } else { BACK });
            let d_to_item = self.side(to, r.uid, if forward { BACK } else { FWD });
            let (ff, tf) = (self.node(from).flags, self.node(to).flags);
            let mut flags = 0;
            if slow {
                flags |= flag::SLOW;
                if (ff | tf) & cost::NODE_CITY != 0 || r.hflags & ROAD_CITY != 0 {
                    flags |= flag::CITY;
                }
            }
            if lanes.len() < 2 {
                flags |= flag::NARROW;
            }
            if r.rflags & ROAD_GPS_AVOID != 0 {
                flags |= flag::GPS_AVOID;
            }
            let class = self.defs.classes.get(&lanes[0]).cloned();
            let ctry = country(ff, d_from);
            let city = flags & flag::CITY != 0;
            let v0 = match &class {
                Some(c) => {
                    flags |= flag::KNOWN_CLASS;
                    cost::base_speed(true, self.defs.limits.limit(ctry, c, city), None, self.p.v_fast)
                }
                None => cost::base_speed(false, None, self.defs.limits.lowest(ctry, city), self.p.v_fast),
            };
            let g = cost::ground(&self.p, l, tc, v0, flags);
            let dist = tc * s as f32;
            self.push(GEdge {
                from: from * 2 + d_from,
                to: to * 2 + (1 - d_to_item),
                item,
                kind: ekind::ROAD,
                flags,
                closed: closed_mask(ff, d_from),
                class: class_code(class.as_deref()),
                country: ctry,
                tc,
                s: s as f32,
                l,
                cost: g.cost,
                t: g.t,
                dist: f64::from(dist),
                time: f64::from(cost::entry_time(&self.p, dist, v0, flags)),
                ferry: false,
            });
        }
    }

    fn prefab(&mut self, item: u32, pi: usize, first_vnode: u32) {
        let p = &self.raw.prefabs[pi];
        let Some(def) = self.defs.prefabs.get(&p.model) else { return };
        let n = def.nodes.len();
        if n == 0 || p.nodes.is_empty() {
            return;
        }
        let origin = usize::from(p.origin) % n;
        let map_node = |desc: usize| -> u32 {
            let slot = (desc + n - origin) % n;
            p.nodes.get(slot).and_then(|u| self.raw_node.get(u)).map_or(NONE, |&r| self.gnode[r as usize])
        };
        // The graph node of each nav index: a map node for a control node, else a vnode.
        let mut vcount = 0;
        let gn: Vec<u32> = def
            .nav
            .iter()
            .map(|nn| {
                if nn.kind == 0 {
                    map_node(usize::from(nn.index))
                } else {
                    vcount += 1;
                    first_vnode + vcount - 1
                }
            })
            .collect();
        let node0 = p.nodes.first().and_then(|u| self.raw_node.get(u)).map(|&r| r as usize);
        let Some(node0) = node0 else { return };
        let n0flags = self.raw.nodes[node0].flags;
        let n0g = self.gnode[node0];
        let tc = self.p.tc(n0flags);
        let slow = n0flags & cost::NODE_SLOW != 0;
        let n0side = if n0g == NONE { FWD } else { self.side(n0g, p.uid, FWD) };
        let ctry0 = country(n0flags, n0side);
        let closed0 = closed_mask(n0flags, n0side);
        for (a, nn) in def.nav.iter().enumerate() {
            let ga = gn[a];
            if ga == NONE {
                continue;
            }
            let mut seen: Vec<u16> = Vec::new();
            for c in &nn.connections {
                if seen.contains(&c.to) {
                    continue;
                }
                seen.push(c.to);
                let Some(&gb) = gn.get(usize::from(c.to)) else { continue };
                if gb == NONE {
                    continue;
                }
                // The shortest of the connections listed for this pair; file order wins ties (12.2).
                let best = nn.connections.iter().filter(|x| x.to == c.to).fold(c, |m, x| if x.length < m.length { x } else { m });
                let a_map = def.nav[a].kind == 0;
                let b_map = def.nav[usize::from(c.to)].kind == 0;
                let d_from = if a_map { self.side(ga, p.uid, FWD) } else { FWD };
                let d_to = if b_map { 1 - self.side(gb, p.uid, FWD) } else { FWD };
                let (ff, tf) = (if a_map { self.node(ga).flags } else { 0 }, if b_map { self.node(gb).flags } else { 0 });
                let mut flags = chain_events(&def.curves, &best.curves, p.hflags);
                if slow {
                    flags |= flag::SLOW;
                    if (ff | tf) & cost::NODE_CITY != 0 || p.hflags & PREFAB_CITY != 0 {
                        flags |= flag::CITY;
                    }
                }
                if p.hflags & PREFAB_ROUNDABOUT != 0 {
                    flags |= flag::ROUNDABOUT;
                }
                if def.avoid {
                    flags |= flag::GPS_AVOID;
                }
                if def.special && !def.avoid {
                    flags |= flag::SPECIAL;
                }
                let s = best.length;
                let l = s.max(self.chord(ga, gb));
                let closed = if a_map { closed_mask(ff, d_from) } else { closed0 };
                let ctry = ctry0;
                let v0 = cost::base_speed(false, None, self.defs.limits.lowest(ctry, flags & flag::CITY != 0), self.p.v_fast);
                let g = cost::ground(&self.p, l, tc, v0, flags);
                let dist = tc * s;
                self.push(GEdge {
                    from: ga * 2 + d_from,
                    to: gb * 2 + d_to,
                    item,
                    kind: ekind::PREFAB,
                    flags,
                    closed,
                    class: CLASS_UNKNOWN,
                    country: ctry,
                    tc,
                    s,
                    l,
                    cost: g.cost,
                    t: g.t,
                    dist: f64::from(dist),
                    time: f64::from(cost::entry_time(&self.p, dist, v0, flags)),
                    ferry: false,
                });
            }
        }
    }
}

/// Speed class codes of [`GEdge::class`].
pub const CLASS_UNKNOWN: u8 = 0xff;
pub fn class_code(class: Option<&str>) -> u8 {
    match class {
        Some("freeway") => 0,
        Some("local_road") => 2,
        Some("divided_road") => 4,
        Some("rail_train") => 5,
        Some("rail_tram") => 6,
        Some(_) => 7,
        None => CLASS_UNKNOWN,
    }
}

/// Builds the graph.
pub fn build(vfs: &Vfs, jobs: &Jobs) -> Result<GpsGraph> {
    wts_trace::zone!("gps build");
    let map = raw_build::map_name(vfs)?;
    let raw = raw_build::load_raw(vfs, jobs, &map)?;
    let mut models: Vec<u64> = raw.prefabs.iter().filter(|p| prefab_kept(p.hflags)).map(|p| p.model).collect();
    models.sort_unstable();
    models.dedup();
    let defs = load::load(vfs, jobs, &map, &models);
    Ok(build_from(&raw, &defs))
}

/// Builds the graph from loaded items and definitions.
pub(crate) fn build_from(raw: &Raw, defs: &Defs) -> GpsGraph {
    let raw_node: HashMap<u64, u32> = raw.nodes.iter().enumerate().map(|(i, n)| (n.uid, i as u32)).collect();
    let roads: Vec<usize> = (0..raw.roads.len()).filter(|&i| road_kept(raw.roads[i].hflags)).collect();
    let prefabs: Vec<usize> = (0..raw.prefabs.len()).filter(|&i| prefab_kept(raw.prefabs[i].hflags) && defs.prefabs.contains_key(&raw.prefabs[i].model)).collect();
    // Map nodes used by a kept item, in file order.
    let mut used = vec![false; raw.nodes.len()];
    let mut mark = |u: &u64| {
        if let Some(&i) = raw_node.get(u) {
            used[i as usize] = true;
        }
    };
    for &i in &roads {
        mark(&raw.roads[i].n0);
        mark(&raw.roads[i].n1);
    }
    for &i in &prefabs {
        raw.prefabs[i].nodes.iter().for_each(&mut mark);
    }
    let ferries: Vec<usize> = (0..raw.ferries.len()).filter(|&i| raw_node.contains_key(&raw.ferries[i].node)).collect();
    for &i in &ferries {
        mark(&raw.ferries[i].node);
    }
    let mut gnode = vec![NONE; raw.nodes.len()];
    let mut nodes: Vec<GNode> = Vec::new();
    for (i, n) in raw.nodes.iter().enumerate() {
        if used[i] {
            gnode[i] = nodes.len() as u32;
            nodes.push(GNode { pos: n.pos, uid: n.uid, vnode: u16::MAX, flags: n.flags, fwd: n.fwd, back: n.back, rot: n.rot });
        }
    }
    let map_nodes = nodes.len();
    // Vnodes: per kept prefab, its curve-end nav nodes, placed in the world.
    let mut first_vnode = vec![NONE; raw.prefabs.len()];
    for &pi in &prefabs {
        let p = &raw.prefabs[pi];
        let def = &defs.prefabs[&p.model];
        let n = def.nodes.len();
        let Some(&r0) = p.nodes.first().and_then(|u| raw_node.get(u)) else { continue };
        if n == 0 {
            continue;
        }
        let node0 = &raw.nodes[r0 as usize];
        let (rot, at) = placement(def.nodes[usize::from(p.origin) % n], node0.pos, node0.rot);
        first_vnode[pi] = nodes.len() as u32;
        for (vi, nn) in def.nav.iter().enumerate() {
            if nn.kind == 0 {
                continue;
            }
            let end = def.curves.get(usize::from(nn.index)).map_or([0.0; 3], |c| c.end);
            let w = add(at, qrot(rot, end.map(f64::from)));
            // Spec gap: stock vnode positions are f32 values off the 1/256 grid; fixed() matched more edges.
            let pos = fixed(w);
            nodes.push(GNode { pos, uid: p.uid, vnode: vi as u16, flags: 0, fwd: 0, back: 0, rot: [1.0, 0.0, 0.0, 0.0] });
        }
    }
    let mut items: Vec<GItem> = Vec::with_capacity(roads.len() + prefabs.len() + ferries.len());
    let mut b = Builder { raw, defs, p: defs.params, raw_node, gnode, nodes, edges: Vec::new(), side_misses: 0 };
    for &ri in &roads {
        let item = items.len() as u32;
        let r = &raw.roads[ri];
        items.push(GItem { uid: r.uid, kind: ikind::ROAD, raw: ri as u32, node0: b.raw_node.get(&r.n0).map_or(NONE, |&x| b.gnode[x as usize]), node1: b.raw_node.get(&r.n1).map_or(NONE, |&x| b.gnode[x as usize]) });
        b.road(item, r);
    }
    for &pi in &prefabs {
        let item = items.len() as u32;
        let p = &raw.prefabs[pi];
        items.push(GItem { uid: p.uid, kind: ikind::PREFAB, raw: pi as u32, node0: p.nodes.first().and_then(|u| b.raw_node.get(u)).map_or(NONE, |&x| b.gnode[x as usize]), node1: NONE });
        if first_vnode[pi] != NONE {
            b.prefab(item, pi, first_vnode[pi]);
        }
    }
    let first_ferry_item = items.len();
    for &fi in &ferries {
        let f = &raw.ferries[fi];
        let g = b.gnode[b.raw_node[&f.node] as usize];
        items.push(GItem { uid: f.uid, kind: ikind::FERRY, raw: fi as u32, node0: g, node1: NONE });
    }
    super::ferry::add(&mut b.edges, &b.nodes, &items[first_ferry_item..], first_ferry_item as u32, raw, defs, &b.p, &b.raw_node, &b.gnode);
    // U-turn of every map node (2.2 step 1): the last neighbour of each state.
    for g in 0..map_nodes as u32 {
        for d in [FWD, BACK] {
            let t = b.p.turn_back;
            b.edges.push(GEdge { from: g * 2 + d, to: g * 2 + (1 - d), item: NONE, kind: ekind::UTURN, flags: flag::UTURN, closed: 0, class: CLASS_UNKNOWN, country: 0, tc: 0.0, s: 0.0, l: 0.0, cost: t, t: 0.0, dist: 0.0, time: 0.0, ferry: false });
        }
    }
    let Builder { nodes, mut edges, side_misses, p, .. } = b;
    // Stored order: per state, in generation order (stable sort).
    edges.sort_by_key(|e| e.from);
    let states = nodes.len() * 2;
    let mut first = vec![0u32; states + 1];
    for e in &edges {
        first[e.from as usize + 1] += 1;
    }
    for i in 0..states {
        first[i + 1] += first[i];
    }
    let node_by_uid = nodes.iter().enumerate().map(|(i, n)| ((n.uid, n.vnode), i as u32)).collect();
    let mut g = GpsGraph { nodes, edges, first, items, node_by_uid, params: p, map_nodes, side_misses, snap: Default::default(), exits: HashMap::new() };
    g.exits = raw_exits(raw, defs, &g);
    g.snap = super::snap::Index::build(&g);
    g
}

/// Prefab exit points (map points with nav flag 0x400) in world space, per prefab uid.
fn raw_exits(raw: &Raw, defs: &Defs, g: &GpsGraph) -> HashMap<u64, Vec<[f64; 3]>> {
    let raw_node: HashMap<u64, usize> = raw.nodes.iter().enumerate().map(|(i, n)| (n.uid, i)).collect();
    let mut out = HashMap::new();
    for it in g.items.iter().filter(|it| it.kind == ikind::PREFAB) {
        let p = &raw.prefabs[it.raw as usize];
        let Some(def) = defs.prefabs.get(&p.model) else { continue };
        let Some(&r0) = p.nodes.first().and_then(|u| raw_node.get(u)) else { continue };
        if def.exits.is_empty() || def.nodes.is_empty() {
            continue;
        }
        let (rot, at) = placement(def.nodes[usize::from(p.origin) % def.nodes.len()], raw.nodes[r0].pos, raw.nodes[r0].rot);
        out.insert(p.uid, def.exits.iter().map(|e| add(at, qrot(rot, e.map(f64::from)))).collect());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s2_1_hidden_and_secret_items_dropped() {
        assert!(road_kept(0));
        assert!(!road_kept(ROAD_HIDDEN));
        assert!(!road_kept(ROAD_SECRET));
        assert!(prefab_kept(PREFAB_ROUNDABOUT));
        assert!(!prefab_kept(PREFAB_HIDDEN));
        assert!(!prefab_kept(PREFAB_SECRET));
    }

    #[test]
    fn s2_2_positions_fixed_point_half_away_from_zero() {
        assert_eq!(fixed([1.0 / 512.0, -1.0 / 512.0, 0.001]), [1.0 / 256.0, -1.0 / 256.0, 0.0]);
        assert_eq!(fixed([10.5 / 256.0, -10.5 / 256.0, 3.0]), [11.0 / 256.0, -11.0 / 256.0, 3.0]);
    }

    #[test]
    fn s12_3_closed_mask_by_side() {
        let f = 0b001 << 5 | 0b110 << 28;
        assert_eq!(closed_mask(f, FWD), 1);
        assert_eq!(closed_mask(f, BACK), 6);
    }

    #[test]
    fn s12_3_chain_events_or_over_curves() {
        let c = |flags, semaphore, stop| load::Curve { end: [0.0; 3], flags, semaphore, stop };
        let curves = vec![c(CURVE_RIGHT_BLINKER, -1, false), c(0, 2, false), c(CURVE_LEFT_BLINKER, -1, true)];
        assert_eq!(chain_events(&curves, &[0], 0), flag::OWN_TURN);
        assert_eq!(chain_events(&curves, &[1], 0), 0, "semaphore needs prefab bit 19");
        assert_eq!(chain_events(&curves, &[1], PREFAB_LIGHTS), flag::SEMAPHORE);
        assert_eq!(chain_events(&curves, &[0, 1, 2], PREFAB_LIGHTS), flag::OWN_TURN | flag::SEMAPHORE | flag::OPP_TURN | flag::STOP);
        assert_eq!(chain_events(&curves, &[0], PREFAB_SWAP_SIDES), flag::OPP_TURN, "bit 22 swaps the sides");
        assert_eq!(chain_events(&curves, &[2], PREFAB_SWAP_SIDES), flag::OWN_TURN | flag::STOP);
    }

    #[test]
    fn s2_4_country_by_side() {
        let f = 7 << 8 | 9 << 16;
        assert_eq!(country(f, FWD), 7);
        assert_eq!(country(f, BACK), 9);
    }
}

/// A text description of one road or prefab item and its definitions (diagnostics for `wts-nav gps item`).
pub fn describe_item(vfs: &Vfs, jobs: &Jobs, uid: u64) -> Result<String> {
    let map = raw_build::map_name(vfs)?;
    let raw = raw_build::load_raw(vfs, jobs, &map)?;
    let mut out = String::new();
    let node = |u: u64| raw.nodes.iter().find(|n| n.uid == u).map(|n| format!("{u:#x} pos {:?} flags {:#x} fwd {:#x} back {:#x}", n.pos, n.flags, n.fwd, n.back)).unwrap_or_default();
    if let Some(r) = raw.roads.iter().find(|r| r.uid == uid) {
        let defs = load::load(vfs, jobs, &map, &[]);
        let look = defs.looks.get(&r.look);
        out += &format!("road {uid:#x} hflags {:#x} rflags {:#x} look {} lanes {:?}\n", r.hflags, r.rflags, wts_formats::token_text(r.look), look);
        if let Some(l) = look {
            for lane in l.right.iter().chain(&l.left) {
                out += &format!("  lane {lane} class {:?}\n", defs.classes.get(lane));
            }
        }
        out += &format!("  n0 {}\n  n1 {}\n", node(r.n0), node(r.n1));
    }
    if let Some(p) = raw.prefabs.iter().find(|p| p.uid == uid) {
        out += &format!("prefab {uid:#x} hflags {:#x} model {} origin {}\n", p.hflags, wts_formats::token_text(p.model), p.origin);
        for u in &p.nodes {
            out += &format!("  node {}\n", node(*u));
        }
    }
    Ok(out)
}

/// The lanes of one side of a road: the side's lanes variant when the look lists it (`lane_variants[]`,
/// map field `right_lanes_variant` / `left_lanes_variant`), else the look's own list.
pub fn side_lanes(look: &load::LookLanes, variant: u64, right: bool) -> &Vec<String> {
    if variant != 0 {
        if let Some((r, l)) = look.variants.get(&variant) {
            let v = if right { r } else { l };
            if !v.is_empty() {
                return v;
            }
        }
    }
    if right { &look.right } else { &look.left }
}

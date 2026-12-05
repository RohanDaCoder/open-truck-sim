//! The queries traffic runs: nearest lane, a route, and the lane ahead.
//!
//! [`Graph::nearest`] and [`Graph::ahead`] allocate nothing. [`Graph::route`]
//! works in a caller-owned [`RouteScratch`] and allocates only while that
//! scratch grows to the graph's size on its first use.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::build::cell_slot;
use crate::{CELL_SIZE, CELLS, Graph, NONE, SECTOR_SIZE, kind, link};

/// Cost of moving to the neighbor lane, in meters of route. At least the lane
/// width, so the straight-line estimate never overstates what is left.
pub const LANE_CHANGE_COST: f32 = 5.0;
/// Rings of grid cells searched around a position (2 km).
const MAX_RING: i32 = 32;

/// A position on a lane.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub edge: u32,
    /// Distance along the edge.
    pub s: f32,
    /// Distance from the queried position (y scaled by the query's weight).
    pub distance: f32,
    pub position: [f64; 3],
}

/// A point of the lane ahead.
#[derive(Clone, Copy, Debug, Default)]
pub struct LanePoint {
    pub position: [f64; 3],
    pub edge: u32,
    /// Distance from where the look-ahead started.
    pub distance: f32,
}

/// Working memory of [`Graph::route`], reused between calls.
#[derive(Default)]
pub struct RouteScratch {
    cost: Vec<f32>,
    estimate: Vec<f32>,
    parent: Vec<u32>,
    /// `run << 1 | closed`.
    state: Vec<u32>,
    run: u32,
    heap: BinaryHeap<Reverse<u64>>,
}

#[derive(Clone, Copy, Debug)]
pub struct RouteInfo {
    /// Meters driven, lane change costs and ferry crossings included.
    pub length: f64,
    /// Edges taken out of the queue.
    pub expanded: u32,
}

impl Graph {
    #[inline]
    fn cell(&self, gx: i32, gz: i32) -> Option<(u32, u32)> {
        let key = u64::from(gx as u32) << 32 | u64::from(gz as u32);
        let mask = self.cells.len() - 1;
        let mut slot = cell_slot(key, self.cells.len().trailing_zeros());
        loop {
            let c = &self.cells[slot];
            if c.count == 0 {
                return None;
            }
            if c.key == key {
                return Some((c.start, c.count));
            }
            slot = (slot + 1) & mask;
        }
    }

    /// The lane nearest a world position. `y_weight` scales height
    /// differences: 1 picks the right level of a stacked interchange, 0
    /// ignores height (for a position known only on the ground plane).
    pub fn nearest(&self, p: [f64; 3], y_weight: f32) -> Option<Hit> {
        if self.cells.is_empty() {
            return None;
        }
        let gx = (p[0] / CELL_SIZE).floor() as i32;
        let gz = (p[2] / CELL_SIZE).floor() as i32;
        let (fx, fz) = (p[0] - f64::from(gx) * CELL_SIZE, p[2] - f64::from(gz) * CELL_SIZE);
        let border = fx.min(CELL_SIZE - fx).min(fz).min(CELL_SIZE - fz) as f32;
        let mut best = f32::INFINITY;
        let mut found: Option<(usize, f32, i32, i32)> = None;
        for ring in 0..=MAX_RING {
            if ring > 0 {
                let reach = border + (ring - 1) as f32 * CELL_SIZE as f32;
                if best <= reach * reach {
                    break;
                }
            }
            for dz in -ring..=ring {
                let step = if dz.abs() == ring { 1 } else { (2 * ring).max(1) };
                let mut dx = -ring;
                while dx <= ring {
                    let (cx, cz) = (gx + dx, gz + dz);
                    if let Some((start, count)) = self.cell(cx, cz) {
                        let (sx, sz) = (cx.div_euclid(CELLS), cz.div_euclid(CELLS));
                        let q = [(p[0] - f64::from(sx) * SECTOR_SIZE) as f32, p[1] as f32, (p[2] - f64::from(sz) * SECTOR_SIZE) as f32];
                        for i in start as usize..(start + count) as usize {
                            let s = &self.segs[i];
                            let d = [s.b[0] - s.a[0], (s.b[1] - s.a[1]) * y_weight, s.b[2] - s.a[2]];
                            let w = [q[0] - s.a[0], (q[1] - s.a[1]) * y_weight, q[2] - s.a[2]];
                            let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                            let t = if dd > 0.0 { ((w[0] * d[0] + w[1] * d[1] + w[2] * d[2]) / dd).clamp(0.0, 1.0) } else { 0.0 };
                            let r = [w[0] - d[0] * t, w[1] - d[1] * t, w[2] - d[2] * t];
                            let d2 = r[0] * r[0] + r[1] * r[1] + r[2] * r[2];
                            if d2 < best {
                                best = d2;
                                found = Some((i, t, sx, sz));
                            }
                        }
                    }
                    dx += step;
                }
            }
        }
        let (i, t, sx, sz) = found?;
        let s = &self.segs[i];
        let at = [0, 1, 2].map(|k| s.a[k] + (s.b[k] - s.a[k]) * t);
        let len = ((s.b[0] - s.a[0]).powi(2) + (s.b[1] - s.a[1]).powi(2) + (s.b[2] - s.a[2]).powi(2)).sqrt();
        Some(Hit {
            edge: s.edge,
            s: s.s0 + len * t,
            distance: best.sqrt(),
            position: [f64::from(sx) * SECTOR_SIZE + f64::from(at[0]), f64::from(at[1]), f64::from(sz) * SECTOR_SIZE + f64::from(at[2])],
        })
    }

    /// The first lane continuation of an edge, if any.
    pub fn first_continuation(&self, edge: u32) -> Option<u32> {
        self.successors(edge).iter().find(|&&v| link::kind(v) == link::CONTINUE).map(|&v| link::edge(v))
    }

    /// Writes the centerline for the next `meters` from distance `s` along
    /// `edge` into `out` and returns how many points were written. `next`
    /// picks the edge that follows each one (a route, a turn decision);
    /// returning `None` ends the look-ahead there. The first point is the
    /// start position; the last one lies exactly `meters` ahead unless the
    /// lane ended or `out` filled up first.
    pub fn ahead(&self, edge: u32, s: f32, meters: f32, next: &mut dyn FnMut(&Graph, u32) -> Option<u32>, out: &mut [LanePoint]) -> usize {
        let mut n = 0;
        let mut edge = edge;
        let mut skip = s.max(0.0);
        let mut done = 0.0f32;
        loop {
            let e = &self.edges[edge as usize];
            if e.kind >= kind::FERRY {
                return n;
            }
            let o = self.origin(e.sector);
            let pts = self.local_points(edge);
            let world = |p: [f32; 3]| [o[0] + f64::from(p[0]), f64::from(p[1]), o[1] + f64::from(p[2])];
            for w in pts.windows(2) {
                let len = ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2) + (w[1][2] - w[0][2]).powi(2)).sqrt();
                if skip >= len && len > 0.0 {
                    skip -= len;
                    continue;
                }
                let lerp = |t: f32| [0, 1, 2].map(|k| w[0][k] + (w[1][k] - w[0][k]) * t);
                if n == 0 {
                    if out.is_empty() {
                        return 0;
                    }
                    out[0] = LanePoint { position: world(lerp(if len > 0.0 { skip / len } else { 0.0 })), edge, distance: 0.0 };
                    n = 1;
                }
                let left = len - skip;
                if done + left >= meters {
                    if n < out.len() {
                        out[n] = LanePoint { position: world(lerp(if len > 0.0 { (skip + meters - done) / len } else { 1.0 })), edge, distance: meters };
                        n += 1;
                    }
                    return n;
                }
                done += left;
                skip = 0.0;
                if n >= out.len() {
                    return n;
                }
                out[n] = LanePoint { position: world(w[1]), edge, distance: done };
                n += 1;
            }
            match next(self, edge) {
                Some(following) => edge = following,
                None => return n,
            }
        }
    }

    #[inline]
    fn start_distance(&self, edge: u32, goal: [f64; 3]) -> f32 {
        let p = self.point(edge, 0);
        ((p[0] - goal[0]).powi(2) + (p[1] - goal[1]).powi(2) + (p[2] - goal[2]).powi(2)).sqrt() as f32
    }

    /// Shortest route between two lane positions (A* over lane edges, the
    /// straight-line distance as the estimate). `path` receives the edges in
    /// driving order, both ends included.
    pub fn route(&self, from: Hit, to: Hit, scratch: &mut RouteScratch, path: &mut Vec<u32>) -> Option<RouteInfo> {
        wts_trace::zone!("nav route");
        path.clear();
        if from.edge == to.edge && to.s >= from.s {
            path.push(from.edge);
            return Some(RouteInfo { length: f64::from(to.s - from.s), expanded: 0 });
        }
        let n = self.edges.len();
        if scratch.state.len() != n {
            scratch.cost = vec![0.0; n];
            scratch.estimate = vec![0.0; n];
            scratch.parent = vec![NONE; n];
            scratch.state = vec![0; n];
            scratch.run = 0;
        }
        scratch.run += 1;
        if scratch.run >= 1 << 30 {
            scratch.state.fill(0);
            scratch.run = 1;
        }
        let run = scratch.run;
        scratch.heap.clear();
        let goal = self.point(to.edge, 0);
        let pack = |f: f32, e: u32| u64::from(f.max(0.0).to_bits()) << 32 | u64::from(e);
        let src = from.edge as usize;
        scratch.cost[src] = -from.s;
        scratch.estimate[src] = self.start_distance(from.edge, goal);
        scratch.parent[src] = NONE;
        scratch.state[src] = run << 1;
        scratch.heap.push(Reverse(pack(scratch.cost[src] + scratch.estimate[src], from.edge)));
        let mut expanded = 0;
        // The start edge may be entered again by going around the block.
        let mut first = true;
        while let Some(Reverse(top)) = scratch.heap.pop() {
            let e = top as u32;
            let ei = e as usize;
            if scratch.state[ei] == (run << 1 | 1) {
                continue;
            }
            if e == to.edge && !first {
                path.push(e);
                let mut at = scratch.parent[ei];
                while at != NONE && path.len() <= n {
                    path.push(at);
                    if at == from.edge {
                        break;
                    }
                    at = scratch.parent[at as usize];
                }
                path.reverse();
                return Some(RouteInfo { length: f64::from(scratch.cost[ei]) + f64::from(to.s), expanded });
            }
            let g = scratch.cost[ei];
            if first && e == to.edge {
                scratch.cost[ei] = f32::INFINITY;
            } else {
                scratch.state[ei] = run << 1 | 1;
            }
            first = false;
            expanded += 1;
            let edge = &self.edges[ei];
            for &v in &self.succ[edge.succ_start as usize..edge.succ_start as usize + edge.succ_count as usize] {
                let t = link::edge(v);
                let ti = t as usize;
                let ng = g + if link::kind(v) == link::CONTINUE { edge.length } else { LANE_CHANGE_COST };
                let seen = scratch.state[ti] >> 1 == run;
                if seen && (scratch.state[ti] & 1 == 1 || scratch.cost[ti] <= ng) {
                    continue;
                }
                if !seen {
                    scratch.estimate[ti] = self.start_distance(t, goal);
                }
                scratch.state[ti] = run << 1;
                scratch.cost[ti] = ng;
                scratch.parent[ti] = e;
                scratch.heap.push(Reverse(pack(ng + scratch.estimate[ti], t)));
            }
        }
        None
    }
}

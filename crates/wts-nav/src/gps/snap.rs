//! Endpoint snap (spec `gps-complete.md` 3.1).
//!
//! A box of half-size `half` around P (200.125 m for an item end, 50 m for a bare position, 9,999 m for a
//! map pin); only kept road and prefab items (hidden and secret ones are not in the graph) whose "closed
//! to" class does not include the vehicle; the navigation node with the smallest squared 3D distance
//! wins, strictly, so on a tie the first item visited keeps it. Items are visited in item order (roads,
//! then prefabs, in map file order).

use std::collections::HashMap;

use super::graph::{FWD, closed_mask};
use super::{GpsGraph, NONE, ikind};

/// Box half-sizes of 3.1.
pub const ITEM_END: f64 = 200.125;
pub const BARE: f64 = 50.0;
pub const PIN: f64 = 9_999.0;

const CELL: f64 = 128.0;

/// Grid of (node, item) pairs by cell.
#[derive(Default)]
pub struct Index {
    cells: HashMap<(i32, i32), Vec<(u32, u32)>>,
    /// "Closed to" mask per item (its first node, on the item's side).
    closed: Vec<u8>,
}

fn cell(x: f64) -> i32 {
    (x / CELL).floor() as i32
}

impl Index {
    pub fn build(g: &GpsGraph) -> Index {
        let mut closed = vec![0u8; g.items.len()];
        let mut seen: Vec<u32> = vec![NONE; g.nodes.len()];
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        // Nodes of each item, from its edges (roads: both ends; prefabs: map nodes and vnodes).
        let mut by_item: Vec<Vec<u32>> = vec![Vec::new(); g.items.len()];
        for e in &g.edges {
            if e.item == NONE || g.items[e.item as usize].kind == ikind::FERRY {
                continue;
            }
            let list = &mut by_item[e.item as usize];
            for n in [GpsGraph::node_of(e.from), GpsGraph::node_of(e.to)] {
                if seen[n as usize] != e.item {
                    seen[n as usize] = e.item;
                    if !list.contains(&n) {
                        list.push(n);
                    }
                }
            }
        }
        for (i, it) in g.items.iter().enumerate() {
            if it.kind == ikind::FERRY {
                continue;
            }
            if let Some(n0) = g.nodes.get(it.node0 as usize) {
                let side = if n0.fwd == it.uid { FWD } else if n0.back == it.uid { 1 } else { FWD };
                closed[i] = closed_mask(n0.flags, side);
            }
            for &n in &by_item[i] {
                pairs.push((n, i as u32));
            }
        }
        let mut cells: HashMap<(i32, i32), Vec<(u32, u32)>> = HashMap::new();
        for (n, i) in pairs {
            let p = g.nodes[n as usize].pos;
            cells.entry((cell(p[0]), cell(p[2]))).or_default().push((n, i));
        }
        Index { cells, closed }
    }

    pub fn bytes(&self) -> usize {
        self.cells.values().map(|v| v.capacity() * 8 + 32).sum::<usize>() + self.closed.len()
    }

    /// Item closed mask.
    pub fn closed(&self, item: u32) -> u8 {
        self.closed.get(item as usize).copied().unwrap_or(0)
    }

    pub fn query(&self, g: &GpsGraph, p: [f64; 3], half: f64, vehicle: u8) -> Option<(u32, u32)> {
        let mut cand: Vec<(u32, u32)> = Vec::new();
        for cx in cell(p[0] - half)..=cell(p[0] + half) {
            for cz in cell(p[2] - half)..=cell(p[2] + half) {
                let Some(list) = self.cells.get(&(cx, cz)) else { continue };
                for &(n, i) in list {
                    let q = g.nodes[n as usize].pos;
                    if (q[0] - p[0]).abs() <= half && (q[1] - p[1]).abs() <= half && (q[2] - p[2]).abs() <= half && self.closed(i) & (1 << vehicle) == 0 {
                        cand.push((i, n));
                    }
                }
            }
        }
        // Visit order: item order, then the item's node order (stable).
        cand.sort_by_key(|&(i, _)| i);
        let mut best: Option<(f64, u32, u32)> = None;
        for (i, n) in cand {
            let q = g.nodes[n as usize].pos;
            let d = (0..3).map(|k| (q[k] - p[k]) * (q[k] - p[k])).sum::<f64>();
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, n, i));
            }
        }
        best.map(|(_, n, i)| (n, i))
    }
}

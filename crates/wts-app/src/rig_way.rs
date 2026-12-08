//! A way forwards for the truck and its trailer out of a pick-up place on to the first lane's axis:
//! arcs searched over the rear axles' place, the truck's heading and the hitch angle (hybrid A*,
//! as `yard_way`, with the trailer pulled along behind each step). The scripted run's Leave leg
//! (freight.rs) uses it where no turn round of its own fits the lot: Bitumen's lot at Barstow has
//! the lane's start behind a shed, reached by a U-turn and an S between the shed and the next one.
//!
//! Runs on a thread of its own, once or twice per pick-up: it allocates.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::f64::consts::TAU;

use wts_freight::yard::YardGrid;

/// The rig as the search sees it.
#[derive(Clone, Copy)]
pub struct Rig {
    /// Rear axles behind the truck's position, cab ahead of it, wheelbase, metres; full lock, radians.
    pub rear: f64,
    pub front: f64,
    pub wb: f64,
    pub max_steer: f64,
    /// Metres from the rear axles to where the trailer turns about (its tandem).
    pub pivot: f64,
    /// How near the truck's centre line, and the trailer's, anything may stand, metres.
    pub truck_clear: f64,
    pub trailer_clear: f64,
    /// Cosine of the largest hitch angle.
    pub hitch_cos: f64,
}

/// A rig: the truck's position, its heading, the trailer's tail.
pub type Pose = ([f64; 2], [f64; 2], [f64; 2]);

/// Metres from every cell of the grid to the nearest blocked cell (to its square), up to a cap.
pub struct Room {
    origin: [f64; 2],
    step: f64,
    n: usize,
    d: Vec<f32>,
}

impl Room {
    pub fn new(g: &YardGrid, cap: f64) -> Room {
        let (n, k) = (g.n as isize, (cap / g.step).ceil() as isize);
        let mut d = vec![cap as f32; g.n * g.n];
        for bz in 0..n {
            for bx in 0..n {
                if !g.blocked[(bz * n + bx) as usize] {
                    continue;
                }
                for dz in -k..=k {
                    for dx in -k..=k {
                        let (x, z) = (bx + dx, bz + dz);
                        if x < 0 || z < 0 || x >= n || z >= n {
                            continue;
                        }
                        let e = ((dx.abs() as f64 - 0.5).max(0.0))
                            .hypot((dz.abs() as f64 - 0.5).max(0.0))
                            * g.step;
                        let c = &mut d[(z * n + x) as usize];
                        *c = c.min(e as f32);
                    }
                }
            }
        }
        Room {
            origin: g.origin_xz,
            step: g.step,
            n: g.n,
            d,
        }
    }

    /// Metres to the nearest blocked cell; none off the grid.
    pub fn at(&self, p: [f64; 2]) -> f64 {
        let (x, z) = (
            ((p[0] - self.origin[0]) / self.step).floor(),
            ((p[1] - self.origin[1]) / self.step).floor(),
        );
        if x < 0.0 || z < 0.0 || x as usize >= self.n || z as usize >= self.n {
            return 0.0;
        }
        f64::from(self.d[z as usize * self.n + x as usize])
    }

    /// Room of at least `clear` m all along the line from `a` to `b`.
    pub fn line(&self, a: [f64; 2], b: [f64; 2], clear: f64) -> bool {
        let n = ((b[0] - a[0]).hypot(b[1] - a[1]) / 0.5).ceil().max(1.0) as usize;
        (0..=n).all(|i| {
            let t = i as f64 / n as f64;
            self.at([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]) >= clear
        })
    }
}

/// Metres per substep, substeps per search step.
const SUB: f64 = 0.5;
const SUBS: usize = 4;
/// The search's own cells: metres, headings, hitch angles.
const CELL: f64 = 1.0;
const HEADINGS: usize = 32;
const HITCHES: usize = 8;
/// Search nodes after which there is no way.
const MOST: usize = 600_000;

struct Node {
    q: [f64; 2],
    h: [f64; 2],
    t: [f64; 2],
    steer: i8,
    prev: u32,
    cost: f32,
}

/// The way forwards from `from` until `goal` holds for the rig's pose, as the rear axles' places every 2 m
/// (the first is where they stand), or why there is none. `toward` is where the search heads first (a point
/// on the lane's axis). Ground within 1.5 m of where the trailer stands at the start does not count for it.
pub fn plan(
    g: &YardGrid,
    rig: Rig,
    from: Pose,
    toward: [f64; 2],
    goal: &dyn Fn(&Room, Pose) -> bool,
) -> Result<Vec<[f64; 2]>, String> {
    let room = Room::new(g, 4.0);
    let (me, f, tail) = from;
    let q0 = [me[0] - f[0] * rig.rear, me[1] - f[1] * rig.rear];
    let len = (q0[0] - tail[0]).hypot(q0[1] - tail[1]).max(1.0);
    let pivot = rig.pivot.min(len);
    let at_start = |s: [f64; 2]| {
        let (sx, sz) = (tail[0] - q0[0], tail[1] - q0[1]);
        let k = (((s[0] - q0[0]) * sx + (s[1] - q0[1]) * sz) / (len * len)).clamp(0.0, 1.0);
        (s[0] - q0[0] - sx * k).hypot(s[1] - q0[1] - sz * k) < 1.5
    };
    // Nor does ground within 1 m of where the truck stands: a rig the yard driver left against a post moves off it.
    let nose0 = [
        q0[0] + f[0] * (rig.rear + rig.front),
        q0[1] + f[1] * (rig.rear + rig.front),
    ];
    let truck_start = |s: [f64; 2]| {
        let (sx, sz) = (nose0[0] - q0[0], nose0[1] - q0[1]);
        let l2 = (sx * sx + sz * sz).max(1e-6);
        let k = (((s[0] - q0[0]) * sx + (s[1] - q0[1]) * sz) / l2).clamp(-0.2, 1.0);
        (s[0] - q0[0] - sx * k).hypot(s[1] - q0[1] - sz * k) < 1.0
    };
    let fits = |q: [f64; 2], h: [f64; 2], t: [f64; 2]| {
        let mut m = -1.0;
        while m <= rig.rear + rig.front {
            let s = [q[0] + h[0] * m, q[1] + h[1] * m];
            if room.at(s) < rig.truck_clear && !truck_start(s) {
                return false;
            }
            m += 0.75;
        }
        let n = len.ceil() as usize;
        (0..=n).all(|k| {
            let s = [
                q[0] + (t[0] - q[0]) * k as f64 / n as f64,
                q[1] + (t[1] - q[1]) * k as f64 / n as f64,
            ];
            at_start(s) || room.at(s) >= rig.trailer_clear
        })
    };
    let width = (g.n as f64 * g.step / CELL).ceil() as usize;
    let hitch_max = rig.hitch_cos.acos();
    let key = |q: [f64; 2], h: [f64; 2], t: [f64; 2]| {
        let (x, z) = (
            ((q[0] - g.origin_xz[0]) / CELL).floor(),
            ((q[1] - g.origin_xz[1]) / CELL).floor(),
        );
        (x >= 0.0 && z >= 0.0 && (x as usize) < width && (z as usize) < width).then(|| {
            let a = h[0].atan2(h[1]).rem_euclid(TAU);
            let hd = (a / TAU * HEADINGS as f64).floor() as usize % HEADINGS;
            let (bx, bz) = (q[0] - t[0], q[1] - t[1]);
            let hitch = (h[0] * bz - h[1] * bx).atan2(h[0] * bx + h[1] * bz);
            let hb = (((hitch + hitch_max) / (2.0 * hitch_max)).clamp(0.0, 0.999) * HITCHES as f64)
                as usize;
            ((z as usize * width + x as usize) * HEADINGS + hd) * HITCHES + hb
        })
    };
    let pos = |q: [f64; 2], h: [f64; 2]| [q[0] + h[0] * rig.rear, q[1] + h[1] * rig.rear];
    let left = |q: [f64; 2], h: [f64; 2]| {
        let p = pos(q, h);
        (p[0] - toward[0]).hypot(p[1] - toward[1])
    };
    let mut best = vec![f32::MAX; width * width * HEADINGS * HITCHES];
    let mut nodes = vec![Node {
        q: q0,
        h: f,
        t: tail,
        steer: 0,
        prev: u32::MAX,
        cost: 0.0,
    }];
    let mut heap = BinaryHeap::new();
    heap.push((Reverse((left(q0, f) * 100.0) as u64), 0u32));
    let lock = rig.max_steer * 0.9;
    while let Some((_, i)) = heap.pop() {
        let (q, h, t, steer, cost) = {
            let n = &nodes[i as usize];
            (n.q, n.h, n.t, n.steer, n.cost)
        };
        if key(q, h, t).is_some_and(|k| best[k] < cost) {
            continue;
        }
        if goal(&room, (pos(q, h), h, t)) {
            let mut chain = Vec::new();
            let mut at = i;
            while at != u32::MAX {
                chain.push(nodes[at as usize].q);
                at = nodes[at as usize].prev;
            }
            chain.reverse();
            return Ok(chain);
        }
        if nodes.len() > MOST {
            return Err(format!("the search stopped after {MOST} places"));
        }
        'turn: for s in -2i8..=2 {
            let angle = lock * f64::from(s) / 2.0;
            let (sin, cos) = (SUB * angle.tan() / rig.wb).sin_cos();
            let (mut q, mut h, mut t) = (q, h, t);
            for _ in 0..SUBS {
                // Past the largest hitch angle only while it opens out (a rig the yard driver left folded).
                let was = h[0] * (q[0] - t[0]) + h[1] * (q[1] - t[1]);
                // As `pursuit_path`: the truck turns about its rear axles, the trailer about its tandem.
                h = [h[0] * cos - h[1] * sin, h[1] * cos + h[0] * sin];
                let b = [
                    q[0] + (t[0] - q[0]) / len * pivot,
                    q[1] + (t[1] - q[1]) / len * pivot,
                ];
                q = [q[0] + h[0] * SUB, q[1] + h[1] * SUB];
                let (bx, bz) = (b[0] - q[0], b[1] - q[1]);
                let bl = bx.hypot(bz).max(1e-6);
                t = [q[0] + bx / bl * len, q[1] + bz / bl * len];
                let now = h[0] * (q[0] - t[0]) + h[1] * (q[1] - t[1]);
                if (now < rig.hitch_cos * len && now <= was) || !fits(q, h, t) {
                    continue 'turn;
                }
            }
            let Some(k) = key(q, h, t) else { continue };
            let g = cost
                + (SUB * SUBS as f64
                    + if s != steer { 0.4 } else { 0.0 }
                    + 0.1 * f64::from(s.abs())) as f32;
            if g < best[k] {
                best[k] = g;
                nodes.push(Node {
                    q,
                    h,
                    t,
                    steer: s,
                    prev: i,
                    cost: g,
                });
                heap.push((
                    Reverse(((f64::from(g) + 1.3 * left(q, h)) * 100.0) as u64),
                    (nodes.len() - 1) as u32,
                ));
            }
        }
    }
    Err(format!(
        "the search ran out after {} places{}",
        nodes.len(),
        if fits(q0, f, tail) {
            ""
        } else {
            " (the rig starts closer to something than the way may come)"
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RIG: Rig = Rig {
        rear: 3.5,
        front: 2.5,
        wb: 5.5,
        max_steer: 0.6,
        pivot: 9.0,
        truck_clear: 1.0,
        trailer_clear: 1.3,
        hitch_cos: 0.57,
    };

    fn grid(blocked: impl Fn(f64, f64) -> bool) -> YardGrid {
        let n = 240;
        let cells = (0..n * n)
            .map(|i| blocked((i % n) as f64 * 0.5 + 0.25, (i / n) as f64 * 0.5 + 0.25))
            .collect();
        YardGrid::new([0.0, 0.0], 0.5, n, cells)
    }

    /// The rig at x 40 facing +z, its trailer behind; the goal on the axis x 40 facing -z.
    fn turned_round(room: &Room, (p, h, t): Pose) -> bool {
        let _ = room;
        (p[0] - 40.0).abs() < 1.0 && (t[0] - 40.0).abs() < 1.5 && h[1] < -0.95 && p[1] < 50.0
    }

    #[test]
    fn turns_round_with_the_trailer_on_open_ground() {
        let from = ([40.0, 60.0], [0.0, 1.0], [40.0, 60.0 - 3.5 - 12.0]);
        let way = plan(&grid(|_, _| false), RIG, from, [40.0, 30.0], &turned_round).expect("a way");
        assert!(way.len() > 10);
    }

    #[test]
    fn finds_no_way_round_in_a_narrow_lane() {
        // Walls at x 33 and 47: 14 m between them, too narrow for the turn.
        let from = ([40.0, 60.0], [0.0, 1.0], [40.0, 60.0 - 3.5 - 12.0]);
        assert!(
            plan(
                &grid(|x, _| !(33.0..47.0).contains(&x)),
                RIG,
                from,
                [40.0, 30.0],
                &turned_round
            )
            .is_err()
        );
    }
}

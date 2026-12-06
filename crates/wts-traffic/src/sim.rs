//! Simple traffic on the lane graph.
//!
//! A fixed pool of vehicles. Each one follows its lane at the lane's speed
//! limit, picks a continuation at random where the lane splits, keeps a gap to
//! whatever is ahead on its path (other vehicles, vehicles merging into its
//! lane, the player), stops at red signals and at `stop` rules, and is taken
//! out when it is far from the player or its lane ends. There are no lane
//! changes, no overtaking, no right of way at unsignalled junctions and no
//! reaction to being hit.
//!
//! [`Sim::step`] allocates nothing: every buffer is sized in [`Sim::new`].
//!
//! Numbers that are ours, not measured from the stock game (see
//! `docs/traffic.md`): the car-following law (the Intelligent Driver Model,
//! Treiber, Hennecke and Helbing 2000) and its constants, the lateral
//! acceleration limit in bends, the spawn and despawn distances, and the
//! vehicle count. Read from the game's files: the lane speed limits (through
//! `wts-nav`), each vehicle's `max_speed`, the signal programs, and the `stop`
//! rule's two parameters in `def/world/traffic_rules.sii`.

use std::sync::Arc;

use wts_nav::query::LanePoint;
use wts_nav::{Graph, NONE, curve, eflag, kind, link};

use crate::signals::{Lamp, SignalSet};

/// Size of the vehicle pool.
pub const MAX_VEHICLES: usize = 32;
/// Planned edges kept ahead of each vehicle.
const PATH: usize = 6;
/// Points of the lane ahead looked at per vehicle and step.
const AHEAD_POINTS: usize = 40;
const CANDIDATES: usize = 4096;

/// Standstill gap to a vehicle ahead, meters.
const GAP: f32 = 2.5;
/// Time headway, seconds.
const HEADWAY: f32 = 1.5;
/// Comfortable braking, m/s2.
const BRAKE: f32 = 2.5;
/// Hardest braking, m/s2.
const BRAKE_MAX: f32 = 8.0;
/// Sideways acceleration taken in a bend, m/s2.
const LATERAL: f32 = 2.0;
/// Front bumper to a red signal's lane start, meters.
const STOP_MARGIN: f32 = 1.0;
/// Farther than this from the player a vehicle is taken out, meters.
pub const DESPAWN: f64 = 500.0;
/// Vehicles appear between these distances from the player, meters.
pub const SPAWN_NEAR: f64 = 150.0;
pub const SPAWN_FAR: f64 = 450.0;
/// During the first seconds the roads are filled closer in.
const FILL_NEAR: f64 = 40.0;
const FILL_SECONDS: f64 = 2.0;
/// Half width of the corridor in which the player counts as ahead, meters.
const CORRIDOR: f32 = 2.2;
/// A vehicle that has not moved for this long is taken out, seconds.
const STUCK: f32 = 150.0;

/// What the pool slot's model is, as far as driving goes.
#[derive(Clone, Copy, Debug)]
pub struct Kind {
    /// Origin to front bumper and to rear bumper, meters.
    pub front: f32,
    pub back: f32,
    pub truck: bool,
    /// `max_speed` of the vehicle's definition, m/s.
    pub max_speed: f32,
    /// Full-throttle acceleration, m/s2.
    pub accel: f32,
}

/// The player's vehicle, as traffic sees it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Player {
    pub position: [f64; 3],
    /// Unit vector, horizontal.
    pub forward: [f32; 2],
    pub speed: f32,
    /// Origin to front bumper and to the rear end (trailer included), meters.
    pub front: f32,
    pub back: f32,
}

/// Where a pool slot's vehicle is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pose {
    pub alive: bool,
    pub position: [f64; 3],
    /// Unit vector of travel.
    pub forward: [f32; 3],
    /// Meters driven since it appeared (wheel spin).
    pub travelled: f32,
    pub speed: f32,
    /// Standing or slowing for a red or yellow signal.
    pub held: bool,
}

#[derive(Clone, Copy)]
struct Car {
    alive: bool,
    edge: u32,
    s: f32,
    speed: f32,
    path: [u32; PATH],
    path_len: u8,
    /// The lane ends after the planned path.
    dead_end: bool,
    rng: u32,
    /// Last speed limit seen, m/s.
    limit: f32,
    travelled: f32,
    /// Seconds standing at the `stop` rule ahead; the edge whose rule was served.
    stop_wait: f32,
    stop_served: u32,
    still: f32,
    held: bool,
    position: [f64; 3],
    forward: [f32; 3],
}

const NO_CAR: Car = Car { alive: false, edge: NONE, s: 0.0, speed: 0.0, path: [NONE; PATH], path_len: 0, dead_end: false, rng: 1, limit: 13.9, travelled: 0.0, stop_wait: 0.0, stop_served: NONE, still: 0.0, held: false, position: [0.0; 3], forward: [0.0, 0.0, -1.0] };

/// Counters of a run.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub steps: u64,
    pub spawned: u64,
    pub despawned_far: u64,
    pub despawned_end: u64,
    pub despawned_stuck: u64,
    pub alive: u32,
    pub peak_alive: u32,
    /// Vehicles standing at a red or yellow signal right now, and the most at once.
    pub at_red: u32,
    pub peak_at_red: u32,
    /// Vehicle-steps spent held by the player ahead.
    pub behind_player: u64,
    pub stop_rules_served: u64,
    /// Smallest bumper gap between two vehicles of one lane chain, meters.
    pub min_gap: f32,
    pub candidates: u32,
}

pub struct Sim {
    graph: Arc<Graph>,
    signals: Arc<SignalSet>,
    kinds: Vec<Kind>,
    cars: [Car; MAX_VEHICLES],
    target: usize,
    candidates: Vec<u32>,
    candidates_at: [f64; 2],
    time: f64,
    rng: u64,
    /// Name index of the `stop` traffic rule token, `u16::MAX` if the graph has none.
    stop_rule: u16,
    /// `stop` rule: seconds to stand, and the speed that counts as standing (m/s).
    stop_time: f32,
    stop_speed: f32,
    ahead: [LanePoint; AHEAD_POINTS],
    pub stats: Stats,
}

fn xorshift(state: &mut u32) -> u32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x.max(1);
    x
}

fn drivable(g: &Graph, edge: u32) -> bool {
    let e = &g.edges[edge as usize];
    e.kind <= kind::PREFAB && e.flags & eflag::NOT_ROAD_LANE == 0
}

/// Position and direction at distance `s` along an edge.
fn at(g: &Graph, edge: u32, s: f32) -> ([f64; 3], [f32; 3]) {
    let e = &g.edges[edge as usize];
    let o = g.origin(e.sector);
    let pts = g.local_points(edge);
    let mut left = s.max(0.0);
    let mut last = ([0.0f32; 3], [0.0f32, 0.0, -1.0]);
    for w in pts.windows(2) {
        let d = [w[1][0] - w[0][0], w[1][1] - w[0][1], w[1][2] - w[0][2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if len <= 0.0 {
            continue;
        }
        let dir = [d[0] / len, d[1] / len, d[2] / len];
        if left <= len {
            let t = left / len;
            let p = [w[0][0] + d[0] * t, w[0][1] + d[1] * t, w[0][2] + d[2] * t];
            return ([o[0] + f64::from(p[0]), f64::from(p[1]), o[1] + f64::from(p[2])], dir);
        }
        left -= len;
        last = (w[1], dir);
    }
    if pts.len() == 1 {
        last.0 = pts[0];
    }
    ([o[0] + f64::from(last.0[0]), f64::from(last.0[1]), o[1] + f64::from(last.0[2])], last.1)
}

/// Acceleration of the Intelligent Driver Model toward one obstacle.
fn idm(v: f32, v0: f32, accel: f32, gap: f32, lead_speed: f32, standstill: f32) -> f32 {
    let free = 1.0 - (v / v0.max(0.1)).powi(4);
    if !gap.is_finite() {
        return accel * free;
    }
    let want = standstill + (v * HEADWAY + v * (v - lead_speed) / (2.0 * (accel * BRAKE).sqrt())).max(0.0);
    accel * (free - (want / gap.max(0.05)).powi(2))
}

impl Sim {
    /// `kinds[i]` describes the model of pool slot `i`; `target` vehicles are kept alive.
    pub fn new(graph: Arc<Graph>, signals: Arc<SignalSet>, kinds: Vec<Kind>, target: usize, stop_params: Option<(f32, f32)>) -> Sim {
        let stop_rule = graph.names.iter().position(|n| n == "stop").map_or(u16::MAX, |i| i as u16);
        let (stop_time, stop_speed) = stop_params.unwrap_or((0.5, 0.5));
        let target = target.min(kinds.len()).min(MAX_VEHICLES);
        Sim { graph, signals, kinds, cars: [NO_CAR; MAX_VEHICLES], target, candidates: Vec::with_capacity(CANDIDATES), candidates_at: [f64::NAN; 2], time: 0.0, rng: 0x9E37_79B9_7F4A_7C15, stop_rule, stop_time, stop_speed, ahead: [LanePoint::default(); AHEAD_POINTS], stats: Stats { min_gap: f32::INFINITY, ..Stats::default() } }
    }

    pub fn set_signals(&mut self, signals: Arc<SignalSet>) {
        self.signals = signals;
    }

    pub fn time(&self) -> f64 {
        self.time
    }

    fn random(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 32) as u32
    }

    /// The lanes vehicles may appear on: road lanes of the drivable network near the player.
    fn refresh_candidates(&mut self, player: &Player) {
        let p = [player.position[0], player.position[2]];
        if (p[0] - self.candidates_at[0]).hypot(p[1] - self.candidates_at[1]) < 150.0 {
            return;
        }
        wts_trace::zone!("traffic candidates");
        self.candidates_at = p;
        self.candidates.clear();
        let g = &*self.graph;
        let reach = SPAWN_FAR + 150.0;
        for (si, sector) in g.sectors.iter().enumerate() {
            let (x0, z0) = (f64::from(sector.x) * wts_nav::SECTOR_SIZE, f64::from(sector.z) * wts_nav::SECTOR_SIZE);
            if x0 > p[0] + reach || x0 + wts_nav::SECTOR_SIZE < p[0] - reach || z0 > p[1] + reach || z0 + wts_nav::SECTOR_SIZE < p[1] - reach {
                continue;
            }
            debug_assert!(g.edges[sector.edge_start as usize].sector == si as u32 || sector.edge_count == 0);
            for edge in sector.edge_start..sector.edge_start + sector.edge_count {
                let e = &g.edges[edge as usize];
                if e.kind != kind::ROAD || e.flags & eflag::MAIN == 0 || e.flags & eflag::NOT_ROAD_LANE != 0 || e.length < 12.0 || e.point_count < 2 {
                    continue;
                }
                let first = g.points[e.first_point as usize];
                if (x0 + f64::from(first[0]) - p[0]).hypot(z0 + f64::from(first[2]) - p[1]) < reach && self.candidates.len() < CANDIDATES {
                    self.candidates.push(edge);
                }
            }
        }
        self.stats.candidates = self.candidates.len() as u32;
    }

    fn spawn(&mut self, player: &Player) {
        if self.candidates.is_empty() {
            return;
        }
        let near = if self.time < FILL_SECONDS { FILL_NEAR } else { SPAWN_NEAR };
        for _ in 0..8 {
            let alive = self.cars.iter().filter(|c| c.alive).count();
            if alive >= self.target {
                return;
            }
            let pick = self.random() as usize % self.candidates.len();
            let edge = self.candidates[pick];
            let length = self.graph.edges[edge as usize].length;
            let s = 2.0 + (self.random() % 1024) as f32 / 1024.0 * (length - 4.0);
            let (position, forward) = at(&self.graph, edge, s);
            let to_player = (position[0] - player.position[0]).hypot(position[2] - player.position[2]);
            if to_player < near || to_player > SPAWN_FAR {
                continue;
            }
            if self.cars.iter().any(|c| c.alive && (c.position[0] - position[0]).hypot(c.position[2] - position[2]) < 25.0) {
                continue;
            }
            // A free pool slot, starting from a random one so the models mix.
            let start = self.random() as usize % self.kinds.len();
            let Some(slot) = (0..self.kinds.len()).map(|k| (start + k) % self.kinds.len()).find(|&k| !self.cars[k].alive) else { return };
            let e = &self.graph.edges[edge as usize];
            let kph = if self.kinds[slot].truck && e.truck_kph > 0 { e.truck_kph } else { e.speed_kph };
            let limit = if kph > 0 { f32::from(kph) / 3.6 } else { 13.9 };
            let seed = self.random() | 1;
            self.cars[slot] = Car { alive: true, edge, s, speed: limit.min(self.kinds[slot].max_speed) * 0.7, rng: seed, limit, position, forward, ..NO_CAR };
            self.stats.spawned += 1;
        }
    }

    /// Fills a vehicle's planned path: at each lane end one of the lanes that
    /// continue it, at random, leaving out curves flagged low-probability when
    /// another choice exists.
    fn plan(&mut self, i: usize) {
        let g = &*self.graph;
        let car = &mut self.cars[i];
        while (car.path_len as usize) < PATH && !car.dead_end {
            let last = if car.path_len == 0 { car.edge } else { car.path[car.path_len as usize - 1] };
            let ok = |v: &&u32| link::kind(**v) == link::CONTINUE && drivable(g, link::edge(**v));
            let likely = |v: &&u32| g.edges[link::edge(**v) as usize].curve_flags & curve::LOW_PROBABILITY == 0;
            let succ = g.successors(last);
            let n_likely = succ.iter().filter(ok).filter(likely).count();
            let n = if n_likely > 0 { n_likely } else { succ.iter().filter(ok).count() };
            if n == 0 {
                car.dead_end = true;
                break;
            }
            let pick = xorshift(&mut car.rng) as usize % n;
            let next = if n_likely > 0 { succ.iter().filter(ok).filter(likely).nth(pick) } else { succ.iter().filter(ok).nth(pick) };
            car.path[car.path_len as usize] = link::edge(*next.unwrap());
            car.path_len += 1;
        }
    }

    /// Advances every vehicle by `dt` seconds and writes the pool's poses.
    pub fn step(&mut self, dt: f32, player: &Player, out: &mut [Pose; MAX_VEHICLES]) {
        wts_trace::zone!("traffic step");
        self.refresh_candidates(player);
        self.spawn(player);
        let signals = self.signals.clone();
        let graph = self.graph.clone();
        let g = &*graph;
        let (mut at_red, mut alive) = (0u32, 0u32);
        // Three points along the player's vehicle, front to rear.
        let fwd = [f64::from(player.forward[0]), f64::from(player.forward[1])];
        let body = [f64::from(player.front), f64::from(player.front - player.back) * 0.5, -f64::from(player.back)].map(|a| [player.position[0] + fwd[0] * a, player.position[1], player.position[2] + fwd[1] * a]);
        for i in 0..MAX_VEHICLES {
            if !self.cars[i].alive {
                continue;
            }
            self.plan(i);
            let car = self.cars[i];
            let kind_i = self.kinds[i];
            let e = &g.edges[car.edge as usize];
            let kph = if kind_i.truck && e.truck_kph > 0 { e.truck_kph } else { e.speed_kph };
            let limit = if kph > 0 { f32::from(kph) / 3.6 } else { car.limit };
            let reach = (car.speed * 8.0).max(60.0);

            // ---- what is ahead on the path
            // (gap from the front bumper, the obstacle's speed, standstill distance)
            let mut worst = f32::INFINITY;
            let mut desired = limit.min(kind_i.max_speed);
            let mut holds_red = false;
            let mut by_player = false;
            let mut stop_ahead = false;
            let mut obstacles = [(f32::INFINITY, 0.0f32, GAP, 0u8); 4];
            let consider = |gap: f32, speed: f32, standstill: f32, what: u8, obstacles: &mut [(f32, f32, f32, u8); 4]| {
                // Keep the four nearest; the acceleration is taken over all of them below.
                let mut entry = (gap, speed, standstill, what);
                for o in obstacles.iter_mut() {
                    if entry.0 < o.0 {
                        std::mem::swap(o, &mut entry);
                    }
                }
            };
            let mut start = -car.s;
            let mut prev_edge = NONE;
            for k in 0..=car.path_len as usize {
                let edge = if k == 0 { car.edge } else { car.path[k - 1] };
                let ed = &g.edges[edge as usize];
                if start > reach {
                    break;
                }
                for (j, other) in self.cars.iter().enumerate() {
                    if !other.alive || j == i {
                        continue;
                    }
                    let kj = self.kinds[j];
                    if other.edge == edge {
                        let d = start + other.s;
                        if d > 0.0 || (d == 0.0 && j < i) {
                            let gap = d - kj.back - kind_i.front;
                            self.stats.min_gap = self.stats.min_gap.min(gap);
                            consider(gap, other.speed, GAP, 1, &mut obstacles);
                        }
                    } else if k > 0 && other.path_len > 0 && other.path[0] == edge && other.edge != prev_edge {
                        // Merging into a lane of this path from another lane: whoever is nearer goes first.
                        let theirs = g.edges[other.edge as usize].length - other.s;
                        if theirs < start || (theirs == start && j < i) {
                            consider(start - theirs - kj.back - kind_i.front, other.speed, GAP, 1, &mut obstacles);
                        }
                    }
                }
                if k > 0 {
                    let from_same = prev_edge != NONE && {
                        let p = &g.edges[prev_edge as usize];
                        p.item == ed.item && p.semaphore == ed.semaphore && p.kind == kind::PREFAB
                    };
                    if ed.kind == kind::PREFAB && ed.semaphore >= 0 && !from_same {
                        if let Some(sig) = signals.find(g.items[ed.item as usize].uid, ed.semaphore) {
                            let room = start - kind_i.front - STOP_MARGIN;
                            let stop = match signals.lamp(sig, self.time) {
                                Lamp::Green => false,
                                Lamp::Red | Lamp::RedYellow => true,
                                // Yellow: stop if comfortable braking still does it.
                                Lamp::Yellow => car.speed * car.speed / (2.0 * BRAKE) <= room,
                            };
                            if stop {
                                consider(room, 0.0, 0.3, 2, &mut obstacles);
                            }
                        }
                    }
                    if ed.traffic_rule == self.stop_rule && self.stop_rule != u16::MAX && car.stop_served != edge {
                        consider(start - kind_i.front - 0.5, 0.0, 0.3, 3, &mut obstacles);
                        stop_ahead = start - kind_i.front < 3.0;
                        if stop_ahead && car.speed < self.stop_speed {
                            self.cars[i].stop_wait += dt;
                            if self.cars[i].stop_wait >= self.stop_time {
                                self.cars[i].stop_served = edge;
                                self.cars[i].stop_wait = 0.0;
                                self.stats.stop_rules_served += 1;
                            }
                        }
                    }
                }
                start += ed.length;
                prev_edge = edge;
            }
            if car.dead_end && start <= reach {
                consider(start - kind_i.front, 0.0, 0.3, 4, &mut obstacles);
            }

            // ---- the lane ahead as points: the player in the way, and bends
            let path = car.path;
            let path_len = car.path_len as usize;
            let mut k = 0usize;
            let mut next = |_: &Graph, _: u32| {
                k += 1;
                (k <= path_len).then(|| path[k - 1])
            };
            let n = g.ahead(car.edge, car.s, reach, &mut next, &mut self.ahead);
            let pts = &self.ahead[..n];
            let mut bend_speed = f32::INFINITY;
            for w in pts.windows(3) {
                let a = [(w[1].position[0] - w[0].position[0]) as f32, (w[1].position[2] - w[0].position[2]) as f32];
                let b = [(w[2].position[0] - w[1].position[0]) as f32, (w[2].position[2] - w[1].position[2]) as f32];
                let (la, lb) = (a[0].hypot(a[1]), b[0].hypot(b[1]));
                if la < 0.5 || lb < 0.5 {
                    continue;
                }
                let turn = ((a[0] * b[1] - a[1] * b[0]) / (la * lb)).clamp(-1.0, 1.0).asin().abs();
                let curvature = turn / (0.5 * (la + lb));
                if curvature > 1e-4 {
                    // The speed for the bend, reached by comfortable braking over the distance to it.
                    let there = (LATERAL / curvature).sqrt();
                    let room = (w[1].distance - kind_i.front).max(0.0);
                    bend_speed = bend_speed.min((there * there + 2.0 * BRAKE * room).sqrt());
                }
            }
            desired = desired.min(bend_speed).max(1.0);
            let own_y = car.position[1];
            for b in &body {
                if (b[1] - own_y).abs() > 4.0 {
                    continue;
                }
                for w in pts.windows(2) {
                    let d = [(w[1].position[0] - w[0].position[0]) as f32, (w[1].position[2] - w[0].position[2]) as f32];
                    let q = [(b[0] - w[0].position[0]) as f32, (b[2] - w[0].position[2]) as f32];
                    let dd = d[0] * d[0] + d[1] * d[1];
                    if dd <= 0.0 {
                        continue;
                    }
                    let t = (q[0] * d[0] + q[1] * d[1]) / dd;
                    if !(0.0..=1.0).contains(&t) {
                        continue;
                    }
                    let side = (q[0] * d[1] - q[1] * d[0]).abs() / dd.sqrt();
                    let along = w[0].distance + t * (w[1].distance - w[0].distance);
                    if side < CORRIDOR && along > 0.0 {
                        let closing = player.speed * (player.forward[0] * car.forward[0] + player.forward[1] * car.forward[2]);
                        consider(along - kind_i.front - 1.0, closing.max(0.0), GAP, 5, &mut obstacles);
                    }
                }
            }

            // ---- speed
            let mut nearest = (f32::INFINITY, 0u8);
            for &(gap, speed, standstill, what) in &obstacles {
                if what == 0 {
                    continue;
                }
                let a = idm(car.speed, desired, kind_i.accel, gap, speed, standstill);
                worst = worst.min(a);
                if gap < nearest.0 {
                    nearest = (gap, what);
                }
            }
            let free = idm(car.speed, desired, kind_i.accel, f32::INFINITY, 0.0, 0.0);
            let accel = if obstacles[0].3 == 0 { free } else { worst.min(free) }.clamp(-BRAKE_MAX, kind_i.accel);
            let mut speed = (car.speed + accel * dt).max(0.0);
            if nearest.0 < 0.2 {
                speed = 0.0;
            }
            if speed < 0.5 && nearest.0 < 6.0 {
                holds_red = nearest.1 == 2;
                by_player = nearest.1 == 5;
            }
            let _ = stop_ahead;

            // ---- move
            let c = &mut self.cars[i];
            c.speed = speed;
            c.limit = limit;
            let step = speed * dt;
            c.s += step;
            c.travelled += step;
            c.still = if speed < 0.1 { c.still + dt } else { 0.0 };
            let mut gone = false;
            while c.s >= g.edges[c.edge as usize].length {
                if c.path_len == 0 {
                    gone = true;
                    break;
                }
                c.s -= g.edges[c.edge as usize].length;
                c.edge = c.path[0];
                c.path.copy_within(1.., 0);
                c.path[PATH - 1] = NONE;
                c.path_len -= 1;
            }
            let far = (c.position[0] - player.position[0]).hypot(c.position[2] - player.position[2]) > DESPAWN;
            let ended = gone || (c.dead_end && c.path_len == 0 && g.edges[c.edge as usize].length - c.s - kind_i.front < 3.0 && speed < 0.5);
            if far || ended || c.still > STUCK {
                c.alive = false;
                if far {
                    self.stats.despawned_far += 1;
                } else if ended {
                    self.stats.despawned_end += 1;
                } else {
                    self.stats.despawned_stuck += 1;
                }
                continue;
            }
            (c.position, c.forward) = at(g, c.edge, c.s);
            c.held = holds_red;
            alive += 1;
            at_red += u32::from(holds_red);
            self.stats.behind_player += u64::from(by_player);
        }
        for (o, c) in out.iter_mut().zip(&self.cars) {
            *o = Pose { alive: c.alive, position: c.position, forward: c.forward, travelled: c.travelled, speed: c.speed, held: c.alive && c.held };
        }
        self.time += f64::from(dt);
        self.stats.steps += 1;
        self.stats.alive = alive;
        self.stats.peak_alive = self.stats.peak_alive.max(alive);
        self.stats.at_red = at_red;
        self.stats.peak_at_red = self.stats.peak_at_red.max(at_red);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_road_reaches_the_limit_and_holds_it() {
        let mut v = 0.0f32;
        for _ in 0..3000 {
            v = (v + idm(v, 20.0, 1.5, f32::INFINITY, 0.0, 0.0) * (1.0 / 30.0)).max(0.0);
        }
        assert!((v - 20.0).abs() < 0.2, "{v}");
    }

    #[test]
    fn stops_short_of_a_standing_obstacle() {
        let (mut v, mut gap) = (20.0f32, 150.0f32);
        for _ in 0..3000 {
            let a = idm(v, 20.0, 1.5, gap, 0.0, 0.3).clamp(-BRAKE_MAX, 1.5);
            v = (v + a / 30.0).max(0.0);
            gap -= v / 30.0;
        }
        assert!(v < 0.05, "still moving at {v}");
        assert!(gap > 0.0 && gap < 3.0, "gap {gap}");
    }

    #[test]
    fn follows_a_slower_vehicle_at_its_speed() {
        let (mut v, mut gap) = (25.0f32, 60.0f32);
        for _ in 0..6000 {
            let a = idm(v, 25.0, 1.5, gap, 10.0, GAP).clamp(-BRAKE_MAX, 1.5);
            v = (v + a / 30.0).max(0.0);
            gap += (10.0 - v) / 30.0;
        }
        assert!((v - 10.0).abs() < 0.3, "{v}");
        assert!(gap > GAP && gap < GAP + 10.0 * HEADWAY + 5.0, "gap {gap}");
    }
}

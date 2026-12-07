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
const PATH: usize = 8;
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
/// Room kept between a vehicle's side and the player's vehicle, meters: used by
/// both the swept oriented-box test and the long-range lane-entry check.
const SIDE_ROOM: f32 = 0.05;
/// Half the distance between the two points of its path a body is laid through, meters.
const AXLE: f32 = 1.4;
/// The body is checked against the player's this far ahead along its lane, meters.
const SWEEP: f32 = 35.0;
/// Step along the vehicle's lane for the swept oriented-box check, meters.
const SWEEP_STEP: f32 = 0.5;
/// Obstacle code of pool slot 0; slot `j` is `CAR + j`. Lower codes: 2 signal, 3 stop rule, 4 lane end, 5 player.
const CAR: u8 = 100;
/// The player counts as parked after standing this long, seconds (contact checks).
const PARKED: f32 = 2.0;
/// A vehicle that has not moved for this long is taken out, seconds.
const STUCK: f32 = 150.0;

/// What the pool slot's model is, as far as driving goes.
#[derive(Clone, Copy, Debug)]
pub struct Kind {
    /// Origin to front bumper and to rear bumper, meters.
    pub front: f32,
    pub back: f32,
    /// Half the body width, meters.
    pub half_width: f32,
    pub truck: bool,
    /// `max_speed` of the vehicle's definition, m/s.
    pub max_speed: f32,
    /// Full-throttle acceleration, m/s2.
    pub accel: f32,
}

/// The player's vehicle, as traffic sees it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Player {
    /// The tractor's origin (spawn and despawn distances are taken from it).
    pub position: [f64; 3],
    pub speed: f32,
    /// The tractor first, then the trailer if there is one (coupled or left standing).
    pub parts: [Part; 2],
    pub count: u8,
}

/// One rigid body of the player's vehicle as a rectangle on the ground.
#[derive(Clone, Copy, Debug, Default)]
pub struct Part {
    pub position: [f64; 3],
    /// Unit vector, horizontal.
    pub forward: [f32; 2],
    /// Origin to the front end and to the rear end, meters.
    pub front: f32,
    pub back: f32,
    pub half_width: f32,
}

impl Part {
    /// Distance along the centre line `pts` at which it enters this rectangle
    /// widened by `widen` on both sides: where a body that wide following the
    /// line first touches. `None` if the line stays clear.
    fn enters(&self, widen: f32, pts: &[LanePoint]) -> Option<f32> {
        let f = self.forward;
        let half = self.half_width + widen;
        let local = |p: &LanePoint| {
            let d = [
                (p.position[0] - self.position[0]) as f32,
                (p.position[2] - self.position[2]) as f32,
            ];
            [d[0] * f[0] + d[1] * f[1], d[1] * f[0] - d[0] * f[1]]
        };
        for w in pts.windows(2) {
            // Not a road on another level (a bridge over the player).
            if (w[0].position[1] - self.position[1]).abs() > 4.0 {
                continue;
            }
            let (a, b) = (local(&w[0]), local(&w[1]));
            let (mut t0, mut t1) = (0.0f32, 1.0f32);
            let mut hit = true;
            for (k, (lo, hi)) in [(-self.back, self.front), (-half, half)]
                .into_iter()
                .enumerate()
            {
                let d = b[k] - a[k];
                if d.abs() < 1e-6 {
                    hit &= a[k] >= lo && a[k] <= hi;
                } else {
                    let (x, y) = ((lo - a[k]) / d, (hi - a[k]) / d);
                    t0 = t0.max(x.min(y));
                    t1 = t1.min(x.max(y));
                }
            }
            if hit && t0 <= t1 {
                return Some(w[0].distance + t0 * (w[1].distance - w[0].distance));
            }
        }
        None
    }

    /// Whether this rectangle and another one overlap (separating axes).
    fn overlaps(&self, other: &Part) -> bool {
        let corners = |p: &Part| {
            let (f, r) = (p.forward, [-p.forward[1], p.forward[0]]);
            [
                (p.front, p.half_width),
                (p.front, -p.half_width),
                (-p.back, p.half_width),
                (-p.back, -p.half_width),
            ]
            .map(|(u, v)| {
                [
                    (p.position[0] - self.position[0]) as f32 + f[0] * u + r[0] * v,
                    (p.position[2] - self.position[2]) as f32 + f[1] * u + r[1] * v,
                ]
            })
        };
        let (a, b) = (corners(self), corners(other));
        for axis in [
            self.forward,
            [-self.forward[1], self.forward[0]],
            other.forward,
            [-other.forward[1], other.forward[0]],
        ] {
            let span = |c: &[[f32; 2]; 4]| {
                c.iter()
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| {
                        let d = p[0] * axis[0] + p[1] * axis[1];
                        (lo.min(d), hi.max(d))
                    })
            };
            let ((a0, a1), (b0, b1)) = (span(&a), span(&b));
            if a1 < b0 || b1 < a0 {
                return false;
            }
        }
        (self.position[1] - other.position[1]).abs() < 4.0
    }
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
    /// Standing behind the player's vehicle.
    pub queued: bool,
    /// The lane it is on and the distance along it.
    pub edge: u32,
    pub s: f32,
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
    queued: bool,
    /// The lane it came from (`NONE` right after it appeared).
    prev_edge: u32,
    position: [f64; 3],
    forward: [f32; 3],
}

const NO_CAR: Car = Car {
    alive: false,
    edge: NONE,
    s: 0.0,
    speed: 0.0,
    path: [NONE; PATH],
    path_len: 0,
    dead_end: false,
    rng: 1,
    limit: 13.9,
    travelled: 0.0,
    stop_wait: 0.0,
    stop_served: NONE,
    still: 0.0,
    held: false,
    queued: false,
    prev_edge: NONE,
    position: [0.0; 3],
    forward: [0.0, 0.0, -1.0],
};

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
    /// Vehicles standing behind the player right now, and the most at once.
    pub queued: u32,
    pub peak_queued: u32,
    /// Smallest room between a vehicle's front and the parked player's vehicle along its lane, meters.
    pub min_player_gap: f32,
    /// Times a vehicle's rectangle came to overlap the player's: all of them,
    /// and those where the player had been standing (the vehicle drove into it).
    pub touches: u64,
    pub drove_into_player: u64,
    /// Where the last of those happened.
    pub drove_into_at: [f64; 3],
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
    /// Seconds the player has been standing.
    player_still: f32,
    /// Bit per pool slot: its rectangle overlaps the player's now.
    touching: u32,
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
            return (
                [
                    o[0] + f64::from(p[0]),
                    f64::from(p[1]),
                    o[1] + f64::from(p[2]),
                ],
                dir,
            );
        }
        left -= len;
        last = (w[1], dir);
    }
    if pts.len() == 1 {
        last.0 = pts[0];
    }
    (
        [
            o[0] + f64::from(last.0[0]),
            f64::from(last.0[1]),
            o[1] + f64::from(last.0[2]),
        ],
        last.1,
    )
}

/// Whether the last `meters` of a chain of lanes run straight: no piece turned
/// more than 2.5 degrees from the last one. `chain` is in driving order and
/// may start with `NONE` (lane not known); what is known is judged.
fn straight_end(g: &Graph, chain: &[u32], meters: f32) -> bool {
    let mut last: Option<[f32; 2]> = None;
    let mut left = meters;
    for &edge in chain.iter().rev() {
        if edge == NONE {
            break;
        }
        let pts = g.local_points(edge);
        for w in pts.windows(2).rev() {
            let d = [w[1][0] - w[0][0], w[1][2] - w[0][2]];
            let len = d[0].hypot(d[1]);
            if len < 0.05 {
                continue;
            }
            let d = [d[0] / len, d[1] / len];
            let l = *last.get_or_insert(d);
            if (d[0] * l[1] - d[1] * l[0]).abs() > 0.044 || d[0] * l[0] + d[1] * l[1] < 0.0 {
                return false;
            }
            left -= len;
            if left <= 0.0 {
                return true;
            }
        }
    }
    true
}

/// Sweeps the vehicle's oriented rectangle every `SWEEP_STEP` m along `pts` up to
/// `SWEEP` m ahead, returning the distance along `pts` where the front bumper
/// first clears `part` before overlapping.
fn sweep_part(
    part: &Part,
    pts: &[LanePoint],
    kind: Kind,
    lat_margin: f32,
    front_margin: f32,
) -> Option<f32> {
    let mut own = Part {
        position: [0.0; 3],
        forward: [0.0, -1.0],
        front: kind.front + front_margin,
        back: kind.back,
        half_width: kind.half_width + lat_margin,
    };
    let mut d = SWEEP_STEP;
    for w in pts.windows(2) {
        let v = [
            (w[1].position[0] - w[0].position[0]) as f32,
            (w[1].position[2] - w[0].position[2]) as f32,
        ];
        let len = v[0].hypot(v[1]);
        if len < 0.05 {
            continue;
        }
        own.forward = [v[0] / len, v[1] / len];
        while d <= w[1].distance {
            if d > SWEEP {
                return None;
            }
            let t = f64::from((d - w[0].distance) / (w[1].distance - w[0].distance).max(1e-3));
            own.position =
                [0, 1, 2].map(|k| w[0].position[k] + (w[1].position[k] - w[0].position[k]) * t);
            if own.overlaps(part) {
                return Some((d - SWEEP_STEP).max(0.0) + kind.front);
            }
            d += SWEEP_STEP;
        }
    }
    None
}

/// Distance along `pts` where this vehicle must stop for `part`, combining the
/// fine `SWEEP` m oriented-box sweep with the centerline `enters` check beyond it.
fn player_along(part: &Part, pts: &[LanePoint], kind: Kind, away: f32) -> Option<f32> {
    let swept_ran = away < SWEEP + part.front.max(part.back) + 5.0;
    let swept = if swept_ran {
        sweep_part(part, pts, kind, SIDE_ROOM, 0.2)
    } else {
        None
    };
    let far_enters = part
        .enters(kind.half_width + SIDE_ROOM, pts)
        .filter(|&a| !swept_ran || a > SWEEP - 2.0);
    match (far_enters, swept) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Acceleration of the Intelligent Driver Model toward one obstacle.
fn idm(v: f32, v0: f32, accel: f32, gap: f32, lead_speed: f32, standstill: f32) -> f32 {
    let free = 1.0 - (v / v0.max(0.1)).powi(4);
    if !gap.is_finite() {
        return accel * free;
    }
    let want =
        standstill + (v * HEADWAY + v * (v - lead_speed) / (2.0 * (accel * BRAKE).sqrt())).max(0.0);
    accel * (free - (want / gap.max(0.05)).powi(2))
}

impl Sim {
    /// `kinds[i]` describes the model of pool slot `i`; `target` vehicles are kept alive.
    pub fn new(
        graph: Arc<Graph>,
        signals: Arc<SignalSet>,
        kinds: Vec<Kind>,
        target: usize,
        stop_params: Option<(f32, f32)>,
    ) -> Sim {
        let stop_rule = graph
            .names
            .iter()
            .position(|n| n == "stop")
            .map_or(u16::MAX, |i| i as u16);
        let (stop_time, stop_speed) = stop_params.unwrap_or((0.5, 0.5));
        let target = target.min(kinds.len()).min(MAX_VEHICLES);
        Sim {
            graph,
            signals,
            kinds,
            cars: [NO_CAR; MAX_VEHICLES],
            target,
            candidates: Vec::with_capacity(CANDIDATES),
            candidates_at: [f64::NAN; 2],
            time: 0.0,
            rng: 0x9E37_79B9_7F4A_7C15,
            stop_rule,
            stop_time,
            stop_speed,
            ahead: [LanePoint::default(); AHEAD_POINTS],
            player_still: 0.0,
            touching: 0,
            stats: Stats {
                min_gap: f32::INFINITY,
                min_player_gap: f32::INFINITY,
                ..Stats::default()
            },
        }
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
            let (x0, z0) = (
                f64::from(sector.x) * wts_nav::SECTOR_SIZE,
                f64::from(sector.z) * wts_nav::SECTOR_SIZE,
            );
            if x0 > p[0] + reach
                || x0 + wts_nav::SECTOR_SIZE < p[0] - reach
                || z0 > p[1] + reach
                || z0 + wts_nav::SECTOR_SIZE < p[1] - reach
            {
                continue;
            }
            debug_assert!(
                g.edges[sector.edge_start as usize].sector == si as u32 || sector.edge_count == 0
            );
            for edge in sector.edge_start..sector.edge_start + sector.edge_count {
                let e = &g.edges[edge as usize];
                if e.kind != kind::ROAD
                    || e.flags & eflag::MAIN == 0
                    || e.flags & eflag::NOT_ROAD_LANE != 0
                    || e.length < 12.0
                    || e.point_count < 2
                {
                    continue;
                }
                let first = g.points[e.first_point as usize];
                if (x0 + f64::from(first[0]) - p[0]).hypot(z0 + f64::from(first[2]) - p[1]) < reach
                    && self.candidates.len() < CANDIDATES
                {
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
        let near = if self.time < FILL_SECONDS {
            FILL_NEAR
        } else {
            SPAWN_NEAR
        };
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
            let to_player =
                (position[0] - player.position[0]).hypot(position[2] - player.position[2]);
            if to_player < near || to_player > SPAWN_FAR {
                continue;
            }
            if self.cars.iter().any(|c| {
                c.alive && (c.position[0] - position[0]).hypot(c.position[2] - position[2]) < 25.0
            }) {
                continue;
            }
            // A free pool slot, starting from a random one so the models mix.
            let start = self.random() as usize % self.kinds.len();
            let Some(slot) = (0..self.kinds.len())
                .map(|k| (start + k) % self.kinds.len())
                .find(|&k| !self.cars[k].alive)
            else {
                return;
            };
            let e = &self.graph.edges[edge as usize];
            let kph = if self.kinds[slot].truck && e.truck_kph > 0 {
                e.truck_kph
            } else {
                e.speed_kph
            };
            let limit = if kph > 0 { f32::from(kph) / 3.6 } else { 13.9 };
            let seed = self.random() | 1;
            // Never faster than comfortable braking stops it 15 m short of the player or of
            // the nearest vehicle (it may stand at the end of a queue on this lane).
            let nearest = self
                .cars
                .iter()
                .filter(|c| c.alive)
                .map(|c| (c.position[0] - position[0]).hypot(c.position[2] - position[2]))
                .fold(to_player, f64::min);
            let speed = (limit.min(self.kinds[slot].max_speed) * 0.7)
                .min((2.0 * BRAKE * (nearest as f32 - 15.0).max(0.0)).sqrt());
            self.cars[slot] = Car {
                alive: true,
                edge,
                s,
                speed,
                rng: seed,
                limit,
                position,
                forward,
                ..NO_CAR
            };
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
            let last = if car.path_len == 0 {
                car.edge
            } else {
                car.path[car.path_len as usize - 1]
            };
            let ok = |v: &&u32| link::kind(**v) == link::CONTINUE && drivable(g, link::edge(**v));
            let likely = |v: &&u32| {
                g.edges[link::edge(**v) as usize].curve_flags & curve::LOW_PROBABILITY == 0
            };
            let succ = g.successors(last);
            let n_likely = succ.iter().filter(ok).filter(likely).count();
            let n = if n_likely > 0 {
                n_likely
            } else {
                succ.iter().filter(ok).count()
            };
            if n == 0 {
                car.dead_end = true;
                break;
            }
            let pick = xorshift(&mut car.rng) as usize % n;
            let next = if n_likely > 0 {
                succ.iter().filter(ok).filter(likely).nth(pick)
            } else {
                succ.iter().filter(ok).nth(pick)
            };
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
        let parts = &player.parts[..player.count as usize];
        self.player_still = if player.speed.abs() < 0.3 {
            self.player_still + dt
        } else {
            0.0
        };
        let parked = self.player_still >= PARKED;
        let mut queued = 0u32;
        for i in 0..MAX_VEHICLES {
            if !self.cars[i].alive {
                continue;
            }
            self.plan(i);
            let car = self.cars[i];
            let kind_i = self.kinds[i];
            let e = &g.edges[car.edge as usize];
            let kph = if kind_i.truck && e.truck_kph > 0 {
                e.truck_kph
            } else {
                e.speed_kph
            };
            let limit = if kph > 0 {
                f32::from(kph) / 3.6
            } else {
                car.limit
            };
            let reach = (car.speed * 8.0).max(60.0);

            // ---- what is ahead on the path
            // (gap from the front bumper, the obstacle's speed, standstill distance)
            let mut worst = f32::INFINITY;
            let mut desired = limit.min(kind_i.max_speed);
            let mut holds_red = false;
            let mut by_player = false;
            let mut stop_ahead = false;
            let mut obstacles = [(f32::INFINITY, 0.0f32, GAP, 0u8); 4];
            let consider = |gap: f32,
                            speed: f32,
                            standstill: f32,
                            what: u8,
                            obstacles: &mut [(f32, f32, f32, u8); 4]| {
                // Keep the four nearest; the acceleration is taken over all of them below.
                let mut entry = (gap, speed, standstill, what);
                for o in obstacles.iter_mut() {
                    if entry.0 < o.0 {
                        std::mem::swap(o, &mut entry);
                    }
                }
            };
            // The lane ahead as points (bends, the player in the way, where it runs straight).
            let path = car.path;
            let path_len = car.path_len as usize;
            let mut taken = 0usize;
            let mut next = |_: &Graph, _: u32| {
                taken += 1;
                (taken <= path_len).then(|| path[taken - 1])
            };
            let n = g.ahead(car.edge, car.s, reach, &mut next, &mut self.ahead);
            let pts = &self.ahead[..n];
            let body = kind_i.front + kind_i.back;
            // The lane it came from, the one it is on and the planned ones, in driving order.
            let mut chain = [NONE; PATH + 2];
            chain[0] = car.prev_edge;
            chain[1] = car.edge;
            chain[2..2 + path_len].copy_from_slice(&path[..path_len]);
            let mut start = -car.s;
            let mut prev_edge = NONE;
            // Where the lanes of the prefab being crossed start, nearest first: stop points to choose from.
            let mut run = [0.0f32; PATH + 1];
            let mut run_len = 0usize;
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
                            consider(gap, other.speed, GAP, CAR + j as u8, &mut obstacles);
                        }
                    } else if k > 0
                        && other.path_len > 0
                        && other.path[0] == edge
                        && other.edge != prev_edge
                    {
                        // Merging into a lane of this path from another lane: whoever is nearer goes first.
                        let theirs = g.edges[other.edge as usize].length - other.s;
                        if theirs < start || (theirs == start && j < i) {
                            consider(
                                start - theirs - kj.back - kind_i.front,
                                other.speed,
                                GAP,
                                CAR + j as u8,
                                &mut obstacles,
                            );
                        }
                    }
                }
                let same_prefab = prev_edge != NONE && ed.kind == kind::PREFAB && {
                    let p = &g.edges[prev_edge as usize];
                    p.item == ed.item && p.kind == kind::PREFAB
                };
                if !same_prefab {
                    run_len = 0;
                }
                run[run_len] = start;
                run_len += 1;
                if k > 0 {
                    let from_same =
                        same_prefab && g.edges[prev_edge as usize].semaphore == ed.semaphore;
                    if ed.kind == kind::PREFAB && ed.semaphore >= 0 && !from_same {
                        if let Some(sig) = signals.find(g.items[ed.item as usize].uid, ed.semaphore)
                        {
                            // The stop point is where the guarded lane starts. Where the lane bends
                            // just before it (a lane that fans out inside the junction), the vehicle
                            // stops one lane piece earlier, at the last start it can stand straight
                            // behind. A vehicle already past that point has entered the junction
                            // and drives on.
                            let mut at_stop = start;
                            let mut entered = false;
                            for (nth, &b) in run[..run_len].iter().rev().enumerate() {
                                if nth > 0 && b - kind_i.front - STOP_MARGIN < -1.5 {
                                    entered = true;
                                    break;
                                }
                                at_stop = b;
                                // Lane `k - nth` of the path starts at `b`; the lanes before it end there.
                                if straight_end(g, &chain[..k + 1 - nth], body + STOP_MARGIN) {
                                    break;
                                }
                            }
                            let room = at_stop - kind_i.front - STOP_MARGIN;
                            let stop = !entered
                                && match signals.lamp(sig, self.time) {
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
                    if ed.traffic_rule == self.stop_rule
                        && self.stop_rule != u16::MAX
                        && car.stop_served != edge
                    {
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

            // ---- bends, and the player in the way
            let mut bend_speed = f32::INFINITY;
            for w in pts.windows(3) {
                let a = [
                    (w[1].position[0] - w[0].position[0]) as f32,
                    (w[1].position[2] - w[0].position[2]) as f32,
                ];
                let b = [
                    (w[2].position[0] - w[1].position[0]) as f32,
                    (w[2].position[2] - w[1].position[2]) as f32,
                ];
                let (la, lb) = (a[0].hypot(a[1]), b[0].hypot(b[1]));
                if la < 0.5 || lb < 0.5 {
                    continue;
                }
                let turn = ((a[0] * b[1] - a[1] * b[0]) / (la * lb))
                    .clamp(-1.0, 1.0)
                    .asin()
                    .abs();
                let curvature = turn / (0.5 * (la + lb));
                if curvature > 1e-4 {
                    // The speed for the bend, reached by comfortable braking over the distance to it.
                    let there = (LATERAL / curvature).sqrt();
                    let room = (w[1].distance - kind_i.front).max(0.0);
                    bend_speed = bend_speed.min((there * there + 2.0 * BRAKE * room).sqrt());
                }
            }
            desired = desired.min(bend_speed).max(1.0);
            // The player's tractor and trailer: rectangles that block the lane where its
            // centre line passes closer than this vehicle's half width plus some room.
            for part in parts {
                let away = (part.position[0] - car.position[0])
                    .hypot(part.position[2] - car.position[2]) as f32;
                if away > reach + part.front.max(part.back) + 5.0 {
                    continue;
                }
                if let Some(along) = player_along(part, pts, kind_i, away) {
                    let gap = along - kind_i.front;
                    let with = player.speed
                        * (part.forward[0] * car.forward[0] + part.forward[1] * car.forward[2]);
                    consider(gap, with.max(0.0), GAP, 5, &mut obstacles);
                    if parked {
                        self.stats.min_player_gap = self.stats.min_player_gap.min(gap);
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
            let accel = if obstacles[0].3 == 0 {
                free
            } else {
                worst.min(free)
            }
            .clamp(-BRAKE_MAX, kind_i.accel);
            let mut speed = (car.speed + accel * dt).max(0.0);
            if nearest.0 < 0.2 {
                speed = 0.0;
            }
            if speed < 0.5 && nearest.0 < 6.0 {
                holds_red = nearest.1 == 2;
                // Behind the player, or behind a vehicle that stands behind the player.
                by_player = nearest.1 == 5
                    || (nearest.1 >= CAR && self.cars[(nearest.1 - CAR) as usize].queued);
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
                c.prev_edge = c.edge;
                c.edge = c.path[0];
                c.path.copy_within(1.., 0);
                c.path[PATH - 1] = NONE;
                c.path_len -= 1;
            }
            let far = (c.position[0] - player.position[0])
                .hypot(c.position[2] - player.position[2])
                > DESPAWN;
            let ended = gone
                || (c.dead_end
                    && c.path_len == 0
                    && g.edges[c.edge as usize].length - c.s - kind_i.front < 3.0
                    && speed < 0.5);
            if far || ended || c.still > STUCK {
                c.alive = false;
                self.touching &= !(1 << i);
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
            // The body lies along the line through two points of its path, as one on two axles does,
            // not along the lane's direction at one point.
            let lead = if c.s + AXLE <= g.edges[c.edge as usize].length {
                Some(at(g, c.edge, c.s + AXLE).0)
            } else if c.path_len > 0 {
                Some(at(g, c.path[0], c.s + AXLE - g.edges[c.edge as usize].length).0)
            } else {
                None
            };
            let tail = if c.s >= AXLE {
                Some(at(g, c.edge, c.s - AXLE).0)
            } else if c.prev_edge != NONE {
                Some(
                    at(
                        g,
                        c.prev_edge,
                        (g.edges[c.prev_edge as usize].length + c.s - AXLE).max(0.0),
                    )
                    .0,
                )
            } else {
                None
            };
            if let (Some(a), Some(b)) = (tail, lead) {
                let d = [
                    (b[0] - a[0]) as f32,
                    (b[1] - a[1]) as f32,
                    (b[2] - a[2]) as f32,
                ];
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                if len > AXLE {
                    c.forward = d.map(|x| x / len);
                }
            }
            c.held = holds_red;
            c.queued = by_player;
            alive += 1;
            at_red += u32::from(holds_red);
            queued += u32::from(by_player);
            self.stats.behind_player += u64::from(by_player);
            // Contact with the player: this vehicle's rectangle against the tractor's and the trailer's.
            let flat = c.forward[0].hypot(c.forward[2]).max(1e-6);
            let own = Part {
                position: c.position,
                forward: [c.forward[0] / flat, c.forward[2] / flat],
                front: kind_i.front,
                back: kind_i.back,
                half_width: kind_i.half_width,
            };
            let touches = parts.iter().any(|p| own.overlaps(p));
            if touches && self.touching & (1 << i) == 0 {
                self.stats.touches += 1;
                if parked {
                    self.stats.drove_into_player += 1;
                    self.stats.drove_into_at = c.position;
                }
            }
            self.touching = self.touching & !(1 << i) | u32::from(touches) << i;
        }
        for (o, c) in out.iter_mut().zip(&self.cars) {
            *o = Pose {
                alive: c.alive,
                position: c.position,
                forward: c.forward,
                travelled: c.travelled,
                speed: c.speed,
                held: c.alive && c.held,
                queued: c.alive && c.queued,
                edge: c.edge,
                s: c.s,
            };
        }
        self.stats.queued = queued;
        self.stats.peak_queued = self.stats.peak_queued.max(queued);
        self.time += f64::from(dt);
        self.stats.steps += 1;
        self.stats.alive = alive;
        self.stats.peak_alive = self.stats.peak_alive.max(alive);
        self.stats.at_red = at_red;
        self.stats.peak_at_red = self.stats.peak_at_red.max(at_red);
    }

    /// Diagnostic dump (CLI `--queued`, outside the frame loop) for every vehicle
    /// within 40 m of the player or queued behind it, showing exact clearances
    /// and which obstacle rule triggers.
    pub fn diagnose_near_player(&self, player: &Player) -> Vec<String> {
        let g = &*self.graph;
        let parts = &player.parts[..player.count as usize];
        let mut lines = Vec::new();
        let mut ahead = [LanePoint::default(); AHEAD_POINTS];
        for (i, car) in self.cars.iter().enumerate() {
            if !car.alive {
                continue;
            }
            let dist =
                (car.position[0] - player.position[0]).hypot(car.position[2] - player.position[2]);
            if dist > 45.0 && !car.queued {
                continue;
            }
            let kind_i = self.kinds[i];
            let path = car.path;
            let path_len = car.path_len as usize;
            let mut taken = 0usize;
            let mut next = |_: &Graph, _: u32| {
                taken += 1;
                (taken <= path_len).then(|| path[taken - 1])
            };
            let reach = (car.speed * 8.0).max(60.0);
            let n = g.ahead(car.edge, car.s, reach, &mut next, &mut ahead);
            let pts = &ahead[..n];
            let mut detail = String::new();
            for (pi, part) in parts.iter().enumerate() {
                let ent_margin = part.enters(kind_i.half_width + SIDE_ROOM, pts);
                let ent_zero = part.enters(kind_i.half_width, pts);
                let sw_margin = sweep_part(part, pts, kind_i, SIDE_ROOM, 0.2);
                let sw_zero = sweep_part(part, pts, kind_i, 0.0, 0.0);
                use std::fmt::Write;
                let _ = write!(
                    detail,
                    " p{pi}(ent+={:?},ent0={:?},sw+={:?},sw0={:?})",
                    ent_margin, ent_zero, sw_margin, sw_zero
                );
            }
            let e = &g.edges[car.edge as usize];
            lines.push(format!(
                "slot {i:2} hw={:.2} v={:.2} queued={} held={} edge={} (item {} lane {} kind {}) at {:.1},{:.1} d={:.1}m{detail}",
                kind_i.half_width, car.speed, car.queued, car.held, car.edge, e.item, e.lane, e.kind, car.position[0], car.position[2], dist
            ));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line() -> Vec<LanePoint> {
        (0..=10)
            .map(|k| LanePoint {
                position: [0.0, 0.0, -10.0 * f64::from(k)],
                edge: 0,
                distance: 10.0 * k as f32,
            })
            .collect()
    }

    fn part(x: f64, z: f64, forward: [f32; 2]) -> Part {
        Part {
            position: [x, 0.0, z],
            forward,
            front: 2.0,
            back: 6.0,
            half_width: 1.3,
        }
    }

    #[test]
    fn a_lane_enters_the_player_at_its_rear_end() {
        let pts = line();
        // Standing in the lane, looking along it: the rear end is 6 m behind the origin.
        let along = part(0.0, -50.0, [0.0, -1.0]).enters(1.2, &pts).unwrap();
        assert!((along - 44.0).abs() < 1e-3, "{along}");
        // Half in the lane: still in the way of a body 1.2 m to each side.
        assert!(part(2.0, -50.0, [0.0, -1.0]).enters(1.2, &pts).is_some());
        // In the next lane, 3.5 m over: clear.
        assert!(part(3.5, -50.0, [0.0, -1.0]).enters(1.2, &pts).is_none());
        // Across the lane: entered at its side, 1.3 m plus the widening before its axis.
        let across = part(0.0, -50.0, [1.0, 0.0]).enters(1.2, &pts).unwrap();
        assert!((across - 47.5).abs() < 1e-3, "{across}");
        // On a bridge 6 m above: clear.
        let mut high = part(0.0, -50.0, [0.0, -1.0]);
        high.position[1] = 6.0;
        assert!(high.enters(1.2, &pts).is_none());
    }

    #[test]
    fn rectangles_overlap_only_when_they_touch() {
        let a = part(0.0, 0.0, [0.0, -1.0]);
        assert!(a.overlaps(&part(0.0, 7.9, [0.0, -1.0])));
        assert!(!a.overlaps(&part(0.0, 8.1, [0.0, -1.0])));
        assert!(!a.overlaps(&part(2.7, 0.0, [0.0, -1.0])));
        assert!(a.overlaps(&part(2.5, 0.0, [0.0, -1.0])));
        // Turned 45 degrees beside it: the corner reaches over although the origins are 3.2 m apart.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        assert!(a.overlaps(&part(3.2, 2.0, [-s, -s])));
        assert!(!a.overlaps(&part(6.0, 2.0, [-s, -s])));
    }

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

    #[test]
    fn free_adjacent_lane_passes_beside_trailer() {
        // SUV (half_width 1.05 m) in an adjacent lane 2.55 m from trailer center (0.20 m side clearance).
        let trailer = Part {
            position: [0.0, 0.0, -30.0],
            forward: [0.0, -1.0],
            front: 8.1,
            back: 8.2,
            half_width: 1.3,
        };
        let suv = Kind {
            front: 2.3,
            back: 2.3,
            half_width: 1.05,
            truck: false,
            max_speed: 30.0,
            accel: 1.5,
        };
        let pts: Vec<LanePoint> = (0..=12)
            .map(|k| LanePoint {
                position: [2.55, 0.0, -5.0 * f64::from(k)],
                edge: 0,
                distance: 5.0 * k as f32,
            })
            .collect();
        assert!(player_along(&trailer, &pts, suv, 30.0).is_none());

        // Gentle bend next to straight trailer where minimum clearance stays 0.15 m (>= SIDE_ROOM 0.05 m): still passes.
        let bend_pts: Vec<LanePoint> = (0..=12)
            .map(|k| {
                let z = -5.0 * f64::from(k);
                let dz = z + 30.0;
                let x = 2.50 + 0.0015 * dz * dz * 0.1;
                LanePoint {
                    position: [x, 0.0, z],
                    edge: 0,
                    distance: 5.0 * k as f32,
                }
            })
            .collect();
        assert!(player_along(&trailer, &bend_pts, suv, 30.0).is_none());
    }

    #[test]
    fn blocked_lane_stops_behind_trailer_without_overlap() {
        let trailer = Part {
            position: [0.0, 0.0, -40.0],
            forward: [0.0, -1.0],
            front: 8.1,
            back: 8.2,
            half_width: 1.3,
        };
        let suv = Kind {
            front: 2.3,
            back: 2.3,
            half_width: 1.05,
            truck: false,
            max_speed: 30.0,
            accel: 1.5,
        };
        let mut s = 0.0f32;
        let mut v = 18.0f32;
        for _ in 0..600 {
            let pts: Vec<LanePoint> = (0..=14)
                .map(|k| LanePoint {
                    position: [0.0, 0.0, -f64::from(s) - 5.0 * f64::from(k)],
                    edge: 0,
                    distance: 5.0 * k as f32,
                })
                .collect();
            let away = (-40.0 + f64::from(s)).abs() as f32;
            let gap =
                player_along(&trailer, &pts, suv, away).map_or(f32::INFINITY, |a| a - suv.front);
            let a = idm(v, 20.0, suv.accel, gap, 0.0, GAP).clamp(-BRAKE_MAX, suv.accel);
            v = (v + a / 30.0).max(0.0);
            s += v / 30.0;
        }
        assert!(v < 0.05, "expected stop in blocked lane, v={v}");
        let car_box = Part {
            position: [0.0, 0.0, -f64::from(s)],
            forward: [0.0, -1.0],
            front: suv.front,
            back: suv.back,
            half_width: suv.half_width,
        };
        assert!(
            !car_box.overlaps(&trailer),
            "car overlapped trailer at s={s}"
        );
    }

    #[test]
    fn encroaching_curve_stops_before_corner_clip() {
        let trailer = Part {
            position: [0.0, 0.0, -25.0],
            forward: [0.0, -1.0],
            front: 8.1,
            back: 8.2,
            half_width: 1.3,
        };
        let suv = Kind {
            front: 2.3,
            back: 2.3,
            half_width: 1.05,
            truck: false,
            max_speed: 30.0,
            accel: 1.5,
        };
        let pts: Vec<LanePoint> = (0..=10)
            .map(|k| {
                let z = -4.0 * f64::from(k);
                // Starts 2.60 m to the right, then sweeps inward to 2.00 m beside the trailer (< 2.35 m contact).
                let x = 2.60 - 0.06 * f64::from(k);
                LanePoint {
                    position: [x, 0.0, z],
                    edge: 0,
                    distance: 4.0 * k as f32,
                }
            })
            .collect();
        let along =
            player_along(&trailer, &pts, suv, 25.0).expect("encroaching curve must trigger stop");
        assert!(
            along > suv.front && along < 25.0,
            "unexpected stop distance {along}"
        );
    }
}

//! Headless check of the drivable truck. Prints one table.
//!
//! ```text
//! drive_test [--game DIR] [--cook DIR] [--cache DIR] [--route FILE] [--truck NAME]
//!            [--chassis NAME] [--engine NAME] [--transmission NAME] [--jobs N] [--start-point I]
//! ```
//!
//! Scenarios (each starts a fresh truck and records its input log):
//! 1. `rest`: on the road at a point of the bench route (Barstow area, real
//!    map collision), parking brake on, 30 s.
//! 2. `straight`: level strip. Full throttle from rest: 0 to 60 mph, then on
//!    until the speed stops rising (top speed).
//! 3. `brake`: level strip. Up to 60 mph, then full brake to a stop.
//! 4. `circle`: level strip. 20 mph, then steering held for a 30 m radius.
//!
//! Every tick of every scenario is checked for a blow-up (a value that is not
//! finite, or the truck far above the ground), for falling through the ground,
//! and for heap allocations inside `Truck::tick` (a counting allocator).
//!
//! After recording, every log is replayed once with a one-worker job pool and
//! the replay hashes are compared.
//!
//! Exit code 0 when every check passes, 1 otherwise.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rapier3d::math::{Rotation as Quat, Vector as Vec3};
use wts_cook::Store;
use wts_drive::collision::{CollisionView, CollisionWorld, SectorCollision, sector_of};
use wts_drive::truck::SteeringMode;
use wts_drive::{SUBSTEPS, TICK_HZ, Truck, TruckChoice, TruckSpec, TruckState, Tuning};
use wts_formats::defs::WorldDefs;
use wts_formats::vfs::Vfs;
use wts_input::{Controls, InputLog, InputPlayer};
use wts_jobs::Jobs;
use wts_stream::SectorId;
use wts_world::SectorBuilder;

const MPH: f32 = 0.44704;
const FT: f64 = 3.28084;
const HZ: u64 = TICK_HZ as u64;

thread_local! {
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

/// Counts this thread's heap allocations (and reallocations).
struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|c| c.set(c.get() + 1));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn allocations() -> u64 {
    ALLOCATIONS.with(Cell::get)
}

fn take(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}

/// Something that hands out the ground for a tick.
trait Ground {
    fn view(&mut self, pos: [f64; 3], vel: [f32; 3]) -> CollisionView;
}

/// The real map: sector packages built or read on jobs, collision made from them.
struct Map {
    jobs: Jobs,
    builder: SectorBuilder,
    store: Arc<Store>,
    world: CollisionWorld,
    stalls: u32,
    stall_ms: f64,
    loads: Vec<(SectorId, u32, f32)>,
}

struct Shared {
    vfs: Arc<Vfs>,
    defs: Arc<WorldDefs>,
    cook: PathBuf,
    cache: PathBuf,
    map: String,
}

impl Map {
    fn open(shared: &Shared, workers: usize) -> Result<Map> {
        let jobs = Jobs::new(workers);
        let index = shared.cook.join("index.wtsi");
        let builder = SectorBuilder::new(shared.vfs.clone(), shared.defs.clone(), &index, &jobs, &shared.map, &shared.cache)?;
        let mut world = CollisionWorld::new();
        world.set_known(builder.sectors());
        Ok(Map { jobs, builder, store: Arc::new(wts_cook::open(&index)?), world, stalls: 0, stall_ms: 0.0, loads: Vec::new() })
    }

    fn request(&mut self, pos: [f64; 3]) {
        let missing: Vec<SectorId> = self.world.missing(pos).collect();
        for id in missing {
            let b = self.builder.clone();
            self.world.submit(&self.jobs, id, Some(self.store.clone()), move || b.build(id).map(Arc::new));
        }
    }

    fn poll(&mut self) {
        if self.world.poll() > 0 {
            for id in self.world.loaded().collect::<Vec<_>>() {
                if !self.loads.iter().any(|l| l.0 == id) {
                    let c = &self.world.get(id).expect("listed as loaded");
                    self.loads.push((id, c.triangles, c.build_ms));
                }
            }
        }
    }

    /// Lets the builds in flight finish before the pool goes away.
    fn finish(mut self) -> Self {
        while self.world.pending() > 0 {
            self.world.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        self
    }
}

impl Ground for Map {
    fn view(&mut self, pos: [f64; 3], vel: [f32; 3]) -> CollisionView {
        self.poll();
        // Ask early for what lies ahead, drop what is far behind.
        let speed = (vel[0] * vel[0] + vel[2] * vel[2]).sqrt();
        if speed > 1.0 {
            for ahead in [800.0, 1600.0, 2400.0] {
                let k = ahead / f64::from(speed);
                self.request([pos[0] + f64::from(vel[0]) * k, pos[1], pos[2] + f64::from(vel[2]) * k]);
            }
        }
        let here = sector_of(pos[0], pos[2]);
        for id in self.world.loaded().collect::<Vec<_>>() {
            if (id.x - here.x).abs() > 1 || (id.z - here.z).abs() > 1 {
                self.world.remove(id);
            }
        }
        self.request(pos);
        if let Some(v) = self.world.view(pos) {
            return v;
        }
        // A needed sector is not in yet: the simulation waits (no tick is run).
        let started = Instant::now();
        self.stalls += 1;
        loop {
            std::thread::sleep(Duration::from_millis(1));
            self.poll();
            if let Some(v) = self.world.view(pos) {
                self.stall_ms += started.elapsed().as_secs_f64() * 1000.0;
                return v;
            }
        }
    }
}


/// A level strip of ground, 4 km wide and 24 km long, in sectors far from the map.
struct Pad {
    world: CollisionWorld,
}

const PAD_X: i32 = 200;
const PAD_Z: std::ops::RangeInclusive<i32> = 195..=200;
/// Start of the strip runs: near the +Z end, looking along -Z.
const PAD_START: [f64; 3] = [802_000.0, 0.02, 803_500.0];

impl Pad {
    fn new() -> Pad {
        let v = [[0.0, 0.0, 0.0], [4000.0, 0.0, 0.0], [4000.0, 0.0, 4000.0], [0.0, 0.0, 4000.0]];
        let mut world = CollisionWorld::new();
        world.set_known(PAD_Z.map(|z| SectorId::new(PAD_X, z)));
        for z in PAD_Z {
            let origin = [f64::from(PAD_X) * 4000.0, 0.0, f64::from(z) * 4000.0];
            world.insert(SectorCollision::from_triangles(SectorId::new(PAD_X, z), origin, &v, &[[0, 2, 1], [0, 3, 2]]));
        }
        Pad { world }
    }
}

impl Ground for Pad {
    fn view(&mut self, pos: [f64; 3], _vel: [f32; 3]) -> CollisionView {
        self.world.view(pos).expect("the strip is always loaded")
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Rest,
    Straight,
    Brake,
    Circle,
}

struct Recorded {
    kind: Kind,
    position: [f64; 3],
    heading: [f64; 2],
    log: InputLog,
    hash: u64,
}

/// What every tick is checked for.
#[derive(Default)]
struct Health {
    ticks: u64,
    allocations: u64,
    /// Height of the chassis origin over the ground under it: lowest and highest seen.
    low: f32,
    high: f32,
    body_touched: u64,
    first_bad: Option<String>,
}

/// Runs a truck until `input` returns None. Returns the log and the hash.
#[allow(clippy::too_many_arguments)]
fn simulate(
    ground: &mut dyn Ground,
    spec: &TruckSpec,
    kind: Kind,
    position: [f64; 3],
    heading: [f64; 2],
    mut input: impl FnMut(&TruckState) -> Option<Controls>,
    mut observe: impl FnMut(&TruckState),
    health: &mut Health,
    mut timing: Option<&mut Vec<u32>>,
) -> (InputLog, u64) {
    let mut truck = Truck::new(spec.clone(), Tuning::default(), position, heading);
    if kind == Kind::Circle {
        // The circle holds a road-wheel angle, so it steers like a steering wheel.
        truck.set_steering_mode(SteeringMode::Absolute);
    }
    let mut log = InputLog::new(TICK_HZ);
    let mut state = TruckState { position, ..TruckState::default() };
    while let Some(c) = input(&state) {
        let view = ground.view(truck.position(), state.velocity);
        let c = log.push(c);
        let before = allocations();
        let started = Instant::now();
        state = truck.tick(c, &view);
        let ns = started.elapsed().as_nanos();
        health.allocations += allocations() - before;
        health.ticks += 1;
        if let Some(t) = timing.as_deref_mut() {
            t.push(ns.min(u128::from(u32::MAX)) as u32);
        }
        let p = state.position;
        let finite = p.iter().all(|v| v.is_finite()) && state.velocity.iter().chain(&state.angular_velocity).chain(&state.orientation).all(|v| v.is_finite()) && state.rpm.is_finite();
        let height = view.cast([p[0], p[1] + 3.0, p[2]], [0.0, -1.0, 0.0], 50.0).map(|h| h.distance - 3.0);
        let bad = if !finite {
            Some("a value that is not finite")
        } else if height.is_none_or(|h| h < -0.3) {
            Some("fell through the ground")
        } else if height.is_some_and(|h| h > 3.0) || state.speed.abs() > 80.0 {
            Some("blew up (thrown off the ground or over 80 m/s)")
        } else {
            None
        };
        if let Some(h) = height {
            (health.low, health.high) = (health.low.min(h), health.high.max(h));
        }
        health.body_touched += u64::from(state.flags & 4 != 0);
        if let (Some(b), None) = (bad, &health.first_bad) {
            health.first_bad = Some(format!("{kind:?} at {:.2} s: {b}", state.tick as f32 / HZ as f32));
        }
        if bad.is_some() {
            break;
        }
        observe(&state);
    }
    (log, truck.replay_hash().0)
}

fn quat(s: &TruckState) -> Quat {
    Quat::from_array(s.orientation)
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// One line of the result table.
struct Row {
    check: &'static str,
    measured: String,
    limit: String,
    pass: Option<bool>,
}

fn row(check: &'static str, measured: String, limit: &str, pass: Option<bool>) -> Row {
    Row { check, measured, limit: limit.to_string(), pass }
}

/// The points of a bench route file and its map name.
fn route_points(path: &Path) -> Result<(Vec<[f64; 3]>, String)> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).with_context(|| path.display().to_string())?)?;
    let points: Vec<[f64; 3]> =
        v["points"].as_array().context("route has no points")?.iter().filter_map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?, p.get(2)?.as_f64()?])).collect();
    anyhow::ensure!(points.len() >= 2, "route has fewer than two points");
    Ok((points, v["map"].as_str().unwrap_or("usa").to_string()))
}

fn main() -> Result<()> {
    wts_trace::init("main");
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let game = take(&mut args, "--game").or_else(|| std::env::var("WTS_GAME").ok()).unwrap_or_else(|| "F:/Steam/steamapps/common/American Truck Simulator".into());
    let cook = PathBuf::from(take(&mut args, "--cook").unwrap_or_else(|| "A:/dev/cache/wts-cook".into()));
    let cache = PathBuf::from(take(&mut args, "--cache").unwrap_or_else(|| "A:/dev/cache/wts-world".into()));
    let route_path = take(&mut args, "--route").map_or_else(|| repo.join("bench/route-ats-gate.json"), PathBuf::from);
    let truck_name = take(&mut args, "--truck").unwrap_or_else(|| "kenworth.w900".into());
    let chassis = take(&mut args, "--chassis").unwrap_or_else(|| "6x4_mid".into());
    let engine = take(&mut args, "--engine").unwrap_or_else(|| "isx15_550".into());
    let transmission = take(&mut args, "--transmission").unwrap_or_else(|| "18_speed_retarder".into());
    let workers: usize = take(&mut args, "--jobs").and_then(|a| a.parse().ok()).unwrap_or(0);
    let start_point: usize = take(&mut args, "--start-point").and_then(|a| a.parse().ok()).unwrap_or(0);

    let vfs = Arc::new(Vfs::open(Path::new(&game)).with_context(|| game.clone())?);
    let spec = TruckSpec::load(&vfs, &TruckChoice { truck: &truck_name, chassis: Some(&chassis), engine: Some(&engine), transmission: Some(&transmission) })
        .or_else(|_| TruckSpec::load(&vfs, &TruckChoice { truck: &truck_name, ..TruckChoice::default() }))?;
    println!("truck {} / {} / {} / {}", spec.truck, spec.chassis, spec.engine.name, spec.gearbox.name);
    println!(
        "  kerb mass {:.0} kg, wheelbase {:.2} m, engine {:.0} N m, idle {:.0}, limit {:.0} rpm, {} forward gears, final drive {:.2}, shift time {:.2} s",
        spec.mass_kg,
        spec.wheelbase(),
        spec.engine.torque_nm,
        spec.engine.rpm_idle,
        spec.engine.rpm_limit,
        spec.gearbox.forward.len(),
        spec.gearbox.final_drive,
        spec.gearbox.shift_time
    );
    for a in &spec.axles {
        println!(
            "  axle z {:+.2} m, half track {:.2} m, tire radius {:.3} m, {} kg, travel left {:.3} m{}{}{}",
            a.z,
            a.half_track,
            a.radius,
            a.kerb_load_kg,
            a.residual_travel,
            if a.steered { ", steered" } else { "" },
            if a.powered { ", powered" } else { "" },
            if a.dual { ", dual" } else { "" }
        );
    }
    for n in &spec.notes {
        println!("  note: {n}");
    }

    let (points, map_name) = route_points(&route_path)?;
    let shared = Shared { defs: Arc::new(WorldDefs::load(&vfs)), vfs, cook, cache, map: map_name };
    let mut rows: Vec<Row> = Vec::new();
    let mut recorded: Vec<Recorded> = Vec::new();
    let mut tick_ns: Vec<u32> = Vec::new();
    let mut health = Health { low: f32::MAX, high: f32::MIN, ..Health::default() };
    let mut probe = Truck::new(spec.clone(), Tuning::default(), PAD_START, [0.0, -1.0]);
    // The first tick of the process is counted on its own: one-time setup shows up there.
    let first_tick_allocations = {
        let view = Pad::new().world.view(PAD_START).expect("the strip is always loaded");
        let before = allocations();
        probe.tick(Controls::default(), &view);
        allocations() - before
    };
    println!("  mass on the road {:.0} kg (kerb, fuel, cabin)", probe.mass());

    // The map start: on the route, set down on the ground found under it.
    let mut map = Map::open(&shared, workers)?;
    let at = start_point.min(points.len() - 2);
    let (p0, p1) = (points[at], points[at + 1]);
    let heading = [p1[0] - p0[0], p1[2] - p0[2]];
    let ground_y = {
        let view = map.view(p0, [0.0; 3]);
        let hit = view.cast([p0[0], p0[1] + 30.0, p0[2]], [0.0, -1.0, 0.0], 200.0).context("no ground under the route start")?;
        p0[1] + 30.0 - f64::from(hit.distance)
    };
    let map_start = [p0[0], ground_y + 0.05, p0[2]];
    println!("route start: point {at} at ({:.1}, {:.1}, {:.1}), ground at y {:.2}", p0[0], p0[1], p0[2], ground_y);

    // 1. Rest on the road.
    {
        let limits: Vec<(f32, f32)> = (0..spec.axles.len() * 2).map(|i| probe.suspension_limits(i)).collect();
        let (mut settle_tick, mut at_2s, mut at_end) = (0u64, map_start, map_start);
        let (mut worst_margin, mut travel) = (f32::MAX, (f32::MAX, f32::MIN));
        let (log, hash) = simulate(
            &mut map,
            &spec,
            Kind::Rest,
            map_start,
            heading,
            |s| (s.tick < 30 * HZ).then_some(Controls { parking_brake: true, ..Controls::default() }),
            |s| {
                if Vec3::from(s.velocity).length() > 0.01 {
                    settle_tick = s.tick;
                }
                if s.tick == 2 * HZ {
                    at_2s = s.position;
                }
                if s.tick >= 2 * HZ {
                    for (i, l) in limits.iter().enumerate() {
                        let x = s.suspension[i];
                        worst_margin = worst_margin.min(x.min(l.1 - x));
                        travel = (travel.0.min(x), travel.1.max(x));
                    }
                }
                at_end = s.position;
            },
            &mut health,
            Some(&mut tick_ns),
        );
        let settle = settle_tick as f32 / HZ as f32;
        let drift_cm = dist(at_2s, at_end) * 100.0;
        rows.push(row("rest: settles (speed under 1 cm/s for good)", format!("{settle:.2} s"), "<= 2 s", Some(settle <= 2.0)));
        rows.push(row(
            "rest: suspension inside its travel after 2 s",
            format!("{:.3} to {:.3} m, nearest limit {:.3} m away (design load at {:.3} m, fully compressed at {:.3} m, front)", travel.0, travel.1, worst_margin, limits[0].0, limits[0].1),
            "> 0 m from full droop and full compression",
            Some(worst_margin > 0.0),
        ));
        rows.push(row("rest: drift from 2 s to 30 s", format!("{drift_cm:.3} cm"), "< 1 cm", Some(drift_cm < 1.0)));
        recorded.push(Recorded { kind: Kind::Rest, position: map_start, heading, log, hash });
    }
    drop(map.finish());

    let radius = spec.axles.iter().find(|a| a.powered).map_or(0.5, |a| a.radius);
    let driven = spec.axles.iter().position(|a| a.powered).unwrap_or(0) * 2;

    // 2. Full throttle from rest to top speed, on the strip.
    {
        let mut pad = Pad::new();
        let launch = 2 * HZ;
        let (mut t30, mut t60, mut d60) = (None, None, 0.0f64);
        let mut launch_pos = PAD_START;
        let mut shifts: Vec<(f32, i32, i32)> = Vec::new();
        let (mut gear, mut max_slip, mut top, mut top_rpm, mut top_gear) = (0, 0.0f32, 0.0f32, 0.0f32, 0);
        let (mut sample, mut done, mut end_t) = (0.0f32, false, 0.0f32);
        let (log, hash) = simulate(
            &mut pad,
            &spec,
            Kind::Straight,
            PAD_START,
            [0.0, -1.0],
            |s| {
                if s.tick < launch {
                    return Some(Controls { brake: 1.0, ..Controls::default() });
                }
                // Top speed: the speed gained less than 0.05 m/s over the last 10 s.
                if s.tick > launch && (s.tick - launch) % (10 * HZ) == 0 {
                    done = s.speed - sample < 0.05 || s.tick - launch >= 400 * HZ;
                    sample = s.speed;
                }
                (!done).then_some(Controls { throttle: 1.0, ..Controls::default() })
            },
            |s| {
                if s.tick == launch {
                    (launch_pos, gear) = (s.position, s.gear);
                }
                if s.tick <= launch {
                    return;
                }
                let t = (s.tick - launch) as f32 / HZ as f32;
                end_t = t;
                if s.gear != gear {
                    shifts.push((t, gear, s.gear));
                    gear = s.gear;
                }
                if s.speed > 2.0 {
                    max_slip = max_slip.max((s.wheel_speed[driven] * radius - s.speed) / s.speed);
                }
                if t30.is_none() && s.speed >= 30.0 * MPH {
                    t30 = Some(t);
                }
                if t60.is_none() && s.speed >= 60.0 * MPH {
                    (t60, d60) = (Some(t), dist(launch_pos, s.position));
                }
                if s.speed > top {
                    (top, top_rpm, top_gear) = (s.speed, s.rpm, s.gear);
                }
            },
            &mut health,
            Some(&mut tick_ns),
        );
        println!("straight shifts: {}", shifts.iter().map(|(t, a, b)| format!("{a}>{b} at {t:.1} s")).collect::<Vec<_>>().join(", "));
        rows.push(row(
            "straight: 0 to 60 mph, full throttle, no trailer",
            match t60 {
                Some(t) => format!("{t:.1} s over {:.0} ft; 0 to 30 mph {:.1} s; {} shifts; peak drive-wheel slip over 2 m/s {:.0}%", d60 * FT, t30.unwrap_or(0.0), shifts.len(), max_slip * 100.0),
                None => "60 mph not reached".into(),
            },
            "reported",
            Some(t60.is_some()),
        ));
        rows.push(row(
            "straight: top speed",
            format!("{:.1} mph in gear {top_gear} at {top_rpm:.0} rpm, {end_t:.0} s after launch", top / MPH),
            "reported; speed gain under 0.05 m/s in 10 s",
            Some(end_t < 399.0),
        ));
        recorded.push(Recorded { kind: Kind::Straight, position: PAD_START, heading: [0.0, -1.0], log, hash });
    }

    // 3. Up to 60 mph, then full brake to a stop.
    {
        let mut pad = Pad::new();
        let (mut phase, mut done_tick) = (0, 0u64);
        let (mut brake_tick, mut brake_pos, mut brake_speed, mut brake_fwd) = (0u64, PAD_START, 0.0f32, Vec3::NEG_Z);
        let (mut stop_pos, mut stop_tick, mut yaw_dev, mut min_ratio) = (PAD_START, 0u64, 0.0f32, 1.0f32);
        let (log, hash) = simulate(
            &mut pad,
            &spec,
            Kind::Brake,
            PAD_START,
            [0.0, -1.0],
            |s| {
                if phase == 0 && (s.speed >= 60.0 * MPH || s.tick > 180 * HZ) {
                    phase = 1;
                }
                if phase == 1 && s.speed < 0.05 {
                    (phase, done_tick) = (2, s.tick);
                }
                match phase {
                    0 => Some(Controls { throttle: 1.0, ..Controls::default() }),
                    1 => Some(Controls { brake: 1.0, ..Controls::default() }),
                    _ => (s.tick < done_tick + HZ).then_some(Controls { brake: 1.0, ..Controls::default() }),
                }
            },
            |s| {
                if s.brake < 0.5 {
                    // The state before the first braked tick is where braking starts.
                    (brake_tick, brake_pos, brake_speed, brake_fwd) = (s.tick, s.position, s.speed, quat(s) * Vec3::NEG_Z);
                } else if s.speed.abs() >= 0.05 && stop_tick == 0 {
                    stop_pos = s.position;
                    yaw_dev = yaw_dev.max((quat(s) * Vec3::NEG_Z).dot(brake_fwd).clamp(-1.0, 1.0).acos().to_degrees());
                    if s.speed > 3.0 {
                        for i in 0..s.wheel_count as usize {
                            min_ratio = min_ratio.min(s.wheel_speed[i] * spec.axles[i / 2].radius / s.speed);
                        }
                    }
                } else if stop_tick == 0 {
                    (stop_pos, stop_tick) = (s.position, s.tick);
                }
            },
            &mut health,
            Some(&mut tick_ns),
        );
        let d = dist(brake_pos, stop_pos);
        let t = stop_tick.saturating_sub(brake_tick) as f32 / HZ as f32;
        let g = if d > 0.0 { brake_speed * brake_speed / (2.0 * d as f32 * 9.81) } else { 0.0 };
        rows.push(row(
            "brake: full brake from 60 mph to a stop, no trailer",
            format!("{:.0} ft ({d:.1} m) in {t:.2} s from {:.1} mph; mean {g:.2} g; heading change {yaw_dev:.2} deg; lowest wheel speed over road speed {min_ratio:.2}", d * FT, brake_speed / MPH),
            "reported; stops, heading within 5 deg",
            Some(stop_tick > 0 && brake_speed >= 59.0 * MPH && yaw_dev < 5.0),
        ));
        recorded.push(Recorded { kind: Kind::Brake, position: PAD_START, heading: [0.0, -1.0], log, hash });
    }

    // 4. 20 mph, then a 30 m circle.
    {
        let mut pad = Pad::new();
        let target = 20.0 * MPH;
        let steer = (spec.wheelbase() / 30.0).atan() / probe.steer_limit(0.0);
        let turn_tick = Cell::new(0u64);
        let mut n = 0u32;
        let (mut sum_v, mut sum_yaw, mut min_up, mut sum_slide) = (0.0f64, 0.0f64, 1.0f32, 0.0f64);
        let (log, hash) = simulate(
            &mut pad,
            &spec,
            Kind::Circle,
            PAD_START,
            [0.0, -1.0],
            |s| {
                if turn_tick.get() == 0 && s.speed >= target {
                    turn_tick.set(s.tick.max(1));
                }
                if s.tick > 120 * HZ || (turn_tick.get() > 0 && s.tick >= turn_tick.get() + 30 * HZ) {
                    return None;
                }
                let throttle = (0.5 * (target - s.speed) + 0.1).clamp(0.0, 1.0);
                Some(Controls { throttle, steer: if turn_tick.get() > 0 { steer } else { 0.0 }, ..Controls::default() })
            },
            |s| {
                let q = quat(s);
                min_up = min_up.min((q * Vec3::Y).y);
                // The last 10 s of the 30 s turn.
                if turn_tick.get() > 0 && s.tick >= turn_tick.get() + 20 * HZ {
                    n += 1;
                    sum_v += f64::from(s.speed);
                    sum_yaw += f64::from(s.angular_velocity[1]);
                    sum_slide += f64::from(Vec3::from(s.velocity).dot(q * Vec3::X));
                }
            },
            &mut health,
            Some(&mut tick_ns),
        );
        let (v, yaw, slide) = (sum_v / f64::from(n.max(1)), (sum_yaw / f64::from(n.max(1))).abs(), sum_slide / f64::from(n.max(1)));
        let lat_g = v * yaw / 9.81;
        let held = if yaw > 1e-6 { v / yaw } else { f64::INFINITY };
        rows.push(row(
            "circle: steering held for a 30 m radius at 20 mph, last 10 s of 30 s",
            format!("{lat_g:.3} g lateral at {:.1} mph; radius held {held:.1} m ({:.0} ft); sideways speed at the origin {slide:.2} m/s; most lean {:.1} deg", v / f64::from(MPH), held * FT, min_up.clamp(-1.0, 1.0).acos().to_degrees()),
            "reported; radius 30 m +/- 20 %, upright",
            Some(n > 0 && (held - 30.0).abs() < 6.0 && min_up > 0.9),
        ));
        recorded.push(Recorded { kind: Kind::Circle, position: PAD_START, heading: [0.0, -1.0], log, hash });
    }

    // Every tick of the four runs.
    rows.push(row(
        "no blow-up, no fall-through (every tick of the four runs)",
        match &health.first_bad {
            Some(b) => b.clone(),
            None => format!("none; origin {:.3} to {:.3} m over the ground; body touched the ground on {} ticks", health.low, health.high, health.body_touched),
        },
        "none, body never touches",
        Some(health.first_bad.is_none() && health.body_touched == 0),
    ));
    rows.push(row(
        "heap allocations inside Truck::tick",
        format!("{} over {} ticks; the first tick of the process made {first_tick_allocations}", health.allocations, health.ticks),
        "0, the first tick included",
        Some(health.allocations == 0 && first_tick_allocations == 0),
    ));
    tick_ns.sort_unstable();
    let pick = |q: f64| f64::from(tick_ns[((tick_ns.len() - 1) as f64 * q) as usize]) / 1e6;
    rows.push(row(
        "tick cost",
        format!("median {:.4} ms, p99 {:.4} ms, worst {:.3} ms over {} ticks ({} Hz, {} sub-steps)", pick(0.5), pick(0.99), pick(1.0), tick_ns.len(), TICK_HZ, SUBSTEPS),
        "reported",
        None,
    ));

    // Replay with a different job pool (one worker): hashes must match bit for bit.
    let mut same = true;
    let mut hashes = Vec::new();
    {
        let mut map = Map::open(&shared, 1)?;
        let mut unused = Health::default();
        for r in &recorded {
            let mut player = InputPlayer::new(&r.log);
            let mut pad = Pad::new();
            let ground: &mut dyn Ground = if r.kind == Kind::Rest { &mut map } else { &mut pad };
            let (_, hash) = simulate(ground, &spec, r.kind, r.position, r.heading, |_| player.next(), |_| {}, &mut unused, None);
            same &= hash == r.hash;
            hashes.push(format!("{hash:016x}"));
        }
        drop(map.finish());
    }
    println!("recorded hashes (rest, straight, brake, circle): {}", recorded.iter().map(|r| format!("{:016x}", r.hash)).collect::<Vec<_>>().join(" "));
    println!("replayed hashes, one worker:                    {}", hashes.join(" "));
    rows.push(row("replay hash: every log replayed with a one-worker pool equals its recording", if same { "identical".into() } else { "DIFFERENT".into() }, "identical", Some(same)));

    println!();
    println!("| Check | Measured | Limit | Result |");
    println!("|---|---|---|---|");
    let mut ok = true;
    for r in &rows {
        let result = match r.pass {
            Some(true) => "pass",
            Some(false) => {
                ok = false;
                "FAIL"
            }
            None => "-",
        };
        println!("| {} | {} | {} | {result} |", r.check, r.measured, r.limit);
    }
    let _ = sector_of;
    std::process::exit(i32::from(!ok));
}

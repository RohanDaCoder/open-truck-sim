//! Headless check of the drivable truck. Prints one table.
//!
//! ```text
//! drive_test [--game DIR] [--cook DIR] [--cache DIR] [--route FILE]
//!            [--truck NAME] [--jobs N] [--route-seconds S] [--start-point I]
//! ```
//!
//! Scenarios (each starts a fresh truck and records its input log):
//! 1. `rest`: on the road at a point of the bench route (Barstow area, real
//!    map collision), parking brake on, 62 s.
//! 2. `straight`: flat test pad. Full throttle from rest to 60 mph, then
//!    full brake to a stop.
//! 3. `circle`: flat test pad. 20 mph, then steering held for a 30 m radius.
//! 4. `route`: real map. A scripted driver follows the bench route for 10
//!    minutes.
//!
//! The pad is used for 2 and 3 because the numbers asked for (0-60 time,
//! stopping distance, radius held) need level ground and no bends; it goes
//! through the same collision code as the map, at a far-away `f64` origin.
//!
//! After recording, every log is replayed five times (job pools of 1, 8 and
//! 32 workers, then two more runs) and the replay hashes are compared.
//!
//! Exit code 0 when every check passes, 1 otherwise.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rapier3d::math::{Rotation as Quat, Vector as Vec3};
use wts_cook::Store;
use wts_drive::collision::{CollisionView, CollisionWorld, REACH, SectorCollision, sector_of};
use wts_drive::{TICK_HZ, Truck, TruckChoice, TruckSpec, TruckState, Tuning};
use wts_formats::defs::WorldDefs;
use wts_formats::vfs::Vfs;
use wts_input::{Controls, InputLog, InputPlayer};
use wts_jobs::Jobs;
use wts_stream::SectorId;
use wts_world::SectorBuilder;

const MPH: f32 = 0.44704;
const HZ: u64 = TICK_HZ as u64;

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

/// A level square of ground, 3,800 m a side, in a sector far from the map.
struct Pad {
    world: CollisionWorld,
}

const PAD_SECTOR: SectorId = SectorId::new(200, 200);
const PAD_ORIGIN: [f64; 3] = [800_000.0, 0.0, 800_000.0];

impl Pad {
    fn new() -> Pad {
        let v = [[100.0, 0.0, 100.0], [3900.0, 0.0, 100.0], [3900.0, 0.0, 3900.0], [100.0, 0.0, 3900.0]];
        let mut world = CollisionWorld::new();
        world.set_known([PAD_SECTOR]);
        world.insert(SectorCollision::from_triangles(PAD_SECTOR, PAD_ORIGIN, &v, &[[0, 2, 1], [0, 3, 2]]));
        Pad { world }
    }
}

impl Ground for Pad {
    fn view(&mut self, pos: [f64; 3], _vel: [f32; 3]) -> CollisionView {
        self.world.view(pos).expect("the pad is always loaded")
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Rest,
    Straight,
    Circle,
    Route,
}

struct Recorded {
    kind: Kind,
    position: [f64; 3],
    heading: [f64; 2],
    log: InputLog,
    hash: u64,
}

/// Runs a truck until `input` returns None. Returns the log and the hash.
fn simulate(
    ground: &mut dyn Ground,
    spec: &TruckSpec,
    position: [f64; 3],
    heading: [f64; 2],
    mut input: impl FnMut(&TruckState, &Truck) -> Option<Controls>,
    mut observe: impl FnMut(&TruckState, &Truck, &CollisionView),
    mut timing: Option<&mut Vec<u32>>,
) -> (InputLog, u64) {
    let mut truck = Truck::new(spec.clone(), Tuning::default(), position, heading);
    let mut log = InputLog::new(TICK_HZ);
    let mut state = TruckState { position, ..TruckState::default() };
    while let Some(c) = input(&state, &truck) {
        let view = ground.view(truck.position(), state.velocity);
        let c = log.push(c);
        let started = Instant::now();
        state = truck.tick(c, &view);
        if let Some(t) = timing.as_deref_mut() {
            t.push(started.elapsed().as_nanos().min(u128::from(u32::MAX)) as u32);
        }
        observe(&state, &truck, &view);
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

struct RoutePath {
    points: Vec<[f64; 3]>,
    /// Distance along the route to each point.
    along: Vec<f64>,
    /// Curvature at each point, 1/m.
    curvature: Vec<f64>,
}

impl RoutePath {
    fn load(path: &Path) -> Result<RoutePath> {
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).with_context(|| path.display().to_string())?)?;
        let points: Vec<[f64; 3]> = v["points"]
            .as_array()
            .context("route has no points")?
            .iter()
            .filter_map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?, p.get(2)?.as_f64()?]))
            .collect();
        let flat = |a: [f64; 3], b: [f64; 3]| ((b[0] - a[0]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
        let mut along = vec![0.0; points.len()];
        for i in 1..points.len() {
            along[i] = along[i - 1] + flat(points[i - 1], points[i]);
        }
        let mut curvature = vec![0.0; points.len()];
        for i in 1..points.len().saturating_sub(1) {
            let (a, b, c) = (points[i - 1], points[i], points[i + 1]);
            let (h1, h2) = ((b[0] - a[0]).atan2(b[2] - a[2]), (c[0] - b[0]).atan2(c[2] - b[2]));
            let mut turn = h2 - h1;
            while turn > std::f64::consts::PI {
                turn -= std::f64::consts::TAU;
            }
            while turn < -std::f64::consts::PI {
                turn += std::f64::consts::TAU;
            }
            curvature[i] = turn / (0.5 * (flat(a, b) + flat(b, c))).max(1.0);
        }
        Ok(RoutePath { points, along, curvature })
    }
}

/// Follows the route: pure pursuit steering, speed held under what the bends ahead allow.
struct Driver<'a> {
    route: &'a RoutePath,
    at: usize,
    cross_track: f64,
}

impl Driver<'_> {
    const CRUISE: f64 = 20.0;

    fn drive(&mut self, s: &TruckState, truck: &Truck) -> Controls {
        let r = self.route;
        let p = [s.position[0], s.position[2]];
        let d2 = |i: usize| (r.points[i][0] - p[0]).powi(2) + (r.points[i][2] - p[1]).powi(2);
        while self.at + 1 < r.points.len() && d2(self.at + 1) <= d2(self.at) {
            self.at += 1;
        }
        // Distance to the nearer of the two segments at the closest point.
        let seg = |i: usize| -> f64 {
            let (a, b) = (r.points[i], r.points[(i + 1).min(r.points.len() - 1)]);
            let (ux, uz) = (b[0] - a[0], b[2] - a[2]);
            let len2 = (ux * ux + uz * uz).max(1e-9);
            let t = (((p[0] - a[0]) * ux + (p[1] - a[2]) * uz) / len2).clamp(0.0, 1.0);
            ((a[0] + ux * t - p[0]).powi(2) + (a[2] + uz * t - p[1]).powi(2)).sqrt()
        };
        self.cross_track = seg(self.at).min(seg(self.at.saturating_sub(1)));

        let v = f64::from(s.speed.max(0.0));
        let look = (5.0 + 0.8 * v).clamp(7.0, 30.0);
        let mut target = self.at;
        while target + 1 < r.points.len() && r.along[target] - r.along[self.at] < look {
            target += 1;
        }
        let q = quat(s);
        let (fwd, right) = (q * Vec3::NEG_Z, q * Vec3::X);
        let (dx, dz) = ((r.points[target][0] - p[0]) as f32, (r.points[target][2] - p[1]) as f32);
        let (lx, lz) = (dx * right.x + dz * right.z, dx * fwd.x + dz * fwd.z);
        let curvature = 2.0 * lx / (lx * lx + lz * lz).max(1.0);
        let wheelbase = truck.spec().wheelbase();
        let steer = ((wheelbase * curvature).atan() / truck.steer_limit(s.speed)).clamp(-1.0, 1.0);

        // Speed: what each bend within 200 m allows, reached at 1.2 m/s^2.
        let mut allowed = Self::CRUISE;
        let mut i = self.at;
        while i < r.points.len() && r.along[i] - r.along[self.at] < 200.0 {
            let bend = (1.8 / r.curvature[i].abs().max(1e-4)).sqrt().max(3.0);
            let gap = (r.along[i] - r.along[self.at] - 5.0).max(0.0);
            allowed = allowed.min((bend * bend + 2.0 * 1.2 * gap).sqrt());
            i += 1;
        }
        let err = (allowed - v) as f32;
        Controls { throttle: (err * 0.4).clamp(0.0, 1.0), brake: ((-err - 0.5) * 0.25).clamp(0.0, 0.8), steer, ..Controls::default() }
    }
}

fn main() -> Result<()> {
    wts_trace::init("main");
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let game = take(&mut args, "--game").or_else(|| std::env::var("WTS_GAME").ok()).unwrap_or_else(|| "F:/Steam/steamapps/common/American Truck Simulator".into());
    let cook = PathBuf::from(take(&mut args, "--cook").unwrap_or_else(|| "A:/dev/cache/wts-cook".into()));
    let cache = PathBuf::from(take(&mut args, "--cache").unwrap_or_else(|| "A:/dev/cache/wts-world".into()));
    let route_path = take(&mut args, "--route").map_or_else(|| repo.join("bench/route-ats-gate.json"), PathBuf::from);
    let truck_name = take(&mut args, "--truck").unwrap_or_else(|| "peterbilt.579".into());
    let workers: usize = take(&mut args, "--jobs").and_then(|a| a.parse().ok()).unwrap_or(0);
    let route_seconds: u64 = take(&mut args, "--route-seconds").and_then(|a| a.parse().ok()).unwrap_or(600);
    let start_point: usize = take(&mut args, "--start-point").and_then(|a| a.parse().ok()).unwrap_or(0);

    let vfs = Arc::new(Vfs::open(Path::new(&game)).with_context(|| game.clone())?);
    let spec = TruckSpec::load(&vfs, &TruckChoice { truck: &truck_name, chassis: Some("short"), engine: Some("isx15_450"), transmission: Some("10_speed") })
        .or_else(|_| TruckSpec::load(&vfs, &TruckChoice { truck: &truck_name, ..TruckChoice::default() }))?;
    println!("truck {} / {} / {} / {}", spec.truck, spec.chassis, spec.engine.name, spec.gearbox.name);
    println!(
        "  mass {:.0} kg, wheelbase {:.2} m, engine {:.0} N m, idle {:.0}, limit {:.0} rpm, {} forward gears, final drive {:.2}",
        spec.mass_kg,
        spec.wheelbase(),
        spec.engine.torque_nm,
        spec.engine.rpm_idle,
        spec.engine.rpm_limit,
        spec.gearbox.forward.len(),
        spec.gearbox.final_drive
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

    let route = RoutePath::load(&route_path)?;
    let map_name = serde_json::from_slice::<serde_json::Value>(&std::fs::read(&route_path)?)?["map"].as_str().unwrap_or("usa").to_string();
    let shared = Shared { defs: Arc::new(WorldDefs::load(&vfs)), vfs, cook, cache, map: map_name };
    let mut rows: Vec<Row> = Vec::new();
    let mut recorded: Vec<Recorded> = Vec::new();
    let mut tick_ns: Vec<u32> = Vec::new();

    // The map start: on the route, set down on the ground found under it.
    let mut map = Map::open(&shared, workers)?;
    let p0 = route.points[start_point.min(route.points.len() - 2)];
    let p1 = route.points[start_point.min(route.points.len() - 2) + 1];
    let heading = [p1[0] - p0[0], p1[2] - p0[2]];
    let ground_y = {
        let view = map.view(p0, [0.0; 3]);
        let hit = view.cast([p0[0], p0[1] + 30.0, p0[2]], [0.0, -1.0, 0.0], 200.0).context("no ground under the route start")?;
        p0[1] + 30.0 - f64::from(hit.distance)
    };
    let map_start = [p0[0], ground_y + 0.05, p0[2]];
    println!("route start: point {start_point} at ({:.1}, {:.1}, {:.1}), ground at y {:.2}", p0[0], p0[1], p0[2], ground_y);

    // 1. Rest on the road.
    {
        let limits: Vec<(f32, f32)> = {
            let t = Truck::new(spec.clone(), Tuning::default(), map_start, heading);
            (0..spec.axles.len() * 2).map(|i| t.suspension_limits(i)).collect()
        };
        let (mut settle_tick, mut at_2s, mut at_end) = (0u64, map_start, map_start);
        let (mut worst_margin, mut travel) = (f32::MAX, (f32::MAX, f32::MIN));
        let (log, hash) = simulate(
            &mut map,
            &spec,
            map_start,
            heading,
            |s, _| (s.tick < 62 * HZ).then_some(Controls { parking_brake: true, ..Controls::default() }),
            |s, _, _| {
                let v = Vec3::from(s.velocity).length();
                if v > 0.01 {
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
            Some(&mut tick_ns),
        );
        let settle = settle_tick as f32 / HZ as f32;
        let drift_cm = dist(at_2s, at_end) * 100.0;
        rows.push(row("rest: settles (speed under 1 cm/s for good)", format!("{settle:.2} s"), "<= 2 s", Some(settle <= 2.0)));
        rows.push(row(
            "rest: suspension inside its travel after 2 s",
            format!("{:.3} to {:.3} m, nearest limit {:.3} m away (bump stop at {:.3} / {:.3} m)", travel.0, travel.1, worst_margin, limits[0].1, limits[2].1),
            "> 0 m from droop and bump stop",
            Some(worst_margin > 0.0),
        ));
        rows.push(row("rest: drift from 2 s to 62 s", format!("{drift_cm:.3} cm"), "< 1 cm", Some(drift_cm < 1.0)));
        recorded.push(Recorded { kind: Kind::Rest, position: map_start, heading, log, hash });
    }

    // 2. Full throttle to 60 mph, then full brake, on the pad.
    let pad_start = [PAD_ORIGIN[0] + 2000.0, 0.02, PAD_ORIGIN[2] + 3500.0];
    {
        let mut pad = Pad::new();
        let mut phase = 0;
        let mut done_tick = 0u64;
        let (mut launch_tick, mut t30, mut t60, mut d60) = (0u64, None, None, 0.0f64);
        let mut launch_pos = pad_start;
        let mut shifts: Vec<(f32, i32, i32)> = Vec::new();
        let mut gear = 0;
        let (mut brake_tick, mut brake_pos, mut brake_fwd, mut stop_pos, mut stop_tick) = (0u64, pad_start, Vec3::NEG_Z, pad_start, 0u64);
        let mut yaw_dev = 0.0f32;
        let mut max_slip = 0.0f32;
        let radius = spec.axles.last().map_or(0.5, |a| a.radius);
        let (log, hash) = simulate(
            &mut pad,
            &spec,
            pad_start,
            [0.0, -1.0],
            |s, _| {
                if phase == 0 && s.tick >= 2 * HZ {
                    phase = 1;
                }
                if phase == 1 && (s.speed >= 60.0 * MPH || s.tick > 120 * HZ) {
                    phase = 2;
                }
                if phase == 2 && s.speed < 0.05 {
                    phase = 3;
                    done_tick = s.tick;
                }
                match phase {
                    0 => Some(Controls { brake: 1.0, ..Controls::default() }),
                    1 => Some(Controls { throttle: 1.0, ..Controls::default() }),
                    2 => Some(Controls { brake: 1.0, ..Controls::default() }),
                    _ => (s.tick < done_tick + HZ).then_some(Controls { brake: 1.0, ..Controls::default() }),
                }
            },
            |s, _, _| {
                if s.tick == 2 * HZ {
                    (launch_tick, launch_pos, gear) = (s.tick, s.position, s.gear);
                }
                let t = (s.tick.saturating_sub(launch_tick)) as f32 / HZ as f32;
                if s.tick > 2 * HZ && s.gear != gear {
                    shifts.push((t, gear, s.gear));
                    gear = s.gear;
                }
                if s.throttle > 0.5 {
                    if s.speed > 2.0 {
                        max_slip = max_slip.max((s.wheel_speed[2] * radius - s.speed) / s.speed);
                    }
                    if t30.is_none() && s.speed >= 30.0 * MPH {
                        t30 = Some(t);
                    }
                    if t60.is_none() && s.speed >= 60.0 * MPH {
                        (t60, d60) = (Some(t), dist(launch_pos, s.position));
                    }
                }
                if s.brake > 0.5 && s.tick > 3 * HZ {
                    if brake_tick == 0 {
                        (brake_tick, brake_pos, brake_fwd) = (s.tick, s.position, quat(s) * Vec3::NEG_Z);
                    }
                    if s.speed.abs() >= 0.05 {
                        (stop_pos, stop_tick) = (s.position, s.tick);
                        yaw_dev = yaw_dev.max((quat(s) * Vec3::NEG_Z).dot(brake_fwd).clamp(-1.0, 1.0).acos().to_degrees());
                    }
                }
            },
            Some(&mut tick_ns),
        );
        let shift_text = shifts.iter().map(|(t, a, b)| format!("{a}>{b} at {t:.1} s")).collect::<Vec<_>>().join(", ");
        rows.push(row(
            "straight: 0 to 60 mph, full throttle",
            match t60 {
                Some(t) => format!("{t:.1} s over {:.0} ft ({d60:.0} m); 0 to 30 mph {:.1} s; peak drive-wheel slip {:.0}%", d60 * 3.28084, t30.unwrap_or(0.0), max_slip * 100.0),
                None => "never reached 60 mph in 118 s".into(),
            },
            "8 to 25 s (my band for a tractor without trailer, not a sourced figure)",
            Some(t60.is_some_and(|t| (8.0..=25.0).contains(&t))),
        ));
        rows.push(row("straight: gear shifts on the way", format!("start gear {}, {shift_text}", shifts.first().map_or(gear, |s| s.1)), "reported", None));
        let (dx, dz) = ((stop_pos[0] - brake_pos[0]) as f32, (stop_pos[2] - brake_pos[2]) as f32);
        let along = dx * brake_fwd.x + dz * brake_fwd.z;
        let side = (dx * dx + dz * dz - along * along).max(0.0).sqrt();
        let secs = (stop_tick.saturating_sub(brake_tick)) as f32 / HZ as f32;
        rows.push(row(
            "straight: full brake from 60 mph",
            format!("{:.0} ft ({along:.1} m) in {secs:.2} s, mean {:.2} g", along * 3.28084, 60.0 * MPH / secs.max(0.01) / 9.81),
            "reported",
            None,
        ));
        rows.push(row("straight: stays in line while braking", format!("{side:.3} m sideways, heading off by at most {yaw_dev:.2} deg"), "< 0.5 m, < 2 deg", Some(side < 0.5 && yaw_dev < 2.0)));
        recorded.push(Recorded { kind: Kind::Straight, position: pad_start, heading: [0.0, -1.0], log, hash });
    }

    // 3. Constant-radius turn at 20 mph on the pad.
    {
        let mut pad = Pad::new();
        let target = 20.0 * MPH;
        let want_radius = 30.0f32;
        let wheelbase = spec.wheelbase();
        let turn_tick = std::cell::Cell::new(0u64);
        let (mut radii, mut max_roll, mut min_load, mut speeds) = (Vec::<f32>::new(), 0.0f32, f32::MAX, Vec::<f32>::new());
        let wheels = spec.axles.len() * 2;
        let (log, hash) = simulate(
            &mut pad,
            &spec,
            pad_start,
            [0.0, -1.0],
            |s, t| {
                if s.tick < 2 * HZ {
                    return Some(Controls { brake: 1.0, ..Controls::default() });
                }
                if turn_tick.get() == 0 && s.speed >= target * 0.99 {
                    turn_tick.set(s.tick + 3 * HZ);
                }
                if turn_tick.get() != 0 && s.tick > turn_tick.get() + 45 * HZ {
                    return None;
                }
                if s.tick > 120 * HZ {
                    return None;
                }
                let steer = if turn_tick.get() != 0 && s.tick >= turn_tick.get() { ((wheelbase / want_radius).atan() / t.steer_limit(s.speed)).clamp(-1.0, 1.0) } else { 0.0 };
                Some(Controls { throttle: ((target - s.speed) * 0.5 + 0.08).clamp(0.0, 1.0), steer, ..Controls::default() })
            },
            |s, _, _| {
                // The last 30 s of the turn, once it has settled.
                if turn_tick.get() != 0 && s.tick >= turn_tick.get() + 15 * HZ {
                    let yaw_rate = s.angular_velocity[1].abs();
                    if yaw_rate > 1e-3 {
                        radii.push(s.speed / yaw_rate);
                    }
                    speeds.push(s.speed);
                    max_roll = max_roll.max((quat(s) * Vec3::X).y.abs().asin().to_degrees());
                    min_load = min_load.min(s.wheel_load[..wheels].iter().copied().fold(f32::MAX, f32::min));
                }
            },
            Some(&mut tick_ns),
        );
        let mean = radii.iter().sum::<f32>() / radii.len().max(1) as f32;
        let (lo, hi) = radii.iter().fold((f32::MAX, f32::MIN), |a, &r| (a.0.min(r), a.1.max(r)));
        let speed = speeds.iter().sum::<f32>() / speeds.len().max(1) as f32;
        let spread = (hi - lo) / mean.max(0.01) * 100.0;
        rows.push(row(
            "circle: radius held over 30 s at 20 mph",
            format!("mean {mean:.2} m (asked {want_radius:.0} m), {lo:.2} to {hi:.2} m ({spread:.1}%), speed {:.1} mph, {:.2} g sideways", speed / MPH, speed * speed / mean.max(0.01) / 9.81),
            "spread < 5%",
            Some(!radii.is_empty() && spread < 5.0),
        ));
        rows.push(row("circle: no rollover", format!("roll at most {max_roll:.2} deg, lightest wheel carries {min_load:.0} N"), "every wheel loaded, roll < 10 deg", Some(min_load > 0.0 && max_roll < 10.0)));
        recorded.push(Recorded { kind: Kind::Circle, position: pad_start, heading: [0.0, -1.0], log, hash });
    }

    // 4. Ten minutes along the route on the real map.
    {
        let mut driver = Driver { route: &route, at: start_point, cross_track: 0.0 };
        let (mut max_cross, mut driven, mut last) = (0.0f64, 0.0f64, map_start);
        let (mut no_ground, mut below, mut air_streak, mut worst_air, mut touched) = (0u32, 0u32, 0u32, 0u32, 0u32);
        let mut hole: Option<[f64; 3]> = None;
        let (mut max_speed, mut max_roll, mut lowest) = (0.0f32, 0.0f32, f32::MAX);
        let wheels = spec.axles.len() * 2;
        let cross = std::cell::Cell::new(0.0f64);
        let (log, hash) = simulate(
            &mut map,
            &spec,
            map_start,
            heading,
            |s, t| {
                if s.tick >= route_seconds * HZ {
                    return None;
                }
                if s.tick < HZ {
                    return Some(Controls { brake: 1.0, ..Controls::default() });
                }
                let c = driver.drive(s, t);
                cross.set(driver.cross_track);
                Some(c)
            },
            |s, _, view| {
                max_cross = max_cross.max(cross.get());
                driven += dist(last, s.position);
                last = s.position;
                max_speed = max_speed.max(s.speed);
                max_roll = max_roll.max((quat(s) * Vec3::X).y.abs().asin().to_degrees());
                match view.cast([s.position[0], s.position[1] + 3.0, s.position[2]], [0.0, -1.0, 0.0], 300.0) {
                    None => {
                        no_ground += 1;
                        hole.get_or_insert(s.position);
                    }
                    Some(h) => {
                        lowest = lowest.min(h.distance - 3.0);
                        if h.distance - 3.0 < -1.0 {
                            below += 1;
                        }
                    }
                }
                if s.wheel_load[..wheels].iter().all(|&l| l <= 0.0) {
                    air_streak += 1;
                    worst_air = worst_air.max(air_streak);
                } else {
                    air_streak = 0;
                }
                touched += s.flags >> 2 & 1;
            },
            Some(&mut tick_ns),
        );
        let ticks = log.frames.len() as f64;
        rows.push(row(
            "route: ground under the truck the whole time",
            format!(
                "{below} ticks more than 1 m under the ground (lowest {lowest:+.2} m), longest time with every wheel in the air {:.2} s; {no_ground} ticks where a ray straight down from the chassis origin met no ground{}",
                worst_air as f32 / HZ as f32,
                hole.map_or(String::new(), |p| format!(" (first at {:.1}, {:.1}, {:.1})", p[0], p[1], p[2]))
            ),
            "0 ticks under, < 1 s in the air (gaps reported)",
            Some(below == 0 && worst_air < HZ as u32),
        ));
        rows.push(row(
            "route: stays on the route",
            format!(
                "{:.0} s, {:.2} mi ({:.0} m), mean {:.1} mph, top {:.1} mph, at most {max_cross:.1} m off the line, roll at most {max_roll:.1} deg, body on the ground {touched} ticks",
                ticks / HZ as f64,
                driven / 1609.344,
                driven,
                driven / (ticks / HZ as f64) / f64::from(MPH),
                max_speed / MPH
            ),
            "< 15 m off the line",
            Some(max_cross < 15.0),
        ));
        map = map.finish();
        let loads = map.loads.iter().map(|(id, tris, ms)| format!("{} {}: {tris} tris in {ms:.0} ms", id.x, id.z)).collect::<Vec<_>>().join("; ");
        rows.push(row("route: sector collision built in the background", format!("{} sectors ({loads}); the simulation waited {} times, {:.0} ms in all", map.loads.len(), map.stalls, map.stall_ms), "reported", None));
        recorded.push(Recorded { kind: Kind::Route, position: map_start, heading, log, hash });
    }
    drop(map);

    // Tick cost, from every tick of the four recordings.
    tick_ns.sort_unstable();
    let at = |q: f64| tick_ns[((tick_ns.len() - 1) as f64 * q) as usize] as f64 / 1e6;
    rows.push(row(
        "physics tick cost",
        format!("median {:.4} ms, p99 {:.4} ms, worst {:.3} ms over {} ticks ({} Hz, {} substeps)", at(0.5), at(0.99), at(1.0), tick_ns.len(), TICK_HZ, wts_drive::SUBSTEPS),
        "median < 0.5 ms",
        Some(at(0.5) < 0.5),
    ));

    // Replays: the logs alone, five times, three pool sizes.
    let mut same = true;
    let mut lines = Vec::new();
    for (n, pool) in [1usize, 8, 32, workers, workers].into_iter().enumerate() {
        let mut map = Map::open(&shared, pool)?;
        let mut hashes = Vec::new();
        for r in &recorded {
            let mut player = InputPlayer::new(&r.log);
            let mut pad = Pad::new();
            let ground: &mut dyn Ground = if matches!(r.kind, Kind::Rest | Kind::Route) { &mut map } else { &mut pad };
            let (_, hash) = simulate(ground, &spec, r.position, r.heading, |_, _| player.next(), |_, _, _| {}, None);
            same &= hash == r.hash;
            hashes.push(format!("{hash:016x}"));
        }
        let pool_text = if pool == 0 { format!("{} (default)", map.jobs.worker_count()) } else { pool.to_string() };
        lines.push(format!("run {} with {pool_text} workers: {}", n + 1, hashes.join(" ")));
        drop(map.finish());
    }
    println!("recorded hashes (rest, straight, circle, route): {}", recorded.iter().map(|r| format!("{:016x}", r.hash)).collect::<Vec<_>>().join(" "));
    for l in &lines {
        println!("{l}");
    }
    rows.push(row("replay hash: 5 replays (1, 8, 32 workers, then 2 more) equal the recording", if same { "identical".into() } else { "DIFFERENT".into() }, "identical", Some(same)));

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
    let _ = REACH;
    std::process::exit(i32::from(!ok));
}

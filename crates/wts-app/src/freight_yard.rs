//! Headless CPU simulation of cargo jobs for diagnosing yard exit, road, and
//! yard delivery without waiting on the GPU queue.

use std::path::Path;
use std::sync::Arc;

use wts_drive::truck::SteeringMode;
use wts_drive::truck::contact::{ContactReport, ContactTuning, Streamer};
use wts_drive::{CollisionWorld, TICK_HZ, TrailerChoice, TrailerSpec, TrailerState, Truck, TruckChoice, TruckSpec, Tuning};
use wts_formats::defs::WorldDefs;
use wts_formats::vfs::Vfs;
use wts_freight::defs::Defs;
use wts_freight::delivery::Stage;
use wts_freight::offers;
use wts_freight::sites;
use wts_jobs::Jobs;
use wts_stream::SectorId;
use wts_world::SectorBuilder;

use super::freight::{Args, Job};
use super::{Autopilot, Common, LanePoint, MPH, SIGHT, standing_height};

fn run_job_cpu(job_num: usize, seed: u64, max_s: f64) -> anyhow::Result<Stage> {
    let game = std::env::var("WTS_GAME").unwrap_or_else(|_| "F:/Steam/steamapps/common/American Truck Simulator".into());
    let c = Common { game: game.into(), cache: "cache".into(), map: "usa".into(), jobs: 0 };
    let vfs = Arc::new(Vfs::open(&c.game)?);
    let jobs = Jobs::new(0);
    let defs = Arc::new(WorldDefs::load(&vfs));
    let store_index = Path::new("A:/dev/cache/wts-cook-3002/index.wtsi");
    let sector_cache = Path::new("A:/dev/wts-targets/gemini-jobs-second-yard/sector-cache");
    let _ = std::fs::create_dir_all(sector_cache);
    let builder = SectorBuilder::new(vfs.clone(), defs.clone(), store_index, &jobs, &c.map, sector_cache)?;
    let _ = crate::fly::play::collide_view::Collide::start(&builder, &vfs, store_index);
    let obstacles = Streamer::start(builder, vfs.clone(), Arc::new(wts_cook::Store::open(store_index)?));

    // Reopen a builder for CollisionWorld sectors.
    let builder_ground = SectorBuilder::new(vfs.clone(), defs, store_index, &jobs, &c.map, sector_cache)?;
    let store = Arc::new(wts_cook::open(store_index)?);
    let mut ground = CollisionWorld::new();
    ground.set_known(builder_ground.sectors());

    let nav_path = wts_nav::cache::path_for(&c.game)?;
    let graph = Arc::new(wts_nav::cache::load(&nav_path)?);
    let spec = TruckSpec::load(&vfs, &TruckChoice { truck: "kenworth.w900", chassis: Some("6x4_mid"), engine: Some("isx15_550"), transmission: Some("18_speed_retarder") })?;

    let fdefs = Defs::load(&vfs);
    let fsites = sites::load(&vfs, &jobs, &c.map, &nav_path)?;
    let foffers = offers::offers(&fdefs, &fsites, &graph, &jobs, "barstow", seed, 20.0);
    let offer = &foffers[job_num - 1];
    let (src, dst) = (&fsites[offer.source], &fsites[offer.dest]);
    println!("\n=== JOB {job_num} (seed {seed}): {} ({}) -> {} ({}), {:.2} km ===", src.company, offer.cargo, dst.company, dst.city, offer.road_m / 1000.0);

    let args = Args::from_save("barstow".into(), seed, job_num);
    let mut job = Job::setup(args, &c, &vfs, &jobs, &graph, &spec, true)?;

    // Load ground around start and dest.
    let start_pos = job.start.0;
    let load_ground_around = |ground: &mut CollisionWorld, p: [f64; 3]| {
        for dx in [-1200.0, 0.0, 1200.0] {
            for dz in [-1200.0, 0.0, 1200.0] {
                let ids: Vec<SectorId> = ground.missing([p[0] + dx, p[1], p[2] + dz]).collect();
                for id in ids {
                    if let Ok(pkg) = builder_ground.build(id) {
                        let pkg = Arc::new(pkg);
                        ground.submit(&jobs, id, Some(store.clone()), move || Ok(pkg));
                    }
                }
            }
        }
        while ground.pending() > 0 {
            ground.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    load_ground_around(&mut ground, start_pos);

    let view0 = loop {
        ground.poll();
        if let Some(v) = ground.view(start_pos) {
            break v;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let y0 = standing_height(&view0, start_pos, job.start.1).unwrap_or(start_pos[1]);
    let mut truck = Truck::new(spec.clone(), Tuning::default(), [start_pos[0], y0, start_pos[2]], job.start.1);
    let tc = job.trailer_choice().unwrap_or(TrailerChoice::ATS_DRY_VAN);
    let tr = TrailerSpec::load(&vfs, &tc).or_else(|_| TrailerSpec::load(&vfs, &TrailerChoice::ATS_DRY_VAN))?;
    truck.attach_trailer(tr, job.cargo_kg);
    truck.set_steering_mode(SteeringMode::Absolute);

    let mut ap = Autopilot {
        points: [LanePoint::default(); SIGHT],
        wheelbase: spec.wheelbase(),
        max_steer: spec.max_steering_angle.to_radians().max(0.1),
        off: 0.0,
        edge: wts_nav::NONE,
        route: Vec::new(),
        at: 0,
        cruise: (35.0 / MPH) as f32,
        by_curve: true,
        relocated: 0,
        left: wts_nav::NONE,
    };

    let dt = 1.0 / f64::from(TICK_HZ);
    let steps = (max_s / dt) as usize;
    let mut report = ContactReport::default();
    let mut last_print = -5.0;
        let mut last = truck.tick(Default::default(), &view0);
    let mut last_tcur = truck.trailer_state().unwrap_or_else(TrailerState::default);
    let mut coupled = true;
    let prev_stage = Stage::Driving;

    for step in 0..steps {
        let t = step as f64 * dt;
        let pos = truck.position();
        if step % 120 == 0 {
            load_ground_around(&mut ground, pos);
        }
        let view = match ground.view(pos) {
            Some(v) => v,
            None => {
                load_ground_around(&mut ground, pos);
                ground.view(pos).expect("ground view")
            }
        };
        let c_step = job.drive(&graph, &last, &mut ap).unwrap_or_default();
        if (t < 12.0 && step % 15 == 0) || (t > 54.0 && t < 57.0 && step % 6 == 0) {
            println!("    [ap] t={t:.2} edge={} at={} off={:.2} steer={:+.2} throttle={:.2} brake={:.2} pos=({:.1},{:.1})", ap.edge, ap.at, ap.off, c_step.steer, c_step.throttle, c_step.brake, last.position[0], last.position[2]);
        }
        if job.take_hitch() && coupled {
            let _ = truck.detach_trailer();
            coupled = false;
        }
        let obs = obstacles.view_complete(pos);
        let cur = truck.tick_with_obstacles(c_step, &view, &obs, &ContactTuning::default(), &mut report);
        if coupled {
            if let Some(ts) = truck.trailer_state() {
                last_tcur = ts;
            }
        }
        let _ = job.frame(&jobs, &cur, &last_tcur, coupled, t, dt);
        last = cur;

        if t - last_print >= 10.0 || (t > 50.0 && t < 62.0 && t - last_print >= 0.5) || (report.last_contacts > 0 && t - last_print >= 2.0) {
            last_print = t;
            println!(
                "  t {:5.1} s  pos ({:8.1}, {:5.1}, {:8.1})  {:4.1} mph  gear {:2}  steer {:+.2}  contacts {} (depth {:.3})",
                t, cur.position[0], cur.position[1], cur.position[2], f64::from(cur.speed) * MPH, cur.gear, c_step.steer, report.last_contacts, report.last_depth
            );
        }
        if job.over(t) {
            println!("  ended at t={t:.1} s");
            break;
        }
    }
    let mut failures = Vec::new();
    job.report(&mut failures);
    if !failures.is_empty() {
        println!("  FAILURES: {failures:?}");
    } else {
        println!("  PASS!");
    }
    let _ = prev_stage;
    jobs.shutdown();
    Ok(if failures.is_empty() { Stage::Delivered } else { Stage::Driving })
}

#[allow(dead_code)]
fn test_yard_arrival(company_name: &str, arrive_pos: [f64; 3], arrive_heading: [f64; 2], spot_pos: [f64; 3], spot_heading: [f64; 2]) -> anyhow::Result<()> {
    let game = std::env::var("WTS_GAME").unwrap_or_else(|_| "F:/Steam/steamapps/common/American Truck Simulator".into());
    let c = Common { game: game.into(), cache: "cache".into(), map: "usa".into(), jobs: 0 };
    let vfs = Arc::new(Vfs::open(&c.game)?);
    let jobs = Jobs::new(0);
    let defs = Arc::new(WorldDefs::load(&vfs));
    let store_index = Path::new("A:/dev/cache/wts-cook-3002/index.wtsi");
    let sector_cache = Path::new("A:/dev/wts-targets/gemini-jobs-second-yard/sector-cache");
    let builder = SectorBuilder::new(vfs.clone(), defs.clone(), store_index, &jobs, &c.map, sector_cache)?;
    let _ = crate::fly::play::collide_view::Collide::start(&builder, &vfs, store_index);
    let obstacles = Streamer::start(builder, vfs.clone(), Arc::new(wts_cook::Store::open(store_index)?));
    let builder_ground = SectorBuilder::new(vfs.clone(), defs, store_index, &jobs, &c.map, sector_cache)?;
    let store = Arc::new(wts_cook::open(store_index)?);
    let mut ground = CollisionWorld::new();
    ground.set_known(builder_ground.sectors());
    for dx in [-1200.0, 0.0, 1200.0] {
        for dz in [-1200.0, 0.0, 1200.0] {
            let ids: Vec<SectorId> = ground.missing([arrive_pos[0] + dx, arrive_pos[1], arrive_pos[2] + dz]).collect();
            for id in ids {
                if let Ok(pkg) = builder_ground.build(id) {
                    let pkg = Arc::new(pkg);
                    ground.submit(&jobs, id, Some(store.clone()), move || Ok(pkg));
                }
            }
        }
    }
    while ground.pending() > 0 {
        ground.poll();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let view0 = ground.view(arrive_pos).expect("view0");
    let spec = TruckSpec::load(&vfs, &TruckChoice { truck: "kenworth.w900", chassis: Some("6x4_mid"), engine: Some("isx15_550"), transmission: Some("18_speed_retarder") })?;
    let y0 = standing_height(&view0, arrive_pos, arrive_heading).unwrap_or(arrive_pos[1]);
    let mut truck = Truck::new(spec.clone(), Tuning::default(), [arrive_pos[0], y0, arrive_pos[2]], arrive_heading);
    let tr = TrailerSpec::load(&vfs, &TrailerChoice::ATS_DRY_VAN)?;
    let tail_z = tr.body_max[2];
    truck.attach_trailer(tr, 8000.0);
    truck.set_steering_mode(SteeringMode::Absolute);

    let spot = wts_freight::sites::Spot { position: spot_pos, heading: spot_heading, flags: 2 };
    let obs0 = obstacles.view_complete(spot.position);
    let grid = crate::fly::play::collide_view::sample_yard_grid(&obs0, spot.position, 60.0, 2.0);
    let mut backing = wts_freight::yard::YardDriver::new(
        [spot.position[0], spot.position[2]],
        spot.axis(),
        [arrive_pos[0], arrive_pos[2]],
        wts_freight::backing::Params { wheelbase: f64::from(spec.wheelbase()), max_steer: f64::from(spec.max_steering_angle.to_radians().max(0.1)) },
        Some(grid),
    );
    let dt = 1.0 / f64::from(TICK_HZ);
    let mut report = ContactReport::default();
    let mut last = truck.tick(Default::default(), &view0);
    let mut last_print = -5.0;
    println!("\n=== ARRIVAL TEST: {company_name} ===");
    for step in 0..(240.0 / dt) as usize {
        let t = step as f64 * dt;
        let view = ground.view(truck.position()).expect("view");
        let ts = truck.trailer_state().expect("ts");
        let f = glam::Quat::from_array(ts.orientation) * glam::Vec3::NEG_Z;
        let nose = [f64::from(f.x), f64::from(f.z)];
        let tail = [ts.position[0] - nose[0] * f64::from(tail_z), ts.position[2] - nose[1] * f64::from(tail_z)];
        let hf = glam::Quat::from_array(last.orientation) * glam::Vec3::NEG_Z;
        let cmd = backing.step(&wts_freight::backing::Input {
            truck: [last.position[0], last.position[2]],
            heading: [f64::from(hf.x), f64::from(hf.z)],
            speed: last.speed,
            gear: last.gear,
            tail,
            nose,
            dt,
        });
        if let Some(l) = backing.log.take() {
            println!("  t={t:5.1}s {l}");
        }
        let c = wts_input::Controls { steer: cmd.steer, throttle: cmd.throttle, brake: cmd.brake, gear_up: cmd.gear_up, gear_down: cmd.gear_down, ..Default::default() };
        let obs = obstacles.view_complete(truck.position());
        last = truck.tick_with_obstacles(c, &view, &obs, &ContactTuning::default(), &mut report);
        if t - last_print >= 10.0 || (report.last_contacts > 0 && t - last_print >= 2.0) {
            last_print = t;
            println!("  t={t:5.1}s pos=({:.1},{:.1}) spd={:.1}mph steer={:+.2} contacts={}", last.position[0], last.position[2], f64::from(last.speed) * MPH, c.steer, report.last_contacts);
        }
        if backing.done() {
            let fit = wts_freight::delivery::Fit::of(&spot, tail, nose);
            println!("  PARKED at t={t:.1}s: side={:.2}m along={:.2}m yaw={:.1}deg", fit.side, fit.along, fit.yaw_deg);
            jobs.shutdown();
            return Ok(());
        }
    }
    println!("  TIMED OUT at 200s");
    jobs.shutdown();
    Ok(())
}

#[allow(dead_code)]
fn print_yard_map(name: &str, center: [f64; 3], half_m: f64, marks: &[(&str, [f64; 2])]) -> anyhow::Result<()> {
    let game = std::env::var("WTS_GAME").unwrap_or_else(|_| "F:/Steam/steamapps/common/American Truck Simulator".into());
    let vfs = Arc::new(Vfs::open(Path::new(&game))?);
    let jobs = Jobs::new(0);
    let defs = Arc::new(WorldDefs::load(&vfs));
    let store_index = Path::new("A:/dev/cache/wts-cook-3002/index.wtsi");
    let sector_cache = Path::new("A:/dev/wts-targets/gemini-jobs-second-yard/sector-cache");
    let builder = SectorBuilder::new(vfs.clone(), defs, store_index, &jobs, "usa", sector_cache)?;
    let obstacles = Streamer::start(builder, vfs, Arc::new(wts_cook::Store::open(store_index)?));
    let obs = obstacles.view_complete(center);
    let step = 2.0;
    let n = ((half_m * 2.0) / step) as usize;
    let mut grid = vec![vec!['.'; n]; n];
    for sec in obs.sectors() {
        let lo = glam::Vec3::new((center[0] - half_m - sec.origin[0]) as f32, (center[1] + 0.5 - sec.origin[1]) as f32, (center[2] - half_m - sec.origin[2]) as f32);
        let hi = glam::Vec3::new((center[0] + half_m - sec.origin[0]) as f32, (center[1] + 4.0 - sec.origin[1]) as f32, (center[2] + half_m - sec.origin[2]) as f32);
        sec.query(lo, hi, &mut |_, tri| {
            let mut tlo = [f32::MAX; 2];
            let mut thi = [f32::MIN; 2];
            for v in tri {
                tlo[0] = tlo[0].min(v.x);
                tlo[1] = tlo[1].min(v.z);
                thi[0] = thi[0].max(v.x);
                thi[1] = thi[1].max(v.z);
            }
            let x0 = (((f64::from(tlo[0]) + sec.origin[0]) - (center[0] - half_m)) / step).floor().max(0.0) as usize;
            let x1 = (((f64::from(thi[0]) + sec.origin[0]) - (center[0] - half_m)) / step).ceil().min((n - 1) as f64) as usize;
            let z0 = (((f64::from(tlo[1]) + sec.origin[2]) - (center[2] - half_m)) / step).floor().max(0.0) as usize;
            let z1 = (((f64::from(thi[1]) + sec.origin[2]) - (center[2] - half_m)) / step).ceil().min((n - 1) as f64) as usize;
            for gz in z0..=z1 {
                for gx in x0..=x1 {
                    grid[gz][gx] = '#';
                }
            }
        });
    }
    for (lbl, p) in marks {
        let gx = ((p[0] - (center[0] - half_m)) / step).round() as isize;
        let gz = ((p[1] - (center[2] - half_m)) / step).round() as isize;
        if gx >= 0 && gx < n as isize && gz >= 0 && gz < n as isize {
            grid[gz as usize][gx as usize] = lbl.chars().next().unwrap_or('*');
        }
    }
    println!("\n=== YARD MAP: {name} (2m/cell, X->right, Z->down) ===");
    for (gz, row) in grid.iter().enumerate() {
        let z = center[2] - half_m + gz as f64 * step;
        let line: String = row.iter().collect();
        println!("{z:7.0} {line}");
    }
    jobs.shutdown();
    Ok(())
}

#[test]
#[ignore]
fn sim_barstow_jobs() {
    let s11 = run_job_cpu(11, 0, 570.0);
    println!("JOB 11 RESULT: {s11:?}");
    let s9 = run_job_cpu(9, 0, 570.0);
    println!("JOB 9 RESULT: {s9:?}");
}

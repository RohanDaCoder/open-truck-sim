//! `wts-traffic`: looks at the traffic data and runs the simulation without a picture.
//!
//! ```text
//! wts-traffic signals  --at X,Z [--radius M]   every traffic light near a spot: program, head model, lenses, guarded lanes
//! wts-traffic vehicles                         the AI vehicles of the car and truck storage files
//! wts-traffic run      --at X,Y,Z [--seconds S] [--count N]
//!                                              the simulation around a standing player: counts and the time per step
//! wts-traffic lane     EDGE                    one lane of the graph: its points and neighbours
//! common: --game DIR (default: env WTS_GAME, else the Steam ATS folder)  --map NAME (default: usa)
//! ```

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use wts_formats::defs::WorldDefs;
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;
use wts_traffic::signals::SignalSet;
use wts_traffic::sim::{Kind, MAX_VEHICLES, Part, Player, Pose, Sim};
use wts_traffic::{STEP, vehicles};

fn take(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}

fn floats(text: &str, n: usize) -> Result<Vec<f64>> {
    let v: Vec<f64> = text.split(',').map(|s| s.trim().parse::<f64>()).collect::<Result<_, _>>().with_context(|| text.to_string())?;
    if v.len() != n {
        bail!("{text}: {n} numbers wanted");
    }
    Ok(v)
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let game: PathBuf = take(&mut args, "--game").or_else(|| std::env::var("WTS_GAME").ok()).unwrap_or_else(|| "F:/Steam/steamapps/common/American Truck Simulator".into()).into();
    let map = take(&mut args, "--map").unwrap_or_else(|| "usa".into());
    let command = if args.is_empty() { String::new() } else { args.remove(0) };
    let vfs = Vfs::open(&game).with_context(|| game.display().to_string())?;
    let jobs = Jobs::new(0);
    match command.as_str() {
        "signals" => {
            let at = floats(&take(&mut args, "--at").context("--at X,Z")?, 2)?;
            let radius: f64 = take(&mut args, "--radius").map_or(Ok(400.0), |r| r.parse())?;
            let defs = WorldDefs::load(&vfs);
            let t0 = Instant::now();
            let set = SignalSet::build(&vfs, &defs, &jobs, &map, [at[0], at[1]], radius)?;
            println!("{} signals, {} lenses, {} lens groups left out (not a column of three), built in {:.2} s", set.signals.len(), set.lenses.len(), set.odd_groups, t0.elapsed().as_secs_f64());
            let graph = wts_nav::cache::load(&wts_nav::cache::path_for(&game)?).context("lane graph cache (run ots play or wts-nav build once)")?;
            let mut guarded: HashMap<(u64, i8), Vec<u32>> = HashMap::new();
            for (i, e) in graph.edges.iter().enumerate() {
                if e.kind == wts_nav::kind::PREFAB && e.semaphore >= 0 {
                    guarded.entry((graph.items[e.item as usize].uid, e.semaphore)).or_default().push(i as u32);
                }
            }
            for s in &set.signals {
                let p = s.program;
                let lanes = guarded.get(&(s.item, s.id as i8)).map_or(0, Vec::len);
                println!(
                    "item {:016x} slot {} id {:2} profile {:<12} at {:9.1} {:6.1} {:9.1}  green {:4.1} yellow {:3.1} red {:4.1} red-yellow {:3.1} delay {:4.1} (cycle {:4.1} s)  lenses {:2}  guarded lanes {lanes}  head {}",
                    s.item,
                    s.slot,
                    s.id,
                    s.profile,
                    s.position[0],
                    s.position[1],
                    s.position[2],
                    p.intervals[0],
                    p.intervals[1],
                    p.intervals[2],
                    p.intervals[3],
                    p.offset,
                    p.total(),
                    s.lens_count,
                    if s.model.is_empty() { "-" } else { s.model.rsplit('/').next().unwrap_or("") }
                );
            }
            // The plan of each junction, a letter per 2 s: which slots are open together.
            let mut items: Vec<u64> = set.signals.iter().map(|s| s.item).collect();
            items.dedup();
            for item in items {
                println!("item {item:016x}, one letter per 2 s (G green, y yellow, . red, r red-yellow):");
                print_lanes(&graph, item);
                for s in set.signals.iter().filter(|s| s.item == item) {
                    let line: String = (0..(s.program.total() / 2.0).ceil() as usize).map(|k| match s.program.lamp(k as f64 * 2.0 + 0.5) {
                        wts_traffic::signals::Lamp::Green => 'G',
                        wts_traffic::signals::Lamp::Yellow => 'y',
                        wts_traffic::signals::Lamp::Red => '.',
                        wts_traffic::signals::Lamp::RedYellow => 'r',
                    }).collect();
                    println!("  slot {} id {:2} {line}", s.slot, s.id);
                }
            }
        }
        "vehicles" => {
            for (file, truck) in [("def/vehicle/traffic_storage_car.sii", false), ("def/vehicle/traffic_storage_truck.kenworth_t680.sii", true), ("def/vehicle/traffic_storage_truck.peterbilt_579.sii", true)] {
                let defs = vehicles::load(&vfs, file, truck);
                println!("{file}: {} vehicles", defs.len());
                for d in defs {
                    println!("  {:<28} {:3.0} km/h  {} colours  chassis {}  front wheel {}  rear wheels {:?}", d.name, d.max_speed_kph, d.colors.len(), d.chassis, d.front_wheel.as_deref().unwrap_or("-"), d.rear_wheels);
                }
            }
            println!("stop rule: {:?} (seconds to stand, standing speed m/s)", vehicles::stop_rule_params(&vfs));
        }
        "run" => {
            let at = floats(&take(&mut args, "--at").context("--at X,Y,Z")?, 3)?;
            let seconds: f64 = take(&mut args, "--seconds").map_or(Ok(120.0), |r| r.parse())?;
            let count: usize = take(&mut args, "--count").map_or(Ok(24), |r| r.parse())?;
            let defs = WorldDefs::load(&vfs);
            let signals = Arc::new(SignalSet::build(&vfs, &defs, &jobs, &map, [at[0], at[2]], 1500.0)?);
            let graph = Arc::new(wts_nav::cache::load(&wts_nav::cache::path_for(&game)?).context("lane graph cache (run ots play or wts-nav build once)")?);
            let kinds: Vec<Kind> = (0..MAX_VEHICLES).map(|i| if i % 6 == 5 { Kind { front: 1.5, back: 7.0, half_width: 1.25, truck: true, max_speed: 30.5, accel: 0.8 } } else { Kind { front: 2.4, back: 2.4, half_width: 0.95, truck: false, max_speed: 44.0, accel: 1.5 } }).collect();
            let mut sim = Sim::new(graph.clone(), signals.clone(), kinds, count, vehicles::stop_rule_params(&vfs));
            // The standing player: a tractor and a 53 ft trailer in line, heading `--heading` degrees (0 looks along -Z).
            let heading: f64 = take(&mut args, "--heading").map_or(Ok(0.0), |r| r.parse())?;
            let held_report = take(&mut args, "--held").is_some();
            let f = [heading.to_radians().sin() as f32, -heading.to_radians().cos() as f32];
            let tractor = Part { position: [at[0], at[1], at[2]], forward: f, front: 2.0, back: 6.5, half_width: 1.3 };
            let trailer = Part { position: [at[0] - f64::from(f[0]) * 13.0, at[1], at[2] - f64::from(f[1]) * 13.0], forward: f, front: 8.5, back: 8.0, half_width: 1.3 };
            let player = Player { position: [at[0], at[1], at[2]], speed: 0.0, parts: [tractor, trailer], count: 2 };
            let mut poses = [Pose::default(); MAX_VEHICLES];
            let steps = (seconds / STEP) as u64;
            let (mut worst, mut sum) = (0u128, 0u128);
            let mut moving = 0u64;
            for step in 0..steps {
                let t0 = Instant::now();
                sim.step(STEP as f32, &player, &mut poses);
                let ns = t0.elapsed().as_nanos();
                sum += ns;
                worst = worst.max(ns);
                moving += poses.iter().filter(|p| p.alive && p.speed > 1.0).count() as u64;
                if held_report && step % (2.0 / STEP) as u64 == 0 {
                    for (i, p) in poses.iter().enumerate().filter(|(_, p)| p.alive && p.held && p.speed < 0.05) {
                        // How much the lane turns under the body: its direction 2.4 m ahead of the origin against 2.4 m behind (within this lane piece).
                        let e = &graph.edges[p.edge as usize];
                        let dir = |s: f32| {
                            let pts = graph.local_points(p.edge);
                            let mut left = s.clamp(0.0, e.length);
                            let mut d = [0.0f32, -1.0];
                            for w in pts.windows(2) {
                                let v = [w[1][0] - w[0][0], w[1][2] - w[0][2]];
                                let len = v[0].hypot(v[1]);
                                if len > 0.0 {
                                    d = [v[0] / len, v[1] / len];
                                    if left <= len {
                                        break;
                                    }
                                    left -= len;
                                }
                            }
                            d
                        };
                        let (a, b) = (dir(p.s - 2.4), dir(p.s + 2.4));
                        let turn = (a[0] * b[1] - a[1] * b[0]).clamp(-1.0, 1.0).asin().to_degrees();
                        println!("held: t {:5.1} slot {i:2} at {:9.1} {:9.1} edge {} kind {} item {} semaphore {} lane {} s {:.1} of {:.1}  body {:+.1} deg from the lane", sim.time(), p.position[0], p.position[2], p.edge, e.kind, e.item, e.semaphore, e.lane, p.s, e.length, turn);
                    }
                }
                if step % (10.0 / STEP) as u64 == 0 {
                    let s = sim.stats;
                    println!("t {:5.1} s: {} alive, {} standing at a signal, speeds {}", sim.time(), s.alive, s.at_red, poses.iter().filter(|p| p.alive).map(|p| format!("{:.0}", p.speed * 2.237)).collect::<Vec<_>>().join(" "));
                }
            }
            let s = sim.stats;
            println!("{steps} steps of {:.1} ms: mean {:.1} us, worst {:.1} us per step", STEP * 1e3, sum as f64 / steps.max(1) as f64 / 1e3, worst as f64 / 1e3);
            println!("spawned {}, taken out: far {}, lane end {}, stuck {}; most alive {}; most standing at a signal {}; stop rules served {}; smallest bumper gap {:.2} m; vehicle-steps moving {moving}; spawn lanes {}", s.spawned, s.despawned_far, s.despawned_end, s.despawned_stuck, s.peak_alive, s.peak_at_red, s.stop_rules_served, s.min_gap, s.candidates);
            println!("player: most standing behind it {}, smallest room {:.2} m, drove into it {} times (last at {:.1} {:.1}), touches {}", s.peak_queued, s.min_player_gap, s.drove_into_player, s.drove_into_at[0], s.drove_into_at[2], s.touches);
        }
        "lane" => {
            // The centre line of one lane of the graph, and the lanes that continue it.
            let edge: u32 = args.first().context("lane EDGE")?.parse()?;
            let graph = wts_nav::cache::load(&wts_nav::cache::path_for(&game)?).context("lane graph cache (run ots play or wts-nav build once)")?;
            let e = graph.edges.get(edge as usize).context("no such lane")?;
            println!("lane {edge}: kind {} item {} lane {} length {:.1} m, {} km/h, signal {}", e.kind, e.item, e.lane, e.length, e.speed_kph, e.semaphore);
            for k in 0..e.point_count as usize {
                let p = graph.point(edge, k);
                println!("  {:.1},{:.1},{:.1}", p[0], p[1], p[2]);
            }
            println!("continued by {:?}", graph.successors(edge).iter().map(|&v| wts_nav::link::edge(v)).collect::<Vec<_>>());
            println!("continues {:?}", (0..graph.edges.len() as u32).filter(|&o| graph.successors(o).iter().any(|&v| wts_nav::link::edge(v) == edge && wts_nav::link::kind(v) == wts_nav::link::CONTINUE)).collect::<Vec<_>>());
        }
        _ => bail!("wts-traffic signals --at X,Z | vehicles | run --at X,Y,Z | lane EDGE   (see the top of crates/wts-traffic/src/main.rs)"),
    }
    jobs.shutdown();
    Ok(())
}

/// For `signals --lanes`: every guarded lane of an item with where it starts and ends.
pub fn print_lanes(graph: &wts_nav::Graph, item: u64) {
    for (i, e) in graph.edges.iter().enumerate() {
        if e.kind == wts_nav::kind::PREFAB && e.semaphore >= 0 && graph.items[e.item as usize].uid == item {
            let (a, b) = (graph.point(i as u32, 0), graph.point(i as u32, e.point_count as usize - 1));
            println!("  lane {i} curve {:2} names signal {} from {:9.1} {:9.1} to {:9.1} {:9.1} length {:5.1} blinker {:2}", e.lane, e.semaphore, a[0], a[2], b[0], b[2], e.length, e.blinker());
        }
    }
}

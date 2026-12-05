//! wts-bench: the benchmark route, a dry fly-through and the frame-time gate.
//!
//! wts-bench route --generate [--seconds 600] [--speed 4] [--reach-km 30] [--out FILE] [--game DIR] [--map usa] [--jobs N]
//! wts-bench route --check [FILE] [--min-km 40] [--max-seconds 600]
//! wts-bench fly [ROUTE] --out LOG [--dt SECONDS | --realtime] [--speed X]   empty frames: the runner's own cost
//! wts-bench gate LOG [--baseline FILE]
//!
//! --game defaults to env WTS_GAME, else the Steam ATS folder. The route file
//! defaults to bench/route-ats-gate.json under the current folder.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use wts_bench::gate;
use wts_bench::generate::{self, Options};
use wts_bench::route::{ATS_MAP_SCALE, BARSTOW, GATE_MIN_KM, GATE_SECONDS, GATE_SPEED_SCALE, Route};
use wts_bench::runner::{self, Clock, FrameLog};
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;

const DEFAULT_GAME: &str = "F:/Steam/steamapps/common/American Truck Simulator";
const DEFAULT_ROUTE: &str = "bench/route-ats-gate.json";

fn take(args: &mut Vec<String>, flag: &str) -> Option<String> {
    let i = args.iter().position(|a| a == flag)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}

fn has(args: &mut Vec<String>, flag: &str) -> bool {
    args.iter().position(|a| a == flag).map(|i| args.remove(i)).is_some()
}

fn print_check(route: &Route, path: &Path, min_km: f64, max_seconds: f64) -> bool {
    let c = route.check(min_km, max_seconds);
    println!("route {} ({})", route.name, path.display());
    println!("  points          {}", c.points);
    println!("  map length      {:.2} km measured ({:.2} statute mi of map; {:.0} game mi at 1:{})", c.map_km, c.length_m / 1609.344, c.length_m * route.map_scale / 1609.344, route.map_scale);
    println!("  sectors touched {}", c.sectors);
    println!("  largest gap     {:.2} m before point {} (limit {} m)", c.max_gap_m, c.max_gap_index, route.max_gap_m);
    println!("  nearest Barstow {:.1} m from x {} z {}", c.barstow_m, BARSTOW[0], BARSTOW[1]);
    println!("  speed           {:.1} to {:.1} m/s in the file, flown at {}x: {:.0} s", c.min_speed, c.max_speed, route.speed_scale, route.duration_s());
    for p in &c.problems {
        println!("  FAIL: {p}");
    }
    if c.problems.is_empty() {
        println!("  OK: at least {min_km} km of map, at most {max_seconds} s, every segment at most {} m", route.max_gap_m);
    }
    c.problems.is_empty()
}

fn run() -> Result<bool> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let command = if args.is_empty() { String::new() } else { args.remove(0) };
    match command.as_str() {
        "route" => {
            let num = |args: &mut Vec<String>, flag: &str, default: f64| -> Result<f64> {
                Ok(take(args, flag).map(|v| v.parse()).transpose().with_context(|| flag.to_string())?.unwrap_or(default))
            };
            if has(&mut args, "--generate") {
                wts_trace::init("main");
                let game = take(&mut args, "--game").or_else(|| std::env::var("WTS_GAME").ok()).unwrap_or_else(|| DEFAULT_GAME.into());
                let out = PathBuf::from(take(&mut args, "--out").unwrap_or_else(|| DEFAULT_ROUTE.into()));
                let jobs = take(&mut args, "--jobs").and_then(|j| j.parse().ok()).unwrap_or(0);
                let opt = Options {
                    name: "ats-gate".into(),
                    map: take(&mut args, "--map").unwrap_or_else(|| "usa".into()),
                    map_scale: ATS_MAP_SCALE,
                    seconds: num(&mut args, "--seconds", GATE_SECONDS)?,
                    speed_scale: num(&mut args, "--speed", GATE_SPEED_SCALE)?,
                    reach_km: num(&mut args, "--reach-km", 30.0)?,
                    min_apart_km: 6.0,
                    through: BARSTOW,
                };
                let t = Instant::now();
                let vfs = Vfs::open(Path::new(&game)).with_context(|| game.clone())?;
                let open_ms = t.elapsed().as_secs_f64() * 1e3;
                let jobs = Jobs::new(jobs);
                let (route, s) = generate::generate(&vfs, &jobs, &opt)?;
                route.save(&out)?;
                jobs.shutdown();
                println!(
                    "generated in {:.0} ms (archives {open_ms:.0}, sectors {:.0}, graph and path {:.0})",
                    t.elapsed().as_secs_f64() * 1e3,
                    s.load_ms,
                    s.path_ms
                );
                println!(
                    "  {} sectors, {} nodes, {} roads, {} prefabs, {} cities; route crosses {} map nodes via {} waypoints, {} points in town",
                    s.sectors, s.nodes, s.roads, s.prefabs, s.cities, s.route_nodes, s.waypoints, s.town_points
                );
                for ((x, z), items) in &s.dense {
                    println!("  dense sector {x:+} {z:+}: {items} items");
                }
                let back = Route::load(&out)?;
                return Ok(print_check(&back, &out, GATE_MIN_KM, opt.seconds));
            }
            if has(&mut args, "--check") {
                let min = num(&mut args, "--min-km", GATE_MIN_KM)?;
                let max_seconds = num(&mut args, "--max-seconds", GATE_SECONDS)?;
                let path = PathBuf::from(args.first().cloned().unwrap_or_else(|| DEFAULT_ROUTE.into()));
                return Ok(print_check(&Route::load(&path)?, &path, min, max_seconds));
            }
            bail!("route needs --generate or --check");
        }
        "fly" => {
            let out = take(&mut args, "--out").context("fly needs --out LOG")?;
            let clock = if has(&mut args, "--realtime") {
                Clock::Realtime
            } else {
                Clock::Fixed(take(&mut args, "--dt").map(|d| d.parse()).transpose().context("--dt")?.unwrap_or(1.0 / 60.0))
            };
            let speed = take(&mut args, "--speed").map(|v| v.parse::<f64>()).transpose().context("--speed")?;
            let path = PathBuf::from(args.first().cloned().unwrap_or_else(|| DEFAULT_ROUTE.into()));
            let mut route = Route::load(&path)?;
            if let Some(speed) = speed {
                route.speed_scale = speed;
            }
            let t = Instant::now();
            let mut sum = 0.0;
            let log = runner::fly(&route, clock, &[], |pose, _| sum += pose.position[0]);
            std::hint::black_box(sum);
            log.save(Path::new(&out))?;
            println!("{} frames in {:.1} ms, log {out}", log.frames, t.elapsed().as_secs_f64() * 1e3);
            Ok(true)
        }
        "gate" => {
            let baseline = take(&mut args, "--baseline").map(|b| FrameLog::load(Path::new(&b))).transpose()?;
            let path = args.first().context("gate needs a LOG file")?;
            let log = FrameLog::load(Path::new(path))?;
            let verdict = gate::gate(&log, baseline.as_ref());
            println!("{path}: {} frames, route {}, clock {}", log.frames, log.route, log.clock);
            print!("{}", verdict.table());
            for f in &verdict.failures {
                println!("FAIL: {f}");
            }
            if verdict.passed() {
                let against = if baseline.is_some() { ", within 5% of the baseline" } else { "" };
                println!("PASS: no frame over {} ms{against}", gate::FRAME_LIMIT_MS);
            }
            Ok(verdict.passed())
        }
        _ => {
            eprintln!("usage: wts-bench route --generate|--check ... | fly [ROUTE] --out LOG | gate LOG [--baseline FILE]");
            Ok(false)
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

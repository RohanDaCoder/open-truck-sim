//! wts-bench: the benchmark route, a dry fly-through and the frame-time gate.
//!
//! wts-bench route --generate [--km 804.7] [--out FILE] [--game DIR] [--map usa] [--jobs N]
//! wts-bench route --check [FILE] [--min-km 804.7]
//! wts-bench fly [ROUTE] --out LOG [--dt SECONDS | --realtime]   empty frames: the runner's own cost
//! wts-bench gate LOG [--baseline FILE]
//!
//! --game defaults to env WTS_GAME, else the Steam ATS folder. The route file
//! defaults to bench/route-ats-805km.json under the current folder.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use wts_bench::gate;
use wts_bench::generate::{self, Options};
use wts_bench::route::{ATS_MAP_SCALE, BARSTOW, Route, TARGET_MAP_KM};
use wts_bench::runner::{self, Clock, FrameLog};
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;

const DEFAULT_GAME: &str = "F:/Steam/steamapps/common/American Truck Simulator";
const DEFAULT_ROUTE: &str = "bench/route-ats-805km.json";

fn take(args: &mut Vec<String>, flag: &str) -> Option<String> {
    let i = args.iter().position(|a| a == flag)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}

fn has(args: &mut Vec<String>, flag: &str) -> bool {
    args.iter().position(|a| a == flag).map(|i| args.remove(i)).is_some()
}

fn print_check(route: &Route, path: &Path, min_km: f64) -> bool {
    let c = route.check(min_km);
    println!("route {} ({})", route.name, path.display());
    println!("  points          {}", c.points);
    println!("  map length      {:.2} km measured ({:.2} statute mi of map; {:.0} game mi at 1:{})", c.map_km, c.length_m / 1609.344, c.length_m * route.map_scale / 1609.344, route.map_scale);
    println!("  sectors touched {}", c.sectors);
    println!("  largest gap     {:.2} m before point {} (limit {} m)", c.max_gap_m, c.max_gap_index, route.max_gap_m);
    println!("  nearest Barstow {:.1} m from x {} z {}", c.barstow_m, BARSTOW[0], BARSTOW[1]);
    println!("  speed           {:.1} to {:.1} m/s, {:.0} s at route speed", c.min_speed, c.max_speed, route.duration_s());
    for p in &c.problems {
        println!("  FAIL: {p}");
    }
    if c.problems.is_empty() {
        println!("  OK: at least {min_km} km of map, every segment at most {} m", route.max_gap_m);
    }
    c.problems.is_empty()
}

fn run() -> Result<bool> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let command = if args.is_empty() { String::new() } else { args.remove(0) };
    match command.as_str() {
        "route" => {
            let km = take(&mut args, "--km").map(|m| m.parse()).transpose().context("--km")?.unwrap_or(TARGET_MAP_KM);
            if has(&mut args, "--generate") {
                wts_trace::init("main");
                let game = take(&mut args, "--game").or_else(|| std::env::var("WTS_GAME").ok()).unwrap_or_else(|| DEFAULT_GAME.into());
                let out = PathBuf::from(take(&mut args, "--out").unwrap_or_else(|| DEFAULT_ROUTE.into()));
                let jobs = take(&mut args, "--jobs").and_then(|j| j.parse().ok()).unwrap_or(0);
                let opt = Options {
                    name: format!("ats-{km:.0}km"),
                    map: take(&mut args, "--map").unwrap_or_else(|| "usa".into()),
                    map_scale: ATS_MAP_SCALE,
                    map_km: km,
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
                let back = Route::load(&out)?;
                return Ok(print_check(&back, &out, km));
            }
            if has(&mut args, "--check") {
                let min = take(&mut args, "--min-km").map(|m| m.parse()).transpose().context("--min-km")?.unwrap_or(km);
                let path = PathBuf::from(args.first().cloned().unwrap_or_else(|| DEFAULT_ROUTE.into()));
                return Ok(print_check(&Route::load(&path)?, &path, min));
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
            let path = PathBuf::from(args.first().cloned().unwrap_or_else(|| DEFAULT_ROUTE.into()));
            let route = Route::load(&path)?;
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

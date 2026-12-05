//! Flies a bench route with the real streamer and the real sector loader, no
//! rendering, and reports whether every sector was ready in time.
//!
//! ```text
//! stream_fly [--route FILE] [--game DIR] [--cook DIR] [--cache DIR]
//!            [--accel N] [--deadline SECONDS] [--clear] [--jobs N]
//!            [--budget-gib N] [--lookahead SECONDS]
//! ```
//!
//! The camera moves along the route at the route's own speed. Time is
//! accelerated: one second of wall clock is `--accel` seconds of flight
//! (default 4), so the loader gets `1 / accel` of the time it has in a real
//! flight. `--budget-gib` and `--lookahead` replace the streamer's memory
//! budget and look-ahead time (defaults: the streamer's own). `--clear` deletes this map's sector cache first (a cold run).
//! The process ends itself with exit code 3 after `--deadline` seconds
//! (default 540).
//!
//! Exit code 0: every sector was Ready before the camera came within the
//! load radius of it, nothing thrashed, nothing failed. 1 otherwise.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use glam::DVec3;
use wts_bench::route::Route;
use wts_formats::defs::WorldDefs;
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;
use wts_jobs::io::Io;
use wts_stream::{SectorId, SectorIndex, StreamConfig, Streamer, WorldPos};
use wts_world::loader::LoadRecord;
use wts_world::{SectorBuilder, WorldLoader};

const DEFAULT_GAME: &str = "F:/Steam/steamapps/common/American Truck Simulator";

fn take(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}

fn flag(args: &mut Vec<String>, name: &str) -> bool {
    args.iter().position(|a| a == name).map(|i| args.remove(i)).is_some()
}

#[cfg(windows)]
fn peak_memory_bytes() -> u64 {
    use std::ffi::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        quota: [usize; 4],
        pagefile: usize,
        peak_pagefile: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
    // SAFETY: the pseudo-handle is always valid and `c` is a valid out-pointer of the stated size.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    if ok != 0 { c.peak_working_set as u64 } else { 0 }
}

#[cfg(not(windows))]
fn peak_memory_bytes() -> u64 {
    0
}

/// Puts the calling thread above the job workers, as a frame thread is, so
/// that an update is not measured while the thread waits for a core.
#[cfg(windows)]
fn raise_this_thread() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
    }
    // SAFETY: the pseudo-handle is always valid; 2 is THREAD_PRIORITY_HIGHEST.
    unsafe { SetThreadPriority(GetCurrentThread(), 2) };
}

/// CPU cycles the calling thread has run (not counting time it was off a core).
#[cfg(windows)]
fn thread_cycles() -> u64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
    }
    let mut c = 0u64;
    // SAFETY: the pseudo-handle is always valid and `c` is a valid out-pointer.
    unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) };
    c
}

#[cfg(not(windows))]
fn raise_this_thread() {}

#[cfg(not(windows))]
fn thread_cycles() -> u64 {
    0
}

fn tsc() -> u64 {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: rdtsc has no preconditions.
    unsafe {
        std::arch::x86_64::_rdtsc()
    }
    #[cfg(not(target_arch = "x86_64"))]
    0
}

/// (median, p95, worst) of a list of milliseconds.
fn spread(ms: &mut [f32]) -> (f32, f32, f32) {
    ms.sort_by(f32::total_cmp);
    let at = |q: f64| ms[(((ms.len() - 1) as f64) * q).round() as usize];
    (at(0.5), at(0.95), ms[ms.len() - 1])
}

fn row(name: &str, log: &[LoadRecord], cached: bool) -> Option<f32> {
    let mut ms: Vec<f32> = log.iter().filter(|r| r.cached == cached).map(|r| r.ms).collect();
    if ms.is_empty() {
        println!("{name:<8} {:>7} {:>10} {:>10} {:>10}", 0, "-", "-", "-");
        return None;
    }
    let (med, p95, worst) = spread(&mut ms);
    println!("{name:<8} {:>7} {med:>10.1} {p95:>10.1} {worst:>10.1}", ms.len());
    Some(med)
}

fn main() -> Result<()> {
    let started = Instant::now();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let route_path = take(&mut args, "--route").map_or_else(|| repo.join("bench/route-ats-gate.json"), PathBuf::from);
    let game = take(&mut args, "--game").or_else(|| std::env::var("WTS_GAME").ok()).unwrap_or_else(|| DEFAULT_GAME.into());
    let cook = PathBuf::from(take(&mut args, "--cook").unwrap_or_else(|| "A:/dev/cache/wts-cook".into()));
    let cache = PathBuf::from(take(&mut args, "--cache").unwrap_or_else(|| "A:/dev/cache/wts-world".into()));
    let accel: f64 = take(&mut args, "--accel").and_then(|a| a.parse().ok()).unwrap_or(4.0);
    let deadline: u64 = take(&mut args, "--deadline").and_then(|a| a.parse().ok()).unwrap_or(540);
    let workers: usize = take(&mut args, "--jobs").and_then(|a| a.parse().ok()).unwrap_or(0);
    let clear = flag(&mut args, "--clear");
    let budget_gib: Option<f64> = take(&mut args, "--budget-gib").and_then(|a| a.parse().ok());
    let lookahead: Option<f64> = take(&mut args, "--lookahead").and_then(|a| a.parse().ok());
    if !args.is_empty() {
        bail!("unknown arguments: {args:?}");
    }
    // The hard deadline: nothing below can keep the process alive past it.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(deadline));
        eprintln!("stream_fly: hard deadline of {deadline} s reached, stopping");
        std::process::exit(3);
    });

    wts_trace::init("main");
    let route = Route::load(&route_path)?;
    let vfs = Arc::new(Vfs::open(game.as_ref()).with_context(|| game.clone())?);
    let defs = Arc::new(WorldDefs::load(&vfs));
    let jobs = Jobs::new(workers);
    let io = Io::new(&jobs, 0);
    let builder = SectorBuilder::new(vfs, defs, &cook.join("index.wtsi"), &jobs, &route.map, &cache)?;
    if clear {
        for e in std::fs::read_dir(builder.cache_dir())?.flatten() {
            if e.path().extension().is_some_and(|x| x == "wsec") {
                std::fs::remove_file(e.path())?;
            }
        }
    }
    let index = SectorIndex::from_ids(builder.sectors());
    let loader_cache_dir = builder.cache_dir().to_path_buf();
    let mut cfg = StreamConfig::default();
    if let Some(g) = budget_gib {
        cfg.budget_bytes = (g * 1073741824.0) as u64;
    }
    if let Some(s) = lookahead {
        cfg.lookahead_s = s;
    }
    let mut streamer = Streamer::new(&index, cfg.clone());
    let mut loader = WorldLoader::new(builder, &jobs, Some(io.clone()));
    println!(
        "route {} ({:.1} km, {:.0} s of flight), map {} with {} sectors, {} workers, accel {accel}, load radius {:.0} m, look-ahead {:.0} s (at most {:.0} m), budget {:.1} GiB, cache {}",
        route.name,
        route.measured_m() / 1000.0,
        route.duration_s(),
        route.map,
        index.len(),
        jobs.worker_count(),
        cfg.load_radius,
        cfg.lookahead_s,
        cfg.max_lookahead,
        cfg.budget_bytes as f64 / 1073741824.0,
        if clear { "cleared (cold run)" } else { "kept" },
    );

    // Sectors within the load radius of the camera, the ones that must be Ready.
    let needed = |cam: WorldPos, out: &mut Vec<SectorId>| {
        out.clear();
        let c = cam.sector();
        let reach = (cfg.load_radius / wts_stream::SECTOR_SIZE).ceil() as i32 + 1;
        for z in c.z - reach..=c.z + reach {
            for x in c.x - reach..=c.x + reach {
                let id = SectorId::new(x, z);
                if index.contains(id) && id.ground_distance(cam) <= cfg.load_radius {
                    out.push(id);
                }
            }
        }
    };
    let mut need = Vec::with_capacity(64);
    let mut cursor = 0;
    let (p0, _) = route.at(0.0, &mut cursor);
    let start = WorldPos::new(p0[0], p0[1], p0[2]);

    // Before the flight: stand at the start until everything around it is in.
    let warm = Instant::now();
    loop {
        streamer.update(start, DVec3::ZERO, 1.0 / 60.0, &mut loader);
        needed(start, &mut need);
        if need.iter().all(|id| streamer.is_ready(*id)) && streamer.in_flight() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let warm_s = warm.elapsed().as_secs_f64();
    let warm_loads = loader.log().len();
    // The warm-up sectors are not part of the head-start measurement.
    let mut seen_ready: Vec<SectorId> = loader.take_fresh().collect();

    // The flight.
    let length = route.measured_m();
    let (mut s, mut flight_s) = (0.0f64, 0.0f64);
    let mut last = Instant::now();
    let mut late: Vec<SectorId> = Vec::new();
    let (mut late_frames, mut frames, mut worst_update_ms) = (0u64, 0u64, 0.0f64);
    // The cycles the thread ran during its slowest update and during the update that ran longest on a core.
    let (mut worst_update_cycles, mut most_cycles, mut over_1ms) = (0u64, 0u64, 0u64);
    let (tsc0, tsc_t0) = (tsc(), Instant::now());
    raise_this_thread();
    // The smallest head start: flight seconds between a sector turning Ready
    // and the camera reaching its load radius.
    let mut waiting: Vec<(SectorId, f64)> = Vec::new();
    let mut min_head_start = f64::INFINITY;
    let mut prev = p0;
    while s < length {
        std::thread::sleep(Duration::from_millis(2));
        let now = Instant::now();
        // A stalled frame must not let the camera jump: cap the step at 50 ms of wall clock.
        let dt = now.duration_since(last).as_secs_f64().min(0.05) * accel;
        last = now;
        let (p, speed) = route.at(s, &mut cursor);
        s += speed * dt;
        flight_s += dt;
        let dir = (DVec3::from(p) - DVec3::from(prev)).try_normalize().unwrap_or(DVec3::ZERO);
        prev = p;
        let cam = WorldPos::new(p[0], p[1], p[2]);
        let (t, c) = (Instant::now(), thread_cycles());
        streamer.update(cam, dir * speed, dt, &mut loader);
        let (ms, cycles) = (t.elapsed().as_secs_f64() * 1000.0, thread_cycles() - c);
        if ms > worst_update_ms {
            (worst_update_ms, worst_update_cycles) = (ms, cycles);
        }
        most_cycles = most_cycles.max(cycles);
        over_1ms += u64::from(ms > 1.0);
        frames += 1;
        for id in loader.take_fresh() {
            if !seen_ready.contains(&id) {
                seen_ready.push(id);
                waiting.push((id, flight_s));
            }
        }
        needed(cam, &mut need);
        for id in &need {
            if let Some(i) = waiting.iter().position(|w| w.0 == *id) {
                min_head_start = min_head_start.min(flight_s - waiting.swap_remove(i).1);
            }
            if !streamer.is_ready(*id) {
                late_frames += 1;
                if !late.contains(id) {
                    late.push(*id);
                }
            }
        }
    }
    let wall_s = last.duration_since(warm + Duration::from_secs_f64(warm_s)).as_secs_f64();

    let stats = *streamer.stats();
    let log = loader.log();
    let sectors: std::collections::HashSet<SectorId> = log.iter().map(|r| r.id).collect();
    let items: u64 = sectors.iter().filter_map(|id| log.iter().find(|r| r.id == *id)).map(|r| u64::from(r.items)).sum();
    let biggest = log.iter().max_by_key(|r| r.bytes);
    println!();
    println!("flight: {flight_s:.0} s of flight in {wall_s:.1} s of wall clock, {frames} frames; warm-up at the start {warm_s:.2} s for {warm_loads} sectors");
    println!("sectors loaded: {} distinct ({} loads, {} items), {} unloaded, {} failed", sectors.len(), stats.loaded, items, stats.unloaded, stats.failed);
    println!();
    println!("per-sector build time, ms (job start to package ready)");
    println!("{:<8} {:>7} {:>10} {:>10} {:>10}", "kind", "sectors", "median", "p95", "worst");
    row("cold", log, false);
    row("cached", log, true);
    println!();
    if let Some(b) = biggest {
        println!("largest package: {:.1} MiB (sector {} {}); all packages loaded at once at peak: {:.1} MiB", b.bytes as f64 / 1048576.0, b.id.x, b.id.z, stats.peak_used_bytes as f64 / 1048576.0);
    }
    println!("peak process memory (working set): {:.0} MiB", peak_memory_bytes() as f64 / 1048576.0);
    let cycles_per_ms = (tsc() - tsc0) as f64 / (tsc_t0.elapsed().as_secs_f64() * 1000.0);
    println!(
        "worst streamer update on the main thread: {worst_update_ms:.3} ms of wall clock, of which {:.3} ms on a core; the most any update ran on a core: {:.3} ms; updates over 1 ms: {over_1ms} of {frames}",
        worst_update_cycles as f64 / cycles_per_ms,
        most_cycles as f64 / cycles_per_ms
    );
    let on_disk: u64 = std::fs::read_dir(loader_cache_dir.as_path()).map(|d| d.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()).unwrap_or(0);
    println!("sector cache on disk: {:.1} MiB in {}", on_disk as f64 / 1048576.0, loader_cache_dir.display());
    println!("smallest head start (sector Ready before the camera reached its load radius): {min_head_start:.1} s of flight = {:.2} s of wall clock", min_head_start / accel);
    println!("late sectors: {} ({late_frames} sector-frames) {:?}", late.len(), late.iter().map(|i| (i.x, i.z)).collect::<Vec<_>>());
    println!("thrash: {}, budget evictions: {}, over-budget frames: {}", stats.thrash, stats.budget_evictions, stats.over_budget_frames);
    let pass = late.is_empty() && stats.thrash == 0 && stats.failed == 0;
    println!("{} in {:.1} s total", if pass { "PASS" } else { "FAIL" }, started.elapsed().as_secs_f64());
    io.shutdown();
    jobs.shutdown();
    std::process::exit(i32::from(!pass));
}

//! `wts-baseline`: frame times of the real game at fixed map spots.
//!
//! ```text
//! wts-baseline run --spots FILE --runner RW-RUN.EXE --repo ROADWRIGHT --mod START-MOD --run-dir DIR
//!                  [--only ID,ID] [--secs 35] [--warm 25] [--size 1920x1080] [--cam cam2]
//!                  [--cfg k=v]...
//! wts-baseline summarize LOG...            mean, p50, p95, p99 and max of raw logs
//! wts-baseline report --spots FILE --run-dir DIR --out docs/bench.md
//! ```
//!
//! How a spot is measured. `rw-run launch --bridge --preview MAP --start ...` puts the truck on
//! the road; it then lets go of the bridge pipe.
//! This tool takes the pipe, presses the camera button, takes a screenshot, and asks the bridge for its frame counter about 10,000 times a
//! second. The bridge raises that counter once per SCS telemetry frame (one per rendered frame),
//! so every change of the counter is one frame, stamped with this tool's clock. One line per
//! change goes to `<run-dir>/logs/<id>.frames.csv` as `t_us,frame`. A frame's time is the gap to
//! the line before; when the counter moved by more than one between two polls the gap is split
//! evenly and counted under "merged".

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// Time between two polls of the bridge.
const POLL: Duration = Duration::from_micros(100);

#[derive(Deserialize)]
struct SpotFile {
    map: String,
    spots: Vec<Spot>,
}

#[derive(Deserialize, Clone)]
struct Spot {
    id: String,
    name: String,
    kind: String,
    pos: [f64; 3],
    forward: [f64; 2],
}

impl Spot {
    /// 0 north (-Z), 90 east (+X).
    fn heading_deg(&self) -> f64 {
        self.forward[0].atan2(-self.forward[1]).to_degrees().rem_euclid(360.0)
    }
}

fn take(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    if i + 1 >= args.len() {
        return None;
    }
    let v = args.remove(i + 1);
    args.remove(i);
    Some(v)
}

fn spots(path: &str) -> Result<SpotFile> {
    let text = std::fs::read_to_string(path).with_context(|| format!("spots file {path}"))?;
    Ok(serde_json::from_str(&text)?)
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = if args.is_empty() { String::new() } else { args.remove(0) };
    match cmd.as_str() {
        "run" => run(args),
        "summarize" => {
            if args.is_empty() {
                bail!("summarize LOG...");
            }
            println!("{}", Stats::header());
            for a in &args {
                let s = Stats::of_log(Path::new(a))?;
                println!("{}", s.row(a));
            }
            Ok(())
        }
        "report" => report(args),
        _ => bail!("wts-baseline run | summarize | report (see the top of main.rs)"),
    }
}

// ---------------------------------------------------------------- bridge pipe

struct Pipe {
    reader: BufReader<File>,
    writer: File,
    line: String,
}

impl Pipe {
    fn open(name: &str) -> std::io::Result<Self> {
        let file = std::fs::OpenOptions::new().read(true).write(true).open(name)?;
        let writer = file.try_clone()?;
        Ok(Self { reader: BufReader::new(file), writer, line: String::new() })
    }

    fn ask(&mut self, request: &str) -> std::io::Result<&str> {
        self.writer.write_all(request.as_bytes())?;
        self.line.clear();
        if self.reader.read_line(&mut self.line)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        Ok(&self.line)
    }

    /// The bridge's frame counter.
    fn frames(&mut self) -> Result<u64> {
        let line = self.ask("{\"cmd\":\"status\"}\n")?;
        number_after(line, "\"frames\":").with_context(|| format!("no frame counter in {line}"))
    }

    fn state(&mut self) -> Result<serde_json::Value> {
        Ok(serde_json::from_str(self.ask("{\"cmd\":\"state\"}\n")?)?)
    }
}

fn number_after(text: &str, key: &str) -> Option<u64> {
    let rest = &text[text.find(key)? + key.len()..];
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

// ---------------------------------------------------------------- run

fn run(mut args: Vec<String>) -> Result<()> {
    let file = spots(&take(&mut args, "--spots").context("--spots FILE")?)?;
    let runner = PathBuf::from(take(&mut args, "--runner").context("--runner RW-RUN.EXE")?);
    let repo = take(&mut args, "--repo").context("--repo ROADWRIGHT")?;
    let start_mod = take(&mut args, "--mod").context("--mod START-MOD")?;
    let run_dir = PathBuf::from(take(&mut args, "--run-dir").context("--run-dir DIR")?);
    let secs: u64 = take(&mut args, "--secs").map_or(Ok(35), |s| s.parse())?;
    let warm: u64 = take(&mut args, "--warm").map_or(Ok(25), |s| s.parse())?;
    let size = take(&mut args, "--size").unwrap_or_else(|| "1920x1080".into());
    let cam = take(&mut args, "--cam").unwrap_or_else(|| "cam2".into());
    let only: Option<Vec<String>> = take(&mut args, "--only").map(|s| s.split(',').map(str::to_string).collect());
    let mut cfg = Vec::new();
    while let Some(kv) = take(&mut args, "--cfg") {
        cfg.push(kv);
    }
    let (w, h) = size.split_once('x').context("--size WxH")?;
    for p in [&run_dir, &PathBuf::from(&start_mod), &PathBuf::from(&repo), &runner] {
        if !p.is_absolute() {
            bail!("{} must be an absolute path", p.display());
        }
    }
    for d in ["logs", "shots", "reports"] {
        std::fs::create_dir_all(run_dir.join(d))?;
    }
    let home = run_dir.join("home");

    for spot in &file.spots {
        if only.as_ref().is_some_and(|o| !o.contains(&spot.id)) {
            continue;
        }
        eprintln!("== {} ({})", spot.id, spot.name);
        let report = run_dir.join("reports").join(format!("{}.json", spot.id));
        let start = format!("{},{},{},{},{}", spot.pos[0], spot.pos[1], spot.pos[2], spot.forward[0], spot.forward[1]);
        let mut c = Command::new(&runner);
        c.args(["launch", "--repo", &repo, "--mod", &start_mod, "--preview", &file.map, "--bridge"])
            .arg("--home")
            .arg(&home)
            .args(["--start", &start])
            // rw-run ends once the game log has been quiet this long after it let go of the
            // pipe; that must outlast the capture.
            .args(["--secs", "420", "--settle", &(warm + secs + 40).to_string()])
            .args(["--cfg", &format!("r_mode_width={w}"), "--cfg", &format!("r_mode_height={h}")])
            .args(["--cfg", "r_vsync=0", "--cfg", "r_scale_x=1", "--cfg", "r_scale_y=1"])
            // The game caps frames at 300 a second, and at 30 when its window is not the active one.
            .args(["--cfg", "t_limit_fps=1000", "--cfg", "t_limit_fps_inactive=1000", "--cfg", "t_locked_fps=0"])
            // The game's own fps counter, so each picture carries a second reading.
            .args(["--cfg", "g_fps=1"])
            .arg("--out")
            .arg(&report);
        for kv in &cfg {
            c.args(["--cfg", kv]);
        }
        let mut child = c.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().with_context(|| format!("start {}", runner.display()))?;
        // rw-run prints "rw-run: pid N pipe NAME" once the game is started.
        let mut pipe_name = None;
        let mut err = BufReader::new(child.stderr.take().context("stderr")?);
        let mut line = String::new();
        while err.read_line(&mut line)? > 0 {
            eprint!("  {line}");
            if let Some(i) = line.find(" pipe ") {
                pipe_name = Some(line[i + 6..].trim().to_string());
                break;
            }
            line.clear();
        }
        // Keep draining so rw-run never blocks on a full pipe.
        let drain = std::thread::spawn(move || {
            let mut l = String::new();
            while err.read_line(&mut l).is_ok_and(|n| n > 0) {
                eprint!("  {l}");
                l.clear();
            }
        });
        let result = match pipe_name {
            Some(name) => capture(&name, spot, &run_dir, &home, warm, secs, &cam, &size, &mut child),
            None => Err(anyhow::anyhow!("rw-run printed no pipe name")),
        };
        let status = child.wait()?;
        let _ = drain.join();
        if let Err(e) = &result {
            eprintln!("  {}: capture failed: {e:#}", spot.id);
        }
        eprintln!("  rw-run exit {status}");
        keep_outputs(&report, &home, &run_dir, &spot.id)?;
        if let Ok(log) = result {
            let s = Stats::of_log(&log)?;
            println!("{}", Stats::header());
            println!("{}", s.row(&spot.id));
        }
    }
    Ok(())
}

/// Waits for rw-run to let go of the bridge pipe, warms up, then logs frames.
#[allow(clippy::too_many_arguments)]
fn capture(pipe_name: &str, spot: &Spot, run_dir: &Path, home: &Path, warm: u64, secs: u64, cam: &str, size: &str, child: &mut std::process::Child) -> Result<PathBuf> {
    let t0 = Instant::now();
    // The bridge serves one client at a time: the pipe cannot be opened until
    // rw-run has disconnected.
    let mut pipe = loop {
        match Pipe::open(pipe_name) {
            Ok(p) => break p,
            Err(_) if t0.elapsed() < Duration::from_secs(360) => {
                if child.try_wait()?.is_some() {
                    bail!("rw-run ended before the bridge pipe was free");
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(e) => bail!("bridge pipe {pipe_name}: {e}"),
        }
    };
    // rw-run can let go while the map still loads: wait for a placed truck and running frames.
    loop {
        let v = pipe.state()?;
        let placed = v["position"][0].as_f64().is_some_and(|x| x != 0.0);
        if placed && v["frame"].as_u64().unwrap_or(0) > 300 && v["paused"].as_bool() == Some(false) {
            break;
        }
        if t0.elapsed() > Duration::from_secs(300) {
            bail!("the game never reached a driving truck: {v}");
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    eprintln!("  truck placed after {:.0} s; warming up {warm} s", t0.elapsed().as_secs_f64());
    // Camera first (a press while the map still loads is lost, so it is sent twice), then
    // the picture, then the rest of the warm-up.
    let t = Instant::now();
    let press = format!("{{\"cmd\":\"press\",\"input\":\"{cam}\"}}
");
    std::thread::sleep(Duration::from_secs(5));
    pipe.ask(&press)?;
    std::thread::sleep(Duration::from_secs(3));
    pipe.ask(&press)?;
    std::thread::sleep(Duration::from_secs(2));
    let shots = home.join("American Truck Simulator").join("screenshot");
    let count = || std::fs::read_dir(&shots).map_or(0, |d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "png")).count());
    let had = count();
    pipe.ask("{\"cmd\":\"press\",\"input\":\"screenshot\"}
")?;
    let s = Instant::now();
    while count() == had && s.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(200));
    }
    if count() == had {
        eprintln!("  no screenshot appeared");
    }
    while t.elapsed() < Duration::from_secs(warm) {
        pipe.frames()?;
        std::thread::sleep(Duration::from_millis(50));
    }
    let before = pipe.state()?;
    if before["paused"].as_bool() == Some(true) {
        bail!("the game is paused");
    }

    let path = run_dir.join("logs").join(format!("{}.frames.csv", spot.id));
    let mut rows: Vec<(u64, u64)> = Vec::with_capacity(secs as usize * 1000);
    let mut polls = 0u64;
    let begin = Instant::now();
    let mut last = pipe.frames()?;
    rows.push((0, last));
    let limit = Duration::from_secs(secs);
    loop {
        let sent = Instant::now();
        let f = pipe.frames()?;
        let now = Instant::now();
        polls += 1;
        if f != last {
            rows.push(((now - begin).as_micros() as u64, f));
            last = f;
        }
        if now - begin >= limit {
            break;
        }
        while sent.elapsed() < POLL {
            std::hint::spin_loop();
        }
    }
    let took = begin.elapsed();
    let after = pipe.state()?;
    drop(pipe);

    let mut out = std::io::BufWriter::new(File::create(&path)?);
    let pose = |v: &serde_json::Value| format!("pos {} heading_turns {} speed {}", v["position"], v["heading"], v["speed"]);
    writeln!(out, "# wts-baseline frame log v1")?;
    writeln!(out, "# spot {} | {} | {}", spot.id, spot.name, spot.kind)?;
    writeln!(out, "# start {},{},{} forward {},{} heading_deg {:.1}", spot.pos[0], spot.pos[1], spot.pos[2], spot.forward[0], spot.forward[1], spot.heading_deg())?;
    writeln!(out, "# camera {cam} (bridge button, pressed before the warm-up), window {size}")?;
    writeln!(out, "# truck before: {}", pose(&before))?;
    writeln!(out, "# truck after: {}", pose(&after))?;
    let sim = |v: &serde_json::Value| v["simulation_us"].as_u64().unwrap_or(0);
    writeln!(out, "# game simulation time advanced {:.3} s during the capture", (sim(&after) - sim(&before)) as f64 / 1e6)?;
    writeln!(out, "# source: rw-bridge status.frames (SCS telemetry frame counter), polled {polls} times in {:.3} s = one poll per {:.0} us", took.as_secs_f64(), took.as_micros() as f64 / polls as f64)?;
    writeln!(out, "# columns: t_us since capture start, frame counter")?;
    for (t, f) in &rows {
        writeln!(out, "{t},{f}")?;
    }
    out.flush()?;
    eprintln!("  wrote {} ({} lines)", path.display(), rows.len());
    Ok(path)
}

/// Copies the last screenshot and the game's config out of the test home.
fn keep_outputs(report: &Path, home: &Path, run_dir: &Path, id: &str) -> Result<()> {
    let shots = home.join("American Truck Simulator").join("screenshot");
    let mut pngs: Vec<PathBuf> = std::fs::read_dir(&shots)
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect())
        .unwrap_or_default();
    pngs.sort();
    if let Some(last) = pngs.last() {
        std::fs::copy(last, run_dir.join("shots").join(format!("{id}.png")))?;
    } else {
        eprintln!("  no screenshot in {}", shots.display());
    }
    // One game at a time uses this home, so the pictures of this spot can go.
    for p in pngs {
        let _ = std::fs::remove_file(p);
    }
    let cfg = home.join("American Truck Simulator").join("config.cfg");
    if cfg.is_file() {
        std::fs::copy(&cfg, run_dir.join("config.cfg"))?;
    }
    if !report.is_file() {
        eprintln!("  rw-run wrote no report");
    }
    Ok(())
}

// ---------------------------------------------------------------- statistics

struct Stats {
    frames: usize,
    merged: usize,
    seconds: f64,
    mean: f64,
    min: f64,
    p50: f64,
    p95: f64,
    p99: f64,
    max: f64,
    poll_us: Option<f64>,
}

impl Stats {
    fn of_log(path: &Path) -> Result<Stats> {
        let text = std::fs::read_to_string(path).with_context(|| format!("log {}", path.display()))?;
        let mut poll_us = None;
        let mut rows: Vec<(u64, u64)> = Vec::new();
        for line in text.lines() {
            if let Some(c) = line.strip_prefix('#') {
                if let Some(i) = c.find("one poll per ") {
                    poll_us = c[i + 13..].split_whitespace().next().and_then(|v| v.parse().ok());
                }
                continue;
            }
            let (t, f) = line.split_once(',').with_context(|| format!("bad line {line}"))?;
            rows.push((t.parse()?, f.parse()?));
        }
        if rows.len() < 3 {
            bail!("{}: fewer than two frames", path.display());
        }
        let mut ms = Vec::with_capacity(rows.len());
        let mut merged = 0;
        for pair in rows.windows(2) {
            let k = (pair[1].1 - pair[0].1).max(1);
            let each = (pair[1].0 - pair[0].0) as f64 / 1000.0 / k as f64;
            merged += (k - 1) as usize;
            for _ in 0..k {
                ms.push(each);
            }
        }
        let seconds = (rows[rows.len() - 1].0 - rows[0].0) as f64 / 1e6;
        ms.sort_by(|a, b| a.total_cmp(b));
        // Nearest rank.
        let pct = |p: f64| ms[((p / 100.0 * ms.len() as f64).ceil() as usize).clamp(1, ms.len()) - 1];
        Ok(Stats {
            frames: ms.len(),
            merged,
            seconds,
            mean: seconds * 1000.0 / ms.len() as f64,
            min: ms[0],
            p50: pct(50.0),
            p95: pct(95.0),
            p99: pct(99.0),
            max: ms[ms.len() - 1],
            poll_us,
        })
    }

    fn header() -> &'static str {
        "spot                      secs  frames  merged  mean ms   p50 ms   p95 ms   p99 ms   max ms   min ms  mean fps  max fps"
    }

    fn row(&self, name: &str) -> String {
        let name = Path::new(name).file_name().map_or(name.to_string(), |n| n.to_string_lossy().replace(".frames.csv", ""));
        format!(
            "{name:24} {:5.1} {:7} {:7} {:8.2} {:8.2} {:8.2} {:8.2} {:8.2} {:8.2} {:9.1} {:8.1}",
            self.seconds,
            self.frames,
            self.merged,
            self.mean,
            self.p50,
            self.p95,
            self.p99,
            self.max,
            self.min,
            1000.0 / self.mean,
            1000.0 / self.min
        )
    }
}

// ---------------------------------------------------------------- report

/// Config lines worth quoting: display mode, vsync and caps, scaling, the quality settings.
const CONFIG_KEYS: &[&str] = &[
    "r_mode_width", "r_mode_height", "r_mode_refresh", "r_fullscreen", "r_vsync", "r_scale_x", "r_scale_y", "r_aa", "r_ssao", "r_dof", "r_sunshafts",
    "r_normal_maps", "r_texture_detail", "r_anisotropy_factor", "r_sun_shadow_quality", "r_sun_shadow_texture_size", "r_fake_shadows",
    "r_interior_shadow", "r_cloud_shadows", "r_light_flares", "r_color_correction", "r_mirror_group", "r_mirror_view_distance",
    "r_mirror_scale_x", "r_mirror_scale_y", "r_deferred_mirrors", "g_reflection", "g_reflection_scale", "g_grass_density", "g_veg_detail",
    "g_traffic", "g_pedestrian", "g_lod_factor_traffic", "g_lod_factor_parked", "g_lod_factor_pedestrian", "g_light_distance_factor",
    "g_light_span_factor", "g_hq_3d_scale",
];

fn report(mut args: Vec<String>) -> Result<()> {
    let spots_path = take(&mut args, "--spots").context("--spots FILE")?;
    let file = spots(&spots_path)?;
    let run_dir = PathBuf::from(take(&mut args, "--run-dir").context("--run-dir DIR")?);
    let out = take(&mut args, "--out").context("--out FILE")?;
    // How the run folder is written in the document (the real one may sit elsewhere).
    let shown = take(&mut args, "--shown-as").unwrap_or_else(|| "run/baseline".into());
    let mut md = String::new();
    md.push_str("# Real-game frame-time baseline (ATS)\n\n");
    md.push_str("Written by `wts-baseline report`; do not edit by hand. Every number here is measured.\n\n");
    md.push_str("| Spot | Kind | Position (x, y, z) | Heading | Secs | Frames | Mean ms | p50 ms | p95 ms | p99 ms | Max ms | Mean fps | Max fps |\n");
    md.push_str("|---|---|---|---|---|---|---|---|---|---|---|---|---|\n");
    let mut logs = String::new();
    let mut merged = 0;
    let mut frames = 0;
    let mut poll: Vec<f64> = Vec::new();
    for s in &file.spots {
        let log = run_dir.join("logs").join(format!("{}.frames.csv", s.id));
        let Ok(st) = Stats::of_log(&log) else {
            eprintln!("no log for {}", s.id);
            continue;
        };
        md.push_str(&format!(
            "| {} (`{}`) | {} | {:.1}, {:.1}, {:.1} | {:.1} | {:.1} | {} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {:.1} | {:.1} |\n",
            s.name, s.id, s.kind, s.pos[0], s.pos[1], s.pos[2], s.heading_deg(), st.seconds, st.frames, st.mean, st.p50, st.p95, st.p99, st.max,
            1000.0 / st.mean, 1000.0 / st.min
        ));
        logs.push_str(&format!("- `{shown}/logs/{}.frames.csv`, picture `{shown}/shots/{}.png`\n", s.id, s.id));
        merged += st.merged;
        frames += st.frames;
        poll.extend(st.poll_us);
    }
    md.push_str("\nHeading: 0 north (-Z), 90 east (+X). Max fps is 1000 / the shortest frame of the log.\n");
    if let Ok(notes) = std::fs::read_to_string(run_dir.join("notes.md")) {
        md.push('\n');
        md.push_str(notes.trim_end());
        md.push('\n');
    }
    md.push_str("\n## Timing resolution\n\n");
    let mean_poll = poll.iter().sum::<f64>() / poll.len().max(1) as f64;
    md.push_str(&format!(
        "The frame counter was polled once per {mean_poll:.0} us on average, so each frame time carries up to that much error either way; the mean does not (it is capture time / frames). {merged} of {frames} frames ({:.2} %) changed the counter by more than one between two polls; their time is split evenly.\n",
        100.0 * merged as f64 / frames.max(1) as f64
    ));
    md.push_str("\n## Settings of the isolated home\n\n");
    if let Ok(sys) = std::fs::read_to_string(run_dir.join("system.txt")) {
        for l in sys.lines().filter(|l| !l.trim().is_empty()) {
            md.push_str(&format!("- {l}\n"));
        }
    }
    md.push_str(&format!("\nLines of `{shown}/config.cfg` as the game left it after the last run:\n\n```\n"));
    let cfg = std::fs::read_to_string(run_dir.join("config.cfg")).unwrap_or_default();
    for key in CONFIG_KEYS {
        if let Some(l) = cfg.lines().find(|l| l.starts_with(&format!("uset {key} "))) {
            md.push_str(l.trim_end());
            md.push('\n');
        }
    }
    // Anything that looks like a frame cap, whatever its name.
    for l in cfg.lines().filter(|l| (l.contains("fps") || l.contains("limit")) && l.starts_with("uset ")) {
        md.push_str(l.trim_end());
        md.push('\n');
    }
    md.push_str("```\n\n## Raw logs\n\nGitignored, on this PC only. `wts-baseline summarize <log>` prints the same numbers as the table.\n\n");
    md.push_str(&logs);
    std::fs::write(&out, md)?;
    println!("wrote {out}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_split_merged_frames() {
        let dir = std::env::temp_dir().join(format!("wts-baseline-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.frames.csv");
        std::fs::write(&p, "# one poll per 100 us\n0,10\n4000,11\n8000,12\n20000,14\n").unwrap();
        let s = Stats::of_log(&p).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((s.frames, s.merged), (4, 1));
        assert_eq!(s.mean, 5.0);
        assert_eq!((s.min, s.p50, s.max), (4.0, 4.0, 6.0));
        assert_eq!(s.poll_us, Some(100.0));
    }

    #[test]
    fn frame_counter_is_read_from_a_status_line() {
        assert_eq!(number_after("{\"reply\":\"status\",\"frames\":1234,\"hooks\":[]}", "\"frames\":"), Some(1234));
    }

    #[test]
    fn heading_follows_the_forward_vector() {
        let s = Spot { id: String::new(), name: String::new(), kind: String::new(), pos: [0.0; 3], forward: [1.0, 0.0] };
        assert_eq!(s.heading_deg(), 90.0);
    }
}

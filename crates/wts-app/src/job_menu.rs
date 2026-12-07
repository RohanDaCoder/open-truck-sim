//! The job flow on screen for a person (`docs/jobs.md`, "The list on screen").
//!
//! `ots play` without `--job` starts with no trailer. J opens the list of the
//! city's offers (cargo, from, to, distance, pay: what `ots jobs` prints), the
//! arrows move, Enter takes one. The taken job's trailer is loaded on its own
//! thread and stands uncoupled in the pick-up place; the route advisor and the
//! maps lead to it; a line at the bottom of the window says the next step
//! (drive to the trailer, couple, drive, park, uncouple). After the delivery a
//! panel shows the distance and the pay, and J opens the list again.
//!
//! What is shown follows the stock game's job screen (a table of offers with a
//! detail column for the selected one); it is drawn with the dashboard's own
//! overlay and font, not with the game's UI files.
//!
//! `--menu-script N` plays the flow without a person: it sends the same keys
//! (J, Down, Enter, H) into the same queue the window's key events go to. The
//! one step it does not drive is the way from the start to the pick-up yard:
//! the truck is put 6 m in front of the waiting trailer and backs under it.
//!
//! A frame allocates nothing: the rows' numbers are formatted once when the
//! offers arrive, the prompt goes into a fixed buffer.

use std::fmt::Write;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use anyhow::{Context, Result};
use glam::Quat;
use winit::keyboard::KeyCode;
use wts_drive::{TrailerChoice, TruckSpec, TruckState};
use wts_formats::vfs::Vfs;
use wts_freight::delivery::Stage;
use wts_freight::route::{Line, Route, Tracker};
use wts_input::Controls;
use wts_jobs::{Handle, Jobs};
use wts_nav::Graph;
use wts_nav::query::{Hit, RouteScratch};
use wts_render::overlay::{Overlay, TextBuf};
use wts_render::{Renderer, SharedChunk};

use super::freight::{self, Job, Loaded};
use super::trailer_model::{self, Hitch, TrailerDraw};
use super::{Sim, standing_height};
use crate::Common;
use crate::ui::route as shown;

const SMALL: usize = 0;
const MEDIUM: usize = 1;
const BIG: usize = 2;
const TEXT: [u8; 4] = [240, 242, 245, 255];
const DIM: [u8; 4] = [176, 182, 192, 255];
/// Nearly solid: the overlay blends in linear light, where 235 still lets a bright ground show through.
const PANEL: [u8; 4] = [8, 10, 14, 252];
const ROW: [u8; 4] = [26, 29, 36, 255];
/// The brand's amber (`docs/brand.md`).
const AMBER: [u8; 4] = [255, 176, 0, 255];
const DARK: [u8; 4] = [8, 10, 14, 255];
/// Rows of the list on screen at once.
const VISIBLE: usize = 14;
/// The trailer is put in its place once the truck is this near, metres (the ground there is solid by then).
const PLACE_M: f64 = 400.0;
/// The scripted run starts this far in front of the coupling place, metres.
const SCRIPT_AHEAD_M: f64 = 6.0;

// ---- keys ----------------------------------------------------------------------

struct Keys {
    /// The menu is there at all (no `--job`, no `--trailer`).
    on: bool,
    /// The list or the delivered panel is up: arrows, Enter and Esc are the menu's.
    modal: bool,
    queue: [Option<KeyCode>; 16],
}

static KEYS: Mutex<Keys> = Mutex::new(Keys { on: false, modal: false, queue: [None; 16] });

/// A key the window got. True when it was the menu's (the caller then does nothing else with it).
pub(super) fn key(code: KeyCode) -> bool {
    let Ok(mut k) = KEYS.lock() else { return false };
    let mine = k.on && (code == KeyCode::KeyJ || (k.modal && matches!(code, KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::PageUp | KeyCode::PageDown | KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Escape)));
    if mine && let Some(slot) = k.queue.iter_mut().find(|s| s.is_none()) {
        *slot = Some(code);
    }
    mine
}

// ---- the command line ------------------------------------------------------------

pub(super) struct Args {
    /// `--menu-script N`: the scripted run takes offer N (1-based).
    script: Option<usize>,
    seed: u64,
}

impl Args {
    /// True when the arguments ask for the scripted key run (it is a scripted run of `ots play`).
    pub fn scripted(args: &[String]) -> bool {
        args.iter().any(|a| a == "--menu-script")
    }

    /// Takes `--menu-script N` and reads `--seed S` (left in place for `--job`).
    pub fn take(args: &mut Vec<String>) -> Result<Args> {
        let script = crate::take(args, "--menu-script").map(|s| s.parse::<usize>()).transpose().context("--menu-script N")?;
        let seed = args.iter().position(|a| a == "--seed").and_then(|i| args.get(i + 1)).map(|s| s.parse::<u64>()).transpose().context("--seed")?.unwrap_or(0);
        Ok(Args { script, seed })
    }
}

// ---- the menu --------------------------------------------------------------------

/// One offer's texts, made once.
struct Row {
    cargo: TextBuf<32>,
    from: TextBuf<28>,
    to: TextBuf<40>,
    distance: TextBuf<16>,
    pay: TextBuf<16>,
    mass: TextBuf<24>,
    trailer: TextBuf<48>,
    time: TextBuf<16>,
    per: TextBuf<20>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    /// No job: the list can be opened.
    Free,
    /// A job is taken: to its trailer, under it, couple.
    ToTrailer,
    /// Coupled: the job itself (freight.rs) runs.
    Hauling,
    Delivered,
}

/// What the frame loop is asked to do after [`Menu::frame`].
pub(super) enum Act {
    None,
    /// Save a picture of this frame under this name.
    Shot(&'static str),
    /// The scripted run is over.
    End,
}

/// What [`Menu::frame`] reads and changes of the frame loop.
pub(super) struct Ctx<'a> {
    pub job: &'a mut Option<Job>,
    pub trailer: &'a mut Option<TrailerDraw>,
    pub truck_only: Option<&'a SharedChunk>,
    pub renderer: &'a mut Renderer,
    pub jobs: &'a Jobs,
    pub vfs: &'a Arc<Vfs>,
    pub graph: &'a Arc<Graph>,
    pub spec: &'a TruckSpec,
    pub sim: &'a Sim,
    pub common: &'a Common,
    /// The H key's flag.
    pub hitch: &'a mut bool,
    /// The frame loop's move to another place (as F2 does it).
    pub settle: &'a mut Option<([f64; 3], [f64; 2], bool, Instant)>,
    pub truck: &'a TruckState,
    pub coupled: bool,
    pub time_s: f64,
    pub dt: f64,
}

type Built = Result<(TrailerDraw, Hitch)>;

struct Script {
    pick: usize,
    step: u8,
    /// When the step began, seconds of the run.
    since: f64,
    /// The run's clock, and when the backing began.
    clock: f64,
    start: f64,
    presses: usize,
    stopped: bool,
    next_pulse: f64,
    want_hitch: bool,
    done: bool,
    failed: Option<&'static str>,
}

pub(super) struct Menu {
    city: &'static str,
    seed: u64,
    play_script: bool,
    loading: Option<JoinHandle<Result<Loaded>>>,
    loaded: Option<Loaded>,
    load_failed: bool,
    rows: Vec<Row>,
    open: bool,
    selected: usize,
    top: usize,
    phase: Phase,
    /// The taken job until its trailer is coupled; then the frame loop has it.
    staged: Option<Job>,
    building: Option<JoinHandle<Built>>,
    built: Option<(TrailerDraw, Hitch)>,
    placed: bool,
    /// Texts of the taken job, for the prompts and the delivered panel.
    from_name: TextBuf<40>,
    to_name: TextBuf<40>,
    cargo_name: TextBuf<32>,
    /// The way to the pick-up place.
    scratch: Arc<Mutex<RouteScratch>>,
    pending: Option<Handle<Option<Route>>>,
    line: Option<Arc<Line>>,
    tracker: Tracker,
    /// Where the taken job's way starts on the lane graph: the pick-up yard's road.
    pickup: Option<Hit>,
    off_s: f64,
    scale: f64,
    metric: bool,
    avg_kph: f64,
    prompt: TextBuf<112>,
    /// The delivered panel: its two numbers, and whether it is up.
    result: [TextBuf<24>; 2],
    panel: bool,
    script: Option<Script>,
}

fn pretty(out: &mut impl Write, token: &str) {
    let mut up = true;
    for c in token.chars() {
        let c = if c == '_' { ' ' } else { c };
        let _ = out.write_char(if up { c.to_ascii_uppercase() } else { c });
        up = c == ' ';
    }
}

/// A number with thousands separators.
fn grouped(out: &mut impl Write, v: f64) {
    let n = v.round().max(0.0) as u64;
    let mut digits = [0u8; 20];
    let mut len = 0;
    let mut rest = n;
    loop {
        digits[len] = (rest % 10) as u8;
        len += 1;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    for i in (0..len).rev() {
        let _ = out.write_char((b'0' + digits[i]) as char);
        if i > 0 && i % 3 == 0 {
            let _ = out.write_char(',');
        }
    }
}

fn yaw_quat(heading: [f64; 2]) -> [f32; 4] {
    Quat::from_rotation_y((-heading[0] as f32).atan2(-heading[1] as f32)).to_array()
}

impl Menu {
    /// `available`: no job and no trailer were asked for on the command line, on the American map.
    pub fn new(a: Args, available: bool, play_script: bool, map: &str) -> Option<Menu> {
        if !available || (play_script && a.script.is_none()) {
            return None;
        }
        if let Ok(mut k) = KEYS.lock() {
            k.on = true;
        }
        let (scale, metric) = freight::map_units(map);
        Some(Menu {
            city: "barstow",
            seed: a.seed,
            play_script,
            loading: None,
            loaded: None,
            load_failed: false,
            rows: Vec::new(),
            open: false,
            selected: 0,
            top: 0,
            phase: Phase::Free,
            staged: None,
            building: None,
            built: None,
            placed: false,
            from_name: TextBuf::new(),
            to_name: TextBuf::new(),
            cargo_name: TextBuf::new(),
            scratch: Arc::new(Mutex::new(RouteScratch::default())),
            pending: None,
            line: None,
            tracker: Tracker::default(),
            pickup: None,
            off_s: 0.0,
            scale,
            metric,
            avg_kph: 62.0,
            prompt: TextBuf::new(),
            result: [TextBuf::new(), TextBuf::new()],
            panel: false,
            script: a.script.map(|pick| Script { pick, step: 0, since: 0.0, clock: 0.0, start: 0.0, presses: 0, stopped: false, next_pulse: 0.0, want_hitch: false, done: false, failed: None }),
        })
    }

    /// Starts reading the city's offers on a thread of its own (the first J).
    fn load(&mut self, c: &Ctx<'_>) {
        if self.loading.is_some() || self.loaded.is_some() || self.load_failed {
            return;
        }
        let common = Common { game: c.common.game.clone(), cache: c.common.cache.clone(), map: c.common.map.clone(), jobs: c.common.jobs };
        let (vfs, jobs, graph, city, seed) = (c.vfs.clone(), c.jobs.clone(), c.graph.clone(), self.city, self.seed);
        self.loading = std::thread::Builder::new().name("job-list".into()).spawn(move || freight::load(&common, &vfs, &jobs, Some(graph), city, seed)).ok();
    }

    fn rows(&mut self) {
        let Some(l) = self.loaded.as_ref() else { return };
        self.avg_kph = l.defs.economy.avg_speed_kph.max(1.0);
        self.rows = l
            .offers
            .iter()
            .map(|o| {
                let (from, to) = (&l.sites[o.source], &l.sites[o.dest]);
                let mut r = Row { cargo: TextBuf::new(), from: TextBuf::new(), to: TextBuf::new(), distance: TextBuf::new(), pay: TextBuf::new(), mass: TextBuf::new(), trailer: TextBuf::new(), time: TextBuf::new(), per: TextBuf::new() };
                pretty(&mut r.cargo, &o.cargo);
                let _ = r.from.write_str(freight::company_name(&l.defs, from));
                let _ = write!(r.to, "{}, ", freight::company_name(&l.defs, to));
                pretty(&mut r.to, &to.city);
                let (dist, unit) = if self.metric { (o.map_km, "km") } else { (o.map_km / 1.609_344, "mi") };
                let _ = write!(r.distance, "{dist:.1} {unit}");
                let _ = r.pay.write_str("$ ");
                grouped(&mut r.pay, o.pay);
                if self.metric {
                    grouped(&mut r.mass, f64::from(o.cargo_kg));
                    let _ = write!(r.mass, " kg, {} unit{}", o.units, if o.units == 1 { "" } else { "s" });
                } else {
                    grouped(&mut r.mass, f64::from(o.cargo_kg) * 2.204_623);
                    let _ = write!(r.mass, " lb, {} unit{}", o.units, if o.units == 1 { "" } else { "s" });
                }
                // "scs.dropdeck.single_48_3.dropdeck_alu" reads as "Dropdeck, single 48 3".
                let mut parts = l.defs.trailers[o.trailer].name.split('.').skip(1);
                pretty(&mut r.trailer, parts.next().unwrap_or(&l.defs.trailers[o.trailer].name));
                if let Some(kind) = parts.next() {
                    let _ = write!(r.trailer, ", {}", kind.replace('_', " "));
                }
                if !o.drawn {
                    let _ = r.trailer.write_str(" (dry van stands in)");
                }
                let minutes = (o.map_km / self.avg_kph * 60.0).round().max(1.0);
                let _ = write!(r.time, "{:.0} h {:02.0} min", (minutes / 60.0).floor(), minutes % 60.0);
                let _ = write!(r.per, "$ {:.2} / {unit}", o.pay / dist.max(0.01));
                r
            })
            .collect();
    }

    /// Takes offer `n` (0-based): the job, its trailer's files on a thread, the way to the pick-up on a worker.
    fn take(&mut self, n: usize, c: &mut Ctx<'_>) -> Result<()> {
        let Some(l) = self.loaded.as_ref() else { return Ok(()) };
        let Some(o) = l.offers.get(n) else { return Ok(()) };
        let job = Job::from_loaded(l, freight::Args::from_save(self.city.into(), self.seed, n + 1), &c.common.map, c.vfs, c.jobs, c.graph, c.spec, self.play_script)?;
        (self.from_name, self.to_name, self.cargo_name) = (TextBuf::new(), TextBuf::new(), TextBuf::new());
        let _ = self.from_name.write_str(freight::company_name(&l.defs, &l.sites[o.source]));
        let _ = self.to_name.write_str(freight::company_name(&l.defs, &l.sites[o.dest]));
        let _ = self.cargo_name.write_str(self.rows[n].cargo.as_str());
        // The trailer's model and data: file reads, so on a thread of its own.
        let files = job.trailer_choice().map(|t| (t.chassis.to_string(), t.definition.to_string(), t.body.to_string()));
        let (vfs, jobs, spec, cargo_kg, start) = (c.vfs.clone(), c.jobs.clone(), c.spec.clone(), job.cargo_kg, job.start);
        self.building = Some(std::thread::Builder::new().name("job-trailer".into()).spawn(move || -> Built {
            let choice = files.as_ref().map(|f| TrailerChoice { chassis: &f.0, definition: &f.1, body: &f.2, tire: None });
            trailer_model::setup(&vfs, &jobs, &spec, cargo_kg, start.0, start.1, choice.as_ref()).or_else(|e| match choice {
                Some(_) => {
                    println!("job menu: the job's trailer did not load ({e:#}); the dry van stands in");
                    trailer_model::setup(&vfs, &jobs, &spec, cargo_kg, start.0, start.1, None)
                }
                None => Err(e),
            })
        })?);
        // The way ends where a truck bound for the yard leaves the road (the offer's own start is the lane out of it).
        let to = wts_freight::offers::arrive(c.graph, &l.sites[o.source]).map_or(o.from, |(hit, _)| hit);
        let (graph, scratch, at) = (c.graph.clone(), self.scratch.clone(), c.truck.position);
        self.pending = Some(c.jobs.spawn(move || {
            let mut scratch = scratch.lock().unwrap_or_else(|e| e.into_inner());
            wts_freight::route::search_from(&graph, at, to, &mut scratch)
        }));
        println!("job menu: took offer {} of {}: {} from {} to {}", n + 1, self.rows.len(), self.cargo_name.as_str(), self.from_name.as_str(), self.to_name.as_str());
        *c.job = None; // the delivered one
        (self.staged, self.built, self.placed, self.line, self.panel, self.open, self.phase, self.pickup) = (Some(job), None, false, None, false, false, Phase::ToTrailer, Some(to));
        Ok(())
    }

    /// The loaded trailer goes into the moving object and, uncoupled, into the simulation.
    fn place(&mut self, c: &mut Ctx<'_>) -> Result<()> {
        let (Some(job), Some(truck_only)) = (self.staged.as_ref(), c.truck_only) else { return Ok(()) };
        let (stand, kingpin_y) = job.stand;
        let near = (c.truck.position[0] - stand[0]).hypot(c.truck.position[2] - stand[2]);
        if self.built.is_none() || near > PLACE_M || c.settle.is_some() {
            return Ok(());
        }
        let heading = job.start.1;
        let view = c.sim.state.lock().ok().and_then(|b| b.view.clone());
        let ground = match view.as_ref().and_then(|v| standing_height(v, stand, heading)) {
            Some(y) => y,
            None if near < 60.0 => stand[1],
            None => return Ok(()),
        };
        let Some((mut draw, mut hitch)) = self.built.take() else { return Ok(()) };
        let at = [stand[0], ground + f64::from(c.spec.fifth_wheel[1] - kingpin_y), stand[2]];
        let mut chunk = truck_only.duplicate();
        let first = chunk.append(draw.chunk.take().context("trailer chunk")?);
        draw.moved_to(first as usize);
        c.renderer.remove_dynamic();
        c.renderer.add_dynamic(chunk)?;
        hitch.set_saved(false, at, yaw_quat(heading));
        if let Ok(mut b) = c.sim.state.lock() {
            b.new_hitch = Some(hitch);
        }
        c.sim.wake.notify_one();
        *c.trailer = Some(draw);
        self.placed = true;
        println!("job menu: the trailer stands at {:.1}, {:.2}, {:.1} (ground {ground:.2} m), {near:.0} m from the truck", at[0], at[1], at[2]);
        Ok(())
    }

    fn keys(&mut self, c: &mut Ctx<'_>) -> Result<()> {
        let queue = match KEYS.lock() {
            Ok(mut k) => std::mem::replace(&mut k.queue, [None; 16]),
            Err(_) => return Ok(()),
        };
        for code in queue.into_iter().flatten() {
            match code {
                KeyCode::KeyJ if self.open => self.open = false,
                KeyCode::KeyJ if matches!(self.phase, Phase::Free | Phase::Delivered) => {
                    self.load(c);
                    (self.open, self.panel) = (true, false);
                }
                KeyCode::KeyJ => crate::hud::notice("Deliver the job you have first"),
                KeyCode::Escape | KeyCode::Enter | KeyCode::NumpadEnter if !self.open => self.panel = false,
                KeyCode::Escape => self.open = false,
                KeyCode::ArrowDown => self.selected = (self.selected + 1).min(self.rows.len().saturating_sub(1)),
                KeyCode::ArrowUp => self.selected = self.selected.saturating_sub(1),
                KeyCode::PageDown => self.selected = (self.selected + VISIBLE).min(self.rows.len().saturating_sub(1)),
                KeyCode::PageUp => self.selected = self.selected.saturating_sub(VISIBLE),
                KeyCode::Enter | KeyCode::NumpadEnter if !self.rows.is_empty() => {
                    if c.coupled {
                        crate::hud::notice("Uncouple the trailer first (T)");
                    } else {
                        self.take(self.selected, c)?;
                    }
                }
                _ => {}
            }
        }
        self.top = self.top.min(self.selected).max((self.selected + 1).saturating_sub(VISIBLE));
        Ok(())
    }

    /// Once a frame, after the truck's and the trailer's states are known.
    pub fn frame(&mut self, c: &mut Ctx<'_>) -> Result<Act> {
        // ---- what the threads finished
        if self.loading.as_ref().is_some_and(JoinHandle::is_finished) {
            match self.loading.take().and_then(|h| h.join().ok()) {
                Some(Ok(l)) => {
                    self.loaded = Some(l);
                    self.rows();
                }
                other => {
                    self.load_failed = true;
                    println!("job menu: the offers did not load{}", other.and_then(Result::err).map_or(String::new(), |e| format!(": {e:#}")));
                }
            }
        }
        if self.building.as_ref().is_some_and(JoinHandle::is_finished) {
            match self.building.take().and_then(|h| h.join().ok()) {
                Some(Ok(b)) => self.built = Some(b),
                other => {
                    println!("job menu: no trailer for this job{}", other.and_then(Result::err).map_or(String::new(), |e| format!(": {e:#}")));
                    crate::hud::notice("This job's trailer did not load");
                    (self.staged, self.phase) = (None, Phase::Free);
                    shown::set(None, [0.0; 2]);
                }
            }
        }
        self.keys(c)?;
        let before = self.phase;
        match self.phase {
            Phase::Free => {}
            Phase::ToTrailer => self.to_trailer(c)?,
            Phase::Hauling => {
                if let Some((Stage::Delivered, driven_m, pay)) = c.job.as_ref().map(Job::progress) {
                    self.result = [TextBuf::new(), TextBuf::new()];
                    let (d, unit) = if self.metric { (driven_m / 1000.0, "km") } else { (driven_m / 1609.344, "mi") };
                    let _ = write!(self.result[0], "{d:.1} {unit}");
                    let _ = self.result[1].write_str("$ ");
                    grouped(&mut self.result[1], pay);
                    crate::hud::clear_notices(); // the panel says it: no "Parked: uncouple" left on screen
                    (self.phase, self.panel) = (Phase::Delivered, true);
                }
            }
            Phase::Delivered => {}
        }
        if self.phase != before {
            println!("job menu: {before:?} -> {:?} at {:.1} s", self.phase, c.time_s);
        }
        self.prompt(c);
        if let Ok(mut k) = KEYS.lock() {
            k.modal = self.open || self.panel;
        }
        Ok(self.script(c))
    }

    fn to_trailer(&mut self, c: &mut Ctx<'_>) -> Result<()> {
        // The way to the pick-up place, on the advisor and the maps.
        if self.pending.as_ref().is_some_and(Handle::is_done) {
            match self.pending.take().and_then(Handle::join) {
                Some(route) => {
                    println!("job menu: the way to the trailer is {:.2} km over {} lanes", route.length / 1000.0, route.path.len());
                    let stand = self.staged.as_ref().map_or([0.0; 3], |j| j.stand.0);
                    let line = Arc::new(route.line.with_end([stand[0] as f32, stand[2] as f32]));
                    shown::set(Some(line.clone()), [stand[0], stand[2]]);
                    (self.line, self.tracker, self.off_s) = (Some(line), Tracker::default(), 0.0);
                }
                None => println!("job menu: no way over the road graph to the trailer"),
            }
        }
        let mut again = false;
        if let Some(line) = self.line.as_deref() {
            self.tracker.update(line, c.truck.position[0], c.truck.position[2]);
            let left_km = self.tracker.remaining(line) * self.scale / 1000.0;
            let (distance, unit) = if self.metric { (left_km, "km") } else { (left_km / 1.609_344, "mi") };
            shown::progress(self.tracker.segment, left_km / self.avg_kph, distance, unit, self.from_name.as_str());
            self.off_s = if self.tracker.off > 60.0 { self.off_s + c.dt } else { 0.0 };
            again = self.off_s > 3.0 && self.pending.is_none() && c.settle.is_none();
        }
        if again {
            self.off_s = 0.0;
            if let Some(to) = self.pickup {
                let (graph, scratch, at) = (c.graph.clone(), self.scratch.clone(), c.truck.position);
                self.pending = Some(c.jobs.spawn(move || {
                    let mut scratch = scratch.lock().unwrap_or_else(|e| e.into_inner());
                    wts_freight::route::search_from(&graph, at, to, &mut scratch)
                }));
            }
        }
        if !self.placed {
            self.place(c)?;
        }
        if self.placed && c.coupled {
            // Coupled: the job runs from here (its own route replaces the line to the pick-up).
            *c.job = self.staged.take();
            (self.line, self.phase) = (None, Phase::Hauling);
        }
        Ok(())
    }

    /// The next step, as one line.
    fn prompt(&mut self, c: &Ctx<'_>) {
        self.prompt.clear();
        let p = &mut self.prompt;
        match self.phase {
            Phase::Free => drop(p.write_str("J: job list")),
            Phase::ToTrailer => {
                let Some(job) = self.staged.as_ref() else { return };
                let d = (c.truck.position[0] - job.start.0[0]).hypot(c.truck.position[2] - job.start.0[2]);
                if self.building.is_some() {
                    let _ = write!(p, "Loading the trailer at {} ...", self.from_name.as_str());
                } else if d < 0.6 {
                    let _ = p.write_str("Couple the trailer: H");
                } else if d < 40.0 {
                    let _ = write!(p, "Back under the trailer, then couple it (T)   {:.0} ft", d * 3.280_84);
                } else {
                    let left = self.line.as_deref().map_or(d, |l| self.tracker.remaining(l)) * self.scale / 1000.0;
                    let (v, unit) = if self.metric { (left, "km") } else { (left / 1.609_344, "mi") };
                    let _ = write!(p, "Drive to your trailer at {}   {v:.1} {unit}", self.from_name.as_str());
                }
            }
            Phase::Hauling => match c.job.as_ref().map(|j| j.progress().0) {
                Some(Stage::Driving) => drop(write!(p, "Drive to {}", self.to_name.as_str())),
                Some(Stage::Arrived) => drop(write!(p, "{}: back the trailer into the unloading place", self.to_name.as_str())),
                Some(Stage::Parked) => drop(p.write_str("Parked. Uncouple the trailer: H")),
                _ => {}
            },
            Phase::Delivered => drop(p.write_str("J: job list")),
        }
    }

    /// Draws the prompt, the delivered panel and the list into the dashboard's overlay (after `Hud::frame`).
    pub fn draw(&self, o: &mut Overlay, window: (u32, u32)) {
        let (w, h) = (window.0 as f32, window.1 as f32);
        if w < 1.0 || h < 1.0 {
            return;
        }
        let u = h / 900.0;
        let px = |v: f32| (v * u).round();
        let (small, medium, big) = (o.line_height(SMALL), o.line_height(MEDIUM), o.line_height(BIG));
        // ---- the prompt, bottom centre
        if !self.open && !self.prompt.as_str().is_empty() {
            let tw = o.text_width(MEDIUM, self.prompt.as_str());
            let (bw, bh) = (tw + px(40.0), medium + px(16.0));
            let (bx, by) = (((w - bw) * 0.5).round(), h - px(72.0) - bh);
            o.rect(bx, by, bw, bh, PANEL);
            o.rect(bx, by, px(5.0), bh, AMBER);
            o.text(MEDIUM, bx + px(22.0), by + px(8.0), TEXT, self.prompt.as_str());
        }
        // ---- the delivered panel, centre
        if self.panel && !self.open {
            let (pw, ph) = (px(560.0), px(40.0) + big + px(14.0) + 3.0 * (medium + px(10.0)) + px(18.0) + small + px(22.0));
            let (x, y) = (((w - pw) * 0.5).round(), ((h - ph) * 0.4).round());
            o.rect(x, y, pw, ph, PANEL);
            o.rect(x, y, pw, px(5.0), AMBER);
            let tw = o.text_width(BIG, "Delivered");
            o.text(BIG, x + ((pw - tw) * 0.5).round(), y + px(24.0), AMBER, "Delivered");
            let (left, right) = (x + px(36.0), x + pw - px(36.0));
            let mut ly = y + px(40.0) + big + px(14.0);
            let lines: [(&str, &str); 3] = [(self.cargo_name.as_str(), self.to_name.as_str()), ("Distance driven", self.result[0].as_str()), ("Pay", self.result[1].as_str())];
            for (i, (label, value)) in lines.into_iter().enumerate() {
                o.text(MEDIUM, left, ly, if i == 0 { TEXT } else { DIM }, label);
                o.text_right(MEDIUM, right, ly, TEXT, value);
                ly += medium + px(10.0);
            }
            let foot = "J: job list     Enter: close";
            let fw = o.text_width(SMALL, foot);
            o.text(SMALL, x + ((pw - fw) * 0.5).round(), ly + px(12.0), DIM, foot);
        }
        if !self.open {
            return;
        }
        // ---- the list
        o.rect(0.0, 0.0, w, h, [0, 0, 0, 120]);
        let row_h = small + px(14.0);
        let (list_w, detail_w, m) = (px(900.0), px(340.0), px(20.0));
        let pw = list_w + detail_w + 3.0 * m;
        let head_h = px(18.0) + medium + px(14.0);
        let ph = head_h + row_h + VISIBLE as f32 * row_h + px(14.0) + small + px(16.0);
        let (x, y) = (((w - pw) * 0.5).round(), ((h - ph) * 0.45).round());
        o.rect(x, y, pw, ph, PANEL);
        o.rect(x, y, pw, px(5.0), AMBER);
        let tx = o.text(MEDIUM, x + m, y + px(18.0), TEXT, "Freight market");
        o.text(SMALL, tx + px(16.0), y + px(18.0) + medium - small - px(2.0), DIM, "Barstow");
        let lx = x + m;
        // Column edges inside the list: cargo, from, to left-aligned; distance and pay right-aligned.
        let cols = [lx + px(12.0), lx + px(250.0), lx + px(470.0), lx + px(790.0), lx + list_w - px(12.0)];
        let hy = y + head_h;
        for (i, name) in ["Cargo", "From", "To"].into_iter().enumerate() {
            o.text(SMALL, cols[i], hy + px(7.0), DIM, name);
        }
        o.text_right(SMALL, cols[3], hy + px(7.0), DIM, "Distance");
        o.text_right(SMALL, cols[4], hy + px(7.0), DIM, "Pay");
        o.rect(lx, hy + row_h - px(2.0), list_w, px(1.0).max(1.0), [70, 76, 88, 255]);
        let ry0 = hy + row_h;
        if self.rows.is_empty() {
            let note = if self.load_failed { "The offers did not load (see the console)" } else if self.loaded.is_some() { "No offers in this city" } else { "Reading the offers ..." };
            o.text(MEDIUM, cols[0], ry0 + px(16.0), DIM, note);
        }
        for (i, r) in self.rows.iter().enumerate().skip(self.top).take(VISIBLE) {
            let ry = ry0 + (i - self.top) as f32 * row_h;
            let on = i == self.selected;
            if on {
                o.rect(lx, ry, list_w, row_h - px(2.0), AMBER);
            } else if i % 2 == 0 {
                o.rect(lx, ry, list_w, row_h - px(2.0), ROW);
            }
            let (ink, soft) = if on { (DARK, DARK) } else { (TEXT, DIM) };
            let ty = ry + px(6.0);
            o.text(SMALL, cols[0], ty, ink, r.cargo.as_str());
            o.text(SMALL, cols[1], ty, soft, r.from.as_str());
            o.text(SMALL, cols[2], ty, soft, r.to.as_str());
            o.text_right(SMALL, cols[3], ty, ink, r.distance.as_str());
            o.text_right(SMALL, cols[4], ty, ink, r.pay.as_str());
        }
        // The scroll mark, right of the rows.
        if self.rows.len() > VISIBLE {
            let track = VISIBLE as f32 * row_h;
            let (len, at) = (track * VISIBLE as f32 / self.rows.len() as f32, track * self.top as f32 / self.rows.len() as f32);
            o.rect(lx + list_w + px(4.0), ry0 + at, px(4.0), len, [110, 116, 128, 255]);
        }
        // ---- the selected offer, right
        let dx = lx + list_w + m;
        o.rect(dx, hy, detail_w, row_h * (VISIBLE as f32 + 1.0), ROW);
        if let Some(r) = self.rows.get(self.selected) {
            let mut dy = hy + px(12.0);
            o.text(MEDIUM, dx + px(16.0), dy, TEXT, r.cargo.as_str());
            dy += medium + px(12.0);
            let lines: [(&str, &str); 8] = [("Weight", r.mass.as_str()), ("Trailer", r.trailer.as_str()), ("From", r.from.as_str()), ("To", r.to.as_str()), ("Distance", r.distance.as_str()), ("Estimated time", r.time.as_str()), ("Rate", r.per.as_str()), ("Pay", r.pay.as_str())];
            for (label, value) in lines {
                o.text(SMALL, dx + px(16.0), dy, DIM, label);
                dy += small + px(2.0);
                o.text(SMALL, dx + px(16.0), dy, if label == "Pay" { AMBER } else { TEXT }, value);
                dy += small + px(10.0);
            }
        }
        let foot = "Up / Down: choose     Enter: take the job     Esc or J: close";
        o.text(SMALL, x + m, y + ph - small - px(12.0), DIM, foot);
        if !self.rows.is_empty() {
            let mut count: TextBuf<24> = TextBuf::new();
            let _ = write!(count, "{} of {}", self.selected + 1, self.rows.len());
            o.text_right(SMALL, x + pw - m, y + ph - small - px(12.0), DIM, count.as_str());
        }
    }

    // ---- the scripted run ------------------------------------------------------------

    /// The scripted run's controls while the menu has the truck: standing, or backing under the trailer.
    pub fn drive(&mut self, s: &TruckState) -> Option<Controls> {
        let sc = self.script.as_mut()?;
        let stand = Controls { brake: 1.0, ..Controls::default() };
        if sc.step != 5 {
            return (self.phase != Phase::Hauling).then_some(stand);
        }
        let Some(job) = self.staged.as_ref() else { return Some(stand) };
        let (at, f) = job.start;
        let d = (s.position[0] - at[0]) * f[0] + (s.position[2] - at[2]) * f[1];
        let mut c = Controls::default();
        // One range step at a time, with time for the box to take it.
        let pulse = |now: f64, next: &mut f64| {
            let due = now >= *next;
            if due {
                *next = now + 0.7;
            }
            due
        };
        let now = sc.since_start();
        // Drive, neutral, reverse are two range steps apart; the gear follows once the brake is off.
        if !sc.stopped {
            if d <= 0.15 {
                (sc.stopped, sc.presses) = (true, 0);
                c.brake = 1.0;
            } else if sc.presses < 2 {
                c.brake = 0.7;
                if s.speed.abs() < 0.4 && pulse(now, &mut sc.next_pulse) {
                    c.gear_down = true;
                    sc.presses += 1;
                }
            } else if now >= sc.next_pulse {
                let limit = if d < 1.5 { 0.4 } else { 1.2 };
                if s.speed.abs() < limit {
                    c.throttle = 0.3;
                } else {
                    c.brake = 0.3;
                }
            }
        } else {
            c.brake = 1.0;
            if s.speed.abs() < 0.05 && pulse(now, &mut sc.next_pulse) {
                if sc.presses < 2 {
                    c.gear_up = true;
                    sc.presses += 1;
                } else {
                    sc.want_hitch = true;
                }
            }
        }
        Some(c)
    }

    fn script(&mut self, c: &mut Ctx<'_>) -> Act {
        let Some(sc) = self.script.as_mut() else { return Act::None };
        if sc.done || sc.failed.is_some() {
            return Act::None;
        }
        sc.clock = c.time_s;
        let t = c.time_s - sc.since;
        let now = c.time_s;
        let next = move |sc: &mut Script| {
            sc.step += 1;
            sc.since = now;
        };
        let fail = |sc: &mut Script, why: &'static str| {
            println!("job menu: the scripted run gives up in step {}: {why}", sc.step);
            sc.failed = Some(why);
            Act::End
        };
        match sc.step {
            // J, then Down to the offer.
            0 if t >= 1.0 => {
                key(KeyCode::KeyJ);
                next(sc);
            }
            1 if self.open && !self.rows.is_empty() => {
                if sc.pick == 0 || sc.pick > self.rows.len() {
                    return fail(sc, "there is no offer of that number");
                }
                if sc.presses + 1 < sc.pick {
                    if key(KeyCode::ArrowDown) {
                        sc.presses += 1;
                    }
                } else if self.selected + 1 == sc.pick && t >= 1.0 {
                    next(sc);
                    return Act::Shot("menu-list.png");
                }
            }
            1 if t > 90.0 || self.load_failed => return fail(sc, "the list did not come up"),
            2 if t >= 0.5 => {
                key(KeyCode::Enter);
                next(sc);
            }
            // The prompt and the line to the trailer, then to the pick-up place.
            3 if self.phase == Phase::ToTrailer && (self.built.is_some() || self.placed) && (self.line.is_some() || t > 5.0) && t >= 1.0 => {
                let Some(job) = self.staged.as_ref() else { return fail(sc, "no job was taken") };
                let (at, f) = job.start;
                *c.settle = Some(([at[0] + f[0] * SCRIPT_AHEAD_M, at[1], at[2] + f[1] * SCRIPT_AHEAD_M], f, false, Instant::now()));
                println!("job menu: the scripted run does not drive to the pick-up yard: the truck is put {SCRIPT_AHEAD_M} m in front of the trailer's place");
                next(sc);
                return Act::Shot("menu-to-trailer.png");
            }
            3 if t > 60.0 => return fail(sc, "the job's trailer did not load"),
            4 if self.placed && c.settle.is_none() && t >= 2.0 => {
                (sc.presses, sc.stopped, sc.next_pulse, sc.want_hitch) = (0, false, 0.0, false);
                sc.start = c.time_s;
                next(sc);
                return Act::Shot("menu-back-under.png");
            }
            4 if t > 60.0 => return fail(sc, "the trailer was not put in its place"),
            // Backing (drive()), then T.
            5 if c.coupled => next(sc),
            5 if sc.want_hitch => {
                sc.want_hitch = false;
                *c.hitch = true; // what the T key sets
            }
            5 if t > 60.0 => return fail(sc, "the trailer was not coupled"),
            6 if t >= 4.0 => {
                next(sc);
                return Act::Shot("menu-drive.png");
            }
            7 if self.phase == Phase::Delivered && t >= 0.0 => next(sc),
            8 if t >= 1.5 => {
                next(sc);
                return Act::Shot("menu-delivered.png");
            }
            9 if t >= 1.5 => {
                key(KeyCode::KeyJ);
                next(sc);
            }
            10 if t >= 1.0 => {
                if !self.open || self.rows.is_empty() {
                    return fail(sc, "the list did not open again after the delivery");
                }
                next(sc);
                return Act::Shot("menu-list-again.png");
            }
            11 if t >= 0.5 => {
                println!("job menu: scripted flow complete: list, job {}, trailer coupled, delivered, list open again with {} offers", sc.pick, self.rows.len());
                sc.done = true;
                return Act::End;
            }
            _ => {}
        }
        // A job that ended without a delivery ends the run.
        if sc.step == 7 && c.job.as_ref().is_some_and(|j| j.over(c.time_s)) && self.phase != Phase::Delivered {
            return fail(sc, "the job ended without a delivery");
        }
        Act::None
    }

    /// The summary's line; a scripted run that did not get through fails.
    pub fn report(&self, failures: &mut Vec<String>) {
        let Some(sc) = self.script.as_ref() else { return };
        println!("job menu: scripted run {} (step {} of 11, phase {:?})", if sc.done { "complete" } else { "not complete" }, sc.step, self.phase);
        if !sc.done {
            failures.push(format!("the scripted job menu run stopped in step {}: {}", sc.step, sc.failed.unwrap_or("the run's time was up")));
        }
    }
}

impl Script {
    /// Seconds since the backing began.
    fn since_start(&self) -> f64 {
        self.clock - self.start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_get_separators() {
        let mut b: TextBuf<24> = TextBuf::new();
        grouped(&mut b, 1234567.4);
        assert_eq!(b.as_str(), "1,234,567");
        b.clear();
        grouped(&mut b, 950.0);
        assert_eq!(b.as_str(), "950");
        b.clear();
        grouped(&mut b, 0.0);
        assert_eq!(b.as_str(), "0");
    }

    #[test]
    fn tokens_read_as_names() {
        let mut b: TextBuf<32> = TextBuf::new();
        pretty(&mut b, "conc_barr");
        assert_eq!(b.as_str(), "Conc Barr");
    }

    #[test]
    fn keys_are_the_menus_only_when_it_is_on() {
        assert!(!key(KeyCode::KeyJ));
        KEYS.lock().unwrap().on = true;
        assert!(key(KeyCode::KeyJ));
        assert!(!key(KeyCode::Enter));
        KEYS.lock().unwrap().modal = true;
        assert!(key(KeyCode::Enter));
        assert!(!key(KeyCode::KeyW));
        *KEYS.lock().unwrap() = Keys { on: false, modal: false, queue: [None; 16] };
    }
}

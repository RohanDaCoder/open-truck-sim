//! `ots play`: the streamed world of `ots fly` in a window, with a truck to drive.
//!
//! ```text
//! ots play [--spot barstow | --at x,y,z] [--view 0..4] [--truck NAME] [--size WxH] [--vsync]
//!          [--script] [--seconds N] [--shots DIR] [--hidden] [--deadline S]
//!          [--cook DIR] [--sector-cache DIR]
//! ```
//!
//! How it is put together:
//! - The world streams exactly as in `ots fly` (this module is a child of
//!   `fly` and uses its streaming, asset and chunk code unchanged).
//! - The truck is `wts-drive`, stepped at its fixed 60 Hz on a thread of its
//!   own ("play sim"). The frame thread hands over how many steps are due,
//!   the controls and the collision around the truck, and reads the two
//!   latest states back; it draws the truck between them, so the picture is
//!   smooth at any frame rate and a slow step never holds a frame.
//! - Collision comes from the sector packages the streamer already holds
//!   (`wts-drive`'s `CollisionWorld`, built on jobs). While a sector under
//!   the truck is not in yet, no step is issued: the truck waits.
//! - The spawn pose and the reset pose are the nearest lane of `wts-nav`.
//! - The truck is the game's own model, assembled from its definition files
//!   at start-up (`truck_model.rs`, `docs/truck-model.md`) and drawn as one
//!   moving object: body, spinning and steering wheels, an interior from the
//!   driver's seat. `--boxes` (or a truck that fails to load) draws plain
//!   boxes and cylinders sized from the truck's data instead.
//! - The frame goes to the window through `wts_render::present::Presenter`.
//!
//! `--script` drives by itself for `--seconds` (default 60): it follows the
//! lane ahead at up to 35 mph, brakes to a stop for the last 10 s, saves a
//! chase and an interior picture, and prints the checks (upright, on the
//! road, needed sectors not drawn, frame times). Exit code 0 when they pass.

use std::path::PathBuf;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use glam::{DVec3, Mat3, Quat, Vec3};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};
use wts_cook::blob::path_hash;
use wts_cook::mesh::{MeshInput, cook_mesh};
use wts_cook::{CookedMesh, Store};
use wts_drive::{CollisionView, CollisionWorld, MAX_STEPS_PER_FRAME, SteeringMode, TICK_HZ, TrailerState, Truck, TruckChoice, TruckSpec, TruckState, Tuning};
use wts_formats::defs::WorldDefs;
use wts_formats::vfs::Vfs;
use wts_input::{Bindings, Controls, InputMapper};
use wts_jobs::Jobs;
use wts_jobs::io::Io;
use wts_nav::Graph;
use wts_nav::query::LanePoint;
use wts_render::present::Presenter;
use wts_render::{ArenaReserve, Options, RenderConfig, Renderer, SharedChunk, SharedMaterial, SharedMesh, ViewDistance};
use wts_stream::{SectorIndex, StreamConfig, Streamer, WorldPos};
use wts_world::{SectorBuilder, WorldLoader};

use super::{Assets, FOV, Flight, HEIGHT, Handoff, LOAD_RADIUS, RESERVE_BASE, RESERVE_SCALE, Trash, UNLOAD_RADIUS, WIDTH, camera, flag, mib, os, save_shot};
use crate::{Common, floats, take};

#[path = "truck_model.rs"]
mod truck_model;
#[path = "trailer_model.rs"]
mod trailer_model; // trailer hook (trailer_model.rs, docs/trailer.md)

/// The Barstow compare spot (memory note `m0-compare-spot`): on the road at the T-junction.
const SPOT_BARSTOW: [f64; 3] = [-95851.8, 23.3, 12555.4];
const MPH: f64 = 2.236_936;
const STEP_US: i64 = 1_000_000 / TICK_HZ as i64;
/// A frame longer than this is counted as this long (the rule of `wts_drive::FrameClock`).
const MAX_FRAME_US: i64 = 100_000;

/// Bindings of `ots play`. The format is `wts-input`'s; the differences from
/// its defaults: Space is the brake and P the parking brake.
const BINDINGS: &str = "\
throttle = key:KeyW
throttle = key:ArrowUp
brake = key:KeyS
brake = key:ArrowDown
brake = key:Space
steer_left = key:KeyA
steer_left = key:ArrowLeft
steer_right = key:KeyD
steer_right = key:ArrowRight
gear_up = key:KeyE
gear_down = key:KeyQ
camera_next = key:KeyC
parking_brake = key:KeyP

throttle = pad:RightTrigger2
brake = pad:LeftTrigger2
steer = pad:LeftStickX
gear_up = pad:RightTrigger
gear_down = pad:LeftTrigger
camera_next = pad:North
parking_brake = pad:South

deadzone.steer = 0.08
deadzone.pedal = 0.05
keyboard.steer_rate = 1.2
keyboard.steer_return = 2.5
keyboard.pedal_rate = 3.0
";

const HELP: &str = "\
ots play [--game DIR] [--spot barstow | --at x,y,z] [--view 0..4] [--truck NAME] [--size WxH] [--vsync]
         [--script] [--seconds N] [--shots DIR] [--hidden] [--deadline S] [--cook DIR] [--sector-cache DIR] [--boxes] [--orbit DEG]

Opens a window on the streamed world with a truck on the nearest lane of the spot.

Keyboard                         Gamepad
  W / Up        throttle           right trigger   throttle
  S / Down      brake              left trigger    brake
  Space         brake              left stick      steer
  A D / arrows  steer              right bumper    range up   (R > N > D)
  E             range up           left bumper     range down (D > N > R)
  Q             range down         Y / triangle    camera: chase / interior
  C             camera             A / cross       parking brake
  P             parking brake
  R             reset: back on the nearest lane
  T             couple / uncouple the trailer (--trailer; stopped, fifth wheel over the kingpin)
  F12           save a picture to the shots folder
  L             lights: parking lights and low beam
  Esc           quit

The truck starts in Drive with an automatic gearbox. The window title shows speed (mph), gear and rpm.
--script   drives by itself for --seconds (default 60), saves two pictures and prints the checks.
--hidden   keeps the window off the screen (the frames are still presented to it).
--boxes    draws the stand-in boxes instead of the game's truck model.
--orbit    turns the chase camera around the truck by DEG (180 looks at its front).
--trailer  starts with the game's 53 ft dry van coupled; --cargo-kg N loads it (default 0, empty).
";

// ---- the truck's shape ----------------------------------------------------

/// A cube of edge 1 around the origin, one normal per face.
fn box_mesh() -> CookedMesh {
    let (mut pos, mut nrm, mut idx, mut uvs) = (Vec::with_capacity(24), Vec::with_capacity(24), Vec::with_capacity(36), Vec::<[f32; 2]>::with_capacity(24));
    // Each face: normal n and two edges u, v with u x v = n.
    let faces: [[[f32; 3]; 3]; 6] = [
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
        [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
        [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
    ];
    for [n, u, v] in faces {
        let (n, u, v) = (Vec3::from(n), Vec3::from(u), Vec3::from(v));
        let base = pos.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            pos.push(((n + u * a + v * b) * 0.5).to_array());
            nrm.push(n.to_array());
            // Each face shows a whole texture (only `--truck-texture` puts one on).
            uvs.push([(a + 1.0) * 0.5, (1.0 - b) * 0.5]);
        }
        idx.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    cook_mesh(&[MeshInput { material: 0, part: 0, positions: &pos, normals: &nrm, uvs: &uvs, indices: &idx }])
}

/// A cylinder along X: radius 1, from x = -0.5 to 0.5.
fn cylinder_mesh(segments: u32) -> CookedMesh {
    let (mut pos, mut nrm, mut idx): (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<u32>) = (Vec::new(), Vec::new(), Vec::new());
    let ring = |i: u32| {
        let a = i as f32 / segments as f32 * std::f32::consts::TAU;
        (a.cos(), a.sin())
    };
    for i in 0..segments {
        let ((c0, s0), (c1, s1)) = (ring(i), ring(i + 1));
        let base = pos.len() as u32;
        for (x, c, s) in [(-0.5, c0, s0), (-0.5, c1, s1), (0.5, c1, s1), (0.5, c0, s0)] {
            pos.push([x, c, s]);
            nrm.push([0.0, c, s]);
        }
        idx.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        for (x, flip) in [(0.5f32, false), (-0.5, true)] {
            let base = pos.len() as u32;
            let n = [x.signum(), 0.0, 0.0];
            pos.extend([[x, 0.0, 0.0], [x, c0, s0], [x, c1, s1]]);
            nrm.extend([n, n, n]);
            idx.extend(if flip { [base, base + 2, base + 1] } else { [base, base + 1, base + 2] });
        }
    }
    let uvs = vec![[0.0f32; 2]; pos.len()];
    cook_mesh(&[MeshInput { material: 0, part: 0, positions: &pos, normals: &nrm, uvs: &uvs, indices: &idx }])
}

const M_PAINT: u32 = 0;
const M_FRAME: u32 = 1;
const M_GLASS: u32 = 2;
const M_TIRE: u32 = 3;
const M_HUB: u32 = 4;

/// One wheel for the per-frame update: its instances (number, basis at rest),
/// its centre at the design load and its suspension compression there.
struct WheelDraw {
    parts: Vec<(usize, Mat3)>,
    center: Vec3,
    steered: bool,
    rest: f32,
}

/// The truck as the frame loop moves it: the game's model
/// (`truck_model::load`) or the stand-in boxes ([`truck_shape`]).
struct TruckDraw {
    chunk: Option<SharedChunk>,
    wheels: Vec<WheelDraw>,
    /// Instances drawn only in the chase view, and only from the driver's seat: number, position, basis.
    outside: Vec<(usize, Vec3, Mat3)>,
    inside: Vec<(usize, Vec3, Mat3)>,
    /// The steering wheel in the cab (drawn from the driver's seat): it turns about its own Z.
    steering_wheel: Option<(usize, Vec3, Mat3)>,
    /// The driver's eye in the chassis frame, the interior camera's vertical angle and its pitch down, degrees.
    eye: Vec3,
    fov: f32,
    pitch_down: f32,
}

fn diag(size: Vec3) -> [[f32; 3]; 3] {
    [[size.x, 0.0, 0.0], [0.0, size.y, 0.0], [0.0, 0.0, size.z]]
}

/// The stand-in when the game's model cannot be put together: boxes and
/// cylinders in the chassis frame (+X right, +Y up, -Z forward, origin on
/// the ground), sized from the truck's data.
fn truck_shape(spec: &TruckSpec, rest: &[f32]) -> TruckDraw {
    let material = |name: &str, tint: [f32; 3]| SharedMaterial { key: path_hash(&format!("/play/truck/{name}")), flags: 0, tint, texture: None, hidden: false, shading: Default::default() };
    let materials = vec![material("paint", [0.55, 0.06, 0.05]), material("frame", [0.12, 0.12, 0.13]), material("glass", [0.05, 0.07, 0.09]), material("tire", [0.03, 0.03, 0.03]), material("hub", [0.6, 0.6, 0.62])];
    let meshes = vec![SharedMesh { key: path_hash("/play/truck/box"), data: Arc::new(box_mesh()) }, SharedMesh { key: path_hash("/play/truck/cylinder"), data: Arc::new(cylinder_mesh(24)) }];
    let mut chunk = SharedChunk::new(meshes, materials, 32, 32);

    let front = spec.axles.iter().map(|a| a.z).fold(f32::MAX, f32::min);
    let rear = spec.axles.iter().map(|a| a.z).fold(f32::MIN, f32::max);
    let top = spec.axles.iter().map(|a| a.y + a.radius).fold(0.0, f32::max);
    // The chassis model's box, when it looks like one; else from the axles.
    let (mut z0, mut z1) = (spec.body_min[2], spec.body_max[2]);
    if !(z0 < front && z1 > rear && z1 - z0 < 15.0) {
        (z0, z1) = (front - 1.3, rear + 1.2);
    }
    let cab0 = front + 1.5;
    let cab1 = (front + 3.7).min(rear - 1.0).max(cab0 + 1.5);
    let part = |chunk: &mut SharedChunk, lo: Vec3, hi: Vec3, mat: u32| {
        let (center, size) = ((lo + hi) * 0.5, hi - lo);
        let i = chunk.instance(center.to_array(), diag(size));
        chunk.draw(0, 0, i, mat);
        (i as usize, center, Mat3::from_diagonal(size))
    };
    // Frame rails, bumper, hood, cab, windshield.
    part(&mut chunk, Vec3::new(-0.45, top - 0.45, z0 + 0.3), Vec3::new(0.45, top - 0.1, z1), M_FRAME);
    part(&mut chunk, Vec3::new(-1.2, 0.45, z0), Vec3::new(1.2, 0.95, z0 + 0.3), M_HUB);
    part(&mut chunk, Vec3::new(-0.95, top - 0.1, z0 + 0.3), Vec3::new(0.95, top + 0.65, cab0), M_PAINT);
    let cab = part(&mut chunk, Vec3::new(-1.2, top - 0.1, cab0), Vec3::new(1.2, top + 1.95, cab1), M_PAINT);
    let glass = part(&mut chunk, Vec3::new(-1.1, top + 1.05, cab0 - 0.04), Vec3::new(1.1, top + 1.8, cab0), M_GLASS);

    let mut wheels = Vec::with_capacity(spec.axles.len() * 2);
    for a in &spec.axles {
        for side in [-1.0f32, 1.0] {
            let center = Vec3::new(side * a.half_track, a.y, a.z);
            let tire_size = Vec3::new(a.width, a.radius, a.radius);
            let hub_size = Vec3::new(a.width + 0.06, a.radius * 1.1, a.radius * 0.28);
            let tire = chunk.instance(center.to_array(), diag(tire_size));
            chunk.draw(1, 0, tire, M_TIRE);
            let hub = chunk.instance(center.to_array(), diag(hub_size));
            chunk.draw(0, 0, hub, M_HUB);
            let rest = rest.get(wheels.len()).copied().unwrap_or(0.0);
            wheels.push(WheelDraw { parts: vec![(tire as usize, Mat3::from_diagonal(tire_size)), (hub as usize, Mat3::from_diagonal(hub_size))], center, steered: a.steered, rest });
        }
    }
    TruckDraw { chunk: Some(chunk), wheels, outside: vec![cab, glass], inside: Vec::new(), steering_wheel: None, eye: Vec3::new(-0.5, top + 1.5, cab0 + 0.9), fov: 62.0, pitch_down: 4.0 }
}

// ---- the simulation thread ------------------------------------------------

struct SimBox {
    // Frame thread to simulation.
    steps: u32,
    controls: Controls,
    view: Option<CollisionView>,
    /// A new start: position and heading (x, z).
    reset: Option<([f64; 3], [f64; 2])>,
    quit: bool,
    // Simulation to frame thread.
    prev: TruckState,
    cur: TruckState,
    /// Steps run since the last start.
    done: u64,
    ticks: u64,
    tick_us_sum: u64,
    tick_us_max: u64,
    // Trailer hook: a couple / uncouple request in; the two latest trailer states and whether it is coupled out.
    hitch: bool,
    tprev: TrailerState,
    tcur: TrailerState,
    coupled: bool,
}

struct Sim {
    state: Mutex<SimBox>,
    wake: Condvar,
}

fn standing(position: [f64; 3], heading: [f64; 2]) -> TruckState {
    let yaw = (-heading[0] as f32).atan2(-heading[1] as f32);
    TruckState { position, orientation: Quat::from_rotation_y(yaw).to_array(), ..TruckState::default() }
}

fn sim_thread(sim: &Sim, spec: TruckSpec, mode: SteeringMode, mut hitch: Option<trailer_model::Hitch>) {
    wts_trace::thread_name("play sim");
    let mut truck: Option<Truck> = None;
    loop {
        let (n, controls, view, toggle) = {
            let mut b = sim.state.lock().unwrap();
            loop {
                if b.quit {
                    return;
                }
                if let Some((position, heading)) = b.reset.take() {
                    b.prev = standing(position, heading);
                    b.cur = b.prev;
                    b.done = 0;
                    b.steps = 0;
                    drop(b);
                    // Built outside the lock: the frame thread never waits for it.
                    let mut t = Truck::new(spec.clone(), Tuning::default(), position, heading);
                    t.set_steering_mode(mode);
                    let trailer = hitch.as_mut().map(|h| h.start(&mut t));
                    truck = Some(t);
                    b = sim.state.lock().unwrap();
                    if let Some(s) = trailer {
                        (b.tprev, b.tcur, b.coupled) = (s, s, true);
                    }
                    continue;
                }
                if b.steps > 0 && truck.is_some() {
                    if let Some(view) = b.view.clone() {
                        let out = (b.steps, b.controls, view, std::mem::take(&mut b.hitch));
                        b.steps = 0;
                        b.controls.gear_up = false;
                        b.controls.gear_down = false;
                        break out;
                    }
                }
                b = sim.wake.wait(b).unwrap();
            }
        };
        let Some(truck) = truck.as_mut() else { continue };
        for i in 0..n {
            let mut c = controls;
            if i > 0 {
                (c.gear_up, c.gear_down) = (false, false);
            }
            let t = Instant::now();
            let state = truck.tick(c, &view);
            let us = t.elapsed().as_micros() as u64;
            let trailer = hitch.as_mut().map(|h| h.tick(truck, &state, toggle && i == 0));
            let mut b = sim.state.lock().unwrap();
            if b.reset.is_some() {
                break;
            }
            b.prev = b.cur;
            b.cur = state;
            if let Some((s, coupled)) = trailer {
                (b.tprev, b.tcur, b.coupled) = (b.tcur, s, coupled);
            }
            b.done += 1;
            b.ticks += 1;
            b.tick_us_sum += us;
            b.tick_us_max = b.tick_us_max.max(us);
        }
    }
}

// ---- collision from the streamed sectors -----------------------------------

struct Ground {
    world: CollisionWorld,
    store: Arc<Store>,
}

impl Ground {
    /// The collision for a step at `pos`, or None while a sector is not in.
    /// Asks for what is missing (from packages the streamer holds) and drops
    /// what is more than a sector away. Never waits.
    fn view(&mut self, f: &Flight, pos: [f64; 3]) -> Option<CollisionView> {
        self.world.poll();
        // Also what the truck gets to within the next 1.2 km in any direction, so no step waits for a build.
        let mut ids = [None; 20];
        let mut n = 0;
        for (dx, dz) in [(0.0, 0.0), (1200.0, 0.0), (-1200.0, 0.0), (0.0, 1200.0), (0.0, -1200.0)] {
            for id in self.world.missing([pos[0] + dx, pos[1], pos[2] + dz]) {
                if n < ids.len() && !ids[..n].contains(&Some(id)) {
                    ids[n] = Some(id);
                    n += 1;
                }
            }
        }
        for id in ids.into_iter().flatten() {
            if let Some(pkg) = f.loader.package(id) {
                let pkg = pkg.clone();
                self.world.submit(&f.jobs, id, Some(self.store.clone()), move || Ok(pkg));
            }
        }
        let here = wts_drive::collision::sector_of(pos[0], pos[2]);
        let mut far = [None; 8];
        for (slot, id) in far.iter_mut().zip(self.world.loaded().filter(|id| (id.x - here.x).abs() > 1 || (id.z - here.z).abs() > 1)) {
            *slot = Some(id);
        }
        for id in far.into_iter().flatten() {
            self.world.remove(id);
        }
        self.world.view(pos)
    }
}

// ---- the window -------------------------------------------------------------

struct App {
    window: Option<Window>,
    mapper: InputMapper,
    size: (u32, u32),
    visible: bool,
    active: bool,
    quit: bool,
    reset: bool,
    shot: bool,
    hitch: bool,
    /// Parking lights and low beam (key L).
    lights: bool,
    resized: bool,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let attributes = Window::default_attributes().with_title("Open Truck Sim").with_inner_size(PhysicalSize::new(self.size.0, self.size.1)).with_visible(self.visible).with_active(self.active);
            match event_loop.create_window(attributes) {
                Ok(w) => self.window = Some(w),
                Err(e) => {
                    eprintln!("ots play: no window: {e}");
                    self.quit = true;
                }
            }
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.quit = true,
            WindowEvent::Resized(_) => self.resized = true,
            WindowEvent::KeyboardInput { event, .. } => {
                self.mapper.key_event(&event);
                if event.state == ElementState::Pressed && !event.repeat {
                    match event.physical_key {
                        PhysicalKey::Code(KeyCode::Escape) => self.quit = true,
                        PhysicalKey::Code(KeyCode::KeyR) => self.reset = true,
                        PhysicalKey::Code(KeyCode::F12) => self.shot = true,
                        PhysicalKey::Code(KeyCode::KeyT) => self.hitch = true,
                        PhysicalKey::Code(KeyCode::KeyL) => self.lights = !self.lights,
                        PhysicalKey::Code(k @ (KeyCode::F1 | KeyCode::F3)) => crate::hud::key(k), // HUD hook (hud.rs)
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(windows)]
fn window_handles(window: &Window) -> Result<(isize, isize)> {
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
    }
    let handle = window.window_handle().map_err(|e| anyhow::anyhow!("window handle: {e}"))?;
    let RawWindowHandle::Win32(h) = handle.as_raw() else { bail!("not a Win32 window") };
    // SAFETY: a null name asks for the handle of this process's own module.
    let hinstance = h.hinstance.map_or_else(|| unsafe { GetModuleHandleW(std::ptr::null()) }, |i| i.get());
    Ok((h.hwnd.get(), hinstance))
}

#[cfg(not(windows))]
fn window_handles(_: &Window) -> Result<(isize, isize)> {
    let _ = RawWindowHandle::Win32;
    bail!("ots play presents through a Win32 surface only, for now")
}

// ---- driving by itself --------------------------------------------------------

/// Follows the lane ahead (pure pursuit on the lane centre line).
struct Autopilot {
    points: [LanePoint; 48],
    wheelbase: f32,
    max_steer: f32,
    /// Distance from the lane centre at the last call, metres.
    off: f32,
    /// The lane being followed (`wts_nav::NONE` before the first call).
    edge: u32,
}

/// Distance along `edge` of the point of its centre line nearest to `p`, and how far `p` is from it.
fn project(graph: &Graph, edge: u32, p: [f64; 3]) -> (f32, f32) {
    let o = graph.origin(graph.edges[edge as usize].sector);
    let q = Vec3::new((p[0] - o[0]) as f32, p[1] as f32, (p[2] - o[1]) as f32);
    let (mut best, mut along) = ((0.0, f32::MAX), 0.0);
    for w in graph.local_points(edge).windows(2) {
        let (a, b) = (Vec3::from(w[0]), Vec3::from(w[1]));
        let (ab, len) = (b - a, (b - a).length());
        let t = if len > 0.0 { ((q - a).dot(ab) / (len * len)).clamp(0.0, 1.0) } else { 0.0 };
        let d = (a + ab * t - q).length();
        if d < best.1 {
            best = (along + len * t, d);
        }
        along += len;
    }
    best
}

impl Autopilot {
    /// Controls for this frame; `stop` brakes to a standstill.
    fn drive(&mut self, graph: &Graph, s: &TruckState, stop: bool) -> Controls {
        const CRUISE: f32 = 35.0 / MPH as f32;
        let rot = Quat::from_array(s.orientation);
        let (fwd, right) = (rot * Vec3::NEG_Z, rot * Vec3::X);
        let speed = s.speed.max(0.0);
        let mut c = Controls::default();
        // The lane being followed: stay on it and its continuation; look for
        // the nearest lane only at the start or when far from it.
        let mut at = (self.edge != wts_nav::NONE).then(|| project(graph, self.edge, s.position));
        if let (Some(here), Some(next)) = (at, (self.edge != wts_nav::NONE).then(|| graph.first_continuation(self.edge)).flatten()) {
            let there = project(graph, next, s.position);
            if there.1 < here.1 || (there.0 > 0.0 && there.1 <= here.1 + 0.05) {
                (self.edge, at) = (next, Some(there));
            }
        }
        if at.is_none_or(|a| a.1 > 10.0) {
            at = graph.nearest_with(s.position, 1.0, wts_nav::eflag::MAIN).map(|h| {
                self.edge = h.edge;
                (h.s, h.distance)
            });
        }
        let mut target_speed = 0.0;
        if let Some((along, off)) = at {
            self.off = off;
            let look = (speed * 1.0).clamp(6.0, 30.0);
            let reach = (15.0 + speed * 3.5).max(look + 1.0);
            let n = graph.ahead(self.edge, along, reach, &mut |g, e| g.first_continuation(e), &mut self.points);
            if n >= 2 {
                let pts = &self.points[..n];
                // Steering: pure pursuit of the point `look` metres ahead on the lane.
                let mut aim = DVec3::from(pts[n - 1].position);
                for w in pts.windows(2) {
                    if w[1].distance >= look {
                        let t = f64::from((look - w[0].distance) / (w[1].distance - w[0].distance).max(1e-3));
                        aim = DVec3::from(w[0].position).lerp(DVec3::from(w[1].position), t.clamp(0.0, 1.0));
                        break;
                    }
                }
                let to = (aim - DVec3::from(s.position)).as_vec3();
                let (x, z) = (to.dot(right), to.dot(fwd));
                let d2 = (x * x + z * z).max(1.0);
                c.steer = ((self.wheelbase * 2.0 * x / d2).atan() / self.max_steer).clamp(-1.0, 1.0);
                // Speed: slow before the lane turns, and to a stop where it ends.
                let heading = |w: &[LanePoint]| {
                    let d = DVec3::from(w[1].position) - DVec3::from(w[0].position);
                    DVec3::new(d.x, 0.0, d.z).try_normalize()
                };
                let mut turn = 0.0f64;
                if let Some(first) = pts.windows(2).find_map(heading) {
                    for d in pts.windows(2).filter_map(heading) {
                        turn = turn.max(first.dot(d).clamp(-1.0, 1.0).acos());
                    }
                }
                target_speed = match turn {
                    t if t > 0.6 => 3.2,
                    t if t > 0.3 => 5.5,
                    t if t > 0.12 => 9.0,
                    _ => CRUISE,
                };
                let left = pts[n - 1].distance;
                if n < self.points.len() && left < reach - 0.5 {
                    target_speed = target_speed.min((2.0 * 1.2 * (left - 8.0).max(0.0)).sqrt());
                }
            }
        }
        if stop || target_speed < 0.2 {
            c.brake = if speed > 0.3 { 0.6 } else { 1.0 };
        } else if speed > target_speed + 1.0 {
            c.brake = ((speed - target_speed) * 0.25).clamp(0.2, 0.8);
        } else {
            c.throttle = ((target_speed - speed) * 0.4).clamp(0.0, 1.0);
        }
        c
    }
}

// ---- the command ----------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum View {
    Chase,
    Interior,
}

fn wrap(a: f64) -> f64 {
    (a + 180.0).rem_euclid(360.0) - 180.0
}

/// The nearest lane to `p`: a point on it, the driving direction there (x, z) and the distance to it.
fn lane_pose(graph: &Graph, p: [f64; 3], need: u16) -> Option<([f64; 3], [f64; 2], f32)> {
    let hit = graph.nearest_with(p, 1.0, need)?;
    let mut pts = [LanePoint::default(); 8];
    let n = graph.ahead(hit.edge, hit.s, 6.0, &mut |g, e| g.first_continuation(e), &mut pts);
    let mut dir = DVec3::new(0.0, 0.0, -1.0);
    if n >= 2 {
        let d = DVec3::from(pts[n - 1].position) - DVec3::from(pts[0].position);
        dir = DVec3::new(d.x, 0.0, d.z).try_normalize().unwrap_or(dir);
    } else {
        // At the very end of a lane: the direction of its last segment.
        let e = &graph.edges[hit.edge as usize];
        if e.point_count >= 2 {
            let (a, b) = (graph.point(hit.edge, e.point_count as usize - 2), graph.point(hit.edge, e.point_count as usize - 1));
            dir = DVec3::new(b[0] - a[0], 0.0, b[2] - a[2]).try_normalize().unwrap_or(dir);
        }
    }
    Some((hit.position, [dir.x, dir.z], hit.distance))
}

pub fn play(c: &Common, mut args: Vec<String>) -> Result<()> {
    if flag(&mut args, "--help") || flag(&mut args, "-h") {
        print!("{HELP}");
        print!("{}", wts_audio::session::Options::HELP); // sound hook 1 of 4 (crates/wts-audio/src/session.rs)
        return Ok(());
    }
    os::raise_frame_thread();
    let script = flag(&mut args, "--script");
    let hidden = flag(&mut args, "--hidden");
    let vsync = flag(&mut args, "--vsync");
    let boxes = flag(&mut args, "--boxes");
    let with_trailer = flag(&mut args, "--trailer");
    let cargo_kg: f32 = take(&mut args, "--cargo-kg").map(|s| s.parse()).transpose().context("--cargo-kg")?.unwrap_or(0.0);
    let orbit: f64 = take(&mut args, "--orbit").map(|s| s.parse()).transpose().context("--orbit")?.unwrap_or(0.0);
    let spot = take(&mut args, "--spot").unwrap_or_else(|| "barstow".into());
    let at = take(&mut args, "--at").map(|a| floats(&a, 3, "--at")).transpose()?.map(|v| [v[0], v[1], v[2]]);
    let view_step: u32 = take(&mut args, "--view").map(|s| s.parse()).transpose().context("--view")?.unwrap_or(2);
    if view_step > 4 {
        bail!("--view takes 0..4");
    }
    let truck_name = take(&mut args, "--truck").unwrap_or_else(|| "kenworth.w900".into());
    let sound_options = wts_audio::session::Options::take(&mut args)?; // sound hook 2 of 4: --mute, --volume X, --sound-wav FILE
    let size = take(&mut args, "--size").map_or(Ok((1600, 900)), |s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).context("--size WxH"))?;
    let seconds: f64 = take(&mut args, "--seconds").and_then(|a| a.parse().ok()).unwrap_or(if script { 60.0 } else { f64::INFINITY });
    let shots = PathBuf::from(take(&mut args, "--shots").unwrap_or_else(|| "out/play".into()));
    let deadline: Option<u64> = take(&mut args, "--deadline").and_then(|a| a.parse().ok()).or(script.then_some(300));
    let cook = PathBuf::from(take(&mut args, "--cook").unwrap_or_else(|| "A:/dev/cache/wts-cook-3002".into()));
    let sector_cache = PathBuf::from(take(&mut args, "--sector-cache").unwrap_or_else(|| "A:/dev/cache/wts-world".into()));
    if !args.is_empty() {
        bail!("unknown arguments: {args:?} (ots play --help)");
    }
    let spot_pos = match (at, spot.as_str()) {
        (Some(p), _) => p,
        (None, "barstow") => SPOT_BARSTOW,
        (None, other) => bail!("unknown spot {other}: barstow, or --at x,y,z"),
    };
    if let Some(deadline) = deadline {
        // The hard deadline: nothing below can keep the process alive past it.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(deadline));
            eprintln!("ots play: hard deadline of {deadline} s reached, stopping");
            std::process::exit(3);
        });
    }

    // ---- the world, as `ots fly` sets it up
    let t_setup = Instant::now();
    let vfs = Arc::new(Vfs::open(&c.game).with_context(|| c.game.display().to_string())?);
    let defs = Arc::new(WorldDefs::load(&vfs));
    let jobs = Jobs::new(c.jobs);
    let io = Io::new(&jobs, 0);
    let store_index = cook.join("index.wtsi");
    let builder = SectorBuilder::new(vfs.clone(), defs, &store_index, &jobs, &c.map, &sector_cache)?;
    let index = SectorIndex::from_ids(builder.sectors());
    let cfg = StreamConfig { load_radius: LOAD_RADIUS[view_step as usize], unload_radius: UNLOAD_RADIUS[view_step as usize], budget_bytes: ([2.0, 2.0, 2.0, 4.0, 5.0][view_step as usize] * 1073741824.0) as u64, ..StreamConfig::default() };
    let streamer = Streamer::new(&index, cfg.clone());
    let mut ground = Ground { world: CollisionWorld::new(), store: Arc::new(wts_cook::open(&store_index)?) };
    ground.world.set_known(builder.sectors());
    let loader = WorldLoader::new(builder, &jobs, Some(io.clone()));
    let assets = Arc::new(Assets {
        store: Store::open(&store_index)?,
        materials: Mutex::new(Default::default()),
        textures: Default::default(),
        models: Default::default(),
        missing_models: AtomicU32::new(0),
        missing_textures: AtomicU32::new(0),
        missing_materials: AtomicU32::new(0),
        // Play draws the CPU-bent meshes: its collision reads the same data.
        gpu_bend: false,
        generated: Default::default(),
    });

    // ---- the truck's data and the lanes
    let wanted = TruckChoice { truck: &truck_name, chassis: Some("6x4_mid"), engine: Some("isx15_550"), transmission: Some("18_speed_retarder") };
    let (spec, chassis) = match TruckSpec::load(&vfs, &wanted) {
        Ok(s) => (s, wanted.chassis),
        Err(_) => (TruckSpec::load(&vfs, &TruckChoice { truck: &truck_name, chassis: None, engine: None, transmission: None }).with_context(|| format!("truck {truck_name}"))?, None),
    };
    let nav_path = wts_nav::cache::path_for(&c.game)?;
    let graph = match wts_nav::cache::load(&nav_path) {
        Ok(g) => g,
        Err(_) => {
            println!("ots play: building the lane graph (once per game version) ...");
            let g = wts_nav::build::build(&vfs, &jobs)?;
            if let Err(e) = wts_nav::cache::save(&g, &nav_path) {
                eprintln!("lane graph not cached: {e:#}");
            }
            g
        }
    };
    let (lane, heading, lane_distance) = lane_pose(&graph, spot_pos, wts_nav::eflag::MAIN).context("no lane of the drivable network near the spot")?;

    // ---- sound hook 3 of 4: the device (the game goes on without one), the truck's sound, the sample loader thread.
    // Every stock truck engine is a six; the cylinder count is not in the game's data.
    let mut sound = {
        let vfs = vfs.clone();
        wts_audio::session::Session::start(wts_audio::session::Options { pause_unfocused: !script, ..sound_options }, &truck_name, 6, move |path| vfs.read(path).ok())
    };
    let peak_torque = spec.engine.torque_nm.max(1.0);

    let view = ViewDistance::from_step(view_step);
    let (d, k) = (RESERVE_BASE, RESERVE_SCALE[view_step as usize]);
    let scale = |n: u32| (f64::from(n) * k).min(f64::from(u32::MAX)) as u32;
    let reserve = ArenaReserve { vertices: scale(d.vertices), indices: scale(d.indices), meshlets: scale(d.meshlets), meshlet_vertices: scale(d.meshlet_vertices), meshlet_triangles: scale(d.meshlet_triangles), draws: scale(d.draws), instances: scale(d.instances), materials: d.materials };
    let config = RenderConfig { view, upload_bytes_per_frame: 4 << 20, reserve: Some(reserve), defer_drops: true, ..RenderConfig::default() };
    let renderer = Renderer::with_config(Options { width: WIDTH, height: HEIGHT, supersample: 1, mesh_shaders: None, lod_pixels: 1.0 }, config)?;

    let trash: Arc<Handoff<Trash>> = Handoff::new(1 << 16);
    {
        let trash = trash.clone();
        std::thread::Builder::new().name("play-free".into()).spawn(move || {
            let mut mine: Vec<Trash> = Vec::with_capacity(1 << 16);
            loop {
                {
                    let mut list = trash.list.lock().unwrap();
                    while list.is_empty() {
                        list = trash.signal.wait(list).unwrap();
                    }
                    std::mem::swap(&mut *list, &mut mine);
                }
                mine.clear();
            }
        })?;
    }
    let mut f = Flight {
        streamer,
        loader,
        renderer,
        jobs,
        assets,
        cfg,
        index,
        tracked: std::collections::HashMap::with_capacity(1024),
        generation: 0,
        prepared: Handoff::new(256),
        trash,
        fresh: Vec::with_capacity(256),
        gone: Vec::with_capacity(256),
        arrived: Vec::with_capacity(256),
        garbage: Vec::with_capacity(1 << 16),
        need: Vec::with_capacity(256),
        worst_update_ms: 0.0,
    };

    // ---- the window
    let mut event_loop = EventLoop::new().context("event loop")?;
    let mut app = App { window: None, mapper: InputMapper::new(Bindings::parse(BINDINGS)?), size, visible: !hidden, active: !script, quit: false, reset: false, shot: false, lights: std::env::var_os("OTS_LIGHTS").is_some(), resized: false, hitch: false };
    for _ in 0..200 {
        if app.window.is_some() || app.quit {
            break;
        }
        let _ = event_loop.pump_app_events(Some(Duration::from_millis(5)), &mut app);
    }
    let (hwnd, hinstance) = window_handles(app.window.as_ref().context("the window did not open")?)?;
    let mut presenter = Presenter::new(&f.renderer, hwnd, hinstance, size.0, size.1, vsync)?;
    let mut hud = crate::hud::Hud::new(&mut f.renderer, size, &spec, &c.game); // HUD hook (hud.rs): the dashboard overlay
    let mut pads = match wts_input::devices::Gamepads::new() {
        Ok(p) => Some(p),
        Err(e) => {
            eprintln!("ots play: {e:#}; keyboard only");
            None
        }
    };
    // Steering wheel hook (see `WheelHook` at the end of this file).
    let mut wheel = WheelHook::start(&mut app.mapper);
    println!(
        "ots play: {} ({} axles, {:.0} kg, wheelbase {:.2} m) at {:.1}, {:.1}, {:.1} (lane {:.1} m from the spot, heading {:.3}, {:.3}); view step {view_step} ({}); {} ({}), window {}x{} {}, frame {WIDTH}x{HEIGHT}; {} gamepads; {} workers",
        spec.truck,
        spec.axles.len(),
        spec.mass_kg,
        spec.wheelbase(),
        lane[0],
        lane[1],
        lane[2],
        lane_distance,
        heading[0],
        heading[1],
        view.name(),
        f.renderer.device_name(),
        if f.renderer.mesh_shaders() { "mesh shaders" } else { "indexed draws" },
        size.0,
        size.1,
        presenter.mode_name(),
        pads.as_ref().map_or(0, wts_input::devices::Gamepads::connected),
        f.jobs.worker_count(),
    );

    // ---- the truck's shape, then everything around the start drawn and solid
    // Suspension compression at the design load, where the wheel locators are.
    let rest: Vec<f32> = {
        let t = Truck::new(spec.clone(), Tuning::default(), lane, heading);
        (0..spec.axles.len() * 2).map(|i| t.suspension_limits(i).0).collect()
    };
    let mut shape = if boxes {
        truck_shape(&spec, &rest)
    } else {
        truck_model::load(&vfs, &f.jobs, &spec, chassis, &rest).unwrap_or_else(|e| {
            println!("ots play: the game's truck model was not put together ({e:#}); drawing boxes");
            truck_shape(&spec, &rest)
        })
    };
    // Trailer hook: the trailer's data, its model into the truck's chunk, its side of the simulation thread.
    let (mut trailer, hitch) = match with_trailer.then(|| trailer_model::setup(&vfs, &f.jobs, &spec, cargo_kg, lane, heading)).transpose()? {
        Some((mut draw, hitch)) => {
            let first = shape.chunk.as_mut().context("truck chunk")?.append(draw.chunk.take().context("trailer chunk")?);
            draw.moved_to(first as usize);
            (Some(draw), Some(hitch))
        }
        None => (None, None),
    };
    let (mut trailer_watch, mut trailer_view) = (trailer_model::Watch::default(), 0.0f64);
    let truck_chunk = f.renderer.add_dynamic(shape.chunk.take().context("truck chunk")?)?;
    let TruckDraw { wheels, outside, inside, steering_wheel, eye, fov: eye_fov, pitch_down: eye_pitch, .. } = shape;
    let start_eye = [lane[0], lane[1] + 4.0, lane[2]];
    let start = WorldPos::new(start_eye[0], start_eye[1], start_eye[2]);
    f.renderer.set_camera_hint(start_eye);
    let mut start_view = None;
    loop {
        let _ = event_loop.pump_app_events(Some(Duration::ZERO), &mut app);
        f.stream(start, DVec3::ZERO, 1.0 / 60.0)?;
        f.renderer.flush_uploads()?;
        f.empty_garbage();
        if start_view.is_none() {
            start_view = ground.view(&f, lane);
        }
        if (f.not_drawn(start) == 0 && start_view.is_some() && f.renderer.chunk_ready(truck_chunk)) || app.quit {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    // The start stands on the ground the truck will feel, not on the lane's own height.
    let mut spawn = lane;
    if let Some(hit) = start_view.as_ref().and_then(|v| v.cast([lane[0], lane[1] + 30.0, lane[2]], [0.0, -1.0, 0.0], 80.0)) {
        spawn[1] = lane[1] + 30.0 - f64::from(hit.distance) + 0.02;
    }
    let setup_s = t_setup.elapsed().as_secs_f64();
    println!("start-up: {setup_s:.2} s to everything around the start drawn ({} sectors) and solid; ground at the start {:.2} m (lane {:.2} m)", f.need.len(), spawn[1], lane[1]);

    let sim = Arc::new(Sim {
        state: Mutex::new(SimBox { steps: 0, controls: Controls::default(), view: None, reset: Some((spawn, heading)), quit: false, prev: standing(spawn, heading), cur: standing(spawn, heading), done: 0, ticks: 0, tick_us_sum: 0, tick_us_max: 0, hitch: false, tprev: TrailerState::default(), tcur: TrailerState::default(), coupled: false }),
        wake: Condvar::new(),
    });
    let sim_join = {
        let (sim, spec) = (sim.clone(), spec.clone());
        let mode = if script { SteeringMode::Absolute } else { SteeringMode::Relative };
        std::thread::Builder::new().name("play-sim".into()).spawn(move || sim_thread(&sim, spec, mode, hitch))?
    };
    sim.wake.notify_one();
    let mut autopilot = Autopilot { points: [LanePoint::default(); 48], wheelbase: spec.wheelbase(), max_steer: spec.max_steering_angle.to_radians().max(0.1), off: 0.0, edge: wts_nav::NONE };

    // ---- the frame loop
    let capacity = 1 << 21;
    let mut frame_ms: Vec<f32> = Vec::with_capacity(capacity);
    let mut title = String::with_capacity(160);
    let (mut acc_us, mut issued) = (0i64, 0u64);
    let mut dt = 1.0 / 60.0f64;
    let mut time_s = 0.0f64;
    let mut n = 0u64;
    let mut view_mode = View::Chase;
    let mut chase_yaw = heading[0].atan2(-heading[1]).to_degrees();
    let mut spin = [0.0f32; wts_drive::MAX_WHEELS];
    let (mut late_frames, mut late_checks, mut waits, mut top_speed) = (0u64, 0u64, 0u64, 0.0f32);
    let (mut odometer, mut worst_off, mut next_log, mut touched_at) = (0.0f64, 0.0f32, 0.0f64, f64::NAN);
    let (mut next_title, mut shots_taken) = (0.0f64, 0u32);
    let mut latched = (false, false);
    let mut touched = false;
    let mut skip_frame = false;
    // Wall time per frame of each part: sum and worst, ms.
    const PARTS: [&str; 6] = ["events + input", "truck: ground, exchange, pose", "stream", "render (CPU + wait for the GPU)", "GPU", "present"];
    let (mut part_sum, mut part_max) = ([0.0f64; 6], [0.0f64; 6]);
    let mut last = standing(spawn, heading);
    let mut last_drawn = spawn;
    let wall = Instant::now();
    while !app.quit && time_s < seconds {
        let frame_start = Instant::now();
        let mut mark = frame_start;
        let mut lap = |i: usize, sum: &mut [f64; 6], max: &mut [f64; 6]| {
            let now = Instant::now();
            let ms = now.duration_since(mark).as_secs_f64() * 1e3;
            mark = now;
            sum[i] += ms;
            max[i] = max[i].max(ms);
        };
        wts_trace::span!("play frame");
        if matches!(event_loop.pump_app_events(Some(Duration::ZERO), &mut app), PumpStatus::Exit(_)) {
            break;
        }
        // ---- input
        let mut controls = {
            wts_trace::span!("play input");
            if let Some(p) = pads.as_mut() {
                app.mapper.poll(p);
            }
            wheel.frame(&mut app, &last, script);
            app.mapper.sample(dt as f32)
        };
        if controls.camera_next {
            view_mode = if view_mode == View::Chase { View::Interior } else { View::Chase };
        }
        if script {
            controls = autopilot.drive(&graph, &last, time_s > seconds - 10.0);
            view_mode = if (seconds * 0.5..seconds * 0.75).contains(&time_s) { View::Interior } else { View::Chase };
        }
        latched = (latched.0 | controls.gear_up, latched.1 | controls.gear_down);

        lap(0, &mut part_sum, &mut part_max);
        // ---- the simulation: steps due, controls and ground in; the two latest states out
        let ground_view = ground.view(&f, last.position);
        let reset = std::mem::take(&mut app.reset).then(|| lane_pose(&graph, last.position, 0)).flatten();
        let (prev, cur, done, tprev, tcur, coupled) = {
            wts_trace::span!("play sim exchange");
            let mut b = sim.state.lock().unwrap();
            if let Some((p, h, _)) = reset {
                // Half a metre up: the truck settles onto the road.
                b.reset = Some(([p[0], p[1] + 0.5, p[2]], h));
                b.steps = 0;
                (acc_us, issued) = (0, 0);
            } else if b.reset.is_none() && ground_view.is_some() {
                acc_us += ((dt * 1e6) as i64).min(MAX_FRAME_US);
                let mut steps = 0u32;
                while acc_us > 0 {
                    steps += 1;
                    acc_us -= STEP_US;
                }
                // A simulation that fell behind drops steps (time slows) instead of piling them up.
                let room = MAX_STEPS_PER_FRAME.saturating_sub(b.steps);
                let steps = steps.min(room);
                b.steps += steps;
                issued += u64::from(steps);
                b.controls = Controls { gear_up: latched.0, gear_down: latched.1, ..controls };
                latched = (false, false);
                b.view = ground_view;
            } else {
                // No ground under the truck yet: it waits.
                acc_us = 0;
                waits += u64::from(b.reset.is_none());
            }
            // Trailer hook: T, and the scripted run's uncouple and couple once it stands (3 s and 1.5 s before the end).
            b.hitch |= std::mem::take(&mut app.hitch) || (script && trailer_watch.due(time_s, seconds));
            (b.prev, b.cur, b.done, b.tprev, b.tcur, b.coupled)
        };
        sim.wake.notify_one();
        last = cur;
        if cur.flags & 4 != 0 && !touched {
            touched_at = time_s;
        }
        odometer += (DVec3::from(cur.position) - DVec3::from(last_drawn)).length();
        last_drawn = cur.position;
        if script {
            worst_off = worst_off.max(autopilot.off);
        }
        touched |= cur.flags & 4 != 0;
        top_speed = top_speed.max(cur.speed);

        // ---- sound hook 4 of 4: this frame's truck state to the sound (wait-free; M, H, [ and ] are read inside while the window is in front)
        sound.frame(
            &wts_audio::truck_sound::TruckSoundState {
                rpm: cur.rpm,
                throttle: cur.throttle,
                engine_load: cur.throttle.max(cur.clutch_torque / peak_torque).clamp(0.0, 1.0),
                speed: cur.speed,
                gear: cur.gear,
                shifting: cur.flags & 1 != 0,
                brake: cur.brake,
                parking_brake: cur.flags & 2 != 0,
                in_cab: view_mode == View::Interior,
                ..Default::default()
            },
            app.window.as_ref().is_some_and(Window::has_focus),
            dt as f32,
        );

        lap(1, &mut part_sum, &mut part_max);
        // ---- the pose to draw: between the two latest states
        let t = (1.0 + issued as f64 + acc_us as f64 / STEP_US as f64 - done as f64).clamp(0.0, 2.0);
        let (p0, p1) = (DVec3::from(prev.position), DVec3::from(cur.position));
        let pos = p0 + (p1 - p0) * t;
        let rot = Quat::from_array(prev.orientation).slerp(Quat::from_array(cur.orientation), t as f32).normalize();
        f.renderer.set_dynamic_pose(pos.to_array(), rot.to_array());
        let lights = f32::from(u8::from(app.lights));
        f.renderer.set_lamps(lights, lights, f32::from(u8::from(cur.brake > 0.02)), f32::from(u8::from(cur.gear < 0)));
        let steer = Quat::from_rotation_y(-cur.steer_angle);
        for (i, w) in wheels.iter().enumerate() {
            spin[i] = (spin[i] + cur.wheel_speed[i] * dt as f32).rem_euclid(std::f32::consts::TAU);
            let turn = Mat3::from_quat(if w.steered { steer } else { Quat::IDENTITY } * Quat::from_rotation_x(-spin[i]));
            // The wheel rides up by what the suspension is compressed past its design load.
            let center = w.center + Vec3::Y * (cur.suspension[i] - w.rest).clamp(-0.25, 0.25);
            for (instance, basis) in &w.parts {
                f.renderer.set_dynamic_instance(*instance, center.to_array(), (turn * *basis).to_cols_array_2d());
            }
        }
        let seated = view_mode == View::Interior;
        for (shown, list) in [(!seated, &outside), (seated, &inside)] {
            for (i, center, basis) in list {
                f.renderer.set_dynamic_instance(*i, center.to_array(), if shown { *basis } else { Mat3::ZERO }.to_cols_array_2d());
            }
        }
        if let Some((i, center, basis)) = &steering_wheel {
            // Lock to lock is taken as 900 degrees (not read from the game yet).
            let turned = *basis * Mat3::from_rotation_z(cur.steer * 7.854);
            f.renderer.set_dynamic_instance(*i, center.to_array(), if seated { turned } else { Mat3::ZERO }.to_cols_array_2d());
        }

        // Trailer hook: the trailer between its two latest states, in the truck's frame.
        if let Some(tr) = trailer.as_mut().filter(|_| tcur.wheel_count > 0) {
            let at = DVec3::from(tprev.position).lerp(DVec3::from(tcur.position), t);
            let turned = Quat::from_array(tprev.orientation).slerp(Quat::from_array(tcur.orientation), t as f32).normalize();
            tr.frame(&mut f.renderer, (pos, rot), (at, turned), &tcur, coupled, dt as f32);
            trailer_watch.see(&tcur, coupled);
            // The chase camera backs off to take the trailer in while it is coupled or right behind.
            let near = coupled || (at - pos).length() < f64::from(tr.reach) + 10.0;
            trailer_view += (if near { f64::from(tr.reach) } else { 0.0 } - trailer_view) * (1.0 - (-2.0 * dt).exp());
        }
        // ---- the camera
        let fwd = rot * Vec3::NEG_Z;
        let truck_yaw = f64::from(fwd.x).atan2(f64::from(-fwd.z)).to_degrees();
        chase_yaw = wrap(chase_yaw + wrap(truck_yaw - chase_yaw) * (1.0 - (-5.0 * dt).exp()));
        let cam = match view_mode {
            View::Chase => {
                let a = (chase_yaw + orbit).to_radians();
                let back = DVec3::new(-a.sin(), 0.0, a.cos());
                camera((pos + back * (13.0 + trailer_view) + DVec3::Y * (4.6 + trailer_view * 0.17)).to_array(), chase_yaw + orbit, 11.0, FOV)
            }
            View::Interior => camera((pos + (rot * eye).as_dvec3()).to_array(), truck_yaw, f64::from(-fwd.y.clamp(-1.0, 1.0).asin().to_degrees() + eye_pitch), eye_fov),
        };
        let cam_pos = WorldPos::new(cam.position[0], cam.position[1], cam.position[2]);

        lap(1, &mut part_sum, &mut part_max);
        // ---- the world and the picture
        f.stream(cam_pos, DVec3::new(f64::from(cur.velocity[0]), f64::from(cur.velocity[1]), f64::from(cur.velocity[2])), dt)?;
        lap(2, &mut part_sum, &mut part_max);
        let times = f.renderer.render(&cam)?;
        lap(3, &mut part_sum, &mut part_max);
        part_sum[4] += times.total_ms;
        part_max[4] = part_max[4].max(times.total_ms);
        hud.frame(&mut f.renderer, presenter.extent(), &cur, dt, times.total_ms)?; // HUD hook (hud.rs)
        if app.resized || !presenter.present_with(&f.renderer, hud.overlay())? {
            app.resized = false;
            let s = app.window.as_ref().map_or(PhysicalSize::new(size.0, size.1), Window::inner_size);
            presenter.resize(&f.renderer, s.width, s.height)?;
        }
        lap(5, &mut part_sum, &mut part_max);
        f.empty_garbage();
        if n % 16 == 0 {
            late_checks += 1;
            late_frames += u64::from(f.not_drawn(cam_pos) > 0);
        }
        if let Some(client) = wts_trace::tracy_client::Client::running() {
            client.frame_mark();
        }

        let took = frame_start.elapsed().as_secs_f64();
        if !skip_frame && frame_ms.len() < capacity {
            frame_ms.push((took * 1e3) as f32);
        }
        skip_frame = false;
        n += 1;
        dt = took.max(1e-6);
        time_s += dt;

        // ---- between frames: the title four times a second, pictures
        if time_s >= next_title {
            use std::fmt::Write;
            next_title = time_s + 0.25;
            title.clear();
            let gear = match cur.gear {
                g if g < 0 => 'R',
                0 => 'N',
                _ => 'D',
            };
            let _ = write!(title, "Open Truck Sim | {:.0} mph | {gear}{} | {:.0} rpm | {} | {:.0} fps", f64::from(cur.speed) * MPH, cur.gear.max(0), cur.rpm, if view_mode == View::Chase { "chase" } else { "interior" }, 1.0 / dt);
            if let Some(w) = app.window.as_ref() {
                w.set_title(&title);
            }
        }
        if script && time_s >= next_log {
            next_log += 5.0;
            println!("  t {time_s:5.1} s  at {:.1}, {:.1}, {:.1}  {:5.1} mph  gear {}  {:4.0} rpm  steer {:+.2}  throttle {:.2}  brake {:.2}  {:.2} m off the lane centre  driven {odometer:.0} m", cur.position[0], cur.position[1], cur.position[2], f64::from(cur.speed) * MPH, cur.gear, cur.rpm, cur.steer, cur.throttle, cur.brake, autopilot.off);
            skip_frame = true;
        }
        let scripted_shot = script && ((shots_taken == 0 && time_s >= seconds / 3.0) || (shots_taken == 1 && time_s >= seconds * 0.65) || (shots_taken == 2 && time_s >= seconds - 6.0) || (trailer.is_some() && shots_taken == 3 && time_s >= seconds - 2.0));
        if scripted_shot || std::mem::take(&mut app.shot) {
            let name = if script { ["chase.png", "interior.png", "chase-brake.png", "uncoupled.png"][shots_taken.min(3) as usize].to_string() } else { format!("play-{shots_taken:03}.png") };
            hud.shot(&mut f.renderer)?; // HUD hook (hud.rs): the dashboard on the picture
            save_shot(&f.jobs, &mut f.renderer, shots.join(name), false)?;
            shots_taken += 1;
            skip_frame = true;
        }
    }
    let wall_s = wall.elapsed().as_secs_f64();
    sound.finish(); // sound hook: the audio thread's timing, and the --sound-wav measurements

    // ---- the summary and the checks
    let (ticks, tick_mean_us, tick_max_us) = {
        let mut b = sim.state.lock().unwrap();
        b.quit = true;
        (b.ticks, b.tick_us_sum as f64 / b.ticks.max(1) as f64, b.tick_us_max)
    };
    sim.wake.notify_all();
    // Steering wheel hook: fades the force feedback to zero and stops the device thread.
    drop(wheel);
    let _ = sim_join.join();
    let up = Quat::from_array(last.orientation) * Vec3::Y;
    let off_lane = graph.nearest(last.position, 1.0).map_or(f32::MAX, |h| h.distance);
    let moved = (DVec3::from(last.position) - DVec3::from(spawn)).length();
    let mut sorted = frame_ms.clone();
    sorted.sort_by(f32::total_cmp);
    let pick = |q: f64| sorted.get(((sorted.len() as f64 * q) as usize).min(sorted.len().saturating_sub(1))).copied().unwrap_or(0.0);
    let mean = sorted.iter().map(|v| f64::from(*v)).sum::<f64>() / sorted.len().max(1) as f64;
    println!();
    println!("play: {time_s:.1} s, {n} frames in {wall_s:.1} s of wall clock; frame time mean {mean:.2} ms ({:.0} fps), median {:.2}, 99th percentile {:.2}, 99.9th {:.2}, worst {:.2} ms", 1000.0 / mean.max(1e-9), pick(0.5), pick(0.99), pick(0.999), sorted.last().copied().unwrap_or(0.0));
    for (i, name) in PARTS.iter().enumerate() {
        println!("  {name:<34} mean {:7.3} ms, worst {:8.3} ms", part_sum[i] / n.max(1) as f64, part_max[i]);
    }
    println!("window: {} frames presented, {} skipped (no free image), mode {}", presenter.presented, presenter.skipped, presenter.mode_name());
    println!("truck: {ticks} steps ({:.1} per second of play), step mean {tick_mean_us:.0} us, worst {tick_max_us} us; frames that waited for ground: {waits}; top speed {:.1} mph; moved {moved:.0} m from the start", ticks as f64 / time_s.max(1e-9), f64::from(top_speed) * MPH);
    println!("end: speed {:.1} mph, up.y {:.3}, {off_lane:.2} m from the nearest lane centre (worst during the run {worst_off:.2} m), driven {odometer:.0} m, body touched the ground: {touched} (first at {touched_at:.1} s)", f64::from(last.speed) * MPH, up.y);
    println!("needed sectors not drawn yet: {late_frames} of {late_checks} checked frames; streaming: {} loads, {} failed; models not in the store {}, textures not in the store {}, materials not in the store {}", f.streamer.stats().loaded, f.streamer.stats().failed, f.assets.missing_models.load(std::sync::atomic::Ordering::Relaxed), f.assets.missing_textures.load(std::sync::atomic::Ordering::Relaxed), f.assets.missing_materials.load(std::sync::atomic::Ordering::Relaxed));
    println!("peak RAM {:.0} MiB, GPU memory held {:.0} MiB", mib(os::peak_memory_bytes()), mib(f.renderer.gpu_bytes()));
    let mut failures: Vec<String> = Vec::new();
    if script {
        if up.y < 0.95 {
            failures.push(format!("the truck is not upright (up.y {:.3})", up.y));
        }
        if worst_off > 3.0 {
            failures.push(format!("the truck got {worst_off:.1} m from the lane centre during the run"));
        }
        if off_lane > 3.0 {
            failures.push(format!("the truck is {off_lane:.1} m from the nearest lane"));
        }
        if moved < 100.0 {
            failures.push(format!("the truck moved only {moved:.0} m"));
        }
        if late_frames > 0 {
            failures.push(format!("{late_frames} checked frames had needed sectors not drawn"));
        }
        if trailer.is_some() {
            trailer_watch.report(&last, &mut failures); // trailer hook
        }
        if !last.position.iter().all(|v| v.is_finite()) {
            failures.push("the truck's position is not a number".into());
        }
        for failure in &failures {
            println!("FAIL: {failure}");
        }
        println!("{}", if failures.is_empty() { "PLAY PASS" } else { "PLAY FAIL" });
    }

    // Pictures still being written finish before the pool goes away.
    std::thread::sleep(Duration::from_millis(if shots_taken > 0 { 1500 } else { 0 }));
    let Flight { mut renderer, jobs, .. } = f;
    renderer.remove_dynamic();
    hud.finish(&mut renderer); // HUD hook (hud.rs)
    presenter.destroy(&renderer);
    drop(renderer);
    drop(app);
    io.shutdown();
    jobs.shutdown();
    std::process::exit(i32::from(!failures.is_empty()));
}

// ---- steering wheel hook ----------------------------------------------------

/// A steering wheel, pedals and shifter through `wts_input::wheel`, used when
/// one is plugged in. The keyboard and gamepad paths do not go through here.
/// The device thread does the reading and the force feedback; a frame only
/// reads its latest state and leaves the latest force for it.
struct WheelHook {
    rig: Option<wts_input::wheel::WheelRig>,
    devices: usize,
}

impl WheelHook {
    fn start(mapper: &mut InputMapper) -> WheelHook {
        let rig = wts_input::wheel::WheelRig::start().and_then(|rig| mapper.add_bindings(wts_input::wheel::DEFAULT_WHEEL_BINDINGS).map(|()| rig));
        if let Err(e) = &rig {
            eprintln!("ots play: {e:#}; no steering wheel");
        }
        WheelHook { rig: rig.ok(), devices: 0 }
    }

    /// Once a frame, before the controls are sampled. `truck` is the state
    /// of the frame before. Force feedback is a speed-based centering force
    /// until `wts-drive` reports steering torque; it is silent in a scripted
    /// run and whenever the window does not have the focus.
    fn frame(&mut self, app: &mut App, truck: &TruckState, script: bool) {
        let Some(rig) = self.rig.as_mut() else { return };
        app.mapper.poll(rig);
        let devices = rig.connected();
        if devices != self.devices {
            println!("ots play: {devices} wheel, pedal or shifter devices");
            self.devices = devices;
        }
        rig.set_active(!script && app.window.as_ref().is_some_and(|w| w.has_focus()));
        let feel = wts_input::ffb::SpeedCentering { steer: truck.steer, speed: truck.speed, engine_rpm: truck.rpm, throttle: truck.throttle };
        rig.drive(&feel, &app.mapper.bindings().ffb);
    }
}

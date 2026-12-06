//! The trailer of `ots play --trailer`: the game's 53 ft dry van, put
//! together from the definition files of the player's install at start-up,
//! and the coupling between it and the truck. `docs/trailer.md` lists what is
//! read, what is drawn and what is still missing.
//!
//! How an owned trailer is assembled (SCS modding wiki,
//! "Documentation/Engine/Units": `accessory_chassis_data`,
//! `accessory_trailer_body_data`, `accessory_addon_data`,
//! `accessory_wheel_data`, `accessory_rim_data`; model and locator layout
//! from ConverterPIX, see `wts_formats::locator`):
//! - the chassis model is the trailer's frame. Each `axle_model[i]` hangs on
//!   its `axle_<i>` locator and carries the `wheel_r_*` locators;
//! - the body model sits on the chassis' `body` locator, with the variant the
//!   body unit names;
//! - every addon in the `defaults[]` of the chassis and the body is authored
//!   around the locator named after its folder, on a model already placed;
//! - tire, disc, hub and nuts sit at every wheel with a `left` and a `right`
//!   variant, as on the truck;
//! - the landing gear is `trailer_brace_model` (skinned, moved by
//!   `trailer_brace_anim`). The animation is not read: the model is drawn as
//!   stored (legs down) while the trailer stands alone and left out while it
//!   is coupled.
//!
//! The models are cooked in memory with the truck loader's functions
//! (`truck_model::cook`) and added to the truck's chunk: the renderer has one
//! moving object, so the trailer's instances are written each frame in the
//! truck's frame.
//!
//! The physics is `wts-drive`'s trailer. Uncoupled, the trailer has no
//! physics: it stays at the pose it had when the pin was pulled.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use glam::{DVec3, Mat3, Quat, Vec3};
use wts_cook::CookedTexture;
use wts_cook::blob::path_hash;
use wts_drive::{MAX_WHEELS, TrailerChoice, TrailerSpec, TrailerState, Truck, TruckState};
use wts_formats::defs::units;
use wts_formats::material::Material;
use wts_formats::model::Model;
use wts_formats::sii::Unit;
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;
use wts_render::scene::material_info;
use wts_render::{Renderer, SharedChunk, SharedMaterial, SharedMesh, SharedTexture};

use super::WheelDraw;
use super::truck_model::{Cooked, cook, frame, texture, triple};

/// The body and the wheel parts that go with `TrailerChoice::default()`.
const BODY: &str = "def/vehicle/trailer_owned/scs.box/body/dryvan_53.sii";
const WHEEL_PARTS: [&str; 3] = ["def/vehicle/trailer_wheel/r_disc/rear_disc_01.sii", "def/vehicle/trailer_wheel/r_hub/rear_hub_01.sii", "def/vehicle/trailer_wheel/r_nuts/rear_nuts_01_steel.sii"];

/// The fifth wheel has to be this close to the kingpin to couple, metres (ours).
const COUPLE_REACH: f32 = 0.6;
/// Coupling and uncoupling wait for the truck to be slower than this, m/s (ours).
const COUPLE_SPEED: f32 = 1.5;

#[derive(Clone, PartialEq)]
enum Place {
    /// The trailer's frame.
    Frame,
    /// The locator of this name on a model placed earlier.
    Locator(String),
    /// Every wheel.
    Wheels,
}

struct Part {
    source: String,
    pmd: String,
    variant: String,
    look: String,
    place: Place,
    /// The landing gear model.
    brace: bool,
}

struct Placed {
    mesh: u32,
    pos: Vec3,
    rot: Quat,
    draws: Vec<(u32, u32)>,
    wheel: Option<usize>,
    /// Landing gear: drawn only uncoupled (true) or only coupled (false).
    legs: Option<bool>,
}

/// The trailer as the frame loop moves it.
pub(super) struct TrailerDraw {
    pub chunk: Option<SharedChunk>,
    /// Every instance that is not a wheel: number, position and basis in the
    /// trailer's frame, and when it is shown (see [`Placed::legs`]).
    fixed: Vec<(usize, Vec3, Mat3, Option<bool>)>,
    wheels: Vec<WheelDraw>,
    spin: [f32; MAX_WHEELS],
    /// How far behind the truck's origin the trailer's tail is, metres.
    pub reach: f32,
}

fn unit_of(vfs: &Vfs, path: &str, kind: &str) -> Result<Unit> {
    units(vfs, path).into_iter().find(|u| u.kind == kind).with_context(|| format!("{path}: no {kind}"))
}

fn text(u: &Unit, key: &str) -> Option<String> {
    u.get(key).map(|v| v.trim().trim_matches('"').trim_start_matches('/').to_string()).filter(|v| !v.is_empty())
}

fn word(u: &Unit, key: &str, default: &str) -> String {
    u.get(key).map_or(default, str::trim).trim_matches('"').to_string()
}

/// Reads and cooks the trailer `spec` was loaded from (`choice`).
/// `rest_compression` is each wheel's suspension compression at the design
/// load; `fifth_wheel_z` is the truck's coupling point along its own Z.
pub(super) fn load(vfs: &Vfs, jobs: &Jobs, spec: &TrailerSpec, choice: &TrailerChoice<'_>, rest_compression: &[f32], fifth_wheel_z: f32) -> Result<TrailerDraw> {
    let t0 = Instant::now();
    let chassis = unit_of(vfs, choice.chassis, "accessory_chassis_data")?;
    let body = unit_of(vfs, BODY, "accessory_trailer_body_data")?;
    let mut parts: Vec<Part> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut paint = Vec3::ONE;

    let chassis_pmd = text(&chassis, "model").with_context(|| format!("{}: no model", choice.chassis))?;
    parts.push(Part { source: choice.chassis.into(), pmd: chassis_pmd.clone(), variant: word(&chassis, "variant", "default"), look: word(&chassis, "look", "default"), place: Place::Frame, brace: false });
    for (i, m) in chassis.all("axle_model").enumerate() {
        parts.push(Part { source: choice.chassis.into(), pmd: m.trim().trim_matches('"').trim_start_matches('/').into(), variant: "default".into(), look: "default".into(), place: Place::Locator(format!("axle_{i}")), brace: false });
    }
    if let Some(m) = text(&chassis, "trailer_brace_model") {
        parts.push(Part { source: choice.chassis.into(), pmd: m, variant: "default".into(), look: "default".into(), place: Place::Frame, brace: true });
        notes.push(format!("{}: trailer_brace_anim not read (the landing gear is drawn down or not at all)", choice.chassis));
    }
    if let Some(m) = text(&body, "model") {
        parts.push(Part { source: BODY.into(), pmd: m, variant: word(&body, "variant", "default"), look: word(&body, "look", "default"), place: Place::Locator("body".into()), brace: false });
    }
    for d in chassis.all("defaults").chain(body.all("defaults")) {
        let path = d.trim().trim_matches('"').trim_start_matches('/');
        let Some(u) = units(vfs, path).into_iter().find(|u| u.kind.starts_with("accessory_")) else {
            notes.push(format!("{path}: no accessory unit"));
            continue;
        };
        if u.kind == "accessory_paint_job_data" {
            paint = u.get("base_color").and_then(triple).unwrap_or(paint);
            continue;
        }
        // The slot is the folder the file is in.
        let slot = path.rsplit('/').nth(1).unwrap_or("").to_string();
        match text(&u, "exterior_model") {
            Some(m) => parts.push(Part { source: path.into(), pmd: m, variant: word(&u, "variant", "default"), look: word(&u, "look", "default"), place: Place::Locator(slot), brace: false }),
            None => notes.push(format!("{path}: no exterior_model")),
        }
    }
    for file in std::iter::once(choice.tire).chain(WHEEL_PARTS) {
        match units(vfs, file).into_iter().find(|u| u.kind == "accessory_wheel_data" || u.kind == "accessory_rim_data") {
            Some(u) => {
                if let Some(m) = text(&u, "model") {
                    parts.push(Part { source: file.into(), pmd: m, variant: String::new(), look: word(&u, "look", "default"), place: Place::Wheels, brace: false });
                }
            }
            None => notes.push(format!("{file}: no wheel part unit")),
        }
    }

    // ---- every model, cooked on the jobs
    let mut paths: Vec<String> = parts.iter().map(|p| p.pmd.clone()).collect();
    paths.sort();
    paths.dedup();
    let cooked: Vec<Result<Cooked>> = jobs.map(&paths, 1, &|p| cook(vfs, p));
    let mut models: HashMap<&str, (u32, &Cooked)> = HashMap::new();
    let mut meshes = Vec::new();
    for (path, c) in paths.iter().zip(&cooked) {
        match c {
            Ok(c) => {
                models.insert(path, (meshes.len() as u32, c));
                meshes.push(SharedMesh { key: path_hash(&format!("/play/trailer/{path}")), data: c.mesh.clone() });
            }
            Err(e) => notes.push(format!("{path}: not loaded ({e:#})")),
        }
    }
    if !models.contains_key(chassis_pmd.as_str()) {
        bail!("{chassis_pmd}: the chassis model did not load");
    }
    // The chassis model's own landing gear parts, when it has any geometry in them.
    let part_names = Model::load(vfs, &chassis_pmd).map(|m| m.part_names).unwrap_or_default();
    let part_of = |name: &str| part_names.iter().position(|&t| t == wts_formats::token(name)).map(|p| p as u32);

    // ---- materials, as the truck loader makes them
    let mut materials: Vec<SharedMaterial> = Vec::new();
    let mut material_at: HashMap<String, u32> = HashMap::new();
    let mut texture_of: Vec<Option<String>> = Vec::new();
    let mut material = |path: &str| -> u32 {
        if let Some(i) = material_at.get(path) {
            return *i;
        }
        let info = material_info(vfs, path);
        let painted = Material::load(vfs, path).is_ok_and(|m| m.effect.contains("truckpaint"));
        let tint = if painted { (Vec3::from_array(info.tint) * paint).to_array() } else { info.tint };
        let key = path_hash(&if painted { format!("{path}#paint{paint:?}") } else { path.to_string() });
        materials.push(SharedMaterial { key, flags: info.flags, tint, texture: None, hidden: info.hidden, shading: Default::default() });
        texture_of.push(if info.hidden { None } else { info.texture });
        material_at.insert(path.to_string(), materials.len() as u32 - 1);
        materials.len() as u32 - 1
    };

    // ---- placing: the chassis first, then whatever finds its locator
    let wheel_at: Vec<Vec3> = spec.axles.iter().flat_map(|a| [-1.0f32, 1.0].map(|side| Vec3::new(side * a.half_track, a.y, a.z))).collect();
    let mut locators: HashMap<String, (Vec3, Quat)> = HashMap::new();
    let mut placed: Vec<Placed> = Vec::new();
    let mut waiting: Vec<&Part> = parts.iter().collect();
    let mut triangles = 0usize;
    let mut own_legs = false;
    for pass in 0..4 {
        let mut next = Vec::new();
        for part in waiting {
            let Some(&(mesh, c)) = models.get(part.pmd.as_str()) else { continue };
            // The draws of a variant, or of one part whatever the variant shows.
            let draws_of = |variant: &str, only: Option<u32>, material: &mut dyn FnMut(&str) -> u32| -> Vec<(u32, u32)> {
                let v = c.variants.iter().position(|&t| t == wts_formats::token(variant)).unwrap_or(0);
                let l = c.looks.iter().position(|&t| t == wts_formats::token(&part.look)).unwrap_or(0);
                let mut out = Vec::new();
                for (si, s) in c.mesh.submeshes.iter().enumerate() {
                    let shown = match only {
                        Some(p) => s.part == p,
                        None => c.visible.get(v).and_then(|r| r.get(s.part as usize)).copied().unwrap_or(true),
                    };
                    if let (true, Some(path)) = (shown, c.materials.get(l).and_then(|r| r.get(s.material as usize)).filter(|p| !p.is_empty())) {
                        out.push((si as u32, material(path)));
                    }
                }
                out
            };
            if part.place == Place::Wheels {
                for (wheel, &pos) in wheel_at.iter().enumerate() {
                    let side = if wheel % 2 == 0 { "left" } else { "right" };
                    placed.push(Placed { mesh, pos, rot: Quat::IDENTITY, draws: draws_of(side, None, &mut material), wheel: Some(wheel), legs: None });
                    triangles += c.triangles / 2;
                }
                continue;
            }
            let at = match &part.place {
                Place::Locator(name) => locators.get(name).copied(),
                _ => Some((Vec3::ZERO, Quat::IDENTITY)),
            };
            let Some((pos, rot)) = at else {
                next.push(part);
                continue;
            };
            for l in &c.locators {
                let (lp, lr) = frame(l);
                locators.entry(l.name.clone()).or_insert((pos + rot * lp, (rot * lr).normalize()));
            }
            if part.brace {
                if !own_legs {
                    placed.push(Placed { mesh, pos, rot, draws: draws_of(&part.variant, None, &mut material), wheel: None, legs: Some(true) });
                    triangles += c.triangles;
                }
                continue;
            }
            placed.push(Placed { mesh, pos, rot, draws: draws_of(&part.variant, None, &mut material), wheel: None, legs: None });
            triangles += c.triangles;
            if part.pmd == chassis_pmd {
                for (name, down) in [("brace_on", true), ("brace_off", false)] {
                    let draws = part_of(name).map(|p| draws_of("", Some(p), &mut material)).unwrap_or_default();
                    if !draws.is_empty() {
                        own_legs = true;
                        placed.push(Placed { mesh, pos, rot, draws, wheel: None, legs: Some(down) });
                    }
                }
            }
        }
        waiting = next;
        if waiting.is_empty() || pass == 3 {
            break;
        }
    }
    for part in &waiting {
        if let Place::Locator(n) = &part.place {
            notes.push(format!("{}: {} not drawn (no locator '{n}' on the placed models)", part.source, part.pmd));
        }
    }
    drop(material);

    // ---- textures, read on the jobs
    let mut tobjs: Vec<String> = texture_of.iter().flatten().cloned().collect();
    tobjs.sort();
    tobjs.dedup();
    let loaded: Vec<Result<CookedTexture>> = jobs.map(&tobjs, 1, &|t| texture(vfs, t));
    let mut textures: HashMap<&str, SharedTexture> = HashMap::new();
    for (path, t) in tobjs.iter().zip(loaded) {
        match t {
            Ok(t) => {
                textures.insert(path, SharedTexture { key: path_hash(path), tex: Arc::new(t) });
            }
            Err(e) => notes.push(format!("{path}: texture not loaded ({e:#})")),
        }
    }
    for (m, t) in materials.iter_mut().zip(&texture_of) {
        m.texture = t.as_deref().and_then(|t| textures.get(t)).cloned();
    }

    // ---- the chunk
    let (mesh_count, material_count) = (meshes.len(), materials.len());
    let mut chunk = SharedChunk::new(meshes, materials, placed.len(), placed.iter().map(|p| p.draws.len()).sum());
    let mut out = TrailerDraw { chunk: None, fixed: Vec::new(), wheels: Vec::new(), spin: [0.0; MAX_WHEELS], reach: fifth_wheel_z + spec.body_max[2] - spec.kingpin[2] };
    for (n, &center) in wheel_at.iter().enumerate() {
        out.wheels.push(WheelDraw { parts: Vec::new(), center, steered: false, rest: rest_compression.get(n).copied().unwrap_or(0.0) });
    }
    let mut draws = 0;
    for p in &placed {
        let basis = Mat3::from_quat(p.rot);
        let i = chunk.instance(p.pos.to_array(), basis.to_cols_array_2d());
        for &(submesh, material) in &p.draws {
            draws += usize::from(chunk.draw(p.mesh, submesh, i, material));
        }
        match p.wheel {
            Some(w) => out.wheels[w].parts.push((i as usize, basis)),
            None => out.fixed.push((i as usize, p.pos, basis, p.legs)),
        }
    }
    println!(
        "trailer model: {} ({} parts, {mesh_count} models, {material_count} materials, {} textures, {} instances, {draws} draws, {triangles} triangles); landing gear: {}; paint {:.2} {:.2} {:.2}; read and cooked in {:.2} s",
        spec.chassis,
        parts.len(),
        textures.len(),
        placed.len(),
        if own_legs { "the chassis model's brace_on / brace_off parts" } else { "trailer_brace_model as stored, uncoupled only" },
        paint.x,
        paint.y,
        paint.z,
        t0.elapsed().as_secs_f64(),
    );
    for n in &notes {
        println!("trailer model: {n}");
    }
    out.chunk = Some(chunk);
    Ok(out)
}

impl TrailerDraw {
    /// After the trailer's chunk went into the truck's: `first` is the number
    /// its first instance has there.
    pub fn moved_to(&mut self, first: usize) {
        self.fixed.iter_mut().for_each(|f| f.0 += first);
        self.wheels.iter_mut().flat_map(|w| &mut w.parts).for_each(|p| p.0 += first);
    }

    /// Writes this frame's instances: the trailer at `pose`, seen from the
    /// truck at `truck` (the moving object's own pose).
    pub fn frame(&mut self, r: &mut Renderer, truck: (DVec3, Quat), pose: (DVec3, Quat), state: &TrailerState, coupled: bool, dt: f32) {
        let back = truck.1.inverse();
        let rot = (back * pose.1).normalize();
        let pos = back * (pose.0 - truck.0).as_vec3();
        let turn = Mat3::from_quat(rot);
        for (i, center, basis, legs) in &self.fixed {
            let shown = legs.is_none_or(|down| down != coupled);
            r.set_dynamic_instance(*i, (pos + rot * *center).to_array(), if shown { turn * *basis } else { Mat3::ZERO }.to_cols_array_2d());
        }
        for (i, w) in self.wheels.iter().enumerate() {
            self.spin[i] = (self.spin[i] + state.wheel_speed[i] * dt).rem_euclid(std::f32::consts::TAU);
            let roll = Mat3::from_rotation_x(-self.spin[i]);
            // Uncoupled, the trailer has no physics: its wheels stay where the model puts them.
            let lift = if coupled { (state.suspension[i] - w.rest).clamp(-0.25, 0.25) } else { 0.0 };
            let center = pos + rot * (w.center + Vec3::Y * lift);
            for (instance, basis) in &w.parts {
                r.set_dynamic_instance(*instance, center.to_array(), (turn * roll * *basis).to_cols_array_2d());
            }
        }
    }
}

// ---- the coupling, on the simulation thread ---------------------------------

/// The trailer's side of the simulation thread: coupled it is part of the
/// truck's physics, uncoupled it stands where it was left.
pub(super) struct Hitch {
    spec: TrailerSpec,
    cargo_kg: f32,
    coupled: bool,
    parked: TrailerState,
}

impl Hitch {
    pub fn new(spec: TrailerSpec, cargo_kg: f32) -> Hitch {
        Hitch { spec, cargo_kg, coupled: false, parked: TrailerState::default() }
    }

    /// After a start or a reset: the trailer coupled, in line behind the truck.
    pub fn start(&mut self, truck: &mut Truck) -> TrailerState {
        truck.attach_trailer(self.spec.clone(), self.cargo_kg);
        self.coupled = true;
        self.parked = truck.trailer_state().unwrap_or_default();
        self.parked
    }

    /// After a step. `toggle` asks to couple or uncouple. Returns the
    /// trailer as it is and whether it is coupled.
    pub fn tick(&mut self, truck: &mut Truck, state: &TruckState, toggle: bool) -> (TrailerState, bool) {
        if self.coupled {
            self.parked = truck.trailer_state().unwrap_or(self.parked);
        }
        if toggle && state.speed.abs() > COUPLE_SPEED {
            println!("ots play: the trailer coupling waits for the truck to stop ({:.1} m/s)", state.speed);
        } else if toggle && self.coupled {
            truck.detach_trailer();
            self.coupled = false;
            self.parked.velocity = [0.0; 3];
            self.parked.angular_velocity = [0.0; 3];
            self.parked.wheel_speed = [0.0; MAX_WHEELS];
            println!("ots play: trailer uncoupled at {:.1}, {:.1}, {:.1}", self.parked.position[0], self.parked.position[1], self.parked.position[2]);
        } else if toggle {
            let rot = Quat::from_array(state.orientation);
            let fifth = DVec3::from(state.position) + (rot * Vec3::from(truck.spec().fifth_wheel)).as_dvec3();
            let trailer_rot = Quat::from_array(self.parked.orientation);
            let pin = DVec3::from(self.parked.position) + (trailer_rot * Vec3::from(self.spec.kingpin)).as_dvec3();
            let gap = (pin - fifth).as_vec3();
            let level = Vec3::new(gap.x, 0.0, gap.z).length();
            let facing = (rot * Vec3::NEG_Z).dot(trailer_rot * Vec3::NEG_Z);
            if level <= COUPLE_REACH && gap.y.abs() <= COUPLE_REACH && facing > 0.0 {
                truck.attach_trailer_turned(self.spec.clone(), self.cargo_kg, self.parked.orientation);
                self.coupled = true;
                self.parked = truck.trailer_state().unwrap_or(self.parked);
                println!("ots play: trailer coupled (the fifth wheel was {level:.2} m from the kingpin)");
            } else {
                println!("ots play: not coupled: the fifth wheel is {level:.2} m from the kingpin ({:.2} m up), within {COUPLE_REACH} m couples{}", gap.y, if facing > 0.0 { "" } else { "; the truck faces the trailer's tail" });
            }
        }
        (self.parked, self.coupled)
    }
}

// ---- the scripted run's checks ------------------------------------------------

/// What the scripted run watches of the trailer.
#[derive(Default)]
pub(super) struct Watch {
    frames: u64,
    /// Largest yaw between truck and trailer, radians.
    yaw: f32,
    /// Largest distance between the kingpin and the fifth wheel, metres.
    gap: f32,
    /// Lowest Y of the trailer's up axis.
    up: f32,
    touched: bool,
    /// Frames the trailer stood uncoupled.
    uncoupled_frames: u64,
    recoupled: bool,
    /// Requests the coupling test has made.
    asked: usize,
    /// How far the trailer moved while it stood uncoupled, metres.
    parked_drift: f64,
    parked_at: Option<[f64; 3]>,
    last: TrailerState,
    coupled: bool,
}

impl Watch {
    pub fn see(&mut self, s: &TrailerState, coupled: bool) {
        if self.frames == 0 {
            self.up = 1.0;
        }
        self.frames += 1;
        self.up = self.up.min((Quat::from_array(s.orientation) * Vec3::Y).y);
        if coupled {
            self.yaw = self.yaw.max(s.articulation[0].abs());
            self.gap = self.gap.max(s.pivot_gap);
            self.touched |= s.flags & 1 != 0;
            self.recoupled |= self.uncoupled_frames > 0;
            self.parked_at = None;
        } else {
            self.uncoupled_frames += 1;
            let at = *self.parked_at.get_or_insert(s.position);
            self.parked_drift = self.parked_drift.max((DVec3::from(s.position) - DVec3::from(at)).length());
        }
        (self.last, self.coupled) = (*s, coupled);
    }

    /// Prints the trailer's line of the summary and adds what failed.
    pub fn report(&self, truck: &TruckState, failures: &mut Vec<String>) {
        let behind = (DVec3::from(self.last.position) - DVec3::from(truck.position)).length();
        println!(
            "trailer: {}; largest yaw against the truck {:.1} degrees, largest kingpin gap {:.3} m, lowest up.y {:.3}, body touched the ground: {}; stood uncoupled for {} frames (moved {:.3} m), coupled again: {}; origin {behind:.1} m from the truck's at the end",
            if self.coupled { "coupled" } else { "uncoupled" },
            self.yaw.to_degrees(),
            self.gap,
            self.up,
            self.touched,
            self.uncoupled_frames,
            self.parked_drift,
            self.recoupled,
        );
        let mut fail = |text: String| failures.push(text);
        if self.yaw.to_degrees() > 60.0 {
            fail(format!("the trailer jackknifed ({:.0} degrees against the truck)", self.yaw.to_degrees()));
        }
        if self.gap > 0.1 || !self.gap.is_finite() {
            fail(format!("the kingpin left the fifth wheel ({:.2} m)", self.gap));
        }
        if self.up < 0.95 {
            fail(format!("the trailer is not upright (up.y {:.3})", self.up));
        }
        if self.touched {
            fail("the trailer's body touched the ground".into());
        }
        if self.uncoupled_frames == 0 || !self.recoupled || !self.coupled {
            fail(format!("the uncouple and couple test did not complete (uncoupled frames {}, coupled again {}, coupled at the end {})", self.uncoupled_frames, self.recoupled, self.coupled));
        }
        if self.parked_drift > 0.01 {
            fail(format!("the uncoupled trailer moved {:.2} m", self.parked_drift));
        }
        if !self.last.position.iter().all(|v| v.is_finite()) {
            fail("the trailer's position is not a number".into());
        }
    }
}

impl Watch {
    /// The scripted run's coupling test: true on the frame that should ask
    /// to uncouple (3 s before the end, the truck stands by then) and on the
    /// one that should ask to couple again (1.5 s before the end).
    pub fn due(&mut self, time_s: f64, seconds: f64) -> bool {
        let at = [seconds - 3.0, seconds - 1.5];
        if self.frames == 0 || self.asked >= at.len() || time_s < at[self.asked] {
            return false;
        }
        self.asked += 1;
        true
    }
}

/// Everything `ots play --trailer` needs at start-up: the stock 53 ft dry
/// van's data, its model and its side of the simulation thread.
pub(super) fn setup(vfs: &Vfs, jobs: &Jobs, truck: &wts_drive::TruckSpec, cargo_kg: f32, position: [f64; 3], heading: [f64; 2]) -> Result<(TrailerDraw, Hitch)> {
    let choice = TrailerChoice::default();
    let spec = TrailerSpec::load(vfs, &choice).context("the stock dry van trailer")?;
    if !(0.0..=spec.max_cargo_kg()).contains(&cargo_kg) {
        bail!("--cargo-kg {cargo_kg}: this trailer carries 0 to {:.0} kg", spec.max_cargo_kg());
    }
    // Suspension compression at the design load, where the wheel locators are.
    let mut t = Truck::new(truck.clone(), wts_drive::Tuning::default(), position, heading);
    t.attach_trailer(spec.clone(), cargo_kg);
    let rest: Vec<f32> = (0..spec.axles.len() * 2).map(|i| t.trailer_suspension_limits(i).map_or(0.0, |l| l.0)).collect();
    println!(
        "trailer: {} ({} axles, {:.0} kg empty, cargo {cargo_kg:.0} kg of at most {:.0}; {:.0} kg on the fifth wheel); kingpin at z {:.2} m, fifth wheel at z {:.2} m on the truck",
        spec.chassis,
        spec.axles.len(),
        spec.mass_kg,
        spec.max_cargo_kg(),
        t.fifth_wheel_load(),
        spec.kingpin[2],
        truck.fifth_wheel[2],
    );
    for n in &spec.notes {
        println!("trailer: {n}");
    }
    let draw = load(vfs, jobs, &spec, &choice, &rest, truck.fifth_wheel[2])?;
    Ok((draw, Hitch::new(spec, cargo_kg)))
}

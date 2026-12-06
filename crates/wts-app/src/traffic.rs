//! AI traffic and lit traffic lights for `ots play --traffic`: the drawing
//! side of `wts-traffic`. `docs/traffic.md` has the method and the limits.
//!
//! - Vehicles: a few of the game's AI cars and trucks (`def/vehicle/traffic_storage_*.sii`,
//!   read by `wts_traffic::vehicles`), each a chassis model with wheel models at
//!   the chassis' `wheel_f_*` / `wheel_r_*` locators (the same layout as the
//!   player's truck, see `truck_model.rs`). They are cooked in memory at start-up.
//!   Every pool slot of the simulation has one fixed model and paint colour.
//! - Lit lamps: one small disc per lens that is lit now, in a material that
//!   glows (`MAT_LAMP`), laid just in front of the head model's own lens.
//! - Both go into the renderer's second moving set (`wts_render::movers`).
//!
//! Per frame: no allocation and no file access here; the step runs as a job
//! (`wts_traffic::Traffic`).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use glam::{DVec3, Mat3, Quat, Vec2, Vec3};
use wts_cook::blob::{path_hash, resolve_material};
use wts_cook::mesh::{MeshInput, PieceExtra, cook_mesh_ex};
use wts_cook::{CookedMesh, CookedTexture};
use wts_drive::TruckSpec;
use wts_formats::defs::WorldDefs;
use wts_formats::locator::{self, Locator};
use wts_formats::material::Material;
use wts_formats::model::Model;
use wts_formats::vfs::Vfs;
use wts_jobs::{Jobs, Priority};
use wts_nav::Graph;
use wts_render::gpu_types::MAT_LAMP;
use wts_render::scene::material_info;
use wts_render::{Camera, Renderer, SharedChunk, SharedMaterial, SharedMesh, SharedTexture};
use wts_traffic::signals::{Lamp, SignalSet};
use wts_traffic::sim::{Kind, MAX_VEHICLES, Player, Pose, Sim};
use wts_traffic::{Traffic, vehicles};

/// Vehicles kept on the road around the player.
const TARGET: usize = 24;
/// Different car and truck models loaded.
const CAR_MODELS: usize = 8;
const TRUCK_MODELS: usize = 2;
/// Lit lenses drawn per colour.
const LENS_POOL: usize = 160;
/// Lit lenses are drawn up to this far from the player, meters.
const LENS_RANGE: f64 = 700.0;
/// Signals are read this far around a centre; a new set is read once the player is `SIGNAL_RADIUS - SIGNAL_MARGIN` from it.
const SIGNAL_RADIUS: f64 = 2500.0;
const SIGNAL_MARGIN: f64 = 1000.0;
/// The moving set's origin snaps to this grid, meters.
const ORIGIN_GRID: f64 = 256.0;
/// Full-throttle acceleration of AI cars and trucks, m/s2 (ours; no stock measurement).
const CAR_ACCEL: f32 = 1.5;
const TRUCK_ACCEL: f32 = 0.8;
const LENS_COLORS: [[f32; 3]; 3] = [[1.0, 0.07, 0.04], [1.0, 0.70, 0.04], [0.08, 1.0, 0.42]];

/// One model instance of a pool slot's vehicle.
struct PartInst {
    instance: usize,
    pos: Vec3,
    basis: Mat3,
    /// A wheel's radius; 0 for the chassis.
    radius: f32,
}

pub(super) struct TrafficDraw {
    traffic: Traffic,
    signals: Arc<SignalSet>,
    incoming: Arc<Mutex<Option<SignalSet>>>,
    reading: Arc<AtomicBool>,
    reads: u32,
    vfs: Arc<Vfs>,
    defs: Arc<WorldDefs>,
    map: String,
    slots: Vec<Vec<PartInst>>,
    lens_first: [usize; 3],
    lens_used: [usize; 3],
    poses: [Pose; MAX_VEHICLES],
    front: f32,
    back: f32,
    player: DVec3,
    models: String,
    // Pictures of a scripted run: the queue at a red light, then the same view on green.
    script: bool,
    stage: u8,
    leader: usize,
    views: [Option<Camera>; 2],
    pending: VecDeque<(Camera, &'static str)>,
    held_frames: u32,
    pictures: u32,
    seen_most: u32,
}

/// A model cooked for drawing (as `truck_model.rs` does it).
struct Cooked {
    mesh: Arc<CookedMesh>,
    looks: Vec<u64>,
    variants: Vec<u64>,
    visible: Vec<Vec<bool>>,
    materials: Vec<Vec<String>>,
    locators: Vec<Locator>,
}

fn cook(vfs: &Vfs, pmd: &str) -> Result<Cooked> {
    let stem = pmd.trim_end_matches(".pmd");
    let pmg = vfs.read(&format!("{stem}.pmg")).with_context(|| format!("{stem}.pmg"))?;
    let model = Model::parse(pmd, &vfs.read(pmd).with_context(|| pmd.to_string())?, &pmg)?;
    let inputs: Vec<MeshInput<'_>> = model.pieces.iter().map(|p| MeshInput { material: p.material as u32, part: p.part as u32, positions: &p.positions, normals: &p.normals, uvs: &p.uvs, indices: &p.indices }).collect();
    let extras: Vec<PieceExtra<'_>> = model.pieces.iter().map(|p| PieceExtra { colors: &p.colors, uv1: &p.uv1, uv2: &p.uv2 }).collect();
    let abs = format!("/{}", pmd.trim_start_matches('/'));
    Ok(Cooked {
        mesh: Arc::new(cook_mesh_ex(&inputs, &extras)),
        looks: model.desc.looks.clone(),
        variants: model.desc.variants.clone(),
        visible: model.desc.visible.clone(),
        materials: model.desc.materials.iter().map(|row| row.iter().map(|m| resolve_material(&abs, m)).collect()).collect(),
        locators: locator::parse(&pmg)?,
    })
}

fn texture(vfs: &Vfs, tobj: &str) -> Result<CookedTexture> {
    let t = vfs.texture(tobj, 16384)?;
    Ok(if !t.format.is_bc() && !t.rg16.is_empty() { wts_cook::texture::rg16_as_it_is(&t) } else { wts_cook::texture::as_it_is(&t) })
}

/// A flat disc of radius 1 around the origin, facing +Z and -Z.
fn disc() -> CookedMesh {
    const N: usize = 16;
    let mut positions = vec![[0.0f32; 3]];
    for k in 0..N {
        let a = k as f32 / N as f32 * std::f32::consts::TAU;
        positions.push([a.cos(), a.sin(), 0.0]);
    }
    let normals = vec![[0.0, 0.0, 1.0]; N + 1];
    let uvs = vec![[0.5, 0.5]; N + 1];
    let mut indices = Vec::new();
    for k in 0..N as u32 {
        let (a, b) = (1 + k, 1 + (k + 1) % N as u32);
        indices.extend([0, a, b, 0, b, a]);
    }
    cook_mesh_ex(&[MeshInput { material: 0, part: 0, positions: &positions, normals: &normals, uvs: &uvs, indices: &indices }], &[])
}

/// One vehicle model to put in pool slots.
struct Choice {
    def: vehicles::VehicleDef,
    chassis: usize,
    /// (wheel locator position, rotation, model index, left side).
    wheels: Vec<(Vec3, Quat, usize, bool)>,
}

/// Reads the vehicles and the signals around `at`, puts them in the renderer
/// and starts the simulation. `at` is the player's start.
#[allow(clippy::too_many_arguments)]
pub(super) fn start(vfs: &Arc<Vfs>, defs: &Arc<WorldDefs>, jobs: &Jobs, graph: Arc<Graph>, renderer: &mut Renderer, map: &str, at: [f64; 3], spec: &TruckSpec, script: bool) -> Result<TrafficDraw> {
    let t0 = Instant::now();
    let signals = Arc::new(SignalSet::build(vfs, defs, jobs, map, [at[0], at[2]], SIGNAL_RADIUS)?);
    let t_signals = t0.elapsed().as_secs_f64();

    // ---- which vehicles: a spread over the car list, and the first trucks that have a chassis
    let cars = vehicles::load(vfs, "def/vehicle/traffic_storage_car.sii", false);
    let mut trucks = Vec::new();
    let (files, _) = vfs.list("def/vehicle");
    let mut truck_files: Vec<&String> = files.iter().filter(|f| f.starts_with("traffic_storage_truck") && f.ends_with(".sii")).collect();
    truck_files.sort();
    for f in truck_files {
        if let Some(d) = vehicles::load(vfs, &format!("def/vehicle/{f}"), true).into_iter().next() {
            trucks.push(d);
        }
    }
    if cars.is_empty() {
        bail!("def/vehicle/traffic_storage_car.sii: no vehicle with a chassis model");
    }
    let stride = (cars.len() / CAR_MODELS).max(1);
    let mut wanted: Vec<vehicles::VehicleDef> = cars.into_iter().step_by(stride).take(CAR_MODELS).collect();
    let car_count = wanted.len();
    let truck_stride = (trucks.len() / TRUCK_MODELS).max(1);
    wanted.extend(trucks.into_iter().step_by(truck_stride).take(TRUCK_MODELS));

    // ---- every model, cooked on the jobs
    let mut paths: Vec<String> = wanted.iter().flat_map(|d| std::iter::once(d.chassis.clone()).chain(d.front_wheel.clone()).chain(d.rear_wheels.iter().map(|w| w.1.clone()))).collect();
    paths.sort();
    paths.dedup();
    let cooked: Vec<Result<Cooked>> = jobs.map(&paths, 1, &|p| cook(vfs, p));
    let mut notes: Vec<String> = Vec::new();
    let mut model_at: HashMap<&str, usize> = HashMap::new();
    let mut models: Vec<&Cooked> = Vec::new();
    let mut meshes: Vec<SharedMesh> = Vec::new();
    for (path, c) in paths.iter().zip(&cooked) {
        match c {
            Ok(c) => {
                model_at.insert(path, models.len());
                models.push(c);
                meshes.push(SharedMesh { key: path_hash(&format!("/play/traffic/{path}")), data: c.mesh.clone() });
            }
            Err(e) => notes.push(format!("{path}: not loaded ({e:#})")),
        }
    }
    let lens_mesh = meshes.len() as u32;
    meshes.push(SharedMesh { key: path_hash("/play/traffic/lens disc"), data: Arc::new(disc()) });

    let mut choices: Vec<Choice> = Vec::new();
    for def in wanted {
        let Some(&chassis) = model_at.get(def.chassis.as_str()) else { continue };
        let mut wheels = Vec::new();
        for l in models[chassis].locators.iter().filter(|l| l.name.starts_with("wheel_")) {
            let front = l.name.starts_with("wheel_f_");
            // `wheel_r_2` and `wheel_r_3` are the second rear axle.
            let axle = l.name.rsplit('_').next().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0) / 2;
            let model = if front { def.front_wheel.as_deref() } else { def.rear_wheels.iter().rev().find(|w| w.0 <= axle).or(def.rear_wheels.first()).map(|w| w.1.as_str()) };
            if let Some(&m) = model.and_then(|m| model_at.get(m)) {
                wheels.push((Vec3::from_array(l.position), Quat::from_array(l.rotation).normalize(), m, l.position[0] < 0.0));
            }
        }
        if wheels.is_empty() {
            notes.push(format!("{}: no wheel placed (no wheel_* locator or no wheel model)", def.name));
        }
        choices.push(Choice { def, chassis, wheels });
    }
    let cars: Vec<usize> = (0..choices.len()).filter(|&i| !choices[i].def.truck).collect();
    let trucks: Vec<usize> = (0..choices.len()).filter(|&i| choices[i].def.truck).collect();
    if cars.is_empty() {
        bail!("no AI car model could be loaded");
    }

    // ---- materials: the world's reading of the file, the paint colour on paint effects
    let mut materials: Vec<SharedMaterial> = Vec::new();
    let mut material_at: HashMap<(String, [u32; 3]), u32> = HashMap::new();
    let mut texture_of: Vec<Option<String>> = Vec::new();
    let mut material = |path: &str, paint: [f32; 3]| -> u32 {
        let info = material_info(vfs, path);
        let painted = Material::load(vfs, path).map(|m| m.effect.contains("paint")).unwrap_or(false);
        let paint = if painted { paint } else { [1.0; 3] };
        let key = (path.to_string(), paint.map(f32::to_bits));
        if let Some(i) = material_at.get(&key) {
            return *i;
        }
        let tint = [info.tint[0] * paint[0], info.tint[1] * paint[1], info.tint[2] * paint[2]];
        materials.push(SharedMaterial { key: path_hash(&format!("{path}#traffic{paint:?}")), flags: info.flags, tint, texture: None, hidden: info.hidden, shading: Default::default() });
        texture_of.push(if info.hidden { None } else { info.texture });
        material_at.insert(key, materials.len() as u32 - 1);
        materials.len() as u32 - 1
    };

    // ---- the pool: every fifth slot a truck, the rest cars; a slot keeps its model and colour
    struct Placed {
        mesh: u32,
        draws: Vec<(u32, u32)>,
    }
    let mut placed: Vec<Placed> = Vec::new();
    let mut slots: Vec<Vec<PartInst>> = Vec::new();
    let mut kinds: Vec<Kind> = Vec::new();
    for slot in 0..MAX_VEHICLES {
        let which = if slot % 5 == 4 && !trucks.is_empty() { trucks[(slot / 5) % trucks.len()] } else { cars[slot % cars.len()] };
        let c = &choices[which];
        let paint = if c.def.colors.is_empty() { [1.0; 3] } else { c.def.colors[(slot * 7 + 3) % c.def.colors.len()] };
        let mut draws_of = |model: usize, variant: &str, look: &str| -> Vec<(u32, u32)> {
            let m = models[model];
            let v = m.variants.iter().position(|&t| t == wts_formats::token(variant)).unwrap_or(0);
            let l = m.looks.iter().position(|&t| t == wts_formats::token(look)).unwrap_or(0);
            let mut out = Vec::new();
            for (si, s) in m.mesh.submeshes.iter().enumerate() {
                let shown = m.visible.get(v).and_then(|r| r.get(s.part as usize)).copied().unwrap_or(true);
                if let (true, Some(path)) = (shown, m.materials.get(l).and_then(|r| r.get(s.material as usize)).filter(|p| !p.is_empty())) {
                    out.push((si as u32, material(path, paint)));
                }
            }
            out
        };
        let mut parts = Vec::new();
        parts.push(PartInst { instance: placed.len(), pos: Vec3::ZERO, basis: Mat3::IDENTITY, radius: 0.0 });
        placed.push(Placed { mesh: c.chassis as u32, draws: draws_of(c.chassis, &c.def.variant, &c.def.look) });
        for &(pos, rot, model, left) in &c.wheels {
            let mesh = &models[model].mesh;
            let radius = ((mesh.max[1] - mesh.min[1]) * 0.5).max(0.15);
            parts.push(PartInst { instance: placed.len(), pos, basis: Mat3::from_quat(rot), radius });
            placed.push(Placed { mesh: model as u32, draws: draws_of(model, if left { "left" } else { "right" }, "default") });
        }
        slots.push(parts);
        let body = &models[c.chassis].mesh;
        // Models look along -Z: the front bumper is the smallest z.
        kinds.push(Kind { front: (-body.min[2]).max(1.0), back: body.max[2].max(1.0), truck: c.def.truck, max_speed: (c.def.max_speed_kph / 3.6).max(8.0), accel: if c.def.truck { TRUCK_ACCEL } else { CAR_ACCEL } });
    }
    drop(material);

    // ---- the lamp materials and the lens pool
    let lamp_material = materials.len() as u32;
    for (k, color) in LENS_COLORS.iter().enumerate() {
        materials.push(SharedMaterial { key: path_hash(&format!("/play/traffic/lamp {k}")), flags: MAT_LAMP, tint: *color, texture: None, hidden: false, shading: Default::default() });
        texture_of.push(None);
    }
    let vehicle_instances = placed.len();
    let lens_first = [vehicle_instances, vehicle_instances + LENS_POOL, vehicle_instances + 2 * LENS_POOL];

    // ---- textures, read on the jobs
    let mut tobjs: Vec<String> = texture_of.iter().flatten().cloned().collect();
    tobjs.sort();
    tobjs.dedup();
    let loaded: Vec<Result<CookedTexture>> = jobs.map(&tobjs, 1, &|t| texture(vfs, t));
    let mut textures: HashMap<&str, SharedTexture> = HashMap::new();
    let mut texture_bytes = 0usize;
    for (path, t) in tobjs.iter().zip(loaded) {
        match t {
            Ok(t) => {
                texture_bytes += t.bytes();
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
    let draw_count: usize = placed.iter().map(|p| p.draws.len()).sum::<usize>() + 3 * LENS_POOL;
    let mut chunk = SharedChunk::new(meshes, materials, vehicle_instances + 3 * LENS_POOL, draw_count);
    let mut draws = 0usize;
    for p in &placed {
        let i = chunk.instance([0.0; 3], Mat3::IDENTITY.to_cols_array_2d());
        for &(submesh, material) in &p.draws {
            draws += usize::from(chunk.draw(p.mesh, submesh, i, material));
        }
    }
    for k in 0..3u32 {
        for _ in 0..LENS_POOL {
            let i = chunk.instance([0.0; 3], (Mat3::IDENTITY * 0.15).to_cols_array_2d());
            draws += usize::from(chunk.draw(lens_mesh, 0, i, lamp_material + k));
        }
    }
    renderer.add_movers(chunk)?;

    let models_text = choices.iter().map(|c| c.def.name.as_str()).collect::<Vec<_>>().join(", ");
    println!(
        "traffic: {} signals with {} lenses within {SIGNAL_RADIUS:.0} m (read in {t_signals:.2} s); {car_count} car and {} truck models ({models_text}), {mesh_count} meshes, {material_count} materials, {} textures ({:.0} MiB), {} vehicle instances, {draws} draws; read and cooked in {:.2} s",
        signals.signals.len(),
        signals.lenses.len(),
        trucks.len(),
        textures.len(),
        texture_bytes as f64 / 1048576.0,
        vehicle_instances,
        t0.elapsed().as_secs_f64()
    );
    for n in &notes {
        println!("traffic: {n}");
    }

    // The player's truck as traffic sees it: bumper to the end of the frame (no trailer yet).
    let (first, last) = spec.axles.iter().fold((0.0f32, 0.0f32), |(a, b), x| (a.min(x.z), b.max(x.z)));
    let sim = Sim::new(graph, signals.clone(), kinds, TARGET, vehicles::stop_rule_params(vfs));
    Ok(TrafficDraw {
        traffic: Traffic::new(sim),
        signals,
        incoming: Arc::new(Mutex::new(None)),
        reading: Arc::new(AtomicBool::new(false)),
        reads: 0,
        vfs: vfs.clone(),
        defs: defs.clone(),
        map: map.to_string(),
        slots,
        lens_first,
        lens_used: [0; 3],
        poses: [Pose::default(); MAX_VEHICLES],
        front: -first + 1.5,
        back: last + 1.5,
        player: DVec3::from_array(at),
        models: models_text,
        script,
        stage: 0,
        leader: 0,
        views: [None, None],
        pending: VecDeque::with_capacity(4),
        held_frames: 0,
        pictures: 0,
        seen_most: 0,
    })
}

impl TrafficDraw {
    /// Once per frame, before the picture: hands the player to the step job
    /// and places every vehicle and lit lens.
    pub(super) fn frame(&mut self, jobs: &Jobs, renderer: &mut Renderer, dt: f64, pos: DVec3, rot: Quat, speed: f32) {
        wts_trace::zone!("traffic frame");
        let fwd = rot * Vec3::NEG_Z;
        let h = Vec2::new(fwd.x, fwd.z).try_normalize().unwrap_or(Vec2::NEG_Y);
        self.player = pos;
        self.traffic.frame(jobs, dt, Player { position: pos.to_array(), forward: [h.x, h.y], speed, front: self.front, back: self.back }, &mut self.poses);

        let origin = (pos / ORIGIN_GRID).round() * ORIGIN_GRID;
        renderer.set_movers_origin(origin.to_array());
        let mut alive = 0u32;
        for (slot, pose) in self.slots.iter().zip(&self.poses) {
            if !pose.alive {
                for p in slot {
                    renderer.hide_mover(p.instance);
                }
                continue;
            }
            alive += 1;
            let f = Vec3::from_array(pose.forward).try_normalize().unwrap_or(Vec3::NEG_Z);
            let x = f.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
            let b = Mat3::from_cols(x, (-f).cross(x), -f);
            let at = (DVec3::from_array(pose.position) - origin).as_vec3();
            for p in slot {
                let basis = if p.radius > 0.0 { b * p.basis * Mat3::from_rotation_x(-pose.travelled / p.radius) } else { b };
                renderer.set_mover(p.instance, at + b * p.pos, basis);
            }
        }
        self.seen_most = self.seen_most.max(alive);

        // ---- a new set of signals, read by a job once the player nears the edge of this one
        if let Some(set) = self.incoming.lock().unwrap().take() {
            self.signals = Arc::new(set);
            self.traffic.set_signals(self.signals.clone());
            self.reads += 1;
        }
        let from_center = DVec2::new(pos.x - self.signals.center[0], pos.z - self.signals.center[1]).length();
        if from_center > SIGNAL_RADIUS - SIGNAL_MARGIN && !self.reading.swap(true, Ordering::AcqRel) {
            let (vfs, defs, map, out, reading, inner) = (self.vfs.clone(), self.defs.clone(), self.map.clone(), self.incoming.clone(), self.reading.clone(), jobs.clone());
            let center = [pos.x, pos.z];
            jobs.spawn_at(Priority::Background, "traffic signals", move || {
                match SignalSet::build(&vfs, &defs, &inner, &map, center, SIGNAL_RADIUS) {
                    Ok(set) => *out.lock().unwrap() = Some(set),
                    Err(e) => eprintln!("traffic: signals not read ({e:#})"),
                }
                reading.store(false, Ordering::Release);
            });
        }

        // ---- the lenses lit now
        let t = self.traffic.time();
        let mut used = [0usize; 3];
        for lens in &self.signals.lenses {
            let k = match lens.lamp {
                Lamp::Red => 0,
                Lamp::Yellow => 1,
                Lamp::Green => 2,
                Lamp::RedYellow => continue,
            };
            let p = DVec3::from_array(lens.position);
            if used[k] >= LENS_POOL || (p - pos).length_squared() > LENS_RANGE * LENS_RANGE || !self.signals.lamp(lens.signal, t).lights(lens.lamp) {
                continue;
            }
            let n = Vec3::from_array(lens.normal).try_normalize().unwrap_or(Vec3::Z);
            let x = Vec3::Y.cross(n).try_normalize().unwrap_or(Vec3::X);
            let r = lens.radius.clamp(0.04, 0.2);
            // 2 cm in front of the model's own lens, so the two do not fight for depth.
            renderer.set_mover(self.lens_first[k] + used[k], (p - origin).as_vec3() + n * 0.02, Mat3::from_cols(x * r, n.cross(x) * r, n * r));
            used[k] += 1;
        }
        for k in 0..3 {
            for i in used[k]..self.lens_used[k] {
                renderer.hide_mover(self.lens_first[k] + i);
            }
        }
        self.lens_used = used;

        if self.script {
            self.plan_pictures();
        }
    }

    /// Scripted runs: finds vehicles standing in a row at a red light and
    /// asks for a picture of them, of the signal head, and of both again once they drive.
    fn plan_pictures(&mut self) {
        let dir = |p: &Pose| Vec3::from_array(p.forward);
        match self.stage {
            0 => {
                let mut best = (0usize, 0usize);
                for (i, p) in self.poses.iter().enumerate().filter(|(_, p)| p.alive && p.held && p.speed < 0.3) {
                    let (at, f) = (DVec3::from_array(p.position), dir(p).as_dvec3());
                    let row = self.poses.iter().filter(|q| q.alive && q.speed < 0.5 && dir(q).dot(dir(p)) > 0.8).filter(|q| {
                        let d = DVec3::from_array(q.position) - at;
                        let along = d.dot(f);
                        (-45.0..=0.5).contains(&along) && (d - f * along).length() < 5.0
                    }).count();
                    if row > best.1 {
                        best = (i, row);
                    }
                }
                if best.1 < 3 {
                    return;
                }
                let p = self.poses[best.0];
                let (at, f) = (DVec3::from_array(p.position), dir(&p).as_dvec3());
                let right = f.cross(DVec3::Y).normalize_or_zero();
                // Behind and beside the row, looking along it to the signal.
                let eye = at - f * 30.0 + right * 5.5 + DVec3::Y * 5.0;
                let look = at + f * 12.0 + DVec3::Y * 2.0 - eye;
                let row_view = Camera { position: eye.to_array(), yaw: look.x.atan2(-look.z).to_degrees(), pitch: (-look.y).atan2(look.x.hypot(look.z)).to_degrees(), fov_y: 45.0, near: 0.1 };
                // The lit red lens that faces the row and is nearest ahead of it.
                let t = self.traffic.time();
                let head = self.signals.lenses.iter().filter(|l| l.lamp == Lamp::Red && self.signals.lamp(l.signal, t).lights(Lamp::Red)).filter(|l| Vec3::from_array(l.normal).as_dvec3().dot(f) < -0.5).map(|l| (l, DVec3::from_array(l.position) - at)).filter(|(_, d)| d.dot(f) > 0.0 && d.length() < 90.0).min_by(|a, b| a.1.length().total_cmp(&b.1.length()));
                let head_view = head.map(|(l, _)| {
                    let (c, n) = (DVec3::from_array(l.position), Vec3::from_array(l.normal).as_dvec3());
                    let eye = c + n * 9.0 - DVec3::Y * 1.2;
                    let look = c - DVec3::Y * 0.3 - eye;
                    Camera { position: eye.to_array(), yaw: look.x.atan2(-look.z).to_degrees(), pitch: (-look.y).atan2(look.x.hypot(look.z)).to_degrees(), fov_y: 30.0, near: 0.1 }
                });
                self.leader = best.0;
                self.views = [Some(row_view), head_view];
                self.pending.push_back((row_view, "traffic-red.png"));
                if let Some(v) = head_view {
                    self.pending.push_back((v, "traffic-red-head.png"));
                }
                println!("traffic: {} vehicles in a row at a red light at {:.1}, {:.1}, {:.1} (t {:.1} s)", best.1, p.position[0], p.position[1], p.position[2], t);
                self.stage = 1;
            }
            1 if self.pending.is_empty() => {
                let p = self.poses[self.leader];
                if !p.alive {
                    self.stage = 0;
                } else if !p.held && p.speed > 2.5 {
                    if let Some(v) = self.views[0] {
                        self.pending.push_back((v, "traffic-green.png"));
                    }
                    if let Some(v) = self.views[1] {
                        self.pending.push_back((v, "traffic-green-head.png"));
                    }
                    println!("traffic: the row drives on (t {:.1} s)", self.traffic.time());
                    self.stage = 2;
                }
            }
            _ => {}
        }
    }

    /// The camera of a picture that is due: used for the picture only, three
    /// frames in a row (the renderer's visibility comes from the frame before).
    pub(super) fn camera(&mut self) -> Option<Camera> {
        let (cam, _) = self.pending.front()?;
        self.held_frames += 1;
        Some(*cam)
    }

    /// After the frame's picture: the file name to save it under, if it is one of ours.
    pub(super) fn shot_due(&mut self) -> Option<&'static str> {
        if self.held_frames < 3 {
            return None;
        }
        self.held_frames = 0;
        self.pictures += 1;
        self.pending.pop_front().map(|(_, name)| name)
    }

    /// End of the run: the numbers, and the checks of a scripted run.
    pub(super) fn summary(&mut self, renderer: &mut Renderer, failures: &mut Vec<String>) {
        self.traffic.finish();
        renderer.remove_movers();
        let r = self.traffic.report();
        let s = r.stats;
        println!(
            "traffic: {} vehicles at the end, most {} at once (pool {MAX_VEHICLES}, wanted {TARGET}); spawned {}, taken out: far {}, lane end {}, stuck {}; most standing at a signal {}; smallest bumper gap {:.2} m; {} steps in {} jobs, {:.1} us per step, slowest job {} us; signals {} with {} lenses, read again {} times; lit lenses now red {} yellow {} green {}; pictures {}",
            s.alive, s.peak_alive, s.spawned, s.despawned_far, s.despawned_end, s.despawned_stuck, s.peak_at_red, s.min_gap, s.steps, r.jobs, r.step_us_mean, r.job_us_max, self.signals.signals.len(), self.signals.lenses.len(), self.reads, self.lens_used[0], self.lens_used[1], self.lens_used[2], self.pictures
        );
        println!("traffic: models {}", self.models);
        if self.script {
            if s.peak_alive == 0 {
                failures.push("traffic: no vehicle appeared".into());
            }
            if s.steps == 0 {
                failures.push("traffic: the step job never ran".into());
            }
            if s.min_gap < 0.0 {
                failures.push(format!("traffic: two vehicles overlapped ({:.2} m)", s.min_gap));
            }
        }
    }
}

use glam::DVec2;

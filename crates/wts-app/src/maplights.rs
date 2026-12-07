//! Street lamps and the map's other lights at night (docs/day-night.md).
//!
//! Where they are: a model's `.pmg` locators carry a hookup name, and the
//! `light_source` units under `/unit/hookup/` say what shines there (public
//! sources: ConverterPIX `pmg_locator_t` for the hookup, the SCS modding wiki
//! "Unit (sii) format" for the units; the unit keys are read from the
//! player's install at run time). Each loaded sector's models are looked up
//! once on a job; every frame the 64 lights nearest the camera go to the
//! renderer, which lights the picture with them while lamps are on.
//!
//! Read from the files: colour (as lumen or lux, hue, saturation), `range`,
//! `cut_range`, `inner_angle`, `outer_angle`, `type: point`. Ours: how
//! lumens map to scene units ([`LUMEN`], fitted to the stock 11:00 pm
//! picture), the falloff (in the shader) and the cone axis ([`AXIS`]).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use glam::{DVec3, Mat3, Quat, Vec3};
use wts_formats::defs::units;
use wts_formats::locator;
use wts_formats::vfs::Vfs;
use wts_jobs::{Jobs, Priority};
use wts_render::Renderer;
use wts_render::daylight::MapLight;

use crate::flares::{FlareDef, MapFlare};
use wts_render::gpu_types::MAX_LAMPS;
use wts_stream::SectorId;
use wts_world::{SECTOR_SIZE, SectorPackage, WorldLoader};

/// Scene light units per lux on the ground straight under a lamp (lumens over the cone's solid
/// angle, over the square of the cut range). With 0.15 the template street lamp of 6,500 lumens
/// in a 130 degree cone gets the strength measured for a street lamp in the stock 11:00 pm
/// frame (2.22 on its strongest channel; behaviour spec, night frame).
const LUMEN: f32 = 0.06;
/// The same for units set up in lux.
pub(crate) const LUX: f32 = 0.06;
/// The cone's axis in the locator's own frame.
const AXIS: Vec3 = Vec3::NEG_Z;
/// Lights farther than this from the camera are left out, metres.
const FAR: f32 = 400.0;

#[derive(Debug, Clone, Copy)]
struct LightDef {
    color: [f32; 3],
    ambient: [f32; 3],
    range: f32,
    cut: f32,
    cos_inner: f32,
    cos_outer: f32,
}

/// One flare of a model, in the model's frame.
struct ModelFlare {
    at: Vec3,
    dir: Vec3,
    def: Arc<FlareDef>,
}

/// What shines on a model.
#[derive(Default)]
struct ModelLamps {
    lights: Vec<ModelLight>,
    flares: Vec<ModelFlare>,
}

/// The light and flare units, by unit name.
#[derive(Default)]
struct Defs {
    lights: HashMap<String, LightDef>,
    flares: HashMap<String, Arc<FlareDef>>,
}

/// One light of a model, in the model's frame.
#[derive(Debug, Clone, Copy)]
struct ModelLight {
    at: Vec3,
    dir: Vec3,
    def: LightDef,
}

/// `(amount, hue in degrees, saturation in percent)` to linear rgb times the amount.
pub(crate) fn hue_sat(v: [f32; 3]) -> [f32; 3] {
    let (h, s) = (
        v[1].rem_euclid(360.0) / 60.0,
        (v[2] / 100.0).clamp(0.0, 1.0),
    );
    let f = |n: f32| {
        let k = (n + h).rem_euclid(6.0);
        let srgb = 1.0 - s * k.min(4.0 - k).clamp(0.0, 1.0);
        // 1.8, not 2.2: with it the stock lamp of hue 41, saturation 54 comes out in the colour
        // ratio measured in the stock night frame (1 : 0.72 : 0.26).
        srgb.powf(1.8) * v[0]
    };
    [f(5.0), f(3.0), f(1.0)]
}

pub(crate) fn floats3(s: &str) -> Option<[f32; 3]> {
    let v: Vec<f32> = s
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .split(',')
        .map(|x| x.trim().parse().ok())
        .collect::<Option<_>>()?;
    v.try_into().ok()
}

/// Every `light_source` and flare unit under `dir`. Vehicle lamps are crate::flares' own.
fn light_defs(vfs: &Vfs, dir: &str, out: &mut Defs) {
    if dir.ends_with("/vehicle") {
        return;
    }
    let (files, dirs) = vfs.list(dir);
    for d in dirs {
        light_defs(vfs, &format!("{dir}/{d}"), out);
    }
    for f in files.iter().filter(|f| f.ends_with(".sii")) {
        let all = units(vfs, &format!("{dir}/{f}"));
        for u in &all {
            if let Some(d) = crate::flares::def_of(vfs, u) {
                out.flares.insert(u.name.clone(), Arc::new(d));
            }
        }
        for u in all.iter().filter(|u| u.kind == "light_source") {
            let one = |k: &str| u.get(k).and_then(|s| s.trim().parse::<f32>().ok());
            let Some(range) = one("range").filter(|r| *r > 0.0) else {
                continue;
            };
            let point =
                u.get("type").is_some_and(|t| t.trim() == "point") || one("outer_angle").is_none();
            let outer = one("outer_angle").unwrap_or(360.0).clamp(1.0, 360.0);
            let inner = one("inner_angle").unwrap_or(0.0).clamp(0.0, outer);
            let lux = u.get("setup").is_some_and(|s| s.contains("lux"));
            // Lumens spread over the cone (or the whole sphere) give the strength towards any
            // one direction; lux is taken as the light arriving anywhere inside the range.
            let sphere = 4.0 * std::f32::consts::PI;
            let solid = if point {
                sphere
            } else {
                2.0 * std::f32::consts::PI * (1.0 - (outer.to_radians() * 0.5).cos()).max(0.05)
            };
            let cut = one("cut_range").unwrap_or(range / 3.0).clamp(0.5, range);
            let (kd, ka) = if lux {
                (LUX, LUX)
            } else {
                (LUMEN / (solid * cut * cut), LUMEN / (sphere * cut * cut))
            };
            let color = u
                .get("diffuse_color")
                .and_then(floats3)
                .map_or([0.0; 3], |c| hue_sat(c).map(|v| v * kd));
            let ambient = u
                .get("ambient_color")
                .and_then(floats3)
                .map_or([0.0; 3], |c| hue_sat(c).map(|v| v * ka));
            let cos = |deg: f32| (deg.to_radians() * 0.5).cos();
            out.lights.insert(
                u.name.clone(),
                LightDef {
                    color,
                    ambient,
                    range,
                    cut,
                    cos_inner: cos(inner),
                    cos_outer: if point { -2.0 } else { cos(outer) },
                },
            );
        }
    }
}

/// The light a hookup names. A street lamp names a template and its own height
/// (`template.light.lamp.n.normal.fadelong.deg130#height:7;target:7`): the template is
/// written for a lamp as high as its `cut_range`, and we scale it to the lamp's height so
/// the ground under it is lit the same (both ranges by the ratio). The
/// scaling is our reading of the plain `light.y.3m` .. `light.y.25m` series, which follows it.
fn light_of(defs: &HashMap<String, LightDef>, hookup: &str) -> Option<LightDef> {
    let (name, params) = hookup.split_once('#').unwrap_or((hookup, ""));
    let mut def = *defs.get(name)?;
    let param = |key: &str| {
        params.split(';').find_map(|p| {
            p.trim()
                .strip_prefix(key)?
                .strip_prefix(':')?
                .trim()
                .parse::<f32>()
                .ok()
        })
    };
    if let Some(h) = param("target").or(param("height")).filter(|h| *h > 0.1) {
        let s = h / def.cut;
        def.range *= s;
        def.cut *= s;
    }
    Some(def)
}

/// One sector's lights and flares.
type Lamps = (Vec<MapLight>, Vec<MapFlare>);

struct Shared {
    vfs: Arc<Vfs>,
    defs: OnceLock<Defs>,
    models: Mutex<HashMap<String, Arc<ModelLamps>>>,
    done: Mutex<Vec<(SectorId, Lamps)>>,
    log: bool,
}

impl Shared {
    fn model(&self, pmd: &str) -> Arc<ModelLamps> {
        if let Some(m) = self.models.lock().unwrap().get(pmd) {
            return m.clone();
        }
        let defs = self.defs.get_or_init(|| {
            let mut d = Defs::default();
            light_defs(&self.vfs, "unit/hookup", &mut d);
            if self.log {
                eprintln!(
                    "map lights: {} light_source units, {} flare units",
                    d.lights.len(),
                    d.flares.len()
                );
            }
            d
        });
        let pmg = format!(
            "{}.pmg",
            pmd.trim_start_matches('/').trim_end_matches(".pmd")
        );
        let mut out = ModelLamps::default();
        if let Ok(bytes) = self.vfs.read(&pmg)
            && let (Ok(locs), Ok(hooks)) = (locator::parse(&bytes), locator::hookups(&bytes))
        {
            for (l, h) in locs.iter().zip(&hooks) {
                let Some(h) = h else { continue };
                let def = light_of(&defs.lights, h);
                let flare = defs.flares.get(h.split('#').next().unwrap_or(h));
                let dir = Quat::from_array(l.rotation).normalize() * AXIS;
                if let Some(f) = flare {
                    out.flares.push(ModelFlare {
                        at: Vec3::from(l.position),
                        dir,
                        def: f.clone(),
                    });
                }
                if self.log {
                    eprintln!(
                        "map lights: {pmd} locator {} hookup {h} at {:?} rot {:?}{}",
                        l.name,
                        l.position,
                        l.rotation,
                        match (def.is_some(), flare.is_some()) {
                            (true, true) => " (light, flare)",
                            (true, false) => "",
                            (false, true) => " (flare)",
                            (false, false) => " (not a light)",
                        }
                    );
                }
                if let Some(def) = def {
                    out.lights.push(ModelLight {
                        at: Vec3::from(l.position),
                        dir,
                        def,
                    });
                }
            }
        }
        let out = Arc::new(out);
        self.models
            .lock()
            .unwrap()
            .insert(pmd.to_string(), out.clone());
        out
    }

    /// The lights and flares of one sector, in the world frame.
    fn sector(&self, pkg: &SectorPackage) -> Lamps {
        let mut seen = HashSet::new();
        let (mut out, mut flares) = (Vec::new(), Vec::new());
        for d in &pkg.draws {
            let Some(pmd) = pkg.models.get(d.mesh as usize) else {
                continue;
            };
            if !seen.insert((d.mesh, d.instance)) {
                continue;
            }
            let lamps = self.model(pmd);
            let Some(inst) = pkg
                .instances
                .get(d.instance as usize)
                .filter(|_| !lamps.lights.is_empty() || !lamps.flares.is_empty())
            else {
                continue;
            };
            let (origin, basis) = (pkg.world(inst), Mat3::from_cols_array_2d(&inst.basis));
            for f in &lamps.flares {
                flares.push(MapFlare {
                    position: (origin + (basis * f.at).as_dvec3()).to_array(),
                    dir: (basis * f.dir).try_normalize().unwrap_or(Vec3::NEG_Y),
                    def: f.def.clone(),
                });
            }
            for l in &lamps.lights {
                out.push(MapLight {
                    position: (origin + (basis * l.at).as_dvec3()).to_array(),
                    dir: (basis * l.dir).try_normalize().unwrap_or(Vec3::NEG_Y),
                    color: l.def.color,
                    ambient: l.def.ambient,
                    range: l.def.range,
                    cut: l.def.cut,
                    cos_inner: l.def.cos_inner,
                    cos_outer: l.def.cos_outer,
                });
            }
        }
        if self.log {
            eprintln!(
                "map lights: sector {} {}: {} lights, {} flares",
                pkg.id.x,
                pkg.id.z,
                out.len(),
                flares.len()
            );
        }
        (out, flares)
    }
}

/// The lights of the sectors around the camera and the pick sent to the renderer.
pub struct MapLights {
    shared: Option<Arc<Shared>>,
    sectors: HashMap<SectorId, Lamps>,
    /// The flares within reach of the last pick's place.
    flares: Vec<MapFlare>,
    pending: Vec<SectorId>,
    near: Vec<(f32, MapLight)>,
    out: Vec<MapLight>,
    last: Option<DVec3>,
    sent: bool,
}

impl MapLights {
    pub fn new() -> Self {
        MapLights {
            shared: None,
            sectors: HashMap::new(),
            flares: Vec::with_capacity(2048),
            pending: Vec::new(),
            near: Vec::with_capacity(4096),
            out: Vec::with_capacity(MAX_LAMPS),
            last: None,
            sent: false,
        }
    }

    /// The map's flares near the place of the last `frame` (crate::flares draws them).
    pub fn flares(&self) -> &[MapFlare] {
        &self.flares
    }

    /// Once per frame. `on` is whether lamps are lit; while they are not the renderer holds
    /// no lights. The sectors are read by day too: a signal's flare shows at any hour.
    pub fn frame(
        &mut self,
        on: bool,
        vfs: &Arc<Vfs>,
        loader: &WorldLoader,
        jobs: &Jobs,
        r: &mut Renderer,
        at: DVec3,
    ) {
        if !on && std::mem::take(&mut self.sent) {
            r.set_map_lights(&[]);
            self.last = None;
        }
        let shared = self.shared.get_or_insert_with(|| {
            Arc::new(Shared {
                vfs: vfs.clone(),
                defs: OnceLock::new(),
                models: Mutex::default(),
                done: Mutex::default(),
                log: std::env::var_os("OTS_LAMPS_LOG").is_some(),
            })
        });
        let here = SectorId::new(
            (at.x / SECTOR_SIZE).floor() as i32,
            (at.z / SECTOR_SIZE).floor() as i32,
        );
        let mut changed = false;
        for (dx, dz) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
            let id = SectorId::new(here.x + dx, here.z + dz);
            if self.sectors.contains_key(&id) || self.pending.contains(&id) {
                continue;
            }
            let Some(pkg) = loader.package(id) else {
                continue;
            };
            self.pending.push(id);
            let (pkg, sh) = (pkg.clone(), shared.clone());
            jobs.spawn_at(Priority::Streaming, "map lights", move || {
                let lights = sh.sector(&pkg);
                sh.done.lock().unwrap().push((id, lights));
            });
        }
        if let Ok(mut done) = shared.done.try_lock() {
            for (id, lights) in done.drain(..) {
                self.pending.retain(|p| *p != id);
                self.sectors.insert(id, lights);
                changed = true;
            }
        }
        let before = self.sectors.len();
        // By day there are no lights to pick, and `sent` stays false.
        self.sectors
            .retain(|id, _| (id.x - here.x).abs() <= 2 && (id.z - here.z).abs() <= 2);
        changed |= self.sectors.len() != before;
        if !changed && self.last.is_some_and(|l| l.distance_squared(at) < 4.0) {
            return;
        }
        self.last = Some(at);
        self.flares.clear();
        for f in self.sectors.values().flat_map(|s| &s.1) {
            // 8 m more than a flare's reach: the pick is made again every 2 m of travel, and the camera sits behind the truck.
            if DVec3::from(f.position).distance_squared(at) < 560.0 * 560.0
                && self.flares.len() < self.flares.capacity()
            {
                self.flares.push(f.clone());
            }
        }
        if !on {
            return;
        }
        self.near.clear();
        for l in self.sectors.values().flat_map(|s| &s.0) {
            let d = DVec3::from(l.position).distance(at) as f32;
            if d < FAR && self.near.len() < self.near.capacity() {
                self.near.push((d, *l));
            }
        }
        self.near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        // Lights fade out over the last fifth of the distance to the first one left out, so
        // none pops as the pick changes.
        let edge = self.near.get(MAX_LAMPS).map_or(FAR, |l| l.0).max(1.0);
        self.out.clear();
        for (d, l) in self.near.iter().take(MAX_LAMPS) {
            let w = ((edge - d) / (0.2 * edge)).clamp(0.0, 1.0);
            self.out.push(MapLight {
                color: l.color.map(|v| v * w),
                ambient: l.ambient.map(|v| v * w),
                ..*l
            });
        }
        if shared.log && changed {
            for (d, l) in self.near.iter().take(8) {
                eprintln!(
                    "map lights: near {d:.1} m, {:.1} m up, range {:.1} cut {:.1} colour {:.3?} dir {:.2?} cos {:.2}",
                    l.position[1] - at.y,
                    l.range,
                    l.cut,
                    l.color,
                    l.dir,
                    l.cos_outer
                );
            }
            eprintln!(
                "map lights: {} within {FAR} m, pick ends at {edge:.0} m",
                self.near.len()
            );
        }
        r.set_map_lights(&self.out);
        self.sent = true;
    }
}

/// Census hook (census.rs, docs/census.md): where the lights of a sector's models are, no renderer needed.
pub(crate) struct LightCounter(Shared);

impl LightCounter {
    pub(crate) fn new(vfs: Arc<Vfs>) -> Self {
        LightCounter(Shared {
            vfs,
            defs: OnceLock::new(),
            models: Mutex::new(HashMap::new()),
            done: Mutex::new(Vec::new()),
            log: false,
        })
    }

    /// World positions of the lights (flares not counted) the sector's models carry.
    pub(crate) fn positions(&self, pkg: &SectorPackage) -> Vec<[f64; 3]> {
        self.0.sector(pkg).0.iter().map(|l| l.position).collect()
    }
}

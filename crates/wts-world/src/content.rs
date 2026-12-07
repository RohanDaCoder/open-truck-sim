//! World content beyond roads, prefabs, models and signs: hookups, movers, walkers, animated models.
//!
//! Sources: the SCS modding wiki's map format pages and TruckLib (`Hookup`, `Mover`, `Walker`,
//! `AnimatedModel` item classes) for the item fields; the game's own unit files for what a name means.

use wts_formats::map::items::ItemData;

/// One line of what an item of a kind the build does not print in detail refers to (for `ots probe near`).
pub fn describe(d: &ItemData) -> String {
    match d {
        ItemData::Hookup(h) => format!(" hookup {}", h.name.to_string_lossy()),
        ItemData::Mover(m) => format!(
            " model {} look {} variant {} speed {} count {} nodes {} tags {:?}",
            m.model,
            m.look,
            m.variant,
            m.speed,
            m.count,
            m.node_uids.len(),
            m.tags.iter().map(ToString::to_string).collect::<Vec<_>>()
        ),
        ItemData::Walker(w) => format!(
            " prefix {} speed {} count {} nodes {}",
            w.name_prefix,
            w.speed,
            w.count,
            w.node_uids.len()
        ),
        ItemData::AnimatedModel(a) => format!(
            " model {} tags {:?}",
            a.model,
            a.tags.iter().map(ToString::to_string).collect::<Vec<_>>()
        ),
        ItemData::Hinge(h) => format!(" model {} look {}", h.model, h.look),
        ItemData::Company(c) => format!(
            " company {} city {} spawn nodes {} flags {:x?}",
            c.company,
            c.city,
            c.spawn_node_uids.len(),
            c.spawn_node_flags
        ),
        ItemData::Gate(g) => format!(" model {}", g.model),
        ItemData::TrafficArea(t) => format!(
            " rule {} range {} tags {:?}",
            t.rule,
            t.range,
            t.tags.iter().map(ToString::to_string).collect::<Vec<_>>()
        ),
        ItemData::Trajectory(t) => format!(
            " nodes {} access {} tags {:?}",
            t.node_uids.len(),
            t.access_rule,
            t.tags.iter().map(ToString::to_string).collect::<Vec<_>>()
        ),
        ItemData::Cutscene(c) => format!(
            " tags {:?} actions {:?}",
            c.tags.iter().map(ToString::to_string).collect::<Vec<_>>(),
            c.actions
                .iter()
                .filter_map(|a| a.params.as_ref())
                .map(|(n, p)| format!(
                    "{n:?} {:?} targets {:?} range {} flags {:#x}",
                    p.strings
                        .iter()
                        .map(|s| s.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                    p.target_tags
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>(),
                    p.target_range,
                    p.flags
                ))
                .collect::<Vec<_>>()
        ),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------------------------------------
// Placement: what stands at a hookup.
//
// Two places name a hookup:
// - a `Hookup` map item (one node; its name is a unit under `/unit/hookup/`), and
// - a locator of a placed model (`pmg_locator_t` hookup string, ConverterPIX `structs/pmg_0x15.h`).
// The unit's class says what stands there (SCS modding wiki, "Documentation/Engine/Units"):
// - `lod_model_hookup`: a model (`model[]`, first entry is the near one; `model_look[]`),
// - `parked_vehicle`: an AI vehicle picked by tags (`allowed_vehicle[]: "<type> <tag> !<tag>"`),
//   shown when one of its `condition_data[]` lines holds (`/def/condition_data.sii`).
// AI vehicles: `def/vehicle/traffic_storage_<type>*.sii` (`traffic_vehicle`, `vehicle_accessory`,
// `vehicle_wheel_accessory`, `accessory_chassis_data`), the layout `wts-traffic` also reads.
// A `Mover` item with one node and speed 0 is a standing figure (`def/world/mover*.sii`,
// `mover_model`: `model_desc`); it is placed in the pose its mesh is stored in.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use glam::{DVec3, Mat3, Quat, Vec3};
use wts_formats::defs::units;
use wts_formats::vfs::Vfs;

use wts_formats::defs::WorldDefs;
use wts_formats::map::Node;
use wts_formats::map::files::Sector;
use wts_formats::map::kdop::node_position;

use crate::build::{Instance, ModelWant, Region, basis, dquat};
use crate::map::Loaded;

/// The hour the static world is dressed for, in minutes (the parity pictures are taken at 1 pm).
/// Parked vehicles depend on the hour in stock; a sector here is built once and cached.
const DRESS_MINUTE: f32 = 13.0 * 60.0;

/// `Hookup` item flags that name its local area. Read off the stock map at six spots (a house street
/// has 0x100, shop car parks 0x200, a rail yard 0x1000, port and depot lots 0x2000): not confirmed
/// by a public source.
const AREAS: [(u32, &str); 4] = [
    (0x100, "residential"),
    (0x200, "commercial"),
    (0x1000, "industrial"),
    (0x2000, "company"),
];

#[derive(Clone, Debug)]
struct Vehicle {
    tags: Vec<String>,
    chassis: String,
    variant: String,
    look: String,
    front_wheel: Option<String>,
    rear_wheels: Vec<(usize, String)>,
    colors: Vec<[u8; 3]>,
}

#[derive(Debug)]
enum Hook {
    Model {
        model: String,
        looks: Vec<String>,
    },
    Parked {
        allowed: Vec<String>,
        conditions: Vec<String>,
    },
    /// A parked trailer: the trailers it may be (none: any semi trailer), whether the locator is the
    /// trailer's rear end (else its middle), and the chance it stands there by day.
    Trailer {
        allowed: Vec<String>,
        rear_align: bool,
        day: f32,
    },
    /// A scene (`/map/scenes/prefab/*.sbd`) set down at the hookup: the cutscene tags it names.
    Scene {
        names: Vec<String>,
    },
    /// A class this file does not place; the name is kept for the counts.
    Other(&'static str),
}

enum Cond {
    Time(Vec<(f32, f32)>),
    Not(String),
    Area(Vec<String>),
    Prob(f32),
}

/// One hookup locator of a model.
struct Loc {
    position: Vec3,
    rotation: Quat,
    part: usize,
    hook: String,
}

#[derive(Default)]
struct ModelHooks {
    locs: Vec<Loc>,
    part_names: Vec<u64>,
    variants: Vec<u64>,
    visible: Vec<Vec<bool>>,
    /// Wheel locators (name, position, rotation), for a vehicle chassis.
    wheels: Vec<(String, Vec3, Quat)>,
    /// Bones of the model. More than one: its parts hang on an animated skeleton, which the static
    /// world draw does not pose.
    bones: usize,
    /// Materials whose effect paints the body (`paint` in the effect name).
    paint: Vec<String>,
}

/// One model of a scene, placed relative to the scene's cutscene item.
struct ScenePiece {
    pmd: String,
    look: u64,
    variant: u64,
    parts: Vec<u64>,
    at: Vec3,
    basis: Mat3,
}

/// Every prefab scene, by tag. `/map/scenes/prefab/<name>.sbd` (layout read from the files themselves,
/// with the item and node records of a map sector, `rw-scsmap`): the 16-byte map file header, a
/// bounding volume (52 bytes), the node count, the item count, the items, then the nodes (56 bytes
/// each, no count) and 12 closing bytes. One `CameraPoint` item carries the scene's tag and marks
/// its origin; a `cutscene_instance` hookup names the tag and the models keep their place relative
/// to that item.
fn read_scenes(vfs: &Vfs, defs: &WorldDefs) -> HashMap<String, Arc<Vec<ScenePiece>>> {
    wts_trace::zone!("world content scenes");
    let debug = std::env::var_os("WTS_CONTENT_DEBUG").is_some();
    let mut out = HashMap::new();
    let (files, _) = vfs.list("map/scenes/prefab");
    for f in files.iter().filter(|f| f.ends_with(".sbd")) {
        let Ok(bytes) = vfs.read(&format!("map/scenes/prefab/{f}")) else {
            continue;
        };
        // Rebuilt in the order of a sector file: header, item count, items, node count, nodes, and an
        // empty list of hidden items.
        let nodes_len = bytes.get(68..72).map_or(usize::MAX, |n| {
            u32::from_le_bytes(n.try_into().unwrap()) as usize * 56
        });
        if bytes.len() < nodes_len.saturating_add(72 + 4 + 12) {
            continue;
        }
        let nodes_at = bytes.len() - 12 - nodes_len;
        let bytes = [
            &bytes[..16],
            &bytes[72..nodes_at],
            &bytes[68..72],
            &bytes[nodes_at..bytes.len() - 12],
            &[0u8; 4][..],
        ]
        .concat();
        let sector = match Sector::parse(&bytes) {
            Ok(s) => s,
            Err(e) => {
                if debug {
                    eprintln!("scene {f}: {e}");
                }
                continue;
            }
        };
        let (mut items, mut nodes) = (sector.items, sector.nodes);
        let mut i = 0;
        while i < items.len() {
            if let ItemData::Compound(c) = &mut items[i].data {
                let (a, b) = (std::mem::take(&mut c.items), std::mem::take(&mut c.nodes));
                items.extend(a);
                nodes.extend(b);
            }
            i += 1;
        }
        let nodes: HashMap<u64, &Node> = nodes.iter().map(|n| (n.uid, n)).collect();
        if debug {
            let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
            for it in &items {
                *kinds.entry(it.data.name()).or_default() += 1;
            }
            let tags: Vec<String> = items
                .iter()
                .filter_map(|it| {
                    if let ItemData::CameraPoint(c) = &it.data {
                        Some(
                            c.tags
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                                .join(" "),
                        )
                    } else {
                        None
                    }
                })
                .collect();
            eprintln!("scene {f}: {kinds:?} tags {tags:?}");
        }
        for it in &items {
            let ItemData::CameraPoint(c) = &it.data else {
                continue;
            };
            let Some(anchor) = nodes.get(&c.node_uid) else {
                continue;
            };
            let (origin, back) = (
                DVec3::from(node_position(anchor)),
                dquat(anchor.rotation).inverse(),
            );
            let mut pieces = Vec::new();
            for it in &items {
                let ItemData::Model(m) = &it.data else {
                    continue;
                };
                let Some(node) = nodes.get(&m.node_uid) else {
                    continue;
                };
                let Some(lods) = defs.model_lods(&m.model.to_string()) else {
                    continue;
                };
                let s = Vec3::new(m.scale.x, m.scale.y, m.scale.z);
                let s = if s.is_finite() && s.length_squared() > 1e-6 {
                    s
                } else {
                    Vec3::ONE
                };
                pieces.push(ScenePiece {
                    pmd: lods[0].1.clone(),
                    look: m.look.0,
                    variant: m.variant.0,
                    parts: m.additional_parts.iter().map(|t| t.0).collect(),
                    at: (back * (DVec3::from(node_position(node)) - origin)).as_vec3(),
                    basis: Mat3::from_quat((back * dquat(node.rotation)).as_quat())
                        * Mat3::from_diagonal(s),
                });
            }
            if std::env::var("WTS_SCENE_LIST").is_ok_and(|k| f.contains(&k)) {
                for p in &pieces {
                    eprintln!(
                        "piece {f}: {} look {} variant {} at {:.1?}",
                        p.pmd, p.look, p.variant, p.at
                    );
                }
            }
            let pieces = Arc::new(pieces);
            out.insert(f.trim_end_matches(".sbd").to_string(), pieces);
        }
    }
    out
}
struct Registry {
    hooks: HashMap<String, Hook>,
    conds: HashMap<String, Cond>,
    movers: HashMap<String, String>,
    /// Standing people: groups, bodies and clips (`wts_cook::posed`).
    people: wts_cook::posed::People,
    types: Mutex<HashMap<String, Arc<Vec<Vehicle>>>>,
    /// Front and rear end (least and greatest z) of a vehicle body, by model.
    ends: Mutex<HashMap<String, Option<(f32, f32)>>>,
    /// The models of each scene, by cutscene tag. Read on first use.
    scenes: OnceLock<HashMap<String, Arc<Vec<ScenePiece>>>>,
    models: Mutex<HashMap<String, Arc<ModelHooks>>>,
}

fn clean(v: &str) -> String {
    v.trim()
        .trim_matches('"')
        .trim_start_matches('/')
        .to_string()
}

fn short(name: &str) -> &str {
    name.trim()
}

impl Registry {
    fn load(vfs: &Vfs) -> Self {
        wts_trace::zone!("world content defs");
        let mut hooks = HashMap::new();
        // Every unit file under `/unit/hookup/`, sub-folders too (`lod_model.*` machines live in `model/`).
        let mut paths = Vec::new();
        let mut dirs = vec!["unit/hookup".to_string()];
        while let Some(d) = dirs.pop() {
            let (files, subs) = vfs.list(&d);
            paths.extend(
                files
                    .iter()
                    .filter(|f| f.ends_with(".sii"))
                    .map(|f| format!("{d}/{f}")),
            );
            dirs.extend(subs.iter().map(|s| format!("{d}/{}", s.trim_matches('/'))));
        }
        paths.sort();
        for f in &paths {
            for u in units(vfs, f) {
                let hook = match u.kind.as_str() {
                    "lod_model_hookup" => {
                        match u.all("model").map(clean).find(|m| m.ends_with(".pmd")) {
                            Some(model) => Hook::Model {
                                model,
                                looks: u
                                    .all("model_look")
                                    .map(|l| l.trim().trim_matches('"').to_ascii_lowercase())
                                    .collect(),
                            },
                            None => continue,
                        }
                    }
                    "parked_vehicle" => Hook::Parked {
                        allowed: u
                            .all("allowed_vehicle")
                            .map(|s| s.trim().trim_matches('"').to_string())
                            .collect(),
                        conditions: u
                            .all("condition_data")
                            .map(|s| s.trim().trim_matches('"').to_string())
                            .collect(),
                    },
                    "parked_trailer" => Hook::Trailer {
                        allowed: u
                            .all("allowed_trailer")
                            .map(|s| s.trim().trim_matches('"').to_string())
                            .filter(|s| s.starts_with("traffic."))
                            .collect(),
                        rear_align: u.get("rear_align").is_some_and(|v| v.trim() == "true"),
                        day: u
                            .get("probability_day")
                            .and_then(|v| v.trim().parse().ok())
                            .unwrap_or(1.0),
                    },
                    "mover_hookup" => Hook::Other("mover_hookup"),
                    "passenger_hookup" => Hook::Other("passenger_hookup"),
                    // The scene file carries the unit name: `cutscene.instance.wy.railroad.construction` is
                    // `/map/scenes/prefab/wy_railroad_construction.sbd` (read off the two listings).
                    "cutscene_instance" => Hook::Scene {
                        names: u
                            .name
                            .strip_prefix("cutscene.instance.")
                            .map(|n| n.replace('.', "_"))
                            .into_iter()
                            .collect(),
                    },
                    "cutscene_hookup" => Hook::Other("cutscene"),
                    "animated_gate" | "garage_door" | "tollgate" => Hook::Other("animated"),
                    "particle_gen" | "model_particle" | "cargo_particle_hookup" => {
                        Hook::Other("particles")
                    }
                    _ => continue,
                };
                hooks.insert(short(&u.name).to_string(), hook);
            }
        }
        let mut conds = HashMap::new();
        for u in units(vfs, "def/condition_data.sii") {
            let c = match u.kind.as_str() {
                "condition_data_time" => Cond::Time(
                    u.all("interval")
                        .filter_map(|s| {
                            let f: Vec<f32> = s
                                .trim()
                                .trim_start_matches('(')
                                .trim_end_matches(')')
                                .split(',')
                                .filter_map(|x| x.trim().parse().ok())
                                .collect();
                            (f.len() == 2).then(|| (f[0], f[1]))
                        })
                        .collect(),
                ),
                "condition_data_operator_not" => {
                    Cond::Not(u.get("operand").unwrap_or("").trim().to_string())
                }
                "condition_data_area" => {
                    Cond::Area(u.all("local_area").map(|s| s.trim().to_string()).collect())
                }
                "condition_data_probability" => Cond::Prob(
                    u.get("probability")
                        .and_then(|p| p.trim().parse().ok())
                        .unwrap_or(0.0),
                ),
                _ => continue,
            };
            conds.insert(short(&u.name).to_string(), c);
        }
        let mut movers = HashMap::new();
        let (files, _) = vfs.list("def/world");
        for f in files
            .iter()
            .filter(|f| f.starts_with("mover.") && f.ends_with(".sii"))
        {
            for u in units(vfs, &format!("def/world/{f}")) {
                if let (true, Some(m)) = (u.kind == "mover_model", u.get("model_desc").map(clean)) {
                    movers.insert(u.short_name().to_string(), m);
                }
            }
        }
        Self {
            hooks,
            conds,
            movers,
            people: wts_cook::posed::People::load(vfs),
            types: Mutex::default(),
            ends: Mutex::default(),
            scenes: OnceLock::new(),
            models: Mutex::default(),
        }
    }

    /// Every vehicle of one type (`car`, `truck_light`): all `def/vehicle/traffic_storage_<type>*.sii`.
    fn vehicles(&self, vfs: &Vfs, kind: &str) -> Arc<Vec<Vehicle>> {
        if let Some(v) = self.types.lock().unwrap().get(kind) {
            return v.clone();
        }
        let mut out = Vec::new();
        let (files, _) = vfs.list("def/vehicle");
        let mut files: Vec<&String> = files
            .iter()
            .filter(|f| {
                f.strip_prefix("traffic_storage_")
                    .and_then(|r| r.strip_suffix(".sii"))
                    .is_some_and(|r| {
                        kind == TRAILERS
                            && r.starts_with("trailer")
                            && !r.contains("train")
                            && !r.contains("tram")
                            || kind == ALL_TYPES && !r.starts_with("trailer")
                            || r.split('.').next() == Some(kind)
                    })
            })
            .collect();
        files.sort();
        for f in files {
            let all = units(vfs, &format!("def/vehicle/{f}"));
            for v in all
                .iter()
                .filter(|u| u.kind == "traffic_vehicle" || u.kind == "traffic_trailer")
            {
                let mut def = Vehicle {
                    tags: v.all("tags").map(|t| t.trim().to_string()).collect(),
                    chassis: String::new(),
                    variant: "default".into(),
                    look: "default".into(),
                    front_wheel: None,
                    rear_wheels: Vec::new(),
                    colors: Vec::new(),
                };
                def.tags.push(format!("file:{f}"));
                def.tags.push(v.name.trim().to_string());
                for c in v.all("color") {
                    let f: Vec<f32> = c
                        .trim()
                        .trim_start_matches('(')
                        .trim_end_matches(')')
                        .split(',')
                        .filter_map(|x| x.trim().parse().ok())
                        .collect();
                    if f.len() == 3 {
                        // The file's colours are linear; a tint is sRGB.
                        def.colors
                            .push([f[0], f[1], f[2]].map(|x| {
                                (x.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8
                            }));
                    }
                }
                for name in v.all("accessories") {
                    let name = name.trim();
                    let Some(acc) = all.iter().find(|u| u.name == name) else {
                        continue;
                    };
                    let Some(path) = acc.get("data_path").map(clean) else {
                        continue;
                    };
                    let Some(data) = units(vfs, &path)
                        .into_iter()
                        .find(|u| u.kind.starts_with("accessory_"))
                    else {
                        continue;
                    };
                    let Some(model) = data.get("model").map(clean).filter(|m| !m.is_empty()) else {
                        continue;
                    };
                    match (acc.kind.as_str(), data.kind.as_str()) {
                        ("vehicle_accessory", "accessory_chassis_data") => {
                            def.chassis = model;
                            def.variant = data.get("variant").map_or("default".into(), clean);
                            def.look = data.get("look").map_or("default".into(), clean);
                        }
                        ("vehicle_wheel_accessory", _) => {
                            let offset = acc
                                .get("offset")
                                .and_then(|o| o.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            if name.rsplit('.').next().is_some_and(|n| n.starts_with('f')) {
                                def.front_wheel = Some(model);
                            } else {
                                def.rear_wheels.push((offset / 2, model));
                            }
                        }
                        _ => {}
                    }
                }
                def.rear_wheels.sort();
                if !def.chassis.is_empty() {
                    out.push(def);
                }
            }
        }
        let out = Arc::new(out);
        self.types
            .lock()
            .unwrap()
            .insert(kind.to_string(), out.clone());
        out
    }

    /// Where a vehicle body starts and ends along its length, read from the model file. The flat
    /// shadow piece under a vehicle reaches past the body and is left out.
    fn ends(&self, vfs: &Vfs, pmd: &str) -> Option<(f32, f32)> {
        if let Some(e) = self.ends.lock().unwrap().get(pmd) {
            return *e;
        }
        let ends = wts_formats::model::Model::load(vfs, pmd)
            .ok()
            .and_then(|m| {
                let z = m
                    .pieces
                    .iter()
                    .filter(|p| p.positions.iter().any(|v| v[1] > 0.5))
                    .flat_map(|p| p.positions.iter().map(|v| v[2]));
                let (lo, hi) = z.fold((f32::MAX, f32::MIN), |(lo, hi), z| (lo.min(z), hi.max(z)));
                (lo <= hi).then_some((lo, hi))
            });
        self.ends.lock().unwrap().insert(pmd.to_string(), ends);
        ends
    }

    /// The hookup locators, part table and wheel locators of a model.
    fn model(&self, vfs: &Vfs, pmd: &str) -> Arc<ModelHooks> {
        if let Some(m) = self.models.lock().unwrap().get(pmd) {
            return m.clone();
        }
        let mut out = ModelHooks::default();
        let stem = pmd.trim_start_matches('/').trim_end_matches(".pmd");
        if let Ok(pmg) = vfs.read(&format!("{stem}.pmg"))
            && let (Ok(locs), Ok(hooks)) = (
                wts_formats::locator::parse(&pmg),
                wts_formats::locator::hookups(&pmg),
            )
        {
            out.bones = wts_formats::model::skeleton(&pmg).map_or(0, |b| b.len());
            for (l, h) in locs.iter().zip(hooks) {
                let rotation = Quat::from_array(l.rotation);
                let rotation = if rotation.is_finite() && rotation.length_squared() > 1e-6 {
                    rotation.normalize()
                } else {
                    Quat::IDENTITY
                };
                if l.name.starts_with("wheel_") {
                    out.wheels
                        .push((l.name.clone(), Vec3::from(l.position), rotation));
                }
                let Some(h) = h else { continue };
                // Debug (env WTS_CONTENT_LOCS=<path substring>): every hookup a model's locators name.
                if std::env::var("WTS_CONTENT_LOCS").is_ok_and(|k| pmd.contains(&k)) {
                    eprintln!("hookup locator: {pmd} {} {h} part {}", l.name, l.part);
                }
                let name = h.split('#').next().unwrap_or(&h).to_string();
                if self.hooks.contains_key(&name) {
                    out.locs.push(Loc {
                        position: Vec3::from(l.position),
                        rotation,
                        part: l.part,
                        hook: name,
                    });
                }
            }
            // Part names: `pmg_part_t` starts with its name token; count at 8, table offset at 0x4c.
            let u = |at: usize| {
                pmg.get(at..at + 4)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
            };
            if let (Some(n), Some(off)) = (u(8), u(0x4c)) {
                out.part_names = (0..n)
                    .filter_map(|i| {
                        pmg.get(off + i * 24..off + i * 24 + 8)
                            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                    })
                    .collect();
            }
        }
        if (!out.locs.is_empty() || !out.wheels.is_empty())
            && let Ok(d) = vfs
                .read(&format!("{stem}.pmd"))
                .and_then(|b| wts_formats::model::Descriptor::parse(&b))
        {
            if !out.wheels.is_empty() {
                let mut paint: Vec<String> = d
                    .materials
                    .iter()
                    .flatten()
                    .filter(|m| !m.is_empty())
                    .cloned()
                    .collect();
                paint.sort();
                paint.dedup();
                paint.retain(|m| {
                    wts_formats::material::Material::load(vfs, m)
                        .is_ok_and(|m| m.effect.contains("paint"))
                });
                out.paint = paint;
            }
            out.variants = d.variants;
            out.visible = d.visible;
        }
        let out = Arc::new(out);
        self.models
            .lock()
            .unwrap()
            .insert(pmd.to_string(), out.clone());
        out
    }

    fn holds(&self, cond: &str, area: Option<&str>, chance: f32) -> bool {
        match self.conds.get(cond) {
            Some(Cond::Time(spans)) => spans
                .iter()
                .any(|&(a, b)| DRESS_MINUTE >= a && DRESS_MINUTE < b),
            Some(Cond::Not(inner)) => !self.holds(inner, area, chance),
            Some(Cond::Area(names)) => area.is_some_and(|a| names.iter().any(|n| n == a)),
            Some(Cond::Prob(p)) => chance * 100.0 < *p,
            None => false,
        }
    }

    /// Whether a parked vehicle with these condition lines stands there (a line is terms joined by `&`).
    fn shown(&self, conditions: &[String], area: Option<&str>, chance: f32) -> bool {
        conditions.is_empty()
            || conditions
                .iter()
                .any(|line| line.split('&').all(|t| self.holds(t.trim(), area, chance)))
    }
}

/// Every vehicle type at once, for an `allowed_vehicle` line that names one vehicle.
const ALL_TYPES: &str = "*";

/// Every road trailer (`traffic_storage_trailer*.sii`, without trains and trams).
const TRAILERS: &str = "trailer*";

static REGISTRY: OnceLock<Registry> = OnceLock::new();

/// What [`collect`] found and placed.
#[derive(Default)]
pub(crate) struct Content {
    pub(crate) wants: Vec<ModelWant>,
    /// Count by what happened ("parked vehicle placed", "parked_trailer not built", ...).
    pub(crate) counts: BTreeMap<String, usize>,
}

/// A stable number in 0..1 from a position and a salt (which car, which colour, the spawn chance).
fn chance(p: [f64; 3], salt: u64) -> f32 {
    let mut b = [0u8; 32];
    b[..8].copy_from_slice(&(p[0] * 16.0).round().to_le_bytes());
    b[8..16].copy_from_slice(&(p[1] * 16.0).round().to_le_bytes());
    b[16..24].copy_from_slice(&(p[2] * 16.0).round().to_le_bytes());
    b[24..].copy_from_slice(&salt.to_le_bytes());
    (xxhash_rust::xxh3::xxh3_64(&b) >> 40) as f32 / (1u64 << 24) as f32
}

struct Placer<'a> {
    vfs: &'a Vfs,
    reg: &'a Registry,
    defs: &'a WorldDefs,
    sizes: crate::build::Sizes<'a>,
    out: Content,
}

impl Placer<'_> {
    fn count(&mut self, what: impl Into<String>) {
        *self.out.counts.entry(what.into()).or_default() += 1;
    }

    /// A vehicle or trailer: its chassis, and a wheel model at each wheel locator.
    fn vehicle(
        &mut self,
        v: &Vehicle,
        m: &ModelHooks,
        position: DVec3,
        rot: Mat3,
        tints: Vec<(String, [u8; 3])>,
    ) {
        self.out.wants.push(ModelWant {
            hide: Vec::new(),
            pmd: v.chassis.clone(),
            look: wts_formats::token(&v.look),
            variant: wts_formats::token(&v.variant),
            parts: Vec::new(),
            tints,
            instance: Instance {
                position: position.to_array(),
                basis: rot.to_cols_array_2d(),
            },
        });
        if std::env::var_os("WTS_CONTENT_NOWHEELS").is_some() {
            return;
        }
        for (name, at, turn) in &m.wheels {
            let front = name.starts_with("wheel_f_");
            let axle = name
                .rsplit('_')
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(0)
                / 2;
            let model = if front {
                v.front_wheel.as_deref()
            } else {
                v.rear_wheels
                    .iter()
                    .rev()
                    .find(|w| w.0 <= axle)
                    .or(v.rear_wheels.first())
                    .map(|w| w.1.as_str())
            };
            let Some(model) = model else { continue };
            self.out.wants.push(ModelWant {
                pmd: model.to_string(),
                look: wts_formats::token("default"),
                variant: wts_formats::token(if at.x < 0.0 { "left" } else { "right" }),
                parts: Vec::new(),
                tints: Vec::new(),
                hide: Vec::new(),
                instance: Instance {
                    position: (position + (rot * *at).as_dvec3()).to_array(),
                    basis: (rot * Mat3::from_quat(*turn)).to_cols_array_2d(),
                },
            });
        }
    }

    /// One hookup at a world position and rotation. `area` is the local area of a `Hookup` item.
    fn place(&mut self, hook: &str, position: DVec3, rot: Mat3, area: Option<&str>) {
        let p = position.to_array();
        match self.reg.hooks.get(hook) {
            Some(Hook::Model { model, looks }) => {
                let look = if looks.is_empty() {
                    "default".to_string()
                } else {
                    looks[(chance(p, 1) * looks.len() as f32) as usize % looks.len()].clone()
                };
                self.out.wants.push(ModelWant {
                    hide: Vec::new(),
                    pmd: model.clone(),
                    look: wts_formats::token(&look),
                    variant: wts_formats::token("default"),
                    parts: Vec::new(),
                    tints: Vec::new(),
                    instance: Instance {
                        position: p,
                        basis: rot.to_cols_array_2d(),
                    },
                });
                self.count("hookup model placed");
            }
            Some(Hook::Parked {
                allowed,
                conditions,
            }) => {
                if !self.reg.shown(conditions, area, chance(p, 2)) {
                    return self.count("parked vehicle: condition not met at 1 pm");
                }
                if allowed.is_empty() {
                    return self.count("parked vehicle: no allowed_vehicle line");
                }
                let line = &allowed[(chance(p, 3) * allowed.len() as f32) as usize % allowed.len()];
                let mut words = line.split_whitespace();
                let Some(kind) = words.next() else {
                    return self.count("parked vehicle: no allowed_vehicle line");
                };
                let tags: Vec<&str> = words.collect();
                // A line may name one vehicle (`traffic.box`) in place of a type and tags.
                let (kind, tags) = if kind.starts_with("traffic.") {
                    (ALL_TYPES, vec![kind])
                } else {
                    (kind, tags)
                };
                let all = self.reg.vehicles(self.vfs, kind);
                let fit: Vec<&Vehicle> = all
                    .iter()
                    .filter(|v| {
                        tags.iter().all(|t| {
                            t.strip_prefix('!').map_or_else(
                                || v.tags.iter().any(|x| x == t),
                                |no| v.tags.iter().all(|x| x != no),
                            )
                        })
                    })
                    .collect();
                if fit.is_empty() {
                    return self.count(format!("parked vehicle: no vehicle fits \"{line}\""));
                }
                let v = fit[(chance(p, 4) * fit.len() as f32) as usize % fit.len()];
                let m = self.reg.model(self.vfs, &v.chassis);
                let tints = match v.colors.len() {
                    0 => Vec::new(),
                    n => {
                        let c = v.colors[(chance(p, 5) * n as f32) as usize % n];
                        m.paint
                            .iter()
                            .map(|path| (format!("mat:{path}"), c))
                            .collect()
                    }
                };
                self.vehicle(v, &m, position, rot, tints);
                self.count("parked vehicle placed");
            }
            Some(Hook::Trailer {
                allowed,
                rear_align,
                day,
            }) => {
                if chance(p, 2) >= *day {
                    return self.count("parked trailer: chance not met by day");
                }
                let all = self.reg.vehicles(self.vfs, TRAILERS);
                let fit: Vec<&Vehicle> = all
                    .iter()
                    .filter(|v| {
                        allowed.is_empty()
                            || v.tags
                                .last()
                                .is_some_and(|n| allowed.iter().any(|a| a == n))
                    })
                    .collect();
                // A line that names no trailer this file knows (`truck context`): any semi trailer.
                let fit: Vec<&Vehicle> = if fit.is_empty() {
                    all.iter()
                        .filter(|v| {
                            v.tags
                                .iter()
                                .any(|t| t.starts_with("file:traffic_storage_trailer_semi"))
                        })
                        .collect()
                } else {
                    fit
                };
                if fit.is_empty() {
                    return self.count("parked trailer: no trailer definitions");
                }
                // A trailer on a skeleton (car transporter ramps) draws as loose parts without its pose.
                let rigid: Vec<&Vehicle> = fit
                    .iter()
                    .copied()
                    .filter(|v| self.reg.model(self.vfs, &v.chassis).bones <= 1)
                    .collect();
                if rigid.is_empty() {
                    return self.count("parked trailer: needs a posed skeleton, not built");
                }
                let v = rigid[(chance(p, 4) * rigid.len() as f32) as usize % rigid.len()];
                if (self.sizes)(&v.chassis).is_none() {
                    return self.count("model not in the cooked store, left out");
                }
                let Some((front, rear)) = self.reg.ends(self.vfs, &v.chassis) else {
                    return self.count("parked trailer: model does not read");
                };
                // The locator is the middle of the trailer, or its rear end (+Z is the back of a vehicle model).
                let back = if *rear_align {
                    rear
                } else {
                    (front + rear) * 0.5
                };
                let position = position - (rot * Vec3::new(0.0, 0.0, back)).as_dvec3();
                let m = self.reg.model(self.vfs, &v.chassis);
                self.vehicle(v, &m, position, rot, Vec::new());
                if std::env::var_os("WTS_CONTENT_DEBUG").is_some() {
                    eprintln!(
                        "parked trailer: {hook} {} at {:.1} {:.1} {:.1} rear_align {rear_align} bones {} wheels {} ends {front:.2} {rear:.2}",
                        v.chassis,
                        p[0],
                        p[1],
                        p[2],
                        m.bones,
                        m.wheels.len()
                    );
                }
                self.count("parked trailer placed");
            }
            Some(Hook::Scene { names }) => {
                let scenes = self
                    .reg
                    .scenes
                    .get_or_init(|| read_scenes(self.vfs, self.defs));
                for name in names {
                    let Some(pieces) = scenes.get(name) else {
                        self.count("scene: no scene file of that name");
                        continue;
                    };
                    for s in pieces.iter() {
                        self.out.wants.push(ModelWant {
                            pmd: s.pmd.clone(),
                            look: s.look,
                            variant: s.variant,
                            parts: s.parts.clone(),
                            tints: Vec::new(),
                            hide: Vec::new(),
                            instance: Instance {
                                position: (position + (rot * s.at).as_dvec3()).to_array(),
                                basis: (rot * s.basis).to_cols_array_2d(),
                            },
                        });
                    }
                    self.count("scene placed");
                    *self
                        .out
                        .counts
                        .entry("scene models placed".into())
                        .or_default() += pieces.len();
                }
            }
            Some(Hook::Other(kind)) => self.count(format!("{kind} hookup not built")),
            None => self.count("hookup with no unit this file reads"),
        }
    }
}

/// Everything that stands at a hookup of `region`: `Hookup` items, standing `Mover` items and the
/// hookup locators of the models already wanted (`placed`).
pub(crate) fn collect(
    vfs: &Vfs,
    defs: &WorldDefs,
    map: &Loaded,
    region: Region,
    placed: &[ModelWant],
    sizes: crate::build::Sizes<'_>,
) -> Content {
    wts_trace::zone!("world content");
    if std::env::var_os("WTS_NO_CONTENT").is_some() {
        return Content::default();
    }
    let reg = REGISTRY.get_or_init(|| Registry::load(vfs));
    let mut pl = Placer {
        vfs,
        reg,
        defs,
        sizes,
        out: Content::default(),
    };
    for item in &map.items {
        match &item.data {
            ItemData::Hookup(h) => {
                let Some(node) = map.node(h.node_uid) else {
                    continue;
                };
                let p = node_position(node);
                if !region.holds(p) {
                    continue;
                }
                let area = AREAS
                    .iter()
                    .find(|(bit, _)| item.header.flags & bit != 0)
                    .map(|a| a.1);
                let name = h.name.to_string_lossy();
                pl.place(
                    name.split('#').next().unwrap_or(&name),
                    DVec3::from(p),
                    Mat3::from_quat(dquat(node.rotation).as_quat()),
                    area,
                );
            }
            ItemData::Mover(m) => {
                let Some(node) = m.node_uids.first().and_then(|u| map.node(*u)) else {
                    continue;
                };
                let p = node_position(node);
                if !region.holds(p) {
                    continue;
                }
                if m.node_uids.len() != 1 || m.speed != 0.0 {
                    pl.count("moving mover not built");
                    continue;
                }
                if std::env::var_os("WTS_NO_STANDING_MOVERS").is_some() {
                    pl.count("standing mover left out (WTS_NO_STANDING_MOVERS)");
                    continue;
                }
                // A group (`mover.work_idle`) names tags for a body and for a clip; the place picks one
                // body and one of its variants, and the cook stores that body in the first frame of
                // the clip (`wts_cook::posed`), since world models draw rigid.
                let name = m.model.to_string();
                let mut variant = m.variant.0;
                let picked = reg.people.pick(&name, chance(p, 5), chance(p, 6));
                if let Some((_, Some(v))) = &picked {
                    variant = wts_formats::token(v);
                }
                let Some(pmd) = reg.movers.get(&name).cloned().or(picked.map(|x| x.0)) else {
                    if std::env::var_os("WTS_CONTENT_DEBUG").is_some() {
                        eprintln!(
                            "standing mover: no unit {} at {:.1} {:.1} {:.1}",
                            m.model, p[0], p[1], p[2]
                        );
                    }
                    pl.count("standing mover with no mover_model unit");
                    continue;
                };
                pl.out.wants.push(ModelWant {
                    hide: Vec::new(),
                    pmd: pmd.clone(),
                    look: m.look.0,
                    variant,
                    parts: Vec::new(),
                    tints: Vec::new(),
                    instance: Instance {
                        position: p,
                        basis: basis(dquat(node.rotation).as_quat(), Vec3::ONE),
                    },
                });
                if std::env::var_os("WTS_CONTENT_DEBUG").is_some() {
                    eprintln!(
                        "standing mover {pmd} at {:.1} {:.1} {:.1}",
                        p[0], p[1], p[2]
                    );
                }
                pl.count("standing mover placed");
            }
            ItemData::Walker(_) => pl.count("walker not built"),
            ItemData::AnimatedModel(_) => pl.count("animated model not built"),
            _ => {}
        }
    }
    // Hookup locators of the placed models (prefabs, buildings, models, signs).
    for w in placed {
        let m = reg.model(vfs, &w.pmd);
        if m.locs.is_empty() {
            continue;
        }
        let variant = m.variants.iter().position(|&v| v == w.variant).unwrap_or(0);
        let parent = Mat3::from_cols_array_2d(&w.instance.basis);
        for l in &m.locs {
            let extra = m
                .part_names
                .get(l.part)
                .is_some_and(|n| w.parts.contains(n));
            let shown = w.variant != crate::build::ONLY_PARTS
                && m.visible
                    .get(variant)
                    .and_then(|r| r.get(l.part))
                    .copied()
                    .unwrap_or(true);
            if !(shown || extra) {
                continue;
            }
            let position = DVec3::from(w.instance.position) + (parent * l.position).as_dvec3();
            if !region.holds(position.to_array()) {
                continue;
            }
            pl.place(
                &l.hook,
                position,
                parent * Mat3::from_quat(l.rotation),
                None,
            );
        }
    }
    // A streamed sector draws from the cooked store, which holds what `def/world` names. Hookup models and
    // AI vehicles are named under `unit/hookup` and `def/vehicle/ai*`; until the store is cooked with those
    // roots they are left out here and said once, so they do not count as missing world models.
    let mut known: HashMap<String, bool> = HashMap::new();
    let before = pl.out.wants.len();
    pl.out.wants.retain(|w| {
        *known
            .entry(w.pmd.clone())
            .or_insert_with(|| sizes(&w.pmd).is_some())
    });
    let dropped = before - pl.out.wants.len();
    if dropped > 0 {
        *pl.out
            .counts
            .entry("model not in the cooked store, left out".into())
            .or_default() += dropped;
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| eprintln!("world content: hookup and parked-vehicle models are not in the cooked store and are left out (first sector: {dropped} placements); run wts-cook all on the store"));
    }
    if std::env::var_os("WTS_CONTENT_DEBUG").is_some() {
        for (pmd, _) in known.iter().filter(|(_, found)| !**found) {
            eprintln!("world content: not in the store: {pmd}");
        }
        eprintln!("world content: {:?}", pl.out.counts);
    }
    pl.out
}

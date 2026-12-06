//! Detail vegetation: the grass tufts and small bushes that grow on a ground
//! texture.
//!
//! `def/world/detail_vegetation_def*.sii` holds one `detail_vegetation_def`
//! unit per ground texture (`texture`, a `.tobj` path), with `model[]` and
//! `occurrence[]` lists and a `density`. `def/world/detail_vegetation.sii`
//! holds the global `density`, `min_distance` and `max_distance` (0.5 m and
//! 105 m in the stock files): the game grows these plants around the camera
//! only. A ground material names its texture in its `.mat` file
//! (`texture : "texture_base" { source : ... }`).
//!
//! Sources: the definition files themselves, read from the player's install
//! at run time, and the SCS modding wiki's map format pages for the terrain
//! quad flags. Nothing here comes from the game binaries.
//!
//! Our own rules (the public sources leave these open):
//! - plants per square metre is `density * global density / RATE_DIV`,
//!   fitted by eye to the stock pictures of the parity set (2026-12-05);
//! - a plant is placed at a random point of a ground triangle, turned by a
//!   random angle, scaled 0.8 to 1.2;
//! - only the whole-area build grows them, within `max_distance` of the area
//!   centre (a still's camera). Streamed sectors have none yet;
//! - not read yet: the per-side and per-quad "no detail vegetation" flags,
//!   the per-side start and end distance, and `distribution_map_path`.
//!   Ground on a road surface is left bare instead.

use std::collections::HashMap;

use glam::DVec3;
use wts_formats::defs::definitions;
use wts_formats::vfs::Vfs;

use wts_formats::model::Model;

use crate::build::{Area, Built, MeshClass, RoadIndex};

/// See the module doc: `density * global density / RATE_DIV` plants per m2.
const RATE_DIV: f64 = 12_000.0;
/// Cap on plants from one [`scatter`] call.
pub const MAX_DETAIL: usize = 60_000;

/// One `detail_vegetation_def`.
struct Def {
    models: Vec<(String, f64)>,
    total: f64,
    density: f64,
}

/// Detail vegetation definitions by ground texture path.
pub struct DetailDefs {
    by_texture: HashMap<String, Def>,
    density: f64,
    max_distance: f64,
}

impl DetailDefs {
    pub fn load(vfs: &Vfs) -> Self {
        let mut by_texture = HashMap::new();
        for u in definitions(vfs, "def/world", "detail_vegetation_def").values() {
            let Some(texture) = u.get("texture") else { continue };
            let occ: Vec<f64> = u.all("occurrence").filter_map(|v| v.trim().parse().ok()).collect();
            let models: Vec<(String, f64)> = u.all("model").enumerate().map(|(i, m)| (m.to_string(), occ.get(i).copied().unwrap_or(1.0).max(0.0))).collect();
            let total: f64 = models.iter().map(|m| m.1).sum();
            let density = u.get("density").and_then(|d| d.trim().parse().ok()).unwrap_or(0.0);
            if total > 0.0 && density > 0.0 {
                by_texture.insert(texture.to_ascii_lowercase(), Def { models, total, density });
            }
        }
        let global = definitions(vfs, "def/world", "detail_vegetation");
        let num = |key: &str, default: f64| global.values().find_map(|u| u.get(key)).and_then(|v| v.trim().parse().ok()).unwrap_or(default);
        DetailDefs { by_texture, density: num("density", 60.0), max_distance: num("max_distance", 105.0) }
    }
}

/// The first texture a `.mat` file names (its base texture), as a full path.
fn base_texture(vfs: &Vfs, mat: &str) -> Option<String> {
    let bytes = vfs.read(mat).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let end = text.find(".tobj\"")?;
    let start = text[..end].rfind('"')? + 1;
    let name = &text[start..end + 5];
    Some(if name.starts_with('/') { name.to_ascii_lowercase() } else { format!("{}/{}", mat.rsplit_once('/').map_or("", |d| d.0), name).to_ascii_lowercase() })
}
impl DetailDefs {
    /// Number of ground textures with plants.
    pub fn len(&self) -> usize {
        self.by_texture.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_texture.is_empty()
    }

    /// Draw distance around the camera, metres.
    pub fn reach(&self) -> f64 {
        self.max_distance
    }
}

/// One sprite of a detail model: its level centre in the model, and per
/// corner the offset across from that centre and the height above the
/// plant's foot (metres), and the texture coordinate.
struct Sprite {
    centre: [f32; 3],
    corners: [([f32; 2], [f32; 2]); 4],
}

/// A detail model as sprites, with its material.
struct Sprites {
    material: String,
    sprites: Vec<Sprite>,
}

/// Reads a detail model. A sprite is stored as a quad squeezed to about 1 cm
/// across, and the second texture coordinate set of each corner holds how
/// far that corner moves when the game draws it: x metres across, y metres
/// up (the older grass models are squeezed in height too; the newer ones
/// keep their height and store 0). `None` for a model not laid out this way.
fn sprites(vfs: &Vfs, pmd: &str) -> Option<Sprites> {
    let m = Model::load(vfs, pmd.trim_start_matches('/')).ok()?;
    let piece = m.pieces.first()?;
    let material = wts_cook::blob::resolve_material(pmd, m.desc.materials.first()?.get(piece.material)?);
    let mut sprites = Vec::new();
    for p in &m.pieces {
        if p.material != piece.material || p.positions.len() % 4 != 0 || p.uv1.len() != p.positions.len() || p.uvs.len() != p.positions.len() {
            return None;
        }
        for q in 0..p.positions.len() / 4 {
            let at = |k: usize| p.positions[q * 4 + k];
            // Level centre of the quad; each corner keeps its own stored height.
            let centre = [0, 1, 2].map(|a| if a == 1 { 0.0 } else { (0..4).map(|k| at(k)[a]).sum::<f32>() / 4.0 });
            sprites.push(Sprite { centre, corners: [0, 1, 2, 3].map(|k| ([p.uv1[q * 4 + k][0], at(k)[1] + p.uv1[q * 4 + k][1]], p.uvs[q * 4 + k])) });
        }
    }
    Some(Sprites { material, sprites })
}

/// SplitMix64, returns a number in 0..1.
fn next(state: &mut u64) -> f64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

/// The detail plants on the ground triangles of `meshes` within the defs'
/// draw distance of the centre of `area`, as one mesh, and their number.
/// Every sprite faces the centre of `area`. The same map always grows the
/// same plants.
pub(crate) fn scatter<'a>(vfs: &Vfs, defs: &DetailDefs, meshes: impl Iterator<Item = &'a Built>, roads: &RoadIndex, area: &Area) -> (Built, usize) {
    let centre = DVec3::from(area.center);
    let mut out = Built::new(MeshClass::Item, centre);
    let mut plants = 0usize;
    let mut texture_of: HashMap<String, Option<String>> = HashMap::new();
    let mut model_of: HashMap<String, Option<Sprites>> = HashMap::new();
    let reach = defs.max_distance.min(area.radius);
    for mesh in meshes {
        for (key, b) in &mesh.batches {
            let mat = key.split('#').next().unwrap_or(key);
            let texture = texture_of.entry(mat.to_string()).or_insert_with(|| base_texture(vfs, mat));
            let Some(def) = texture.as_ref().and_then(|t| defs.by_texture.get(t)) else { continue };
            let rate = def.density * defs.density / RATE_DIV;
            let at = |i: u32| {
                let p = b.pos[i as usize];
                mesh.anchor + DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
            };
            for (t, tri) in b.idx.chunks_exact(3).enumerate() {
                let (p0, p1, p2) = (at(tri[0]), at(tri[1]), at(tri[2]));
                let near = |p: DVec3| (p.x - centre.x).hypot(p.z - centre.z);
                let side = p0.distance(p1).max(p1.distance(p2)).max(p2.distance(p0));
                if near(p0).min(near(p1)).min(near(p2)) > reach + side {
                    continue;
                }
                let area_m2 = (p1 - p0).cross(p2 - p0).length() * 0.5;
                // Seeded by where the triangle is, so a rebuild grows the same plants.
                let mut state = (p0.x * 16.0).to_bits() ^ (p0.z * 16.0).to_bits().rotate_left(21) ^ (p1.x * 16.0).to_bits().rotate_left(42) ^ (t as u64).wrapping_mul(0x2545_f491_4f6c_dd1d);
                let expected = area_m2 * rate;
                let count = expected.floor() as usize + usize::from(next(&mut state) < expected.fract());
                for _ in 0..count {
                    let (mut u, mut v) = (next(&mut state), next(&mut state));
                    if u + v > 1.0 {
                        (u, v) = (1.0 - u, 1.0 - v);
                    }
                    let w = p0 + (p1 - p0) * u + (p2 - p0) * v;
                    let mut pick = next(&mut state) * def.total;
                    let yaw = next(&mut state) * std::f64::consts::TAU;
                    let scale = 0.8 + 0.4 * next(&mut state);
                    if near(w) > reach || roads.on_road(w) {
                        continue;
                    }
                    let model = def.models.iter().find(|m| {
                        pick -= m.1;
                        pick < 0.0
                    });
                    let Some(model) = model.or(def.models.last()) else { continue };
                    let Some(model) = model_of.entry(model.0.clone()).or_insert_with(|| sprites(vfs, &model.0)) else { continue };
                    // Across: level, square to the line from the area centre to the plant.
                    let away = DVec3::new(w.x - centre.x, 0.0, w.z - centre.z).normalize_or(DVec3::X);
                    let across = DVec3::new(-away.z, 0.0, away.x);
                    let (sin, cos) = yaw.sin_cos();
                    // Half up, half toward the viewer: the renderer lights the side of a
                    // face that looks at the camera, and a plain up normal on a slope above
                    // the camera would be turned to face down and go dark.
                    let nrm = (DVec3::Y - away).normalize().as_vec3().to_array();
                    let batch = out.batches.entry(model.material.clone()).or_default();
                    for s in &model.sprites {
                        let c = DVec3::new(f64::from(s.centre[0]), f64::from(s.centre[1]), f64::from(s.centre[2])) * scale;
                        let c = w + DVec3::new(c.x * cos + c.z * sin, c.y, c.z * cos - c.x * sin);
                        let base = batch.pos.len() as u32;
                        for (offset, uv) in s.corners {
                            let p = c + across * (f64::from(offset[0]) * scale) + DVec3::Y * (f64::from(offset[1]) * scale) - centre;
                            batch.pos.push([p.x as f32, p.y as f32, p.z as f32]);
                            batch.nrm.push(nrm);
                            batch.uv.push(uv);
                        }
                        batch.idx.extend([base, base + 1, base + 2, base + 1, base + 3, base + 2]);
                    }
                    plants += 1;
                    if plants >= MAX_DETAIL {
                        return (out, plants);
                    }
                }
            }
        }
    }
    (out, plants)
}

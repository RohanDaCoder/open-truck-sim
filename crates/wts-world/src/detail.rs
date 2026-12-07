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
//!   fitted by eye to the stock pictures of the parity set. One constant does
//!   not fit every spot (2026-12-06): the `grade` verge (definitions of density
//!   17 to 30) matches stock at 2,400, the `rest` verge (35 to 55) is already
//!   too full at 12,000. 4,800 sits between; the real rule is not known;
//! - a plant is placed at a random point of a ground triangle, turned by a
//!   random angle, scaled 0.8 to 1.2;
//! - only the whole-area build grows them, within `max_distance` of the area
//!   centre (a still's camera);
//! - a streamed sector keeps the list of its plants ([`sector_plants`]) and the
//!   app draws the ones near the camera as one mesh that follows it ([`ring`]),
//!   rebuilt as the camera moves so the sprites keep facing it;
//! - a Road or Terrain item lets plants grow only between its per-side start
//!   and end distance ([`Strip`]), and so does the ground of a prefab node
//!   ([`Strip::along`]). A road's distances count from the edge of its
//!   surface, a prefab node's from the line its ground starts at. Checked on
//!   two stock pictures (Barstow I-40, 2026-12-06, the default 5 m): beside
//!   the road the first tufts stand as far from the asphalt as ours do this
//!   way; counted from the centre line (until that date) they grew through
//!   the paved shoulder;
//! - a painted cell that mixes two ground materials grows the plants of
//!   both, each at its share ([`Paint`]);
//! - not read yet: `distribution_map_path` (Washington and Oregon grounds),
//!   the `|distance|model` entries of a definition's model list (stones and
//!   other real meshes: skipped), `model_scale_tweak_coef` and
//!   `density_tweak_coef` of the global definition.
//!   Ground on a road surface is left bare instead.

use std::collections::HashMap;

use glam::DVec3;
use wts_formats::defs::{WorldDefs, definitions};
use wts_formats::map::common::QuadInfo;
use wts_formats::vfs::Vfs;

use wts_formats::model::Model;

use bytemuck::{Pod, Zeroable};
use wts_cook::CookedMesh;

use wts_formats::map::Node;
use wts_formats::map::items::{Road, RoadData, Terrain};
use wts_formats::map::kdop::node_position;

use crate::build::{
    Area, Batch, Built, MeshClass, RoadIndex, hermite, terrain_mat, terrain_profile,
};

/// See the module doc: `density * global density / RATE_DIV` plants per m2.
const RATE_DIV: f64 = 4_800.0;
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
            let Some(texture) = u.get("texture") else {
                continue;
            };
            let occ: Vec<f64> = u
                .all("occurrence")
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            let models: Vec<(String, f64)> = u
                .all("model")
                .enumerate()
                .map(|(i, m)| (m.to_string(), occ.get(i).copied().unwrap_or(1.0).max(0.0)))
                .collect();
            let total: f64 = models.iter().map(|m| m.1).sum();
            let density = u
                .get("density")
                .and_then(|d| d.trim().parse().ok())
                .unwrap_or(0.0);
            if total > 0.0 && density > 0.0 {
                by_texture.insert(
                    texture.to_ascii_lowercase(),
                    Def {
                        models,
                        total,
                        density,
                    },
                );
            }
        }
        let global = definitions(vfs, "def/world", "detail_vegetation");
        let num = |key: &str, default: f64| {
            global
                .values()
                .find_map(|u| u.get(key))
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(default)
        };
        DetailDefs {
            by_texture,
            density: num("density", 60.0),
            max_distance: num("max_distance", 105.0),
        }
    }
}

/// The first texture a `.mat` file names (its base texture), as a full path.
fn base_texture(vfs: &Vfs, mat: &str) -> Option<String> {
    let bytes = vfs.read(mat).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let end = text.find(".tobj\"")?;
    let start = text[..end].rfind('"')? + 1;
    let name = &text[start..end + 5];
    Some(if name.starts_with('/') {
        name.to_ascii_lowercase()
    } else {
        format!("{}/{}", mat.rsplit_once('/').map_or("", |d| d.0), name).to_ascii_lowercase()
    })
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
/// corner the offset across from that centre, the height above the plant's
/// foot (metres) and the texture coordinate (`[across, up, u, v]`).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
pub struct Sprite {
    centre: [f32; 3],
    corners: [[f32; 4]; 4],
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
    let material =
        wts_cook::blob::resolve_material(pmd, m.desc.materials.first()?.get(piece.material)?);
    let mut sprites = Vec::new();
    for p in &m.pieces {
        if p.material != piece.material
            || p.positions.len() % 4 != 0
            || p.uv1.len() != p.positions.len()
            || p.uvs.len() != p.positions.len()
        {
            return None;
        }
        for q in 0..p.positions.len() / 4 {
            let at = |k: usize| p.positions[q * 4 + k];
            // Level centre of the quad; each corner keeps its own stored height.
            let centre = [0, 1, 2].map(|a| {
                if a == 1 {
                    0.0
                } else {
                    (0..4).map(|k| at(k)[a]).sum::<f32>() / 4.0
                }
            });
            sprites.push(Sprite {
                centre,
                corners: [0, 1, 2, 3].map(|k| {
                    [
                        p.uv1[q * 4 + k][0],
                        at(k)[1] + p.uv1[q * 4 + k][1],
                        p.uvs[q * 4 + k][0],
                        p.uvs[q * 4 + k][1],
                    ]
                }),
            });
        }
    }
    Some(Sprites { material, sprites })
}

/// Where detail plants may grow beside one Road or Terrain item. The map
/// stores a start and an end per side (`left_detail_vegetation_min` and
/// `left_detail_vegetation` of a road's data, `detail_vegetation_min` and
/// `detail_vegetation_max` of a terrain side; SCS modding wiki, "Map format").
/// The stock editor default is 50 and 1000 and its fields show 5 and 100, so
/// the stored number is tenths of a metre. Our reading: metres past the edge
/// of a road's surface (the same place the band plants of vegetation.rs count
/// from), and metres from the centre line of a Terrain item.
pub(crate) struct Strip {
    /// Centre line samples about every 4 m: the point and the level unit
    /// vector to its right.
    line: Vec<(DVec3, DVec3)>,
    /// Start and end distance from the centre line, metres: right side, then left side.
    range: [[f64; 2]; 2],
    /// The painted ground of each side: right, then left.
    paint: [Option<Paint>; 2],
}

/// The painted grid of one side of a Road or Terrain item: which ground
/// materials each cell mixes. A painted vertex stores a first material, a
/// second one and the second one's weight in sixteenths (`terrain::vertex_key`).
/// The ground mesh shows the heavier of the two; the plants here grow for
/// both, each in proportion to its share of the cell. Our own rule, not
/// proven: on Barstow's I-40 verges most cells are a grass ground with one to
/// five sixteenths of bare soil, or bare soil with three to eight sixteenths
/// of grass, and the stock picture of that verge shows thin grass all over
/// it with no bare patches. It adds about 2% to the plants there.
struct Paint {
    /// Material file of each of the side's materials.
    mats: Vec<String>,
    /// Cells across and along, and the stored values, row-major: one per vertex
    /// (`(qx + 1) * (qy + 1)`, a cell then takes the mean of its corners) or one per cell
    /// (`qx * qy`), as `terrain::grid_cells` reads them.
    qx: usize,
    qy: usize,
    words: Vec<u32>,
    /// Distance of each cross-section vertex from the strip's inner edge, metres (the first is 0).
    cross: Vec<f32>,
    /// Distance of that inner edge from the centre line.
    edge: f64,
}

impl Paint {
    fn new(
        defs: &WorldDefs,
        quads: &QuadInfo,
        size: f64,
        profile: &str,
        edge: f64,
    ) -> Option<Paint> {
        let (qx, qy) = (usize::from(quads.size_x), usize::from(quads.size_y));
        if qx == 0 || qy == 0 || quads.quads.len() < qx * qy || size <= 0.1 {
            return None;
        }
        // The same columns the ground mesh has (`build::terrain_strip`).
        let cross: Vec<f32> = match terrain_profile(defs, profile) {
            Some(p) => p
                .vertices(size as f32)
                .into_iter()
                .map(|(d, _)| d)
                .collect(),
            None => (0..=qx)
                .map(|c| size as f32 * c as f32 / qx as f32)
                .collect(),
        };
        if cross.len() < 2 {
            return None;
        }
        let mats = quads
            .materials
            .iter()
            .map(|m| terrain_mat(defs, &m.material.to_string()))
            .collect();
        Some(Paint {
            mats,
            qx,
            qy,
            words: quads.quads.clone(),
            cross,
            edge,
        })
    }

    /// The share of each material (by its number in `mats`) in the cell at `t` along the item
    /// (0 to 1) and `d` metres from the centre line. `None` off the painted strip.
    fn shares(&self, t: f64, d: f64) -> Option<[f32; 16]> {
        let d = (d - self.edge) as f32;
        if d < -0.25 || d > self.cross[self.cross.len() - 1] + 0.25 {
            return None;
        }
        let across = self.cross.len() - 1;
        let c = self.cross[1..]
            .iter()
            .position(|&far| d <= far)
            .unwrap_or(across - 1);
        let (row, col) = (
            ((t * self.qy as f64) as usize).min(self.qy - 1),
            (c * self.qx / across).min(self.qx - 1),
        );
        let mut out = [0.0f32; 16];
        let per_vertex = self.words.len() >= (self.qx + 1) * (self.qy + 1);
        let at = row * (self.qx + usize::from(per_vertex)) + col;
        for i in if per_vertex {
            [at, at + 1, at + self.qx + 1, at + self.qx + 2]
        } else {
            [at; 4]
        } {
            let q = self.words[i];
            let second = ((q >> 8) & 0xf) as f32 / 16.0;
            out[(q & 0xf) as usize] += (1.0 - second) / 4.0;
            out[((q >> 4) & 0xf) as usize] += second / 4.0;
        }
        Some(out)
    }
}

impl Strip {
    fn new(
        a: &Node,
        b: &Node,
        tenths: [u16; 4],
        edge: [f64; 2],
        paint: [Option<Paint>; 2],
    ) -> Strip {
        let chord = DVec3::from(node_position(a)).distance(DVec3::from(node_position(b)));
        let n = ((chord / 4.0).ceil() as usize).clamp(1, 2000);
        let line = (0..=n)
            .map(|i| {
                let (p, t) = hermite(a, b, i as f64 / n as f64);
                (
                    p,
                    DVec3::new(-t.z, 0.0, t.x)
                        .try_normalize()
                        .unwrap_or(DVec3::X),
                )
            })
            .collect();
        let m = |v: u16, side: usize| edge[side] + f64::from(v) / 10.0;
        Strip {
            line,
            range: [
                [m(tenths[0], 0), m(tenths[1], 0)],
                [m(tenths[2], 1), m(tenths[3], 1)],
            ],
            paint,
        }
    }

    /// The strip of a prefab node's ground (sidewalk.rs): `line` is the inner edge of that
    /// ground, each point with the level direction the ground runs away in. `edge` metres of it
    /// lie under the corner model. `tenths` is the node's `detail_vegetation_min` and
    /// `detail_vegetation_max` (`PrefabNodeTerrain`, same wiki page). Nothing grows behind the line.
    pub(crate) fn along(line: &[(DVec3, DVec3)], edge: f64, tenths: [u16; 2]) -> Strip {
        let mut dense = Vec::with_capacity(line.len());
        for pair in line.windows(2) {
            let n = ((pair[0].0.distance(pair[1].0) / 4.0).ceil() as usize).max(1);
            dense.extend((0..n).map(|i| {
                let t = i as f64 / n as f64;
                (
                    pair[0].0.lerp(pair[1].0, t),
                    pair[0]
                        .1
                        .lerp(pair[1].1, t)
                        .try_normalize()
                        .unwrap_or(pair[0].1),
                )
            }));
        }
        dense.extend(line.last().copied());
        let m = |v: u16| edge + f64::from(v) / 10.0;
        Strip {
            line: dense,
            range: [[m(tenths[0]), m(tenths[1])], [f64::MAX, f64::MAX]],
            paint: [None, None],
        }
    }

    /// The sample nearest to `p` (level distance).
    fn nearest(&self, p: DVec3) -> usize {
        let d2 = |q: &(DVec3, DVec3)| (q.0.x - p.x).powi(2) + (q.0.z - p.z).powi(2);
        (0..self.line.len())
            .min_by(|&i, &j| d2(&self.line[i]).total_cmp(&d2(&self.line[j])))
            .unwrap_or(0)
    }

    /// Whether a plant at `w`, beside sample `i`, stands between the start
    /// and the end of its side.
    fn holds(&self, i: usize, w: DVec3) -> bool {
        let (p, right) = self.line[i];
        let side = (w.x - p.x) * right.x + (w.z - p.z) * right.z;
        let [from, to] = self.range[usize::from(side < 0.0)];
        (from..=to).contains(&side.abs())
    }

    /// The side `w` lies on beside sample `i` (0 right, 1 left) and the material shares of the
    /// painted cell there ([`Paint::shares`]).
    fn shares(&self, i: usize, w: DVec3) -> Option<(usize, [f32; 16])> {
        let (p, right) = self.line[i];
        let d = (w.x - p.x) * right.x + (w.z - p.z) * right.z;
        let side = usize::from(d < 0.0);
        let t = i as f64 / (self.line.len() - 1).max(1) as f64;
        Some((side, self.paint[side].as_ref()?.shares(t, d.abs())?))
    }
}

/// The [`Strip`] of every road (none for a road without data) and of every
/// terrain item, in the order given. `edges` is each road's surface edge
/// (right, left; metres from the centre line).
pub(crate) fn strips(
    defs: &WorldDefs,
    roads: &[(Box<Road>, Node, Node, Option<Box<RoadData>>)],
    terrains: &[(Box<Terrain>, Node, Node)],
    edges: &[[f64; 2]],
) -> (Vec<Option<Strip>>, Vec<Strip>) {
    let roads: Vec<Option<Strip>> = roads
        .iter()
        .zip(edges)
        .map(|((r, a, b, d), edge)| {
            d.as_ref().map(|d| {
                let paint = [
                    Paint::new(
                        defs,
                        &d.right.terrain,
                        d.right.terrain_size.to_f64(),
                        &r.right_profile.to_string(),
                        edge[0],
                    ),
                    Paint::new(
                        defs,
                        &d.left.terrain,
                        d.left.terrain_size.to_f64(),
                        &r.left_profile.to_string(),
                        edge[1],
                    ),
                ];
                Strip::new(
                    a,
                    b,
                    [
                        d.right_detail_vegetation_min,
                        d.right_detail_vegetation,
                        d.left_detail_vegetation_min,
                        d.left_detail_vegetation,
                    ],
                    *edge,
                    paint,
                )
            })
        })
        .collect();
    let terrains: Vec<Strip> = terrains
        .iter()
        .map(|(t, a, b)| {
            let paint = [
                Paint::new(
                    defs,
                    &t.right_terrain,
                    t.right.terrain_size.to_f64(),
                    &t.right.profile.to_string(),
                    0.0,
                ),
                Paint::new(
                    defs,
                    &t.left_terrain,
                    t.left.terrain_size.to_f64(),
                    &t.left.profile.to_string(),
                    0.0,
                ),
            ];
            Strip::new(
                a,
                b,
                [
                    t.right.detail_vegetation_min,
                    t.right.detail_vegetation_max,
                    t.left.detail_vegetation_min,
                    t.left.detail_vegetation_max,
                ],
                [0.0; 2],
                paint,
            )
        })
        .collect();
    if std::env::var_os("WTS_PROBE_DETAIL").is_some() {
        let mut seen: std::collections::BTreeMap<String, usize> = Default::default();
        for s in roads.iter().flatten() {
            *seen.entry(format!("road {:?}", s.range)).or_default() += 1;
        }
        for s in &terrains {
            *seen.entry(format!("terrain {:?}", s.range)).or_default() += 1;
        }
        eprintln!("detail ranges (right, left; metres): {seen:?}");
    }
    (roads, terrains)
}

/// SplitMix64, returns a number in 0..1.
fn next(state: &mut u64) -> f64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

/// Where the plants grow: calls `emit(position, model path, yaw, scale)` for
/// every plant on the ground triangles of `meshes`, and stops when it returns
/// false. `tri` says whether a triangle (corners, longest side) can hold a
/// wanted plant; `keep` whether a plant is wanted. Both paths (stills and
/// streamed sectors) place through this, so the same ground mesh grows the
/// same plants in both: a plant's place, model, turn and size come from a
/// seed made of its triangle's corners and number, never from `tri` or `keep`.
///
/// A triangle grows the plants of its own material. On the painted strip of
/// a Road or Terrain item it grows those of every material its cell mixes
/// instead, each at its share ([`Paint`]).
fn place<'a>(
    vfs: &Vfs,
    defs: &DetailDefs,
    meshes: impl Iterator<Item = (&'a Built, Option<&'a Strip>)>,
    roads: &RoadIndex,
    tri: &dyn Fn([DVec3; 3], f64) -> bool,
    keep: &dyn Fn(DVec3) -> bool,
    emit: &mut dyn FnMut(DVec3, &str, f64, f64) -> bool,
) {
    let mut texture_of: HashMap<String, Option<String>> = HashMap::new();
    let mut def_of = |mat: &str| -> Option<&Def> {
        if !texture_of.contains_key(mat) {
            texture_of.insert(mat.to_string(), base_texture(vfs, mat));
        }
        texture_of[mat]
            .as_ref()
            .and_then(|t| defs.by_texture.get(t))
    };
    // `WTS_PROBE_TUFTS=x,z,radius`: per ground material near a point, its area, the density of its
    // definition, and how many plants grew on it or were refused (off the strip, on a road).
    let probe: Option<Vec<f64>> = std::env::var("WTS_PROBE_TUFTS")
        .ok()
        .and_then(|v| v.split(',').map(|n| n.trim().parse().ok()).collect())
        .filter(|v: &Vec<f64>| v.len() == 3);
    let list = probe.is_some() && std::env::var_os("WTS_PROBE_TUFTS_LIST").is_some();
    let mut tally: std::collections::BTreeMap<String, [f64; 5]> = Default::default();
    let near = |p: DVec3| {
        probe
            .as_ref()
            .is_some_and(|at| (p.x - at[0]).hypot(p.z - at[1]) <= at[2])
    };
    // What one triangle grows: definition, share of its full rate, and a number that tells the
    // random streams of two definitions on one triangle apart (0 for the triangle's own material).
    let mut plans: Vec<(&Def, f64, u64)> = Vec::with_capacity(16);
    'all: for (mesh, strip) in meshes {
        // The definitions of the materials each side of the strip mixes.
        let side_defs: [Vec<Option<&Def>>; 2] = [0, 1].map(|s| {
            strip
                .and_then(|st| st.paint[s].as_ref())
                .map_or(Vec::new(), |p| p.mats.iter().map(|m| def_of(m)).collect())
        });
        let painted = side_defs.iter().any(|d| d.iter().any(Option::is_some));
        for (key, b) in &mesh.batches {
            let mat = key.split('#').next().unwrap_or(key);
            let def = def_of(mat);
            if def.is_none() && !painted {
                continue;
            }
            let label = if probe.is_some() {
                format!(
                    "{mat} | density {} | strip {:?}",
                    def.map_or(0.0, |d| d.density),
                    strip.map(|s| s.range)
                )
            } else {
                String::new()
            };
            if std::env::var_os("WTS_PROBE_DETAIL").is_some()
                && b.idx.len() > 600
                && let Some(def) = def
            {
                eprintln!(
                    "detail ground {mat}: density {} models {} triangles {}",
                    def.density,
                    def.models.len(),
                    b.idx.len() / 3
                );
            }
            let at = |i: u32| {
                let p = b.pos[i as usize];
                mesh.anchor + DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
            };
            for (t, corners) in b.idx.chunks_exact(3).enumerate() {
                let (p0, p1, p2) = (at(corners[0]), at(corners[1]), at(corners[2]));
                let side = p0.distance(p1).max(p1.distance(p2)).max(p2.distance(p0));
                if !tri([p0, p1, p2], side) {
                    continue;
                }
                let centre = (p0 + p1 + p2) / 3.0;
                let beside = strip.map(|s| (s, s.nearest(centre)));
                let area_m2 = (p1 - p0).cross(p2 - p0).length() * 0.5;
                if probe.is_some() && near(centre) {
                    tally.entry(label.clone()).or_default()[0] += area_m2;
                }
                plans.clear();
                match beside
                    .filter(|_| painted)
                    .and_then(|(s, i)| s.shares(i, centre))
                {
                    Some((side, shares)) => {
                        let paint = strip.and_then(|s| s.paint[side].as_ref());
                        for (m, share) in shares.iter().enumerate().filter(|s| *s.1 > 0.0) {
                            if let Some(Some(d)) = side_defs[side].get(m) {
                                let own = paint.is_some_and(|p| p.mats[m] == mat);
                                plans.push((
                                    d,
                                    f64::from(*share),
                                    if own {
                                        0
                                    } else {
                                        (m as u64 + 1).wrapping_mul(0x9e6c_63d0_676a_9a99)
                                    },
                                ));
                            }
                        }
                    }
                    None => plans.extend(def.map(|d| (d, 1.0, 0))),
                }
                for &(def, share, stream) in &plans {
                    // Seeded by where the triangle is, so a rebuild grows the same plants.
                    let mut state = (p0.x * 16.0).to_bits()
                        ^ (p0.z * 16.0).to_bits().rotate_left(21)
                        ^ (p1.x * 16.0).to_bits().rotate_left(42)
                        ^ (t as u64).wrapping_mul(0x2545_f491_4f6c_dd1d)
                        ^ stream;
                    let expected = area_m2 * def.density * defs.density / RATE_DIV * share;
                    let count = expected.floor() as usize
                        + usize::from(next(&mut state) < expected.fract());
                    for _ in 0..count {
                        let (mut u, mut v) = (next(&mut state), next(&mut state));
                        if u + v > 1.0 {
                            (u, v) = (1.0 - u, 1.0 - v);
                        }
                        let w = p0 + (p1 - p0) * u + (p2 - p0) * v;
                        let mut pick = next(&mut state) * def.total;
                        let yaw = next(&mut state) * std::f64::consts::TAU;
                        let scale = 0.8 + 0.4 * next(&mut state);
                        let refused = if !keep(w) {
                            4
                        } else if roads.on_road(w) {
                            3
                        } else if beside.is_some_and(|(s, i)| !s.holds(i, w)) {
                            2
                        } else {
                            0
                        };
                        if probe.is_some() && near(w) {
                            tally.entry(label.clone()).or_default()[refused.max(1)] += 1.0;
                            // `WTS_PROBE_TUFTS_LIST=1` also prints each plant that grew.
                            if list && refused == 0 {
                                eprintln!(
                                    "tuft {:.1} {:.1} {:.1} share {share:.2} on {mat}",
                                    w.x, w.y, w.z
                                );
                            }
                        }
                        if refused != 0 {
                            continue;
                        }
                        let model = def.models.iter().find(|m| {
                            pick -= m.1;
                            pick < 0.0
                        });
                        let Some(model) = model.or(def.models.last()) else {
                            continue;
                        };
                        if !emit(w, &model.0, yaw, scale) {
                            break 'all;
                        }
                    }
                }
            }
        }
    }
    for (k, v) in &tally {
        eprintln!(
            "tufts probe: {:7.0} m2, grew {:4}, off strip {:4}, on road {:4}, not kept {:4} | {k}",
            v[0], v[1], v[2], v[3], v[4]
        );
    }
}

/// Adds the sprites of one plant at `w` to `batch`, each facing `viewer`
/// (level, square to the line from the viewer to the plant). Positions are
/// stored from `anchor`.
fn face(
    batch: &mut Batch,
    sprites: &[Sprite],
    w: DVec3,
    yaw: f64,
    scale: f64,
    viewer: DVec3,
    anchor: DVec3,
) {
    let away = DVec3::new(w.x - viewer.x, 0.0, w.z - viewer.z).normalize_or(DVec3::X);
    let across = DVec3::new(-away.z, 0.0, away.x);
    let (sin, cos) = yaw.sin_cos();
    // Half up, half toward the viewer: the renderer lights the side of a
    // face that looks at the camera, and a plain up normal on a slope above
    // the camera would be turned to face down and go dark.
    let nrm = (DVec3::Y - away).normalize().as_vec3().to_array();
    for s in sprites {
        let c = DVec3::new(
            f64::from(s.centre[0]),
            f64::from(s.centre[1]),
            f64::from(s.centre[2]),
        ) * scale;
        let c = w + DVec3::new(c.x * cos + c.z * sin, c.y, c.z * cos - c.x * sin);
        let base = batch.pos.len() as u32;
        for k in s.corners {
            let p = c + across * (f64::from(k[0]) * scale) + DVec3::Y * (f64::from(k[1]) * scale)
                - anchor;
            batch.pos.push([p.x as f32, p.y as f32, p.z as f32]);
            batch.nrm.push(nrm);
            batch.uv.push([k[2], k[3]]);
        }
        batch
            .idx
            .extend([base, base + 1, base + 2, base + 1, base + 3, base + 2]);
    }
}

/// The detail plants on the ground triangles of `meshes` within the defs'
/// draw distance of the centre of `area`, as one mesh, and their number.
/// Every sprite faces the centre of `area`. The same map always grows the
/// same plants.
pub(crate) fn scatter<'a>(
    vfs: &Vfs,
    defs: &DetailDefs,
    meshes: impl Iterator<Item = (&'a Built, Option<&'a Strip>)>,
    roads: &RoadIndex,
    area: &Area,
) -> (Built, usize) {
    let centre = DVec3::from(area.center);
    let mut out = Built::new(MeshClass::Item, centre);
    let mut plants = 0usize;
    let mut model_of: HashMap<String, Option<Sprites>> = HashMap::new();
    let reach = defs.max_distance.min(area.radius);
    let near = |p: DVec3| (p.x - centre.x).hypot(p.z - centre.z);
    place(
        vfs,
        defs,
        meshes,
        roads,
        &|p, side| near(p[0]).min(near(p[1])).min(near(p[2])) <= reach + side,
        &|w| near(w) <= reach,
        &mut |w, model, yaw, scale| {
            let Some(model) = model_of
                .entry(model.to_string())
                .or_insert_with(|| sprites(vfs, model))
            else {
                return true;
            };
            face(
                out.batches.entry(model.material.clone()).or_default(),
                &model.sprites,
                w,
                yaw,
                scale,
                centre,
                centre,
            );
            plants += 1;
            plants < MAX_DETAIL
        },
    );
    (out, plants)
}

/// Cap on the plants one sector keeps.
pub const MAX_SECTOR_DETAIL: usize = 1_000_000;

/// One plant of a sector: its foot from the sector origin, its turn
/// (radians), its size and its model (an index into the set's models).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
pub struct Plant {
    pub local: [f32; 3],
    pub yaw: f32,
    pub scale: f32,
    pub model: u32,
}

/// The detail plants of one streamed sector: where each grows and what its
/// model looks like. The game draws these around the camera only, so a sector
/// keeps the list and the app draws the ones near the camera ([`ring`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetailSet {
    /// Per model: its material.
    pub(crate) materials: Vec<String>,
    /// Per model: first sprite and number of sprites in `sprites`.
    pub(crate) ranges: Vec<[u32; 2]>,
    pub(crate) sprites: Vec<Sprite>,
    pub plants: Vec<Plant>,
    /// Draw distance around the camera, metres.
    pub reach: f32,
}

impl DetailSet {
    pub(crate) fn bytes(&self) -> usize {
        use std::mem::size_of_val as s;
        s(&self.plants[..])
            + s(&self.sprites[..])
            + s(&self.ranges[..])
            + self.materials.iter().map(|m| m.len() + 24).sum::<usize>()
    }
}

/// The plants of a sector whose minimum corner is `origin`: every plant
/// `holds` accepts, placed exactly as [`scatter`] places them.
pub(crate) fn sector_plants<'a>(
    vfs: &Vfs,
    defs: &DetailDefs,
    meshes: impl Iterator<Item = (&'a Built, Option<&'a Strip>)>,
    roads: &RoadIndex,
    origin: DVec3,
    holds: &dyn Fn(DVec3) -> bool,
) -> DetailSet {
    let mut set = DetailSet {
        reach: defs.max_distance as f32,
        ..Default::default()
    };
    let mut model_of: HashMap<String, Option<u32>> = HashMap::new();
    let (mut materials, mut ranges, mut all, mut plants) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    place(
        vfs,
        defs,
        meshes,
        roads,
        &|_, _| true,
        holds,
        &mut |w, model, yaw, scale| {
            let id = model_of.entry(model.to_string()).or_insert_with(|| {
                let s = sprites(vfs, model)?;
                materials.push(s.material);
                ranges.push([all.len() as u32, s.sprites.len() as u32]);
                all.extend(s.sprites);
                Some(ranges.len() as u32 - 1)
            });
            let Some(model) = *id else { return true };
            let p = w - origin;
            plants.push(Plant {
                local: [p.x as f32, p.y as f32, p.z as f32],
                yaw: yaw as f32,
                scale: scale as f32,
                model,
            });
            plants.len() < MAX_SECTOR_DETAIL
        },
    );
    (set.materials, set.ranges, set.sprites, set.plants) = (materials, ranges, all, plants);
    set
}

/// The plants of `sets` (each with its sector origin) within their draw
/// distance of `centre`, as one cooked mesh stored from `centre` with every
/// sprite facing it; the material name of each submesh; and the number of
/// plants. `None` when there are none. Runs on a job.
pub fn ring(
    sets: &[(DVec3, &DetailSet)],
    centre: DVec3,
) -> Option<(CookedMesh, Vec<String>, usize)> {
    wts_trace::zone!("detail ring");
    let mut out = Built::new(MeshClass::Item, centre);
    let mut plants = 0usize;
    for (origin, set) in sets {
        let reach = f64::from(set.reach);
        let c = centre - *origin;
        for p in &set.plants {
            let (dx, dz) = (f64::from(p.local[0]) - c.x, f64::from(p.local[2]) - c.z);
            if dx * dx + dz * dz > reach * reach || plants >= MAX_DETAIL {
                continue;
            }
            let Some(&[first, count]) = set.ranges.get(p.model as usize) else {
                continue;
            };
            let w = *origin
                + DVec3::new(
                    f64::from(p.local[0]),
                    f64::from(p.local[1]),
                    f64::from(p.local[2]),
                );
            let batch = match out.batches.get_mut(&set.materials[p.model as usize]) {
                Some(b) => b,
                None => out
                    .batches
                    .entry(set.materials[p.model as usize].clone())
                    .or_default(),
            };
            face(
                batch,
                &set.sprites[first as usize..][..count as usize],
                w,
                f64::from(p.yaw),
                f64::from(p.scale),
                centre,
                centre,
            );
            plants += 1;
        }
    }
    (plants > 0).then(|| {
        let (mesh, names) = out.cook();
        (mesh, names, plants)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint(words: Vec<u32>) -> Paint {
        // Two columns (0 to 4 m, 4 to 10 m) by two rows, inner edge 8 m from the centre line.
        Paint {
            mats: vec!["a".into(), "b".into(), "c".into()],
            qx: 2,
            qy: 2,
            words,
            cross: vec![0.0, 4.0, 10.0],
            edge: 8.0,
        }
    }

    #[test]
    fn a_cell_shares_its_two_materials_by_weight() {
        // One value per cell: first row plain material 1, then material 1 with 4/16 of material 2;
        // second row material 0 with 12/16 of material 1, then plain material 2.
        let p = paint(vec![0x011, 0x421, 0xc10, 0x022]);
        let s = p.shares(0.25, 9.0).unwrap();
        assert_eq!((s[0], s[1], s[2]), (0.0, 1.0, 0.0));
        let s = p.shares(0.25, 13.0).unwrap();
        assert_eq!((s[1], s[2]), (0.75, 0.25));
        let s = p.shares(0.75, 9.0).unwrap();
        assert_eq!((s[0], s[1]), (0.25, 0.75));
        // Off the strip: on the road, and past the far edge.
        assert!(p.shares(0.5, 7.0).is_none());
        assert!(p.shares(0.5, 19.0).is_none());
        // One value per vertex (3 x 3): a cell takes the mean of its four corners.
        let p = paint(vec![0x011, 0x011, 0, 0x022, 0x022, 0, 0, 0, 0]);
        let s = p.shares(0.25, 9.0).unwrap();
        assert_eq!((s[1], s[2]), (0.5, 0.5));
    }

    #[test]
    fn a_prefab_strip_starts_past_its_line() {
        // The ground starts on the line x = 0 and runs toward +x; plants from 5 m to 100 m.
        let line = [
            (DVec3::new(0.0, 0.0, 0.0), DVec3::X),
            (DVec3::new(0.0, 0.0, 40.0), DVec3::X),
        ];
        let s = Strip::along(&line, 0.0, [50, 1000]);
        assert!(s.line.len() >= 11);
        let holds = |x: f64, z: f64| {
            let w = DVec3::new(x, 0.0, z);
            s.holds(s.nearest(w), w)
        };
        assert!(!holds(3.0, 20.0));
        assert!(holds(6.0, 20.0));
        assert!(holds(99.0, 33.0));
        assert!(!holds(101.0, 20.0));
        assert!(!holds(-6.0, 20.0));
    }
}

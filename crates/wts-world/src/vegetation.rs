//! Roadside and terrain vegetation placement.
//!
//! Every Road and Terrain item carries three vegetation settings per side
//! (name of a `vegetation_data` set, density, start and end distance, scale
//! type). Placement draws plants in the strip between the start and end
//! distance, along the item's Hermite curve, from a deterministic random
//! stream seeded by the item's own `random_seed`, so the same map always
//! grows the same plants. `VegetationSphere` volumes of the items remove
//! plants inside them.
//!
//! Sources: SCS modding wiki "Map format" pages (the `vegetation` struct:
//! name, density, high-poly distance, scale type, start, end; road `.data`
//! payload and terrain item layouts; `vegetation_sphere`), read through the
//! `rw_scsmap` structs; `def/world/vegetation*.sii` (`vegetation_data` units
//! with `model[]` entries) and `vegetation_model` units (`hi_poly_model`) as
//! used by Roadwright (`rw-catalog`, `rw-atlas`, `rw-render` scene loader).
//! Nothing here comes from the game binaries.
//!
//! Approximated (the wiki leaves these open):
//! - density is read as plants per [`DENSITY_AREA`] square metres of strip.
//!   That figure is fitted to one game shot (Barstow T-junction, 2026-12-05:
//!   about 25 plants on a 48 m x 28 m verge whose three bands sum to 1200);
//! - a band ends at the edge of the side terrain even when its end distance
//!   is larger (Barstow stores 200 m on a 27.7 m verge);
//! - a model appears in proportion to its `occurrence[]` in the set;
//! - start and end are metres from the road edge. The edge is where the road
//!   look's template models end on that side ([`road_half`]), which is also
//!   where the side terrain starts; a look without templates takes a fixed
//!   half width ([`ROAD_HALF_WIDTH`]). Before 2026-12-06 every road took the
//!   fixed 4.5 m, and a five-lane town street (Barstow Main Street, edge at
//!   about 9 m) grew its bushes on the asphalt;
//!   Terrain items are measured from their own curve;
//! - the scale type picks a random scale range from [`scale_range`];
//! - a painted quad can switch a band off. Each quad of the side terrain
//!   stores four bits per band above its material and colour bits (see
//!   [`band_value`]). Read off the stock map and stock pictures (Barstow,
//!   2026-12-06): where the value is 2, the game draws none of that band's
//!   plants (the verge of the Main Street T-junction stores 2 for all three
//!   bands and shows only its hand-placed models); 0 draws them (farmland,
//!   I-5). Value 1 is common too and its meaning is not known: plants on it
//!   are kept (removing them made `forest` worse and `desert_i15` better);
//! - sphere `kind` is ignored: every sphere removes all plants inside it;
//! - terrain height is the curve height (flat terrain, milestone 0).

use std::collections::HashMap;

use glam::DVec3;
use wts_formats::defs::WorldDefs;
use wts_formats::map::common::{QuadInfo, Vegetation, VegetationSphere};
use wts_formats::map::files::DataPayload;
use wts_formats::map::items::Road;
use wts_formats::map::kdop::node_position;
use wts_formats::map::{ItemData, Node};
use wts_formats::model::Model;
use wts_formats::vfs::Vfs;

use crate::build::{Area, Region, hermite};
use crate::map::Loaded;

/// Safety cap on placements returned by one [`scatter`] call.
pub const MAX_PLACEMENTS: usize = 20_000;
/// The same cap for one whole sector ([`scatter_in`] with a sector region).
pub(crate) const MAX_SECTOR_PLACEMENTS: usize = 400_000;
/// Square metres of strip that hold `density` plants (fitted, see the module doc).
pub const DENSITY_AREA: f64 = 65_000.0;
/// Cap per item side band, so one huge item cannot eat the whole budget.
const MAX_PER_BAND: usize = 3_000;
/// Assumed distance from a road's centre line to its edge, metres.
pub const ROAD_HALF_WIDTH: f64 = 4.5;
/// Curve sample spacing used to turn the Hermite curve into arc length.
const STEP: f64 = 2.0;

/// The bit of a quad's band value ([`band_value`]) that removes the band's plants there.
const BAND_OFF: u32 = 2;

/// One plant: model file, world position, rotation about +Y, uniform scale.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub model_pmd: String,
    pub position: [f64; 3],
    pub yaw: f32,
    pub scale: f32,
}

/// Small deterministic generator (SplitMix64).
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Scale range for a vegetation `scale_type` (approximation).
pub fn scale_range(scale_type: u8) -> (f32, f32) {
    match scale_type {
        0 => (1.0, 1.0),
        1 => (0.9, 1.1),
        2 => (0.8, 1.2),
        3 => (0.7, 1.3),
        _ => (0.6, 1.4),
    }
}

/// Curve sampled to a polyline with cumulative arc length.
struct Curve {
    pts: Vec<DVec3>,
    tans: Vec<DVec3>,
    cum: Vec<f64>,
}

impl Curve {
    fn from_nodes(a: &Node, b: &Node) -> Curve {
        let chord = DVec3::from(node_position(a)).distance(DVec3::from(node_position(b)));
        let n = ((chord / STEP).ceil() as usize).clamp(2, 4000);
        let (mut pts, mut tans, mut cum) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..=n {
            let (p, d) = hermite(a, b, i as f64 / n as f64);
            let len = pts.last().map_or(0.0, |q: &DVec3| q.distance(p))
                + cum.last().copied().unwrap_or(0.0);
            pts.push(p);
            tans.push(d);
            cum.push(len);
        }
        Curve { pts, tans, cum }
    }
    fn length(&self) -> f64 {
        self.cum.last().copied().unwrap_or(0.0)
    }
    /// Point and unit tangent at arc length `s`.
    fn at(&self, s: f64) -> (DVec3, DVec3) {
        let i = self
            .cum
            .partition_point(|&c| c < s)
            .clamp(1, self.pts.len() - 1);
        let (c0, c1) = (self.cum[i - 1], self.cum[i]);
        let f = if c1 > c0 {
            ((s - c0) / (c1 - c0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let p = self.pts[i - 1].lerp(self.pts[i], f);
        let t = self.tans[i - 1].lerp(self.tans[i], f);
        (p, t.try_normalize().unwrap_or(DVec3::NEG_Z))
    }
}

/// Everything one band needs besides the curve.
struct Band<'a> {
    veg: &'a Vegetation,
    models: &'a [String],
    /// +1 right, -1 left.
    side: f64,
    /// Added to the start and end distances (road half width for roads).
    base: f64,
    /// Width of the side terrain, metres: no plant stands beyond it.
    width: f64,
    seed: u64,
    /// The side's painted quad grid and the distance from the strip's inner
    /// edge to the far edge of each of its columns (empty: equal columns).
    quads: &'a QuadInfo,
    cols: &'a [f32],
    /// Which of the side's three bands this is.
    index: usize,
}

/// The value a painted quad holds for one of the side's three bands: four
/// bits per band above the material and colour bits (16-19 the first band,
/// 20-23 the second, 24-27 the third). `s` is the fraction along the item,
/// `d` metres from the strip's inner edge. 0 when the grid is empty.
fn band_value(quads: &QuadInfo, cols: &[f32], index: usize, s: f64, d: f64) -> u32 {
    let (qx, qy) = (usize::from(quads.size_x), usize::from(quads.size_y));
    if qx == 0 || qy == 0 {
        return 0;
    }
    let row = ((s * qy as f64) as usize).min(qy - 1);
    let col = if cols.len() == qx {
        cols.iter()
            .position(|&c| d <= f64::from(c))
            .unwrap_or(qx - 1)
    } else {
        let width = cols.last().map_or(1.0, |&c| f64::from(c)).max(1e-3);
        ((d / width * qx as f64).max(0.0) as usize).min(qx - 1)
    };
    let word = if quads.quads.len() >= (qx + 1) * (qy + 1) {
        quads.quads[row * (qx + 1) + col]
    } else if quads.quads.len() >= qx * qy {
        quads.quads[row * qx + col]
    } else {
        0
    };
    (word >> (16 + 4 * index)) & 0xf
}

fn place_band(
    curve: &Curve,
    band: &Band,
    spheres: &[([f64; 3], f64)],
    area: &Region,
    out: &mut Vec<Placement>,
    cap: usize,
) {
    let density = band.veg.density.to_f64();
    let (start, end) = (
        band.veg.start.to_f64(),
        band.veg.end.to_f64().min(band.width),
    );
    if density <= 0.0 || band.models.is_empty() || end <= start || curve.length() <= 0.0 {
        return;
    }
    let expect = curve.length() * (end - start) * density / DENSITY_AREA;
    let mut rng = Rng::new(band.seed);
    // Random rounding keeps the expected count exact for fractional values.
    let mut count = expect.floor() as usize + usize::from(rng.unit() < expect.fract());
    count = count.min(MAX_PER_BAND);
    let (lo, hi) = scale_range(band.veg.scale_type);
    for _ in 0..count {
        let s = rng.unit() * curve.length();
        let d = band.base + start + rng.unit() * (end - start);
        let model = &band.models[(rng.next_u64() % band.models.len() as u64) as usize];
        let yaw = (rng.unit() * std::f64::consts::TAU) as f32;
        let scale = lo + (hi - lo) * rng.unit() as f32;
        if out.len() >= cap {
            return;
        }
        let (p, t) = curve.at(s);
        let right = DVec3::new(-t.z, 0.0, t.x)
            .try_normalize()
            .unwrap_or(DVec3::X);
        let pos = p + right * (band.side * d);
        let painted = band_value(
            band.quads,
            band.cols,
            band.index,
            s / curve.length(),
            d - band.base,
        );
        if painted & BAND_OFF != 0 {
            continue;
        }
        if area.circle().is_some_and(|c| !c.holds(pos.to_array())) {
            continue;
        }
        let blocked = spheres.iter().any(|(c, r)| {
            let (ex, ey, ez) = (pos.x - c[0], pos.y - c[1], pos.z - c[2]);
            ex * ex + ey * ey + ez * ez <= r * r
        });
        if blocked {
            continue;
        }
        out.push(Placement {
            model_pmd: model.clone(),
            position: pos.to_array(),
            yaw,
            scale,
        });
    }
}

fn resolve(defs: &WorldDefs, cache: &mut HashMap<String, Vec<String>>, name: &str) -> Vec<String> {
    if let Some(v) = cache.get(name) {
        return v.clone();
    }
    let short = |n: &str| n.split_once('.').map_or(n.to_string(), |x| x.1.to_string());
    let mut pmds = Vec::new();
    if let Some(u) = defs.vegetation.get(name) {
        // `occurrence[]` runs parallel to `model[]`: a model is listed once per point of it.
        let weights: Vec<usize> = u
            .all("occurrence")
            .map(|w| {
                w.trim()
                    .parse::<f64>()
                    .map_or(1, |w| w.round().clamp(1.0, 32.0) as usize)
            })
            .collect();
        for (i, m) in u.all("model").enumerate() {
            if let Some(hi) = defs
                .vegetation_models
                .get(&short(m))
                .and_then(|v| v.get("hi_poly_model"))
            {
                pmds.extend(std::iter::repeat_n(
                    hi.to_string(),
                    weights.get(i).copied().unwrap_or(1),
                ));
            }
        }
    }
    cache.insert(name.to_string(), pmds.clone());
    pmds
}

fn spheres_of(list: &[VegetationSphere], out: &mut Vec<([f64; 3], f64)>) {
    for s in list {
        out.push((
            [
                f64::from(s.center.x),
                f64::from(s.center.y),
                f64::from(s.center.z),
            ],
            f64::from(s.radius),
        ));
    }
}

/// Plants for every Road and Terrain item of `map` whose strips reach `area`.
/// Deterministic; at most [`MAX_PLACEMENTS`] results.
pub fn scatter(vfs: &Vfs, defs: &WorldDefs, map: &Loaded, area: Area) -> Vec<Placement> {
    scatter_in(vfs, defs, map, area.into(), MAX_PLACEMENTS)
}

/// Distance from a road's centre line to the edge of its surface, right side then left: how
/// far the road look's template models reach (the side terrain starts there too, see the road
/// build in build.rs). `None` for a look without template models (the old ETS2 looks).
///
/// `reach(template path, variant, road offset)` is [`crate::build::template_reach`] of that
/// template model, `None` when the model does not load.
pub(crate) fn road_half(
    defs: &WorldDefs,
    r: &Road,
    reach: &mut dyn FnMut(&str, u64, f32) -> Option<(f32, f32)>,
) -> Option<[f64; 2]> {
    let look = defs.road_looks.get(&r.road_look.to_string())?;
    let offset = look
        .get("road_offset")
        .and_then(|o| o.trim().parse::<f32>().ok())
        .unwrap_or(0.0);
    let mut half = [0.0f32; 2];
    // The left template is laid turned half round: its own side is the road's left.
    for (key, variant, own_side) in [
        ("template_right", r.right_template_variant.0, 0),
        ("template_left", r.left_template_variant.0, 1),
    ] {
        let Some(path) = look.get(key) else { continue };
        let Some((own, across)) = reach(path, variant, offset) else {
            continue;
        };
        half[own_side] = half[own_side].max(own);
        half[1 - own_side] = half[1 - own_side].max(across);
    }
    (half[0].max(half[1]) > 0.5).then(|| half.map(f64::from))
}

/// [`scatter`] for a region. A circle takes the plants that stand inside it;
/// a sector takes every plant of the roads and terrain it owns (see
/// [`Region`]), also those that stand past its edge.
pub(crate) fn scatter_in(
    vfs: &Vfs,
    defs: &WorldDefs,
    map: &Loaded,
    area: Region,
    cap: usize,
) -> Vec<Placement> {
    let mut templates: HashMap<String, Option<Model>> = HashMap::new();
    let mut reach = |path: &str, variant: u64, offset: f32| {
        let t = templates
            .entry(path.to_string())
            .or_insert_with(|| Model::load(vfs, path).ok())
            .as_ref()?;
        Some(crate::build::template_reach(t, variant, offset))
    };
    wts_trace::zone!("world vegetation");
    let mut spheres = Vec::new();
    for item in &map.items {
        match (&item.data, map.data.get(&item.header.uid)) {
            (ItemData::Road(_), Some(DataPayload::Road(d))) => {
                spheres_of(&d.vegetation_spheres, &mut spheres)
            }
            (ItemData::Prefab(_), Some(DataPayload::Prefab(d))) => {
                spheres_of(&d.vegetation_spheres, &mut spheres)
            }
            (ItemData::Terrain(t), _) => spheres_of(&t.vegetation_spheres, &mut spheres),
            _ => {}
        }
    }
    let mut cache = HashMap::new();
    let mut out = Vec::new();
    let probe: Option<Vec<f64>> = std::env::var("WTS_PROBE_VEG")
        .ok()
        .and_then(|v| v.split(',').map(|n| n.trim().parse().ok()).collect())
        .filter(|v: &Vec<f64>| v.len() == 3);
    for item in &map.items {
        if out.len() >= cap {
            break;
        }
        // (nodes, sides as (+1/-1, bands), seed, base offset)
        let (n0, n1, seed, base, sides): (
            u64,
            u64,
            u32,
            [f64; 2],
            [(f64, f64, &[Vegetation; 3], &QuadInfo, String); 2],
        );
        let data;
        match &item.data {
            ItemData::Road(r) => {
                let Some(DataPayload::Road(d)) = map.data.get(&item.header.uid) else {
                    continue;
                };
                data = d;
                let grows = |s: &[Vegetation; 3]| {
                    s.iter().any(|v| v.name.0 != 0 && v.density.to_f64() > 0.0)
                };
                if !grows(&data.right.vegetation) && !grows(&data.left.vegetation) {
                    continue;
                }
                (n0, n1, seed, base) = (
                    r.node0_uid,
                    r.node1_uid,
                    d.random_seed,
                    road_half(defs, r, &mut reach).unwrap_or([ROAD_HALF_WIDTH; 2]),
                );
                sides = [
                    (
                        1.0,
                        data.right.terrain_size.to_f64(),
                        &data.right.vegetation,
                        &data.right.terrain,
                        r.right_profile.to_string(),
                    ),
                    (
                        -1.0,
                        data.left.terrain_size.to_f64(),
                        &data.left.vegetation,
                        &data.left.terrain,
                        r.left_profile.to_string(),
                    ),
                ];
            }
            ItemData::Terrain(t) => {
                (n0, n1, seed, base) = (t.node0_uid, t.node1_uid, t.random_seed, [0.0; 2]);
                sides = [
                    (
                        1.0,
                        t.right.terrain_size.to_f64(),
                        &t.right.vegetation,
                        &t.right_terrain,
                        t.right.profile.to_string(),
                    ),
                    (
                        -1.0,
                        t.left.terrain_size.to_f64(),
                        &t.left.vegetation,
                        &t.left_terrain,
                        t.left.profile.to_string(),
                    ),
                ];
            }
            _ => continue,
        }
        let (Some(a), Some(b)) = (map.node(n0), map.node(n1)) else {
            continue;
        };
        let reach = sides
            .iter()
            .flat_map(|(_, width, bands, ..)| bands.iter().map(|v| v.end.to_f64().min(*width)))
            .fold(0.0, f64::max)
            + base[0].max(base[1]);
        let curve = Curve::from_nodes(a, b);
        let near = match area.circle() {
            Some(c) => curve.pts.iter().any(|p| {
                let (dx, dz) = (p.x - c.center[0], p.z - c.center[2]);
                (dx * dx + dz * dz).sqrt() <= c.radius + reach
            }),
            None => area.holds(node_position(a)),
        };
        if !near {
            continue;
        }
        for (si, (side, width, bands, quads, profile)) in sides.iter().enumerate() {
            let is_road = matches!(item.data, ItemData::Road(_));
            let base = base[si];
            let cols: Vec<f32> = match crate::build::terrain_profile(defs, profile) {
                Some(p) => p
                    .vertices(*width as f32)
                    .into_iter()
                    .skip(1)
                    .map(|(d, _)| d)
                    .collect(),
                None => vec![*width as f32],
            };
            for (bi, veg) in bands.iter().enumerate() {
                if veg.name.0 == 0 {
                    continue;
                }
                let models = resolve(defs, &mut cache, &veg.name.to_string());
                let seed = mix(seed, item.header.uid, (si * 3 + bi) as u64);
                let first = out.len();
                place_band(
                    &curve,
                    &Band {
                        veg,
                        models: &models,
                        side: *side,
                        base,
                        width: *width,
                        seed,
                        quads,
                        cols: &cols,
                        index: bi,
                    },
                    &spheres,
                    &area,
                    &mut out,
                    cap,
                );
                // `WTS_PROBE_VEG=x,z,radius` prints every band plant near a point with the band it came from.
                if let Some(at) = probe.as_ref() {
                    for p in out[first..]
                        .iter()
                        .filter(|p| (p.position[0] - at[0]).hypot(p.position[2] - at[1]) <= at[2])
                    {
                        let name = p.model_pmd.rsplit('/').next().unwrap_or("");
                        eprintln!(
                            "veg probe: {name} at {:.1} {:.1} scale {:.2} painted {} | set {} density {} from {} to {} side {side} width {width} | item {:x} {} flags {:x}",
                            p.position[0],
                            p.position[2],
                            p.scale,
                            {
                                let i = curve
                                    .pts
                                    .iter()
                                    .enumerate()
                                    .min_by(|a, b| {
                                        a.1.distance(DVec3::from(p.position))
                                            .total_cmp(&b.1.distance(DVec3::from(p.position)))
                                    })
                                    .map_or(0, |x| x.0);
                                band_value(
                                    quads,
                                    &cols,
                                    bi,
                                    curve.cum[i] / curve.length().max(1e-6),
                                    curve.pts[i].distance(DVec3::from(p.position)) - base,
                                )
                            },
                            veg.name,
                            veg.density.to_f64(),
                            veg.start.to_f64(),
                            veg.end.to_f64(),
                            item.header.uid,
                            if is_road {
                                format!("road edge {base:.1}")
                            } else {
                                "terrain".to_string()
                            },
                            item.header.flags
                        );
                    }
                }
            }
        }
    }
    out
}

fn mix(seed: u32, uid: u64, band: u64) -> u64 {
    let mut r =
        Rng::new(u64::from(seed) ^ uid.rotate_left(17) ^ band.wrapping_mul(0xD6E8_FEB8_6659_FD93));
    r.next_u64()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wts_formats::map::Node;

    fn node(x: f64, z: f64) -> Node {
        let c = |v: f64| wts_formats::map::primitives::Coord::from_f64(v).unwrap();
        // Identity rotation faces -Z.
        Node {
            position: [c(x), c(0.0), c(z)],
            rotation: [1.0, 0.0, 0.0, 0.0],
            ..Default::default()
        }
    }

    fn veg(density: f64, start: f64, end: f64) -> Vegetation {
        use wts_formats::map::primitives::U16Tenths;
        Vegetation {
            density: U16Tenths::from_f64(density).unwrap(),
            start: U16Tenths::from_f64(start).unwrap(),
            end: U16Tenths::from_f64(end).unwrap(),
            ..Default::default()
        }
    }

    fn big() -> Area {
        Area {
            center: [0.0, 0.0, -500.0],
            radius: 10_000.0,
        }
    }

    fn run(side: f64, v: &Vegetation, spheres: &[([f64; 3], f64)], area: Area) -> Vec<Placement> {
        let curve = Curve::from_nodes(&node(0.0, 0.0), &node(0.0, -1000.0));
        let models = vec!["/a.pmd".to_string(), "/b.pmd".to_string()];
        let mut out = Vec::new();
        place_band(
            &curve,
            &Band {
                veg: v,
                models: &models,
                side,
                base: 0.0,
                width: 1e9,
                seed: 7,
                quads: &QuadInfo::default(),
                cols: &[],
                index: 0,
            },
            spheres,
            &area.into(),
            &mut out,
            MAX_PLACEMENTS,
        );
        out
    }

    #[test]
    fn rng_is_deterministic_and_in_range() {
        let (mut a, mut b) = (Rng::new(42), Rng::new(42));
        for _ in 0..100 {
            let u = a.unit();
            assert_eq!(u, b.unit());
            assert!((0.0..1.0).contains(&u));
        }
        assert_ne!(Rng::new(1).next_u64(), Rng::new(2).next_u64());
    }

    #[test]
    fn count_follows_density() {
        // 1000 m x 10 m strip at density 2000: 10000 * 2000 / 65000 = 307.7.
        let p = run(1.0, &veg(2000.0, 5.0, 15.0), &[], big());
        assert!((307..=308).contains(&p.len()), "{}", p.len());
        assert_eq!(p, run(1.0, &veg(2000.0, 5.0, 15.0), &[], big()));
    }

    #[test]
    fn strip_bounds_and_sides() {
        // Road runs toward -Z, so the right side is -X... check by the rule used.
        let right = run(1.0, &veg(2000.0, 5.0, 15.0), &[], big());
        let left = run(-1.0, &veg(2000.0, 5.0, 15.0), &[], big());
        assert!(
            right
                .iter()
                .all(|p| (5.0..=15.0).contains(&p.position[0].abs()))
        );
        assert!(
            right
                .iter()
                .all(|p| p.position[0].signum() == right[0].position[0].signum())
        );
        assert!(
            left.iter()
                .all(|p| p.position[0].signum() == -right[0].position[0].signum())
        );
        assert!(
            right
                .iter()
                .all(|p| (-1000.5..=0.5).contains(&p.position[2]))
        );
    }

    #[test]
    fn area_and_spheres_cull() {
        let v = veg(2000.0, 5.0, 15.0);
        let small = Area {
            center: [0.0, 0.0, 0.0],
            radius: 100.0,
        };
        let p = run(1.0, &v, &[], small);
        assert!(!p.is_empty() && p.len() < 100);
        assert!(
            p.iter()
                .all(|q| q.position[0].powi(2) + q.position[2].powi(2) <= 100.0 * 100.0)
        );
        let all = run(1.0, &v, &[([0.0, 0.0, -500.0], 10_000.0)], big());
        assert!(all.is_empty());
    }

    #[test]
    fn zero_density_and_empty_models() {
        assert!(run(1.0, &veg(0.0, 5.0, 15.0), &[], big()).is_empty());
        let curve = Curve::from_nodes(&node(0.0, 0.0), &node(0.0, -100.0));
        let mut out = Vec::new();
        place_band(
            &curve,
            &Band {
                veg: &veg(2000.0, 5.0, 15.0),
                models: &[],
                side: 1.0,
                base: 0.0,
                width: 1e9,
                seed: 1,
                quads: &QuadInfo::default(),
                cols: &[],
                index: 0,
            },
            &[],
            &big().into(),
            &mut out,
            10,
        );
        assert!(out.is_empty());
    }

    #[test]
    fn cap_is_respected() {
        let curve = Curve::from_nodes(&node(0.0, 0.0), &node(0.0, -1000.0));
        let models = vec!["/a.pmd".to_string()];
        let mut out = Vec::new();
        place_band(
            &curve,
            &Band {
                veg: &veg(5000.0, 0.0, 100.0),
                models: &models,
                side: 1.0,
                base: 0.0,
                width: 1e9,
                seed: 3,
                quads: &QuadInfo::default(),
                cols: &[],
                index: 0,
            },
            &[],
            &big().into(),
            &mut out,
            100,
        );
        assert_eq!(out.len(), 100);
    }

    #[test]
    fn a_painted_quad_switches_its_band_off() {
        // Two columns (0..10 m, 10..30 m) by two rows. In the second row the first band
        // holds 1 in the near column and the second band 2 in the far column.
        let quads = QuadInfo {
            size_x: 2,
            size_y: 2,
            quads: vec![0, 0, 0x0001_0000, 0x0020_0000],
            ..Default::default()
        };
        let cols = [10.0, 30.0];
        assert_eq!(band_value(&quads, &cols, 1, 0.75, 20.0), 2);
        assert_eq!(band_value(&quads, &cols, 1, 0.75, 5.0), 0);
        assert_eq!(band_value(&quads, &cols, 0, 0.75, 5.0), 1);
        assert_eq!(band_value(&quads, &cols, 1, 0.25, 20.0), 0);
        assert_eq!(band_value(&QuadInfo::default(), &[], 1, 0.5, 5.0), 0);
        // A strip painted 2 for its second band grows the first band only.
        let curve = Curve::from_nodes(&node(0.0, 0.0), &node(0.0, -100.0));
        let models = vec!["/a.pmd".to_string()];
        let off = QuadInfo {
            size_x: 1,
            size_y: 1,
            quads: vec![0x0020_0000],
            ..Default::default()
        };
        for (index, grows) in [(0, true), (1, false)] {
            let mut out = Vec::new();
            place_band(
                &curve,
                &Band {
                    veg: &veg(2000.0, 0.0, 20.0),
                    models: &models,
                    side: 1.0,
                    base: 0.0,
                    width: 20.0,
                    seed: 5,
                    quads: &off,
                    cols: &[20.0],
                    index,
                },
                &[],
                &big().into(),
                &mut out,
                1000,
            );
            assert_eq!(!out.is_empty(), grows, "band {index}");
        }
    }
}

//! Scenery items beyond plain models: Buildings (a scheme's models repeated
//! along a curve), Curve (a model bent along a curve: fences, rails, walls,
//! wires), Sign (a sign model on a post) and FarModel (a distant backdrop).
//!
//! Formats (public): the SCS modding wiki "Map format" item pages and TruckLib's
//! `Building`, `Curve`, `Sign` and `FarModel` items; the definitions come from
//! `def/world/building_scheme`, `building_model`, `curve_model`, `sign` and
//! `far_model` (unit fields as listed in the game's own def files).
//!
//! What is built:
//! - Buildings: the scheme's model (first of `models[]`, picked per copy by the
//!   item's random seed when several) is set on the Hermite curve between the two
//!   nodes, upright, its `-Z` axis along the curve, as many copies as fit (the
//!   spacing is stretched to fill the length). The model's origin sits on the curve.
//! - Curve: each subcurve bends its model along the curve (spec world-content-2
//!   21.1-21.2): the map's `first_part` and `last_part` at the ends the curve does
//!   not run on from, between them centre groups picked by weight with the item's
//!   seed, each part as long as it is in the model, stretched to fill the item.
//!   With a `fixed_step` the parts stand one step apart. `scale` scales width
//!   and height; `start_offset`/`end_offset` slide the model sideways and up.
//! - Sign: the sign model at its node, turned by the node's rotation. No boards,
//!   no text.
//! - FarModel: model `i` at the item's node `i + 1` (node 0 is the item's own centre).
//!
//! Approximated: heights offsets, stretch coefficient, fixed steps beyond the
//! spacing rule above, terrain under curves, board text.

use std::collections::{BTreeMap, HashMap, HashSet};

use glam::{DQuat, DVec3, Vec3};
use wts_formats::defs::WorldDefs;
use wts_formats::map::items::{CurveMulti, Subcurve};
use wts_formats::map::kdop::node_position;
use wts_formats::map::{ItemData, Node};
use wts_formats::model::Model;
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;

use std::sync::Arc;

use crate::bent::{BendParams, CurveRec, KIND_CURVE, PieceMemo, SourcePiece};
use crate::build::{Body, Built, Instance, ModelWant, ONLY_PARTS, SIGN_DEFAULT_MASS, Region, Sizes, basis, dpos, dquat, hermite};
use crate::map::Loaded;
use crate::veg_pool::Mt19937;

/// What the item pass found.
#[derive(Default)]
pub(crate) struct Items {
    pub wants: Vec<ModelWant>,
    pub builds: Vec<Built>,
    /// Counts by item kind that produced something drawable.
    pub counts: BTreeMap<&'static str, usize>,
    pub missing: HashSet<String>,
}

/// Curve item flag: the item runs straight from node to node, whatever the nodes' directions.
///
/// Read from the map data (`curve_survey` example, ATS 2026-12-06): of the 35,284 curve items with
/// this bit whose chord and Hermite arc differ by over 2%, the length stored in the item is the chord
/// for 34,516 and the arc for none; of the 180,455 without it, the arc for 165,726 and the chord for 5.
/// A fence laid as a chain of such items turns sharply at each node, and the end node of one item
/// carries the direction of the next: bent as a Hermite curve it swings metres off its line (the
/// Barstow rail yard gate, -96487, 11858).
const STRAIGHT: u32 = 1 << 21;
/// Sign item header flag "no collision" (spec world-content-2 22.4 item 6).
const SIGN_NO_COLLISION: u32 = 1 << 30;

/// The body of a Sign item from its header flags and its `sign_model` unit's `dynamic` and `mass` (spec world-content-2
/// 22.4 items 1 and 6): bit 30 means none; `dynamic: true` a free body; anything else static.
fn sign_body(flags: u32, dynamic: Option<&str>, mass: Option<&str>) -> Body {
    if flags & SIGN_NO_COLLISION != 0 {
        Body::None
    } else if dynamic == Some("true") {
        Body::Free(mass.and_then(|m| m.trim().parse::<f32>().ok()).filter(|m| *m > 0.0).unwrap_or(SIGN_DEFAULT_MASS))
    } else {
        Body::Static
    }
}

/// Cell size for merging bent curve meshes (metres).
const CELL: f64 = 256.0;

fn rng(seed: u32, k: u32) -> f32 {
    let mut x = u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(k).wrapping_mul(0xD1B5_4A32_D192_ED03);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    (x & 0xFF_FFFF) as f32 / 16_777_216.0
}

fn arc_length(a: &Node, b: &Node) -> f64 {
    let mut prev = hermite(a, b, 0.0).0;
    let mut len = 0.0;
    for i in 1..=24 {
        let p = hermite(a, b, f64::from(i) / 24.0).0;
        len += p.distance(prev);
        prev = p;
    }
    len
}

/// Splits `"name | a,b : 1.0 | c : 2.0"` into the name and (parts, weight) groups.
fn parse_variation(s: &str) -> (String, Vec<(Vec<u64>, f32)>) {
    let mut it = s.split('|').map(str::trim);
    let name = it.next().unwrap_or("").to_string();
    let groups = it
        .map(|g| {
            let (parts, w) = g.rsplit_once(':').unwrap_or((g, "1"));
            (parts.split(',').map(|p| wts_formats::token(p.trim())).collect(), w.trim().parse().unwrap_or(1.0))
        })
        .collect();
    (name, groups)
}

/// The entries of an array key without the count line some definitions carry
/// (`variation: 15` before `variation[0]`), so the lists stay index for index.
fn entries<'a>(u: &'a wts_formats::sii::Unit, key: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    u.all(key).filter(|s| !s.trim().bytes().all(|b| b.is_ascii_digit()))
}

/// Splits `"start1 | start2"` into its part names.
fn parse_parts(s: &str) -> Vec<u64> {
    s.split('|').map(|p| wts_formats::token(p.trim())).filter(|t| *t != 0).collect()
}

struct CurveDef {
    model: Model,
    variations: Vec<(String, Vec<(Vec<u64>, f32)>)>,
    /// Every part a list of the definition names (centre groups, `start_part`, `end_part`). The two end lists
    /// only say what the editor offers (spec world-content-2 21.1): the map picks each end piece.
    listed: HashSet<u64>,
    /// Definition flag `no_geometry_stretch` (spec world-content-2 21.2).
    no_stretch: bool,
    /// The model ships a `.pmc` collision file.
    has_pmc: bool,
}

impl CurveDef {
    /// Index of the variation an item's centre token names, else the first that is
    /// not a start or end list.
    fn variation(&self, center: u64) -> Option<usize> {
        self.variations.iter().position(|v| center != 0 && wts_formats::token(&v.0) == center).or_else(|| self.variations.iter().position(|v| v.0 != "start" && v.0 != "end"))
    }

    /// Parts of the model no list names and this sub-curve does not use as an end piece. The specs do not
    /// say how stock treats them; they are drawn with every centre piece.
    fn unlisted(&self, first: u64, last: u64) -> HashSet<u64> {
        self.model.part_names.iter().copied().filter(|p| !self.listed.contains(p) && *p != first && *p != last).collect()
    }
}

/// The weighted centre groups of one sub-curve: one MT19937 stream seeded with `random_seed`, one draw per
/// group, the first group whose running share of the weights is above the draw (spec world-content-2 21.2).
struct Picker<'a> {
    groups: &'a [(Vec<u64>, f32)],
    total: f32,
    mt: Mt19937,
}

impl<'a> Picker<'a> {
    fn new(groups: &'a [(Vec<u64>, f32)], seed: u32) -> Self {
        Picker { groups, total: groups.iter().map(|g| g.1.max(0.0)).sum(), mt: Mt19937::new(seed) }
    }

    fn group(&mut self) -> &'a [u64] {
        let groups = self.groups;
        let x = self.mt.unit() * f64::from(self.total);
        let mut sum = 0.0;
        for g in groups {
            sum += f64::from(g.1.max(0.0));
            if x < sum {
                return &g.0;
            }
        }
        groups.first().map_or(&[], |g| &g.0)
    }
}

/// Whether sub-curve slot `k` of curve `p` runs on into curve `q`, so no end piece is drawn between them:
/// both use the slot with the same model, and `p`'s sub-curve does not carry flag bit 31 (spec
/// world-content-2 21.1).
fn joined(p: Option<&CurveMulti>, q: Option<&CurveMulti>, k: u32) -> bool {
    match (p.and_then(|p| slot(p, k)), q.and_then(|q| slot(q, k))) {
        (Some(p), Some(q)) => p.model == q.model && p.flags & (1 << 31) == 0,
        _ => false,
    }
}

/// The sub-curve in slot `k` (0 to 3): one is stored per set bit of the mask, lowest slot first.
fn slot(c: &CurveMulti, k: u32) -> Option<&Subcurve> {
    (c.subcurve_mask & (1 << k) != 0).then(|| c.subcurves.get((c.subcurve_mask & ((1 << k) - 1)).count_ones() as usize)).flatten()
}

/// One piece laid on a sub-curve, from `from` to `to` metres along the item.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Piece {
    /// 0: the model whole (a definition without variations).
    part: u64,
    from: f64,
    to: f64,
    centre: bool,
}

/// Lays one sub-curve whose `fixed_step` is 0 (spec world-content-2 21.2): the start piece, whole centre
/// groups until the length is used up, the end piece, the centre pieces stretched so all of them fill the item.
///
/// `start` and `end` are the map's `first_part` and `last_part` where an end piece belongs (not empty, not
/// joined). `part_len` is a part's extent along the curve, `None` when the model has no such part. `step` is
/// what a group that adds no length takes up.
#[allow(clippy::too_many_arguments)]
fn lay(len: f64, start: Option<u64>, end: Option<u64>, groups: &[(Vec<u64>, f32)], seed: u32, part_len: &dyn Fn(u64) -> Option<f64>, step: f64, no_stretch: bool) -> Vec<Piece> {
    let named = |p: Option<u64>| p.and_then(|p| part_len(p).map(|l| (p, l)));
    let start = named(start);
    let mut left = len - start.map_or(0.0, |s| s.1);
    let end = named(end).filter(|_| left > 0.0);
    left -= end.map_or(0.0, |e| e.1);
    let room = left;
    let mut centre: Vec<(Option<u64>, f64)> = Vec::new();
    let mut picker = Picker::new(groups, seed);
    'fill: while left > 0.0 && centre.len() < MAX_PIECES {
        let group = picker.group();
        let mut added = false;
        for &part in group {
            let Some(l) = part_len(part).filter(|l| *l > 0.0) else { continue };
            if no_stretch && l > 1.05 * left {
                left = 0.0;
                break 'fill;
            }
            centre.push((Some(part), l));
            added = true;
            left -= l;
            if left <= 0.0 {
                break 'fill;
            }
        }
        if !added {
            // A part without length (a flat card) stands one step apart; an empty group leaves a step open.
            centre.push((group.iter().copied().find(|p| part_len(*p).is_some()), step));
            left -= step;
        }
    }
    let mut f = if room - left.min(0.0) > 0.0 { room / (room - left.min(0.0)) } else { 1.0 };
    if no_stretch {
        f = f.clamp(0.95, 1.05);
    }
    let mut out = Vec::with_capacity(centre.len() + 2);
    let mut at = 0.0;
    let mut put = |part: Option<u64>, l: f64, centre: bool| {
        let to = (at + l).min(len);
        if let Some(part) = part.filter(|_| to > at) {
            out.push(Piece { part, from: at, to, centre });
        }
        at = to;
    };
    if let Some((p, l)) = start {
        put(Some(p), l, false);
    }
    for (p, l) in centre {
        put(p, l * f, true);
    }
    if let Some((p, l)) = end {
        put(Some(p), l, false);
    }
    out
}

const MAX_PIECES: usize = 4000;

/// A definition without variations: the model is repeated whole (part 0).
static WHOLE: std::sync::LazyLock<[(Vec<u64>, f32); 1]> = std::sync::LazyLock::new(|| [(vec![0], 1.0)]);

/// How [`BendParams`] shows the stretch `s0..s1` of a curve: `copies`, the copy number `k`, the part of the
/// curve one copy covers, and the Z values to bend with in place of the piece's `lo..hi`.
///
/// A copy starts at `k / copies` and the GPU's culling spheres expect it to end by `(k + 1) / copies`, so the
/// stretch is placed inside one such cell. Pieces of one length that start on the grid share their numbers.
fn cell(s0: f64, s1: f64, lo: f32, hi: f32) -> (u32, u32, f64, f32, f32) {
    let w = (s1 - s0).max(1e-9);
    let n = ((1.0 / w + 1e-6).floor() as u32).clamp(1, MAX_PIECES as u32);
    let k = (s0 * f64::from(n)).round();
    if (w * f64::from(n) - 1.0).abs() < 1e-6 && (s0 * f64::from(n) - k).abs() < 1e-4 {
        return (n, (k as u32).min(n - 1), 1.0 / f64::from(n), hi, hi - lo);
    }
    let (n, k) = (1..=n)
        .rev()
        .map(|n| (n, (s0 * f64::from(n)).floor()))
        .find(|&(n, k)| s1 * f64::from(n) <= k + 1.0 + 1e-9)
        .unwrap_or((1, 0.0));
    let t0 = k / f64::from(n);
    let cover = s1 - t0;
    let d = f64::from(hi - lo);
    (n, k as u32, cover, hi + ((s0 - t0) / w * d) as f32, (d * cover / w) as f32)
}

#[allow(clippy::too_many_arguments)]
fn bend_curve(
    a: &Node,
    b: &Node,
    curve: CurveRec,
    len: f64,
    def: &CurveDef,
    look: u64,
    sub: &Subcurve,
    // The length the map stores for the item.
    layout_len: f64,
    // The end pieces this sub-curve draws (spec world-content-2 21.1).
    start: Option<u64>,
    end: Option<u64>,
    memo: &PieceMemo,
    cells: &mut HashMap<(i32, i32, bool), Built>,
) {
    let model = &def.model;
    let Some(mats) = model.desc.materials.get(model.look_index(look)) else { return };
    // One copy is as long as the parts this item's variation can show. A model that
    // holds variations of different lengths (1 m and 6 m lines in one file) must not
    // be measured over all of them, or the short ones leave gaps.
    let groups: &[(Vec<u64>, f32)] = match def.variation(sub.center_part_variation.0) {
        Some(vi) => &def.variations[vi].1,
        None => &WHOLE[..],
    };
    let unlisted = def.unlisted(sub.first_part.0, sub.last_part.0);
    let middle: HashSet<u64> = unlisted.iter().copied().chain(groups.iter().flat_map(|g| g.0.iter().copied())).chain(start).chain(end).collect();
    let extent = |only: Option<&HashSet<u64>>| {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for p in model.pieces.iter().filter(|p| only.is_none_or(|s| s.contains(&model.part_names[p.part]))).flat_map(|p| &p.positions) {
            lo = lo.min(p[2]);
            hi = hi.max(p[2]);
        }
        (lo, hi)
    };
    let (mut z_lo, mut z_hi) = extent(Some(&middle));
    if z_lo >= z_hi {
        (z_lo, z_hi) = extent(None);
    }
    if z_lo >= z_hi {
        return;
    }
    let scale = if sub.scale > 0.01 { sub.scale } else { 1.0 };
    // Length of one copy. A model file may lay its centre parts one after another
    // along z (a wall with `center1`, `center2`, `center3`; a concrete barrier with
    // 26 of them): then one copy is as long as one part, and a variation group
    // that lists several parts ("center13,center1,center2") is that many copies
    // in a row. Our own rule, read from the layout of the model files and their
    // definitions; the wiki does not spell it out.
    let part_extent = |part: u64| {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for p in model.pieces.iter().filter(|p| model.part_names[p.part] == part).flat_map(|p| &p.positions) {
            lo = lo.min(p[2]);
            hi = hi.max(p[2]);
        }
        (lo <= hi).then_some((lo, hi))
    };
    let singles: Vec<f64> = groups.iter().flat_map(|g| g.0.iter()).filter_map(|p| part_extent(*p)).map(|(lo, hi)| f64::from(hi - lo)).collect();
    let union = f64::from(z_hi - z_lo);
    let longest = singles.iter().copied().fold(0.0, f64::max);
    // Parts that share one place in the file keep the old measure.
    let apart = longest > 0.25 && longest < union * 0.7;
    let span = if apart { longest } else { union };
    let fixed = f64::from(sub.fixed_step);
    // The unlisted parts' own Z range: what a definition without variations repeats.
    let beside = {
        let (lo, hi) = extent(Some(&unlisted));
        (lo < hi).then_some((lo, hi))
    };
    let whole = beside.unwrap_or((z_lo, z_hi));
    let part_len = |part: u64| {
        if part == 0 {
            return Some(f64::from(whole.1 - whole.0));
        }
        model.part_names.contains(&part).then(|| part_extent(part).map_or(0.0, |(lo, hi)| f64::from(hi - lo)))
    };
    // What a group without length takes up: the item's step, else the shortest part of the model.
    let step = if fixed > 0.0 { fixed } else { model.part_names.iter().filter_map(|p| part_len(*p)).filter(|l| *l > 0.01).fold(f64::MAX, f64::min).min(union) };
    let mid = (dpos(a) + dpos(b)) * 0.5;
    // Bridge bottoms (`/bridge/*_bottom_*` models) dress the deck from below and are no obstacle: their pier
    // caps are laid at the scale of the item and can hang over a ramp that the map routes under the bridge
    // (Stockholm 24551, -48462; docs/ets2.md "Drivability pass 3"). Own class, so the obstacle build skips them.
    // Only the generic deck dressing and shallow slabs: curve definitions of both games (2026-12-06) hold six
    // such models. ETS2 has `un_generic_bridge_bottom_01` and `_02` with their `_one_sided` forms (their cap
    // part reaches 15.7 m down, the rest 1.7 m). ATS has `ca_train_bridge_1_bottom` (a slab 0.75 m deep) and
    // `ks_topeka_arcade_bridge_bottom_curve` (21.3 m of arches on piers), which stays an obstacle.
    let shallow = || model.pieces.iter().flat_map(|p| &p.positions).all(|p| p[1] > -3.0);
    // Tunnel tubes that ship no collision file: the game has no shape to stop a truck with, and maps lay them
    // with their legs inside driving lanes. Berlin to Dresden at 9649, -9136: `hw2_round_oneway_tunnel_it_blkw`
    // scaled 1.28 over four 4.5 m lanes, legs 0.9 m into the outer ones. Of the 85 models in ETS2's
    // `/model2/tunnel` three ship a `.pmc` (2026-12-06); those keep their obstacle.
    let open_tunnel = model.path.contains("/tunnel/") && !def.has_pmc;
    let decor = open_tunnel || model.path.contains("/bridge/") && model.path.contains("_bottom") && (model.path.contains("generic_bridge_bottom") || shallow());
    let key = ((mid.x / CELL).floor() as i32, (mid.z / CELL).floor() as i32, decor);
    let class = if decor { crate::build::MeshClass::Decor } else { crate::build::MeshClass::Item };
    let out = cells.entry(key).or_insert_with(|| Built::new(class, DVec3::new((f64::from(key.0) + 0.5) * CELL, 0.0, (f64::from(key.1) + 0.5) * CELL)));
    // Kept as a recipe (see `bent.rs`): the vertices are bent when the mesh is decoded.
    // Height offsets of the item (`height_offsets`, `initial_height_offset` in the map's curve item): the
    // mapper's heights along the curve, on top of the curve's own. Read as a line through evenly spaced
    // points, the first value one step in and the last at the curve's end (ours: at Duisburg -13541, -6076
    // a 10 m wall's 21 values are the curve's own rise of up to 0.87 m with the sign turned, the last one 0,
    // so the wall top lies level under the road it holds; without them it stood 0.8 m over the lanes). The
    // lists do not follow our copy count (a list can be older than the item's length), so they are not
    // tied to copies.
    let heights = &sub.height_offsets;
    let profiled = heights.iter().chain([&sub.initial_height_offset]).any(|h| h.abs() > 1e-4);
    let height_at = |t: f64| -> f64 {
        let x = t.clamp(0.0, 1.0) * heights.len() as f64;
        let i = (x.floor() as usize).min(heights.len().saturating_sub(1));
        let before = if i == 0 { sub.initial_height_offset } else { heights[i - 1] };
        let after = heights.get(i).copied().unwrap_or(before);
        f64::from(before) + f64::from(after - before) * (x - i as f64)
    };
    // The model's `+Z` runs along the curve from the first node to the last, so its `+X` lies to the
    // left of travel. The bend lays `-Z` forward and `+X` right, so the copies are bent on the curve
    // run backward: copy `k` from the start is copy `copies - 1 - k` there. Read from the map data, not
    // from a public text: at Barstow (-96180, 12113) a one-sided sidewalk (`us_sidewalk_driveway_curve`,
    // curb at x 0 to 0.5 m, slab to 2.3 m) lay on the road side of its line with the curb away from the
    // road, and the road's ground strip is painted with the "none" material for exactly the 2.3 m on
    // the other side of that line. Start parts sit at the low Z end of the files (see `lay_railing`).
    let back = curve.reversed();
    let mut params_of: HashMap<[u32; 5], u32> = HashMap::new();
    // Sub-curve flag bit 0 puts the model on the other side of the curve (spec item-collision-and-curves 2.1: the side
    // vector times minus one, offsets included). Done on a mirrored copy of the model, so the bend and the GPU path
    // stay as they are: x and the normals' x negated, winding turned back, own key in the piece memo.
    let mirrored: Model;
    let mirror = sub.flags & 1 != 0;
    let src: &Model = if mirror {
        let mut m = model.clone();
        m.path = format!("{}#mirror", m.path);
        for p in &mut m.pieces {
            p.positions.iter_mut().for_each(|v| v[0] = -v[0]);
            p.normals.iter_mut().for_each(|v| v[0] = -v[0]);
            p.indices.chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
        }
        mirrored = m;
        &mirrored
    } else {
        model
    };
    let (start_off_x, end_off_x) = if mirror { (-sub.start_offset[0], -sub.end_offset[0]) } else { (sub.start_offset[0], sub.end_offset[0]) };
    let pieces: Vec<Arc<SourcePiece>> = (0..src.pieces.len()).map(|i| memo.get(src, i)).collect();
    // Lays the parts `show` takes over the stretch `f0..f1` of the item (0 at the start node), their Z range
    // `lo..hi` filling it.
    let mut put = |show: &dyn Fn(u64) -> bool, (f0, f1): (f64, f64), (lo, hi): (f32, f32)| {
        // A flat card has no length of its own.
        let lo = lo.min(hi - 1e-3);
        let (copies, k, cover, z_hi, div) = cell(1.0 - f1, 1.0 - f0, lo, hi);
        let at = if profiled { (f0 * 1e6) as u32 } else { 0 };
        let params = *params_of.entry([copies, (cover as f32).to_bits(), z_hi.to_bits(), div.to_bits(), at]).or_insert_with(|| {
            // The up offset is linear along the whole curve, so a copy with its own heights gets its own
            // line: through the profile at the copy's two ends, carried out to the curve's ends.
            let (mut start_off, mut end_off) = ([start_off_x, sub.start_offset[1]], [end_off_x, sub.end_offset[1]]);
            if profiled {
                let (y0, y1) = (height_at(f0), height_at(f1));
                let slope = if f1 > f0 { (y1 - y0) / (f1 - f0) } else { 0.0 };
                start_off[1] += (y0 - slope * f0) as f32;
                end_off[1] += (y0 + slope * (1.0 - f0)) as f32;
            }
            out.bent.add_params(BendParams { kind: KIND_CURVE, copies, z_hi, div, scale, start_off: end_off, end_off: start_off, cover, curve: back, ..Default::default() })
        });
        for (i, piece) in model.pieces.iter().enumerate() {
            if show(model.part_names[piece.part]) {
                let Some(mat) = mats.get(piece.material) else { continue };
                out.bent.add(mat, params, &pieces[i], k);
            }
        }
    };
    if fixed <= 0.1 {
        for p in lay(layout_len, start, end, groups, sub.random_seed, &part_len, step, def.no_stretch) {
            let over = (p.from / layout_len, p.to / layout_len);
            if p.part == 0 {
                put(&|n| unlisted.contains(&n), over, whole);
                continue;
            }
            let Some(own) = part_extent(p.part) else { continue };
            put(&|n| n == p.part, over, own);
            // Unlisted parts keep their place beside the centre piece in the model file.
            if let Some(b) = beside.filter(|_| p.centre) {
                put(&|n| unlisted.contains(&n), over, (own.0.min(b.0), own.1.max(b.1)));
            }
        }
        return;
    }
    // `fixed_step` above 0: a piece every step, the start piece first and the end piece last (spec billboard 4).
    let copies = (len / fixed).round().clamp(1.0, MAX_PIECES as f64) as usize;
    let cover = (span / len).min(1.0 / copies as f64);
    let stretch_of = |at: usize| {
        let t0 = at.min(copies - 1) as f64 / copies as f64;
        (t0, t0 + cover)
    };
    let mut picker = Picker::new(groups, sub.random_seed);
    let mut k = 0usize;
    while k < copies {
        let chosen: Vec<u64> = match (k, start, end) {
            (0, Some(s), _) => vec![s],
            (_, _, Some(e)) if k + 1 == copies => vec![e],
            _ => picker.group().to_vec(),
        };
        put(&|n| unlisted.contains(&n) || !apart && chosen.contains(&n), stretch_of(k), (z_lo, z_hi));
        let mut used = 0usize;
        if apart {
            let mut last = (z_lo, z_hi);
            for part in &chosen {
                let own = part_extent(*part).filter(|(lo, hi)| f64::from(hi - lo) > span * 0.5);
                // A short part rides on the copy before it in its group.
                let Some(own) = own else {
                    put(&|n| n == *part, stretch_of(k + used.saturating_sub(1)), last);
                    continue;
                };
                // The last place is kept for the end piece.
                if k + used >= copies || (end.is_some() && used > 0 && k + used + 1 == copies) {
                    break;
                }
                put(&|n| n == *part, stretch_of(k + used), own);
                last = own;
                used += 1;
            }
        }
        k += used.max(1);
    }
}

/// A railing building model (`railing_model: true` in `def/world/building_model*.sii`).
///
/// Read from the game's model files (`railing_survey` example: ETS2 has 940
/// building models, 909 of them railings; ATS 505 and 433): the parts are named
/// `start`, `center` and `end`, each with a twin whose name carries `col`
/// (`startcol`, `center_coll`, `colend`). The twins are plain boxes with a
/// placeholder material: stand-ins for collision, not for drawing. In 491 of
/// the ETS2 models (142 in ATS) the three parts follow one another along Z (a 45 m file holding three 15 m
/// pieces); drawn whole, such a model overshoots a short row by two pieces.
/// Our own rule for those, since no public page describes it: a row is as many
/// pieces as fit its length, `start` first, `end` last, `center` between, each
/// stretched along the row to fill its share.
struct Railing {
    /// Parts drawn when the model is set down whole: all but the collision stand-ins.
    drawn: Vec<u64>,
    /// `start`, `center`, `end` with their Z ranges, when they follow one another.
    apart: Option<[(u64, f32, f32); 3]>,
}

impl Railing {
    fn of(m: &Model) -> Railing {
        let text: Vec<String> = m.part_names.iter().map(|t| wts_formats::token_text(*t)).collect();
        let drawn = (0..text.len()).filter(|&i| !text[i].contains("col") && m.shows(0, i)).map(|i| m.part_names[i]).collect();
        let range = |name: &str| {
            let i = text.iter().position(|t| t == name)?;
            let (lo, hi) = m.pieces.iter().filter(|p| p.part == i).flat_map(|p| &p.positions).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v[2]), hi.max(v[2])));
            (hi - lo > 0.05).then_some((m.part_names[i], lo, hi))
        };
        let apart = (|| {
            let three = [range("start")?, range("center")?, range("end")?];
            let short = three.iter().map(|r| r.2 - r.1).fold(f32::MAX, f32::min);
            let over = |a: (u64, f32, f32), b: (u64, f32, f32)| a.2.min(b.2) - a.1.max(b.1);
            (over(three[0], three[1]) < 0.1 * short && over(three[1], three[2]) < 0.1 * short && over(three[0], three[2]) < 0.1 * short).then_some(three)
        })();
        Railing { drawn, apart }
    }
}

/// Lays a railing model whose parts follow one another along the row from `a`
/// to `b` (see [`Railing`]). Each piece is rigid, upright, the model's X origin
/// on the row, and its `+Z` along the row at the middle of its share. `+Z`,
/// unlike the whole models above, on two findings: `start` lies at the low Z
/// end in 456 of the 491 ETS2 models with parts apart, and with `-Z` the 12 m
/// deep end piece of a Stockholm retaining wall (25909, -48498) stood across
/// the carriageway it runs beside.
fn lay_railing(a: &Node, b: &Node, len: f64, pmd: &str, look: u64, parts: &[(u64, f32, f32); 3], wants: &mut Vec<ModelWant>) {
    let piece = f64::from(parts[1].2 - parts[1].1);
    let n = ((len / piece).round() as usize).clamp(1, 2000);
    let share = len / n as f64;
    for k in 0..n {
        let (name, lo, hi) = match k {
            _ if n == 1 => parts[1],
            0 => parts[0],
            k if k + 1 == n => parts[2],
            _ => parts[1],
        };
        let (p, d) = hermite(a, b, ((k as f64 + 0.5) * share / len).clamp(0.0, 1.0));
        let rot = DQuat::from_rotation_y(d.x.atan2(d.z));
        let stretch = (share / f64::from(hi - lo)).clamp(0.25, 4.0);
        let pos = p - rot * DVec3::new(0.0, 0.0, f64::from(lo + hi) * 0.5 * stretch);
        wants.push(ModelWant {
            pmd: pmd.to_string(),
            look,
            variant: ONLY_PARTS,
            parts: vec![name],
            tints: Vec::new(),
            hide: Vec::new(), body: Body::Static,
            instance: Instance { position: pos.to_array(), basis: basis(rot.as_quat(), Vec3::new(1.0, 1.0, stretch as f32)) },
        });
    }
}

/// Collects every building, curve, sign and far model of `area`.
pub(crate) fn collect(vfs: &Vfs, jobs: &Jobs, sizes: Sizes<'_>, defs: &WorldDefs, map: &Loaded, area: Region, memo: &PieceMemo) -> Items {
    wts_trace::zone!("world items");
    let debug = std::env::var_os("WTS_ITEMS_DEBUG").is_some();
    let mut out = Items::default();
    // Pass 1: what each item wants.
    struct Bld<'a> {
        b: &'a wts_formats::map::items::Buildings,
        a: &'a Node,
        c: &'a Node,
    }
    struct Crv<'a> {
        c: &'a wts_formats::map::items::CurveMulti,
        a: &'a Node,
        d: &'a Node,
        /// Item flag bit 21: the item is a straight line between its nodes.
        straight: bool,
    }
    let mut buildings: Vec<Bld<'_>> = Vec::new();
    let mut curves: Vec<Crv<'_>> = Vec::new();
    let mut single_curves = Vec::new();
    let mut sign_builds: Vec<Built> = Vec::new();
    for item in &map.items {
        match &item.data {
            ItemData::Buildings(b) => {
                let (Some(a), Some(c)) = (map.node(b.node_uids[0]), map.node(b.node_uids[1])) else { continue };
                if area.holds_curve(node_position(a), node_position(c)) {
                    buildings.push(Bld { b, a, c });
                }
            }
            ItemData::Curve(c) => match &**c {
                wts_formats::map::items::Curve::Multi(m) => {
                    let (Some(a), Some(d)) = (map.node(m.node_uids[0]), map.node(m.node_uids[1])) else { continue };
                    if debug && curves.len() < 5 {
                        eprintln!("curve nodes {:?} mask {:#x} subs {}", m.node_uids, m.subcurve_mask, m.subcurves.len());
                    }
                    if area.holds_curve(node_position(a), node_position(d)) {
                        curves.push(Crv { c: m, a, d, straight: item.header.flags & STRAIGHT != 0 });
                    }
                }
                wts_formats::map::items::Curve::Single(s) => single_curves.push(s),
            },
            ItemData::Sign(s) => {
                let Some(node) = map.node(s.node_uid) else { continue };
                if !area.holds(node_position(node)) {
                    continue;
                }
                let token = s.model.to_string();
                let Some(u) = defs.signs.get(&token) else {
                    out.missing.insert(format!("sign def {token}"));
                    continue;
                };
                let Some(pmd) = u.get("model_desc") else { continue };
                if debug {
                    eprintln!("SIGN {pmd} at {:.0} {:.0}", node_position(node)[0], node_position(node)[2]);
                }
                let look = if s.look.0 != 0 { s.look.0 } else { u.get("look_name").map_or(0, wts_formats::token) };
                // The boards of a templated sign: shields, arrows, frames and text (signs.rs).
                let r = crate::signs::resolve(vfs, s, pmd);
                // One body for the sign, its stand and board panels: their masses add (spec world-content-2 22.4 item 2.1).
                let body = match sign_body(item.header.flags, u.get("dynamic"), u.get("mass")) {
                    Body::Free(kg) => Body::Free(kg + r.models.iter().map(|m| m.mass).sum::<f32>()),
                    b => b,
                };
                out.wants.push(ModelWant {
                    pmd: pmd.to_string(),
                    look,
                    variant: s.variant.0,
                    parts: Vec::new(),
                    tints: Vec::new(),
                    hide: Vec::new(),
                    body,
                    instance: Instance { position: node_position(node), basis: basis(dquat(node.rotation).as_quat(), Vec3::ONE) },
                });
                *out.counts.entry("Sign").or_default() += 1;
                if debug {
                    for p in &r.problems {
                        eprintln!("SIGN {pmd}: {p}");
                    }
                }
                // The template's posts and board panels, set in the sign model's frame. The stand is part of the
                // sign's body and the sign's flag wins (spec world-content-2 22.4 item 5).
                let rot = dquat(node.rotation).as_quat();
                let part_body = if matches!(body, Body::Free(_)) { Body::FreePart } else { body };
                for m in &r.models {
                    let at = DVec3::from(node_position(node)) + (rot * m.position).as_dvec3();
                    out.wants.push(ModelWant {
                        pmd: m.pmd.clone(),
                        look: wts_formats::token(&m.look),
                        variant: wts_formats::token(&m.variant),
                        parts: Vec::new(),
                        tints: Vec::new(),
                        hide: Vec::new(),
                        body: part_body,
                        instance: Instance { position: at.to_array(), basis: basis(rot * m.rotation, Vec3::ONE) },
                    });
                }
                if !r.quads.is_empty() {
                    let mut b = Built::new(crate::build::MeshClass::Item, DVec3::from(node_position(node)));
                    for q in &r.quads {
                        let batch = b.batches.entry(q.material.clone()).or_default();
                        let base = batch.pos.len() as u32;
                        let n = (rot * q.normal).to_array();
                        for (c, uv) in q.corners.iter().zip(q.uvs) {
                            batch.pos.push((rot * *c).to_array());
                            batch.nrm.push(n);
                            batch.uv.push(uv);
                        }
                        batch.idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
                    }
                    sign_builds.push(b);
                    *out.counts.entry("SignBoard").or_default() += 1;
                }
            }
            ItemData::FarModel(f) => {
                let anchor = f.node_uids.first().and_then(|u| map.node(*u));
                let Some(anchor) = anchor else { continue };
                if !area.holds(node_position(anchor)) {
                    continue;
                }
                // Node 0 is the item's own node, the centre of the rectangle the models are meant
                // to be seen from (`half_size`); model `i` stands at node `i + 1`. Every far-model
                // item of the stock map has one node more than models. Read as node `i`, the first
                // model stood on the centre, over the road, and the last one was never placed.
                let own = usize::from(f.node_uids.len() > f.models.len());
                for (i, e) in f.models.iter().enumerate() {
                    let Some(node) = f.node_uids.get(i + own).and_then(|u| map.node(*u)) else { continue };
                    let token = e.model.to_string();
                    let Some(pmd) = defs.far_models.get(&token).and_then(|u| u.get("model_desc")) else {
                        out.missing.insert(format!("far model {token}"));
                        continue;
                    };
                    let s = Vec3::new(e.scale.x, e.scale.y, e.scale.z);
                    let s = if s.length_squared() < 1e-6 { Vec3::ONE } else { s };
                    out.wants.push(ModelWant {
                        pmd: pmd.to_string(),
                        look: 0,
                        variant: 0,
                        parts: Vec::new(),
                        tints: Vec::new(),
                        hide: Vec::new(), body: Body::Static,
                        instance: Instance { position: node_position(node), basis: basis(dquat(node.rotation).as_quat(), s) },
                    });
                    *out.counts.entry("FarModel").or_default() += 1;
                }
            }
            _ => {}
        }
    }
    let _ = single_curves;
    // Road-side models (delineator posts): `road_posts.rs`.
    if std::env::var_os("WTS_NO_ROAD_POSTS").is_none() {
        let posts = crate::road_posts::collect(vfs, defs, map, &area, &mut out.wants);
        if posts > 0 {
            *out.counts.entry("RoadPost").or_default() += posts;
        }
    }
    // Buildings: models need their size, so cook them (the cache serves the world pass again).
    let bld_models: Vec<Vec<(String, u64)>> = buildings
        .iter()
        .map(|x| {
            let Some(s) = defs.building_schemes.get(&x.b.scheme.to_string()) else { return Vec::new() };
            // `player_limiter` schemes (invisible wall, dead end, direction
            // blocker) only stop the player; their models are editor markers.
            if s.get("player_limiter") == Some("true") {
                return Vec::new();
            }
            s.all("models")
                .filter_map(|m| defs.building_models.get(m.split_once('.').map_or(m, |p| p.1)))
                .filter_map(|u| u.get("model_desc").map(|p| (p.to_string(), u.get("look_name").map_or(0, wts_formats::token))))
                .collect()
        })
        .collect();
    // Railing models: which parts are drawn and whether they are laid one after another.
    let railing_paths: Vec<String> = buildings
        .iter()
        .filter_map(|x| defs.building_schemes.get(&x.b.scheme.to_string()))
        .flat_map(|s| s.all("models"))
        .filter_map(|m| defs.building_models.get(m.split_once('.').map_or(m, |p| p.1)))
        .filter(|u| u.get("railing_model") == Some("true"))
        .filter_map(|u| u.get("model_desc").map(str::to_string))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let railings: HashMap<&str, Railing> = railing_paths.iter().map(String::as_str).zip(jobs.map(&railing_paths, 4, &|p| Model::load(vfs, p).ok().map(|m| Railing::of(&m)))).filter_map(|(p, r)| Some((p, r?))).collect();
    let paths: Vec<String> = bld_models.iter().flatten().map(|m| m.0.clone()).collect::<HashSet<_>>().into_iter().collect();
    let sizes: HashMap<String, Option<([f32; 3], [f32; 3])>> =
        paths.iter().cloned().zip(jobs.map(&paths, 1, &|p| sizes(p))).collect();
    for (x, models) in buildings.iter().zip(&bld_models) {
        if models.is_empty() {
            if defs.building_schemes.contains_key(&x.b.scheme.to_string()) {
                continue; // invisible wall, dead end and the like
            }
            out.missing.insert(format!("building scheme {}", x.b.scheme));
            continue;
        }
        if debug {
            eprintln!("building scheme {} models {:?} len {:.1}", x.b.scheme, models, arc_length(x.a, x.c));
        }
        let len = arc_length(x.a, x.c);
        // Smallest model decides the grid; a mix of models alternates by seed.
        let mut at = 0.0;
        let mut k = 0u32;
        let mut guard = 0;
        let mut placed = false;
        while at < len - 0.05 && guard < 2000 {
            guard += 1;
            let (pmd, look) = &models[(rng(x.b.random_seed, k) * models.len() as f32) as usize % models.len()];
            k += 1;
            let Some(Some((min, max))) = sizes.get(pmd) else {
                out.missing.insert(format!("model {pmd}"));
                break;
            };
            let railing = railings.get(pmd.as_str());
            if let Some(parts) = railing.and_then(|r| r.apart.as_ref()) {
                lay_railing(x.a, x.c, len, pmd, *look, parts, &mut out.wants);
                placed = true;
                break;
            }
            let m_len = f64::from(max[2] - min[2]).max(0.5);
            let remaining = len - at;
            if remaining < m_len * 0.5 && placed {
                break;
            }
            let c = at + m_len * 0.5;
            let (p, d) = hermite(x.a, x.c, (c / len).clamp(0.0, 1.0));
            let yaw = (-d.x).atan2(-d.z);
            let rot = DQuat::from_rotation_y(yaw);
            let centre = DVec3::new(f64::from(min[0] + max[0]) * 0.5, 0.0, f64::from(min[2] + max[2]) * 0.5);
            let pos = p - rot * centre;
            out.wants.push(ModelWant {
                pmd: pmd.clone(),
                look: *look,
                // A railing model is drawn without its collision stand-ins.
                variant: if railing.is_some() { ONLY_PARTS } else { 0 },
                parts: railing.map_or(Vec::new(), |r| r.drawn.clone()),
                tints: Vec::new(),
                hide: Vec::new(), body: Body::Static,
                instance: Instance { position: pos.to_array(), basis: basis(rot.as_quat(), Vec3::ONE) },
            });
            placed = true;
            at += m_len;
        }
        if placed {
            *out.counts.entry("Buildings").or_default() += 1;
        }
    }
    // Curves: load each distinct curve model once, then bend per subcurve.
    let curve_tokens: Vec<String> = curves
        .iter()
        .flat_map(|c| c.c.subcurves.iter().map(|s| s.model.to_string()))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let loaded: Vec<Option<CurveDef>> = jobs.map(&curve_tokens, 1, &|t| {
        let u = defs.curve_models.get(t)?;
        let model = Model::load(vfs, u.get("model_desc")?).ok()?;
        let has_pmc = vfs.contains(&format!("{}.pmc", model.path.trim_start_matches('/').trim_end_matches(".pmd")));
        let variations: Vec<(String, Vec<(Vec<u64>, f32)>)> = entries(u, "variation").map(parse_variation).collect();
        let listed = variations.iter().flat_map(|v| v.1.iter().flat_map(|g| g.0.iter().copied())).chain(entries(u, "start_part").chain(entries(u, "end_part")).flat_map(parse_parts)).collect();
        let no_stretch = u.get("no_geometry_stretch").is_some_and(|v| v.trim() == "true");
        Some(CurveDef { model, variations, listed, no_stretch, has_pmc })
    });
    // Cook every piece of the curve models on the jobs; the bends below then only look them up.
    let all_pieces: Vec<(&Model, usize)> = loaded.iter().flatten().flat_map(|d| (0..d.model.pieces.len()).map(move |i| (&d.model, i))).collect();
    let _held: Vec<Arc<SourcePiece>> = jobs.map(&all_pieces, 4, &|(m, i)| memo.get(m, *i));
    let defs_by_token: HashMap<&String, &CurveDef> = curve_tokens.iter().zip(&loaded).filter_map(|(t, d)| d.as_ref().map(|d| (t, d))).collect();
    let mut cells: HashMap<(i32, i32, bool), Built> = HashMap::new();
    // Every curve item read, for the end-piece test against the items that meet at a node.
    let neighbours: HashMap<u64, &CurveMulti> = map
        .items
        .iter()
        .filter_map(|i| match &i.data {
            ItemData::Curve(c) => match &**c {
                wts_formats::map::items::Curve::Multi(m) => Some((i.header.uid, m)),
                wts_formats::map::items::Curve::Single(_) => None,
            },
            _ => None,
        })
        .collect();
    for c in &curves {
        let before = neighbours.get(&c.a.backward_item_uid).copied();
        let after = neighbours.get(&c.d.forward_item_uid).copied();
        // Node roll (spec item-collision-and-curves 6): the cross-section follows the nodes' up vectors.
        let curve = if c.straight { CurveRec::line(node_position(c.a), node_position(c.d)) } else { CurveRec::from_nodes(c.a, c.d) }.with_node_roll(c.a, c.d);
        let len = if c.straight { dpos(c.a).distance(dpos(c.d)) } else { arc_length(c.a, c.d) };
        if len < 0.5 {
            continue;
        }
        let mut any = false;
        let slots = (0..4u32).filter(|k| c.c.subcurve_mask & (1 << k) != 0);
        for (k, s) in slots.zip(&c.c.subcurves) {
            let token = s.model.to_string();
            let start = Some(s.first_part.0).filter(|p| *p != 0 && !joined(before, Some(c.c), k));
            let end = Some(s.last_part.0).filter(|p| *p != 0 && !joined(Some(c.c), after, k));
            let stored = f64::from(c.c.length);
            let Some(def) = defs_by_token.get(&token) else {
                if defs.curve_models.get(&token).is_some_and(|u| u.get("model_desc").is_none()) {
                    continue; // vegetation-only curve
                }
                out.missing.insert(format!("curve model {token}"));
                continue;
            };
            if std::env::var("WTS_ITEMS_SKIP").is_ok_and(|k| def.model.path.contains(&k)) {
                continue;
            }
            if debug {
                eprintln!("CURVE {token} {} at {:.0} {:.0} len {:.1} look {} fixed {} scale {} flags {:#x} stretch {} first {} last {} centre {} start_off {:?} end_off {:?} h0 {} heights {:?} end {:.1} {:.1} {:.1}", def.model.path, dpos(c.a).x, dpos(c.a).z, len, s.look, s.fixed_step, s.scale, s.flags, s.stretch_coef, s.first_part, s.last_part, s.center_part_variation, s.start_offset, s.end_offset, s.initial_height_offset, s.height_offsets, dpos(c.d).x, dpos(c.d).y, dpos(c.d).z);
            }
            bend_curve(c.a, c.d, curve, len, def, s.look.0, s, if stored > 0.5 { stored } else { len }, start, end, memo, &mut cells);
            any = true;
        }
        if any {
            *out.counts.entry("Curve").or_default() += 1;
        }
    }
    let mut cells: Vec<_> = cells.into_iter().collect();
    cells.sort_by_key(|c| c.0);
    out.builds = cells.into_iter().map(|c| c.1).collect();
    out.builds.extend(sign_builds);
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_body_follows_spec_22_4() {
        assert_eq!(sign_body(0, Some("true"), Some("50")), Body::Free(50.0));
        assert_eq!(sign_body(0, Some("true"), None), Body::Free(SIGN_DEFAULT_MASS));
        assert_eq!(sign_body(0, Some("false"), Some("50")), Body::Static);
        assert_eq!(sign_body(0, None, None), Body::Static);
        assert_eq!(sign_body(SIGN_NO_COLLISION, Some("true"), Some("50")), Body::None);
        assert_eq!(sign_body(SIGN_NO_COLLISION, Some("false"), None), Body::None);
    }

    const START: u64 = 1;
    const MID: u64 = 2;
    const END: u64 = 3;

    fn curve(mask: u32, subs: &[(&str, u32)]) -> CurveMulti {
        let subcurves = subs.iter().map(|&(model, flags)| Subcurve { model: model.parse().unwrap(), flags, ..Default::default() }).collect();
        CurveMulti { subcurve_mask: mask, subcurves, ..Default::default() }
    }

    fn len_of(p: u64) -> Option<f64> {
        match p {
            START => Some(2.0),
            MID => Some(3.0),
            END => Some(1.0),
            _ => None,
        }
    }

    fn laid(len: f64, start: Option<u64>, end: Option<u64>, no_stretch: bool) -> Vec<(u64, f64, f64)> {
        let groups = [(vec![MID], 1.0)];
        let r = |x: f64| (x * 1e6).round() / 1e6;
        lay(len, start, end, &groups, 7, &len_of, 1.0, no_stretch).iter().map(|p| (p.part, r(p.from), r(p.to))).collect()
    }

    #[test]
    fn curves_join_on_the_same_model_in_the_same_slot() {
        let a = curve(0b01, &[("rail", 0)]);
        let b = curve(0b11, &[("rail", 0), ("fence", 0)]);
        assert!(joined(Some(&a), Some(&b), 0));
        // Slot 1 is not in use in `a`; a missing neighbour never joins.
        assert!(!joined(Some(&a), Some(&b), 1));
        assert!(!joined(None, Some(&b), 0));
        assert!(!joined(Some(&a), None, 0));
        // Slots, not list places: slot 1 of `b` is the fence.
        let c = curve(0b10, &[("fence", 0)]);
        assert!(joined(Some(&b), Some(&c), 1));
        assert!(!joined(Some(&a), Some(&c), 0));
        // Flag bit 31 of the first of the two breaks the join, of the second does not.
        let cut = curve(0b01, &[("rail", 1 << 31)]);
        assert!(!joined(Some(&cut), Some(&a), 0));
        assert!(joined(Some(&a), Some(&cut), 0));
    }

    #[test]
    fn end_pieces_keep_their_length_and_the_centre_fills_the_rest() {
        // 11 m: start 2, end 1, 8 m for centres of 3 m: three of them, each shrunk to 8/3 m.
        let got = laid(11.0, Some(START), Some(END), false);
        assert_eq!(got.iter().map(|p| p.0).collect::<Vec<_>>(), [START, MID, MID, MID, END]);
        assert_eq!((got[0].1, got[0].2), (0.0, 2.0));
        assert_eq!((got[4].1, got[4].2), (10.0, 11.0));
        assert!((got[1].2 - got[1].1 - 8.0 / 3.0).abs() < 1e-5);
    }

    #[test]
    fn an_end_without_a_part_gets_centre_pieces() {
        // Empty or joined (`None`) and a name the model does not have: no end piece.
        assert_eq!(laid(9.0, None, None, false), [(MID, 0.0, 3.0), (MID, 3.0, 6.0), (MID, 6.0, 9.0)]);
        assert_eq!(laid(9.0, Some(99), Some(99), false), laid(9.0, None, None, false));
        // Nothing is left after the start piece: no end piece.
        assert_eq!(laid(2.0, Some(START), Some(END), false), [(START, 0.0, 2.0)]);
    }

    #[test]
    fn no_geometry_stretch_stops_before_a_piece_that_does_not_fit() {
        // 8 m: two centres of 3 m, the third is longer than 1.05 x the 2 m left.
        assert_eq!(laid(8.0, None, None, true), [(MID, 0.0, 3.0), (MID, 3.0, 6.0)]);
        // 8.9 m: the third fits within 5% and all three shrink.
        let got = laid(8.9, None, None, true);
        assert_eq!(got.len(), 3);
        assert!((got[2].2 - 8.9).abs() < 1e-5);
    }

    #[test]
    fn centre_groups_come_from_the_items_own_mt19937_stream() {
        let groups = [(vec![MID], 1.0), (vec![END], 3.0)];
        let mut mt = Mt19937::new(1234);
        let mut picker = Picker::new(&groups, 1234);
        for _ in 0..64 {
            assert_eq!(picker.group(), if mt.unit() < 0.25 { [MID] } else { [END] });
        }
        // A group is laid in its written order and cut as soon as the length is used up.
        let both = [(vec![MID, END], 1.0)];
        let got = lay(7.0, None, None, &both, 0, &len_of, 1.0, false);
        assert_eq!(got.iter().map(|p| p.part).collect::<Vec<_>>(), [MID, END, MID]);
    }

    #[test]
    fn a_bent_copy_covers_the_stretch_it_was_given() {
        for (s0, s1) in [(0.0, 0.25), (0.25, 0.5), (0.0, 0.18), (0.18, 0.41), (0.45, 0.55), (0.9, 1.0), (0.0, 1.0)] {
            let (n, k, cover, z_hi, div) = cell(s0, s1, -2.0, 1.0);
            // The same sum as `BendParams::bend`, at the piece's two Z ends.
            let t = |z: f32| f64::from(k) / f64::from(n) + f64::from(((z_hi - z) / div).clamp(0.0, 1.0)) * cover;
            assert!((t(1.0) - s0).abs() < 1e-5 && (t(-2.0) - s1).abs() < 1e-5, "{s0} {s1}: {} {}", t(1.0), t(-2.0));
            assert!(cover * f64::from(n) <= 1.0 + 1e-6, "{s0} {s1}: outside its culling cell");
        }
        // Equal pieces that fill the curve share one record, as before.
        let a = cell(0.0, 0.25, -2.0, 1.0);
        let b = cell(0.5, 0.75, -2.0, 1.0);
        assert_eq!((a.0, a.2, a.3, a.4), (b.0, b.2, b.3, b.4));
        assert_eq!((a.1, b.1), (0, 2));
    }
}

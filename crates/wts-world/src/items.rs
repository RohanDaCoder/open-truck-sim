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
//! - Curve: each subcurve bends its model like a road template (see
//!   `build::bend_template`): copies of the model length along the curve, the start
//!   and end copies using the start/end parts, the middle copies a part of the
//!   centre variation picked by weight from the item's seed. `scale` scales width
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
use wts_formats::map::kdop::node_position;
use wts_formats::map::{ItemData, Node};
use wts_formats::model::Model;
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;

use std::sync::Arc;

use crate::bent::{BendParams, CurveRec, KIND_CURVE, PieceMemo, SourcePiece};
use crate::build::{
    Built, Instance, ModelWant, ONLY_PARTS, Region, Sizes, basis, dpos, dquat, hermite,
};
use crate::map::Loaded;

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

/// Cell size for merging bent curve meshes (metres).
const CELL: f64 = 256.0;

fn rng(seed: u32, k: u32) -> f32 {
    let mut x = u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ u64::from(k).wrapping_mul(0xD1B5_4A32_D192_ED03);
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
            (
                parts
                    .split(',')
                    .map(|p| wts_formats::token(p.trim()))
                    .collect(),
                w.trim().parse().unwrap_or(1.0),
            )
        })
        .collect();
    (name, groups)
}

/// The entries of an array key without the count line some definitions carry
/// (`variation: 15` before `variation[0]`), so the lists stay index for index.
fn entries<'a>(u: &'a wts_formats::sii::Unit, key: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    u.all(key)
        .filter(|s| !s.trim().bytes().all(|b| b.is_ascii_digit()))
}

/// Splits `"start1 | start2"` into its part names: the start (or end) parts one
/// variation may use.
fn parse_parts(s: &str) -> Vec<u64> {
    s.split('|')
        .map(|p| wts_formats::token(p.trim()))
        .filter(|t| *t != 0)
        .collect()
}

struct CurveDef {
    model: Model,
    variations: Vec<(String, Vec<(Vec<u64>, f32)>)>,
    /// Start parts per variation (same index as `variations`), each a list to pick from.
    start: Vec<Vec<u64>>,
    /// End parts per variation.
    end: Vec<Vec<u64>>,
    /// The model ships a `.pmc` collision file.
    has_pmc: bool,
}

impl CurveDef {
    /// Index of the variation an item's centre token names, else the first that is
    /// not a start or end list.
    fn variation(&self, center: u64) -> Option<usize> {
        self.variations
            .iter()
            .position(|v| center != 0 && wts_formats::token(&v.0) == center)
            .or_else(|| {
                self.variations
                    .iter()
                    .position(|v| v.0 != "start" && v.0 != "end")
            })
    }

    /// The start (or end) parts of variation `vi`; a definition with one list for
    /// all variations has only the first.
    fn ends<'a>(lists: &'a [Vec<u64>], vi: Option<usize>) -> &'a [u64] {
        vi.and_then(|vi| lists.get(vi))
            .filter(|l| !l.is_empty())
            .or(lists.first())
            .map_or(&[], Vec::as_slice)
    }

    /// Every part the variation named by `center` can show: its centre groups, its
    /// start and end parts, and the parts no list names.
    fn variation_parts(&self, center: u64) -> HashSet<u64> {
        let named: HashSet<u64> = self
            .variations
            .iter()
            .flat_map(|v| v.1.iter().flat_map(|g| g.0.iter().copied()))
            .chain(self.start.iter().flatten().copied())
            .chain(self.end.iter().flatten().copied())
            .collect();
        let vi = self.variation(center);
        let mut out: HashSet<u64> = self
            .model
            .part_names
            .iter()
            .copied()
            .filter(|p| !named.contains(p))
            .collect();
        out.extend(vi.into_iter().flat_map(|vi| {
            self.variations[vi]
                .1
                .iter()
                .flat_map(|g| g.0.iter().copied())
        }));
        out.extend(
            Self::ends(&self.start, vi)
                .iter()
                .chain(Self::ends(&self.end, vi))
                .copied(),
        );
        out
    }

    /// Parts to show for copy `k` of `n`.
    fn parts(
        &self,
        k: usize,
        n: usize,
        first: u64,
        last: u64,
        center: u64,
        seed: u32,
    ) -> (HashSet<u64>, Vec<u64>) {
        let named: HashSet<u64> = self
            .variations
            .iter()
            .flat_map(|v| v.1.iter().flat_map(|g| g.0.iter().copied()))
            .chain(self.start.iter().flatten().copied())
            .chain(self.end.iter().flatten().copied())
            .collect();
        let mut out: HashSet<u64> = self
            .model
            .part_names
            .iter()
            .copied()
            .filter(|p| !named.contains(p))
            .collect();
        let find = |t: u64, fallback: &str| -> Option<usize> {
            self.variations
                .iter()
                .position(|v| wts_formats::token(&v.0) == t && t != 0)
                .or_else(|| self.variations.iter().position(|v| v.0 == fallback))
        };
        let pick = |vi: usize, r: f32| -> Vec<u64> {
            let groups = &self.variations[vi].1;
            let total: f32 = groups.iter().map(|g| g.1.max(0.0)).sum();
            let mut x = r * total;
            for g in groups {
                x -= g.1.max(0.0);
                if x <= 0.0 {
                    return g.0.clone();
                }
            }
            groups.last().map(|g| g.0.clone()).unwrap_or_default()
        };
        let r = rng(seed, k as u32);
        let centre = find(center, "").or_else(|| self.variation(center));
        let of = |lists: &[Vec<u64>]| -> Option<u64> {
            let list = Self::ends(lists, centre);
            list.get(((r * list.len() as f32) as usize).min(list.len().saturating_sub(1)))
                .copied()
        };
        let mut chosen: Vec<u64> = Vec::new();
        if k == 0 && n > 1 {
            if first != 0 && self.model.part_names.contains(&first) {
                chosen.push(first);
            } else if let Some(s) = of(&self.start) {
                chosen.push(s);
            } else if let Some(vi) = find(first, "start") {
                chosen = pick(vi, r);
            }
        } else if k + 1 == n && n > 1 {
            if last != 0 && self.model.part_names.contains(&last) {
                chosen.push(last);
            } else if let Some(e) = of(&self.end) {
                chosen.push(e);
            } else if let Some(vi) = find(last, "end") {
                chosen = pick(vi, r);
            }
        }
        if chosen.is_empty() {
            if let Some(vi) = centre {
                chosen = pick(vi, r);
            }
        }
        out.extend(chosen.iter().copied());
        (out, chosen)
    }
}

#[allow(clippy::too_many_arguments)]
fn bend_curve(
    a: &Node,
    b: &Node,
    curve: CurveRec,
    len: f64,
    def: &CurveDef,
    look: u64,
    sub: &wts_formats::map::items::Subcurve,
    memo: &PieceMemo,
    cells: &mut HashMap<(i32, i32, bool), Built>,
) {
    let model = &def.model;
    let Some(mats) = model.desc.materials.get(model.look_index(look)) else {
        return;
    };
    // One copy is as long as the parts this item's variation can show. A model that
    // holds variations of different lengths (1 m and 6 m lines in one file) must not
    // be measured over all of them, or the short ones leave gaps.
    let middle = def.variation_parts(sub.center_part_variation.0);
    let extent = |only: Option<&HashSet<u64>>| {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for p in model
            .pieces
            .iter()
            .filter(|p| only.is_none_or(|s| s.contains(&model.part_names[p.part])))
            .flat_map(|p| &p.positions)
        {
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
        for p in model
            .pieces
            .iter()
            .filter(|p| model.part_names[p.part] == part)
            .flat_map(|p| &p.positions)
        {
            lo = lo.min(p[2]);
            hi = hi.max(p[2]);
        }
        (lo < hi).then_some((lo, hi))
    };
    let singles: Vec<f64> = def
        .variation(sub.center_part_variation.0)
        .into_iter()
        .flat_map(|vi| def.variations[vi].1.iter())
        .flat_map(|g| g.0.iter())
        .filter_map(|p| part_extent(*p))
        .map(|(lo, hi)| f64::from(hi - lo))
        .collect();
    let union = f64::from(z_hi - z_lo);
    let longest = singles.iter().copied().fold(0.0, f64::max);
    // Parts that share one place in the file keep the old measure.
    let apart = longest > 0.25 && longest < union * 0.7;
    let span = if apart { longest } else { union };
    let fixed = f64::from(sub.fixed_step);
    let copies = if fixed > 0.1 {
        (len / fixed).round() as usize
    } else {
        (len / span).round() as usize
    }
    .clamp(1, 4000);
    let cover = if fixed > 0.1 {
        (span / len).min(1.0 / copies as f64)
    } else {
        1.0 / copies as f64
    };
    let mid = (dpos(a) + dpos(b)) * 0.5;
    // Bridge bottoms (`/bridge/*_bottom_*` models) dress the deck from below and are no obstacle: their pier
    // caps are laid at the scale of the item and can hang over a ramp that the map routes under the bridge
    // (Stockholm 24551, -48462; docs/ets2.md "Drivability pass 3"). Own class, so the obstacle build skips them.
    // Only the generic deck dressing and shallow slabs: curve definitions of both games (2026-12-06) hold six
    // such models. ETS2 has `un_generic_bridge_bottom_01` and `_02` with their `_one_sided` forms (their cap
    // part reaches 15.7 m down, the rest 1.7 m). ATS has `ca_train_bridge_1_bottom` (a slab 0.75 m deep) and
    // `ks_topeka_arcade_bridge_bottom_curve` (21.3 m of arches on piers), which stays an obstacle.
    let shallow = || {
        model
            .pieces
            .iter()
            .flat_map(|p| &p.positions)
            .all(|p| p[1] > -3.0)
    };
    // Tunnel tubes that ship no collision file: the game has no shape to stop a truck with, and maps lay them
    // with their legs inside driving lanes. Berlin to Dresden at 9649, -9136: `hw2_round_oneway_tunnel_it_blkw`
    // scaled 1.28 over four 4.5 m lanes, legs 0.9 m into the outer ones. Of the 85 models in ETS2's
    // `/model2/tunnel` three ship a `.pmc` (2026-12-06); those keep their obstacle.
    let open_tunnel = model.path.contains("/tunnel/") && !def.has_pmc;
    let decor = open_tunnel
        || model.path.contains("/bridge/")
            && model.path.contains("_bottom")
            && (model.path.contains("generic_bridge_bottom") || shallow());
    let key = (
        (mid.x / CELL).floor() as i32,
        (mid.z / CELL).floor() as i32,
        decor,
    );
    let class = if decor {
        crate::build::MeshClass::Decor
    } else {
        crate::build::MeshClass::Item
    };
    let out = cells.entry(key).or_insert_with(|| {
        Built::new(
            class,
            DVec3::new(
                (f64::from(key.0) + 0.5) * CELL,
                0.0,
                (f64::from(key.1) + 0.5) * CELL,
            ),
        )
    });
    // Kept as a recipe (see `bent.rs`): the vertices are bent when the mesh is decoded.
    // Height offsets of the item (`height_offsets`, `initial_height_offset` in the map's curve item): the
    // mapper's heights along the curve, on top of the curve's own. Read as a line through evenly spaced
    // points, the first value one step in and the last at the curve's end (ours: at Duisburg -13541, -6076
    // a 10 m wall's 21 values are the curve's own rise of up to 0.87 m with the sign turned, the last one 0,
    // so the wall top lies level under the road it holds; without them it stood 0.8 m over the lanes). The
    // lists do not follow our copy count (a list can be older than the item's length), so they are not
    // tied to copies.
    let heights = &sub.height_offsets;
    let profiled = heights
        .iter()
        .chain([&sub.initial_height_offset])
        .any(|h| h.abs() > 1e-4);
    let height_at = |t: f64| -> f64 {
        let x = t.clamp(0.0, 1.0) * heights.len() as f64;
        let i = (x.floor() as usize).min(heights.len().saturating_sub(1));
        let before = if i == 0 {
            sub.initial_height_offset
        } else {
            heights[i - 1]
        };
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
    let mut params_of: HashMap<(u32, u32, u32), u32> = HashMap::new();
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
    let (start_off_x, end_off_x) = if mirror {
        (-sub.start_offset[0], -sub.end_offset[0])
    } else {
        (sub.start_offset[0], sub.end_offset[0])
    };
    let pieces: Vec<Arc<SourcePiece>> = (0..src.pieces.len()).map(|i| memo.get(src, i)).collect();
    let mut k = 0usize;
    while k < copies {
        let (show, chosen) = def.parts(
            k,
            copies,
            sub.first_part.0,
            sub.last_part.0,
            sub.center_part_variation.0,
            sub.random_seed,
        );
        let mut put = |part: Option<u64>, at: usize, (lo, hi): (f32, f32)| {
            let params = *params_of
                .entry((
                    lo.to_bits(),
                    hi.to_bits(),
                    if profiled { at as u32 } else { 0 },
                ))
                .or_insert_with(|| {
                    // The up offset is linear along the whole curve, so a copy with its own heights gets its own
                    // line: through the profile at the copy's two ends, carried out to the curve's ends.
                    let (mut start_off, mut end_off) = (
                        [start_off_x, sub.start_offset[1]],
                        [end_off_x, sub.end_offset[1]],
                    );
                    if profiled {
                        let t0 = at as f64 / copies as f64;
                        let t1 = (t0 + cover).min(1.0);
                        let (y0, y1) = (height_at(t0), height_at(t1));
                        let slope = if t1 > t0 { (y1 - y0) / (t1 - t0) } else { 0.0 };
                        start_off[1] += (y0 - slope * t0) as f32;
                        end_off[1] += (y0 + slope * (1.0 - t0)) as f32;
                    }
                    out.bent.add_params(BendParams {
                        kind: KIND_CURVE,
                        copies: copies as u32,
                        z_hi: hi,
                        div: hi - lo,
                        scale,
                        start_off: end_off,
                        end_off: start_off,
                        cover,
                        curve: back,
                        ..Default::default()
                    })
                });
            for (i, piece) in model.pieces.iter().enumerate() {
                let name = model.part_names[piece.part];
                // `None`: every shown part that the group did not pick.
                if part.map_or(
                    show.contains(&name) && (!apart || !chosen.contains(&name)),
                    |p| p == name,
                ) {
                    let Some(mat) = mats.get(piece.material) else {
                        continue;
                    };
                    out.bent.add(
                        mat,
                        params,
                        &pieces[i],
                        (copies - 1 - at.min(copies - 1)) as u32,
                    );
                }
            }
        };
        put(None, k, (z_lo, z_hi));
        let mut used = 0usize;
        if apart {
            let mut last = (z_lo, z_hi);
            for part in &chosen {
                let own = part_extent(*part).filter(|(lo, hi)| f64::from(hi - lo) > span * 0.5);
                // A short part rides on the copy before it in its group.
                let Some(own) = own else {
                    put(Some(*part), k + used.saturating_sub(1), last);
                    continue;
                };
                // The last place is kept for the end part.
                if k + used >= copies || (used > 0 && k + used + 1 == copies) {
                    break;
                }
                put(Some(*part), k + used, own);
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
        let text: Vec<String> = m
            .part_names
            .iter()
            .map(|t| wts_formats::token_text(*t))
            .collect();
        let drawn = (0..text.len())
            .filter(|&i| !text[i].contains("col") && m.shows(0, i))
            .map(|i| m.part_names[i])
            .collect();
        let range = |name: &str| {
            let i = text.iter().position(|t| t == name)?;
            let (lo, hi) = m
                .pieces
                .iter()
                .filter(|p| p.part == i)
                .flat_map(|p| &p.positions)
                .fold((f32::MAX, f32::MIN), |(lo, hi), v| {
                    (lo.min(v[2]), hi.max(v[2]))
                });
            (hi - lo > 0.05).then_some((m.part_names[i], lo, hi))
        };
        let apart = (|| {
            let three = [range("start")?, range("center")?, range("end")?];
            let short = three.iter().map(|r| r.2 - r.1).fold(f32::MAX, f32::min);
            let over = |a: (u64, f32, f32), b: (u64, f32, f32)| a.2.min(b.2) - a.1.max(b.1);
            (over(three[0], three[1]) < 0.1 * short
                && over(three[1], three[2]) < 0.1 * short
                && over(three[0], three[2]) < 0.1 * short)
                .then_some(three)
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
fn lay_railing(
    a: &Node,
    b: &Node,
    len: f64,
    pmd: &str,
    look: u64,
    parts: &[(u64, f32, f32); 3],
    wants: &mut Vec<ModelWant>,
) {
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
            hide: Vec::new(),
            instance: Instance {
                position: pos.to_array(),
                basis: basis(rot.as_quat(), Vec3::new(1.0, 1.0, stretch as f32)),
            },
        });
    }
}

/// Collects every building, curve, sign and far model of `area`.
pub(crate) fn collect(
    vfs: &Vfs,
    jobs: &Jobs,
    sizes: Sizes<'_>,
    defs: &WorldDefs,
    map: &Loaded,
    area: Region,
    memo: &PieceMemo,
) -> Items {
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
                let (Some(a), Some(c)) = (map.node(b.node_uids[0]), map.node(b.node_uids[1]))
                else {
                    continue;
                };
                if area.holds_curve(node_position(a), node_position(c)) {
                    buildings.push(Bld { b, a, c });
                }
            }
            ItemData::Curve(c) => match &**c {
                wts_formats::map::items::Curve::Multi(m) => {
                    let (Some(a), Some(d)) = (map.node(m.node_uids[0]), map.node(m.node_uids[1]))
                    else {
                        continue;
                    };
                    if debug && curves.len() < 5 {
                        eprintln!(
                            "curve nodes {:?} mask {:#x} subs {}",
                            m.node_uids,
                            m.subcurve_mask,
                            m.subcurves.len()
                        );
                    }
                    if area.holds_curve(node_position(a), node_position(d)) {
                        curves.push(Crv {
                            c: m,
                            a,
                            d,
                            straight: item.header.flags & STRAIGHT != 0,
                        });
                    }
                }
                wts_formats::map::items::Curve::Single(s) => single_curves.push(s),
            },
            ItemData::Sign(s) => {
                let Some(node) = map.node(s.node_uid) else {
                    continue;
                };
                if !area.holds(node_position(node)) {
                    continue;
                }
                let token = s.model.to_string();
                let Some(u) = defs.signs.get(&token) else {
                    out.missing.insert(format!("sign def {token}"));
                    continue;
                };
                let Some(pmd) = u.get("model_desc") else {
                    continue;
                };
                if debug {
                    eprintln!(
                        "SIGN {pmd} at {:.0} {:.0}",
                        node_position(node)[0],
                        node_position(node)[2]
                    );
                }
                let look = if s.look.0 != 0 {
                    s.look.0
                } else {
                    u.get("look_name").map_or(0, wts_formats::token)
                };
                out.wants.push(ModelWant {
                    pmd: pmd.to_string(),
                    look,
                    variant: s.variant.0,
                    parts: Vec::new(),
                    tints: Vec::new(),
                    hide: Vec::new(),
                    instance: Instance {
                        position: node_position(node),
                        basis: basis(dquat(node.rotation).as_quat(), Vec3::ONE),
                    },
                });
                *out.counts.entry("Sign").or_default() += 1;
                // The boards of a templated sign: shields, arrows, frames and text (signs.rs).
                let r = crate::signs::resolve(vfs, s, pmd);
                if debug {
                    for p in &r.problems {
                        eprintln!("SIGN {pmd}: {p}");
                    }
                }
                // The template's posts and board panels, set in the sign model's frame.
                let rot = dquat(node.rotation).as_quat();
                for m in &r.models {
                    let at = DVec3::from(node_position(node)) + (rot * m.position).as_dvec3();
                    out.wants.push(ModelWant {
                        pmd: m.pmd.clone(),
                        look: wts_formats::token(&m.look),
                        variant: wts_formats::token(&m.variant),
                        parts: Vec::new(),
                        tints: Vec::new(),
                        hide: Vec::new(),
                        instance: Instance {
                            position: at.to_array(),
                            basis: basis(rot * m.rotation, Vec3::ONE),
                        },
                    });
                }
                if !r.quads.is_empty() {
                    let mut b = Built::new(
                        crate::build::MeshClass::Item,
                        DVec3::from(node_position(node)),
                    );
                    for q in &r.quads {
                        let batch = b.batches.entry(q.material.clone()).or_default();
                        let base = batch.pos.len() as u32;
                        let n = (rot * q.normal).to_array();
                        for (c, uv) in q.corners.iter().zip(q.uvs) {
                            batch.pos.push((rot * *c).to_array());
                            batch.nrm.push(n);
                            batch.uv.push(uv);
                        }
                        batch.idx.extend_from_slice(&[
                            base,
                            base + 1,
                            base + 2,
                            base,
                            base + 2,
                            base + 3,
                        ]);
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
                    let Some(node) = f.node_uids.get(i + own).and_then(|u| map.node(*u)) else {
                        continue;
                    };
                    let token = e.model.to_string();
                    let Some(pmd) = defs
                        .far_models
                        .get(&token)
                        .and_then(|u| u.get("model_desc"))
                    else {
                        out.missing.insert(format!("far model {token}"));
                        continue;
                    };
                    let s = Vec3::new(e.scale.x, e.scale.y, e.scale.z);
                    let s = if s.length_squared() < 1e-6 {
                        Vec3::ONE
                    } else {
                        s
                    };
                    out.wants.push(ModelWant {
                        pmd: pmd.to_string(),
                        look: 0,
                        variant: 0,
                        parts: Vec::new(),
                        tints: Vec::new(),
                        hide: Vec::new(),
                        instance: Instance {
                            position: node_position(node),
                            basis: basis(dquat(node.rotation).as_quat(), s),
                        },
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
            let Some(s) = defs.building_schemes.get(&x.b.scheme.to_string()) else {
                return Vec::new();
            };
            // `player_limiter` schemes (invisible wall, dead end, direction
            // blocker) only stop the player; their models are editor markers.
            if s.get("player_limiter") == Some("true") {
                return Vec::new();
            }
            s.all("models")
                .filter_map(|m| {
                    defs.building_models
                        .get(m.split_once('.').map_or(m, |p| p.1))
                })
                .filter_map(|u| {
                    u.get("model_desc").map(|p| {
                        (
                            p.to_string(),
                            u.get("look_name").map_or(0, wts_formats::token),
                        )
                    })
                })
                .collect()
        })
        .collect();
    // Railing models: which parts are drawn and whether they are laid one after another.
    let railing_paths: Vec<String> = buildings
        .iter()
        .filter_map(|x| defs.building_schemes.get(&x.b.scheme.to_string()))
        .flat_map(|s| s.all("models"))
        .filter_map(|m| {
            defs.building_models
                .get(m.split_once('.').map_or(m, |p| p.1))
        })
        .filter(|u| u.get("railing_model") == Some("true"))
        .filter_map(|u| u.get("model_desc").map(str::to_string))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let railings: HashMap<&str, Railing> = railing_paths
        .iter()
        .map(String::as_str)
        .zip(jobs.map(&railing_paths, 4, &|p| {
            Model::load(vfs, p).ok().map(|m| Railing::of(&m))
        }))
        .filter_map(|(p, r)| Some((p, r?)))
        .collect();
    let paths: Vec<String> = bld_models
        .iter()
        .flatten()
        .map(|m| m.0.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let sizes: HashMap<String, Option<([f32; 3], [f32; 3])>> = paths
        .iter()
        .cloned()
        .zip(jobs.map(&paths, 1, &|p| sizes(p)))
        .collect();
    for (x, models) in buildings.iter().zip(&bld_models) {
        if models.is_empty() {
            if defs.building_schemes.contains_key(&x.b.scheme.to_string()) {
                continue; // invisible wall, dead end and the like
            }
            out.missing
                .insert(format!("building scheme {}", x.b.scheme));
            continue;
        }
        if debug {
            eprintln!(
                "building scheme {} models {:?} len {:.1}",
                x.b.scheme,
                models,
                arc_length(x.a, x.c)
            );
        }
        let len = arc_length(x.a, x.c);
        // Smallest model decides the grid; a mix of models alternates by seed.
        let mut at = 0.0;
        let mut k = 0u32;
        let mut guard = 0;
        let mut placed = false;
        while at < len - 0.05 && guard < 2000 {
            guard += 1;
            let (pmd, look) =
                &models[(rng(x.b.random_seed, k) * models.len() as f32) as usize % models.len()];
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
            let centre = DVec3::new(
                f64::from(min[0] + max[0]) * 0.5,
                0.0,
                f64::from(min[2] + max[2]) * 0.5,
            );
            let pos = p - rot * centre;
            out.wants.push(ModelWant {
                pmd: pmd.clone(),
                look: *look,
                // A railing model is drawn without its collision stand-ins.
                variant: if railing.is_some() { ONLY_PARTS } else { 0 },
                parts: railing.map_or(Vec::new(), |r| r.drawn.clone()),
                tints: Vec::new(),
                hide: Vec::new(),
                instance: Instance {
                    position: pos.to_array(),
                    basis: basis(rot.as_quat(), Vec3::ONE),
                },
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
        let has_pmc = vfs.contains(&format!(
            "{}.pmc",
            model.path.trim_start_matches('/').trim_end_matches(".pmd")
        ));
        Some(CurveDef {
            model,
            variations: entries(u, "variation").map(parse_variation).collect(),
            start: entries(u, "start_part").map(parse_parts).collect(),
            end: entries(u, "end_part").map(parse_parts).collect(),
            has_pmc,
        })
    });
    // Cook every piece of the curve models on the jobs; the bends below then only look them up.
    let all_pieces: Vec<(&Model, usize)> = loaded
        .iter()
        .flatten()
        .flat_map(|d| (0..d.model.pieces.len()).map(move |i| (&d.model, i)))
        .collect();
    let _held: Vec<Arc<SourcePiece>> = jobs.map(&all_pieces, 4, &|(m, i)| memo.get(m, *i));
    let defs_by_token: HashMap<&String, &CurveDef> = curve_tokens
        .iter()
        .zip(&loaded)
        .filter_map(|(t, d)| d.as_ref().map(|d| (t, d)))
        .collect();
    let mut cells: HashMap<(i32, i32, bool), Built> = HashMap::new();
    for c in &curves {
        // Node roll (spec item-collision-and-curves 6): the cross-section follows the nodes' up vectors.
        let curve = if c.straight {
            CurveRec::line(node_position(c.a), node_position(c.d))
        } else {
            CurveRec::from_nodes(c.a, c.d)
        }
        .with_node_roll(c.a, c.d);
        let len = if c.straight {
            dpos(c.a).distance(dpos(c.d))
        } else {
            arc_length(c.a, c.d)
        };
        if len < 0.5 {
            continue;
        }
        let mut any = false;
        for s in &c.c.subcurves {
            let token = s.model.to_string();
            let Some(def) = defs_by_token.get(&token) else {
                if defs
                    .curve_models
                    .get(&token)
                    .is_some_and(|u| u.get("model_desc").is_none())
                {
                    continue; // vegetation-only curve
                }
                out.missing.insert(format!("curve model {token}"));
                continue;
            };
            if std::env::var("WTS_ITEMS_SKIP").is_ok_and(|k| def.model.path.contains(&k)) {
                continue;
            }
            if debug {
                eprintln!(
                    "CURVE {token} {} at {:.0} {:.0} len {:.1} look {} fixed {} scale {} flags {:#x} stretch {} first {} last {} centre {} start_off {:?} end_off {:?} h0 {} heights {:?} end {:.1} {:.1} {:.1}",
                    def.model.path,
                    dpos(c.a).x,
                    dpos(c.a).z,
                    len,
                    s.look,
                    s.fixed_step,
                    s.scale,
                    s.flags,
                    s.stretch_coef,
                    s.first_part,
                    s.last_part,
                    s.center_part_variation,
                    s.start_offset,
                    s.end_offset,
                    s.initial_height_offset,
                    s.height_offsets,
                    dpos(c.d).x,
                    dpos(c.d).y,
                    dpos(c.d).z
                );
            }
            bend_curve(c.a, c.d, curve, len, def, s.look.0, s, memo, &mut cells);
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

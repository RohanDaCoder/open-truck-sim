//! Sidewalks, kerbs and shoulders along roads, and the corner pieces (with the
//! ground beyond them) around prefab nodes.
//!
//! Where the data comes from:
//! - **Road edges.** A road item names up to four edge tokens
//!   (`right_edge_right`, `right_edge_left`, `left_edge_right`,
//!   `left_edge_left`). Each resolves through `def/world/road_edge*.sii` to a
//!   template model (`model`), a `look` and a variant for 5 m and 15 m copies
//!   (`variant_5`, `variant_15`). The template's geometry starts at x = 0 and
//!   runs outward (+X), so it is bent along the road from the outer edge of the
//!   road template, the same way the road template itself is bent.
//! - **Prefab corners.** A prefab's `.data` payload holds one corner per
//!   prefab node (`corners[i]`: model, variant, look tokens). The model token
//!   resolves through `def/world/prefab_corner*.sii` to a `.pmd` and a `.ppd`
//!   with two nodes. The corner starts at the right-hand road edge of prefab
//!   node `i` facing into the prefab and runs to the left-hand edge of the arm
//!   its second node faces along (a straight strip for a fork, a kerb arc for
//!   a crossing).
//! - **Prefab node terrain.** `node_terrain[i].terrain_size` and `quads[i]`
//!   of the same payload give a terrain strip that starts at the corner's outer
//!   edge and goes outward, like a road's side terrain.
//!
//! Sources (public): the SCS modding wiki "Map format" pages for the item
//! and payload fields (as parsed by Roadwright's `rw_scsmap`), and the game's
//! own text definitions (`road_edge.sii`, `prefab_corner.sii`) read at run
//! time. The placement rules (edge at the template's outer x, corner slid along
//! its arm until its far node meets the neighbouring arm's edge) are our own,
//! checked against in-game screenshots of Barstow.
//!
//! Approximated: edge and variant overrides per road segment are ignored;
//! a road side's `sidewalk` material token is not applied to the edge model;
//! prefab node terrain is flat (no terrain profile, no moved quad vertices) and
//! is only built where the node has a corner model.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::str::FromStr;

use glam::{DQuat, DVec3, Vec3};
use wts_formats::defs::{WorldDefs, definitions};
use wts_formats::map::common::QuadInfo;
use wts_formats::map::files::DataPayload;
use wts_formats::map::kdop::node_position;
use wts_formats::map::primitives::Coord;
use wts_formats::map::{ItemData, Node, Token};
use wts_formats::model::Model;
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;

use crate::build::{Area, Built, Instance, ModelWant, Section, Side, basis, bend_template, dpos, dquat, terrain_mat, terrain_strip};
use crate::map::Loaded;

/// What this module adds to a scene.
#[derive(Default)]
pub(crate) struct Ground {
    pub wants: Vec<ModelWant>,
    pub builds: Vec<Built>,
    pub missing: HashSet<String>,
    /// Edge copies bent along roads, corner models placed, corner terrain strips.
    pub edges: usize,
    pub corners: usize,
    pub corner_strips: usize,
}

fn token(s: &str) -> u64 {
    Token::from_str(s).map(|t| t.0).unwrap_or(0)
}

/// The x range the shown parts of a template cover, plus `offset`.
fn x_range(m: &Model, variant: u64, offset: f32) -> Option<(f32, f32)> {
    let v = m.variant_index(variant);
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for p in m.pieces.iter().filter(|p| m.shows(v, p.part)).flat_map(|p| &p.positions) {
        lo = lo.min(p[0] + offset);
        hi = hi.max(p[0] + offset);
    }
    (lo <= hi).then_some((lo, hi))
}

/// A synthetic map node at `p` facing `dir` (for curves we build ourselves).
fn node_at(p: DVec3, dir: DVec3) -> Node {
    let q = DQuat::from_rotation_arc(DVec3::NEG_Z, dir.try_normalize().unwrap_or(DVec3::NEG_Z));
    let c = |v: f64| Coord::from_f64(v).unwrap_or_default();
    Node { uid: 0, position: [c(p.x), c(p.y), c(p.z)], rotation: [q.w as f32, q.x as f32, q.y as f32, q.z as f32], ..Default::default() }
}

/// Everything sidewalk-like around `area`: road edges and prefab corners.
pub(crate) fn collect(vfs: &Vfs, jobs: &Jobs, defs: &WorldDefs, map: &Loaded, area: Area) -> Ground {
    wts_trace::zone!("world sidewalks");
    let edge_defs = definitions(vfs, "def/world", "road_edge");
    let corner_defs = definitions(vfs, "def/world", "prefab_corner");
    let mut out = Ground::default();
    road_edges(vfs, jobs, defs, &edge_defs, map, area, &mut out);
    prefab_corners(vfs, jobs, defs, &corner_defs, map, area, &mut out);
    out
}

fn load_models(vfs: &Vfs, jobs: &Jobs, paths: HashSet<String>) -> HashMap<String, Option<Model>> {
    let paths: Vec<String> = paths.into_iter().collect();
    paths.iter().cloned().zip(jobs.map(&paths, 1, &|p| Model::load(vfs, p).ok())).collect()
}

#[allow(clippy::too_many_arguments)]
fn road_edges(vfs: &Vfs, jobs: &Jobs, defs: &WorldDefs, edge_defs: &BTreeMap<String, wts_formats::sii::Unit>, map: &Loaded, area: Area, out: &mut Ground) {
    wts_trace::zone!("world road edges");
    let mut roads = Vec::new();
    for item in &map.items {
        let ItemData::Road(r) = &item.data else { continue };
        let (Some(a), Some(b)) = (map.node(r.node0_uid), map.node(r.node1_uid)) else { continue };
        if !area.holds(node_position(a)) && !area.holds(node_position(b)) {
            continue;
        }
        let tokens = [r.right_edge_right, r.right_edge_left, r.left_edge_right, r.left_edge_left];
        if tokens.iter().all(|t| t.0 == 0) {
            continue;
        }
        let Some(look) = defs.road_looks.get(&r.road_look.to_string()) else { continue };
        roads.push((r, a, b, look, tokens));
    }
    let mut paths = HashSet::new();
    for (_, _, _, look, tokens) in &roads {
        paths.extend(look.get("template_right").into_iter().chain(look.get("template_left")).map(str::to_string));
        for t in tokens {
            if let Some(m) = edge_defs.get(&t.to_string()).and_then(|u| u.get("model")) {
                paths.insert(m.to_string());
            }
        }
    }
    let models = load_models(vfs, jobs, paths);
    let get = |p: Option<&str>| p.and_then(|p| models.get(p)).and_then(Option::as_ref);
    let built: Vec<(Built, usize, Vec<String>)> = jobs.map(&roads, 4, &|(r, a, b, look, tokens)| {
        let mut built = Built { anchor: dpos(a), batches: BTreeMap::new() };
        let mut missing = Vec::new();
        let mut count = 0;
        let length = f64::from(r.length).max(dpos(a).distance(dpos(b)));
        let offset = look.get("road_offset").and_then(|o| o.trim().parse::<f32>().ok()).unwrap_or(0.0);
        // (edge token, side the edge grows to, distance of its inner line from the centre line).
        let mut places: Vec<(Token, Side, f32)> = Vec::new();
        if let Some((lo, hi)) = get(look.get("template_right")).and_then(|t| x_range(t, r.right_template_variant.0, offset)) {
            places.push((tokens[0], Side::Right, hi));
            places.push((tokens[1], Side::Left, -lo));
        }
        // The left template is laid turned half round: its +x is the world's -x.
        if let Some((lo, hi)) = get(look.get("template_left")).and_then(|t| x_range(t, r.left_template_variant.0, offset)) {
            places.push((tokens[2], Side::Left, hi));
            places.push((tokens[3], Side::Right, -lo));
        }
        for (t, side, at) in places {
            if t.0 == 0 {
                continue;
            }
            let Some(u) = edge_defs.get(&t.to_string()) else {
                missing.push(format!("road edge {t}"));
                continue;
            };
            let Some(m) = get(u.get("model")) else {
                missing.push(format!("road edge model {}", u.get("model").unwrap_or("?")));
                continue;
            };
            let variant = if length >= 10.0 { u.get("variant_15").or(u.get("variant_5")) } else { u.get("variant_5").or(u.get("variant_15")) };
            let look = u.get("look").map_or(0, token);
            bend_template(a, b, length, m, look, variant.map_or(0, token), side, at, &mut built);
            count += 1;
        }
        (built, count, missing)
    });
    for (b, n, missing) in built {
        out.edges += n;
        out.missing.extend(missing);
        if !b.batches.is_empty() {
            out.builds.push(b);
        }
    }
}

/// A prefab node in the prefab's own frame: position, inward direction, and
/// how far the road surface reaches to its right (positive) and left (negative).
struct Arm {
    pos: DVec3,
    dir: DVec3,
    right: f64,
    left: f64,
}

fn right_of(d: DVec3) -> DVec3 {
    DVec3::new(-d.z, 0.0, d.x).try_normalize().unwrap_or(DVec3::X)
}

fn arms(desc: &wts_formats::ppd::Descriptor, model: Option<&Model>, variant: u64, parts: &[u64]) -> Vec<Arm> {
    desc.nodes
        .iter()
        .map(|n| {
            let pos = Vec3::from(n.position).as_dvec3();
            let dir = DVec3::new(f64::from(n.direction[0]), 0.0, f64::from(n.direction[2])).try_normalize().unwrap_or(DVec3::NEG_Z);
            let r = right_of(dir);
            let (mut lo, mut hi) = (f64::MAX, f64::MIN);
            if let Some(m) = model {
                let v = m.variant_index(variant);
                let extra: HashSet<usize> = parts.iter().filter_map(|t| m.part_names.iter().position(|p| p == t)).collect();
                for p in m.pieces.iter().filter(|p| m.shows(v, p.part) || extra.contains(&p.part)).flat_map(|p| &p.positions) {
                    let d = Vec3::from(*p).as_dvec3() - pos;
                    if d.dot(dir).abs() < 1.5 {
                        let x = d.dot(r);
                        lo = lo.min(x);
                        hi = hi.max(x);
                    }
                }
            }
            if lo > hi {
                (lo, hi) = (-6.0, 6.0);
            }
            Arm { pos, dir, right: hi, left: lo }
        })
        .collect()
}

/// Width of a corner model at its first node: how far its shown pieces reach
/// to the right within half a metre of the node.
fn corner_width(m: &Model, variant: u64, at: DVec3) -> f64 {
    let v = m.variant_index(variant);
    let w = m
        .pieces
        .iter()
        .filter(|p| m.shows(v, p.part))
        .flat_map(|p| &p.positions)
        .filter(|p| (f64::from(p[2]) - at.z).abs() < 0.5)
        .map(|p| f64::from(p[0]) - at.x)
        .fold(0.0, f64::max);
    if w > 0.1 { w } else { 2.3 }
}

#[allow(clippy::too_many_arguments)]
fn prefab_corners(vfs: &Vfs, jobs: &Jobs, defs: &WorldDefs, corner_defs: &BTreeMap<String, wts_formats::sii::Unit>, map: &Loaded, area: Area, out: &mut Ground) {
    wts_trace::zone!("world prefab corners");
    struct Want<'a> {
        p: &'a wts_formats::map::items::Prefab,
        node: &'a Node,
        data: &'a wts_formats::map::items::PrefabData,
        pmd: String,
        ppd: String,
    }
    let mut want = Vec::new();
    for item in &map.items {
        let ItemData::Prefab(p) = &item.data else { continue };
        let Some(node) = p.head.node_uids.first().and_then(|u| map.node(*u)) else { continue };
        if !area.holds(node_position(node)) {
            continue;
        }
        let Some(DataPayload::Prefab(data)) = map.data.get(&item.header.uid) else { continue };
        if data.corners.iter().all(|c| c.model.0 == 0) {
            continue;
        }
        let Some(u) = defs.prefabs.get(&p.head.model.to_string()) else { continue };
        let (Some(pmd), Some(ppd)) = (u.get("model_desc"), u.get("prefab_desc")) else { continue };
        want.push(Want { p, node, data, pmd: pmd.to_string(), ppd: ppd.to_string() });
    }
    // Descriptors and models: the prefabs' and their corners'.
    let mut ppds: HashSet<String> = want.iter().map(|w| w.ppd.clone()).collect();
    let mut pmds: HashSet<String> = want.iter().map(|w| w.pmd.clone()).collect();
    for w in &want {
        for c in w.data.corners.iter().filter(|c| c.model.0 != 0) {
            match corner_defs.get(&c.model.to_string()) {
                Some(u) => {
                    ppds.extend(u.get("prefab_desc").map(str::to_string));
                    pmds.extend(u.get("model_desc").map(str::to_string));
                }
                None => {
                    out.missing.insert(format!("prefab corner {}", c.model));
                }
            }
        }
    }
    let ppds: Vec<String> = ppds.into_iter().collect();
    let descs: HashMap<String, Option<wts_formats::ppd::Descriptor>> =
        ppds.iter().cloned().zip(jobs.map(&ppds, 4, &|p| vfs.read(p).ok().and_then(|b| wts_formats::ppd::parse(&b).ok()))).collect();
    let models = load_models(vfs, jobs, pmds);
    for w in &want {
        let Some(Some(desc)) = descs.get(&w.ppd) else { continue };
        let Some(origin) = desc.nodes.get(usize::from(w.p.head.origin_index)) else { continue };
        // Same placement as the prefab itself (build.rs).
        let dir = Vec3::from(origin.direction);
        let ppd_yaw = f64::from((-dir.x).atan2(-dir.z));
        let rot = dquat(w.node.rotation) * DQuat::from_rotation_y(-ppd_yaw);
        let at = dpos(w.node) - rot * Vec3::from(origin.position).as_dvec3();
        let parts: Vec<u64> = w.p.head.additional_parts.iter().map(|t| t.0).collect();
        let arms = arms(desc, models.get(&w.pmd).and_then(Option::as_ref), w.p.head.variant.0, &parts);
        // Map node i -> descriptor node: the nearest one in the world.
        let local = |i: usize| -> Option<usize> {
            let p = dpos(map.node(*w.p.head.node_uids.get(i)?)?);
            arms.iter().enumerate().map(|(k, a)| (k, (at + rot * a.pos).distance_squared(p))).min_by(|x, y| x.1.total_cmp(&y.1)).map(|x| x.0)
        };
        for (i, c) in w.data.corners.iter().enumerate() {
            if c.model.0 == 0 {
                continue;
            }
            let Some(k) = local(i) else { continue };
            let Some(u) = corner_defs.get(&c.model.to_string()) else { continue };
            let (Some(cpmd), Some(cppd)) = (u.get("model_desc"), u.get("prefab_desc")) else { continue };
            let Some(Some(cdesc)) = descs.get(cppd) else {
                out.missing.insert(format!("ppd {cppd}"));
                continue;
            };
            let (Some(c0), Some(c1)) = (cdesc.nodes.first(), cdesc.nodes.get(1)) else { continue };
            let (cp0, cp1) = (Vec3::from(c0.position).as_dvec3(), Vec3::from(c1.position).as_dvec3());
            let (cd0, cd1) = (Vec3::from(c0.direction).as_dvec3(), Vec3::from(c1.direction).as_dvec3());
            let arm = &arms[k];
            // Turn the corner so its first node faces along the arm.
            let qy = DQuat::from_rotation_arc(DVec3::new(cd0.x, 0.0, cd0.z).try_normalize().unwrap_or(DVec3::NEG_Z), arm.dir);
            let start = arm.pos + right_of(arm.dir) * arm.right;
            let origin0 = start - qy * cp0;
            let end_dir = qy * cd1;
            // Slide along the arm until the far node sits on the facing arm's left edge.
            let far = arms
                .iter()
                .enumerate()
                .filter(|(j, a)| *j != k && a.dir.dot(end_dir) > 0.7)
                .max_by(|x, y| x.1.dir.dot(end_dir).total_cmp(&y.1.dir.dot(end_dir)));
            let mut s = 0.0;
            if let Some((_, a)) = far {
                let n = right_of(a.dir);
                let edge = a.pos + n * a.left;
                let x1 = origin0 + qy * cp1;
                let denom = n.dot(arm.dir);
                if denom.abs() > 0.2 {
                    s = (-n.dot(x1 - edge) / denom).clamp(0.0, 200.0);
                }
            }
            let origin_l = origin0 + arm.dir * s;
            let q = rot * qy;
            let pos = at + rot * origin_l;
            out.wants.push(ModelWant {
                pmd: cpmd.to_string(),
                look: c.look.0,
                variant: c.variant.0,
                parts: Vec::new(),
                instance: Instance { position: pos.to_array(), basis: basis(q.as_quat(), Vec3::ONE) },
            });
            out.corners += 1;
            if std::env::var("WTS_HOLES").is_ok() { eprintln!("corner {} at {pos:.1} k {k} s {s:.1} far {:?}", c.model, far.map(|f| f.0)); }
            // Ground beyond the corner.
            let size = w.data.node_terrain.get(i).map_or(0.0, |t| t.terrain_size.to_f64());
            let Some(quads) = w.data.quads.get(i) else { continue };
            if size <= 0.1 {
                continue;
            }
            let width = models.get(cpmd).and_then(Option::as_ref).map_or(2.3, |m| corner_width(m, c.variant.0, cp0));
            let (p0, p1) = (at + rot * (origin_l + qy * cp0), at + rot * (origin_l + qy * cp1));
            let (f0, f1) = (rot * (qy * cd0), -(rot * end_dir));
            let (na, nb) = (node_at(p0, f0), node_at(p1, f1));
            let chord = p0.distance(p1);
            let length = if f0.dot(f1) < 0.99 { chord * 1.11 } else { chord };
            let mats: Vec<String> = quads.materials.iter().map(|m| terrain_mat(defs, &m.material.to_string())).collect();
            // Moved-vertex offsets are relative to a node we do not have.
            let flat = QuadInfo { offsets: Vec::new(), normals: Vec::new(), ..quads.clone() };
            let mut built = Built { anchor: p0, batches: BTreeMap::new() };
            terrain_strip(&na, &nb, length, width, size, Side::Right, Section { profile: None, coef: 0.0 }, &flat, &mats, &mut built);
            if !built.batches.is_empty() {
                out.builds.push(built);
                out.corner_strips += 1;
                if std::env::var("WTS_HOLES").is_ok() { eprintln!("strip p0 {p0:.1} p1 {p1:.1} f0 {f0:.2} f1 {f1:.2} w {width} size {size}"); }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_node_faces_its_direction() {
        let d = DVec3::new(1.0, 0.0, 0.0);
        let n = node_at(DVec3::new(10.0, 2.0, -5.0), d);
        let f = DVec3::from(wts_formats::map::kdop::node_forward(&n));
        assert!(f.distance(d) < 1e-4, "{f:?}");
        assert!(dpos(&n).distance(DVec3::new(10.0, 2.0, -5.0)) < 0.01);
    }

    #[test]
    fn right_is_clockwise_from_above() {
        // Facing north (-Z), right is east (+X).
        assert!(right_of(DVec3::NEG_Z).distance(DVec3::X) < 1e-9);
        // Facing east, right is south (+Z).
        assert!(right_of(DVec3::X).distance(DVec3::Z) < 1e-9);
    }
}

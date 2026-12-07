//! Ground of terrain items under a prefab's paved surface.
//!
//! Stock draws the road surface of a prefab at one flat plane at the terrain's height with no lift
//! (depth read at the Barstow b05 pose, `specs/terrain-edges.md` 7.1: a build-time lift of 0.1 m or
//! more is excluded), so the ground of a terrain item cannot lie under it as a second coplanar
//! surface: the rule that fits is that ground quads under road and prefab footprints are not drawn.
//! The exact stock test is not recovered. Ours: the footprint is the upward-facing triangles (normal
//! y above 0.9) of the prefab model's pieces whose material file names asphalt; a terrain triangle is
//! cut into pieces about 1 m across where it meets a footprint triangle in plan within 0.3 m of the
//! footprint's height, and every piece whose three corners and centre all lie inside one footprint
//! triangle is dropped. A piece that only touches a footprint keeps its place and its corners inside the
//! footprint go down by [`crate::build::GROUND_DROP`] (as for roads, [`crate::build::RoadIndex::press`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use glam::{DQuat, DVec3};
use wts_formats::model::Model;
use wts_formats::vfs::Vfs;

use crate::build::{Batch, Built, GROUND_DROP};

const CELL: f64 = 16.0;
/// Footprint and ground within this height of each other count as the same surface.
const SAME: f64 = 0.3;
/// Pieces are cut until their longest edge is below this, metres.
const PIECE: f64 = 1.2;

fn model(vfs: &Vfs, pmd: &str) -> Option<Arc<Model>> {
    static MEMO: OnceLock<Mutex<HashMap<String, Option<Arc<Model>>>>> = OnceLock::new();
    let memo = MEMO.get_or_init(Default::default);
    if let Some(m) = memo.lock().unwrap_or_else(PoisonError::into_inner).get(pmd) {
        return m.clone();
    }
    let m = Model::load(vfs, pmd).ok().map(Arc::new);
    memo.lock().unwrap_or_else(PoisonError::into_inner).insert(pmd.to_string(), m.clone());
    m
}

fn is_asphalt(vfs: &Vfs, mat: &str) -> bool {
    static MEMO: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let memo = MEMO.get_or_init(Default::default);
    if let Some(v) = memo.lock().unwrap_or_else(PoisonError::into_inner).get(mat) {
        return *v;
    }
    let v = vfs.read(mat).is_ok_and(|b| b.windows(7).any(|w| w.eq_ignore_ascii_case(b"asphalt")) && !b.windows(5).any(|w| w.eq_ignore_ascii_case(b"decal")));
    memo.lock().unwrap_or_else(PoisonError::into_inner).insert(mat.to_string(), v);
    v
}

/// Paved triangles of placed prefabs, by 16 m cell.
#[derive(Default)]
pub(crate) struct Footprints {
    cells: HashMap<(i32, i32), Vec<[DVec3; 3]>>,
}

impl Footprints {
    pub(crate) fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Adds the paved triangles of the prefab model `pmd` placed at `at` turned by `rot`.
    pub(crate) fn add(&mut self, vfs: &Vfs, pmd: &str, look: u64, variant: u64, at: DVec3, rot: DQuat) {
        let Some(m) = model(vfs, pmd) else { return };
        let Some(mats) = m.desc.materials.get(m.look_index(look)) else { return };
        let v = m.variant_index(variant);
        for p in m.pieces.iter().filter(|p| m.shows(v, p.part)) {
            let Some(mat) = mats.get(p.material) else { continue };
            if !is_asphalt(vfs, mat) {
                continue;
            }
            let w = |i: u32| at + rot * DVec3::new(f64::from(p.positions[i as usize][0]), f64::from(p.positions[i as usize][1]), f64::from(p.positions[i as usize][2]));
            for t in p.indices.chunks_exact(3) {
                if t.iter().any(|i| *i as usize >= p.positions.len()) {
                    continue;
                }
                let tri = [w(t[0]), w(t[1]), w(t[2])];
                let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
                if n.length() < 1e-9 || n.y.abs() / n.length() < 0.9 {
                    continue;
                }
                let (lo, hi) = tri.iter().fold((DVec3::MAX, DVec3::MIN), |(l, h), q| (l.min(*q), h.max(*q)));
                for cx in (lo.x / CELL).floor() as i32..=(hi.x / CELL).floor() as i32 {
                    for cz in (lo.z / CELL).floor() as i32..=(hi.z / CELL).floor() as i32 {
                        self.cells.entry((cx, cz)).or_default().push(tri);
                    }
                }
            }
        }
    }

    fn touches(&self, tri: &[DVec3; 3]) -> bool {
        let (lo, hi) = tri.iter().fold((DVec3::MAX, DVec3::MIN), |(l, h), q| (l.min(*q), h.max(*q)));
        for cx in (lo.x / CELL).floor() as i32..=(hi.x / CELL).floor() as i32 {
            for cz in (lo.z / CELL).floor() as i32..=(hi.z / CELL).floor() as i32 {
                if self.cells.get(&(cx, cz)).is_some_and(|v| v.iter().any(|f| overlap(f, tri))) {
                    return true;
                }
            }
        }
        false
    }

    /// Cuts the ground of `mesh` where it meets a footprint and drops what lies under one (see the module doc).
    pub(crate) fn cut(&self, mesh: &mut Built) {
        if self.cells.is_empty() {
            return;
        }
        let anchor = mesh.anchor;
        for b in mesh.batches.values_mut() {
            let mut keep = Vec::with_capacity(b.idx.len());
            let mut extra = Batch::default();
            for t in b.idx.chunks_exact(3) {
                let v = |i: u32| (b.pos[i as usize], b.nrm[i as usize], b.uv[i as usize]);
                let tri = [v(t[0]), v(t[1]), v(t[2])];
                let world = tri.map(|(p, ..)| anchor + DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2])));
                if self.touches(&world) {
                    self.split(&tri, anchor, &mut extra, 0);
                } else {
                    keep.extend_from_slice(t);
                }
            }
            if std::env::var_os("WTS_TERRAIN_DEBUG").is_some() && b.idx.len() != keep.len() + extra.idx.len() {
                eprintln!("FOOTPRINT cut at {:.0} {:.0}: {} triangles in, {} kept whole, {} pieces out", anchor.x, anchor.z, b.idx.len() / 3, keep.len() / 3, extra.idx.len() / 3);
            }
            let base = b.pos.len() as u32;
            b.pos.extend(extra.pos);
            b.nrm.extend(extra.nrm);
            b.uv.extend(extra.uv);
            keep.extend(extra.idx.iter().map(|i| i + base));
            b.idx = keep;
        }
    }

    fn split(&self, tri: &[([f32; 3], [f32; 3], [f32; 2]); 3], anchor: DVec3, out: &mut Batch, depth: u32) {
        let wp = |p: [f32; 3]| anchor + DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        let world = tri.map(|(p, ..)| wp(p));
        if !self.touches(&world) {
            push(out, tri);
            return;
        }
        let longest = world[0].distance(world[1]).max(world[1].distance(world[2])).max(world[2].distance(world[0]));
        if longest > PIECE && depth < 12 {
            // Split the longest edge at its middle.
            let e = if world[0].distance(world[1]) >= world[1].distance(world[2]) && world[0].distance(world[1]) >= world[2].distance(world[0]) {
                0
            } else if world[1].distance(world[2]) >= world[2].distance(world[0]) {
                1
            } else {
                2
            };
            let (a, b, c) = (tri[e], tri[(e + 1) % 3], tri[(e + 2) % 3]);
            let m = mid(&a, &b);
            self.split(&[a, m, c], anchor, out, depth + 1);
            self.split(&[m, b, c], anchor, out, depth + 1);
            return;
        }
        let centre = (world[0] + world[1] + world[2]) / 3.0;
        let on = |w: DVec3| self.under_level(w);
        if world.iter().all(|w| on(*w)) && on(centre) {
            return;
        }
        // A piece that only touches: its corners inside the footprint go down a little.
        let mut t = *tri;
        for (k, w) in world.iter().enumerate() {
            if on(*w) {
                t[k].0[1] -= GROUND_DROP as f32;
            }
        }
        push(out, &t);
    }

    /// Whether the ground point `w` lies in plan inside a footprint triangle whose surface is within [`SAME`] of it.
    fn under_level(&self, w: DVec3) -> bool {
        let Some(v) = self.cells.get(&((w.x / CELL).floor() as i32, (w.z / CELL).floor() as i32)) else { return false };
        v.iter().any(|t| inside(t, w) && (height(t, w) - w.y).abs() < SAME)
    }
}

fn mid(a: &([f32; 3], [f32; 3], [f32; 2]), b: &([f32; 3], [f32; 3], [f32; 2])) -> ([f32; 3], [f32; 3], [f32; 2]) {
    let h = |x: f32, y: f32| (x + y) * 0.5;
    ([h(a.0[0], b.0[0]), h(a.0[1], b.0[1]), h(a.0[2], b.0[2])], [h(a.1[0], b.1[0]), h(a.1[1], b.1[1]), h(a.1[2], b.1[2])], [h(a.2[0], b.2[0]), h(a.2[1], b.2[1])])
}

fn push(out: &mut Batch, tri: &[([f32; 3], [f32; 3], [f32; 2]); 3]) {
    let base = out.pos.len() as u32;
    for (p, n, uv) in tri {
        out.pos.push(*p);
        out.nrm.push(*n);
        out.uv.push(*uv);
    }
    out.idx.extend_from_slice(&[base, base + 1, base + 2]);
}

/// Plan (xz) point-in-triangle, edges inclusive.
fn inside(t: &[DVec3; 3], w: DVec3) -> bool {
    let s = |a: DVec3, b: DVec3| (b.x - a.x) * (w.z - a.z) - (b.z - a.z) * (w.x - a.x);
    let (d0, d1, d2) = (s(t[0], t[1]), s(t[1], t[2]), s(t[2], t[0]));
    let eps = 1e-6;
    (d0 >= -eps && d1 >= -eps && d2 >= -eps) || (d0 <= eps && d1 <= eps && d2 <= eps)
}

/// Height of the triangle's plane at the plan point `w`.
fn height(t: &[DVec3; 3], w: DVec3) -> f64 {
    let n = (t[1] - t[0]).cross(t[2] - t[0]);
    if n.y.abs() < 1e-9 {
        return t[0].y;
    }
    t[0].y - (n.x * (w.x - t[0].x) + n.z * (w.z - t[0].z)) / n.y
}

/// Whether two triangles overlap in plan (separating-axis test).
fn overlap(a: &[DVec3; 3], b: &[DVec3; 3]) -> bool {
    for tri in [a, b] {
        for i in 0..3 {
            let (p, q) = (tri[i], tri[(i + 1) % 3]);
            let axis = (-(q.z - p.z), q.x - p.x);
            let proj = |t: &[DVec3; 3]| t.iter().fold((f64::MAX, f64::MIN), |(l, h), v| {
                let d = axis.0 * v.x + axis.1 * v.z;
                (l.min(d), h.max(d))
            });
            let (la, ha) = proj(a);
            let (lb, hb) = proj(b);
            if ha < lb || hb < la {
                return false;
            }
        }
    }
    true
}

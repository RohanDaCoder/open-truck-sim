//! Recipes laid out for bending on the GPU (`wts fly --gpu-bend`).
//!
//! [`crate::bent::BentMesh::expand`] bends every vertex of every copy on the
//! CPU. Its math is per vertex and needs nothing but the vertex, the copy
//! number and the curve (it does not subdivide: a piece's own vertices are the
//! only ones that follow the curve), so a vertex stage can do the same work.
//! [`SectorPackage::gpu_bent`] gives what that stage needs:
//!
//! - one mesh holding every model piece of the package once, not bent, one
//!   submesh per piece (shared by all its copies and curves);
//! - one [`GpuCurve`] per use of a model on a curve: the curve relative to a
//!   point near it, in 32-bit, and the numbers of `BendParams`;
//! - one [`GpuBentDraw`] per run of copies of one piece on one curve with one
//!   material: the renderer draws it instanced, the copy number is the
//!   instance number.
//!
//! No bent vertex is built here. The bounds are not measured from bent
//! vertices either: a curve lies inside the hull of its four Bezier points,
//! and a vertex sits at most the piece's cross-section away from the curve.

use glam::{DVec3, Vec3};
use wts_cook::mesh::{MESHLET_TRIANGLES, MESHLET_VERTICES, oct_encode};
use wts_cook::{CookedMesh, GpuMeshlet, Lod, Submesh, Vertex};

use crate::bent::{BendParams, KIND_CURVE, SourcePiece};
use crate::sector::{SectorPackage, StoredMesh};

/// Copies in one draw and its first copy each fit 12 bits in the draw record.
pub const MAX_COPIES: u32 = 4095;
/// Curve centers are rounded to this grid (1/64 m), so the 32-bit position
/// of a center is exact anywhere in a sector.
const GRID: f64 = 64.0;

/// One use of a model on one curve, as the vertex stage reads it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuCurve {
    /// A point near the curve, relative to the sector origin. Exact in 32-bit.
    pub center: [f32; 3],
    /// The curve's start relative to `center`.
    pub q0: [f32; 3],
    /// End minus start.
    pub d: [f32; 3],
    /// Tangents at the start and the end.
    pub m0: [f32; 3],
    pub m1: [f32; 3],
    /// `KIND_*` of `bent.rs`.
    pub kind: u32,
    pub copies: u32,
    /// The part of the curve one copy covers, times `copies` (1 when the
    /// copies touch). Templates: 1.
    pub cover_copies: f32,
    pub z_hi: f32,
    pub div: f32,
    pub scale: f32,
    pub offset: f32,
    pub start_off: [f32; 2],
    pub end_off: [f32; 2],
    /// Every point of the curve is within this of `center`, metres.
    pub reach: f32,
}

/// A run of copies of one piece on one curve.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuBentDraw {
    /// Into [`GpuBent::curves`].
    pub curve: u32,
    /// Submesh of [`GpuBent::pieces`].
    pub piece: u32,
    /// Into the package's materials.
    pub material: u32,
    pub first_copy: u32,
    pub copies: u32,
    /// Every bent vertex of the run is within this of the curve's center.
    pub radius: f32,
    /// Copies of one meshlet that fit one mesh-shader group (1..=31).
    pub batch: u32,
}

/// A package's recipes for the GPU.
#[derive(Debug, Default)]
pub struct GpuBent {
    /// Every piece once, straight. Empty when the package has no recipe.
    pub pieces: CookedMesh,
    pub curves: Vec<GpuCurve>,
    pub draws: Vec<GpuBentDraw>,
    /// Per generated mesh: drawn through `draws` (no `decode_mesh` needed).
    pub on_gpu: Vec<bool>,
    /// Copies drawn, all draws together.
    pub copies: u64,
    /// Vertices the CPU path would have built for the same meshes.
    pub bent_vertices: u64,
}

/// What a draw needs to know about a piece.
#[derive(Clone, Copy, Default)]
struct PieceInfo {
    /// Submesh in the piece mesh.
    submesh: u32,
    /// Largest |x|, x range and largest |y| of its vertices.
    x: [f32; 2],
    y_abs: f32,
    batch: u32,
}

impl SectorPackage {
    /// The package's recipe meshes for bending on the GPU. Runs on a job:
    /// it copies the pieces (once each) and walks the 12-byte copy records.
    pub fn gpu_bent(&self) -> GpuBent {
        wts_trace::span!("gpu bent");
        let mut out = GpuBent { on_gpu: vec![false; self.meshes.len()], ..Default::default() };
        if self.pieces.is_empty() {
            return out;
        }
        let info = piece_mesh(&self.pieces, &mut out.pieces);
        let origin = DVec3::from(self.origin);
        let first_generated = self.models.len() as u32;
        // A recipe is drawn on the GPU when every run fits the draw record.
        for (i, m) in self.meshes.iter().enumerate() {
            if let StoredMesh::Bent(b) = m {
                out.on_gpu[i] = b.params.iter().all(|p| p.copies <= MAX_COPIES);
            }
        }
        // Curve number of each params of the mesh being walked (a mesh's draws follow each other).
        let mut curve_of: Vec<u32> = Vec::new();
        let mut curve_mesh = usize::MAX;
        // Open runs of the curve being walked: piece, draw number, next copy.
        let mut open: Vec<(u32, u32, u32)> = Vec::new();
        let mut walked = vec![false; self.meshes.len()];
        for d in &self.draws {
            let Some(mi) = d.mesh.checked_sub(first_generated).map(|m| m as usize) else { continue };
            let Some(StoredMesh::Bent(b)) = self.meshes.get(mi) else { continue };
            if !out.on_gpu[mi] {
                continue;
            }
            if !walked[mi] {
                walked[mi] = true;
                out.bent_vertices += b.vertex_count(&self.pieces) as u64;
            }
            let first: usize = b.submeshes[..d.submesh as usize].iter().map(|n| *n as usize).sum();
            let segs = &b.segments[first..first + b.submeshes[d.submesh as usize] as usize];
            if curve_mesh != mi {
                curve_mesh = mi;
                curve_of.clear();
                curve_of.resize(b.params.len(), u32::MAX);
            }
            open.clear();
            let mut current = u32::MAX;
            for s in segs {
                if s.params != current {
                    current = s.params;
                    open.clear();
                }
                let p = &b.params[s.params as usize];
                if curve_of[s.params as usize] == u32::MAX {
                    curve_of[s.params as usize] = out.curves.len() as u32;
                    out.curves.push(curve(p, origin));
                }
                let pi = info[s.piece as usize];
                out.copies += 1;
                if let Some(run) = open.iter_mut().find(|r| r.0 == s.piece) {
                    if run.2 == s.k {
                        run.2 += 1;
                        out.draws[run.1 as usize].copies += 1;
                        continue;
                    }
                    *run = (s.piece, out.draws.len() as u32, s.k + 1);
                } else {
                    open.push((s.piece, out.draws.len() as u32, s.k + 1));
                }
                let c = curve_of[s.params as usize];
                let radius = out.curves[c as usize].reach + cross(p, &pi) + 0.01;
                out.draws.push(GpuBentDraw { curve: c, piece: pi.submesh, material: d.material, first_copy: s.k, copies: 1, radius, batch: pi.batch });
            }
        }
        out
    }
}

/// The farthest a vertex of the piece can sit from the curve.
fn cross(p: &BendParams, piece: &PieceInfo) -> f32 {
    if p.kind == KIND_CURVE {
        let x = piece.x[0].abs().max(piece.x[1].abs()) * p.scale.abs() + p.start_off[0].abs().max(p.end_off[0].abs());
        let y = piece.y_abs * p.scale.abs() + p.start_off[1].abs().max(p.end_off[1].abs());
        x.hypot(y)
    } else {
        let x = (piece.x[0] + p.offset).abs().max((piece.x[1] + p.offset).abs());
        x.hypot(piece.y_abs)
    }
}

fn curve(p: &BendParams, origin: DVec3) -> GpuCurve {
    let c = &p.curve;
    let (p0, m0, p1, m1) = (DVec3::from(c.p0), DVec3::from(c.m0), DVec3::from(c.p1), DVec3::from(c.m1));
    // The curve as a cubic Bezier: it stays inside the hull of these four.
    let hull = [p0, p0 + m0 / 3.0, p1 - m1 / 3.0, p1];
    let mid = (hull[0] + hull[1] + hull[2] + hull[3]) * 0.25 - origin;
    let center = ((mid * GRID).round() / GRID).as_vec3();
    let world = origin + center.as_dvec3();
    let reach = hull.iter().map(|h| h.distance(world)).fold(0.0, f64::max) as f32;
    let copies = p.copies.max(1);
    GpuCurve {
        center: center.to_array(),
        q0: (p0 - world).as_vec3().to_array(),
        d: (p1 - p0).as_vec3().to_array(),
        m0: m0.as_vec3().to_array(),
        m1: m1.as_vec3().to_array(),
        kind: p.kind,
        copies,
        cover_copies: if p.kind == KIND_CURVE { (p.cover * f64::from(copies)) as f32 } else { 1.0 },
        z_hi: p.z_hi,
        div: p.div,
        scale: p.scale,
        offset: p.offset,
        start_off: p.start_off,
        end_off: p.end_off,
        // The 32-bit curve differs from the 64-bit one by micrometres.
        reach: reach + 0.001,
    }
}

/// Lays every piece into `out`, one submesh each, and returns what the draws
/// need per piece. A piece with no triangle gets no submesh (no segment uses it).
fn piece_mesh(pieces: &[std::sync::Arc<SourcePiece>], out: &mut CookedMesh) -> Vec<PieceInfo> {
    let mut info = Vec::with_capacity(pieces.len());
    out.min = [f32::MAX; 3];
    out.max = [f32::MIN; 3];
    for piece in pieces {
        let piece: &SourcePiece = piece;
        if piece.lod_count == 0 || piece.pos.is_empty() {
            info.push(PieceInfo::default());
            continue;
        }
        let (vertex_base, index_base, meshlet_base) = (out.vertices.len() as u32, out.indices.len() as u32, out.meshlets.len() as u32);
        let (mv_base, mt_base) = (out.meshlet_vertices.len() as u32, out.meshlet_triangles.len() as u32);
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for p in &piece.pos {
            lo = lo.min(Vec3::from(*p));
            hi = hi.max(Vec3::from(*p));
        }
        out.min = Vec3::from(out.min).min(lo).to_array();
        out.max = Vec3::from(out.max).max(hi).to_array();
        out.vertices.extend((0..piece.pos.len()).map(|i| Vertex { pos: piece.pos[i], normal: oct_encode(piece.nrm[i]), uv: piece.uv[i] }));
        out.indices.extend_from_slice(&piece.indices);
        out.meshlet_vertices.extend_from_slice(&piece.meshlet_vertices);
        out.meshlet_triangles.extend_from_slice(&piece.meshlet_triangles);
        let (mut most_v, mut most_t) = (1u32, 1u32);
        for m in &piece.meshlets {
            let (nv, nt) = (m[2] & 0xff, m[2] >> 8);
            most_v = most_v.max(nv);
            most_t = most_t.max(nt);
            // Bounds of the straight meshlet: the task shader takes its cross-section from them.
            let pos = |k: u32| Vec3::from(piece.pos[piece.meshlet_vertices[(m[0] + k) as usize] as usize]);
            let (mut mlo, mut mhi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for k in 0..nv {
                mlo = mlo.min(pos(k));
                mhi = mhi.max(pos(k));
            }
            let center = (mlo + mhi) * 0.5;
            let radius = (0..nv).map(|k| pos(k).distance_squared(center)).fold(0.0f32, f32::max).sqrt();
            out.meshlets.push(GpuMeshlet { vertex_offset: m[0] + mv_base, triangle_offset: m[1] + mt_base, counts: m[2], _pad: 0, center: center.to_array(), radius, cone_axis: [0.0; 3], cone_cutoff: 1.0 });
        }
        let center = (lo + hi) * 0.5;
        let radius = piece.pos.iter().map(|p| Vec3::from(*p).distance_squared(center)).fold(0.0f32, f32::max).sqrt();
        let mut sub = Submesh { material: 0, part: 0, vertex_base, vertex_count: piece.pos.len() as u32, center: center.to_array(), radius, lod_count: piece.lod_count, ..Default::default() };
        for l in 0..piece.lod_count as usize {
            let lod = piece.lods[l];
            sub.lods[l] = Lod { first_index: index_base + lod.first_index, index_count: lod.index_count, first_meshlet: meshlet_base + lod.first_meshlet, meshlet_count: lod.meshlet_count, error: lod.error, _pad: [0; 3] };
        }
        let batch = (MESHLET_VERTICES as u32 / most_v).min(MESHLET_TRIANGLES as u32 / most_t).clamp(1, 31);
        info.push(PieceInfo { submesh: out.submeshes.len() as u32, x: [lo.x, hi.x], y_abs: lo.y.abs().max(hi.y.abs()), batch });
        out.submeshes.push(sub);
    }
    info
}

/// The vertex stage's math in 32-bit, for tests and tools: position relative
/// to the curve's center, and the normal. Keep in step with `bend_vertex` in
/// `wts-render/shaders/common.glsl`.
pub fn bend_f32(c: &GpuCurve, k: u32, v: [f32; 3], n: [f32; 3]) -> (Vec3, Vec3) {
    let (q0, d, m0, m1) = (Vec3::from(c.q0), Vec3::from(c.d), Vec3::from(c.m0), Vec3::from(c.m1));
    let copies = c.copies as f32;
    let mut along = ((c.z_hi - v[2]) / c.div).clamp(0.0, 1.0);
    if along > 0.999999 {
        along = 1.0;
    }
    let (t, x, y, nx, nz);
    if c.kind == KIND_CURVE {
        t = ((k as f32 + along * c.cover_copies) / copies).min(1.0);
        x = v[0] * c.scale + c.start_off[0] * (1.0 - t) + c.end_off[0] * t;
        y = v[1] * c.scale + c.start_off[1] * (1.0 - t) + c.end_off[1] * t;
        (nx, nz) = (n[0], n[2]);
    } else {
        if c.kind == crate::bent::KIND_TEMPLATE_LEFT {
            along = 1.0 - along;
            x = -(v[0] + c.offset);
            (nx, nz) = (-n[0], -n[2]);
        } else {
            x = v[0] + c.offset;
            (nx, nz) = (n[0], n[2]);
        }
        t = (k as f32 + along) / copies;
        y = v[1];
    }
    let (t2, t3) = (t * t, t * t * t);
    let p = q0 + (3.0 * t2 - 2.0 * t3) * d + (t3 - 2.0 * t2 + t) * m0 + (t3 - t2) * m1;
    let dv = (6.0 * t - 6.0 * t2) * d + (3.0 * t2 - 4.0 * t + 1.0) * m0 + (3.0 * t2 - 2.0 * t) * m1;
    let flat = Vec3::new(dv.x, 0.0, dv.z).try_normalize().unwrap_or(Vec3::NEG_Z);
    let right = Vec3::new(-flat.z, 0.0, flat.x);
    let fwd = dv.try_normalize().unwrap_or(Vec3::NEG_Z);
    let up = right.cross(fwd).try_normalize().unwrap_or(Vec3::Y);
    (p + right * x + up * y, right * nx + up * n[1] - fwd * nz)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bent::{BentMesh, CurveRec, KIND_TEMPLATE_LEFT, KIND_TEMPLATE_RIGHT, Segment};
    use crate::sector::{SectorDraw, SectorInstance};
    use std::sync::Arc;

    /// A fence post strip: 3 m long, 0.4 m wide, 1.5 m high, four cross-sections.
    fn piece() -> SourcePiece {
        let mut pos = Vec::new();
        let mut nrm = Vec::new();
        let mut uv = Vec::new();
        for i in 0..4 {
            let z = -(i as f32);
            pos.extend([[-0.2, 0.0, z], [0.2, 0.0, z], [0.0, 1.5, z]]);
            nrm.extend([[-0.8, 0.6, 0.0], [0.8, 0.6, 0.0], [0.0, 0.6, 0.8]]);
            uv.extend([[0.0, z], [1.0, z], [0.5, z]]);
        }
        let mut idx = Vec::new();
        for i in 0..3u32 {
            let (a, b) = (i * 3, i * 3 + 3);
            idx.extend([a, a + 1, b, a + 1, b + 1, b, a + 1, a + 2, b + 1, a + 2, b + 2, b + 1]);
        }
        SourcePiece::cook(&pos, &nrm, &uv, &idx)
    }

    fn package(params: Vec<BendParams>, segments: Vec<Segment>) -> SectorPackage {
        let origin = [-104_000.0, 0.0, 12_000.0];
        let anchor = [-102_000.0, 0.0, 14_000.0];
        let n = segments.len() as u32;
        let mut pkg = SectorPackage::default();
        pkg.origin = origin;
        pkg.meshes = vec![StoredMesh::Bent(BentMesh { anchor, params, segments, submeshes: vec![n] })];
        pkg.pieces = vec![Arc::new(piece())];
        pkg.materials = vec!["/m.mat".into()];
        pkg.instances = vec![SectorInstance { local: [2000.0, 0.0, 2000.0], basis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] }];
        pkg.draws = vec![SectorDraw { mesh: 0, submesh: 0, instance: 0, material: 0 }];
        pkg
    }

    /// An S-bend that also climbs, far from the sector origin.
    fn bend() -> CurveRec {
        CurveRec { p0: [-100_310.0, 12.0, 15_650.0], m0: [90.0, 6.0, -40.0], p1: [-100_230.0, 19.0, 15_600.0], m1: [40.0, -3.0, -90.0] }
    }

    #[test]
    fn the_vertex_stage_matches_the_cpu_bend() {
        let kinds = [
            BendParams { kind: KIND_CURVE, copies: 31, z_hi: 0.0, div: 3.0, scale: 1.3, start_off: [0.5, 0.1], end_off: [-0.7, 0.4], cover: 1.0 / 31.0, curve: bend(), ..Default::default() },
            BendParams { kind: KIND_CURVE, copies: 12, z_hi: 0.0, div: 3.0, scale: 1.0, cover: 3.0 / 96.0, curve: bend(), ..Default::default() },
            BendParams { kind: KIND_TEMPLATE_RIGHT, copies: 31, z_hi: 0.0, div: 3.0, offset: 7.5, curve: bend(), ..Default::default() },
            BendParams { kind: KIND_TEMPLATE_LEFT, copies: 31, z_hi: 0.0, div: 3.0, offset: 7.5, curve: bend(), ..Default::default() },
        ];
        for p in kinds {
            let segments = (0..p.copies).map(|k| Segment { params: 0, piece: 0, k }).collect();
            let pkg = package(vec![p], segments);
            let g = pkg.gpu_bent();
            assert_eq!((g.curves.len(), g.draws.len(), g.on_gpu[0]), (1, 1, true));
            let (c, draw) = (&g.curves[0], &g.draws[0]);
            assert_eq!((draw.first_copy, draw.copies, g.copies), (0, p.copies, u64::from(p.copies)));
            let world = DVec3::from(pkg.origin) + Vec3::from(c.center).as_dvec3();
            let src = &pkg.pieces[0];
            let (mut worst, mut worst_n, mut far) = (0.0f64, 0.0f64, 0.0f64);
            for k in 0..p.copies {
                for i in 0..src.pos.len() {
                    let (want, want_n) = p.bend(k, src.pos[i], src.nrm[i]);
                    let (got, got_n) = bend_f32(c, k, src.pos[i], src.nrm[i]);
                    worst = worst.max((world + got.as_dvec3()).distance(want));
                    worst_n = worst_n.max(got_n.as_dvec3().distance(want_n));
                    far = far.max(got.length() as f64);
                }
            }
            // 32-bit against 64-bit on a 100 m curve: micrometres.
            assert!(worst < 5e-5, "position off by {worst} m (kind {})", p.kind);
            assert!(worst_n < 1e-4, "normal off by {worst_n}");
            // The draw's sphere holds every bent vertex.
            assert!(far <= f64::from(draw.radius), "{far} > {}", draw.radius);
        }
    }

    #[test]
    fn copies_meet_without_a_gap() {
        // Where one copy ends and the next starts the two vertices are the same bits.
        for kind in [KIND_CURVE, KIND_TEMPLATE_RIGHT, KIND_TEMPLATE_LEFT] {
            let p = BendParams { kind, copies: 37, z_hi: 0.0, div: 3.0, scale: 1.0, offset: 2.0, cover: 1.0 / 37.0, curve: bend(), ..Default::default() };
            let pkg = package(vec![p], vec![Segment { params: 0, piece: 0, k: 0 }]);
            let c = pkg.gpu_bent().curves[0];
            for k in 0..36 {
                let (end, start) = if kind == KIND_TEMPLATE_LEFT { ([0.2, 0.0, 0.0], [0.2, 0.0, -3.0]) } else { ([0.2, 0.0, -3.0], [0.2, 0.0, 0.0]) };
                let a = bend_f32(&c, k, end, [0.0, 1.0, 0.0]).0;
                let b = bend_f32(&c, k + 1, start, [0.0, 1.0, 0.0]).0;
                assert_eq!(a.to_array().map(f32::to_bits), b.to_array().map(f32::to_bits), "kind {kind} copy {k}");
            }
        }
    }

    #[test]
    fn runs_follow_the_copies_a_piece_has() {
        // Copies 0, 1, 2 and 5, 6 of one piece: two draws.
        let p = BendParams { kind: KIND_CURVE, copies: 8, z_hi: 0.0, div: 3.0, scale: 1.0, cover: 0.125, curve: bend(), ..Default::default() };
        let pkg = package(vec![p], [0, 1, 2, 5, 6].iter().map(|k| Segment { params: 0, piece: 0, k: *k }).collect());
        let g = pkg.gpu_bent();
        assert_eq!(g.draws.iter().map(|d| (d.first_copy, d.copies)).collect::<Vec<_>>(), vec![(0, 3), (5, 2)]);
        assert_eq!((g.curves.len(), g.copies, g.bent_vertices), (1, 5, 60));
        // The piece mesh: 12 vertices, one submesh, meshlet numbers inside the mesh.
        let s = g.pieces.submeshes[0];
        assert_eq!((g.pieces.vertices.len(), g.pieces.submeshes.len(), s.vertex_count), (12, 1, 12));
        assert!(g.draws[0].batch >= 1 && g.draws[0].batch * 12 <= 64);
        // Too many copies for the draw record: left to the CPU path.
        let long = BendParams { copies: MAX_COPIES + 1, ..p };
        let g = package(vec![long], vec![Segment { params: 0, piece: 0, k: 0 }]).gpu_bent();
        assert!(!g.on_gpu[0] && g.draws.is_empty());
    }
}

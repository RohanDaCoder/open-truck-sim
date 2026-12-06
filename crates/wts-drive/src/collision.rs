//! World collision from sector packages.
//!
//! Each sector becomes one static triangle mesh in sector-local `f32`
//! (relative to the sector's `f64` origin), built on a background job and
//! swapped in by [`CollisionWorld::poll`], which only moves an `Arc`.
//!
//! What goes in: the ground a truck can stand on. That is every mesh the
//! world build generates (roads, terrain, kerbs, sidewalks, prefab ground)
//! and the placed models whose path names ground ([`GROUND_MODEL_WORDS`]:
//! prefabs, bridges, tunnels). Triangles steeper than [`MAX_SLOPE_COS`] are
//! left out, so walls and rails are not ground. Buildings, signs, plants and
//! traffic are not in yet.
//!
//! Determinism: a tick only ever sees the sectors [`CollisionWorld::view`]
//! returns for the truck's position, which is a fixed set (the sectors within
//! [`REACH`] of it) and is only handed out when every one of them is loaded.
//! Until then the simulation does not tick. So the result of a ray never
//! depends on when a background build finished or on how many workers ran.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use rapier3d::math::Vector;
use rapier3d::parry::query::{Ray, RayCast};
use rapier3d::parry::shape::TriMesh;
use wts_cook::blob::MeshView;
use wts_cook::{CookedMesh, Decoder, Store, Submesh, Vertex};
use wts_jobs::{Handle, Jobs};
use wts_stream::SectorId;
use wts_world::{SectorDraw, SectorPackage};

/// Edge of a sector, metres (the SCS grid, as `wts_stream` documents it).
pub const SECTOR_SIZE: f64 = 4000.0;

/// A tick needs every sector whose square comes within this distance of the
/// truck. Items are built whole by the sector that owns their anchor, so a
/// road or terrain piece can reach this far into a neighbor.
pub const REACH: f64 = 500.0;

/// Models with one of these in their path are ground.
pub const GROUND_MODEL_WORDS: [&str; 5] = ["/prefab", "bridge", "overpass", "tunnel", "/road"];

/// Triangles whose normal is further than this from vertical are not ground
/// (cosine; 0.35 is about 70 degrees).
pub const MAX_SLOPE_COS: f32 = 0.35;

/// The one place that reads a generated mesh out of a package. `scratch` is
/// the decode buffer, reused from mesh to mesh.
fn with_generated_mesh(pkg: &SectorPackage, mesh: u32, scratch: &mut CookedMesh, f: &mut dyn FnMut(&[Vertex], &[u32], &[Submesh])) {
    if let Some(i) = pkg.generated_index(mesh) {

        pkg.decode_mesh(i, scratch);
        f(&scratch.vertices, &scratch.indices, &scratch.submeshes);
    }
}

/// Where a ray met the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// Distance along the ray, metres.
    pub distance: f32,
    /// Unit normal, facing against the ray.
    pub normal: [f32; 3],
}

/// The collision of one sector.
pub struct SectorCollision {
    pub id: SectorId,
    /// The sector's minimum corner at height 0, world frame.
    pub origin: [f64; 3],
    mesh: Option<TriMesh>,
    min: [f32; 3],
    max: [f32; 3],
    pub triangles: u32,
    /// Wall time of the build, milliseconds (for reports only).
    pub build_ms: f32,
}

#[derive(Default)]
struct Soup {
    vertices: Vec<Vector>,
    indices: Vec<[u32; 3]>,
}

impl Soup {
    /// Adds the top-level triangles of one submesh placed at an instance.
    fn add(&mut self, vertices: &[Vertex], indices: &[u32], sub: &Submesh, local: [f32; 3], basis: [[f32; 3]; 3]) {
        let lod = sub.lods[0];
        let Some(idx) = indices.get(lod.first_index as usize..(lod.first_index + lod.index_count) as usize) else { return };
        // Indices count from the submesh's first vertex; a mesh that counts
        // from the start of the vertex array is told apart by its range.
        let local_indices = idx.iter().all(|&i| i < sub.vertex_count);
        let base = if local_indices { sub.vertex_base as usize } else { 0 };
        let count = if local_indices { sub.vertex_count as usize } else { vertices.len() };
        let Some(verts) = vertices.get(base..base + count) else { return };
        let (bx, by, bz) = (Vector::from(basis[0]), Vector::from(basis[1]), Vector::from(basis[2]));
        let first = self.vertices.len() as u32;
        self.vertices.extend(verts.iter().map(|v| Vector::from(local) + bx * v.pos[0] + by * v.pos[1] + bz * v.pos[2]));
        for t in idx.chunks_exact(3) {
            if t.iter().any(|&i| i as usize >= count) {
                continue;
            }
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| self.vertices[(first + i) as usize]);
            let n = (b - a).cross(c - a);
            let len = n.length();
            if len > 1e-6 && n.y.abs() >= MAX_SLOPE_COS * len {
                self.indices.push([first + t[0], first + t[1], first + t[2]]);
            }
        }
    }

    fn finish(self, id: SectorId, origin: [f64; 3], started: Instant) -> SectorCollision {
        let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
        for t in &self.indices {
            for &i in t {
                let p = self.vertices[i as usize].to_array();
                for k in 0..3 {
                    min[k] = min[k].min(p[k]);
                    max[k] = max[k].max(p[k]);
                }
            }
        }
        let triangles = self.indices.len() as u32;
        let mesh = if self.indices.is_empty() { None } else { TriMesh::new(self.vertices, self.indices).ok() };
        SectorCollision { id, origin, mesh, min, max, triangles, build_ms: started.elapsed().as_secs_f32() * 1000.0 }
    }
}

impl SectorCollision {
    /// Builds the ground of a package. `store` is the cooked-asset store the
    /// package's models are read from; without it only generated meshes are
    /// ground. It decodes every ground mesh, so it only runs on a job:
    /// [`CollisionWorld::submit`] is the way in.
    pub fn build(pkg: &SectorPackage, store: Option<&Store>) -> SectorCollision {
        Self::build_on(pkg, store, None)
    }

    /// [`Self::build`] with the meshes decoded on `jobs` (streaming class),
    /// many at a time. The triangles come out in the same order as on one
    /// thread: each mesh's part is made on its own, then the parts are joined
    /// in the package's order.
    pub fn build_on(pkg: &SectorPackage, store: Option<&Store>, jobs: Option<&Jobs>) -> SectorCollision {
        wts_trace::span!("collision_build");
        let started = Instant::now();
        let ground_model: Vec<bool> = pkg.models.iter().map(|m| GROUND_MODEL_WORDS.iter().any(|w| m.contains(w))).collect();
        // Draws sorted by mesh so each model is decoded once.
        let mut draws: Vec<&SectorDraw> = pkg.draws.iter().filter(|d| ground_model.get(d.mesh as usize).copied().unwrap_or(true)).collect();
        draws.sort_by_key(|d| (d.mesh, d.submesh, d.instance));
        // One group per mesh.
        let mut groups: Vec<std::ops::Range<usize>> = Vec::new();
        let mut at = 0;
        while at < draws.len() {
            let mesh = draws[at].mesh;
            let end = at + draws[at..].iter().take_while(|d| d.mesh == mesh).count();
            groups.push(at..end);
            at = end;
        }
        thread_local! {
            static TOOLS: std::cell::RefCell<(Option<Decoder>, CookedMesh)> = std::cell::RefCell::new((Decoder::new().ok(), CookedMesh::default()));
        }
        let part_of = |g: &std::ops::Range<usize>| {
            TOOLS.with(|t| {
                let (decoder, scratch) = &mut *t.borrow_mut();
                let group = &draws[g.clone()];
                let mesh = group[0].mesh;
                let mut part = Soup::default();
                let mut done = BTreeSet::new();
                let mut place = |vertices: &[Vertex], indices: &[u32], subs: &[Submesh]| {
                    for d in group {
                        // The same submesh at the same instance can be drawn with
                        // several materials: once is enough here.
                        if !done.insert((d.mesh, d.submesh, d.instance)) {
                            continue;
                        }
                        if let (Some(sub), Some(inst)) = (subs.get(d.submesh as usize), pkg.instances.get(d.instance as usize)) {
                            part.add(vertices, indices, sub, inst.local, inst.basis);
                        }
                    }
                };
                if (mesh as usize) < pkg.models.len() {
                    if let (Some(store), Some(dec)) = (store, decoder.as_mut())
                        && let Some(view) = store.mesh(&pkg.models[mesh as usize], dec).and_then(MeshView::new)
                    {
                        place(view.vertices(), view.indices(), view.submeshes());
                    }
                } else {
                    with_generated_mesh(pkg, mesh, scratch, &mut place);
                }
                part
            })
        };
        let mut soup = Soup::default();
        // A window at a time bounds what is held between the two passes.
        for window in groups.chunks(256) {
            let parts: Vec<Soup> = match jobs {
                Some(jobs) if window.len() > 1 => {
                    let slots: Vec<std::sync::Mutex<Soup>> = window.iter().map(|_| std::sync::Mutex::new(Soup::default())).collect();
                    jobs.par_for_at(wts_jobs::Priority::Streaming, "ground meshes", 0..window.len(), 1, |r| {
                        for i in r {
                            *slots[i].lock().unwrap_or_else(|e| e.into_inner()) = part_of(&window[i]);
                        }
                    });
                    slots.into_iter().map(|s| s.into_inner().unwrap_or_else(|e| e.into_inner())).collect()
                }
                _ => window.iter().map(part_of).collect(),
            };
            for part in parts {
                let base = soup.vertices.len() as u32;
                soup.vertices.extend(part.vertices);
                soup.indices.extend(part.indices.iter().map(|t| t.map(|i| i + base)));
            }
        }
        soup.finish(pkg.id, pkg.origin, started)
    }

    /// A hash of the mesh's vertices and triangles: two builds with the same
    /// fingerprint give every ray the same answer.
    pub fn fingerprint(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        let mut eat = |v: u64| h = (h ^ v).wrapping_mul(0x100000001b3);
        if let Some(m) = &self.mesh {
            for v in m.vertices() {
                [v.x, v.y, v.z].iter().for_each(|c| eat(u64::from(c.to_bits())));
            }
            for t in m.indices() {
                t.iter().for_each(|&i| eat(u64::from(i)));
            }
        }
        eat(u64::from(self.triangles));
        h
    }

    /// Collision from plain triangles in sector-local coordinates (test pads).
    pub fn from_triangles(id: SectorId, origin: [f64; 3], vertices: &[[f32; 3]], indices: &[[u32; 3]]) -> SectorCollision {
        let soup = Soup { vertices: vertices.iter().map(|&v| Vector::from(v)).collect(), indices: indices.to_vec() };
        soup.finish(id, origin, Instant::now())
    }

    /// Casts a ray given in world `f64`. `max` is the longest distance looked at.
    pub fn cast(&self, from: [f64; 3], dir: [f32; 3], max: f32) -> Option<Hit> {
        let mesh = self.mesh.as_ref()?;
        let o = [0, 1, 2].map(|k| (from[k] - self.origin[k]) as f32);
        // The ray's box against the mesh's box.
        for k in 0..3 {
            let end = o[k] + dir[k] * max;
            if o[k].max(end) < self.min[k] || o[k].min(end) > self.max[k] {
                return None;
            }
        }
        let d = Vector::from(dir);
        let hit = mesh.cast_local_ray_and_get_normal(&Ray::new(Vector::from(o), d), max, false)?;
        let n = if hit.normal.dot(d) > 0.0 { -hit.normal } else { hit.normal };
        Some(Hit { distance: hit.time_of_impact, normal: n.to_array() })
    }
}

/// The sector a world position is in.
pub fn sector_of(x: f64, z: f64) -> SectorId {
    SectorId::new((x / SECTOR_SIZE).floor() as i32, (z / SECTOR_SIZE).floor() as i32)
}

/// The sectors a tick at `pos` needs, in a fixed order (those of the map only
/// when `known` is given).
fn needed(pos: [f64; 3], known: Option<&BTreeSet<SectorId>>) -> impl Iterator<Item = SectorId> + '_ {
    let lo = sector_of(pos[0] - REACH, pos[2] - REACH);
    let hi = sector_of(pos[0] + REACH, pos[2] + REACH);
    (lo.x..=hi.x).flat_map(move |x| (lo.z..=hi.z).map(move |z| SectorId::new(x, z))).filter(move |id| known.is_none_or(|k| k.contains(id)))
}

/// The collision a tick may look at: up to four sectors (`REACH` is far less
/// than a sector, so a position needs at most 2 by 2).
#[derive(Clone, Default)]
pub struct CollisionView {
    sectors: [Option<Arc<SectorCollision>>; 4],
}

impl CollisionView {
    /// The nearest ground along a ray from a world position.
    pub fn cast(&self, from: [f64; 3], dir: [f32; 3], max: f32) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        for s in self.sectors.iter().flatten() {
            if let Some(h) = s.cast(from, dir, best.map_or(max, |b| b.distance)) {
                if best.is_none_or(|b| h.distance < b.distance) {
                    best = Some(h);
                }
            }
        }
        best
    }

    /// A view of fixed sectors (tests and tools).
    pub fn of(sectors: &[Arc<SectorCollision>]) -> CollisionView {
        let mut v = CollisionView::default();
        for (slot, s) in v.sectors.iter_mut().zip(sectors) {
            *slot = Some(s.clone());
        }
        v
    }
}

/// Loaded sector collision plus the builds in flight.
#[derive(Default)]
pub struct CollisionWorld {
    sectors: BTreeMap<SectorId, Arc<SectorCollision>>,
    pending: Vec<(SectorId, Handle<Option<SectorCollision>>)>,
    known: Option<BTreeSet<SectorId>>,
    failed: BTreeSet<SectorId>,
}

impl CollisionWorld {
    pub fn new() -> Self {
        Self::default()
    }

    /// Names the sectors the map has. Others are never waited for.
    pub fn set_known(&mut self, ids: impl IntoIterator<Item = SectorId>) {
        self.known = Some(ids.into_iter().collect());
    }

    /// Starts building a sector's collision on a job. `source` produces the
    /// package (from a loader's cache or a build); it runs on the job too.
    /// Does nothing when the sector is loaded or already being built.
    pub fn submit(&mut self, jobs: &Jobs, id: SectorId, store: Option<Arc<Store>>, source: impl FnOnce() -> Result<Arc<SectorPackage>> + Send + 'static) {
        if self.sectors.contains_key(&id) || self.pending.iter().any(|p| p.0 == id) || self.failed.contains(&id) {
            return;
        }
        // Streaming class: a build takes up to a second, and a job spawned from the frame thread
        // without a class is frame-critical (docs/threads.md).
        let pool = jobs.clone();
        let handle = jobs.spawn_in(wts_jobs::Priority::Streaming, move || match source() {
            Ok(pkg) => Some(SectorCollision::build_on(&pkg, store.as_deref(), Some(&pool))),
            Err(e) => {
                eprintln!("collision for sector {} {}: {e:#}", id.x, id.z);
                None
            }
        });
        self.pending.push((id, handle));
    }

    /// Swaps in every finished build. Never waits. Returns how many arrived.
    pub fn poll(&mut self) -> usize {
        let mut arrived = 0;
        let mut i = 0;
        while i < self.pending.len() {
            if self.pending[i].1.is_done() {
                let (id, handle) = self.pending.swap_remove(i);
                match handle.join() {
                    Some(c) => {
                        self.sectors.insert(id, Arc::new(c));
                    }
                    None => {
                        self.failed.insert(id);
                    }
                }
                arrived += 1;
            } else {
                i += 1;
            }
        }
        arrived
    }

    /// Puts a built sector in directly.
    pub fn insert(&mut self, c: SectorCollision) {
        self.sectors.insert(c.id, Arc::new(c));
    }

    pub fn remove(&mut self, id: SectorId) {
        self.sectors.remove(&id);
    }

    pub fn get(&self, id: SectorId) -> Option<&Arc<SectorCollision>> {
        self.sectors.get(&id)
    }

    pub fn loaded(&self) -> impl Iterator<Item = SectorId> + '_ {
        self.sectors.keys().copied()
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Sectors a tick at `pos` needs.
    pub fn needed(&self, pos: [f64; 3]) -> impl Iterator<Item = SectorId> + '_ {
        needed(pos, self.known.as_ref())
    }

    /// Sectors a tick at `pos` needs and does not have (and has not failed).
    pub fn missing(&self, pos: [f64; 3]) -> impl Iterator<Item = SectorId> + '_ {
        self.needed(pos).filter(|id| !self.sectors.contains_key(id) && !self.failed.contains(id))
    }

    /// The collision for a tick at `pos`, or None while a needed sector is
    /// still loading (the simulation must wait, not tick).
    pub fn view(&self, pos: [f64; 3]) -> Option<CollisionView> {
        let mut v = CollisionView::default();
        for (slot, id) in self.needed(pos).enumerate() {
            match self.sectors.get(&id) {
                Some(s) => v.sectors[slot] = Some(s.clone()),
                None if self.failed.contains(&id) => {}
                None => return None,
            }
        }
        Some(v)
    }
}

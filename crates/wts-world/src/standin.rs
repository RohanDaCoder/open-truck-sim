//! Ground stand-in pieces of prefab models.
//!
//! A prefab model can hold pieces whose material samples `ter_trans_placeholder.tobj`, a flat
//! green texture (see [`crate::build::StandIn`] for the same pieces in road templates). The game
//! shows the ground around the prefab there. Here those pieces leave the model's draws and are
//! built as ground: each piece takes the ground material at the inner edge of the terrain of the
//! prefab node nearest to it (`quads[i]` of the item's `.data` payload, in descriptor node order;
//! see sidewalk.rs), with the texture coordinates every generated ground mesh uses.
//!
//! A prefab whose nodes carry no terrain materials keeps its pieces as they are.
//!
//! Source: the texture's name and the stock pictures of the parity set (Barstow rail yard,
//! farmland), where the pieces show the ground beside them. Our own rule for which ground.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use glam::{DQuat, DVec3, Vec3};
use wts_formats::defs::WorldDefs;
use wts_formats::map::items::{Prefab, PrefabData};
use wts_formats::model::Model;
use wts_formats::vfs::Vfs;

use crate::build::{Built, MeshClass, ONLY_PARTS, ground_uv, inner_ground, is_stand_in};

/// The model at `pmd` when one of its materials is a stand-in, read once for the run.
fn model(vfs: &Vfs, pmd: &str) -> Option<Arc<Model>> {
    static MEMO: OnceLock<Mutex<HashMap<String, Option<Arc<Model>>>>> = OnceLock::new();
    let memo = MEMO.get_or_init(Default::default);
    if let Some(m) = memo.lock().unwrap_or_else(PoisonError::into_inner).get(pmd) {
        return m.clone();
    }
    let m = Model::load(vfs, pmd)
        .ok()
        .filter(|m| {
            m.desc
                .materials
                .iter()
                .flatten()
                .any(|mat| is_stand_in(vfs, mat))
        })
        .map(Arc::new);
    memo.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(pmd.to_string(), m.clone());
    m
}

/// One placed prefab.
pub(crate) struct Placed<'a> {
    pub(crate) prefab: &'a Prefab,
    pub(crate) data: Option<&'a PrefabData>,
    pub(crate) desc: &'a wts_formats::ppd::Descriptor,
    pub(crate) pmd: &'a str,
    pub(crate) look: u64,
    pub(crate) at: DVec3,
    pub(crate) rot: DQuat,
    /// The item header flags (bit 4 reduces optional part names).
    pub(crate) flags: u32,
}

/// The stand-in pieces of a placed prefab as a ground mesh, and the model's material numbers
/// (in its look) that the mesh replaces. `None` when the model has no such piece or the prefab
/// has no ground to give.
pub(crate) fn prefab_ground(
    vfs: &Vfs,
    defs: &WorldDefs,
    w: &Placed<'_>,
) -> Option<(Built, Vec<u32>)> {
    let m = model(vfs, w.pmd)?;
    let mats = m.desc.materials.get(m.look_index(w.look))?;
    let stand: Vec<u32> = (0..mats.len())
        .filter(|&i| is_stand_in(vfs, &mats[i]))
        .map(|i| i as u32)
        .collect();
    if stand.is_empty() {
        return None;
    }
    // Ground per descriptor node, with the node's place in the world.
    let grounds: Vec<(DVec3, String)> = w
        .data
        .into_iter()
        .flat_map(|d| d.quads.iter().enumerate())
        .filter(|(_, q)| !q.materials.is_empty())
        .filter_map(|(k, q)| {
            Some((
                w.at + w.rot * Vec3::from(w.desc.nodes.get(k)?.position).as_dvec3(),
                inner_ground(defs, q)?,
            ))
        })
        .collect();
    if std::env::var_os("WTS_STANDIN_DEBUG").is_some() {
        eprintln!(
            "stand-in {} at {:.0} {:.0}: materials {stand:?}, grounds {:?}",
            w.pmd,
            w.at.x,
            w.at.z,
            grounds.iter().map(|g| g.1.as_str()).collect::<Vec<_>>()
        );
    }
    if grounds.is_empty() {
        return None;
    }
    let variant = m.variant_index(w.prefab.head.variant.0);
    let listed = wts_formats::optional_parts(
        &w.prefab
            .head
            .additional_parts
            .iter()
            .map(|t| t.0)
            .collect::<Vec<u64>>(),
        w.flags & wts_formats::PREFAB_REDUCE_PARTS != 0,
    );
    let mut built = Built::new(MeshClass::Sidewalk, w.at);
    for piece in &m.pieces {
        let extra = m
            .part_names
            .get(piece.part)
            .is_some_and(|name| listed.contains(name));
        let shown =
            (w.prefab.head.variant.0 != ONLY_PARTS && m.shows(variant, piece.part)) || extra;
        if !shown || !stand.contains(&(piece.material as u32)) || piece.positions.is_empty() {
            continue;
        }
        let world: Vec<DVec3> = piece
            .positions
            .iter()
            .map(|v| w.at + w.rot * Vec3::from(*v).as_dvec3())
            .collect();
        let centre = world.iter().sum::<DVec3>() / world.len() as f64;
        let Some((_, ground)) = grounds.iter().min_by(|a, b| {
            a.0.distance_squared(centre)
                .total_cmp(&b.0.distance_squared(centre))
        }) else {
            continue;
        };
        let batch = built.batches.entry(ground.clone()).or_default();
        let base = batch.pos.len() as u32;
        for (p, n) in world.iter().zip(&piece.normals) {
            batch.pos.push((*p - built.anchor).as_vec3().to_array());
            batch
                .nrm
                .push((w.rot * Vec3::from(*n).as_dvec3()).as_vec3().to_array());
            batch.uv.push(ground_uv(built.anchor, *p));
        }
        batch.idx.extend(piece.indices.iter().map(|i| base + i));
    }
    (!built.is_empty()).then_some((built, stand))
}

/// How far a template's shown pieces reach towards the road's centre line: the smallest x of the
/// template laid `offset` off the line (negative when it crosses the line).
pub(crate) fn template_inner(template: &Model, variant: u64, offset: f32) -> f32 {
    let variant = template.variant_index(variant);
    template
        .pieces
        .iter()
        .filter(|p| template.shows(variant, p.part))
        .flat_map(|p| &p.positions)
        .map(|p| p[0] + offset)
        .fold(f32::MAX, f32::min)
}

/// The ground between the two carriageways of a road whose look sets them apart (`road_offset`).
///
/// The road templates end at their inner edges and nothing else of the item covers the gap: the
/// road's `.data` payload names a `center_material` (with a colour) for it. Built as a flat strip
/// along the road from the left carriageway's inner edge (`inner[1]` metres left of the centre
/// line) to the right one's (`inner[0]` metres right), lowered like all generated ground.
///
/// Source: the payload's field names (SCS modding wiki map format, as parsed by `rw_scsmap`) and
/// the stock picture of I-5 in the Central Valley (-111891, -20228), where the median is ground.
/// The flat shape is our own.
pub(crate) fn median_ground(
    a: &wts_formats::map::Node,
    b: &wts_formats::map::Node,
    length: f64,
    inner: [f32; 2],
    material: &str,
    out: &mut Built,
) {
    let (right, left) = (f64::from(inner[0]), f64::from(inner[1]));
    if right + left < 0.3 || length < 0.5 {
        return;
    }
    let rows = ((length / 5.0).ceil() as usize).clamp(1, 400);
    let batch = out.batches.entry(material.to_string()).or_default();
    let base = batch.pos.len() as u32;
    for r in 0..=rows {
        let (p, across, up, _) = crate::build::frame(a, b, r as f64 / rows as f64);
        for x in [-left, right] {
            let w = p + across * x - up * crate::build::GROUND_DROP;
            batch.pos.push((w - out.anchor).as_vec3().to_array());
            batch.nrm.push(up.as_vec3().to_array());
            batch.uv.push(ground_uv(out.anchor, w));
        }
    }
    for r in 0..rows as u32 {
        let v = base + r * 2;
        let quad = [v, v + 1, v + 2, v + 3]
            .map(|i| DVec3::from(Vec3::from(batch.pos[i as usize]).as_dvec3()));
        batch
            .idx
            .extend(crate::terrain::quad_indices(quad).map(|i| v + i));
    }
}

/// The model at `pmd` when it has a part whose name starts with `terrain_`, read once for the run.
fn terrain_model(vfs: &Vfs, pmd: &str) -> Option<Arc<Model>> {
    static MEMO: OnceLock<Mutex<HashMap<String, Option<Arc<Model>>>>> = OnceLock::new();
    let memo = MEMO.get_or_init(Default::default);
    if let Some(m) = memo.lock().unwrap_or_else(PoisonError::into_inner).get(pmd) {
        return m.clone();
    }
    let m = Model::load(vfs, pmd)
        .ok()
        .filter(|m| m.part_names.iter().any(|n| is_terrain_part(*n)))
        .map(Arc::new);
    memo.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(pmd.to_string(), m.clone());
    m
}

fn is_terrain_part(name: u64) -> bool {
    wts_formats::map::Token(name)
        .to_string()
        .starts_with("terrain_")
}

/// The `terrain_*` parts of a placed model as ground in the item's own terrain material, and the
/// model's material numbers the mesh replaces.
///
/// A model item carries a terrain material, colour and rotation (map format: the model item's
/// terrain fields, TruckLib `Model.TerrainMaterial`). Models such as
/// `terrain_decal_model_no_decal` hold flat pieces in parts named `terrain_t1_1` .. whose own
/// material is a plain dirt texture; in the stock pictures of the parity set (I-15 desert spot)
/// those places show the ground the item names, not dirt. A material that other parts of the
/// model also use stays in the model's draws, and its terrain pieces with it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn model_ground(
    vfs: &Vfs,
    pmd: &str,
    look: u64,
    variant: u64,
    parts: &[u64],
    material: &str,
    at: DVec3,
    basis: glam::Mat3,
) -> Option<(Built, Vec<u32>)> {
    let m = terrain_model(vfs, pmd)?;
    let _ = look;
    let v = m.variant_index(variant);
    let shown = |part: usize| {
        (variant != ONLY_PARTS && m.shows(v, part))
            || m.part_names.get(part).is_some_and(|n| parts.contains(n))
    };
    let terrain = |part: usize| m.part_names.get(part).is_some_and(|n| is_terrain_part(*n));
    let shared: Vec<u32> = m
        .pieces
        .iter()
        .filter(|p| !terrain(p.part))
        .map(|p| p.material as u32)
        .collect();
    let mut built = Built::new(MeshClass::Sidewalk, at);
    let mut hide = Vec::new();
    for piece in &m.pieces {
        let mat = piece.material as u32;
        if !terrain(piece.part) || shared.contains(&mat) {
            continue;
        }
        if !hide.contains(&mat) {
            hide.push(mat);
        }
        if !shown(piece.part) || piece.positions.is_empty() {
            continue;
        }
        let batch = built.batches.entry(material.to_string()).or_default();
        let base = batch.pos.len() as u32;
        let normal = basis.inverse().transpose();
        for (p, n) in piece.positions.iter().zip(&piece.normals) {
            let w = at + (basis * Vec3::from(*p)).as_dvec3() - DVec3::Y * crate::build::GROUND_DROP;
            batch.pos.push((w - built.anchor).as_vec3().to_array());
            batch
                .nrm
                .push((normal * Vec3::from(*n)).normalize_or_zero().to_array());
            batch.uv.push(ground_uv(built.anchor, w));
        }
        batch.idx.extend(piece.indices.iter().map(|i| base + i));
    }
    (!hide.is_empty()).then_some((built, hide))
}

/// The stand-in pieces of a prefab's kerb corner model as a ground mesh of `material`, and the
/// model's material numbers (in its look) that the mesh replaces. A corner model is placed by
/// sidewalk.rs, apart from the prefab's own model, so [`prefab_ground`] does not see it.
///
/// Source: the stock picture `green390` of the sign parity set (Barstow, a freeway entrance
/// corner), where the corner's piece shows the ground of the prefab node beside it.
pub(crate) fn corner_model_ground(
    vfs: &Vfs,
    pmd: &str,
    look: u64,
    variant: u64,
    material: &str,
    at: DVec3,
    rot: DQuat,
) -> Option<(Built, Vec<u32>)> {
    let m = model(vfs, pmd)?;
    let mats = m.desc.materials.get(m.look_index(look))?;
    let stand: Vec<u32> = (0..mats.len())
        .filter(|&i| is_stand_in(vfs, &mats[i]))
        .map(|i| i as u32)
        .collect();
    let v = m.variant_index(variant);
    let mut built = Built::new(MeshClass::Sidewalk, at);
    for piece in &m.pieces {
        if !m.shows(v, piece.part)
            || !stand.contains(&(piece.material as u32))
            || piece.positions.is_empty()
        {
            continue;
        }
        let batch = built.batches.entry(material.to_string()).or_default();
        let base = batch.pos.len() as u32;
        for (p, n) in piece.positions.iter().zip(&piece.normals) {
            let w = at + rot * Vec3::from(*p).as_dvec3();
            batch.pos.push((w - built.anchor).as_vec3().to_array());
            batch
                .nrm
                .push((rot * Vec3::from(*n).as_dvec3()).as_vec3().to_array());
            batch.uv.push(ground_uv(built.anchor, w));
        }
        batch.idx.extend(piece.indices.iter().map(|i| base + i));
    }
    (!built.is_empty()).then_some((built, stand))
}

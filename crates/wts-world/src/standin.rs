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
    let m = Model::load(vfs, pmd).ok().filter(|m| m.desc.materials.iter().flatten().any(|mat| is_stand_in(vfs, mat))).map(Arc::new);
    memo.lock().unwrap_or_else(PoisonError::into_inner).insert(pmd.to_string(), m.clone());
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
}

/// The stand-in pieces of a placed prefab as a ground mesh, and the model's material numbers
/// (in its look) that the mesh replaces. `None` when the model has no such piece or the prefab
/// has no ground to give.
pub(crate) fn prefab_ground(vfs: &Vfs, defs: &WorldDefs, w: &Placed<'_>) -> Option<(Built, Vec<u32>)> {
    let m = model(vfs, w.pmd)?;
    let mats = m.desc.materials.get(m.look_index(w.look))?;
    let stand: Vec<u32> = (0..mats.len()).filter(|&i| is_stand_in(vfs, &mats[i])).map(|i| i as u32).collect();
    if stand.is_empty() {
        return None;
    }
    // Ground per descriptor node, with the node's place in the world.
    let grounds: Vec<(DVec3, String)> = w
        .data
        .into_iter()
        .flat_map(|d| d.quads.iter().enumerate())
        .filter(|(_, q)| !q.materials.is_empty())
        .filter_map(|(k, q)| Some((w.at + w.rot * Vec3::from(w.desc.nodes.get(k)?.position).as_dvec3(), inner_ground(defs, q)?)))
        .collect();
    if std::env::var_os("WTS_STANDIN_DEBUG").is_some() {
        eprintln!("stand-in {} at {:.0} {:.0}: materials {stand:?}, grounds {:?}", w.pmd, w.at.x, w.at.z, grounds.iter().map(|g| g.1.as_str()).collect::<Vec<_>>());
    }
    if grounds.is_empty() {
        return None;
    }
    let variant = m.variant_index(w.prefab.head.variant.0);
    let mut built = Built::new(MeshClass::Sidewalk, w.at);
    for piece in &m.pieces {
        let extra = m.part_names.get(piece.part).is_some_and(|name| w.prefab.head.additional_parts.iter().any(|t| t.0 == *name));
        let shown = (w.prefab.head.variant.0 != ONLY_PARTS && m.shows(variant, piece.part)) || extra;
        if !shown || !stand.contains(&(piece.material as u32)) || piece.positions.is_empty() {
            continue;
        }
        let world: Vec<DVec3> = piece.positions.iter().map(|v| w.at + w.rot * Vec3::from(*v).as_dvec3()).collect();
        let centre = world.iter().sum::<DVec3>() / world.len() as f64;
        let Some((_, ground)) = grounds.iter().min_by(|a, b| a.0.distance_squared(centre).total_cmp(&b.0.distance_squared(centre))) else { continue };
        let batch = built.batches.entry(ground.clone()).or_default();
        let base = batch.pos.len() as u32;
        for (p, n) in world.iter().zip(&piece.normals) {
            batch.pos.push((*p - built.anchor).as_vec3().to_array());
            batch.nrm.push((w.rot * Vec3::from(*n).as_dvec3()).as_vec3().to_array());
            batch.uv.push(ground_uv(built.anchor, *p));
        }
        batch.idx.extend(piece.indices.iter().map(|i| base + i));
    }
    (!built.is_empty()).then_some((built, stand))
}

//! Lit traffic-signal lamps in an `ots parity` picture (spec `world-content-2.md` section 3).
//!
//! Each light starts red and is advanced once by its `cycle` offset, so it is `offset` seconds past the start
//! of green when it is made; the stills are taken a fixed time after the teleport (`SIGNAL_TIME_S`, spec 3.3:
//! about 18 to 25 s). The lamp state is the one `ots play --traffic` uses (`wts_traffic::signals`); this puts
//! the lit lenses in the renderer's moving set for one picture.
//!
//! A child of `play` for the lens disc and lamp colours of `traffic.rs`; `play.rs` only declares the module.

use std::sync::Arc;

use anyhow::Result;
use glam::{DVec3, Mat3, Vec3};
use wts_cook::blob::path_hash;
use wts_render::gpu_types::MAT_LAMP;
use wts_render::{Renderer, SharedChunk, SharedMaterial, SharedMesh};
use wts_traffic::signals::{Lamp, SignalSet};

use super::traffic::{LENS_COLORS, disc};

/// Seconds between the teleport and the still. Spec 3.3: 4 s settle + 14 s + the sector load, so 18 to 25 s. 25 s is
/// a PLACEHOLDER read off the stock stills: the facing heads are red at every pose that has them (`a05` to `a11`),
/// which holds for the standard cycle only at 24 to 26 s. MEASURE THE LIVE DELAY (teleport to still) AND REPLACE.
pub(crate) const SIGNAL_TIME_S: f64 = 25.0;
/// Lamps are drawn this far from the camera, meters.
const RANGE: f64 = 700.0;

/// Puts the lamps lit at `t` seconds within `RANGE` of `at` into `r`. Returns how many.
pub(crate) fn add(world: &crate::World, r: &mut Renderer, map: &str, at: DVec3, t: f64) -> Result<usize> {
    let set = SignalSet::build(&world.vfs, &world.defs, &world.jobs, map, [at.x, at.z], RANGE)?;
    let lit: Vec<_> = set
        .lenses
        .iter()
        .filter(|l| (DVec3::from_array(l.position) - at).length_squared() <= RANGE * RANGE && set.lamp(l.signal, t).lights(l.lamp))
        .filter(|l| l.lamp != Lamp::RedYellow)
        .collect();
    if lit.is_empty() {
        return Ok(0);
    }
    let meshes = vec![SharedMesh { key: path_hash("/parity/signals/lens disc"), data: Arc::new(disc()) }];
    let materials: Vec<SharedMaterial> = LENS_COLORS
        .iter()
        .enumerate()
        .map(|(k, color)| SharedMaterial { key: path_hash(&format!("/parity/signals/lamp {k}")), flags: MAT_LAMP, tint: *color, texture: None, hidden: false, shading: Default::default() })
        .collect();
    let mut chunk = SharedChunk::new(meshes, materials, lit.len(), lit.len());
    for l in &lit {
        let k = match l.lamp {
            Lamp::Red => 0,
            Lamp::Yellow => 1,
            _ => 2,
        };
        let i = chunk.instance([0.0; 3], Mat3::IDENTITY.to_cols_array_2d());
        chunk.draw(0, 0, i, k);
    }
    r.add_movers(chunk)?;
    r.set_movers_origin(at.to_array());
    for (i, l) in lit.iter().enumerate() {
        let n = Vec3::from_array(l.normal).try_normalize().unwrap_or(Vec3::Z);
        let x = Vec3::Y.cross(n).try_normalize().unwrap_or(Vec3::X);
        let rad = l.radius.clamp(0.04, 0.2);
        // 2 cm in front of the head model's own lens, as `traffic.rs` does.
        r.set_mover(i, (DVec3::from_array(l.position) - at).as_vec3() + n * 0.02, Mat3::from_cols(x * rad, n.cross(x) * rad, n * rad));
    }
    Ok(lit.len())
}

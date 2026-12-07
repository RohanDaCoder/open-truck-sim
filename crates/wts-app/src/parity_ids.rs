//! The ID picture of `ots parity --ids`: what our frame draws at every pixel.
//!
//! `<id>.ids.png` has the size of `<id>.ours.png`. Per pixel: red and green are the material
//! index (red the low byte), blue the effect kind (`FX_*` of `wts-render`), alpha 255. The sky
//! is index 65535, kind 255. `<id>.ids.json` names the indices the picture holds:
//!
//! ```json
//! { "sky": 65535, "unknown_pixels": 0,
//!   "materials": [ { "index": 12, "name": "/material/road/x.mat", "effect": "eut2.dif.spec",
//!                    "kind": 0, "family": "base", "class": "generated", "texture": true, "pixels": 40311 } ] }
//! ```
//!
//! - `family`: the part of the surface shader that draws the material (`fx_*.glsl` of
//!   `wts-render`), or what stands in for it.
//! - `class`: `generated` (roads, terrain and kerbs built from curves), `model` (cooked models) or
//!   `both`.
//! - `texture`: false when the base texture did not load.
//!
//! The picture is a second render of the same frame with the renderer's ID view on
//! (`wts_render::set_id_view`). The nearest surface wins; a blended surface (decal, pane) counts
//! from half alpha up and is skipped below that. One sample per pixel, where the colour picture
//! is the mean of four. `unknown_pixels` counts bytes that name no material (it should be 0).

use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use serde_json::{Value, json};
use wts_formats::material::Material as Mat;
use wts_formats::vfs::Vfs;
use wts_render::gpu_types::{
    FX_AMOD, FX_DIF, FX_GLASS, FX_GRASS, FX_LAMP, FX_LEAVES, FX_MSDF, FX_MULT, FX_MULT_IAMOD, FX_OCLU, FX_OVER_OPAC, FX_PAINT, FX_SIGN, FX_WEIGHT, MAT_GLOW, MAT_LAMP, MAT_LIGHT, MAT_VEG, MAT_WATER, NO_TEXTURE,
};
use wts_render::scene::Flat;
use wts_render::{Camera, Renderer};
use wts_world::Scene;

/// The material index of the sky.
pub const SKY: u32 = 0xFFFF;

/// The shader family that draws a material of this kind and these `MAT_*` flags.
pub fn family(kind: u32, flags: u32, effect: &str) -> &'static str {
    if flags & MAT_WATER != 0 {
        "water"
    } else if flags & MAT_VEG != 0 || kind == FX_LEAVES || kind == FX_GRASS {
        "veg"
    } else if flags & (MAT_LIGHT | MAT_LAMP | MAT_GLOW) != 0 || kind == FX_LAMP {
        "lamps"
    } else {
        match kind {
            FX_GLASS => "glass",
            FX_AMOD | FX_WEIGHT | FX_OVER_OPAC => "layered",
            FX_MULT | FX_MULT_IAMOD | FX_OCLU => "mult",
            FX_SIGN | FX_MSDF => "signs",
            FX_PAINT => "paint",
            // The effect asks for a second layer the shader does not draw (`tg1`), or the
            // layer's texture did not load: the base layer alone stands in.
            FX_DIF if wts_render::scene::effect_kind(effect).0 != FX_DIF || effect.contains(".tg1") => "base (second layer not drawn)",
            _ => "base",
        }
    }
}

/// Renders the ID picture of the frame last drawn and returns it with its table.
pub fn capture(r: &mut Renderer, cam: &Camera, scene: &Scene, flat: &Flat, vfs: &Vfs) -> Result<(Vec<u8>, Value)> {
    ensure!(flat.materials.len() < SKY as usize, "{} materials: the ID picture holds 65535", flat.materials.len());
    wts_render::set_id_view(true);
    // Two frames: the culling of a frame uses the depth of the one before.
    let px = r.render(cam).and_then(|_| r.render(cam)).and_then(|_| r.read_rgba());
    wts_render::set_id_view(false);
    let mut px = px?;

    let mut seen: BTreeMap<u32, u64> = BTreeMap::new();
    let mut unknown = 0u64;
    for p in px.chunks_exact_mut(4) {
        let (mat, kind) = (u32::from(p[0]) | u32::from(p[1]) << 8, u32::from(p[2]));
        let good = if mat == SKY { kind == 255 } else { flat.materials.get(mat as usize).is_some_and(|m| m.k[0] & 255 == kind) };
        p[3] = 255;
        if good {
            *seen.entry(mat).or_default() += 1;
        } else {
            unknown += 1;
        }
    }
    // Which kind of mesh each material is drawn on.
    let mut on = vec![[false; 2]; scene.materials.len()];
    for d in &scene.draws {
        on[d.material as usize][usize::from(d.mesh >= scene.first_generated_mesh)] = true;
    }
    let materials: Vec<Value> = seen
        .iter()
        .filter(|(i, _)| **i != SKY)
        .map(|(&i, &pixels)| {
            let (name, m) = (&scene.materials[i as usize], &flat.materials[i as usize]);
            let file = name.rsplit_once('#').map_or(name.as_str(), |(p, _)| p);
            let effect = Mat::load(vfs, file).map(|m| m.effect).unwrap_or_default();
            let class = match on[i as usize] {
                [true, true] => "both",
                [_, true] => "generated",
                _ => "model",
            };
            json!({ "index": i, "name": name, "effect": effect, "kind": m.k[0], "family": family(m.k[0], m.m[1], &effect), "class": class, "texture": m.m[0] != NO_TEXTURE, "pixels": pixels })
        })
        .collect();
    Ok((px, json!({ "sky": SKY, "sky_pixels": seen.get(&SKY).copied().unwrap_or(0), "unknown_pixels": unknown, "materials": materials })))
}

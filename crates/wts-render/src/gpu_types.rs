//! The Rust side of the structs in `shaders/common.glsl`.

use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub struct DrawItem {
    /// instance, material, vertex base, index base
    pub a: [u32; 4],
    /// meshlet base, meshlet-vertex base, meshlet-triangle base, lod count
    pub b: [u32; 4],
    pub sphere: [f32; 4],
    /// first index, index count, first meshlet, meshlet count
    pub lods: [[u32; 4]; 4],
    pub lod_error: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub struct Instance {
    /// Position (high part, or the sector-local position for a chunk instance); w: largest axis scale.
    pub hi: [f32; 4],
    /// Position, low part; w: chunk slot + 1, or 0 for a whole-scene instance.
    pub lo: [f32; 4],
    pub c0: [f32; 4],
    pub c1: [f32; 4],
    pub c2: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub struct Material {
    /// base texture (`NO_TEXTURE` = none), `MAT_*` flags, second layer, third layer
    pub m: [u32; 4],
    /// diffuse colour; a: `add_ambient`
    pub tint: [f32; 4],
    /// effect kind (`FX_*`), -, -, -
    pub k: [u32; 4],
    /// specular colour; a: shininess
    pub spec: [f32; 4],
}

impl Material {
    /// A plain one-texture material (`FX_DIF`), no specular.
    pub fn plain(texture: u32, flags: u32, tint: [f32; 3]) -> Self {
        Material { m: [texture, flags, NO_TEXTURE, NO_TEXTURE], tint: [tint[0], tint[1], tint[2], 0.0], k: [FX_DIF, 0, 0, 0], spec: [0.0, 0.0, 0.0, 1.0] }
    }
}

/// What the surface shader computes (docs/materials.md section 4). Keep in step with common.glsl.
pub const FX_DIF: u32 = 0;
/// `dif.spec.amod.dif.spec`: over (UV 1) laid on the base through mask (UV 1) and vertex alpha.
pub const FX_AMOD: u32 = 1;
/// `dif.spec.mult.dif.spec`: base times mult (UV 1).
pub const FX_MULT: u32 = 2;
/// `dif.spec.mult.dif.spec.iamod.dif.spec`: base times mult (UV 1) times iamod (UV 2), faded by vertex alpha.
pub const FX_MULT_IAMOD: u32 = 3;
/// `dif.weight.dif`, `dif.spec.weight.weight.dif.spec.weight`: base to over (UV 1) by vertex alpha.
pub const FX_WEIGHT: u32 = 4;
/// `dif.spec.over.dif.opac`: over (UV 1) laid on by its own alpha.
pub const FX_OVER_OPAC: u32 = 5;
/// `dif.spec.oclu`: base times the red of oclu (UV 1).
pub const FX_OCLU: u32 = 6;
/// `leaves`.
pub const FX_LEAVES: u32 = 7;
/// `grass`: lit as the ground under it (normal straight up).
pub const FX_GRASS: u32 = 8;

pub const MAT_CUTOUT: u32 = 1;
pub const MAT_BLEND: u32 = 2;
pub const MAT_WATER: u32 = 4;
/// Trees, bushes and grass: own draw distance, LOD scale and shadow range.
pub const MAT_VEG: u32 = 8;
/// Shines by itself at night where the base alpha says so (`dif.lum`, `building.*`).
pub const MAT_GLOW: u32 = 16;
/// A quad that only adds light, at night (`light.tex`, `lightmap.night`).
pub const MAT_LIGHT: u32 = 32;
/// Chunk slots (matches MAX_CHUNKS in common.glsl).
pub const MAX_CHUNKS: u32 = 1024;
pub const NO_TEXTURE: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub struct Frame {
    pub view_proj: [[f32; 4]; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    pub cam_hi: [f32; 4],
    pub cam_lo: [f32; 4],
    pub planes: [[f32; 4]; 5],
    pub sun: [f32; 4],
    pub fog: [f32; 4],
    pub horizon: [f32; 4],
    pub zenith: [f32; 4],
    pub params: [f32; 4],
    pub flags: [u32; 4],
    pub shadow_vp: [[[f32; 4]; 4]; 4],
    pub shadow_info: [[f32; 4]; 4],
    pub sun_color: [f32; 4],
    pub sky_amb: [f32; 4],
    pub ground_amb: [f32; 4],
    /// object draw distance, vegetation draw distance, smallest radius drawn (px), vegetation LOD scale
    pub view: [f32; 4],
    /// tree shadow distance, small-plant shadow distance, small-plant radius, soft-shadow distance
    pub veg: [f32; 4],
    /// Measuring filter for culling: min distance, max distance (0 = off), class.
    pub band: [f32; 4],
    /// xyz towards the sun itself (the disc), w star brightness
    pub sun_disc: [f32; 4],
    /// rgb sun disc radiance
    pub disc_color: [f32; 4],
    /// rgb specular light colour of the directional light
    pub sun_spec: [f32; 4],
    /// rgb sky colour added towards the zenith
    pub sky_top: [f32; 4],
    /// Spot lights (headlights): xyz position relative to the camera, w range in metres (0 = off)
    pub spot_pos: [[f32; 4]; 2],
    /// xyz forward, w tangent of the half angle across
    pub spot_dir: [[f32; 4]; 2],
    /// xyz right, w tangent of the half angle up and down
    pub spot_right: [[f32; 4]; 2],
    /// rgb diffuse colour, w specular colour over diffuse colour
    pub spot_col: [[f32; 4]; 2],
}

/// A 64-bit coordinate as two floats whose sum is the value to about 1e-7 m.
pub fn split(v: f64) -> (f32, f32) {
    let hi = v as f32;
    (hi, (v - f64::from(hi)) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_match_std430() {
        assert_eq!(size_of::<DrawItem>(), 128);
        assert_eq!(size_of::<Instance>(), 80);
        assert_eq!(size_of::<Material>(), 64);
        assert_eq!(size_of::<Frame>(), 64 * 2 + 16 * 2 + 16 * 5 + 16 * 6 + 64 * 4 + 16 * 4 + 16 * 6);
    }

    #[test]
    fn split_keeps_precision_far_out() {
        let v = -1_234_567.891_234_f64;
        let (hi, lo) = split(v);
        assert!((f64::from(hi) + f64::from(lo) - v).abs() < 1e-6);
    }
}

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
    pub m: [u32; 4],
    pub tint: [f32; 4],
}

pub const MAT_CUTOUT: u32 = 1;
pub const MAT_BLEND: u32 = 2;
pub const MAT_WATER: u32 = 4;
/// Trees, bushes and grass: own draw distance, LOD scale and shadow range.
pub const MAT_VEG: u32 = 8;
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
        assert_eq!(size_of::<Material>(), 32);
        assert_eq!(size_of::<Frame>(), 64 * 2 + 16 * 2 + 16 * 5 + 16 * 6 + 64 * 4 + 16 * 4 + 16 * 6);
    }

    #[test]
    fn split_keeps_precision_far_out() {
        let v = -1_234_567.891_234_f64;
        let (hi, lo) = split(v);
        assert!((f64::from(hi) + f64::from(lo) - v).abs() < 1e-6);
    }
}

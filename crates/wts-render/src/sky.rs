//! Game-driven panoramic skybox, clouds, sun halo, moon, and stars.
//!
//! Reads the textures named by `def/climate/<climate>/nice.sii` (`skybox_texture`,
//! `stars_texture`) using the HDR `DXGI_FORMAT_R9G9B9E5_SHAREDEXP` (67) layout
//! decoded to `vk::Format::E5B9G9R9_UFLOAT_PACK32`, and maps view directions onto
//! the panoramic UVs verified against `asset/skybox/skybox.pmd` (`part=sky` and
//! `part=stars`).
//!
//! Public sources:
//! - SCS Modding Wiki: Climate (`nice.sii`, `sun_profile`) and Configuration variables.
//! - mwl4 ConverterPIX (`pmd` / `pmg` layout).
//! - SCS Blender Tools (`eut2.sky` / `eut2.sky.stars` shader parameters).
//! - Microsoft DirectX Graphics Infrastructure (`DXGI_FORMAT_R9G9B9E5_SHAREDEXP = 67`).

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use glam::Vec3;
use wts_cook::texture::{CookedTexture, as_it_is};
use wts_formats::vfs::Vfs;

use crate::daylight::SkySample;
use crate::gpu_types::NO_TEXTURE;
use crate::Renderer;

/// Resolved GPU state for one sky frame, passed to [`Renderer::set_sky`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyState {
    pub tex_a: u32,
    pub tex_b: u32,
    pub blend: f32,
    pub stars_tex: u32,
    pub sky_color: [f32; 3],
    pub sky_bottom: [f32; 3],
    pub sun_halo: [f32; 3],
    pub sun_opacity: f32,
    pub moon_dir: Vec3,
    pub moon_color: [f32; 3],
    pub moon_halo: [f32; 3],
    pub moon_halo_scale: f32,
    pub starmap_color: [f32; 3],
    pub stars_color: f32,
    pub night_boost: f32,
}

impl Default for SkyState {
    fn default() -> Self {
        Self {
            tex_a: NO_TEXTURE,
            tex_b: NO_TEXTURE,
            blend: 0.0,
            stars_tex: NO_TEXTURE,
            sky_color: [0.0; 3],
            sky_bottom: [0.0; 3],
            sun_halo: [0.0; 3],
            sun_opacity: 1.0,
            moon_dir: Vec3::Y,
            moon_color: [0.0; 3],
            moon_halo: [0.0; 3],
            moon_halo_scale: 0.395,
            starmap_color: [0.0; 3],
            stars_color: 0.0,
            night_boost: 1.0,
        }
    }
}

/// FNV-1a 64-bit key salted away from `flares:` so bindless cache keys never collide.
pub fn texture_key(path: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ 0x534b_5930;
    for b in path.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Caches uploaded skybox and star textures on the renderer so steady frames
/// perform zero VFS reads and zero allocations.
#[derive(Default)]
pub struct SkyCache {
    slots: HashMap<String, u32>,
    max_dim: u32,
}

impl SkyCache {
    pub fn new(max_dim: u32) -> Self {
        Self { slots: HashMap::new(), max_dim: max_dim.max(512) }
    }

    fn slot(&mut self, vfs: &Vfs, r: &mut Renderer, path: Option<&str>) -> u32 {
        let Some(raw) = path.map(|s| s.trim_start_matches('/')).filter(|s| !s.is_empty()) else {
            return NO_TEXTURE;
        };
        if let Some(&id) = self.slots.get(raw) {
            return id;
        }
        let id = match self.upload(vfs, r, raw) {
            Ok(id) => id,
            Err(e) => {
                eprintln!("sky: {raw}: {e:#}");
                NO_TEXTURE
            }
        };
        self.slots.insert(raw.to_string(), id);
        id
    }

    fn upload(&self, vfs: &Vfs, r: &mut Renderer, path: &str) -> Result<u32> {
        let tex = vfs.texture(path, self.max_dim)?;
        let cooked: Arc<CookedTexture> = Arc::new(as_it_is(&tex));
        r.sky_texture(texture_key(path), &cooked)
    }

    /// Resolves a [`SkySample`] into a [`SkyState`] ready for [`Renderer::set_sky`].
    pub fn resolve(&mut self, vfs: &Vfs, r: &mut Renderer, s: &SkySample) -> SkyState {
        let tex_a = self.slot(vfs, r, s.tex_a.as_deref());
        let tex_b = self.slot(vfs, r, s.tex_b.as_deref());
        let stars_tex = self.slot(vfs, r, s.stars_tex.as_deref());
        SkyState {
            tex_a,
            tex_b,
            blend: s.blend,
            stars_tex,
            sky_color: s.sky_color,
            sky_bottom: s.sky_bottom,
            sun_halo: s.sun_halo,
            sun_opacity: s.sun_opacity,
            moon_dir: s.moon_dir,
            moon_color: s.moon_color,
            moon_halo: s.moon_halo,
            moon_halo_scale: s.moon_halo_scale,
            starmap_color: s.starmap_color,
            stars_color: s.stars_color,
            night_boost: s.night_boost,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_state_has_no_textures() {
        let s = SkyState::default();
        assert_eq!(s.tex_a, NO_TEXTURE);
        assert_eq!(s.tex_b, NO_TEXTURE);
        assert_eq!(s.stars_tex, NO_TEXTURE);
        assert_eq!(s.night_boost, 1.0);
    }

    #[test]
    fn texture_keys_are_distinct_and_deterministic() {
        let a = texture_key("asset/skybox/s_nice_05/s_nice05_10_80_g.tobj");
        let b = texture_key("asset/skybox/shared/stars.tobj");
        assert_ne!(a, b);
        assert_eq!(a, texture_key("asset/skybox/s_nice_05/s_nice05_10_80_g.tobj"));
    }
}

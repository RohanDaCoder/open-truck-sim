//! Exposure that follows the picture, as the stock game's does.
//!
//! What the game's files say (`def/climate/<climate>/nice.sii`, every `sun_profile`): the
//! exposure scale stays between `min_scale` and `max_scale`, the scale is multiplied by
//! `target_gray`, and it follows the picture at `bright_adaptation_speed` (0.902) when the
//! picture gets brighter and `dark_adaptation_speed` (0.376) when it gets darker. At 1:00 pm
//! that is an exposure between 0.110 and 0.218; one fixed value in the middle (0.165) left the
//! bright desert and concrete spots of the parity set a third to two thirds of a stop too
//! bright (docs/parity-set.md, "Exposure pass").
//!
//! What the files do not say is how the game measures the picture. Ours: a grid of 64 by 36
//! pixels of the finished frame is copied to the CPU with the frame's own commands (no extra
//! pass, no wait: it is read after the frame's fence), the tone curve is undone on each
//! pixel's luminance, and the level is the mean of the logarithms (a geometric mean, which a
//! few white pixels do not pull up). The exposure aims at `KEY * level^-STRENGTH` inside the
//! file's bounds; both numbers are fitted once, to the ten parity spots whose stock picture is
//! a clear day.
//! The speeds are taken as shares per second.

use ash::vk;

use crate::ctx::Buf;

/// Sample grid.
pub const GRID: (u32, u32) = (64, 36);
/// The exposure at a scene level of 1 and how strongly it follows the level (1 would hold
/// the shown level still, 0 is a fixed exposure): exposure = KEY * level^-STRENGTH. Both are
/// a least-squares fit in log space to the ten clear-day parity spots: the exposure each spot
/// needed to measure as bright as its stock picture, against the level the meter read there
/// (docs/parity-set.md, "Exposure pass"). A full-strength meter (0.60 / level, the first try)
/// ran into the upper bound at ten spots and scored worse than the fixed 0.165.
pub const KEY: f32 = 0.175;
pub const STRENGTH: f32 = 0.46;
/// Samples nearer than this are not metered, metres: the cab around the driver's eye (dash,
/// pillars, roof, mirrors). The stock picture from the cab is darker outside than the one from
/// behind the truck (Barstow: road sRGB 81 against 127), so its meter cannot be counting the
/// dark cab, which would raise the exposure (docs/parity-set.md, "Cab view").
pub const NEAR_SKIP: f32 = 4.0;

pub struct Meter {
    pub buf: Buf,
    pub regions: Vec<vk::BufferImageCopy>,
    /// The same grid of the depth image, stored after the colours in `buf`.
    pub depth_regions: Vec<vk::BufferImageCopy>,
    to_lin: [f32; 256],
    /// Natural logarithm of the level the exposure follows (adapted), and of the last frame's.
    ln_level: Option<f32>,
    ln_seen: f32,
    last: std::time::Instant,
    /// Jump to each frame's level (stills).
    pub snap: bool,
}

impl Meter {
    /// `w`, `h`: size of the color image the grid is taken from.
    pub fn new(buf: Buf, w: u32, h: u32) -> Meter {
        let regions: Vec<vk::BufferImageCopy> = (0..GRID.0 * GRID.1)
            .map(|i| {
                let (gx, gy) = (i % GRID.0, i / GRID.0);
                let (x, y) = (((gx * 2 + 1) * w / (GRID.0 * 2)).min(w - 1), ((gy * 2 + 1) * h / (GRID.1 * 2)).min(h - 1));
                vk::BufferImageCopy::default()
                    .buffer_offset(u64::from(i) * 4)
                    .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1))
                    .image_offset(vk::Offset3D { x: x as i32, y: y as i32, z: 0 })
                    .image_extent(vk::Extent3D { width: 1, height: 1, depth: 1 })
            })
            .collect();
        let depth_regions = regions.iter().map(|r: &vk::BufferImageCopy| {
            let mut d = *r;
            d.buffer_offset += u64::from(GRID.0 * GRID.1) * 4;
            d.image_subresource.aspect_mask = vk::ImageAspectFlags::DEPTH;
            d
        }).collect();
        let to_lin = std::array::from_fn(|i| crate::srgb_to_linear(i as f32 / 255.0));
        Meter { buf, regions, depth_regions, to_lin, ln_level: None, ln_seen: 0.0, last: std::time::Instant::now(), snap: false }
    }

    /// Reads the grid of the frame that was drawn with `exposure` and moves the adapted level.
    /// `speeds`: shares per second when the picture gets brighter and darker.
    /// `near`: the camera's near plane (reverse-Z depth with an infinite far plane: distance = near / depth).
    pub fn read(&mut self, exposure: f32, speeds: [f32; 2], near: f32) {
        let n = (GRID.0 * GRID.1) as usize;
        let m: &[u8] = self.buf.mapped();
        let depth = |i: usize| f32::from_le_bytes([m[n * 4 + i * 4], m[n * 4 + i * 4 + 1], m[n * 4 + i * 4 + 2], m[n * 4 + i * 4 + 3]]);
        // Too little left (a wall in front of the camera): meter everything.
        let far = (0..n).filter(|i| depth(*i) * NEAR_SKIP <= near).count();
        let all = far < n / 8;
        let (mut sum, mut count) = (0.0f32, 0usize);
        for i in 0..n {
            if !all && depth(i) * NEAR_SKIP > near {
                continue;
            }
            count += 1;
            let px = &m[i * 4..i * 4 + 3];
            let (r, g, b) = (px[0] as usize, px[1] as usize, px[2] as usize);
            let shown = 0.2126 * self.to_lin[r] + 0.7152 * self.to_lin[g] + 0.0722 * self.to_lin[b];
            sum += (untone(shown) / exposure.max(1e-6)).max(1e-5).ln();
        }
        let seen = sum / count.max(1) as f32;
        self.ln_seen = seen;
        let dt = self.last.elapsed().as_secs_f32().min(0.25);
        self.last = std::time::Instant::now();
        self.ln_level = Some(match self.ln_level {
            Some(l) if !self.snap => {
                let speed = if seen > l { speeds[0] } else { speeds[1] };
                l + (seen - l) * (1.0 - (-speed.max(0.0) * dt).exp())
            }
            _ => seen,
        });
    }

    /// The scene-linear level of the last frame (geometric mean of the grid's luminance).
    pub fn seen(&self) -> f32 {
        self.ln_seen.exp()
    }

    /// The exposure for the next frame inside `lo`..`hi`; `None` before the first reading.
    pub fn exposure(&self, lo: f32, hi: f32) -> Option<f32> {
        self.ln_level.map(|l| (KEY * (-STRENGTH * l).exp()).clamp(lo, hi))
    }
}

/// The tone curve of `common.glsl` (`tonemap`) undone: shown luminance (display-linear) to
/// exposed scene luminance. White comes back as the curve's white point.
pub fn untone(shown: f32) -> f32 {
    if shown <= 1e-7 {
        return 0.0;
    }
    let y = shown.min(1.0).log2();
    let x = if y < -12.288 {
        ((y + 17.288).max(0.0) / (-2.420f32).exp2()).powf(1.0 / 1.704) - 17.288
    } else if y <= -1.2835 {
        (y + 12.288) / 1.2376 - 10.404
    } else {
        3.526 - (-y * 10.973f32.exp2()).max(0.0).powf(1.0 / 4.858)
    };
    x.exp2()
}

#[cfg(test)]
mod tests {
    use super::untone;

    /// `tonemap` of common.glsl on a luminance.
    fn tone(lum: f32) -> f32 {
        let x = lum.log2();
        let y = if x < -10.404 {
            (x + 17.288).max(0.0).powf(1.704) * (-2.420f32).exp2() - 17.288
        } else if x <= -1.512 {
            1.2376 * (x + 10.404) - 12.288
        } else {
            -(3.526 - x).max(0.0).powf(4.858) * (-10.973f32).exp2()
        };
        y.exp2().min(1.0)
    }

    #[test]
    fn untone_undoes_the_tone_curve() {
        for lum in [0.0005f32, 0.004, 0.03, 0.18, 0.35, 0.8, 2.0, 6.0] {
            let back = untone(tone(lum));
            assert!((back / lum - 1.0).abs() < 0.02, "{lum} came back as {back}");
        }
    }
}

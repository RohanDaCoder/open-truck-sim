//! `ots logo`: the project's mark, icon and wordmark, drawn by code.
//!
//! ```text
//! ots logo --out DIR
//! ```
//!
//! The mark is a map pin with a road running to the horizon inside its head.
//! The shapes are defined once, in a unit square, and written two ways: as an
//! SVG file and as PNGs sampled 4 x 4 per pixel. Nothing here comes from the
//! games.
//!
//! The typeface is Barlow and Barlow Condensed (The Barlow Project Authors,
//! SIL Open Font License 1.1, `assets/fonts/OFL.txt`), a family drawn after
//! California's road signs and plates. It is rasterized with `fontdue`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

pub const AMBER: [u8; 3] = [255, 184, 28];
pub const NIGHT: [u8; 3] = [14, 19, 26];
pub const CHALK: [u8; 3] = [240, 238, 230];

const BOLD: &[u8] = include_bytes!("../assets/fonts/BarlowCondensed-Bold.ttf");
const SEMI: &[u8] = include_bytes!("../assets/fonts/BarlowCondensed-SemiBold.ttf");
const TEXT: &[u8] = include_bytes!("../assets/fonts/Barlow-Medium.ttf");

// ---- the mark, in a unit square, y down ------------------------------------------

const HEAD: [f32; 2] = [0.5, 0.40];
const HEAD_R: f32 = 0.275;
const TIP: [f32; 2] = [0.5, 0.915];
const HOLE_R: f32 = 0.205;
/// The road inside the head: from the bottom of the hole to the horizon.
const ROAD_Y: [f32; 2] = [HEAD[1] + HOLE_R, HEAD[1] - 0.035];
const ROAD_HALF: [f32; 2] = [0.155, 0.018];
/// Dashes of the center line, as fractions of the way to the horizon.
const DASHES: [[f32; 2]; 3] = [[0.04, 0.24], [0.40, 0.56], [0.70, 0.80]];
const TILE_R: f32 = 0.22;

/// Where the pin's straight sides leave the head.
fn tangents() -> [[f32; 2]; 2] {
    let d = TIP[1] - HEAD[1];
    let (c, s) = (HEAD_R / d, (1.0 - (HEAD_R / d).powi(2)).sqrt());
    [[HEAD[0] - HEAD_R * s, HEAD[1] + HEAD_R * c], [HEAD[0] + HEAD_R * s, HEAD[1] + HEAD_R * c]]
}

fn road_half(y: f32) -> f32 {
    let t = (ROAD_Y[0] - y) / (ROAD_Y[0] - ROAD_Y[1]);
    ROAD_HALF[0] + (ROAD_HALF[1] - ROAD_HALF[0]) * t
}

/// The color of the mark at a point of the unit square, if any. `tile` puts
/// the pin on a rounded dark square (the icon).
fn at(x: f32, y: f32, tile: bool) -> Option<[u8; 3]> {
    let (dx, dy) = (x - HEAD[0], y - HEAD[1]);
    let r = dx.hypot(dy);
    let [left, right] = tangents();
    let in_cone = y >= left[1] && y <= TIP[1] && (x - TIP[0]).abs() <= (right[0] - TIP[0]) * (TIP[1] - y) / (TIP[1] - left[1]);
    if r <= HOLE_R {
        if y <= ROAD_Y[0] && y >= ROAD_Y[1] && dx.abs() <= road_half(y) {
            let t = (ROAD_Y[0] - y) / (ROAD_Y[0] - ROAD_Y[1]);
            let dash = DASHES.iter().any(|d| t >= d[0] && t <= d[1]) && dx.abs() <= road_half(y) * 0.15;
            return Some(if dash { NIGHT } else { CHALK });
        }
        return Some(NIGHT);
    }
    if r <= HEAD_R || in_cone {
        return Some(AMBER);
    }
    if tile {
        // Rounded square over the whole unit.
        let (qx, qy) = ((x - 0.5).abs() - (0.5 - TILE_R), (y - 0.5).abs() - (0.5 - TILE_R));
        let outside = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - TILE_R;
        if outside <= 0.0 {
            return Some(NIGHT);
        }
    }
    None
}

/// The mark as straight-alpha RGBA, `size` pixels square.
pub fn mark(size: usize, tile: bool) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    const N: usize = 4;
    for py in 0..size {
        for px in 0..size {
            let (mut sum, mut hits) = ([0u32; 3], 0u32);
            for sy in 0..N {
                for sx in 0..N {
                    let x = (px as f32 + (sx as f32 + 0.5) / N as f32) / size as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / N as f32) / size as f32;
                    if let Some(c) = at(x, y, tile) {
                        for k in 0..3 {
                            sum[k] += u32::from(c[k]);
                        }
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                let i = (py * size + px) * 4;
                for k in 0..3 {
                    out[i + k] = (sum[k] / hits) as u8;
                }
                out[i + 3] = (hits * 255 / (N * N) as u32) as u8;
            }
        }
    }
    out
}

/// Draws the mark into an RGB picture with its top left corner at (x0, y0).
pub fn draw_mark(rgb: &mut [u8], w: usize, h: usize, x0: f32, y0: f32, size: usize, tile: bool) {
    let m = mark(size, tile);
    for py in 0..size {
        for px in 0..size {
            let (x, y) = (x0 as i64 + px as i64, y0 as i64 + py as i64);
            let a = u32::from(m[(py * size + px) * 4 + 3]);
            if a == 0 || x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                continue;
            }
            let i = (y as usize * w + x as usize) * 3;
            for k in 0..3 {
                let (old, new) = (u32::from(rgb[i + k]), u32::from(m[(py * size + px) * 4 + k]));
                rgb[i + k] = ((old * (255 - a) + new * a + 127) / 255) as u8;
            }
        }
    }
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// The same shapes as an SVG document, 1000 units square.
pub fn svg(tile: bool) -> String {
    let u = |v: f32| v * 1000.0;
    let [left, right] = tangents();
    let mut s = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1000 1000\">\n");
    if tile {
        s.push_str(&format!("  <rect width=\"1000\" height=\"1000\" rx=\"{}\" fill=\"{}\"/>\n", u(TILE_R), hex(NIGHT)));
    }
    s.push_str(&format!(
        "  <path d=\"M{:.1} {:.1} L{:.1} {:.1} A{r:.1} {r:.1} 0 1 0 {:.1} {:.1} Z\" fill=\"{}\"/>\n",
        u(TIP[0]),
        u(TIP[1]),
        u(right[0]),
        u(right[1]),
        u(left[0]),
        u(left[1]),
        hex(AMBER),
        r = u(HEAD_R)
    ));
    s.push_str(&format!("  <clipPath id=\"hole\"><circle cx=\"{}\" cy=\"{}\" r=\"{}\"/></clipPath>\n", u(HEAD[0]), u(HEAD[1]), u(HOLE_R)));
    s.push_str(&format!("  <circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\"/>\n", u(HEAD[0]), u(HEAD[1]), u(HOLE_R), hex(NIGHT)));
    let quad = |y0: f32, y1: f32, k: f32| {
        format!(
            "{:.1},{:.1} {:.1},{:.1} {:.1},{:.1} {:.1},{:.1}",
            u(HEAD[0] - road_half(y0) * k),
            u(y0),
            u(HEAD[0] + road_half(y0) * k),
            u(y0),
            u(HEAD[0] + road_half(y1) * k),
            u(y1),
            u(HEAD[0] - road_half(y1) * k),
            u(y1)
        )
    };
    s.push_str(&format!("  <g clip-path=\"url(#hole)\">\n    <polygon points=\"{}\" fill=\"{}\"/>\n", quad(ROAD_Y[0], ROAD_Y[1], 1.0), hex(CHALK)));
    for d in DASHES {
        let y = |t: f32| ROAD_Y[0] - t * (ROAD_Y[0] - ROAD_Y[1]);
        s.push_str(&format!("    <polygon points=\"{}\" fill=\"{}\"/>\n", quad(y(d[0]), y(d[1]), 0.15), hex(NIGHT)));
    }
    s.push_str("  </g>\n</svg>\n");
    s
}

// ---- type ------------------------------------------------------------------------

/// One face of the typeface, drawn onto RGB pictures.
pub struct Face(fontdue::Font);

impl Face {
    pub fn bold() -> Face {
        Face::new(BOLD)
    }
    pub fn semi() -> Face {
        Face::new(SEMI)
    }
    pub fn text() -> Face {
        Face::new(TEXT)
    }
    fn new(bytes: &'static [u8]) -> Face {
        Face(fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).expect("the built-in font parses"))
    }
    /// Whether every letter of `s` is in this face.
    pub fn has(&self, s: &str) -> bool {
        s.chars().all(|c| self.0.lookup_glyph_index(c) != 0)
    }
    /// Width of a line at `px` to the em with `track` extra pixels between letters.
    pub fn width(&self, px: f32, track: f32, s: &str) -> f32 {
        let mut x = 0.0;
        let mut prev = None;
        for c in s.chars() {
            if let Some(p) = prev {
                x += self.0.horizontal_kern(p, c, px).unwrap_or(0.0) + track;
            }
            x += self.0.metrics(c, px).advance_width;
            prev = Some(c);
        }
        x
    }
    /// Draws a line with its left end at `x` and its baseline at `y`.
    pub fn draw(&self, rgb: &mut [u8], w: usize, h: usize, x: f32, y: f32, px: f32, track: f32, color: [u8; 3], alpha: f32, s: &str) {
        let mut pen = x;
        let mut prev = None;
        for c in s.chars() {
            if let Some(p) = prev {
                pen += self.0.horizontal_kern(p, c, px).unwrap_or(0.0) + track;
            }
            let (m, cov) = self.0.rasterize(c, px);
            let (gx, gy) = (pen.round() as i64 + i64::from(m.xmin), y.round() as i64 - i64::from(m.ymin) - m.height as i64);
            for row in 0..m.height {
                for col in 0..m.width {
                    let (qx, qy) = (gx + col as i64, gy + row as i64);
                    let v = cov[row * m.width + col];
                    if v == 0 || qx < 0 || qy < 0 || qx >= w as i64 || qy >= h as i64 {
                        continue;
                    }
                    let a = f32::from(v) / 255.0 * alpha;
                    let i = (qy as usize * w + qx as usize) * 3;
                    for k in 0..3 {
                        let old = f32::from(rgb[i + k]);
                        rgb[i + k] = (old + (f32::from(color[k]) - old) * a + 0.5) as u8;
                    }
                }
            }
            pen += m.advance_width;
            prev = Some(c);
        }
    }
    /// A line with a rim of another color around the letters, so it reads over a busy map.
    pub fn label(&self, rgb: &mut [u8], w: usize, h: usize, x: f32, y: f32, px: f32, track: f32, color: [u8; 3], rim: [u8; 3], s: &str) {
        let r = (px * 0.07).max(1.5);
        for k in 0..16 {
            let a = k as f32 / 16.0 * std::f32::consts::TAU;
            self.draw(rgb, w, h, x + r * a.cos(), y + r * a.sin(), px, track, rim, 0.55, s);
        }
        self.draw(rgb, w, h, x, y, px, track, color, 1.0, s);
    }
}

/// A filled box with round corners.
pub fn round_box(rgb: &mut [u8], w: usize, h: usize, b: [f32; 4], r: f32, color: [u8; 3], alpha: f32) {
    let (cx, cy, hx, hy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0, (b[2] - b[0]) / 2.0, (b[3] - b[1]) / 2.0);
    for y in (b[1].floor().max(0.0) as usize)..(b[3].ceil().max(0.0) as usize).min(h) {
        for x in (b[0].floor().max(0.0) as usize)..(b[2].ceil().max(0.0) as usize).min(w) {
            let (qx, qy) = ((x as f32 + 0.5 - cx).abs() - (hx - r), (y as f32 + 0.5 - cy).abs() - (hy - r));
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            let a = (0.5 - d).clamp(0.0, 1.0) * alpha;
            if a > 0.0 {
                let i = (y * w + x) * 3;
                for k in 0..3 {
                    let old = f32::from(rgb[i + k]);
                    rgb[i + k] = (old + (f32::from(color[k]) - old) * a + 0.5) as u8;
                }
            }
        }
    }
}

// ---- the files -------------------------------------------------------------------

fn write_png(path: &Path, w: usize, h: usize, color: png::ColorType, data: &[u8]) -> Result<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path).with_context(|| path.display().to_string())?);
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(color);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(data)?;
    Ok(())
}

/// The mark and the name side by side on one color.
fn lockup(path: &Path, back: [u8; 3], ink: [u8; 3]) -> Result<()> {
    let bold = Face::bold();
    let (px, track) = (330.0, 10.0);
    let (w, h) = (640 + bold.width(px, track, "OPEN TRUCK SIM") as usize + 90, 640usize);
    let mut rgb: Vec<u8> = std::iter::repeat_n(back, w * h).flatten().collect();
    draw_mark(&mut rgb, w, h, 60.0, 40.0, 560, false);
    bold.draw(&mut rgb, w, h, 640.0, 440.0, 330.0, 10.0, ink, 1.0, "OPEN TRUCK SIM");
    write_png(path, w, h, png::ColorType::Rgb, &rgb)
}

pub fn logo(mut args: Vec<String>) -> Result<()> {
    let i = args.iter().position(|a| a == "--out").context("logo --out DIR")?;
    args.remove(i);
    ensure!(i < args.len(), "logo --out DIR");
    let dir = PathBuf::from(args.remove(i));
    ensure!(args.is_empty(), "logo: unknown arguments {args:?}");
    std::fs::create_dir_all(&dir)?;
    for size in [1024usize, 256, 64, 32] {
        write_png(&dir.join(format!("ots_icon_{size}.png")), size, size, png::ColorType::Rgba, &mark(size, true))?;
    }
    write_png(&dir.join("ots_mark_1024.png"), 1024, 1024, png::ColorType::Rgba, &mark(1024, false))?;
    std::fs::write(dir.join("ots_icon.svg"), svg(true))?;
    std::fs::write(dir.join("ots_mark.svg"), svg(false))?;
    lockup(&dir.join("ots_logo_dark.png"), NIGHT, CHALK)?;
    lockup(&dir.join("ots_logo_light.png"), CHALK, NIGHT)?;
    println!("logo: icon 1024/256/64/32, mark, two SVGs and two lockups in {}", dir.display());
    Ok(())
}

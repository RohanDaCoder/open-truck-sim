//! `wts compare GAME.png OURS.png OUT.png`: the two pictures side by side
//! (game left, ours right), both scaled to the same height.

use std::path::Path;

use anyhow::{Context, Result, bail};

struct Rgba {
    w: u32,
    h: u32,
    px: Vec<u8>,
}

fn read(path: &Path) -> Result<Rgba> {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).with_context(|| path.display().to_string())?));
    let mut r = dec.read_info()?;
    let mut buf = vec![0; r.output_buffer_size().context("png size")?];
    let info = r.next_frame(&mut buf)?;
    let (w, h) = (info.width, info.height);
    let px = match (info.color_type, info.bit_depth) {
        (png::ColorType::Rgba, png::BitDepth::Eight) => buf[..(w * h * 4) as usize].to_vec(),
        (png::ColorType::Rgb, png::BitDepth::Eight) => buf[..(w * h * 3) as usize].chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        other => bail!("{}: unsupported png {other:?}", path.display()),
    };
    Ok(Rgba { w, h, px })
}

/// Bilinear resize to height `h`.
fn scale(img: &Rgba, h: u32) -> Rgba {
    let w = ((img.w as f64) * h as f64 / img.h as f64).round().max(1.0) as u32;
    let mut px = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let sy = ((y as f32 + 0.5) * img.h as f32 / h as f32 - 0.5).clamp(0.0, (img.h - 1) as f32);
        let (y0, fy) = (sy.floor() as u32, sy.fract());
        let y1 = (y0 + 1).min(img.h - 1);
        for x in 0..w {
            let sx = ((x as f32 + 0.5) * img.w as f32 / w as f32 - 0.5).clamp(0.0, (img.w - 1) as f32);
            let (x0, fx) = (sx.floor() as u32, sx.fract());
            let x1 = (x0 + 1).min(img.w - 1);
            for c in 0..4 {
                let p = |xx: u32, yy: u32| f32::from(img.px[((yy * img.w + xx) * 4 + c) as usize]);
                let v = (p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx) * (1.0 - fy) + (p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx) * fy;
                px[((y * w + x) * 4 + c) as usize] = v.round() as u8;
            }
        }
    }
    Rgba { w, h, px }
}

pub fn compare(args: &[String]) -> Result<()> {
    let [a, b, out] = args else { bail!("compare GAME.png OURS.png OUT.png") };
    let (a, b) = (read(Path::new(a))?, read(Path::new(b))?);
    let h = a.h.min(b.h).min(1080);
    let (a, b) = (scale(&a, h), scale(&b, h));
    let gap = 8;
    let w = a.w + gap + b.w;
    let mut px = vec![255u8; (w * h * 4) as usize];
    for (img, x0) in [(&a, 0), (&b, a.w + gap)] {
        for y in 0..h {
            let src = &img.px[(y * img.w * 4) as usize..((y + 1) * img.w * 4) as usize];
            let at = ((y * w + x0) * 4) as usize;
            px[at..at + src.len()].copy_from_slice(src);
        }
    }
    crate::shot::write_png(Path::new(out), w, h, &px)?;
    println!("wrote {out} ({w}x{h})");
    Ok(())
}

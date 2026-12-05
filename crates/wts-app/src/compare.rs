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

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// `wts px IMAGE x0,y0,x1,y1 ...`: mean colour of each box, as sRGB bytes and
/// as linear light, to compare a surface between the game and our render.
pub fn px(args: &[String]) -> Result<()> {
    let img = read(Path::new(args.first().context("px IMAGE x0,y0,x1,y1 ...")?))?;
    for b in &args[1..] {
        let v: Vec<u32> = b.split(',').map(str::parse).collect::<Result<_, _>>().with_context(|| format!("box {b}"))?;
        if v.len() != 4 || v[2] > img.w || v[3] > img.h || v[0] >= v[2] || v[1] >= v[3] {
            bail!("box {b}: want x0,y0,x1,y1 inside {}x{}", img.w, img.h);
        }
        let (mut s, mut lin) = ([0.0f64; 3], [0.0f64; 3]);
        for y in v[1]..v[3] {
            for x in v[0]..v[2] {
                let i = ((y * img.w + x) * 4) as usize;
                for c in 0..3 {
                    s[c] += f64::from(img.px[i + c]);
                    lin[c] += srgb_to_linear(f64::from(img.px[i + c]) / 255.0);
                }
            }
        }
        let n = f64::from((v[2] - v[0]) * (v[3] - v[1]));
        let luma = (0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]) / n;
        println!("{b}: srgb {:.0} {:.0} {:.0}  linear {:.3} {:.3} {:.3}  luma {luma:.3}", s[0] / n, s[1] / n, s[2] / n, lin[0] / n, lin[1] / n, lin[2] / n);
    }
    Ok(())
}

/// `wts diff A.png B.png [OUT.png]`: how two same-sized pictures differ, pixel
/// by pixel (largest channel difference of each pixel, 0..255). OUT shows the
/// differing pixels: grey up to 2, yellow up to 8, red above.
pub fn diff(args: &[String]) -> Result<()> {
    let [a, b, rest @ ..] = args else { bail!("diff A.png B.png [OUT.png [x,y,w,h]]") };
    let (ia, ib) = (read(Path::new(a))?, read(Path::new(b))?);
    if (ia.w, ia.h) != (ib.w, ib.h) {
        bail!("sizes differ: {}x{} and {}x{}", ia.w, ia.h, ib.w, ib.h);
    }
    let n = (ia.w * ia.h) as usize;
    let mut out = vec![0u8; n * 4];
    let (mut any, mut over2, mut over8, mut over32, mut worst, mut sum) = (0u64, 0u64, 0u64, 0u64, 0u8, 0u64);
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
    for i in 0..n {
        let d = (0..3).map(|c| ia.px[i * 4 + c].abs_diff(ib.px[i * 4 + c])).max().unwrap_or(0);
        sum += u64::from(d);
        worst = worst.max(d);
        any += u64::from(d > 0);
        over2 += u64::from(d > 2);
        over8 += u64::from(d > 8);
        over32 += u64::from(d > 32);
        if d > 2 {
            let (x, y) = (i as u32 % ia.w, i as u32 / ia.w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        let colour = match d {
            0 => [0, 0, 0],
            1..=2 => [96, 96, 96],
            3..=8 => [255, 220, 0],
            _ => [255, 0, 0],
        };
        out[i * 4..i * 4 + 3].copy_from_slice(&colour);
        out[i * 4 + 3] = 255;
    }
    let pct = |v: u64| 100.0 * v as f64 / n as f64;
    println!(
        "{a} vs {b}: {}x{}; pixels that differ {any} ({:.4}%), by more than 2: {over2} ({:.4}%), more than 8: {over8} ({:.4}%), more than 32: {over32} ({:.4}%); largest difference {worst}; mean {:.5}; box of differences over 2: {}",
        ia.w,
        ia.h,
        pct(any),
        pct(over2),
        pct(over8),
        pct(over32),
        sum as f64 / n as f64,
        if over2 > 0 { format!("{x0},{y0}..{x1},{y1}") } else { "none".into() }
    );
    if let Some(path) = rest.first() {
        crate::shot::write_png(Path::new(path), ia.w, ia.h, &out)?;
        println!("wrote {path}");
    }
    // OUT.png x,y,w,h: that part of A and of B side by side, four times as large.
    if let (Some(path), Some(crop)) = (rest.first(), rest.get(1)) {
        let c: Vec<u32> = crop.split(',').filter_map(|v| v.parse().ok()).collect();
        let [x, y, w, h] = c[..] else { bail!("crop is x,y,w,h") };
        if x + w > ia.w || y + h > ia.h {
            bail!("crop outside the picture");
        }
        const Z: u32 = 4;
        let (ow, oh) = ((2 * w + 1) * Z, h * Z);
        let mut side = vec![255u8; (ow * oh * 4) as usize];
        for (n, img) in [&ia, &ib].into_iter().enumerate() {
            for oy in 0..oh {
                for ox in 0..w * Z {
                    let src = (((y + oy / Z) * ia.w + x + ox / Z) * 4) as usize;
                    let dst = ((oy * ow + n as u32 * (w + 1) * Z + ox) * 4) as usize;
                    side[dst..dst + 4].copy_from_slice(&img.px[src..src + 4]);
                }
            }
        }
        let path = path.replace(".png", "-crop.png");
        crate::shot::write_png(Path::new(&path), ow, oh, &side)?;
        println!("wrote {path}");
    }
    Ok(())
}

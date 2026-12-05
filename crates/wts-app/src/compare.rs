//! `ots compare GAME.png OURS.png OUT.png`: the two pictures side by side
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

/// `wts compare GAME.png OURS.png [MORE.png ...] OUT.png`: the pictures side by side at one height.
pub fn compare(args: &[String]) -> Result<()> {
    let [inputs @ .., out] = args else { bail!("compare GAME.png OURS.png [MORE.png ...] OUT.png") };
    if inputs.len() < 2 {
        bail!("compare GAME.png OURS.png [MORE.png ...] OUT.png");
    }
    let imgs = inputs.iter().map(|p| read(Path::new(p))).collect::<Result<Vec<_>>>()?;
    let h = imgs.iter().map(|i| i.h).min().unwrap_or(0).min(1080);
    let imgs: Vec<Rgba> = imgs.iter().map(|i| scale(i, h)).collect();
    let gap = 8;
    let w = imgs.iter().map(|i| i.w).sum::<u32>() + gap * (imgs.len() as u32 - 1);
    let mut px = vec![255u8; (w * h * 4) as usize];
    let mut x0 = 0;
    for img in &imgs {
        for y in 0..h {
            let src = &img.px[(y * img.w * 4) as usize..((y + 1) * img.w * 4) as usize];
            let at = ((y * w + x0) * 4) as usize;
            px[at..at + src.len()].copy_from_slice(src);
        }
        x0 += img.w + gap;
    }
    crate::shot::write_png(Path::new(out), w, h, &px)?;
    println!("wrote {out} ({w}x{h})");
    Ok(())
}

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// `ots px IMAGE x0,y0,x1,y1 ...`: mean colour of each box, as sRGB bytes and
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

/// Mean colour of a box in linear light.
fn box_mean(img: &Rgba, b: [u32; 4]) -> Result<[f64; 3]> {
    if b[2] > img.w || b[3] > img.h || b[0] >= b[2] || b[1] >= b[3] {
        bail!("box {b:?} is not inside {}x{}", img.w, img.h);
    }
    let mut lin = [0.0f64; 3];
    for y in b[1]..b[3] {
        for x in b[0]..b[2] {
            let i = ((y * img.w + x) * 4) as usize;
            for c in 0..3 {
                lin[c] += srgb_to_linear(f64::from(img.px[i + c]) / 255.0);
            }
        }
    }
    let n = f64::from((b[2] - b[0]) * (b[3] - b[1]));
    Ok(lin.map(|v| v / n))
}

/// Linear sRGB to CIE L*a*b* (D65).
fn lab(c: [f64; 3]) -> [f64; 3] {
    let x = (0.4124 * c[0] + 0.3576 * c[1] + 0.1805 * c[2]) / 0.95047;
    let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let z = (0.0193 * c[0] + 0.1192 * c[1] + 0.9505 * c[2]) / 1.08883;
    let f = |t: f64| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
    [116.0 * f(y) - 16.0, 500.0 * (f(x) - f(y)), 200.0 * (f(y) - f(z))]
}

fn linear_to_srgb(c: f64) -> f64 {
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// `wts regions GAME.png OURS.png name=x0,y0,x1,y1[/x0,y0,x1,y1] ...`: per named
/// region, the mean colour of the box in each picture and the colour error
/// between the two means (CIE76 delta E in L*a*b*; 2.3 is about one just
/// noticeable step). A second box after `/` is the same surface in OURS when
/// the two cameras do not line up. Regions that share a name before `.` are
/// also averaged into one line (`road.1`, `road.2` -> `road`).
pub fn regions(args: &[String]) -> Result<()> {
    let (game, ours) = (read(Path::new(args.first().context("regions GAME.png OURS.png name=box ...")?))?, read(Path::new(args.get(1).context("OURS.png")?))?);
    let mut groups: Vec<(String, f64, u32)> = Vec::new();
    println!("{:<14} {:>15} {:>15} {:>7}  {:>6} {:>6} {:>6}", "region", "game sRGB", "ours sRGB", "dE", "dL", "da", "db");
    for spec in &args[2..] {
        let (name, boxes) = spec.split_once('=').with_context(|| format!("region {spec}: want name=box"))?;
        let parse = |t: &str| -> Result<[u32; 4]> {
            let v: Vec<u32> = t.split(',').map(str::parse).collect::<Result<_, _>>().with_context(|| format!("box {t}"))?;
            <[u32; 4]>::try_from(v).map_err(|_| anyhow::anyhow!("box {t}: want x0,y0,x1,y1"))
        };
        let (a, b) = boxes.split_once('/').unwrap_or((boxes, boxes));
        let (ga, oa) = (box_mean(&game, parse(a)?)?, box_mean(&ours, parse(b)?)?);
        let (gl, ol) = (lab(ga), lab(oa));
        let d = [ol[0] - gl[0], ol[1] - gl[1], ol[2] - gl[2]];
        let de = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let s = |c: [f64; 3]| format!("{:>3.0} {:>3.0} {:>3.0}", linear_to_srgb(c[0]) * 255.0, linear_to_srgb(c[1]) * 255.0, linear_to_srgb(c[2]) * 255.0);
        println!("{name:<14} {:>15} {:>15} {de:>7.1}  {:>+6.1} {:>+6.1} {:>+6.1}", s(ga), s(oa), d[0], d[1], d[2]);
        let group = name.split('.').next().unwrap_or(name).to_string();
        match groups.iter_mut().find(|g| g.0 == group) {
            Some(g) => {
                g.1 += de;
                g.2 += 1;
            }
            None => groups.push((group, de, 1)),
        }
    }
    println!("--");
    let mut total = 0.0;
    for (name, sum, n) in &groups {
        println!("{name:<14} mean dE {:>6.1}  ({n} boxes)", sum / f64::from(*n));
        total += sum / f64::from(*n);
    }
    println!("{:<14} mean dE {:>6.1}", "all", total / groups.len().max(1) as f64);
    Ok(())
}

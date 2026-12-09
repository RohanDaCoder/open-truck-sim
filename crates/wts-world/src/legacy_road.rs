//! Road surface of the old road looks: looks with no template model.
//!
//! The first road looks of ETS2 (`def/world/road_look.sii`, 32 of them; Britain
//! is built from them) carry no `template_right` model. They describe the
//! road in numbers instead, per side:
//!
//! - `road_offset`: half the gap between the two carriageways;
//! - `road_size_*`: width of the carriageway;
//! - `shoulder_size_*`: width of the shoulder beyond it;
//! - `tex0_*`/`tex1_*`, `shoulder_tex0_*`/`shoulder_tex1_*`: the u coordinates
//!   of the two edges of that strip in the road texture.
//!
//! The texture is the road item's `road_material` token, a `road_material_def`
//! in `def/world/road_material.sii` (`path`). Source: the game's own text
//! definitions, read at run time; the field meanings are the names' and the
//! wiki's "Map format" road item page.
//!
//! Built here: the surface from the center line out to the shoulder's edge
//! on each side, following the road's curve. Not built yet: the painted
//! lines (`center_line_*`, `inner_line_style`, `outer_line_style`), which the
//! game draws on top, and the kerb (`kerb` material). The texture's repeat
//! along the road is not measured: one repeat per [`V_METRES`].

use glam::DVec3;
use wts_formats::map::Node;
use wts_formats::sii::Unit;

use crate::build::{Built, Side, frame};

/// Metres of road one repeat of the texture covers (not measured).
const V_METRES: f64 = 10.0;
/// Metres between cross-sections along the road.
const STEP: f64 = 4.0;

fn num(look: &Unit, key: &str) -> Option<f64> {
    look.get(key).and_then(|v| v.trim().parse::<f64>().ok())
}

/// Whether `look` is an old look: no template model on either side and a carriageway width.
pub(crate) fn is_legacy(look: &Unit) -> bool {
    look.get("template_right").is_none()
        && look.get("template_left").is_none()
        && (num(look, "road_size_right").is_some() || num(look, "road_size_left").is_some())
}

/// Lays the surface of an old-look road between nodes `a` and `b` into `out`
/// with material `mat`. Returns the half width built on the right and left.
pub(crate) fn surface(
    a: &Node,
    b: &Node,
    length: f64,
    look: &Unit,
    mat: &str,
    out: &mut Built,
) -> [f32; 2] {
    let offset = num(look, "road_offset").unwrap_or(0.0).max(0.0);
    let rows = ((length / STEP).ceil() as usize).max(1);
    let mut half = [0.0f32; 2];
    for (k, (side, name)) in [(Side::Right, "right"), (Side::Left, "left")]
        .into_iter()
        .enumerate()
    {
        let size = num(look, &format!("road_size_{name}")).unwrap_or(0.0);
        if size <= 0.0 {
            continue;
        }
        let shoulder = num(look, &format!("shoulder_size_{name}"))
            .unwrap_or(0.0)
            .max(0.0);
        let (u0, u1) = (
            num(look, &format!("tex0_{name}")).unwrap_or(0.0),
            num(look, &format!("tex1_{name}")).unwrap_or(1.0),
        );
        let (s0, s1) = (
            num(look, &format!("shoulder_tex0_{name}")).unwrap_or(u1),
            num(look, &format!("shoulder_tex1_{name}")).unwrap_or(u1),
        );
        // (distance from the center line, u) across this side.
        let mut across = vec![(0.0, u0), (offset, u0), (offset + size, u1)];
        if shoulder > 0.0 {
            across.push((offset + size, s0));
            across.push((offset + size + shoulder, s1));
        }
        half[k] = (offset + size + shoulder) as f32;
        let sign = if side == Side::Right { 1.0 } else { -1.0 };
        let batch = out.batches.entry(mat.to_string()).or_default();
        let base = batch.pos.len() as u32;
        let cols = across.len() as u32;
        for r in 0..=rows {
            let t = r as f64 / rows as f64;
            let (p, right, up, _) = frame(a, b, t);
            for &(x, u) in &across {
                let w: DVec3 = p + right * (sign * x);
                batch.pos.push((w - out.anchor).as_vec3().to_array());
                batch.nrm.push(up.as_vec3().to_array());
                batch.uv.push([u as f32, (t * length / V_METRES) as f32]);
            }
        }
        for r in 0..rows as u32 {
            for c in 0..cols - 1 {
                let (i0, i1, i2, i3) = (
                    base + r * cols + c,
                    base + r * cols + c + 1,
                    base + (r + 1) * cols + c,
                    base + (r + 1) * cols + c + 1,
                );
                // Up-facing on both sides of the road.
                if side == Side::Right {
                    batch.idx.extend_from_slice(&[i0, i1, i2, i2, i1, i3]);
                } else {
                    batch.idx.extend_from_slice(&[i0, i2, i1, i1, i2, i3]);
                }
            }
        }
    }
    half
}

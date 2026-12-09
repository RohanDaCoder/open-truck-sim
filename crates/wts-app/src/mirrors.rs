//! The truck's mirrors in `ots play` (docs/mirrors.md).
//!
//! The game marks mirror glass by its texture: a material whose base texture is
//! `/material/environment/close_mirror_reflection.tobj` (the mirror on the driver's
//! side) or `far_mirror_reflection.tobj` (the other side) is glass the engine paints
//! a view behind the truck on. That is read from the truck's own material files at
//! load; the SCS modding wiki has no page on mirrors. Each glass face covers the
//! texture once. On the Kenworth W900 only the seat model's mirror has such glass;
//! the outside model's glass is a plain grey material.
//!
//! One view per glass face. Its camera is the mirror model's locator `cam_d`
//! (driver's side) or `cam_p`: it sits at the glass and looks behind the truck,
//! turned outward. The picture's angle is not in the files; [`FOV`] is set by eye
//! against one stock picture. A truck without those locators gets a view fitted
//! from the driver's eye instead ([`fit`]): every glass vertex reflects the eye's
//! sight line about its normal and the view covers those reflected lines.
//!
//! The renderer draws the views into one sheet (`wts_render::mirrors`) and the
//! glass shows its part of the sheet through its own texture coordinates, left and
//! right swapped as a mirror does. The seat model's glass is kept drawn in the
//! outside views too, so the chase camera sees working mirrors.
//!
//! Switches, all for checks: `OTS_MIRRORS=0` turns the feature off, `OTS_MIRROR_M`
//! sets how far the mirrors draw in metres (80, the stock `r_mirror_view_distance`
//! default), `OTS_MIRROR_FOV=H,V` the picture's angles in degrees,
//! `OTS_MIRROR_CAMS=fit` uses the fitted views, `OTS_MIRROR_LOOK=DEG` turns the
//! seat camera for pictures of the mirrors.

use std::collections::HashMap;
use std::sync::OnceLock;

use glam::{DMat3, DVec3, Mat3, Quat, Vec3};
use wts_cook::CookedMesh;
use wts_render::gpu_types::MAT_MIRROR;
use wts_render::{GpuTimes, MAX_MIRRORS, MirrorView, Renderer, SharedChunk, SharedMaterial};

/// Which mirror a base texture stands for: 0 the main mirror, 1 the driver_side-angle one.
pub(super) fn kind_of(texture: Option<&str>) -> Option<u32> {
    let t = texture?;
    if t.ends_with("/environment/far_mirror_reflection.tobj") {
        Some(0)
    } else if t.ends_with("/environment/close_mirror_reflection.tobj") {
        Some(1)
    // The round lower glasses (specs/mirror-cameras.md 1 and 3, slots 1 and 3) have no view of their own yet: bit 2 marks them,
    // they show their side's main view through their own texture coordinates and do not take part in fitting it.
    } else if t.ends_with("/environment/far_s_mirror_reflection.tobj") {
        Some(2)
    } else if t.ends_with("/environment/close_s_mirror_reflection.tobj") {
        Some(3)
    } else {
        None
    }
}

pub(super) fn enabled() -> bool {
    std::env::var("OTS_MIRRORS").map_or(true, |v| v.trim() != "0")
}

/// One glass face in the chassis frame (+X right, +Y up, -Z forward).
#[derive(Clone, Debug)]
pub(super) struct Glass {
    driver_side: bool,
    /// The round lower glass (slots 1 and 3 of specs/mirror-cameras.md), not the main one.
    small: bool,
    /// From a model drawn only from the driver's seat.
    inside: bool,
    /// Position, unit normal, texture coordinate.
    points: Vec<(Vec3, Vec3, [f32; 2])>,
}

fn oct_decode(packed: u32) -> Vec3 {
    let f = |v: u32| f32::from(v as u16 as i16) / 32767.0;
    let (mut x, mut y) = (f(packed & 0xffff), f(packed >> 16));
    let z = 1.0 - x.abs() - y.abs();
    if z < 0.0 {
        let (ox, oy) = (x, y);
        x = (1.0 - oy.abs()) * ox.signum();
        y = (1.0 - ox.abs()) * oy.signum();
    }
    Vec3::new(x, y, z).normalize_or_zero()
}

/// What a truck's models hold for its mirrors.
#[derive(Clone, Debug, Default)]
pub(super) struct Found {
    glass: Vec<Glass>,
    /// The mirror model's camera locators in the chassis frame: `cam_d` (driver's side), `cam_p`, `cam_ds` and `cam_ps` (the lower round glasses).
    cams: [Option<(Vec3, Quat)>; 4],
    /// Per material: its mirror kind.
    kinds: Vec<Option<bool>>,
    /// The seat model's glass, each kind on an instance of its own so it can stay drawn in the
    /// outside views: instance, the part's instance, place, basis, kind.
    own: Vec<(usize, u32, Vec3, Mat3, bool)>,
}

impl Found {
    /// The instance a draw goes on: the part's own, or for the seat model's glass one made for it.
    pub(super) fn instance(
        &mut self,
        chunk: &mut SharedChunk,
        part: u32,
        material: u32,
        inside: bool,
        pos: Vec3,
        basis: Mat3,
    ) -> u32 {
        let Some(&Some(kind)) = self.kinds.get(material as usize).filter(|_| inside) else {
            return part;
        };
        if let Some(o) = self.own.iter().find(|o| o.1 == part && o.4 == kind) {
            return o.0 as u32;
        }
        let i = chunk.instance(pos.to_array(), basis.to_cols_array_2d());
        self.own.push((i as usize, part, pos, basis, kind));
        i
    }
}

/// The mirror glass and camera locators of the placed parts: `parts` gives each part's mesh number,
/// place, whether it is drawn only from the seat, and its draws (submesh, material).
pub(super) fn find<'a>(
    meshes: &[&CookedMesh],
    materials: &[SharedMaterial],
    locators: &HashMap<String, (Vec3, Quat)>,
    parts: impl Iterator<Item = (u32, Vec3, Quat, bool, &'a [(u32, u32)])>,
) -> Found {
    let mut out: Vec<Glass> = Vec::new();
    for (mesh, pos, rot, inside, draws) in parts {
        for &(submesh, material) in draws {
            let (Some(m), Some(data)) =
                (materials.get(material as usize), meshes.get(mesh as usize))
            else {
                continue;
            };
            if m.flags & MAT_MIRROR == 0 {
                continue;
            }
            let Some(s) = data.submeshes.get(submesh as usize) else {
                continue;
            };
            let driver_side = m.shading.k[0] & 1 != 0;
            let small = m.shading.k[0] & 2 != 0;
            for v in data
                .vertices
                .iter()
                .skip(s.vertex_base as usize)
                .take(s.vertex_count as usize)
            {
                let p = pos + rot * Vec3::from_array(v.pos);
                let n = rot * oct_decode(v.normal);
                // One face per kind and side of the truck.
                let at = match out.iter().position(|g| {
                    g.driver_side == driver_side
                        && g.small == small
                        && g.inside == inside
                        && g.points[0].0.x.signum() == p.x.signum()
                }) {
                    Some(i) => i,
                    None => {
                        out.push(Glass {
                            driver_side,
                            small,
                            inside,
                            points: Vec::new(),
                        });
                        out.len() - 1
                    }
                };
                out[at].points.push((p, n, v.uv));
            }
        }
    }
    let kinds = materials
        .iter()
        .map(|m| (m.flags & MAT_MIRROR != 0).then_some(m.shading.k[0] & 1 != 0))
        .collect();
    Found {
        glass: out,
        cams: ["cam_d", "cam_p", "cam_ds", "cam_ps"].map(|n| locators.get(n).copied()),
        kinds,
        own: Vec::new(),
    }
}

/// A view in the chassis frame.
#[derive(Clone, Copy, Debug)]
struct Fit {
    eye: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
    tan: [f32; 4],
    near: f32,
    face: Vec3,
    radius: f32,
    driver_side: bool,
    uv: [f32; 4],
    rect: [f32; 4],
}

/// Height of the main glass's part of the sheet, 0..1: 512 of 896 pixels (wts-render `SHEET`).
const MAIN_H: f32 = 512.0 / 896.0;

/// The picture of a mirror camera: degrees across and up (docs/mirrors.md says where they come from).
const FOV: (f32, f32) = (30.0, 56.37);
/// The lower (round) mirror's picture, degrees across and up (specs/hud-mirrors.md 4: 256 x 256 target at 90 x 90).
const FOV_LOWER: (f32, f32) = (90.0, 90.0);

/// `OTS_MIRROR_LOOK=DEG` turns the seat camera (positive to the right), for pictures of the mirrors.
pub(super) fn look() -> f64 {
    static LOOK: OnceLock<f64> = OnceLock::new();
    *LOOK.get_or_init(|| {
        std::env::var("OTS_MIRROR_LOOK")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0.0)
    })
}

/// The view of a camera locator on the mirror model: it looks along the locator's Z axis,
/// whichever way points behind the truck, and the glass shows the picture left to right swapped.
fn from_locator(
    g: &Glass,
    (at, rot): (Vec3, Quat),
    fov: (f32, f32),
    rect: [f32; 4],
) -> Option<Fit> {
    let n = g.points.len();
    if n < 3 {
        return None;
    }
    let z = rot * Vec3::Z;
    let forward = if z.z >= 0.0 { z } else { -z };
    let y = rot * Vec3::Y;
    let right = forward
        .cross(if y.y >= 0.0 { y } else { -y })
        .normalize_or_zero();
    if right == Vec3::ZERO {
        return None;
    }
    let up = right.cross(forward);
    let face = g.points.iter().map(|p| p.0).sum::<Vec3>() / n as f32;
    let radius = g
        .points
        .iter()
        .map(|p| (p.0 - face).length())
        .fold(0.0f32, f32::max);
    // Which way the texture runs over the glass: across against the camera's right (a mirror swaps sides), and up.
    let (au, _) = line(
        g.points
            .iter()
            .map(|p| (f64::from((p.0 - face).dot(right)), f64::from(p.2[0]))),
    );
    let (av, _) = line(
        g.points
            .iter()
            .map(|p| (f64::from((p.0 - face).dot(up)), f64::from(p.2[1]))),
    );
    let (u0, u1) = g.points.iter().fold((f32::MAX, f32::MIN), |a, p| {
        (a.0.min(p.2[0]), a.1.max(p.2[0]))
    });
    let (v0, v1) = g.points.iter().fold((f32::MAX, f32::MIN), |a, p| {
        (a.0.min(p.2[1]), a.1.max(p.2[1]))
    });
    if u1 - u0 < 1e-4 || v1 - v0 < 1e-4 {
        return None;
    }
    // Picture x runs with the camera's right, picture y down.
    let (sx, ox) = if au >= 0.0 {
        (1.0 / (u1 - u0), -u0 / (u1 - u0))
    } else {
        (-1.0 / (u1 - u0), u1 / (u1 - u0))
    };
    let (sy, oy) = if av >= 0.0 {
        (-1.0 / (v1 - v0), v1 / (v1 - v0))
    } else {
        (1.0 / (v1 - v0), -v0 / (v1 - v0))
    };
    let (th, tv) = (
        (fov.0.to_radians() * 0.5).tan(),
        (fov.1.to_radians() * 0.5).tan(),
    );
    println!(
        "mirrors: {} glass ({}), {n} vertices at {:.2} {:.2} {:.2}, texture {u0:.2}..{u1:.2} x {v0:.2}..{v1:.2}: camera locator at {:.2} {:.2} {:.2}, {:.1} degrees out, {:.1} up, {:.0} x {:.0} degrees",
        if g.driver_side { "driver's" } else { "far" },
        if g.inside {
            "seat model"
        } else {
            "outside model"
        },
        face.x,
        face.y,
        face.z,
        at.x,
        at.y,
        at.z,
        (forward.x * face.x.signum()).atan2(forward.z).to_degrees(),
        forward.y.asin().to_degrees(),
        fov.0,
        fov.1,
    );
    Some(Fit {
        eye: at,
        forward,
        right,
        up,
        tan: [-th, th, -tv, tv],
        near: 0.1,
        face,
        radius,
        driver_side: g.driver_side,
        uv: [sx, sy, ox, oy],
        rect,
    })
}

/// Least squares `t = a * x + b`.
fn line(points: impl Iterator<Item = (f64, f64)> + Clone) -> (f64, f64) {
    let n = points.clone().count() as f64;
    let (sx, st) = points
        .clone()
        .fold((0.0, 0.0), |a, (x, t)| (a.0 + x, a.1 + t));
    let (mx, mt) = (sx / n, st / n);
    let (sxx, sxt) = points.fold((0.0, 0.0), |a, (x, t)| {
        (a.0 + (x - mx) * (x - mx), a.1 + (x - mx) * (t - mt))
    });
    if sxx < 1e-12 {
        return (0.0, mt);
    }
    let a = sxt / sxx;
    (a, mt - a * mx)
}

fn fit(g: &Glass, eye: Vec3, rect: [f32; 4]) -> Option<Fit> {
    let n = g.points.len();
    if n < 3 {
        return None;
    }
    let face = g.points.iter().map(|p| p.0).sum::<Vec3>() / n as f32;
    let forward = g
        .points
        .iter()
        .map(|p| p.1)
        .sum::<Vec3>()
        .normalize_or_zero();
    // The glass must face the driver.
    if forward == Vec3::ZERO || forward.dot(eye - face) <= 0.0 {
        return None;
    }
    let right = forward.cross(Vec3::Y).normalize_or_zero();
    if right == Vec3::ZERO {
        return None;
    }
    let up = right.cross(forward);
    // The reflected sight line at each vertex, and the point nearest all of them.
    let rays: Vec<(DVec3, DVec3)> = g
        .points
        .iter()
        .map(|&(p, nrm, _)| {
            let d = (p - eye).normalize();
            (
                p.as_dvec3(),
                (d - 2.0 * d.dot(nrm) * nrm).normalize().as_dvec3(),
            )
        })
        .collect();
    let (mut m, mut b) = (DMat3::ZERO, DVec3::ZERO);
    for &(p, r) in &rays {
        let k = DMat3::IDENTITY - DMat3::from_cols(r * r.x, r * r.y, r * r.z);
        m += k;
        b += k * p;
    }
    if m.determinant().abs() < 1e-9 {
        return None;
    }
    let v = (m.inverse() * b).as_vec3();
    // Where each reflected line lands in the view, against the texture coordinate.
    let mut tans = Vec::with_capacity(n);
    for (&(_, r), &(_, _, uv)) in rays.iter().zip(&g.points) {
        let r = r.as_vec3();
        let along = r.dot(forward);
        if along < 0.05 {
            return None;
        }
        tans.push((r.dot(right) / along, r.dot(up) / along, uv));
    }
    let (l, r) = tans
        .iter()
        .fold((f32::MAX, f32::MIN), |a, t| (a.0.min(t.0), a.1.max(t.0)));
    let (bt, tp) = tans
        .iter()
        .fold((f32::MAX, f32::MIN), |a, t| (a.0.min(t.1), a.1.max(t.1)));
    if r - l < 1e-4 || tp - bt < 1e-4 {
        return None;
    }
    let (ax, bx) = line(tans.iter().map(|t| (f64::from(t.2[0]), f64::from(t.0))));
    let (ay, by) = line(tans.iter().map(|t| (f64::from(t.2[1]), f64::from(t.1))));
    let (ax, bx, ay, by) = (ax as f32, bx as f32, ay as f32, by as f32);
    let worst = tans
        .iter()
        .map(|t| {
            (ax * t.2[0] + bx - t.0)
                .abs()
                .max((ay * t.2[1] + by - t.1).abs())
        })
        .fold(0.0f32, f32::max);
    // The near plane sits on the glass, so the mirror's own housing is not in the picture.
    let near = g
        .points
        .iter()
        .map(|p| (p.0 - v).dot(forward))
        .fold(f32::MIN, f32::max)
        .max(0.02)
        + 0.02;
    let radius = g
        .points
        .iter()
        .map(|p| (p.0 - face).length())
        .fold(0.0f32, f32::max);
    println!(
        "mirrors: {} {} glass ({}), {n} vertices at {:.2} {:.2} {:.2}: view {:.1} x {:.1} degrees, turned {:.1} degrees out, eye {:.2} m behind the glass, fit error {:.3}",
        if face.x < 0.0 { "left" } else { "right" },
        if g.driver_side { "driver's" } else { "far" },
        if g.inside {
            "seat model"
        } else {
            "outside model"
        },
        face.x,
        face.y,
        face.z,
        (r.atan() - l.atan()).to_degrees(),
        (tp.atan() - bt.atan()).to_degrees(),
        (forward.x * face.x.signum()).atan2(forward.z).to_degrees(),
        (face - v).dot(forward),
        worst,
    );
    Some(Fit {
        eye: v,
        forward,
        right,
        up,
        tan: [l, r, bt, tp],
        near,
        face,
        radius,
        driver_side: g.driver_side,
        uv: [
            ax / (r - l),
            -ay / (tp - bt),
            (bx - l) / (r - l),
            (tp - by) / (tp - bt),
        ],
        rect,
    })
}

/// The mirror views of one truck: a set for the driver's seat and one for the outside views.
pub(super) struct Mirrors {
    /// `[seat, outside]`.
    sets: [Vec<Fit>; 2],
    /// The seat model's glass instances: instance, place, basis, and the way the glass faces.
    glass: Vec<(usize, Vec3, Mat3, Vec3)>,
    range_m: f32,
    /// Sums over the frames: cull, sun shadows, mirrors, opaque, blended, all.
    gpu_ms: [f64; 6],
    /// `OTS_MIRROR_VIEWS=0`: the glass stays but no view is drawn (for timing the rest).
    blind: bool,
    frames: u64,
    /// Where the vehicle reflection cube is drawn from, chassis frame: (0, 3.5, 4.19) m, centre line, 3.5 m up,
    /// 4.19 m behind the model origin (behaviour spec of the stock game, measured on the Peterbilt 389).
    cube_at: Vec3,
}

impl Mirrors {
    /// `eye` is the driver's eye in the chassis frame.
    pub(super) fn new(found: &Found, eye: Vec3) -> Option<Mirrors> {
        let glass = &found.glass;
        if !enabled() || glass.is_empty() {
            return None;
        }
        let fitted = std::env::var("OTS_MIRROR_CAMS").is_ok_and(|v| v.trim() == "fit");
        let fov = std::env::var("OTS_MIRROR_FOV")
            .ok()
            .and_then(|v| {
                v.split_once(',')
                    .and_then(|(h, v)| Some((h.trim().parse().ok()?, v.trim().parse().ok()?)))
            })
            .unwrap_or(FOV);
        let set = |inside: bool| -> Vec<Fit> {
            let mut out: Vec<Fit> = Vec::new();
            for g in glass.iter().filter(|g| g.inside == inside) {
                // The sheet: the driver's mirrors on the left half, the others on the right; the main glass (256 x 512 in
                // stock) above the round lower one (256 x 256), as wts-render's SHEET is laid out.
                let x = if g.driver_side { 0.0 } else { 0.5 };
                let rect = if g.small {
                    [x, MAIN_H, 0.5, 1.0 - MAIN_H]
                } else {
                    [x, 0.0, 0.5, MAIN_H]
                };
                if out.len() < MAX_MIRRORS && !out.iter().any(|f| f.rect == rect) {
                    let cam = found.cams[usize::from(!g.driver_side) + 2 * usize::from(g.small)]
                        .filter(|_| !fitted);
                    // Measured on the stock game: main glass 30 x 56.37 degrees (2 atan(2 tan 15)), lower glass 90 x 90.
                    let fov = if g.small { FOV_LOWER } else { fov };
                    out.extend(
                        cam.and_then(|c| from_locator(g, c, fov, rect))
                            .or_else(|| fit(g, eye, rect)),
                    );
                }
            }
            out
        };
        let (seat, outside) = (set(true), set(false));
        // A truck with one mirror model for both views.
        let sets = match (seat.is_empty(), outside.is_empty()) {
            (true, true) => return None,
            (true, false) => [outside.clone(), outside],
            (false, true) => [seat.clone(), seat],
            (false, false) => [seat, outside],
        };
        let range_m = std::env::var("OTS_MIRROR_M")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(80.0);
        let facing = |kind: bool| {
            glass
                .iter()
                .filter(|g| g.inside && g.driver_side == kind)
                .flat_map(|g| g.points.iter().map(|p| p.1))
                .sum::<Vec3>()
                .normalize_or_zero()
        };
        let own = found
            .own
            .iter()
            .map(|&(i, _, pos, basis, kind)| (i, pos, basis, facing(kind)))
            .collect();
        Some(Mirrors {
            sets,
            glass: own,
            range_m,
            gpu_ms: [0.0; 6],
            blind: std::env::var("OTS_MIRROR_VIEWS").is_ok_and(|v| v.trim() == "0"),
            frames: 0,
            cube_at: Vec3::new(0.0, 3.5, 4.19),
        })
    }

    /// Before each frame: the views at the truck's pose, and which truck parts each view draws.
    /// From the seat the cab's outside is drawn in the mirrors alone and its inside not in them.
    pub(super) fn frame(
        &self,
        renderer: &mut Renderer,
        pos: DVec3,
        rot: Quat,
        seated: bool,
        outside: &[(usize, Vec3, Mat3)],
        inside: &[(usize, Vec3, Mat3)],
    ) {
        wts_trace::span!("mirrors");
        let _part = crate::spikes::Part::new("mirrors");
        let fits = &self.sets[usize::from(!seated)];
        let blank = MirrorView {
            position: [0.0; 3],
            forward: Vec3::NEG_Z,
            right: Vec3::X,
            up: Vec3::Y,
            tan: [-1.0, 1.0, -1.0, 1.0],
            near: 0.1,
            face: [0.0; 3],
            face_radius: 0.0,
            driver_side: false,
            uv: [1.0, 1.0, 0.0, 0.0],
            rect: [0.0, 0.0, 1.0, 1.0],
        };
        let mut views = [blank; MAX_MIRRORS];
        for (v, f) in views.iter_mut().zip(fits) {
            *v = MirrorView {
                position: (pos + (rot * f.eye).as_dvec3()).to_array(),
                forward: rot * f.forward,
                right: rot * f.right,
                up: rot * f.up,
                tan: f.tan,
                near: f.near,
                face: (pos + (rot * f.face).as_dvec3()).to_array(),
                face_radius: f.radius,
                driver_side: f.driver_side,
                uv: f.uv,
                rect: f.rect,
            };
        }
        if let Err(e) = renderer.set_mirrors(
            &views[..if self.blind {
                0
            } else {
                fits.len().min(MAX_MIRRORS)
            }],
            self.range_m,
        ) {
            eprintln!("mirrors: {e:#}");
        }
        // The HUD mirror (hud_mirror.rs) shows the main glass of slot 0 (left) and slot 2 (right) from the sheet:
        // those views stay drawn while its window is up, whether or not the glass is on screen.
        let main = |x: f32| {
            fits.iter()
                .take(MAX_MIRRORS)
                .position(|f| f.rect == [x, 0.0, 0.5, MAIN_H])
        };
        let (left, right) = (main(0.0), main(0.5));
        let up = crate::hud_mirror::publish(
            seated,
            [left.map(|v| fits[v].rect), right.map(|v| fits[v].rect)],
        );
        let mask = left.filter(|_| up[0]).map_or(0, |v| 1u32 << v)
            | right.filter(|_| up[1]).map_or(0, |v| 1u32 << v);
        renderer.force_mirror_views(if self.blind { 0 } else { mask });
        if let Err(e) =
            renderer.set_vehicle_cube(Some((pos + (rot * self.cube_at).as_dvec3()).to_array()))
        {
            eprintln!("vehicle cube: {e:#}");
        }
        // Seen 3: the camera and the mirrors, not the vehicle cube (wts-render cull.comp).
        for (i, center, basis) in outside {
            if seated {
                renderer.set_dynamic_instance(*i, center.to_array(), basis.to_cols_array_2d());
            }
            renderer.set_dynamic_seen(*i, if seated { 2 } else { 3 });
        }
        for (i, ..) in inside {
            renderer.set_dynamic_seen(*i, 1);
        }
        // The glass is the seat model's in every view; outside it sits a hair proud of the outside model's blank glass.
        for (i, pos, basis, facing) in &self.glass {
            renderer.set_dynamic_instance(
                *i,
                (*pos + if seated { Vec3::ZERO } else { *facing * 0.004 }).to_array(),
                basis.to_cols_array_2d(),
            );
            renderer.set_dynamic_seen(*i, 1);
        }
    }

    pub(super) fn tally(&mut self, t: &GpuTimes) {
        for (sum, ms) in self.gpu_ms.iter_mut().zip([
            t.cull_ms,
            t.shadow_ms,
            t.mirror_ms,
            t.opaque_ms,
            t.blend_ms,
            t.total_ms,
        ]) {
            *sum += ms;
        }
        self.frames += 1;
    }

    /// The line at the end of a run.
    pub(super) fn report(&self, renderer: &Renderer) {
        let s = renderer.mirror_stats();
        let per = |v: u64| v as f64 / s.frames.max(1) as f64;
        println!(
            "mirrors: {:.1} views a frame on a {} x {} sheet, {:.0} draws and {:.0} triangles a frame, to {:.0} m; GPU {:.3} ms a frame; busiest bucket {} of {} commands",
            per(s.views),
            s.sheet.0,
            s.sheet.1,
            per(s.draws),
            per(s.triangles),
            self.range_m,
            self.gpu_ms[2] / self.frames.max(1) as f64,
            s.worst_bucket,
            s.capacity,
        );
        let g = self.gpu_ms.map(|v| v / self.frames.max(1) as f64);
        println!(
            "mirrors: GPU parts a frame: cull {:.3} ms, sun shadows {:.3}, mirrors {:.3}, opaque and sky {:.3}, blended {:.3}, all {:.3}",
            g[0], g[1], g[2], g[3], g[4], g[5]
        );
    }
}

/// Scripted check: a mirror command bucket that filled up left draws out of a mirror picture.
pub(super) fn check_buckets(renderer: &Renderer, failures: &mut Vec<String>) {
    let s = renderer.mirror_stats();
    if s.worst_bucket >= s.capacity {
        failures.push(format!(
            "a mirror command bucket was full: {} draws wanted, room for {}",
            s.worst_bucket, s.capacity
        ));
    }
}

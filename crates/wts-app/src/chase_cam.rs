//! The chase camera (key 2): where it sits behind the truck, and the pull-in when something stands
//! between it and the truck.
//!
//! Field of view: 48.517 degrees vertical, read from the projection matrix of the running stock game
//! at 1280x720 (wts-re `specs/runtime-measured.md` section 1). It is the unit's `camera_fov: 62` taken
//! as the horizontal angle of a 4:3 picture ([`crate::cameras::vertical_fov`]), the same rule every
//! measured camera follows.
//!
//! Place, truck alone: fitted against the 68 stock pictures of camera 2 at the slice's spots
//! (coordinator, 2026-12-06) as 9.0 m behind the truck's origin and 5.03 m up at a 55 degree field of
//! view, yawed 2.0 degrees to the right of the truck's heading, 21.0 degrees down. That fit's field of
//! view was 13 % too wide against the measured one, so the place is moved back along the line of sight,
//! about the point it looks at over the origin (1.58 m up), by tan(27.5) / tan(24.26) = 1.155: the
//! truck keeps the size it had in the fitted pictures. 10.40 m behind, 5.57 m up. The chase distance
//! the stock game showed with a trailer (12.3 m in a yard, 21.2 m after a drive, measured from the
//! SDK truck placement) is not explained yet and is not used here. No dependence on the grade or the
//! truck's pitch was found.
//!
//! The game's own unit (`/def/camera/units/behind_rotation_basic.sui`, read at start by nobody here;
//! the numbers below are copied as data): distance 9.0 m alone and 10.5 m with a trailer, elevation
//! 18 and 12.5 degrees, pivot offset (0, 1.5, -1.5), `validation_radius` 0.3 (the game keeps the
//! camera that far from what is in the way).
//!
//! With a trailer the file's distance only grows by 1.5 m, which is not the length of a trailer, so
//! the distance cannot be measured from the cab. It is taken from the rear of the combination (the
//! trailer's end): the camera sits behind the rear end by the same gap the truck-alone camera has
//! behind the truck's own rear end, plus the file's extra 1.5 m, and lower by the file's lower
//! elevation (12.5 against 18 degrees). No stock picture with a trailer exists to check this: it is
//! a model, not a measurement.
//!
//! The pull-in is a segment from the truck's pivot to the wanted place against the obstacle
//! triangles (`collide_view`), stopped `RADIUS` short of the first one; it moves in at once and
//! out smoothly, so the picture does not jump when the wall goes by.

use glam::{DVec3, Vec3};

/// Metres the camera keeps from what is in the way (the unit's `validation_radius`).
const RADIUS: f64 = 0.3;
/// Truck alone: behind the origin, up, yaw to the right and pitch down in degrees, vertical field of view.
const BACK: f64 = 10.40;
const UP: f64 = 5.57;
const YAW_RIGHT: f64 = 2.0;
const PITCH: f64 = 21.0;
/// The unit's `camera_fov`, horizontal degrees of a 4:3 picture; 48.517 degrees vertical.
const FILE_FOV: f32 = 62.0;
/// The unit's pivot offset height, and the extra distance and lower elevation with a trailer.
const PIVOT_UP: f64 = 1.5;
const TRAILER_EXTRA_M: f64 = 1.5;
const ELEVATION: (f64, f64) = (18.0, 12.5);
/// The nearest the camera may come to its pivot, metres.
const LEAST: f64 = 1.2;

/// Where the camera is now, as how much of the way to its wanted place it has been let go.
pub struct Chase {
    fraction: f64,
}

impl Default for Chase {
    fn default() -> Self {
        Chase { fraction: 1.0 }
    }
}

/// A camera place: position, heading in degrees (0 north, clockwise), degrees down, vertical field of view.
pub type Place = ([f64; 3], f64, f64, f32);

impl Chase {
    /// The camera for this frame. `pos` and `heading_deg` are the truck's origin and the chase heading (smoothed by the
    /// caller), `rear` is how far behind the origin the truck ends (m, the rear axle plus its overhang) and `trailer_rear`
    /// how far behind the origin the trailer ends while one is coupled or right behind (else 0), `dt` the frame time.
    pub fn place(&mut self, pos: DVec3, heading_deg: f64, rear: f64, trailer_rear: f64, dt: f64) -> Place {
        let a = heading_deg.to_radians();
        let back = DVec3::new(-a.sin(), 0.0, a.cos());
        // How far the trailer counts: the caller eases `trailer_rear` in and out, so this blend is smooth too.
        let t = (trailer_rear / rear.max(1.0)).clamp(0.0, 1.0);
        // The gap behind the combination's rear end stays what the truck alone has, plus the file's extra metre and a half.
        let back_m = BACK + t * ((trailer_rear - rear).max(0.0) + TRAILER_EXTRA_M);
        // Lower elevation with a trailer: the height over the pivot follows the tangent of the elevation at the horizontal run
        // from the pivot (1.5 m ahead of the origin), scaled so the truck alone gives the fitted height.
        let up_alone = UP - PIVOT_UP;
        let scale = up_alone / ((BACK + 1.5) * ELEVATION.0.to_radians().tan());
        let up_trailer = (back_m + 1.5) * ELEVATION.1.to_radians().tan() * scale;
        let up = PIVOT_UP + up_alone + (up_trailer - up_alone) * t;
        let pitch = PITCH + (ELEVATION.1 - ELEVATION.0) * t;
        let pivot = pos + DVec3::Y * PIVOT_UP;
        let want = pos + back * back_m + DVec3::Y * up;
        // Pull in on what is in the way.
        let to = want - pivot;
        let len = to.length();
        let free = clear_length(pivot, to / len, len).map_or(1.0, |d| ((d - RADIUS).max(LEAST.min(len)) / len).clamp(0.0, 1.0));
        self.fraction = if free < self.fraction { free } else { self.fraction + (free - self.fraction) * (1.0 - (-1.5 * dt).exp()) };
        let at = pivot + to * self.fraction;
        (at.to_array(), heading_deg + YAW_RIGHT, pitch, crate::cameras::vertical_fov(FILE_FOV))
    }
}

/// How far the segment from `from` along `dir` (unit) goes before the first obstacle triangle, if one is in `len`.
pub fn clear_length(from: DVec3, dir: DVec3, len: f64) -> Option<f64> {
    let to = from + dir * len;
    let obs = super::collide_view::obstacles(from.to_array())?;
    let mut best: Option<f64> = None;
    for sec in obs.sectors() {
        let o = DVec3::from(sec.origin);
        let (a, b) = ((from - o).as_vec3(), (to - o).as_vec3());
        let pad = Vec3::splat(RADIUS as f32);
        let d = dir.as_vec3();
        sec.query(a.min(b) - pad, a.max(b) + pad, &mut |_, tri| {
            if let Some(t) = segment_triangle(a, d, len as f32, tri) {
                let t = f64::from(t);
                if best.is_none_or(|b| t < b) {
                    best = Some(t);
                }
            }
        });
    }
    best
}

/// Moeller-Trumbore, both faces: the distance along the ray where it crosses the triangle, within `max`.
fn segment_triangle(o: Vec3, d: Vec3, max: f32, tri: [Vec3; 3]) -> Option<f32> {
    let (e1, e2) = (tri[1] - tri[0], tri[2] - tri[0]);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-9 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - tri[0];
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t >= 0.0 && t <= max).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_crosses_a_triangle_from_either_side() {
        let tri = [Vec3::new(-1.0, -1.0, 5.0), Vec3::new(1.0, -1.0, 5.0), Vec3::new(0.0, 2.0, 5.0)];
        assert!((segment_triangle(Vec3::ZERO, Vec3::Z, 10.0, tri).unwrap() - 5.0).abs() < 1e-5);
        assert!((segment_triangle(Vec3::new(0.0, 0.0, 9.0), Vec3::NEG_Z, 10.0, tri).unwrap() - 4.0).abs() < 1e-5);
        assert!(segment_triangle(Vec3::ZERO, Vec3::Z, 4.0, tri).is_none());
        assert!(segment_triangle(Vec3::new(3.0, 0.0, 0.0), Vec3::Z, 10.0, tri).is_none());
    }

    #[test]
    fn truck_alone_sits_where_stock_does() {
        let mut c = Chase::default();
        let (at, yaw, down, fov) = c.place(DVec3::ZERO, 0.0, 5.5, 0.0, 0.016);
        assert!((at[2] - 10.40).abs() < 1e-9 && (at[1] - 5.57).abs() < 1e-9);
        // The measured stock projection: 48.517 degrees vertical.
        assert!((yaw - 2.0).abs() < 1e-9 && (down - 21.0).abs() < 1e-9 && (fov - 48.517).abs() < 1e-3);
    }
}

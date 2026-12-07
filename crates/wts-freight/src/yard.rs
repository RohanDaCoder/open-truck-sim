//! Yard approach, obstacle-grid pathing, and stall recovery around [`Backing`].
//!
//! [`Backing`] assumes the truck arrives near the unloading place's axis with
//! room to turn around. At yards where the entrance lane is offset or where
//! yard buildings, fences, or piles lie between the gate and the dock,
//! [`YardDriver`] uses a sampled [`YardGrid`] of static obstacles to:
//! 1. Route around obstacles via BFS waypoints to a clear staging point in
//!    front of the unloading place (`u` along `axis`),
//! 2. Pick the turn direction (`+r` vs `-r`) with more open clearance,
//! 3. Stop `Align` early when an obstacle lies ahead, and
//! 4. Reverse away (`Unstick`) if a forward maneuver stalls against something.

use std::collections::VecDeque;

use crate::backing::{Backing, Cmd, Input, Params, Phase};

/// 2D occupancy grid of static yard obstacles around an unloading place.
#[derive(Clone, Debug)]
pub struct YardGrid {
    pub origin_xz: [f64; 2],
    pub step: f64,
    pub n: usize,
    pub blocked: Vec<bool>,
}

impl YardGrid {
    pub fn new(origin_xz: [f64; 2], step: f64, n: usize, blocked: Vec<bool>) -> Self {
        Self { origin_xz, step, n, blocked }
    }

    fn cell_of(&self, p: [f64; 2]) -> Option<(usize, usize)> {
        let gx = ((p[0] - self.origin_xz[0]) / self.step).floor() as isize;
        let gz = ((p[1] - self.origin_xz[1]) / self.step).floor() as isize;
        if gx >= 0 && gz >= 0 && (gx as usize) < self.n && (gz as usize) < self.n {
            Some((gx as usize, gz as usize))
        } else {
            None
        }
    }

    fn center_of(&self, gx: usize, gz: usize) -> [f64; 2] {
        [self.origin_xz[0] + (gx as f64 + 0.5) * self.step, self.origin_xz[1] + (gz as f64 + 0.5) * self.step]
    }

    /// True when `(x, z)` is inside the grid and within `radius_cells` of a blocked cell.
    fn is_blocked(&self, p: [f64; 2], radius_cells: isize) -> bool {
        let Some((cx, cz)) = self.cell_of(p) else { return false };
        let (cx, cz) = (cx as isize, cz as isize);
        let n = self.n as isize;
        for dz in -radius_cells..=radius_cells {
            for dx in -radius_cells..=radius_cells {
                let (nx, nz) = (cx + dx, cz + dz);
                if nx >= 0 && nz >= 0 && nx < n && nz < n && self.blocked[nz as usize * self.n + nx as usize] {
                    return true;
                }
            }
        }
        false
    }

    /// The grid around `center` as text, one character a metre, x to the right and z down:
    /// `#` where something stands, the first letter of a mark's name at the mark.
    pub fn text(&self, center: [f64; 2], half_m: f64, marks: &[(&str, [f64; 2])]) -> String {
        let n = (half_m * 2.0) as usize;
        let mut out = String::new();
        for row in 0..n {
            for col in 0..n {
                let p = [center[0] - half_m + col as f64 + 0.5, center[1] - half_m + row as f64 + 0.5];
                let mark = marks.iter().find(|(_, m)| (m[0] - p[0]).abs() <= 0.5 && (m[1] - p[1]).abs() <= 0.5).and_then(|(name, _)| name.chars().next());
                let cells = (0.5 / self.step).ceil() as isize - 1;
                out.push(mark.unwrap_or(if self.is_blocked(p, cells.max(0)) { '#' } else { '.' }));
            }
            out.push('\n');
        }
        out
    }

    /// True when nothing stands within `clear_m` of the straight line from `a` to `b`.
    /// Ground outside the grid counts as open.
    pub fn clear_line(&self, a: [f64; 2], b: [f64; 2], clear_m: f64) -> bool {
        let len = (b[0] - a[0]).hypot(b[1] - a[1]);
        let steps = (len / (self.step * 0.5)).ceil().max(1.0) as usize;
        let cells = (clear_m / self.step).ceil() as isize;
        (0..=steps).all(|i| {
            let t = i as f64 / steps as f64;
            !self.is_blocked([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], cells)
        })
    }

    /// Counts clear (non-blocked) cells along circular arcs of radius `6 m`, `10 m`, and `14 m`.
    fn arc_clearance(&self, pos: [f64; 2], heading: [f64; 2], right_turn: bool) -> usize {
        let side = if right_turn { [-heading[1], heading[0]] } else { [heading[1], -heading[0]] };
        let mut clear = 0;
        for &r in &[6.0, 10.0, 14.0] {
            let center = [pos[0] + side[0] * r, pos[1] + side[1] * r];
            for k in 1..=10 {
                let a = (k as f64 / 10.0) * std::f64::consts::PI;
                let p = [
                    center[0] - side[0] * r * a.cos() + heading[0] * r * a.sin(),
                    center[1] - side[1] * r * a.cos() + heading[1] * r * a.sin(),
                ];
                if !self.is_blocked(p, 2) {
                    clear += if k <= 5 { 2 } else { 1 };
                }
            }
        }
        clear
    }

    /// Finds a clear 2D path from `start` to `goal` using BFS on dilated cells,
    /// returning simplified world-space waypoints (excluding `start`, ending at `goal`).
    fn plan_path(&self, start: [f64; 2], goal: [f64; 2]) -> Vec<[f64; 2]> {
        let (Some(sc), Some(gc)) = (self.cell_of(start), self.cell_of(goal)) else {
            return vec![goal];
        };
        let n = self.n;
        let mut dilated = vec![false; n * n];
        for gz in 0..n {
            for gx in 0..n {
                if self.blocked[gz * n + gx] {
                    for dz in -1isize..=1 {
                        for dx in -1isize..=1 {
                            let (nx, nz) = (gx as isize + dx, gz as isize + dz);
                            if nx >= 0 && nz >= 0 && (nx as usize) < n && (nz as usize) < n {
                                dilated[nz as usize * n + nx as usize] = true;
                            }
                        }
                    }
                }
            }
        }
        // Always allow start and goal cells so the search can leave/enter.
        dilated[sc.1 * n + sc.0] = false;
        dilated[gc.1 * n + gc.0] = false;

        let mut prev = vec![usize::MAX; n * n];
        let mut q = VecDeque::new();
        let s_idx = sc.1 * n + sc.0;
        let g_idx = gc.1 * n + gc.0;
        prev[s_idx] = s_idx;
        q.push_back(sc);

        let dirs = [(1isize, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];
        let mut found = false;
        while let Some((x, z)) = q.pop_front() {
            if x == gc.0 && z == gc.1 {
                found = true;
                break;
            }
            for (dx, dz) in dirs {
                let (nx, nz) = (x as isize + dx, z as isize + dz);
                if nx < 0 || nz < 0 || (nx as usize) >= n || (nz as usize) >= n {
                    continue;
                }
                let (nx, nz) = (nx as usize, nz as usize);
                let idx = nz * n + nx;
                if !dilated[idx] && prev[idx] == usize::MAX {
                    prev[idx] = z * n + x;
                    q.push_back((nx, nz));
                }
            }
        }
        if !found {
            return vec![goal];
        }
        let mut raw = Vec::new();
        let mut cur = g_idx;
        while cur != s_idx {
            raw.push(self.center_of(cur % n, cur / n));
            cur = prev[cur];
        }
        raw.reverse();
        // Subsample every ~10 m, always keeping the final goal.
        let mut pts = Vec::new();
        let mut last = start;
        for p in &raw {
            if (p[0] - last[0]).hypot(p[1] - last[1]) >= 10.0 {
                pts.push(*p);
                last = *p;
            }
        }
        if pts.last().is_none_or(|p| (p[0] - goal[0]).hypot(p[1] - goal[1]) > 2.0) {
            pts.push(goal);
        }
        pts
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Approach,
    Back,
    Unstick,
}

/// Yard-entry and backing controller for a single unloading place.
pub struct YardDriver {
    backing: Backing,
    params: Params,
    grid: Option<YardGrid>,
    waypoints: Vec<[f64; 2]>,
    wp_idx: usize,
    mode: Mode,
    return_to: Mode,
    stalled_s: f64,
    since: f64,
    travelled: f64,
    last_steer: f32,
    unstick_steer: f32,
    pulses: u32,
    wait: f64,
    unstick_count: u32,
    pub log: Option<String>,
}

const APPROACH_SPEED: f64 = 4.0;
const UNSTICK_SPEED: f64 = 1.6;
const STALL_SPEED: f32 = 0.35;
const STALL_TRIGGER_S: f64 = 1.8;
const UNSTICK_DIST_M: f64 = 8.0;
const UNSTICK_MAX_S: f64 = 14.0;

impl YardDriver {
    /// Creates a driver from the truck's arrival position (`truck_pos`) to the
    /// unloading place (`origin`, `axis` pointing out over the lot).
    pub fn new(origin: [f64; 2], axis: [f64; 2], truck_pos: [f64; 2], params: Params, grid: Option<YardGrid>) -> Self {
        let backing = Backing::new(origin, axis, params);
        let (u, v) = backing.uv(truck_pos);
        let need_approach = v.abs() > 14.0;
        let stage_pt = Self::pick_stage_point(origin, axis, &backing, grid.as_ref(), u);
        let waypoints = if need_approach {
            match &grid {
                Some(g) => g.plan_path(truck_pos, stage_pt),
                None => vec![stage_pt],
            }
        } else {
            Vec::new()
        };
        Self {
            backing,
            params,
            grid,
            waypoints,
            wp_idx: 0,
            mode: if need_approach { Mode::Approach } else { Mode::Back },
            return_to: Mode::Back,
            stalled_s: 0.0,
            since: 0.0,
            travelled: 0.0,
            last_steer: 0.0,
            unstick_steer: 0.0,
            pulses: 0,
            wait: 0.0,
            unstick_count: 0,
            log: None,
        }
    }

    fn pick_stage_point(origin: [f64; 2], axis: [f64; 2], backing: &Backing, grid: Option<&YardGrid>, u_start: f64) -> [f64; 2] {
        let right = [-axis[1], axis[0]];
        let default_u = if u_start < 20.0 { 36.0 } else { 26.0 };
        let Some(g) = grid else {
            return [origin[0] + axis[0] * default_u, origin[1] + axis[1] * default_u];
        };
        let _ = backing;
        for &u in &[26.0, 28.0, 32.0, 24.0] {
            let p = [origin[0] + axis[0] * u, origin[1] + axis[1] * u];
            if !g.is_blocked(p, 1) {
                return p;
            }
        }
        // Pick a clear point in front of the spot with runway clearance along +axis and turning room.
        let mut best: Option<(i32, [f64; 2])> = None;
        for &radius in &[2isize, 1isize] {
            for &u in &[28.0, 32.0, 24.0, 20.0] {
                for &v in &[0.0, -6.0, 6.0, -12.0, 12.0, -18.0, 18.0, -24.0, 24.0, -28.0, 28.0] {
                    let p = [origin[0] + axis[0] * u + right[0] * v, origin[1] + axis[1] * u + right[1] * v];
                    if g.is_blocked(p, radius) {
                        continue;
                    }
                    let mut runway = 0i32;
                    for &d in &[4.0, 8.0, 12.0, 16.0] {
                        let q = [p[0] + axis[0] * d, p[1] + axis[1] * d];
                        if !g.is_blocked(q, 1) {
                            runway += 1;
                        }
                    }
                    let mut open = 0i32;
                    for dy in -7..=7 {
                        for dx in -7..=7 {
                            if dx * dx + dy * dy <= 49 {
                                let q = [p[0] + f64::from(dx) * g.step, p[1] + f64::from(dy) * g.step];
                                if !g.is_blocked(q, 0) {
                                    open += 1;
                                }
                            }
                        }
                    }
                    let score = open * 50 + runway * 1000 - (v.abs() as i32) * 500;
                    if best.is_none_or(|b| score > b.0) {
                        best = Some((score, p));
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        if let Some((_, p)) = best {
            let _ = u_start;
            return p;
        }
        [origin[0] + axis[0] * default_u, origin[1] + axis[1] * default_u]
    }

    pub fn done(&self) -> bool {
        self.backing.done()
    }

    fn pursue(&self, i: &Input, target: [f64; 2]) -> f32 {
        let right = [-i.heading[1], i.heading[0]];
        let (dx, dz) = (target[0] - i.truck[0], target[1] - i.truck[1]);
        let (x, z) = (dx * right[0] + dz * right[1], dx * i.heading[0] + dz * i.heading[1]);
        let angle = if z <= 0.5 {
            self.params.max_steer.copysign(x)
        } else {
            (self.params.wheelbase * 2.0 * x / (x * x + z * z).max(1.0)).atan()
        };
        (angle / self.params.max_steer).clamp(-1.0, 1.0) as f32
    }

    fn speed_to(i: &Input, target: f64, forward: bool) -> (f32, f32) {
        let have = if forward { f64::from(i.speed) } else { -f64::from(i.speed) };
        if have > target + 0.25 {
            (0.0, ((have - target) * 0.5).clamp(0.15, 0.8) as f32)
        } else {
            (((target - have) * 0.35).clamp(0.0, 0.5) as f32, 0.0)
        }
    }

    fn gear_gate(&mut self, i: &Input, reverse: bool, c: Cmd) -> Cmd {
        let right = if reverse { i.gear < 0 } else { i.gear > 0 };
        if right {
            self.pulses = 0;
            self.wait = 0.0;
            return c;
        }
        let mut out = Cmd { reverse, brake: 0.7, ..Cmd::default() };
        if i.speed.abs() > 0.4 {
            return out;
        }
        self.wait -= i.dt;
        if self.pulses < 2 {
            if self.wait <= 0.0 {
                out.gear_up = !reverse;
                out.gear_down = reverse;
                self.pulses += 1;
                self.wait = 0.6;
            }
        } else if self.wait < -2.5 {
            self.pulses = 0;
        } else {
            out.brake = 0.0;
            out.throttle = 0.3;
            out.steer = c.steer;
        }
        out
    }

    fn obstacle_ahead(&self, i: &Input, dist_m: f64) -> bool {
        let Some(g) = &self.grid else { return false };
        let steps = (dist_m / 2.0).ceil() as usize;
        for k in 1..=steps {
            let d = k as f64 * 2.0;
            if g.is_blocked([i.truck[0] + i.heading[0] * d, i.truck[1] + i.heading[1] * d], 1) {
                return true;
            }
        }
        false
    }

    /// Advances one frame and returns driving controls.
    pub fn step(&mut self, i: &Input) -> Cmd {
        self.since += i.dt;
        match self.mode {
            Mode::Approach => {
                self.travelled += f64::from(i.speed.max(0.0)) * i.dt;
                while self.wp_idx + 1 < self.waypoints.len() {
                    let wp = self.waypoints[self.wp_idx];
                    if (wp[0] - i.truck[0]).hypot(wp[1] - i.truck[1]) < 6.0 {
                        self.wp_idx += 1;
                    } else {
                        break;
                    }
                }
                let target = self.waypoints.get(self.wp_idx).copied().unwrap_or(i.truck);
                let dist = (target[0] - i.truck[0]).hypot(target[1] - i.truck[1]);
                let at_last = self.wp_idx + 1 >= self.waypoints.len();
                if (at_last && dist < 5.0) || self.travelled > 95.0 {
                    self.mode = Mode::Back;
                    self.since = 0.0;
                    self.stalled_s = 0.0;
                    if let Some(g) = &self.grid {
                        let cr = g.arc_clearance(i.truck, i.heading, true);
                        let cl = g.arc_clearance(i.truck, i.heading, false);
                        if cr > cl + 25 {
                            self.backing.set_turn(true);
                        } else if cl > cr + 25 {
                            self.backing.set_turn(false);
                        }
                        self.log = Some(format!("yard: staged ({dist:.1} m from target, {} wps, cr={cr} cl={cl}), starting backing", self.waypoints.len()));
                    } else {
                        self.log = Some(format!("yard: staged ({dist:.1} m from target, {} waypoints), starting backing", self.waypoints.len()));
                    }
                    return self.step(i);
                }
                if self.since > 2.0 && i.speed.abs() < STALL_SPEED && i.gear > 0 {
                    self.stalled_s += i.dt;
                } else {
                    self.stalled_s = 0.0;
                }
                if self.stalled_s > STALL_TRIGGER_S && self.unstick_count < 4 {
                    self.enter_unstick(Mode::Approach);
                    return self.step(i);
                }
                let steer = self.pursue(i, target);
                self.last_steer = steer;
                let (throttle, brake) = Self::speed_to(i, APPROACH_SPEED, true);
                self.gear_gate(i, false, Cmd { steer, throttle, brake, reverse: false, ..Cmd::default() })
            }
            Mode::Back => {
                if self.backing.phase == Phase::Align && self.obstacle_ahead(i, 10.0) {
                    let _ = self.backing.try_reverse_early(i);
                }
                let cmd = self.backing.step(i);
                if let Some(l) = self.backing.log.take() {
                    self.log = Some(l);
                }
                let forward_phase = matches!(self.backing.phase, Phase::Turn | Phase::Align | Phase::Recover);
                if forward_phase && self.since > 2.0 && i.speed.abs() < STALL_SPEED && i.gear > 0 {
                    self.stalled_s += i.dt;
                } else {
                    self.stalled_s = 0.0;
                }
                if self.stalled_s > STALL_TRIGGER_S && self.unstick_count < 4 {
                    if self.backing.phase == Phase::Turn {
                        self.backing.flip_turn();
                    }
                    self.enter_unstick(Mode::Back);
                    return self.step(i);
                }
                self.last_steer = cmd.steer;
                cmd
            }
            Mode::Unstick => {
                self.travelled += f64::from((-i.speed).max(0.0)) * i.dt;
                if self.travelled >= UNSTICK_DIST_M || self.since >= UNSTICK_MAX_S {
                    if i.speed.abs() > 0.25 {
                        return Cmd { brake: 0.6, reverse: false, ..Cmd::default() };
                    }
                    let backed = self.travelled;
                    self.mode = self.return_to;
                    self.since = 0.0;
                    self.stalled_s = 0.0;
                    self.travelled = 0.0;
                    self.pulses = 0;
                    self.wait = 0.0;
                    if self.mode == Mode::Back {
                        let _ = self.backing.reverse_after_unstick(i);
                    }
                    self.log = Some(format!("yard: unstuck after backing {backed:.1} m -> {:?}", self.mode));
                    return self.step(i);
                }
                let (throttle, brake) = Self::speed_to(i, UNSTICK_SPEED, false);
                self.gear_gate(i, true, Cmd { steer: self.unstick_steer, throttle, brake, reverse: true, ..Cmd::default() })
            }
        }
    }

    fn enter_unstick(&mut self, return_to: Mode) {
        self.unstick_count += 1;
        self.return_to = return_to;
        self.mode = Mode::Unstick;
        self.since = 0.0;
        self.stalled_s = 0.0;
        self.travelled = 0.0;
        self.pulses = 0;
        self.wait = 0.0;
        self.unstick_steer = 0.0;
        self.log = Some(format!("yard: forward stall -> reversing away (attempt {})", self.unstick_count));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_approach_when_already_in_front_of_spot() {
        let yd = YardDriver::new([0.0, 0.0], [1.0, 0.0], [51.0, -8.6], Params { wheelbase: 7.2, max_steer: 0.6 }, None);
        assert_eq!(yd.mode, Mode::Back);
    }

    #[test]
    fn stages_when_arriving_beside_or_behind_spot() {
        let yd = YardDriver::new([0.0, 0.0], [-1.0, 0.0], [-14.0, 44.0], Params { wheelbase: 7.2, max_steer: 0.6 }, None);
        assert_eq!(yd.mode, Mode::Approach);
    }

    #[test]
    fn clear_line_sees_a_fence_end() {
        // 40 m square in half-metre cells, a fence along z = 10 m from x = 20 m to the east edge.
        let n = 80;
        let mut blocked = vec![false; n * n];
        for gx in 40..n {
            blocked[20 * n + gx] = true;
        }
        let g = YardGrid::new([0.0, 0.0], 0.5, n, blocked);
        assert!(!g.clear_line([30.0, 14.0], [15.0, 5.0], 1.5), "through the fence");
        assert!(!g.clear_line([19.0, 14.0], [19.0, 5.0], 1.5), "past its end with under 1.5 m to spare");
        assert!(g.clear_line([30.0, 14.0], [10.0, 12.0], 1.5), "along it, 2 m and more away");
        assert!(g.clear_line([15.0, 16.0], [15.0, 4.0], 1.5), "round its end, 5 m away");
        assert!(g.text([20.0, 10.0], 3.0, &[("Truck", [17.5, 7.5])]).starts_with("T.....\n"));
    }

    #[test]
    fn bfs_routes_around_blocked_wall() {
        // 10x10 grid, 2 m/cell, wall across x=10 m for z in 0..14 m
        let mut blocked = vec![false; 100];
        for gz in 0..7 {
            blocked[gz * 10 + 5] = true;
        }
        let g = YardGrid::new([0.0, 0.0], 2.0, 10, blocked);
        let path = g.plan_path([3.0, 3.0], [17.0, 3.0]);
        assert!(path.len() >= 2, "expected detour around wall: {path:?}");
        assert!(path.iter().any(|p| p[1] >= 14.0), "expected path to pass south of wall: {path:?}");
    }
}

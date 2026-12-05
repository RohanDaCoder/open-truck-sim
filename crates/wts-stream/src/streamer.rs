//! The sector streamer.
//!
//! Every frame [`Streamer::update`] takes the camera position and velocity and
//! tells the loader which sectors to load and unload:
//!
//! - A sector is wanted when its square is within `load_radius` of the
//!   look-ahead segment: the line from the camera to where it will be in
//!   `lookahead_s` seconds.
//! - A loaded sector is dropped when it is farther than `unload_radius` from
//!   that segment. `unload_radius` is larger than `load_radius`, so a camera
//!   that hovers on a boundary does not load and unload the same sector.
//! - Loads start nearest-to-camera first, at most `max_in_flight` at a time.
//! - Memory (loaded, unloading and reserved for loads in flight) stays under
//!   `budget_bytes`: a load that does not fit waits, and loaded sectors farther
//!   from the camera than the waiting one are evicted to make room.
//!
//! All tables are sized when the streamer is built; `update` does not allocate.
//!
//! # The defaults, in plain words
//!
//! - Memory budget: 2 GiB. All 57 sectors the ATS gate route touches are
//!   2,001 MiB together and the largest is 86 MiB (measured 2026-12-05), so
//!   the budget holds everything within reach of the camera with room for the
//!   loads in flight.
//! - Look-ahead: 16 seconds, at most 2,500 m. The streamer asks for a sector
//!   when the camera will be within 5.5 km of it 16 seconds from now. At
//!   highway speed (30 m/s) that is 480 m of extra warning; the 2,500 m cap
//!   is reached at 156 m/s. The slowest sector on the gate route builds from
//!   the game files in under a second (771 ms, measured alone), so 16 seconds
//!   is many builds of warning.
//! - Load radius 5.5 km, unload radius 7.5 km, at most 8 loads at once.

use crate::index::SectorIndex;
use crate::loader::{LoaderEvent, SectorLoader};
use crate::pos::{MAX_RENDER_OFFSET, SECTOR_SIZE, SectorId, WorldPos};
use glam::DVec3;

/// Where a sector is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectorState {
    /// Not in memory and not wanted.
    Unloaded,
    /// Wanted, waiting for a load slot or for memory.
    Queued,
    /// The loader is working on it.
    Loading,
    /// In memory, can be drawn.
    Ready,
    /// The loader is freeing it.
    Evicting,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamConfig {
    /// Sectors within this distance (metres) of the look-ahead segment are loaded.
    pub load_radius: f64,
    /// Sectors farther than this (metres) from the look-ahead segment are unloaded.
    pub unload_radius: f64,
    /// The look-ahead segment ends where the camera will be in this many seconds.
    pub lookahead_s: f64,
    /// The look-ahead segment is never longer than this, metres.
    pub max_lookahead: f64,
    /// The most loads running at once.
    pub max_in_flight: usize,
    /// Memory budget for sectors, bytes.
    pub budget_bytes: u64,
    /// A sector loaded again sooner than this after its unload counts as a thrash, seconds.
    pub thrash_window_s: f64,
    /// A failed load is tried again after this long, seconds.
    pub retry_s: f64,
}

impl Default for StreamConfig {
    fn default() -> Self {
        StreamConfig {
            load_radius: 5500.0,
            unload_radius: 7500.0,
            lookahead_s: 16.0,
            max_lookahead: 2500.0,
            max_in_flight: 8,
            budget_bytes: 2 << 30,
            thrash_window_s: 10.0,
            retry_s: 5.0,
        }
    }
}

/// Counters since the streamer was built.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StreamStats {
    pub load_requests: u64,
    pub loaded: u64,
    pub failed: u64,
    pub unload_requests: u64,
    pub unloaded: u64,
    /// Loads started sooner than `thrash_window_s` after the same sector's unload.
    pub thrash: u64,
    /// Sectors evicted to make room for a nearer one.
    pub budget_evictions: u64,
    /// Frames in which the nearest queued sector waited for memory.
    pub budget_wait_frames: u64,
    /// Frames that ended over budget (a sector came out larger than its hint).
    pub over_budget_frames: u64,
    pub peak_used_bytes: u64,
    /// The most sectors Ready at once.
    pub peak_ready: u32,
}

const NOT_ACTIVE: u32 = u32::MAX;

pub struct Streamer {
    cfg: StreamConfig,
    index: SectorIndex,
    // Per slot (one per existing sector).
    state: Vec<SectorState>,
    bytes: Vec<u64>,
    d_cam: Vec<f64>,
    d_seg: Vec<f64>,
    last_unload: Vec<f64>,
    retry_at: Vec<f64>,
    active_pos: Vec<u32>,
    /// Slots that are not Unloaded.
    active: Vec<u32>,
    now: f64,
    used: u64,
    evicting: u64,
    in_flight: usize,
    ready: u32,
    stats: StreamStats,
}

impl Streamer {
    /// Panics when the configuration could let a loaded sector be farther from
    /// the camera than `f32` render offsets allow ([`MAX_RENDER_OFFSET`]).
    pub fn new(index: &SectorIndex, cfg: StreamConfig) -> Self {
        assert!(cfg.load_radius > 0.0 && cfg.unload_radius > cfg.load_radius, "unload_radius must be larger than load_radius");
        assert!(cfg.lookahead_s >= 0.0 && cfg.max_lookahead >= 0.0 && cfg.max_in_flight > 0);
        assert!(
            cfg.unload_radius + cfg.max_lookahead + SECTOR_SIZE <= MAX_RENDER_OFFSET,
            "unload_radius + max_lookahead + one sector must stay within {MAX_RENDER_OFFSET} m"
        );
        let n = index.len();
        Streamer {
            cfg,
            index: index.clone(),
            state: vec![SectorState::Unloaded; n],
            bytes: vec![0; n],
            d_cam: vec![0.0; n],
            d_seg: vec![0.0; n],
            last_unload: vec![f64::NEG_INFINITY; n],
            retry_at: vec![f64::NEG_INFINITY; n],
            active_pos: vec![NOT_ACTIVE; n],
            active: Vec::with_capacity(n),
            now: 0.0,
            used: 0,
            evicting: 0,
            in_flight: 0,
            ready: 0,
            stats: StreamStats::default(),
        }
    }

    pub fn config(&self) -> &StreamConfig {
        &self.cfg
    }

    pub fn index(&self) -> &SectorIndex {
        &self.index
    }

    pub fn stats(&self) -> &StreamStats {
        &self.stats
    }

    /// The streamer's clock: the sum of the `dt` it was given, seconds.
    pub fn now(&self) -> f64 {
        self.now
    }

    /// Bytes loaded, unloading or reserved for loads in flight.
    pub fn used_bytes(&self) -> u64 {
        self.used
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    /// The state of a sector; `None` when the map has no such sector.
    pub fn state(&self, id: SectorId) -> Option<SectorState> {
        self.index.slot(id).map(|s| self.state[s as usize])
    }

    pub fn is_ready(&self, id: SectorId) -> bool {
        self.state(id) == Some(SectorState::Ready)
    }

    /// The sectors that can be drawn this frame.
    pub fn ready(&self) -> impl Iterator<Item = SectorId> + '_ {
        self.active.iter().filter(|&&s| self.state[s as usize] == SectorState::Ready).map(|&s| self.index.id(s))
    }

    /// One frame. `velocity` is in metres per second, `dt` in seconds.
    pub fn update<L: SectorLoader>(&mut self, camera: WorldPos, velocity: DVec3, dt: f64, loader: &mut L) {
        wts_trace::span!("stream update");
        self.now += dt;
        loader.poll(self.now, &mut |e| self.apply(e));

        // The look-ahead segment on the ground plane.
        let a = [camera.0.x, camera.0.z];
        let mut look = [velocity.x * self.cfg.lookahead_s, velocity.z * self.cfg.lookahead_s];
        let len = (look[0] * look[0] + look[1] * look[1]).sqrt();
        if len > self.cfg.max_lookahead {
            let k = self.cfg.max_lookahead / len;
            look = [look[0] * k, look[1] * k];
        }
        let b = [a[0] + look[0], a[1] + look[1]];

        for i in 0..self.active.len() {
            let s = self.active[i] as usize;
            let id = self.index.id(s as u32);
            self.d_cam[s] = id.ground_distance(camera);
            self.d_seg[s] = segment_distance(id, a, b);
        }

        // Queue the unloaded sectors that came into reach.
        let (lo, hi) = self.index.bounds();
        let r = self.cfg.load_radius;
        let cell = |v: f64| (v / SECTOR_SIZE).floor().clamp(-1e9, 1e9) as i32;
        let (x0, x1) = (cell(a[0].min(b[0]) - r).max(lo.x), cell(a[0].max(b[0]) + r).min(hi.x));
        let (z0, z1) = (cell(a[1].min(b[1]) - r).max(lo.z), cell(a[1].max(b[1]) + r).min(hi.z));
        for z in z0..=z1 {
            for x in x0..=x1 {
                let id = SectorId::new(x, z);
                let Some(slot) = self.index.slot(id) else { continue };
                let s = slot as usize;
                if self.state[s] != SectorState::Unloaded || self.now < self.retry_at[s] {
                    continue;
                }
                let d = segment_distance(id, a, b);
                if d <= r {
                    self.d_seg[s] = d;
                    self.d_cam[s] = id.ground_distance(camera);
                    self.state[s] = SectorState::Queued;
                    self.active_pos[s] = self.active.len() as u32;
                    self.active.push(slot);
                }
            }
        }

        // Drop what went out of reach.
        let mut i = self.active.len();
        while i > 0 {
            i -= 1;
            let slot = self.active[i];
            let s = slot as usize;
            if self.d_seg[s] <= self.cfg.unload_radius {
                continue;
            }
            match self.state[s] {
                SectorState::Ready => self.evict(slot, loader),
                SectorState::Queued => {
                    self.state[s] = SectorState::Unloaded;
                    self.remove_active(slot);
                }
                _ => {}
            }
        }

        // A sector that came out larger than its hint can put us over budget.
        while self.used - self.evicting > self.cfg.budget_bytes {
            let Some(far) = self.farthest_ready(f64::NEG_INFINITY) else { break };
            self.evict(far, loader);
            self.stats.budget_evictions += 1;
        }

        // Start loads, nearest first.
        while self.in_flight < self.cfg.max_in_flight {
            let Some(slot) = self.nearest_queued() else { break };
            let s = slot as usize;
            let id = self.index.id(slot);
            let hint = loader.size_hint(id);
            if self.used + hint > self.cfg.budget_bytes {
                while self.used - self.evicting + hint > self.cfg.budget_bytes {
                    let Some(far) = self.farthest_ready(self.d_cam[s]) else { break };
                    self.evict(far, loader);
                    self.stats.budget_evictions += 1;
                }
                self.stats.budget_wait_frames += 1;
                break;
            }
            self.state[s] = SectorState::Loading;
            self.bytes[s] = hint;
            self.used += hint;
            self.in_flight += 1;
            self.stats.load_requests += 1;
            if self.now - self.last_unload[s] < self.cfg.thrash_window_s {
                self.stats.thrash += 1;
            }
            loader.begin_load(id);
        }

        if self.used > self.cfg.budget_bytes {
            self.stats.over_budget_frames += 1;
        }
        self.stats.peak_used_bytes = self.stats.peak_used_bytes.max(self.used);
    }

    fn apply(&mut self, e: LoaderEvent) {
        match e {
            LoaderEvent::Loaded { id, bytes } => {
                let Some(slot) = self.index.slot(id) else { return };
                let s = slot as usize;
                if self.state[s] != SectorState::Loading {
                    debug_assert!(false, "Loaded for {id:?} in state {:?}", self.state[s]);
                    return;
                }
                self.used = self.used - self.bytes[s] + bytes;
                self.bytes[s] = bytes;
                self.state[s] = SectorState::Ready;
                self.in_flight -= 1;
                self.ready += 1;
                self.stats.loaded += 1;
                self.stats.peak_ready = self.stats.peak_ready.max(self.ready);
            }
            LoaderEvent::Failed { id } => {
                let Some(slot) = self.index.slot(id) else { return };
                let s = slot as usize;
                if self.state[s] != SectorState::Loading {
                    debug_assert!(false, "Failed for {id:?} in state {:?}", self.state[s]);
                    return;
                }
                self.used -= self.bytes[s];
                self.bytes[s] = 0;
                self.state[s] = SectorState::Unloaded;
                self.retry_at[s] = self.now + self.cfg.retry_s;
                self.in_flight -= 1;
                self.stats.failed += 1;
                self.remove_active(slot);
            }
            LoaderEvent::Unloaded { id } => {
                let Some(slot) = self.index.slot(id) else { return };
                let s = slot as usize;
                if self.state[s] != SectorState::Evicting {
                    debug_assert!(false, "Unloaded for {id:?} in state {:?}", self.state[s]);
                    return;
                }
                self.used -= self.bytes[s];
                self.evicting -= self.bytes[s];
                self.bytes[s] = 0;
                self.state[s] = SectorState::Unloaded;
                self.last_unload[s] = self.now;
                self.stats.unloaded += 1;
                self.remove_active(slot);
            }
        }
    }

    fn evict<L: SectorLoader>(&mut self, slot: u32, loader: &mut L) {
        let s = slot as usize;
        debug_assert_eq!(self.state[s], SectorState::Ready);
        self.state[s] = SectorState::Evicting;
        self.evicting += self.bytes[s];
        self.ready -= 1;
        self.stats.unload_requests += 1;
        loader.begin_unload(self.index.id(slot));
    }

    fn remove_active(&mut self, slot: u32) {
        let p = self.active_pos[slot as usize] as usize;
        self.active.swap_remove(p);
        if let Some(&moved) = self.active.get(p) {
            self.active_pos[moved as usize] = p as u32;
        }
        self.active_pos[slot as usize] = NOT_ACTIVE;
    }

    fn nearest_queued(&self) -> Option<u32> {
        let mut best: Option<u32> = None;
        for &slot in &self.active {
            if self.state[slot as usize] == SectorState::Queued && best.is_none_or(|b| self.d_cam[slot as usize] < self.d_cam[b as usize]) {
                best = Some(slot);
            }
        }
        best
    }

    /// The Ready sector farthest from the camera, if it is farther than `beyond`.
    fn farthest_ready(&self, beyond: f64) -> Option<u32> {
        let mut best: Option<u32> = None;
        let mut d = beyond;
        for &slot in &self.active {
            if self.state[slot as usize] == SectorState::Ready && self.d_cam[slot as usize] > d {
                d = self.d_cam[slot as usize];
                best = Some(slot);
            }
        }
        best
    }
}

/// Ground distance from a sector's square to the segment `a`-`b` (x, z).
fn segment_distance(id: SectorId, a: [f64; 2], b: [f64; 2]) -> f64 {
    let o = id.origin();
    let (lo, hi) = ([o.x, o.z], [o.x + SECTOR_SIZE, o.z + SECTOR_SIZE]);
    let point = |p: [f64; 2]| {
        let dx = (lo[0] - p[0]).max(p[0] - hi[0]).max(0.0);
        let dz = (lo[1] - p[1]).max(p[1] - hi[1]).max(0.0);
        (dx * dx + dz * dz).sqrt()
    };
    let d = [b[0] - a[0], b[1] - a[1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    if len2 < 1e-12 {
        return point(a);
    }
    // Does the segment cross the square? (slab test)
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    let mut hit = true;
    for k in 0..2 {
        if d[k].abs() < 1e-12 {
            if a[k] < lo[k] || a[k] > hi[k] {
                hit = false;
            }
        } else {
            let (mut n, mut f) = ((lo[k] - a[k]) / d[k], (hi[k] - a[k]) / d[k]);
            if n > f {
                std::mem::swap(&mut n, &mut f);
            }
            t0 = t0.max(n);
            t1 = t1.min(f);
        }
    }
    if hit && t0 <= t1 {
        return 0.0;
    }
    // Otherwise the nearest pair has a segment end or a square corner in it.
    let mut best = point(a).min(point(b));
    for c in [[lo[0], lo[1]], [hi[0], lo[1]], [lo[0], hi[1]], [hi[0], hi[1]]] {
        let t = (((c[0] - a[0]) * d[0] + (c[1] - a[1]) * d[1]) / len2).clamp(0.0, 1.0);
        let (px, pz) = (a[0] + d[0] * t - c[0], a[1] + d[1] * t - c[1]);
        best = best.min((px * px + pz * pz).sqrt());
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::FakeLoader;

    fn grid(n: i32) -> SectorIndex {
        SectorIndex::from_ids((0..n).flat_map(|x| (0..n).map(move |z| SectorId::new(x, z))))
    }

    fn settle(st: &mut Streamer, l: &mut FakeLoader, cam: WorldPos, frames: usize) {
        for _ in 0..frames {
            st.update(cam, DVec3::ZERO, 1.0 / 60.0, l);
        }
    }

    #[test]
    fn segment_distance_cases() {
        let id = SectorId::new(0, 0);
        assert_eq!(segment_distance(id, [2000.0, 2000.0], [2000.0, 2000.0]), 0.0);
        assert_eq!(segment_distance(id, [-1000.0, 2000.0], [9000.0, 2000.0]), 0.0);
        assert_eq!(segment_distance(id, [-3000.0, -500.0], [-3000.0, 9000.0]), 3000.0);
        assert_eq!(segment_distance(id, [5000.0, 2000.0], [9000.0, 2000.0]), 1000.0);
        // Diagonal passing the (4000, 0) corner: x - z = 6000, distance 2000 / sqrt(2).
        let d = segment_distance(id, [0.0, -6000.0], [12000.0, 6000.0]);
        assert!((d - 2000.0 / 2f64.sqrt()).abs() < 1e-6, "{d}");
    }

    #[test]
    fn loads_around_camera_and_unloads_with_hysteresis() {
        wts_trace::init("test");
        let ix = grid(12);
        let cfg = StreamConfig { load_radius: 3000.0, unload_radius: 5000.0, lookahead_s: 0.0, max_lookahead: 0.0, ..Default::default() };
        let mut st = Streamer::new(&ix, cfg);
        let mut l = FakeLoader::new(0.1, 0.05, 10, 0, 256);
        let cam = WorldPos::new(22_000.0, 50.0, 22_000.0);
        st.update(cam, DVec3::ZERO, 1.0 / 60.0, &mut l);
        assert_eq!(st.state(SectorId::new(5, 5)), Some(SectorState::Loading));
        assert_eq!(st.in_flight(), 8, "in-flight cap");
        assert_eq!(st.state(SectorId::new(0, 0)), Some(SectorState::Unloaded));
        settle(&mut st, &mut l, cam, 60);
        // 3 km around the middle of sector (5,5): the 3x3 block.
        assert_eq!(st.ready().count(), 9);
        assert_eq!(st.used_bytes(), 90);
        // 2.5 km east: column 4 is 4.5 km away, past the load radius but inside the
        // unload radius, so it stays; column 7 is 3.5 km away and is not loaded yet.
        let cam2 = WorldPos::new(24_500.0, 50.0, 22_000.0);
        settle(&mut st, &mut l, cam2, 60);
        assert!(st.is_ready(SectorId::new(4, 5)) && !st.is_ready(SectorId::new(7, 5)));
        assert_eq!(st.stats().unload_requests, 0);
        // 6 km further: column 4 goes.
        settle(&mut st, &mut l, WorldPos::new(31_500.0, 50.0, 22_000.0), 60);
        assert_eq!(st.state(SectorId::new(4, 5)), Some(SectorState::Unloaded));
        assert_eq!(st.stats().thrash, 0);
        assert_eq!(st.stats().unloaded, st.stats().unload_requests);
    }

    #[test]
    fn lookahead_loads_ahead_of_travel() {
        wts_trace::init("test");
        let ix = grid(12);
        let cfg = StreamConfig { load_radius: 1000.0, unload_radius: 3000.0, lookahead_s: 10.0, max_lookahead: 8000.0, ..Default::default() };
        let mut st = Streamer::new(&ix, cfg);
        let mut l = FakeLoader::new(0.0, 0.0, 10, 0, 256);
        let cam = WorldPos::new(6000.0, 0.0, 22_000.0);
        for _ in 0..10 {
            st.update(cam, DVec3::new(500.0, 0.0, 0.0), 1.0 / 60.0, &mut l);
        }
        // 5 km ahead at 500 m/s for 10 s, capped to 8 km: sectors 1..=3 on x, not 5.
        assert!(st.is_ready(SectorId::new(3, 5)));
        assert!(!st.is_ready(SectorId::new(5, 5)));
        assert!(!st.is_ready(SectorId::new(1, 7)));
    }

    #[test]
    fn budget_evicts_farthest_and_is_never_exceeded() {
        wts_trace::init("test");
        let ix = grid(12);
        // Room for 6 sectors of 10 bytes; the camera wants 9.
        let cfg = StreamConfig { load_radius: 3000.0, unload_radius: 5000.0, lookahead_s: 0.0, max_lookahead: 0.0, budget_bytes: 60, ..Default::default() };
        let mut st = Streamer::new(&ix, cfg);
        let mut l = FakeLoader::new(0.1, 0.05, 10, 0, 256);
        let mut cam = WorldPos::new(22_000.0, 0.0, 22_000.0);
        for _ in 0..600 {
            cam.0.x += 20.0;
            st.update(cam, DVec3::new(1200.0, 0.0, 0.0), 1.0 / 60.0, &mut l);
            assert!(st.used_bytes() <= 60);
        }
        assert_eq!(st.stats().over_budget_frames, 0);
        assert!(st.stats().budget_evictions > 0);
        // The sector under the camera is always the nearest, so it is in.
        assert!(st.is_ready(cam.sector()));
        assert!((5..=6).contains(&st.ready().count()));
    }

    #[test]
    fn failed_load_is_retried_later() {
        wts_trace::init("test");
        let ix = grid(3);
        let cfg = StreamConfig { load_radius: 100.0, unload_radius: 200.0, lookahead_s: 0.0, max_lookahead: 0.0, retry_s: 1.0, ..Default::default() };
        let mut st = Streamer::new(&ix, cfg);
        let mut l = FakeLoader::new(0.1, 0.0, 10, 0, 16);
        l.failing.push(SectorId::new(1, 1));
        let cam = WorldPos::new(6000.0, 0.0, 6000.0);
        settle(&mut st, &mut l, cam, 30);
        assert_eq!(st.stats().failed, 1);
        assert_eq!(st.state(SectorId::new(1, 1)), Some(SectorState::Unloaded));
        assert_eq!(st.used_bytes(), 0);
        l.failing.clear();
        settle(&mut st, &mut l, cam, 90);
        assert!(st.is_ready(SectorId::new(1, 1)));
    }

    #[test]
    fn jobs_loader_round_trip() {
        wts_trace::init("test");
        let ix = grid(3);
        let cfg = StreamConfig { load_radius: 100.0, unload_radius: 200.0, lookahead_s: 0.0, max_lookahead: 0.0, ..Default::default() };
        let mut st = Streamer::new(&ix, cfg);
        let jobs = wts_jobs::Jobs::new(2);
        let mut dropped = Vec::new();
        {
            let mut l = crate::loader::JobsLoader::new(&jobs, 64, 16, |id: SectorId| (id.x == 1).then_some(48), |id| dropped.push(id));
            let step = |st: &mut Streamer, l: &mut _, x: f64| {
                for _ in 0..500 {
                    st.update(WorldPos::new(x, 0.0, 6000.0), DVec3::ZERO, 1.0 / 60.0, l);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    if st.in_flight() == 0 && st.used_bytes() <= 48 {
                        break;
                    }
                }
            };
            step(&mut st, &mut l, 6000.0);
            assert!(st.is_ready(SectorId::new(1, 1)));
            assert_eq!(st.used_bytes(), 48);
            step(&mut st, &mut l, 60_000.0);
            st.update(WorldPos::new(60_000.0, 0.0, 6000.0), DVec3::ZERO, 1.0 / 60.0, &mut l);
            assert_eq!(st.used_bytes(), 0);
        }
        assert_eq!(dropped, vec![SectorId::new(1, 1)]);
        jobs.shutdown();
    }
}

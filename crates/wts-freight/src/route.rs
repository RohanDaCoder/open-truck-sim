//! A job's route as a line for the map, and how far along it the truck is.
//!
//! The search is `wts_nav::Graph::route` (A* over lanes with landmark
//! bounds). [`search`] is what a worker job runs; the frame loop only reads
//! the finished [`Route`] and moves a [`Tracker`] along it, which looks at a
//! few segments around where it was and allocates nothing.

use wts_nav::query::{Hit, RouteScratch};
use wts_nav::{Graph, eflag, link};

/// A point this close to the line through its neighbours is dropped, metres.
const THIN: f32 = 0.3;

#[derive(Default)]
pub struct Line {
    /// Map position of each point: x (east) and z (south), metres.
    pub pts: Vec<[f32; 2]>,
    /// Metres from the first point to each point.
    pub along: Vec<f64>,
}

impl Line {
    pub fn length(&self) -> f64 {
        self.along.last().copied().unwrap_or(0.0)
    }

    /// The point `m` metres from the start (clamped to the line).
    pub fn at(&self, m: f64) -> Option<[f64; 2]> {
        let last = self.pts.len().checked_sub(1)?;
        if last == 0 {
            return Some([f64::from(self.pts[0][0]), f64::from(self.pts[0][1])]);
        }
        let i = self.along.partition_point(|&a| a <= m).clamp(1, last);
        let (a, b) = (self.pts[i - 1], self.pts[i]);
        let span = (self.along[i] - self.along[i - 1]).max(1e-6);
        let t = ((m - self.along[i - 1]) / span).clamp(0.0, 1.0);
        Some([f64::from(a[0]) + f64::from(b[0] - a[0]) * t, f64::from(a[1]) + f64::from(b[1] - a[1]) * t])
    }
}

pub struct Route {
    /// Lanes in driving order.
    pub path: Vec<u32>,
    pub line: Line,
    /// Metres the search counted (lane changes and ferries included).
    pub length: f64,
    pub from: Hit,
    pub to: Hit,
    /// Lanes the search took out of its queue, and how long it ran.
    pub expanded: u32,
    pub search_ms: f64,
}

fn continues(graph: &Graph, a: u32, b: u32) -> bool {
    graph.successors(a).iter().any(|&v| link::edge(v) == b && link::kind(v) == link::CONTINUE)
}

/// The line of a lane path between two lane positions. A lane left by a lane
/// change is not drawn: the lane beside it covers the same stretch of road.
pub fn line(graph: &Graph, path: &[u32], from: &Hit, to: &Hit) -> Line {
    let mut raw: Vec<[f32; 2]> = Vec::new();
    let last = path.len().saturating_sub(1);
    for (k, &e) in path.iter().enumerate() {
        if k < last && !continues(graph, e, path[k + 1]) {
            if k == 0 {
                raw.push([from.position[0] as f32, from.position[2] as f32]);
            }
            continue;
        }
        let n = graph.edges[e as usize].point_count as usize;
        let (lo, hi) = (if k == 0 { f64::from(from.s) } else { f64::NEG_INFINITY }, if k == last { f64::from(to.s) } else { f64::INFINITY });
        let mut s = 0.0f64;
        let mut prev: Option<[f64; 3]> = None;
        if k == 0 {
            raw.push([from.position[0] as f32, from.position[2] as f32]);
        }
        for i in 0..n {
            let p = graph.point(e, i);
            if let Some(q) = prev {
                s += ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
            }
            prev = Some(p);
            if s > lo && s < hi {
                raw.push([p[0] as f32, p[2] as f32]);
            }
        }
        if k == last {
            raw.push([to.position[0] as f32, to.position[2] as f32]);
        }
    }
    // Thinned: the farthest point that keeps every point between within THIN of the chord.
    let mut out = Line::default();
    let mut anchor = 0;
    if let Some(&first) = raw.first() {
        out.pts.push(first);
        out.along.push(0.0);
    }
    while anchor + 1 < raw.len() {
        let mut end = anchor + 1;
        'grow: while end + 1 < raw.len() {
            let (a, b) = (raw[anchor], raw[end + 1]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dz).max(1e-6);
            for p in &raw[anchor + 1..=end] {
                if ((p[0] - a[0]) * dz - (p[1] - a[1]) * dx).abs() / len > THIN {
                    break 'grow;
                }
            }
            end += 1;
        }
        let (a, b) = (raw[anchor], raw[end]);
        let step = f64::from((b[0] - a[0]).hypot(b[1] - a[1]));
        if step > 0.0 {
            out.along.push(out.along.last().copied().unwrap_or(0.0) + step);
            out.pts.push(b);
        }
        anchor = end;
    }
    out
}

/// The shortest route from `from` to `to`. Runs on a worker.
pub fn search(graph: &Graph, from: Hit, to: Hit, scratch: &mut RouteScratch) -> Option<Route> {
    let t = std::time::Instant::now();
    let mut path = Vec::new();
    let info = graph.route(from, to, scratch, &mut path)?;
    let line = line(graph, &path, &from, &to);
    Some(Route { path, line, length: info.length, from, to, expanded: info.expanded, search_ms: t.elapsed().as_secs_f64() * 1e3 })
}

/// The route from the lane of the drivable network nearest to `position`.
pub fn search_from(graph: &Graph, position: [f64; 3], to: Hit, scratch: &mut RouteScratch) -> Option<Route> {
    search(graph, graph.nearest_with(position, 1.0, eflag::MAIN)?, to, scratch)
}

/// Where the truck is on a [`Line`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Tracker {
    /// The segment the truck was last nearest to.
    pub segment: usize,
    /// Metres from the line's start to the nearest point on it.
    pub along: f64,
    /// Metres from the truck to that point.
    pub off: f32,
}

impl Tracker {
    /// Moves to the segment nearest to (`x`, `z`), looking a few segments
    /// back and some ahead of the last one; the whole line when the truck is
    /// far from all of those.
    pub fn update(&mut self, line: &Line, x: f64, z: f64) {
        let n = line.pts.len();
        if n < 2 {
            return;
        }
        let near = |range: std::ops::Range<usize>| {
            let mut best = (f64::MAX, 0usize, 0.0f64);
            for i in range {
                let (a, b) = (line.pts[i], line.pts[i + 1]);
                let (ax, az, dx, dz) = (f64::from(a[0]), f64::from(a[1]), f64::from(b[0] - a[0]), f64::from(b[1] - a[1]));
                let len2 = (dx * dx + dz * dz).max(1e-9);
                let t = (((x - ax) * dx + (z - az) * dz) / len2).clamp(0.0, 1.0);
                let d = (ax + dx * t - x).hypot(az + dz * t - z);
                if d < best.0 {
                    best = (d, i, t);
                }
            }
            best
        };
        let lo = self.segment.saturating_sub(4).min(n - 2);
        let mut best = near(lo..(self.segment + 48).min(n - 1));
        if best.0 > 60.0 {
            best = near(0..n - 1);
        }
        self.segment = best.1;
        self.along = line.along[best.1] + (line.along[best.1 + 1] - line.along[best.1]) * best.2;
        self.off = best.0 as f32;
    }

    pub fn remaining(&self, line: &Line) -> f64 {
        (line.length() - self.along).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bent() -> Line {
        // 100 m east, then 50 m south.
        Line { pts: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 50.0]], along: vec![0.0, 100.0, 150.0] }
    }

    #[test]
    fn tracker_follows_and_counts_down() {
        let line = bent();
        let mut t = Tracker::default();
        t.update(&line, 40.0, 3.0);
        assert_eq!(t.segment, 0);
        assert!((t.remaining(&line) - 110.0).abs() < 1e-6 && (t.off - 3.0).abs() < 1e-5);
        t.update(&line, 102.0, 20.0);
        assert_eq!(t.segment, 1);
        assert!((t.remaining(&line) - 30.0).abs() < 1e-6);
        t.update(&line, 100.0, 80.0);
        assert!(t.remaining(&line).abs() < 1e-6 && (t.off - 30.0).abs() < 1e-5);
    }

    #[test]
    fn point_along_the_line() {
        let line = bent();
        assert_eq!(line.at(0.0), Some([0.0, 0.0]));
        assert_eq!(line.at(125.0), Some([100.0, 25.0]));
        assert_eq!(line.at(900.0), Some([100.0, 50.0]));
    }
}

//! Route generation: walks road items and prefab nodes of the map's sectors
//! and lays a road-following polyline through a chosen spot.
//!
//! Map files (public format): sectors are `map/<map>/sec<x><z>.base` and
//! `.aux`; a Road item joins two nodes, a Prefab item (junction, interchange)
//! joins all of its nodes. Source: the SCS modding wiki "Map format" pages;
//! parsing is `rw_scsmap`'s.
//!
//! Method:
//! 1. Load the sectors within reach of the spot and build a graph: one vertex
//!    per map node, one edge per road item, and an edge between every two nodes
//!    of a prefab.
//! 2. Shortest-path tree from the node nearest the spot.
//! 3. Pick a start about 30% and an end about 70% of the wanted length away,
//!    in different branches of the tree and as far from each other as the map
//!    allows, so the route passes through the spot without doubling back.
//! 4. Sample each road as the Hermite curve between its nodes (node forward
//!    vectors as tangents, scaled by the chord, as the world build does) and
//!    each prefab crossing as a straight chord, at most 20 m apart.
//! 5. Speed: an open-road speed, a town speed inside City item areas, a bend
//!    limit from the polyline's turn radius, then acceleration limits both ways.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use wts_formats::map::files::Sector;
use wts_formats::map::kdop::{node_position, rotate};
use wts_formats::map::{Item, ItemData, Node};
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;

use crate::route::{METERS_PER_MILE, Route, dist};

/// Sector edge in metres (same as `wts_world::map::SECTOR_SIZE`).
const SECTOR_SIZE: f64 = 4000.0;
/// Point spacing aimed for; the file's stated maximum is `route::MAX_GAP_M`.
const SPACING_M: f64 = 20.0;
const OPEN_SPEED: f64 = 36.0;
const TOWN_SPEED: f64 = 18.0;
const BEND_SPEED_FLOOR: f64 = 8.0;
const LATERAL_ACCEL: f64 = 3.0;
const ACCEL: f64 = 2.5;

pub struct Options {
    pub name: String,
    pub map: String,
    pub map_scale: f64,
    pub miles: f64,
    /// Ground position (x, z) the route passes through.
    pub through: [f64; 2],
}

#[derive(Debug, Default)]
pub struct Stats {
    pub sectors: usize,
    pub nodes: usize,
    pub roads: usize,
    pub prefabs: usize,
    pub cities: usize,
    pub route_nodes: usize,
    pub town_points: usize,
    pub load_ms: f64,
    pub path_ms: f64,
}

#[derive(Default)]
struct Links {
    nodes: Vec<(u64, [f64; 3], [f32; 4])>,
    roads: Vec<(u64, u64, f32)>,
    prefabs: Vec<Vec<u64>>,
    cities: Vec<(u64, f32)>,
}

fn collect(items: &[Item], nodes: &[Node], out: &mut Links) {
    out.nodes.extend(nodes.iter().map(|n| (n.uid, node_position(n), n.rotation)));
    for item in items {
        match &item.data {
            ItemData::Road(r) => out.roads.push((r.node0_uid, r.node1_uid, r.length)),
            ItemData::Prefab(p) if p.head.node_uids.len() > 1 => out.prefabs.push(p.head.node_uids.clone()),
            ItemData::City(c) => out.cities.push((c.node_uid, c.width.max(c.height))),
            ItemData::Compound(c) => collect(&c.items, &c.nodes, out),
            _ => {}
        }
    }
}

fn load_sector(vfs: &Vfs, map: &str, stem: &str) -> Result<Links> {
    wts_trace::span!("bench load sector");
    let mut out = Links::default();
    let path = format!("map/{map}/{stem}.base");
    let base = Sector::parse(&vfs.read(&path)?).map_err(|e| anyhow::anyhow!("{path}: {e}"))?;
    collect(&base.items, &base.nodes, &mut out);
    if let Ok(bytes) = vfs.read(&format!("map/{map}/{stem}.aux")) {
        if let Ok(aux) = Sector::parse(&bytes) {
            collect(&aux.items, &aux.nodes, &mut out);
        }
    }
    Ok(out)
}

/// `sec-0012+0003.base` to its sector coordinates.
fn sector_coords(file: &str) -> Option<(i32, i32, &str)> {
    let stem = file.strip_suffix(".base")?;
    let s = stem.strip_prefix("sec")?;
    (s.len() == 10).then_some(())?;
    Some((s[0..5].parse().ok()?, s[5..10].parse().ok()?, stem))
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Prefab,
    /// Road walked from its first node to its second.
    RoadForward,
    RoadBackward,
}

impl Kind {
    fn flipped(self) -> Self {
        match self {
            Kind::RoadForward => Kind::RoadBackward,
            Kind::RoadBackward => Kind::RoadForward,
            Kind::Prefab => Kind::Prefab,
        }
    }
}

struct Graph {
    pos: Vec<[f64; 3]>,
    rot: Vec<[f32; 4]>,
    adj: Vec<Vec<(u32, f32, Kind)>>,
}

fn hermite(g: &Graph, a: u32, b: u32, t: f64) -> [f64; 3] {
    let (p0, p1) = (g.pos[a as usize], g.pos[b as usize]);
    let chord = dist(p0, p1);
    let m0 = rotate(g.rot[a as usize], [0.0, 0.0, -1.0]);
    let m1 = rotate(g.rot[b as usize], [0.0, 0.0, -1.0]);
    let (t2, t3) = (t * t, t * t * t);
    let (h0, h1, h2, h3) = (2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, -2.0 * t3 + 3.0 * t2, t3 - t2);
    [0, 1, 2].map(|i| h0 * p0[i] + h1 * m0[i] * chord + h2 * p1[i] + h3 * m1[i] * chord)
}

/// Appends the samples of the edge `a -> b` after `a` (which is already there).
fn emit(g: &Graph, a: u32, b: u32, kind: Kind, out: &mut Vec<[f64; 3]>) {
    let (pa, pb) = (g.pos[a as usize], g.pos[b as usize]);
    match kind {
        Kind::Prefab => {
            let n = (dist(pa, pb) / SPACING_M).ceil().max(1.0) as usize;
            for i in 1..=n {
                let t = i as f64 / n as f64;
                out.push([0, 1, 2].map(|k| pa[k] + (pb[k] - pa[k]) * t));
            }
        }
        Kind::RoadForward | Kind::RoadBackward => {
            // The curve always runs first node -> second node.
            let (n0, n1) = if kind == Kind::RoadForward { (a, b) } else { (b, a) };
            let curve = |t: f64| hermite(g, n0, n1, if kind == Kind::RoadForward { t } else { 1.0 - t });
            let mut arc = 0.0;
            let mut prev = curve(0.0);
            for i in 1..=16 {
                let p = curve(f64::from(i) / 16.0);
                arc += dist(prev, p);
                prev = p;
            }
            // Parameter steps are not even in arc length; the factor keeps the
            // longest step under the spacing on bent roads.
            let n = (arc * 1.25 / SPACING_M).ceil().max(1.0) as usize;
            for i in 1..n {
                out.push(curve(i as f64 / n as f64));
            }
            out.push(pb);
        }
    }
}

fn speeds(points: &[[f64; 3]], towns: &[([f64; 2], f64)], stats: &mut Stats) -> Vec<f32> {
    let n = points.len();
    let mut v = vec![OPEN_SPEED; n];
    for (i, p) in points.iter().enumerate() {
        if towns.iter().any(|(c, r)| (p[0] - c[0]).powi(2) + (p[2] - c[1]).powi(2) < r * r) {
            v[i] = TOWN_SPEED;
            stats.town_points += 1;
        }
    }
    for i in 1..n - 1 {
        let (a, b, c) = (points[i - 1], points[i], points[i + 1]);
        let (u, w) = ([b[0] - a[0], b[2] - a[2]], [c[0] - b[0], c[2] - b[2]]);
        let (lu, lw) = (u[0].hypot(u[1]), w[0].hypot(w[1]));
        if lu < 1e-6 || lw < 1e-6 {
            continue;
        }
        let turn = ((u[0] * w[1] - u[1] * w[0]) / (lu * lw)).clamp(-1.0, 1.0).asin().abs();
        let back = u[0] * w[0] + u[1] * w[1] < 0.0;
        let turn = if back { std::f64::consts::PI - turn } else { turn };
        if turn > 1e-4 {
            let radius = 0.5 * (lu + lw) / turn;
            v[i] = v[i].min((LATERAL_ACCEL * radius).sqrt().max(BEND_SPEED_FLOOR));
        }
    }
    for i in 1..n {
        let ds = dist(points[i - 1], points[i]);
        v[i] = v[i].min((v[i - 1] * v[i - 1] + 2.0 * ACCEL * ds).sqrt());
    }
    for i in (0..n - 1).rev() {
        let ds = dist(points[i], points[i + 1]);
        v[i] = v[i].min((v[i + 1] * v[i + 1] + 2.0 * ACCEL * ds).sqrt());
    }
    v.into_iter().map(|s| (s * 10.0).round() as f32 / 10.0).collect()
}

pub fn generate(vfs: &Vfs, jobs: &Jobs, opt: &Options) -> Result<(Route, Stats)> {
    wts_trace::zone!("bench route generate");
    let mut stats = Stats::default();
    let t0 = Instant::now();
    // 2% over the asked length: edge lengths and sampled lengths differ a little.
    let want_m = opt.miles * METERS_PER_MILE / opt.map_scale * 1.02;
    let reach = want_m * 0.78;

    let (files, _) = vfs.list(&format!("map/{}", opt.map));
    let stems: Vec<String> = files
        .iter()
        .filter_map(|f| sector_coords(f))
        .filter(|(x, z, _)| {
            let (x0, z0) = (f64::from(*x) * SECTOR_SIZE, f64::from(*z) * SECTOR_SIZE);
            x0 < opt.through[0] + reach
                && x0 + SECTOR_SIZE > opt.through[0] - reach
                && z0 < opt.through[1] + reach
                && z0 + SECTOR_SIZE > opt.through[1] - reach
        })
        .map(|(_, _, stem)| stem.to_string())
        .collect();
    if stems.is_empty() {
        bail!("no sectors of map '{}' near {:?}", opt.map, opt.through);
    }
    let parts = jobs.map(&stems, 1, &|stem| load_sector(vfs, &opt.map, stem).with_context(|| stem.clone()));
    let mut links = Links::default();
    for p in parts {
        let p = p?;
        links.nodes.extend(p.nodes);
        links.roads.extend(p.roads);
        links.prefabs.extend(p.prefabs);
        links.cities.extend(p.cities);
        stats.sectors += 1;
    }
    stats.load_ms = t0.elapsed().as_secs_f64() * 1e3;
    let t1 = Instant::now();

    let mut index: HashMap<u64, u32> = HashMap::with_capacity(links.nodes.len());
    let mut g = Graph { pos: Vec::new(), rot: Vec::new(), adj: Vec::new() };
    for (uid, pos, rot) in &links.nodes {
        if !index.contains_key(uid) {
            index.insert(*uid, g.pos.len() as u32);
            g.pos.push(*pos);
            g.rot.push(*rot);
        }
    }
    g.adj.resize_with(g.pos.len(), Vec::new);
    let mut on_road = vec![false; g.pos.len()];
    for (n0, n1, length) in &links.roads {
        let (Some(&a), Some(&b)) = (index.get(n0), index.get(n1)) else { continue };
        let chord = dist(g.pos[a as usize], g.pos[b as usize]) as f32;
        let w = if *length > chord { *length } else { chord };
        g.adj[a as usize].push((b, w, Kind::RoadForward));
        g.adj[b as usize].push((a, w, Kind::RoadBackward));
        on_road[a as usize] = true;
        on_road[b as usize] = true;
        stats.roads += 1;
    }
    for uids in &links.prefabs {
        let ids: Vec<u32> = uids.iter().filter_map(|u| index.get(u).copied()).collect();
        for (i, &a) in ids.iter().enumerate() {
            for &b in &ids[i + 1..] {
                let w = dist(g.pos[a as usize], g.pos[b as usize]) as f32;
                g.adj[a as usize].push((b, w, Kind::Prefab));
                g.adj[b as usize].push((a, w, Kind::Prefab));
            }
        }
        stats.prefabs += 1;
    }
    stats.nodes = g.pos.len();
    let towns: Vec<([f64; 2], f64)> = links
        .cities
        .iter()
        .filter_map(|(uid, size)| index.get(uid).map(|&i| ([g.pos[i as usize][0], g.pos[i as usize][2]], f64::from(*size) * 0.5)))
        .collect();
    stats.cities = towns.len();

    let ground = |i: usize| (g.pos[i][0] - opt.through[0]).powi(2) + (g.pos[i][2] - opt.through[1]).powi(2);
    let root = (0..g.pos.len())
        .filter(|&i| on_road[i])
        .min_by(|&a, &b| ground(a).total_cmp(&ground(b)))
        .context("no road nodes loaded")? as u32;

    // Shortest-path tree. `branch` is the root's neighbour each path leaves by.
    const NONE: u32 = u32::MAX;
    let n = g.pos.len();
    let mut best = vec![f64::INFINITY; n];
    let mut parent = vec![(NONE, Kind::Prefab); n];
    let mut branch = vec![NONE; n];
    let mut heap = BinaryHeap::new();
    best[root as usize] = 0.0;
    heap.push(Reverse((0u64, root)));
    while let Some(Reverse((bits, u))) = heap.pop() {
        let d = f64::from_bits(bits);
        if d > best[u as usize] {
            continue;
        }
        for &(v, w, kind) in &g.adj[u as usize] {
            let nd = d + f64::from(w);
            if nd < best[v as usize] {
                best[v as usize] = nd;
                parent[v as usize] = (u, kind);
                branch[v as usize] = if u == root { v } else { branch[u as usize] };
                heap.push(Reverse((nd.to_bits(), v)));
            }
        }
    }

    let window = |lo: f64, hi: f64| -> Vec<u32> {
        let all: Vec<u32> = (0..n as u32).filter(|&i| best[i as usize] >= want_m * lo && best[i as usize] < want_m * hi).collect();
        let step = all.len().div_ceil(1500).max(1);
        all.into_iter().step_by(step).collect()
    };
    let (starts, ends) = (window(0.30, 0.32), window(0.70, 0.73));
    let mut pick: Option<(f64, u32, u32)> = None;
    for &a in &starts {
        for &b in &ends {
            if branch[a as usize] == branch[b as usize] {
                continue;
            }
            let (pa, pb) = (g.pos[a as usize], g.pos[b as usize]);
            let apart = (pa[0] - pb[0]).hypot(pa[2] - pb[2]);
            if pick.is_none_or(|(best_apart, _, _)| apart > best_apart) {
                pick = Some((apart, a, b));
            }
        }
    }
    let (_, start, end) = pick.with_context(|| {
        format!("roads through {:?} do not reach {:.0} m both ways ({} starts, {} ends)", opt.through, want_m, starts.len(), ends.len())
    })?;

    // start -> root walks the tree upward (edges flipped), root -> end downward.
    let mut points = vec![g.pos[start as usize]];
    let mut u = start;
    while u != root {
        let (p, kind) = parent[u as usize];
        emit(&g, u, p, kind.flipped(), &mut points);
        stats.route_nodes += 1;
        u = p;
    }
    let mut down = Vec::new();
    let mut u = end;
    while u != root {
        let (p, kind) = parent[u as usize];
        down.push((p, u, kind));
        u = p;
    }
    for &(a, b, kind) in down.iter().rev() {
        emit(&g, a, b, kind, &mut points);
        stats.route_nodes += 1;
    }
    points.dedup_by(|b, a| dist(*a, *b) < 0.01);
    for p in &mut points {
        *p = p.map(|v| (v * 1000.0).round() / 1000.0);
    }
    let speed = speeds(&points, &towns, &mut stats);
    stats.path_ms = t1.elapsed().as_secs_f64() * 1e3;
    Ok((Route::new(&opt.name, &opt.map, opt.map_scale, points, speed), stats))
}

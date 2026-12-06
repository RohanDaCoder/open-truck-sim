//! `wts-testmap survey`: where the stock map has steep roads, for choosing the grade piece.

use crate::SECTOR;
use anyhow::Result;
use rw_scsmap::files::Sector;
use rw_scsmap::items::ItemData;
use std::collections::HashMap;
use wts_formats::vfs::Vfs;

struct Row {
    stem: String,
    steep_m: f64,
    climb_m: f64,
    road_m: f64,
    prefabs: usize,
    signs: usize,
}

fn row(vfs: &Vfs, map: &str, file: &str) -> Option<Row> {
    let stem = file.strip_suffix(".base")?;
    let s = Sector::parse(&vfs.read(&format!("map/{map}/{file}")).ok()?).ok()?;
    let pos: HashMap<u64, [f64; 3]> =
        s.nodes.iter().map(|n| (n.uid, [n.position[0].to_f64(), n.position[1].to_f64(), n.position[2].to_f64()])).collect();
    let mut r = Row { stem: stem.to_string(), steep_m: 0.0, climb_m: 0.0, road_m: 0.0, prefabs: 0, signs: 0 };
    for i in &s.items {
        match &i.data {
            ItemData::Road(road) => {
                let (Some(a), Some(b)) = (pos.get(&road.node0_uid), pos.get(&road.node1_uid)) else { continue };
                let run = (b[0] - a[0]).hypot(b[2] - a[2]);
                if run < 1.0 || run > SECTOR {
                    continue;
                }
                r.road_m += run;
                let rise = (b[1] - a[1]).abs();
                if rise / run > 0.05 {
                    r.steep_m += run;
                    r.climb_m += rise;
                }
            }
            ItemData::Prefab(_) => r.prefabs += 1,
            ItemData::Sign(_) => r.signs += 1,
            _ => {}
        }
    }
    Some(r)
}

pub fn survey(vfs: &Vfs, map: &str, top: usize) -> Result<()> {
    let (files, _) = vfs.list(&format!("map/{map}"));
    let files: Vec<&String> = files.iter().filter(|f| f.ends_with(".base")).collect();
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get());
    let mut rows: Vec<Row> = std::thread::scope(|sc| {
        let handles: Vec<_> = files
            .chunks(files.len().div_ceil(threads).max(1))
            .map(|chunk| sc.spawn(move || chunk.iter().filter_map(|f| row(vfs, map, f)).collect::<Vec<_>>()))
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    rows.sort_by(|a, b| b.steep_m.total_cmp(&a.steep_m));
    println!("sector,road_m_over_5pct,climb_m,road_m,prefabs,signs");
    for r in rows.iter().take(top) {
        println!("{},{:.0},{:.0},{:.0},{},{}", r.stem, r.steep_m, r.climb_m, r.road_m, r.prefabs, r.signs);
    }
    Ok(())
}

/// `wts-testmap where X Z`: how one stock sector's items and nodes sit relative to its square
/// (which rule puts an item in a sector file).
pub fn where_rule(vfs: &Vfs, map: &str, x: i32, z: i32) -> Result<()> {
    let read = |x: i32, z: i32, ext: &str| -> Option<Sector> {
        Sector::parse(&vfs.read(&format!("map/{map}/sec{x:+05}{z:+05}.{ext}")).ok()?).ok()
    };
    let inside = |p: [f64; 2]| (p[0] / SECTOR).floor() as i32 == x && (p[1] / SECTOR).floor() as i32 == z;
    if let Ok(b) = vfs.read(&format!("map/{map}/sec{x:+05}{z:+05}.desc")) {
        if let Ok(d) = rw_scsmap::files::Desc::parse(&b) {
            println!("desc: {d:?}");
        }
    }
    for ext in ["base", "aux", "snd"] {
        let Some(s) = read(x, z, ext) else { continue };
        let pos: HashMap<u64, [f64; 2]> = s.nodes.iter().map(|n| (n.uid, [n.position[0].to_f64(), n.position[2].to_f64()])).collect();
        let nodes_in = pos.values().filter(|p| inside(**p)).count();
        let (mut first_in, mut centre_in, mut any_missing, mut all_in) = (0, 0, 0, 0);
        for i in &s.items {
            let uids = i.data.node_uids();
            if uids.iter().any(|u| *u != 0 && !pos.contains_key(u)) {
                any_missing += 1;
            }
            if uids.first().and_then(|u| pos.get(u)).is_some_and(|p| inside(*p)) {
                first_in += 1;
            }
            if uids.iter().all(|u| pos.get(u).is_none_or(|p| inside(*p))) {
                all_in += 1;
            }
            let k = &i.header.kdop;
            if inside([f64::from(k.minimums[0] + k.maximums[0]) / 2.0, f64::from(k.minimums[2] + k.maximums[2]) / 2.0]) {
                centre_in += 1;
            }
        }
        let mut dup = 0;
        for (nx, nz) in [(x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)] {
            if let Some(o) = read(nx, nz, ext) {
                dup += o.nodes.iter().filter(|n| pos.contains_key(&n.uid)).count();
            }
        }
        println!(
            "{ext}: items {} (first node inside {first_in}, all nodes inside {all_in}, box centre inside {centre_in}, a node not in this file {any_missing}) | nodes {} (inside {nodes_in}, also in a neighbour file {dup})",
            s.items.len(),
            s.nodes.len()
        );
    }
    Ok(())
}

/// The `.desc` of a written sector: the stock one's settings on the new square.
/// Stock bounds reach past the square by the size of the items on its edge (`wts-testmap where`
/// prints one); 1500 m is used here.
pub fn desc_for(stock: &rw_scsmap::files::Desc, x: i32, z: i32) -> rw_scsmap::files::Desc {
    let to = |v: f64| rw_scsmap::primitives::Coord::from_f64(v).unwrap_or_default();
    let mut d = stock.clone();
    d.min_boundary = [to(f64::from(x) * SECTOR - 1500.0), to(f64::from(z) * SECTOR - 1500.0)];
    d.max_boundary = [to(f64::from(x + 1) * SECTOR + 1500.0), to(f64::from(z + 1) * SECTOR + 1500.0)];
    return d;
    #[allow(unreachable_code)]
    stock.clone()
}

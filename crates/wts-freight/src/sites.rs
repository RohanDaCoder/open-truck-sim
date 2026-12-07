//! Where the companies are on the map: every Company item with its city and
//! the map nodes that mark its trailer places.
//!
//! Source for the item's layout: `rw_scsmap::items::triggers::Company` (city
//! token, company token, the item's node, then one node and one flag word per
//! spawn place). The low four bits of a flag word are the place's type with
//! the same numbers as a prefab descriptor's spawn points
//! (`wts_formats::ppd::spawn_kind_name`, the list ts-map publishes); ts-map's
//! company item reader documents that split.
//!
//! Reading the items takes every sector file of the map, so the list is kept
//! as a text file beside the lane graph's cache, named by the same hash of
//! the game's archives.

use std::path::{Path, PathBuf};

use anyhow::Result;
use wts_formats::map::ItemData;
use wts_formats::map::kdop::{node_forward, node_position};
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;
use wts_world::map::{self, MapIndex};

/// Types of a company's places (`wts_formats::ppd::spawn_kind_name`).
pub mod spot {
    /// A trailer waiting to be picked up.
    pub const TRAILER: u8 = 1;
    pub const UNLOAD_EASY: u8 = 2;
    pub const UNLOAD_MEDIUM: u8 = 19;
    pub const UNLOAD_HARD: u8 = 20;
}

#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub position: [f64; 3],
    /// The way the map node faces (x, z), negated, unit length. Pass 1 took this
    /// as the nose direction of a trailer standing in the place, and the pick-up
    /// start still does (a pick-up trailer then points at the yard's exit; at
    /// Barstow the nodes of four of seven pick-up places face straight away from
    /// it). For unloading places the top views show the opposite: a dock's node
    /// sits at the wall and faces out over the lot, so the parking check uses
    /// [`Spot::axis`].
    pub heading: [f64; 2],
    /// The node's raw flag word of the company item.
    pub flags: u32,
}

impl Spot {
    /// The way the node faces: from an unloading place's tail end out over the
    /// lot. A trailer backed in points its nose this way.
    pub fn axis(&self) -> [f64; 2] {
        [-self.heading[0], -self.heading[1]]
    }

    pub fn kind(&self) -> u8 {
        (self.flags & 0xF) as u8
    }

    /// Bits 16 to 18 of the flag word: 0 on most places, 1 to 6 on the extra
    /// places of a yard. Its meaning is unknown (`docs/jobs.md`).
    pub fn group(&self) -> u8 {
        ((self.flags >> 16) & 7) as u8
    }
}

#[derive(Clone, Debug)]
pub struct Site {
    pub company: String,
    pub city: String,
    pub position: [f64; 3],
    pub spots: Vec<Spot>,
    /// The yard's gates: the nodes of the company item's prefab where another
    /// map item (a road or a crossing) joins it. A yard's lot is reached
    /// through these; a street that only passes the fence is not a way in.
    pub gates: Vec<[f64; 3]>,
}

impl Site {
    /// The places of one type.
    pub fn spots_of(&self, kind: u8) -> impl Iterator<Item = &Spot> {
        self.spots.iter().filter(move |s| s.kind() == kind)
    }
}

fn list_path(nav_cache: &Path, map: &str) -> PathBuf {
    nav_cache.with_extension(format!("{map}.sites3"))
}

/// The list kept from an earlier start, if there is one for this game version and map.
pub fn cached(nav_cache: &Path, map: &str) -> Option<Vec<Site>> {
    let text = std::fs::read_to_string(list_path(nav_cache, map)).ok()?;
    let mut out: Vec<Site> = Vec::new();
    for line in text.lines() {
        let mut p = line.split('\t');
        let num = |p: &mut std::str::Split<'_, char>| -> Option<f64> { p.next()?.parse().ok() };
        match p.next()? {
            "S" => {
                let (company, city) = (p.next()?.to_string(), p.next()?.to_string());
                out.push(Site { company, city, position: [num(&mut p)?, num(&mut p)?, num(&mut p)?], spots: Vec::new(), gates: Vec::new() });
            }
            "G" => {
                let at = [num(&mut p)?, num(&mut p)?, num(&mut p)?];
                out.last_mut()?.gates.push(at);
            }
            "P" => {
                let flags = p.next()?.parse().ok()?;
                let position = [num(&mut p)?, num(&mut p)?, num(&mut p)?];
                out.last_mut()?.spots.push(Spot { position, heading: [num(&mut p)?, num(&mut p)?], flags });
            }
            _ => return None,
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Reads every company of the map from the game's files (sorted by city, then
/// company) and keeps the list for the next start.
pub fn read(vfs: &Vfs, jobs: &Jobs, map_name: &str, nav_cache: &Path) -> Result<Vec<Site>> {
    let index = MapIndex::open(vfs, map_name);
    let all: Vec<&map::SectorName> = index.sectors.iter().collect();
    let loaded = map::load(vfs, jobs, map_name, &all)?;
    let prefabs: std::collections::HashMap<u64, &ItemData> = loaded.items.iter().filter(|i| matches!(i.data, ItemData::Prefab(_))).map(|i| (i.header.uid, &i.data)).collect();
    let mut out = Vec::new();
    for item in &loaded.items {
        let ItemData::Company(c) = &item.data else { continue };
        let Some(position) = loaded.node_pos(c.node_uid) else { continue };
        let mut spots = Vec::with_capacity(c.spawn_node_uids.len());
        for (uid, flags) in c.spawn_node_uids.iter().zip(&c.spawn_node_flags) {
            let Some(n) = loaded.node(*uid) else { continue };
            let f = node_forward(n);
            let len = f[0].hypot(f[2]).max(1e-9);
            spots.push(Spot { position: node_position(n), heading: [-f[0] / len, -f[2] / len], flags: *flags });
        }
        let mut gates = Vec::new();
        if let Some(ItemData::Prefab(p)) = prefabs.get(&c.prefab_uid).copied() {
            for n in p.head.node_uids.iter().filter_map(|u| loaded.node(*u)) {
                let other = if n.forward_item_uid == c.prefab_uid { n.backward_item_uid } else { n.forward_item_uid };
                if other != 0 && other != c.prefab_uid {
                    gates.push(node_position(n));
                }
            }
        }
        out.push(Site { company: c.company.to_string(), city: c.city.to_string(), position, spots, gates });
    }
    out.sort_by(|a, b| (&a.city, &a.company).cmp(&(&b.city, &b.company)).then(a.position[0].total_cmp(&b.position[0])));
    let mut text = String::new();
    for s in &out {
        text += &format!("S\t{}\t{}\t{}\t{}\t{}\n", s.company, s.city, s.position[0], s.position[1], s.position[2]);
        for p in &s.spots {
            text += &format!("P\t{}\t{}\t{}\t{}\t{}\t{}\n", p.flags, p.position[0], p.position[1], p.position[2], p.heading[0], p.heading[1]);
        }
        for g in &s.gates {
            text += &format!("G\t{}\t{}\t{}\n", g[0], g[1], g[2]);
        }
    }
    let path = list_path(nav_cache, map_name);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&path, text) {
        eprintln!("company list not kept ({}): {e}", path.display());
    }
    Ok(out)
}

/// The cached list, or a fresh read.
pub fn load(vfs: &Vfs, jobs: &Jobs, map_name: &str, nav_cache: &Path) -> Result<Vec<Site>> {
    match cached(nav_cache, map_name) {
        Some(list) => Ok(list),
        None => read(vfs, jobs, map_name, nav_cache),
    }
}

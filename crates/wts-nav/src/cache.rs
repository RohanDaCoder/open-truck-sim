//! The graph on disk: the arrays as they are in memory, one after another,
//! in a file named by a hash of the game's archives (name, size and
//! modification time of every `.scs` in the game folder), the map the graph
//! is for, the mod archives (`OTS_MOD_SCS`) and this crate's format version.
//! A game update, a DLC, a mod change or another map changes the hash; old
//! files are left for the owner to clear.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use bytemuck::Pod;
use memmap2::Mmap;

use crate::{Graph, Table};

/// Bump when the build's output or the file layout changes.
pub const FORMAT_VERSION: u32 = 12;
const MAGIC: &[u8; 8] = b"WTSNAV\0\0";
const DEFAULT_DIR: &str = "A:/dev/cache/wts-nav";

/// Cache folder: `WTS_NAV_CACHE`, else `A:/dev/cache/wts-nav`.
pub fn dir() -> PathBuf {
    std::env::var_os("WTS_NAV_CACHE").map_or_else(|| PathBuf::from(DEFAULT_DIR), PathBuf::from)
}

/// The cache file for a game folder as it is now. `map` names the map the
/// graph is for (each map gets its own file); `None` takes the map from
/// `OTS_MAP` when the environment names one (the test map flow), and keys a
/// stock install the way the older key did.
pub fn path_for(game: &Path, map: Option<&str>) -> Result<PathBuf> {
    let mut stamps: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(game).with_context(|| game.display().to_string())? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "scs") {
            stamps.push(stamp(&path, &entry.file_name().to_string_lossy()));
        }
    }
    ensure!(!stamps.is_empty(), "no .scs archives in {}", game.display());
    stamps.sort();
    // Mod archives (OTS_MOD_SCS, the same paths the VFS mounts) change what
    // the graph is built from, so they change the key too: name, size and
    // time of every one of them.
    let mut mod_stamps: Vec<String> = Vec::new();
    if let Some(list) = std::env::var_os("OTS_MOD_SCS") {
        for entry in std::env::split_paths(&list) {
            collect_mod_stamps(&entry, &mut mod_stamps)?;
        }
        mod_stamps.sort();
    }
    let mut text = format!("wts-nav {FORMAT_VERSION}\n");
    let map = map
        .map(str::to_string)
        .or_else(|| std::env::var("OTS_MAP").ok())
        .unwrap_or_default();
    if !map.is_empty() {
        text.push_str(&format!("map {map}\n"));
    }
    // A map mod folder (docs/testmap.md) gets its own graph: its map name and
    // its root file as written.
    if let (Ok(named), Some(dir)) = (std::env::var("OTS_MAP"), std::env::var_os("OTS_MOD")) {
        let mbd = Path::new(&dir).join("map").join(format!("{named}.mbd"));
        let time = std::fs::metadata(&mbd)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        text.push_str(&format!("mod {named} {time}\n"));
    }
    for s in mod_stamps {
        text.push_str(&s);
        text.push('\n');
    }
    for s in &stamps {
        text.push_str(s);
        text.push('\n');
    }
    Ok(dir().join(format!(
        "{:016x}.nav",
        xxhash_rust::xxh3::xxh3_64(text.as_bytes())
    )))
}

/// `name:size:mtime` of one file, the identity the VFS stamps it with.
fn stamp(path: &Path, name: &str) -> String {
    let meta = std::fs::metadata(path);
    let time = meta
        .as_ref()
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("{name}:{}:{time}", meta.map_or(0, |m| m.len()))
}

/// Every `.scs` of an `OTS_MOD_SCS` entry: the file itself, or the `.scs`
/// files of a folder.
fn collect_mod_stamps(entry: &Path, out: &mut Vec<String>) -> Result<()> {
    if entry.is_file() {
        let name = entry
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.push(stamp(entry, &name));
        return Ok(());
    }
    for file in std::fs::read_dir(entry).with_context(|| entry.display().to_string())? {
        let file = file?.path();
        if file.extension().is_some_and(|e| e == "scs") {
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            out.push(stamp(&file, &name));
        }
    }
    Ok(())
}

/// Every array starts at a multiple of this in the file, so the mapped file can be read in place.
const ALIGN: u64 = 16;

/// A writer that knows its position, for the padding before each array.
struct Counted<W> {
    w: W,
    at: u64,
}

impl<W: Write> Counted<W> {
    fn bytes(&mut self, b: &[u8]) -> Result<()> {
        self.w.write_all(b)?;
        self.at += b.len() as u64;
        Ok(())
    }

    /// The element count, padding to [`ALIGN`], then the elements.
    fn put<T: Pod>(&mut self, data: &[T]) -> Result<()> {
        self.bytes(&(data.len() as u64).to_le_bytes())?;
        let pad = self.at.next_multiple_of(ALIGN) - self.at;
        self.bytes(&[0u8; ALIGN as usize][..pad as usize])?;
        self.bytes(bytemuck::cast_slice(data))
    }
}

/// Reads the sections of a mapped file in order.
struct Sections<'a> {
    map: &'a Arc<Mmap>,
    at: usize,
}

impl Sections<'_> {
    /// The count and byte position of the next section of `T`, and moves past it.
    fn next<T: Pod>(&mut self) -> Result<(usize, usize)> {
        let len = self
            .map
            .get(self.at..self.at + 8)
            .context("cache file cut short")?;
        let len = u64::from_le_bytes(len.try_into()?);
        ensure!(len < 1 << 31, "section length {len} is not plausible");
        let start = (self.at + 8).next_multiple_of(ALIGN as usize);
        let end = start + len as usize * std::mem::size_of::<T>();
        ensure!(end <= self.map.len(), "cache file cut short");
        self.at = end;
        Ok((len as usize, start))
    }

    fn text(&mut self) -> Result<String> {
        let (len, at) = self.next::<u8>()?;
        Ok(String::from_utf8_lossy(&self.map[at..at + len]).into_owned())
    }

    fn table<T: Pod>(&mut self) -> Result<Table<T>> {
        let (len, at) = self.next::<T>()?;
        Table::mapped(self.map, at, len).context("cache section misaligned")
    }
}

pub fn save(graph: &Graph, path: &Path) -> Result<()> {
    wts_trace::zone!("nav cache save");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = path.with_extension("nav.part");
    {
        let mut w = Counted {
            w: BufWriter::with_capacity(
                1 << 20,
                File::create(&part).with_context(|| part.display().to_string())?,
            ),
            at: 0,
        };
        w.bytes(MAGIC)?;
        w.bytes(&FORMAT_VERSION.to_le_bytes())?;
        w.put(graph.map.as_bytes())?;
        w.put(graph.names.join("\n").as_bytes())?;
        w.put(graph.report.as_bytes())?;
        w.put(&graph.sectors)?;
        w.put(&graph.edges)?;
        w.put(&graph.succ)?;
        w.put(&graph.points)?;
        w.put(&graph.items)?;
        w.put(&graph.looks)?;
        w.put(&graph.cells)?;
        w.put(&graph.segs)?;
        w.put(&graph.alt)?;
        w.put(&graph.curve_len)?;
        w.put(&graph.snap_nodes)?;
        w.put(&graph.edge_snap)?;
        w.put(&graph.exits)?;
        w.w.flush()?;
    }
    std::fs::rename(&part, path).with_context(|| path.display().to_string())
}

/// The cached graph, or a fresh build saved for next time (a new game
/// version or a FORMAT_VERSION bump).
pub fn load_or_build(
    vfs: &wts_formats::vfs::Vfs,
    jobs: &wts_jobs::Jobs,
    path: &Path,
    map: Option<&str>,
) -> Result<Graph> {
    if let Ok(g) = load(path) {
        if map.is_none_or(|m| g.map == m) {
            return Ok(g);
        }
    }
    let g = crate::build::build(vfs, jobs, map)?;
    if let Err(e) = save(&g, path) {
        eprintln!("lane graph not cached: {e:#}");
    }
    // Read back mapped: the arrays become file-backed instead of private heap.
    if let Ok(mapped) = load(path) {
        return Ok(mapped);
    }
    Ok(g)
}

/// The cached graph, its arrays read in place from the mapped file (file-backed memory, not
/// private: docs/process.md 2026-12-08). The file stays open while any array of it is alive.
pub fn load(path: &Path) -> Result<Graph> {
    wts_trace::zone!("nav cache load");
    let file = File::open(path).with_context(|| path.display().to_string())?;
    // SAFETY: the cache is written to a `.part` file and renamed into place, never changed after;
    // a changed file is a new name (the hash of the archives and FORMAT_VERSION).
    let map = Arc::new(unsafe { Mmap::map(&file) }.with_context(|| path.display().to_string())?);
    if map.len() < 12 || &map[..8] != MAGIC || map[8..12] != FORMAT_VERSION.to_le_bytes() {
        bail!(
            "{}: not a wts-nav version {FORMAT_VERSION} file",
            path.display()
        );
    }
    let mut s = Sections { map: &map, at: 12 };
    let map_name = s.text()?;
    let names = s.text()?.split('\n').map(str::to_string).collect();
    let report = s.text()?;
    Ok(Graph {
        map: map_name,
        names,
        report,
        sectors: s.table()?,
        edges: s.table()?,
        succ: s.table()?,
        points: s.table()?,
        items: s.table()?,
        looks: s.table()?,
        cells: s.table()?,
        segs: s.table()?,
        alt: s.table()?,
        curve_len: s.table()?,
        snap_nodes: s.table()?,
        edge_snap: s.table()?,
        exits: s.table()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_then_load_maps_every_array() {
        let dir = std::env::temp_dir().join(format!("wts-nav-cache-{}", std::process::id()));
        let path = dir.join("g.nav");
        let g = Graph {
            map: "m".into(),
            names: vec!["a".into(), "b".into()],
            report: "r".into(),
            succ: vec![1u32, 2, 3].into(),
            points: vec![[1.0f32, 2.0, 3.0]].into(),
            alt: vec![0.5f32; 5].into(),
            snap_nodes: vec![[1.0f64, 2.0, 3.0]].into(),
            edge_snap: vec![[4u32, 5]].into(),
            ..Graph::default()
        };
        save(&g, &path).unwrap();
        let back = load(&path).unwrap();
        assert_eq!(
            (back.map.as_str(), back.names.len(), back.report.as_str()),
            ("m", 2, "r")
        );
        assert!(back.succ.is_mapped() && back.snap_nodes.is_mapped());
        assert_eq!(
            (
                &back.succ[..],
                &back.points[..],
                &back.alt[..],
                &back.snap_nodes[..],
                &back.edge_snap[..]
            ),
            (
                &g.succ[..],
                &g.points[..],
                &g.alt[..],
                &g.snap_nodes[..],
                &g.edge_snap[..]
            )
        );
        drop(back);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A game folder with one fake archive: the cache key stamps only the
    /// archive's name, size and time, so the bytes never matter here.
    fn fake_game(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wts-nav-cache-test-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("base.scs"), b"not a real archive").unwrap();
        dir
    }

    #[test]
    fn two_maps_get_different_cache_files() {
        // The environment is process-wide: other tests change OTS_MOD_SCS.
        let _lock = crate::test_env::lock();
        let game = fake_game("two-maps");
        let amitbsn = path_for(&game, Some("amitbsn")).unwrap();
        let europe = path_for(&game, Some("europe")).unwrap();
        assert_ne!(amitbsn, europe, "each map must get its own cache file");
        // And the same map is stable, so a cache written once is found again.
        assert_eq!(amitbsn, path_for(&game, Some("amitbsn")).unwrap());
    }

    #[test]
    fn map_archives_change_the_cache_key() {
        let game = fake_game("mod-key");
        let mods = std::env::temp_dir().join("wts-nav-cache-test-moddir");
        let _ = std::fs::remove_dir_all(&mods);
        std::fs::create_dir_all(&mods).unwrap();
        let plain = path_for(&game, Some("amitbsn")).unwrap();
        let key = {
            // One process-wide environment: set, ask, restore, ask again.
            let _lock = crate::test_env::lock();
            // SAFETY: test-only, before any thread that reads it is spawned.
            unsafe { std::env::set_var("OTS_MOD_SCS", &mods) };
            let empty = path_for(&game, Some("amitbsn")).unwrap();
            std::fs::write(mods.join("bsn_map.scs"), b"archive bytes").unwrap();
            let one = path_for(&game, Some("amitbsn")).unwrap();
            std::fs::write(mods.join("bsn_map.scs"), b"archive bytes changed").unwrap();
            let grew = path_for(&game, Some("amitbsn")).unwrap();
            // SAFETY: test-only, restoring the environment.
            unsafe { std::env::remove_var("OTS_MOD_SCS") };
            (empty, one, grew)
        };
        let (empty, one, grew) = key;
        assert_eq!(
            empty, plain,
            "an empty mod folder mounts nothing, so it keys like no mod folder at all"
        );
        assert_ne!(one, plain, "a mounted mod archive must change the key");
        assert_ne!(grew, one, "a changed mod archive size must change the key");
    }

    #[test]
    fn save_and_load_round_trip_the_map_name() {
        let dir = std::env::temp_dir().join("wts-nav-cache-test-save");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("graph.nav");
        let g = Graph {
            map: "amitbsn".into(),
            report: "map amitbsn, 772 sectors".into(),
            ..Default::default()
        };
        save(&g, &path).unwrap();
        let back = load(&path).unwrap();
        assert_eq!(back.map, "amitbsn");
        assert_eq!(back.report, g.report);
    }
}

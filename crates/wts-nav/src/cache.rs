//! The graph on disk: the arrays as they are in memory, one after another,
//! in a file named by a hash of the game's archives (name, size and
//! modification time of every `.scs` in the game folder) and this crate's
//! format version. A game update or a DLC changes the hash; old files are
//! left for the owner to clear.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use bytemuck::Pod;

use crate::Graph;

/// Bump when the build's output or the file layout changes.
pub const FORMAT_VERSION: u32 = 10;
const MAGIC: &[u8; 8] = b"WTSNAV\0\0";
const DEFAULT_DIR: &str = "A:/dev/cache/wts-nav";

/// Cache folder: `WTS_NAV_CACHE`, else `A:/dev/cache/wts-nav`.
pub fn dir() -> PathBuf {
    std::env::var_os("WTS_NAV_CACHE").map_or_else(|| PathBuf::from(DEFAULT_DIR), PathBuf::from)
}

/// The cache file for a game folder as it is now.
pub fn path_for(game: &Path) -> Result<PathBuf> {
    let mut stamps: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(game).with_context(|| game.display().to_string())? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "scs") {
            let meta = entry.metadata()?;
            let time = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
            stamps.push(format!("{}:{}:{time}", entry.file_name().to_string_lossy(), meta.len()));
        }
    }
    ensure!(!stamps.is_empty(), "no .scs archives in {}", game.display());
    stamps.sort();
    let mut text = format!("wts-nav {FORMAT_VERSION}\n");
    // A map mod (docs/testmap.md) gets its own graph: its map name and its root file as written.
    if let (Ok(map), Some(dir)) = (std::env::var("OTS_MAP"), std::env::var_os("OTS_MOD")) {
        let mbd = Path::new(&dir).join("map").join(format!("{map}.mbd"));
        let time = std::fs::metadata(&mbd).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        text.push_str(&format!("mod {map} {time}\n"));
    }
    for s in &stamps {
        text.push_str(s);
        text.push('\n');
    }
    Ok(dir().join(format!("{:016x}.nav", xxhash_rust::xxh3::xxh3_64(text.as_bytes()))))
}

fn put<T: Pod>(w: &mut impl Write, data: &[T]) -> Result<()> {
    let bytes: &[u8] = bytemuck::cast_slice(data);
    w.write_all(&(data.len() as u64).to_le_bytes())?;
    w.write_all(bytes)?;
    Ok(())
}

fn get<T: Pod>(r: &mut impl Read) -> Result<Vec<T>> {
    let mut len = [0u8; 8];
    r.read_exact(&mut len)?;
    let len = u64::from_le_bytes(len) as usize;
    ensure!(len < 1 << 31, "section length {len} is not plausible");
    let mut out = vec![T::zeroed(); len];
    r.read_exact(bytemuck::cast_slice_mut(&mut out))?;
    Ok(out)
}

pub fn save(graph: &Graph, path: &Path) -> Result<()> {
    wts_trace::zone!("nav cache save");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = path.with_extension("nav.part");
    {
        let mut w = BufWriter::with_capacity(1 << 20, File::create(&part).with_context(|| part.display().to_string())?);
        w.write_all(MAGIC)?;
        w.write_all(&FORMAT_VERSION.to_le_bytes())?;
        put(&mut w, graph.map.as_bytes())?;
        put(&mut w, graph.names.join("\n").as_bytes())?;
        put(&mut w, graph.report.as_bytes())?;
        put(&mut w, &graph.sectors)?;
        put(&mut w, &graph.edges)?;
        put(&mut w, &graph.succ)?;
        put(&mut w, &graph.points)?;
        put(&mut w, &graph.items)?;
        put(&mut w, &graph.looks)?;
        put(&mut w, &graph.cells)?;
        put(&mut w, &graph.segs)?;
        put(&mut w, &graph.alt)?;
        put(&mut w, &graph.curve_len)?;
        put(&mut w, &graph.snap_nodes)?;
        put(&mut w, &graph.edge_snap)?;
        put(&mut w, &graph.exits)?;
        w.flush()?;
    }
    std::fs::rename(&part, path).with_context(|| path.display().to_string())
}

/// The cached graph, or a fresh build saved for next time (a new game
/// version or a FORMAT_VERSION bump).
pub fn load_or_build(vfs: &wts_formats::vfs::Vfs, jobs: &wts_jobs::Jobs, path: &Path) -> Result<Graph> {
    if let Ok(g) = load(path) {
        return Ok(g);
    }
    let g = crate::build::build(vfs, jobs)?;
    if let Err(e) = save(&g, path) {
        eprintln!("lane graph not cached: {e:#}");
    }
    Ok(g)
}

pub fn load(path: &Path) -> Result<Graph> {
    wts_trace::zone!("nav cache load");
    let mut r = File::open(path).with_context(|| path.display().to_string())?;
    let mut head = [0u8; 12];
    r.read_exact(&mut head)?;
    if &head[..8] != MAGIC || head[8..] != FORMAT_VERSION.to_le_bytes() {
        bail!("{}: not a wts-nav version {FORMAT_VERSION} file", path.display());
    }
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    let map = text(get(&mut r)?);
    let names = text(get(&mut r)?).split('\n').map(str::to_string).collect();
    let report = text(get(&mut r)?);
    Ok(Graph { map, names, report, sectors: get(&mut r)?, edges: get(&mut r)?, succ: get(&mut r)?, points: get(&mut r)?, items: get(&mut r)?, looks: get(&mut r)?, cells: get(&mut r)?, segs: get(&mut r)?, alt: get(&mut r)?, curve_len: get(&mut r)?, snap_nodes: get(&mut r)?, edge_snap: get(&mut r)?, exits: get(&mut r)? })
}

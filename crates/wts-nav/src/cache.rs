//! The graph on disk: the arrays as they are in memory, one after another,
//! in a file named by a hash of the game's archives (name, size and
//! modification time of every `.scs` in the game folder), the map the graph
//! is for, the mod archives (`OTS_MOD_SCS`) and this crate's format version.
//! A game update, a DLC, a mod change or another map changes the hash; old
//! files are left for the owner to clear.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use bytemuck::Pod;

use crate::Graph;

/// Bump when the build's output or the file layout changes.
pub const FORMAT_VERSION: u32 = 3;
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
        let mut w = BufWriter::with_capacity(
            1 << 20,
            File::create(&part).with_context(|| part.display().to_string())?,
        );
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
        w.flush()?;
    }
    std::fs::rename(&part, path).with_context(|| path.display().to_string())
}

pub fn load(path: &Path) -> Result<Graph> {
    wts_trace::zone!("nav cache load");
    let mut r = File::open(path).with_context(|| path.display().to_string())?;
    let mut head = [0u8; 12];
    r.read_exact(&mut head)?;
    if &head[..8] != MAGIC || head[8..] != FORMAT_VERSION.to_le_bytes() {
        bail!(
            "{}: not a wts-nav version {FORMAT_VERSION} file",
            path.display()
        );
    }
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    let map = text(get(&mut r)?);
    let names = text(get(&mut r)?).split('\n').map(str::to_string).collect();
    let report = text(get(&mut r)?);
    Ok(Graph {
        map,
        names,
        report,
        sectors: get(&mut r)?,
        edges: get(&mut r)?,
        succ: get(&mut r)?,
        points: get(&mut r)?,
        items: get(&mut r)?,
        looks: get(&mut r)?,
        cells: get(&mut r)?,
        segs: get(&mut r)?,
        alt: get(&mut r)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

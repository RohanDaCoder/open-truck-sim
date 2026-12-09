//! The game's files as one read-only tree over memory-mapped archives: the
//! game's own HashFS v1 or v2 archives — v1 is the stock format before game
//! 1.50, which the Bus Sim Network base game ships — plus mod archives
//! mounted in front of them (HashFS v1 or v2, or ZIP, the formats ETS2/ATS
//! mods ship in) and loose folders.
//!
//! Format sources (public):
//! - HashFS v2 layout: the doc comment of `rw-hashfs` (Roadwright), which
//!   follows the open readers in sk-zk's TruckLib (`TruckLib.HashFs`, MIT)
//!   and the SCS modding wiki page "Game file system".
//! - HashFS v1 layout (mods before game 1.50): `hashfs1`, sources cited
//!   there.
//! - ZIP mods: `zipmod`, a minimal central-directory reader.
//! - Packed texture entries (image, sample and pixel chunks, GDeflate tiles):
//!   TruckLib's `HashFsV2Reader` and DirectStorage's GDeflate tile stream
//!   description (Microsoft DirectStorage, MIT).
//!
//! Lookup order (which archive wins when several hold one path) follows how
//! the game mounts them: mod archives above everything, then DLC archives
//! over the base ones, so DLC map sectors replace the base copies at state
//! borders. Within each group, later names win. This is an assumption
//! checked only by the pictures so far.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};
use memmap2::Mmap;

use crate::hashfs1::HashFs1;
use crate::texture::{self, Texture};
use crate::zipmod::ZipMod;

const CHUNK_IMAGE: u8 = 0x01;
const CHUNK_SAMPLE: u8 = 0x02;
const CHUNK_PLAIN: u8 = 0x80;
const CHUNK_DIRECTORY: u8 = 0x81;
const CHUNK_MIP0: u8 = 0x82;
const CHUNK_MIP1: u8 = 0x83;
const CHUNK_MIPTAIL: u8 = 0x84;

#[derive(Clone, Copy)]
struct Entry {
    first: u32,
    count: u16,
}

struct Archive {
    name: String,
    map: Mmap,
    salt: u16,
    entries: HashMap<u64, Entry>,
    metadata: Vec<u32>,
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("4"))
}
fn le64(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().expect("8"))
}

fn inflate(raw: &[u8], expected: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(expected);
    // One byte past `expected` is enough to see a stream that is too long; a damaged one cannot fill memory.
    flate2::read::ZlibDecoder::new(raw)
        .take(expected as u64 + 1)
        .read_to_end(&mut out)?;
    ensure!(
        out.len() == expected,
        "inflated {} bytes, expected {expected}",
        out.len()
    );
    Ok(out)
}

/// Where a payload sits in its archive and how it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Payload {
    pub compression: u8,
    pub stored: u32,
    pub size: u32,
    pub offset: u64,
}

impl Archive {
    fn open(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path).with_context(|| path.display().to_string())?;
        // SAFETY: the game's archives are not written while we run.
        let map = unsafe { Mmap::map(&file)? };
        ensure!(
            map.len() >= 0x2c && &map[0..4] == b"SCS#",
            "{}: not a HashFS archive",
            path.display()
        );
        ensure!(
            le16(&map, 4) == 2,
            "{}: HashFS version {} (only 2)",
            path.display(),
            le16(&map, 4)
        );
        let salt = le16(&map, 6);
        let entry_count = le32(&map, 0x0c) as usize;
        let entry_len = le32(&map, 0x10) as usize;
        let words = le32(&map, 0x14) as usize;
        let meta_len = le32(&map, 0x18) as usize;
        // Offsets are u64 in the file: a damaged header must not wrap the range check.
        let span = |at: u64, len: usize| {
            usize::try_from(at)
                .ok()
                .and_then(|at| map.get(at..at.checked_add(len)?))
        };
        let entries_raw = span(le64(&map, 0x1c), entry_len)
            .ok_or_else(|| anyhow!("{}: entry table out of range", path.display()))?;
        let meta_raw = span(le64(&map, 0x24), meta_len)
            .ok_or_else(|| anyhow!("{}: metadata table out of range", path.display()))?;
        // Same cap as `rw-hashfs`: no table is over 256 MiB, so a damaged count cannot ask for gigabytes.
        const MAX_TABLE: usize = (1 << 28) - 1;
        ensure!(
            entry_count <= MAX_TABLE / 16 && words <= MAX_TABLE / 4,
            "{}: table sizes out of range",
            path.display()
        );
        let table = inflate(entries_raw, entry_count * 16)?;
        let meta = inflate(meta_raw, words * 4)?;
        let metadata = meta.chunks_exact(4).map(|c| le32(c, 0)).collect();
        let entries = table
            .chunks_exact(16)
            .map(|e| {
                (
                    le64(e, 0),
                    Entry {
                        first: le32(e, 8),
                        count: le16(e, 12),
                    },
                )
            })
            .collect();
        Ok(Archive {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            map,
            salt,
            entries,
            metadata,
        })
    }

    /// Checks that every stored payload lies inside the file. An archive that
    /// is still being downloaded has valid tables only by luck, and payloads
    /// past its end.
    fn complete(&self) -> Result<()> {
        for e in self.entries.values() {
            for (kind, at) in self.chunks(*e) {
                if kind < CHUNK_PLAIN {
                    continue;
                }
                let p = self.payload(at)?;
                let len = if p.compression == 0 { p.size } else { p.stored };
                ensure!(
                    p.offset + u64::from(len) <= self.map.len() as u64,
                    "incomplete archive: a payload ends at {:#x}, the file is {:#x} bytes",
                    p.offset + u64::from(len),
                    self.map.len()
                );
            }
        }
        Ok(())
    }

    fn hash(&self, path: &str) -> u64 {
        let path = path.trim_matches('/');
        if self.salt == 0 {
            rw_hashfs::city_hash64(path.as_bytes())
        } else {
            rw_hashfs::city_hash64(format!("{}{path}", self.salt).as_bytes())
        }
    }

    fn chunks(&self, e: Entry) -> Vec<(u8, usize)> {
        (0..usize::from(e.count))
            .filter_map(|i| self.metadata.get(e.first as usize + i))
            .map(|&r| ((r >> 24) as u8, (r & 0x00ff_ffff) as usize))
            .collect()
    }

    fn payload(&self, at: usize) -> Result<Payload> {
        ensure!(at + 3 < self.metadata.len(), "metadata index out of range");
        let w0 = self.metadata[at];
        Ok(Payload {
            compression: (w0 >> 28) as u8,
            stored: w0 & 0x0fff_ffff,
            size: self.metadata[at + 1] & 0x0fff_ffff,
            offset: u64::from(self.metadata[at + 3]) * 16,
        })
    }

    fn raw(&self, p: Payload, len: u32) -> Result<&[u8]> {
        let at = p.offset as usize;
        self.map
            .get(at..at + len as usize)
            .ok_or_else(|| anyhow!("{}: payload out of range", self.name))
    }

    /// A texture pixel chunk: GDeflate tiles when the low compression bit is set.
    fn packed(&self, p: Payload) -> Result<Vec<u8>> {
        if p.compression & 1 != 0 {
            texture::gdeflate_stream(self.raw(p, p.stored)?)
        } else {
            Ok(self.raw(p, p.size)?.to_vec())
        }
    }

    fn bytes(&self, p: Payload) -> Result<Vec<u8>> {
        let _load = wts_trace::load::scope("vfs read")
            .values(p.offset, u64::from(p.stored), u64::from(p.size))
            .text(|| self.name.clone());
        match p.compression {
            0 => Ok(self.raw(p, p.size)?.to_vec()),
            1 => inflate(self.raw(p, p.stored)?, p.size as usize),
            k => bail!("compression {k} is not supported"),
        }
    }
}

/// Mount priority of an archive name (higher wins).
fn priority(name: &str) -> i32 {
    let n = name.to_ascii_lowercase();
    if n.starts_with("dlc_") {
        3
    } else if n == "def.scs" || n.starts_with("base_") {
        2
    } else if n == "base.scs" {
        1
    } else {
        0
    }
}

/// One mounted archive: the game's own HashFS v1 or v2 archive, a v1/v2 mod
/// pack or a ZIP-packed mod. All answer the same path queries; v1 and ZIP
/// archives store textures as plain `.tobj` + `.dds` files instead of packed
/// chunks.
enum AnyArchive {
    V2(Archive),
    V1(HashFs1),
    Zip(ZipMod),
}

impl AnyArchive {
    pub fn name(&self) -> &str {
        match self {
            AnyArchive::V2(a) => &a.name,
            AnyArchive::V1(a) => &a.name,
            AnyArchive::Zip(z) => &z.name,
        }
    }

    fn contains(&self, path: &str) -> bool {
        match self {
            AnyArchive::V2(a) => a.entries.contains_key(&a.hash(path)),
            AnyArchive::V1(a) => a.contains(path),
            AnyArchive::Zip(z) => z.contains(path),
        }
    }

    fn read(&self, path: &str) -> Result<Vec<u8>> {
        match self {
            AnyArchive::V2(a) => {
                let e = a
                    .entries
                    .get(&a.hash(path))
                    .copied()
                    .ok_or_else(|| anyhow!("{path}: not found"))?;
                let at = a
                    .chunks(e)
                    .into_iter()
                    .find(|(k, _)| *k == CHUNK_PLAIN || *k == CHUNK_DIRECTORY)
                    .map(|(_, at)| at)
                    .ok_or_else(|| anyhow!("{path}: not a plain file"))?;
                a.bytes(a.payload(at)?).with_context(|| path.to_string())
            }
            AnyArchive::V1(a) => a.read(path),
            AnyArchive::Zip(z) => z.read(path),
        }
    }

    /// Names directly under `dir`: (files, subdirectories).
    fn listing(&self, dir: &str) -> Option<(Vec<String>, Vec<String>)> {
        match self {
            AnyArchive::V2(a) => {
                let e = a.entries.get(&a.hash(dir)).copied()?;
                let at = a
                    .chunks(e)
                    .into_iter()
                    .find(|(k, _)| *k == CHUNK_DIRECTORY)
                    .map(|(_, at)| at)?;
                let data = a.payload(at).and_then(|p| a.bytes(p)).ok()?;
                if data.len() < 4 {
                    return None;
                }
                let count = le32(&data, 0) as usize;
                let lengths = data.get(4..4 + count)?;
                let mut pos = 4 + count;
                let (mut files, mut dirs) = (Vec::new(), Vec::new());
                for &len in lengths {
                    let b = data.get(pos..pos + usize::from(len))?;
                    pos += usize::from(len);
                    let name = String::from_utf8_lossy(b).into_owned();
                    match name.strip_prefix('/') {
                        Some(d) => dirs.push(d.to_string()),
                        None => files.push(name),
                    }
                }
                Some((files, dirs))
            }
            AnyArchive::V1(a) => a.listing(dir),
            AnyArchive::Zip(z) => z.listing(dir),
        }
    }

    fn stamp(&self, path: &str) -> Option<Stamp> {
        match self {
            AnyArchive::V2(a) => {
                let e = a.entries.get(&a.hash(path)).copied()?;
                let mut s = a.name.clone();
                for (kind, at) in a.chunks(e) {
                    if let Ok(p) = a.payload(at) {
                        s += &format!(":{kind:x}@{:x}+{:x}/{:x}", p.offset, p.stored, p.size);
                    }
                }
                Some(Stamp(s))
            }
            AnyArchive::V1(a) => a.stamp(path),
            AnyArchive::Zip(z) => z.stamp(path),
        }
    }

    fn as_v2(&self) -> Option<&Archive> {
        match self {
            AnyArchive::V2(a) => Some(a),
            _ => None,
        }
    }
}

pub struct Vfs {
    /// Archives that could not be mounted: (file name, reason).
    skipped: Vec<(String, String)>,
    /// Loose folders first (mods).
    dirs: Vec<PathBuf>,
    /// Highest priority first.
    archives: Vec<AnyArchive>,
}

/// A stable identity for a file's content, used by the cooker to see which
/// files changed after a game update: the archive it came from plus where and
/// how big it is there (a changed file moves or changes size), or the loose
/// file's length and time.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Stamp(pub String);

impl Vfs {
    /// Opens every `.scs` archive in the game folder — HashFS v1 (the stock
    /// format before game 1.50) or v2 (since 1.50) — then mounts mod
    /// archives from `OTS_MOD_SCS` (path list; a folder is scanned for
    /// `.scs` files, a file is mounted as one archive) in front of them.
    pub fn open(game: &Path) -> Result<Self> {
        wts_trace::zone!("vfs open");
        let mut paths: Vec<PathBuf> = std::fs::read_dir(game)
            .with_context(|| game.display().to_string())?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "scs"))
            .collect();
        paths.sort();
        let mut stock = Vec::new();
        let mut skipped = Vec::new();
        for p in &paths {
            match open_hashfs(p) {
                Ok(a) => stock.push(a),
                // Files that are not HashFS at all, and archives still being
                // downloaded, are skipped and named.
                Err(e) => {
                    eprintln!("skipping {}: {e:#}", p.display());
                    skipped.push((
                        p.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        format!("{e:#}"),
                    ));
                }
            }
        }
        ensure!(
            !stock.is_empty(),
            "no HashFS archives in {}",
            game.display()
        );
        // Stable sort: equal priority keeps name order; reverse so later names win.
        stock.reverse();
        stock.sort_by_key(|a| -priority(a.name()));
        // Mod archives (HashFS v1 or v2, ZIP) from OTS_MOD_SCS sit in front of
        // the game's own: a mod overrides everything, as in the game.
        let mut mod_paths: Vec<PathBuf> = Vec::new();
        if let Some(list) = std::env::var_os("OTS_MOD_SCS") {
            for entry in std::env::split_paths(&list) {
                collect_mod_archives(&entry, &mut mod_paths);
            }
        }
        let mut mods = open_mod_archives(&mod_paths, &mut skipped);
        // Later mod archives win, and `find` takes the first match.
        mods.reverse();
        mods.extend(stock);
        // A map mod folder (`ots --map-mod DIR`, docs/testmap.md) sits in front of the archives.
        let dirs = std::env::var_os("OTS_MOD")
            .map(|d| vec![PathBuf::from(d)])
            .unwrap_or_default();
        Ok(Vfs {
            skipped,
            dirs,
            archives: mods,
        })
    }

    /// One archive on its own (a mod's `.scs`).
    pub fn open_archive(path: &Path) -> Result<Self> {
        let archive = open_hashfs(path)?;
        Ok(Vfs {
            skipped: Vec::new(),
            dirs: Vec::new(),
            archives: vec![archive],
        })
    }

    /// Puts a loose folder (a mod) in front of the archives.
    pub fn mount_dir(&mut self, dir: &Path) {
        self.dirs.insert(0, dir.to_path_buf());
    }

    /// Mounts mod archives (`.scs` files, or folders of them) in front of
    /// everything, in the same order `OTS_MOD_SCS` uses: later paths win.
    pub fn mount_mods(&mut self, paths: &[PathBuf]) {
        let mut opened = open_mod_archives(paths, &mut self.skipped);
        opened.reverse();
        for a in opened {
            self.archives.insert(0, a);
        }
    }

    /// Archives in the game folder or mod list that were not mounted, with
    /// the reason (unknown format, not a HashFS or ZIP archive, or cut
    /// short: a download in progress).
    pub fn skipped_archives(&self) -> &[(String, String)] {
        &self.skipped
    }

    /// The archive a path is read from (`(loose)` for a mounted folder).
    pub fn archive_of(&self, path: &str) -> Option<&str> {
        if self.loose(path).is_some() {
            return Some("(loose)");
        }
        self.find(path).map(|a| a.name())
    }

    pub fn archive_names(&self) -> Vec<&str> {
        self.archives.iter().map(|a| a.name()).collect()
    }

    fn find(&self, path: &str) -> Option<&AnyArchive> {
        self.archives.iter().find(|a| a.contains(path))
    }

    fn loose(&self, path: &str) -> Option<PathBuf> {
        let rel = path.trim_matches('/');
        self.dirs.iter().map(|d| d.join(rel)).find(|p| p.is_file())
    }

    pub fn contains(&self, path: &str) -> bool {
        self.loose(path).is_some() || self.find(path).is_some()
    }

    /// See [`Stamp`]. None when the path is not found.
    pub fn stamp(&self, path: &str) -> Option<Stamp> {
        if let Some(p) = self.loose(path) {
            let m = std::fs::metadata(&p).ok()?;
            let t = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            return Some(Stamp(format!("loose:{}:{}", m.len(), t)));
        }
        self.find(path).and_then(|a| a.stamp(path))
    }

    /// A plain file.
    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        if let Some(p) = self.loose(path) {
            return Ok(std::fs::read(p)?);
        }
        let a = self
            .find(path)
            .ok_or_else(|| anyhow!("{path}: not found"))?;
        a.read(path)
    }

    /// Names directly under `dir` (files, and subfolders without the leading
    /// slash), merged over all archives and loose folders.
    pub fn list(&self, dir: &str) -> (Vec<String>, Vec<String>) {
        let mut files = std::collections::BTreeSet::new();
        let mut dirs = std::collections::BTreeSet::new();
        for a in &self.archives {
            if let Some((a_files, a_dirs)) = a.listing(dir) {
                files.extend(a_files);
                dirs.extend(a_dirs);
            }
        }
        for d in &self.dirs {
            if let Ok(rd) = std::fs::read_dir(d.join(dir.trim_matches('/'))) {
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().into_owned();
                    if e.path().is_dir() {
                        dirs.insert(n);
                    } else {
                        files.insert(n);
                    }
                }
            }
        }
        (files.into_iter().collect(), dirs.into_iter().collect())
    }

    /// The texture a `.tobj` path stands for: a loose `.tobj` + `.dds`, or a
    /// packed archive entry. Top mips are skipped while the long side is over
    /// `max`, and split entries only decode the chunks needed. HashFS v1
    /// archives (pre-1.50 games and mods) and ZIP mods store `.tobj` + `.dds`
    /// as plain files and take the loose-file path.
    pub fn texture(&self, tobj: &str, max: u32) -> Result<Texture> {
        let from_dds = |b: &[u8]| -> Result<Texture> {
            let (dds, repeat) = texture::loose_tobj(b)?;
            let mut t = texture::dds(&self.read(&dds).with_context(|| dds.clone())?)?;
            t.repeat = repeat;
            t.cap(max);
            Ok(t)
        };
        if self.loose(tobj).is_some() {
            return from_dds(&self.read(tobj)?);
        }
        let a = self
            .find(tobj)
            .ok_or_else(|| anyhow!("{tobj}: not found"))?;
        let Some(v2) = a.as_v2() else {
            return from_dds(&self.read(tobj)?);
        };
        let e = v2
            .entries
            .get(&v2.hash(tobj))
            .copied()
            .ok_or_else(|| anyhow!("{tobj}: not found"))?;
        let a = v2;
        let chunks = a.chunks(e);
        let at = |kind: u8| chunks.iter().find(|(k, _)| *k == kind).map(|(_, at)| *at);
        let Some(image) = at(CHUNK_IMAGE) else {
            return from_dds(&self.read(tobj)?);
        };
        ensure!(
            image + 1 < a.metadata.len(),
            "{tobj}: image chunk out of range"
        );
        let meta = texture::ImageMeta::parse(a.metadata[image], a.metadata[image + 1]);
        let repeat = at(CHUNK_SAMPLE)
            .and_then(|s| a.metadata.get(s))
            .map(|&w| texture::sample_repeat(w))
            .unwrap_or([true, true]);
        let mut skip = 0;
        while skip + 1 < meta.mips && (meta.width.max(meta.height) >> skip) > max {
            skip += 1;
        }
        let (blob, first) = if at(CHUNK_MIP0).is_some() {
            let (kind, first) = match skip {
                0 => (CHUNK_MIP0, 0),
                1 => (CHUNK_MIP1, 1),
                _ => (CHUNK_MIPTAIL, 2),
            };
            let p = a.payload(at(kind).ok_or_else(|| anyhow!("{tobj}: no chunk {kind:#x}"))?)?;
            let mut blob = a.packed(p)?;
            for k in [CHUNK_MIP1, CHUNK_MIPTAIL] {
                if k > kind {
                    if let Some(c) = at(k) {
                        let pad = blob.len().next_multiple_of(meta.image_align);
                        blob.resize(pad, 0);
                        blob.extend(a.packed(a.payload(c)?)?);
                    }
                }
            }
            (blob, first)
        } else {
            let c = at(CHUNK_MIPTAIL)
                .or(at(CHUNK_PLAIN))
                .ok_or_else(|| anyhow!("{tobj}: no pixel chunk"))?;
            (a.packed(a.payload(c)?)?, 0)
        };
        let (format, srgb, mips, rg16) = texture::unpack_levels(&meta, &blob, first)?;
        let mut t = Texture {
            width: (meta.width >> first).max(1),
            height: (meta.height >> first).max(1),
            format,
            srgb,
            mips,
            repeat,
            rg16,
        };
        t.cap(max);
        Ok(t)
    }

    /// A packed cube texture (six faces) of the archives: the size, format, sRGB flag and, per face,
    /// the tight mip chain (top first). Face-major layout, each (face, mip) aligned as in a DDS array.
    pub fn cube(&self, tobj: &str) -> Result<texture::CubeTexture> {
        let found = self
            .find(tobj)
            .ok_or_else(|| anyhow!("{tobj}: not found"))?;
        // Packed cube textures are a HashFS v2 entry layout; v1 and ZIP mods
        // hold plain files, which have no cube form here.
        let Some(a) = found.as_v2() else {
            bail!("{tobj}: not a packed v2 texture");
        };
        let e = a
            .entries
            .get(&a.hash(tobj))
            .copied()
            .ok_or_else(|| anyhow!("{tobj}: not found"))?;
        let chunks = a.chunks(e);
        let at = |kind: u8| chunks.iter().find(|(k, _)| *k == kind).map(|(_, at)| *at);
        let image = at(CHUNK_IMAGE).ok_or_else(|| anyhow!("{tobj}: not a packed texture"))?;
        ensure!(
            image + 1 < a.metadata.len(),
            "{tobj}: image chunk out of range"
        );
        let meta = texture::ImageMeta::parse(a.metadata[image], a.metadata[image + 1]);
        let skip = 0u32;
        let (blob, first) = if at(CHUNK_MIP0).is_some() {
            let (kind, first) = match skip {
                0 => (CHUNK_MIP0, 0),
                1 => (CHUNK_MIP1, 1),
                _ => (CHUNK_MIPTAIL, 2),
            };
            let p = a.payload(at(kind).ok_or_else(|| anyhow!("{tobj}: no chunk {kind:#x}"))?)?;
            let mut blob = a.packed(p)?;
            for k in [CHUNK_MIP1, CHUNK_MIPTAIL] {
                if k > kind {
                    if let Some(c) = at(k) {
                        let pad = blob.len().next_multiple_of(meta.image_align);
                        blob.resize(pad, 0);
                        blob.extend(a.packed(a.payload(c)?)?);
                    }
                }
            }
            (blob, first)
        } else {
            let c = at(CHUNK_MIPTAIL)
                .or(at(CHUNK_PLAIN))
                .ok_or_else(|| anyhow!("{tobj}: no pixel chunk"))?;
            (a.packed(a.payload(c)?)?, 0)
        };
        ensure!(meta.faces == 6, "{tobj}: not a cube texture");
        texture::unpack_cube(&meta, &blob, first)
    }
}

/// Adds `path` (one archive file, or a folder of them) to `out`. A folder is
/// scanned for `.scs` files in name order.
fn collect_mod_archives(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let mut files: Vec<PathBuf> = match std::fs::read_dir(path) {
            Ok(rd) => rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "scs"))
                .collect(),
            Err(_) => return,
        };
        files.sort();
        out.extend(files);
    } else if path.is_file() {
        out.push(path.to_path_buf());
    }
}

/// Opens each path as the archive its magic bytes say it is: HashFS v1, v2 or
/// ZIP. Failures are named in `skipped`, not fatal: one bad mod does not
/// block the rest.
fn open_mod_archives(paths: &[PathBuf], skipped: &mut Vec<(String, String)>) -> Vec<AnyArchive> {
    let mut out = Vec::new();
    for p in paths {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match open_one_mod(p) {
            Ok((a, notes)) => {
                out.push(a);
                skipped.extend(notes);
            }
            Err(e) => {
                eprintln!("skipping {}: {e:#}", p.display());
                skipped.push((name, format!("{e:#}")));
            }
        }
    }
    out
}

/// Opens one `.scs` file as the HashFS version its header says, with the
/// download-truncation check: v1 (the game's own archives before 1.50 and
/// the mod packs of that era) or v2 (the game since 1.50).
fn open_hashfs(p: &Path) -> Result<AnyArchive> {
    let mut file = std::fs::File::open(p).with_context(|| p.display().to_string())?;
    let mut head = [0u8; 6];
    file.read_exact(&mut head)
        .with_context(|| p.display().to_string())?;
    ensure!(
        &head[0..4] == b"SCS#",
        "{}: not a HashFS archive (no SCS# magic)",
        p.display()
    );
    open_hashfs_version(p, le16(&head, 4))
}

/// Opens `p` as the given HashFS version. Both readers check that every
/// payload lies inside the file, so an archive that is still being
/// downloaded is never mounted half-read.
fn open_hashfs_version(p: &Path, version: u16) -> Result<AnyArchive> {
    match version {
        1 => HashFs1::open(p)
            .and_then(|a| a.complete().map(|()| a))
            .map(AnyArchive::V1),
        2 => Archive::open(p)
            .and_then(|a| a.complete().map(|()| a))
            .map(AnyArchive::V2),
        v => bail!("{}: HashFS version {v} (only 1 and 2)", p.display()),
    }
}

fn open_one_mod(p: &Path) -> Result<(AnyArchive, Vec<(String, String)>)> {
    let mut file = std::fs::File::open(p).with_context(|| p.display().to_string())?;
    let mut head = [0u8; 6];
    file.read_exact(&mut head)
        .with_context(|| p.display().to_string())?;
    if &head[0..4] == b"SCS#" {
        Ok((open_hashfs_version(p, le16(&head, 4))?, Vec::new()))
    } else if &head[0..2] == b"PK" {
        let z = ZipMod::open(p)?;
        z.complete()?;
        let notes = z
            .skipped
            .iter()
            .map(|(entry, reason)| (format!("{}:{entry}", z.name), reason.clone()))
            .collect();
        Ok((AnyArchive::Zip(z), notes))
    } else {
        bail!("{}: not an archive (no SCS# or ZIP magic)", p.display());
    }
}

/// Synthetic HashFS v1 archive writer shared by this crate's tests.
#[cfg(test)]
pub(crate) mod test_util {
    use std::io::Write;
    use std::path::{Path, PathBuf};

    fn archive(name: &str, edit: impl FnOnce(&mut Vec<u8>)) -> PathBuf {
        let mut b = vec![0u8; 0x2c];
        b[0..4].copy_from_slice(b"SCS#");
        b[4..6].copy_from_slice(&2u16.to_le_bytes());
        b[8..12].copy_from_slice(b"CITY");
        edit(&mut b);
        let p = std::env::temp_dir().join(format!("wts-vfs-{}-{name}.scs", std::process::id()));
        std::fs::write(&p, &b).unwrap();
        p
    }

    /// A table offset near `u64::MAX` must be an error (a skipped archive), not a slice panic.
    #[test]
    fn table_offset_overflow_is_an_error() {
        let p = archive("offset", |b| {
            b[0x10..0x14].copy_from_slice(&1u32.to_le_bytes());
            b[0x1c..0x24].copy_from_slice(&u64::MAX.to_le_bytes());
        });
        let r = std::panic::catch_unwind(|| Archive::open(&p).is_err());
        std::fs::remove_file(&p).ok();
        assert_eq!(r.ok(), Some(true));
    }

    /// An entry count no archive could hold is an error, not a giant allocation.
    #[test]
    fn huge_entry_count_is_an_error() {
        let p = archive("count", |b| {
            b[0x0c..0x10].copy_from_slice(&u32::MAX.to_le_bytes());
            b[0x14..0x18].copy_from_slice(&u32::MAX.to_le_bytes());
        });
        let r = Archive::open(&p).is_err();
        std::fs::remove_file(&p).ok();
        assert!(r);
    }

    #[test]
    fn mod_folder_scans_scs_files_in_name_order() {
        let dir = std::env::temp_dir().join(format!("vfs_mods_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("b.scs"), b"PK\x05\x06" as &[u8]).unwrap(); // zip EOCD-less, still collected
        std::fs::write(dir.join("a.scs"), b"whatever").unwrap();
        std::fs::write(dir.join("not.txt"), b"ignored").unwrap();
        let mut out = Vec::new();
        collect_mod_archives(&dir, &mut out);
        let names: Vec<&str> = out
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, ["a.scs", "b.scs"]);
        let mut single = Vec::new();
        collect_mod_archives(&dir.join("a.scs"), &mut single);
        assert_eq!(single.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unknown_magic_is_rejected_with_a_reason() {
        let dir = std::env::temp_dir().join(format!("vfs_badmod_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("garbage.scs");
        std::fs::write(&p, b"not an archive at all").unwrap();
        let mut skipped = Vec::new();
        let opened = open_mod_archives(&[p], &mut skipped);
        assert!(opened.is_empty());
        assert_eq!(skipped.len(), 1);
        assert!(skipped[0].1.contains("no SCS# or ZIP magic"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Writes one synthetic HashFS v1 archive, the layout `hashfs1` documents:
    /// `(path, directory, zlib, payload)` entries, where a directory's payload
    /// is the text listing of the names below it.
    pub(crate) fn write_v1(
        dir: &Path,
        name: &str,
        salt: u16,
        entries: &[(&str, bool, bool, &[u8])],
    ) -> PathBuf {
        let table_at = 0x1000usize;
        let hash = |p: &str| {
            if salt == 0 {
                rw_hashfs::city_hash64(p.as_bytes())
            } else {
                rw_hashfs::city_hash64(format!("{}{}", salt, p).as_bytes())
            }
        };
        let zlib = |data: &[u8]| {
            let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(data).unwrap();
            e.finish().unwrap()
        };
        let mut out = vec![0u8; table_at + entries.len() * 32];
        out[0..4].copy_from_slice(b"SCS#");
        out[4..6].copy_from_slice(&1u16.to_le_bytes());
        out[6..8].copy_from_slice(&salt.to_le_bytes());
        out[8..12].copy_from_slice(b"CITY");
        out[12..16].copy_from_slice(&(entries.len() as u32).to_le_bytes());
        out[16..20].copy_from_slice(&(table_at as u32).to_le_bytes());
        let mut cursor = table_at as u64 + entries.len() as u64 * 32;
        for (i, (path, is_dir, is_zlib, data)) in entries.iter().enumerate() {
            let stored = if *is_zlib { zlib(data) } else { data.to_vec() };
            // Flag bits as `hashfs1` reads them: 1 = directory, 2 = zlib.
            let flags = *is_dir as u32 | if *is_zlib { 2 } else { 0 };
            let head = table_at + i * 32;
            out[head..head + 8].copy_from_slice(&hash(path).to_le_bytes());
            out[head + 8..head + 16].copy_from_slice(&cursor.to_le_bytes());
            out[head + 16..head + 20].copy_from_slice(&flags.to_le_bytes());
            out[head + 20..head + 24].copy_from_slice(&0u32.to_le_bytes()); // crc, unused by the reader
            out[head + 24..head + 28].copy_from_slice(&(data.len() as u32).to_le_bytes());
            out[head + 28..head + 32].copy_from_slice(&(stored.len() as u32).to_le_bytes());
            out.extend_from_slice(&stored);
            cursor += stored.len() as u64;
        }
        let path = dir.join(name);
        std::fs::write(&path, out).unwrap();
        path
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::write_v1;
    use super::*;

    #[test]
    fn mod_folder_scans_scs_files_in_name_order() {
        let dir = std::env::temp_dir().join(format!("vfs_mods_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("b.scs"), b"PK\x05\x06" as &[u8]).unwrap(); // zip EOCD-less, still collected
        std::fs::write(dir.join("a.scs"), b"whatever").unwrap();
        std::fs::write(dir.join("not.txt"), b"ignored").unwrap();
        let mut out = Vec::new();
        collect_mod_archives(&dir, &mut out);
        let names: Vec<&str> = out
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, ["a.scs", "b.scs"]);
        let mut single = Vec::new();
        collect_mod_archives(&dir.join("a.scs"), &mut single);
        assert_eq!(single.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unknown_magic_is_rejected_with_a_reason() {
        let dir = std::env::temp_dir().join(format!("vfs_badmod_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("garbage.scs");
        std::fs::write(&p, b"not an archive at all").unwrap();
        let mut skipped = Vec::new();
        let opened = open_mod_archives(&[p], &mut skipped);
        assert!(opened.is_empty());
        assert_eq!(skipped.len(), 1);
        assert!(skipped[0].1.contains("no SCS# or ZIP magic"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn game_folder_mounts_v1_archives() {
        let dir = std::env::temp_dir().join(format!("vfs_game_v1_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_v1(
            &dir,
            "base.scs",
            0,
            &[
                ("", true, true, b"*sub\nhello.txt\n".as_slice()),
                ("sub", true, true, b"plain.txt\n".as_slice()),
                ("hello.txt", false, false, b"from base".as_slice()),
                ("sub/plain.txt", false, true, b"SiiNunit {}".as_slice()),
            ],
        );
        // A salted DLC archive: it must outrank base.scs for shared paths.
        write_v1(
            &dir,
            "dlc_x.scs",
            64001,
            &[("hello.txt", false, false, b"from dlc".as_slice())],
        );
        std::fs::write(dir.join("garbage.scs"), b"not an archive at all").unwrap();
        let vfs = Vfs::open(&dir).unwrap();
        assert_eq!(vfs.read("hello.txt").unwrap(), b"from dlc");
        assert_eq!(vfs.read("sub/plain.txt").unwrap(), b"SiiNunit {}");
        assert_eq!(vfs.archive_of("hello.txt"), Some("dlc_x.scs"));
        let (files, dirs) = vfs.list("");
        assert!(files.contains(&"hello.txt".to_string()));
        assert!(dirs.contains(&"sub".to_string()));
        assert!(vfs.stamp("hello.txt").is_some());
        let skipped = vfs.skipped_archives();
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].0, "garbage.scs");
        assert!(skipped[0].1.contains("no SCS# magic"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn game_folder_without_archives_is_an_error() {
        let dir = std::env::temp_dir().join(format!("vfs_game_none_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("junk.scs"), b"not a hashfs archive").unwrap();
        let err = match Vfs::open(&dir) {
            Ok(_) => panic!("a folder without HashFS archives must not open"),
            Err(e) => e,
        };
        assert!(format!("{err:#}").contains("no HashFS archives"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

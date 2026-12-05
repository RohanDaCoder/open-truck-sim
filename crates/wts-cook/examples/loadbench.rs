//! Measures what the cooked cache costs on disk and on the way to the GPU.
//!
//! ```text
//! loadbench classes [--cache DIR]                 bytes by class, from the index
//! loadbench read    [--cache DIR] [--n 500]       N textures + N meshes through the wts-jobs read backend
//! loadbench codecs  [--cache DIR] [--n 500]       the same sample under each candidate codec
//! loadbench texerr  [--cache DIR] [--game DIR]    error of every texture the cooker encodes, against its source
//! loadbench sector  [--cache DIR] [--game DIR] [--list-cache DIR]
//!                                                 read + decode of all the gate route's first sector names

//! ```
//!
//! The sample is fixed: unique blobs of a kind in index order (sorted by path
//! hash), every (count / N)th one. Reads are unbuffered, so the OS file cache
//! plays no part and a second run reads the disk again.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use wts_cook::blob::{MaterialView, MeshView, TextureView};
use wts_cook::codec;
use wts_cook::store::{self, CODEC_MESH, CODEC_RAW, CODEC_ZSTD, Decoder, IndexEntry, KIND_MATERIAL, KIND_MESH, KIND_TEXTURE, STATUS_OK, Store};
use wts_formats::texture::Format;
use wts_formats::vfs::Vfs;
use wts_jobs::io::{FileHandle, Io, IoBuf, ReadDone, ReadRange};
use wts_jobs::{Jobs, Priority};

const MIB: f64 = (1u64 << 20) as f64;

fn take(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}

fn unique(store: &Store, kind: u8) -> Vec<IndexEntry> {
    let mut seen = HashSet::new();
    store.entries().iter().filter(|e| e.kind == kind && e.status == STATUS_OK && seen.insert(e.key)).copied().collect()
}

fn sample(store: &Store, kind: u8, n: usize) -> Vec<IndexEntry> {
    let all = unique(store, kind);
    let n = n.min(all.len());
    (0..n).map(|i| all[i * all.len() / n]).collect()
}

fn format_name(c: u8) -> String {
    if c == wts_cook::all::AUX_RG16 {
        return "Rg16".into();
    }

    Format::from_code(u32::from(c)).map_or_else(|| format!("code {c}"), |f| format!("{f:?}"))
}

fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| if e.path().is_dir() { dir_size(&e.path()) } else { e.metadata().map_or(0, |m| m.len()) }).sum()).unwrap_or(0)
}

// ---------------------------------------------------------------- classes

fn classes(cache: &Path) -> Result<()> {
    let store = Store::open_layout(&store::index_path(cache))?;
    let mut rows: BTreeMap<String, (usize, u64, u64)> = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut dec = Decoder::new()?;
    let mut plain = Vec::new();
    for e in store.entries().iter().filter(|e| e.status == STATUS_OK) {
        if !seen.insert(e.key) {
            continue;
        }
        let class = match e.kind {
            KIND_MESH => "meshes".to_string(),
            KIND_MATERIAL => "materials".to_string(),
            _ => format!("textures {} {} -> {}", format_name(e.aux[0] & 15), if e.aux[0] & 16 != 0 { "sRGB" } else { "linear" }, format_name(e.aux[1])),
        };
        let r = rows.entry(class).or_default();
        r.0 += 1;
        r.1 += u64::from(e.raw_len);
        r.2 += u64::from(e.stored_len);
        if e.kind == KIND_TEXTURE && !Format::from_code(u32::from(e.aux[0] & 15)).is_some_and(Format::is_bc) {
            if let Some(v) = store.blob(e, &mut dec).ok().and_then(TextureView::new) {
                let full = 32 - v.header.width.max(v.header.height).leading_zeros();
                plain.push(format!("  {:>5} x {:<5} mips {:>2} of {:>2}  {}", v.header.width, v.header.height, v.header.mip_count, full, store.path(e)));
            }
        }
    }
    println!("| Class | Blobs | Ready bytes (GiB) | On disk (GiB) | Ratio |");
    println!("|---|---|---|---|---|");
    let (mut n, mut raw, mut stored) = (0, 0u64, 0u64);
    for (class, (c, r, s)) in &rows {
        println!("| {class} | {c} | {:.3} | {:.3} | {:.2} |", *r as f64 / MIB / 1024.0, *s as f64 / MIB / 1024.0, *r as f64 / *s as f64);
        n += c;
        raw += r;
        stored += s;
    }
    let disk = dir_size(cache);
    println!("| other (index, report, pack padding) | | | {:.3} | |", (disk - stored) as f64 / MIB / 1024.0);
    println!("| total | {n} | {:.3} | {:.3} | {:.2} |", raw as f64 / MIB / 1024.0, disk as f64 / MIB / 1024.0, raw as f64 / disk as f64);
    println!("\ntextures cooked from an uncompressed source ({}):", plain.len());
    for p in &plain {
        println!("{p}");
    }
    Ok(())
}

// ---------------------------------------------------------------- read

thread_local! {
    static DEC: RefCell<Decoder> = RefCell::new(Decoder::new().expect("zstd context"));
}

/// One blob as a 4 KiB-aligned read.
#[derive(Clone, Copy)]
struct Item {
    e: IndexEntry,
    start: u64,
    len: usize,
    skip: usize,
}

fn items(entries: &[IndexEntry]) -> Arc<Vec<Item>> {
    Arc::new(
        entries
            .iter()
            .map(|e| {
                let start = e.offset / 4096 * 4096;
                let skip = (e.offset - start) as usize;
                Item { e: *e, start, len: (skip + e.stored_len as usize).next_multiple_of(4096), skip }
            })
            .collect(),
    )
}

/// Decodes one blob out of its read buffer; returns the ready bytes.
fn decode(it: &Item, buf: &[u8]) -> usize {
    let stored = &buf[it.skip..it.skip + it.e.stored_len as usize];
    if it.e.codec == CODEC_RAW {
        black_box(stored);
        return stored.len();
    }
    DEC.with(|d| {
        let mut d = d.borrow_mut();
        let out = d.decode(it.e.codec, stored, it.e.raw_len as usize).expect("decode");
        black_box(out.as_ptr());
        out.len()
    })
}

struct Bench {
    jobs: Jobs,
    io: Io,
    files: Vec<FileHandle>,
}

impl Bench {
    fn new(cache: &Path, store: &Store) -> Result<Self> {
        let jobs = Jobs::new(0);
        let io = Io::new(&jobs, 8);
        let files = (0..store.header().pack_count).map(|p| io.open_unbuffered(&store::pack_path(cache, p as u16)).map_err(Into::into)).collect::<Result<Vec<_>>>()?;
        Ok(Bench { jobs, io, files })
    }

    /// Reads every item; with `and_decode` each follow-up job also decodes.
    /// Returns the wall time and the buffers in item order.
    fn read(&self, items: &Arc<Vec<Item>>, and_decode: bool) -> (Duration, Vec<IoBuf>) {
        let (tx, rx) = mpsc::channel::<(usize, IoBuf)>();
        // Buffers are made before the clock starts: a loader reuses its own.
        let mut by_pack: BTreeMap<u16, (Vec<usize>, Vec<ReadRange>)> = BTreeMap::new();
        for (i, it) in items.iter().enumerate() {
            let p = by_pack.entry(it.e.pack).or_default();
            p.0.push(i);
            p.1.push(ReadRange { offset: it.start, len: it.len, buf: IoBuf::new(it.len) });
        }
        let start = Instant::now();
        for (pack, (ids, ranges)) in by_pack {
            let (tx, items, ids) = (tx.clone(), items.clone(), Arc::new(ids));
            self.io.read_many_then(&self.files[usize::from(pack)], ranges, Priority::Streaming, "bench read", move |i, done: ReadDone| {
                let it = &items[ids[i]];
                let n = done.result.expect("read");
                assert!(n >= it.skip + it.e.stored_len as usize, "short read");
                if and_decode {
                    decode(it, done.buf.as_slice());
                }
                let _ = tx.send((ids[i], done.buf));
            });
        }
        drop(tx);
        let mut bufs: Vec<Option<IoBuf>> = (0..items.len()).map(|_| None).collect();
        for (i, b) in rx {
            bufs[i] = Some(b);
        }
        (start.elapsed(), bufs.into_iter().map(|b| b.expect("every read came back")).collect())
    }

    /// Decodes buffers already in memory on the job threads; wall time.
    fn decode_all(&self, items: &Arc<Vec<Item>>, bufs: &Arc<Vec<IoBuf>>) -> Duration {
        let (tx, rx) = mpsc::channel::<()>();
        let start = Instant::now();
        for i in 0..items.len() {
            let (tx, items, bufs) = (tx.clone(), items.clone(), bufs.clone());
            self.jobs.spawn_at(Priority::Streaming, "bench decode", move || {
                decode(&items[i], bufs[i].as_slice());
                let _ = tx.send(());
            });
        }
        drop(tx);
        rx.iter().count();
        start.elapsed()
    }

    fn row(&self, name: &str, entries: &[IndexEntry]) {
        let items = items(entries);
        let stored: u64 = entries.iter().map(|e| u64::from(e.stored_len)).sum();
        let ready: u64 = entries.iter().map(|e| u64::from(e.raw_len)).sum();
        let read_bytes: usize = items.iter().map(|i| i.len).sum();
        // Other work on the PC moves single timings by several times, so
        // every figure is the median of REPEATS passes.
        const REPEATS: usize = 7;
        let median = |mut v: Vec<Duration>| {
            v.sort();
            v[v.len() / 2]
        };
        let (mut pipes, mut reads, mut decs, mut ones) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for _ in 0..REPEATS {
            pipes.push(self.read(&items, true).0);
            let (read, bufs) = self.read(&items, false);
            reads.push(read);
            let bufs = Arc::new(bufs);
            decs.push(self.decode_all(&items, &bufs));
            let one = Instant::now();
            for (it, b) in items.iter().zip(bufs.iter()) {
                decode(it, b.as_slice());
            }
            ones.push(one.elapsed());
        }
        let (pipe, read, dec, one) = (median(pipes), median(reads), median(decs), median(ones));
        let (s, r) = (stored as f64 / MIB, ready as f64 / MIB);
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        println!(
            "| {name} | {} | {s:.1} | {r:.1} | {:.1} | {:.0} | {:.1} | {:.0} | {:.0} | {:.1} | {:.0} |",
            entries.len(),
            ms(read),
            read_bytes as f64 / MIB / read.as_secs_f64(),
            ms(dec),
            r / dec.as_secs_f64(),
            r / one.as_secs_f64(),
            ms(pipe),
            r / pipe.as_secs_f64()
        );
    }
}

const READ_HEAD: &str = "| Set | Blobs | On disk MiB | Ready MiB | Read ms | Read MiB/s (disk) | Decode ms (job threads) | Decode MiB/s ready (job threads) | Decode MiB/s ready (1 thread) | Read+decode ms | Ready for upload MiB/s |\n|---|---|---|---|---|---|---|---|---|---|---|";

fn read(cache: &Path, n: usize) -> Result<()> {
    let store = Store::open_layout(&store::index_path(cache))?;
    let b = Bench::new(cache, &store)?;
    println!("read backend: {}, {} job threads", b.io.backend_name(), std::thread::available_parallelism().map_or(0, |n| n.get()) - 1);
    println!("{READ_HEAD}");
    b.row("textures", &sample(&store, KIND_TEXTURE, n));
    b.row("meshes", &sample(&store, KIND_MESH, n));
    Ok(())
}

// ---------------------------------------------------------------- codecs

#[derive(Clone, Copy, Debug)]
enum Codec {
    Zstd(i32),
    Lz4,
    Gdeflate(u8),
    MeshZstd(i32),
    /// Mesh filter with a section mask (see `codec::mesh_pack_with`).
    MeshMask(u32, i32),
}

enum Packed {
    Bytes(Vec<u8>),
    Tiles(gdeflate::OwnedCompressionResult),
}

impl Packed {
    fn len(&self) -> usize {
        match self {
            Packed::Bytes(b) => b.len(),
            // DirectStorage stream framing: 8 bytes, then 4 per tile.
            Packed::Tiles(t) => 8 + 4 * t.tiles.len() + t.bytes.len() - 64,
        }
    }
}

struct Scratch {
    out: Vec<u128>,
    gd: *mut gdeflate::sys::libdeflate_gdeflate_decompressor,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::new(Scratch { out: Vec::new(), gd: unsafe { gdeflate::sys::libdeflate_alloc_gdeflate_decompressor() } });
}

impl Codec {
    fn name(self) -> String {
        match self {
            Codec::Zstd(l) => format!("zstd {l}"),
            Codec::Lz4 => "LZ4".into(),
            Codec::Gdeflate(l) => format!("GDeflate {l} (CPU, 64 KiB tiles)"),
            Codec::MeshZstd(l) => format!("meshopt + zstd {l}"),
            Codec::MeshMask(m, l) => format!("meshopt ({}) + zstd {l}", [(1, "vertices"), (2, "indices"), (4, "meshlet vertices")].iter().filter(|(b, _)| m & b != 0).map(|(_, n)| *n).collect::<Vec<_>>().join(", ")),
        }
    }

    fn pack(self, raw: &[u8]) -> Packed {
        match self {
            Codec::Zstd(l) => Packed::Bytes(zstd::bulk::compress(raw, l).expect("zstd")),
            Codec::Lz4 => Packed::Bytes(lz4_flex::block::compress(raw)),
            Codec::Gdeflate(l) => {
                use gdeflate::CompressionLevel as L;
                let level = match l {
                    1 => L::Level1,
                    6 => L::Level6,
                    9 => L::Level9,
                    _ => L::Level12,
                };
                let mut r = gdeflate::Compressor::new(level).expect("gdeflate").compress(raw, 65536).expect("gdeflate");
                // The decoder reads whole words and can step past the last
                // tile's end; the pad is not counted as stored bytes.
                r.bytes.extend_from_slice(&[0; 64]);
                Packed::Tiles(r)
            }
            Codec::MeshZstd(l) | Codec::MeshMask(_, l) => {
                let mask = if let Codec::MeshMask(m, _) = self { m } else { codec::MASK_DEFAULT };
                let stream = codec::mesh_pack_with(raw, mask).expect("sample meshes are in the filter's layout");
                let mut out = (stream.len() as u32).to_le_bytes().to_vec();
                out.extend(zstd::bulk::compress(&stream, l).expect("zstd"));
                Packed::Bytes(out)
            }
        }
    }

    /// Decodes into this thread's scratch buffer; returns a checksum-free
    /// equality test against `expect` when given.
    fn unpack(self, p: &Packed, raw_len: usize, expect: Option<&[u8]>) {
        let check = |out: &[u8]| {
            if let Some(e) = expect {
                assert!(out == e, "{} did not round-trip", self.name());
            }
            black_box(out.as_ptr());
        };
        match (self, p) {
            (Codec::Zstd(_), Packed::Bytes(b)) => DEC.with(|d| check(d.borrow_mut().decode(CODEC_ZSTD, b, raw_len).expect("zstd"))),
            (Codec::MeshZstd(_) | Codec::MeshMask(..), Packed::Bytes(b)) => DEC.with(|d| check(d.borrow_mut().decode(CODEC_MESH, b, raw_len).expect("mesh"))),
            (Codec::Lz4, Packed::Bytes(b)) => SCRATCH.with(|s| {
                let mut s = s.borrow_mut();
                if s.out.len() < raw_len.div_ceil(16) {
                    s.out.resize(raw_len.div_ceil(16), 0);
                }
                let out = &mut bytemuck::cast_slice_mut::<u128, u8>(&mut s.out)[..raw_len];
                lz4_flex::block::decompress_into(b, out).expect("lz4");
                check(out);
            }),
            (Codec::Gdeflate(_), Packed::Tiles(t)) => SCRATCH.with(|s| {
                let mut s = s.borrow_mut();
                if s.out.len() < raw_len.div_ceil(16) {
                    s.out.resize(raw_len.div_ceil(16), 0);
                }
                let gd = s.gd;
                let out = &mut bytemuck::cast_slice_mut::<u128, u8>(&mut s.out)[..raw_len];
                let (mut from, mut to) = (0usize, 0usize);
                for tile in &t.tiles {
                    let mut page = gdeflate::sys::libdeflate_gdeflate_in_page { data: t.bytes[from..].as_ptr().cast(), nbytes: tile.compressed_size as _ };
                    // SAFETY: the page is `compressed_size` bytes of `t.bytes`
                    // and the output has `uncompressed_size` bytes left.
                    unsafe {
                        gdeflate::sys::libdeflate_gdeflate_decompress(gd, &mut page, 1, out[to..].as_mut_ptr().cast(), tile.uncompressed_size as _, std::ptr::null_mut());
                    }
                    from += tile.compressed_size as usize;
                    to += tile.uncompressed_size as usize;
                }
                check(out);
            }),
            _ => unreachable!(),
        }
    }
}

fn codec_rows(jobs: &Jobs, name: &str, raws: &Arc<Vec<Vec<u8>>>, list: &[Codec]) {
    let raw_total: usize = raws.iter().map(Vec::len).sum();
    let r = raw_total as f64 / MIB;
    println!("\n{name}: {} blobs, {r:.1} MiB ready\n", raws.len());
    println!("| Codec | On disk MiB | Ratio | Encode MiB/s (1 core) | Decode MiB/s (1 thread) | Decode MiB/s (job threads) |");
    println!("|---|---|---|---|---|---|");
    for &c in list {
        let packed: Vec<(Packed, Duration)> = raws
            .par_iter()
            .map(|raw| {
                let t = Instant::now();
                let p = c.pack(raw);
                (p, t.elapsed())
            })
            .collect();
        let enc: f64 = packed.iter().map(|p| p.1.as_secs_f64()).sum();
        let packed: Arc<Vec<Packed>> = Arc::new(packed.into_iter().map(|p| p.0).collect());
        let stored: usize = packed.iter().map(Packed::len).sum();
        // One pass that also checks the round trip, then the timed pass.
        for (p, raw) in packed.iter().zip(raws.iter()) {
            c.unpack(p, raw.len(), Some(raw));
        }
        let t = Instant::now();
        for (p, raw) in packed.iter().zip(raws.iter()) {
            c.unpack(p, raw.len(), None);
        }
        let one = t.elapsed().as_secs_f64();
        const ROUNDS: usize = 8;
        let (tx, rx) = mpsc::channel::<()>();
        let t = Instant::now();
        for _ in 0..ROUNDS {
            for i in 0..raws.len() {
                let (tx, packed, raws) = (tx.clone(), packed.clone(), raws.clone());
                jobs.spawn_at(Priority::Streaming, "bench codec", move || {
                    c.unpack(&packed[i], raws[i].len(), None);
                    let _ = tx.send(());
                });
            }
        }
        drop(tx);
        rx.iter().count();
        let many = t.elapsed().as_secs_f64();
        println!("| {} | {:.1} | {:.3} | {:.0} | {:.0} | {:.0} |", c.name(), stored as f64 / MIB, raw_total as f64 / stored as f64, r / enc, r / one, r * ROUNDS as f64 / many);
    }
}

fn codecs(cache: &Path, n: usize) -> Result<()> {
    let store = Store::open_layout(&store::index_path(cache))?;
    let jobs = Jobs::new(0);
    let mut dec = Decoder::new()?;
    let mut load = |kind: u8| -> Result<Arc<Vec<Vec<u8>>>> {
        let mut v = Vec::new();
        for e in sample(&store, kind, n) {
            let raw = store.blob(&e, &mut dec)?.to_vec();
            v.push(if kind == KIND_MESH { codec::canonical_mesh(raw) } else { raw });
        }
        Ok(Arc::new(v))
    };
    let textures = load(KIND_TEXTURE)?;
    let meshes = load(KIND_MESH)?;
    let mut sections: BTreeMap<&str, usize> = BTreeMap::new();
    for m in meshes.iter() {
        let mut buf = codec::aligned(m.len());
        let b = &mut bytemuck::cast_slice_mut::<u128, u8>(&mut buf)[..m.len()];
        b.copy_from_slice(m);
        let v = MeshView::new(b).context("mesh view")?;
        let h = v.header;
        for (name, bytes) in [("vertices", h.vertices.count * 24), ("indices", h.indices.count * 4), ("meshlet vertices", h.meshlet_vertices.count * 4), ("meshlet triangles", h.meshlet_triangles.count * 4), ("meshlets", h.meshlets.count * 48)] {
            *sections.entry(name).or_default() += bytes as usize;
        }
        *sections.entry("whole blobs").or_default() += m.len();
    }
    println!("mesh sample bytes by section: {}", sections.iter().map(|(k, v)| format!("{k} {:.1} MiB", *v as f64 / MIB)).collect::<Vec<_>>().join(", "));
    let base = [Codec::Zstd(1), Codec::Zstd(3), Codec::Zstd(9), Codec::Zstd(12), Codec::Zstd(15), Codec::Zstd(19), Codec::Lz4, Codec::Gdeflate(6), Codec::Gdeflate(12)];
    // The gdeflate crate's compressor crashes in its C code on some texture
    // blobs (first seen on a 1.4 MB one), so its rows are opt-in.
    let base: Vec<Codec> = base.into_iter().filter(|c| !matches!(c, Codec::Gdeflate(_)) || std::env::var_os("LOADBENCH_GDEFLATE").is_some()).collect();
    codec_rows(&jobs, "textures", &textures, &base);
    let mut mesh_list = base.to_vec();
    mesh_list.extend([Codec::MeshZstd(3), Codec::MeshZstd(9), Codec::MeshZstd(19), Codec::MeshMask(6, 9), Codec::MeshMask(6, 19), Codec::MeshMask(2, 19), Codec::MeshMask(1, 19)]);

    codec_rows(&jobs, "meshes", &meshes, &mesh_list);
    Ok(())
}

// ---------------------------------------------------------------- texerr

/// (PSNR dB, largest channel error) of `got` against `want`, both in 0..=peak.
fn error(want: impl Iterator<Item = f64>, got: impl Iterator<Item = f64>, peak: f64) -> (f64, f64) {
    let (mut sum, mut max, mut n) = (0.0f64, 0.0f64, 0u64);
    for (a, b) in want.zip(got) {
        let d = (a - b).abs();
        sum += d * d;
        max = max.max(d);
        n += 1;
    }
    let mse = sum / n.max(1) as f64;
    (if mse == 0.0 { f64::INFINITY } else { 10.0 * (peak * peak / mse).log10() }, max)
}

/// Decodes a BC7 or BC5 level to tight pixels (4 or 2 bytes each).
fn unblock(format: Format, data: &[u8], w: usize, h: usize) -> Vec<u8> {
    let px = if format == Format::Bc5 { 2 } else { 4 };
    let mut out = vec![0u8; w * h * px];
    let mut block = [0u8; 64];
    for (i, b) in data.chunks_exact(16).enumerate() {
        let (bx, by) = (i % (w / 4) * 4, i / (w / 4) * 4);
        if format == Format::Bc5 {
            bcdec_rs::bc5(b, &mut block, 8, false);
        } else {
            bcdec_rs::bc7(b, &mut block, 16);
        }
        for row in 0..4 {
            out[((by + row) * w + bx) * px..][..4 * px].copy_from_slice(&block[row * 4 * px..][..4 * px]);
        }
    }
    out
}

fn texerr(cache: &Path, game: &Path) -> Result<()> {
    let store = Store::open_layout(&store::index_path(cache))?;
    let vfs = Vfs::open(game)?;
    let mut paths: Vec<String> = store
        .entries()
        .iter()
        .filter(|e| e.kind == KIND_TEXTURE && e.status == STATUS_OK && !Format::from_code(u32::from(e.aux[0] & 15)).is_some_and(Format::is_bc))
        .map(|e| store.path(e).to_string())
        .collect();
    paths.sort();
    println!("| Texture | Size | Source | Source levels | Cooked | Levels | Source bytes | Cooked bytes | PSNR dB (top level) | Largest error | BC7 path PSNR dB (what the cooker uses) |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    let (mut before, mut after, mut worst, mut n) = (0usize, 0usize, f64::INFINITY, 0);
    for p in &paths {
        let Ok(t) = vfs.texture(p, 16384) else { continue };
        if t.format.is_bc() {
            continue;
        }
        let c = if t.rg16.is_empty() { wts_cook::cook_texture(&t)? } else { wts_cook::texture::cook_rg16_bc5(&t) };
        if !c.format.is_bc() {
            println!("| {p} | {} x {} | {:?} | {} | kept uncompressed (not whole blocks) | | | | | | |", t.width, t.height, t.format, t.mips.len());
            continue;
        }
        let (w, h) = (t.width as usize, t.height as usize);
        let got = unblock(c.format, &c.mips[0], w, h);
        let (source, src_bytes, psnr, max, old) = if t.rg16.is_empty() {
            let want: Vec<u8> = if t.format == Format::Bgra8 { t.mips[0].chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect() } else { t.mips[0].clone() };
            let (psnr, max) = error(want.iter().map(|&v| f64::from(v)), got.iter().map(|&v| f64::from(v)), 255.0);
            (format!("{:?}{}", t.format, if t.srgb { " sRGB" } else { "" }), t.bytes(), psnr, format!("{max:.0} of 255"), String::new())
        } else {
            // Against the 16-bit source, in 16-bit steps (an 8-bit step is 257).
            let want = || t.rg16[0].chunks_exact(2).map(|p| f64::from(u16::from_le_bytes([p[0], p[1]])));
            let (psnr, max) = error(want(), got.iter().map(|&v| f64::from(v) * 257.0), 65535.0);
            // What the cooker stores: the 8-bit narrowing as BC7.

            let mut narrow = t.clone();
            narrow.rg16.clear();
            let old = wts_cook::cook_texture(&narrow)?;
            let old_px = unblock(old.format, &old.mips[0], w, h);
            let (old_psnr, _) = error(want(), old_px.chunks_exact(4).flat_map(|p| [f64::from(p[0]) * 257.0, f64::from(p[1]) * 257.0]), 65535.0);
            ("R16G16".to_string(), t.rg16.iter().map(Vec::len).sum(), psnr, format!("{:.0} of 65535 ({:.2} of 255)", max, max / 257.0), format!("{old_psnr:.2}"))
        };
        println!("| {p} | {w} x {h} | {source} | {} | {:?} | {} | {src_bytes} | {} | {psnr:.2} | {max} | {old} |", t.mips.len(), c.format, c.mips.len(), c.bytes());
        before += src_bytes;
        after += c.bytes();
        worst = worst.min(psnr);
        n += 1;
    }
    println!("\n{n} textures encoded: {:.2} MiB of source pixels -> {:.2} MiB cooked; lowest PSNR {worst:.2} dB", before as f64 / MIB, after as f64 / MIB);
    Ok(())
}

// ---------------------------------------------------------------- sector

fn first_route_point() -> Result<[f64; 3]> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/route-ats-gate.json");
    let text = std::fs::read_to_string(&path).with_context(|| path.display().to_string())?;
    let at = text.find("\"points\"").context("route has no points")?;
    let rest = &text[at..];
    let open = rest.find("[").and_then(|a| rest[a + 1..].find('[').map(|b| a + 1 + b + 1)).context("route points")?;
    let close = rest[open..].find(']').context("route points")?;
    let v: Vec<f64> = rest[open..open + close].split(',').filter_map(|s| s.trim().parse().ok()).collect();
    if v.len() != 3 {
        bail!("first route point has {} numbers", v.len());
    }
    Ok([v[0], v[1], v[2]])
}

fn sector(cache: &Path, game: &Path, list_cache: &Path) -> Result<()> {
    let store = Arc::new(Store::open_layout(&store::index_path(cache))?);
    let p = first_route_point()?;
    let id = wts_stream::WorldPos::new(p[0], p[1], p[2]).sector();
    let vfs = Arc::new(Vfs::open(game)?);
    let defs = Arc::new(wts_formats::defs::WorldDefs::load(&vfs));
    let b = Bench::new(cache, &store)?;
    let scratch = std::env::temp_dir().join(format!("wts-loadbench-{}", std::process::id()));
    // The sector's asset list comes from a cache of this cooker's version
    // (`--list-cache`); the reads that are timed go to `--cache`.
    let builder = wts_world::SectorBuilder::new(vfs, defs, &store::index_path(list_cache), &b.jobs, "usa", &scratch)?;
    let t = Instant::now();
    let package = builder.build_cold(id)?;
    let build_ms = t.elapsed().as_secs_f64() * 1000.0;
    let _ = std::fs::remove_dir_all(&scratch);

    // Everything the sector names: its models, every material of every look
    // of those models, the materials of its generated meshes, and every
    // texture those materials use.
    let mut dec = Decoder::new()?;
    let mut picked: BTreeMap<(u16, u64), IndexEntry> = BTreeMap::new();
    let mut materials: Vec<IndexEntry> = package.materials.iter().filter_map(|m| store.find(m).copied()).collect();
    let mut missing = 0;
    for m in &package.models {
        let Some(e) = store.find(m).copied().filter(|e| e.kind == KIND_MESH && e.status == STATUS_OK) else {
            missing += 1;
            continue;
        };
        picked.insert((e.pack, e.offset), e);
        let view = MeshView::new(store.blob(&e, &mut dec)?).context("mesh blob")?;
        for look in 0..view.looks().len() {
            for slot in 0..view.header.material_slots as usize {
                if let Some(me) = store.find_hash(view.material(look, slot).0) {
                    materials.push(*me);
                }
            }
        }
    }
    for me in materials.iter().filter(|e| e.kind == KIND_MATERIAL && e.status == STATUS_OK) {
        picked.insert((me.pack, me.offset), *me);
        let view = MaterialView::new(store.blob(me, &mut dec)?).context("material blob")?;
        for (_, hash, _) in view.textures() {
            if let Some(te) = store.find_hash(hash).filter(|e| e.kind == KIND_TEXTURE && e.status == STATUS_OK) {
                picked.insert((te.pack, te.offset), *te);
            }
        }
    }
    let all: Vec<IndexEntry> = picked.into_values().collect();
    println!("sector {} {} (gate route start {:.0}, {:.0}): {} models named ({missing} not in the cache); sector build (not part of the load number) {build_ms:.0} ms", id.x, id.z, p[0], p[2], package.models.len());
    println!("{READ_HEAD}");
    for (name, kind) in [("meshes", KIND_MESH), ("materials", KIND_MATERIAL), ("textures", KIND_TEXTURE)] {
        let part: Vec<IndexEntry> = all.iter().filter(|e| e.kind == kind).copied().collect();
        b.row(name, &part);
    }
    b.row("all, one batch", &all);

    Ok(())
}

fn main() -> Result<()> {
    wts_trace::init("main");
    below_normal_priority();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let cache = PathBuf::from(take(&mut args, "--cache").unwrap_or_else(|| wts_cook::all::DEFAULT_CACHE.into()));
    let game = PathBuf::from(take(&mut args, "--game").unwrap_or_else(|| "F:/Steam/steamapps/common/American Truck Simulator".into()));
    let n: usize = take(&mut args, "--n").map_or(Ok(500), |v| v.parse())?;
    let list_cache = take(&mut args, "--list-cache").map_or_else(|| cache.clone(), PathBuf::from);
    match args.first().map(String::as_str) {
        Some("classes") => classes(&cache),
        Some("read") => read(&cache, n),
        Some("codecs") => codecs(&cache, n),
        Some("texerr") => texerr(&cache, &game),
        Some("sector") => sector(&cache, &game, &list_cache),
        _ => bail!("usage: loadbench classes|read|codecs|texerr|sector [--cache DIR] [--game DIR] [--n N]"),
    }
}

/// Heavy runs sit below interactive work (project rule).
fn below_normal_priority() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> *mut core::ffi::c_void;
            fn SetPriorityClass(process: *mut core::ffi::c_void, class: u32) -> i32;
        }
        // SAFETY: the pseudo-handle of this process and a constant (BELOW_NORMAL_PRIORITY_CLASS).
        unsafe {
            SetPriorityClass(GetCurrentProcess(), 0x4000);
        }
    }
}

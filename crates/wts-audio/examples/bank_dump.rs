//! Walks every chunk of the FMOD Studio `.bank` files of a game install and
//! prints what it finds. Reads the player's install; writes only the CSV asked for.
//!
//! ```text
//! bank_dump [--game DIR] --tree PATH.bank            chunk tree with offsets and sizes
//! bank_dump [--game DIR] --hex PATH.bank ID [N] [LEN] hex of the N-th chunk named ID (N = all when omitted)
//! bank_dump [--game DIR] --stats [--csv FILE]        per-chunk-type statistics over every bank
//! bank_dump [--game DIR] --sizes ID                  every size of chunk ID over every bank, as a histogram
//! bank_dump [--game DIR] --events PATH.bank          what the reader recovers from one bank
//! bank_dump [--game DIR] --coverage                  share of events the reader can play, over every bank
//! ```

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use wts_audio::fev;
use wts_formats::vfs::Vfs;

fn walk(vfs: &Vfs, dir: &str, out: &mut Vec<String>) {
    let (files, dirs) = vfs.list(dir);
    for f in files {
        if f.ends_with(".bank") {
            out.push(if dir.is_empty() { f } else { format!("{dir}/{f}") });
        }
    }
    for d in dirs {
        walk(vfs, &if dir.is_empty() { d } else { format!("{dir}/{d}") }, out);
    }
}

fn hex(b: &[u8], base: usize, limit: usize) {
    for (i, row) in b.chunks(16).enumerate().take(limit.div_ceil(16)) {
        let hexs: String = row.iter().enumerate().map(|(j, x)| format!("{x:02x}{}", if j % 4 == 3 { "  " } else { " " })).collect();
        let asc: String = row.iter().map(|&c| if (32..127).contains(&c) { c as char } else { '.' }).collect();
        println!("    {:06x}  {hexs:<56}{asc}", base + i * 16);
    }
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut flag = |name: &str| {
        let i = args.iter().position(|a| a == name);
        if let Some(i) = i {
            args.remove(i);
        }
        i.is_some()
    };
    let tree = flag("--tree");
    let cat = flag("--cat");
    if cat {
        let game = std::env::var("WTS_GAME").unwrap_or_else(|_| "F:/Steam/steamapps/common/American Truck Simulator".into());
        let vfs = Vfs::open(Path::new(&game))?;
        print!("{}", String::from_utf8_lossy(&vfs.read(&args[0])?));
        return Ok(());
    }
    let hexm = flag("--hex");
    let stats = flag("--stats");
    let sizes = flag("--sizes");
    let field = flag("--field");
    let events = flag("--events");
    let coverage = flag("--coverage");
    let mut take = |name: &str| {
        let i = args.iter().position(|a| a == name)?;
        let v = args.get(i + 1).cloned();
        args.drain(i..(i + 2).min(args.len()));
        v
    };
    let game = take("--game").or_else(|| std::env::var("WTS_GAME").ok()).unwrap_or_else(|| "F:/Steam/steamapps/common/American Truck Simulator".into());
    let csv = take("--csv");
    let vfs = Vfs::open(Path::new(&game)).with_context(|| game.clone())?;

    if tree {
        let b = vfs.read(&args[0])?;
        let chunks = fev::chunks(&b)?;
        println!("{}: {} bytes, {} chunks", args[0], b.len(), chunks.len());
        for c in &chunks {
            println!("{:indent$}{} @{:#x} {} bytes{}", "", c.name(), c.data.start, c.data.len(), if c.list { " (list)" } else { "" }, indent = c.depth * 2);
        }
        return Ok(());
    }
    if hexm {
        let b = vfs.read(&args[0])?;
        let id = &args[1];
        let nth: Option<usize> = args.get(2).and_then(|s| s.parse().ok());
        let len: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(512);
        // Names for the GUIDs seen: the bank's .guids file and the leading 16 bytes of every chunk.
        let mut known: BTreeMap<[u8; 16], String> = BTreeMap::new();
        let mut per: BTreeMap<String, usize> = BTreeMap::new();
        for c in fev::chunks(&b)? {
            if !c.list && c.data.len() >= 16 {
                let k = per.entry(c.name()).or_default();
                let g: [u8; 16] = b[c.data.start..c.data.start + 16].try_into().unwrap();
                if g != [0; 16] { known.entry(g).or_insert(format!("{}#{}", c.name().trim(), *k)); }
                *k += 1;
            }
        }
        if let Ok(g) = vfs.read(&format!("{}.guids", args[0])) {
            for line in String::from_utf8_lossy(&g).lines() {
                if let Some((g, name)) = line.split_once(' ') { if let Some(g) = fev::Guid::parse(g) { known.insert(g.0, name.to_string()); } }
            }
        }
        let mut n = 0;
        for c in fev::chunks(&b)? {
            if c.list {
                if id == "ALL" {
                    println!("{:indent$}[{}] @{:#x} {} bytes", "", c.name(), c.data.start, c.data.len(), indent = c.depth * 2);
                }
                continue;
            }
            if id != "ALL" && c.name() != *id {
                continue;
            }
            if nth.is_none_or(|k| k == n) {
                println!("{} #{n} @{:#x} {} bytes", c.name(), c.data.start, c.data.len());
                let d = &b[c.data.clone()];
                hex(&d[..d.len().min(len)], 0, len);
                for at in 0..d.len().saturating_sub(15) {
                    if let Some(name) = known.get(&d[at..at + 16]) { println!("      {at:#06x} -> {name}"); }
                }
            }
            n += 1;
        }
        return Ok(());
    }
    if events {
        let b = vfs.read(&args[0])?;
        let guids = vfs.read(&format!("{}.guids", args[0])).ok().map(|g| String::from_utf8_lossy(&g).into_owned());
        let mut bank = fev::Bank::parse(&b)?;
        if let Some(g) = &guids {
            bank.apply_guids(g);
        }
        let mut names = Vec::new();
        for r in wts_audio::fsb5::bank_fsb5(&b)? {
            if let Ok(f) = wts_audio::fsb5::Fsb5::parse(&b[r]) {
                names.extend(f.samples.iter().map(|s| format!("{} ({} frames{})", s.name.clone().unwrap_or_default(), s.frames, s.loop_frames.map(|(a, b)| format!(", loop {a}..{b}")).unwrap_or_default())));
            }
        }
        print!("{}", bank.describe(&names));
        return Ok(());
    }

    let mut banks = Vec::new();
    walk(&vfs, "", &mut banks);
    banks.sort();

    if coverage {
        let mut tot = fev::Coverage::default();
        let mut failed = 0;
        let mut problems: BTreeMap<String, (u64, String)> = BTreeMap::new();
        let mut skipped: BTreeMap<String, u64> = BTreeMap::new();
        for p in &banks {
            let b = vfs.read(p)?;
            match fev::Bank::parse(&b) {
                Ok(bank) => {
                    tot.add(&bank.coverage());
                    for (id, m) in &bank.problems {
                        // Group by message with the numbers taken out.
                        let key: String = format!("{id}: {m}").chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
                        problems.entry(key).or_insert((0, p.clone())).0 += 1;
                    }
                    for (k, v) in &bank.skipped {
                        *skipped.entry(k.clone()).or_default() += u64::from(*v);
                    }
                }
                Err(e) => {
                    failed += 1;
                    println!("FAILED {p}: {e:#}");
                }
            }
        }
        println!("{} banks, {failed} failed to parse", banks.len());
        println!("events {}: full {}, partly {}, not at all {}", tot.events, tot.full, tot.partly, tot.none);
        for (k, v) in &tot.reasons {
            println!("  {v:6}  {k}");
        }
        println!("chunks that did not match the known layout:");
        for (k, (n, first)) in &problems {
            println!("  {n:6}  {k}   (first in {first})");
        }
        println!("chunk types not interpreted: {skipped:?}");
        return Ok(());
    }
    if field {
        // --field ID OFFSET TYPE [SIZE]: histogram of one field of every chunk named ID (of byte size SIZE when given).
        // A negative offset counts from the chunk's end.
        let id = &args[0];
        let off: i64 = args[1].parse()?;
        let ty = args[2].as_str();
        let only: Option<usize> = args.get(3).and_then(|s| s.parse().ok());
        let mut hist: BTreeMap<String, (u64, String)> = BTreeMap::new();
        for p in &banks {
            let b = vfs.read(p)?;
            for c in fev::chunks(&b)? {
                if c.list || c.name() != *id || only.is_some_and(|s| s != c.data.len()) {
                    continue;
                }
                let d = &b[c.data.clone()];
                let at = if off < 0 { d.len() as i64 + off } else { off } as usize;
                let n = match ty { "u8" => 1, "u16" => 2, "g" => 16, _ => 4 };
                let Some(v) = d.get(at..at + n) else { continue };
                let key = match ty {
                    "u8" => format!("{}", v[0]),
                    "u16" => format!("{}", u16::from_le_bytes([v[0], v[1]])),
                    "f" => format!("{:?}", f32::from_le_bytes([v[0], v[1], v[2], v[3]])),
                    "x" => format!("{:#x}", u32::from_le_bytes([v[0], v[1], v[2], v[3]])),
                    "g" => format!("{}", if v == [0; 16] { "zero" } else { "set" }),
                    _ => format!("{}", u32::from_le_bytes([v[0], v[1], v[2], v[3]]) as i32),
                };
                hist.entry(key).or_insert((0, p.clone())).0 += 1;
            }
        }
        let mut v: Vec<_> = hist.into_iter().collect();
        v.sort_by(|a, b| b.1.0.cmp(&a.1.0));
        println!("{} distinct", v.len());
        for (k, (n, first)) in v.iter().take(40) {
            println!("{n:7}  {k:16} first in {first}");
        }
        return Ok(());
    }
    if sizes {
        let id = &args[0];
        let mut hist: BTreeMap<usize, (u64, String)> = BTreeMap::new();
        for p in &banks {
            let b = vfs.read(p)?;
            for c in fev::chunks(&b)? {
                if !c.list && c.name() == *id {
                    let e = hist.entry(c.data.len()).or_insert((0, p.clone()));
                    e.0 += 1;
                }
            }
        }
        for (size, (n, first)) in hist {
            println!("{size:8} bytes x{n:<6} first in {first}");
        }
        return Ok(());
    }
    if stats {
        // Per chunk path: banks that have it, count, min/max/total size, min/max count per bank.
        #[derive(Default)]
        struct S {
            banks: u64,
            count: u64,
            min: usize,
            max: usize,
            total: u64,
            max_per_bank: u64,
            sizes: BTreeMap<usize, u64>,
        }
        let mut all: BTreeMap<String, S> = BTreeMap::new();
        let mut versions: BTreeMap<u32, u64> = BTreeMap::new();
        for p in &banks {
            let b = vfs.read(p)?;
            let chunks = match fev::chunks(&b) {
                Ok(c) => c,
                Err(e) => {
                    println!("FAILED {p}: {e:#}");
                    continue;
                }
            };
            let mut per: BTreeMap<String, u64> = BTreeMap::new();
            let mut stack: Vec<String> = Vec::new();
            for c in &chunks {
                stack.truncate(c.depth);
                if c.list {
                    stack.push(c.name());
                    continue;
                }
                if c.name() == "FMT " && c.data.len() >= 4 {
                    let d = &b[c.data.clone()];
                    *versions.entry(u32::from_le_bytes([d[0], d[1], d[2], d[3]])).or_default() += 1;
                }
                let path = format!("{}/{}", stack.join("/"), c.name());
                *per.entry(path.clone()).or_default() += 1;
                let s = all.entry(path).or_insert_with(|| S { min: usize::MAX, ..S::default() });
                s.count += 1;
                s.min = s.min.min(c.data.len());
                s.max = s.max.max(c.data.len());
                s.total += c.data.len() as u64;
                *s.sizes.entry(c.data.len()).or_default() += 1;
            }
            for (k, n) in per {
                let s = all.get_mut(&k).unwrap();
                s.banks += 1;
                s.max_per_bank = s.max_per_bank.max(n);
            }
        }
        println!("{} banks; FMT versions {versions:?}", banks.len());
        let mut out = String::from("path,banks,count,min,max,total,max_per_bank,distinct_sizes\n");
        println!("{:44} {:>5} {:>7} {:>7} {:>9} {:>11} {:>8} {:>6}", "chunk", "banks", "count", "min", "max", "total", "max/bank", "sizes");
        for (k, s) in &all {
            println!("{k:44} {:>5} {:>7} {:>7} {:>9} {:>11} {:>8} {:>6}", s.banks, s.count, s.min, s.max, s.total, s.max_per_bank, s.sizes.len());
            out += &format!("{k},{},{},{},{},{},{},{}\n", s.banks, s.count, s.min, s.max, s.total, s.max_per_bank, s.sizes.len());
        }
        if let Some(f) = csv {
            std::fs::write(&f, out)?;
        }
        return Ok(());
    }
    println!("nothing asked; see the doc comment");
    Ok(())
}

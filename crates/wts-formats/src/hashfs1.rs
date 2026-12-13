//! Reader for SCS HashFS version 1 archives (`.scs`): the mod-pack format of
//! ETS2/ATS before game 1.50, still what most community packs ship.
//!
//! Format sources (public), cross-checked against real mod archives:
//! - SCS modding wiki, "Game Archive Packer": HashFS v2 arrived with game
//!   1.50; v1 is the earlier format and stays supported for mods.
//! - TruckLib's `TruckLib.HashFs` (MIT) and the bus-driver engine's
//!   `HashFsV1Archive` (GPL-3) describe the same layout.
//! - Verified byte-for-byte against the BSN (Bus Sim Network) launcher
//!   marker mods: header, entry table, text listings, salt.
//!
//! Layout (little-endian, all offsets absolute):
//! * Header (20 bytes): magic `SCS#`, u16 version, u16 salt, magic `CITY`,
//!   u32 entry count, u32 entry table offset.
//! * Entry table: 32 bytes per entry: u64 path hash, u64 payload offset,
//!   u32 flags (bit 0 directory, bit 1 zlib), u32 crc32, u32 uncompressed
//!   size, u32 stored size.
//! * Payload at `offset`, `stored` bytes: raw, or one zlib stream that
//!   inflates to `size` bytes.
//! * Directory payloads are UTF-8 text, one name per line, a leading `*`
//!   marking a subdirectory. Some packers split one directory's listing over
//!   several entries with the same hash; those listings are concatenated.
//!
//! Paths are hashed with the same salt rule as version 2: the salt as a
//! decimal string in front of the path, no leading slash. The three salted
//! BSN asset packs (salt 64001, 61375, 17990) use it.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};
use memmap2::Mmap;

use crate::vfs::{Payload, Stamp};

const FLAG_DIRECTORY: u32 = 1;
const FLAG_ZLIB: u32 = 2;

pub struct HashFs1 {
    pub name: String,
    map: Mmap,
    salt: u16,
    entries: HashMap<u64, Entry>,
    /// Inflated directory listings, merged when a packer split one listing
    /// over several entries with the same hash.
    listings: HashMap<u64, Vec<u8>>,
}

#[derive(Clone, Copy)]
struct Entry {
    is_directory: bool,
    payload: Option<Payload>,
}

fn inflate(raw: &[u8], expected: usize) -> Result<Vec<u8>> {
    // Some packers mark an empty directory entry as zlib-compressed with no
    // payload at all; the BSN `core.scs` ends its entry table with one.
    if raw.is_empty() {
        ensure!(
            expected == 0,
            "compressed payload is empty, expected {expected} bytes"
        );
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(expected);
    flate2::read::ZlibDecoder::new(raw).read_to_end(&mut out)?;
    ensure!(
        out.len() == expected,
        "inflated {} bytes, expected {expected}",
        out.len()
    );
    Ok(out)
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

impl HashFs1 {
    pub fn open(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path).with_context(|| path.display().to_string())?;
        // SAFETY: mod archives are not written while we run.
        let map = unsafe { Mmap::map(&file)? };
        ensure!(
            map.len() >= 20 && &map[0..4] == b"SCS#",
            "{}: not a HashFS archive",
            path.display()
        );
        let version = le16(&map, 4);
        ensure!(
            version == 1,
            "{}: HashFS version {version} (only 1 here)",
            path.display()
        );
        let salt = le16(&map, 6);
        ensure!(
            &map[8..12] == b"CITY",
            "{}: unknown hash method",
            path.display()
        );
        let count = le32(&map, 12) as usize;
        let table_at = le32(&map, 16) as usize;
        ensure!(
            table_at
                .checked_add(count * 32)
                .is_some_and(|end| end <= map.len()),
            "{}: entry table out of range",
            path.display()
        );

        let mut entries = HashMap::with_capacity(count);
        let mut listings: HashMap<u64, Vec<u8>> = HashMap::new();
        for i in 0..count {
            let at = table_at + i * 32;
            let hash = le64(&map, at);
            let payload = Payload {
                compression: u8::from(le32(&map, at + 16) & FLAG_ZLIB != 0),
                offset: le64(&map, at + 8),
                size: le32(&map, at + 24),
                stored: le32(&map, at + 28),
            };
            let is_directory = le32(&map, at + 16) & FLAG_DIRECTORY != 0;
            if is_directory {
                // A later entry with the same hash extends the listing: the
                // BSN marker mods split one directory over several entries.
                let bytes =
                    payload_bytes(&map, &payload).with_context(|| path.display().to_string())?;
                listings.entry(hash).or_default().extend(bytes);
            }
            entries.insert(
                hash,
                Entry {
                    is_directory,
                    payload: if is_directory { None } else { Some(payload) },
                },
            );
        }
        Ok(HashFs1 {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            map,
            salt,
            entries,
            listings,
        })
    }

    /// Checks that every payload lies inside the file: an archive still being
    /// downloaded has payloads past its end.
    pub fn complete(&self) -> Result<()> {
        for e in self.entries.values() {
            let Some(p) = e.payload else { continue };
            let len = if p.compression == 0 { p.size } else { p.stored };
            let end = p
                .offset
                .checked_add(u64::from(len))
                .ok_or_else(|| anyhow!("payload offset overflow"))?;
            ensure!(
                end <= self.map.len() as u64,
                "incomplete archive: a payload ends at {end:#x}, the file is {:#x} bytes",
                self.map.len()
            );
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

    pub fn contains(&self, path: &str) -> bool {
        self.entries.contains_key(&self.hash(path))
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        let e = self
            .entries
            .get(&self.hash(path))
            .copied()
            .ok_or_else(|| anyhow!("{path}: not found"))?;
        if e.is_directory {
            bail!("{path}: is a directory");
        }
        let p = e
            .payload
            .ok_or_else(|| anyhow!("{path}: not a plain file"))?;
        payload_bytes(&self.map, &p).with_context(|| path.to_string())
    }

    /// Names directly under `dir`: (files, subdirectories).
    pub fn listing(&self, dir: &str) -> Option<(Vec<String>, Vec<String>)> {
        let data = self.listings.get(&self.hash(dir))?;
        let text = String::from_utf8_lossy(data);
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for line in text.split('\n') {
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            match line.strip_prefix('*') {
                Some(d) => dirs.push(d.to_string()),
                None => files.push(line.to_string()),
            }
        }
        Some((files, dirs))
    }

    pub fn stamp(&self, path: &str) -> Option<Stamp> {
        let e = self.entries.get(&self.hash(path))?;
        let mut s = format!("{}:v1", self.name);
        if let Some(p) = e.payload {
            s += &format!("@{:#x}+{:#x}/{:#x}", p.offset, p.stored, p.size);
        }
        Some(Stamp(s))
    }
}

fn payload_bytes(map: &[u8], p: &Payload) -> Result<Vec<u8>> {
    let end = p
        .offset
        .checked_add(u64::from(p.stored))
        .ok_or_else(|| anyhow!("payload offset overflow"))?;
    ensure!(
        end <= map.len() as u64,
        "payload at {:#x} ends past the file",
        p.offset
    );
    let raw = &map[p.offset as usize..end as usize];
    if p.compression == 0 {
        Ok(raw.to_vec())
    } else {
        inflate(raw, p.size as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    fn zlib(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    /// Writes a synthetic v1 archive: the root listing is split over two
    /// entries (as the BSN marker mods do) into a `*sub` dir and a file, `sub`
    /// holds a raw-stored file, the root file is zlib-compressed.
    fn write_v1(dir: &std::path::Path, salt: u16) -> PathBuf {
        let table_at = 0x1000usize;
        let hash = |p: &str| {
            if salt == 0 {
                rw_hashfs::city_hash64(p.as_bytes())
            } else {
                rw_hashfs::city_hash64(format!("{}{}", salt, p).as_bytes())
            }
        };
        let p_sub = zlib(b"plain.txt\n");
        let p_root_a = zlib(b"*sub\n");
        let p_root_b = zlib(b"hello.txt\n");
        let p_hello = zlib(b"hello v1");
        let raw_sii = b"SiiNunit {}".to_vec();
        // (hash, flags, uncompressed size, stored size, stored bytes)
        let entries: Vec<(u64, u32, u32, u32, &[u8])> = vec![
            (hash("sub"), 1 | 2, 10, p_sub.len() as u32, &p_sub),
            (hash(""), 1 | 2, 5, p_root_a.len() as u32, &p_root_a),
            (hash(""), 1 | 2, 10, p_root_b.len() as u32, &p_root_b),
            // An empty, zlib-flagged directory entry (the BSN `core.scs` has one).
            (hash(""), 1 | 2, 0, 0, b""),
            (hash("hello.txt"), 2, 8, p_hello.len() as u32, &p_hello),
            (
                hash("sub/plain.txt"),
                0,
                raw_sii.len() as u32,
                raw_sii.len() as u32,
                &raw_sii,
            ),
        ];
        let mut out = vec![0u8; table_at];
        out.resize(table_at + entries.len() * 32, 0);
        out[0..4].copy_from_slice(b"SCS#");
        out[4..6].copy_from_slice(&1u16.to_le_bytes());
        out[6..8].copy_from_slice(&salt.to_le_bytes());
        out[8..12].copy_from_slice(b"CITY");
        out[12..16].copy_from_slice(&(entries.len() as u32).to_le_bytes());
        out[16..20].copy_from_slice(&(table_at as u32).to_le_bytes());
        let mut cursor = table_at as u64 + entries.len() as u64 * 32;
        for (i, (hash, flags, size, stored, data)) in entries.iter().enumerate() {
            let head = table_at + i * 32;
            out[head..head + 8].copy_from_slice(&hash.to_le_bytes());
            out[head + 8..head + 16].copy_from_slice(&cursor.to_le_bytes());
            out[head + 16..head + 20].copy_from_slice(&flags.to_le_bytes());
            out[head + 20..head + 24].copy_from_slice(&0u32.to_le_bytes()); // crc, unused by the reader
            out[head + 24..head + 28].copy_from_slice(&size.to_le_bytes());
            out[head + 28..head + 32].copy_from_slice(&stored.to_le_bytes());
            out.extend_from_slice(data);
            cursor += data.len() as u64;
        }
        let path = dir.join(if salt == 0 {
            "mod_v1.scs"
        } else {
            "mod_v1_salt.scs"
        });
        std::fs::write(&path, out).unwrap();
        path
    }

    #[test]
    fn reads_files_and_merged_listings() {
        let dir = std::env::temp_dir().join(format!("hashfs1_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = write_v1(&dir, 0);
        let a = HashFs1::open(&path).unwrap();
        a.complete().unwrap();
        assert!(a.contains("hello.txt"));
        assert!(a.contains("sub/plain.txt"));
        assert_eq!(a.read("hello.txt").unwrap(), b"hello v1");
        assert_eq!(a.read("sub/plain.txt").unwrap(), b"SiiNunit {}");
        let (files, dirs) = a.listing("").unwrap();
        assert_eq!(files, ["hello.txt"]);
        assert_eq!(dirs, ["sub"]);
        let (files, dirs) = a.listing("sub").unwrap();
        assert_eq!(files, ["plain.txt"]);
        assert!(dirs.is_empty());
        assert!(a.stamp("hello.txt").is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn salted_paths_are_found() {
        let dir = std::env::temp_dir().join(format!("hashfs1_salt_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = write_v1(&dir, 64001);
        let a = HashFs1::open(&path).unwrap();
        assert!(a.contains("hello.txt"));
        assert_eq!(a.read("sub/plain.txt").unwrap(), b"SiiNunit {}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

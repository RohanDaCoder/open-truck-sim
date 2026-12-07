//! Reader for ZIP-packed `.scs` mod archives — the most common ETS2/ATS mod
//! container (SCS's own packer and every community tool can write them).
//!
//! A minimal central-directory reader: stored and deflated entries only, no
//! zip64, no encryption, no spanning — the parts mods actually use, the same
//! set the game itself accepts. Names come straight from the archive, so
//! unlike HashFS the tree is complete; lookups still go through CityHash64 of
//! the path so [`crate::vfs`] treats every archive kind alike.

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};
use memmap2::Mmap;

use crate::vfs::Stamp;

const METHOD_STORE: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

pub struct ZipMod {
    pub name: String,
    map: Mmap,
    entries: HashMap<u64, Stored>,
    /// Every directory that has children: hash of its path to its file and
    /// subdirectory names.
    dirs: HashMap<u64, (BTreeSet<String>, BTreeSet<String>)>,
    /// Entries the reader cannot decompress (unsupported method, encrypted).
    pub skipped: Vec<(String, String)>,
}

#[derive(Clone, Copy)]
struct Stored {
    method: u16,
    stored: u32,
    size: u32,
    local: u64,
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("4"))
}

fn dir_hash(path: &str) -> u64 {
    rw_hashfs::city_hash64(path.as_bytes())
}

impl ZipMod {
    pub fn open(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path).with_context(|| path.display().to_string())?;
        // SAFETY: mod archives are not written while we run.
        let map = unsafe { Mmap::map(&file)? };
        let eocd = find_eocd(&map).with_context(|| path.display().to_string())?;
        let count = le16(&map, eocd + 10) as usize;
        let cd_at = le32(&map, eocd + 16) as usize;
        let cd_len = le32(&map, eocd + 12) as usize;
        ensure!(
            cd_at.checked_add(cd_len).is_some_and(|end| end <= eocd),
            "{}: central directory out of range",
            path.display()
        );

        let mut entries = HashMap::with_capacity(count);
        let mut dirs: HashMap<u64, (BTreeSet<String>, BTreeSet<String>)> = HashMap::new();
        let mut skipped = Vec::new();
        let mut at = cd_at;
        for _ in 0..count {
            ensure!(
                at + 46 <= cd_at + cd_len,
                "{}: central directory truncated",
                path.display()
            );
            ensure!(
                &map[at..at + 4] == b"PK\x01\x02",
                "{}: central directory signature lost",
                path.display()
            );
            let flags = le16(&map, at + 8);
            let method = le16(&map, at + 10);
            let stored = le32(&map, at + 20);
            let size = le32(&map, at + 24);
            let name_len = le16(&map, at + 28) as usize;
            let extra_len = le16(&map, at + 30) as usize;
            let comment_len = le16(&map, at + 32) as usize;
            let local = u64::from(le32(&map, at + 42));
            let name_end = at + 46 + name_len;
            ensure!(
                name_end + extra_len + comment_len <= cd_at + cd_len,
                "{}: central directory name out of range",
                path.display()
            );
            let name = String::from_utf8_lossy(&map[at + 46..name_end]).replace('\\', "/");
            at = name_end + extra_len + comment_len;
            if name.is_empty() {
                continue;
            }
            if let Some(dir) = name.strip_suffix('/') {
                register_dir(&mut dirs, dir);
                continue;
            }
            let name = name.trim_start_matches("./").to_string();
            if flags & 1 != 0 {
                skipped.push((name, "encrypted".into()));
                continue;
            }
            if method != METHOD_STORE && method != METHOD_DEFLATE {
                skipped.push((name, format!("compression method {method}")));
                continue;
            }
            if stored == u32::MAX || size == u32::MAX || local == u32::MAX as u64 {
                skipped.push((name, "zip64".into()));
                continue;
            }
            register_file(&mut dirs, &name);
            entries.insert(
                rw_hashfs::city_hash64(name.as_bytes()),
                Stored {
                    method,
                    stored,
                    size,
                    local,
                },
            );
        }
        Ok(ZipMod {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            map,
            entries,
            dirs,
            skipped,
        })
    }

    /// Checks that every entry's data lies inside the file: an archive still
    /// being downloaded has payloads past its end.
    pub fn complete(&self) -> Result<()> {
        for (&hash, s) in &self.entries {
            let start = self
                .local_header(*s)
                .map_err(|e| e.context(format!("entry {hash:016x}")))?;
            let end = start
                .checked_add(u64::from(s.stored))
                .ok_or_else(|| anyhow!("payload offset overflow"))?;
            ensure!(
                end <= self.map.len() as u64,
                "incomplete archive: a payload ends at {end:#x}, the file is {:#x} bytes",
                self.map.len()
            );
        }
        Ok(())
    }

    /// Where the entry's data starts: after the local header, its name and
    /// its extra field.
    fn local_header(&self, s: Stored) -> Result<u64> {
        ensure!(
            s.local + 30 <= self.map.len() as u64,
            "local header out of range"
        );
        ensure!(
            &self.map[s.local as usize..s.local as usize + 4] == b"PK\x03\x04",
            "local header signature lost"
        );
        let name_len = le16(&self.map, s.local as usize + 26);
        let extra_len = le16(&self.map, s.local as usize + 28);
        Ok(s.local + 30 + u64::from(name_len) + u64::from(extra_len))
    }

    pub fn contains(&self, path: &str) -> bool {
        let h = rw_hashfs::city_hash64(path.trim_matches('/').as_bytes());
        self.entries.contains_key(&h) || self.dirs.contains_key(&h)
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        let s = self
            .entries
            .get(&rw_hashfs::city_hash64(path.trim_matches('/').as_bytes()))
            .copied()
            .ok_or_else(|| anyhow!("{path}: not found"))?;
        let start = self.local_header(s)? as usize;
        let end = start
            .checked_add(s.stored as usize)
            .ok_or_else(|| anyhow!("payload offset overflow"))?;
        ensure!(end <= self.map.len(), "{path}: payload ends past the file");
        let raw = &self.map[start..end];
        if s.method == METHOD_STORE {
            ensure!(raw.len() == s.size as usize, "{path}: stored size mismatch");
            Ok(raw.to_vec())
        } else {
            let mut out = Vec::with_capacity(s.size as usize);
            flate2::read::DeflateDecoder::new(raw)
                .read_to_end(&mut out)
                .with_context(|| path.to_string())?;
            ensure!(
                out.len() == s.size as usize,
                "{path}: inflated {} bytes, expected {}",
                out.len(),
                s.size
            );
            Ok(out)
        }
    }

    /// Names directly under `dir`: (files, subdirectories).
    pub fn listing(&self, dir: &str) -> Option<(Vec<String>, Vec<String>)> {
        let (files, dirs) = self.dirs.get(&dir_hash(dir.trim_matches('/')))?;
        Some((
            files.iter().cloned().collect(),
            dirs.iter().cloned().collect(),
        ))
    }

    pub fn stamp(&self, path: &str) -> Option<Stamp> {
        let s = self
            .entries
            .get(&rw_hashfs::city_hash64(path.trim_matches('/').as_bytes()))?;
        Some(Stamp(format!(
            "{}:zip@{:#x}+{:#x}/{:#x}",
            self.name, s.local, s.stored, s.size
        )))
    }
}

/// Registers an explicit directory entry (`name/`) and its parents.
fn register_dir(dirs: &mut HashMap<u64, (BTreeSet<String>, BTreeSet<String>)>, dir: &str) {
    let parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for i in 0..parts.len() {
        let parent = parts[..i].join("/");
        dirs.entry(dir_hash(&parent))
            .or_default()
            .1
            .insert(parts[i].to_string());
    }
    if !parts.is_empty() {
        dirs.entry(dir_hash(dir)).or_default();
    }
}

/// Registers a file in its parent directory, creating the parent chain with
/// each ancestor gaining its next component as a subdirectory.
fn register_file(dirs: &mut HashMap<u64, (BTreeSet<String>, BTreeSet<String>)>, name: &str) {
    let parts: Vec<&str> = name.split('/').collect();
    let (file, parent) = parts.split_last().expect("non-empty");
    dirs.entry(dir_hash(&parent.join("/")))
        .or_default()
        .0
        .insert(file.to_string());
    for i in 0..parts.len() - 1 {
        dirs.entry(dir_hash(&parts[..i].join("/")))
            .or_default()
            .1
            .insert(parts[i].to_string());
    }
}

fn find_eocd(map: &[u8]) -> Result<usize> {
    ensure!(map.len() >= 22, "not a zip archive: too short");
    let scan = map.len().min(0xffff + 22);
    let from = map.len() - scan;
    let mut at = map.len() - 22;
    loop {
        if &map[at..at + 4] == b"PK\x05\x06" {
            let comment = le16(map, at + 20) as usize;
            if at + 22 + comment == map.len() {
                return Ok(at);
            }
        }
        if at == from {
            bail!("not a zip archive: no end-of-central-directory record");
        }
        at -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    /// Writes a synthetic zip with a stored root file, a deflated nested
    /// file, an explicit directory entry and one unsupported-method entry.
    fn write_zip(dir: &std::path::Path) -> PathBuf {
        let deflate = |data: &[u8]| {
            let mut e =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(data).unwrap();
            e.finish().unwrap()
        };
        let hello = b"hello zip".to_vec();
        let sii = b"SiiNunit {}".to_vec();
        let mut out: Vec<u8> = Vec::new();
        let mut locals: Vec<(String, u16, u32, u32, u32)> = Vec::new(); // name, method, stored, size, local offset
        fn add(
            out: &mut Vec<u8>,
            locals: &mut Vec<(String, u16, u32, u32, u32)>,
            name: &str,
            method: u16,
            data: &[u8],
            stored: u32,
            size: u32,
        ) {
            let local = out.len() as u32;
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // time
            out.extend_from_slice(&0u16.to_le_bytes()); // date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc
            out.extend_from_slice(&stored.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            locals.push((name.to_string(), method, stored, size, local));
        }
        let dsii = deflate(&sii);
        add(
            &mut out,
            &mut locals,
            "hello.txt",
            METHOD_STORE,
            &hello,
            hello.len() as u32,
            hello.len() as u32,
        );
        add(
            &mut out,
            &mut locals,
            "def/city.sii",
            METHOD_DEFLATE,
            &dsii,
            dsii.len() as u32,
            sii.len() as u32,
        );
        // an explicit directory entry
        let local = out.len() as u32;
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&METHOD_STORE.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes()); // "def/"
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(b"def/");
        locals.push(("def/".to_string(), METHOD_STORE, 0, 0, local));
        add(&mut out, &mut locals, "broken.bzs", 12, b"bzip?", 5, 5); // unsupported method
        // central directory
        let cd_at = out.len() as u32;
        for (name, method, stored, size, local) in &locals {
            out.extend_from_slice(b"PK\x01\x02");
            out.extend_from_slice(&20u16.to_le_bytes()); // made by
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // time
            out.extend_from_slice(&0u16.to_le_bytes()); // date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc
            out.extend_from_slice(&stored.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra
            out.extend_from_slice(&0u16.to_le_bytes()); // comment
            out.extend_from_slice(&0u16.to_le_bytes()); // disk
            out.extend_from_slice(&0u16.to_le_bytes()); // attributes
            out.extend_from_slice(&0u32.to_le_bytes()); // external attributes
            out.extend_from_slice(&local.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
        }
        let cd_len = out.len() as u32 - cd_at;
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(locals.len() as u16).to_le_bytes());
        out.extend_from_slice(&(locals.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_len.to_le_bytes());
        out.extend_from_slice(&cd_at.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment
        let path = dir.join("mod_zip.scs");
        std::fs::write(&path, out).unwrap();
        path
    }

    #[test]
    fn reads_stored_and_deflated_entries() {
        let dir = std::env::temp_dir().join(format!("zipmod_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = write_zip(&dir);
        let z = ZipMod::open(&path).unwrap();
        z.complete().unwrap();
        assert!(z.contains("hello.txt"));
        assert!(z.contains("def/city.sii"));
        assert!(z.contains("def"));
        assert_eq!(z.read("hello.txt").unwrap(), b"hello zip");
        assert_eq!(z.read("def/city.sii").unwrap(), b"SiiNunit {}");
        let (files, dirs) = z.listing("").unwrap();
        assert_eq!(files, ["hello.txt"]);
        assert_eq!(dirs, ["def"]);
        let (files, dirs) = z.listing("def").unwrap();
        assert_eq!(files, ["city.sii"]);
        assert!(dirs.is_empty());
        assert_eq!(
            z.skipped,
            vec![(
                "broken.bzs".to_string(),
                "compression method 12".to_string()
            )]
        );
        assert!(z.stamp("hello.txt").is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nested_directories_list_their_ancestors() {
        let mut dirs: HashMap<u64, (BTreeSet<String>, BTreeSet<String>)> = HashMap::new();
        register_file(&mut dirs, "a/b/c.sii");
        let (files, dirs_at_root) = dirs.get(&dir_hash("")).unwrap();
        assert_eq!(files.len(), 0);
        assert_eq!(dirs_at_root, &BTreeSet::from(["a".to_string()]));
        let (files, dirs_a) = dirs.get(&dir_hash("a")).unwrap();
        assert_eq!(files.len(), 0);
        assert_eq!(dirs_a, &BTreeSet::from(["b".to_string()]));
        let (files, dirs_ab) = dirs.get(&dir_hash("a/b")).unwrap();
        assert_eq!(files, &BTreeSet::from(["c.sii".to_string()]));
        assert!(dirs_ab.is_empty());
        let mut explicit: HashMap<u64, (BTreeSet<String>, BTreeSet<String>)> = HashMap::new();
        register_dir(&mut explicit, "x/y"); // open() strips the trailing '/'
        assert!(explicit.contains_key(&dir_hash("x/y")));
        assert_eq!(
            explicit.get(&dir_hash("x")).unwrap().1,
            BTreeSet::from(["y".to_string()])
        );
        assert_eq!(
            explicit.get(&dir_hash("")).unwrap().1,
            BTreeSet::from(["x".to_string()])
        );
    }
}

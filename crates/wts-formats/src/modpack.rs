//! Mod packages in a profile home's `mod/` folder, for the mod manager: the `manifest.sii` of each
//! `.scs` (HashFS or zip), `.zip` or loose folder, plus the files it names (icon, description).
//!
//! Format sources (public): the SCS modding wiki pages "Mod manager" (`mod_package` fields) and
//! "Game file system"; the zip layout from PKWARE's APPNOTE (central directory only, no zip64).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};
use memmap2::Mmap;

use crate::sii;
use crate::vfs::Vfs;

/// One entry of the mod folder.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModPackage {
    /// File name without extension (or folder name): what `profile.sii` calls it.
    pub id: String,
    pub path: PathBuf,
    /// `display_name`, or the id when there is no manifest.
    pub name: String,
    pub author: String,
    pub version: String,
    pub categories: Vec<String>,
    /// File names inside the package.
    pub icon: String,
    pub description_file: String,
}

/// An opened package to read its files from.
pub enum Package {
    Folder(PathBuf),
    Zip(Mmap),
    HashFs(Box<Vfs>),
}

fn le16(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}
fn le32(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// Most a single file read from a package may unpack to (icons and texts are far smaller).
const MAX_FILE: usize = 16 << 20;

/// One file of a zip archive, by its name in the central directory.
fn zip_read(b: &[u8], name: &str) -> Result<Vec<u8>> {
    let bad = || anyhow!("damaged zip");
    let last = b.len().checked_sub(22).ok_or_else(bad)?;
    let end = (last.saturating_sub(0xFFFF)..=last)
        .rev()
        .find(|&i| b[i..i + 4] == *b"PK\x05\x06")
        .ok_or_else(bad)?;
    let count = le16(b, end + 10).ok_or_else(bad)?;
    let mut at = le32(b, end + 16).ok_or_else(bad)?;
    for _ in 0..count {
        ensure!(b.get(at..at + 4) == Some(&b"PK\x01\x02"[..]), "damaged zip");
        let method = le16(b, at + 10).ok_or_else(bad)?;
        let packed = le32(b, at + 20).ok_or_else(bad)?;
        let size = le32(b, at + 24).ok_or_else(bad)?;
        let name_len = le16(b, at + 28).ok_or_else(bad)?;
        let skip = le16(b, at + 30).ok_or_else(bad)? + le16(b, at + 32).ok_or_else(bad)?;
        let local = le32(b, at + 42).ok_or_else(bad)?;
        let entry = b.get(at + 46..at + 46 + name_len).ok_or_else(bad)?;
        // Windows PowerShell writes `\` in entry names; the game accepts both.
        if entry.len() == name.len()
            && entry
                .iter()
                .zip(name.bytes())
                .all(|(&a, c)| a == c || (a == b'\\' && c == b'/'))
        {
            ensure!(size <= MAX_FILE, "{name}: too large");
            let data = local
                + 30
                + le16(b, local + 26).ok_or_else(bad)?
                + le16(b, local + 28).ok_or_else(bad)?;
            let raw = b.get(data..data + packed).ok_or_else(bad)?;
            return match method {
                0 => Ok(raw.to_vec()),
                8 => {
                    use std::io::Read;
                    let mut out = Vec::with_capacity(size);
                    flate2::read::DeflateDecoder::new(raw)
                        .take(MAX_FILE as u64)
                        .read_to_end(&mut out)?;
                    Ok(out)
                }
                m => bail!("zip method {m} is not supported"),
            };
        }
        at += 46 + name_len + skip;
    }
    bail!("{name}: not in the package")
}

impl Package {
    pub fn open(path: &Path) -> Result<Package> {
        if path.is_dir() {
            return Ok(Package::Folder(path.to_path_buf()));
        }
        let file = std::fs::File::open(path).with_context(|| path.display().to_string())?;
        // Safety: the mod file is only read, and not expected to change while the screen is open.
        let map = unsafe { Mmap::map(&file) }?;
        if map.starts_with(b"SCS#") {
            return Ok(Package::HashFs(Box::new(Vfs::open_archive(path)?)));
        }
        Ok(Package::Zip(map))
    }

    /// A file by its path inside the package (`manifest.sii`, `icon.jpg`).
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let name = name.trim_start_matches('/');
        match self {
            Package::Folder(dir) => {
                ensure!(
                    !name.split(['/', '\\']).any(|p| p == ".."),
                    "{name}: leaves the package"
                );
                let p = dir.join(name);
                std::fs::read(&p).with_context(|| p.display().to_string())
            }
            Package::Zip(map) => zip_read(map, name),
            Package::HashFs(vfs) => vfs.read(&format!("/{name}")),
        }
    }
}

/// Fills the fields a manifest gives; the rest keeps its value.
fn apply_manifest(m: &mut ModPackage, text: &str) {
    for u in sii::parse(text, &mut |_| None) {
        if u.kind != "mod_package" {
            continue;
        }
        let get = |k: &str| {
            u.get(k)
                .map(|v| v.trim_matches('"').to_string())
                .filter(|v| !v.is_empty())
        };
        if let Some(v) = get("display_name") {
            m.name = v;
        }
        m.author = get("author").unwrap_or_default();
        m.version = get("package_version").unwrap_or_default();
        m.icon = get("icon").unwrap_or_default();
        m.description_file = get("description_file").unwrap_or_default();
        m.categories = u
            .all("category")
            .map(|v| v.trim_matches('"').to_string())
            .collect();
    }
}

/// Every package of the mod folder, by display name. A package that cannot be read is still listed
/// (under its file name), so the player can see it is there.
pub fn scan(mod_dir: &Path) -> Vec<ModPackage> {
    let Ok(entries) = std::fs::read_dir(mod_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let path = e.path();
        let ext = path
            .extension()
            .map(|x| x.to_string_lossy().to_ascii_lowercase());
        if !path.is_dir() && !matches!(ext.as_deref(), Some("scs" | "zip")) {
            continue;
        }
        let stem = if path.is_dir() {
            path.file_name()
        } else {
            path.file_stem()
        };
        let Some(id) = stem.map(|s| s.to_string_lossy().into_owned()) else {
            continue;
        };
        let mut m = ModPackage {
            name: id.clone(),
            id,
            path: path.clone(),
            ..Default::default()
        };
        if let Ok(bytes) = Package::open(&path).and_then(|p| p.read("manifest.sii")) {
            apply_manifest(
                &mut m,
                String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}'),
            );
        }
        out.push(m);
    }
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zip with stored entries, written by hand.
    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in files {
            let local = out.len() as u32;
            let size = (data.len() as u32).to_le_bytes();
            let name_len = (name.len() as u16).to_le_bytes();
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&[0; 14]);
            out.extend_from_slice(&size);
            out.extend_from_slice(&size);
            out.extend_from_slice(&name_len);
            out.extend_from_slice(&[0; 2]);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&[0; 16]);
            central.extend_from_slice(&size);
            central.extend_from_slice(&size);
            central.extend_from_slice(&name_len);
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&local.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let at = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&at.to_le_bytes());
        out.extend_from_slice(&[0; 2]);
        out
    }

    #[test]
    fn scans_zip_and_folder_mods() {
        let dir = std::env::temp_dir().join(format!("ots-modpack-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("loose")).unwrap();
        let manifest = b"SiiNunit\n{\nmod_package : .p\n{\n display_name: \"Zed Paint\"\n author: \"me\"\n category[]: \"truck\"\n category[]: \"paint_job\"\n icon: \"icon.jpg\"\n}\n}\n";
        std::fs::write(
            dir.join("z.scs"),
            zip(&[("manifest.sii", manifest), ("icon.jpg", b"jpg")]),
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), b"not a mod").unwrap();
        let mods = scan(&dir);
        assert_eq!(mods.len(), 2);
        assert_eq!(
            (mods[0].id.as_str(), mods[0].name.as_str()),
            ("loose", "loose")
        );
        assert_eq!(
            (mods[1].name.as_str(), mods[1].author.as_str()),
            ("Zed Paint", "me")
        );
        assert_eq!(mods[1].categories, ["truck", "paint_job"]);
        assert_eq!(
            Package::open(&mods[1].path)
                .unwrap()
                .read("icon.jpg")
                .unwrap(),
            b"jpg"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn damaged_zip_is_an_error() {
        assert!(zip_read(b"short", "manifest.sii").is_err());
        assert!(zip_read(&[0u8; 100], "manifest.sii").is_err());
    }
}

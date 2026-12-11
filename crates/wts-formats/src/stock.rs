//! Whole-map reader check: runs the sector, definition and prefab-descriptor
//! readers over every file of one stock map, straight from the archives. Used
//! to see what a new game or game version breaks before anything is cooked.
//!
//! Nothing is written; game data stays in the player's install.

use std::collections::{BTreeMap, BTreeSet};

use rw_scsmap::check::{MAP_EXTENSIONS, Summary, roundtrip_with};

use crate::vfs::Vfs;

#[derive(Debug, Default)]
pub struct MapCheck {
    /// Sector files (`.base`, `.aux`, `.snd`, `.data`, `.desc`, `.layer`,
    /// `.mbd`): parsed, written back and compared byte for byte.
    pub sectors: Summary,
    pub def_files: usize,
    pub def_units: usize,
    /// Units by type, over all of `def/world`.
    pub def_units_by_kind: BTreeMap<String, usize>,
    /// Definition files the unit reader got nothing from although they
    /// declare something, with their first characters (a non-text encoding
    /// shows here).
    pub def_empty: Vec<(String, String)>,
    /// Definition files that hold no units, only comments.
    pub def_comment_only: usize,
    pub ppd_total: usize,
    /// Prefab descriptors by format version, counted from their first field.
    pub ppd_by_version: BTreeMap<u32, usize>,
    /// (path, reason) for descriptors a definition names that are absent or
    /// do not parse.
    pub ppd_failed: Vec<(String, String)>,
    /// Orphaned version-0x13 `_cross` descriptors (path, first words): the
    /// BSN pack carries them beside the 0x17 files, nothing references them
    /// and the game does not load them, so they are named here instead of
    /// failing the check.
    pub ppd_orphans: Vec<(String, u32)>,
}

impl MapCheck {
    pub fn failures(&self) -> usize {
        self.sectors.files_failed + self.def_empty.len() + self.ppd_failed.len()
    }
}

/// `map/<name>.mbd` and every sector file under `map/<name>`, as tree paths.
pub fn map_files(vfs: &Vfs, name: &str) -> Vec<String> {
    let dir = format!("map/{name}");
    let mut out: Vec<String> = Vec::new();
    if vfs.contains(&format!("{dir}.mbd")) {
        out.push(format!("{dir}.mbd"));
    }
    let mut stack = vec![dir];
    while let Some(d) = stack.pop() {
        let (files, dirs) = vfs.list(&d);
        out.extend(
            files
                .into_iter()
                .filter(|f| {
                    f.rsplit_once('.')
                        .is_some_and(|(_, e)| MAP_EXTENSIONS.contains(&e))
                })
                .map(|f| format!("{d}/{f}")),
        );
        stack.extend(dirs.into_iter().map(|s| format!("{d}/{s}")));
    }
    out.sort();
    out
}

/// Runs every reader over the map `name` (`usa`, `europe`).
pub fn check_map(vfs: &Vfs, name: &str) -> MapCheck {
    let files = map_files(vfs, name);
    let mut out = MapCheck {
        sectors: roundtrip_with(&files, &|path| {
            vfs.read(path)
                .map_err(|e| std::io::Error::other(format!("{e:#}")))
        }),
        ..Default::default()
    };

    let mut ppds = BTreeSet::new();
    let mut stack = vec!["def/world".to_string()];
    let mut defs = Vec::new();
    while let Some(d) = stack.pop() {
        let (files, dirs) = vfs.list(&d);
        defs.extend(
            files
                .into_iter()
                .filter(|f| f.ends_with(".sii"))
                .map(|f| format!("{d}/{f}")),
        );
        stack.extend(dirs.into_iter().map(|s| format!("{d}/{s}")));
    }
    defs.sort();
    for f in &defs {
        let units = crate::defs::units(vfs, f);
        out.def_files += 1;
        out.def_units += units.len();
        if units.is_empty() {
            // Many stock files hold only comments. A file counts as unread
            // when a line outside `#` and `//` comments declares something.
            let bytes = vfs.read(f).unwrap_or_default();
            let text = String::from_utf8_lossy(&bytes);
            let declares = text
                .lines()
                .map(str::trim)
                .any(|l| !l.starts_with('#') && !l.starts_with("//") && l.contains(':'));
            if declares || !text.starts_with("SiiNunit") {
                out.def_empty
                    .push((f.clone(), text.chars().take(16).collect()));
            } else {
                out.def_comment_only += 1;
            }
        }
        for u in units {
            *out.def_units_by_kind.entry(u.kind.clone()).or_default() += 1;
            for (_, v) in &u.attributes {
                if v.to_ascii_lowercase().ends_with(".ppd") {
                    ppds.insert(v.to_ascii_lowercase());
                }
            }
        }
    }
    for p in ppds {
        out.ppd_total += 1;
        match vfs.read(&p) {
            Err(e) => out.ppd_failed.push((p, format!("{e:#}"))),
            Ok(b) => {
                if b.len() >= 4 {
                    *out.ppd_by_version
                        .entry(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                        .or_default() += 1;
                }
                match crate::ppd::parse(&b) {
                    Ok(_) => {}
                    Err(e) => {
                        // A 0x13 `_cross` descriptor in a pack that writes 0x17
                        // is an orphan the game leaves unloaded: name it, do
                        // not fail the map for it (the BSN pack's evidence).
                        if b.len() >= 4
                            && u32::from_le_bytes([b[0], b[1], b[2], b[3]]) == 0x13
                            && p.contains("_cross")
                        {
                            out.ppd_orphans.push((p, 0x13));
                        } else {
                            out.ppd_failed.push((p, format!("{e:?}")));
                        }
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::test_util::write_v1;

    /// A minimal descriptor of `version`: the 96-byte header with every
    /// table empty. Parses for the versions this reader lays out.
    fn bare_ppd(version: u32) -> Vec<u8> {
        let mut b = version.to_le_bytes().to_vec();
        b.resize(96, 0);
        b
    }

    #[test]
    fn orphaned_cross_ppds_are_named_not_failed() {
        let dir = std::env::temp_dir().join(format!("wts-stock-ppd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a =
            b"SiiNunit\n{\nprefab_model : prefab.a\n{\n\tprefab_desc: \"/prefab/a.ppd\"\n}\n}\n";
        let cross =
            b"SiiNunit\n{\nprefab_model : prefab.b\n{\n\tprefab_desc: \"/prefab/b_cross.ppd\"\n}\n}\n";
        write_v1(
            &dir,
            "base.scs",
            0,
            &[
                ("", true, true, b"*def\n".as_slice()),
                ("def", true, true, b"*world\n".as_slice()),
                ("def/world", true, true, b"*prefab\n".as_slice()),
                ("def/world/prefab", true, true, b"a.sii\nb.sii\n".as_slice()),
                ("def/world/prefab/a.sii", false, true, a.as_slice()),
                ("def/world/prefab/b.sii", false, true, cross.as_slice()),
                ("prefab", true, true, b"a.ppd\nb_cross.ppd\n".as_slice()),
                ("prefab/a.ppd", false, true, &bare_ppd(0x17)),
                ("prefab/b_cross.ppd", false, true, &bare_ppd(0x13)),
            ],
        );
        let vfs = Vfs::open(&dir).unwrap();
        let c = check_map(&vfs, "amitbsn");
        assert_eq!(c.ppd_total, 2);
        assert_eq!(c.ppd_by_version.get(&0x17), Some(&1));
        assert_eq!(c.ppd_by_version.get(&0x13), Some(&1));
        assert!(
            c.ppd_failed.is_empty(),
            "the orphan must not fail the map: {c:?}"
        );
        assert_eq!(
            c.ppd_orphans,
            vec![("/prefab/b_cross.ppd".to_string(), 0x13)]
        );
        assert_eq!(c.failures(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

//! A profile folder: `profile.sii`, `save/<slot>/{game,info}.sii`. The folder name is the
//! profile name hex-encoded (as the game names them).
//!
//! Writes: `game.sii` as plain BSII and `info.sii` as text. The game loads both (checked in
//! stock ATS 1.62 through rw-runner, 2026-12-07). `ScsC` is not written: the game checks its
//! HMAC and the key is not public.

use std::path::{Path, PathBuf};

use crate::{bsii::Document, container, game::GameSave, text::TextDoc};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("{0}: {1}")]
    Container(PathBuf, container::Error),
    #[error("{0}: {1}")]
    Bsii(PathBuf, crate::bsii::Error),
    #[error("{0}: not a binary save (text game.sii is read-only for now)")]
    NotBinary(PathBuf),
    #[error("{0}: no `{1}` in the file")]
    Missing(PathBuf, &'static str),
}

fn read(p: &Path) -> Result<container::Decoded, Error> {
    let b = std::fs::read(p).map_err(|e| Error::Io(p.into(), e))?;
    container::decode(&b).map_err(|e| Error::Container(p.into(), e))
}

/// Unescapes a quoted text string (`"..."`, `\"`, `\`, `\xNN`).
pub fn unquote(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix('"').and_then(|x| x.strip_suffix('"')).unwrap_or(s);
    let mut out = Vec::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            if b[i + 1] == b'x' && i + 3 < b.len() {
                if let Ok(v) = u8::from_str_radix(&s[i + 2..i + 4], 16) {
                    out.push(v);
                    i += 4;
                    continue;
                }
            }
            out.push(b[i + 1]);
            i += 2;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Profile data for the menu's profile picker.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub dir: PathBuf,
    pub name: String,
    pub company_name: String,
    /// `usa` or `europe`, from `map_path`.
    pub map: String,
    pub brand: String,
    pub experience: u64,
    pub distance_km: u64,
}

/// One save slot for the load screen.
#[derive(Debug, Clone, PartialEq)]
pub struct SaveSlot {
    /// Folder name under `save/`: `1`, `autosave`, `autosave_job_3`...
    pub slot: String,
    pub name: String,
    /// In-game minutes.
    pub game_time: u64,
    /// Unix seconds when written.
    pub file_time: u64,
}

impl Profile {
    pub fn open(dir: &Path) -> Result<Self, Error> {
        let p = dir.join("profile.sii");
        let d = read(&p)?;
        let t = TextDoc::parse(&String::from_utf8_lossy(&d.bytes));
        let u = t.unit("user_profile").ok_or(Error::Missing(p.clone(), "user_profile"))?;
        let get = |k| u.get(k).unwrap_or("");
        let map_path = unquote(get("map_path"));
        Ok(Profile {
            dir: dir.into(),
            name: unquote(get("profile_name")),
            company_name: unquote(get("company_name")),
            map: if map_path.contains("usa") { "usa".into() } else { "europe".into() },
            brand: get("brand").into(),
            experience: get("cached_experience").parse().unwrap_or(0),
            distance_km: get("cached_distance").parse().unwrap_or(0),
        })
    }

    /// Every profile folder under `<home>/profiles`.
    pub fn list(profiles: &Path) -> Vec<Profile> {
        let Ok(rd) = std::fs::read_dir(profiles) else { return vec![] };
        let mut v: Vec<Profile> = rd.flatten().filter_map(|e| Profile::open(&e.path()).ok()).collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    /// Save slots, newest first.
    pub fn saves(&self) -> Vec<SaveSlot> {
        let Ok(rd) = std::fs::read_dir(self.dir.join("save")) else { return vec![] };
        let mut v: Vec<SaveSlot> = rd
            .flatten()
            .filter_map(|e| {
                let slot = e.file_name().to_string_lossy().into_owned();
                let d = read(&e.path().join("info.sii")).ok()?;
                let t = TextDoc::parse(&String::from_utf8_lossy(&d.bytes));
                let u = t.unit("save_container")?;
                Some(SaveSlot {
                    slot,
                    name: unquote(u.get("name").unwrap_or("")),
                    game_time: u.get("time").and_then(|x| x.parse().ok()).unwrap_or(0),
                    file_time: u.get("file_time").and_then(|x| x.parse().ok()).unwrap_or(0),
                })
            })
            .collect();
        v.sort_by(|a, b| b.file_time.cmp(&a.file_time));
        v
    }

    /// `active_mods` of `profile.sii`, in file order: (package id, display name). Each entry is
    /// written `"id|Display name"` (SCS modding wiki, "Mod manager").
    pub fn active_mods(&self) -> Result<Vec<(String, String)>, Error> {
        let p = self.dir.join("profile.sii");
        let d = read(&p)?;
        let t = TextDoc::parse(&String::from_utf8_lossy(&d.bytes));
        let u = t.unit("user_profile").ok_or(Error::Missing(p, "user_profile"))?;
        Ok(u.array("active_mods")
            .into_iter()
            .map(|v| {
                let v = unquote(v);
                match v.split_once('|') {
                    Some((id, name)) => (id.to_string(), name.to_string()),
                    None => (v.clone(), v),
                }
            })
            .collect())
    }

    /// Rewrites `active_mods` (file order as given), leaving every other line as it was. The file
    /// is written as text, which the game reads.
    pub fn set_active_mods(&self, mods: &[(String, String)]) -> Result<(), Error> {
        let p = self.dir.join("profile.sii");
        let d = read(&p)?;
        let text = with_active_mods(&String::from_utf8_lossy(&d.bytes), mods).ok_or(Error::Missing(p.clone(), "user_profile"))?;
        write_atomic(&p, text.as_bytes())
    }

    pub fn load_game(&self, slot: &str) -> Result<GameSave, Error> {
        let p = self.dir.join("save").join(slot).join("game.sii");
        let d = read(&p)?;
        if !d.bytes.starts_with(b"BSII") {
            return Err(Error::NotBinary(p));
        }
        Ok(GameSave::new(Document::parse(&d.bytes).map_err(|e| Error::Bsii(p, e))?))
    }

    /// Writes `game` into `slot` (plain BSII) with an `info.sii` named `name`. Reuses the
    /// slot's existing `info.sii` (dependencies list) when there is one, else `template`'s.
    pub fn write_game(&self, slot: &str, template: &str, game: &GameSave, name: &str, now_unix: u64) -> Result<(), Error> {
        let dir = self.dir.join("save").join(slot);
        std::fs::create_dir_all(&dir).map_err(|e| Error::Io(dir.clone(), e))?;
        let src = [dir.join("info.sii"), self.dir.join("save").join(template).join("info.sii")]
            .into_iter()
            .find(|p| p.is_file())
            .ok_or(Error::Missing(dir.join("info.sii"), "info.sii template"))?;
        let d = read(&src)?;
        let mut info = TextDoc::parse(&String::from_utf8_lossy(&d.bytes));
        let ui = info.units.iter().position(|u| u.kind == "save_container").ok_or(Error::Missing(src.clone(), "save_container"))?;
        let sum = game.summary().ok();
        info.set(ui, "name", &crate::text::quote_str(name));
        info.set(ui, "time", &sum.as_ref().map_or(0, |s| s.game_time_min).to_string());
        info.set(ui, "file_time", &now_unix.to_string());
        // The load list shows the bank and xp from info.sii (menus-and-autosave.md 4.13).
        if let Some(s) = &sum {
            info.set(ui, "info_money_account", &s.money.to_string());
            info.set(ui, "info_players_experience", &s.xp.to_string());
        }
        write_atomic(&dir.join("game.sii"), &game.doc.to_bytes())?;
        write_atomic(&dir.join("info.sii"), info.to_string().as_bytes())?;
        Ok(())
    }

    /// The slot the next write of a rotating autosave set goes to (`autosave_drive`,
    /// `autosave_job`): ten folders, `base` and `base_1` to `base_9`; the first with no save,
    /// else the one with the oldest `file_time` (menus-and-autosave.md 4.12).
    pub fn next_rotating_slot(&self, base: &str) -> String {
        let names = (0..ROTATING_SLOTS).map(|i| if i == 0 { base.to_string() } else { format!("{base}_{i}") });
        let mut oldest: Option<(u64, String)> = None;
        for name in names {
            let info = self.dir.join("save").join(&name).join("info.sii");
            let Some(t) = read(&info).ok().map(|d| TextDoc::parse(&String::from_utf8_lossy(&d.bytes))) else { return name };
            let ft = t.unit("save_container").and_then(|u| u.get("file_time")).and_then(|x| x.parse().ok()).unwrap_or(0);
            if oldest.as_ref().is_none_or(|o| ft < o.0) {
                oldest = Some((ft, name));
            }
        }
        oldest.map_or_else(|| base.to_string(), |o| o.1)
    }
}

/// Slots in each rotating autosave set (menus-and-autosave.md 4.12).
pub const ROTATING_SLOTS: usize = 10;

/// `profile.sii` text with its `active_mods` array replaced. `None` without a `user_profile` unit.
fn with_active_mods(text: &str, mods: &[(String, String)]) -> Option<String> {
    let ours = |line: &str| {
        let key = line.split_once(':').map_or("", |(k, _)| k.trim());
        key == "active_mods" || key.strip_prefix("active_mods[").is_some_and(|k| k.ends_with(']'))
    };
    let mut array = format!(" active_mods: {}\n", mods.len());
    for (i, (id, name)) in mods.iter().enumerate() {
        array.push_str(&format!(" active_mods[{i}]: {}\n", crate::text::quote_str(&format!("{id}|{name}"))));
    }
    let mut out = String::with_capacity(text.len() + array.len());
    let (mut inside, mut found, mut written) = (false, false, false);
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        if !inside {
            inside = t.starts_with("user_profile") && t.ends_with('{');
            found |= inside;
        } else if ours(t) {
            if !written {
                out.push_str(&array);
                written = true;
            }
            continue;
        } else if t == "}" {
            if !written {
                out.push_str(&array);
                written = true;
            }
            inside = false;
        }
        out.push_str(line);
    }
    found.then_some(out)
}

fn write_atomic(p: &Path, bytes: &[u8]) -> Result<(), Error> {
    let tmp = p.with_extension("sii.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| Error::Io(tmp.clone(), e))?;
    std::fs::rename(&tmp, p).map_err(|e| Error::Io(p.into(), e))
}

/// Folder name the game uses for a profile name.
pub fn folder_name(profile_name: &str) -> String {
    profile_name.bytes().map(|b| format!("{b:02X}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_mods_replaced_in_place() {
        let text = "SiiNunit\n{\nuser_profile : _nameless.1 {\n face: empty\n active_mods: 1\n active_mods[0]: \"old|Old\"\n version: 6\n}\n\n}\n";
        let new = with_active_mods(text, &[("a".into(), "A one".into()), ("b".into(), "B".into())]).unwrap();
        assert!(new.contains(" active_mods: 2\n active_mods[0]: \"a|A one\"\n active_mods[1]: \"b|B\"\n version: 6\n"), "{new}");
        assert!(!new.contains("old"));
        assert_eq!(with_active_mods(&new, &[]).unwrap(), text.replace(" active_mods: 1\n active_mods[0]: \"old|Old\"\n", " active_mods: 0\n"));
        assert!(with_active_mods("SiiNunit\n{\n}\n", &[]).is_none());
    }
}

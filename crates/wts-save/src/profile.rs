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
    #[error("{0}: {1}")]
    Game(PathBuf, crate::game::Error),
    #[error("{0}: no `{1}` in the file")]
    Missing(PathBuf, &'static str),
    #[error("a profile named {0:?} already exists")]
    Exists(String),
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
                // Bytes, not a str slice: the window may end inside a multi-byte character.
                let hex = |c: u8| (c as char).to_digit(16);
                if let (Some(h), Some(l)) = (hex(b[i + 2]), hex(b[i + 3])) {
                    out.push((h * 16 + l) as u8);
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

/// What the New Career screens collect (`profile_create.sii`: driver page and settings page).
#[derive(Debug, Clone, PartialEq)]
pub struct NewProfile {
    pub name: String,
    /// File name of the chosen face picture (`/material/ui/driver/<face>.mat`).
    pub face: u32,
    pub male: bool,
    /// `/map/usa.mbd`: the map module chosen on the settings page.
    pub map_path: String,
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
            brand: unquote(get("brand")),
            experience: get("cached_experience").parse().unwrap_or(0),
            distance_km: get("cached_distance").parse().unwrap_or(0),
        })
    }

    /// Creates the profile folder with the `profile.sii` stock writes on Confirm (new-game spec 2.5): no
    /// brand, company or logo yet, empty `user_data`, `active_mods` 0, `version` 6. The folder name is the
    /// hex of the name; a name that is already taken (compared byte for byte) is refused. Written as text,
    /// which the game reads (`ScsC` needs a key that is not public).
    pub fn create(profiles: &Path, new: &NewProfile, now_unix: u64) -> Result<Profile, Error> {
        let dir = profiles.join(folder_name(&new.name));
        if dir.exists() {
            return Err(Error::Exists(new.name.clone()));
        }
        std::fs::create_dir_all(dir.join("save")).map_err(|e| Error::Io(dir.clone(), e))?;
        write_atomic(&dir.join("profile.sii"), new_profile_text(new, now_unix).as_bytes())?;
        // A new profile has not been through the Input Wizard (spec new-game.md 10.17).
        write_atomic(&dir.join("config_local.cfg"), b"uset g_input_configured \"0\"
")?;
        Profile::open(&dir)
    }

    /// Whether the Input Wizard has run for this profile: `g_input_configured` of `config_local.cfg` is "1".
    pub fn input_configured(&self) -> bool {
        std::fs::read_to_string(self.dir.join("config_local.cfg")).is_ok_and(|t| t.lines().any(|l| l.contains("g_input_configured") && l.contains("\"1\"")))
    }

    /// Records that the Input Wizard ran (or was skipped).
    pub fn set_input_configured(&self) -> Result<(), Error> {
        let path = self.dir.join("config_local.cfg");
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let mut text: String = old.lines().filter(|l| !l.contains("g_input_configured")).map(|l| format!("{l}
")).collect();
        text.push_str("uset g_input_configured \"1\"
");
        write_atomic(&path, text.as_bytes())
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
        // The clock alone: a summary fails on any missing unit or field and would write 0.
        let game_time = game.game_time().map_err(|e| Error::Game(dir.join("game.sii"), e))?;
        let sum = game.summary().ok();
        let mirrors = game.profile_mirrors().ok();
        info.set(ui, "name", &crate::text::quote_str(name));
        info.set(ui, "time", &game_time.to_string());
        info.set(ui, "file_time", &now_unix.to_string());
        // The load list shows the bank and xp from info.sii (menus-and-autosave.md 4.13); the xp is
        // truck plus bus xp (save-format.md 9.2).
        if let Some(s) = &sum {
            info.set(ui, "info_money_account", &s.money.to_string());
            let xp = mirrors.as_ref().map_or(i64::from(s.xp), |m| m.experience + m.bus_experience);
            info.set(ui, "info_players_experience", &xp.to_string());
        }
        write_atomic(&dir.join("game.sii"), &game.doc.to_bytes())?;
        write_atomic(&dir.join("info.sii"), info.to_string().as_bytes())?;
        // Every game save refreshes the profile's mirror of the career (save-format.md 9.1 row 4, 9.2).
        if let Some(m) = &mirrors {
            let p = self.dir.join("profile.sii");
            let d = read(&p)?;
            let text = with_mirrors(&String::from_utf8_lossy(&d.bytes), m, now_unix).ok_or(Error::Missing(p.clone(), "user_profile"))?;
            write_atomic(&p, text.as_bytes())?;
        }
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

/// `profile.sii` text with the career mirror fields of save-format.md 9.2 set from `m`; every other
/// line stays as it was. Fields the file does not have are not added. `customization` keeps the larger
/// of its old value and the game time. `None` without a `user_profile` unit.
fn with_mirrors(text: &str, m: &crate::game::ProfileMirrors, now_unix: u64) -> Option<String> {
    let mut doc = TextDoc::parse(text);
    let ui = doc.units.iter().position(|u| u.kind == "user_profile")?;
    let old_custom: i64 = doc.units[ui].get("customization").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut set = |k: &str, v: String| {
        doc.set(ui, k, &v);
    };
    set("cached_experience", m.experience.to_string());
    if let Some(v) = m.distance_km {
        set("cached_distance", v.to_string());
    }
    set("customization", old_custom.max(m.game_time).to_string());
    for (i, r) in m.relations.iter().enumerate() {
        set(&format!("cached_stats[{i}]"), r.to_string());
    }
    if let Some(v) = m.jobs_done {
        set("user_data[5]", v.to_string());
    }
    set("user_data[6]", m.trucks.to_string());
    set("user_data[7]", m.small_garages.to_string());
    set("user_data[8]", m.large_garages.to_string());
    if let Some(v) = m.game_minutes {
        set("user_data[9]", v.to_string());
    }
    if let Some(v) = m.real_minutes {
        set("user_data[10]", v.to_string());
    }
    set("user_data[16]", m.trailers.to_string());
    set("save_time", now_unix.to_string());
    Some(doc.to_string())
}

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

/// The text of a fresh `profile.sii`, in the order the game writes its fields.
fn new_profile_text(n: &NewProfile, now_unix: u64) -> String {
    let mut t = String::from("SiiNunit
{
");
    // The unit name is a random 64-bit id in stock; the time and face make ours unique per profile.
    let id = (now_unix << 16 ^ u64::from(n.face) << 1 ^ u64::from(n.male)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    t.push_str(&format!("user_profile : {} {{
", crate::bsii::nameless_text(id)));
    t.push_str(&format!(" face: {}
 brand: \"\"
 map_path: {}
 logo: \"\"
 company_name: \"\"
 male: {}
 cached_experience: 0
 cached_distance: 0
", n.face, crate::text::quote_str(&n.map_path), n.male));
    t.push_str(" user_data: 22
");
    for i in 0..22 {
        t.push_str(&format!(" user_data[{i}]: {}
", if i == 20 { "0" } else { "\"\"" }));
    }
    t.push_str(" active_mods: 0
 customization: 0
 cached_stats: 20
");
    for i in 0..20 {
        t.push_str(&format!(" cached_stats[{i}]: 0
"));
    }
    t.push_str(" cached_discovery: 800
");
    for i in 0..800 {
        t.push_str(&format!(" cached_discovery[{i}]: 0
"));
    }
    t.push_str(&format!(" version: 6
 online_user_name: \"\"
 online_password: \"\"
 profile_name: {}
 creation_time: {now_unix}
 save_time: {now_unix}
}}

}}
", crate::text::quote_str(&n.name)));
    t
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

    /// The mirror refresh changes only the mapped lines, keeps a counter the save lacks, and never
    /// lowers `customization`.
    #[test]
    fn mirrors_change_only_their_lines() {
        let text = new_profile_text(&NewProfile { name: "M".into(), face: 0, male: true, map_path: "/map/usa.mbd".into() }, 5);
        let text = text.replace(" customization: 0", " customization: 900");
        let m = crate::game::ProfileMirrors {
            experience: 120,
            distance_km: Some(44),
            game_time: 700,
            relations: vec![7; 20],
            jobs_done: Some(1),
            small_garages: 1,
            game_minutes: None,
            real_minutes: Some(3),
            ..Default::default()
        };
        let out = with_mirrors(&text, &m, 1_796_000_000).unwrap();
        let doc = TextDoc::parse(&out);
        let u = doc.unit("user_profile").unwrap();
        for (k, v) in [("cached_experience", "120"), ("cached_distance", "44"), ("customization", "900"), ("cached_stats[19]", "7"), ("user_data[5]", "1"), ("user_data[7]", "1"), ("user_data[10]", "3"), ("save_time", "1796000000")] {
            assert_eq!(u.get(k), Some(v), "{k}");
        }
        let before = TextDoc::parse(&text);
        assert_eq!(u.get("user_data[9]"), before.unit("user_profile").unwrap().get("user_data[9]"));
        assert_eq!(out.lines().count(), text.lines().count());
        let changed = out.lines().zip(text.lines()).filter(|(a, b)| a != b).count();
        assert!(changed <= 30, "{changed} lines changed");
    }

    #[test]
    fn new_profile_reads_back_and_refuses_a_second_one() {
        let dir = std::env::temp_dir().join(format!("wts-save-create-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = NewProfile { name: "Test Driver".into(), face: 10, male: false, map_path: "/map/usa.mbd".into() };
        let p = Profile::create(&dir, &new, 1_796_659_578).unwrap();
        assert_eq!((p.name.as_str(), p.map.as_str(), p.experience, p.brand.as_str()), ("Test Driver", "usa", 0, ""));
        assert!(p.dir.ends_with(folder_name("Test Driver")));
        assert!(p.saves().is_empty());
        assert_eq!(p.active_mods().unwrap(), vec![]);
        assert!(!p.input_configured());
        p.set_input_configured().unwrap();
        assert!(p.input_configured());
        assert!(matches!(Profile::create(&dir, &new, 1), Err(Error::Exists(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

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

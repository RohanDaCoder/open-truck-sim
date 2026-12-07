//! Save and load `ots play` state behind `--save <file>` and `--load <file>` (docs/saves.md).
//!
//! Saves the truck (`name`, `position`, `orientation`, `heading`, `velocity`,
//! `angular_velocity`, `gear`, `range`, `rpm`, `engine_running`, `brake_temp`,
//! `steer`, `parking_brake`, `odometer_m`), optional trailer (`cargo_kg`,
//! `coupled`, `position`, `orientation`), clock (`hours`, `rate`), weather,
//! active freight job & destination, headlights, and camera view to JSON.
//!
//! Quick-save (`F6`) spawns a detached writer thread so the main frame thread
//! never blocks on disk I/O; steady frames do zero work and allocate nothing.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use wts_drive::{Range, ResumeState, TrailerState, TruckState};

use crate::take;

/// On-disk save schema version.
pub const SAVE_VERSION: u32 = 2;

fn default_range() -> String {
    "D".into()
}

fn default_true() -> bool {
    true
}

/// Default path for `F6` quick-save when `--save` was not passed.
pub const DEFAULT_SAVE: &str = "run/quicksave.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveState {
    pub version: u32,
    pub map: String,
    pub truck: TruckSave,
    pub trailer: Option<TrailerSave>,
    pub clock: ClockSave,
    pub headlights: bool,
    pub view: String,
    #[serde(default)]
    pub weather: Option<String>,
    #[serde(default)]
    pub job: Option<JobSave>,
    #[serde(default)]
    pub destination: Option<DestinationSave>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TruckSave {
    pub name: String,
    pub position: [f64; 3],
    pub orientation: [f32; 4],
    pub heading: [f64; 2],
    pub velocity: [f32; 3],
    #[serde(default)]
    pub angular_velocity: [f32; 3],
    pub gear: i32,
    #[serde(default = "default_range")]
    pub range: String,
    pub rpm: f32,
    #[serde(default = "default_true")]
    pub engine_running: bool,
    #[serde(default)]
    pub brake_temp: Option<f32>,
    #[serde(default)]
    pub steer: f32,
    pub parking_brake: bool,
    pub odometer_m: f64,
}

impl TruckSave {
    /// Builds a [`ResumeState`] for [`wts_drive::Truck::restore`].
    pub fn to_resume_state(&self) -> ResumeState {
        ResumeState {
            orientation: self.orientation,
            velocity: self.velocity,
            angular_velocity: self.angular_velocity,
            gear: self.gear,
            range: parse_range(&self.range),
            rpm: self.rpm,
            stalled: !self.engine_running,
            brake_temp: self.brake_temp.unwrap_or(30.0),
            steer: self.steer,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobSave {
    pub city: String,
    pub seed: u64,
    pub offer: usize,
    pub stage: String,
    pub driven_m: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DestinationSave {
    pub name: String,
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub company: Option<String>,
    pub position: [f64; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrailerSave {
    pub cargo_kg: f32,
    pub coupled: bool,
    pub position: [f64; 3],
    pub orientation: [f32; 4],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClockSave {
    pub hours: Option<f32>,
    pub rate: f32,
}

pub struct SaveHook {
    pub save_path: Option<PathBuf>,
    pub loaded: Option<SaveState>,
}

impl SaveHook {
    pub const HELP: &'static str = "\
--save FILE      save play state on exit (and with F6) to FILE (e.g. run/save.json)
--load FILE      restore truck, trailer, position and clock from FILE
";

    /// Takes `--save FILE` and `--load FILE` out of `args`, reading `--load` immediately.
    pub fn take(args: &mut Vec<String>) -> Result<Self> {
        let save_path = take(args, "--save").map(PathBuf::from);
        let loaded = take(args, "--load")
            .map(|p| load_file(Path::new(&p)))
            .transpose()?;
        Ok(Self { save_path, loaded })
    }

    /// Writes `state` synchronously (used once on exit).
    pub fn save_on_exit(&self, state: &SaveState) {
        let Some(path) = &self.save_path else { return };
        match write_atomic(path, state) {
            Ok(()) => println!("save: wrote {}", path.display()),
            Err(e) => eprintln!("save: failed to write {}: {e:#}", path.display()),
        }
    }

    /// Spawns a background thread for `F6` quick-save so the frame loop never blocks.
    pub fn spawn_quick_save(&self, state: SaveState) {
        let path = self
            .save_path
            .clone()
            .unwrap_or_else(|| PathBuf::from(DEFAULT_SAVE));
        let _ = std::thread::Builder::new()
            .name("play-save".into())
            .spawn(move || match write_atomic(&path, &state) {
                Ok(()) => println!("save: quick-saved {}", path.display()),
                Err(e) => eprintln!("save: quick-save {} failed: {e:#}", path.display()),
            });
    }
}

/// Extracts the unit XZ forward heading `(x, z)` from a chassis quaternion.
pub fn heading_from_orientation(q: [f32; 4]) -> [f64; 2] {
    let fwd = Quat::from_array(q) * Vec3::NEG_Z;
    let len = f64::from(fwd.x).hypot(f64::from(fwd.z));
    if len > 1e-6 {
        [f64::from(fwd.x) / len, f64::from(fwd.z) / len]
    } else {
        [0.0, -1.0]
    }
}

pub fn range_str(r: Range) -> &'static str {
    match r {
        Range::Reverse => "R",
        Range::Neutral => "N",
        Range::Drive => "D",
    }
}

pub fn parse_range(s: &str) -> Range {
    match s.trim() {
        "R" | "r" => Range::Reverse,
        "N" | "n" => Range::Neutral,
        _ => Range::Drive,
    }
}

/// Captures a [`SaveState`] snapshot from the current simulation state.
#[allow(clippy::too_many_arguments)]
pub fn snapshot(
    map: &str,
    truck_name: &str,
    cur: &TruckState,
    resume: &ResumeState,
    odometer_m: f64,
    trailer: Option<(f32, &TrailerState, bool)>,
    hours: Option<f32>,
    clock_rate: f32,
    headlights: bool,
    interior: bool,
    weather: &str,
    job_dest: Option<(JobSave, DestinationSave)>,
) -> SaveState {
    let (job, destination) = match job_dest {
        Some((j, d)) => (Some(j), Some(d)),
        None => (None, None),
    };
    SaveState {
        version: SAVE_VERSION,
        map: map.to_string(),
        truck: TruckSave {
            name: truck_name.to_string(),
            position: cur.position,
            orientation: cur.orientation,
            heading: heading_from_orientation(cur.orientation),
            velocity: cur.velocity,
            angular_velocity: cur.angular_velocity,
            gear: cur.gear,
            range: range_str(resume.range).into(),
            rpm: cur.rpm,
            engine_running: !resume.stalled,
            brake_temp: Some(resume.brake_temp),
            steer: resume.steer,
            parking_brake: cur.flags & 2 != 0,
            odometer_m,
        },
        trailer: trailer.map(|(cargo_kg, ts, coupled)| TrailerSave {
            cargo_kg,
            coupled,
            position: ts.position,
            orientation: ts.orientation,
        }),
        clock: ClockSave {
            hours,
            rate: clock_rate,
        },
        headlights,
        view: if interior {
            "interior".into()
        } else {
            "chase".into()
        },
        weather: Some(weather.to_string()),
        job,
        destination,
    }
}

/// Reads and validates a saved state file (supports v1 and v2).
pub fn load_file(path: &Path) -> Result<SaveState> {
    let bytes = std::fs::read(path).with_context(|| format!("read save {}", path.display()))?;
    let s: SaveState =
        serde_json::from_slice(&bytes).with_context(|| format!("parse save {}", path.display()))?;
    if s.version != 1 && s.version != SAVE_VERSION {
        bail!(
            "save {}: unsupported version {} (want 1 or {})",
            path.display(),
            s.version,
            SAVE_VERSION
        );
    }
    if !s.truck.position.iter().all(|v| v.is_finite()) {
        bail!("save {}: invalid truck position", path.display());
    }
    Ok(s)
}

/// Writes `state` to a temporary sibling file and renames it atomically into place.
pub fn write_atomic(path: &Path, state: &SaveState) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_vec_pretty(state)?;
    std::fs::write(&tmp, &json).with_context(|| format!("write {}", tmp.display()))?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path)
        .with_context(|| format!("rename {} -> {}", tmp.display(), path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("ots_save_test_{}_{name}.json", std::process::id()));
        p
    }

    #[test]
    fn round_trip_with_coupled_and_uncoupled_trailer() {
        let p = temp_path("rt");
        let cur = TruckState {
            position: [-95851.8, 23.5, 12555.4],
            orientation: Quat::from_rotation_y(-1.1).to_array(),
            velocity: [11.5, 0.0, -5.7],
            angular_velocity: [0.0, 0.04, 0.0],
            gear: 11,
            rpm: 1420.0,
            flags: 2,
            ..TruckState::default()
        };
        let resume = ResumeState {
            orientation: cur.orientation,
            velocity: cur.velocity,
            angular_velocity: cur.angular_velocity,
            gear: cur.gear,
            range: Range::Drive,
            rpm: cur.rpm,
            stalled: false,
            brake_temp: 44.5,
            steer: -0.18,
        };
        let ts = TrailerState {
            position: [-95860.0, 23.5, 12560.0],
            orientation: Quat::from_rotation_y(-1.05).to_array(),
            ..TrailerState::default()
        };
        let job = (
            JobSave {
                city: "barstow".into(),
                seed: 0,
                offer: 9,
                stage: "driving".into(),
                driven_m: 312.0,
            },
            DestinationSave {
                name: "American Lines".into(),
                city: Some("barstow".into()),
                company: Some("aml_rail_wrk".into()),
                position: [-95200.0, 23.0, 12100.0],
            },
        );
        let s1 = snapshot(
            "usa",
            "kenworth.w900",
            &cur,
            &resume,
            421.5,
            Some((12_000.0, &ts, false)),
            Some(18.5),
            0.1,
            true,
            true,
            "rain",
            Some(job),
        );
        write_atomic(&p, &s1).unwrap();
        let s2 = load_file(&p).unwrap();
        assert_eq!(s1, s2);
        assert_eq!(s2.trailer.as_ref().map(|t| t.coupled), Some(false));
        assert_eq!(s2.clock.hours, Some(18.5));
        assert_eq!(s2.weather.as_deref(), Some("rain"));
        assert_eq!(s2.job.as_ref().map(|j| j.offer), Some(9));
        let r2 = s2.truck.to_resume_state();
        assert_eq!(r2.gear, 11);
        assert!((r2.brake_temp - 44.5).abs() < 1e-4);
        assert!((r2.steer + 0.18).abs() < 1e-4);

        // Overwrite atomically with coupled trailer, no job, stalled engine, and no clock.
        let stalled = ResumeState {
            range: Range::Reverse,
            stalled: true,
            ..resume
        };
        let s3 = snapshot(
            "usa",
            "kenworth.w900",
            &cur,
            &stalled,
            500.0,
            Some((0.0, &ts, true)),
            None,
            0.1,
            false,
            false,
            "clear",
            None,
        );
        write_atomic(&p, &s3).unwrap();
        let s4 = load_file(&p).unwrap();
        assert_eq!(s3, s4);
        assert!(!s4.truck.engine_running);
        assert_eq!(s4.truck.to_resume_state().range, Range::Reverse);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn loads_v1_save_with_defaults() {
        let p = temp_path("v1");
        let v1_json = r#"{
          "version": 1,
          "map": "usa",
          "truck": {
            "name": "kenworth.w900",
            "position": [-95850.0, 23.5, 12557.0],
            "orientation": [0.0, 0.0, 0.0, 1.0],
            "heading": [0.9, -0.4],
            "velocity": [0.0, 0.0, 0.0],
            "gear": 0,
            "rpm": 600.0,
            "parking_brake": false,
            "odometer_m": 12.0
          },
          "trailer": null,
          "clock": { "hours": 13.0, "rate": 0.0 },
          "headlights": false,
          "view": "chase"
        }"#;
        std::fs::write(&p, v1_json).unwrap();
        let s = load_file(&p).unwrap();
        assert_eq!(s.version, 1);
        assert!(s.truck.engine_running);
        assert_eq!(s.truck.range, "D");
        assert!(s.weather.is_none());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn rejects_missing_or_wrong_version_save() {
        let missing = temp_path("missing");
        assert!(load_file(&missing).is_err());

        let bad_ver = temp_path("badver");
        let cur = TruckState::default();
        let mut s = snapshot(
            "usa",
            "kenworth.w900",
            &cur,
            &ResumeState::default(),
            0.0,
            None,
            None,
            0.1,
            false,
            false,
            "clear",
            None,
        );
        s.version = 99;
        write_atomic(&bad_ver, &s).unwrap();
        assert!(load_file(&bad_ver).is_err());
        let _ = std::fs::remove_file(&bad_ver);
    }

    #[test]
    fn heading_matches_yaw_convention() {
        // Heading (0.903, -0.430) -> standing yaw = (-hx).atan2(-hz)
        let hx = 0.903_f64;
        let hz = -0.430_f64;
        let len = hx.hypot(hz);
        let (ux, uz) = (hx / len, hz / len);
        let yaw = (-ux as f32).atan2(-uz as f32);
        let q = Quat::from_rotation_y(yaw).to_array();
        let out = heading_from_orientation(q);
        assert!((out[0] - ux).abs() < 1e-5 && (out[1] - uz).abs() < 1e-5);
    }
}

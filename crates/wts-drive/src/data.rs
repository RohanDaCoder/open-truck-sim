//! A truck's numbers, read at run time from the player's own game files.
//!
//! Everything here comes from the `.sii` definition files and the chassis and
//! tire models of the local install: nothing is stored in the repo.
//!
//! Sources (public):
//! - `.sii` units: SCS modding wiki, "Units" and "Documentation/Engine/Units"
//!   pages for `accessory_chassis_data`, `accessory_engine_data`,
//!   `accessory_transmission_data` and `physics_data`.
//! - `.pmg` header, part table and locators (version 0x15): SCS modding wiki
//!   "PMG" page and the open ConverterPIX project. A locator record is 44
//!   bytes: name token, position, scale, rotation, hookup offset.
//!
//! What the files do not hold, and is therefore assumed elsewhere in this
//! crate (see [`crate::truck::Tuning`]): centre-of-mass height, inertia,
//! spring and damper rates, tire curve, engine inertia and friction, brake
//! torque.

use anyhow::{Context, Result, bail, ensure};
use wts_formats::defs::units;
use wts_formats::model::Descriptor;
use wts_formats::sii::Unit;
use wts_formats::vfs::Vfs;

/// One axle. Positions are in the chassis model frame: +X right, +Y up,
/// -Z forward, origin on the ground under the truck.
#[derive(Debug, Clone, PartialEq)]
pub struct AxleSpec {
    /// Wheel centre: distance along Z (negative is ahead of the origin).
    pub z: f32,
    /// Wheel centre height at kerb weight.
    pub y: f32,
    /// Half the distance between the left and right wheel locators.
    pub half_track: f32,
    /// Tire radius, from the tire model's box.
    pub radius: f32,
    /// Two tires a side (from the tire model's width).
    pub dual: bool,
    pub powered: bool,
    pub steered: bool,
    /// `kerb_weight[]`: mass carried by this axle with the truck empty, kg.
    pub kerb_load_kg: f32,
    /// `residual_travel[]`, metres. Used as the bump travel left at kerb weight.
    pub residual_travel: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngineSpec {
    pub name: String,
    /// `torque`: peak torque, N m.
    pub torque_nm: f32,
    /// `torque_curve[]`: (rpm, fraction of peak), rising rpm.
    pub curve: Vec<(f32, f32)>,
    pub rpm_idle: f32,
    pub rpm_limit: f32,
    pub rpm_limit_neutral: f32,
    /// `rpm_range_power`: where the engine makes its power, used for full-throttle shifts.
    pub rpm_range_power: (f32, f32),
    /// `rpm_range_high_gear`: the cruising band, used for light-throttle shifts.
    pub rpm_range_high_gear: (f32, f32),
    /// `engine_brake`: strength of the engine brake (not used yet).
    pub engine_brake: f32,
}

impl EngineSpec {
    /// Full-throttle torque at `rpm`, N m (linear between curve points).
    pub fn torque_at(&self, rpm: f32) -> f32 {
        let c = &self.curve;
        let Some(first) = c.first() else { return self.torque_nm };
        if rpm <= first.0 {
            return first.1 * self.torque_nm;
        }
        for w in c.windows(2) {
            if rpm <= w[1].0 {
                let t = (rpm - w[0].0) / (w[1].0 - w[0].0).max(1e-3);
                return (w[0].1 + (w[1].1 - w[0].1) * t) * self.torque_nm;
            }
        }
        c[c.len() - 1].1 * self.torque_nm
    }

    /// Lowest rpm at which the curve is at its highest.
    pub fn peak_torque_rpm(&self) -> f32 {
        let top = self.curve.iter().map(|p| p.1).fold(0.0, f32::max);
        self.curve.iter().find(|p| p.1 >= top).map_or(self.rpm_idle * 1.7, |p| p.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GearboxSpec {
    pub name: String,
    /// `ratios_forward[]`, first gear first.
    pub forward: Vec<f32>,
    /// `ratios_reverse[]`, negative.
    pub reverse: Vec<f32>,
    /// `differential_ratio`.
    pub final_drive: f32,
}

/// Values of `def/vehicle/physics.sii` this crate uses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsSii {
    /// `air_resistance`: drag force is this times speed squared (N, m/s).
    pub air_resistance: f32,
    /// `brake_balance`: front brakes are stronger by this factor.
    pub brake_balance: f32,
    /// `brake_torque_factor`.
    pub brake_torque_factor: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TruckSpec {
    /// Folder name under `def/vehicle/truck`, for example `peterbilt.579`.
    pub truck: String,
    pub chassis: String,
    /// Sum of the axle kerb weights, kg.
    pub mass_kg: f32,
    /// Front axle first.
    pub axles: Vec<AxleSpec>,
    pub engine: EngineSpec,
    pub gearbox: GearboxSpec,
    pub physics: PhysicsSii,
    /// Box of the chassis model (model frame).
    pub body_min: [f32; 3],
    pub body_max: [f32; 3],
    /// Things the loader had to guess; shown by `drive_test`.
    pub notes: Vec<String>,
}

fn unit(vfs: &Vfs, path: &str, kind: &str) -> Result<Unit> {
    units(vfs, path).into_iter().find(|u| u.kind == kind).with_context(|| format!("{path}: no {kind} unit"))
}

fn num(u: &Unit, key: &str) -> Result<f32> {
    let v = u.get(key).with_context(|| format!("{}: no '{key}'", u.name))?;
    v.trim().parse::<f32>().with_context(|| format!("{}: {key} = '{v}'", u.name))
}

fn pair(text: &str) -> Option<(f32, f32)> {
    let (a, b) = text.trim().trim_start_matches('(').trim_end_matches(')').split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn nums(u: &Unit, key: &str) -> Vec<f32> {
    u.all(key).filter_map(|v| v.trim().parse().ok()).collect()
}

fn u32_at(b: &[u8], at: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(b.get(at..at + 4).context("pmg cut short")?.try_into()?) as usize)
}

fn f32x3(b: &[u8], at: usize) -> Result<[f32; 3]> {
    let s = b.get(at..at + 12).context("pmg cut short")?;
    Ok([0, 4, 8].map(|o| f32::from_le_bytes([s[o], s[o + 1], s[o + 2], s[o + 3]])))
}

const PMG_MAGIC: usize = u32::from_le_bytes([0x15, b'g', b'm', b'P']) as usize;

/// Box of a model, from its `.pmg` header.
fn model_box(vfs: &Vfs, pmd: &str) -> Result<([f32; 3], [f32; 3])> {
    let pmg = vfs.read(&format!("{}.pmg", pmd.trim_start_matches('/').trim_end_matches(".pmd")))?;
    ensure!(u32_at(&pmg, 0)? == PMG_MAGIC, "{pmd}: not a 0x15 pmg");
    Ok((f32x3(&pmg, 0x30)?, f32x3(&pmg, 0x3c)?))
}

struct Locator {
    name: String,
    pos: [f32; 3],
    /// Whether a part the chassis variant shows holds it.
    shown: bool,
}

/// Locators of a model with whether `variant` shows their part.
fn locators(vfs: &Vfs, pmd_path: &str, variant: &str) -> Result<Vec<Locator>> {
    let stem = pmd_path.trim_start_matches('/').trim_end_matches(".pmd");
    let pmd = vfs.read(&format!("{stem}.pmd"))?;
    let pmg = vfs.read(&format!("{stem}.pmg"))?;
    ensure!(u32_at(&pmg, 0)? == PMG_MAGIC, "{pmd_path}: not a 0x15 pmg");
    let desc = Descriptor::parse(&pmd)?;
    let variant_index = desc.variants.iter().position(|&v| v == wts_formats::token(variant));
    let (part_count, locator_count) = (u32_at(&pmg, 8)?, u32_at(&pmg, 0x14)?);
    let (part_off, locator_off) = (u32_at(&pmg, 0x4c)?, u32_at(&pmg, 0x50)?);
    let mut shown = vec![variant_index.is_none(); locator_count];
    if let Some(vi) = variant_index {
        for part in 0..part_count {
            let p = part_off + part * 24;
            let (n, first) = (u32_at(&pmg, p + 16)?, u32_at(&pmg, p + 20)?);
            if desc.visible.get(vi).and_then(|v| v.get(part)).copied().unwrap_or(true) {
                for s in shown.iter_mut().skip(first).take(n) {
                    *s = true;
                }
            }
        }
    }
    let mut out = Vec::with_capacity(locator_count);
    for (i, &shown) in shown.iter().enumerate() {
        let o = locator_off + i * 44;
        let name = wts_formats::token_text(u64::from_le_bytes(pmg.get(o..o + 8).context("pmg cut short")?.try_into()?));
        out.push(Locator { name, pos: f32x3(&pmg, o + 8)?, shown });
    }
    Ok(out)
}

/// Picks a definition file: `want` (file stem) if given, else the truck's
/// `fallback[]` entry for `slot`, else the first file of the folder.
fn pick(vfs: &Vfs, base: &str, data: &Unit, slot: &str, want: Option<&str>) -> Result<String> {
    let dir = format!("{base}/{slot}");
    if let Some(w) = want {
        return Ok(format!("{dir}/{w}.sii"));
    }
    if let Some(f) = data.all("fallback").filter_map(|f| f.split_once('|')).find(|(s, _)| *s == slot) {
        return Ok(format!("{dir}/{}", f.1));
    }
    let (mut files, _) = vfs.list(&dir);
    files.retain(|f| f.ends_with(".sii"));
    files.sort();
    files.first().map(|f| format!("{dir}/{f}")).with_context(|| format!("{dir}: no definitions"))
}

/// Which parts to load. `None` takes the truck's own fallback part.
#[derive(Debug, Clone, Default)]
pub struct TruckChoice<'a> {
    /// Folder under `def/vehicle/truck`.
    pub truck: &'a str,
    pub chassis: Option<&'a str>,
    pub engine: Option<&'a str>,
    pub transmission: Option<&'a str>,
}

impl TruckSpec {
    /// Reads a stock truck from the game files behind `vfs`.
    pub fn load(vfs: &Vfs, choice: &TruckChoice<'_>) -> Result<TruckSpec> {
        let base = format!("def/vehicle/truck/{}", choice.truck);
        let data = unit(vfs, &format!("{base}/data.sii"), "accessory_truck_data")?;
        let mut notes = Vec::new();

        let chassis_path = pick(vfs, &base, &data, "chassis", choice.chassis)?;
        let chassis = unit(vfs, &chassis_path, "accessory_chassis_data")?;
        let kerb = nums(&chassis, "kerb_weight");
        let residual = nums(&chassis, "residual_travel");
        let powered: Vec<bool> = chassis.all("powered_axle").map(|v| v.trim() == "true").collect();
        ensure!(kerb.len() >= 2, "{chassis_path}: {} kerb weights", kerb.len());
        let model = chassis.get("model").with_context(|| format!("{chassis_path}: no model"))?;
        let variant = chassis.get("variant").unwrap_or("default");
        let (body_min, body_max) = model_box(vfs, model)?;

        // Wheel locators are `wheel_f_<n>` / `wheel_r_<n>` with an optional
        // `_<k>` that tells apart the wheel sets of chassis variants sharing
        // one model. Even n is left, odd is right.
        let mut sets: std::collections::BTreeMap<u32, Vec<(bool, u32, [f32; 3], bool)>> = Default::default();
        for l in locators(vfs, model, variant)? {
            let Some(rest) = l.name.strip_prefix("wheel_") else { continue };
            let mut it = rest.split('_');
            let front = match it.next() {
                Some("f") => true,
                Some("r") => false,
                _ => continue,
            };
            let Some(n) = it.next().and_then(|s| s.parse::<u32>().ok()) else { continue };
            let k = it.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
            sets.entry(k).or_default().push((front, n, l.pos, l.shown));
        }
        // The wheels of this chassis are the ones in parts its variant shows
        // (front and rear wheels can carry different suffixes).
        let shown: Vec<(bool, u32, [f32; 3], bool)> = sets.values().flatten().filter(|w| w.3).copied().collect();
        let chosen = if shown.len() == kerb.len() * 2 {
            shown
        } else {
            notes.push(format!("wheel set not decided by variant '{variant}' ({} wheels shown): took the first set with {} axles", shown.len(), kerb.len()));
            sets.values().find(|s| s.len() == kerb.len() * 2).cloned().with_context(|| format!("{model}: no wheel locator set with {} axles", kerb.len()))?
        };

        let tire = |slot: &str| -> Result<(f32, bool)> {
            let path = pick(vfs, "def/vehicle", &data, slot, None)?;
            let u = unit(vfs, &path, "accessory_wheel_data")?;
            let (min, max) = model_box(vfs, u.get("model").with_context(|| format!("{path}: no model"))?)?;
            Ok(((max[1] - min[1]).max(max[2] - min[2]) * 0.5, max[0] - min[0] > 0.45))
        };
        let (front_tire, rear_tire) = (tire("f_tire")?, tire("r_tire")?);

        let mut axles = Vec::new();
        for front in [true, false] {
            let mut pairs: std::collections::BTreeMap<u32, Vec<[f32; 3]>> = Default::default();
            for w in chosen.iter().filter(|w| w.0 == front) {
                pairs.entry(w.1 / 2).or_default().push(w.2);
            }
            for p in pairs.values() {
                if p.len() != 2 {
                    bail!("{model}: an axle with {} wheel locators", p.len());
                }
                let (radius, dual) = if front { front_tire } else { rear_tire };
                axles.push(AxleSpec {
                    z: (p[0][2] + p[1][2]) * 0.5,
                    y: (p[0][1] + p[1][1]) * 0.5,
                    half_track: (p[0][0] - p[1][0]).abs() * 0.5,
                    radius,
                    dual,
                    powered: false,
                    steered: front,
                    kerb_load_kg: 0.0,
                    residual_travel: 0.1,
                });
            }
        }
        axles.sort_by(|a, b| a.z.total_cmp(&b.z));
        for (i, a) in axles.iter_mut().enumerate() {
            a.kerb_load_kg = kerb[i];
            a.powered = powered.get(i).copied().unwrap_or(i > 0);
            a.residual_travel = residual.get(i).copied().unwrap_or(0.1);
        }

        let engine_path = pick(vfs, &base, &data, "engine", choice.engine)?;
        let e = unit(vfs, &engine_path, "accessory_engine_data")?;
        let mut curve: Vec<(f32, f32)> = e.all("torque_curve").filter_map(pair).collect();
        curve.sort_by(|a, b| a.0.total_cmp(&b.0));
        let rpm_limit = num(&e, "rpm_limit").unwrap_or(2100.0);
        if curve.is_empty() {
            notes.push("engine has no torque_curve: flat torque assumed".into());
            curve = vec![(300.0, 0.5), (1000.0, 1.0), (rpm_limit, 0.8), (rpm_limit + 400.0, 0.0)];
        }
        let engine = EngineSpec {
            name: e.name.clone(),
            torque_nm: num(&e, "torque")?,
            curve,
            rpm_idle: num(&e, "rpm_idle").unwrap_or(650.0),
            rpm_limit,
            rpm_limit_neutral: num(&e, "rpm_limit_neutral").unwrap_or(rpm_limit),
            rpm_range_power: e.get("rpm_range_power").and_then(pair).unwrap_or((rpm_limit * 0.75, rpm_limit)),
            rpm_range_high_gear: e.get("rpm_range_high_gear").and_then(pair).unwrap_or((rpm_limit * 0.55, rpm_limit * 0.75)),
            engine_brake: num(&e, "engine_brake").unwrap_or(0.0),
        };

        let gearbox_path = pick(vfs, &base, &data, "transmission", choice.transmission)?;
        let t = unit(vfs, &gearbox_path, "accessory_transmission_data")?;
        let gearbox = GearboxSpec { name: t.name.clone(), forward: nums(&t, "ratios_forward"), reverse: nums(&t, "ratios_reverse"), final_drive: num(&t, "differential_ratio")? };
        ensure!(!gearbox.forward.is_empty(), "{gearbox_path}: no forward gears");

        let p = unit(vfs, "def/vehicle/physics.sii", "physics_data")?;
        let physics = PhysicsSii { air_resistance: num(&p, "air_resistance").unwrap_or(3.0), brake_balance: num(&p, "brake_balance").unwrap_or(1.0), brake_torque_factor: num(&p, "brake_torque_factor").unwrap_or(1.0) };

        Ok(TruckSpec { truck: choice.truck.to_string(), chassis: chassis.name.clone(), mass_kg: kerb.iter().sum(), axles, engine, gearbox, physics, body_min, body_max, notes })
    }

    /// Distance from the front axle to the middle of the rear axles, metres.
    pub fn wheelbase(&self) -> f32 {
        let rear: Vec<f32> = self.axles.iter().filter(|a| !a.steered).map(|a| a.z).collect();
        let front = self.axles.iter().filter(|a| a.steered).map(|a| a.z).fold(f32::MAX, f32::min);
        if rear.is_empty() { 4.0 } else { rear.iter().sum::<f32>() / rear.len() as f32 - front }
    }

    /// Where the kerb weights balance along Z (model frame).
    pub fn com_z(&self) -> f32 {
        self.axles.iter().map(|a| a.z * a.kerb_load_kg).sum::<f32>() / self.mass_kg
    }
}

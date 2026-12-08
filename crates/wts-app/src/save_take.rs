//! A stock take from the game's own files (spec `save-job-take.md`): reads the offer slot out of
//! the save, finds the company truck def and the trailer variant in the install, and fills a
//! [`Take`] for [`GameSave::take_job`]. Map facts (the unload spots, where the truck and trailer
//! stand) come from the caller, which knows the yard.

// Nothing calls this until the job menu (the menu lane's job_menu.rs) hooks a take.
#![allow(dead_code)]

use anyhow::{bail, Context, Result};
use wts_formats::vfs::Vfs;
use wts_freight::market::{earliest_start, Rules};
use wts_save::game::{job_trailer, read_units, take_seed, unit_tree, GameSave, Placement, Take, TextUnit, TruckWear};

/// What the caller knows that the save does not.
#[derive(Clone)]
pub struct TakeIn<'a> {
    /// The company holding the offer, `company.volatile.<company>.<city>`.
    pub company: &'a str,
    /// Index in its `job_offer[]`.
    pub slot: usize,
    /// The economy minute of the take.
    pub now: u32,
    /// The first job's truck (`/def/vehicle/truck_desktop/<name>.sii`, the Truck Preference);
    /// `None` takes the offer's `company_truck` as a quick job.
    pub first_job_truck: Option<&'a str>,
    /// Unload spots easy, medium, hard of the target company.
    pub targets: [Option<Placement>; 3],
    pub truck_pose: Option<Placement>,
    pub trailer_pose: Placement,
    pub trailer_attached: bool,
    /// Litres the company truck's tank holds (`last_reported_fuel` = this x `fuel_relative`).
    pub tank_liters: f32,
}

/// Builds the take of `t.slot` of `t.company`.
pub fn build(vfs: &Vfs, rules: &Rules, g: &GameSave, t: &TakeIn) -> Result<Take> {
    let cb = g.block_of(&wts_save::text::parse_id(t.company).with_context(|| format!("bad company id {}", t.company))?)?;
    let offer = g.ids(cb, "job_offer")?.get(t.slot).cloned().with_context(|| format!("{} has no offer slot {}", t.company, t.slot))?;
    let ob = g.block_of(&offer)?;
    if g.text(ob, "target")?.is_empty() {
        bail!("{} slot {} is empty", t.company, t.slot);
    }
    let cargo = g.text(ob, "cargo")?;
    let units = g.int(ob, "units_count")? as u32;
    let km = g.int(ob, "shortest_distance_km")? as u32;
    let ferry = g.int(ob, "ferry_time").unwrap_or(0) as u32;
    let urgency = g.int(ob, "urgency").unwrap_or(0).clamp(0, 2) as u8;
    let variant = g.text(ob, "trailer_variant")?;
    let city = t.company.rsplit('.').next().unwrap_or_default();
    let state = country_of(vfs, city).with_context(|| format!("no country for city {city}"))?;
    let h = take_seed(&[t.company, &cargo, &variant, &t.slot.to_string()]);

    // 2: the delivery window, with the driving minutes before the take resets them.
    let player = g.first("player")?;
    let driving = g.int(player, "driving_time").unwrap_or(0).max(0) as u32;
    let lower = earliest_start(rules, t.now, km, ferry, urgency, driving).max(0) as u32;
    let upper = lower + rules.delivery_window[usize::from(urgency)];

    // 4: the company truck.
    let quick = t.first_job_truck.is_none();
    let path = match t.first_job_truck {
        Some(name) => format!("def/vehicle/truck_desktop/{name}.sii"),
        None => format!("def/vehicle/truck_company/{}.sii", g.text(ob, "company_truck")?),
    };
    let mut truck = read_units(&read_text(vfs, &path)?).map_err(anyhow::Error::msg).with_context(|| path.clone())?;
    // 7.5: an engine def of `type: electric` makes the truck electric.
    let electric = truck.iter().filter_map(|u| def_unit(vfs, u)).any(|d| d.kind == "accessory_engine_data" && d.get("type").is_some_and(|v| v.first().is_some_and(|t| t.trim().trim_matches('"') == "electric")));
    let wear = if quick { TruckWear::quick_job(h, electric) } else { TruckWear::NEW };
    if quick {
        paint_from_list(vfs, &mut truck, h);
    }
    let wheels = wheel_count(vfs, &truck);
    let Some(root) = truck.first_mut().filter(|u| u.kind == "vehicle") else { bail!("{path}: no vehicle unit first") };
    wear.apply(root);
    root.set("license_plate", format!("\"{}|{state}\"", plate(vfs, &state, "truck", h)));
    root.set("license_plate_type", "truck");
    root.set_arr("wheels_wear", vec!["0".into(); wheels]);
    root.set_arr("wheels_wear_unfixable", vec!["0".into(); wheels]);

    // 3: the trailer variant, loaded.
    let mass = cargo_unit_mass(vfs, &cargo).with_context(|| format!("no mass for {cargo}"))?;
    let mut trailer = job_trailer(variant_units(vfs, &variant)?, mass * units as f32, &format!("{}|{state}", plate(vfs, &state, "trailer", h.rotate_left(16)))).map_err(anyhow::Error::msg)?;
    if trailer.iter().any(|u| u.kind == "vehicle_cargo_accessory") {
        bail!("{variant}: a trailer with a visible load is not built yet");
    }
    let wheels = wheel_count(vfs, &trailer);
    trailer[0].set_arr("wheels_wear", vec!["0".into(); wheels]);
    trailer[0].set_arr("wheels_wear_unfixable", vec!["0".into(); wheels]);

    Ok(Take {
        company: t.company.to_string(),
        slot: t.slot,
        now: t.now,
        time_lower_limit: lower,
        time_upper_limit: upper,
        // 2.1: a 15-bit draw stock does not tie to anything saved.
        cargo_model_index: h & 0x7FFF,
        is_articulated: false,
        truck: Some(truck),
        trailer,
        last_reported_fuel: t.tank_liters * wear.fuel_relative,
        targets: t.targets,
        truck_pose: t.truck_pose,
        trailer_pose: t.trailer_pose,
        trailer_attached: t.trailer_attached,
    })
}

fn read_text(vfs: &Vfs, path: &str) -> Result<String> {
    Ok(String::from_utf8_lossy(&vfs.read(path).with_context(|| path.to_string())?).into_owned())
}

/// The first unit of the def an accessory's `data_path` names (`None` when it has none or the
/// file does not read).
fn def_unit(vfs: &Vfs, acc: &TextUnit) -> Option<TextUnit> {
    let path = acc.get("data_path")?.first()?.trim().trim_matches('"').trim_start_matches('/').to_string();
    read_units(&read_text(vfs, &path).ok()?).ok()?.into_iter().next()
}

/// 7.1: one `wheels_wear` entry per wheel accessory whose def is a tire or wheel
/// (`accessory_wheel_data`); discs, hubs, nuts, covers and rims do not count.
fn wheel_count(vfs: &Vfs, units: &[TextUnit]) -> usize {
    units.iter().filter(|u| u.kind == "vehicle_wheel_accessory").filter(|u| def_unit(vfs, u).is_some_and(|d| d.kind == "accessory_wheel_data")).count()
}

/// 7.4: a quick-job truck's paint takes `color[h mod len]` of `/def/car_colors.sii`, unless the
/// paint def locks its colour (`base_color_locked: true` keeps the def colour).
fn paint_from_list(vfs: &Vfs, truck: &mut [TextUnit], h: u32) {
    let Some(colors) = read_text(vfs, "def/car_colors.sii").ok().and_then(|t| read_units(&t).ok()).and_then(|u| u.into_iter().find(|u| u.kind == "color_array")).and_then(|u| u.get("color").map(<[String]>::to_vec)) else { return };
    if colors.is_empty() {
        return;
    }
    for acc in truck.iter_mut().filter(|u| u.kind == "vehicle_paint_job_accessory") {
        let locked = def_unit(vfs, acc).is_some_and(|d| d.get("base_color_locked").is_some_and(|v| v.first().is_some_and(|l| l.trim() == "true")));
        if !locked {
            acc.set("base_color", colors[h as usize % colors.len()].clone());
        }
    }
}
/// The variant's `trailer` unit and its accessories: in one of the files the
/// `def/vehicle/trailer_storage*.sii` lists include.
fn variant_units(vfs: &Vfs, variant: &str) -> Result<Vec<TextUnit>> {
    let (files, _) = vfs.list("def/vehicle");
    let header = |l: &str| l.split_once(':').is_some_and(|(k, v)| k.trim() == "trailer" && v.trim().trim_end_matches('{').trim() == variant);
    for f in files.iter().filter(|f| f.starts_with("trailer_storage") && f.ends_with(".sii")) {
        let storage = read_text(vfs, &format!("def/vehicle/{f}"))?;
        for inc in storage.lines().filter_map(|l| l.trim().strip_prefix("@include")) {
            let rel = inc.trim().trim_matches('"');
            let path = match rel.strip_prefix('/') {
                Some(a) => a.to_string(),
                None => format!("def/vehicle/{rel}"),
            };
            let Ok(text) = read_text(vfs, &path) else { continue };
            if !text.lines().any(header) {
                continue;
            }
            let units = read_units(&text).map_err(anyhow::Error::msg).with_context(|| path.clone())?;
            return unit_tree(&units, variant).with_context(|| format!("{path}: {variant} lists a part the file does not have"));
        }
    }
    bail!("trailer variant {variant} is in no trailer_storage include")
}

/// The city's `country` (the plate state), from `/def/city.sii`.
fn country_of(vfs: &Vfs, city: &str) -> Option<String> {
    let name = format!("city.{city}");
    wts_formats::defs::units(vfs, "/def/city.sii").into_iter().find(|u| u.name == name).and_then(|u| u.get("country").map(|c| c.trim().to_string()))
}

/// `mass` of one unit of the cargo, kg (`/def/cargo/<name>.sui`, included by `/def/cargo.sii`).
fn cargo_unit_mass(vfs: &Vfs, cargo: &str) -> Option<f32> {
    let short = cargo.strip_prefix("cargo.").unwrap_or(cargo);
    let units = read_units(&read_text(vfs, &format!("def/cargo/{short}.sui")).ok()?).ok()?;
    units.iter().find(|u| u.name == cargo).and_then(|u| u.get("mass")).and_then(|m| m.first()).and_then(|m| m.trim().parse().ok())
}
/// A plate of `kind` from the state's `license_plates.sii` templates: a digit `N` in a template
/// picks an entry of `defN[]`, other characters stay (the same reading as `plates.rs`), drawn from `h`.
fn plate(vfs: &Vfs, state: &str, kind: &str, h: u32) -> String {
    let units = wts_formats::defs::units(vfs, &format!("/def/country/{state}/license_plates.sii"));
    let Some(u) = units.iter().find(|u| u.get("type").is_some_and(|t| t.trim() == kind)) else { return "AP12345".into() };
    let templates: Vec<&str> = u.all("templates").map(|t| t.trim().trim_matches('"')).collect();
    let mut rng = u64::from(h) | 1;
    let mut next = move || {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (rng >> 33) as usize
    };
    let Some(template) = (!templates.is_empty()).then(|| templates[next() % templates.len()]) else { return "AP12345".into() };
    template
        .chars()
        .map(|c| match c.to_digit(10) {
            Some(d) => {
                let key = format!("def{d}");
                let list: Vec<&str> = u.all(&key).map(|s| s.trim().trim_matches('"')).collect();
                if list.is_empty() { c.to_string() } else { list[next() % list.len()].to_string() }
            }
            None => c.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wts_save::bsii::Value;
    use wts_save::profile::Profile;

    const GAME: &str = "F:/Steam/steamapps/common/American Truck Simulator";

    /// p2's first job (OTS_TEST_PROFILE): stock took stones from aml_rail_str at Bakersfield on a
    /// `trailer.bottom_dump` with the desktop `volvo_vnl`; ours from the same slot must give the
    /// same window, load and parts.
    #[test]
    fn first_job_take_from_the_install_matches_stock() {
        let Ok(dir) = std::env::var("OTS_TEST_PROFILE") else { return };
        let Ok(vfs) = Vfs::open(std::path::Path::new(GAME)) else { return };
        let p = Profile::open(std::path::Path::new(&dir)).unwrap();
        let (Ok(mut g), Ok(after)) = (p.load_game("autosave_job"), p.load_game("autosave_drive")) else { return };
        let player = after.first("player").unwrap();
        let job = after.id(player, "current_job").unwrap().unwrap();
        let jb = after.block_of(&job).unwrap();
        let company = after.text(jb, "source_company").unwrap();
        let target = after.text(jb, "target_company").unwrap();
        let cargo = after.text(jb, "cargo").unwrap();
        let cb = g.block_of(&wts_save::text::parse_id(&company).unwrap()).unwrap();
        let slot = g
            .ids(cb, "job_offer")
            .unwrap()
            .iter()
            .position(|o| {
                let ob = g.block_of(o).unwrap();
                format!("company.volatile.{}", g.text(ob, "target").unwrap()) == target && g.text(ob, "cargo").unwrap() == cargo
            })
            .unwrap();
        // Stock's own spots and poses for this job, so the result can be loaded in the real game.
        let a = after.id(player, "assigned_vehicles").unwrap().unwrap();
        let ab = after.block_of(&a).unwrap();
        let Value::PlaceArr(tps) = after.get(ab, "stored_trailer_placements").unwrap().clone() else { panic!() };
        let (pos, rot) = wts_save::bsii::placement(&tps[0]);
        let medium = after.place(jb, "target_placement_medium").ok().filter(|p| p.pos[1] < 1e19);
        let t = TakeIn { company: &company, slot, now: after.int(jb, "start_time").unwrap() as u32, first_job_truck: Some("volvo_vnl"), targets: [Some(after.place(jb, "target_placement").unwrap()), medium, None], truck_pose: Some(after.place(ab, "stored_vehicle_placement").unwrap()), trailer_pose: Placement { pos, rot }, trailer_attached: true, tank_liters: 831.77 };
        let take = build(&vfs, &Rules::default(), &g, &t).unwrap();
        assert_eq!((take.time_lower_limit, take.time_upper_limit), (after.int(jb, "time_lower_limit").unwrap() as u32, after.int(jb, "time_upper_limit").unwrap() as u32));
        assert_eq!(take.trailer.len(), 6, "{:?}", take.trailer.iter().map(|u| (&u.kind, u.get("data_path"))).collect::<Vec<_>>());
        assert_eq!(take.trailer[0].get("cargo_mass").unwrap(), &["16100".to_string()]);
        let plate = &take.trailer[0].get("license_plate").unwrap()[0];
        assert!(plate.ends_with("|california\""), "{plate}");
        assert_eq!(take.truck.as_ref().unwrap()[0].get("odometer").unwrap(), &["0".to_string()]);
        assert_eq!(take.truck.as_ref().unwrap()[0].get("wheels_wear").unwrap().len(), 3, "7.1: volvo_vnl has 3 tires");
        assert_eq!(take.trailer[0].get("wheels_wear").unwrap().len(), 3);
        // The same slot as a quick job: the offer's company truck, used, with the 7.4 paint.
        let q = build(&vfs, &Rules::default(), &g, &TakeIn { first_job_truck: None, ..t.clone() }).unwrap();
        let qt = q.truck.as_ref().unwrap();
        let odo: u32 = qt[0].get("odometer").unwrap()[0].parse().unwrap();
        assert!((60_000..960_000).contains(&odo), "{odo}");
        assert!(!qt[0].get("wheels_wear").unwrap().is_empty());
        let id = g.take_job(&take).unwrap();
        assert!(matches!(g.get(g.first("player").unwrap(), "current_job").unwrap(), Value::Id(i) if *i == id));
        // OTS_TAKE_OUT=<dir>: a copy of the profile whose `quicksave` is this take, for the real game.
        if let Ok(w) = std::env::var("OTS_TAKE_OUT") {
            let w = std::path::PathBuf::from(w);
            let _ = std::fs::remove_dir_all(&w);
            copy_dir(std::path::Path::new(&dir), &w);
            Profile::open(&w).unwrap().write_game("quicksave", "autosave_job", &g, "ots take", 1796700000).unwrap();
        }
    }

    fn copy_dir(a: &std::path::Path, b: &std::path::Path) {
        std::fs::create_dir_all(b).unwrap();
        for e in std::fs::read_dir(a).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() { copy_dir(&e.path(), &b.join(e.file_name())) } else { std::fs::copy(e.path(), b.join(e.file_name())).unwrap(); }
        }
    }
}

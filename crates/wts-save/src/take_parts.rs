//! The truck and trailer a take adds, from the game's defs (spec `save-job-take.md` 3 and 4).
//!
//! A trailer variant (`trailer.bottom_dump`, named by the offer's `trailer_variant`) is a ready
//! `trailer` unit in a `/def/vehicle/trailer*/*.sui` file, listing its accessories the same way a
//! truck def does; the take uses those parts as they are, then sets the job's load and plate.

use super::take::TextUnit;

/// `root` and the accessories it lists, in its order, from units read out of one def file.
/// `None` when `root` is not there or an accessory is missing.
pub fn unit_tree(units: &[TextUnit], root: &str) -> Option<Vec<TextUnit>> {
    let r = units.iter().find(|u| u.name == root)?;
    let mut out = vec![r.clone()];
    for a in r.get("accessories").unwrap_or(&[]) {
        out.push(units.iter().find(|u| &u.name == a)?.clone());
    }
    Some(out)
}

/// The job trailer from its variant's units (3): the variant's parts, `cargo_mass`, a plate of the
/// source company's country with an empty plate type, and zero wear for each wheel accessory
/// (stock p2: three axle accessories, three `wheels_wear` entries). A variant that pulls a second
/// trailer (`slave_trailer` set) is refused: chains are not built yet.
pub fn job_trailer(
    mut variant: Vec<TextUnit>,
    cargo_mass: f32,
    plate: &str,
) -> Result<Vec<TextUnit>, String> {
    let wheels = variant
        .iter()
        .filter(|u| u.kind == "vehicle_wheel_accessory")
        .count();
    let t = variant
        .first_mut()
        .filter(|u| u.kind == "trailer")
        .ok_or("the variant's first unit is not a trailer")?;
    if t.get("slave_trailer")
        .is_some_and(|s| s.first().is_some_and(|s| s != "null"))
    {
        return Err(format!("{}: trailer chains are not built yet", t.name));
    }
    t.set("cargo_mass", format!("{cargo_mass}"));
    t.set("license_plate", format!("\"{plate}\""));
    t.set("license_plate_type", "\"\"");
    t.set_arr("wheels_wear", vec!["0".into(); wheels]);
    t.set_arr("wheels_wear_unfixable", vec!["0".into(); wheels]);
    Ok(variant)
}

/// A trailer variant's chain (7.2): the head `trailer` and each `slave_trailer` after it, each
/// member with exactly its own accessories, in the variant's order.
pub fn chain_members(units: &[TextUnit], root: &str) -> Result<Vec<Vec<TextUnit>>, String> {
    let mut out = vec![];
    let mut name = root.to_string();
    loop {
        let m = unit_tree(units, &name).ok_or_else(|| {
            format!("{name}: missing in the variant file or lists a missing part")
        })?;
        if m[0].kind != "trailer" {
            return Err(format!("{name} is not a trailer"));
        }
        let next = m[0]
            .get("slave_trailer")
            .and_then(|s| s.first())
            .filter(|s| s.as_str() != "null")
            .cloned();
        out.push(m);
        if out.len() > 8 {
            return Err(format!("{root}: chain longer than 8"));
        }
        match next {
            Some(n) => name = n,
            None => return Ok(out),
        }
    }
}

/// One chain member's job fields (7.2): load share and plate.
pub struct MemberJob {
    pub cargo_mass: f32,
    pub plate: String,
    pub wheels: usize,
}

/// Sets each member's job fields: `trailer_definition` on the head only (`null` on slaves),
/// `slave_trailer` to the next member (`null` on the last), load, plate, empty plate type, and zero
/// wear for its tires.
pub fn fill_chain(
    members: &mut [Vec<TextUnit>],
    trailer_definition: &str,
    jobs: &[MemberJob],
) -> Result<(), String> {
    if members.len() != jobs.len() {
        return Err(format!(
            "{} members, {} member jobs",
            members.len(),
            jobs.len()
        ));
    }
    let names: Vec<String> = members.iter().map(|m| m[0].name.clone()).collect();
    for (i, (m, j)) in members.iter_mut().zip(jobs).enumerate() {
        let t = &mut m[0];
        t.set(
            "trailer_definition",
            if i == 0 {
                trailer_definition.to_string()
            } else {
                "null".into()
            },
        );
        t.set(
            "slave_trailer",
            names.get(i + 1).cloned().unwrap_or_else(|| "null".into()),
        );
        t.set("cargo_mass", format!("{}", j.cargo_mass));
        t.set("license_plate", format!("\"{}\"", j.plate));
        t.set("license_plate_type", "\"\"");
        t.set_arr("wheels_wear", vec!["0".into(); j.wheels]);
        t.set_arr("wheels_wear_unfixable", vec!["0".into(); j.wheels]);
    }
    Ok(())
}

/// The save's order for a chain (7.2): every member's `trailer` unit head first, then the last
/// member's accessories, then the one before it, ..., the head's accessories last.
pub fn flatten_chain(members: Vec<Vec<TextUnit>>) -> Vec<TextUnit> {
    let mut heads = vec![];
    let mut parts = vec![];
    for mut m in members {
        let rest = m.split_off(1);
        heads.extend(m);
        parts.push(rest);
    }
    heads.extend(parts.into_iter().rev().flatten());
    heads
}
/// A company truck's wear at take (4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TruckWear {
    pub odometer: u32,
    pub integrity_odometer: u32,
    pub fuel_relative: f32,
}

impl TruckWear {
    /// The first-job truck (desktop folder): new, full tank.
    pub const NEW: TruckWear = TruckWear {
        odometer: 0,
        integrity_odometer: 0,
        fuel_relative: 1.0,
    };

    /// A quick-job truck from its 32-bit seed `h` ([`seed`]): 60,000 to 960,000 km, integrity
    /// odometer that mod 475,000, fuel 0.4 to 0.9. Electric trucks divide the odometer by 100 and
    /// get a full battery.
    pub fn quick_job(h: u32, electric: bool) -> TruckWear {
        let h = if h == 0 { 0x2E35_D5FF } else { h };
        let x = h ^ (h << 11);
        let m = h.wrapping_mul(129);
        let y = (((m >> 11) ^ x) >> 8) ^ x ^ m;
        let odometer = 60_000 + ((u64::from(y) * 900_000) >> 32) as u32;
        let s = h.wrapping_add(h >> 3);
        let z = s ^ (s << 11);
        let fuel =
            0.4 + f64::from((z ^ (((y >> 11) ^ z) >> 8) ^ y) & 0xFF_FFFF) / f64::from(1u32 << 25);
        if electric {
            let odometer = odometer / 100;
            return TruckWear {
                odometer,
                integrity_odometer: odometer % 475_000,
                fuel_relative: 1.0,
            };
        }
        TruckWear {
            odometer,
            integrity_odometer: odometer % 475_000,
            fuel_relative: fuel as f32,
        }
    }

    /// Writes the wear into the truck's `vehicle` unit (the first unit of a truck def).
    pub fn apply(&self, truck: &mut TextUnit) {
        truck.set("odometer", self.odometer.to_string());
        truck.set("integrity_odometer", self.integrity_odometer.to_string());
        truck.set("fuel_relative", format!("{}", self.fuel_relative));
    }
}

/// The game's string hash for the quick-job seed (4): `h = h * 31 + byte` over the strings in
/// turn, 32-bit wrap. Stock feeds, with no separator, the cargo name without `cargo.`, the offer's
/// `company_truck`, the source company as `<base>.<city>` and the offer's `target` (found by matching
/// both p1 quick-job trucks: odometers 552907 and 560318 at take, see the test).
pub fn seed(parts: &[&str]) -> u32 {
    parts
        .iter()
        .flat_map(|p| p.bytes())
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::read_units;

    /// p1's two quick jobs: the trucks were saved 11 km and 1 km into the job with odometers
    /// 552918 and 560319 and fuel 0.859 and 0.766 (a little burnt).
    #[test]
    fn quick_job_seed_matches_the_p1_trucks() {
        let a = TruckWear::quick_job(
            seed(&[
                "potatoes",
                "double/kenworth_k100of_a",
                "ven_whs.ramosar",
                "gal_oil_ref.torreon",
            ]),
            false,
        );
        let b = TruckWear::quick_job(
            seed(&[
                "const_house",
                "freightliner_cascadia2019_a",
                "frd_epw_svc.torreon",
                "tay_con_sit1.monclova",
            ]),
            false,
        );
        assert_eq!((a.odometer, a.integrity_odometer), (552907, 77907));
        assert_eq!((b.odometer, b.integrity_odometer), (560318, 85318));
        assert!((a.fuel_relative - 0.8681).abs() < 1e-3 && (b.fuel_relative - 0.7669).abs() < 1e-3);
    }

    #[test]
    fn quick_job_wear_stays_in_the_stock_ranges() {
        for h in [
            0u32,
            1,
            7,
            0xDEAD_BEEF,
            u32::MAX,
            seed(&["cargo.stones", "aml_rail_str", "bakersfield"]),
        ] {
            let w = TruckWear::quick_job(h, false);
            assert!((60_000..960_000).contains(&w.odometer), "{w:?}");
            assert_eq!(w.integrity_odometer, w.odometer % 475_000);
            assert!((0.4..=0.9).contains(&w.fuel_relative), "{w:?}");
            assert_eq!(TruckWear::quick_job(h, true).fuel_relative, 1.0);
        }
        assert_eq!(
            TruckWear::quick_job(0, false),
            TruckWear::quick_job(0x2E35_D5FF, false)
        );
    }

    #[test]
    fn job_trailer_from_a_variant() {
        let t = "trailer : trailer.x\n{\n\ttrailer_definition: trailer_def.a\n\taccessories[]: .x.c\n\taccessories[]: .x.w0\n\taccessories[]: .x.w1\n}\nvehicle_accessory: .x.c\n{\n\tdata_path: \"/c.sii\"\n}\nvehicle_wheel_accessory: .x.w0\n{\n\toffset: 0\n\tdata_path: \"/w.sii\"\n}\nvehicle_wheel_accessory: .x.w1\n{\n\toffset: 2\n\tdata_path: \"/w.sii\"\n}\nvehicle_accessory: .other\n{\n}\n";
        let u = read_units(t).unwrap();
        let tree = unit_tree(&u, "trailer.x").unwrap();
        assert_eq!(tree.len(), 4);
        let j = job_trailer(tree, 16100.0, "1LD9503|california").unwrap();
        assert_eq!(j[0].get("cargo_mass").unwrap(), &["16100".to_string()]);
        assert_eq!(j[0].get("wheels_wear").unwrap().len(), 2);
        assert_eq!(
            j[0].get("license_plate").unwrap(),
            &["\"1LD9503|california\"".to_string()]
        );
        assert!(unit_tree(&u, "trailer.y").is_none());
    }
}

//! The game's own AI vehicles, read from the player's install.
//!
//! Layout (SCS modding wiki, "Documentation/Engine/Units": `traffic_vehicle`,
//! `vehicle_accessory`, `vehicle_wheel_accessory`, `accessory_chassis_data`,
//! `accessory_wheel_data`): the `def/vehicle/traffic_storage_*.sii` files
//! include one `.sui` per vehicle. A `traffic_vehicle` lists accessories by
//! unit name; a `vehicle_accessory` points at the chassis definition (model,
//! variant, look), a `vehicle_wheel_accessory` at a wheel definition (model)
//! with an `offset`: the first rear wheel pair it is used from.

use wts_formats::defs::units;
use wts_formats::vfs::Vfs;

#[derive(Clone, Debug)]
pub struct VehicleDef {
    /// `traffic.accord` gives `accord`.
    pub name: String,
    pub truck: bool,
    pub chassis: String,
    pub variant: String,
    pub look: String,
    pub front_wheel: Option<String>,
    /// (first rear axle it is used from, model), sorted by axle.
    pub rear_wheels: Vec<(usize, String)>,
    /// `color[]`: the paint colours the game picks from.
    pub colors: Vec<[f32; 3]>,
    /// `max_speed`, km/h.
    pub max_speed_kph: f32,
}

fn clean(v: &str) -> String {
    v.trim()
        .trim_matches('"')
        .trim_start_matches('/')
        .to_string()
}

/// Every vehicle of one storage file that has a chassis model.
pub fn load(vfs: &Vfs, storage: &str, truck: bool) -> Vec<VehicleDef> {
    let all = units(vfs, storage);
    let mut out = Vec::new();
    for v in all.iter().filter(|u| u.kind == "traffic_vehicle") {
        let mut def = VehicleDef {
            name: v.short_name().to_string(),
            truck,
            chassis: String::new(),
            variant: "default".into(),
            look: "default".into(),
            front_wheel: None,
            rear_wheels: Vec::new(),
            colors: Vec::new(),
            max_speed_kph: v
                .get("max_speed")
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(120.0),
        };
        for c in v.all("color") {
            let f: Vec<f32> = c
                .trim()
                .trim_start_matches('(')
                .trim_end_matches(')')
                .split(',')
                .filter_map(|x| x.trim().parse().ok())
                .collect();
            if f.len() == 3 {
                def.colors.push([f[0], f[1], f[2]]);
            }
        }
        for name in v.all("accessories") {
            let name = name.trim();
            let Some(acc) = all.iter().find(|u| u.name == name) else {
                continue;
            };
            let Some(path) = acc.get("data_path").map(clean) else {
                continue;
            };
            let Some(data) = units(vfs, &path)
                .into_iter()
                .find(|u| u.kind.starts_with("accessory_"))
            else {
                continue;
            };
            let Some(model) = data.get("model").map(clean).filter(|m| !m.is_empty()) else {
                continue;
            };
            match (acc.kind.as_str(), data.kind.as_str()) {
                ("vehicle_accessory", "accessory_chassis_data") => {
                    def.chassis = model;
                    def.variant = data.get("variant").map_or("default".into(), clean);
                    def.look = data.get("look").map_or("default".into(), clean);
                }
                ("vehicle_wheel_accessory", _) => {
                    let offset = acc
                        .get("offset")
                        .and_then(|o| o.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    // Front or rear by the accessory's own name (`.accord.fwheel`, `.kw_t680_a.rwheel2`).
                    if name.rsplit('.').next().is_some_and(|n| n.starts_with('f')) {
                        def.front_wheel = Some(model);
                    } else {
                        def.rear_wheels.push((offset / 2, model));
                    }
                }
                _ => {}
            }
        }
        def.rear_wheels.sort();
        if !def.chassis.is_empty() {
            out.push(def);
        }
    }
    out
}

/// The `stop` rule's two numbers from `def/world/traffic_rules.sii`: seconds
/// to stand, and the speed in m/s that counts as standing.
pub fn stop_rule_params(vfs: &Vfs) -> Option<(f32, f32)> {
    let rule = units(vfs, "def/world/traffic_rules.sii")
        .into_iter()
        .find(|u| u.kind == "traffic_rule_data" && u.short_name() == "stop")?;
    let mut n = rule
        .all("num_params")
        .filter_map(|v| v.trim().parse::<f32>().ok());
    Some((n.next()?, n.next()?))
}

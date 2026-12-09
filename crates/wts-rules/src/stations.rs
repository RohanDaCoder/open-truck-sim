//! Gas stations: the `FuelPump` items of the map.
//!
//! Source (public): the SCS map format as read by the `rw-scsmap` crate (item type 0x23, "fuel pump":
//! its own node, the prefab it stands in and the pump nodes). Positions come from the sector's
//! node table.

use std::collections::HashMap;

use wts_formats::map::{ItemData, Sector};

#[derive(Clone, Debug, PartialEq)]
pub struct FuelStation {
    pub item_uid: u64,
    pub prefab_uid: u64,
    /// World position of the item's own node, metres.
    pub position: [f64; 3],
    /// World positions of the pump nodes.
    pub pumps: Vec<[f64; 3]>,
}

/// Every fuel pump item of one sector whose node is in the sector's node table.
pub fn stations_in(sector: &Sector) -> Vec<FuelStation> {
    let pos: HashMap<u64, [f64; 3]> = sector
        .nodes
        .iter()
        .map(|n| {
            (
                n.uid,
                [
                    n.position[0].to_f64(),
                    n.position[1].to_f64(),
                    n.position[2].to_f64(),
                ],
            )
        })
        .collect();
    sector
        .items
        .iter()
        .filter_map(|it| {
            let ItemData::FuelPump(p) = &it.data else {
                return None;
            };
            let position = *pos.get(&p.node_uid)?;
            Some(FuelStation {
                item_uid: it.header.uid,
                prefab_uid: p.prefab_uid,
                position,
                pumps: p
                    .node_uids
                    .iter()
                    .filter_map(|u| pos.get(u).copied())
                    .collect(),
            })
        })
        .collect()
}

/// The nearest station to `at` within `radius` metres (horizontal distance).
pub fn nearest(stations: &[FuelStation], at: [f64; 3], radius: f64) -> Option<&FuelStation> {
    let d = |s: &FuelStation| (s.position[0] - at[0]).hypot(s.position[2] - at[2]);
    stations
        .iter()
        .filter(|s| d(s) <= radius)
        .min_by(|a, b| d(a).total_cmp(&d(b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(x: f64, z: f64) -> FuelStation {
        FuelStation {
            item_uid: 1,
            prefab_uid: 2,
            position: [x, 0.0, z],
            pumps: vec![],
        }
    }

    #[test]
    fn nearest_station_inside_the_radius() {
        let s = [st(0.0, 0.0), st(100.0, 0.0), st(30.0, 40.0)];
        assert_eq!(
            nearest(&s, [28.0, 5.0, 38.0], 20.0).map(|x| x.position[0]),
            Some(30.0)
        );
        assert!(nearest(&s, [500.0, 0.0, 500.0], 20.0).is_none());
    }
}

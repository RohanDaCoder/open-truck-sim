//! Layouts the stock files do not exercise (version 907 curves and sign board
//! overrides): these can only be checked for self-consistency.

use rw_scsmap::{Header, Item, ItemData, Kdop, Sector, Token};

fn header(version: u32) -> Header {
    Header {
        core_map_version: version,
        game_id: "euro2".parse::<Token>().unwrap(),
        game_map_version: 3,
    }
}

fn sector(version: u32, data: ItemData) -> Sector {
    Sector {
        header: header(version),
        items: vec![Item {
            header: rw_scsmap::common::ItemHeader {
                uid: 7,
                kdop: Kdop::default(),
                flags: 0,
                view_distance: Default::default(),
            },
            data,
        }],
        nodes: Vec::new(),
        visibility_area_children: Vec::new(),
    }
}

#[test]
fn curve_907_round_trips() {
    use rw_scsmap::items::{Curve, CurveMulti, Subcurve};
    let curve = Curve::Multi(CurveMulti {
        node_uids: [1, 2, 3, 4],
        length: 12.5,
        subcurve_mask: 0b0101,
        subcurves: vec![Subcurve::default(), Subcurve::default()],
    });
    let s = sector(907, ItemData::Curve(Box::new(curve)));
    let bytes = s.to_bytes();
    let again = Sector::parse(&bytes).unwrap();
    assert_eq!(again, s);
    assert_eq!(again.to_bytes(), bytes);
}

/// The BSN map writes version 898. Only Company changes between 898 and 900;
/// every other layout starts at 900 or later (checked byte for byte on the
/// BSN map).
#[test]
fn version_898_round_trips() {
    use rw_scsmap::items::Sign;
    let s = sector(898, ItemData::Sign(Box::new(Sign::default())));
    let bytes = s.to_bytes();
    let again = Sector::parse(&bytes).unwrap();
    assert_eq!(again, s);
    assert_eq!(again.to_bytes(), bytes);
}

#[test]
fn company_898_uses_six_spawn_lists() {
    use rw_scsmap::items::{Company, LegacyCompanySpawns};
    let company = Company {
        city: "berlin".parse().unwrap(),
        prefab_uid: 0x1122_3344_5566_7788,
        company: "tradeaux".parse().unwrap(),
        node_uid: 0x99aa_bbcc_ddee_ff00,
        legacy_spawns: LegacyCompanySpawns {
            unload_easy: vec![1, 2],
            unload_medium: vec![3],
            unload_hard: vec![4],
            trailer: vec![5, 6],
            unknown: vec![7],
            long_trailer: vec![8],
        },
        ..Default::default()
    };
    let s = sector(898, ItemData::Company(Box::new(company.clone())));
    let bytes = s.to_bytes();
    let again = Sector::parse(&bytes).unwrap();
    assert_eq!(again, s);
    assert_eq!(again.to_bytes(), bytes);
    assert_eq!(company.spawn_points().len(), 8);
    assert_eq!(company.spawn_points()[0], (1, 1));
    assert_eq!(company.spawn_points()[7], (8, 15 << 4 | 1 << 2));
}

#[test]
fn sign_with_board_overrides_round_trips_at_906() {
    use rw_scsmap::items::Sign;
    let sign = Sign {
        override_template: rw_scsmap::ScsString(b"tmpl".to_vec()),
        board_overrides: rw_scsmap::wire::Since(Some(Vec::new())),
        ..Default::default()
    };
    let s = sector(906, ItemData::Sign(Box::new(sign)));
    let bytes = s.to_bytes();
    assert_eq!(Sector::parse(&bytes).unwrap().to_bytes(), bytes);
}

#[test]
fn prefab_vegetation_part_fields_sit_at_the_spec_offsets() {
    use rw_scsmap::items::PrefabVegetationPart;
    use rw_scsmap::wire::{Reader, Writer};
    let token = |s: &str| s.parse::<Token>().unwrap();
    // +0 part, +8 set 1, +16 density 1, +18 scale 1, +20 set 2, +28 density 2, +30 scale 2.
    let mut bytes = Vec::new();
    bytes.extend(token("veg_1").0.to_le_bytes());
    bytes.extend(token("or_4").0.to_le_bytes());
    bytes.extend(1500u16.to_le_bytes());
    bytes.extend(3u16.to_le_bytes());
    bytes.extend(token("or_9").0.to_le_bytes());
    bytes.extend(4000u16.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    assert_eq!(bytes.len(), 32);
    let part: PrefabVegetationPart = Reader::new(&bytes).read().unwrap();
    assert_eq!(part.part_name, token("veg_1"));
    assert_eq!(part.vegetation1, token("or_4"));
    assert_eq!((part.density1.to_f64(), part.scale1), (150.0, 3));
    assert_eq!(part.vegetation2, token("or_9"));
    assert_eq!((part.density2.to_f64(), part.scale2), (400.0, 2));
    let mut w = Writer::new(907);
    w.put(&part);
    assert_eq!(w.into_bytes(), bytes);
}

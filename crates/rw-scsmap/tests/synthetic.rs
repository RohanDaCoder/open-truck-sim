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

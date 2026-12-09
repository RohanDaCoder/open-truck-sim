//! Synthetic `.ppd` files: the version dispatch and the record sizes that
//! differ between descriptor versions 0x16, 0x17 (ETS2 1.48), 0x18 and 0x19.
//!
//! Layout follows ConverterPIX `structs/ppd_0x16.h` to `ppd_0x19.h`: the
//! header, node, nav curve, sign, map point, trigger point and intersection
//! records are the same in all of them; 0x17 adds the 188-byte `newdata1`
//! table (not exposed), 0x18 the spawn point's flag word, and 0x19 grows the
//! semaphore record by four words.

use rw_catalog::ppd;
use rw_catalog::Error;

/// Packs a string into an SCS token (base 38: nul, `0`-`9`, `a`-`z`, `_`).
fn token(s: &str) -> u64 {
    let index = |c: char| match c {
        '0'..='9' => u64::from(c) - u64::from('0') + 1,
        'a'..='z' => u64::from(c) - u64::from('a') + 11,
        '_' => 37,
        _ => panic!("not a token character: {c}"),
    };
    s.chars()
        .enumerate()
        .map(|(i, c)| index(c) * 38u64.pow(i as u32))
        .sum()
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn u64b(v: u64) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// Builds a descriptor with two nodes, one curve, one semaphore, two spawn
/// points and one trigger point, laid out for `version`. Empty tables (signs,
/// terrain points, variants, map points, intersections) are left out of the
/// file. Versions 0x17 and 0x18 also get one `newdata1` record (188 bytes of
/// words we do not expose).
fn build(version: u32, spawn_size: usize, semaphore_size: usize) -> Vec<u8> {
    assert!(matches!(
        (version, spawn_size, semaphore_size),
        (0x16, 0x20, 0x44) | (0x17, 0x20, 0x44) | (0x18, 0x24, 0x44) | (0x19, 0x24, 0x54)
    ));
    let newdata1 = match version {
        0x17 | 0x18 => {
            let mut b = u32s(&[0x1234_5678; 47]);
            assert_eq!(b.len(), 188);
            b
        }
        _ => Vec::new(),
    };
    let node = |position: [f32; 3], direction: [f32; 3]| {
        let mut b = u32s(&[0, 0, 0, 0]);
        b.extend(f32s(&position));
        b.extend(f32s(&direction));
        // One lane of index 0, then seven empty slots.
        let mut lanes = u32s(&[0]);
        lanes.extend(u32s(&[u32::MAX; 7]));
        b.extend(lanes.clone()); // input lines
        b.extend(lanes); // output lines
        assert_eq!(b.len(), 0x68);
        b
    };
    let mut nodes = node([1.0, 2.0, 3.0], [0.0, 0.0, 1.0]);
    nodes.extend(node([4.0, 5.0, 6.0], [0.0, 0.0, -1.0]));

    let mut curve = u64b(token("main"));
    curve.extend(u32s(&[0x25, 3])); // flags, leads_to_nodes
    curve.extend(f32s(&[0.0, 0.0, 0.0])); // start position
    curve.extend(f32s(&[10.0, 0.0, 0.0])); // end position
    curve.extend(f32s(&[1.0, 0.0, 0.0, 0.0])); // start rotation
    curve.extend(f32s(&[1.0, 0.0, 0.0, 0.0])); // end rotation
    curve.extend(f32s(&[10.0])); // length
    curve.extend(u32s(&[0, u32::MAX, u32::MAX, u32::MAX])); // next lines
    curve.extend(u32s(&[0, u32::MAX, u32::MAX, u32::MAX])); // previous lines
    curve.extend(u32s(&[1, 1, 0])); // count next, count previous, semaphore id
    curve.extend(u64b(token("rule"))); // traffic rule
    curve.extend(u32s(&[0x2a])); // nav node index
    assert_eq!(curve.len(), 0x84);

    let mut semaphore = f32s(&[7.0, 8.0, 9.0]); // position
    semaphore.extend(f32s(&[1.0, 0.0, 0.0, 0.0])); // rotation
    semaphore.extend(u32s(&[1, 3])); // type, semaphore id
    semaphore.extend(f32s(&[1.0, 2.0, 3.0, 4.0])); // intervals
    semaphore.extend(f32s(&[12.0])); // cycle
    semaphore.extend(u64b(token("prof"))); // profile
    semaphore.extend(u32s(&[0])); // unknown word
    if semaphore_size == 0x54 {
        semaphore.extend(u32s(&[0; 4])); // the four 0x19-only words
    }
    assert_eq!(semaphore.len(), semaphore_size);

    let spawn = |position: [f32; 3], kind: u32, flags: u32| {
        let mut b = f32s(&position);
        b.extend(f32s(&[1.0, 0.0, 0.0, 0.0])); // rotation
        b.extend(u32s(&[kind]));
        if spawn_size == 0x24 {
            b.extend(u32s(&[flags]));
        }
        assert_eq!(b.len(), spawn_size);
        b
    };
    let mut spawns = spawn([1.0, 0.0, 0.0], 2, 0x11);
    spawns.extend(spawn([2.0, 0.0, 0.0], 24, 0x22));

    let mut trigger = u32s(&[7]); // trigger id
    trigger.extend(u64b(token("trg"))); // action
    trigger.extend(f32s(&[1.0, 2.0, 3.0])); // range, reset delay, reset distance
    trigger.extend(u32s(&[0])); // flags
    trigger.extend(f32s(&[3.0, 4.0, 5.0])); // position
    trigger.extend(u32s(&[u32::MAX, u32::MAX])); // neighbours
    assert_eq!(trigger.len(), 0x30);

    let mut out = u32s(&[version, 2, 1, 0, 1, 2, 0, 0, 0, 1, 0, 0]);
    let node_at = 96;
    let curve_at = node_at + nodes.len();
    let semaphore_at = curve_at + curve.len();
    let spawn_at = semaphore_at + semaphore.len();
    let trigger_at = spawn_at + spawns.len();
    let newdata1_at = trigger_at + trigger.len();
    // Header word 11 (+0x2c): the newdata1 count.
    out[0x2c..0x30].copy_from_slice(&((newdata1.len() / 188) as u32).to_le_bytes());
    out.extend(u32s(&[
        node_at as u32,
        curve_at as u32,
        0,
        semaphore_at as u32,
        spawn_at as u32,
        0,
        0,
        0,
        0,
        trigger_at as u32,
        0,
        newdata1_at as u32,
    ]));
    assert_eq!(out.len(), 96);
    out.extend(nodes);
    out.extend(curve);
    out.extend(semaphore);
    out.extend(spawns);
    out.extend(trigger);
    out.extend(newdata1);
    out
}

fn v16() -> Vec<u8> {
    build(0x16, 0x20, 0x44)
}

/// ETS2 1.48 writes 0x17 (verified on the BSN pack's
/// `prefab/bd/bus_stand/bd_bus_station_01.ppd` and stock
/// `prefab/administration/white_red.ppd`): the 0x16 records plus the 188-byte
/// `newdata1` table, which we tolerate without exposing it.
fn v17() -> Vec<u8> {
    build(0x17, 0x20, 0x44)
}

/// 0x18 adds the spawn point's trailing flag word (ConverterPIX
/// `ppd_0x18.h`: 36 bytes).
fn v18() -> Vec<u8> {
    build(0x18, 0x24, 0x44)
}

fn v19() -> Vec<u8> {
    build(0x19, 0x24, 0x54)
}

#[test]
fn parses_version_0x19_with_spawn_flags() {
    let d = ppd::parse(&v19()).unwrap();
    assert_eq!(d.version, 0x19);
    assert_eq!(d.nodes.len(), 2);
    assert_eq!(d.nodes[1].position, [4.0, 5.0, 6.0]);
    assert_eq!(d.nodes[0].input_lanes, [0]);
    assert_eq!(d.nodes[0].output_lanes, [0]);
    assert_eq!(d.curves.len(), 1);
    assert_eq!(d.curves[0].flags, 0x25);
    assert_eq!(d.curves[0].next, [0]);
    assert_eq!(d.semaphores.len(), 1);
    assert_eq!(d.semaphores[0].id, 3);
    assert_eq!(d.semaphores[0].profile, "prof");
    assert_eq!(
        d.spawn_points
            .iter()
            .map(|s| (s.kind, s.flags))
            .collect::<Vec<_>>(),
        [(2, 0x11), (24, 0x22)]
    );
    assert_eq!(d.spawn_points[0].kind_name, "unload_easy");
    assert_eq!(d.spawn_points[1].kind_name, "trailer_spawn");
    assert_eq!(d.trigger_points.len(), 1);
    assert_eq!(d.trigger_points[0].id, 7);
    assert_eq!(d.trigger_points[0].action, "trg");
    assert_eq!(d.trigger_points[0].position, [3.0, 4.0, 5.0]);
}

#[test]
fn parses_version_0x16_without_spawn_flags() {
    let d = ppd::parse(&v16()).unwrap();
    assert_eq!(d.version, 0x16);
    assert_eq!(d.nodes.len(), 2);
    assert_eq!(d.nodes[1].position, [4.0, 5.0, 6.0]);
    assert_eq!(d.curves[0].flags, 0x25);
    assert_eq!(d.curves[0].length, 10.0);
    assert_eq!(d.semaphores[0].id, 3);
    assert_eq!(d.semaphores[0].profile, "prof");
    // The two records read the same fields as at 0x19; only the flag word,
    // which 0x16 files do not store, comes out as zero.
    assert_eq!(
        d.spawn_points
            .iter()
            .map(|s| (s.kind, s.flags))
            .collect::<Vec<_>>(),
        [(2, 0), (24, 0)]
    );
    assert_eq!(d.spawn_points[1].position, [2.0, 0.0, 0.0]);
    assert_eq!(d.trigger_points[0].action, "trg");
}

#[test]
fn parses_version_0x17_like_0x16_despite_newdata1() {
    let d = ppd::parse(&v17()).unwrap();
    assert_eq!(d.version, 0x17);
    assert_eq!(d.nodes.len(), 2);
    assert_eq!(d.nodes[1].position, [4.0, 5.0, 6.0]);
    assert_eq!(d.curves[0].flags, 0x25);
    assert_eq!(d.curves[0].length, 10.0);
    assert_eq!(d.semaphores[0].id, 3);
    assert_eq!(d.semaphores[0].profile, "prof");
    // 0x17 stores no spawn flag word: zero, like 0x16.
    assert_eq!(
        d.spawn_points
            .iter()
            .map(|s| (s.kind, s.flags))
            .collect::<Vec<_>>(),
        [(2, 0), (24, 0)]
    );
    assert_eq!(d.trigger_points[0].action, "trg");
}

#[test]
fn parses_version_0x18_with_spawn_flags() {
    let d = ppd::parse(&v18()).unwrap();
    assert_eq!(d.version, 0x18);
    assert_eq!(d.nodes[1].position, [4.0, 5.0, 6.0]);
    assert_eq!(d.semaphores[0].id, 3);
    // The flag word 0x18 added is read, and the semaphore record stays the
    // 0x16 size (0x44; only 0x19 grows it).
    assert_eq!(
        d.spawn_points
            .iter()
            .map(|s| (s.kind, s.flags))
            .collect::<Vec<_>>(),
        [(2, 0x11), (24, 0x22)]
    );
    assert_eq!(d.trigger_points[0].position, [3.0, 4.0, 5.0]);
}

#[test]
fn version_dispatch_rejects_other_versions() {
    for version in [0x15u32, 0x42] {
        let mut data = v16();
        data[0..4].copy_from_slice(&version.to_le_bytes());
        assert!(
            matches!(ppd::parse(&data), Err(Error::PrefabVersion(v)) if v == version),
            "version {version:#x}"
        );
    }
}

#[test]
fn curve_extras_reads_both_versions() {
    for data in [v16(), v17(), v18(), v19()] {
        let extras = ppd::curve_extras(&data).unwrap();
        assert_eq!(extras.len(), 1);
        assert_eq!(extras[0].name, "main");
        assert_eq!(extras[0].leads_to_nodes, 3);
        assert_eq!(extras[0].semaphore_id, 0);
        assert_eq!(extras[0].traffic_rule, "rule");
        assert_eq!(extras[0].nav_node_index, 0x2a);
    }
}

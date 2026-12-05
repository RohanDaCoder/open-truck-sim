//! Temporary: dumps road sidewalk, prefab node terrain/corner data near a spot.
use wts_formats::map::files::DataPayload;
use wts_formats::map::kdop::node_position;
use wts_formats::map::ItemData;
use wts_formats::model::Model;
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;
use wts_world::map::{self, MapIndex};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("ppd") { let vfs = Vfs::open(std::path::Path::new("F:/Steam/steamapps/common/American Truck Simulator")).unwrap(); let a: Vec<String> = std::env::args().collect(); dump_ppd(&vfs, &a[2], &a[3]); near_z0(&vfs, &a[3]); return; }
    let a: Vec<f64> = std::env::args().skip(1).take(3).map(|s| s.parse().unwrap()).collect();
    let (x, z, r) = (a[0], a[1], a[2]);
    let vfs = Vfs::open(std::path::Path::new("F:/Steam/steamapps/common/American Truck Simulator")).unwrap();
    let jobs = Jobs::new(0);
    let defs = wts_formats::defs::WorldDefs::load(&vfs);
    let index = MapIndex::open(&vfs, "usa");
    let secs = index.sectors_in([x - r, z - r, x + r, z + r]);
    let l = map::load(&vfs, &jobs, "usa", &secs).unwrap();
    let near = |p: [f64; 3]| (p[0] - x).hypot(p[2] - z) <= r;
    println!("sidewalk defs: {}", defs.sidewalks.len());
    for (k, u) in defs.sidewalks.iter().take(3) { println!("  sw {k}: {u:?}"); }
    for it in &l.items {
        match &it.data {
            ItemData::Road(rd) => {
                let (Some(pa), Some(pb)) = (l.node_pos(rd.node0_uid), l.node_pos(rd.node1_uid)) else { continue };
                if !near(pa) && !near(pb) { continue; }
                let look = defs.road_looks.get(&rd.road_look.to_string());
                println!("ROAD {:x} look {} a {:.1},{:.1},{:.1} b {:.1},{:.1},{:.1} len {:.1} flags {:x}", it.header.uid, rd.road_look, pa[0], pa[1], pa[2], pb[0], pb[1], pb[2], rd.length, rd.road_flags);
                println!("   tmpl R {} v {} L {} v {} edges {} {} {} {} prof {} {}", rd.right_template_look, rd.right_template_variant, rd.left_template_look, rd.left_template_variant, rd.right_edge_right, rd.right_edge_left, rd.left_edge_right, rd.left_edge_left, rd.right_profile, rd.left_profile);
                if let Some(u) = look { println!("   look: {u:?}"); }
                if let Some(DataPayload::Road(d)) = l.data.get(&it.header.uid) {
                    for (n, s) in [("R", &d.right), ("L", &d.left)] {
                        println!("   {n}: sidewalk '{}' terrain_size {} quads {}x{} mats {:?} models {} {}", s.sidewalk, s.terrain_size.to_f64(), s.terrain.size_x, s.terrain.size_y, s.terrain.materials.iter().map(|m| m.material.to_string()).collect::<Vec<_>>(), s.models[0].model, s.models[1].model);
                    }
                }
            }
            ItemData::Prefab(p) => {
                let Some(pos) = p.head.node_uids.first().and_then(|u| l.node_pos(*u)) else { continue };
                if !near(pos) { continue; }
                println!("PREFAB {:x} {} variant {} parts {:?} origin {} nodes {}", it.header.uid, p.head.model, p.head.variant, p.head.additional_parts.iter().map(|t| t.to_string()).collect::<Vec<_>>(), p.head.origin_index, p.head.node_uids.len());
                for (i, u) in p.head.node_uids.iter().enumerate() {
                    let np = l.node_pos(*u).unwrap_or_default();
                    println!("   node{i} {:.1},{:.1},{:.1} profile {}", np[0], np[1], np[2], p.nodes.get(i).map(|n| n.terrain_profile.to_string()).unwrap_or_default());
                }
                if let Some(DataPayload::Prefab(d)) = l.data.get(&it.header.uid) {
                    println!("   look {}", d.look);
                    for i in 0..6 {
                        let c = &d.corners[i];
                        let q = &d.quads[i];
                        println!("   nt{i} size {} corner '{}' v '{}' l '{}' quads {}x{} mats {:?}", d.node_terrain[i].terrain_size.to_f64(), c.model, c.variant, c.look, q.size_x, q.size_y, q.materials.iter().map(|m| m.material.to_string()).collect::<Vec<_>>());
                    }
                }
                if let Some(u) = defs.prefabs.get(&p.head.model.to_string()) {
                    if let Some(pmd) = u.get("model_desc") {
                        if let Ok(m) = Model::load(&vfs, pmd) {
                            let v = m.variant_index(p.head.variant.0);
                            println!("   pmd {pmd} parts {:?} variants {:?} v_idx {v}", m.part_names.iter().map(|t| wts_formats::map::Token(*t).to_string()).collect::<Vec<_>>(), m.desc.variants.iter().map(|t| wts_formats::map::Token(*t).to_string()).collect::<Vec<_>>());
                            for (pi, _) in m.part_names.iter().enumerate() {
                                let mats: std::collections::BTreeSet<String> = m.pieces.iter().filter(|x| x.part == pi).filter_map(|x| m.desc.materials.first().and_then(|mm| mm.get(x.material)).cloned()).collect();
                                println!("     part{pi} shown {} mats {:?}", m.shows(v, pi), mats);
                            }
                        }
                    }
                }
            }
            ItemData::Terrain(t) => {
                let (Some(pa), Some(pb)) = (l.node_pos(t.node0_uid), l.node_pos(t.node1_uid)) else { continue };
                if !near(pa) && !near(pb) { continue; }
                println!("TERRAIN a {:.1},{:.1} b {:.1},{:.1} R {} L {}", pa[0], pa[2], pb[0], pb[2], t.right.terrain_size.to_f64(), t.left.terrain_size.to_f64());
            }
            _ => {}
        }
        let _ = node_position;
    }
}
#[allow(dead_code)]
pub fn dump_ppd(vfs: &Vfs, ppd: &str, pmd: &str) {
    let d = wts_formats::ppd::parse(&vfs.read(ppd).unwrap()).unwrap();
    println!("PPD {ppd}");
    for (i, n) in d.nodes.iter().enumerate() { println!("  node{i} pos {:?} dir {:?} in {:?} out {:?}", n.position, n.direction, n.input_lanes, n.output_lanes); }
    if let Ok(m) = Model::load(vfs, pmd) {
        println!("  pmd {pmd} min {:?} max {:?} looks {:?} variants {:?} parts {:?}", m.min, m.max, m.desc.looks.iter().map(|t| wts_formats::map::Token(*t).to_string()).collect::<Vec<_>>(), m.desc.variants.iter().map(|t| wts_formats::map::Token(*t).to_string()).collect::<Vec<_>>(), m.part_names.iter().map(|t| wts_formats::map::Token(*t).to_string()).collect::<Vec<_>>());
        for (vi, _) in m.desc.variants.iter().enumerate() { println!("   v{vi} shows {:?}", (0..m.part_names.len()).filter(|&p| m.shows(vi, p)).collect::<Vec<_>>()); }
        for p in &m.pieces { let (mut lo, mut hi) = ([f32::MAX;3],[f32::MIN;3]); for v in &p.positions { for k in 0..3 { lo[k]=lo[k].min(v[k]); hi[k]=hi[k].max(v[k]); } } println!("   piece part {} mat {} ({}) verts {} lo {:?} hi {:?}", p.part, p.material, m.desc.materials[0].get(p.material).cloned().unwrap_or_default(), p.positions.len(), lo, hi); }
    }
}
#[allow(dead_code)]
pub fn near_z0(vfs: &Vfs, pmd: &str) {
    let m = Model::load(vfs, pmd).unwrap();
    for p in &m.pieces { if !m.shows(0, p.part) { continue; } let mut xs: Vec<f32> = p.positions.iter().filter(|v| v[2].abs() < 0.5).map(|v| v[0]).collect(); xs.sort_by(f32::total_cmp); xs.dedup(); println!("part {} x near z0: {:?}", p.part, xs); }
}

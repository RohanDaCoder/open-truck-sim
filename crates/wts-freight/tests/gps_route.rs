//! Acceptance of the stock GPS route (A:/dev/wts-re/specs/gps-complete.md, header and section 11) on the Barstow
//! saves in `run/saves-in/barstow`: the truck's start, the company rule end, the shown pair, the strip and the map
//! panel. Needs the install (WTS_GAME) and the saves (OTS_BARSTOW_SAVES); skips when either is missing.
//! `cargo test -p wts-freight --release --test gps_route -- --ignored --nocapture`

use std::path::PathBuf;

use wts_formats::vfs::Vfs;
use wts_freight::route::{self, GpsRequest, GpsStart, GpsTarget};
use wts_freight::sites::{self, Site};
use wts_jobs::Jobs;
use wts_nav::gps::shown::{self, PanelUnit};
use wts_nav::gps::{GpsGraph, SearchScratch};

fn game() -> PathBuf {
    PathBuf::from(std::env::var("WTS_GAME").unwrap_or_else(|_| "F:/Steam/steamapps/common/American Truck Simulator".into()))
}

fn saves() -> PathBuf {
    std::env::var_os("OTS_BARSTOW_SAVES").map_or_else(|| PathBuf::from("A:/dev/world-truck-sim/run/saves-in/barstow"), PathBuf::from)
}

/// The truck's position in a save slot (`player.truck_placement`).
fn truck_at(save: &str, slot: &str) -> Option<[f64; 3]> {
    let g = wts_save::profile::load_game_file(&saves().join(save).join("save").join(slot).join("game.sii")).ok()?;
    Some(g.summary().ok()?.truck?.pos)
}

struct World {
    gps: std::sync::Arc<GpsGraph>,
    sites: Vec<Site>,
}

fn world() -> Option<World> {
    let game = game();
    if !game.exists() {
        eprintln!("skipped: no install at {}", game.display());
        return None;
    }
    let vfs = Vfs::open(&game).ok()?;
    let jobs = Jobs::new(0);
    let nav_path = wts_nav::cache::path_for(&game).ok()?;
    let sites = sites::load(&vfs, &jobs, "usa", &nav_path).ok()?;
    Some(World { gps: route::gps_graph(&vfs, &jobs)?, sites })
}

fn site(w: &World, company: &str, city: &str) -> usize {
    w.sites.iter().position(|s| s.company == company && s.city == city).unwrap_or_else(|| panic!("{company} in {city}"))
}

fn uid(w: &World, node: u32) -> u64 {
    w.gps.node_uid(node).0
}

/// 11.1, 12 items 1, 4, 6, 15, 16: b_road slot 4 (truck on the start node) to GPW San Diego.
#[test]
#[ignore]
fn s11_1_barstow_to_gpw_san_diego() {
    let (Some(w), Some(truck)) = (world(), truck_at("b_road", "4")) else { return eprintln!("skipped: no install or save") };
    // 3.2: the start is the truck's node, both directions.
    let (start, _) = w.gps.snap(truck, route::SNAP_BARE_M, 0).expect("a start node");
    assert_eq!(uid(&w, start), 0x5371_F032_E21A_2DB8, "start node");
    // 3.3 / 12 item 3: GPW's end state lies 4.5 m from the company item.
    let gpw = site(&w, "gpw_rd_grg", "san_diego");
    let (end, _) = route::company_node(&w.gps, &w.sites[gpw], true).expect("GPW node");
    assert_eq!(uid(&w, end), 0x5371_E47C_559A_3453, "end node");
    let gap = (0..3).map(|i| (w.gps.node_pos(end)[i] - w.sites[gpw].position[i]).powi(2)).sum::<f64>().sqrt();
    println!("GPW end node {gap:.1} m from the company item (stock 4.5)");

    let req = GpsRequest { start: GpsStart::Truck(truck), target: GpsTarget::Site(gpw, true) };
    let mut r = route::gps_search(&w.gps, &w.sites, &req, &mut SearchScratch::default()).expect("a route");
    let pair = r.frame(w.gps.node_pos(start), 0).0;
    let (dist_mi, min) = (shown::strip_distance(pair[0], true), shown::minutes(pair[1]));
    println!(
        "{} edges, cost {:.2}, {} pops, {:.0} ms; shown {:.1} m / {:.1} s; strip \"{} h {} min; {dist_mi} mi\"; panel {:?}",
        r.entries.len() - 1,
        r.cost,
        r.pops,
        r.search_ms,
        pair[0],
        pair[1],
        min / 60,
        min % 60,
        shown::panel_distance(pair[0], true)
    );
    assert_eq!(r.entries.len() - 1, 232, "edges");
    assert!((r.cost - 193_634.53).abs() < 1.0, "cost {}", r.cost);
    assert!((pair[0] - 333_627.0).abs() < 1.0 && (pair[1] - 15_837.7).abs() < 0.1, "shown {pair:?}");
    assert_eq!((dist_mi, min), (207, 264), "strip 4 h 24 min; 207 mi");
    assert_eq!(shown::panel_distance(pair[0], true), (207, PanelUnit::Miles));
}

/// 11.3, 3.4, 12 items 2, 5: a_pickup, the truck in the Elegrid yard and its trailer there: start and target are both
/// the company node 0x5371F030561A35AC; the shown pair is arm A from the truck: 256.21 m / 14.9 s.
#[test]
#[ignore]
fn s11_3_a_pickup_truck_to_trailer_in_the_yard() {
    let (Some(w), Some(truck)) = (world(), truck_at("a_pickup", "1")) else { return eprintln!("skipped: no install or save") };
    let elegrid = site(&w, "ele_epw_svc", "barstow");
    let (node, _) = route::company_node(&w.gps, &w.sites[elegrid], false).expect("Elegrid node");
    assert_eq!(uid(&w, node), 0x5371_F030_561A_35AC, "company rule node");
    // 12 item 2: the start is not a hidden lane near the truck but the company node, 85.4 m away.
    let d = (0..3).map(|i| (w.gps.node_pos(node)[i] - truck[i]).powi(2)).sum::<f64>().sqrt();
    let req = GpsRequest { start: GpsStart::Yard(elegrid), target: GpsTarget::Site(elegrid, false) };
    let mut r = route::gps_search(&w.gps, &w.sites, &req, &mut SearchScratch::default()).expect("a route");
    let pair = r.frame(truck, 0).0;
    println!("truck {d:.2} m from the node; shown {:.2} m / {:.1} s; panel {:?}", pair[0], pair[1], shown::panel_distance(pair[0], true));
    assert!((d - 85.40).abs() < 0.05, "truck to node {d}");
    assert!((pair[0] - 256.21).abs() < 0.05 && (pair[1] - 14.9).abs() < 0.05, "shown {pair:?}");
    assert_eq!((shown::strip_distance(pair[0], true), shown::minutes(pair[1])), (0, 0), "strip 0 min; 0 mi");
    assert_eq!(shown::panel_distance(pair[0], true), (279, PanelUnit::Yards), "panel 279 yd");
}

/// 3.4 [inferred] arm (spec: does not occur in the stock freight flow): a trailer outside any company yard is a bare
/// position snapped with the 50 m box. A target on the b_road start node itself gives a route of no edges there.
#[test]
#[ignore]
fn s3_4_inferred_trailer_outside_a_yard_snaps_with_the_50_m_box() {
    let (Some(w), Some(truck)) = (world(), truck_at("b_road", "4")) else { return eprintln!("skipped: no install or save") };
    let req = GpsRequest { start: GpsStart::Truck(truck), target: GpsTarget::Position(truck) };
    let r = route::gps_search(&w.gps, &w.sites, &req, &mut SearchScratch::default()).expect("a route");
    assert_eq!(r.entries.len(), 1, "start and target on one node");
    assert_eq!(uid(&w, GpsGraph::node_of(r.entries[0].state)), 0x5371_F032_E21A_2DB8);
    // Far from any kept item (2 km above the map) the 50 m box finds nothing: no route.
    let req = GpsRequest { start: GpsStart::Truck(truck), target: GpsTarget::Position([truck[0], truck[1] + 2000.0, truck[2]]) };
    assert!(route::gps_search(&w.gps, &w.sites, &req, &mut SearchScratch::default()).is_none());
}

/// 9, 12 item 17: the offer km table (`market_km::build_gps`) for the 7 measured pairs. Sources are company rule
/// nodes (3.5); a target city's company is the one whose nearest node is the measured target node (spec 9 runs).
#[test]
#[ignore]
fn s9_offer_km_seven_pairs() {
    let Some(w) = world() else { return };
    let pairs = [
        (("st_met_wrk", "gillette"), 0x5D3F_0F85_2901_0C14u64, 307),
        (("st_met_wrk", "gillette"), 0x3A5C_07A0_0AD1_91BF, 244),
        (("st_met_wrk", "gillette"), 0x3A5C_079C_1951_CB1A, 194),
        (("st_met_wrk", "gillette"), 0x42DD_66C0_E151_590A, 389),
        (("flv_food_str", "rapid_city"), 0x5D3F_0F85_2901_0C14, 210),
        (("flv_food_str", "rapid_city"), 0x3A5C_07A0_5211_084D, 236),
        (("ele_epw_svc", "barstow"), 0x5371_E47C_559A_3453, 328),
    ];
    let t = std::time::Instant::now();
    let table = wts_freight::market_km::build_gps(&w.gps, &w.sites, &Jobs::new(0));
    println!("offer km table: {} yards in {:.1} s", table.n, t.elapsed().as_secs_f64());
    let mut bad = Vec::new();
    for ((company, city), target, km) in pairs {
        let from = site(&w, company, city);
        let (src, _) = route::company_node(&w.gps, &w.sites[from], true).expect("source node");
        let to = (0..w.sites.len()).find(|&i| w.gps.snap(w.sites[i].position, route::SNAP_ITEM_M, 0).is_some_and(|n| uid(&w, n.0) == target)).expect("target site");
        let got = table.get(from, to);
        println!("{company} {city} (node {:#X}) -> {} {}: stock {km}, ours {got:?}", uid(&w, src), w.sites[to].company, w.sites[to].city);
        if got != Some(km) {
            bad.push((company, w.sites[to].city.clone()));
        }
    }
    assert!(bad.is_empty(), "pairs off: {bad:?}");
}

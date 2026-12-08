//! The job list from the stock offer generator (`wts_freight::market`, job-offers.md), behind
//! `OTS_STOCK_OFFERS=1` (job_menu.rs reads it; `freight_yard.rs` `stock_offers_env` prints it).

use std::path::Path;

use wts_formats::vfs::Vfs;
use wts_freight::defs::Defs;
use wts_freight::{offers, sites};
use wts_jobs::Jobs;

/// The picker takes its list from [`stock_offers`] (`OTS_STOCK_OFFERS=1`) instead of `offers::offers`.
pub(super) fn stock_wanted() -> bool {
    std::env::var_os("OTS_STOCK_OFFERS").is_some_and(|v| v != "0")
}

/// The stock generator (`wts_freight::market`, job-offers.md) at minute 600 of a new profile (one
/// visited city, skills at rank 0, `seed` low 32 bits seeding it), and the offers of `city`'s
/// companies as the job list shows them (job-offers-answers.md: company order then slot order,
/// sorted by pay high to low, then destination city A-Z, then the soonest expiry; the third field marks
/// `market::first_job`, the offer a new career in `city` starts with), with the quick-job
/// pay of `wts_economy::pay` at level 0. Each offer carries a line saying what the generator drew.
/// Destination km is the yard km table (`market_km`, tc x lane length). Ours, not stock: the drive
/// starts from the source's first load place a 53 ft trailer fits (`offers::leave`, draw 0).
#[allow(clippy::too_many_arguments)]
pub(super) fn stock_offers(vfs: &Vfs, jobs: &Jobs, graph: &wts_nav::Graph, fdefs: &Defs, fsites: &[sites::Site], nav_path: &Path, city: &str, seed: u64) -> anyhow::Result<Vec<(offers::Offer, String, bool)>> {
    use wts_freight::{market, market_input, market_km};
    let cost = wts_freight::mode0::costs(graph, &wts_freight::mode0::Limits::load(vfs), &wts_freight::mode0::lane_classes(vfs), &wts_freight::mode0::Params::default());
    let table = market_km::load_or_build(graph, &cost, fsites, jobs, &nav_path.with_extension("yardkm"))?;
    let cargoes = market_input::cargoes(fdefs);
    let mut companies = market_input::companies(fdefs, fsites, &|a, b| table.get(a, b));
    wts_freight::roadworks::assign(&mut companies, wts_freight::roadworks::START_MINUTE);
    // The country (state) of each company's city, for trailer variants with a country list (3.3 step 9).
    let country: std::collections::HashMap<String, String> = wts_formats::defs::definitions(vfs, "/def", "city")
        .into_values()
        .map(|u| (u.short_name().rsplit('.').next().unwrap_or("").to_string(), u.get("country").unwrap_or("").trim().to_string()))
        .collect();
    for c in &mut companies {
        c.country = country.get(&c.city).cloned().unwrap_or_default();
    }
    let units = market_input::DefsUnits::new(fdefs);
    let world = market::World { companies: &companies, cargoes: &cargoes, trucks: market_input::trucks(vfs), units: &units, rules: market::Rules::default(), skills: market::Skills::default() };
    let mut m = market::Market::new(&world, seed as u32, 600);
    m.visited_cities = 1;
    m.start(&world);
    let econ = wts_economy::EconomyDefs::load(vfs);
    let first = market::first_job(&world, &m, city);
    let mut rows: Vec<(i64, String, u32, offers::Offer, String, bool)> = Vec::new();
    for (c, comp) in companies.iter().enumerate().filter(|(_, c)| c.city == city) {
        for (s, slot) in m.slots[c].iter().enumerate() {
            let Some(o) = &slot.offer else { continue };
            let cg = &cargoes[o.cargo];
            let Some(fc) = fdefs.cargoes.get(&cg.token) else { continue };
            let trailer = cg.trailers[o.trailer].def;
            let pay = |kind| {
                let job = wts_economy::JobInputs { kind, units: o.units, distance_km: o.km, urgency: u32::from(o.urgency), ferry_price: i64::from(o.ferry_price), cargo: wts_economy::CargoPay { unit_reward_per_km: fc.unit_reward_per_km, fragility: fc.fragility, valuable: fc.valuable, adr_class: fc.adr_class } };
                wts_economy::pay(&econ, &job, 0, &wts_economy::Skills::default()).total()
            };
            let (Some((from, pickup)), Some((to, unload))) = (offers::leave(graph, &fsites[c], fdefs.trailers[trailer].length, 0), offers::arrive(graph, &fsites[o.target])) else { continue };
            let Some(road_m) = offers::road_m(graph, from, to) else { continue };
            let quick = pay(wts_economy::JobKind::Quick);
            let target = &companies[o.target];
            let line = format!(
                "{}@{} slot {s}{}: {} -> {}@{}, {} km, x{} ({:.0} kg) on {}, truck {}, urgency {}, expires {}, freight market pay {}",
                comp.token,
                comp.city,
                if first == Some((c, s)) { " (first job)" } else { "" },
                cg.token,
                target.token,
                target.city,
                o.km,
                o.units,
                o.units as f32 * fc.mass,
                fdefs.trailers[trailer].name,
                o.truck.as_deref().unwrap_or("-"),
                o.urgency,
                o.expiry,
                pay(wts_economy::JobKind::FreightMarket)
            );
            let offer = offers::Offer { cargo: cg.token.clone(), source: c, dest: o.target, trailer, units: o.units, cargo_kg: o.units as f32 * fc.mass, road_m, map_km: f64::from(o.km), pay: quick as f64, drawn: fdefs.drawable(trailer), from, to, pickup, unload };
            rows.push((quick, target.city.clone(), o.expiry, offer, line, first == Some((c, s))));
        }
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    Ok(rows.into_iter().map(|r| (r.3, r.4, r.5)).collect())
}

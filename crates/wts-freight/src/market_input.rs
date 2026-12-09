//! The inputs of [`crate::market`] from the player's install: cargoes, companies (one per map
//! item, so per [`Site`]), their slots, destination lists, the company truck names and the units.
//!
//! From the spec `job-offers.md`: slots are the item's spawn nodes (2); the destination list
//! (3.10) holds every other company whose definition takes something the source ships (all of
//! them when none does), by whole road km, sorted by km; the truck lists are file stems (3.3
//! step 11). Ours, where the spec is open: a cargo's trailer list is the trailer definitions of a
//! body type it lists (single trailers, length from the definition, no country list); units are
//! [`Defs::load_of`]; equal-km destinations keep site order.

use std::collections::BTreeMap;

use wts_formats::vfs::Vfs;

use crate::defs::Defs;
use crate::market::{CargoIn, CompanyIn, Dest, TrailerOpt, Trucks, Units};
use crate::sites::Site;

/// Cargo tokens in [`Defs::cargoes`] order, as indices for the market.
pub fn cargo_index(defs: &Defs) -> BTreeMap<String, usize> {
    defs.cargoes
        .keys()
        .enumerate()
        .map(|(i, k)| (k.clone(), i))
        .collect()
}

/// Every cargo of the install with its trailer list.
pub fn cargoes(defs: &Defs) -> Vec<CargoIn> {
    defs.cargoes
        .values()
        .map(|c| {
            let trailers = defs
                .trailers
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    t.chain_type == "single" && c.body_types.iter().any(|b| *b == t.body_type)
                })
                .map(|(i, t)| TrailerOpt {
                    def: i,
                    length: t.length,
                    countries: Vec::new(),
                    kind: 0,
                    multi: t.mass_ratios > 1,
                })
                .collect();
            CargoIn {
                token: c.token.clone(),
                weight: c.prob_coef,
                heavy: c.heavy,
                valuable: c.valuable,
                fragility: c.fragility,
                adr_class: c.adr_class,
                min_km: c.min_km,
                max_km: c.max_km,
                trailers,
            }
        })
        .collect()
}

/// One company per site, with its slots and cargo lists; `km(a, b)` is the whole road km from
/// site `a` to site `b` (`None` with no route). Sites that share no cargo are left out of each
/// other's lists unless the source has no taker at all (3.10).
pub fn companies(
    defs: &Defs,
    sites: &[Site],
    km: &dyn Fn(usize, usize) -> Option<u32>,
) -> Vec<CompanyIn> {
    let index = cargo_index(defs);
    let ids = |list: &[String]| {
        list.iter()
            .filter_map(|t| index.get(t).copied())
            .collect::<Vec<usize>>()
    };
    let out_in: Vec<(Vec<usize>, Vec<usize>, bool)> = sites
        .iter()
        .map(|s| match defs.companies.get(&s.company) {
            Some(c) => (ids(&c.cargo_out), ids(&c.cargo_in), true),
            None => (Vec::new(), Vec::new(), false),
        })
        .collect();
    sites
        .iter()
        .enumerate()
        .map(|(a, s)| {
            let takes = |b: usize| out_in[b].1.iter().any(|k| out_in[a].0.contains(k));
            let any = (0..sites.len()).any(|b| b != a && takes(b));
            let mut dests: Vec<Dest> = (0..sites.len())
                .filter(|&b| b != a && (!any || takes(b)))
                .filter_map(|b| {
                    km(a, b).filter(|&k| k > 0).map(|k| Dest {
                        company: b,
                        km: k,
                        ferry_time: 0,
                        ferry_price: 0,
                    })
                })
                .collect();
            dests.sort_by_key(|d| d.km);
            CompanyIn {
                token: s.company.clone(),
                city: s.city.clone(),
                position: s.position,
                nodes: s.spots.iter().map(|p| p.flags).collect(),
                cargo_out: out_in[a].0.clone(),
                cargo_in: out_in[a].1.clone(),
                dests,
                live: out_in[a].2,
                uid: s.uid,
                timed: s.timed,
                ..CompanyIn::default()
            }
        })
        .collect()
}

/// The company truck names: the `.sii` file stems of `/def/vehicle/truck_company/`, `heavy/` and
/// `double/` over all archives.
pub fn trucks(vfs: &Vfs) -> Trucks {
    let stems = |dir: &str, prefix: &str| {
        let (files, _) = vfs.list(dir);
        let mut v: Vec<String> = files
            .iter()
            .filter_map(|f| f.strip_suffix(".sii"))
            .map(|s| format!("{prefix}{s}"))
            .collect();
        v.sort();
        v.dedup();
        v
    };
    let root = "/def/vehicle/truck_company";
    Trucks::new(
        stems(root, ""),
        stems(&format!("{root}/heavy"), "heavy/"),
        stems(&format!("{root}/double"), "double/"),
    )
}

/// Units by [`Defs::load_of`] (ours: the job unit calculator is not specified).
pub struct DefsUnits<'a> {
    pub defs: &'a Defs,
    /// Cargo tokens in market index order.
    pub tokens: Vec<&'a str>,
}

impl<'a> DefsUnits<'a> {
    pub fn new(defs: &'a Defs) -> Self {
        DefsUnits {
            defs,
            tokens: defs.cargoes.keys().map(String::as_str).collect(),
        }
    }
    fn load(&self, cargo: usize, t: &TrailerOpt) -> u32 {
        let c = &self.defs.cargoes[self.tokens[cargo]];
        self.defs.load_of(c, &self.defs.trailers[t.def]).0
    }
}

impl Units for DefsUnits<'_> {
    fn capacity(&self, cargo: usize, t: &TrailerOpt) -> u32 {
        self.load(cargo, t)
    }
    fn units(&self, cargo: usize, t: &TrailerOpt, _: usize, _: usize) -> u32 {
        self.load(cargo, t)
    }
}

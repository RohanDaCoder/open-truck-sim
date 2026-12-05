//! The M1 benchmark: a scripted fly-through route over the map's roads, a runner
//! that steps a camera along it and times every frame, and the gate that fails
//! a run with a slow frame or a regression.
//!
//! It does not depend on the renderer. The caller hands [`runner::fly`] a
//! callback that does one frame of work (stream, cull, draw) for a camera pose.
//!
//! # Route file (`bench/route-ats-500.json`, format version 1)
//!
//! Our own data: positions only, no game content. One JSON object:
//!
//! | field | meaning |
//! |---|---|
//! | `format` | always `"wts-bench-route"` |
//! | `version` | `1` |
//! | `name`, `map` | route name and the map folder it was walked from (`usa`) |
//! | `map_scale` | real metres per map metre used for miles (ATS: 20) |
//! | `camera_height_m` | camera height above the road points |
//! | `look_ahead_m` | the camera looks at the route point this far ahead |
//! | `max_gap_m` | no two neighbouring points are further apart than this |
//! | `length_m` | polyline length in map metres |
//! | `length_mi` | `length_m * map_scale / 1609.344` |
//! | `points` | `[[x, y, z], ...]` f64 world metres, on the road surface, in travel order |
//! | `speed_mps` | one speed per point, map metres per second |
//!
//! Axes are the map's: x east, y up, z south; the unit is the metre. `points`
//! is a connected polyline: consume it as `&[[f64; 3]]` ([`route::Route::points`]).
//!
//! # Miles
//!
//! Route miles are the miles the game shows the player. The ATS map is built at
//! 1:20 outside cities, so one map metre stands for 20 real metres:
//! `miles = map_metres * 20 / 1609.344`. 500 mi is about 40.2 km of map.
//! Source: SCS Software's own statements of the ATS map scale, as collected on
//! the Truck Simulator Wiki page "American Truck Simulator" (map scale 1:20;
//! ETS2 is 1:19). City interiors use a larger scale in the game; the route
//! ignores that and uses 1:20 throughout.
//!
//! # Frame log (format version 1)
//!
//! Written by [`runner::FrameLog::save`], read by the gate: `total_ms` and
//! `route_m` hold one value per frame, `systems` one named column of
//! milliseconds per system, `miles_per_m` turns `route_m` into route miles.

pub mod gate;
pub mod generate;
pub mod route;
pub mod runner;

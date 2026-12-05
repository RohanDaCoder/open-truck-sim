//! The drivable truck.
//!
//! - [`data`]: a stock truck's numbers, read at run time from the player's
//!   game files (`.sii` definitions, chassis and tire models).
//! - [`truck`]: the fixed-tick simulation (120 Hz, 4 substeps) on a
//!   `rapier3d` rigid body, with our own suspension, tire and powertrain
//!   forces.
//! - [`collision`]: ground collision per sector from `wts_world` packages,
//!   built on background jobs.
//! - [`state`]: the per-tick [`TruckState`] and the replay hash.
//!
//! A tick: `world.poll()`, then `world.view(truck.position())`; when that is
//! `None` a needed sector is still loading and the simulation waits (it does
//! not tick), otherwise `truck.tick(controls, &view)`. The controls must have
//! gone through an input-log frame (`wts_input::InputLog::push`), which is
//! what makes a replay exact.
//!
//! `wts_trace::init` must have run before the first tick (the tick opens a
//! Tracy zone).

pub mod collision;
pub mod data;
pub mod state;
pub mod truck;

pub use collision::{CollisionView, CollisionWorld, Hit, SectorCollision};
pub use data::{TruckChoice, TruckSpec};
pub use state::{MAX_WHEELS, ReplayHash, TruckState};
pub use truck::{Range, SUBSTEPS, TICK_HZ, Truck, Tuning};

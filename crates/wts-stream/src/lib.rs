//! World streaming.
//!
//! - [`pos`]: `f64` world positions, the sector grid and the one function that
//!   turns them into `f32` for the renderer, [`to_render_space`].
//! - [`index`]: which sectors of a map exist.
//! - [`streamer`]: decides every frame which sectors to load and unload.
//! - [`loader`]: the [`SectorLoader`] trait the real loading plugs into, a fake
//!   loader for tests and an adapter that runs a closure on `wts-jobs`.

pub mod index;
pub mod loader;
pub mod pos;
pub mod streamer;

pub use index::SectorIndex;
pub use loader::{FakeLoader, JobsLoader, LoaderEvent, SectorLoader};
pub use pos::{SECTOR_SIZE, SectorId, WorldPos, to_render_space};
pub use streamer::{SectorState, StreamConfig, StreamStats, Streamer};

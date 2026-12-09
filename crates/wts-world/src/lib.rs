//! The world: map sectors around a spot, built into instances and meshes.
//!
//! Two ways in:
//! - [`build`]: one area around a spot, on the calling thread (`wts shot`).
//! - [`sector`] and [`loader`]: one 4,000 m sector at a time as background
//!   jobs, cached on disk, fed to `wts_stream::Streamer` (streaming).

pub mod bent;
pub mod bent_audit;
pub mod bent_gpu;
pub mod build;
pub mod collide;
pub mod content;
pub mod curve_coll;
pub mod detail;
pub mod items;
pub(crate) mod legacy_road;
pub mod loader;
pub mod map;
pub mod rail;
mod road_posts;
pub mod sector;
pub mod sidewalk;
pub mod signs;
mod standin;
pub mod terrain;
mod veg_pool;
pub mod vegetation;
pub mod visibility;

pub use build::{Area, Draw, Instance, MeshClass, Scene, build};
pub use loader::WorldLoader;
pub use map::{Loaded, MapIndex, SECTOR_SIZE};
pub use sector::{BuildInfo, SectorBuilder, SectorDraw, SectorInstance, SectorPackage};

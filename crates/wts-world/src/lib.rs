//! The world: map sectors around a spot, built into instances and meshes.

pub mod build;
pub mod items;
pub mod map;
pub mod sidewalk;
pub mod terrain;
pub mod vegetation;

pub use build::{Area, Draw, Instance, Scene, build};
pub use map::{Loaded, MapIndex, SECTOR_SIZE};

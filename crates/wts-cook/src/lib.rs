//! The asset cooker.
//!
//! Game models become [`CookedMesh`]: compact 24-byte vertices, per-piece
//! submeshes, up to four automatic LODs (meshoptimizer simplification, each
//! with its world-space error so the GPU can pick a LOD by projected size) and
//! meshlets of at most 64 vertices and 124 triangles for each LOD, with
//! bounding spheres and normal cones for GPU culling. The same function cooks
//! meshes the world builds at load (bent road templates, terrain).
//!
//! Textures become [`CookedTexture`]: block-compressed textures stay exactly as
//! the game ships them (re-encoding lossy blocks only loses quality), and
//! uncompressed ones are encoded to BC7.
//!
//! Everything is cached under `cache/` keyed by the source path; each file
//! records the source's [`wts_formats::vfs::Stamp`] and the cooker version, so
//! after a game update only files whose stamp changed are cooked again.
//!
//! The whole-map cook ([`all`], the `wts-cook` binary) fills a second, persistent
//! cache outside the repository: flat blobs ([`blob`]) in zstd-wrapped pack
//! files with a memory-mapped index, read through [`store::Store`].

pub mod all;
pub mod blob;
pub mod cache;
pub mod mesh;
pub mod store;
pub mod texture;

pub use cache::Cache;
pub use store::{Decoder, Store, open};
pub use mesh::{CookedMesh, GpuMeshlet, Lod, MAX_LODS, MeshInput, PieceExtra, Submesh, Vertex, VertexExtra, cook_mesh, cook_mesh_ex};
pub use texture::{CookedTexture, cook_texture};

/// Bumped whenever a cooked layout or the cooking itself changes.
pub const COOK_VERSION: u32 = 1;

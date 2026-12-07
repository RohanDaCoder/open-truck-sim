//! Readers for the player's own game files. Nothing here writes into the game
//! folder or copies game data into this repository.
//!
//! - [`vfs`]: HashFS v2 archives plus mod archives (v1, v2, ZIP),
//!   memory-mapped, including packed textures.
//! - [`hashfs1`]: the HashFS v1 reader behind [`vfs`]'s mod mounting.
//! - [`zipmod`]: the ZIP mod reader behind [`vfs`]'s mod mounting.
//! - [`model`]: `.pmd` (model descriptor) and `.pmg` (geometry).
//! - [`locator`]: attachment points of a `.pmg`.
//! - [`material`]: `.mat` text materials.
//! - [`texture`]: `.tobj` + `.dds` and packed archive textures.
//! - [`defs`]: the `.sii` world definitions the map refers to.
//! - [`stock`]: runs the map readers over a whole stock map (a check, no output files).
//! - Map sectors come from `rw_scsmap` (re-exported as [`map`]), `.sii`
//!   units and prefab descriptors from `rw_catalog` ([`sii`], [`ppd`]).

pub mod anim;
pub mod collision;
pub mod defs;
pub mod hashfs1;
pub mod locator;
pub mod material;
pub mod model;
pub mod stock;
pub mod texture;
pub mod vfs;
pub mod zipmod;

pub use rw_catalog::ppd;
pub use rw_catalog::sii;
pub use rw_scsmap as map;

/// Packs a token (up to 12 characters of `0-9a-z_`) the way the game's files
/// store names: base 38, first character in the lowest digit.
pub fn token(text: &str) -> u64 {
    const CHARS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz_";
    let mut value = 0u64;
    let mut scale = 1u64;
    for c in text.bytes() {
        let digit = CHARS
            .iter()
            .position(|&x| x == c)
            .map_or(0, |p| p as u64 + 1);
        value = value.wrapping_add(digit.wrapping_mul(scale));
        scale = scale.wrapping_mul(38);
    }
    value
}

/// The text of a packed token.
pub fn token_text(value: u64) -> String {
    rw_catalog::token_text(value)
}

#[cfg(test)]
mod tests {
    #[test]
    fn token_round_trip() {
        for t in ["visible", "us_tmpl11", "coll", "a_b_9"] {
            assert_eq!(super::token_text(super::token(t)), t);
        }
    }
}

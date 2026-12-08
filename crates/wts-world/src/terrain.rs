//! Terrain cross-section: heights from `terrain_profile` definitions and the
//! per-vertex position overrides stored in a side's quad grid.
//!
//! # Sources
//!
//! - Public: TruckLib (`TruckLib/ScsMap/TerrainQuadData.cs`, `EdgeTerrain.cs`,
//!   `RoadTerrain.cs`, MIT): the quad grid holds `Rows` x `Cols` quads, the
//!   row widths run 1, 1, 1, 2, 6, 6, 10, 10, 10, ... metres away from the
//!   road, `Coefficient` is the "vertical scale coefficient of the terrain
//!   profile", and the vertex offsets are `(x: u16, y: u16, Vector3)` records
//!   "relative to the position of the backward node" (a TODO in TruckLib says
//!   the encoding is hard to work with).
//! - Public: the SCS modding wiki "Definition files" / "Unit (sii) format".
//! - Roadwright (own code, `rw-scsmap` item layout, `rw-edit` `editor/defs.rs`
//!   reading the `step` list, `docs/format-notes.md` column counts per terrain
//!   size).
//! - Measured on the local ATS 1.62 install by reading its own files at test
//!   time (nothing from it is copied here): see "Format facts".
//!
//! # Format facts
//!
//! `def/world/terrain_profile.sii` (ATS 1.62: 130 units named
//! `terrain.profileN`, plus a few `profileNNuk`-style names) holds one unit
//! per profile, keyed by the map token (`profile0`, `profile15`, ...):
//!
//! ```text
//! terrain_profile : terrain.profile12 {
//!     name: "hills2"
//!     height[]: 0      step[]: 1
//!     height[]: -0.2   step[]: 1
//!     ...
//! }
//! ```
//!
//! `height[]` and `step[]` are paired lists (usually 16 entries, 6..38 seen).
//! `step[i]` is the width in metres of the i-th quad column counted from the
//! road edge outward; `height[i]` is the height, in metres above the road
//! edge, of the INNER edge of that column, i.e. at distance `step[0..i]`
//! summed, so `height[0]` is the road-edge vertex. (Inferred from the two
//! profiles whose names say their shape: "down straight" falls a steady 0.2 m
//! per metre and "down dam" a steady 0.7 with one flat berm only under this
//! pairing; with the height at the outer edge neither is straight. Seen on
//! the map: with the outer pairing the bank of a highway in sector -24,-16
//! lay 5 m too high 30 m out and covered half of a ramp the game shows clear.
//! Heights reach -680..395 m. 123 of 130 profiles start at 0; for the other
//! seven the edge vertex is taken at `height[0]` too, which is not checked.)
//! The profile heights are
//! multiplied by the road's per-side `*_profile_coef` / `TerrainSide.profile_coef`.
//!
//! The number of columns is the count of steps needed to reach the terrain
//! size (`terrain_size`, metres): the last vertex is clamped to the size, its
//! height is that column's height. So 6 and 10 m give 5 columns, 20 m gives 7,
//! 50 m gives 10 with profile0. A `QuadInfo` has `size_x` = columns across and
//! `size_y` = segments along the item. Vertices are therefore
//! `(size_x + 1)` across by `(size_y + 1)` along.
//!
//! Vertex offsets (`QuadInfo.offsets`, only for vertices the author moved):
//! `x` is the vertex index ALONG the item (0..=size_y), `y` the vertex index
//! ACROSS it (0..=size_x, 0 = road edge). Measured: with `size_x = 6`,
//! `size_y = 1` the y values reach 6 and x only 0 and 1. `value` is an
//! absolute position, not a delta from the profile vertex: relative to the
//! backward node (node0), in world axes (not node-local), and its Y replaces
//! the profile height entirely (it includes road elevation). Checked: a
//! vertex at along 0, across 2 sits at about 8.7 m right of node0 (world -x for
//! a road running +z), at height equal to the node's, and the left side of a
//! road running +z has +x values.
//!
//! # Approximated
//!
//! - Heights between vertices are linear; the game's row interpolation is
//!   not known.
//! - A missing profile gives height 0 (flat), as the game's default `profile0`
//!   is flat.

use wts_formats::sii::Unit;
use wts_formats::map::common::QuadInfo;

/// One terrain cross-section: column widths and the height at the inner edge
/// of each column, before the per-item coefficient.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Profile {
    pub name: String,
    /// Width of each column, metres, from the road edge outward.
    pub steps: Vec<f32>,
    /// Height above the road edge at the inner end of each column, metres: `heights[0]` is the
    /// road-edge vertex, `heights[k]` the vertex `steps[..k]` summed away from it.
    pub heights: Vec<f32>,
}

impl Profile {
    /// Reads a `terrain_profile` unit. `None` when it has no steps.
    pub fn parse(unit: &Unit) -> Option<Profile> {
        let steps: Vec<f32> = unit.all("step").filter_map(|v| v.trim().parse().ok()).collect();
        if steps.is_empty() {
            return None;
        }
        let mut heights: Vec<f32> = unit.all("height").filter_map(|v| v.trim().parse().ok()).collect();
        // Unpaired lists: hold the last height (or flat) for the missing ones.
        let last = heights.last().copied().unwrap_or(0.0);
        heights.resize(steps.len(), last);
        Some(Profile { name: unit.get("name").unwrap_or_default().to_string(), steps, heights })
    }

    /// Cross-section vertices for a strip of `size_m`: `(distance from the
    /// road edge, unscaled height)`, starting at the road edge with `heights[0]`. The last vertex
    /// is clamped to `size_m`. The vertex count is the quad grid's
    /// `size_x + 1`.
    pub fn vertices(&self, size_m: f32) -> Vec<(f32, f32)> {
        let mut out = vec![(0.0, self.heights.first().copied().unwrap_or(0.0))];
        if size_m <= 0.0 || self.steps.is_empty() {
            return out;
        }
        let mut reach = 0.0f32;
        // The game's grid is capped at 63 columns (see rw-edit); no stock profile gets near it.
        for i in 0..64 {
            reach += self.steps[i.min(self.steps.len() - 1)];
            let h = self.heights[(i + 1).min(self.heights.len() - 1)];
            out.push((reach.min(size_m), h));
            if reach >= size_m - 1e-4 {
                break;
            }
        }
        out
    }

    /// Quad columns across a strip of `size_m`.
    pub fn columns(&self, size_m: f32) -> usize {
        self.vertices(size_m).len() - 1
    }
}

/// Height above the road edge at `across_m` metres from it, on a strip of
/// `size_m`, with the item's profile coefficient `coef`. No profile (or an
/// empty strip) is flat. Distances past the strip hold the outer height.
/// Linear between the profile's vertices.
pub fn height(profile: Option<&Profile>, coef: f32, across_m: f32, size_m: f32) -> f32 {
    let Some(p) = profile else { return 0.0 };
    let v = p.vertices(size_m);
    let d = across_m.max(0.0);
    let Some(i) = v.iter().position(|&(dist, _)| dist >= d) else {
        return v.last().map_or(0.0, |l| l.1 * coef);
    };
    if i == 0 {
        return v[0].1 * coef;
    }
    let ((d0, h0), (d1, h1)) = (v[i - 1], v[i]);
    let t = if d1 > d0 { (d - d0) / (d1 - d0) } else { 1.0 };
    (h0 + (h1 - h0) * t) * coef
}

/// The author-moved position of one terrain vertex, if there is one:
/// `[x, y, z]` relative to the item's backward node (node0), in world axes,
/// y absolute (it replaces profile height and road height).
/// `along_idx` runs 0..=`size_y`, `across_idx` 0..=`size_x` (0 = road edge).
pub fn quad_offset(quads: &QuadInfo, along_idx: u16, across_idx: u16) -> Option<[f32; 3]> {
    quads
        .offsets
        .iter()
        .rev() // the later record wins if one is stored twice
        .find(|o| o.x == along_idx && o.y == across_idx)
        .map(|o| [o.value.x, o.value.y, o.value.z])
}

/// Material and colour of one painted vertex value, packed as
/// `material | colour << 4` (an index into [`keyed`]'s list).
///
/// Bit layout read off the stock map data (Barstow, 2026-12): bits 0-3 first
/// material, 4-7 second material, 8-11 the second material's weight in
/// sixteenths, 12-15 index into the quad grid's colour list. A vertex shows
/// its second material once that weight passes half; the two are not blended.
pub fn vertex_key(q: u32) -> usize {
    let (m0, m1, weight, color) = (q & 0xf, (q >> 4) & 0xf, (q >> 8) & 0xf, (q >> 12) & 0xf);
    ((if weight >= 8 { m1 } else { m0 }) | color << 4) as usize
}

/// One cell's quad word, per spec format-unknowns ("Answers to the renderer lane, 2026-12-07";
/// three readers agree): bits 0-3 material A, 4-7 material B, 8-11 the corners that take B
/// (V0 bit 9, V1 bit 11, V2 bit 8, V3 bit 10), 12-27 one colour index per corner (V0 12-15,
/// V2 16-19, V1 20-23, V3 24-27), bit 28 no detail vegetation, 29-30 hi-poly override.
/// Corners: V0 = (row r, column c), V1 = (r + 1, c), V2 = (r, c + 1), V3 = (r + 1, c + 1);
/// rows run along the item, columns across. [`QuadWord::corner`] maps a row/column step to one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuadWord(pub u32);

impl QuadWord {
    pub fn a(self) -> usize {
        (self.0 & 0xf) as usize
    }

    pub fn b(self) -> usize {
        (self.0 >> 4 & 0xf) as usize
    }

    /// Which corners (V0..V3) take material B. Per-corner mode on: each flagged corner;
    /// off: any flag set gives all four corners B.
    pub fn takes_b(self, per_corner: bool) -> [bool; 4] {
        let flags = [9, 11, 8, 10].map(|bit| self.0 >> bit & 1 != 0);
        if per_corner { flags } else { [flags.iter().any(|&f| f); 4] }
    }

    /// Colour index (into the grid's colour list) of corners V0..V3.
    pub fn colors(self) -> [usize; 4] {
        [12, 20, 16, 24].map(|shift| (self.0 >> shift & 0xf) as usize)
    }

    /// Corner number (V0..V3) of the vertex `dr` rows and `dc` columns from the cell's first.
    pub fn corner(dr: usize, dc: usize) -> usize {
        dr + 2 * dc
    }
}

/// What one stored cell draws with: the material key and the vertex colour of its corners V0..V3.
///
/// Key: A's `.mat` when no corner takes B or A = B, B's when all four do, else the generated two-layer pair
/// `A+B` (`wts_render::scene::ground_pair`), per format-unknowns answers (b). Vertex colour: rgb = the corner's
/// palette colour, linear, at half scale (the shader doubles it: a stored 0.5 is no tint, as for every mesh
/// colour); alpha 255 where the corner takes B, else 0 ([inferred] direction, checked against a stock still).
/// Palette entries are red-low (see [`keyed`]); a missing entry is white. `mats` are plain `.mat` paths.
pub fn cell_paint(q: u32, per_corner: bool, mats: &[String], colors: &[u32]) -> (String, [[u8; 4]; 4]) {
    let w = QuadWord(q);
    let mat = |i: usize| mats.get(i).or(mats.first()).cloned().unwrap_or_default();
    let b = w.takes_b(per_corner);
    let key = if w.a() == w.b() || b.iter().all(|&x| !x) {
        mat(w.a())
    } else if b.iter().all(|&x| x) {
        mat(w.b())
    } else {
        format!("{}+{}", mat(w.a()), mat(w.b()))
    };
    let lin = |v: u32| {
        let x = f64::from(v & 0xff) / 255.0;
        let l = if x < 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) };
        (l * 128.0 + 0.5).floor() as u8
    };
    let cols = w.colors();
    let col = std::array::from_fn(|k| {
        let c = colors.get(cols[k]).copied().unwrap_or(0x00ff_ffff);
        [lin(c), lin(c >> 8), lin(c >> 16), if b[k] { 255 } else { 0 }]
    });
    (key, col)
}

/// [`cell_paint`] for cell (`r`, `c`) of a drawn `along` x `across` grid laid over a stored `qy` x `qx` grid of quad
/// words (`words`, one per stored cell, row-major). The drawn cell takes its stored cell's key (the cell its first
/// corner falls in, as before); each drawn corner's colour is the stored cell's four corners interpolated at its
/// place in that cell, so the alpha ramps exactly as over the stored cell when the two grids match.
/// Corners come back in the strip builders' order: `[(0, 0), (0, 1), (1, 0), (1, 1)]` as (row, column) steps.
/// `None` when the stored grid has no size or too few words.
#[allow(clippy::too_many_arguments)]
pub fn drawn_cell_paint(words: &[u32], qx: usize, qy: usize, along: usize, across: usize, r: usize, c: usize, per_corner: bool, mats: &[String], colors: &[u32]) -> Option<(String, [[u8; 4]; 4])> {
    if qx == 0 || qy == 0 || along == 0 || across == 0 || words.len() < qx * qy {
        return None;
    }
    let (qr, qc) = ((r * qy / along).min(qy - 1), (c * qx / across).min(qx - 1));
    let (key, col) = cell_paint(words[qr * qx + qc], per_corner, mats, colors);
    let out = [(0, 0), (0, 1), (1, 0), (1, 1)].map(|(dr, dc): (usize, usize)| {
        let fv = (((r + dr) * qy) as f64 / along as f64 - qr as f64).clamp(0.0, 1.0);
        let fu = (((c + dc) * qx) as f64 / across as f64 - qc as f64).clamp(0.0, 1.0);
        let at = |vr: usize, vc: usize| col[QuadWord::corner(vr, vc)].map(f64::from);
        let (v0, v1, v2, v3) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
        std::array::from_fn(|k| {
            let near = v0[k] + (v2[k] - v0[k]) * fu;
            let far = v1[k] + (v3[k] - v1[k]) * fu;
            (near + (far - near) * fv).round() as u8
        })
    });
    Some((key, out))
}

/// Terrain item flag bit 18 (wiki "smooth detail vegetation"): the item's quads use per-corner
/// mode ([`QuadWord::takes_b`]). Prefab ground always does. Roads test the same bit on the
/// road item flags [code]; the wiki names that bit "invert railing", so road use is still open.
pub const PER_CORNER_MODE: u32 = 1 << 18;

/// Material keys for every value [`vertex_key`] can give: `mats` once per
/// colour of the grid, each with a `#rrggbb` suffix when the colour is not
/// white. The renderer multiplies the material by that colour. Colours are
/// stored red-low (`0x00bbggrr`): the Barstow verge reads `0x00cacaec` and is
/// pink in the game.
pub fn keyed(mats: &[String], colors: &[u32]) -> Vec<String> {
    if mats.is_empty() {
        return Vec::new();
    }
    let white = [0x00ff_ffff];
    let colors = if colors.is_empty() { &white[..] } else { &colors[..colors.len().min(16)] };
    let mut out = Vec::with_capacity(colors.len() * 16);
    for c in colors {
        let (r, g, b) = (c & 0xff, (c >> 8) & 0xff, (c >> 16) & 0xff);
        for m in 0..16 {
            let name = mats.get(m).unwrap_or(&mats[0]);
            out.push(if (r, g, b) == (255, 255, 255) { name.clone() } else { format!("{name}#{r:02x}{g:02x}{b:02x}") });
        }
    }
    out
}

/// Splits a package material name into its `.mat` path and the terrain
/// colour [`keyed`] appended, as sRGB `[r, g, b]`. Every reader that looks a
/// package material up by path (cook store, archives) must use the path
/// part: the store holds `/a/b.mat`, never `/a/b.mat#rrggbb`. A name whose
/// tail is not `#` plus six hex digits is returned whole.
pub fn split_tint(name: &str) -> (&str, Option<[u8; 3]>) {
    match name.rsplit_once('#') {
        Some((path, hex)) if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
            let c = u32::from_str_radix(hex, 16).unwrap_or(0xff_ffff);
            (path, Some([(c >> 16) as u8, (c >> 8) as u8, c as u8]))
        }
        _ => (name, None),
    }
}

/// The six indices (0..=3 into `quad`) of the two up-facing triangles of one ground cell.
/// `quad` is `[near-left, near-right, far-left, far-right]` as the strip builders lay it.
///
/// A cell whose vertices the author moved can be concave seen from above (a fan pulled to
/// a point): split along the 1-2 diagonal, one triangle then lies outside the cell, so a
/// sliver of the cell stays open and its neighbour is covered twice. Such a cell is split
/// along 0-3 instead. Our own rule; the game's split is not in the public sources.
pub fn quad_indices(quad: [glam::DVec3; 4]) -> [u32; 6] {
    let up = |a: usize, b: usize, c: usize| (quad[b] - quad[a]).cross(quad[c] - quad[a]).y;
    let (a, b) = (up(0, 1, 2), up(2, 1, 3));
    if a * b >= 0.0 {
        if a + b >= 0.0 { [0, 1, 2, 2, 1, 3] } else { [0, 2, 1, 1, 2, 3] }
    } else if up(0, 1, 3) + up(0, 3, 2) >= 0.0 {
        [0, 1, 3, 0, 3, 2]
    } else {
        [0, 3, 1, 0, 2, 3]
    }
}

/// Key ([`vertex_key`]) of each cell of a stored quad grid, row-major, `size_x` cells a row:
/// from one value per vertex ([`cell_materials`]) or one value per cell, whichever the grid
/// holds. Empty when the grid has no size or too few values.
pub fn grid_cells(quads: &QuadInfo) -> Vec<usize> {
    let (qx, qy) = (usize::from(quads.size_x), usize::from(quads.size_y));
    if qx == 0 || qy == 0 {
        Vec::new()
    } else if quads.quads.len() >= (qx + 1) * (qy + 1) {
        cell_materials(&quads.quads, qx, qy)
    } else if quads.quads.len() >= qx * qy {
        quads.quads[..qx * qy].iter().map(|q| vertex_key(*q)).collect()
    } else {
        Vec::new()
    }
}

/// Key ([`vertex_key`]) of each cell of a `cols` x `rows` grid whose vertex
/// grid (`(cols + 1) * (rows + 1)` values, row-major) is painted: the key
/// most of the cell's four corners carry, the
/// first corner on a tie. Matches Roadwright's painted patch, which matched
/// game screenshots. Fewer values than vertices gives material 0 everywhere.
pub fn cell_materials(quads: &[u32], cols: usize, rows: usize) -> Vec<usize> {
    if quads.len() < (cols + 1) * (rows + 1) {
        return vec![0; cols * rows];
    }
    (0..cols * rows)
        .map(|k| {
            let at = k / cols * (cols + 1) + k % cols;
            let corners = [at, at + 1, at + cols + 1, at + cols + 2].map(|i| vertex_key(quads[i]));
            corners.into_iter().rev().max_by_key(|&m| corners.iter().filter(|&&o| o == m).count()).unwrap_or(0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_concave_cell_is_split_along_the_other_diagonal() {
        use glam::DVec3;
        let v = |x: f64, z: f64| DVec3::new(x, 0.0, z);
        // Sum of the two triangles' areas, and whether both face up.
        let cover = |q: [DVec3; 4]| {
            let i = quad_indices(q);
            let tri = |k: usize| (q[i[k + 1] as usize] - q[i[k] as usize]).cross(q[i[k + 2] as usize] - q[i[k] as usize]).y * 0.5;
            (tri(0) + tri(3), tri(0) > 0.0 && tri(3) > 0.0)
        };
        let square = [v(0.0, 0.0), v(0.0, 1.0), v(1.0, 0.0), v(1.0, 1.0)];
        assert_eq!(cover(square), (1.0, true));
        // Corner 3 pulled inside triangle 0-1-2: the usual split would fold over itself.
        let dart = [v(0.0, 0.0), v(0.0, 1.0), v(1.0, 0.0), v(0.25, 0.25)];
        assert_eq!(cover(dart), (0.25, true));
        // The same cell stored the other way round still faces up.
        let flipped = [dart[1], dart[0], dart[3], dart[2]];
        assert_eq!(cover(flipped), (0.25, true));
    }

    #[test]
    fn split_tint_undoes_keyed() {
        let mats = vec!["/umatlib/a.mat".to_string(), "/umatlib/b.mat".to_string()];
        // Colours are stored red-low: 0x00cacaec is r ec, g ca, b ca.
        let keys = keyed(&mats, &[0x00ff_ffff, 0x00ca_caec]);
        assert_eq!(split_tint(&keys[0]), ("/umatlib/a.mat", None));
        assert_eq!(split_tint(&keys[17]), ("/umatlib/b.mat", Some([0xec, 0xca, 0xca])));
        // Not a colour: left whole.
        assert_eq!(split_tint("/m/odd#name.mat"), ("/m/odd#name.mat", None));
        assert_eq!(split_tint("/m/a.mat#12345"), ("/m/a.mat#12345", None));
    }

    #[test]
    fn cell_majority_rule() {
        // 2x1 cells, 3x2 vertices.
        let q = [1, 1, 2, 1, 2, 3u32];
        // cell 0 corners (0,1,3,4) = 1,1,1,2 -> 1; cell 1 corners (1,2,4,5) = 1,2,2,3 -> 2
        assert_eq!(cell_materials(&q, 2, 1), vec![1, 2]);
        // Tie goes to the first corner: cell 0 corners 3,4,5,6.
        assert_eq!(cell_materials(&[3, 4, 9, 5, 6, 9], 2, 1)[0], 3);
        // Only the low four bits count.
        assert_eq!(cell_materials(&[0x10, 0x20, 0x31, 0x41, 0x50, 0x61], 2, 1), vec![0, 0]);
        // Clear majority with high bits set: 0x13,0x23,0x33,0x42 -> 3.
        assert_eq!(cell_materials(&[0x13, 0x23, 0, 0x33, 0x42, 0], 2, 1)[0], 3);
        // Too few values: material 0.
        assert_eq!(cell_materials(&[1, 1], 2, 1), vec![0, 0]);
        // Second material past half weight wins; the colour index sits above the material.
        assert_eq!(vertex_key(0xa21), 2);
        assert_eq!(vertex_key(0x321), 1);
        assert_eq!(vertex_key(0x1111033), 3 | 1 << 4);
        let k = keyed(&["a".to_string(), "b".to_string()], &[0x00ff_ffff, 0x00ca_caec]);
        assert_eq!((k[1].as_str(), k[16 + 1].as_str(), k[16 + 5].as_str()), ("b", "b#eccaca", "a#eccaca"));
    }

    #[test]
    fn quad_word_corners_and_colours() {
        // A = 1, B = 2, flags V0 (bit 9) and V3 (bit 10), colours V0 3, V2 4, V1 5, V3 6, bit 28 set.
        let q = QuadWord(0x1654_3621);
        assert_eq!((q.a(), q.b()), (1, 2));
        assert_eq!(q.takes_b(true), [true, false, false, true]);
        assert_eq!(q.takes_b(false), [true; 4]);
        assert_eq!(QuadWord(0x21).takes_b(false), [false; 4]);
        assert_eq!(q.colors(), [3, 5, 4, 6]);
        // V1 is one row on, V2 one column on.
        assert_eq!([(0, 0), (1, 0), (0, 1), (1, 1)].map(|(r, c)| QuadWord::corner(r, c)), [0, 1, 2, 3]);
        // V1 bit 11 and V2 bit 8.
        assert_eq!(QuadWord(0x900).takes_b(true), [false, true, true, false]);
    }

    #[test]
    fn cell_paint_keys_and_corner_colours() {
        let mats = vec!["/m/a.mat".to_string(), "/m/b.mat".to_string()];
        // Palette: 0 white, 1 the Barstow pink (red-low 0x00cacaec).
        let pal = [0x00ff_ffff, 0x00ca_caec];
        // A = 0, B = 1, V0 and V3 flagged, V1's colour 1.
        let q = 0x0010_0000 | 0x600 | 0x10;
        let (key, col) = cell_paint(q, true, &mats, &pal);
        assert_eq!(key, "/m/a.mat+/m/b.mat");
        assert_eq!(col.map(|c| c[3]), [255, 0, 0, 255]);
        assert_eq!(col[0][..3], [128, 128, 128]);
        assert!(col[1][0] > col[1][1] && col[1][1] == col[1][2], "{:?}", col[1]);
        // Mode off: one flag gives all four corners B, so the cell is plain B.
        let (key, col) = cell_paint(0x210, false, &mats, &pal);
        assert_eq!((key.as_str(), col.map(|c| c[3])), ("/m/b.mat", [255; 4]));
        // No flags, or A = B: plain A.
        assert_eq!(cell_paint(0x10, true, &mats, &pal).0, "/m/a.mat");
        assert_eq!(cell_paint(0xf00, true, &mats, &pal).0, "/m/a.mat");
    }

    #[test]
    fn a_finer_drawn_grid_ramps_the_alpha_across_its_stored_cell() {
        let mats = vec!["/m/a.mat".to_string(), "/m/b.mat".to_string()];
        // One stored cell, A = 0, B = 1, the far row (V1 bit 11, V3 bit 10) takes B.
        let words = [0xc10];
        // Same grid: the corners as stored, in strip order (0,0), (0,1), (1,0), (1,1).
        let (key, col) = drawn_cell_paint(&words, 1, 1, 1, 1, 0, 0, true, &mats, &[]).unwrap();
        assert_eq!((key.as_str(), col.map(|c| c[3])), ("/m/a.mat+/m/b.mat", [0, 0, 255, 255]));
        // Drawn twice as fine along: the second drawn row runs from half to full B.
        let (_, col) = drawn_cell_paint(&words, 1, 1, 2, 1, 1, 0, true, &mats, &[]).unwrap();
        assert_eq!(col.map(|c| c[3]), [128, 128, 255, 255]);
        assert!(drawn_cell_paint(&words, 2, 1, 1, 1, 0, 0, true, &mats, &[]).is_none());
    }

    use wts_formats::sii;

    fn unit(text: &str) -> Unit {
        sii::parse(text, &mut |_| None).remove(0)
    }

    const HILLS: &str = r#"SiiNunit
{
terrain_profile : terrain.profile12
{
	name: "hills2"
	height[]: 0
	step[]: 1
	height[]: -0.2
	step[]: 1
	height[]: 2
	step[]: 2
	height[]: 8
	step[]: 6
	height[]: 20
	step[]: 100
}
}
"#;

    #[test]
    fn parses_pairs() {
        let p = Profile::parse(&unit(HILLS)).unwrap();
        assert_eq!(p.name, "hills2");
        assert_eq!(p.steps, [1.0, 1.0, 2.0, 6.0, 100.0]);
        assert_eq!(p.heights, [0.0, -0.2, 2.0, 8.0, 20.0]);
    }

    #[test]
    fn columns_match_the_stock_counts() {
        let flat = unit("SiiNunit\n{\nterrain_profile : terrain.profile0\n{\n height[]: 0\n step[]: 1\n height[]: 0\n step[]: 1\n height[]: 0\n step[]: 1\n height[]: 0\n step[]: 2\n height[]: 0\n step[]: 6\n height[]: 0\n step[]: 6\n height[]: 0\n step[]: 10\n height[]: 0\n step[]: 10\n height[]: 0\n step[]: 10\n height[]: 0\n step[]: 27\n height[]: 0\n step[]: 40\n}\n}\n");
        let p = Profile::parse(&flat).unwrap();
        assert_eq!(p.columns(6.0), 5);
        assert_eq!(p.columns(10.0), 5);
        assert_eq!(p.columns(20.0), 7);
        assert_eq!(p.columns(25.0), 7);
        assert_eq!(p.columns(50.0), 10);
        assert_eq!(p.columns(0.0), 0);
    }

    #[test]
    fn height_edges_and_scale() {
        let p = Profile::parse(&unit(HILLS)).unwrap();
        assert_eq!(height(None, 1.0, 5.0, 20.0), 0.0);
        assert_eq!(height(Some(&p), 1.0, 0.0, 20.0), 0.0);
        // Inner end of column 1 (1 m out).
        assert!((height(Some(&p), 1.0, 1.0, 20.0) - -0.2).abs() < 1e-6);
        // Halfway through column 1 (1..2 m): -0.2 -> 2.0.
        assert!((height(Some(&p), 1.0, 1.5, 20.0) - 0.9).abs() < 1e-6);
        // Coefficient scales; far past the strip holds the last vertex.
        assert!((height(Some(&p), 0.5, 1.5, 20.0) - 0.45).abs() < 1e-6);
        let end = height(Some(&p), 1.0, 500.0, 20.0);
        assert_eq!(end, 20.0);
        assert_eq!(height(Some(&p), 1.0, 5.0, 0.0), 0.0);
    }

    #[test]
    fn rising_profile_is_monotonic() {
        let text = "SiiNunit\n{\nterrain_profile : terrain.profile63\n{\n height[]: 15\n step[]: 15\n height[]: 30\n step[]: 15\n height[]: 45\n step[]: 20\n height[]: 60\n step[]: 15\n}\n}\n";
        let p = Profile::parse(&unit(text)).unwrap();
        let mut last = -1.0;
        for i in 0..=100 {
            let h = height(Some(&p), 1.0, i as f32 * 0.5, 50.0);
            assert!(h >= last, "{i}: {h} < {last}");
            last = h;
        }
        // The last column is clamped to the size: 50 m holds the height of its outer vertex.
        assert_eq!(height(Some(&p), 1.0, 50.0, 50.0), 60.0);
        // The road-edge vertex carries the first height.
        assert_eq!(height(Some(&p), 1.0, 0.0, 50.0), 15.0);
        assert_eq!(p.columns(50.0), 3);
    }


    #[test]
    fn down_straight_is_straight() {
        // The shape of stock `profile80` ("down straight"), written out here: a steady fall of
        // 0.2 m per metre from 3 m out, which only holds with each height at its column's inner edge.
        let pairs = [(0.0, 1), (0.0, 1), (0.0, 1), (-0.2, 2), (-0.6, 6), (-1.8, 6), (-3.0, 10), (-5.0, 10), (-7.0, 10), (-9.0, 20), (-13.0, 40)];
        let body: String = pairs.iter().map(|(h, s)| format!(" height[]: {h}\n step[]: {s}\n")).collect();
        let p = Profile::parse(&unit(&format!("SiiNunit\n{{\nterrain_profile : terrain.profile80\n{{\n name: \"down straight\"\n{body}}}\n}}\n"))).unwrap();
        for d in [5.0f32, 11.0, 20.0, 37.0, 60.0] {
            let want = -0.2 * (d - 2.0);
            assert!((height(Some(&p), 1.0, d, 100.0) - want).abs() < 1e-4, "{d} m out: {} against {want}", height(Some(&p), 1.0, d, 100.0));
        }
    }
    #[test]
    fn offsets_index_along_then_across() {
        use wts_formats::map::common::{Float3, QuadVector};
        let q = QuadInfo {
            size_x: 6,
            size_y: 1,
            offsets: vec![QuadVector { x: 1, y: 6, value: Float3 { x: 1.0, y: 2.0, z: 3.0 } }],
            ..Default::default()
        };
        assert_eq!(quad_offset(&q, 1, 6), Some([1.0, 2.0, 3.0]));
        assert_eq!(quad_offset(&q, 6, 1), None);
        assert_eq!(quad_offset(&q, 0, 0), None);
    }
}

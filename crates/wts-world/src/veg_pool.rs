//! The two pieces of terrain-vegetation placement that stock draws from fixed data:
//! the Mersenne Twister stream and the 616-point lattice cell.
//!
//! The stock lattice cell is a fixed table of 616 points in the unit square. That table is
//! numeric data from the game executable and is not in this repository. [`point`] is a
//! PLACEHOLDER with the same shape (616 points, one cell, values in [0, 1), spread evenly):
//! a 22 by 28 grid, each point moved by a fixed seeded jitter. It gives stock's plant
//! density and a plausible spread, not stock's plants. Replace the body of [`point`] (one
//! function, one table) when the owner allows the real table.

use std::sync::OnceLock;

/// Points in one lattice cell.
pub const POINTS: usize = 616;

const COLS: usize = 22;
const ROWS: usize = 28;

fn table() -> &'static [(f64, f64); POINTS] {
    static T: OnceLock<[(f64, f64); POINTS]> = OnceLock::new();
    T.get_or_init(|| {
        debug_assert_eq!(COLS * ROWS, POINTS);
        // SplitMix64, fixed seed: the table is the same on every machine.
        let mut s = 0x5EED_0616_u64;
        let mut unit = move || {
            s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = s;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut t = [(0.0, 0.0); POINTS];
        for (j, p) in t.iter_mut().enumerate() {
            let (c, r) = ((j % COLS) as f64, (j / COLS) as f64);
            let x = (c + 0.5 + (unit() - 0.5) * 0.7) / COLS as f64;
            let z = (r + 0.5 + (unit() - 0.5) * 0.7) / ROWS as f64;
            *p = (x.clamp(0.0, 0.999_999), z.clamp(0.0, 0.999_999));
        }
        t
    })
}

/// Point `j` (0..616) of a lattice cell as fractions of the cell side along x and z.
pub fn point(j: usize) -> (f64, f64) {
    table()[j]
}

/// Standard 32-bit Mersenne Twister (MT19937).
pub struct Mt19937 {
    s: [u32; 624],
    i: usize,
}

impl Mt19937 {
    pub fn new(seed: u32) -> Self {
        let mut s = [0u32; 624];
        s[0] = seed;
        for i in 1..624 {
            s[i] = 1_812_433_253u32
                .wrapping_mul(s[i - 1] ^ (s[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        Mt19937 { s, i: 624 }
    }

    pub fn next_u32(&mut self) -> u32 {
        if self.i >= 624 {
            for k in 0..624 {
                let y = (self.s[k] & 0x8000_0000) | (self.s[(k + 1) % 624] & 0x7fff_ffff);
                let mut v = self.s[(k + 397) % 624] ^ (y >> 1);
                if y & 1 != 0 {
                    v ^= 0x9908_b0df;
                }
                self.s[k] = v;
            }
            self.i = 0;
        }
        let mut y = self.s[self.i];
        self.i += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }

    /// The value stock uses everywhere: the top 23 bits of a word, in [0, 1).
    pub fn unit(&mut self) -> f64 {
        f64::from(self.next_u32() >> 9) / f64::from(1u32 << 23)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mt19937_matches_the_reference_stream() {
        // The reference first outputs for seed 5489 (the C++ std::mt19937 default).
        let mut m = Mt19937::new(5489);
        assert_eq!(m.next_u32(), 3_499_211_612);
        assert_eq!(m.next_u32(), 581_869_302);
        assert_eq!(m.next_u32(), 3_890_346_734);
    }

    #[test]
    fn the_placeholder_cell_has_616_points_inside_the_square() {
        for j in 0..POINTS {
            let (x, z) = point(j);
            assert!((0.0..1.0).contains(&x) && (0.0..1.0).contains(&z));
        }
        assert_eq!(point(5), point(5));
    }
}

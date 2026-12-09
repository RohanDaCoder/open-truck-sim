//! The 32-bit Mersenne Twister (MT19937) and the three ways the job-offer spec turns one draw into a
//! number (`job-offers.md` 1.1). The generator itself is the textbook one (Matsumoto and Nishimura,
//! 1998: initialization multiplier 1812433253, standard tempering), so the same seed gives the
//! same sequence as any MT19937.

const N: usize = 624;
const M: usize = 397;

#[derive(Clone)]
pub struct Mt {
    state: [u32; N],
    i: usize,
}

impl Mt {
    pub fn new(seed: u32) -> Mt {
        let mut state = [0u32; N];
        state[0] = seed;
        for k in 1..N {
            let p = state[k - 1];
            state[k] = 1_812_433_253u32
                .wrapping_mul(p ^ (p >> 30))
                .wrapping_add(k as u32);
        }
        Mt { state, i: N }
    }

    fn twist(&mut self) {
        for k in 0..N {
            let y = (self.state[k] & 0x8000_0000) | (self.state[(k + 1) % N] & 0x7FFF_FFFF);
            let mut v = self.state[(k + M) % N] ^ (y >> 1);
            if y & 1 != 0 {
                v ^= 0x9908_B0DF;
            }
            self.state[k] = v;
        }
        self.i = 0;
    }

    /// The next 32-bit output.
    pub fn next(&mut self) -> u32 {
        if self.i >= N {
            self.twist();
        }
        let mut y = self.state[self.i];
        self.i += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9D2C_5680;
        y ^= (y << 15) & 0xEFC6_0000;
        y ^ (y >> 18)
    }

    /// "Pick among n": `floor(r * n / 2^32)`.
    pub fn pick(&mut self, n: u32) -> u32 {
        pick(self.next(), n)
    }

    /// "Uniform 0..1": `(r >> 9) * 2^-23`, a 32-bit float in [0, 1).
    pub fn uniform(&mut self) -> f32 {
        uniform(self.next())
    }

    /// "Minutes between a and b": `a + floor((b - a) * r / 2^32)`.
    pub fn between(&mut self, a: u32, b: u32) -> u32 {
        a + pick(self.next(), b - a)
    }
}

pub fn pick(r: u32, n: u32) -> u32 {
    ((u64::from(r) * u64::from(n)) >> 32) as u32
}

pub fn uniform(r: u32) -> f32 {
    (r >> 9) as f32 * (1.0 / 8_388_608.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textbook_sequence() {
        // The reference outputs of mt19937ar for the default seed 5489: the first draw and the
        // 10000th (the C++ standard's `std::mt19937` check value).
        let mut m = Mt::new(5489);
        assert_eq!(m.next(), 3_499_211_612);
        for _ in 1..9_999 {
            m.next();
        }
        assert_eq!(m.next(), 4_123_659_995);
    }

    #[test]
    fn conversions() {
        assert_eq!(pick(0, 7), 0);
        assert_eq!(pick(u32::MAX, 7), 6);
        assert_eq!(pick(0x8000_0000, 1620), 810);
        assert_eq!(uniform(0), 0.0);
        assert!(uniform(u32::MAX) < 1.0);
        assert_eq!(uniform(0x8000_0000), 0.5);
    }
}

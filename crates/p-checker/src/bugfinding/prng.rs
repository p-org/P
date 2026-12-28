//! Deterministic zero-dependency PRNGs (`SplitMix64` and `Xoshiro256**`) for reproducible
//! single- and multi-core BugFinding schedules.

/// Mixes a 64-bit value using the SplitMix64 avalanche finalizer.
#[inline]
pub fn splitmix64_step(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Derives a deterministic per-schedule seed from `(base_seed, schedule_index)` so schedule `i`
/// executes identically regardless of worker count `-j N`.
#[inline]
pub fn mix64(base_seed: u64, schedule_index: u64) -> u64 {
    let a = splitmix64_step(base_seed ^ 0xA076_1D64_78BD_642F);
    let b = splitmix64_step(schedule_index.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    splitmix64_step(a ^ b.rotate_left(31))
}

/// SplitMix64 generator used to seed `Xoshiro256StarStar`.
#[derive(Clone, Debug)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    #[inline]
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// Fast, high-quality deterministic `xoshiro256**` PRNG.
#[derive(Clone, Debug)]
pub struct Xoshiro256StarStar {
    s: [u64; 4],
}

impl Xoshiro256StarStar {
    /// Seeds the generator using `SplitMix64` (guarantees non-zero initial state).
    pub fn from_seed(seed: u64) -> Self {
        let mut sm = SplitMix64::new(seed);
        let mut s = [sm.next_u64(), sm.next_u64(), sm.next_u64(), sm.next_u64()];
        if s == [0, 0, 0, 0] {
            s[0] = 0x9E37_79B9_7F4A_7C15;
        }
        Self { s }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let result = (self.s[1].wrapping_mul(5)).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;

        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];

        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);

        result
    }

    /// Returns a uniformly distributed integer in `0..upper` (returns `0` if `upper <= 1`).
    #[inline]
    pub fn gen_range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        let bound = upper as u64;
        // Lemire's nearly-divisionless unbiased range reduction.
        let threshold = bound.wrapping_neg() % bound;
        loop {
            let r = self.next_u64();
            if r >= threshold {
                return (r % bound) as usize;
            }
        }
    }

    /// Returns a uniform floating-point number in `[0.0, 1.0)`.
    #[inline]
    pub fn next_f64(&mut self) -> f64 {
        // Use top 53 bits for exact IEEE-754 f64 mantissa precision.
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prng_is_deterministic_and_in_bounds() {
        let mut a = Xoshiro256StarStar::from_seed(mix64(42, 7));
        let mut b = Xoshiro256StarStar::from_seed(mix64(42, 7));
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
            let r = a.gen_range(13);
            assert_eq!(r, b.gen_range(13));
            assert!(r < 13);
            let f = a.next_f64();
            assert_eq!(f.to_bits(), b.next_f64().to_bits());
            assert!((0.0..1.0).contains(&f));
        }
    }

    #[test]
    fn mix64_distinguishes_schedule_indices() {
        let s0 = mix64(0, 0);
        let s1 = mix64(0, 1);
        let s2 = mix64(1, 0);
        assert_ne!(s0, s1);
        assert_ne!(s0, s2);
        assert_ne!(s1, s2);
    }
}

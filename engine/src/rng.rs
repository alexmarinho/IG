//! The pseudo-random generator, and the seed each method of the race gets.
//!
//! One generator for everything: SplitMix64. It is integer arithmetic only,
//! so a seed gives the same stream on every machine and in every browser,
//! which is what makes a run replayable from its seed.

use crate::race::Method;

/// The SplitMix64 increment.
const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// SplitMix64.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_add(GAMMA))
    }

    #[inline(always)]
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(GAMMA);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A draw in `0..n`, by remainder. The bias towards small values is at
    /// most `n / 2^64`, far below anything a search could notice.
    #[inline(always)]
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    /// Fisher-Yates shuffle.
    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

/// The seed of method `m` in a race: a hash of the method's name in the high
/// half, the race seed in the low half.
///
/// The hash is of the name, not of the method's position in the enum, so
/// adding or reordering methods leaves every existing stream, and with it
/// every published race, unchanged.
///
/// All six streams are the same SplitMix64 sequence entered at different
/// points, so two of them would repeat each other if one ran long enough to
/// reach the other's entry point. The distance between two entry points
/// depends only on the two names, and the test below computes it: the closest
/// pair is more than 2^54 draws apart, for every race seed.
pub fn method_seed(race_seed: u32, m: Method) -> u64 {
    ((fnv1a32(m.id()) as u64) << 32) | race_seed as u64
}

/// FNV-1a, 32 bits.
#[inline]
pub fn fnv1a32(s: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for &b in s.as_bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race::METHODS;

    /// The generator is the reference SplitMix64: started from state zero it
    /// gives the published first outputs. `Rng::new` adds the increment once
    /// before the first draw, so seed 1 is pinned separately; a change there
    /// changes every published number.
    #[test]
    fn the_stream_is_the_reference_splitmix64() {
        let mut from_zero = Rng::new(0u64.wrapping_sub(GAMMA));
        assert_eq!(from_zero.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(from_zero.next_u64(), 0x6E78_9E6A_A1B9_65F4);

        let mut seed_one = Rng::new(1);
        assert_eq!(seed_one.next_u64(), 13_757_245_211_066_428_519);
        assert_eq!(seed_one.next_u64(), 17_911_839_290_282_890_590);
    }

    /// The hash of each method name. A change here changes what every race
    /// seed means.
    #[test]
    fn the_method_name_hashes_are_pinned() {
        assert_eq!(fnv1a32("greedy"), 2201204921);
        assert_eq!(fnv1a32("descent"), 1339691317);
        assert_eq!(fnv1a32("tabu"), 102613947);
        assert_eq!(fnv1a32("tabudiv"), 803104750);
        assert_eq!(fnv1a32("ama"), 740798902);
        assert_eq!(fnv1a32("ig"), 976777113);
    }

    #[test]
    fn method_seeds_are_distinct_and_carry_the_race_seed() {
        for (i, &a) in METHODS.iter().enumerate() {
            assert_eq!(method_seed(7, a) & 0xFFFF_FFFF, 7);
            for &b in &METHODS[i + 1..] {
                assert_ne!(method_seed(7, a), method_seed(7, b));
            }
        }
    }

    /// How many draws apart two methods' streams start. The generator's state
    /// after `k` draws is `seed + (k + 1) * GAMMA`, so stream `b` is stream
    /// `a` shifted by `(seed_b - seed_a) / GAMMA` draws, modulo 2^64. The race
    /// seed cancels in the difference.
    #[test]
    fn the_method_streams_start_more_than_2_pow_54_draws_apart() {
        // GAMMA is odd, so it has an inverse modulo 2^64 (Newton's iteration).
        let mut inverse: u64 = 1;
        for _ in 0..6 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(GAMMA.wrapping_mul(inverse)));
        }
        assert_eq!(GAMMA.wrapping_mul(inverse), 1);

        let mut closest = u64::MAX;
        for (i, &a) in METHODS.iter().enumerate() {
            for &b in &METHODS[i + 1..] {
                let shift = method_seed(0, b).wrapping_sub(method_seed(0, a)).wrapping_mul(inverse);
                closest = closest.min(shift.min(shift.wrapping_neg()));
            }
        }
        assert_eq!(closest, 18_487_076_840_275_968, "tabu and ig");
        assert!(closest > 1 << 54);
    }
}

//! A seeded SplitMix64 generator for replayable tests (Steele, Lea and Flood, *Fast Splittable Pseudorandom Number Generators*, OOPSLA 2014).

#[cfg(all(
    target_arch = "aarch64",
    target_endian = "little",
    not(miri),
    any(test, feature = "measure")
))]
mod lanes;

/// The increment of the state for each output.
const INCREMENT: u64 = 0x9E37_79B9_7F4A_7C15;

/// The multipliers of an output's two mixing rounds, in order.
const MULTIPLIERS: [u64; 2] = [0xBF58_476D_1CE4_E5B9, 0x94D0_49BB_1331_11EB];

/// SplitMix64: every seed yields one fixed sequence, so a failing run replays from its seed.
#[derive(Debug, Clone)]
pub(crate) struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub(crate) fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(INCREMENT);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(MULTIPLIERS[0]);
        z = (z ^ (z >> 27)).wrapping_mul(MULTIPLIERS[1]);
        z ^ (z >> 31)
    }

    /// Zero where each word of `words`, read with its least significant byte first, holds the output that stands for it, and another value where one does not: the first word stands for the next output and each later word for the output after. The generator ends `words.len()` outputs on, whatever the words hold.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn differing(&mut self, words: &[[u8; 8]]) -> u64 {
        #[cfg(all(target_arch = "aarch64", target_endian = "little", not(miri)))]
        let (mut different, words) = lanes::compared(&mut self.state, words);
        #[cfg(not(all(target_arch = "aarch64", target_endian = "little", not(miri))))]
        let mut different = 0;
        for word in words {
            different |= u64::from_le_bytes(*word) ^ self.next_u64();
        }
        different
    }

    /// A value in `0..bound`. The modulo bias is irrelevant at test bounds.
    ///
    /// # Panics
    ///
    /// If `bound` is zero.
    pub(crate) fn below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }
}

#[cfg(test)]
mod tests {
    use super::SplitMix64;

    /// The generator's first outputs for seed 0, computed from the reference `splitmix64.c` constants.
    #[test]
    fn seed_zero_produces_the_reference_sequence() {
        let mut rng = SplitMix64::new(0);
        assert_eq!(rng.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(rng.next_u64(), 0x6E78_9E6A_A1B9_65F4);
        assert_eq!(rng.next_u64(), 0x06C4_5D18_8009_454F);
    }
}

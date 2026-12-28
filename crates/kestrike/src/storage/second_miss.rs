//! A second-miss admission filter, an outside seat's prototype that no fill calls: it is compiled for tests
//! alone.
//!
//! A miss that asks the filter is admitted only where an earlier miss of the same key is still remembered, so
//! an object is written at its second miss and a key that is requested once is never written. This is the
//! cache-on-second-hit rule of a content delivery network's disk caches, which keeps the objects that are
//! requested once off the disk (Maggs and Sitaraman, *Algorithmic Nuggets in Content Delivery*, ACM SIGCOMM
//! Computer Communication Review 45(3), 2015).
//!
//! The filter is two generations of one Bloom filter over the index's 64-bit fingerprint of a key. A first
//! miss sets its key's two bits in the newer generation. Once the newer generation holds `turn` keys the
//! older one is cleared and becomes the newer. A key is remembered while either generation holds both of its
//! bits, so a first miss is remembered through the next `turn - 1` first misses at least and through fewer
//! than `2 * turn` of them.
//!
//! A generation holds 16 bits a key of its turn, rounded up to a power of two, which is 4 bytes a key over
//! both generations. With `turn` keys in a generation of `16 * turn` bits, a key that was never noted reads as
//! remembered there with a probability of about `(1 - e^(-2/16))^2`, which is 0.0138, and in either generation
//! with at most twice that. Such a key is admitted at its first miss, so a wrong answer writes an object one
//! miss early and refuses none.

/// Bits a generation holds for each key of its turn.
const BITS_PER_KEY: usize = 16;

#[derive(Debug)]
pub(crate) struct SecondMiss {
    /// Generation `g` holds the words `g * len..(g + 1) * len`.
    words: Vec<u64>,
    /// Words of one generation, a power of two.
    len: usize,
    /// The newer generation, 0 or 1.
    newer: usize,
    /// Keys noted in the newer generation.
    noted: usize,
    /// Keys a generation takes before the generations turn.
    turn: usize,
}

impl SecondMiss {
    /// A filter that remembers a first miss through `turn - 1` later first misses at least.
    ///
    /// # Panics
    ///
    /// If `turn` is zero.
    pub(crate) fn new(turn: usize) -> Self {
        assert!(turn > 0, "a generation takes one key or more");
        let len = (turn * BITS_PER_KEY).div_ceil(64).next_power_of_two();
        Self {
            words: vec![0; 2 * len],
            len,
            newer: 0,
            noted: 0,
            turn,
        }
    }

    /// The word and the mask of each of `fingerprint`'s two bits in a generation. The two bit numbers are the
    /// halves of one SplitMix64 finalizer pass over the fingerprint, each cut to the generation's bits.
    fn bits(&self, fingerprint: u64) -> [(usize, u64); 2] {
        let mut mixed = fingerprint;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^= mixed >> 31;
        let bits = self.len as u64 * 64;
        [mixed >> 32, mixed & 0xFFFF_FFFF].map(|half| {
            let bit = half & (bits - 1);
            ((bit / 64) as usize, 1 << (bit % 64))
        })
    }

    fn holds(&self, generation: usize, bits: [(usize, u64); 2]) -> bool {
        bits.iter()
            .all(|&(word, mask)| self.words[generation * self.len + word] & mask != 0)
    }

    /// Whether a miss of `fingerprint`'s key is remembered.
    pub(crate) fn remembers(&self, fingerprint: u64) -> bool {
        let bits = self.bits(fingerprint);
        self.holds(0, bits) || self.holds(1, bits)
    }

    /// Answers a miss of `fingerprint`'s key: `true` where an earlier miss of it is remembered, and otherwise
    /// `false` with this miss noted.
    pub(crate) fn admit(&mut self, fingerprint: u64) -> bool {
        if self.remembers(fingerprint) {
            return true;
        }
        for (word, mask) in self.bits(fingerprint) {
            self.words[self.newer * self.len + word] |= mask;
        }
        self.noted += 1;
        if self.noted == self.turn {
            self.newer = 1 - self.newer;
            self.words[self.newer * self.len..(self.newer + 1) * self.len].fill(0);
            self.noted = 0;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::super::seeded::SplitMix64;
    use super::SecondMiss;

    const TURN: usize = 4096;

    /// Notes `count` keys of `keys` that the filter does not remember, and returns them.
    fn note(filter: &mut SecondMiss, keys: &mut SplitMix64, count: usize) -> Vec<u64> {
        let mut noted = Vec::with_capacity(count);
        while noted.len() < count {
            let key = keys.next_u64();
            if !filter.admit(key) {
                noted.push(key);
            }
        }
        noted
    }

    #[test]
    fn a_key_is_refused_at_its_first_miss_and_admitted_at_its_second() {
        let mut filter = SecondMiss::new(TURN);
        let mut keys = SplitMix64::new(1);
        for _ in 0..TURN / 2 {
            let key = keys.next_u64();
            if !filter.admit(key) {
                assert!(filter.admit(key), "the second miss of {key:#x}");
            }
        }
    }

    /// The keys of one whole generation are all remembered while `TURN - 1` further keys are noted, since the
    /// generation is then the older one. The note behind those clears it. With the other generation holding
    /// `TURN` keys in `16 * TURN` bits, a cleared key still reads as remembered with a probability of about
    /// `(1 - e^(-1/8))^2`, 0.0138, so fewer than 3 in 100 do.
    #[test]
    fn a_generation_is_remembered_through_the_next_turn_less_one_and_cleared_by_the_note_behind_it()
    {
        let mut filter = SecondMiss::new(TURN);
        let mut keys = SplitMix64::new(2);
        let first = note(&mut filter, &mut keys, TURN);
        note(&mut filter, &mut keys, TURN - 1);
        assert!(
            first.iter().all(|&key| filter.remembers(key)),
            "every key of the older generation is remembered"
        );
        note(&mut filter, &mut keys, 1);
        let kept = first.iter().filter(|&&key| filter.remembers(key)).count();
        assert!(
            kept * 100 < 3 * TURN,
            "{kept} of {TURN} cleared keys read as remembered"
        );
    }

    /// Behind `TURN` notes one generation holds `TURN` keys and the other none, so a key that was never noted
    /// reads as remembered with a probability of about 0.0138: between 5 and 30 in 1,000 of 20,000 such keys.
    #[test]
    fn a_key_never_noted_reads_as_remembered_at_the_rate_of_two_bits_in_sixteen_a_key() {
        let mut filter = SecondMiss::new(TURN);
        note(&mut filter, &mut SplitMix64::new(3), TURN);
        let mut others = SplitMix64::new(4);
        let wrong = (0..20_000)
            .filter(|_| filter.remembers(others.next_u64()))
            .count();
        assert!((100..600).contains(&wrong), "{wrong} of 20,000");
    }
}

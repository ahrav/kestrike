//! The admission doorkeeper: a bounded record of the fingerprints whose first offer was held out of
//! resident storage, so a caller admits a candidate only when its key is offered a second time.
//!
//! The rule is cache-on-second-request (Maggs and Sitaraman, *Algorithmic Nuggets in Content
//! Delivery*, SIGCOMM CCR 45(3), 2015, section 3): a disk cache that stores an object at its first
//! request pays a write and an eviction for every object requested once, and a filter of the keys
//! seen once, rotated on a period, keeps those objects off the disk. The filter is two generations
//! of a one-word blocked Bloom filter (Putze, Sanders and Singler, *Cache-, Hash- and
//! Space-Efficient Bloom Filters*, WEA 2007): a fingerprint selects one word of a generation and two
//! of the word's 62 filter bits. The word's two high bits hold a stamp, the count modulo four of the
//! times its generation was retired, and a word whose stamp differs from its generation's is
//! empty: a rotation advances one stamp and clears nothing.
//!
//! Invariants owned by this module:
//!
//! - Bounded: both generations are allocated once, at construction, and never grow; every offer,
//!   the one that rotates included, allocates nothing, reads one word of each generation and writes
//!   at most one.
//! - Window: a fingerprint recorded by an offer is a [`Offer::Repeat`] at its next offer while at
//!   most `period` other fingerprints were recorded behind it, and is forgotten once `2 * period`
//!   were, unless fingerprints recorded since then cover its two bits or its word comes back to
//!   life: a word no record wrote through three periods of its generation as the current one holds
//!   its old stamp again at the fourth rotation, and its old bits stand as records.
//! - One-sided error: a [`Offer::First`] is exact, so a fingerprint offered inside its window is
//!   never held out twice; a `Repeat` may be a fingerprint never offered, whose bits other
//!   fingerprints or a word come back to life hold, and admitting it is what a storage with no
//!   doorkeeper does for every candidate.
//! - A doorkeeper decides nothing about eligibility, capacity or freshness: its caller still takes
//!   the storage's admission decision and the reservation's refusals.

/// What a doorkeeper knew of a fingerprint when it was offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// No record of the fingerprint stood in the window; the offer recorded it.
    First,
    /// A record of the fingerprint, or of fingerprints that cover its bits, stood in the window.
    Repeat,
}

/// Why a doorkeeper's shape was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorkeeperError {
    /// The word count of a generation is zero or no power of two.
    Words(usize),
    /// The period is zero.
    Period,
}

/// Two generations of fingerprint bits and the count of records in the current one.
#[derive(Debug)]
pub struct Doorkeeper {
    generations: [Box<[u64]>; 2],
    /// The stamp a live word of each generation holds in its two high bits.
    stamps: [u64; 2],
    /// The generation offers record into; the other is the previous one.
    current: usize,
    /// Records the current generation holds, at most `period`.
    recorded: u32,
    period: u32,
}

/// Filter bits of a word; the two bits above them hold the word's stamp.
const FILTER_BITS: u32 = 62;
const FILTER_MASK: u64 = (1 << FILTER_BITS) - 1;

/// The filter bits of `word` when it holds `stamp`, and none when it holds another.
#[inline(always)]
const fn live(word: u64, stamp: u64) -> u64 {
    if word >> FILTER_BITS == stamp {
        word & FILTER_MASK
    } else {
        0
    }
}

/// One of the 62 filter bits for a six-bit selector, by multiply-shift range reduction.
#[inline(always)]
const fn filter_bit(selector: u64) -> u64 {
    1 << (((selector & 63) * FILTER_BITS as u64) >> 6)
}

impl Doorkeeper {
    /// A doorkeeper of two generations of `words` 64-bit words each that rotates after every
    /// `period` records. `words` is a power of two.
    ///
    /// # Errors
    ///
    /// [`DoorkeeperError::Words`] for a word count that is zero or no power of two, and
    /// [`DoorkeeperError::Period`] for a period of zero.
    pub fn new(words: usize, period: u32) -> Result<Self, DoorkeeperError> {
        if !words.is_power_of_two() {
            return Err(DoorkeeperError::Words(words));
        }
        if period == 0 {
            return Err(DoorkeeperError::Period);
        }
        let generation = || vec![0u64; words].into_boxed_slice();
        Ok(Self {
            generations: [generation(), generation()],
            stamps: [0, 0],
            current: 0,
            recorded: 0,
            period,
        })
    }

    /// Whether `fingerprint` stands in the window, recording it in the current generation when it
    /// does not. The record that would be the current generation's `period + 1`th rotates first:
    /// the current generation becomes the previous one, and the other generation's stamp advances
    /// before it takes the record, which empties each word it wrote under its last three stamps.
    pub fn offer(&mut self, fingerprint: u64) -> Offer {
        // The index takes a fingerprint's low bits for its bucket and the sixteen above them for
        // its tag; the word comes from the high half, so keys of one bucket spread over words.
        let word = (fingerprint >> 32) as usize & (self.generations[0].len() - 1);
        let bits = filter_bit(fingerprint) | filter_bit(fingerprint >> 6);
        let covered = |generation: usize| {
            live(self.generations[generation][word], self.stamps[generation]) & bits == bits
        };
        if covered(0) || covered(1) {
            return Offer::Repeat;
        }
        if self.recorded == self.period {
            self.current ^= 1;
            self.stamps[self.current] = (self.stamps[self.current] + 1) & 3;
            self.recorded = 0;
        }
        let stamp = self.stamps[self.current];
        let slot = &mut self.generations[self.current][word];
        *slot = stamp << FILTER_BITS | live(*slot, stamp) | bits;
        self.recorded += 1;
        Offer::First
    }
}

#[cfg(test)]
mod tests {
    use super::{Doorkeeper, DoorkeeperError, Offer};
    use crate::storage::seeded::SplitMix64;

    /// A fingerprint that selects `word` and whose two six-bit selectors are `low` and `high`:
    /// selector `s` names filter bit `s * 62 / 64`, so selectors two or more apart name two bits.
    fn fingerprint(word: u32, low: u64, high: u64) -> u64 {
        u64::from(word) << 32 | high << 6 | low
    }

    #[test]
    fn a_fingerprint_is_first_once_and_a_repeat_at_its_next_offer() {
        let mut doorkeeper = Doorkeeper::new(8, 4).unwrap();
        let (a, b) = (fingerprint(3, 1, 2), fingerprint(3, 5, 9));
        assert_eq!(doorkeeper.offer(a), Offer::First);
        assert_eq!(
            doorkeeper.offer(b),
            Offer::First,
            "another fingerprint of the same word"
        );
        assert_eq!(doorkeeper.offer(a), Offer::Repeat);
        assert_eq!(doorkeeper.offer(b), Offer::Repeat);
        assert_eq!(
            doorkeeper.offer(a),
            Offer::Repeat,
            "a repeat stays a repeat"
        );
    }

    /// With a period of 4, the fingerprint recorded first in a generation is found behind 4 further
    /// records, which fill its generation and one record of the next, through 7, the last record
    /// ahead of the second rotation, and is forgotten at 8, behind the rotation that empties its
    /// generation. Every other fingerprint selects a word of its own, so no bits cover it.
    #[test]
    fn a_record_stands_for_one_period_of_further_records_and_is_forgotten_behind_two() {
        for (others, expected) in [
            (0, Offer::Repeat),
            (3, Offer::Repeat),
            (4, Offer::Repeat),
            (7, Offer::Repeat),
            (8, Offer::First),
            (11, Offer::First),
        ] {
            let mut doorkeeper = Doorkeeper::new(64, 4).unwrap();
            let first = fingerprint(0, 7, 8);
            assert_eq!(doorkeeper.offer(first), Offer::First);
            for other in 1..=others {
                assert_eq!(doorkeeper.offer(fingerprint(other, 7, 8)), Offer::First);
            }
            assert_eq!(
                doorkeeper.offer(first),
                expected,
                "behind {others} further records"
            );
        }
    }

    /// A repeat records nothing: 3 repeats between the records of a period of 2 leave the first
    /// record's generation current, so the record still stands behind one further record and is
    /// found behind three, the last ahead of the rotation that empties its generation.
    #[test]
    fn a_repeat_takes_no_place_in_a_generation() {
        let mut doorkeeper = Doorkeeper::new(64, 2).unwrap();
        let first = fingerprint(0, 1, 2);
        assert_eq!(doorkeeper.offer(first), Offer::First);
        for _ in 0..3 {
            assert_eq!(doorkeeper.offer(first), Offer::Repeat);
        }
        for other in 1..=3 {
            assert_eq!(doorkeeper.offer(fingerprint(other, 1, 2)), Offer::First);
        }
        assert_eq!(doorkeeper.offer(first), Offer::Repeat);
        assert_eq!(doorkeeper.offer(fingerprint(4, 1, 2)), Offer::First);
        assert_eq!(doorkeeper.offer(first), Offer::First);
    }

    /// A record into a word of a retired generation drops the word's old bits. With a period of 4,
    /// 8 records behind the first rotate twice, so the first record's generation is current again
    /// and its word 0 is empty. A record of selectors 5 and 9 into that word leaves bits 4 and 8
    /// alone: selectors 1 and 9 name bits 0 and 8, and a word that kept the first record's bits 0
    /// and 1 would cover them.
    #[test]
    fn a_record_into_a_retired_word_keeps_none_of_its_old_bits() {
        let mut doorkeeper = Doorkeeper::new(64, 4).unwrap();
        assert_eq!(doorkeeper.offer(fingerprint(0, 1, 2)), Offer::First);
        for other in 1..=8 {
            assert_eq!(doorkeeper.offer(fingerprint(other, 1, 2)), Offer::First);
        }
        assert_eq!(doorkeeper.offer(fingerprint(0, 5, 9)), Offer::First);
        assert_eq!(doorkeeper.offer(fingerprint(0, 1, 9)), Offer::First);
        assert_eq!(doorkeeper.offer(fingerprint(0, 5, 9)), Offer::Repeat);
    }

    /// Two fingerprints of one word whose bits cover a third make it a repeat that was never
    /// offered, and a fingerprint with one bit outside them is first.
    #[test]
    fn bits_of_other_fingerprints_make_a_repeat_and_one_bit_outside_them_does_not() {
        let mut doorkeeper = Doorkeeper::new(8, 16).unwrap();
        assert_eq!(doorkeeper.offer(fingerprint(5, 10, 20)), Offer::First);
        assert_eq!(doorkeeper.offer(fingerprint(5, 30, 40)), Offer::First);
        assert_eq!(doorkeeper.offer(fingerprint(5, 10, 40)), Offer::Repeat);
        assert_eq!(doorkeeper.offer(fingerprint(5, 10, 41)), Offer::First);
        assert_eq!(
            doorkeeper.offer(fingerprint(6, 10, 40)),
            Offer::First,
            "another word"
        );
    }

    /// At 16 bits a record of a period a word holds four records of a full generation on average.
    /// A word of `n` records covers a fresh fingerprint's two of its 62 filter bits with
    /// probability near `(1 - (61/62)^(2n))^2`: 0.015 at four records and 0.018 averaged over a
    /// Poisson count of mean four, so under 0.036 with both generations full. The bound of 0.06
    /// leaves room for the sample's noise and rejects a filter that sets one bit a record, which
    /// covers a fresh fingerprint in 0.06 of offers for one full generation and more for two.
    #[test]
    fn fresh_fingerprints_are_seldom_a_repeat_at_sixteen_bits_a_record() {
        const PERIOD: u32 = 4096;
        let mut doorkeeper = Doorkeeper::new(PERIOD as usize * 16 / 64, PERIOD).unwrap();
        let mut rng = SplitMix64::new(0x00D0_0A5E);
        // Two full generations stand before the count starts.
        let mut offers = 0u32;
        let mut repeats = 0u32;
        for n in 0..4 * PERIOD {
            let offer = doorkeeper.offer(rng.next_u64());
            if n >= 2 * PERIOD {
                offers += 1;
                repeats += u32::from(offer == Offer::Repeat);
            }
        }
        let rate = f64::from(repeats) / f64::from(offers);
        assert!(
            rate < 0.06,
            "{repeats} of {offers} fresh fingerprints were repeats"
        );
        assert!(
            rate > 0.001,
            "{repeats} of {offers}: the generations hold no bits"
        );
    }

    #[test]
    fn a_shape_with_no_power_of_two_of_words_or_no_period_is_refused() {
        assert_eq!(
            Doorkeeper::new(0, 1).unwrap_err(),
            DoorkeeperError::Words(0)
        );
        assert_eq!(
            Doorkeeper::new(12, 1).unwrap_err(),
            DoorkeeperError::Words(12)
        );
        assert_eq!(Doorkeeper::new(8, 0).unwrap_err(), DoorkeeperError::Period);
        assert!(Doorkeeper::new(1, 1).is_ok());
    }
}

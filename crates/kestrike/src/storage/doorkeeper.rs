//! The admission doorkeeper: two generations of a blocked Bloom filter over key fingerprints, which tell a key's
//! first sighting inside a window from a repeat. A caller that fills only on a repeat keeps a key requested once
//! out of resident storage: the key's write, and the eviction its publication would force, never happen.
//!
//! The rule is the cache-on-second-hit rule of content delivery (Maggs and Sitaraman, *Algorithmic Nuggets in
//! Content Delivery*, SIGCOMM CCR 45(3), 2015, section 4), held in the doorkeeper form with its aging by reset
//! (Einziger, Friedman and Manes, *TinyLFU: A Highly Efficient Cache Admission Policy*, ACM ToS 13(4), 2017,
//! section 3.4) over blocks of one word (Putze, Sanders and Singler, *Cache-, Hash- and Space-Efficient Bloom
//! Filters*, WEA 2007).
//!
//! Invariants owned by this module:
//!
//! - No repeat is missed inside one window: a fingerprint answered [`Sighting::First`] is answered
//!   [`Sighting::Repeat`] by every later sighting that fewer than `window` further `First` answers separate
//!   from it. It is forgotten when its generation is zeroed, which the `First` answer behind at least `window`
//!   and at most `2 * window - 1` further ones does.
//! - A `Repeat` for a fingerprint the window never held is a false positive of the filter and admits what the
//!   admit-all control admits. With `window` four times `blocks`, 16 bits a recorded fingerprint, one full
//!   generation gives it to about 0.005 of absent fingerprints.
//! - Fixed memory: `2 * blocks` words, allocated once by [`Doorkeeper::new`].
//! - Bounded work: a sighting derives its block and bits from the fingerprint with no hash pass, loads at most
//!   two words and stores at most one. The sighting that starts a generation also zeroes `blocks` words, once
//!   in `window` `First` answers.
//! - The doorkeeper holds no key and no object state: it grants no reservation, no publication authority and
//!   no freshness, and a storage's admission decision stands beside it unchanged.

use crate::index::reduce;

/// Bits a recorded fingerprint sets in its block.
const PROBES: u32 = 4;

/// What the window holds of a fingerprint at one sighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sighting {
    /// Neither generation held the fingerprint; the current one now records it.
    First,
    /// A generation holds the fingerprint's bits.
    Repeat,
}

/// Why [`Doorkeeper::new`] refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorkeeperError {
    /// A window of no first sighting records nothing.
    ZeroWindow,
    /// A generation of no block holds no bit.
    ZeroBlocks,
    /// Two generations of `blocks` words overflow the address space.
    Overflow,
}

/// Two generations of `blocks` one-word Bloom blocks, the current one holding at most `window` first sightings.
#[derive(Debug)]
pub struct Doorkeeper {
    /// Generation zero's blocks, then generation one's.
    words: Box<[u64]>,
    blocks: usize,
    /// The generation that records: zero or one.
    current: usize,
    /// First sightings the current generation recorded, at most `window`.
    recorded: usize,
    window: usize,
}

impl Doorkeeper {
    /// A doorkeeper that holds a first sighting across at least `window` later first sightings, in two generations of
    /// `blocks` words.
    ///
    /// # Errors
    ///
    /// A zero `window`, a zero `blocks`, or a word count past `usize`.
    pub fn new(window: usize, blocks: usize) -> Result<Self, DoorkeeperError> {
        if window == 0 {
            return Err(DoorkeeperError::ZeroWindow);
        }
        if blocks == 0 {
            return Err(DoorkeeperError::ZeroBlocks);
        }
        let words = blocks.checked_mul(2).ok_or(DoorkeeperError::Overflow)?;
        Ok(Self {
            words: vec![0; words].into_boxed_slice(),
            blocks,
            current: 0,
            recorded: 0,
            window,
        })
    }

    /// Answers whether the window holds `fingerprint`, and records it in the current generation when it does
    /// not. A generation that already recorded `window` first sightings becomes the previous one first, and the
    /// generation it replaces is zeroed and records from then on.
    pub fn sight(&mut self, fingerprint: u64) -> Sighting {
        let (block, bits) = place(fingerprint, self.blocks);
        let current = self.current * self.blocks + block;
        let previous = (self.current ^ 1) * self.blocks + block;
        if self.words[current] & bits == bits || self.words[previous] & bits == bits {
            return Sighting::Repeat;
        }
        if self.recorded == self.window {
            self.current ^= 1;
            self.recorded = 0;
            let start = self.current * self.blocks;
            self.words[start..start + self.blocks].fill(0);
            // The zeroed generation held the word this sighting read as `previous`.
            self.words[previous] |= bits;
        } else {
            self.words[current] |= bits;
        }
        self.recorded += 1;
        Sighting::First
    }
}

/// The block and the bits of `fingerprint` among `blocks` blocks. The block is [`reduce`]'s, which reads the
/// fingerprint's bits from 56 down; the bits are [`PROBES`] six-bit selectors from its low 24 bits.
#[inline(always)]
fn place(fingerprint: u64, blocks: usize) -> (usize, u64) {
    let mut bits = 0;
    for probe in 0..PROBES {
        bits |= 1 << ((fingerprint >> (6 * probe)) & 0b11_1111);
    }
    (reduce(fingerprint, blocks), bits)
}

#[cfg(test)]
mod tests {
    use super::super::seeded::SplitMix64;
    use super::*;

    /// A fingerprint is `First` once, a `Repeat` while one rotation stands between it and the sighting, and
    /// `First` again behind the second rotation. A doorkeeper that zeroes both generations at a rotation
    /// answers `First` after the first one, and one that never rotates answers `Repeat` after the second.
    #[test]
    fn a_fingerprint_is_a_repeat_across_one_rotation_and_first_again_behind_the_second() {
        const WINDOW: usize = 8;
        let mut doorkeeper = Doorkeeper::new(WINDOW, 1 << 12).unwrap();
        // Fingerprints of blocks 1, 2, 3 and on: each number stands in the twelve bits `reduce` reads first,
        // and `kept` holds 0x55E there.
        let other = |n: u64| (n + 1) << 45;
        let kept = 0x00AB_CDEF_0012_3456;
        assert_eq!(doorkeeper.sight(kept), Sighting::First);
        assert_eq!(doorkeeper.sight(kept), Sighting::Repeat);
        // The generation holds `kept` and takes seven more; the eighth other starts the next generation.
        for n in 0..WINDOW as u64 {
            assert_eq!(doorkeeper.sight(other(n)), Sighting::First, "{n}");
        }
        assert_eq!(doorkeeper.sight(kept), Sighting::Repeat);
        // The next generation holds one and takes seven more; the eighth starts the generation that
        // replaces the one `kept` stands in.
        for n in WINDOW as u64..2 * WINDOW as u64 - 1 {
            assert_eq!(doorkeeper.sight(other(n)), Sighting::First, "{n}");
            assert_eq!(doorkeeper.sight(kept), Sighting::Repeat, "{n}");
        }
        assert_eq!(
            doorkeeper.sight(other(2 * WINDOW as u64 - 1)),
            Sighting::First
        );
        assert_eq!(doorkeeper.sight(kept), Sighting::First);
        assert_eq!(doorkeeper.sight(kept), Sighting::Repeat);
    }

    /// Over a seeded stream that repeats fingerprints of a small universe, every sighting that fewer than
    /// `window` `First` answers separate from the fingerprint's own `First` is a `Repeat`. A doorkeeper that
    /// zeroes the generation it leaves, or records a rotating sighting in the zeroed words' place, misses one.
    #[test]
    fn no_sighting_inside_one_window_of_its_first_is_answered_first() {
        const WINDOW: usize = 64;
        let mut rng = SplitMix64::new(0x5EED_D00B);
        let universe: Vec<u64> = (0..6 * WINDOW).map(|_| rng.next_u64()).collect();
        let mut doorkeeper = Doorkeeper::new(WINDOW, 1 << 10).unwrap();
        // For each fingerprint of the universe, the count of `First` answers through its own latest one.
        let mut first_at = vec![None; universe.len()];
        let mut firsts = 0usize;
        let mut inside = 0usize;
        for _ in 0..200_000 {
            let at = rng.below(universe.len() as u64) as usize;
            let answer = doorkeeper.sight(universe[at]);
            if let Some(own) = first_at[at]
                && firsts - own < WINDOW
            {
                inside += 1;
                assert_eq!(
                    answer,
                    Sighting::Repeat,
                    "{} firsts behind its own",
                    firsts - own
                );
            }
            if answer == Sighting::First {
                firsts += 1;
                first_at[at] = Some(firsts);
            }
        }
        // The stream holds the sightings the property judges and rotates many times.
        assert!(
            inside > 10_000 && firsts > 100 * WINDOW,
            "{inside} {firsts}"
        );
    }

    /// Behind one full generation at 16 bits a fingerprint, fresh fingerprints are answered `Repeat` at the
    /// blocked filter's rate: four selectors in a 64-bit block that holds a Poisson count of mean four give
    /// 0.00515, so 84 of 16,384 probes. One selector a fingerprint gives about 0.06, and a test of any bit in
    /// the place of all four about 0.2.
    #[test]
    fn a_full_generation_admits_an_absent_fingerprint_at_the_blocked_filter_s_rate() {
        const WINDOW: usize = 1 << 16;
        const FRESH: usize = 1 << 14;
        let mut rng = SplitMix64::new(0xD00B_0001);
        let mut doorkeeper = Doorkeeper::new(WINDOW, WINDOW / 4).unwrap();
        let mut recorded = 0;
        while recorded < WINDOW {
            recorded += usize::from(doorkeeper.sight(rng.next_u64()) == Sighting::First);
        }
        // The first probe answered `First` starts the next generation, which the probes fill to a quarter:
        // its own false positives add about one to the count.
        let admitted = (0..FRESH)
            .filter(|_| doorkeeper.sight(rng.next_u64()) == Sighting::Repeat)
            .count();
        assert!((50..=130).contains(&admitted), "{admitted}");
    }

    #[test]
    fn a_zero_window_a_zero_block_count_and_an_overflowing_one_are_refused() {
        assert_eq!(
            Doorkeeper::new(0, 1).unwrap_err(),
            DoorkeeperError::ZeroWindow
        );
        assert_eq!(
            Doorkeeper::new(1, 0).unwrap_err(),
            DoorkeeperError::ZeroBlocks
        );
        assert_eq!(
            Doorkeeper::new(1, usize::MAX).unwrap_err(),
            DoorkeeperError::Overflow
        );
        assert!(Doorkeeper::new(1, 1).is_ok());
    }
}

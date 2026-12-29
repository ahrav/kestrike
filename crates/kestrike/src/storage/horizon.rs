//! The horizon of the eviction hand: the insertion step below which hits are rare.
//!
//! A member's step is the count of publications at its insertion, so a member of a lower step is older. A hit on a
//! member below the horizon lowers the horizon by one part in 2^[`MOVE`] of its age, and any other hit raises it by
//! one part in 2^([`MOVE`] + [`RARE`]). It settles where one hit in 2^[`RARE`] is older, so a few members that are
//! read for ever do not hold it down. The first [`LEAST_OF`] hits behind a start lower it to the least step they
//! meet. A checkpoint does not hold it.
//!
//! A member that stays keeps its step, so publications alone put no member beyond the horizon.
//!
//! The words are relaxed, and hits of several threads may lose each other's steps: the horizon decides which member
//! leaves first, and no safety rule reads it.

use std::sync::atomic::{AtomicU64, Ordering};

const MOVE: u32 = 8;
const RARE: u32 = 10;

/// The first hits behind a start, which lower the horizon to the least step they meet.
const LEAST_OF: u64 = 1_000;

/// The bits of [`Horizon::held`] below one step.
const FRACTION: u32 = 16;
const ONE: u64 = 1 << FRACTION;

/// The part of the horizon's age by which a member is older before it lies beyond the horizon.
#[cfg(test)]
const MARGIN: u64 = 64;

#[derive(Debug)]
pub(super) struct Horizon {
    /// The horizon's step, with [`FRACTION`] bits of fraction.
    held: AtomicU64,
    /// The hits since the start.
    hits: AtomicU64,
}

impl Horizon {
    pub(super) const fn unknown() -> Self {
        Self {
            held: AtomicU64::new(u64::MAX),
            hits: AtomicU64::new(0),
        }
    }

    /// Moves the horizon by a hit at `clock` on the member inserted at `step`.
    #[inline(always)]
    pub(super) fn hit(&self, step: u64, clock: u64) {
        let held = self.held.load(Ordering::Relaxed);
        let hits = self.hits.load(Ordering::Relaxed);
        let part = (clock.saturating_mul(ONE).saturating_sub(held) >> MOVE).max(ONE);
        let next = if hits < LEAST_OF {
            held.min(step.saturating_mul(ONE))
        } else if step < held >> FRACTION {
            held.saturating_sub(part)
        } else {
            held.saturating_add(part >> RARE)
        };
        self.hits.store(hits + 1, Ordering::Relaxed);
        self.held.store(next, Ordering::Relaxed);
    }

    /// The step below which a member lies beyond the horizon at `clock`.
    #[cfg(test)]
    fn aged(&self, clock: u64) -> u64 {
        let step = self.held.load(Ordering::Relaxed) >> FRACTION;
        step.saturating_sub(clock.saturating_sub(step) / MARGIN)
    }

    /// The hits since the start.
    #[cfg(test)]
    pub(super) fn met(&self) -> u64 {
        self.hits.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::super::seeded::SplitMix64;
    use super::Horizon;

    /// The puts behind a start.
    const BEGUN: u64 = 1_000_000;

    /// The greatest age that does not lie beyond the horizon behind 4,000,000 hits, 19 of them behind each put. One
    /// hit in `share` finds the oldest object, and each other an age drawn evenly below `young`.
    fn settled(young: u64, share: u64) -> u64 {
        let horizon = Horizon::unknown();
        let mut rng = SplitMix64::new(14);
        let mut clock = BEGUN;
        for hit in 0..4_000_000 {
            clock += u64::from(hit % 19 == 0);
            let step = match rng.below(share) {
                0 => 1,
                _ => clock - rng.below(young),
            };
            horizon.hit(step, clock);
        }
        clock - horizon.aged(clock)
    }

    #[test]
    fn it_settles_at_the_age_of_a_list_and_a_few_old_objects_do_not_hold_it_down() {
        const LIST: u64 = 50_000;
        for share in [1 << 40, 4_096] {
            let reach = settled(LIST, share);
            assert!(
                (LIST..=LIST + LIST / 32).contains(&reach),
                "hits drawn evenly over a list of {LIST}, 19 a put, one in {share} on the oldest object: the reach is \
                 {reach}. A horizon at the oldest hit stands at over {BEGUN}"
            );
        }
    }

    #[test]
    fn objects_read_by_one_hit_in_256_hold_it_at_their_step() {
        let reach = settled(1_000, 256);
        assert!(
            reach >= BEGUN,
            "one hit in 256 finds the oldest object: {reach}. A horizon that rises as fast as it falls stands near the \
             1,000 that the other hits find"
        );
    }

    #[test]
    fn keys_that_get_one_hit_in_20_puts_never_fall_beyond_it() {
        const KEYS: u64 = 1_024;
        let horizon = Horizon::unknown();
        for hit in 1..=8 * KEYS {
            let clock = 4 * KEYS + 20 * hit;
            horizon.hit(1 + hit % KEYS, clock);
            assert_eq!(
                horizon.aged(clock),
                0,
                "hit {hit}, one in 20 puts, on 1,024 keys that stay: a horizon kept as an age falls behind the ages of \
                 the keys, which grow with each put, and the oldest of them lie beyond it"
            );
        }
    }
}

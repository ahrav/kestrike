//! The horizon of the eviction hand: the insertion step below which hits are rare.
//!
//! A member's step is the count of publications at its insertion, so a member of a lower step is older. A hit on a
//! member below the horizon lowers the horizon by one part in 2^[`MOVE`] of its age, and any other hit raises it by
//! one part in 2^([`MOVE`] + [`RARE`]). It settles where one hit in 2^[`RARE`] is older, so a few members that are
//! read for ever do not hold it down. The first [`LEAST_OF`] hits behind a start lower it to the least step they
//! meet.
//!
//! OLD-END-FIRST: a checkpoint does not hold the horizon, and behind a warm load it begins at the oldest member, so that
//! it names none until hits on newer ones have raised it. The members that the load restored hold the steps of their
//! ranks, so a hit reads an age from the first one on. A burst on the newest members raises it as far as its hits do.
//! Until the horizon names a member the hand selects, and it takes the newest: the older ones hold the marks of their
//! last reads. So the rate of the hits is read at the ends of shorter parts until it has sufficed once.
//!
//! FEW-HITS-SPARE: a member that stays keeps its step, so publications alone put no member beyond the horizon. To
//! follow a list of the newest members the horizon rises by one a publication, and a round of the members takes
//! [`FOLLOWED`] hits for that. Where fewer came over the last sixteenth of a round, the horizon names no member.
//!
//! The words are relaxed, and hits of several threads may lose each other's steps: the horizon decides which member
//! leaves first, and no safety rule reads it.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const MOVE: u32 = 8;
const RARE: u32 = 10;

/// The first hits behind a start, which lower the horizon to the least step they meet.
const LEAST_OF: u64 = 1_000;

/// The hits in as many publications as there are members that let the horizon rise as fast as the publications.
pub(crate) const FOLLOWED: u64 = 1 << (MOVE + RARE);

/// The parts of a round at whose ends [`Horizon::names`] reads whether the hits suffice.
const PARTS: u64 = 16;

/// The parts behind a warm load, until the hits of one suffice.
const LOADED_PARTS: u64 = 256;

/// The bits of [`Horizon::held`] below one step.
const FRACTION: u32 = 16;
const ONE: u64 = 1 << FRACTION;

/// The part of the horizon's age by which a member is older before it lies beyond the horizon.
const MARGIN: u64 = 64;

#[derive(Debug)]
pub(super) struct Horizon {
    /// The horizon's step, with [`FRACTION`] bits of fraction.
    held: AtomicU64,
    /// The hits since the start.
    hits: AtomicU64,
    /// The publications and the hits as the selection last read whether the hits suffice, and what it read. The
    /// selection alone writes the three.
    read: [AtomicU64; 2],
    follows: AtomicBool,
    /// Whether the hits have not sufficed since a warm load.
    loaded: AtomicBool,
}

impl Horizon {
    pub(super) const fn unknown() -> Self {
        Self {
            held: AtomicU64::new(u64::MAX),
            hits: AtomicU64::new(0),
            read: [const { AtomicU64::new(0) }; 2],
            follows: AtomicBool::new(false),
            loaded: AtomicBool::new(false),
        }
    }

    /// Stands at the oldest member that a warm load restored, whose step is the first behind `before`, with the
    /// insertion clock at `clock`.
    pub(super) fn load(&self, before: u64, clock: u64) {
        self.held
            .store(before.saturating_mul(ONE), Ordering::Relaxed);
        self.hits.store(LEAST_OF, Ordering::Relaxed);
        self.read[0].store(clock, Ordering::Relaxed);
        self.read[1].store(LEAST_OF, Ordering::Relaxed);
        self.follows.store(false, Ordering::Relaxed);
        self.loaded.store(true, Ordering::Relaxed);
    }

    /// The publications of a `round` whose hits say whether the horizon names a member.
    fn part(&self, round: u64) -> u64 {
        match self.loaded.load(Ordering::Relaxed) {
            true => round / LOADED_PARTS,
            false => round / PARTS,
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

    /// The step below which each of `members` lies beyond the horizon at `clock`, or zero while the hits do not
    /// suffice. The caller is the one selection that runs.
    pub(super) fn names(&self, clock: u64, members: u32) -> u64 {
        let [from, met] = self
            .read
            .each_ref()
            .map(|word| word.load(Ordering::Relaxed));
        let since = clock.saturating_sub(from);
        let round = u64::from(members);
        if since > self.part(round) {
            let hits = self.hits.load(Ordering::Relaxed);
            let follows = u128::from(hits.saturating_sub(met)) * u128::from(round)
                >= u128::from(FOLLOWED) * u128::from(since);
            self.follows.store(follows, Ordering::Relaxed);
            if follows {
                self.loaded.store(false, Ordering::Relaxed);
            }
            self.read[0].store(clock, Ordering::Relaxed);
            self.read[1].store(hits, Ordering::Relaxed);
        }
        match self.follows.load(Ordering::Relaxed) {
            true => self.aged(clock),
            false => 0,
        }
    }

    fn aged(&self, clock: u64) -> u64 {
        let step = self.held.load(Ordering::Relaxed) >> FRACTION;
        step.saturating_sub(clock.saturating_sub(step) / MARGIN)
    }

    /// Stands at `step` at `clock`, as enough hits leave it, for a case of the selection.
    #[cfg(test)]
    pub(super) fn stand(&self, step: u64, clock: u64) {
        self.held.store(step * ONE, Ordering::Relaxed);
        self.follows.store(true, Ordering::Relaxed);
        self.read[0].store(clock, Ordering::Relaxed);
        self.read[1].store(self.hits.load(Ordering::Relaxed), Ordering::Relaxed);
    }

    /// Forgets the hits, as a start does, for a case of the hand's own order.
    #[cfg(test)]
    pub(super) fn forget(&self) {
        self.held.store(u64::MAX, Ordering::Relaxed);
        self.hits.store(0, Ordering::Relaxed);
        for word in &self.read {
            word.store(0, Ordering::Relaxed);
        }
        self.follows.store(false, Ordering::Relaxed);
        self.loaded.store(false, Ordering::Relaxed);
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
    use super::{FOLLOWED, Horizon, Ordering};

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

    /// 16,000 members stand, so a sixteenth of a round is 1,000 publications and takes 16,384 hits. Each hit meets the
    /// newest member, so every other one lies beyond the horizon once it names any.
    #[test]
    fn it_names_a_member_only_where_the_last_sixteenth_of_a_round_had_the_hits_to_follow_it() {
        const MEMBERS: u32 = 16_000;
        let horizon = Horizon::unknown();
        let mut clock = u64::from(MEMBERS);
        assert_eq!(horizon.names(clock, MEMBERS), 0, "a start");
        for (hits, follows) in [(17, true), (16, false), (17, true)] {
            for _ in 0..1_001 {
                clock += 1;
                for _ in 0..hits {
                    horizon.hit(clock, clock);
                }
            }
            assert_eq!(
                horizon.names(clock, MEMBERS) > 0,
                follows,
                "{hits} hits a put, {} in a round, where the horizon needs {FOLLOWED} to rise by one a put",
                hits * u64::from(MEMBERS)
            );
        }
    }

    #[test]
    fn hits_that_fall_below_the_last_reading_count_as_none_and_name_no_member() {
        const MEMBERS: u32 = 16_000;
        let horizon = Horizon::unknown();
        let mut clock = u64::from(MEMBERS);
        assert_eq!(horizon.names(clock, MEMBERS), 0, "a start");
        for _ in 0..1_001 {
            clock += 1;
            for _ in 0..17 {
                horizon.hit(clock, clock);
            }
        }
        assert!(horizon.names(clock, MEMBERS) > 0, "17 hits a put follow");
        horizon.hits.store(17, Ordering::Relaxed);
        clock += 1_001;
        assert_eq!(
            horizon.names(clock, MEMBERS),
            0,
            "a thread stored a count of 17 hits over the 17,017 of the last reading, and 1,001 puts brought no hit: a \
             difference that wraps reads as 2^64 hits, which follow"
        );
    }

    /// 256,000 members stand behind a load, so a 256th of a round is 1,000 publications and takes 1,024 hits. 19 hits a
    /// put go to the newest nine tenths. The horizon rises by one step a hit.
    #[test]
    fn behind_a_load_it_names_the_oldest_members_from_a_256th_of_a_round_on() {
        const MEMBERS: u32 = 256_000;
        const LIST: u64 = 230_400;
        let loaded = u64::from(MEMBERS);
        let horizon = Horizon::unknown();
        horizon.load(0, loaded);
        let mut rng = SplitMix64::new(5);
        for put in 1..=2_000 {
            let clock = loaded + put;
            for _ in 0..19 {
                horizon.hit(clock - rng.below(LIST), clock);
            }
            let named = horizon.names(clock, MEMBERS);
            assert_eq!(
                named > 1,
                put > 1_000,
                "put {put}: the members below {named}"
            );
            assert!(
                named <= clock - LIST,
                "put {put} names a member of the list: {named}"
            );
        }
    }

    /// 54,000 members stand behind a load, all of them read, and 10,000 hits fall on the newest 256 beside 526 puts. The
    /// hits suffice for a rate, and each raises the horizon by a fifth of a step.
    #[test]
    fn a_burst_on_the_newest_members_behind_a_load_names_no_more_old_ones_than_its_hits_raise_the_horizon()
     {
        const MEMBERS: u32 = 54_000;
        let loaded = u64::from(MEMBERS);
        let horizon = Horizon::unknown();
        horizon.load(0, loaded);
        let mut most = 0;
        for put in 1..=526 {
            let clock = loaded + put;
            for hit in 0..19 {
                horizon.hit(clock - hit, clock);
            }
            most = most.max(horizon.names(clock, MEMBERS));
        }
        assert!(
            (1..=1_300).contains(&most),
            "10,000 hits raise it by 2,060 steps, of which the margin of age keeps 813: it named the members below \
             {most}. A horizon at the least step of the first 1,000 hits names all but 256"
        );
    }
}

//! Headroom reserves whole runs for uploads.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};

use super::device::Rest;
use super::recovery::{LSN_SHIFT, reusable};

pub(super) const BLOCKS: usize = 4096;

const ROUND_LEAST_US: u64 = 1_000;

/// The least time over which [`Fills`] reads a rate.
pub(super) const FILLS_READ_US: u64 = 20_000;

#[derive(Debug)]
pub(super) struct RunWords {
    pub(super) waiters: AtomicU32,
    pub(super) awaited_us: AtomicU64,
    pub(super) refused_run: AtomicU64,
    pub(super) pressed: AtomicBool,
    pub(super) taken: AtomicU64,
    pub(super) large_places: AtomicU32,
    /// The cap of [`Ahead::slots`].
    pub(super) slots_most: AtomicU64,
}

impl RunWords {
    pub(super) const fn none() -> Self {
        Self {
            waiters: AtomicU32::new(0),
            awaited_us: AtomicU64::new(0),
            refused_run: AtomicU64::new(0),
            pressed: AtomicBool::new(false),
            taken: AtomicU64::new(0),
            large_places: AtomicU32::new(u32::MAX),
            slots_most: AtomicU64::new(0),
        }
    }
}

/// A nonempty kept run counts as taken when it cannot fit two bodies of `units` units each.
pub(super) fn takes(kept: u64, units: u64) -> bool {
    kept != 0 && 2 * units > kept
}

#[derive(Debug)]
pub(super) struct Flying {
    pub(super) blocks: [u16; BLOCKS],
    pub(super) head: u64,
    pub(super) runs: u64,
}

impl Flying {
    pub(super) fn push(&mut self, block: u64) {
        if self.runs == 0 {
            self.head = block;
        }
        if block < self.head {
            return;
        }
        let at = block.min(self.head + BLOCKS as u64 - 1) % BLOCKS as u64;
        let count = &mut self.blocks[at as usize];
        if let Some(more) = count.checked_add(1) {
            *count = more;
            self.runs += 1;
        }
    }

    pub(super) fn land(&mut self, under: u64) {
        while self.runs > 0 && self.head < under {
            let landed = std::mem::take(&mut self.blocks[(self.head % BLOCKS as u64) as usize]);
            self.runs -= u64::from(landed);
            self.head += 1;
        }
    }

    /// The block that the removal of the `nth` run on its way stands in, counted from the earliest; `None` where fewer
    /// runs are on their way.
    fn block_of(&self, nth: u64) -> Option<u64> {
        if nth == 0 || nth > self.runs {
            return None;
        }
        let mut left = nth;
        (self.head..self.head + BLOCKS as u64).find(|block| {
            let runs = u64::from(self.blocks[(block % BLOCKS as u64) as usize]);
            let here = left <= runs;
            left = left.saturating_sub(runs);
            here
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Reading {
    pub(super) tail: u64,
    pub(super) under: u64,
    pub(super) kept: u64,
    pub(super) taken: u64,
    pub(super) free: u64,
    /// Free units outside whole charges.
    pub(super) loose: u64,
    pub(super) waiting: u64,
    pub(super) most: u64,
    pub(super) large_places: u64,
    pub(super) now_us: u64,
    /// The insertion clock, which each publication raises by one.
    pub(super) filled: u64,
    pub(super) slots_most: u64,
}

#[derive(Debug)]
struct Goal {
    runs: u64,
    kept: u64,
    from: u64,
    end: u64,
    began_us: u64,
    length_us: u64,
    quiet_us: u64,
    taken: u64,
    seen: u64,
    asked: u64,
    dry: bool,
}

impl Goal {
    fn read(&mut self, at: &Reading) {
        if self.kept != at.kept {
            (self.kept, self.runs) = (at.kept, 0);
            (self.taken, self.seen) = (at.taken, at.taken);
        }
        if at.free == 0 {
            self.asked = self.asked.max(at.waiting);
        }
        self.dry |= at.free == 0;
        if at.waiting > 0 || at.taken != self.seen {
            (self.quiet_us, self.seen) = (at.now_us, at.taken);
        }
        let length = self.length_us.max(ROUND_LEAST_US);
        let quiet = at.now_us.saturating_sub(self.quiet_us);
        if quiet > length {
            self.runs >>= (quiet / length).min(63);
            self.quiet_us = at.now_us;
        }
        if self.end == 0 {
            if at.tail > self.from {
                (self.end, self.began_us) = (at.tail, at.now_us);
            }
        } else if reusable(0, self.end - 1, at.under, false) {
            self.turn(at);
        }
        self.runs = self.runs.min(at.most);
    }

    fn turn(&mut self, at: &Reading) {
        let used = at.taken.wrapping_sub(self.taken);
        let again = self.runs == 0 || used > 1 || at.waiting > 0;
        if self.asked > 0 && again {
            let start = self.asked.min(at.large_places).max(1);
            self.runs = (2 * self.runs).max(start);
        } else if !self.dry {
            let half = self.runs / 2;
            self.runs = match half > 1 {
                true => half.max(used.min(self.runs)),
                false => half,
            };
        }
        self.length_us = at.now_us.saturating_sub(self.began_us);
        (self.from, self.end, self.taken) = (at.tail, 0, at.taken);
        (self.asked, self.dry) = (0, false);
    }
}

#[derive(Debug)]
struct Fills {
    from_us: u64,
    from: u64,
    kept: u64,
}

impl Fills {
    fn read(&mut self, at: &Reading) {
        let span_us = at.now_us.saturating_sub(self.from_us);
        if span_us < FILLS_READ_US {
            return;
        }
        let filled = at.filled.saturating_sub(self.from);
        self.kept = match self.from_us {
            0 => 0,
            _ => filled.saturating_mul(1_000 * Rest::CALLS_WAIT_MS) / span_us,
        };
        (self.from_us, self.from) = (at.now_us, at.filled);
    }
}

#[derive(Debug)]
pub(super) struct Ahead {
    goal: Goal,
    fills: Fills,
    flying: Flying,
    lacks: u64,
    /// `base` starts at zero and records [`Reading::loose`] from the latest reading with `wanted == 1` or
    /// `missing == 0`.
    base: u64,
    /// The free runs at the last [`read`](Self::read).
    free: u64,
    /// The first position behind the last removal record of an eviction that made room for a run, 0 before one.
    made: u64,
    /// The first block behind the last one that the log was asked to seal early, 0 before one.
    hastened: u64,
}

impl Ahead {
    pub(super) const fn none() -> Self {
        Self {
            goal: Goal {
                runs: 0,
                kept: 0,
                from: 0,
                end: 0,
                began_us: 0,
                length_us: 0,
                quiet_us: 0,
                taken: 0,
                seen: 0,
                asked: 0,
                dry: false,
            },
            fills: Fills {
                from_us: 0,
                from: 0,
                kept: 0,
            },
            flying: Flying {
                blocks: [0; BLOCKS],
                head: 0,
                runs: 0,
            },
            lacks: 0,
            base: 0,
            free: 0,
            made: 0,
            hastened: 0,
        }
    }

    pub(super) fn stand(&self, at: &Reading) -> (u64, u64) {
        let wanted = at.waiting.max(self.goal.runs).clamp(1, at.most.max(1));
        (self.flying.runs, wanted)
    }

    pub(super) fn slots(&self, at: &Reading) -> u64 {
        self.fills.kept.min(at.slots_most)
    }

    pub(super) fn credit(&self, at: &Reading) -> u64 {
        at.loose.saturating_sub(self.base)
    }

    pub(super) fn read(&mut self, at: &Reading) -> (u64, u64) {
        self.flying.land(at.under);
        self.goal.read(at);
        self.fills.read(at);
        self.free = at.free;
        let (out, wanted) = self.stand(at);
        let missing = wanted.saturating_sub(at.free + out);
        if wanted == 1 || missing == 0 {
            self.base = at.loose;
        }
        self.lacks = match wanted > 1 && at.tail > 0 {
            true => missing,
            false => 0,
        };
        (out, wanted)
    }

    /// The highest tail at which another [`read`](Self::read) of `at`, the last reading, changes nothing where no run
    /// is kept and no upload waits for one: any tail while a round stands open, and where none does, the tail past
    /// which the next one opens. Zero where the next reading turns the goal or has to note that no run is free. The
    /// frontier of that reading lies at or below `at`'s: only the slot service raises it.
    pub(super) fn still(&self, at: &Reading) -> u64 {
        match (self.goal.dry, self.goal.end) {
            (true, 0) => self.goal.from,
            (true, end) if !reusable(0, end - 1, at.under, false) => u64::MAX,
            _ => 0,
        }
    }

    pub(super) fn lacks(&self) -> u64 {
        self.lacks
    }

    /// Counts a run as on its way until the block at `tail` lands. The count holds the block and no place, so it stands
    /// until then also where a fill takes a unit of the run's place, or a reader in grace a lease on it.
    pub(super) fn named(&mut self, tail: u64) {
        if let Some(position) = tail.checked_sub(1) {
            self.flying.push(position >> LSN_SHIFT);
            self.lacks = self.lacks.saturating_sub(1);
        }
    }

    pub(super) fn made(&mut self, tail: u64) {
        self.made = tail;
    }

    /// The block that holds the last removal record of the run that the last of `waiting` uploads waits for, where the
    /// log was not asked for that block yet. The uploads take the free runs first, then the named runs in the order
    /// of their removals; the run of an upload past those is the one that the last eviction made room for.
    pub(super) fn awaited(&self, waiting: u64) -> Option<u64> {
        let short = waiting.saturating_sub(self.free);
        let made = (self.made.checked_sub(1)).filter(|_| short > 0);
        (self.flying.block_of(short))
            .or(made.map(|position| position >> LSN_SHIFT))
            .filter(|block| *block >= self.hastened)
    }

    pub(super) fn hastened(&mut self, block: u64) {
        self.hastened = block + 1;
    }
}

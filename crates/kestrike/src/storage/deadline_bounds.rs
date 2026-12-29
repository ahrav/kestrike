//! The expiry sweep's deadline bounds: for each [`RANGE`] consecutive slots, and at each level
//! above for [`FAN`] bounds of the level below, a whole second that no resident there ends
//! before, so the sweep passes slots that its sample has not reached with one load of a bound in
//! place of the records' own.
//!
//! The bounds are the small materialized aggregates of a table scan (Moerkotte, *Small
//! Materialized Aggregates: A Light Weight Index Structure for Data Warehousing*, VLDB 1998):
//! the least value of a column over each block of rows, kept beside the rows and again over
//! blocks of blocks, lets a scan with a selective predicate pass every block that cannot hold a
//! match. The column is the record's deadline in whole seconds and the predicate the sweep's
//! `expired`.
//!
//! Invariant: a bound is at or below the deadline of every resident of its slots, but for two
//! cases. The bounds over the sweep's cursor cover the slots that the cursor has passed in its
//! pass and every resident bound since: the sweep reads a bound only with its cursor on the
//! bound's first slot, where it has passed none, so each bound it decides by covers all of its
//! slots. And the candidate of an expiry step stands outside its bounds from the step's
//! selection to its commit: a commit that leaves the resident in place notes its deadline
//! again, and no other sweep runs between the two, since expiry steps run one at a time.
//!
//! The bounds are allocated at their caller's word, `Storage::bound_deadlines`, outside the
//! storage's mappings, and every new bound reads zero, which covers any resident: the first walk
//! over a bound reads the records of its slots. A storage with no bounds, one whose caller has
//! not asked or whose allocation was refused, walks every record: no start, attach or
//! maintenance call allocates them.
//!
//! Outside the sweep a bound only falls: [`Bounds::note`] folds each deadline that a bind makes
//! resident, and [`Bounds::lower_all`] the volume's bound behind a restored load. A removal
//! leaves the bounds as they are, so a bound may lie below every resident of its slots. The
//! sweep raises a bound, by [`Bounds::fold`]: a walk that passes a bound's first slot replaces
//! the bound with what it passes there, the least deadline of the records it reads or the
//! lower bound it passes unread, and folds what it passes behind into it.
//!
//! A bound decides no validity. One that lies too low costs the sweep the visits of its slots,
//! once, and lookup refuses an expired resident whatever its bounds.
//!
//! The words are atomics because the pool is shared. Binds, restored loads and the sweep write
//! them under the pool gate; an expiry step's note behind a refused commit writes without it.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use super::place::zeroed;

/// Slots one bound of the lowest level covers.
pub(super) const RANGE: usize = 8;

/// Bounds of one level that one bound of the level above covers.
pub(super) const FAN: usize = 64;

/// Bounds a walk reads for one visit of its allowance: sixteen fill one cache line, and the slot
/// service charges one line of summary words one probe.
pub(super) const BOUNDS_PER_VISIT: usize = 16;

/// Levels of the largest slot count that configuration validation admits, below `2^31`: `2^28`
/// ranges under four levels of [`FAN`], the highest of sixteen bounds.
const LEVELS_MAX: usize = 5;

const _: () =
    assert!(FAN == 1 << 6 && (1usize << 31).div_ceil(RANGE) >> (6 * (LEVELS_MAX - 1)) <= FAN);

/// Slots one bound of `level` covers.
#[inline(always)]
pub(super) const fn span(level: usize) -> usize {
    RANGE << (6 * level)
}

/// The bounds' place in the pool: their geometry from the slot count, and the words once a
/// caller has asked for them.
#[derive(Debug)]
pub(super) struct DeadlineBounds {
    /// Every level's bounds back to back, the ranges' first.
    words: OnceLock<Box<[AtomicU32]>>,
    /// `base[level]` is the index of the level's first bound.
    base: [usize; LEVELS_MAX],
    levels: usize,
    count: usize,
}

/// The allocated bounds.
#[derive(Debug, Clone, Copy)]
pub(super) struct Bounds<'a> {
    words: &'a [AtomicU32],
    base: &'a [usize; LEVELS_MAX],
    levels: usize,
}

/// Lowers `bound` to `deadline` where `deadline` lies below it. The load ahead of the exchange
/// spares a bound that already lies at or below `deadline` its write. Nothing raises the bound
/// between the two: only the sweep raises one, under the pool gate, which a bind and a restored
/// load hold, and on the thread of the one expiry step that notes without the gate.
#[inline(always)]
fn lower(bound: &AtomicU32, deadline: u32) {
    if deadline < bound.load(Ordering::Relaxed) {
        bound.fetch_min(deadline, Ordering::Relaxed);
    }
}

impl DeadlineBounds {
    /// The geometry of the bounds of `slots` slots, with no word allocated: a level stands above
    /// each level of more than [`FAN`] bounds.
    pub(super) fn new(slots: usize) -> Self {
        let mut base = [0; LEVELS_MAX];
        let (mut levels, mut count, mut units) = (0, 0, slots.div_ceil(RANGE).max(1));
        loop {
            base[levels] = count;
            count += units;
            levels += 1;
            if units <= FAN || levels == LEVELS_MAX {
                break;
            }
            units = units.div_ceil(FAN);
        }
        Self {
            words: OnceLock::new(),
            base,
            levels,
            count,
        }
    }

    fn view<'a>(&'a self, words: &'a [AtomicU32]) -> Bounds<'a> {
        Bounds {
            words,
            base: &self.base,
            levels: self.levels,
        }
    }

    /// The bounds where they are allocated: the sweep reads them, and a bind, a restored
    /// load and a refused commit write through them, and write nothing where none stand, since
    /// new bounds read zero.
    #[inline(always)]
    pub(super) fn get(&self) -> Option<Bounds<'_>> {
        self.words.get().map(|words| self.view(words))
    }

    /// The bounds, allocated at this call where none stand, every one of them zero. `None` where
    /// the allocation is refused; a later call tries again.
    pub(super) fn allocated(&self) -> Option<Bounds<'_>> {
        let words = match self.words.get() {
            Some(words) => words,
            None => {
                let words = zeroed(self.count)?;
                self.words.get_or_init(|| words)
            }
        };
        Some(self.view(words))
    }
}

impl Bounds<'_> {
    pub(super) fn levels(&self) -> usize {
        self.levels
    }

    #[inline(always)]
    fn at(&self, level: usize, slot: usize) -> &AtomicU32 {
        &self.words[self.base[level] + slot / span(level)]
    }

    /// The bound of `level` over `slot`.
    #[inline(always)]
    pub(super) fn bound(&self, level: usize, slot: usize) -> u32 {
        self.at(level, slot).load(Ordering::Relaxed)
    }

    /// Folds the deadline, in whole seconds, of a resident of `slot` into every bound over it: a
    /// bind's, under the pool gate, and an expiry candidate's that its commit left in place.
    #[inline(always)]
    pub(super) fn note(&self, slot: usize, deadline: u32) {
        for level in 0..self.levels {
            lower(self.at(level, slot), deadline);
        }
    }

    /// Lowers every bound to `deadline` at the most: a restored load names no slot, and the
    /// volume's bound lies at or below each deadline it made resident. The caller holds the pool
    /// gate.
    pub(super) fn lower_all(&self, deadline: u32) {
        for bound in self.words {
            lower(bound, deadline);
        }
    }

    /// Folds `least` into the bounds of `level` and above over `slot`, for the sweep, which has
    /// just passed from `slot` on slots whose residents end at `least` or later. A bound whose
    /// first slot is `slot` takes `least` in place of its value, since the pass has passed
    /// nothing else of it. The caller holds the pool gate.
    #[inline(always)]
    pub(super) fn fold(&self, level: usize, slot: usize, least: u32) {
        for level in level..self.levels {
            let bound = self.at(level, slot);
            if slot.is_multiple_of(span(level)) {
                bound.store(least, Ordering::Relaxed);
            } else {
                lower(bound, least);
            }
        }
    }
}

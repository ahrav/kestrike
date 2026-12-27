//! The expiry sweep's run bounds: for each run of [`RUN`] consecutive slots,
//! a lower bound, in whole seconds, on the deadlines of the run's residents.
//! The sweep passes a run whose bound its sample has not reached for one
//! visit, the bound's load, and examines no slot of it.
//!
//! The volume's one bound tells the sweep whether any resident can be
//! expired; once a sample reaches it, the sweep owes a visit to every slot
//! to find the residents the sample expired. A bound for each run confines
//! that walk to the runs that can hold one, as a block's least value lets a
//! scan of a column pass the block (Moerkotte, *Small Materialized
//! Aggregates*, VLDB 1998).
//!
//! The bounds are one table of the control mapping, four bytes for each 64
//! slots, beside the slot bitmaps whose words cover the same runs; the
//! least of the walk in progress is a word of the pool state, beside the
//! sweep's cursor.
//!
//! Invariants owned by this module:
//!
//! - LOWER-BOUND: no resident of run `r` has a deadline below its bound. A
//!   bound starts at zero, which no deadline lies below. [`lower`] folds in
//!   each deadline that `bind` or a restored install makes resident in the
//!   run. A removal leaves the bound. [`Runs::close`] is the one store that
//!   can raise it, and it stores the least deadline among the residents the
//!   sweep's cursor met between the run's first slot and its last and the
//!   deadlines made resident in the run meanwhile: a resident of the run at
//!   the close was resident when the cursor met its slot, or was bound
//!   behind that visit, and either folded its deadline into that least.
//! - ONE-WALK: the least of the walk in progress belongs to the run the
//!   sweep's cursor stands in, and the cursor moves only as the sweep moves
//!   it: slot by slot through a run it walks, with the least kept across
//!   calls, or over a whole run from its first slot. The least is
//!   `u32::MAX` whenever the cursor leaves a run, by [`Runs::close`] behind
//!   a walk and by [`Runs::pass`] over a run the sweep did not examine.
//! - Every read and write is the pool gate holder's. A lane of restored
//!   installs lowers the bounds of its own runs alone: lane boundaries are
//!   multiples of 64 slots, so no run has slots in two lanes.

/// Slots of one run: the slots of one word of the slot bitmaps, and 2 KiB
/// of records.
pub(crate) const RUN: usize = 64;

/// The bounds of a table of `slots` slots.
pub(crate) fn words(slots: usize) -> usize {
    slots.div_ceil(RUN)
}

/// Folds a deadline that becomes resident at `slot` into its run's bound,
/// where `bounds` starts at the run of slot zero.
#[inline(always)]
pub(crate) fn lower(bounds: &mut [u32], slot: usize, deadline: u32) {
    let bound = &mut bounds[slot / RUN];
    *bound = (*bound).min(deadline);
}

/// The run bounds and the least of the walk in progress, as the pool gate's
/// holder borrows them from the tables. See the module documentation.
pub(crate) struct Runs<'a> {
    pub(super) bounds: &'a mut [u32],
    /// The least deadline met or made resident in the cursor's run since
    /// the cursor entered it.
    pub(super) walk: &'a mut u32,
}

impl Runs<'_> {
    /// The bound of `run`.
    #[inline(always)]
    pub(crate) fn bound(&self, run: usize) -> u32 {
        self.bounds[run]
    }

    /// `bind`'s fold of the deadline it makes resident at `slot`, with the
    /// sweep's cursor at `cursor`: into the run's bound, and into the walk
    /// in progress where the cursor stands in the same run, so the walk's
    /// close keeps it whether the cursor has passed the slot or not.
    #[inline(always)]
    pub(crate) fn bind(&mut self, slot: usize, cursor: usize, deadline: u32) {
        lower(self.bounds, slot, deadline);
        if slot / RUN == cursor / RUN {
            self.meet(deadline);
        }
    }

    /// Folds a deadline into the least of the walk in progress: a deadline
    /// the cursor met, or one made resident in the cursor's run. A caller
    /// that cannot tell whether a new resident lies in the cursor's run
    /// folds it in as well, which keeps the bound the walk closes with at
    /// or below every resident.
    #[inline(always)]
    pub(crate) fn meet(&mut self, deadline: u32) {
        *self.walk = (*self.walk).min(deadline);
    }

    /// Ends the walk of `run` at its last slot: the walk's least becomes
    /// the run's bound, and the next run's walk starts from `u32::MAX`.
    #[inline(always)]
    pub(crate) fn close(&mut self, run: usize) {
        self.bounds[run] = std::mem::replace(self.walk, u32::MAX);
    }

    /// Leaves a run the sweep did not examine: its bound stands, and a
    /// deadline made resident in it while the cursor stood at its first
    /// slot is in that bound already.
    #[inline(always)]
    pub(crate) fn pass(&mut self) {
        *self.walk = u32::MAX;
    }
}

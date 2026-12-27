//! What the return of one held extent would add to the placeable count, read from the bitmap with no change to any table.
//!
//! Invariant owned by this file: [`ExtentAllocator::return_gain`] writes no bitmap word, summary, index node, root field or ledger term.
//! For a held extent of `len` units between a free run of `before` units and one of `after` units its first value is `f(before + len + after) - f(before) - f(after)`, with `f` the placeable units of a run at the root's charge: the units a [`release`](ExtentAllocator::release) of the extent adds to the placeable count.
//! Its second value is `f(len)`, the part of the first that the extent's own whole charges are; `f(a) + f(b) <= f(a + b)` keeps the second at or below the first, and the difference is what the join with the free runs beside the extent completes.

use super::allocator::ExtentAllocator;
use super::locator::ExtentLocator;
use super::plan;

impl ExtentAllocator<'_> {
    /// The placeable units the return of the held extent `locator` would add, and the part of them that the extent's own whole charges are.
    ///
    /// The extent's own bits are not read: the caller names an extent a slot holds, under the gate that keeps it held.
    pub(crate) fn return_gain(&mut self, locator: ExtentLocator) -> (u64, u64) {
        let (start, len) = (locator.start_unit(), u64::from(locator.len_units()));
        let (before, after) = (self.free_before(start), self.free_after(start + len));
        let c = self.root.charge;
        let joined = plan::placeable(before + len + after, c);
        (
            joined - plan::placeable(before, c) - plan::placeable(after, c),
            plan::placeable(len, c),
        )
    }

    /// Whether a join can complete a charge at all: at a charge of one unit every free unit is placeable, and a return adds its own units whatever stands beside it.
    pub(crate) fn joins_complete_charges(&self) -> bool {
        self.root.charge > 1
    }
}

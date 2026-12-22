//! A return's gain, read ahead of the return: the placeable units a held extent's return would add to the count and the free units beside the extent, with every table left as it is.

use super::allocator::ExtentAllocator;
use super::locator::ExtentLocator;
use super::plan;

impl ExtentAllocator<'_> {
    /// What a return of the held extent `locator` names would do, with every table left as it is: the placeable units the return would add to the count, and the free units that lie beside the extent, those ending at its start and those starting at its end.
    /// The return would join the extent with those free units into one run of `before + len + after` units, which adds `f(before + len + after) - f(before) - f(after)` placeable units, `f` the largest multiple of the charge at most its length, as [`release`](Self::release) counts them.
    /// The two run-end searches count their visits as a return's do, added to the view's count.
    pub(crate) fn return_gain(&mut self, locator: ExtentLocator) -> (u64, u64) {
        let (start, len) = (locator.start_unit(), u64::from(locator.len_units()));
        let (before, after) = (self.free_before(start), self.free_after(start + len));
        let c = self.root.charge;
        let gain = plan::placeable(before + len + after, c)
            - plan::placeable(before, c)
            - plan::placeable(after, c);
        (gain, before + after)
    }
}

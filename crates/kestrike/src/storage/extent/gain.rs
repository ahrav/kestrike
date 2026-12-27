//! The placeable units one return would add, asked with every table unchanged.
//!
//! A return adds placeable units only where it completes a whole charge, alone or with the free runs beside it, so two held extents of one length can add different counts; this module answers the question for one extent without returning it.

use super::{ExtentAllocator, ExtentLocator, plan};

impl ExtentAllocator<'_> {
    /// The placeable units a [`release`](Self::release) of the held extent `locator` names would add, or `None` for an extent that is empty or reaches past the volume.
    ///
    /// The return would join the extent with the free run below it and the free run above it into one run `low..high`, so the count is `f(high - low) - f(start - low) - f(high - end)`, the term `release` adds, with `f` the placeable units of one free run.
    /// The call reads the units on each side of the extent and none of the extent's own, so the count holds for an extent whose every unit is taken; it makes neither the held check nor the hold-set check of `release`.
    /// It counts the visits of the return's two run-end searches, which [`visits`](Self::visits) then reports, debits nothing and changes no table.
    #[cfg_attr(not(test), expect(dead_code, reason = "tests ask the only gains"))]
    pub(crate) fn release_gain(&mut self, locator: ExtentLocator) -> Option<u64> {
        let (start, len) = (locator.start_unit(), u64::from(locator.len_units()));
        let end = start + len;
        if len == 0 || end > self.root.payload_units {
            return None;
        }
        self.work = 0;
        let (low, high) = plan::joined(start, end, self.free_before(start), self.free_after(end));
        let c = self.root.charge;
        Some(
            plan::placeable(high - low, c)
                - plan::placeable(start - low, c)
                - plan::placeable(high - end, c),
        )
    }
}

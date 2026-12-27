//! What headroom reads of the allocator beside its counts: the charge the placeable count divides by, the payload's units, and the free units beside a unit.

use super::ExtentAllocator;

impl ExtentAllocator<'_> {
    /// The full-extent charge `c` in units, which the placeable count divides each free run by.
    pub(crate) fn charge(&self) -> u64 {
        self.root.charge
    }

    /// The payload's units, free or taken.
    pub(crate) fn payload_units(&self) -> u64 {
        self.root.payload_units
    }

    /// The free units that end at `unit` and the free units that start at it, each zero where the unit beside is taken or lies outside the payload.
    ///
    /// The call counts its visits in `work` and debits nothing.
    pub(crate) fn free_beside(&mut self, unit: u64) -> (u64, u64) {
        self.work = 0;
        (self.free_before(unit), self.free_after(unit))
    }
}

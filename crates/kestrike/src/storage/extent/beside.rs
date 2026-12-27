//! What the eviction's run prototypes ask of the free-unit bitmap: the free run a held extent's return would
//! leave, and where the longest free run lies. Both read the bitmap and its summaries and change no table. A
//! caller holds the pool gate, under which no mark stands between a bitmap write and its summary update, so
//! the scans beside an extent read settled summaries.

use super::{ExtentAllocator, ExtentLocator};

impl ExtentAllocator<'_> {
    /// The free run that a release of the held extent `locator` would leave: the extent's units and the free
    /// units that adjoin it below and above.
    pub(crate) fn joined_by_release(&mut self, locator: ExtentLocator) -> u64 {
        let (start, len) = (locator.start_unit(), u64::from(locator.len_units()));
        self.work = 0;
        self.free_before(start) + len + self.free_after(start + len)
    }

    /// The bounds `[low, high)` of the lowest of the volume's longest free runs, `None` on a volume with no free
    /// unit.
    pub(crate) fn longest_run_at(&mut self) -> Option<(u64, u64)> {
        let longest = self.longest_free_run();
        if longest == 0 {
            return None;
        }
        self.work = 0;
        let low = self.first_fit(longest)?;
        Some((low, low + self.free_after(low)))
    }
}

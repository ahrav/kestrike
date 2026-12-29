//! When `record` claims an entry, `FailedWrites` retains the failed write's unit range until service returns an overlapping extent.
//! When a read command fails twice the same way, `record_read` retains its unit range until service returns an overlapping extent.
//!
//! The writer holds the slot's counted write right through `record`, and the reader holds its counted read right through `record_read`. After service observes a zero count, it holds the pool gate during `take` and `take_read`. This synchronization must make the recorder's relaxed stores visible to `take` and `take_read`.
//!
//! Invariants:
//! - An empty entry is zero. A recorded entry holds the bits of a locator of at least one unit, which are nonzero.
//! - `record` writes an entry by a compare-exchange from zero, and `take` clears an entry it read, so each clear removes the range its take matched.

use std::sync::atomic::{AtomicU64, Ordering};

use super::allocation::AllocationId;
use super::extent::{ExtentLocator, HOLD_LIMIT};

pub(crate) const FAILED_WRITE_LIMIT: usize = HOLD_LIMIT;

const READ: u64 = 1 << 37;
/// Marks an object whose last eviction met an upload that replaces its key.
const RESTS: u64 = 1 << 38;
const OBJECT: u64 = 1 << 39;
const SLOT: u64 = (1 << 37) - 1;
pub(crate) const INCARNATION: u32 = (1 << 23) - 1;

#[derive(Debug)]
pub(crate) struct FailedWrites {
    ranges: [AtomicU64; FAILED_WRITE_LIMIT],
}

impl FailedWrites {
    pub(crate) fn new() -> Self {
        Self {
            ranges: [const { AtomicU64::new(0) }; FAILED_WRITE_LIMIT],
        }
    }

    /// Returns false when every entry is taken and `span` is dropped.
    ///
    /// The caller holds a counted write right of the incarnation that owns `span`'s units through the call.
    pub(crate) fn record(&self, span: ExtentLocator) -> bool {
        debug_assert!(span.len_units() > 0, "a write command covers a unit");
        let bits = span.bits();
        self.ranges.iter().any(|entry| {
            entry
                .compare_exchange(0, bits, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        })
    }

    /// Clears each recorded range that shares a unit with `extent` and returns whether one did.
    ///
    /// The caller holds the pool gate and returns `extent` from a slot whose count is zero.
    pub(crate) fn take(&self, extent: ExtentLocator) -> bool {
        self.take_where(extent, 0)
    }

    /// Returns false when every entry holds another range and `span` is dropped.
    ///
    /// The caller holds a counted read right of `object` through the call.
    pub(crate) fn record_read(&self, span: ExtentLocator, object: AllocationId) -> bool {
        let slot = object.slot().0 as u64;
        let low = u64::from(object.incarnation() & INCARNATION);
        let named = OBJECT | (slot & SLOT) | (1 << 63) | (low << 40);
        let holds = |bits: u64| {
            (self.ranges.iter())
                .any(|entry| [bits, bits | rests(bits)].contains(&entry.load(Ordering::Relaxed)))
                || self.record(ExtentLocator::from_bits(bits))
        };
        slot <= SLOT && holds(span.bits() | READ) && holds(named)
    }

    pub(crate) fn take_read(&self, extent: ExtentLocator) -> bool {
        self.take_where(extent, READ)
    }

    pub(crate) fn leaving(&self, from: usize) -> Option<(usize, u64, usize, u32)> {
        (from..FAILED_WRITE_LIMIT).find_map(|at| {
            let bits = self.ranges[at].load(Ordering::Relaxed);
            let low = (bits >> 40) as u32 & INCARNATION;
            (bits & OBJECT != 0).then_some((at, bits, (bits & SLOT) as usize, low))
        })
    }

    pub(crate) fn left(&self, at: usize, bits: u64) {
        if self.ranges[at].load(Ordering::Relaxed) == bits {
            self.ranges[at].store(0, Ordering::Relaxed);
        }
    }

    /// Whether an object waits whose last eviction met no replacing upload.
    pub(crate) fn asks(&self) -> bool {
        (self.ranges.iter()).any(|entry| entry.load(Ordering::Relaxed) & (OBJECT | RESTS) == OBJECT)
    }

    /// Records whether the last eviction of the object at `at` met an upload that replaces its key.
    pub(crate) fn tried(&self, at: usize, bits: u64, replacing: bool) {
        if self.ranges[at].load(Ordering::Relaxed) == bits {
            let rested = if replacing { RESTS } else { 0 };
            self.ranges[at].store(bits & !RESTS | rested, Ordering::Relaxed);
        }
    }

    fn take_where(&self, extent: ExtentLocator, tagged: u64) -> bool {
        let (start, end) = bounds(extent);
        let mut taken = false;
        for entry in &self.ranges {
            let bits = entry.load(Ordering::Relaxed);
            if bits == 0 || bits & OBJECT != 0 || bits & tagged != tagged {
                continue;
            }
            let (low, high) = bounds(ExtentLocator::from_bits(bits));
            if low < end && start < high {
                entry.store(0, Ordering::Relaxed);
                taken = true;
            }
        }
        taken
    }
}

/// The mark that an entry of these bits can take: a range of units takes none.
fn rests(bits: u64) -> u64 {
    if bits & OBJECT != 0 { RESTS } else { 0 }
}

fn bounds(span: ExtentLocator) -> (u64, u64) {
    let start = span.start_unit();
    (start, start + u64::from(span.len_units()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: u64, len: u32) -> ExtentLocator {
        ExtentLocator::new(start, len).unwrap()
    }

    #[test]
    fn a_take_clears_each_range_that_shares_a_unit_with_the_extent_and_keeps_the_rest() {
        let failed = FailedWrites::new();
        for range in [
            span(0, 4),
            span(60, 4),
            span(63, 1),
            span(64, 4),
            span(200, 1),
        ] {
            assert!(failed.record(range));
        }
        assert!(!failed.take(span(4, 56)), "units 4..60 hold no range");
        assert!(failed.take(span(4, 60)), "units 60..64 hold two ranges");
        assert!(!failed.take(span(4, 60)), "the take cleared both");
        assert!(failed.take(span(0, 1)), "the range at 0..4 shares unit 0");
        assert!(failed.take(span(67, 200)), "64..68 and 200..201 remain");
        for extent in [span(0, 68), span(200, 1)] {
            assert!(!failed.take(extent), "every range is cleared: {extent:?}");
        }
    }

    #[test]
    fn a_full_array_drops_a_record_and_a_take_makes_room_for_the_next() {
        let failed = FailedWrites::new();
        for unit in 0..FAILED_WRITE_LIMIT as u64 {
            assert!(failed.record(span(unit, 1)), "{unit}");
        }
        assert!(!failed.record(span(100, 1)), "every entry is taken");
        assert!(!failed.take(span(100, 1)), "the array dropped the range");
        assert!(failed.take(span(3, 1)));
        assert!(failed.record(span(100, 1)), "the cleared entry takes it");
        assert!(failed.take(span(100, 1)));
    }
}

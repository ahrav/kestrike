//! When `record` claims an entry, `FailedWrites` retains the failed write's unit range until service returns an overlapping extent.
//! When a read command fails twice the same way, `record_read` retains its unit range until service returns an overlapping extent.
//!
//! The writer holds the slot's counted write right through `record`, and the reader holds its counted read right through `record_read`. After service observes a zero count, it holds the pool gate during `take` and `take_read`. This synchronization must make the recorder's relaxed stores visible to `take` and `take_read`.
//!
//! Invariants:
//! - An empty entry is zero. A recorded entry holds the bits of a locator of at least one unit, which are nonzero.
//! - `record` writes an entry by a compare-exchange from zero, and `take` clears an entry it read, so each clear removes the range its take matched.
//! - Bit `i` of `read` is set only while entry `i` holds a range that `record_read` recorded, and bit `i` of `leaving` is set only while bit `i` of `read` is set. `take` and `take_read` clear both bits of an entry before they clear the entry.

use std::sync::atomic::{AtomicU64, Ordering};

use super::allocation::AllocationId;
use super::extent::{ExtentLocator, HOLD_LIMIT};

pub(crate) const FAILED_WRITE_LIMIT: usize = HOLD_LIMIT;
const _: () = assert!(FAILED_WRITE_LIMIT <= u64::BITS as usize);

#[derive(Debug)]
pub(crate) struct FailedWrites {
    ranges: [AtomicU64; FAILED_WRITE_LIMIT],
    objects: [AtomicU64; FAILED_WRITE_LIMIT],
    read: AtomicU64,
    leaving: AtomicU64,
}

impl FailedWrites {
    pub(crate) fn new() -> Self {
        Self {
            ranges: [const { AtomicU64::new(0) }; FAILED_WRITE_LIMIT],
            objects: [const { AtomicU64::new(0) }; FAILED_WRITE_LIMIT],
            read: AtomicU64::new(0),
            leaving: AtomicU64::new(0),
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
        self.take_where(extent, u64::MAX)
    }

    /// Returns false when every entry holds another range and `span` is dropped.
    ///
    /// The caller holds a counted read right of `object` through the call.
    pub(crate) fn record_read(&self, span: ExtentLocator, object: AllocationId) -> bool {
        let bits = span.bits();
        let holds = |at: &usize| self.ranges[*at].load(Ordering::Relaxed) == bits;
        let found = (0..FAILED_WRITE_LIMIT).find(holds).or_else(|| {
            self.record(span)
                .then(|| (0..FAILED_WRITE_LIMIT).find(holds))
                .flatten()
        });
        let Some(at) = found else {
            return false;
        };
        self.objects[at].store(object.record_tag(), Ordering::Relaxed);
        self.read.fetch_or(1 << at, Ordering::Relaxed);
        self.leaving.fetch_or(1 << at, Ordering::Release);
        true
    }

    pub(crate) fn take_read(&self, extent: ExtentLocator) -> bool {
        let read = self.read.load(Ordering::Relaxed);
        read != 0 && self.take_where(extent, read)
    }

    pub(crate) fn leaving(&self, from: usize) -> Option<(usize, AllocationId)> {
        let rest = self.leaving.load(Ordering::Acquire) & u64::MAX.checked_shl(from as u32)?;
        if rest == 0 {
            return None;
        }
        let at = rest.trailing_zeros() as usize;
        let tag = self.objects[at].load(Ordering::Relaxed);
        Some((at, AllocationId::of_record_tag(tag)))
    }

    pub(crate) fn left(&self, at: usize, object: AllocationId) {
        if self.objects[at].load(Ordering::Relaxed) == object.record_tag() {
            self.leaving.fetch_and(!(1 << at), Ordering::Release);
        }
    }

    fn take_where(&self, extent: ExtentLocator, among: u64) -> bool {
        let (start, end) = bounds(extent);
        let mut taken = false;
        for (at, entry) in self.ranges.iter().enumerate() {
            let bits = entry.load(Ordering::Relaxed);
            if bits == 0 || among >> at & 1 == 0 {
                continue;
            }
            let (low, high) = bounds(ExtentLocator::from_bits(bits));
            if low < end && start < high {
                if self.read.load(Ordering::Relaxed) >> at & 1 == 1 {
                    self.leaving.fetch_and(!(1 << at), Ordering::Release);
                    self.read.fetch_and(!(1 << at), Ordering::Relaxed);
                }
                entry.store(0, Ordering::Relaxed);
                taken = true;
            }
        }
        taken
    }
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

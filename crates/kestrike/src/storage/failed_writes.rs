//! When `record` claims an entry, `FailedWrites` retains the failed write's unit range until service returns an overlapping extent.
//! When a read command fails twice the same way, a successful `record_read` marks its object for eviction. For [`ReadFault::Check`] and [`ReadFault::Place`] it also records the command's unit range, which `take_read` clears when service returns an overlapping extent.
//!
//! The writer holds the slot's counted write right through `record`, and the reader holds its counted read right through `record_read`. After service observes a zero count, it holds the pool gate during `take` and `take_read`. This synchronization must make the recorder's relaxed stores visible to `take` and `take_read`.
//!
//! Invariants:
//! - An empty entry is zero. A recorded entry holds the bits of a locator of at least one unit, which are nonzero.
//! - `record` writes an entry by a compare-exchange from zero, and `take` clears an entry it read, so each clear removes the range its take matched.
//! - When `record_read` returns `true`, entries hold both the read range and its object. If `record_read` inserts the `READ`-tagged range and then fails to record the object, it clears that range. Failed write ranges remain available for `take`.

use std::sync::atomic::{AtomicU64, Ordering};

use super::allocation::AllocationId;
use super::extent::{ExtentLocator, HOLD_LIMIT};

pub(crate) const FAILED_WRITE_LIMIT: usize = HOLD_LIMIT;

const READ: u64 = 1 << 37;
/// Marks an object whose last eviction met an upload that replaces its key.
const RESTS: u64 = 1 << 38;
/// Marks a read range of a [`ReadFault::Place`]. An object's entry uses the same bit as [`RESTS`].
const PLACE: u64 = 1 << 38;
const OBJECT: u64 = 1 << 39;
const SLOT: u64 = (1 << 37) - 1;
pub(crate) const INCARNATION: u32 = (1 << 23) - 1;

/// The second failed read of one command determines how the pool handles the command's units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadFault {
    /// The device ended the second read with a status other than Unrecovered Read Error, or short of its length. The pool returns the units to the free set.
    Path,
    /// The second read returns the same bytes that failed the first read's check. The pool offers the units to the hold set.
    Check,
    /// The device ended the second read with Unrecovered Read Error. The pool keeps the units out of the free set while the volume stays attached.
    Place,
}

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
        self.take_where(extent, 0).is_some()
    }

    /// Records the range `span` of a read and its `object` in two entries, and returns whether both stand.
    ///
    /// A failed pairing preserves preexisting entries. `record_read` clears the range only if the call inserted it and then failed to record `object`.
    /// A `Path` fault records the object alone.
    ///
    /// The caller holds a counted read right of `object` through the call.
    pub(crate) fn record_read(
        &self,
        span: ExtentLocator,
        object: AllocationId,
        fault: ReadFault,
    ) -> bool {
        let slot = object.slot().0 as u64;
        let low = u64::from(object.incarnation() & INCARNATION);
        let named = OBJECT | (slot & SLOT) | (1 << 63) | (low << 40);
        let place = match fault {
            ReadFault::Path => None,
            ReadFault::Check => Some(span.bits() | READ),
            ReadFault::Place => Some(span.bits() | READ | PLACE),
        };
        let stood = place.is_none_or(|bits| self.stands(bits));
        let stands = |bits| stood || self.record(ExtentLocator::from_bits(bits));
        if slot > SLOT || !place.is_none_or(stands) {
            return false;
        }
        let both = self.stands(named) || self.record(ExtentLocator::from_bits(named));
        if let Some(place) = place.filter(|_| !both && !stood) {
            self.clear(place);
        }
        both
    }

    /// Whether an entry holds `bits`, or an object's `bits` with its mark.
    fn stands(&self, bits: u64) -> bool {
        (self.ranges.iter())
            .any(|entry| [bits, bits | rests(bits)].contains(&entry.load(Ordering::Relaxed)))
    }

    fn clear(&self, bits: u64) {
        let holds = |entry: &&AtomicU64| entry.load(Ordering::Relaxed) == bits;
        if let Some(entry) = self.ranges.iter().find(holds) {
            entry.store(0, Ordering::Relaxed);
        }
    }

    /// `take_read` clears each recorded read range that shares a unit with `extent`. It returns `None` if it clears none, `Some(ReadFault::Place)` if any cleared range carries `PLACE`, and `Some(ReadFault::Check)` otherwise.
    ///
    /// The caller holds the pool gate and returns `extent` from a slot whose count is zero.
    pub(crate) fn take_read(&self, extent: ExtentLocator) -> Option<ReadFault> {
        self.take_where(extent, READ).map(|bits| {
            if bits & PLACE != 0 {
                ReadFault::Place
            } else {
                ReadFault::Check
            }
        })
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

    /// Returns the union of the bits of the ranges it clears. Each cleared range shares a unit with `extent` and carries `tagged`.
    fn take_where(&self, extent: ExtentLocator, tagged: u64) -> Option<u64> {
        let (start, end) = bounds(extent);
        let mut taken = None;
        for entry in &self.ranges {
            let bits = entry.load(Ordering::Relaxed);
            if bits == 0 || bits & OBJECT != 0 || bits & tagged != tagged {
                continue;
            }
            let (low, high) = bounds(ExtentLocator::from_bits(bits));
            if low < end && start < high {
                entry.store(0, Ordering::Relaxed);
                taken = Some(taken.unwrap_or(0) | bits);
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

    fn object(slot: u64) -> AllocationId {
        AllocationId::new(super::super::tables::SlotIndex(slot as usize), 1)
    }

    #[test]
    fn a_read_that_finds_one_entry_free_records_neither_its_range_nor_its_object() {
        let failed = FailedWrites::new();
        for unit in 1..FAILED_WRITE_LIMIT as u64 {
            assert!(failed.record(span(unit, 1)), "{unit}");
        }
        assert!(!failed.record_read(span(100, 2), object(7), ReadFault::Check));
        assert_eq!(failed.leaving(0), None, "no object is asked to leave");
        assert!(
            failed.record(span(200, 1)),
            "the free entry takes a failed write's range: a table that keeps the read's range alone drops it"
        );
        assert!(
            failed.take_read(span(100, 2)).is_none(),
            "no entry holds the read"
        );
        assert!(failed.take(span(1, 2)), "two entries clear");
        assert!(failed.record_read(span(100, 2), object(7), ReadFault::Check));
        let (_, _, slot, low) = failed.leaving(0).expect("the object asks to leave");
        assert_eq!((slot, low), (7, 1));
        assert!(
            failed.take_read(span(101, 1)).is_some(),
            "the read's range holds 101"
        );
    }

    #[test]
    fn a_read_s_range_that_stands_alone_takes_its_object_s_entry_at_the_next_failure() {
        let failed = FailedWrites::new();
        assert!(failed.record_read(span(100, 2), object(7), ReadFault::Check));
        let (at, bits, ..) = failed.leaving(0).expect("the object asks to leave");
        failed.left(at, bits);
        for unit in 1..FAILED_WRITE_LIMIT as u64 {
            assert!(failed.record(span(unit, 1)), "{unit}");
        }
        assert!(
            !failed.record_read(span(100, 2), object(7), ReadFault::Check),
            "the range stands and no entry is free for the object"
        );
        assert!(
            !failed.record(span(200, 1)),
            "the refused read left its range in its entry"
        );
        assert!(failed.take(span(1, 1)));
        assert!(failed.record_read(span(100, 2), object(7), ReadFault::Check));
        assert!(failed.leaving(0).is_some(), "the object asks to leave");
        assert!(
            !failed.record(span(200, 1)),
            "the object took the one entry"
        );
        assert!(failed.take_read(span(100, 2)).is_some());
        assert!(
            failed.take_read(span(100, 2)).is_none(),
            "one entry held the range"
        );
    }

    /// `left` models eviction and frees the object entry. `take_read` models extent return and frees the range entry.
    #[test]
    fn behind_a_storm_of_failed_reads_each_object_whose_read_fails_twice_leaves() {
        let failed = FailedWrites::new();
        let place = |n: u64| span(1_000 + n, 1);
        let fails = |n: u64| failed.record_read(place(n), object(n), ReadFault::Check);
        let leaves = |between: Option<u64>| {
            let (at, bits, slot, _) = failed.leaving(0)?;
            failed.left(at, bits);
            between.map(fails);
            assert!(failed.take_read(place(slot as u64)).is_some(), "{slot}");
            Some(slot as u64)
        };
        let mut storm = 0..;
        for _ in 0..4 * FAILED_WRITE_LIMIT {
            leaves(storm.next());
            storm.by_ref().take(3).for_each(|n| _ = fails(n));
        }
        let behind = storm.next().unwrap();
        assert!(!fails(behind), "premise: the storm filled the table");
        let named = behind + 1..behind + 301;
        let mut left = Vec::new();
        for n in named.clone() {
            while leaves(None).is_some() {}
            fails(n);
            left.extend(std::iter::from_fn(|| leaves(None)));
        }
        assert_eq!(
            left,
            named.collect::<Vec<_>>(),
            "a table that keeps a read's range without its object ends the storm as 64 ranges, and no object leaves"
        );
    }

    #[test]
    fn a_failed_write_s_range_takes_the_entry_that_a_read_could_not_pair() {
        let failed = FailedWrites::new();
        for n in 0..31 {
            assert!(
                failed.record_read(span(1_000 + n, 1), object(n), ReadFault::Check),
                "{n}"
            );
        }
        assert!(failed.record(span(10, 4)));
        assert!(!failed.record_read(span(2_000, 1), object(40), ReadFault::Check));
        assert!(
            failed.record(span(20, 4)),
            "a table that keeps the read's range in its last entry drops this write's range"
        );
        for n in 41..50 {
            assert!(
                !failed.record_read(span(2_000 + n, 1), object(n), ReadFault::Check),
                "{n}"
            );
        }
        assert!(failed.take(span(10, 4)), "the first write's range stands");
        assert!(failed.take(span(20, 4)), "the second write's range stands");
    }
}

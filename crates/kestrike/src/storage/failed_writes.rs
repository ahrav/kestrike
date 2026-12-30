//! When `record` claims an entry, `FailedWrites` retains the failed write's unit range until service returns an overlapping extent.
//! When a read command fails twice the same way, a successful `record_read` marks its object for eviction. For [`ReadFault::Check`] and [`ReadFault::Place`] it also records the command's unit range, which `take_read` clears when service returns an overlapping extent.
//!
//! The writer holds the slot's counted write right through `record`, and the reader holds its counted read right through `record_read`. After service observes a zero count, it holds the pool gate during `take` and `take_read`. This synchronization must make the recorder's relaxed stores visible to `take` and `take_read`.
//!
//! Invariants:
//! - A free entry is zero until a recorder first takes it and [`CLEARED`] from its first clear on. Each recorder takes the first free entry from the front, or the entry of a mark, so every entry behind a zero one is zero: the walks of a return and of a maintenance call end at the first zero, and on a volume whose commands never failed that is the first entry.
//! - A recorder that passes an entry over saw it taken, and its counted right orders that sight before the walk that must find its own entry.
//! - A recorded entry holds the bits of a locator of at least one unit, which are nonzero.
//! - `record` tries to claim a free entry by compare-exchange before it tries to replace a mark, and `take` clears an entry it read, so each clear removes the range its take matched.
//! - When `record_read` returns `true`, entries hold both the read range and its object. If `record_read` inserts the `READ`-tagged range and then fails to record the object, it clears that range. Failed write ranges remain available for `take`.
//! - A mark carries [`PLACE`] alone of the three tag bits, so it is nonzero and differs from every range and every object entry. `take` and `take_read` skip it.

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
const TAGS: u64 = READ | PLACE | OBJECT;
/// An entry that a clear freed: the mark of a unit that no volume reaches, which no walk takes for a range, an object or the mark of a unit it asks for.
const CLEARED: u64 = PLACE | SLOT;
/// A mark holds its unit in the bits below the tags and, from this bit up, the low 24 bits of the tick at which `record_read` wrote it.
const TICK_SHIFT: u32 = 40;
const TICK: u64 = (1 << 24) - 1;
/// The owner's poll supplies `now` in microseconds; one tick spans `2^20` microseconds (about 1.05 s).
const TICK_UNITS: u32 = 20;
/// The least age in ticks at which a mark's unit counts as failed again.
const APART: u64 = 4;
/// The least age in ticks at which another unit's mark can take a mark's entry.
const KEEP: u64 = 64;

/// The second failed read of one command determines how the pool handles the command's units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadFault {
    /// The device ended the second read short of the command's length or with a status other than Unrecovered Read Error. On eviction for a path fault, the pool returns the object's units to the free set.
    Path,
    /// The second read returns the same bytes that failed the first read's check. The pool offers the units to the hold set.
    Check,
    /// The device ended the second read with Unrecovered Read Error. The pool keeps the units out of the free set while the volume stays attached.
    Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failed {
    Read(ReadFault),
    Write,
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

    /// The words of the entries that a recorder ever took, from the front.
    fn taken(&self) -> impl Iterator<Item = u64> + '_ {
        let words = self
            .ranges
            .iter()
            .map(|entry| entry.load(Ordering::Relaxed));
        words.take_while(|&bits| bits != 0)
    }

    /// `record` claims a free entry, or else an entry that holds a mark. It returns false and discards `span` if both attempts fail.
    ///
    /// The caller holds a counted write right of the incarnation that owns `span`'s units through the call.
    pub(crate) fn record(&self, span: ExtentLocator) -> bool {
        debug_assert!(span.len_units() > 0, "a write command covers a unit");
        let bits = span.bits();
        self.claims(bits, false) || self.claims(bits, true)
    }

    fn claims(&self, bits: u64, marks: bool) -> bool {
        self.ranges.iter().any(|entry| {
            let seen = entry.load(Ordering::Relaxed);
            (if marks { is_mark(seen) } else { is_free(seen) })
                && (entry.compare_exchange(seen, bits, Ordering::Relaxed, Ordering::Relaxed))
                    .is_ok()
        })
    }

    pub(crate) fn has_two_free(&self) -> bool {
        let free = |entry: &&AtomicU64| is_free(entry.load(Ordering::Relaxed));
        self.ranges.iter().filter(free).nth(1).is_some()
    }

    pub(crate) fn begin_rewrite(&self, span: ExtentLocator) -> bool {
        let bits = span.bits();
        let first = self.claims(bits, false);
        let both = first && self.claims(bits, false);
        if first && !both {
            self.clear(bits);
        }
        both
    }

    pub(crate) fn end_rewrite(&self, span: ExtentLocator) {
        for _ in 0..2 {
            self.clear(span.bits());
        }
    }

    pub(crate) fn fail_rewrite(&self, span: ExtentLocator, object: AllocationId) {
        self.clear(span.bits());
        let _ = self.record(ExtentLocator::from_bits(named(object)));
    }

    /// Clears each recorded range that shares a unit with `extent` and returns whether one did.
    ///
    /// The caller holds the pool gate and returns `extent` from a slot whose count is zero.
    pub(crate) fn take(&self, extent: ExtentLocator) -> bool {
        self.take_where(extent).is_some()
    }

    /// Records the range `span` of a read and its `object` in two entries, and returns whether both stand.
    ///
    /// A failed pairing preserves preexisting entries. `record_read` clears the range only if the call inserted it and then failed to record `object`.
    /// For [`ReadFault::Path`] the one entry is the object's, and `record_read` records it only when [`Self::again`] returns true.
    ///
    /// `now` is the clock value of the poll that applied the command's terminal; a path fault alone reads it. The caller holds a counted read right of `object` through the call.
    pub(crate) fn record_read(
        &self,
        span: ExtentLocator,
        object: AllocationId,
        fault: ReadFault,
        now: u64,
    ) -> bool {
        let slot = object.slot().0 as u64;
        let named = named(object);
        let place = match fault {
            ReadFault::Path => {
                return slot <= SLOT
                    && self.again(span, now)
                    && (self.stands(named) || self.record(ExtentLocator::from_bits(named)));
            }
            ReadFault::Check => span.bits() | READ,
            ReadFault::Place => span.bits() | READ | PLACE,
        };
        let stood = self.stands(place);
        if slot > SLOT || !(stood || self.record(ExtentLocator::from_bits(place))) {
            return false;
        }
        let both = self.stands(named) || self.record(ExtentLocator::from_bits(named));
        if !both && !stood {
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
            entry.store(CLEARED, Ordering::Relaxed);
        }
    }

    /// `again` returns true when an entry holds a mark of `span`'s first unit whose age is [`APART`] ticks or more, and leaves that mark as it is.
    /// `again` returns false for a younger matching mark or a miss. On a miss, if the scan found a free entry or a mark at least [`KEEP`] ticks old, `again` tries once to insert the mark at the first such entry.
    ///
    /// The age is the tick of `now` minus the mark's tick, taken in the low 24 bits, so a true age reads as its remainder by `2^24` ticks.
    fn again(&self, span: ExtentLocator, now: u64) -> bool {
        let unit = span.start_unit() | PLACE;
        let tick = (now >> TICK_UNITS) & TICK;
        let mut room = None;
        for entry in &self.ranges {
            let bits = entry.load(Ordering::Relaxed);
            if is_free(bits) {
                room = room.or(Some((entry, bits)));
                continue;
            }
            if !is_mark(bits) {
                continue;
            }
            let age = tick.wrapping_sub(bits >> TICK_SHIFT) & TICK;
            if bits & !(TICK << TICK_SHIFT) == unit {
                return age >= APART;
            }
            if age >= KEEP {
                room = room.or(Some((entry, bits)));
            }
        }
        if let Some((entry, bits)) = room {
            let mark = unit | tick << TICK_SHIFT;
            let _ = entry.compare_exchange(bits, mark, Ordering::Relaxed, Ordering::Relaxed);
        }
        false
    }

    /// The caller holds the pool gate and returns `extent` from a slot whose count is zero.
    pub(crate) fn take_read(&self, extent: ExtentLocator) -> Option<Failed> {
        self.take_where(extent).map(|(any, all)| {
            if all & READ == 0 {
                Failed::Write
            } else if any & PLACE != 0 {
                Failed::Read(ReadFault::Place)
            } else {
                Failed::Read(ReadFault::Check)
            }
        })
    }

    pub(crate) fn leaving(&self, from: usize) -> Option<(usize, u64, usize, u32)> {
        let mut taken = self.taken().enumerate().skip(from);
        let (at, bits) = taken.find(|(_, bits)| bits & OBJECT != 0)?;
        let low = (bits >> 40) as u32 & INCARNATION;
        Some((at, bits, (bits & SLOT) as usize, low))
    }

    pub(crate) fn left(&self, at: usize, bits: u64) {
        if self.ranges[at].load(Ordering::Relaxed) == bits {
            self.ranges[at].store(CLEARED, Ordering::Relaxed);
        }
    }

    /// Whether an object waits whose last eviction met no replacing upload.
    pub(crate) fn asks(&self) -> bool {
        self.taken().any(|bits| bits & (OBJECT | RESTS) == OBJECT)
    }

    /// Records whether the last eviction of the object at `at` met an upload that replaces its key.
    pub(crate) fn tried(&self, at: usize, bits: u64, replacing: bool) {
        if self.ranges[at].load(Ordering::Relaxed) == bits {
            let rested = if replacing { RESTS } else { 0 };
            self.ranges[at].store(bits & !RESTS | rested, Ordering::Relaxed);
        }
    }

    /// `take_where` clears entries that share a unit with `extent` and satisfy `bits != 0 && bits & OBJECT == 0 && !is_mark(bits)`. It returns `Some((union, intersection))` over the cleared entries' bits, or `None` if none qualify.
    fn take_where(&self, extent: ExtentLocator) -> Option<(u64, u64)> {
        let (start, end) = bounds(extent);
        let mut taken = None;
        for entry in &self.ranges {
            let bits = entry.load(Ordering::Relaxed);
            if bits == 0 {
                break;
            }
            if bits & OBJECT != 0 || is_mark(bits) {
                continue;
            }
            let (low, high) = bounds(ExtentLocator::from_bits(bits));
            if low < end && start < high {
                entry.store(CLEARED, Ordering::Relaxed);
                let (any, all) = taken.unwrap_or((0, u64::MAX));
                taken = Some((any | bits, all & bits));
            }
        }
        taken
    }
}

fn named(object: AllocationId) -> u64 {
    let slot = object.slot().0 as u64;
    let low = u64::from(object.incarnation() & INCARNATION);
    OBJECT | (slot & SLOT) | (1 << 63) | (low << 40)
}

/// The mark that an entry of these bits can take: a range of units takes none.
fn rests(bits: u64) -> u64 {
    if bits & OBJECT != 0 { RESTS } else { 0 }
}

fn is_free(bits: u64) -> bool {
    bits == 0 || bits == CLEARED
}

fn is_mark(bits: u64) -> bool {
    bits & TAGS == PLACE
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

    /// Each road takes an entry behind 0 to 62 others, which then clear. The walks of a return and of a call find it
    /// where a clear that leaves zero, or a walk that ends short of the last entry taken, would hide it.
    #[test]
    fn a_return_and_a_call_find_an_entry_that_any_road_took_behind_entries_since_cleared() {
        let place = span(5_000, 1);
        for before in 0..FAILED_WRITE_LIMIT as u64 - 1 {
            let behind = |road: &dyn Fn(&FailedWrites) -> bool| {
                let failed = FailedWrites::new();
                (0..before).for_each(|unit| assert!(failed.record(span(unit, 1))));
                assert!(road(&failed), "behind {before}");
                (0..before).for_each(|unit| assert!(failed.take(span(unit, 1)), "{unit}"));
                failed
            };
            let names = |failed: &FailedWrites| failed.leaving(0).map(|(_, _, slot, _)| slot);
            assert!(behind(&|failed| failed.record(place)).take(place));
            for fault in [ReadFault::Check, ReadFault::Place] {
                let failed = behind(&|failed| failed.record_read(place, object(7), fault, 0));
                assert_eq!(names(&failed), Some(7), "{fault:?} behind {before}");
                assert!(failed.asks());
                assert_eq!(
                    failed.take_read(place),
                    Some(Failed::Read(fault)),
                    "behind {before}"
                );
            }
            let failed = behind(&|failed| {
                let path = |now| failed.record_read(place, object(7), ReadFault::Path, now);
                !path(0) && path(4 * T)
            });
            assert_eq!(names(&failed), Some(7), "a path behind {before}");
        }
    }

    #[test]
    fn a_rewrite_takes_two_entries_and_its_bad_end_gives_its_place_the_kind_of_a_failed_fill() {
        let failed = FailedWrites::new();
        for unit in 2..FAILED_WRITE_LIMIT as u64 {
            assert!(failed.record(span(unit, 1)), "{unit}");
        }
        let place = span(100, 3);
        assert!(failed.has_two_free() && failed.begin_rewrite(place));
        assert!(!failed.has_two_free());
        assert!(
            !failed.record(span(200, 1)),
            "both entries are the rewrite's"
        );
        assert_eq!(failed.leaving(0), None, "no object leaves while it is out");
        failed.end_rewrite(place);
        assert_eq!(failed.take_read(place), None, "a good end leaves no mark");
        assert!(failed.record(span(200, 1)));
        assert!(!failed.begin_rewrite(place), "one entry is free");
        assert_eq!(failed.take_read(place), None);
        assert!(failed.take(span(200, 1)));
        assert!(failed.begin_rewrite(place));
        failed.fail_rewrite(place, object(7));
        let left = failed.leaving(0).map(|(_, _, slot, low)| (slot, low));
        assert_eq!(left, Some((7, 1)), "a full table holds the object's entry");
        assert_eq!(failed.take_read(span(102, 1)), Some(Failed::Write));
    }

    #[test]
    fn a_read_that_finds_one_entry_free_records_neither_its_range_nor_its_object() {
        let failed = FailedWrites::new();
        for unit in 1..FAILED_WRITE_LIMIT as u64 {
            assert!(failed.record(span(unit, 1)), "{unit}");
        }
        assert!(!failed.record_read(span(100, 2), object(7), ReadFault::Check, 0));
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
        assert!(failed.record_read(span(100, 2), object(7), ReadFault::Check, 0));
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
        assert!(failed.record_read(span(100, 2), object(7), ReadFault::Check, 0));
        let (at, bits, ..) = failed.leaving(0).expect("the object asks to leave");
        failed.left(at, bits);
        for unit in 1..FAILED_WRITE_LIMIT as u64 {
            assert!(failed.record(span(unit, 1)), "{unit}");
        }
        assert!(
            !failed.record_read(span(100, 2), object(7), ReadFault::Check, 0),
            "the range stands and no entry is free for the object"
        );
        assert!(
            !failed.record(span(200, 1)),
            "the refused read left its range in its entry"
        );
        assert!(failed.take(span(1, 1)));
        assert!(failed.record_read(span(100, 2), object(7), ReadFault::Check, 0));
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
        let fails = |n: u64| failed.record_read(place(n), object(n), ReadFault::Check, 0);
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
                failed.record_read(span(1_000 + n, 1), object(n), ReadFault::Check, 0),
                "{n}"
            );
        }
        assert!(failed.record(span(10, 4)));
        assert!(!failed.record_read(span(2_000, 1), object(40), ReadFault::Check, 0));
        assert!(
            failed.record(span(20, 4)),
            "a table that keeps the read's range in its last entry drops this write's range"
        );
        for n in 41..50 {
            assert!(
                !failed.record_read(span(2_000 + n, 1), object(n), ReadFault::Check, 0),
                "{n}"
            );
        }
        assert!(failed.take(span(10, 4)), "the first write's range stands");
        assert!(failed.take(span(20, 4)), "the second write's range stands");
    }

    const T: u64 = 1 << 20;

    fn path(failed: &FailedWrites, unit: u64, slot: usize, now: u64) -> bool {
        let object = AllocationId::new(super::super::tables::SlotIndex(slot), 1);
        failed.record_read(span(unit, 4), object, ReadFault::Path, now)
    }

    fn leaving(failed: &FailedWrites) -> Vec<usize> {
        let mut slots = Vec::new();
        let mut from = 0;
        while let Some((at, _, slot, _)) = failed.leaving(from) {
            slots.push(slot);
            from = at + 1;
        }
        slots
    }

    #[test]
    fn a_path_fault_marks_its_object_from_the_failure_of_a_unit_four_ticks_behind_its_first() {
        let failed = FailedWrites::new();
        assert!(!path(&failed, 8, 1, 10 * T), "the first failure of unit 8");
        assert!(!path(&failed, 8, 1, 14 * T - 1), "three ticks behind it");
        assert_eq!(leaving(&failed), [0usize; 0]);
        assert!(path(&failed, 8, 1, 14 * T), "four ticks behind it");
        assert_eq!(leaving(&failed), [1]);
        assert!(
            !path(&failed, 12, 2, 14 * T),
            "the first failure of unit 12"
        );
        assert!(path(&failed, 8, 3, 15 * T), "the mark of unit 8 stands");
        assert_eq!(leaving(&failed), [1, 3]);
        assert_eq!(failed.take_read(span(0, 64)), None, "the units are free");
        assert!(!failed.take(span(0, 64)), "a take passes the marks");
        assert!(path(&failed, 12, 2, 18 * T), "which stand behind the takes");
    }

    #[test]
    fn marks_fill_the_array_and_a_range_or_an_object_takes_the_entry_of_one() {
        let failed = FailedWrites::new();
        let units = 0..FAILED_WRITE_LIMIT as u64;
        for unit in units.clone() {
            assert!(!path(&failed, unit * 4, unit as usize, 5 * T), "{unit}");
        }
        assert!(!path(&failed, 1000, 70, 5 * T), "every entry holds a mark");
        assert!(
            !path(&failed, 1000, 70, 9 * T),
            "the array dropped the mark"
        );
        assert!(failed.record(span(2000, 1)), "a failed write");
        let place = AllocationId::new(super::super::tables::SlotIndex(80), 1);
        assert!(failed.record_read(span(3000, 1), place, ReadFault::Place, 9 * T));
        let again = units.filter(|unit| path(&failed, unit * 4, *unit as usize, 9 * T));
        assert_eq!(
            again.count(),
            FAILED_WRITE_LIMIT - 3,
            "three marks gave way"
        );
        assert!(failed.take(span(2000, 1)));
        assert_eq!(
            failed.take_read(span(3000, 1)),
            Some(Failed::Read(ReadFault::Place))
        );
    }

    #[test]
    fn a_mark_keeps_its_entry_for_63_ticks_against_the_mark_of_another_unit() {
        let failed = FailedWrites::new();
        for unit in 0..FAILED_WRITE_LIMIT as u64 {
            assert!(!path(&failed, unit * 4, unit as usize, 0), "{unit}");
        }
        assert!(
            !path(&failed, 1000, 70, 63 * T),
            "every mark keeps its entry"
        );
        assert!(
            !path(&failed, 1000, 70, 67 * T),
            "tick 63 left no mark of it"
        );
        assert!(path(&failed, 1000, 70, 71 * T), "tick 67 took an old entry");
        let failed = FailedWrites::new();
        for unit in 0..FAILED_WRITE_LIMIT as u64 {
            assert!(!path(&failed, unit * 4, unit as usize, 0), "{unit}");
        }
        assert!(
            !path(&failed, 1000, 70, 64 * T),
            "a mark 64 ticks old gives way"
        );
        assert!(path(&failed, 1000, 70, 68 * T));
    }

    #[test]
    fn a_marks_age_is_the_difference_of_two_ticks_in_their_low_24_bits() {
        let failed = FailedWrites::new();
        let end = 1u64 << 24;
        assert!(!path(&failed, 8, 1, (end - 2) * T));
        assert!(
            !path(&failed, 8, 1, (end + 1) * T),
            "three ticks, over the end"
        );
        assert!(
            path(&failed, 8, 1, (end + 2) * T),
            "four ticks, over the end"
        );
        assert!(
            !path(&failed, 12, 2, u64::MAX),
            "the last tick of the clock"
        );
        assert!(
            path(&failed, 12, 2, 3 * T),
            "four ticks, over the clock's end"
        );
        assert!(!path(&failed, 16, 3, 5 * T));
        assert!(
            !path(&failed, 16, 3, (5 + end + 3) * T),
            "2^24 ticks read as none"
        );
        assert!(path(&failed, 16, 3, (5 + end + 4) * T));
    }
}

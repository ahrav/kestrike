//! `load_guard` passes a checkpoint of at most `n_max` entries with distinct keys,
//! distinct slots below `slot_count` and at least one extent each, whose extents have positive length, lie
//! inside `[payload_start, payload_end)`, are pairwise disjoint and total at most the payload minus the
//! reserve. `guarded_load` returns `Warm(entries)` when the guard passes, and otherwise `Cold` with one
//! `Evict { cause: Refused }` per entry in order and then `Alarm { refusal }`.
//!
//! The checkpoint of every test is the same three entries: seven units in four extents, two of which touch
//! another extent without sharing a unit. The sibling loads it warm, unchanged and with no event, at a
//! capacity of exactly seven units. Each test changes one thing that breaks one rule and judges two
//! results: `load_guard` returns that rule's `LoadRefusal`, and `guarded_load` returns `Cold` with the
//! entries as given, whose events are one `Evict { cause: Refused }` per entry in checkpoint order and then
//! one `Alarm` naming the refusal.

use super::capture::CaptureEntry;
use super::capture_tests::{entry, limits};
use super::{
    EvictCause, GuardedLoad, LoadEvent, LoadLimits, LoadRefusal, guarded_load, load_guard,
};
use crate::storage::extent::ExtentLocator;
use crate::storage::ledger::EngineBudget;

/// Units the checkpoint's extents total.
const UNITS: u64 = 7;

#[unit_fixture]
fn extent(start: u64, len: u32) -> u64 {
    ExtentLocator::new(start, len).unwrap().bits()
}

#[unit_fixture]
/// Three entries in slots 0, 3 and 5 with distinct keys. Their extents are `[10, 11)`, `[11, 12)`, and
/// `[20, 24)` with `[24, 25)`: the second touches the first and the fourth touches the third.
fn checkpoint() -> Vec<CaptureEntry> {
    let mut last = entry(5, 1, 24);
    last.extents.insert(0, extent(20, 4));
    vec![entry(0, 1, 10), entry(3, 1, 11), last]
}

#[unit_fixture]
/// The helper's limits with a reserve that leaves `capacity` units for extents.
fn limits_of(capacity: u64) -> LoadLimits {
    let limits = limits();
    LoadLimits {
        reserve_units: limits.payload_end - limits.payload_start - capacity,
        ..limits
    }
}

#[unit_fixture]
/// What a cold load of `entries` refused for `refusal` reports.
fn cold_events(entries: &[CaptureEntry], refusal: LoadRefusal) -> Vec<LoadEvent> {
    let evictions = entries.iter().map(|e| LoadEvent::Evict {
        allocation: e.allocation,
        cause: EvictCause::Refused,
    });
    evictions.chain([LoadEvent::Alarm { refusal }]).collect()
}

#[unit_fixture]
/// Asserts that the guard refuses `entries` under `limits` with `refusal` and that the load returns cold
/// with the events of [`cold_events`].
#[track_caller]
fn assert_cold(entries: Vec<CaptureEntry>, limits: LoadLimits, refusal: LoadRefusal, rule: &str) {
    let budget = EngineBudget::unlimited();
    assert_eq!(
        load_guard(&entries, limits, &budget),
        Err(refusal),
        "the guard refuses {rule}"
    );
    let load = guarded_load(entries.clone(), limits, &budget);
    assert_eq!(
        load.events().collect::<Vec<_>>(),
        cold_events(&entries, refusal),
        "a load refused for {rule} evicts every entry in order, then alarms"
    );
    assert_eq!(
        load,
        GuardedLoad::Cold { entries, refusal },
        "a load refused for {rule} returns cold with the entries as given"
    );
}

/// The checkpoint with no fault passes the guard and loads warm, unchanged and with no event, when the
/// capacity is exactly its seven units: extents that only touch are disjoint.
#[test]
fn the_checkpoint_without_a_fault_loads_warm_with_no_event() {
    let budget = EngineBudget::unlimited();
    for limits in [limits(), limits_of(UNITS)] {
        assert_eq!(
            load_guard(&checkpoint(), limits, &budget),
            Ok(()),
            "the guard passes a checkpoint that keeps every rule"
        );
        let load = guarded_load(checkpoint(), limits, &budget);
        assert_eq!(
            load.events().collect::<Vec<_>>(),
            Vec::new(),
            "a warm load reports no event"
        );
        assert_eq!(
            load,
            GuardedLoad::Warm(checkpoint()),
            "a warm load returns the entries unchanged"
        );
    }
}

/// Two entries with one key are refused `Key`.
#[test]
fn two_entries_with_one_key_load_cold() {
    let mut entries = checkpoint();
    entries[2].key = entries[0].key;
    assert_cold(entries, limits(), LoadRefusal::Key, "a shared key");
}

/// Two entries in one slot are refused `Slot`, whatever their incarnations.
#[test]
fn two_entries_with_one_slot_load_cold() {
    for incarnation in [1, 2] {
        let mut entries = checkpoint();
        entries[2].allocation = (entries[0].slot() as u64) << 32 | incarnation;
        assert_eq!(entries[2].slot(), entries[0].slot());
        assert_cold(entries, limits(), LoadRefusal::Slot, "a shared slot");
    }
    // The shared slot is refused wherever the two entries sit in the checkpoint.
    let mut entries = checkpoint();
    entries[1].allocation = (entries[2].slot() as u64) << 32 | 9;
    assert_cold(entries, limits(), LoadRefusal::Slot, "a shared slot");
}

/// An entry whose slot is `slot_count` is refused `Slot`; the slot below it loads warm.
#[test]
fn a_slot_at_the_slot_count_loads_cold() {
    let limits = limits();
    let budget = EngineBudget::unlimited();
    let mut entries = checkpoint();
    entries[1].allocation = (limits.slot_count as u64 - 1) << 32 | 1;
    assert_eq!(load_guard(&entries, limits, &budget), Ok(()));
    entries[1].allocation = (limits.slot_count as u64) << 32 | 1;
    assert_cold(entries, limits, LoadRefusal::Slot, "a slot at `slot_count`");
}

/// An entry with no extent, an extent of zero length, and an extent outside the payload area at either end
/// are each refused `Bounds`.
#[test]
fn an_entry_with_a_bad_extent_loads_cold() {
    let mut entries = checkpoint();
    entries[1].extents.clear();
    assert_cold(
        entries,
        limits(),
        LoadRefusal::Bounds,
        "an entry with no extent",
    );

    let mut entries = checkpoint();
    entries[1].extents[0] = extent(11, 0);
    assert_cold(
        entries,
        limits(),
        LoadRefusal::Bounds,
        "an extent of zero length",
    );

    let limits = limits();
    let budget = EngineBudget::unlimited();
    // The last unit of the payload area is inside it; one unit further is outside.
    let mut entries = checkpoint();
    entries[1].extents[0] = extent(limits.payload_end - 1, 1);
    assert_eq!(load_guard(&entries, limits, &budget), Ok(()));
    entries[1].extents[0] = extent(limits.payload_end, 1);
    assert_cold(
        entries,
        limits,
        LoadRefusal::Bounds,
        "an extent that starts at `payload_end`",
    );

    let mut entries = checkpoint();
    entries[2].extents[0] = extent(limits.payload_end - 3, 4);
    assert_cold(
        entries,
        limits,
        LoadRefusal::Bounds,
        "an extent that ends past `payload_end`",
    );

    // With the payload area starting at unit 11, the first entry's extent `[10, 11)` lies below it.
    let raised = LoadLimits {
        payload_start: 11,
        ..limits
    };
    let mut kept = checkpoint();
    kept.remove(0);
    assert_eq!(load_guard(&kept, raised, &budget), Ok(()));
    assert_cold(
        checkpoint(),
        raised,
        LoadRefusal::Bounds,
        "an extent that starts below `payload_start`",
    );
}

/// Two extents that cover a common unit are refused `Overlap`, in two entries and in one.
#[test]
fn two_extents_that_cover_a_common_unit_load_cold() {
    let mut entries = checkpoint();
    entries[1].extents[0] = extent(10, 1);
    assert_cold(
        entries,
        limits(),
        LoadRefusal::Overlap,
        "two entries that own one unit",
    );

    let mut entries = checkpoint();
    entries[1].extents[0] = extent(23, 1);
    assert_cold(
        entries,
        limits(),
        LoadRefusal::Overlap,
        "an extent inside another entry's extent",
    );

    let mut entries = checkpoint();
    entries[2].extents[1] = extent(23, 2);
    assert_cold(
        entries,
        limits(),
        LoadRefusal::Overlap,
        "two extents of one entry that share a unit",
    );
}

/// A unit total one above `payload_end - payload_start - reserve_units` is refused `Units`.
#[test]
fn a_unit_total_above_the_capacity_loads_cold() {
    assert_cold(
        checkpoint(),
        limits_of(UNITS - 1),
        LoadRefusal::Units,
        "a unit total above the capacity",
    );

    // One more unit, disjoint from every other extent, exceeds a capacity the checkpoint filled.
    let mut entries = checkpoint();
    entries[1].extents[0] = extent(11, 2);
    assert_cold(
        entries,
        limits_of(UNITS),
        LoadRefusal::Units,
        "a unit total above the capacity",
    );
}

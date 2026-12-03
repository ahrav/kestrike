//! The decoder assigns `Saved` to refusals caused by malformed or inconsistent saved state, and `Limit` to refusals
//! of saved state outside `LoadLimits`. The decoder assigns `Limit` when each failed unit verifies under the other
//! block-write encoding.

use super::LoadCause::{Limit, Saved};
use super::checkpoint::{Counted, SlotLoad, UNIT_LEN, encode, encode_counted};
use super::checkpoint_tests::{Fed, checkpoint, entries, limits};
use super::delta::Record;
use super::delta_tests::wide;
use super::{CaptureEntry, LoadCause, LoadLimits, LoadRefusal};
use crate::storage::IO_UNIT;
use crate::storage::device::BlockWrite;
use crate::storage::extent::ExtentLocator;
use crate::storage::geometry::DIRECT_UNITS;
use crate::storage::record::Crc32c;

type Verdict = (Result<(), LoadRefusal>, Option<LoadCause>);

fn loaded(mut fed: Fed, units: &[Box<[u8; UNIT_LEN]>]) -> SlotLoad {
    for (at, unit) in units.iter().enumerate() {
        fed.land(at, &unit[..]);
    }
    fed.finish()
}

fn fed(fed: Fed, units: &[Box<[u8; UNIT_LEN]>]) -> Verdict {
    let load = loaded(fed, units);
    (load.verdict, load.cause)
}

fn landed(units: &[Box<[u8; UNIT_LEN]>], limits: LoadLimits) -> Verdict {
    fed(Fed::under(units.len(), limits, 4), units)
}

fn caused(entries: &[CaptureEntry], limits: LoadLimits) -> Verdict {
    let units = encode(Crc32c::detect(), checkpoint(5), entries, u32::MAX).unwrap();
    landed(&units, limits)
}

fn suffixed(insert: CaptureEntry, limits: LoadLimits) -> Verdict {
    let units = encode(Crc32c::detect(), checkpoint(5), &entries(3), u32::MAX).unwrap();
    let suffix = [Record::Insert(insert)];
    fed(Fed::with_suffix(units.len(), &suffix, limits), &units)
}

fn at(start: u64, units: u32) -> u64 {
    ExtentLocator::new(start, units).unwrap().bits()
}

fn edited(edit: impl FnOnce(&mut Vec<CaptureEntry>)) -> Vec<CaptureEntry> {
    let mut entries = entries(3);
    edit(&mut entries);
    entries
}

#[test]
fn each_guard_rule_of_the_slot_refuses_with_its_class() {
    let count = limits().slot_count as u64;
    let cases: [(&str, Vec<CaptureEntry>, LoadLimits, LoadRefusal, LoadCause); 14] = [
        (
            "shared key",
            edited(|e| e[1].key = e[0].key),
            limits(),
            LoadRefusal::Key,
            Saved,
        ),
        (
            "shared slot",
            edited(|e| e[1].allocation = e[0].allocation & !0xFFFF_FFFF | 7),
            limits(),
            LoadRefusal::Slot,
            Saved,
        ),
        (
            "slot at the count",
            edited(|e| e[2].allocation = count << 32 | 2),
            limits(),
            LoadRefusal::Slot,
            Limit,
        ),
        (
            "shape",
            edited(|e| e[2].tail = IO_UNIT as u16),
            limits(),
            LoadRefusal::Bounds,
            Saved,
        ),
        (
            "empty extent",
            edited(|e| e[2].extents = vec![at(128, 0)]),
            limits(),
            LoadRefusal::Bounds,
            Saved,
        ),
        (
            "an extent longer than a direct extent, inside the payload",
            edited(|e| e[2].extents = vec![at(128, DIRECT_UNITS + 1)]),
            limits(),
            LoadRefusal::Bounds,
            Saved,
        ),
        (
            "a last record of one byte",
            edited(|e| e[2].tail = 1),
            limits(),
            LoadRefusal::Bounds,
            Limit,
        ),
        (
            "a last record of one byte beside an empty extent",
            edited(|e| {
                e[2].tail = 1;
                e[1].extents = vec![at(64, 0)];
            }),
            limits(),
            LoadRefusal::Bounds,
            Saved,
        ),
        (
            "two entries on one slot at the count",
            edited(|e| {
                e[1].allocation = count << 32 | 1;
                e[2].allocation = count << 32 | 2;
            }),
            limits(),
            LoadRefusal::Slot,
            Limit,
        ),
        (
            "past the payload end",
            entries(3),
            LoadLimits {
                payload_end: 129,
                ..limits()
            },
            LoadRefusal::Bounds,
            Limit,
        ),
        (
            "below the payload start",
            entries(3),
            LoadLimits {
                payload_start: 1,
                ..limits()
            },
            LoadRefusal::Bounds,
            Limit,
        ),
        (
            "entries past the cap",
            entries(3),
            LoadLimits {
                n_max: 2,
                ..limits()
            },
            LoadRefusal::Entries,
            Limit,
        ),
        (
            "units past the capacity",
            entries(3),
            LoadLimits {
                reserve_units: limits().payload_end - 2,
                ..limits()
            },
            LoadRefusal::Units,
            Limit,
        ),
        (
            "overlap",
            edited(|e| e[1].extents = e[0].extents.clone()),
            limits(),
            LoadRefusal::Overlap,
            Saved,
        ),
    ];
    for (name, entries, limits, refusal, cause) in cases {
        assert_eq!(
            caused(&entries, limits),
            (Err(refusal), Some(cause)),
            "{name}"
        );
    }
}

#[test]
fn a_final_set_past_the_entry_cap_or_the_capacity_reads_limit() {
    let (insert, held) = (
        wide(5, 512, 1),
        limits().payload_end - limits().payload_start,
    );
    let capped = LoadLimits {
        n_max: 3,
        ..limits()
    };
    let full = LoadLimits {
        reserve_units: held - 6,
        ..limits()
    };
    assert_eq!(caused(&entries(3), capped), (Ok(()), None));
    assert_eq!(caused(&entries(3), full), (Ok(()), None));
    assert_eq!(suffixed(insert.clone(), limits()), (Ok(()), None));
    assert_eq!(
        suffixed(insert.clone(), capped),
        (Err(LoadRefusal::Entries), Some(Limit))
    );
    assert_eq!(
        suffixed(insert, full),
        (Err(LoadRefusal::Units), Some(Limit))
    );
}

#[test]
fn an_inconsistent_slot_is_saved_unless_the_limits_fail_their_own_check() {
    let ours = encode(Crc32c::detect(), checkpoint(5), &entries(60), u32::MAX).unwrap();
    let longer = encode(Crc32c::detect(), checkpoint(5), &entries(100), u32::MAX).unwrap();
    let mut mixed = ours.clone();
    mixed[0] = longer[0].clone();
    let invalid = LoadLimits {
        record_chunk_len: 0,
        ..limits()
    };
    assert_eq!(
        landed(&mixed, limits()),
        (Err(LoadRefusal::StaleWrite), Some(Saved))
    );
    assert_eq!(
        landed(&mixed, invalid),
        (Err(LoadRefusal::StaleWrite), None)
    );
    assert_eq!(landed(&ours, invalid), (Err(LoadRefusal::Limits), None));
    assert_eq!(landed(&ours, limits()), (Ok(()), None));
}

#[test]
fn failed_units_that_leave_no_entry_read_limit_only_when_each_verifies_under_the_other_encoding() {
    let crc = Crc32c::detect();
    let entries = entries(60);
    let slot = |write: BlockWrite, capture: u32| {
        let members = (&entries[..], Counted::of(&entries));
        let seal = (crc, write);
        encode_counted(
            seal,
            checkpoint(capture),
            members,
            u32::MAX,
            &mut Vec::new(),
        )
        .unwrap()
    };
    let read = |by: BlockWrite, units: &[Box<[u8; UNIT_LEN]>]| {
        let reader = match by {
            BlockWrite::Atomic => Fed::new(units.len(), 4),
            BlockWrite::Sealed => Fed::of_sectored(units.len(), 5),
        };
        let load = loaded(reader, units);
        assert_eq!((load.verdict, load.cause), (Ok(()), None), "{by:?}");
        let damage = load
            .damage
            .map(|damage| (damage.failed.clone(), damage.cause()));
        (load.slot_found, damage)
    };
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let units = slot(write, 5);
        assert!(units.len() > 2, "premise: {write:?} fills two data units");
        let all: Vec<u32> = (0..units.len() as u32).collect();
        let mut flipped = units.clone();
        flipped[2][UNIT_LEN - 1] ^= 0x01;
        assert_eq!(read(write, &units), (60, None), "{write:?}: its own reader");
        assert_eq!(
            read(write.other(), &units),
            (0, Some((all.clone(), Limit))),
            "{write:?}: whole units under the other reader"
        );
        assert_eq!(
            read(write.other(), &flipped),
            (0, Some((all.clone(), Saved))),
            "{write:?}: one unit fails its chunk crc under both encodings"
        );
        assert_eq!(
            read(write.other(), &slot(write, 6)),
            (0, Some((all, Saved))),
            "{write:?}: units of another capture"
        );
    }
}

#[test]
fn a_shared_slot_beside_a_slot_at_the_count_reads_saved() {
    let count = limits().slot_count as u64;
    let entries = edited(|e| {
        e[1].allocation = e[0].allocation & !0xFFFF_FFFF | 7;
        e[2].allocation = count << 32 | 2;
    });
    assert_eq!(
        caused(&entries, limits()),
        (Err(LoadRefusal::Slot), Some(Saved))
    );
}

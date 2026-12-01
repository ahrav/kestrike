//! The decoder assigns `Saved` to refusals caused by malformed or inconsistent saved state, and `Limit` to refusals
//! of saved state outside `LoadLimits`.

use super::LoadCause::{Limit, Saved};
use super::checkpoint::{UNIT_LEN, encode};
use super::checkpoint_tests::{Fed, checkpoint, entries, limits};
use super::{CaptureEntry, LoadCause, LoadLimits, LoadRefusal};
use crate::storage::IO_UNIT;
use crate::storage::extent::ExtentLocator;
use crate::storage::record::Crc32c;

type Verdict = (Result<(), LoadRefusal>, Option<LoadCause>);

fn landed(units: &[Box<[u8; UNIT_LEN]>], limits: LoadLimits) -> Verdict {
    let mut fed = Fed::under(units.len(), limits, 4);
    for (at, unit) in units.iter().enumerate() {
        fed.land(at, &unit[..]);
    }
    let load = fed.finish();
    (load.verdict, load.cause)
}

fn caused(entries: &[CaptureEntry], limits: LoadLimits) -> Verdict {
    let units = encode(Crc32c::detect(), checkpoint(5), entries, u32::MAX).unwrap();
    landed(&units, limits)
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
    let cases: [(&str, Vec<CaptureEntry>, LoadLimits, LoadRefusal, LoadCause); 10] = [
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

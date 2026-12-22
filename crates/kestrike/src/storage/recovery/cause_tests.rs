//! The decoder assigns `Saved` to refusals caused by malformed or inconsistent saved state, and `Limit` to refusals
//! of saved state outside `LoadLimits`. The decoder assigns `Limit` when each failed unit verifies under the other
//! block-write encoding.

use super::LoadCause::{Limit, Saved};
use super::checkpoint::{
    Counted, ROW_LEN, SlotLoad, UNIT_LEN, UnitDamage, encode, encode_counted, layout, rows,
};
use super::checkpoint_tests::{Fed, SESSION, canonical, checkpoint, entries, limits, reseal};
use super::delta::Record;
use super::delta_tests::wide;
use super::sector::{WriteId, stamp, stamped};
use super::{CaptureEntry, GuardedLoad, LoadCause, LoadLimits, LoadRefusal};
use crate::failover::records::UNIT_ENTRIES;
use crate::storage::IO_UNIT;
use crate::storage::device::BlockWrite;
use crate::storage::extent::ExtentLocator;
use crate::storage::geometry::DIRECT_UNITS;
use crate::storage::record::{Crc32c, ExtentPosition, RecordIdentity, encode_header};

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

#[unit_fixture]
fn caused(entries: &[CaptureEntry], limits: LoadLimits) -> Verdict {
    let load = slot_load(entries, limits);
    (load.verdict, load.cause)
}

#[unit_fixture]
fn slot_load(entries: &[CaptureEntry], limits: LoadLimits) -> SlotLoad {
    let units = encode(Crc32c::detect(), checkpoint(5), entries, u32::MAX).unwrap();
    loaded(Fed::under(units.len(), limits, 4), &units)
}

fn suffixed(insert: CaptureEntry, limits: LoadLimits) -> Verdict {
    let load = suffix_load(insert, limits);
    (load.verdict, load.cause)
}

fn suffix_load(insert: CaptureEntry, limits: LoadLimits) -> SlotLoad {
    let units = encode(Crc32c::detect(), checkpoint(5), &entries(3), u32::MAX).unwrap();
    let suffix = [Record::Insert(insert)];
    loaded(Fed::with_suffix(units.len(), &suffix, limits), &units)
}

fn at(start: u64, units: u32) -> u64 {
    ExtentLocator::new(start, units).unwrap().bits()
}

#[unit_fixture]
fn reader(by: BlockWrite, units: usize) -> Fed {
    match by {
        BlockWrite::Atomic => Fed::new(units, 4),
        BlockWrite::Sealed => Fed::of_sectored(units, 5),
    }
}

#[unit_fixture]
fn slot(write: BlockWrite, entries: &[CaptureEntry]) -> Vec<Box<[u8; UNIT_LEN]>> {
    let members = (entries, Counted::of(entries));
    let seal = (Crc32c::detect(), write);
    encode_counted(seal, checkpoint(5), members, u32::MAX, &mut Vec::new()).unwrap()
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
        let load = slot_load(&entries, limits);
        assert_eq!(
            (load.verdict, load.cause, load.refused_by_final_set()),
            (Err(refusal), Some(cause), false),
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

/// `refused_by_final_set()` returns `true` only when the slot fits both limits and the final set exceeds the entry or
/// unit limit.
#[test]
fn a_refusal_by_the_final_set_s_rules_alone_reads_refused_by_the_final_set() {
    let held = limits().payload_end - limits().payload_start;
    let marked = |limits| {
        let load = suffix_load(wide(5, 512, 1), limits);
        (load.verdict, load.refused_by_final_set())
    };
    let capped = |n_max| LoadLimits { n_max, ..limits() };
    let full = |capacity| LoadLimits {
        reserve_units: held - capacity,
        ..limits()
    };
    assert_eq!(marked(limits()), (Ok(()), false));
    assert_eq!(marked(capped(3)), (Err(LoadRefusal::Entries), true));
    assert_eq!(marked(full(6)), (Err(LoadRefusal::Units), true));
    assert_eq!(
        marked(capped(2)),
        (Err(LoadRefusal::Entries), false),
        "three slot entries pass a cap of two"
    );
    assert_eq!(
        marked(full(5)),
        (Err(LoadRefusal::Units), false),
        "the slot's own six units pass a capacity of five"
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
    let suffix = [Record::Insert(wide(60, 4096, 1))];
    let capped = |units: &[Box<[u8; UNIT_LEN]>]| {
        let limits = LoadLimits {
            n_max: 60,
            ..limits()
        };
        let load = loaded(Fed::with_suffix(units.len(), &suffix, limits), units);
        (load.verdict, load.refused_by_final_set())
    };
    assert_eq!(
        capped(&ours),
        (Err(LoadRefusal::Entries), true),
        "sixty slot entries and one insert pass a cap of sixty"
    );
    assert_eq!(
        capped(&mixed),
        (Err(LoadRefusal::StaleWrite), false),
        "the inconsistent slot outranks the final set's limit"
    );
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
    let reader = |by: BlockWrite, units: usize| match by {
        BlockWrite::Atomic => Fed::new(units, 4),
        BlockWrite::Sealed => Fed::of_sectored(units, 5),
    };
    let outcome = |by: BlockWrite, load: SlotLoad| {
        assert_eq!((load.verdict, load.cause), (Ok(()), None), "{by:?}");
        let damage = load
            .damage
            .map(|damage| (damage.failed.clone(), damage.cause()));
        (load.slot_found, damage)
    };
    let read = |by: BlockWrite, units: &[Box<[u8; UNIT_LEN]>]| {
        outcome(by, loaded(reader(by, units.len()), units))
    };
    let read_window = |by: BlockWrite, units: &[Box<[u8; UNIT_LEN]>]| {
        let mut fed = reader(by, units.len());
        fed.land_window(0, units);
        outcome(by, fed.finish())
    };
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let units = slot(write, 5);
        assert!(units.len() > 2, "premise: {write:?} fills two data units");
        let all: Vec<u32> = (0..units.len() as u32).collect();
        let mut flipped = units.clone();
        flipped[1][UNIT_LEN - 1] ^= 0x01;
        assert_eq!(read(write, &units), (60, None), "{write:?}: its own reader");
        assert_eq!(
            read(write.other(), &units),
            (0, Some((all.clone(), Limit))),
            "{write:?}: whole units under the other reader"
        );
        assert_eq!(
            read_window(write.other(), &flipped),
            (0, Some((all.clone(), Saved))),
            "{write:?}: one window whose unit 1 fails its chunk crc under both encodings ahead of a whole unit 2"
        );
        assert_eq!(
            read(write.other(), &slot(write, 6)),
            (0, Some((all, Saved))),
            "{write:?}: units of another capture"
        );
    }
}

/// A failed unit counts as of the other block-write encoding only where that encoding's unit decoder accepts it. An
/// Atomic data unit whose header and chunk crc hold over a row with a nonzero reserved word fails both decoders, so a
/// Sealed reader records the damage `Saved`.
#[test]
fn a_unit_whose_content_fails_the_other_encodings_decoder_reads_saved() {
    let whole = encode(Crc32c::detect(), checkpoint(5), &entries(3), u32::MAX).unwrap();
    assert_eq!(whole.len(), 2, "premise: unit 0 and one data unit");
    let reserved = layout().1.header_bytes() + 8 + ROW_LEN - 8;
    let mut malformed = whole.clone();
    assert_eq!(
        malformed[1][reserved..reserved + 8],
        [0; 8],
        "premise: the first row's last word is zero as encoded"
    );
    malformed[1][reserved] = 1;
    reseal(&mut malformed[1], 1);
    let read = |by: BlockWrite, units: &[Box<[u8; UNIT_LEN]>]| {
        let reader = match by {
            BlockWrite::Atomic => Fed::new(units.len(), 4),
            BlockWrite::Sealed => Fed::of_sectored(units.len(), 5),
        };
        let damage = loaded(reader, units).damage.expect("a unit failed");
        (damage.first, damage.failed.clone(), damage.cause())
    };
    assert_eq!(
        read(BlockWrite::Atomic, &malformed),
        (UnitDamage::Content { unit: 1 }, vec![1], Saved),
        "premise: the unit passes the Atomic header and chunk crc and fails its row"
    );
    let (_, failed, cause) = read(BlockWrite::Sealed, &whole);
    assert_eq!(
        (failed, cause),
        (vec![0, 1], Limit),
        "whole Atomic units under the Sealed reader"
    );
    let (_, failed, cause) = read(BlockWrite::Sealed, &malformed);
    assert_eq!(
        (failed, cause),
        (vec![0, 1], Saved),
        "the malformed Atomic unit under the Sealed reader"
    );
    let crc = Crc32c::detect();
    let slot = |write: BlockWrite, count: usize| {
        let entries = entries(count);
        let members = (&entries[..], Counted::of(&entries));
        encode_counted(
            (crc, write),
            checkpoint(5),
            members,
            u32::MAX,
            &mut Vec::new(),
        )
        .unwrap()
    };
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let mut mixed = slot(write, 60);
        let all: Vec<u32> = (0..mixed.len() as u32).collect();
        let (_, failed, cause) = read(write.other(), &mixed);
        assert_eq!((failed, cause), (all.clone(), Limit), "{write:?}: whole");
        mixed[0] = slot(write, 100)[0].clone();
        let (_, failed, cause) = read(write.other(), &mixed);
        assert_eq!(
            (failed, cause),
            (all, Saved),
            "{write:?}: unit 0 of a longer slot records another unit count than the store names"
        );
    }
}

/// A Sealed unit whose header and chunk crc hold over the sector stamps of another capture fails the Sealed unit
/// decoder at its stamps, so an Atomic reader records the damage `Saved`.
#[test]
fn a_sealed_unit_stamped_by_another_capture_reads_saved_under_the_atomic_reader() {
    let crc = Crc32c::detect();
    let entries = entries(60);
    let members = (&entries[..], Counted::of(&entries));
    let seal = (crc, BlockWrite::Sealed);
    let mut units =
        encode_counted(seal, checkpoint(5), members, u32::MAX, &mut Vec::new()).unwrap();
    assert!(units.len() > 2, "premise: two data units");
    let all: Vec<u32> = (0..units.len() as u32).collect();
    let read = |by: BlockWrite, units: &[Box<[u8; UNIT_LEN]>]| {
        let reader = match by {
            BlockWrite::Atomic => Fed::new(units.len(), 4),
            BlockWrite::Sealed => Fed::of_sectored(units.len(), 5),
        };
        let damage = loaded(reader, units).damage.expect("a unit failed");
        (damage.first, damage.failed.clone(), damage.cause())
    };
    let (_, failed, cause) = read(BlockWrite::Atomic, &units);
    assert_eq!((failed, cause), (all.clone(), Limit), "whole Sealed units");
    let write = |capture: u64| WriteId {
        session: SESSION,
        sequence: capture << 32 | 1,
    };
    assert!(
        stamped(&units[1][..], write(5)),
        "premise: capture 5 stamped unit 1"
    );
    stamp(&mut units[1][..], write(6));
    let identity = RecordIdentity {
        key: units[1][16..48].try_into().unwrap(),
        allocation: write(5).sequence,
        session: SESSION,
        version: 5,
    };
    let layout = layout().1;
    encode_header(
        crc,
        &layout,
        &identity,
        ExtentPosition::FIRST,
        &mut units[1][..],
    )
    .unwrap();
    assert!(stamped(&units[1][..], write(6)) && !stamped(&units[1][..], write(5)));
    let start = layout.header_bytes();
    assert_eq!(
        u32::from_le_bytes(units[1][start - 8..start - 4].try_into().unwrap()),
        crc.checksum(&units[1][start..]),
        "premise: the header carries the crc of the restamped payload"
    );
    assert_eq!(
        read(BlockWrite::Sealed, &units),
        (UnitDamage::Chunk { unit: 1 }, vec![1], Saved),
        "premise: the Sealed reader passes the unit's header and refuses it behind its crc"
    );
    let (_, failed, cause) = read(BlockWrite::Atomic, &units);
    assert_eq!((failed, cause), (all, Saved), "the restamped unit");
}

#[test]
fn a_short_unit_ahead_of_the_last_under_the_other_encoding_reads_saved() {
    let read = |by: BlockWrite, units: &[Box<[u8; UNIT_LEN]>]| {
        let damage = loaded(reader(by, units.len()), units).damage;
        let damage = damage.expect("a unit failed");
        (damage.failed.clone(), damage.cause())
    };
    assert!(
        rows(&entries(3)) < UNIT_ENTRIES,
        "premise: three entries leave their one data unit short"
    );
    let mut nonfinal = Vec::new();
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let short = slot(write, &entries(3));
        assert_eq!(short.len(), 2, "premise: unit 0 and one data unit");
        assert_eq!(
            read(write.other(), &short),
            (vec![0, 1], Limit),
            "{write:?}: a short last unit"
        );
        let mut mixed = slot(write, &entries(60));
        assert_eq!(mixed.len(), 4, "premise: unit 1 stands ahead of the last");
        mixed[1] = short[1].clone();
        nonfinal.push((write, read(write.other(), &mixed)));
    }
    let all = vec![0, 1, 2, 3];
    assert_eq!(
        nonfinal,
        [
            (BlockWrite::Atomic, (all.clone(), Saved)),
            (BlockWrite::Sealed, (all, Saved))
        ],
        "the short unit as unit 1 of a longer slot, by the slot's encoding"
    );
}

#[test]
fn a_whole_unit_of_the_other_encoding_adds_no_row_to_its_window() {
    const ROWS: usize = UNIT_ENTRIES as usize;
    let mut entries: Vec<CaptureEntry> =
        (0..2 * ROWS).map(|at| wide(at, 8 * at as u64, 1)).collect();
    for at in 0..ROWS {
        entries[ROWS + at].allocation = entries[at].allocation;
    }
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let (own, other) = (slot(write, &entries), slot(write.other(), &entries));
        assert_eq!((own.len(), other.len()), (3, 3), "two full data units");
        let whole = loaded(reader(write, 3), &own);
        assert_eq!(
            (whole.verdict, whole.cause),
            (Err(LoadRefusal::Slot), Some(Saved)),
            "{write:?} premise: a routed row of unit 2 repeats a slot of unit 1"
        );
        let mixed = [own[0].clone(), own[1].clone(), other[2].clone()];
        let mut fed = reader(write, 3);
        fed.land_window(0, &mixed);
        let load = fed.finish();
        assert_eq!((load.verdict, load.cause), (Ok(()), None), "{write:?}");
        assert_eq!(
            load.load(),
            GuardedLoad::Warm(canonical(entries[..ROWS].to_vec())),
            "{write:?}: the entries of unit 1 alone"
        );
        let damage = load.damage.expect("unit 2 failed");
        assert_eq!(
            (damage.failed.clone(), damage.unread.clone(), damage.cause()),
            (vec![2], vec![], Limit),
            "{write:?}"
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

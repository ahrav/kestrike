//! A checkpoint whose unit 0 states the eviction hand carries each member's read mark in the member's first row.

use super::capture::{CaptureEntry, Captured};
use super::checkpoint::{
    Checkpoint, Cut, SlotLoad, UNIT_LEN, UnitDamage, Units, Work, encode_counted, layout, run,
    stated_version,
};
use super::checkpoint_tests::{Fed, SESSION, checkpoint, entries, limits};
use super::delta::{Cause, Record, identity_of};
use super::key_pair_tests::writer;
use crate::index::KeyPair;
use crate::storage::allocation::AllocationId;
use crate::storage::device::BlockWrite;
use crate::storage::extent::ExtentLocator;
use crate::storage::ledger::EngineBudget;
use crate::storage::record::Crc32c;

const BOTH: [BlockWrite; 2] = [BlockWrite::Atomic, BlockWrite::Sealed];

pub(crate) fn third(at: usize) -> bool {
    at.is_multiple_of(3)
}

pub(crate) fn encoded(
    write: BlockWrite,
    checkpoint: Checkpoint,
    entries: &[CaptureEntry],
    (pair, marks): (Option<KeyPair>, bool),
) -> Units {
    let (mut cut, budget) = (Cut::new(), EngineBudget::unlimited());
    for (at, entry) in entries.iter().enumerate() {
        let visited = third(at);
        let captured = Captured {
            visited,
            ..Captured::default()
        };
        (cut.push_captured(entry, captured, &budget)).expect("an unlimited budget");
    }
    if let Some(pair) = pair {
        cut.key(pair);
    }
    if marks {
        cut.state_marks();
    }
    let members = (&cut, cut.counted());
    let crc = (Crc32c::detect(), write);
    encode_counted(crc, checkpoint, members, u32::MAX, &mut Vec::new()).expect("an encodable cut")
}

fn landed(write: BlockWrite, units: &Units) -> SlotLoad {
    let named = units.len() as u32;
    let mut fed = Fed::reading_under(write, units.len(), (limits(), named), 4, (SESSION, 5));
    for (at, unit) in units.iter().enumerate() {
        fed.land(at, &unit[..]);
    }
    fed.finish()
}

fn slot_of(allocation: u64) -> usize {
    AllocationId::of_record_tag(allocation).slot_index()
}

/// `marks` returns `(all slots, read-marked slots)`, each sorted in ascending order.
fn marks(load: &SlotLoad) -> (Vec<usize>, Vec<usize>) {
    let (mut held, mut marked) = (Vec::new(), Vec::new());
    for (_, entry, _) in load
        .shards
        .iter()
        .flatten()
        .flat_map(|chunk| chunk.placed())
    {
        let slot = slot_of(entry.identity.allocation);
        held.push(slot);
        if entry.visited() {
            marked.push(slot);
        }
    }
    held.sort_unstable();
    marked.sort_unstable();
    (held, marked)
}

fn stated(units: &Units, at: usize) -> u64 {
    let start = layout().1.header_bytes() + at;
    u64::from_le_bytes(units[0][start..start + 8].try_into().unwrap())
}

#[test]
fn a_slot_that_states_the_hand_restores_each_member_s_mark() {
    let entries = entries(100);
    let every: Vec<usize> = (0..100).collect();
    let thirds: Vec<usize> = (0..100).filter(|&at| third(at)).collect();
    for write in BOTH {
        for (pair, word) in [(Some(writer()), 3), (None, 2)] {
            let units = encoded(write, checkpoint(5), &entries, (pair, true));
            if write == BlockWrite::Atomic {
                let words = [24, 48, 56].map(|at| stated(&units, at));
                assert_eq!(words, [word, 0, 0], "unit 0 states the hand's part as zero");
            }
            let load = landed(write, &units);
            assert_eq!((load.verdict, &load.damage), (Ok(()), &None), "{write:?}");
            assert_eq!(load.pair, pair, "{write:?}");
            assert_eq!(marks(&load), (every.clone(), thirds.clone()), "{write:?}");
        }
    }
}

#[test]
fn a_slot_that_states_no_hand_restores_every_member_with_a_clear_mark() {
    let entries = entries(100);
    let every: Vec<usize> = (0..100).collect();
    for write in BOTH {
        for (pair, word) in [(Some(writer()), 1), (None, 0)] {
            let units = encoded(write, checkpoint(5), &entries, (pair, false));
            if write == BlockWrite::Atomic {
                let words = [24, 48, 56].map(|at| stated(&units, at));
                assert_eq!(words, [word, 0, 0], "unit 0 states no hand");
            }
            let load = landed(write, &units);
            assert_eq!((load.verdict, &load.damage), (Ok(()), &None), "{write:?}");
            assert_eq!(load.pair, pair, "{write:?}");
            assert_eq!(marks(&load), (every.clone(), Vec::new()), "{write:?}");
        }
    }
}

#[test]
fn a_read_mark_under_a_unit_0_that_states_no_hand_fails_its_unit_s_content_check() {
    let entries = entries(100);
    for write in BOTH {
        let pair = Some(writer());
        let mut units = encoded(write, checkpoint(5), &entries, (pair, true));
        let keyed = encoded(write, checkpoint(5), &entries, (pair, false));
        assert_eq!(units.len(), keyed.len());
        units[0] = keyed[0].clone();
        let load = landed(write, &units);
        let damage = load.damage.expect("the slot is damaged");
        let data: Vec<u32> = (1..units.len() as u32).collect();
        assert_eq!(damage.first, UnitDamage::Content { unit: 1 }, "{write:?}");
        assert_eq!((damage.failed, damage.unread), (data, vec![]), "{write:?}");
    }
}

#[test]
fn a_unit_0_that_goes_unread_leaves_each_data_unit_s_marked_rows_decoded() {
    let entries = entries(100);
    let units = encoded(
        BlockWrite::Atomic,
        checkpoint(5),
        &entries,
        (Some(writer()), true),
    );
    let named = units.len() as u32;
    let write = BlockWrite::Atomic;
    let mut fed = Fed::reading_under(write, units.len(), (limits(), named), 4, (SESSION, 5));
    for (at, unit) in units.iter().enumerate().skip(1) {
        fed.land(at, &unit[..]);
    }
    let load = fed.finish();
    let damage = load.damage.clone().expect("the slot is damaged");
    assert_eq!((damage.failed, damage.unread), (vec![], vec![0]));
    assert_eq!(load.slot_found, 100);
}

#[test]
fn a_unit_0_damaged_at_rest_in_one_read_with_marked_data_units_leaves_their_rows_decoded() {
    let entries = entries(100);
    let every: Vec<usize> = (0..100).collect();
    let thirds: Vec<usize> = (0..100).filter(|&at| third(at)).collect();
    for write in BOTH {
        let hand = (Some(writer()), true);
        let mut units = encoded(write, checkpoint(5), &entries, hand);
        assert!(units.len() >= 2, "{write:?}: the slot holds a data unit");
        units[0].fill(0);
        let named = units.len() as u32;
        let mut fed = Fed::reading_under(write, units.len(), (limits(), named), 4, (SESSION, 5));
        fed.land_window(0, &units);
        let load = fed.finish();
        let damage = load.damage.clone().expect("the slot is damaged");
        assert_eq!(
            (damage.failed, damage.unread),
            (vec![0], vec![]),
            "{write:?}"
        );
        assert_eq!(load.slot_found, 100, "{write:?}");
        assert_eq!(marks(&load), (every.clone(), thirds.clone()), "{write:?}");
    }
}

#[test]
fn a_member_the_suffix_binds_to_a_marked_member_s_slot_restores_with_a_clear_mark() {
    let entries = entries(100);
    let old = &entries[3];
    assert!(third(3) && old.extents.len() == 1);
    let mut new = super::capture_tests::entry(3, 3, 64 * 3);
    (new.session, new.key[8]) = (SESSION, 0xEE);
    new.extents = vec![ExtentLocator::new(64 * 3, 1).unwrap().bits()];
    assert_eq!(slot_of(new.allocation), slot_of(old.allocation));
    let records = [
        Record::Remove {
            identity: identity_of(old),
            cause: Cause::Evict,
        },
        Record::Insert(new.clone()),
    ];
    let hand = (Some(writer()), true);
    let units = encoded(BlockWrite::Atomic, checkpoint(5), &entries, hand);
    let mut fed = Fed::with_suffix(units.len(), &records, limits());
    let replay = fed.decode.work().expect("every suffix block landed");
    assert!(matches!(replay, Work::Replay(_)));
    fed.decode.landed(run(replay));
    for (at, unit) in units.iter().enumerate() {
        fed.land(at, &unit[..]);
    }
    let load = fed.finish();
    assert_eq!(load.verdict, Ok(()));
    let every: Vec<usize> = (0..100).collect();
    let kept: Vec<usize> = (0..100).filter(|&at| third(at) && at != 3).collect();
    assert_eq!(marks(&load), (every, kept));
    let chunks = load.shards.iter().flatten();
    let bound = chunks
        .flat_map(|chunk| chunk.placed())
        .find(|(_, entry, _)| slot_of(entry.identity.allocation) == 3);
    let (_, bound, _) = bound.expect("slot 3 holds a member");
    assert_eq!(
        (bound.identity, bound.visited()),
        (identity_of(&new), false)
    );
    assert_eq!(UNIT_LEN, 4096);
}

#[test]
fn a_slot_s_version_is_the_one_its_unit_0_states_and_a_later_or_unread_unit_0_gives_none() {
    let (entries, pair) = (entries(50), Some(writer()));
    for write in BOTH {
        let rows = |stated| encoded(write, checkpoint(5), &entries, stated);
        let least = if write == BlockWrite::Atomic { 48 } else { 46 };
        let plan = [(0, least), (0, least), (0, 99 - 2 * least)];
        let compact =
            super::compact_unit_tests::compact_slot(write, checkpoint(5), &entries, &plan);
        for (units, version) in [
            (rows((None, false)), 0),
            (compact, 1),
            (rows((pair, false)), 2),
            (rows((None, true)), 3),
            (rows((pair, true)), 3),
        ] {
            let load = landed(write, &units);
            let read = (load.verdict, load.version, stated_version(&units[0]));
            let expected = (Ok(()), Some(version), Some(version));
            assert_eq!(read, expected, "{write:?}");
        }
        let units = rows((pair, true));
        let mut fed = Fed::reading_under(
            write,
            units.len(),
            (limits(), units.len() as u32),
            4,
            (SESSION, 5),
        );
        for (at, unit) in units.iter().enumerate().skip(1) {
            fed.land(at, &unit[..]);
        }
        assert_eq!(fed.finish().version, None, "{write:?}: unit 0 went unread");
    }
    let start = layout().1.header_bytes();
    for (at, byte, version) in [(20, 2, Some(4)), (20, 3, None), (24, 7, None)] {
        let mut units = encoded(BlockWrite::Atomic, checkpoint(5), &entries, (pair, true));
        units[0][start + at] = byte;
        super::checkpoint_tests::reseal(&mut units[0], 0);
        let load = landed(BlockWrite::Atomic, &units);
        let read = (load.version, stated_version(&units[0]));
        assert_eq!(read, (version, version), "byte {at} at {byte}");
    }
}

#[test]
fn a_unit_0_that_states_a_form_or_a_part_above_this_build_s_reads_refuses_with_the_cause_later() {
    use super::{LoadCause, LoadRefusal};
    type Change = fn(&mut [u8]);
    let (later, saved) = (Some(LoadCause::Later), Some(LoadCause::Saved));
    let cases: [(&str, Change, Option<LoadCause>); 6] = [
        ("bit 2 of the parts word", |unit| unit[24] |= 4, later),
        ("bit 63 of the parts word", |unit| unit[31] |= 0x80, later),
        ("form 3", |unit| unit[20] = 3, later),
        (
            "form 3 beside another unit count",
            |unit| (unit[20], unit[16]) = (3, unit[16] + 1),
            later,
        ),
        (
            "the hand's bytes under a clear hand bit",
            |unit| (unit[24], unit[48]) = (unit[24] & !2, 77),
            saved,
        ),
        ("a byte behind the hand's part", |unit| unit[64] = 1, saved),
    ];
    let entries = entries(100);
    let write = BlockWrite::Atomic;
    let hand = (Some(writer()), true);
    let start = layout().1.header_bytes();
    for (case, change, cause) in cases {
        let mut units = encoded(write, checkpoint(5), &entries, hand);
        assert_eq!(units[0][start + 24], 3, "{case}: the pair and the hand");
        change(&mut units[0][start..]);
        super::checkpoint_tests::reseal(&mut units[0], 0);
        let load = landed(write, &units);
        let refused = Err(LoadRefusal::StaleWrite);
        assert_eq!((load.verdict, load.cause), (refused, cause), "{case}");
    }
    let mut units = encoded(write, checkpoint(5), &entries, hand);
    super::checkpoint_tests::reseal(&mut units[0], 0);
    let load = landed(write, &units);
    assert_eq!((load.verdict, load.cause), (Ok(()), None));
}

//! A checkpoint whose unit 0 states the eviction hand carries each member's read mark in the member's first row.

use super::capture::{CaptureEntry, CutHand};
use super::checkpoint::{
    Checkpoint, Cut, SlotLoad, UNIT_LEN, UnitDamage, Units, Work, encode_counted, layout, run,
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

const HAND: CutHand = CutHand {
    slot: 77,
    swept: true,
};

fn third(at: usize) -> bool {
    at.is_multiple_of(3)
}

fn class(at: usize) -> u8 {
    (at * 37 % 128) as u8
}

fn encoded(
    write: BlockWrite,
    checkpoint: Checkpoint,
    entries: &[CaptureEntry],
    (pair, hand): (Option<KeyPair>, Option<CutHand>),
) -> Units {
    let (mut cut, budget) = (Cut::new(), EngineBudget::unlimited());
    for (at, entry) in entries.iter().enumerate() {
        let age = u8::from(third(at)) | class(at) << 1;
        (cut.push_aged(entry, age, &budget)).expect("an unlimited budget");
    }
    if let Some(pair) = pair {
        cut.key(pair);
    }
    if let Some(hand) = hand {
        cut.hand_at(hand);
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

fn classes(load: &SlotLoad) -> Vec<(usize, u8)> {
    let chunks = load.shards.iter().flatten();
    let mut held: Vec<(usize, u8)> = (chunks.flat_map(|chunk| chunk.placed()))
        .map(|(_, entry, _)| (slot_of(entry.identity.allocation), entry.class()))
        .collect();
    held.sort_unstable();
    held
}

fn given(entries: &[CaptureEntry]) -> Vec<(usize, u8)> {
    let mut given: Vec<(usize, u8)> = (entries.iter().enumerate())
        .map(|(at, entry)| (slot_of(entry.allocation), class(at)))
        .collect();
    given.sort_unstable();
    given
}

fn stated(units: &Units, at: usize) -> u64 {
    let start = layout().1.header_bytes() + at;
    u64::from_le_bytes(units[0][start..start + 8].try_into().unwrap())
}

#[test]
fn a_slot_that_states_the_hand_restores_each_member_s_mark_and_the_hand_its_capturing_session_set()
{
    let entries = entries(100);
    let every: Vec<usize> = (0..100).collect();
    let thirds: Vec<usize> = (0..100).filter(|&at| third(at)).collect();
    for write in BOTH {
        for (pair, word) in [(Some(writer()), 7), (None, 6)] {
            let units = encoded(write, checkpoint(5), &entries, (pair, Some(HAND)));
            if write == BlockWrite::Atomic {
                let words = [24, 48, 56].map(|at| stated(&units, at));
                assert_eq!(words, [word, 77, SESSION], "unit 0 states the hand");
            }
            let load = landed(write, &units);
            assert_eq!((load.verdict, &load.damage), (Ok(()), &None), "{write:?}");
            assert_eq!((load.pair, load.hand), (pair, Some(77)), "{write:?}");
            assert_eq!(marks(&load), (every.clone(), thirds.clone()), "{write:?}");
            assert_eq!(classes(&load), given(&entries), "{write:?}");
        }
    }
}

#[test]
fn a_first_row_holds_its_member_s_mark_and_class_in_byte_74() {
    let entries = entries(100);
    let hand = (Some(writer()), Some(HAND));
    let units = encoded(BlockWrite::Atomic, checkpoint(5), &entries, hand);
    let start = layout().1.header_bytes() + 8;
    let mut ages = Vec::new();
    for unit in &units[1..] {
        let filled = u32::from_le_bytes(unit[start - 8..start - 4].try_into().unwrap());
        for row in 0..filled as usize {
            let at = start + row * super::checkpoint::ROW_LEN;
            let index = u16::from_le_bytes(unit[at + 70..at + 72].try_into().unwrap());
            match index {
                0 => ages.push(unit[at + 74]),
                _ => assert_eq!(unit[at + 74], 0, "a later row of an entry"),
            }
        }
    }
    let written: Vec<u8> = (0..100)
        .map(|at| u8::from(third(at)) | class(at) << 1)
        .collect();
    assert_eq!(ages, written);
    assert_eq!((third(83), class(83), ages[83]), (false, 127, 0xFE));
    assert_eq!((third(9), class(9), ages[9]), (true, 77, 0x9B));
}

#[test]
fn a_unit_0_that_states_the_hand_without_the_classes_or_the_classes_alone_fails_its_content_check()
{
    let entries = entries(100);
    let every: Vec<usize> = (0..100).collect();
    let at = layout().1.header_bytes() + 24;
    for clear in [2_u8, 4] {
        let hand = (Some(writer()), Some(HAND));
        let mut units = encoded(BlockWrite::Atomic, checkpoint(5), &entries, hand);
        assert_eq!(
            units[0][at], 7,
            "unit 0 states the pair, the hand and the classes"
        );
        units[0][at] &= !clear;
        super::checkpoint_tests::reseal(&mut units[0], 0);
        let load = landed(BlockWrite::Atomic, &units);
        let damage = load.damage.clone().expect("the slot is damaged");
        assert_eq!(damage.first, UnitDamage::Content { unit: 0 }, "{clear}");
        assert_eq!((damage.failed, damage.unread), (vec![0], vec![]), "{clear}");
        assert_eq!((load.slot_found, load.hand), (100, None), "{clear}");
        assert_eq!(marks(&load).0, every, "{clear}");
        assert_eq!(classes(&load), given(&entries), "{clear}");
    }
}

#[test]
fn a_hand_that_no_selection_of_the_capturing_session_set_gives_the_load_its_marks_and_no_hand() {
    let entries = entries(100);
    let thirds: Vec<usize> = (0..100).filter(|&at| third(at)).collect();
    let unswept = CutHand {
        slot: 77,
        swept: false,
    };
    let pair = Some(writer());
    let units = encoded(
        BlockWrite::Atomic,
        checkpoint(5),
        &entries,
        (pair, Some(unswept)),
    );
    let words = [24, 48, 56].map(|at| stated(&units, at));
    assert_eq!(words, [7, 77, 0], "unit 0 states the hand under no session");
    let load = landed(BlockWrite::Atomic, &units);
    assert_eq!((load.verdict, load.hand), (Ok(()), None));
    assert_eq!(marks(&load).1, thirds);
    assert_eq!(classes(&load), given(&entries));
}

#[test]
fn a_slot_that_states_no_hand_restores_every_member_with_a_clear_mark_and_gives_no_hand() {
    let entries = entries(100);
    let every: Vec<usize> = (0..100).collect();
    for write in BOTH {
        for (pair, word) in [(Some(writer()), 1), (None, 0)] {
            let units = encoded(write, checkpoint(5), &entries, (pair, None));
            if write == BlockWrite::Atomic {
                let words = [24, 48, 56].map(|at| stated(&units, at));
                assert_eq!(words, [word, 0, 0], "unit 0 states no hand");
            }
            let load = landed(write, &units);
            assert_eq!((load.verdict, &load.damage), (Ok(()), &None), "{write:?}");
            assert_eq!((load.pair, load.hand), (pair, None), "{write:?}");
            assert_eq!(marks(&load), (every.clone(), Vec::new()), "{write:?}");
            let none: Vec<(usize, u8)> = every.iter().map(|&slot| (slot, 0)).collect();
            assert_eq!(classes(&load), none, "{write:?}");
        }
    }
}

#[test]
fn a_read_mark_under_a_unit_0_that_states_no_hand_fails_its_unit_s_content_check() {
    let entries = entries(100);
    for write in BOTH {
        let pair = Some(writer());
        let mut units = encoded(write, checkpoint(5), &entries, (pair, Some(HAND)));
        let keyed = encoded(write, checkpoint(5), &entries, (pair, None));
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
        (Some(writer()), Some(HAND)),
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
    assert_eq!((load.slot_found, load.hand), (100, None));
}

#[test]
fn a_unit_0_damaged_at_rest_in_one_read_with_marked_data_units_leaves_their_rows_decoded() {
    let entries = entries(100);
    let every: Vec<usize> = (0..100).collect();
    let thirds: Vec<usize> = (0..100).filter(|&at| third(at)).collect();
    for write in BOTH {
        let hand = (Some(writer()), Some(HAND));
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
        assert_eq!((load.slot_found, load.hand), (100, None), "{write:?}");
        assert_eq!(marks(&load), (every.clone(), thirds.clone()), "{write:?}");
        assert_eq!(classes(&load), given(&entries), "{write:?}");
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
    let hand = (Some(writer()), Some(HAND));
    let units = encoded(BlockWrite::Atomic, checkpoint(5), &entries, hand);
    let mut fed = Fed::with_suffix(units.len(), &records, limits());
    let replay = fed.decode.work().expect("every suffix block landed");
    assert!(matches!(replay, Work::Replay(_)));
    fed.decode.landed(run(replay));
    for (at, unit) in units.iter().enumerate() {
        fed.land(at, &unit[..]);
    }
    let load = fed.finish();
    assert_eq!((load.verdict, load.hand), (Ok(()), Some(77)));
    let every: Vec<usize> = (0..100).collect();
    let kept: Vec<usize> = (0..100).filter(|&at| third(at) && at != 3).collect();
    assert_eq!(marks(&load), (every, kept));
    let chunks = load.shards.iter().flatten();
    let bound = chunks
        .flat_map(|chunk| chunk.placed())
        .find(|(_, entry, _)| slot_of(entry.identity.allocation) == 3);
    let (_, bound, _) = bound.expect("slot 3 holds a member");
    assert_eq!(
        (bound.identity, bound.visited(), bound.class()),
        (identity_of(&new), false, 0)
    );
    assert_eq!(UNIT_LEN, 4096);
}

#[test]
fn a_member_whose_tail_is_4095_restores_with_that_tail_beside_every_bit_of_its_age_byte() {
    let mut entries = entries(100);
    (entries[83].tail, entries[9].tail) = (4095, 4095);
    for write in BOTH {
        let hand = (Some(writer()), Some(HAND));
        let units = encoded(write, checkpoint(5), &entries, hand);
        let load = landed(write, &units);
        assert_eq!((load.verdict, &load.damage), (Ok(()), &None), "{write:?}");
        let chunks = load.shards.iter().flatten();
        let mut read: Vec<(usize, u16, usize, bool, u8)> = (chunks
            .flat_map(|chunk| chunk.placed()))
        .map(|(_, entry, extents)| {
            assert_eq!(usize::from(entry.extents()), extents.len());
            let slot = slot_of(entry.identity.allocation);
            (
                slot,
                entry.tail(),
                extents.len(),
                entry.visited(),
                entry.class(),
            )
        })
        .collect();
        read.sort_unstable();
        let written: Vec<(usize, u16, usize, bool, u8)> = (entries.iter().enumerate())
            .map(|(at, entry)| (at, entry.tail, entry.extents.len(), third(at), class(at)))
            .collect();
        assert_eq!(read, written, "{write:?}");
        assert_eq!(read[83], (83, 4095, 3, false, 127), "{write:?}");
        assert_eq!(read[9], (9, 4095, 1, true, 77), "{write:?}");
    }
}

#[test]
fn an_entry_whose_tail_or_count_passes_12_bits_keeps_its_count_and_reads_no_tail_inside_a_unit() {
    let shaped = |tail: u16, extents: usize| {
        let mut entry = super::capture_tests::entry(1, 2, 64);
        (entry.tail, entry.extents) = (tail, vec![entry.extents[0]; extents]);
        (entry, 0)
    };
    let pairs = [
        (4095, 2115),
        (0, 4095),
        (4096, 1),
        (u16::MAX, 15),
        (4096, 16),
        (5, 4096),
        (7, 0),
        (9, 65535),
    ];
    let held: Vec<(CaptureEntry, u64)> = (pairs.iter())
        .map(|&(tail, extents)| shaped(tail, extents))
        .collect();
    let chunk = super::checkpoint::Chunk::holding(&held);
    let read: Vec<(u16, usize, bool, u8)> = (chunk.placed())
        .map(|(_, entry, extents)| {
            assert_eq!(usize::from(entry.extents()), extents.len());
            (entry.tail(), extents.len(), entry.visited(), entry.class())
        })
        .collect();
    let kept = [
        (4095, 2115),
        (0, 4095),
        (4096, 1),
        (u16::MAX, 15),
        (u16::MAX, 16),
        (u16::MAX, 4096),
        (u16::MAX, 0),
        (u16::MAX, 65535),
    ];
    let kept: Vec<(u16, usize, bool, u8)> = (kept.iter())
        .map(|&(tail, extents)| (tail, extents, false, 0))
        .collect();
    assert_eq!(read, kept);
}

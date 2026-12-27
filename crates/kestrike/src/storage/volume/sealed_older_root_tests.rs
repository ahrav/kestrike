//! For above-cap units of 32,768 or [`ADMITTED`] bytes, a sealed cold attach checks the crc32c over the full recorded length, including padding. If the only root is in slot A and its crc32c verifies, the cold attach refuses with zero writes. After a one-byte change, the cold attach treats the root as torn and checks the remaining candidates.

use super::super::device::BlockWrite;
use super::super::device::sim::{Media, media};
use super::super::recovery::sealed_tests::reseal;
use super::super::recovery::{MetadataOutcome, Slot};
use super::super::volume_fixture::OneBlock;
use super::bootstrap_tests::{over, over_capacity};
use super::sealed_sim_tests::{
    CANDIDATES, FAILS, cold, cold_faulting, cold_on, cold_then_format, constructed, planted,
    read_twice, refusals, wide_root,
};
use super::volume_tests::{storage as plain, storage_of};

pub(super) const ADMITTED: u32 = 262_144;

pub(super) const REFUSED: u32 = 266_240;

pub(super) fn older_root(recorded: u32, other_version: bool, slot: Slot) -> Vec<u8> {
    let mut root = wide_root(16_384, other_version, slot);
    root.resize(recorded as usize, 0);
    root[12..16].copy_from_slice(&recorded.to_le_bytes());
    reseal(&mut root);
    root
}

pub(super) fn pieces(unit: u32, at: u64) -> Vec<u64> {
    (0..u64::from(unit / 4096))
        .map(|piece| at + piece * 4096)
        .collect()
}

fn decided_on(slot_a: &[u64]) -> Vec<u64> {
    [slot_a, &[4096], &CANDIDATES[..]].concat()
}

const OLDER: [u32; 2] = [32_768, ADMITTED];

#[test]
fn a_whole_older_root_above_the_cap_alone_in_slot_a_refuses_with_no_write_and_unchanged_media() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for unit in OLDER {
        for other_version in [true, false] {
            let case = format!("unit {unit}, another version {other_version}");
            let store = planted(0, &older_root(unit, other_version, Slot::A));
            let before = store.borrow().clone();
            let refused = refusals(other_version, Slot::A);
            let (outcome, writes, reads) = cold_faulting(&store, None);
            assert_eq!((outcome, writes), (refused, 0), "{case}");
            assert_eq!(
                reads,
                [&pieces(unit, 0)[..], &[u64::from(unit)]].concat(),
                "{case}: slot A's pieces, then slot B where the root's layout puts it"
            );
            assert!(*store.borrow() == before, "{case}: the media is unchanged");
            let (outcome, requested, writes, _) = cold_then_format(&store);
            assert_eq!(
                (outcome, requested, writes),
                (refused, Err(refused), 0),
                "{case}: behind a format request"
            );
            assert!(
                *store.borrow() == before,
                "{case}: the media is unchanged behind a format request"
            );
        }
    }
}

#[test]
fn the_older_root_with_one_byte_changed_is_torn_and_the_cold_decision_goes_on() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for unit in OLDER {
        for other_version in [true, false] {
            for at in [5000, 20_000, unit as usize - 1] {
                let case = format!("unit {unit}, another version {other_version}, byte {at}");
                let mut root = older_root(unit, other_version, Slot::A);
                root[at] ^= 1;
                let (outcome, writes, reads) = cold_faulting(&planted(0, &root), None);
                assert_eq!(
                    (outcome, writes, reads),
                    (
                        MetadataOutcome::Unformatted,
                        0,
                        read_twice(
                            &[&decided_on(&pieces(unit, 0))[..], &[u64::from(unit)]].concat(),
                            &[]
                        )
                    ),
                    "{case}: torn, with no root in any other slot or at byte {unit}, and each block read once is read again"
                );
                let (outcome, requested, writes, _) = cold_then_format(&planted(0, &root));
                assert_eq!(
                    (outcome, requested, writes),
                    (MetadataOutcome::Unformatted, Ok(()), 2),
                    "{case}: a format request writes both roots over the torn one"
                );
                let store = planted(0, &root);
                constructed(&store, Slot::B, |_| {}, false);
                assert_eq!(
                    cold(&store),
                    (MetadataOutcome::Open, 2),
                    "{case}: the attach opens over the device's own root at byte 4096"
                );
            }
        }
    }
}

#[test]
fn a_failed_or_short_read_of_a_later_piece_refuses_with_no_write_and_is_never_torn() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for (unit, nths) in [(32_768u32, vec![1, 2, 7]), (ADMITTED, vec![1, 31, 63])] {
        for other_version in [true, false] {
            let whole = older_root(unit, other_version, Slot::A);
            let mut torn = whole.clone();
            torn[20_000] ^= 1;
            for (name, root) in [("whole", &whole), ("torn", &torn)] {
                for &nth in &nths {
                    for fault in FAILS {
                        let case = format!(
                            "unit {unit}, another version {other_version}, {name}: {fault:?} at piece {nth}"
                        );
                        let store = planted(0, root);
                        let before = store.borrow().clone();
                        let (outcome, writes, reads) = cold_faulting(&store, Some((nth, fault)));
                        assert_eq!(
                            (outcome, writes, &reads[..]),
                            (
                                MetadataOutcome::SlotUnreadable { slot: Slot::A },
                                0,
                                &pieces(unit, 0)[..=nth]
                            ),
                            "{case}"
                        );
                        assert!(*store.borrow() == before, "{case}: the media is unchanged");
                    }
                }
            }
        }
    }
}

#[test]
fn a_recorded_unit_off_the_area_unit_or_above_the_wider_read_is_judged_on_the_bytes_held() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for recorded in [20_000u32, 32_769, REFUSED, 2 * ADMITTED] {
        for other_version in [true, false] {
            let case = format!("recorded {recorded}, another version {other_version}");
            let root = older_root(recorded, other_version, Slot::A);
            let (outcome, writes, reads) = cold_faulting(&planted(0, &root), None);
            assert_eq!(
                (outcome, writes, reads),
                (
                    MetadataOutcome::Unformatted,
                    0,
                    read_twice(&decided_on(&[0]), &[])
                ),
                "{case}: slot A is one sealed block whose crc32c fails over the bytes held"
            );
            let (outcome, requested, writes, _) = cold_then_format(&planted(0, &root));
            assert_eq!(
                (outcome, requested, writes),
                (MetadataOutcome::Unformatted, Ok(()), 2),
                "{case}: a format request writes both roots"
            );
        }
    }
}

/// The payload units of the small volume: with the 16-unit metadata prefix the device holds 196,608 bytes.
pub(super) const SMALL: usize = 32;

pub(super) fn on_small(block: &[u8], at: usize) -> Media {
    let capacity = (SMALL + 16) * 4096;
    let store = media(capacity as u64);
    let end = (at + block.len()).min(capacity);
    store.borrow_mut()[at..end].copy_from_slice(&block[..end - at]);
    store
}

#[test]
fn a_piece_past_the_usable_device_is_a_read_that_comes_short_and_writes_nothing() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let capacity = (SMALL as u64 + 16) * 4096;
    for other_version in [true, false] {
        let case = format!("another version {other_version}");
        let store = on_small(&older_root(ADMITTED, other_version, Slot::A), 0);
        let before = store.borrow().clone();
        let (outcome, writes, reads) =
            cold_on(&storage_of(SMALL), over_capacity(&store, capacity), None);
        assert_eq!(
            (outcome, writes, reads),
            (
                MetadataOutcome::SlotUnreadable { slot: Slot::A },
                0,
                pieces(u32::try_from(capacity).unwrap(), 0)
            ),
            "{case}: slot A's pieces end at the device's end and the next one is never read"
        );
        assert!(*store.borrow() == before, "{case}: the media is unchanged");

        let unit = 131_072u32;
        let store = on_small(&older_root(unit, other_version, Slot::A), 0);
        let slot_b = older_root(unit, other_version, Slot::B);
        let room = capacity as usize - unit as usize;
        store.borrow_mut()[unit as usize..].copy_from_slice(&slot_b[..room]);
        let (outcome, writes, reads) =
            cold_on(&storage_of(SMALL), over_capacity(&store, capacity), None);
        let held = pieces(u32::try_from(capacity).unwrap() - unit, u64::from(unit));
        assert_eq!(
            (outcome, writes, reads),
            (
                MetadataOutcome::SlotUnreadable { slot: Slot::B },
                0,
                [&pieces(unit, 0)[..], &held[..]].concat()
            ),
            "{case}: slot B at byte {unit} runs past the device's end"
        );

        let store = on_small(&older_root(32_768, other_version, Slot::A), 0);
        let (outcome, writes, reads) =
            cold_on(&storage_of(SMALL), over_capacity(&store, capacity), None);
        assert_eq!(
            (outcome, writes, reads),
            (
                refusals(other_version, Slot::A),
                0,
                [&pieces(32_768, 0)[..], &[32_768]].concat()
            ),
            "{case}: a root inside the device keeps its refusal on the small device"
        );
    }
}

#[test]
fn a_failed_or_short_read_of_slot_b_or_a_candidate_behind_a_torn_older_root_refuses_with_no_write()
{
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for unit in OLDER {
        let reads = decided_on(&pieces(unit, 0));
        for other_version in [true, false] {
            let mut root = older_root(unit, other_version, Slot::A);
            root[20_000] ^= 1;
            for nth in pieces(unit, 0).len()..reads.len() {
                for fault in FAILS {
                    let case = format!(
                        "unit {unit}, another version {other_version}: {fault:?} at byte {}",
                        reads[nth]
                    );
                    let store = planted(0, &root);
                    let before = store.borrow().clone();
                    let storage = plain(2);
                    let (outcome, writes, held) =
                        cold_on(&storage, over(&store), Some((nth, fault)));
                    assert_eq!(
                        (outcome, writes, &held[..]),
                        (
                            MetadataOutcome::SlotUnreadable { slot: Slot::B },
                            0,
                            &reads[..=nth]
                        ),
                        "{case}"
                    );
                    assert!(*store.borrow() == before, "{case}: the media is unchanged");
                    assert!(storage.is_closed(), "{case}: the refusal closes admission");
                }
            }
        }
    }
}

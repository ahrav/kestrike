//! Sealed cold attach reads the older layout's slot B at byte `unit` when slot A's first block contains the root magic and records a qualifying `unit`. After a complete read of slot A that verifies, byte `unit` is slot B's position; after one that fails crc32c, byte `unit` is the last candidate. These tests cover the second reading, and a failed or short read at byte `unit` under the first. The `unit` must exceed this build's cap, be a multiple of 4096 bytes, and be at most [`ADMITTED`] bytes. Before a RESET or an `Unformatted` outcome, attach reads one 4096-byte block at byte `unit`, and reads the rest of that unit, one block at a time, only when the block contains the root magic and records `unit`. A valid root there with a matching unit causes attach to refuse with zero writes, even for a format request or when the device's own root occupies byte 4096. A magic mismatch, unit mismatch, or failed crc32c preserves the cold decision. Attach refuses with zero writes if the probe encounters a read error, returns a short read, or extends beyond device capacity.

use super::super::device::BlockWrite;
use super::super::device::sim::Media;
use super::super::recovery::{MetadataOutcome, Slot};
use super::super::volume_fixture::OneBlock;
use super::bootstrap_tests::{over, over_capacity};
use super::sealed_older_root_tests::{ADMITTED, REFUSED, SMALL, older_root, on_small, pieces};
use super::sealed_sim_tests::{
    CANDIDATES, FAILS, beside_valid, cold_faulting, cold_on, cold_then_format, constructed,
    planted, read_twice, refusals,
};
use super::volume_tests::{storage as plain, storage_of};

const OLDER: [u32; 4] = [32_768, 65_536, 131_072, ADMITTED];

/// Both offsets preserve slot A's magic and recorded unit. They exercise tears in the first block and in a later piece.
const TEARS: [usize; 2] = [3000, 20_000];

fn lay(store: &Media, at: usize, block: &[u8]) {
    store.borrow_mut()[at..at + block.len()].copy_from_slice(block);
}

/// When `own` is true, the device's sealed root at byte 4096 coexists with `slot_b` at byte `unit`.
fn beside_torn_a(
    (unit, other_version): (u32, bool),
    tear: usize,
    slot_b: &[u8],
    own: bool,
) -> Media {
    let mut slot_a = older_root(unit, other_version, Slot::A);
    slot_a[tear] ^= 1;
    let store = planted(0, &slot_a);
    lay(&store, unit as usize, slot_b);
    if own {
        constructed(&store, Slot::B, |_| {}, false);
    }
    store
}

fn reads_before_slot_b(unit: u32) -> Vec<u64> {
    [&pieces(unit, 0)[..], &[4096], &CANDIDATES[..]].concat()
}

fn refused(other_version: bool, own: bool) -> MetadataOutcome {
    match own {
        true => beside_valid(other_version),
        false => refusals(other_version, Slot::B),
    }
}

/// With the device's own root the RESET writes twice and a format request is refused; otherwise the attach ends unformatted and the format writes twice.
fn goes_on(own: bool) -> (MetadataOutcome, Result<(), MetadataOutcome>, usize) {
    match own {
        true => (MetadataOutcome::Open, Err(MetadataOutcome::Open), 2),
        false => (MetadataOutcome::Unformatted, Ok(()), 2),
    }
}

#[test]
fn a_whole_root_at_the_older_layouts_slot_b_beside_a_torn_slot_a_refuses_with_no_write_and_unchanged_media()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for unit in OLDER {
        for other_version in [true, false] {
            for tear in TEARS {
                for own in [false, true] {
                    let case = format!(
                        "unit {unit}, another version {other_version}, slot A torn at byte {tear}, own root {own}"
                    );
                    let whole = older_root(unit, other_version, Slot::B);
                    let store = beside_torn_a((unit, other_version), tear, &whole, own);
                    let before = store.borrow().clone();
                    let refused = refused(other_version, own);
                    let (outcome, writes, reads) = cold_faulting(&store, None);
                    assert_eq!((outcome, writes), (refused, 0), "{case}");
                    assert_eq!(
                        reads,
                        [
                            &reads_before_slot_b(unit)[..],
                            &pieces(unit, u64::from(unit))[..]
                        ]
                        .concat(),
                        "{case}: the block at byte {unit} is read at its recorded length after the other reads"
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
    }
}

#[test]
fn a_block_at_the_older_layouts_slot_b_that_is_no_whole_root_of_its_unit_preserves_the_cold_decision()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for unit in OLDER {
        let at = u64::from(unit);
        let other_unit = match unit == ADMITTED {
            true => unit - 4096,
            false => unit + 4096,
        };
        for other_version in [true, false] {
            let whole = older_root(unit, other_version, Slot::B);
            let changed = |byte: usize| {
                let mut root = whole.clone();
                root[byte] ^= 1;
                root
            };
            let blocks = [
                (
                    "one byte changed in its first block",
                    changed(3000),
                    pieces(unit, at),
                ),
                (
                    "one byte changed in a later piece",
                    changed(5000),
                    pieces(unit, at),
                ),
                (
                    "its last byte changed",
                    changed(unit as usize - 1),
                    pieces(unit, at),
                ),
                ("its magic changed", changed(0), vec![at]),
                (
                    "a whole root that records another unit",
                    older_root(other_unit, other_version, Slot::B),
                    vec![at],
                ),
                ("zero bytes", Vec::new(), vec![at]),
            ];
            for (name, block, slot_b_reads) in &blocks {
                for own in [false, true] {
                    let case = format!(
                        "unit {unit}, another version {other_version}, own root {own}: {name}"
                    );
                    let pair = || beside_torn_a((unit, other_version), 20_000, block, own);
                    let (outcome, requested, written) = goes_on(own);
                    let (ended, _, reads) = cold_faulting(&pair(), None);
                    assert_eq!(ended, outcome, "{case}");
                    assert_eq!(
                        reads,
                        read_twice(
                            &[&reads_before_slot_b(unit)[..], &slot_b_reads[..]].concat(),
                            &[]
                        ),
                        "{case}: the reads at byte {unit}, then a second read of each block read once"
                    );
                    let (ended, asked, writes, _) = cold_then_format(&pair());
                    assert_eq!(
                        (ended, asked, writes),
                        (outcome, requested, written),
                        "{case}: behind a format request"
                    );
                }
            }
        }
    }
}

#[test]
fn a_failed_or_short_read_at_the_older_layouts_slot_b_refuses_with_no_write() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for unit in OLDER {
        let last = (unit / 4096) as usize - 1;
        for other_version in [true, false] {
            let whole = older_root(unit, other_version, Slot::B);
            let mut torn = whole.clone();
            torn[5000] ^= 1;
            let blocks = [
                ("a whole root", &whole[..], vec![0, 1, last]),
                ("a root with one byte changed", &torn[..], vec![0, last]),
                ("zero bytes", &[][..], vec![0]),
            ];
            for (name, block, nths) in &blocks {
                for own in [false, true] {
                    let clean = [
                        &reads_before_slot_b(unit)[..],
                        &pieces(unit, u64::from(unit))[..],
                    ]
                    .concat();
                    for &nth in nths {
                        let nth = reads_before_slot_b(unit).len() + nth;
                        for fault in FAILS {
                            let case = format!(
                                "unit {unit}, another version {other_version}, own root {own}, {name}: {fault:?} at read {nth}"
                            );
                            let store = beside_torn_a((unit, other_version), 20_000, block, own);
                            let before = store.borrow().clone();
                            let (outcome, writes, reads) =
                                cold_faulting(&store, Some((nth, fault)));
                            assert_eq!(
                                (outcome, writes, &reads[..]),
                                (
                                    MetadataOutcome::SlotUnreadable { slot: Slot::B },
                                    0,
                                    &clean[..=nth]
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
}

#[test]
fn a_piece_of_the_older_layouts_slot_b_past_the_usable_device_refuses_with_no_write() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let capacity = (SMALL as u64 + 16) * 4096;
    let whole_device = u32::try_from(capacity).unwrap();
    let small = |store: &Media| cold_on(&storage_of(SMALL), over_capacity(store, capacity), None);
    let torn_a = |unit: u32, other_version: bool, own: bool| {
        let mut slot_a = older_root(unit, other_version, Slot::A);
        slot_a[20_000] ^= 1;
        let store = on_small(&slot_a, 0);
        if own {
            constructed(&store, Slot::B, |_| {}, false);
        }
        store
    };
    for other_version in [true, false] {
        for own in [false, true] {
            let case = format!("another version {other_version}, own root {own}");
            let unit = 131_072u32;
            let store = torn_a(unit, other_version, own);
            let room = capacity as usize - unit as usize;
            let slot_b = older_root(unit, other_version, Slot::B);
            lay(&store, unit as usize, &slot_b[..room]);
            let before = store.borrow().clone();
            let (outcome, writes, reads) = small(&store);
            let held = pieces(whole_device - unit, u64::from(unit));
            assert_eq!(
                (outcome, writes, reads),
                (
                    MetadataOutcome::SlotUnreadable { slot: Slot::B },
                    0,
                    [&reads_before_slot_b(unit)[..], &held[..]].concat()
                ),
                "{case}: the root at byte {unit} runs past the device's end"
            );
            assert!(*store.borrow() == before, "{case}: the media is unchanged");

            let store = torn_a(whole_device, other_version, own);
            let before = store.borrow().clone();
            let (outcome, writes, reads) = small(&store);
            assert_eq!(
                (outcome, writes, reads),
                (
                    MetadataOutcome::SlotUnreadable { slot: Slot::B },
                    0,
                    reads_before_slot_b(whole_device)
                ),
                "{case}: byte {whole_device} is the device's end, so the attach ends before a read there"
            );
            assert!(*store.borrow() == before, "{case}: the media is unchanged");

            let unit = 65_536u32;
            let store = torn_a(unit, other_version, own);
            lay(
                &store,
                unit as usize,
                &older_root(unit, other_version, Slot::B),
            );
            let (outcome, writes, reads) = small(&store);
            assert_eq!(
                (outcome, writes, reads),
                (
                    refused(other_version, own),
                    0,
                    [
                        &reads_before_slot_b(unit)[..],
                        &pieces(unit, u64::from(unit))[..]
                    ]
                    .concat()
                ),
                "{case}: a root inside the small device keeps its refusal"
            );

            let unit = 131_072u32;
            let (outcome, writes, reads) = small(&torn_a(unit, other_version, own));
            let (ended, _, written) = goes_on(own);
            assert_eq!(
                (outcome, writes, reads),
                (
                    ended,
                    if own { written } else { 0 },
                    read_twice(
                        &[&reads_before_slot_b(unit)[..], &[u64::from(unit)]].concat(),
                        &[]
                    )
                ),
                "{case}: zero bytes at byte {unit} inside the small device preserve the cold decision"
            );
        }
    }
}

#[test]
fn a_wider_read_of_slot_a_that_fails_or_comes_short_ends_the_attach_at_slot_a_before_any_read_of_the_older_layouts_slot_b()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for unit in OLDER {
        let last = (unit / 4096) as usize - 1;
        for other_version in [true, false] {
            let whole = older_root(unit, other_version, Slot::B);
            for own in [false, true] {
                for nth in [1, last] {
                    for fault in FAILS {
                        let case = format!(
                            "unit {unit}, another version {other_version}, own root {own}: {fault:?} at piece {nth} of slot A"
                        );
                        let store = beside_torn_a((unit, other_version), 20_000, &whole, own);
                        let before = store.borrow().clone();
                        let (outcome, writes, reads) = cold_faulting(&store, Some((nth, fault)));
                        assert_eq!(
                            (outcome, writes, &reads[..]),
                            (
                                MetadataOutcome::SlotUnreadable { slot: Slot::A },
                                0,
                                &pieces(unit, 0)[..=nth]
                            ),
                            "{case}: the device's reads end at the failed piece, below byte {unit}"
                        );
                        assert!(*store.borrow() == before, "{case}: the media is unchanged");
                    }
                }
            }
        }
    }
}

/// The intact slot B root at byte 32,768 distinguishes a header-directed probe from the root-area scan. Each tested header confines reads to the root area, so attach reports `MetadataOutcome::Unformatted`.
#[test]
fn only_a_slot_a_header_with_the_magic_and_a_qualifying_unit_directs_a_read_to_the_older_layouts_slot_b()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for other_version in [true, false] {
        let whole = older_root(32_768, other_version, Slot::B);
        let ends = |name: &str, store: &Media, slot_a: u32| {
            lay(store, 32_768, &whole);
            let (outcome, writes, reads) = cold_faulting(store, None);
            assert_eq!(
                (outcome, writes, &reads[..]),
                (
                    MetadataOutcome::Unformatted,
                    0,
                    &read_twice(&reads_before_slot_b(slot_a), &[])[..]
                ),
                "another version {other_version}, {name}: {} reads, each below byte 32,768",
                reads.len()
            );
        };

        let mut lost = older_root(32_768, other_version, Slot::A);
        lost[0] ^= 1;
        ends(
            "a header of 32,768 bytes without its magic",
            &planted(0, &lost),
            4096,
        );

        for recorded in [4096u32, 8192, 12_288, 16_384] {
            let store = planted(0, &[]);
            let edit = |block: &mut [u8]| {
                block[12..16].copy_from_slice(&recorded.to_le_bytes());
                block[3000] ^= 1;
            };
            constructed(&store, Slot::A, edit, false);
            ends(
                &format!("a torn header that records {recorded}"),
                &store,
                recorded,
            );
        }

        for recorded in [32_769u32, REFUSED, 2 * ADMITTED] {
            let store = planted(0, &older_root(recorded, other_version, Slot::A));
            if recorded.is_multiple_of(4096) {
                let slot_b = older_root(recorded, other_version, Slot::B);
                lay(&store, recorded as usize, &slot_b);
            }
            ends(&format!("a header that records {recorded}"), &store, 4096);
        }
    }
}

#[test]
fn a_failed_or_short_read_at_byte_unit_behind_a_verified_slot_a_refuses_at_slot_b_with_no_write() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for unit in [32_768, ADMITTED] {
        let reads = [&pieces(unit, 0)[..], &[u64::from(unit)]].concat();
        let nth = reads.len() - 1;
        for other_version in [true, false] {
            for fault in FAILS {
                let case = format!("unit {unit}, another version {other_version}: {fault:?}");
                let store = planted(0, &older_root(unit, other_version, Slot::A));
                let before = store.borrow().clone();
                let storage = plain(2);
                assert_eq!(
                    cold_on(&storage, over(&store), Some((nth, fault))),
                    (
                        MetadataOutcome::SlotUnreadable { slot: Slot::B },
                        0,
                        reads.clone()
                    ),
                    "{case}: slot A's pieces, then the faulted read at byte {unit}"
                );
                assert!(*store.borrow() == before, "{case}: the media is unchanged");
                assert!(storage.is_closed(), "{case}: the refusal closes admission");
            }
        }
    }
}

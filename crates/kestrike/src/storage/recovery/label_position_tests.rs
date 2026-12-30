//! These tests check whether [`verified`] recognizes a root of another layout at one slot and [`elsewhere`] finds it
//! across the candidate atomic and sealed layouts.

use super::super::super::device::identify_fixture::{EBS, Fields, facts_sized};
use super::super::super::device::{BlockWrite, PersistenceProfile, TransferLimits};
use super::super::super::record::Crc32c;
use super::super::block::{Undecodable, excluded, verified};
use super::super::persisted::Area;
use super::super::root::{
    Elsewhere, ROOT_AREA, Root, beside, candidates, damaged, elsewhere, encode_in,
};
use super::super::{FormatId, Labeled, Slot};
use super::{OTHER, OWN};

pub(super) const UNITS: [u32; 4] = [4096, 8192, 12_288, 16_384];

pub(super) const PREFIX: u64 = 48;

const READ: u64 = u64::MAX;

const NONE: Labeled = Labeled::Unlabeled;

fn profile(unit: u32) -> PersistenceProfile {
    let sectors = u16::try_from(unit / 512 - 1).expect("a unit of whole sectors");
    let fields = Fields {
        awupf: sectors,
        nsfeat: 0,
        nawupf: 0,
        nabo: 0,
        nabspf: 0,
        vendor: (unit == 12_288).then_some((sectors, 2, 0)),
        limits: TransferLimits {
            namespace_max: 2 * unit,
            boundary: 0,
            command: 2 * unit,
        },
        ..EBS
    };
    PersistenceProfile::derive(&facts_sized(fields, (1 << 22) / 512)).expect("derives")
}

pub(super) fn atomic_area(unit: u32) -> Area {
    Area::new(profile(unit), PREFIX, BlockWrite::Atomic).expect("the area admits the prefix")
}

pub(super) fn sealed_area() -> Area {
    Area::new(profile(512), PREFIX, BlockWrite::Sealed).expect("the sealed area")
}

fn reset() -> Root {
    Root::reset(
        5,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    )
}

fn atomic_root(unit: u32, format: FormatId, slot: Slot) -> Vec<u8> {
    super::super::super::volume_fixture::root_block(unit, format, &reset(), slot)
}

fn sealed_root(format: FormatId, slot: Slot) -> Vec<u8> {
    sealed_block(format, &reset(), slot)
}

pub(super) fn sealed_block(format: FormatId, root: &Root, slot: Slot) -> Vec<u8> {
    let mut block = vec![0; 4096];
    let area = sealed_area();
    encode_in(Crc32c::detect(), &area, format, root, slot, &mut block);
    block
}

fn image(block: &[u8], slot: Slot) -> Vec<u8> {
    let mut read = vec![0; ROOT_AREA];
    let at = slot.block() as usize * block.len();
    read[at..at + block.len()].copy_from_slice(block);
    read
}

/// `holding` encodes `root` of `format` at `slot` for the sealed layout and each atomic unit distinct from `own`, with
/// the corresponding `BlockWrite` for each layout, including when the root decoder rejects the payload.
fn holding(
    own: u32,
    format: FormatId,
    root: &Root,
    slot: Slot,
) -> Vec<(String, BlockWrite, Vec<u8>)> {
    use super::super::super::volume_fixture::root_block;
    let atomic = UNITS.into_iter().filter(|&unit| unit != own).map(|unit| {
        let block = root_block(unit, format, root, slot);
        (format!("atomic {unit}"), BlockWrite::Atomic, block)
    });
    let sealed = sealed_block(format, root, slot);
    let sealed = ("sealed".to_owned(), BlockWrite::Sealed, sealed);
    atomic.chain([sealed]).collect()
}

/// Each generation-5 root breaks exactly one rule of the root decoder's payload.
fn refused_payloads() -> [(&'static str, Root); 4] {
    [
        (
            "a journal of 5..3",
            Root {
                journal: std::ops::Range { start: 5, end: 3 },
                ..reset()
            },
        ),
        (
            "a stored history above the generation",
            Root {
                history: 7,
                ..reset()
            },
        ),
        (
            "a stored history beside sequence 1",
            Root {
                sequence: 1,
                history: 3,
                incarnation: 3,
                ..reset()
            },
        ),
        (
            "an incarnation above the history",
            Root {
                incarnation: 6,
                ..reset()
            },
        ),
    ]
}

/// Under each atomic unit, `elsewhere` reads `Clear` over a block at another layout's slot B whose header, checksum
/// and slot index verify and whose root payload the root decoder refuses.
#[test]
fn a_verified_header_over_a_root_payload_the_decoder_refuses_reads_clear_at_another_position() {
    let crc = Crc32c::detect();
    for unit in UNITS {
        let area = atomic_area(unit);
        for (payload, root) in refused_payloads() {
            for (layout, write, block) in holding(unit, OTHER, &root, Slot::B) {
                let case = format!("unit {unit}, {layout} slot B, {payload}");
                assert_eq!(
                    verified(crc, &block, write, Slot::B.block()),
                    Ok((OTHER, 5, root.sequence)),
                    "{case}: premise, the header verifies"
                );
                assert_eq!(
                    elsewhere(
                        crc,
                        &area,
                        (&image(&block, Slot::B), READ),
                        0,
                        [false; 2],
                        NONE
                    ),
                    Elsewhere::Clear,
                    "{case}"
                );
            }
        }
    }
}

/// At a flagged nominal slot, `elsewhere` finds a decodable root and reads `Clear` over one whose payload the root
/// decoder refuses.
#[test]
fn a_flagged_nominal_slot_whose_root_payload_the_decoder_refuses_reads_clear() {
    let crc = Crc32c::detect();
    for unit in UNITS {
        let area = atomic_area(unit);
        let read = |root: &Root| {
            let block = super::super::super::volume_fixture::root_block(unit, OTHER, root, Slot::B);
            image(&block, Slot::B)
        };
        assert_eq!(
            elsewhere(crc, &area, (&read(&reset()), READ), 0, [false, true], NONE),
            Elsewhere::Found(Slot::B, Ok(OTHER)),
            "unit {unit}: premise, a decodable root at the flagged slot"
        );
        for (payload, root) in refused_payloads() {
            assert_eq!(
                elsewhere(crc, &area, (&read(&root), READ), 0, [false, true], NONE),
                Elsewhere::Clear,
                "unit {unit}, {payload}"
            );
        }
    }
}

/// `elsewhere` checks sealed slot B at offset 4,096 before atomic slot B at offset 8,192, so it returns the later root of
/// `OWN` only when it skips the earlier refused payload of `OTHER`.
#[test]
fn a_root_payload_the_decoder_refuses_ahead_of_a_verified_root_leaves_the_later_root_found() {
    let crc = Crc32c::detect();
    let (refused, root) = &refused_payloads()[0];
    let early = sealed_block(OTHER, root, Slot::B);
    assert_eq!(
        verified(crc, &early, BlockWrite::Sealed, Slot::B.block()),
        Ok((OTHER, 5, 0)),
        "premise, the sealed header over {refused} verifies"
    );
    let mut read = image(&early, Slot::B);
    read[8192..16_384].copy_from_slice(&atomic_root(8192, OWN, Slot::B));
    assert_eq!(
        elsewhere(
            crc,
            &atomic_area(16_384),
            (&read, READ),
            0,
            [false; 2],
            NONE
        ),
        Elsewhere::Found(Slot::B, Ok(OWN))
    );
}

#[test]
fn a_root_of_each_other_layout_is_found_at_its_own_slot_under_every_unit() {
    let crc = Crc32c::detect();
    for unit in UNITS {
        let area = atomic_area(unit);
        for slot in [Slot::A, Slot::B] {
            for format in [OTHER, OWN] {
                for (layout, _, root) in holding(unit, format, &reset(), slot) {
                    let read = image(&root, slot);
                    let end = (slot.block() as usize + 1) * root.len();
                    let case = format!("unit {unit}, {layout} slot {slot:?}");
                    assert_eq!(
                        elsewhere(crc, &area, (&read, READ), 0, [false; 2], NONE),
                        Elsewhere::Found(slot, Ok(format)),
                        "{case}"
                    );
                    assert_eq!(
                        elsewhere(crc, &area, (&read[..end - 1], READ), 0, [false; 2], NONE),
                        Elsewhere::Clear,
                        "{case}: short of its last byte"
                    );
                }
            }
        }
    }
}

#[test]
fn an_area_s_own_roots_and_a_blank_root_area_hold_no_other_root() {
    let crc = Crc32c::detect();
    let blank = vec![0; ROOT_AREA];
    for unit in UNITS {
        let area = atomic_area(unit);
        let mut own = image(&atomic_root(unit, OWN, Slot::A), Slot::A);
        let b = unit as usize;
        own[b..2 * b].copy_from_slice(&atomic_root(unit, OWN, Slot::B));
        assert_eq!(
            elsewhere(crc, &area, (&own, READ), 0, [false; 2], NONE),
            Elsewhere::Clear,
            "unit {unit}"
        );
        assert_eq!(
            elsewhere(crc, &area, (&blank, READ), 0, [false; 2], NONE),
            Elsewhere::Clear,
            "unit {unit}"
        );
    }
    let mut sealed = image(&sealed_root(OWN, Slot::A), Slot::A);
    sealed[4096..8192].copy_from_slice(&sealed_root(OWN, Slot::B));
    assert_eq!(
        elsewhere(crc, &sealed_area(), (&sealed, READ), 0, [false; 2], NONE),
        Elsewhere::Clear
    );
}

fn resealed(mut block: Vec<u8>, edit: impl FnOnce(&mut [u8])) -> Vec<u8> {
    edit(&mut block);
    super::super::sealed_tests::reseal(&mut block);
    block
}

#[test]
fn a_position_reads_another_version_whole_and_every_other_damage_as_no_root() {
    let crc = Crc32c::detect();
    let root = atomic_root(4096, OTHER, Slot::B);
    let version = |block: &mut [u8]| block[8..10].copy_from_slice(&0x8003u16.to_le_bytes());
    let foreign = resealed(root.clone(), version);
    let role = resealed(root.clone(), |block| {
        version(block);
        block[10] = 2;
    });
    assert_eq!(
        verified(crc, &root, BlockWrite::Atomic, 1),
        Ok((OTHER, 5, 0))
    );
    assert_eq!(
        verified(crc, &foreign, BlockWrite::Atomic, 1),
        Err(Undecodable::Foreign { version: 0x8003 })
    );
    assert_eq!(
        verified(crc, &role, BlockWrite::Atomic, 1),
        Err(Undecodable::Unsupported { version: 0x8003 })
    );
    let area = atomic_area(8192);
    assert_eq!(
        elsewhere(
            crc,
            &area,
            (&image(&foreign, Slot::B), READ),
            0,
            [false; 2],
            NONE
        ),
        Elsewhere::Found(Slot::B, Err(Undecodable::Foreign { version: 0x8003 }))
    );
    assert_eq!(
        elsewhere(
            crc,
            &area,
            (&image(&foreign, Slot::A), READ),
            0,
            [false; 2],
            NONE
        ),
        Elsewhere::Found(Slot::A, Err(Undecodable::Foreign { version: 0x8003 })),
        "a whole root of another version at byte 0 is found at slot A"
    );
    let flipped = |block: &[u8], at: usize| {
        let mut block = block.to_vec();
        block[at] ^= 1;
        block
    };
    let torn = flipped(&root, 200);
    let wide = resealed(root.clone(), |block| {
        block[12..16].copy_from_slice(&8192u32.to_le_bytes());
    });
    let sector = resealed(flipped(&sealed_root(OTHER, Slot::B), 512), |_| {});
    let sealed = sealed_root(OTHER, Slot::B);
    let unit = |block: &mut [u8]| block[12..16].copy_from_slice(&8192u32.to_le_bytes());
    let foreign_wide = resealed(foreign.clone(), unit);
    let role_wide = resealed(role, unit);
    let unmagic = resealed(root.clone(), |block| block[0] ^= 1);
    let other_role = resealed(root.clone(), |block| block[10] = 2);
    let no_format = resealed(root.clone(), |block| block[24..40].fill(0));
    let no_generation = resealed(root.clone(), |block| block[40..48].fill(0));
    let invalid = [
        (
            "no magic, the crc resealed",
            verified(crc, &unmagic, BlockWrite::Atomic, 1),
        ),
        (
            "another role under this version, the crc resealed",
            verified(crc, &other_role, BlockWrite::Atomic, 1),
        ),
        (
            "a zero format ID, the crc resealed",
            verified(crc, &no_format, BlockWrite::Atomic, 1),
        ),
        (
            "generation zero, the crc resealed",
            verified(crc, &no_generation, BlockWrite::Atomic, 1),
        ),
        (
            "another version and another recorded unit, the root's role",
            verified(crc, &foreign_wide, BlockWrite::Atomic, 1),
        ),
        (
            "another version and another recorded unit, another role",
            verified(crc, &role_wide, BlockWrite::Atomic, 1),
        ),
        ("a failed crc", verified(crc, &torn, BlockWrite::Atomic, 1)),
        (
            "no magic",
            verified(crc, &flipped(&root, 0), BlockWrite::Atomic, 1),
        ),
        (
            "another version, a failed crc",
            verified(crc, &flipped(&foreign, 200), BlockWrite::Atomic, 1),
        ),
        (
            "another recorded unit",
            verified(crc, &wide, BlockWrite::Atomic, 1),
        ),
        (
            "another slot's index",
            verified(crc, &root, BlockWrite::Atomic, 0),
        ),
        (
            "an atomic root read as sealed",
            verified(crc, &root, BlockWrite::Sealed, 1),
        ),
        (
            "a sealed root read as atomic",
            verified(crc, &sealed, BlockWrite::Atomic, 1),
        ),
        (
            "a sector of another write",
            verified(crc, &sector, BlockWrite::Sealed, 1),
        ),
    ];
    for (case, read) in invalid {
        assert_eq!(read, Err(Undecodable::Invalid), "{case}");
    }
    assert_eq!(
        verified(crc, &sealed, BlockWrite::Sealed, 1),
        Ok((OTHER, 5, 0))
    );
    assert_eq!(
        elsewhere(
            crc,
            &area,
            (&image(&torn, Slot::B), READ),
            0,
            [false; 2],
            NONE
        ),
        Elsewhere::Clear
    );
}

#[test]
fn a_whole_root_of_another_version_is_refused_at_the_slot_of_the_layout_that_holds_it() {
    use super::super::MetadataOutcome::{ForeignFormat, Unsupported};
    let version = 0x8003;
    let foreign = Undecodable::Foreign { version };
    let unsupported = Undecodable::Unsupported { version };
    let (valid, invalid) = (super::below(OWN), super::invalid());
    for slot in [Slot::A, Slot::B] {
        for (a, b) in [(&valid, &invalid), (&invalid, &valid), (&valid, &valid)] {
            for whole in [foreign, unsupported] {
                assert_eq!(
                    beside(a, b, (slot, whole)),
                    Unsupported { slot, version },
                    "{whole:?} at {slot:?} beside {a:?} and {b:?}"
                );
            }
        }
        assert_eq!(
            beside(&invalid, &invalid, (slot, foreign)),
            ForeignFormat { slot, version },
            "{slot:?}"
        );
        assert_eq!(
            beside(&invalid, &invalid, (slot, unsupported)),
            Unsupported { slot, version },
            "{slot:?}"
        );
    }
}

#[test]
fn an_atomic_area_s_candidates_are_its_blocks_behind_the_nominal_pair_inside_the_root_area() {
    let blocks = |unit| candidates(&atomic_area(unit), None).collect::<Vec<_>>();
    assert_eq!(blocks(4096), [2, 3, 4, 5, 6, 7]);
    assert_eq!(blocks(8192), [2, 3]);
    assert_eq!(blocks(12_288), [2]);
    assert_eq!(blocks(16_384), Vec::<u64>::new());
}

#[test]
fn a_12288_byte_area_finds_a_16384_byte_slot_b_only_behind_its_third_block() {
    let crc = Crc32c::detect();
    let area = atomic_area(12_288);
    let read = image(&atomic_root(16_384, OTHER, Slot::B), Slot::B);
    assert_eq!(
        elsewhere(crc, &area, (&read[..24_576], READ), 0, [false; 2], NONE),
        Elsewhere::Clear
    );
    assert_eq!(
        elsewhere(crc, &area, (&read, READ), 0, [false; 2], NONE),
        Elsewhere::Found(Slot::B, Ok(OTHER))
    );
}

#[test]
fn a_slot_that_ends_at_or_before_the_covered_end_is_not_verified_again() {
    let crc = Crc32c::detect();
    let area = atomic_area(12_288);
    let read = image(&atomic_root(16_384, OTHER, Slot::B), Slot::B);
    assert_eq!(
        elsewhere(crc, &area, (&read, READ), 32_768, [false; 2], NONE),
        Elsewhere::Clear
    );
    assert_eq!(
        elsewhere(crc, &area, (&read, READ), 32_767, [false; 2], NONE),
        Elsewhere::Found(Slot::B, Ok(OTHER))
    );
    assert_eq!(
        elsewhere(crc, &area, (&read, READ), 24_576, [false; 2], NONE),
        Elsewhere::Found(Slot::B, Ok(OTHER))
    );
}

/// `elsewhere` verifies a root only at the slot whose index the root records.
#[test]
fn a_root_that_records_the_other_slot_s_index_is_no_root_at_a_position() {
    let crc = Crc32c::detect();
    for unit in UNITS {
        let area = atomic_area(unit);
        for slot in [Slot::A, Slot::B] {
            for (layout, _, root) in holding(unit, OTHER, &reset(), slot.other()) {
                assert_eq!(
                    elsewhere(crc, &area, (&image(&root, slot), READ), 0, [false; 2], NONE),
                    Elsewhere::Clear,
                    "unit {unit}, {layout}: slot {:?}'s root at slot {slot:?}",
                    slot.other()
                );
            }
        }
    }
}

#[test]
fn a_verified_root_is_returned_ahead_of_an_unread_position_of_the_same_call() {
    let crc = Crc32c::detect();
    let area = atomic_area(4096);
    let read = image(&atomic_root(8192, OTHER, Slot::B), Slot::B);
    assert_eq!(
        elsewhere(crc, &area, (&vec![0; ROOT_AREA], !1), 0, [false; 2], NONE),
        Elsewhere::Unread,
        "premise: the unread piece 0 leaves a position open"
    );
    assert_eq!(
        elsewhere(crc, &area, (&read, !1), 0, [false; 2], NONE),
        Elsewhere::Found(Slot::B, Ok(OTHER)),
        "the 8,192-byte layout's slot B, read whole, verifies in the same call"
    );
}

#[test]
fn a_position_whose_framing_was_read_and_rules_it_out_leaves_no_unread_candidate() {
    let crc = Crc32c::detect();
    let blank = vec![0; ROOT_AREA];
    for (unit, pieces, found) in [
        (16_384, 0b1111, Elsewhere::Clear),
        (16_384, 0b1111_0000, Elsewhere::Unread),
        (12_288, 0b111, Elsewhere::Unread),
        (8192, 0b11, Elsewhere::Unread),
        (4096, 0b1, Elsewhere::Unread),
        (4096, !0b10_0000, Elsewhere::Clear),
    ] {
        assert_eq!(
            elsewhere(
                crc,
                &atomic_area(unit),
                (&blank, pieces),
                0,
                [false; 2],
                NONE
            ),
            found,
            "unit {unit}, pieces {pieces:#b}"
        );
    }
}

#[test]
fn a_plausible_position_with_an_unread_piece_stays_unread_until_it_verifies_whole() {
    let crc = Crc32c::detect();
    let area = atomic_area(16_384);
    let read = image(&atomic_root(12_288, OTHER, Slot::B), Slot::B);
    assert_eq!(
        elsewhere(crc, &area, (&read, 0b1111), 0, [false; 2], NONE),
        Elsewhere::Unread
    );
    assert_eq!(
        elsewhere(crc, &area, (&read, READ), 0, [false; 2], NONE),
        Elsewhere::Found(Slot::B, Ok(OTHER))
    );
    let mut unfamiliar = read.clone();
    unfamiliar[12_288 + 8..12_288 + 10].copy_from_slice(&0x9000u16.to_le_bytes());
    assert_eq!(
        elsewhere(crc, &area, (&unfamiliar, 0b1111), 0, [false; 2], NONE),
        Elsewhere::Unread,
        "an unfamiliar version keeps the position plausible"
    );
    let mut sectored = read;
    sectored[12_288 + 8..12_288 + 10].copy_from_slice(&0x8005u16.to_le_bytes());
    assert_eq!(
        elsewhere(crc, &area, (&sectored, 0b1111), 0, [false; 2], NONE),
        Elsewhere::Clear,
        "the sealed layout's version rules out an atomic position"
    );
}

#[test]
fn a_head_too_short_to_judge_rules_no_position_out_and_a_slot_shorter_than_a_head_holds_no_root() {
    let crc = Crc32c::detect();
    for unit in UNITS {
        let len = unit as usize;
        let root = atomic_root(unit, OTHER, Slot::B);
        for held in [0, 8, 15] {
            assert!(
                !excluded(&root[..held], len, BlockWrite::Atomic),
                "unit {unit}: the first {held} bytes of a root"
            );
            assert!(
                !excluded(&vec![0; held], len, BlockWrite::Atomic),
                "unit {unit}: {held} zero bytes"
            );
        }
        assert!(
            !excluded(&root[..16], len, BlockWrite::Atomic),
            "unit {unit}: the 16 bytes that hold the magic, the version and the unit"
        );
        assert!(
            excluded(&[0; 16], len, BlockWrite::Atomic),
            "unit {unit}: 16 bytes without the magic"
        );
        assert!(
            excluded(&root[..16], len + 4096, BlockWrite::Atomic),
            "unit {unit}: another recorded unit"
        );
        assert!(
            excluded(&root[..16], len, BlockWrite::Sealed),
            "unit {unit}: the atomic layout's version at a sealed position"
        );
        for held in [0usize, 16, 143] {
            let mut short = root[..held].to_vec();
            if held >= 16 {
                short[12..16].copy_from_slice(&(held as u32).to_le_bytes());
            }
            if held >= 68 {
                super::super::sealed_tests::reseal(&mut short);
            }
            assert!(
                !excluded(&short, held, BlockWrite::Atomic),
                "unit {unit}: a slot of {held} bytes that records its own length is not ruled out by its head"
            );
            assert_eq!(
                verified(crc, &short, BlockWrite::Atomic, Slot::B.block()),
                Err(Undecodable::Invalid),
                "unit {unit}: a slot of {held} bytes"
            );
        }
    }
}

const LONGER: [usize; 4] = [20_480, 24_576, 28_672, 32_768];

/// A root area that holds slot A of the atomic layout of `len`-byte blocks under `version` and format `OTHER`, and
/// zeros behind it.
fn longer_slot_a(len: usize, version: u16) -> Vec<u8> {
    let unit = u32::try_from(len).expect("a root unit");
    let block = resealed(atomic_root(unit, OTHER, Slot::A), |block| {
        block[8..10].copy_from_slice(&version.to_le_bytes());
    });
    image(&block, Slot::A)
}

fn longer_slot_a_beside_slot_b(len: usize, unit: u32) -> Vec<u8> {
    let mut read = longer_slot_a(len, 0x8003);
    let at = unit as usize;
    read[at..2 * at].copy_from_slice(&atomic_root(unit, OWN, Slot::B));
    super::super::sealed_tests::reseal(&mut read[..len]);
    read
}

#[test]
fn a_pending_or_committed_atomic_area_finds_a_whole_slot_a_of_20480_to_32768_bytes() {
    let crc = Crc32c::detect();
    let foreign = Undecodable::Foreign { version: 0x8003 };
    for unit in UNITS {
        let area = atomic_area(unit);
        for len in LONGER {
            for label in [Labeled::Pending(OWN), Labeled::Committed(OWN)] {
                let case = format!("unit {unit}, slot A of {len} bytes, {label:?}");
                let read = longer_slot_a_beside_slot_b(len, unit);
                let b = unit as usize;
                assert_eq!(
                    (
                        verified(crc, &read[..len], BlockWrite::Atomic, 0),
                        verified(crc, &read[b..2 * b], BlockWrite::Atomic, 1)
                    ),
                    (Err(foreign), Ok((OWN, 5, 0))),
                    "{case}: premise, both slots verify"
                );
                assert_eq!(
                    elsewhere(crc, &area, (&read, READ), 0, [true, false], label),
                    Elsewhere::Found(Slot::A, Err(foreign)),
                    "{case}: beside a valid nominal slot B"
                );
                assert_eq!(
                    elsewhere(
                        crc,
                        &area,
                        (&read[..len - 1], READ),
                        0,
                        [true, false],
                        label
                    ),
                    Elsewhere::Clear,
                    "{case}: short of its last byte"
                );
                let current = longer_slot_a(len, 0x8004);
                assert_eq!(
                    elsewhere(crc, &area, (&current, READ), 0, [false; 2], label),
                    Elsewhere::Found(Slot::A, Ok(OTHER)),
                    "{case}: a root of this version"
                );
                let mut changed = longer_slot_a(len, 0x8003);
                changed[len - 9] ^= 1;
                assert_eq!(
                    elsewhere(crc, &area, (&changed, READ), 0, [false; 2], label),
                    Elsewhere::Clear,
                    "{case}: one bit changed ahead of the trailer"
                );
                let mut named = longer_slot_a(len, 0x8003);
                named[12..16].copy_from_slice(&36_864u32.to_le_bytes());
                super::super::sealed_tests::reseal(&mut named[..len]);
                assert_eq!(
                    elsewhere(crc, &area, (&named, READ), 0, [false; 2], label),
                    Elsewhere::Clear,
                    "{case}: a head that records 36,864 bytes"
                );
            }
        }
    }
}

/// In [`longer_slot_a`] the head at byte 0 records a unit above 16,384 bytes and each slot B of the sealed layout and
/// of the atomic layouts of 4,096 to 16,384 bytes starts on zeros, so each of those ten positions reads clear.
#[test]
fn a_sealed_a_shared_and_an_unlabeled_area_read_clear_over_a_whole_slot_a_of_20480_to_32768_bytes()
{
    let crc = Crc32c::detect();
    let every = [
        Labeled::Shared,
        Labeled::Unlabeled,
        Labeled::Pending(OWN),
        Labeled::Committed(OWN),
    ];
    for len in LONGER {
        let read = longer_slot_a(len, 0x8003);
        for label in every {
            assert_eq!(
                elsewhere(crc, &sealed_area(), (&read, READ), 0, [false; 2], label),
                Elsewhere::Clear,
                "the sealed area, slot A of {len} bytes, {label:?}"
            );
        }
        for unit in UNITS {
            for label in [Labeled::Shared, Labeled::Unlabeled] {
                assert_eq!(
                    elsewhere(crc, &atomic_area(unit), (&read, READ), 0, [false; 2], label),
                    Elsewhere::Clear,
                    "unit {unit}, slot A of {len} bytes, {label:?}"
                );
            }
        }
    }
}

#[test]
fn a_slot_a_of_24576_to_32768_bytes_with_an_unread_piece_leaves_the_result_clear() {
    let crc = Crc32c::detect();
    for unit in UNITS {
        let area = atomic_area(unit);
        for len in [24_576, 28_672, 32_768] {
            let read = longer_slot_a(len, 0x8003);
            for label in [Labeled::Pending(OWN), Labeled::Committed(OWN)] {
                assert_eq!(
                    elsewhere(crc, &area, (&read, READ), 0, [false; 2], label),
                    Elsewhere::Found(Slot::A, Err(Undecodable::Foreign { version: 0x8003 })),
                    "unit {unit}, slot A of {len} bytes, {label:?}: premise, read whole it is found"
                );
                for piece in 5..len / 4096 {
                    assert_eq!(
                        elsewhere(crc, &area, (&read, !(1 << piece)), 0, [false; 2], label),
                        Elsewhere::Clear,
                        "unit {unit}, slot A of {len} bytes, piece {piece} unread, {label:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_slot_a_of_20480_to_32768_bytes_with_a_failed_checksum_is_no_damage() {
    let crc = Crc32c::detect();
    for unit in [4096, 8192, 12_288] {
        let area = atomic_area(unit);
        let mut torn = image(&atomic_root(16_384, OTHER, Slot::B), Slot::B);
        torn[16_384 + 300] ^= 1;
        assert!(
            damaged(crc, &area, &torn, OWN),
            "unit {unit}: premise, a 16,384-byte slot B with a failed checksum is damage"
        );
    }
    for unit in UNITS {
        let area = atomic_area(unit);
        for len in LONGER {
            let mut read = longer_slot_a(len, 0x8004);
            read[len - 9] ^= 1;
            assert!(
                !damaged(crc, &area, &read, OWN),
                "unit {unit}, slot A of {len} bytes"
            );
        }
    }
}

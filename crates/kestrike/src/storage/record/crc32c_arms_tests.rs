//! The checksum is crc32c (Castagnoli): reflected polynomial 0x82F63B78, initial value and final
//! xor 0xFFFFFFFF, check value 0xE3069283 for "123456789". `Crc32c::checksum` is the function that value is
//! stated for, and every mechanism (the portable table, the detected one, and each hardware mechanism the host
//! has) answers through it, so the scenario asks every mechanism the same questions.
//!
//! The reference here is written from those three parameters alone, bit by bit, and shares no code
//! with the tree. Premises, checked before any judgment: the reference itself returns the check value, and
//! the mechanism list holds the table and the detected mechanism.
//!
//! Judgments: for every mechanism, `checksum` over inputs of lengths below and above 8, 176, 256 and 384
//! bytes, at an aligned and an unaligned start, equals the reference; and a `RunningCrc` fed the same bytes,
//! whole or in two pieces, finishes to the same value. `crc32c_tests` holds the check value and the checksum
//! of no bytes for every mechanism.
//!
//! The copying update has its own judgments, for every mechanism: over inputs below, at and above the
//! aarch64 fold's 240-byte step, at aligned and unaligned starts, whole and in two to four updates,
//! `update_and_copy` finishes to the reference and to what the plain update finishes to over the same pieces,
//! and its target, between guard bytes, holds exactly the input; and for a payload written in two copying
//! updates, what a mechanism wrote is the table's `checksum` of the copy that mechanism stored, and what the
//! table wrote is that mechanism's `checksum` of the copy the table stored. One more premise ties the detected
//! mechanism's copying update to the CPU: counted across its `update_and_copy` calls alone, the aarch64
//! carry-less multiply fold ran exactly when the CPU has the CRC and AES extensions, so on such a CPU these
//! cases went through that fold's copy and on every other host through none of it.
//!
//! Each test computes its results into plain values first and asserts last, so a failed check ends in the
//! test's own result line.

use super::crc32c::{Crc32c, TABLE};
use super::crc32c_tests::mechanisms;
use crate::isa_witness::{Kernel, detected, runs};

/// The property's parameters.
const POLYNOMIAL: u32 = 0x82F6_3B78;
const INITIAL: u32 = 0xFFFF_FFFF;
const FINAL_XOR: u32 = 0xFFFF_FFFF;
/// The property's check input and value.
const CHECK_INPUT: &[u8] = b"123456789";
const CHECK_VALUE: u32 = 0xE306_9283;

/// Lengths below, at and above 8, 176, 256 and 384 bytes, and a few far from them.
const LENGTHS: [usize; 18] = [
    0, 1, 7, 8, 9, 175, 176, 177, 255, 256, 257, 383, 384, 385, 1023, 1024, 4096, 4099,
];

/// crc32c of `bytes`, one bit at a time: the register starts at the initial value, each byte enters at the
/// low end, a set low bit shifts out through the reflected polynomial, and the final xor ends it.
pub(super) fn reference(bytes: &[u8]) -> u32 {
    let mut register = INITIAL;
    for &byte in bytes {
        register ^= u32::from(byte);
        for _ in 0..8 {
            let low = register & 1;
            register >>= 1;
            if low == 1 {
                register ^= POLYNOMIAL;
            }
        }
    }
    register ^ FINAL_XOR
}

#[unit_fixture]
/// `len` bytes that repeat with no short period: a 64-bit linear congruential sequence from `seed`, its top
/// byte taken each step.
fn stream(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 56) as u8
        })
        .collect()
}

#[unit_fixture]
/// `len + 1` bytes of [`stream`], seeded by `len`; a test reads `len` of them from offset 0 or 1.
fn input(len: usize) -> Vec<u8> {
    stream(len + 1, 0x9E37_79B9_7F4A_7C15u64 ^ len as u64)
}

/// The aarch64 carry-less multiply fold's step in bytes: that mechanism's copying update passes a shorter
/// input through the CRC instructions alone and folds a longer one a step at a time, so the copying cases
/// place their lengths and cuts around it.
const STEP: usize = 240;

/// Bytes kept on each side of a copy target, to show the copy writes its target and nothing else.
const GUARD: usize = 32;

const GUARD_BYTE: u8 = 0xA5;

/// One copying case: an input length, the offset of its first byte in its buffer, and the lengths of the
/// updates the input is split over, the last update taking the rest.
struct CopyCase {
    name: &'static str,
    len: usize,
    offset: usize,
    splits: &'static [usize],
}

const COPY_CASES: &[CopyCase] = &[
    CopyCase {
        name: "empty",
        len: 0,
        offset: 0,
        splits: &[],
    },
    CopyCase {
        name: "one byte",
        len: 1,
        offset: 0,
        splits: &[],
    },
    CopyCase {
        name: "the check string's length",
        len: 9,
        offset: 3,
        splits: &[],
    },
    CopyCase {
        name: "below one step, word tail",
        len: 100,
        offset: 1,
        splits: &[],
    },
    CopyCase {
        name: "one byte below one step",
        len: STEP - 1,
        offset: 0,
        splits: &[],
    },
    CopyCase {
        name: "exactly one step",
        len: STEP,
        offset: 0,
        splits: &[],
    },
    CopyCase {
        name: "exactly one step, unaligned",
        len: STEP,
        offset: 5,
        splits: &[],
    },
    CopyCase {
        name: "one step and one byte",
        len: STEP + 1,
        offset: 0,
        splits: &[],
    },
    CopyCase {
        name: "two whole steps",
        len: 2 * STEP,
        offset: 7,
        splits: &[],
    },
    CopyCase {
        name: "three steps with a tail",
        len: 3 * STEP + 77,
        offset: 0,
        splits: &[],
    },
    CopyCase {
        name: "one transfer unit and a tail",
        len: 4096 + 13,
        offset: 2,
        splits: &[],
    },
    CopyCase {
        name: "many steps",
        len: 64 * STEP + 239,
        offset: 0,
        splits: &[],
    },
    CopyCase {
        name: "short then short",
        len: 150,
        offset: 0,
        splits: &[60],
    },
    CopyCase {
        name: "short then several steps",
        len: 3 * STEP + 100,
        offset: 4,
        splits: &[17],
    },
    CopyCase {
        name: "one step then one step",
        len: 2 * STEP,
        offset: 0,
        splits: &[STEP],
    },
    CopyCase {
        name: "several steps then a short tail",
        len: 3 * STEP + 31,
        offset: 0,
        splits: &[3 * STEP],
    },
    CopyCase {
        name: "a split inside a step",
        len: 4 * STEP,
        offset: 6,
        splits: &[STEP + 113],
    },
    CopyCase {
        name: "three updates",
        len: 5 * STEP + 9,
        offset: 0,
        splits: &[STEP + 1, 2 * STEP + 40],
    },
    CopyCase {
        name: "four updates with an empty one",
        len: 2 * STEP + 50,
        offset: 1,
        splits: &[STEP, 0, 49],
    },
];

#[unit_fixture]
/// The premises every test here rests on.
fn premises(all: &[(&'static str, Crc32c)]) {
    assert_eq!(
        reference(CHECK_INPUT),
        CHECK_VALUE,
        "premise reference-returns-the-check-value: the bit-by-bit reference is not crc32c"
    );
    assert_eq!(
        reference(b""),
        0,
        "premise reference-returns-the-check-value: the bit-by-bit reference of no bytes is not 0"
    );
    for needed in ["table", "detected"] {
        assert!(
            all.iter().any(|(name, _)| *name == needed),
            "premise mechanisms-listed: the mechanism list lacks `{needed}`"
        );
    }
}

#[unit_fixture]
/// The premise that the detected mechanism's copying update is the one the CPU calls for: `folded`, the
/// growth of the carry-less multiply fold's count across the `update_and_copy` calls of the `detected` entry
/// alone, is positive exactly on a CPU with the CRC and AES extensions. The plain update and `checksum` reach
/// the same fold, so a count taken around anything but the copying calls would also pass for a mechanism
/// whose copy goes another way.
fn the_detected_copy_folds_where_the_cpu_can(folded: usize) {
    let extensions = detected!(aarch64: "crc", "aes");
    assert_eq!(
        folded > 0,
        extensions.present,
        "premise the-detected-copy-folds: the detected mechanism's copying updates ran the carry-less \
         multiply fold {folded} times on a host with {}",
        extensions.features
    );
}

/// A case in which a mechanism's answer differs from the reference.
#[derive(Debug)]
#[allow(dead_code)]
struct Differs {
    mechanism: &'static str,
    len: usize,
    offset: usize,
    /// How the bytes reached the mechanism.
    path: &'static str,
    got: u32,
    reference: u32,
}

/// The first judgment: over every length and both starts, `checksum` equals the bit-by-bit crc32c,
/// and a `RunningCrc` started from the same mechanism and fed the same bytes at once finishes to that value
/// too, so the two agree with each other.
#[test]
fn every_mechanism_matches_the_bit_by_bit_crc32c_at_every_length() {
    let all = mechanisms();
    let mut cases = 0usize;
    let mut differs = Vec::new();
    for len in LENGTHS {
        let bytes = input(len);
        for offset in [0, 1] {
            let bytes = &bytes[offset..offset + len];
            let reference = reference(bytes);
            for &(mechanism, crc) in &all {
                let mut running = crc.start();
                running.update(bytes);
                for (path, got) in [
                    ("checksum", crc.checksum(bytes)),
                    ("running", running.finish()),
                ] {
                    cases += 1;
                    if got != reference {
                        differs.push(Differs {
                            mechanism,
                            len,
                            offset,
                            path,
                            got,
                            reference,
                        });
                    }
                }
            }
        }
    }

    premises(&all);
    assert_eq!(
        cases,
        LENGTHS.len() * 2 * all.len() * 2,
        "every length, start, mechanism and path ran"
    );
    assert!(
        differs.is_empty(),
        "checksum and RunningCrc equal crc32c with polynomial {POLYNOMIAL:#010X}, initial value and final xor \
         0xFFFFFFFF; {} of {cases} cases differ, the first: {:?}",
        differs.len(),
        differs.first()
    );
}

/// The comparison on the path `checksum` does not answer: a `RunningCrc` fed the bytes in two pieces, at
/// every cut of a short input and at cuts around the lengths above, finishes to the bit-by-bit crc32c. It
/// shows the reference, the inputs and the mechanism list hold up where `checksum` is not what answers.
#[test]
fn a_running_crc_fed_in_two_pieces_finishes_to_the_bit_by_bit_crc32c() {
    let all = mechanisms();
    let mut cases = 0usize;
    let mut differs = Vec::new();
    for len in LENGTHS {
        let bytes = input(len);
        let bytes = &bytes[..len];
        let reference = reference(bytes);
        let cuts: Vec<usize> = if len <= 9 {
            (0..=len).collect()
        } else {
            [0, 1, 7, 8, 9, len / 2, len - 9, len - 8, len - 1, len].to_vec()
        };
        for cut in cuts {
            for &(mechanism, crc) in &all {
                let mut running = crc.start();
                running.update(&bytes[..cut]);
                running.update(&bytes[cut..]);
                let got = running.finish();
                cases += 1;
                if got != reference {
                    differs.push(Differs {
                        mechanism,
                        len,
                        offset: cut,
                        path: "running, cut at offset",
                        got,
                        reference,
                    });
                }
            }
        }
    }

    premises(&all);
    assert!(cases > 0, "some case ran");
    assert!(
        differs.is_empty(),
        "a RunningCrc fed in two pieces finishes to crc32c; {} of {cases} cases differ, the first: {:?}",
        differs.len(),
        differs.first()
    );
}

/// The copying update's judgment: over every copying case and mechanism, a `RunningCrc` fed the input
/// through `update_and_copy`, whole or in two to four updates, finishes to the bit-by-bit crc32c and to what
/// the plain update finishes to over the same pieces, its target holds exactly the input, and the guard
/// bytes on either side of the target keep their value. The fold's count is read around each copying call
/// of the `detected` entry, for the premise that those calls folded.
#[test]
fn every_mechanism_copying_update_finishes_to_the_bit_by_bit_crc32c_and_copies_its_input() {
    let all = mechanisms();
    let mut cases = 0usize;
    let mut differs = Vec::new();
    let mut unlike_plain = Vec::new();
    let mut miscopied = Vec::new();
    let mut outside = Vec::new();
    let mut folded = 0usize;
    for (number, case) in COPY_CASES.iter().enumerate() {
        let buffer = stream(case.offset + case.len, 0x5EED_0000 + number as u64);
        let bytes = &buffer[case.offset..];
        let reference = reference(bytes);
        for &(mechanism, crc) in &all {
            let mut target = vec![GUARD_BYTE; GUARD + case.len + GUARD];
            let (mut copying, mut plain) = (crc.start(), crc.start());
            let mut at = 0;
            for piece in case.splits.iter().copied().chain([usize::MAX]) {
                let end = at + piece.min(case.len - at);
                let before = runs(Kernel::CrcPmull);
                copying.update_and_copy(&bytes[at..end], &mut target[GUARD + at..GUARD + end]);
                if mechanism == "detected" {
                    folded += runs(Kernel::CrcPmull) - before;
                }
                plain.update(&bytes[at..end]);
                at = end;
            }
            let (got, plain) = (copying.finish(), plain.finish());
            let (front, rest) = target.split_at(GUARD);
            let (copied, back) = rest.split_at(case.len);
            cases += 1;
            if got != reference {
                differs.push(Differs {
                    mechanism,
                    len: case.len,
                    offset: case.offset,
                    path: case.name,
                    got,
                    reference,
                });
            }
            if got != plain {
                unlike_plain.push((mechanism, case.name));
            }
            if copied != bytes {
                miscopied.push((mechanism, case.name));
            }
            if front.iter().chain(back).any(|&byte| byte != GUARD_BYTE) {
                outside.push((mechanism, case.name));
            }
        }
    }

    premises(&all);
    the_detected_copy_folds_where_the_cpu_can(folded);
    assert_eq!(
        cases,
        COPY_CASES.len() * all.len(),
        "every copying case ran under every mechanism"
    );
    assert!(
        differs.is_empty(),
        "a copying update finishes to crc32c; {} of {cases} cases differ, the first: {:?}",
        differs.len(),
        differs.first()
    );
    assert!(
        unlike_plain.is_empty(),
        "a copying update finishes to what the plain update finishes to over the same pieces; these differ: \
         {unlike_plain:?}"
    );
    assert!(
        miscopied.is_empty(),
        "a copying update's target holds exactly its input; these do not: {miscopied:?}"
    );
    assert!(
        outside.is_empty(),
        "a copying update writes its target and nothing else; these changed a guard byte: {outside:?}"
    );
}

/// A record's checksum written under one mechanism verifies under another: for a payload of several steps
/// written in two copying updates, the value a mechanism wrote is the table's `checksum` of the copy that
/// mechanism stored, the value the table wrote is that mechanism's `checksum` of the copy the table stored,
/// and the value the mechanism wrote is the bit-by-bit crc32c of the payload. The fold's count is read
/// around the two copying calls of the `detected` entry, for the premise that those calls folded.
#[test]
fn a_checksum_a_copying_update_wrote_verifies_between_each_mechanism_and_the_table() {
    let all = mechanisms();
    let payload = stream(6 * STEP + 123, 0xC0DE);
    let (head, tail) = payload.split_at(STEP + 57);
    let written = |crc: Crc32c| {
        let mut stored = vec![0u8; payload.len()];
        let (stored_head, stored_tail) = stored.split_at_mut(head.len());
        let mut running = crc.start();
        let before = runs(Kernel::CrcPmull);
        running.update_and_copy(head, stored_head);
        running.update_and_copy(tail, stored_tail);
        let folds = runs(Kernel::CrcPmull) - before;
        (running.finish(), stored, folds)
    };
    let bit_by_bit = reference(&payload);
    let (by_table, stored_by_table, _) = written(TABLE);
    let mut cases = 0usize;
    let mut differs = Vec::new();
    let mut folded = 0usize;
    for &(mechanism, crc) in &all {
        let (by_mechanism, stored_by_mechanism, folds) = written(crc);
        if mechanism == "detected" {
            folded += folds;
        }
        for (path, got, reference) in [
            (
                "the table's checksum of the copy the mechanism stored, against what the mechanism wrote",
                TABLE.checksum(&stored_by_mechanism),
                by_mechanism,
            ),
            (
                "the mechanism's checksum of the copy the table stored, against what the table wrote",
                crc.checksum(&stored_by_table),
                by_table,
            ),
            (
                "what the mechanism wrote, against the bit-by-bit crc32c",
                by_mechanism,
                bit_by_bit,
            ),
        ] {
            cases += 1;
            if got != reference {
                differs.push(Differs {
                    mechanism,
                    len: payload.len(),
                    offset: head.len(),
                    path,
                    got,
                    reference,
                });
            }
        }
    }

    premises(&all);
    the_detected_copy_folds_where_the_cpu_can(folded);
    assert_eq!(
        cases,
        3 * all.len(),
        "every comparison ran under every mechanism"
    );
    assert!(
        differs.is_empty(),
        "a checksum written under one mechanism verifies under another; {} of {cases} comparisons differ, \
         the first: {:?}",
        differs.len(),
        differs.first()
    );
}

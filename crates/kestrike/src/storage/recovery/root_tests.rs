//! The tests check the root codec against golden blocks with hand-computed offsets and use the same blocks to check the root-slot reader. They verify the decode order required by WHOLE-OR-ABSENT and the bootstrap decision for every pair of slot probes.

use super::super::device::BlockWrite;
use super::super::record::Crc32c;
use super::block::{
    FormatId, Header, Layout, Role, RootRead, Roots, Undecodable, roots, seal, verified,
};
use super::layout::Slot;
use super::root::{Decision, Labeled, Probed, Root, continued, decide, decode, encode, highest};
use super::{MetadataOutcome, ROOT_AREA};

const LAYOUT: Layout = Layout {
    unit: 4096,
    metadata_units: 2,
};
const FORMAT: FormatId = FormatId([
    0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F, 0x20,
]);

/// Slot A's golden root: generation 7, root sequence 3, content incarnation 5 and the empty range `[9, 9)`, the crc32c computed outside this crate.
const EMPTY: &[u8] = include_bytes!("../../sim/fixtures/root-empty-range-v8004.block");
/// Slot B's golden root: the same fields with the one-block range `[9, 10)`.
const ONE: &[u8] = include_bytes!("../../sim/fixtures/root-one-block-range-v8004.block");
/// The two golden roots of encoding version `0x8003`, whose prefix layout put checkpoint units inside the root blocks.
const PREVIOUS: [&[u8]; 2] = [
    include_bytes!("../../sim/fixtures/root-empty-range.block"),
    include_bytes!("../../sim/fixtures/root-one-block-range.block"),
];

/// The tenure session every decision below writes under: `g = 1`, `a = 2`.
fn session() -> super::Session {
    super::session_at(1, 0)
}

fn golden(journal: std::ops::Range<u64>) -> Root {
    Root {
        generation: 7,
        history: 7,
        sequence: 3,
        incarnation: 5,
        journal,
        clock: crate::storage::TEST_CLOCK.encode(),
        feed: crate::storage::TEST_FEED.encode(),
    }
}

fn block(format: FormatId, root: &Root, slot: Slot) -> Vec<u8> {
    let mut bytes = vec![0xA5; 4096];
    encode(Crc32c::detect(), LAYOUT, format, root, slot, &mut bytes);
    bytes
}

/// A golden root decodes to exactly the range it holds, empty only when `S == D`, and the encoder writes the same bytes.
#[test]
fn golden_roots_decode_to_their_written_ranges_and_the_encoder_reproduces_them() {
    let crc = Crc32c::detect();
    let (format, empty) = decode(crc, LAYOUT, EMPTY, Slot::A).expect("the golden root decodes");
    assert_eq!((format, &empty), (FORMAT, &golden(9..9)));
    assert!(empty.journal.is_empty());
    let (_, one) = decode(crc, LAYOUT, ONE, Slot::B).expect("the golden root decodes");
    assert_eq!(one, golden(9..10));
    assert_eq!((one.journal.start, one.journal.end), (9, 10));
    assert_eq!(block(FORMAT, &golden(9..9), Slot::A), EMPTY);
    assert_eq!(block(FORMAT, &golden(9..10), Slot::B), ONE);
    // Each golden root names its own slot.
    assert_eq!(
        decode(crc, LAYOUT, EMPTY, Slot::B),
        Err(Undecodable::Invalid)
    );
    assert_eq!(decode(crc, LAYOUT, ONE, Slot::A), Err(Undecodable::Invalid));
}

#[test]
fn a_reset_root_carries_its_generation_as_incarnation_and_the_empty_range() {
    let root = Root::reset(
        9,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    assert_eq!(
        (
            root.generation,
            root.sequence,
            root.incarnation,
            root.journal.clone()
        ),
        (9, 0, 9, 0..0)
    );
    let bytes = block(FORMAT, &root, Slot::B);
    assert_eq!(
        decode(Crc32c::detect(), LAYOUT, &bytes, Slot::B),
        Ok((FORMAT, root))
    );
}

/// A whole root of version `0x8003` decodes `Foreign` in either slot, its role byte and crc checking under the shared
/// header offsets; the same root with a damaged version field, which leaves its crc unmatched, decodes `Unsupported`,
/// and so does one with another role byte under a crc that checks, so the role byte alone refuses it.
#[test]
fn a_root_of_the_previous_version_decodes_foreign_and_a_damaged_one_unsupported() {
    let crc = Crc32c::detect();
    for bytes in PREVIOUS {
        for slot in [Slot::A, Slot::B] {
            assert_eq!(
                decode(crc, LAYOUT, bytes, slot),
                Err(Undecodable::Foreign { version: 0x8003 })
            );
            let mut version = bytes.to_vec();
            version[8] = 0x02;
            assert_eq!(
                decode(crc, LAYOUT, &version, slot),
                Err(Undecodable::Unsupported { version: 0x8002 })
            );
            let mut role = bytes.to_vec();
            role[10] = 2;
            reseal(&mut role);
            assert_eq!(
                decode(crc, LAYOUT, &role, slot),
                Err(Undecodable::Unsupported { version: 0x8003 })
            );
        }
    }
}

/// FOREIGN-FORMAT: a whole root of another version decides the pair only while both slots were read and neither
/// holds a valid root of this version, the first such slot named, A first; an invalid or damaged peer neither shows
/// the format nor hides it, and an unreadable peer leaves the pair undecided. A cold decision checks an unreadable
/// slot first, then this rule, then the version of a damaged root, so a foreign root beside a valid one refuses
/// `Unsupported` and holds. The warm gate holds `SlotUnreadable` at the unreadable slot beside a whole root of
/// another version, and passes every other pair `foreign` leaves undecided.
#[test]
fn a_foreign_root_decides_the_pair_unless_a_valid_root_of_this_version_stands_beside_it() {
    use super::root::{foreign, warm_gate};
    let crc = Crc32c::detect();
    let probe = |bytes: &[u8], slot| Some(decode(crc, LAYOUT, bytes, slot));
    let (old_a, old_b) = (probe(PREVIOUS[0], Slot::A), probe(PREVIOUS[1], Slot::B));
    let valid_b = probe(ONE, Slot::B);
    let invalid: Probed = Some(Err(Undecodable::Invalid));
    let damaged: Probed = Some(Err(Undecodable::Unsupported { version: 0x8002 }));
    let of = |slot| MetadataOutcome::ForeignFormat {
        slot,
        version: 0x8003,
    };
    assert!(matches!(valid_b, Some(Ok(_))));
    for (a, b, expected) in [
        (&old_a, &old_b, Some(of(Slot::A))),
        (&old_a, &invalid, Some(of(Slot::A))),
        (&invalid, &old_b, Some(of(Slot::B))),
        (&damaged, &old_b, Some(of(Slot::B))),
        (&None, &old_b, None),
        (&old_a, &None, None),
        (&old_a, &valid_b, None),
        (&damaged, &invalid, None),
        (&invalid, &invalid, None),
    ] {
        assert_eq!(foreign(a, b), expected, "{a:?} {b:?}");
    }
    let unreadable = |slot| MetadataOutcome::SlotUnreadable { slot };
    for (a, b, expected) in [
        (&old_a, &old_b, Some(of(Slot::A))),
        (&old_a, &invalid, Some(of(Slot::A))),
        (&damaged, &old_b, Some(of(Slot::B))),
        (&None, &old_b, Some(unreadable(Slot::A))),
        (&old_a, &None, Some(unreadable(Slot::B))),
        (&old_a, &valid_b, None),
        (&None, &valid_b, None),
        (&None, &invalid, None),
        (&None, &damaged, None),
        (&invalid, &None, None),
        (&None, &None, None),
    ] {
        assert_eq!(warm_gate(a, b), expected, "{a:?} {b:?}");
    }
    let decided = |a: &Probed, b: &Probed| decide(a, b, &session());
    assert_eq!(decided(&old_a, &invalid), Decision::Refused(of(Slot::A)));
    assert_eq!(
        decided(&None, &old_b),
        Decision::Refused(MetadataOutcome::SlotUnreadable { slot: Slot::A })
    );
    assert_eq!(
        decided(&old_a, &valid_b),
        Decision::Refused(MetadataOutcome::Unsupported {
            slot: Slot::A,
            version: 0x8003
        })
    );
    assert_eq!(
        decided(&damaged, &invalid),
        Decision::Refused(MetadataOutcome::Unsupported {
            slot: Slot::A,
            version: 0x8002
        })
    );
}

/// A 16384-byte root block of version `0x8003` whose bytes past its first 4096 a checkpoint unit of that layout
/// overwrote keeps its magic and version, so it decodes `Unsupported` and, with the other slot invalid, the root pair
/// refuses `Unsupported` where two invalid slots would read `Unformatted`.
#[test]
fn a_previous_version_root_overwritten_past_its_first_unit_refuses_unsupported() {
    let wide = Layout {
        unit: 16_384,
        metadata_units: 16,
    };
    let mut a = vec![0x5A; 16_384];
    a[..4096].copy_from_slice(PREVIOUS[0]);
    let crc = Crc32c::detect();
    let unsupported = Undecodable::Unsupported { version: 0x8003 };
    assert_eq!(decode(crc, wide, &a, Slot::A), Err(unsupported));
    let b = vec![0x5A; 16_384];
    assert_eq!(decode(crc, wide, &b, Slot::B), Err(Undecodable::Invalid));
    let probe = |bytes: &[u8], slot| Some(decode(crc, wide, bytes, slot));
    assert_eq!(
        decide(&probe(&a, Slot::A), &probe(&b, Slot::B), &session()),
        Decision::Refused(MetadataOutcome::Unsupported {
            slot: Slot::A,
            version: 0x8003
        })
    );
}

/// Decode checks magic, version, recorded layout, crc, role, format ID, generation and self-index in that order: a version change wins over a crc it moved, and a layout change over a crc it broke.
#[test]
fn decode_checks_each_header_field_in_the_whole_or_absent_order() {
    let crc = Crc32c::detect();
    let valid = EMPTY.to_vec();
    let with = |at: usize, byte: u8| {
        let mut bytes = valid.clone();
        bytes[at] = byte;
        bytes
    };
    assert_eq!(
        decode(crc, LAYOUT, &with(0, b'X'), Slot::A),
        Err(Undecodable::Invalid)
    );
    // A version change leaves the crc unmatched, so the block reads unsupported and not foreign.
    assert_eq!(
        decode(crc, LAYOUT, &with(8, 0x05), Slot::A),
        Err(Undecodable::Unsupported { version: 0x8005 })
    );
    assert_eq!(
        decode(crc, LAYOUT, &with(8, 0x02), Slot::A),
        Err(Undecodable::Unsupported { version: 0x8002 })
    );
    assert_eq!(
        decode(crc, LAYOUT, &with(16, 3), Slot::A),
        Err(Undecodable::ForeignLayout)
    );
    assert_eq!(
        decode(crc, LAYOUT, &with(13, 0x20), Slot::A),
        Err(Undecodable::ForeignLayout)
    );
    assert_eq!(
        decode(crc, LAYOUT, &with(200, 1), Slot::A),
        Err(Undecodable::Invalid)
    );
    assert_eq!(
        decode(crc, LAYOUT, &valid[..2048], Slot::A),
        Err(Undecodable::Invalid)
    );
    // Fields past the crc refuse only as sealed blocks, each with a fresh crc.
    let zero_format = block(FormatId([0; 16]), &golden(9..9), Slot::A);
    assert_eq!(
        decode(crc, LAYOUT, &zero_format, Slot::A),
        Err(Undecodable::Invalid)
    );
    let zero_generation = block(
        FORMAT,
        &Root {
            generation: 0,
            history: 0,
            ..golden(9..9)
        },
        Slot::A,
    );
    assert_eq!(
        decode(crc, LAYOUT, &zero_generation, Slot::A),
        Err(Undecodable::Invalid)
    );
}

/// Reseals `bytes` with its crc32c, so a test changes one field and isolates its check from the crc's.
fn reseal(bytes: &mut [u8]) {
    let crc = Crc32c::detect();
    let mut running = crc.start();
    running.update(&bytes[..64]);
    running.update(&[0; 4]);
    running.update(&bytes[68..]);
    let sum = running.finish();
    bytes[64..68].copy_from_slice(&sum.to_le_bytes());
}

/// A sealed block whose role byte differs from the root's decodes invalid, so the role check holds apart from the crc.
#[test]
fn a_sealed_block_of_another_role_is_invalid() {
    for role in [2u8, 3, 4] {
        let mut bytes = EMPTY.to_vec();
        bytes[10] = role;
        reseal(&mut bytes);
        assert_eq!(
            decode(Crc32c::detect(), LAYOUT, &bytes, Slot::A),
            Err(Undecodable::Invalid),
            "{role:?}"
        );
    }
}

/// A root whose range start passes its end is refused, after its crc verified.
#[test]
fn a_root_whose_range_runs_backwards_is_invalid() {
    let crc = Crc32c::detect();
    let mut bytes = block(FORMAT, &golden(10..10), Slot::A);
    bytes[88..96].copy_from_slice(&9u64.to_le_bytes());
    reseal(&mut bytes);
    assert_eq!(
        decode(crc, LAYOUT, &bytes, Slot::A),
        Err(Undecodable::Invalid)
    );
}

/// Changing bytes between the feed contract's end at byte 140 and the history trailer and resealing preserves the decoded root. At equal ordinals, matching decoded fields produce RESET; differing decoded fields produce `Decision::Refused(TiedRoots)`.
#[test]
fn bytes_past_the_feed_contract_leave_the_decoded_root_and_the_tie_rule_unchanged() {
    use MetadataOutcome::TiedRoots;
    let crc = Crc32c::detect();
    let mut tailed = EMPTY.to_vec();
    let trailer = tailed.len() - 8;
    tailed[140..trailer].fill(0x5A);
    reseal(&mut tailed);
    let decoded = decode(crc, LAYOUT, &tailed, Slot::A).expect("the resealed root decodes");
    assert_eq!(decoded, (FORMAT, golden(9..9)));
    let twin = decode(crc, LAYOUT, &block(FORMAT, &golden(9..9), Slot::B), Slot::B)
        .expect("the encoded root decodes");
    assert_eq!(
        decide(&Some(Ok(decoded.clone())), &Some(Ok(twin)), &session()),
        reset(session().get(), Slot::A)
    );
    let other = decode(crc, LAYOUT, ONE, Slot::B).expect("the golden root decodes");
    assert_eq!(
        decide(&Some(Ok(decoded)), &Some(Ok(other)), &session()),
        Decision::Refused(TiedRoots)
    );
}

fn valid(generation: u64, sequence: u64, incarnation: u64) -> Probed {
    Some(Ok((
        FORMAT,
        Root {
            generation,
            history: generation,
            sequence,
            incarnation,
            journal: 0..0,
            clock: crate::storage::TEST_CLOCK.encode(),
            feed: crate::storage::TEST_FEED.encode(),
        },
    )))
}

const INVALID: Probed = Some(Err(Undecodable::Invalid));
const FOREIGN: Probed = Some(Err(Undecodable::ForeignLayout));

fn unsupported(version: u16) -> Probed {
    Some(Err(Undecodable::Unsupported { version }))
}

fn reset(session: u64, first: Slot) -> Decision {
    Decision::Reset {
        format: FORMAT,
        session,
        first,
    }
}

/// Every pair of probes decides one bootstrap: the refusals in their order, an unformatted pair, and the RESET's first slot under the tenure's session; a valid root at or above the session refuses.
#[test]
fn the_bootstrap_decision_follows_the_probes_of_both_slots() {
    use MetadataOutcome::*;
    let other: Probed = Some(Ok((
        FormatId([9; 16]),
        Root::reset(
            3,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        ),
    )));
    let rows = [
        (INVALID, INVALID, Decision::Unformatted),
        (valid(4, 0, 4), INVALID, reset(session().get(), Slot::B)),
        (INVALID, valid(4, 0, 4), reset(session().get(), Slot::A)),
        (
            valid(5, 0, 5),
            valid(4, 0, 4),
            reset(session().get(), Slot::B),
        ),
        (
            valid(4, 0, 4),
            valid(5, 0, 5),
            reset(session().get(), Slot::A),
        ),
        (
            valid(5, 1, 5),
            valid(5, 0, 5),
            reset(session().get(), Slot::B),
        ),
        (
            valid(5, 0, 5),
            valid(5, 0, 5),
            reset(session().get(), Slot::A),
        ),
        (valid(5, 0, 5), valid(5, 0, 6), Decision::Refused(TiedRoots)),
        (
            valid(5, 0, 5),
            other.clone(),
            Decision::Refused(FormatMismatch),
        ),
        (FOREIGN, INVALID, Decision::Refused(FormatMismatch)),
        (INVALID, FOREIGN, Decision::Refused(FormatMismatch)),
        (
            unsupported(2),
            valid(5, 0, 5),
            Decision::Refused(Unsupported {
                slot: Slot::A,
                version: 2,
            }),
        ),
        (
            valid(5, 0, 5),
            unsupported(3),
            Decision::Refused(Unsupported {
                slot: Slot::B,
                version: 3,
            }),
        ),
        (
            valid(5, 0, 5),
            None,
            Decision::Refused(SlotUnreadable { slot: Slot::B }),
        ),
        (
            None,
            None,
            Decision::Refused(SlotUnreadable { slot: Slot::A }),
        ),
        (
            unsupported(2),
            None,
            Decision::Refused(SlotUnreadable { slot: Slot::B }),
        ),
        (
            valid(u64::MAX, 0, 1),
            valid(4, 0, 4),
            Decision::Refused(StaleSession),
        ),
        (
            valid(session().get(), 0, 1),
            INVALID,
            Decision::Refused(StaleSession),
        ),
        (
            INVALID,
            valid(session().get() - 1, 0, 1),
            reset(session().get(), Slot::A),
        ),
    ];
    for (a, b, decision) in rows {
        assert_eq!(decide(&a, &b, &session()), decision, "{a:?} {b:?}");
    }
}

/// A continuation root keeps every byte of its older history generation in the block's last eight bytes, an equal one writes zero there, and a nonzero history at or above the generation, or beside a nonzero sequence, is refused.
#[test]
fn a_continuation_root_carries_its_history_in_the_block_trailer() {
    let crc = Crc32c::detect();
    let continuation = Root {
        history: 6,
        sequence: 0,
        ..golden(9..10)
    };
    let wide = Root {
        generation: 0x0807_0605_0403_0204,
        history: 0x0807_0605_0403_0201,
        ..continuation.clone()
    };
    for (root, trailer) in [
        (continuation, [6, 0, 0, 0, 0, 0, 0, 0]),
        (wide, [1, 2, 3, 4, 5, 6, 7, 8]),
    ] {
        let bytes = block(FORMAT, &root, Slot::A);
        assert_eq!(bytes[4088..], trailer);
        assert_eq!(decode(crc, LAYOUT, &bytes, Slot::A), Ok((FORMAT, root)));
    }
    assert_eq!(block(FORMAT, &golden(9..10), Slot::A)[4088..], [0; 8]);
    let sequenced = Root {
        history: 6,
        ..golden(9..10)
    };
    assert_eq!(
        decode(crc, LAYOUT, &block(FORMAT, &sequenced, Slot::A), Slot::A),
        Err(Undecodable::Invalid),
        "a continuation root carries sequence zero"
    );
    for history in [7, 8] {
        let issuance = Root {
            sequence: 0,
            ..golden(9..10)
        };
        let mut bytes = block(FORMAT, &issuance, Slot::A);
        bytes[4088..].copy_from_slice(&u64::to_le_bytes(history));
        reseal(&mut bytes);
        assert_eq!(
            decode(crc, LAYOUT, &bytes, Slot::A),
            Err(Undecodable::Invalid),
            "{history}"
        );
    }
}

/// The root a warm tenure of session 9 writes over each pair, worked by hand: it takes the format ID, the history and
/// the incarnation of the higher root and goes to the other slot, and to A over two copies of one root. It is none over
/// a pair with no valid root, over two format IDs that no committed label settles, over two roots that tie and differ,
/// over a slot that was not read or that shows another version or layout, and under a session the higher root reached.
#[test]
fn a_warm_tenure_continues_the_higher_root_in_the_other_slot_or_writes_none() {
    let root = |generation, history, incarnation| Root {
        generation,
        history,
        incarnation,
        sequence: 0,
        ..golden(0..0)
    };
    let valid = |format, root: &Root| -> Probed { Some(Ok((format, root.clone()))) };
    let other = FormatId([0x5A; 16]);
    let (low, high, continued_high) = (root(4, 4, 4), root(6, 6, 6), root(6, 4, 3));
    let tied = Root {
        journal: 0..1,
        ..high.clone()
    };
    let (invalid, blank) = (
        Some(Err(Undecodable::Invalid)),
        Some(Err(Undecodable::Blank)),
    );
    let foreign: Probed = Some(Err(Undecodable::Foreign { version: 0x8003 }));
    let unsupported: Probed = Some(Err(Undecodable::Unsupported { version: 0x8003 }));
    let contracts = (golden(0..0).clock, golden(0..0).feed);
    let shared = Labeled::Shared;
    let over = |a: &Probed, b: &Probed, session| continued(a, b, shared, session, contracts);
    let own = |history, incarnation| root(9, history, incarnation);
    for (a, b, expected) in [
        (
            valid(FORMAT, &high),
            valid(FORMAT, &low),
            Some((Slot::B, FORMAT, own(6, 6))),
        ),
        (
            valid(FORMAT, &low),
            valid(FORMAT, &high),
            Some((Slot::A, FORMAT, own(6, 6))),
        ),
        (
            valid(FORMAT, &high),
            valid(FORMAT, &high),
            Some((Slot::A, FORMAT, own(6, 6))),
        ),
        (
            valid(FORMAT, &continued_high),
            valid(FORMAT, &low),
            Some((Slot::B, FORMAT, own(4, 3))),
        ),
        (valid(other, &low), valid(FORMAT, &high), None),
        (valid(FORMAT, &high), valid(FORMAT, &tied), None),
        (valid(FORMAT, &tied), valid(FORMAT, &high), None),
        (
            invalid.clone(),
            valid(FORMAT, &low),
            Some((Slot::A, FORMAT, own(4, 4))),
        ),
        (
            valid(FORMAT, &low),
            blank.clone(),
            Some((Slot::B, FORMAT, own(4, 4))),
        ),
        (invalid, blank, None),
        (valid(FORMAT, &high), None, None),
        (None, valid(FORMAT, &high), None),
        (valid(FORMAT, &high), foreign, None),
        (unsupported, valid(FORMAT, &high), None),
        (
            valid(FORMAT, &high),
            Some(Err(Undecodable::ForeignLayout)),
            None,
        ),
    ] {
        assert_eq!(over(&a, &b, 9), expected, "{a:?} {b:?}");
        let Some((slot, format, root)) = expected else {
            continue;
        };
        let written = valid(format, &root);
        let (a, b) = match slot {
            Slot::A => (written, b),
            Slot::B => (a, written),
        };
        assert_eq!(highest(&a, &b, shared), Some((slot, format, &root)));
    }
    let (a, b) = (valid(other, &low), valid(FORMAT, &high));
    let committed = continued(&a, &b, Labeled::Committed(FORMAT), 9, contracts);
    assert_eq!(committed, Some((Slot::A, FORMAT, own(6, 6))));
    for session in [5, 6] {
        let pair = (valid(FORMAT, &high), valid(FORMAT, &low));
        assert_eq!(over(&pair.0, &pair.1, session), None, "{session}");
    }
    let (slot, format, written) = over(&valid(FORMAT, &high), &valid(FORMAT, &low), 9).unwrap();
    let bytes = block(format, &written, slot);
    let read = decode(Crc32c::detect(), LAYOUT, &bytes, slot);
    assert_eq!(read, Ok((FORMAT, own(6, 6))));
}

#[test]
fn a_root_whose_incarnation_passes_its_history_is_invalid() {
    let crc = Crc32c::detect();
    for (history, incarnation) in [(7, 8), (6, 7)] {
        let root = Root {
            history,
            sequence: 0,
            incarnation,
            ..golden(9..10)
        };
        assert_eq!(
            decode(crc, LAYOUT, &block(FORMAT, &root, Slot::A), Slot::A),
            Err(Undecodable::Invalid),
            "history {history}, incarnation {incarnation}"
        );
    }
    let root = Root {
        history: 6,
        sequence: 0,
        incarnation: 6,
        ..golden(9..10)
    };
    assert_eq!(
        decode(crc, LAYOUT, &block(FORMAT, &root, Slot::A), Slot::A),
        Ok((FORMAT, root))
    );
}

/// One nonzero byte at each sampled offset between the head's end at byte 144 and the trailer fails the crc, and the same block under a fresh crc decodes to the root it held, so every byte the decoder leaves unfolded is zero.
#[test]
fn a_nonzero_byte_past_the_head_fails_the_crc_and_decodes_once_resealed() {
    let crc = Crc32c::detect();
    // The head's end, both sides of the first and of a middle 128-byte chunk boundary, the last whole chunk's end, and the bytes between it and the trailer.
    for at in [144, 271, 272, 2063, 2064, 3983, 3984, 4087] {
        let mut bytes = EMPTY.to_vec();
        bytes[at] = 1;
        assert_eq!(
            decode(crc, LAYOUT, &bytes, Slot::A),
            Err(Undecodable::Invalid),
            "{at}"
        );
        reseal(&mut bytes);
        assert_eq!(
            decode(crc, LAYOUT, &bytes, Slot::A),
            Ok((FORMAT, golden(9..9))),
            "{at}"
        );
    }
}

/// A root of a longer block, and of one whose bytes after the head end in a partial word, encoded into a buffer of stale bytes, carries the crc32c of its whole block, decodes to itself, and fails the crc on a nonzero byte just before its trailer.
#[test]
fn roots_of_other_block_lengths_seal_and_decode_over_their_whole_block() {
    let crc = Crc32c::detect();
    for unit in [8192, 4608, 4099] {
        let layout = Layout {
            unit,
            metadata_units: 2,
        };
        let mut bytes = vec![0xA5; unit as usize];
        encode(crc, layout, FORMAT, &golden(9..10), Slot::B, &mut bytes);
        let sealed = bytes.clone();
        reseal(&mut bytes);
        assert_eq!(bytes, sealed, "{unit}");
        assert_eq!(
            decode(crc, layout, &bytes, Slot::B),
            Ok((FORMAT, golden(9..10))),
            "{unit}"
        );
        bytes[unit as usize - 9] = 1;
        assert_eq!(
            decode(crc, layout, &bytes, Slot::B),
            Err(Undecodable::Invalid),
            "{unit}"
        );
    }
}

/// Slot B's root of generation 7, root sequence 3, content incarnation 5 and the range `[9, 10)`, in 16,384-byte
/// blocks over a sixteen-unit prefix at encoding version `0x8004`.
const KIB16: &[u8] = include_bytes!("../../sim/fixtures/root-16k-unit-v8004.block");

#[test]
fn a_root_on_a_16_kib_unit_encodes_to_its_golden_bytes() {
    let crc = Crc32c::detect();
    let layout = Layout {
        unit: 16384,
        metadata_units: 16,
    };
    let mut bytes = vec![0xA5; 16384];
    encode(crc, layout, FORMAT, &golden(9..10), Slot::B, &mut bytes);
    assert_eq!(bytes, KIB16);
    assert_eq!(
        decode(crc, layout, KIB16, Slot::B),
        Ok((FORMAT, golden(9..10)))
    );
}

const SLOT_WHOLE: RootRead = Ok((FORMAT, 7, 3));
const SLOT_INVALID: RootRead = Err(Undecodable::Invalid);

fn root_area(blocks: &[(usize, &[u8])]) -> [u8; ROOT_AREA] {
    let mut area = [0; ROOT_AREA];
    for (at, block) in blocks {
        area[*at..*at + block.len()].copy_from_slice(block);
    }
    area
}

fn slots(area: &[u8; ROOT_AREA]) -> Roots {
    roots(Crc32c::detect(), area)
}

#[test]
fn the_golden_roots_read_whole_at_slot_a_and_at_the_unit_slot_a_records() {
    let read = slots(&root_area(&[(0, EMPTY), (4096, ONE)]));
    assert_eq!(
        (read.a, read.b),
        (SLOT_WHOLE, [Some(SLOT_WHOLE), None, None, None])
    );
    assert!(read.whole());
    assert_eq!(
        read.to_string(),
        "slot A at 0 whole block format 1112131415161718191a1b1c1d1e1f20 generation 7 sequence 3; \
         slot B at 4096 whole block format 1112131415161718191a1b1c1d1e1f20 generation 7 sequence 3"
    );
}

#[test]
fn a_zeroed_slot_reads_invalid_and_the_other_slot_still_reads_whole() {
    let b_alone = slots(&root_area(&[(4096, ONE)]));
    assert_eq!(
        (b_alone.a, b_alone.b),
        (SLOT_INVALID, [Some(SLOT_WHOLE), None, None, None])
    );
    assert!(b_alone.whole());

    let a_alone = slots(&root_area(&[(0, EMPTY)]));
    assert_eq!(
        (a_alone.a, a_alone.b),
        (SLOT_WHOLE, [Some(SLOT_INVALID), None, None, None])
    );
    assert!(a_alone.whole());

    let neither = slots(&root_area(&[]));
    assert_eq!((neither.a, neither.b), (SLOT_INVALID, [None; 4]));
    assert!(!neither.whole());
    assert_eq!(
        neither.to_string(),
        "slot A at 0 not whole (invalid); no slot B: no block from 4096 to 16384 records its offset as its unit"
    );
}

#[test]
fn a_flipped_crc_byte_reads_its_slot_invalid() {
    const CRC_AT: usize = 64;
    let mut area = root_area(&[(0, EMPTY), (4096, ONE)]);
    area[CRC_AT] ^= 1;
    let a_flipped = slots(&area);
    assert_eq!(
        (a_flipped.a, a_flipped.b),
        (SLOT_INVALID, [Some(SLOT_WHOLE), None, None, None])
    );

    area[4096 + CRC_AT] ^= 1;
    let both = slots(&area);
    assert_eq!(
        (both.a, both.b),
        (SLOT_INVALID, [Some(SLOT_INVALID), None, None, None])
    );
    assert!(!both.whole());
    assert_eq!(
        both.to_string(),
        "slot A at 0 not whole (invalid); slot B at 4096 not whole (invalid)"
    );
}

#[test]
fn a_slot_whose_root_payload_the_decoder_refuses_reads_invalid() {
    let crc = Crc32c::detect();
    let mut backwards = block(FORMAT, &golden(10..10), Slot::A);
    backwards[88..96].copy_from_slice(&9u64.to_le_bytes());
    reseal(&mut backwards);
    let ahead = Root {
        sequence: 0,
        incarnation: 8,
        ..golden(9..10)
    };
    let ahead = block(FORMAT, &ahead, Slot::B);
    for (refused, slot, sequence) in [(&backwards, Slot::A, 3), (&ahead, Slot::B, 0)] {
        assert_eq!(
            verified(crc, refused, BlockWrite::Atomic, slot.block()),
            Ok((FORMAT, 7, sequence)),
            "premise: the header and the crc of the block at {slot:?} hold"
        );
        assert_eq!(
            decode(crc, LAYOUT, refused, slot),
            Err(Undecodable::Invalid),
            "premise: the decoder refuses the payload of the block at {slot:?}"
        );
    }

    let both = slots(&root_area(&[(0, &backwards), (4096, &ahead)]));
    assert_eq!(
        (both.a, both.b),
        (SLOT_INVALID, [Some(SLOT_INVALID), None, None, None])
    );
    assert!(!both.whole());
    assert_eq!(
        both.to_string(),
        "slot A at 0 not whole (invalid); slot B at 4096 not whole (invalid)"
    );

    let beside = slots(&root_area(&[(0, &backwards), (4096, ONE)]));
    assert_eq!(
        (beside.a, beside.b),
        (SLOT_INVALID, [Some(SLOT_WHOLE), None, None, None])
    );
    assert!(beside.whole());
}

#[test]
fn a_16_kib_unit_slot_a_puts_slot_b_at_16384() {
    let layout = Layout {
        unit: 16384,
        metadata_units: 16,
    };
    let mut slot_a = vec![0xA5; 16384];
    encode(
        Crc32c::detect(),
        layout,
        FORMAT,
        &golden(9..10),
        Slot::A,
        &mut slot_a,
    );
    let read = slots(&root_area(&[(0, &slot_a), (16384, KIB16)]));
    assert_eq!(
        (read.a, read.b),
        (SLOT_WHOLE, [None, None, None, Some(SLOT_WHOLE)])
    );
    assert_eq!(
        read.to_string(),
        "slot A at 0 whole block format 1112131415161718191a1b1c1d1e1f20 generation 7 sequence 3; \
         slot B at 16384 whole block format 1112131415161718191a1b1c1d1e1f20 generation 7 sequence 3"
    );

    let b_alone = slots(&root_area(&[(16384, KIB16)]));
    assert_eq!(
        (b_alone.a, b_alone.b),
        (SLOT_INVALID, [None, None, None, Some(SLOT_WHOLE)])
    );

    let misplaced = slots(&root_area(&[(8192, KIB16)]));
    assert_eq!((misplaced.a, misplaced.b), (SLOT_INVALID, [None; 4]));
}

#[test]
fn a_sealed_root_reads_whole_and_a_root_of_another_version_reads_foreign() {
    let sealed = slots(&root_area(&[(
        0,
        include_bytes!("fixtures/root-sealed-1.block"),
    )]));
    assert_eq!(
        sealed.a,
        Ok((
            FormatId([7; 16]),
            0x0000_0005_0000_0006,
            0x0A0B_0C0D_0E0F_1011
        ))
    );

    let previous = slots(&root_area(&[(0, PREVIOUS[0]), (4096, PREVIOUS[1])]));
    let foreign = Err(Undecodable::Foreign { version: 0x8003 });
    assert_eq!(
        (previous.a, previous.b),
        (foreign, [Some(foreign), None, None, None])
    );
    assert!(!previous.whole());
    assert_eq!(
        previous.to_string(),
        "slot A at 0 version 0x8003 of another encoding, crc holds; \
         slot B at 4096 version 0x8003 of another encoding, crc holds"
    );

    let mut torn = root_area(&[(0, PREVIOUS[0]), (4096, PREVIOUS[1])]);
    torn[64] ^= 1;
    assert_eq!(
        slots(&torn).to_string(),
        "slot A at 0 not whole (invalid); slot B at 4096 version 0x8003 of another encoding, crc holds"
    );

    let mut other_role = PREVIOUS[0].to_vec();
    other_role[10] = 2;
    reseal(&mut other_role);
    let mut area = root_area(&[(0, &other_role), (4096, PREVIOUS[1])]);
    let read = slots(&area);
    assert_eq!(read.a, Err(Undecodable::Unsupported { version: 0x8003 }));
    assert!(!read.whole());
    assert_eq!(
        read.to_string(),
        "slot A at 0 version 0x8003 of another encoding, crc holds, another role; \
         slot B at 4096 version 0x8003 of another encoding, crc holds"
    );
    area[200] ^= 1;
    assert_eq!(
        slots(&area).to_string(),
        "slot A at 0 not whole (invalid); slot B at 4096 version 0x8003 of another encoding, crc holds"
    );
}

#[test]
fn a_slot_a_that_records_no_root_block_length_reads_invalid_and_slot_b_still_reads_whole() {
    const UNIT_AT: usize = 12;
    for recorded in [0u32, 5, 40_960] {
        let mut area = root_area(&[(0, EMPTY), (4096, ONE)]);
        area[UNIT_AT..UNIT_AT + 4].copy_from_slice(&recorded.to_le_bytes());
        let read = slots(&area);
        assert_eq!(
            (read.a, read.b),
            (SLOT_INVALID, [Some(SLOT_WHOLE), None, None, None]),
            "a recorded unit of {recorded}"
        );
    }

    let header = Header {
        role: Role::Root,
        format: FORMAT,
        generation: 7,
        sequence: 3,
        index: 0,
    };
    for unit in [4608u32, 36_864] {
        let layout = Layout {
            unit,
            metadata_units: 16,
        };
        let mut slot_a = vec![0; unit as usize];
        seal(Crc32c::detect(), layout, header, &mut slot_a);
        assert_eq!(
            verified(Crc32c::detect(), &slot_a, BlockWrite::Atomic, 0),
            Ok((FORMAT, 7, 3)),
            "premise: the block of {unit} bytes is whole over its own length"
        );
        let held = slot_a.len().min(ROOT_AREA);
        let read = slots(&root_area(&[(0, &slot_a[..held])]));
        assert_eq!(
            (read.a, read.b),
            (SLOT_INVALID, [None; 4]),
            "a slot A whole over {unit} bytes"
        );
        assert_eq!(
            read.to_string(),
            format!("slot A at 0 not whole (invalid); {NO_SLOT_B}"),
            "a slot A whole over {unit} bytes"
        );
    }
}

/// The block lengths above 16,384 bytes that the root area holds whole from byte 0.
const LONGER: [usize; 4] = [20_480, 24_576, 28_672, 32_768];
const NO_SLOT_B: &str = "no slot B: no block from 4096 to 16384 records its offset as its unit";

/// Slot A's golden root in a block of `len` bytes over a sixteen-unit prefix, at encoding version `0x8004`.
fn longer_slot_a(len: usize) -> Vec<u8> {
    let layout = Layout {
        unit: u32::try_from(len).expect("a root unit"),
        metadata_units: 16,
    };
    let mut slot_a = vec![0xA5; len];
    encode(
        Crc32c::detect(),
        layout,
        FORMAT,
        &golden(9..9),
        Slot::A,
        &mut slot_a,
    );
    slot_a
}

/// For lengths in `LONGER`, the reader verifies slot A over the unit recorded in its header.
#[test]
fn a_slot_a_whole_over_20480_to_32768_bytes_reads_whole_and_its_line_names_its_unit() {
    for len in LONGER {
        let slot_a = longer_slot_a(len);
        let read = slots(&root_area(&[(0, &slot_a)]));
        assert_eq!(
            (read.a, read.b),
            (SLOT_WHOLE, [None; 4]),
            "a slot A whole over {len} bytes"
        );
        assert!(read.whole(), "a slot A whole over {len} bytes");
        assert_eq!(
            read.to_string(),
            format!(
                "slot A at 0 whole block format 1112131415161718191a1b1c1d1e1f20 generation 7 sequence 3 \
                 unit {len}; {NO_SLOT_B}"
            )
        );

        let mut previous = slot_a.clone();
        previous[8..10].copy_from_slice(&0x8003u16.to_le_bytes());
        reseal(&mut previous);
        let read = slots(&root_area(&[(0, &previous)]));
        assert_eq!(
            (read.a, read.b),
            (Err(Undecodable::Foreign { version: 0x8003 }), [None; 4]),
            "a slot A of another version whole over {len} bytes"
        );
        assert!(
            !read.whole(),
            "a slot A of another version over {len} bytes"
        );
        assert_eq!(
            read.to_string(),
            format!(
                "slot A at 0 version 0x8003 of another encoding, crc holds over {len} bytes; {NO_SLOT_B}"
            )
        );
    }
}

/// The reader checks slot A's checksum over the full recorded length.
#[test]
fn a_slot_a_of_20480_to_32768_bytes_with_one_byte_changed_reads_not_whole_with_its_length() {
    for len in LONGER {
        for at in [64, 4096, 16_384, len - 1] {
            let mut slot_a = longer_slot_a(len);
            slot_a[at] ^= 1;
            let read = slots(&root_area(&[(0, &slot_a)]));
            assert_eq!(
                (read.a, read.b),
                (SLOT_INVALID, [None; 4]),
                "a slot A of {len} bytes with byte {at} changed"
            );
            assert!(!read.whole(), "a slot A of {len} bytes, byte {at}");
            assert_eq!(
                read.to_string(),
                format!("slot A at 0 not whole (invalid) over {len} bytes; {NO_SLOT_B}"),
                "a slot A of {len} bytes with byte {at} changed"
            );
        }
    }
}

/// Slot A's 20,480-byte checksum span includes the candidate slot B offset of 16,384.
#[test]
fn a_whole_longer_slot_a_leaves_slot_b_to_each_block_that_records_its_offset() {
    let mut area = root_area(&[(0, &longer_slot_a(20_480))]);
    area[16_384..].copy_from_slice(KIB16);
    reseal(&mut area[..20_480]);
    let read = slots(&area);
    assert_eq!(
        (read.a, read.b),
        (SLOT_WHOLE, [None, None, None, Some(SLOT_WHOLE)])
    );
    assert_eq!(
        read.to_string(),
        "slot A at 0 whole block format 1112131415161718191a1b1c1d1e1f20 generation 7 sequence 3 unit 20480; \
         slot B at 16384 whole block format 1112131415161718191a1b1c1d1e1f20 generation 7 sequence 3"
    );
}

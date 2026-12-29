//! The outcome of every pair of root-slot contents under each label state of a single-reach record.
//!
//! [`slot`] builds each slot byte by byte at the root format's specified offsets and computes CRC32C bit by bit.
//! In a grid, a row is slot A's content and a column is slot B's, both in the order of [`HELD`].

use super::super::super::record::fuzz_tests::crc32c;
use super::super::unwritten_tests::probed;
use super::super::{FormatId, MetadataOutcome, Root, Slot};
use super::positions::{PREFIX, UNITS, atomic_area, sealed_area, sealed_block};
use super::{Decision, Labeled, OTHER, OWN, Probed, decide_under, session, warm_gate_under};
use crate::storage::seeded::SplitMix64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    Own,
    Other,
    Zero,
    /// The label's own root with one bit of its body flipped.
    Bit,
    /// The first 64 bytes of the label's own root, with zeros behind them.
    Tail,
    Unread,
}

pub(crate) const HELD: [Held; 6] = [
    Held::Own,
    Held::Other,
    Held::Zero,
    Held::Bit,
    Held::Tail,
    Held::Unread,
];

pub(crate) type Grid = [&'static str; 6];

pub(crate) const COLD_COMMITTED: Grid = [
    "reset-a   mismatch  reset-b   reset-b   reset-b   unread-b",
    "mismatch  other     other     unread-b  unread-b  unread-b",
    "reset-a   other     blank     unread-b  unread-b  unread-b",
    "reset-a   unread-a  unread-a  unread-a  unread-a  unread-b",
    "reset-a   unread-a  unread-a  unread-a  unread-a  unread-b",
    "unread-a  unread-a  unread-a  unread-a  unread-a  unread-a",
];

pub(crate) const WARM_COMMITTED: Grid = [
    "load      mismatch  load      load      load      load",
    "mismatch  other     other     unread-b  unread-b  unread-b",
    "load      other     blank     unread-b  unread-b  unread-b",
    "load      unread-a  unread-a  unread-a  unread-a  unread-b",
    "load      unread-a  unread-a  unread-a  unread-a  unread-b",
    "load      unread-a  unread-a  unread-a  unread-a  unread-a",
];

pub(crate) const COLD_PENDING: Grid = [
    "reset-a   mismatch  reset-b   reset-b   reset-b   unread-b",
    "mismatch  other     other     other     other     unread-b",
    "reset-a   other     format    format    format    unread-b",
    "reset-a   other     format    format    format    unread-b",
    "reset-a   other     format    format    format    unread-b",
    "unread-a  unread-a  unread-a  unread-a  unread-a  unread-a",
];

pub(crate) const COLD_UNLABELED: Grid = [
    "other     mismatch  other     other     other     unread-b",
    "mismatch  other     other     other     other     unread-b",
    "other     other     format    format    format    unread-b",
    "other     other     format    format    format    unread-b",
    "other     other     format    format    format    unread-b",
    "unread-a  unread-a  unread-a  unread-a  unread-a  unread-a",
];

pub(crate) const WARM_REFUSED: Grid = [
    "other     mismatch  other     other     other     unread-b",
    "mismatch  other     other     other     other     unread-b",
    "other     other     other     other     other     unread-b",
    "other     other     other     other     other     unread-b",
    "other     other     other     other     other     unread-b",
    "unread-a  unread-a  unread-a  unread-a  unread-a  unread-a",
];

pub(crate) fn cell(grid: &Grid, a: Held, b: Held) -> &'static str {
    let row = grid[a as usize].split_whitespace();
    row.clone().nth(b as usize).expect("a grid has six columns")
}

pub(crate) fn pairs() -> impl Iterator<Item = (Held, Held)> {
    HELD.into_iter().flat_map(|a| HELD.map(|b| (a, b)))
}

pub(crate) fn root(
    format: FormatId,
    generation: u64,
    units: u64,
    slot: Slot,
    unit: usize,
) -> Vec<u8> {
    let mut block = vec![0xA5; unit];
    let recorded = u32::try_from(unit).expect("a unit of 32 bits");
    let index = match slot {
        Slot::A => 0u64,
        Slot::B => 1,
    };
    block[..8].copy_from_slice(b"IMGCMETA");
    block[8..10].copy_from_slice(&0x8004u16.to_le_bytes());
    block[10..12].copy_from_slice(&[1, 0]);
    block[12..16].copy_from_slice(&recorded.to_le_bytes());
    block[16..24].copy_from_slice(&units.to_le_bytes());
    block[24..40].copy_from_slice(&format.bytes());
    block[40..48].copy_from_slice(&generation.to_le_bytes());
    block[48..56].fill(0);
    block[56..64].copy_from_slice(&index.to_le_bytes());
    block[64..72].fill(0);
    block[72..80].copy_from_slice(&generation.to_le_bytes());
    block[80..96].fill(0);
    block[unit - 8..].fill(0);
    let sum = crc32c(&block);
    block[64..68].copy_from_slice(&sum.to_le_bytes());
    block
}

pub(crate) fn slot(
    held: Held,
    (own, other): (FormatId, FormatId),
    generation: u64,
    units: u64,
    slot: Slot,
    unit: usize,
) -> Option<Vec<u8>> {
    let of = |format| root(format, generation, units, slot, unit);
    held_over(held, of(own), of(other))
}

pub(crate) fn held_over(held: Held, mut own: Vec<u8>, other: Vec<u8>) -> Option<Vec<u8>> {
    let middle = own.len() / 2;
    match held {
        Held::Own => {}
        Held::Other => own = other,
        Held::Zero => own.fill(0),
        Held::Bit => own[middle] ^= 0x10,
        Held::Tail => own[64..].fill(0),
        Held::Unread => return None,
    }
    Some(own)
}

pub(crate) fn outcome(word: &str) -> MetadataOutcome {
    match word {
        "reset-a" | "reset-b" | "load" => MetadataOutcome::Open,
        "format" => MetadataOutcome::Unformatted,
        "mismatch" => MetadataOutcome::FormatMismatch,
        "other" => MetadataOutcome::OtherDevice,
        "blank" => MetadataOutcome::BlankDevice,
        "unread-a" => MetadataOutcome::SlotUnreadable { slot: Slot::A },
        "unread-b" => MetadataOutcome::SlotUnreadable { slot: Slot::B },
        word => panic!("no outcome has the word {word}"),
    }
}

fn cold(word: &str) -> Decision {
    let reset = |first| Decision::Reset {
        format: OWN,
        session: session().get(),
        first,
    };
    match word {
        "reset-a" => reset(Slot::A),
        "reset-b" => reset(Slot::B),
        "format" => Decision::Unformatted,
        word => Decision::Refused(outcome(word)),
    }
}

fn warm(word: &str) -> Option<MetadataOutcome> {
    (word != "load").then(|| outcome(word))
}

fn decided(a: &Probed, b: &Probed, label: Labeled) -> (Decision, Option<MetadataOutcome>) {
    (
        decide_under(a, b, &session(), label),
        warm_gate_under(a, b, label),
    )
}

fn holds(label: Labeled, cold_grid: &Grid, warm_grid: &Grid) {
    let below = session().get() - 1;
    let (clock, feed) = (crate::storage::TEST_CLOCK, crate::storage::TEST_FEED);
    let reset = Root::reset(below, clock.encode(), feed.encode());
    let atomic = UNITS.map(|unit| (atomic_area(unit), Some(unit)));
    for (area, unit) in atomic.into_iter().chain([(sealed_area(), None)]) {
        let read = |held, at| {
            let bytes = match unit {
                Some(unit) => slot(held, (OWN, OTHER), below, PREFIX, at, unit as usize),
                None => {
                    let of = |format| sealed_block(format, &reset, at);
                    held_over(held, of(OWN), of(OTHER))
                }
            };
            probed(&area, &bytes?, at)
        };
        for (held_a, held_b) in pairs() {
            let (a, b) = (read(held_a, Slot::A), read(held_b, Slot::B));
            let words = [cold_grid, warm_grid].map(|grid| cell(grid, held_a, held_b));
            assert_eq!(
                decided(&a, &b, label),
                (cold(words[0]), warm(words[1])),
                "atomic unit {unit:?}, {label:?}: {held_a:?} in slot A, {held_b:?} in slot B, cold and warm"
            );
        }
    }
}

#[test]
fn every_pair_of_slots_under_a_committed_label_ends_as_its_grids_state() {
    holds(Labeled::Committed(OWN), &COLD_COMMITTED, &WARM_COMMITTED);
}

#[test]
fn every_pair_of_slots_under_a_pending_label_and_under_none_ends_as_its_grids_state() {
    holds(Labeled::Pending(OWN), &COLD_PENDING, &WARM_REFUSED);
    holds(Labeled::Unlabeled, &COLD_UNLABELED, &WARM_REFUSED);
}

#[test]
fn a_slot_with_one_nonzero_byte_at_any_position_is_damaged_and_never_blank() {
    let label = Labeled::Committed(OWN);
    let atomic = UNITS.map(|unit| (atomic_area(unit), unit as usize));
    for (area, unit) in atomic.into_iter().chain([(sealed_area(), 4096)]) {
        let ends = |word| (cold(word), warm(word));
        let mut bytes = vec![0; unit];
        let zero = [Slot::A, Slot::B].map(|at| probed(&area, &bytes, at));
        assert_eq!(
            decided(&zero[0], &zero[1], label),
            ends("blank"),
            "unit {unit}: two zeroed slots"
        );
        for at in 0..unit {
            bytes[at] = 1;
            let damaged = [Slot::A, Slot::B].map(|at| probed(&area, &bytes, at));
            bytes[at] = 0;
            assert_eq!(
                (
                    decided(&damaged[0], &zero[1], label),
                    decided(&zero[0], &damaged[1], label)
                ),
                (ends("unread-a"), ends("unread-b")),
                "unit {unit}: one byte at {at} beside a zeroed slot"
            );
        }
    }
}

const HANDED_OUT: u64 = 0x6e65_775f_6469_736b;

pub(crate) fn handed_out(zeros: usize, len: usize) -> Vec<u8> {
    let mut words = SplitMix64::new(HANDED_OUT);
    let mut bytes = vec![0; len];
    for word in bytes[zeros..].chunks_mut(8) {
        word.copy_from_slice(&words.next_u64().to_le_bytes()[..word.len()]);
    }
    bytes
}

#[test]
fn a_disk_whose_first_4_or_16_kib_alone_read_zero_is_blank_only_where_both_slots_lie_inside_them() {
    let label = Labeled::Committed(OWN);
    let rows = [
        (4096, ["unread-b", "unread-a", "unread-a", "unread-a"]),
        (16_384, ["blank", "blank", "unread-b", "unread-b"]),
    ];
    for (zeros, words) in rows {
        let disk = handed_out(zeros, 32_768);
        let holds = |area, unit: usize, word| {
            let read = |at: Slot| {
                let start = at.block() as usize * unit;
                probed(&area, &disk[start..start + unit], at)
            };
            assert_eq!(
                decided(&read(Slot::A), &read(Slot::B), label),
                (cold(word), warm(word)),
                "seed {HANDED_OUT:#x}: the first {zeros} bytes zero, slots of {unit} bytes"
            );
        };
        for (unit, word) in UNITS.into_iter().zip(words) {
            holds(atomic_area(unit), unit as usize, word);
        }
        holds(sealed_area(), 4096, words[0]);
    }
}

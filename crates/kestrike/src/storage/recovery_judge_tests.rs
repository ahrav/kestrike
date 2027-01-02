//! The judge's cases: each stored generation loads whole under the judge's literals, a seeded sweep of its edits
//! agrees, a sealed edit that a decoder accepts encodes back, the two runs of a pair of blocks and a withheld entry
//! count as the judge states, and so do a unit's three checksums and its spare table entry. Each byte of a generation
//! edited alone agrees: under its unit's checksums computed again, and a byte of a stored checksum under the two
//! others, so that its unit fails that one checksum. A slot that miscounts its rows is not accepted, and a unit of an
//! earlier session is refused. The controls run the judge over a block reader that admits a block on its magic alone,
//! over a reader that skips the write identity of a sealed unit, and over a slot encoder that writes a word behind
//! each row or leaves its buffer's bytes there.

use super::super::record::HeaderMismatch;
use super::super::recovery::checkpoint::{ROW_TAIL, STALE_TAIL, UnitDamage};
use super::super::recovery::compact_unit_tests::{capacity, compact_slot};
use super::super::recovery::sealed_tests::skips_identity;
use super::super::seeded::SplitMix64;
use super::super::unwritten_armed;
use super::*;

const SEED: u64 = 0x5245_434F_5645_5259;

/// The edits of each generation in the sweep.
const EDITS: usize = 600;

/// The first byte of the key of the first insert of each blocks generation: behind the payload's sequence and
/// count and the part's header.
const INSERT_KEY: usize = HEADER + 10 + 16;

/// The first byte of the key of the second entry of each slot of [`BlockWrite::Atomic`], whose one row is the fifth
/// of unit 2.
const ROW_KEY: usize = 2 * UNIT_LEN + HEADER + 8 + 4 * 96;

/// The lowest byte of the session in a unit's header, behind the key and the allocation word: the low byte of the
/// session's epoch.
const HEADER_EPOCH: usize = 56;

/// Bit 0 at `ROW_MARK` stores the read mark of the atomic slot's second entry.
const ROW_MARK: usize = ROW_KEY + 74;

#[test]
fn an_atomic_slot_that_records_a_hand_under_each_session_and_a_read_mark_is_accepted_and_agrees() {
    let stored = &GENERATIONS[0];
    let Format::Slot(checkpoint) = stored.format else {
        unreachable!("the first generation is a slot");
    };
    for session in [0, checkpoint.session, checkpoint.session + 2] {
        let mut image = stored.bytes.to_vec();
        image[STATED] |= STATES_HAND as u8;
        image[HAND_SLOT] = 9;
        image[HAND_SESSION].copy_from_slice(&session.to_le_bytes());
        image[ROW_MARK] |= 1;
        let image = sealed(sealed(image, 0), 2);
        let load = stored.loaded(checkpoint, &image);
        let at = format!("session {session:#x}");
        assert_eq!(accepted(&load), Some(stored.entries.clone()), "{at}");
        let marked: Vec<usize> = (0..stored.entries.len())
            .filter(|&entry| marks(&load)[entry])
            .collect();
        assert_eq!(marked, [1], "{at}");
        assert_eq!(stored.judged(&image), Ok(true), "{at}");
    }
}

/// `bytes` with every checksum of unit `at` computed again.
fn sealed(mut bytes: Vec<u8>, at: usize) -> Vec<u8> {
    let unit = &mut bytes.as_chunks_mut().0[at];
    CHECKSUMS.into_iter().for_each(|crc| write_crc(unit, crc));
    bytes
}

/// The bytes of `stored` with the header of unit `at` naming the session two epochs before its own, under checksums
/// that hold: the unit of an earlier tenure of the reader's generation.
fn earlier_session(stored: &Generation, at: usize) -> Vec<u8> {
    let mut image = stored.bytes.to_vec();
    image[at * UNIT_LEN + HEADER_EPOCH] -= 2;
    sealed(image, at)
}

fn flipped(bytes: &[u8], at: usize) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    bytes[at] ^= 0x80;
    bytes
}

/// `bytes` with the spare chunk-table entry of unit `at` edited under its header crc computed again.
fn spared(bytes: &[u8], at: usize) -> Vec<u8> {
    let mut bytes = flipped(bytes, at * UNIT_LEN + SPARE);
    write_crc(&mut bytes.as_chunks_mut().0[at], HEADER_CRC);
    bytes
}

/// Holds that every run of a load over `image` installs `entries`, in order, and that a slot decodes in every unit with
/// no entry withheld, so ENCODES-BACK bears on it. Unit 0 holds no entry, so the entries alone do not show its loss.
fn loads_whole(stored: &Generation, image: &[u8], entries: &[CaptureEntry]) {
    let runs = match stored.format {
        Format::Slot(checkpoint) => {
            let load = stored.loaded(checkpoint, image);
            assert!(load.damage.is_none(), "{:?}", load.damage);
            assert_eq!(load.slot_withheld, 0);
            1
        }
        Format::Blocks(_) => 2,
    };
    assert_eq!(stored.installs(image), vec![entries; runs]);
}

/// The judge's literals match what each stored generation loads to, in order, in every run, and each stored unit
/// holds under the judge's own checksums.
#[test]
fn every_stored_generation_loads_whole_under_the_judge_s_literals_and_agrees() {
    for (n, stored) in GENERATIONS.iter().enumerate() {
        assert!((0..stored.units()).all(|at| intact(unit(stored.bytes, at))));
        loads_whole(stored, stored.bytes, &stored.entries);
        let agrees = RecoveryVerdict::Agree { installed: true };
        assert_eq!(judge_recovery(stored.bytes), agrees, "generation {n}");
    }
}

/// `parts` joined, then zeros up to the end of a unit's payload.
fn payload(parts: &[&[u8]]) -> Vec<u8> {
    let mut bytes = parts.concat();
    assert!(bytes.len() <= UNIT_LEN - HEADER);
    bytes.resize(UNIT_LEN - HEADER, 0);
    bytes
}

/// The key, the allocation, the session and the version, then the deadline, the lifetime and the tail: the first 70
/// bytes of a checkpoint row and of an insert's body.
fn leading(entry: &CaptureEntry) -> Vec<u8> {
    let words = [
        entry.allocation,
        entry.session,
        entry.version,
        entry.deadline_ns,
    ];
    let mut bytes = entry.key.to_vec();
    bytes.extend(words.into_iter().flat_map(u64::to_le_bytes));
    bytes.extend(entry.lifetime_ms.to_le_bytes());
    bytes.extend(entry.tail.to_le_bytes());
    bytes
}

/// The rows of `entry` in a slot that states places: behind the leading fields the extent's index and the extent
/// count, the read mark, the place in five bytes that are zero for an entry with none, the extent and a zero word.
fn rows(entry: &CaptureEntry, marked: bool, place: Option<u64>) -> Vec<Vec<u8>> {
    let count = entry.extents.len() as u16;
    let row = |(index, extent): (u16, &u64)| {
        let mut row = leading(entry);
        row.extend(index.to_le_bytes());
        row.extend(count.to_le_bytes());
        row.push(u8::from(marked && index == 0));
        row.extend(&place.unwrap_or(0).to_le_bytes()[..5]);
        row.extend(extent.to_le_bytes());
        row.extend([0; 8]);
        row
    };
    (0..).zip(&entry.extents).map(row).collect()
}

/// Part `index` of the `count` parts of the record `seq` of kind `kind`.
fn part(kind: u8, seq: u64, (index, count): (u16, u16), body: &[u8]) -> Vec<u8> {
    let mut part = vec![kind, 0];
    part.extend((body.len() as u16).to_le_bytes());
    part.extend(seq.to_le_bytes());
    part.extend(index.to_le_bytes());
    part.extend(count.to_le_bytes());
    part.extend(body);
    part
}

/// The two generations that state places hold, byte for byte of their payloads, the entries written by hand, laid
/// where the format puts each field and by neither its encoder nor its decoder: the slot in form 2 in every unit, with
/// a key pair, a hand and one read mark, and the blocks with a record of kind 4, one of kind 5 and one of kind 1 over
/// both blocks. A file of another form or kind, or with another place, differs.
#[test]
fn the_generations_that_state_places_hold_the_entries_written_by_hand_in_form_2_and_in_kinds_4_and_5()
 {
    let payloads = |stored: &Generation| -> Vec<Vec<u8>> {
        let units = stored.bytes.as_chunks::<UNIT_LEN>().0;
        units.iter().map(|unit| unit[HEADER..].to_vec()).collect()
    };
    let slot = placed_slot();
    let laid: Vec<_> = (slot.iter().enumerate())
        .flat_map(|(at, (entry, place))| rows(entry, at == 1, *place))
        .collect();
    assert_eq!((laid.len(), laid[0].len()), (48, 96));
    let first = [
        &48_u64.to_le_bytes()[..],
        &4_u64.to_le_bytes(),
        &3_u32.to_le_bytes(),
        &2_u32.to_le_bytes(),
        &3_u64.to_le_bytes(),
        &0x1112_1314_1516_1718_u64.to_le_bytes(),
        &0x2122_2324_2526_2728_u64.to_le_bytes(),
    ];
    let data = |rows: &[Vec<u8>]| {
        let head = [rows.len() as u8, 0, 0, 0, 2, 0, 0, 0];
        payload(&[&head, &rows.concat()])
    };
    let expected = [payload(&first), data(&laid[..41]), data(&laid[41..])];
    assert!(payloads(&GENERATIONS[4]) == expected, "the slot");

    let inserted = |(entry, place): &(CaptureEntry, Option<u64>)| {
        let mut body = leading(entry);
        body.extend((entry.extents.len() as u16).to_le_bytes());
        body.extend(entry.extents.iter().flat_map(|bits| bits.to_le_bytes()));
        body.extend(place.iter().flat_map(|place| place.to_le_bytes()));
        body
    };
    let [insert, replacement, wide] = &placed_inserts()[..] else {
        unreachable!("three records insert");
    };
    let mut replaced = b"delta placed 1: REPLACE old.....".to_vec();
    for word in [
        0x0000_0014_0000_0004_u64,
        0x0000_0005_0000_0002,
        0x0102_0304_0506_0734,
    ] {
        replaced.extend(word.to_le_bytes());
    }
    // The cause of an eviction.
    replaced.push(0);
    replaced.extend(inserted(replacement));
    let seq = 0x0A0B_0C0D_0E0F_1061_u64;
    let whole = [
        part(4, seq, (0, 1), &inserted(insert)),
        part(5, seq + 1, (0, 1), &replaced),
    ]
    .concat();
    let wide = inserted(wide);
    let (ahead, behind) = wide.split_at(UNIT_LEN - HEADER - 10 - whole.len() - 16);
    let blocks = [
        payload(&[
            &seq.to_le_bytes(),
            &[3, 0],
            &whole,
            &part(1, seq + 2, (0, 2), ahead),
        ]),
        payload(&[
            &(seq + 2).to_le_bytes(),
            &[1, 0],
            &part(1, seq + 2, (1, 2), behind),
        ]),
    ];
    assert!(payloads(&GENERATIONS[5]) == blocks, "the blocks");
}

/// [`EDITS`] edits of each generation from [`SEED`], each of one to four bytes in one unit up to all of them, judged
/// beside that generation. Every edited unit is damaged, so ENTRIES-OF-THE-STORED-IMAGE bears on every image. Each
/// generation's sweep reaches images whose load installs an entry and images whose load installs none. Each image
/// agrees through [`judge_recovery`] as well, which judges it beside the same generation, or beside the first of its
/// length where every unit differs, also where the image shares more bytes with another one.
#[test]
fn a_seeded_sweep_of_edits_of_each_stored_generation_agrees() {
    let mut words = SplitMix64::new(SEED);
    for (n, stored) in GENERATIONS.iter().enumerate() {
        let units = stored.units();
        let (mut installing, mut empty) = (0, 0);
        for edit in 0..EDITS {
            let mut image = stored.bytes.to_vec();
            let first = words.below(units as u64) as usize;
            for at in (first..=first + edit % units).map(|at| at % units) {
                for _ in 0..=words.below(4) {
                    let place = at * UNIT_LEN + words.below(UNIT_LEN as u64) as usize;
                    image[place] ^= 1 + words.below(255) as u8;
                }
            }
            for at in stored.differing(&image) {
                assert!(!intact(unit(&image, at)), "generation {n}, edit {edit}");
            }
            match stored.judged(&image) {
                Ok(true) => installing += 1,
                Ok(false) => empty += 1,
                Err(fails) => panic!("generation {n}, edit {edit}: {fails}"),
            }
            let tied = stored.differing(&image).len() == units;
            let alike = |other: &&Generation| other.bytes.len() == stored.bytes.len();
            let first = GENERATIONS.iter().find(alike);
            let beside = if tied { first.unwrap() } else { stored };
            let nearest = nearest(&image).expect("the image has a generation's length");
            assert!(std::ptr::eq(nearest, beside), "generation {n}, edit {edit}");
            let judged = judge_recovery(&image);
            let agrees = matches!(judged, RecoveryVerdict::Agree { .. });
            assert!(agrees, "generation {n}, edit {edit}: {judged:?}");
        }
        assert!(
            installing > 0 && empty > 0,
            "generation {n}: {installing} and {empty}"
        );
    }
}

#[test]
fn an_image_of_no_stored_generation_s_length_is_refused_with_no_load() {
    for len in [0, 1, 4096, 8191, 8193, 12_287, 12_289, 16_384] {
        let image = vec![b'I'; len];
        assert!(nearest(&image).is_none(), "{len} bytes");
        let refused = RecoveryVerdict::Agree { installed: false };
        assert_eq!(judge_recovery(&image), refused, "{len} bytes");
    }
}

/// The first byte of one entry's key is edited in each generation whose units the judge seals again, and its unit is
/// sealed: the load installs the edited entry beside the others in each run, and the edited unit encodes back to its
/// bytes.
#[test]
fn a_sealed_edit_that_the_decoder_accepts_encodes_back() {
    for (n, entry, place) in [
        (0, 1, ROW_KEY),
        (2, 0, INSERT_KEY),
        (3, 0, INSERT_KEY),
        (4, 1, ROW_KEY),
        (5, 0, INSERT_KEY),
    ] {
        let stored = &GENERATIONS[n];
        let image = flipped(stored.bytes, place);
        let at = place / UNIT_LEN;
        let copy = stored.resealed(&image, &[at]);
        assert!(intact(unit(&copy, at)), "generation {n}");
        let mut entries = stored.entries.clone();
        entries[entry].key[0] ^= 0x80;
        loads_whole(stored, &copy, &entries);
        let agrees = RecoveryVerdict::Agree { installed: true };
        assert_eq!(judge_recovery(&copy), agrees, "generation {n}");
    }
}

/// The bytes of a run of `records` in a block of session `SESSION` that opens at sequence `seq`.
fn run_part(
    seq: u64,
    (second, lifetime_ms, tail): (u64, u32, u16),
    records: &[Vec<u8>],
) -> Vec<u8> {
    let mut body = SESSION.to_le_bytes().to_vec();
    body.extend(lifetime_ms.to_le_bytes());
    body.extend([tail, 0, 1].into_iter().flat_map(u16::to_le_bytes));
    body.extend(second.to_le_bytes());
    body.extend(records.concat());
    let mut part = part(9, seq, (0, records.len() as u16), &body);
    part[1] = 0b0111_1001;
    part
}

/// A record of tag `tag`: the words of its removal, then the row of `new` with its own expiry or a place behind it.
fn run_record(tag: u8, gone: &[u64], new: Option<(&CaptureEntry, &[u8])>) -> Vec<u8> {
    let mut record = vec![tag];
    record.extend(gone.iter().copied().flat_map(u64::to_le_bytes));
    if let Some((new, behind)) = new {
        let words = [new.allocation, new.extents[0], new.version, new.deadline_ns];
        record.extend(new.key);
        record.extend(words.into_iter().flat_map(u64::to_le_bytes));
        record.extend(behind);
    }
    record
}

/// A block of a long record between two runs and a block of two runs side by side load what they state, encode back,
/// and encode back with any one byte changed under checksums that hold wherever the decoder accepts the change.
#[test]
fn blocks_of_runs_encode_back_from_their_records_with_each_byte_edited_alone() {
    let sealed_block = |write: BlockWrite, lsn: u64, parts: &[Vec<u8>], first: u64| {
        let parts: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
        let head = [&first.to_le_bytes()[..], &[parts.len() as u8, 0]].concat();
        let mut bytes = [&head[..], &parts.concat()].concat();
        bytes.resize(delta::room_under(write), 0);
        let block = Block {
            shard: Shard::new(SHARD).unwrap(),
            session: SESSION,
            lsn,
        };
        let mut unit = [0; UNIT_LEN];
        delta::seal_under(Crc32c::detect(), write, block, &bytes, &mut unit);
        unit
    };
    let entry = |slot, lifetime_ms, tail| CaptureEntry {
        lifetime_ms,
        deadline_ns: u64::from(lifetime_ms) << 30,
        tail,
        ..numbered(slot, 9, 8 * slot, 1)
    };
    let (one, two) = (entry(1, 60_000, 1_200), entry(2, 300_000, 800));
    let (three, four) = (entry(3, 0, 0), entry(4, 60_000, 1_200));
    let own = [&two.lifetime_ms.to_le_bytes()[..], &two.tail.to_le_bytes()].concat();
    let (second, third) = (SESSION - 2, SESSION - 4);
    let long = {
        let mut body = leading(&three);
        body.extend(1_u16.to_le_bytes());
        body.extend(three.extents[0].to_le_bytes());
        part(1, 5, (0, 1), &body)
    };
    let first = [
        run_part(
            0,
            (second, one.lifetime_ms, one.tail),
            &[
                run_record(0, &[], Some((&one, &[]))),
                run_record(1, &[0x21 << 32 | 2], None),
                run_record(2 | 1 << 3, &[0x22 << 32 | 2], None),
                run_record(3 | 2 << 3, &[0x23 << 32 | 2, third], None),
                run_record(4 | 1 << 6, &[0x24 << 32 | 2], Some((&two, &own))),
            ],
        ),
        long,
        run_part(6, (0, 0, 0), &[run_record(1, &[0x25 << 32 | 2], None)]),
    ];
    let last = [
        run_part(
            7,
            (second, 0, 0),
            &[run_record(3 | 1 << 3, &[0x26 << 32 | 2], None)],
        ),
        run_part(
            8,
            (0, four.lifetime_ms, four.tail),
            &[run_record(0, &[], Some((&four, &[])))],
        ),
    ];
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let units = [
            sealed_block(write, 0x21, &first, 0),
            sealed_block(write, 0x22, &last, 7),
        ];
        let stored = Generation {
            bytes: Vec::leak(units.concat()),
            write,
            format: Format::Blocks(Block {
                shard: Shard::new(SHARD).unwrap(),
                session: SESSION,
                lsn: 0x21,
            }),
            entries: vec![one.clone(), two.clone(), three.clone(), four.clone()],
        };
        loads_whole(&stored, stored.bytes, &stored.entries);
        assert_eq!(stored.encodes_back(stored.bytes), Ok(()), "{write:?}");
        let mut accepted = 0;
        for at in 0..stored.bytes.len() {
            if at % UNIT_LEN < HEADER || at % UNIT_LEN > HEADER + 600 {
                continue;
            }
            for bit in [0x01, 0x10, 0x80] {
                let mut image = stored.bytes.to_vec();
                image[at] ^= bit;
                let copy = stored.resealed(&image, &[at / UNIT_LEN]);
                let back = stored.encodes_back(&copy);
                assert_eq!(back, Ok(()), "{write:?}: byte {at}, bit {bit:#x}");
                accepted += usize::from(!stored.installs(&copy).is_empty());
            }
        }
        assert!(accepted > 300, "premise: {accepted} edits load");
    }
}

/// A block with an edited insert under two checksums computed again and one left as it was is damaged, whichever of
/// the three fails, and no load installs. A reader that passes over the context's or the header's checksum installs
/// the edited insert; the context's covers the stored checksum of the chunk.
#[test]
fn a_block_that_fails_one_checksum_alone_is_damaged_and_refused() {
    for stale in 0..CHECKSUMS.len() {
        let mut image = flipped(GENERATIONS[2].bytes, INSERT_KEY);
        let block = &mut image.as_chunks_mut().0[0];
        for (n, crc) in CHECKSUMS.into_iter().enumerate() {
            if n != stale {
                write_crc(block, crc);
            }
        }
        assert!(!intact(block), "checksum {stale}");
        assert_eq!(GENERATIONS[2].judged(&image), Ok(false), "checksum {stale}");
    }
}

/// A damaged last block is damage in the run whose certified end is the suffix's end, which installs nothing. In the
/// run whose certified end is the suffix's start it is the tail, and the inserts ahead of the last one, which spans
/// both blocks, install.
#[test]
fn a_damaged_last_block_is_damage_in_the_one_run_and_the_tail_in_the_other() {
    for n in [2, 3, 5] {
        let stored = &GENERATIONS[n];
        let Format::Blocks(first) = stored.format else {
            unreachable!("generation {n} is blocks");
        };
        let image = flipped(stored.bytes, UNIT_LEN + HEADER);
        let ahead = stored.entries[..stored.entries.len() - 1].to_vec();
        let (end, start) = (stored.units() as u64, 0);
        let damage = stored.replayed(first, end, &image);
        assert_eq!(damage, None, "generation {n}");
        let tail = stored.replayed(first, start, &image);
        assert_eq!(tail, Some(ahead), "generation {n}");
    }
}

/// The one-row entry of the atomic slot names a session that the reader does not admit, in a unit sealed again. Every
/// unit decodes and the load withholds that entry alone, so the slot is not accepted, and its encoding, which lacks the
/// entry, is not compared with it.
#[test]
fn a_slot_with_a_withheld_entry_is_not_compared_with_its_encoding() {
    let stored = &GENERATIONS[0];
    let Format::Slot(checkpoint) = stored.format else {
        unreachable!("the first generation is a slot");
    };
    let image = stored.resealed(&flipped(stored.bytes, ROW_KEY + 44), &[2]);
    let load = stored.loaded(checkpoint, &image);
    assert_eq!((load.damage.is_none(), load.slot_withheld), (true, 1));
    assert_eq!(stored.judged(&image), Ok(true));
}

/// A compact slot of three units and its fifty entries, for the reader of `stored`. The entries share a deadline, a
/// lifetime and a tail that differ from each other and from zero, so a reader that takes one field for another loads
/// other entries. The first data unit states all seven shared fields once and holds the fewest rows a unit before the
/// last may; the last unit states none, so each of its rows holds them.
fn compact(stored: &Generation) -> (Vec<u8>, Vec<CaptureEntry>) {
    let Format::Slot(checkpoint) = stored.format else {
        unreachable!("a compact slot is read as a slot generation");
    };
    let least = capacity(stored.write, 0);
    let timed = |slot| CaptureEntry {
        deadline_ns: 0x4455_6677_8899_AABB,
        lifetime_ms: 0x3B3C_3D3E,
        tail: 0x0234,
        ..numbered(slot, 2, 8 * slot, 1)
    };
    let entries: Vec<_> = (0..50).map(timed).collect();
    let plan = [(0x7F, least), (0, 50 - least)];
    let image = flat(&compact_slot(stored.write, checkpoint, &entries, &plan));
    assert_eq!(image[SLOT_FORM], COMPACT_FORM.to_le_bytes());
    (image, entries)
}

/// A compact slot loads its entries, and so does their encoding in the written form. All its units differ from the
/// stored ones, so [`judge_recovery`] hands the sealed one to the atomic reader, which installs none of it.
#[test]
fn an_accepted_slot_of_the_compact_form_loads_the_entries_of_its_encoding() {
    for stored in &GENERATIONS[..2] {
        let (image, entries) = compact(stored);
        loads_whole(stored, &image, &entries);
        assert_eq!(stored.judged(&image), Ok(true), "{:?}", stored.write);
        let installed = stored.write == BlockWrite::Atomic;
        assert_eq!(judge_recovery(&image), RecoveryVerdict::Agree { installed });
    }
}

/// A nonzero spare entry of the chunk table under a header crc computed again is no damage: the unit reads whole, the
/// load installs every stored entry, and the unit agrees. With any one further byte changed under its header crc, the
/// same unit fails the comparison. A sealer that writes another header crc fails it beside a zero entry and beside a
/// nonzero one, and so does a sealer that writes a nonzero entry itself.
#[test]
fn a_nonzero_spare_table_entry_is_the_one_difference_an_accepted_unit_may_hold() {
    for (n, stored) in GENERATIONS.iter().enumerate() {
        for at in 0..stored.units() {
            let image = spared(stored.bytes, at);
            loads_whole(stored, &image, &stored.entries);
            assert_eq!(stored.judged(&image), Ok(true), "generation {n}, unit {at}");
            for byte in (0..12).chain(16..SPARE).chain(HEADER..UNIT_LEN) {
                let further = spared(&flipped(stored.bytes, at * UNIT_LEN + byte), at);
                assert!(!seals_to(stored.bytes, &further), "byte {byte}");
            }
            let written = flipped(stored.bytes, at * UNIT_LEN + HEADER_CRC.0);
            for (again, accepted) in [
                (&written[..], stored.bytes),
                (&written, &image),
                (&image, &image),
            ] {
                assert!(!seals_to(again, accepted), "generation {n}, unit {at}");
            }
        }
    }
}

/// The test recomputes the other two checksums so only the edited checksum fails. Every
/// other byte is edited under its unit's three checksums computed again, so the edit lies behind every checksum: in
/// the header's identity and lengths, in a sealed unit's write identities, in a count, a form, a reserved byte, a
/// part's header or a record's body. The judge agrees with each image. In each generation some load installs an edited
/// entry, so the walk reaches units that a reader accepts with their edit. A reader that passes over one of these bytes
/// accepts a unit that the sealer or the encoder writes otherwise, or reads past a unit's end. The walk takes seconds,
/// so each generation's runs on a thread of its own.
#[test]
fn every_byte_of_each_stored_generation_edited_alone_under_checksums_that_hold_agrees() {
    let walk = |(n, stored): (usize, &Generation)| {
        let foreign = |entry: &CaptureEntry| !stored.entries.contains(entry);
        let mut edited = 0;
        for place in 0..stored.bytes.len() {
            // The stored checksum that holds the byte, where one does, stays as the edit leaves it.
            let within = place % UNIT_LEN;
            let stale = |&(field, _): &(usize, Checksum)| (field..field + 4).contains(&within);
            for bit in [0x01, 0x02, 0x80] {
                let mut image = stored.bytes.to_vec();
                image[place] ^= bit;
                let unit = &mut image.as_chunks_mut().0[place / UNIT_LEN];
                let others = CHECKSUMS.into_iter().filter(|crc| !stale(crc));
                others.for_each(|crc| write_crc(unit, crc));
                let at = format!("generation {n}, byte {place}, bit {bit:#04x}");
                if CHECKSUMS.iter().any(stale) {
                    let fails_it_alone = |crc| holds(unit, crc) != stale(&crc);
                    assert!(CHECKSUMS.into_iter().all(fails_it_alone), "{at}");
                }
                assert!(image != stored.bytes, "{at}");
                let judged = stored.judged(&image);
                assert!(judged.is_ok(), "{at}: {judged:?}");
                edited += usize::from(stored.installs(&image).iter().flatten().any(foreign));
            }
        }
        assert!(edited > 0, "generation {n}");
    };
    std::thread::scope(|scope| {
        for generation in GENERATIONS.iter().enumerate() {
            scope.spawn(move || walk(generation));
        }
    });
}

/// Unit 0 of each stored slot counts one row or one entry more or fewer than its units hold, under checksums that
/// hold. No such slot is accepted, and the judge agrees with each. A decode that does not hold the rows and entries
/// it decoded to unit 0's counts accepts one, and the encoder counts what it writes.
#[test]
fn a_slot_whose_unit_0_miscounts_its_rows_or_entries_by_one_is_not_accepted() {
    for n in [0, 1, 4] {
        let stored = &GENERATIONS[n];
        let Format::Slot(checkpoint) = stored.format else {
            unreachable!("generation {n} is a slot");
        };
        // The low byte of the row count and of the entry count, each one up and one down.
        for (count, step) in [(0, 1), (0, 0xFF), (8, 1), (8, 0xFF)] {
            let mut image = stored.bytes.to_vec();
            image[HEADER + count] = image[HEADER + count].wrapping_add(step);
            let image = sealed(image, 0);
            let at = format!("generation {n}, count {count}, step {step:#04x}");
            assert_eq!(accepted(&stored.loaded(checkpoint, &image)), None, "{at}");
            let judged = stored.judged(&image);
            assert!(judged.is_ok(), "{at}: {judged:?}");
        }
    }
}

/// The header mismatch for which the reader of `stored` refuses unit `at` of `image`, where it refuses it for one.
fn header_refusal(stored: &Generation, image: &[u8], at: usize) -> Option<HeaderMismatch> {
    match stored.format {
        Format::Slot(checkpoint) => match stored.loaded(checkpoint, image).damage?.first {
            UnitDamage::Header { unit, mismatch } if unit as usize == at => Some(mismatch),
            _ => None,
        },
        Format::Blocks(first) => {
            let (crc, block, mut read) = (Crc32c::detect(), nth(first, at), *unit(image, at));
            match delta::open(crc, stored.write, block, block.session, &mut read, vec![]) {
                Err(BlockHole::Header(mismatch)) => Some(mismatch),
                _ => None,
            }
        }
    }
}

/// The reader refuses a unit of an earlier session for its session, and the judge agrees. A reader that admits every
/// session its generation issued up to its own accepts the unit, and the sealer or the encoder writes the session it
/// was asked for.
#[test]
fn a_unit_of_an_earlier_session_under_checksums_that_hold_is_refused() {
    for (n, stored) in GENERATIONS.iter().enumerate() {
        let expected = match stored.format {
            Format::Slot(checkpoint) => checkpoint.session,
            Format::Blocks(first) => first.session,
        };
        let found = expected - 2;
        for at in 0..stored.units() {
            let image = earlier_session(stored, at);
            let refusal = header_refusal(stored, &image, at);
            let session = HeaderMismatch::Session { expected, found };
            assert_eq!(refusal, Some(session), "generation {n}, unit {at}");
            let judged = stored.judged(&image);
            assert!(judged.is_ok(), "generation {n}, unit {at}: {judged:?}");
        }
    }
}

/// Holds that `image` agrees with no load that installs, and that the judge returns `fails` for it over a reader that
/// admits a block on its magic alone. A judge that panics with the same words returns no verdict and fails the case.
fn fails_on_magic_alone(image: &[u8], fails: &'static str) {
    let refused = RecoveryVerdict::Agree { installed: false };
    assert_eq!(judge_recovery(image), refused);
    let mut judged = None;
    unwritten_armed(|| {
        judged = Some(judge_recovery(image));
        assert_eq!(judged, Some(refused));
    });
    assert_eq!(judged, Some(RecoveryVerdict::Fails(fails)));
}

/// An edited key byte of the first insert of the atomic blocks leaves its unit damaged, so no load installs. A
/// reader that admits a block on its magic alone installs the edited entry, which no stored generation holds, also
/// where the second block differs from the stored one in its spare table entry. An edited deadline under the stored
/// key and identity makes the entry as foreign.
#[test]
fn control_a_reader_that_admits_a_block_on_its_magic_alone_installs_a_foreign_entry() {
    let image = flipped(GENERATIONS[2].bytes, INSERT_KEY);
    let foreign =
        "a load over damaged units installs an entry that the stored generation does not hold";
    fails_on_magic_alone(&image, foreign);
    fails_on_magic_alone(&spared(&image, 1), foreign);
    fails_on_magic_alone(&flipped(GENERATIONS[2].bytes, INSERT_KEY + 56), foreign);
}

/// The same reader admits a block whose header names another key, and one of an earlier session under checksums that
/// hold, and the sealer writes the block's own key and session.
#[test]
fn control_a_reader_that_admits_a_block_on_its_magic_alone_admits_one_that_does_not_encode_back() {
    let fails = "an accepted journal block sealed again differs from its bytes";
    fails_on_magic_alone(&flipped(GENERATIONS[2].bytes, 16), fails);
    fails_on_magic_alone(&earlier_session(&GENERATIONS[2], 0), fails);
}

/// The second sealed block carries another write identity in its second sector, under checksums that hold, and is
/// refused. A reader that skips the identity admits it, and the sealer writes the block's own.
#[test]
fn control_a_reader_that_skips_the_write_identity_admits_a_sealed_block_that_does_not_encode_back()
{
    let stored = &GENERATIONS[3];
    let image = stored.resealed(&flipped(stored.bytes, UNIT_LEN + 512), &[1]);
    let agrees = RecoveryVerdict::Agree { installed: true };
    assert_eq!(judge_recovery(&image), agrees);
    let _planted = skips_identity();
    let fails = "an accepted journal block sealed again differs from its bytes";
    assert_eq!(judge_recovery(&image), RecoveryVerdict::Fails(fails));
}

/// The first row unit of the sealed slot carries another write identity in its second sector, under checksums that
/// hold, and is damage. A reader that skips the identity accepts the slot, and the encoder writes the slot's own.
#[test]
fn control_a_reader_that_skips_the_write_identity_admits_a_sealed_slot_that_does_not_encode_back() {
    let image = sealed(flipped(GENERATIONS[1].bytes, UNIT_LEN + 512), 1);
    let agrees = RecoveryVerdict::Agree { installed: true };
    assert_eq!(judge_recovery(&image), agrees);
    let _planted = skips_identity();
    let fails = "an accepted slot of the written form encoded again differs from its bytes";
    assert_eq!(judge_recovery(&image), RecoveryVerdict::Fails(fails));
}

/// A slot encoder that leaves a nonzero word behind each row writes other bytes than an accepted slot's: the stored
/// one's, and those of a damaged image once the judge seals its edited unit again. No data unit of its encoding of a
/// compact slot loads.
#[test]
fn control_an_encoder_that_leaves_a_word_behind_each_row_does_not_encode_a_slot_back() {
    let stored = &GENERATIONS[0];
    let edited = flipped(stored.bytes, ROW_KEY);
    let (image, _) = compact(stored);
    ROW_TAIL.set(true);
    let judged = [stored.bytes, &edited, &image].map(|image| stored.judged(image));
    ROW_TAIL.set(false);
    let written = "an accepted slot of the written form encoded again differs from its bytes";
    let compact = "an accepted slot of the compact form loads other entries than its encoding";
    assert_eq!(judged, [Err(written), Err(written), Err(compact)]);
}

/// A slot encoder whose seal leaves the payload behind what it filled as the buffer held it writes the bytes of the
/// judge's buffer there: neither stored slot encodes back, and unit 0 of its encoding of a compact slot holds no form
/// that a reader knows.
#[test]
fn control_an_encoder_that_leaves_its_buffer_s_bytes_in_a_unit_does_not_encode_a_slot_back() {
    let (image, _) = compact(&GENERATIONS[0]);
    let slots = [
        (&GENERATIONS[0], GENERATIONS[0].bytes),
        (&GENERATIONS[1], GENERATIONS[1].bytes),
        (&GENERATIONS[0], &image),
    ];
    STALE_TAIL.set(true);
    let judged = slots.map(|(stored, image)| stored.judged(image));
    STALE_TAIL.set(false);
    let written = "an accepted slot of the written form encoded again differs from its bytes";
    let compact = "an accepted slot of the compact form loads other entries than its encoding";
    assert_eq!(judged, [Err(written), Err(written), Err(compact)]);
}

#[test]
fn a_pad_s_empty_part_list_packs_to_its_mark_and_seals_again_to_the_pad_s_bytes() {
    use super::super::recovery::delta_tests::{SESSION, block, pad_unit};
    let crc = Crc32c::detect();
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let block = block(7);
        let pad = pad_unit(write, block, 3, |_| {});
        let mut opened = *pad;
        let parts = delta::open(crc, write, block, SESSION, &mut opened, vec![]);
        let parts = parts.expect("the reader accepts a pad");
        assert!(parts.is_empty(), "{write:?}");
        let mut payload = packed(&parts);
        assert_eq!(payload, b"IMGCKPAD\0\0", "{write:?}");
        delta::restate(&mut payload, 3);
        let mut again = [!0; UNIT_LEN];
        delta::seal_under(crc, write, block, &payload, &mut again);
        assert!(again == *pad, "{write:?}");
    }
}

#[test]
fn a_block_of_short_removals_seals_again_to_its_bytes_in_each_form() {
    use super::super::recovery::delta::Cause;
    use super::super::recovery::delta_tests::{
        SESSION, TAIL_UNIT, block, packed_bodies, placed, short_body, wide,
    };
    let crc = Crc32c::detect();
    let (own, joined, alone) = (wide(1, 8, 1), placed(3, 24), wide(5, 40, 2));
    let earlier = CaptureEntry {
        session: SESSION - 2,
        ..wide(2, 16, 1)
    };
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let mut bodies = Vec::new();
        for old in [&own, &earlier] {
            for new in [None, Some((&alone, None)), Some((&joined, Some(TAIL_UNIT)))] {
                for cause in [Cause::Evict, Cause::Invalidate, Cause::Expire] {
                    bodies.push(short_body(old, cause, SESSION, new));
                }
            }
        }
        let units = packed_bodies(write, block(7), (0..).zip(bodies));
        assert_eq!(units.len(), 1, "premise: one block");
        let mut opened = *units[0];
        let parts = delta::open(crc, write, block(7), SESSION, &mut opened, vec![]);
        let parts = parts.expect("the reader accepts the block");
        assert_eq!(parts.len(), 18, "{write:?}");
        for (head, body) in &parts {
            assert!(
                Record::decode(head.kind, body).is_some(),
                "{write:?}: {head:?}"
            );
        }
        let mut again = [!0; UNIT_LEN];
        delta::seal_under(crc, write, block(7), &packed(&parts), &mut again);
        assert!(again == *units[0], "{write:?}");
    }
}

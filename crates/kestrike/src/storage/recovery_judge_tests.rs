//! The judge's cases: each stored generation loads whole under the judge's literals, a seeded sweep of its edits
//! agrees, a sealed edit that a decoder accepts encodes back, the two runs of a pair of blocks and a withheld entry
//! count as the judge states, and so do a unit's three checksums and its spare table entry. The controls run the judge
//! over a block reader that admits a block on its magic alone, over a reader that skips the write identity of a sealed
//! unit, and over a slot encoder that writes a word behind each row.

use super::super::recovery::checkpoint::ROW_TAIL;
use super::super::recovery::compact_unit_tests::{capacity, compact_slot};
use super::super::recovery::sealed_tests::skips_identity;
use super::super::seeded::SplitMix64;
use super::super::unwritten_armed;
use super::*;

const SEED: u64 = 0x5245_434F_5645_5259;

/// The edits of each generation in the sweep.
const EDITS: usize = 600;

/// The first byte of the key of the first insert of either blocks generation: behind the payload's sequence and
/// count and the part's header.
const INSERT_KEY: usize = HEADER + 10 + 16;

/// The first byte of the key of the atomic slot's second entry, whose one row is the fifth of unit 2.
const ROW_KEY: usize = 2 * UNIT_LEN + HEADER + 8 + 4 * 96;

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

/// [`EDITS`] edits of each generation from [`SEED`], each of one to four bytes in one unit up to all of them, judged
/// beside that generation. Every edited unit is damaged, so ENTRIES-OF-THE-STORED-IMAGE bears on every image. Each
/// generation's sweep reaches images whose load installs an entry and images whose load installs none. Each image
/// agrees through [`judge_recovery`] as well, which judges it beside the same generation, or beside the atomic one
/// where every unit differs, also where the image shares more bytes with the sealed one.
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
            let beside = if tied { &GENERATIONS[n & !1] } else { stored };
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
    for (n, entry, place) in [(0, 1, ROW_KEY), (2, 0, INSERT_KEY), (3, 0, INSERT_KEY)] {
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
    for stored in &GENERATIONS[2..] {
        let image = flipped(stored.bytes, UNIT_LEN + HEADER);
        let ahead = &stored.entries[..stored.entries.len() - 1];
        assert_eq!(stored.installs(&image), [ahead], "{:?}", stored.write);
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

/// A compact slot of three units and its fifty entries, for the reader of `stored`. The first data unit holds the
/// fewest rows a unit before the last may.
fn compact(stored: &Generation) -> (Vec<u8>, Vec<CaptureEntry>) {
    let Format::Slot(checkpoint) = stored.format else {
        unreachable!("a compact slot is read as a slot generation");
    };
    let least = capacity(stored.write, 0);
    let entries: Vec<_> = (0..50).map(|slot| numbered(slot, 2, 8 * slot, 1)).collect();
    let plan = [(0, least), (0, 50 - least)];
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

/// The same reader admits a block whose header names another key, and the sealer writes the block's own.
#[test]
fn control_a_reader_that_admits_a_block_on_its_magic_alone_admits_one_that_does_not_encode_back() {
    fails_on_magic_alone(
        &flipped(GENERATIONS[2].bytes, 16),
        "an accepted journal block sealed again differs from its bytes",
    );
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
    let mut image = flipped(GENERATIONS[1].bytes, UNIT_LEN + 512);
    let edited = &mut image.as_chunks_mut().0[1];
    CHECKSUMS.into_iter().for_each(|crc| write_crc(edited, crc));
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

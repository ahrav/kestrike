use std::ops::Range;

use super::data_hash::DataHash;
use super::datagram::PeerId;
use super::geometry::FRAGMENT_LEN;
use super::walk::{Session, Walks};
use crate::storage::seeded::SplitMix64;
use crate::storage::{Crc32c, ReadOp, RunningCrc, ZeroRuns};

const FRAGMENT: u64 = FRAGMENT_LEN as u64;
const CHUNK: u64 = 8192;
const OP: ReadOp = ReadOp {
    slot: 1,
    generation: 7,
};

pub(super) fn payload(len: usize, seed: u64) -> Vec<u8> {
    let mut stream = SplitMix64::new(seed);
    let mut bytes = vec![0_u8; len];
    for chunk in bytes.chunks_mut(8) {
        let word = stream.next_u64().to_le_bytes();
        chunk.copy_from_slice(&word[..chunk.len()]);
    }
    bytes
}

pub(super) fn chunks(len: u64, header: u64, windows: Range<u64>) -> Vec<Range<u64>> {
    windows
        .map(|window| {
            (window * CHUNK).saturating_sub(header)..((window + 1) * CHUNK - header).min(len)
        })
        .filter(|chunk| chunk.start < chunk.end)
        .collect()
}

fn fold(walks: &mut Walks, op: ReadOp, bytes: &[u8], chunks: &[Range<u64>], piece: usize) {
    keyed(walks, op, bytes, chunks, piece, None);
}

fn keyed(
    walks: &mut Walks,
    op: ReadOp,
    bytes: &[u8],
    chunks: &[Range<u64>],
    piece: usize,
    key: Option<(&DataHash, Session)>,
) {
    let (hash, session) = (key.map(|key| key.0), key.map(|key| key.1));
    let crc = Crc32c::detect();
    for chunk in chunks {
        let mut running: RunningCrc = crc.start();
        let mut at = chunk.start;
        while at < chunk.end {
            let take = piece.min((chunk.end - at) as usize);
            let run = &bytes[at as usize..at as usize + take];
            walks.begin(op, at, at == chunk.start, || session);
            walks.fold(op, at, run, &mut running, hash);
            at += take as u64;
        }
        let whole = &bytes[chunk.start as usize..chunk.end as usize];
        assert_eq!(
            running.finish(),
            crc.checksum(whole),
            "the fold leaves the chunk's checksum in the register"
        );
    }
}

pub(super) fn expected(bytes: &[u8], range: &Range<u64>, upto: u64) -> Vec<u32> {
    let crc = Crc32c::detect();
    (range.start / FRAGMENT..upto.div_ceil(FRAGMENT))
        .map(|index| {
            let start = (index * FRAGMENT).max(range.start) as usize;
            let end = ((index + 1) * FRAGMENT).min(range.end) as usize;
            crc.checksum(&bytes[start..end])
        })
        .collect()
}

#[test]
fn a_walk_hands_the_checksum_of_each_fragment_s_bytes_at_every_piece_length() {
    let bytes = payload(68_064, 11);
    let len = bytes.len() as u64;
    for header in [148, 16, 8191] {
        let chunks = chunks(len, header, 0..10);
        for piece in [1, 7, 148, 3000, 8044, 8192, 100_000] {
            let mut walks = Walks::new(Crc32c::detect(), 4, 17);
            fold(&mut walks, OP, &bytes, &chunks, piece);
            let handed = walks.take(OP, &(0..len), None).body_crcs.to_vec();
            assert_eq!(
                handed,
                expected(&bytes, &(0..len), len),
                "a header of {header} bytes in pieces of {piece}"
            );
            assert_eq!(handed.len(), 9, "nine fragments");
        }
    }
}

#[test]
fn a_walk_of_a_later_command_starts_with_the_part_of_the_fragment_its_first_byte_lies_in() {
    let crc = Crc32c::detect();
    let bytes = payload(250_064, 12);
    let (len, header) = (bytes.len() as u64, 236);
    let cut = 16 * CHUNK - header;
    let mut walks = Walks::new(crc, 4, 17);
    let first = chunks(len, header, 0..16);
    fold(&mut walks, OP, &bytes, &first, 3000);
    let head = walks.take(OP, &(0..cut), None).body_crcs.to_vec();
    assert_eq!(head, expected(&bytes, &(0..cut), cut));
    assert_eq!(
        head.len(),
        16,
        "fifteen fragments and the part of the sixteenth"
    );
    let second = chunks(len, header, 16..32);
    fold(&mut walks, OP, &bytes, &second, 3000);
    let tail = walks.take(OP, &(cut..len), None).body_crcs.to_vec();
    assert_eq!(tail, expected(&bytes, &(cut..len), len));
    assert_eq!(tail.len(), 16);
    let joined = crc.combine(head[15], &ZeroRuns::new().run(crc, header), tail[0]);
    let sixteenth = &bytes[15 * FRAGMENT as usize..16 * FRAGMENT as usize];
    assert_eq!(
        joined,
        crc.checksum(sixteenth),
        "the two parts make the fragment"
    );
}

#[test]
fn a_take_short_of_the_walk_s_end_hands_the_fragments_that_end_within_its_range() {
    let bytes = payload(40_000, 13);
    let (len, header) = (bytes.len() as u64, 148);
    let chunks = chunks(len, header, 0..5);
    let mut walks = Walks::new(Crc32c::detect(), 4, 17);
    fold(&mut walks, OP, &bytes, &chunks, 3000);
    let verified = chunks[2].end;
    let handed = walks.take(OP, &(0..verified), None).body_crcs.to_vec();
    let whole = (verified / FRAGMENT) * FRAGMENT;
    assert_eq!(handed, expected(&bytes, &(0..verified), whole));
    assert_eq!(
        handed.len(),
        2,
        "the third fragment ends past the verified bytes"
    );
}

#[test]
fn a_take_for_another_operation_or_another_start_and_a_second_take_hand_nothing() {
    let bytes = payload(20_000, 14);
    let len = bytes.len() as u64;
    let chunks = chunks(len, 148, 0..3);
    let later = ReadOp {
        generation: OP.generation + 1,
        ..OP
    };
    for (op, range) in [(later, 0..len), (OP, 1..len), (OP, 0..len + 1)] {
        let mut walks = Walks::new(Crc32c::detect(), 4, 17);
        fold(&mut walks, OP, &bytes, &chunks, 3000);
        assert_eq!(
            walks.take(op, &range, None).body_crcs,
            &[] as &[u32],
            "{op:?} over {range:?}"
        );
        assert_eq!(
            walks.take(OP, &(0..len), None).body_crcs,
            &[] as &[u32],
            "a take ends the walk"
        );
    }
    let mut walks = Walks::new(Crc32c::detect(), 4, 17);
    fold(&mut walks, OP, &bytes, &chunks, 3000);
    assert_eq!(walks.take(OP, &(0..len), None).body_crcs.len(), 3);
    assert_eq!(walks.take(OP, &(0..len), None).body_crcs, &[] as &[u32]);
}

#[test]
fn a_walk_that_begins_inside_a_chunk_or_passes_its_row_hands_nothing_and_folds_every_byte() {
    let crc = Crc32c::detect();
    let bytes = payload(30_000, 15);
    let len = bytes.len() as u64;
    let mut walks = Walks::new(crc, 4, 17);
    let mut running = crc.start();
    walks.begin(OP, 100, false, || None);
    walks.fold(OP, 100, &bytes[100..9000], &mut running, None);
    assert_eq!(running.finish(), crc.checksum(&bytes[100..9000]));
    assert_eq!(walks.take(OP, &(100..9000), None).body_crcs, &[] as &[u32]);
    let mut narrow = Walks::new(crc, 4, 2);
    fold(&mut narrow, OP, &bytes, &chunks(len, 148, 0..4), 3000);
    assert_eq!(narrow.take(OP, &(0..len), None).body_crcs, &[] as &[u32]);
}

pub(super) const SESSION: Session = (PeerId(0), ([1; 16], [2; 16]));

pub(super) fn digests(hash: &DataHash, bytes: &[u8], fragments: Range<u64>) -> Vec<[u8; 16]> {
    fragments
        .map(|index| {
            let start = (index * FRAGMENT) as usize;
            let end = ((index + 1) * FRAGMENT).min(bytes.len() as u64) as usize;
            hash.digest([&bytes[start..end], &[]])
        })
        .collect()
}

#[test]
fn a_keyed_walk_hands_the_digest_of_each_whole_fragment_at_every_piece_length() {
    let hash = DataHash::new([0x5a; 16]);
    let bytes = payload(68_064, 21);
    let len = bytes.len() as u64;
    for header in [148, 16, 8191] {
        let chunks = chunks(len, header, 0..10);
        for piece in [1, 7, 148, 3000, 8044, 8192, 100_000] {
            let mut walks = Walks::new(Crc32c::detect(), 4, 17);
            keyed(
                &mut walks,
                OP,
                &bytes,
                &chunks,
                piece,
                Some((&hash, SESSION)),
            );
            walks.seal(OP, &(0..len), len, &hash);
            let taken = walks.take(OP, &(0..len), Some(SESSION));
            assert_eq!(taken.whole, (1 << 9) - 1, "every fragment is whole");
            assert_eq!(
                taken.digests,
                digests(&hash, &bytes, 0..9),
                "a header of {header} bytes in pieces of {piece}"
            );
            assert_eq!(taken.body_crcs, expected(&bytes, &(0..len), len));
        }
    }
}

#[test]
fn a_keyed_walk_of_a_later_command_ends_the_digest_of_the_fragment_it_begins_inside() {
    let hash = DataHash::new([0xa5; 16]);
    let bytes = payload(250_064, 22);
    let (len, header) = (bytes.len() as u64, 236);
    let cut = 16 * CHUNK - header;
    let mut walks = Walks::new(Crc32c::detect(), 4, 17);
    let first = chunks(len, header, 0..16);
    keyed(&mut walks, OP, &bytes, &first, 3000, Some((&hash, SESSION)));
    walks.seal(OP, &(0..cut), len, &hash);
    let head = walks.take(OP, &(0..cut), Some(SESSION));
    assert_eq!(
        head.whole,
        (1 << 15) - 1,
        "the sixteenth fragment ends in the next command"
    );
    assert_eq!(head.digests[..15], digests(&hash, &bytes, 0..15));
    let second = chunks(len, header, 16..32);
    keyed(
        &mut walks,
        OP,
        &bytes,
        &second,
        3000,
        Some((&hash, SESSION)),
    );
    walks.seal(OP, &(cut..len), len, &hash);
    let tail = walks.take(OP, &(cut..len), Some(SESSION));
    assert_eq!(
        tail.whole,
        (1 << 16) - 1,
        "the first entry holds the fragment both commands touch"
    );
    assert_eq!(tail.digests, digests(&hash, &bytes, 15..31));
}

#[test]
fn a_later_command_hands_no_digest_of_a_fragment_whose_first_part_it_cannot_vouch_for() {
    let hash = DataHash::new([0x5a; 16]);
    let bytes = payload(250_064, 24);
    let (len, header) = (bytes.len() as u64, 236);
    let cut = 16 * CHUNK - header;
    let other = (PeerId(1), SESSION.1);
    for (what, taken, from, session) in [
        ("another session", cut, 16, other),
        ("a chunk left out", cut, 17, SESSION),
        (
            "a last chunk that was not verified",
            cut - CHUNK,
            16,
            SESSION,
        ),
    ] {
        let mut walks = Walks::new(Crc32c::detect(), 4, 17);
        let first = chunks(len, header, 0..16);
        keyed(&mut walks, OP, &bytes, &first, 3000, Some((&hash, SESSION)));
        let head = walks.take(OP, &(0..taken), Some(SESSION));
        assert_eq!(head.whole & 0xff, 0xff, "{what}: the first command");
        let second = chunks(len, header, from..32);
        keyed(
            &mut walks,
            OP,
            &bytes,
            &second,
            3000,
            Some((&hash, session)),
        );
        let start = second[0].start;
        assert!(
            !start.is_multiple_of(FRAGMENT),
            "{what}: begins inside a fragment"
        );
        walks.seal(OP, &(start..len), len, &hash);
        let tail = walks.take(OP, &(start..len), Some(session));
        assert_eq!(tail.whole & 0b11, 0b10, "{what}");
    }
}

#[test]
fn a_walk_hands_no_digest_under_another_session_past_its_verified_bytes_or_behind_a_fold_with_no_key()
 {
    let hash = DataHash::new([0x33; 16]);
    let bytes = payload(40_000, 23);
    let len = bytes.len() as u64;
    let chunks = chunks(len, 148, 0..5);
    let other = (PeerId(1), SESSION.1);
    let mut walks = Walks::new(Crc32c::detect(), 4, 17);
    keyed(
        &mut walks,
        OP,
        &bytes,
        &chunks,
        3000,
        Some((&hash, SESSION)),
    );
    walks.seal(OP, &(0..len), len, &hash);
    let taken = walks.take(OP, &(0..len), Some(other));
    assert_eq!(taken.whole, 0, "another session takes no digest");
    assert_eq!(taken.body_crcs, expected(&bytes, &(0..len), len));
    keyed(
        &mut walks,
        OP,
        &bytes,
        &chunks,
        3000,
        Some((&hash, SESSION)),
    );
    let verified = chunks[2].end;
    walks.seal(OP, &(0..verified), len, &hash);
    let taken = walks.take(OP, &(0..verified), Some(SESSION));
    assert_eq!(
        taken.whole, 0b11,
        "the fragments that end within the verified bytes"
    );
    assert_eq!(taken.digests, digests(&hash, &bytes, 0..2));
    keyed(
        &mut walks,
        OP,
        &bytes,
        &chunks[..2],
        3000,
        Some((&hash, SESSION)),
    );
    fold(&mut walks, OP, &bytes, &chunks[2..], 3000);
    walks.seal(OP, &(0..len), len, &hash);
    let taken = walks.take(OP, &(0..len), Some(SESSION));
    assert_eq!(taken.whole, 0, "a fold with no key ends the walk's digests");
    assert_eq!(taken.body_crcs, expected(&bytes, &(0..len), len));
}

#[test]
fn a_slot_s_next_operation_takes_its_own_bytes_and_a_run_past_a_gap_hands_nothing() {
    let hash = DataHash::new([0x6c; 16]);
    let (dropped, bytes) = (payload(40_000, 24), payload(40_000, 25));
    let len = bytes.len() as u64;
    let chunks = chunks(len, 148, 0..5);
    let key = Some((&hash, SESSION));
    let later = ReadOp {
        generation: OP.generation + 1,
        ..OP
    };
    let mut walks = Walks::new(Crc32c::detect(), 4, 17);
    keyed(&mut walks, OP, &dropped, &chunks[..2], 3000, key);
    keyed(&mut walks, later, &bytes, &chunks, 3000, key);
    walks.seal(later, &(0..len), len, &hash);
    let taken = walks.take(later, &(0..len), Some(SESSION));
    assert_eq!(taken.whole, (1 << 5) - 1, "the later operation's fragments");
    assert_eq!(taken.digests, digests(&hash, &bytes, 0..5));
    assert_eq!(taken.body_crcs, expected(&bytes, &(0..len), len));
    keyed(&mut walks, OP, &bytes, &chunks[..2], 3000, key);
    keyed(&mut walks, OP, &bytes, &chunks[3..], 3000, key);
    let taken = walks.take(OP, &(0..len), Some(SESSION));
    assert_eq!(
        taken.body_crcs,
        &[] as &[u32],
        "the run past the gap begins a walk of its own"
    );
    assert_eq!(taken.whole, 0);
}

//! The tests run the checking thread's walk over one command and install its result in the owner's walks.

use std::ops::Range;

use super::data_hash::DataHash;
use super::datagram::PeerId;
use super::hit_walk::{DataKeys, FRAGMENTS, Keyed, Made, Named, ThreadWalk};
use super::tag_input_tests::ring;
use super::walk::{Lent, Session, Walks};
use super::walk_tests::{SESSION, chunks, digests, expected, payload};
use crate::storage::{ChunkFold, Crc32c, HitChunk, HitFold, HitNote, HitResult, ReadOp};

const ENDPOINT: u32 = 0x00E1_0001;
const OP: ReadOp = ReadOp {
    slot: 2,
    generation: 11,
};

struct Keys {
    epoch: u32,
    hash: DataHash,
}

impl DataKeys for Keys {
    fn with_data_hash<R>(
        &self,
        (peer, key_epoch): (PeerId, u32),
        endpoint: u32,
        nonces: ([u8; 16], [u8; 16]),
        run: impl FnOnce(&DataHash) -> R,
    ) -> Option<R> {
        let held = key_epoch == self.epoch && (peer, nonces) == SESSION && endpoint == ENDPOINT;
        held.then(|| run(&self.hash))
    }
}

fn folded(
    walk: &mut ThreadWalk,
    keys: &Keys,
    note: Option<&HitNote>,
    bytes: &[u8],
    chunks: &[Range<u64>],
) -> HitResult {
    let crc = Crc32c::detect();
    let mut result = [u64::MAX; crate::storage::RESULT_WORDS];
    for (part, chunk) in chunks.iter().enumerate() {
        let piece = &bytes[chunk.start as usize..chunk.end as usize];
        let handed = HitChunk {
            note,
            at: chunk.start,
            total: bytes.len() as u64,
            part: part as u32,
            parts: chunks.len() as u32,
            bytes: piece,
        };
        let sum = Keyed { walk, keys }.fold(handed, &mut result);
        assert_eq!(sum, crc.checksum(piece), "chunk {part}'s own checksum");
    }
    result
}

struct Taken {
    crcs: Vec<u32>,
    digests: Vec<[u8; 16]>,
    whole: u64,
}

fn taken(
    walks: &mut Walks,
    session: Option<Session>,
    range: Range<u64>,
    upto: u64,
    note: &HitNote,
    result: &HitResult,
) -> Taken {
    let ring = ring();
    let mut lent = Lent {
        walks,
        ring: &ring,
        endpoint: ENDPOINT,
        session: |_: ReadOp| session,
    };
    lent.handed(OP, range.clone(), note, result, None);
    let taken = walks.take(OP, &(range.start..upto), session);
    Taken {
        crcs: taken.body_crcs.to_vec(),
        digests: taken.digests.to_vec(),
        whole: taken.whole,
    }
}

fn noted(session: Option<Session>) -> HitNote {
    let ring = ring();
    let mut walks = Walks::new(Crc32c::detect(), 4, 17);
    let mut lent = Lent {
        walks: &mut walks,
        ring: &ring,
        endpoint: ENDPOINT,
        session: |_: ReadOp| session,
    };
    lent.note(OP).expect("the owner notes every hand-over")
}

fn keys() -> Keys {
    Keys {
        epoch: ring().epoch(),
        hash: DataHash::new([0x5a; 16]),
    }
}

#[test]
fn a_note_carries_its_session_endpoint_and_epoch_and_a_result_its_fragments() {
    for session in [
        None,
        Some(SESSION),
        Some((PeerId(u16::MAX), ([0xfe; 16], [7; 16]))),
    ] {
        let named = Named {
            session,
            endpoint: u32::MAX - 5,
            epoch: u32::MAX - 9,
        };
        assert_eq!(Named::of(&named.note()), named);
    }
    assert_eq!(
        Named::of(&noted(Some(SESSION))),
        Named {
            session: Some(SESSION),
            endpoint: ENDPOINT,
            epoch: ring().epoch()
        }
    );
}

#[test]
fn the_thread_s_walk_over_a_command_hands_the_owner_each_fragment_s_checksum_and_digest() {
    let keys = keys();
    let bytes = payload(68_064, 31);
    let len = bytes.len() as u64;
    let note = noted(Some(SESSION));
    for header in [148, 16, 8191] {
        let chunks = chunks(len, header, 0..10);
        let mut walk = ThreadWalk::new(Crc32c::detect());
        let result = folded(&mut walk, &keys, Some(&note), &bytes, &chunks);
        let mut walks = Walks::new(Crc32c::detect(), 4, 17);
        let taken = taken(&mut walks, Some(SESSION), 0..len, len, &note, &result);
        assert_eq!(
            taken.crcs,
            expected(&bytes, &(0..len), len),
            "header {header}"
        );
        assert_eq!(taken.whole, (1 << 9) - 1, "every fragment is whole");
        assert_eq!(
            taken.digests,
            digests(&keys.hash, &bytes, 0..9),
            "header {header}"
        );
        let again = folded(&mut walk, &keys, Some(&note), &bytes, &chunks);
        assert_eq!(again, result, "the walk's next job starts from nothing");
    }
}

#[test]
fn the_join_of_a_read_s_two_commands_hands_no_digest_for_the_fragment_the_second_begins_inside() {
    let keys = keys();
    let bytes = payload(250_064, 32);
    let (len, header) = (bytes.len() as u64, 236);
    let cut = 16 * 8192 - header;
    let note = noted(Some(SESSION));
    let mut walk = ThreadWalk::new(Crc32c::detect());
    let mut walks = Walks::new(Crc32c::detect(), 4, 17);
    let head = folded(
        &mut walk,
        &keys,
        Some(&note),
        &bytes,
        &chunks(len, header, 0..16),
    );
    let head = taken(&mut walks, Some(SESSION), 0..cut, cut, &note, &head);
    assert_eq!(
        head.whole,
        (1 << 15) - 1,
        "the sixteenth fragment ends in the next command"
    );
    assert_eq!(head.digests[..15], digests(&keys.hash, &bytes, 0..15));
    assert_eq!(head.crcs, expected(&bytes, &(0..cut), cut));
    let tail = folded(
        &mut walk,
        &keys,
        Some(&note),
        &bytes,
        &chunks(len, header, 16..32),
    );
    let tail = taken(&mut walks, Some(SESSION), cut..len, len, &note, &tail);
    assert_eq!(
        tail.whole,
        ((1 << 16) - 1) & !1,
        "the first entry is a part"
    );
    assert_eq!(tail.digests[1..], digests(&keys.hash, &bytes, 16..31));
    assert_eq!(tail.crcs, expected(&bytes, &(cut..len), len));
}

#[test]
fn two_results_of_one_read_handed_ahead_of_both_takes_each_keep_their_own_fragments() {
    let keys = keys();
    let bytes = payload(8 * 8192, 36);
    let len = bytes.len() as u64;
    let half = 4 * 8192;
    let note = noted(Some(SESSION));
    let mut walk = ThreadWalk::new(Crc32c::detect());
    let pieces = chunks(len, 0, 0..8);
    let first = folded(&mut walk, &keys, Some(&note), &bytes, &pieces[..4]);
    let second = folded(&mut walk, &keys, Some(&note), &bytes, &pieces[4..]);
    let mut walks = Walks::new(Crc32c::detect(), 4, 17);
    let mut budget = crate::storage::EngineBudget::new(1 << 20);
    walks.hold_behind(&mut budget).expect("a row of results");
    let ring = ring();
    let mut lent = Lent {
        walks: &mut walks,
        ring: &ring,
        endpoint: ENDPOINT,
        session: |_: ReadOp| Some(SESSION),
    };
    lent.handed(OP, 0..half, &note, &first, None);
    lent.handed(OP, half..len, &note, &second, None);
    for (range, fragments) in [(0..half, 0..4), (half..len, 4..8)] {
        let taken = walks.take(OP, &range, Some(SESSION));
        assert_eq!(taken.whole, 0b1111, "{range:?}");
        assert_eq!(taken.digests, digests(&keys.hash, &bytes, fragments));
        assert_eq!(taken.body_crcs, expected(&bytes, &range, range.end));
    }
    let again = walks.take(OP, &(half..len), Some(SESSION));
    assert_eq!((again.whole, again.body_crcs.len()), (0, 0), "taken once");
}

#[test]
fn a_result_hands_no_digest_to_another_session_under_another_epoch_or_without_a_session() {
    let bytes = payload(40_000, 33);
    let len = bytes.len() as u64;
    let chunks = chunks(len, 148, 0..5);
    let sums = expected(&bytes, &(0..len), len);
    let note = noted(Some(SESSION));
    let mut walk = ThreadWalk::new(Crc32c::detect());
    let mut walks = Walks::new(Crc32c::detect(), 4, 17);

    let result = folded(&mut walk, &keys(), Some(&note), &bytes, &chunks);
    let other = Some((PeerId(1), SESSION.1));
    let taken_by_other = taken(&mut walks, other, 0..len, len, &note, &result);
    assert_eq!(
        (taken_by_other.whole, &taken_by_other.crcs),
        (0, &sums),
        "another session"
    );

    let stale = Keys {
        epoch: ring().epoch() + 1,
        ..keys()
    };
    let result = folded(&mut walk, &stale, Some(&note), &bytes, &chunks);
    let by_stale = taken(&mut walks, Some(SESSION), 0..len, len, &note, &result);
    assert_eq!(
        (by_stale.whole, &by_stale.crcs),
        (0, &sums),
        "the thread's keys of another epoch"
    );

    let old = Named {
        epoch: ring().epoch() - 1,
        ..Named::of(&note)
    }
    .note();
    let earlier = Keys {
        epoch: ring().epoch() - 1,
        ..keys()
    };
    let result = folded(&mut walk, &earlier, Some(&old), &bytes, &chunks);
    assert_ne!(
        Made(&result).whole(),
        0,
        "premise: the thread made digests under the old epoch"
    );
    let by_old = taken(&mut walks, Some(SESSION), 0..len, len, &old, &result);
    assert_eq!(
        (by_old.whole, &by_old.crcs),
        (0, &sums),
        "a note of an epoch the ring left"
    );

    let bare = noted(None);
    let result = folded(&mut walk, &keys(), Some(&bare), &bytes, &chunks);
    let unkeyed = taken(&mut walks, None, 0..len, len, &bare, &result);
    assert_eq!((unkeyed.whole, &unkeyed.crcs), (0, &sums), "no session");
}

#[test]
fn a_take_short_of_the_command_hands_the_fragments_that_end_within_it_and_a_long_command_nothing() {
    let keys = keys();
    let note = noted(Some(SESSION));
    let mut walk = ThreadWalk::new(Crc32c::detect());
    let mut walks = Walks::new(Crc32c::detect(), 4, 17);
    let bytes = payload(40_000, 34);
    let len = bytes.len() as u64;
    let pieces = chunks(len, 148, 0..5);
    let result = folded(&mut walk, &keys, Some(&note), &bytes, &pieces);
    let verified = pieces[2].end;
    let short = taken(&mut walks, Some(SESSION), 0..len, verified, &note, &result);
    assert_eq!(
        short.whole, 0b11,
        "the fragments that end within the verified bytes"
    );
    assert_eq!(short.digests, digests(&keys.hash, &bytes, 0..2));
    assert_eq!(short.crcs, expected(&bytes, &(0..len), verified)[..2]);

    let long = payload((FRAGMENTS + 1) * 8192, 35);
    let len = long.len() as u64;
    let result = folded(&mut walk, &keys, Some(&note), &long, &chunks(len, 0, 0..33));
    assert_eq!(Made(&result).count(), 0, "a command past the result's row");
    let none = taken(&mut walks, Some(SESSION), 0..len, len, &note, &result);
    assert_eq!((none.crcs.len(), none.whole), (0, 0));

    let result = folded(&mut walk, &keys, None, &bytes, &pieces);
    assert_eq!(
        result,
        [u64::MAX; crate::storage::RESULT_WORDS],
        "no note, no result"
    );
}

fn cut_folded(
    keys: [&Keys; 2],
    note: &HitNote,
    bytes: &[u8],
    pieces: &[Range<u64>],
    cut: u64,
) -> [HitResult; 2] {
    let head: Vec<_> = (pieces.iter())
        .filter(|piece| piece.start < cut)
        .map(|piece| piece.start..piece.end.min(cut))
        .collect();
    let rest: Vec<_> = (pieces.iter())
        .filter(|piece| piece.end > cut)
        .map(|piece| piece.start.max(cut)..piece.end)
        .collect();
    let crc = Crc32c::detect();
    let half = |keys, half: &[_]| folded(&mut ThreadWalk::new(crc), keys, Some(note), bytes, half);
    [half(keys[0], &head), half(keys[1], &rest)]
}

#[test]
fn the_results_of_two_cut_commands_hand_each_fragment_as_one_thread_s_walks_do() {
    let (current, bytes) = (keys(), payload(241_011, 37));
    let stale = Keys {
        epoch: ring().epoch() + 1,
        ..keys()
    };
    let (len, header) = (bytes.len() as u64, 148);
    let edge = 16 * 8192 - header;
    let note = noted(Some(SESSION));
    let commands = [
        (0..edge, chunks(len, header, 0..16), 65_536),
        (edge..len, chunks(len, header, 16..30), 188_416),
    ];
    for (threads, made) in [
        ([&current, &current], [0x7fff, 0x7ffe]),
        ([&current, &stale], [0x00ff, 0x00fe]),
        ([&stale, &current], [0x7f00, 0x7f00]),
    ] {
        let mut walks = Walks::new(Crc32c::detect(), 4, 17);
        let mut budget = crate::storage::EngineBudget::new(1 << 20);
        walks.hold_behind(&mut budget).expect("a row of results");
        let ring = ring();
        let mut lent = Lent {
            walks: &mut walks,
            ring: &ring,
            endpoint: ENDPOINT,
            session: |_: ReadOp| Some(SESSION),
        };
        for (range, pieces, cut) in &commands {
            let [head, rest] = cut_folded(threads, &note, &bytes, pieces, *cut);
            lent.handed(OP, range.clone(), &note, &head, Some(&rest));
        }
        for ((range, _, _), made) in commands.iter().zip(made) {
            let taken = walks.take(OP, range, Some(SESSION));
            assert_eq!(taken.whole, made, "{range:?}");
            assert_eq!(taken.body_crcs, expected(&bytes, range, range.end));
            let first = range.start / 8192;
            for at in (0..15_u64).filter(|at| made >> at & 1 == 1) {
                let own = digests(&current.hash, &bytes, first + at..first + at + 1);
                assert_eq!(
                    taken.digests[at as usize],
                    own[0],
                    "fragment {}",
                    first + at
                );
            }
        }
    }
}

#[test]
fn a_cut_command_with_a_half_that_made_no_result_hands_nothing() {
    let (keys, bytes) = (keys(), payload(120_000, 38));
    let len = bytes.len() as u64;
    let note = noted(Some(SESSION));
    let pieces = chunks(len, 148, 0..15);
    let [head, rest] = cut_folded([&keys, &keys], &note, &bytes, &pieces, 57_344);
    let none = [0; crate::storage::RESULT_WORDS];
    for (halves, count) in [
        ((&head, &rest), 15),
        ((&head, &none), 0),
        ((&none, &rest), 0),
    ] {
        let mut walks = Walks::new(Crc32c::detect(), 4, 17);
        let ring = ring();
        let mut lent = Lent {
            walks: &mut walks,
            ring: &ring,
            endpoint: ENDPOINT,
            session: |_: ReadOp| Some(SESSION),
        };
        lent.handed(OP, 0..len, &note, halves.0, Some(halves.1));
        let taken = walks.take(OP, &(0..len), Some(SESSION));
        assert_eq!(taken.body_crcs.len(), count);
        assert_eq!(taken.whole, (1 << count) - 1);
    }
}

#[test]
fn a_result_whose_count_is_not_the_command_s_fragments_hands_nothing() {
    let (keys, bytes) = (keys(), payload(68_064, 39));
    let len = bytes.len() as u64;
    let note = noted(Some(SESSION));
    let mut walk = ThreadWalk::new(Crc32c::detect());
    let mut walks = Walks::new(Crc32c::detect(), 4, 17);
    let made = folded(
        &mut walk,
        &keys,
        Some(&note),
        &bytes,
        &chunks(len, 148, 0..10),
    );
    let inside = 8192 - 148..len;
    for (range, count, taken_of) in [
        (0..len, 9, 9),
        (0..len, 8, 0),
        (0..len, 10, 0),
        (0..len, 0, 0),
        (inside.clone(), 9, 9),
        (8192..len, 9, 0),
        (0..len - 8192, 9, 0),
        (0..len, 9, 9),
    ] {
        let mut result = made;
        result[0] = made[0] & !0xff | count;
        let upto = range.end;
        let taken = taken(
            &mut walks,
            Some(SESSION),
            range.clone(),
            upto,
            &note,
            &result,
        );
        let case = format!("{count} fragments for {range:?}");
        assert_eq!(taken.crcs.len(), taken_of, "{case}");
        assert_eq!(taken.whole, (1 << taken_of) - 1, "{case}");
    }
}

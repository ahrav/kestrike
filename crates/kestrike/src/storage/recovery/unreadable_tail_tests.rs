use super::capture::CaptureEntry;
use super::checkpoint::{CONFIRM_ROUNDS, Reread};
use super::confirm_read_tests::{chain_decode, chunk_torn, feed, removals};
use super::delta::{BlockHole, Record, UNIT_LEN};
use super::delta_replay::{Fetch, Hole, SuffixLoad, replay};
use super::delta_replay_tests::{limits, suffix};
use super::delta_tests::{SESSION, packed, shard, wide};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::storage::record::Crc32c;

type Unit = Box<[u8; UNIT_LEN]>;

type Row<'a> = (&'a str, &'a [Unit], Vec<Suffix>, u64, usize);

fn written() -> (Vec<Unit>, Vec<CaptureEntry>) {
    let inserts: Vec<CaptureEntry> = (0..4).map(|at| wide(at, 4096 * at as u64, 484)).collect();
    let records: Vec<Record> = inserts.iter().cloned().map(Record::Insert).collect();
    let units = packed(5, &records);
    assert_eq!(units.len(), 4, "each insert fills one block");
    (units, inserts)
}

fn replayed(units: &[Unit], ancestry: &[Suffix], fetch: impl Fn(u64) -> Fetch) -> SuffixLoad {
    let layout = Layout {
        units: FIRST_SLOT_UNIT + (1 << 20),
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let reader = (Crc32c::detect(), shard(), SESSION);
    let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
        let held = (lsn.checked_sub(5)).and_then(|at| units.get(at as usize));
        *unit = held.map_or([0; UNIT_LEN], |unit| **unit);
        fetch(lsn)
    };
    replay(reader, (&layout, &limits()), Vec::new(), 5, ancestry, read).unwrap()
}

fn one(lsn: u64, fetch: Fetch) -> impl Fn(u64) -> Fetch {
    move |read| if read == lsn { fetch } else { Fetch::Read }
}

#[test]
fn an_unreadable_block_behind_a_first_hole_holds_in_the_last_suffix() {
    let (units, inserts) = written();
    let mut damaged = units.clone();
    damaged[2][UNIT_LEN / 2] ^= 0xFF;
    for (landed, certified) in [(false, 5), (false, 8), (true, 5), (true, 7)] {
        let what = format!("landed {landed} certified {certified}");
        let (units, hole, applied) = match landed {
            true => (&damaged[..], 7, 2),
            false => (&units[..3], 8, 3),
        };
        let ancestry = [suffix(5, certified, 11)];
        let load = replayed(units, &ancestry, one(hole + 1, Fetch::Unreadable));
        let report = &load.report;
        assert_eq!(
            (
                &report.unread[..],
                &report.tail_unreadable[..],
                report.missed
            ),
            (&[hole + 1][..], &[][..], 1),
            "{what}"
        );
        let [tail] = report.tails[..] else {
            panic!("{what}: one tail: {:?}", report.tails);
        };
        let failed = match landed {
            true => tail.cause == BlockHole::Chunk,
            false => matches!(tail.cause, BlockHole::Header(_)),
        };
        assert!(tail.lsn == hole && failed, "{what}: {tail:?}");
        assert!(report.damage.is_empty(), "{what}");
        assert!(!load.installable(), "{what}");
        assert_eq!(
            load.entries,
            inserts[..applied],
            "{what}: the replay holds no record of the unreadable block"
        );
    }
}

#[test]
fn an_unreadable_block_of_a_suffix_that_a_later_suffix_follows_joins_the_tail() {
    let (units, inserts) = written();
    let (units, inserts) = (&units[..3], &inserts[..3]);
    for (certified, lsn) in [(8, 8), (5, 8), (8, 9)] {
        let followed = [suffix(5, certified, 10), suffix(10, 10, 12)];
        let load = replayed(units, &followed, one(lsn, Fetch::Unreadable));
        let report = &load.report;
        assert_eq!(report.tail_unreadable, [lsn], "{certified} {lsn}");
        assert!(report.unread.is_empty(), "{certified} {lsn}");
        let first: Vec<u64> = report.tails.iter().map(|hole| hole.lsn).collect();
        assert_eq!(
            first,
            [8, 10],
            "{certified} {lsn}: each suffix's first hole"
        );
        assert!(load.installable(), "{certified} {lsn}");
        assert_eq!(load.entries, inserts, "{certified} {lsn}");
    }
    let last = [suffix(5, 8, 10)];
    let load = replayed(units, &last, one(8, Fetch::Unreadable));
    assert_eq!(
        (&load.report.unread[..], &load.report.tail_unreadable[..]),
        (&[8][..], &[][..]),
        "the first hole of the last suffix holds"
    );
    let unread = Hole {
        lsn: 8,
        cause: BlockHole::Unread,
    };
    assert_eq!(load.report.tails, [unread]);
    assert!(!load.installable());
}

#[test]
fn an_unreadable_block_holds_below_the_certified_end_and_before_a_block_that_passed() {
    let (units, _) = written();
    let mut torn = units.clone();
    torn[1][UNIT_LEN / 2] ^= 0xFF;
    let later = suffix(10, 10, 12);
    let rows: [Row<'_>; 7] = [
        (
            "the first hole of the last suffix",
            &units[..3],
            vec![suffix(5, 5, 11)],
            8,
            0,
        ),
        (
            "the first block of the last suffix behind an earlier suffix",
            &units[..2],
            vec![suffix(5, 7, 7), suffix(7, 7, 11)],
            7,
            0,
        ),
        (
            "below the certified end",
            &units[..3],
            vec![suffix(5, 8, 11)],
            6,
            1,
        ),
        (
            "below the certified end behind a failed check",
            &units[..3],
            vec![suffix(5, 11, 11)],
            9,
            1,
        ),
        (
            "behind a failed check and before a block that passed",
            &torn[..],
            vec![suffix(5, 5, 11)],
            7,
            1,
        ),
        (
            "below the certified end of a followed suffix",
            &units[..3],
            vec![suffix(5, 8, 10), later],
            6,
            1,
        ),
        (
            "before a block that passed in a followed suffix",
            &units[..],
            vec![suffix(5, 5, 10), later],
            6,
            1,
        ),
    ];
    for (what, units, ancestry, lsn, damage) in rows {
        let load = replayed(units, &ancestry, one(lsn, Fetch::Unreadable));
        let report = &load.report;
        assert_eq!(
            (&report.unread[..], &report.tail_unreadable[..]),
            (&[lsn][..], &[][..]),
            "{what}"
        );
        assert_eq!(report.damage.len(), damage, "{what}: {:?}", report.damage);
        assert_eq!(report.missed, 1, "{what}");
        assert!(!load.installable(), "{what}");
    }
}

fn zeros() -> Vec<u8> {
    vec![0; UNIT_LEN]
}

fn confirm_holes(decode: &mut super::checkpoint::SlotDecode) {
    let mut rounds = 0;
    while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(true) {
        assert_eq!(count, 1, "each block is its own read");
        feed(decode, lsn, &zeros());
        rounds += 1;
    }
    assert!(rounds <= CONFIRM_ROUNDS, "{rounds}");
}

#[test]
fn the_decode_gives_the_replay_a_marked_block_as_unreadable_and_any_other_failed_read_as_unread() {
    let (entries, units, written) = removals(2);
    let kept = entries[2..].to_vec();
    let followed = [suffix(0, 0, 5), suffix(5, 5, 6)];
    for (suffixes, marked) in [(2, true), (2, false), (1, true)] {
        let what = format!("{suffixes} suffixes, marked {marked}");
        let ancestry = &followed[..suffixes];
        let mut decode = chain_decode(&units, ancestry);
        feed(&mut decode, 0, &written[0][..]);
        feed(&mut decode, 1, &written[1][..]);
        feed(&mut decode, 2, &zeros());
        if marked {
            decode.unreadable(3);
        }
        feed(&mut decode, 3, &[]);
        for lsn in 4..ancestry[suffixes - 1].end {
            feed(&mut decode, lsn, &zeros());
        }
        confirm_holes(&mut decode);
        assert!(decode.done(), "{what}");
        let load = decode.finish().expect("no helper failed");
        let placed = marked && suffixes == 2;
        let (tail, unread): (&[u64], &[u64]) = match placed {
            true => (&[3], &[]),
            false => (&[], &[3]),
        };
        assert_eq!(
            (&load.suffix.tail_unreadable[..], &load.suffix.unread[..]),
            (tail, unread),
            "{what}"
        );
        assert_eq!(load.suffix.missed, 1, "{what}");
        assert_eq!(load.installable(), placed, "{what}");
        if placed {
            let whole = super::checkpoint_tests::whole(load);
            let canonical = super::checkpoint_tests::canonical(kept.clone());
            assert_eq!(whole, super::GuardedLoad::Warm(canonical));
        }
    }
}

#[test]
fn a_block_that_a_completed_read_returned_stays_unread_when_its_second_read_is_unreadable() {
    let (_, units, written) = removals(2);
    let followed = [suffix(0, 0, 5), suffix(5, 5, 6)];
    for first in [zeros(), chunk_torn(&written[1]).to_vec()] {
        let mut decode = chain_decode(&units, &followed);
        feed(&mut decode, 0, &written[0][..]);
        feed(&mut decode, 1, &first);
        for lsn in 2..6 {
            feed(&mut decode, lsn, &zeros());
        }
        let again = Reread::Blocks { lsn: 1, count: 1 };
        assert_eq!(decode.take_reread(true), Some(again));
        decode.unreadable(1);
        feed(&mut decode, 1, &[]);
        confirm_holes(&mut decode);
        assert!(decode.done());
        let load = decode.finish().expect("no helper failed");
        assert_eq!(
            (&load.suffix.unread[..], &load.suffix.tail_unreadable[..]),
            (&[1][..], &[][..])
        );
        assert!(!load.installable());
    }
}

#[test]
fn blocks_marked_unreadable_in_any_order_each_reach_the_replay_as_unreadable() {
    let (_, units, written) = removals(2);
    let followed = [suffix(0, 2, 6), suffix(6, 6, 7)];
    let mut decode = chain_decode(&units, &followed);
    feed(&mut decode, 0, &written[0][..]);
    feed(&mut decode, 1, &written[1][..]);
    for lsn in [5, 3, 4, 2] {
        decode.unreadable(lsn);
        decode.unreadable(lsn);
        feed(&mut decode, lsn, &[]);
    }
    feed(&mut decode, 6, &zeros());
    confirm_holes(&mut decode);
    assert!(decode.done());
    let load = decode.finish().expect("no helper failed");
    assert_eq!(
        (&load.suffix.tail_unreadable[..], &load.suffix.unread[..]),
        (&[2, 3, 4, 5][..], &[][..])
    );
    assert_eq!(load.suffix.missed, 4);
    assert!(load.installable());
}

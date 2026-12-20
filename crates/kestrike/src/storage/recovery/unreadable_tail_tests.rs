use super::capture::CaptureEntry;
use super::checkpoint::{CONFIRM_ROUNDS, Reread};
use super::confirm_read_tests::{chunk_torn, feed, removals, suffix_decode};
use super::delta::{BlockHole, Record, UNIT_LEN};
use super::delta_replay::{Fetch, Hole, SuffixLoad, replay};
use super::delta_replay_tests::limits;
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

fn suffix(start: u64, certified: u64, end: u64) -> Suffix {
    Suffix {
        session: SESSION,
        start,
        certified,
        end,
    }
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
fn an_unreadable_block_behind_a_first_hole_that_failed_its_check_joins_the_tail() {
    let (units, inserts) = written();
    let (units, inserts) = (&units[..3], &inserts[..3]);
    for certified in [5, 8] {
        let ancestry = [suffix(5, certified, 11)];
        let load = replayed(units, &ancestry, one(9, Fetch::Unreadable));
        let report = &load.report;
        assert_eq!(report.tail_unreadable, [9], "certified {certified}");
        assert_eq!(
            (&report.unread[..], report.missed),
            (&[][..], 1),
            "certified {certified}"
        );
        let [tail] = report.tails[..] else {
            panic!("certified {certified}: one tail: {:?}", report.tails);
        };
        assert!(
            tail.lsn == 8 && matches!(tail.cause, BlockHole::Header(_)),
            "certified {certified}: {tail:?}"
        );
        assert!(report.damage.is_empty(), "certified {certified}");
        assert!(load.installable(), "certified {certified}");
        assert_eq!(load.entries, inserts, "certified {certified}");

        let unknown = replayed(units, &ancestry, one(9, Fetch::Unread));
        assert_eq!(
            (
                &unknown.report.unread[..],
                &unknown.report.tail_unreadable[..]
            ),
            (&[9][..], &[][..]),
            "certified {certified}: a read that ended unknown holds"
        );
        assert!(!unknown.installable(), "certified {certified}");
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
    let rows: [Row<'_>; 6] = [
        (
            "the first hole of the last suffix",
            &units[..3],
            vec![suffix(5, 5, 11)],
            8,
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
    while let Some(Reread::Blocks { lsn, count }) = decode.take_reread() {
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
    for marked in [true, false] {
        let mut decode = suffix_decode(&units, (0, 5));
        feed(&mut decode, 0, &written[0][..]);
        feed(&mut decode, 1, &written[1][..]);
        feed(&mut decode, 2, &zeros());
        if marked {
            decode.unreadable(3);
        }
        feed(&mut decode, 3, &[]);
        feed(&mut decode, 4, &zeros());
        confirm_holes(&mut decode);
        assert!(decode.done(), "marked {marked}");
        let load = decode.finish().expect("no helper failed");
        let (tail, unread): (&[u64], &[u64]) = match marked {
            true => (&[3], &[]),
            false => (&[], &[3]),
        };
        assert_eq!(
            (&load.suffix.tail_unreadable[..], &load.suffix.unread[..]),
            (tail, unread),
            "marked {marked}"
        );
        assert_eq!(load.suffix.missed, 1, "marked {marked}");
        assert_eq!(load.installable(), marked, "marked {marked}");
        if marked {
            let whole = super::checkpoint_tests::whole(load);
            let canonical = super::checkpoint_tests::canonical(kept.clone());
            assert_eq!(whole, super::GuardedLoad::Warm(canonical));
        }
    }
}

#[test]
fn a_block_that_a_completed_read_returned_stays_unread_when_its_second_read_is_unreadable() {
    let (_, units, written) = removals(2);
    for first in [zeros(), chunk_torn(&written[1]).to_vec()] {
        let mut decode = suffix_decode(&units, (0, 5));
        feed(&mut decode, 0, &written[0][..]);
        feed(&mut decode, 1, &first);
        for lsn in 2..5 {
            feed(&mut decode, lsn, &zeros());
        }
        let again = Reread::Blocks { lsn: 1, count: 1 };
        assert_eq!(decode.take_reread(), Some(again));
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

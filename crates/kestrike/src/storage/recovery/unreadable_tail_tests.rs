use super::capture::CaptureEntry;
use super::checkpoint::{CONFIRM_ROUNDS, Reread};
use super::confirm_read_tests::{chain_decode, chunk_torn, feed, removals};
use super::delta::{BlockHole, Cause, Record, UNIT_LEN, identity_of};
use super::delta_replay::{Fetch, Hole, SuffixLoad, replay};
use super::delta_replay_tests::{limits, suffix};
use super::delta_tests::{SESSION, block, packed, packed_at, shard, wide};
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
    replayed_over(Vec::new(), units, ancestry, fetch)
}

fn replayed_over(
    base: Vec<CaptureEntry>,
    units: &[Unit],
    ancestry: &[Suffix],
    fetch: impl Fn(u64) -> Fetch,
) -> SuffixLoad {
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
    replay(reader, (&layout, &limits()), base, 5, ancestry, read).unwrap()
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
                &report.followed_unreadable[..],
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
fn an_unreadable_block_of_a_suffix_that_a_later_suffix_follows_is_named_apart_and_holds() {
    let (units, inserts) = written();
    let (units, inserts) = (&units[..3], &inserts[..3]);
    let rows = [
        ("the first hole at the certified end", 8, 8, [8, 10]),
        (
            "behind blocks that passed above the certified end",
            5,
            8,
            [8, 10],
        ),
        ("behind the first hole", 8, 9, [8, 10]),
        (
            "behind a first hole and a block that passed at the certified end",
            7,
            9,
            [8, 10],
        ),
    ];
    for (what, certified, lsn, holes) in rows {
        let followed = [suffix(5, certified, 10), suffix(10, 10, 12)];
        let load = replayed(units, &followed, one(lsn, Fetch::Unreadable));
        let report = &load.report;
        assert_eq!(
            (
                &report.followed_unreadable[..],
                &report.unread[..],
                report.missed
            ),
            (&[lsn][..], &[lsn][..], 1),
            "{what}"
        );
        let first: Vec<u64> = report.tails.iter().map(|hole| hole.lsn).collect();
        assert_eq!(first, holes, "{what}: each suffix's first hole");
        assert!(report.damage.is_empty(), "{what}");
        assert!(!load.installable(), "{what}");
        let read = replayed(units, &followed, |_| Fetch::Read);
        assert!(
            read.report.followed_unreadable.is_empty() && read.installable(),
            "{what}: the same suffixes load once the block reads"
        );
        assert_eq!(read.entries, inserts, "{what}");
    }
    let last = [suffix(5, 8, 10)];
    let load = replayed(units, &last, one(8, Fetch::Unreadable));
    assert_eq!(
        (
            &load.report.unread[..],
            &load.report.followed_unreadable[..]
        ),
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
fn a_block_the_next_tenure_read_as_the_tail_holds_a_later_load_that_cannot_read_it_and_applies_once_read()
 {
    let (kept, old, gone) = (wide(10, 100, 1), wide(11, 101, 1), wide(12, 102, 1));
    let base = vec![kept.clone(), old.clone(), gone.clone()];
    let (first, fill) = (wide(13, 103, 1), wide(14, 104, 1));
    let mut new = wide(11, 105, 1);
    new.allocation += 1;
    let replace = Record::Replace {
        old: identity_of(&old),
        cause: Cause::Evict,
        new: new.clone(),
    };
    let remove = Record::Remove {
        identity: identity_of(&gone),
        cause: Cause::Invalidate,
    };
    let without = vec![kept.clone(), old.clone(), gone.clone(), first.clone()];
    let rows = [
        (
            "an acknowledged fill",
            Record::Insert(fill.clone()),
            vec![kept.clone(), old.clone(), gone.clone(), first.clone(), fill],
            vec![],
        ),
        (
            "an acknowledged REPLACE",
            replace,
            vec![kept.clone(), gone.clone(), first.clone(), new],
            vec![identity_of(&old)],
        ),
        (
            "an acknowledged REMOVE",
            remove,
            vec![kept.clone(), old.clone(), first.clone()],
            vec![identity_of(&gone)],
        ),
    ];
    for (what, record, with, excluded) in rows {
        let mut units = packed(5, &[Record::Insert(first.clone())]);
        units.extend(packed_at(block(6), [(1, &record)]));
        assert_eq!(units.len(), 2, "{what}: one block a record");
        let written = [suffix(5, 6, 10)];
        let misread = replayed_over(base.clone(), &units[..1], &written, |_| Fetch::Read);
        assert!(misread.installable(), "{what}");
        assert_eq!(
            (&misread.entries, misread.report.tails[0].lsn),
            (&without, 6),
            "{what}: the next tenure's load read the block as the tail and served without its record"
        );

        let followed = [suffix(5, 6, 10), suffix(10, 10, 12)];
        let fetch = one(6, Fetch::Unreadable);
        let held = replayed_over(base.clone(), &units, &followed, fetch);
        let report = &held.report;
        assert_eq!(
            (
                &report.followed_unreadable[..],
                &report.unread[..],
                report.missed
            ),
            (&[6][..], &[6][..], 1),
            "{what}"
        );
        assert!(
            !held.installable(),
            "{what}: a load that cannot read the block installs nothing"
        );

        let read = replayed_over(base.clone(), &units, &followed, |_| Fetch::Read);
        assert!(read.installable(), "{what}");
        assert!(read.report.unread.is_empty(), "{what}");
        assert_eq!(
            (&read.entries, &read.report.excluded),
            (&with, &excluded),
            "{what}: the load that reads the block applies its record"
        );
    }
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
            (&report.unread[..], &report.followed_unreadable[..]),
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
    while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(|_, _| true) {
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
        let apart: &[u64] = match marked && suffixes == 2 {
            true => &[3],
            false => &[],
        };
        assert_eq!(
            (
                &load.suffix.followed_unreadable[..],
                &load.suffix.unread[..]
            ),
            (apart, &[3][..]),
            "{what}"
        );
        assert_eq!(load.suffix.missed, 1, "{what}");
        assert!(!load.installable(), "{what}");
    }
    let mut decode = chain_decode(&units, &followed);
    feed(&mut decode, 0, &written[0][..]);
    feed(&mut decode, 1, &written[1][..]);
    for lsn in 2..6 {
        feed(&mut decode, lsn, &zeros());
    }
    confirm_holes(&mut decode);
    let load = decode.finish().expect("no helper failed");
    assert!(load.suffix.unread.is_empty() && load.installable());
    let whole = super::checkpoint_tests::whole(load);
    let canonical = super::checkpoint_tests::canonical(kept);
    assert_eq!(
        whole,
        super::GuardedLoad::Warm(canonical),
        "the same suffixes load once every block reads"
    );
}

#[test]
fn a_block_that_a_completed_read_returned_stays_unread_behind_an_unreadable_second_read_unless_the_third_returns_the_first_s_bytes()
 {
    let (_, units, written) = removals(2);
    let followed = [suffix(0, 0, 5), suffix(5, 5, 6)];
    let torn = chunk_torn(&written[1]).to_vec();
    for (first, third) in [
        (zeros(), torn.clone()),
        (torn.clone(), zeros()),
        (zeros(), zeros()),
        (torn.clone(), torn.clone()),
    ] {
        let returned = first == third;
        let what = format!("the third read returns the first's bytes: {returned}");
        let mut decode = chain_decode(&units, &followed);
        feed(&mut decode, 0, &written[0][..]);
        feed(&mut decode, 1, &first);
        for lsn in 2..6 {
            feed(&mut decode, lsn, &zeros());
        }
        let again = Reread::Blocks { lsn: 1, count: 1 };
        assert_eq!(decode.take_reread(|_, _| true), Some(again));
        decode.unreadable(1);
        feed(&mut decode, 1, &[]);
        let (mut rounds, mut thirds) = (0, 0);
        while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(|_, _| true) {
            assert_eq!(count, 1, "each block is its own read");
            let bytes = if lsn == 1 { third.clone() } else { zeros() };
            thirds += usize::from(lsn == 1);
            feed(&mut decode, lsn, &bytes);
            rounds += 1;
        }
        assert!(rounds <= CONFIRM_ROUNDS, "{what}: {rounds}");
        assert_eq!(thirds, 1, "{what}: the load reads block 1 a third time");
        assert!(decode.done(), "{what}");
        let load = decode.finish().expect("no helper failed");
        let unread: &[u64] = if returned { &[] } else { &[1] };
        assert_eq!(
            (
                &load.suffix.unread[..],
                &load.suffix.followed_unreadable[..]
            ),
            (unread, &[][..]),
            "{what}"
        );
        let tail = load.suffix.tails.iter().any(|hole| hole.lsn == 1);
        assert!(
            tail,
            "{what}: block 1 is the first hole of its suffix and its class is the tail"
        );
        assert_eq!(load.installable(), returned, "{what}");
    }
}

#[test]
fn a_unit_absent_from_the_first_issue_gives_a_third_read_no_bytes_to_agree_with() {
    let (_, units, written) = removals(2);
    let ancestry = [suffix(0, 0, 2)];
    let (torn, later) = (chunk_torn(&written[0]), chunk_torn(&written[1]));
    let read = Reread::Blocks { lsn: 0, count: 2 };
    for (absent, unread) in [(0b10, &[1][..]), (0, &[][..])] {
        let what = format!("absent mask {absent:#b} in the first issue");
        let mut decode = chain_decode(&units, &ancestry);
        let issues = [
            ([&torn[..], &zeros()[..]].concat(), absent),
            ([&torn[..], &later[..]].concat(), 0),
            ([&torn[..], &zeros()[..]].concat(), 0),
        ];
        for (at, (bytes, absent)) in issues.into_iter().enumerate() {
            if at > 0 {
                assert_eq!(
                    decode.take_reread(|_, _| true),
                    Some(read),
                    "{what}: issue {at}"
                );
            }
            decode.blocks_absent(0, 2, bytes, absent);
            super::checkpoint_tests::settle(&mut decode, None);
        }
        assert_eq!(
            decode.take_reread(|_, _| true),
            None,
            "{what}: three issues settle"
        );
        assert!(decode.done(), "{what}");
        let load = decode.finish().expect("no helper failed");
        assert_eq!(&load.suffix.unread[..], unread, "{what}");
        assert_eq!(load.installable(), unread.is_empty(), "{what}");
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
        (
            &load.suffix.followed_unreadable[..],
            &load.suffix.unread[..]
        ),
        (&[2, 3, 4, 5][..], &[2, 3, 4, 5][..])
    );
    assert_eq!(load.suffix.missed, 4);
    assert!(!load.installable());
}

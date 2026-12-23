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
fn a_block_that_a_completed_read_returned_stays_unread_behind_an_unreadable_second_read() {
    let (_, units, written) = removals(2);
    let followed = [suffix(0, 0, 5), suffix(5, 5, 6)];
    let torn = chunk_torn(&written[1]).to_vec();
    for (what, first) in [("unwritten", zeros()), ("torn", torn)] {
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
            thirds += usize::from(lsn == 1);
            feed(&mut decode, lsn, &zeros());
            rounds += 1;
        }
        assert!(rounds <= CONFIRM_ROUNDS, "{what}: {rounds}");
        assert_eq!(thirds, 0, "{what}: block 1 is unread with no third read");
        assert!(decode.done(), "{what}");
        let load = decode.finish().expect("no helper failed");
        assert_eq!(
            (
                &load.suffix.unread[..],
                &load.suffix.followed_unreadable[..]
            ),
            (&[1][..], &[][..]),
            "{what}: a completed read returned block 1"
        );
        let tail = load.suffix.tails.iter().any(|hole| hole.lsn == 1);
        assert!(
            tail,
            "{what}: block 1 is the first hole of its suffix and its class is the tail"
        );
        assert!(!load.installable(), "{what}");
    }
}

#[test]
fn a_unit_absent_from_the_first_issue_leaves_its_block_unread_with_no_third_read() {
    let (_, units, written) = removals(2);
    let ancestry = [suffix(0, 0, 2)];
    let (torn, later) = (chunk_torn(&written[0]), chunk_torn(&written[1]));
    let read = Reread::Blocks { lsn: 0, count: 2 };
    for (absent, unread, count) in [(0b10, &[1][..], 2), (0, &[][..], 3)] {
        let what = format!("absent mask {absent:#b} in the first issue");
        let mut decode = chain_decode(&units, &ancestry);
        let issues = [
            ([&torn[..], &zeros()[..]].concat(), absent),
            ([&torn[..], &later[..]].concat(), 0),
            ([&torn[..], &zeros()[..]].concat(), 0),
        ];
        for (at, (bytes, absent)) in issues.into_iter().take(count).enumerate() {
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
            "{what}: {count} issues settle"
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

mod absent_images {
    use crate::failover::serving::State;
    use crate::host::fallback::{Account, Verdict, decide};
    use crate::storage::MetadataOutcome;
    use crate::storage::recovery::checkpoint::{Reread, SlotLoad};
    use crate::storage::recovery::checkpoint_tests::{canonical, loaded, settle};
    use crate::storage::recovery::confirm_read_tests::{Unit, chunk_torn, suffix_decode, torn_at};
    use crate::storage::recovery::confirm_rule_tests::{ANOTHER, removal, small};
    use crate::storage::recovery::delta::{BlockHole, UNIT_LEN};
    use crate::storage::recovery::delta_replay::Hole;
    use crate::storage::recovery::{CaptureEntry, LoadCause, LoadRefusal};

    fn fallback(load: &SlotLoad, cause: Option<LoadCause>) -> Verdict {
        decide(&Account {
            outcome: MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
            cause,
            unread_units: 0,
            unread_blocks: load.suffix.missed,
            authority: State::Serving,
            identity: true,
            covered: true,
            cold_root: true,
        })
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Seen {
        Right,
        Torn,
        TornElsewhere,
        Another,
        Absent,
    }

    const ALL: [Seen; 5] = [
        Seen::Right,
        Seen::Torn,
        Seen::TornElsewhere,
        Seen::Another,
        Seen::Absent,
    ];

    impl Seen {
        fn sealed(self) -> bool {
            matches!(self, Self::Right | Self::Another)
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Ruled {
        Loads(Seen),
        Classed,
        Unread,
        Further,
        Behind,
    }

    fn ruled(images: &[Seen], left: bool) -> Ruled {
        let (&latest, earlier) = images.split_last().expect("one issue at least");
        let pairs = || {
            (0..images.len())
                .flat_map(|a| (a + 1..images.len()).map(move |b| (images[a], images[b])))
        };
        let further = if left { Ruled::Further } else { Ruled::Unread };
        if images.contains(&Seen::Absent)
            || pairs().any(|(a, b)| a.sealed() && b.sealed() && a != b)
        {
            Ruled::Unread
        } else if latest.sealed() {
            match earlier.is_empty() || earlier.contains(&latest) {
                true => Ruled::Loads(latest),
                false => further,
            }
        } else if earlier.iter().any(|image| image.sealed()) {
            further
        } else if earlier.contains(&latest) {
            Ruled::Classed
        } else {
            further
        }
    }

    struct Expected {
        issues: usize,
        unread: Vec<u64>,
        damage: Vec<Hole>,
        tails: Vec<Hole>,
        loaded: Vec<Option<Seen>>,
    }

    fn expected(order: &[Vec<Seen>], certified: u64) -> Expected {
        let blocks = order[0].len();
        let seen = |issues: usize, at: usize| -> Vec<Seen> {
            order[..issues].iter().map(|issue| issue[at]).collect()
        };
        let first = order[0].iter().find(|image| !image.sealed());
        let returned = first.is_some_and(|image| *image != Seen::Absent);
        let further = (0..blocks).any(|at| ruled(&seen(2, at), true) == Ruled::Further);
        let issues = match (returned, further) {
            (false, _) => 1,
            (true, false) => 2,
            (true, true) => 3,
        };
        let settled: Vec<Ruled> = (0..blocks)
            .map(|at| match (issues, order[0][at]) {
                (1, Seen::Absent) => Ruled::Unread,
                (1, image) if image.sealed() => Ruled::Loads(image),
                (1, _) => Ruled::Behind,
                _ => ruled(&seen(issues, at), issues < 3),
            })
            .collect();
        let loads = |ruled: &Ruled| matches!(ruled, Ruled::Loads(_));
        let hole = settled.iter().position(|ruled| !loads(ruled)).map(|at| {
            let cause = match settled[at] {
                Ruled::Unread => BlockHole::Unread,
                _ => BlockHole::Chunk,
            };
            let damaged = (at as u64) < certified || settled[at + 1..].iter().any(loads);
            let lsn = at as u64;
            (Hole { lsn, cause }, damaged)
        });
        let unread = (0..blocks).filter(|&at| settled[at] == Ruled::Unread);
        let (damage, tails): (Vec<_>, Vec<_>) = hole.into_iter().partition(|hole| hole.1);
        Expected {
            issues,
            unread: unread.map(|at| at as u64).collect(),
            damage: damage.into_iter().map(|hole| hole.0).collect(),
            tails: tails.into_iter().map(|hole| hole.0).collect(),
            loaded: (settled.iter())
                .map(|ruled| match ruled {
                    Ruled::Loads(image) => Some(*image),
                    _ => None,
                })
                .collect(),
        }
    }

    fn bank(entries: &[CaptureEntry], blocks: u64) -> Vec<[Unit; 4]> {
        let images = |lsn: u64| {
            let right = removal(entries, lsn, lsn, lsn as usize);
            let another = removal(entries, lsn, lsn, ANOTHER + lsn as usize);
            let (torn, elsewhere) = (chunk_torn(&right), torn_at(&right, UNIT_LEN - 2));
            [right, torn, elsewhere, another]
        };
        (0..blocks).map(images).collect()
    }

    fn issue_of(bank: &[[Unit; 4]], issue: &[Seen]) -> (Vec<u8>, u64) {
        let (mut bytes, mut absent) = (Vec::new(), 0);
        for (at, (image, bank)) in issue.iter().zip(bank).enumerate() {
            match image {
                Seen::Absent => {
                    absent |= 1 << at;
                    bytes.extend_from_slice(&[0; UNIT_LEN]);
                }
                image => bytes.extend_from_slice(&bank[*image as usize][..]),
            }
        }
        (bytes, absent)
    }

    fn run(
        units: &[Unit],
        bank: &[[Unit; 4]],
        order: &[Vec<Seen>],
        certified: u64,
    ) -> Result<(SlotLoad, usize), String> {
        let blocks = bank.len() as u64;
        let whole = Reread::Blocks {
            lsn: 0,
            count: blocks,
        };
        let mut decode = suffix_decode(units, (certified, blocks));
        let mut issues = 0;
        loop {
            let (bytes, absent) = issue_of(bank, &order[issues]);
            decode.blocks_absent(0, blocks, bytes, absent);
            settle(&mut decode, None);
            issues += 1;
            match decode.take_reread(|_, _| true) {
                None => break,
                Some(again) if again == whole && issues < order.len() => {}
                Some(again) => return Err(format!("issue {issues} asks {again:?} again")),
            }
        }
        if !decode.done() {
            return Err(format!("the decode is not done after {issues} issues"));
        }
        let load = decode.finish().ok_or("a helper failed")?;
        Ok((load, issues))
    }

    fn held(
        (entries, units, bank): (&[CaptureEntry], &[Unit], &[[Unit; 4]]),
        order: &[Vec<Seen>],
        certified: u64,
    ) -> Result<(), String> {
        let want = expected(order, certified);
        let (load, issued) = run(units, bank, order, certified)?;
        let report = &load.suffix;
        let fault = |what: String| Err::<(), String>(what);
        if issued != want.issues {
            fault(format!("{issued} issues, the rule gives {}", want.issues))?;
        }
        if (&report.unread, report.missed) != (&want.unread, want.unread.len() as u64) {
            let (unread, missed) = (&report.unread, report.missed);
            fault(format!(
                "unread {unread:?}, missed {missed}, the rule gives {:?}",
                want.unread
            ))?;
        }
        if (&report.damage, &report.tails) != (&want.damage, &want.tails) {
            let (damage, tails) = (&report.damage, &report.tails);
            let (rule, tail) = (&want.damage, &want.tails);
            fault(format!(
                "damage {damage:?} tails {tails:?}, the rule gives {rule:?} {tail:?}"
            ))?;
        }
        let gone = (want.loaded.iter().enumerate()).filter_map(|(at, image)| match image {
            Some(Seen::Right) => Some(at),
            Some(_) => Some(ANOTHER + at),
            None => None,
        });
        let gone: Vec<usize> = gone.collect();
        let kept = entries
            .iter()
            .enumerate()
            .filter(|(at, _)| !gone.contains(at));
        let kept: Vec<CaptureEntry> = kept.map(|(_, entry)| entry.clone()).collect();
        let found = loaded(load.load());
        if found != canonical(kept) {
            fault("the loaded entries differ from the rule's".to_string())?;
        }
        let latest = &order[issued - 1];
        for at in 0..bank.len() {
            let seen = |image: Seen| order[..issued].iter().any(|issue| issue[at] == image);
            let classed = (report.damage.iter().chain(&report.tails))
                .any(|hole| hole.lsn == at as u64 && hole.cause != BlockHole::Unread);
            if classed && (seen(Seen::Right) || seen(Seen::Another) || latest[at] == Seen::Absent) {
                fault(format!("block {at} takes a class"))?;
            }
            if seen(Seen::Right) && found.contains(&entries[at]) && report.unread.is_empty() {
                fault(format!("block {at} loses its removal"))?;
            }
        }
        if fallback(&load, report.damage_cause()) == Verdict::Drop && !report.unread.is_empty() {
            fault("the fallback drops a load with an unread block".to_string())?;
        }
        Ok(())
    }

    fn against_the_rule(blocks: usize) -> (usize, Vec<String>) {
        let (entries, units) = small();
        let bank = bank(&entries, blocks as u64);
        let mut issues: Vec<Vec<Seen>> = vec![Vec::new()];
        for _ in 0..blocks {
            let longer = issues.iter().flat_map(|issue| {
                ALL.iter()
                    .map(move |image| [&issue[..], &[*image]].concat())
            });
            issues = longer.collect();
        }
        let (mut rows, mut wrong) = (0, Vec::new());
        for first in &issues {
            for second in &issues {
                for third in &issues {
                    let order = [first.clone(), second.clone(), third.clone()];
                    for certified in 0..=blocks as u64 {
                        rows += 1;
                        let read = (&entries[..], &units[..], &bank[..]);
                        if let Err(fault) = held(read, &order, certified) {
                            wrong.push(format!("{order:?}, certified {certified}: {fault}"));
                        }
                    }
                }
            }
        }
        (rows, wrong)
    }

    #[test]
    fn every_order_of_three_issues_of_a_read_of_two_blocks_with_an_absent_image_ends_as_the_rule_s_words_give()
     {
        let (rows, wrong) = against_the_rule(2);
        assert_eq!(rows, 15_625 * 3);
        let first: Vec<&String> = wrong.iter().take(5).collect();
        assert!(
            wrong.is_empty(),
            "{} of {rows} rows differ from the rule, the first: {first:#?}",
            wrong.len()
        );
    }

    #[test]
    fn a_block_absent_on_one_issue_and_opened_on_another_is_unread_and_holds_in_either_order() {
        use Seen::{Absent, Right, Torn};
        let (entries, units) = small();
        let bank = bank(&entries, 2);
        let orders = [
            [vec![Torn, Absent], vec![Torn, Right]],
            [vec![Torn, Right], vec![Torn, Absent]],
        ];
        for certified in 0..=2 {
            for (at, order) in orders.iter().enumerate() {
                let what = format!("order {at}, certified {certified}");
                let (load, issues) = run(&units, &bank, order, certified).unwrap();
                assert_eq!(issues, 2, "{what}: the block asks for no third issue");
                assert_eq!(load.suffix.unread, [1], "{what}");
                assert!(!load.installable(), "{what}");
                let verdict = fallback(&load, load.suffix.damage_cause());
                assert!(matches!(verdict, Verdict::Hold(_)), "{what}: {verdict:?}");
            }
            let both = [vec![Torn, Right], vec![Torn, Right]];
            let (load, issues) = run(&units, &bank, &both, certified).unwrap();
            assert_eq!(issues, 2, "certified {certified}, control");
            assert_eq!(load.suffix.unread, Vec::<u64>::new(), "control");
            let found = loaded(load.load());
            assert!(
                !found.contains(&entries[1]),
                "certified {certified}, control: two issues that return the block apply its removal"
            );
        }
    }

    #[test]
    fn a_unit_missing_from_a_window_s_first_read_stays_unread_when_the_second_read_returns_it_whole()
     {
        use crate::failover::records::UNIT_ENTRIES;
        use crate::storage::record::Crc32c;
        use crate::storage::recovery::checkpoint::{UnitDamage, encode};
        use crate::storage::recovery::checkpoint_tests::{
            checkpoint, damaged, entries, no_suffix, outside, whole,
        };
        use crate::storage::recovery::confirm_read_tests::{chunk_torn, decode_over, land};
        use crate::storage::recovery::{GuardedLoad, LoadRefusal};
        let entries = entries(100);
        let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
        assert!(units.len() >= 4, "a slot of several data units");
        assert!(
            entries.len() > 2 * UNIT_ENTRIES as usize,
            "unit 2 holds rows"
        );
        let read = |absent: u64| {
            let mut decode = decode_over(units.len(), no_suffix(), &[]);
            let torn = chunk_torn(&units[1]);
            let first = [&units[0][..], &torn[..], &[0; UNIT_LEN][..]].concat();
            let job = decode.window_absent(0, 3, first, absent);
            settle(&mut decode, Some(job));
            land(&mut decode, 3, &units[3..]);
            let again = Reread::Units { first: 0, count: 3 };
            assert_eq!(decode.take_reread(|_, _| true), Some(again));
            land(&mut decode, 0, &units[..3]);
            assert_eq!(decode.take_reread(|_, _| true), None);
            assert!(decode.done());
            decode.finish().expect("no helper failed")
        };
        let slot = read(0b100);
        assert!(!slot.installable());
        let (damage, load) = damaged(slot);
        assert_eq!(damage.alarm(), LoadRefusal::Unreadable);
        assert_eq!(damage.first, UnitDamage::Unread { unit: 2 });
        assert_eq!(
            (&damage.failed[..], &damage.unread[..]),
            (&[][..], &[2][..])
        );
        assert_eq!(load, GuardedLoad::Warm(canonical(outside(&entries, 2))));

        let control = read(0);
        assert_eq!(
            control.reread_units, 2,
            "control: unit 2's zeros fail its check"
        );
        assert_eq!(
            whole(control),
            GuardedLoad::Warm(canonical(entries.clone()))
        );
    }

    #[test]
    fn a_marked_block_that_no_issue_returned_is_named_apart_and_one_an_issue_returned_is_not() {
        use crate::storage::recovery::confirm_read_tests::{chain_decode, chunk_torn, removals};
        use crate::storage::recovery::delta_replay_tests::suffix;
        let (_, units, written) = removals(2);
        let ancestry = [suffix(0, 0, 2), suffix(2, 2, 3)];
        let torn = [
            chunk_torn(&written[0]),
            crate::storage::recovery::confirm_read_tests::torn_at(&written[0], UNIT_LEN - 2),
        ];
        let returned = |at: usize| [&torn[at % 2][..], &written[1][..]].concat();
        let missing = |at: usize| [&torn[at % 2][..], &[0; UNIT_LEN][..]].concat();
        for (what, once) in [("missing in every issue", None), ("returned once", Some(1))] {
            let mut decode = chain_decode(&units, &ancestry);
            let issue = |decode: &mut super::super::checkpoint::SlotDecode, at: usize| {
                match once == Some(at) {
                    true => decode.blocks_absent(0, 2, returned(at), 0),
                    false => {
                        decode.blocks_absent(0, 2, missing(at), 0b10);
                        decode.unreadable(1);
                    }
                }
                settle(decode, None);
            };
            issue(&mut decode, 0);
            decode.blocks(2, 1, vec![0; UNIT_LEN]);
            settle(&mut decode, None);
            let mut issues = 1;
            while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(|_, _| true) {
                match (lsn, count) {
                    (0, 2) => {
                        issue(&mut decode, issues);
                        issues += 1;
                    }
                    (2, 1) => {
                        decode.blocks(2, 1, vec![0; UNIT_LEN]);
                        settle(&mut decode, None);
                    }
                    read => panic!("{what}: a reread of {read:?}"),
                }
            }
            assert_eq!(issues, 3, "{what}: the neighbour asks for three issues");
            assert!(decode.done(), "{what}");
            let load = decode.finish().expect("no helper failed");
            let apart: &[u64] = if once.is_some() { &[] } else { &[1] };
            assert_eq!(
                (
                    &load.suffix.followed_unreadable[..],
                    &load.suffix.unread[..]
                ),
                (apart, &[1][..]),
                "{what}"
            );
            let tails: Vec<u64> = load.suffix.tails.iter().map(|hole| hole.lsn).collect();
            assert_eq!(
                tails,
                [0, 2],
                "{what}: each suffix's first hole is its tail"
            );
            assert!(!load.installable(), "{what}");
            let verdict = fallback(&load, load.suffix.damage_cause());
            assert!(matches!(verdict, Verdict::Hold(_)), "{what}: {verdict:?}");
        }
    }
}

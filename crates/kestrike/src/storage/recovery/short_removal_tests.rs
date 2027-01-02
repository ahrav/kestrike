use super::capture::CaptureEntry;
use super::delta::{
    Block, BlockHole, Cause, KINDS_READ, PART_HEADER, Packer, Record, Removed, UNIT_LEN,
    identity_of, restate, room_under, seal_under,
};
use super::delta_replay::{Fate, Hole, Seek};
use super::delta_replay_oracle::{Report, alike};
use super::delta_replay_tests::limits;
use super::delta_tests::{
    SESSION, TAIL_UNIT, move_body, placed, placed_body, push, remove, shard, short_body, wide,
};
use super::load_guard::LoadLimits;
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;
use crate::storage::tail_page::{ReadPlaces, TailPlace};

type Body = (u8, Vec<u8>);
type Unit = Box<[u8; UNIT_LEN]>;

const FORMS: [BlockWrite; 2] = [BlockWrite::Atomic, BlockWrite::Sealed];

fn earlier(entry: CaptureEntry) -> CaptureEntry {
    CaptureEntry {
        session: SESSION - 2,
        ..entry
    }
}

fn short(old: &CaptureEntry) -> Body {
    short_body(old, Cause::Evict, SESSION, None)
}

fn insert(new: &CaptureEntry) -> Body {
    Record::Insert(new.clone()).body().unwrap()
}

fn long(old: &CaptureEntry) -> Body {
    remove(old, Cause::Evict).body().unwrap()
}

/// `sealed` returns one block for each payload, at consecutive LSNs from `first`. Each payload comes with its block's
/// distance from the first block of its command.
fn sealed(
    write: BlockWrite,
    (session, first): (u64, u64),
    payloads: impl IntoIterator<Item = (u64, Vec<u8>)>,
) -> Vec<Unit> {
    let seal = |(lsn, (distance, mut payload)): (u64, (u64, Vec<u8>))| {
        restate(&mut payload, distance);
        let block = Block {
            shard: shard(),
            session,
            lsn,
        };
        let mut unit = Box::new([0; UNIT_LEN]);
        seal_under(Crc32c::detect(), write, block, &payload, &mut unit);
        unit
    };
    (first..).zip(payloads).map(seal).collect()
}

fn blocks(write: BlockWrite, commands: &[(u64, &[Body])]) -> Vec<Unit> {
    tenure(write, (SESSION, 0), commands)
}

fn tenure(write: BlockWrite, from: (u64, u64), commands: &[(u64, &[Body])]) -> Vec<Unit> {
    let (mut packer, mut seq) = (Packer::under(write), 0);
    for (_, records) in commands {
        for (kind, body) in *records {
            push(&mut packer, seq, (*kind, body));
            seq += 1;
        }
        packer.seal();
    }
    let distances = commands.iter().map(|command| command.0);
    assert_eq!(packer.sealed.len(), commands.len(), "a block each");
    sealed(write, from, distances.zip(packer.sealed.drain(..)))
}

struct Read {
    standing: Vec<CaptureEntry>,
    report: Report,
}

fn read(
    write: BlockWrite,
    units: &[Option<Unit>],
    certified: u64,
    base: &[CaptureEntry],
    places: Option<&ReadPlaces>,
) -> Read {
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified,
        end: units.len() as u64,
    };
    read_chain(write, units, &[suffix], base, places)
}

fn read_chain(
    write: BlockWrite,
    units: &[Option<Unit>],
    chain: &[Suffix],
    base: &[CaptureEntry],
    places: Option<&ReadPlaces>,
) -> Read {
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 64,
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let tails = places.is_some();
    let limits = LoadLimits { tails, ..limits() };
    let arrived = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
        *unit = units[lsn as usize]
            .as_ref()
            .map_or([0; UNIT_LEN], |held| **held);
        true
    };
    let reader = (Crc32c::detect(), shard(), SESSION);
    let bounds = (&layout, &limits, places);
    let (live, report, patch, _) = alike(write, reader, bounds, 0, chain, arrived).unwrap();
    let mut seek = Seek::default();
    let kept = |entry: &&CaptureEntry| {
        patch.fate(&mut seek, &identity_of(entry), &entry.extents) == Fate::Kept
    };
    let kept: Vec<CaptureEntry> = base.iter().filter(kept).cloned().collect();
    Read {
        standing: [kept, live].concat(),
        report,
    }
}

fn whole(write: BlockWrite, records: &[Body], base: &[CaptureEntry]) -> Read {
    let units: Vec<_> = blocks(write, &[(0, records)])
        .into_iter()
        .map(Some)
        .collect();
    let read = read(write, &units, 1, base, None);
    assert!(read.report.installable(), "{:?}", read.report);
    read
}

#[test]
fn a_short_removal_takes_out_the_entry_of_its_allocation_and_session_wherever_that_entry_stands() {
    let (x, y) = (earlier(wide(0, 0, 1)), earlier(wide(1, 8, 1)));
    let a = wide(2, 16, 1);
    let next = CaptureEntry {
        allocation: x.allocation + 1,
        ..wide(0, 24, 1)
    };
    let other = CaptureEntry {
        key: wide(9, 0, 1).key,
        ..x.clone()
    };
    let twin = CaptureEntry {
        session: SESSION,
        ..x.clone()
    };
    let replace = |old: &CaptureEntry, new: &CaptureEntry| {
        short_body(old, Cause::Evict, SESSION, Some((new, None)))
    };
    let (base, both) = ([x.clone(), y.clone()], vec![&x, &y]);
    for write in FORMS {
        for (what, records, expected) in [
            (
                "an entry of the checkpoint alone",
                vec![short(&x)],
                vec![&y],
            ),
            (
                "one the log brought",
                vec![insert(&a), short(&a)],
                both.clone(),
            ),
            ("one that stands in neither", vec![short(&a)], both.clone()),
            (
                "the entry of another session",
                vec![short(&twin)],
                both.clone(),
            ),
            (
                "its slot's next incarnation comes behind it",
                vec![short(&x), insert(&next)],
                vec![&y, &next],
            ),
            (
                "the next incarnation comes in the same record",
                vec![replace(&x, &next)],
                vec![&y, &next],
            ),
            (
                "the next incarnation, removed in its turn",
                vec![replace(&x, &next), short(&next)],
                vec![&y],
            ),
            ("named twice", vec![short(&x), short(&x)], vec![&y]),
            ("behind a long one", vec![long(&x), short(&x)], vec![&y]),
            ("ahead of a long one", vec![short(&x), long(&x)], vec![&y]),
            (
                "behind a long one of another key",
                vec![long(&other), short(&x)],
                vec![&y],
            ),
            (
                "ahead of the insert that it names",
                vec![short(&a), insert(&a)],
                both.clone(),
            ),
        ] {
            let read = whole(write, &records, &base);
            let expected: Vec<_> = expected.into_iter().cloned().collect();
            assert_eq!(read.standing, expected, "{write:?}: {what}");
        }
        let read = whole(write, &[short(&twin)], &base);
        let named = Removed {
            name: (x.allocation, SESSION),
            rest: None,
        };
        assert_eq!(read.report.short, [named], "{write:?}: named, not taken");
    }
}

#[test]
fn a_short_removal_in_a_later_tenure_s_log_takes_an_entry_of_the_session_it_states_alone() {
    let first = earlier(wide(2, 16, 1));
    let own = CaptureEntry {
        session: SESSION,
        ..first.clone()
    };
    for write in FORMS {
        for (what, record, left) in [
            ("the block's own session", short(&own), true),
            ("the entry's session, stated", short(&first), false),
        ] {
            let mut units = tenure(write, (SESSION - 2, 0), &[(0, &[insert(&first)])]);
            units.extend(tenure(write, (SESSION, 1), &[(0, &[record])]));
            let units: Vec<_> = units.into_iter().map(Some).collect();
            let chain = [(SESSION - 2, 0), (SESSION, 1)].map(|(session, start)| Suffix {
                session,
                start,
                certified: start + 1,
                end: start + 1,
            });
            let read = read_chain(write, &units, &chain, &[], None);
            let report = &read.report;
            assert!(report.installable(), "{write:?}: {what}: {report:?}");
            assert_eq!(read.standing.len(), usize::from(left), "{write:?}: {what}");
        }
    }
}

#[test]
fn a_reader_of_the_kinds_up_to_a_move_takes_a_block_with_a_short_removal_for_damage() {
    let (x, a) = (earlier(wide(0, 0, 1)), wide(2, 16, 1));
    let replace = short_body(&x, Cause::Evict, SESSION, Some((&a, None)));
    for write in FORMS {
        for record in [short(&x), replace.clone()] {
            let records = [insert(&wide(5, 40, 1)), record];
            let units: Vec<_> = blocks(write, &[(0, &records)])
                .into_iter()
                .map(Some)
                .collect();
            KINDS_READ.with(|kinds| kinds.set(6));
            let read = read(write, &units, 0, std::slice::from_ref(&x), None);
            KINDS_READ.with(|kinds| kinds.set(8));
            let hole = Hole {
                lsn: 0,
                cause: BlockHole::Content,
            };
            assert_eq!(read.report.damage, [hole], "{write:?}");
            assert!(!read.report.installable(), "{write:?}");
            assert_eq!(read.standing, std::slice::from_ref(&x), "{write:?}");
        }
    }
}

#[test]
fn a_removal_of_the_highest_allocation_that_stands_alone_in_its_log_takes_nothing() {
    let x = earlier(wide(0, 0, 1));
    let highest = CaptureEntry {
        allocation: u64::MAX,
        ..x.clone()
    };
    for write in FORMS {
        for (what, records) in [
            ("a long one", vec![long(&highest)]),
            ("a short one", vec![short(&highest)]),
            ("one of each form", vec![long(&highest), short(&highest)]),
        ] {
            let read = whole(write, &records, std::slice::from_ref(&x));
            assert_eq!(read.standing, std::slice::from_ref(&x), "{write:?}: {what}");
            let named = read.report.excluded.len() + read.report.short.len();
            assert_eq!(named, records.len(), "{write:?}: {what}");
        }
    }
}

#[test]
fn a_long_removal_whose_key_or_version_is_not_the_entry_s_removes_nothing() {
    let (x, a) = (earlier(wide(0, 0, 1)), wide(2, 16, 1));
    let of = |entry: &CaptureEntry, edit: fn(&mut CaptureEntry)| {
        let mut entry = entry.clone();
        edit(&mut entry);
        long(&entry)
    };
    for write in FORMS {
        for edit in [
            (|entry| entry.key[31] ^= 1) as fn(&mut CaptureEntry),
            |entry| entry.version += 1,
        ] {
            let records = [of(&x, edit), insert(&a), of(&a, edit)];
            let read = whole(write, &records, std::slice::from_ref(&x));
            assert_eq!(read.standing, [x.clone(), a.clone()], "{write:?}");
            let records = [&records[..], &[short(&x), short(&a)]].concat();
            let read = whole(write, &records, std::slice::from_ref(&x));
            assert_eq!(read.standing, [], "{write:?}: the short form of both");
        }
    }
}

#[test]
fn a_short_removal_behind_a_move_takes_the_member_out_with_its_move() {
    let member = placed(3, 24);
    let twin = CaptureEntry {
        version: member.version + 1,
        ..member.clone()
    };
    let shift = |entry: &CaptureEntry, to| (6, move_body(entry, TAIL_UNIT, to));
    let brought = (4, placed_body(&member, TAIL_UNIT));
    let (first, second) = (TAIL_UNIT + 1, TAIL_UNIT + 2);
    let gone = short(&member);
    for write in FORMS {
        for (what, base, records) in [
            (
                "a member of the checkpoint",
                1,
                vec![shift(&member, first), gone.clone()],
            ),
            (
                "one moved again behind it",
                1,
                vec![shift(&member, first), gone.clone(), shift(&member, second)],
            ),
            (
                "one moved behind it alone",
                1,
                vec![gone.clone(), shift(&member, first)],
            ),
            (
                "one whose move names another version",
                1,
                vec![shift(&twin, first), gone.clone()],
            ),
            (
                "a member that the log brought",
                0,
                vec![brought.clone(), shift(&member, first), gone.clone()],
            ),
        ] {
            let places = ReadPlaces::new(limits().slot_count);
            places.row(member.allocation, TailPlace::new(TAIL_UNIT).unwrap());
            let units: Vec<_> = blocks(write, &[(0, &records)])
                .into_iter()
                .map(Some)
                .collect();
            let base = &std::slice::from_ref(&member)[..base];
            let read = read(write, &units, 1, base, Some(&places));
            assert!(read.report.installable(), "{write:?}: {what}");
            assert_eq!(read.standing, [], "{write:?}: {what}");
            let unit = places.of(&identity_of(&member)).map(TailPlace::unit);
            assert_eq!(unit, Some(TAIL_UNIT), "{write:?}: {what}: no move is left");
        }
    }
}

#[test]
fn a_short_replace_brings_its_member_with_the_place_that_the_record_states() {
    let (x, member) = (earlier(wide(0, 0, 1)), placed(3, 24));
    for write in FORMS {
        for place in [None, Some(TAIL_UNIT)] {
            let places = ReadPlaces::new(limits().slot_count);
            let new = match place {
                Some(_) => &member,
                None => &wide(3, 24, 1),
            };
            let records = [short_body(&x, Cause::Evict, SESSION, Some((new, place)))];
            let units: Vec<_> = blocks(write, &[(0, &records)])
                .into_iter()
                .map(Some)
                .collect();
            let read = read(write, &units, 1, std::slice::from_ref(&x), Some(&places));
            assert_eq!(read.standing, std::slice::from_ref(new), "{write:?}");
            let unit = places.of(&identity_of(new)).map(TailPlace::unit);
            assert_eq!(unit, place, "{write:?}");
        }
    }
}

#[test]
fn a_short_removal_behind_a_hole_applies_where_the_hole_is_damage_and_waits_where_it_can_be_the_tail()
 {
    let (x, y) = (earlier(wide(0, 0, 1)), wide(1, 8, 1));
    let base = [x.clone(), y.clone()];
    let [a, b, c] = [2, 3, 4].map(|slot| wide(slot, 8 * slot as u64, 1));
    let lsns = |holes: &[Hole]| holes.iter().map(|hole| hole.lsn).collect::<Vec<_>>();
    for write in FORMS {
        for (what, certified, last, damage) in [
            ("damage below the certified end", 4, 3, true),
            ("the tail of one command", 1, 3, false),
            ("damage that the last block's command shows", 1, 0, true),
        ] {
            let mut units: Vec<_> = blocks(
                write,
                &[
                    (0, &[insert(&a)]),
                    (1, &[insert(&b)]),
                    (2, &[short(&x), short(&y), insert(&c)]),
                    (last, &[short(&a)]),
                ],
            )
            .into_iter()
            .map(Some)
            .collect();
            units[1] = None;
            let read = read(write, &units, certified, &base, None);
            let holes = match damage {
                true => (vec![1], vec![]),
                false => (vec![], vec![1]),
            };
            let found = (lsns(&read.report.damage), lsns(&read.report.tails));
            assert_eq!(found, holes, "{write:?}: {what}");
            let expected = match damage {
                true => vec![],
                false => vec![x.clone(), y.clone(), a.clone()],
            };
            assert_eq!(read.standing, expected, "{write:?}: {what}");
            assert_eq!(read.report.installable(), !damage, "{write:?}: {what}");
        }
    }
}

#[test]
fn a_short_record_applies_whole_wherever_the_edge_of_a_block_cuts_it() {
    let (x, own, new) = (earlier(wide(0, 0, 1)), wide(1, 8, 1), wide(2, 16, 1));
    let (behind, fill) = (wide(3, 24, 1), wide(5, 4_096, 1));
    let base = [x.clone(), own.clone()];
    let brings = |old: &CaptureEntry| short_body(old, Cause::Evict, SESSION, Some((&new, None)));
    for write in FORMS {
        let free = room_under(write) - 10;
        for ((kind, body), kept, joins) in [
            (short(&own), &x, false),
            (short(&x), &own, false),
            (brings(&own), &x, true),
            (brings(&x), &own, true),
        ] {
            for cut in 1..body.len() {
                let ahead = free - PART_HEADER - cut;
                let gone = (0..8)
                    .find(|gone| (ahead - 25 * gone).is_multiple_of(8))
                    .unwrap();
                let extents = (ahead - 25 * gone - PART_HEADER - 72) / 8;
                let mut records = vec![insert(&CaptureEntry {
                    extents: wide(5, 4_096, extents).extents,
                    ..fill.clone()
                })];
                records.extend((0..gone).map(|at| short(&wide(20 + at, 0, 1))));
                records.extend([(kind, body.clone()), insert(&behind)]);
                let mut packer = Packer::under(write);
                for (seq, (kind, body)) in (0..).zip(&records) {
                    push(&mut packer, seq, (*kind, body));
                }
                packer.seal();
                assert_eq!(packer.sealed.len(), 2, "premise: two blocks");
                let index = &packer.sealed[1][10 + 12..10 + 16];
                assert_eq!(index, [1, 0, 2, 0], "premise: the edge cuts the record");
                let len = u16::from_le_bytes([packer.sealed[1][12], packer.sealed[1][13]]);
                assert_eq!(usize::from(len), body.len() - cut, "premise: at {cut}");
                let units = sealed(write, (SESSION, 0), (0..).zip(packer.sealed.drain(..)));
                let mut units: Vec<_> = units.into_iter().map(Some).collect();
                let whole = read(write, &units, 2, &base, None);
                assert!(
                    whole.report.installable(),
                    "{write:?}: kind {kind} at {cut}"
                );
                let keys: Vec<_> = whole.standing.iter().map(|entry| entry.key).collect();
                let mut expected = vec![kept.key, fill.key];
                expected.extend(joins.then_some(new.key));
                expected.push(behind.key);
                assert_eq!(keys, expected, "{write:?}: kind {kind} at {cut}");
                units[1] = None;
                let torn = read(write, &units, 0, &base, None);
                let keys: Vec<_> = torn.standing.iter().map(|entry| entry.key).collect();
                let expected = [x.key, own.key, fill.key];
                assert_eq!(keys, expected, "{write:?}: kind {kind} at {cut}, torn");
            }
        }
    }
}

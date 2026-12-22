//! `SlotDecode` requests one reread when a unit fails its chunk check.

use super::checkpoint::*;
use super::checkpoint_tests::{
    SESSION, canonical, checkpoint, damaged, entries, limits, no_suffix, outside, routing, settle,
    whole,
};
use super::delta::{BlockHole, Cause, Record, identity_of};
use super::delta_replay::Hole;
use super::delta_tests::{block, packed_at, packed_sectored_at};
use super::{GuardedLoad, LoadCause, LoadRefusal};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;

pub(super) type Unit = Box<[u8; UNIT_LEN]>;

pub(super) fn decode_over(units: usize, prefix: Layout, ancestry: &[Suffix]) -> SlotDecode {
    SlotDecode::new(
        (Crc32c::detect(), BlockWrite::Atomic),
        checkpoint(5),
        units as u32,
        SESSION,
        limits(),
        routing(4),
        (prefix, 0, ancestry),
    )
    .unwrap()
}

pub(super) fn land(decode: &mut SlotDecode, first: usize, units: &[Unit]) {
    let bytes = units.iter().flat_map(|unit| unit.iter().copied()).collect();
    let job = decode.window(first as u32, units.len() as u32, bytes);
    settle(decode, Some(job));
}

pub(super) fn torn_at(unit: &Unit, at: usize) -> Unit {
    let mut torn = unit.clone();
    torn[at] ^= 1;
    torn
}

pub(super) fn chunk_torn(unit: &Unit) -> Unit {
    torn_at(unit, UNIT_LEN - 1)
}

pub(super) fn header_torn(unit: &Unit) -> Unit {
    torn_at(unit, 0)
}

#[test]
fn a_unit_that_fails_its_check_waits_for_a_second_read_that_decides_it() {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    assert!(units.len() >= 4, "a slot of several data units");
    let read_from = |first: Unit, second: &[Unit]| {
        let mut decode = decode_over(units.len(), no_suffix(), &[]);
        land(&mut decode, 0, &units[..2]);
        land(&mut decode, 3, &units[3..]);
        land(&mut decode, 2, &[first]);
        let again = Reread::Units { first: 2, count: 1 };
        assert_eq!(decode.pending_reread(), Some(again));
        assert!(
            !decode.done(),
            "the unit's window waits for its second read"
        );
        assert_eq!(decode.take_reread(|_, _| true), Some(again));
        let bytes = second
            .iter()
            .flat_map(|unit| unit.iter().copied())
            .collect();
        let job = decode.window(2, 1, bytes);
        settle(&mut decode, Some(job));
        assert_eq!(decode.pending_reread(), None, "one second read a window");
        assert!(decode.done());
        decode.finish().expect("no helper failed")
    };
    let read = |second: &[Unit]| read_from(chunk_torn(&units[2]), second);
    let verified = read(&units[2..3]);
    assert_eq!(verified.reread_units, 1);
    assert_eq!(
        whole(verified),
        GuardedLoad::Warm(canonical(entries.clone()))
    );

    let alike = read(&[chunk_torn(&units[2])]);
    assert_eq!(alike.reread_units, 0);
    let (damage, load) = damaged(alike);
    assert_eq!(damage.first, UnitDamage::Chunk { unit: 2 });
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[2][..], &[][..])
    );
    assert_eq!(load, GuardedLoad::Warm(canonical(outside(&entries, 2))));

    let other = torn_at(&units[2], UNIT_LEN - 2);
    let (damage, _) = damaged(read_from(other.clone(), std::slice::from_ref(&other)));
    assert_eq!(
        (damage.first, &damage.failed[..], &damage.unread[..]),
        (UnitDamage::Chunk { unit: 2 }, &[2][..], &[][..]),
        "control: the other torn copy fails the chunk check as the first does"
    );

    for (what, second) in [
        ("another check", vec![header_torn(&units[2])]),
        ("the same check on other bytes", vec![other]),
        ("a short read", Vec::new()),
    ] {
        let (damage, load) = damaged(read(&second));
        assert_eq!(damage.alarm(), LoadRefusal::Unreadable, "{what}");
        assert_eq!(
            (&damage.failed[..], &damage.unread[..]),
            (&[][..], &[2][..]),
            "{what}"
        );
        assert_eq!(
            load,
            GuardedLoad::Warm(canonical(outside(&entries, 2))),
            "{what}"
        );
    }
}

#[test]
fn one_read_that_fails_two_units_is_requested_whole_and_each_unit_is_judged_on_the_second() {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    let mut decode = decode_over(units.len(), no_suffix(), &[]);
    let lied: Vec<Unit> = units[1..3].iter().map(header_torn).collect();
    land(&mut decode, 0, &units[..1]);
    land(&mut decode, 1, &lied);
    land(&mut decode, 3, &units[3..]);
    let again = Reread::Units { first: 1, count: 2 };
    assert_eq!(decode.take_reread(|_, _| true), Some(again));
    land(&mut decode, 1, &units[1..3]);
    assert!(decode.done());
    let load = decode.finish().expect("no helper failed");
    assert_eq!(load.reread_units, 2);
    assert_eq!(whole(load), GuardedLoad::Warm(canonical(entries)));
}

#[test]
fn a_unit_that_its_first_read_verified_and_its_second_read_fails_is_unread() {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    let mut decode = decode_over(units.len(), no_suffix(), &[]);
    land(&mut decode, 0, &units[..1]);
    land(&mut decode, 1, &[header_torn(&units[1]), units[2].clone()]);
    land(&mut decode, 3, &units[3..]);
    let again = Reread::Units { first: 1, count: 2 };
    assert_eq!(decode.take_reread(|_, _| true), Some(again));
    land(&mut decode, 1, &[units[1].clone(), chunk_torn(&units[2])]);
    assert_eq!(
        decode.take_reread(|_, _| true),
        None,
        "one second read a window"
    );
    assert!(decode.done());
    let load = decode.finish().expect("no helper failed");
    assert_eq!(load.reread_units, 1, "unit 1 verifies on the second read");
    let (damage, load) = damaged(load);
    assert_eq!(damage.alarm(), LoadRefusal::Unreadable);
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[][..], &[2][..]),
        "unit 2 fails on the second read alone"
    );
    assert_eq!(load, GuardedLoad::Warm(canonical(outside(&entries, 2))));
}

#[test]
fn a_unit_whose_two_reads_verify_differently_under_the_other_encoding_is_unread() {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    assert!(units.len() >= 4, "a slot of several data units");
    let torn = chunk_torn(&units[2]);
    let read = |first: &Unit, second: &Unit| {
        let mut decode = SlotDecode::new(
            (Crc32c::detect(), BlockWrite::Sealed),
            checkpoint(5),
            units.len() as u32,
            SESSION,
            limits(),
            routing(4),
            (no_suffix(), 0, &[]),
        )
        .unwrap();
        land(&mut decode, 0, &units[..2]);
        land(&mut decode, 2, std::slice::from_ref(first));
        land(&mut decode, 3, &units[3..]);
        let mut second_reads = 0;
        while let Some(Reread::Units { first: at, count }) = decode.take_reread(|_, _| true) {
            let (at, count) = (at as usize, count as usize);
            match at {
                2 => land(&mut decode, 2, std::slice::from_ref(second)),
                _ => land(&mut decode, at, &units[at..at + count]),
            }
            second_reads += 1;
        }
        assert_eq!(second_reads, 3, "each window is read a second time");
        assert!(decode.done());
        damaged(decode.finish().expect("no helper failed")).0
    };
    let every: Vec<u32> = (0..units.len() as u32).collect();
    let intact = read(&units[2], &units[2]);
    assert_eq!(
        (&intact.failed[..], &intact.unread[..], intact.cause()),
        (&every[..], &[][..], LoadCause::Limit),
        "control: two reads of the atomic unit agree, and a sealed reader fails each atomic unit"
    );
    let alike = read(&torn, &torn);
    assert_eq!(
        (&alike.failed[..], &alike.unread[..], alike.cause()),
        (&every[..], &[][..], LoadCause::Saved),
        "control: two reads of the torn unit agree"
    );
    let others: Vec<u32> = every.iter().copied().filter(|&unit| unit != 2).collect();
    for (what, first, second) in [
        ("intact then torn", &units[2], &torn),
        ("torn then intact", &torn, &units[2]),
    ] {
        let damage = read(first, second);
        assert_eq!(
            (&damage.failed[..], &damage.unread[..]),
            (&others[..], &[2][..]),
            "{what}"
        );
    }
}

pub(super) fn removals(count: usize) -> (Vec<super::CaptureEntry>, Vec<Unit>, Vec<Unit>) {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    let blocks = (0..count).map(|at| {
        let record = Record::Remove {
            identity: identity_of(&entries[at]),
            cause: Cause::Evict,
        };
        let packed = packed_at(block(at as u64), [(at as u64, &record)]);
        assert_eq!(packed.len(), 1, "one block a record");
        packed[0].clone()
    });
    let blocks = blocks.collect();
    (entries, units, blocks)
}

pub(super) fn suffix_decode(units: &[Unit], (certified, end): (u64, u64)) -> SlotDecode {
    let last = Suffix {
        session: SESSION,
        start: 0,
        certified,
        end,
    };
    chain_decode(units, &[last])
}

pub(super) fn chain_decode(units: &[Unit], ancestry: &[Suffix]) -> SlotDecode {
    let end = ancestry.last().map_or(0, |last| last.end);
    let prefix = Layout {
        units: FIRST_SLOT_UNIT + end,
        ..no_suffix()
    };
    let mut decode = decode_over(units.len(), prefix, ancestry);
    land(&mut decode, 0, units);
    decode
}

pub(super) fn feed(decode: &mut SlotDecode, lsn: u64, block: &[u8]) {
    decode.blocks(lsn, 1, block.to_vec());
    settle(decode, None);
}

fn confirm_rest(decode: &mut SlotDecode, blocks: &[Vec<u8>]) {
    while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(|_, _| true) {
        assert_eq!(count, 1, "each block is its own read");
        feed(decode, lsn, &blocks[lsn as usize]);
    }
}

/// Each `issues` entry supplies bytes for the same `end` blocks starting at LSN 0.
pub(super) fn issued(units: &[Unit], (certified, end): (u64, u64), issues: &[&[u8]]) -> SlotLoad {
    let mut decode = suffix_decode(units, (certified, end));
    let again = Reread::Blocks { lsn: 0, count: end };
    for (at, bytes) in issues.iter().enumerate() {
        let asked = (at > 0).then(|| decode.take_reread(|_, _| true));
        assert_eq!(asked.unwrap_or(Some(again)), Some(again), "issue {at}");
        decode.blocks(0, end, bytes.to_vec());
        settle(&mut decode, None);
    }
    let issues = issues.len();
    assert_eq!(
        decode.take_reread(|_, _| true),
        None,
        "{issues} issues settle"
    );
    assert!(decode.done());
    decode.finish().expect("no helper failed")
}

pub(super) fn misread(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().map(|byte| byte ^ 0x5A).collect()
}

#[test]
fn a_first_hole_takes_its_class_from_the_reads_of_its_block_that_agree() {
    let (entries, units, written) = removals(1);
    let kept: Vec<_> = entries[1..].to_vec();
    let medium = [written[0].to_vec(), vec![0; UNIT_LEN]];
    let chunk = chunk_torn(&written[0]).to_vec();
    let header = header_torn(&written[0]).to_vec();
    let read = |certified: u64, later: &[&[u8]]| {
        let mut decode = suffix_decode(&units, (certified, 2));
        feed(&mut decode, 1, &medium[1]);
        feed(&mut decode, 0, &chunk);
        let again = Reread::Blocks { lsn: 0, count: 1 };
        assert_eq!(
            decode.pending_reread(),
            Some(again),
            "certified {certified}"
        );
        assert!(
            !decode.done(),
            "the replay waits for the block's second read"
        );
        for issue in later {
            let mut next = decode.take_reread(|_, _| true);
            if next == Some(Reread::Blocks { lsn: 1, count: 1 }) {
                assert_eq!(certified, 0, "block 1 stands behind a tail");
                feed(&mut decode, 1, &medium[1]);
                next = decode.take_reread(|_, _| true);
            }
            assert_eq!(next, Some(again), "certified {certified}");
            feed(&mut decode, 0, issue);
        }
        while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(|_, _| true) {
            assert_eq!((lsn, count), (1, 1), "block 0 is settled");
            feed(&mut decode, 1, &medium[1]);
        }
        assert!(decode.done(), "certified {certified}");
        decode.finish().expect("no helper failed")
    };
    for certified in [0, 1] {
        for (what, later) in [
            ("the second read verifies", &[&medium[0][..]][..]),
            ("the third read verifies", &[&header[..], &medium[0][..]]),
        ] {
            let verified = read(certified, later);
            let tail = Hole {
                lsn: 1,
                cause: BlockHole::Header(header_of(&medium[1], 1)),
            };
            assert_eq!(
                verified.suffix.tails,
                [tail],
                "certified {certified}, {what}"
            );
            assert_eq!(verified.reread_tails, 1, "certified {certified}, {what}");
            assert!(
                verified.suffix.installable(),
                "certified {certified}, {what}"
            );
            assert_eq!(
                whole(verified),
                GuardedLoad::Warm(canonical(kept.clone())),
                "certified {certified}, {what}: the removal in the block applies"
            );
        }

        let torn = Hole {
            lsn: 0,
            cause: BlockHole::Header(header_of(&header, 0)),
        };
        let hole = Hole {
            lsn: 0,
            cause: BlockHole::Chunk,
        };
        for (what, later, hole) in [
            (
                "the second read returns the first's bytes",
                &[&chunk[..]][..],
                hole,
            ),
            (
                "the second and third reads fail the same check",
                &[&header[..], &header[..]],
                torn,
            ),
            (
                "the third read returns the first's bytes",
                &[&header[..], &chunk[..]],
                hole,
            ),
        ] {
            let alike = read(certified, later);
            let (damage, tails) = match certified {
                0 => (vec![], vec![hole]),
                _ => (vec![hole], vec![]),
            };
            assert_eq!(
                (&alike.suffix.damage, &alike.suffix.tails),
                (&damage, &tails),
                "certified {certified}, {what}"
            );
            assert_eq!(alike.suffix.missed, 0, "certified {certified}, {what}");
        }

        let other = torn_at(&written[0], UNIT_LEN - 2).to_vec();
        let another = read(certified, &[&header[..], &other[..]]);
        assert_eq!(
            (&another.suffix.unread[..], another.suffix.missed),
            (&[0][..], 1),
            "certified {certified}: three reads that return other bytes each, of which the second fails another check than the third, leave the block unread"
        );
        assert!(!another.installable(), "certified {certified}");
    }
}

#[test]
fn a_misread_of_the_read_that_holds_the_suffix_end_loads_at_its_third_issue() {
    let (entries, units, written) = removals(1);
    let kept: Vec<_> = entries[1..].to_vec();
    let read_of = |behind: &[u8]| [&written[0][..], behind].concat();
    let unwritten = vec![0; UNIT_LEN];
    let earlier_lap = written[0].to_vec();
    assert_ne!(
        std::mem::discriminant(&header_of(&misread(&earlier_lap), 1)),
        std::mem::discriminant(&header_of(&earlier_lap, 1)),
        "block 0's bytes at LSN 1, a block of an earlier lap, fail another header check than their misread"
    );
    for certified in [0, 1] {
        for (what, behind) in [("unwritten", &unwritten), ("an earlier lap", &earlier_lap)] {
            let medium = read_of(behind);
            let ended = issued(
                &units,
                (certified, 2),
                &[&misread(&medium), &medium, &medium],
            );
            let tail = Hole {
                lsn: 1,
                cause: BlockHole::Header(header_of(behind, 1)),
            };
            assert_eq!(ended.suffix.tails, [tail], "certified {certified}, {what}");
            assert_eq!(
                (ended.suffix.unread.len(), ended.suffix.missed),
                (0, 0),
                "certified {certified}, {what}"
            );
            assert_eq!(ended.reread_tails, 1, "certified {certified}, {what}");
            assert!(ended.installable(), "certified {certified}, {what}");
            assert_eq!(
                whole(ended),
                GuardedLoad::Warm(canonical(kept.clone())),
                "certified {certified}, {what}: the removal in the written block applies"
            );
        }

        let (second, third) = (read_of(&[0x11; UNIT_LEN]), read_of(&[0x22; UNIT_LEN]));
        let unstable = issued(
            &units,
            (certified, 2),
            &[&misread(&read_of(&unwritten)), &second, &third],
        );
        assert_eq!(
            (&unstable.suffix.unread[..], unstable.suffix.missed),
            (&[1][..], 1),
            "certified {certified}: three reads of a block that was never written that fail the magic check on other bytes each leave the block unread"
        );
        assert!(!unstable.installable(), "certified {certified}");

        let disputed = issued(
            &units,
            (certified, 2),
            &[
                &misread(&read_of(&unwritten)),
                &read_of(&unwritten),
                &read_of(&earlier_lap),
            ],
        );
        assert_eq!(
            (&disputed.suffix.unread[..], disputed.suffix.missed),
            (&[1][..], 1),
            "certified {certified}: a third read that fails another check than the second leaves the block unread"
        );
        assert!(!disputed.installable(), "certified {certified}");
    }
}

#[test]
fn a_misread_of_the_second_issue_of_the_read_that_holds_the_suffix_end_loads_at_its_third_issue() {
    let (entries, units, written) = removals(1);
    let kept: Vec<_> = entries[1..].to_vec();
    let read_of = |behind: &[u8]| [&written[0][..], behind].concat();
    let unwritten = vec![0; UNIT_LEN];
    let earlier_lap = written[0].to_vec();
    let mut held = Vec::new();
    for certified in [0, 1] {
        for (what, behind, elsewhere) in [
            ("unwritten", &unwritten, &earlier_lap),
            ("an earlier lap", &earlier_lap, &unwritten),
        ] {
            let medium = read_of(behind);
            for (lie, second) in [
                ("misread", misread(&medium)),
                ("misdirected", read_of(elsewhere)),
            ] {
                let ended = issued(&units, (certified, 2), &[&medium, &second, &medium]);
                let tail = Hole {
                    lsn: 1,
                    cause: BlockHole::Header(header_of(behind, 1)),
                };
                let class = (
                    ended.suffix.tails.clone(),
                    ended.suffix.unread.clone(),
                    ended.suffix.missed,
                    ended.reread_tails,
                );
                let loaded = class == (vec![tail], Vec::new(), 0, 0)
                    && ended.installable()
                    && whole(ended) == GuardedLoad::Warm(canonical(kept.clone()));
                if !loaded {
                    held.push(format!(
                        "certified {certified}, {what} behind the end, a {lie} second issue: {class:?}"
                    ));
                }
            }
        }
    }
    assert_eq!(
        held,
        Vec::<String>::new(),
        "each load takes the tail of its first issue, leaves no block unread and applies the written block's removal"
    );
}

#[test]
fn a_block_that_its_first_read_verified_and_its_later_reads_open_and_fail_their_records_is_unread()
{
    let (_, units, written) = removals(1);
    let past = Record::Insert(super::delta_tests::wide(limits().slot_count, 0, 1));
    let packed = packed_at(block(0), [(0, &past)]);
    assert_eq!(packed.len(), 1, "one block a record");
    let read_of = |first: &[u8]| [first, &[0; UNIT_LEN][..]].concat();
    let (medium, replaced) = (read_of(&written[0][..]), read_of(&packed[0][..]));
    let hole = Hole {
        lsn: 0,
        cause: BlockHole::Content,
    };
    for certified in [0, 1] {
        let alike = issued(&units, (certified, 2), &[&replaced, &replaced]);
        let cause = alike.suffix.damage_cause();
        assert_eq!(
            (&alike.suffix.damage[..], alike.suffix.missed, cause),
            (&[hole][..], 0, Some(LoadCause::Limit)),
            "certified {certified}, control: two reads that return the same bytes fail the insert's limits"
        );
        assert_eq!(
            (alike.verdict, alike.installable()),
            (Ok(()), false),
            "certified {certified}, control: a limits failure that two equal reads confirm does not install"
        );

        let disputed = issued(&units, (certified, 2), &[&medium, &replaced]);
        assert_eq!(
            (&disputed.suffix.unread[..], disputed.suffix.missed),
            (&[0][..], 1),
            "certified {certified}: a block that two reads opened with different bytes is unread after its second read"
        );
        assert_eq!(
            (disputed.verdict, disputed.installable()),
            (Ok(()), false),
            "certified {certified}: the slot passes its rules and the load does not install"
        );
        assert_eq!(
            disputed.suffix.damage_cause(),
            None,
            "certified {certified}: no damage of a read block"
        );
    }
}

/// The block at LSN 1 opens, and its insert names a slot past the limits.
pub(super) fn past_limits() -> Vec<u8> {
    let past = Record::Insert(super::delta_tests::wide(limits().slot_count, 0, 1));
    let packed = packed_at(block(1), [(1, &past)]);
    assert_eq!(packed.len(), 1, "one block a record");
    packed[0].to_vec()
}

pub(super) fn unread_and_held(load: &SlotLoad, what: &str) {
    assert_eq!(
        (&load.suffix.unread[..], load.suffix.missed),
        (&[1][..], 1),
        "{what}: a block that one read verified takes no class from two reads that fail its records"
    );
    assert_eq!(
        (load.verdict, load.installable()),
        (Ok(()), false),
        "{what}: the slot passes its rules and the load does not install"
    );
    let cause = load.suffix.damage_cause();
    assert_eq!(cause, None, "{what}: no damage of a read block");
}

#[test]
fn a_block_that_fails_its_records_behind_another_block_s_hole_in_its_read_is_unread() {
    let (_, units, written) = removals(2);
    let replaced = past_limits();
    let read_of = |first: &[u8], second: &[u8]| [first, second, &[0; UNIT_LEN][..]].concat();
    let medium = read_of(&written[0][..], &written[1][..]);
    let torn = read_of(&chunk_torn(&written[0])[..], &replaced);
    let failing = read_of(&written[0][..], &replaced);
    let hole = Hole {
        lsn: 1,
        cause: BlockHole::Content,
    };
    for certified in [0, 1, 2] {
        let alike = issued(&units, (certified, 3), &[&failing, &failing]);
        assert_eq!(
            (
                &alike.suffix.damage[..],
                alike.suffix.missed,
                alike.suffix.damage_cause()
            ),
            (&[hole][..], 0, Some(LoadCause::Limit)),
            "certified {certified}, control: two reads that return the same bytes fail the insert's limits"
        );

        let disputed = issued(&units, (certified, 3), &[&medium, &torn, &failing]);
        unread_and_held(&disputed, &format!("certified {certified}"));
    }
}

/// Each entry of `reads` pairs a read's first LSN with its issues, which supply the first read and each requested
/// reread in order.
pub(super) fn issued_by_read(
    units: &[Unit],
    bounds: (u64, u64),
    reads: &[(u64, &[&[u8]])],
) -> SlotLoad {
    let mut decode = suffix_decode(units, bounds);
    for (lsn, issues) in reads {
        let count = (issues[0].len() / UNIT_LEN) as u64;
        decode.blocks(*lsn, count, issues[0].to_vec());
    }
    settle(&mut decode, None);
    let mut next = vec![1; reads.len()];
    while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(|_, _| true) {
        let at = reads.iter().position(|read| read.0 == lsn);
        let at = at.unwrap_or_else(|| panic!("the case holds no read at LSN {lsn}"));
        let issue = reads[at].1.get(next[at]);
        let issue =
            issue.unwrap_or_else(|| panic!("the case holds no further issue of read {lsn}"));
        next[at] += 1;
        assert_eq!(count as usize, issue.len() / UNIT_LEN, "read {lsn}");
        decode.blocks(lsn, count, issue.to_vec());
        settle(&mut decode, None);
    }
    for (at, (lsn, issues)) in reads.iter().enumerate() {
        let supplied = issues.len();
        assert_eq!(
            next[at], supplied,
            "read {lsn}: the decode requests each of the {supplied} supplied issues"
        );
    }
    assert!(decode.done());
    decode.finish().expect("no helper failed")
}

/// Block 0 stands in one read and blocks 1 and 2 in another. Block 2 verifies under the other encoding, so the
/// first round requests both reads. In that round block 0 fails its chunk check, and block 1 opens and fails its
/// records. The third read of block 0 verifies.
#[test]
fn a_block_that_fails_its_records_behind_a_hole_in_another_read_of_its_round_is_unread() {
    let (entries, units, written) = removals(3);
    let replaced = past_limits();
    let record = Record::Remove {
        identity: identity_of(&entries[2]),
        cause: Cause::Evict,
    };
    let sealed = packed_sectored_at(block(2), 2, std::slice::from_ref(&record))[0].to_vec();
    let behind = |second: &[u8]| [second, &sealed[..]].concat();
    let (medium, failing) = (behind(&written[1][..]), behind(&replaced));
    let torn = [chunk_torn(&written[0]), torn_at(&written[0], UNIT_LEN - 2)];
    for certified in [0, 1, 2] {
        let first: [&[u8]; 3] = [&torn[0][..], &torn[1][..], &written[0][..]];
        let second: [&[u8]; 2] = [&medium, &failing];
        let disputed = issued_by_read(&units, (certified, 3), &[(0, &first), (1, &second)]);
        assert_eq!(
            disputed.suffix.other,
            [2],
            "certified {certified}: block 2's two reads agree"
        );
        unread_and_held(&disputed, &format!("certified {certified}"));

        let agreed: [&[u8]; 2] = [&medium, &medium];
        let control = issued_by_read(&units, (certified, 3), &[(0, &first), (1, &agreed)]);
        assert_eq!(
            (&control.suffix.unread[..], control.suffix.missed),
            (&[][..], 0),
            "certified {certified}, control: block 1 loads where its second read returns the right block"
        );
        assert_eq!(control.suffix.other, [2], "certified {certified}, control");
    }
}

#[test]
fn two_reads_of_a_block_that_fail_one_check_on_other_bytes_are_settled_by_a_third_read() {
    let (entries, units, written) = removals(1);
    let kept: Vec<_> = entries[1..].to_vec();
    let medium = written[0].to_vec();
    let torn = [UNIT_LEN - 1, UNIT_LEN - 2, UNIT_LEN - 3].map(|at| torn_at(&written[0], at));
    let hole = Hole {
        lsn: 0,
        cause: BlockHole::Chunk,
    };
    for certified in [0, 1] {
        let class = |load: &SlotLoad| {
            let report = &load.suffix;
            let holes = match certified {
                0 => (&report.tails, &report.damage),
                _ => (&report.damage, &report.tails),
            };
            assert_eq!(
                (&holes.0[..], holes.1.len(), report.missed),
                (&[hole][..], 0, 0),
                "certified {certified}"
            );
        };
        class(&issued(
            &units,
            (certified, 1),
            &[&torn[0][..], &torn[0][..]],
        ));

        let loaded = issued(
            &units,
            (certified, 1),
            &[&torn[0][..], &torn[1][..], &medium],
        );
        assert_eq!(
            (loaded.suffix.damage.len(), loaded.suffix.tails.len()),
            (0, 0),
            "certified {certified}: two misreads of an intact block give it no class"
        );
        assert_eq!(
            whole(loaded),
            GuardedLoad::Warm(canonical(kept.clone())),
            "certified {certified}: the removal in the block applies"
        );

        let same = [&torn[0][..], &torn[1][..], &torn[1][..]];
        class(&issued(&units, (certified, 1), &same));

        let other = [&torn[0][..], &torn[1][..], &torn[2][..]];
        let unread = issued(&units, (certified, 1), &other);
        assert_eq!(
            (&unread.suffix.unread[..], unread.suffix.missed),
            (&[0][..], 1),
            "certified {certified}: a second and a third read that fail the chunk check on other bytes leave the block unread"
        );
        assert!(!unread.installable(), "certified {certified}");
    }
}

#[test]
fn two_reads_of_a_written_block_that_fail_the_magic_check_on_other_bytes_are_settled_by_a_third_read()
 {
    use crate::storage::record::HeaderMismatch;
    let (entries, units, written) = removals(1);
    let kept: Vec<_> = entries[1..].to_vec();
    let unwritten = vec![0u8; UNIT_LEN];
    let medium = written[0].to_vec();
    let misreads = [misread(&medium), vec![0x11; UNIT_LEN], vec![0x22; UNIT_LEN]];
    for lie in &misreads {
        assert!(
            matches!(header_of(lie, 0), HeaderMismatch::Magic { .. }),
            "each misread of the written block fails the header's magic check"
        );
    }
    let tail = Hole {
        lsn: 1,
        cause: BlockHole::Header(header_of(&unwritten, 1)),
    };
    for certified in [0, 1] {
        for (what, third) in [
            ("the written block", &medium),
            ("a third misread", &misreads[2]),
        ] {
            let mut decode = suffix_decode(&units, (certified, 2));
            feed(&mut decode, 1, &unwritten);
            feed(&mut decode, 0, &misreads[0]);
            let mut later = [&misreads[1], third].into_iter();
            let (mut issues, mut tail_issues) = (1, 1);
            while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(|_, _| true) {
                assert_eq!(
                    count, 1,
                    "certified {certified}, {what}: each block is its own read"
                );
                match lsn {
                    0 => {
                        let bytes = later.next().expect("a read has three issues");
                        feed(&mut decode, 0, bytes);
                        issues += 1;
                    }
                    _ => {
                        feed(&mut decode, 1, &unwritten);
                        tail_issues += 1;
                    }
                }
            }
            assert!(decode.done(), "certified {certified}, {what}");
            let load = decode.finish().expect("no helper failed");
            assert_eq!(
                issues, 3,
                "certified {certified}, {what}: two failed magic checks on other bytes settle nothing, and the read is issued a third time"
            );
            let report = &load.suffix;
            if what == "the written block" {
                assert_eq!(tail_issues, 2, "certified {certified}, {what}");
                assert_eq!(
                    (&report.tails[..], report.damage.len()),
                    (&[tail][..], 0),
                    "certified {certified}, {what}: the tail stands at the block that was never written"
                );
                assert_eq!(
                    (report.unread.len(), report.missed),
                    (0, 0),
                    "certified {certified}, {what}"
                );
                assert!(load.installable(), "certified {certified}, {what}");
                assert_eq!(
                    whole(load),
                    GuardedLoad::Warm(canonical(kept.clone())),
                    "certified {certified}, {what}: the third read opens the block, and its removal applies"
                );
            } else {
                assert_eq!(
                    (&report.unread[..], report.missed),
                    (&[0][..], 1),
                    "certified {certified}, {what}: three reads that fail the magic check on other bytes each leave the block unread"
                );
                let holes = report.damage.iter().chain(&report.tails);
                let classed = holes.filter(|hole| hole.cause != BlockHole::Unread);
                assert_eq!(
                    classed.count(),
                    0,
                    "certified {certified}, {what}: no block takes a class"
                );
                assert_eq!(
                    (load.verdict, load.installable(), report.damage_cause()),
                    (Ok(()), false, None),
                    "certified {certified}, {what}: the load is held"
                );
            }
        }
    }
}

#[test]
fn a_block_that_opens_on_its_second_read_and_fails_its_records_is_settled_by_a_third_read() {
    let (_, units, _) = removals(1);
    let past = Record::Insert(super::delta_tests::wide(limits().slot_count, 0, 1));
    let packed = packed_at(block(0), [(0, &past)]);
    assert_eq!(packed.len(), 1, "one block a record");
    let medium = packed[0].to_vec();
    let chunk = chunk_torn(&packed[0]).to_vec();
    let header = header_torn(&packed[0]).to_vec();
    let hole = Hole {
        lsn: 0,
        cause: BlockHole::Content,
    };
    for certified in [0, 1] {
        let alike = issued(&units, (certified, 1), &[&medium, &medium]);
        assert_eq!(
            (&alike.suffix.damage[..], alike.suffix.missed),
            (&[hole][..], 0),
            "certified {certified}, control: two reads that open fail the insert's limits"
        );

        let agreed = issued(&units, (certified, 1), &[&chunk, &medium, &medium]);
        assert_eq!(
            (&agreed.suffix.damage[..], agreed.suffix.missed),
            (&[hole][..], 0),
            "certified {certified}"
        );
        assert_eq!(
            agreed.suffix.damage_cause(),
            Some(LoadCause::Limit),
            "certified {certified}: the second and third reads agree on the limits failure"
        );

        let returned = issued(&units, (certified, 1), &[&chunk, &medium, &chunk]);
        assert_eq!(
            (&returned.suffix.unread[..], returned.suffix.missed),
            (&[0][..], 1),
            "certified {certified}: a block that its second read opened takes no class from a first and a third read that return the same torn bytes"
        );
        assert!(!returned.installable(), "certified {certified}");

        let other = torn_at(&packed[0], UNIT_LEN - 2).to_vec();
        for (what, third) in [
            ("the chunk check on other bytes", &other),
            ("a header check", &header),
        ] {
            let disputed = issued(&units, (certified, 1), &[&chunk, &medium, third]);
            assert_eq!(
                (&disputed.suffix.unread[..], disputed.suffix.missed),
                (&[0][..], 1),
                "certified {certified}: a third read that fails {what} leaves the block unread"
            );
            assert!(!disputed.installable(), "certified {certified}, {what}");
        }
    }
}

#[test]
fn a_block_that_its_first_read_verified_and_its_second_read_fails_is_settled_by_a_third_read() {
    let (entries, units, written) = removals(1);
    let kept: Vec<_> = entries[1..].to_vec();
    let medium = [&written[0][..], &[0; UNIT_LEN][..]].concat();
    let torn = [&chunk_torn(&written[0])[..], &[0; UNIT_LEN][..]].concat();
    for certified in [0, 1] {
        let loaded = issued(&units, (certified, 2), &[&medium, &torn, &medium]);
        assert_eq!(loaded.suffix.tails.len(), 1, "certified {certified}");
        assert_eq!(
            whole(loaded),
            GuardedLoad::Warm(canonical(kept.clone())),
            "certified {certified}: the third read verifies the block"
        );

        let failed = issued(&units, (certified, 2), &[&medium, &torn, &torn]);
        assert_eq!(
            (&failed.suffix.unread[..], failed.suffix.missed),
            (&[0][..], 1),
            "certified {certified}: a block that one read verified takes no class from two reads that fail it"
        );
        assert!(!failed.installable(), "certified {certified}");
    }
}

pub(super) fn header_of(bytes: &[u8], lsn: u64) -> crate::storage::record::HeaderMismatch {
    let mut unit = bytes.to_vec();
    let opened = super::delta::open(
        Crc32c::detect(),
        BlockWrite::Atomic,
        block(lsn),
        SESSION,
        &mut unit,
        Vec::new(),
    );
    match opened {
        Err(BlockHole::Header(mismatch)) => mismatch,
        other => panic!("the block's header fails: {:?}", other.map(|_| ())),
    }
}

#[test]
fn a_replay_requests_second_reads_for_a_bounded_count_of_rounds_and_then_reads_the_hole_as_unread()
{
    let count = CONFIRM_ROUNDS as usize + 2;
    let (_, units, written) = removals(count);
    let medium: Vec<Vec<u8>> = written.iter().map(|block| block.to_vec()).collect();
    let mut decode = suffix_decode(&units, (count as u64, count as u64));
    for (lsn, block) in written.iter().enumerate() {
        feed(&mut decode, lsn as u64, &chunk_torn(block)[..]);
    }
    let mut rounds = 0;
    while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(|_, _| true) {
        assert_eq!(
            (lsn, count),
            (rounds, 1),
            "each round asks for the first hole's read"
        );
        feed(&mut decode, lsn, &medium[lsn as usize]);
        rounds += 1;
    }
    assert_eq!(rounds, u64::from(CONFIRM_ROUNDS));
    assert!(decode.done());
    let load = decode.finish().expect("no helper failed");
    assert_eq!(
        (&load.suffix.unread[..], load.suffix.missed),
        (&[rounds][..], 1),
        "the hole behind the last round stands in a read issued once"
    );
    assert!(!load.installable());
}

#[test]
fn a_block_of_the_other_encoding_is_confirmed_in_the_first_round_and_each_hole_counts_once() {
    let rounds = u64::from(CONFIRM_ROUNDS);
    for (end, unread) in [(rounds + 2, vec![rounds]), (rounds + 1, Vec::new())] {
        let crossed = end - 1;
        let (entries, units, written) = removals(end as usize);
        let record = Record::Remove {
            identity: identity_of(&entries[crossed as usize]),
            cause: Cause::Evict,
        };
        let sealed = packed_sectored_at(block(crossed), crossed, std::slice::from_ref(&record));
        let mut decode = suffix_decode(&units, (crossed, end));
        for (lsn, block) in written[..crossed as usize].iter().enumerate() {
            feed(&mut decode, lsn as u64, &chunk_torn(block)[..]);
        }
        feed(&mut decode, crossed, &sealed[0][..]);
        let mut asked = Vec::new();
        while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(|_, _| true) {
            assert_eq!(count, 1, "each block is its own read");
            asked.push(lsn);
            match lsn == crossed {
                true => feed(&mut decode, lsn, &sealed[0][..]),
                false => feed(&mut decode, lsn, &written[lsn as usize][..]),
            }
        }
        assert_eq!(
            asked,
            [0, crossed]
                .into_iter()
                .chain(1..rounds)
                .collect::<Vec<_>>(),
            "end {end}: the first round asks for the first hole's read and for the read of the block of the other encoding"
        );
        assert!(decode.done());
        let load = decode.finish().expect("no helper failed");
        assert_eq!(
            load.suffix.other,
            [crossed],
            "end {end}: the block's two reads agree"
        );
        assert_eq!(
            (&load.suffix.unread[..], load.suffix.missed),
            (&unread[..], unread.len() as u64),
            "end {end}: the hole in a read issued once counts once, and the confirmed block counts as no unread block"
        );
        assert!(!load.installable());
    }
}

#[test]
fn a_block_of_the_other_encoding_that_its_later_reads_dispute_is_unread() {
    let (entries, units, _) = removals(1);
    let record = Record::Remove {
        identity: identity_of(&entries[0]),
        cause: Cause::Evict,
    };
    let sealed = packed_sectored_at(block(0), 0, std::slice::from_ref(&record))[0].to_vec();
    let alike = issued(&units, (0, 1), &[&sealed, &sealed]);
    assert_eq!(
        (&alike.suffix.other[..], &alike.suffix.unread[..]),
        (&[0][..], &[][..]),
        "control: two reads that verify under the other encoding name the block"
    );
    assert!(!alike.installable());

    let mut torn = sealed.clone();
    torn[UNIT_LEN / 2] ^= 1;
    assert_eq!(
        header_of(&torn, 0),
        header_of(&sealed, 0),
        "both reads fail the same header check"
    );
    let agreed = issued(&units, (0, 1), &[&sealed, &torn, &torn]);
    assert_eq!(
        (&agreed.suffix.unread[..], agreed.suffix.missed),
        (&[0][..], 1),
        "a block that one read returned whole under the other encoding takes no class from two later reads that fail both encodings alike"
    );
    assert_eq!(agreed.suffix.other, Vec::<u64>::new());
    assert!(!agreed.installable());

    let returned = issued(&units, (0, 1), &[&sealed, &torn, &sealed]);
    assert_eq!(
        (&returned.suffix.other[..], &returned.suffix.unread[..]),
        (&[0][..], &[][..]),
        "the first and third reads return the bytes that verify under the other encoding"
    );
    assert_eq!(returned.suffix.missed, 0);
    assert!(!returned.installable());

    let mut other = sealed.clone();
    other[UNIT_LEN / 2 + 1] ^= 1;
    assert_eq!(
        header_of(&other, 0),
        header_of(&sealed, 0),
        "the third read fails the same header check"
    );
    let differs = issued(&units, (0, 1), &[&sealed, &torn, &other]);
    assert_eq!(
        (&differs.suffix.unread[..], differs.suffix.missed),
        (&[0][..], 1),
        "three reads that return other bytes each and pass the magic check leave the block unread"
    );
    assert!(!differs.installable());
}

#[test]
fn a_second_read_that_returns_the_first_reads_bytes_keeps_the_first_replay_and_other_bytes_replay_again()
 {
    let (entries, units, written) = removals(1);
    let medium = [written[0].to_vec(), vec![0; UNIT_LEN]];
    let passes = |first: &[u8]| {
        REPLAYS.with(|replays| replays.set(0));
        let mut decode = suffix_decode(&units, (1, 2));
        feed(&mut decode, 0, first);
        feed(&mut decode, 1, &medium[1]);
        confirm_rest(&mut decode, &medium);
        assert!(decode.done());
        let load = decode.finish().expect("no helper failed");
        assert_eq!(
            load.suffix.tails.len(),
            1,
            "the unwritten block is the tail"
        );
        assert_eq!(
            whole(load),
            GuardedLoad::Warm(canonical(entries[1..].to_vec())),
            "the removal in the written block applies"
        );
        REPLAYS.with(std::cell::Cell::get)
    };
    assert_eq!(passes(&medium[0]), 1, "the tail's two reads are equal");
    assert_eq!(
        passes(&chunk_torn(&written[0])[..]),
        2,
        "control: a block that verifies on its second read is replayed"
    );
}

#[test]
fn a_slot_of_the_present_form_loads_with_the_same_counts_at_both_strides() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let entries = entries(100);
        let members = (&entries[..], Counted::of(&entries));
        let crc = (Crc32c::detect(), write);
        let units = encode_counted(crc, checkpoint(5), members, u32::MAX, &mut Vec::new()).unwrap();
        let prefix = Layout {
            units: 1,
            slots: 0,
            slot_units: u32::MAX,
            entries: 0,
        };
        let read = |first: &Unit, second: &Unit| {
            let named = units.len() as u32;
            let routing = routing(4);
            let slot = (prefix, 0, &[][..]);
            let mut decode =
                SlotDecode::new(crc, checkpoint(5), named, SESSION, limits(), routing, slot)
                    .unwrap();
            REPLAYS.with(|replays| replays.set(0));
            let mut windows = 0;
            for (at, unit) in units.iter().enumerate() {
                let unit = if at == 2 { first } else { unit };
                land(&mut decode, at, std::slice::from_ref(unit));
                windows += 1;
                if let Some(again) = decode.take_reread(|_, _| true) {
                    let first = at as u32;
                    assert_eq!(again, Reread::Units { first, count: 1 }, "{write:?}");
                    land(&mut decode, at, std::slice::from_ref(second));
                    windows += 1;
                }
            }
            let released = decode.released();
            assert!(decode.done(), "{write:?}");
            let load = decode.finish().expect("no helper failed");
            let lost = load.damage.as_ref();
            let lost = lost.map_or((0, 0), |damage| (damage.failed.len(), damage.unread.len()));
            let held: usize = load.shards.iter().flatten().map(Chunk::len).sum();
            let counts = (load.slot_found, held, load.reread_units, load.reread_tails);
            let replays = REPLAYS.with(std::cell::Cell::get);
            (counts, lost, (windows, released, replays), load.verdict)
        };
        let torn = chunk_torn(&units[2]);
        let other = torn_at(&units[2], UNIT_LEN - 2);
        assert_eq!(units.len(), 6, "{write:?}");
        assert_eq!(
            read(&units[2], &units[2]),
            ((100, 100, 0, 0), (0, 0), (6, 6, 1), Ok(())),
            "{write:?}: each unit read once"
        );
        assert_eq!(
            read(&torn, &units[2]),
            ((100, 100, 1, 0), (0, 0), (7, 6, 1), Ok(())),
            "{write:?}: unit 2 misread once"
        );
        assert_eq!(
            read(&torn, &torn),
            ((78, 78, 0, 0), (1, 0), (7, 6, 1), Ok(())),
            "{write:?}: unit 2 fails two reads alike"
        );
        assert_eq!(
            read(&torn, &other),
            ((78, 78, 0, 0), (0, 1), (7, 6, 1), Ok(())),
            "{write:?}: unit 2 fails two reads on other bytes"
        );
    }
}

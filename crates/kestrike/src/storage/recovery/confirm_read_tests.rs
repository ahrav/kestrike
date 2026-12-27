//! `SlotDecode` requests one reread when a unit fails its chunk check.

use super::checkpoint::*;
use super::checkpoint_tests::{
    SESSION, canonical, checkpoint, damaged, entries, limits, no_suffix, outside, routing, settle,
    whole,
};
use super::delta::{BlockHole, Cause, Record, identity_of};
use super::delta_replay::Hole;
use super::delta_tests::{block, packed, packed_at, packed_sectored_at, wide};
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
    settle(decode, job);
    while let Some(job) = decode.resume() {
        settle(decode, Some(job));
    }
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

fn hundred() -> (Vec<super::CaptureEntry>, Vec<Unit>) {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    (entries, units)
}

fn unit_2_read_twice(units: &[Unit], first: Unit, second: &[Unit]) -> SlotLoad {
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
    let bytes = second.iter().flat_map(|unit| unit.iter().copied());
    let job = decode.window(2, 1, bytes.collect());
    settle(&mut decode, job);
    assert_eq!(decode.pending_reread(), None, "one second read a window");
    assert!(decode.done());
    decode.finish().expect("no helper failed")
}

fn unit_2_opened_by_its_second_read_alone() -> Result<(), String> {
    let (entries, units) = hundred();
    let load = unit_2_read_twice(&units, chunk_torn(&units[2]), &units[2..3]);
    if load.installable() {
        assert_eq!(
            whole(load),
            GuardedLoad::Warm(canonical(entries)),
            "the installable load holds every entry, those of unit 2 among them"
        );
        return Err(
            "the load installs unit 2, which failed its first read and opened on its second"
                .to_string(),
        );
    }
    let (damage, load) = damaged(load);
    assert_eq!(damage.alarm(), LoadRefusal::Unreadable);
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[][..], &[2][..])
    );
    assert_eq!(load, GuardedLoad::Warm(canonical(outside(&entries, 2))));
    Ok(())
}

#[test]
fn control_a_decode_that_keeps_a_unit_its_two_reads_dispute_installs_the_unit_its_first_read_failed()
 {
    KEEP_DISPUTED_UNITS.with(|plant| plant.set(true));
    let refused = unit_2_opened_by_its_second_read_alone();
    KEEP_DISPUTED_UNITS.with(|plant| plant.set(false));
    assert_eq!(
        refused.expect_err("the planted decode installs"),
        "the load installs unit 2, which failed its first read and opened on its second"
    );
}

#[test]
fn a_unit_that_fails_its_check_waits_for_a_second_read_and_takes_its_class_from_equal_bytes_alone()
{
    let (entries, units) = hundred();
    assert!(units.len() >= 4, "a slot of several data units");
    let read = |second: &[Unit]| unit_2_read_twice(&units, chunk_torn(&units[2]), second);
    let alike = read(&[chunk_torn(&units[2])]);
    let (damage, load) = damaged(alike);
    assert_eq!(damage.first, UnitDamage::Chunk { unit: 2 });
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[2][..], &[][..])
    );
    assert_eq!(load, GuardedLoad::Warm(canonical(outside(&entries, 2))));

    let other = torn_at(&units[2], UNIT_LEN - 2);
    let twice = unit_2_read_twice(&units, other.clone(), std::slice::from_ref(&other));
    let (damage, _) = damaged(twice);
    assert_eq!(
        (damage.first, &damage.failed[..], &damage.unread[..]),
        (UnitDamage::Chunk { unit: 2 }, &[2][..], &[][..]),
        "control: the other torn copy fails the chunk check as the first does"
    );

    assert_eq!(unit_2_opened_by_its_second_read_alone(), Ok(()));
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
fn one_read_that_fails_two_units_is_requested_whole_and_each_unit_that_then_opens_is_unread() {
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
    let (damage, load) = damaged(load);
    assert_eq!(damage.alarm(), LoadRefusal::Unreadable);
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[][..], &[1, 2][..])
    );
    let rest = outside(&entries, 1);
    let rest = rest
        .into_iter()
        .filter(|entry| outside(&entries, 2).contains(entry));
    assert_eq!(load, GuardedLoad::Warm(canonical(rest.collect())));
}

#[test]
fn a_repeat_of_a_waiting_window_is_dropped_and_the_issued_reread_decides_the_unit() {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    let torn = chunk_torn(&units[2]);
    let mut decode = decode_over(units.len(), no_suffix(), &[]);
    land(&mut decode, 0, &units[..2]);
    land(&mut decode, 3, &units[3..]);
    land(&mut decode, 2, std::slice::from_ref(&torn));
    land(&mut decode, 2, std::slice::from_ref(&torn));
    assert!(!decode.done(), "the window waits for its second read");
    let again = Reread::Units { first: 2, count: 1 };
    assert_eq!(decode.take_reread(|_, _| true), Some(again));
    land(&mut decode, 2, &units[2..3]);
    assert_eq!(decode.take_reread(|_, _| true), None);
    assert!(decode.done());
    let (damage, load) = damaged(decode.finish().expect("no helper failed"));
    assert_eq!(
        (&damage.failed[..], &damage.unread[..], damage.alarm()),
        (&[][..], &[2][..], LoadRefusal::Unreadable)
    );
    assert_eq!(load, GuardedLoad::Warm(canonical(outside(&entries, 2))));
}

#[test]
fn a_repeat_of_a_suffix_read_is_dropped_and_the_issued_reread_decides_the_block() {
    let (_, units, written) = removals(1);
    let wrong = misread(&written[0][..]);
    let mut decode = suffix_decode(&units, (0, 1));
    feed(&mut decode, 0, &wrong);
    feed(&mut decode, 0, &wrong);
    assert!(!decode.done(), "the block waits for its second read");
    let again = Reread::Blocks { lsn: 0, count: 1 };
    assert_eq!(decode.take_reread(|_, _| true), Some(again));
    feed(&mut decode, 0, &written[0][..]);
    assert_eq!(decode.take_reread(|_, _| true), None);
    assert!(decode.done());
    let load = decode.finish().expect("no helper failed");
    assert_eq!(
        (&load.suffix.unread[..], &load.suffix.disputed[..]),
        (&[0][..], &[0][..])
    );
    assert!(!load.installable());
}

#[test]
fn a_repeat_of_a_first_suffix_read_ahead_of_the_replay_keeps_the_first_bytes_and_its_count() {
    let (entries, units, written) = removals(2);
    let mut decode = suffix_decode(&units, (2, 2));
    feed(&mut decode, 0, &written[0][..]);
    decode.blocks(0, 1, written[0].to_vec());
    assert!(
        decode.work().is_none(),
        "the replay waits for the read of block 1"
    );
    feed(&mut decode, 1, &written[1][..]);
    assert!(decode.done());
    let load = decode.finish().expect("no helper failed");
    assert_eq!((&load.suffix.unread[..], load.suffix.missed), (&[][..], 0));
    let kept = entries[2..].to_vec();
    assert_eq!(whole(load), GuardedLoad::Warm(canonical(kept)));

    let other = Record::Remove {
        identity: identity_of(&entries[5]),
        cause: Cause::Evict,
    };
    let other = packed_at(block(0), [(0, &other)]);
    let mut decode = suffix_decode(&units, (1, 1));
    decode.blocks(0, 1, written[0].to_vec());
    decode.blocks(0, 1, other[0].to_vec());
    settle(&mut decode, None);
    assert!(decode.done());
    let load = decode.finish().expect("no helper failed");
    let kept = entries[1..].to_vec();
    assert_eq!(
        whole(load),
        GuardedLoad::Warm(canonical(kept)),
        "the first bytes of block 0 decide"
    );
}

#[test]
fn a_completion_of_another_count_leaves_the_issued_reread_for_the_exact_range() {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    let mut decode = decode_over(units.len(), no_suffix(), &[]);
    let lied: Vec<Unit> = units[1..3].iter().map(header_torn).collect();
    land(&mut decode, 0, &units[..1]);
    land(&mut decode, 1, &lied);
    land(&mut decode, 3, &units[3..]);
    let again = Reread::Units { first: 1, count: 2 };
    assert_eq!(decode.take_reread(|_, _| true), Some(again));
    land(&mut decode, 1, &lied[..1]);
    assert!(!decode.done(), "the window waits for its two units");
    land(&mut decode, 1, &units[1..3]);
    assert!(decode.done());
    let (damage, _) = damaged(decode.finish().expect("no helper failed"));
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[][..], &[1, 2][..])
    );

    let (_, units, written) = removals(2);
    let first = [misread(&written[0][..]), written[1].to_vec()].concat();
    let rest = [&written[0][..], &written[1][..]].concat();
    let mut decode = suffix_decode(&units, (0, 2));
    decode.blocks(0, 2, first.clone());
    settle(&mut decode, None);
    let again = Reread::Blocks { lsn: 0, count: 2 };
    assert_eq!(decode.take_reread(|_, _| true), Some(again));
    decode.blocks(0, 1, first[..UNIT_LEN].to_vec());
    decode.blocks(0, 3, [&first[..], &first[..UNIT_LEN]].concat());
    assert!(!decode.done(), "the read of two blocks waits");
    decode.blocks(0, 2, rest);
    settle(&mut decode, None);
    assert!(decode.done());
    let load = decode.finish().expect("no helper failed");
    assert_eq!(
        (&load.suffix.unread[..], &load.suffix.disputed[..]),
        (&[0][..], &[0][..])
    );
}

#[test]
fn a_refused_reservation_of_a_dropped_repeat_leaves_the_decode_running() {
    use super::checkpoint::CHUNKS_REFUSED;
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    let torn = chunk_torn(&units[2]);
    let refused = |decode: &mut SlotDecode, first: usize, units: &[Unit]| {
        CHUNKS_REFUSED.with(|cell| cell.set(true));
        land(decode, first, units);
        CHUNKS_REFUSED.with(|cell| cell.set(false));
    };
    let mut decode = decode_over(units.len(), no_suffix(), &[]);
    land(&mut decode, 3, &units[3..]);
    refused(&mut decode, 3, &units[3..]);
    land(&mut decode, 0, &units[..2]);
    land(&mut decode, 2, std::slice::from_ref(&torn));
    refused(&mut decode, 2, std::slice::from_ref(&torn));
    assert!(!decode.done(), "the window waits for its second read");
    let again = Reread::Units { first: 2, count: 1 };
    assert_eq!(decode.take_reread(|_, _| true), Some(again));
    land(&mut decode, 2, std::slice::from_ref(&torn));
    assert!(decode.done());
    let (damage, load) = damaged(decode.finish().expect("no repeat fails the decode"));
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[2][..], &[][..])
    );
    assert_eq!(load, GuardedLoad::Warm(canonical(outside(&entries, 2))));
}

#[test]
fn a_repeat_behind_the_issued_reread_is_taken_for_the_second_read_of_its_range() {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    let torn = chunk_torn(&units[2]);
    let mut decode = decode_over(units.len(), no_suffix(), &[]);
    land(&mut decode, 0, &units[..2]);
    land(&mut decode, 3, &units[3..]);
    land(&mut decode, 2, std::slice::from_ref(&torn));
    let again = Reread::Units { first: 2, count: 1 };
    assert_eq!(decode.take_reread(|_, _| true), Some(again));
    land(&mut decode, 2, std::slice::from_ref(&torn));
    land(&mut decode, 2, &units[2..3]);
    assert!(decode.done());
    let (damage, _) = damaged(decode.finish().expect("no helper failed"));
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[2][..], &[][..]),
        "the decode names a read by its range, so the repeat stands for the second read"
    );
}

#[test]
fn a_unit_that_its_first_read_verified_and_its_second_read_fails_is_unread() {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    let mut decode = decode_over(units.len(), no_suffix(), &[]);
    land(&mut decode, 0, &units[..1]);
    let torn = header_torn(&units[1]);
    land(&mut decode, 1, &[torn.clone(), units[2].clone()]);
    land(&mut decode, 3, &units[3..]);
    let again = Reread::Units { first: 1, count: 2 };
    assert_eq!(decode.take_reread(|_, _| true), Some(again));
    land(&mut decode, 1, &[torn, chunk_torn(&units[2])]);
    assert_eq!(
        decode.take_reread(|_, _| true),
        None,
        "one second read a window"
    );
    assert!(decode.done());
    let load = decode.finish().expect("no helper failed");
    assert!(!load.installable());
    let (damage, load) = damaged(load);
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[1][..], &[2][..]),
        "unit 2 fails on the second read alone"
    );
    let rest = outside(&entries, 1);
    let rest = rest
        .into_iter()
        .filter(|entry| outside(&entries, 2).contains(entry));
    assert_eq!(load, GuardedLoad::Warm(canonical(rest.collect())));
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

fn cause_of(bytes: &[u8], lsn: u64) -> BlockHole {
    let (mut unit, atomic) = (bytes.to_vec(), BlockWrite::Atomic);
    let opened = super::delta::open(
        Crc32c::detect(),
        atomic,
        block(lsn),
        SESSION,
        &mut unit,
        Vec::new(),
    );
    opened.map(|_| ()).expect_err("the image fails its checks")
}

#[test]
fn a_first_hole_takes_its_class_from_two_reads_of_equal_bytes_alone() {
    let (entries, units, written) = removals(1);
    let medium = written[0].to_vec();
    let failing = [
        chunk_torn(&written[0]).to_vec(),
        torn_at(&written[0], UNIT_LEN - 2).to_vec(),
        header_torn(&written[0]).to_vec(),
        misread(&medium),
        vec![0x11; UNIT_LEN],
    ];
    let unwritten: [&[u8]; 2] = [&[0; UNIT_LEN], &[0; UNIT_LEN]];
    for certified in [0, 1] {
        let behind = if certified == 0 { 2 } else { 1 };
        for (at, first) in failing.iter().enumerate() {
            for (to, second) in failing.iter().chain([&medium]).enumerate() {
                let what = format!("certified {certified}, image {at} and then image {to}");
                let block: [&[u8]; 2] = [first, second];
                let reads: [(u64, &[&[u8]]); 2] = [(0, &block), (1, &unwritten)];
                let (load, issues) = read_by_read(&units, (certified, 2), &reads);
                assert_eq!(issues, [2, behind], "{what}");
                let report = &load.suffix;
                let kept = super::checkpoint_tests::loaded(load.clone().load());
                assert!(
                    kept.contains(&entries[0]),
                    "{what}: no read's records apply"
                );
                let cause = match at == to {
                    true => cause_of(first, 0),
                    false => BlockHole::Unread,
                };
                let hole = Hole { lsn: 0, cause };
                let (damage, tails) = match certified {
                    0 => (vec![], vec![hole]),
                    _ => (vec![hole], vec![]),
                };
                assert_eq!((&report.damage, &report.tails), (&damage, &tails), "{what}");
                let unread = if at == to { vec![] } else { vec![0] };
                assert_eq!(
                    (&report.unread, report.missed),
                    (&unread, unread.len() as u64),
                    "{what}"
                );
                assert_eq!(load.installable(), at == to && certified == 0, "{what}");
            }
        }
    }
}

#[test]
fn a_misread_of_either_issue_of_the_read_that_holds_the_suffix_end_leaves_each_changed_block_unread()
 {
    let (entries, units, written) = removals(1);
    let kept: Vec<_> = entries[1..].to_vec();
    let read_of = |behind: &[u8]| [&written[0][..], behind].concat();
    let unwritten = vec![0; UNIT_LEN];
    let earlier_lap = written[0].to_vec();
    for certified in [0, 1] {
        for (what, behind, elsewhere) in [
            ("unwritten", &unwritten, &earlier_lap),
            ("an earlier lap", &earlier_lap, &unwritten),
        ] {
            let what = format!("certified {certified}, {what} behind the end");
            let medium = read_of(behind);
            let ended = issued(&units, (certified, 2), &[&medium, &medium]);
            let tail = Hole {
                lsn: 1,
                cause: BlockHole::Header(header_of(behind, 1)),
            };
            assert_eq!(ended.suffix.tails, [tail], "{what}, control");
            assert!(ended.installable(), "{what}, control");
            let warm = GuardedLoad::Warm(canonical(kept.clone()));
            assert_eq!(whole(ended), warm, "{what}, control");

            for (lie, other, unread) in [
                ("misread", misread(&medium), &[0, 1][..]),
                ("misdirected", read_of(elsewhere), &[1][..]),
            ] {
                for order in [[&medium, &other], [&other, &medium]] {
                    let load = issued(&units, (certified, 2), &[order[0], order[1]]);
                    assert_eq!(
                        (&load.suffix.unread[..], load.suffix.missed),
                        (unread, unread.len() as u64),
                        "{what}, one {lie} issue"
                    );
                    assert_eq!(
                        load.suffix.first_missed,
                        unread.first().copied(),
                        "{what}, one {lie} issue: the lowest block that its two reads leave unread"
                    );
                    assert!(!load.installable(), "{what}, one {lie} issue");
                }
            }
        }
    }
}

#[test]
fn a_block_that_its_first_read_verified_and_its_second_read_opens_and_fails_its_records_is_unread()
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

/// Each `reads` entry pairs a read's first LSN with the bytes of its first issue and of each requested reissue, in
/// order. The returned vector holds the number of issues the decode consumed from each entry.
pub(super) fn read_by_read(
    units: &[Unit],
    bounds: (u64, u64),
    reads: &[(u64, &[&[u8]])],
) -> (SlotLoad, Vec<usize>) {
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
    assert!(decode.done());
    (decode.finish().expect("no helper failed"), next)
}

pub(super) fn issued_by_read(
    units: &[Unit],
    bounds: (u64, u64),
    reads: &[(u64, &[&[u8]])],
) -> SlotLoad {
    let (load, next) = read_by_read(units, bounds, reads);
    for (at, (lsn, issues)) in reads.iter().enumerate() {
        let supplied = issues.len();
        assert_eq!(
            next[at], supplied,
            "read {lsn}: the decode requests each of the {supplied} supplied issues"
        );
    }
    load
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
    for (what, first, second) in [
        ("sealed and then torn", &sealed, &torn),
        ("torn and then sealed", &torn, &sealed),
    ] {
        let load = issued(&units, (0, 1), &[first, second]);
        assert_eq!(
            (&load.suffix.unread[..], load.suffix.missed),
            (&[0][..], 1),
            "{what}"
        );
        assert!(!load.installable(), "{what}");
    }
}

#[test]
fn a_block_of_the_other_encoding_behind_an_earlier_hole_in_a_read_of_its_own_takes_its_own_second_read()
 {
    let (entries, units, written) = removals(2);
    let hole = chunk_torn(&written[0]);
    let record = Record::Remove {
        identity: identity_of(&entries[1]),
        cause: Cause::Evict,
    };
    let sealed = packed_sectored_at(block(1), 1, std::slice::from_ref(&record))[0].to_vec();
    let mut torn = sealed.clone();
    torn[UNIT_LEN / 2] ^= 1;
    let ahead: [&[u8]; 2] = [&hole[..], &hole[..]];
    for (what, second, other, unread) in [
        ("alike", &sealed, &[1][..], &[][..]),
        ("torn on its second read", &torn, &[][..], &[1][..]),
    ] {
        let behind: [&[u8]; 2] = [&sealed, second];
        let reads: [(u64, &[&[u8]]); 2] = [(0, &ahead), (1, &behind)];
        let (load, issues) = read_by_read(&units, (1, 2), &reads);
        assert_eq!(issues, [2, 2], "{what}: each read is issued twice");
        assert_eq!(
            (&load.suffix.other[..], &load.suffix.unread[..]),
            (other, unread),
            "{what}"
        );
        assert!(!load.installable(), "{what}");
    }
}

#[test]
fn a_record_of_three_blocks_whose_first_block_stands_in_a_read_of_its_own_has_each_of_its_reads_issued_twice()
 {
    let (_, units) = hundred();
    let past = wide(limits().slot_count, 8, 1400);
    let record = packed(0, &[Record::Insert(past)]);
    assert_eq!(record.len(), 3, "the insert spans three blocks");
    let first = record[0].to_vec();
    let rest: Vec<u8> = record[1..].iter().flat_map(|unit| unit.to_vec()).collect();
    let content = Hole {
        lsn: 2,
        cause: BlockHole::Content,
    };
    let other = chunk_torn(&record[0]).to_vec();
    for (what, again, unread) in [
        ("alike", &first, &[][..]),
        ("the first block differs", &other, &[0][..]),
    ] {
        let ahead: [&[u8]; 2] = [&first, again];
        let behind: [&[u8]; 2] = [&rest, &rest];
        let reads: [(u64, &[&[u8]]); 2] = [(0, &ahead), (1, &behind)];
        let (load, issues) = read_by_read(&units, (0, 3), &reads);
        assert_eq!(
            issues,
            [2, 2],
            "{what}: the read of each block the record check read"
        );
        assert_eq!(
            (&load.suffix.damage[..], &load.suffix.unread[..]),
            (&[content][..], unread),
            "{what}: the check fails in block 2, whose two reads agree"
        );
        assert!(!load.installable(), "{what}");
    }
}

#[test]
fn a_failed_record_check_in_one_read_and_a_block_behind_it_in_a_read_issued_twice_keep_their_own_classes()
 {
    let (entries, units) = hundred();
    let past = wide(limits().slot_count, 8, 1);
    let failing = packed(0, &[Record::Insert(past)]);
    assert_eq!(failing.len(), 1, "the insert fills one block");
    let record = Record::Remove {
        identity: identity_of(&entries[1]),
        cause: Cause::Evict,
    };
    let sealed = packed_sectored_at(block(1), 1, std::slice::from_ref(&record))[0].to_vec();
    let mut torn = sealed.clone();
    torn[UNIT_LEN / 2] ^= 1;
    let content = Hole {
        lsn: 0,
        cause: BlockHole::Content,
    };
    let ahead: [&[u8]; 2] = [&failing[0][..], &failing[0][..]];
    for (what, second, other, unread) in [
        ("alike", &sealed, &[1][..], &[][..]),
        ("the block behind differs", &torn, &[][..], &[1][..]),
    ] {
        let behind: [&[u8]; 2] = [&sealed, second];
        let reads: [(u64, &[&[u8]]); 2] = [(0, &ahead), (1, &behind)];
        let (load, issues) = read_by_read(&units, (0, 2), &reads);
        assert_eq!(issues, [2, 2], "{what}");
        assert_eq!(&load.suffix.damage[..], &[content][..], "{what}");
        assert_eq!(
            (&load.suffix.other[..], &load.suffix.unread[..]),
            (other, unread),
            "{what}"
        );
        assert!(!load.installable(), "{what}");
    }
}

#[test]
fn unit_0_whose_second_read_fails_another_check_than_its_first_is_unread_and_raises_unreadable() {
    let (entries, units) = hundred();
    let mut decode = decode_over(units.len(), no_suffix(), &[]);
    land(&mut decode, 1, &units[1..]);
    land(&mut decode, 0, &[chunk_torn(&units[0])]);
    let again = Reread::Units { first: 0, count: 1 };
    assert_eq!(decode.take_reread(|_, _| true), Some(again));
    land(&mut decode, 0, &[header_torn(&units[0])]);
    assert_eq!(decode.take_reread(|_, _| true), None);
    assert!(decode.done());
    let load = decode.finish().expect("no helper failed");
    assert!(!load.installable());
    let (damage, load) = damaged(load);
    assert_eq!(damage.alarm(), LoadRefusal::Unreadable);
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[][..], &[0][..])
    );
    assert_eq!(
        load,
        GuardedLoad::Warm(canonical(entries)),
        "unit 0 holds the counts and no row"
    );
}

#[test]
fn a_replay_runs_once_whatever_the_second_reads_return() {
    let (entries, units, written) = removals(1);
    let unwritten: [&[u8]; 2] = [&[0; UNIT_LEN], &[0; UNIT_LEN]];
    let torn = chunk_torn(&written[0]);
    for (what, block, unread) in [
        ("one read of block 0", &[&written[0][..]][..], &[][..]),
        ("two reads that differ", &[&torn[..], &written[0][..]], &[0]),
    ] {
        REPLAYS.with(|replays| replays.set(0));
        let block: Vec<&[u8]> = block.iter().map(|image| &image[..]).collect();
        let behind = if unread.is_empty() { 2 } else { 1 };
        let reads: [(u64, &[&[u8]]); 2] = [(0, &block), (1, &unwritten)];
        let (load, issues) = read_by_read(&units, (1, 2), &reads);
        assert_eq!(REPLAYS.with(std::cell::Cell::get), 1, "{what}");
        assert_eq!(issues, [block.len(), behind], "{what}");
        assert_eq!(&load.suffix.unread[..], unread, "{what}");
        if unread.is_empty() {
            let kept = GuardedLoad::Warm(canonical(entries[1..].to_vec()));
            assert_eq!(whole(load), kept, "{what}: the block's removal applies");
        }
    }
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
            let counts = (load.slot_found, held);
            let replays = REPLAYS.with(std::cell::Cell::get);
            (counts, lost, (windows, released, replays), load.verdict)
        };
        let torn = chunk_torn(&units[2]);
        let other = torn_at(&units[2], UNIT_LEN - 2);
        assert_eq!(units.len(), 6, "{write:?}");
        assert_eq!(
            read(&units[2], &units[2]),
            ((100, 100), (0, 0), (6, 6, 1), Ok(())),
            "{write:?}: each unit read once"
        );
        assert_eq!(
            read(&torn, &units[2]),
            ((78, 78), (0, 1), (7, 6, 1), Ok(())),
            "{write:?}: unit 2 misread once"
        );
        assert_eq!(
            read(&torn, &torn),
            ((78, 78), (1, 0), (7, 6, 1), Ok(())),
            "{write:?}: unit 2 fails two reads alike"
        );
        assert_eq!(
            read(&torn, &other),
            ((78, 78), (0, 1), (7, 6, 1), Ok(())),
            "{write:?}: unit 2 fails two reads on other bytes"
        );
    }
}

#[test]
fn a_suffix_that_withholds_an_entry_is_read_once_more_and_holds_where_its_two_reads_differ() {
    let (_, units, ahead) = removals(1);
    let slot = 200;
    let a = wide(slot, 1 << 16, 1);
    let mut b = wide(slot, (1 << 16) + 64, 1);
    b.key[9] ^= 1;
    b.allocation += 1;
    assert_eq!((a.slot(), b.slot()), (slot, slot), "premise: one slot");
    let bystander = wide(slot + 1, (1 << 16) + 128, 1);
    let remove = |entry: &super::CaptureEntry| Record::Remove {
        identity: identity_of(entry),
        cause: Cause::Evict,
    };
    let (first, last) = (Record::Insert(a.clone()), Record::Insert(b.clone()));
    let one = |lsn: u64, record: &Record| {
        let packed = packed_at(block(lsn), [(lsn, record)]);
        assert_eq!(packed.len(), 1, "one block a record");
        packed[0].to_vec()
    };
    let read_of = |from: u64, middle: &Record| {
        [
            one(from, &first),
            one(from + 1, middle),
            one(from + 2, &last),
        ]
        .concat()
    };
    let (right, wrong) = (read_of(0, &remove(&a)), read_of(0, &remove(&bystander)));
    let both = [identity_of(&a), identity_of(&b)];
    for certified in [0, 3] {
        let whole = issued(&units, (certified, 3), &[&right]);
        assert_eq!(
            (&whole.suffix.withheld[..], &whole.suffix.excluded[..]),
            (&[][..], &[identity_of(&a)][..]),
            "certified {certified}, control: the removal excludes the first insert, and one read settles the load"
        );
        assert!(whole.installable(), "certified {certified}, control");

        let alike = issued(&units, (certified, 3), &[&wrong, &wrong]);
        assert_eq!(
            (&alike.suffix.withheld[..], &alike.suffix.unread[..]),
            (&both[..], &[][..]),
            "certified {certified}: two equal reads with no removal between the inserts withhold both"
        );
        assert_eq!(alike.suffix.missed, 0, "certified {certified}");

        let differing = issued(&units, (certified, 3), &[&wrong, &right]);
        assert_eq!(
            (&differing.suffix.unread[..], &differing.suffix.disputed[..]),
            (&[1][..], &[1][..]),
            "certified {certified}: the block whose two reads differ is unread"
        );
        assert_eq!(
            (differing.suffix.missed, differing.installable()),
            (1, false),
            "certified {certified}: the load holds for the unread block"
        );
    }

    let earlier = Suffix {
        session: SESSION,
        start: 0,
        certified: 1,
        end: 1,
    };
    let last = Suffix {
        session: SESSION,
        start: 1,
        certified: 1,
        end: 4,
    };
    let (right, wrong) = (read_of(1, &remove(&a)), read_of(1, &remove(&bystander)));
    let mut decode = chain_decode(&units, &[earlier, last]);
    decode.blocks(0, 1, ahead[0].to_vec());
    decode.blocks(1, 3, wrong);
    settle(&mut decode, None);
    assert_eq!(
        decode.take_reread(|_, _| true),
        Some(Reread::Blocks { lsn: 1, count: 3 }),
        "behind an earlier suffix: the second read is the read of the suffix that withholds"
    );
    decode.blocks(1, 3, right);
    settle(&mut decode, None);
    assert_eq!(
        decode.take_reread(|_, _| true),
        None,
        "behind an earlier suffix: the earlier suffix withholds nothing and is read once"
    );
    assert!(decode.done());
    let behind = decode.finish().expect("no helper failed");
    assert_eq!(
        (&behind.suffix.unread[..], &behind.suffix.disputed[..]),
        (&[2][..], &[2][..]),
        "behind an earlier suffix: the block whose two reads differ is unread"
    );
    assert_eq!(
        (behind.suffix.missed, behind.installable()),
        (1, false),
        "behind an earlier suffix: the load holds for the unread block"
    );
}

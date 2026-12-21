//! `SlotDecode` requests one reread when a unit fails its chunk check.

use super::checkpoint::*;
use super::checkpoint_tests::{
    SESSION, canonical, checkpoint, damaged, entries, limits, no_suffix, outside, routing, settle,
    whole,
};
use super::delta::{BlockHole, Cause, Record, identity_of};
use super::delta_replay::Hole;
use super::delta_tests::{block, packed_at, packed_sectored_at};
use super::{GuardedLoad, LoadRefusal};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;

type Unit = Box<[u8; UNIT_LEN]>;

fn decode_over(units: usize, prefix: Layout, ancestry: &[Suffix]) -> SlotDecode {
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

fn land(decode: &mut SlotDecode, first: usize, units: &[Unit]) {
    let bytes = units.iter().flat_map(|unit| unit.iter().copied()).collect();
    let job = decode.window(first as u32, units.len() as u32, bytes);
    settle(decode, Some(job));
}

fn chunk_torn(unit: &Unit) -> Unit {
    let mut torn = unit.clone();
    torn[UNIT_LEN - 1] ^= 1;
    torn
}

fn header_torn(unit: &Unit) -> Unit {
    let mut torn = unit.clone();
    torn[0] ^= 1;
    torn
}

#[test]
fn a_unit_that_fails_its_check_waits_for_a_second_read_that_decides_it() {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    assert!(units.len() >= 4, "a slot of several data units");
    let read = |second: &[Unit]| {
        let mut decode = decode_over(units.len(), no_suffix(), &[]);
        land(&mut decode, 0, &units[..2]);
        land(&mut decode, 3, &units[3..]);
        land(&mut decode, 2, &[chunk_torn(&units[2])]);
        let again = Reread::Units { first: 2, count: 1 };
        assert_eq!(decode.pending_reread(), Some(again));
        assert!(
            !decode.done(),
            "the unit's window waits for its second read"
        );
        assert_eq!(decode.take_reread(true), Some(again));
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

    for (what, second) in [
        ("another check", vec![header_torn(&units[2])]),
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
    assert_eq!(decode.take_reread(true), Some(again));
    land(&mut decode, 1, &units[1..3]);
    assert!(decode.done());
    let load = decode.finish().expect("no helper failed");
    assert_eq!(load.reread_units, 2);
    assert_eq!(whole(load), GuardedLoad::Warm(canonical(entries)));
}

fn removals(count: usize) -> (Vec<super::CaptureEntry>, Vec<Unit>, Vec<Unit>) {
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

fn suffix_decode(units: &[Unit], (certified, end): (u64, u64)) -> SlotDecode {
    let prefix = Layout {
        units: FIRST_SLOT_UNIT + end,
        ..no_suffix()
    };
    let ancestry = [Suffix {
        session: SESSION,
        start: 0,
        certified,
        end,
    }];
    let mut decode = decode_over(units.len(), prefix, &ancestry);
    land(&mut decode, 0, units);
    decode
}

fn feed(decode: &mut SlotDecode, lsn: u64, block: &[u8]) {
    decode.blocks(lsn, 1, block.to_vec());
    settle(decode, None);
}

fn confirm_rest(decode: &mut SlotDecode, blocks: &[Vec<u8>]) {
    while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(true) {
        assert_eq!(count, 1, "each block is its own read");
        feed(decode, lsn, &blocks[lsn as usize]);
    }
}

#[test]
fn a_first_hole_takes_its_class_from_the_second_read_of_its_block() {
    let (entries, units, written) = removals(1);
    let kept: Vec<_> = entries[1..].to_vec();
    let medium = [written[0].to_vec(), vec![0; UNIT_LEN]];
    let chunk = chunk_torn(&written[0]).to_vec();
    let header = header_torn(&written[0]).to_vec();
    let read = |certified: u64, second: &[u8], third: &[u8]| {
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
        assert_eq!(decode.take_reread(true), Some(again));
        feed(&mut decode, 0, second);
        if decode.pending_reread() == Some(again) {
            assert_eq!(decode.take_reread(true), Some(again));
            feed(&mut decode, 0, third);
        }
        confirm_rest(&mut decode, &medium);
        assert!(decode.done(), "certified {certified}");
        decode.finish().expect("no helper failed")
    };
    for certified in [0, 1] {
        let verified = read(certified, &medium[0], &medium[0]);
        let tail = Hole {
            lsn: 1,
            cause: BlockHole::Header(header_of(&medium[1], 1)),
        };
        assert_eq!(verified.suffix.tails, [tail], "certified {certified}");
        assert_eq!(verified.reread_tails, 1, "certified {certified}");
        assert!(verified.suffix.installable(), "certified {certified}");
        assert_eq!(
            whole(verified),
            GuardedLoad::Warm(canonical(kept.clone())),
            "certified {certified}: the removal in the block applies"
        );

        let alike = read(certified, &chunk, &chunk);
        let hole = Hole {
            lsn: 0,
            cause: BlockHole::Chunk,
        };
        let (damage, tails) = match certified {
            0 => (vec![], vec![hole]),
            _ => (vec![hole], vec![]),
        };
        assert_eq!(
            (
                &alike.suffix.damage,
                &alike.suffix.tails,
                alike.reread_tails
            ),
            (&damage, &tails, 0),
            "certified {certified}"
        );
        assert_eq!(alike.suffix.missed, 0, "certified {certified}");

        let another = read(certified, &header, &chunk);
        assert_eq!(
            (&another.suffix.unread[..], another.suffix.missed),
            (&[0][..], 1),
            "certified {certified}: a third read that fails another check than the second leaves the block unread"
        );
        assert!(!another.installable(), "certified {certified}");

        let settled = read(certified, &header, &medium[0]);
        assert!(settled.installable(), "certified {certified}");
        assert_eq!(
            whole(settled),
            GuardedLoad::Warm(canonical(kept.clone())),
            "certified {certified}: a third read that verifies loads the block"
        );
    }
}

/// Both reads of the unwritten block fail the same header check with different mismatch values. The tail records
/// the second value.
/// The stale block's two reads fail different header checks, and the decoder requests a third read of the range.
#[test]
fn a_misread_of_the_read_that_holds_the_suffix_end_takes_its_classes_from_two_reads_that_agree() {
    let (entries, units, written) = removals(1);
    let kept: Vec<_> = entries[1..].to_vec();
    let twice = |certified: u64, behind: &[u8]| {
        let medium = [&written[0][..], behind].concat();
        let misread: Vec<u8> = medium.iter().map(|byte| byte ^ 0x5A).collect();
        let mut decode = suffix_decode(&units, (certified, 2));
        decode.blocks(0, 2, misread.clone());
        settle(&mut decode, None);
        let again = Reread::Blocks { lsn: 0, count: 2 };
        assert_eq!(
            decode.take_reread(true),
            Some(again),
            "certified {certified}"
        );
        decode.blocks(0, 2, medium.clone());
        settle(&mut decode, None);
        (decode, medium, misread)
    };
    let finished = |mut decode: SlotDecode, certified: u64| {
        assert_eq!(decode.take_reread(true), None, "certified {certified}");
        assert!(decode.done(), "certified {certified}");
        decode.finish().expect("no helper failed")
    };
    let read = |certified: u64, behind: &[u8]| finished(twice(certified, behind).0, certified);
    let misread_of = |behind: &[u8]| -> Vec<u8> { behind.iter().map(|byte| byte ^ 0x5A).collect() };
    let unwritten = vec![0; UNIT_LEN];
    let stale = written[0].to_vec();
    for certified in [0, 1] {
        assert_ne!(
            header_of(&misread_of(&unwritten), 1),
            header_of(&unwritten, 1),
            "the two reads of the unwritten block find different bytes"
        );
        assert_eq!(
            std::mem::discriminant(&header_of(&misread_of(&unwritten), 1)),
            std::mem::discriminant(&header_of(&unwritten, 1)),
            "and fail the same header check"
        );
        let ended = read(certified, &unwritten);
        let tail = Hole {
            lsn: 1,
            cause: BlockHole::Header(header_of(&unwritten, 1)),
        };
        assert_eq!(ended.suffix.tails, [tail], "certified {certified}");
        assert_eq!(
            (ended.suffix.unread.len(), ended.suffix.missed),
            (0, 0),
            "certified {certified}"
        );
        assert_eq!(ended.reread_tails, 1, "certified {certified}");
        assert!(ended.installable(), "certified {certified}");
        assert_eq!(
            whole(ended),
            GuardedLoad::Warm(canonical(kept.clone())),
            "certified {certified}: the removal in the written block applies"
        );

        assert_ne!(
            std::mem::discriminant(&header_of(&misread_of(&stale), 1)),
            std::mem::discriminant(&header_of(&stale, 1)),
            "control: the two reads of the stale block fail different header checks"
        );
        let third = Reread::Blocks { lsn: 0, count: 2 };
        let (mut decode, medium, _) = twice(certified, &stale);
        assert_eq!(
            decode.take_reread(true),
            Some(third),
            "certified {certified}: a second read that fails another check is issued once more"
        );
        decode.blocks(0, 2, medium);
        settle(&mut decode, None);
        let settled = finished(decode, certified);
        let tail = Hole {
            lsn: 1,
            cause: BlockHole::Header(header_of(&stale, 1)),
        };
        assert_eq!(settled.suffix.tails, [tail], "certified {certified}");
        assert!(settled.installable(), "certified {certified}");
        assert_eq!(
            whole(settled),
            GuardedLoad::Warm(canonical(kept.clone())),
            "certified {certified}: the removal in the written block applies"
        );

        let (mut decode, _, misread) = twice(certified, &stale);
        assert_eq!(
            decode.take_reread(true),
            Some(third),
            "certified {certified}"
        );
        decode.blocks(0, 2, misread);
        settle(&mut decode, None);
        let another = finished(decode, certified);
        assert_eq!(
            (&another.suffix.unread[..], another.suffix.missed),
            (&[0, 1][..], 2),
            "certified {certified}: a third read that contradicts the second leaves its blocks unread"
        );
        assert!(!another.installable(), "certified {certified}");
    }
}

fn header_of(bytes: &[u8], lsn: u64) -> crate::storage::record::HeaderMismatch {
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
    let mut decode = suffix_decode(&units, (0, count as u64));
    for (lsn, block) in written.iter().enumerate() {
        feed(&mut decode, lsn as u64, &chunk_torn(block)[..]);
    }
    let mut rounds = 0;
    while let Some(Reread::Blocks { lsn, count }) = decode.take_reread(true) {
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

/// When both reads of a block above the certified end verify under the other block-write encoding, the reader
/// classifies the block as `other` and refuses installation. When the second read fails the same header check as the
/// first and fails the other encoding's chunk check, the block counts as unread.
#[test]
fn a_block_of_the_other_encoding_that_its_second_read_does_not_verify_is_unread() {
    let (entries, units, _) = removals(1);
    let record = Record::Remove {
        identity: identity_of(&entries[0]),
        cause: Cause::Evict,
    };
    let sealed = packed_sectored_at(block(0), 0, std::slice::from_ref(&record))[0].to_vec();
    let read = |second: &[u8], third: &[u8]| {
        let mut decode = suffix_decode(&units, (0, 1));
        feed(&mut decode, 0, &sealed);
        let again = Reread::Blocks { lsn: 0, count: 1 };
        assert_eq!(decode.take_reread(true), Some(again));
        feed(&mut decode, 0, second);
        if decode.take_reread(true) == Some(again) {
            feed(&mut decode, 0, third);
        }
        assert!(decode.done());
        decode.finish().expect("no helper failed")
    };
    let alike = read(&sealed, &sealed);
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
    let differs = read(&torn, &sealed);
    assert_eq!(
        (&differs.suffix.unread[..], differs.suffix.missed),
        (&[0][..], 1),
        "the third read contradicts the second"
    );
    assert!(!differs.installable());

    let settled = read(&torn, &torn);
    assert_eq!(
        (&settled.suffix.other[..], &settled.suffix.unread[..]),
        (&[][..], &[][..]),
        "two reads that fail both encodings name a hole"
    );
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

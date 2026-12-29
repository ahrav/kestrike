//! The tail pair under both block writes: a change a flush fills a block through copies that go home and to the
//! spare by turns, a record that does not fit closes its block, a block that closes at its spare goes home once
//! more ahead of the next block, a pair reads as its longer copy and a forked pair as none, a write that tears
//! or never lands costs no record that a persisted copy held, a home that fell back to an earlier copy breaks
//! the sequence at the next block, the replay reads a block through its pair as it reads a block sealed once,
//! and an earlier copy that lands again over a later one, which the pair's premise excludes, costs the parts
//! that the later copy added.

use super::super::delta::{Assembler, Cause, Record, UNIT_LEN, decode, identity_of, seal_under};
use super::super::delta_replay::{SuffixLoad, replay};
use super::super::delta_replay_tests::{limits, suffix};
use super::super::delta_tests::{SESSION, block, fed, packed, remove, shard, wide};
use super::super::sector::SECTOR;
use super::*;
use crate::failover::records::{FIRST_SLOT_UNIT, Layout};
use crate::storage::seeded::SplitMix64;

const WRITES: [BlockWrite; 2] = [BlockWrite::Atomic, BlockWrite::Sealed];

/// A PUT of `extents` extents that installs the entry of slot `slot` and excludes the identity of an entry that
/// no record of a history installs: a REPLACE, which takes 16 bytes of part header, 57 of its REMOVE half and 72
/// and 8 an extent of its INSERT half.
fn put(slot: usize, extents: usize) -> Record {
    Record::Replace {
        old: identity_of(&wide(1000 + slot, 7, 1)),
        cause: Cause::Evict,
        new: wide(slot, 1000 * slot as u64, extents),
    }
}

/// The copies a log under `write` queues for `records`, flushed behind each record whose index `flushes` names
/// and behind the last one: each copy with the count of records pushed ahead of its flush, and whether it ends
/// that flush.
fn copies(
    write: BlockWrite,
    records: &[Record],
    flushes: impl Fn(usize) -> bool,
) -> Vec<(BlockCopy, usize, bool)> {
    let (mut log, mut queued) = (TailPair::under(write, 0), Vec::new());
    for (at, record) in records.iter().enumerate() {
        let (kind, body) = record.body().unwrap();
        log.push(kind, &body);
        if flushes(at) || at + 1 == records.len() {
            log.flush();
            let count = log.queue.len();
            let flushed = log.queue.drain(..).enumerate();
            queued.extend(flushed.map(|(index, copy)| (copy, at + 1, index + 1 == count)));
            log.flush();
            assert!(
                log.queue.is_empty(),
                "a flush behind no record queues no copy"
            );
        }
    }
    queued
}

/// The block and the unit of each copy, in queue order.
fn places(queued: &[(BlockCopy, usize, bool)]) -> Vec<(u64, u64)> {
    let place = |(copy, ..): &(BlockCopy, usize, bool)| (copy.lsn, copy.place);
    queued.iter().map(place).collect()
}

/// The unit a write of `copy` carries under `write`.
fn unit_of(write: BlockWrite, copy: &BlockCopy) -> Box<[u8; UNIT_LEN]> {
    let mut unit = Box::new([0xa5; UNIT_LEN]);
    seal_under(
        Crc32c::detect(),
        write,
        block(copy.lsn),
        &copy.payload,
        &mut unit,
    );
    unit
}

/// A region of `units` units, each holding the block that the tenure of the session before sealed at its LSN.
fn stale(write: BlockWrite, units: u64) -> Vec<Box<[u8; UNIT_LEN]>> {
    let held = copies(write, &[put(99, 1)], |_| true).remove(0).0.payload;
    let unit = |lsn| {
        let (mut unit, mut earlier) = (Box::new([0; UNIT_LEN]), block(lsn));
        earlier.session = SESSION - 1;
        seal_under(Crc32c::detect(), write, earlier, &held, &mut unit);
        unit
    };
    (0..units).map(unit).collect()
}

/// The records a reader takes from `units` as the blocks from LSN 0 on, each from its pair, up to the first block
/// that neither unit of its pair holds.
fn read(write: BlockWrite, units: &[Box<[u8; UNIT_LEN]>]) -> Vec<Record> {
    let crc = Crc32c::detect();
    let (mut assembler, mut records) = (Assembler::default(), Vec::new());
    for (lsn, pair) in units.windows(2).enumerate() {
        let (expected, mut home, mut spare) = (block(lsn as u64), pair[0].clone(), pair[1].clone());
        let read = resolve(crc, write, expected, SESSION, &mut home[..], &mut spare[..]);
        let Ok(parts) = read else {
            break;
        };
        assembler.admit(&parts).unwrap();
        for part in parts {
            records.extend(fed(&mut assembler, part).unwrap());
        }
    }
    records
}

/// What a landing leaves of one sector of the unit a write goes to: the bytes the unit held, the write's, or
/// neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    Held,
    Written,
    Neither,
}

/// `held` behind a write of `write` that landed as `sectors` say; a sector of neither takes `noise`'s bytes.
fn landed(
    (held, write, noise): (&[u8; UNIT_LEN], &[u8; UNIT_LEN], &[u8; UNIT_LEN]),
    sectors: [Left; UNIT_LEN / SECTOR],
) -> Box<[u8; UNIT_LEN]> {
    let mut unit = Box::new(*held);
    for (at, left) in sectors.into_iter().enumerate() {
        let span = at * SECTOR..(at + 1) * SECTOR;
        match left {
            Left::Held => {}
            Left::Written => unit[span.clone()].copy_from_slice(&write[span]),
            Left::Neither => unit[span.clone()].copy_from_slice(&noise[span]),
        }
    }
    unit
}

/// Each of the 6,561 landings of one write over eight sectors.
fn every_landing() -> Vec<[Left; UNIT_LEN / SECTOR]> {
    let left = |code: usize, at: usize| {
        [Left::Held, Left::Written, Left::Neither][code / 3_usize.pow(at as u32) % 3]
    };
    let landing = |code| std::array::from_fn(|at| left(code, at));
    (0..3_usize.pow(8)).map(landing).collect()
}

/// The landing that leaves the unit as it stood and the one that leaves no sector of it or of the write.
fn two_landings() -> Vec<[Left; UNIT_LEN / SECTOR]> {
    vec![[Left::Held; 8], [Left::Neither; 8]]
}

/// The load the tree's replay gives of the blocks below LSN `end` that `read` hands it, over no checkpoint entry.
fn replayed(end: u64, read: &mut dyn FnMut(u64, &mut [u8; UNIT_LEN]) -> bool) -> SuffixLoad {
    let layout = Layout {
        units: FIRST_SLOT_UNIT + (1 << 20),
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let (reader, ancestry) = ((Crc32c::detect(), shard(), SESSION), [suffix(0, 0, end)]);
    replay(reader, (&layout, &limits()), Vec::new(), 0, &ancestry, read).unwrap()
}

/// Holds the tree's replay over `region`, a region of atomic blocks handed to it one block at a time as
/// [`resolve`] reads each from its pair, to the replay of `records` in blocks sealed once: both loads can be
/// installed, with the same entries and the same excluded identities. Returns the pairs' load and the LSNs of
/// the blocks read from their spares.
fn replays_as(region: &[Box<[u8; UNIT_LEN]>], records: &[Record]) -> (SuffixLoad, Vec<u64>) {
    let (once, end) = (packed(0, records), region.len() as u64 - 1);
    let sealed_once = replayed(end, &mut |lsn, unit| {
        *unit = once.get(lsn as usize).map_or([0; UNIT_LEN], |held| **held);
        true
    });
    let mut spares = Vec::new();
    let paired = replayed(end, &mut |lsn, unit| {
        let (crc, at, expected) = (Crc32c::detect(), lsn as usize, block(lsn));
        let (mut home, mut spare) = (*region[at], *region[at + 1]);
        let at_home = decode(crc, expected, SESSION, &home, Vec::new()).map(|parts| parts.len());
        let read = resolve(
            crc,
            BlockWrite::Atomic,
            expected,
            SESSION,
            &mut home,
            &mut spare,
        );
        let from_spare = read.is_ok_and(|parts| at_home.ok() != Some(parts.len()));
        *unit = *region[at + usize::from(from_spare)];
        spares.extend(from_spare.then_some(lsn));
        true
    });
    assert!(sealed_once.installable() && paired.installable());
    assert_eq!(paired.entries, sealed_once.entries);
    assert_eq!(paired.report.excluded, sealed_once.report.excluded);
    (paired, spares)
}

/// Holds the copies `queued` of `records`, sent in order under `write` over a region of an earlier tenure's
/// blocks, to the crash rule. Behind each persisted copy a read gives the first records pushed and no fewer than
/// before it, and behind a flush's last copy every record pushed ahead of that flush. A write that lands as one
/// of `landings` reads as its whole landing where it left the write's bytes and as no write at all otherwise.
/// Under the atomic write the tree's replay reads four landings of each write as well, through the pairs: the
/// whole one, the one that leaves no sector, the one of the first sector alone and the one of every sector but
/// the first.
fn crash_at_each_write(
    write: BlockWrite,
    records: &[Record],
    queued: &[(BlockCopy, usize, bool)],
    mut landings: impl FnMut() -> Vec<[Left; UNIT_LEN / SECTOR]>,
) {
    let last = queued.iter().map(|(copy, ..)| copy.place).max().unwrap();
    let mut region = stale(write, last + 2);
    let (mut noise, mut rng) = (Box::new([0; UNIT_LEN]), SplitMix64::new(11));
    noise
        .iter_mut()
        .for_each(|byte| *byte = rng.next_u64() as u8);
    let no_copy = read(write, &region).is_empty();
    assert!(no_copy, "an earlier tenure's block is no copy");
    let first = |at| [Left::Held, Left::Written][usize::from(at == 0)];
    let rest = |at| [Left::Held, Left::Written][usize::from(at != 0)];
    let judged: [[Left; UNIT_LEN / SECTOR]; 4] = [
        [Left::Written; 8],
        [Left::Neither; 8],
        std::array::from_fn(first),
        std::array::from_fn(rest),
    ];
    for (copy, pushed, ends) in queued {
        let (place, sent) = (copy.place as usize, unit_of(write, copy));
        let before = read(write, &region);
        let held = std::mem::replace(&mut region[place], sent.clone());
        let after = read(write, &region);
        assert_eq!(records.get(..after.len()), Some(&after[..]));
        assert!(before.len() <= after.len() && after.len() <= *pushed);
        let whole = !ends || after.len() == *pushed;
        assert!(
            whole,
            "a flush's last copy holds each record pushed ahead of it"
        );
        for (at, sectors) in judged.iter().copied().chain(landings()).enumerate() {
            region[place] = landed((&held, &sent, &noise), sectors);
            let expected = if region[place] == sent {
                &after
            } else {
                &before
            };
            let (lsn, unit) = (copy.lsn, copy.place);
            let read = read(write, &region);
            assert_eq!(
                &read, expected,
                "a copy of block {lsn} landed at unit {unit} as {sectors:?}"
            );
            if write == BlockWrite::Atomic && at < judged.len() {
                let _ = replays_as(&region, expected);
            }
        }
        region[place] = sent;
    }
}

#[test]
fn a_put_a_flush_fills_a_block_in_25_copies_by_turns_and_the_26th_opens_the_next_block() {
    // A PUT of one extent takes 153 bytes. Behind the 10 bytes ahead of its parts a block holds 3,970 bytes where
    // its write is atomic and 3,858 where seven of its sectors open with their write's identity: 25 PUTs take
    // 3,825 of them and a 26th would take 3,978.
    assert_eq!(WRITES.map(room_under), [3_980, 3_868]);
    let records: Vec<Record> = (0..26).map(|slot| put(slot, 1)).collect();
    for write in WRITES {
        let queued = copies(write, &records, |_| true);
        let by_turns = (0..25).map(|copy| (0, copy % 2)).chain([(1, 1)]);
        assert_eq!(places(&queued), by_turns.collect::<Vec<_>>());
        crash_at_each_write(write, &records, &queued, two_landings);
    }
}

#[test]
fn a_record_that_fits_the_open_block_whole_stays_in_it_and_one_that_does_not_closes_it() {
    // 24 PUTs of one extent leave an atomic block 298 bytes, 282 of them behind a part header, and a PUT of 19
    // extents has a body of 281 bytes and one of 20 extents a body of 289. They leave a sealed block 186 bytes,
    // 170 behind a part header, and a PUT of 5 extents has a body of 169 bytes and one of 6 a body of 177.
    for (write, widest) in WRITES.into_iter().zip([19, 5]) {
        let with = |extents| {
            let mut records: Vec<Record> = (0..24).map(|slot| put(slot, 1)).collect();
            records.push(put(24, extents));
            let queued = copies(write, &records, |_| true);
            crash_at_each_write(write, &records, &queued, two_landings);
            queued
        };
        let fits = (0..25).map(|copy| (0, copy % 2));
        assert_eq!(places(&with(widest)), fits.collect::<Vec<_>>());
        // HOME-LAST: the block's 24th copy stands at its spare, so the block goes home once more with the same
        // parts ahead of the next block's first copy.
        let closes = (0..24).map(|copy| (0, copy % 2)).chain([(0, 0), (1, 1)]);
        let queued = with(widest + 1);
        assert_eq!(places(&queued), closes.collect::<Vec<_>>());
        assert_eq!(queued[24].0.payload, queued[23].0.payload);
    }
}

#[test]
fn a_closing_copy_with_new_parts_goes_to_the_other_unit_than_the_copy_before_it() {
    // The 26th PUT closes a block of 25. With one copy queued, at home, the 24 PUTs that no copy holds go to the
    // spare first and home behind it; with two, the second at the spare, they go home at once.
    let records: Vec<Record> = (0..26).map(|slot| put(slot, 1)).collect();
    for write in WRITES {
        let one = copies(write, &records, |at| at == 0);
        assert_eq!(places(&one), [(0, 0), (0, 1), (0, 0), (1, 1)]);
        assert_eq!(one[1].0.payload, one[2].0.payload);
        crash_at_each_write(write, &records, &one, every_landing);
        let two = copies(write, &records, |at| at < 2);
        assert_eq!(places(&two), [(0, 0), (0, 1), (0, 0), (1, 1)]);
        assert_ne!(two[1].0.payload, two[2].0.payload);
        crash_at_each_write(write, &records, &two, every_landing);
    }
}

#[test]
fn a_pair_reads_as_its_longer_copy_wherever_it_stands_and_a_forked_pair_as_none() {
    let records: Vec<Record> = (0..3).map(|slot| put(slot, 1)).collect();
    for write in WRITES {
        let queued = copies(write, &records, |_| true);
        let [first, second, third] = [0, 1, 2].map(|at| unit_of(write, &queued[at].0));
        let foreign = stale(write, 1).remove(0);
        let parts = |home: &[u8; UNIT_LEN], spare: &[u8; UNIT_LEN]| {
            let (crc, expected, mut home, mut spare) = (Crc32c::detect(), block(0), *home, *spare);
            let read = resolve(crc, write, expected, SESSION, &mut home, &mut spare);
            read.map(|parts| parts.len())
        };
        assert_eq!(parts(&second, &third), Ok(3));
        assert_eq!(parts(&third, &second), Ok(3));
        assert_eq!(parts(&first, &foreign), Ok(1));
        assert_eq!(parts(&foreign, &second), Ok(2));
        assert!(matches!(
            parts(&foreign, &foreign),
            Err(BlockHole::Header(_))
        ));
        // A copy of the block whose second record is another PUT than the log's second.
        let other = [put(0, 1), put(9, 1)];
        let forked = unit_of(write, &copies(write, &other, |_| false)[0].0);
        assert_eq!(parts(&first, &forked), Ok(2));
        assert_eq!(parts(&second, &forked), Err(BlockHole::Content));
        assert_eq!(parts(&forked, &third), Err(BlockHole::Content));
    }
}

#[test]
fn a_write_that_tears_or_never_lands_costs_no_record_of_a_persisted_copy() {
    // A PUT of 100 extents takes 945 bytes, so four fill a block under either write: the fifth and the ninth PUT
    // each close a block whose fourth copy stands at its spare.
    let records: Vec<Record> = (0..9).map(|slot| put(slot, 100)).collect();
    for write in WRITES {
        let queued = copies(write, &records, |_| true);
        let first = [(0, 0), (0, 1), (0, 0), (0, 1), (0, 0)];
        let second = [(1, 1), (1, 2), (1, 1), (1, 2), (1, 1), (2, 2)];
        assert_eq!(places(&queued), [&first[..], &second[..]].concat());
        crash_at_each_write(write, &records, &queued, every_landing);
    }
}

#[test]
fn generated_histories_read_back_behind_a_crash_at_any_write_what_the_persisted_copies_held() {
    for (seed, write) in (0..96).zip(WRITES.into_iter().cycle()) {
        let mut rng = SplitMix64::new(seed);
        // One record in twelve is wider than a block, so its parts span two.
        let mut drawn = |slot: usize| {
            let wider = rng.below(12) == 0;
            let extents = if wider {
                500 + rng.below(200)
            } else {
                1 + rng.below(120)
            } as usize;
            let entry = wide(slot, 1000 * slot as u64, extents);
            match rng.below(3) {
                0 => Record::Insert(entry),
                1 => remove(&entry, Cause::Invalidate),
                _ => put(slot, extents),
            }
        };
        let records: Vec<Record> = (0..8 + seed as usize / 2).map(&mut drawn).collect();
        let odds = 1 + rng.below(4);
        let flushes: Vec<bool> = records.iter().map(|_| rng.below(odds) == 0).collect();
        let queued = copies(write, &records, |at| flushes[at]);
        let mut sampled = || {
            let mut landings = vec![[Left::Held; 8]];
            for _ in 0..24 {
                let left = |_| [Left::Held, Left::Written, Left::Neither][rng.below(3) as usize];
                landings.push(std::array::from_fn(left));
            }
            landings
        };
        crash_at_each_write(write, &records, &queued, &mut sampled);
    }
}

#[test]
fn a_home_that_fell_back_behind_the_next_blocks_first_copy_breaks_the_sequence_at_that_block() {
    // Nine PUTs of 100 extents, four a block. Block 0 closes at home with sequences 0 to 3, and block 1 opens at
    // unit 1 with sequence 4. A device that then gives unit 0 as an earlier write left it, the block's third copy
    // with sequences 0 to 2, has block 0 read as that copy, and block 1's first part does not continue it.
    let records: Vec<Record> = (0..9).map(|slot| put(slot, 100)).collect();
    for write in WRITES {
        let queued = copies(write, &records, |_| true);
        let units = [2, 5].map(|at| unit_of(write, &queued[at].0));
        let [mut home, mut spare, mut behind] = [*units[0], *units[1], *stale(write, 1)[0]];
        let (crc, mut next) = (Crc32c::detect(), spare);
        let mut assembler = Assembler::default();
        let first = resolve(crc, write, block(0), SESSION, &mut home, &mut spare).unwrap();
        assert_eq!(first.len(), 3);
        assembler.admit(&first).unwrap();
        for part in first {
            fed(&mut assembler, part).unwrap();
        }
        let second = resolve(crc, write, block(1), SESSION, &mut next, &mut behind).unwrap();
        assert_eq!(second[0].0.seq, 4);
        assert_eq!(assembler.admit(&second), Err(BlockHole::Content));
    }
}

#[test]
fn the_replay_reads_blocks_through_their_pairs_as_it_reads_the_same_records_in_blocks_sealed_once()
{
    // Twenty INSERTs of 96 to 120 bytes, twenty PUTs of 153 to 177 bytes that each replace one of them under a
    // slot of its own, and removals of the first of those PUTs' entries, a flush behind each record. The first
    // block takes the INSERTs and eleven PUTs in 3,963 of its 3,970 bytes, and the second block's copies go to
    // unit 1 and to unit 2 by turns from the record of index 31 on, so the log that stops behind the record of
    // index 48 has its second block's longer copy at the spare. Its 49 records leave the entries of slots 29 to
    // 39 and exclude 29 identities.
    let entry = |slot: usize| wide(slot, 1000 * slot as u64, 1 + slot % 4);
    let puts = (20..40).map(|slot| Record::Replace {
        old: identity_of(&entry(slot - 20)),
        cause: Cause::Evict,
        new: entry(slot),
    });
    let inserts = (0..20).map(|slot| Record::Insert(entry(slot)));
    let removals = (20..30).map(|slot| remove(&entry(slot), Cause::Invalidate));
    let records: Vec<Record> = inserts.chain(puts).chain(removals).collect();
    let atomic = BlockWrite::Atomic;
    let queued = copies(atomic, &records, |_| true);
    let stop = queued.iter().rposition(|(copy, ..)| copy.place != copy.lsn);
    let stop = stop.unwrap();
    assert_eq!(
        (queued[stop].0.lsn, queued[stop].0.place, queued[stop].1),
        (1, 2, 49)
    );
    let mut region = stale(atomic, 8);
    for (copy, ..) in &queued[..=stop] {
        region[copy.place as usize] = unit_of(atomic, copy);
    }
    let (paired, spares) = replays_as(&region, &records[..49]);
    assert_eq!(spares, [1]);
    assert_eq!(paired.entries, (29..40).map(entry).collect::<Vec<_>>());
    assert_eq!(paired.report.excluded.len(), 29);
}

#[test]
fn an_earlier_copy_that_lands_again_over_a_later_one_costs_the_parts_the_later_copy_added() {
    // What the premise of ALTERNATE excludes. Four PUTs, a flush behind each. With three copies landed, the
    // first copy's bytes at home again leave home one PUT and the spare two. With four landed, the second
    // copy's bytes at the spare again leave the spare two PUTs and home three.
    let records: Vec<Record> = (0..4).map(|slot| put(slot, 1)).collect();
    for write in WRITES {
        let queued = copies(write, &records, |_| true);
        let behind = |landed: usize, again: usize| {
            let mut region = stale(write, 3);
            for (copy, ..) in &queued[..landed] {
                region[copy.place as usize] = unit_of(write, copy);
            }
            assert_eq!(read(write, &region), records[..landed]);
            let late = &queued[again].0;
            region[late.place as usize] = unit_of(write, late);
            read(write, &region)
        };
        assert_eq!(behind(3, 0), records[..2]);
        assert_eq!(behind(4, 1), records[..3]);
    }
}

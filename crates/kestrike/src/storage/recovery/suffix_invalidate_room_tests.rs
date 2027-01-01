use std::collections::HashSet;

use super::capture::CaptureEntry;
use super::delta::{Cause, Record, UNIT_LEN, identity_of, name_of};
use super::delta_replay::{Fate, Seek};
use super::delta_replay_oracle::alike;
use super::delta_tests::{SESSION, remove, shard, wide};
use super::suffix::{SuffixLimits, SuffixLog, SuffixRefusal};
use super::suffix_tests::{layout, opened, take};
use crate::failover::records::Suffix;
use crate::storage::device::BlockWrite::{self, Atomic, Sealed};
use crate::storage::record::Crc32c;

const FLUSH_NS: u64 = 2_000_000;

/// The whole INVALIDATEs that a full block takes, by its write, by whether the log writes its removals short, and by
/// how far the session of each removed object lies behind the log's. `docs/sizing.md` states them for the kept blocks.
pub(crate) const INVALIDATES_A_BLOCK: [(BlockWrite, bool, u64, usize); 6] = [
    (Atomic, false, 0, 54),
    (Atomic, true, 0, 158),
    (Atomic, true, 2, 120),
    (Sealed, false, 0, 52),
    (Sealed, true, 0, 154),
    (Sealed, true, 2, 116),
];

/// The least and the most uploads of one extent that end in a full block where each evicts an object, a removal and an
/// insert each, by the same three.
pub(crate) const FILLS_A_BLOCK: [(BlockWrite, bool, u64, (usize, usize)); 6] = [
    (Atomic, false, 0, (23, 24)),
    (Atomic, true, 0, (32, 33)),
    (Atomic, true, 2, (30, 31)),
    (Sealed, false, 0, (22, 23)),
    (Sealed, true, 0, (31, 32)),
    (Sealed, true, 2, (29, 30)),
];

fn limits(uncertified: u64) -> SuffixLimits {
    SuffixLimits {
        flush_ns: FLUSH_NS as u32,
        queue_blocks: 32,
        oldest_ns: 1 << 40,
        uncertified,
        rest_ns: 10_000_000,
    }
}

fn short(j: u64, uncertified: u64, left: u64) -> SuffixLog {
    opened((limits(uncertified), j), (j - left, j), 0)
}

fn resident(n: usize) -> CaptureEntry {
    wide(n, n as u64, 1)
}

fn invalidated(log: &mut SuffixLog, now: u64, n: usize) -> Result<u64, SuffixRefusal> {
    log.append(now, &remove(&resident(n), Cause::Invalidate))
}

/// The expected PUT threshold is `5 * puts + min(32, j / 128) + 1` blocks.
#[test]
fn a_grant_and_a_removal_are_each_refused_from_the_block_at_which_the_invalidates_room_would_shrink()
 {
    let rows = [
        (65_539, 2_048, 1, 38, 39),
        (16_387, 2_048, 1, 38, 39),
        (16_387, 2_048, 23, 148, 149),
        (4_096, 256, 1, 38, 39),
        (1_027, 256, 1, 14, 15),
        (1_027, 256, 23, 124, 125),
        (257, 64, 1, 8, 9),
        (257, 64, 9, 48, 49),
        (127, 64, 1, 6, 7),
    ];
    for (j, uncertified, puts, door, hand) in rows {
        let row = format!("{j} blocks, {puts} PUTs");
        let admits = |left| short(j, uncertified, left).admits_puts(puts);
        assert_eq!((admits(door - 1), admits(door)), (false, true), "{row}");
        let removes = |left| short(j, uncertified, left).admits_removal(puts);
        assert_eq!((removes(hand - 1), removes(hand)), (false, true), "{row}");
    }
    let removes = |left| short(16_387, 2_048, left).admits_removal(0);
    assert_eq!((removes(33), removes(34)), (false, true), "no grant");
}

/// A step raises the reserved end within its margin of 128 blocks, or, where it certifies, wherever 256 blocks past
/// the head lie above that end. Over a region of 4,096 blocks both end at the same records: the last PUT finds 38
/// blocks left, and the INVALIDATEs take the 37 behind it. The reserved end stands at most 256 blocks past the head and
/// at most at the capacity, in a log that turns and in one that its region ends.
#[test]
fn a_region_takes_the_same_last_put_and_invalidates_however_early_a_step_raises_the_reserved_end() {
    const J: u64 = 4_096;
    const STEP: u64 = 256;
    for (turns, spent) in [
        (false, SuffixRefusal::Exhausted),
        (true, SuffixRefusal::Capacity),
    ] {
        for margin in [128, STEP] {
            let row = format!("turns {turns}, margin {margin}");
            let mut log = opened((limits(STEP), J), (0, STEP), 0);
            if turns {
                log.turns();
            }
            let (mut n, mut puts) = (0, None);
            let refused = loop {
                if puts.is_none() && !log.admits_puts(1) {
                    puts = Some(log.head());
                }
                let record = match puts {
                    None => log.append(0, &Record::Insert(resident(n))),
                    Some(_) => invalidated(&mut log, 0, n),
                };
                if let Err(refused) = record {
                    break refused;
                }
                n += 1;
                log.seal();
                while let Some((lsn, _)) = take(&mut log) {
                    log.written(lsn);
                }
                let (head, durable) = (log.head(), log.durable());
                let end = log.extension_at((head, durable), STEP, margin);
                log.certified(durable);
                if let Some(end) = end {
                    log.extend(end);
                }
                let end = log.recorded().end;
                assert!(end <= J && end <= head + STEP, "{row}: {end} at {head}");
            };
            assert_eq!(
                (puts, log.head(), refused),
                (Some(J - 37), J, spent),
                "{row}"
            );
        }
    }
}

#[test]
fn a_removal_refused_below_the_capacity_makes_a_step_due_that_reserves_its_room() {
    let mut log = opened((limits(256), 4_096), (0, 64), 0);
    assert_eq!(log.extension(256, 5), None, "premise: 64 blocks are left");
    assert!(!log.admits_removal(13), "65 blocks and one more, of 64");
    assert_eq!(log.extension(256, 5), Some(256));
    log.extend(256);
    assert!(log.admits_removal(13));
}

#[test]
fn a_block_of_invalidates_alone_waits_past_its_interval_only_while_the_door_is_shut_to_one_put() {
    let filled = |left| {
        let mut log = short(16_387, 2_048, left);
        assert!(invalidated(&mut log, 0, 1).is_ok() && invalidated(&mut log, 1, 2).is_ok());
        log
    };
    let sealed = |log: &mut SuffixLog, now| {
        let head = log.head();
        log.flush_due(now);
        log.head() - head
    };
    let mut log = short(127, 64, 5);
    assert!(invalidated(&mut log, 0, 1).is_ok());
    assert_eq!(log.due(), Some(FLUSH_NS), "a region that keeps no block");

    let mut log = filled(37);
    assert_eq!(log.due(), Some(u64::MAX), "no time wakes the writer");
    assert_eq!(sealed(&mut log, 1_000 * FLUSH_NS), 0);
    log.hasten(log.head());
    assert_eq!(sealed(&mut log, FLUSH_NS), 1, "a claim waits for the block");

    let mut log = filled(38);
    assert_eq!(log.due(), Some(FLUSH_NS));
    assert_eq!(sealed(&mut log, FLUSH_NS), 1, "one block ahead of the line");

    let mut log = filled(37);
    let insert = Record::Insert(resident(3));
    assert!(log.append(2, &insert).is_ok());
    assert_eq!(sealed(&mut log, FLUSH_NS), 1, "an upload's record is in it");

    let mut log = filled(37);
    let evicted = remove(&resident(3), Cause::Evict);
    assert!(log.append(2, &evicted).is_ok());
    assert_eq!(log.due(), Some(FLUSH_NS), "from the block's first record");
    assert!(invalidated(&mut log, 3, 4).is_ok());
    assert_eq!(log.due(), Some(FLUSH_NS), "the eviction is still in it");
    assert_eq!(sealed(&mut log, FLUSH_NS), 1);

    let mut log = opened((limits(2_048), 20_000), (19_970, 20_006), 6);
    log.turns();
    assert!(invalidated(&mut log, 0, 1).is_ok());
    assert_eq!(log.due(), Some(u64::MAX), "36 blocks to the capacity");
    log.covered(19_000);
    log.extend(20_500);
    assert_eq!(log.due(), Some(FLUSH_NS), "the capacity rose");
    assert_eq!(sealed(&mut log, FLUSH_NS), 1);
}

#[test]
fn the_kept_blocks_take_54_invalidates_each_and_158_or_120_in_the_short_form_and_a_replay_reads_each()
 {
    for (write, short_removals, back, a_block) in INVALIDATES_A_BLOCK {
        the_kept_blocks_take(write, short_removals, SESSION - back, a_block);
    }
}

#[test]
fn a_full_block_takes_22_to_24_uploads_that_each_evict_an_object_and_29_to_33_in_the_short_form() {
    const J: u64 = 16_387;
    const FILLS: usize = 6_400;
    let taken = FILLS_A_BLOCK.map(|(write, short_removals, back, _)| {
        let mut log = SuffixLog::under(short_removals);
        log.seals(write);
        let suffix = Suffix {
            session: SESSION,
            start: 0,
            certified: 0,
            end: J,
        };
        let own = (Crc32c::detect(), shard());
        assert!(log.open(own, (limits(2_048), &layout(J)), suffix, 0));
        // The uploads whose last byte stands in each block, and those that two blocks share.
        let (mut ended, mut shared, mut whole) = (Vec::new(), 0, 0);
        for n in 0..FILLS {
            let evicted = CaptureEntry {
                session: SESSION - back,
                ..resident(n)
            };
            let gone = log.append(0, &remove(&evicted, Cause::Evict));
            let (head, (_, open)) = (log.head(), log.queued());
            let stored = log.append(0, &Record::Insert(resident(FILLS + n)));
            assert!(gone.is_ok() && stored.is_ok(), "{n}: {gone:?}, {stored:?}");
            let rest = log.queued().1;
            if n == 0 {
                whole = rest - open;
            }
            shared += usize::from(log.head() > head && open > 0 && (1..whole).contains(&rest));
            ended.resize(log.last_block() as usize + 1, 0_usize);
            *ended.last_mut().expect("the upload's last block") += 1;
            while let Some((lsn, _)) = take(&mut log) {
                log.written(lsn);
            }
        }
        assert!(shared > 0, "{write:?}: a record goes on in the next block");
        ended.truncate(log.head() as usize);
        let least = ended.iter().copied().min().expect("full blocks");
        let most = ended.iter().copied().max().expect("full blocks");
        (write, short_removals, back, (least, most))
    });
    assert_eq!(taken, FILLS_A_BLOCK);
}

fn the_kept_blocks_take(write: BlockWrite, short_removals: bool, session: u64, a_block: usize) {
    const J: u64 = 16_387;
    const RESIDENTS: usize = 6_400;
    let resident = |n| CaptureEntry {
        session,
        ..resident(n)
    };
    let start = J - 39;
    let mut log = SuffixLog::under(short_removals);
    log.seals(write);
    let suffix = Suffix {
        session: SESSION,
        start,
        certified: start,
        end: J,
    };
    let own = (Crc32c::detect(), shard());
    assert!(log.open(own, (limits(2_048), &layout(J)), suffix, 0));
    let mut region = vec![[0_u8; UNIT_LEN]; J as usize];
    let written = |log: &mut SuffixLog, region: &mut [[u8; UNIT_LEN]]| {
        while let Some((lsn, unit)) = take(log) {
            region[(lsn % J) as usize] = *unit;
            log.written(lsn);
        }
    };
    let mut next = 0;
    while log.admits_removal(0) {
        let evicted = log.append(0, &remove(&resident(next), Cause::Evict));
        assert!(evicted.is_ok(), "{next}: {evicted:?}");
        written(&mut log, &mut region);
        next += 1;
    }
    assert_eq!(J - log.head(), 33, "the line with no grant");
    log.flush_due(FLUSH_NS);
    let (evictions, blocks) = (next, (J - log.head()) as usize);
    let refused = loop {
        let now = (next as u64) * 2 * FLUSH_NS;
        let gone = remove(&resident(next), Cause::Invalidate);
        if let Err(refused) = log.append(now, &gone) {
            break refused;
        }
        log.flush_due(now + FLUSH_NS);
        written(&mut log, &mut region);
        next += 1;
    };
    assert_eq!(refused, SuffixRefusal::Capacity);
    let taken = next - evictions;
    assert_eq!(
        taken / blocks,
        a_block,
        "{write:?}: {taken} INVALIDATEs in {blocks} blocks behind {evictions} evictions"
    );
    log.seal();
    written(&mut log, &mut region);
    assert_eq!((log.head(), log.durable()), (J, J));

    let base: Vec<_> = (0..RESIDENTS).map(resident).collect();
    let kept: HashSet<_> = base[next..].iter().map(|entry| entry.key).collect();
    let mut bounds = super::delta_replay_tests::limits();
    bounds.slot_count = RESIDENTS;
    let reader = (Crc32c::detect(), shard(), SESSION + 2);
    let (live, report, patch, _) = alike(
        write,
        reader,
        (&layout(J), &bounds, None),
        start,
        &[log.recorded()],
        |lsn, unit| {
            *unit = region[(lsn % J) as usize];
            true
        },
    )
    .expect("the region reads whole");
    assert!(report.installable(), "{report:?}");
    let mut seek = Seek::default();
    let left: HashSet<_> = (base.iter())
        .filter(|entry| patch.fate(&mut seek, &identity_of(entry), &entry.extents) == Fate::Kept)
        .map(|entry| entry.key)
        .collect();
    assert_eq!((live, left), (Vec::new(), kept));
    let long = report.excluded.iter().map(name_of);
    let read: HashSet<_> = long
        .chain(report.short.iter().map(|gone| gone.name))
        .collect();
    assert!(
        (base[..next].iter()).all(|gone| read.contains(&name_of(&identity_of(gone)))),
        "each removal is read"
    );
}

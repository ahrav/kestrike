//! A retired slot that service returns holds no right, and while admission is open a slot whose record is
//! needed returns only once the block naming it lies inside the durable prefix
//! (`storage::recovery::durable::reusable`).
//!
//! The first test runs on one thread over one storage and one simulated volume whose suffix log is open. A
//! published key is invalidated, which records a REMOVE, and a second live key is replaced by a FILL, which
//! records a REPLACE. For each of the two changes the test reads the LSN of the log's open block before the
//! change, `Pool::suffix_tail` after it, and the allocator's free units after every slot service: the services
//! that run while the volume's durable prefix has not passed that LSN, and the one that runs after the volume's
//! ticks persisted the block and published the prefix past it. The test passes when `suffix_tail` is one past
//! the position of the record's block (a position packs the LSN above its low `LSN_SHIFT` bits, so that is
//! `(lsn << LSN_SHIFT) + 1`), each service preserved the free-unit count while the durable prefix was at or
//! below the LSN, and the service
//! after it returned units.
//!
//! The control runs the same publication, invalidation and slot service on a tenure whose suffix never opened.
//! No record is needed there, `suffix_tail` stays 0, and the one slot service returns the units with no tick
//! between. A slot held in the first test is therefore held by its record's block, and not by a service that
//! returns nothing.
//!
//! Each test computes its observations into plain values, drops its fixtures, and only then asserts, so a
//! failed check ends in the test's own result line.

use std::sync::atomic::Ordering;

use crate::failover::records::Suffix;
use crate::index::ShardIndex;

use super::super::Storage;
use super::super::budget::WorkBudget;
use super::super::device::{BufferArena, PoolKind};
use super::super::publication_tests::{drain as serve, publish as fill};
use super::super::publish_tests::key;
use super::super::record::Crc32c;
use super::super::recovery::LSN_SHIFT;
use super::super::store_tests::shard;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{BUFFER, Device, ample_io, arena_with, writes};
use super::super::writable_tests::reserve;
use super::super::{IO_UNIT, ReceiveError};
use super::bootstrap_tests::tick;
use super::warm_sim::{SUFFIX_LIMITS, cold, layout, predecessor_session, storage, storage_bodied};

/// Each fixture record chunk holds `CHUNK` payload bytes.
const CHUNK: usize = 8192;

/// Opens `storage`'s suffix log under the tenure's session over `[0, 16)`, and returns whether admission opened.
fn open(storage: &Storage<TestPlatform>) -> bool {
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: 16,
    };
    let limits = (SUFFIX_LIMITS, &layout());
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), limits, own, 0));
    matches!(opened, Ok(true))
}

/// The allocator's free units.
fn free(storage: &Storage<TestPlatform>) -> u64 {
    let pool = storage.live_pool().unwrap();
    let mut access = pool.lock().unwrap();
    let free = access.tables().free_units();
    access.release();
    free
}

/// The durable prefix the volume's tick published.
fn prefix(dev: &Device<'_, '_>) -> u64 {
    dev.volume.journal_words.prefix.load(Ordering::Acquire)
}

/// The LSN of the suffix log's open block, read under the capture mutex.
fn head(storage: &Storage<TestPlatform>) -> u64 {
    storage.pool().capture_lock().unwrap().suffix.head()
}

/// Ticks until the suffix holds no record and the volume holds no delta write, and returns whether that came.
fn settle(storage: &Storage<TestPlatform>, dev: &mut Device<'_, '_>) -> bool {
    for _ in 0..256 {
        let idle = storage.pool().capture_lock().unwrap().suffix.idle();
        if idle && dev.volume.metadata.delta.is_none() {
            return true;
        }
        tick(&mut dev.volume, &dev.control);
    }
    false
}

/// Publishes a fill of `key(n)` with `body`, drops its lease and services both shards' fill tables, and returns
/// whether the fill published.
fn publish<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
    body: &[u8],
) -> bool {
    let published = fill(storage, dev, &key(n), body).is_ok();
    let serviced = (0..2).all(|shard| {
        let mut budget = WorkBudget::new(1 << 20);
        storage
            .service_fills(ShardIndex(shard), 8, &mut budget)
            .is_ok()
    });
    published && serviced
}

/// Invalidates `key(n)`, and returns whether the invalidation removed an entry.
fn invalidate(storage: &Storage<TestPlatform>, n: u8) -> bool {
    let mut budget = WorkBudget::new(1 << 20);
    storage
        .invalidate(&key(n), 4, &mut budget)
        .is_ok_and(|done| done.removed.is_some())
}

/// One change that removes a slot.
#[derive(Clone, Copy)]
enum Change {
    /// An invalidation of `key(n)`.
    Invalidate(u8),
    /// A fill of the live `key(n)` with forty bytes of the second value.
    Replace(u8, u8),
}

/// What one removing change showed.
#[derive(Debug)]
struct Removal {
    /// Whether the change was acknowledged.
    made: bool,
    /// The LSN of the log's open block before the change: the block the change's record goes to.
    lsn: u64,
    /// The durable prefix before the change.
    prefix_before: u64,
    /// `Pool::suffix_tail` after the change.
    tail: u64,
    /// The free units after the change and before any slot service.
    free_before: u64,
    /// The slot services that ran while the prefix had not passed `lsn`.
    held_services: u32,
    /// Those of them that left other free units than `free_before`, by number, with the units.
    early: Vec<(u32, u64)>,
    /// Whether the suffix drained, and the durable prefix then.
    settled: bool,
    prefix_after: u64,
    /// The free units after the slot service that followed.
    free_after: u64,
}

/// Makes `change`, services slots before every tick until the durable prefix passed the change's block, then
/// lets the suffix drain and services slots once more.
fn removal<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    change: Change,
) -> Removal {
    let lsn = head(storage);
    let prefix_before = prefix(dev);
    let made = match change {
        Change::Invalidate(n) => invalidate(storage, n),
        Change::Replace(n, value) => publish(storage, dev, n, &[value; 40]),
    };
    let tail = storage.pool().suffix_tail.load(Ordering::Acquire);
    let free_before = free(storage);
    let mut held_services = 0;
    let mut early = Vec::new();
    while prefix(dev) <= lsn && held_services < 64 {
        serve(storage);
        let now = free(storage);
        if now != free_before {
            early.push((held_services, now));
        }
        held_services += 1;
        tick(&mut dev.volume, &dev.control);
    }
    let settled = settle(storage, dev);
    let prefix_after = prefix(dev);
    serve(storage);
    Removal {
        made,
        lsn,
        prefix_before,
        tail,
        free_before,
        held_services,
        early,
        settled,
        prefix_after,
        free_after: free(storage),
    }
}

/// The premises of one removal under an open suffix, then what must hold of it.
fn check(what: &str, seen: &Removal) {
    assert!(seen.made, "premise: the {what} was acknowledged: {seen:?}");
    assert!(
        seen.prefix_before <= seen.lsn && seen.held_services >= 1,
        "premise: the {what}'s block was not durable when the first slot service ran: {seen:?}"
    );
    assert!(
        seen.settled && seen.prefix_after > seen.lsn,
        "premise: the ticks persisted the {what}'s block and published the prefix past it: {seen:?}"
    );
    assert_eq!(
        (seen.tail, &seen.early[..]),
        ((seen.lsn << LSN_SHIFT) + 1, &[][..]),
        "the {what} raised suffix_tail to one past its block's position, and no slot service returned the \
         removed slot's units before the durable prefix passed that block: {seen:?}"
    );
    assert!(
        seen.free_after > seen.free_before,
        "the slot service after the {what}'s block was durable returned the removed slot's units: {seen:?}"
    );
}

#[test]
fn a_slot_removed_under_an_open_suffix_returns_only_after_its_block_is_durable() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    let opened = open(&storage);

    let first = publish(&storage, &mut dev, 1, &[1; 40]) && settle(&storage, &mut dev);
    serve(&storage);
    let invalidated = removal(&storage, &mut dev, Change::Invalidate(1));

    let second = publish(&storage, &mut dev, 3, &[3; 40]) && settle(&storage, &mut dev);
    serve(&storage);
    let replaced = removal(&storage, &mut dev, Change::Replace(3, 0x33));

    drop(dev);
    drop(buffers);
    drop(storage);

    assert!(opened, "premise: the suffix log opened");
    assert!(
        first && second,
        "premise: both keys published and their INSERT blocks persisted: {first} {second}"
    );
    check("invalidation", &invalidated);
    check("replacement", &replaced);
}

#[test]
fn a_slot_removed_with_no_suffix_returns_at_the_next_slot_service() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);

    let published = publish(&storage, &mut dev, 1, &[1; 40]);
    serve(&storage);
    let free_before = free(&storage);
    let removed = invalidate(&storage, 1);
    let tail = storage.pool().suffix_tail.load(Ordering::Acquire);
    let free_removed = free(&storage);
    serve(&storage);
    let free_after = free(&storage);

    drop(dev);
    drop(buffers);
    drop(storage);

    assert!(published, "premise: the key published");
    assert!(
        removed,
        "premise: the unrecorded invalidation removed the entry"
    );
    assert_eq!(
        (tail, free_removed),
        (0, free_before),
        "with no suffix the removal records nothing and returns no units by itself"
    );
    assert!(
        free_after > free_before,
        "the next slot service returned the removed slot's units: {free_before} then {free_after}"
    );
}

/// `Uncounted` stores the optional refusal for each lend, the cumulative write-command count since the first lend began, sampled after each lend, and the fill extent's starting unit.
type Uncounted = (Vec<Option<ReceiveError>>, Vec<usize>, u64);

fn first_unit(storage: &Storage<TestPlatform>, slot: usize) -> u64 {
    storage.live_pool().unwrap().records()[slot]
        .locator()
        .start_unit()
}

fn lent_uncounted<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    buffers: &'a BufferArena<TestPlatform>,
    n: u8,
    payload: &[u8],
) -> Uncounted {
    let crc = Crc32c::detect();
    let mut fill = reserve(storage, &key(n), 0, payload.len()).expect("the fill reserves");
    let place = first_unit(storage, fill.id().slot_index());
    let first = fill.lends(&dev.volume).expect("the fill lends");
    let before = writes(&dev.control);
    let (mut held, mut answers, mut sent) = (Vec::new(), Vec::new(), Vec::new());
    let mut at = 0;
    while at < payload.len() {
        let end = (at + if at == 0 { first } else { CHUNK }).min(payload.len());
        let body = &payload[at..end];
        let mut packet = buffers.acquire(PoolKind::ReadResponse).unwrap();
        packet.bytes_mut()[IO_UNIT..IO_UNIT + body.len()].copy_from_slice(body);
        let piece = packet.source(IO_UNIT..IO_UNIT + body.len()).unwrap();
        let piece = piece.hold().unwrap();
        let offered = fill.lend(&mut dev.volume, piece, crc.checksum(body), &mut ample_io());
        answers.push(offered.err().map(|(_, refusal)| refusal));
        sent.push(writes(&dev.control) - before);
        held.push(packet);
        at = end;
    }
    fill.abort();
    for _ in 0..64 {
        tick(&mut dev.volume, &dev.control);
    }
    drop(held);
    serve(storage);
    (answers, sent, place)
}

const CHECKED_FIRST: ([Option<ReceiveError>; 5], [usize; 5]) =
    ([None, None, None, None, Some(ReceiveError::Owed)], [0; 5]);

/// With the suffix open, the durable prefix advances past the five-chunk object's REMOVE block. Slot service releases the object's units, and a second fill reuses them for five uncounted lends.
#[test]
fn a_fill_over_units_a_removal_above_the_certified_end_freed_sends_no_command_ahead_of_its_count() {
    let len = 2 * BUFFER as usize + 6000;
    let storage = storage_bodied(64, len);
    let buffers = arena_with(8, 9);
    let mut dev = cold(&storage, &buffers);
    let opened = open(&storage);
    dev.volume.lend_ahead(true);

    let lease = fill(&storage, &mut dev, &key(1), &vec![0x11; len]);
    let stood = (lease.as_ref().ok()).map(|lease| first_unit(&storage, lease.id().slot_index()));
    drop(lease);
    let first = stood.is_some() && settle(&storage, &mut dev);
    serve(&storage);
    let invalidated = removal(&storage, &mut dev, Change::Invalidate(1));
    let (answers, sent, place) = lent_uncounted(&storage, &mut dev, &buffers, 2, &vec![0x22; len]);

    drop(dev);
    drop(buffers);
    drop(storage);

    assert!(opened, "premise: the suffix log opened");
    assert!(
        first,
        "premise: the first object published and its INSERT block persisted"
    );
    check("invalidation", &invalidated);
    assert_eq!(
        Some(place),
        stood,
        "premise: the fill took the units that the removed object held"
    );
    assert_eq!(
        (&answers[..], &sent[..]),
        (&CHECKED_FIRST.0[..], &CHECKED_FIRST.1[..]),
        "no write command left behind a piece, and the piece behind the held segment was refused"
    );
}

fn fills<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    buffers: &'a BufferArena<TestPlatform>,
    n: u8,
    payload: &[u8],
) -> (Vec<Option<ReceiveError>>, Vec<usize>, u64) {
    let (answers, sent, _) = lent_uncounted(storage, dev, buffers, n, payload);
    (answers, sent, dev.volume.report().lends_checked)
}

const AHEAD: ([Option<ReceiveError>; 5], [usize; 5]) = ([None; 5], [0, 0, 0, 1, 2]);

#[test]
fn a_fill_sends_its_commands_ahead_once_the_certified_end_passes_each_returned_removal() {
    let len = 2 * BUFFER as usize + 6000;
    let storage = storage_bodied(64, len);
    let buffers = arena_with(8, 9);
    let mut dev = cold(&storage, &buffers);
    let opened = open(&storage);
    dev.volume.lend_ahead(true);
    let payload = vec![0x22; len];
    let mut shown = Vec::new();

    shown.push(fills(&storage, &mut dev, &buffers, 10, &payload));
    let first = publish(&storage, &mut dev, 1, &[1; 40]) && settle(&storage, &mut dev);
    let second = publish(&storage, &mut dev, 3, &[3; 40]) && settle(&storage, &mut dev);
    serve(&storage);
    let invalidated = removal(&storage, &mut dev, Change::Invalidate(1));
    shown.push(fills(&storage, &mut dev, &buffers, 11, &payload));
    let replaced = removal(&storage, &mut dev, Change::Replace(3, 0x33));
    dev.volume.certify_to(invalidated.lsn + 1);
    shown.push(fills(&storage, &mut dev, &buffers, 12, &payload));
    dev.volume.certify_to(replaced.lsn);
    shown.push(fills(&storage, &mut dev, &buffers, 13, &payload));
    dev.volume.certify_to(replaced.lsn + 1);
    shown.push(fills(&storage, &mut dev, &buffers, 14, &payload));
    dev.volume.certify_to(invalidated.lsn);
    shown.push(fills(&storage, &mut dev, &buffers, 15, &payload));

    drop(dev);
    drop(buffers);
    drop(storage);

    assert!(
        opened && first && second,
        "premise: the suffix opened and both keys published"
    );
    check("invalidation", &invalidated);
    check("replacement", &replaced);
    assert!(
        invalidated.lsn < replaced.lsn,
        "premise: the REPLACE's block lies behind the REMOVE's"
    );
    let ahead = |checked: u64| (AHEAD.0.to_vec(), AHEAD.1.to_vec(), checked);
    let held = |checked: u64| (CHECKED_FIRST.0.to_vec(), CHECKED_FIRST.1.to_vec(), checked);
    let expected = [ahead(0), held(1), held(2), held(3), ahead(3), ahead(3)];
    assert_eq!(
        shown, expected,
        "the answers, the commands behind each piece and the count of fills checked first: with nothing returned, \
         behind the REMOVE's return, with the end past the REMOVE alone, with the end at the REPLACE's block, \
         with the end past it, and behind a lower end"
    );
}

/// The delta blocks of a full-pool run's tenure: each of its fills seals an INSERT block and a REMOVE block.
const REGION: u64 = 640;

/// The blocks the certified end stands behind the durable prefix in a full-pool run.
const LAG: u64 = 5;

/// The fills a full-pool run counts, behind the ones that fill the pool.
const COUNTED: u32 = 100;

/// What the counted fills of a full-pool run showed.
#[derive(Debug)]
struct FullPool {
    /// Whether the suffix log opened, and what the storage answered the rest.
    opened: bool,
    rested: Result<(), crate::storage::RestRefused>,
    /// The counted fills that published.
    published: u32,
    /// The counted fills that found every returned removal below the certified end at their start.
    certain: u32,
    /// The evictions the counted fills' maintenance committed.
    evicted: u64,
    /// The most blocks the certified end stood behind the durable prefix at a counted fill's start.
    behind: u64,
}

/// The watermarks the host's plan composes for `config` under one PUT: a retired allowance of two largest
/// objects and one unit, a free-slot floor of one slot, each with `rest` above it, and the structural floor of
/// that allowance as the low-unit mark.
fn rested_marks(
    config: &crate::storage::StorageConfig,
    rest: crate::storage::Rest,
) -> crate::storage::VolumeWatermarks {
    use super::super::owner_fixture::{floor_marks, largest_charge};
    let marks = floor_marks(config, 1, 2 * largest_charge(config) + 1 + rest.units);
    crate::storage::VolumeWatermarks {
        min_free_slots: 1 + rest.slots,
        ..marks
    }
}

/// Fills a pool under [`rested_marks`] of six largest objects and six slots past its low-unit mark and counts
/// [`COUNTED`] further fills of a new key each. Every fill is followed by maintenance, by the ticks that
/// persist its blocks, by a certified end [`LAG`] blocks behind the durable prefix, and by maintenance again.
/// The storage rests the six where `rests`, above the three removals that [`LAG`] blocks hold, and nothing
/// otherwise.
fn full_pool(rests: bool) -> FullPool {
    let _region = super::warm_sim::regioned(REGION);
    let mut rest = crate::storage::Rest::NONE;
    let storage = super::warm_sim::storage_sized(65, |config| {
        rest = crate::storage::Rest {
            units: 6 * super::super::owner_fixture::largest_charge(config),
            slots: 6,
        };
        config.volume.maintenance = Some(rested_marks(config, rest));
    });
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: REGION,
    };
    let mut limits = SUFFIX_LIMITS;
    limits.uncertified = REGION;
    let opened = storage
        .with_suffix(|log| log.open((Crc32c::detect(), shard()), (limits, &layout()), own, 0));
    let rested = storage.rest_until_certified(match rests {
        true => rest,
        false => crate::storage::Rest::NONE,
    });
    dev.volume.lend_ahead(true);
    let maintain = |storage: &Storage<TestPlatform>| {
        for _ in 0..4 {
            let _ = storage.maintain(&mut WorkBudget::new(1 << 20));
        }
    };
    let mut seen = FullPool {
        opened: matches!(opened, Ok(true)),
        rested,
        published: 0,
        certain: 0,
        evicted: 0,
        behind: 0,
    };
    let (mut n, mut counted) = (0_u8, 0);
    while counted < COUNTED && n < u8::MAX {
        n += 1;
        let before = storage.maintain_totals().evicted;
        let certain = dev.volume.certain();
        let behind = prefix(&dev).saturating_sub(dev.volume.certified_to());
        let published = publish(&storage, &mut dev, n, &[n; 40]);
        maintain(&storage);
        let settled = settle(&storage, &mut dev);
        let end = prefix(&dev).saturating_sub(LAG);
        let certified = storage.with_suffix(|log| log.certified(end)).is_ok();
        dev.volume.certify_to(end);
        maintain(&storage);
        if before > 0 {
            counted += 1;
            seen.published += u32::from(published && settled && certified);
            seen.certain += u32::from(certain);
            seen.evicted += storage.maintain_totals().evicted - before;
            seen.behind = seen.behind.max(behind);
        }
    }
    drop(dev);
    drop(buffers);
    drop(storage);
    seen
}

/// A service that returned a removed slot at the durable prefix, with the certified end behind it, fails the
/// first assertion: every fill of the control run finds a returned removal above the certified end.
#[test]
fn a_full_pool_that_rests_its_removals_returns_them_below_the_certified_end_for_99_of_100_fills() {
    let rested = full_pool(true);
    let control = full_pool(false);

    for (run, seen) in [("rested", &rested), ("control", &control)] {
        assert!(
            seen.opened && seen.rested == Ok(()),
            "premise: the {run} run's suffix opened and its storage took its rest: {seen:?}"
        );
        assert!(
            seen.published == COUNTED && seen.evicted >= u64::from(COUNTED) - 10,
            "premise: each counted fill of the {run} run published into a pool at its low-unit mark, which \
             evicted for it: {seen:?}"
        );
        assert!(
            seen.behind >= LAG,
            "premise: the certified end stood {LAG} blocks behind the durable prefix in the {run} run: {seen:?}"
        );
    }
    assert!(
        rested.certain >= 99,
        "a pool that rests its removals returns each below the certified end, so a fill finds every returned \
         removal certified: {rested:?}"
    );
    assert!(
        control.certain <= 10,
        "the control: a pool that rests nothing returns each removal at the durable prefix, above the \
         certified end: {control:?}"
    );
}

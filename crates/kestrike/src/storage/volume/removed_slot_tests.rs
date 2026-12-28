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
use super::super::device::sim::{Captured, Media, SimControl};
use super::super::device::{Buffer, BufferArena, Operation, PoolKind};
use super::super::lookup::LookupError;
use super::super::lookup_tests::lookup;
use super::super::publication_tests::{drain as serve, publish as fill};
use super::super::publish_tests::{TRIES, budget, key};
use super::super::record::Crc32c;
use super::super::recovery::LSN_SHIFT;
use super::super::seeded::SplitMix64;
use super::super::store_tests::shard;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    BUFFER, Device, ample_io, arena_with, device_byte, matching, read_back, receive_all, writes,
};
use super::super::writable_tests::{admit, bytes, reserve};
use super::super::{IO_UNIT, MetadataOutcome, ReadStatus, ReceiveError, WritableFill};
use super::bootstrap_tests::tick;
use super::warm_sim::{
    SECOND, SUFFIX_LIMITS, Successor, block_unit, cold, layout, named, predecessor_session,
    regioned, restarted_on, shard_store_with, storage, storage_bodied, storage_sized, wall,
};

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

/// One full-pool run's shape.
#[derive(Clone, Copy)]
struct Run {
    /// Whether the storage rests what its watermarks hold; a run that rests nothing is the rule of a storage
    /// with a zero rest.
    rests: bool,
    /// The rest the watermarks hold, in largest objects and in slots.
    rest: usize,
    /// The counted fills, from the first number to below the second, behind which the certified end stands
    /// where it stood.
    stalled: (u32, u32),
    /// Whether the certified end passes the durable prefix behind the last fill.
    passes: bool,
}

/// One counted fill of a full-pool run.
#[derive(Debug, Clone, Copy)]
struct Filled {
    published: bool,
    /// Whether the fill found every returned removal below the certified end at its start.
    certain: bool,
    /// The units of retired objects that slot service had not returned behind the fill's maintenance.
    retired: u64,
}

/// What a full-pool run showed.
#[derive(Debug)]
struct FullPool {
    /// Whether the suffix log opened, and what the storage answered the rest.
    opened: bool,
    rested: Result<(), crate::storage::RestRefused>,
    /// The units of the rest the watermarks hold.
    rest: u64,
    fills: Vec<Filled>,
    /// The evictions the counted fills' maintenance committed.
    evicted: u64,
    /// The most blocks the certified end stood behind the durable prefix at a counted fill's start.
    behind: u64,
    /// The slots at rest behind the last fill, then each slot service call of four times the least allowance
    /// made behind a certified end that passed them all: the slots it returned and the steps it debited.
    resting: usize,
    turns: Vec<(usize, usize)>,
    allowance: usize,
    /// The free units and the retired units before the storage's close, the same two behind the slot
    /// services that followed it, and the conservation judge's refusal there.
    open: (u64, u64),
    closed: (u64, u64),
    fault: Option<String>,
}

impl FullPool {
    fn published(&self) -> usize {
        self.fills.iter().filter(|fill| fill.published).count()
    }

    /// The fills from `first` to below `end` that found every returned removal certified.
    fn certain(&self, first: usize, end: usize) -> usize {
        let fills = &self.fills[first..end];
        fills.iter().filter(|fill| fill.certain).count()
    }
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

/// The retired slots and the units of retired objects that slot service has not returned.
fn retired(storage: &Storage<TestPlatform>) -> (usize, u64) {
    let pool = storage.live_pool().unwrap();
    let mut access = pool.lock().unwrap();
    let tables = access.tables();
    let held = (tables.state.ledger.retired, tables.domain.retired_units);
    access.release();
    held
}

/// Fills a pool under [`rested_marks`] past its low-unit mark and counts [`COUNTED`] further fills of a new
/// key each. Every fill is followed by maintenance, by the ticks that persist its blocks, by a certified end
/// [`LAG`] blocks behind the durable prefix unless the fill is stalled, and by maintenance again. Behind the
/// last fill of a run that passes, the certified end passes the durable prefix and slot service runs until no
/// slot is retired. Then the storage closes.
fn full_pool(run: Run) -> FullPool {
    let _region = super::warm_sim::regioned(REGION);
    let mut rest = crate::storage::Rest::NONE;
    let storage = super::warm_sim::storage_sized(65, |config| {
        rest = crate::storage::Rest {
            units: run.rest as u64 * super::super::owner_fixture::largest_charge(config),
            slots: run.rest,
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
    let rested = storage.rest_until_certified(match run.rests {
        true => rest,
        false => crate::storage::Rest::NONE,
    });
    dev.volume.lend_ahead(true);
    let maintain = |storage: &Storage<TestPlatform>| {
        for _ in 0..4 {
            let _ = storage.maintain(&mut WorkBudget::new(1 << 20));
        }
    };
    let certify = |storage: &Storage<TestPlatform>, dev: &mut Device<'_, '_>, end: u64| {
        let certified = storage.with_suffix(|log| log.certified(end)).is_ok();
        dev.volume.certify_to(end);
        certified
    };
    let (mut fills, mut evicted, mut behind) = (Vec::new(), 0, 0);
    let mut n = 0_u8;
    while fills.len() < COUNTED as usize && n < u8::MAX {
        n += 1;
        let before = storage.maintain_totals().evicted;
        let certain = dev.volume.certain();
        let stood = prefix(&dev).saturating_sub(dev.volume.certified_to());
        let published = publish(&storage, &mut dev, n, &[n; 40]);
        maintain(&storage);
        let settled = settle(&storage, &mut dev);
        let counted = fills.len() as u32;
        let stalled = before > 0 && (run.stalled.0..run.stalled.1).contains(&counted);
        let end = prefix(&dev).saturating_sub(LAG);
        let certified = stalled || certify(&storage, &mut dev, end);
        maintain(&storage);
        if before > 0 {
            fills.push(Filled {
                published: published && settled && certified,
                certain,
                retired: retired(&storage).1,
            });
            evicted += storage.maintain_totals().evicted - before;
            behind = behind.max(stood);
        }
    }
    let resting = retired(&storage).0;
    let allowance = 4 * storage.service_minimum();
    let passed = prefix(&dev);
    let _ = run.passes && certify(&storage, &mut dev, passed);
    let mut turns = Vec::new();
    while run.passes && retired(&storage).0 > 0 && turns.len() < 64 {
        let before = retired(&storage).0;
        let mut budget = WorkBudget::new(allowance);
        let _ = storage.certify(&mut WorkBudget::new(1 << 10));
        let _ = storage.service(&mut budget);
        let returned = before - retired(&storage).0;
        turns.push((returned, allowance - budget.remaining()));
    }
    let open = (free(&storage), retired(&storage).1);
    storage.close();
    for _ in 0..8 {
        let _ = storage.certify(&mut WorkBudget::new(1 << 10));
        let _ = storage.service(&mut WorkBudget::new(1 << 10));
    }
    let closed = (free(&storage), retired(&storage).1);
    let fault = super::super::claim_exit_tests::judged(&storage).err();
    let fault = fault.map(|fault| format!("{fault:?}"));
    drop(dev);
    drop(buffers);
    drop(storage);
    FullPool {
        opened: matches!(opened, Ok(true)),
        rested,
        rest: rest.units,
        fills,
        evicted,
        behind,
        resting,
        turns,
        allowance,
        open,
        closed,
        fault,
    }
}

/// The premises of a full-pool run.
fn full(run: &str, seen: &FullPool) {
    assert!(
        seen.opened && seen.rested == Ok(()),
        "premise: the {run} run's suffix opened and its storage took its rest: {seen:?}"
    );
    assert!(
        seen.fills.len() == COUNTED as usize && seen.evicted >= u64::from(COUNTED) - 10,
        "premise: the {run} run counted {COUNTED} fills into a pool at its low-unit mark, which evicted for \
         them: {seen:?}"
    );
    assert!(
        seen.behind >= LAG,
        "premise: the certified end stood {LAG} blocks behind the durable prefix in the {run} run: {seen:?}"
    );
}

const STEADY: Run = Run {
    rests: true,
    rest: 6,
    stalled: (0, 0),
    passes: true,
};

/// A service that returned a removed slot at the durable prefix, with the certified end behind it, fails the
/// first assertion: every fill of the control run finds a returned removal above the certified end.
#[test]
fn a_full_pool_that_rests_its_removals_returns_them_below_the_certified_end_for_99_of_100_fills() {
    let rested = full_pool(STEADY);
    let control = full_pool(Run {
        rests: false,
        ..STEADY
    });

    full("rested", &rested);
    full("control", &control);
    let all = COUNTED as usize;
    assert_eq!(
        (rested.published(), control.published()),
        (all, all),
        "every counted fill of both runs published: {rested:?} {control:?}"
    );
    assert!(
        rested.certain(0, all) >= 99,
        "a pool that rests its removals returns each below the certified end, so a fill finds every returned \
         removal certified: {rested:?}"
    );
    assert!(
        control.certain(0, all) <= 10,
        "the control: a pool that rests nothing returns each removal at the durable prefix, above the \
         certified end: {control:?}"
    );
}

/// The certified end stands still behind the fills 30 to 59 of 100. A service that kept its removals at rest
/// there refuses fills at the retired allowance, where the control that rests nothing publishes each: the
/// case fails on the published count and on the retired units.
#[test]
fn a_certified_end_that_stands_still_gives_the_rest_up_at_the_durable_prefix_and_refuses_no_fill() {
    let stalled = Run {
        stalled: (30, 60),
        ..STEADY
    };
    let rested = full_pool(stalled);
    let control = full_pool(Run {
        rests: false,
        ..stalled
    });

    full("rested", &rested);
    full("control", &control);
    let all = COUNTED as usize;
    assert_eq!(
        (rested.published(), control.published()),
        (all, all),
        "a pool that rests refuses no fill that the pool with no rest publishes: {rested:?} {control:?}"
    );
    assert!(
        rested.certain(0, 30) >= 29,
        "premise: ahead of the standstill every fill found its returned removals certified: {rested:?}"
    );
    let most = rested.fills.iter().map(|fill| fill.retired).max();
    let largest = rested.rest / STEADY.rest as u64;
    assert!(
        most.is_some_and(|most| most >= rested.rest / 2 && most <= rested.rest + 3 * largest),
        "the retired units reach the rest and stay within three objects of it, so slot service returned the \
         removals behind it at the durable prefix: {most:?} of a rest of {}: {rested:?}",
        rested.rest
    );
    assert!(
        rested.certain(30, 60) < 30,
        "a return at the durable prefix lies above the certified end that stands still, and a fill behind it \
         finds that: {rested:?}"
    );
    assert!(
        rested.certain(80, all) == all - 80,
        "once the certified end has passed those returns, every fill finds its returned removals certified \
         again: {rested:?}"
    );
}

/// The certified end stands still behind the last 40 fills of both runs, so slots rest behind the last. One
/// run closes there: a service that left a slot at rest across the close, or returned one twice, fails the
/// unit counts or the conservation judge. The other rests 24 slots and its certified end then passes them
/// all at once: each slot service call returns no
/// more slots than the steps it debited pay for at [`SERVICE_PER_SLOT`](crate::storage::SERVICE_PER_SLOT)
/// each.
#[test]
fn a_close_with_slots_at_rest_returns_every_unit_and_a_certified_end_past_them_returns_within_each_allowance()
 {
    let at_rest = full_pool(Run {
        stalled: (60, COUNTED),
        passes: false,
        ..STEADY
    });
    let certified = full_pool(Run {
        rest: 24,
        stalled: (60, COUNTED),
        ..STEADY
    });

    full("stalled", &at_rest);
    full("certified", &certified);
    assert!(
        at_rest.resting >= 2,
        "premise: slots rest at the stop: {at_rest:?}"
    );
    let (free, retired) = at_rest.open;
    assert!(
        retired > 0,
        "premise: the slots at rest hold units: {at_rest:?}"
    );
    assert_eq!(
        (at_rest.closed, &at_rest.fault),
        ((free + retired, 0), &None),
        "the close returns every unit at rest to the free units, none stays retired, and the conservation \
         judge passes: {at_rest:?}"
    );

    let per_slot = crate::storage::SERVICE_PER_SLOT;
    let returned: usize = certified.turns.iter().map(|turn| turn.0).sum();
    assert!(
        certified.resting >= 2,
        "premise: slots rest behind the last fill: {certified:?}"
    );
    assert_eq!(
        returned, certified.resting,
        "the calls behind the certified end's passing return every slot at rest: {certified:?}"
    );
    assert!(
        (certified.turns.iter())
            .all(|&(slots, steps)| { slots * per_slot <= steps && steps <= certified.allowance }),
        "each call returns no more slots than the steps it debited fund, inside its allowance: {certified:?}"
    );
    assert_eq!(
        (certified.closed.1, &certified.fault),
        (0, &None),
        "the conservation judge passes behind the close: {certified:?}"
    );
}

/// The fixture's largest object charges one unit, so the watermarks of a rest of six stand at a low-unit mark
/// of 11 units over a floor of 2, a retired allowance of 9 over a floor of 1 and a free-slot floor of 7 over a
/// floor of 1. A storage that took a rest of 9 units would judge "has room" against a retired allowance of
/// zero, and one that took 7 slots against a free-slot floor of zero.
#[test]
fn a_storage_takes_the_rest_its_watermarks_hold_and_refuses_one_they_do_not_with_the_rest_it_held()
{
    use crate::storage::{Rest, RestRefused};
    let mut marks = None;
    let storage = super::warm_sim::storage_sized(65, |config| {
        let six = Rest { units: 6, slots: 6 };
        marks = Some(rested_marks(config, six));
        config.volume.maintenance = marks;
    });
    let rows = [
        (Rest { units: 6, slots: 6 }, true),
        (Rest { units: 8, slots: 6 }, true),
        (Rest { units: 9, slots: 6 }, false),
        (Rest { units: 6, slots: 7 }, false),
        (
            Rest {
                units: 10,
                slots: 0,
            },
            false,
        ),
        (Rest::NONE, true),
    ];
    let mut shown = Vec::new();
    let mut held = storage.rest();
    for (rest, taken) in rows {
        let answered = storage.rest_until_certified(rest);
        let expected = match taken {
            true => Ok(()),
            false => Err(RestRefused::Marks(marks)),
        };
        held = if taken { rest } else { held };
        shown.push((rest, answered == expected, storage.rest() == held));
    }
    drop(storage);

    assert_eq!(
        marks.map(|marks| (marks.low_units, marks.retired_units, marks.min_free_slots)),
        Some((11, 9, 7)),
        "premise: the fixture's watermarks of a rest of six"
    );
    assert!(
        shown.iter().all(|&(_, answered, held)| answered && held),
        "each rest with whether its answer and the rest the storage then held are the row's: {shown:?}"
    );
}

const BODIES: [usize; 2] = [20_000, 2 * BUFFER as usize + 6000];

const NAMES: u8 = 6;

const POOL: usize = 84;

const BLOCKS: u64 = 48;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Check {
    AtOnce,
    AtEnd,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Between {
    Nothing,
    Tick,
    Service,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Parting {
    Publish,
    Abort,
    Drop,
}

#[derive(Debug, Clone)]
enum Act {
    Put {
        name: u8,
        body: usize,
    },
    Lend {
        name: u8,
        body: usize,
        checks: [Check; 5],
        wrong: Option<usize>,
        between: [Between; 5],
        parting: Parting,
    },
    Invalidate(u8),
    Tick(u8),
    Service,
    Ask {
        lag: u64,
        taken: bool,
        at_once: bool,
    },
    Answer(u64),
}

#[derive(Debug)]
struct Plan {
    seed: u64,
    rests: bool,
    acts: Vec<Act>,
}

impl Plan {
    fn of(seed: u64) -> Self {
        let mut rng = SplitMix64::new(seed ^ 0x5E57_ED00_0695_0001);
        let rests = rng.below(2) == 1;
        let count = 8 + rng.below(7) as usize;
        let mut acts = vec![
            Act::Put {
                name: 1,
                body: BODIES[rng.below(2) as usize],
            },
            Act::Put {
                name: 2,
                body: BODIES[rng.below(2) as usize],
            },
            Act::Tick(8),
        ];
        for _ in 0..count {
            let name = 1 + rng.below(u64::from(NAMES)) as u8;
            let body = BODIES[rng.below(2) as usize];
            let act = match rng.below(20) {
                0..=2 => Act::Put { name, body },
                3..=8 => Act::Lend {
                    name,
                    body,
                    checks: std::array::from_fn(|_| match rng.below(8) {
                        0..=2 => Check::AtOnce,
                        3..=6 => Check::AtEnd,
                        _ => Check::Never,
                    }),
                    wrong: (rng.below(3) == 0).then(|| rng.below(5) as usize),
                    between: std::array::from_fn(|_| match rng.below(6) {
                        0 => Between::Tick,
                        1 => Between::Service,
                        _ => Between::Nothing,
                    }),
                    parting: [
                        Parting::Publish,
                        Parting::Publish,
                        Parting::Abort,
                        Parting::Drop,
                    ][rng.below(4) as usize],
                },
                9..=12 => Act::Invalidate(1 + rng.below(3) as u8),
                13..=17 => Act::Ask {
                    lag: [0, 0, 1, 3][rng.below(4) as usize],
                    taken: rng.below(4) != 0,
                    at_once: rng.below(2) == 1,
                },
                _ => Act::Answer(rng.next_u64()),
            };
            acts.push(act);
            if rng.below(2) == 1 {
                acts.push(Act::Tick([1, 2, 4, 8][rng.below(4) as usize]));
            }
            if rng.below(2) == 1 {
                acts.push(Act::Service);
            }
        }
        Self { seed, rests, acts }
    }
}

#[derive(Debug, Clone)]
struct Version {
    name: u8,
    bytes: Vec<u8>,
    place: (u64, u32),
    inserted: u64,
    removed: Option<(u64, usize)>,
}

#[derive(Debug, Clone, Copy)]
struct Ahead {
    place: (u64, u32),
    step: usize,
}

#[derive(Debug, Default, Clone, Copy)]
struct Marks {
    owed_above: bool,
    checked_first: bool,
    ahead_over_freed: bool,
    evicted: u64,
    replaced: u64,
    invalidated: u64,
    unplaced: u64,
    unpublished: u64,
}

fn overlap(a: (u64, u32), b: (u64, u32)) -> bool {
    a.0 < b.0 + u64::from(b.1) && b.0 < a.0 + u64::from(a.1)
}

fn pieces_of(len: usize, first: usize) -> Vec<std::ops::Range<usize>> {
    let mut pieces = Vec::new();
    let mut at = 0;
    while at < len {
        let end = (at + if at == 0 { first } else { CHUNK }).min(len);
        pieces.push(at..end);
        at = end;
    }
    pieces
}

fn history_storage() -> (Storage<TestPlatform>, crate::storage::Rest) {
    let mut rest = crate::storage::Rest::NONE;
    let storage = storage_sized(POOL, |config| {
        config.body_cap = BODIES[1];
        rest = crate::storage::Rest {
            units: 2 * super::super::owner_fixture::largest_charge(config),
            slots: 2,
        };
        config.volume.maintenance = Some(rested_marks(config, rest));
    });
    (storage, rest)
}

struct Live<'s, 'a> {
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    dev: Device<'s, 'a>,
    held: Vec<Buffer<'a>>,
    seed: u64,
    clock: usize,
    cut_at: usize,
    at_cut: Option<(u64, u64)>,
    versions: Vec<Version>,
    live: [Option<usize>; NAMES as usize + 1],
    filled: u32,
    ahead: Vec<Ahead>,
    stored: u64,
    answers: Vec<u64>,
    marks: Marks,
}

struct Lent<'h> {
    extent: std::ops::Range<u64>,
    place: (u64, u32),
    header: usize,
    pieces: &'h [std::ops::Range<usize>],
}

impl<'s, 'a> Live<'s, 'a> {
    fn step(&mut self) -> bool {
        self.clock += 1;
        if self.clock == self.cut_at {
            self.cut();
        }
        self.at_cut.is_some()
    }

    fn cut(&mut self) {
        self.at_cut = Some((prefix(&self.dev), head(self.storage)));
        let seed = self.seed ^ (self.cut_at as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let _ = self.dev.control.cut(seed);
    }

    fn ticks(&mut self, count: usize) {
        for _ in 0..count {
            tick(&mut self.dev.volume, &self.dev.control);
        }
        if self.dev.control.outstanding() == 0 {
            self.held.clear();
        }
    }

    fn quiet(&mut self) {
        for _ in 0..64 {
            if self.dev.control.outstanding() == 0 {
                break;
            }
            tick(&mut self.dev.volume, &self.dev.control);
        }
        assert_eq!(
            self.dev.control.outstanding(),
            0,
            "premise: every command ends within 64 ticks"
        );
        self.held.clear();
    }

    fn service_fills(&self) {
        for shard in 0..2 {
            let _ = self
                .storage
                .service_fills(ShardIndex(shard), 8, &mut WorkBudget::new(1 << 20));
        }
    }

    fn evictions(&mut self, lsn: u64, before: u64) {
        let evicted = self.storage.maintain_totals().evicted - before;
        if evicted == 0 {
            return;
        }
        let mut reader = self.storage.register().expect("a reader registers");
        let mut gone = 0;
        for name in 1..=NAMES {
            let Some(at) = self.live[name as usize] else {
                continue;
            };
            if matches!(
                lookup(&mut reader, &key(name), 4),
                Err(LookupError::Missing)
            ) {
                self.versions[at].removed = Some((lsn, self.clock));
                self.live[name as usize] = None;
                gone += 1;
            }
        }
        assert_eq!(
            gone, evicted,
            "premise: each eviction removed one key the history holds live"
        );
        self.marks.evicted += evicted;
    }

    fn service(&mut self) {
        let (lsn, before) = (head(self.storage), self.storage.maintain_totals().evicted);
        let _ = self.storage.maintain(&mut WorkBudget::new(1 << 20));
        self.evictions(lsn, before);
        serve(self.storage);
    }

    fn reserved(
        &mut self,
        name: u8,
        body: usize,
    ) -> Option<(WritableFill<'s, 'a, TestPlatform>, Vec<u8>)> {
        self.service_fills();
        self.filled += 1;
        let payload = bytes(body, self.seed ^ (u64::from(self.filled) << 16));
        let version = crate::storage::CacheVersion(self.filled.into());
        let (lsn, before) = (head(self.storage), self.storage.maintain_totals().evicted);
        let reserved = (self.storage)
            .begin_fill(&key(name), version, TRIES, &mut budget())
            .ok()
            .and_then(|attempt| {
                let admitted = admit(self.storage, 0, body);
                attempt
                    .reserve_storage(admitted, Some(0), Some(body), TRIES, &mut budget())
                    .ok()
            });
        self.evictions(lsn, before);
        self.marks.unplaced += u64::from(reserved.is_none());
        reserved.map(|fill| (fill, payload))
    }

    fn inserted(&mut self, name: u8, bytes: Vec<u8>, place: (u64, u32), lsn: u64) {
        if let Some(old) = self.live[name as usize] {
            self.versions[old].removed = Some((lsn, self.clock));
            self.marks.replaced += 1;
        }
        self.live[name as usize] = Some(self.versions.len());
        self.versions.push(Version {
            name,
            bytes,
            place,
            inserted: lsn,
            removed: None,
        });
    }

    fn place_of(&self, fill: &WritableFill<'s, 'a, TestPlatform>) -> ((u64, u32), u64) {
        let records = self.storage.live_pool().unwrap().records();
        let locator = records[fill.id().slot_index()].locator();
        let start = device_byte(self.storage, locator) as u64;
        ((locator.start_unit(), locator.len_units()), start)
    }

    fn note(&mut self, lent: &Lent<'_>, counted: usize, seen: &mut usize) {
        let capture = self.dev.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every submit");
        let within = capture.events.iter().filter_map(|event| match *event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } if lent.extent.contains(&device.start()) => Some((
                (device.start() - lent.extent.start) as usize,
                device.byte_len() as usize,
            )),
            _ => None,
        });
        let known = *seen;
        for (at, len) in within.skip(known) {
            *seen += 1;
            let owed = (lent.pieces.iter().skip(counted))
                .any(|piece| lent.header + piece.start < at + len && at < lent.header + piece.end);
            if !owed {
                continue;
            }
            let place = (
                lent.place.0 + (at / IO_UNIT) as u64,
                len.div_ceil(IO_UNIT) as u32,
            );
            let freed = (self.versions.iter())
                .any(|version| version.removed.is_some() && overlap(version.place, place));
            self.marks.ahead_over_freed |= freed;
            self.ahead.push(Ahead {
                place,
                step: self.clock,
            });
        }
    }

    fn owed(&mut self, lent: usize, counted: usize) {
        let words = self.dev.volume.journal_words;
        let above = words.freed.load(Ordering::Acquire) > words.certain.load(Ordering::Acquire);
        self.marks.owed_above |= lent > counted && above;
    }

    fn put(&mut self, name: u8, body: usize) -> bool {
        let Some((mut fill, payload)) = self.reserved(name, body) else {
            return self.step();
        };
        let (place, _) = self.place_of(&fill);
        receive_all(
            &mut fill,
            &mut self.dev.volume,
            &self.dev.control,
            &payload,
            4096,
        );
        if self.step() {
            return true;
        }
        for _ in 0..64 {
            if fill.is_ready(&self.dev.volume) {
                break;
            }
            tick(&mut self.dev.volume, &self.dev.control);
        }
        let lsn = head(self.storage);
        match fill.publish(&mut self.dev.volume, u64::MAX, TRIES, &mut budget()) {
            Ok(lease) => {
                drop(lease);
                self.inserted(name, payload, place, lsn);
            }
            Err(_) => self.marks.unpublished += 1,
        }
        self.service_fills();
        self.step()
    }

    fn remove(&mut self, name: u8) -> bool {
        let Some(at) = self.live[name as usize] else {
            return false;
        };
        let lsn = head(self.storage);
        assert!(
            invalidate(self.storage, name),
            "premise: the invalidation removes the key the history holds live"
        );
        self.versions[at].removed = Some((lsn, self.clock));
        self.live[name as usize] = None;
        self.marks.invalidated += 1;
        self.step()
    }

    fn ask(&mut self, lag: u64, taken: bool, at_once: bool) -> bool {
        let end = prefix(&self.dev).saturating_sub(lag);
        if taken {
            self.stored = self.stored.max(end);
            self.answers.push(end);
        }
        if taken && at_once {
            return self.answer(self.answers.len() as u64 - 1);
        }
        self.step()
    }

    fn answer(&mut self, pick: u64) -> bool {
        if self.answers.is_empty() {
            return false;
        }
        let at = (pick % self.answers.len() as u64) as usize;
        let end = self.answers.swap_remove(at);
        let _ = self.storage.with_suffix(|log| log.certified(end));
        self.dev.volume.certify_to(end);
        self.step()
    }

    fn lend(
        &mut self,
        (name, body): (u8, usize),
        checks: &[Check; 5],
        wrong: Option<usize>,
        between: &[Between; 5],
        parting: Parting,
    ) -> bool {
        self.quiet();
        let crc = Crc32c::detect();
        let Some((mut fill, payload)) = self.reserved(name, body) else {
            return self.step();
        };
        let (place, start) = self.place_of(&fill);
        let first = (fill.lends(&self.dev.volume)).expect("premise: the fill lends");
        let pieces = pieces_of(body, first);
        let lent = Lent {
            extent: start..start + u64::from(place.1) * IO_UNIT as u64,
            place,
            header: CHUNK - first,
            pieces: &pieces,
        };
        let under = (self.versions.iter().rev())
            .find(|old| old.removed.is_some() && old.place == place && old.bytes.len() == body)
            .map(|old| old.bytes.clone());
        let checked = self.dev.volume.report().lends_checked;
        self.dev.control.clear_capture();
        let mut bodies: Vec<Vec<u8>> = Vec::new();
        let (mut counted, mut refuted, mut seen) = (0, false, 0);
        let give =
            |fill: &mut WritableFill<'s, 'a, TestPlatform>, bodies: &[Vec<u8>], at: usize| {
                fill.verified(pieces[at].start as u64, crc.checksum(&bodies[at]))
            };
        'pieces: for (piece, range) in pieces.iter().enumerate() {
            let truth = &payload[range.clone()];
            let mut bytes = truth.to_vec();
            if wrong == Some(piece) {
                match &under {
                    Some(old) if truth.len() >= 8 => bytes = matching(&old[range.clone()], 0),
                    _ => bytes[0] ^= 0x40,
                }
            }
            let mut packet = (self.buffers.acquire(PoolKind::ReadResponse))
                .expect("premise: a packet for the piece");
            packet.bytes_mut()[IO_UNIT..IO_UNIT + bytes.len()].copy_from_slice(&bytes);
            let mut rounds = 0;
            let refusal = loop {
                let source = packet.source(IO_UNIT..IO_UNIT + bytes.len());
                let held = source.unwrap().hold().unwrap();
                let stated = crc.checksum(truth);
                let offered = fill.lend(&mut self.dev.volume, held, stated, &mut ample_io());
                let refusal = offered.err().map(|(_, refusal)| refusal);
                self.note(&lent, counted, &mut seen);
                rounds += 1;
                match refusal {
                    Some(ReceiveError::TableFull | ReceiveError::PoolExhausted) if rounds < 32 => {
                        tick(&mut self.dev.volume, &self.dev.control);
                    }
                    Some(ReceiveError::Owed)
                        if rounds < 32
                            && counted < bodies.len()
                            && checks[counted] != Check::Never =>
                    {
                        match give(&mut fill, &bodies, counted) {
                            true => counted += 1,
                            false => break Some(ReceiveError::Refuted),
                        }
                    }
                    other => break other,
                }
            };
            self.held.push(packet);
            match refusal {
                None => bodies.push(bytes),
                Some(ReceiveError::Refuted) => {
                    refuted = true;
                    break 'pieces;
                }
                Some(ReceiveError::Owed) => break 'pieces,
                Some(other) => panic!("the fill refused piece {piece}: {other:?}"),
            }
            while counted < bodies.len() && !refuted && checks[counted] == Check::AtOnce {
                match give(&mut fill, &bodies, counted) {
                    true => counted += 1,
                    false => refuted = true,
                }
            }
            self.owed(bodies.len(), counted);
            if self.step() {
                return true;
            }
            if between[piece] != Between::Nothing {
                if between[piece] == Between::Service {
                    self.service();
                }
                tick(&mut self.dev.volume, &self.dev.control);
                self.owed(bodies.len(), counted);
                if self.step() {
                    return true;
                }
            }
        }
        while counted < bodies.len() && !refuted && checks[counted] != Check::Never {
            match give(&mut fill, &bodies, counted) {
                true => counted += 1,
                false => refuted = true,
            }
        }
        let complete = !refuted && counted == pieces.len();
        for _ in 0..64 {
            if !complete {
                break;
            }
            match fill.receive(&mut self.dev.volume, &[], &mut ample_io()) {
                Ok(_) => break,
                Err(ReceiveError::TableFull | ReceiveError::PoolExhausted) => {
                    tick(&mut self.dev.volume, &self.dev.control);
                }
                Err(other) => panic!("the offer behind the last check gave {other:?}"),
            }
        }
        self.note(&lent, counted, &mut seen);
        self.marks.checked_first |= self.dev.volume.report().lends_checked > checked;
        if self.step() {
            return true;
        }
        match parting {
            Parting::Publish if complete => {
                for _ in 0..64 {
                    if fill.is_ready(&self.dev.volume) {
                        break;
                    }
                    tick(&mut self.dev.volume, &self.dev.control);
                }
                let lsn = head(self.storage);
                match fill.publish(&mut self.dev.volume, u64::MAX, TRIES, &mut budget()) {
                    Ok(lease) => {
                        drop(lease);
                        self.inserted(name, payload, place, lsn);
                    }
                    Err(_) => self.marks.unpublished += 1,
                }
                self.service_fills();
            }
            Parting::Drop => drop(fill),
            _ => fill.abort(),
        }
        self.step()
    }
}

#[derive(Debug)]
struct Ran {
    steps: usize,
    media: Media,
    versions: Vec<Version>,
    ahead: Vec<Ahead>,
    stored: u64,
    reserved: u64,
    prefix: u64,
    head: u64,
    marks: Marks,
}

fn ran(plan: &Plan, cut_at: usize) -> Ran {
    let (storage, rest) = history_storage();
    let buffers = arena_with(8, 9);
    let dev = cold(&storage, &buffers);
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: BLOCKS,
    };
    let mut limits = SUFFIX_LIMITS;
    limits.uncertified = BLOCKS;
    let opened = storage
        .with_suffix(|log| log.open((Crc32c::detect(), shard()), (limits, &layout()), own, 0));
    assert!(matches!(opened, Ok(true)), "premise: the suffix log opens");
    let rested = storage.rest_until_certified(match plan.rests {
        true => rest,
        false => crate::storage::Rest::NONE,
    });
    assert_eq!(rested, Ok(()), "premise: the storage takes its rest");
    let reserved = storage.with_suffix(|log| log.recorded().end);
    let mut live = Live {
        storage: &storage,
        buffers: &buffers,
        dev,
        held: Vec::new(),
        seed: plan.seed,
        clock: 0,
        cut_at,
        at_cut: None,
        versions: Vec::new(),
        live: [None; NAMES as usize + 1],
        filled: 0,
        ahead: Vec::new(),
        stored: 0,
        answers: Vec::new(),
        marks: Marks::default(),
    };
    live.dev.volume.lend_ahead(true);
    if cut_at == 0 {
        live.cut();
    }
    for act in &plan.acts {
        if live.at_cut.is_some() {
            break;
        }
        let _ = match act {
            Act::Put { name, body } => live.put(*name, *body),
            Act::Lend {
                name,
                body,
                checks,
                wrong,
                between,
                parting,
            } => live.lend((*name, *body), checks, *wrong, between, *parting),
            Act::Invalidate(name) => live.remove(*name),
            Act::Tick(count) => {
                live.ticks(usize::from(*count));
                live.step()
            }
            Act::Service => {
                live.service();
                live.step()
            }
            Act::Ask {
                lag,
                taken,
                at_once,
            } => live.ask(*lag, *taken, *at_once),
            Act::Answer(pick) => live.answer(*pick),
        };
    }
    let (prefix, head) = (live.at_cut).unwrap_or_else(|| (prefix(&live.dev), head(&storage)));
    let media = live.dev.control.shared_media();
    let Live {
        dev,
        held,
        clock,
        versions,
        ahead,
        stored,
        marks,
        ..
    } = live;
    std::mem::forget(dev);
    drop(held);
    Ran {
        steps: clock,
        media,
        versions,
        ahead,
        stored,
        reserved: reserved.expect("premise: the suffix log answers"),
        prefix,
        head,
        marks,
    }
}

#[derive(Debug, PartialEq)]
enum Found {
    Missing,
    Read {
        place: (u64, u32),
        status: ReadStatus,
        bytes: Vec<u8>,
    },
}

fn looked<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut Successor<'s, '_>,
    control: &SimControl,
) -> Vec<Found> {
    let mut reader = storage.register().expect("a reader registers");
    let mut found = Vec::new();
    for name in 1..=NAMES {
        found.push(match lookup(&mut reader, &key(name), 4) {
            Ok(lease) => {
                let records = storage.live_pool().unwrap().records();
                let locator = records[lease.id().slot_index()].locator();
                let delivered = read_back(volume, control, &lease);
                Found::Read {
                    place: (locator.start_unit(), locator.len_units()),
                    status: delivered.status,
                    bytes: delivered.bytes,
                }
            }
            Err(LookupError::Missing) => Found::Missing,
            Err(other) => panic!("the restart's lookup of key {name} ended {other:?}"),
        });
    }
    found
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Lost {
    Nothing,
    TailFrom(u64),
    BlockBelowTheEnd(u64),
}

fn lost_from(plan: &Plan, cut_at: usize, ran: &Ran) -> Lost {
    let stream = (cut_at as u64 + 1).wrapping_mul(0xA24B_AED4_963E_E407);
    let mut rng = SplitMix64::new(plan.seed ^ stream);
    match rng.below(7) {
        0 | 1 => Lost::Nothing,
        2 | 3 => Lost::TailFrom(ran.stored),
        4 | 5 => Lost::TailFrom(ran.stored + rng.below(ran.head.saturating_sub(ran.stored) + 1)),
        _ if ran.stored == 0 => Lost::Nothing,
        _ => Lost::BlockBelowTheEnd(rng.below(ran.stored)),
    }
}

fn restarted_behind(ran: &Ran, lost: Lost) -> Result<Vec<Found>, MetadataOutcome> {
    let blocks = match lost {
        Lost::Nothing => 0..0,
        Lost::TailFrom(lsn) => lsn..BLOCKS,
        Lost::BlockBelowTheEnd(lsn) => lsn..lsn + 1,
    };
    for lsn in blocks {
        let at = block_unit(lsn) as usize * IO_UNIT;
        ran.media.borrow_mut()[at..at + IO_UNIT].fill(0);
    }
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: ran.stored,
        end: ran.reserved,
    };
    let records = shard_store_with(named(), true, 4, (0, &[own]));
    let clocks = (wall(3000 * SECOND, (0, 0)), 300 * SECOND);
    restarted_on(history_storage().0, &records, &ran.media, clocks, looked)
}

#[derive(Debug, Default)]
struct Told {
    histories: usize,
    cuts: usize,
    owed_above: usize,
    checked_first: usize,
    ahead_over_freed: usize,
    evicted: u64,
    replaced: u64,
    invalidated: u64,
    unplaced: u64,
    unpublished: u64,
    lost_tails: usize,
    lost_below: usize,
    refused_loads: usize,
    returned: usize,
    reused: usize,
}

fn judge(plan: &Plan, cut_at: usize, ran: &Ran, lost: Lost, found: &[Found]) -> [usize; 2] {
    let limit = match lost {
        Lost::TailFrom(lsn) => lsn,
        _ => u64::MAX,
    };
    let (floor, ceiling) = (ran.prefix.min(limit), (ran.head + 1).min(limit));
    let standing = |hole: u64, name: u8| {
        (ran.versions.iter().rev()).find(|version| {
            version.name == name
                && version.inserted < hole
                && version.removed.is_none_or(|(lsn, _)| lsn >= hole)
        })
    };
    let fits = |hole: &u64| {
        (1..=NAMES).all(
            |name| match (standing(*hole, name), &found[name as usize - 1]) {
                (None, Found::Missing) => true,
                (
                    Some(version),
                    Found::Read {
                        place,
                        status,
                        bytes,
                    },
                ) => {
                    *place == version.place
                        && match status {
                            ReadStatus::Complete => *bytes == version.bytes,
                            _ => version.removed.is_some() && version.bytes.starts_with(bytes),
                        }
                }
                _ => false,
            },
        )
    };
    let Some(hole) = (floor..=ceiling).find(fits) else {
        let shown: Vec<_> = (found.iter())
            .map(|found| match found {
                Found::Missing => None,
                Found::Read {
                    place,
                    status,
                    bytes,
                } => Some((*place, *status, bytes.len())),
            })
            .collect();
        let held: Vec<_> = (ran.versions.iter())
            .map(|version| {
                (
                    version.name,
                    version.place,
                    version.inserted,
                    version.removed,
                )
            })
            .collect();
        panic!(
            "seed {}, cut behind step {cut_at}, suffix lost from {lost:?}: the restart answers a key with bytes that \
             are not its own, or brings back a removal recorded below its first hole, or loses a recorded fill: \
             no first hole from {floor} to {ceiling} gives what it found: {shown:?}; the history's versions by \
             key, place, block and removal: {held:?}; the store's end {}; {plan:?}",
            plan.seed, ran.stored
        );
    };
    let (mut returned, mut reused) = (0, 0);
    for name in 1..=NAMES {
        let Some(version) = standing(hole, name) else {
            continue;
        };
        let Some((block, at)) = version.removed else {
            continue;
        };
        returned += 1;
        reused += usize::from(!matches!(
            found[name as usize - 1],
            Found::Read {
                status: ReadStatus::Complete,
                ..
            }
        ));
        let wrote =
            (ran.ahead.iter()).find(|ahead| ahead.step > at && overlap(ahead.place, version.place));
        assert!(
            wrote.is_none(),
            "seed {}, cut behind step {cut_at}, suffix lost from {lost:?}: the restart brings back key {name}'s \
             object of units {:?}, removed in block {block} at step {at}, over units that a lent fill's command \
             wrote while a piece of that command was owed: {wrote:?}; first hole {hole}, the store's end {}; \
             {plan:?}",
            plan.seed,
            version.place,
            ran.stored
        );
    }
    [returned, reused]
}

fn drawn(seeds: std::ops::Range<u64>) -> Told {
    let _region = regioned(BLOCKS);
    let mut told = Told::default();
    for seed in seeds {
        let plan = Plan::of(seed);
        let whole = ran(&plan, usize::MAX);
        told.histories += 1;
        told.owed_above += usize::from(whole.marks.owed_above);
        told.checked_first += usize::from(whole.marks.checked_first);
        told.ahead_over_freed += usize::from(whole.marks.ahead_over_freed);
        told.evicted += whole.marks.evicted;
        told.replaced += whole.marks.replaced;
        told.invalidated += whole.marks.invalidated;
        told.unplaced += whole.marks.unplaced;
        told.unpublished += whole.marks.unpublished;
        for cut_at in 0..=whole.steps {
            let cut = ran(&plan, cut_at);
            let lost = lost_from(&plan, cut_at, &cut);
            told.cuts += 1;
            told.lost_tails += usize::from(matches!(lost, Lost::TailFrom(_)));
            told.lost_below += usize::from(matches!(lost, Lost::BlockBelowTheEnd(_)));
            match restarted_behind(&cut, lost) {
                Ok(found) => {
                    assert!(
                        !matches!(lost, Lost::BlockBelowTheEnd(_)),
                        "seed {seed}, cut behind step {cut_at}: the restart loaded over {lost:?}, a damaged block \
                         below the store's end {}, and found {found:?}; {plan:?}",
                        cut.stored
                    );
                    let [returned, reused] = judge(&plan, cut_at, &cut, lost, &found);
                    told.returned += returned;
                    told.reused += reused;
                }
                Err(outcome) => {
                    assert!(
                        matches!(lost, Lost::BlockBelowTheEnd(_)),
                        "seed {seed}, cut behind step {cut_at}: the restart refused its load {outcome:?} over \
                         {lost:?}, with no damaged block below the store's end {}; {plan:?}",
                        cut.stored
                    );
                    told.refused_loads += 1;
                }
            }
        }
    }
    told
}

#[test]
fn drawn_histories_over_an_open_suffix_bring_back_no_object_over_units_written_ahead_of_a_check() {
    let told = drawn(0..64);
    let kinds = [
        (told.owed_above, 20),
        (told.checked_first, 16),
        (told.ahead_over_freed, 6),
        (told.evicted as usize, 20),
        (told.replaced as usize, 30),
        (told.invalidated as usize, 50),
        (told.lost_tails, 1500),
        (told.refused_loads, 120),
        (told.returned, 600),
        (told.reused, 60),
    ];
    assert!(
        kinds.iter().all(|(ran, floor)| ran >= floor),
        "of {} histories and {} cuts too few ran one kind: {told:?}, with the floors {kinds:?} for histories in \
         which a returned removal stood above the certified end while a piece was owed, histories with a fill \
         checked first, histories with a command sent ahead over a freed place, evictions, replacements, \
         invalidations, cuts with a lost tail, loads refused over a damaged block below the store's end, \
         removed objects a restart brought back, and those of them whose read ended at a mismatch",
        told.histories,
        told.cuts
    );
    assert_eq!(
        (told.refused_loads, told.unplaced + told.unpublished <= 8),
        (told.lost_below, true),
        "premise: {told:?}"
    );
}

//! A retired slot that service returns holds no right, and while admission is open a slot whose record is
//! needed returns only once the block naming it lies below both the durable prefix and the certified end the
//! store acknowledged (`storage::recovery::durable::reusable` under the bound `Storage::service_passes` loads).
//!
//! The first test runs on one thread over one storage and one simulated volume whose suffix log is open. A
//! published key is invalidated, which records a REMOVE, and a second live key is replaced by a FILL, which
//! records a REPLACE. For each of the two changes the test reads the LSN of the log's open block before the
//! change, `Pool::suffix_tail` after it, and the allocator's free units after every slot service: the services
//! that run while the volume's durable prefix has not passed that LSN, the two that run after the volume's ticks
//! persisted the block while the certified end stands below the block and at it, and the one that runs with the
//! certified end one past the block. The test passes when `suffix_tail` is one past the position of the record's
//! block (a position packs the LSN above its low `LSN_SHIFT` bits, so that is `(lsn << LSN_SHIFT) + 1`), each
//! service preserved the free-unit count until the certified end passed the block, and the service after it
//! returned units.
//!
//! The control runs the same publication, invalidation and slot service on a tenure whose suffix never opened.
//! No record is needed there, `suffix_tail` stays 0, and the one slot service returns the units with no tick
//! between. A slot held in the first test is therefore held by its record's block and that block's certified end,
//! and not by a service that returns nothing.
//!
//! Each test computes its observations into plain values, drops its fixtures, and only then asserts, so a
//! failed check ends in the test's own result line.

use std::sync::atomic::Ordering;

use crate::failover::records::Suffix;
use crate::index::ShardIndex;

use super::super::Storage;
use super::super::budget::WorkBudget;
use super::super::device::{BufferArena, PoolKind};
use super::super::publication_tests::{DEADLINE, drain as serve, payload, publish as fill};
use super::super::publish_tests::{TRIES, budget, key};
use super::super::record::Crc32c;
use super::super::recovery::LSN_SHIFT;
use super::super::store_tests::shard;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{BUFFER, Device, ample_io, arena_with, writes};
use super::super::writable_tests::{reserve, try_reserve_at};
use super::super::{IO_UNIT, MaintainDue, ReceiveError};
use super::bootstrap_tests::tick;
use super::warm_sim::{SUFFIX_LIMITS, cold, layout, predecessor_session, storage, storage_bodied};

/// Each fixture record chunk holds `CHUNK` payload bytes.
const CHUNK: usize = 8192;

/// Opens `storage`'s suffix log under the tenure's session over `[0, 16)`, and returns whether admission opened.
pub(super) fn open(storage: &Storage<TestPlatform>) -> bool {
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
pub(super) fn free(storage: &Storage<TestPlatform>) -> u64 {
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
pub(super) fn head(storage: &Storage<TestPlatform>) -> u64 {
    storage.pool().capture_lock().unwrap().suffix.head()
}

/// Ticks until the suffix holds no record and the volume holds no delta write, and returns whether that came.
pub(super) fn settle(storage: &Storage<TestPlatform>, dev: &mut Device<'_, '_>) -> bool {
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
    let named = key(n);
    // A refused reservation is an unpublished fill.
    let reserved = try_reserve_at(storage, &named, 4, body.len());
    let published = reserved.is_some_and(|mut reserved| {
        dev.fill(&mut reserved, &payload(&named, body));
        (reserved.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())).is_ok()
    });
    let serviced = (0..2).all(|shard| {
        let mut budget = WorkBudget::new(1 << 20);
        storage
            .service_fills(ShardIndex(shard), 8, &mut budget)
            .is_ok()
    });
    published && serviced
}

/// Invalidates `key(n)`, and returns whether the invalidation removed an entry.
pub(super) fn invalidate(storage: &Storage<TestPlatform>, n: u8) -> bool {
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
    /// The free units after a slot service behind the drain, with the certified end below the block, and after
    /// one more with the certified end at the block.
    free_durable: (u64, u64),
    /// The free units after the slot service that followed the certified end one past the block.
    free_after: u64,
}

/// Makes `change`, services slots before every tick until the durable prefix passed the change's block, then
/// lets the suffix drain. It then services slots three times: with the certified end as it stood, with the
/// certified end at the block, and with it one past the block.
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
    let durable = free(storage);
    dev.volume.certify_to(lsn);
    serve(storage);
    let free_durable = (durable, free(storage));
    dev.volume.certify_to(lsn + 1);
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
        free_durable,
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
    assert_eq!(
        seen.free_durable,
        (seen.free_before, seen.free_before),
        "the slot services behind the durable block returned nothing while the certified end stood below the \
         {what}'s block and at it; the wrong form returns at the durable prefix: {seen:?}"
    );
    assert!(
        seen.free_after > seen.free_before,
        "the slot service behind a certified end one past the {what}'s block returned the removed slot's \
         units: {seen:?}"
    );
}

#[test]
fn a_slot_removed_under_an_open_suffix_returns_only_behind_a_certified_end_past_its_block() {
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

/// The certified end rises at the owner's View, with no block written and no other input of a maintenance call
/// moved. A word that compares the durable prefix alone answers `Settled` through that rise, and the owner keeps
/// the slot until some other input moves.
#[test]
fn a_certified_end_that_rises_alone_makes_the_next_maintenance_call_due_and_that_call_returns_the_slot()
 {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    let opened = open(&storage);

    let published = publish(&storage, &mut dev, 1, &[1; 40]) && settle(&storage, &mut dev);
    serve(&storage);
    let lsn = head(&storage);
    let removed = invalidate(&storage, 1) && settle(&storage, &mut dev);
    let call = || {
        let _ = storage.maintain(&mut WorkBudget::new(1 << 20));
        storage.maintain_due()
    };
    let rests = (0..16).any(|_| call() == MaintainDue::Settled { more_work: true });
    let held = (free(&storage), prefix(&dev), storage.maintain_due());
    dev.volume.certify_to(lsn + 1);
    let risen = (prefix(&dev), storage.maintain_due());
    let _ = call();
    let returned = free(&storage);

    drop(dev);
    drop(buffers);
    drop(storage);

    assert!(
        opened && published && removed,
        "premise: the log opened, and the removal's block is durable"
    );
    assert!(
        rests && held.1 > lsn && held.2 == MaintainDue::Settled { more_work: true },
        "premise: the prefix passed block {lsn}, the slot waits for the certified end, and a settled call          stands: {held:?}"
    );
    assert_eq!(
        risen,
        (held.1, MaintainDue::Now),
        "the certified end alone rose past block {lsn}, so the next call is due"
    );
    assert!(
        returned > held.0,
        "that call returned the slot's units: {} then {returned}",
        held.0
    );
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

/// A fill whose publication is refused behind its completion was never mapped, so no record names its object.
/// With a removal recorded and its certified end outstanding, the refused fill's units return at the next slot
/// service while the removed slot's units wait on. A retirement that gave the refused fill the newest recorded
/// removal's position holds its units until that removal's certified end, which the last assertion rejects.
#[test]
fn a_completed_fill_that_never_published_returns_at_the_next_slot_service_beside_a_removal_that_waits()
 {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    let opened = open(&storage);

    let first = publish(&storage, &mut dev, 1, &[1; 40]) && settle(&storage, &mut dev);
    serve(&storage);
    let removed = invalidate(&storage, 1) && settle(&storage, &mut dev);
    serve(&storage);
    let tail = storage.pool().suffix_tail.load(Ordering::Acquire);
    let waiting = free(&storage);
    let named = key(2);
    let refused = try_reserve_at(&storage, &named, 4, 40).map(|mut reserved| {
        dev.fill(&mut reserved, &payload(&named, &[2; 40]));
        (reserved.publish(&mut dev.volume, 0, TRIES, &mut budget())).err()
    });
    let taken = free(&storage);
    serve(&storage);
    let returned = free(&storage);

    drop(dev);
    drop(buffers);
    drop(storage);

    assert!(
        opened && first && removed && tail != 0,
        "premise: under the open suffix a key published and its invalidation recorded a removal: {tail}"
    );
    assert_eq!(
        refused,
        Some(Some(crate::storage::FillPublishError::Expired)),
        "premise: the fill reserved, and its publication was refused for a deadline that had passed"
    );
    assert!(
        taken < waiting,
        "premise: the refused fill's object holds its units behind the refusal: {taken} of {waiting}"
    );
    assert_eq!(
        returned, waiting,
        "the next slot service returned the refused fill's units and none of the removed slot's"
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

/// With the suffix open, a five-chunk object is removed, and slot service returns its units once the certified end
/// lies past its REMOVE block. A second fill takes those units for five uncounted lends and sends its commands
/// ahead: every returned removal lies below the certified end.
#[test]
fn a_fill_over_units_that_a_removal_returned_behind_its_certified_end_sends_its_commands_ahead() {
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
        (&AHEAD.0[..], &AHEAD.1[..]),
        "the fill lent each piece and its write commands left ahead of its count"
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

const AHEAD: ([Option<ReceiveError>; 5], [usize; 5]) = ([None; 5], [0, 0, 0, 1, 3]);

/// Six fills lend ahead around an invalidation and a replacement, each returned behind a certified end past its
/// block. A service that returned one of them at the durable prefix leaves a fill that checks first, which the
/// count of such fills shows.
#[test]
fn each_fill_sends_its_commands_ahead_around_removals_returned_behind_their_certified_ends() {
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
    shown.push(fills(&storage, &mut dev, &buffers, 12, &payload));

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
    let ahead = (AHEAD.0.to_vec(), AHEAD.1.to_vec(), 0);
    let expected = [ahead.clone(), ahead.clone(), ahead];
    assert_eq!(
        shown, expected,
        "the answers, the commands behind each piece and the count of fills checked first: with nothing returned, \
         behind the REMOVE's return and behind the REPLACE's"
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

/// The premises of a full-pool run whose certified end moves behind every fill.
fn full(run: &str, seen: &FullPool) {
    full_with(run, seen, u64::from(COUNTED) - 10);
}

/// The premises of a full-pool run that evicted for `evicted` of its counted fills at the least.
fn full_with(run: &str, seen: &FullPool, evicted: u64) {
    assert!(
        seen.opened && seen.rested == Ok(()),
        "premise: the {run} run's suffix opened and its storage took its rest: {seen:?}"
    );
    assert!(
        seen.fills.len() == COUNTED as usize && seen.evicted >= evicted,
        "premise: the {run} run counted {COUNTED} fills into a pool at its low-unit mark, which evicted for \
         {evicted} of them or more: {seen:?}"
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

/// The certified end stands five blocks behind the durable prefix of a full pool. A service that returned a
/// removed slot at the durable prefix fails the first assertion: a fill then finds a returned removal above the
/// certified end. The second run holds the watermarks of a pool with no rest, and its fills are refused while
/// their room waits, which is what the rest in the first run's watermarks holds off.
#[test]
fn a_full_pool_returns_each_removal_behind_its_certified_end_and_its_rest_keeps_100_of_100_fills() {
    let rested = full_pool(STEADY);
    let bare = full_pool(Run { rest: 0, ..STEADY });

    full("rested", &rested);
    let all = COUNTED as usize;
    assert_eq!(
        (rested.certain(0, all), bare.certain(0, bare.fills.len())),
        (all, bare.fills.len()),
        "every fill of both runs finds each returned removal below the certified end: {rested:?} {bare:?}"
    );
    assert_eq!(
        rested.published(),
        all,
        "over watermarks that hold the rest every counted fill published: {rested:?}"
    );
    assert!(
        bare.opened && bare.behind >= LAG && bare.published() < all,
        "the control: over watermarks with no rest a fill is refused while its room waits for the certified \
         end: {bare:?}"
    );
}

/// The certified end stands still behind the fills 30 to 59 of 100. A service that gave its removals up at the
/// durable prefix there publishes each of those fills and lowers the retired units, and the case fails on both.
#[test]
fn a_certified_end_that_stands_still_holds_every_removal_and_the_fills_go_on_once_it_moves() {
    let seen = full_pool(Run {
        stalled: (30, 60),
        ..STEADY
    });

    full_with("stalled", &seen, 60);
    let all = COUNTED as usize;
    assert_eq!(
        seen.certain(0, all),
        all,
        "no fill finds a returned removal above the certified end: {seen:?}"
    );
    let stalled = &seen.fills[30..60];
    assert!(
        stalled
            .windows(2)
            .all(|pair| pair[1].retired >= pair[0].retired),
        "no unit returns while the certified end stands still: {seen:?}"
    );
    let refused = stalled.iter().filter(|fill| !fill.published).count();
    assert!(
        refused > 0 && stalled[0].published,
        "the rest carries the first fill of the standstill and the pool then refuses, where the wrong form \
         publishes all thirty: {refused} refused: {seen:?}"
    );
    assert!(
        seen.fills[80..].iter().all(|fill| fill.published),
        "once the certified end moves again the fills go on: {seen:?}"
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

    full_with("stalled", &at_rest, 60);
    full_with("certified", &certified, 60);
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

/// One slot as a drawn history's check reads it under the pool gate: whether it is retired, its incarnation, the
/// rights its word counts, whether an anchor is among them, and its position word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    retired: bool,
    incarnation: u32,
    refs: usize,
    anchored: bool,
    position: u64,
}

/// Every slot of `storage`, read in one hold of the pool gate.
fn seen(storage: &Storage<TestPlatform>) -> Vec<Seen> {
    use super::super::tables::SlotState;
    use super::super::word::{self, ANCHORED};
    let pool = storage.live_pool().unwrap();
    let mut access = pool.lock().unwrap();
    let mut tables = access.tables();
    let slots = (0..pool.records().len())
        .map(|slot| {
            let (state, incarnation) = pool.gate_state(slot);
            let word = pool.records()[slot].ident.load(Ordering::Relaxed);
            Seen {
                retired: state == SlotState::Retired,
                incarnation,
                refs: word::refs(word),
                anchored: word & ANCHORED != 0,
                position: tables.journal().position(slot),
            }
        })
        .collect();
    access.release();
    slots
}

/// One slot service call of `storage` with its whole budget, judged by the walk it replaces: the reference visits
/// every retired slot and returns the ones that no right holds and whose block lies below the bound, the lower of
/// the durable prefix and the certified end, or every one that no right holds once admission closed. The call
/// must return every such slot that entered it with no anchor, and while admission is open no slot whose block
/// lies at or above the bound. A slot that entered with its anchor may return or stay,
/// since the call releases the anchor by the grace that the reference reads the same way.
fn judged_service(storage: &Storage<TestPlatform>, dev: &Device<'_, '_>) -> Result<usize, String> {
    use super::super::recovery::NO_RECORD;
    let under = prefix(dev).min(dev.volume.certified_to());
    let closed = storage.is_closed();
    let before = seen(storage);
    let _ = storage.certify(&mut WorkBudget::new(1 << 10));
    let report = storage.service(&mut WorkBudget::new(1 << 20));
    let report = report.map_err(|refused| format!("service {refused:?}"))?;
    let after = seen(storage);
    let mut returned = 0;
    for (slot, (was, now)) in before.iter().zip(&after).enumerate() {
        if !was.retired {
            continue;
        }
        let gone = !(now.retired && now.incarnation == was.incarnation);
        let due = closed || was.position == NO_RECORD || (was.position >> LSN_SHIFT) < under;
        returned += usize::from(gone);
        if gone && !due {
            return Err(format!(
                "slot {slot} returned at the bound {under} ahead of its block: {was:?}, {report:?}"
            ));
        }
        if gone && was.refs != 0 && !was.anchored {
            return Err(format!("slot {slot} returned under a right: {was:?}"));
        }
        if !gone && due && was.refs == 0 {
            return Err(format!(
                "slot {slot} is due at the bound {under} and the call left it, where the reference walk \
                 returns it: {was:?}, {report:?}"
            ));
        }
    }
    Ok(returned)
}

/// Histories drawn from a seed over one storage and one simulated volume whose suffix log is open: fills of new
/// keys, replacements, invalidations, a reader's lease taken and dropped, ticks that persist blocks, a store
/// that answers a certified end up to three blocks behind the durable prefix, late, and one answer in four out
/// of order with a lower end, and slot service calls. Each service call is judged against the walk it replaces
/// ([`judged_service`]). An even seed ends with the store certifying the whole prefix; an odd seed ends with a
/// halt, the close of admission while the certified end stands where the history left it. Behind either, every
/// slot that no right holds returns. A pass that returned a slot ahead of its certified end, that left a due slot behind a slot that still
/// waits, or that kept a slot back behind one a lease holds fails a call's judgment.
#[test]
fn drawn_histories_return_each_slot_at_the_call_the_reference_walk_returns_it() {
    use super::super::lookup_tests::lookup;
    const KEYS: u64 = 24;
    const STEPS: usize = 400;
    let mut faults = Vec::new();
    let (mut calls, mut returned, mut held_calls) = (0_usize, 0_usize, 0_usize);
    let (mut halted_behind, mut halted_resting) = (0_u64, 0_usize);
    for seed in 1..=8_u64 {
        let _region = super::warm_sim::regioned(REGION);
        let storage = storage(1);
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
        if !matches!(opened, Ok(true)) {
            faults.push(format!(
                "seed {seed}: premise: the suffix log opens: {opened:?}"
            ));
            continue;
        }
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut draw = |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % bound
        };
        let mut live = [false; KEYS as usize + 1];
        let mut reader = storage.register().unwrap();
        let mut lease = None;
        let mut fault = None;
        let mut value = 0_u8;
        for step in 0..STEPS {
            let key_n = 1 + draw(KEYS) as u8;
            match draw(8) {
                0 | 1 => {
                    value = value.wrapping_add(1);
                    if publish(&storage, &mut dev, key_n, &[value; 40]) {
                        live[usize::from(key_n)] = true;
                    }
                }
                2 => {
                    if live[usize::from(key_n)] && invalidate(&storage, key_n) {
                        live[usize::from(key_n)] = false;
                    }
                }
                3 => {
                    if lease.is_none() && live[usize::from(key_n)] {
                        lease = lookup(&mut reader, &key(key_n), 4).ok();
                    } else {
                        lease = None;
                    }
                }
                4 => {
                    for _ in 0..=draw(3) {
                        tick(&mut dev.volume, &dev.control);
                    }
                }
                5 => {
                    let behind = if draw(4) == 0 { 8 } else { draw(4) };
                    dev.volume.certify_to(prefix(&dev).saturating_sub(behind));
                }
                _ => {
                    held_calls += usize::from(lease.is_some());
                    calls += 1;
                    match judged_service(&storage, &dev) {
                        Ok(count) => returned += count,
                        Err(told) => {
                            fault = Some(format!("seed {seed}, step {step}: {told}"));
                            break;
                        }
                    }
                }
            }
        }
        drop(lease);
        let settled = settle(&storage, &mut dev);
        let halt = seed % 2 == 1;
        let behind = prefix(&dev).saturating_sub(dev.volume.certified_to());
        halted_behind += if halt { behind } else { 0 };
        if halt {
            storage.close();
        } else {
            dev.volume.certify_to(prefix(&dev));
        }
        let resting = retired(&storage).0;
        halted_resting += if halt { resting } else { 0 };
        let last = judged_service(&storage, &dev).and_then(|_| judged_service(&storage, &dev));
        let left = retired(&storage).0;
        drop(reader);
        drop(dev);
        drop(buffers);
        drop(storage);
        if let Some(fault) = fault {
            faults.push(fault);
        }
        if let Err(told) = last {
            faults.push(format!("seed {seed}, the last calls: {told}"));
        }
        if !settled || left != 0 {
            faults.push(format!(
                "seed {seed}: behind its end (a halt on an odd seed, a certified end at the whole prefix on an \
                 even one) {left} slots stay retired, settled {settled}"
            ));
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
    assert!(
        calls >= 200 && returned >= 100 && held_calls >= 20,
        "premise: the histories made {calls} judged calls, {held_calls} of them under a lease, and returned \
         {returned} slots"
    );
    assert!(
        halted_behind > 0 && halted_resting > 0,
        "premise: the halts found {halted_resting} slots retired with the certified end {halted_behind} blocks \
         behind the durable prefix"
    );
}

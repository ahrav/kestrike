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
use super::super::device::sim::{Captured, Media, SimControl, sim_attached};
use super::super::device::{Buffer, BufferArena, Operation, PoolKind};
use super::super::evict::Commit;
use super::super::lookup::LookupError;
use super::super::lookup_tests::lookup;
use super::super::publication_tests::{DEADLINE, drain as serve, payload, publish as fill};
use super::super::publish_tests::{TRIES, budget, key};
use super::super::record::Crc32c;
use super::super::recovery::LSN_SHIFT;
use super::super::recovery::delta::Record;
use super::super::seeded::SplitMix64;
use super::super::store_tests::shard;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    BUFFER, Device, ample_io, arena_with, config_for, device_byte, facts, matching, read_back,
    receive_all, settle as settle_all, writes,
};
use super::super::writable_tests::{admit, bytes, reserve, try_reserve_at, try_reserve_version};
use super::super::{IO_UNIT, MaintainDue, MetadataOutcome, ReadStatus, ReceiveError, WritableFill};
use super::bootstrap_tests::tick;
use super::reused_place_tests::store_naming_no_checkpoint;
use super::warm_sim::{
    Opening, SECOND, SUFFIX_LIMITS, Successor, block_unit, cold, layout, named, opened_on,
    predecessor_session, range_records, regioned, shard_store_with, storage, storage_bodied,
    storage_sized, wall,
};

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
/// since the call releases the anchor by the grace that the reference reads the same way. A slot with a right beside
/// its anchor stays. Answers the slots that returned and the due ones that a right beside their anchor kept.
fn judged_service(
    storage: &Storage<TestPlatform>,
    dev: &Device<'_, '_>,
) -> Result<(usize, usize), String> {
    use super::super::recovery::NO_RECORD;
    let under = prefix(dev).min(dev.volume.certified_to());
    let closed = storage.is_closed();
    let before = seen(storage);
    let _ = storage.certify(&mut WorkBudget::new(1 << 10));
    let report = storage.service(&mut WorkBudget::new(1 << 20));
    let report = report.map_err(|refused| format!("service {refused:?}"))?;
    let after = seen(storage);
    let (mut returned, mut kept) = (0, 0);
    for (slot, (was, now)) in before.iter().zip(&after).enumerate() {
        if !was.retired {
            continue;
        }
        let gone = !(now.retired && now.incarnation == was.incarnation);
        let due = closed || was.position == NO_RECORD || (was.position >> LSN_SHIFT) < under;
        let leased = was.refs > usize::from(was.anchored);
        returned += usize::from(gone);
        kept += usize::from(due && was.anchored && leased && !gone);
        if gone && !due {
            return Err(format!(
                "slot {slot} returned at the bound {under} ahead of its block: {was:?}, {report:?}"
            ));
        }
        if gone && leased {
            return Err(format!("slot {slot} returned under a right: {was:?}"));
        }
        if !gone && due && was.refs == 0 {
            return Err(format!(
                "slot {slot} is due at the bound {under} and the call left it, where the reference walk \
                 returns it: {was:?}, {report:?}"
            ));
        }
    }
    Ok((returned, kept))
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
    let mut leased = 0_usize;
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
        let (mut lease, mut leased_key) = (None, 0_u8);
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
                    // Half of the removals beside a lease name its key, so the slot retires under that right.
                    let key_n = match lease.is_some() && draw(2) == 0 {
                        true => leased_key,
                        false => key_n,
                    };
                    if live[usize::from(key_n)] && invalidate(&storage, key_n) {
                        live[usize::from(key_n)] = false;
                    }
                }
                3 => {
                    if lease.is_none() && live[usize::from(key_n)] {
                        lease = lookup(&mut reader, &key(key_n), 4).ok();
                        leased_key = key_n;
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
                        Ok((count, kept)) => {
                            returned += count;
                            leased += kept;
                        }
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
        calls >= 200 && returned >= 100 && held_calls >= 20 && leased > 0,
        "premise: the histories made {calls} judged calls, {held_calls} of them under a lease, returned \
         {returned} slots and found a due one under its anchor and a lease {leased} times"
    );
    assert!(
        halted_behind > 0 && halted_resting > 0,
        "premise: the halts found {halted_resting} slots retired with the certified end {halted_behind} blocks \
         behind the durable prefix"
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
    evicted: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy)]
struct Ahead {
    place: (u64, u32),
    step: usize,
}

#[derive(Debug, Default, Clone, Copy)]
struct Marks {
    ahead_over_freed: bool,
    page_ahead: bool,
    page_over_freed: bool,
    evicted: u64,
    replaced: u64,
    invalidated: u64,
    unplaced: u64,
    unpublished: u64,
    refused: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Page {
    step: usize,
    false_check: bool,
    commands: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Lands {
    HeaderUnit,
    PageCommand,
    Payload,
    LaterCommands,
    All,
}

const LANDS: [Lands; 5] = [
    Lands::HeaderUnit,
    Lands::PageCommand,
    Lands::Payload,
    Lands::LaterCommands,
    Lands::All,
];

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

fn serve_fills(storage: &Storage<TestPlatform>) {
    for shard in 0..2 {
        let _ = storage.service_fills(ShardIndex(shard), 8, &mut WorkBudget::new(1 << 20));
    }
}

fn placed(storage: &Storage<TestPlatform>, slot: usize) -> ((u64, u32), u64) {
    let locator = storage.live_pool().unwrap().records()[slot].locator();
    let start = device_byte(storage, locator) as u64;
    ((locator.start_unit(), locator.len_units()), start)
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
    lands: Option<Lands>,
    out: Option<(u8, std::ops::Range<u64>, (u64, u32))>,
    pages: Vec<Page>,
    owing: (bool, bool),
    matched: Option<Matched>,
}

struct Matched {
    place: (u64, u32),
    header: Vec<u8>,
    at: usize,
    piece: Vec<u8>,
}

struct Lent<'h> {
    extent: std::ops::Range<u64>,
    place: (u64, u32),
    header: usize,
    pieces: &'h [std::ops::Range<usize>],
    false_check: bool,
}

impl<'s, 'a> Live<'s, 'a> {
    fn step(&mut self) -> bool {
        self.clock += 1;
        assert!(
            self.dev.volume.certain(),
            "seed {}, step {}: a removed slot returned ahead of a certified end past its block",
            self.seed,
            self.clock
        );
        if self.clock == self.cut_at {
            self.cut();
        }
        self.at_cut.is_some()
    }

    fn cut(&mut self) {
        self.at_cut = Some((prefix(&self.dev), head(self.storage)));
        let Some(lands) = self.lands else {
            let seed = self.seed ^ (self.cut_at as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let _ = self.dev.control.cut(seed);
            return;
        };
        let (_, extent, _) = (self.out.clone()).expect("premise: a chosen landing cuts a lend");
        let (start, len) = (extent.start as usize, (extent.end - extent.start) as usize);
        let before = self.dev.control.device(start, len);
        let (held, capture) = (self.dev.control.held(), self.dev.control.capture());
        let mut page = 0;
        for event in &capture.events {
            let Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ..
            } = *event
            else {
                continue;
            };
            if !extent.contains(&device.start()) {
                continue;
            }
            let first = device.start() == extent.start;
            if first {
                page = device.byte_len() as usize;
            }
            let chosen = match lands {
                Lands::HeaderUnit | Lands::PageCommand => first,
                Lands::LaterCommands => !first,
                Lands::Payload | Lands::All => true,
            };
            let waits = (held.iter()).any(|command| command.token == token && !command.moved);
            if chosen && waits {
                self.dev.control.execute(token);
            }
        }
        assert!(page > IO_UNIT, "premise: the header's command is out");
        let kept = match lands {
            Lands::HeaderUnit => IO_UNIT..page,
            Lands::Payload => 0..IO_UNIT,
            _ => 0..0,
        };
        (self.dev.control).write_device(start + kept.start, &before[kept]);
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
        serve_fills(self.storage);
    }

    fn on_medium(&self, (unit, units): (u64, u32)) -> Vec<u8> {
        let at = (super::warm_sim::prefix() + unit) as usize * IO_UNIT;
        self.dev.control.device(at, units as usize * IO_UNIT)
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
                let stands = self.on_medium(self.versions[at].place);
                self.versions[at].removed = Some((lsn, self.clock));
                self.versions[at].evicted = Some(stands);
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
            evicted: None,
        });
    }

    fn place_of(&self, fill: &WritableFill<'s, 'a, TestPlatform>) -> ((u64, u32), u64) {
        placed(self.storage, fill.id().slot_index())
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
            let page = at == 0;
            let owed = match page {
                true => counted < lent.pieces.len(),
                false => (lent.pieces.iter().skip(counted)).any(|piece| {
                    lent.header + piece.start < at + len && at < lent.header + piece.end
                }),
            };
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
            if page {
                self.marks.page_ahead = true;
                self.marks.page_over_freed |= freed;
                self.pages.push(Page {
                    step: self.clock + 1,
                    false_check: lent.false_check,
                    commands: *seen,
                });
            }
            self.ahead.push(Ahead {
                place,
                step: self.clock,
            });
        }
    }

    fn owed(&mut self, lent: usize, counted: usize) {
        self.owing.0 = lent > counted;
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
            false_check: wrong.is_some(),
        };
        self.out = Some((name, lent.extent.clone(), place));
        self.owing = (false, false);
        let under = (self.versions.iter().rev())
            .find(|old| old.removed.is_some() && old.place == place && old.bytes.len() == body)
            .map(|old| old.bytes.clone());
        let header = self.on_medium(place)[..lent.header].to_vec();
        self.matched = None;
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
                    Some(old) if truth.len() >= 8 => {
                        bytes = matching(&old[range.clone()], 0);
                        self.matched = Some(Matched {
                            place,
                            header: header.clone(),
                            at: lent.header + range.start,
                            piece: bytes.clone(),
                        });
                    }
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
            self.owing.1 |= wrong == Some(piece);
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
            Parting::Publish => {
                for _ in 0..64 {
                    if self.dev.control.outstanding() == 0 {
                        break;
                    }
                    tick(&mut self.dev.volume, &self.dev.control);
                }
                let published = fill.publish(&mut self.dev.volume, u64::MAX, TRIES, &mut budget());
                assert!(
                    published.is_err() && self.dev.control.outstanding() == 0,
                    "seed {}: key {name}'s fill published behind the terminals of its writes with {counted} of {} \
                     pieces counted, refuted {refuted}",
                    self.seed,
                    pieces.len()
                );
                self.marks.refused += 1;
                self.service_fills();
            }
            Parting::Drop => drop(fill),
            Parting::Abort => fill.abort(),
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
    pages: Vec<Page>,
    out: Option<(u8, (u64, u32))>,
    owing: (bool, bool),
    matched_ahead: bool,
    unwritten: Vec<u64>,
}

fn ran(plan: &Plan, cut_at: usize, lands: Option<Lands>) -> Ran {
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
        lands,
        out: None,
        pages: Vec::new(),
        owing: (false, false),
        matched: None,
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
    let matched_ahead = live.at_cut.is_some()
        && live.matched.as_ref().is_some_and(|matched| {
            let laid = live.on_medium(matched.place);
            laid[matched.at..].starts_with(&matched.piece) && laid.starts_with(&matched.header)
        });
    let unwritten = (live.versions.iter())
        .filter_map(|version| {
            let (lsn, _) = version.removed?;
            let stands = version.evicted.as_ref()?;
            (lsn < prefix && live.on_medium(version.place) == *stands).then_some(lsn)
        })
        .collect();
    let stood = live.dev.control.shared_media().borrow().clone();
    let media: Media = std::rc::Rc::new(std::cell::RefCell::new(stood));
    live.dev.control.drop_pending();
    let Live {
        dev,
        held,
        clock,
        versions,
        ahead,
        stored,
        marks,
        pages,
        out,
        owing,
        ..
    } = live;
    drop(dev);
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
        pages,
        out: out.map(|(name, _, place)| (name, place)),
        owing,
        matched_ahead,
        unwritten,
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
enum Road {
    Warm,
    Takeover,
    Cold,
}

const ROADS: [Road; 3] = [Road::Warm, Road::Takeover, Road::Cold];

const PUTS: u64 = 6;

#[derive(Debug)]
struct Put {
    name: u8,
    place: (u64, u32),
    bytes: Vec<u8>,
}

#[derive(Debug)]
struct Opened {
    strays: Vec<std::ops::Range<u64>>,
    found: Vec<Found>,
    puts: Vec<Put>,
    again: Vec<Found>,
}

fn payload_reads(control: &SimControl) -> Vec<std::ops::Range<u64>> {
    let capture = control.capture();
    assert!(!capture.overflow, "premise: the capture holds every submit");
    let payload_area = super::warm_sim::prefix() * IO_UNIT as u64;
    (capture.events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                operation: Operation::Read,
                device,
                ..
            } if device.end() > payload_area => Some(device.start()..device.end()),
            _ => None,
        })
        .collect()
}

fn put_behind<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut Successor<'s, '_>,
    control: &SimControl,
    (name, version): (u8, u64),
    payload: &[u8],
) -> Option<(u64, u32)> {
    let _ = storage.maintain(&mut WorkBudget::new(1 << 20));
    serve(storage);
    serve_fills(storage);
    let version = crate::storage::CacheVersion(version);
    let attempt = storage.begin_fill(&key(name), version, TRIES, &mut budget());
    let admitted = admit(storage, 0, payload.len());
    let body = Some(payload.len());
    let mut fill = (attempt.ok())?
        .reserve_storage(admitted, Some(0), body, TRIES, &mut budget())
        .ok()?;
    let records = storage.live_pool().unwrap().records();
    let locator = records[fill.id().slot_index()].locator();
    receive_all(&mut fill, volume, control, payload, 4096);
    settle_all(volume, control);
    let published = fill.publish(volume, u64::MAX, TRIES, &mut budget());
    settle_all(volume, control);
    published
        .is_ok()
        .then_some((locator.start_unit(), locator.len_units()))
}

fn log_opened(storage: &Storage<TestPlatform>, volume: &mut Successor<'_, '_>, start: u64) {
    let log = Suffix {
        session: volume.session(),
        start,
        certified: start,
        end: start + 16,
    };
    let identity = (Crc32c::detect(), shard());
    let opens =
        storage.with_suffix(|log_| log_.open(identity, (SUFFIX_LIMITS, &layout()), log, start));
    assert_eq!(
        opens,
        Ok(true),
        "premise: the opened tenure's suffix log opens"
    );
    storage.readiness.opened();
    volume.replaced();
}

fn opened<'s>(
    (seed, start, own, rounds): (u64, u64, Option<u8>, u64),
    storage: &'s Storage<TestPlatform>,
    volume: &mut Successor<'s, '_>,
    control: &SimControl,
) -> Opened {
    let strays = payload_reads(control);
    let found = looked(storage, volume, control);
    log_opened(storage, volume, start);
    let mut rng = SplitMix64::new(seed ^ 0x0BE4_1D00_7EA2_0695);
    let mut puts = Vec::new();
    for round in 0..rounds {
        let name = match (round, own) {
            (0, Some(name)) => name,
            _ => 1 + rng.below(u64::from(NAMES)) as u8,
        };
        let payload = bytes(BODIES[rng.below(2) as usize], seed ^ (0xAF7E_0000 + round));
        if let Some(place) = put_behind(storage, volume, control, (name, 1000 + round), &payload) {
            puts.push(Put {
                name,
                place,
                bytes: payload,
            });
        }
    }
    let again = looked(storage, volume, control);
    Opened {
        strays,
        found,
        puts,
        again,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Lost {
    Nothing,
    TailFrom(u64),
    BlockBelowTheEnd(u64),
}

fn lost_from(plan: &Plan, cut_at: usize, ran: &Ran, salt: u64) -> Lost {
    let stream = (cut_at as u64 + 1 + (salt << 32)).wrapping_mul(0xA24B_AED4_963E_E407);
    let mut rng = SplitMix64::new(plan.seed ^ stream);
    match rng.below(7) {
        0 | 1 => Lost::Nothing,
        2 | 3 => Lost::TailFrom(ran.stored),
        4 | 5 => Lost::TailFrom(ran.stored + rng.below(ran.head.saturating_sub(ran.stored) + 1)),
        _ if ran.stored == 0 => Lost::Nothing,
        _ => Lost::BlockBelowTheEnd(rng.below(ran.stored)),
    }
}

fn opened_behind(
    ran: &Ran,
    lost: Lost,
    road: Road,
    (seed, rounds, last): (u64, u64, bool),
) -> Result<Opened, MetadataOutcome> {
    let media: Media = match last {
        true => std::rc::Rc::clone(&ran.media),
        false => std::rc::Rc::new(std::cell::RefCell::new(ran.media.borrow().clone())),
    };
    let blocks = match lost {
        Lost::Nothing => 0..0,
        Lost::TailFrom(lsn) => lsn..BLOCKS,
        Lost::BlockBelowTheEnd(lsn) => lsn..lsn + 1,
    };
    for lsn in blocks {
        let at = block_unit(lsn) as usize * IO_UNIT;
        media.borrow_mut()[at..at + IO_UNIT].fill(0);
    }
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: ran.stored,
        end: ran.reserved,
    };
    let (opening, records, start) = match road {
        Road::Warm => (
            Opening::Restart,
            shard_store_with(named(), true, 4, (0, &[own])),
            ran.reserved,
        ),
        Road::Takeover => (
            Opening::Takeover,
            shard_store_with(named(), true, 4, (0, &[own])),
            ran.reserved,
        ),
        Road::Cold => (Opening::Takeover, store_naming_no_checkpoint(), 0),
    };
    let clocks = (wall(3000 * SECOND, (0, 0)), 300 * SECOND);
    let name = ran.out.map(|(name, _)| name);
    opened_on(
        opening,
        history_storage().0,
        &records,
        sim_attached(config_for(7), media, facts(BUFFER)),
        clocks,
        |storage, volume, control| opened((seed, start, name, rounds), storage, volume, control),
    )
}

#[derive(Debug, Default)]
struct Told {
    histories: usize,
    cuts: usize,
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
    page_ahead: usize,
    page_over_freed: usize,
    refused: u64,
    chosen: usize,
    chosen_owing: usize,
    chosen_false: usize,
    chosen_long: usize,
    opens: [usize; 3],
    puts: usize,
    over: usize,
    own: usize,
    matched_ahead: usize,
    unwritten: usize,
    every_road: bool,
}

fn judge(plan: &Plan, cut_at: usize, ran: &Ran, lost: Lost, found: &[Found]) -> usize {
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
                        && *status == ReadStatus::Complete
                        && *bytes == version.bytes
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
    let mut returned = 0;
    for name in 1..=NAMES {
        let Some(version) = standing(hole, name) else {
            continue;
        };
        let Some((block, at)) = version.removed else {
            continue;
        };
        returned += 1;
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
    returned
}

fn said(plan: &Plan, cut_at: usize, how: (Option<Lands>, Road, Lost)) -> String {
    format!(
        "seed {}, cut behind step {cut_at} with the landing {:?}, opened {:?}, suffix lost from {:?}",
        plan.seed, how.0, how.1, how.2
    )
}

fn judged(
    plan: &Plan,
    cut_at: usize,
    cut: &Ran,
    how: (Option<Lands>, Road, Lost),
    told: &mut Told,
) {
    let (lands, road, lost) = how;
    let seed = plan.seed ^ (cut_at as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    let rounds = if lands.is_some() || told.every_road {
        PUTS
    } else {
        2
    };
    told.opens[road as usize] += 1;
    let warm = road != Road::Cold;
    told.lost_tails += usize::from(warm && matches!(lost, Lost::TailFrom(_)));
    let below = warm && matches!(lost, Lost::BlockBelowTheEnd(_));
    told.lost_below += usize::from(below);
    let last = road == Road::Cold || !(lands.is_some() || told.every_road);
    let opened = match opened_behind(cut, lost, road, (seed, rounds, last)) {
        Ok(opened) => opened,
        Err(outcome) => {
            assert!(
                below,
                "{}: the load was refused {outcome:?} with no damaged block below the store's end {}; {plan:?}",
                said(plan, cut_at, how),
                cut.stored
            );
            told.refused_loads += 1;
            return;
        }
    };
    assert!(
        !below && opened.strays.is_empty(),
        "{}: the load ran over a damaged block below the store's end {}, or its open sent a read into the \
         payload area: {:?}; it found {:?}; {plan:?}",
        said(plan, cut_at, how),
        cut.stored,
        opened.strays,
        opened.found
    );
    match road {
        Road::Cold => assert!(
            opened.found.iter().all(|found| *found == Found::Missing),
            "{}: an open that names no checkpoint answers a key: {:?}; {plan:?}",
            said(plan, cut_at, how),
            opened.found
        ),
        _ => {
            told.returned += judge(plan, cut_at, cut, lost, &opened.found);
            told.matched_ahead += usize::from(cut.matched_ahead);
            let kept = match lost {
                Lost::TailFrom(end) => end,
                _ => u64::MAX,
            };
            told.unwritten += cut.unwritten.iter().filter(|&&lsn| lsn < kept).count();
        }
    }
    for name in 1..=NAMES {
        let put = opened.puts.iter().rev().find(|put| put.name == name);
        let (first, again) = (
            &opened.found[name as usize - 1],
            &opened.again[name as usize - 1],
        );
        let own = match (again, put) {
            (Found::Missing, _) => true,
            (found, None) => found == first,
            (
                Found::Read {
                    place,
                    status,
                    bytes,
                },
                Some(put),
            ) => {
                told.own += 1;
                *place == put.place && *status == ReadStatus::Complete && *bytes == put.bytes
            }
        };
        assert!(
            own,
            "{}: behind the PUTs of the opened tenure key {name} answers other bytes than its last PUT's, or than \
             the open found for it: units, status and length {:?} against the PUT's units {:?}; {plan:?}",
            said(plan, cut_at, how),
            match again {
                Found::Read {
                    place,
                    status,
                    bytes,
                } => Some((*place, *status, bytes.len())),
                Found::Missing => None,
            },
            put.map(|put| put.place)
        );
    }
    told.puts += opened.puts.len();
    let over = |put: &&Put| cut.out.is_some_and(|(_, place)| overlap(put.place, place));
    told.over += opened.puts.iter().filter(over).count();
}

fn drawn(seeds: std::ops::Range<u64>, every_road: bool) -> Told {
    let _region = regioned(BLOCKS);
    let mut told = Told {
        every_road,
        ..Told::default()
    };
    for seed in seeds {
        let plan = Plan::of(seed);
        let whole = ran(&plan, usize::MAX, None);
        told.histories += 1;
        told.ahead_over_freed += usize::from(whole.marks.ahead_over_freed);
        told.page_ahead += usize::from(whole.marks.page_ahead);
        told.page_over_freed += usize::from(whole.marks.page_over_freed);
        told.evicted += whole.marks.evicted;
        told.replaced += whole.marks.replaced;
        told.invalidated += whole.marks.invalidated;
        told.unplaced += whole.marks.unplaced;
        told.unpublished += whole.marks.unpublished;
        told.refused += whole.marks.refused;
        for cut_at in 0..=whole.steps {
            let cut = ran(&plan, cut_at, None);
            let lost = lost_from(&plan, cut_at, &cut, 0);
            told.cuts += 1;
            let one = [ROADS[(seed as usize + cut_at) % 3]];
            let roads = if every_road { &ROADS[..] } else { &one[..] };
            for road in roads {
                judged(&plan, cut_at, &cut, (None, *road, lost), &mut told);
            }
        }
        for page in &whole.pages {
            for (index, lands) in LANDS.into_iter().enumerate() {
                let cut = ran(&plan, page.step, Some(lands));
                assert_eq!(
                    (cut.steps, cut.pages.last()),
                    (page.step, Some(page)),
                    "premise: seed {seed}: the chosen landing cuts the step behind the header's submit"
                );
                told.chosen += 1;
                told.chosen_owing += usize::from(cut.owing.0);
                told.chosen_false += usize::from(cut.owing.1);
                told.chosen_long += usize::from(page.commands > 2);
                for (road, salt) in ROADS.into_iter().zip(1..) {
                    let lost = lost_from(&plan, page.step, &cut, salt + 3 * index as u64);
                    judged(&plan, page.step, &cut, (Some(lands), road, lost), &mut told);
                }
            }
        }
    }
    told
}

#[test]
fn drawn_histories_over_an_open_suffix_bring_back_no_object_over_units_written_ahead_of_a_check() {
    let told = drawn(0..40, false);
    let kinds = [
        (
            "commands ahead over a freed place",
            told.ahead_over_freed,
            4,
        ),
        ("evictions", told.evicted as usize, 6),
        ("replacements", told.replaced as usize, 18),
        ("invalidations", told.invalidated as usize, 30),
        ("cuts with a lost tail", told.lost_tails, 900),
        (
            "loads refused over a block below the end",
            told.refused_loads,
            80,
        ),
        ("removed objects brought back", told.returned, 350),
        ("headers sent with a piece owed", told.page_ahead, 25),
        ("such headers over a freed place", told.page_over_freed, 4),
        ("publications refused", told.refused as usize, 30),
        ("chosen landings with a piece owed", told.chosen_owing, 350),
        ("chosen landings with a false piece", told.chosen_false, 60),
        ("chosen landings of three commands", told.chosen_long, 180),
        ("restarts", told.opens[0], 900),
        ("takeovers", told.opens[1], 900),
        ("opens that name no checkpoint", told.opens[2], 900),
        ("later PUTs over the cut fill's units", told.over, 1200),
        ("keys that answer their last PUT", told.own, 5000),
        (
            "warm opens over a piece with the removed object's checksum landed ahead of its header",
            told.matched_ahead,
            1,
        ),
        (
            "evicted objects whose units stood unwritten behind their durable removal at a warm open",
            told.unwritten,
            20,
        ),
    ];
    for (kind, ran, floor) in kinds {
        assert!(ran >= floor, "{kind}: {ran} below {floor}: {told:?}");
    }
    assert_eq!(
        (told.refused_loads, told.unplaced + told.unpublished <= 8),
        (told.lost_below, true),
        "premise: {told:?}"
    );
}

#[test]
#[ignore = "two thousand drawn histories, each cut opened three ways, take minutes"]
fn many_drawn_histories_over_an_open_suffix_bring_back_no_object_over_units_written_ahead_of_a_check()
 {
    let told = drawn(40..2_048, true);
    println!("{told:?}");
}

const WHOLE: usize = BODIES[1];

#[derive(Debug, Clone, Copy, PartialEq)]
enum PowerLost {
    AheadOfTheRecord,
    BehindTheRecord,
    AheadOfThePayload,
    BehindThePayload,
}

struct EvictedCut {
    media: Media,
    certified: u64,
    recorded: bool,
    stood: (u64, u32),
    taken: Option<(u64, u32)>,
    sent: Vec<(u64, u32)>,
}

fn two_objects() -> Storage<TestPlatform> {
    let clean_reserve = 1;
    storage_bodied(20 + clean_reserve, WHOLE)
}

fn evicted_then(power: PowerLost) -> EvictedCut {
    let storage = two_objects();
    let buffers = arena_with(8, 9);
    let mut dev = cold(&storage, &buffers);
    assert!(open(&storage), "premise: the suffix log opens");
    dev.volume.lend_ahead(true);
    let ids = [1, 2].map(|n| {
        let mut fill = reserve(&storage, &key(n), 0, WHOLE).expect("premise: the pool holds two");
        dev.fill(&mut fill, &bytes(WHOLE, n.into()));
        let published = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget());
        published.expect("premise: the object publishes").id()
    });
    assert!(
        settle(&storage, &mut dev),
        "premise: both INSERT blocks persist"
    );
    serve(&storage);
    let (stood, start) = placed(&storage, ids[0].slot_index());
    let evicted = (0..8).find_map(|_| {
        let step = storage.evict_step(&mut WorkBudget::new(1 << 16), |_, _| true);
        step.expect("premise: the eviction step runs").commit
    });
    assert!(
        matches!(evicted, Some(Commit::Evicted { victim, .. }) if victim == ids[0]),
        "premise: the owner evicts key 1: {evicted:?}"
    );
    let extent = start..start + u64::from(stood.1) * IO_UNIT as u64;
    let on_medium = |dev: &Device<'_, '_>| {
        (dev.control).device(start as usize, (extent.end - extent.start) as usize)
    };
    let sent = |dev: &Device<'_, '_>| -> Vec<_> {
        let capture = dev.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every submit");
        (capture.events.iter())
            .filter_map(|event| match *event {
                Captured::Submitted {
                    token,
                    operation: Operation::Write,
                    device,
                    ..
                } if extent.contains(&device.start()) => Some((token, device)),
                _ => None,
            })
            .collect()
    };
    let mut expected = on_medium(&dev);
    dev.control.clear_capture();
    let (mut packets, mut lent, mut upload) = (Vec::new(), Vec::new(), None);
    if power == PowerLost::BehindTheRecord {
        assert!(
            settle(&storage, &mut dev),
            "premise: the REMOVE's block persists"
        );
    }
    if matches!(
        power,
        PowerLost::AheadOfThePayload | PowerLost::BehindThePayload
    ) {
        let reserved = (0..64).find_map(|_| {
            serve(&storage);
            serve_fills(&storage);
            let later = crate::storage::CacheVersion(1);
            let fill = try_reserve_version(&storage, &key(1), later, 0, WHOLE);
            if fill.is_none() {
                tick(&mut dev.volume, &dev.control);
                let end = prefix(&dev);
                dev.volume.certify_to(end);
            }
            fill
        });
        let mut fill = reserved.expect("premise: the upload finds room behind the eviction");
        let first = fill.lends(&dev.volume).expect("premise: the fill lends");
        for range in pieces_of(WHOLE, first) {
            let sends = CHUNK - first + range.end == 2 * BUFFER as usize;
            if sends && power == PowerLost::AheadOfThePayload {
                break;
            }
            let body = matching(&bytes(WHOLE, 1)[range], 0);
            let mut packet = buffers.acquire(PoolKind::ReadResponse).unwrap();
            packet.bytes_mut()[IO_UNIT..IO_UNIT + body.len()].copy_from_slice(&body);
            let piece = packet.source(IO_UNIT..IO_UNIT + body.len()).unwrap();
            let (piece, sum) = (piece.hold().unwrap(), Crc32c::detect().checksum(&body));
            let offered = fill.lend(&mut dev.volume, piece, sum, &mut ample_io());
            assert!(offered.is_ok(), "premise: the fill takes each piece");
            packets.push(packet);
            lent.extend_from_slice(&body);
            if sends {
                break;
            }
        }
        upload = Some(fill);
    }
    let taken = upload
        .as_ref()
        .map(|fill| placed(&storage, fill.id().slot_index()).0);
    let commands = sent(&dev);
    for (token, device) in &commands {
        dev.control.execute(*token);
        let (at, len) = (
            (device.start() - start) as usize,
            device.byte_len() as usize,
        );
        expected[at..at + len].copy_from_slice(&lent[lent.len() - len..]);
    }
    assert!(
        on_medium(&dev) == expected,
        "premise: the medium takes the bytes of the upload's commands and no other"
    );
    let _ = dev.control.cut(0xC7);
    let media = dev.control.shared_media().borrow().clone();
    let session = predecessor_session().get();
    let recorded = range_records(&media, session, 0..prefix(&dev))
        .iter()
        .any(|record| matches!(record, Record::Remove { identity, .. } if identity.key == key(1)));
    let certified = dev.volume.certified_to();
    drop(upload);
    drop(dev);
    drop(packets);
    EvictedCut {
        media: std::rc::Rc::new(std::cell::RefCell::new(media)),
        certified,
        recorded,
        stood,
        taken,
        sent: (commands.iter())
            .map(|(_, device)| (device.start() - start, device.byte_len()))
            .collect(),
    }
}

struct Reopened {
    found: Vec<Found>,
    puts: [Option<(u64, u32)>; 2],
    again: Vec<Found>,
}

fn reopened(cut: &EvictedCut) -> Reopened {
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: cut.certified,
        end: 16,
    };
    let media = std::rc::Rc::clone(&cut.media);
    opened_on(
        Opening::Restart,
        two_objects(),
        &shard_store_with(named(), true, 4, (0, &[own])),
        sim_attached(config_for(7), media, facts(BUFFER)),
        (wall(3000 * SECOND, (0, 0)), 300 * SECOND),
        |storage, volume, control| {
            let found = looked(storage, volume, control);
            log_opened(storage, volume, own.end);
            let puts = [3, 4].map(|n| {
                let body = bytes(WHOLE, n.into());
                put_behind(storage, volume, control, (n, 1000), &body)
            });
            Reopened {
                found,
                puts,
                again: looked(storage, volume, control),
            }
        },
    )
    .expect("premise: the restart opens")
}

fn answers(found: &[Found]) -> Vec<String> {
    (1..=4)
        .map(|n: u8| match &found[n as usize - 1] {
            Found::Missing => "missing".to_owned(),
            Found::Read {
                status: ReadStatus::Complete,
                bytes: read,
                ..
            } if *read == bytes(WHOLE, n.into()) => "whole".to_owned(),
            Found::Read { status, bytes, .. } => {
                format!("{status:?} with {} bytes of another object", bytes.len())
            }
        })
        .collect()
}

#[test]
fn a_cut_behind_an_upload_s_first_payload_command_over_an_evicted_object_s_units_serves_none_of_the_upload_s_bytes()
 {
    let ahead = reopened(&evicted_then(PowerLost::AheadOfTheRecord));
    assert_eq!(
        answers(&ahead.found),
        ["whole", "whole", "missing", "missing"],
        "a cut ahead of the removal's record: the restart serves the evicted object whole"
    );
    let cut = evicted_then(PowerLost::BehindThePayload);
    assert_eq!(
        (cut.taken, &cut.sent[..]),
        (Some(cut.stood), &[(BUFFER.into(), BUFFER)][..]),
        "premise: the upload holds the evicted object's units, and its first payload command alone landed with \
         every piece owed"
    );
    assert_eq!(
        answers(&reopened(&cut).found),
        ["missing", "whole", "missing", "missing"],
        "a cut behind the upload's first payload command, whose chunks have the evicted object's checksums"
    );
    assert!(
        cut.recorded,
        "the removal's block is durable ahead of the upload's first payload command"
    );
}

#[test]
fn a_cut_between_an_eviction_s_durable_record_and_the_first_payload_command_misses_the_key_and_gives_its_units_out_once()
 {
    for power in [PowerLost::BehindTheRecord, PowerLost::AheadOfThePayload] {
        let cut = evicted_then(power);
        let taken = (power == PowerLost::AheadOfThePayload).then_some(cut.stood);
        assert_eq!(
            (cut.recorded, cut.taken, &cut.sent[..]),
            (true, taken, &[][..]),
            "{power:?}: premise: the removal's block is durable and no command went to the object's units"
        );
        let seen = reopened(&cut);
        assert_eq!(
            answers(&seen.found),
            ["missing", "whole", "missing", "missing"],
            "{power:?}: the restart misses the evicted key"
        );
        assert_eq!(
            seen.puts,
            [Some(cut.stood), None],
            "{power:?}: one PUT takes the evicted object's units and the next finds no room"
        );
        assert_eq!(
            answers(&seen.again),
            ["missing", "whole", "whole", "missing"],
            "{power:?}: the object that stood and the one PUT each read their own bytes"
        );
    }
}

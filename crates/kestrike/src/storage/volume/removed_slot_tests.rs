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
//! the position of the record's block (a position packs the LSN into the high 32 bits, so that is
//! `(lsn << 32) + 1`), no service before the prefix passed the LSN changed the free units, and the service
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

use super::super::budget::WorkBudget;
use super::super::checkpoint::SuffixLimits;
use super::super::device::BufferArena;
use super::super::device::sim::media;
use super::super::publication_tests::{drain as serve, publish as fill};
use super::super::publish_tests::key;
use super::super::record::Crc32c;
use super::super::session_at;
use super::super::store_tests::shard;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{Device, MEDIA, arena_with, attach_under, bootstrap};
use super::super::{ServingAuthority, Storage};
use super::bootstrap_tests::tick;
use super::warm_sim::{layout, storage};

/// The limits of the owner's suffix simulation: a block seals at the next delta stage, and no record stalls.
const LIMITS: SuffixLimits = SuffixLimits {
    flush_ns: 0,
    queue_blocks: 8,
    oldest_ns: 1 << 40,
    uncertified: 16,
};

/// The session of the tenure, the one the owner's suffix simulation attaches under.
fn session() -> crate::storage::Session {
    session_at(3, 3)
}

/// A cold tenure over fresh media, bootstrapped to `Live`, whose suffix never opened.
fn cold<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
) -> Device<'s, 'a> {
    let store = media(MEDIA);
    let authority = ServingAuthority::fixture_under(session());
    let (mut volume, control) = attach_under(storage, buffers, &store, authority).expect("attach");
    bootstrap(&mut volume, &control);
    Device { volume, control }
}

/// Opens `storage`'s suffix log under the tenure's session over `[0, 16)`, and returns whether admission opened.
fn open(storage: &Storage<TestPlatform>) -> bool {
    let own = Suffix {
        session: session().get(),
        start: 0,
        certified: 0,
        end: 16,
    };
    let opened = storage
        .with_suffix(|log| log.open((Crc32c::detect(), shard()), (LIMITS, &layout()), own, 0));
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
        ((seen.lsn << 32) + 1, &[][..]),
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

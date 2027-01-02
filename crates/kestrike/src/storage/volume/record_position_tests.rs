//! What a recorded removal hands out, and how the tenure's journal reads the block at a record's position.
//!
//! Each test runs on one thread over one storage and one simulated volume whose suffix log is open over the blocks
//! `[0, 16)`. The platform's clock stands still, so an open block ages only where the test says so.
//!
//! - An invalidation of a published key returns, in `Invalidation::recorded`, the key and the cache version the
//!   fill published and the position of the record's last block. The expected position comes from the log's open
//!   block as the test reads it before the change: that block's LSN above `LSN_SHIFT`, with no bit below. The
//!   expected record comes from the medium: the block at that LSN, once the volume's ticks wrote it, decodes to one
//!   REMOVE by invalidation of that key and version. The wrong forms are a removal that hands out the invalidated
//!   key in the stored key's place, the log's head behind the append, and a record of another cause.
//! - Under a log that never opened the removal appends no record, and `recorded` reads `None` beside a removed
//!   allocation.
//! - `Storage::recording` reads a position's block `Pending` while the durable prefix stands at the block's LSN,
//!   and `Durable` once it stands one past it: the comparison is strict. The wrong form `<=` reads the first
//!   `Durable` with the block unwritten.
//! - The reading sends the block ahead of its flush interval. Under a flush interval the still clock never
//!   reaches, ticks alone leave the block unwritten, and the ticks behind one reading write it.
//! - A block that the log's close dropped reads `Lost`, and a block that was durable ahead of the close still
//!   reads `Durable`: the two are told apart, and neither reads `Pending`.

use std::sync::atomic::Ordering;

use super::super::Storage;
use super::super::capture::Recording;
use super::super::publication_tests::{DEADLINE, payload};
use super::super::publish_tests::{TRIES, budget, key};
use super::super::recovery::LSN_SHIFT;
use super::super::recovery::delta::{Cause, Record};
use super::super::recovery::suffix::SuffixLimits;
use super::super::remove::Recorded;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{Device, arena_with};
use super::super::writable_tests::try_reserve_version;
use super::super::{CacheVersion, Invalidation};
use super::bootstrap_tests::tick;
use super::removed_slot_tests::{head, open, open_under, settle};
use super::warm_sim::{SUFFIX_LIMITS, cold, predecessor_session, range_records, storage};

/// The cache version the fixture's fill publishes: nonzero, so a removal that hands out a default shows.
const VERSION: u64 = 7;

/// A flush interval that the still clock never reaches: an open block under it seals only where it is hastened.
const UNREACHED: SuffixLimits = SuffixLimits {
    flush_ns: 1 << 30,
    oldest_ns: 1 << 40,
    ..SUFFIX_LIMITS
};

/// The ticks a test gives the volume to write one block.
const TICKS: usize = 16;

/// Publishes `key(n)` at [`VERSION`] with forty bytes, and returns whether the fill published.
fn publish<'s, 'a>(storage: &'s Storage<TestPlatform>, dev: &mut Device<'s, 'a>, n: u8) -> bool {
    let named = key(n);
    let reserved = try_reserve_version(storage, &named, CacheVersion(VERSION), 4, 40);
    reserved.is_some_and(|mut reserved| {
        dev.fill(&mut reserved, &payload(&named, &[n; 40]));
        (reserved.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())).is_ok()
    })
}

/// Invalidates `key(n)`.
fn invalidate(storage: &Storage<TestPlatform>, n: u8) -> Option<Invalidation> {
    storage.invalidate(&key(n), TRIES, &mut budget()).ok()
}

/// The durable prefix the volume's tick published.
fn prefix(dev: &Device<'_, '_>) -> u64 {
    dev.volume.journal_words.prefix.load(Ordering::Acquire)
}

/// Ticks the volume [`TICKS`] times.
fn ticked(dev: &mut Device<'_, '_>) {
    for _ in 0..TICKS {
        tick(&mut dev.volume, &dev.control);
    }
}

#[test]
fn an_invalidation_hands_out_the_key_the_version_and_the_position_that_its_record_names() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    let opened = open(&storage);
    let published = publish(&storage, &mut dev, 1) && settle(&storage, &mut dev);
    let lsn = head(&storage);
    let done = invalidate(&storage, 1);
    let absent = invalidate(&storage, 2);
    let settled = settle(&storage, &mut dev);
    let media = dev.control.shared_media();
    let written = range_records(&media.borrow(), predecessor_session().get(), lsn..lsn + 1);

    drop(dev);
    drop(buffers);
    drop(storage);

    assert!(
        opened && published && settled,
        "premise: the log opened, the key published and the removal's block was written"
    );
    let done = done.expect("premise: the invalidation is acknowledged");
    assert!(
        done.removed.is_some(),
        "premise: the invalidation ended the key's mapping"
    );
    assert_eq!(
        done.recorded,
        Some(Recorded {
            key: key(1),
            version: CacheVersion(VERSION),
            position: lsn << LSN_SHIFT,
        }),
        "the removal hands out the stored key, the published version and the position of block {lsn}, the \
         log's open block ahead of the change"
    );
    let [
        Record::Remove {
            identity,
            cause: Cause::Invalidate,
        },
    ] = written.as_slice()
    else {
        panic!("block {lsn} on the medium holds one REMOVE by invalidation: {written:?}");
    };
    assert_eq!(
        (identity.key, identity.version),
        (key(1), VERSION),
        "the record at the position names the key and the version that the removal handed out"
    );
    let absent = absent.expect("premise: the invalidation of an absent key is acknowledged");
    assert_eq!(
        (absent.removed, absent.recorded),
        (None, None),
        "an invalidation that ends no mapping hands out no record"
    );
}

#[test]
fn a_removal_under_a_log_that_never_opened_hands_out_no_record() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    let published = publish(&storage, &mut dev, 1);
    let done = invalidate(&storage, 1);
    let tail = storage.pool().suffix_tail.load(Ordering::Acquire);

    drop(dev);
    drop(buffers);
    drop(storage);

    assert!(published, "premise: the key published");
    let done = done.expect("premise: the invalidation is acknowledged");
    assert_eq!(
        (done.removed.is_some(), tail),
        (true, 0),
        "premise: the invalidation ended the mapping and recorded no removal"
    );
    assert_eq!(
        done.recorded, None,
        "a removal that appended no record hands out none"
    );
}

#[test]
fn the_journal_reads_a_position_pending_at_the_durable_end_and_durable_strictly_behind_it() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    let opened = open_under(&storage, UNREACHED);
    let published = publish(&storage, &mut dev, 1);
    // The fill's block goes ahead of its flush interval, so the removal's block is the log's next.
    let first = head(&storage);
    let sent = (storage.with_suffix(|log| log.hasten(first))).is_ok();
    let settled = settle(&storage, &mut dev);
    let lsn = head(&storage);
    let position = invalidate(&storage, 1)
        .and_then(|done| done.recorded)
        .map(|recorded| recorded.position);
    ticked(&mut dev);
    let unhastened = prefix(&dev);
    let mut readings = Vec::new();
    for _ in 0..TICKS {
        let reading = position.map(|position| storage.recording(position));
        readings.push((prefix(&dev), reading));
        tick(&mut dev.volume, &dev.control);
    }

    drop(dev);
    drop(buffers);
    drop(storage);

    assert!(
        opened && published && sent && settled && first < lsn,
        "premise: the log opened, the key published and its INSERT's block {first} was written: {lsn}"
    );
    assert_eq!(
        position,
        Some(lsn << LSN_SHIFT),
        "premise: the removal's record lies in block {lsn}"
    );
    assert_eq!(
        unhastened, lsn,
        "premise: under a flush interval the still clock never reaches, {TICKS} ticks leave block {lsn} \
         unwritten"
    );
    let at_the_end: Vec<_> = (readings.iter())
        .filter(|(prefix, _)| *prefix == lsn)
        .map(|(_, reading)| *reading)
        .collect();
    assert!(
        !at_the_end.is_empty() && at_the_end.iter().all(|r| *r == Some(Recording::Pending)),
        "each reading with the durable prefix at block {lsn} is pending; the wrong form `<=` reads it \
         durable: {readings:?}"
    );
    let behind: Vec<_> = (readings.iter())
        .filter(|(prefix, _)| *prefix > lsn)
        .map(|(_, reading)| *reading)
        .collect();
    assert!(
        !behind.is_empty() && behind.iter().all(|r| *r == Some(Recording::Durable)),
        "the first reading sent block {lsn} ahead of its flush interval, the ticks behind it wrote the block, \
         and each reading with the durable prefix past it is durable: {readings:?}"
    );
}

#[test]
fn a_block_that_the_log_s_close_dropped_reads_lost_and_a_durable_one_still_reads_durable() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    let opened = open_under(&storage, UNREACHED);
    let published = publish(&storage, &mut dev, 1) && publish(&storage, &mut dev, 2);
    let first = head(&storage);
    let sent = (storage.with_suffix(|log| log.hasten(first))).is_ok();
    let settled = settle(&storage, &mut dev);
    let durable = invalidate(&storage, 1).and_then(|done| done.recorded);
    let hastened = durable.map(|recorded| storage.recording(recorded.position));
    let written = settle(&storage, &mut dev);
    let dropped = invalidate(&storage, 2).and_then(|done| done.recorded);
    let open_block = dropped.map(|recorded| storage.recording(recorded.position));
    let closed = storage.with_suffix(|log| log.close()).is_ok();
    ticked(&mut dev);
    let behind_the_close = (
        durable.map(|recorded| storage.recording(recorded.position)),
        dropped.map(|recorded| storage.recording(recorded.position)),
    );

    drop(dev);
    drop(buffers);
    drop(storage);

    assert!(
        opened && published && sent && settled && written && closed,
        "premise: the log opened, both keys published, the first removal's block was written and the log closed"
    );
    assert_eq!(
        (hastened, open_block),
        (Some(Recording::Pending), Some(Recording::Pending)),
        "premise: each removal's block stood unwritten at its first reading"
    );
    assert_eq!(
        behind_the_close,
        (Some(Recording::Durable), Some(Recording::Lost)),
        "behind the close the written block reads durable and the block the close dropped reads lost, and \
         no tick changes that"
    );
}

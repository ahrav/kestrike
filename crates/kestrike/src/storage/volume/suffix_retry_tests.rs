//! The writes of one suffix block may fail `metadata_retries` times and no more.
//!
//! A volume attached on the simulated device opens its tenure's suffix log and records two changes, each sealed
//! into its own block. Writes of the first block complete with a device error `metadata_retries` times, the most
//! the bound allows, and the block then persists. Every write of the second block completes with a device error.
//! The run returns what it saw as a value after its fixtures are gone, and the tests assert on that value.

use super::super::budget::WorkBudget;
use super::super::checkpoint::SuffixLimits;
use super::super::device::sim::{Fault, SimControl, media};
use super::super::device::{BufferArena, DeviceStatus, Operation};
use super::super::publication_tests::publish;
use super::super::publish_tests::key;
use super::super::record::Crc32c;
use super::super::recovery::session_at;
use super::super::store_tests::shard;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    Device, MEDIA, TestVolume, arena_with, attach_under, bootstrap,
};
use super::super::{IO_UNIT, MetadataOutcome, ServingAuthority, Storage};
use super::bootstrap_tests::submitted;
use super::warm::sim_tests::{block_unit, layout, storage};
use crate::failover::records::Suffix;
use crate::index::ShardIndex;

/// A block seals at the next delta stage, and under the fixture's one-sample clock no record stalls.
const LIMITS: SuffixLimits = SuffixLimits {
    flush_ns: 0,
    queue_blocks: 8,
    oldest_ns: 1 << 40,
    uncertified: 16,
};

/// The ticks each phase of the scenario may take.
const TICKS: usize = 256;

/// The ticks the scenario runs after the second block's phase, with no fault.
const LATER_TICKS: usize = 32;

/// One tick of the device and the volume; the parked recovery helpers then release the terminals of the jobs they
/// ran, as the volume's own simulation tests tick.
fn tick(volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    let mut out = Vec::with_capacity(16);
    control.tick(64);
    let _ = volume.poll_storage(0, &mut out);
    if let Some((ran, released)) = volume
        .metadata
        .helpers
        .as_mut()
        .and_then(|helpers| helpers.parked())
    {
        released.extend(ran.drain(..));
    }
}

/// A cold tenure over fresh media with its suffix log open over the blocks `[0, end)` of the layout's delta region.
fn tenure<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    end: u64,
) -> Device<'s, 'a> {
    let session = session_at(3, 3);
    let own = Suffix {
        session: session.get(),
        start: 0,
        certified: 0,
        end,
    };
    let store = media(MEDIA);
    let authority = ServingAuthority::fixture_under(session);
    let (mut volume, control) = attach_under(storage, buffers, &store, authority).expect("attach");
    bootstrap(&mut volume, &control);
    let opened = storage
        .with_suffix(|log| log.open((Crc32c::detect(), shard()), (LIMITS, &layout()), own, 0));
    assert_eq!(opened, Ok(true), "premise: the tenure's suffix log opens");
    Device { volume, control }
}

/// The write commands the device has seen for the block of LSN `lsn`, in submission order.
fn block_writes(control: &SimControl, lsn: u64) -> Vec<super::super::device::CommandToken> {
    let unit = u64::from(block_unit(lsn));
    (submitted(control, Operation::Write).into_iter())
        .filter(|&(_, start)| start / IO_UNIT as u64 == unit)
        .map(|(token, _)| token)
        .collect()
}

/// Whether the suffix log holds no record and the volume gave it its last write's result. Read under the capture
/// mutex directly, so the probe publishes no due time the delta stage should have published.
fn drained(storage: &Storage<TestPlatform>, volume: &TestVolume<'_, '_>) -> bool {
    let idle = storage.pool().capture_lock().unwrap().suffix.idle();
    idle && volume.metadata.delta.is_none()
}

/// What one run of the scenario saw.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    /// The volume's `metadata_retries`.
    retries: u32,
    /// The LSNs of the first and the second block.
    blocks: (u64, u64),
    /// Writes of the first block the scenario failed, and all its writes the device saw.
    first_failed: usize,
    first_writes: usize,
    /// After the first block's phase: whether the log drained, the durable prefix, the outcome and the cutoff.
    first_drained: bool,
    first_durable: u64,
    first_outcome: MetadataOutcome,
    first_closed: bool,
    /// Writes of the second block the scenario failed, and the outcome and the cutoff when its phase ended.
    second_failed: usize,
    second_outcome: MetadataOutcome,
    second_closed: bool,
    /// The durable prefix when the second block's phase ended.
    second_durable: u64,
    /// Writes of the second block the device saw when its phase ended and after the later ticks.
    second_writes: usize,
    later_writes: usize,
    /// The outcome and the cutoff after the later ticks.
    later_outcome: MetadataOutcome,
    later_closed: bool,
}

/// Runs the scenario: the first block's first `fail_first` writes complete with a device error, and so does every
/// write of the second block when `fail_second` holds.
fn run(fail_first: impl FnOnce(u32) -> usize, fail_second: bool) -> Seen {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let retries = dev.volume.metadata.retries;
    let fail_first = fail_first(retries);
    let error = || Fault::Status(DeviceStatus::Kernel(-5));
    let service = |storage: &Storage<TestPlatform>| {
        for shard in 0..2 {
            let mut budget = WorkBudget::new(1 << 20);
            storage
                .service_fills(ShardIndex(shard), 8, &mut budget)
                .unwrap();
        }
    };

    // The first change: a publication, whose INSERT record seals into the first block.
    let first = storage.with_suffix(|log| log.head()).unwrap();
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).expect("premise: the fill publishes"));
    service(&storage);
    let (mut first_failed, mut seen) = (0, 0);
    let mut first_drained = false;
    for _ in 0..TICKS {
        first_drained = drained(&storage, &dev.volume);
        if first_drained || dev.volume.metadata_outcome() != MetadataOutcome::Open {
            break;
        }
        tick(&mut dev.volume, &dev.control);
        let writes = block_writes(&dev.control, first);
        for &token in &writes[seen..] {
            if first_failed < fail_first {
                dev.control.fault(token, error());
                first_failed += 1;
            }
        }
        seen = writes.len();
    }
    let first_writes = block_writes(&dev.control, first).len();
    let first_durable = storage.with_suffix(|log| log.durable()).unwrap();
    let first_outcome = dev.volume.metadata_outcome();
    let first_closed = storage.is_closed();

    // The second change: an invalidation, whose REMOVE record seals into the second block.
    let second = storage.with_suffix(|log| log.head()).unwrap();
    let mut budget = WorkBudget::new(1 << 20);
    let removed = storage.invalidate(&key(1), 4, &mut budget);
    let removed = removed.is_ok_and(|invalidated| invalidated.removed.is_some());
    let (mut second_failed, mut seen) = (0, 0);
    for _ in 0..TICKS {
        if !removed || dev.volume.metadata_outcome() != MetadataOutcome::Open {
            break;
        }
        if !fail_second && drained(&storage, &dev.volume) {
            break;
        }
        tick(&mut dev.volume, &dev.control);
        let writes = block_writes(&dev.control, second);
        for &token in &writes[seen..] {
            if fail_second {
                dev.control.fault(token, error());
                second_failed += 1;
            }
        }
        seen = writes.len();
    }
    let second_outcome = dev.volume.metadata_outcome();
    let second_closed = storage.is_closed();
    let second_durable = storage.with_suffix(|log| log.durable()).unwrap();
    let second_writes = block_writes(&dev.control, second).len();

    // Later ticks, none of them faulted.
    for _ in 0..LATER_TICKS {
        tick(&mut dev.volume, &dev.control);
    }
    let seen = Seen {
        retries,
        blocks: (first, second),
        first_failed,
        first_writes,
        first_drained,
        first_durable,
        first_outcome,
        first_closed,
        second_failed,
        second_outcome,
        second_closed,
        second_durable,
        second_writes,
        later_writes: block_writes(&dev.control, second).len(),
        later_outcome: dev.volume.metadata_outcome(),
        later_closed: storage.is_closed(),
    };
    assert!(
        removed,
        "premise: the invalidation removes the published object: {seen:?}"
    );
    seen
}

/// The first block fails `metadata_retries` times and then persists: the metadata stays `Open`, admission stays
/// open and the durable prefix passes the block. Every write of the second block then fails: after one attempt and
/// `metadata_retries` retries, counted from zero for this block, the metadata is `MetadataFailed` and admission is
/// closed, and the later ticks submit no further write of the block.
#[test]
fn a_block_that_fails_more_than_metadata_retries_times_ends_the_metadata_and_closes_admission() {
    let seen = run(|retries| retries as usize, true);
    let retries = seen.retries as usize;
    assert!(
        retries >= 1,
        "premise: the fixture's volume retries a metadata write: {seen:?}"
    );
    assert_eq!(
        seen.blocks.1,
        seen.blocks.0 + 1,
        "premise: each change seals its own block: {seen:?}"
    );

    assert_eq!(
        (seen.first_failed, seen.first_writes),
        (retries, retries + 1),
        "the first block fails metadata_retries times and its next write persists: {seen:?}"
    );
    assert!(
        seen.first_drained,
        "the first block gets its Written terminal: {seen:?}"
    );
    assert_eq!(
        seen.first_durable, seen.blocks.1,
        "the durable prefix passes the first block: {seen:?}"
    );
    assert_eq!(
        (seen.first_outcome, seen.first_closed),
        (MetadataOutcome::Open, false),
        "a block that failed metadata_retries times and then persisted leaves the metadata Open and \
         admission open: {seen:?}"
    );

    assert_eq!(
        seen.second_failed,
        retries + 1,
        "the second block is written once and retried metadata_retries times, its count starting at zero, \
         and is then taken no more: {seen:?}"
    );
    assert_eq!(
        (seen.second_outcome, seen.second_closed),
        (MetadataOutcome::MetadataFailed, true),
        "a block whose write failed more than metadata_retries times ends the metadata MetadataFailed, \
         which closes admission: {seen:?}"
    );
    assert_eq!(
        seen.second_durable, seen.blocks.1,
        "the failed block never becomes durable: {seen:?}"
    );
    assert_eq!(
        (seen.second_writes, seen.later_writes),
        (retries + 1, retries + 1),
        "later ticks submit no further write of the failed block: {seen:?}"
    );
    assert_eq!(
        (seen.later_outcome, seen.later_closed),
        (MetadataOutcome::MetadataFailed, true),
        "the end is final: {seen:?}"
    );
}

/// Without the fault: the same two changes with no failed write. Each block is written once and
/// persists, the metadata stays `Open` and admission stays open through the later ticks.
#[test]
fn two_blocks_whose_writes_succeed_leave_the_metadata_open() {
    let seen = run(|_| 0, false);
    assert_eq!(
        seen.blocks.1,
        seen.blocks.0 + 1,
        "premise: each change seals its own block: {seen:?}"
    );
    assert_eq!((seen.first_failed, seen.second_failed), (0, 0), "{seen:?}");
    assert_eq!(
        (seen.first_writes, seen.second_writes, seen.later_writes),
        (1, 1, 1),
        "each block is written once: {seen:?}"
    );
    assert!(seen.first_drained, "the first block persists: {seen:?}");
    assert_eq!(
        (seen.first_durable, seen.second_durable),
        (seen.blocks.1, seen.blocks.1 + 1),
        "the durable prefix passes each block: {seen:?}"
    );
    assert_eq!(
        [
            (seen.first_outcome, seen.first_closed),
            (seen.second_outcome, seen.second_closed),
            (seen.later_outcome, seen.later_closed),
        ],
        [(MetadataOutcome::Open, false); 3],
        "with no failed write the metadata stays Open and admission open: {seen:?}"
    );
}

//! The seven partitions of one buffer pool, all filled at once.
//!
//! Per pool, `free + application + storage + quarantined + posted +
//! nic_held + retired = count` after every call; a handle with device
//! references counts once, as application. The scenario fills all seven
//! partitions of one pool at once, among them a live handle with two device
//! references and a buffer whose handle dropped while a device reference
//! lives, and compares every field of `BufferArena::report` with the values
//! the steps determine. The test-only `Pools::census`, which counts the
//! records on its own, is the second witness.

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::{BufferArena, BufferConfig, BufferPoolReport, PoolKind, PoolSpec};

/// The pool the scenario fills, with its buffer count and buffer length.
const KIND: PoolKind = PoolKind::ReadResponse;
const COUNT: u32 = 8;
const LEN: u32 = 4096;

/// A heap-backed arena whose [`KIND`] pool holds [`COUNT`] buffers of [`LEN`] bytes, beside four packet receive buffers the scenario leaves alone.
fn arena() -> BufferArena<TestPlatform> {
    let pools = [
        PoolSpec {
            kind: KIND,
            count: COUNT,
            buffer_len: LEN,
        },
        PoolSpec {
            kind: PoolKind::PacketReceive,
            count: 4,
            buffer_len: 16384,
        },
    ];
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    }
    .validate()
    .unwrap();
    BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap()
}

#[unit_fixture]
/// The sum the property equates with the pool's count.
fn sum(report: &BufferPoolReport) -> u32 {
    report.free
        + report.application
        + report.storage
        + report.quarantined
        + report.posted
        + report.nic_held
        + report.retired
}

/// What one filled pool showed.
struct Seen {
    /// The report and the independent census while every custody is held.
    full: BufferPoolReport,
    census: [u32; 7],
    /// The report once every custody ended.
    emptied: BufferPoolReport,
    /// Whether the arena then released, which it does only when no buffer is held.
    released: bool,
}

/// Fills the pool: one buffer retired, a plain live handle, a live handle
/// with two device references, one buffer in storage custody, one
/// quarantined, one posted for receive, and one with a device reference whose
/// handle drops when `nic_held` and stays live otherwise; one buffer stays
/// free. It reads the report and the census, ends every custody, and reads
/// the report again.
fn filled(nic_held: bool) -> Seen {
    let arena = arena();
    let pools = arena.pools();
    // Retired: the buffer is acquired at its last incarnation, so the drop of its handle retires it.
    let last = arena.acquire(KIND).unwrap();
    let (index, _) = last.identity();
    drop(last);
    pools.set_incarnation(KIND, index as usize, u64::MAX);
    drop(arena.acquire(KIND).unwrap());
    // Application: a plain handle, and a handle a device reads through two references.
    let plain = arena.acquire(KIND).unwrap();
    let referenced = arena.acquire(KIND).unwrap();
    let references = [
        referenced.source(0..64).unwrap().hold().unwrap(),
        referenced.source(64..128).unwrap().hold().unwrap(),
    ];
    // Storage, and quarantined once its command is cancelled.
    let stored = arena.acquire(KIND).unwrap().into_storage();
    let cancelled = arena.acquire(KIND).unwrap().into_storage();
    cancelled.detach(pools);
    // Posted to a device for receive.
    let posted = arena.post(KIND).unwrap();
    // NIC-held: a device reference outlives the handle.
    let reading = arena.acquire(KIND).unwrap();
    let device = reading.source(0..LEN as usize).unwrap().hold().unwrap();
    let mut reading = Some(reading);
    if nic_held {
        reading.take();
    }
    let (full, census) = (arena.report(KIND), pools.census(KIND));
    drop(device);
    drop(reading);
    drop(references);
    drop((plain, referenced));
    drop(stored.into_buffer(pools));
    cancelled.free(pools);
    // SAFETY: no device was given the posting, so none writes the buffer.
    unsafe { posted.unpost() };
    let emptied = arena.report(KIND);
    Seen {
        full,
        census,
        emptied,
        released: arena.release().is_ok(),
    }
}

/// The report of a pool whose custodies all ended: seven buffers free and one retired, with seven off the free stack at the most.
const EMPTIED: BufferPoolReport = BufferPoolReport {
    kind: KIND,
    count: COUNT,
    buffer_len: LEN,
    free: 7,
    application: 0,
    storage: 0,
    quarantined: 0,
    posted: 0,
    nic_held: 0,
    retired: 1,
    mismatched: 0,
    held_bytes: 0,
    held_high_water: 7,
};

/// All seven partitions at once. The handle with two device references counts once, as application, beside the plain handle; the buffer whose handle dropped under a device reference counts as NIC-held only; and the seven counts sum to the pool's count.
#[test]
fn a_pool_with_every_partition_filled_counts_each_buffer_once() {
    let seen = filled(true);
    // Premise, from the independent census of the records: free, application, storage, quarantined, posted, NIC-held, retired.
    assert_eq!(
        seen.census,
        [1, 2, 1, 1, 1, 1, 1],
        "premise: the steps put a buffer in every partition, two in application"
    );
    assert_eq!(
        seen.full,
        BufferPoolReport {
            free: 1,
            application: 2,
            storage: 1,
            quarantined: 1,
            posted: 1,
            nic_held: 1,
            held_bytes: 6 * u64::from(LEN),
            ..EMPTIED
        },
        "the report counts each buffer in exactly one partition"
    );
    assert_eq!(
        sum(&seen.full),
        COUNT,
        "the seven counts sum to the pool's count"
    );
    assert_eq!(seen.emptied, EMPTIED, "every custody ended");
    assert_eq!(sum(&seen.emptied), COUNT);
    assert!(seen.released, "an arena with nothing held releases");
}

/// The counterpart without a NIC-held buffer: the same steps with the reading handle kept live, so its buffer counts as application and none as NIC-held.
#[test]
fn the_same_pool_with_the_reading_handle_live_counts_it_as_application() {
    let seen = filled(false);
    assert_eq!(
        seen.census,
        [1, 3, 1, 1, 1, 0, 1],
        "premise: the reading buffer's handle is live, so no buffer is NIC-held"
    );
    assert_eq!(
        seen.full,
        BufferPoolReport {
            free: 1,
            application: 3,
            storage: 1,
            quarantined: 1,
            posted: 1,
            nic_held: 0,
            held_bytes: 6 * u64::from(LEN),
            ..EMPTIED
        }
    );
    assert_eq!(sum(&seen.full), COUNT);
    assert_eq!(seen.emptied, EMPTIED, "every custody ended");
    assert!(seen.released, "an arena with nothing held releases");
}

/// After every call of one buffer's life under device references: free, application, NIC-held and the seven-count sum. The handle with references is application; its drop moves the buffer to NIC-held, where it stays until the last reference returns it to the free stack.
#[test]
fn the_counts_sum_to_the_pool_after_every_call_of_a_referenced_buffers_life() {
    let arena = arena();
    let mut seen = Vec::new();
    let mut read = |arena: &BufferArena<TestPlatform>| {
        let report = arena.report(KIND);
        seen.push((
            report.free,
            report.application,
            report.nic_held,
            sum(&report),
        ));
    };
    read(&arena);
    let buffer = arena.acquire(KIND).unwrap();
    read(&arena);
    let first = buffer.source(0..64).unwrap().hold().unwrap();
    read(&arena);
    let second = buffer.source(0..64).unwrap().hold().unwrap();
    read(&arena);
    drop(buffer);
    read(&arena);
    drop(first);
    read(&arena);
    drop(second);
    read(&arena);
    let released = arena.release().is_ok();
    assert_eq!(
        seen,
        [
            (8, 0, 0, COUNT),
            (7, 1, 0, COUNT),
            (7, 1, 0, COUNT),
            (7, 1, 0, COUNT),
            (7, 0, 1, COUNT),
            (7, 0, 1, COUNT),
            (8, 0, 0, COUNT),
        ],
        "(free, application, nic_held, sum) after the start, the acquire, two holds, the handle's drop and each hold's drop"
    );
    assert!(released, "an arena with nothing held releases");
}

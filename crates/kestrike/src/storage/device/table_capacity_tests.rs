//! A submission whose range ends past the device's usable capacity is refused `Refusal::OutOfCapacity`.
//!
//! A command table over the simulated disk takes reads and writes at the edge of the capacity. A range that ends
//! one device block past the capacity, whether it starts inside the capacity or at it, must be refused
//! `OutOfCapacity` with the same buffer returned application-owned, nothing pending or abandoned and no driver
//! call. Each such range fits the maximum transfer and the buffer and is a whole number of blocks, so the capacity
//! is the only bound it breaks. The sibling submits ranges that end exactly at the capacity, which are accepted.

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::sim::{Mode, QuiesceMode, SimConfig, SimControl, SimDisk, StatusForm, sim};
use super::{
    BufferArena, BufferConfig, CommandTable, DeviceRange, PoolKind, PoolSpec, QuiesceProgress,
    Refusal,
};

/// A buffer's length and the device's maximum transfer.
const LEN: u32 = 16384;
/// The device's capacity in bytes.
const CAPACITY: u64 = 64 * LEN as u64;
/// The alignment `DeviceRange::new` asks of a range's start.
const UNIT: u32 = 4096;
const DEPTH: u16 = 8;

const POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 4,
        buffer_len: LEN,
    },
    PoolSpec {
        kind: PoolKind::ReceiveWrite,
        count: 4,
        buffer_len: LEN,
    },
    PoolSpec {
        kind: PoolKind::Maintenance,
        count: 1,
        buffer_len: 4096,
    },
];

fn arena() -> BufferArena<TestPlatform> {
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).expect("node 0"),
        pools: &POOLS,
    }
    .validate()
    .expect("premise: the pools validate");
    BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .expect("premise: the arena initializes")
}

/// A command table over a simulated disk of `CAPACITY` bytes whose maximum transfer is `LEN`.
fn table(arena: &BufferArena<TestPlatform>) -> (CommandTable<'_, SimDisk>, SimControl) {
    let (disk, control) = sim(SimConfig {
        seed: 7,
        capacity: CAPACITY,
        queue_depth: u32::from(DEPTH),
        max_transfer: LEN,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: super::sim::SCRIPT,
    });
    let table = CommandTable::new(disk, arena, DEPTH, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .expect("premise: the table builds over the simulated disk");
    (table, control)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Read,
    Write,
}

/// What one submission did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    /// The refusal, or `None` for an accepted command.
    refusal: Option<Refusal>,
    /// For a refusal, whether the buffer handed back is the one submitted: same offset from the arena's base, which fixes its pool and index, and same incarnation.
    same_buffer: Option<bool>,
    /// The buffer pool's application-owned and storage-owned buffers after the call.
    owned: (u32, u32),
    /// The table's pending and abandoned commands after the call.
    outstanding: (u32, u32),
    /// Driver calls the submission made.
    driver_calls: usize,
}

/// Submits one command over `range` with a fresh buffer of the direction's pool and reads what it did. A returned
/// buffer is dropped, so it goes back to its pool.
fn submit<'a>(
    table: &mut CommandTable<'a, SimDisk>,
    arena: &'a BufferArena<TestPlatform>,
    control: &SimControl,
    direction: Direction,
    range: DeviceRange,
) -> Seen {
    let kind = match direction {
        Direction::Read => PoolKind::ReadResponse,
        Direction::Write => PoolKind::ReceiveWrite,
    };
    let buffer = arena.acquire(kind).expect("premise: a free buffer");
    let (offset, identity) = (buffer.offset(), buffer.identity());
    let calls = control.driver_calls();
    let result = match direction {
        Direction::Read => table.submit_read(buffer, range),
        Direction::Write => table.submit_write(buffer, range),
    };
    let (refusal, returned) = match result {
        Ok(_) => (None, None),
        Err(rejected) => (Some(rejected.refusal), Some(rejected.buffer)),
    };
    let (pool, report) = (arena.report(kind), table.report());
    Seen {
        refusal,
        same_buffer: returned
            .as_ref()
            .map(|buffer| buffer.offset() == offset && buffer.identity() == identity),
        owned: (pool.application, pool.storage),
        outstanding: (report.pending, report.abandoned),
        driver_calls: control.driver_calls() - calls,
    }
}

/// Ends every outstanding command through a quiesce that resets the device, so the arena can release.
fn stop(table: &mut CommandTable<'_, SimDisk>, control: &SimControl) -> bool {
    control.set_quiesce(QuiesceMode::Reset);
    let mut out = Vec::with_capacity(usize::from(DEPTH));
    for _ in 0..2 {
        if let QuiesceProgress::Quiesced(_) = table.quiesce(&mut out) {
            return true;
        }
        out.clear();
    }
    false
}

#[unit_fixture]
fn range(start: u64, len: u32) -> DeviceRange {
    DeviceRange::new(start, len).expect("premise: an aligned range of whole sectors")
}

#[test]
fn a_range_one_block_past_the_capacity_is_refused_out_of_capacity() {
    let arena = arena();
    let (mut table, control) = table(&arena);
    let geometry = table.geometry();
    let block = geometry.block_size();
    assert_eq!(
        (geometry.capacity(), geometry.max_transfer()),
        (CAPACITY, LEN),
        "premise: the table's device has the configured capacity and maximum transfer"
    );
    assert!(
        UNIT + block <= LEN && block <= UNIT,
        "premise: a unit and one block fit the buffer and the maximum transfer: block {block}"
    );
    // Starting one unit inside the capacity and starting at the capacity; each ends one block past it.
    let past = [
        range(CAPACITY - u64::from(UNIT), UNIT + block),
        range(CAPACITY, block),
    ];
    let mut seen = Vec::new();
    for range in past {
        assert_eq!(
            range.end(),
            CAPACITY + u64::from(block),
            "premise: the range ends one block past the capacity"
        );
        for direction in [Direction::Read, Direction::Write] {
            seen.push((
                direction,
                range,
                submit(&mut table, &arena, &control, direction, range),
            ));
        }
    }
    let quiesced = stop(&mut table, &control);
    drop(table);
    let released = arena.release().is_ok();

    let refused = Seen {
        refusal: Some(Refusal::OutOfCapacity),
        same_buffer: Some(true),
        owned: (1, 0),
        outstanding: (0, 0),
        driver_calls: 0,
    };
    for (direction, range, seen) in seen {
        assert_eq!(
            seen, refused,
            "a {direction:?} of {range:?}, which ends past the capacity {CAPACITY}, is refused \
             OutOfCapacity with its buffer back, nothing outstanding and no driver call"
        );
    }
    assert!(
        quiesced && released,
        "the table quiesces and the arena releases after the refusals: {quiesced}, {released}"
    );
}

/// The sibling: the same submissions over ranges that end exactly at the capacity are accepted.
#[test]
fn sibling_a_range_that_ends_at_the_capacity_is_accepted() {
    let arena = arena();
    let (mut table, control) = table(&arena);
    let at = [
        range(CAPACITY - u64::from(LEN), LEN),
        range(CAPACITY - u64::from(UNIT), UNIT),
    ];
    let mut seen = Vec::new();
    for range in at {
        assert_eq!(
            range.end(),
            CAPACITY,
            "premise: the range ends at the capacity"
        );
        for direction in [Direction::Read, Direction::Write] {
            seen.push((
                direction,
                range,
                submit(&mut table, &arena, &control, direction, range),
            ));
        }
    }
    let quiesced = stop(&mut table, &control);
    drop(table);
    let released = arena.release().is_ok();

    for (nth, (direction, range, seen)) in seen.into_iter().enumerate() {
        // The nth command is the (nth / 2 + 1)th of its direction's pool and the (nth + 1)th pending.
        let (of_pool, pending) = (nth as u32 / 2 + 1, nth as u32 + 1);
        assert_eq!(
            (seen.refusal, seen.same_buffer, seen.owned, seen.outstanding),
            (None, None, (0, of_pool), (pending, 0)),
            "a {direction:?} of {range:?}, which ends at the capacity {CAPACITY}, is accepted and pending"
        );
    }
    assert!(
        quiesced && released,
        "the table quiesces and the arena releases after the accepted commands: {quiesced}, {released}"
    );
}

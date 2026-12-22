//! `Refusal::Unaligned` is the refusal of a range whose length is not
//! a multiple of the device's block size. Each run builds a command table
//! over the simulated disk, whose geometry reports the block size the run
//! sets, takes one buffer from the arena and submits one read or one write of
//! one length at a block-aligned offset inside the capacity.
//!
//! On a device of 4096-byte blocks a range of 512, 1536 or 4096 + 512 bytes
//! is refused `Unaligned`: the rejection returns the buffer the caller
//! submitted, application-owned, the table's report and the driver's call
//! count are the ones taken before the submit, and the driver accepted no
//! command. The siblings run the same steps with a length the block size
//! divides: 4096 and 8192 bytes on the same device, and 512 bytes on a device
//! of 512-byte blocks. There the table accepts the command, the driver takes
//! one call, and the command ends in its own terminal with the bytes moved.
//!
//! Every run reads what it saw into plain values, ends its table through a
//! proven stop, releases its arena and only then asserts, so a failed check
//! ends in the test's own result line. A driver call that unwinds is caught
//! and reported as the submit's outcome; that run leaves its table and arena
//! undropped.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::sim::{Mode, QuiesceMode, SCRIPT, SimConfig, StatusForm, sim};
use super::{
    BufferArena, BufferConfig, BufferPoolReport, CommandTable, DeviceRange, Operation, PoolKind,
    PoolSpec, QuiesceProgress, Refusal, TableReport, Terminal,
};

/// Bytes of each buffer of the two data pools, and the driver's largest transfer.
const BUFFER: u32 = 16384;

/// The block size of the device the refused lengths are submitted to.
const BLOCK: u32 = 4096;

/// The block size the simulated disk reports unless a run sets another.
const SECTOR: u32 = 512;

/// Where every range starts: a multiple of both block sizes, inside the capacity.
const START: u64 = 3 * BLOCK as u64;

/// Slots of the table under test.
const DEPTH: u16 = 4;

const POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 2,
        buffer_len: BUFFER,
    },
    PoolSpec {
        kind: PoolKind::ReceiveWrite,
        count: 2,
        buffer_len: BUFFER,
    },
    PoolSpec {
        kind: PoolKind::Maintenance,
        count: 1,
        buffer_len: 4096,
    },
];

/// The pool a command of `op` takes its buffer from.
fn pool_of(op: Operation) -> PoolKind {
    match op {
        Operation::Read => PoolKind::ReadResponse,
        Operation::Write => PoolKind::ReceiveWrite,
    }
}

/// What the submit returned.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// The table refused: the refusal, whether the rejection carries the
    /// buffer the caller submitted (its offset from the arena's base, which
    /// fixes its pool and index, and its incarnation), and that buffer's
    /// pool while the caller holds the rejection.
    Refused {
        refusal: Refusal,
        own_buffer: bool,
        pool: BufferPoolReport,
    },
    /// The table accepted the command and issued a token.
    Accepted,
    /// The driver call unwound with this message.
    Unwound(String),
}

/// How an accepted command ended, as the poll delivered it.
#[derive(Debug, PartialEq, Eq)]
enum Ending {
    /// The command's own terminal: whether it names the command's token,
    /// returns the buffer the caller submitted (its offset from the arena's
    /// base, which fixes its pool and index, and its incarnation), and moved
    /// the bytes (the device's bytes into a read's buffer, a write's bytes
    /// onto the device).
    Own {
        op: Operation,
        own_token: bool,
        own_buffer: bool,
        bytes_moved: bool,
    },
    /// Any other terminal, printed.
    Other(String),
}

/// What one run saw.
#[derive(Debug)]
struct Seen {
    /// The block size the table's geometry reports.
    block_size: u32,
    /// The table's report, the buffer's pool and the driver's call count with
    /// the buffer acquired, before the submit.
    before: (TableReport, BufferPoolReport, usize),
    outcome: Outcome,
    /// The table's report and the driver's call count after the submit.
    after: (TableReport, usize),
    /// Commands of the submitted operation the driver accepted, and commands
    /// the driver holds, after the submit.
    driver: (usize, usize),
    /// The terminals the poll delivered once the device completed an
    /// accepted command.
    endings: Vec<Ending>,
    /// The table's report and the buffer's pool once every buffer was dropped.
    settled: Option<(TableReport, BufferPoolReport)>,
    /// Whether a quiesce with a resetting driver proved the stop.
    stopped: bool,
    /// Whether the arena released after the table was dropped.
    released: bool,
}

/// The bytes the device holds, or a write carries, at byte `index`.
fn pattern(len: u32, salt: u8) -> Vec<u8> {
    (0..len).map(|index| (index % 251) as u8 ^ salt).collect()
}

/// Submits one command of `op` over `len` bytes at `START` to a table over a
/// simulated disk of `block_size`-byte blocks, completes it when the table
/// accepted it, then stops the table and releases the arena.
fn run(block_size: u32, op: Operation, len: u32) -> Seen {
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &POOLS,
    }
    .validate()
    .unwrap();
    let arena = BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap();
    let (disk, control) = sim(SimConfig {
        seed: 0x1174,
        capacity: 64 * u64::from(BUFFER),
        queue_depth: 20,
        max_transfer: BUFFER,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    });
    control.set_block_size(block_size);
    let mut table = CommandTable::new(disk, &arena, DEPTH, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let block_size = table.geometry().block_size();
    let on_device = pattern(len, 0x00);
    let written = pattern(len, 0x5A);
    control.write_device(START as usize, &on_device);

    let kind = pool_of(op);
    let mut buffer = arena.acquire(kind).unwrap();
    match op {
        Operation::Read => buffer.bytes_mut().fill(0xEE),
        Operation::Write => buffer.bytes_mut()[..len as usize].copy_from_slice(&written),
    }
    let (offset, identity) = (buffer.offset(), buffer.identity());
    let range = DeviceRange::new(START, len).expect("premise: the range is whole 512-byte units");
    let before = (table.report(), arena.report(kind), control.driver_calls());

    let (outcome, token) = match catch_unwind(AssertUnwindSafe(|| match op {
        Operation::Read => table.submit_read(buffer, range),
        Operation::Write => table.submit_write(buffer, range),
    })) {
        Ok(Ok(token)) => (Outcome::Accepted, Some(token)),
        Ok(Err(rejected)) => {
            let outcome = Outcome::Refused {
                refusal: rejected.refusal,
                own_buffer: rejected.buffer.offset() == offset
                    && rejected.buffer.identity() == identity,
                pool: arena.report(kind),
            };
            drop(rejected);
            (outcome, None)
        }
        Err(payload) => {
            let message = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("a panic of another type");
            let first = message.lines().next().unwrap_or_default().to_owned();
            (Outcome::Unwound(first), None)
        }
    };
    let after = (table.report(), control.driver_calls());
    let driver = (control.accepted(op), control.outstanding());
    if let Outcome::Unwound(_) = outcome {
        // The driver's state after an unwound call is not what these tests are about.
        std::mem::forget(table);
        std::mem::forget(arena);
        return Seen {
            block_size,
            before,
            outcome,
            after,
            driver,
            endings: Vec::new(),
            settled: None,
            stopped: false,
            released: false,
        };
    }

    let mut out = Vec::with_capacity(usize::from(DEPTH));
    let mut endings = Vec::new();
    if let Some(token) = token {
        control.post(token);
        table.poll(&mut out);
        endings = out
            .drain(..)
            .map(|terminal| match terminal {
                Terminal::Read {
                    token: named, done, ..
                } => {
                    let bytes_moved = done.bytes() == on_device.as_slice();
                    let buffer = done.into_buffer();
                    Ending::Own {
                        op: Operation::Read,
                        own_token: named == token,
                        own_buffer: buffer.offset() == offset && buffer.identity() == identity,
                        bytes_moved,
                    }
                }
                Terminal::Written {
                    token: named,
                    buffer,
                    ..
                } => Ending::Own {
                    op: Operation::Write,
                    own_token: named == token,
                    own_buffer: buffer.offset() == offset && buffer.identity() == identity,
                    bytes_moved: control.device(START as usize, len as usize) == written,
                },
                other => Ending::Other(format!("{other:?}")),
            })
            .collect();
    }
    let settled = Some((table.report(), arena.report(kind)));

    // The proven stop ends whatever a wrong run left outstanding, so the
    // table and the arena end the same way on every path.
    control.set_quiesce(QuiesceMode::Reset);
    let mut stopped = false;
    for _ in 0..2 {
        if let QuiesceProgress::Quiesced(_) = table.quiesce(&mut out) {
            stopped = true;
            break;
        }
        out.clear();
    }
    drop(out);
    drop(table);
    let released = arena.release().is_ok();
    Seen {
        block_size,
        before,
        outcome,
        after,
        driver,
        endings,
        settled,
        stopped,
        released,
    }
}

#[unit_fixture]
/// The premises every run shares: the table reports the run's block size,
/// and before the submit it holds nothing while the caller holds the buffer.
fn premises(seen: &Seen, block_size: u32) {
    assert_eq!(
        seen.block_size, block_size,
        "premise: the table's geometry reports the block size the run set: {seen:?}"
    );
    let (table, pool, _) = seen.before;
    assert_eq!(
        (table.pending, table.abandoned, table.free_slots),
        (0, 0, u32::from(DEPTH)),
        "premise: the table holds no command before the submit: {seen:?}"
    );
    assert_eq!(
        (pool.application, pool.storage),
        (1, 0),
        "premise: the caller holds the one acquired buffer before the submit: {seen:?}"
    );
}

#[unit_fixture]
/// The table's refusal: the submit is refused `Unaligned`
/// with the caller's buffer back, application-owned, and neither the table
/// nor the driver saw a command.
fn refused_unaligned(op: Operation, len: u32) {
    let seen = run(BLOCK, op, len);
    premises(&seen, BLOCK);
    let (table, pool, calls) = seen.before;
    assert_eq!(
        seen.outcome,
        Outcome::Refused {
            refusal: Refusal::Unaligned,
            own_buffer: true,
            pool,
        },
        "a {op:?} of {len} bytes on a device of {BLOCK}-byte blocks is refused \
         Unaligned with the same buffer back, application-owned: {seen:?}"
    );
    assert_eq!(
        seen.after,
        (table, calls),
        "the refusal leaves the table's report and the driver's call count as they were: {seen:?}"
    );
    assert_eq!(
        seen.driver,
        (0, 0),
        "the driver accepted and holds no command: {seen:?}"
    );
    assert_eq!(seen.endings, [], "{seen:?}");
    let (table, pool) = seen.settled.expect("a refused run settles");
    assert_eq!(
        (table.pending, table.abandoned, table.free_slots),
        (0, 0, u32::from(DEPTH)),
        "{seen:?}"
    );
    assert_eq!(
        (pool.free, pool.application, pool.storage, pool.quarantined),
        (pool.count, 0, 0, 0),
        "the returned buffer goes back to its pool when the caller drops it: {seen:?}"
    );
    assert!(seen.stopped && seen.released, "{seen:?}");
}

#[unit_fixture]
/// The sibling: the same steps with a length the block size divides are
/// accepted, reach the driver once, and end in the command's own terminal.
fn accepted_whole(block_size: u32, op: Operation, len: u32) {
    let seen = run(block_size, op, len);
    premises(&seen, block_size);
    let (table, _, calls) = seen.before;
    assert_eq!(
        seen.outcome,
        Outcome::Accepted,
        "a {op:?} of {len} bytes on a device of {block_size}-byte blocks is accepted: {seen:?}"
    );
    assert_eq!(
        (seen.after.0.pending, seen.after.0.free_slots),
        (1, table.free_slots - 1),
        "the accepted command is pending in one slot: {seen:?}"
    );
    assert_eq!(
        seen.after.1,
        calls + 1,
        "the accepted command took one driver call: {seen:?}"
    );
    assert_eq!(
        seen.driver,
        (1, 1),
        "the driver accepted the command and holds it: {seen:?}"
    );
    assert_eq!(
        seen.endings,
        [Ending::Own {
            op,
            own_token: true,
            own_buffer: true,
            bytes_moved: true,
        }],
        "{seen:?}"
    );
    let (table, pool) = seen.settled.expect("an accepted run settles");
    assert_eq!(
        (table.pending, table.abandoned, table.free_slots),
        (0, 0, u32::from(DEPTH)),
        "{seen:?}"
    );
    assert_eq!(
        (pool.free, pool.application, pool.storage, pool.quarantined),
        (pool.count, 0, 0, 0),
        "{seen:?}"
    );
    assert!(seen.stopped && seen.released, "{seen:?}");
}

#[test]
fn a_read_of_one_sector_on_a_device_of_4096_byte_blocks_is_refused_unaligned() {
    refused_unaligned(Operation::Read, SECTOR);
}

#[test]
fn a_write_of_one_sector_on_a_device_of_4096_byte_blocks_is_refused_unaligned() {
    refused_unaligned(Operation::Write, SECTOR);
}

#[test]
fn a_read_of_three_sectors_on_a_device_of_4096_byte_blocks_is_refused_unaligned() {
    refused_unaligned(Operation::Read, 3 * SECTOR);
}

#[test]
fn a_write_of_three_sectors_on_a_device_of_4096_byte_blocks_is_refused_unaligned() {
    refused_unaligned(Operation::Write, 3 * SECTOR);
}

#[test]
fn a_read_of_one_block_and_one_sector_is_refused_unaligned() {
    refused_unaligned(Operation::Read, BLOCK + SECTOR);
}

#[test]
fn a_write_of_one_block_and_one_sector_is_refused_unaligned() {
    refused_unaligned(Operation::Write, BLOCK + SECTOR);
}

#[test]
fn a_read_and_a_write_of_one_block_are_accepted_and_end_in_their_own_terminals() {
    accepted_whole(BLOCK, Operation::Read, BLOCK);
    accepted_whole(BLOCK, Operation::Write, BLOCK);
}

#[test]
fn a_read_and_a_write_of_two_blocks_are_accepted_and_end_in_their_own_terminals() {
    accepted_whole(BLOCK, Operation::Read, 2 * BLOCK);
    accepted_whole(BLOCK, Operation::Write, 2 * BLOCK);
}

#[test]
fn one_sector_is_accepted_on_a_device_of_512_byte_blocks() {
    accepted_whole(SECTOR, Operation::Read, SECTOR);
    accepted_whole(SECTOR, Operation::Write, SECTOR);
}

//! A driver refusal frees the slot and returns the same buffer, still application-owned; a table refusal
//! issues nothing and makes no driver call.
//!
//! The fixture is a heap-backed arena, the simulated disk of `sim`, and a `CommandTable` over both. The table
//! has `SLOTS` slots on a device that queues more, so a slot the table failed to free shows in the table's own
//! report and not as a full device queue. The device's script holds `ROUNDS` refusals, one for every round of
//! the second test: a refusal stays queued when the table refuses its submit ahead of the driver, and with
//! room for all of them the test makes every round and ends at its assertions.
//!
//! The first test scripts one driver refusal of each reason for a read, and one for a write, each on a table
//! of its own, and compares the table's report after the refusal with the report before the submit: the two
//! differ in admission alone, which a `DeviceGone` refusal loses and every other reason leaves open. The
//! second scripts three times as many driver refusals as the table has slots on one table: each must come
//! back as the driver's refusal, none as `TableFull`, and the next submit must be accepted. The last two make
//! the same submits with no scripted refusal: a submit the table refuses by itself returns the buffer with
//! the report and the driver's call count unchanged, and an accepted submit holds a slot until its completion
//! is polled.
//!
//! Each test computes what it checks into plain values, ends the table and releases the arena, then asserts.
//! A premise's message starts with "premise".

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::sim::{Event, Mode, ScriptCapacity, SimConfig, SimControl, SimDisk, StatusForm, sim};
use super::{
    Admission, BufferArena, BufferConfig, CommandTable, CommandToken, DeviceRange, PoolKind,
    PoolSpec, Refusal, RefusalReason, Rejected, SubmitRefusal, TableReport,
};

/// Bytes of a data buffer, of the device's maximum transfer, and of one block of the tests' ranges.
const LEN: u32 = 16384;
/// Commands the simulated device queues.
const QUEUE_DEPTH: u16 = 20;
/// Slots of the table: fewer than the device queues.
const SLOTS: u16 = 4;
/// Rounds of the second test, each with one scripted refusal: three times the table's slots.
const ROUNDS: u16 = 3 * SLOTS;
/// Blocks of the simulated device.
const BLOCKS: u64 = 64;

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
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &POOLS,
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

fn table(arena: &BufferArena<TestPlatform>) -> (CommandTable<'_, SimDisk>, SimControl) {
    let config = SimConfig {
        seed: 2,
        capacity: BLOCKS * u64::from(LEN),
        queue_depth: u32::from(QUEUE_DEPTH),
        max_transfer: LEN,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: ScriptCapacity {
            refusals: u32::from(ROUNDS),
            ..super::sim::SCRIPT
        },
    };
    let (disk, control) = sim(config);
    let table = CommandTable::new(disk, arena, SLOTS, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    (table, control)
}

fn block(index: u64) -> DeviceRange {
    DeviceRange::new(index * u64::from(LEN), LEN).unwrap()
}

fn scripted(reason: RefusalReason) -> SubmitRefusal {
    SubmitRefusal {
        reason,
        code: Some(-7),
    }
}

/// Completes the accepted command `token` and polls its terminal event, whose drop frees the buffer.
fn settle(table: &mut CommandTable<'_, SimDisk>, control: &SimControl, token: CommandToken) {
    control.post(token);
    let mut out = Vec::with_capacity(1);
    table.poll(&mut out);
}

/// Whether the simulated device executed any command.
fn executed(control: &SimControl) -> bool {
    control
        .events()
        .iter()
        .any(|event| matches!(event, Event::Executed { .. }))
}

/// What one submit showed.
#[derive(Debug)]
struct Submit {
    /// `None` when the submit was accepted, else the refusal.
    refusal: Option<Refusal>,
    /// Whether the refusal carried the buffer at the arena offset the submit gave.
    same_buffer: bool,
    /// The buffer's pool, read while the test held the returned buffer: buffers the application owns and
    /// buffers storage owns.
    application: u32,
    storage: u32,
    before: TableReport,
    /// The table's report right after the submit returned.
    after: TableReport,
    /// The table's report after an accepted command's completion was polled.
    settled: TableReport,
    calls_before: usize,
    calls_after: usize,
    executed: bool,
    /// Whether the arena released once the table had ended.
    released: bool,
}

/// One submit on a new table: a read or a write of `range`, after `refuse` scripted the driver's refusal of
/// the next submit, with a buffer from `foreign` when one is given. An accepted command is completed and
/// polled before the table ends.
fn submit(
    write: bool,
    range: DeviceRange,
    refuse: Option<SubmitRefusal>,
    foreign: Option<&BufferArena<TestPlatform>>,
) -> Submit {
    let arena = arena();
    let kind = if write {
        PoolKind::ReceiveWrite
    } else {
        PoolKind::ReadResponse
    };
    let observed = {
        let (mut table, control) = table(&arena);
        let source = foreign.unwrap_or(&arena);
        let buffer = source.acquire(kind).unwrap();
        let offset = buffer.offset();
        let before = table.report();
        let calls_before = control.driver_calls();
        if let Some(refusal) = refuse {
            control.refuse_next(refusal);
        }
        let result = if write {
            table.submit_write(buffer, range)
        } else {
            table.submit_read(buffer, range)
        };
        let after = table.report();
        let calls_after = control.driver_calls();
        let pool = source.report(kind);
        let executed = executed(&control);
        let (refusal, same_buffer) = match result {
            Ok(token) => {
                settle(&mut table, &control, token);
                (None, false)
            }
            Err(Rejected { buffer, refusal }) => (Some(refusal), buffer.offset() == offset),
        };
        Submit {
            refusal,
            same_buffer,
            application: pool.application,
            storage: pool.storage,
            before,
            after,
            settled: table.report(),
            calls_before,
            calls_after,
            executed,
            released: false,
        }
    };
    Submit {
        released: arena.release().is_ok(),
        ..observed
    }
}

#[test]
fn a_submit_the_driver_refuses_returns_the_same_buffer_and_leaves_its_slot_free() {
    let cases = [
        (false, RefusalReason::QueueFull),
        (false, RefusalReason::InvalidRange),
        (false, RefusalReason::DeviceGone),
        (false, RefusalReason::NotVerified),
        (false, RefusalReason::Unsupported),
        (true, RefusalReason::QueueFull),
    ];
    let seen: Vec<_> = cases
        .iter()
        .map(|&(write, reason)| submit(write, block(1), Some(scripted(reason)), None))
        .collect();

    for (&(write, reason), submit) in cases.iter().zip(&seen) {
        let case = format!("write {write}, {reason:?}: {submit:?}");
        assert!(submit.released, "premise: the arena released; {case}");
        assert_eq!(
            submit.before.free_slots,
            u32::from(SLOTS),
            "premise: every slot of the new table is free; {case}"
        );
        assert_eq!(
            submit.calls_after,
            submit.calls_before + 1,
            "a submit the driver refuses makes one driver call; {case}"
        );
        assert!(
            !submit.executed,
            "premise: the driver executed nothing; {case}"
        );
        assert_eq!(
            submit.refusal,
            Some(Refusal::Device(scripted(reason))),
            "premise: the submit ended as the driver's scripted refusal; {case}"
        );
        assert!(
            submit.same_buffer,
            "a driver refusal returns the same buffer; {case}"
        );
        assert_eq!(
            (submit.application, submit.storage),
            (1, 0),
            "the returned buffer is application-owned; {case}"
        );
        let admission = if reason == RefusalReason::DeviceGone {
            Admission::Lost
        } else {
            Admission::Open
        };
        assert_eq!(
            submit.after,
            TableReport {
                admission,
                ..submit.before
            },
            "after a driver refusal the report differs from the one before the submit in admission alone, lost for DeviceGone; {case}"
        );
    }
}

#[test]
fn more_driver_refusals_than_slots_never_fill_the_table() {
    let rounds = usize::from(ROUNDS);
    let reasons = [RefusalReason::QueueFull, RefusalReason::InvalidRange];
    let arena = arena();
    let (refusals, free_slots, accepted, last) = {
        let (mut table, control) = table(&arena);
        let mut buffer = Some(arena.acquire(PoolKind::ReadResponse).unwrap());
        let mut refusals = Vec::with_capacity(rounds);
        let mut free_slots = Vec::with_capacity(rounds);
        for round in 0..rounds {
            let Some(held) = buffer.take() else { break };
            control.refuse_next(scripted(reasons[round % reasons.len()]));
            match table.submit_read(held, block(1)) {
                Ok(token) => settle(&mut table, &control, token),
                Err(rejected) => {
                    refusals.push(rejected.refusal);
                    free_slots.push(table.report().free_slots);
                    buffer = Some(rejected.buffer);
                }
            }
        }
        // The same submit once more, with no refusal scripted.
        let accepted = buffer
            .take()
            .map(|held| match table.submit_read(held, block(1)) {
                Ok(token) => {
                    settle(&mut table, &control, token);
                    None
                }
                Err(rejected) => Some(rejected.refusal),
            });
        (refusals, free_slots, accepted, table.report())
    };
    let released = arena.release().is_ok();

    assert!(released, "premise: the arena released");
    let expected: Vec<_> = (0..rounds)
        .map(|round| Refusal::Device(scripted(reasons[round % reasons.len()])))
        .collect();
    assert_eq!(
        refusals, expected,
        "every driver refusal frees its slot, so none of {rounds} on a table of {SLOTS} slots ends TableFull"
    );
    assert_eq!(
        free_slots,
        vec![u32::from(SLOTS); rounds],
        "every slot is free after each driver refusal"
    );
    assert_eq!(
        accepted,
        Some(None),
        "the table accepts the submit that follows the refusals"
    );
    assert_eq!(
        (last.free_slots, last.pending, last.abandoned),
        (u32::from(SLOTS), 0, 0),
        "the accepted command's completion frees its slot"
    );
}

#[test]
fn a_submit_the_table_refuses_issues_nothing_and_makes_no_driver_call() {
    let other = arena();
    let beyond = DeviceRange::new(BLOCKS * u64::from(LEN), LEN).unwrap();
    let long = DeviceRange::new(0, 2 * LEN).unwrap();
    let cases = [
        (false, beyond, false, Refusal::OutOfCapacity),
        (true, beyond, false, Refusal::OutOfCapacity),
        (false, long, false, Refusal::TooLong),
        (false, block(0), true, Refusal::ForeignArena),
    ];
    let seen: Vec<_> = cases
        .iter()
        .map(|&(write, range, foreign, _)| submit(write, range, None, foreign.then_some(&other)))
        .collect();
    let other_released = other.release().is_ok();

    assert!(other_released, "premise: the second arena released");
    for ((write, _, _, expected), submit) in cases.iter().zip(&seen) {
        let case = format!("write {write}, {expected:?}: {submit:?}");
        assert!(submit.released, "premise: the arena released; {case}");
        assert_eq!(submit.refusal, Some(*expected), "{case}");
        assert!(
            submit.same_buffer,
            "a table refusal returns the same buffer; {case}"
        );
        assert_eq!(
            (submit.application, submit.storage),
            (1, 0),
            "the returned buffer is application-owned; {case}"
        );
        assert_eq!(
            submit.after, submit.before,
            "a table refusal issues nothing: the report is unchanged; {case}"
        );
        assert_eq!(
            submit.calls_after, submit.calls_before,
            "a table refusal makes no driver call; {case}"
        );
        assert!(!submit.executed, "the device executed nothing; {case}");
    }
}

#[test]
fn an_accepted_submit_holds_its_slot_until_its_completion_is_polled() {
    for write in [false, true] {
        let submit = submit(write, block(1), None, None);

        let case = format!("write {write}: {submit:?}");
        assert!(submit.released, "premise: the arena released; {case}");
        assert_eq!(submit.refusal, None, "{case}");
        assert!(submit.calls_after > submit.calls_before, "{case}");
        assert_eq!(
            (submit.after.free_slots, submit.after.pending),
            (submit.before.free_slots - 1, 1),
            "an accepted command holds one slot; {case}"
        );
        assert_eq!((submit.application, submit.storage), (0, 1), "{case}");
        assert_eq!(
            (submit.settled.free_slots, submit.settled.pending),
            (submit.before.free_slots, 0),
            "its polled completion frees the slot; {case}"
        );
    }
}

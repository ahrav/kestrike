//! Command table tests through the public table API over the simulated device and a heap-backed arena.
//! Oracles are the test's own: device and buffer patterns it wrote, the buffers it holds by offset, and the tokens it knows are outstanding.
//! Two tests read the table's source text and check what its documentation says of a timed-out Report.

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::{Log, Op, TestPlatform};
use super::custody::GENERATION_MAX;
use super::sim::{
    Fault, Injection, Mode, QuiesceMode, SimConfig, SimControl, SimDisk, StatusForm, Unwind, sim,
};
use super::{
    Admission, Buffer, BufferArena, BufferConfig, CommandTable, CommandToken, Completion,
    DeviceRange, DeviceStatus, Failure, Operation, PollReport, PoolKind, PoolSpec, QuiesceProgress,
    Quiesced, Refusal, RefusalReason, Released, Stale, SubmitRefusal, TableError, TableReport,
    Terminal,
};
use std::ops::Range;

pub(super) const LEN: u32 = 16384;
const DEPTH: u16 = 20;

const POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 16,
        buffer_len: LEN,
    },
    PoolSpec {
        kind: PoolKind::ReceiveWrite,
        count: 16,
        buffer_len: LEN,
    },
    PoolSpec {
        kind: PoolKind::Maintenance,
        count: 1,
        buffer_len: 4096,
    },
];

pub(super) fn arena() -> (BufferArena<TestPlatform>, Log) {
    let platform = TestPlatform::heap(4096);
    let log = platform.log();
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &POOLS,
    }
    .validate()
    .unwrap();
    let arena =
        BufferArena::initialize(&validated, platform, &mut EngineBudget::new(usize::MAX)).unwrap();
    (arena, log)
}

pub(super) fn config(seed: u64) -> SimConfig {
    SimConfig {
        seed,
        capacity: 64 * u64::from(LEN),
        queue_depth: u32::from(DEPTH),
        max_transfer: LEN,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: crate::storage::device::sim::SCRIPT,
    }
}

pub(super) fn table_with(
    arena: &BufferArena<TestPlatform>,
    config: SimConfig,
    depth: u16,
) -> (CommandTable<'_, SimDisk>, SimControl) {
    let (disk, control) = sim(config);
    let table = CommandTable::new(disk, arena, depth, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    (table, control)
}

pub(super) fn table(
    arena: &BufferArena<TestPlatform>,
    seed: u64,
) -> (CommandTable<'_, SimDisk>, SimControl) {
    table_with(arena, config(seed), DEPTH)
}

pub(super) fn block(index: u64) -> DeviceRange {
    DeviceRange::new(index * u64::from(LEN), LEN).unwrap()
}

fn events<'a>(table: &mut CommandTable<'a, SimDisk>, capacity: usize) -> Vec<Terminal<'a>> {
    let mut out = Vec::with_capacity(capacity);
    table.poll(&mut out);
    assert_eq!(out.capacity(), capacity);
    out
}

fn conserved(table: &CommandTable<'_, SimDisk>, arena: &BufferArena<TestPlatform>) {
    let report = table.report();
    assert_eq!(
        report.free_slots + report.pending + report.abandoned + report.retired,
        u32::from(report.depth),
        "{report:?}"
    );
    let (storage, quarantined) = PoolKind::ALL.iter().fold((0, 0), |(s, q), kind| {
        let pool = arena.report(*kind);
        assert_eq!(
            pool.free + pool.application + pool.storage + pool.quarantined,
            pool.count
        );
        (s + pool.storage, q + pool.quarantined)
    });
    assert_eq!(
        report.pending + report.abandoned,
        storage + quarantined,
        "{report:?}"
    );
    assert_eq!(report.abandoned, quarantined, "{report:?}");
}

/// Ends every outstanding command through a proven quiesce, a reset if anything is still outstanding, and drops every event, so the arena can release.
fn stop(table: &mut CommandTable<'_, SimDisk>, control: &SimControl) {
    control.set_quiesce(QuiesceMode::Reset);
    let mut out = Vec::with_capacity(usize::from(DEPTH));
    // Each call inspects at most `DEPTH` records, so two calls cover every slot.
    for _ in 0..2 {
        if let QuiesceProgress::Quiesced(_) = table.quiesce(&mut out) {
            let report = table.report();
            assert_eq!((report.pending, report.abandoned), (0, 0));
            return;
        }
        out.clear();
    }
    panic!("no proven quiesce\n{}", control.describe());
}

fn refused<'a>(result: Result<CommandToken, super::Rejected<'a>>) -> (Buffer<'a>, Refusal) {
    let rejected = result.unwrap_err();
    (rejected.buffer, rejected.refusal)
}

#[test]
fn construction_refuses_bad_geometry_zero_depth_excess_depth_and_budget() {
    let (arena, _log) = arena();
    let bad = SimConfig {
        capacity: 100,
        ..config(1)
    };
    let (disk, _) = sim(bad);
    let error = CommandTable::new(disk, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map(|_| ())
        .unwrap_err()
        .0;
    assert!(matches!(error, TableError::Geometry(_)), "{error:?}");
    for (depth, expected) in [
        (0, TableError::ZeroDepth),
        (
            DEPTH + 1,
            TableError::DepthExceedsDevice {
                depth: DEPTH + 1,
                queue_depth: u32::from(DEPTH),
            },
        ),
    ] {
        let (disk, _) = sim(config(1));
        let error = CommandTable::new(disk, &arena, depth, &mut EngineBudget::new(usize::MAX))
            .map(|_| ())
            .unwrap_err()
            .0;
        assert_eq!(error, expected);
    }
    let charge = CommandTable::<SimDisk>::metadata_bytes(4);
    let mut short = EngineBudget::new(charge - 1);
    let (disk, _) = sim(config(1));
    let error = CommandTable::new(disk, &arena, 4, &mut short)
        .map(|_| ())
        .unwrap_err()
        .0;
    assert!(matches!(error, TableError::Envelope(_)));
    assert_eq!(short.used(), 0);
    let mut exact = EngineBudget::new(charge);
    let (disk, _) = sim(config(1));
    let table = CommandTable::new(disk, &arena, 4, &mut exact)
        .map_err(|(e, _)| e)
        .unwrap();
    assert_eq!(exact.used(), charge);
    assert_eq!(table.report().free_slots, 4);
    assert_eq!(table.geometry().queue_depth(), u32::from(DEPTH));
}

/// Every refusal returns the same buffer, application-owned, with nothing outstanding and no device access; table refusals never reach the driver.
/// A range whose length is not a multiple of the device's block size is refused before any driver call, with its buffer back.
#[test]
fn a_range_off_the_device_block_is_refused_unaligned() {
    let (arena, _log) = arena();
    let (disk, control) = sim(config(3));
    control.set_block_size(4096);
    let mut table = CommandTable::new(disk, &arena, DEPTH, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let (buffer, refusal) = refused(table.submit_read(buffer, DeviceRange::new(0, 512).unwrap()));
    assert_eq!(refusal, Refusal::Unaligned);
    assert_eq!(control.driver_calls(), 0, "the refusal reaches no driver");
    assert_eq!(arena.report(buffer.kind()).application, 1);
    let token = table.submit_read(buffer, DeviceRange::new(0, 4096).unwrap());
    assert!(token.is_ok(), "a whole-block range is accepted");
}

#[test]
fn every_refusal_returns_the_same_buffer_and_owns_nothing() {
    let (arena, _log) = arena();
    let (other, _other_log) = self::arena();
    let (mut table, control) = table(&arena, 2);
    let driver_calls = || control.driver_calls();
    let before = table.report();

    let check = |buffer: &Buffer<'_>, offset: usize, table: &CommandTable<'_, SimDisk>| {
        assert_eq!(buffer.offset(), offset);
        assert_eq!(arena.report(buffer.kind()).application, 1);
        assert_eq!(arena.report(buffer.kind()).storage, 0);
        owns_no_record(table);
    };

    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let offset = buffer.offset();
    let calls = driver_calls();
    let beyond = DeviceRange::new(64 * u64::from(LEN), LEN).unwrap();
    let (buffer, refusal) = refused(table.submit_read(buffer, beyond));
    assert_eq!(refusal, Refusal::OutOfCapacity);
    check(&buffer, offset, &table);
    let (buffer, refusal) =
        refused(table.submit_read(buffer, DeviceRange::new(0, 2 * LEN).unwrap()));
    assert_eq!(refusal, Refusal::TooLong);
    let small = arena.acquire(PoolKind::Maintenance).unwrap();
    let small_offset = small.offset();
    let (small, refusal) = refused(table.submit_write(small, block(0)));
    assert_eq!(refusal, Refusal::SpanTooLong);
    assert_eq!(small.offset(), small_offset);
    drop(small);
    let foreign = other.acquire(PoolKind::ReadResponse).unwrap();
    let (foreign, refusal) = refused(table.submit_read(foreign, block(0)));
    assert_eq!(refusal, Refusal::ForeignArena);
    drop(foreign);
    assert_eq!(driver_calls(), calls, "table refusals reach no driver");
    assert_eq!(table.report(), before);

    let scripted = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: Some(-7),
    };
    control.refuse_next(scripted);
    let (buffer, refusal) = refused(table.submit_read(buffer, block(1)));
    assert_eq!(refusal, Refusal::Device(scripted));
    check(&buffer, offset, &table);
    assert_eq!(table.report().admission, Admission::Open);
    assert!(
        !control
            .events()
            .iter()
            .any(|event| matches!(event, super::sim::Event::Executed { .. }))
    );
    return_buffer(buffer, &mut table, &control, &arena, offset);
    drop(table);
    drop(control);
    assert!(arena.release().is_ok());
    assert!(other.release().is_ok());
}

/// Asserts that the table holds no pending or abandoned record, as it must after a refused submit.
fn owns_no_record(table: &CommandTable<'_, SimDisk>) {
    let report = table.report();
    assert_eq!(
        (report.pending, report.abandoned),
        (0, 0),
        "a refused submit leaves the table owning no record: {report:?}"
    );
}

/// The planted acceptance: with no refusal scripted the sim disk accepts the submit, so the table owns the one pending
/// record a driver refusal that kept its slot would leave, and the refusal walk's ownership check rejects it.
#[test]
#[should_panic(expected = "a refused submit leaves the table owning no record")]
fn negative_control_an_accepted_submit_leaves_the_record_the_ownership_check_rejects() {
    let (arena, _log) = arena();
    let (mut table, _control) = table(&arena, 2);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    table.submit_read(buffer, block(1)).unwrap();
    owns_no_record(&table);
}

/// Continues the refusal walk with a fresh buffer: driver refusals consume a generation, `DeviceGone` makes admission lost, and later submits refuse without a driver call.
fn return_buffer<'a>(
    buffer: Buffer<'a>,
    table: &mut CommandTable<'a, SimDisk>,
    control: &SimControl,
    arena: &'a BufferArena<TestPlatform>,
    offset: usize,
) {
    let scripted = SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    };
    control.refuse_next(scripted);
    let (buffer, _) = refused(table.submit_read(buffer, block(1)));
    let token = table.submit_read(buffer, block(1)).unwrap();
    // Three issues on slot 0's first use, the two refused ones included, so this token carries a later generation.
    assert!(token.raw() >> 16 >= 3, "{token:?}");
    control.post(token);
    let mut out = Vec::with_capacity(1);
    table.poll(&mut out);
    let Some(Terminal::Read { done, .. }) = out.pop() else {
        panic!("{}", control.describe())
    };
    let buffer = done.into_buffer();
    assert_eq!(buffer.offset(), offset);
    let gone = SubmitRefusal {
        reason: RefusalReason::DeviceGone,
        code: None,
    };
    control.refuse_next(gone);
    let (buffer, refusal) = refused(table.submit_read(buffer, block(1)));
    assert_eq!(refusal, Refusal::Device(gone));
    assert_eq!(table.report().admission, Admission::Lost);
    let calls = control.driver_calls();
    let (buffer, refusal) = refused(table.submit_read(buffer, block(1)));
    assert_eq!(refusal, Refusal::DeviceLost);
    assert_eq!(control.driver_calls(), calls);
    assert_eq!(buffer.offset(), offset);
    assert_eq!(arena.report(PoolKind::ReadResponse).application, 1);
    drop(buffer);
}

/// When several refusals apply, the first in the order admission, arena, capacity, maximum transfer, span, slot wins.
#[test]
fn refusals_follow_the_documented_order() {
    let (arena, _log) = arena();
    let (other, _) = self::arena();
    let (mut table, control) = table_with(&arena, config(3), 1);
    let beyond_and_long = DeviceRange::new(64 * u64::from(LEN), 2 * LEN).unwrap();
    let long = DeviceRange::new(0, 2 * LEN).unwrap();

    let foreign = other.acquire(PoolKind::ReadResponse).unwrap();
    let (foreign, refusal) = refused(table.submit_read(foreign, beyond_and_long));
    assert_eq!(refusal, Refusal::ForeignArena);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let (buffer, refusal) = refused(table.submit_read(buffer, beyond_and_long));
    assert_eq!(refusal, Refusal::OutOfCapacity);
    let small = arena.acquire(PoolKind::Maintenance).unwrap();
    let (small, refusal) = refused(table.submit_read(small, long));
    assert_eq!(refusal, Refusal::TooLong);
    let held = arena.acquire(PoolKind::ReadResponse).unwrap();
    let token = table.submit_read(held, block(0)).unwrap();
    let (small, refusal) = refused(table.submit_read(small, block(1)));
    assert_eq!(refusal, Refusal::SpanTooLong);
    let (buffer, refusal) = refused(table.submit_read(buffer, block(1)));
    assert_eq!(refusal, Refusal::TableFull { abandoned: 0 });
    table.close();
    let (foreign, refusal) = refused(table.submit_read(foreign, beyond_and_long));
    assert_eq!(refusal, Refusal::Closed);
    control.post(token);
    drop(events(&mut table, 1));
    drop((foreign, buffer, small, table));
    assert!(arena.release().is_ok());
    assert!(other.release().is_ok());
}

/// An accepted buffer is storage-owned and cannot be acquired; a table dropped in flight leaves it owned forever, which blocks release without an unmap.
#[test]
fn an_accepted_buffer_stays_storage_owned_even_when_the_table_drops() {
    let (arena, log) = arena();
    let (mut table, _control) = table(&arena, 4);
    let buffer = arena.acquire(PoolKind::Maintenance).unwrap();
    let range = DeviceRange::new(0, 4096).unwrap();
    table.submit_write(buffer, range).unwrap();
    let report = arena.report(PoolKind::Maintenance);
    assert_eq!((report.free, report.application, report.storage), (0, 0, 1));
    assert!(arena.acquire(PoolKind::Maintenance).is_err());
    conserved(&table, &arena);
    drop(table);
    let blocked = arena.release().unwrap_err();
    assert_eq!(
        blocked.held,
        [
            (PoolKind::ReadResponse, 0),
            (PoolKind::ReceiveWrite, 0),
            (PoolKind::Maintenance, 1),
            (PoolKind::PacketReceive, 0),
            (PoolKind::PacketHeader, 0),
            (PoolKind::Reservation, 0),
            (PoolKind::ReceiveSmall, 0)
        ]
    );
    assert!(log.calls(Op::Unmap).is_empty());
}

/// Successful reads carry exactly the device's bytes as read-done evidence and writes reach the device, each with the raw status; every failure returns a plain buffer and no read-done or written event.
#[test]
fn completions_classify_into_terminal_events_with_raw_status() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 5);
    control.write_device(0, &[0xAB; LEN as usize]);
    let read = arena.acquire(PoolKind::ReadResponse).unwrap();
    let mut write = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    write.bytes_mut().fill(0xCD);
    let read_token = table.submit_read(read, block(0)).unwrap();
    let write_token = table.submit_write(write, block(1)).unwrap();
    control.tick(2);
    let mut seen = 0;
    for event in events(&mut table, 4) {
        match event {
            Terminal::Read {
                token,
                done,
                status,
            } => {
                assert_eq!(token, read_token);
                assert_eq!(status, DeviceStatus::Kernel(LEN as i32));
                assert_eq!(done.read_len(), LEN);
                assert!(done.bytes().iter().all(|byte| *byte == 0xAB));
                seen += 1;
            }
            Terminal::Written { token, status, .. } => {
                assert_eq!(token, write_token);
                assert_eq!(status, DeviceStatus::Kernel(LEN as i32));
                seen += 1;
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(seen, 2);
    assert_eq!(
        control.device(LEN as usize, LEN as usize),
        vec![0xCD; LEN as usize]
    );

    let faults = [
        (
            Operation::Read,
            Fault::Status(DeviceStatus::Kernel(-19)),
            DeviceStatus::Kernel(-19),
            Failure::Device,
        ),
        (
            Operation::Read,
            Fault::Short { units: 1 },
            DeviceStatus::Kernel(4096),
            Failure::Short { transferred: 4096 },
        ),
        (
            Operation::Read,
            Fault::PartialReadFailure { sectors: 3 },
            DeviceStatus::Kernel(-libc::EIO),
            Failure::Device,
        ),
        (
            Operation::Write,
            Fault::TornWrite { sectors: 3 },
            DeviceStatus::Kernel(-libc::EIO),
            Failure::Device,
        ),
        (
            Operation::Write,
            Fault::Short { units: 2 },
            DeviceStatus::Kernel(8192),
            Failure::Short { transferred: 8192 },
        ),
    ];
    for (op, fault, raw, failure) in faults {
        control.write_device(2 * LEN as usize, &[0x10; LEN as usize]);
        let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        buffer.bytes_mut().fill(0x20);
        let offset = buffer.offset();
        let token = match op {
            Operation::Read => table.submit_read(buffer, block(2)),
            Operation::Write => table.submit_write(buffer, block(2)),
        }
        .unwrap();
        control.fault(token, fault);
        control.tick(1);
        let mut out = events(&mut table, 1);
        match out.pop() {
            Some(Terminal::Failed {
                token: t,
                op: o,
                buffer,
                status,
                failure: f,
            }) => {
                assert_eq!((t, o, status, f), (token, op, raw, failure), "{fault:?}");
                assert_eq!(buffer.offset(), offset);
            }
            other => panic!("{fault:?}: {other:?}"),
        }
        if op == Operation::Write {
            // A partial write changed exactly the bytes the device took.
            let moved = match fault {
                Fault::TornWrite { sectors } => sectors as usize * 512,
                Fault::Short { units } => units as usize * 4096,
                _ => 0,
            };
            let device = control.device(2 * LEN as usize, LEN as usize);
            assert!(
                device[..moved].iter().all(|byte| *byte == 0x20),
                "{fault:?}"
            );
            assert!(
                device[moved..].iter().all(|byte| *byte == 0x10),
                "{fault:?}"
            );
        }
    }

    // A corrupted success is still a success to the table: the read-done carries the corrupted bytes, which a validator must reject.
    control.write_device(3 * LEN as usize, &[0x01; LEN as usize]);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let token = table.submit_read(buffer, block(3)).unwrap();
    control.fault(token, Fault::CorruptSuccess);
    control.tick(1);
    match events(&mut table, 1).pop() {
        Some(Terminal::Read { done, .. }) => {
            assert!(done.bytes().iter().all(|b| *b == 0x01 ^ 0x5A))
        }
        other => panic!("{other:?}"),
    }
    conserved(&table, &arena);
    drop(table);
    assert!(arena.release().is_ok());
}

/// Stale completions change nothing: duplicates, a same-batch duplicate, a never-issued slot, an older generation, an out-of-range slot and a driver-refused token.
#[test]
fn stale_completions_are_counted_and_free_nothing() {
    let (arena, _log) = arena();
    let (mut table, control) = table_with(&arena, config(6), 4);
    let status = DeviceStatus::Kernel(LEN as i32);
    let inject = |raw: u64, class| {
        control.inject(
            Completion {
                token: CommandToken::from_raw(raw),
                status,
            },
            class,
        )
    };

    let a = arena.acquire(PoolKind::ReadResponse).unwrap();
    let first = table.submit_read(a, block(0)).unwrap();
    control.post(first);
    let mut delivered = events(&mut table, 4);
    assert_eq!(delivered.len(), 1);
    let Some(Terminal::Read { done, .. }) = delivered.pop() else {
        panic!()
    };
    // The slot is reissued at a newer generation; the old token must not free the new command's buffer.
    let second = table.submit_read(done.into_buffer(), block(1)).unwrap();
    assert_eq!(second.raw() & 0xFFFF, first.raw() & 0xFFFF);
    let refused_token = {
        control.refuse_next(SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: None,
        });
        let b = arena.acquire(PoolKind::ReadResponse).unwrap();
        let (b, _) = refused(table.submit_read(b, block(2)));
        drop(b);
        // The refused issue took slot 1 at generation 1.
        CommandToken::from_raw(1 << 16 | 1)
    };
    let before_pool = arena.report(PoolKind::ReadResponse);
    let before = table.report();
    inject(first.raw(), Injection::Old);
    inject(refused_token.raw(), Injection::Refused);
    inject(2 << 16 | 3, Injection::Foreign);
    inject(1 << 16 | 9, Injection::OutOfRange);
    assert!(events(&mut table, 8).is_empty());
    assert_eq!(table.report().stale, before.stale + 4);
    assert_eq!(arena.report(PoolKind::ReadResponse), before_pool);
    assert_eq!(table.report().pending, 1);

    // The same token twice in one pick: the first completes the command, the second is stale.
    control.post(second);
    inject(second.raw(), Injection::Duplicate);
    let out = events(&mut table, 8);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].token(), second);
    assert_eq!(table.report().stale, before.stale + 5);
    // After delivery, the same token again is stale.
    drop(out);
    drop(delivered);
    inject(second.raw(), Injection::Duplicate);
    assert!(events(&mut table, 8).is_empty());
    assert_eq!(table.report().stale, before.stale + 6);
    conserved(&table, &arena);
    drop(table);
    assert!(arena.release().is_ok());
}

/// A slot that issues the maximum generation retires when it frees, a refused submit included, and a table whose every slot retired refuses table-full.
#[test]
fn a_slot_at_the_maximum_generation_retires_and_all_retired_is_table_full() {
    let (arena, _log) = arena();
    let (mut table, control) = table_with(&arena, config(7), 2);
    table.set_generation(0, GENERATION_MAX - 1);
    table.set_generation(1, GENERATION_MAX - 1);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let token = table.submit_read(buffer, block(0)).unwrap();
    assert_eq!(token.raw() >> 16, GENERATION_MAX);
    control.post(token);
    let buffer = match events(&mut table, 1).pop() {
        Some(Terminal::Read { done, .. }) => done.into_buffer(),
        other => panic!("{other:?}"),
    };
    assert_eq!(table.report().retired, 1);
    control.refuse_next(SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    });
    let (buffer, _) = refused(table.submit_read(buffer, block(0)));
    let report = table.report();
    assert_eq!((report.retired, report.free_slots), (2, 0));
    let (buffer, refusal) = refused(table.submit_read(buffer, block(0)));
    assert_eq!(refusal, Refusal::TableFull { abandoned: 0 });
    let calls = control.driver_calls();
    let (buffer, _) = refused(table.submit_read(buffer, block(0)));
    assert_eq!(control.driver_calls(), calls);
    conserved(&table, &arena);
    drop((buffer, table));
    assert!(arena.release().is_ok());
}

/// Cancel quarantines without freeing; the later completion frees the buffer inside the table with an `Abandoned` event carrying the raw status.
/// Cancel again, after delivery, after close and after stop is stale and changes nothing.
#[test]
fn cancel_quarantines_and_only_the_terminal_event_frees() {
    cancelled_read(false);
}

/// The table takes the cancelled read's terminal ahead of the quarantine check, so the check reads the buffer free where it requires it quarantined.
#[test]
#[should_panic(expected = "a cancelled read's buffer stays quarantined until its terminal")]
fn negative_control_a_cancelled_read_whose_terminal_arrived_is_not_quarantined() {
    cancelled_read(true);
}

/// With `terminal_taken` false, three reads in turn: one cancelled and followed to its terminal, one delivered, and one pending at the table's close, which the proven stop ends. A cancel of the first again, before and after its terminal, a cancel of the delivered read and a cancel of the third after the close and after the stop are each refused as stale. With `terminal_taken`, the device posts the cancelled read's terminal and the table takes it between the cancel and the quarantine check, which then fails, so the planted run reaches nothing behind that check.
fn cancelled_read(terminal_taken: bool) {
    let (arena, _log) = arena();
    let (mut table, control) = table_with(&arena, config(8), 4);
    let buffer = arena.acquire(PoolKind::Maintenance).unwrap();
    let offset = buffer.offset();
    let unit = DeviceRange::new(0, 4096).unwrap();
    let token = table.submit_read(buffer, unit).unwrap();
    assert_eq!(table.cancel(token), Ok(()));
    if terminal_taken {
        control.post(token);
        assert_eq!(events(&mut table, 1).len(), 1);
    }
    let pool = arena.report(PoolKind::Maintenance);
    assert_eq!(
        (pool.free, pool.storage, pool.quarantined),
        (0, 0, 1),
        "a cancelled read's buffer stays quarantined until its terminal"
    );
    assert_eq!(table.report().abandoned, 1);
    assert!(arena.acquire(PoolKind::Maintenance).is_err());
    assert_eq!(table.cancel(token), Err(Stale));
    conserved(&table, &arena);
    control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
    control.post(token);
    match events(&mut table, 1).pop() {
        Some(Terminal::Abandoned {
            token: t,
            op,
            status,
        }) => {
            assert_eq!(
                (t, op, status),
                (token, Operation::Read, Some(DeviceStatus::Kernel(-5)))
            );
        }
        other => panic!("{other:?}"),
    }
    let pool = arena.report(PoolKind::Maintenance);
    assert_eq!((pool.free, pool.quarantined), (1, 0));
    assert_eq!(table.report().abandoned, 0);
    assert_eq!(table.cancel(token), Err(Stale));
    let again = arena.acquire(PoolKind::Maintenance).unwrap();
    assert_eq!(again.offset(), offset);

    let delivered = table.submit_read(again, unit).unwrap();
    control.post(delivered);
    let buffer = match events(&mut table, 1).pop() {
        Some(Terminal::Read { done, .. }) => done.into_buffer(),
        other => panic!("{other:?}"),
    };
    assert_eq!(table.cancel(delivered), Err(Stale));
    let pending = table.submit_read(buffer, unit).unwrap();
    table.close();
    let before = (table.report(), arena.report(PoolKind::Maintenance));
    assert_eq!(table.cancel(pending), Err(Stale));
    assert_eq!(
        (table.report(), arena.report(PoolKind::Maintenance)),
        before
    );
    let other = arena.acquire(PoolKind::ReadResponse).unwrap();
    assert_eq!(
        refused(table.submit_read(other, block(1))).1,
        Refusal::Closed
    );
    stop(&mut table, &control);
    assert_eq!(table.cancel(pending), Err(Stale));
    conserved(&table, &arena);
    drop(table);
    assert!(arena.release().is_ok());
}

/// Twenty ready completions drain into an output of capacity four in five polls, with every event accounted and the capacity unchanged; capacity zero picks nothing.
#[test]
fn a_burst_drains_in_bounded_polls_without_loss() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 9);
    let mut tokens = Vec::new();
    for index in 0..20 {
        let kind = if index % 2 == 0 {
            PoolKind::ReadResponse
        } else {
            PoolKind::ReceiveWrite
        };
        let buffer = arena.acquire(kind).unwrap();
        tokens.push(table.submit_read(buffer, block(index)).unwrap());
    }
    control.tick(20);
    let mut none = Vec::new();
    assert_eq!(table.poll(&mut none).delivered, 0);
    assert_eq!(control.outstanding(), 20);
    let mut out = Vec::with_capacity(4);
    let mut seen = Vec::new();
    for _ in 0..5 {
        let report = table.poll(&mut out);
        assert_eq!(report.delivered, 4);
        assert_eq!(out.capacity(), 4);
        seen.extend(out.drain(..).map(|event| event.token()));
        conserved(&table, &arena);
    }
    assert_eq!(table.poll(&mut out).delivered, 0);
    seen.sort_unstable_by_key(|token| token.raw());
    tokens.sort_unstable_by_key(|token| token.raw());
    assert_eq!(seen, tokens);
    drop((none, out, table));
    assert!(arena.release().is_ok());
}

/// Output capacities smaller than, equal to and larger than the ready count each deliver `min(spare, ready)` events per poll and lose none.
#[test]
fn every_output_capacity_delivers_within_its_spare_room() {
    for capacity in [1, 3, 5, 8] {
        let (arena, _log) = arena();
        let (mut table, control) = table(&arena, 10);
        for index in 0..5 {
            let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
            table.submit_read(buffer, block(index)).unwrap();
        }
        control.tick(5);
        let mut out = Vec::with_capacity(capacity);
        out.extend(events(&mut table, 0));
        let mut total = 0;
        let mut polls = 0;
        while total < 5 {
            assert!(polls < 5, "capacity {capacity} delivers within five polls");
            let delivered = table.poll(&mut out).delivered;
            assert_eq!(delivered, capacity.min(5 - total), "capacity {capacity}");
            total += delivered;
            polls += 1;
            out.clear();
        }
        assert_eq!(polls, 5usize.div_ceil(capacity));
        drop((out, table));
        assert!(arena.release().is_ok());
    }
}

#[test]
fn quiesce_is_all_returned_once_nothing_is_outstanding() {
    let (arena, log) = arena();
    let (mut table, control) = table(&arena, 11);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let token = table.submit_read(buffer, block(0)).unwrap();
    let mut out = Vec::with_capacity(4);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Draining { outstanding: 1 }
    );
    assert_eq!(table.report().admission, Admission::Closed);
    control.post(token);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::AllReturned)
    );
    assert_eq!(out.len(), 1);
    assert_eq!(table.report().admission, Admission::Closed);
    drop((out, table));
    assert_eq!(arena.release().unwrap(), Released::Complete);
    assert_eq!(log.calls(Op::Unmap).len(), 1);
}

/// A driver swapped in through a loan taken while commands are outstanding could prove a stop for commands the original driver still holds, and the table would return buffers the device can still write.
#[test]
fn the_driver_is_lent_only_after_admission_closed_with_nothing_outstanding() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 13);
    assert!(table.disk_mut().is_none(), "admission is open");
    let pending = table
        .submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), block(0))
        .unwrap();
    let abandoned = table
        .submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), block(1))
        .unwrap();
    table.cancel(abandoned).unwrap();
    table.close();
    assert!(table.disk_mut().is_none(), "two commands are outstanding");
    control.post(pending);
    let mut out = Vec::with_capacity(2);
    table.poll(&mut out);
    assert!(
        table.disk_mut().is_none(),
        "the cancelled command is outstanding"
    );
    control.post(abandoned);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::AllReturned)
    );
    assert!(table.disk_mut().is_some());
    drop((out, table));
    assert_eq!(arena.release().unwrap(), Released::Complete);
}

/// A reset proves the stop: attached commands come back `Quiesced`, detached ones `Abandoned` with no status, across several calls when the output is small, and the arena then releases with one unmap.
#[test]
fn a_proven_stop_delivers_every_record_once_across_calls() {
    let (arena, log) = arena();
    let (mut table, control) = table(&arena, 12);
    let mut tokens = Vec::new();
    for index in 0..5 {
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        tokens.push(table.submit_read(buffer, block(index)).unwrap());
    }
    table.cancel(tokens[1]).unwrap();
    table.cancel(tokens[3]).unwrap();
    control.set_quiesce(QuiesceMode::Reset);
    let mut out = Vec::with_capacity(2);
    let mut seen = Vec::new();
    let mut progress = Vec::new();
    loop {
        assert!(
            progress.len() < 3,
            "the stop delivers within three calls: {progress:?}"
        );
        let step = table.quiesce(&mut out);
        progress.push(step);
        for event in out.drain(..) {
            match event {
                Terminal::Quiesced { token, op, buffer } => {
                    assert_eq!(op, Operation::Read);
                    seen.push((token, true));
                    drop(buffer);
                }
                Terminal::Abandoned { token, status, .. } => {
                    assert_eq!(status, None);
                    seen.push((token, false));
                }
                other => panic!("{other:?}"),
            }
        }
        conserved(&table, &arena);
        if step == QuiesceProgress::Quiesced(Quiesced::DeviceStopped) {
            break;
        }
    }
    assert_eq!(
        progress,
        [
            QuiesceProgress::Delivering { remaining: 3 },
            QuiesceProgress::Delivering { remaining: 1 },
            QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        ]
    );
    seen.sort_unstable_by_key(|(token, _)| token.raw());
    let expected: Vec<_> = tokens
        .iter()
        .enumerate()
        .map(|(index, token)| (*token, index != 1 && index != 3))
        .collect();
    assert_eq!(seen, expected);
    assert_eq!(table.report().admission, Admission::Stopped);
    let calls = control.driver_calls();
    assert_eq!(table.poll(&mut out).delivered, 0);
    assert_eq!(
        control.driver_calls(),
        calls,
        "no driver call after a proven stop"
    );
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    assert_eq!(
        refused(table.submit_read(buffer, block(0))).1,
        Refusal::Stopped
    );
    drop((out, table));
    assert_eq!(arena.release().unwrap(), Released::Complete);
    assert_eq!(log.calls(Op::Unmap).len(), 1);
}

/// Unproven and failed quiesces prove nothing: every buffer stays owned, no `Quiesced` event appears, and the arena stays blocked after the table drops.
#[test]
fn unproven_and_failed_quiesce_keep_every_buffer_owned() {
    for (mode, expected) in [
        (
            QuiesceMode::Unproven,
            QuiesceProgress::Draining { outstanding: 2 },
        ),
        (
            QuiesceMode::Failed(Some(9)),
            QuiesceProgress::Unproven {
                outstanding: 2,
                code: Some(9),
            },
        ),
    ] {
        let (arena, log) = arena();
        let (mut table, control) = table(&arena, 13);
        for index in 0..2 {
            let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            table.submit_write(buffer, block(index)).unwrap();
        }
        control.set_quiesce(mode);
        let mut out = Vec::with_capacity(4);
        for _ in 0..3 {
            assert_eq!(table.quiesce(&mut out), expected);
        }
        assert!(out.is_empty());
        assert_eq!(arena.report(PoolKind::ReceiveWrite).storage, 2);
        drop((out, table));
        assert!(arena.release().is_err());
        assert!(log.calls(Op::Unmap).is_empty());
    }
}

/// A completion the device never reports keeps its buffer storage-owned through any number of polls; only a reset reports device-stopped.
#[test]
fn a_dropped_notification_keeps_its_buffer_owned_until_a_reset() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 14);
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let token = table.submit_write(buffer, block(0)).unwrap();
    control.fault(token, Fault::DropCompletion);
    control.tick(1);
    let mut out = Vec::with_capacity(4);
    for _ in 0..4 {
        assert_eq!(table.poll(&mut out).delivered, 0);
        assert_eq!(
            table.quiesce(&mut out),
            QuiesceProgress::Draining { outstanding: 1 }
        );
    }
    assert_eq!(arena.report(PoolKind::ReceiveWrite).storage, 1);
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    assert!(matches!(out.pop(), Some(Terminal::Quiesced { token: t, .. }) if t == token));
    drop((out, table));
    assert!(arena.release().is_ok());
}

/// A driver whose submit never returns leaves the reserved record counted pending and admission lost.
#[test]
fn a_panicking_driver_submit_leaves_the_record_pending_and_admission_lost() {
    struct Panics;
    // SAFETY: `submit_read` never returns, so no command is ever accepted; every other method proves nothing.
    unsafe impl super::Disk for Panics {
        fn geometry(&self) -> super::DeviceGeometry {
            super::DeviceGeometry {
                capacity: 1 << 20,
                max_transfer: LEN,
                block_size: 4096,
                queue_depth: 4,
            }
        }
        unsafe fn submit_read(
            &mut self,
            _: CommandToken,
            _: DeviceRange,
            _: super::DmaRange,
        ) -> Result<(), SubmitRefusal> {
            panic!("driver failure")
        }
        unsafe fn submit_write(
            &mut self,
            _: CommandToken,
            _: DeviceRange,
            _: super::DmaRange,
        ) -> Result<(), SubmitRefusal> {
            panic!("driver failure")
        }
        fn pick_completions(&mut self, _: &mut super::CompletionSink<'_>) {}
        fn quiesce(&mut self) -> super::QuiesceStatus {
            super::QuiesceStatus::Pending
        }

        fn ring(&mut self) -> u32 {
            0
        }
    }
    let (arena, log) = arena();
    super::loss_pairing::unlatched::<Panics>(&Panics);
    let mut table = CommandTable::new(Panics, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = table.submit_read(buffer, block(0));
    }));
    assert!(caught.is_err());
    let report = table.report();
    assert_eq!(
        (report.pending, report.free_slots, report.admission),
        (1, 3, Admission::Lost)
    );
    assert_eq!(arena.report(PoolKind::ReadResponse).storage, 1);
    // The reserved command was never accepted: its token cannot cancel it.
    assert_eq!(table.cancel(CommandToken::from_raw(1 << 16)), Err(Stale));
    assert_eq!(table.report(), report);
    let other = arena.acquire(PoolKind::ReadResponse).unwrap();
    assert_eq!(
        refused(table.submit_read(other, block(1))).1,
        Refusal::DeviceLost
    );
    drop(table);
    assert!(arena.release().is_err());
    assert!(log.calls(Op::Unmap).is_empty());
}

/// With setup outside the measured window, submit, poll, cancel, close and quiesce allocate nothing.
#[test]
fn the_table_paths_allocate_nothing() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 15);
    let mut out = Vec::with_capacity(usize::from(DEPTH));
    let before = crate::instrument::allocations();
    for round in 0..200u64 {
        let read = arena.acquire(PoolKind::ReadResponse).unwrap();
        let write = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let a = table.submit_read(read, block(round % 8)).unwrap();
        let b = table.submit_write(write, block(8 + round % 8)).unwrap();
        if round % 3 == 0 {
            table.cancel(b).unwrap();
        }
        control.tick(2);
        table.poll(&mut out);
        let _ = a;
        out.clear();
    }
    table.close();
    control.set_quiesce(QuiesceMode::Reset);
    let _ = table.quiesce(&mut out);
    out.clear();
    assert_eq!(crate::instrument::allocations(), before);
    drop((out, table));
    assert!(arena.release().is_ok());
}

/// Seeded operation sequences: after every step the pools and the table match the test's model and every conservation equation, no acquire returns a buffer the model holds in storage or quarantine, and every successful read matches the device shadow.
/// Each seed must witness a successful read, a successful write and a reacquired buffer, so an implementation that only refuses fails.
#[test]
fn seeded_sequences_match_the_model_and_make_progress() {
    use std::collections::{BTreeMap, HashMap};

    use super::super::seeded::SplitMix64;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Held {
        App,
        Storage,
        Quarantined,
    }

    for seed in 1..=64u64 {
        let (arena, _log) = arena();
        let (mut table, control) = table(&arena, seed);
        let mut rng = SplitMix64::new(seed ^ 0xA5A5);
        let blocks = 32usize;
        // Each buffer offset maps to its own device block, so no two commands race on one block.
        let block_of = |offset: usize| (offset / LEN as usize) as u64 % blocks as u64;
        let mut shadow = vec![0u8; blocks];
        let mut held: Vec<Buffer<'_>> = Vec::new();
        let mut state: HashMap<usize, Held> = HashMap::new();
        let mut outstanding: BTreeMap<u64, (usize, Operation, u8)> = BTreeMap::new();
        let mut used: Vec<usize> = Vec::new();
        let (mut reads, mut writes, mut reacquired) = (0, 0, 0);
        let describe = |control: &SimControl| format!("seed {seed}\n{}", control.describe());
        for step in 0..500u64 {
            match rng.below(8) {
                0 | 1 => {
                    let kind = if rng.below(2) == 0 {
                        PoolKind::ReadResponse
                    } else {
                        PoolKind::ReceiveWrite
                    };
                    if let Ok(buffer) = arena.acquire(kind) {
                        let offset = buffer.offset();
                        assert_eq!(state.get(&offset), None, "{}", describe(&control));
                        if used.contains(&offset) {
                            reacquired += 1;
                        }
                        state.insert(offset, Held::App);
                        held.push(buffer);
                    }
                }
                2 | 3 if !held.is_empty() => {
                    let mut buffer = held.swap_remove(rng.below(held.len() as u64) as usize);
                    let offset = buffer.offset();
                    let op = if rng.below(2) == 0 {
                        Operation::Read
                    } else {
                        Operation::Write
                    };
                    let pattern = (step as u8).wrapping_mul(7) | 1;
                    if op == Operation::Write {
                        buffer.bytes_mut().fill(pattern);
                    }
                    let device = block(block_of(offset));
                    let result = match op {
                        Operation::Read => table.submit_read(buffer, device),
                        Operation::Write => table.submit_write(buffer, device),
                    };
                    match result {
                        Ok(token) => {
                            state.insert(offset, Held::Storage);
                            outstanding.insert(token.raw(), (offset, op, pattern));
                            used.push(offset);
                            if rng.below(8) == 0 {
                                control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                            }
                        }
                        Err(rejected) => {
                            assert_eq!(rejected.buffer.offset(), offset);
                            held.push(rejected.buffer);
                        }
                    }
                }
                4 if !outstanding.is_empty() => {
                    let tokens: Vec<u64> = outstanding.keys().copied().collect();
                    let raw = tokens[rng.below(tokens.len() as u64) as usize];
                    let offset = outstanding[&raw].0;
                    match (table.cancel(CommandToken::from_raw(raw)), state[&offset]) {
                        (Ok(()), Held::Storage) => {
                            state.insert(offset, Held::Quarantined);
                        }
                        (Err(Stale), Held::Quarantined) => {}
                        other => panic!("{other:?}\n{}", describe(&control)),
                    }
                }
                5 => control.tick(rng.below(4) as u32),
                6 => {
                    let capacity = rng.below(5) as usize;
                    let mut out = Vec::with_capacity(capacity);
                    table.poll(&mut out);
                    for event in out {
                        let raw = event.token().raw();
                        let (offset, op, pattern) = outstanding.remove(&raw).unwrap_or_else(|| {
                            panic!("{raw:x} not outstanding\n{}", describe(&control))
                        });
                        let block = block_of(offset) as usize;
                        match event {
                            Terminal::Reservation { .. } => {
                                panic!("the data history issues data commands")
                            }
                            Terminal::Read { done, .. } => {
                                assert_eq!(op, Operation::Read);
                                assert_eq!(done.read_len(), LEN);
                                assert_eq!(state[&offset], Held::Storage);
                                assert!(
                                    done.bytes().iter().all(|b| *b == shadow[block]),
                                    "{}",
                                    describe(&control)
                                );
                                reads += 1;
                                state.insert(offset, Held::App);
                                let buffer = done.into_buffer();
                                assert_eq!(buffer.offset(), offset, "{}", describe(&control));
                                held.push(buffer);
                            }
                            Terminal::Written { buffer, .. } => {
                                assert_eq!(op, Operation::Write);
                                assert_eq!(buffer.offset(), offset, "{}", describe(&control));
                                shadow[block] = pattern;
                                writes += 1;
                                state.insert(offset, Held::App);
                                held.push(buffer);
                            }
                            Terminal::Failed {
                                buffer, op: failed, ..
                            } => {
                                assert_eq!(
                                    (buffer.offset(), failed),
                                    (offset, op),
                                    "{}",
                                    describe(&control)
                                );
                                assert_eq!(state[&offset], Held::Storage);
                                state.insert(offset, Held::App);
                                held.push(buffer);
                            }
                            Terminal::Abandoned { status, .. } => {
                                assert_eq!(state[&offset], Held::Quarantined);
                                assert!(status.is_some());
                                if op == Operation::Write
                                    && status == Some(DeviceStatus::Kernel(LEN as i32))
                                {
                                    shadow[block] = pattern;
                                }
                                state.remove(&offset);
                            }
                            Terminal::Quiesced { .. } => panic!("no stop was requested"),
                        }
                    }
                }
                7 if !held.is_empty() => {
                    let buffer = held.swap_remove(rng.below(held.len() as u64) as usize);
                    state.remove(&buffer.offset());
                    drop(buffer);
                }
                _ => {}
            }
            for kind in PoolKind::ALL {
                let pool = arena.report(kind);
                let mine = |want: Held| {
                    state
                        .iter()
                        .filter(|(offset, held)| **held == want && pool_kind(**offset) == kind)
                        .count() as u32
                };
                assert_eq!(
                    (pool.application, pool.storage, pool.quarantined),
                    (
                        mine(Held::App),
                        mine(Held::Storage),
                        mine(Held::Quarantined)
                    ),
                    "{kind:?} step {step}\n{}",
                    describe(&control)
                );
            }
            let report = table.report();
            let count = |want: Held| state.values().filter(|held| **held == want).count() as u32;
            assert_eq!(
                (report.pending, report.abandoned),
                (count(Held::Storage), count(Held::Quarantined))
            );
            conserved(&table, &arena);
        }
        assert!(
            reads > 0 && writes > 0 && reacquired > 0,
            "seed {seed}: reads {reads} writes {writes} reacquired {reacquired}"
        );
        drop(held);
        stop(&mut table, &control);
        drop(table);
        assert!(arena.release().is_ok(), "seed {seed}");
    }
}

/// The pool a backing offset belongs to, from the carving order: 16 read buffers, then 16 receive buffers, then maintenance.
fn pool_kind(offset: usize) -> PoolKind {
    match offset / LEN as usize {
        0..16 => PoolKind::ReadResponse,
        16..32 => PoolKind::ReceiveWrite,
        _ => PoolKind::Maintenance,
    }
}

#[test]
fn the_report_counts_slots_and_admission() {
    let (arena, _log) = arena();
    let (mut table, _control) = table_with(&arena, config(16), 3);
    assert_eq!(
        table.report(),
        TableReport {
            depth: 3,
            free_slots: 3,
            pending: 0,
            abandoned: 0,
            reservations: 0,
            retired: 0,
            stale: 0,
            admission: Admission::Open,
        }
    );
    table.close();
    assert_eq!(table.report().admission, Admission::Closed);
}

/// After a stop, delivery walks the records in slot order and steps over free holes at zero cost in room, one event per unit of room, through poll and quiesce alike, and zero room delivers nothing.
#[test]
fn stopped_delivery_skips_holes_and_honours_room() {
    let (arena, _log) = arena();
    let (mut table, control) = table_with(&arena, config(18), 4);
    let mut tokens = Vec::new();
    for index in 0..4 {
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        tokens.push(table.submit_read(buffer, block(index)).unwrap());
    }
    // Slots are issued lowest first, so `tokens[i]` holds slot `i`; finishing slot 2's command leaves a hole.
    let hole = tokens[2];
    control.post(hole);
    assert_eq!(events(&mut table, 1).len(), 1);
    control.set_quiesce(QuiesceMode::Reset);
    let mut none = Vec::new();
    assert_eq!(
        table.quiesce(&mut none),
        QuiesceProgress::Delivering { remaining: 3 }
    );
    assert!(
        table.disk_mut().is_none(),
        "a stopped table that holds three records lends no driver"
    );
    let mut one = Vec::with_capacity(1);
    let mut order = Vec::new();
    assert_eq!(table.poll(&mut one).delivered, 1);
    order.extend(one.drain(..).map(|event| event.token().raw() & 0xFFFF));
    assert_eq!(table.report().pending, 2);
    assert_eq!(
        table.quiesce(&mut one),
        QuiesceProgress::Delivering { remaining: 1 }
    );
    assert!(
        table.disk_mut().is_none(),
        "a stopped table that holds one record lends no driver"
    );
    order.extend(one.drain(..).map(|event| event.token().raw() & 0xFFFF));
    assert_eq!(table.poll(&mut none).delivered, 0);
    // The hole at slot 2 costs zero room, so this call delivers slot 3.
    assert_eq!(
        table.quiesce(&mut one),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    assert!(
        table.disk_mut().is_some(),
        "a stopped table that delivered every record lends its driver"
    );
    order.extend(one.drain(..).map(|event| event.token().raw() & 0xFFFF));
    assert_eq!(order, [0, 1, 3]);
    conserved(&table, &arena);
    drop((none, one, table));
    assert!(arena.release().is_ok());
}

#[test]
fn the_stopped_drain_finds_outstanding_slots_behind_every_empty_run() {
    let (arena, _log) = arena();
    for depth in 1..=DEPTH {
        let slots = usize::from(depth);
        for first in 0..slots {
            for second in first..slots {
                let (mut table, control) = table_with(&arena, config(u64::from(depth)), depth);
                let mut tokens = Vec::new();
                for index in 0..slots {
                    let range = block(index as u64);
                    let token = if index % 2 == 0 {
                        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
                        table.submit_read(buffer, range).unwrap()
                    } else {
                        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
                        table.submit_write(buffer, range).unwrap()
                    };
                    tokens.push(token);
                }
                let outstanding: Vec<usize> = if first == second {
                    vec![first]
                } else {
                    vec![first, second]
                };
                for (index, token) in tokens.iter().enumerate() {
                    if !outstanding.contains(&index) {
                        control.post(*token);
                    }
                }
                assert_eq!(events(&mut table, slots).len(), slots - outstanding.len());
                control.set_quiesce(QuiesceMode::Reset);
                let room = 1 + (first + second) % 2;
                let mut out = Vec::with_capacity(room);
                let (mut order, mut calls) = (Vec::new(), 0);
                loop {
                    calls += 1;
                    let progress = table.quiesce(&mut out);
                    for event in out.drain(..) {
                        let Terminal::Quiesced { token, op, .. } = event else {
                            panic!("{event:?}")
                        };
                        let slot = usize::from(super::slot_of(token));
                        assert_eq!(token, tokens[slot]);
                        let expected = if slot % 2 == 0 {
                            Operation::Read
                        } else {
                            Operation::Write
                        };
                        assert_eq!(op, expected);
                        order.push(slot);
                    }
                    if progress == QuiesceProgress::Quiesced(Quiesced::DeviceStopped) {
                        break;
                    }
                    assert!(
                        calls <= slots,
                        "depth {depth}: {outstanding:?} never drained"
                    );
                }
                assert_eq!(order, outstanding, "depth {depth}, room {room}");
                assert_eq!(calls, outstanding.len().div_ceil(room), "depth {depth}");
                conserved(&table, &arena);
                drop((out, table));
            }
        }
    }
    assert!(arena.release().is_ok());
}

/// A slot that issued the maximum generation and is outstanding at a proven stop retires when the stopped drain empties it; every other emptied slot counts as free.
#[test]
fn a_slot_at_the_maximum_generation_retires_in_the_stopped_drain() {
    let (arena, _log) = arena();
    let (mut table, control) = table_with(&arena, config(31), 3);
    table.set_generation(1, GENERATION_MAX - 1);
    let mut tokens = Vec::new();
    for index in 0..3 {
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        tokens.push(table.submit_read(buffer, block(index)).unwrap());
    }
    // Slots are issued lowest first, so `tokens[1]` holds slot 1 at the maximum generation.
    assert_eq!(tokens[1].raw() >> 16, GENERATION_MAX);
    control.set_quiesce(QuiesceMode::Reset);
    let mut out = Vec::with_capacity(2);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Delivering { remaining: 1 }
    );
    let report = table.report();
    assert_eq!(
        (report.free_slots, report.retired, report.pending),
        (1, 1, 1)
    );
    conserved(&table, &arena);
    out.clear();
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    let report = table.report();
    assert_eq!(
        (report.free_slots, report.retired, report.pending),
        (2, 1, 0)
    );
    conserved(&table, &arena);
    drop((out, table));
    assert!(arena.release().is_ok());
}

/// A stopped drain appends behind the events its output already holds: it fills exactly the spare room in slot order, keeps the earlier events and the output's allocation, delivers nothing into a full output, and continues after the last delivered slot.
#[test]
fn the_stopped_drain_appends_behind_earlier_events_within_spare_room() {
    let (arena, _log) = arena();
    let (mut table, control) = table_with(&arena, config(32), 6);
    let mut tokens = Vec::new();
    for index in 0..6 {
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        tokens.push(table.submit_read(buffer, block(index)).unwrap());
    }
    table.cancel(tokens[3]).unwrap();
    control.post(tokens[0]);
    let mut out = Vec::with_capacity(4);
    assert_eq!(table.poll(&mut out).delivered, 1);
    let address = out.as_ptr();
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Delivering { remaining: 2 }
    );
    assert_eq!((out.len(), out.capacity(), out.as_ptr()), (4, 4, address));
    assert!(matches!(&out[0], Terminal::Read { token, .. } if *token == tokens[0]));
    assert!(matches!(&out[1], Terminal::Quiesced { token, .. } if *token == tokens[1]));
    assert!(matches!(&out[2], Terminal::Quiesced { token, .. } if *token == tokens[2]));
    assert!(
        matches!(&out[3], Terminal::Abandoned { token, status: None, .. } if *token == tokens[3])
    );
    assert_eq!(table.poll(&mut out).delivered, 0);
    assert_eq!(out.len(), 4);
    conserved(&table, &arena);
    out.truncate(3);
    assert_eq!(table.poll(&mut out).delivered, 1);
    assert_eq!((out.len(), out.capacity(), out.as_ptr()), (4, 4, address));
    assert!(matches!(&out[0], Terminal::Read { token, .. } if *token == tokens[0]));
    assert!(matches!(&out[3], Terminal::Quiesced { token, .. } if *token == tokens[4]));
    out.clear();
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    assert!(matches!(out.as_slice(), [Terminal::Quiesced { token, .. }] if *token == tokens[5]));
    conserved(&table, &arena);
    drop((out, table));
    assert!(arena.release().is_ok());
}

/// A read of 4 KiB into a 16 KiB buffer presents exactly those 4 KiB as read-done evidence; the rest of the buffer keeps its previous bytes.
#[test]
fn read_done_covers_exactly_the_requested_length() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 19);
    control.write_device(0, &[0xAB; 4096]);
    let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    buffer.bytes_mut().fill(0x77);
    let token = table
        .submit_read(buffer, DeviceRange::new(0, 4096).unwrap())
        .unwrap();
    control.post(token);
    let Some(Terminal::Read { done, .. }) = events(&mut table, 1).pop() else {
        panic!("{}", control.describe())
    };
    assert_eq!(done.read_len(), 4096);
    assert_eq!(done.bytes(), &[0xAB; 4096][..]);
    let buffer = done.into_buffer();
    assert!(buffer.bytes()[4096..].iter().all(|byte| *byte == 0x77));
    drop((buffer, table));
    assert!(arena.release().is_ok());
}

/// Completions posted in reverse order pair each token with its own buffer, bytes and status.
#[test]
fn reordered_completions_pair_each_token_with_its_own_buffer() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 20);
    control.write_device(0, &[0x01; LEN as usize]);
    control.write_device(LEN as usize, &[0x02; LEN as usize]);
    let mut expected = Vec::new();
    for index in 0..2u64 {
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let offset = buffer.offset();
        let token = table.submit_read(buffer, block(index)).unwrap();
        expected.push((token, offset, index as u8 + 1));
    }
    let mut writes = Vec::new();
    for index in 2..4u64 {
        let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        buffer.bytes_mut().fill(0x40 + index as u8);
        let offset = buffer.offset();
        let token = table.submit_write(buffer, block(index)).unwrap();
        writes.push((token, offset, index));
    }
    control.fault(writes[0].0, Fault::Status(DeviceStatus::Kernel(-28)));
    for (token, _, _) in writes.iter().rev() {
        control.post(*token);
    }
    for (token, _, _) in expected.iter().rev() {
        control.post(*token);
    }
    for event in events(&mut table, 8) {
        match event {
            Terminal::Read {
                token,
                done,
                status,
            } => {
                let (_, offset, pattern) = expected.iter().find(|(t, _, _)| *t == token).unwrap();
                assert_eq!(status, DeviceStatus::Kernel(LEN as i32));
                assert!(done.bytes().iter().all(|byte| byte == pattern));
                assert_eq!(done.into_buffer().offset(), *offset);
            }
            Terminal::Written {
                token,
                buffer,
                status,
            } => {
                assert_eq!(token, writes[1].0);
                assert_eq!(status, DeviceStatus::Kernel(LEN as i32));
                assert_eq!(buffer.offset(), writes[1].1);
            }
            Terminal::Failed {
                token,
                buffer,
                status,
                op,
                ..
            } => {
                assert_eq!(
                    (token, op, status),
                    (writes[0].0, Operation::Write, DeviceStatus::Kernel(-28))
                );
                assert_eq!(buffer.offset(), writes[0].1);
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        control.device(3 * LEN as usize, LEN as usize),
        vec![0x43; LEN as usize]
    );
    assert_eq!(
        control.device(2 * LEN as usize, LEN as usize),
        vec![0; LEN as usize]
    );
    drop(table);
    assert!(arena.release().is_ok());
}

/// A table dropped while a cancelled command is still in flight leaves its buffer quarantined forever, which blocks release without an unmap.
#[test]
fn a_dropped_table_keeps_a_quarantined_buffer_held() {
    let (arena, log) = arena();
    let (mut table, _control) = table(&arena, 21);
    let buffer = arena.acquire(PoolKind::Maintenance).unwrap();
    let token = table
        .submit_read(buffer, DeviceRange::new(0, 4096).unwrap())
        .unwrap();
    table.cancel(token).unwrap();
    drop(table);
    assert_eq!(arena.report(PoolKind::Maintenance).quarantined, 1);
    let blocked = arena.release().unwrap_err();
    assert_eq!(blocked.held[2], (PoolKind::Maintenance, 1));
    assert!(log.calls(Op::Unmap).is_empty());
}

/// After a proven stop, an undelivered command cannot be cancelled, and delivering it, servicing the table or admitting the medium makes no driver call; an open table forwards the admission.
#[test]
fn after_a_stop_cancel_is_stale_and_the_driver_is_never_called() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 22);
    let before_admission = control.driver_calls();
    table.admit_medium(&crate::storage::Fenced::assumed());
    assert_eq!(
        control.driver_calls(),
        before_admission + 1,
        "an open table forwards the admission"
    );
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let token = table.submit_read(buffer, block(0)).unwrap();
    control.set_quiesce(QuiesceMode::Reset);
    let mut none = Vec::new();
    assert_eq!(
        table.quiesce(&mut none),
        QuiesceProgress::Delivering { remaining: 1 }
    );
    let calls = control.driver_calls();
    let before = table.report();
    assert_eq!(table.cancel(token), Err(Stale));
    assert_eq!(table.report(), before);
    assert_eq!(arena.report(PoolKind::ReadResponse).storage, 1);
    let mut out = Vec::with_capacity(1);
    assert_eq!(table.poll(&mut none).delivered, 0);
    makes_no_driver_call(&mut table, &control, calls);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    assert!(matches!(out.pop(), Some(Terminal::Quiesced { token: t, .. }) if t == token));
    table.service_disk();
    assert_eq!(control.driver_calls(), calls);
    drop((none, out, table));
    assert!(arena.release().is_ok());
}

/// Services the table, then admits the medium, and asserts after each that the driver saw no call beyond the `calls`
/// it had seen.
fn makes_no_driver_call(table: &mut CommandTable<'_, SimDisk>, control: &SimControl, calls: usize) {
    table.service_disk();
    assert_eq!(
        control.driver_calls(),
        calls,
        "a stopped table services no driver"
    );
    table.admit_medium(&crate::storage::Fenced::assumed());
    assert_eq!(
        control.driver_calls(),
        calls,
        "a stopped table admits no medium"
    );
}

/// The planted missing stop: a table that holds an accepted read and made no stop services the sim disk, the driver
/// call a stopped table whose service lost its guard would make, and the stopped table's service check rejects it.
#[test]
#[should_panic(expected = "a stopped table services no driver")]
fn negative_control_a_table_with_no_stop_calls_the_driver() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 22);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    table.submit_read(buffer, block(0)).unwrap();
    let calls = control.driver_calls();
    makes_no_driver_call(&mut table, &control, calls);
}

/// A submit of a buffer a device still reads stops at its precondition assertion before it takes a slot or calls the driver.
#[test]
fn a_submit_of_a_device_held_buffer_fails_its_precondition_before_the_driver() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 23);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let held = buffer.source(0..4096).unwrap().hold().unwrap();
    let (calls, before) = (control.driver_calls(), table.report());
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = table.submit_read(buffer, block(0));
    }));
    let message = caught.expect_err("the submit asserts its precondition");
    assert_eq!(
        message.downcast_ref::<&str>(),
        Some(&"a buffer a device reads takes no device write")
    );
    assert_eq!((control.driver_calls(), table.report()), (calls, before));
    drop(held);
    assert_eq!(arena.report(PoolKind::ReadResponse).nic_held, 0);
    drop(table);
    assert!(arena.release().is_ok());
}

/// A table whose only slot holds a cancelled command refuses table-full with its abandoned count, after every earlier check, without a driver call.
#[test]
fn a_quarantine_full_table_refuses_with_its_abandoned_count() {
    let (arena, _log) = arena();
    let (other, _) = self::arena();
    let (mut table, control) = table_with(&arena, config(23), 1);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let token = table.submit_read(buffer, block(0)).unwrap();
    table.cancel(token).unwrap();
    let calls = control.driver_calls();
    let foreign = other.acquire(PoolKind::ReadResponse).unwrap();
    assert_eq!(
        refused(table.submit_read(foreign, block(1))).1,
        Refusal::ForeignArena
    );
    let beyond = DeviceRange::new(64 * u64::from(LEN), LEN).unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let (buffer, refusal) = refused(table.submit_read(buffer, beyond));
    assert_eq!(refusal, Refusal::OutOfCapacity);
    let offset = buffer.offset();
    let (buffer, refusal) = refused(table.submit_read(buffer, block(1)));
    assert_eq!(refusal, Refusal::TableFull { abandoned: 1 });
    assert_eq!(buffer.offset(), offset);
    assert_eq!(control.driver_calls(), calls);
    assert_eq!(arena.report(PoolKind::ReadResponse).quarantined, 1);
    conserved(&table, &arena);
    drop(buffer);
    stop(&mut table, &control);
    drop(table);
    assert!(arena.release().is_ok());
    assert!(other.release().is_ok());
}

/// Every driver refusal reason returns the same buffer with its bytes, leaves nothing pending, moves no device bytes, and produces no event.
#[test]
fn every_driver_refusal_owns_nothing_and_moves_nothing() {
    for reason in [
        RefusalReason::QueueFull,
        RefusalReason::InvalidRange,
        RefusalReason::DeviceGone,
    ] {
        let (arena, _log) = arena();
        let (mut table, control) = table(&arena, 24);
        control.write_device(0, &[0xD0; LEN as usize]);
        let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        buffer.bytes_mut().fill(0x3C);
        let offset = buffer.offset();
        let scripted = SubmitRefusal {
            reason,
            code: Some(-3),
        };
        control.refuse_next(scripted);
        let (buffer, refusal) = refused(table.submit_write(buffer, block(0)));
        assert_eq!(refusal, Refusal::Device(scripted));
        assert_eq!(buffer.offset(), offset);
        assert!(buffer.bytes().iter().all(|byte| *byte == 0x3C));
        let report = table.report();
        assert_eq!((report.pending, report.free_slots), (0, u32::from(DEPTH)));
        assert_eq!(arena.report(PoolKind::ReceiveWrite).application, 1);
        control.tick(4);
        assert!(events(&mut table, 4).is_empty());
        assert_eq!(control.device(0, LEN as usize), vec![0xD0; LEN as usize]);
        let lost = reason == RefusalReason::DeviceGone;
        assert_eq!(table.report().admission == Admission::Lost, lost);
        drop((buffer, table));
        assert!(arena.release().is_ok());
    }
}

/// Poll counts only spare room: with two events already in an output of four, it picks the two completions that room
/// holds and leaves a stale one behind them queued, delivers nothing while the output is full, then the rest.
#[test]
fn poll_uses_spare_room_not_capacity() {
    spare_room_of_an_output_of(4);
}

/// The planted capacity: an output of five has room for three beside the two events it holds, so the second poll
/// picks the two completions and the stale one queued behind them, the pick a poll that took an output of four's
/// capacity for its room makes, and the spare-room check rejects it.
#[test]
#[should_panic(expected = "the second poll picks only up to the output's spare room")]
fn negative_control_an_output_of_five_lets_the_second_poll_pick_the_stale_completion() {
    spare_room_of_an_output_of(5);
}

/// Five reads polled into an output of `capacity`: two complete and deliver; two more complete with a stale
/// completion queued behind them, and the second poll picks the two an output of four has room for; the last read
/// completes and a poll of the full output delivers nothing; after the output is cleared one poll picks the stale
/// completion and delivers the last read. The expected counts are an output of four's for every `capacity`.
fn spare_room_of_an_output_of(capacity: usize) {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 25);
    for index in 0..5 {
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        table.submit_read(buffer, block(index)).unwrap();
    }
    control.tick(2);
    let mut out = Vec::with_capacity(capacity);
    assert_eq!(table.poll(&mut out).delivered, 2);
    control.tick(2);
    control.inject(
        Completion {
            token: CommandToken::from_raw(2 << 16 | 19),
            status: DeviceStatus::Kernel(LEN as i32),
        },
        Injection::Foreign,
    );
    let second = table.poll(&mut out);
    assert_eq!(
        second.delivered, 2,
        "the second poll delivers the two completions posted before it"
    );
    assert_eq!(
        second,
        PollReport {
            delivered: 2,
            stale: 0,
            limit: 2,
            drained: false,
        },
        "the second poll picks only up to the output's spare room"
    );
    control.tick(1);
    assert_eq!(table.poll(&mut out).delivered, 0);
    assert_eq!(out.len(), 4);
    out.clear();
    assert_eq!(
        table.poll(&mut out),
        PollReport {
            delivered: 1,
            stale: 1,
            limit: 4,
            drained: true,
        }
    );
    assert_eq!(out.capacity(), capacity);
    assert_eq!(control.outstanding(), 0);
    drop((out, table));
    assert!(arena.release().is_ok());
}

/// Through the table: a dropped command, a halted device and bytes executed before their completion posts all keep the buffer storage-owned with no event until a completion or a proven stop.
#[test]
fn undelivered_commands_keep_their_buffers_owned() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 26);
    let dropped = table
        .submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), block(0))
        .unwrap();
    let halted = table
        .submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), block(1))
        .unwrap();
    let executed = table
        .submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), block(2))
        .unwrap();
    control.fault(dropped, Fault::DropCommand);
    control.post(dropped);
    control.execute(executed);
    control.set_halted(true);
    control.tick(4);
    for _ in 0..3 {
        assert!(events(&mut table, 4).is_empty());
        assert_eq!(table.report().pending, 3);
        assert_eq!(arena.report(PoolKind::ReadResponse).storage, 3);
    }
    control.set_halted(false);
    control.post(executed);
    control.tick(4);
    let tokens: Vec<_> = events(&mut table, 4).iter().map(Terminal::token).collect();
    assert_eq!(tokens.len(), 2);
    assert!(tokens.contains(&halted) && tokens.contains(&executed));
    assert_eq!(table.report().pending, 1);
    stop(&mut table, &control);
    drop(table);
    assert!(arena.release().is_ok());
}

/// Draining after a proven stop allocates nothing, for attached and detached records alike.
#[test]
fn the_stopped_drain_allocates_nothing() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 27);
    let mut tokens = Vec::new();
    for index in 0..6 {
        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        tokens.push(table.submit_write(buffer, block(index)).unwrap());
    }
    for token in tokens.iter().step_by(2) {
        table.cancel(*token).unwrap();
    }
    control.set_quiesce(QuiesceMode::Reset);
    let mut out = Vec::with_capacity(1);
    let before = crate::instrument::allocations();
    let mut progress = table.quiesce(&mut out);
    for _ in 0..8 {
        if progress == QuiesceProgress::Quiesced(Quiesced::DeviceStopped) {
            break;
        }
        out.clear();
        table.poll(&mut out);
        out.clear();
        progress = table.quiesce(&mut out);
    }
    assert_eq!(progress, QuiesceProgress::Quiesced(Quiesced::DeviceStopped));
    out.clear();
    assert_eq!(crate::instrument::allocations(), before);
    drop((out, table));
    assert!(arena.release().is_ok());
}

/// `disk_mut` lends the driver only once admission leaves `Open`, so an open table reaches driver housekeeping through `service_disk`.
#[test]
fn an_open_table_services_its_driver() {
    struct Services {
        calls: usize,
        rings: usize,
    }
    // SAFETY: every submit is refused, so no command is ever accepted or reported.
    unsafe impl super::Disk for Services {
        fn geometry(&self) -> super::DeviceGeometry {
            super::DeviceGeometry {
                capacity: 1 << 20,
                max_transfer: LEN,
                block_size: 4096,
                queue_depth: 4,
            }
        }
        unsafe fn submit_read(
            &mut self,
            _: CommandToken,
            _: DeviceRange,
            _: super::DmaRange,
        ) -> Result<(), SubmitRefusal> {
            Err(SubmitRefusal {
                reason: RefusalReason::QueueFull,
                code: None,
            })
        }
        unsafe fn submit_write(
            &mut self,
            _: CommandToken,
            _: DeviceRange,
            _: super::DmaRange,
        ) -> Result<(), SubmitRefusal> {
            Err(SubmitRefusal {
                reason: RefusalReason::QueueFull,
                code: None,
            })
        }
        fn pick_completions(&mut self, _: &mut super::CompletionSink<'_>) {}
        fn quiesce(&mut self) -> super::QuiesceStatus {
            super::QuiesceStatus::Pending
        }
        fn service(&mut self) {
            self.calls += 1;
        }

        fn ring(&mut self) -> u32 {
            self.rings += 1;
            3
        }
    }
    let (arena, _log) = arena();
    super::loss_pairing::unlatched::<Services>(&Services { calls: 0, rings: 0 });
    let mut table = CommandTable::new(
        Services { calls: 0, rings: 0 },
        &arena,
        4,
        &mut EngineBudget::new(usize::MAX),
    )
    .map_err(|(error, _)| error)
    .unwrap();
    assert!(table.disk_mut().is_none());
    table.service_disk();
    assert_eq!(
        table.ring_disk(),
        3,
        "the table hands its driver's count on"
    );
    table.close();
    let seen = table.disk_mut().map(|disk| (disk.calls, disk.rings));
    assert_eq!(seen, Some((1, 1)));
}

/// A reserved command whose driver call never returned matches no completion, even one carrying its exact token.
#[test]
fn a_reserved_command_ignores_a_completion_with_its_token() {
    struct Reports {
        done: Option<Completion>,
    }
    // SAFETY: `submit_read` never returns, so no command is accepted; the completion it queues first models a device that reports the reserved command anyway, which the table must treat as stale.
    unsafe impl super::Disk for Reports {
        fn geometry(&self) -> super::DeviceGeometry {
            super::DeviceGeometry {
                capacity: 1 << 20,
                max_transfer: LEN,
                block_size: 4096,
                queue_depth: 4,
            }
        }
        unsafe fn submit_read(
            &mut self,
            token: CommandToken,
            _: DeviceRange,
            _: super::DmaRange,
        ) -> Result<(), SubmitRefusal> {
            self.done = Some(Completion {
                token,
                status: DeviceStatus::Kernel(LEN as i32),
            });
            panic!("driver failure")
        }
        unsafe fn submit_write(
            &mut self,
            _: CommandToken,
            _: DeviceRange,
            _: super::DmaRange,
        ) -> Result<(), SubmitRefusal> {
            panic!("driver failure")
        }
        fn pick_completions(&mut self, sink: &mut super::CompletionSink<'_>) {
            if let Some(done) = self.done.take() {
                let _ = sink.push(done);
            }
        }
        fn quiesce(&mut self) -> super::QuiesceStatus {
            super::QuiesceStatus::Pending
        }

        fn ring(&mut self) -> u32 {
            0
        }
    }
    let (arena, _log) = arena();
    super::loss_pairing::unlatched::<Reports>(&Reports { done: None });
    let mut table = CommandTable::new(
        Reports { done: None },
        &arena,
        4,
        &mut EngineBudget::new(usize::MAX),
    )
    .map_err(|(error, _)| error)
    .unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = table.submit_read(buffer, block(0));
    }));
    assert!(caught.is_err());
    let mut out = Vec::with_capacity(4);
    let report = table.poll(&mut out);
    assert_eq!((report.delivered, report.stale), (0, 1));
    assert_eq!(table.report().pending, 1);
    assert_eq!(arena.report(PoolKind::ReadResponse).storage, 1);
    drop((out, table));
    assert!(arena.release().is_err());
}

#[test]
fn a_pick_that_unwinds_delivers_the_completions_it_pushed_once_and_loses_the_table() {
    for (at, room) in [
        (Unwind::Pushed, 4usize),
        (Unwind::Pushed, 1),
        (Unwind::Drained, 4),
    ] {
        let (arena, _log) = arena();
        let (mut table, control) = table(&arena, 48);
        let tokens: Vec<CommandToken> = (0..2)
            .map(|index| {
                let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
                table.submit_read(buffer, block(index)).unwrap()
            })
            .collect();
        for token in &tokens {
            control.post(*token);
        }
        control.unwind_next(Some(at));
        let mut first = Vec::with_capacity(room);
        let picked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            table.poll(&mut first);
        }));
        let read = |out: &[Terminal<'_>]| -> Vec<(CommandToken, DeviceStatus)> {
            (out.iter())
                .map(|terminal| match terminal {
                    Terminal::Read { token, status, .. } => (*token, *status),
                    other => panic!("another terminal: {other:?}"),
                })
                .collect()
        };
        let done = |tokens: &[CommandToken]| -> Vec<(CommandToken, DeviceStatus)> {
            (tokens.iter())
                .map(|token| (*token, DeviceStatus::Kernel(LEN as i32)))
                .collect()
        };
        let (pushed, kept) = tokens.split_at(room.min(tokens.len()));
        assert!(
            picked.is_err(),
            "{at:?}, room {room}: the unwind of the pick or of its drained read reaches the caller"
        );
        assert_eq!(
            (read(&first), table.report().stale),
            (done(pushed), 0),
            "{at:?}, room {room}: the poll delivers each completion the pick pushed, by its own terminal, ahead of the unwind"
        );
        assert_eq!(
            (
                table.report().admission,
                table.recorded_loss(),
                table.report().pending as usize
            ),
            (Admission::Lost, true, kept.len()),
            "{at:?}, room {room}: a pick or a drained read that unwinds loses the table, which keeps each command the pick did not push outstanding"
        );
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let (buffer, refusal) = refused(table.submit_read(buffer, block(2)));
        assert_eq!(refusal, Refusal::DeviceLost, "{at:?}, room {room}");
        drop(buffer);
        let mut second = Vec::with_capacity(4);
        let report = table.poll(&mut second);
        assert_eq!(
            (read(&second), report.delivered, report.stale),
            (done(kept), kept.len(), 0),
            "{at:?}, room {room}: a later pick of the lost table delivers each completion the first pick kept, once, and repeats none it delivered"
        );
        let mut third = Vec::with_capacity(4);
        let report = table.poll(&mut third);
        assert_eq!(
            (report.delivered, report.stale, third.len()),
            (0, 0, 0),
            "{at:?}, room {room}: a further poll repeats no delivered completion"
        );
        let report = table.report();
        assert_eq!(
            (report.pending, report.free_slots, report.stale),
            (0, u32::from(DEPTH), 0),
            "{at:?}, room {room}"
        );
        conserved(&table, &arena);
        drop((first, second, third, table));
        assert!(
            arena.release().is_ok(),
            "{at:?}, room {room}: every buffer came back with its terminal"
        );
    }
}

/// The table's poll through the driver's reaping pick keeps the ordinary poll's custody, its stale count and
/// its unwound pick, and returns what the pick took. Two posted reads with a completion of no command between
/// them come back as the two reads' own terminals, one stale count and a pick that took three, with the third
/// command still the table's. A pick that then unwinds behind its push delivers the third read's terminal once,
/// loses the table and leaves no command out, and every buffer comes back. A poll that dropped custody at the
/// reaping pick would leave a slot or a buffer behind, and one that swallowed the unwind would leave the table
/// open.
#[test]
fn the_poll_through_the_reaping_pick_keeps_custody_the_stale_count_and_the_unwound_pick() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 48);
    let tokens: Vec<CommandToken> = (0..3)
        .map(|index| {
            let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
            table.submit_read(buffer, block(index)).unwrap()
        })
        .collect();
    let status = DeviceStatus::Kernel(LEN as i32);
    let read = |out: &[Terminal<'_>]| -> Vec<(CommandToken, DeviceStatus)> {
        (out.iter())
            .map(|terminal| match terminal {
                Terminal::Read { token, status, .. } => (*token, *status),
                other => panic!("another terminal: {other:?}"),
            })
            .collect()
    };
    let done = |tokens: &[CommandToken]| -> Vec<(CommandToken, DeviceStatus)> {
        tokens.iter().map(|token| (*token, status)).collect()
    };
    control.post(tokens[0]);
    // A later generation of the first read's slot, which no command holds.
    control.inject(
        Completion {
            token: CommandToken::from_raw(tokens[0].raw() + (5 << 16)),
            status,
        },
        Injection::Foreign,
    );
    control.post(tokens[1]);
    let mut first = Vec::with_capacity(4);
    let (report, taken) = table.poll_arrived(&mut first);
    assert_eq!(
        (report.delivered, report.stale, taken, read(&first)),
        (2, 1, 3, done(&tokens[..2])),
        "(the terminals delivered, the completions of no command, the completions the pick took, the terminals)"
    );
    assert_eq!(
        (table.report().pending, table.report().stale),
        (1, 1),
        "the table keeps the third command and counted the completion of no command"
    );
    control.post(tokens[2]);
    control.unwind_next(Some(Unwind::Pushed));
    let mut second = Vec::with_capacity(4);
    let picked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        table.poll_arrived(&mut second);
    }));
    assert!(
        picked.is_err(),
        "the unwind of the reaping pick reaches the caller"
    );
    assert_eq!(
        (
            read(&second),
            table.report().admission,
            table.recorded_loss(),
            table.report().pending,
            table.report().free_slots
        ),
        (
            done(&tokens[2..]),
            Admission::Lost,
            true,
            0,
            u32::from(DEPTH)
        ),
        "the poll delivers the completion the pick pushed ahead of the unwind and loses the table"
    );
    conserved(&table, &arena);
    drop((first, second, table));
    assert!(
        arena.release().is_ok(),
        "every buffer came back with its terminal"
    );
}

#[test]
fn a_report_check_that_unwinds_refuses_that_report_delivers_the_rest_of_the_pick_and_loses_the_table()
 {
    use crate::storage::gate_fixture;
    use crate::storage::volume_fixture::{attached, config_for};
    for second in [None, Some(super::ReportError::OwnHostIdKey)] {
        let arena = gate_fixture::arena();
        let (disk, control) = attached(config_for(7));
        let (disk, registry) = gate_fixture::reserving(disk);
        let mut table = CommandTable::new(disk, &arena, 8, &mut EngineBudget::new(usize::MAX))
            .map_err(|(error, _)| error)
            .unwrap();
        table.admit_medium(&crate::storage::Fenced::assumed_for(gate_fixture::own()));
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let read = table
            .submit_read(buffer, DeviceRange::new(0, 4096).unwrap())
            .map_err(|rejected| rejected.refusal)
            .expect("the driver accepts the read");
        let report = super::ReservationCommand::Report { not_before: 0 };
        let unchecked = table.submit_reservation(report, 0).expect("a Report");
        let checked = table.submit_reservation(report, 1).expect("a Report");
        control.tick(64);
        let raw = DeviceStatus::Nvme(0x1000);
        assert_eq!(
            raw.classify(4096),
            super::Classification::Success,
            "premise: the first Report's raw status is a success apart from the fixture's zero"
        );
        {
            let mut registry = registry.borrow_mut();
            registry.report_check_unwinds = true;
            registry.report_check = second;
            registry.report_status = Some(raw);
        }
        let mut out = Vec::with_capacity(4);
        let polled = table.poll(&mut out);
        assert!(
            !registry.borrow().report_check_unwinds,
            "premise: {second:?}: the first Report's check unwound"
        );
        let ended: Vec<(
            CommandToken,
            Option<DeviceStatus>,
            Option<super::ReportError>,
        )> = (out.iter())
            .map(|terminal| match terminal {
                Terminal::Read { token, status, .. } => (*token, Some(*status), None),
                Terminal::Reservation {
                    token,
                    status,
                    report_error,
                } => (*token, *status, *report_error),
                other => panic!("another terminal: {other:?}"),
            })
            .collect();
        let done = Some(DeviceStatus::Nvme(0));
        assert_eq!(
            (ended, polled.delivered, polled.stale),
            (
                vec![
                    (read, Some(DeviceStatus::Kernel(4096)), None),
                    (unchecked, Some(raw), Some(super::ReportError::Unchecked)),
                    (checked, done, second),
                ],
                3,
                0
            ),
            "{second:?}: each command of the pick ends once under its own device status: the Report whose check unwound as refused under the raw status its completion carried, and the Report behind it as its own check answered"
        );
        assert_eq!(
            (
                table.reservation_report(unchecked).is_some(),
                table.reservation_report(checked).is_some()
            ),
            (false, second.is_none()),
            "{second:?}: the table hands out the bytes of a Report its check passed alone"
        );
        assert_eq!(
            (
                table.refused_report(unchecked).is_some(),
                table.refused_report(checked).is_some()
            ),
            (true, second.is_some()),
            "{second:?}: the table keeps the bytes of a Report whose check unwound or refused it for the caller's own parser"
        );
        assert_eq!(
            (table.report().admission, table.recorded_loss()),
            (Admission::Lost, true),
            "{second:?}: a Report check that unwinds loses the table"
        );
        let mut later = Vec::with_capacity(4);
        assert_eq!(table.poll(&mut later).delivered, 0);
        assert_eq!(table.report().pending, 0);
        drop((out, later, table));
        assert!(arena.release().is_ok());
    }
}

#[test]
fn a_loss_recorded_in_the_admission_behind_an_accepted_submit_stands_through_a_proven_stop() {
    for lost in [true, false] {
        let (arena, _log) = arena();
        let (mut table, control) = table(&arena, 47);
        control.set_quiesce(QuiesceMode::Reset);
        if lost {
            control.latch_gone_at_accept();
        }
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let token = table
            .submit_read(buffer, block(0))
            .map_err(|rejected| rejected.refusal)
            .expect("the driver accepts the read");
        let admission = if lost {
            Admission::Lost
        } else {
            Admission::Open
        };
        assert_eq!(
            (table.report().admission, table.recorded_loss()),
            (admission, lost),
            "premise: lost {lost}: the accepted submit's loss query relayed the loss its driver latched into the admission"
        );
        let queries = control.loss_queries();
        let mut out = Vec::with_capacity(4);
        let progress = table.quiesce(&mut out);
        assert!(
            matches!(
                (progress, out.as_slice()),
                (
                    QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
                    [Terminal::Quiesced { token: ended, .. }]
                ) if *ended == token
            ),
            "premise: lost {lost}: the driver proved its stop with the read outstanding: {progress:?} {out:?}"
        );
        assert_eq!(
            control.loss_queries() - queries,
            2 * usize::from(!lost),
            "premise: lost {lost}: the quiesce of a table that recorded its loss asks the driver nothing"
        );
        assert_eq!(
            (
                table.report().admission,
                table.recorded_loss(),
                table.lost()
            ),
            (Admission::Stopped, lost, lost),
            "lost {lost}: the stop keeps the loss the table recorded and records none of its own"
        );
        drop((out, table));
        assert!(arena.release().is_ok());
    }
}

/// After close and a drained quiesce, a delivered command's token is stale to cancel.
#[test]
fn cancel_after_a_closed_drain_is_stale() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 28);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let token = table.submit_read(buffer, block(0)).unwrap();
    table.close();
    control.post(token);
    let mut out = Vec::with_capacity(1);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::AllReturned)
    );
    assert_eq!(table.cancel(token), Err(Stale));
    drop((out, table));
    assert!(arena.release().is_ok());
}

/// When a driver declares reservation limits and uses the trait's default Report identity check, the check refuses every Report, so `reservation_report` withholds its entries as ownership evidence.
#[test]
fn a_driver_without_a_report_check_has_every_report_withheld() {
    struct Declares;
    // SAFETY: no method submits a command or touches memory; the test calls only the identity check.
    unsafe impl super::Disk for Declares {
        fn geometry(&self) -> super::DeviceGeometry {
            super::DeviceGeometry {
                capacity: 1 << 20,
                max_transfer: LEN,
                block_size: 4096,
                queue_depth: 4,
            }
        }
        fn reservation_limits(&self) -> Option<super::ReservationLimits> {
            Some(super::ReservationLimits::new(2, 2, 10, 10).unwrap())
        }
        unsafe fn submit_read(
            &mut self,
            _: CommandToken,
            _: DeviceRange,
            _: super::DmaRange,
        ) -> Result<(), SubmitRefusal> {
            unreachable!("the check never submits")
        }
        unsafe fn submit_write(
            &mut self,
            _: CommandToken,
            _: DeviceRange,
            _: super::DmaRange,
        ) -> Result<(), SubmitRefusal> {
            unreachable!("the check never submits")
        }
        fn pick_completions(&mut self, _: &mut super::CompletionSink<'_>) {}
        fn quiesce(&mut self) -> super::QuiesceStatus {
            super::QuiesceStatus::Pending
        }

        fn ring(&mut self) -> u32 {
            0
        }
    }
    super::loss_pairing::unlatched::<Declares>(&Declares);
    assert_eq!(
        super::Disk::check_reservation_report(&Declares, &[0; 64]),
        Err(super::ReportError::Unchecked)
    );
}

/// The command table's source text, for the tests of its documentation.
const TABLE_SOURCE: &str = include_str!("table.rs");

/// The lines of the table's module documentation, without their `//!` markers.
fn module_doc() -> String {
    TABLE_SOURCE
        .lines()
        .take_while(|line| line.starts_with("//!"))
        .map(|line| line.trim_start_matches("//!").trim())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The doc comment lines directly above the first line of the table's source that equals `item` after trimming.
fn doc_above(item: &str) -> String {
    let lines: Vec<&str> = TABLE_SOURCE.lines().map(str::trim).collect();
    let at = lines
        .iter()
        .position(|line| *line == item)
        .unwrap_or_else(|| panic!("the table's source holds no line {item:?}"));
    let first = lines[..at]
        .iter()
        .rposition(|line| !line.starts_with("///"))
        .map_or(0, |before| before + 1);
    lines[first..at].join("\n")
}

/// A completion that matches a timed-out Report frees its slot and counts as delivered, as it does for every accepted or detached command. The test requires the module documentation's exact-token sentence and fails on three literal phrases that except a timed-out Report from it: one that holds the slot until proven stop, one that counts matching late completions as stale, and one that names the exception.
#[test]
fn the_module_doc_excepts_no_timed_out_report_from_the_exact_token_rule() {
    let doc = module_doc();
    assert!(
        doc.contains("A completion changes state only for an accepted or detached command with the exact token"),
        "the module documentation states which completions change state"
    );
    for stale in [
        "A timed-out Report holds its slot and quarantined buffer until proven stop",
        "matching late completions count as stale",
        "except a timed-out Report",
    ] {
        assert!(
            !doc.contains(stale),
            "the module documentation says {stale:?}, and the table delivers a timed-out Report's late terminal and frees its slot"
        );
    }
}

/// A poll counts a completion that matches a timed-out Report as delivered. The test requires the documentation of `PollReport::stale` and of `TableReport::stale` to hold the words `Completions that matched no accepted`, and fails on one literal phrase for each field that adds a timed-out Report's completion to that counter.
#[test]
fn the_stale_counters_do_not_claim_a_timed_out_reports_completion() {
    for (item, stale) in [
        (
            "pub stale: usize,",
            "matching late completions of timed-out Reports",
        ),
        ("pub stale: u64,", "or matched a timed-out Report"),
    ] {
        let doc = doc_above(item);
        assert!(
            doc.contains("Completions that matched no accepted"),
            "the field {item:?} documents what it counts: {doc}"
        );
        assert!(
            !doc.contains(stale),
            "the documentation of {item:?} says {stale:?}, and a poll counts that completion as delivered"
        );
    }
}

#[test]
fn the_table_forwards_the_single_reach_statement_and_reads_none_from_a_stopped_driver() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 23);
    assert!(table.single_reach().is_none());
    let own = crate::failover::assignment_tests::record().pair();
    control.state_single_reach(own, crate::failover::records::Reach::Instance);
    assert_eq!(table.single_reach().map(|reach| reach.own()), Some(own));
    assert_eq!(control.statement_reads(), 2);
    table.admit_medium(&crate::storage::Fenced::assumed_for(own));
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let token = table.submit_read(buffer, block(0)).unwrap();
    control.set_quiesce(QuiesceMode::Reset);
    let mut out = Vec::with_capacity(1);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    assert!(matches!(out.pop(), Some(Terminal::Quiesced { token: t, .. }) if t == token));
    assert_eq!(table.report().admission, Admission::Stopped);
    assert!(table.single_reach().is_none());
    assert_eq!(
        control.statement_reads(),
        2,
        "a stopped table reads no statement from its driver"
    );
    drop((out, table));
    assert!(arena.release().is_ok());
}

#[test]
fn a_closed_or_lost_table_reads_no_single_reach_statement_from_its_driver() {
    let own = crate::failover::assignment_tests::record().pair();
    for (seed, admission) in [(24, Admission::Closed), (25, Admission::Lost)] {
        let (arena, _log) = arena();
        let (mut table, control) = table(&arena, seed);
        control.state_single_reach(own, crate::failover::records::Reach::Instance);
        assert_eq!(table.single_reach().map(|reach| reach.own()), Some(own));
        table.admit_medium(&crate::storage::Fenced::assumed_for(own));
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let buffer = if admission == Admission::Closed {
            table.close();
            buffer
        } else {
            control.refuse_next(SubmitRefusal {
                reason: RefusalReason::DeviceGone,
                code: None,
            });
            refused(table.submit_read(buffer, block(0))).0
        };
        assert_eq!(table.report().admission, admission);
        let before = control.statement_reads();
        assert!(
            table.single_reach().is_none(),
            "{admission:?}: a table that admits no submit forwards no statement"
        );
        assert_eq!(
            control.statement_reads(),
            before,
            "{admission:?}: the table reads no statement from its driver"
        );
        drop((buffer, table));
        assert!(arena.release().is_ok());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Relay {
    Submit,
    Pick,
    LatchedInPick,
    EmptyPick,
    ClosedPick,
}

#[test]
fn a_loss_the_driver_reports_behind_an_accepted_submit_or_a_pick_loses_an_open_table() {
    let rows = [
        (41, Relay::Submit, Admission::Lost, Admission::Lost),
        (42, Relay::Pick, Admission::Open, Admission::Lost),
        (46, Relay::LatchedInPick, Admission::Open, Admission::Lost),
        (43, Relay::EmptyPick, Admission::Open, Admission::Lost),
        (44, Relay::ClosedPick, Admission::Open, Admission::Closed),
    ];
    for (seed, site, at_submit, at_delivery) in rows {
        let (arena, _log) = arena();
        let (mut table, control) = table(&arena, seed);
        if site == Relay::Submit {
            control.latch_gone_at_accept();
        }
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let token = table
            .submit_read(buffer, block(0))
            .map_err(|rejected| rejected.refusal);
        let token = token.expect("the driver accepts the read");
        let report = table.report();
        assert_eq!(
            (report.admission, report.pending),
            (at_submit, 1),
            "{site:?}: the admission behind the accepted submit, and its record"
        );
        match site {
            Relay::Submit => {
                let calls = control.driver_calls();
                let next = arena.acquire(PoolKind::ReadResponse).unwrap();
                let (next, refusal) = refused(table.submit_read(next, block(1)));
                assert_eq!(refusal, Refusal::DeviceLost, "{site:?}");
                assert_eq!(control.driver_calls(), calls, "{site:?}: no driver call");
                drop(next);
            }
            Relay::Pick => control.set_gone(),
            Relay::LatchedInPick => control.latch_gone_at_pick(),
            Relay::EmptyPick => {
                control.set_gone();
                assert!(events(&mut table, 4).is_empty(), "{site:?}");
                assert_eq!(
                    table.report().admission,
                    Admission::Lost,
                    "{site:?}: a pick that returned nothing relays the loss"
                );
            }
            Relay::ClosedPick => {
                control.set_gone();
                table.close();
            }
        }
        control.tick(64);
        let out = events(&mut table, 4);
        assert!(
            matches!(out.as_slice(), [Terminal::Read { token: read, .. }] if *read == token),
            "{site:?}: the accepted command ends by its own terminal: {out:?}"
        );
        let report = table.report();
        assert_eq!(
            (report.admission, report.pending),
            (at_delivery, 0),
            "{site:?}: the admission behind the delivering pick"
        );
        assert!(
            table.recorded_loss(),
            "{site:?}: the loss is in the table's record when the delivering poll returns"
        );
        conserved(&table, &arena);
        drop((out, table));
        assert!(arena.release().is_ok());
    }
}

#[test]
fn a_closed_table_records_a_loss_its_quiesce_reads_with_no_room_for_a_pick() {
    for gone in [false, true] {
        let (arena, _log) = arena();
        let (mut table, control) = table(&arena, 45);
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        assert!(
            table.submit_read(buffer, block(0)).is_ok(),
            "the driver accepts the read"
        );
        table.close();
        if gone {
            control.set_gone();
        }
        assert!(!table.lost(), "gone {gone}: a closed table reads no loss");
        let mut full = Vec::with_capacity(0);
        let progress = table.quiesce(&mut full);
        assert!(
            matches!(progress, QuiesceProgress::Draining { outstanding: 1 }),
            "premise: gone {gone}: the quiesce picked nothing: {progress:?}"
        );
        assert_eq!(
            (table.lost(), table.report().admission),
            (gone, Admission::Closed),
            "gone {gone}: the loss read ahead of the stop request, apart from the admission"
        );
        stop(&mut table, &control);
        drop((full, table));
        assert!(arena.release().is_ok());
    }
}

/// If the loss query unwinds after the driver accepts a submit or after a pick, the call propagates the unwind with the loss recorded. The accepted command keeps its record, and the output retains the completions the pick pushed.
#[test]
fn a_loss_query_that_unwinds_behind_an_accepted_submit_or_a_pick_records_the_loss_keeps_custody_and_unwinds_to_the_caller()
 {
    for site in [Relay::Submit, Relay::Pick, Relay::EmptyPick] {
        let (arena, _log) = arena();
        let (mut table, control) = table(&arena, 46);
        if site == Relay::Submit {
            control.unwind_next(Some(Unwind::LossQuery));
        }
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let submitted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            table
                .submit_read(buffer, block(0))
                .map_err(|rejected| rejected.refusal)
        }));
        let submit_lost = site == Relay::Submit;
        assert_eq!(
            submitted.is_err(),
            submit_lost,
            "{site:?}: the submit unwinds where the loss query behind the driver's accept does"
        );
        let token = submitted
            .ok()
            .map(|token| token.expect("the driver accepts the read"));
        let at_submit = if submit_lost {
            Admission::Lost
        } else {
            Admission::Open
        };
        let report = table.report();
        assert_eq!(
            (report.admission, report.pending, table.recorded_loss()),
            (at_submit, 1, submit_lost),
            "{site:?}: the admission behind the accepted submit, its record and the recorded loss"
        );
        if submit_lost {
            let calls = control.driver_calls();
            let next = arena.acquire(PoolKind::ReadResponse).unwrap();
            let (next, refusal) = refused(table.submit_read(next, block(1)));
            assert_eq!(refusal, Refusal::DeviceLost, "{site:?}");
            assert_eq!(control.driver_calls(), calls, "{site:?}: no driver call");
            drop(next);
        }
        let mut out = Vec::with_capacity(4);
        if site == Relay::EmptyPick {
            control.unwind_next(Some(Unwind::LossQuery));
            let picked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                table.poll(&mut out);
            }));
            assert!(
                picked.is_err() && out.is_empty(),
                "{site:?}: the empty poll unwinds where its loss query does: {out:?}"
            );
            assert!(
                table.recorded_loss() && table.report().admission == Admission::Lost,
                "{site:?}: the unwound query is recorded as a loss"
            );
        }
        control.tick(64);
        if site == Relay::Pick {
            control.unwind_next(Some(Unwind::LossQuery));
        }
        let queries = control.loss_queries();
        let picked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            table.poll(&mut out);
        }));
        assert_eq!(
            (picked.is_err(), control.loss_queries() - queries),
            (site == Relay::Pick, usize::from(site == Relay::Pick)),
            "{site:?}: the delivering poll unwinds where its loss query does, and a table that recorded its loss asks nothing"
        );
        assert!(
            matches!(out.as_slice(), [Terminal::Read { token: read, .. }] if token.is_none_or(|token| *read == token)),
            "{site:?}: the accepted command ends by its own terminal, once, in the poll whose query unwound: {out:?}"
        );
        assert!(
            events(&mut table, 4).is_empty(),
            "{site:?}: no second terminal"
        );
        let report = table.report();
        assert_eq!(
            (report.admission, report.pending, table.recorded_loss()),
            (Admission::Lost, 0, true),
            "{site:?}: the admission behind the delivering pick"
        );
        conserved(&table, &arena);
        let mut rest = Vec::with_capacity(4);
        let progress = table.quiesce(&mut rest);
        assert_eq!(
            progress,
            QuiesceProgress::Quiesced(Quiesced::AllReturned),
            "{site:?}: every command returned"
        );
        drop((out, rest, table));
        assert!(arena.release().is_ok());
    }
}

/// If `table.lost()` unwinds, admission remains open, one read remains pending, and the next `table.lost()` returns `false`. If a quiesce's loss query unwinds, the quiesce records the loss and propagates the unwind. The next quiesce requests the stop.
#[test]
fn a_loss_query_that_unwinds_in_a_quiesce_records_the_loss_and_unwinds_and_the_plain_query_stores_nothing()
 {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 47);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    assert!(
        table.submit_read(buffer, block(0)).is_ok(),
        "the driver accepts the read"
    );
    control.unwind_next(Some(Unwind::LossQuery));
    let asked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| table.lost()));
    assert!(asked.is_err(), "the plain query unwinds into its caller");
    let report = table.report();
    assert_eq!(
        (report.admission, report.pending, table.lost()),
        (Admission::Open, 1, false),
        "the unwound plain query stored nothing"
    );
    table.close();
    control.unwind_next(Some(Unwind::LossQuery));
    let mut full = Vec::with_capacity(0);
    let progress =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| table.quiesce(&mut full)));
    assert!(
        progress.is_err(),
        "the quiesce unwinds where its loss query does: {progress:?}"
    );
    assert_eq!(
        (
            table.recorded_loss(),
            table.report().admission,
            table.report().pending
        ),
        (true, Admission::Closed, 1),
        "the unwound query is recorded as a loss, apart from the closed admission, with the command in its record"
    );
    let queries = control.loss_queries();
    let progress = table.quiesce(&mut full);
    assert!(
        matches!(progress, QuiesceProgress::Draining { outstanding: 1 }),
        "the next quiesce requests the stop: {progress:?}"
    );
    assert_eq!(
        control.loss_queries(),
        queries,
        "a table that recorded its loss asks the driver for no loss in its quiesce"
    );
    stop(&mut table, &control);
    drop((full, table));
    assert!(arena.release().is_ok());
}

/// The table asks its driver for a device loss once behind each pick and once behind each accepted submit, and the record those queries fill answers with no driver call.
#[test]
fn a_poll_and_an_accepted_submit_each_query_the_driver_s_loss_once_and_the_record_queries_nothing()
{
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 48);
    assert_eq!(control.loss_queries(), 0, "construction queries nothing");
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let token = table
        .submit_read(buffer, block(0))
        .map_err(|rejected| rejected.refusal);
    let token = token.expect("the driver accepts the read");
    assert_eq!(control.loss_queries(), 1, "an accepted submit queries once");
    let past = DeviceRange::new(1 << 40, LEN).unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let (buffer, refusal) = refused(table.submit_read(buffer, past));
    assert_eq!(refusal, Refusal::OutOfCapacity);
    control.refuse_next(SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    });
    let (buffer, refusal) = refused(table.submit_read(buffer, block(1)));
    assert!(matches!(refusal, Refusal::Device(_)), "{refusal:?}");
    drop(buffer);
    assert_eq!(
        control.loss_queries(),
        1,
        "a submit the table or the driver refuses queries nothing"
    );
    assert!(events(&mut table, 4).is_empty(), "nothing completed");
    assert_eq!(control.loss_queries(), 2, "an empty poll queries once");
    control.tick(64);
    let out = events(&mut table, 4);
    assert!(
        matches!(out.as_slice(), [Terminal::Read { token: read, .. }] if *read == token),
        "the read's terminal: {out:?}"
    );
    drop(out);
    assert_eq!(control.loss_queries(), 3, "a delivering poll queries once");
    assert!(events(&mut table, 0).is_empty());
    assert_eq!(
        control.loss_queries(),
        3,
        "a poll with no room picks nothing and queries nothing"
    );
    assert!(!table.recorded_loss(), "no query reported a loss");
    assert_eq!(control.loss_queries(), 3, "the record queries nothing");
    assert!(!table.lost(), "the device is present");
    assert_eq!(
        control.loss_queries(),
        4,
        "premise: an open table's plain query reaches the driver"
    );

    control.latch_gone_at_accept();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let held = table
        .submit_read(buffer, block(2))
        .map_err(|rejected| rejected.refusal);
    let held = held.expect("the driver accepts the read and latches its loss");
    assert_eq!(
        (control.loss_queries(), table.recorded_loss()),
        (5, true),
        "the accepted submit's one query recorded the loss its driver latched"
    );
    assert_eq!(
        (table.report().admission, control.loss_queries()),
        (Admission::Lost, 5),
        "the record queries nothing"
    );
    control.tick(64);
    let out = events(&mut table, 4);
    assert!(
        matches!(out.as_slice(), [Terminal::Read { token: read, .. }] if *read == held),
        "the accepted command ends by its own terminal: {out:?}"
    );
    assert_eq!(
        control.loss_queries(),
        5,
        "the delivering poll of a table that recorded its loss queries nothing"
    );
    drop(out);
    assert!(
        events(&mut table, 4).is_empty(),
        "nothing is left to deliver"
    );
    assert!(table.lost(), "the plain query answers from the record");
    assert_eq!(
        control.loss_queries(),
        5,
        "an empty poll and the plain query of a table that recorded its loss query nothing"
    );
    conserved(&table, &arena);
    drop(table);
    assert!(arena.release().is_ok());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picked {
    Pick { limit: usize, raw: usize },
    Drained(bool),
}

thread_local! {
    static PICKED: std::cell::RefCell<Vec<Picked>> = const { std::cell::RefCell::new(Vec::new()) };
    static WORD: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    static LISTS: std::cell::RefCell<Vec<Vec<super::DmaRange>>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct Recording(SimDisk);

// SAFETY: `Recording` forwards every submit to the simulated device with the caller's arguments unchanged, so the device's contract holds.
unsafe impl super::Disk for Recording {
    fn geometry(&self) -> super::DeviceGeometry {
        self.0.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: super::DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller satisfies `submit_read`'s preconditions for the unchanged arguments.
        unsafe { self.0.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: super::DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller satisfies `submit_write`'s preconditions for the unchanged arguments.
        unsafe { self.0.submit_write(token, device, memory) }
    }

    fn pick_completions(&mut self, sink: &mut super::CompletionSink<'_>) {
        let limit = sink.remaining();
        self.0.pick_completions(sink);
        let raw = limit - sink.remaining();
        PICKED.with_borrow_mut(|picked| picked.push(Picked::Pick { limit, raw }));
    }

    unsafe fn submit_write_list(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        pieces: &[super::DmaRange],
    ) -> Result<(), SubmitRefusal> {
        LISTS.with_borrow_mut(|lists| lists.push(pieces.to_vec()));
        // SAFETY: the caller satisfies `submit_write_list`'s preconditions for the unchanged arguments.
        unsafe { self.0.submit_write_list(token, device, pieces) }
    }

    fn drained(&self) -> bool {
        let word = WORD.get().unwrap_or_else(|| self.0.drained());
        PICKED.with_borrow_mut(|picked| picked.push(Picked::Drained(word)));
        word
    }

    fn quiesce(&mut self) -> super::QuiesceStatus {
        self.0.quiesce()
    }

    fn lost(&self) -> bool {
        self.0.lost()
    }

    fn loss_word(&self) -> Option<super::LossWord> {
        self.0.loss_word()
    }

    fn ring(&mut self) -> u32 {
        super::Disk::ring(&mut self.0)
    }
}

struct Silent(SimDisk);

// SAFETY: `Silent` forwards every submit to the simulated device with the caller's arguments unchanged, so the device's contract holds.
unsafe impl super::Disk for Silent {
    fn geometry(&self) -> super::DeviceGeometry {
        self.0.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: super::DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller satisfies `submit_read`'s preconditions for the unchanged arguments.
        unsafe { self.0.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: super::DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller satisfies `submit_write`'s preconditions for the unchanged arguments.
        unsafe { self.0.submit_write(token, device, memory) }
    }

    fn pick_completions(&mut self, sink: &mut super::CompletionSink<'_>) {
        self.0.pick_completions(sink);
    }

    fn quiesce(&mut self) -> super::QuiesceStatus {
        self.0.quiesce()
    }

    fn lost(&self) -> bool {
        self.0.lost()
    }

    fn loss_word(&self) -> Option<super::LossWord> {
        self.0.loss_word()
    }

    fn ring(&mut self) -> u32 {
        super::Disk::ring(&mut self.0)
    }
}

#[test]
fn the_recording_wrapper_forwards_its_simulated_device_s_loss_and_word() {
    use super::loss_pairing::{Subject, reports};
    reports::<Recording>(|| {
        let (disk, control) = sim(config(37));
        Subject::simulated(Recording(disk), control)
    });
}

#[test]
fn the_silent_wrapper_forwards_its_simulated_device_s_loss_and_word() {
    use super::loss_pairing::{Subject, reports};
    reports::<Silent>(|| {
        let (disk, control) = sim(config(37));
        Subject::simulated(Silent(disk), control)
    });
}

#[test]
fn a_driver_that_defines_no_drained_reads_false_behind_a_pick_its_device_drained() {
    use super::Disk;
    let (arena, _log) = arena();
    let (disk, _control) = sim(config(33));
    let mut silent = Silent(disk);
    let mut picked = Vec::with_capacity(4);
    silent.pick_completions(&mut super::CompletionSink::new(&mut picked, 4));
    assert!(
        picked.is_empty() && silent.0.drained(),
        "premise: the simulated device's empty pick reads true"
    );
    assert!(
        !silent.drained(),
        "the trait's default reads false behind that pick"
    );
    let mut table = CommandTable::new(silent, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let mut out = Vec::with_capacity(4);
    assert_eq!(
        table.poll(&mut out),
        PollReport {
            delivered: 0,
            stale: 0,
            limit: 4,
            drained: false,
        },
        "the table reports the default behind an empty pick with room"
    );
    drop((out, table));
    assert!(arena.release().is_ok());
}

fn reported<'a>(
    table: &mut CommandTable<'a, Recording>,
    out: &mut Vec<Terminal<'a>>,
) -> (PollReport, Vec<Picked>) {
    PICKED.with_borrow_mut(Vec::clear);
    let report = table.poll(out);
    (report, PICKED.with_borrow_mut(std::mem::take))
}

/// For one pick, `CommandTable::poll` reports the sink's initial `remaining()` as `limit`, `delivered + stale` equals the number of completions pushed, and `drained` matches the driver's next `drained()` result.
#[test]
fn the_poll_report_carries_the_recorded_pick_and_its_word() {
    let (arena, _log) = arena();
    let (disk, control) = sim(config(31));
    let mut table = CommandTable::new(
        Recording(disk),
        &arena,
        4,
        &mut EngineBudget::new(usize::MAX),
    )
    .map_err(|(error, _)| error)
    .unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let first = table.submit_read(buffer, block(0)).unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let second = table.submit_read(buffer, block(1)).unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let third = table.submit_read(buffer, block(2)).unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let fourth = table.submit_read(buffer, block(3)).unwrap();
    let mut tokens = Vec::new();
    for (word, room, posted, injected, (delivered, stale, picked_limit, picked_word)) in [
        (Some(false), 4, 0, false, (0, 0, 4, false)),
        (Some(true), 4, 0, false, (0, 0, 4, true)),
        (Some(false), 4, 1, false, (1, 0, 4, false)),
        (Some(true), 4, 0, true, (0, 1, 4, true)),
        (Some(false), 4, 0, true, (0, 1, 4, false)),
        (Some(true), 1, 1, false, (1, 0, 1, true)),
        (None, 1, 2, false, (1, 0, 1, false)),
        (None, 8, 0, false, (1, 0, 4, true)),
    ] {
        let mut out = Vec::with_capacity(room);
        WORD.set(word);
        control.tick(posted);
        if injected {
            control.inject(
                Completion {
                    token: CommandToken::from_raw(2 << 16 | 3),
                    status: DeviceStatus::Kernel(LEN as i32),
                },
                Injection::Foreign,
            );
        }
        let (report, picked) = reported(&mut table, &mut out);
        let [Picked::Pick { limit, raw }, Picked::Drained(said)] = picked[..] else {
            panic!(
                "{word:?}: the poll makes one pick and reads its word once behind it: {picked:?}"
            );
        };
        assert_eq!(
            report,
            PollReport {
                delivered,
                stale,
                limit,
                drained: said,
            },
            "{word:?}, room {room}, {delivered} delivered, {stale} stale: the report copies the recorded pick and its word"
        );
        assert_eq!(
            (limit, raw, said),
            (picked_limit, delivered + stale, picked_word),
            "{word:?}, room {room}: premise: the pick's limit, its raw count and the word"
        );
        tokens.extend(out.iter().map(Terminal::token));
    }
    tokens.sort_by_key(|token| token.raw());
    assert_eq!(
        tokens,
        vec![first, second, third, fourth],
        "premise: the third, sixth, seventh and eighth polls delivered the four reads, each once"
    );
    let mut out = Vec::with_capacity(4);
    WORD.set(Some(true));
    let mut none = Vec::with_capacity(0);
    assert_eq!(
        reported(&mut table, &mut none),
        (
            PollReport {
                delivered: 0,
                stale: 0,
                limit: 0,
                drained: false,
            },
            Vec::new()
        ),
        "a poll with no room skips the pick and reads drained false whatever the driver would say"
    );
    drop(none);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    table.submit_read(buffer, block(4)).unwrap();
    control.set_quiesce(QuiesceMode::Reset);
    let stopped = (0..8).any(|_| {
        let progress = table.quiesce(&mut out);
        out.clear();
        progress == QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    });
    assert!(stopped, "premise: the reset proves the stop");
    out.clear();
    assert_eq!(
        reported(&mut table, &mut out),
        (
            PollReport {
                delivered: 0,
                stale: 0,
                limit: 0,
                drained: false,
            },
            Vec::new()
        ),
        "a stopped table skips the pick and reads drained false whatever the driver would say"
    );
    WORD.set(None);
    drop((out, table));
    assert!(arena.release().is_ok());
}

fn lent(
    arena: &BufferArena<TestPlatform>,
    fill: u8,
    units: usize,
) -> (Buffer<'_>, super::NicHold<'_>) {
    let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    buffer.bytes_mut().fill(fill);
    let hold = buffer.source(4096..4096 + units * 4096).unwrap();
    let hold = hold.hold().unwrap();
    (buffer, hold)
}

fn run_of<'a, D: super::Disk>(
    table: &CommandTable<'a, D>,
    holds: impl IntoIterator<Item = super::NicHold<'a>>,
) -> super::ListRun<'a> {
    let mut run = super::ListRun::with_capacity(super::LIST_HOLDS);
    for hold in holds {
        let listed = table.list(&mut run, hold).map_err(|(_, refusal)| refusal);
        assert_eq!(listed, Ok(()), "the table lists the reference");
    }
    run
}

#[test]
fn a_write_list_lands_in_piece_order_and_returns_its_references_at_the_terminal() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 31);
    let (first, a) = lent(&arena, 0xA1, 1);
    let (second, b) = lent(&arena, 0xB2, 1);
    let mut lead = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    for (unit, bytes) in lead.bytes_mut().chunks_mut(4096).enumerate() {
        bytes.fill(0xC0 + unit as u8);
    }
    let mut holds = run_of(&table, [a, b]);
    let token = table
        .submit_write_list(lead, 4096, &mut holds, 8192..12288, block(2))
        .unwrap();
    assert!(holds.is_empty(), "the command took the references over");
    assert_eq!(table.cancel(token), Err(Stale));
    conserved(&table, &arena);
    control.tick(1);
    assert!(
        first.device_held() && second.device_held(),
        "the references stand until the terminal is delivered"
    );
    let events = events(&mut table, 2);
    assert!(matches!(events[..], [Terminal::Written { token: t, .. }] if t == token));
    assert!(!first.device_held() && !second.device_held());
    let expected: Vec<u8> = [0xC0, 0xA1, 0xB2, 0xC2]
        .iter()
        .flat_map(|&byte| [byte; 4096])
        .collect();
    assert!(
        control.device(2 * LEN as usize, LEN as usize) == expected,
        "the buffer's head, the references in their order, then the buffer's tail"
    );
    let (third, c) = lent(&arena, 0xD4, 2);
    let (fourth, d) = lent(&arena, 0xE5, 2);
    let anchor = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    for hold in [c, d] {
        assert!(table.list(&mut holds, hold).is_ok());
    }
    let token = table
        .submit_write_list(anchor, 0, &mut holds, 0..0, block(3))
        .unwrap();
    control.tick(1);
    let listed = self::events(&mut table, 2);
    assert!(matches!(listed[..], [Terminal::Written { token: t, .. }] if t == token));
    let expected: Vec<u8> = [0xD4, 0xD4, 0xE5, 0xE5]
        .iter()
        .flat_map(|&byte| [byte; 4096])
        .collect();
    assert!(
        control.device(3 * LEN as usize, LEN as usize) == expected,
        "a list whose buffer carries none of the command's bytes"
    );
    let (fifth, e) = lent(&arena, 0xF6, 1);
    let mut ending = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    ending.bytes_mut().fill(0x17);
    assert!(table.list(&mut holds, e).is_ok());
    let two = DeviceRange::new(4 * u64::from(LEN), 2 * 4096).unwrap();
    let token = table
        .submit_write_list(ending, 0, &mut holds, LEN - 4096..LEN, two)
        .unwrap();
    control.tick(1);
    let ended = self::events(&mut table, 2);
    assert!(matches!(ended[..], [Terminal::Written { token: t, .. }] if t == token));
    let expected: Vec<u8> = [0xF6, 0x17].iter().flat_map(|&byte| [byte; 4096]).collect();
    assert!(
        control.device(4 * LEN as usize, 2 * 4096) == expected && !fifth.device_held(),
        "a list whose tail is the buffer's last unit"
    );
    conserved(&table, &arena);
    drop((events, listed, ended, first, second, third, fourth, fifth));
    drop((holds, table));
    assert!(arena.release().is_ok());
}

#[test]
fn a_write_list_whose_drive_never_answers_keeps_its_references_until_the_proven_stop() {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 32);
    let (packet, hold) = lent(&arena, 0x5A, 3);
    let lead = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let mut holds = run_of(&table, [hold]);
    let token = table
        .submit_write_list(lead, 4096, &mut holds, 0..0, block(1))
        .unwrap();
    control.fault(token, Fault::DropCompletion);
    control.tick(1);
    let mut out = Vec::with_capacity(4);
    for _ in 0..4 {
        assert_eq!(table.poll(&mut out).delivered, 0);
        assert_eq!(
            table.quiesce(&mut out),
            QuiesceProgress::Draining { outstanding: 1 }
        );
    }
    let free = arena.report(PoolKind::ReadResponse).free;
    drop(packet);
    let report = arena.report(PoolKind::ReadResponse);
    assert_eq!(
        (report.free, report.nic_held),
        (free, 1),
        "the buffer whose handle dropped stays off the free stack while the drive holds its reference"
    );
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    assert!(matches!(out.pop(), Some(Terminal::Quiesced { token: t, .. }) if t == token));
    let report = arena.report(PoolKind::ReadResponse);
    assert_eq!((report.free, report.nic_held), (free + 1, 0));
    drop((out, holds, table));
    assert!(arena.release().is_ok());
}

#[test]
fn a_refused_write_list_returns_its_buffer_and_leaves_every_reference_with_the_caller() {
    let (arena, _log) = arena();
    let (other, _other_log) = self::arena();
    let (mut table, control) = table(&arena, 33);
    let two = DeviceRange::new(0, 2 * 4096).unwrap();
    let wide = DeviceRange::new(0, 33 * 4096).unwrap();
    let (unit, write) = (4096..8192, PoolKind::ReceiveWrite);
    let rows = [
        (
            "lengths that sum to another length than the device range's",
            unit.clone(),
            1,
            write,
            (4096, 0..0),
            block(0),
            Refusal::Unaligned,
        ),
        (
            "a device range above the largest transfer",
            unit.clone(),
            1,
            write,
            (4096, 0..0),
            wide,
            Refusal::TooLong,
        ),
        (
            "identities that overlap the buffer's head",
            unit.clone(),
            1,
            PoolKind::Maintenance,
            (4096, 0..0),
            two,
            Refusal::SpanTooLong,
        ),
        (
            "identities that overlap the buffer's tail",
            unit.clone(),
            1,
            write,
            (4096, 4096..8192),
            DeviceRange::new(0, 3 * 4096).unwrap(),
            Refusal::SpanTooLong,
        ),
        (
            "a tail that starts inside the head",
            unit.clone(),
            1,
            write,
            (8192, 4096..8192),
            block(0),
            Refusal::SpanTooLong,
        ),
        (
            "a tail off a unit of the buffer",
            unit,
            1,
            write,
            (0, 100..4196),
            two,
            Refusal::Unaligned,
        ),
    ];
    for (name, range, count, kind, (head, tail), device, expected) in rows {
        let packet = arena.acquire(PoolKind::ReadResponse).unwrap();
        let holds = (0..count).map(|_| packet.source(range.clone()).unwrap().hold().unwrap());
        let mut holds = run_of(&table, holds);
        let lead = arena.acquire(kind).unwrap();
        let calls = control.driver_calls();
        let (lead, refusal) =
            refused(table.submit_write_list(lead, head, &mut holds, tail, device));
        assert_eq!(refusal, expected, "{name}");
        assert_eq!(
            (holds.len(), control.driver_calls(), table.report().pending),
            (count, calls, 0),
            "{name}: the references stay with the caller and the driver sees no command"
        );
        assert!(packet.device_held(), "{name}");
        drop((holds, lead));
        assert!(!packet.device_held(), "{name}");
    }
    let (mut elsewhere, there_control) = self::table(&other, 34);
    let foreign = other.acquire(PoolKind::ReadResponse).unwrap();
    let mut holds = run_of(
        &elsewhere,
        [foreign.source(4096..8192).unwrap().hold().unwrap()],
    );
    let lead = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let (lead, refusal) = refused(table.submit_write_list(lead, 4096, &mut holds, 0..0, two));
    assert_eq!(
        (refusal, holds.len()),
        (Refusal::ForeignArena, 1),
        "a run that another table's pools checked"
    );
    let lead_there = other.acquire(PoolKind::ReceiveWrite).unwrap();
    let there = elsewhere
        .submit_write_list(lead_there, 4096, &mut holds, 0..0, two)
        .is_ok();
    assert!(
        there && holds.is_empty(),
        "the table that checked the run takes it"
    );
    drop(holds);
    let scripted = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: Some(-3),
    };
    let packet = arena.acquire(PoolKind::ReadResponse).unwrap();
    let mut holds = run_of(&table, [packet.source(4096..8192).unwrap().hold().unwrap()]);
    control.refuse_next(scripted);
    let (lead, refusal) = refused(table.submit_write_list(lead, 4096, &mut holds, 0..0, two));
    assert_eq!(
        (refusal, holds.len(), table.report().pending),
        (Refusal::Device(scripted), 1, 0),
        "a driver's refusal leaves the reference with the caller"
    );
    let token = table
        .submit_write_list(lead, 4096, &mut holds, 0..0, two)
        .unwrap();
    control.tick(1);
    let events = events(&mut table, 2);
    assert!(matches!(events[..], [Terminal::Written { token: t, .. }] if t == token));
    assert!(!packet.device_held());
    there_control.tick(1);
    let ended = self::events(&mut elsewhere, 2);
    assert!(matches!(ended[..], [Terminal::Written { .. }]));
    assert!(!foreign.device_held());
    drop((events, ended, packet, foreign, holds));
    drop((table, elsewhere));
    assert!(arena.release().is_ok());
    assert!(other.release().is_ok());
}

#[test]
fn a_reference_that_fails_its_own_check_is_refused_at_its_listing_and_leaves_the_run_as_it_was() {
    let (arena, _log) = arena();
    let (other, _other_log) = self::arena();
    let (mut table, control) = table(&arena, 35);
    let (elsewhere, _) = self::table(&other, 36);
    let mut run = super::ListRun::with_capacity(super::LIST_HOLDS);
    let (first, a) = lent(&arena, 0xA1, 1);
    assert!(table.list(&mut run, a).is_ok());
    let packet = arena.acquire(PoolKind::ReadResponse).unwrap();
    let foreign = other.acquire(PoolKind::ReadResponse).unwrap();
    let rows = [
        (
            "off a unit of its buffer",
            &packet,
            100..4196,
            Refusal::Unaligned,
        ),
        ("half a unit long", &packet, 4096..6144, Refusal::Unaligned),
        (
            "of another arena",
            &foreign,
            4096..8192,
            Refusal::ForeignArena,
        ),
        (
            "past the largest transfer",
            &packet,
            0..LEN as usize,
            Refusal::TooLong,
        ),
    ];
    for (name, from, range, expected) in rows {
        let hold = from.source(range).unwrap().hold().unwrap();
        let (hold, refusal) = table.list(&mut run, hold).unwrap_err();
        assert_eq!((refusal, run.len()), (expected, 1), "a reference {name}");
        assert!(
            from.device_held(),
            "{name}: the refusal hands the reference back"
        );
        drop(hold);
        assert!(!from.device_held(), "{name}");
    }
    let hold = packet.source(4096..8192).unwrap().hold().unwrap();
    let (hold, refusal) = elsewhere.list(&mut run, hold).unwrap_err();
    assert_eq!(
        (refusal, run.len()),
        (Refusal::ForeignArena, 1),
        "a second table refuses to add to a run the first one checked"
    );
    drop(hold);
    let mut short = super::ListRun::with_capacity(1);
    let (second, b) = lent(&arena, 0xB2, 1);
    let (third, c) = lent(&arena, 0xC3, 1);
    assert!(table.list(&mut short, b).is_ok());
    let (c, refusal) = table.list(&mut short, c).unwrap_err();
    assert_eq!(
        (refusal, short.len()),
        (Refusal::TooLong, 1),
        "a run that holds its capacity"
    );
    assert!(table.list(&mut run, c).is_ok());
    let mut lead = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    lead.bytes_mut().fill(0x17);
    let three = DeviceRange::new(0, 3 * 4096).unwrap();
    let token = table
        .submit_write_list(lead, 4096, &mut run, 0..0, three)
        .unwrap();
    control.tick(1);
    let events = events(&mut table, 2);
    assert!(matches!(events[..], [Terminal::Written { token: t, .. }] if t == token));
    let expected: Vec<u8> = [0x17, 0xA1, 0xC3]
        .iter()
        .flat_map(|&byte| [byte; 4096])
        .collect();
    assert!(
        control.device(0, 3 * 4096) == expected,
        "the run holds the references it took, in their order"
    );
    assert!(!first.device_held() && !third.device_held() && second.device_held());
    drop(short);
    assert!(
        !second.device_held(),
        "a dropped run returns its references"
    );
    drop((events, run, first, second, third, packet, foreign));
    drop((table, elsewhere));
    assert!(arena.release().is_ok());
    assert!(other.release().is_ok());
}

#[test]
fn one_listing_holds_each_reference_to_its_own_check_at_its_first_a_middle_and_its_last_place() {
    let (arena, _log) = arena();
    let (other, _other_log) = self::arena();
    let (mut table, control) = table(&arena, 37);
    let (elsewhere, _) = self::table(&other, 38);
    let packet = arena.acquire(PoolKind::ReadResponse).unwrap();
    let foreign = other.acquire(PoolKind::ReadResponse).unwrap();
    let mut run = super::ListRun::with_capacity(super::LIST_HOLDS);
    let mut listing = table.listing(&mut run);
    let mut packets = Vec::new();
    for place in 0..3u8 {
        let rows = [
            (
                "off a unit of its buffer",
                &packet,
                100..4196,
                Refusal::Unaligned,
            ),
            ("half a unit long", &packet, 4096..6144, Refusal::Unaligned),
            (
                "of another arena",
                &foreign,
                4096..8192,
                Refusal::ForeignArena,
            ),
            (
                "past the largest transfer",
                &packet,
                0..LEN as usize,
                Refusal::TooLong,
            ),
        ];
        // An empty run takes a reference as long as the largest transfer, so that row starts at the second place.
        let rows = &rows[..rows.len() - usize::from(place == 0)];
        for (name, from, range, expected) in rows {
            let hold = from.source(range.clone()).unwrap().hold().unwrap();
            let (hold, refusal) = listing.list(hold).unwrap_err();
            assert_eq!(refusal, *expected, "a reference {name} at place {place}");
            drop(hold);
            assert!(
                !from.device_held(),
                "{name} at place {place}: the refusal hands the reference back"
            );
        }
        let (buffer, hold) = lent(&arena, 0xA0 + place, 1);
        assert!(listing.list(hold).is_ok(), "place {place}");
        packets.push(buffer);
    }
    assert_eq!(run.len(), 3, "each refusal left the run as it was");
    let mut second = elsewhere.listing(&mut run);
    for place in 3..5 {
        let hold = packet.source(4096..8192).unwrap().hold().unwrap();
        let (hold, refusal) = second.list(hold).unwrap_err();
        assert_eq!(
            refusal,
            Refusal::ForeignArena,
            "place {place}: a second table's listing adds nothing to a run the first one checked"
        );
        drop(hold);
    }
    assert_eq!(run.len(), 3);
    let mut lead = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    lead.bytes_mut().fill(0x17);
    let four = DeviceRange::new(0, 4 * 4096).unwrap();
    let token = table
        .submit_write_list(lead, 4096, &mut run, 0..0, four)
        .unwrap();
    control.tick(1);
    let events = events(&mut table, 2);
    assert!(matches!(events[..], [Terminal::Written { token: t, .. }] if t == token));
    let expected: Vec<u8> = [0x17, 0xA0, 0xA1, 0xA2]
        .iter()
        .flat_map(|&byte| [byte; 4096])
        .collect();
    assert!(
        control.device(0, 4 * 4096) == expected,
        "the run holds the references the listing took, in their order"
    );
    drop((events, run, packets, packet, foreign));
    drop((table, elsewhere));
    assert!(arena.release().is_ok());
    assert!(other.release().is_ok());
}

/// `lists_of` models `len` payload bytes in 8,192-byte chunks and [`LEN`]-byte commands. It models the first fragment as copied and later whole units as references. Each tuple gives the command index, buffer head length in bytes, reference count, and buffer tail range.
fn lists_of(len: usize) -> Vec<(u64, u32, usize, Range<u32>)> {
    let chunk = 8192;
    let header = crate::storage::record::header_bytes(len as u64, chunk as u64) as usize;
    let extent = (header + len).next_multiple_of(4096);
    let mut lists = Vec::new();
    for command in 0..extent.div_ceil(LEN as usize) {
        let (start, end) = (
            command * LEN as usize,
            ((command + 1) * LEN as usize).min(extent),
        );
        let whole = |at: usize| at >= chunk && at + chunk <= header + len;
        let Some(head) = (start..end).step_by(chunk).find(|&at| whole(at)) else {
            continue;
        };
        let count = (head..end)
            .step_by(chunk)
            .take_while(|&at| whole(at))
            .count();
        let behind = head + count * chunk;
        let tail = if behind < end {
            (behind - start) as u32..(end - start) as u32
        } else {
            0..0
        };
        lists.push((command as u64, (head - start) as u32, count, tail));
    }
    lists
}

fn built_in_one_pass(
    lead: &Buffer<'_>,
    head: u32,
    holds: &[super::NicHold<'_>],
    tail: &Range<u32>,
) -> (Vec<super::DmaRange>, Vec<u8>) {
    let whole = lead.range(4096).unwrap();
    let own = |at: u32, len: u32| {
        let addr = std::ptr::NonNull::new(whole.addr().as_ptr().wrapping_add(at as usize));
        super::DmaRange::new(addr.unwrap(), whole.offset() + at as usize, len)
    };
    let first = (head > 0).then(|| own(0, head));
    let last = (!tail.is_empty()).then(|| own(tail.start, tail.end - tail.start));
    let lent = holds.iter().map(super::NicHold::memory);
    let pieces = first.into_iter().chain(lent).chain(last).collect();
    let mut identities = Vec::new();
    for hold in holds {
        let (kind, index, incarnation) = hold.identity();
        identities.extend(incarnation.to_le_bytes());
        identities.extend(index.to_le_bytes());
        identities.extend((kind.index() as u32).to_le_bytes());
    }
    (pieces, identities)
}

#[test]
fn a_list_built_as_its_references_arrive_hands_the_drive_the_entries_of_one_pass_at_the_submit() {
    let (arena, _log) = arena();
    let (disk, control) = sim(config(37));
    let budget = &mut EngineBudget::new(usize::MAX);
    let mut table = CommandTable::new(Recording(disk), &arena, 4, budget)
        .map_err(|(error, _)| error)
        .unwrap();
    let sizes = [8_192, 15_743, 241_011, 8_076, 32_640];
    let lists = sizes.map(lists_of);
    assert_eq!(
        lists.each_ref().map(Vec::len),
        [0, 0, 15, 0, 2],
        "premise: the lists of the workload's four sizes and of a record that ends at a command's end"
    );
    assert_eq!(
        (&lists[4][..], &lists[2][0], &lists[2][14]),
        (
            &[(0, 8192, 1, 0..0), (1, 0, 2, 0..0)][..],
            &(0, 8192, 1, 0..0),
            &(14, 0, 1, 8192..12288)
        ),
        "premise: a list with a head alone, one of references alone and one with a tail alone"
    );
    let mut out = Vec::with_capacity(2);
    for (len, (command, head, count, tail)) in sizes
        .into_iter()
        .zip(lists)
        .flat_map(|(len, lists)| lists.into_iter().map(move |list| (len, list)))
    {
        let row = format!("len {len}, command {command}");
        let packets: Vec<_> = (0..count)
            .map(|n| lent(&arena, 0xA0 + n as u8, 2))
            .collect();
        let (packets, holds): (Vec<_>, Vec<_>) = packets.into_iter().unzip();
        let mut lead = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        lead.bytes_mut().fill(0x17);
        let (pieces, identities) = built_in_one_pass(&lead, head, &holds, &tail);
        let bytes = head + (count * 8192) as u32 + (tail.end - tail.start);
        let device = DeviceRange::new(command * u64::from(LEN), bytes).unwrap();
        let mut run = run_of(&table, holds);
        LISTS.with_borrow_mut(Vec::clear);
        let token = table
            .submit_write_list(lead, head, &mut run, tail.clone(), device)
            .unwrap();
        assert_eq!(LISTS.with_borrow_mut(std::mem::take), [pieces], "{row}");
        assert!(run.is_empty(), "{row}");
        control.tick(1);
        table.poll(&mut out);
        let Some(Terminal::Written {
            token: ended,
            buffer,
            ..
        }) = out.pop()
        else {
            panic!("{row}: the list's write ends");
        };
        assert_eq!(ended, token, "{row}");
        let behind = head as usize..head as usize + identities.len();
        assert!(buffer.bytes()[behind] == identities[..], "{row}");
        assert!(
            packets.iter().all(|packet| !packet.device_held()),
            "{row}: the identities return each reference"
        );
        let mut expected = vec![0x17; head as usize];
        for n in 0..count {
            expected.extend([0xA0 + n as u8; 8192]);
        }
        expected.extend(vec![0x17; (tail.end - tail.start) as usize]);
        let at = command as usize * LEN as usize;
        assert!(control.device(at, bytes as usize) == expected, "{row}");
    }
    drop((out, table));
    assert!(arena.release().is_ok());
}

#[test]
fn a_write_list_refused_for_the_reservation_share_keeps_the_share_s_slots() {
    use crate::storage::gate_fixture;
    use crate::storage::volume_fixture::{attached, config_for};
    let arena = gate_fixture::arena();
    let (disk, control) = attached(config_for(7));
    let (disk, _registry) = gate_fixture::reserving(disk);
    let mut table = CommandTable::new(disk, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    table.admit_medium(&crate::storage::Fenced::assumed_for(gate_fixture::own()));
    for at in 0..2 {
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let range = DeviceRange::new(at * 4096, 4096).unwrap();
        assert!(table.submit_read(buffer, range).is_ok());
    }
    assert_eq!(
        table.report().free_slots,
        2,
        "premise: the free slots are the two of the reservation share"
    );
    let packet = arena.acquire(PoolKind::ReadResponse).unwrap();
    let mut holds = run_of(&table, [packet.source(4096..8192).unwrap().hold().unwrap()]);
    let two = DeviceRange::new(0, 2 * 4096).unwrap();
    let mut lead = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    for round in 0..2 {
        let calls = control.driver_calls();
        let (buffer, refusal) = refused(table.submit_write_list(lead, 4096, &mut holds, 0..0, two));
        lead = buffer;
        assert_eq!(refusal, Refusal::TableFull { abandoned: 0 }, "{round}");
        let report = table.report();
        assert_eq!(
            (report.free_slots, report.pending, holds.len()),
            (2, 2, 1),
            "round {round}: the refused list takes no slot and keeps its reference"
        );
        assert_eq!(control.driver_calls(), calls, "round {round}");
    }
    let report = super::ReservationCommand::Report { not_before: 0 };
    assert!(
        table.submit_reservation(report, 0).is_ok() && table.submit_reservation(report, 1).is_ok(),
        "the share's two commands find their slots"
    );
    control.tick(64);
    let mut out = Vec::with_capacity(4);
    table.poll(&mut out);
    drop((out, holds, lead, table, packet));
}

#[test]
fn twenty_stops_under_load_leave_the_next_host_id_wait_at_its_first_value() {
    const FIRST_US: u64 = 50_000;
    const STOPS: usize = 20;
    const OPEN: u64 = 16;
    let (arena, _log) = arena();
    let (mut disk, mut control) = sim(config(0x6754));
    control.set_attach_rule(super::sim::AttachRule {
        first_us: FIRST_US,
        open_max: 8,
        lasts_us: 288_000_000,
    });
    let mut waits = Vec::new();
    for stop in 0..STOPS {
        let budget = &mut EngineBudget::new(usize::MAX);
        let mut table = CommandTable::new(disk, &arena, DEPTH, budget)
            .map_err(|(error, _)| error)
            .unwrap();
        for index in 0..OPEN {
            let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            let submitted = table.submit_write(buffer, block(index));
            submitted.map_err(|rejected| rejected.refusal).unwrap();
        }
        control.set_quiesce(QuiesceMode::Reset);
        let mut out = Vec::with_capacity(OPEN as usize);
        let mut calls = 0;
        while !matches!(
            table.quiesce_behind(&mut out, true),
            QuiesceProgress::Quiesced(_)
        ) {
            out.clear();
            control.tick(OPEN as u32);
            calls += 1;
            assert!(calls < 64, "stop {stop} ends");
        }
        drop((out, table));
        (disk, control) = control.reattach(config(0x6754));
        waits.push(control.host_id_wait_us());
    }
    drop(disk);
    assert!(arena.release().is_ok());
    assert_eq!(
        waits,
        vec![Some(FIRST_US); STOPS],
        "a stop that disables its controller behind the terminals of its sixteen open writes leaves the \
         wait of the next host ID command as it stood"
    );
}

use std::time::Duration;

use spdk_sys as sys;

use super::super::super::ledger::EngineBudget;
use super::super::super::os::HugepageSize;
use super::super::super::placement::NodeMask;
use super::super::super::test_platform::TestPlatform;
use super::super::disk::{Disk, QuiesceStatus};
use super::super::status::DeviceStatus;
use super::super::{
    BufferArena, BufferConfig, CommandTable, CommandToken, DeviceRange, Operation, PoolKind,
    PoolSpec, QuiesceProgress, Quiesced, Refusal, Terminal,
};
use super::disk::{CanaryError, SpdkDisk};
use super::disk_tests::{Call, SCRIPT, Scripted, calls, facts, limits};
use super::limits::{Limits, NamespaceFacts};
use crate::native::{DeviceStopped, Environment, registration_tests};

const LEN: u32 = 4096;
const READ: PoolKind = PoolKind::ReadResponse;
const WRITE: PoolKind = PoolKind::ReceiveWrite;
/// `INTERNAL_ERROR` encodes NVMe's generic internal error in completion-status bits.
const INTERNAL_ERROR: u16 = 0x0006 << 1;

pub(super) fn arena() -> BufferArena<TestPlatform> {
    let pools = [READ, WRITE].map(|kind| PoolSpec {
        kind,
        count: 4,
        buffer_len: LEN,
    });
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

fn outstanding<'a>(
    arena: &'a BufferArena<TestPlatform>,
    address: &str,
) -> (CommandTable<'a, SpdkDisk<'a, Scripted>>, [CommandToken; 2]) {
    outstanding_at(arena, address, 2)
}

/// A table of `depth` slots on the scripted driver that holds one accepted read and one accepted write.
fn outstanding_at<'a>(
    arena: &'a BufferArena<TestPlatform>,
    address: &str,
    depth: u16,
) -> (CommandTable<'a, SpdkDisk<'a, Scripted>>, [CommandToken; 2]) {
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted(address, limits(u32::from(depth)));
    let probe = arena.acquire(READ).unwrap();
    disk.mark_verified(probe.range(LEN).unwrap());
    drop(probe);
    let mut table = CommandTable::new(disk, arena, depth, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let read = table
        .submit_read(
            arena.acquire(READ).unwrap(),
            DeviceRange::new(0, LEN).unwrap(),
        )
        .unwrap();
    let write = table
        .submit_write(
            arena.acquire(WRITE).unwrap(),
            DeviceRange::new(u64::from(LEN), LEN).unwrap(),
        )
        .unwrap();
    (table, [read, write])
}

fn storage_held(arena: &BufferArena<TestPlatform>) -> (u32, u32) {
    (arena.report(READ).storage, arena.report(WRITE).storage)
}

/// Polls a report-only run makes while the script completes nothing.
const QUIET_POLLS: usize = 2;

/// The scripted device's own account: the callbacks it ran so far and the accepted commands it still owes one.
fn device_account() -> (usize, usize) {
    SCRIPT.with_borrow(|script| (script.origins.len(), script.queued.len()))
}

/// Completion polls the driver made of the scripted device so far.
fn native_polls() -> usize {
    calls().iter().filter(|&&call| call == Call::Poll).count()
}

/// The driver's staging counts: accepted records, staged terminals, certified terminals and stray callbacks.
fn staging_counts(
    table: &mut CommandTable<'_, SpdkDisk<'_, Scripted>>,
) -> (usize, usize, usize, u64) {
    let witness = table.driver_witness();
    (
        witness.accepted,
        witness.staged,
        witness.certified,
        witness.strays,
    )
}

/// Holds one accepted read and one accepted write on a table of `depth` slots, two or three, reports a timeout for
/// command ID `report` when it names one, and polls [`QUIET_POLLS`] times while the script completes nothing. Each
/// quiet poll reaches the device once and delivers nothing; after it both commands keep their evidence and their
/// buffers, the driver holds two accepted records and no terminal, and the device ran no callback. The report is
/// no controller event and does not mark the device gone: a read submitted into the third slot of a depth-3 table
/// is accepted. With every slot taken a further submit refuses `TableFull` with nothing abandoned. The device then
/// completes every command: one poll, which reaches the device once, delivers a successful `Read` and `Written`,
/// and the third slot's `Read`, one from each device callback; dropping them returns every buffer, and a further
/// poll delivers nothing. A write submitted afterwards is accepted and ends `Written` on the next poll. The
/// driver's timeout record names `report` once from the report to the end, or stays empty with no report, and the
/// driver records no controller event.
fn quiet_polls_end_no_command(address: &str, report: Option<u16>, depth: u16) {
    let arena = arena();
    let (mut table, tokens) = outstanding_at(&arena, address, depth);
    let before = tokens.map(|token| table.evidence(token).unwrap());
    let callbacks = device_account().0;
    assert_eq!(
        before.map(|evidence| (evidence.operation, evidence.accepted)),
        [(Operation::Read, true), (Operation::Write, true)],
        "premise: the table holds one accepted read and one accepted write"
    );
    assert_eq!(
        table.report().free_slots,
        u32::from(depth) - 2,
        "premise: the table's free slots"
    );
    assert_eq!(
        storage_held(&arena),
        (1, 1),
        "premise: storage holds one buffer of each pool"
    );
    assert_eq!(
        staging_counts(&mut table),
        (2, 0, 0, 0),
        "premise: the driver holds two accepted records and no terminal"
    );
    assert_eq!(
        device_account().1,
        2,
        "premise: the scripted device owes two callbacks"
    );
    assert_eq!(
        table.driver().controller_event(),
        None,
        "premise: no controller event before the report"
    );
    assert_eq!(
        table.driver().timeouts(),
        (0, None),
        "premise: no timeout is recorded yet"
    );

    SCRIPT.with_borrow_mut(|script| script.poll.extend([(0, false); QUIET_POLLS]));
    if let Some(cid) = report {
        table.driver().report_timeout(cid);
    }
    let recorded = report.map_or((0, None), |cid| (1, Some(cid)));
    let (reports, last) = table.driver().timeouts();
    assert_eq!(
        (reports, last.map(|(_, cid)| cid)),
        recorded,
        "the callback records the report: the count and the command ID it named"
    );

    let mut out = Vec::with_capacity(8);
    for poll in 1..=QUIET_POLLS {
        let polls = native_polls();
        assert_eq!(
            table.poll(&mut out).delivered,
            0,
            "quiet poll {poll}: the device completed nothing"
        );
        assert_eq!(
            native_polls() - polls,
            1,
            "quiet poll {poll}: the driver keeps polling the device"
        );
        assert!(out.is_empty(), "quiet poll {poll}: {out:?}");
        assert_eq!(
            tokens.map(|token| table.evidence(token)),
            before.map(Some),
            "quiet poll {poll}: a timeout report changes no command's custody"
        );
        assert_eq!(
            storage_held(&arena),
            (1, 1),
            "quiet poll {poll}: storage keeps one buffer of each pool"
        );
        assert_eq!(
            staging_counts(&mut table),
            (2, 0, 0, 0),
            "quiet poll {poll}: the driver's (accepted, staged, certified, strays)"
        );
        assert_eq!(
            device_account(),
            (callbacks, 2),
            "quiet poll {poll}: the device ran no callback and owes two"
        );
        assert_eq!(
            table.driver().controller_event(),
            None,
            "quiet poll {poll}: the report is no controller event"
        );
    }
    let (reports, last) = table.driver().timeouts();
    assert_eq!((reports, last.map(|(_, cid)| cid)), recorded);

    let third = (depth == 3).then(|| {
        table
            .submit_read(
                arena.acquire(READ).unwrap(),
                DeviceRange::new(u64::from(2 * LEN), LEN).unwrap(),
            )
            .map_err(|refused| refused.refusal)
            .expect("the free slot still admits a command after the report")
    });
    let refused = table
        .submit_read(
            arena.acquire(READ).unwrap(),
            DeviceRange::new(0, LEN).unwrap(),
        )
        .unwrap_err();
    assert_eq!(
        refused.refusal,
        Refusal::TableFull { abandoned: 0 },
        "the retained commands bound admission; no DeviceGone is inferred"
    );
    drop(refused);

    let polls = native_polls();
    assert_eq!(table.poll(&mut out).delivered, usize::from(depth));
    assert_eq!(
        native_polls() - polls,
        1,
        "the completing poll reaches the device once"
    );
    assert_eq!(
        out.len(),
        usize::from(depth),
        "each terminal arrives once: {out:?}"
    );
    assert!(
        matches!(out[0], Terminal::Read { token, status: DeviceStatus::Nvme(0), .. } if token == tokens[0]),
        "{:?}",
        out[0]
    );
    assert!(
        matches!(out[1], Terminal::Written { token, status: DeviceStatus::Nvme(0), .. } if token == tokens[1]),
        "{:?}",
        out[1]
    );
    if let Some(third) = third {
        assert!(
            matches!(out[2], Terminal::Read { token, status: DeviceStatus::Nvme(0), .. } if token == third),
            "{:?}",
            out[2]
        );
    }
    assert_eq!(
        device_account(),
        (callbacks + usize::from(depth), 0),
        "every terminal comes from a device callback, one for each command"
    );
    assert_eq!(tokens.map(|token| table.evidence(token)), [None, None]);
    assert_eq!(
        third.map(|token| table.evidence(token)),
        third.map(|_| None)
    );
    assert_eq!(
        (
            arena.report(READ).application,
            arena.report(WRITE).application
        ),
        (u32::from(depth) - 1, 1),
        "premise: the delivered terminals hold each command's buffer in application custody"
    );
    out.clear();
    for kind in [READ, WRITE] {
        let pool = arena.report(kind);
        assert_eq!(
            pool.free, pool.count,
            "the dropped terminals return every {kind:?} buffer to its pool's free stack: {pool:?}"
        );
    }

    assert_eq!(
        table.poll(&mut out).delivered,
        0,
        "no terminal follows the delivered ones"
    );
    assert!(out.is_empty(), "{out:?}");

    let later = table
        .submit_write(
            arena.acquire(WRITE).unwrap(),
            DeviceRange::new(u64::from(LEN), LEN).unwrap(),
        )
        .map_err(|refused| refused.refusal)
        .expect("the driver runs on: a later write is accepted");
    assert_eq!(table.poll(&mut out).delivered, 1);
    assert!(
        matches!(out[..], [Terminal::Written { token, status: DeviceStatus::Nvme(0), .. }] if token == later),
        "{out:?}"
    );
    out.clear();

    assert_eq!(
        table.driver().controller_event(),
        None,
        "at the end the driver records no controller event"
    );
    assert_eq!(
        staging_counts(&mut table),
        (0, 0, 0, 0),
        "at the end the driver holds no record, no terminal and no stray"
    );
    let (reports, last) = table.driver().timeouts();
    assert_eq!(
        (reports, last.map(|(_, cid)| cid)),
        recorded,
        "the timeout record at the end is the one the report left"
    );
}

/// A report-only timeout retains every command and bounds admission, and does not by itself mark the device gone,
/// on a full table of two slots and on a table of three with one slot free.
#[test]
fn a_report_only_timeout_retains_every_command_and_bounds_admission() {
    quiet_polls_end_no_command("scripted:report-only-timeout", Some(7), 2);
    quiet_polls_end_no_command("scripted:report-only-timeout-free-slot", Some(7), 3);
}

/// Without a timeout report the same steps keep the same custody and record no report, so the report adds
/// the record alone.
#[test]
fn quiet_polls_without_a_timeout_report_keep_every_command_and_record_no_report() {
    quiet_polls_end_no_command("scripted:no-timeout-report", None, 2);
    quiet_polls_end_no_command("scripted:no-timeout-report-free-slot", None, 3);
}

#[test]
fn an_expired_read_keeps_its_buffer_and_slot_until_the_late_terminal_without_exposing_bytes() {
    let arena = arena();
    let (mut table, [read, write]) = outstanding(&arena, "scripted:application-expiry");
    let incarnation = table.evidence(read).unwrap().buffer;
    SCRIPT.with_borrow_mut(|script| script.poll.extend([(0, false), (0, false)]));
    let mut out = Vec::with_capacity(2);
    assert_eq!(table.poll(&mut out).delivered, 0);
    table.cancel(read).unwrap();
    let expired = table.evidence(read).unwrap();
    assert_eq!(
        (expired.accepted, expired.buffer),
        (false, incarnation),
        "the expired read stays detached on its buffer incarnation"
    );
    assert_eq!(table.poll(&mut out).delivered, 0);
    assert_eq!(arena.report(READ).quarantined, 1);
    let report = table.report();
    assert_eq!(
        (report.pending, report.abandoned),
        (1, 1),
        "the expired read keeps its slot"
    );
    SCRIPT.with_borrow_mut(|script| script.status.push_back(INTERNAL_ERROR));
    table.poll(&mut out);
    assert!(
        matches!(out[0], Terminal::Abandoned { token, op: Operation::Read, status: Some(DeviceStatus::Nvme(raw)) }
            if token == read && raw == INTERNAL_ERROR),
        "the late terminal ends the expired read with its raw status and no read view: {:?}",
        out[0]
    );
    assert!(matches!(out[1], Terminal::Written { token, .. } if token == write));
    out.clear();
    let report = table.report();
    assert_eq!(
        (
            arena.report(READ).quarantined,
            arena.report(READ).storage,
            report.pending,
            report.abandoned
        ),
        (0, 0, 0, 0)
    );
    let reused = table
        .submit_read(
            arena.acquire(READ).unwrap(),
            DeviceRange::new(0, LEN).unwrap(),
        )
        .unwrap();
    let after = table.evidence(reused).unwrap().buffer;
    assert!(
        after.0 != incarnation.0 || after.1 != incarnation.1 || after.2 > incarnation.2,
        "a reused buffer carries a later incarnation"
    );
}

/// The driver delivers each NVMe status word unchanged as `Nvme(raw)`: the
/// rewritten failure word reaches the failed read's terminal, and the
/// scripted success word reaches the write's.
#[test]
fn a_rewritten_status_reaches_the_failed_terminal_unchanged() {
    let arena = arena();
    let (mut table, [read, write]) = outstanding(&arena, "scripted:status-rewrite");
    let raw = INTERNAL_ERROR | 0x8000;
    let success = 0x0001;
    SCRIPT.with_borrow_mut(|script| script.status.extend([raw, success]));
    let mut out = Vec::with_capacity(2);
    assert_eq!(table.poll(&mut out).delivered, 2);
    assert!(
        matches!(out[0], Terminal::Failed { token, op: Operation::Read, status: DeviceStatus::Nvme(found), .. }
            if token == read && found == raw),
        "{:?}",
        out[0]
    );
    assert!(
        matches!(out[1], Terminal::Written { token, status: DeviceStatus::Nvme(found), .. }
            if token == write && found == success),
        "{:?}",
        out[1]
    );
}

#[test]
fn a_canary_timeout_turns_the_driver_gone_and_holds_its_buffer() {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(
        "scripted:canary-timeout",
        limits(2),
        &mut registration,
    );
    SCRIPT.with_borrow_mut(|script| script.poll.extend(std::iter::repeat_n((0, false), 1 << 22)));
    let before = arena.report(PoolKind::ReceiveWrite).application;
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let word = (disk.loss_word()).expect("a driver hands out its loss handle");
    assert!(!word.is_lost(), "a driver before its canary reads no loss");
    assert_eq!(
        disk.canary(&registration, buffer, Duration::from_millis(1))
            .unwrap_err(),
        CanaryError::Timeout
    );
    assert!(
        word.is_lost(),
        "the handle taken before the canary reads its loss"
    );
    assert_eq!(
        arena.report(PoolKind::ReceiveWrite).application,
        before + 1,
        "the device may still write the canary's buffer, so it stays held"
    );
    assert!(
        format!("{disk:?}").contains("state: Gone(None)"),
        "the canary timeout, unlike a report-only timeout, ends the driver: {disk:?}"
    );
}

/// Runs a depth-2 table over a leased scripted driver, with an accepted read and an accepted write and no terminal
/// delivered, through a stop: one quiesce that starts the disable, one for each of `registers`, which prove no
/// stop, and one that reads a disabled controller. With `reset` the controller has failed, so the disconnect
/// refuses; without it the disable starts and every unproven call reports `Draining` with both commands
/// outstanding. After every unproven call the table has put out no terminal, both buffers are in storage custody,
/// both commands keep their evidence, no qpair is freed, and the driver holds its lease before and after it is
/// asked for its stop proof, which it does not yield. The proving call ends both commands `Quiesced`, returns both
/// buffers and frees the qpair once; the driver, which held its lease until then, yields one proof, which the
/// leasing registration accepts, and none after it.
fn stop_history(address: &str, reset: bool, registers: &[(u32, u32)]) {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(address, limits(2), &mut registration);
    let probe = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    disk.mark_verified(probe.range(LEN).unwrap());
    drop(probe);
    let mut table = CommandTable::new(disk, &arena, 2, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let word = (table.loss_word()).expect("an open table forwards the driver's loss handle");
    assert!(!word.is_lost(), "a running driver's handle reads no loss");
    let read = table
        .submit_read(
            arena.acquire(PoolKind::ReadResponse).unwrap(),
            DeviceRange::new(0, LEN).unwrap(),
        )
        .unwrap();
    let write = table
        .submit_write(
            arena.acquire(PoolKind::ReceiveWrite).unwrap(),
            DeviceRange::new(u64::from(LEN), LEN).unwrap(),
        )
        .unwrap();
    let evidence = [read, write].map(|token| table.evidence(token).unwrap());
    assert!(
        evidence.iter().all(|evidence| evidence.accepted),
        "premise: the table holds an accepted read and an accepted write"
    );
    assert!(
        registers.iter().all(|&read| !proves(read)) && proves((0, 0)),
        "premise: the scripted reads prove no stop and the read after them does: {registers:?}"
    );
    let held = |arena: &BufferArena<TestPlatform>| {
        (
            arena.report(PoolKind::ReadResponse).storage,
            arena.report(PoolKind::ReceiveWrite).storage,
        )
    };
    // The device completes nothing. A reset fails the controller, so the disconnect refuses.
    SCRIPT.with_borrow_mut(|script| {
        if reset {
            script.failed.push_back(true);
        }
        script.poll.push_back((0, false));
        if reset {
            script.disconnect.push_back(-libc::ENODEV);
        }
        script.registers.extend(registers.iter().copied());
    });
    let mut out = Vec::with_capacity(2);
    if reset {
        assert_eq!(table.poll(&mut out).delivered, 0);
    }
    assert_eq!(
        word.is_lost(),
        reset,
        "ahead of the first quiesce the handle reads the loss exactly when the poll failed the controller"
    );
    for call in 0..=registers.len() {
        let progress = table.quiesce(&mut out);
        assert!(
            !matches!(progress, QuiesceProgress::Quiesced(_)),
            "call {call}: an unproven register read proves no stop: {progress:?}"
        );
        if !reset {
            assert_eq!(
                progress,
                QuiesceProgress::Draining { outstanding: 2 },
                "call {call}"
            );
        }
        assert!(out.is_empty(), "call {call}");
        assert_eq!(held(&arena), (1, 1), "call {call}: both buffers stay held");
        assert_eq!(frees(), 0, "call {call}: the qpair is not freed");
        assert!(
            table.driver_witness().leased,
            "call {call}: the lease stays held"
        );
        assert!(
            table.driver().stop_proof().is_none(),
            "call {call}: an unproven stop yields no stop proof"
        );
        assert!(
            table.driver_witness().leased,
            "call {call}: the lease stays held after the question"
        );
        assert_eq!(
            [read, write].map(|token| table.evidence(token)),
            evidence.map(Some),
            "call {call}"
        );
    }
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        "valid disabled registers prove the stop"
    );
    let earlier = word.is_lost();
    let native = super::disk_tests::calls().len();
    let stopped = (table.loss_word()).expect("a stopped table forwards the driver's loss handle");
    assert_eq!(
        super::disk_tests::calls().len(),
        native,
        "the stopped table's handle takes no native call"
    );
    assert_eq!(
        (earlier, stopped.is_lost(), table.driver().lost()),
        (reset, reset, false),
        "the handle reads the loss exactly when the controller failed before the stop, and lost() answers false \
         behind the stop"
    );
    assert_eq!(out.len(), 2, "valid disabled registers end both commands");
    let mut ended: Vec<u64> = out
        .iter()
        .map(|terminal| match terminal {
            Terminal::Quiesced { token, .. } => token.raw(),
            other => panic!("{other:?}"),
        })
        .collect();
    ended.sort_unstable();
    let mut both = [read.raw(), write.raw()];
    both.sort_unstable();
    assert_eq!(
        ended, both,
        "the proven stop ends exactly the read and the write"
    );
    out.clear();
    assert_eq!(held(&arena), (0, 0));
    assert_eq!(
        [read, write].map(|token| table.evidence(token)),
        [None, None]
    );
    assert_eq!(frees(), 1, "the proven stop frees the qpair once");
    assert!(
        table.driver_witness().leased,
        "the driver holds its lease until it is asked for the proof"
    );
    let proof = table
        .driver()
        .stop_proof()
        .expect("the proven stop yields its proof");
    assert!(
        !table.driver_witness().leased,
        "the lease goes with the proof"
    );
    assert!(
        table.driver().stop_proof().is_none(),
        "the driver yields one proof in its whole history"
    );
    assert!(
        registration.device_stopped(proof).is_ok(),
        "the leasing registration accepts the proof"
    );
}

/// A reset fails the controller with a read and a write outstanding: the disconnect refuses and every register
/// read returns all ones, which proves no stop.
#[test]
fn a_controller_reset_with_reads_and_writes_outstanding_proves_no_stop_until_valid_registers_do() {
    stop_history("scripted:reset", true, &[(u32::MAX, u32::MAX); 6]);
}

/// A healthy controller's stop under six register reads that prove nothing (CC.EN set; both bits set; CSTS.RDY
/// set; all ones in both words, in CC alone, in CSTS alone), and the contrast with no unproven read, where the
/// first register read proves the stop.
#[test]
fn a_stopping_table_keeps_both_buffers_and_its_driver_s_lease_until_the_proving_read() {
    stop_history("scripted:lease-until-proof-table", false, &unproven());
    stop_history("scripted:lease-proven-at-once-table", false, &[]);
}

/// The CC.EN and CSTS.RDY masks of the native layout.
fn masks() -> (u32, u32) {
    // SAFETY: the mask accessors take no argument and read native constants.
    unsafe {
        (
            sys::spdk_sys_nvme_cc_en_mask(),
            sys::spdk_sys_nvme_csts_rdy_mask(),
        )
    }
}

/// The `(CC, CSTS)` words of six register reads that prove no stop.
fn unproven() -> [(u32, u32); 6] {
    let (en, rdy) = masks();
    [
        (en, 0),
        (en, rdy),
        (0, rdy),
        (u32::MAX, u32::MAX),
        (u32::MAX, 0),
        (0, u32::MAX),
    ]
}

/// The tests' own reading of a proving register read, written from the property and not from the driver.
fn proves((cc, csts): (u32, u32)) -> bool {
    let (en, rdy) = masks();
    cc != u32::MAX && csts != u32::MAX && cc & en == 0 && csts & rdy == 0
}

fn frees() -> usize {
    calls().iter().filter(|&&call| call == Call::Free).count()
}

/// Callbacks the scripted device still owes: commands it accepted and has not completed or aborted.
fn owed() -> usize {
    SCRIPT.with_borrow(|script| script.queued.len())
}

/// What one quiesce call of the held driver left behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Step {
    status: QuiesceStatus,
    /// The register words the latest disable step read and whether the driver took them as proof.
    read: Option<(u32, u32, bool)>,
    /// Records the driver holds as accepted, and terminals staged for them.
    records: (usize, usize),
    owed: usize,
    frees: usize,
    leased_before: bool,
    /// Whether `stop_proof()` yielded the proof at this step.
    proof: bool,
    leased_after: bool,
}

fn step(
    disk: &mut SpdkDisk<'_, Scripted>,
    status: QuiesceStatus,
    proofs: &mut Vec<DeviceStopped>,
) -> Step {
    let before = disk.witness();
    let proof = disk.stop_proof();
    let after = disk.witness();
    let step = Step {
        status,
        read: before.stop.map(|read| (read.cc, read.csts, read.proven)),
        records: (before.accepted, before.staged),
        owed: owed(),
        frees: frees(),
        leased_before: before.leased,
        proof: proof.is_some(),
        leased_after: after.leased,
    };
    proofs.extend(proof);
    step
}

/// A step that holds everything: no proof, the lease, both records, both owed callbacks, no qpair free.
fn holding(status: QuiesceStatus, read: Option<(u32, u32)>) -> Step {
    Step {
        status,
        read: read.map(|(cc, csts)| (cc, csts, false)),
        records: (2, 0),
        owed: 2,
        frees: 0,
        leased_before: true,
        proof: false,
        leased_after: true,
    }
}

/// What the end of a held driver's history showed.
#[derive(Debug, PartialEq, Eq)]
struct End {
    /// Proofs the driver yielded over the whole history.
    proofs: usize,
    /// Whether a second question after the proven stop yielded another proof.
    again: bool,
    /// Proofs the leasing registration accepted.
    accepted: usize,
    /// Whether the driver detached against the undone registration.
    detached: bool,
}

/// Runs a leased scripted driver with one read and one write accepted through `registers` and then one
/// read of a disabled controller, asking for the proof after every quiesce when `ask_while_stopping`, else
/// only after the quiesce that reported `Stopped`.
fn held_driver(
    address: &str,
    registers: &[(u32, u32)],
    ask_while_stopping: bool,
) -> (Vec<Step>, End, [bool; 2]) {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(address, limits(2), &mut registration);
    let (read, write) = (arena.acquire(READ).unwrap(), arena.acquire(WRITE).unwrap());
    let (read_memory, write_memory) = (read.range(LEN).unwrap(), write.range(LEN).unwrap());
    disk.mark_verified(read_memory);
    // SAFETY: the scripted native layer never touches the memory, and both buffers outlive the driver.
    let submitted = unsafe {
        [
            disk.submit_read(
                CommandToken::from_raw(1),
                DeviceRange::new(0, LEN).unwrap(),
                read_memory,
            )
            .is_ok(),
            disk.submit_write(
                CommandToken::from_raw(2),
                DeviceRange::new(u64::from(LEN), LEN).unwrap(),
                write_memory,
            )
            .is_ok(),
        ]
    };
    SCRIPT.with_borrow_mut(|script| script.registers.extend(registers.iter().copied()));

    let mut proofs = Vec::new();
    let mut steps = Vec::new();
    // One call starts the disable, one reads each scripted word pair, and the last reads the disabled controller.
    for _ in 0..registers.len() + 2 {
        let status = disk.quiesce();
        if ask_while_stopping || status == QuiesceStatus::Stopped {
            steps.push(step(&mut disk, status, &mut proofs));
        }
    }
    let again = disk.stop_proof().is_some();
    let yielded = proofs.len();
    let accepted = proofs
        .into_iter()
        .filter_map(|proof| registration.device_stopped(proof).ok())
        .count();
    // The registration undoes only with every leased device stopped, so the test asks for the undo
    // only where it gave the registration its one proof.
    let detached = if accepted == 1 {
        let undone = registration_tests::undone(registration);
        disk.detach(&undone).is_ok()
    } else {
        drop(disk);
        false
    };
    let end = End {
        proofs: yielded,
        again,
        accepted,
        detached,
    };
    drop((read, write));
    (steps, end, submitted)
}

/// The driver held by itself, with a read and a write submitted through the `Disk` trait: through the quiesce that
/// starts the disable and six unproven register reads it yields no stop proof and keeps its lease, both accepted
/// records, the two callbacks the device owes and its qpair. The read of a disabled controller frees the qpair
/// once and yields the one proof, which the leasing registration accepts before it undoes and the driver detaches.
#[test]
fn a_stopping_driver_yields_no_proof_and_keeps_its_lease_until_the_proving_read() {
    let registers = unproven();
    let (en, rdy) = masks();
    let (steps, end, submitted) = held_driver("scripted:lease-until-proof", &registers, true);

    assert_eq!(
        submitted, [true; 2],
        "premise: the read and the write are accepted"
    );
    assert!(
        en != 0 && rdy != 0,
        "premise: the native masks name a bit each: {en:#x} {rdy:#x}"
    );
    assert!(
        registers.iter().all(|&read| !proves(read)) && proves((0, 0)),
        "premise: the six scripted reads prove no stop and the last one does: {registers:?}"
    );
    assert_eq!(steps.len(), 8, "premise: one observation per quiesce call");

    let mut expected = vec![holding(QuiesceStatus::Pending, None)];
    expected.extend(
        registers
            .iter()
            .map(|&read| holding(QuiesceStatus::Pending, Some(read))),
    );
    assert_eq!(
        steps[..7],
        expected[..],
        "through the quiesce that starts the disable and six unproven register reads the driver \
         yields no stop proof and keeps its lease, both accepted records and its qpair"
    );
    assert_eq!(
        steps[7],
        Step {
            status: QuiesceStatus::Stopped,
            read: Some((0, 0, true)),
            records: (0, 0),
            owed: 0,
            frees: 1,
            leased_before: true,
            proof: true,
            leased_after: false,
        },
        "the read with CC.EN = 0 and CSTS.RDY = 0 ends the hold: the qpair is freed once, the \
         records go, and the driver, which held its lease until then, yields the proof"
    );
    assert_eq!(
        end,
        End {
            proofs: 1,
            again: false,
            accepted: 1,
            detached: true,
        },
        "the driver yields one proof in its whole history, the leasing registration accepts it, \
         and the driver detaches against that registration's undo"
    );
}

/// The same driver and commands with registers that read disabled at once: asked after the quiesce that reported
/// `Stopped`, the driver yields its proof, so the `None` answers above come from the unproven reads.
#[test]
fn a_driver_whose_first_register_read_proves_the_stop_yields_its_proof_then() {
    let (steps, end, submitted) = held_driver("scripted:lease-proven-at-once", &[], false);

    assert_eq!(
        submitted, [true; 2],
        "premise: the read and the write are accepted"
    );
    assert_eq!(
        steps,
        [Step {
            status: QuiesceStatus::Stopped,
            read: Some((0, 0, true)),
            records: (0, 0),
            owed: 0,
            frees: 1,
            leased_before: true,
            proof: true,
            leased_after: false,
        }],
        "with no unproven read, the first register read proves the stop and the driver yields \
         the proof it held its lease for"
    );
    assert_eq!(
        end,
        End {
            proofs: 1,
            again: false,
            accepted: 1,
            detached: true,
        },
        "the proof is yielded once and the leasing registration accepts it"
    );
}

/// A depth-2 table over a scripted driver leased from `registration`,
/// holding one accepted read of block 0 that the next eight polls leave pending.
pub(crate) fn scripted_table<'a>(
    arena: &'a BufferArena<TestPlatform>,
    registration: &mut crate::native::ArenaRegistration<'_>,
) -> (CommandTable<'a, SpdkDisk<'a, Scripted>>, CommandToken) {
    SCRIPT.take();
    let mut disk =
        SpdkDisk::<Scripted>::scripted_leased("scripted:containment", limits(2), registration);
    let probe = arena.acquire(READ).unwrap();
    disk.mark_verified(probe.range(LEN).unwrap());
    drop(probe);
    let mut table = CommandTable::new(disk, arena, 2, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let token = table
        .submit_read(
            arena.acquire(READ).unwrap(),
            DeviceRange::new(0, LEN).unwrap(),
        )
        .unwrap();
    SCRIPT.with_borrow_mut(|script| script.poll.extend([(0, false); 8]));
    (table, token)
}

pub(crate) fn scripted_silent(
    address: &str,
    registration: &mut crate::native::ArenaRegistration<'_>,
    polls: usize,
) -> SpdkDisk<'static, Scripted> {
    scripted_silent_from(address, registration, polls, limits(2))
}

/// The namespace advertises `entries` as its maximum I/O queue size and `max_transfer` as its largest transfer, and
/// the driver asks for `requested` commands.
pub(crate) fn scripted_silent_over(
    address: &str,
    registration: &mut crate::native::ArenaRegistration<'_>,
    polls: usize,
    (requested, entries, max_transfer): (u32, u32, u32),
) -> SpdkDisk<'static, Scripted> {
    let facts = NamespaceFacts {
        max_queue_size: entries,
        max_transfer,
        ..facts()
    };
    let limits = facts.limits(requested).expect("limits the driver accepts");
    scripted_silent_from(address, registration, polls, limits)
}

fn scripted_silent_from(
    address: &str,
    registration: &mut crate::native::ArenaRegistration<'_>,
    polls: usize,
    limits: Limits,
) -> SpdkDisk<'static, Scripted> {
    SCRIPT.take();
    let disk = SpdkDisk::<Scripted>::scripted_leased(address, limits, registration);
    SCRIPT.with_borrow_mut(|script| script.poll.extend(std::iter::repeat_n((0, false), polls)));
    disk
}

/// The scripted `hdd` driver uses one queue pair. `entries` is the queue pair's configured size and
/// `max_transfer` the namespace's largest transfer; `requested` is the depth the driver asks for, which the
/// limits may clamp.
pub(crate) fn scripted_hdd_over(
    address: &str,
    (requested, entries, max_transfer): (u32, u32, u32),
) -> SpdkDisk<'static, Scripted> {
    let facts = NamespaceFacts {
        max_queue_size: entries,
        max_transfer,
        ..facts()
    };
    let limits = facts.limits(requested).expect("limits the driver accepts");
    SCRIPT.take();
    SpdkDisk::<Scripted>::scripted_hdd(address, limits, 1, 0)
}

/// Whether the scripted driver took a device command: a medium submit or a reservation command.
pub(crate) fn scripted_device_commanded() -> bool {
    use super::disk_tests::Call;
    super::disk_tests::calls().iter().any(|call| {
        matches!(
            call,
            Call::Submit | Call::Register | Call::Acquire | Call::Report
        )
    })
}

/// Scripts the next read of the scripted controller's registers: enabled and ready, with CSTS.CFS set where
/// `fatal`. A read with nothing scripted reads a disabled controller.
pub(crate) fn scripted_registers(fatal: bool) {
    /// CSTS.CFS, the controller's fatal status.
    const CSTS_CFS: u32 = 1 << 1;
    let (en, rdy) = super::disk_tests::ready_masks();
    assert_eq!(rdy & CSTS_CFS, 0, "the ready mask is another bit");
    let csts = rdy | if fatal { CSTS_CFS } else { 0 };
    SCRIPT.with_borrow_mut(|script| script.registers.push_back((en, csts)));
}

pub(crate) fn scripted_attached(address: &str) -> bool {
    super::disk::attached().contains(address)
}

/// The extended host identifier in the options of the scripted driver's last connect.
pub(crate) fn scripted_connect_host_id() -> Option<[u8; 16]> {
    SCRIPT.with_borrow(|script| script.connected.as_ref().map(|(id, _)| *id))
}

/// The accessor returns the `io_queue_requests` option from the scripted driver's last qpair allocation.
pub(crate) fn scripted_qpair_requests() -> Option<u32> {
    SCRIPT.with_borrow(|script| script.allocated.map(|(_, requests, _)| requests))
}

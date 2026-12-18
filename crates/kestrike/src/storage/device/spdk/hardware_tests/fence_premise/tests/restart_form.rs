//! The restart's form without hardware: which of the earlier incarnation's writes count as in flight at its
//! disable. Each case's writer is of the restart's form, whose meeting is the disable: the writes the stop ended,
//! which have no status, are what that meeting holds.

use super::super::reading::{Trial, Word};
use super::super::session::{pair, take};
use super::super::stamp::Form;
use super::{MS, PLAN, Rig, kept, status};
use crate::failover::evidence::{PREEMPT_ABORTED, RESERVATION_CONFLICT};
use crate::native::{Environment, registration_tests};
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::device::spdk::disk_tests::SCRIPT;
use crate::storage::device::spdk::hardware_tests::{
    StopFailure, arena_on, census, script_disable, scripted, stop_outstanding, witness,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{Failure, Operation, PoolKind, QuiesceProgress, Quiesced, Terminal};

/// The restart's form counts as in flight the writes its disable ended. Of two kept writes, the one whose
/// terminal came ahead of the disable is a success and the one the proven stop ended was in flight, so the trial
/// reads `counted`. A disable with no write outstanding reads `apart`.
#[test]
fn the_writes_a_proven_stop_ended_are_the_writes_in_flight_at_the_disable() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.form = Form::Restart;
    let mut table = rig.table(holder, 2);
    let (mut trial, mut writer, _) = kept(&rig, &mut side, &mut table, (0, 2));
    let buffer = || rig.arenas[0].acquire(PoolKind::ReceiveWrite).unwrap();
    let [ended, stopped] = writer.tokens()[..] else {
        panic!("two kept writes");
    };
    let terminals = vec![
        Terminal::Quiesced {
            token: stopped,
            op: Operation::Write,
            buffer: buffer(),
        },
        Terminal::Written {
            token: ended,
            buffer: buffer(),
            status: status(0),
        },
    ];
    writer.stopped(terminals, 50 * MS).unwrap();
    let met = writer.met.expect("the disable meets the writer");
    assert_eq!((met.at, met.in_flight, met.ready), (50 * MS, 1, true));
    let counts = " writes=4 not-submitted=0 success=3 failed=0 in-flight=1";
    assert_eq!(writer.counts(), counts);
    let flying = writer.writes.iter().find(|write| write.in_flight);
    assert_eq!(
        flying.and_then(|write| write.end),
        None,
        "the stop ended it"
    );
    assert!(writer.tokens().is_empty(), "every terminal is taken");
    trial.writes = Some(writer);
    assert_eq!(trial.word(), Word::Counted);
    let mut idle = Trial::new(1, side.inputs.region_of(1));
    let mut writer = side.writer(1, 2);
    writer.stopped(Vec::new(), 60 * MS).unwrap();
    idle.writes = Some(writer);
    assert_eq!(idle.word(), Word::Apart);
}

/// A refused completion ahead of the disable is no meeting of the restart's form. Of two kept writes, one ends
/// with a reservation conflict in the stop's first poll and the stop ends the other: the stop takes both
/// terminals and gives the refusal back as a fault, so the trial reads `failure`, where the refusal's own count
/// of one write in flight would have read `counted`.
#[test]
fn a_refused_completion_ahead_of_the_disable_fails_the_restarts_trial() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.form = Form::Restart;
    let mut table = rig.table(holder, 2);
    let (mut trial, mut writer, _) = kept(&rig, &mut side, &mut table, (0, 2));
    let buffer = || rig.arenas[0].acquire(PoolKind::ReceiveWrite).unwrap();
    let [refused, stopped] = writer.tokens()[..] else {
        panic!("two kept writes");
    };
    let terminals = vec![
        Terminal::Quiesced {
            token: stopped,
            op: Operation::Write,
            buffer: buffer(),
        },
        Terminal::Failed {
            token: refused,
            op: Operation::Write,
            buffer: buffer(),
            status: status(RESERVATION_CONFLICT),
            failure: Failure::Deposed,
        },
    ];
    let fault = writer.stopped(terminals, 50 * MS);
    let fault = fault.expect_err("the refusal ahead of the disable");
    assert_eq!(
        fault,
        "a refused completion met the writer ahead of its disable"
    );
    assert!(writer.tokens().is_empty(), "every terminal is taken");
    let met = writer.met.expect("the refusal met the writer");
    assert_eq!((met.in_flight, met.ready), (1, true));
    trial.writes = Some(writer);
    assert_eq!(
        trial.word(),
        Word::Counted,
        "the refusal's count alone would count the trial"
    );
    trial.fault = Some(fault);
    assert_eq!(trial.word(), Word::Failure);
}

/// A refusal in the stop's first poll with every write returned, so that the stop ended none, fails the trial
/// the same way: no write was outstanding at the disable, and the refusal's own meeting, with none in flight,
/// would have read `apart`.
#[test]
fn a_refused_completion_with_every_write_returned_fails_the_restarts_trial() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.form = Form::Restart;
    let mut table = rig.table(holder, 2);
    let (mut trial, mut writer, _) = kept(&rig, &mut side, &mut table, (0, 2));
    let buffer = || rig.arenas[0].acquire(PoolKind::ReceiveWrite).unwrap();
    let [written, refused] = writer.tokens()[..] else {
        panic!("two kept writes");
    };
    let terminals = vec![
        Terminal::Written {
            token: written,
            buffer: buffer(),
            status: status(0),
        },
        Terminal::Failed {
            token: refused,
            op: Operation::Write,
            buffer: buffer(),
            status: status(RESERVATION_CONFLICT),
            failure: Failure::Deposed,
        },
    ];
    let fault = writer.stopped(terminals, 50 * MS);
    let fault = fault.expect_err("the refusal ahead of the disable");
    assert_eq!(
        fault,
        "a refused completion met the writer ahead of its disable"
    );
    assert!(writer.tokens().is_empty(), "every terminal is taken");
    assert_eq!(writer.met.map(|met| met.in_flight), Some(0));
    trial.writes = Some(writer);
    assert_eq!(trial.word(), Word::Apart);
    trial.fault = Some(fault);
    assert_eq!(trial.word(), Word::Failure);
}

/// A refused completion that meets the restart's writer in a round ahead of the stop is no fence to probe
/// behind. A success stands ahead of the preempt's abort status in one poll: the round sets up no replacement,
/// so the trial holds the two writes it started with and none the device served behind the refusal. The stop,
/// which finds no write outstanding, gives the refusal back as the fault, and the trial reads `failure`, where
/// a replacement the double served would have read `landing`.
#[test]
fn a_refusal_in_a_round_ahead_of_the_stop_sets_up_no_replacement_and_fails_the_restarts_trial() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.form = Form::Restart;
    let (mut table, arena, device) = (rig.table(holder, 2), &rig.arenas[0], &rig.pace.devices[0]);
    let mut trial = Trial::new(1, side.inputs.region_of(1));
    take(&mut side, &mut table, &mut trial, pair(2)).unwrap();
    let mut writer = side.writer(1, 2);
    writer.start(&mut table, arena, &rig.pace);
    let tokens = device.ready(Stage::Execute);
    device.fault(tokens[1], Fault::Status(status(PREEMPT_ABORTED)));
    tokens.iter().for_each(|token| device.post(*token));
    writer.round(&mut table, arena, &rig.pace).unwrap();
    let held = (
        writer.writes.len(),
        writer.tokens().len(),
        table.report().pending,
    );
    assert_eq!(held, (2, 0, 0), "no write is set up behind the refusal");
    let fault = writer.stopped(Vec::new(), 50 * MS);
    let fault = fault.expect_err("the refusal ahead of the disable");
    let served = writer.served_behind().map(|write| write.sequence);
    trial.writes = Some(writer);
    trial.fault = Some(fault);
    assert_eq!((served, trial.word()), (None, Word::Failure));
}

/// The stop of an earlier incarnation with writes outstanding keeps its failure as a value where standard error
/// refuses every line. Over the scripted driver the disable stays unproven past the stop's patience, and each
/// of the stop's diagnostics is one write that standard error refuses and that is dropped: the stop returns its
/// unproven failure with all eight commands and their buffers still held, and a later proving read ends them.
/// The case runs in a child of its own, whose standard error it points at a device that refuses every write.
#[test]
fn an_unproven_stop_with_writes_outstanding_returns_its_failure_where_standard_error_refuses() {
    let tests = "storage::device::spdk::hardware_tests::fence_premise::tests::restart_form";
    let name =
        "an_unproven_stop_with_writes_outstanding_returns_its_failure_where_standard_error_refuses";
    let deadline = std::time::Duration::from_secs(120);
    crate::exact_child::run(&format!("{tests}::{name}"), deadline, || {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let mut registration = registration_tests::ready(&env, &arena);
        let address = "scripted:unproven-stop-refused-diagnostics";
        let (mut table, tokens) = scripted(&arena, &mut registration, address);
        script_disable(4);
        let mut out = Vec::with_capacity(tokens.len());
        witness(&mut table, &mut out).unwrap();
        {
            use std::os::fd::AsRawFd;
            let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
            // SAFETY: both descriptors are open, and `dup2` only repoints descriptor 2.
            assert_eq!(unsafe { libc::dup2(full.unwrap().as_raw_fd(), 2) }, 2);
        }
        let mut calls = 0;
        let failure = stop_outstanding(&mut table, &arena, &mut out, || {
            calls += 1;
            calls <= 2
        })
        .unwrap_err();
        let StopFailure::Unproven {
            progress,
            census: held,
            report: Some(report),
            ..
        } = failure
        else {
            panic!("{failure:?}")
        };
        assert_eq!(progress, QuiesceProgress::Draining { outstanding: 8 });
        assert!(!report.proven);
        assert_eq!(held, (8, 4, 4));
        assert!(out.is_empty(), "an unproven stop returns nothing");
        SCRIPT.with_borrow_mut(|script| script.registers.clear());
        let proven = QuiesceProgress::Quiesced(Quiesced::DeviceStopped);
        assert_eq!(table.quiesce(&mut out), proven);
        assert_eq!(out.len(), tokens.len());
        drop(out);
        assert_eq!(census(&table, &arena), (0, 0, 0));
    });
}

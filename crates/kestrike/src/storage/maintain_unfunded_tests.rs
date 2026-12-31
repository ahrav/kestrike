//! The maintenance stage cursor under a busy inner gate, and under a call funded for the whole cycle.
//!
//! From the module documentation of crates/kestrike/src/storage/maintain.rs: "A busy or
//! poisoned inner gate is counted and skipped, never waited on. The call stops in front of a stage its
//! allowance cannot fund, leaving the cursor there and naming the short dimension in `stopped_by`."
//!
//! The busy gate: a funded call from Headroom on a full volume while the pool gate, or the shard gate, is
//! held counts the busy attempt, evicts nothing, and the next stage boundary finds the cursor past Headroom.
//! Each counterpart makes the same call with no gate held and counts nothing.
//!
//! The short allowance: `every_start_visits_every_stage_in_cycle_order` of `storage::maintain_tests` funds
//! calls at `maintain_minimum()` on the same full volume from each starting stage and requires each call
//! that stopped for its allowance to name CPU and leave the cursor on the first stage that did not run. Its
//! counterpart here funds one call for the whole cycle from each starting stage: it stops for nothing, runs
//! all five stages and leaves the cursor where it started.
//!
//! Every test collects what it saw into values, lets the storage and the guards go, and then asserts.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;

use super::Maintained;
use super::budget::WorkBudget;
use super::maintain::{INTERPOSE_BEFORE_STAGE, MaintainReport, MaintainStage};
use super::maintain_tests::{fill_big, persisted, ready, stages_ran};
use super::owner::Storage;
use super::test_platform::TestPlatform;

/// Stages of the cycle.
const STAGES: usize = MaintainStage::ALL.len();

/// `ready(2)` of `storage::maintain_tests`, whose headroom keeps two free units and one free slot, filled
/// with one-unit objects down to its one-unit clean reserve.
fn full_storage() -> Storage<TestPlatform> {
    let storage = ready(2);
    fill_big(&storage);
    storage
}

fn set_cursor(storage: &Storage<TestPlatform>, stage: MaintainStage) {
    storage
        .maintain
        .stage
        .store(stage as usize, Ordering::Relaxed);
}

/// The stage `steps` after `stage` in the cycle.
fn after(stage: MaintainStage, steps: usize) -> MaintainStage {
    MaintainStage::ALL[(stage as usize + steps) % STAGES]
}

/// One open call with `allowance` steps; `Err` carries what the call returned instead of an open report.
fn call(storage: &Storage<TestPlatform>, allowance: usize) -> Result<MaintainReport, String> {
    match storage.maintain(&mut WorkBudget::new(allowance)) {
        Ok(Maintained::Open(report)) => Ok(report),
        other => Err(format!("expected an open report, got {other:?}")),
    }
}

thread_local! {
    /// The storage whose cursor the stage hook reads.
    static WATCHED: Cell<Option<&'static Storage<TestPlatform>>> = const { Cell::new(None) };
    /// Each stage boundary of the watched call: the stage about to run and the persistent cursor there.
    static BOUNDARIES: RefCell<Vec<(MaintainStage, MaintainStage)>> = const { RefCell::new(Vec::new()) };
    /// The guard of the gate the watched call finds busy, until the boundary after Headroom lets it go.
    static BUSY: RefCell<Option<Box<dyn Any>>> = const { RefCell::new(None) };
}

/// Records the boundary and, in front of any stage but Headroom, opens the held gate.
fn record_boundary(stage: MaintainStage) {
    if let Some(storage) = WATCHED.with(Cell::get) {
        BOUNDARIES.with(|seen| seen.borrow_mut().push((stage, persisted(storage))));
    }
    if stage != MaintainStage::Headroom {
        drop(BUSY.with(RefCell::take));
    }
}

/// Which gate a Headroom call finds busy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Nothing,
    Pool,
    Shard,
}

/// What a generously funded call from Headroom on a full storage saw.
struct FromHeadroom {
    report: MaintainReport,
    boundaries: Vec<(MaintainStage, MaintainStage)>,
    after: MaintainStage,
}

/// A generously funded call from Headroom on a full storage while `held` is held. The gate opens again at
/// the boundary of the next stage, so the count is Headroom's alone.
fn from_headroom(held: Held) -> Result<FromHeadroom, String> {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(full_storage()));
    set_cursor(storage, MaintainStage::Headroom);
    WATCHED.with(|cell| cell.set(Some(storage)));
    BOUNDARIES.with(|seen| seen.borrow_mut().clear());
    INTERPOSE_BEFORE_STAGE.with(|hook| hook.set(Some(record_boundary)));
    let guard: Option<Box<dyn Any>> = match held {
        Held::Nothing => None,
        Held::Pool => Some(Box::new(storage.live_pool().unwrap().try_lock().unwrap())),
        Held::Shard => Some(Box::new(
            super::attempt_tests::gate(storage).try_lock().unwrap(),
        )),
    };
    BUSY.with(|busy| busy.replace(guard));
    let report = call(storage, 1 << 16);
    drop(BUSY.with(RefCell::take));
    INTERPOSE_BEFORE_STAGE.with(|hook| hook.set(None));
    WATCHED.with(|cell| cell.set(None));
    Ok(FromHeadroom {
        report: report?,
        boundaries: BOUNDARIES.with(|seen| seen.borrow_mut().split_off(0)),
        after: persisted(storage),
    })
}

/// The judgment of a Headroom call that found `held` busy, against its counterpart that found every gate open.
fn judge_busy(held: Held, busy: &FromHeadroom, open: &FromHeadroom) -> Result<(), String> {
    let report = &busy.report;
    if open.report.contended != 0 || open.report.evicted != 1 || !open.report.headroom.done {
        return Err(format!(
            "premise: with every gate open the call from Headroom evicts one victim and counts no busy gate: {:?}",
            open.report
        ));
    }
    if report.started_in != MaintainStage::Headroom || !report.headroom.ran {
        return Err(format!(
            "premise: the call under a held {held:?} gate did not run Headroom first: {report:?}"
        ));
    }
    if report.contended != 1 || report.evicted != 0 || report.headroom.done {
        return Err(format!(
            "a Headroom stage that found the {held:?} gate busy must count one busy attempt, evict              nothing and stay unfinished: {report:?}"
        ));
    }
    let cycle: Vec<(MaintainStage, MaintainStage)> = (0..STAGES)
        .map(|step| after(MaintainStage::Headroom, step))
        .map(|stage| (stage, stage))
        .collect();
    if busy.boundaries != cycle || busy.after != MaintainStage::Expiry {
        return Err(format!(
            "the cursor must move past the stage whose {held:?} gate was busy, so each boundary of the              call finds the cursor on the stage about to run, in cycle order from Headroom, and the call ends              with the cursor on Expiry; boundaries {:?}, cursor after the call {:?}",
            busy.boundaries, busy.after
        ));
    }
    if stages_ran(report) != [true; STAGES] || report.budget_exhausted {
        return Err(format!(
            "the funded call must run the four stages after the busy one: {report:?}"
        ));
    }
    Ok(())
}

/// A funded call from Headroom that finds the pool gate busy counts the attempt in `contended`, evicts
/// nothing, and moves the cursor past Headroom: the next boundary finds it on Fills and the other four stages
/// run. The counterpart with the gate open evicts its victim and counts nothing.
#[test]
fn a_busy_pool_gate_is_counted_and_the_cursor_moves_past_headroom() {
    let verdict = from_headroom(Held::Pool)
        .and_then(|busy| judge_busy(Held::Pool, &busy, &from_headroom(Held::Nothing)?));
    assert_eq!(verdict, Ok(()));
}

/// The same call with the shard gate busy: Headroom selects its victim, the commit finds the gate busy and is
/// counted, nothing is evicted, and the cursor moves past Headroom.
#[test]
fn a_busy_shard_gate_is_counted_and_the_cursor_moves_past_headroom() {
    let verdict = from_headroom(Held::Shard)
        .and_then(|busy| judge_busy(Held::Shard, &busy, &from_headroom(Held::Nothing)?));
    assert_eq!(verdict, Ok(()));
}

/// The counterpart of `every_start_visits_every_stage_in_cycle_order` of `storage::maintain_tests`, whose calls
/// are funded at the minimum: a call funded for the whole cycle, from every starting stage, stops for nothing,
/// runs all five stages and leaves the cursor where it started.
#[test]
fn a_funded_call_runs_every_stage_and_returns_the_cursor_to_its_start_and_from_headroom_to_expiry()
{
    let verdicts: Vec<Result<(), String>> = MaintainStage::ALL
        .into_iter()
        .map(|start| {
            let storage = full_storage();
            set_cursor(&storage, start);
            let report = call(&storage, 1 << 16)?;
            let after = persisted(&storage);
            let expected = match start {
                MaintainStage::Headroom => MaintainStage::Expiry,
                start => start,
            };
            if report.started_in != start
                || stages_ran(&report) != [true; STAGES]
                || report.budget_exhausted
                || report.stopped_by.is_some()
                || after != expected
            {
                return Err(format!(
                    "start {start:?}: a funded call stopped short or moved the cursor to {after:?}: {report:?}"
                ));
            }
            Ok(())
        })
        .collect();
    assert_eq!(verdicts, vec![Ok(()); STAGES]);
}

//! `Storage::maintain` on a closed storage while the maintenance root gate is held or poisoned.
//!
//! From the module documentation of crates/kestrike/src/storage/maintain.rs: "A call on closed
//! storage delegates to [`Storage::close_service`]
//! without taking this module's gate, and the close service never takes it, so `Drained` still follows only
//! actual releases."
//!
//! The scenario builds a live storage with watermarks, publishes two objects and invalidates one, so a
//! retired record is pending. It then puts the maintenance root gate in one of three states: held by the
//! test (`storage.maintain.gate.try_lock()`), poisoned by a stage that panicked under it
//! (`INTERPOSE_BEFORE_STAGE`), or free. It closes admission and calls `Storage::maintain` with a fixed list
//! of allowances until a call completes a pass with no slot held, then finalizes. A twin storage takes the
//! same steps and calls `Storage::close_service` with the same allowances.
//!
//! Judgment: with the root gate held or poisoned, every `maintain` call on the closed storage answers
//! `Ok(Maintained::Closed(_))`, never `Contended` or `Poisoned`, and each answer and each debit equals the
//! twin's `close_service` call for the same allowance. The calls leave the gate as it was, every extent
//! returns to the volume, and finalization answers `Drained` for both twins.
//!
//! Premises: one try of the root gate before the close finds it in the state the test set, an open
//! `maintain` call is refused `Contended` or `Poisoned` by that gate, and a retired slot is pending at the
//! close. The counterpart runs the same steps with the gate free.
//!
//! The fixture is `ready(2)` of `storage/maintain_tests.rs`: an indexed storage of `UNITS` units and 40 slots
//! on one shard whose headroom keeps two units and one slot free. Each run reads its observations into a
//! value and drops the storage before the test asserts.

use super::attempt_tests::invalidate;
use super::budget::{WorkBudget, WorkCounters};
use super::closing::ClosingReport;
use super::lookup_tests::{key, publish};
use super::maintain::{INTERPOSE_BEFORE_STAGE, MaintainError, MaintainStage};
use super::maintain_tests::ready;
use super::owner::Storage;
use super::test_platform::{TestPlatform, finalize};
use super::{Finalization, FinalizeError, GateError, IO_UNIT, Maintained};

/// Units of the volume; each published object spans one.
const UNITS: usize = 16;
/// The allowances of the calls on the closed storage, in order; the last repeats. The first pays the close
/// service's gate attempt and nothing else. The second funds the whole index sweep and the fill service and
/// ends in front of the slot service, so what it reports does not depend on where the index's per-storage
/// hash key put the one mapping. The last funds every pass.
const ALLOWANCES: [usize; 3] = [1, 170, 1 << 16];
/// The most calls a run makes on the closed storage.
const CALLS: usize = 24;

/// What one try of the maintenance root gate finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    Free,
    Held,
    Poisoned,
}

/// Which entry point a run calls on the closed storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caller {
    Maintain,
    CloseService,
}

/// One call on the closed storage: the close service's report, or the text of the answer `maintain` gives in
/// its place, with the steps the call debited by kind and the steps it left.
type Call = (Result<ClosingReport, String>, WorkCounters, usize);

/// What one run observed.
#[derive(Debug, PartialEq, Eq)]
struct Run {
    /// Whether the planted stage panic unwound out of the open call; `None` when the run plants none.
    unwound: Option<bool>,
    /// One try of the root gate before the close.
    gate_before: Gate,
    /// The answer of one open `maintain` call made while the gate was held or poisoned.
    open_call: Option<Result<Maintained, MaintainError>>,
    /// Retired slots the ledger showed at the close.
    retired_at_close: usize,
    calls: Vec<Call>,
    /// The last call completed a pass with no slot held.
    drained: bool,
    /// One try of the root gate after the last call.
    gate_after: Gate,
    /// Free bytes and retired slots the ledger showed after the last call.
    after: (usize, usize),
    finalization: Result<Finalization, FinalizeError>,
}

/// One try of the root gate, released at once when it succeeds.
fn try_gate(storage: &Storage<TestPlatform>) -> Gate {
    match storage.maintain.gate.try_lock() {
        Ok(guard) => {
            guard.release();
            Gate::Free
        }
        Err(GateError::Contended) => Gate::Held,
        Err(GateError::Poisoned) => Gate::Poisoned,
    }
}

/// Makes one open maintenance call whose Certify stage panics under the root gate, and returns whether the
/// panic unwound out of the call.
fn panic_in_a_stage(storage: &Storage<TestPlatform>) -> bool {
    INTERPOSE_BEFORE_STAGE.with(|hook| {
        hook.set(Some(|stage| {
            if stage == MaintainStage::Certify {
                panic!("the scenario's stage panic under the root gate");
            }
        }))
    });
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        storage.maintain(&mut WorkBudget::new(1 << 16))
    }));
    INTERPOSE_BEFORE_STAGE.with(|hook| hook.set(None));
    unwound.is_err()
}

/// Publishes two objects, invalidates one, sets the root gate to `gate`, closes admission and makes the
/// calls through `caller` until one completes a pass with no slot held or one is refused.
fn run(gate: Gate, caller: Caller) -> Run {
    let mut storage = ready(2);
    publish(&storage, key(1), u64::MAX, &[1; 100]);
    publish(&storage, key(2), u64::MAX, &[2; 100]);
    invalidate(&storage, &key(2)).unwrap();
    let unwound = (gate == Gate::Poisoned).then(|| panic_in_a_stage(&storage));
    let guard = (gate == Gate::Held).then(|| storage.maintain.gate.try_lock());
    let gate_before = try_gate(&storage);
    let open_call = (gate != Gate::Free).then(|| storage.maintain(&mut WorkBudget::new(1 << 16)));

    storage.close();
    let ledger = |storage: &Storage<TestPlatform>| {
        let ledger = storage.pool_report().unwrap().ledger.unwrap();
        (ledger.raw.free, ledger.slots.retired)
    };
    let retired_at_close = ledger(&storage).1;
    let mut calls: Vec<Call> = Vec::new();
    let mut drained = false;
    for at in 0..CALLS {
        let mut budget = WorkBudget::new(ALLOWANCES[at.min(ALLOWANCES.len() - 1)]);
        let answer = match caller {
            Caller::Maintain => match storage.maintain(&mut budget) {
                Ok(Maintained::Closed(report)) => Ok(report),
                other => Err(format!("{other:?}")),
            },
            Caller::CloseService => storage.close_service(&mut budget).map_err(|refused| {
                format!("{:?}", Err::<Maintained, _>(MaintainError::Close(refused)))
            }),
        };
        drained =
            matches!(answer, Ok(report) if report.complete && report.blockers.held_slots == 0);
        let refused = answer.is_err();
        calls.push((answer, budget.counters(), budget.remaining()));
        if drained || refused {
            break;
        }
    }
    let gate_after = try_gate(&storage);
    let _ = guard.map(|taken| taken.map(|guard| guard.release()));
    let after = ledger(&storage);
    let finalization = finalize(&mut storage);
    Run {
        unwound,
        gate_before,
        open_call,
        retired_at_close,
        calls,
        drained,
        gate_after,
        after,
        finalization,
    }
}

#[unit_fixture]
/// Runs the twins with the root gate in `gate` and judges the `maintain` twin against the `close_service`
/// twin; `open_call` is the answer an open call must get from that gate.
fn judge(gate: Gate, open_call: Option<Result<Maintained, MaintainError>>) {
    let by_maintain = run(gate, Caller::Maintain);
    let by_close_service = run(gate, Caller::CloseService);
    for run in [&by_maintain, &by_close_service] {
        assert_eq!(
            run.unwound,
            (gate == Gate::Poisoned).then_some(true),
            "premise: the planted stage panic unwound out of the open call"
        );
        assert_eq!(
            run.gate_before, gate,
            "premise: one try of the root gate before the close finds it {gate:?}"
        );
        assert_eq!(
            run.open_call, open_call,
            "premise: that gate refuses an open maintenance call"
        );
        assert!(
            run.retired_at_close > 0,
            "premise: a retired slot is pending at the close: {run:?}"
        );
    }
    for (at, (answer, _, _)) in by_maintain.calls.iter().enumerate() {
        assert!(
            answer.is_ok(),
            "call {at} on closed storage, the root gate {gate:?}, answered {answer:?} in place of the close service's report"
        );
    }
    assert_eq!(
        by_maintain.calls, by_close_service.calls,
        "each call answered and debited what close_service does for the same allowance"
    );
    assert!(
        by_maintain.calls.len() >= ALLOWANCES.len(),
        "the calls ran through every allowance: {:?}",
        by_maintain.calls
    );
    assert!(
        by_maintain.drained,
        "a call completed a pass with no slot held: {:?}",
        by_maintain.calls
    );
    assert_eq!(
        by_maintain.gate_after, gate,
        "the calls left the root gate as it was"
    );
    assert_eq!(
        by_maintain.after,
        (UNITS * IO_UNIT, 0),
        "every extent returned to the volume and no slot stayed retired"
    );
    assert_eq!(
        by_maintain.finalization,
        Ok(Finalization::Drained),
        "the drained storage finalizes"
    );
    assert_eq!(by_maintain, by_close_service, "the twins observed the same");
}

/// The root gate is held by the test from before the close until after the last call.
#[test]
fn a_closed_call_returns_the_close_services_report_while_the_root_gate_is_held() {
    judge(Gate::Held, Some(Err(MaintainError::Contended)));
}

/// A stage that panicked before the close poisoned the root gate.
#[test]
fn a_closed_call_returns_the_close_services_report_while_the_root_gate_is_poisoned() {
    judge(Gate::Poisoned, Some(Err(MaintainError::Poisoned)));
}

/// The counterpart: the same steps with the root gate free.
#[test]
fn a_closed_call_returns_the_close_services_report_with_the_root_gate_free() {
    judge(Gate::Free, None);
}

//! `Storage::maintain` with an allowance below, and at, `maintain_minimum()`.
//!
//! An allowance of zero or less than `maintain_minimum()` refuses before the root gate
//! with nothing debited and no cursor moved. Of `MaintainError`, `NotLive`, `NotConfigured` and
//! `BudgetExhausted` change nothing and debit nothing; `Contended` and `Poisoned` debit the root gate
//! attempt only.
//!
//! Every history runs on its own open storage with watermarks, `ready(2)` of `storage::maintain_tests`:
//! one shard whose headroom keeps two free units and one free slot. A history records, for each call, the
//! refusal or the open report, the budget before and
//! after (`remaining()` and `counters()`) and the persistent stage cursor before and after; the storage is
//! dropped and only then is the record judged.
//!
//! - The gate free: allowances of zero, one and `maintain_minimum() - 1` are each refused
//!   `BudgetExhausted` with the budget and the cursor as they were, and the gate is still free afterwards.
//! - The gate held by the test: the same three allowances are each refused `BudgetExhausted`, never
//!   `Contended`, with the budget and the cursor as they were. Counterpart in the same history: an allowance of
//!   exactly the minimum under the held gate is refused `Contended` and debits the one root gate attempt,
//!   which shows the gate was held and that only a funded call reaches it.
//! - The minimum: five calls of exactly `maintain_minimum()` each return an open report that started in
//!   the stage the cursor stood in and ran that stage, and each debits the budget.

use std::sync::atomic::Ordering;

use super::Maintained;
use super::budget::{WorkBudget, WorkCounters};
use super::maintain::{MaintainError, MaintainReport, MaintainStage};
use super::maintain_tests::ready;
use super::owner::Storage;
use super::test_platform::TestPlatform;

/// What a budget shows: the steps left and the steps spent by kind.
type Spent = (usize, WorkCounters);

#[unit_fixture]
fn spent(budget: &WorkBudget) -> Spent {
    (budget.remaining(), budget.counters())
}

#[unit_fixture]
fn cursor(storage: &Storage<TestPlatform>) -> usize {
    storage.maintain.stage.load(Ordering::Relaxed)
}

/// One call of `maintain` on an allowance of `allowance` steps.
#[derive(Debug, PartialEq)]
struct Call {
    allowance: usize,
    /// The refusal, or the open report; a closing answer counts as no report.
    answer: Result<Option<MaintainReport>, MaintainError>,
    budget: (Spent, Spent),
    cursor: (usize, usize),
}

#[unit_fixture]
fn call(storage: &Storage<TestPlatform>, allowance: usize) -> Call {
    let mut budget = WorkBudget::new(allowance);
    let before = (spent(&budget), cursor(storage));
    let answer = storage
        .maintain(&mut budget)
        .map(|maintained| match maintained {
            Maintained::Open(report) => Some(report),
            _ => None,
        });
    Call {
        allowance,
        answer,
        budget: (before.0, spent(&budget)),
        cursor: (before.1, cursor(storage)),
    }
}

#[unit_fixture]
/// The call the property promises for an allowance below the minimum on a cursor at `stage`: refused
/// `BudgetExhausted`, the budget whole and the cursor where it stood.
fn refused_whole(allowance: usize, stage: usize) -> Call {
    let whole = (allowance, WorkCounters::default());
    Call {
        allowance,
        answer: Err(MaintainError::BudgetExhausted),
        budget: (whole, whole),
        cursor: (stage, stage),
    }
}

#[unit_fixture]
/// The allowances below `minimum`: zero, one and one short of the minimum.
fn short_of(minimum: usize) -> [usize; 3] {
    assert!(
        minimum > 2,
        "premise: the minimum leaves room for three distinct short allowances, got {minimum}"
    );
    [0, 1, minimum - 1]
}

#[test]
fn below_the_minimum_a_call_is_refused_with_the_gate_free_and_nothing_moves() {
    let storage = ready(2);
    let minimum = storage.maintain_minimum();
    let stage = cursor(&storage);
    let calls: Vec<Call> = short_of(minimum)
        .into_iter()
        .map(|allowance| call(&storage, allowance))
        .collect();
    let gate_free = storage
        .maintain
        .gate
        .try_lock()
        .map(|guard| guard.release())
        .is_ok();
    drop(storage);

    let promised: Vec<Call> = short_of(minimum)
        .into_iter()
        .map(|allowance| refused_whole(allowance, stage))
        .collect();
    assert_eq!(
        calls, promised,
        "an allowance below the minimum ({minimum}) is refused BudgetExhausted with nothing \
         debited and no cursor moved"
    );
    assert!(
        gate_free,
        "a call refused below the minimum leaves the root gate free"
    );
}

#[test]
fn below_the_minimum_a_call_is_refused_before_it_tries_the_held_gate() {
    let storage = ready(2);
    let minimum = storage.maintain_minimum();
    let stage = cursor(&storage);
    let guard = storage
        .maintain
        .gate
        .try_lock()
        .expect("premise: the test takes the free root gate");
    let calls: Vec<Call> = short_of(minimum)
        .into_iter()
        .map(|allowance| call(&storage, allowance))
        .collect();
    let funded = call(&storage, minimum);
    guard.release();
    drop(storage);

    let promised: Vec<Call> = short_of(minimum)
        .into_iter()
        .map(|allowance| refused_whole(allowance, stage))
        .collect();
    assert_eq!(
        calls, promised,
        "under a held root gate an allowance below the minimum ({minimum}) is refused \
         BudgetExhausted before the gate attempt, never Contended, with nothing debited and no cursor moved"
    );
    let one_attempt = WorkCounters {
        coordination_attempts: 1,
        ..WorkCounters::default()
    };
    assert_eq!(
        funded,
        Call {
            allowance: minimum,
            answer: Err(MaintainError::Contended),
            budget: (
                (minimum, WorkCounters::default()),
                (minimum - 1, one_attempt)
            ),
            cursor: (stage, stage),
        },
        "under the same held gate the minimum reaches the gate: Contended, the root gate attempt \
         debited and nothing else"
    );
}

/// Whether `report` says stage `stage` ran.
fn ran(report: &MaintainReport, stage: MaintainStage) -> bool {
    match stage {
        MaintainStage::Fills => report.fills.ran,
        MaintainStage::Certify => report.certify.ran,
        MaintainStage::Reclaim => report.reclaim.ran,
        MaintainStage::Expiry => report.expiry.ran,
        MaintainStage::Headroom => report.headroom.ran,
    }
}

#[test]
fn exactly_the_minimum_runs_the_stage_the_cursor_stands_in() {
    let storage = ready(2);
    let minimum = storage.maintain_minimum();
    let calls: Vec<Call> = (0..MaintainStage::ALL.len())
        .map(|_| call(&storage, minimum))
        .collect();
    drop(storage);

    for (at, made) in calls.iter().enumerate() {
        let stood = MaintainStage::ALL[made.cursor.0];
        let started = made.answer.as_ref().map(|report| {
            report
                .as_ref()
                .map(|report| (report.started_in, ran(report, stood)))
        });
        assert_eq!(
            started,
            Ok(Some((stood, true))),
            "call {at} on exactly the minimum ({minimum}) runs the stage the cursor stands in: \
             {made:?}"
        );
        assert!(
            made.budget.1.0 < minimum && made.budget.1.1.coordination_attempts >= 1,
            "call {at} on the minimum takes the root gate and debits its attempt: {made:?}"
        );
    }
}

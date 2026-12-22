//! Eligible-to-return and actually-returned are separate
//! observations. An eligible slot waits after a refused service call and after a funded call with
//! no new certification (`Storage::service` and `Storage::service_minimum` in storage/release.rs).
//!
//! One heap-backed storage of four slots per run (`grace_tests::storage`). A resident is handed
//! off, its lease dropped and the resident retired, so the slot is Retired with its anchor as the
//! one counted reference and no reader pinned.
//!
//! - `a_call_one_step_below_the_minimum_is_refused_and_the_eligible_slot_waits`: a certification
//!   pass covers the retirement era, so the slot is eligible to return. `Storage::service` with
//!   `service_minimum() - 1` steps ends `Err(ServiceError::BudgetExhausted)` with the budget
//!   untouched, and the slot is still Retired, still anchored and still counted retired by the
//!   ledger. The next call with exactly `service_minimum()` steps releases the anchor and returns
//!   the slot.
//! - `a_funded_call_returns_the_eligible_slot`: the control. The same steps without the refused
//!   call: the first call, funded with `service_minimum()`, returns the slot.
//! - `a_funded_call_before_the_certificate_leaves_the_slot_and_the_one_after_returns_it`: the
//!   certification clause. A funded call before any pass certified the retirement era holds the
//!   slot; after `certify` the next funded call returns it.
//!
//! Each test reads its observations into plain values inside `run`, lets the storage go, and
//! asserts afterwards, premises first, so a failure ends in the test's own result line.

use super::budget::WorkBudget;
use super::grace::ERA_FIRST;
use super::grace_tests::{SLOTS, certified, certify, handoff, refs, retire_era, storage};
use super::release::{SERVICE_MINIMUM, ServiceError, ServiceReport};
use super::service_tests::state;
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::{RetireOutcome, Storage};

/// What a test can see of the retired slot between two calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    state: SlotState,
    /// The slot's reference count: the anchor is the one reference of a retired slot no reader
    /// holds.
    refs: usize,
    /// Slots the pool ledger counts retired.
    ledger_retired: usize,
    /// `Outstanding::pending`: retired slots and unserviced abandonment marks.
    pending: usize,
}

/// The slot while it waits: Retired, anchored, counted.
const WAITING: Slot = Slot {
    state: SlotState::Retired,
    refs: 1,
    ledger_retired: 1,
    pending: 1,
};

/// The slot once service returned it.
const RETURNED: Slot = Slot {
    state: SlotState::Free,
    refs: 0,
    ledger_retired: 0,
    pending: 0,
};

#[unit_fixture]
fn slot_at(storage: &Storage<TestPlatform>, slot: usize) -> Slot {
    Slot {
        state: state(storage, slot),
        refs: refs(storage, slot),
        ledger_retired: storage.pool_report().unwrap().ledger.unwrap().slots.retired,
        pending: storage.outstanding().pending,
    }
}

/// One service call with `steps` steps: its result and what the budget had left.
fn serve(
    storage: &Storage<TestPlatform>,
    steps: usize,
) -> (Result<ServiceReport, ServiceError>, usize) {
    let mut budget = WorkBudget::new(steps);
    let result = storage.service(&mut budget);
    (result, budget.remaining())
}

/// A storage with one retired slot nothing but its anchor holds, and that slot's index.
fn retired() -> (Storage<TestPlatform>, usize, RetireOutcome) {
    let storage = storage(SLOTS, 2);
    let (slot, outcome) = {
        let (resident, lease) = handoff(&storage, &[7; 20]);
        let slot = resident.id().slot_index();
        drop(lease);
        (slot, resident.retire())
    };
    (storage, slot, outcome)
}

/// The premises every case rests on, read before the first service call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Premises {
    outcome: RetireOutcome,
    retire_era: u64,
    minimum: usize,
    before: Slot,
}

#[unit_fixture]
fn premises(storage: &Storage<TestPlatform>, slot: usize, outcome: RetireOutcome) -> Premises {
    Premises {
        outcome,
        retire_era: retire_era(storage, slot),
        minimum: storage.service_minimum(),
        before: slot_at(storage, slot),
    }
}

#[unit_fixture]
fn assert_premises(premises: Premises) {
    assert_eq!(
        premises.outcome,
        RetireOutcome::Recorded,
        "premise: the retirement is recorded"
    );
    assert_eq!(
        premises.retire_era, ERA_FIRST,
        "premise: the slot retired in the first era"
    );
    assert_eq!(
        premises.before, WAITING,
        "premise: the slot is Retired, anchored and counted before any service call"
    );
    // The visit bounds are what the refused budget lacks: with none, `service_minimum() - 1`
    // would lie below the fixed part too and say nothing about the bounds.
    assert!(
        premises.minimum > SERVICE_MINIMUM,
        "premise: service_minimum() {} adds visit bounds to the fixed part {SERVICE_MINIMUM}",
        premises.minimum
    );
}

/// The refused call and the funded one after it.
#[derive(Debug)]
struct Refused {
    premises: Premises,
    certified: u64,
    short: (Result<ServiceReport, ServiceError>, usize),
    after_short: Slot,
    funded: (Result<ServiceReport, ServiceError>, usize),
    after_funded: Slot,
    clear: bool,
}

#[unit_fixture]
fn run_refused() -> Refused {
    let (storage, slot, outcome) = retired();
    let premises = premises(&storage, slot, outcome);
    let _ = certify(&storage);
    let certified = certified(&storage);
    let short = serve(&storage, premises.minimum - 1);
    let after_short = slot_at(&storage, slot);
    let funded = serve(&storage, premises.minimum);
    let after_funded = slot_at(&storage, slot);
    let clear = storage.outstanding().is_clear();
    Refused {
        premises,
        certified,
        short,
        after_short,
        funded,
        after_funded,
        clear,
    }
}

#[test]
fn a_call_one_step_below_the_minimum_is_refused_and_the_eligible_slot_waits() {
    let seen = run_refused();
    assert_premises(seen.premises);
    assert!(
        seen.premises.retire_era < seen.certified,
        "premise: the certificate {} covers the retirement era {}, so the slot is eligible",
        seen.certified,
        seen.premises.retire_era
    );

    // The named check: one step below the minimum the call is refused, nothing is debited and
    // the eligible slot stays allocated.
    let (result, remaining) = seen.short;
    assert_eq!(
        result,
        Err(ServiceError::BudgetExhausted),
        "a call with service_minimum() - 1 steps is refused"
    );
    assert_eq!(
        remaining,
        seen.premises.minimum - 1,
        "the refused call debits nothing"
    );
    assert_eq!(
        seen.after_short, WAITING,
        "the eligible slot stays allocated after the refused call"
    );

    // The next call, funded with exactly the minimum, returns it.
    let (result, _) = seen.funded;
    let report = result.expect("a call with service_minimum() steps is funded");
    assert_eq!(
        (report.released, report.serviced, report.held),
        (1, 1, 0),
        "{report:?}"
    );
    assert_eq!(seen.after_funded, RETURNED);
    assert!(seen.clear);
}

#[test]
fn a_funded_call_returns_the_eligible_slot() {
    let (premises, certified, funded, after_funded, clear) = {
        let (storage, slot, outcome) = retired();
        let premises = premises(&storage, slot, outcome);
        let _ = certify(&storage);
        let certified = certified(&storage);
        let funded = serve(&storage, premises.minimum);
        let after_funded = slot_at(&storage, slot);
        let clear = storage.outstanding().is_clear();
        (premises, certified, funded, after_funded, clear)
    };
    assert_premises(premises);
    assert!(premises.retire_era < certified);

    let (result, remaining) = funded;
    let report = result.expect("a call with service_minimum() steps is funded");
    assert_eq!(
        (report.released, report.serviced, report.held),
        (1, 1, 0),
        "{report:?}"
    );
    assert!(
        remaining < premises.minimum,
        "a funded call debits its work"
    );
    assert_eq!(after_funded, RETURNED);
    assert!(clear);
}

#[test]
fn a_funded_call_before_the_certificate_leaves_the_slot_and_the_one_after_returns_it() {
    let (premises, uncertified, early, after_early, certified, late, after_late, clear) = {
        let (storage, slot, outcome) = retired();
        let premises = premises(&storage, slot, outcome);
        let uncertified = certified(&storage);
        let early = serve(&storage, premises.minimum);
        let after_early = slot_at(&storage, slot);
        let _ = certify(&storage);
        let certified = certified(&storage);
        let late = serve(&storage, premises.minimum);
        let after_late = slot_at(&storage, slot);
        let clear = storage.outstanding().is_clear();
        (
            premises,
            uncertified,
            early,
            after_early,
            certified,
            late,
            after_late,
            clear,
        )
    };
    assert_premises(premises);
    assert!(
        uncertified <= premises.retire_era,
        "premise: no certificate covers the retirement era {} yet (certified {uncertified})",
        premises.retire_era
    );

    // Funded, with no certificate over the retirement era: the slot is visited and held.
    let (result, _) = early;
    let report = result.expect("a call with service_minimum() steps is funded");
    assert_eq!(
        (report.released, report.serviced, report.held),
        (0, 0, 1),
        "{report:?}"
    );
    assert_eq!(
        after_early, WAITING,
        "a funded call with no new certification leaves the slot allocated"
    );

    assert!(premises.retire_era < certified);
    let (result, _) = late;
    let report = result.expect("a call with service_minimum() steps is funded");
    assert_eq!(
        (report.released, report.serviced, report.held),
        (1, 1, 0),
        "{report:?}"
    );
    assert_eq!(after_late, RETURNED);
    assert!(clear);
}

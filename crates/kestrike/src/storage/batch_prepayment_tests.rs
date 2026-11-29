//! A budget that cannot pay either prepayment of a batch lookup, one comparison per slot check and
//! then one update per result write, refuses `BatchError::BudgetExhausted` with the outputs untouched.
//!
//! For every width `n` from 1 to `BatchMax` the scenario publishes `n` records, so each key would be a hit,
//! and calls `Registration::lookup_batch` on `n` empty slots three times: with `n - 1` steps (short of the
//! slot checks), with `2n - 1` steps (short of the result writes) and with exactly `2n` steps. The two short
//! calls must refuse with every output still empty and with the lease and registration reports as they were;
//! the exact call must return `Ok(())` with every slot `Err(LookupError::Contended)`. A last call with a
//! generous budget shows that the same keys and slots yield a lease each once the budget pays.

use super::Registration;
use super::batch::{BatchError, BatchSlot};
use super::batch_tests::{key, publish, ready};
use super::budget::WorkBudget;
use super::lease::LeaseReport;
use super::lookup::LookupError;
use super::owner::Storage;
use super::publish_tests::{BATCH_MAX, RETRIES};
use super::register::RegistrationReport;
use super::test_platform::TestPlatform;
use crate::index::Key;

/// A deadline 100 seconds into the engine's nanosecond timeline.
const DEADLINE: u64 = 100 * 1_000_000_000;

/// What one output slot holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Empty,
    Lease,
    Refused(LookupError),
}

/// What one call left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Call {
    result: Result<(), BatchError>,
    slots: Vec<Slot>,
    /// The budget's steps after the call.
    remaining: usize,
    /// The engine's lease figures and the reader's record after the call.
    leases: LeaseReport,
    reader: RegistrationReport,
}

/// The four calls of one width, and the reports before the first.
#[derive(Debug)]
struct Observed {
    before: (LeaseReport, RegistrationReport),
    short_of_checks: Call,
    short_of_writes: Call,
    exact: Call,
    generous: Call,
}

fn slots(outputs: &[BatchSlot<'_, TestPlatform>]) -> Vec<Slot> {
    outputs
        .iter()
        .map(|slot| match slot {
            None => Slot::Empty,
            Some(Ok(_)) => Slot::Lease,
            Some(Err(error)) => Slot::Refused(*error),
        })
        .collect()
}

/// The engine's lease figures and the reader's record.
fn reports(
    storage: &Storage<TestPlatform>,
    reader: &Registration<'_, TestPlatform>,
) -> (LeaseReport, RegistrationReport) {
    (
        storage.lease_report().unwrap(),
        storage.registration_report(reader.index()).unwrap(),
    )
}

/// One `lookup_batch` of `keys` into `outputs` under a budget of `steps` steps.
fn call<'s>(
    storage: &'s Storage<TestPlatform>,
    reader: &mut Registration<'s, TestPlatform>,
    keys: &[Key],
    outputs: &mut [BatchSlot<'s, TestPlatform>],
    steps: usize,
) -> Call {
    let mut budget = WorkBudget::new(steps);
    let result = reader.lookup_batch(keys, outputs, RETRIES, &mut budget);
    let (leases, record) = reports(storage, reader);
    Call {
        result,
        slots: slots(outputs),
        remaining: budget.remaining(),
        leases,
        reader: record,
    }
}

/// Runs the four calls on `n` published keys and `n` empty slots.
fn observe(n: usize) -> Observed {
    let storage = ready();
    storage.platform.ticks(&[Some(1)]);
    let keys: Vec<Key> = (0..n as u8).map(|i| key(0x21 + i)).collect();
    for k in &keys {
        publish(&storage, *k, DEADLINE, &[k[0]; 24]);
    }
    let mut reader = storage.register().unwrap();
    let before = reports(&storage, &reader);
    let mut outputs: Vec<BatchSlot<'_, TestPlatform>> =
        std::iter::repeat_with(|| None).take(n).collect();
    let short_of_checks = call(&storage, &mut reader, &keys, &mut outputs, n - 1);
    let short_of_writes = call(&storage, &mut reader, &keys, &mut outputs, 2 * n - 1);
    let exact = call(&storage, &mut reader, &keys, &mut outputs, 2 * n);
    // The exact call filled the slots, so the generous call takes fresh ones.
    let mut fresh: Vec<BatchSlot<'_, TestPlatform>> =
        std::iter::repeat_with(|| None).take(n).collect();
    let generous = call(&storage, &mut reader, &keys, &mut fresh, 1024);
    drop(fresh);
    drop(outputs);
    drop(reader);
    Observed {
        before,
        short_of_checks,
        short_of_writes,
        exact,
        generous,
    }
}

/// A budget one step short of the slot checks, and one a step short of the result writes, refuses
/// `BudgetExhausted` with every output empty and no lease, credit or interval taken.
#[test]
fn a_budget_short_of_either_prepayment_refuses_with_every_output_untouched() {
    for n in 1..=BATCH_MAX {
        let seen = observe(n);
        let (leases, reader) = seen.before;
        for (short, steps) in [
            (&seen.short_of_checks, n - 1),
            (&seen.short_of_writes, 2 * n - 1),
        ] {
            assert_eq!(
                (short.result, &short.slots),
                (Err(BatchError::BudgetExhausted), &vec![Slot::Empty; n]),
                "width {n}, {steps} steps: the batch must refuse with its outputs untouched"
            );
            assert_eq!(
                (short.leases, short.reader),
                (leases, reader),
                "width {n}, {steps} steps: a refused batch took a lease, a credit or an interval"
            );
            assert_eq!(
                reader.intervals, 0,
                "premise: no interval before the first call"
            );
        }
    }
}

/// The sibling: exactly `2n` steps pay both prepayments, and the batch returns `Ok(())` with every slot
/// `Err(Contended)`, written through the prepaid result writes, still with no lease and no interval. With a
/// generous budget the same keys yield one lease each, so the short calls refused work that was there.
#[test]
fn a_budget_of_exactly_both_prepayments_fills_every_slot_contended() {
    for n in 1..=BATCH_MAX {
        let seen = observe(n);
        let exact = &seen.exact;
        assert_eq!(
            (exact.result, &exact.slots, exact.remaining),
            (Ok(()), &vec![Slot::Refused(LookupError::Contended); n], 0),
            "width {n}: {} steps pay the slot checks and the result writes and nothing else",
            2 * n
        );
        assert_eq!(
            (exact.leases, exact.reader),
            seen.before,
            "width {n}: a Contended fill took nothing"
        );
        let generous = &seen.generous;
        assert_eq!(
            (generous.result, &generous.slots),
            (Ok(()), &vec![Slot::Lease; n]),
            "premise: width {n}: every key is a hit once the budget pays"
        );
        assert_eq!(
            generous.reader.intervals, n as u64,
            "premise: width {n}: one interval per element"
        );
    }
}

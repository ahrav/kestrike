//! A lookup's hash pass at every allowance from zero to a hit's cost.
//!
//! The tests count hash passes with `crate::index::DERIVATIONS` around `Registration::lookup` of a
//! published key. Below `GUARD_STEPS` the lookup is refused `Contended` with the budget untouched, no
//! interval pinned and no pass. At `GUARD_STEPS`, which is short of `GUARD_STEPS + HASH_CHARGE`, it
//! pins, pays the bundle, is refused `Contended` and still makes no pass. From
//! `GUARD_STEPS + HASH_CHARGE` on it makes exactly one pass and the budget's counters show the hash
//! charge once, also when the lookup takes several attempts.

use std::cell::Cell;
use std::rc::Rc;

use super::budget::{WorkBudget, WorkCounters};
use super::lookup::{GUARD_STEPS, INTERPOSE, LookupError, Pause};
use super::lookup_tests::{paused, pinned, replace};
use super::owner::Storage;
use super::prepare_tests::{HIT, key, publish, ready};
use super::test_platform::TestPlatform;
use super::{AllocationId, Registration};
use crate::index::{DERIVATIONS, HASH_CHARGE, Key};

/// A deadline 100 seconds into the engine's nanosecond timeline, far past
/// every sample these tests queue.
const DEADLINE: u64 = 100 * 1_000_000_000;
/// The published key, alone in its bucket under the spreading seam of
/// `prepare_tests::ready`.
const PRESENT: u8 = 0xA1;

/// A fresh storage with [`PRESENT`] published, so no credit, visited bit or
/// interval of an earlier allowance changes what the next one pays.
fn published() -> (Storage<TestPlatform>, AllocationId) {
    let storage = ready();
    storage.platform.ticks(&[Some(1)]);
    let id = publish(&storage, key(PRESENT), DEADLINE, &[PRESENT; 24]);
    (storage, id)
}

/// Hash passes on this thread since the last call. Publishing derives too,
/// so each test clears the count right before the lookup it measures.
fn passes() -> usize {
    DERIVATIONS.with(|count| count.replace(0))
}

fn intervals(storage: &Storage<TestPlatform>, reader: &Registration<'_, TestPlatform>) -> u64 {
    storage
        .registration_report(reader.index())
        .unwrap()
        .intervals
}

fn spent(counters: &WorkCounters) -> usize {
    counters.comparisons
        + counters.coordination_attempts
        + counters.visits
        + counters.updates
        + counters.hashes
}

/// What one lookup of [`PRESENT`] at `allowance` did, read from the three
/// places: the budget, the registration's interval count and
/// the thread's count of hash passes.
struct Observed {
    outcome: Result<Key, LookupError>,
    remaining: usize,
    counters: WorkCounters,
    /// Protected intervals the lookup entered.
    entered: u64,
    /// Whether an interval was still pinned after the call.
    left_pinned: bool,
    /// Hash passes the call made in all.
    passes: usize,
    /// Hash passes made when the call reached its first sequence load, after
    /// the pin; `None` when the call never got there.
    passes_at_snapshot: Option<usize>,
}

fn observe(allowance: usize, retries: usize) -> Observed {
    let (storage, _) = published();
    let mut reader = storage.register().unwrap();
    let before = intervals(&storage, &reader);
    let seen = Rc::new(Cell::new(None));
    let record = Rc::clone(&seen);
    INTERPOSE.with(|hook| {
        hook.set(Some((
            Pause::Snapshot,
            Box::new(move || record.set(Some(DERIVATIONS.with(Cell::get)))),
        )));
    });
    let mut budget = WorkBudget::new(allowance);
    passes();
    let outcome = reader
        .lookup(&key(PRESENT), retries, &mut budget)
        .map(|lease| *lease.key());
    let made = passes();
    // A call refused before its pin leaves the hook armed; disarm it.
    INTERPOSE.with(|hook| drop(hook.take()));
    let observed = Observed {
        outcome,
        remaining: budget.remaining(),
        counters: budget.counters(),
        entered: intervals(&storage, &reader) - before,
        left_pinned: pinned(&storage, &reader).is_some(),
        passes: made,
        passes_at_snapshot: seen.get(),
    };
    // The budget's own invariant, at every allowance: what was not spent
    // remains.
    assert_eq!(
        spent(&observed.counters) + observed.remaining,
        allowance,
        "{allowance}"
    );
    assert!(!observed.left_pinned, "{allowance}");
    observed
}

/// The baseline: one unit separates the guard
/// bundle from the bundle plus the hash charge, so the stepped allowances
/// below reach the single value that is short of the second and not of the
/// first.
#[test]
fn the_guard_bundle_and_the_hash_charge_are_the_baseline_values() {
    assert_eq!(GUARD_STEPS, 6);
    assert_eq!(HASH_CHARGE, 1);
    const { assert!(GUARD_STEPS + HASH_CHARGE < HIT) };
}

/// Below the guard bundle the lookup is refused `Contended` with the budget
/// untouched, no interval pinned and no hash pass.
#[test]
fn an_allowance_short_of_the_guard_bundle_pins_nothing_and_hashes_nothing() {
    for allowance in 0..GUARD_STEPS {
        let seen = observe(allowance, 3);
        assert_eq!(seen.outcome, Err(LookupError::Contended), "{allowance}");
        assert_eq!(seen.remaining, allowance, "{allowance}");
        assert_eq!(spent(&seen.counters), 0, "{allowance}");
        assert_eq!(seen.entered, 0, "{allowance}");
        assert_eq!(seen.passes_at_snapshot, None, "{allowance}");
        assert_eq!(seen.passes, 0, "{allowance}");
    }
}

/// An allowance that covers the guard bundle and is
/// short of the bundle plus the hash charge pins, pays the bundle, and is
/// refused `Contended` without one hash pass: none before the pin, where the
/// `GUARD_STEPS + HASH_CHARGE` check in `Registration::reserve` keeps the
/// unpaid derivation out, and none after it, where the paid route finds the
/// budget empty.
#[test]
fn an_allowance_short_of_the_bundle_plus_the_hash_charge_derives_no_route() {
    for allowance in GUARD_STEPS..GUARD_STEPS + HASH_CHARGE {
        let seen = observe(allowance, 3);
        assert_eq!(seen.outcome, Err(LookupError::Contended), "{allowance}");
        assert_eq!(seen.entered, 1, "{allowance}: the lookup pins once");
        assert_eq!(
            seen.passes_at_snapshot,
            Some(0),
            "{allowance}: a route was derived before the pin on a budget that cannot pay the pass"
        );
        assert_eq!(seen.passes, 0, "{allowance}: the call hashed");
        assert_eq!(seen.counters.hashes, 0, "{allowance}");
        assert_eq!(seen.counters.comparisons, 3, "{allowance}");
        assert_eq!(seen.counters.updates, 3, "{allowance}");
        assert_eq!(seen.counters.visits, 0, "{allowance}");
        assert_eq!(seen.counters.coordination_attempts, 0, "{allowance}");
        assert_eq!(seen.remaining, allowance - GUARD_STEPS, "{allowance}");
    }
}

/// The counterpart: the same steps on a budget that can pay the pass. From
/// `GUARD_STEPS + HASH_CHARGE` up to a hit's cost the lookup makes exactly
/// one pass, makes it before the pin, and the budget shows the hash charge
/// once. Only the hit's whole cost returns the lease.
#[test]
fn an_allowance_that_can_pay_the_pass_makes_it_once_before_the_pin() {
    for allowance in GUARD_STEPS + HASH_CHARGE..=HIT {
        let seen = observe(allowance, 3);
        assert_eq!(seen.entered, 1, "{allowance}");
        assert_eq!(seen.passes_at_snapshot, Some(1), "{allowance}");
        assert_eq!(seen.passes, 1, "{allowance}");
        assert_eq!(seen.counters.hashes, HASH_CHARGE, "{allowance}");
        assert!(seen.counters.comparisons >= 3, "{allowance}");
        assert!(seen.counters.updates >= 3, "{allowance}");
        if allowance < HIT {
            assert_eq!(seen.outcome, Err(LookupError::Contended), "{allowance}");
        } else if !cfg!(miri) {
            // A weak compare-exchange fails spuriously under Miri, and each
            // failure costs one coordination attempt more than `HIT` holds.
            assert_eq!(seen.outcome, Ok(key(PRESENT)), "{allowance}");
            assert_eq!(seen.remaining, 0, "{allowance}");
        }
    }
}

/// A lookup that takes two attempts still makes one pass and pays the hash
/// charge once: a replacement published while the first attempt waits before
/// its reservation moves the shard, and the second attempt returns the
/// replacement on the route the first one used. The replacement's own
/// passes are another thread's and are not in this thread's count.
#[test]
fn a_lookup_of_several_attempts_makes_one_pass_and_pays_it_once() {
    let (storage, old) = published();
    let mut reader = storage.register().unwrap();
    let before = intervals(&storage, &reader);
    let new = std::sync::Mutex::new(None);
    let mut budget = WorkBudget::new(1024);
    passes();
    let lease = paused(
        &storage,
        Pause::Retain,
        |storage| {
            *new.lock().unwrap() =
                Some(replace(storage, key(PRESENT), DEADLINE, &[PRESENT ^ 0xFF; 24]).id);
        },
        || reader.lookup(&key(PRESENT), 2, &mut budget).unwrap(),
    );
    let made = passes();
    let new = new.lock().unwrap().unwrap();
    assert_ne!(new, old);
    assert_eq!(
        lease.id(),
        new,
        "the second attempt returns the replacement"
    );
    assert_eq!(made, 1);
    assert_eq!(budget.counters().hashes, HASH_CHARGE);
    assert!(
        spent(&budget.counters()) > HIT,
        "two attempts cost more than a hit's one"
    );
    drop(lease);
    assert_eq!(intervals(&storage, &reader) - before, 1);
    assert_eq!(pinned(&storage, &reader), None);
}

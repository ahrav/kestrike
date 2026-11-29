//! The service pass releases a slot's anchor if its retirement era
//! lies below the certified era, and otherwise reports the anchor not yet
//! releasable. Each test publishes one object on a fresh storage, drops its
//! only lease and retires it, so the anchor is the slot's only hold when the
//! first service call sights it. Funded `Storage::service` calls made before a
//! certification pass that began after the retirement report the slot held,
//! release no anchor and leave the slot's count at 1, the record `Retired`
//! when the retirement was recorded and still `Resident` when it was parked;
//! the first service call after a covering pass releases the anchor and
//! returns the slot.
//!
//! The runs differ in how the retirement was recorded (with the gate free, or
//! parked under a held gate), in whether a certification pass completed before
//! the retirement, and in whether a registered reader was pinned before it.
//! Everything runs on one thread. A run reads what it saw into plain values,
//! lets its storage go and only then is compared with the expected log, so a
//! failed check ends in the test's own result line.

use super::grace::ERA_FIRST;
use super::grace_tests::{SLOTS, certified, certify, handoff, refs, retire_era, service, storage};
use super::owner::Storage;
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::{Resident, RetireOutcome, SlotIndex};

/// How a run records its retirement and what precedes it.
#[derive(Clone, Copy)]
struct Shape {
    /// The retirement runs while the test holds the pool gate, so it parks.
    parked: bool,
    /// One certification pass completes before the retirement.
    early_pass: bool,
    /// A registered reader's interval starts before the retirement and ends
    /// after two certification passes.
    pinned: bool,
}

/// One step as the test saw it after the step returned.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    step: &'static str,
    /// The service call's `(held, released, serviced)`, for a service step.
    pass: Option<(usize, usize, usize)>,
    /// The pass's certified era, for a certification step.
    pass_certified: Option<u64>,
    /// The slot's count.
    refs: usize,
    state: Option<SlotState>,
    /// The storage's certified era.
    certified: u64,
}

/// What a run reports once its storage is gone.
#[derive(Debug, PartialEq, Eq)]
struct Run {
    outcome: RetireOutcome,
    /// The era the retirement stamped on the slot.
    stamp: u64,
    log: Vec<Seen>,
    /// Nothing is outstanding on the storage at the end.
    clear: bool,
}

/// Appends what the storage shows for `slot` after `step`.
fn see(
    storage: &Storage<TestPlatform>,
    slot: usize,
    log: &mut Vec<Seen>,
    step: &'static str,
    pass: Option<(usize, usize, usize)>,
    pass_certified: Option<u64>,
) {
    log.push(Seen {
        step,
        pass,
        pass_certified,
        refs: refs(storage, slot),
        state: storage.slot_state(SlotIndex(slot)).map(|(state, _)| state),
        certified: certified(storage),
    });
}

/// One funded service call, logged as `step`.
fn serve(storage: &Storage<TestPlatform>, slot: usize, log: &mut Vec<Seen>, step: &'static str) {
    let pass = service(storage);
    let counts = (pass.held, pass.released, pass.serviced);
    see(storage, slot, log, step, Some(counts), None);
}

/// One certification call funded to complete its pass, logged as `step`.
fn pass(storage: &Storage<TestPlatform>, slot: usize, log: &mut Vec<Seen>, step: &'static str) {
    let pass = certify(storage).certified;
    see(storage, slot, log, step, None, pass);
}

/// Retires `resident`, under a held pool gate when `parked`.
fn retire(
    storage: &Storage<TestPlatform>,
    resident: Resident<'_, TestPlatform>,
    parked: bool,
) -> RetireOutcome {
    if parked {
        let live = storage.live_pool().unwrap();
        let held = live.lock().unwrap();
        let outcome = resident.retire();
        drop(held);
        outcome
    } else {
        resident.retire()
    }
}

/// Runs `shape` on a storage of [`SLOTS`] slots and two registration records.
fn run(shape: Shape) -> Run {
    let storage = storage(SLOTS, 2);
    let mut log = Vec::new();
    let (resident, lease) = handoff(&storage, &[7; 20]);
    let slot = resident.id().slot_index();
    drop(lease);
    if shape.early_pass {
        let step = "a pass completed before the retirement";
        pass(&storage, slot, &mut log, step);
    }
    let mut registration = shape.pinned.then(|| storage.register().unwrap());
    let (outcome, stamp) = {
        let protected = registration
            .as_mut()
            .map(|registration| registration.enter().unwrap());
        let outcome = retire(&storage, resident, shape.parked);
        let stamp = retire_era(&storage, slot);
        see(&storage, slot, &mut log, "retired", None, None);
        for _ in 0..2 {
            serve(&storage, slot, &mut log, "service before a covering pass");
        }
        if let Some(protected) = protected {
            // Passes that begin after the retirement while the reader's
            // interval lasts certify the reader's pin, which is not above
            // the stamp.
            for _ in 0..2 {
                pass(
                    &storage,
                    slot,
                    &mut log,
                    "a pass while the reader is pinned",
                );
                serve(
                    &storage,
                    slot,
                    &mut log,
                    "service while the reader is pinned",
                );
            }
            protected.exit();
        }
        (outcome, stamp)
    };
    drop(registration);
    pass(&storage, slot, &mut log, "a covering pass");
    serve(&storage, slot, &mut log, "service after the covering pass");
    serve(&storage, slot, &mut log, "service with nothing left");
    let clear = storage.outstanding().is_clear();
    Run {
        outcome,
        stamp,
        log,
        clear,
    }
}

/// The log the rule allows for `shape`, written from the events alone: the
/// retirement stamps [`ERA_FIRST`], a pass that completed before it or while
/// a reader pinned before it is still inside certifies `ERA_FIRST`, and the
/// first pass that covers the stamp certifies `ERA_FIRST + 1`. The anchor
/// leaves, and the slot returns, only in the first service call after that
/// pass.
fn expected(shape: Shape) -> Run {
    let before = if shape.early_pass { ERA_FIRST } else { 0 };
    let waiting = |step, pass, pass_certified, state, certified| Seen {
        step,
        pass,
        pass_certified,
        refs: 1,
        state: Some(state),
        certified,
    };
    let mut log = Vec::new();
    if shape.early_pass {
        log.push(waiting(
            "a pass completed before the retirement",
            None,
            Some(ERA_FIRST),
            SlotState::Resident,
            ERA_FIRST,
        ));
    }
    // A recorded retirement moved the ledger to `Retired` in its own hold. A
    // parked one left the record `Resident`: service's held branch sights
    // it and leaves the state alone (the observer rule of `observe_held`),
    // and the ledger moves in the visit that returns the slot.
    let held = if shape.parked {
        SlotState::Resident
    } else {
        SlotState::Retired
    };
    log.push(waiting("retired", None, None, held, before));
    for _ in 0..2 {
        log.push(waiting(
            "service before a covering pass",
            Some((1, 0, 0)),
            None,
            held,
            before,
        ));
    }
    if shape.pinned {
        for _ in 0..2 {
            log.push(waiting(
                "a pass while the reader is pinned",
                None,
                Some(ERA_FIRST),
                held,
                ERA_FIRST,
            ));
            log.push(waiting(
                "service while the reader is pinned",
                Some((1, 0, 0)),
                None,
                held,
                ERA_FIRST,
            ));
        }
    }
    log.push(waiting(
        "a covering pass",
        None,
        Some(ERA_FIRST + 1),
        held,
        ERA_FIRST + 1,
    ));
    for (step, pass) in [
        ("service after the covering pass", (0, 1, 1)),
        ("service with nothing left", (0, 0, 0)),
    ] {
        log.push(Seen {
            step,
            pass: Some(pass),
            pass_certified: None,
            refs: 0,
            state: Some(SlotState::Free),
            certified: ERA_FIRST + 1,
        });
    }
    Run {
        outcome: if shape.parked {
            RetireOutcome::Parked
        } else {
            RetireOutcome::Recorded
        },
        stamp: ERA_FIRST,
        log,
        clear: true,
    }
}

/// The run's log equals the expected one, and in it the anchor is released
/// only by a service call that follows a certificate above the stamp.
fn check(shape: Shape) {
    let seen = run(shape);
    for step in &seen.log {
        if let Some((_, released, serviced)) = step.pass {
            assert!(
                (released, serviced) == (0, 0) || seen.stamp < step.certified,
                "{:?} released an anchor stamped {} under the certificate {}",
                step.step,
                seen.stamp,
                step.certified,
            );
        }
        assert!(
            step.refs == 1 || seen.stamp < step.certified,
            "the count fell to {} at {:?} with the stamp {} not below the certificate {}",
            step.refs,
            step.step,
            seen.stamp,
            step.certified,
        );
    }
    assert_eq!(seen, expected(shape));
}

/// A retirement recorded with the gate free, with no certification pass
/// before it: two funded service calls hold the slot, and the service call
/// after the first pass releases the anchor and returns the slot.
#[test]
fn a_recorded_anchor_only_retirement_is_held_until_a_pass_covers_its_stamp() {
    check(Shape {
        parked: false,
        early_pass: false,
        pinned: false,
    });
}

/// A pass that completed before the retirement certifies the era the
/// retirement then stamps, which does not lie above the stamp: the slot is
/// held under that certificate and returns after the next pass.
#[test]
fn a_pass_completed_before_the_retirement_does_not_release_its_anchor() {
    check(Shape {
        parked: false,
        early_pass: true,
        pinned: false,
    });
}

/// A retirement parked under a held gate: the service calls before a
/// covering pass sight the parked record and hold it, with and without an
/// earlier pass, and only the service call after a covering pass returns it.
#[test]
fn a_parked_anchor_only_retirement_is_held_until_a_pass_covers_its_stamp() {
    for early_pass in [false, true] {
        check(Shape {
            parked: true,
            early_pass,
            pinned: false,
        });
    }
}

/// A registered reader pinned before the retirement keeps the certificate
/// at its pin through two passes: every service call in between holds the
/// slot, and the slot returns after the pass that follows the interval's
/// end. The reader runs on the test's own thread.
#[test]
fn a_reader_pinned_before_the_retirement_keeps_the_anchor_through_certify_and_service() {
    for parked in [false, true] {
        check(Shape {
            parked,
            early_pass: false,
            pinned: true,
        });
    }
}

/// The sibling without the wait: the same retirements with a covering pass
/// before the first service call are released by that call, so the held
/// reports above come from the certificate and not from the scenario.
#[test]
fn a_covering_pass_before_the_first_service_call_releases_the_anchor_at_once() {
    for parked in [false, true] {
        let storage = storage(SLOTS, 2);
        let (resident, lease) = handoff(&storage, &[7; 20]);
        let slot = resident.id().slot_index();
        drop(lease);
        let outcome = retire(&storage, resident, parked);
        let stamp = retire_era(&storage, slot);
        let pass_certified = certify(&storage).certified;
        let pass = service(&storage);
        let seen = (
            outcome == RetireOutcome::Parked,
            stamp,
            pass_certified,
            (pass.held, pass.released, pass.serviced),
            refs(&storage, slot),
            storage.slot_state(SlotIndex(slot)).map(|(state, _)| state),
            storage.outstanding().is_clear(),
        );
        drop(storage);
        assert_eq!(
            seen,
            (
                parked,
                ERA_FIRST,
                Some(ERA_FIRST + 1),
                (0, 1, 1),
                0,
                Some(SlotState::Free),
                true,
            ),
            "parked {parked}"
        );
    }
}

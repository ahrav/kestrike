//! A leaked protected-interval guard keeps its pin, and the
//! record refuses every later interval rather than raise the pin; only
//! dropping the registration clears that pin.
//!
//! One history, run once with the first guard leaked and once with it ended:
//! a registration enters a protected interval, a retirement moves the era
//! on, the registration is asked for three more intervals, a certification
//! and a service pass run, the registration is dropped, and a new
//! registration of the same record enters. The history returns what it read
//! as plain values, and each test asserts on them after the storage is gone.

use super::grace_tests::{SLOTS, certify, era, handoff, service, storage};
use super::register::{PinError, RegistrationReport};
use super::{RegistrationIndex, RetireOutcome};

/// How many further intervals the history asks the registration for.
const REENTRIES: usize = 3;

/// What one run of the history read.
struct History {
    /// The era the first interval pinned.
    pin: u64,
    /// The record's interval count before the first interval.
    intervals_before: u64,
    /// The record's report after the first guard was leaked or ended.
    after_first: RegistrationReport,
    /// The retirement's outcome and the era after it.
    moved: (RetireOutcome, u64),
    /// Each further `enter`: the era it pinned or its refusal, and the
    /// record's report after the call.
    reentries: Vec<(Result<u64, PinError>, RegistrationReport)>,
    /// The era the certification after the re-entries certified, and the
    /// retirements the service pass after it held and serviced.
    grace: (Option<u64>, usize, usize),
    /// The record's report after the registration was dropped.
    after_drop: RegistrationReport,
    /// Whether the new registration took the same record, the era its
    /// interval pinned, and the era the storage reported at that time.
    again: (bool, Result<u64, PinError>, u64),
}

/// Runs the history on a storage with one registration record. With `leak`
/// the first guard is forgotten; without it the guard ends its interval.
fn history(leak: bool) -> History {
    let storage = storage(SLOTS, 1);
    let report = |index: RegistrationIndex| storage.registration_report(index).unwrap();
    let mut registration = storage.register().unwrap();
    let index = registration.index();
    let intervals_before = report(index).intervals;
    let first = registration
        .enter()
        .expect("premise: the first interval is entered");
    let pin = first.era();
    if leak {
        std::mem::forget(first);
    } else {
        first.exit();
    }
    let after_first = report(index);
    let (resident, lease) = handoff(&storage, &[7; 20]);
    drop(lease);
    let moved = (resident.retire(), era(&storage));
    let reentries = (0..REENTRIES)
        .map(|_| {
            let entered = registration.enter().map(|guard| {
                let era = guard.era();
                guard.exit();
                era
            });
            (entered, report(index))
        })
        .collect();
    let certified = certify(&storage).certified;
    let pass = service(&storage);
    let grace = (certified, pass.held, pass.serviced);
    drop(registration);
    let after_drop = report(index);
    let mut again = storage.register().unwrap();
    let same = again.index() == index;
    let entered = again.enter().map(|guard| {
        let era = guard.era();
        guard.exit();
        era
    });
    let again = (same, entered, era(&storage));
    History {
        pin,
        intervals_before,
        after_first,
        moved,
        reentries,
        grace,
        after_drop,
        again,
    }
}

#[unit_fixture]
/// Asserts the premises both runs share: the retirement was recorded and
/// moved the era one past the first pin.
fn assert_premises(history: &History) {
    assert_eq!(
        history.moved,
        (RetireOutcome::Recorded, history.pin + 1),
        "premise: the retirement moved the era on past the first pin"
    );
}

/// Every `enter` after the leaked guard returns `Err(PinError::Leaked)`,
/// although the era has moved on.
#[test]
fn every_enter_after_a_leaked_guard_is_refused_with_leaked() {
    let history = history(true);
    assert_premises(&history);
    let entered: Vec<_> = history
        .reentries
        .iter()
        .map(|(entered, _)| *entered)
        .collect();
    assert_eq!(
        entered,
        vec![Err(PinError::Leaked); REENTRIES],
        "the record refuses every later interval after a leaked guard"
    );
}

/// The leaked guard keeps its pin: after the leak and after each refused
/// `enter` the record is claimed, pinned at the first interval's era and
/// counts one interval.
#[test]
fn the_leaked_pin_and_its_one_interval_stand_through_every_refused_enter() {
    let history = history(true);
    assert_premises(&history);
    let leaked = RegistrationReport {
        claimed: true,
        pinned_era: Some(history.pin),
        intervals: history.intervals_before + 1,
    };
    assert_eq!(
        history.after_first, leaked,
        "premise: the leaked guard left its pin"
    );
    let reports: Vec<_> = history
        .reentries
        .iter()
        .map(|(_, report)| *report)
        .collect();
    assert_eq!(
        reports,
        vec![leaked; REENTRIES],
        "a refused interval neither raises the leaked pin nor counts"
    );
}

/// The leaked pin still protects what the leaked interval may rely on: the
/// retirement made after it stays uncertified and held through the refused
/// intervals.
#[test]
fn the_leaked_pin_holds_a_later_retirement_through_the_refused_enters() {
    let history = history(true);
    assert_premises(&history);
    assert_eq!(
        history.grace,
        (Some(history.pin), 1, 0),
        "the certification stops at the leaked pin and the retirement stays held"
    );
}

/// Only dropping the registration clears the pin: afterwards the record
/// reads unpinned and unclaimed, and a new registration of the same record
/// enters at the current era.
#[test]
fn dropping_the_registration_clears_the_leaked_pin_and_the_record_enters_again() {
    let history = history(true);
    assert_premises(&history);
    assert_eq!(
        (history.after_drop.claimed, history.after_drop.pinned_era),
        (false, None),
        "the dropped registration's record is unclaimed and unpinned"
    );
    assert_eq!(
        history.again,
        (true, Ok(history.pin + 1), history.pin + 1),
        "a new registration of the same record enters at the current era"
    );
}

/// The control: the same history with the first guard ended. Each further
/// `enter` succeeds at the current era and counts an interval, and the
/// retirement is certified and serviced.
#[test]
fn a_guard_that_ended_lets_the_registration_enter_again_at_the_current_era() {
    let history = history(false);
    assert_premises(&history);
    assert_eq!(history.after_first.pinned_era, None);
    for (nth, (entered, report)) in history.reentries.iter().enumerate() {
        assert_eq!(*entered, Ok(history.pin + 1), "interval {nth}");
        assert_eq!(
            (report.claimed, report.pinned_era, report.intervals),
            (true, None, history.intervals_before + 2 + nth as u64),
            "interval {nth}"
        );
    }
    assert_eq!(history.grace, (Some(history.pin + 1), 0, 1));
    assert_eq!(history.again, (true, Ok(history.pin + 1), history.pin + 1));
}

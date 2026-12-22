//! Pins hold era values in `1..ERA_TERMINAL`; values with the top bit set
//! are terminal, the bump that lands there poisons admission and every
//! later pin is refused.
//!
//! Two histories, each run with the era counter carried into the top-bit
//! band and once more with it left one era below the band. In the first the
//! counter is stored; in the second a real retirement's bump carries it. In
//! both, one registration enters a protected interval before the counter
//! moves, and a second registration that holds no pin is then asked for an
//! interval several times. Each history returns what it read as plain
//! values, and each test asserts on them after the storage is gone.

use std::sync::atomic::Ordering;

use super::RetireOutcome;
use super::grace::ERA_TERMINAL;
use super::grace_tests::{SLOTS, era, handoff, retire_era, storage};
use super::register::{PinError, Registration, RegistrationReport};
use super::test_platform::TestPlatform;

/// How many intervals each history asks the unpinned registration for.
const ATTEMPTS: usize = 3;

/// The last era a pin may hold.
const BELOW: u64 = ERA_TERMINAL - 1;

/// One `enter` on a registration that held no pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Attempt {
    /// The era the interval pinned, or the refusal.
    entered: Result<u64, PinError>,
    /// The asked record's report once `enter` had returned, read while the
    /// guard, if one was returned, was still alive.
    asked: RegistrationReport,
    /// The report of the record whose guard was entered before the counter
    /// moved, read at the same moment.
    holder: RegistrationReport,
}

/// Asks `registration` for one interval, reads its record and the record
/// at `holder`, and ends the interval if one was entered.
fn attempt(
    registration: &mut Registration<'_, TestPlatform>,
    holder: super::RegistrationIndex,
) -> Attempt {
    let storage = registration.storage();
    let index = registration.index();
    let report = |index| storage.registration_report(index).unwrap();
    match registration.enter() {
        Ok(guard) => {
            let attempt = Attempt {
                entered: Ok(guard.era()),
                asked: report(index),
                holder: report(holder),
            };
            guard.exit();
            attempt
        }
        Err(refused) => Attempt {
            entered: Err(refused),
            asked: report(index),
            holder: report(holder),
        },
    }
}

#[unit_fixture]
/// What a record that holds no pin and has counted `intervals` reports.
fn unpinned(intervals: u64) -> RegistrationReport {
    RegistrationReport {
        claimed: true,
        pinned_era: None,
        intervals,
    }
}

#[unit_fixture]
/// What a record pinned at `era` on its first interval reports.
fn pinned_at(era: u64) -> RegistrationReport {
    RegistrationReport {
        claimed: true,
        pinned_era: Some(era),
        intervals: 1,
    }
}

/// What the stored-counter history read.
struct Stored {
    /// The era the holder's guard pinned before the counter moved.
    held: u64,
    /// The asked record's report before any attempt.
    before: RegistrationReport,
    /// Whether the storage reported the terminal band, and whether it
    /// reported admission closed, after the counter was stored.
    terminal: bool,
    closed: bool,
    /// The attempts made while the holder's guard was alive.
    attempts: Vec<Attempt>,
    /// The holder's own next `enter` after its guard ended.
    reentry: Attempt,
}

#[unit_fixture]
/// A holder enters at `BELOW`, the counter is stored at `counter`, the
/// second registration is asked `ATTEMPTS` times, the holder's guard ends
/// and the holder is asked once.
fn stored(counter: u64) -> Stored {
    let storage = storage(SLOTS, 2);
    let mut holder = storage.register().unwrap();
    let mut late = storage.register().unwrap();
    let holder_index = holder.index();
    let before = storage.registration_report(late.index()).unwrap();
    storage.eras().era.store(BELOW, Ordering::SeqCst);
    let guard = holder
        .enter()
        .expect("premise: an interval is entered one era below the band");
    let held = guard.era();
    storage.eras().era.store(counter, Ordering::SeqCst);
    let terminal = storage.era_report().unwrap().terminal;
    let closed = storage.is_closed();
    let attempts = (0..ATTEMPTS)
        .map(|_| attempt(&mut late, holder_index))
        .collect();
    guard.exit();
    let reentry = attempt(&mut holder, holder_index);
    Stored {
        held,
        before,
        terminal,
        closed,
        attempts,
        reentry,
    }
}

#[unit_fixture]
/// Asserts what every stored-counter run rests on: the holder pinned
/// `BELOW`, the asked record started unpinned with no interval, and the
/// stored counter is in the band exactly when `in_band`. Storing the
/// counter closes no admission, so a refusal here is the pin's own.
fn assert_stored_premises(history: &Stored, in_band: bool) {
    assert_eq!(
        history.held, BELOW,
        "premise: the holder pinned the last era below the band"
    );
    assert_eq!(
        history.before,
        unpinned(0),
        "premise: the asked record holds no pin and has counted no interval"
    );
    assert_eq!(
        (history.terminal, history.closed),
        (in_band, false),
        "premise: the stored counter is in the band as scripted and admission is open"
    );
}

/// The counter values the stored history is run with: the first terminal
/// era, the one after it, and the largest value with the top bit set.
const BAND: [u64; 3] = [ERA_TERMINAL, ERA_TERMINAL + 1, u64::MAX];

/// With the counter stored in the band, every `enter` on the registration
/// that holds no pin returns `Err(PinError::Contended)`.
#[test]
fn a_counter_stored_in_the_band_refuses_every_enter_with_contended() {
    let histories = BAND.map(stored);
    for history in &histories {
        assert_stored_premises(history, true);
    }
    for (counter, history) in BAND.iter().zip(&histories) {
        let entered: Vec<_> = history.attempts.iter().map(|a| a.entered).collect();
        assert_eq!(
            entered,
            vec![Err(PinError::Contended); ATTEMPTS],
            "every pin is refused with the counter at {counter:#x}"
        );
    }
}

/// Each refused `enter` leaves the asked record unpinned and counts no
/// interval.
#[test]
fn a_refused_enter_stores_no_pin_and_counts_no_interval() {
    let histories = BAND.map(stored);
    for history in &histories {
        assert_stored_premises(history, true);
    }
    for (counter, history) in BAND.iter().zip(&histories) {
        let asked: Vec<_> = history.attempts.iter().map(|a| a.asked).collect();
        assert_eq!(
            asked,
            vec![unpinned(0); ATTEMPTS],
            "no pin is stored and no interval counted with the counter at {counter:#x}"
        );
    }
}

/// The guard entered one era below the band keeps its pin through every
/// refusal, and once it ends its own registration is refused as well.
#[test]
fn a_guard_entered_below_the_band_keeps_its_pin_and_is_refused_after_it_ends() {
    let histories = BAND.map(stored);
    for history in &histories {
        assert_stored_premises(history, true);
    }
    for (counter, history) in BAND.iter().zip(&histories) {
        let holder: Vec<_> = history.attempts.iter().map(|a| a.holder).collect();
        assert_eq!(
            holder,
            vec![pinned_at(BELOW); ATTEMPTS],
            "the earlier pin stands through the refusals with the counter at {counter:#x}"
        );
        assert_eq!(
            history.reentry,
            Attempt {
                entered: Err(PinError::Contended),
                asked: unpinned(1),
                holder: unpinned(1),
            },
            "the holder's next pin is refused with the counter at {counter:#x}"
        );
    }
}

/// The same steps with the counter left one era below the band: every
/// `enter` pins that era, the record holds it during the interval and
/// counts it.
#[test]
fn a_counter_stored_below_the_band_admits_every_enter() {
    let history = stored(BELOW);
    assert_stored_premises(&history, false);
    let expected: Vec<_> = (1..=ATTEMPTS as u64)
        .map(|intervals| Attempt {
            entered: Ok(BELOW),
            asked: RegistrationReport {
                claimed: true,
                pinned_era: Some(BELOW),
                intervals,
            },
            holder: pinned_at(BELOW),
        })
        .collect();
    assert_eq!(
        history.attempts, expected,
        "an era below the band is pinned"
    );
    assert_eq!(
        history.reentry,
        Attempt {
            entered: Ok(BELOW),
            asked: RegistrationReport {
                claimed: true,
                pinned_era: Some(BELOW),
                intervals: 2,
            },
            holder: RegistrationReport {
                claimed: true,
                pinned_era: Some(BELOW),
                intervals: 2,
            },
        },
        "the holder pins again below the band"
    );
}

/// What the retirement history read.
struct Retired {
    /// The era the holder's guard pinned before the retirement.
    held: u64,
    /// Whether admission was closed before the retirement.
    closed_before: bool,
    /// The retirement's outcome, the era it was stamped with and the
    /// counter after its bump.
    retirement: (RetireOutcome, u64, u64),
    /// Whether the storage reported the terminal band, and whether it
    /// reported admission closed, after the retirement.
    terminal: bool,
    closed: bool,
    /// The attempts made after the retirement, the holder's guard alive.
    attempts: Vec<Attempt>,
}

/// The counter is stored at `start`, a holder enters, one resident is
/// retired, and the second registration is asked `ATTEMPTS` times.
fn retired(start: u64) -> Retired {
    let storage = storage(SLOTS, 2);
    let mut holder = storage.register().unwrap();
    let mut late = storage.register().unwrap();
    let holder_index = holder.index();
    let (resident, lease) = handoff(&storage, &[8; 20]);
    let slot = resident.id().slot_index();
    storage.eras().era.store(start, Ordering::SeqCst);
    let guard = holder
        .enter()
        .expect("premise: an interval is entered below the band");
    let held = guard.era();
    let closed_before = storage.is_closed();
    let outcome = resident.retire();
    let retirement = (outcome, retire_era(&storage, slot), era(&storage));
    let terminal = storage.era_report().unwrap().terminal;
    let closed = storage.is_closed();
    let attempts = (0..ATTEMPTS)
        .map(|_| attempt(&mut late, holder_index))
        .collect();
    guard.exit();
    drop(lease);
    Retired {
        held,
        closed_before,
        retirement,
        terminal,
        closed,
        attempts,
    }
}

/// A retirement whose bump returns `ERA_TERMINAL - 1` carries the counter
/// into the band and closes admission; every later `enter` on the
/// registration that holds no pin still returns `Contended`, stores no pin
/// and counts no interval, and the earlier guard keeps its pin.
#[test]
fn a_retirement_into_the_band_refuses_every_later_enter_with_contended() {
    let history = retired(BELOW);
    assert_eq!(
        (history.held, history.closed_before),
        (BELOW, false),
        "premise: the holder pinned the last era below the band with admission open"
    );
    assert_eq!(
        history.retirement,
        (RetireOutcome::Recorded, BELOW, ERA_TERMINAL),
        "premise: the retirement's bump returned the last era below the band"
    );
    assert_eq!(
        (history.terminal, history.closed),
        (true, true),
        "premise: the bump that landed in the band closed admission"
    );
    assert_eq!(
        history.attempts,
        vec![
            Attempt {
                entered: Err(PinError::Contended),
                asked: unpinned(0),
                holder: pinned_at(BELOW),
            };
            ATTEMPTS
        ],
        "every pin after the bump into the band is refused Contended"
    );
}

/// The same steps one era earlier: the retirement's bump stops at the last
/// era below the band, admission stays open and every `enter` pins it.
#[test]
fn a_retirement_that_stops_below_the_band_admits_every_later_enter() {
    let history = retired(BELOW - 1);
    assert_eq!(
        (history.held, history.closed_before),
        (BELOW - 1, false),
        "premise: the holder pinned two eras below the band with admission open"
    );
    assert_eq!(
        history.retirement,
        (RetireOutcome::Recorded, BELOW - 1, BELOW),
        "premise: the retirement's bump stopped one era below the band"
    );
    assert_eq!(
        (history.terminal, history.closed),
        (false, false),
        "premise: a bump below the band closes no admission"
    );
    let expected: Vec<_> = (1..=ATTEMPTS as u64)
        .map(|intervals| Attempt {
            entered: Ok(BELOW),
            asked: RegistrationReport {
                claimed: true,
                pinned_era: Some(BELOW),
                intervals,
            },
            holder: pinned_at(BELOW - 1),
        })
        .collect();
    assert_eq!(
        history.attempts, expected,
        "an era below the band is pinned"
    );
}

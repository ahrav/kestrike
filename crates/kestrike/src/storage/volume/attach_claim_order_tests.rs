//! An attach that no check refuses claims the storage's set-once attach bit, once, for the
//! storage's life. The first attach of a fresh storage succeeds and claims, and an attach with
//! valid inputs is then refused `AlreadyAttached` while the volume lives and after its release.
//! Each refusal returns the driver and leaves the budget equal to its value before the call.
//!
//! `volume_tests::attach_refuses_each_invalid_input_distinctly_and_attaches_once` runs the claim
//! behind attaches that a check of their inputs refused. This run is its control: no attach of
//! the storage fails a check of its inputs.
//!
//! The run decides its outcome into plain values, lets the storage, the arena and the volume
//! go, and asserts afterwards.

use super::super::device::sim::{SimControl, SimDisk};
use super::super::device::{BufferArena, Disk, Quiesced};
use super::super::ledger::EngineBudget;
use super::super::owner::Storage;
use super::super::portable::scripted::ScriptedClock;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::bootstrap;
use super::volume_tests::{DEPTH, TICK, arena, device, storage};
use super::{ServingAuthority, Volume};

/// A budget that covers the attach of the fixture's volume.
const AMPLE: usize = 1 << 24;

/// What one refused attach left behind.
#[derive(Debug, PartialEq, Eq)]
struct Refused {
    /// The refusal, or `None` when the attach succeeded.
    error: Option<String>,
    /// Whether the returned driver is the one passed in: a call on it reached the control half of the same simulated device.
    driver_returned: bool,
    /// Whether the budget equals its value before the call.
    budget_unchanged: bool,
    /// `volume_attached()` after the call.
    claimed: bool,
}

/// One attach of `storage` with valid inputs over a fresh simulated device, expected to be refused.
fn refused(storage: &Storage<TestPlatform>, arena: &BufferArena<TestPlatform>) -> Refused {
    let (disk, control) = device(7);
    let mut budget = EngineBudget::new(AMPLE);
    let before = budget;
    let result = Volume::<TestPlatform, SimDisk>::attach(
        storage,
        arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut budget,
    );
    let (error, driver_returned) = match result {
        Err((error, mut disk)) => {
            let calls = control.driver_calls();
            disk.service();
            (
                Some(format!("{error:?}")),
                control.driver_calls() == calls + 1,
            )
        }
        Ok(_volume) => (None, false),
    };
    Refused {
        error,
        driver_returned,
        budget_unchanged: budget == before,
        claimed: storage.volume_attached(),
    }
}

/// What the run observed.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    /// `volume_attached()` of the fresh storage.
    claimed_at_start: bool,
    /// The refusal of the first attach, or `None` when it attached.
    valid: Option<String>,
    /// Whether that attach charged the budget.
    valid_charged: bool,
    /// `volume_attached()` after that attach.
    claimed_after_valid: bool,
    /// An attach with valid inputs while the volume lives.
    while_attached: Refused,
    /// The volume's `release`, or `None` when no volume attached.
    released: Option<Result<Quiesced, ()>>,
    /// An attach with valid inputs after the release.
    after_release: Refused,
}

/// Attaches a fresh storage with valid inputs, then attaches it again while the volume lives and after its release.
fn run() -> Outcome {
    let storage = storage(2);
    let arena = arena();
    let claimed_at_start = storage.volume_attached();

    let (disk, control): (SimDisk, SimControl) = device(7);
    let mut budget = EngineBudget::new(AMPLE);
    let attached = Volume::<TestPlatform, SimDisk>::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut budget,
    );
    let valid_charged = budget.used() > 0;
    let claimed_after_valid = storage.volume_attached();
    let (valid, volume) = match attached {
        Ok(volume) => (None, Some(volume)),
        Err((error, _disk)) => (Some(format!("{error:?}")), None),
    };

    let while_attached = refused(&storage, &arena);
    let released = volume.map(|mut volume| {
        bootstrap(&mut volume, &control);
        volume.release().map_err(|_| ())
    });
    let after_release = refused(&storage, &arena);

    Outcome {
        claimed_at_start,
        valid,
        valid_charged,
        claimed_after_valid,
        while_attached,
        released,
        after_release,
    }
}

#[unit_fixture]
/// The refusal an attach with valid inputs meets on a claimed storage: the claim, with the driver returned and the budget left.
fn already_attached() -> Refused {
    Refused {
        error: Some("AlreadyAttached".to_owned()),
        driver_returned: true,
        budget_unchanged: true,
        claimed: true,
    }
}

/// With no attach refused by a check of its inputs, the first attach claims the storage and every later one is refused `AlreadyAttached`.
#[test]
fn an_attach_with_no_refusal_before_it_claims_once() {
    assert_eq!(
        run(),
        Outcome {
            claimed_at_start: false,
            valid: None,
            valid_charged: true,
            claimed_after_valid: true,
            while_attached: already_attached(),
            released: Some(Ok(Quiesced::AllReturned)),
            after_release: already_attached(),
        }
    );
}

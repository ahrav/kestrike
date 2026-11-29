//! Attach charges one registrant entry and one pending pair's room for each registrant
//! the driver's limits allow, beside the charge of the same attach over a driver without limits and the
//! command table's reservation slots; a budget of that total attaches and is charged in full, and one
//! byte less refuses Envelope and charges nothing.
//!
//! The scenario attaches the fixture's storage over the fixture's reserving driver under reservation
//! limits of N registrants, for N of 1, 3 and 40. The expected total is stated here from three terms
//! that do not come from `attach_charge` over that driver: the charge of the same attach over the
//! simulated driver that states no limits, `CommandTable::reservation_metadata_bytes` of the limited
//! driver, and N times the two element sizes. `Volume::attach_charge` over the limited driver must
//! return that total, `Volume::attach` under a budget one byte below it must refuse `Envelope` with
//! nothing charged, and `Volume::attach` of the returned driver under a budget of exactly the total must
//! succeed with the budget used in full. The sibling attaches over the driver without limits: the same
//! steps with no registrant term, where the unlimited charge alone is the exact budget.
//!
//! For N = 1, the scenario checks the total attach charge, refusal below that charge, and success with
//! that exact budget. For N = 3, 4 and 40, the scenario checks the total attach charge and the
//! per-registrant increase in both `Volume::attach_charge` and the charge consumed by `Volume::attach`.
//!
//! Each run decides its outcome into a value while the fixtures live, lets them go, and asserts after.

use super::super::device::sim::SimDisk;
use super::super::device::{CommandTable, Disk, ReservationLimits};
use super::super::ledger::EngineBudget;
use super::super::portable::scripted::ScriptedClock;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{BUFFER, DEPTH, TICK, device_with};
use super::gate_fixture::{Reserving, arena, reserving, storage};
use super::{AttachError, ServingAuthority, Volume};
use crate::failover::evidence::{Pair, Registrant};

/// The bytes the property names per registrant the driver allows: one entry of the registrant array and one pending pair with its time.
const PER_REGISTRANT: usize = size_of::<Registrant>() + size_of::<(Pair, u64)>();

/// What one run observed, as plain values that outlive the fixtures.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    /// The total the scenario states: the unlimited charge, the table's reservation slots and the registrant term.
    total: usize,
    /// What `attach_charge` returned over the same driver.
    stated: usize,
    /// The refusal of the attach under `total - 1` bytes, or `None` when it attached.
    short_refusal: Option<String>,
    /// Whether that refusal was `Envelope`.
    short_is_envelope: bool,
    /// The short budget's `used()` after its attach.
    short_used: usize,
    /// The refusal of the attach under exactly `total` bytes, or `None` when it attached.
    exact_refusal: Option<String>,
    /// The exact budget's `used()` after its attach.
    exact_used: usize,
}

/// The charge of an attach over the simulated driver, which states no reservation limits, under the fixture's storage, pools, depth and tick.
fn charge_without_limits() -> usize {
    let (storage, arena) = (storage(), arena());
    let (disk, _control) = device_with(7, BUFFER);
    Volume::attach_charge(
        &storage,
        &arena,
        &disk,
        &*ScriptedClock::trusted(),
        &ServingAuthority::fixture(),
        DEPTH,
        TICK,
    )
    .expect("premise: the fixture's inputs pass attach's checks over a driver without limits")
}

/// Attaches `disk` under `total - 1` bytes and then, with the driver the refusal returns, under `total` bytes, and reports what each attach did to its budget.
fn attach_twice<D: Disk>(
    disk: D,
    authority: impl Fn() -> ServingAuthority,
    total: usize,
) -> Outcome {
    let (storage, arena) = (storage(), arena());
    let stated = Volume::attach_charge(
        &storage,
        &arena,
        &disk,
        &*ScriptedClock::trusted(),
        &authority(),
        DEPTH,
        TICK,
    )
    .expect("premise: the fixture's inputs pass attach's checks over the scenario's driver");

    let mut short = EngineBudget::new(total - 1);
    let (short_refusal, short_is_envelope, disk) = match Volume::<TestPlatform, D>::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        authority(),
        DEPTH,
        TICK,
        &mut short,
    ) {
        Err((refusal, disk)) => (
            Some(format!("{refusal:?}")),
            matches!(refusal, AttachError::Envelope(_)),
            Some(disk),
        ),
        Ok(_volume) => (None, false, None),
    };
    let short_used = short.used();

    let mut exact = EngineBudget::new(total);
    let exact_refusal = match disk {
        Some(disk) => Volume::<TestPlatform, D>::attach(
            &storage,
            &arena,
            disk,
            ScriptedClock::trusted(),
            authority(),
            DEPTH,
            TICK,
            &mut exact,
        )
        .err()
        .map(|(refusal, _)| format!("{refusal:?}")),
        None => Some("not run: the short attach kept the driver".to_owned()),
    };
    let exact_used = exact.used();

    Outcome {
        total,
        stated,
        short_refusal,
        short_is_envelope,
        short_used,
        exact_refusal,
        exact_used,
    }
}

/// Runs the scenario over a reserving driver whose limits allow `registrants` registrants.
fn limited(registrants: u32) -> Outcome {
    let limits = ReservationLimits::new(registrants, 2, 100, 100)
        .expect("premise: the scenario's reservation limits are valid");
    let (disk, _control) = device_with(7, BUFFER);
    let (inner, _registry) = reserving(disk);
    let disk = inner.with_limits(limits);
    // The table charges one reservation slot per command the limits allow, whatever their registrant count; the registrant term comes from the element sizes alone.
    let total = charge_without_limits()
        + CommandTable::<Reserving>::reservation_metadata_bytes(&disk)
        + registrants as usize * PER_REGISTRANT;
    attach_twice(disk, || ServingAuthority::fixture_limits(limits), total)
}

/// Checks one outcome against the property: the stated charge is the total, one byte less refuses `Envelope` and charges nothing, and the total attaches and is charged in full.
fn judge(outcome: &Outcome, what: &str) {
    assert_eq!(
        outcome.stated, outcome.total,
        "attach_charge over {what} states the unlimited charge, the reservation slots and the registrant arrays"
    );
    assert!(
        outcome.short_is_envelope,
        "a budget one byte below the total over {what} refuses Envelope, got {:?}",
        outcome.short_refusal
    );
    assert_eq!(
        outcome.short_used, 0,
        "the refused attach over {what} charges nothing"
    );
    assert_eq!(
        outcome.exact_refusal, None,
        "a budget of the total over {what} attaches"
    );
    assert_eq!(
        outcome.exact_used, outcome.total,
        "the attach over {what} is charged in full"
    );
}

/// Under limits of one registrant, the total holds one entry and one pending pair's room: it attaches, and one byte less refuses `Envelope`.
#[test]
fn attach_charges_the_arrays_of_one_registrant() {
    let outcome = limited(1);
    judge(&outcome, "a driver allowing 1 registrant");
}

/// The totals of two registrant limits differ by the entry and the pending room of each added registrant, in the stated charge and in what an attach uses.
#[test]
fn each_allowed_registrant_adds_its_entry_and_pending_room() {
    let (three, four, forty) = (limited(3), limited(4), limited(40));
    for (outcome, registrants) in [(&three, 3), (&four, 4), (&forty, 40)] {
        assert_eq!(
            outcome.stated, outcome.total,
            "attach_charge over a driver allowing {registrants} registrants states the unlimited charge, the reservation slots and the registrant arrays"
        );
    }
    assert_eq!(four.stated - three.stated, PER_REGISTRANT);
    assert_eq!(forty.stated - three.stated, 37 * PER_REGISTRANT);
    assert_eq!(four.exact_used - three.exact_used, PER_REGISTRANT);
    assert_eq!(forty.exact_used - three.exact_used, 37 * PER_REGISTRANT);
}

/// The sibling: the same steps over the simulated driver, which states no limits. Its charge alone is the exact budget, with no reservation slots and no registrant term.
#[test]
fn sibling_a_driver_without_limits_attaches_under_its_own_charge() {
    let (disk, _control): (SimDisk, _) = device_with(7, BUFFER);
    assert!(
        disk.reservation_limits().is_none(),
        "premise: the simulated driver states no reservation limits"
    );
    let total = charge_without_limits();
    let outcome = attach_twice(disk, ServingAuthority::fixture, total);
    judge(&outcome, "a driver without limits");
}

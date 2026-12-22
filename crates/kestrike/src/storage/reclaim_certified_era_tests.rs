//! Service
//! releases a retired slot's anchor only when the slot's retirement era lies strictly below the certified
//! era; until then the slot is held, counted and revisited, with no waiting and no forced progress.
//!
//! `reclaimed` builds one storage, publishes one object with no lease and, when `reader` is set, registers a
//! reader and enters its interval on the test's own thread before the object is retired. The retirement
//! stamps the slot with the era the reader pinned and bumps the storage's era above it, so from then on the
//! current era lies above the retirement era while the certified era cannot pass the pin. Three rounds of
//! `certify` and `service` follow with the reader still inside, then the reader leaves and one more round
//! runs. Each round records the era the pass certified, what the service call reported, the slot's state
//! and the allocator's free units.
//!
//! Every value is read into `Seen` and the storage is let go before a test asserts, so a failed check ends
//! in the test's own result line. A premise that fails to form is reported under the premise's name, apart
//! from the judgment on the held or released anchor.

use super::grace_tests::{SLOTS, certify, era, handoff, retire_era, service, storage};
use super::owner::Storage;
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::{RetireOutcome, SlotIndex};

/// The rounds of `certify` and `service` run while the reader is inside its interval.
const ROUNDS: usize = 3;

/// One round: a certification call, then a service call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Round {
    /// The era the certification call published, when its pass completed.
    certified: Option<u64>,
    /// Flagged slots the service call left in place.
    held: usize,
    /// Anchors the service call released.
    released: usize,
    /// Obligations the service call returned whole.
    serviced: usize,
    /// The slot's state after the service call.
    state: Option<SlotState>,
    /// The allocator's free units after the service call.
    free: u64,
}

/// What the fixture formed and what each round did.
#[derive(Debug)]
struct Seen {
    /// The free units before the object was reserved.
    free_at_start: u64,
    /// The free units once the object was published and retired.
    free_retired: u64,
    /// The era the reader pinned, when the fixture has a reader.
    pin: Option<u64>,
    /// What the retirement returned.
    retirement: RetireOutcome,
    /// The slot's state after the retirement.
    state_retired: Option<SlotState>,
    /// The era the retirement stamped on the slot.
    retire_era: u64,
    /// The storage's era after the retirement.
    era: u64,
    /// The rounds run before the reader left; with no reader, before the last round.
    inside: Vec<Round>,
    /// The round run after the reader left.
    after: Round,
    /// Nothing is outstanding once the last round ended.
    clear: bool,
}

/// Whole free units of the volume, read from the allocator's ledger under the gate.
fn free_units(storage: &Storage<TestPlatform>) -> u64 {
    let live = storage.live_pool().unwrap();
    live.lock().unwrap().tables().free_units()
}

fn round(storage: &Storage<TestPlatform>, slot: usize) -> Round {
    let certified = certify(storage).certified;
    let report = service(storage);
    Round {
        certified,
        held: report.held,
        released: report.released,
        serviced: report.serviced,
        state: storage.slot_state(SlotIndex(slot)).map(|state| state.0),
        free: free_units(storage),
    }
}

#[unit_fixture]
/// One published object with no lease, retired while a reader is inside its interval when `reader` is set,
/// then `ROUNDS` rounds, the reader's leave, and one more round.
fn reclaimed(reader: bool) -> Seen {
    let storage = storage(SLOTS, 1);
    let free_at_start = free_units(&storage);
    let (resident, lease) = handoff(&storage, &[3; 20]);
    let slot = resident.id().slot_index();
    drop(lease);

    let mut registration = reader.then(|| storage.register().unwrap());
    let protected = registration
        .as_mut()
        .map(|registration| registration.enter().unwrap());
    let pin = protected.as_ref().map(|protected| protected.era());

    let retirement = resident.retire();
    let state_retired = storage.slot_state(SlotIndex(slot)).map(|state| state.0);
    let free_retired = free_units(&storage);
    let retire_era = retire_era(&storage, slot);
    let era = era(&storage);

    let inside = (0..ROUNDS).map(|_| round(&storage, slot)).collect();
    drop(protected);
    drop(registration);
    let after = round(&storage, slot);
    let clear = storage.outstanding().is_clear();
    Seen {
        free_at_start,
        free_retired,
        pin,
        retirement,
        state_retired,
        retire_era,
        era,
        inside,
        after,
        clear,
    }
}

#[unit_fixture]
/// The premises both reader tests rest on: the retirement left a retired slot with its extent still
/// charged, stamped with the era the reader pinned, and the storage's era already lies above that stamp.
fn premises(seen: &Seen) {
    assert_eq!(
        (seen.retirement, seen.state_retired),
        (RetireOutcome::Recorded, Some(SlotState::Retired)),
        "premise: the retirement is recorded and leaves the slot Retired"
    );
    assert!(
        seen.free_retired < seen.free_at_start,
        "premise: the retired object still holds its extent: {seen:?}"
    );
    assert_eq!(
        seen.pin,
        Some(seen.retire_era),
        "premise: the reader pinned the era the retirement stamped on the slot"
    );
    assert!(
        seen.retire_era < seen.era,
        "premise: the storage's era lies above the retirement era: {seen:?}"
    );
}

/// While the reader stays inside, each certification pass publishes the pinned era, which the retirement
/// era does not lie below, and each service call returns having held the slot: no anchor released, the
/// slot still Retired, the free units unchanged.
#[test]
fn service_holds_the_anchor_while_the_certified_era_has_not_passed_the_retirement_era() {
    let seen = reclaimed(true);

    premises(&seen);
    let held = Round {
        certified: seen.pin,
        held: 1,
        released: 0,
        serviced: 0,
        state: Some(SlotState::Retired),
        free: seen.free_retired,
    };
    assert_eq!(
        seen.inside, [held; ROUNDS],
        "a retirement era not below the certified era holds the slot, counted and revisited"
    );
}

/// Once the reader has left, the next pass certifies an era above the retirement era and the next service
/// call releases the anchor and returns the extent: the free units rise by the object's charge.
#[test]
fn service_releases_the_anchor_once_the_certified_era_passes_the_retirement_era() {
    let seen = reclaimed(true);

    premises(&seen);
    assert_eq!(
        seen.inside.last().map(|round| (round.state, round.free)),
        Some((Some(SlotState::Retired), seen.free_retired)),
        "premise: the slot is still Retired with its extent charged when the reader leaves"
    );
    assert!(
        seen.after.certified > Some(seen.retire_era),
        "premise: the pass after the reader left certifies an era above the retirement era: {seen:?}"
    );

    assert_eq!(
        seen.after,
        Round {
            certified: Some(seen.era),
            held: 0,
            released: 1,
            serviced: 1,
            state: Some(SlotState::Free),
            free: seen.free_at_start,
        },
        "a retirement era strictly below the certified era releases the anchor and returns the extent"
    );
    assert!(seen.clear, "nothing is outstanding after the return");
}

/// The same steps with no reader inside: the first pass certifies the current era, above the retirement
/// era, and the first service call releases the anchor and returns the extent.
#[test]
fn with_no_reader_inside_the_first_service_call_returns_the_extent() {
    let seen = reclaimed(false);

    assert_eq!(
        (seen.retirement, seen.state_retired, seen.pin),
        (RetireOutcome::Recorded, Some(SlotState::Retired), None),
        "premise: the retirement is recorded with no reader inside"
    );
    assert!(
        seen.retire_era < seen.era && seen.free_retired < seen.free_at_start,
        "premise: the era lies above the retirement era and the extent is still charged: {seen:?}"
    );

    assert_eq!(
        seen.inside.first().copied(),
        Some(Round {
            certified: Some(seen.era),
            held: 0,
            released: 1,
            serviced: 1,
            state: Some(SlotState::Free),
            free: seen.free_at_start,
        }),
        "with the retirement era below the certified era the first service call returns the extent"
    );
    assert!(seen.clear, "nothing is outstanding after the return");
}

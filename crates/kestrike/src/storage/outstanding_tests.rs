//! `Storage::outstanding()` is exact while no other thread acts. Each test steps one storage
//! through a fixed history on one thread and, after every step, compares the whole
//! `Outstanding` with a model the test keeps from its own events. The model counts a slot as
//! anchored while it holds the anchor or any right, so a resident slot held by its anchor
//! alone, a slot held by a lease and its anchor, and a retired slot whose anchor grace released
//! under a remaining lease are each counted once.

use std::collections::BTreeMap;

use super::grace_tests::{SLOTS, budget, certify, handoff, refs, service, storage};
use super::release::Outstanding;
use super::test_platform::TestPlatform;
use super::{RetireOutcome, Storage};

/// What the test's own events say blocks drain. Nothing here is read from the storage.
#[derive(Debug, Default)]
struct Model {
    /// Slots an owner holds, filling or resident, with no abandonment mark.
    live: usize,
    /// Retired slots and abandonment marks no service has returned.
    pending: usize,
    /// Lease credits reserved, by leases alive or forgotten.
    credits: usize,
    /// The anchor and the rights each slot holds, by slot.
    held: BTreeMap<usize, usize>,
    /// Registration records a handle claims.
    registrations: usize,
}

impl Model {
    #[unit_fixture]
    fn hold(&mut self, slot: usize, count: usize) {
        *self.held.entry(slot).or_default() += count;
    }

    #[unit_fixture]
    fn unhold(&mut self, slot: usize) {
        let held = self.held.get_mut(&slot).expect("a slot the model holds");
        *held -= 1;
    }

    fn outstanding(&self) -> Outstanding {
        Outstanding {
            live: self.live,
            pending: self.pending,
            leases: self.credits,
            anchored: self.held.values().filter(|held| **held != 0).count(),
            unverifiable: false,
            registrations: self.registrations,
        }
    }
}

/// The named check: after `step`, with no other thread running, the storage reports exactly the
/// model's `Outstanding`, and each slot the model knows holds the model's count of rights.
#[track_caller]
fn check(storage: &Storage<TestPlatform>, model: &Model, step: &str) {
    assert_eq!(
        storage.outstanding(),
        model.outstanding(),
        "outstanding() differs from the model after: {step}"
    );
    for (&slot, &held) in &model.held {
        assert_eq!(
            refs(storage, slot),
            held,
            "premise: slot {slot} holds the model's rights after: {step}"
        );
    }
}

/// Owners reserved, dropped into parks and serviced; two objects published with leases taken,
/// dropped and one forgotten; the first resident retired, certified and serviced while the
/// forgotten lease remains; registrations claimed and dropped; the second resident retired and
/// returned whole. The forgotten lease's credit, its right and its retired slot stay to the end.
#[test]
fn outstanding_equals_the_model_after_every_step_of_a_history_with_a_forgotten_lease() {
    let storage = storage(SLOTS, 2);
    let mut model = Model::default();
    check(&storage, &model, "a storage nothing was reserved in");

    let first = storage
        .reserve(Some(4), Some(20), &mut budget())
        .expect("a first owner");
    model.live += 1;
    check(&storage, &model, "one owner reserved");
    let second = storage
        .reserve(Some(4), Some(20), &mut budget())
        .expect("a second owner");
    model.live += 1;
    check(&storage, &model, "two owners reserved");

    drop(first);
    (model.live, model.pending) = (model.live - 1, model.pending + 1);
    check(&storage, &model, "the first owner dropped into a park");
    drop(second);
    (model.live, model.pending) = (model.live - 1, model.pending + 1);
    check(&storage, &model, "both owners dropped into parks");

    assert_eq!(
        service(&storage).serviced,
        2,
        "premise: both parks serviced"
    );
    model.pending -= 2;
    check(&storage, &model, "both parks serviced");

    // A published object: its anchor and its publication's lease each count a right, and the
    // lease reserves a credit.
    let (resident, lease) = handoff(&storage, &[7; 20]);
    let slot = resident.id().slot_index();
    (model.live, model.credits) = (model.live + 1, model.credits + 1);
    model.hold(slot, 2);
    check(&storage, &model, "one object published with its lease");

    let extra = resident
        .acquire(Some(1), &mut budget())
        .expect("a second lease");
    model.credits += 1;
    model.hold(slot, 1);
    check(&storage, &model, "a second lease taken");
    drop(extra);
    model.credits -= 1;
    model.unhold(slot);
    check(&storage, &model, "the second lease dropped");

    // A forgotten lease returns neither its credit nor its right.
    std::mem::forget(lease);
    check(&storage, &model, "the first lease forgotten");

    let (other, other_lease) = handoff(&storage, &[9; 20]);
    let other_slot = other.id().slot_index();
    assert_ne!(slot, other_slot, "premise: two objects in two slots");
    (model.live, model.credits) = (model.live + 1, model.credits + 1);
    model.hold(other_slot, 2);
    check(&storage, &model, "a second object published with its lease");
    drop(other_lease);
    model.credits -= 1;
    model.unhold(other_slot);
    // The second resident's slot is now held by its anchor alone.
    check(&storage, &model, "the second object's lease dropped");

    // Retirement moves the slot from live to pending; the anchor stays until grace certifies.
    assert_eq!(
        resident.retire(),
        RetireOutcome::Recorded,
        "premise: retired"
    );
    (model.live, model.pending) = (model.live - 1, model.pending + 1);
    check(&storage, &model, "the first resident retired");

    let report = service(&storage);
    assert_eq!(
        (report.held, report.released, report.serviced),
        (1, 0, 0),
        "premise: an uncertified retirement keeps its anchor"
    );
    check(&storage, &model, "service before certification");

    assert!(
        certify(&storage).certified.is_some(),
        "premise: the certification pass completed"
    );
    check(&storage, &model, "certification alone");
    let report = service(&storage);
    assert_eq!(
        (report.released, report.serviced),
        (1, 0),
        "premise: grace released the anchor and the forgotten lease kept the slot"
    );
    model.unhold(slot);
    // The retired slot holds no anchor now; the forgotten lease's right alone keeps it counted.
    check(
        &storage,
        &model,
        "the retired slot's anchor released under the forgotten lease",
    );

    let reader = storage.register().expect("a first registration");
    model.registrations += 1;
    check(&storage, &model, "one registration claimed");
    let another = storage.register().expect("a second registration");
    model.registrations += 1;
    check(&storage, &model, "two registrations claimed");
    drop(reader);
    model.registrations -= 1;
    check(&storage, &model, "one registration dropped");
    drop(another);
    model.registrations -= 1;
    check(&storage, &model, "both registrations dropped");

    assert_eq!(other.retire(), RetireOutcome::Recorded, "premise: retired");
    (model.live, model.pending) = (model.live - 1, model.pending + 1);
    check(&storage, &model, "the second resident retired");
    assert!(
        certify(&storage).certified.is_some(),
        "premise: the certification pass completed"
    );
    let report = service(&storage);
    assert_eq!(
        (report.released, report.serviced),
        (1, 1),
        "premise: the second retirement returned whole"
    );
    model.unhold(other_slot);
    model.pending -= 1;
    check(&storage, &model, "the second retirement serviced");

    // What the forgotten lease leaves for good, written out.
    assert_eq!(
        model.outstanding(),
        Outstanding {
            pending: 1,
            leases: 1,
            anchored: 1,
            ..Outstanding::default()
        },
        "premise: the model ends at the forgotten lease's charges"
    );
}

/// The same steps with every lease dropped: a retired slot whose anchor grace released stays
/// anchored and pending while a live lease counts a right, and the lease's drop and one service
/// leave nothing outstanding.
#[test]
fn outstanding_equals_the_model_and_ends_clear_when_every_lease_is_dropped() {
    let storage = storage(SLOTS, 2);
    let mut model = Model::default();

    let owner = storage
        .reserve(Some(4), Some(20), &mut budget())
        .expect("an owner");
    model.live += 1;
    check(&storage, &model, "one owner reserved");
    drop(owner);
    (model.live, model.pending) = (model.live - 1, model.pending + 1);
    check(&storage, &model, "the owner dropped into a park");
    assert_eq!(service(&storage).serviced, 1, "premise: the park serviced");
    model.pending -= 1;
    check(&storage, &model, "the park serviced");

    let (resident, lease) = handoff(&storage, &[7; 20]);
    let slot = resident.id().slot_index();
    (model.live, model.credits) = (model.live + 1, model.credits + 1);
    model.hold(slot, 2);
    check(&storage, &model, "one object published with its lease");

    assert_eq!(
        resident.retire(),
        RetireOutcome::Recorded,
        "premise: retired"
    );
    (model.live, model.pending) = (model.live - 1, model.pending + 1);
    check(&storage, &model, "the resident retired under its lease");

    assert!(
        certify(&storage).certified.is_some(),
        "premise: the certification pass completed"
    );
    let report = service(&storage);
    assert_eq!(
        (report.released, report.serviced),
        (1, 0),
        "premise: grace released the anchor and the lease kept the slot"
    );
    model.unhold(slot);
    check(
        &storage,
        &model,
        "the retired slot's anchor released under a live lease",
    );

    drop(lease);
    model.credits -= 1;
    model.unhold(slot);
    check(&storage, &model, "the last lease dropped");

    assert_eq!(
        service(&storage).serviced,
        1,
        "premise: the slot returned once no right remained"
    );
    model.pending -= 1;
    check(&storage, &model, "the retired slot serviced");
    assert!(
        model.outstanding().is_clear(),
        "premise: the model ends clear"
    );
    assert!(
        storage.outstanding().is_clear(),
        "nothing is outstanding once every obligation ended"
    );
}

/// A resident no lease holds is still anchored: its anchor alone keeps the count at one for each
/// such slot, and a registration that is forgotten stays claimed.
#[test]
fn residents_held_by_their_anchors_alone_and_a_forgotten_registration_are_counted() {
    let storage = storage(SLOTS, 2);
    let mut model = Model::default();

    let mut residents = Vec::new();
    for (index, fill) in [3u8, 5, 6].into_iter().enumerate() {
        let (resident, lease) = handoff(&storage, &[fill; 20]);
        let slot = resident.id().slot_index();
        (model.live, model.credits) = (model.live + 1, model.credits + 1);
        model.hold(slot, 2);
        check(&storage, &model, "an object published with its lease");
        drop(lease);
        model.credits -= 1;
        model.unhold(slot);
        check(&storage, &model, "its lease dropped");
        assert_eq!(
            model.outstanding().anchored,
            index + 1,
            "premise: one anchored slot per resident"
        );
        residents.push(resident);
    }

    let reader = storage.register().expect("a registration");
    model.registrations += 1;
    check(&storage, &model, "one registration claimed");
    std::mem::forget(reader);
    check(&storage, &model, "the registration forgotten");

    for resident in residents {
        let slot = resident.id().slot_index();
        assert_eq!(
            resident.retire(),
            RetireOutcome::Recorded,
            "premise: retired"
        );
        (model.live, model.pending) = (model.live - 1, model.pending + 1);
        check(&storage, &model, "a resident retired");
        assert!(
            certify(&storage).certified.is_some(),
            "premise: the certification pass completed"
        );
        let report = service(&storage);
        assert_eq!(
            (report.released, report.serviced),
            (1, 1),
            "premise: the retirement returned whole"
        );
        model.unhold(slot);
        model.pending -= 1;
        check(&storage, &model, "the retirement serviced");
    }
    assert_eq!(
        storage.outstanding(),
        Outstanding {
            registrations: 1,
            ..Outstanding::default()
        },
        "the forgotten registration alone remains"
    );
}

//! Tests that a slot's incarnation names at most one publication, the
//! oracle's custody rule "a slot was taken under another publication".
//!
//! `run` publishes an object on a storage of two slots whose other slot
//! stays occupied, invalidates it and lets certification and service
//! return its slot, then publishes a second key's object, which the full
//! other slot forces into the returned slot. It gathers the allocations the
//! two publications and a lookup of the second name, and the tests record
//! the slot holds under those identities: the second identity has the
//! first's slot and a later incarnation, and the history passes
//! `oracle::check`.

use super::AllocationId;
use super::attempt_tests::invalidate;
use super::evict_tests::{drain, ready};
use super::lookup_tests::{body, completed, key, lookup, publish};
use super::oracle_custody_tests::{allocation, identity, slot};
use super::publish_tests::{RETRIES, TRIES, budget};
use crate::oracle::{
    Custodian, KeyId, Label, Obligation, Recorder, Verdict, VisibilityCause, check,
};

const DEADLINE: u64 = u64::MAX;
/// The first publication: the key that is invalidated, under label `A`.
const FIRST: (KeyId, Label) = (KeyId(0), Label(1));
/// The second publication: another key, under label `B`.
const SECOND: (KeyId, Label) = (KeyId(1), Label(2));

/// The metadata bytes `lookup_tests::completed` reserves.
const METADATA: u32 = 4;
/// The session the recorded publications share: one storage, no restart.
const SESSION: u64 = 1;

/// The identities production gave the two publications, with each body's
/// length.
#[derive(Clone, Copy)]
struct Published {
    first: ((u32, u64), u64),
    second: ((u32, u64), u64),
}

/// What one run saw.
struct Seen {
    /// The allocation that keeps the other slot occupied.
    pin: AllocationId,
    /// The first publication's allocation.
    first: AllocationId,
    /// Whether the first key missed after its slot returned.
    first_gone: bool,
    /// The slots free once the first publication's slot returned.
    free_after_return: usize,
    /// The allocation the second owner's claim named before it published.
    claimed: AllocationId,
    /// The allocation the second publication returned.
    second: AllocationId,
    /// The allocation a lookup of the second key leased.
    found: AllocationId,
}

fn free_slots(storage: &super::Storage<super::test_platform::TestPlatform>) -> usize {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    access.tables().state.ledger.free
}

/// Publishes key 2 beside a pinned key 1 on two slots, invalidates key 2,
/// returns its slot by certification and service, and publishes key 3.
fn run() -> Seen {
    let storage = ready(2);
    let pin = publish(&storage, key(1), DEADLINE, &body(1));
    let first = publish(&storage, key(2), DEADLINE, &body(2));
    invalidate(&storage, &key(2)).expect("premise: the invalidation is recorded");
    drain(&storage);
    let free_after_return = free_slots(&storage);
    let mut reader = storage.register().expect("premise: a registration");
    let first_gone = lookup(&mut reader, &key(2), RETRIES).is_err();
    let owner = completed(&storage, key(3), DEADLINE, &body(3));
    let claimed = owner.id();
    let second = owner
        .publish(TRIES, &mut budget())
        .expect("premise: the second publication is admitted");
    let found = lookup(&mut reader, &key(3), RETRIES)
        .expect("premise: the second key hits")
        .id();
    Seen {
        pin,
        first,
        first_gone,
        free_after_return,
        claimed,
        second,
        found,
    }
}

#[unit_fixture]
/// The publication of `owner`'s object under the allocation `at`.
fn publication(rec: &mut Recorder, (key, label): (KeyId, Label), (at, body): ((u32, u64), u64)) {
    rec.published(key, label, METADATA, body, (SESSION, allocation(at)));
}

#[unit_fixture]
/// The first publication and its slot's life as storage held it: held
/// under its publication, handed to grace at the retirement, and its
/// visibility ended when the slot returned.
fn first_life(rec: &mut Recorder, published: Published) {
    let first = published.first.0;
    publication(rec, FIRST, published.first);
    rec.hold(slot(first), Custodian::Storage, FIRST);
    rec.release(slot(first), Custodian::Storage);
    rec.take(slot(first), Custodian::Grace, None);
    rec.end_visibility(
        slot(first),
        Custodian::Grace,
        FIRST,
        VisibilityCause::GraceEnd,
    );
}

#[unit_fixture]
/// Both publications held by storage, as `oracle_custody_tests::Watch`
/// records a publication; the second slot hold names `held`.
fn held_by_storage(published: Published, held: (u32, u64)) -> Verdict {
    let mut rec = Recorder::new(1);
    first_life(&mut rec, published);
    publication(&mut rec, SECOND, published.second);
    rec.hold(slot(held), Custodian::Storage, SECOND);
    check(&rec.finish())
}

#[unit_fixture]
/// The second slot hold recorded where the second object's owner claimed
/// the slot for the publication it then made.
/// The hold names `claimed`.
fn claimed_by_owner(published: Published, claimed: (u32, u64)) -> Verdict {
    let mut rec = Recorder::new(1);
    first_life(&mut rec, published);
    rec.hold(slot(claimed), Custodian::Owner, SECOND);
    publication(&mut rec, SECOND, published.second);
    check(&rec.finish())
}

/// The two publications of one run as the recordings name them.
fn published(seen: &Seen) -> Published {
    Published {
        first: (identity(seen.first), body(2).len() as u64),
        second: (identity(seen.second), body(3).len() as u64),
    }
}

/// The reused slot holds its second publication under a later incarnation,
/// which the publication and a lookup both name.
#[test]
fn a_returned_slot_holds_its_next_publication_under_a_later_incarnation() {
    let seen = run();
    let (pin, first) = (identity(seen.pin), identity(seen.first));
    let (claimed, second) = (identity(seen.claimed), identity(seen.second));
    let found = identity(seen.found);

    // Premises: the history formed. The first object's slot returned and
    // the second object went into it.
    assert_ne!(pin.0, first.0, "premise: the pin holds the other slot");
    assert!(
        seen.first_gone,
        "premise: the first key misses after removal"
    );
    assert_eq!(
        seen.free_after_return, 1,
        "premise: the first slot returned"
    );
    assert_eq!(
        second.0, first.0,
        "premise: the second object reuses the slot"
    );

    // The checks.
    assert!(
        second.1 > first.1,
        "slot {} held its second publication under incarnation {} and its first under {}",
        first.0,
        second.1,
        first.1
    );
    assert_eq!(
        claimed, second,
        "the claim and the publication name one allocation"
    );
    assert_eq!(
        found, second,
        "a lookup names the second publication's allocation"
    );
    assert_ne!(seen.second, seen.first, "two publications, two allocations");
}

/// The two publications' slot holds, recorded under the identities
/// production gave them, pass the oracle's custody rules, whether the
/// second hold is recorded as storage's or at its owner's claim.
#[test]
fn the_two_publications_slot_holds_pass_the_oracle() {
    let seen = run();
    let (first, second) = (identity(seen.first), identity(seen.second));
    assert_eq!(
        second.0, first.0,
        "premise: the second object reuses the slot"
    );

    let by_storage = held_by_storage(published(&seen), second);
    let by_owner = claimed_by_owner(published(&seen), identity(seen.claimed));

    assert_eq!(
        by_owner.violated(),
        None,
        "the oracle refused the owner's claim of slot {} at incarnation {} after {}",
        first.0,
        second.1,
        first.1
    );
    assert!(by_owner.satisfies(&[Obligation::Custody]), "{by_owner:?}");
    assert_eq!(
        by_storage.violated(),
        None,
        "the oracle refused storage's hold of slot {} at incarnation {} after {}",
        first.0,
        second.1,
        first.1
    );
    assert!(
        by_storage.satisfies(&[Obligation::Custody]),
        "{by_storage:?}"
    );
}

/// The control: the same recordings with the second hold forged to the
/// first publication's incarnation are refused, the owner's claim by the
/// rule named above.
#[test]
fn a_second_hold_under_the_first_incarnation_is_refused() {
    let seen = run();
    let first = identity(seen.first);

    assert_eq!(
        claimed_by_owner(published(&seen), first).violated(),
        Some((
            Obligation::Custody,
            "a slot was taken under another publication"
        ))
    );
    assert_eq!(
        held_by_storage(published(&seen), first).violated(),
        Some((
            Obligation::Custody,
            "an exclusive custodian retook an incarnation it had returned"
        ))
    );
}

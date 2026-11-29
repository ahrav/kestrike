//! `Preparation::take` removes the entry whose ordinal equals the one asked for and passes
//! its route into the `PreparedLookup` only when the entry's key equals the key asked for; an entry with
//! another key is discarded, and an entry with another ordinal stays in the ring. A context without a route
//! makes the lookup derive its own. Either way the context owns the key asked for. A route never searches
//! another storage's index: a context for another storage is looked up by its key alone.
//!
//! The storage hashes with the spreading seam, so keys A and B have distinct routes. A is published and B
//! is not. A's route carried into B's lookup returns a lease on A's object: that is the hazard the rule
//! closes, and each test that depends on it shows it first, as a premise.
//!
//!   - Substituted key: a preparation primed with [A] at ordinal 0 is asked `take(0, &B)`. The context owns
//!     B and carries no route, its lookup derives B's own route and ends `Missing`, and the entry is gone:
//!     a later `take(0, &A)` carries no route and its lookup still finds A's object.
//!   - Another ordinal: primed with [A] at ordinal 5, `take(0, &A)` and `take(5 + SLOTS, &A)`, the second on
//!     the entry's ring position, carry no route and leave the entry; `take(5, &A)` then carries A's route.
//!   - The sibling: the same window and the same ordinal with the key the entry was derived for.
//!     `take(0, &A)` carries A's route, its lookup derives nothing and returns A's object, and a window
//!     over [B] serves B's own route and B's `Missing`.
//!   - Foreign context: a context prepared for A over a second storage, whose seam gives A another route,
//!     is looked up on the first storage by its key alone and returns A's object.
//!
//! Each test reads what the storage showed into a value, ends the scene, and asserts afterwards. A message
//! that starts `premise:` is about the scene the test built; every other message is a judgment of the rule.

use std::cell::Cell;

use super::allocation::AllocationId;
use super::batch_tests::{key, publish, ready};
use super::budget::WorkBudget;
use super::lookup::LookupError;
use super::prepare::{Preparation, PreparedLookup, SLOTS};
use super::publish_tests::{RETRIES, install_seam, spread};
use super::register::Registration;
use super::test_platform::TestPlatform;
use crate::index::{DERIVATIONS, Key, KeyRoute};

/// A deadline 100 seconds into the engine's nanosecond timeline.
const DEADLINE: u64 = 100 * 1_000_000_000;

/// The body of A's object.
const BODY: [u8; 24] = [0x31; 24];

fn generous() -> WorkBudget {
    WorkBudget::new(1024)
}

/// What a lookup returned: the object and the key its lease carries, or the error.
type Found = Result<(AllocationId, Key), LookupError>;

/// One context taken from a preparation and looked up: the key the context owns, the route it carries,
/// what its lookup returned and how many routes the lookup derived.
#[derive(Debug, PartialEq)]
struct Taken {
    key: Key,
    route: Option<KeyRoute>,
    found: Found,
    derivations: usize,
}

/// Looks `prepared` up through `reader` and drops the lease.
fn look_up<'s>(
    reader: &mut Registration<'s, TestPlatform>,
    prepared: &PreparedLookup<'s, TestPlatform>,
) -> Taken {
    let before = DERIVATIONS.with(Cell::get);
    let found = reader
        .lookup_prepared(prepared, RETRIES, &mut generous())
        .map(|lease| (lease.id(), *lease.key()));
    Taken {
        key: *prepared.key(),
        route: prepared.route(),
        found,
        derivations: DERIVATIONS.with(Cell::get) - before,
    }
}

/// What the one-storage scene showed.
#[derive(Debug)]
struct Observed {
    a: Key,
    b: Key,
    /// A's object.
    id: AllocationId,
    route_a: Option<KeyRoute>,
    route_b: Option<KeyRoute>,
    /// B looked up from A's route, with no preparation: the hazard.
    hazard: Result<AllocationId, LookupError>,
    /// B looked up with no route.
    unrouted_b: Result<AllocationId, LookupError>,
    /// Window [A] at ordinal 0: the context taken at ordinal 0 for the scene's key, then one taken at
    /// ordinal 0 for A.
    first: Taken,
    again: Taken,
    /// Window [A] at ordinal 5: the routes of `take(0, &A)` and `take(5 + SLOTS, &A)`, then the context of
    /// `take(5, &A)`.
    other_ordinals: (Option<KeyRoute>, Option<KeyRoute>),
    own_ordinal: Taken,
    /// Window [B] at ordinal 0, taken for B.
    window_b: Taken,
    /// Lease credits reserved when the scene ended.
    reserved: usize,
}

/// A storage with A published and B absent; a window [A] at ordinal 0 whose entry is taken for `asked`
/// (0 for A, 1 for B), then the rest of the rule on the same preparation.
fn scene(asked: usize) -> Observed {
    let storage = ready();
    storage.platform.ticks(&[Some(1)]);
    let (a, b) = (key(0x31), key(0x32));
    let id = publish(&storage, a, DEADLINE, &BODY);
    let (route_a, route_b) = (storage.route(&a), storage.route(&b));
    let mut reader = storage.register().unwrap();

    let hazard = reader
        .lookup_routed(&b, route_a, RETRIES, &mut generous())
        .map(|lease| lease.id());
    let unrouted_b = reader
        .lookup_routed(&b, None, RETRIES, &mut generous())
        .map(|lease| lease.id());

    let mut preparation = Preparation::new(&storage);
    preparation.prime(&[a], 0);
    let first = look_up(&mut reader, &preparation.take(0, [&a, &b][asked]));
    let again = look_up(&mut reader, &preparation.take(0, &a));

    preparation.prime(&[a], 5);
    let other_ordinals = (
        preparation.take(0, &a).route(),
        preparation.take(5 + SLOTS, &a).route(),
    );
    let own_ordinal = look_up(&mut reader, &preparation.take(5, &a));

    preparation.prime(&[b], 0);
    let window_b = look_up(&mut reader, &preparation.take(0, &b));

    Observed {
        a,
        b,
        id,
        route_a,
        route_b,
        hazard,
        unrouted_b,
        first,
        again,
        other_ordinals,
        own_ordinal,
        window_b,
        reserved: storage.lease_report().unwrap().reserved,
    }
}

/// The premise of the one-storage tests: A and B have distinct routes, B is absent, and A's route carried
/// into B's lookup returns A's object.
fn premise(observed: &Observed) {
    let (Some(route_a), Some(route_b)) = (observed.route_a, observed.route_b) else {
        panic!("premise: the storage routes both keys: {observed:?}");
    };
    assert_ne!(
        route_a.fingerprint(),
        route_b.fingerprint(),
        "premise: A and B have distinct fingerprints: {observed:?}"
    );
    assert_eq!(
        observed.hazard,
        Ok(observed.id),
        "premise: A's route carried into B's lookup returns A's object: {observed:?}"
    );
    assert_eq!(
        observed.unrouted_b,
        Err(LookupError::Missing),
        "premise: B is absent: {observed:?}"
    );
    assert_eq!(
        observed.reserved, 0,
        "premise: every lease of the scene was dropped: {observed:?}"
    );
}

/// The part of the rule both one-storage tests share: an entry stays for its own ordinal, and a window
/// over B serves B's own route.
fn the_rest_of_the_rule(observed: &Observed) {
    assert_eq!(
        observed.other_ordinals,
        (None, None),
        "a take at another ordinal, also one on the entry's ring position, carries no route: \
         {observed:?}"
    );
    assert_eq!(
        observed.own_ordinal,
        Taken {
            key: observed.a,
            route: observed.route_a,
            found: Ok((observed.id, observed.a)),
            derivations: 0,
        },
        "the entry stayed in the ring for its own ordinal and its route finds A's object: \
         {observed:?}"
    );
    assert_eq!(
        observed.window_b,
        Taken {
            key: observed.b,
            route: observed.route_b,
            found: Err(LookupError::Missing),
            derivations: 0,
        },
        "an entry derived for B serves B its own route and B's Missing: {observed:?}"
    );
}

#[test]
fn a_take_for_another_key_discards_the_entry_and_the_lookup_derives_its_own_route() {
    let observed = scene(1);
    premise(&observed);

    assert_eq!(
        observed.first.key, observed.b,
        "the context owns the key asked for: {observed:?}"
    );
    assert_eq!(
        observed.first.route, None,
        "an entry derived for A passes no route to a context for B: {observed:?}"
    );
    assert_eq!(
        observed.first.found,
        Err(LookupError::Missing),
        "B's lookup through the context ends Missing, not on A's object: {observed:?}"
    );
    assert_eq!(
        observed.first.derivations, 1,
        "a context without a route makes the lookup derive its own: {observed:?}"
    );
    assert_eq!(
        observed.again,
        Taken {
            key: observed.a,
            route: None,
            found: Ok((observed.id, observed.a)),
            derivations: 1,
        },
        "the entry was discarded: a later take for A carries no route and its lookup still finds \
         A's object: {observed:?}"
    );

    the_rest_of_the_rule(&observed);
}

/// The sibling: the same window and ordinal, taken for the key the entry was derived for.
#[test]
fn a_take_for_the_entry_s_key_carries_its_route_and_removes_the_entry() {
    let observed = scene(0);
    premise(&observed);

    assert_eq!(
        observed.first,
        Taken {
            key: observed.a,
            route: observed.route_a,
            found: Ok((observed.id, observed.a)),
            derivations: 0,
        },
        "an entry derived for A passes its route to a context for A, and the lookup starts from it: \
         {observed:?}"
    );
    assert_eq!(
        observed.again,
        Taken {
            key: observed.a,
            route: None,
            found: Ok((observed.id, observed.a)),
            derivations: 1,
        },
        "the take removed the entry: a second take carries no route and its lookup derives its own: \
         {observed:?}"
    );

    the_rest_of_the_rule(&observed);
}

/// What the two-storage scene showed.
#[derive(Debug)]
struct Foreign {
    a: Key,
    id: AllocationId,
    /// A's route on the storage that holds A, and the route the other storage's preparation derived.
    own_route: Option<KeyRoute>,
    foreign_route: Option<KeyRoute>,
    /// A looked up on the holding storage from the foreign route, with no context.
    followed: Result<AllocationId, LookupError>,
    /// The foreign context looked up on the holding storage.
    taken: Taken,
    reserved: usize,
}

#[test]
fn a_context_prepared_over_another_storage_is_looked_up_by_its_key_alone() {
    let observed = {
        let storage = ready();
        let mut other = ready();
        install_seam(&mut other, |key| spread(key) ^ 0x10);
        storage.platform.ticks(&[Some(1)]);
        let a = key(0x41);
        let id = publish(&storage, a, DEADLINE, &[0x41; 24]);
        let mut foreign = Preparation::new(&other);
        foreign.prime(&[a], 0);
        let prepared = foreign.take(0, &a);
        let mut reader = storage.register().unwrap();
        let followed = reader
            .lookup_routed(&a, prepared.route(), RETRIES, &mut generous())
            .map(|lease| lease.id());
        let taken = look_up(&mut reader, &prepared);
        Foreign {
            a,
            id,
            own_route: storage.route(&a),
            foreign_route: prepared.route(),
            followed,
            taken,
            reserved: storage.lease_report().unwrap().reserved,
        }
    };

    assert!(
        observed.foreign_route.is_some() && observed.own_route.is_some(),
        "premise: both storages route A: {observed:?}"
    );
    assert_ne!(
        observed.foreign_route, observed.own_route,
        "premise: the other storage's route for A is not this storage's: {observed:?}"
    );
    assert_eq!(
        observed.followed,
        Err(LookupError::Missing),
        "premise: the foreign route followed on this storage misses A: {observed:?}"
    );
    assert_eq!(
        observed.reserved, 0,
        "premise: every lease of the scene was dropped: {observed:?}"
    );

    assert_eq!(
        observed.taken,
        Taken {
            key: observed.a,
            route: observed.foreign_route,
            found: Ok((observed.id, observed.a)),
            derivations: 1,
        },
        "a context for another storage is looked up by its key alone: the lookup derives A's own \
         route and returns A's object: {observed:?}"
    );
}

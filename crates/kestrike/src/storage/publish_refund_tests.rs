//! A publication
//! refused `Present` hands its owner back unchanged and gives back the additional-key claim it took before
//! its walk, so the shard's report is what it was and the shard still admits every key its limit `N` allows.
//!
//! Each test builds a one-shard storage with `N = 4` over the heap platform and installs the `one_chain`
//! seam, which gives the test's keys one base bucket and one tag and each key its own fingerprint, so a
//! snapshot of any of them returns every published object in publication order. The first key is published
//! through the test-only `Completed::publish`, and a second completed owner of the same key is then offered.
//!
//! What the refusal must show:
//!   - the call returns the same owner with `PublishError::Present`;
//!   - the shard's report (`sequence`, `visible`, `reserved`, `free_overflow`, `failed_tries` and the terminal
//!     fields) equals the report read before the call, with `reserved` at zero: the claim is back;
//!   - the first object is still the key's one mapping and keeps its reference count, the refused owner's
//!     object carries no anchor, and the pool's ledger is what it was: the owner's own charges are untouched;
//!   - the shard then accepts exactly `N - 1` further keys and refuses the next `IndexFull`, which holds only
//!     if no claim of the refused call stayed counted in `P_index`;
//!   - the refused owner is whole: `Completed::replace` publishes it in place of the first object.
//!
//! The second test judges by admission alone: `N` refusals in a row are each `Present`, and the shard still
//! takes `N - 1` further keys. A claim kept by each refusal would turn a later refusal into `IndexFull`.
//!
//! The sibling test runs the same steps with a second key that is not present: the publication succeeds,
//! the report moves by one visible key and one commit with no claim left, and the shard then takes `N - 2`
//! further keys. It shows that the same steps with an absent key move the report and use one admission, so
//! the unchanged report and the `N - 1` admissions of the refused call belong to the refusal.
//!
//! The test-only publish takes its claim and drops it inside one gate hold, so `reserved` reads zero before
//! and after every call here; the tests reject a refusal that keeps its claim.

use super::allocation::RetireOutcome;
use super::owner::Storage;
use super::publish_tests::{
    TRIES, budget, candidates, completed, discard, index_config, install_seam, one_chain, refs,
    report, storage,
};
use super::test_platform::TestPlatform;
use super::{AllocationId, PublishError, ShardReport};
use crate::index::Key;

/// The shard's limit `N` on visible keys plus additional-key claims.
const LIMIT: usize = 4;

/// Slots for `N` published objects, one refused owner held across the fill, and the owner refused at `N`.
const SLOTS: usize = LIMIT + 4;

#[unit_fixture]
/// A one-shard storage with limit `LIMIT` whose keys of one high nibble share a chain.
fn one_shard() -> Storage<TestPlatform> {
    let limits = [LIMIT];
    let config = index_config(&limits, (1, 1), 1);
    let mut storage = storage(SLOTS, &config);
    install_seam(&mut storage, one_chain);
    storage
}

#[unit_fixture]
/// Key `n` of the one chain: the first byte's high nibble is 2 for every `n < 16`, and each `n` has its
/// own fingerprint under `one_chain`.
fn chained(n: u8) -> Key {
    assert!(n < 16);
    super::publish_tests::key(0x20 + n)
}

/// Publishes a fresh owner of `key`, which the test expects to succeed.
fn publish(storage: &Storage<TestPlatform>, key: Key) -> AllocationId {
    match completed(storage, key).publish(TRIES, &mut budget()) {
        Ok(id) => id,
        Err((_, error)) => panic!("the publication of key {:#x} was refused {error:?}", key[0]),
    }
}

/// Offers a fresh owner of `key`, which the test expects to be refused, and returns the refusal after
/// handing the owner's block back.
fn refused(storage: &Storage<TestPlatform>, key: Key) -> PublishError {
    let (owner, error) = completed(storage, key)
        .publish(TRIES, &mut budget())
        .expect_err("the publication is refused");
    discard(storage, owner);
    error
}

#[test]
fn a_present_refusal_returns_the_owner_and_the_claim_and_leaves_the_shard_as_it_was() {
    let storage = one_shard();
    let first = publish(&storage, chained(0));
    let owner = completed(&storage, chained(0));
    let second = owner.id();

    let before = report(&storage, 0);
    assert_eq!(
        before,
        ShardReport {
            terminal: false,
            visible: 1,
            reserved: 0,
            failed_tries: 0,
            lost_capacity: 0,
            ..before
        },
        "one key is visible and no claim is held before the refused call"
    );
    let first_refs = refs(&storage, first);
    let ledger = storage.pool_report().unwrap().ledger.unwrap();
    assert_eq!(
        refs(&storage, second),
        0,
        "a completed owner's object is idle"
    );

    let (owner, error) = owner
        .publish(TRIES, &mut budget())
        .expect_err("an equal fingerprint is visible");
    assert_eq!(error, PublishError::Present);
    assert_eq!(owner.id(), second, "the refusal hands the same owner back");

    let after = report(&storage, 0);
    assert_eq!(
        after.reserved, 0,
        "the additional-key claim the refused call took before its walk is released"
    );
    assert_eq!(
        after, before,
        "a Present refusal leaves the shard's report unchanged"
    );
    assert_eq!(
        candidates(&storage, &chained(0)),
        [first],
        "the first object is still the key's one mapping"
    );
    assert_eq!(
        refs(&storage, first),
        first_refs,
        "the first object's count"
    );
    assert_eq!(
        refs(&storage, second),
        0,
        "the refused owner's object carries no anchor"
    );
    assert_eq!(
        storage.pool_report().unwrap().ledger.unwrap(),
        ledger,
        "the owner's incarnation, record and payload charges are untouched"
    );

    // The shard's limit still admits every key it admitted before the refusal.
    let mut published = vec![first];
    for n in 1..LIMIT as u8 {
        published.push(publish(&storage, chained(n)));
        let now = report(&storage, 0);
        assert_eq!(
            (now.visible, now.reserved),
            (usize::from(n) + 1, 0),
            "key {n} is admitted after the refusal and leaves no claim"
        );
    }
    assert_eq!(candidates(&storage, &chained(0)), published);
    let full = report(&storage, 0);
    assert_eq!(
        refused(&storage, chained(LIMIT as u8)),
        PublishError::IndexFull,
        "the key past N is refused by the limit"
    );
    assert_eq!(report(&storage, 0), full);
    // At `V = N` the claim is refused before the walk, so a present key reads `IndexFull` and nothing is
    // claimed.
    assert_eq!(refused(&storage, chained(0)), PublishError::IndexFull);
    assert_eq!(report(&storage, 0), full);

    // The refused owner is whole: it replaces the first object, which needs no additional-key claim.
    let replacement = match owner.replace(TRIES, &mut budget()) {
        Ok(replacement) => replacement,
        Err((_, error)) => panic!("the refused owner's replacement was refused {error:?}"),
    };
    assert_eq!(replacement.id, second);
    assert_eq!(replacement.replaced, Some((first, RetireOutcome::Recorded)));
    published[0] = second;
    assert_eq!(candidates(&storage, &chained(0)), published);
    let replaced = report(&storage, 0);
    assert_eq!((replaced.visible, replaced.reserved), (LIMIT, 0));
}

#[test]
fn repeated_present_refusals_cost_the_shard_no_admission() {
    let storage = one_shard();
    let first = publish(&storage, chained(0));
    // A refusal that kept its claim would fill `V + P_index` to `N` after `N - 1` rounds, and the next
    // round would read `IndexFull`.
    for round in 0..LIMIT {
        assert_eq!(
            refused(&storage, chained(0)),
            PublishError::Present,
            "refusal {round} of the present key"
        );
    }
    let mut published = vec![first];
    for n in 1..LIMIT as u8 {
        published.push(publish(&storage, chained(n)));
    }
    assert_eq!(candidates(&storage, &chained(0)), published);
    let full = report(&storage, 0);
    assert_eq!((full.visible, full.reserved), (LIMIT, 0));
    assert_eq!(
        refused(&storage, chained(LIMIT as u8)),
        PublishError::IndexFull
    );
}

#[test]
fn an_absent_key_is_published_and_leaves_no_claim() {
    let storage = one_shard();
    let first = publish(&storage, chained(0));
    let owner = completed(&storage, chained(1));
    let second = owner.id();
    let before = report(&storage, 0);
    let first_refs = refs(&storage, first);

    let published = match owner.publish(TRIES, &mut budget()) {
        Ok(id) => id,
        Err((_, error)) => panic!("the absent key was refused {error:?}"),
    };
    assert_eq!(published, second);
    let after = report(&storage, 0);
    assert_eq!(
        after,
        ShardReport {
            sequence: before.sequence + 2,
            visible: 2,
            reserved: 0,
            ..before
        },
        "the commit adds one visible key in one sequence step and leaves no claim"
    );
    assert_eq!(candidates(&storage, &chained(0)), [first, second]);
    assert_eq!(refs(&storage, first), first_refs);
    assert_eq!(
        refs(&storage, second),
        first_refs,
        "the published object carries the anchor the first carries"
    );

    for n in 2..LIMIT as u8 {
        publish(&storage, chained(n));
    }
    let full = report(&storage, 0);
    assert_eq!((full.visible, full.reserved), (LIMIT, 0));
    assert_eq!(
        refused(&storage, chained(LIMIT as u8)),
        PublishError::IndexFull
    );
}

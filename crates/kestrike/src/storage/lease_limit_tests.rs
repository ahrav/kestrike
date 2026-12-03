//! A fill's lease credits and the claim of an overflow bucket.
//!
//! `place_claim::claim` takes the fill's lease credits before
//! it walks the chain, and every refusal except `Corrupt` leaves the chain, the
//! stack and `reserved` unchanged.
//!
//! The scene fills one chain's base bucket with fourteen keys that a hash seam
//! routes to it, so a fifteenth key of the chain needs an overflow bucket from
//! the shard's free stack. The refusal comes from the lease credits: a held
//! lease and a credit reserved directly leave none of a fill's two `Shared`
//! credits under `lease_limit`, so the first is refused. The refusal of the
//! second credit, which returns the first, is
//! `publication_tests::a_lease_limit_refusal_where_a_pop_is_needed_leaves_the_stack_untouched`.

use super::lease::{Credit, reserve_credit, return_credit};
use super::publication_tests::{
    BUCKET, chain_keys, chain_state, chain_storage, drain, fill_base, missing, pops_bucket_zero,
    reserved,
};
use super::publish_tests::budget;
use super::volume_fixture::{Device, arena_with};
use super::writable::FillReserveError;

/// One held lease and one credit reserved directly leave no credit under
/// `lease_limit == 2`, so the fill's first credit is refused. The reservation
/// ends `LeaseLimit` with the shard report, the free stack, the chain and the
/// held credits as they were, and once both credits return the same key pops
/// overflow bucket zero.
#[test]
fn a_first_credit_refusal_where_a_pop_is_needed_changes_nothing() {
    let storage = chain_storage(2);
    let buffers = arena_with(4, 17);
    let mut dev = Device::new(&storage, &buffers);
    let overflow = storage.index.as_ref().unwrap().geometry.shards()[0].overflow;
    let keys = chain_keys();
    let held = fill_base(&storage, &mut dev, &keys, 1);
    reserve_credit(&storage, 2, Credit::Shared, &mut budget()).unwrap();
    let before = chain_state(&storage);
    assert_eq!((before.0.visible, before.0.reserved), (BUCKET, 0));
    assert_eq!(before.0.free_overflow, overflow);
    assert_eq!(before.2, (None, 0));
    assert_eq!(before.3, 2, "premise: both credits held");

    assert_eq!(
        reserved(&storage, &keys[BUCKET], &[14; 20]).err(),
        Some(FillReserveError::LeaseLimit),
        "premise: the lease credits refuse the reservation"
    );
    assert_eq!(
        chain_state(&storage),
        before,
        "a LeaseLimit refusal changes no stack, report, chain or credit"
    );
    missing(&storage, &keys[BUCKET]);

    return_credit(&storage, Credit::Shared);
    drop(held);
    drain(&storage);
    pops_bucket_zero(&storage, &mut dev, &keys, overflow);
}

/// The counterpart without the fault: the same scene with no lease held, so both
/// credits are free. The reservation passes and pops overflow bucket zero.
#[test]
fn with_both_credits_free_the_fifteenth_key_pops_bucket_zero() {
    let storage = chain_storage(2);
    let buffers = arena_with(4, 17);
    let mut dev = Device::new(&storage, &buffers);
    let overflow = storage.index.as_ref().unwrap().geometry.shards()[0].overflow;
    let keys = chain_keys();
    let held = fill_base(&storage, &mut dev, &keys, 0);
    assert!(held.is_empty());
    let before = chain_state(&storage);
    assert_eq!(
        (before.0.visible, before.0.free_overflow),
        (BUCKET, overflow)
    );
    assert_eq!((before.2, before.3), ((None, 0), 0));
    pops_bucket_zero(&storage, &mut dev, &keys, overflow);
}

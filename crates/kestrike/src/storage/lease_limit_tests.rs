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

use super::ExtentLease;
use super::lease::{Credit, reserve_credit, return_credit};
use super::owner::Storage;
use super::publication_tests::{
    chain_words, credits, drain, free_stack, missing, publish, reserved,
};
use super::publish_tests::{
    PAGE, budget, candidates, index_config, install_seam, key, one_chain, report, storage_config,
    storage_from,
};
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, arena_with};
use super::writable::FillReserveError;
use crate::index::{IndexConfig, Key};

/// Pairs of one bucket: fourteen keys of one chain fill its base bucket.
const BUCKET: usize = 14;

/// A storage of one shard with room for a full base bucket and keys beyond
/// it, `lease_limit` lease credits, and the seam that routes every key whose
/// first byte shares a high nibble to one base bucket.
fn storage(lease_limit: usize) -> Storage<TestPlatform> {
    let index = IndexConfig {
        fills: &[16],
        ..index_config(&[16], (1, 1), 1)
    };
    let config = super::config::StorageConfig {
        lease_limit,
        object_rights: 8,
        ..storage_config(20)
    };
    let mut storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    install_seam(&mut storage, one_chain);
    storage
}

/// Fifteen keys of one base bucket, `0x11 >> 4`, with distinct fingerprints.
fn chain_keys() -> [Key; BUCKET + 1] {
    std::array::from_fn(|n| key(0x11 + n as u8))
}

/// Publishes the first fourteen keys, which fill the base bucket, and
/// returns the leases of the last `held` of them; the others are dropped.
fn fill_base<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    keys: &[Key],
    held: usize,
) -> Vec<ExtentLease<'s, TestPlatform>> {
    let mut leases = Vec::new();
    for (n, k) in keys[..BUCKET].iter().enumerate() {
        let lease = publish(storage, dev, k, &[n as u8; 20]).unwrap();
        if n >= BUCKET - held {
            leases.push(lease);
        }
    }
    drain(storage);
    leases
}

/// The state a refusal must leave as it was: the shard report (`visible`,
/// `reserved`, `free_overflow`, the sequence), the free stack below its top,
/// the base bucket's link with overflow bucket zero's control word, and the
/// lease credits held.
fn state(
    storage: &Storage<TestPlatform>,
) -> (
    super::shards::ShardReport,
    Vec<usize>,
    (Option<usize>, u64),
    usize,
) {
    (
        report(storage, 0),
        free_stack(storage),
        chain_words(storage),
        credits(storage),
    )
}

/// The fifteenth key's fill pops overflow bucket zero: the base bucket links
/// to it, it holds one pair, and the free stack is one entry shorter.
fn pops_bucket_zero<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    keys: &[Key],
    overflow: usize,
) {
    let lease = publish(storage, dev, &keys[BUCKET], &[14; 20]).unwrap();
    assert_eq!(report(storage, 0).free_overflow, overflow - 1);
    assert_eq!(report(storage, 0).visible, BUCKET + 1);
    assert_eq!(chain_words(storage), (Some(0), 1));
    assert!(candidates(storage, &keys[BUCKET]).contains(&lease.id()));
}

/// One held lease and one credit reserved directly leave no credit under
/// `lease_limit == 2`, so the fill's first credit is refused. The reservation
/// ends `LeaseLimit` with the shard report, the free stack, the chain and the
/// held credits as they were, and once both credits return the same key pops
/// overflow bucket zero.
#[test]
fn a_first_credit_refusal_where_a_pop_is_needed_changes_nothing() {
    let storage = storage(2);
    let buffers = arena_with(4, 17);
    let mut dev = Device::new(&storage, &buffers);
    let overflow = storage.index.as_ref().unwrap().geometry.shards()[0].overflow;
    let keys = chain_keys();
    let held = fill_base(&storage, &mut dev, &keys, 1);
    reserve_credit(&storage, 2, Credit::Shared, &mut budget()).unwrap();
    let before = state(&storage);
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
        state(&storage),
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
    let storage = storage(2);
    let buffers = arena_with(4, 17);
    let mut dev = Device::new(&storage, &buffers);
    let overflow = storage.index.as_ref().unwrap().geometry.shards()[0].overflow;
    let keys = chain_keys();
    let held = fill_base(&storage, &mut dev, &keys, 0);
    assert!(held.is_empty());
    let before = state(&storage);
    assert_eq!(
        (before.0.visible, before.0.free_overflow),
        (BUCKET, overflow)
    );
    assert_eq!((before.2, before.3), ((None, 0), 0));
    pops_bucket_zero(&storage, &mut dev, &keys, overflow);
}

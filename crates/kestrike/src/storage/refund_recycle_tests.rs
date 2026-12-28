//! A refund that frees the last held pair of an overflow bucket returns the bucket to the shard's free stack:
//! the predecessor on the chain takes the bucket's link, and the chain's other pairs keep their places.
//!
//! Every test builds one chain under the `one_chain` seam in a shard of two overflow buckets and two fill
//! records. A fill that reserves while the chain has no free pair claims the first pair of an overflow bucket
//! popped from the stack, as a pending pair. The tests end that claim by the fill service pass behind an abort
//! and by an invalidation's revocation, and read the shard report, the chain's links and a lookup of the chain.
//!
//! - The tail bucket: 14 visible keys fill the base bucket and a fill's claim pops overflow bucket 0. Behind
//!   the refund the base bucket links nothing, both overflow buckets are on the stack, and the next
//!   publication pops a bucket again and is found last.
//! - The middle bucket: the claim's bucket is linked ahead of a second overflow bucket that holds a visible
//!   key. Behind the refund the base bucket links the second bucket and the key behind it is still found.
//! - The twin: the claim's bucket also holds a visible key, so the refund leaves it linked.
//! - The invalidation: the tail test's claim, ended by an invalidation of the fill's key, whose revocation
//!   refunds the place inside its own commit.
//! - The replacement: a fill of a key the base bucket holds publishes over the incumbent's pair and cancels
//!   its pending pair inside the publication's commit.
//!
//! A refund that leaves its emptied bucket linked fails every test but the twin's on the free-stack count and
//! on the base bucket's link.

use super::admission::Decision;
use super::attempt_tests::{begin, invalidate, service};
use super::budget::WorkBudget;
use super::owner::Storage;
use super::publish_tests::{
    PAGE, TRIES, budget, candidates, completed, index_config, install_seam, key, one_chain,
    storage_config, storage_from,
};
use super::test_platform::TestPlatform;
use super::volume_fixture;
use super::{AllocationId, WritableFill};
use crate::index::{BucketView, IndexConfig, Key, OverflowLink, PAIRS, ShardIndex};

/// The overflow buckets of the scene's shard.
const OVERFLOW: usize = 2;

/// Key `n` of the chain: every such key shares the base bucket and the tag under `one_chain`.
fn chain_key(n: u8) -> Key {
    let mut k = key(0x11);
    k[1] = n;
    k
}

/// A shard of 32 visible keys, two overflow buckets, a depth of two links and two fill records, whose keys
/// of one high nibble share a chain.
fn scene() -> Storage<TestPlatform> {
    let limits = [32usize];
    let fills = [2usize];
    let config = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 2), 2)
    };
    let mut storage = storage_from(&storage_config(48), &config, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    install_seam(&mut storage, one_chain);
    storage
}

/// Publishes keys `keys` of the chain, in order.
fn publish(storage: &Storage<TestPlatform>, keys: std::ops::Range<u8>) -> Vec<AllocationId> {
    keys.map(|n| {
        completed(storage, chain_key(n))
            .publish(TRIES, &mut budget())
            .unwrap()
    })
    .collect()
}

/// A fill of chain key `n` that reserved, so it holds a pending pair on the chain.
fn reserved(storage: &Storage<TestPlatform>, n: u8) -> WritableFill<'_, '_, TestPlatform> {
    let Decision::Admit(admitted) = storage.decide_admission(Some(4), Some(20)) else {
        panic!("premise: the fill's lengths are admitted");
    };
    let attempt = begin(storage, &chain_key(n)).expect("premise: a free fill record");
    attempt
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
        .expect("premise: the reservation claims its place")
}

/// The chain at one moment: the visible keys, the counted claims, the buckets on the free stack, and the
/// overflow bucket that the base bucket, overflow bucket 0 and overflow bucket 1 each link.
#[derive(Debug, PartialEq, Eq)]
struct Sample {
    visible: usize,
    reserved: usize,
    free: usize,
    links: [Option<usize>; 1 + OVERFLOW],
}

fn sample(storage: &Storage<TestPlatform>) -> Sample {
    let route = storage.route(&chain_key(0)).unwrap();
    let index = storage.index.as_ref().unwrap();
    let shard = index.image.shard(ShardIndex(0)).unwrap();
    let base = index.geometry.shards()[0].base;
    // SAFETY: the index mapping is live and nothing else holds the gate.
    let buckets = &unsafe { shard.tables(&index.mapping) }.buckets;
    let link = |bucket: usize| OverflowLink::decode(buckets[bucket].next());
    let report = storage.shard_report(ShardIndex(0)).unwrap();
    Sample {
        visible: report.visible,
        reserved: report.reserved,
        free: report.free_overflow,
        links: [link(route.bucket()), link(base), link(base + 1)],
    }
}

/// The 14 keys that fill the base bucket, with no overflow bucket linked and no claim held.
const BASE_FULL: Sample = Sample {
    visible: PAIRS,
    reserved: 0,
    free: OVERFLOW,
    links: [None, None, None],
};

#[test]
fn an_aborted_fill_s_claim_alone_in_the_tail_overflow_bucket_frees_the_bucket_at_its_refund() {
    let storage = scene();
    let keys = PAIRS as u8;
    let mut published = publish(&storage, 0..keys);
    assert_eq!(
        sample(&storage),
        BASE_FULL,
        "premise: 14 keys fill the base bucket"
    );
    let fill = reserved(&storage, keys);
    let claimed = Sample {
        reserved: 1,
        free: OVERFLOW - 1,
        links: [Some(0), None, None],
        ..BASE_FULL
    };
    assert_eq!(
        sample(&storage),
        claimed,
        "premise: the claim popped overflow bucket 0 and the base bucket links it"
    );

    fill.abort();
    assert_eq!(
        service(&storage).released,
        1,
        "premise: the pass frees the record"
    );
    assert_eq!(
        sample(&storage),
        BASE_FULL,
        "the refund left its emptied overflow bucket linked and off the free stack"
    );
    assert_eq!(candidates(&storage, &chain_key(0)), published);

    // The next key of the chain pops a bucket again and is found behind the base bucket's 14.
    published.extend(publish(&storage, keys..keys + 1));
    let popped = Sample {
        visible: PAIRS + 1,
        free: OVERFLOW - 1,
        links: [Some(0), None, None],
        ..BASE_FULL
    };
    assert_eq!(sample(&storage), popped);
    assert_eq!(candidates(&storage, &chain_key(0)), published);
}

#[test]
fn a_refund_that_empties_the_middle_overflow_bucket_hands_its_link_to_the_base_bucket() {
    let storage = scene();
    let keys = PAIRS as u8;
    let base = publish(&storage, 0..keys);
    // The claim takes pair 0 of overflow bucket 0; 13 keys fill the bucket's other pairs and one more key
    // pops overflow bucket 1 behind it.
    let fill = reserved(&storage, 100);
    let middle = publish(&storage, keys..2 * keys - 1);
    let tail = publish(&storage, 2 * keys - 1..2 * keys);
    for (n, id) in (keys..).zip(&middle) {
        storage
            .remove(&chain_key(n), *id, TRIES, &mut budget())
            .unwrap();
    }
    let before = Sample {
        visible: PAIRS + 1,
        reserved: 1,
        free: 0,
        links: [Some(0), Some(1), None],
    };
    assert_eq!(
        sample(&storage),
        before,
        "premise: overflow bucket 0 holds the pending pair alone, linked between the base bucket and bucket 1"
    );

    fill.abort();
    assert_eq!(
        service(&storage).released,
        1,
        "premise: the pass frees the record"
    );
    let after = Sample {
        reserved: 0,
        free: 1,
        links: [Some(1), None, None],
        ..before
    };
    assert_eq!(
        sample(&storage),
        after,
        "the base bucket does not link overflow bucket 1 in the emptied bucket's place"
    );
    let found: Vec<AllocationId> = base.iter().chain(&tail).copied().collect();
    assert_eq!(candidates(&storage, &chain_key(0)), found);
}

#[test]
fn a_refund_beside_a_visible_pair_leaves_the_overflow_bucket_linked() {
    let storage = scene();
    let keys = PAIRS as u8;
    let mut published = publish(&storage, 0..keys);
    let fill = reserved(&storage, 100);
    published.extend(publish(&storage, keys..keys + 1));

    fill.abort();
    assert_eq!(
        service(&storage).released,
        1,
        "premise: the pass frees the record"
    );
    let twin = Sample {
        visible: PAIRS + 1,
        free: OVERFLOW - 1,
        links: [Some(0), None, None],
        ..BASE_FULL
    };
    assert_eq!(
        sample(&storage),
        twin,
        "overflow bucket 0 holds key 14, so it stays linked"
    );
    assert_eq!(candidates(&storage, &chain_key(0)), published);
}

#[test]
fn an_invalidation_that_revokes_a_fill_frees_the_overflow_bucket_its_claim_held_alone() {
    let storage = scene();
    let keys = PAIRS as u8;
    let published = publish(&storage, 0..keys);
    let fill = reserved(&storage, keys);
    assert_eq!(
        sample(&storage).links,
        [Some(0), None, None],
        "premise: the claim popped overflow bucket 0"
    );

    let invalidation = invalidate(&storage, &chain_key(keys)).unwrap();
    assert!(
        invalidation.revoked.is_some() && invalidation.removed.is_none(),
        "premise: the invalidation revoked the fill and removed no resident"
    );
    assert_eq!(
        sample(&storage),
        BASE_FULL,
        "the revocation's refund left its emptied overflow bucket linked and off the free stack"
    );
    assert_eq!(candidates(&storage, &chain_key(0)), published);

    fill.abort();
    assert_eq!(
        service(&storage).released,
        1,
        "premise: the pass frees the record"
    );
    assert_eq!(sample(&storage), BASE_FULL);
}

#[test]
fn a_publication_that_replaces_its_key_s_incumbent_frees_the_overflow_bucket_its_claim_held_alone()
{
    let storage = scene();
    let keys = PAIRS as u8;
    let mut published = publish(&storage, 0..keys);
    let buffers = volume_fixture::arena();
    let (mut volume, control) = volume_fixture::attach(&storage, &buffers);
    // A fill of key 0, which the base bucket already holds: its claim finds no free pair on the chain.
    let mut fill = reserved(&storage, 0);
    assert_eq!(
        sample(&storage).links,
        [Some(0), None, None],
        "premise: the claim popped overflow bucket 0"
    );
    let payload: Vec<u8> = chain_key(0)[..4].iter().copied().chain([3; 20]).collect();
    volume_fixture::receive_all(&mut fill, &mut volume, &control, &payload, 64);
    volume_fixture::settle(&mut volume, &control);
    let lease = fill
        .publish(&mut volume, u64::MAX, TRIES, &mut WorkBudget::new(1 << 16))
        .expect("premise: the fill publishes");
    published[0] = lease.id();
    drop(lease);

    assert_eq!(
        sample(&storage),
        BASE_FULL,
        "the replacement's refund left its emptied overflow bucket linked and off the free stack"
    );
    assert_eq!(
        candidates(&storage, &chain_key(0)),
        published,
        "the replacement stands in its incumbent's pair and the 13 other keys in theirs"
    );
}

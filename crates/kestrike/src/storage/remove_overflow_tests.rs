//! A removal that clears the last held pair of an overflow bucket unlinks the bucket through
//! the predecessor the same walk recorded and pushes it to the shard's free stack; every other
//! pair, bucket and chain keeps its contents and position.
//!
//! Every test builds one chain under the `one_chain` seam in a shard with two overflow buckets:
//! the base bucket holds the first 14 keys, overflow bucket 0 the next 14 and overflow bucket 1
//! the rest. A test publishes its keys, removes a run of them exactly, and then publishes more
//! keys into the chain. It reads the shard report, the three buckets' links and a lookup of the
//! chain before the removals, after them and after the later publications.
//!
//! - The tail bucket's only pair: 15 keys, key 14 removed. The base bucket's link becomes none,
//!   the free stack grows from one bucket to two, the 14 other keys are found in their order,
//!   and the next publication into the chain takes overflow bucket 0 again and is found last.
//!
//! - The middle bucket: 30 keys, keys 14 to 27 removed. The base bucket links overflow bucket
//!   1, the free stack grows from none to one, keys 28 and 29 are found behind the base
//!   bucket's 14, and the thirteenth later publication takes overflow bucket 0 again behind
//!   overflow bucket 1.
//!
//! - The twin: 16 keys, key 15 removed. Overflow bucket 0 still holds key 14, so it stays
//!   linked and the free stack keeps its one bucket.
//!
//! Each test reads its observations into a value, lets the storage go, and then asserts. A
//! removal that ends in a refusal may have poisoned the shard's gate; the test then reads no
//! lookup and publishes nothing more, and the storage is forgotten.

use std::ops::Range;

use super::allocation::RetireOutcome;
use super::owner::Storage;
use super::publish_tests::{
    TRIES, budget, candidates, completed, index_config, install_seam, key, one_chain, storage,
};
use super::remove::RemoveError;
use super::test_platform::TestPlatform;
use super::{AllocationId, PublishError, ShardReport};
use crate::index::{BucketView, Key, OverflowLink, PAIRS, ShardIndex};

/// The overflow buckets of the scene's shard.
const OVERFLOW: usize = 2;

/// Key `n` of the chain: every such key shares the base bucket and the tag under `one_chain`.
fn chain_key(n: u8) -> Key {
    let mut k = key(0x11);
    k[1] = n;
    k
}

/// The chain at one moment.
#[derive(Debug, PartialEq, Eq)]
struct Sample {
    /// The shard report, `None` when the shard gave none.
    report: Option<ShardReport>,
    /// The overflow bucket each bucket links: the base bucket, overflow bucket 0, overflow bucket 1.
    links: [Option<usize>; 1 + OVERFLOW],
    /// The identities a lookup by a chain key resolves, read only while every removal so far ended in a
    /// retirement.
    found: Option<Vec<AllocationId>>,
}

fn sample(storage: &Storage<TestPlatform>, settled: bool) -> Sample {
    let route = storage.route(&chain_key(0)).unwrap();
    let index = storage.index.as_ref().unwrap();
    let shard = index.image.shard(ShardIndex(0)).unwrap();
    let geometry = index.geometry.shards()[0];
    // SAFETY: the index mapping is live and nothing else holds the gate.
    let buckets = &unsafe { shard.tables(&index.mapping) }.buckets;
    let link = |bucket: usize| OverflowLink::decode(buckets[bucket].next());
    Sample {
        report: storage.shard_report(ShardIndex(0)),
        links: [
            link(route.bucket()),
            link(geometry.base),
            link(geometry.base + 1),
        ],
        found: settled.then(|| candidates(storage, &chain_key(0))),
    }
}

/// What one history showed.
#[derive(Debug)]
struct Observed {
    /// Premise: the shard has the scene's overflow buckets.
    overflow: usize,
    /// Premise: the chain before the removals.
    before: Sample,
    removals: Vec<Result<RetireOutcome, RemoveError>>,
    /// The chain after the removals.
    after: Sample,
    /// The later publications, in key order.
    later: Vec<Result<AllocationId, PublishError>>,
    /// The chain after the later publications.
    end: Sample,
}

/// Publishes keys `0..keys` into the chain, removes the keys of `removed` exactly, in order, and then
/// publishes keys `keys..keys + later`. Returns the observation and the first publications' identities
/// in key order.
fn observe(keys: u8, removed: Range<u8>, later: u8) -> (Observed, Vec<AllocationId>) {
    let limits = [32usize];
    let config = index_config(&limits, (1, 2), 2);
    let mut storage = storage(48, &config);
    install_seam(&mut storage, one_chain);
    let overflow = storage.index.as_ref().unwrap().geometry.shards()[0].overflow;
    let published: Vec<AllocationId> = (0..keys)
        .map(|n| {
            completed(&storage, chain_key(n))
                .publish(TRIES, &mut budget())
                .unwrap()
        })
        .collect();
    let before = sample(&storage, true);
    let removals: Vec<_> = removed
        .map(|n| {
            storage.remove(
                &chain_key(n),
                published[usize::from(n)],
                TRIES,
                &mut budget(),
            )
        })
        .collect();
    let settled = removals.iter().all(Result::is_ok);
    let after = sample(&storage, settled);
    let later: Vec<_> = (keys..keys + later)
        .take_while(|_| settled)
        .map(|n| {
            completed(&storage, chain_key(n))
                .publish(TRIES, &mut budget())
                .map_err(|(owner, error)| {
                    // The refused owner is forgotten, so its drop cannot change the shard the test reads next.
                    std::mem::forget(owner);
                    error
                })
        })
        .collect();
    let end = sample(&storage, settled);
    if settled {
        drop(storage);
    } else {
        std::mem::forget(storage);
    }
    let observed = Observed {
        overflow,
        before,
        removals,
        after,
        later,
        end,
    };
    (observed, published)
}

#[unit_fixture]
/// The identities of `later` that were published, in order.
fn accepted(later: &[Result<AllocationId, PublishError>]) -> Vec<AllocationId> {
    later.iter().filter_map(|result| result.ok()).collect()
}

/// The visible count and the free-stack count of a sample's report.
fn counts(sample: &Sample) -> Option<(usize, usize)> {
    sample
        .report
        .map(|report| (report.visible, report.free_overflow))
}

#[test]
fn removing_the_tail_overflow_buckets_only_pair_frees_the_bucket_for_the_next_publication() {
    let keys = PAIRS as u8 + 1;
    let (observed, published) = observe(keys, keys - 1..keys, 1);
    assert_eq!(observed.overflow, OVERFLOW, "premise: two overflow buckets");
    assert_eq!(
        counts(&observed.before),
        Some((usize::from(keys), 1)),
        "premise: 15 visible keys with one overflow bucket on the free stack"
    );
    assert_eq!(
        observed.before.links,
        [Some(0), None, None],
        "premise: the base bucket links overflow bucket 0, the chain's tail"
    );
    assert_eq!(
        observed.before.found.as_ref(),
        Some(&published),
        "premise: every key is found in publication order"
    );

    assert_eq!(observed.removals, [Ok(RetireOutcome::Recorded)]);
    assert_eq!(
        counts(&observed.after),
        Some((PAIRS, 2)),
        "the removal cleared the tail overflow bucket's last held pair and the bucket is not on the shard's free stack"
    );
    assert_eq!(
        observed.after.links,
        [None, None, None],
        "the predecessor still links the emptied overflow bucket"
    );
    assert_eq!(
        observed.after.found,
        Some(published[..PAIRS].to_vec()),
        "another pair of the chain lost its contents or its position"
    );

    let later = accepted(&observed.later);
    assert_eq!(
        observed
            .later
            .iter()
            .map(|result| result.err())
            .collect::<Vec<_>>(),
        [None],
        "the publication after the removal was refused"
    );
    assert_eq!(
        counts(&observed.end),
        Some((usize::from(keys), 1)),
        "the next publication into the full chain did not take a bucket from the free stack"
    );
    assert_eq!(
        observed.end.links,
        [Some(0), None, None],
        "the next publication did not take the recycled overflow bucket"
    );
    let mut expected = published[..PAIRS].to_vec();
    expected.extend(later);
    assert_eq!(
        observed.end.found,
        Some(expected),
        "the new mapping is not found last"
    );
}

#[test]
fn emptying_the_middle_overflow_bucket_relinks_its_successor_and_frees_the_bucket() {
    let keys = 2 * PAIRS as u8 + 2;
    let middle = PAIRS as u8..2 * PAIRS as u8;
    // Overflow bucket 1 holds two keys, so twelve later keys fill it and the thirteenth needs a bucket.
    let later_keys = PAIRS as u8 - 1;
    let (observed, published) = observe(keys, middle, later_keys);
    assert_eq!(observed.overflow, OVERFLOW, "premise: two overflow buckets");
    assert_eq!(
        counts(&observed.before),
        Some((usize::from(keys), 0)),
        "premise: 30 visible keys with both overflow buckets in the chain"
    );
    assert_eq!(
        observed.before.links,
        [Some(0), Some(1), None],
        "premise: the base bucket links overflow bucket 0, which links overflow bucket 1"
    );
    assert_eq!(
        observed.before.found.as_ref(),
        Some(&published),
        "premise: every key is found in publication order"
    );

    assert_eq!(observed.removals, [Ok(RetireOutcome::Recorded); PAIRS]);
    assert_eq!(
        counts(&observed.after),
        Some((PAIRS + 2, 1)),
        "the removals cleared the middle overflow bucket's last held pair and the bucket is not on the shard's free stack"
    );
    assert_eq!(
        observed.after.links,
        [Some(1), None, None],
        "the predecessor does not link the emptied bucket's successor, or the emptied bucket keeps its link"
    );
    let mut expected = published[..PAIRS].to_vec();
    expected.extend(&published[2 * PAIRS..]);
    assert_eq!(
        observed.after.found.as_ref(),
        Some(&expected),
        "another pair of the chain lost its contents or its position"
    );

    let later = accepted(&observed.later);
    assert_eq!(
        observed
            .later
            .iter()
            .filter_map(|result| result.err())
            .collect::<Vec<_>>(),
        [],
        "a publication after the removals was refused"
    );
    assert_eq!(
        counts(&observed.end),
        Some((2 * PAIRS + 1, 0)),
        "the thirteenth later publication did not take a bucket from the free stack"
    );
    assert_eq!(
        observed.end.links,
        [Some(1), None, Some(0)],
        "the thirteenth later publication did not link the recycled bucket behind the tail"
    );
    expected.extend(later);
    assert_eq!(
        observed.end.found,
        Some(expected),
        "the later mappings are not found in publication order behind the kept ones"
    );
}

#[test]
fn removing_one_of_two_pairs_of_the_tail_overflow_bucket_keeps_the_bucket_linked() {
    let keys = PAIRS as u8 + 2;
    let (observed, published) = observe(keys, keys - 1..keys, 1);
    assert_eq!(observed.overflow, OVERFLOW, "premise: two overflow buckets");
    assert_eq!(
        counts(&observed.before),
        Some((usize::from(keys), 1)),
        "premise: 16 visible keys with one overflow bucket on the free stack"
    );
    assert_eq!(
        observed.before.links,
        [Some(0), None, None],
        "premise: the base bucket links overflow bucket 0, the chain's tail"
    );

    assert_eq!(observed.removals, [Ok(RetireOutcome::Recorded)]);
    assert_eq!(
        counts(&observed.after),
        Some((PAIRS + 1, 1)),
        "a removal that left the overflow bucket a held pair changed the free stack"
    );
    assert_eq!(
        observed.after.links,
        [Some(0), None, None],
        "an overflow bucket that still holds a pair was unlinked"
    );
    assert_eq!(
        observed.after.found,
        Some(published[..PAIRS + 1].to_vec()),
        "another pair of the chain lost its contents or its position"
    );

    let later = accepted(&observed.later);
    assert_eq!(
        observed
            .later
            .iter()
            .map(|result| result.err())
            .collect::<Vec<_>>(),
        [None],
        "the publication after the removal was refused"
    );
    assert_eq!(
        counts(&observed.end),
        Some((usize::from(keys), 1)),
        "a publication into the linked bucket's free pair took a bucket from the free stack"
    );
    assert_eq!(observed.end.links, [Some(0), None, None]);
    let mut expected = published[..PAIRS + 1].to_vec();
    expected.extend(later);
    assert_eq!(
        observed.end.found,
        Some(expected),
        "the new mapping is not found last"
    );
}

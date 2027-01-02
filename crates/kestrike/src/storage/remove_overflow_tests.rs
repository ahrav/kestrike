//! A removal that clears the last held pair of an overflow bucket unlinks the bucket through
//! the predecessor the same walk recorded and pushes it to the shard's free stack; every other
//! pair, bucket and chain keeps its contents and position.
//!
//! Three tests, listed here, build one chain under the `one_chain` seam in a shard with two overflow
//! buckets: the base bucket holds the first 14 keys, overflow bucket 0 the next 14 and overflow
//! bucket 1 the rest. Each publishes its keys, removes a run of them exactly, and then publishes more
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
//! Each of these three reads its observations into a value, lets the storage go, and then
//! asserts. A removal that ends in a refusal may have poisoned the shard's gate; the test then
//! reads no lookup and publishes nothing more, and the storage is forgotten.
//!
//! A bucket that a cancelled pending pair left linked and empty goes back at a later removal from
//! the chain, wherever it stands there. Two tests start from a chain with one or two of its
//! overflow buckets emptied that way. Two more start from a fill's own place: one from a key
//! that is invalidated while its fill is open, and one from a replacement in each of two chains,
//! behind which a third chain of the shard is filled. One test damages the count of an open fill's
//! claim and holds that the removal finds it ahead of the chain's visits.

use std::cell::Cell;
use std::ops::Range;
use std::sync::atomic::Ordering;

use super::allocation::RetireOutcome;
use super::attempt::FillServiceError;
use super::attempt_tests::{invalidate, service, shard_control};
use super::budget::WorkBudget;
use super::owner::Storage;
use super::publication_tests::{
    BUCKET, chain_keys, chain_state, chain_storage, chain_words, drain, fill_base, free_stack,
    publish, reserved,
};
use super::publish_tests::{
    PAGE, TRIES, budget, candidates, completed, index_config, install_seam, key, one_chain, report,
    storage, storage_config, storage_from,
};
use super::remove::RemoveError;
use super::tables::SlotIndex;
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, arena_with};
use super::{AllocationId, InvalidateError, PublishError, ShardReport};
use crate::index::{
    Bucket, BucketView, HASH_CHARGE, Identity, IndexConfig, Key, OverflowLink, PAIRS, ScanWork,
    ShardIndex, read_stable, scan_chain, still,
};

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
    /// The overflow bucket each bucket links: the base bucket, then overflow bucket 0 and on.
    links: Vec<Option<usize>>,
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
        links: std::iter::once(route.bucket())
            .chain((0..geometry.overflow).map(|overflow| geometry.base + overflow))
            .map(link)
            .collect(),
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

/// The shard's buckets and the count of its base buckets, which the overflow buckets follow.
fn buckets(storage: &Storage<TestPlatform>) -> (&[Bucket], usize) {
    let index = storage.index().unwrap();
    // SAFETY: the storage is live, so the index mapping is owned, and its borrow keeps it so.
    let buckets = unsafe {
        let shard = index.image.shard(ShardIndex(0)).unwrap();
        shard.buckets(&index.mapping)
    };
    (buckets, index.geometry.shards()[0].base)
}

/// A chain of `keys` keys whose overflow buckets of `emptied` are linked and hold no pair: every
/// published identity in key order, and those still mapped, in the same order. The base bucket links
/// the overflow buckets as `order` names them, and the keys fill the chain in that order. A pending
/// pair keeps each emptied bucket linked while its keys are removed, and every pending pair is
/// cancelled last, as a refund cancels a fill's. It takes the pair of the bucket's first key, so a
/// bucket to empty holds two keys or more.
fn chain_with_empty(
    keys: u8,
    order: &[usize],
    emptied: &[usize],
) -> (Storage<TestPlatform>, Vec<AllocationId>, Vec<AllocationId>) {
    let mut storage = storage(48, &index_config(&[16 * order.len()], (3, 4), order.len()));
    install_seam(&mut storage, one_chain);
    let publish = |n: u8| {
        completed(&storage, chain_key(n))
            .publish(TRIES, &mut budget())
            .unwrap()
    };
    let mut published: Vec<AllocationId> = (0..keys).map(publish).collect();
    if *order == [1, 0] {
        // Overflow bucket 0 goes back to the stack ahead of bucket 1, so the same keys pop bucket 1
        // first when they are published again.
        for n in PAIRS as u8..keys {
            let id = published[usize::from(n)];
            storage
                .remove(&chain_key(n), id, TRIES, &mut budget())
                .unwrap();
        }
        published.truncate(PAIRS);
        published.extend((PAIRS as u8..keys).map(publish));
    }
    let mut kept = published.clone();
    let tag = storage.route(&chain_key(0)).unwrap().tag();
    // No publication committed this identity: the chain's keys take at most 46 of the 48 slots.
    let pending = AllocationId::new(SlotIndex(47), 1);
    assert!(!published.contains(&pending));
    {
        let (buckets, base) = buckets(&storage);
        for &overflow in emptied {
            let at = order.iter().position(|&linked| linked == overflow).unwrap();
            let first = PAIRS * (1 + at);
            let held = &published[first..published.len().min(first + PAIRS)];
            for (at, &id) in held.iter().enumerate() {
                if at + 1 == held.len() {
                    assert!(buckets[base + overflow].reserve_pair(0, tag, pending));
                }
                let k = chain_key((first + at) as u8);
                storage.remove(&k, id, TRIES, &mut budget()).unwrap();
                kept.retain(|kept| *kept != id);
            }
        }
        for &overflow in emptied {
            assert!(buckets[base + overflow].cancel_pair(0));
            assert_eq!(buckets[base + overflow].control(), 0);
        }
    }
    (storage, published, kept)
}

/// One removal from a chain: the key removed, and the links, the free stack and the visits paid that
/// it must leave.
type Removal = (u8, &'static [Option<usize>], &'static [usize], usize);

/// The keys, the order of the links and the emptied buckets that [`chain_with_empty`] takes, and the
/// removals from that chain in turn.
type Scene = (u8, &'static [usize], &'static [usize], &'static [Removal]);

/// A removal that empties no bucket itself returns the first empty bucket of its chain: one behind
/// the cleared pair's bucket, one behind a bucket that holds keys, or one ahead of the cleared pair's.
/// Of two empty buckets, one removal returns the first and the next one the second, and the first is
/// the one nearer the base bucket in the chain, also where its number is the higher and where the
/// cleared pair's own bucket, which keeps another pair, stands between the two. A removal that
/// empties its own bucket returns that one and leaves another empty one to the next removal. The
/// other keys keep their places. Each removal pays one visit for each bucket of the chain as it
/// stood, so one where no link is pays for the base bucket alone.
#[test]
fn a_removal_returns_the_first_empty_bucket_its_chain_links() {
    let scenes: [Scene; 7] = [
        (30, &[0, 1], &[0], &[(0, &[Some(1), None, None], &[0], 3)]),
        (30, &[0, 1], &[1], &[(0, &[Some(0), None, None], &[1], 3)]),
        (30, &[0, 1], &[0], &[(29, &[Some(1), None, None], &[0], 3)]),
        (
            30,
            &[0, 1],
            &[0, 1],
            &[
                (0, &[Some(1), None, None], &[0], 3),
                (1, &[None, None, None], &[0, 1], 2),
                (2, &[None, None, None], &[0, 1], 1),
            ],
        ),
        (
            30,
            &[1, 0],
            &[0, 1],
            &[
                (0, &[Some(0), None, None], &[1], 3),
                (1, &[None, None, None], &[1, 0], 2),
            ],
        ),
        (
            29,
            &[0, 1],
            &[0],
            &[
                (28, &[Some(0), None, None], &[1], 3),
                (0, &[None, None, None], &[1, 0], 2),
            ],
        ),
        (
            44,
            &[0, 1, 2],
            &[0, 2],
            &[(28, &[Some(1), None, Some(2), None], &[0], 4)],
        ),
    ];
    for (keys, order, emptied, removals) in scenes {
        let (storage, published, mut kept) = chain_with_empty(keys, order, emptied);
        let before = sample(&storage, true);
        let mut links = vec![None; 1 + order.len()];
        links[0] = Some(order[0]);
        for link in order.windows(2) {
            links[1 + link[0]] = Some(link[1]);
        }
        assert_eq!(
            (before.links, free_stack(&storage)),
            (links, vec![]),
            "premise: every overflow bucket is linked in the order {order:?}, {emptied:?} empty"
        );
        assert_eq!(
            before.found.as_ref(),
            Some(&kept),
            "premise: a lookup finds the published keys less the removed ones"
        );
        for &(n, links, free, visits) in removals {
            let id = published[usize::from(n)];
            let mut paid = budget();
            storage.remove(&chain_key(n), id, TRIES, &mut paid).unwrap();
            kept.retain(|kept| *kept != id);
            let after = sample(&storage, true);
            assert_eq!(
                (
                    &after.links[..],
                    &free_stack(&storage)[..],
                    after.found.as_ref()
                ),
                (links, free, Some(&kept)),
                "{keys} keys, links {order:?}, buckets {emptied:?} emptied, key {n} removed"
            );
            assert_eq!(
                paid.counters().visits,
                visits,
                "{keys} keys, links {order:?}, buckets {emptied:?} emptied, key {n} removed"
            );
        }
    }
}

/// A bucket as a scan reads it, with an act that runs once, ahead of the scan's first load of it.
struct Interposed<'b> {
    bucket: &'b Bucket,
    act: Cell<Option<&'b dyn Fn()>>,
}

impl BucketView for Interposed<'_> {
    fn control(&self) -> u64 {
        if let Some(act) = self.act.take() {
            act();
        }
        self.bucket.control()
    }

    fn next(&self) -> usize {
        self.bucket.next()
    }

    fn identity(&self, pair: usize) -> Identity {
        self.bucket.identity(pair)
    }
}

/// A lookup that followed the link to an empty bucket before a removal unlinked it can read the bucket's
/// cleared link and end its scan there, short of the two mapped keys behind it. The removal's bracket
/// moved the sequence, so the second sequence load differs from the first, and a lookup that starts
/// behind the removal finds every mapped key. One thread runs the scan and, between two of its loads,
/// the whole removal.
///
/// The test makes the loads of `Observation::attempt` itself, in that function's order and with its
/// `read_stable`, `scan_chain` and `still`, since nothing in a test build runs between the two sequence
/// loads of an attempt. It shows that the copy of this scan fails the check. It does not show that an
/// attempt makes the check, discards the copy and is followed by another: the models of
/// `index/scan_model.rs` search the orders of a reader's and a writer's steps for that rule, over the
/// same three functions, an attempt of their own and a shard with one overflow bucket.
#[test]
fn the_copy_of_a_scan_that_meets_the_unlink_of_an_empty_bucket_fails_the_sequence_check() {
    let (storage, published, _) = chain_with_empty(30, &[0, 1], &[0]);
    let (buckets, base) = buckets(&storage);
    let route = storage.route(&chain_key(0)).unwrap();
    let remove = || {
        storage
            .remove(&chain_key(0), published[0], TRIES, &mut budget())
            .unwrap();
    };
    let view: Vec<Interposed<'_>> = (buckets.iter().enumerate())
        .map(|(at, bucket)| Interposed {
            bucket,
            act: Cell::new((at == base).then_some(&remove as &dyn Fn())),
        })
        .collect();
    let sequence = &shard_control(&storage).sequence;
    let started = read_stable(sequence).unwrap();
    let mut scratch = [Identity::unpack(0); (1 + OVERFLOW) * PAIRS];
    let (start, tag) = (route.bucket(), route.tag());
    let mut work = ScanWork::default();
    let copied = scan_chain(&view, base, start, OVERFLOW, tag, &mut scratch, &mut work).unwrap();
    let slots = |ids: &[AllocationId]| ids.iter().map(|id| id.slot_index()).collect::<Vec<_>>();
    let torn: Vec<usize> = (scratch[..copied].iter())
        .map(|identity| identity.slot as usize)
        .collect();
    assert_eq!(
        torn,
        slots(&published[..PAIRS]),
        "premise: the scan ended in the unlinked bucket, short of the keys behind it"
    );
    assert!(
        !still(sequence, started),
        "a copy that lacks two mapped keys passes its sequence check"
    );
    let mut mapped = published[1..PAIRS].to_vec();
    mapped.extend(&published[2 * PAIRS..]);
    assert_eq!(candidates(&storage, &chain_key(0)), mapped);
}

/// An invalidation whose key is visible in an overflow bucket and has an open fill's place in the same
/// bucket clears the one pair and refunds the other, which leaves the bucket linked and empty. The
/// chain's next removal returns it to the top of the stack by its overflow index, which the revoked
/// fill's end leaves there: it refunds nothing again.
#[test]
fn a_bucket_that_an_invalidation_s_refund_emptied_goes_back_at_the_chain_s_next_removal() {
    let storage = chain_storage(16);
    let buffers = arena_with(4, 17);
    let mut dev = Device::new(&storage, &buffers);
    let keys = chain_keys();
    fill_base(&storage, &mut dev, &keys, 0);
    let whole = report(&storage, 0).free_overflow;
    drop(publish(&storage, &mut dev, &keys[BUCKET], &[14; 20]).unwrap());
    let open = reserved(&storage, &keys[BUCKET], &[15; 20]).unwrap();
    let state = || {
        let report = report(&storage, 0);
        (
            report.visible,
            report.reserved,
            report.free_overflow,
            chain_words(&storage).0,
            free_stack(&storage),
        )
    };
    assert_eq!(
        state(),
        (BUCKET + 1, 1, whole - 1, Some(0), vec![1]),
        "premise: the visible pair and the open fill's share overflow bucket 0"
    );
    // An occupied lane is the occupancy bit below the tag's low three bits, and a pending one the
    // three bits set above a clear occupancy bit.
    let tag = u64::from(storage.route(&keys[BUCKET]).unwrap().tag());
    assert_eq!(
        chain_words(&storage).1,
        0b1110 << 4 | (tag & 0b111) << 1 | 1,
        "premise: pair 0 is occupied, pair 1 is pending and no other lane is held"
    );
    let ended = invalidate(&storage, &keys[BUCKET]).unwrap();
    assert!(ended.removed.is_some() && ended.revoked.is_some());
    assert_eq!(
        chain_words(&storage).1,
        0,
        "the refund left the bucket a lane that is not clear"
    );
    assert_eq!(state(), (BUCKET, 0, whole - 1, Some(0), vec![1]));
    assert!(invalidate(&storage, &keys[0]).unwrap().removed.is_some());
    assert_eq!(
        state(),
        (BUCKET - 1, 0, whole, None, vec![1, 0]),
        "the chain's next removal did not return the empty bucket"
    );
    drop(open);
    service(&storage);
    assert_eq!(state(), (BUCKET - 1, 0, whole, None, vec![1, 0]));
}

/// An invalidation of a key that is visible in the base bucket, with a replacement of it open whose
/// claim the shard does not count, refuses `Corrupt` and poisons the gate, also where its budget ends
/// ahead of the one visit behind the pair. With the claim counted, the same budget refuses
/// `BudgetExhausted` and leaves the gate open, so it pays the walk to the pair and the scan of the fill
/// table and nothing behind them. Neither refusal changes the pair, the links or the stack.
#[test]
fn a_claim_that_the_shard_does_not_count_is_corrupt_ahead_of_the_visits_behind_the_pair() {
    // The fill table's records, which the scan for the key's fill visits whole.
    const RECORDS: usize = 16;
    // The hash pass, the gate attempt, and the base bucket's visit with one comparison for each of its
    // pairs and one for the identity in the first; then the records' visits and one comparison, for the
    // open fill's key.
    const PAID: usize = HASH_CHARGE + 1 + 1 + (BUCKET + 1) + RECORDS + 1;
    let storage = chain_storage(16);
    let buffers = arena_with(4, 17);
    let mut dev = Device::new(&storage, &buffers);
    let keys = chain_keys();
    fill_base(&storage, &mut dev, &keys, 0);
    let open = reserved(&storage, &keys[0], &[14; 20]).unwrap();
    let (buckets, base) = buckets(&storage);
    let pair = &buckets[storage.route(&keys[0]).unwrap().bucket()];
    let state = || {
        (
            chain_state(&storage),
            buckets[base].next(),
            (pair.control(), pair.identity(0)),
        )
    };
    assert_eq!(
        (chain_words(&storage).0, free_stack(&storage)),
        (Some(0), vec![1]),
        "premise: the open replacement's place stands in overflow bucket 0, behind the pair"
    );
    for (counted, refusal) in [
        (1, InvalidateError::BudgetExhausted),
        (0, InvalidateError::Corrupt),
    ] {
        let claims = &shard_control(&storage).reserved;
        claims.store(counted, Ordering::Relaxed);
        let before = state();
        let mut paid = WorkBudget::new(PAID);
        let ended = storage.invalidate(&keys[0], TRIES, &mut paid);
        assert_eq!(
            (ended.err(), paid.remaining(), paid.counters().visits),
            (Some(refusal), 0, 1 + RECORDS),
            "{counted} claims counted"
        );
        assert_eq!(state(), before, "{counted} claims counted");
    }
    assert_eq!(
        storage.service_fills(ShardIndex(0), TRIES, &mut budget()),
        Err(FillServiceError::Poisoned)
    );
    std::mem::forget(open);
}

/// A replacement in a chain whose base bucket is full pops an overflow bucket
/// for its place, publishes over the incumbent's pair and leaves the bucket
/// linked and empty; the chain's next removal returns it to the stack. In a
/// shard of 28 keys and two overflow buckets, two chains are each filled,
/// replaced once and then invalidated whole. Each has its bucket back on the
/// stack from its first removal on: one bucket holds both later places, so
/// the last assertion alone would pass with the other bucket stranded. A
/// third chain with 14 visible keys is then admitted a replacement and a
/// fifteenth key, 16 places of the 28.
#[test]
fn a_replacement_that_popped_a_bucket_leaves_it_for_another_chain() {
    let index = IndexConfig {
        fills: &[16],
        ..index_config(&[2 * BUCKET], (1, 1), 1)
    };
    let mut storage = storage_from(&storage_config(48), &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    install_seam(&mut storage, one_chain);
    let buffers = arena_with(4, 17);
    let mut dev = Device::new(&storage, &buffers);
    let chain =
        |high: u8| -> [Key; BUCKET + 1] { std::array::from_fn(|n| key((high << 4) + 1 + n as u8)) };
    assert_eq!(report(&storage, 0).free_overflow, 2, "premise: two buckets");
    for high in [1, 2] {
        let keys = chain(high);
        fill_base(&storage, &mut dev, &keys, 0);
        drop(publish(&storage, &mut dev, &keys[0], &[high; 20]).unwrap());
        let at = storage.route(&keys[0]).unwrap().bucket();
        let donor = || {
            let link = OverflowLink::decode(buckets(&storage).0[at].next());
            (link, free_stack(&storage))
        };
        assert_eq!(
            donor(),
            (Some(0), vec![1]),
            "premise: the replacement left overflow bucket 0 in chain {high}"
        );
        for k in &keys[..BUCKET] {
            assert!(invalidate(&storage, k).unwrap().removed.is_some());
            assert_eq!(
                donor(),
                (None, vec![1, 0]),
                "a removal left chain {high} its empty bucket"
            );
        }
        drain(&storage);
    }
    let idle = report(&storage, 0);
    assert_eq!(
        (idle.visible, idle.reserved),
        (0, 0),
        "premise: the shard holds no key and no claim"
    );
    let keys = chain(3);
    fill_base(&storage, &mut dev, &keys, 0);
    let replacement = reserved(&storage, &keys[0], &[3; 20]);
    let fifteenth = reserved(&storage, &keys[BUCKET], &[3; 20]);
    assert_eq!(
        (replacement.err(), fifteenth.err()),
        (None, None),
        "a shard with 14 of its 28 keys refused a place"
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

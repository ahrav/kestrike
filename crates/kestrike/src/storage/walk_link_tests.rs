//! The gate holder's walk refuses a malformed link as `Corrupt` and poisons the shard gate.
//!
//! A malformed chain is caught by the publisher's or remover's walk, which poisons the gate. These tests
//! cover the gate holder's half: `publish::follow`, the one place the walks of a publication and of an exact
//! removal read a bucket's link. A link is malformed when its overflow index lies at or past the shard's
//! overflow count, or when it leaves a bucket that is already `depth` links deep.
//!
//! Every scene publishes keys of one chain, reads the chain's shape from the raw link words, and plants one
//! malformed link in the chain's last bucket through `Bucket::corrupt`, keeping the bucket's control word. A
//! poisoned gate refuses every later call whatever the walk does, so each judged call is the first mutation
//! after its planting, on a storage of its own:
//!
//! - a publication of a new key into the chain refuses `PublishError::Corrupt`, leaves the shard report as it
//!   was and the gate poisoned (the next publication refuses `Contended`, the next removal `Poisoned`);
//! - an exact removal of an identity the chain does not hold (an allocation completed under a key of the
//!   chain and never published), which must walk the whole chain, refuses `RemoveError::Corrupt`, never
//!   `Absent`, with the same report and the same poisoned gate.
//!
//! Premises, checked before any other assertion: the chain has the shape the planting needs (for a link out
//! of range the last bucket is fewer than `depth` links deep, so only the range can refuse it; for a link
//! past the depth bound the last bucket is exactly `depth` links deep and the planted index is in range, so
//! only the depth can refuse it), and the planted word reads back.
//!
//! The intact scenes run the same steps on the same shapes with the chain intact: the publication succeeds,
//! the removal of the absent identity is `Absent`, and the gate stays open.
//!
//! Each test computes what the storage did into plain values inside the scene, drops the storage, and asserts
//! last, so a failed check ends in the test's own result line.

use super::owner::Storage;
use super::publish_tests::{
    TRIES, budget, completed, discard, index_config, install_seam, one_chain, report, storage,
};
use super::remove::RemoveError;
use super::test_platform::TestPlatform;
use super::{AllocationId, PublishError};
use crate::index::{BucketView, Key, OverflowLink};

/// A storage's sizes and the keys published before the planting.
#[derive(Debug, Clone, Copy)]
struct Shape {
    slots: usize,
    limit: usize,
    /// The index's depth bound: links a chain may follow from its base bucket.
    depth: usize,
    /// Keys of the one chain published first.
    published: u8,
}

/// One key in the base bucket, which a depth bound of 1 lets link once.
const SHALLOW: Shape = Shape {
    slots: 8,
    limit: 4,
    depth: 1,
    published: 1,
};
/// One key in the base bucket under a depth bound of 0, which allows no link at all.
const NO_LINKS: Shape = Shape {
    slots: 8,
    limit: 4,
    depth: 0,
    published: 1,
};
/// Fifteen keys under a depth bound of 1: fourteen fill the base bucket and the fifteenth sits in an overflow
/// bucket, which is one link deep. The limit leaves room for the judged publication and the one after it.
const ONE_LINK: Shape = Shape {
    slots: 36,
    limit: 32,
    depth: 1,
    published: 15,
};

/// The malformed link a scene plants in the chain's last bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// None: the chain stays intact.
    Intact,
    /// A link to overflow index `count + past`, at or past the shard's overflow count.
    OutOfRange { past: usize },
    /// A link to an overflow index in range, out of a bucket already `depth` links deep.
    PastDepth,
}

/// The first mutation after the planting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Judged {
    /// A publication of a new key into the chain.
    Publish,
    /// An exact removal of an allocation completed under a new key of the chain and never published: every
    /// pair of the chain matches its tag and none names it, so the removal walks the whole chain.
    RemoveAbsent,
}

/// What the judged call returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Published,
    PublishRefused(PublishError),
    Removed,
    RemoveRefused(RemoveError),
}

/// What one scene showed.
#[derive(Debug)]
struct Seen {
    /// Links from the base bucket to the chain's last bucket, before the planting.
    links: usize,
    /// The index's depth bound.
    depth: usize,
    /// The shard's overflow count.
    overflow: usize,
    /// The overflow index the planted link names, read back from the bucket; `None` with the chain intact.
    planted: Option<usize>,
    /// The judged call's outcome.
    outcome: Outcome,
    /// Whether the shard report after the judged call equals the report before it.
    report_unchanged: bool,
    /// Visible entries before the judged call and after it.
    visible: (usize, usize),
    /// The next publication's refusal, `None` when it published.
    next_publish: Option<PublishError>,
    /// The refusal of the next exact removal of the first published key, `None` when it removed.
    next_remove: Option<RemoveError>,
}

#[unit_fixture]
/// Key `n` of the one chain: `one_chain` gives every `n` one base bucket and one tag, both from the first
/// byte's high half, which is zero here, and a fingerprint that holds a byte sum differing for every `n`.
fn chained(n: u8) -> Key {
    let mut key = [0u8; 32];
    key[0] = 1;
    key[30] = n;
    key
}

#[unit_fixture]
/// The chain's last bucket as the raw link words give it: its index in the shard's buckets, the links
/// followed to reach it, and the shard's overflow count.
fn chain_end(storage: &Storage<TestPlatform>) -> (usize, usize, usize) {
    let route = storage.route(&chained(0)).unwrap();
    let index = storage.index.as_ref().unwrap();
    let shard = index.image.shard(route.shard()).unwrap();
    // SAFETY: the index mapping is live and no publisher or remover runs.
    let buckets = unsafe { shard.buckets(&index.mapping) };
    let (mut at, mut links) = (route.bucket(), 0);
    while let Some(overflow) = OverflowLink::decode(buckets[at].next()) {
        assert!(
            overflow < shard.geometry.overflow && links < buckets.len(),
            "premise chain-well-formed-before-planting: link {links} names overflow {overflow}"
        );
        at = shard.geometry.base + overflow;
        links += 1;
    }
    (at, links, shard.geometry.overflow)
}

#[unit_fixture]
/// Plants `fault` in the chain's last bucket `at`, keeping its control word, and returns the overflow index
/// the bucket's link then reads as.
fn plant(
    storage: &Storage<TestPlatform>,
    fault: Fault,
    at: usize,
    overflow: usize,
) -> Option<usize> {
    let route = storage.route(&chained(0)).unwrap();
    let index = storage.index.as_ref().unwrap();
    let shard = index.image.shard(route.shard()).unwrap();
    // SAFETY: the index mapping is live and no publisher or remover runs.
    let buckets = unsafe { shard.buckets(&index.mapping) };
    let target = match fault {
        Fault::Intact => return None,
        Fault::OutOfRange { past } => overflow + past,
        // The next overflow bucket after the last one, or overflow bucket 0 from a base bucket.
        Fault::PastDepth => match at.checked_sub(shard.geometry.base) {
            Some(last) => (last + 1) % overflow,
            None => 0,
        },
    };
    let bucket = &buckets[at];
    bucket.corrupt(
        bucket.control(),
        OverflowLink::encode(target).unwrap().raw(),
    );
    OverflowLink::decode(bucket.next())
}

#[unit_fixture]
/// Builds a storage of `shape`, publishes its keys into one chain, plants `fault`, runs `judged` as the first
/// mutation, then one more publication and one more removal.
fn scene(shape: Shape, fault: Fault, judged: Judged) -> Seen {
    let limits = [shape.limit];
    let config = index_config(&limits, (1, 1), shape.depth);
    let mut storage = storage(shape.slots, &config);
    install_seam(&mut storage, one_chain);
    let published: Vec<AllocationId> = (0..shape.published)
        .map(|n| {
            completed(&storage, chained(n))
                .publish(TRIES, &mut budget())
                .unwrap()
        })
        .collect();
    let (at, links, overflow) = chain_end(&storage);
    let planted = plant(&storage, fault, at, overflow);

    let before = report(&storage, 0);
    let outcome = match judged {
        Judged::Publish => match completed(&storage, chained(100)).publish(TRIES, &mut budget()) {
            Ok(_) => Outcome::Published,
            Err((owner, error)) => {
                discard(&storage, owner);
                Outcome::PublishRefused(error)
            }
        },
        Judged::RemoveAbsent => {
            let unpublished = completed(&storage, chained(101));
            let removed = storage.remove(&chained(101), unpublished.id(), TRIES, &mut budget());
            discard(&storage, unpublished);
            match removed {
                Ok(_) => Outcome::Removed,
                Err(error) => Outcome::RemoveRefused(error),
            }
        }
    };
    let after = report(&storage, 0);

    let next_publish = match completed(&storage, chained(102)).publish(TRIES, &mut budget()) {
        Ok(_) => None,
        Err((owner, error)) => {
            discard(&storage, owner);
            Some(error)
        }
    };
    let next_remove = storage
        .remove(&chained(0), published[0], TRIES, &mut budget())
        .err();
    drop(storage);
    Seen {
        links,
        depth: shape.depth,
        overflow,
        planted,
        outcome,
        report_unchanged: after == before,
        visible: (before.visible, after.visible),
        next_publish,
        next_remove,
    }
}

#[unit_fixture]
/// The premises of a planted scene: the chain's shape and the planted word are what the fault needs.
fn premises(seen: &Seen, fault: Fault) {
    match fault {
        Fault::Intact => assert_eq!(
            seen.planted, None,
            "premise chain-intact: the intact chain's last bucket has a link: {seen:?}"
        ),
        Fault::OutOfRange { past } => {
            assert!(
                seen.links < seen.depth,
                "premise depth-allows-the-link: the last bucket is already at the depth bound, so the depth \
                 and not the range could refuse the planted link: {seen:?}"
            );
            assert_eq!(
                seen.planted,
                Some(seen.overflow + past),
                "premise planted-link-out-of-range: the link does not read back: {seen:?}"
            );
        }
        Fault::PastDepth => {
            assert_eq!(
                seen.links, seen.depth,
                "premise last-bucket-at-the-depth-bound: the last bucket is not `depth` links deep: {seen:?}"
            );
            assert!(
                seen.planted.is_some_and(|planted| planted < seen.overflow),
                "premise planted-link-in-range: the range and not the depth could refuse the planted link: \
                 {seen:?}"
            );
        }
    }
}

/// The faults on the shapes that isolate them: a link at and past the overflow count where the depth bound
/// allows a link, and an in-range link out of a bucket at the depth bound, for the bounds 0 and 1.
const PLANTED: [(Shape, Fault); 4] = [
    (SHALLOW, Fault::OutOfRange { past: 0 }),
    (SHALLOW, Fault::OutOfRange { past: 9 }),
    (NO_LINKS, Fault::PastDepth),
    (ONE_LINK, Fault::PastDepth),
];

/// The publisher's walk: a publication of a new key into a chain with a malformed link refuses `Corrupt`,
/// publishes nothing, leaves the shard report unchanged and poisons the gate.
#[test]
fn a_publication_into_a_chain_with_a_malformed_link_is_corrupt_and_poisons_the_gate() {
    let seen: Vec<(Fault, Seen)> = PLANTED
        .iter()
        .map(|&(shape, fault)| (fault, scene(shape, fault, Judged::Publish)))
        .collect();

    for (fault, seen) in &seen {
        premises(seen, *fault);
    }
    for (fault, seen) in &seen {
        assert_eq!(
            seen.outcome,
            Outcome::PublishRefused(PublishError::Corrupt),
            "the publisher's walk refuses the malformed link ({fault:?}) as Corrupt: {seen:?}"
        );
        assert!(
            seen.report_unchanged,
            "the refused publication leaves the shard report unchanged ({fault:?}): {seen:?}"
        );
        assert_eq!(
            (seen.next_publish, seen.next_remove),
            (Some(PublishError::Contended), Some(RemoveError::Poisoned)),
            "the walk poisons the gate, so the next publication and removal are refused ({fault:?}): \
             {seen:?}"
        );
    }
}

/// The remover's walk: an exact removal of an identity the chain does not hold walks to the malformed link
/// and refuses `Corrupt`, never `Absent`, leaves the shard report unchanged and poisons the gate.
#[test]
fn a_removal_that_walks_to_a_malformed_link_is_corrupt_never_absent() {
    let seen: Vec<(Fault, Seen)> = PLANTED
        .iter()
        .map(|&(shape, fault)| (fault, scene(shape, fault, Judged::RemoveAbsent)))
        .collect();

    for (fault, seen) in &seen {
        premises(seen, *fault);
    }
    for (fault, seen) in &seen {
        assert_eq!(
            seen.outcome,
            Outcome::RemoveRefused(RemoveError::Corrupt),
            "the remover's walk refuses the malformed link ({fault:?}) as Corrupt, never Absent: \
             {seen:?}"
        );
        assert!(
            seen.report_unchanged,
            "the refused removal leaves the shard report unchanged ({fault:?}): {seen:?}"
        );
        assert_eq!(
            (seen.next_publish, seen.next_remove),
            (Some(PublishError::Contended), Some(RemoveError::Poisoned)),
            "the walk poisons the gate, so the next publication and removal are refused ({fault:?}): \
             {seen:?}"
        );
    }
}

/// The same shapes and steps with the chain intact. The publication lands, the removal of the
/// absent identity is `Absent` and changes nothing, and the gate stays open for the next publication and the
/// next removal.
#[test]
fn the_same_chains_intact_publish_and_remove() {
    let shapes = [SHALLOW, NO_LINKS, ONE_LINK];
    let published: Vec<Seen> = shapes
        .iter()
        .map(|&shape| scene(shape, Fault::Intact, Judged::Publish))
        .collect();
    let removed: Vec<Seen> = shapes
        .iter()
        .map(|&shape| scene(shape, Fault::Intact, Judged::RemoveAbsent))
        .collect();

    for seen in published.iter().chain(&removed) {
        premises(seen, Fault::Intact);
    }
    for seen in &published {
        assert_eq!(
            seen.outcome,
            Outcome::Published,
            "an intact chain takes the new key: {seen:?}"
        );
        assert_eq!(
            seen.visible.1,
            seen.visible.0 + 1,
            "the publication adds one visible entry: {seen:?}"
        );
    }
    for seen in &removed {
        assert_eq!(
            seen.outcome,
            Outcome::RemoveRefused(RemoveError::Absent),
            "an intact chain that does not hold the identity answers Absent: {seen:?}"
        );
        assert!(
            seen.report_unchanged,
            "an Absent removal leaves the shard report unchanged: {seen:?}"
        );
    }
    for seen in published.iter().chain(&removed) {
        assert_eq!(
            (seen.next_publish, seen.next_remove),
            (None, None),
            "the gate stays open: the next publication and the removal of a published key succeed: {seen:?}"
        );
    }
}

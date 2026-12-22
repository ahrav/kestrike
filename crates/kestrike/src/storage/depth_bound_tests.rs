//! The placement walk returns "the free pair `end` names, or, with none, one overflow bucket popped from the
//! stack for `end`'s tail to link", and "`IndexFull` when the chain is at its depth bound or the stack is empty".
//!
//! Every key gets one tag and one base bucket through the hash seam, and distinct keys are published into that
//! one chain until its base bucket and its `D` overflow buckets hold 14 pairs each. The shard still has room
//! under its limit `N` and a free overflow bucket on its stack, so the depth bound is the only reason left to
//! refuse. The next distinct key must be refused `IndexFull` with the shard report as it was and every
//! published key still found, in the order it was placed. The tests run it at `D = 1` and at `D = 0`, where the
//! fifteenth key of a chain is the one refused and no overflow bucket is ever popped.
//!
//! The twin runs the same steps with one key fewer, so the chain has one free pair left, and its insert is
//! accepted.

use super::owner::Storage;
use super::publish_tests::{
    TRIES, budget, candidates, completed, discard, index_config, install_seam, key, one_chain,
    report, storage,
};
use super::test_platform::TestPlatform;
use super::{AllocationId, PublishError, ShardReport};
use crate::index::Key;

/// The pairs one bucket holds.
const PAIRS: u8 = 14;

/// The shard's limit `N`: above the 28 pairs of the longest chain a test fills, so the limit never refuses.
const LIMIT: usize = 32;

#[unit_fixture]
/// Key `n` of the chain: the seam gives keys whose first byte is 0x10 one tag and one base bucket.
fn colliding(n: u8) -> Key {
    let mut colliding = key(0x10);
    colliding[1] = n;
    colliding
}

#[unit_fixture]
/// A one-shard storage of depth bound `depth` whose seam puts every colliding key in one chain, with the
/// first `count` colliding keys published, their allocations in placement order, and the shard's overflow
/// buckets.
fn chain_of(depth: usize, count: u8) -> (Storage<TestPlatform>, Vec<AllocationId>, usize) {
    let limits = [LIMIT];
    let config = index_config(&limits, (1, 1), depth);
    let mut storage = storage(36, &config);
    install_seam(&mut storage, one_chain);
    let overflow = storage.index.as_ref().unwrap().geometry.shards()[0].overflow;
    let published = (0..count)
        .map(|n| {
            completed(&storage, colliding(n))
                .publish(TRIES, &mut budget())
                .expect("premise: a key that fits the chain is published")
        })
        .collect();
    (storage, published, overflow)
}

#[unit_fixture]
/// Publishes colliding key `n` and returns the insert's own result with the shard report right after it. A
/// refused owner's block is returned once the report is read.
fn insert(storage: &Storage<TestPlatform>, n: u8) -> (Result<(), PublishError>, ShardReport) {
    match completed(storage, colliding(n)).publish(TRIES, &mut budget()) {
        Ok(_) => (Ok(()), report(storage, 0)),
        Err((owner, error)) => {
            let after = report(storage, 0);
            discard(storage, owner);
            (Err(error), after)
        }
    }
}

/// The premises of [`refused_at`]: the visible keys, whether the limit has room, and whether the overflow stack
/// holds a free bucket and has given out one for each link of the chain.
type Premises = (u64, bool, bool);

/// What [`refused_at`] reports of the insert: its result, whether the report is unchanged, and whether the scan
/// still returns every published key in order.
type Judged = (Result<(), PublishError>, bool, bool);

#[unit_fixture]
/// What the insert of one more key into a chain filled through `depth` overflow buckets shows: the premises
/// that leave the depth bound as the only cause of a refusal, then the insert's result, whether the report
/// is unchanged and whether the scan still returns every published key in order.
fn refused_at(depth: usize) -> (Premises, Judged) {
    let full = PAIRS * (1 + depth as u8);
    let (storage, published, overflow) = chain_of(depth, full);
    let before = report(&storage, 0);
    let premises = (
        before.visible as u64,
        before.visible < LIMIT,
        before.free_overflow > 0 && before.free_overflow == overflow - depth,
    );
    let (outcome, after) = insert(&storage, full);
    let refused = outcome == Err(PublishError::IndexFull);
    // A chain that took a link past its bound is malformed, so only a refused insert is followed by a scan.
    let found = refused && candidates(&storage, &colliding(0)) == published;
    let judged = (outcome, after == before, found);
    if refused {
        drop(storage);
    } else {
        // The storage is left as it stands: no later walk meets a chain past its bound.
        std::mem::forget(storage);
    }
    (premises, judged)
}

/// With `D = 1`, a chain whose base bucket and one overflow bucket are full refuses the next key
/// `IndexFull`, though the shard has room under `N` and a free overflow bucket.
#[test]
fn a_chain_full_through_its_one_overflow_bucket_refuses_the_next_key_index_full() {
    let (premises, judged) = refused_at(1);
    assert_eq!(
        premises,
        (28, true, true),
        "premise: 28 keys fill the chain while the limit and the overflow stack have room"
    );
    assert_eq!(
        judged,
        (Err(PublishError::IndexFull), true, true),
        "IndexFull when the chain is at its depth bound, with the shard unchanged"
    );
}

/// With `D = 0` every key stays in its base bucket: the fifteenth key of a chain is refused `IndexFull` and
/// no overflow bucket leaves the stack.
#[test]
fn with_depth_zero_the_fifteenth_key_of_a_chain_is_refused_index_full() {
    let (premises, judged) = refused_at(0);
    assert_eq!(
        premises,
        (14, true, true),
        "premise: 14 keys fill the base bucket while the limit and the whole overflow stack have room"
    );
    assert_eq!(
        judged,
        (Err(PublishError::IndexFull), true, true),
        "IndexFull when the chain is at its depth bound, with the shard unchanged"
    );
}

/// The twin: the same chains with one free pair left accept their insert, which takes that pair and pops
/// no overflow bucket.
#[test]
fn a_chain_with_one_free_pair_left_accepts_its_insert() {
    let mut accepted = Vec::new();
    for depth in [1usize, 0] {
        let last = PAIRS * (1 + depth as u8) - 1;
        let (storage, published, _) = chain_of(depth, last);
        let before = report(&storage, 0);
        let (outcome, after) = insert(&storage, last);
        let found = candidates(&storage, &colliding(0));
        accepted.push((
            outcome,
            after.visible == before.visible + 1,
            after.free_overflow == before.free_overflow,
            found.len() == published.len() + 1 && found[..published.len()] == published[..],
        ));
        drop(storage);
    }
    assert_eq!(
        accepted,
        [(Ok(()), true, true, true), (Ok(()), true, true, true)],
        "the free pair the walk's end names takes the key"
    );
}

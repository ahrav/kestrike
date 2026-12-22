//! Once the shared budget is spent, each remaining element of a batch lookup refuses `Contended` before
//! hashing anything, or `Closed` once admission has closed, and its result is written like any other; the batch
//! never returns fewer results than keys.
//!
//! Each scenario publishes four keys (the batch maximum of the fixture) and runs one `Registration::lookup_batch`
//! on a budget that runs out at a chosen element. The cost of one hit is measured by a scalar lookup of the first
//! key on a generous budget. Premises are named `premise:` in their messages.

use super::Registration;
use super::batch::BatchSlot;
use super::batch_tests::{key, publish, ready};
use super::budget::WorkBudget;
use super::lookup::{LookupError, Pause};
use super::lookup_tests::{hit_key, paused};
use super::owner::Storage;
use super::publish_tests::{BATCH_MAX, RETRIES};
use super::test_platform::TestPlatform;
use crate::index::Key;

/// A deadline 100 seconds into the engine's nanosecond timeline, far past the sampled time of 1.
const DEADLINE: u64 = 100 * 1_000_000_000;
const WIDTH: usize = 4;
/// The batch prepays one comparison per slot check and one update per result write.
const PREPAID: usize = 2 * WIDTH;
const GENEROUS: usize = 1024;

/// What one batch call left behind.
struct Seen {
    /// Per output: `None` for an empty slot, `Some(Ok(key))` for a lease on `key`, `Some(Err(e))` for a refusal.
    outputs: Vec<Option<Result<Key, LookupError>>>,
    /// Hash passes the batch charged.
    hashes: usize,
    /// Intervals the batch pinned.
    intervals: u64,
    /// Budget steps left.
    remaining: usize,
}

#[unit_fixture]
fn scene() -> (Storage<TestPlatform>, [Key; WIDTH]) {
    assert_eq!(
        WIDTH, BATCH_MAX,
        "premise: the scenario fills the fixture's batch width"
    );
    let storage = ready();
    storage.platform.ticks(&[Some(1)]);
    let keys = [key(0x31), key(0x32), key(0x33), key(0x34)];
    for k in &keys {
        publish(&storage, *k, DEADLINE, &[k[0]; 24]);
    }
    (storage, keys)
}

#[unit_fixture]
fn intervals(storage: &Storage<TestPlatform>, reader: &Registration<'_, TestPlatform>) -> u64 {
    storage
        .registration_report(reader.index())
        .expect("premise: the reader is registered")
        .intervals
}

#[unit_fixture]
/// The steps one hit costs: a scalar lookup of `key` on a generous budget, its lease dropped.
fn hit_cost(reader: &mut Registration<'_, TestPlatform>, key: &Key) -> usize {
    let mut budget = WorkBudget::new(GENEROUS);
    let lease = reader
        .lookup(key, RETRIES, &mut budget)
        .expect("premise: a scalar lookup of a published key hits");
    assert_eq!(
        hit_key(&lease),
        *key,
        "premise: the scalar hit is on the key asked"
    );
    assert_eq!(
        budget.counters().hashes,
        1,
        "premise: a scalar hit charges one hash pass"
    );
    drop(lease);
    GENEROUS - budget.remaining()
}

fn read(outputs: &[BatchSlot<'_, TestPlatform>]) -> Vec<Option<Result<Key, LookupError>>> {
    outputs
        .iter()
        .map(|slot| {
            slot.as_ref().map(|outcome| match outcome {
                Ok(lease) => Ok(hit_key(lease)),
                Err(error) => Err(*error),
            })
        })
        .collect()
}

#[unit_fixture]
/// One batch over `keys` on a budget of `steps`, with `close` deciding whether admission closes while element 0 is
/// in its final bracket. The batch must complete: `Ok(())` is a premise of every judgment below.
fn batch(
    storage: &Storage<TestPlatform>,
    reader: &mut Registration<'_, TestPlatform>,
    keys: &[Key; WIDTH],
    steps: usize,
    close: bool,
) -> Seen {
    let before = intervals(storage, reader);
    let mut budget = WorkBudget::new(steps);
    let mut outputs: Vec<BatchSlot<'_, TestPlatform>> =
        std::iter::repeat_with(|| None).take(WIDTH).collect();
    let result = if close {
        paused(
            storage,
            Pause::FinalBracket,
            |storage| storage.close(),
            || reader.lookup_batch(keys, &mut outputs, RETRIES, &mut budget),
        )
    } else {
        reader.lookup_batch(keys, &mut outputs, RETRIES, &mut budget)
    };
    assert_eq!(
        result,
        Ok(()),
        "premise: a batch whose prepaid overhead is covered completes"
    );
    let seen = Seen {
        outputs: read(&outputs),
        hashes: budget.counters().hashes,
        intervals: 0,
        remaining: budget.remaining(),
    };
    drop(outputs);
    Seen {
        intervals: intervals(storage, reader) - before,
        ..seen
    }
}

#[unit_fixture]
/// The judgment on one completed batch: every key has a result; the first `hits` are leases on their
/// keys; every later one is `refusal`; and the elements past the spent budget charged no hash and pinned no
/// interval, so the batch's hash passes and pins are those of the `ran` elements that reached the lookup.
fn judge(
    seen: &Seen,
    keys: &[Key; WIDTH],
    hits: usize,
    ran: usize,
    refusal: LookupError,
    case: &str,
) {
    let written = seen.outputs.iter().filter(|slot| slot.is_some()).count();
    assert_eq!(
        written, WIDTH,
        "({case}): the batch returned fewer results than keys: {:?}",
        seen.outputs
    );
    for (i, output) in seen.outputs.iter().enumerate() {
        let expected = if i < hits { Ok(keys[i]) } else { Err(refusal) };
        assert_eq!(
            *output,
            Some(expected),
            "({case}): output {i} of {:?}",
            seen.outputs
        );
    }
    assert_eq!(
        seen.hashes, ran,
        "({case}): an element past the spent budget was charged a hash"
    );
    assert_eq!(
        seen.intervals, ran as u64,
        "({case}): an element past the spent budget pinned an interval"
    );
}

/// (a) A budget of exactly the prepaid slot checks and result writes: no element can pay its guard bundle, and
/// every output is still written `Contended`.
#[test]
fn a_budget_of_the_prepaid_overhead_alone_writes_every_output_contended() {
    let (storage, keys) = scene();
    let mut reader = storage.register().unwrap();
    let seen = batch(&storage, &mut reader, &keys, PREPAID, false);
    judge(
        &seen,
        &keys,
        0,
        0,
        LookupError::Contended,
        "prepaid overhead alone",
    );
    assert_eq!(seen.remaining, 0);
}

/// (b) The prepaid overhead plus the cost of one hit, then of two and of three: the funded elements hit and every
/// element after them is written `Contended`.
#[test]
fn a_budget_spent_by_the_funded_hits_writes_every_later_output_contended() {
    for funded in 1..WIDTH {
        let (storage, keys) = scene();
        let mut reader = storage.register().unwrap();
        let cost = hit_cost(&mut reader, &keys[0]);
        let seen = batch(&storage, &mut reader, &keys, PREPAID + funded * cost, false);
        assert_eq!(
            seen.remaining, 0,
            "premise: {funded} hits spend the budget exactly"
        );
        judge(
            &seen,
            &keys,
            funded,
            funded,
            LookupError::Contended,
            "budget of funded hits",
        );
    }
}

/// (c) As (b) with one funded hit, and admission closes while element 0 is in its final bracket: element 0 refunds
/// its lease and ends `Closed` with the budget spent, and every later output is written `Closed`.
#[test]
fn a_budget_spent_as_admission_closes_writes_every_later_output_closed() {
    let (storage, keys) = scene();
    let mut reader = storage.register().unwrap();
    let cost = hit_cost(&mut reader, &keys[0]);
    let seen = batch(&storage, &mut reader, &keys, PREPAID + cost, true);
    assert!(storage.is_closed(), "premise: the pause closed admission");
    assert_eq!(seen.remaining, 0, "premise: element 0 spends the budget");
    judge(
        &seen,
        &keys,
        0,
        1,
        LookupError::Closed,
        "spent budget after a close",
    );
}

/// The sibling of (a), (b) and (c): the same keys and the same call on a budget that is never spent. Every element
/// hits, each with its own hash pass and pin, so the refusals above come from the spent budget alone.
#[test]
fn a_budget_that_is_never_spent_hits_every_key() {
    let (storage, keys) = scene();
    let mut reader = storage.register().unwrap();
    let cost = hit_cost(&mut reader, &keys[0]);
    let seen = batch(&storage, &mut reader, &keys, GENEROUS, false);
    judge(
        &seen,
        &keys,
        WIDTH,
        WIDTH,
        LookupError::Contended,
        "generous budget",
    );
    assert_eq!(
        GENEROUS - seen.remaining,
        PREPAID + WIDTH * cost,
        "premise: a batch element costs what the scalar hit costs"
    );
}

/// The sibling of (c): admission closes inside element 0 on a budget that is never spent. Every later output is
/// still written, as `Closed`.
#[test]
fn a_close_on_an_unspent_budget_writes_every_later_output_closed() {
    let (storage, keys) = scene();
    let mut reader = storage.register().unwrap();
    let seen = batch(&storage, &mut reader, &keys, GENEROUS, true);
    assert!(storage.is_closed(), "premise: the pause closed admission");
    assert!(seen.remaining > 0, "premise: the budget is not spent");
    let written = seen.outputs.iter().filter(|slot| slot.is_some()).count();
    assert_eq!(
        written, WIDTH,
        "(close, unspent budget): fewer results than keys: {:?}",
        seen.outputs
    );
    assert_eq!(seen.outputs, vec![Some(Err(LookupError::Closed)); WIDTH]);
}

//! Each element of a batch lookup debits its guard bundle and its hash charge where the
//! scalar path does, so a budget that cannot pay them refuses `Contended` with the same counters. Routes
//! are derived ahead only while the remaining budget covers one element's guard bundle and hash charge
//! (`AHEAD`), so the routes derived ahead go unused when an earlier element spends the last of that budget.
//!
//! Every run builds its own storage: one shard, the spreading seam of `storage::publish_tests`, and
//! `WIDTH = 3 * LANES` published keys, three groups of the hasher's widest lane. A run records the batch's
//! or the scalar lookups' outcomes, the budget's counters and the hash passes counted by
//! `crate::index::DERIVATIONS`, lets the storage go, and only then is the record judged.
//!
//! - The lookahead stops: on a budget of the prepayment (one comparison and one update per key) and exactly
//!   one hit, element 0 hits, every later element is `Contended`, one hash is charged, nothing remains, and
//!   the call made the derivations of the prologue and the first iteration only: positions `0..=DEPTH`,
//!   each rounded up to a whole group of the hasher's lane width, and none for a later position.
//! - Sibling, the lookahead goes on: the same batch on a generous budget hits every key, charges one hash
//!   per key and makes one derivation per key, so the count above is the budget's doing.
//! - The charges are the scalar path's: at every allowance of a list that brackets each boundary of the
//!   first two elements, the batch's outcomes, its counters less the prepayment and its remaining budget
//!   equal those of scalar lookups of the same keys in order on that allowance, and the scalar lookups make
//!   one derivation per hash they are charged.

use super::batch::{BatchError, BatchSlot};
use super::batch_tests::{key, publish};
use super::budget::{WorkBudget, WorkCounters};
use super::config::StorageConfig;
use super::lookup::{GUARD_STEPS, LookupError};
use super::owner::Storage;
use super::prepare::{AHEAD, DEPTH};
use super::publish_tests::{
    PAGE, RETRIES, index_config, install_seam, spread, storage_config, storage_from,
};
use super::test_platform::TestPlatform;
use crate::index::{DERIVATIONS, HASH_CHARGE, IndexConfig, Key, LANES};

/// Keys of the batch: three groups of the hasher's widest lane, so a position lies past the two groups the
/// prologue and the first iteration reach on any CPU.
const WIDTH: usize = 3 * LANES;
/// Object slots of the storage and the visible limit of its one shard.
const SLOTS: usize = 32;
/// A deadline 100 seconds into the engine's nanosecond timeline, past the one tick the clock gives.
const DEADLINE: u64 = 100 * 1_000_000_000;
/// Steps no run of `WIDTH` hits spends.
const GENEROUS: usize = 4096;
/// The prepayment of a batch of `WIDTH` keys: one slot check and one result write per key.
const PREPAID: usize = 2 * WIDTH;

/// A storage whose index takes a batch of `WIDTH` keys and whose lease limit lets every key of one be
/// held at once, with the `WIDTH` keys published.
fn published() -> (Storage<TestPlatform>, Vec<Key>) {
    let limits = [SLOTS];
    let index = IndexConfig {
        batch_max: WIDTH,
        ..index_config(&limits, (1, 1), 1)
    };
    let config = StorageConfig {
        lease_limit: WIDTH,
        ..storage_config(SLOTS)
    };
    let mut storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    install_seam(&mut storage, spread);
    storage.platform.ticks(&[Some(1)]);
    let keys: Vec<Key> = (0..WIDTH as u8).map(|n| key(0x40 + n)).collect();
    for key in &keys {
        publish(&storage, *key, DEADLINE, &[key[0]; 24]);
    }
    (storage, keys)
}

#[unit_fixture]
/// Clears this thread's count of hash passes; publishing derives too.
fn clear_derivations() {
    DERIVATIONS.with(|count| count.set(0));
}

/// What one run of the `WIDTH` lookups left behind.
#[derive(Debug, Clone, PartialEq)]
struct Record {
    /// Each element's outcome in key order: the key its lease carries, or its refusal.
    outcomes: Vec<Result<Key, LookupError>>,
    counters: WorkCounters,
    remaining: usize,
    /// Hash passes the run made.
    derivations: usize,
    /// The lane width of the storage's hasher.
    lane_width: usize,
}

#[unit_fixture]
/// One batch lookup of the published keys on a budget of `steps`, on a fresh storage.
fn batch(steps: usize) -> (Result<(), BatchError>, Record) {
    let (storage, keys) = published();
    let mut reader = storage.register().expect("premise: a reader registers");
    let mut outputs: Vec<BatchSlot<'_, TestPlatform>> =
        std::iter::repeat_with(|| None).take(WIDTH).collect();
    let mut budget = WorkBudget::new(steps);
    clear_derivations();
    let entered = reader.lookup_batch(&keys, &mut outputs, RETRIES, &mut budget);
    let derivations = DERIVATIONS.with(std::cell::Cell::get);
    let outcomes = outputs
        .iter()
        .map(|slot| match slot {
            Some(Ok(lease)) => Ok(*lease.key()),
            Some(Err(refused)) => Err(*refused),
            // An unwritten slot cannot equal any expected outcome: no key of the batch is zero.
            None => Ok([0; 32]),
        })
        .collect();
    let record = Record {
        outcomes,
        counters: budget.counters(),
        remaining: budget.remaining(),
        derivations,
        lane_width: storage
            .index()
            .expect("premise: the storage is indexed")
            .hasher
            .lane_width(),
    };
    drop(outputs);
    (entered, record)
}

#[unit_fixture]
/// Scalar lookups of the first `count` published keys in order on one budget of `steps`, on a fresh
/// storage, every lease held until the last lookup returns, as a batch's outputs hold them.
fn scalar(steps: usize, count: usize) -> Record {
    let (storage, keys) = published();
    let mut reader = storage.register().expect("premise: a reader registers");
    let mut budget = WorkBudget::new(steps);
    let mut leases = Vec::new();
    clear_derivations();
    let outcomes = keys[..count]
        .iter()
        .map(|key| {
            reader.lookup(key, RETRIES, &mut budget).map(|lease| {
                let key = *lease.key();
                leases.push(lease);
                key
            })
        })
        .collect();
    let derivations = DERIVATIONS.with(std::cell::Cell::get);
    let record = Record {
        outcomes,
        counters: budget.counters(),
        remaining: budget.remaining(),
        derivations,
        lane_width: storage
            .index()
            .expect("premise: the storage is indexed")
            .hasher
            .lane_width(),
    };
    drop(leases);
    record
}

#[unit_fixture]
/// The steps one hit of the first key costs, measured by a scalar lookup on a fresh storage.
fn hit_charge() -> usize {
    let alone = scalar(GENEROUS, 1);
    assert_eq!(
        alone.outcomes,
        vec![Ok(key(0x40))],
        "premise: a funded scalar lookup of the first key hits"
    );
    assert!(
        GENEROUS - alone.remaining > AHEAD,
        "premise: a hit costs more than the guard bundle and the hash charge"
    );
    GENEROUS - alone.remaining
}

#[unit_fixture]
/// The published keys, as `published` draws them.
fn expected_keys() -> Vec<Key> {
    (0..WIDTH as u8).map(|n| key(0x40 + n)).collect()
}

#[test]
fn a_budget_spent_by_the_first_hit_ends_the_lookahead_at_the_first_iteration() {
    let hit = hit_charge();
    let (entered, record) = batch(PREPAID + hit);

    assert_eq!(entered, Ok(()), "premise: the batch passes its checks");
    let mut outcomes = vec![Err(LookupError::Contended); WIDTH];
    outcomes[0] = Ok(key(0x40));
    assert_eq!(
        (&record.outcomes, record.remaining, record.counters.hashes),
        (&outcomes, 0, HASH_CHARGE),
        "element 0 hits on its own charges, one hash in all, and every later element is refused \
         Contended on the spent budget"
    );
    // The prologue asks for positions `0..DEPTH` and the first iteration for position `DEPTH`; each ask
    // derives the whole group of the hasher's lane width that holds it.
    let width = record.lane_width;
    let through_first_iteration = (DEPTH + 1).div_ceil(width) * width;
    assert!(
        through_first_iteration < WIDTH,
        "premise: the batch has a position past the groups the first iteration reaches"
    );
    assert_eq!(
        record.derivations, through_first_iteration,
        "routes are derived ahead only while the remaining budget covers AHEAD, so a batch whose \
         first element spends the budget derives no route past its first iteration"
    );
}

#[test]
fn a_funded_batch_looks_ahead_to_every_key_and_charges_each_hash_once() {
    let (entered, record) = batch(GENEROUS);

    assert_eq!(entered, Ok(()), "premise: the batch passes its checks");
    assert_eq!(
        record.outcomes,
        expected_keys().into_iter().map(Ok).collect::<Vec<_>>(),
        "a funded batch hits every published key under its own key"
    );
    assert_eq!(
        (record.derivations, record.counters.hashes),
        (WIDTH, WIDTH * HASH_CHARGE),
        "a funded batch makes one derivation per key, all of them ahead and unpaid, and each \
         element pays its own hash charge"
    );
}

#[test]
fn at_every_allowance_the_batch_pays_what_the_scalar_lookups_pay() {
    let hit = hit_charge();
    let allowances = [
        0,
        GUARD_STEPS - 1,
        GUARD_STEPS,
        AHEAD - 1,
        AHEAD,
        hit - 1,
        hit,
        hit + GUARD_STEPS,
        hit + AHEAD - 1,
        hit + AHEAD,
        2 * hit - 1,
        2 * hit,
        GENEROUS,
    ];
    let runs: Vec<_> = allowances
        .iter()
        .map(|&allowance| {
            (
                allowance,
                batch(PREPAID + allowance),
                scalar(allowance, WIDTH),
            )
        })
        .collect();

    for (allowance, (entered, batch), scalar) in runs {
        assert_eq!(
            entered,
            Ok(()),
            "premise: the batch passes its checks at allowance {allowance}"
        );
        let mut paid = batch.counters;
        paid.comparisons -= WIDTH;
        paid.updates -= WIDTH;
        assert_eq!(
            (&batch.outcomes, paid, batch.remaining),
            (&scalar.outcomes, scalar.counters, scalar.remaining),
            "at allowance {allowance} each element debits its guard bundle and hash charge where \
             the scalar path does and is refused or served as the scalar lookup is"
        );
        assert_eq!(
            scalar.derivations * HASH_CHARGE,
            scalar.counters.hashes,
            "at allowance {allowance} the scalar lookups hash once per hash charge"
        );
        assert!(
            batch.derivations >= scalar.derivations && batch.derivations <= WIDTH,
            "at allowance {allowance} the batch hashes each key at most once and no fewer keys \
             than it charges: {} derivations against {} charged",
            batch.derivations,
            scalar.derivations
        );
    }
}

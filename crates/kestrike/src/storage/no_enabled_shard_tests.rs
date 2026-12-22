//! On an open storage whose
//! two-shard index has a key limit of zero on both shards, `begin_fill`, `join_fill`, `invalidate`, exact removal
//! and a registered lookup of one key each refuse `Contended`. The first three debit nothing, removal and lookup
//! debit no hash step, the lookup's registration ends claimed and unpinned, and after each call the pool, lease,
//! era and shard reports, the key's route and the open cutoff read as before the first call. `KeyHasher::route`
//! and `reroute_prefetching` against that geometry refuse `NoEnabledShard` with the allowance whole.
//!
//! The sibling makes the same calls on a storage that differs only in its shards: both hold four keys and one
//! fill record. There the route debits its hash charge, the key has a route, `begin_fill` is granted and the
//! lookup proves the key missing after a counted hash, so the debits the scenario reads as zero are debits
//! these calls make whenever a shard is enabled.
//!
//! Premises are asserted apart from the judgment, each under the word "premise": a storage that is closed, has
//! an enabled shard or reports a route before the first call is a scenario that did not form.

use super::budget::WorkBudget;
use super::owner::Storage;
use super::publish_tests::{
    PAGE, RETRIES, TRIES, budget, index_config, storage_config, storage_from,
};
use super::remove::RemoveError;
use super::test_platform::TestPlatform;
use super::{
    AllocationId, BeginError, CacheVersion, EraReport, InvalidateError, JoinError, LeaseReport,
    LookupError, PoolReport, Registration, ShardReport, WorkCounters,
};
use crate::index::{HASH_CHARGE, IndexConfig, Key, KeyHasher, Prefetch, RouteError, ShardIndex};

const SLOTS: usize = 8;
const KEY: Key = [0x5A; 32];
/// A key limit of zero disables a shard.
const DISABLED: [usize; 2] = [0, 0];
/// The sibling's shards: four keys each.
const ENABLED: [usize; 2] = [4, 4];
/// The sibling's fill records, one per shard.
const FILLS: [usize; 2] = [1, 1];

/// The first clause of a keyed operation breaks, in the order the property states them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// The call did not refuse `Contended`.
    Answer,
    /// The call debited a step the property forbids: any step for `begin_fill`, `join_fill` and `invalidate`,
    /// a hash step for removal and lookup.
    Debit,
    /// The lookup's registration is not claimed and unpinned.
    Registration,
    /// A report, the key's route or the cutoff differs from its reading before the first call.
    Changed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    BeginFill,
    JoinFill,
    Invalidate,
    Remove,
    Lookup,
}

const OPERATIONS: [Operation; 5] = [
    Operation::BeginFill,
    Operation::JoinFill,
    Operation::Invalidate,
    Operation::Remove,
    Operation::Lookup,
];

impl Operation {
    #[unit_fixture]
    /// Whether the property lets the call debit steps other than hash steps.
    fn may_visit(self) -> bool {
        matches!(self, Self::Remove | Self::Lookup)
    }
}

/// What the storage reports apart from any one call: the pool, lease, era and shard reports, whether the key has
/// a route, and whether admission is closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    pool: Option<PoolReport>,
    leases: Option<LeaseReport>,
    era: Option<EraReport>,
    shards: [Option<ShardReport>; 2],
    route: bool,
    closed: bool,
}

fn seen(storage: &Storage<TestPlatform>) -> Seen {
    Seen {
        pool: storage.pool_report(),
        leases: storage.lease_report(),
        era: storage.era_report(),
        shards: [0, 1].map(|shard| storage.shard_report(ShardIndex(shard))),
        route: storage.route(&KEY).is_some(),
        closed: storage.is_closed(),
    }
}

/// What one call answered and spent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Outcome {
    /// The call refused with its type's `Contended`.
    contended: bool,
    /// The call returned `Ok`.
    granted: bool,
    /// The lookup refused `Missing`.
    missing: bool,
    counters: WorkCounters,
    /// The registration's claimed flag and pinned era after the call.
    registration: (bool, Option<u64>),
}

#[unit_fixture]
/// Makes one call for `KEY` with the fixtures' budget.
fn call(
    operation: Operation,
    storage: &Storage<TestPlatform>,
    reader: &mut Registration<'_, TestPlatform>,
) -> Outcome {
    let mut spent = budget();
    let (contended, granted, missing) = match operation {
        Operation::BeginFill => {
            let answer = storage.begin_fill(&KEY, CacheVersion(1), TRIES, &mut spent);
            (
                matches!(answer, Err(BeginError::Contended)),
                answer.is_ok(),
                false,
            )
        }
        Operation::JoinFill => {
            let answer = storage.join_fill(&KEY, u64::MAX, TRIES, &mut spent);
            (
                matches!(answer, Err(JoinError::Contended)),
                answer.is_ok(),
                false,
            )
        }
        Operation::Invalidate => {
            let answer = storage.invalidate(&KEY, TRIES, &mut spent);
            (
                matches!(answer, Err(InvalidateError::Contended)),
                answer.is_ok(),
                false,
            )
        }
        Operation::Remove => {
            let answer = storage.remove(&KEY, AllocationId::of_record_tag(1), TRIES, &mut spent);
            (
                matches!(answer, Err(RemoveError::Contended)),
                answer.is_ok(),
                false,
            )
        }
        Operation::Lookup => {
            let answer = reader.lookup(&KEY, RETRIES, &mut spent);
            (
                matches!(answer, Err(LookupError::Contended)),
                answer.is_ok(),
                matches!(answer, Err(LookupError::Missing)),
            )
        }
    };
    let report = storage
        .registration_report(reader.index())
        .expect("premise: the registration has a record");
    Outcome {
        contended,
        granted,
        missing,
        counters: spent.counters(),
        registration: (report.claimed, report.pinned_era),
    }
}

#[unit_fixture]
/// The first clause of that `outcome` and the storage's reading `after` the call break.
fn judge(operation: Operation, outcome: Outcome, before: Seen, after: Seen) -> Option<Fault> {
    let debited = if operation.may_visit() {
        outcome.counters.hashes != 0
    } else {
        outcome.counters != WorkCounters::default()
    };
    if !outcome.contended {
        Some(Fault::Answer)
    } else if debited {
        Some(Fault::Debit)
    } else if outcome.registration != (true, None) {
        Some(Fault::Registration)
    } else if after != before {
        Some(Fault::Changed)
    } else {
        None
    }
}

#[unit_fixture]
/// An open indexed storage of two shards with the key limits `limits` and the fill records `fills`.
fn two_shards(limits: &[usize; 2], fills: &[usize; 2]) -> Storage<TestPlatform> {
    let index = IndexConfig {
        fills,
        ..index_config(limits, (1, 1), 1)
    };
    let storage = storage_from(&storage_config(SLOTS), &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// The premises both storages share: open, two shards, pool and lease reports present.
fn opened(storage: &Storage<TestPlatform>) -> Seen {
    let geometry = storage
        .index_geometry()
        .expect("premise: the storage is indexed");
    assert_eq!(geometry.shards().len(), 2, "premise: a two-shard index");
    let before = seen(storage);
    assert!(!before.closed, "premise: the storage is open");
    assert!(
        before.pool.is_some() && before.leases.is_some(),
        "premise: the pool and the leases report"
    );
    before
}

#[test]
fn with_no_enabled_shard_each_keyed_operation_refuses_debits_no_hash_step_and_changes_nothing() {
    let storage = two_shards(&DISABLED, &[0, 0]);
    let before = opened(&storage);
    let geometry = storage
        .index_geometry()
        .expect("premise: the storage is indexed");
    assert!(
        geometry.enabled().is_empty(),
        "premise: no shard is enabled"
    );
    assert_eq!(
        before.shards,
        [None, None],
        "premise: a disabled shard reports nothing"
    );
    assert!(!before.route, "premise: the key has no route");
    let mut reader = storage.register().expect("premise: a lookup registration");
    let report = storage
        .registration_report(reader.index())
        .expect("premise: a registration record");
    assert_eq!(
        (report.claimed, report.pinned_era),
        (true, None),
        "premise: claimed and unpinned"
    );

    let faults = OPERATIONS.map(|operation| {
        let outcome = call(operation, &storage, &mut reader);
        (
            operation,
            judge(operation, outcome, before, seen(&storage)),
            outcome,
        )
    });
    for (operation, fault, outcome) in faults {
        assert_eq!(
            fault, None,
            "{operation:?} with no enabled shard: {outcome:?}"
        );
    }
}

#[test]
fn with_no_enabled_shard_route_and_reroute_refuse_with_the_allowance_whole() {
    let storage = two_shards(&DISABLED, &[0, 0]);
    opened(&storage);
    let geometry = storage
        .index_geometry()
        .expect("premise: the storage is indexed");
    assert!(
        geometry.enabled().is_empty(),
        "premise: no shard is enabled"
    );
    let mut readings = Vec::new();
    for hasher in [KeyHasher::with_key_pair(1, 2), KeyHasher::with_seam(|_| 7)] {
        let mut allowance = WorkBudget::new(HASH_CHARGE);
        let routed = hasher.route(&KEY, geometry, &mut allowance).err();
        readings.push(("route", routed, allowance.remaining(), allowance.counters()));
        let mut allowance = WorkBudget::new(HASH_CHARGE);
        let rerouted = hasher
            .reroute_prefetching(7, geometry, &mut allowance, Prefetch::NONE)
            .err();
        readings.push((
            "reroute_prefetching",
            rerouted,
            allowance.remaining(),
            allowance.counters(),
        ));
    }
    for (name, refusal, remaining, counters) in readings {
        assert_eq!(
            refusal,
            Some(RouteError::NoEnabledShard),
            "{name} refuses NoEnabledShard"
        );
        assert_eq!(
            (remaining, counters),
            (HASH_CHARGE, WorkCounters::default()),
            "{name} leaves the allowance whole"
        );
    }
}

/// The sibling: the same calls with both shards enabled.
#[test]
fn with_enabled_shards_the_same_calls_route_the_key_and_debit_the_hash_charge() {
    let storage = two_shards(&ENABLED, &FILLS);
    let before = opened(&storage);
    let geometry = storage
        .index_geometry()
        .expect("premise: the storage is indexed");
    assert_eq!(
        geometry.enabled().len(),
        2,
        "premise: both shards are enabled"
    );
    assert!(before.route, "the key has a route");
    assert!(
        before.shards.iter().all(Option::is_some),
        "an enabled shard reports"
    );

    let hasher = KeyHasher::with_key_pair(1, 2);
    let mut allowance = WorkBudget::new(HASH_CHARGE);
    assert!(
        hasher.route(&KEY, geometry, &mut allowance).is_ok(),
        "route finds a shard"
    );
    assert_eq!(allowance.remaining(), 0, "route debits its hash charge");
    assert_eq!(allowance.counters().hashes, HASH_CHARGE);

    let mut reader = storage.register().expect("premise: a lookup registration");
    let looked = call(Operation::Lookup, &storage, &mut reader);
    assert!(
        looked.missing,
        "the lookup proves the key missing: {looked:?}"
    );
    assert_eq!(
        looked.counters.hashes, HASH_CHARGE,
        "the lookup debits the hash charge"
    );
    assert_eq!(
        looked.registration,
        (true, None),
        "the lookup's interval ended"
    );
    assert_eq!(
        judge(Operation::Lookup, looked, before, seen(&storage)),
        Some(Fault::Answer),
        "the judgment reads a lookup that did not refuse Contended"
    );

    let begun = call(Operation::BeginFill, &storage, &mut reader);
    assert!(begun.granted, "begin_fill is granted: {begun:?}");
    assert_eq!(
        begun.counters.hashes, HASH_CHARGE,
        "begin_fill debits the hash charge"
    );
}

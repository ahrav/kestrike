//! `Storage::maintain` on a storage whose volume configuration has `maintenance: None`.
//!
//! The storage holds published and invalidated objects, so the stages would have work. While
//! admission is open every call with a generous allowance returns `Err(MaintainError::NotConfigured)`
//! with its budget unchanged, and the stage cursor, `pool_report()` and `maintain_totals()` read as
//! before the first call. After `close()` the same call returns `Ok(Maintained::Closed(_))`. A
//! storage with watermarks runs its stages on the same objects.
//!
//! The fixture is `storage_with` of `storage/maintain_tests.rs`: an indexed storage of `UNITS` units and 40
//! slots on one shard with the given maintenance watermarks.

use std::sync::atomic::Ordering;

use super::attempt_tests::invalidate;
use super::budget::WorkBudget;
use super::lookup_tests::{key, publish};
use super::maintain::{MaintainError, MaintainTotals};
use super::maintain_tests::storage_with;
use super::owner::{PoolReport, Storage};
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::{IO_UNIT, Maintained};

/// Units of the volume: a 100-byte object spans one.
const UNITS: usize = 16;
/// Calls made on the open storage.
const CALLS: usize = 3;

/// Publishes six one-unit objects and invalidates three of them, so the reclaim stage of a configured storage has extents to return.
fn published_and_invalidated(storage: &Storage<TestPlatform>) {
    for n in 0..6 {
        publish(storage, key(50 + n), u64::MAX, &[n; 100]);
    }
    for n in [1, 3, 4] {
        invalidate(storage, &key(50 + n)).unwrap();
    }
}

/// A generous allowance: steps for every stage and a storage-command and transfer allowance.
fn generous() -> WorkBudget {
    WorkBudget::with_io(1 << 16, 8, 2 * UNITS * IO_UNIT)
}

/// What a maintenance call may change outside its report: the stage cursor, the pool's report and the cumulative totals.
type Observed = (usize, Option<PoolReport>, MaintainTotals);

fn observed(storage: &Storage<TestPlatform>) -> Observed {
    (
        storage.maintain.stage.load(Ordering::Relaxed),
        storage.pool_report(),
        storage.maintain_totals(),
    )
}

/// One open call: its result, whether its budget equals the budget it was given, and the storage after it.
type Call = (Result<Maintained, MaintainError>, bool, Observed);

fn call(storage: &Storage<TestPlatform>) -> Call {
    let mut budget = generous();
    let given = budget;
    let result = storage.maintain(&mut budget);
    (result, budget == given, observed(storage))
}

/// While admission is open: on a storage built with `maintenance: None` that holds published and invalidated objects, every `maintain` call with a generous allowance refuses `NotConfigured`, leaves its budget as given, and leaves the stage cursor, `pool_report()` and `maintain_totals()` as they read before the first call.
#[test]
fn an_unconfigured_open_storage_refuses_not_configured_and_changes_nothing() {
    let storage = storage_with(None);
    published_and_invalidated(&storage);
    let before = observed(&storage);
    let calls: Vec<Call> = (0..CALLS).map(|_| call(&storage)).collect();
    drop(storage);

    assert!(before.1.is_some(), "the storage is live");
    for (n, (result, budget_kept, after)) in calls.into_iter().enumerate() {
        assert_eq!(
            result,
            Err(MaintainError::NotConfigured),
            "call {n} on a storage without watermarks refuses NotConfigured"
        );
        assert!(budget_kept, "call {n} debited its budget");
        assert_eq!(
            after, before,
            "call {n} moved the stage cursor, the pool or the totals"
        );
    }
}

/// After close: the same storage, refused `NotConfigured` while open, delegates the same call to the close service once admission is closed.
#[test]
fn an_unconfigured_closed_storage_delegates_to_the_close_service() {
    let storage = storage_with(None);
    published_and_invalidated(&storage);
    let (open, ..) = call(&storage);
    storage.close();
    let closed = storage.maintain(&mut generous());
    drop(storage);

    assert_eq!(open, Err(MaintainError::NotConfigured));
    assert!(
        matches!(closed, Ok(Maintained::Closed(_))),
        "a closed storage without watermarks delegates to the close service, got {closed:?}"
    );
}

/// The counterpart with watermarks: the same objects and the same calls on a configured storage return open reports whose stages return the invalidated extents, so the refusals above are of calls that had work to do.
#[test]
fn a_configured_storage_runs_its_stages_on_the_same_objects() {
    let storage = storage_with(Some(VolumeWatermarks {
        low_units: 3,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    }));
    published_and_invalidated(&storage);
    let calls: Vec<Call> = (0..4 * CALLS).map(|_| call(&storage)).collect();
    drop(storage);

    let mut reclaimed_bytes = 0;
    for (n, (result, ..)) in calls.into_iter().enumerate() {
        let Ok(Maintained::Open(report)) = result else {
            panic!("call {n} on a configured open storage returned {result:?}");
        };
        reclaimed_bytes += report.reclaimed_bytes;
    }
    assert!(
        reclaimed_bytes >= 3 * IO_UNIT,
        "the stages returned the three invalidated extents: {reclaimed_bytes} bytes"
    );
}

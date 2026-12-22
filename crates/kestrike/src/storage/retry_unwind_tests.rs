//! An unwind inside `PlacingFill::retry`, which a PUT's progress turn calls for a waiting placement. The call
//! lends the placement's attempt to a guard across the pool gate hold of `Builder::retry`, and an unwind drops
//! the guard, which turns the attempt into its record, plain data with no destructor. The unwound retry
//! therefore leaves its record occupied and undeparted, so finalization blocks on it.
//!
//! Both tests promise an object of six extents on a storage with one sequence arena root and two fill
//! records, read shard zero's fill records, and call `PlacingFill::retry` inside `catch_unwind` with a
//! budget of one and a half extents' placement steps. The placement is not waiting, so the retry goes to
//! `Builder::place`, which reserves the next extent's run under the pool gate.
//!
//! - `a_panicking_retry_keeps_the_attempts_record_occupied`: before the retry, the extent allocator's
//!   ledger is planted with a free term of zero bytes under a pool hold, so the run reservation panics
//!   under the gate. The retry must unwind, the pool gate must be poisoned, the fill records must read
//!   exactly as before the call, with the attempt's record occupied and undeparted, and a fill service
//!   pass must release no record and leave the records so.
//! - `a_retry_with_no_plant_places_extents_and_keeps_the_record`: the same retry with no plant. It
//!   returns without a panic, places extents without completing the placement, leaves the gate
//!   unpoisoned and the records as they were, and a service pass releases none.
//!
//! Each test gathers what it observed into values, lets the placement and the storage go, and asserts
//! last, so a failed assertion ends in a result line.

use super::attempt_tests::{begin, records, service};
use super::config::StorageConfig;
use super::device::IO_UNIT;
use super::fill::Record;
use super::geometry::EXTENT_PAYLOAD;
use super::owner::Storage;
use super::publish_tests::{PAGE, budget, index_config, storage_config, storage_from};
use super::sequence_write_tests::payload;
use super::test_platform::TestPlatform;
use super::writable_tests::admit;
use super::{FillReserveError, WorkBudget};
use crate::index::IndexConfig;

const METADATA: usize = 24;

/// The extents of the promised object.
const EXTENTS: usize = 6;

#[unit_fixture]
/// A storage of `units` units and eight slots with one sequence arena root and two fill records, whose
/// caps admit an object of `EXTENTS` extents.
fn storage_admitting(units: usize) -> Storage<TestPlatform> {
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&[8], (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(units * IO_UNIT, 8);
    volume.block_roots = 1;
    let config = StorageConfig {
        body_cap: EXTENTS * EXTENT_PAYLOAD as usize,
        metadata_cap: Some(METADATA),
        object_rights: 8,
        volume,
        ..storage_config(8)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// What one retry showed.
struct Observed {
    /// Whether the promise left the placement incomplete, with no extent refused: the retry has an
    /// extent to place.
    incomplete_before: bool,
    /// The fill records of shard zero before the retry, as their debug text.
    before: String,
    /// The number of those records that are occupied, undeparted and unrevoked: the attempt's.
    occupied_before: usize,
    /// The extents placed before the retry and, when the retry returned, after it.
    placed_before: u32,
    placed_after: Option<u32>,
    /// `None` when the retry unwound, else what it returned.
    returned: Option<Result<bool, FillReserveError>>,
    /// Whether the pool gate refused a quiet try after the retry.
    gate_refused: bool,
    /// The records after the retry, the records a service pass released, and the records after it.
    after: String,
    released: usize,
    serviced: String,
}

#[unit_fixture]
/// Promises the object, plants the ledger when `plant` is set, retries the placement once and reads the
/// records around it. The placement is dropped by the unwind or after the reads, the storage last.
fn retried(plant: bool) -> Observed {
    let storage = storage_admitting(64 * 8);
    let object = payload(EXTENTS, 8);
    let body = object.len() - METADATA;
    let admitted = admit(&storage, METADATA, body);
    let mut placing = begin(&storage, &[3; 32])
        .unwrap()
        .promise_storage(admitted, Some(METADATA), Some(body), &mut budget())
        .unwrap();
    let incomplete_before = !placing.is_complete();
    let occupied = records(&storage);
    let before = format!("{occupied:?}");
    let live = |record: &&Record| {
        matches!(
            record,
            Record::Occupied {
                departed: false,
                revoked: false,
                ..
            }
        )
    };
    let occupied_before = occupied.iter().filter(live).count();
    let placed_before = placing.placed();
    let live_pool = storage.live_pool().unwrap();
    if plant {
        let mut access = live_pool.lock().unwrap();
        access.tables().extents().plant_ledger_free(0);
        access.release();
    }
    let steps = placing.place_steps();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let returned = placing.retry(&mut WorkBudget::new(steps + steps / 2));
        (returned, placing)
    }));
    let (returned, kept) = match outcome {
        Ok((returned, placing)) => (Some(returned), Some(placing)),
        Err(panic) => {
            drop(panic);
            (None, None)
        }
    };
    let gate_refused = live_pool.try_lock_quiet().is_err();
    let after = format!("{:?}", records(&storage));
    let released = service(&storage).released;
    let serviced = format!("{:?}", records(&storage));
    let placed_after = kept.as_ref().map(|placing| placing.placed());
    drop(kept);
    Observed {
        incomplete_before,
        before,
        occupied_before,
        placed_before,
        placed_after,
        returned,
        gate_refused,
        after,
        released,
        serviced,
    }
}

/// A retry whose run reservation panics under the pool gate unwinds and
/// leaves the attempt's fill record occupied and undeparted; the gate is poisoned and the fill service
/// releases nothing.
#[test]
fn a_panicking_retry_keeps_the_attempts_record_occupied() {
    let seen = retried(true);
    assert!(
        seen.incomplete_before,
        "premise: the promise left an extent to place"
    );
    assert_eq!(
        seen.occupied_before, 1,
        "premise: the attempt occupies one fill record before the retry: {}",
        seen.before
    );
    assert!(
        seen.returned.is_none(),
        "premise: the retry panics under the pool gate, it returned {:?}",
        seen.returned
    );
    assert!(seen.gate_refused, "the unwound retry poisons the pool gate");
    assert_eq!(
        seen.after, seen.before,
        "the unwound retry leaves the attempt's record occupied and undeparted"
    );
    assert_eq!(
        seen.released, 0,
        "the fill service releases no record of the unwound retry"
    );
    assert_eq!(
        seen.serviced, seen.before,
        "the record stays occupied and undeparted after a fill service pass"
    );
}

/// The sibling: the same retry with no plant places extents without a panic, and the attempt's record
/// stays occupied while the placement lives.
#[test]
fn a_retry_with_no_plant_places_extents_and_keeps_the_record() {
    let seen = retried(false);
    assert!(
        seen.incomplete_before,
        "premise: the promise left an extent to place"
    );
    assert_eq!(
        seen.occupied_before, 1,
        "premise: the attempt occupies one fill record before the retry: {}",
        seen.before
    );
    assert_eq!(
        seen.returned,
        Some(Ok(false)),
        "the retry returns with the placement incomplete"
    );
    assert!(
        seen.placed_after
            .is_some_and(|placed| placed > seen.placed_before),
        "the retry places the extents its budget funds: {:?} after {} before",
        seen.placed_after,
        seen.placed_before
    );
    assert!(
        !seen.gate_refused,
        "a retry that returns leaves the pool gate"
    );
    assert_eq!(
        seen.after, seen.before,
        "the retry leaves the attempt's record occupied"
    );
    assert_eq!(
        seen.released, 0,
        "the fill service releases no record of a live placement"
    );
    assert_eq!(seen.serviced, seen.before);
}

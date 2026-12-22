//! A reservation checks the cutoff before its gate attempt and again under the pool gate
//! right before the slot claim commits. A close ordered before that second read is refused, while a claim
//! whose recheck read open may finish after a concurrent close.
//!
//! The fixture is the storage of storage/grace_tests.rs: four slots, one reader, a heap platform.
//! `reserve::INTERPOSE_AFTER_OPEN_READ` runs one function on the cutoff flag between the reservation's early
//! read and its gate attempt, on this thread, once. A close planted there, which only the read under the gate
//! can refuse, is the case of
//! `maintenance_tests::a_reservation_paused_after_its_open_read_is_refused_under_the_gate`. The tests here are
//! the cases beside it, over the same reservation. With a planted function that stores nothing it claims a
//! slot, and a close that follows the claim changes no table. With a close before the call it is refused at
//! the early read, before the planted function and with no gate attempt. The tables are read while the call's
//! outcome is still held, so a reservation a call wrongly returned shows in them.
//!
//! Each test computes what it checks into plain values, ends its fixtures, then asserts. A premise's message
//! starts with "premise".

use std::sync::atomic::AtomicBool;

use super::boundary_tests::free_runs;
use super::grace_tests::{SLOTS, storage};
use super::probe;
use super::reserve::INTERPOSE_AFTER_OPEN_READ;
use super::test_platform::TestPlatform;
use super::{PoolLedger, ReserveError, SlotIndex, SlotState, Storage, WorkBudget};

/// Lengths of the reservation every test makes: within the fixture's caps of 16 and 200 bytes.
const METADATA_LEN: usize = 4;
const BODY_LEN: usize = 20;

/// The ledger, every slot's state and incarnation, which slots the free-slot set holds, and the free runs of
/// the extent bitmap.
pub(super) type Tables = (
    PoolLedger,
    Vec<Option<(SlotState, u32)>>,
    Vec<bool>,
    Vec<(u64, u64)>,
);

pub(super) fn tables(storage: &Storage<TestPlatform>) -> Tables {
    let report = storage.pool_report().expect("premise: the pool is live");
    let count = report.descriptor.slot_count;
    let slots = (0..count)
        .map(|slot| storage.slot_state(SlotIndex(slot)))
        .collect();
    let free_slots = {
        let pool = storage.live_pool().expect("premise: the pool is live");
        let mut access = pool.lock().expect("premise: the pool gate is free");
        let mut tables = access.tables();
        let free = tables.free_slots();
        (0..count).map(|slot| free.contains(slot)).collect()
    };
    (
        report
            .ledger
            .expect("premise: the pool gate is not poisoned"),
        slots,
        free_slots,
        free_runs(storage),
    )
}

/// What one reservation call showed.
struct Call {
    /// `None` for a reservation, else the refusal.
    refusal: Option<ReserveError>,
    /// Whether the planted function was still in place after the call.
    hook_left: bool,
    closed_after: bool,
    gate_attempts: usize,
    updates: usize,
    gates_taken: usize,
    before: Tables,
    /// The tables right after the call returned, with its outcome still held.
    after: Tables,
    /// The tables after a `Storage::close` that followed the call, with its outcome still held.
    after_close: Tables,
}

#[unit_fixture]
/// The planted function: it stores nothing, so the cutoff reads as the test left it.
fn leave_open(_cutoff: &AtomicBool) {}

#[unit_fixture]
/// Runs the reservation on `storage` with `leave_open` planted, then closes the storage, and returns what the
/// call showed. The storage and the call's outcome end before this returns.
fn reserve_on(storage: Storage<TestPlatform>) -> Call {
    let before = tables(&storage);
    INTERPOSE_AFTER_OPEN_READ.with(|slot| slot.set(Some(leave_open)));
    let mut budget = WorkBudget::new(64);
    probe::arm();
    let outcome = storage.reserve(Some(METADATA_LEN), Some(BODY_LEN), &mut budget);
    probe::disarm();
    let gates_taken = probe::counts().gate_taken;
    let hook_left = INTERPOSE_AFTER_OPEN_READ.with(|slot| slot.take().is_some());
    let closed_after = storage.is_closed();
    let after = tables(&storage);
    storage.close();
    let after_close = tables(&storage);
    let call = Call {
        refusal: outcome.as_ref().err().copied(),
        hook_left,
        closed_after,
        gate_attempts: budget.counters().coordination_attempts,
        updates: budget.counters().updates,
        gates_taken,
        before,
        after,
        after_close,
    };
    drop(outcome);
    drop(storage);
    call
}

#[test]
fn a_recheck_that_reads_open_claims_a_slot_and_a_later_close_leaves_the_claim_in_place() {
    let call = reserve_on(storage(SLOTS, 1));

    assert!(
        !call.hook_left && !call.closed_after,
        "premise: the planted function ran inside the call and stored nothing"
    );
    assert_eq!(
        call.refusal, None,
        "a recheck that reads open admits the claim"
    );
    assert_eq!(call.gates_taken, 1);
    assert_eq!(call.gate_attempts, 1);
    assert!(call.updates >= 1, "an admitted claim is charged its update");
    assert_ne!(call.after, call.before, "an admitted reservation claims");
    assert_eq!(
        call.after_close, call.after,
        "a close that follows the recheck takes nothing back from the claim"
    );
}

#[test]
fn a_close_before_the_call_is_refused_at_the_early_read_with_no_gate_attempt() {
    let closed = storage(SLOTS, 1);
    closed.close();
    let call = reserve_on(closed);

    assert!(
        call.closed_after,
        "premise: the storage was closed before the call"
    );
    assert_eq!(call.refusal, Some(ReserveError::Closed));
    assert!(
        call.hook_left,
        "the early read refuses before the step that precedes the gate attempt"
    );
    assert_eq!(
        (call.gate_attempts, call.updates, call.gates_taken),
        (0, 0, 0)
    );
    assert_eq!(call.after, call.before);
}

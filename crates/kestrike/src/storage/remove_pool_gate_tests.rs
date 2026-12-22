//! The pool gate after a removal's commit panics under it.
//!
//! A gate guard's drop releases its gate, poisoned when the drop unwinds from a panic that began
//! after the gate was taken, and a poisoned gate admits nobody. The hold under test is the pool
//! gate `clear_member` takes when the in-flight capture needs the removed member's entry: `clear`,
//! the shard-side commit, runs under it.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;

use super::gate::GateError;
use super::owner::Storage;
use super::publish_tests::{TRIES, budget, completed, index_config, key, storage};
use super::test_platform::TestPlatform;
use crate::index::ShardIndex;
use crate::index::TERMINAL;

/// `Storage::invalidate` of the published key, the entry `net/owner.rs` calls. Returns
/// whether the call panicked with the overflow of `terminate_if_exhausting`'s subtraction.
fn panicking_invalidation(storage: &Storage<TestPlatform>) -> bool {
    let caught = catch_unwind(AssertUnwindSafe(|| {
        let _ = storage.invalidate(&key(1), TRIES, &mut budget());
    }));
    caught.is_err_and(|payload| {
        let text = payload
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        text.contains("subtract with overflow")
    })
}

/// Runs the panicking invalidation from a destructor, on a thread that is already unwinding
/// from an unrelated panic, and records whether the invalidation panicked there.
struct InvalidateOnDrop<'a, 's> {
    storage: &'s Storage<TestPlatform>,
    panicked: &'a Cell<bool>,
}

impl Drop for InvalidateOnDrop<'_, '_> {
    fn drop(&mut self) {
        self.panicked
            .set(std::thread::panicking() && panicking_invalidation(self.storage));
    }
}

#[unit_fixture]
/// What the locks read after an invalidation panicked inside `clear` under the pool hold of
/// `clear_member`: whether the pool gate reads poisoned and whether the capture mutex does.
/// `None` when a premise failed to form: the pool gate was not open before the call, the
/// invalidation did not panic at the subtraction (in the destructor, during an unwind, when
/// `unwinding`), or the key's shard gate, whose hold the same panic passed, does not read
/// poisoned afterwards.
///
/// The state: one published member of a capture pass that has not visited it, so the removal
/// takes the pool gate to save the member's entry (`Capture::needs_save`); the shard's
/// sequence two below the terminal value, the last commit a shard makes; and a visible count
/// past the shard's limit, a value no writer stores, so `terminate_if_exhausting`
/// (storage/publish.rs) panics at `N - visible`.
fn locks_after_a_panicking_removal(unwinding: bool) -> Option<(bool, bool)> {
    let storage = storage(4, &index_config(&[4], (1, 1), 2));
    let published = completed(&storage, key(1)).publish(TRIES, &mut budget());
    let formed = published.is_ok() && storage.start_capture(4, true, 4).is_ok();
    let open_before = storage
        .pool()
        .try_lock_quiet()
        .map(|access| access.release());
    let index = storage.index.as_ref().unwrap();
    let shard = index.image.shard(ShardIndex(0)).unwrap();
    // SAFETY: the index mapping is live.
    let (gate, control) = unsafe { (shard.gate(&index.mapping), shard.control(&index.mapping)) };
    control.sequence.store(TERMINAL - 2, Ordering::SeqCst);
    control.visible.store(usize::MAX, Ordering::Relaxed);
    let panicked = if unwinding {
        let in_drop = Cell::new(false);
        let outer = catch_unwind(AssertUnwindSafe(|| {
            let _invalidate = InvalidateOnDrop {
                storage: &storage,
                panicked: &in_drop,
            };
            panic!("an unrelated panic");
        }));
        outer.is_err() && in_drop.get()
    } else {
        panicking_invalidation(&storage)
    };
    let shard_poisoned = gate.try_lock().err() == Some(GateError::Poisoned);
    let pool_poisoned = storage.pool().try_lock_quiet().err() == Some(GateError::Poisoned);
    let capture_poisoned = storage.pool().capture_lock().err() == Some(GateError::Poisoned);
    (formed && open_before.is_ok() && panicked && shard_poisoned)
        .then_some((pool_poisoned, capture_poisoned))
}

/// The removal's commit panics under the pool gate on a thread that is not unwinding, and the
/// pool gate reads poisoned.
#[test]
fn a_removal_whose_commit_panics_under_the_pool_gate_poisons_it() {
    let verdict = locks_after_a_panicking_removal(false);
    assert_eq!(
        verdict.map(|(pool, _)| pool),
        Some(true),
        "the pool gate reads poisoned; (pool, capture) = {verdict:?}"
    );
}

/// The same removal made from a destructor on a thread that is already unwinding: the panic
/// began after the pool gate was taken, so the gate must read poisoned.
#[test]
fn a_removal_whose_commit_panics_under_the_pool_gate_poisons_it_also_during_unwinding() {
    let verdict = locks_after_a_panicking_removal(true);
    assert_eq!(
        verdict.map(|(pool, _)| pool),
        Some(true),
        "the pool gate reads poisoned; (pool, capture) = {verdict:?}"
    );
}

/// The commit also runs under the capture mutex. A mutex guard taken by a thread that was
/// already unwinding leaves its mutex unpoisoned on drop, so the removal poisons capture
/// serialization itself: after the panic `capture_lock` reads poisoned on either thread.
#[test]
fn a_removal_whose_commit_panics_under_the_capture_mutex_poisons_capture_serialization() {
    for unwinding in [false, true] {
        let verdict = locks_after_a_panicking_removal(unwinding);
        assert_eq!(
            verdict.map(|(_, capture)| capture),
            Some(true),
            "capture serialization reads poisoned; unwinding = {unwinding}, (pool, capture) = {verdict:?}"
        );
    }
}

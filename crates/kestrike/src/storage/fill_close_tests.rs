//! `Storage::begin_fill` beside a close that does not land between its entry check and its read under the
//! key's shard gate. `attempt_tests::a_close_between_the_entry_check_and_the_gate_refuses_the_grant` holds the
//! close that lands there; these are its two siblings.
//!
//! Each test runs one shard of eight keys with two fill records (`attempt_tests::ready(2)`). The test hook
//! `attempt::INTERPOSE_BEFORE_GRANT_CUTOFF` runs once under the shard gate, after the entry check and
//! before the gated read; it is thread-local and each test runs on its own thread.
//!
//! - `a_begin_with_no_close_in_between_is_granted`: the hook runs and stores nothing. The call is granted
//!   serial 1, one record is live and the next serial is 2.
//! - `a_begin_after_close_refuses_before_the_hash_pass`: `Storage::close` precedes the call. The call
//!   returns `Closed` with no work debited at all, the hook still unspent, and no record, serial or cursor
//!   changed.

use std::cell::Cell;
use std::sync::atomic::AtomicBool;

use super::CacheVersion;
use super::attempt::{BeginError, INTERPOSE_BEFORE_GRANT_CUTOFF};
use super::attempt_tests::{cursor, live, next_serial, ready, records};
use super::budget::{WorkBudget, WorkCounters};
use super::fill::Record;
use super::owner::Storage;
use super::publish_tests::{TRIES, key, report};
use super::test_platform::TestPlatform;

const STEPS: usize = 64;

thread_local! {
    /// Set by the hooks of this file when they run.
    static HOOK_RAN: Cell<bool> = const { Cell::new(false) };
}

#[unit_fixture]
fn only_observe(_cutoff: &AtomicBool) {
    HOOK_RAN.with(|ran| ran.set(true));
}

#[unit_fixture]
fn hook_ran() -> bool {
    HOOK_RAN.with(Cell::get)
}

/// The state a refused BEGIN must leave: the records, the next serial and cursor, the shard's sequence.
fn state(storage: &Storage<TestPlatform>) -> (Vec<Record>, (u64, usize), u64) {
    (
        records(storage),
        (next_serial(storage), cursor(storage)),
        report(storage, 0).sequence,
    )
}

#[test]
fn a_begin_with_no_close_in_between_is_granted() {
    let storage = ready(2);
    assert_eq!(
        state(&storage),
        (vec![Record::Free, Record::Free], (1, 0), 0)
    );
    INTERPOSE_BEFORE_GRANT_CUTOFF.with(|hook| hook.set(Some(only_observe)));
    let mut charged = WorkBudget::new(STEPS);
    let attempt = storage
        .begin_fill(&key(1), CacheVersion(0), TRIES, &mut charged)
        .expect("with admission open at both reads the BEGIN is granted");
    assert!(
        hook_ran() && !storage.is_closed(),
        "premise: the hook ran under the gate and closed nothing"
    );
    assert_eq!(attempt.serial(), 1);
    assert_eq!(records(&storage), [live(1), Record::Free]);
    assert_eq!((next_serial(&storage), cursor(&storage)), (2, 0));
    drop(attempt);
}

#[test]
fn a_begin_after_close_refuses_before_the_hash_pass() {
    let storage = ready(2);
    let before = state(&storage);
    storage.close();
    assert!(
        storage.is_closed(),
        "premise: admission closed before the call"
    );
    INTERPOSE_BEFORE_GRANT_CUTOFF.with(|hook| hook.set(Some(only_observe)));
    let mut charged = WorkBudget::new(STEPS);
    assert_eq!(
        storage
            .begin_fill(&key(1), CacheVersion(0), TRIES, &mut charged)
            .err(),
        Some(BeginError::Closed),
        "a BEGIN after close refuses Closed"
    );
    assert!(!hook_ran(), "the entry check refused before the gate");
    INTERPOSE_BEFORE_GRANT_CUTOFF.with(|hook| hook.set(None));
    assert_eq!(
        (charged.counters(), charged.remaining()),
        (WorkCounters::default(), STEPS),
        "nothing is debited for the hash pass or a gate try"
    );
    assert_eq!(state(&storage), before);
}

//! `take_gate` takes the shard gate within `tries` paid attempts,
//! charging one coordination attempt per try and counting each failed try on the shard. One load and one
//! `fetch_max`: the count never decreases and `usize::MAX` stays put, in bounded work. The count is a
//! diagnostic and authorizes nothing. These tests judge the saturation clause.
//!
//! One shard of eight keys with two fill records. The scene writes a preset count into the shard's control
//! block, because 2^64 failed tries cannot be made, then holds the shard gate and makes three gate-taking
//! calls: a fill grant with three tries, a fill grant with one try and a fill service with two tries. It
//! releases the gate and asks for the fill grant again. After each call it reads the count from the control
//! block and from `Storage::shard_report`.
//!
//!   - Preset `usize::MAX - 1`: the first call fails three tries with room for one, so a count that wrapped
//!     would read 1. The count is `usize::MAX` after every call, and each call's outcome is the one an
//!     uncounted shard gives: `Contended` while the gate is held, a grant once it is released.
//!   - Preset 0, the control: the same steps on an uncounted shard. The count is the sum of the failed
//!     tries, 3, 4 and 6, the grant adds nothing, and the outcomes are the same.
//!
//! Each test reads what the storage showed into a value, ends the scene, and asserts afterwards. A message
//! that starts `premise:` is about the scene the test built; every other message is a judgment of the count.

use std::sync::atomic::Ordering;

use super::CacheVersion;
use super::attempt::{BeginError, FillServiceError};
use super::attempt_tests::{gate, ready, shard_control};
use super::owner::Storage;
use super::publish_tests::{budget, key, report};
use super::test_platform::TestPlatform;
use crate::index::ShardIndex;

const SHARD: ShardIndex = ShardIndex(0);

/// Tries of the three calls made while the gate is held: a grant, a grant and a service.
const TRIES: [usize; 3] = [3, 1, 2];

/// Tries of the grant asked for after the gate is released.
const FREE_TRIES: usize = 2;

/// The shard's failed-try count as the control block and the shard report show it, and the coordination
/// attempts the call before the reading was charged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reading {
    control: usize,
    report: usize,
    attempts: usize,
}

#[unit_fixture]
fn reading(storage: &Storage<TestPlatform>, attempts: usize) -> Reading {
    Reading {
        control: shard_control(storage).failed_tries.load(Ordering::Relaxed),
        report: report(storage, 0).failed_tries,
        attempts,
    }
}

/// What the scene showed.
#[derive(Debug)]
struct Observed {
    /// The count the scene wrote, read back before any call.
    preset: Reading,
    /// Gate held: a fill grant with `TRIES[0]` tries.
    first: (Option<BeginError>, Reading),
    /// Gate held: a fill grant with `TRIES[1]` tries.
    second: (Option<BeginError>, Reading),
    /// Gate held: a fill service with `TRIES[2]` tries.
    third: (Option<FillServiceError>, Reading),
    /// Gate released: the fill grant's serial, or its refusal.
    granted: (Result<u64, BeginError>, Reading),
}

#[unit_fixture]
fn scene(preset: usize) -> Observed {
    let storage = ready(2);
    shard_control(&storage)
        .failed_tries
        .store(preset, Ordering::Relaxed);
    let preset = reading(&storage, 0);

    let held = gate(&storage).try_lock().unwrap();
    let grant = |tries: usize| {
        let mut spent = budget();
        let outcome = storage
            .begin_fill(&key(1), CacheVersion(0), tries, &mut spent)
            .map(|attempt| attempt.serial());
        (
            outcome,
            reading(&storage, spent.counters().coordination_attempts),
        )
    };
    let (outcome, after) = grant(TRIES[0]);
    let first = (outcome.err(), after);
    let (outcome, after) = grant(TRIES[1]);
    let second = (outcome.err(), after);
    let third = {
        let mut spent = budget();
        let outcome = storage.service_fills(SHARD, TRIES[2], &mut spent);
        (
            outcome.err(),
            reading(&storage, spent.counters().coordination_attempts),
        )
    };
    held.release();
    let granted = grant(FREE_TRIES);

    Observed {
        preset,
        first,
        second,
        third,
        granted,
    }
}

#[unit_fixture]
/// The outcomes an uncounted shard gives, which hold whatever the count: `Contended` after as many paid
/// attempts as the call's tries while the gate is held, and a grant on the first attempt once it is free.
fn the_count_decides_no_outcome(observed: &Observed) {
    assert_eq!(
        (observed.first.0, observed.first.1.attempts),
        (Some(BeginError::Contended), TRIES[0]),
        "a grant against a held gate is Contended after its three paid tries: {observed:?}"
    );
    assert_eq!(
        (observed.second.0, observed.second.1.attempts),
        (Some(BeginError::Contended), TRIES[1]),
        "a grant against a held gate is Contended after its one paid try: {observed:?}"
    );
    assert_eq!(
        (observed.third.0, observed.third.1.attempts),
        (Some(FillServiceError::Contended), TRIES[2]),
        "a fill service against a held gate is Contended after its two paid tries: {observed:?}"
    );
    assert_eq!(
        (observed.granted.0, observed.granted.1.attempts),
        (Ok(1), 1),
        "with the gate free the grant is made on the first try, under serial 1: {observed:?}"
    );
}

#[unit_fixture]
/// The control block and the shard report show `count` after the call that `reading` followed.
fn shows(reading: &Reading, count: usize) -> bool {
    (reading.control, reading.report) == (count, count)
}

#[test]
fn a_count_near_the_maximum_saturates_there_and_changes_no_outcome() {
    let observed = scene(usize::MAX - 1);
    assert!(
        shows(&observed.preset, usize::MAX - 1),
        "premise: the count starts one below usize::MAX: {observed:?}"
    );

    assert!(
        shows(&observed.first.1, usize::MAX),
        "three failed tries with room for one leave the count at usize::MAX, not wrapped: \
         {observed:?}"
    );
    assert!(
        shows(&observed.second.1, usize::MAX),
        "one more failed try leaves usize::MAX in place: {observed:?}"
    );
    assert!(
        shows(&observed.third.1, usize::MAX),
        "a fill service's two failed tries leave usize::MAX in place: {observed:?}"
    );
    assert!(
        shows(&observed.granted.1, usize::MAX),
        "a grant with no failed try leaves usize::MAX in place: {observed:?}"
    );

    the_count_decides_no_outcome(&observed);
}

/// The control: the same steps on a shard that has counted nothing.
#[test]
fn an_uncounted_shard_counts_each_failed_try_and_gives_the_same_outcomes() {
    let observed = scene(0);
    assert!(
        shows(&observed.preset, 0),
        "premise: the count starts at zero: {observed:?}"
    );

    assert!(
        shows(&observed.first.1, TRIES[0]),
        "the count is the first call's three failed tries: {observed:?}"
    );
    assert!(
        shows(&observed.second.1, TRIES[0] + TRIES[1]),
        "the count adds the second call's one failed try: {observed:?}"
    );
    assert!(
        shows(&observed.third.1, TRIES[0] + TRIES[1] + TRIES[2]),
        "the count adds the fill service's two failed tries: {observed:?}"
    );
    assert!(
        shows(&observed.granted.1, TRIES[0] + TRIES[1] + TRIES[2]),
        "a grant with no failed try adds nothing: {observed:?}"
    );

    the_count_decides_no_outcome(&observed);
}

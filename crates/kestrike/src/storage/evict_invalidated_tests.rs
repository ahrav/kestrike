//! A removal step whose selected object was invalidated before the commit removes nothing, and
//! the key's new publication stays mapped. One key is published under label A on
//! `evict_tests::ready` storage and one eviction step runs. Between the step's selection and
//! its commit (`evict::INTERPOSE_BEFORE_COMMIT`) the key's invalidation is acknowledged and the
//! key is published again under label B. Each run records what production answered as history
//! rows: A's publication, the acknowledged invalidation, B's publication, an Evict row of the
//! label of the object the step reports `Commit::Evicted` (and none for any other commit), and
//! the lookup that follows. `oracle::check` judges the rows. The step must commit `Absent`, the
//! lookup must lease B's publication, and the oracle must pass the rows with the History
//! obligation activated.
//!
//! The other runs repeat the steps without the race: with only the invalidation in the hook,
//! with a hook that changes nothing, and with the invalidation and the republication made
//! before the step starts. A last test adds the Evict row of A to the rows of the race's own
//! run, where a commit that took the key's pair for the invalidated victim would record it, and
//! the oracle refuses it.
//!
//! Each run decides its facts into a `Seen` and asserts only after the step, the lookup and the
//! judgment are done.

use std::cell::RefCell;

use super::evict::{Commit, INTERPOSE_BEFORE_COMMIT, OBSERVE_COMMIT};
use super::evict_tests::{generous, ready};
use super::lookup_tests::{body, key, lookup, publish};
use super::publish_tests::RETRIES;
use super::test_platform::TestPlatform;
use super::{AllocationId, LookupError, Storage};
use crate::oracle::{KeyId, Label, Obligation, Outcome, Script, Verdict, check};

const K: KeyId = KeyId(0);
const A: Label = Label(1);
const B: Label = Label(2);
/// The object's key in the cache.
const OBJECT: u8 = 1;
/// No publication of these tests expires.
const DEADLINE: u64 = u64::MAX;
/// The rule of the key model the property names.
const COVERED: &str = "a removal selected a label an invalidation covered";

/// One history row a run records from a production answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recorded {
    /// A publication of the key under the label was acknowledged.
    Published(Label),
    /// The key's invalidation was acknowledged.
    Invalidated,
    /// The step reported the object published under the label `Evicted`.
    Evicted(Label),
    /// A lookup leased the object published under the label.
    Hit(Label),
    /// A lookup proved the key absent.
    Missed,
}

/// What the key does between the step's selection and its commit, or before the step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// The key is invalidated and published again under B.
    Replaced,
    /// The key is invalidated.
    Invalidated,
    /// Nothing: the hook runs and leaves the key as it is.
    Nothing,
}

/// The fixtures and the record of one run, which the `fn()` hooks reach through [`SCENE`].
struct Scene {
    storage: &'static Storage<TestPlatform>,
    rows: Vec<Recorded>,
    /// The object the step selected, as `evict::OBSERVE_COMMIT` saw it before the commit.
    selected: Option<AllocationId>,
    /// Whether production acknowledged the invalidation, once one was made.
    invalidated: Option<bool>,
    /// The identity of the publication under B, once it is made.
    second: Option<AllocationId>,
    /// How many times a change ran.
    changes: u32,
}

thread_local! {
    static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) };
}

fn with_scene<R>(act: impl FnOnce(&mut Scene) -> R) -> R {
    SCENE.with(|scene| {
        act(scene
            .borrow_mut()
            .as_mut()
            .expect("premise: a run is in progress"))
    })
}

/// Invalidates the key and records the acknowledgement.
fn invalidate() {
    let storage = with_scene(|scene| scene.storage);
    let acknowledged = super::attempt_tests::invalidate(storage, &key(OBJECT)).is_ok();
    with_scene(|scene| {
        scene.invalidated = Some(acknowledged);
        if acknowledged {
            scene.rows.push(Recorded::Invalidated);
        }
        scene.changes += 1;
    });
}

/// Invalidates the key, publishes it again under B and records both.
fn replace() {
    invalidate();
    let storage = with_scene(|scene| scene.storage);
    let second = publish(storage, key(OBJECT), DEADLINE, &body(2));
    with_scene(|scene| {
        scene.second = Some(second);
        scene.rows.push(Recorded::Published(B));
    });
}

fn nothing() {
    with_scene(|scene| scene.changes += 1);
}

/// Keeps the victim the step selected: the observer's first call, made before the commit and the hook.
fn selected(victim: AllocationId, commit: Option<Commit>) {
    if commit.is_none() {
        with_scene(|scene| scene.selected = Some(victim));
    }
}

/// The oracle's verdict on the recorded rows.
fn judged(rows: &[Recorded]) -> Verdict {
    let mut script = Script::new();
    for &row in rows {
        match row {
            Recorded::Published(label) => {
                let length = body(if label == A { 1 } else { 2 }).len() as u64;
                script.publish(K, label, length);
            }
            Recorded::Invalidated => {
                script.invalidate(K, Outcome::Acknowledged);
            }
            Recorded::Evicted(label) => script.evict(K, label),
            Recorded::Hit(label) => {
                script.lookup(K, Outcome::Hit, Some(label));
            }
            Recorded::Missed => {
                script.lookup(K, Outcome::Missing, None);
            }
        }
    }
    check(&script.finish())
}

/// What one run decided, as plain values.
#[derive(Debug)]
struct Seen {
    /// The identity of the publication under A.
    first: AllocationId,
    /// The identity of the publication under B, if the run made one.
    second: Option<AllocationId>,
    /// Whether production acknowledged the invalidation, if the run made one.
    invalidated: Option<bool>,
    /// How many times the run's change ran.
    changes: u32,
    /// The object the step selected.
    selected: Option<AllocationId>,
    /// The commit the step reported, if it chose a candidate.
    commit: Option<Commit>,
    /// The lookup after the step: the identity it leased, or its refusal.
    served: Result<AllocationId, LookupError>,
    /// The rows the run recorded.
    rows: Vec<Recorded>,
    /// The oracle's verdict on them.
    verdict: Verdict,
}

/// Publishes the key under A, applies `change` between the step's selection and its commit, or before the step
/// when `before_the_step`, runs one eviction step and one lookup, and judges the recorded rows.
fn run(change: Change, before_the_step: bool) -> Seen {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(ready(8)));
    let first = publish(storage, key(OBJECT), DEADLINE, &body(1));
    SCENE.with(|scene| {
        scene.replace(Some(Scene {
            storage,
            rows: vec![Recorded::Published(A)],
            selected: None,
            invalidated: None,
            second: None,
            changes: 0,
        }))
    });
    let hook: fn() = match change {
        Change::Replaced => replace,
        Change::Invalidated => invalidate,
        Change::Nothing => nothing,
    };
    if before_the_step {
        hook();
    } else {
        INTERPOSE_BEFORE_COMMIT.with(|cell| cell.set(Some(hook)));
    }
    OBSERVE_COMMIT.with(|cell| cell.set(Some(selected)));
    let report = storage.evict_step(&mut generous(), |_, _| true);
    OBSERVE_COMMIT.with(|cell| cell.set(None));
    // A step that chose no candidate never reached the hook: disarm it so it cannot run in a later step.
    INTERPOSE_BEFORE_COMMIT.with(|cell| cell.set(None));
    let Scene {
        storage,
        mut rows,
        selected,
        invalidated,
        second,
        changes,
    } = SCENE
        .with(|scene| scene.borrow_mut().take())
        .expect("premise: the run's scene is still in place");
    let commit = report
        .expect("premise: the eviction step runs to a report")
        .commit;
    // An Evict row is recorded only from the step's report, under the label its victim was published with.
    if let Some(Commit::Evicted { victim, .. }) = commit {
        if victim == first {
            rows.push(Recorded::Evicted(A));
        } else if Some(victim) == second {
            rows.push(Recorded::Evicted(B));
        }
    }
    let mut reader = storage
        .register()
        .expect("premise: the storage admits a registration");
    let served = lookup(&mut reader, &key(OBJECT), RETRIES).map(|lease| lease.id());
    drop(reader);
    match served {
        Ok(id) if id == first => rows.push(Recorded::Hit(A)),
        Ok(id) if Some(id) == second => rows.push(Recorded::Hit(B)),
        Err(LookupError::Missing) => rows.push(Recorded::Missed),
        _ => {}
    }
    let verdict = judged(&rows);
    Seen {
        first,
        second,
        invalidated,
        changes,
        selected,
        commit,
        served,
        rows,
        verdict,
    }
}

#[unit_fixture]
/// The premises every run shares: its change ran once, and the step selected the object the test names.
fn assert_premises(seen: &Seen, selected: AllocationId) {
    assert_eq!(
        seen.changes, 1,
        "premise: the run's change ran once: {seen:?}"
    );
    assert_eq!(
        seen.selected,
        Some(selected),
        "premise: the step selected the object the test names: {seen:?}"
    );
}

/// The premises of a run that invalidated the key and published it again.
fn replaced(seen: &Seen) -> AllocationId {
    assert_eq!(
        seen.invalidated,
        Some(true),
        "premise: the invalidation was acknowledged: {seen:?}"
    );
    let second = seen.second.expect("premise: the key was published again");
    assert_ne!(
        seen.first, second,
        "premise: the republication took a new identity: {seen:?}"
    );
    second
}

#[unit_fixture]
fn assert_accepted(seen: &Seen) {
    assert_eq!(
        seen.verdict.violated(),
        None,
        "{COVERED}: the oracle refuses the rows of the run: {seen:?}"
    );
    assert!(
        seen.verdict.satisfies(&[Obligation::History]),
        "the oracle passes the rows with the History obligation activated: {seen:?}"
    );
}

/// The race itself. The step selects A's object; before its commit the key's invalidation is acknowledged
/// and the key is published under B. The commit matches the selected identity, finds no pair of it and is
/// `Absent`; the run records no Evict row, the oracle passes its rows, and the lookup leases B's publication.
/// A commit that took the key's current pair for the invalidated victim would report A's object `Evicted`,
/// and the oracle would refuse the Evict row as a removal of a label an invalidation covered.
#[test]
fn a_victim_invalidated_and_republished_before_the_commit_is_spared() {
    let seen = run(Change::Replaced, false);
    assert_premises(&seen, seen.first);
    let second = replaced(&seen);
    assert_accepted(&seen);
    assert_eq!(
        seen.commit,
        Some(Commit::Absent),
        "the commit of the invalidated victim removes nothing: {seen:?}"
    );
    assert_eq!(
        seen.rows,
        [
            Recorded::Published(A),
            Recorded::Invalidated,
            Recorded::Published(B),
            Recorded::Hit(B)
        ],
        "the run records no removal and a hit of the new publication: {seen:?}"
    );
    assert_eq!(
        seen.served,
        Ok(second),
        "the key's new publication stays mapped: {seen:?}"
    );
}

/// The same step with only the invalidation before its commit: the commit is `Absent`, the run records no
/// Evict row, the lookup proves the key absent, and the oracle passes the rows.
#[test]
fn a_victim_invalidated_before_the_commit_is_absent() {
    let seen = run(Change::Invalidated, false);
    assert_premises(&seen, seen.first);
    assert_eq!(
        seen.invalidated,
        Some(true),
        "premise: the invalidation was acknowledged: {seen:?}"
    );
    assert_accepted(&seen);
    assert_eq!(
        seen.commit,
        Some(Commit::Absent),
        "the invalidated victim is Absent: {seen:?}"
    );
    assert_eq!(
        seen.rows,
        [
            Recorded::Published(A),
            Recorded::Invalidated,
            Recorded::Missed
        ],
        "{seen:?}"
    );
    assert_eq!(
        seen.served,
        Err(LookupError::Missing),
        "the invalidated key misses: {seen:?}"
    );
}

/// The same step without the fault: the hook runs at the same point and changes nothing. The step reports A's
/// object `Evicted`, the run records its Evict row, the lookup misses, and the oracle passes the rows.
#[test]
fn the_same_step_without_the_invalidation_evicts_the_selected_object() {
    let seen = run(Change::Nothing, false);
    assert_premises(&seen, seen.first);
    assert_eq!(
        (seen.invalidated, seen.second),
        (None, None),
        "premise: nothing touched the key: {seen:?}"
    );
    assert_accepted(&seen);
    assert!(
        matches!(seen.commit, Some(Commit::Evicted { victim, .. }) if victim == seen.first),
        "the step evicts the object it selected: {seen:?}"
    );
    assert_eq!(
        seen.rows,
        [
            Recorded::Published(A),
            Recorded::Evicted(A),
            Recorded::Missed
        ],
        "{seen:?}"
    );
    assert_eq!(
        seen.served,
        Err(LookupError::Missing),
        "the evicted key misses: {seen:?}"
    );
}

/// The same steps without the race: the key is invalidated and published again before the step starts, so the
/// step selects B's object and reports it `Evicted`. The Evict row names B, which no invalidation covers, the
/// lookup misses, and the oracle passes the rows.
#[test]
fn a_step_after_the_republication_evicts_the_new_publication() {
    let seen = run(Change::Replaced, true);
    let second = replaced(&seen);
    assert_premises(&seen, second);
    assert_accepted(&seen);
    assert!(
        matches!(seen.commit, Some(Commit::Evicted { victim, .. }) if victim == second),
        "the step evicts the new publication: {seen:?}"
    );
    assert_eq!(
        seen.rows,
        [
            Recorded::Published(A),
            Recorded::Invalidated,
            Recorded::Published(B),
            Recorded::Evicted(B),
            Recorded::Missed
        ],
        "{seen:?}"
    );
    assert_eq!(
        seen.served,
        Err(LookupError::Missing),
        "the evicted key misses: {seen:?}"
    );
}

/// The check can fail: the rows of the race's own run, with the Evict row of A a commit of the invalidated
/// victim would record at the step's place, are refused by the oracle under the History obligation by the
/// property's rule, with or without the lookup that follows.
#[test]
fn the_oracle_refuses_an_evict_row_of_the_invalidated_label() {
    let seen = run(Change::Replaced, false);
    assert_premises(&seen, seen.first);
    replaced(&seen);
    assert_accepted(&seen);
    let step = seen
        .rows
        .iter()
        .position(|&row| row == Recorded::Published(B))
        .expect("premise: the run recorded the republication")
        + 1;
    let mut altered = seen.rows.clone();
    altered.insert(step, Recorded::Evicted(A));
    for rows in [&altered[..], &altered[..=step]] {
        assert_eq!(
            judged(rows).violated(),
            Some((Obligation::History, COVERED)),
            "the oracle names the property's rule for {rows:?}"
        );
    }
}

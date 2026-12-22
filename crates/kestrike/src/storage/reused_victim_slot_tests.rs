//! A removal step whose selected object was replaced, and whose slot was returned and claimed again before
//! the commit, removes nothing.
//!
//! A removal step commits its victim by exact identity, slot and incarnation, so a step whose selected
//! object lost its visibility before the commit removes nothing.
//!
//! Every test runs one storage of two slots (`evict_tests::ready(2)`) and one key. `run` publishes the
//! victim, the key's first object, and runs one eviction step through `Storage::evict_step`. The key's
//! history around that step is the test's own: it replaces the key, lets certification and service
//! return the replaced victim's slot after its grace (`evict_tests::drain`) and replaces the key a
//! second time, which claims the victim's slot at its next incarnation. `When::BeforeCommit` runs that
//! history at `evict::INTERPOSE_BEFORE_COMMIT`, between the step's selection and its commit, and
//! `When::BeforeStep` runs it before the step starts. After the step the run looks the key up.
//!
//! - `a_step_whose_victim_slot_was_reused_before_the_commit_removes_nothing`: the history at
//!   `BeforeCommit`. The step selected the victim, the victim's mapping was ended by the replacement, and
//!   the slot the commit names now holds the key's second replacement. The commit is `Absent`, the second
//!   replacement stays resident, and the lookup leases it.
//! - `a_step_started_after_the_reuse_evicts_the_slot_s_current_object`: the control without the race,
//!   the history at `BeforeStep`. The step selects the second replacement by its own identity, commits
//!   `Evicted` naming it, and the lookup misses. A step can therefore evict the reused slot's object,
//!   and the first test's `Absent` follows from the selection having preceded the removal.
//!
//! A victim replaced with no reuse of its slot is the case of
//! `evict_tests::a_candidate_replaced_before_commit_leaves_the_new_identity`.
//!
//! A commit that compares only the slot of the allocation a pair resolves to reports the stale victim
//! `Evicted` in the first test and removes the second replacement's mapping.
//!
//! The expected identities come from what the publications returned, never from the step's report.
//! Each run decides what it saw into plain values, lets the fixtures go, and the test asserts last.

use std::cell::RefCell;

use super::evict::{Commit, INTERPOSE_BEFORE_COMMIT};
use super::evict_tests::{drain, generous, ready};
use super::lookup_tests::{body, key};
use super::owner::Storage;
use super::publish_tests::{RETRIES, TRIES, budget};
use super::test_platform::TestPlatform;
use super::{AllocationId, Completed, Replacement, SlotIndex, SlotState};

/// The one key of every run.
const OBJECT: u8 = 1;
/// A deadline no run's clock reaches, as `evict_tests` publishes under.
const DEADLINE: u64 = u64::MAX;

/// Where the history runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    /// Before the step starts.
    BeforeStep,
    /// Between the step's selection and its commit.
    BeforeCommit,
}

/// What the key's history did, from the publications' own returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct History {
    /// The first replacement.
    first: Replacement,
    /// The state and incarnation of the victim's slot after the drain.
    returned: Option<(SlotState, u32)>,
    /// The second replacement.
    second: Replacement,
}

/// The fixtures the commit hook reaches, and what its history did.
struct Scene {
    storage: &'static Storage<TestPlatform>,
    victim: AllocationId,
    history: Option<Result<History, String>>,
}

thread_local! {
    /// The hook is a `fn()`, so the run reaches its fixtures here.
    static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) };
}

/// An object of the key with body `n`, completed and not yet published.
fn completed(
    storage: &'static Storage<TestPlatform>,
    n: u8,
) -> Result<Completed<'static, TestPlatform>, String> {
    let payload = body(n);
    let mut allocation = storage
        .reserve(Some(4), Some(payload.len()), &mut budget())
        .map_err(|error| format!("the reservation of object {n}: {error:?}"))?;
    allocation.mark_written();
    allocation
        .complete(key(OBJECT), DEADLINE, &mut budget())
        .map_err(|(_, error)| format!("the completion of object {n}: {error:?}"))
}

/// Replaces the key by an object with body `n`.
fn replace(storage: &'static Storage<TestPlatform>, n: u8) -> Result<Replacement, String> {
    completed(storage, n)?
        .replace(TRIES, &mut budget())
        .map_err(|(_, error)| format!("the replacement by object {n}: {error:?}"))
}

/// The state and incarnation of `id`'s slot now.
fn slot_of(storage: &Storage<TestPlatform>, id: AllocationId) -> Option<(SlotState, u32)> {
    storage.slot_state(SlotIndex(id.slot_index()))
}

/// Runs the key's history: the replacement, the drain that returns the victim's slot and the second
/// replacement.
fn history(
    storage: &'static Storage<TestPlatform>,
    victim: AllocationId,
) -> Result<History, String> {
    let first = replace(storage, 2)?;
    drain(storage);
    let returned = slot_of(storage, victim);
    let second = replace(storage, 3)?;
    Ok(History {
        first,
        returned,
        second,
    })
}

/// The commit hook: runs the scene's history and records it.
fn interposed() {
    SCENE.with(|scene| {
        let mut scene = scene.borrow_mut();
        let scene = scene.as_mut().expect("a run in progress");
        scene.history = Some(history(scene.storage, scene.victim));
    });
}

/// What one run saw, as plain values.
#[derive(Debug)]
struct Seen {
    /// The identity the victim's publication returned.
    victim: AllocationId,
    /// The victim's slot before the history and the step.
    before: Option<(SlotState, u32)>,
    /// The key's history.
    history: History,
    /// The step's commit.
    commit: Option<Commit>,
    /// Whether the step left a mark pending.
    mark_pending: bool,
    /// The state and incarnation of the victim's slot after the step.
    after: Option<(SlotState, u32)>,
    /// The identity the lookup after the step leased, or the lookup's refusal.
    served: Result<AllocationId, String>,
}

/// Publishes the victim, runs the key's history at `when` and one eviction step, and looks the key up.
fn run(when: When) -> Result<Seen, String> {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(ready(2)));
    let victim = completed(storage, 1)?
        .publish(TRIES, &mut budget())
        .map_err(|(_, error)| format!("the victim's publication: {error:?}"))?;
    let before = slot_of(storage, victim);
    SCENE.with(|scene| {
        scene.replace(Some(Scene {
            storage,
            victim,
            history: None,
        }))
    });
    match when {
        When::BeforeStep => interposed(),
        When::BeforeCommit => INTERPOSE_BEFORE_COMMIT.with(|hook| hook.set(Some(interposed))),
    }
    let report = storage.evict_step(&mut generous(), |_, _| true);
    INTERPOSE_BEFORE_COMMIT.with(|hook| hook.set(None));
    let scene = SCENE
        .with(|scene| scene.borrow_mut().take())
        .ok_or("the run's scene")?;
    let history = scene
        .history
        .ok_or("the step reached no commit, so the hook's history did not run")??;
    let report = report.map_err(|refusal| format!("the eviction step: {refusal:?}"))?;
    let after = slot_of(storage, victim);
    let mut reader = storage
        .register()
        .map_err(|error| format!("the registration: {error:?}"))?;
    let served = reader
        .lookup(&key(OBJECT), RETRIES, &mut budget())
        .map(|lease| lease.id())
        .map_err(|error| format!("{error:?}"));
    drop(reader);
    Ok(Seen {
        victim,
        before,
        history,
        commit: report.commit,
        mark_pending: report.mark_pending,
        after,
        served,
    })
}

#[unit_fixture]
/// Asserts the premises every run shares: the victim was resident at its first incarnation and the
/// first replacement ended its mapping under a new identity.
fn assert_victim_replaced(seen: &Seen, label: &str) {
    assert_eq!(
        seen.before,
        Some((SlotState::Resident, seen.victim.incarnation())),
        "{label}, premise: the victim is resident before the history and the step"
    );
    let first = seen.history.first;
    assert_eq!(
        first.replaced.map(|(replaced, _)| replaced),
        Some(seen.victim),
        "{label}, premise: the first replacement ended the victim's mapping"
    );
    assert_ne!(
        first.id.slot_index(),
        seen.victim.slot_index(),
        "{label}, premise: the first replacement took the other slot"
    );
}

#[unit_fixture]
/// Asserts the premises of a run whose history reused the victim's slot, and returns the second
/// replacement's identity: the drain returned the victim's slot, and the second replacement ended the
/// first one's mapping from the victim's slot at its next incarnation.
fn assert_victim_slot_reused(seen: &Seen, label: &str) -> AllocationId {
    assert_victim_replaced(seen, label);
    assert_eq!(
        seen.history.returned.map(|(state, _)| state),
        Some(SlotState::Free),
        "{label}, premise: certification and service returned the replaced victim's slot after grace"
    );
    let second = seen.history.second;
    assert_eq!(
        second.replaced.map(|(replaced, _)| replaced),
        Some(seen.history.first.id),
        "{label}, premise: the second replacement ended the first replacement's mapping"
    );
    assert_eq!(
        (second.id.slot_index(), second.id.incarnation()),
        (seen.victim.slot_index(), seen.victim.incarnation() + 1),
        "{label}, premise: the second replacement claimed the victim's slot at its next incarnation"
    );
    assert_ne!(
        second.id, seen.victim,
        "{label}, premise: the two identities differ"
    );
    second.id
}

#[test]
fn a_step_whose_victim_slot_was_reused_before_the_commit_removes_nothing() {
    let label = "the victim's slot reused before the commit";
    let seen = run(When::BeforeCommit).expect("the run's steps ran");
    let second = assert_victim_slot_reused(&seen, label);
    assert_eq!(
        seen.commit,
        Some(Commit::Absent),
        "{label}: a removal selected a label already removed: the step selected the victim \
         {:?}, whose mapping the replacement ended before the commit, so the commit removes nothing \
         and reports no object evicted; the slot now holds {second:?}",
        seen.victim
    );
    assert!(
        !seen.mark_pending,
        "{label}: a step that evicted nothing leaves no mark pending"
    );
    assert_eq!(
        seen.after,
        Some((SlotState::Resident, second.incarnation())),
        "{label}: the second replacement stays resident in the reused slot"
    );
    assert_eq!(
        seen.served,
        Ok(second),
        "{label}: a lookup of the key after the step leases the second replacement"
    );
}

#[test]
fn a_step_started_after_the_reuse_evicts_the_slot_s_current_object() {
    let label = "the victim's slot reused before the step started";
    let seen = run(When::BeforeStep).expect("the run's steps ran");
    let second = assert_victim_slot_reused(&seen, label);
    assert!(
        matches!(seen.commit, Some(Commit::Evicted { victim, .. }) if victim == second),
        "{label}: the step selects the slot's current object and evicts it by its own identity \
         {second:?}: {:?}",
        seen.commit
    );
    assert_ne!(
        seen.after,
        Some((SlotState::Resident, second.incarnation())),
        "{label}: the evicted second replacement is no longer resident"
    );
    assert!(
        seen.served.is_err(),
        "{label}: a lookup of the evicted key misses: {:?}",
        seen.served
    );
}

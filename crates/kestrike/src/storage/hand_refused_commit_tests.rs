//! A refused eviction commit leaves the candidate linked with the hand past it.
//!
//! A busy shard gate makes an eviction's commit `Contended` and a poisoned one `Poisoned`, the candidate
//! staying linked with the hand past it. Each run publishes four unleased objects, oldest first, on a storage
//! of one index shard, optionally looks the oldest one or two up once so their visited bits are set, and
//! runs eviction steps.
//!
//! The three layouts reach the three places that choose a candidate: with no hit the hand's member is the
//! candidate; with the oldest hit the step clears its bit and takes the second; with the two oldest hit the
//! walk clears both and takes the third. In each layout a step whose commit finds the shard gate held ends
//! `Contended` with every member still linked and the hand on the candidate's head-side neighbour, and with
//! the gate free again the steps follow hand order, skipping the head and evicting the refused candidate
//! once the hand wraps round to it, and evict the head last. On a poisoned gate each step ends
//! `Poisoned`, links stay, and the hand moves one member further each step. The controls run the same layouts
//! with the gate free: the first step evicts the candidate, and the later steps follow hand order and evict
//! the head last.
//!
//! Every run reads what it saw into plain values, drops its storage and only then asserts, so a failed check
//! ends in the test's own result line.

use super::evict::{Commit, EvictReport};
use super::evict_tests::{generous, ready};
use super::lookup_tests::{body, key, lookup, publish};
use super::owner::Storage;
use super::policy::POLICY_NONE;
use super::publish_tests::RETRIES;
use super::test_platform::TestPlatform;

/// Objects each run publishes, under keys 1 to `OBJECTS`, oldest first.
const OBJECTS: u8 = 4;

/// What stands between a step's selection and its commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    /// Nothing: the shard gate is free.
    Free,
    /// Another holder keeps the shard gate through the first step.
    Held,
    /// The shard gate is poisoned before the first step.
    Poisoned,
}

/// The domain's members, head to tail, and its hand.
fn domain(storage: &Storage<TestPlatform>) -> (Vec<usize>, u32) {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let hand = tables.domain.hand;
    (tables.queue().members(), hand)
}

/// One eviction step as the run saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Step {
    /// The commit's name, or the victim's slot for an eviction.
    commit: Outcome,
    /// Members the selection visited and visited bits it cleared.
    visited: usize,
    cleared: usize,
    /// The members, head to tail, and the hand after the step.
    members: Vec<usize>,
    hand: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Evicted(usize),
    Contended,
    Poisoned,
    Other,
    Nothing,
}

fn outcome(report: &EvictReport) -> Outcome {
    match report.commit {
        Some(Commit::Evicted { victim, .. }) => Outcome::Evicted(victim.slot_index()),
        Some(Commit::Contended) => Outcome::Contended,
        Some(Commit::Poisoned) => Outcome::Poisoned,
        Some(_) => Outcome::Other,
        None => Outcome::Nothing,
    }
}

/// What one run saw.
#[derive(Debug)]
struct Seen {
    /// The slot of each published object, oldest first.
    slots: Vec<usize>,
    /// The members, head to tail, before the first step.
    linked: Vec<usize>,
    /// The first step, whose commit met `Gate`.
    first: Step,
    /// The steps after it, with the gate as the first step left it.
    later: Vec<Step>,
    /// Whether a lookup of each key after the last step returned the
    /// object published under it, oldest first.
    visible: Vec<bool>,
}

fn step(storage: &Storage<TestPlatform>) -> Step {
    let report = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    let (members, hand) = domain(storage);
    Step {
        commit: outcome(&report),
        visited: report.visited,
        cleared: report.cleared,
        members,
        hand,
    }
}

/// Publishes the objects, looks up the `hits` oldest once each, runs one
/// step whose commit meets `gate` and then `more` steps.
fn run(hits: u8, gate: Gate, more: usize) -> Seen {
    let storage = ready(8);
    let ids: Vec<_> = (1..=OBJECTS)
        .map(|n| publish(&storage, key(n), u64::MAX, &body(n)))
        .collect();
    let slots: Vec<usize> = ids.iter().map(|id| id.slot_index()).collect();
    for n in 1..=hits {
        let mut reader = storage.register().unwrap();
        drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
    }
    let (linked, _) = domain(&storage);
    let shard = super::attempt_tests::gate(&storage);
    let first = match gate {
        Gate::Free => step(&storage),
        Gate::Held => {
            let guard = shard.try_lock().unwrap();
            let first = step(&storage);
            drop(guard);
            first
        }
        Gate::Poisoned => {
            shard.try_lock().unwrap().poison();
            step(&storage)
        }
    };
    let later = (0..more).map(|_| step(&storage)).collect();
    let visible = if gate == Gate::Poisoned {
        Vec::new()
    } else {
        let mut reader = storage.register().unwrap();
        (1..=OBJECTS)
            .zip(&ids)
            .map(|(n, id)| {
                lookup(&mut reader, &key(n), RETRIES).is_ok_and(|lease| lease.id() == *id)
            })
            .collect()
    };
    drop(storage);
    Seen {
        slots,
        linked,
        first,
        later,
        visible,
    }
}

/// The premises every run shares: the four objects hold four slots and are
/// linked newest at the head, and the first step's selection took the path
/// the layout aims at, visiting `hits + 1` members and clearing `hits` bits.
fn premises(seen: &Seen, hits: u8) {
    let mut newest_first = seen.slots.clone();
    newest_first.reverse();
    assert_eq!(
        seen.linked, newest_first,
        "premise: the objects are linked newest at the head, oldest at the tail: {seen:?}"
    );
    let mut distinct = seen.slots.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), usize::from(OBJECTS), "{seen:?}");
    assert_eq!(
        (seen.first.visited, seen.first.cleared),
        (usize::from(hits) + 1, usize::from(hits)),
        "premise: the selection passed the {hits} hit members and chose the next: {seen:?}"
    );
}

/// The slot the hand names: the member one step toward the head from the
/// one at `candidate`, counted oldest first.
fn past(seen: &Seen, candidate: usize) -> u32 {
    seen.slots
        .get(candidate + 1)
        .map_or(POLICY_NONE, |&slot| slot as u32)
}

/// With the gate held: the step whose candidate is the member at
/// `hits`, oldest first, ends `Contended` with every member linked and the
/// hand on the candidate's head-side neighbour; the steps after it follow
/// hand order, skipping the head and evicting the refused candidate once the
/// hand wraps round to it, and evict the head last.
fn a_contended_commit_leaves_the_hand_past(hits: u8) {
    let seen = run(hits, Gate::Held, usize::from(OBJECTS));
    premises(&seen, hits);
    let candidate = usize::from(hits);
    assert_eq!(
        (seen.first.commit, &seen.first.members),
        (Outcome::Contended, &seen.linked),
        "a busy shard gate is Contended and the candidate stays linked: {seen:?}"
    );
    assert_eq!(
        seen.first.hand,
        past(&seen, candidate),
        "the refused candidate (slot {}) stays linked with the hand past it: {seen:?}",
        seen.slots[candidate]
    );
    // After a refused commit, `candidate` stays linked and the hand resumes just past it.
    let newest = usize::from(OBJECTS) - 1;
    let order: Vec<Outcome> = (candidate + 1..newest)
        .chain(0..=candidate)
        .chain([newest])
        .map(|at| Outcome::Evicted(seen.slots[at]))
        .collect();
    let victims: Vec<Outcome> = seen.later.iter().map(|step| step.commit).collect();
    assert_eq!(
        victims, order,
        "with the gate free the next steps evict from the hand's member on, the refused candidate goes \
         only when the hand comes round to it, and the newest member goes last: {seen:?}"
    );
    assert_eq!(
        seen.later.last().map(|step| step.members.len()),
        Some(0),
        "{seen:?}"
    );
    assert_eq!(seen.visible, [false; OBJECTS as usize], "{seen:?}");
}

/// The control with the gate free: the same layout's first step evicts the
/// candidate, and the later steps follow hand order, wrapping at the head.
fn a_free_gate_evicts_the_candidate(hits: u8) {
    let seen = run(hits, Gate::Free, usize::from(OBJECTS) - 1);
    premises(&seen, hits);
    let candidate = usize::from(hits);
    let newest = usize::from(OBJECTS) - 1;
    let order: Vec<Outcome> = (candidate..newest)
        .chain(0..candidate)
        .chain([newest])
        .map(|at| Outcome::Evicted(seen.slots[at]))
        .collect();
    let victims: Vec<Outcome> = std::iter::once(&seen.first)
        .chain(&seen.later)
        .map(|step| step.commit)
        .collect();
    assert_eq!(victims, order, "{seen:?}");
    assert_eq!(
        seen.first.members.len(),
        usize::from(OBJECTS) - 1,
        "the evicted candidate left the list: {seen:?}"
    );
    assert_eq!(seen.visible, [false; OBJECTS as usize], "{seen:?}");
}

#[test]
fn a_contended_commit_of_the_hands_member_leaves_the_hand_on_its_neighbour() {
    a_contended_commit_leaves_the_hand_past(0);
}

#[test]
fn a_contended_commit_after_one_cleared_bit_leaves_the_hand_past_the_candidate() {
    a_contended_commit_leaves_the_hand_past(1);
}

#[test]
fn a_contended_commit_after_a_walk_leaves_the_hand_past_the_candidate() {
    a_contended_commit_leaves_the_hand_past(2);
}

#[test]
fn a_poisoned_gate_refuses_each_commit_and_the_hand_moves_past_each_candidate() {
    let seen = run(0, Gate::Poisoned, 2);
    premises(&seen, 0);
    let steps: Vec<&Step> = std::iter::once(&seen.first).chain(&seen.later).collect();
    let commits: Vec<Outcome> = steps.iter().map(|step| step.commit).collect();
    assert_eq!(
        commits,
        [Outcome::Poisoned; 3],
        "a poisoned shard gate is Poisoned: {seen:?}"
    );
    assert!(
        steps.iter().all(|step| step.members == seen.linked),
        "each refused candidate stays linked: {seen:?}"
    );
    let hands: Vec<u32> = steps.iter().map(|step| step.hand).collect();
    assert_eq!(
        hands,
        [past(&seen, 0), past(&seen, 1), past(&seen, 2)],
        "each refused candidate stays linked with the hand past it, so the next step's \
         candidate is the next member toward the head: {seen:?}"
    );
}

#[test]
fn a_contended_commit_leaves_the_candidate_visible() {
    let seen = run(1, Gate::Held, 0);
    premises(&seen, 1);
    assert_eq!(seen.first.commit, Outcome::Contended, "{seen:?}");
    assert_eq!(seen.first.members, seen.linked, "{seen:?}");
    assert_eq!(
        seen.visible, [true; OBJECTS as usize],
        "the refused candidate, like every other member, is still found by its key: {seen:?}"
    );
}

#[test]
fn a_free_gate_evicts_the_hands_member_and_then_its_neighbours() {
    a_free_gate_evicts_the_candidate(0);
}

#[test]
fn a_free_gate_evicts_the_member_after_one_cleared_bit() {
    a_free_gate_evicts_the_candidate(1);
}

#[test]
fn a_free_gate_evicts_the_member_the_walk_chose() {
    a_free_gate_evicts_the_candidate(2);
}

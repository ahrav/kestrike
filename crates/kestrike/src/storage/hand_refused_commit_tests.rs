//! Every run reads what it saw into plain values, drops its storage and only then asserts, so a failed check
//! ends in the test's own result line.

use super::allocation::AllocationId;
use super::evict::{Commit, EvictReport};
use super::evict_tests::{generous, ready};
use super::lookup_tests::{body, key, lookup, publish, replace};
use super::maintain_tests::{maintain, storage_arena, watermarks};
use super::owner::Storage;
use super::policy::POLICY_NONE;
use super::publish_tests::RETRIES;
use super::test_platform::TestPlatform;
use crate::index::ShardIndex;
use std::sync::atomic::Ordering;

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
    History,
    Poisoned,
    Other,
    Nothing,
}

fn outcome(report: &EvictReport) -> Outcome {
    match report.commit {
        Some(Commit::Evicted { victim, .. }) => Outcome::Evicted(victim.slot_index()),
        Some(Commit::Contended) => Outcome::Contended,
        Some(Commit::History) => Outcome::History,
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

fn a_contended_commit_puts_the_hand_back(hits: u8) {
    let seen = run(hits, Gate::Held, usize::from(OBJECTS));
    premises(&seen, hits);
    let candidate = usize::from(hits);
    assert_eq!(
        (seen.first.commit, &seen.first.members),
        (Outcome::Contended, &seen.linked),
        "a busy shard gate is Contended and the candidate stays linked: {seen:?}"
    );
    assert_eq!(
        seen.first.hand, seen.slots[candidate] as u32,
        "the refused candidate (slot {}) stays linked with the hand on it: {seen:?}",
        seen.slots[candidate]
    );
    let newest = usize::from(OBJECTS) - 1;
    let order: Vec<Outcome> = (candidate..newest)
        .chain(0..candidate)
        .chain([newest])
        .map(|at| Outcome::Evicted(seen.slots[at]))
        .collect();
    let victims: Vec<Outcome> = seen.later.iter().map(|step| step.commit).collect();
    assert_eq!(
        victims, order,
        "with the gate free the next step evicts the refused candidate, the steps behind it follow hand \
         order, and the newest member goes last: {seen:?}"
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
fn a_contended_commit_of_the_hands_member_puts_the_hand_back_on_it() {
    a_contended_commit_puts_the_hand_back(0);
}

#[test]
fn a_contended_commit_after_one_cleared_bit_puts_the_hand_back_on_the_candidate() {
    a_contended_commit_puts_the_hand_back(1);
}

#[test]
fn a_contended_commit_after_a_walk_puts_the_hand_back_on_the_candidate() {
    a_contended_commit_puts_the_hand_back(2);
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

struct Refused {
    slots: Vec<usize>,
    linked: Vec<usize>,
    refused: Vec<Step>,
    later: Vec<Step>,
    counts: (u64, u64),
}

fn refused_by_the_log(hits: u8, calls: usize) -> Refused {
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
    storage.with_suffix(|log| log.hold(true)).unwrap();
    let refused = (0..calls).map(|_| step(&storage)).collect();
    let totals = storage.maintain_totals();
    let counts = (totals.refused, totals.hand_backs);
    storage.with_suffix(|log| log.hold(false)).unwrap();
    let later = (0..OBJECTS).map(|_| step(&storage)).collect();
    drop(storage);
    Refused {
        slots,
        linked,
        refused,
        later,
        counts,
    }
}

#[test]
fn a_hundred_commits_that_the_log_refuses_leave_the_hand_on_the_candidate_and_the_first_victim_is_the_oldest()
 {
    for hits in 0..=2_u8 {
        let seen = refused_by_the_log(hits, 100);
        let candidate = usize::from(hits);
        let held = seen.refused.iter().all(|step| {
            step.commit == Outcome::History
                && step.members == seen.linked
                && step.hand == seen.slots[candidate] as u32
        });
        assert!(
            held,
            "{hits} hits: each of 100 steps ends History with every member linked and the hand on the \
             candidate: {:?}",
            seen.refused.iter().find(|step| {
                step.commit != Outcome::History || step.hand != seen.slots[candidate] as u32
            })
        );
        let newest = usize::from(OBJECTS) - 1;
        let order: Vec<Outcome> = (candidate..newest)
            .chain(0..candidate)
            .chain([newest])
            .map(|at| Outcome::Evicted(seen.slots[at]))
            .collect();
        let victims: Vec<Outcome> = seen.later.iter().map(|step| step.commit).collect();
        assert_eq!(
            victims, order,
            "{hits} hits: with room in the log the first victim is the oldest member with a clear bit"
        );
        assert_eq!(
            seen.counts,
            (100, 100),
            "{hits} hits: the storage's totals count each refusal of the log and each return of the hand"
        );
    }
}

#[test]
fn a_refused_candidate_that_is_read_meanwhile_keeps_its_place_for_one_round() {
    let storage = ready(8);
    let ids: Vec<_> = (1..=OBJECTS)
        .map(|n| publish(&storage, key(n), u64::MAX, &body(n)))
        .collect();
    let slots: Vec<usize> = ids.iter().map(|id| id.slot_index()).collect();
    storage.with_suffix(|log| log.hold(true)).unwrap();
    let refused = step(&storage);
    storage.with_suffix(|log| log.hold(false)).unwrap();
    let mut reader = storage.register().unwrap();
    drop(lookup(&mut reader, &key(1), RETRIES).unwrap());
    let next = step(&storage);
    let kept = lookup(&mut reader, &key(1), RETRIES).is_ok_and(|lease| lease.id() == ids[0]);
    drop(reader);
    drop(storage);
    assert_eq!(
        (refused.commit, refused.hand),
        (Outcome::History, slots[0] as u32)
    );
    assert_eq!(
        (next.commit, next.cleared, kept),
        (Outcome::Evicted(slots[1]), 1, true),
        "the read sets the candidate's bit, so the next step clears it and takes the second oldest"
    );
}

#[test]
fn a_refused_candidate_that_is_published_again_meanwhile_leaves_the_hand_to_the_next_oldest() {
    let storage = ready(8);
    let ids: Vec<_> = (1..=OBJECTS)
        .map(|n| publish(&storage, key(n), u64::MAX, &body(n)))
        .collect();
    let slots: Vec<usize> = ids.iter().map(|id| id.slot_index()).collect();
    storage.with_suffix(|log| log.hold(true)).unwrap();
    let refused = step(&storage);
    storage.with_suffix(|log| log.hold(false)).unwrap();
    let again = replace(&storage, key(1), u64::MAX, &body(9)).id;
    let next = step(&storage);
    let mut reader = storage.register().unwrap();
    let kept = lookup(&mut reader, &key(1), RETRIES).is_ok_and(|lease| lease.id() == again);
    drop(reader);
    drop(storage);
    assert_eq!(
        (refused.commit, refused.hand),
        (Outcome::History, slots[0] as u32)
    );
    assert_eq!(
        (next.commit, kept),
        (Outcome::Evicted(slots[1]), true),
        "the new version of the key is the newest member, and the step takes the second oldest"
    );
}

#[test]
fn a_victim_left_for_the_next_selection_is_its_first_candidate_under_the_same_incarnation_alone() {
    let word = |id: AllocationId, incarnation: u32| {
        (id.slot_index() as u64) << 32 | u64::from(incarnation)
    };
    let run = |stale: bool| {
        let storage = ready(8);
        let ids: Vec<_> = (1..=OBJECTS)
            .map(|n| publish(&storage, key(n), u64::MAX, &body(n)))
            .collect();
        let slots: Vec<usize> = ids.iter().map(|id| id.slot_index()).collect();
        let incarnation = ids[1].incarnation() + u32::from(stale);
        storage
            .maintain
            .hand_back
            .store(word(ids[1], incarnation), Ordering::Relaxed);
        let next = step(&storage);
        let left = storage.maintain.hand_back.load(Ordering::Relaxed);
        drop(storage);
        (next.commit, left, slots)
    };
    let (commit, left, slots) = run(false);
    assert_eq!(
        (commit, left),
        (Outcome::Evicted(slots[1]), super::evict::NO_HAND_BACK),
        "the selection begins at the member the word names"
    );
    let (commit, left, slots) = run(true);
    assert_eq!(
        (commit, left),
        (Outcome::Evicted(slots[0]), super::evict::NO_HAND_BACK),
        "a word of another incarnation moves no hand"
    );
}

/// The limit that the head of `evict` states: while another thread holds the shard of the oldest member, twelve
/// maintenance calls of a short volume evict no member, though the next two old ones are of a free shard. Expiry has
/// a place of its own, so where the second of the two has expired it goes meanwhile. With both shards free the three
/// go.
#[test]
fn a_held_shard_s_old_member_keeps_the_hand_from_the_members_of_a_free_shard() {
    for (held, expired, goes) in [
        (true, false, [false; 3]),
        (true, true, [false, false, true]),
        (false, false, [true; 3]),
    ] {
        let storage = storage_arena(16, Some(watermarks(6, 1)), 200, 2, 0, 40);
        // The storage draws its hash keys, so the route alone tells a key's shard.
        let on = |shard: usize| {
            let storage = &storage;
            (1..=u8::MAX)
                .filter(move |&n| storage.route(&key(n)).unwrap().shard() == ShardIndex(shard))
        };
        let (mut first, second) = (on(0), on(1));
        let keys: Vec<u8> = (first.next().into_iter())
            .chain(second.take(2))
            .chain(first)
            .take(15)
            .collect();
        let ends = |at| if expired && at == 2 { 10 } else { u64::MAX };
        let slots: Vec<usize> = (keys.iter().enumerate())
            .map(|(at, &n)| publish(&storage, key(n), ends(at), &[n; 100]).slot_index())
            .collect();
        storage.platform.ticks(&[Some(10)]);
        let guard = held.then(|| super::attempt_tests::gate(&storage).try_lock().unwrap());
        for _ in 0..12 {
            maintain(&storage);
        }
        drop(guard);
        let (members, _) = domain(&storage);
        let gone = [0, 1, 2].map(|at| !members.contains(&slots[at]));
        let row = format!("held {held}, expired {expired}");
        assert_eq!(gone, goes, "{row}: {members:?} of {slots:?}");
        if held {
            assert_eq!(members.len(), slots.len() - usize::from(expired), "{row}");
        }
    }
}

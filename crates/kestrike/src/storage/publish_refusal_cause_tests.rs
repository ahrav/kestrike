//! Three causes of a refused `Completed::publish`, one a step: `Contended` under an attempt allowance of
//! zero, `IndexFull` on a terminal shard while another shard still has room, and `Contended` on a gate an
//! attempt found poisoned. The busy gate, the other cause of `Contended`, is judged in `publish_tests`
//! (`every_refusal_leaves_the_shard_unchanged_and_refunds_only_its_own_claims`). Each publication here
//! meets a free gate or a poisoned one.
//!
//! One indexed storage of two shards under the `by_first_byte` seam: keys whose first byte is below 128 route to
//! shard zero and the rest to shard one. The first test makes three refused publications and one granted, in
//! this order, so that each refusal has one cause only:
//!   (a) a zero allowance on shard one while its gate is free and its sequence stable: `Contended`, no
//!       coordination attempt charged, no failed try counted, nothing published; the same owner then publishes
//!       with a nonzero allowance, which is the granted publication and shows that only the allowance refused;
//!   (b) a nonzero allowance on shard zero after the production transition made it terminal: `IndexFull`, the
//!       sequence word as it was, while shard one still serves the key published before;
//!   (c) a nonzero allowance on shard one after a panicking holder poisoned its gate: `Contended` after exactly
//!       one charged coordination attempt of the two allowed, and one failed try counted.
//! The second test is the sibling of (a): the same steps with an allowance of one, which publishes at the first
//! attempt.
//!
//! The expected answers come from the documentation of `PublishError` and from the allowance each call passes. Nothing is read
//! back from the publication to decide what it should have answered.

use std::sync::atomic::Ordering;

use super::budget::WorkBudget;
use super::publish::terminate_if_exhausting;
use super::publish_tests::{
    TRIES, budget, candidates, completed, discard, key, report, two_shards_at,
};
use super::test_platform::TestPlatform;
use super::{Completed, PublishError};
use crate::index::{ShardIndex, TERMINAL};

/// What a refused publication left: the owner, the refusal, and the coordination attempts it charged.
fn refused<'s>(
    owner: Completed<'s, TestPlatform>,
    tries: usize,
    what: &str,
) -> (Completed<'s, TestPlatform>, PublishError, usize) {
    let mut spent: WorkBudget = budget();
    match owner.publish(tries, &mut spent) {
        Err((owner, error)) => (owner, error, spent.counters().coordination_attempts),
        Ok(id) => panic!(
            "{what} must be refused, and it published {id:?} after {} coordination attempts",
            spent.counters().coordination_attempts
        ),
    }
}

#[test]
fn a_zero_allowance_a_terminal_shard_and_a_poisoned_gate_each_refuse_as_disclosed() {
    // Two shards of four admissions each; a new shard's sequence is zero, which the fixture stores again.
    let storage = two_shards_at(0);
    let index = storage
        .index
        .as_ref()
        .expect("premise: the storage is indexed");
    let before = report(&storage, 1);
    assert!(
        !before.terminal && before.visible == 0 && before.failed_tries == 0,
        "premise: shard one starts empty, stable and with no failed try: {before:?}"
    );

    // (a) A zero allowance against a free gate.
    let shard_one = index
        .image
        .shard(ShardIndex(1))
        .expect("premise: shard one is enabled");
    // SAFETY: the index mapping is live for the storage's lifetime.
    let gate = unsafe { shard_one.gate(&index.mapping) };
    drop(
        gate.try_lock()
            .expect("premise: shard one's gate is free before the zero-allowance publication"),
    );
    let owner = completed(&storage, key(200));
    let (owner, error, charged) = refused(owner, 0, "a publication with a zero attempt allowance");
    assert_eq!(
        error,
        PublishError::Contended,
        "a zero attempt allowance answers Contended"
    );
    assert_eq!(
        charged, 0,
        "a zero attempt allowance makes no gate attempt, so it charges none"
    );
    let after = report(&storage, 1);
    assert_eq!(
        after.failed_tries, 0,
        "a zero attempt allowance makes no gate attempt, so no try failed: {after:?}"
    );
    assert_eq!(
        (after.sequence, after.visible, after.reserved),
        (before.sequence, before.visible, before.reserved),
        "the refused publication leaves the shard as it was"
    );
    assert!(
        candidates(&storage, &key(200)).is_empty(),
        "the refused publication published nothing, so a lookup of its key misses"
    );
    drop(
        gate.try_lock()
            .expect("the refused publication left the gate free and unpoisoned"),
    );

    // The granted publication: the same owner, a nonzero allowance.
    let mut spent = budget();
    let published = match owner.publish(TRIES, &mut spent) {
        Ok(id) => id,
        Err((_, error)) => panic!(
            "only the zero allowance refused, so the same owner publishes with {TRIES} attempts: {error:?}"
        ),
    };
    assert_eq!(
        spent.counters().coordination_attempts,
        1,
        "premise: the granted publication took the free gate at its first attempt"
    );
    assert_eq!(candidates(&storage, &key(200)), vec![published]);
    assert_eq!(report(&storage, 1).visible, 1);

    // (b) A terminal shard. The production transition makes shard zero terminal from the last sequence a
    // commit may not leave.
    let shard_zero = index
        .image
        .shard(ShardIndex(0))
        .expect("premise: shard zero is enabled");
    // SAFETY: as above.
    let control = unsafe { shard_zero.control(&index.mapping) };
    control.sequence.store(TERMINAL - 2, Ordering::SeqCst);
    assert!(
        terminate_if_exhausting(control, shard_zero, TERMINAL - 2, 0),
        "premise: a commit from TERMINAL - 2 would exhaust the sequence"
    );
    let terminal = report(&storage, 0);
    assert!(
        terminal.terminal && terminal.sequence == TERMINAL,
        "premise: shard zero is terminal before the publication: {terminal:?}"
    );
    let owner = completed(&storage, key(1));
    let (owner, error, _) = refused(owner, TRIES, "a publication on a terminal shard");
    assert_eq!(
        error,
        PublishError::IndexFull,
        "a publication on a terminal shard answers IndexFull"
    );
    discard(&storage, owner);
    let after = report(&storage, 0);
    assert_eq!(
        (
            after.sequence,
            after.terminal,
            after.visible,
            after.reserved
        ),
        (TERMINAL, true, 0, 0),
        "the refusal leaves the terminal shard's sequence word and counts as they were"
    );
    // Other shards may still have room: shard one is not terminal and still serves its key.
    assert!(!report(&storage, 1).terminal);
    assert_eq!(candidates(&storage, &key(200)), vec![published]);

    // (c) A poisoned gate: a holder that unwinds under shard one's gate poisons it.
    let before = report(&storage, 1);
    std::thread::scope(|scope| {
        let holder = scope.spawn(|| {
            let _held = gate
                .try_lock()
                .expect("premise: the holder takes shard one's free gate");
            panic!("the holder unwinds under the gate, which poisons it");
        });
        assert!(holder.join().is_err(), "premise: the holder panicked");
    });
    let owner = completed(&storage, key(201));
    let (owner, error, charged) = refused(owner, TRIES, "a publication on a poisoned gate");
    assert_eq!(
        error,
        PublishError::Contended,
        "a publication whose attempt finds the gate poisoned answers Contended"
    );
    assert_eq!(
        charged, 1,
        "the attempt that finds the gate poisoned is the only one of the {TRIES} allowed"
    );
    discard(&storage, owner);
    let after = report(&storage, 1);
    assert_eq!(
        after.failed_tries,
        before.failed_tries + 1,
        "the one attempt on the poisoned gate is one failed try: {after:?}"
    );
    assert_eq!(
        (after.sequence, after.visible, after.reserved),
        (before.sequence, before.visible, before.reserved),
        "the refused publication leaves the shard as it was"
    );
}

/// The sibling of case (a): the same steps with an allowance of one, which is enough against a free gate.
#[test]
fn an_allowance_of_one_on_a_free_gate_publishes_at_its_first_attempt() {
    let storage = two_shards_at(0);
    let owner = completed(&storage, key(200));
    let mut spent = budget();
    let published = match owner.publish(1, &mut spent) {
        Ok(id) => id,
        Err((_, error)) => panic!(
            "no cause of Contended or IndexFull holds, and the publication answered {error:?}"
        ),
    };
    assert_eq!(spent.counters().coordination_attempts, 1);
    let after = report(&storage, 1);
    assert_eq!((after.visible, after.failed_tries), (1, 0), "{after:?}");
    assert_eq!(candidates(&storage, &key(200)), vec![published]);
}

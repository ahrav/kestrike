//! `lost_capacity` is `N - V` for the `V` a shard keeps at its terminal transition.
//!
//! A shard of capacity N = 8 (`attempt_tests::ready`) holds V published residents and its sequence word
//! is planted one commit short of exhaustion (`TERMINAL - 2`), as the tree's tests plant it. One resident
//! is then removed, by exact removal or by an open invalidation. The removal makes the shard terminal, so
//! the shard keeps V - 1 residents at the transition and the recorded lost capacity is N - (V - 1): the
//! entry the removal frees is counted among the admissions the terminal shard can no longer grant.
//! The control runs the same steps with the sequence word left where the publications put it: the shard
//! stays open, the removal commits one bracket, and no lost capacity is recorded.
//!
//! Each run decides its observations into a value and lets the storage go before a test asserts. The
//! expected values come from the tests' own N and V, never from the shard's report.
//! Not shown here: the late refusals, where a hold that ends with nothing stored keeps the found resident.

use std::sync::atomic::Ordering;

use crate::index::TERMINAL;

use super::allocation::RetireOutcome;
use super::attempt_tests::{invalidate, ready, shard_control};
use super::publish_tests::{TRIES, budget, completed, key, report};

/// The capacity N of the one shard `attempt_tests::ready` builds.
const CAPACITY: usize = 8;

/// How a run ends one resident's mapping.
#[derive(Debug, Clone, Copy)]
enum Removal {
    /// `Storage::remove` of the resident's key and identity.
    Exact,
    /// `Storage::invalidate` of the resident's key, under an open cutoff.
    Invalidation,
}

/// Where the sequence word stands when the removal starts.
#[derive(Debug, Clone, Copy)]
enum Sequence {
    /// One commit short of exhaustion: the removal's commit would land on the reserved value.
    NearTerminal,
    /// Where the publications left it.
    AsPublished,
}

/// What one run showed.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    /// Residents the shard reported before the removal.
    visible_before: usize,
    /// Whether the shard was terminal, and its lost capacity, before the removal.
    before: (bool, usize),
    /// The removal ended the first resident's mapping and recorded its retirement.
    removed: bool,
    /// The sequence value an invalidation reported; `None` for an exact removal.
    committed: Option<u64>,
    /// How far the sequence word moved over the removal.
    advanced: u64,
    /// Whether the shard is terminal after the removal.
    terminal: bool,
    /// Residents the shard reports after the removal.
    visible: usize,
    /// The lost capacity the shard reports after the removal.
    lost_capacity: usize,
}

/// Publishes `residents` keys into a fresh shard, places the sequence word, removes the first resident
/// and reports the shard before and after.
fn run(residents: u8, sequence: Sequence, removal: Removal) -> Shown {
    let storage = ready(2);
    let ids: Vec<_> = (1..=residents)
        .map(|n| {
            completed(&storage, key(n))
                .publish(TRIES, &mut budget())
                .expect("premise: a publication into a shard with room succeeds")
        })
        .collect();
    if let Sequence::NearTerminal = sequence {
        shard_control(&storage)
            .sequence
            .store(TERMINAL - 2, Ordering::SeqCst);
    }
    let before = report(&storage, 0);
    let (removed, committed) = match removal {
        Removal::Exact => (
            storage.remove(&key(1), ids[0], TRIES, &mut budget()) == Ok(RetireOutcome::Recorded),
            None,
        ),
        Removal::Invalidation => match invalidate(&storage, &key(1)) {
            Ok(ended) => (
                ended.removed == Some((ids[0], RetireOutcome::Recorded)) && ended.revoked.is_none(),
                Some(ended.sequence),
            ),
            Err(_) => (false, None),
        },
    };
    let after = report(&storage, 0);
    Shown {
        visible_before: before.visible,
        before: (before.terminal, before.lost_capacity),
        removed,
        committed,
        advanced: after.sequence.wrapping_sub(before.sequence),
        terminal: after.terminal,
        visible: after.visible,
        lost_capacity: after.lost_capacity,
    }
}

#[unit_fixture]
/// What a removal that makes the shard terminal leaves, for `residents` before it.
fn terminal_transition(residents: u8, committed: Option<u64>) -> Shown {
    let kept = usize::from(residents) - 1;
    Shown {
        visible_before: usize::from(residents),
        before: (false, 0),
        removed: true,
        committed,
        // From `TERMINAL - 2` to `TERMINAL`.
        advanced: 2,
        terminal: true,
        visible: kept,
        // `N - V` for the `V` the shard keeps at the transition.
        lost_capacity: CAPACITY - kept,
    }
}

#[unit_fixture]
/// What the same removal leaves in a shard that stays open.
fn open_removal(residents: u8, committed: Option<u64>) -> Shown {
    Shown {
        visible_before: usize::from(residents),
        before: (false, 0),
        removed: true,
        committed,
        // One bracket: the odd store and the even commit.
        advanced: 2,
        terminal: false,
        visible: usize::from(residents) - 1,
        lost_capacity: 0,
    }
}

/// An exact removal that makes its shard terminal records `N - (V - 1)`: with two residents, 8 - 1.
#[test]
fn an_exact_removal_that_makes_the_shard_terminal_counts_the_entry_it_frees() {
    let shown = run(2, Sequence::NearTerminal, Removal::Exact);
    assert_eq!(
        shown,
        terminal_transition(2, None),
        "exact removal, two residents"
    );
    assert_eq!(shown.lost_capacity, 7, "N - V is 8 - 1");
}

/// An open invalidation that removes a resident and makes its shard terminal records the same value.
#[test]
fn an_open_invalidation_that_makes_the_shard_terminal_counts_the_entry_it_frees() {
    let shown = run(2, Sequence::NearTerminal, Removal::Invalidation);
    assert_eq!(
        shown,
        terminal_transition(2, Some(TERMINAL)),
        "open invalidation, two residents"
    );
    assert_eq!(shown.lost_capacity, 7, "N - V is 8 - 1");
}

/// With one resident and with three, each removal records `N - (V - 1)`: 8 and 6.
#[test]
fn the_recorded_value_follows_the_residents_the_shard_keeps() {
    let shown: Vec<_> = [1u8, 3]
        .into_iter()
        .flat_map(|residents| {
            [
                (
                    residents,
                    run(residents, Sequence::NearTerminal, Removal::Exact),
                    None,
                ),
                (
                    residents,
                    run(residents, Sequence::NearTerminal, Removal::Invalidation),
                    Some(TERMINAL),
                ),
            ]
        })
        .collect();
    for (residents, shown, committed) in &shown {
        assert_eq!(
            *shown,
            terminal_transition(*residents, *committed),
            "{residents} residents"
        );
    }
    let recorded: Vec<_> = shown
        .iter()
        .map(|(_, shown, _)| shown.lost_capacity)
        .collect();
    assert_eq!(recorded, [8, 8, 6, 6], "N - V for V of 0 and of 2");
}

/// The control: the same removals in a shard far from exhaustion leave it open and record no lost
/// capacity.
#[test]
fn the_same_removals_far_from_exhaustion_leave_the_shard_open() {
    let exact = run(2, Sequence::AsPublished, Removal::Exact);
    let invalidation = run(2, Sequence::AsPublished, Removal::Invalidation);
    assert_eq!(exact, open_removal(2, None), "control: exact removal");
    let committed = invalidation.committed;
    assert_eq!(
        invalidation,
        open_removal(2, committed),
        "control: open invalidation"
    );
    assert!(
        committed.is_some_and(|sequence| sequence != TERMINAL),
        "control: the invalidation commits below the terminal value, got {committed:?}"
    );
}

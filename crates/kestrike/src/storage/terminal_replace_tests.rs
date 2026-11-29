//! A terminal shard keeps refusing replacements and still ends mappings: where the sequence bracket is gone, a replacement is refused `IndexFull`, for a key the shard maps and for one it never held, while an exact removal and an invalidation proceed under the terminal value.
//!
//! One shard holds three keys, A, B and C.
//! The sequence is stored two below the terminal value and A is invalidated, so that commit reports the terminal value and the shard is terminal from then on with B and C mapped.
//! Four steps follow, with the shard's report read after each: a replacement of B, a replacement of D, which the shard never held, an exact removal of B under the identity B was published with, and an invalidation of C.
//!
//! Both replacements hand their owner back and leave the report as it was: the visible keys, the reserved entries, the free overflow buckets, the lost capacity, the sequence and the terminal flag.
//! That B's mapping stayed is shown by the removal, which removes B only under the identity the mapping holds.
//! The removal answers `Recorded` and the invalidation answers with C's identity and the terminal value as its sequence; each takes one visible key from the report, which ends at none.
//!
//! The control runs the same steps without storing the sequence, so the shard keeps serving: the replacement of B ends B's first mapping, the replacement of D inserts, both removals succeed below the terminal value, and the shard never reports itself terminal.
//! The refusals of the first run therefore come from the terminal state alone.
//!
//! A run reads what it saw into a `Seen` value and drops its storage before any assertion.

use std::sync::atomic::Ordering;

use super::publish_tests::{
    TRIES, budget, completed, index_config, install_seam, key, one_chain, report, storage,
};
use super::remove::RemoveError;
use super::test_platform::TestPlatform;
use super::{
    AllocationId, InvalidateError, PublishError, RetireOutcome, ReturnOutcome, ShardReport, Storage,
};
use crate::index::{ShardIndex, TERMINAL};

/// The first bytes of the four keys; `one_chain` puts keys that share a high nibble in one
/// bucket chain of the one shard.
const A: u8 = 0x41;
const B: u8 = 0x42;
const C: u8 = 0x43;
const D: u8 = 0x44;

/// Slots of the pool: one per publication and per refused owner, with room to spare.
const SLOTS: usize = 16;

/// Visible keys the one shard admits.
const SHARD_LIMIT: usize = 4;

/// What the shard reports, without its count of failed gate tries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Counts {
    visible: usize,
    reserved: usize,
    free_overflow: usize,
    lost_capacity: usize,
    sequence: u64,
    terminal: bool,
}

impl Counts {
    fn of(report: ShardReport) -> Self {
        Self {
            visible: report.visible,
            reserved: report.reserved,
            free_overflow: report.free_overflow,
            lost_capacity: report.lost_capacity,
            sequence: report.sequence,
            terminal: report.terminal,
        }
    }
}

/// A replacement's answer: the identity it published and the identity whose mapping it ended.
type Replaced = Result<(AllocationId, Option<AllocationId>), PublishError>;

/// What one run saw.
#[derive(Debug, PartialEq)]
struct Seen {
    /// The identities B and C were published with.
    b: AllocationId,
    c: AllocationId,
    /// The report before step 1, with B and C mapped.
    start: Counts,
    /// Step 1, the replacement of B, and the report after it.
    present: Replaced,
    after_present: Counts,
    /// Step 2, the replacement of D, and the report after it.
    absent: Replaced,
    after_absent: Counts,
    /// Step 3, the exact removal of B, whether it named the identity B was published with, and
    /// the report after it.
    removal: Result<RetireOutcome, RemoveError>,
    removal_names_first: bool,
    after_removal: Counts,
    /// Step 4, the invalidation of C: its sequence and the identity it removed, and the report
    /// after it.
    invalidation: Result<(u64, Option<AllocationId>), InvalidateError>,
    end: Counts,
}

fn counts(store: &Storage<TestPlatform>) -> Counts {
    Counts::of(report(store, 0))
}

/// Replaces `byte`'s key with a fresh object; a refused owner returns its block, so the refusal
/// holds no slot afterwards.
fn replace(store: &Storage<TestPlatform>, byte: u8) -> Result<Replaced, String> {
    match completed(store, key(byte)).replace(TRIES, &mut budget()) {
        Ok(done) => Ok(Ok((done.id, done.replaced.map(|(id, _)| id)))),
        Err((owner, error)) => {
            let returned = store.return_allocation(owner.release(), &mut budget());
            if returned != Ok(ReturnOutcome::Returned) {
                return Err(format!(
                    "premise: the owner a refused replacement of {byte:#x} hands back returns its block, got {returned:?}"
                ));
            }
            Ok(Err(error))
        }
    }
}

/// Runs the steps; `terminal` stores the sequence two below the terminal value before A's
/// invalidation, which makes that commit the shard's last.
fn run(terminal: bool) -> Result<Seen, String> {
    let limits = [SHARD_LIMIT];
    let config = index_config(&limits, (1, 1), 1);
    let mut store = storage(SLOTS, &config);
    install_seam(&mut store, one_chain);
    let published = [A, B, C].map(|byte| {
        completed(&store, key(byte))
            .publish(TRIES, &mut budget())
            .map_err(|(_, error)| error)
    });
    let [Ok(a), Ok(b), Ok(c)] = published else {
        return Err(format!(
            "premise: the three publications succeed, got {published:?}"
        ));
    };
    if terminal {
        let Some(index) = store.index.as_ref() else {
            return Err("premise: the storage holds an index".into());
        };
        let Some(shard) = index.image.shard(ShardIndex(0)) else {
            return Err("premise: the index holds shard 0".into());
        };
        // SAFETY: the index mapping is live for as long as `store` is.
        let control = unsafe { shard.control(&index.mapping) };
        // The next commit would land on the reserved value.
        control.sequence.store(TERMINAL - 2, Ordering::SeqCst);
    }
    let first = store
        .invalidate(&key(A), TRIES, &mut budget())
        .map(|ack| (ack.sequence, ack.removed.map(|(id, _)| id)));
    let start = counts(&store);
    match first {
        Ok((sequence, Some(removed))) if removed == a && (sequence == TERMINAL) == terminal => {}
        other => {
            return Err(format!(
                "premise: the invalidation of A removes A's identity, at the terminal value exactly in the terminal run ({terminal}), got {other:?}"
            ));
        }
    }
    if start.terminal != terminal || start.visible != 2 {
        return Err(format!(
            "premise: the shard maps B and C and reports terminal = {terminal} before step 1, got {start:?}"
        ));
    }

    let present = replace(&store, B)?;
    let after_present = counts(&store);
    let absent = replace(&store, D)?;
    let after_absent = counts(&store);

    // The exact removal names the identity B's mapping holds: the first one unless step 1 replaced it.
    let held = present.as_ref().map_or(b, |(id, _)| *id);
    let removal = store.remove(&key(B), held, TRIES, &mut budget());
    let after_removal = counts(&store);
    let invalidation = store
        .invalidate(&key(C), TRIES, &mut budget())
        .map(|ack| (ack.sequence, ack.removed.map(|(id, _)| id)));
    let end = counts(&store);
    Ok(Seen {
        b,
        c,
        start,
        present,
        after_present,
        absent,
        after_absent,
        removal,
        removal_names_first: held == b,
        after_removal,
        invalidation,
        end,
    })
}

/// In a terminal shard a replacement of a present key and one of an absent key are
/// refused `IndexFull` and change nothing, while an exact removal and an invalidation there
/// still end their mappings under the terminal value.
#[test]
fn a_terminal_shard_refuses_both_replacements_and_still_ends_both_mappings() {
    let seen = run(true);
    let Ok(seen) = seen else {
        panic!("the run did not form: {seen:?}");
    };
    assert_eq!(
        (seen.present, seen.absent),
        (Err(PublishError::IndexFull), Err(PublishError::IndexFull)),
        "a replacement keeps refusing in a terminal shard, for a present key and for an absent one"
    );
    assert_eq!(
        (seen.after_present, seen.after_absent),
        (seen.start, seen.start),
        "a refused replacement leaves the shard's counts and its sequence as they were"
    );
    assert_eq!(
        (seen.removal, seen.removal_names_first),
        (Ok(RetireOutcome::Recorded), true),
        "removal proceeds in a terminal shard, and B's mapping still held its first identity"
    );
    assert_eq!(
        (
            seen.after_removal.visible,
            seen.after_removal.sequence,
            seen.after_removal.terminal
        ),
        (seen.start.visible - 1, TERMINAL, true),
        "the removal takes one visible key and the sequence stays terminal"
    );
    assert_eq!(
        seen.invalidation,
        Ok((TERMINAL, Some(seen.c))),
        "an invalidation in a terminal shard removes the published object at the terminal value"
    );
    assert_eq!(
        (seen.end.visible, seen.end.sequence, seen.end.terminal),
        (0, TERMINAL, true),
        "the invalidation takes the last visible key and the sequence stays terminal"
    );
}

/// The control: the same steps in a shard that keeps serving. The replacement of B ends B's
/// first mapping, the replacement of D inserts, and both removals succeed below the terminal
/// value.
#[test]
fn the_same_steps_in_a_serving_shard_replace_and_remove() {
    let seen = run(false);
    let Ok(seen) = seen else {
        panic!("the run did not form: {seen:?}");
    };
    let Ok((second, replaced)) = seen.present else {
        panic!("a serving shard replaces a present key, got {seen:?}");
    };
    assert_eq!(
        replaced,
        Some(seen.b),
        "the replacement ends B's first mapping"
    );
    assert_ne!(second, seen.b);
    assert_eq!(
        seen.absent.as_ref().map(|(_, replaced)| *replaced),
        Ok(None),
        "the replacement of an absent key inserts"
    );
    assert_eq!(
        (
            seen.start.visible,
            seen.after_present.visible,
            seen.after_absent.visible,
            seen.after_removal.visible,
            seen.end.visible
        ),
        (2, 2, 3, 2, 1)
    );
    assert_eq!(
        (seen.removal, seen.removal_names_first),
        (Ok(RetireOutcome::Recorded), false)
    );
    let Ok((sequence, removed)) = seen.invalidation else {
        panic!("a serving shard invalidates a published key, got {seen:?}");
    };
    assert_eq!(removed, Some(seen.c));
    assert!(seen.start.sequence < seen.after_present.sequence);
    assert!(seen.after_present.sequence < seen.after_absent.sequence);
    assert!(seen.after_absent.sequence < seen.after_removal.sequence);
    assert!(seen.after_removal.sequence < sequence && sequence < TERMINAL);
    assert_eq!((seen.end.sequence, seen.end.terminal), (sequence, false));
}

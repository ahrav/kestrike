//! An invalidation that finds nothing still commits one sequence step in a serving shard. Two
//! invalidations of a key with no visible object and no fill attempt, beside another key's
//! resident, each acknowledge `removed: None` and advance the shard's sequence by exactly one,
//! and leave the shard's other counts, the retirement era and every slot as they were; a
//! publication of the key then follows both. An exact removal of an identity no pair maps, the
//! resident's slot at a later incarnation, is refused `Absent` and commits no step.

use super::allocation::RetireOutcome;
use super::owner::Storage;
use super::publish_tests::{
    TRIES, budget, candidates, completed, index_config, install_seam, key, one_chain, report,
    storage,
};
use super::remove::RemoveError;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::{AllocationId, InvalidateError, Invalidation, ShardReport};

/// What one committed step adds to a shard's sequence word: the word is odd
/// between a step's two stores and even once it is stable.
const STEP: u64 = 2;
const SLOTS: usize = 16;
/// The key with a resident, and the key with neither a resident nor an attempt.
/// The two share a chain and a tag, so the walk for the absent key meets the
/// resident's pair and tells the two apart by fingerprint.
const RESIDENT: u8 = 0x31;
const ABSENT: u8 = 0x32;

/// One slot as the ledger and the pool hold it: state and incarnation, flags,
/// references and retirement stamp.
type Slot = (Option<(SlotState, u32)>, u64, usize, u64);

/// What a test compares across a call that found nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    shard: ShardReport,
    era: u64,
    slots: Vec<Slot>,
    /// The identities a snapshot of the resident's key offers: every pair of
    /// the chain that carries the key's tag.
    mapped: Vec<AllocationId>,
}

impl State {
    /// This state with the sequence word `steps` committed steps later and
    /// nothing else changed.
    fn after_steps(&self, steps: u64) -> Self {
        let mut later = self.clone();
        later.shard.sequence += steps * STEP;
        later
    }
}

fn state(storage: &Storage<TestPlatform>) -> State {
    let pool = storage.live_pool();
    State {
        shard: report(storage, 0),
        era: storage.era_report().map_or(u64::MAX, |eras| eras.era),
        slots: (0..SLOTS)
            .map(|slot| {
                (
                    storage.slot_state(SlotIndex(slot)),
                    pool.map_or(u64::MAX, |pool| pool.flags(slot)),
                    pool.map_or(usize::MAX, |pool| pool.refs(slot)),
                    pool.map_or(u64::MAX, |pool| pool.retire_era(slot)),
                )
            })
            .collect(),
        mapped: candidates(storage, &key(RESIDENT)),
    }
}

/// One serving shard whose single chain holds the resident of key `RESIDENT`
/// and nothing of key `ABSENT`, with the resident's identity.
fn serving() -> (Storage<TestPlatform>, Option<AllocationId>) {
    let limits = [4usize];
    let config = index_config(&limits, (1, 1), 1);
    let mut storage = storage(SLOTS, &config);
    install_seam(&mut storage, one_chain);
    let resident = completed(&storage, key(RESIDENT))
        .publish(TRIES, &mut budget())
        .ok();
    (storage, resident)
}

/// Two invalidations of the absent key and then its publication, with the
/// state before, between and after.
struct Observed {
    resident: Option<AllocationId>,
    before: State,
    first: Result<Invalidation, InvalidateError>,
    between: State,
    second: Result<Invalidation, InvalidateError>,
    after: State,
    published: Option<AllocationId>,
    /// The shard's sequence word once the publication committed.
    publication: u64,
}

fn invalidated_twice() -> Observed {
    let (storage, resident) = serving();
    let before = state(&storage);
    let first = storage.invalidate(&key(ABSENT), TRIES, &mut budget());
    let between = state(&storage);
    let second = storage.invalidate(&key(ABSENT), TRIES, &mut budget());
    let after = state(&storage);
    let published = completed(&storage, key(ABSENT))
        .publish(TRIES, &mut budget())
        .ok();
    let publication = report(&storage, 0).sequence;
    drop(storage);
    Observed {
        resident,
        before,
        first,
        between,
        second,
        after,
        published,
        publication,
    }
}

/// The premises of every test: the shard serves, and its one visible key is
/// the resident's, so the absent key has no visible object. No test begins a
/// fill attempt.
fn assert_premises(resident: Option<AllocationId>, before: &State) {
    let resident = resident.expect("premise: the resident's publication committed");
    assert!(
        !before.shard.terminal && before.shard.sequence.is_multiple_of(STEP),
        "premise: the shard serves at a stable sequence: {:?}",
        before.shard
    );
    assert_eq!(
        (before.shard.visible, before.mapped.as_slice()),
        (1, [resident].as_slice()),
        "premise: the shard's one visible key is the resident's"
    );
}

/// an invalidation of a key with no resident and no fill attempt
/// acknowledges nothing removed and nothing revoked under a sequence exactly
/// one step above the shard's, and the shard's report shows that value.
#[test]
fn an_invalidation_of_an_absent_key_commits_one_sequence_step() {
    let seen = invalidated_twice();
    assert_premises(seen.resident, &seen.before);
    assert_eq!(
        seen.first,
        Ok(Invalidation {
            sequence: seen.before.shard.sequence + STEP,
            removed: None,
            revoked: None,
            recorded: None,
        }),
        "in a serving shard an invalidation commits one sequence step either way; the shard stood at {}",
        seen.before.shard.sequence
    );
    assert_eq!(
        seen.between,
        seen.before.after_steps(1),
        "the report shows the acknowledged value, and `V`, the era and every slot stay"
    );
}

/// The repeat commits a step of its own, and a later publication of the key
/// commits a greater value than both acknowledgements.
#[test]
fn a_repeated_invalidation_commits_again_and_a_later_publication_follows_both() {
    let seen = invalidated_twice();
    assert_premises(seen.resident, &seen.before);
    assert_eq!(
        seen.second,
        Ok(Invalidation {
            sequence: seen.before.shard.sequence + 2 * STEP,
            removed: None,
            revoked: None,
            recorded: None,
        }),
        "the repeated invalidation commits one more sequence step; the shard stood at {}",
        seen.before.shard.sequence
    );
    assert_eq!(
        seen.after,
        seen.before.after_steps(2),
        "the report shows the second acknowledged value, and `V`, the era and every slot stay"
    );
    assert!(
        seen.published.is_some(),
        "premise: the absent key's later publication committed"
    );
    let acknowledged = seen.second.map(|ack| ack.sequence);
    assert!(
        acknowledged.is_ok_and(|sequence| sequence < seen.publication),
        "a publication after the invalidation carries a greater value: {acknowledged:?} then {}",
        seen.publication
    );
}

/// The contrast: an exact removal of an identity no pair maps finds nothing,
/// as the invalidation did, and is no invalidation. It walks the resident's
/// chain under the resident's key for the resident's slot at the next
/// incarnation, is refused `Absent`, and the sequence, `V`, the era and every
/// slot stay where they were.
#[test]
fn an_exact_removal_of_an_unmapped_identity_commits_no_step() {
    let (storage, resident) = serving();
    let before = state(&storage);
    let removed: Option<Result<RetireOutcome, RemoveError>> = resident.map(|resident| {
        let unmapped = AllocationId::new(resident.slot(), resident.incarnation() + 1);
        storage.remove(&key(RESIDENT), unmapped, TRIES, &mut budget())
    });
    let after = state(&storage);
    drop(storage);
    assert_premises(resident, &before);
    assert_eq!(removed, Some(Err(RemoveError::Absent)));
    assert_eq!(after, before, "a refused removal commits no step");
}

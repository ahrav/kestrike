//! A retirement stores its era over the slot record's fingerprint word once the mapping
//! has ended, and the anchor's release reads the era from that word.
//!
//! Every test publishes one object under a key on a storage with no registered reader, and reads the
//! slot record's fingerprint word through `live_pool().records()`. While the object is mapped the word
//! holds the key's hash, which the test takes from `Storage::route`. The test reads the engine's era
//! counter before it ends the mapping: that value is the retirement's era, and the counter is one more
//! afterwards. The word must then hold that era and no longer the hash. At most `ROUNDS` rounds of one
//! certification call and one service call, each with a finite budget, must then release the anchor and
//! return the slot.
//!
//! - `an_eviction_stamps_its_era_over_the_fingerprint`: `Storage::evict_step` ends the mapping.
//! - `a_mapped_object_keeps_the_keys_hash_through_certification_and_service`: the control. Nothing ends
//!   the mapping; after the same rounds the word still holds the hash, the era counter has not moved and
//!   the slot is resident.
//!
//! An invalidation and a replacement stamp the word the same way; `remove_tests::assert_retired` reads it
//! after each.

use super::budget::WorkBudget;
use super::evict::Commit;
use super::evict_tests::{generous, ready};
use super::lookup_tests::{body, key, publish};
use super::owner::Storage;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::{AllocationId, RetireOutcome};
use crate::index::Key;

/// The rule these tests check.
const NOT_STAMPED: &str =
    "the retirement did not store its era over the slot record's fingerprint word";

/// The second half of the rule: service reads the era from the word.
const NOT_RELEASED: &str = "the anchor's release did not find the retirement's era in the \
     fingerprint word: the slot was not returned";

const SLOTS: usize = 4;
const DEADLINE: u64 = u64::MAX;

/// Certification and service rounds a release may take with no reader pinned.
const ROUNDS: usize = 4;

/// The slot record's fingerprint word.
fn word(storage: &Storage<TestPlatform>, id: AllocationId) -> u64 {
    storage.live_pool().unwrap().records()[id.slot_index()].fingerprint()
}

#[unit_fixture]
/// All 64 bits of the key's hash.
fn hash(storage: &Storage<TestPlatform>, key: &Key) -> u64 {
    storage.route(key).unwrap().fingerprint()
}

#[unit_fixture]
fn era(storage: &Storage<TestPlatform>) -> u64 {
    storage.era_report().unwrap().era
}

fn state(storage: &Storage<TestPlatform>, id: AllocationId) -> SlotState {
    storage.slot_state(SlotIndex(id.slot_index())).unwrap().0
}

#[unit_fixture]
fn refs(storage: &Storage<TestPlatform>, id: AllocationId) -> usize {
    storage.live_pool().unwrap().refs(id.slot_index())
}

/// One certification call and one service call, each funded and bounded.
fn round(storage: &Storage<TestPlatform>) {
    let _ = storage.certify(&mut WorkBudget::new(1 << 12)).unwrap();
    storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
}

#[unit_fixture]
/// Publishes key `n` and returns its identity, the key's hash and the era counter, after checking that
/// the word holds the hash while the object is mapped.
fn mapped(storage: &Storage<TestPlatform>, n: u8) -> (AllocationId, u64, u64) {
    let id = publish(storage, key(n), DEADLINE, &body(n));
    let hash = hash(storage, &key(n));
    let stamp = era(storage);
    assert_eq!(
        word(storage, id),
        hash,
        "premise: a mapped object's fingerprint word holds its key's hash"
    );
    assert_ne!(
        hash, stamp,
        "premise: the key's hash differs from the next retirement's era"
    );
    assert_eq!(state(storage, id), SlotState::Resident);
    (id, hash, stamp)
}

#[unit_fixture]
/// What a retirement of `id` at era `stamp` must leave in the word, and what service must then do.
fn assert_stamped_then_released(
    storage: &Storage<TestPlatform>,
    id: AllocationId,
    hash: u64,
    stamp: u64,
) {
    assert_eq!(
        era(storage),
        stamp + 1,
        "premise: the retirement bumped the era counter once"
    );
    assert_eq!(
        state(storage, id),
        SlotState::Retired,
        "premise: the mapping ended and the slot is retired"
    );
    let stamped = word(storage, id);
    assert_ne!(
        stamped, hash,
        "{NOT_STAMPED}: the word still holds the key's hash"
    );
    assert_eq!(stamped, stamp, "{NOT_STAMPED}");
    assert_eq!(
        storage.live_pool().unwrap().retire_era(id.slot_index()),
        stamp,
        "{NOT_STAMPED}: the anchor's release reads another era"
    );

    let mut rounds = 0;
    while rounds < ROUNDS && state(storage, id) != SlotState::Free {
        round(storage);
        rounds += 1;
    }
    assert_eq!(
        (state(storage, id), refs(storage, id)),
        (SlotState::Free, 0),
        "{NOT_RELEASED} within {ROUNDS} rounds"
    );
}

#[test]
fn an_eviction_stamps_its_era_over_the_fingerprint() {
    let storage = ready(SLOTS);
    let (id, hash, stamp) = mapped(&storage, 0x34);
    let report = storage.evict_step(&mut generous(), |_, _| true).unwrap();
    match report.commit {
        Some(Commit::Evicted {
            victim,
            fingerprint,
            retirement,
        }) => assert_eq!(
            (victim, fingerprint, retirement),
            (id, hash, RetireOutcome::Recorded),
            "premise: the eviction ended the object's mapping"
        ),
        other => panic!("premise: the one mapped object is evicted, got {other:?}"),
    }
    assert_stamped_then_released(&storage, id, hash, stamp);
}

#[test]
fn a_mapped_object_keeps_the_keys_hash_through_certification_and_service() {
    let storage = ready(SLOTS);
    let (id, hash, stamp) = mapped(&storage, 0x35);
    for _ in 0..ROUNDS {
        round(&storage);
    }
    assert_eq!(
        (word(&storage, id), era(&storage), state(&storage, id)),
        (hash, stamp, SlotState::Resident),
        "with no retirement the word holds the key's hash and the era counter has not moved"
    );
}

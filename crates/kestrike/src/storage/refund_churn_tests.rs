//! A shard at its entry limit whose keys churn while reservations are refunded refuses no reservation and no
//! insert `IndexFull`.
//!
//! A refund that frees the last held pair of an overflow bucket leaves the bucket linked and empty
//! (`storage/place_claim.rs`). A removal from the bucket that links it pushes it back to the free stack
//! (`storage/remove.rs`), so the buckets a shard holds linked follow the keys that stand in overflow buckets.
//! Were an empty bucket to stay linked until a pair in it is published and removed, every chain whose base
//! bucket was once full at a refund would keep one, the stack would run empty, and a reservation at a full
//! chain would be refused `IndexFull` in a shard that holds fewer keys than its limit.
//!
//! The case builds one shard over the heap platform with the keys' own hashes: 256 base buckets at a load of
//! 1/2, 1,792 entries, an overflow reserve of half the entries' buckets, 64, and a depth of two links. It
//! fills the shard to 64 keys under its entries, as an owner's plan sizes one, and then runs 300 times that
//! many steps from one seed. Nine steps in ten reserve a fill for a resident key and abort it, which the fill
//! service pass refunds, as a replacing publication refunds its pending pair and as an abandoned upload's
//! reservation ends. The tenth removes a resident key and publishes a fresh one. With empty buckets left
//! linked, the same steps link all 64 buckets and refuse reservations.

use super::admission::Decision;
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::owner::Storage;
use super::publish_tests::{PAGE, TRIES, storage_config, storage_from};
use super::test_platform::TestPlatform;
use super::writable::FillReserveError;
use super::{AllocationId, PublishError};
use crate::index::{IndexConfig, Key, Ratio, ShardIndex, ShardLimits};

const SHARD: ShardIndex = ShardIndex(0);

/// The shard's limit `N`: 256 base buckets of 14 pairs at a load of 1/2.
const ENTRIES: usize = 1792;

/// The keys the shard rests: the entries less the 64 an owner's plan keeps free for reservations.
const KEYS: usize = ENTRIES - 64;

/// The steps behind the fill, in multiples of the keys.
const ROUNDS: usize = 300;

/// Of 1,000 steps, the ones that reserve a fill for a resident key and abort it.
const REFUNDS: u64 = 900;

fn budget() -> WorkBudget {
    WorkBudget::new(1 << 16)
}

/// SplitMix64 (Steele, Lea and Flood, *Fast Splittable Pseudorandom Number Generators*, 2014).
struct Sequence(u64);

impl Sequence {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        ((u128::from(self.next()) * bound as u128) >> 64) as usize
    }
}

/// Key `serial`: 32 bytes of the sequence seeded by it.
fn key(serial: u64) -> Key {
    let mut words = Sequence(serial);
    let mut key = [0u8; 32];
    for chunk in key.chunks_mut(8) {
        chunk.copy_from_slice(&words.next().to_le_bytes());
    }
    key
}

/// Refunds each departed fill and returns each retired slot.
fn settle(storage: &Storage<TestPlatform>) {
    storage.service_fills(SHARD, TRIES, &mut budget()).unwrap();
    for _ in 0..2 {
        let _ = storage.certify(&mut budget()).unwrap();
        storage.service(&mut budget()).unwrap();
    }
}

/// Publishes a fresh object of `key`; a refusal hands its block back.
fn insert(storage: &Storage<TestPlatform>, key: Key) -> Result<AllocationId, PublishError> {
    let mut allocation = storage.reserve(Some(4), Some(20), &mut budget()).unwrap();
    allocation.mark_written();
    let completed = allocation
        .complete(key, u64::MAX, &mut budget())
        .ok()
        .unwrap();
    completed
        .publish(TRIES, &mut budget())
        .map_err(|(owner, error)| {
            storage
                .return_allocation(owner.release(), &mut budget())
                .unwrap();
            error
        })
}

/// Reserves a fill for `key` and aborts it; the reservation's refusal, when it has one.
fn reserve_and_abort(storage: &Storage<TestPlatform>, key: &Key) -> Option<FillReserveError> {
    let attempt = storage
        .begin_fill(key, crate::storage::CacheVersion(0), TRIES, &mut budget())
        .unwrap();
    let Decision::Admit(admitted) = storage.decide_admission(Some(4), Some(20)) else {
        panic!("the fixture admits its object");
    };
    let refusal = attempt
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
        .map(super::writable::WritableFill::abort)
        .err();
    settle(storage);
    refusal
}

#[test]
fn refunded_reservations_leave_a_churning_shard_its_overflow_buckets() {
    let (limits, fills) = ([ENTRIES], [16]);
    let ratio = |numerator, denominator| Ratio {
        numerator,
        denominator,
    };
    let index = IndexConfig {
        shards: ShardLimits::Explicit(&limits),
        load: ratio(1, 2),
        overflow: ratio(1, 2),
        depth: 2,
        batch_max: 4,
        fills: &fills,
    };
    let config = StorageConfig {
        lease_limit: 16,
        object_rights: 8,
        ..storage_config(ENTRIES + 64)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    let reserve = storage.index.as_ref().unwrap().geometry.shards()[0].overflow;
    assert_eq!(reserve, 64);

    let mut steps = Sequence(1);
    let mut serial = 0;
    let mut fresh = || {
        serial += 1;
        key(serial)
    };
    let mut resident: Vec<(Key, AllocationId)> = Vec::with_capacity(KEYS);
    while resident.len() < KEYS {
        let key = fresh();
        resident.push((
            key,
            insert(&storage, key).expect("the fill finds each key a pair"),
        ));
    }
    let mut linked_most = 0;
    for step in 0..ROUNDS * KEYS {
        let at = steps.below(KEYS);
        if steps.next() % 1000 < REFUNDS {
            let refusal = reserve_and_abort(&storage, &resident[at].0);
            assert_eq!(
                refusal, None,
                "step {step}: a reservation for a resident key"
            );
        } else {
            let (old, id) = resident[at];
            storage.remove(&old, id, TRIES, &mut budget()).unwrap();
            settle(&storage);
            let key = fresh();
            let id = insert(&storage, key);
            assert!(
                id.is_ok(),
                "step {step}: an insert behind a removal: {id:?}"
            );
            resident[at] = (key, id.unwrap());
        }
        let report = storage.shard_report(SHARD).unwrap();
        assert_eq!(report.visible, KEYS);
        linked_most = linked_most.max(reserve - report.free_overflow);
    }
    assert!(
        linked_most < reserve,
        "the shard linked {linked_most} of its {reserve} overflow buckets"
    );
    // The identities are plain values; the storage's own drop ends its objects.
    drop(resident);
}

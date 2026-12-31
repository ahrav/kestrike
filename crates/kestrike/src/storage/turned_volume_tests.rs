//! Maintenance calls during reservation retries are additional to the two calls after each fill attempt.

use super::*;
use crate::index::{IndexConfig, Key, KeyHasher};
use crate::storage::VolumeWatermarks;

const CAP: usize = 253_888;
const SIZES: [usize; 4] = [8_076, 8_192, 15_743, 241_059];
const UNITS: usize = 400_000;
const HOLD: u32 = 600;
const PAIR: u64 = 0x0123_4567_89AB_CDEF;
const TURNS: u64 = 1_200_000;
const BEHIND: u64 = 8_000;

fn turned_pool() -> Storage<TestPlatform> {
    let slots = UNITS / 2 + 64;
    let mut volume = crate::storage::test_volume(UNITS * IO_UNIT, slots);
    volume.alloc_search_words = crate::storage::work_bound(UNITS as u64, slots, 63);
    let mut config = StorageConfig {
        engine_budget: 8 << 30,
        body_cap: CAP,
        metadata_cap: Some(64),
        volume,
        ..storage_config(slots)
    };
    let retired = 8 * largest_charge(&config) + 1;
    config.volume.maintenance = Some(VolumeWatermarks {
        min_free_slots: 64,
        ..floor_marks(&config, 4, retired)
    });
    let (limits, records) = ([slots], [4]);
    let index = IndexConfig {
        fills: &records,
        ..index_config(&limits, (1, 1), 2)
    };
    let mut storage = storage_from_configs(&config, &index);
    storage.install_hasher(KeyHasher::with_key_pair(PAIR, !PAIR));
    storage
}

fn turned_key(index: u64) -> Key {
    let mut key = [0xA5; 32];
    key[..8].copy_from_slice(&index.to_le_bytes());
    key
}

fn funded(storage: &Storage<TestPlatform>) -> WorkBudget {
    WorkBudget::new(storage.reserve_minimum().max(1 << 16))
}

fn served(storage: &Storage<TestPlatform>, calls: u32) {
    let least = storage.maintain_minimum();
    for _ in 0..calls {
        let maintained = storage.maintain(&mut WorkBudget::new(least));
        assert!(matches!(
            maintained,
            Ok(crate::storage::Maintained::Open(_))
        ));
    }
}

/// Returns false when `HOLD` maintenance calls leave the reservation of `bytes` refused.
fn filled(storage: &Storage<TestPlatform>, index: u64, bytes: usize) -> bool {
    let refused = |reserved: &Result<_, ReserveError>| {
        matches!(
            reserved,
            Err(ReserveError::PayloadFull
                | ReserveError::CleanReserve
                | ReserveError::RetiredPressure
                | ReserveError::ObjectSlotsFull)
        )
    };
    let mut reserved = storage.reserve(Some(0), Some(bytes), &mut funded(storage));
    let mut calls = 0;
    while calls < HOLD && refused(&reserved) {
        served(storage, 1);
        calls += 1;
        reserved = storage.reserve(Some(0), Some(bytes), &mut funded(storage));
    }
    if refused(&reserved) {
        return false;
    }
    let mut claim = reserved.expect("a reservation of a fill");
    claim.mark_written();
    let Ok(completed) = claim.complete(turned_key(index), u64::MAX, &mut funded(storage)) else {
        panic!("fill {index} completes");
    };
    completed
        .publish(TRIES, &mut funded(storage))
        .expect("a published fill");
    true
}

#[test]
fn a_volume_of_two_unit_residents_turned_to_four_sizes_holds_its_free_units_under_a_thirty_second_of_its_units_and_refuses_no_fill()
 {
    let storage = turned_pool();
    let low = storage.domain_report().unwrap().low_units;
    let mut reader = storage.register().unwrap();
    let laid = (UNITS / 2) as u64 + 4_000;
    for index in 0..laid {
        assert!(filled(&storage, index, SIZES[0]), "resident {index}");
        if index % 3 == 2 {
            let read = reader.lookup(&turned_key(index - 2), RETRIES, &mut funded(&storage));
            assert!(read.is_ok(), "resident {} is read", index - 2);
        }
        served(&storage, 2);
    }
    let (mut most, mut behind) = (0_u64, 0_u64);
    let mut refused = [0_u64; 4];
    for turn in 0..TURNS {
        let size = (turn % 4) as usize;
        refused[size] += u64::from(!filled(&storage, laid + turn, SIZES[size]));
        served(&storage, 2);
        let domain = storage.domain_report().unwrap();
        most = most.max(domain.free_units);
        behind += u64::from(domain.members as u64 * domain.charge_units <= 8 * domain.used_units);
        if behind == BEHIND {
            break;
        }
    }
    assert_eq!(
        behind, BEHIND,
        "fills behind which the mean resident is an eighth of the charge or more"
    );
    assert!(
        most <= UNITS as u64 / 32 && refused == [0; 4],
        "free units reach {most} on a volume of {UNITS} units, over a low-unit mark of {low}; fills refused behind {HOLD} \
         calls, by size: {refused:?}"
    );
}

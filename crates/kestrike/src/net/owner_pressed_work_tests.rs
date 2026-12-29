//! The work of a maintenance call behind a pressed reading.
//!
//! The maintenance stage funds a call with `maintain_work` steps, and with `PRESSED_WORK` times as many behind a
//! call whose report read the storage's headroom pressed. The storage of these tests keeps [`FLOOR`] of its
//! [`SLOTS`] slots free, so a reading is pressed while fewer than half of [`FLOOR`] are free. Every resident was
//! read once, so the eviction hand clears a mark at each resident it passes and selects no victim on its first
//! round: a call spends the steps of the residents its work lets the hand pass.

use super::link::{Faults, network};
use super::owner::{Bundle, Keys, Owner, OwnerConfig};
use super::owner_tests::{Mux, OWNER, PRINCIPALS, entries, key, payload, pool};
use crate::index::ShardIndex;
use crate::storage::owner_fixture::{Device, arena, publish, storage_watched_over};
use crate::storage::{EngineBudget, VolumeWatermarks, WorkBudget};

const SLOTS: usize = 96;
const FLOOR: usize = 48;
/// Microseconds of turn time between two turns, past the maintenance stage's rest.
const TURN_US: u64 = 2_000;
const TURNS: u64 = 24;

/// The storage's least maintenance work, and the steps the maintenance call of each of [`TURNS`] turns spent, for
/// an owner funded with that least over `residents` objects of one unit, each read once.
fn spent(residents: u8) -> (usize, Vec<usize>) {
    let object = payload(900, 31);
    let storage = storage_watched_over(SLOTS, |marks| {
        Some(VolumeWatermarks {
            min_free_slots: FLOOR,
            ..marks
        })
    });
    let buffers = arena(8);
    let receive = pool();
    let mut device = Device::new(&storage, &buffers);
    for n in 0..residents {
        publish(&storage, &mut device, &key(n), 0, &object);
        storage
            .service_fills(ShardIndex(0), 2, &mut WorkBudget::new(1 << 12))
            .expect("the fill table is served");
    }
    {
        let mut reader = storage.register().expect("a registration");
        for n in 0..residents {
            let read = reader.lookup(&key(n), 2, &mut WorkBudget::new(1024));
            assert!(read.is_ok(), "resident {n} is read");
        }
    }
    let domain = storage.domain_report().expect("a watched storage");
    assert_eq!(
        (domain.free_slots, domain.min_free_slots),
        (SLOTS - usize::from(residents), FLOOR),
        "premise: the free slots beside the floor"
    );
    assert!(
        domain.longest_run >= domain.kept_run && 2 * domain.free_units >= domain.low_units,
        "premise: the units press no reading: {domain:?}"
    );
    let Device { volume, .. } = device;
    let cache = storage.issue_cache().expect("the storage's cache");
    let registration = cache.register().expect("a registration");
    let keys = Keys {
        principals: &PRINCIPALS[..1],
        entries: &entries()[..1],
        epoch: 1,
        put: &[],
    };
    let (_, end, _) = network(4, 8384, 1, [Faults::default(); 2]);
    let least = storage.maintain_minimum();
    let config = OwnerConfig {
        maintain_work: least,
        ..OWNER
    };
    let mut owner = Owner::start(
        config,
        Bundle {
            cache,
            registration,
            volume,
        },
        keys,
        Mux::new(vec![end]),
        &receive,
        &mut EngineBudget::new(1 << 26),
    )
    .map_err(|refused| refused.error)
    .expect("a started owner");
    let spent = (0..TURNS)
        .map(|turn| {
            owner.poll(turn * TURN_US);
            owner.maintain_spent().0
        })
        .collect();
    (least, spent)
}

/// Eighty residents leave sixteen free slots, fewer than half of the forty-eight the storage keeps free.
#[test]
fn a_call_behind_a_pressed_reading_is_funded_with_four_times_the_work() {
    let (least, spent) = spent(80);
    assert!(
        spent[0] <= least,
        "the first call follows no reading and is funded with the work of {least} steps: {spent:?}"
    );
    assert!(
        spent.iter().any(|&steps| steps > least),
        "a call behind a pressed reading spends more than the work of {least} steps; the wrong form funds every \
         call with the work: {spent:?}"
    );
    assert!(
        spent.iter().all(|&steps| steps <= 4 * least),
        "no call spends more than four times the work of {least} steps: {spent:?}"
    );
}

/// Sixty-four residents leave thirty-two free slots: fewer than the forty-eight the storage keeps free, so each
/// call has a resident to pass, and no fewer than half of them, so no reading is pressed.
#[test]
fn a_call_behind_a_short_reading_that_is_not_pressed_is_funded_with_the_work() {
    let (least, spent) = spent(64);
    assert!(
        spent.iter().all(|&steps| steps != 0),
        "premise: each turn calls maintenance: {spent:?}"
    );
    assert!(
        spent.iter().all(|&steps| steps <= least),
        "a call behind a reading that is not pressed spends at most the work of {least} steps; the wrong form \
         raises the work behind every short reading: {spent:?}"
    );
}

//! A slot that holds a sequence returns each extent of its held prefix from the end,
//! then its block, then the slot, so a return gives its block back to the arena.
//!
//! The test promises three-extent objects through `Storage::promise`, places every extent through
//! `Builder::place`, and returns each sequence one of the two ways: the owner's `Builder::cancel`,
//! which returns in one gate hold, or service of a dropped builder. It promises more objects, one
//! after another, than the arena's root holds blocks for. A `Reading` taken under the pool gate
//! before the first promise, after the first return and after the last return carries the free set,
//! the raw partition, the slot ledger, the escrow and the block arena's free bytes. The judgment is
//! that each call of `Builder::place` funded for one extent places one, also on a block the arena
//! hands out again, that no promise is refused `Blocks`, that the readings after the first and
//! after the last return equal the reading before the first promise, and that the first return
//! leaves the slot's word `Free`. The single returns, by cancel, by service and interleaved, are
//! the cases of `sequence_tests` and `visit_tests`. The storage is the three-extent fixture of
//! `builder_tests`.

use super::budget::WorkBudget;
use super::builder::Builder;
use super::builder_tests::{THREE, one, promise, storage};
use super::extent::RawPartition;
use super::ledger::SlotPartition;
use super::owner::Storage;
use super::tables::SlotState;
use super::test_platform::TestPlatform;

/// Units of the volume.
const UNITS: usize = 1024;
/// Extents of an object of [`THREE`] bytes.
const EXTENTS: u32 = 3;

/// What the tables say under the pool gate: the free runs, the raw partition, the slot ledger, the
/// escrowed units and the block arena's free bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reading {
    free_runs: Vec<(u64, u64)>,
    raw: RawPartition,
    slots: SlotPartition,
    escrow: u64,
    arena_free: u64,
}

fn read(storage: &Storage<TestPlatform>) -> Reading {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let reading = Reading {
        free_runs: tables.extents().free_set(),
        raw: tables.extents().ledger(),
        slots: tables.state.ledger,
        escrow: live.telemetry().escrow(),
        arena_free: tables.blocks().free_bytes(),
    };
    access.release();
    reading
}

#[unit_fixture]
/// Places every extent of `builder`, each call funded for one extent, and judges that each call
/// places one: the builder is complete at the last call and at no earlier one.
fn place_each(builder: &mut Builder<'_, TestPlatform>, cycle: u64) {
    for step in 0..EXTENTS {
        assert_eq!(
            builder.place(&mut one(builder)).unwrap(),
            step + 1 == EXTENTS,
            "cycle {cycle}: one extent per placement"
        );
    }
}

/// The arena outlasts its own capacity in promises: more three-extent objects than the root holds
/// blocks for are promised, placed and returned one after another, alternately by cancel and by
/// service, and no promise is refused `Blocks`, because each return gave its block back. Every
/// placement funded for one extent places one, so a placement that stalls on a block handed out
/// again fails its cycle.
#[test]
fn more_promises_than_the_arena_holds_blocks_for_are_admitted_one_after_another() {
    let storage = storage(UNITS);
    let before = read(&storage);
    let mut builder = promise(&storage, THREE).expect("premise: the promise is admitted");
    place_each(&mut builder, 0);
    let block_bytes = before.arena_free - read(&storage).arena_free;
    assert!(
        block_bytes > 0,
        "premise: the promise takes a block from the arena"
    );
    let slot = builder.id().slot();
    assert!(builder.cancel());
    assert_eq!(
        read(&storage),
        before,
        "the first cycle: the tables are as before the promise"
    );
    assert_eq!(
        storage.slot_state(slot).map(|(state, _)| state),
        Some(SlotState::Free),
        "the first cycle: the slot is free"
    );
    let capacity = before.arena_free / block_bytes;
    for cycle in 1..capacity + 8 {
        let mut builder = match promise(&storage, THREE) {
            Ok(builder) => builder,
            Err(refusal) => panic!("cycle {cycle} of {capacity} blocks is refused {refusal:?}"),
        };
        place_each(&mut builder, cycle);
        if cycle % 2 == 0 {
            assert!(builder.cancel(), "cycle {cycle}");
        } else {
            drop(builder);
            for _ in 0..EXTENTS {
                storage
                    .service(&mut WorkBudget::new(storage.service_minimum()))
                    .unwrap();
            }
        }
    }
    assert_eq!(
        read(&storage),
        before,
        "every cycle left the tables as it found them"
    );
}

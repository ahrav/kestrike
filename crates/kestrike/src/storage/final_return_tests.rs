//! A slot that holds a sequence returns each extent of its held prefix from the end,
//! then its block, then the slot, so a return gives its block back to the arena.
//!
//! The test promises three-extent objects through `Storage::promise`, places every extent through
//! `Builder::place`, and returns each sequence one of the two ways: the owner's `Builder::cancel`,
//! which returns in one gate hold, or service of a dropped builder. It promises more objects, one
//! after another, than the arena's root holds blocks for. A `Reading` taken under the pool gate
//! before the first promise and after the last return carries the free set, the raw partition, the
//! slot ledger, the escrow and the block arena's free bytes; the judgment is that no promise is
//! refused `Blocks` and that the reading after the last return equals the reading before the first
//! promise. The single returns, by cancel, by service and interleaved, are the cases of
//! `sequence_tests` and `visit_tests`.

use super::blocks::Block;
use super::budget::WorkBudget;
use super::builder::{Builder, PromiseError};
use super::config::StorageConfig;
use super::extent::{ExtentLocator, RawPartition};
use super::geometry::EXTENT_PAYLOAD;
use super::layout::IO_UNIT;
use super::ledger::SlotPartition;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::tables::SlotState;
use super::test_platform::TestPlatform;

/// Units of the volume.
const UNITS: usize = 1024;
const SLOTS: usize = 6;
/// The body of a three-extent object, the largest the storage admits.
const THREE: usize = 2 * EXTENT_PAYLOAD as usize + 1000;
/// Extents of an object of [`THREE`] bytes.
const EXTENTS: u32 = 3;

/// A storage of [`UNITS`] units and [`SLOTS`] slots with one arena root, whose largest object has
/// three extents.
fn storage() -> Storage<TestPlatform> {
    let mut volume = crate::storage::test_volume(UNITS * IO_UNIT, SLOTS);
    volume.alloc_search_words = crate::storage::work_bound(UNITS as u64, SLOTS, 64);
    volume.block_roots = 1;
    let config = StorageConfig {
        page_size: 4096,
        engine_budget: 1 << 26,
        body_cap: THREE,
        metadata_cap: Some(0),
        lease_limit: 16,
        object_rights: 8,
        reader_limit: 2,
        volume,
    };
    Storage::initialize(
        &config.validate().unwrap(),
        &PlacementConfig { control_home: 0 },
        TestPlatform::heap(4096),
    )
    .unwrap()
}

fn budget() -> WorkBudget {
    WorkBudget::new(1 << 20)
}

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

/// One sequence as the test built it: its owner's slot and incarnation, its block, and the first
/// unit and the units of each placed extent in placement order.
#[derive(Debug, Clone)]
struct Sequence {
    slot: usize,
    incarnation: u32,
    block: Block,
    extents: Vec<(u64, u64)>,
}

/// The first unit and the units of each locator in the held prefix the arena lists in `block` for
/// the owner at `slot` under `incarnation`, or `None` when the arena refuses the block to that
/// owner, as it does once the block is free.
fn prefix(storage: &Storage<TestPlatform>, sequence: &Sequence) -> Option<Vec<(u64, u64)>> {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let owner = super::allocation::AllocationId::new(
        super::tables::SlotIndex(sequence.slot),
        sequence.incarnation,
    );
    let listed = tables
        .blocks()
        .prefix(sequence.block, owner, EXTENTS)
        .ok()
        .map(|bits| {
            bits.iter()
                .map(|&bits| {
                    let locator = ExtentLocator::from_bits(bits);
                    (locator.start_unit(), u64::from(locator.len_units()))
                })
                .collect()
        });
    access.release();
    listed
}

/// The state and incarnation in the word of `slot`.
fn slot_word(storage: &Storage<TestPlatform>, slot: usize) -> (SlotState, u32) {
    let live = storage.live_pool().unwrap();
    let access = live.lock().unwrap();
    let word = live.gate_state(slot);
    access.release();
    word
}

/// Promises an object of three extents.
fn promise(storage: &Storage<TestPlatform>) -> Result<Builder<'_, TestPlatform>, PromiseError> {
    storage.promise(Some(0), Some(THREE), &mut budget())
}

/// Places one extent of `builder` and returns whether the builder is complete.
fn place_one(builder: &mut Builder<'_, TestPlatform>) -> bool {
    let mut one = WorkBudget::new(builder.place_steps());
    builder.place(&mut one).unwrap()
}

/// The sequence `builder` owns, read from the arena.
fn sequence_of(storage: &Storage<TestPlatform>, builder: &Builder<'_, TestPlatform>) -> Sequence {
    let mut sequence = Sequence {
        slot: builder.id().slot_index(),
        incarnation: builder.id().incarnation(),
        block: builder.block(),
        extents: Vec::new(),
    };
    sequence.extents = prefix(storage, &sequence).expect("premise: the builder owns its block");
    sequence
}

/// Promises a three-extent object and places every extent, one per placement.
fn placed(storage: &Storage<TestPlatform>) -> (Builder<'_, TestPlatform>, Sequence) {
    let mut builder = promise(storage).expect("premise: the promise is admitted");
    assert_eq!(
        builder.extents(),
        EXTENTS,
        "premise: the object has three extents"
    );
    for index in 0..EXTENTS {
        assert_eq!(
            place_one(&mut builder),
            index + 1 == EXTENTS,
            "premise: one extent per placement"
        );
    }
    let sequence = sequence_of(storage, &builder);
    assert_eq!(
        sequence.extents.len(),
        EXTENTS as usize,
        "premise: the block lists every placed extent"
    );
    (builder, sequence)
}

/// Whether every unit of `extent` lies in one run of `free_runs`.
fn is_free(free_runs: &[(u64, u64)], extent: (u64, u64)) -> bool {
    free_runs
        .iter()
        .any(|&(start, len)| start <= extent.0 && extent.0 + extent.1 <= start + len)
}

/// The judgment after a complete return of `sequence`: the block is back in the arena,
/// every extent's units are free, the raw partition, the slot ledger, the escrow and the free set
/// equal their values before the promise, and the slot is free.
fn judge_returned(
    storage: &Storage<TestPlatform>,
    before: &Reading,
    sequence: &Sequence,
    case: &str,
) {
    let after = read(storage);
    assert_eq!(
        after.arena_free, before.arena_free,
        "{case}: the return frees the sequence's block: the arena's free bytes are back at their value before the promise"
    );
    assert_eq!(
        prefix(storage, sequence),
        None,
        "{case}: the arena no longer lists the block for the returned incarnation"
    );
    for &extent in &sequence.extents {
        assert!(
            is_free(&after.free_runs, extent),
            "{case}: every unit of the returned extent {extent:?} is free: {after:?}"
        );
    }
    assert_eq!(
        after.raw, before.raw,
        "{case}: the raw partition is as before the promise"
    );
    assert_eq!(
        after.slots, before.slots,
        "{case}: the slot ledger is as before the promise"
    );
    assert_eq!(
        &after, before,
        "{case}: the tables are as before the promise"
    );
    assert_eq!(
        slot_word(storage, sequence.slot).0,
        SlotState::Free,
        "{case}: the slot is free"
    );
}

/// The arena outlasts its own capacity in promises: more three-extent objects than the root holds
/// blocks for are promised, placed and returned one after another, alternately by cancel and by
/// service, and no promise is refused `Blocks`, because each return gave its block back.
#[test]
fn more_promises_than_the_arena_holds_blocks_for_are_admitted_one_after_another() {
    let storage = storage();
    let before = read(&storage);
    let (builder, sequence) = placed(&storage);
    let block_bytes = before.arena_free - read(&storage).arena_free;
    assert!(
        block_bytes > 0,
        "premise: the promise takes a block from the arena"
    );
    assert!(builder.cancel());
    judge_returned(&storage, &before, &sequence, "the first cycle");
    let capacity = before.arena_free / block_bytes;
    for cycle in 1..capacity + 8 {
        let mut builder = match promise(&storage) {
            Ok(builder) => builder,
            Err(refusal) => panic!(
                "cycle {cycle} of {capacity} blocks is refused {refusal:?}: an earlier return kept its block"
            ),
        };
        while !place_one(&mut builder) {}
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

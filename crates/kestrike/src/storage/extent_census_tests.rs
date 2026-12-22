//! The census of the live extents, over direct extents and the extents of a sequence.
//!
//! The churn's census (`storage/churn_tests.rs`) checks that "each extent has its charged length,
//! lies inside the volume and overlaps no other", and reads direct extents only. This module
//! states the same census over every live extent, the extents of a sequence that
//! `Builder::place` placed from one run reservation included.
//!
//! The census, `census`: under the pool gate it reads every slot that is not free, its direct
//! locator or every locator of its sequence block's held prefix, and the allocator's free runs and
//! free units. `judge`, which holds no storage, then checks:
//!   1. each slot that is not free holds extents of the lengths the test expects for the object in
//!      that slot, which the test names by the slot of the object's own handle. The test takes the
//!      lengths from the record geometry (`extent_layout(..).record_units()`), and for the
//!      builder's object also states them as numbers: 63, 63 and 1 units;
//!   2. every extent ends at or before the volume's last unit;
//!   3. no unit is held by two live extents, from a bitmap of the volume that `judge` fills;
//!   4. no free run covers a held unit;
//!   5. the free runs sum to the free units, and the held units are the volume's units less the
//!      free units.
//!
//! - `a_planted_fault_of_each_kind_fails_the_census`: `judge` alone, over hand-written extents. A
//!   clean set passes; a wrong length, two objects' extents under each other's slots, an extent
//!   past the volume, two full extents one unit apart, a free run over a held unit and a unit
//!   neither held nor free each fail with their own check. One free run covers a held unit while
//!   the units still sum to the volume, so only the fourth check can refuse it, and one free run
//!   ends past the volume, which `judge` refuses before it reads the run's units.
//! - `every_live_extent_keeps_its_charge_its_volume_and_its_own_units`: a storage of 1024 units
//!   whose largest object has three extents. The census runs on the empty volume, after two direct
//!   claims, after a promise, after one funded `place` that places all three extents (two full
//!   extents from one run reservation, and the last), after the removal of a direct object, after
//!   a second builder's one-extent placement and its completion, after the return of the first
//!   sequence, and after everything returned.
//! - `a_published_sequence_keeps_the_census_and_reads_back_its_bytes`: the indexed storage of
//!   `sequence_write_tests`, 768 units. A three-extent fill is reserved through the writable path
//!   (a promise and its placement in one budget), streamed, published and read back by its lease
//!   with its exact bytes; the census runs after the reservation, after the publication and after
//!   the lease ended.
//!
//! Each script returns its verdict as a value. Its builders, reservations, fill and lease are held
//! without their destructors until the script ends them itself, so a script that stops at a failed
//! census leaves them alone, and the test then lets the storage go without its destructor and
//! asserts: a failure ends in the test's own result line.

use std::mem::ManuallyDrop;

use super::attempt::CacheVersion;
use super::budget::WorkBudget;
use super::builder::Builder;
use super::config::StorageConfig;
use super::extent::ExtentLocator;
use super::geometry::EXTENT_PAYLOAD;
use super::held::Held;
use super::layout::IO_UNIT;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::TRIES;
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, arena_with, read_back};
use super::{ExtentReservation, ReadStatus};

/// The body of a three-extent object, the largest the builder's storage admits.
const THREE: usize = 2 * EXTENT_PAYLOAD as usize + 1000;
/// The units of the builder's storage.
const UNITS: usize = 1024;
const SLOTS: usize = 6;
/// The units of the indexed storage of `sequence_write_tests`.
const INDEXED_UNITS: usize = 768;
/// The metadata bytes of a fill of `sequence_write_tests`.
const METADATA: usize = 24;

/// One live extent as the census reads it: the slot that holds it, its first unit and its units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Extent {
    slot: usize,
    start: u64,
    len: u64,
}

/// What one census reads under the gate.
#[derive(Debug, Default)]
struct Reading {
    /// The extents of every slot that is not free, in slot order and, within a slot, in the
    /// order of its sequence.
    extents: Vec<Extent>,
    /// The slots that are not free.
    slots: Vec<usize>,
    /// The allocator's free runs as `(first unit, units)`.
    free_runs: Vec<(u64, u64)>,
    /// The free units of the raw-byte ledger.
    free_units: u64,
}

#[unit_fixture]
/// The first breach of the census in `reading`, for a volume of `units` units whose live objects
/// charge the extent lengths of `expected`: each object's slot beside the list of its lengths.
fn judge(reading: &Reading, units: u64, expected: &[(usize, Vec<u64>)]) -> Result<(), String> {
    // 1. Each extent has its charged length: every slot holds the lengths of its own object.
    let mut read: Vec<(usize, Vec<u64>)> = reading
        .slots
        .iter()
        .map(|&slot| {
            let held = reading.extents.iter().filter(|extent| extent.slot == slot);
            (slot, held.map(|extent| extent.len).collect())
        })
        .collect();
    let mut charged = expected.to_vec();
    read.sort();
    charged.sort();
    if read != charged {
        return Err(format!(
            "charge: the slots hold extents of {read:?} units, and their objects' geometry charges {charged:?}"
        ));
    }
    // 2. Each extent lies inside the volume.
    for extent in &reading.extents {
        if extent.start + extent.len > units {
            return Err(format!(
                "inside: {extent:?} ends past the volume's {units} units"
            ));
        }
    }
    // 3. No two live extents share a unit.
    let mut holder: Vec<Option<Extent>> = vec![None; units as usize];
    for extent in &reading.extents {
        for unit in extent.start..extent.start + extent.len {
            if let Some(other) = holder[unit as usize].replace(*extent) {
                return Err(format!(
                    "disjoint: unit {unit} is held by {other:?} and by {extent:?}"
                ));
            }
        }
    }
    // 4. No free run covers a held unit.
    let mut free = 0;
    for &(start, len) in &reading.free_runs {
        if start + len > units {
            return Err(format!(
                "past: the free run ({start}, {len}) ends past the volume"
            ));
        }
        for unit in start..start + len {
            if let Some(extent) = holder[unit as usize] {
                return Err(format!(
                    "cover: unit {unit} of {extent:?} lies in the free run ({start}, {len})"
                ));
            }
        }
        free += len;
    }
    // 5. The held units and the free units are the volume.
    let held = holder.iter().flatten().count() as u64;
    if free != reading.free_units || held + free != units {
        return Err(format!(
            "ledger: {held} held units, {free} units in free runs and {} free units reported miss the volume's {units} units",
            reading.free_units
        ));
    }
    Ok(())
}

#[unit_fixture]
/// Reads every live extent, the free runs and the free units under the pool gate.
fn reading(storage: &Storage<TestPlatform>) -> Reading {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let mut reading = Reading::default();
    for slot in 0..live.records().len() {
        if matches!(live.gate_state(slot).0, SlotState::Free) {
            continue;
        }
        reading.slots.push(slot);
        let locators: Vec<ExtentLocator> = match tables.held(slot) {
            Held::Direct(locator) => vec![locator],
            Held::Sequence { block, count } => {
                let owner = tables.owner(slot);
                let arena = tables.blocks();
                let prefix = arena.prefix(block, owner, count).unwrap();
                prefix
                    .iter()
                    .map(|&bits| ExtentLocator::from_bits(bits))
                    .collect()
            }
        };
        reading
            .extents
            .extend(locators.iter().map(|locator| Extent {
                slot,
                start: locator.start_unit(),
                len: u64::from(locator.len_units()),
            }));
    }
    reading.free_runs = tables.extents().free_set();
    reading.free_units = tables.free_units();
    reading
}

#[unit_fixture]
/// The census of `storage` after the step `after`.
fn census(
    storage: &Storage<TestPlatform>,
    units: usize,
    expected: &[(usize, Vec<u64>)],
    after: &str,
) -> Result<(), String> {
    judge(&reading(storage), units as u64, expected)
        .map_err(|fault| format!("after {after}: {fault}"))
}

#[unit_fixture]
/// The units the record geometry charges each extent of an object of `metadata` and `body` bytes.
fn charged(storage: &Storage<TestPlatform>, metadata: usize, body: usize) -> Vec<u64> {
    let len = (metadata + body) as u64;
    (0..len.div_ceil(EXTENT_PAYLOAD))
        .map(|index| {
            let coverage = (len - index * EXTENT_PAYLOAD).min(EXTENT_PAYLOAD);
            let layout = storage
                .record
                .extent_layout(metadata as u32, body as u32, coverage);
            layout.record_units()
        })
        .collect()
}

/// A storage of `UNITS` units and one arena root whose largest object has three extents, as
/// `builder_tests` builds its own.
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

/// A direct object of `units` units, held without its destructor.
fn direct(
    storage: &Storage<TestPlatform>,
    units: usize,
) -> Result<ManuallyDrop<ExtentReservation<'_, TestPlatform>>, String> {
    storage
        .reserve(Some(0), Some(units * IO_UNIT - 2048), &mut budget())
        .map(ManuallyDrop::new)
        .map_err(|error| format!("premise: a direct claim of {units} units refused {error:?}"))
}

#[unit_fixture]
/// A promised three-extent object, held without its destructor.
fn promised(
    storage: &Storage<TestPlatform>,
) -> Result<ManuallyDrop<Builder<'_, TestPlatform>>, String> {
    storage
        .promise(Some(0), Some(THREE), &mut budget())
        .map(ManuallyDrop::new)
        .map_err(|error| format!("premise: the promise refused {error:?}"))
}

#[unit_fixture]
/// One funded `place` of `builder`, which must leave `placed` extents placed.
fn place(
    builder: &mut Builder<'_, TestPlatform>,
    budget: &mut WorkBudget,
    placed: u32,
) -> Result<(), String> {
    let complete = builder
        .place(budget)
        .map_err(|error| format!("premise: a placement refused {error:?}"))?;
    if builder.placed() != placed || complete != (placed == builder.extents()) {
        return Err(format!(
            "premise: one funded placement left {} of {} extents placed, expected {placed}",
            builder.placed(),
            builder.extents()
        ));
    }
    Ok(())
}

#[unit_fixture]
/// The builder's script: claims, placements, a removal and returns, with the census after each.
fn builder_script(storage: &Storage<TestPlatform>) -> Result<(), String> {
    let full = charged(storage, 0, THREE);
    if full != [63, 63, 1] {
        return Err(format!(
            "premise: the geometry charges {full:?}, expected 63, 63 and 1 units"
        ));
    }
    census(storage, UNITS, &[], "initialization")?;

    // Each object's expected lengths stand beside the slot of its own handle.
    let small = direct(storage, 5)?;
    let five = (small.id().slot_index(), vec![5]);
    census(
        storage,
        UNITS,
        std::slice::from_ref(&five),
        "the first direct claim",
    )?;
    let large = direct(storage, 7)?;
    let seven = (large.id().slot_index(), vec![7]);
    census(
        storage,
        UNITS,
        &[five.clone(), seven.clone()],
        "the second direct claim",
    )?;

    let mut first = promised(storage)?;
    let first_slot = first.id().slot_index();
    census(
        storage,
        UNITS,
        &[five.clone(), seven.clone(), (first_slot, vec![])],
        "the first promise",
    )?;
    // One funded call: the run reservation takes both full extents, and the last joins it.
    place(&mut first, &mut budget(), 3)?;
    let first_full = (first_slot, full.clone());
    let after = "the placement of three extents in one call";
    census(
        storage,
        UNITS,
        &[five, seven.clone(), first_full.clone()],
        after,
    )?;

    if let Err(retained) = ManuallyDrop::into_inner(small).cancel() {
        return Err(format!(
            "premise: a direct object's removal refused {retained:?}"
        ));
    }
    census(
        storage,
        UNITS,
        &[seven.clone(), first_full.clone()],
        "the removal of a direct object",
    )?;

    let mut second = promised(storage)?;
    let second_slot = second.id().slot_index();
    let mut one = WorkBudget::new(second.place_steps());
    place(&mut second, &mut one, 1)?;
    let after = "a placement of one extent";
    let placed = [seven.clone(), first_full, (second_slot, vec![63])];
    census(storage, UNITS, &placed, after)?;
    // The second call's run reservation takes the one full extent left, and the last joins it.
    place(&mut second, &mut budget(), 3)?;
    let second_full = (second_slot, full.clone());
    let after = "the second builder's completion";
    census(
        storage,
        UNITS,
        &[seven.clone(), (first_slot, full), second_full.clone()],
        after,
    )?;

    if !ManuallyDrop::into_inner(first).cancel() {
        return Err("premise: the first sequence's return parked its slot".into());
    }
    census(
        storage,
        UNITS,
        &[seven, second_full],
        "the return of the first sequence",
    )?;

    if let Err(retained) = ManuallyDrop::into_inner(large).cancel() {
        return Err(format!(
            "premise: a direct object's removal refused {retained:?}"
        ));
    }
    if !ManuallyDrop::into_inner(second).cancel() {
        return Err("premise: the second sequence's return parked its slot".into());
    }
    census(storage, UNITS, &[], "every return")?;
    let runs = reading(storage).free_runs;
    if runs != [(0, UNITS as u64)] {
        return Err(format!("after every return: the free runs are {runs:?}"));
    }
    Ok(())
}

#[unit_fixture]
/// The fill's script on the indexed storage: a three-extent object reserved through the writable
/// path, streamed, published and read back, with the census after the reservation, after the
/// publication and after the lease ended.
fn fill_script<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
) -> Result<(), String> {
    use super::sequence_write_tests::{payload, stream};
    census(storage, INDEXED_UNITS, &[], "initialization")?;
    let payload = payload(3, 0x628);
    let body = payload.len() - METADATA;
    let object = charged(storage, METADATA, body);
    if object.len() != 3 {
        return Err(format!(
            "premise: the fill's geometry charges {object:?}, expected three extents"
        ));
    }
    let key = [7; 32];
    let reserved =
        super::writable_tests::reserve_at(storage, &key, CacheVersion(0), METADATA, body);
    let mut fill = match reserved {
        Ok(fill) => ManuallyDrop::new(fill),
        Err(error) => return Err(format!("premise: the fill's reservation refused {error:?}")),
    };
    let expected = [(fill.id().slot_index(), object)];
    census(storage, INDEXED_UNITS, &expected, "the fill's reservation")?;

    stream(dev, &mut fill, &payload, |_, _, _| {});
    if !fill.is_ready(&dev.volume) {
        return Err("premise: the streamed fill is not ready".into());
    }
    let published = ManuallyDrop::into_inner(fill).publish(
        &mut dev.volume,
        u64::MAX,
        TRIES,
        &mut super::publish_tests::budget(),
    );
    let lease = match published {
        Ok(lease) => ManuallyDrop::new(lease),
        Err(error) => return Err(format!("premise: the publication refused {error:?}")),
    };
    census(storage, INDEXED_UNITS, &expected, "the publication")?;

    let delivered = read_back(&mut dev.volume, &dev.control, &lease);
    if delivered.status != ReadStatus::Complete || delivered.bytes != payload {
        return Err(format!(
            "readback: the published object reads back {} bytes with status {:?}, not its {} bytes",
            delivered.bytes.len(),
            delivered.status,
            payload.len()
        ));
    }
    drop(ManuallyDrop::into_inner(lease));
    census(storage, INDEXED_UNITS, &expected, "the lease's end")
}

#[test]
fn a_planted_fault_of_each_kind_fails_the_census() {
    let extent = |slot, start, len| Extent { slot, start, len };
    let clean = || Reading {
        extents: vec![
            extent(0, 0, 5),
            extent(2, 5, 63),
            extent(2, 68, 63),
            extent(2, 131, 1),
        ],
        slots: vec![0, 2, 3],
        free_runs: vec![(132, 68)],
        free_units: 68,
    };
    let expected = [(0, vec![5]), (2, vec![63, 63, 1]), (3, vec![])];
    let verdict = |change: &dyn Fn(&mut Reading)| {
        let mut reading = clean();
        change(&mut reading);
        let fault = judge(&reading, 200, &expected).err().unwrap_or_default();
        fault.split(':').next().unwrap_or_default().to_owned()
    };
    let verdicts = [
        verdict(&|_| {}),
        verdict(&|reading| reading.extents[3].len = 2),
        // The extents of one run recorded one unit apart.
        verdict(&|reading| reading.extents[2].start = 6),
        verdict(&|reading| reading.free_runs = vec![(131, 69)]),
        // A free run over the last held unit that still sums, with the held units, to the volume.
        verdict(&|reading| reading.free_runs = vec![(131, 68)]),
        verdict(&|reading| reading.free_units = 67),
        verdict(&|reading| reading.free_runs = vec![(133, 67)]),
        verdict(&|reading| {
            reading.free_runs = vec![(133, 67)];
            reading.free_units = 67;
        }),
        // A free run that ends one unit past the volume and covers no held unit.
        verdict(&|reading| reading.free_runs = vec![(133, 68)]),
        // The one-extent object and the three-extent object recorded under each other's slots.
        verdict(&|reading| {
            for extent in &mut reading.extents {
                extent.slot = 2 - extent.slot;
            }
        }),
    ];
    assert_eq!(
        verdicts,
        [
            "", "charge", "disjoint", "cover", "cover", "ledger", "ledger", "ledger", "past",
            "charge"
        ]
    );
    let mut past = clean();
    past.extents[3].start = 200;
    assert_eq!(
        judge(&past, 200, &expected).err().as_deref(),
        Some("inside: Extent { slot: 2, start: 200, len: 1 } ends past the volume's 200 units")
    );
}

#[test]
fn every_live_extent_keeps_its_charge_its_volume_and_its_own_units() {
    let storage = ManuallyDrop::new(storage());
    let verdict = builder_script(&storage);
    if verdict.is_ok() {
        drop(ManuallyDrop::into_inner(storage));
    }
    assert_eq!(verdict, Ok(()));
}

#[test]
fn a_published_sequence_keeps_the_census_and_reads_back_its_bytes() {
    let storage = ManuallyDrop::new(super::sequence_write_tests::storage());
    let buffers = ManuallyDrop::new(arena_with(4, 4));
    let mut dev = ManuallyDrop::new(Device::new(&storage, &buffers));
    let verdict = fill_script(&storage, &mut dev);
    if verdict.is_ok() {
        drop(ManuallyDrop::into_inner(dev));
        drop(ManuallyDrop::into_inner(buffers));
        drop(ManuallyDrop::into_inner(storage));
    }
    assert_eq!(verdict, Ok(()));
}

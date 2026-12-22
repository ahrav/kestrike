//! A return through a slot's record frees exactly the units of the
//! extent the table release read from that record, keeps every other owner
//! and record, and joins the freed units with their free neighbours into one
//! maximal free run.
//!
//! The first test holds four adjoining extents of three, two, one and three
//! units on a ten-unit volume and returns the second, so the unit after the
//! returned extent is another live record's. A successor in another slot and
//! then the same slot's next incarnation take the freed units and return in
//! turn, and the other owners return last. The test keeps its own record
//! of which slot owns which units. After every return it reads, under the
//! pool gate, the free set from the bitmap, the ledger's free bytes and every
//! slot's locator, and requires: the free set is the one before the return
//! with exactly the returned record's units added, as maximal runs; every
//! other live record still names the units the test recorded, none of them
//! free; the ledger's free bytes rose by the extent's bytes; the slot is
//! free. Every claim must receive units that were free and that no live
//! record names.
//!
//! The control returns the same four extents from the highest down, so the
//! unit after each returned extent is already free: the returns on which one
//! freed unit too many would change nothing.
//!
//! A run keeps its storage and its owners out of destructors until its
//! verdict is a value: a refused check or a panic under the pool gate leaves
//! them where they are, and the test then fails with its own result line.

use std::collections::BTreeSet;
use std::mem::ManuallyDrop;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::{ExtentReservation, IO_UNIT, SlotIndex};

const PAGE: usize = 4096;

/// Slots of the pool: four owners and one successor in a slot of its own.
const SLOTS: usize = 5;

/// Units of the volume's payload: the four extents and the one unit of
/// clean reserve every claim leaves free. With that single unit as the only
/// other free run, a successor of two units fits the returned extent alone.
const UNITS: u64 = 10;

/// Body lengths whose records take three, two and one units.
const BODIES: [usize; 3] = [9000, 5000, 100];

/// The four owners' extents in units, in slot and address order.
const HELD: [u64; 4] = [3, 2, 1, 3];

/// A reservation kept out of its destructor, with the test's record of what it owns.
type Claimed<'s> = (ManuallyDrop<ExtentReservation<'s, TestPlatform>>, Owner);

#[unit_fixture]
/// Claims slots 0 to 3 for extents of [`HELD`] units, which must adjoin
/// from unit 0 in that order and leave the last unit free.
fn four<'s>(
    storage: &'s Storage<TestPlatform>,
    live: &mut Vec<Owner>,
) -> Result<Vec<Claimed<'s>>, String> {
    let mut held = Vec::new();
    let mut next = 0;
    for (slot, (body, units)) in [BODIES[0], BODIES[1], BODIES[2], BODIES[0]]
        .into_iter()
        .zip(HELD)
        .enumerate()
    {
        let (reservation, owner) = claim(storage, slot, body, live)?;
        if (owner.start, owner.end) != (next, next + units) {
            return Err(format!(
                "premise: slot {slot} holds {owner:?}, not {units} units from unit {next}"
            ));
        }
        next = owner.end;
        held.push((reservation, owner));
    }
    let seen = view(storage);
    if seen.free != [(next, UNITS - next)] {
        return Err(format!(
            "premise: the four extents leave {:?} free",
            seen.free
        ));
    }
    Ok(held)
}

/// A storage of [`SLOTS`] slots over [`UNITS`] units that admits objects of
/// up to three units.
fn storage() -> Storage<TestPlatform> {
    let config = StorageConfig {
        page_size: PAGE,
        engine_budget: 1 << 24,
        body_cap: 3 * IO_UNIT - 512,
        metadata_cap: Some(16),
        lease_limit: 16,
        object_rights: 8,
        reader_limit: 0,
        volume: crate::storage::test_volume(UNITS as usize * IO_UNIT, SLOTS),
    };
    let placement = PlacementConfig { control_home: 0 };
    Storage::initialize(
        &config.validate().unwrap(),
        &placement,
        TestPlatform::heap(PAGE),
    )
    .unwrap()
}

/// One live owner in the test's own record: its slot and the units
/// `start..end` its claim received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Owner {
    slot: usize,
    start: u64,
    end: u64,
}

/// What the pool shows under its gate.
#[derive(Debug)]
struct View {
    /// The free runs `(start, len)` the bitmap holds, in address order.
    free: Vec<(u64, u64)>,
    /// The ledger's free bytes.
    free_bytes: usize,
    /// Every slot's locator as `start..end`.
    locators: Vec<(u64, u64)>,
    /// The longest free run the allocator's index reports.
    longest: u64,
}

#[unit_fixture]
fn view(storage: &Storage<TestPlatform>) -> View {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let locators = (0..SLOTS)
        .map(|slot| {
            let locator = tables.held_locator(slot);
            let start = locator.start_unit();
            (start, start + u64::from(locator.len_units()))
        })
        .collect();
    let extents = tables.extents();
    let (ledger, free) = (extents.ledger(), extents.free_set());
    let longest = tables.longest_free_run();
    drop(access);
    View {
        free,
        free_bytes: ledger.free,
        locators,
        longest,
    }
}

/// The units of `runs`.
fn units(runs: &[(u64, u64)]) -> BTreeSet<u64> {
    runs.iter()
        .flat_map(|&(start, len)| start..start + len)
        .collect()
}

#[unit_fixture]
/// The maximal runs `(start, len)` of `units`, in address order.
fn runs(units: &BTreeSet<u64>) -> Vec<(u64, u64)> {
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for &unit in units {
        match runs.last_mut() {
            Some((start, len)) if *start + *len == unit => *len += 1,
            _ => runs.push((unit, 1)),
        }
    }
    runs
}

#[unit_fixture]
/// The checks every claim and every return ends with: each live record
/// names the units the test recorded for it and none of them is free, and
/// the index's longest run is the bitmap's.
fn others_kept(seen: &View, live: &[Owner], event: &str) -> Result<(), String> {
    let free = units(&seen.free);
    for owner in live {
        let named = seen.locators[owner.slot];
        if named != (owner.start, owner.end) {
            return Err(format!(
                "after {event} the live record of slot {} names {named:?}, not the units {}..{} its claim received",
                owner.slot, owner.start, owner.end
            ));
        }
        if let Some(unit) = (owner.start..owner.end).find(|unit| free.contains(unit)) {
            return Err(format!(
                "after {event} unit {unit} is free while the live record of slot {} names {}..{}; the free set is {:?}",
                owner.slot, owner.start, owner.end, seen.free
            ));
        }
    }
    let longest = seen.free.iter().map(|&(_, len)| len).max().unwrap_or(0);
    if seen.longest != longest {
        return Err(format!(
            "after {event} the index's longest free run is {}, and the bitmap's is {longest}",
            seen.longest
        ));
    }
    Ok(())
}

#[unit_fixture]
/// Claims `slot` for an object of `body` bytes and adds it to `live`. The
/// claim's units, read from the slot's record under the gate, must have
/// been free, must leave the free set and must be units no live record
/// names.
fn claim<'s>(
    storage: &'s Storage<TestPlatform>,
    slot: usize,
    body: usize,
    live: &mut Vec<Owner>,
) -> Result<Claimed<'s>, String> {
    let before = view(storage);
    storage.live_pool().unwrap().claim_next(slot);
    let reservation = storage
        .reserve(Some(4), Some(body), &mut WorkBudget::new(1 << 10))
        .map_err(|refusal| format!("premise: the claim of slot {slot} was refused: {refusal:?}"))?;
    let reservation = ManuallyDrop::new(reservation);
    if reservation.id().slot_index() != slot {
        return Err(format!("premise: the claim took another slot than {slot}"));
    }
    let after = view(storage);
    let (start, end) = after.locators[slot];
    let owner = Owner { slot, start, end };
    let event = format!("the claim of {start}..{end} by slot {slot}");
    if start >= end || end > UNITS {
        return Err(format!("premise: {event} names no extent of the volume"));
    }
    if let Some(other) = live
        .iter()
        .find(|other| start < other.end && other.start < end)
    {
        return Err(format!(
            "{event} received units the live record of slot {} names ({}..{})",
            other.slot, other.start, other.end
        ));
    }
    let mut expected = units(&before.free);
    let taken = (start..end).all(|unit| expected.remove(&unit));
    if !taken || after.free != runs(&expected) {
        return Err(format!(
            "{event} changed the free set from {:?} to {:?}",
            before.free, after.free
        ));
    }
    let bytes = (end - start) as usize * IO_UNIT;
    if before.free_bytes != after.free_bytes + bytes {
        return Err(format!(
            "{event} moved the ledger's free bytes from {} to {}",
            before.free_bytes, after.free_bytes
        ));
    }
    live.push(owner);
    others_kept(&after, live, &event)?;
    Ok((reservation, owner))
}

#[unit_fixture]
/// Returns `owner`'s extent: its reservation ends with the gate free and
/// one funded service call returns the retired slot. The free set must gain
/// exactly the units the slot's record named, as maximal runs, the ledger's
/// free bytes must rise by their bytes, the slot must be free, and every
/// other live record must be kept.
fn give_back(
    storage: &Storage<TestPlatform>,
    reservation: ManuallyDrop<ExtentReservation<'_, TestPlatform>>,
    owner: Owner,
    live: &mut Vec<Owner>,
) -> Result<(), String> {
    let Owner { slot, start, end } = owner;
    let event = format!("the return of {start}..{end} by slot {slot}");
    let before = view(storage);
    if before.locators[slot] != (start, end) {
        return Err(format!(
            "premise: before {event} the slot's record names {:?}",
            before.locators[slot]
        ));
    }
    live.retain(|other| *other != owner);
    drop(ManuallyDrop::into_inner(reservation));
    let pass = storage
        .service(&mut WorkBudget::new(400))
        .map_err(|error| format!("premise: the service call of {event} was refused: {error:?}"))?;
    if pass.serviced != 1 {
        return Err(format!(
            "premise: the service call of {event} returned {} slots",
            pass.serviced
        ));
    }
    let after = view(storage);
    let mut expected = units(&before.free);
    expected.extend(start..end);
    let expected = runs(&expected);
    if after.free != expected {
        return Err(format!(
            "{event} changed the free set from {:?} to {:?}; exactly the record's units make it {expected:?}",
            before.free, after.free
        ));
    }
    let bytes = (end - start) as usize * IO_UNIT;
    if after.free_bytes != before.free_bytes + bytes {
        return Err(format!(
            "{event} moved the ledger's free bytes from {} to {}, not by {bytes}",
            before.free_bytes, after.free_bytes
        ));
    }
    let state = storage.slot_state(SlotIndex(slot)).map(|(state, _)| state);
    if state != Some(SlotState::Free) {
        return Err(format!("after {event} the slot is {state:?}"));
    }
    others_kept(&after, live, &event)
}

/// Runs `scenario` on a fresh storage that no destructor reaches unless the
/// scenario returned `Ok`, and fails the test with the test's refusal
/// or its panic.
fn judged(scenario: impl FnOnce(&Storage<TestPlatform>) -> Result<(), String>) {
    let storage = ManuallyDrop::new(storage());
    let verdict = catch_unwind(AssertUnwindSafe(|| scenario(&storage)));
    match verdict {
        Ok(Ok(())) => drop(ManuallyDrop::into_inner(storage)),
        Ok(Err(refusal)) => panic!("{refusal}"),
        Err(_) => panic!("the scenario panicked inside the storage; its message is above"),
    }
}

/// Two owners hold the units on both sides of a third, which returns: the
/// free set gains its two units and neither neighbour's. A successor in
/// another slot, then the returned slot's next incarnation, take those
/// units and return them the same way. The first owner then returns beside
/// the free run and joins it, and the last returns make the volume one run.
#[test]
fn a_return_between_two_live_extents_frees_its_record_units_and_no_neighbour_unit() {
    judged(|storage| {
        let mut live = Vec::new();
        let mut held = four(storage, &mut live)?;
        let (middle, middle_at) = held.remove(1);
        let first = middle.id().incarnation();
        give_back(storage, middle, middle_at, &mut live)?;

        let (successor, successor_at) = claim(storage, 4, BODIES[1], &mut live)?;
        if (successor_at.start, successor_at.end) != (middle_at.start, middle_at.end) {
            return Err(format!(
                "premise: the successor in another slot took {successor_at:?}, not the freed units"
            ));
        }
        give_back(storage, successor, successor_at, &mut live)?;

        let (again, again_at) = claim(storage, middle_at.slot, BODIES[1], &mut live)?;
        if again_at != middle_at || again.id().incarnation() == first {
            return Err(format!(
                "premise: the slot's next incarnation took {again_at:?}, not the freed units"
            ));
        }
        give_back(storage, again, again_at, &mut live)?;

        for (reservation, owner) in held {
            give_back(storage, reservation, owner, &mut live)?;
        }
        let end = view(storage);
        if end.free != [(0, UNITS)] || !live.is_empty() {
            return Err(format!(
                "with every extent returned the free set is {:?}",
                end.free
            ));
        }
        Ok(())
    });
}

/// The control: the same checks on returns whose next unit is already free.
/// The four extents return from the highest down, each beside the run the
/// return before it freed, and each return leaves one run to the volume's
/// end.
#[test]
fn a_return_below_free_units_joins_them_into_one_maximal_run() {
    judged(|storage| {
        let mut live = Vec::new();
        let mut held = four(storage, &mut live)?;
        while let Some((reservation, owner)) = held.pop() {
            give_back(storage, reservation, owner, &mut live)?;
            let seen = view(storage);
            if seen.free != [(owner.start, UNITS - owner.start)] {
                return Err(format!(
                    "the return of {owner:?} left the free set {:?}, not one run to the volume's end",
                    seen.free
                ));
            }
        }
        Ok(())
    });
}

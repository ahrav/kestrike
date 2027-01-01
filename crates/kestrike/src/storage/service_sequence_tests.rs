//! A service visit returns at most one extent. For a slot that holds a sequence of two or more
//! held extents it returns the last one, moving its charge to free, and leaves the slot's
//! incarnation, pending membership and block in place for a later visit. The final visit
//! returns the last extent, the block and the slot once.
//!
//! Each test builds an object whose sequence holds three or four extents, ends its owner one of
//! three ways (an abandoned reservation the retired pass visits, a reservation parked under a
//! held gate the park pass visits, and a published object retired past grace), and then runs
//! one service call funded at the call minimum for each visit down to the last. `walk` judges
//! every visit, the one that finds exactly two extents included, against a model the test
//! keeps: the extents it built, in order, and the payload each carries.
//!
//! `walk` decides its verdict into a value. Each test lets the storage go and only then
//! asserts.

use std::sync::atomic::Ordering;

use super::extent::{HeldPhase, RawPartition};
use super::geometry::EXTENT_PAYLOAD;
use super::layout::IO_UNIT;
use super::owner::Storage;
use super::probe::{self, Event};
use super::release::ServiceReport;
use super::sequence_tests::{
    Object, budget, census, published_sequence, sequence, storage, storage_with, whole,
};
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::word;

/// What a visit must leave as it was while the slot still holds an extent, and the ledger the visit moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sighting {
    /// The slot's word: its state, incarnation, flags and count.
    word: u64,
    /// The slot's bit in the retired set and in the parked set.
    retired: bool,
    parked: bool,
    /// Retired slots and unserviced abandonment marks of the volume.
    pending: usize,
    ledger: RawPartition,
}

fn sight(storage: &Storage<TestPlatform>, slot: usize) -> Sighting {
    let live = storage.live_pool().unwrap();
    let bit = |word: u64| word >> (slot % 64) & 1 == 1;
    let parked = bit(live.parked_slots()[slot / 64].load(Ordering::Relaxed));
    let (retired, ledger) = {
        let mut access = live.lock().unwrap();
        let mut tables = access.tables();
        (bit(tables.retired[slot / 64]), tables.extents().ledger())
    };
    Sighting {
        word: live.word(slot),
        retired,
        parked,
        pending: storage.outstanding().pending,
        ledger,
    }
}

/// One service call funded at the call minimum, with its events.
fn visit(storage: &Storage<TestPlatform>) -> Result<(ServiceReport, Vec<Event>), String> {
    let mut minimum = super::budget::WorkBudget::new(storage.service_minimum());
    probe::arm();
    let report = storage.service(&mut minimum);
    probe::disarm();
    let log = probe::events();
    if log.overflowed {
        return Err("premise: the probe log holds one visit's events".into());
    }
    let report = report.map_err(|refusal| format!("premise: a funded call serves: {refusal:?}"))?;
    Ok((report, log.events))
}

fn same<T: PartialEq + std::fmt::Debug>(what: &str, got: T, want: T) -> Result<(), String> {
    if got == want {
        Ok(())
    } else {
        Err(format!("{what}: got {got:?}, expected {want:?}"))
    }
}

/// The ledger `before` with `bytes` of one extent moved to free: `payload` out of `phase`, the rest out of
/// waste.
fn moved(before: RawPartition, phase: HeldPhase, bytes: usize, payload: usize) -> RawPartition {
    let mut after = before;
    after.free += bytes;
    after.waste -= bytes - payload;
    match phase {
        HeldPhase::Reserved => after.reserved -= payload,
        HeldPhase::Resident => after.resident -= payload,
        HeldPhase::Retired => after.retired -= payload,
    }
    after
}

/// Visits `object`'s slot, whose payload sits in `phase`, once for each extent it holds, and judges each
/// visit. A visit that finds two or more extents returns the last one alone and leaves the slot pending; the
/// visit that finds one returns it with the block and the slot. Returns the visits taken.
fn walk(
    storage: &Storage<TestPlatform>,
    mut object: Object,
    phase: HeldPhase,
) -> Result<usize, String> {
    let slot = object.owner.slot_index();
    if object.extents.len() < 3 {
        return Err("premise: the sequence holds at least three extents".into());
    }
    census(storage, &[&object], 0).map_err(|miss| format!("premise: the built object: {miss}"))?;
    for visits in 1..=object.extents.len() {
        let found = object.extents.len();
        let before = sight(storage, slot);
        if !(before.retired || before.parked) || before.pending != 1 {
            return Err(format!(
                "premise: the slot is pending before a visit: {before:?}"
            ));
        }
        let (report, mut events) = visit(storage)?;
        events.retain(|event| !matches!(event, Event::AnchorRelease { .. }));
        // The model's last extent: its index, its charged bytes and the payload it carries. The object's last
        // extent carries what the full ones before it leave of the object's payload.
        let index = found - 1;
        let last = object.extents.pop().expect("a held extent");
        let bytes = last.len_units() as usize * IO_UNIT;
        let payload = if index as u32 + 1 == object.count {
            object.payload - index * EXTENT_PAYLOAD as usize
        } else {
            EXTENT_PAYLOAD as usize
        };
        object.payload -= payload;
        let after = sight(storage, slot);
        let at = format!("the visit that finds {found} extents");
        if found >= 2 {
            same(
                &format!("{at} returns one extent and not the slot (partial, serviced)"),
                (report.partial, report.serviced),
                (1, 0),
            )?;
            same(
                &format!("{at} reclaims the last extent's units"),
                report.reclaimed_bytes,
                bytes,
            )?;
            same(
                &format!("{at} returns the last extent from its phase"),
                events,
                vec![Event::ExtentReturn {
                    slot,
                    incarnation: object.owner.incarnation(),
                    extent: index as u32,
                    phase,
                }],
            )?;
            same(
                &format!(
                    "{at} leaves the word, the pending membership and moves one charge to free"
                ),
                after,
                Sighting {
                    ledger: moved(before.ledger, phase, bytes, payload),
                    ..before
                },
            )?;
            same(
                &format!("{at} leaves the slot's incarnation"),
                word::incarnation(after.word),
                object.owner.incarnation(),
            )?;
            // The slot still names its block for the whole count, and the block lists the extents left.
            census(storage, &[&object], 0)
                .map_err(|miss| format!("{at} leaves the block and the extents before: {miss}"))?;
        } else {
            same(
                &format!("{at} returns the slot (partial, serviced)"),
                (report.partial, report.serviced),
                (0, 1),
            )?;
            same(
                &format!("{at} reclaims the one extent left"),
                report.reclaimed_bytes,
                bytes,
            )?;
            same(
                &format!("{at} returns the slot"),
                events,
                vec![Event::Return { slot }],
            )?;
            same(
                &format!("{at} frees the slot"),
                word::state(after.word),
                SlotState::Free,
            )?;
            same(
                &format!("{at} ends the pending membership (retired, parked, pending)"),
                (after.retired, after.parked, after.pending),
                (false, false, 0),
            )?;
            same(
                &format!("{at} moves the last charge to free"),
                after.ledger,
                moved(before.ledger, phase, bytes, payload),
            )?;
            census(storage, &[], 0).map_err(|miss| format!("{at} leaves no object: {miss}"))?;
            same(
                &format!("{at} leaves every unit, every slot and the arena's root free"),
                whole(storage),
                true,
            )?;
            return Ok(visits);
        }
    }
    Err("the slot outlived one visit for each extent".into())
}

/// A reservation whose sequence holds `count` extents, ended with the gate free, which retires it, or with
/// the gate held, which parks it; then the walk.
fn abandoned(count: u32, parked: bool) -> Result<usize, String> {
    let storage = storage();
    let reservation = storage.reserve(Some(0), Some(100), &mut budget()).unwrap();
    let object = sequence(&storage, &reservation, count);
    let slot = object.owner.slot_index();
    let (state, phase) = if parked {
        let gate = storage.live_pool().unwrap().lock().unwrap();
        drop(reservation);
        drop(gate);
        (SlotState::Filling, HeldPhase::Reserved)
    } else {
        drop(reservation);
        (SlotState::Retired, HeldPhase::Retired)
    };
    let found = word::state(storage.live_pool().unwrap().word(slot));
    if found != state {
        return Err(format!(
            "premise: the ended reservation is {state:?}, found {found:?}"
        ));
    }
    walk(&storage, object, phase)
}

#[test]
fn an_abandoned_sequence_returns_its_last_extent_each_visit_and_the_slot_at_the_last() {
    for count in [3, 4] {
        let verdict = abandoned(count, false);
        assert_eq!(verdict, Ok(count as usize), "a retired sequence of {count}");
    }
}

#[test]
fn a_parked_sequence_returns_its_last_extent_each_visit_and_the_slot_at_the_last() {
    for count in [3, 4] {
        let verdict = abandoned(count, true);
        assert_eq!(verdict, Ok(count as usize), "a parked sequence of {count}");
    }
}

/// A published object of `count` extents, retired with its anchor and a lease's right. Grace certifies the
/// retirement, one visit releases the anchor while the right holds every extent, the lease ends, and the walk
/// starts from a word no later visit has cause to change.
fn retired_past_grace(count: u32) -> Result<usize, String> {
    let storage = storage();
    let mut owner = storage.reserve(Some(0), Some(100), &mut budget()).unwrap();
    owner.mark_written();
    let id = owner.id();
    let completed = owner
        .complete([0x5a; 32], u64::MAX, &mut budget())
        .ok()
        .unwrap();
    let (resident, lease) = completed.handoff(&mut budget()).ok().unwrap();
    let object = published_sequence(&storage, id, count);
    drop(resident);
    if storage.certify(&mut budget()).unwrap().certified.is_none() {
        return Err("premise: grace certifies the retirement".into());
    }
    let (report, events) = visit(&storage)?;
    let released = events
        .iter()
        .any(|event| matches!(event, Event::AnchorRelease { .. }));
    if (report.partial, report.serviced, report.held) != (0, 0, 1) || !released {
        return Err(format!(
            "premise: the lease's right holds every extent while the anchor goes: {report:?} {events:?}"
        ));
    }
    drop(lease);
    walk(&storage, object, HeldPhase::Retired)
}

#[test]
fn a_published_sequence_retired_past_grace_returns_one_extent_per_visit() {
    for count in [3, 4] {
        let verdict = retired_past_grace(count);
        assert_eq!(
            verdict,
            Ok(count as usize),
            "a published sequence of {count}"
        );
    }
}

/// The contrast: the same objects and the same calls with no judgment on the visits between. After one
/// minimum-funded call for each extent the calls have reclaimed every extent once, the slot is free and the
/// volume is whole, however the calls divided the extents among them.
#[test]
fn sibling_a_sequence_served_once_for_each_extent_ends_whole() {
    for (count, parked) in [(3, false), (3, true), (4, false)] {
        let verdict = {
            let storage = storage();
            let reservation = storage.reserve(Some(0), Some(100), &mut budget()).unwrap();
            let object = sequence(&storage, &reservation, count);
            let slot = object.owner.slot_index();
            if parked {
                let gate = storage.live_pool().unwrap().lock().unwrap();
                drop(reservation);
                drop(gate);
            } else {
                drop(reservation);
            }
            let mut reclaimed = 0;
            let mut refusal = None;
            for _ in 0..count {
                match visit(&storage) {
                    Ok((report, _)) => reclaimed += report.reclaimed_bytes,
                    Err(premise) => refusal = Some(premise),
                }
            }
            let units: u32 = object.extents.iter().map(|extent| extent.len_units()).sum();
            let state = word::state(storage.live_pool().unwrap().word(slot));
            (
                refusal,
                reclaimed,
                units as usize * IO_UNIT,
                state,
                whole(&storage),
            )
        };
        let (refusal, reclaimed, held, state, whole) = verdict;
        assert_eq!(refusal, None, "{count} {parked}");
        assert_eq!(
            reclaimed, held,
            "the calls reclaim every extent once: {count} {parked}"
        );
        assert_eq!(state, SlotState::Free, "{count} {parked}");
        assert!(whole, "the volume is whole: {count} {parked}");
    }
}

#[test]
fn a_waiting_sequence_taken_from_the_order_returns_every_extent_and_its_slot() {
    let storage = storage();
    let reservation = storage.reserve(Some(0), Some(100), &mut budget()).unwrap();
    let object = sequence(&storage, &reservation, 3);
    let slot = object.owner.slot_index();
    drop(reservation);
    let live = storage.live_pool().unwrap();
    {
        let mut access = live.lock().unwrap();
        let mut tables = access.tables();
        tables.journal().retire(slot, Some(0), None);
        tables.order(slot);
        access.release();
    }
    let waits = storage.service(&mut budget()).unwrap();
    assert_eq!(
        (waits.visited, waits.partial, waits.awaiting_journal),
        (1, 0, 1),
        "premise: the sequence waits for block 0: {waits:?}"
    );
    live.journal_words().prefix.store(1, Ordering::Release);
    storage.returns.certain.store(1, Ordering::Release);
    let (mut partial, mut serviced) = (0, 0);
    for _ in 0..3 {
        let report = storage.service(&mut budget()).unwrap();
        partial += report.partial;
        serviced += report.serviced;
    }
    assert_eq!((partial, serviced, whole(&storage)), (2, 1, true));
}

/// The calls until a dropped reservation of `extents` extents is back, or `None` behind 300. It retires with no block
/// and stands outside the order, so the walk returns it, an extent a visit. Ahead of each call, `arrivals` slots of
/// one extent retire with a block of their own, or as many as the storage has room for, and a slot falls due `lag`
/// calls behind its retirement. Each call has `over` steps past the least allowance.
fn calls_until_it_is_back(extents: u32, arrivals: u64, over: usize, lag: usize) -> Option<usize> {
    let storage = storage_with(300, None);
    let live = storage.live_pool().unwrap();
    let reservation = storage.reserve(Some(8), Some(100), &mut budget()).unwrap();
    let owner = reservation.id();
    if extents > 1 {
        sequence(&storage, &reservation, extents);
    }
    let slot = owner.slot();
    drop(reservation);
    let state = (SlotState::Retired, owner.incarnation());
    assert_eq!(storage.slot_state(slot), Some(state), "premise");
    let mut ends = std::collections::VecDeque::from(vec![0; lag]);
    let mut end = 0;
    let steps = storage.service_minimum() + over;
    (1..=300).find(|_| {
        for _ in 0..arrivals {
            let Ok(fill) = storage.reserve(Some(8), Some(100), &mut budget()) else {
                break;
            };
            let slot = fill.id().slot_index();
            drop(fill);
            let mut access = live.lock().unwrap();
            let mut tables = access.tables();
            let position = end << super::recovery::LSN_SHIFT;
            tables.journal().retire(slot, Some(position), None);
            tables.order(slot);
            access.release();
            end += 1;
        }
        ends.push_back(end);
        let due = ends.pop_front().unwrap();
        live.journal_words().prefix.store(due, Ordering::Release);
        storage.returns.certain.store(due, Ordering::Release);
        let mut funds = super::budget::WorkBudget::new(steps);
        storage.service(&mut funds).unwrap();
        storage.slot_state(slot) != Some(state)
    })
}

/// A give-back that takes every due slot of a call can leave the walk less than one decision, call after call, as one
/// that ends on its funds leaves it nothing. The slot goes back beside each count of arrivals and each allowance. A
/// form that counts the calls of the second kind alone leaves it retired at a count or two of arrivals for each
/// allowance.
#[test]
fn a_slot_outside_the_order_goes_back_beside_each_count_of_slots_that_fall_due_ahead_of_each_call()
{
    let mut stands = Vec::new();
    for extents in [1, 3] {
        for arrivals in 1..=33 {
            for over in (0..=512).step_by(16) {
                for lag in [0, 1] {
                    if calls_until_it_is_back(extents, arrivals, over, lag).is_none() {
                        stands.push((extents, arrivals, over, lag));
                    }
                }
            }
        }
    }
    assert!(
        stands.is_empty(),
        "the slot stands behind 300 calls in {} of 4,356 scenes, by its extents, the arrivals a call, the steps past \
         the least and the calls until a slot is due: {stands:?}",
        stands.len()
    );
}

/// A lease holds a published sequence of three extents when a call takes it from the order, so its extents return
/// through the walk, one a visit, once the lease ends. Ahead of each call eight slots retire with a block below the
/// certified end, and a call of 64 steps over the least allowance gives back all eight and leaves the walk less than
/// the decision of a sequence. The calls return the sequence and its slot within sixty-four calls.
#[test]
fn a_sequence_left_to_the_walk_returns_while_each_call_gives_back_every_slot_that_arrives() {
    const ARRIVE: usize = 8;
    const CALLS: usize = 64;
    let storage = super::sequence_tests::storage_with(480, None);
    let live = storage.live_pool().unwrap();
    live.suffix_tail.store(1, Ordering::Release);
    let mut owner = storage.reserve(Some(0), Some(100), &mut budget()).unwrap();
    owner.mark_written();
    let id = owner.id();
    let completed = owner
        .complete([0x5a; 32], u64::MAX, &mut budget())
        .ok()
        .unwrap();
    let (resident, lease) = completed.handoff(&mut budget()).ok().unwrap();
    published_sequence(&storage, id, 3);
    assert_eq!(resident.retire(), super::RetireOutcome::Recorded, "premise");
    let _ = storage.certify(&mut budget()).unwrap();
    live.journal_words().prefix.store(1, Ordering::Release);
    storage.returns.certain.store(1, Ordering::Release);
    let taken = storage.service(&mut budget()).unwrap();
    let stands = {
        let mut access = live.lock().unwrap();
        let stands = access.tables().order_slots();
        access.release();
        stands
    };
    assert!(
        stands.is_empty() && (taken.partial, taken.serviced) == (0, 0),
        "premise: the call takes the leased sequence from the order and returns no extent: {taken:?}"
    );
    drop(lease);
    let allowance = storage.service_minimum() + 64;
    let slot = id.slot_index();
    let returned = (1..=CALLS).find(|_| {
        for _ in 0..ARRIVE {
            let fill = storage.reserve(Some(0), Some(100), &mut budget()).unwrap();
            let arrived = fill.id().slot_index();
            drop(fill);
            let mut access = live.lock().unwrap();
            let mut tables = access.tables();
            tables.journal().retire(arrived, Some(0), None);
            tables.order(arrived);
            access.release();
        }
        let mut funds = super::budget::WorkBudget::new(allowance);
        storage.service(&mut funds).unwrap();
        word::state(live.word(slot)) == SlotState::Free
    });
    assert!(
        returned.is_some(),
        "the sequence left to the walk stands behind {CALLS} calls of {allowance} steps"
    );
}

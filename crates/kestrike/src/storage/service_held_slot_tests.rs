//! `Storage::service` returns a retired slot only once its anchor and every right have ended,
//! which is what `return_extent` requires of its caller.
//!
//! Each history runs on the storage of `grace_tests`: four slots, a volume of five units,
//! objects of one unit. After every `Storage::service` call, funded with 400 visits, it reads
//! the call's report and, under the pool gate, each watched slot's state, incarnation and
//! count, whether its word is anchored, whether the slot is in the free-slot set, whether a
//! free run of the allocator covers a unit of the object's extent, and the volume's free
//! units. A service call runs under `catch_unwind`: `return_extent` asserts in
//! every build that no right and no anchor is outstanding, and that panic poisons the gate, so
//! a history whose call panicked or returned an error ends there with `Err` naming the call and
//! the message, and reads nothing more. Residents, owners and leases are held without their
//! destructors until the history ends them itself, and each test lets its storage go without
//! its destructor and asserts on the returned value alone.
//!
//! - `service_holds_a_retired_slot_until_its_last_lease_ends`: an object is handed off, its
//!   lease duplicated and its authority retired. One service call runs before the
//!   certification that covers the retirement, two after it while both leases live, one after
//!   the first lease's drop and a second certification, and three after the second's drop. The
//!   call before the certification releases nothing; the first call after it releases the
//!   anchor and no more; the slot stays `Retired` under its incarnation, out of the free-slot
//!   set and with its extent allocated, while either lease lives; the last lease's drop
//!   leaves a count of zero and returns nothing by itself; the call after it returns the slot,
//!   once, and nothing is outstanding.
//!
//! - `service_holds_a_retired_slot_under_its_one_lease`: one lease is outstanding at the
//!   certification, the other dropped before the retirement, so the word counts the anchor and
//!   one right. The call before the certification releases nothing; the first call after it
//!   releases the anchor, which takes the count from two to one, and returns nothing; that call
//!   and the next leave the slot `Retired` under its incarnation, out of the free-slot set and
//!   with its extent allocated. The history ends with the lease held.
//!
//! - `service_returns_no_slot_its_owner_still_holds`: a `Completed` owner and a `Resident`
//!   authority that is not retired share one storage. Two service calls after a certification
//!   return neither. The history then abandons the one and retires the other, and service
//!   returns both.
//!
//! - `service_returns_a_retired_slot_with_no_right_left`: the same steps as the first history
//!   with both leases dropped before the certification, one before the retirement and one
//!   after it: the first service call after the certification releases the anchor and returns
//!   the slot.

use std::mem::ManuallyDrop;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::budget::WorkBudget;
use super::grace::ERA_FIRST;
use super::grace_tests::{SLOTS, budget, handoff, storage};
use super::held::Held;
use super::layout::IO_UNIT;
use super::owner::Storage;
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::word::ANCHORED;
use super::{AllocationId, RetireOutcome};

/// One object the history watches: its slot, the incarnation it was placed under and its extent
/// as `(first unit, units)`.
#[derive(Debug, Clone, Copy)]
struct Object {
    slot: usize,
    incarnation: u32,
    extent: (u64, u64),
}

/// What the pool shows of one watched slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    state: SlotState,
    /// The slot's incarnation while the slot is not free.
    incarnation: Option<u32>,
    /// The slot's count of rights, the anchor included.
    refs: usize,
    /// Whether the slot's word carries `ANCHORED`.
    anchored: bool,
    /// Whether the slot is in the free-slot set.
    slot_free: bool,
    /// Whether a free run of the allocator covers a unit of the object's extent.
    extent_free: bool,
}

/// One service call that returned `Ok`, and the pool after it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Call {
    /// `ServiceReport::held`.
    held: usize,
    /// `ServiceReport::released`, the anchors the call released.
    released: usize,
    /// `ServiceReport::serviced`, the slots the call returned.
    serviced: usize,
    /// `ServiceReport::partial`.
    partial: usize,
    /// `ServiceReport::reclaimed_bytes` in units.
    reclaimed: usize,
    /// The watched slots, in the order the history placed their objects.
    slots: Vec<Slot>,
    /// The allocator's free units.
    free_units: u64,
}

/// The message of a caught panic.
fn message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with no message".to_owned()
    }
}

/// The allocator's free units, read under the gate.
fn free_units(storage: &Storage<TestPlatform>) -> Result<u64, String> {
    let live = storage.live_pool().ok_or("premise: the pool is live")?;
    let mut access = live.lock().ok_or("premise: the gate opens")?;
    Ok(access.tables().free_units())
}

/// The object `id` names, read under the gate while its owner holds it.
fn placed(storage: &Storage<TestPlatform>, id: AllocationId) -> Result<Object, String> {
    let live = storage.live_pool().ok_or("premise: the pool is live")?;
    let mut access = live.lock().ok_or("premise: the gate opens")?;
    let slot = id.slot_index();
    let Held::Direct(locator) = access.tables().held(slot) else {
        return Err(format!("premise: slot {slot} holds one direct extent"));
    };
    Ok(Object {
        slot,
        incarnation: id.incarnation(),
        extent: (locator.start_unit(), u64::from(locator.len_units())),
    })
}

/// Runs one funded service call and reads `objects` after it. `step` names the call in an error.
fn service(
    storage: &Storage<TestPlatform>,
    objects: &[Object],
    step: &str,
) -> Result<Call, String> {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        storage.service(&mut WorkBudget::new(400))
    }));
    let report = match outcome {
        Ok(Ok(report)) => report,
        Ok(Err(error)) => return Err(format!("service call {step} returned {error:?}")),
        Err(payload) => {
            return Err(format!(
                "service call {step} panicked: {}",
                message(payload.as_ref())
            ));
        }
    };
    let (slots, free_units) = read(storage, objects)?;
    Ok(Call {
        held: report.held,
        released: report.released,
        serviced: report.serviced,
        partial: report.partial,
        reclaimed: report.reclaimed_bytes / IO_UNIT,
        slots,
        free_units,
    })
}

/// What the pool shows of `objects`, and the allocator's free units, read under the gate.
fn read(storage: &Storage<TestPlatform>, objects: &[Object]) -> Result<(Vec<Slot>, u64), String> {
    let live = storage.live_pool().ok_or("premise: the pool is live")?;
    let mut access = live.lock().ok_or("premise: the gate opens")?;
    let mut tables = access.tables();
    let free = tables.extents().free_set();
    let free_slots = tables.free_slots();
    let slots = objects
        .iter()
        .map(|object| {
            let (state, incarnation) = live.gate_state(object.slot);
            let (start, len) = object.extent;
            Slot {
                state,
                incarnation: (state != SlotState::Free).then_some(incarnation),
                refs: live.refs(object.slot),
                anchored: live.flags(object.slot) & ANCHORED != 0,
                slot_free: free_slots.contains(object.slot),
                extent_free: free
                    .iter()
                    .any(|&(run, units)| run < start + len && start < run + units),
            }
        })
        .collect();
    Ok((slots, tables.free_units()))
}

/// A certification funded to complete its pass, which must certify the era after the first: every
/// retirement of these histories is recorded in the first era.
fn certify(storage: &Storage<TestPlatform>) -> Result<(), String> {
    let report = storage
        .certify(&mut WorkBudget::new(400))
        .map_err(|error| format!("premise: the certification returned {error:?}"))?;
    if report.certified != Some(ERA_FIRST + 1) {
        return Err(format!(
            "premise: the certification covers the first era, saw {:?}",
            report.certified
        ));
    }
    Ok(())
}

/// The volume's free units before a history placed anything, and the units of each object.
const FREE: u64 = SLOTS as u64 + 1;
const UNITS: u64 = 1;

/// What a `retired` history saw.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Retired {
    /// The service calls, in order.
    calls: Vec<Call>,
    /// The slot and the free units between the last lease's drop and the next service call;
    /// `None` in a history that drops no lease after the certification.
    after_last_drop: Option<(Slot, u64)>,
    /// `Outstanding::is_clear` after the last call.
    clear: bool,
}

/// A retired object with `leases` leases outstanding at the certification: zero, one or two.
/// The history runs one service call before the certification and two after it. With two
/// leases it then drops the first, certifies again and runs one call, drops the second, reads
/// the slot and runs three more. With one lease, the other dropped before the retirement, it
/// ends after those three calls with the lease held. With no lease, one dropped before the
/// retirement and one after it, it ends after those three calls too.
fn retired(storage: &Storage<TestPlatform>, leases: usize) -> Result<(Object, Retired), String> {
    let free = free_units(storage)?;
    if free != FREE {
        return Err(format!(
            "premise: the empty volume has {FREE} free units, saw {free}"
        ));
    }
    let (resident, lease) = handoff(storage, &[7; 20]);
    let resident = ManuallyDrop::new(resident);
    let lease = ManuallyDrop::new(lease);
    let duplicate = ManuallyDrop::new(lease.duplicate());
    let id = resident.id();
    let object = placed(storage, id)?;
    if object.extent.1 != UNITS {
        return Err(format!(
            "premise: the object holds {UNITS} unit, saw {object:?}"
        ));
    }
    let (mut lease, mut duplicate) = (Some(lease), Some(duplicate));
    if leases < 2 {
        drop(lease.take().map(ManuallyDrop::into_inner));
    }
    let outcome = ManuallyDrop::into_inner(resident).retire();
    if outcome != RetireOutcome::Recorded {
        return Err(format!(
            "premise: the retirement is recorded, saw {outcome:?}"
        ));
    }
    if leases == 0 {
        drop(duplicate.take().map(ManuallyDrop::into_inner));
    }

    let watched = [object];
    let mut calls = Vec::new();
    calls.push(service(storage, &watched, "0 (before the certification)")?);
    certify(storage)?;
    calls.push(service(
        storage,
        &watched,
        "1 (the first after the certification)",
    )?);
    calls.push(service(storage, &watched, "2")?);
    let ended = |calls, after_last_drop| Retired {
        calls,
        after_last_drop,
        clear: storage.outstanding().is_clear(),
    };
    if leases < 2 {
        return Ok((object, ended(calls, None)));
    }
    if lease.as_ref().map(|lease| lease.id()) != Some(id) {
        return Err(format!("the held lease no longer names {id:?}"));
    }
    drop(lease.take().map(ManuallyDrop::into_inner));
    // A certification repeated while a lease lives covers the same era.
    certify(storage)?;
    calls.push(service(
        storage,
        &watched,
        "3 (after the first lease's drop)",
    )?);
    drop(duplicate.take().map(ManuallyDrop::into_inner));
    let (slots, free_units) = read(storage, &watched)?;
    calls.push(service(
        storage,
        &watched,
        "4 (after the last lease's drop)",
    )?);
    calls.push(service(storage, &watched, "5")?);
    calls.push(service(storage, &watched, "6")?);
    Ok((object, ended(calls, Some((slots[0], free_units)))))
}

/// A call that returned nothing and left `slot` and `free_units` behind.
fn idle(held: usize, slot: Slot, free_units: u64) -> Call {
    Call {
        held,
        released: 0,
        serviced: 0,
        partial: 0,
        reclaimed: 0,
        slots: vec![slot],
        free_units,
    }
}

/// The slot once service returned it.
const RETURNED: Slot = Slot {
    state: SlotState::Free,
    incarnation: None,
    refs: 0,
    anchored: false,
    slot_free: true,
    extent_free: true,
};

/// while a lease or its duplicate lives, each service call returns `Ok`, reports the
/// slot held and leaves it `Retired` under its incarnation, out of the free-slot set and with
/// its extent allocated. The call before the certification releases nothing, and the first call
/// after it releases the anchor and no more. The last lease's drop leaves a count of zero and
/// returns nothing. The call after it returns the slot, the two calls after that return
/// nothing, and nothing is outstanding.
#[test]
fn service_holds_a_retired_slot_until_its_last_lease_ends() {
    let storage = ManuallyDrop::new(storage(SLOTS, 1));
    // The history holds no fixture once it returned, so a panic here unwinds to the result line.
    let (object, seen) = match retired(&storage, 2) {
        Ok(seen) => seen,
        Err(fault) => panic!("{fault}"),
    };
    let held = |refs, anchored| Slot {
        state: SlotState::Retired,
        incarnation: Some(object.incarnation),
        refs,
        anchored,
        slot_free: false,
        extent_free: false,
    };
    assert_eq!(
        seen.calls,
        [
            idle(1, held(3, true), FREE - UNITS),
            Call {
                released: 1,
                ..idle(1, held(2, false), FREE - UNITS)
            },
            idle(1, held(2, false), FREE - UNITS),
            idle(1, held(1, false), FREE - UNITS),
            Call {
                serviced: 1,
                reclaimed: UNITS as usize,
                ..idle(0, RETURNED, FREE)
            },
            idle(0, RETURNED, FREE),
            idle(0, RETURNED, FREE),
        ],
        "service returns a retired slot only after its anchor and every right have ended"
    );
    assert_eq!(
        seen.after_last_drop,
        Some((held(0, false), FREE - UNITS)),
        "the last lease's drop releases its right and leaves the return to service"
    );
    assert!(seen.clear, "nothing is outstanding once the slot returned");
}

/// One lease is outstanding when the certification covers the retirement, so the anchor's
/// release takes the word's count from two to one, the lowest count a release can leave above
/// zero. The call before the certification holds the slot on its anchor and the lease. The
/// first call after it releases the anchor and returns nothing, and that call and the next
/// leave the slot `Retired` under its incarnation, out of the free-slot set and with its extent
/// allocated. The lease is outstanding when the history ends.
#[test]
fn service_holds_a_retired_slot_under_its_one_lease() {
    let storage = ManuallyDrop::new(storage(SLOTS, 1));
    // The history let its lease go without its destructor, so a panic here unwinds to the
    // result line.
    let (object, seen) = match retired(&storage, 1) {
        Ok(seen) => seen,
        Err(fault) => panic!("{fault}"),
    };
    let held = |refs, anchored| Slot {
        state: SlotState::Retired,
        incarnation: Some(object.incarnation),
        refs,
        anchored,
        slot_free: false,
        extent_free: false,
    };
    assert_eq!(
        seen,
        Retired {
            calls: vec![
                idle(1, held(2, true), FREE - UNITS),
                Call {
                    released: 1,
                    ..idle(1, held(1, false), FREE - UNITS)
                },
                idle(1, held(1, false), FREE - UNITS),
            ],
            after_last_drop: None,
            clear: false,
        },
        "an anchor released beside one lease leaves the slot held on the lease's right"
    );
}

/// The contrast: no lease is outstanding when the certification covers the retirement, so the
/// call before it holds the slot on its anchor alone, the first call after it releases the
/// anchor and returns the slot, and the next returns nothing.
#[test]
fn service_returns_a_retired_slot_with_no_right_left() {
    let storage = ManuallyDrop::new(storage(SLOTS, 1));
    // The history holds no fixture once it returned, so a panic here unwinds to the result line.
    let (object, seen) = match retired(&storage, 0) {
        Ok(seen) => seen,
        Err(fault) => panic!("{fault}"),
    };
    let anchor_alone = Slot {
        state: SlotState::Retired,
        incarnation: Some(object.incarnation),
        refs: 1,
        anchored: true,
        slot_free: false,
        extent_free: false,
    };
    assert_eq!(
        seen,
        Retired {
            calls: vec![
                idle(1, anchor_alone, FREE - UNITS),
                Call {
                    released: 1,
                    serviced: 1,
                    reclaimed: UNITS as usize,
                    ..idle(0, RETURNED, FREE)
                },
                idle(0, RETURNED, FREE),
            ],
            after_last_drop: None,
            clear: true,
        },
        "a retired slot with no right left returns on the visit that releases its anchor"
    );
}

/// A `Completed` owner and a `Resident` authority that is not retired, on one storage: two
/// service calls after a certification, then the owner's abandonment and the authority's
/// retirement, a second certification and two more service calls.
fn owned(storage: &Storage<TestPlatform>) -> Result<([Object; 2], Vec<Call>), String> {
    let mut reservation = storage
        .reserve(Some(4), Some(20), &mut budget())
        .map_err(|error| format!("premise: the first reservation refused {error:?}"))?;
    reservation.mark_written();
    let completed = reservation
        .complete([0x41; 32], u64::MAX, &mut budget())
        .map_err(|_| "premise: the first object completes".to_owned())?;
    let completed = ManuallyDrop::new(completed);
    let (resident, lease) = handoff(storage, &[7; 20]);
    let resident = ManuallyDrop::new(resident);
    drop(lease);
    let watched = [
        placed(storage, completed.id())?,
        placed(storage, resident.id())?,
    ];
    if watched.iter().any(|object| object.extent.1 != UNITS) {
        return Err(format!(
            "premise: each object holds {UNITS} unit, saw {watched:?}"
        ));
    }
    // Nothing is retired yet, so this pass has no retirement to cover.
    storage
        .certify(&mut WorkBudget::new(400))
        .map(drop)
        .map_err(|error| format!("premise: the first certification returned {error:?}"))?;
    let mut calls = Vec::new();
    calls.push(service(storage, &watched, "1 (both owners alive)")?);
    calls.push(service(storage, &watched, "2 (both owners alive)")?);

    drop(ManuallyDrop::into_inner(completed));
    let outcome = ManuallyDrop::into_inner(resident).retire();
    if outcome != RetireOutcome::Recorded {
        return Err(format!(
            "premise: the retirement is recorded, saw {outcome:?}"
        ));
    }
    certify(storage)?;
    calls.push(service(storage, &watched, "3 (after both owners ended)")?);
    calls.push(service(storage, &watched, "4")?);
    Ok((watched, calls))
}

/// The owner's side: a slot whose owner still holds it is returned by no service call.
/// The two calls with both owners alive return nothing and leave both slots under their
/// incarnations with their extents allocated; once the owners ended, service returns both slots.
#[test]
fn service_returns_no_slot_its_owner_still_holds() {
    let storage = ManuallyDrop::new(storage(SLOTS, 1));
    // The history holds no fixture once it returned, so a panic here unwinds to the result line.
    let (watched, calls) = match owned(&storage) {
        Ok(seen) => seen,
        Err(fault) => panic!("{fault}"),
    };
    let alive: Vec<_> = calls
        .iter()
        .take(2)
        .map(|call| {
            let slots: Vec<_> = call
                .slots
                .iter()
                .map(|slot| (slot.state, slot.incarnation, slot.extent_free))
                .collect();
            let returns = (call.serviced, call.partial, call.released, call.reclaimed);
            (returns, slots, call.free_units)
        })
        .collect();
    // A completed owner's slot is resident, as an authority's is (`storage/completed.rs`).
    let slots = vec![
        (SlotState::Resident, Some(watched[0].incarnation), false),
        (SlotState::Resident, Some(watched[1].incarnation), false),
    ];
    assert_eq!(
        alive,
        vec![((0, 0, 0, 0), slots, FREE - 2 * UNITS); 2],
        "service returns no slot whose owner still holds it"
    );
    let returned: usize = calls.iter().skip(2).map(|call| call.serviced).sum();
    let last = calls
        .last()
        .map(|call| (call.slots.clone(), call.free_units));
    assert_eq!(
        (returned, last),
        (2, Some((vec![RETURNED; 2], FREE))),
        "once both owners ended, service returns both slots"
    );
}

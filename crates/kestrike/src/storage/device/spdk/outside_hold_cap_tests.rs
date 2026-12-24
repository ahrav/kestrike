//! These tests check whether earlier one-unit write failures leave room in the hold set for a persistently failing unit.

use crate::storage::budget::WorkBudget;
use crate::storage::device::sim::Fault;
use crate::storage::device::{DeviceStatus, IO_UNIT};
use crate::storage::extent::HOLD_LIMIT;
use crate::storage::owner::Storage;
use crate::storage::owner_fixture::{held_units, write_holds, writes_logged_from};
use crate::storage::publish_tests::key;
use crate::storage::tables::{SlotIndex, SlotState};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, Device, ample_io, arena_with, attach_sized, settle};
use crate::storage::writable_tests::{bytes, reserve, wide_over};

const EIO: DeviceStatus = DeviceStatus::Kernel(-5);
const BODY: usize = 100;

/// The result pairs the reserved extent with a flag indicating whether the fixture injected `EIO`.
fn fill_once<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: usize,
    failing: impl FnOnce((u64, u64)) -> bool,
) -> ((u64, u64), bool) {
    let name = key((n % 250 + 1) as u8);
    let mut fill = reserve(storage, &name, 0, BODY).expect("premise: the reservation");
    let (start, len) = held_units(storage, fill.id());
    let extent = (start, u64::from(len));
    let slot = fill.id().slot_index();
    let cursor = dev.control.logged();
    let payload = bytes(BODY, n as u64);
    assert_eq!(
        fill.receive(&mut dev.volume, &payload, &mut ample_io()),
        Ok(BODY),
        "premise: the fill takes its whole payload"
    );
    let failed = failing(extent);
    if failed {
        let first = writes_logged_from(&dev.control, cursor)[0];
        dev.control.fault(first, Fault::Status(EIO));
    }
    settle(&mut dev.volume, &dev.control);
    fill.abort();
    storage
        .service(&mut WorkBudget::new(1 << 12))
        .expect("premise: service runs");
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).expect("a slot").0,
        SlotState::Free,
        "premise: service returned the slot of fill {n}"
    );
    crate::storage::attempt_tests::service(storage);
    (extent, failed)
}

/// The fixture fails `spell` one-unit fills, allows one fill to succeed, then targets the first unit of the next fill. That fill and any of the following `fills` whose extents cover the target receive `EIO`. The result gives the number of target failures and whether the hold set covers the target.
fn failed_behind_a_spell(spell: usize, fills: usize) -> (usize, bool) {
    let storage = wide_over(2, 8, 2048);
    let buffers = arena_with(4, 9);
    let (volume, control) = attach_sized(&storage, &buffers, 8, BUFFER, 16 << 20)
        .expect("premise: the device holds the volume");
    let mut dev = Device { volume, control };
    for n in 0..spell {
        let (extent, _) = fill_once(&storage, &mut dev, n, |_| true);
        assert_eq!(extent.1, 1, "premise: each fill takes one unit");
    }
    let (holds, units) = write_holds(&storage);
    assert_eq!(
        (holds.len(), units as usize),
        (spell.min(HOLD_LIMIT), spell.min(HOLD_LIMIT)),
        "premise: the spell's fills are held up to the entry cap"
    );
    let (_, failed) = fill_once(&storage, &mut dev, spell, |_| false);
    assert!(!failed, "premise: the device takes writes behind the spell");
    let (bad, _) = fill_once(&storage, &mut dev, spell + 1, |_| true);
    let covers = |(start, len): (u64, u64)| start <= bad.0 && bad.0 < start + len;
    let mut at_bad = 1;
    for n in 0..fills {
        let (_, failed) = fill_once(&storage, &mut dev, spell + 2 + n, covers);
        at_bad += usize::from(failed);
    }
    let held = write_holds(&storage).0.into_iter().any(covers);
    let free = (storage.pool_report()).and_then(|report| report.ledger);
    assert!(
        free.expect("a live storage").raw.free / IO_UNIT > 1024,
        "premise: the pool holds free units beside the failing one"
    );
    (at_bad, held)
}

#[test]
fn outside_probe_with_room_in_the_hold_set_a_unit_that_fails_every_write_fails_one_fill() {
    assert_eq!(failed_behind_a_spell(HOLD_LIMIT - 1, 32), (1, true));
}

#[test]
fn outside_probe_behind_sixty_four_failed_fills_a_unit_that_fails_every_write_fails_one_fill() {
    if std::env::var_os("OUTSIDE_HOLD_CAP").is_none() {
        return;
    }
    let (failed, held) = failed_behind_a_spell(HOLD_LIMIT, 32);
    assert_eq!(
        (failed, held),
        (1, true),
        "the unit failed {failed} of 33 fills and the hold set {} it",
        if held { "holds" } else { "does not hold" }
    );
}

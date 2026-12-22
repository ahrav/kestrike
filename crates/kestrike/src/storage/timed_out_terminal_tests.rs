//! A submitted read buffer, its token and the read it serves stay held until the command's
//! terminal, also after a tick at the read's deadline delivered `Done { TimedOut }`. One object
//! of [`PAYLOAD`] bytes is published through the device fixture on a volume of [`UNITS`] payload units, a
//! lease read with deadline 10 begins and the simulated device holds its command. Ticks at time
//! 10 deliver the one `Done`; the object is then invalidated, grace certification and service
//! run, reservations are taken until the storage refuses one, ticks run again at time 20, the
//! command is released and ticks run until the device is idle. After each step the test reads
//! `Volume::read_drained`, the rights counted on the object's slot, the read-response pool's
//! free and quarantined buffers, the command table's pending and abandoned commands and the
//! slot's state.
//!
//! From the `Done` until the device ends the command the record lives, one buffer is
//! quarantined, the table counts one abandoned command and the right stays counted; from the
//! object's invalidation on the slot stays `Retired` and no reservation overlaps the extent: the
//! storage refuses the next reservation for want of units, with fewer units free than the extent
//! holds, so an extent returned early would have been granted in part wherever the allocator
//! places a grant. The terminal delivers no event and frees all of them, and the next service
//! frees the slot. On a device that holds nothing the command ends in the tick that delivers the
//! `Done`, so that tick frees the record, the buffer and the right, and service frees the slot
//! with no terminal to wait for.
//!
//! Each run decides its readings into a value and lets the fixtures go before any assertion.

use super::attempt_tests::invalidate;
use super::device::{IO_UNIT, PoolKind};
use super::grace_tests::refs;
use super::hit_tests::{drain, last_read, published, settle_dones};
use super::publish_tests::key;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, arena};
use super::writable_tests::{bytes, partition, reserve_until_refused, wide_over};
use super::{BufferArena, ReadOp, ReadStatus, ReserveError, Storage};

/// The read's deadline, and the time of the ticks that end it.
const DEADLINE: u64 = 10;
/// The time of the ticks after the read's `Done`.
const LATER: u64 = 20;
/// The object's payload bytes: two units, so its record with the header spans three units.
const PAYLOAD: usize = 2 * IO_UNIT;
/// Payload units of the run's volume: the object's three, five reservations of two and the clean reserve's one.
/// With the object's extent held, the reservations therefore end for want of units, and the reserve's unit alone is
/// left free, fewer than the extent's three: a sixth would charge two units beside that reserve. The fixture's
/// configuration is refused on a smaller volume, and on this one an object of fewer units leaves as many units
/// free as it holds.
const UNITS: usize = 3 + 5 * 2 + 1;

/// The books read after one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Books {
    /// `Volume::read_drained` of the read: false while its record lives.
    drained: bool,
    /// Rights counted on the object's slot.
    rights: usize,
    /// Free buffers of the read-response pool, relative to the count before the read: -1 is one buffer away.
    free: i64,
    /// Buffers of the read-response pool in quarantine.
    quarantined: u32,
    /// Commands the table holds pending.
    pending: u32,
    /// Cancelled commands of the table whose terminal has not come.
    abandoned: u32,
    state: Option<SlotState>,
}

struct Seen {
    op: ReadOp,
    /// Units of the object's extent.
    extent_units: u32,
    /// Every `Done` of the ticks at the deadline.
    ended: Vec<(ReadOp, ReadStatus)>,
    /// After those ticks.
    at_done: Books,
    /// After the object's invalidation, grace certification and service.
    retired: Books,
    /// How many reservations the storage granted, and whether one overlapped the object's extent.
    reservations: (usize, bool),
    /// Why the storage refused the next reservation, and the units the pool ledger counted free at that refusal.
    refused: (ReserveError, usize),
    /// Every `Done` of the ticks at `LATER`, before the device ends the command.
    later: Vec<(ReadOp, ReadStatus)>,
    /// After those ticks.
    waiting: Books,
    /// Every `Done` of the ticks after the device ended the command.
    after_terminal: Vec<(ReadOp, ReadStatus)>,
    /// After those ticks.
    ended_books: Books,
    /// After one more round of certification and service.
    serviced: Books,
    /// Commands the device still held when the run ended.
    outstanding: usize,
    /// The volume report's `timed_out`.
    timed_out: u64,
    /// The table report's `stale`.
    stale: u64,
}

fn books(
    storage: &Storage<TestPlatform>,
    buffers: &BufferArena<TestPlatform>,
    dev: &Device<'_, '_>,
    (op, slot, free): (ReadOp, usize, u32),
) -> Books {
    let pool = buffers.report(PoolKind::ReadResponse);
    let table = dev.volume.table_report();
    Books {
        drained: dev.volume.read_drained(op),
        rights: refs(storage, slot),
        free: i64::from(pool.free) - i64::from(free),
        quarantined: pool.quarantined,
        pending: table.pending,
        abandoned: table.abandoned,
        state: storage.slot_state(SlotIndex(slot)).map(|(state, _)| state),
    }
}

/// Runs the steps. With `held` the sim device holds the read's command from its submit until the step
/// that releases it.
fn run(held: bool) -> Seen {
    let storage = wide_over(2, 8, UNITS);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let k = key(1);
    let lease = published(&storage, &mut dev, &k, 0, &bytes(PAYLOAD, 5));
    let slot = lease.id().slot_index();
    let locator = storage.live_pool().unwrap().records()[slot].locator();
    let free = buffers.report(PoolKind::ReadResponse).free;
    let op = dev.volume.read(lease, DEADLINE).unwrap();
    let token = last_read(&dev.control);
    if held {
        dev.control.hold(token);
    }
    let at = (op, slot, free);

    let ended = settle_dones(&mut dev, DEADLINE);
    let at_done = books(&storage, &buffers, &dev, at);

    invalidate(&storage, &k).unwrap();
    drain(&storage);
    let retired = books(&storage, &buffers, &dev, at);

    let (others, refusal) = reserve_until_refused(&storage);
    let overlapped = others.iter().any(|other| {
        let got = other.locator();
        got.start_unit() < locator.start_unit() + u64::from(locator.len_units())
            && locator.start_unit() < got.start_unit() + u64::from(got.len_units())
    });
    let reservations = (others.len(), overlapped);
    let refused = (refusal, partition(&storage).0.free / IO_UNIT);
    drop(others);

    let later = settle_dones(&mut dev, LATER);
    let waiting = books(&storage, &buffers, &dev, at);

    if held {
        dev.control.release(token);
    }
    let after_terminal = settle_dones(&mut dev, LATER);
    let ended_books = books(&storage, &buffers, &dev, at);

    drain(&storage);
    let serviced = books(&storage, &buffers, &dev, at);
    Seen {
        op,
        extent_units: locator.len_units(),
        ended,
        at_done,
        retired,
        reservations,
        refused,
        later,
        waiting,
        after_terminal,
        ended_books,
        serviced,
        outstanding: dev.control.outstanding(),
        timed_out: dev.volume.report().timed_out,
        stale: dev.volume.table_report().stale,
    }
}

#[unit_fixture]
/// The books of a read whose record, buffer, command and right are gone, over a slot in `state` that counts
/// `rights`.
fn released(rights: usize, state: SlotState) -> Books {
    Books {
        drained: true,
        rights,
        free: 0,
        quarantined: 0,
        pending: 0,
        abandoned: 0,
        state: Some(state),
    }
}

/// The books of a read whose `Done` was delivered while the device holds its command, over a slot in `state`
/// that counts `rights`.
fn held(rights: usize, state: SlotState) -> Books {
    Books {
        drained: false,
        rights,
        free: -1,
        quarantined: 1,
        pending: 0,
        abandoned: 1,
        state: Some(state),
    }
}

#[test]
fn a_timed_out_read_holds_its_record_buffer_and_right_until_the_device_ends_its_command() {
    let seen = run(true);
    assert_eq!(
        seen.ended,
        [(seen.op, ReadStatus::TimedOut)],
        "the deadline's tick delivers the read's one Done"
    );
    assert_eq!(
        seen.at_done,
        held(2, SlotState::Resident),
        "after the Done the record, the quarantined buffer, the abandoned command and the read's right beside the anchor stay"
    );
    assert_eq!(
        seen.retired,
        held(1, SlotState::Retired),
        "invalidation, grace and service release the anchor only: the read's right keeps the slot retired"
    );
    assert!(
        seen.reservations.0 > 0 && !seen.reservations.1,
        "a reservation received the extent under a timed-out read: {:?}",
        seen.reservations
    );
    let (refusal, free) = seen.refused;
    assert_eq!(
        refusal,
        ReserveError::CleanReserve,
        "the storage refuses the next reservation for want of free units"
    );
    assert!(
        free < seen.extent_units as usize,
        "fewer units stay free than the held extent holds: {free} free, {} held",
        seen.extent_units
    );
    assert_eq!(seen.later, [], "one Done per read");
    assert_eq!(
        seen.waiting, seen.retired,
        "later ticks change nothing while the device holds the command"
    );
    assert_eq!(
        seen.after_terminal,
        [],
        "the real terminal delivers no event"
    );
    assert_eq!(
        seen.ended_books,
        released(0, SlotState::Retired),
        "the real terminal frees the record, the buffer and the right"
    );
    assert_eq!(
        seen.serviced,
        released(0, SlotState::Free),
        "service returns the slot once the right is gone"
    );
    assert_eq!(
        (seen.outstanding, seen.timed_out, seen.stale),
        (0, 1, 0),
        "the device is idle, one read timed out and no terminal was stale"
    );
}

#[test]
fn a_timed_out_read_whose_command_ended_frees_at_its_done() {
    let seen = run(false);
    assert_eq!(
        seen.ended,
        [(seen.op, ReadStatus::TimedOut)],
        "the deadline's tick delivers the read's one Done"
    );
    assert_eq!(
        seen.at_done,
        released(1, SlotState::Resident),
        "with no command outstanding the Done frees the record, the buffer and the right; the anchor stays"
    );
    assert_eq!(
        seen.retired,
        released(0, SlotState::Free),
        "nothing holds the slot through invalidation, grace and service"
    );
    assert!(seen.reservations.0 > 0, "the storage grants reservations");
    assert_eq!(
        (&seen.later, &seen.after_terminal),
        (&vec![], &vec![]),
        "one Done per read"
    );
    assert_eq!(
        (
            seen.waiting.drained,
            seen.ended_books.drained,
            seen.serviced.drained
        ),
        (true, true, true),
        "the record stays freed"
    );
    assert_eq!(
        (
            seen.serviced.quarantined,
            seen.serviced.abandoned,
            seen.serviced.pending
        ),
        (0, 0, 0),
        "no buffer or command of the read remains"
    );
    assert_eq!(
        (seen.outstanding, seen.timed_out, seen.stale),
        (0, 1, 0),
        "the device is idle, one read timed out and no terminal was stale"
    );
}

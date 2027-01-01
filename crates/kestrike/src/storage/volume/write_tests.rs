//! The fill write path's in-flight right and its write-set array over the simulated device: a set's first command of an interval with nothing outstanding installs the set's one right from a zero count on its `Filling` slot before the driver call, in the set's first interval and again in a second one, and panics before that call when the slot's word refuses the install; and when the array is full while an ended fill's write is still at the device, a new fill's first receive leaves two sets in the array, where it leaves one when that write completed first, and once the held write and the new fill's tail write have reached their terminals the ended fill's slot counts no right and the new fill's progress holds its tail's units as completed.
//!
//! The held-write scenario ([`held_write`]) follows that right from an ended fill to the reuse of its extent. Each run installs one of two fixed pairs of hash keys ([`Layout`]) ahead of its first publication, so the index routes and the slots' placement are the same in every run under a pair; the property tests run under both pairs and each control under the first. Fill A's record is three write commands: one payload command ends in a failed status and the command that carries the header is held at the device. The payload commands reach their terminals before the owner aborts the fill or, held until then, behind that abort, ahead of the first service pass or behind it, where a failed and a written terminal, delivered one at a time with the failed one first or together in one poll of the volume, find the write set of an ended fill. The owner aborts the fill, the held command reaches its late terminal, written or failed, and fill B of A's size takes the freed extent under another key or under A's key again. The two stale-attempt tests and two controls, the one whose read expects the stale identity and the one that withholds the keyed read, run the written arm and ask for the landing: in their runs the attempt the device recorded for the held command is then landed on the media again, a completed write the device applies twice, which is a fault outside the device's contract; no other run lands it. Each failed status is one the test injects on the simulated device, under which the device moves no byte of the command. One control scripts a misdirection for the held command instead, under which the device lands the command's bytes off the range the command submitted and reports the write complete. The scenario asserts its premises, judges in place the fill service's report, fill B's read-back, the bindings and the membership behind the refill and the keyed read of the refill's key, and returns its other readings; each test judges the readings of its property:
//! - until the held command's terminal the slot counts one right, service holds the slot and no reservation receives a unit of the extent, whether its siblings' terminals precede the fill's end or follow it, and behind each delivery of siblings' terminals that follows it, one terminal or both in one poll, the slot counts that right and the volume keeps the write set; the terminal, of either status, releases the right, and the extent is granted again;
//! - no delivery behind the fill's end changes what a recovery reads: the metadata region's bytes, the index's sequence word, count of visible keys and bindings, the membership with its entries and the neighbour's bytes are equal across each delivery, one terminal or the siblings' two that one poll applies, from the snapshot ahead of it to the snapshot behind it, which for the late terminal is the one behind the service after it; a written terminal's recorded attempt lies on the range its command submitted and the media differs across its delivery by that attempt alone, and across a delivery of one terminal of the injected failed status no byte differs;
//! - after the landing one held slot names the extent, fill B's read, through a duplicate of its lease and by its key, ends in the header's identity refusal with no byte delivered, and the neighbour reads its own bytes.

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;

use super::super::allocation::AllocationId;
use super::super::attempt_tests::{departed, records, service};
use super::super::budget::WorkBudget;
use super::super::device::sim::{Attempt, Capture, Captured, Fault};
use super::super::device::{
    CommandToken, DeviceStatus, Disk, IO_UNIT, Operation, PoolKind, Refusal,
};
use super::super::extent::ExtentLocator;
use super::super::fill::Record;
use super::super::free::WINDOW;
use super::super::grace_tests::refs;
use super::super::ledger::SlotPartition;
use super::super::lookup_tests::lookup;
use super::super::owner::{Pool, Storage};
use super::super::owner_fixture::{captured_writes_from, key_chain, write_holds, write_tokens};
use super::super::portable::scripted::ScriptedClock;
use super::super::publish_tests::{RETRIES, TRIES, budget, key};
use super::super::record::HeaderMismatch;
use super::super::recovery::CaptureEntry;
use super::super::tables::{SlotIndex, SlotState};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    DEPTH, Device, MEDIA, ample_io, arena_with, device_byte, drive, read_back, settle, step,
};
use super::super::word;
use super::super::writable_tests::{
    bytes, partition, reserve, reserve_at, reserve_until_refused, wide, wide_over,
};
use super::super::{CacheVersion, FillReserveError, LookupError, RawPartition, ReserveError};
use super::attach::Bound;
use super::volume_tests::{TICK, TestVolume, arena, attach, storage, write, write_set};
use super::write::Ending;
use super::write_guard::{self, Guarded};
use super::{KeyReadError, RawRead, ReadStatus, Volume};
use crate::index::{Identity, Key, KeyHasher, ShardIndex, summary_bits};

/// The panic `Volume::write_at` raises when the slot's word refuses the install.
const REFUSED: &str = "a filling slot's count is nonzero or its word names another object";

/// [`submit_panics_over`] a set of one whole-buffer command and a set of two, each in its first interval.
fn first_submit_panics_on(plant: impl Fn(u64) -> u64) {
    for units in [4, 8] {
        submit_panics_over(units, 0, &plant);
    }
}

/// Begins a set of `units` units, runs `earlier` intervals of one whole-buffer command each to their
/// terminals, replaces the slot's word with `plant` of it, and checks that the next interval's first submit
/// panics before the driver call, after the write guard checked it, with nothing changed. A check that fails
/// unwinds with the planted reserved bits cleared, so it fails by its own panic.
fn submit_panics_over(units: u32, earlier: u32, plant: &impl Fn(u64) -> u64) {
    use super::volume_tests::BUFFER;

    /// Clears the reserved bits of a slot's word when dropped.
    struct ClearReserved<'p>(&'p Pool, usize);

    impl Drop for ClearReserved<'_> {
        fn drop(&mut self) {
            self.0
                .edit_word(self.1, |current| current & !word::RESERVED);
        }
    }

    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (reservation, set) = write_set(&storage, &mut volume, units);
    let slot = reservation.id().slot_index();
    let pool = storage.live_pool().expect("live");
    let clean = pool.word(slot);
    assert_eq!(word::refs(clean), 0, "a filling slot counts nothing");
    assert_eq!(clean as u32, reservation.id().incarnation());
    assert!(word::well_formed(clean));
    assert_eq!(volume.write_outstanding(set), Some(0));

    for interval in 0..earlier {
        let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
        let written = write(&mut volume, set, buffer, 4 * interval).map_err(|(_, refusal)| refusal);
        assert_eq!(written, Ok(BUFFER));
        settle(&mut volume, &control);
        assert_eq!(volume.write_outstanding(set), Some(0));
        assert_eq!(
            pool.word(slot),
            clean,
            "the interval's last terminal released the right"
        );
    }

    pool.edit_word(slot, plant);
    // Declared after the reservation, so an unwind drops it first: the reservation's drop reads the slot's
    // state, which panics on a reserved bit, and a panic during an unwind aborts the run.
    let _reserved = ClearReserved(pool, slot);
    let planted = pool.word(slot);
    assert_ne!(planted, clean, "the plant changes the word");

    let progress = volume.write_progress(set).expect("live");
    let mapped = volume.tokens.iter().flatten().count();
    assert_eq!(
        mapped, 0,
        "premise: no token is mapped before the refused submit"
    );
    let pending = volume.table_report().pending;
    let report = volume.report();
    let counters = (report.writes_submitted, report.writes_refused);
    let held = (volume.write_held, volume.unwound_writes);
    let accepted = control.accepted(Operation::Write);
    let events = control.events().len();

    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    assert_eq!(write_guard::take(), Guarded::default());
    let prior = write_guard::arm(true);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        volume
            .write_at(set, buffer, 4 * earlier)
            .map_err(|(_, refusal)| refusal)
    }));
    write_guard::arm(prior);
    let guarded = write_guard::take();
    let payload = match outcome {
        Err(payload) => payload,
        Ok(returned) => {
            panic!(
                "the interval's first submit returned {returned:?} on a slot word {planted:#x} that refuses the \
                 install; the device accepted {} write(s)",
                control.accepted(Operation::Write) - accepted
            )
        }
    };
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&REFUSED),
        "the panic is the install's refusal"
    );

    assert_eq!(
        control.accepted(Operation::Write),
        accepted,
        "no driver call"
    );
    assert_eq!(control.events().len(), events, "the device saw nothing");
    assert_eq!(
        (guarded.first, guarded.checked),
        (None, 1),
        "the guard checked the write before the install panicked"
    );
    assert_eq!(volume.write_progress(set), Some(progress));
    assert_eq!(volume.write_outstanding(set), Some(0));
    assert_eq!(volume.tokens.iter().flatten().count(), mapped);
    assert_eq!(volume.table_report().pending, pending);
    let report = volume.report();
    assert_eq!(
        (report.writes_submitted, report.writes_refused),
        counters,
        "neither a submit nor a refusal was counted"
    );
    assert_eq!((volume.write_held, volume.unwound_writes), held);
    assert_eq!(
        pool.word(slot),
        planted,
        "the refused install wrote nothing"
    );

    // The word goes back to what the reservation left, so the fixture ends as an untouched one does.
    pool.edit_word(slot, |_| clean);
    volume.end_fill(set);
    drop(reservation);
}

/// A set's first submit on a slot whose count is already nonzero panics before the driver call: the device accepts no command, and the set's progress, the token map, the volume's counters and the slot's word stay as they were.
#[test]
fn a_first_submit_on_a_nonzero_count_panics_before_the_driver_call() {
    first_submit_panics_on(|current| current + word::REF);
}

/// The same when the slot's count is two.
#[test]
fn a_first_submit_on_a_count_of_two_panics_before_the_driver_call() {
    first_submit_panics_on(|current| current + 2 * word::REF);
}

/// The same when the slot's word names another incarnation than the set's object.
#[test]
fn a_first_submit_on_another_incarnation_panics_before_the_driver_call() {
    first_submit_panics_on(|current| {
        current & !word::INCARNATION | u64::from((current as u32).wrapping_add(1))
    });
}

/// The same when the slot's word holds a reserved bit, so it is malformed.
#[test]
fn a_first_submit_on_a_reserved_bit_panics_before_the_driver_call() {
    first_submit_panics_on(|current| current | (1 << 43));
}

/// `word::install` accepts a word that carries the recovered-origin marker, so the first submit returns.
#[test]
#[should_panic(expected = "that refuses the install")]
fn negative_control_a_word_the_install_accepts_fails_the_refusal_check() {
    first_submit_panics_on(|current| current | word::MARKER);
}

/// On an untouched word, the set's first command raises the slot's count from zero to one and changes nothing else in the word, and a second command submitted while the first is outstanding leaves the count at one. The terminals of that interval of two commands return the count to zero, and a third command then raises it to one again.
#[test]
fn the_first_command_installs_one_right_and_the_next_command_adds_none() {
    use super::volume_tests::BUFFER;
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (reservation, set) = write_set(&storage, &mut volume, 12);
    let slot = reservation.id().slot_index();
    let pool = storage.live_pool().expect("live");
    let clean = pool.word(slot);
    assert_eq!(word::refs(clean), 0);

    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let written = write(&mut volume, set, buffer, 0).map_err(|(_, refusal)| refusal);
    assert_eq!(written, Ok(BUFFER));
    assert_eq!(
        pool.word(slot),
        clean + word::REF,
        "the first command installed the set's one right and changed nothing else"
    );
    assert_eq!(volume.write_outstanding(set), Some(1));
    assert_eq!(control.accepted(Operation::Write), 1);
    assert_eq!(volume.tokens.iter().flatten().count(), 1);

    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let written = write(&mut volume, set, buffer, 4).map_err(|(_, refusal)| refusal);
    assert_eq!(written, Ok(BUFFER));
    assert_eq!(
        pool.word(slot),
        clean + word::REF,
        "a command submitted while another is outstanding installs nothing"
    );
    assert_eq!(volume.write_outstanding(set), Some(2));
    assert_eq!(control.accepted(Operation::Write), 2);
    assert_eq!(volume.tokens.iter().flatten().count(), 2);

    settle(&mut volume, &control);
    assert_eq!(volume.write_outstanding(set), Some(0));
    assert_eq!(
        pool.word(slot),
        clean,
        "the last terminal of an interval of two commands released the right"
    );
    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let written = write(&mut volume, set, buffer, 8).map_err(|(_, refusal)| refusal);
    assert_eq!(written, Ok(BUFFER));
    assert_eq!(
        pool.word(slot),
        clean + word::REF,
        "the next interval's first command installed the right from zero"
    );
    assert_eq!(volume.write_outstanding(set), Some(1));
    assert_eq!(control.accepted(Operation::Write), 3);
    settle(&mut volume, &control);
    assert_eq!(volume.write_outstanding(set), Some(0));
    assert_eq!(pool.word(slot), clean);
    volume.end_fill(set);
    drop(reservation);
}

/// Slot reuse tests whether the ended handle can write to the live set.
/// A write through the ended handle leaves the live set's progress, both reservation slot words, the write-set count, and the device's accepted-write count unchanged.
#[test]
fn a_write_through_an_ended_set_is_refused_closed_with_its_buffer() {
    use super::volume_tests::BUFFER;
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (first, ended) = write_set(&storage, &mut volume, 12);
    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let written = write(&mut volume, ended, buffer, 0).map_err(|(_, refusal)| refusal);
    assert_eq!(written, Ok(BUFFER), "the live set takes its write");
    settle(&mut volume, &control);
    volume.end_fill(ended);
    let (second, live) = write_set(&storage, &mut volume, 12);
    assert_eq!(live.slot, ended.slot, "the slot of the ended set");
    let pool = storage.live_pool().expect("live");
    let slots = [first.id().slot_index(), second.id().slot_index()];
    let standing = |volume: &TestVolume<'_, '_>| {
        (
            volume.write_progress(live),
            volume.write_sets(),
            control.accepted(Operation::Write),
            slots.map(|slot| pool.word(slot)),
        )
    };
    let before = standing(&volume);

    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let index = buffer.index();
    let refused = volume
        .write_at(ended, buffer, 0)
        .map_err(|(buffer, refusal)| (buffer.index(), refusal));
    assert_eq!(refused, Err((index, Refusal::Closed)));
    assert_eq!(standing(&volume), before);
    volume.end_fill(live);
    drop((first, second));
}

/// The set's extent starts on the volume's last payload unit and spans twelve, so its first segment ends past the volume.
/// The refusal returns the caller's buffer and leaves the slot's word, the set's progress and the device's accepted-write count unchanged.
#[test]
fn a_segment_that_ends_past_the_volume_is_refused_out_of_capacity_with_its_buffer() {
    use super::volume_tests::{ATTEMPT, ATTEMPT_SERIAL};
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (reservation, inside) = write_set(&storage, &mut volume, 12);
    volume.end_fill(inside);
    let last = storage.pool().descriptor().geometry.payload_units() - 1;
    let past = ExtentLocator::new(last, 12).expect("a locator");
    let set = volume
        .begin_fill(reservation.id(), past, 12, &ATTEMPT, ATTEMPT_SERIAL)
        .expect("a set");
    let pool = storage.live_pool().expect("live");
    let slot = reservation.id().slot_index();
    let standing = |volume: &TestVolume<'_, '_>| {
        (
            volume.write_progress(set),
            control.accepted(Operation::Write),
            pool.word(slot),
        )
    };
    let before = standing(&volume);

    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let index = buffer.index();
    let refused = volume
        .write_at(set, buffer, 0)
        .map_err(|(buffer, refusal)| (buffer.index(), refusal));
    assert_eq!(refused, Err((index, Refusal::OutOfCapacity)));
    assert_eq!(standing(&volume), before);
    volume.end_fill(set);
    drop(reservation);
}

/// A set's second interval: its first command ended, which released the set's right and left the word at a zero
/// count, so the next command finds nothing outstanding and installs the right again from zero.
#[test]
fn the_first_command_of_a_second_interval_installs_the_right_again_from_zero() {
    use super::volume_tests::BUFFER;
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (reservation, set) = write_set(&storage, &mut volume, 8);
    let slot = reservation.id().slot_index();
    let pool = storage.live_pool().expect("live");
    let clean = pool.word(slot);
    assert_eq!(word::refs(clean), 0);

    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let written = write(&mut volume, set, buffer, 0).map_err(|(_, refusal)| refusal);
    assert_eq!(written, Ok(BUFFER));
    assert_eq!(pool.word(slot), clean + word::REF);
    settle(&mut volume, &control);
    assert_eq!(volume.write_outstanding(set), Some(0));
    assert_eq!(
        pool.word(slot),
        clean,
        "the interval's last terminal released the right"
    );

    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let written = write(&mut volume, set, buffer, 4).map_err(|(_, refusal)| refusal);
    assert_eq!(written, Ok(BUFFER));
    assert_eq!(
        pool.word(slot),
        clean + word::REF,
        "the second interval's first command installed the right from zero"
    );
    assert_eq!(volume.write_outstanding(set), Some(1));
    assert_eq!(control.accepted(Operation::Write), 2);
    settle(&mut volume, &control);
    assert_eq!(volume.write_outstanding(set), Some(0));
    assert_eq!(pool.word(slot), clean);
    volume.end_fill(set);
    drop(reservation);
}

/// A count planted between two intervals: the first interval's command ended and released the right, the word then
/// gains a count, and the second interval's first submit panics before the driver call, after the write guard
/// checked it, with the word as planted and the set's progress, the token map, the pending count and the volume's
/// counters as they were.
#[test]
fn a_first_submit_of_a_second_interval_on_a_nonzero_count_panics_before_the_driver_call() {
    submit_panics_over(8, 1, &|current| current + word::REF);
}

/// One fill record and depth 8 give nine set slots. Eight fills that submitted nothing and fill A, which ended
/// with one write, fill them, so fill B's first receive reclaims. With A's write held at the device, the reclaim
/// leaves two sets in the array, where the control leaves one. Once A's write and the write of B's tail segment
/// have reached their terminals, A's slot counts no right and B's counts one, one set remains, and B's progress
/// holds the units of its tail segment as completed and those of its head segment as outstanding. With A's write
/// completed before A ended, the control, the reclaim takes all nine sets.
#[test]
fn a_full_array_reclaims_around_an_ended_fill_whose_write_is_at_the_device() {
    for held in [true, false] {
        reclaims_around(held, 1 + u32::from(held));
    }
}

/// Runs the scenario with A's write held at the device or completed before A ends, as `held` says, and checks that
/// fill B's first receive leaves `sets` write sets in the array.
fn reclaims_around(held: bool, sets: u32) {
    use super::super::volume_fixture::BUFFER;
    let storage = wide(1, 8);
    let buffers = super::super::volume_fixture::arena();
    let mut dev = Device::new(&storage, &buffers);
    for n in 0..u32::from(DEPTH) {
        let mut idle = reserve(&storage, &key(1), 0, 100).unwrap();
        assert_eq!(
            idle.receive(&mut dev.volume, &[n as u8; 10], &mut ample_io()),
            Ok(10),
            "held {held}: fill {n}"
        );
        idle.abort();
        service(&storage);
    }
    assert_eq!(dev.volume.write_sets(), u32::from(DEPTH), "held {held}");
    assert_eq!(
        write_tokens(&dev.control),
        [],
        "held {held}: the eight fills submitted nothing"
    );

    let mut a = reserve(&storage, &key(1), 4, 100).unwrap();
    let a_slot = a.id().slot_index();
    assert_eq!(
        a.receive(&mut dev.volume, &bytes(104, 1), &mut ample_io()),
        Ok(104)
    );
    let a_writes = write_tokens(&dev.control);
    let [a_write] = a_writes[..] else {
        panic!("held {held}: fill A submits one write, not {a_writes:?}");
    };
    assert_eq!(
        (
            a.progress(&dev.volume).outstanding_commands,
            refs(&storage, a_slot)
        ),
        (1, 1),
        "held {held}: A's write is outstanding under the set's one right"
    );
    if held {
        dev.control.hold(a_write);
    } else {
        settle(&mut dev.volume, &dev.control);
    }
    a.abort();
    service(&storage);
    assert_eq!(
        (dev.control.outstanding(), refs(&storage, a_slot)),
        (usize::from(held), usize::from(held)),
        "held {held}: A's write is at the device and its right counted only when the write is held"
    );
    assert_eq!(
        dev.volume.write_sets(),
        u32::from(DEPTH) + 1,
        "held {held}: the array is full, and A's set stays whether or not its write reached its terminal"
    );

    let len = BUFFER as usize + 100;
    let mut b = reserve(&storage, &key(2), 4, len - 4).unwrap();
    let b_slot = b.id().slot_index();
    assert_ne!(a_slot, b_slot, "held {held}");
    assert_eq!(
        b.receive(&mut dev.volume, &bytes(len, 2), &mut ample_io()),
        Ok(len)
    );
    assert_eq!(
        dev.volume.write_sets(),
        sets,
        "held {held}: the reclaim takes every ended set with nothing outstanding and no other"
    );
    let tokens = write_tokens(&dev.control);
    let [first, b_tail, b_head] = tokens[..] else {
        panic!("held {held}: fill B submits two writes after A's one, not {tokens:?}");
    };
    assert_eq!(first, a_write, "held {held}");
    assert_ne!(b_tail, a_write);
    let submitted = b.progress(&dev.volume);
    assert_eq!(
        (
            submitted.submitted_units,
            submitted.completed_units,
            submitted.outstanding_commands
        ),
        (submitted.len_units, 0, 2),
        "held {held}"
    );
    // The fill keeps its first segment's buffer for the header until its last byte, so the segment past it
    // is submitted first.
    let tail_units = submitted.len_units - BUFFER / IO_UNIT as u32;
    assert_eq!(
        (submitted.len_units, tail_units),
        (5, 1),
        "held {held}: B's record is a head segment of four units and a tail segment of one"
    );
    dev.control.hold(b_tail);
    dev.control.hold(b_head);
    assert_eq!(refs(&storage, b_slot), 1, "held {held}");

    // The terminal of B's tail segment and, when A's write was held, A's late terminal.
    if held {
        dev.control.release(a_write);
    }
    dev.control.release(b_tail);
    let mut out = Vec::with_capacity(16);
    for _ in 0..16 {
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    assert_eq!(dev.control.outstanding(), 1, "held {held}");
    assert_eq!(
        (refs(&storage, a_slot), refs(&storage, b_slot)),
        (0, 1),
        "held {held}: A's terminal releases A's right and leaves B's"
    );
    assert_eq!(dev.volume.write_sets(), 1, "held {held}");
    let progress = b.progress(&dev.volume);
    assert_eq!(
        (
            progress.completed_units,
            progress.outstanding_units,
            progress.outstanding_commands,
            progress.failed
        ),
        (tail_units, BUFFER / IO_UNIT as u32, 1, false),
        "held {held}: B completes its own terminal's units alone"
    );
    assert!(!b.is_ready(&dev.volume), "held {held}");

    dev.control.release(b_head);
    settle(&mut dev.volume, &dev.control);
    assert!(b.is_ready(&dev.volume), "held {held}");
    assert_eq!(refs(&storage, b_slot), 0, "held {held}");
    b.abort();
    service(&storage);
    assert_eq!(
        dev.volume.write_sets(),
        1,
        "held {held}: B ended with nothing outstanding, so its set waits for the next full array"
    );
    assert_eq!(
        (refs(&storage, a_slot), refs(&storage, b_slot)),
        (0, 0),
        "held {held}"
    );
}

/// A's write completes before B's first receive, so `begin_fill` reclaims A's set. The assertion expects both sets
/// to remain, as they do when A's write is held.
#[test]
#[should_panic(expected = "the reclaim takes every ended set with nothing outstanding")]
fn negative_control_a_reclaimed_set_whose_write_the_check_holds_fails_the_set_count() {
    reclaims_around(false, 2);
}

/// Payload units of the held-write scenario's volume: the neighbour's one, fill A's nine, three reservations of
/// two and the volume's clean reserve of one. The reservations beside fill A's extent therefore end for want of
/// units. Seven units are free outside fill A's extent, fewer than fill B's nine with the reserve's one, so a grant
/// to fill B takes units of fill A's extent; the allocator places it at the start of the one free run, which is
/// fill A's first unit.
const UNITS: usize = 1 + 9 + 3 * 2 + 1;

/// The byte `key` builds fill A's key from; a refill under that key is the same-key case.
const A_KEY: u8 = 1;

/// The neighbour's cache version. It is nonzero, so a member entry that carries it holds no value a slot's return
/// clears to.
const NEAR_VERSION: CacheVersion = CacheVersion(0x5EED);

/// The cache version of fill A and of fill B. It is nonzero and differs from the neighbour's, so fill B's member
/// entry carries neither the value a slot's return clears to nor the neighbour's. The two fills share it, so under
/// fill A's key the stale header differs from fill B's identity in its allocation alone.
const FILL_VERSION: CacheVersion = CacheVersion(0xB5EED);

/// The bytes of its last unit that a record of fill A's size occupies, as a member entry's byte tail holds them:
/// the record's 132 header bytes and its payload of two buffers and 100 bytes, 32,868 bytes, end 232 bytes past
/// eight whole units.
const TAIL: u16 = 232;

/// The count of a slot that a lease publication with no follower published, while its publisher holds the lease:
/// the anchor's right and the publisher's. The scenario holds the neighbour's lease and fill B's to its end, and
/// every lease a lookup or a read takes beside them is returned before a count is read.
const PUBLISHED: usize = 2;

/// A snapshot's phase, as a refused lookup names it: ahead of the first terminal behind the fill's end.
const AHEAD: &str = "ahead of the terminals";

/// The phase behind the faulted sibling's terminal, where it follows the fill's end.
const FAILED_SIBLING: &str = "behind the failed sibling's terminal";

/// The phase behind the unfaulted sibling's terminal, where it follows the fill's end.
const WRITTEN_SIBLING: &str = "behind the written sibling's terminal";

/// The phase behind both siblings' terminals, where one poll of the volume applies them behind the fill's end.
const ONE_POLL: &str = "behind the siblings' terminals of one poll";

/// The phase behind the service after the late terminal.
const SERVED: &str = "behind the service";

/// The phase behind the refill.
const REFILLED: &str = "behind the refill";

/// The failed status the scenario injects, of a payload command's terminal and of the late terminal's failed arm.
const EIO: DeviceStatus = DeviceStatus::Kernel(-libc::EIO);

/// The pair of hash keys a run installs, named by the slot layout it gives. The pool's eight slots are two
/// placement windows of [`WINDOW`] slots, and a keyed reservation takes the lowest free slot of the window its
/// key's fingerprint names. The keyed hash therefore decides whether fill A's slot is the one behind the
/// neighbour's and whether a refill under another key takes fill A's slot again. Each pair fixes one layout. The
/// scenario's premises on it are three: where fill A's slot lies against the neighbour's, whether fill B takes
/// fill A's slot again, and that the neighbour's slot lies below fill B's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// The neighbour's key, fill A's key and the other key name one window: fill A's slot is the one behind the
    /// neighbour's, and fill B takes fill A's slot again under either key.
    Shared,
    /// Fill A's key names one window and the neighbour's key and the other key name the other: the neighbour's
    /// slot lies outside fill A's window, and fill B under the other key takes a slot of the neighbour's window,
    /// which leaves fill A's slot free. Under fill A's key fill B takes fill A's slot again.
    Apart,
}

impl Layout {
    /// The layout's pair of hash keys.
    fn hash_keys(self) -> (u64, u64) {
        match self {
            Self::Shared => (0x5EED_0008, 0x5EED_1008),
            Self::Apart => (0x5EED_0000, 0x5EED_1000),
        }
    }
}

/// Runs `case` under each layout. A case that fails unwinds through a guard that names its layout on the error
/// stream, so the failure of a test that runs both layouts names the one it failed under.
fn under_each_layout(case: impl Fn(Layout)) {
    /// Names its layout when an unwind drops it.
    struct Named(Layout);

    impl Drop for Named {
        fn drop(&mut self) {
            if std::thread::panicking() {
                eprintln!("the failing case ran under {:?}", self.0);
            }
        }
    }

    for layout in [Layout::Shared, Layout::Apart] {
        let _named = Named(layout);
        case(layout);
    }
}

/// How fill A's held write ends at its late terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Late {
    /// The hold ends and the command executes on the range it submitted.
    Written,
    /// The command is first given the injected failed status and moves no byte.
    Failed,
    /// A control: the command is first given a misdirection ([`Fault::MisdirectedWrite`]). The device then lands
    /// the command's bytes on the equal-length range next behind the command's own, which lies inside fill A's
    /// extent, leaves the command's own range holding what it held and reports the write complete.
    OffRange,
}

/// When the terminals of fill A's two payload commands, the siblings of the held one, reach the volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sibling {
    /// Before the owner aborts the fill, so the held command alone is outstanding at the abort.
    BeforeEnd,
    /// Behind the abort: both payload commands are held with the header's until the fill has ended and are then
    /// released one at a time, the faulted one first, so a failed and then a written terminal reach the set of an
    /// ended fill while the header's command is still at the device. Where the faulted command's delivery changed
    /// the slot's count or the volume's write sets, the unfaulted command stays held.
    AfterEnd,
    /// Behind the abort and the first service pass: the payload commands are held as under [`Sibling::AfterEnd`]
    /// until service has passed over the ended fill's slot once, so their terminals reach the set of a fill whose
    /// slot a service pass has held. A second service pass runs behind them. Where that first pass did not hold
    /// the slot, the payload commands stay held and no second pass runs.
    AfterService,
    /// Behind the abort, as under [`Sibling::AfterEnd`], with both payload commands released together: one step of
    /// the device posts both terminals, in an order the scenario neither sets nor reads, and one poll of the volume
    /// applies a failed and a written terminal to the set of an ended fill.
    OnePollAfterEnd,
    /// Behind the abort and the first service pass, as under [`Sibling::AfterService`], with both payload commands
    /// released together as under [`Sibling::OnePollAfterEnd`].
    OnePollAfterService,
}

/// How far a run goes and which state a negative control plants in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Kept,
    /// Steps 1 to 8: the recorded attempt also lands again on the reused extent.
    Landing,
    /// In steps 1 to 8, the repeated attempt writes only the payload.
    PayloadLanding,
    /// A control: the slot's count is set to zero while the held command is outstanding.
    ZeroCount,
    /// A control: behind the abort the slot is given one right beside the held command's. The scenario takes it away
    /// behind its reading ahead of the first delivery of siblings' terminals and ahead of that delivery, so the count
    /// differs across the delivery and reads one behind it.
    ExtraRight,
    /// A control: the failed status is scripted for the payload command whose terminal the scenario expects
    /// written. The scenario expects the two statuses the device then delivers, each under the other command's token.
    CrossedStatus,
    /// A control: the volume reads a clock whose every reading is untrusted, under which a publication binds an
    /// absent portable expiry pair.
    UntrustedClock,
    /// A control: steps 1 to 8, where the read after the landing expects the stale image's identity, as an index
    /// entry naming fill A would.
    StaleIdentity,
    /// A control: behind the service after the late terminal the neighbour's byte tail is changed by hand, a field
    /// of its entry that a capture copies and that no other reading of the snapshot holds.
    TailChanged,
    /// A control: behind that service a lookup proves fill A's key absent, and an index pair for the key that names
    /// fill A's ended allocation is then planted by hand, so the lookup of the key in the next snapshot is refused
    /// and proves no absence. The run ends behind that snapshot.
    StalePair,
}

impl Mode {
    fn sound(self) -> bool {
        match self {
            Self::Landing
            | Self::PayloadLanding
            | Self::ZeroCount
            | Self::UntrustedClock
            | Self::StaleIdentity => true,
            Self::Kept
            | Self::ExtraRight
            | Self::CrossedStatus
            | Self::TailChanged
            | Self::StalePair => false,
        }
    }
}

/// A storage service pass: the obligations it returned and the slots it held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pass {
    returned: usize,
    held: usize,
}

/// One reading of the hold between the abort and the reservations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// A storage service pass.
    Pass(Pass),
    /// One step of the device behind the fill's end, which delivered one sibling's terminal or, under the one-poll
    /// cases, both: the slot's count and the volume's write sets as the scenario read them ahead of the step and
    /// behind it.
    Delivered {
        prior: (usize, u32),
        behind: (usize, u32),
    },
}

/// The counts of a kept hold: the slot's count ahead of the abort and after the reservations, and the volume's
/// write sets.
const KEPT: ([usize; 2], u32) = ([1, 1], 1);

/// The service pass of a kept hold: it returned nothing and held the slot whose write is at the device.
const HELD: Reading = Reading::Pass(Pass {
    returned: 0,
    held: 1,
});

/// The reading of a delivery of siblings' terminals of a kept hold: ahead of the delivery and behind it the slot
/// counts one right and the volume keeps the fill's write set.
const UNRELEASED: Reading = Reading::Delivered {
    prior: (1, 1),
    behind: (1, 1),
};

/// The service pass that returns a slot: one obligation returned and no slot held.
const RETURNED: Pass = Pass {
    returned: 1,
    held: 0,
};

/// The readings of a freed slot: the service pass after the terminal, which returned the slot and held none, and
/// the slot's state.
const FREED: (Pass, SlotState) = (RETURNED, SlotState::Free);

/// What the scenario read while fill A's header write was held.
struct Hold {
    /// The slot's count ahead of the abort, with the held command outstanding, and again after the abort, the
    /// service and the reservations. The siblings' terminals precede the first reading under
    /// [`Sibling::BeforeEnd`] and lie between the two under every other case, with two exceptions. Under
    /// [`Sibling::AfterService`] and [`Sibling::OnePollAfterService`], where the first service pass broke the
    /// hold, both siblings stay held through the second reading. Under [`Sibling::AfterEnd`] and
    /// [`Sibling::AfterService`], which deliver the siblings' terminals one at a time, where the faulted
    /// sibling's delivery changed the count or the write sets, the unfaulted sibling stays held through it.
    count: [usize; 2],
    /// The volume's write sets after the abort, the service and the reservations.
    sets: u32,
    /// The readings between the abort and the reservations, in the order the scenario took them: each service
    /// pass, and each delivery of siblings' terminals behind the fill's end. [`Sibling::BeforeEnd`] orders one
    /// pass, [`Sibling::AfterEnd`] the two terminals and a pass, and [`Sibling::AfterService`] a pass, the two
    /// terminals and a second pass; the one-poll cases order the two terminals' one delivery where their
    /// counterparts order two. Where that first pass broke the hold it is the one reading, and the siblings stay
    /// held. A delivery that changed the slot's count or the volume's write sets is the last delivery read: where
    /// the case orders a sibling behind it, that sibling stays held.
    order: Vec<Reading>,
    /// Reservations the storage granted before it refused one.
    granted: usize,
    /// Why the storage refused that one.
    refusal: ReserveError,
    /// The bytes the pool ledger's raw partition counts free at that refusal.
    free: usize,
    /// The bytes of fill A's extent.
    extent: usize,
    /// Whether a granted reservation shares a unit with fill A's extent.
    overlap: bool,
}

impl Hold {
    /// Whether the readings show the hold kept, so that the held command's terminal finds the right it releases
    /// and the write set it ends.
    fn kept(&self) -> bool {
        (self.count, self.sets) == KEPT
            && (self.order.iter()).all(|reading| [HELD, UNRELEASED].contains(reading))
            && !self.overlap
    }
}

/// One member slot as the snapshot's hold of the pool gate reads it.
#[derive(Debug, PartialEq, Eq)]
struct Member {
    /// The slot's state and incarnation.
    identity: (SlotState, u32),
    /// The entry a capture would copy for the slot, built by `Pool::capture_entry`: the extents as the locator's
    /// bits or the block prefix, the stored key, the allocation, which names the slot, the session, the version,
    /// the portable expiry's deadline and lifetime, and the byte tail.
    entry: CaptureEntry,
}

/// What a recovery reads: the media, the index shard's words and the pool's membership.
struct Snapshot {
    /// The snapshot's phase, as a refused lookup and the window of a judgment name it.
    phase: &'static str,
    /// Every byte of the media.
    media: Vec<u8>,
    /// The index shard's sequence word and its count of visible keys.
    index: (u64, usize),
    /// What a lookup of the neighbour's key, of fill A's key and of the other key answers: the allocation of the
    /// lease it grants, or none where it proves that the key has no object (`LookupError::Missing`). Any other
    /// refusal proves neither, and the snapshot fails on it with its phase and the probed key.
    bindings: [Option<AllocationId>; 3],
    /// Each member slot, by its nonzero step word, as one short hold of the pool gate reads it.
    entries: Vec<Member>,
    /// Each slot's membership step word.
    steps: Vec<u64>,
    /// The member count, the count of the members' extent rows and the last insert step.
    counts: [u64; 3],
}

/// One delivery behind the fill's end: one terminal or, under the one-poll cases, the siblings' two terminals that
/// one poll of the volume applied, of which the written one's command and attempt stand here.
struct Terminal {
    /// The byte range on the media that the delivery's command submitted, the written sibling's where one poll
    /// applied both siblings' terminals, read from the device's capture of the commands it accepted, with the
    /// command's token.
    submitted: Range<usize>,
    /// The write attempt the device recorded for that command, of a delivery with a written terminal. A delivery
    /// of one terminal of the injected failed status has none.
    attempt: Option<Attempt>,
    /// What a recovery reads behind the delivery: behind the step of the device that delivered the siblings' one
    /// terminal or two, and for the late terminal behind the service after it.
    recovery: Snapshot,
}

/// What the scenario read from the late terminal to the service behind it, with what a recovery reads from the
/// first terminal behind the fill's end on.
struct Ended {
    /// The slot's count behind the late terminal, with no command left at the device.
    count: usize,
    /// The volume's write sets at that reading.
    sets: u32,
    /// The service pass after the terminal.
    pass: Pass,
    /// The slot's state after that service.
    state: SlotState,
    /// The pool ledger's two partitions before fill A and after that service.
    ledger: [(RawPartition, SlotPartition); 2],
    /// What a recovery reads ahead of the first terminal behind the fill's end.
    before: Snapshot,
    /// The siblings' terminals where they follow the fill's end, in the order they reached the volume: the faulted
    /// sibling's and then the unfaulted sibling's under [`Sibling::AfterEnd`] and [`Sibling::AfterService`], the
    /// two as one delivery under the one-poll cases, and none under [`Sibling::BeforeEnd`].
    siblings: Vec<Terminal>,
    /// The late terminal, the last behind the fill's end.
    late: Terminal,
    /// The metadata region's byte range on the media.
    metadata: Range<usize>,
    /// The neighbour extent's byte range on the media.
    neighbour: Range<usize>,
    /// The neighbour's allocation.
    near_id: AllocationId,
    /// Fill A's extent uses `(first unit, unit count)`.
    holds: (Vec<(u64, u64)>, u64),
    kept_units: u64,
}

impl Ended {
    /// The deliveries behind the fill's end in the order they reached the volume: the siblings' terminals, one at
    /// a time or both as one delivery, then the late terminal.
    fn terminals(&self) -> impl Iterator<Item = &Terminal> {
        self.siblings.iter().chain([&self.late])
    }

    /// The snapshots of what a recovery reads in the order the scenario took them: the one ahead of the first
    /// delivery, then the one behind each delivery.
    fn snapshots(&self) -> impl Iterator<Item = &Snapshot> {
        [&self.before]
            .into_iter()
            .chain(self.terminals().map(|terminal| &terminal.recovery))
    }

    /// Each window the judges walk, in the walk's order: the phases of the snapshots it runs from and to, and
    /// whether its delivery recorded a write attempt. The list is read from [`windows`](Self::windows), the judges'
    /// own walk, so a test's premise on it states the windows its judgments read: a window that the walk leaves
    /// out, repeats or pairs with another snapshot changes the list.
    fn judged(&self) -> Vec<(&'static str, &'static str, bool)> {
        (self.windows())
            .map(|(_, before, terminal)| {
                let attempted = terminal.attempt.is_some();
                (before.phase, terminal.recovery.phase, attempted)
            })
            .collect()
    }

    /// Each delivery with the snapshot ahead of it and the name of its window, which runs from that snapshot to
    /// the delivery's own.
    fn windows(&self) -> impl Iterator<Item = (String, &Snapshot, &Terminal)> {
        (self.terminals().zip(self.snapshots())).map(|(terminal, before)| {
            let (from, to) = (before.phase, terminal.recovery.phase);
            let window = format!("from the snapshot {from} to the snapshot {to}");
            (window, before, terminal)
        })
    }
}

struct Landing {
    /// `landed_at` pairs the attempt's offset within the extent with the number of payload bytes preceding that offset.
    landed_at: (usize, usize),
    /// How the read of fill B's object ended, and the count of payload bytes it delivered: the read through a
    /// duplicate of the lease fill B's publication returned, or the stale-identity control's raw read.
    read: (ReadStatus, usize),
    /// The same for the keyed read, a fresh lookup of the refill's key and the read of the object it finds, or
    /// the volume's refusal ahead of the device read. The stale-identity control takes none.
    keyed: Option<Result<(ReadStatus, usize), KeyReadError>>,
    /// How the neighbour's read ended, and whether it delivered the neighbour's payload.
    neighbour: (ReadStatus, bool),
    /// The held slots whose extent shares a byte with the reused extent, read from the slot table.
    holders: Vec<AllocationId>,
    /// Fill B's allocation.
    owner: AllocationId,
    /// The allocation word the stale image's header names, fill A's.
    stale: u64,
}

/// The readings of one run. The scenario ends at the hold when those readings show it broken, since the held
/// command's terminal would then release a right the slot no longer counts or find no write set to end. It ends
/// at the service after the terminal when that service leaves the slot held or the partitions short of their
/// reading before the fill, since fill B then has no freed extent to take. The stale-pair control's run returns no readings: it fails at the snapshot behind
/// its plant, or behind that snapshot where it returned.
struct Run {
    hold: Hold,
    /// The readings from the late terminal on, of a run whose hold kept.
    ended: Option<Ended>,
    /// The readings behind the stale landing, of a written arm whose terminal released the right and whose slot
    /// the service behind it returned with its extent.
    landing: Option<Landing>,
}

/// Runs the held-write scenario on one storage of eight slots and [`UNITS`] payload units and one simulated device
/// that records its write attempts once the volume is bootstrapped, with the late terminal `late` names and fill B
/// under the key `refill`, and returns its readings. The storage's keyed hash is `layout`'s fixed pair, installed
/// ahead of the device and of the first publication. Fill A's key is `key(A_KEY)`. `sibling` says whether the
/// terminals of fill A's two payload commands precede the fill's end or follow it, and `mode` whether step 8 runs
/// and which state a negative control plants. Wherever the scenario reads the count of fill A's slot it asserts
/// that the neighbour's slot counts [`PUBLISHED`] rights, and behind the refill's reads that fill B's slot counts
/// as many. The steps:
/// 1. One neighbour object is published, under the cache version [`NEAR_VERSION`].
/// 2. Fill A receives its whole payload and submits its record as three write commands, whose submitted ranges
///    the scenario reads from the device's capture. A payload command is given a failed status and the command
///    that writes the header at the extent's first byte is held. Under [`Sibling::BeforeEnd`] the device is
///    stepped until the held command alone is outstanding; under every other case both payload commands are held
///    as well, so all three stay outstanding.
/// 3. The owner aborts the fill. Where the payload commands are held, a snapshot of what a recovery reads is taken
///    and the payload commands are released: one at a time, the faulted one first, with one step of the device
///    behind each release, which delivers that command's terminal alone to the set of an ended fill; or, under the
///    one-poll cases, together, with one step of the device, whose one poll of the volume applies both terminals.
///    Each such step is one controller round, and its terminals reach the volume in it because the round runs the
///    disk tick ahead of the volume poll, the order [`deliver`] states; under a round that polls first they reach
///    the volume a step later and the step's premise fails. Behind each such step the scenario reads the slot's
///    count, the volume's write sets and a snapshot. The held command is then alone outstanding: ahead of the
///    service under [`Sibling::AfterEnd`] and [`Sibling::OnePollAfterEnd`], and under [`Sibling::AfterService`]
///    and [`Sibling::OnePollAfterService`] behind a first service pass and ahead of a second, where that first
///    pass returned nothing and held the slot; a first pass that reports anything else leaves the payload
///    commands held and is the one pass ahead of the reservations. A delivery behind which the slot's count or
///    the volume's write sets differ from their reading ahead of it broke the hold: it is the last delivery, a
///    sibling the case orders behind it stays held, and the deliveries' readings end at it, which names it.
///    Service runs, and reservations are taken until the storage refuses one. Where the readings show the hold
///    kept, the reservations are then cancelled, which returns their extents; a run whose hold broke returns its
///    readings here and cancels none.
/// 4. Under [`Sibling::BeforeEnd`], a snapshot of what a recovery reads.
/// 5. The late terminal: the hold ends and the command executes, or it is first given a failed status and moves no
///    byte, or under [`Late::OffRange`] it is first given a misdirection and lands off its range.
/// 6. Behind the late terminal, with no command left at the device: the count, the write sets, the service behind
///    the terminal, which is the run's second service pass and its third under [`Sibling::AfterService`] and
///    [`Sibling::OnePollAfterService`], the ledger and a snapshot. The stale-pair control plants its pair ahead
///    of that snapshot, behind a lookup that proves fill A's key absent, and its run fails behind the snapshot
///    where the snapshot returns.
/// 7. The fill service runs over a fill table whose two departed records are the neighbour's and fill A's, and
///    releases both. Fill B of A's size takes A's extent under fill A's cache version, [`FILL_VERSION`], is published
///    and reads back its own bytes through a duplicate of the lease its publication returned. The snapshot behind
///    the refill reads two visible keys, the bindings of the three probed keys (the refill's key bound to fill B,
///    the neighbour's key to the neighbour, and the remaining probed key to no object) and the membership: the
///    neighbour's member as it stood, fill B's member entry, fill B's step word and the counts. A keyed read of
///    the refill's key then delivers fill B's own bytes. The scenario judges these in place.
/// 8. In the written arm, under [`Mode::Landing`] and [`Mode::StaleIdentity`], the attempt the device recorded for
///    the held command lands on the media again. Under [`Mode::Landing`] fill B's object is then read by its key
///    and through a duplicate of its lease; under [`Mode::StaleIdentity`] one raw read that expects the stale
///    identity takes the place of both. The neighbour is read last.
fn held_write(layout: Layout, late: Late, refill: Key, sibling: Sibling, mode: Mode) -> Run {
    use super::super::volume_fixture::BUFFER;
    /// The fault that gives a command the injected failed status.
    const FAILED: Fault = Fault::Status(EIO);

    let mut storage = wide_over(4, 8, UNITS);
    // The index holds no key yet, so the fixed pair places every key of the run.
    let (k0, k1) = layout.hash_keys();
    storage.install_hasher(KeyHasher::with_key_pair(k0, k1));
    let storage = storage;
    let buffers = arena_with(4, 5);
    let mut dev = match mode {
        Mode::UntrustedClock => Device::clocked(&storage, &buffers, ScriptedClock::untrusted()),
        _ => Device::new(&storage, &buffers),
    };
    dev.control.record_attempts();
    let pool = storage.live_pool().expect("live");
    // The keys whose bindings a snapshot reads: the neighbour's, fill A's, and the refill's where it is another
    // key than fill A's, else a third key that nothing is published under.
    let other = if refill == key(A_KEY) { key(2) } else { refill };
    let keys = [key(9), key(A_KEY), other];
    // Each probed key as a refused lookup names it.
    let third = if refill == key(A_KEY) {
        "the unpublished key"
    } else {
        "the refill's key"
    };
    let probes = ["the neighbour's key", "fill A's key", third];
    let snapshot = |dev: &Device<'_, '_>, phase: &'static str| {
        let shard = storage.shard_report(ShardIndex(0)).expect("a shard");
        let steps: Vec<u64> = (pool.steps().iter())
            .map(|step| step.load(Ordering::Relaxed))
            .collect();
        // One short hold of the pool gate copies the members: no capture is open, and the copy is the one a
        // capture's walk makes for a member under that gate. The hold ends ahead of the lookups.
        let mut access = (pool.try_lock_quiet()).expect("premise: the pool gate is open");
        let mut tables = access.tables();
        let entries = (steps.iter().enumerate())
            .filter(|(_, step)| **step != 0)
            .map(|(slot, _)| Member {
                identity: pool.gate_state(slot),
                entry: (pool.capture_entry(&mut tables, slot))
                    .expect("premise: a member's entry is copied")
                    .0,
            })
            .collect();
        access.release();
        let mut reader = storage.register().expect("a registration");
        Snapshot {
            phase,
            media: dev.control.device(0, MEDIA as usize),
            index: (shard.sequence, shard.visible),
            bindings: std::array::from_fn(|probe| {
                match lookup(&mut reader, &keys[probe], RETRIES) {
                    Ok(lease) => Some(lease.id()),
                    Err(LookupError::Missing) => None,
                    Err(refusal) => panic!(
                        "the snapshot {phase}: the lookup of {} was refused {refusal:?}, which grants no lease and \
                         proves no absence, so the snapshot has no binding to read for the key",
                        probes[probe]
                    ),
                }
            }),
            entries,
            steps,
            counts: [
                pool.eligible.load(Ordering::Relaxed) as u64,
                pool.member_rows.load(Ordering::Relaxed),
                pool.insert_step.load(Ordering::Relaxed),
            ],
        }
    };
    let on_device = |locator: ExtentLocator| {
        let start = device_byte(&storage, locator);
        start..start + locator.len_units() as usize * IO_UNIT
    };
    let of_slot = |slot: usize| on_device(pool.records()[slot].locator());

    // Step 1. The neighbour is published under its own cache version.
    let near_payload = bytes(300, 9);
    let mut fill = reserve_at(&storage, &key(9), NEAR_VERSION, 4, near_payload.len() - 4)
        .expect("premise: the neighbour's reservation");
    dev.fill(&mut fill, &near_payload);
    let neighbour = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .expect("premise: the neighbour is published");
    let near_slot = neighbour.id().slot_index();
    // Asserts that each of `slots`, published with its publisher's lease held, counts that publication's rights.
    let counts_published = |slots: &[usize], at: &str| {
        let counts: Vec<usize> = slots.iter().map(|slot| pool.refs(*slot)).collect();
        assert!(
            counts.iter().all(|count| *count == PUBLISHED),
            "{at} a published slot whose publisher holds its lease counts {counts:?}, another number of rights than \
             its anchor's and its publisher's"
        );
    };
    let before_fill = partition(&storage);

    // Step 2.
    let len = 2 * BUFFER as usize + 100;
    let stale_payload = bytes(len, 1);
    let mut a = reserve_at(&storage, &key(A_KEY), FILL_VERSION, 4, len - 4)
        .expect("premise: fill A's reservation");
    let (slot, stale) = (a.id().slot_index(), a.id().record_tag());
    let placed = match layout {
        Layout::Shared => slot == near_slot + 1,
        Layout::Apart => slot / WINDOW != near_slot / WINDOW,
    };
    assert!(
        placed,
        "premise: the layout's hash keys place fill A's slot behind the neighbour's, or outside the neighbour's \
         window"
    );
    let extent = of_slot(slot);
    // The locator of fill A's extent, which a member entry of the slot that takes the extent again holds.
    let a_locator = pool.records()[slot].locator();
    assert_eq!(
        a.receive(&mut dev.volume, &stale_payload, &mut ample_io()),
        Ok(len),
        "premise: fill A takes its whole payload"
    );
    let commands = commands_on(&dev.control.capture(), &extent);
    let [
        (faulted, ref faulted_range),
        (plain, ref plain_range),
        (header, ref header_range),
    ] = commands[..]
    else {
        panic!("premise: fill A's record is three write commands, not {commands:?}");
    };
    assert!(
        header_range.start == extent.start
            && extent.start < faulted_range.start
            && extent.start < plain_range.start,
        "premise: the last command writes the header at the extent's first byte"
    );
    let sound = mode.sound();
    if !sound {
        let failing = if mode == Mode::CrossedStatus {
            plain
        } else {
            faulted
        };
        dev.control.fault(failing, FAILED);
    }
    dev.control.hold(header);
    // Where the case puts the payload commands' terminals: behind the fill's end or ahead of it, behind a first
    // service pass or ahead of the one pass, and both in one poll of the volume or one at a time.
    let (behind, through_service, one_poll) = match sibling {
        Sibling::BeforeEnd => (false, false, false),
        Sibling::AfterEnd => (true, false, false),
        Sibling::AfterService => (true, true, false),
        Sibling::OnePollAfterEnd => (true, false, true),
        Sibling::OnePollAfterService => (true, true, true),
    };
    if behind {
        dev.control.hold(faulted);
        dev.control.hold(plain);
    }
    // The commands at the device when the owner aborts: the held one, and beside it the two payload commands where
    // their terminals are to follow the fill's end.
    let at_abort = if behind { 3 } else { 1 };
    // The volume's report, the count of the device's recorded attempts and the length of its capture with the fault
    // and the holds scripted, ahead of the first step behind them.
    let (scripted_at, recorded_at_script) = (dev.volume.report(), dev.control.attempts().len());
    let captured_at_script = dev.control.capture().events.len();
    // The payload commands' two completions as the device delivers them: the injected failed status under the
    // faulted command's token and the whole write under the unfaulted command's. The two commands differ in length,
    // so the crossed control expects the other command's whole write, the one the device delivers in that run: the
    // expected statuses are then the delivered ones and their tokens alone are crossed.
    let faulted_status = match sound {
        true => DeviceStatus::Kernel(faulted_range.len() as i32),
        false => EIO,
    };
    let written_len = match mode {
        Mode::CrossedStatus => faulted_range.len(),
        _ => plain_range.len(),
    };
    let sibling_statuses = [
        (faulted, faulted_status),
        (plain, DeviceStatus::Kernel(written_len as i32)),
    ];
    let mut out = Vec::with_capacity(16);
    for _ in 0..64 {
        if a.progress(&dev.volume).outstanding_commands == at_abort {
            break;
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    let progress = a.progress(&dev.volume);
    assert_eq!(
        (
            progress.outstanding_commands,
            progress.failed,
            dev.control.outstanding()
        ),
        (at_abort, !behind && !sound, at_abort as usize),
        "premise: ahead of the abort the held command is outstanding, alone behind its sibling's failed terminal \
         or beside its two held siblings"
    );
    // The payload commands' terminals ahead of the abort: the faulted sibling's failed one and the unfaulted
    // sibling's written one, whose one attempt the device recorded, or none where both commands are held.
    let (early, failed) = (u64::from(!behind), u64::from(!sound));
    let applied = dev.volume.report();
    assert_eq!(
        (
            applied.writes_done - scripted_at.writes_done,
            applied.writes_failed - scripted_at.writes_failed,
            (dev.control.attempts().len() - recorded_at_script) as u64
        ),
        (early * (2 - failed), early * failed, early * (2 - failed)),
        "premise: ahead of the abort the volume applied one failed terminal and one written terminal of fill A's \
         payload commands and the device recorded one attempt, or with both commands held no terminal and no \
         attempt"
    );
    assert_eq!(
        delivered_since(&dev, captured_at_script, faulted),
        if behind {
            &[][..]
        } else {
            &sibling_statuses[..]
        },
        "premise: ahead of the abort the device delivered the failed status under the faulted command's token and \
         the whole write under the unfaulted command's, or with both commands held no completion"
    );
    let held_count = pool.refs(slot);
    counts_published(&[near_slot], "ahead of the abort");
    if mode == Mode::ZeroCount {
        pool.set_refs(slot, 0);
    }

    // Step 3.
    a.abort();
    let (ended_at, recorded_at_end) = (dev.volume.report(), dev.control.attempts().len());
    if mode == Mode::ExtraRight {
        pool.set_refs(slot, held_count + 1);
    }
    let ahead = behind.then(|| snapshot(&dev, AHEAD));
    // The siblings' terminals behind the fill's end as the case delivers them: one at a time, the faulted one
    // first, or both in one step of the device, in which the device picks the order it posts the two completions
    // in and one poll of the volume applies both, a failed and a written terminal. Each entry names the
    // completions its delivery releases, the range that its written command submitted, or that its one failed
    // command did, and the phase of the snapshot behind it.
    type Release<'r> = (
        &'r [(CommandToken, DeviceStatus)],
        &'r Range<usize>,
        &'static str,
    );
    let releases: Vec<Release<'_>> = if one_poll {
        vec![(&sibling_statuses[..], plain_range, ONE_POLL)]
    } else {
        vec![
            (&sibling_statuses[..1], faulted_range, FAILED_SIBLING),
            (&sibling_statuses[1..], plain_range, WRITTEN_SIBLING),
        ]
    };
    // Delivers those terminals and reads the slot's count and the volume's write sets ahead of each delivery and
    // behind it, and behind it what a recovery reads. A delivery that changed the count or the write sets is the
    // last: it broke the hold, the readings of the deliveries end at it, and a sibling the case orders behind it
    // stays held.
    let deliver_held = |dev: &mut Device<'_, '_>,
                        siblings: &mut Vec<Terminal>,
                        order: &mut Vec<Reading>| {
        for &(completions, range, phase) in &releases {
            let prior = (pool.refs(slot), dev.volume.write_sets());
            counts_published(&[near_slot], &format!("ahead of the delivery read {phase}"));
            if mode == Mode::ExtraRight {
                pool.set_refs(slot, held_count);
            }
            let attempt = deliver(dev, completions);
            assert!(
                attempt.as_ref().is_none_or(|attempt| {
                    let landed = landed_range(attempt);
                    extent.start < landed.start && landed.end <= extent.end
                }),
                "premise: the unfaulted sibling's recorded attempt lies inside fill A's extent past its first \
                 byte"
            );
            let behind = (pool.refs(slot), dev.volume.write_sets());
            order.push(Reading::Delivered { prior, behind });
            counts_published(&[near_slot], phase);
            siblings.push(Terminal {
                submitted: range.clone(),
                attempt,
                recovery: snapshot(dev, phase),
            });
            if behind != prior {
                break;
            }
        }
    };
    let serve = || {
        let pass = storage
            .service(&mut WorkBudget::new(1 << 12))
            .expect("service");
        Pass {
            returned: pass.serviced,
            held: pass.held,
        }
    };
    let (mut siblings, mut order) = (Vec::new(), Vec::new());
    if behind && !through_service {
        deliver_held(&mut dev, &mut siblings, &mut order);
    }
    order.push(Reading::Pass(serve()));
    // A first pass that broke the hold is the run's one reading, and the siblings stay held.
    if through_service && order == [HELD] {
        deliver_held(&mut dev, &mut siblings, &mut order);
        order.push(Reading::Pass(serve()));
    }
    let (others, refusal) = reserve_until_refused(&storage);
    let shares = |bytes: Range<usize>| bytes.start < extent.end && extent.start < bytes.end;
    assert!(
        (others.iter())
            .all(|other| other.locator() == pool.records()[other.id().slot_index()].locator()),
        "premise: each reservation's locator is its slot record's"
    );
    counts_published(
        &[near_slot],
        "behind the abort, the service and the reservations",
    );
    let hold = Hold {
        count: [held_count, pool.refs(slot)],
        sets: dev.volume.write_sets(),
        order,
        granted: others.len(),
        refusal,
        free: partition(&storage).0.free,
        extent: extent.len(),
        overlap: (others.iter()).any(|other| shares(on_device(other.locator()))),
    };
    if !hold.kept() {
        return Run {
            hold,
            ended: None,
            landing: None,
        };
    }
    // Each cancel returns its reservation's extent here, so the service after the terminal has fill A's slot alone
    // to act on.
    for other in others {
        other
            .cancel()
            .expect("premise: a reservation nothing wrote rolls back");
    }
    assert_ne!(
        partition(&storage),
        before_fill,
        "premise: the held extent stands in the pool ledger's partitions"
    );

    // Step 4.
    let before = ahead.unwrap_or_else(|| snapshot(&dev, AHEAD));

    // Step 5. The byte the device is scripted to land the held command's bytes from: the extent's first in the
    // written arm, none in the failed arm, and the first behind the command's range under the off-range control.
    let scripted = match late {
        Late::Written => Some(extent.start),
        Late::Failed => {
            dev.control.fault(header, FAILED);
            None
        }
        Late::OffRange => {
            let target = header_range.end as u64;
            dev.control
                .fault(header, Fault::MisdirectedWrite { target });
            Some(header_range.end)
        }
    };
    // The held command's one completion as the device delivers it: the whole write where the run scripts a landing,
    // on the command's range or off it, and the injected failed status in the failed arm.
    let late_status = match scripted {
        Some(_) => DeviceStatus::Kernel(header_range.len() as i32),
        None => EIO,
    };
    let attempt = deliver(&mut dev, &[(header, late_status)]);
    assert!(
        attempt.as_ref().is_none_or(|attempt| {
            let landed = landed_range(attempt);
            Some(landed.start) == scripted && landed.end <= extent.end
        }),
        "premise: the recorded attempt is the held command's, inside fill A's extent from its first byte, or \
         under the off-range control from the first byte behind the command's range"
    );

    // Step 6.
    let released = (pool.refs(slot), dev.volume.write_sets());
    counts_published(&[near_slot], "behind the late terminal");
    let last_pass = serve();
    settle(&mut dev.volume, &dev.control);
    // The terminals this run delivers behind the fill's end, by status: the late one, and one written and one
    // failed sibling's where the siblings were held.
    let writes_done = u64::from(behind) * (2 - failed) + u64::from(scripted.is_some());
    let writes_failed = u64::from(behind) * failed + u64::from(scripted.is_none());
    let report = dev.volume.report();
    assert_eq!(
        (
            report.writes_done - ended_at.writes_done,
            report.writes_failed - ended_at.writes_failed,
            (dev.control.attempts().len() - recorded_at_end) as u64
        ),
        (writes_done, writes_failed, writes_done),
        "premise: from the fill's end to the service behind the late terminal the volume applies the terminals \
         this run delivers and no other, and the device records one attempt for each written one and no other"
    );
    match mode {
        Mode::TailChanged => {
            let mut access = (pool.try_lock_quiet()).expect("premise: the pool gate is open");
            access.tables().tails[neighbour.id().slot_index()] ^= 1;
            access.release();
        }
        Mode::StalePair => {
            let mut reader = storage.register().expect("a registration");
            assert!(
                matches!(
                    lookup(&mut reader, &key(A_KEY), RETRIES),
                    Err(LookupError::Missing)
                ),
                "premise: ahead of the plant a lookup proves that fill A's key has no object"
            );
            let gone = AllocationId::new(SlotIndex(slot), stale as u32);
            plant_stale_pair(&storage, &key(A_KEY), gone);
        }
        _ => {}
    }
    let late_terminal = Terminal {
        submitted: header_range.clone(),
        attempt,
        recovery: snapshot(&dev, SERVED),
    };
    let ended = Ended {
        count: released.0,
        sets: released.1,
        pass: last_pass,
        state: storage.slot_state(SlotIndex(slot)).expect("a slot").0,
        ledger: [before_fill, partition(&storage)],
        before,
        siblings,
        late: late_terminal,
        metadata: 0..pool.descriptor().geometry.metadata_units() as usize * IO_UNIT,
        neighbour: of_slot(neighbour.id().slot_index()),
        near_id: neighbour.id(),
        holds: write_holds(&storage),
        kept_units: storage.kept_units(),
    };
    // A later snapshot's refusal is none of the plant's: the control's run ends here where the snapshot behind the
    // plant returned.
    assert!(
        mode != Mode::StalePair,
        "the snapshot behind the planted pair returned, so no lookup of it was refused"
    );
    if !sound {
        service(&storage);
        assert_eq!(
            reserve_at(&storage, &refill, FILL_VERSION, 4, 1).err(),
            Some(FillReserveError::WritesFailed),
            "a failed write of fill A keeps its extent past the hold set's unit cap and stops fills"
        );
    }
    if !sound || (ended.pass, ended.state) != FREED || ended.ledger[0] != ended.ledger[1] {
        return Run {
            hold,
            ended: Some(ended),
            landing: None,
        };
    }

    // Step 7. Fill A's departed attempt record is still the association of A's key, so a second attempt on that
    // key waits for the fill service to release it.
    assert_eq!(
        records(&storage),
        [
            departed(1, true),
            departed(2, false),
            Record::Free,
            Record::Free
        ],
        "premise: ahead of the fill service the fill table's two departed records are the neighbour's, which its \
         publication revoked, and fill A's"
    );
    let fills = service(&storage);
    assert_eq!(
        (
            (fills.examined, fills.released, fills.retained),
            records(&storage)
        ),
        ((4, 2, 0), vec![Record::Free; 4]),
        "the fill service examines the table's four records, releases the two departed ones, the neighbour's \
         and fill A's, and retains none, and every record of the table then reads free"
    );
    let payload = bytes(len, 2);
    let mut fill = reserve_at(&storage, &refill, FILL_VERSION, 4, len - 4)
        .expect("premise: fill B's reservation");
    dev.fill(&mut fill, &payload);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .expect("premise: fill B is published");
    let owner = lease.id();
    assert_eq!(
        of_slot(owner.slot_index()),
        extent,
        "premise: fill B takes fill A's extent"
    );
    assert_eq!(
        owner.slot_index() == slot,
        layout == Layout::Shared || refill == key(A_KEY),
        "premise: fill B takes fill A's slot again under fill A's key and where the layout places the other key \
         in fill A's window, and another slot elsewhere"
    );
    let own = read_back(&mut dev.volume, &dev.control, &lease);
    assert_eq!(
        (own.status, own.bytes == payload),
        (ReadStatus::Complete, true),
        "fill B, on the freed extent, reads back its own bytes"
    );
    let behind_fill = snapshot(&dev, REFILLED);
    let behind_service = &ended.late.recovery;
    assert_eq!(
        (behind_fill.index.1, behind_fill.bindings),
        (
            2,
            keys.map(|key| match key {
                key if key == refill => Some(owner),
                key if key == keys[0] => Some(neighbour.id()),
                _ => None,
            }),
        ),
        "behind the refill the index holds two visible keys and, of the three probed keys, binds the refill's key \
         to fill B, the neighbour's key to the neighbour and the remaining one to no object"
    );
    assert!(
        behind_fill.index.0 != behind_service.index.0,
        "premise: a publication moves the index's sequence word"
    );
    // Fill B's member as a capture copies it. Both publications take the unbounded deadline, and the fixture's
    // clock gives one reading on every read, so the portable expiry is the neighbour's pair, which the premise
    // holds to be a present one: a nonzero deadline with a nonzero lifetime. The pair is read from the snapshot
    // ahead of the first delivery behind the fill's end, which under `Sibling::BeforeEnd` follows the payload
    // commands' terminals, the abort, the service pass, the reservations and their cancels. No delivery behind the
    // fill's end and no service behind the late terminal therefore sets the expected pair: what either did to the
    // neighbour's entry is the recovery judgment's to report. The one extent word is the locator fill A's
    // reservation held.
    let [published] = &ended.before.entries[..] else {
        panic!("premise: ahead of the terminals the neighbour is the one member");
    };
    let expiry = (published.entry.deadline_ns, published.entry.lifetime_ms);
    assert!(
        mode != Mode::UntrustedClock || expiry == (0, 0),
        "premise: under a clock with no trusted reading the neighbour's publication binds the absent pair, zero in \
         both fields, not {expiry:?}"
    );
    assert!(
        expiry.0 != 0 && expiry.1 != 0,
        "premise: ahead of the terminals the neighbour's entry carries a present portable expiry pair, a nonzero \
         deadline with a nonzero lifetime, so an equal pair of fill B's is neither a cleared pair nor a \
         half-cleared one"
    );
    let [near_member] = &behind_service.entries[..] else {
        panic!("premise: behind the service the neighbour is the one member");
    };
    assert_eq!(
        near_member.entry.slot(),
        near_slot,
        "behind the service the one member's entry names the slot the neighbour was published in"
    );
    assert!(
        near_slot < owner.slot_index(),
        "premise: under either layout and either refill key the neighbour's slot lies below fill B's"
    );
    let refilled = Member {
        identity: (SlotState::Resident, owner.incarnation()),
        entry: CaptureEntry {
            key: refill,
            allocation: owner.record_tag(),
            session: dev.volume.tenure_session(),
            version: FILL_VERSION.0,
            deadline_ns: expiry.0,
            lifetime_ms: expiry.1,
            tail: TAIL,
            extents: vec![a_locator.bits()],
        },
    };
    let [members, rows, inserted] = behind_service.counts;
    let mut steps = behind_service.steps.clone();
    steps[owner.slot_index()] = inserted + 1;
    // A snapshot lists the members in slot order, which the premise above holds to be the neighbour's and then
    // fill B's.
    let expected = vec![near_member, &refilled];
    assert_eq!(
        (
            behind_fill.entries.iter().collect::<Vec<_>>(),
            &behind_fill.steps,
            behind_fill.counts
        ),
        (expected, &steps, [members + 1, rows + 1, inserted + 1]),
        "behind the refill the membership holds, in slot order, the neighbour's member as it stood and fill B's \
         member with its exact entry; fill B's step word is the next insert step and every other step word is \
         as it stood; and the counts are one member, one extent row and one insert step more"
    );
    let mut reader = storage.register().expect("a registration");
    let keyed = (dev.volume).read_key(&mut reader, &refill, RETRIES, &mut budget(), u64::MAX);
    let keyed = keyed.map(|op| drive(&mut dev.volume, &dev.control, op));
    assert_eq!(
        keyed.map(|keyed| (keyed.status, keyed.bytes == payload)),
        Ok((ReadStatus::Complete, true)),
        "a keyed read of the refill's key, a fresh lookup and the read of the object it finds, delivers fill B's \
         own bytes"
    );
    counts_published(
        &[near_slot, owner.slot_index()],
        "behind the refill and its reads",
    );

    let recorded = match mode {
        Mode::Landing | Mode::StaleIdentity => ended.late.attempt.as_ref(),
        Mode::PayloadLanding => {
            (ended.siblings.last()).and_then(|sibling| sibling.attempt.as_ref())
        }
        _ => None,
    };
    let Some(attempt) = recorded else {
        return Run {
            hold,
            ended: Some(ended),
            landing: None,
        };
    };
    let first = attempt.start as usize;
    let ahead = (0..len)
        .find(|&at| {
            let rest = attempt.bytes.strip_prefix(&stale_payload[at..]);
            rest.is_some_and(|padding| padding.iter().all(|byte| *byte == 0))
        })
        .unwrap_or(0);
    let landed_at = (first - extent.start, ahead);
    let unit = dev.control.device(first, IO_UNIT);
    dev.control.land_attempt(attempt);
    assert!(
        dev.control.device(first, IO_UNIT) != unit,
        "premise: the landing changes the bytes of the first unit it covers"
    );
    let mut keyed = None;
    let read = if mode == Mode::StaleIdentity {
        let expected = RawRead {
            key: key(A_KEY),
            allocation: stale,
            ..TestVolume::request(pool, owner, &refill)
        };
        let op = (dev.volume.read_raw(&expected, u64::MAX)).expect("premise: the read is admitted");
        let read = drive(&mut dev.volume, &dev.control, op);
        assert!(
            !read.bytes.is_empty() && stale_payload.starts_with(&read.bytes),
            "premise: the read that expects the stale identity is served bytes of fill A's payload"
        );
        read
    } else {
        let op = (dev.volume).read_key(&mut reader, &refill, RETRIES, &mut budget(), u64::MAX);
        let found = op.map(|op| drive(&mut dev.volume, &dev.control, op));
        let leased = read_back(&mut dev.volume, &dev.control, &lease);
        for read in found.iter().chain([&leased]) {
            assert!(
                payload.starts_with(&read.bytes),
                "behind the landing a read of fill B's object delivered a byte that is not fill B's"
            );
        }
        keyed = Some(found.map(|read| (read.status, read.bytes.len())));
        leased
    };
    let near_read = read_back(&mut dev.volume, &dev.control, &neighbour);
    let mut held = Vec::new();
    let unlisted = storage.held_extents_into(&mut held).expect("live");
    assert_eq!(
        unlisted, 0,
        "premise: the lens reads every held slot's extent"
    );
    held.retain(|held| shares(held.bytes.start as usize..held.bytes.end as usize));
    let landing = Landing {
        landed_at,
        read: (read.status, read.bytes.len()),
        keyed,
        neighbour: (near_read.status, near_read.bytes == near_payload),
        holders: held.into_iter().map(|held| held.holder).collect(),
        owner,
        stale,
    };
    Run {
        hold,
        ended: Some(ended),
        landing: Some(landing),
    }
}

/// The byte range on the media that the device recorded `attempt` on: from the attempt's start, the length of the
/// bytes the device recorded for it.
fn landed_range(attempt: &Attempt) -> Range<usize> {
    let start = attempt.start as usize;
    start..start + attempt.bytes.len()
}

/// The write commands of `capture` whose range starts inside `extent`, in submission order, each as its token with
/// the byte range it submitted. A write past the extent's end is another object's, wherever that object lies.
fn commands_on(capture: &Capture, extent: &Range<usize>) -> Vec<(CommandToken, Range<usize>)> {
    captured_writes_from(capture, extent.start as u64)
        .map(|(token, device)| (token, device.start() as usize..device.end() as usize))
        .filter(|(_, range)| range.start < extent.end)
        .collect()
}

/// A fill whose extent lies below a neighbour's has three write commands on its own extent, where a selection with
/// no upper bound holds the neighbour's write as well. The neighbour's write precedes the fill's three, so a
/// selection of the first three holds it in the place of the fill's last.
#[test]
fn a_fill_s_write_commands_leave_out_a_neighbour_s_above_its_extent() {
    use super::super::volume_fixture::BUFFER;
    let storage = wide_over(4, 8, UNITS);
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 100;
    let mut a = reserve_at(&storage, &key(A_KEY), FILL_VERSION, 4, len - 4).expect("fill A");
    let mut near = reserve_at(&storage, &key(9), NEAR_VERSION, 4, 296).expect("the neighbour");
    dev.fill(&mut near, &bytes(300, 9));
    let behind_near = dev.control.capture().events.len();
    let taken = a.receive(&mut dev.volume, &bytes(len, 1), &mut ample_io());
    assert_eq!(taken, Ok(len), "premise: fill A takes its whole payload");
    let extent_of = |slot: usize| {
        let locator = storage.pool().records()[slot].locator();
        let start = device_byte(&storage, locator);
        start..start + locator.len_units() as usize * IO_UNIT
    };
    let extent = extent_of(a.id().slot_index());
    assert!(
        extent_of(near.id().slot_index()).start >= extent.end,
        "premise: the neighbour's extent lies above fill A's"
    );
    let capture = dev.control.capture();
    assert_eq!(
        captured_writes_from(&capture, extent.start as u64).count(),
        4,
        "premise: the neighbour's one write lies above fill A's three"
    );
    let own: Vec<_> = (capture.events[behind_near..].iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ..
            } => Some((token, device.start() as usize..device.end() as usize)),
            _ => None,
        })
        .collect();
    assert_eq!(
        own.len(),
        3,
        "premise: the writes behind the neighbour's are fill A's"
    );
    assert_eq!(commands_on(&capture, &extent), own);
    settle(&mut dev.volume, &dev.control);
}

/// The completions the device produced and delivered since its capture held `from` events, each as its token and
/// status, with the completion of `first` ahead of every other and the others in the order the device delivered
/// them. A list of `first`'s completion and one other is therefore the same under either order of delivery. The
/// capture holds no injected completion, so the list names none.
fn delivered_since(
    dev: &Device<'_, '_>,
    from: usize,
    first: CommandToken,
) -> Vec<(CommandToken, DeviceStatus)> {
    let capture = dev.control.capture();
    assert!(
        !capture.overflow,
        "premise: the device's capture holds every event of the run"
    );
    let mut delivered: Vec<_> = (capture.events[from..].iter())
        .filter_map(|event| match *event {
            Captured::Delivered { token, status } => Some((token, status)),
            _ => None,
        })
        .collect();
    delivered.sort_by_key(|&(token, _)| token != first);
    delivered
}

/// Releases the command of each of `completions`, its token with the status the run scripts for it, and steps the
/// device once, which delivers those terminals alone: every other command at the device stays held. One step is
/// one controller round of a disk tick and a volume poll, and the terminals reach the volume in that step because
/// the round runs the tick ahead of the poll: the fixture lists them in that order and the thread's default
/// schedule keeps it. Under a schedule that runs the poll first the terminals reach the volume a step later, and
/// the premise on the step's counts fails. Where two commands are released, the one tick posts both terminals, in
/// the order the device picks, and the step's one poll of the volume applies both.
/// The volume's counts of that step are equal whichever command failed, so the completions the device delivered are
/// held to `completions` as well: the statuses first, under any token, and then each status under its token, so a run
/// that fails the second of the two premises has its tokens crossed. A list of two names the failed one first. Returns
/// the attempt the device recorded for the command whose status is other than the injected failed one.
fn deliver(
    dev: &mut Device<'_, '_>,
    completions: &[(CommandToken, DeviceStatus)],
) -> Option<Attempt> {
    let written = (completions.iter())
        .filter(|&&(_, status)| status != EIO)
        .count();
    assert!(
        written <= 1,
        "premise: a delivery holds one written terminal at most"
    );
    let report = dev.volume.report();
    let (recorded, outstanding) = (dev.control.attempts().len(), dev.control.outstanding());
    let captured = dev.control.capture().events.len();
    for &(command, _) in completions {
        dev.control.release(command);
    }
    step(&mut dev.volume, &dev.control, &mut Vec::with_capacity(16));
    let applied = dev.volume.report();
    assert_eq!(
        (
            applied.writes_done - report.writes_done,
            applied.writes_failed - report.writes_failed,
            dev.control.outstanding()
        ),
        (
            written as u64,
            (completions.len() - written) as u64,
            outstanding - completions.len()
        ),
        "premise: one step of the device delivers the released commands' terminals and no other, each with the \
         status the run scripts for it, in one poll of the volume, and keeps every other command at the device"
    );
    let mut attempts = dev.control.attempts().split_off(recorded);
    assert_eq!(
        attempts.len(),
        written,
        "premise: the device recorded one write attempt for each released command the run scripts as written and \
         none for a command of the injected failed status"
    );
    let delivered = delivered_since(dev, captured, completions[0].0);
    assert!(
        (completions.iter()).all(|(_, status)| delivered.iter().any(|(_, read)| read == status)),
        "premise: in that step the device delivered every status the run scripts, under any token, not {delivered:?}"
    );
    assert_eq!(
        delivered, completions,
        "premise: in that step the device delivered each released command's completion under its own token with \
         the status the run scripts for it, so a recorded attempt is the command's that ended written"
    );
    attempts.pop()
}

/// Plants an index pair for `key` that names `stale` and admits the key's tag in its chain's summary, past the
/// publication's bracket: the shard's sequence word and its count of visible keys stay as they were. A lookup of
/// `key` then reaches the pair, where a pair in the bucket alone leaves the summary to prove the key absent.
fn plant_stale_pair(storage: &Storage<TestPlatform>, key: &Key, stale: AllocationId) {
    let (bucket, summary, tag) = key_chain(storage, key);
    (bucket.plant(Identity::new(tag, stale))).expect("premise: the key's bucket has a free pair");
    summary.fetch_or(summary_bits(tag), Ordering::Relaxed);
}

/// Step 3's no-overlap judgment: the reservations ended for want of units, and none received a unit of fill A's
/// extent while its write was held.
fn no_reservation_overlaps(hold: &Hold) {
    assert!(
        hold.granted > 0,
        "premise: the storage grants reservations beside the held extent"
    );
    assert_eq!(
        hold.refusal,
        ReserveError::CleanReserve,
        "the storage refuses the next reservation for want of free units"
    );
    assert!(
        !hold.overlap,
        "a reservation received a unit of an extent under a held write: between the abort and the reservations the \
         scenario read {:?}",
        hold.order
    );
}

/// Judges the hold and its release in the case `sibling` names. While the held command is outstanding the slot
/// counts one right, the write set outlives its fill, each service pass holds the slot, and the storage refuses a
/// reservation for want of units with the fill's nine units held. Ahead of each delivery of siblings' terminals
/// behind the fill's end, one terminal or both in one poll, and behind it the slot counts that right and the
/// volume keeps the write set, and the service passes and those deliveries stand in the case's order. The
/// command's terminal releases the right and frees the write set, service then returns the slot and leaves it
/// free.
fn released_by_its_terminal(run: &Run, sibling: Sibling) -> &Ended {
    let hold = &run.hold;
    assert_eq!(
        (hold.count, hold.sets),
        KEPT,
        "the slot counts one right while the held command is outstanding: ahead of the abort, and after the abort, \
         the service and the reservations; and the write set outlives its fill: between the abort and the \
         reservations the scenario read {:?}",
        hold.order
    );
    let order = match sibling {
        Sibling::BeforeEnd => vec![HELD],
        Sibling::AfterEnd => vec![UNRELEASED, UNRELEASED, HELD],
        Sibling::AfterService => vec![HELD, UNRELEASED, UNRELEASED, HELD],
        Sibling::OnePollAfterEnd => vec![UNRELEASED, HELD],
        Sibling::OnePollAfterService => vec![HELD, UNRELEASED, HELD],
    };
    assert_eq!(
        hold.order, order,
        "between the abort and the reservations each service pass returns nothing and holds the slot whose write \
         is at the device, and ahead of each delivery of siblings' terminals behind the fill's end and behind it \
         the slot counts one right and the volume keeps the write set, in the case's order of passes and \
         deliveries"
    );
    no_reservation_overlaps(hold);
    assert_eq!(
        (hold.granted, hold.free),
        (3, IO_UNIT),
        "three reservations of two units leave the clean reserve's one unit free"
    );
    let ended = (run.ended.as_ref()).expect("the scenario runs past a hold its readings show kept");
    assert_eq!(
        (ended.count, ended.sets),
        (0, 0),
        "the held command's terminal releases the right and frees the write set"
    );
    assert_eq!(
        (ended.pass, ended.state),
        FREED,
        "the service after the terminal returns the slot and nothing else"
    );
    ended
}

fn held_until_its_terminal(run: &Run, sibling: Sibling) -> &Ended {
    let ended = released_by_its_terminal(run, sibling);
    let hold = &run.hold;
    let [before, after] = ended.ledger;
    let kept = RawPartition {
        free: before.0.free - hold.extent,
        waste: before.0.waste + hold.extent,
        ..before.0
    };
    assert_eq!(
        after,
        (kept, before.1),
        "the pool ledger's partitions equal their reading before the fill but for fill A's extent, which stays \
         taken as waste"
    );
    assert_eq!(
        (&ended.holds, ended.kept_units),
        (&(Vec::new(), 0), (hold.extent / IO_UNIT) as u64),
        "past the hold set's unit cap fill A's write-failed extent is kept"
    );
    ended
}

/// Judges that no delivery behind the fill's end changed what a recovery reads: the metadata region's bytes, the
/// neighbour's bytes, the index's sequence word, count of visible keys and bindings, and the membership with its
/// entries are equal across each window, from the snapshot ahead of a delivery, one terminal or the siblings' two
/// that one poll applied, to the snapshot behind it, which for the late terminal is the one behind the service
/// after it. Each failure of those comparisons names its window by the phases of those two snapshots, and each
/// premise names the snapshot it read by that snapshot's phase. A snapshot copies each slot of a nonzero step
/// word, and a capture copies the members whose step lies in 1 to the insert step it is cut at; the premise holds
/// each reading's step words to the insert step that reading read, so the two sets are one.
fn recovery_reads_the_same(ended: &Ended) {
    let first = &ended.before;
    for snapshot in ended.snapshots() {
        let [_, _, inserted] = snapshot.counts;
        assert!(
            (snapshot.steps.iter()).all(|step| *step <= inserted),
            "premise: in the snapshot {}, each member's step word lies in 1 to the insert step the snapshot read, \
             so the snapshot copied the members a capture cut at that step copies",
            snapshot.phase
        );
    }
    let ((_, visible), [members, _, _]) = (first.index, first.counts);
    assert_eq!(
        (visible, members),
        (1, 1),
        "premise: in the snapshot {}, the neighbour is the one visible key and the one member",
        first.phase
    );
    assert_eq!(
        (
            first.bindings,
            (first.entries.iter())
                .map(|member| (member.entry.slot(), member.entry.version))
                .collect::<Vec<_>>()
        ),
        (
            [Some(ended.near_id), None, None],
            vec![(ended.near_id.slot_index(), NEAR_VERSION.0)]
        ),
        "premise: in the snapshot {}, the one binding and the one member entry name the neighbour, and the entry \
         carries the neighbour's cache version",
        first.phase
    );
    for (window, before, terminal) in ended.windows() {
        let after = &terminal.recovery;
        let (metadata, neighbour) = (ended.metadata.clone(), ended.neighbour.clone());
        assert!(
            after.media[metadata.clone()] == before.media[metadata],
            "{window}, a terminal behind the fill's end changed the metadata region's bytes"
        );
        assert!(
            after.media[neighbour.clone()] == before.media[neighbour],
            "{window}, a terminal behind the fill's end changed the neighbour's bytes"
        );
        assert_eq!(
            (after.index, after.bindings),
            (before.index, before.bindings),
            "{window}, a terminal behind the fill's end changed the index's sequence word, its count of visible \
             keys or a binding"
        );
        assert_eq!(
            (&after.steps, after.counts),
            (&before.steps, before.counts),
            "{window}, a terminal behind the fill's end changed a slot's step word or a count of the membership"
        );
        assert_eq!(
            after.entries, before.entries,
            "{window}, a terminal behind the fill's end changed a member's entry"
        );
    }
}

/// Judges, one window at a time, that each delivery behind the fill's end changed the media on the range of its
/// written command alone. The recorded attempt of a window's written terminal lies on the range its command
/// submitted, and the media behind the delivery equals its reading ahead of the delivery with that attempt's bytes
/// laid on that range. The bytes are the ones the device recorded for the attempt: the judgment does not compare
/// them with the payload the command submitted. A delivery of one terminal of the injected failed status recorded
/// no attempt, and across its window every byte of the media is equal; a one-poll window holds the failed
/// sibling's terminal beside the written sibling's and is judged by the written sibling's attempt.
fn terminals_move_their_own_bytes_alone(ended: &Ended) {
    for (window, before, terminal) in ended.windows() {
        let mut expected = before.media.clone();
        if let Some(attempt) = &terminal.attempt {
            assert_eq!(
                landed_range(attempt),
                terminal.submitted,
                "{window}, a written terminal's recorded attempt lies off its command's range"
            );
            let range = &mut expected[terminal.submitted.clone()];
            assert!(
                *range != attempt.bytes[..],
                "premise: {window}, the recorded attempt's bytes differ from the bytes its command's range held"
            );
            range.copy_from_slice(&attempt.bytes);
        }
        assert!(
            terminal.recovery.media == expected,
            "{window}, the media differs from its earlier reading with the delivery's recorded attempt laid on its \
             command's range: a byte outside that range differs, a byte inside it differs from the recorded \
             attempt's, or a byte differs where no attempt was recorded"
        );
    }
}

/// The readings behind the landing, of a run under a mode that lands whose hold kept, whose held write ended
/// written with a recorded attempt and released its right, whose slot the service behind that terminal returned
/// with its extent, and whose refill ran: step 8 then landed the attempt again. A run that reached its landing is
/// held to its own reservations as well, from the readings the scenario took while the grants were held: a grant,
/// the refusal for want of units, no grant sharing a unit with fill A's extent, and fewer bytes left free than
/// that extent holds.
fn landed(run: &Run) -> &Landing {
    let landing = (run.landing.as_ref()).expect(
        "premise: the run's mode lands, its hold kept, the held write ended written with a recorded attempt, the \
         service behind it returned the slot with its extent and the refill ran, so step 8 landed the attempt \
         again",
    );
    no_reservation_overlaps(&run.hold);
    assert!(
        run.hold.free < run.hold.extent,
        "fewer bytes stay free at the refusal than fill A's extent holds: {} free, {} held",
        run.hold.free,
        run.hold.extent
    );
    landing
}

/// Judges one read of the reused extent behind the landing: it delivered no byte and ended in `refusal`, the
/// header's identity refusal.
fn read_refused_by_identity((status, delivered): (ReadStatus, usize), refusal: HeaderMismatch) {
    assert_eq!(
        delivered, 0,
        "a read of the reused extent was not refused by identity with no byte delivered: it ended {status:?}"
    );
    assert_eq!(
        status,
        ReadStatus::HeaderMismatch(refusal),
        "the read of the reused extent delivered no byte and ended in another status than its identity refusal"
    );
}

/// Step 8's judge of the stale-attempt tests: the read through a duplicate of fill B's lease and the keyed read of
/// the refill's key were each refused by identity. A landing that holds no keyed read fails it. So does a keyed
/// read that the volume refused ahead of the device read, at its registration, its lookup or the read's admission:
/// no header was checked, so no identity refused it.
fn refused_by_identity(landing: &Landing, refusal: HeaderMismatch) {
    let keyed = (landing.keyed).expect(
        "the landing holds no keyed read of the refill's key for the refusal judgment to read",
    );
    let keyed = keyed.unwrap_or_else(|error| {
        panic!(
            "after the landing the keyed read of the refill's key was refused ahead of the device read, so no \
             header was checked: {error:?}"
        )
    });
    read_refused_by_identity(landing.read, refusal);
    read_refused_by_identity(keyed, refusal);
}

/// Judges that the extent has one owner at the landing and that the landing reached no other object: fill B's slot
/// is the one held slot of the slot table that names the extent, and the neighbour reads its own bytes. The landing
/// writes the media alone, so the first reading shows the reuse granted the extent once.
fn gains_no_owner(landing: &Landing) {
    assert_eq!(
        landing.holders,
        [landing.owner],
        "one held slot, fill B's, names the reused extent"
    );
    assert_eq!(
        landing.neighbour,
        (ReadStatus::Complete, true),
        "the neighbour reads its own bytes after the landing"
    );
}

/// The written arm. An ended fill's header write is held at the device behind a failed sibling terminal: the slot
/// counts one right, service holds the slot, and the reservations that take every free unit but the clean reserve
/// lie outside the fill's extent. The held write's written terminal releases the right and service returns the slot. The terminal
/// changes nothing a recovery reads, its recorded attempt lies on the range the held command submitted, and the
/// media differs from its reading before the terminal by that attempt alone.
#[test]
fn a_reservation_for_the_units_of_an_ended_fill_is_refused_until_its_held_write_ends() {
    under_each_layout(|layout| {
        let run = held_write(
            layout,
            Late::Written,
            key(2),
            Sibling::BeforeEnd,
            Mode::Kept,
        );
        let ended = held_until_its_terminal(&run, Sibling::BeforeEnd);
        recovery_reads_the_same(ended);
        assert_eq!(
            ended.judged(),
            [(AHEAD, SERVED, true)],
            "premise: the late terminal is the one terminal behind the fill's end, so the judges read one window, \
             and it records an attempt"
        );
        terminals_move_their_own_bytes_alone(ended);
    });
}

#[test]
fn a_reservation_for_the_units_of_an_ended_fill_with_no_failed_write_is_refused_until_its_held_write_ends()
 {
    under_each_layout(|layout| {
        let run = held_write(
            layout,
            Late::Written,
            key(2),
            Sibling::BeforeEnd,
            Mode::Landing,
        );
        no_reservation_overlaps(&run.hold);
        let ended = released_by_its_terminal(&run, Sibling::BeforeEnd);
        assert_eq!(
            (ended.ledger[1], ended.kept_units),
            (ended.ledger[0], 0),
            "the pool ledger's partitions equal their reading before the fill and no unit is kept"
        );
        recovery_reads_the_same(ended);
        terminals_move_their_own_bytes_alone(ended);
    });
}

/// The failed arm: the held write ends in the failed status the test injects, a fault under which the device moves
/// no byte. The same hold and release, and the terminal moves no
/// byte of the media.
#[test]
fn a_reservation_for_the_units_of_an_ended_fill_is_refused_until_its_held_write_fails() {
    under_each_layout(|layout| {
        let run = held_write(
            layout,
            Late::Failed,
            key(A_KEY),
            Sibling::BeforeEnd,
            Mode::Kept,
        );
        let ended = held_until_its_terminal(&run, Sibling::BeforeEnd);
        recovery_reads_the_same(ended);
        assert_eq!(
            ended.judged(),
            [(AHEAD, SERVED, false)],
            "premise: the late terminal is the one terminal behind the fill's end, so the judges read one window, \
             and it records no attempt"
        );
        terminals_move_their_own_bytes_alone(ended);
    });
}

/// The siblings' terminals behind the fill's end. Both payload commands are held beside the header's and released
/// one at a time once the owner has aborted the fill, so a failed and then a written terminal reach the write set
/// of an ended fill while the header's command is still at the device. Those terminals release no slot right and
/// free no write set: behind each of them the slot counts one right and the volume keeps the write set, and behind
/// both service holds the slot and the reservations lie outside the fill's extent. The held write then ends in the
/// injected failed status, which releases the right. None of the three terminals behind the fill's end changes what a recovery reads, judged behind each
/// in turn. The written sibling's recorded attempt lies on the range its command submitted, the media differs
/// across that terminal by that attempt alone, and no byte of the media differs across either failed terminal.
#[test]
fn a_reservation_for_the_units_of_an_ended_fill_is_refused_through_late_sibling_terminals() {
    under_each_layout(|layout| {
        let run = held_write(layout, Late::Failed, key(2), Sibling::AfterEnd, Mode::Kept);
        let ended = held_until_its_terminal(&run, Sibling::AfterEnd);
        recovery_reads_the_same(ended);
        assert_eq!(
            ended.judged(),
            [
                (AHEAD, FAILED_SIBLING, false),
                (FAILED_SIBLING, WRITTEN_SIBLING, true),
                (WRITTEN_SIBLING, SERVED, false)
            ],
            "premise: the judges read one window behind each of the three terminals behind the fill's end, each \
             from the snapshot ahead of its terminal, and the written sibling's terminal alone records an \
             attempt, between the failed sibling's and the held command's failed one"
        );
        terminals_move_their_own_bytes_alone(ended);
    });
}

/// The siblings' terminals behind the first service pass. Both payload commands are held beside the header's
/// through the abort and one service pass, which returns nothing and holds the slot, and are then released one at
/// a time, so a failed and then a written terminal reach the write set of an ended fill whose slot service has
/// passed over. Those terminals release no slot right and free no write set: behind each of them the slot counts
/// one right and the volume keeps the write set, the service pass behind both holds the slot again, and the
/// reservations lie outside the fill's extent. The hold's readings keep both passes around the two terminals, so
/// this order is told from the one that runs the terminals ahead of the one pass. The held write then ends
/// written, which releases the right.
/// None of the three terminals behind the fill's end changes what a recovery reads, judged behind each in turn.
/// The recorded attempts of the written sibling and of the held command each lie on the range their command
/// submitted, the media differs across each of those terminals by its attempt alone, and no byte differs across
/// the failed one.
#[test]
fn a_reservation_for_the_units_of_an_ended_fill_is_refused_through_terminals_behind_a_service() {
    under_each_layout(|layout| {
        let run = held_write(
            layout,
            Late::Written,
            key(A_KEY),
            Sibling::AfterService,
            Mode::Kept,
        );
        let ended = held_until_its_terminal(&run, Sibling::AfterService);
        recovery_reads_the_same(ended);
        assert_eq!(
            ended.judged(),
            [
                (AHEAD, FAILED_SIBLING, false),
                (FAILED_SIBLING, WRITTEN_SIBLING, true),
                (WRITTEN_SIBLING, SERVED, true)
            ],
            "premise: the judges read one window behind each of the three terminals behind the fill's end, each \
             from the snapshot ahead of its terminal; the failed sibling's terminal records no attempt, and the \
             written sibling's and the held command's each record one"
        );
        terminals_move_their_own_bytes_alone(ended);
    });
}

/// The siblings' terminals behind the fill's end in one poll of the volume. Both payload commands are held beside
/// the header's and released together once the owner has aborted the fill: one step of the device posts both
/// terminals, in an order the test neither sets nor reads, and one poll applies a failed and a written terminal to
/// the write set of an ended fill while the header's command is still at the device. Behind that poll the slot
/// counts one right and the volume keeps the write set, read once behind both terminals, service then holds the
/// slot, and the reservations lie outside the fill's extent. The held write ends in the injected failed status,
/// which releases the right. What a recovery
/// reads is equal from before that poll to behind it, with no reading between its two terminals, and across the
/// late terminal. The written sibling's recorded attempt lies on the range its command submitted, the media
/// differs across the poll by that attempt alone, and no byte differs across the failed late terminal.
#[test]
fn a_reservation_is_refused_through_late_sibling_terminals_that_one_poll_applies() {
    under_each_layout(|layout| {
        let sibling = Sibling::OnePollAfterEnd;
        let run = held_write(layout, Late::Failed, key(2), sibling, Mode::Kept);
        let ended = held_until_its_terminal(&run, sibling);
        recovery_reads_the_same(ended);
        assert_eq!(
            ended.judged(),
            [(AHEAD, ONE_POLL, true), (ONE_POLL, SERVED, false)],
            "premise: the judges read two windows, the poll's from the snapshot ahead of the siblings' terminals \
             and the late terminal's from the snapshot behind that poll; the poll's written terminal records an \
             attempt, and the held command's failed terminal records none"
        );
        terminals_move_their_own_bytes_alone(ended);
    });
}

/// The siblings' terminals behind the first service pass in one poll of the volume. Both payload commands are held
/// beside the header's through the abort and one service pass, which returns nothing and holds the slot, and are
/// then released together, so one poll applies a failed and a written terminal, in an order the test neither sets
/// nor reads, to the write set of an ended fill whose slot service has passed over. Behind that poll the slot
/// counts one right and the volume keeps the write set, read once behind both terminals, the service pass behind
/// it holds the slot again, and the reservations lie outside the fill's extent. The held write then ends written,
/// which releases the right. What a
/// recovery reads is equal from before that poll to behind it, with no reading between its two terminals, and
/// across the late terminal; the poll's window runs from the snapshot behind the abort, across the first service
/// pass, to the snapshot behind the poll. The recorded attempts of the written sibling and of the held command
/// each lie on the range their command submitted, and the media differs across the poll and across the late
/// terminal by the attempt of each alone.
#[test]
fn a_reservation_is_refused_through_terminals_that_one_poll_applies_behind_a_service() {
    under_each_layout(|layout| {
        let sibling = Sibling::OnePollAfterService;
        let run = held_write(layout, Late::Written, key(A_KEY), sibling, Mode::Kept);
        let ended = held_until_its_terminal(&run, sibling);
        recovery_reads_the_same(ended);
        assert_eq!(
            ended.judged(),
            [(AHEAD, ONE_POLL, true), (ONE_POLL, SERVED, true)],
            "premise: the judges read two windows, the poll's from the snapshot ahead of the siblings' terminals \
             and the late terminal's from the snapshot behind that poll; the poll's written terminal records an \
             attempt, and the held command's written terminal records one"
        );
        terminals_move_their_own_bytes_alone(ended);
    });
}

/// The held write's recorded attempt lands again on the extent fill B reused under another key, in fill A's slot
/// under one layout and in another slot under the other, where fill A's slot read free ahead of the refill. The
/// header on the extent's first unit then names fill A's key, so fill B's read ends `HeaderMismatch::Key` with no
/// byte delivered; one held slot names the extent and the neighbour reads its own bytes. Fill B's allocation
/// differs from fill A's as well and the refusal names the key first, so this case does not isolate the key
/// comparison; the same-key case isolates the allocation's.
#[test]
fn a_stale_attempt_on_an_extent_reused_under_another_key_is_refused_by_key_and_serves_no_byte() {
    under_each_layout(|layout| {
        let run = held_write(
            layout,
            Late::Written,
            key(2),
            Sibling::BeforeEnd,
            Mode::Landing,
        );
        let landing = landed(&run);
        refused_by_identity(landing, HeaderMismatch::Key);
        gains_no_owner(landing);
    });
}

/// The same landing on the extent fill B reused under fill A's key, in fill A's slot under its next incarnation.
/// The stale header names the key the index entry names and fill A's allocation, so fill B's read ends
/// `HeaderMismatch::Allocation`, naming both allocations, with no byte delivered.
#[test]
fn a_stale_attempt_on_an_extent_reused_under_its_key_is_refused_by_allocation_and_serves_no_byte() {
    under_each_layout(|layout| {
        let run = held_write(
            layout,
            Late::Written,
            key(A_KEY),
            Sibling::BeforeEnd,
            Mode::Landing,
        );
        let landing = landed(&run);
        let refusal = HeaderMismatch::Allocation {
            expected: landing.owner.record_tag(),
            found: landing.stale,
        };
        refused_by_identity(landing, refusal);
        gains_no_owner(landing);
    });
}

#[test]
fn a_stale_payload_attempt_on_an_extent_reused_under_its_key_ends_the_read_at_the_first_chunk_it_landed_on()
 {
    const CHUNK: usize = 8192;
    under_each_layout(|layout| {
        let run = held_write(
            layout,
            Late::Written,
            key(A_KEY),
            Sibling::AfterEnd,
            Mode::PayloadLanding,
        );
        let landing = landed(&run);
        let (offset, ahead) = landing.landed_at;
        assert!(
            offset.is_multiple_of(CHUNK) && ahead > CHUNK,
            "premise: the landing starts at a chunk's first byte behind {ahead} payload bytes"
        );
        let refusal = ReadStatus::ChunkMismatch {
            index: (offset / CHUNK) as u32,
        };
        let ended = (refusal, ahead);
        assert_eq!(landing.read, ended, "the read through the lease");
        assert_eq!(landing.keyed, Some(Ok(ended)), "the keyed read");
        gains_no_owner(landing);
    });
}

/// Runs the scenario with the slot's count set to zero while the held command is outstanding and judges step 3's
/// no-overlap reading, which that state fails: service returns the slot under the write, and a reservation
/// receives units of the fill's extent. `order` lists every reading the case takes between the abort and the
/// reservations. A run that leaves a sibling held reads a shorter list and fails the premise ahead of the
/// judgment.
fn count_planted_to_zero(sibling: Sibling, order: &[Reading]) {
    let run = held_write(
        Layout::Shared,
        Late::Written,
        key(2),
        sibling,
        Mode::ZeroCount,
    );
    assert_eq!(
        (run.hold.count[0], &run.hold.order[..]),
        (1, order),
        "premise: the slot counted its right until the plant, and between the abort and the reservations the \
         scenario read each delivery of a sibling's terminal the case names and then the service pass that \
         returned the slot under the write"
    );
    no_reservation_overlaps(&run.hold);
}

#[test]
#[should_panic(expected = "a reservation received a unit of an extent under a held write")]
fn negative_control_a_count_planted_to_zero_under_the_held_write_fails_the_no_overlap_judgment() {
    count_planted_to_zero(Sibling::BeforeEnd, &[Reading::Pass(RETURNED)]);
}

/// The same plant where the siblings' terminals follow the fill's end: behind them the count is zero, the state a
/// release at one of those terminals would leave, so service returns the slot under the held write and a
/// reservation receives units of the fill's extent.
#[test]
#[should_panic(expected = "a reservation received a unit of an extent under a held write")]
fn negative_control_a_count_planted_to_zero_before_late_siblings_fails_the_no_overlap_judgment() {
    /// Ahead of each sibling's terminal and behind it the slot counts no right and the volume keeps the fill's
    /// write set.
    const PLANTED: Reading = Reading::Delivered {
        prior: (0, 1),
        behind: (0, 1),
    };
    count_planted_to_zero(
        Sibling::AfterEnd,
        &[PLANTED, PLANTED, Reading::Pass(RETURNED)],
    );
}

/// Runs the case `sibling` names with one right beside the held command's, which the scenario takes away between its
/// reading ahead of the first delivery of siblings' terminals and that delivery, and judges the hold, which the two
/// readings around the delivery show broken though the count behind it is a kept hold's.
/// The run reads that delivery, with the pair ahead of it apart from the pair behind it, and the service pass, and
/// ends there: a run that delivered another sibling's terminal, or that recorded one pair twice, fails the premise
/// ahead of the judgment.
fn right_lost_across_a_delivery(sibling: Sibling) {
    const LOST: Reading = Reading::Delivered {
        prior: (2, 1),
        behind: (1, 1),
    };
    let run = held_write(
        Layout::Shared,
        Late::Written,
        key(2),
        sibling,
        Mode::ExtraRight,
    );
    assert_eq!(
        (&run.hold.order[..], run.hold.kept(), run.ended.is_none()),
        (&[LOST, HELD][..], false, true),
        "premise: the delivery across which the count fell from two to one is the last one read, the service pass \
         behind it held the slot, and the run ended at its broken hold"
    );
    released_by_its_terminal(&run, sibling);
}

/// The proof that a delivery behind which the count differs from its reading ahead of it ends the deliveries. The
/// case orders two and the run reads one.
#[test]
#[should_panic(
    expected = "between the abort and the reservations each service pass returns nothing and holds the slot whose write is at the device"
)]
fn negative_control_a_right_lost_across_a_sibling_s_terminal_ends_the_deliveries_and_fails_the_hold_judgment()
 {
    right_lost_across_a_delivery(Sibling::AfterEnd);
}

/// The proof that the hold judgment reads the pair ahead of a delivery. The case orders one delivery, so the run
/// reads as many as a kept hold's, and that one pair alone tells the two apart.
#[test]
#[should_panic(
    expected = "between the abort and the reservations each service pass returns nothing and holds the slot whose write is at the device"
)]
fn negative_control_a_right_lost_across_one_poll_fails_the_hold_judgment_by_its_prior_reading() {
    right_lost_across_a_delivery(Sibling::OnePollAfterEnd);
}

/// The proof that a delivery of both siblings in one poll holds each token to its own status. The volume counts one
/// written and one failed terminal whichever sibling failed, and the two statuses the run expects are the two the
/// device delivers, so the token each status stands under alone tells a run whose statuses are crossed: a judgment
/// that compares the statuses without their tokens lets this run go on.
#[test]
#[should_panic(
    expected = "the device delivered each released command's completion under its own token with the status the run scripts for it"
)]
fn negative_control_sibling_statuses_crossed_in_one_poll_fail_the_completion_premise() {
    held_write(
        Layout::Shared,
        Late::Failed,
        key(2),
        Sibling::OnePollAfterEnd,
        Mode::CrossedStatus,
    );
}

/// The proof that the refill's expected member carries a present expiry pair. Under a clock with no trusted reading
/// the neighbour's publication binds an absent pair, as fill B's would, so the two would compare equal. The control
/// plants no pair with one field zero.
#[test]
#[should_panic(
    expected = "ahead of the terminals the neighbour's entry carries a present portable expiry pair"
)]
fn negative_control_a_publication_under_an_untrusted_clock_fails_the_expiry_premise() {
    held_write(
        Layout::Shared,
        Late::Written,
        key(2),
        Sibling::BeforeEnd,
        Mode::UntrustedClock,
    );
}

/// The read after the landing expects the stale image's own identity, fill A's key and allocation, the state in
/// which the header's identity check admits the stale image: the read delivers bytes of fill A's payload from the
/// extent fill B owns, which the scenario asserts as the control's premise. The control takes that one read and
/// no keyed read, so it judges the read alone.
#[test]
#[should_panic(expected = "a read of the reused extent was not refused by identity with no byte")]
fn negative_control_a_read_that_expects_the_stale_identity_fails_the_refusal_judgment() {
    let run = held_write(
        Layout::Shared,
        Late::Written,
        key(2),
        Sibling::BeforeEnd,
        Mode::StaleIdentity,
    );
    let landing = landed(&run);
    assert!(
        landing.keyed.is_none(),
        "premise: the control's landing holds the raw read alone"
    );
    read_refused_by_identity(landing.read, HeaderMismatch::Key);
}

/// The proof that the refusal judgment of the stale-attempt tests requires its keyed read. The control asserts as
/// its premises that the run's landing holds a keyed read and, by judging it, that the run passes the judgment.
/// The keyed read is then withheld from the run's readings, and the judgment fails on the missing observation,
/// ahead of its comparison of either read, where it would pass on the lease's read alone.
#[test]
#[should_panic(expected = "the landing holds no keyed read of the refill's key")]
fn negative_control_a_landing_without_its_keyed_read_fails_the_refusal_judgment() {
    let mut run = held_write(
        Layout::Shared,
        Late::Written,
        key(2),
        Sibling::BeforeEnd,
        Mode::Landing,
    );
    assert!(
        landed(&run).keyed.is_some(),
        "premise: ahead of the plant the run recorded its keyed read of the refill's key"
    );
    refused_by_identity(landed(&run), HeaderMismatch::Key);
    let landing = (run.landing.as_mut()).expect("premise: the run reached its landing");
    landing.keyed = None;
    refused_by_identity(landing, HeaderMismatch::Key);
}

/// The proof that the recovery judgment reads a member as a capture copies it. Behind the service after the late
/// terminal the neighbour's byte tail is changed by hand. The membership's step words and counts, the index's
/// words and the bindings are as they were, and the one member's entry differs from its earlier reading in its
/// byte tail alone; the control asserts both as its premise, and the judgment fails on the member's entry, in the
/// run's one window.
#[test]
#[should_panic(expected = "a terminal behind the fill's end changed a member's entry")]
fn negative_control_a_member_s_tail_changed_behind_the_terminal_fails_the_recovery_judgment() {
    let run = held_write(
        Layout::Shared,
        Late::Failed,
        key(A_KEY),
        Sibling::BeforeEnd,
        Mode::TailChanged,
    );
    let ended = held_until_its_terminal(&run, Sibling::BeforeEnd);
    assert_eq!(
        ended.judged(),
        [(AHEAD, SERVED, false)],
        "premise: the failed late terminal is the one terminal behind the fill's end, so the run has one window"
    );
    let (before, after) = (&ended.before, &ended.late.recovery);
    assert!(
        (&after.steps, after.counts, after.index, after.bindings)
            == (&before.steps, before.counts, before.index, before.bindings),
        "premise: the plant changes no step word, count, index word or binding"
    );
    let ([was], [is]) = (&before.entries[..], &after.entries[..]) else {
        panic!("premise: each reading holds one member, the neighbour");
    };
    let planted = CaptureEntry {
        tail: was.entry.tail ^ 1,
        ..was.entry.clone()
    };
    assert!(
        was.entry.slot() == ended.near_id.slot_index()
            && is.identity == was.identity
            && is.entry == planted,
        "premise: the two readings' entries differ in the neighbour's byte tail alone"
    );
    recovery_reads_the_same(ended);
}

/// The proof that the media judgment holds a written terminal's recorded attempt to the range its command
/// submitted. The device is scripted to misdirect the held command: it lands the command's bytes on the
/// equal-length range next behind the command's own, inside fill A's extent, leaves the command's own range
/// holding what it held and reports the write complete. The hold, its release and the recovery judgment pass on
/// that run, and the media behind the terminal equals its earlier reading with the recorded attempt applied where
/// the device recorded it. The control asserts those as its premises. They take the attempt's bytes from the
/// device's record and do not compare them with the bytes the command submitted. The media judgment fails on the
/// attempt's range, in the run's one window.
#[test]
#[should_panic(expected = "a written terminal's recorded attempt lies off its command's range")]
fn negative_control_a_landing_scripted_off_its_command_s_range_fails_the_media_judgment() {
    let run = held_write(
        Layout::Shared,
        Late::OffRange,
        key(2),
        Sibling::BeforeEnd,
        Mode::Kept,
    );
    let ended = held_until_its_terminal(&run, Sibling::BeforeEnd);
    recovery_reads_the_same(ended);
    assert_eq!(
        ended.judged(),
        [(AHEAD, SERVED, true)],
        "premise: the late terminal is the one terminal behind the fill's end, so the run has one window, and \
         the misdirected command records an attempt"
    );
    let (before, late) = (&ended.before, &ended.late);
    let attempt = (late.attempt.as_ref()).expect("the attempt the premise read");
    let landed = landed_range(attempt);
    assert_eq!(
        (landed.start, landed.len()),
        (late.submitted.end, late.submitted.len()),
        "premise: the device recorded the attempt on the equal-length range next behind the command's own"
    );
    let mut applied = before.media.clone();
    applied[landed].copy_from_slice(&attempt.bytes);
    assert!(
        applied != before.media && late.recovery.media == applied,
        "premise: the media behind the terminal is its earlier reading with the attempt applied where the device \
         recorded it, which changes that reading, so the command's own range holds what it held"
    );
    terminals_move_their_own_bytes_alone(ended);
}

/// The proof that the snapshot reads an absent binding from a lookup's proof alone. Behind the service after the
/// late terminal a lookup proves fill A's key absent, and an index pair for that key that names fill A's ended
/// allocation is then planted by hand. The lookup of the key in the snapshot behind the plant is refused
/// `Contended`, which grants no lease and proves no absence, and the snapshot fails on it where a reading of every
/// refusal as an absent binding would find the two snapshots equal. The expected text names that snapshot's phase
/// and fill A's key, so a refusal of another snapshot or of another probed key fails the control; a run whose
/// snapshot behind the plant returns ends in another failure.
#[test]
#[should_panic(expected = "behind the service: the lookup of fill A's key was refused Contended")]
fn negative_control_a_stale_pair_for_the_ended_fill_s_key_fails_the_snapshot() {
    held_write(
        Layout::Shared,
        Late::Failed,
        key(2),
        Sibling::BeforeEnd,
        Mode::StalePair,
    );
}

impl<D: Disk> Volume<'_, '_, TestPlatform, D> {
    /// Applies a written terminal of `units` units to the write set of `token`'s command once more, as a volume that
    /// compares no token with the commands it has ended does.
    pub(crate) fn count_again(&mut self, token: CommandToken, units: u32) {
        let set = self.bound.iter().find_map(|&(bound, owner)| match owner {
            Bound::Write { set, .. } if bound == token => Some(set),
            _ => None,
        });
        let slot = set.expect("the token of a write").slot;
        self.apply_write(slot, Ending::Written, ExtentLocator::new(0, units).unwrap());
    }
}

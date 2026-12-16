//! The fill write path's in-flight right and its write-set array over the simulated device: a set's first command of an interval with nothing outstanding installs the set's one right from a zero count on its `Filling` slot before the driver call, in the set's first interval and again in a second one, and panics before that call when the slot's word refuses the install; and when the array is full while an ended fill's write is still at the device, a new fill's first receive leaves two sets in the array, where it leaves one when that write completed first, and once the held write and the new fill's tail write have reached their terminals the ended fill's slot counts no right and the new fill's progress holds its tail's units as completed.
//!
//! The held-write scenario ([`held_write`]) follows that right from an ended fill to the reuse of its extent. Each run installs one of two fixed pairs of hash keys ([`Layout`]) ahead of its first publication, so the index routes and the slots' placement are the same in every run under a pair; the property tests run under both pairs and each control under the first. Fill A's record is three write commands: one payload command ends in a failed status and the command that carries the header is held at the device. The payload commands reach their terminals before the owner aborts the fill or, held until then, behind that abort, ahead of the first service pass or behind it, where one failed and one written terminal find the write set of an ended fill. The owner aborts the fill, the held command reaches its late terminal, written or failed, and fill B of A's size takes the freed extent under another key or under A's key again. The two stale-attempt tests and two controls, the one whose read expects the stale identity and the one that withholds the keyed read, run the written arm and ask for the landing: in their runs the attempt the device recorded for the held command is then landed on the media again, a completed write the device applies twice, which is a fault outside the device's contract; no other run lands it. Each failed status is one the test injects on the simulated device, under which the device moves no byte of the command. The scenario asserts its premises, judges in place fill B's read-back, the bindings behind the refill and the keyed read of the refill's key, and returns its other readings; each test judges the readings of its property:
//! - until the held command's terminal the slot counts one right, service holds the slot and no reservation receives a unit of the extent, whether its siblings' terminals precede the fill's end or follow it; the terminal, of either status, releases the right, and the extent is granted again;
//! - no terminal behind the fill's end changes what a recovery reads: the metadata region's bytes, the index's sequence word, count of visible keys and bindings, the membership with its entries and the neighbour's bytes are equal ahead of the first of those terminals and behind the service after the last; a written terminal changes the bytes of its own command's range alone, and a terminal of the injected failed status moves no byte;
//! - after the landing one held slot names the extent, fill B's read, through its lease and by its key, ends in the header's identity refusal with no byte delivered, and the neighbour reads its own bytes.

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;

use super::super::allocation::AllocationId;
use super::super::attempt_tests::service;
use super::super::budget::WorkBudget;
use super::super::device::sim::{Attempt, Fault};
use super::super::device::{DeviceStatus, IO_UNIT, Operation, PoolKind};
use super::super::extent::ExtentLocator;
use super::super::free::WINDOW;
use super::super::grace_tests::refs;
use super::super::hit_tests::published;
use super::super::ledger::SlotPartition;
use super::super::lookup_tests::lookup;
use super::super::owner::{Pool, Storage};
use super::super::owner_fixture::{write_tokens, writes_from};
use super::super::publish_tests::{RETRIES, TRIES, budget, key};
use super::super::record::HeaderMismatch;
use super::super::recovery::CaptureEntry;
use super::super::tables::{SlotIndex, SlotState};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    DEPTH, Device, MEDIA, ample_io, arena_with, device_byte, drive, read_back, settle, step,
};
use super::super::word;
use super::super::writable_tests::{bytes, partition, reserve, reserve_at, wide, wide_over};
use super::super::{CacheVersion, LookupError, RawPartition, ReserveError};
use super::volume_tests::{TICK, TestVolume, arena, attach, storage, write, write_set};
use super::write_guard::{self, Guarded};
use super::{KeyReadError, RawRead, ReadStatus};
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

/// The same when the slot's word holds every reserved bit.
#[test]
fn a_first_submit_on_every_reserved_bit_panics_before_the_driver_call() {
    first_submit_panics_on(|current| current | word::RESERVED);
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

/// The count of a slot that a lease publication with no follower published, while its publisher holds the lease:
/// the anchor's right and the publisher's. The scenario holds the neighbour's lease and fill B's to its end, and
/// every lease a lookup or a read takes beside them is returned before a count is read.
const PUBLISHED: usize = 2;

/// A snapshot's phase, as a refused lookup names it: ahead of the first terminal behind the fill's end.
const AHEAD: &str = "ahead of the terminals";

/// The phase behind the service after the late terminal.
const SERVED: &str = "behind the service";

/// The phase behind the refill.
const REFILLED: &str = "behind the refill";

/// The pair of hash keys a run installs, named by the slot layout it gives. The pool's eight slots are two
/// placement windows of [`WINDOW`] slots, and a keyed reservation takes the lowest free slot of the window its
/// key's fingerprint names. The keyed hash therefore decides whether fill A's slot is the one behind the
/// neighbour's and whether a refill under another key takes fill A's slot again. Each pair fixes one layout, which
/// the scenario asserts as a premise.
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

/// The status of the late terminal that ends fill A's held write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Late {
    Written,
    Failed,
}

/// When the terminals of fill A's two payload commands, the siblings of the held one, reach the volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sibling {
    /// Before the owner aborts the fill, so the held command alone is outstanding at the abort.
    BeforeEnd,
    /// Behind the abort: both payload commands are held with the header's until the fill has ended, so a failed
    /// and a written terminal reach the set of an ended fill while the header's command is still at the device.
    AfterEnd,
    /// Behind the abort and the first service pass: the payload commands are held as under [`Sibling::AfterEnd`]
    /// until service has passed over the ended fill's slot once, so their terminals reach the set of a fill whose
    /// slot a service pass has held. A second service pass runs behind them.
    AfterService,
}

/// How far a run goes and which state a negative control plants in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Steps 1 to 7: the hold, the late terminal and the refill.
    Reuse,
    /// Steps 1 to 8: the recorded attempt also lands again on the reused extent.
    Landing,
    /// A control: the slot's count is set to zero while the held command is outstanding.
    ZeroCount,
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

/// The readings of a kept hold: the slot's two counts, what service returned and held, and the volume's write sets.
const KEPT: ([usize; 2], (usize, usize), u32) = ([1, 1], (0, 1), 1);

/// The readings of a freed slot: what the service after the terminal returned and held, and the slot's state.
const FREED: ((usize, usize), SlotState) = ((1, 0), SlotState::Free);

/// What the scenario read while fill A's header write was held.
struct Hold {
    /// The slot's count ahead of the abort, with the held command outstanding, and again after the abort, the
    /// service and the reservations. The siblings' terminals precede the first reading under
    /// [`Sibling::BeforeEnd`] and lie between the two under [`Sibling::AfterEnd`] and [`Sibling::AfterService`].
    count: [usize; 2],
    /// The volume's write sets after the abort.
    sets: u32,
    /// Obligations service returned and slots it held in its last pass ahead of the reservations. Under
    /// [`Sibling::AfterService`] that is the pass behind the siblings' terminals where the pass ahead of them
    /// returned nothing and held the slot, and the pass ahead of them where it did not.
    pass: (usize, usize),
    /// Reservations the storage granted before it refused one.
    granted: usize,
    /// Why the storage refused that one.
    refusal: ReserveError,
    /// The bytes the pool ledger's raw partition counts free at that refusal.
    free: usize,
    /// Whether a granted reservation shares a unit with fill A's extent.
    overlap: bool,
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

/// What the scenario read from the late terminal to the service behind it.
struct Ended {
    /// The slot's count once the device settled.
    count: usize,
    /// The volume's write sets once the device settled.
    sets: u32,
    /// Obligations the service after the terminal returned and slots it held.
    pass: (usize, usize),
    /// The slot's state after that service.
    state: SlotState,
    /// The pool ledger's two partitions before fill A and after that service.
    ledger: [(RawPartition, SlotPartition); 2],
    /// What a recovery reads, before the first terminal behind the fill's end and after that service.
    recovery: [Snapshot; 2],
    /// The metadata region's byte range on the media.
    metadata: Range<usize>,
    /// The neighbour extent's byte range on the media.
    neighbour: Range<usize>,
    /// The neighbour's allocation.
    near: AllocationId,
    /// The write attempt the device recorded for the held command, in the written arm.
    attempt: Option<Attempt>,
    /// The write attempts the device recorded for the siblings' terminals behind the fill's end: the unfaulted
    /// sibling's one under [`Sibling::AfterEnd`] and [`Sibling::AfterService`], and none under
    /// [`Sibling::BeforeEnd`].
    siblings: Vec<Attempt>,
}

/// What the scenario read after the held command's recorded attempt landed again on the reused extent.
struct Landing {
    /// How the read of fill B's object ended, and the count of payload bytes it delivered: the read through the
    /// lease fill B's publication returned, or the stale-identity control's raw read.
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
/// reading before the fill, since fill B then has no freed extent to take. It ends behind fill B's read where
/// `mode` asks for no landing and in the failed arm, which records no attempt to land. The stale-pair control's
/// run returns no readings: it fails at the snapshot behind its plant, or behind that snapshot where it returned.
struct Run {
    hold: Hold,
    /// The readings from the late terminal on, of a run whose hold kept.
    ended: Option<Ended>,
    /// The readings behind the stale landing, of a written arm whose terminal released the extent.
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
/// 2. Fill A receives its whole payload and submits its record as three write commands. A payload command is given
///    a failed status and the command that writes the header at the extent's first byte is held. Under
///    [`Sibling::BeforeEnd`] the device is stepped until the held command alone is outstanding; under
///    [`Sibling::AfterEnd`] and [`Sibling::AfterService`] both payload commands are held as well, so all three
///    stay outstanding.
/// 3. The owner aborts the fill. Where the payload commands are held, a snapshot of what a recovery reads is taken
///    and the payload commands are released together, so a failed and a written terminal reach the set of an ended
///    fill in one poll of the volume and leave the held command alone outstanding: ahead of the service under
///    [`Sibling::AfterEnd`], and under [`Sibling::AfterService`] behind a first service pass and ahead of a
///    second. Service runs, and reservations are taken until the storage refuses one; the reservations are then
///    cancelled, which returns their extents.
/// 4. Under [`Sibling::BeforeEnd`], a snapshot of what a recovery reads.
/// 5. The late terminal: the hold ends and the command executes, or it is first given a failed status and moves no
///    byte.
/// 6. Once the device settles: the count, the write sets, a second service, the ledger and a second snapshot. The
///    stale-pair control plants its pair ahead of that snapshot, behind a lookup that proves fill A's key absent,
///    and its run fails behind the snapshot where the snapshot returns.
/// 7. The fill service releases fill A's attempt record. Fill B of A's size takes A's extent, is published and
///    reads back its own bytes through the lease its publication returned. A third snapshot reads two visible
///    keys and the bindings of the three probed keys behind the refill: the refill's key bound to fill B, the
///    neighbour's key to the neighbour, and the remaining probed key to no object. A keyed read of the refill's
///    key then delivers fill B's own bytes. The scenario judges these in place.
/// 8. In the written arm, where `mode` asks for it, the attempt the device recorded for the held command lands on
///    the media again, and fill B's object, through its lease and by its key, and the neighbour are read.
fn held_write(layout: Layout, late: Late, refill: Key, sibling: Sibling, mode: Mode) -> Run {
    use super::super::volume_fixture::BUFFER;
    /// The failed status of the sibling's terminal and of the late terminal's failed arm.
    const FAILED: Fault = Fault::Status(DeviceStatus::Kernel(-libc::EIO));

    let mut storage = wide_over(4, 8, UNITS);
    // The index holds no key yet, so the fixed pair places every key of the run.
    let (k0, k1) = layout.hash_keys();
    storage.install_hasher(KeyHasher::with_key_pair(k0, k1));
    let storage = storage;
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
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
    let snapshot = |dev: &Device<'_, '_>, phase: &str| {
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
                    .expect("premise: a member's entry is copied"),
            })
            .collect();
        access.release();
        let mut reader = storage.register().expect("a registration");
        Snapshot {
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

    // Step 1. The neighbour is published as `published` publishes, under its own cache version.
    let near = bytes(300, 9);
    let mut fill = reserve_at(&storage, &key(9), NEAR_VERSION, 4, near.len() - 4)
        .expect("premise: the neighbour's reservation");
    dev.fill(&mut fill, &near);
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
    let mut a = reserve(&storage, &key(A_KEY), 4, len - 4).expect("premise: fill A's reservation");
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
    assert_eq!(
        a.receive(&mut dev.volume, &stale_payload, &mut ample_io()),
        Ok(len),
        "premise: fill A takes its whole payload"
    );
    let commands = writes_from(&dev.control, extent.start as u64);
    let [faulted, plain, header] = commands[..] else {
        panic!("premise: fill A's record is three write commands, not {commands:?}");
    };
    assert_eq!(
        writes_from(&dev.control, extent.start as u64 + 1),
        commands[..2],
        "premise: the last command writes the header at the extent's first byte"
    );
    dev.control.fault(faulted, FAILED);
    dev.control.hold(header);
    let behind = sibling != Sibling::BeforeEnd;
    if behind {
        dev.control.hold(faulted);
        dev.control.hold(plain);
    }
    // The commands at the device when the owner aborts: the held one, and beside it the two payload commands where
    // their terminals are to follow the fill's end.
    let at_abort = if behind { 3 } else { 1 };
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
        (at_abort, !behind, at_abort as usize),
        "premise: ahead of the abort the held command is outstanding, alone behind its sibling's failed terminal \
         or beside its two held siblings"
    );
    let held_count = pool.refs(slot);
    counts_published(&[near_slot], "ahead of the abort");
    if mode == Mode::ZeroCount {
        pool.set_refs(slot, 0);
    }

    // Step 3.
    a.abort();
    let ended_at = dev.volume.report();
    // What a recovery reads, with the count of write attempts the device has recorded.
    let reading = |dev: &Device<'_, '_>| (snapshot(dev, AHEAD), dev.control.attempts().len());
    let ahead = behind.then(|| reading(&dev));
    // Releases the two payload commands together and steps the device once: one tick posts both terminals, in the
    // order the device picks. That step's poll of the volume is the one poll ahead of the premise on the volume's
    // counters below, which therefore reads both terminals applied by it.
    let deliver_siblings = |dev: &mut Device<'_, '_>| {
        dev.control.release(faulted);
        dev.control.release(plain);
        step(&mut dev.volume, &dev.control, &mut Vec::with_capacity(16));
        assert_eq!(
            dev.control.outstanding(),
            1,
            "premise: one step of the device delivers both siblings' terminals behind the fill's end and keeps \
             the held command alone"
        );
    };
    let serve = || {
        let pass = storage
            .service(&mut WorkBudget::new(1 << 12))
            .expect("service");
        (pass.serviced, pass.held)
    };
    if sibling == Sibling::AfterEnd {
        deliver_siblings(&mut dev);
    }
    let mut pass = serve();
    // A first pass that broke the hold is the run's reading, and the siblings stay held.
    if sibling == Sibling::AfterService && pass == KEPT.1 {
        deliver_siblings(&mut dev);
        pass = serve();
    }
    let mut others = Vec::new();
    let refusal = loop {
        match storage.reserve(Some(0), Some(IO_UNIT), &mut budget()) {
            Ok(other) => others.push(other),
            Err(refusal) => break refusal,
        }
    };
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
        pass,
        granted: others.len(),
        refusal,
        free: partition(&storage).0.free,
        overlap: (others.iter()).any(|other| shares(on_device(other.locator()))),
    };
    if (hold.count, hold.pass, hold.sets) != KEPT || hold.overlap {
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
    let report = dev.volume.report();
    assert_eq!(
        (
            report.writes_done - ended_at.writes_done,
            report.writes_failed - ended_at.writes_failed
        ),
        (u64::from(behind), u64::from(behind)),
        "premise: between the fill's end and the late terminal the volume applies the siblings' terminals where \
         they were held, one written and one failed, and none where they were not"
    );

    // Step 4.
    let (before, from) = ahead.unwrap_or_else(|| reading(&dev));

    // Step 5.
    let report = dev.volume.report();
    let terminals = (report.writes_done, report.writes_failed);
    let recorded = dev.control.attempts().len();
    if late == Late::Failed {
        dev.control.fault(header, FAILED);
    }
    dev.control.release(header);
    settle(&mut dev.volume, &dev.control);
    let settled = dev.volume.report();
    let written = late == Late::Written;
    assert_eq!(
        (
            settled.writes_done - terminals.0,
            settled.writes_failed - terminals.1
        ),
        (u64::from(written), u64::from(!written)),
        "premise: the held command's one terminal reaches the volume with the arm's status"
    );
    let mut attempts = dev.control.attempts().split_off(recorded);
    assert_eq!(
        attempts.len(),
        usize::from(written),
        "premise: the held command moves its bytes once in the written arm and moves none in the failed arm"
    );
    let attempt = attempts.pop();
    assert!(
        attempt.as_ref().is_none_or(|attempt| {
            attempt.start as usize == extent.start && attempt.bytes.len() <= extent.len()
        }),
        "premise: the recorded attempt is the held command's, inside fill A's extent from its first byte"
    );
    let siblings = dev.control.attempts()[from..recorded].to_vec();
    assert!(
        siblings.len() == usize::from(behind)
            && (siblings.iter()).all(|attempt| {
                let end = attempt.start as usize + attempt.bytes.len();
                extent.start < attempt.start as usize && end <= extent.end
            }),
        "premise: behind the fill's end the unfaulted sibling moves its bytes once, inside fill A's extent past \
         its first byte, and the faulted one moves none"
    );

    // Step 6.
    let released = (pool.refs(slot), dev.volume.write_sets());
    counts_published(&[near_slot], "behind the late terminal");
    let last_pass = storage
        .service(&mut WorkBudget::new(1 << 12))
        .expect("service");
    settle(&mut dev.volume, &dev.control);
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
    let ended = Ended {
        count: released.0,
        sets: released.1,
        pass: (last_pass.serviced, last_pass.held),
        state: storage.slot_state(SlotIndex(slot)).expect("a slot").0,
        ledger: [before_fill, partition(&storage)],
        recovery: [before, snapshot(&dev, SERVED)],
        metadata: 0..pool.descriptor().geometry.metadata_units() as usize * IO_UNIT,
        neighbour: of_slot(neighbour.id().slot_index()),
        near: neighbour.id(),
        attempt,
        siblings,
    };
    // A later snapshot's refusal is none of the plant's: the control's run ends here where the snapshot behind the
    // plant returned.
    assert!(
        mode != Mode::StalePair,
        "the snapshot behind the planted pair returned, so no lookup of it was refused"
    );
    if (ended.pass, ended.state) != FREED || ended.ledger[0] != ended.ledger[1] {
        return Run {
            hold,
            ended: Some(ended),
            landing: None,
        };
    }

    // Step 7. The fill service releases fill A's departed attempt record, which a second attempt on A's key waits
    // for.
    service(&storage);
    let payload = bytes(len, 2);
    let lease = published(&storage, &mut dev, &refill, 4, &payload);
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
         in fill A's window, and a slot of the neighbour's window elsewhere"
    );
    let own = read_back(&mut dev.volume, &dev.control, &lease);
    assert_eq!(
        (own.status, own.bytes == payload),
        (ReadStatus::Complete, true),
        "fill B, on the freed extent, reads back its own bytes"
    );
    let behind_fill = snapshot(&dev, REFILLED);
    let behind_service = &ended.recovery[1];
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
        behind_fill.index.0 != behind_service.index.0
            && behind_fill.bindings != behind_service.bindings
            && behind_fill.entries != behind_service.entries
            && behind_fill.steps != behind_service.steps
            && behind_fill.counts != behind_service.counts,
        "premise: a publication moves the index's sequence word, a binding, the member entries, a slot's step \
         word and the membership's counts"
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

    // Step 8.
    let Some(attempt) = (ended.attempt.as_ref()).filter(|_| mode != Mode::Reuse) else {
        return Run {
            hold,
            ended: Some(ended),
            landing: None,
        };
    };
    let unit = dev.control.device(extent.start, IO_UNIT);
    dev.control.land_attempt(attempt);
    assert!(
        dev.control.device(extent.start, IO_UNIT) != unit,
        "premise: the landing changes the bytes of the extent's first unit"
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
        keyed = Some(found.map(|read| (read.status, read.bytes.len())));
        read_back(&mut dev.volume, &dev.control, &lease)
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
        read: (read.status, read.bytes.len()),
        keyed,
        neighbour: (near_read.status, near_read.bytes == near),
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

/// Plants an index pair for `key` that names `stale` and admits the key's tag in its chain's summary, past the
/// publication's bracket: the shard's sequence word and its count of visible keys stay as they were. A lookup of
/// `key` then reaches the pair, where a pair in the bucket alone leaves the summary to prove the key absent.
fn plant_stale_pair(storage: &Storage<TestPlatform>, key: &Key, stale: AllocationId) {
    let route = storage.route(key).expect("a route");
    let index = storage.index().expect("an index");
    let shard = index.image.shard(route.shard()).expect("a shard");
    // SAFETY: the index mapping is owned and initialized while the storage is live, which `index` checked, and
    // every shared field of a bucket and of a summary is an atomic.
    let (buckets, summaries) = unsafe {
        (
            shard.buckets(&index.mapping),
            shard.summaries(&index.mapping),
        )
    };
    (buckets[route.bucket()].plant(Identity::new(route.tag(), stale)))
        .expect("premise: the key's bucket has a free pair");
    summaries[route.bucket()].fetch_or(summary_bits(route.tag()), Ordering::Relaxed);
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
        "a reservation received a unit of an extent under a held write: service returned {} and held {}",
        hold.pass.0, hold.pass.1
    );
}

/// Judges the hold and its release. While the held command is outstanding the slot counts one right, the write set
/// outlives its fill, service holds the slot, and the storage refuses a reservation for want of units with the
/// fill's nine units held. The command's terminal releases the right and frees the write set, service then returns
/// the slot and leaves it free, and the pool ledger's partitions equal their reading before the fill. Returns the
/// readings from the terminal on; behind these judgments the scenario ran step 7, the refill of the freed extent.
fn held_until_its_terminal(run: &Run) -> &Ended {
    let hold = &run.hold;
    assert_eq!(
        hold.count, KEPT.0,
        "the slot counts one right while the held command is outstanding: ahead of the abort, and after the abort, \
         the service and the reservations, behind its siblings' terminals"
    );
    assert_eq!(
        (hold.pass, hold.sets),
        (KEPT.1, KEPT.2),
        "service returns nothing and holds the slot whose write is at the device, and the write set outlives its \
         fill"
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
    let [before, after] = ended.ledger;
    assert_eq!(
        after, before,
        "the pool ledger's partitions equal their reading before the fill"
    );
    ended
}

/// Judges that no terminal behind the fill's end changed what a recovery reads: the metadata region's bytes, the
/// neighbour's bytes, the index's sequence word, count of visible keys and bindings, and the membership with its
/// entries are equal before the first of those terminals and after the service behind the last. A snapshot copies
/// each slot of a nonzero step word, and a capture copies the members whose step lies in 1 to the insert step it
/// is cut at; the premise holds each reading's step words to the insert step that reading read, so the two sets
/// are one.
fn recovery_reads_the_same(ended: &Ended) {
    let [before, after] = &ended.recovery;
    for reading in [before, after] {
        let [_, _, inserted] = reading.counts;
        assert!(
            (reading.steps.iter()).all(|step| *step <= inserted),
            "premise: each member's step word lies in 1 to the insert step its snapshot read, so the snapshot \
             copied the members a capture cut at that step copies"
        );
    }
    let ((_, visible), [members, _, _]) = (before.index, before.counts);
    assert_eq!(
        (visible, members),
        (1, 1),
        "premise: the neighbour is the one visible key and the one member"
    );
    assert_eq!(
        (
            before.bindings,
            (before.entries.iter())
                .map(|member| (member.entry.slot(), member.entry.version))
                .collect::<Vec<_>>()
        ),
        (
            [Some(ended.near), None, None],
            vec![(ended.near.slot_index(), NEAR_VERSION.0)]
        ),
        "premise: the one binding and the one member entry name the neighbour, and the entry carries the \
         neighbour's cache version"
    );
    let (metadata, neighbour) = (ended.metadata.clone(), ended.neighbour.clone());
    assert!(
        after.media[metadata.clone()] == before.media[metadata],
        "a terminal behind the fill's end changed the metadata region's bytes"
    );
    assert!(
        after.media[neighbour.clone()] == before.media[neighbour],
        "a terminal behind the fill's end changed the neighbour's bytes"
    );
    assert_eq!(
        (after.index, after.bindings),
        (before.index, before.bindings),
        "a terminal behind the fill's end changed the index's sequence word, its count of visible keys or a binding"
    );
    assert_eq!(
        (&after.steps, after.counts),
        (&before.steps, before.counts),
        "a terminal behind the fill's end changed a slot's step word or a count of the membership"
    );
    assert_eq!(
        after.entries, before.entries,
        "a terminal behind the fill's end changed a member's entry"
    );
}

/// Judges that the terminals behind the fill's end moved the bytes of their own commands alone: the media differs
/// from its reading ahead of them by the attempts the device recorded for the written ones, each inside fill A's
/// extent by the scenario's premises, and a terminal of the injected failed status recorded none. With no written
/// terminal every byte of the media is equal.
fn terminals_move_their_own_bytes_alone(ended: &Ended) {
    let [before, after] = &ended.recovery;
    let mut expected = before.media.clone();
    for attempt in (ended.siblings.iter()).chain(&ended.attempt) {
        let at = attempt.start as usize;
        let range = at..at + attempt.bytes.len();
        assert!(
            expected[range.clone()] != attempt.bytes[..],
            "premise: a written command's bytes differ from the bytes its range held"
        );
        expected[range].copy_from_slice(&attempt.bytes);
    }
    assert!(
        after.media == expected,
        "the media behind the fill's end differs from its earlier reading with the written terminals' recorded \
         attempts applied: a terminal moved a byte outside its command's attempt, or a failed one moved a byte"
    );
}

/// The readings behind the landing, of a run whose hold kept and whose written terminal released the extent.
fn landed(run: &Run) -> &Landing {
    (run.landing.as_ref())
        .expect("premise: the held write ended written and released its extent, so its attempt landed again")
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

/// Step 8's judge of the stale-attempt tests: the read through the lease and the keyed read of the refill's key
/// were each refused by identity. A landing that holds no keyed read fails it. So does a keyed read that the
/// volume refused ahead of the device read, at its registration, its lookup or the read's admission: no header
/// was checked, so no identity refused it.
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
/// lie outside the fill's extent. The held write's written terminal releases the right, service returns the slot,
/// and a fill of the same size under another key takes the extent and reads back its own bytes. The terminal
/// changes nothing a recovery reads, and the media differs from its reading before the terminal by the held
/// command's recorded attempt alone.
#[test]
fn a_reservation_for_the_units_of_an_ended_fill_is_refused_until_its_held_write_ends() {
    under_each_layout(|layout| {
        let run = held_write(
            layout,
            Late::Written,
            key(2),
            Sibling::BeforeEnd,
            Mode::Reuse,
        );
        let ended = held_until_its_terminal(&run);
        recovery_reads_the_same(ended);
        assert!(
            ended.attempt.is_some(),
            "premise: the written arm records one attempt"
        );
        terminals_move_their_own_bytes_alone(ended);
    });
}

/// The failed arm: the held write ends in the failed status the test injects, a fault under which the device moves
/// no byte. The same hold and release, with the refill under the ended fill's own key, and the terminal moves no
/// byte of the media.
#[test]
fn a_reservation_for_the_units_of_an_ended_fill_is_refused_until_its_held_write_fails() {
    under_each_layout(|layout| {
        let run = held_write(
            layout,
            Late::Failed,
            key(A_KEY),
            Sibling::BeforeEnd,
            Mode::Reuse,
        );
        let ended = held_until_its_terminal(&run);
        recovery_reads_the_same(ended);
        terminals_move_their_own_bytes_alone(ended);
    });
}

/// The siblings' terminals behind the fill's end. Both payload commands are held beside the header's and released
/// once the owner has aborted the fill, so a failed and a written terminal reach the write set of an ended fill
/// while the header's command is still at the device. Those terminals release nothing and free no set: behind them
/// the slot counts one right, service holds the slot, and the reservations lie outside the fill's extent. The held
/// write then ends in the injected failed status, which releases the right, and a fill of the same size under
/// another key takes the extent. The three terminals behind the fill's end change nothing a recovery reads, and
/// the media differs from its reading ahead of them by the written sibling's recorded attempt alone.
#[test]
fn a_reservation_for_the_units_of_an_ended_fill_is_refused_through_late_sibling_terminals() {
    under_each_layout(|layout| {
        let run = held_write(layout, Late::Failed, key(2), Sibling::AfterEnd, Mode::Reuse);
        let ended = held_until_its_terminal(&run);
        recovery_reads_the_same(ended);
        terminals_move_their_own_bytes_alone(ended);
    });
}

/// The siblings' terminals behind the first service pass. Both payload commands are held beside the header's
/// through the abort and one service pass, which returns nothing and holds the slot, and are then released, so a
/// failed and a written terminal reach the write set of an ended fill whose slot service has passed over. Those
/// terminals release nothing and free no set: the service pass behind them holds the slot again, the slot counts
/// one right, and the reservations lie outside the fill's extent. The held write then ends written, which releases
/// the right, and a fill of the same size under the ended fill's key takes the extent. The three terminals behind
/// the fill's end change nothing a recovery reads, and the media differs from its reading ahead of them by the
/// recorded attempts of the written sibling and of the held command alone.
#[test]
fn a_reservation_for_the_units_of_an_ended_fill_is_refused_through_terminals_behind_a_service() {
    under_each_layout(|layout| {
        let run = held_write(
            layout,
            Late::Written,
            key(A_KEY),
            Sibling::AfterService,
            Mode::Reuse,
        );
        let ended = held_until_its_terminal(&run);
        recovery_reads_the_same(ended);
        assert_eq!(
            (ended.siblings.len(), ended.attempt.is_some()),
            (1, true),
            "premise: the written sibling and the held command each record one attempt"
        );
        terminals_move_their_own_bytes_alone(ended);
    });
}

/// The held write's recorded attempt lands again on the extent fill B reused under another key, in fill A's slot
/// under one layout and in a slot of the other window, with fill A's slot free, under the other. The header on
/// the extent's first unit then names fill A's key, so fill B's read ends `HeaderMismatch::Key` with no byte
/// delivered; one held slot names the extent and the neighbour reads its own bytes. Fill B's allocation differs
/// from fill A's as well and the refusal names the key first, so this case does not isolate the key comparison;
/// the same-key case isolates the allocation's.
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

/// Runs the scenario with the slot's count set to zero while the held command is outstanding and judges step 3's
/// no-overlap reading, which that state fails: service returns the slot under the write, and a reservation
/// receives units of the fill's extent.
fn count_planted_to_zero(sibling: Sibling) {
    let run = held_write(
        Layout::Shared,
        Late::Written,
        key(2),
        sibling,
        Mode::ZeroCount,
    );
    assert_eq!(
        (run.hold.count[0], run.hold.pass),
        (1, (1, 0)),
        "premise: the slot counted its right until the plant, and service then returned it under the write"
    );
    no_reservation_overlaps(&run.hold);
}

/// The slot's count is set to zero while the held command is outstanding, the state a release at the sibling's
/// failed terminal would leave: service returns the slot under the write, and a reservation receives units of the
/// fill's extent.
#[test]
#[should_panic(expected = "a reservation received a unit of an extent under a held write")]
fn negative_control_a_count_planted_to_zero_under_the_held_write_fails_the_no_overlap_judgment() {
    count_planted_to_zero(Sibling::BeforeEnd);
}

/// The same plant where the siblings' terminals follow the fill's end: behind them the count is zero, the state a
/// release at one of those terminals would leave, so service returns the slot under the held write and a
/// reservation receives units of the fill's extent.
#[test]
#[should_panic(expected = "a reservation received a unit of an extent under a held write")]
fn negative_control_a_count_planted_to_zero_before_late_siblings_fails_the_no_overlap_judgment() {
    count_planted_to_zero(Sibling::AfterEnd);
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
/// byte tail alone; the control asserts both as its premise, and the judgment fails on the member's entry.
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
    let ended = held_until_its_terminal(&run);
    let [before, after] = &ended.recovery;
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
        was.entry.slot() == ended.near.slot_index()
            && is.identity == was.identity
            && is.entry == planted,
        "premise: the two readings' entries differ in the neighbour's byte tail alone"
    );
    recovery_reads_the_same(ended);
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

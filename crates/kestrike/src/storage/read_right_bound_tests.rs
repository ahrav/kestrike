//! The read keeps the lease's right in place of a new one, so the
//! object's count stays within the `C + 1` the lookup's retain bound holds it
//! to.
//!
//! The test publishes one object on a storage with C = 8 and holds every
//! one of its C rights in leases: the publisher's and seven registered
//! lookups', a count of C + 1 with the anchor. `Volume::read` then takes the
//! publisher's lease and its command is held on the device. The count read
//! under the held command is the judgment: it is still C + 1, and one more
//! lookup is still refused `RetainLimit`. The count falls by exactly one at
//! the read's last terminal, and once the other leases are dropped and the key
//! is invalidated, grace and service return the slot to `Free`.
//!
//! The sibling runs the same steps with one lease fewer, so one right is free.
//! The read leaves it free: the lookup under the held command is admitted and
//! brings the count to C + 1.
//!
//! Each run gathers what it saw into plain values, ends the scene, and the
//! test judges the values.

use super::ReadStatus;
use super::attempt_tests::invalidate;
use super::grace_tests::refs;
use super::hit_tests::{drain, last_read, published};
use super::lookup::LookupError;
use super::lookup_tests::lookup;
use super::publish_tests::{RETRIES, key};
use super::tables::{SlotIndex, SlotState};
use super::volume_fixture::{Device, arena, drive};
use super::writable_tests::{bytes, wide};

/// Rights one object admits: the `object_rights` of the storage.
const C: usize = 8;

/// What one run saw, in the order it happened.
#[derive(Debug)]
struct Seen {
    /// Registered lookups admitted before the read.
    hoarded: usize,
    /// The count with the publisher's lease and the hoarded leases held.
    before: usize,
    /// The refusal of one more lookup before the read, when the run asks for it.
    refused_before: Option<LookupError>,
    /// The count after `Volume::read` took the publisher's lease, its command held.
    held: usize,
    /// The refusal of one more lookup under the held command, `None` when admitted.
    refused_held: Option<LookupError>,
    /// The count after that lookup.
    probed: usize,
    /// The read's end and whether it delivered the payload.
    delivered: (ReadStatus, bool),
    /// The count after the read's last terminal.
    terminal: usize,
    /// The count and the slot's state after every lease is dropped, the key invalidated and the storage drained.
    end: (usize, SlotState),
}

/// Publishes one object, holds the publisher's lease and `lookups` registered lookups, probes one more lookup first when `probe_before`, reads the publisher's lease with the command held, probes one more lookup, releases the command and drains.
fn run(lookups: usize, probe_before: bool) -> Seen {
    let storage = wide(2, C);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(3 * 8192, 1);
    let k = key(1);
    let publisher = published(&storage, &mut dev, &k, 5, &payload);
    let slot = publisher.id().slot_index();
    let mut hoarder = storage.register().unwrap();
    let mut leases = Vec::with_capacity(C);
    for _ in 0..lookups {
        match lookup(&mut hoarder, &k, RETRIES) {
            Ok(lease) => leases.push(lease),
            Err(_) => break,
        }
    }
    let hoarded = leases.len();
    let before = refs(&storage, slot);
    let mut prober = storage.register().unwrap();
    let refused_before = if probe_before {
        lookup(&mut prober, &k, RETRIES).err()
    } else {
        None
    };

    let op = dev.volume.read(publisher, u64::MAX).unwrap();
    let token = last_read(&dev.control);
    dev.control.hold(token);
    let held = refs(&storage, slot);
    let probe = lookup(&mut prober, &k, RETRIES);
    let refused_held = probe.as_ref().err().copied();
    let probed = refs(&storage, slot);

    dev.control.release(token);
    let outcome = drive(&mut dev.volume, &dev.control, op);
    let delivered = (outcome.status, outcome.bytes == payload);
    let terminal = refs(&storage, slot);

    drop(probe);
    drop(leases);
    drop(prober);
    drop(hoarder);
    invalidate(&storage, &k).unwrap();
    drain(&storage);
    let end = (
        refs(&storage, slot),
        storage.slot_state(SlotIndex(slot)).unwrap().0,
    );
    Seen {
        hoarded,
        before,
        refused_before,
        held,
        refused_held,
        probed,
        delivered,
        terminal,
        end,
    }
}

/// With leases holding all C rights, a read of one lease leaves the count at C + 1 and the next lookup refused.
#[test]
fn a_read_of_one_of_c_leases_leaves_the_count_at_c_plus_one() {
    let seen = run(C - 1, true);

    // Premises: the leases hold every right, and the retain bound already refuses one more.
    assert_eq!(
        seen.hoarded,
        C - 1,
        "premise: seven lookups were admitted beside the publisher's lease: {seen:?}"
    );
    assert_eq!(
        seen.before,
        C + 1,
        "premise: the anchor and C rights are held before the read: {seen:?}"
    );
    assert_eq!(
        seen.refused_before,
        Some(LookupError::RetainLimit),
        "premise: one more lookup is refused RetainLimit before the read: {seen:?}"
    );
    assert_eq!(
        seen.delivered,
        (ReadStatus::Complete, true),
        "premise: the read was admitted and delivered the payload: {seen:?}"
    );

    // The judgment.
    assert_eq!(
        seen.held,
        C + 1,
        "the read kept the lease's right in place of a new one, so the count under the held command is C + 1: {seen:?}"
    );
    assert_eq!(
        (seen.refused_held, seen.probed),
        (Some(LookupError::RetainLimit), C + 1),
        "one more lookup under the held read is refused RetainLimit and the count stays C + 1: {seen:?}"
    );
    assert_eq!(
        seen.terminal, C,
        "the read's last terminal released exactly the one right it took over: {seen:?}"
    );
    assert_eq!(
        seen.end,
        (0, SlotState::Free),
        "with every lease dropped and the key invalidated, no right of the read remains and the slot is Free: {seen:?}"
    );
}

/// The sibling: with one right free, the read leaves it free and the next lookup takes it.
#[test]
fn a_read_of_one_of_fewer_leases_leaves_the_last_right_free() {
    let seen = run(C - 2, false);

    assert_eq!(
        (seen.hoarded, seen.before),
        (C - 2, C),
        "premise: six lookups and the publisher's lease hold C - 1 rights: {seen:?}"
    );
    assert_eq!(
        seen.delivered,
        (ReadStatus::Complete, true),
        "premise: the read was admitted and delivered the payload: {seen:?}"
    );

    assert_eq!(
        seen.held, C,
        "the read kept the lease's right in place of a new one, so the count under the held command is unchanged: {seen:?}"
    );
    assert_eq!(
        (seen.refused_held, seen.probed),
        (None, C + 1),
        "the right the read did not take admits one more lookup, which brings the count to C + 1: {seen:?}"
    );
    assert_eq!(
        seen.terminal, C,
        "the read's last terminal released exactly the one right it took over: {seen:?}"
    );
    assert_eq!(
        seen.end,
        (0, SlotState::Free),
        "with every lease dropped and the key invalidated, the slot is Free: {seen:?}"
    );
}

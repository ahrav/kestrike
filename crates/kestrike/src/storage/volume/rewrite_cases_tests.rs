use std::cell::Cell;
use std::rc::Rc;

use super::super::device::Operation;
use super::super::device::sim::Fault;
use super::super::failed_read_leaves_tests::held;
use super::super::lease::ExtentLease;
use super::super::maintain_tests::generous;
use super::super::owner::Storage;
use super::super::owner_fixture::{held_units, units_free};
use super::super::publish_tests::{TRIES, budget, key};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{Device, Unit, arena, receive_all, settle};
use super::super::writable_tests::{bytes, reserve};
use super::ReadStatus;
use super::authority_tests::Clock;
use super::read_count_tests::{THREE_UNITS, first_byte, publish, storage};
use super::rewrite_tests::{
    Ends, faulted, media, missing, primed, ranges, read_times, report, steps, tokens,
    until_rewrite_out, writes,
};
use crate::bind::DeviceKind;
use crate::failover::serving::Event;

fn publish_beside<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    n: u8,
) -> ExtentLease<'s, TestPlatform> {
    for _ in 0..2 {
        let _ = storage.maintain(&mut generous());
    }
    let payload = bytes(THREE_UNITS, u64::from(n));
    let mut fill = reserve(storage, &key(n), 0, payload.len()).unwrap();
    receive_all(&mut fill, &mut dev.volume, &dev.control, &payload, 4096);
    let mut ends = Ends::default();
    for _ in 0..16 {
        if fill.is_ready(&dev.volume) {
            break;
        }
        steps(dev, 1, &mut ends);
    }
    assert!(ends.done.is_empty(), "no read ends beside the fill");
    fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap()
}

fn expire(dev: &mut Device<'_, '_>) {
    dev.volume.authority.clock = Box::new(Clock(Rc::new(Cell::new(0))));
    dev.volume.authority_event(Event::Expire { now: 0 });
}

#[test]
fn a_rewrite_that_ends_short_removes_its_record_and_holds_its_place() {
    faulted(Fault::Short { units: 1 });
}

#[test]
fn a_rewrite_cut_behind_any_count_of_sectors_leaves_the_bytes_that_stood_and_removes_its_record() {
    for sectors in 0..=18 {
        faulted(Fault::TornWrite { sectors });
    }
}

#[test]
fn a_rewrite_on_a_drive_whose_unit_of_update_is_16_384_bytes_writes_the_same_bytes() {
    let _unit = Unit::hold(16_384);
    let storage = storage();
    let buffers = arena();
    let kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.rewrite_in_place(true);
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let start = first_byte(&storage, &lease);
    let laid = media(&dev, start);
    primed(&mut dev, &lease);
    read_times(&mut dev, &lease, 1);
    let commands = ranges(&dev);
    assert_eq!(commands.len(), 2, "the reading and its rewrite");
    assert_eq!(commands[1], (Operation::Write, commands[0].1));
    assert!(
        commands[0].1.byte_len() < 16_384,
        "premise: the rewrite is shorter than the unit of update"
    );
    assert_eq!(report(&dev).rewrites, 2);
    assert_eq!(media(&dev, start), laid);
    drop(lease);
    settle(&mut dev.volume, &dev.control);
    drop((dev, kind));
    faulted(Fault::TornWrite { sectors: 5 });
}

#[test]
fn a_volume_closed_under_a_rewrite_that_is_out_ends_its_hit_quiesced_and_changes_no_byte() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.rewrite_in_place(true);
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let other = publish(&storage, &mut dev, 2, THREE_UNITS);
    let (start, beside) = (first_byte(&storage, &lease), first_byte(&storage, &other));
    primed(&mut dev, &lease);
    let before = (media(&dev, start), media(&dev, beside));
    let sent = writes(&dev);
    let hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let mut ends = Ends::default();
    let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
    dev.control.hold(rewrite);
    let _ = dev.volume.close();
    dev.control.release(rewrite);
    steps(&mut dev, 6, &mut ends);
    assert_eq!(
        ends.status(hit),
        Some(ReadStatus::Quiesced),
        "{:?}",
        ends.done
    );
    assert_eq!((media(&dev, start), media(&dev, beside)), before);
    drop((lease, other));
}

#[test]
fn an_authority_lost_under_a_waiting_rewrite_sends_no_write_and_answers_no_held_hit() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.rewrite_in_place(true);
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    primed(&mut dev, &lease);
    let first = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let open = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let sent = tokens(&dev, Operation::Read);
    let fills = writes(&dev);
    dev.control.hold(sent[1]);
    let mut ends = Ends::default();
    steps(&mut dev, 3, &mut ends);
    assert!(ends.done.is_empty());
    expire(&mut dev);
    dev.control.release(sent[1]);
    steps(&mut dev, 6, &mut ends);
    for op in [first, open] {
        assert_eq!(
            ends.status(op),
            Some(ReadStatus::Quiesced),
            "{op:?}: {:?}",
            ends.done
        );
    }
    assert!(
        ends.bytes.is_empty(),
        "no byte leaves behind a lost authority"
    );
    assert_eq!(writes(&dev), fills, "no rewrite behind a lost authority");
    drop(lease);
    dev.volume.close();
}

#[test]
fn an_authority_lost_under_a_rewrite_that_is_out_answers_no_held_hit_and_changes_no_byte() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.rewrite_in_place(true);
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let start = first_byte(&storage, &lease);
    primed(&mut dev, &lease);
    let before = media(&dev, start);
    let sent = writes(&dev);
    let hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let mut ends = Ends::default();
    let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
    dev.control.hold(rewrite);
    expire(&mut dev);
    dev.control.release(rewrite);
    steps(&mut dev, 6, &mut ends);
    assert_eq!(
        ends.status(hit),
        Some(ReadStatus::Quiesced),
        "{:?}",
        ends.done
    );
    assert!(
        ends.bytes.is_empty(),
        "no byte leaves behind a lost authority"
    );
    assert_eq!(media(&dev, start), before);
    drop(lease);
    dev.volume.close();
}

#[test]
fn an_invalidation_under_a_rewrite_keeps_the_place_until_the_terminal_and_the_hit_completes() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.rewrite_in_place(true);
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let extent = held_units(&storage, lease.id());
    let payload = bytes(THREE_UNITS, 1);
    primed(&mut dev, &lease);
    let sent = writes(&dev);
    let hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let mut ends = Ends::default();
    let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
    dev.control.hold(rewrite);
    drop(lease);
    storage
        .invalidate(&key(1), TRIES, &mut budget())
        .expect("an acknowledged invalidation");
    assert!(missing(&storage, 1));
    let overlaps = |storage: &Storage<TestPlatform>, lease: &ExtentLease<'_, TestPlatform>| {
        let (start, units) = held_units(storage, lease.id());
        start < extent.0 + u64::from(extent.1) && extent.0 < start + u64::from(units)
    };
    let mut filled = Vec::new();
    for n in 2..=4 {
        let next = publish_beside(&storage, &mut dev, n);
        assert!(
            !overlaps(&storage, &next),
            "object {n} lies clear of the place under the rewrite"
        );
        filled.push(next);
    }
    for _ in 0..8 {
        let _ = storage.maintain(&mut generous());
    }
    assert!(
        !units_free(&storage, extent),
        "the place stays out of the free set under the rewrite"
    );
    assert!(ends.done.is_empty(), "the hit is held to the terminal");
    dev.control.release(rewrite);
    steps(&mut dev, 4, &mut ends);
    assert!(ends.complete(hit, &payload), "{:?}", ends.done);
    assert_eq!(report(&dev).rewrites, 2);
    settle(&mut dev.volume, &dev.control);
    for _ in 0..8 {
        let _ = storage.maintain(&mut generous());
    }
    assert!(
        units_free(&storage, extent),
        "behind the terminal the place returns to the free set"
    );
    let next = publish(&storage, &mut dev, 5, THREE_UNITS);
    assert_eq!(dev.read(&next), bytes(THREE_UNITS, 5));
    filled.push(next);
    drop(filled);
    settle(&mut dev.volume, &dev.control);
}

use std::collections::HashMap;

use super::super::device::sim::{Captured, Fault};
use super::super::device::{CommandToken, DeviceRange, Operation};
use super::super::extent::HOLD_LIMIT;
use super::super::failed_read_leaves_tests::{UNRECOVERED, held};
use super::super::lease::ExtentLease;
use super::super::lookup::LookupError;
use super::super::lookup_tests::lookup;
use super::super::maintain_tests::generous;
use super::super::owner::Storage;
use super::super::owner_fixture::{fill_holds, held_units, units_taken, write_holds};
use super::super::publish_tests::{TRIES, budget, key};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{Device, arena, settle, step};
use super::super::writable_tests::bytes;
use super::read_count_tests::{
    THREE_UNITS, count, first_byte, publish, storage, turn_off, turn_on,
};
use super::rewrite::REWRITE_WAIT;
use super::touches::PAGE_TOUCHES;
use super::{ReadCount, ReadEvent, ReadOp, ReadStatus};
use crate::bind::DeviceKind;

pub(super) const EXTENT: usize = 3 * 4_096;

pub(super) const BAR: u32 = 3 * PAGE_TOUCHES;

pub(super) fn report(dev: &Device<'_, '_>) -> ReadCount {
    dev.volume.read_count().expect("nvme counts")
}

pub(super) fn writes(dev: &Device<'_, '_>) -> usize {
    dev.control.accepted(Operation::Write)
}

pub(super) fn tokens(dev: &Device<'_, '_>, of: Operation) -> Vec<CommandToken> {
    let capture = dev.control.capture();
    assert!(!capture.overflow);
    (capture.events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                token, operation, ..
            } if operation == of => Some(token),
            _ => None,
        })
        .collect()
}

fn delivered(dev: &Device<'_, '_>, token: CommandToken) -> Option<usize> {
    (dev.control.capture().events.iter())
        .position(|event| matches!(event, Captured::Delivered { token: at, .. } if *at == token))
}

fn submitted(dev: &Device<'_, '_>, token: CommandToken) -> Option<usize> {
    (dev.control.capture().events.iter())
        .position(|event| matches!(event, Captured::Submitted { token: at, .. } if *at == token))
}

pub(super) fn ranges(dev: &Device<'_, '_>) -> Vec<(Operation, DeviceRange)> {
    let capture = dev.control.capture();
    assert!(!capture.overflow);
    (capture.events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                operation, device, ..
            } => Some((operation, device)),
            _ => None,
        })
        .collect()
}

pub(super) fn media(dev: &Device<'_, '_>, start: u64) -> Vec<u8> {
    let media = dev.control.shared_media();
    let at = start as usize;
    media.borrow()[at..at + EXTENT].to_vec()
}

#[derive(Default)]
pub(super) struct Ends {
    pub(super) done: Vec<(ReadOp, ReadStatus)>,
    pub(super) bytes: HashMap<ReadOp, Vec<u8>>,
}

impl Ends {
    pub(super) fn take(&mut self, out: &mut Vec<ReadEvent<'_>>) {
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { op, chunk, .. } => {
                    (self.bytes.entry(op).or_default()).extend_from_slice(chunk.bytes());
                }
                ReadEvent::Done { op, status, .. } => self.done.push((op, status)),
            }
        }
    }

    pub(super) fn status(&self, op: ReadOp) -> Option<ReadStatus> {
        (self.done.iter())
            .find(|(of, _)| *of == op)
            .map(|(_, status)| *status)
    }

    pub(super) fn complete(&self, op: ReadOp, payload: &[u8]) -> bool {
        self.status(op) == Some(ReadStatus::Complete)
            && self.bytes.get(&op).map(Vec::as_slice) == Some(payload)
    }
}

pub(super) fn poll(dev: &mut Device<'_, '_>, now: u64, ends: &mut Ends) {
    let mut out = Vec::with_capacity(16);
    dev.control.tick(64);
    let _ = dev.volume.poll_storage(now, &mut out);
    ends.take(&mut out);
}

pub(super) fn steps(dev: &mut Device<'_, '_>, count: usize, ends: &mut Ends) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..count {
        step(&mut dev.volume, &dev.control, &mut out);
        ends.take(&mut out);
    }
}

pub(super) fn read_times<'s>(
    dev: &mut Device<'s, '_>,
    lease: &ExtentLease<'s, TestPlatform>,
    times: u32,
) {
    for _ in 0..times {
        assert_eq!(dev.read(lease), bytes(THREE_UNITS, 1));
    }
}

pub(super) fn primed<'s>(dev: &mut Device<'s, '_>, lease: &ExtentLease<'s, TestPlatform>) {
    let first = (1..=BAR).find(|_| {
        read_times(dev, lease, 1);
        report(dev).rewrites == 1
    });
    assert!(
        first.is_some(),
        "premise: the first bar lies within one bar"
    );
    read_times(dev, lease, 1);
    assert_eq!(count(dev, lease), 1, "premise: one block a reading");
    read_times(dev, lease, BAR - 2);
    assert_eq!(
        report(dev).rewrites,
        1,
        "premise: one reading short of the second bar"
    );
    dev.control.clear_capture();
}

pub(super) fn until_rewrite_out(
    dev: &mut Device<'_, '_>,
    sent: usize,
    ends: &mut Ends,
) -> CommandToken {
    for _ in 0..8 {
        if writes(dev) > sent {
            break;
        }
        steps(dev, 1, ends);
    }
    assert_eq!(writes(dev), sent + 1, "premise: the rewrite is out");
    tokens(dev, Operation::Write)[0]
}

pub(super) fn missing(storage: &Storage<TestPlatform>, n: u8) -> bool {
    let mut reader = storage.register().unwrap();
    matches!(lookup(&mut reader, &key(n), 3), Err(LookupError::Missing))
}

#[test]
fn a_hit_at_its_bar_writes_what_it_read_over_the_same_range_and_the_next_bar_is_whole() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let start = first_byte(&storage, &lease);
    let laid = media(&dev, start);
    primed(&mut dev, &lease);
    let before = media(&dev, start);
    assert_eq!(before, laid, "the first rewrite changed no byte");
    let sent = writes(&dev);
    read_times(&mut dev, &lease, 1);
    assert_eq!(writes(&dev), sent + 1);
    let commands = ranges(&dev);
    assert_eq!(commands.len(), 2, "the reading and its rewrite");
    assert_eq!(commands[0].0, Operation::Read);
    assert_eq!(commands[1], (Operation::Write, commands[0].1));
    assert_eq!(commands[0].1.start(), start);
    assert_eq!(media(&dev, start), before, "no byte of the extent changed");
    let after = report(&dev);
    let len = u64::from(commands[0].1.byte_len());
    assert_eq!(
        (
            after.rewrites,
            after.rewritten_bytes,
            after.given_up,
            after.failed
        ),
        (2, 2 * len, 0, 0)
    );
    assert_eq!(count(&dev, &lease), 0);
    let mut reader = storage.register().unwrap();
    let found = lookup(&mut reader, &key(1), 3).expect("the object stays listed");
    assert_eq!(found.id(), lease.id(), "the same slot and incarnation");
    drop(found);
    read_times(&mut dev, &lease, BAR - 1);
    assert_eq!(report(&dev).rewrites, 2, "one reading short of the bar");
    read_times(&mut dev, &lease, 1);
    assert_eq!(report(&dev).rewrites, 3, "the next bar is whole");
    assert_eq!(media(&dev, start), before);
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_rewrite_goes_behind_the_open_read_of_its_object_and_a_new_read_goes_behind_the_rewrite() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let payload = bytes(THREE_UNITS, 1);
    primed(&mut dev, &lease);
    let first = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let open = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let sent = tokens(&dev, Operation::Read);
    assert_eq!(sent.len(), 2, "premise: both reads are out");
    let (first_token, open_token) = (sent[0], sent[1]);
    let fills = writes(&dev);
    dev.control.hold(open_token);
    let mut ends = Ends::default();
    steps(&mut dev, 3, &mut ends);
    assert!(
        ends.done.is_empty(),
        "the hit at its bar is held: {:?}",
        ends.done
    );
    assert_eq!(writes(&dev), fills, "no rewrite beside an open read");
    let new = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    steps(&mut dev, 3, &mut ends);
    assert_eq!(tokens(&dev, Operation::Read).len(), 2, "the new read waits");
    assert!(ends.done.is_empty());
    dev.control.release(open_token);
    steps(&mut dev, 6, &mut ends);
    for op in [first, open, new] {
        assert!(ends.complete(op, &payload), "{op:?}: {:?}", ends.done);
    }
    let rewrite = tokens(&dev, Operation::Write);
    assert_eq!(rewrite.len(), 1, "one rewrite");
    let new_token = tokens(&dev, Operation::Read)[2];
    let rewrite_sent = submitted(&dev, rewrite[0]);
    let rewrite_ended = delivered(&dev, rewrite[0]);
    assert!(delivered(&dev, first_token) < rewrite_sent);
    assert!(delivered(&dev, open_token) < rewrite_sent);
    assert!(rewrite_ended.is_some() && rewrite_ended < submitted(&dev, new_token));
    let order: Vec<ReadOp> = ends.done.iter().map(|(op, _)| *op).collect();
    assert_eq!(order, [open, first, new]);
    assert_eq!(report(&dev).rewrites, 2);
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_rewrite_that_waits_2_000_ticks_for_an_open_read_is_given_up_and_its_hits_go_on() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let payload = bytes(THREE_UNITS, 1);
    primed(&mut dev, &lease);
    let first = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let open = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let sent = tokens(&dev, Operation::Read);
    let fills = writes(&dev);
    dev.control.hold(sent[1]);
    let mut ends = Ends::default();
    poll(&mut dev, 1_000, &mut ends);
    poll(&mut dev, 1_000, &mut ends);
    let new = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    assert_eq!(REWRITE_WAIT, 2_000);
    for now in [1_001, 2_000, 2_999] {
        poll(&mut dev, now, &mut ends);
        assert!(ends.done.is_empty(), "held at {now}: {:?}", ends.done);
        assert_eq!(
            tokens(&dev, Operation::Read).len(),
            2,
            "the new read waits at {now}"
        );
    }
    poll(&mut dev, 3_000, &mut ends);
    assert!(ends.complete(first, &payload), "{:?}", ends.done);
    assert_eq!(tokens(&dev, Operation::Read).len(), 3, "the new read goes");
    let given_up = report(&dev);
    assert_eq!((given_up.rewrites, given_up.given_up), (1, 1));
    assert_eq!(writes(&dev), fills, "no rewrite was sent");
    dev.control.release(sent[1]);
    for _ in 0..4 {
        poll(&mut dev, 3_000, &mut ends);
    }
    assert!(ends.complete(open, &payload) && ends.complete(new, &payload));
    let mut later = Vec::new();
    for _ in 0..3 {
        let op = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        for _ in 0..4 {
            poll(&mut dev, 3_000, &mut ends);
        }
        assert!(ends.complete(op, &payload));
        later.push(report(&dev).rewrites);
    }
    assert_eq!(
        later,
        [1, 1, 2],
        "the count stands an eighth of the bar back, five touches, and two reads ended since"
    );
    drop(lease);
    for _ in 0..4 {
        poll(&mut dev, 3_000, &mut ends);
    }
}

pub(super) fn faulted(fault: Fault) {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let other = publish(&storage, &mut dev, 2, THREE_UNITS);
    let extent = held_units(&storage, lease.id());
    let start = first_byte(&storage, &lease);
    let payload = bytes(THREE_UNITS, 1);
    primed(&mut dev, &lease);
    let before = media(&dev, start);
    let sent = writes(&dev);
    let hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let mut ends = Ends::default();
    let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
    assert!(ends.done.is_empty(), "the hit is held behind its rewrite");
    dev.control.fault(rewrite, fault);
    steps(&mut dev, 4, &mut ends);
    assert!(ends.complete(hit, &payload), "{fault:?}: {:?}", ends.done);
    assert_eq!(
        media(&dev, start),
        before,
        "{fault:?}: the bytes that landed are the bytes that stood"
    );
    let after = report(&dev);
    assert_eq!((after.rewrites, after.failed), (1, 1), "{fault:?}");
    let pending = storage.live_pool().unwrap().failed_writes.leaving(0);
    let named = (lease.id().slot_index(), lease.id().incarnation());
    assert_eq!(pending.map(|(_, _, slot, low)| (slot, low)), Some(named));
    drop(lease);
    let _ = storage.maintain(&mut generous());
    assert!(missing(&storage, 1), "{fault:?}: the record left");
    assert!(!missing(&storage, 2), "{fault:?}");
    assert_eq!(dev.read(&other), bytes(THREE_UNITS, 2), "{fault:?}");
    settle(&mut dev.volume, &dev.control);
    for _ in 0..8 {
        let _ = storage.maintain(&mut generous());
    }
    let whole = u64::from(extent.1);
    assert_eq!(
        write_holds(&storage),
        (vec![(extent.0, whole)], whole),
        "{fault:?}: every unit that the write covered is held, and no other"
    );
    drop(other);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_rewrite_that_the_device_fails_removes_its_record_and_holds_its_place() {
    faulted(Fault::Status(UNRECOVERED));
}

/// The hold set takes no more entry when the rewrite fails. The place of the failed write still goes to no other
/// object, and fills go on elsewhere.
#[test]
fn a_rewrite_that_the_device_fails_keeps_its_place_where_the_hold_set_is_full() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let (start, len) = held_units(&storage, lease.id());
    primed(&mut dev, &lease);
    let sent = writes(&dev);
    let _hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let mut ends = Ends::default();
    let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
    fill_holds(&storage, HOLD_LIMIT);
    dev.control.fault(rewrite, Fault::Status(UNRECOVERED));
    steps(&mut dev, 4, &mut ends);
    assert_eq!(report(&dev).failed, 1, "premise: the rewrite failed");
    drop(lease);
    for _ in 0..8 {
        let _ = storage.maintain(&mut generous());
        settle(&mut dev.volume, &dev.control);
    }
    assert!(missing(&storage, 1), "the record left");
    assert!(
        write_holds(&storage).0.iter().all(|(_, units)| *units == 0),
        "premise: the hold set holds its planted entries alone"
    );
    assert!(
        units_taken(&storage, (start, len)),
        "no unit of the failed write's place is free"
    );
    let next = publish(&storage, &mut dev, 2, THREE_UNITS);
    let (next_start, next_len) = held_units(&storage, next.id());
    assert!(
        next_start + u64::from(next_len) <= start || start + u64::from(len) <= next_start,
        "the next object takes ({next_start}, {next_len}) of ({start}, {len})"
    );
    assert_eq!(dev.read(&next), bytes(THREE_UNITS, 2));
    drop(next);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_rewrite_with_one_write_slot_left_is_given_up_and_holds_no_hit() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    primed(&mut dev, &lease);
    let sent = writes(&dev);
    dev.volume.bound_open_writes(1);
    read_times(&mut dev, &lease, 2);
    let after = report(&dev);
    assert_eq!((after.rewrites, after.given_up), (1, 2));
    assert_eq!(writes(&dev), sent, "no rewrite was sent");
    dev.volume.bound_open_writes(u32::MAX);
    read_times(&mut dev, &lease, 1);
    assert_eq!(report(&dev).rewrites, 2, "the next reading tries again");
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn the_switch_turns_the_act_off_and_on_for_a_volume() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let fills = writes(&dev);
    read_times(&mut dev, &lease, 2 * BAR);
    assert_eq!(
        writes(&dev),
        fills,
        "a volume starts with the act off and sends no rewrite"
    );
    assert!(turn_on(&mut dev));
    read_times(&mut dev, &lease, BAR);
    assert_eq!(
        (report(&dev).rewrites, writes(&dev)),
        (1, fills + 1),
        "a bar of readings behind the switch holds the object's first bar"
    );
    turn_off(&mut dev);
    read_times(&mut dev, &lease, 2 * BAR);
    assert_eq!(writes(&dev), fills + 1, "no rewrite behind the switch");
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_one_page_record_a_two_command_record_and_the_kinds_ebs_and_hdd_are_never_rewritten() {
    const TWO_COMMANDS: usize = 3 * 8_192 + 100;
    for (kind, len) in [
        (DeviceKind::Nvme, 3_000),
        (DeviceKind::Nvme, TWO_COMMANDS),
        (DeviceKind::Ebs, THREE_UNITS),
        (DeviceKind::Hdd, THREE_UNITS),
    ] {
        let storage = storage();
        let buffers = arena();
        let _kind = held(kind);
        let mut dev = Device::new(&storage, &buffers);
        assert_eq!(turn_on(&mut dev), kind == DeviceKind::Nvme, "{kind}");
        let lease = publish(&storage, &mut dev, 1, len);
        let fills = writes(&dev);
        for _ in 0..8 * PAGE_TOUCHES {
            assert_eq!(dev.read(&lease), bytes(len, 1), "{kind} {len}");
        }
        assert_eq!(writes(&dev), fills, "{kind} {len}");
        if let Some(found) = dev.volume.read_count() {
            assert_eq!((found.rewrites, found.due), (0, 0), "{kind} {len}");
            assert!(found.past_bar > 0, "{kind} {len}: premise: past its bar");
        }
        assert_eq!(dev.read(&lease), bytes(len, 1), "{kind} {len}");
        assert_eq!(writes(&dev), fills, "{kind} {len}");
        drop(lease);
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn a_slot_invalidated_while_its_rewrite_waits_is_not_written_and_its_held_hit_ends_with_no_byte() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let payload = bytes(THREE_UNITS, 1);
    primed(&mut dev, &lease);
    let first = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let open = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let sent = tokens(&dev, Operation::Read);
    let fills = writes(&dev);
    dev.control.hold(sent[1]);
    let mut ends = Ends::default();
    steps(&mut dev, 3, &mut ends);
    assert!(ends.done.is_empty());
    storage
        .invalidate(&key(1), TRIES, &mut budget())
        .expect("an acknowledged invalidation");
    dev.control.release(sent[1]);
    steps(&mut dev, 4, &mut ends);
    assert!(
        ends.complete(open, &payload),
        "the read that was out when the key left ends as any read does: {:?}",
        ends.done
    );
    assert_eq!(
        ends.status(first),
        Some(ReadStatus::Quiesced),
        "the hit that was held is not released: {:?}",
        ends.done
    );
    assert!(!ends.bytes.contains_key(&first), "and no byte of it leaves");
    let after = report(&dev);
    assert_eq!(
        after.rewrites, 1,
        "no rewrite of a slot that left the index"
    );
    assert!(
        after.given_up >= 1,
        "the waiting rewrite was given up: {after:?}"
    );
    assert_eq!(
        writes(&dev),
        fills,
        "no write to a slot that left the index"
    );
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_volume_closed_under_a_waiting_rewrite_ends_its_held_hit_quiesced() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    primed(&mut dev, &lease);
    let first = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let _open = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let sent = tokens(&dev, Operation::Read);
    let fills = writes(&dev);
    dev.control.hold(sent[1]);
    let mut ends = Ends::default();
    steps(&mut dev, 3, &mut ends);
    assert!(ends.done.is_empty());
    let _ = dev.volume.close();
    dev.control.release(sent[1]);
    steps(&mut dev, 6, &mut ends);
    assert_eq!(
        ends.status(first),
        Some(ReadStatus::Quiesced),
        "{:?}",
        ends.done
    );
    assert_eq!(writes(&dev), fills, "a closed volume sends no rewrite");
    drop(lease);
}

fn one_reading_short<'s>(dev: &mut Device<'s, '_>, lease: &ExtentLease<'s, TestPlatform>, n: u8) {
    let payload = bytes(THREE_UNITS, u64::from(n));
    let before = report(dev).rewrites;
    let first = (1..=BAR).find(|_| {
        assert_eq!(dev.read(lease), payload);
        report(dev).rewrites == before + 1
    });
    assert!(
        first.is_some(),
        "premise: object {n}'s first bar lies within one bar"
    );
    assert_eq!(dev.read(lease), payload);
    let each = u32::from(count(dev, lease));
    assert!(
        (1..=2).contains(&each),
        "premise: one or two blocks a reading"
    );
    while u32::from(count(dev, lease)) + each < BAR {
        assert_eq!(dev.read(lease), payload);
    }
    assert_eq!(
        report(dev).rewrites,
        before + 1,
        "premise: object {n} stands one reading short of its bar"
    );
}

#[test]
fn behind_a_rewrite_that_the_device_failed_no_other_object_is_rewritten_and_none_leaves() {
    const OBJECTS: u8 = 4;
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let leases: Vec<_> = (1..=OBJECTS)
        .map(|n| publish(&storage, &mut dev, n, THREE_UNITS))
        .collect();
    for (n, lease) in (1..=OBJECTS).zip(&leases) {
        one_reading_short(&mut dev, lease, n);
    }
    let mut sent_and_failed = 0;
    for (n, lease) in (1..=OBJECTS).zip(&leases) {
        dev.control.clear_capture();
        let sent = writes(&dev);
        let hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let mut ends = Ends::default();
        for _ in 0..8 {
            if writes(&dev) > sent || !ends.done.is_empty() {
                break;
            }
            steps(&mut dev, 1, &mut ends);
        }
        if writes(&dev) > sent {
            let rewrite = tokens(&dev, Operation::Write)[0];
            dev.control.fault(rewrite, Fault::Status(UNRECOVERED));
            sent_and_failed += 1;
        }
        steps(&mut dev, 4, &mut ends);
        assert!(
            ends.complete(hit, &bytes(THREE_UNITS, u64::from(n))),
            "object {n}'s hit is answered whole: {:?}",
            ends.done
        );
    }
    let after = report(&dev);
    drop(leases);
    for _ in 0..8 {
        let _ = storage.maintain(&mut generous());
    }
    let gone = (1..=OBJECTS).filter(|n| missing(&storage, *n)).count();
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        (sent_and_failed, after.failed, gone),
        (1, 1, 1),
        "the device failed each rewrite it was sent; every object stood at its bar"
    );
}

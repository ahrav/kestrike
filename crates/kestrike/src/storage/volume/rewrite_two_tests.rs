use std::cell::Cell;

use super::super::device::sim::{Fault, SimControl};
use super::super::device::{CommandToken, DeviceRange, Operation, RefusalReason, SubmitRefusal};
use super::super::failed_read_leaves_tests::{UNRECOVERED, apart, held};
use super::super::lease::ExtentLease;
use super::super::maintain::Maintained;
use super::super::maintain_tests::{generous, watermarks};
use super::super::owner::Storage;
use super::super::owner_fixture::{held_units, units_free, write_holds};
use super::super::publish_tests::key;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{Device, ample_io, arena_with, settle};
use super::super::writable_tests::{bytes, reserve, wide_config, wide_from};
use super::authority::ServingClock;
use super::read_count_tests::{count, first_byte, publish, turn_on};
use super::rewrite::REWRITE_WAIT;
use super::rewrite_tests::{Ends, missing, poll, ranges, report, steps, tokens, writes};
use super::touches::PAGE_TOUCHES;
use super::{ReadOp, ReadStatus};
use crate::bind::DeviceKind;
use crate::failover::planned::Writes;

const LEN: usize = 3 * 8_192 + 2_000;
const UNITS: u32 = 7;

fn storage() -> Storage<TestPlatform> {
    let mut config = wide_config(8, 128);
    config.volume.maintenance = Some(watermarks(64, 1));
    config.volume.read_ahead = 1;
    (config.volume.read_ops, config.volume.read_commands) = (4, 4);
    wide_from(2, &config)
}

fn ask<'s>(
    dev: &mut Device<'s, '_>,
    lease: &ExtentLease<'s, TestPlatform>,
    deadline: u64,
) -> ReadOp {
    let op = dev.volume.read(lease.duplicate(), deadline).unwrap();
    dev.volume.grant_read(op).unwrap();
    op
}

fn granted(dev: &mut Device<'_, '_>, op: ReadOp, now: u64, ends: &mut Ends) {
    for _ in 0..16 {
        if ends.status(op).is_some() {
            return;
        }
        let _ = dev.volume.grant_read(op);
        poll(dev, now, ends);
    }
}

fn read_once<'s>(dev: &mut Device<'s, '_>, lease: &ExtentLease<'s, TestPlatform>) {
    let op = ask(dev, lease, u64::MAX);
    let mut ends = Ends::default();
    for _ in 0..16 {
        steps(dev, 1, &mut ends);
        if ends.status(op).is_some() {
            break;
        }
    }
    assert!(ends.complete(op, &bytes(LEN, 1)), "{:?}", ends.done);
}

fn primed<'s>(dev: &mut Device<'s, '_>, lease: &ExtentLease<'s, TestPlatform>) {
    let bar = UNITS * PAGE_TOUCHES;
    let first = (1..=bar).find(|_| {
        read_once(dev, lease);
        report(dev).rewrites == 1
    });
    assert!(first.is_some(), "premise: a first rewrite within one bar");
    read_once(dev, lease);
    let each = u32::from(count(dev, lease));
    assert!((2..=3).contains(&each), "premise: {each} blocks a reading");
    while u32::from(count(dev, lease)) + each < bar {
        read_once(dev, lease);
    }
    assert_eq!(report(dev).rewrites, 1, "premise: one reading short");
    dev.control.clear_capture();
}

fn both_out(dev: &mut Device<'_, '_>, ends: &mut Ends) -> [CommandToken; 2] {
    let sent = writes(dev);
    for _ in 0..8 {
        if writes(dev) > sent {
            break;
        }
        steps(dev, 1, ends);
    }
    let out = tokens(dev, Operation::Write);
    assert_eq!(out.len(), 2, "one turn sends both");
    [out[0], out[1]]
}

fn of(dev: &Device<'_, '_>, wanted: Operation) -> Vec<DeviceRange> {
    (ranges(dev).into_iter())
        .filter_map(|(operation, range)| (operation == wanted).then_some(range))
        .collect()
}

#[test]
fn a_record_read_in_two_commands_goes_back_in_two_over_their_ranges_and_its_hit_waits_for_both_ends()
 {
    for first_to_end in [0, 1] {
        let storage = storage();
        let buffers = arena_with(8, 4);
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        assert!(turn_on(&mut dev));
        let lease = publish(&storage, &mut dev, 1, LEN);
        let start = first_byte(&storage, &lease) as usize;
        let laid = dev.control.shared_media().borrow()[start..][..LEN].to_vec();
        primed(&mut dev, &lease);
        let hit = ask(&mut dev, &lease, u64::MAX);
        let mut ends = Ends::default();
        let out = both_out(&mut dev, &mut ends);
        for token in out {
            dev.control.hold(token);
        }
        let (read, written) = (of(&dev, Operation::Read), of(&dev, Operation::Write));
        assert_eq!(
            written,
            [read[1], read[0]],
            "each over its read's own range, the later part first"
        );
        assert_eq!(written[1].end(), written[0].start());
        let later = ask(&mut dev, &lease, u64::MAX);
        for at in [first_to_end, 1 - first_to_end] {
            steps(&mut dev, 3, &mut ends);
            assert!(ends.done.is_empty(), "a write is out: {:?}", ends.done);
            assert_eq!(dev.volume.tenure_writes(), Writes::Open);
            dev.control.release(out[at]);
        }
        granted(&mut dev, later, 0, &mut ends);
        for op in [hit, later] {
            assert!(ends.complete(op, &bytes(LEN, 1)), "{:?}", ends.done);
        }
        let len = u64::from(written[0].byte_len() + written[1].byte_len());
        let found = report(&dev);
        assert_eq!(
            (
                found.begun,
                found.rewrites,
                found.rewritten_bytes,
                found.off
            ),
            (2, 2, 2 * len, false)
        );
        assert_eq!(dev.volume.tenure_writes(), Writes::Ended);
        assert_eq!(
            dev.control.shared_media().borrow()[start..][..LEN],
            laid[..],
            "no byte of the record changed"
        );
        drop(lease);
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn one_failed_command_of_two_is_a_failed_rewrite_and_the_place_is_held_behind_both_ends() {
    for (failed, first_to_end) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let what = format!("command {failed} fails, command {first_to_end} ends first");
        let storage = storage();
        let buffers = arena_with(8, 4);
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        assert!(turn_on(&mut dev));
        let lease = publish(&storage, &mut dev, 1, LEN);
        let extent = held_units(&storage, lease.id());
        primed(&mut dev, &lease);
        let hit = ask(&mut dev, &lease, u64::MAX);
        let mut ends = Ends::default();
        let out = both_out(&mut dev, &mut ends);
        dev.control.fault(out[failed], Fault::Status(UNRECOVERED));
        dev.control.hold(out[1 - first_to_end]);
        steps(&mut dev, 4, &mut ends);
        assert!(ends.done.is_empty(), "{what}: {:?}", ends.done);
        let between = report(&dev);
        assert_eq!((between.rewrites, between.failed), (1, 0), "{what}");
        dev.control.release(out[1 - first_to_end]);
        steps(&mut dev, 4, &mut ends);
        assert!(
            ends.complete(hit, &bytes(LEN, 1)),
            "{what}: {:?}",
            ends.done
        );
        let after = report(&dev);
        assert_eq!(
            (after.rewrites, after.failed, after.off),
            (1, 1, true),
            "{what}"
        );
        assert_eq!(dev.volume.tenure_writes(), Writes::Strayed, "{what}");
        drop(lease);
        for _ in 0..8 {
            let _ = storage.maintain(&mut generous());
        }
        assert!(missing(&storage, 1), "{what}: the record left");
        assert!(!units_free(&storage, extent), "{what}");
        assert_eq!(
            write_holds(&storage).1,
            u64::from(UNITS),
            "{what}: the whole place is held"
        );
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn a_deadline_over_two_commands_that_never_end_quarantines_both_and_the_record_leaves() {
    let storage = storage();
    let buffers = arena_with(8, 4);
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, LEN);
    let extent = held_units(&storage, lease.id());
    primed(&mut dev, &lease);
    let hit = ask(&mut dev, &lease, 50);
    let mut ends = Ends::default();
    let out = both_out(&mut dev, &mut ends);
    for token in out {
        dev.control.hold(token);
    }
    let before = dev.volume.counters().quarantines;
    poll(&mut dev, 50, &mut ends);
    assert_eq!(ends.status(hit), Some(ReadStatus::TimedOut));
    assert_eq!(dev.volume.counters().quarantines, before + 2);
    drop(lease);
    let _ = storage.maintain(&mut generous());
    assert!(missing(&storage, 1), "the record left with both out");
    for token in out {
        for _ in 0..4 {
            let _ = storage.maintain(&mut generous());
            poll(&mut dev, 50, &mut ends);
        }
        assert!(!units_free(&storage, extent), "a command is out");
        dev.control.release(token);
    }
    for _ in 0..8 {
        poll(&mut dev, 50, &mut ends);
        let _ = storage.maintain(&mut generous());
    }
    assert_eq!(write_holds(&storage).1, u64::from(UNITS));
    let after = report(&dev);
    assert_eq!((after.failed, after.rewrites_abandoned), (0, 1));
}

#[test]
fn the_deadline_counts_over_the_one_command_still_open_though_its_hit_was_cancelled() {
    for open in [0, 1] {
        let storage = storage();
        let buffers = arena_with(8, 4);
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        assert!(turn_on(&mut dev));
        let lease = publish(&storage, &mut dev, 1, LEN);
        let extent = held_units(&storage, lease.id());
        primed(&mut dev, &lease);
        let hit = ask(&mut dev, &lease, 50);
        let mut ends = Ends::default();
        let out = both_out(&mut dev, &mut ends);
        dev.control.hold(out[open]);
        steps(&mut dev, 3, &mut ends);
        assert!(ends.done.is_empty(), "command {open} is out");
        dev.volume.cancel_read(hit).unwrap();
        let before = dev.volume.counters().quarantines;
        poll(&mut dev, 49, &mut ends);
        assert_eq!(ends.status(hit), Some(ReadStatus::Cancelled));
        assert_eq!(dev.volume.counters().quarantines, before, "command {open}");
        poll(&mut dev, 50, &mut ends);
        assert_eq!(
            dev.volume.counters().quarantines,
            before + 1,
            "command {open}"
        );
        drop(lease);
        let _ = storage.maintain(&mut generous());
        assert!(missing(&storage, 1), "command {open}: the record left");
        for _ in 0..4 {
            let _ = storage.maintain(&mut generous());
            poll(&mut dev, 50, &mut ends);
        }
        assert!(!units_free(&storage, extent), "command {open} is out");
        dev.control.release(out[open]);
        for _ in 0..8 {
            poll(&mut dev, 50, &mut ends);
            let _ = storage.maintain(&mut generous());
        }
        assert_eq!(write_holds(&storage).1, u64::from(UNITS), "command {open}");
        let after = report(&dev);
        assert_eq!(
            (after.rewrites, after.failed, after.rewrites_abandoned),
            (1, 0, 1)
        );
    }
}

#[test]
fn a_second_command_that_fails_or_stays_out_past_2_000_ticks_sends_no_write_and_holds_no_later_hit()
{
    for fails in [true, false] {
        let storage = storage();
        let buffers = arena_with(8, 4);
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        assert!(turn_on(&mut dev));
        let lease = publish(&storage, &mut dev, 1, LEN);
        primed(&mut dev, &lease);
        dev.volume.bound_open_writes(2);
        read_once(&mut dev, &lease);
        dev.volume.bound_open_writes(u32::MAX);
        assert_eq!(report(&dev).refused, 1, "premise: past its bar");
        dev.control.clear_capture();
        let sent = writes(&dev);
        let hit = ask(&mut dev, &lease, u64::MAX);
        let second = tokens(&dev, Operation::Read)[1];
        dev.control.hold(second);
        let mut ends = Ends::default();
        for _ in 0..3 {
            poll(&mut dev, 1_000, &mut ends);
        }
        assert_eq!(report(&dev).begun, 2, "decided at the first command");
        assert_eq!(ends.bytes.get(&hit), None, "the first bytes are held");
        let later = ask(&mut dev, &lease, u64::MAX);
        poll(&mut dev, 1_000 + REWRITE_WAIT - 1, &mut ends);
        assert_eq!(
            tokens(&dev, Operation::Read).len(),
            2,
            "the later hit waits"
        );
        if fails {
            dev.control.fault(second, Fault::Status(UNRECOVERED));
            dev.control.release(second);
        }
        granted(&mut dev, later, 1_000 + REWRITE_WAIT, &mut ends);
        assert!(ends.complete(later, &bytes(LEN, 1)), "{:?}", ends.done);
        if fails {
            assert_eq!(ends.status(hit), Some(ReadStatus::DeviceError));
        } else {
            assert_eq!(ends.status(hit), None);
            dev.control.release(second);
            for _ in 0..6 {
                poll(&mut dev, 1_000 + REWRITE_WAIT, &mut ends);
            }
            assert!(ends.complete(hit, &bytes(LEN, 1)), "{:?}", ends.done);
        }
        assert_eq!(
            writes(&dev),
            sent,
            "fails: {fails}: the count went back, so the later hit is no source"
        );
        let after = report(&dev);
        assert_eq!(
            (after.given_up, after.refused, after.failed, after.off),
            (2, 1, 0, false)
        );
        assert_eq!(dev.volume.write_held, 0, "both write slots came back");
        drop(lease);
        for _ in 0..4 {
            poll(&mut dev, 1_000 + REWRITE_WAIT, &mut ends);
        }
    }
}

#[test]
fn a_rewrite_of_two_commands_begins_only_with_a_third_write_slot_free() {
    let storage = storage();
    let buffers = arena_with(8, 4);
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, LEN);
    primed(&mut dev, &lease);
    let sent = writes(&dev);
    dev.volume.bound_open_writes(2);
    read_once(&mut dev, &lease);
    let found = report(&dev);
    assert_eq!((found.begun, found.refused, writes(&dev)), (1, 1, sent));
    dev.volume.bound_open_writes(3);
    read_once(&mut dev, &lease);
    assert_eq!((report(&dev).rewrites, writes(&dev)), (2, sent + 2));
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

struct BetweenTwo {
    control: SimControl,
    sent: usize,
    then: fn(&SimControl) -> Option<u64>,
    reading: Cell<Option<u64>>,
    ran: Cell<bool>,
}

impl BetweenTwo {
    fn install(dev: &mut Device<'_, '_>, then: fn(&SimControl) -> Option<u64>) {
        dev.volume.authority.clock = Box::new(Self {
            control: dev.control.clone(),
            sent: writes(dev),
            then,
            reading: Cell::new(Some(0)),
            ran: Cell::new(false),
        });
    }
}

impl ServingClock for BetweenTwo {
    fn now_us(&self) -> Option<u64> {
        if self.control.accepted(Operation::Write) > self.sent && !self.ran.replace(true) {
            self.reading.set((self.then)(&self.control));
        }
        self.reading.get()
    }
}

#[test]
fn the_second_command_is_not_sent_where_the_serving_clock_fails_behind_the_first() {
    let storage = storage();
    let buffers = arena_with(8, 4);
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, LEN);
    primed(&mut dev, &lease);
    let sent = writes(&dev);
    BetweenTwo::install(&mut dev, |_| None);
    let hit = ask(&mut dev, &lease, u64::MAX);
    let mut ends = Ends::default();
    for _ in 0..8 {
        steps(&mut dev, 1, &mut ends);
    }
    assert_eq!(writes(&dev), sent + 1, "one reading admits one command");
    assert_eq!(ends.status(hit), Some(ReadStatus::Quiesced));
    assert_eq!(ends.bytes.get(&hit), None);
    assert_eq!(dev.volume.write_held, 0, "both write slots came back");
    drop(lease);
    dev.volume.close();
}

#[test]
fn a_second_command_that_a_full_queue_refuses_is_a_rewrite_given_up_and_its_object_stays() {
    let storage = storage();
    let buffers = arena_with(8, 4);
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, LEN);
    primed(&mut dev, &lease);
    let sent = writes(&dev);
    BetweenTwo::install(&mut dev, |control| {
        control.refuse_next(SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: None,
        });
        Some(0)
    });
    let hit = ask(&mut dev, &lease, u64::MAX);
    let mut ends = Ends::default();
    steps(&mut dev, 8, &mut ends);
    assert_eq!(writes(&dev), sent + 1, "premise: the queue took the first");
    assert!(ends.complete(hit, &bytes(LEN, 1)), "{:?}", ends.done);
    let after = report(&dev);
    assert_eq!(
        (after.begun, after.rewrites, after.given_up),
        (2, 1, 1),
        "a rewrite that sent one half has not rewritten its record"
    );
    assert_eq!((after.failed, after.off), (0, false));
    assert_eq!(dev.volume.write_held, 0, "both write slots came back");
    let bar = UNITS * PAGE_TOUCHES;
    let left = bar - u32::from(count(&dev, &lease));
    assert!((bar / 8..=bar / 8 + 1).contains(&left), "{left} to its bar");
    for _ in 0..8 {
        let _ = storage.maintain(&mut generous());
    }
    assert!(!missing(&storage, 1), "no device write failed");
    for _ in 0..left {
        read_once(&mut dev, &lease);
    }
    assert_eq!(report(&dev).rewrites, 2, "the next bar sends both");
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_device_lost_at_the_second_command_leaves_the_rewrite_failed() {
    let storage = storage();
    let buffers = arena_with(8, 4);
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, LEN);
    primed(&mut dev, &lease);
    BetweenTwo::install(&mut dev, |control| {
        control.refuse_next(SubmitRefusal {
            reason: RefusalReason::DeviceGone,
            code: None,
        });
        Some(0)
    });
    let hit = ask(&mut dev, &lease, u64::MAX);
    let mut ends = Ends::default();
    steps(&mut dev, 8, &mut ends);
    assert_eq!(ends.status(hit), Some(ReadStatus::Lost));
    assert_eq!(ends.bytes.get(&hit), None);
    let after = report(&dev);
    assert_eq!(
        (after.rewrites, after.failed, after.given_up, after.off),
        (1, 1, 0, true)
    );
    assert!(dev.volume.is_lost());
    drop(lease);
}

fn evicted(storage: &Storage<TestPlatform>) -> usize {
    (0..8)
        .map(|_| match storage.maintain(&mut generous()) {
            Ok(Maintained::Open(report)) => report.evicted,
            other => panic!("expected an open report, got {other:?}"),
        })
        .sum()
}

#[test]
fn a_byte_that_stays_bad_in_the_second_part_gives_every_chunk_ahead_of_it_and_its_object_leaves_once()
 {
    for thread in [false, true] {
        let storage = storage();
        let buffers = arena_with(8, 4);
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        assert!(turn_on(&mut dev));
        let lease = publish(&storage, &mut dev, 1, LEN);
        primed(&mut dev, &lease);
        let mut taker = thread.then(|| apart(&mut dev));
        let layout = storage.record.layout(0, LEN as u32);
        let ahead = layout.chunk(3).unwrap().start;
        let chunk = layout.header_bytes() as u64 + ahead;
        let bad = first_byte(&storage, &lease) + chunk.next_multiple_of(512);
        dev.control.damage(bad, 512);
        let sent = writes(&dev);
        let hit = ask(&mut dev, &lease, u64::MAX);
        let mut ends = Ends::default();
        for _ in 0..16 {
            steps(&mut dev, 1, &mut ends);
            while taker.as_mut().is_some_and(|taker| taker.take_one()) {}
        }
        let read = of(&dev, Operation::Read);
        assert!(
            (read[1].start()..read[1].end()).contains(&(bad - 8_192)),
            "premise: a good chunk stands ahead of the bad one in the second part"
        );
        assert_eq!(
            ends.status(hit),
            Some(ReadStatus::ChunkMismatch { index: 3 })
        );
        assert_eq!(
            ends.bytes.get(&hit).map(Vec::as_slice),
            Some(&bytes(LEN, 1)[..ahead as usize]),
            "thread {thread}: chunks 0 to 2 in their order"
        );
        assert_eq!(read[2..], [read[1]], "thread {thread}: one second look");
        assert_eq!(writes(&dev), sent, "no bad byte goes back");
        let after = report(&dev);
        assert_eq!((after.begun, after.given_up, after.off), (2, 1, false));
        assert_eq!(dev.volume.write_held, 0, "both write slots came back");
        drop(lease);
        assert_eq!(evicted(&storage), 1, "thread {thread}");
        assert!(missing(&storage, 1), "thread {thread}");
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn a_second_part_that_the_drive_cannot_read_gives_the_first_part_s_chunks_and_its_object_leaves_once()
 {
    for behind in [false, true] {
        let storage = storage();
        let buffers = arena_with(8, 4);
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        assert!(turn_on(&mut dev));
        let lease = publish(&storage, &mut dev, 1, LEN);
        primed(&mut dev, &lease);
        dev.volume.bound_open_writes(2);
        read_once(&mut dev, &lease);
        dev.volume.bound_open_writes(u32::MAX);
        assert_eq!(report(&dev).refused, 1, "premise: past its bar");
        dev.control.clear_capture();
        let sent = writes(&dev);
        let hit = ask(&mut dev, &lease, u64::MAX);
        let mut ends = Ends::default();
        if behind {
            let second = tokens(&dev, Operation::Read)[1];
            dev.control.hold(second);
            steps(&mut dev, 3, &mut ends);
            assert_eq!(report(&dev).begun, 2, "premise: the first part is held");
            dev.control.release(second);
        }
        let mut seen = 1;
        for _ in 0..8 {
            for token in tokens(&dev, Operation::Read).into_iter().skip(seen) {
                (dev.control).fault(token, Fault::Status(UNRECOVERED));
                seen += 1;
            }
            steps(&mut dev, 1, &mut ends);
        }
        let read = of(&dev, Operation::Read);
        let layout = storage.record.layout(0, LEN as u32);
        let shown = (0..layout.chunk_count())
            .map(|at| layout.chunk(at).unwrap().end)
            .take_while(|end| layout.header_bytes() as u64 + end <= u64::from(read[0].byte_len()))
            .last();
        let shown = shown.expect("premise: the first part holds a chunk") as usize;
        assert_eq!(ends.status(hit), Some(ReadStatus::DeviceError));
        assert_eq!(
            ends.bytes.get(&hit).map(Vec::as_slice),
            Some(&bytes(LEN, 1)[..shown]),
            "behind: {behind}: the chunks of the first part"
        );
        assert_eq!(read[2..], [read[1]], "behind: {behind}: one second look");
        assert_eq!(writes(&dev), sent, "nothing goes back");
        let after = report(&dev);
        assert_eq!((after.begun, after.given_up, after.off), (2, 2, false));
        assert_eq!(dev.volume.write_held, 0, "both write slots came back");
        drop(lease);
        assert_eq!(evicted(&storage), 1, "behind: {behind}");
        assert!(missing(&storage, 1), "behind: {behind}");
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn a_rewrite_that_asks_for_two_places_beside_a_fill_that_holds_two_is_refused_at_once_and_waits_for_none()
 {
    let storage = storage();
    let buffers = arena_with(8, 8);
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, LEN);
    primed(&mut dev, &lease);
    let mut fill = reserve(&storage, &key(2), 0, LEN).unwrap();
    dev.volume.bound_open_writes(3);
    dev.volume.write_held += 2;
    assert_eq!(
        fill.receive(&mut dev.volume, &bytes(LEN, 2), &mut ample_io()),
        Ok(LEN)
    );
    assert!(dev.volume.holding().is_some(), "premise: the fill waits");
    dev.volume.write_held -= 2;
    assert_eq!(
        dev.volume.write_room(),
        3,
        "premise: room for the rewrite's two and one more"
    );
    let sent = writes(&dev);
    read_once(&mut dev, &lease);
    let found = report(&dev);
    assert_eq!((found.begun, found.refused, writes(&dev)), (1, 1, sent));
    assert_eq!(
        fill.receive(&mut dev.volume, &[], &mut ample_io()),
        Ok(0),
        "the fill's two leave in the places it held"
    );
    assert_eq!(writes(&dev), sent + 2);
    assert_eq!(dev.volume.holding(), None);
    settle(&mut dev.volume, &dev.control);
    read_once(&mut dev, &lease);
    assert_eq!((report(&dev).rewrites, writes(&dev)), (2, sent + 4));
    drop(fill);
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use super::super::device::sim::{Attempt, Fault, Media, QuiesceMode, Unwind};
use super::super::device::{
    BufferArena, Operation, QuiesceProgress, Quiesced, RefusalReason, SubmitRefusal,
};
use super::super::extent::{ExtentLocator, HOLD_LIMIT};
use super::super::failed_read_leaves_tests::{UNRECOVERED, held};
use super::super::kept::kept_len;
use super::super::lease::ExtentLease;
use super::super::lookup_tests::lookup;
use super::super::maintain_tests::{generous, watermarks};
use super::super::owner::Storage;
use super::super::owner_fixture::{fill_holds, held_units, units_free, units_taken, write_holds};
use super::super::publish_tests::{TRIES, budget, key};
use super::super::recovery::session_at;
use super::super::store_tests::record;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    Device, Unit, ample_io, arena, arena_with, attach_under, bootstrap, receive_all, settle,
};
use super::super::writable_tests::{bytes, reserve, wide_config, wide_from};
use super::super::{MetadataOutcome, SlotState};
use super::ReadStatus;
use super::authority_tests::Clock;
use super::read_count_tests::{THREE_UNITS, first_byte, publish, storage, turn_off, turn_on};
use super::rewrite_tests::{
    BAR, Ends, faulted, media, missing, poll, primed, ranges, read_times, report, steps, tokens,
    until_rewrite_out, writes,
};
use super::touches::PAGE_TOUCHES;
use super::warm_sim::{CAPS, TenureA, layout, storage as warm_storage, tenure_a_with, warm_device};
use crate::bind::DeviceKind;
use crate::failover::records::ShardRecord;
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
    assert!(turn_on(&mut dev));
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
    assert!(turn_on(&mut dev));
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
    assert!(turn_on(&mut dev));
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
    assert!(turn_on(&mut dev));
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
fn an_invalidation_under_a_rewrite_keeps_the_place_until_the_terminal_and_its_held_hit_ends_with_no_byte()
 {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let extent = held_units(&storage, lease.id());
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
    assert_eq!(
        ends.status(hit),
        Some(ReadStatus::Quiesced),
        "a hit held past an acknowledged invalidation is not released: {:?}",
        ends.done
    );
    assert!(ends.bytes.is_empty(), "no byte of the record leaves");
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

fn content(n: u8) -> Vec<u8> {
    [&key(n)[..4], &vec![n; THREE_UNITS - 4][..]].concat()
}

struct Capped;

impl Capped {
    fn hold() -> Self {
        CAPS.with(|caps| caps.set(Some((16, 4 * 4_096))));
        Self
    }
}

impl Drop for Capped {
    fn drop(&mut self) {
        CAPS.with(|caps| caps.set(None));
    }
}

fn warm<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    a: &TenureA,
    attempt: u32,
) -> Device<'s, 'a> {
    let record = ShardRecord {
        checkpoint: Some(a.named),
        ..record()
    };
    let named = (&record, layout(), session_at(3, attempt));
    let mut dev = warm_device(storage, buffers, &a.media, named, None, None).expect("warm");
    assert_eq!(dev.volume.metadata_outcome(), MetadataOutcome::Open);
    assert!(turn_on(&mut dev));
    dev
}

fn restored<'s>(storage: &'s Storage<TestPlatform>) -> Vec<ExtentLease<'s, TestPlatform>> {
    let mut reader = storage.register().unwrap();
    (1..=3)
        .map(|n| lookup(&mut reader, &key(n), 4).expect("a restored object"))
        .collect()
}

#[test]
fn a_record_of_an_earlier_tenure_goes_back_with_the_bytes_and_the_session_it_was_read_with() {
    let _caps = Capped::hold();
    let _kind = held(DeviceKind::Nvme);
    let a = tenure_a_with(3, content);
    let storage = warm_storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = warm(&storage, &buffers, &a, 4);
    assert_eq!(
        report(&dev).earlier,
        None,
        "a warm load leaves the touches before it unknown"
    );
    let leases = restored(&storage);
    let start = first_byte(&storage, &leases[0]);
    let before = media(&dev, start);
    let earlier = dev.volume.report().complete_earlier;
    let rewritten = (1..=3 * PAGE_TOUCHES).find(|_| {
        assert_eq!(dev.read(&leases[0]), content(1));
        report(&dev).rewrites == 1
    });
    assert!(rewritten.is_some(), "the restored object reaches its bar");
    assert!(
        dev.volume.report().complete_earlier > earlier,
        "premise: the record carries the session of the tenure that wrote it"
    );
    assert_eq!(media(&dev, start), before);
    for (n, lease) in (1..=3).zip(&leases) {
        assert_eq!(dev.read(lease), content(n), "object {n} behind the rewrite");
    }
    drop(leases);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_rewrite_cut_by_a_kill_or_a_reset_reads_whole_at_a_warm_open_and_is_gone_at_a_cold_one() {
    // With `out` the device holds the write at the cut, and without it the write has ended there and the owner has
    // not read its end.
    for (sectors, reset, out) in [
        (0, false, false),
        (1, false, false),
        (7, false, false),
        (18, false, false),
        (0, true, false),
        (7, true, false),
        (0, false, true),
        (0, true, true),
    ] {
        let _caps = Capped::hold();
        let _kind = held(DeviceKind::Nvme);
        let a = tenure_a_with(3, content);
        let storage = warm_storage(1);
        let buffers = arena_with(4, 9);
        let mut dev = warm(&storage, &buffers, &a, 4);
        let leases = restored(&storage);
        let start = first_byte(&storage, &leases[0]);
        let before = a.media.borrow().clone();
        let mut ends = Ends::default();
        let mut cut = false;
        for _ in 0..3 * PAGE_TOUCHES {
            let sent = writes(&dev);
            dev.control.clear_capture();
            let hit = dev.volume.read(leases[0].duplicate(), u64::MAX).unwrap();
            for _ in 0..8 {
                if writes(&dev) > sent || ends.status(hit).is_some() {
                    break;
                }
                steps(&mut dev, 1, &mut ends);
            }
            if writes(&dev) > sent {
                let rewrite = tokens(&dev, Operation::Write)[0];
                match out {
                    true => dev.control.hold(rewrite),
                    false => dev.control.fault(rewrite, Fault::TornWrite { sectors }),
                }
                dev.control.tick(64);
                assert_eq!(
                    dev.control.pending(),
                    usize::from(out),
                    "{sectors}: premise: what the device still has at the cut"
                );
                cut = true;
                break;
            }
        }
        assert!(cut, "premise: a rewrite was out at the cut");
        drop(leases);
        if reset {
            if out {
                // The controller's reset drops the write, and the proven stop gives its record an end.
                dev.control.set_quiesce(QuiesceMode::Reset);
            }
            let proven = match out {
                true => Quiesced::DeviceStopped,
                false => Quiesced::AllReturned,
            };
            assert_eq!(
                dev.volume.close(),
                QuiesceProgress::Quiesced(proven),
                "{sectors}: a write that is out ends by the device's stop"
            );
            assert_eq!(dev.control.pending(), 0, "{sectors}: no write is left");
            steps(&mut dev, 6, &mut ends);
            let statuses: Vec<ReadStatus> = ends.done.iter().map(|(_, status)| *status).collect();
            assert_eq!(
                statuses.last(),
                Some(&ReadStatus::Quiesced),
                "the held hit of a volume that closes"
            );
        }
        drop(dev);
        assert!(
            *a.media.borrow() == before,
            "{sectors} sectors landed and the medium holds the bytes that stood"
        );
        let next = warm_storage(1);
        let mut dev = warm(&next, &buffers, &a, 5);
        let leases = restored(&next);
        assert_eq!(first_byte(&next, &leases[0]), start, "the same place");
        for (n, lease) in (1..=3).zip(&leases) {
            assert_eq!(dev.read(lease), content(n), "{sectors}: object {n}");
        }
        drop(leases);
        settle(&mut dev.volume, &dev.control);
        drop(dev);
        let empty = warm_storage(1);
        let mut dev = cold_over(&empty, &buffers, &a.media);
        for n in 1..=3 {
            assert!(missing(&empty, n), "{sectors}: a cold open lists nothing");
        }
        let fresh = publish(&empty, &mut dev, 9, THREE_UNITS);
        assert_eq!(dev.read(&fresh), bytes(THREE_UNITS, 9), "{sectors}");
        drop(fresh);
        settle(&mut dev.volume, &dev.control);
    }
}

fn cold_over<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    media: &Media,
) -> Device<'s, 'a> {
    let session = session_at(3, 6);
    session.continue_fixture_sequence();
    let authority = crate::storage::ServingAuthority::fixture_under(session).laid_out(layout());
    let (mut volume, control) = attach_under(storage, buffers, media, authority).expect("attach");
    bootstrap(&mut volume, &control);
    Device { volume, control }
}

#[test]
fn a_hit_that_times_out_under_its_rewrite_quarantines_the_write_and_its_record_leaves() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let extent = held_units(&storage, lease.id());
    primed(&mut dev, &lease);
    let sent = writes(&dev);
    let hit = dev.volume.read(lease.duplicate(), 50).unwrap();
    let mut ends = Ends::default();
    let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
    dev.control.hold(rewrite);
    let quarantined = dev.volume.counters().quarantines;
    poll(&mut dev, 50, &mut ends);
    assert_eq!(
        ends.status(hit),
        Some(ReadStatus::TimedOut),
        "{:?}",
        ends.done
    );
    assert_eq!(
        dev.volume.counters().quarantines,
        quarantined + 1,
        "the deadline quarantines the write that is out"
    );
    drop(lease);
    let _ = storage.maintain(&mut generous());
    assert!(
        missing(&storage, 1),
        "the record left at the next maintenance call, its write still out"
    );
    for _ in 0..8 {
        let _ = storage.maintain(&mut generous());
        poll(&mut dev, 50, &mut ends);
    }
    assert!(
        !units_free(&storage, extent),
        "the place stays held behind a hit that ended, while its rewrite is out"
    );
    dev.control.release(rewrite);
    for _ in 0..8 {
        poll(&mut dev, 50, &mut ends);
        let _ = storage.maintain(&mut generous());
    }
    let whole = u64::from(extent.1);
    assert_eq!(
        write_holds(&storage),
        (vec![(extent.0, whole)], whole),
        "behind the terminal every unit that the write covered is held, and no other"
    );
    assert!(!units_free(&storage, extent));
    let after = report(&dev);
    assert_eq!(
        (after.rewrites, after.failed, after.rewrites_abandoned),
        (1, 0, 1),
        "a write that landed behind its quarantine counts as abandoned and as no rewrite"
    );
}

/// The write of a hit that met its deadline ends with no buffer and no hit. The hold set is full, so the object's place
/// stays out of the pool by the failed write's own record or not at all: it stays where the device posted an error, and
/// goes back where every byte landed.
#[test]
fn a_rewrite_that_ends_behind_its_hit_s_deadline_keeps_its_place_where_the_device_failed_it_alone()
{
    for failed in [true, false] {
        let storage = storage();
        let buffers = arena();
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        assert!(turn_on(&mut dev));
        let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
        let extent = held_units(&storage, lease.id());
        primed(&mut dev, &lease);
        let sent = writes(&dev);
        let hit = dev.volume.read(lease.duplicate(), 50).unwrap();
        let mut ends = Ends::default();
        let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
        if failed {
            dev.control.fault(rewrite, Fault::Status(UNRECOVERED));
        }
        dev.control.hold(rewrite);
        poll(&mut dev, 50, &mut ends);
        assert_eq!(ends.status(hit), Some(ReadStatus::TimedOut));
        fill_holds(&storage, HOLD_LIMIT);
        drop(lease);
        dev.control.release(rewrite);
        for _ in 0..8 {
            poll(&mut dev, 50, &mut ends);
            let _ = storage.maintain(&mut generous());
        }
        assert!(missing(&storage, 1), "{failed}: premise: the record left");
        if failed {
            assert!(
                units_taken(&storage, extent),
                "no unit of the failed write's place is free"
            );
        } else {
            assert!(
                units_free(&storage, extent),
                "a place whose write landed whole goes back to the pool"
            );
        }
        let next = publish(&storage, &mut dev, 2, THREE_UNITS);
        assert_eq!(
            dev.read(&next),
            bytes(THREE_UNITS, 2),
            "{failed}: fills go on"
        );
        drop(next);
        settle(&mut dev.volume, &dev.control);
    }
}

/// Ranges far from every object of the case, as many as the table of failures takes.
fn fill_failures(storage: &Storage<TestPlatform>) {
    let failed = &storage.live_pool().unwrap().failed_writes;
    let far = |at: u64| ExtentLocator::new((1 << 30) + 2 * at, 1).unwrap();
    assert!((0..).map(far).any(|range| !failed.record(range)));
}

#[test]
fn a_rewrite_that_fails_while_the_table_of_failures_is_full_keeps_its_place_when_the_object_goes() {
    for full in [false, true] {
        let storage = storage();
        let buffers = arena();
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        assert!(turn_on(&mut dev));
        let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
        let extent = held_units(&storage, lease.id());
        primed(&mut dev, &lease);
        let sent = writes(&dev);
        let _hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let mut ends = Ends::default();
        let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
        fill_failures(&storage);
        if full {
            fill_holds(&storage, HOLD_LIMIT);
        }
        dev.control.fault(rewrite, Fault::Status(UNRECOVERED));
        steps(&mut dev, 4, &mut ends);
        assert_eq!(report(&dev).failed, 1, "premise: the rewrite failed");
        drop(lease);
        for _ in 0..8 {
            let _ = storage.maintain(&mut generous());
            settle(&mut dev.volume, &dev.control);
        }
        assert!(
            !missing(&storage, 1),
            "{full}: premise: the table had no room for the object's name"
        );
        storage
            .invalidate(&key(1), TRIES, &mut budget())
            .expect("an acknowledged invalidation");
        for _ in 0..8 {
            let _ = storage.maintain(&mut generous());
            settle(&mut dev.volume, &dev.control);
        }
        assert!(
            units_taken(&storage, extent),
            "{full}: no unit of the failed write's place is free"
        );
        let next = publish(&storage, &mut dev, 2, THREE_UNITS);
        assert_eq!(
            dev.read(&next),
            bytes(THREE_UNITS, 2),
            "{full}: fills go on"
        );
        drop(next);
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn a_rewrite_that_the_device_refuses_leaves_its_place_to_the_pool_when_the_object_goes() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let extent = held_units(&storage, lease.id());
    primed(&mut dev, &lease);
    let (sent, refused) = (writes(&dev), dev.volume.report().writes_refused);
    let hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    dev.control.refuse_next(SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    });
    let mut ends = Ends::default();
    steps(&mut dev, 8, &mut ends);
    assert!(
        ends.complete(hit, &bytes(THREE_UNITS, 1)),
        "{:?}",
        ends.done
    );
    assert_eq!(
        (writes(&dev), dev.volume.report().writes_refused),
        (sent, refused + 1),
        "premise: the refused submit was the rewrite's"
    );
    drop(lease);
    storage
        .invalidate(&key(1), TRIES, &mut budget())
        .expect("an acknowledged invalidation");
    for _ in 0..8 {
        let _ = storage.maintain(&mut generous());
        settle(&mut dev.volume, &dev.control);
    }
    assert!(units_free(&storage, extent), "no write was ever out");
}

/// Whether the range of `place` stands as a failed place.
fn stands(storage: &Storage<TestPlatform>, place: ExtentLocator) -> bool {
    let failed = &storage.live_pool().unwrap().failed_writes;
    let begins = failed.write_begins(place);
    if begins {
        failed.write_settled(place);
    }
    !begins
}

/// Arms the unwind of the driver call of kind `at` behind `skips` others and steps until one unwinds. Returns whether
/// that call was the submit of the rewrite of `place`: its entry maps no token, and the range that the submit records
/// ahead of the call stands.
fn unwinds(
    dev: &mut Device<'_, '_>,
    (at, skips): (Unwind, usize),
    (storage, place): (&Storage<TestPlatform>, ExtentLocator),
    ends: &mut Ends,
) -> bool {
    dev.control.unwind_after(skips, Some(at));
    let unwound = (0..16).any(|_| catch_unwind(AssertUnwindSafe(|| steps(dev, 1, ends))).is_err());
    let fired = dev.control.scripted_unwind().0.is_none();
    assert_eq!(
        unwound, fired,
        "premise: a call unwinds by the script alone"
    );
    dev.control.unwind_next(None);
    unwound && dev.volume.rewrites.unwound() && stands(storage, place)
}

/// The submit of a rewrite unwinds ahead of the driver's acceptance, and behind it at the loss query that the table
/// makes of a write that the device holds. The device then posts an error for the write it took, whose bytes can still
/// land, and no token maps that end any more. So the place stays out of the pool behind the stop in both.
#[test]
fn a_rewrite_whose_submit_unwound_keeps_its_place_out_of_the_pool_behind_the_proven_stop() {
    let kept = |at: Unwind, skips: usize| {
        let accepted = at == Unwind::LossQuery;
        let storage = storage();
        let buffers = arena();
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        assert!(turn_on(&mut dev));
        let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
        let extent = held_units(&storage, lease.id());
        let place = ExtentLocator::new(extent.0, extent.1).unwrap();
        primed(&mut dev, &lease);
        let sent = tokens(&dev, Operation::Write).len();
        let hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let mut ends = Ends::default();
        let met = unwinds(&mut dev, (at, skips), (&storage, place), &mut ends);
        let taken = tokens(&dev, Operation::Write).get(sent).copied();
        if !met || taken.is_some() != accepted {
            return false;
        }
        if let Some(rewrite) = taken {
            dev.control.fault(rewrite, Fault::Status(UNRECOVERED));
            dev.control.tick(64);
            assert_eq!(
                dev.volume.close(),
                QuiesceProgress::Quiesced(Quiesced::AllReturned),
                "premise: the device ended the write, and no reset took it back"
            );
        }
        // A command whose submit unwound ahead of the acceptance ends by the device's reset alone.
        dev.control.set_quiesce(QuiesceMode::Reset);
        let proof = match accepted {
            true => Quiesced::AllReturned,
            false => Quiesced::DeviceStopped,
        };
        assert_eq!(
            dev.volume.close(),
            QuiesceProgress::Quiesced(proof),
            "premise: {at:?}: the stop is proven"
        );
        steps(&mut dev, 8, &mut ends);
        assert!(ends.status(hit).is_some(), "the hit ends behind the stop");
        assert!(
            stands(&storage, place),
            "{at:?}: nobody was told of its end"
        );
        drop(lease);
        storage
            .invalidate(&key(1), TRIES, &mut budget())
            .expect("an acknowledged invalidation");
        for _ in 0..8 {
            let _ = storage.maintain(&mut generous());
        }
        assert!(units_taken(&storage, extent), "{at:?}: no unit is free");
        true
    };
    for at in [Unwind::Submit, Unwind::LossQuery] {
        let met = (0..64).any(|skips| kept(at, skips));
        assert!(met, "premise: the submit of the rewrite unwinds at {at:?}");
    }
}

/// A volume is released behind its proven stop with no tick in between. The hit whose rewrite waits, and the one whose
/// rewrite's submit unwound, give their rights on the object back, so its slot is free once the object went.
#[test]
fn a_release_ends_the_hit_of_a_rewrite_that_waits_and_of_one_whose_submit_unwound() {
    let released = |unwound: Option<usize>| {
        let storage = storage();
        let buffers = arena();
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        assert!(turn_on(&mut dev));
        let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
        let (object, extent) = (lease.id(), held_units(&storage, lease.id()));
        let place = ExtentLocator::new(extent.0, extent.1).unwrap();
        primed(&mut dev, &lease);
        let sent = writes(&dev);
        let _hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let mut ends = Ends::default();
        if let Some(skips) = unwound {
            let at = (Unwind::Submit, skips);
            if !unwinds(&mut dev, at, (&storage, place), &mut ends) {
                return false;
            }
        } else {
            let _open = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
            let reads = tokens(&dev, Operation::Read);
            dev.control.hold(*reads.last().unwrap());
            steps(&mut dev, 3, &mut ends);
            assert!(dev.volume.rewrites.pending(), "premise: a rewrite waits");
        }
        dev.control.set_quiesce(QuiesceMode::Reset);
        assert!(
            ends.done.is_empty(),
            "premise: the hit waits on its rewrite"
        );
        assert_eq!(writes(&dev), sent, "premise: no write is out");
        drop(lease);
        let Device { volume, .. } = dev;
        assert!(volume.release().is_ok(), "the stop is proven at once");
        storage
            .invalidate(&key(1), TRIES, &mut budget())
            .expect("an acknowledged invalidation");
        for _ in 0..8 {
            let _ = storage.maintain(&mut generous());
        }
        let (state, _) = storage.slot_state(object.slot()).expect("a live storage");
        assert_eq!(
            state,
            SlotState::Free,
            "{unwound:?}: no right holds the slot"
        );
        true
    };
    assert!(released(None));
    assert!(
        (0..64).any(|skips| released(Some(skips))),
        "premise: the submit of the rewrite unwinds"
    );
}

#[test]
fn no_rewrite_is_sent_while_the_table_of_failures_has_no_room_for_its_place() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let extent = held_units(&storage, lease.id());
    primed(&mut dev, &lease);
    fill_failures(&storage);
    let sent = writes(&dev);
    let given_up = report(&dev).given_up;
    read_times(&mut dev, &lease, 2);
    assert_eq!(writes(&dev), sent, "no rewrite was sent");
    assert_eq!(report(&dev).given_up, given_up + 2);
    drop(lease);
    storage
        .invalidate(&key(1), TRIES, &mut budget())
        .expect("an acknowledged invalidation");
    for _ in 0..8 {
        let _ = storage.maintain(&mut generous());
        settle(&mut dev.volume, &dev.control);
    }
    assert!(
        units_free(&storage, extent),
        "a place with no write out goes back"
    );
}

#[test]
fn a_rewrite_whose_hit_was_cancelled_is_quarantined_at_the_hit_s_deadline_and_its_record_leaves() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    primed(&mut dev, &lease);
    let sent = writes(&dev);
    let hit = dev.volume.read(lease.duplicate(), 50).unwrap();
    let mut ends = Ends::default();
    let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
    dev.control.hold(rewrite);
    dev.volume.cancel_read(hit).unwrap();
    poll(&mut dev, 49, &mut ends);
    assert_eq!(ends.status(hit), Some(ReadStatus::Cancelled));
    assert_eq!(report(&dev).rewrites_abandoned, 0);
    let later = dev.volume.read(lease.duplicate(), 80).unwrap();
    poll(&mut dev, 50, &mut ends);
    assert_eq!(
        report(&dev).rewrites_abandoned,
        1,
        "the write that never ends is given up at the deadline of the hit that asked for it"
    );
    poll(&mut dev, 80, &mut ends);
    assert_eq!(ends.status(later), Some(ReadStatus::TimedOut));
    drop(lease);
    let _ = storage.maintain(&mut generous());
    assert!(
        missing(&storage, 1),
        "the record leaves, so a later GET misses and waits for no write"
    );
    dev.control.release(rewrite);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_stop_beside_a_rewrite_that_never_ends_asks_the_driver_s_stop_at_its_bound_and_frees_the_hit() {
    const BOUND_US: u64 = 500_000;
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    primed(&mut dev, &lease);
    let sent = writes(&dev);
    let hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let mut ends = Ends::default();
    let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
    dev.control.hold(rewrite);
    dev.control.set_quiesce(QuiesceMode::Reset);
    dev.volume.take_terminals_at_close(BOUND_US);
    let first = 9_000_000;
    for behind in [0, BOUND_US - 1] {
        (storage.platform).ticks(&[Some((first + behind) * 1_000)]);
        assert_eq!(
            dev.volume.close_for_terminals(),
            QuiesceProgress::Draining { outstanding: 1 },
            "{behind} microseconds behind the first close"
        );
        assert!(!dev.control.stopped());
        poll(&mut dev, first + behind, &mut ends);
    }
    (storage.platform).ticks(&[Some((first + BOUND_US) * 1_000)]);
    assert_eq!(
        dev.volume.close_for_terminals(),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    steps(&mut dev, 4, &mut ends);
    assert_eq!(ends.status(hit), Some(ReadStatus::Quiesced));
    assert!(ends.bytes.is_empty(), "no byte of the record leaves");
    assert_eq!(dev.volume.read_shape().read_live, 0);
    drop(lease);
    assert_eq!(dev.volume.release().ok(), Some(Quiesced::DeviceStopped));
}

#[test]
fn a_rewrite_that_is_decided_keeps_its_write_slot_while_it_waits_for_an_open_read() {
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
    assert!(ends.done.is_empty(), "premise: the rewrite is decided");
    dev.volume.bound_open_writes(1);
    dev.control.release(sent[1]);
    steps(&mut dev, 6, &mut ends);
    assert_eq!(
        writes(&dev),
        fills + 1,
        "the rewrite goes out on the slot it took at its decision"
    );
    assert!(ends.complete(first, &payload) && ends.complete(open, &payload));
    assert_eq!(report(&dev).rewrites, 2);
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn no_rewrite_is_decided_for_a_place_while_a_hit_waits_there() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let payload = bytes(THREE_UNITS, 1);
    dev.control.clear_capture();
    let mut reads: Vec<_> = (0..3)
        .map(|_| dev.volume.read(lease.duplicate(), u64::MAX).unwrap())
        .collect();
    let sent = tokens(&dev, Operation::Read);
    assert_eq!(sent.len(), 3, "premise: the read share is full");
    for token in &sent {
        dev.control.hold(*token);
    }
    reads.push(dev.volume.read(lease.duplicate(), u64::MAX).unwrap());
    assert_eq!(
        tokens(&dev, Operation::Read).len(),
        3,
        "premise: the fourth hit waits"
    );
    assert_eq!(dev.volume.rewrite_admits(lease.id()), None);
    for token in &sent {
        dev.control.release(*token);
    }
    let mut ends = Ends::default();
    steps(&mut dev, 8, &mut ends);
    for op in reads {
        assert!(ends.complete(op, &payload), "{op:?}: {:?}", ends.done);
    }
    assert_eq!(dev.volume.rewrite_admits(lease.id()), Some(true));
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_record_whose_last_unit_is_read_from_memory_is_no_source() {
    let mut config = wide_config(8, 128);
    config.volume.maintenance = Some(watermarks(64, 1));
    config.volume.kept_tails = 8;
    let storage = wide_from(2, &config);
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    let len = (8_000..9_000usize)
        .find(|len| {
            let layout = storage.record.layout(0, *len as u32);
            layout.record_units() == 3
                && kept_len(layout.record_len(), 3, config.volume.kept_bytes).is_some()
        })
        .expect("premise: a three-unit record whose last unit holds 128 bytes or fewer");
    let lease = publish(&storage, &mut dev, 1, len);
    assert_eq!(dev.read(&lease), bytes(len, 1));
    assert!(turn_on(&mut dev));
    let fills = writes(&dev);
    dev.control.clear_capture();
    for _ in 0..8 * PAGE_TOUCHES {
        assert_eq!(dev.read(&lease), bytes(len, 1));
    }
    let commands = ranges(&dev);
    assert!(
        commands
            .iter()
            .all(|(operation, range)| *operation == Operation::Read && range.byte_len() == 8_192),
        "premise: each hit reads two units from the device and the last from memory"
    );
    assert_eq!(writes(&dev), fills);
    let found = report(&dev);
    assert_eq!((found.rewrites, found.due), (0, 0));
    assert!(found.past_bar > 0, "premise: past its bar: {found:?}");
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn an_object_whose_open_reads_take_3_000_ticks_each_time_is_not_rewritten_and_each_attempt_counts()
{
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let payload = bytes(THREE_UNITS, 1);
    primed(&mut dev, &lease);
    let fills = writes(&dev);
    let mut ends = Ends::default();
    for round in 1..=3u64 {
        let base = round * 10_000;
        dev.control.clear_capture();
        let first = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let open = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let sent = tokens(&dev, Operation::Read);
        dev.control.hold(sent[1]);
        poll(&mut dev, base, &mut ends);
        poll(&mut dev, base, &mut ends);
        poll(&mut dev, base + 1_999, &mut ends);
        assert_eq!(
            ends.status(first),
            None,
            "round {round}: held at 1,999 ticks"
        );
        poll(&mut dev, base + 2_000, &mut ends);
        assert!(
            ends.complete(first, &payload),
            "round {round}: the hit goes on at 2,000 ticks: {:?}",
            ends.done
        );
        dev.control.release(sent[1]);
        for _ in 0..3 {
            poll(&mut dev, base + 3_000, &mut ends);
        }
        assert!(ends.complete(open, &payload), "round {round}");
        let found = report(&dev);
        assert_eq!(
            (found.rewrites, found.given_up, writes(&dev)),
            (1, round, fills),
            "round {round}: given up and counted, and no rewrite sent"
        );
        for _ in 0..3 {
            let op = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
            for _ in 0..3 {
                poll(&mut dev, base + 3_000, &mut ends);
            }
            assert!(ends.complete(op, &payload), "round {round}");
        }
        assert_eq!(report(&dev).rewrites, 1, "round {round}: one touch short");
    }
    drop(lease);
    for _ in 0..4 {
        poll(&mut dev, 40_000, &mut ends);
    }
}

#[test]
fn a_fill_that_found_no_write_room_and_went_away_does_not_stop_the_act() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    primed(&mut dev, &lease);
    dev.volume.bound_open_writes(0);
    let payload = bytes(THREE_UNITS, 2);
    let mut fill = reserve(&storage, &key(2), 0, payload.len()).unwrap();
    let _ = fill.receive(&mut dev.volume, &payload, &mut ample_io());
    assert!(
        dev.volume.fill_waits,
        "premise: the fill found no write room"
    );
    drop(fill);
    dev.volume.bound_open_writes(u32::MAX);
    let sent = writes(&dev);
    read_times(&mut dev, &lease, 1);
    assert_eq!(
        (report(&dev).rewrites, writes(&dev)),
        (2, sent + 1),
        "no write is held, so no fill waits for one"
    );
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_record_whose_rewrite_ended_unwritten_is_no_source_again_and_its_first_write_lands_late() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    let other = publish(&storage, &mut dev, 2, THREE_UNITS);
    let (start, beside) = (first_byte(&storage, &lease), first_byte(&storage, &other));
    let payload = bytes(THREE_UNITS, 1);
    primed(&mut dev, &lease);
    let sent = writes(&dev);
    let hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let mut ends = Ends::default();
    let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
    dev.control.fault(rewrite, Fault::Status(UNRECOVERED));
    steps(&mut dev, 4, &mut ends);
    assert!(ends.complete(hit, &payload), "{:?}", ends.done);
    let failed = report(&dev);
    assert_eq!((failed.rewrites, failed.failed), (1, 1));
    assert!(
        !missing(&storage, 1),
        "premise: the record is listed until a maintenance call"
    );
    read_times(&mut dev, &lease, BAR);
    let later = report(&dev);
    assert_eq!(
        writes(&dev),
        sent + 1,
        "no second write goes to a place whose first write may still land"
    );
    assert_eq!(
        (later.rewrites, later.due, later.given_up, later.failed),
        (1, failed.due, failed.given_up, 1),
        "a bar of hits later the record was due no more: {later:?}"
    );
    assert_eq!(
        later.past_bar,
        failed.past_bar + u64::from(BAR),
        "each of those hits read a place that stands past its bar"
    );
    let late = Attempt {
        start,
        bytes: media(&dev, beside),
    };
    dev.control.land_attempt(&late);
    let lost = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    steps(&mut dev, 8, &mut ends);
    assert!(
        ends.status(lost)
            .is_some_and(|status| status != ReadStatus::Complete),
        "the late landing of the first write fails the next hit: {:?}",
        ends.done
    );
    assert!(!ends.bytes.contains_key(&lost), "and no byte of it leaves");
    assert_eq!(
        report(&dev).rewrites,
        1,
        "no rewrite of the place was reported behind the one that failed"
    );
    drop(lease);
    let _ = storage.maintain(&mut generous());
    assert!(missing(&storage, 1), "the record left");
    assert_eq!(dev.read(&other), bytes(THREE_UNITS, 2));
    drop(other);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn rewrites_turned_off_behind_one_that_failed_stay_off_so_its_place_takes_no_second_write() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, THREE_UNITS);
    primed(&mut dev, &lease);
    let sent = writes(&dev);
    let hit = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let mut ends = Ends::default();
    let rewrite = until_rewrite_out(&mut dev, sent, &mut ends);
    dev.control.fault(rewrite, Fault::Status(UNRECOVERED));
    steps(&mut dev, 4, &mut ends);
    assert!(ends.complete(hit, &bytes(THREE_UNITS, 1)));
    assert_eq!(report(&dev).failed, 1, "premise: the write may still land");
    assert!(!missing(&storage, 1), "premise: its record is listed");
    turn_off(&mut dev);
    assert!(!turn_on(&mut dev), "off until the next attach");
    read_times(&mut dev, &lease, 2 * BAR);
    assert_eq!(writes(&dev), sent + 1, "no second write of the place");
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

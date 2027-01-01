//! Writes of objects of several extents through a fill: each extent's
//! record streams through the receive-write buffers and seals its header
//! after its payload, and publication waits for every unit of every extent.
//! Cases: the units a fill counts for an object of one, two and three
//! extents, from its reservation on; two- and three-extent PUTs that
//! publish once and read back their exact bytes by lease and by lookup; a
//! verified input that spans an extent's end, whose object reads back
//! exactly; a
//! failed write at the first, middle or final extent of a replacement,
//! which publishes nothing and leaves the incumbent's bytes, with every
//! extent returned once the fill ends;
//! duplicate completions of the first range standing in for a final range
//! that never completes, which publication refuses; the write share, which
//! several fills saturate while a read still submits, and which frees only
//! at the writes' terminals; and a volume without a sequence arena, which
//! refuses a multi-extent fill that the same volume with an arena reserves.

use super::attempt::{CacheVersion, FillHold};
use super::attempt_tests::{begin, departed, gate, live, records, service, shard_control};
use super::claim_exit_tests::{
    FILLING, FREE, PARKED, conserved_after_service, conserved_at, judged,
};
use super::config::StorageConfig;
use super::device::sim::{Event, Fault, Injection};
use super::device::{CommandToken, Completion, DeviceStatus, IO_UNIT, Operation};
use super::extent::RawPartition;
use super::extent::{HOLD_LIMIT, hold_unit_limit};
use super::fill::Record;
use super::geometry::EXTENT_PAYLOAD;
use super::ledger::SlotPartition;
use super::lookup_tests::lookup;
use super::owner::Storage;
use super::owner_fixture::{fill_holds, units_free, write_holds};
use super::place_claim::Claimed;
use super::publish_tests::{
    PAGE, RETRIES, TRIES, budget, index_config, storage_config, storage_from,
};
use super::record::HeaderMismatch;
use super::test_platform::TestPlatform;
use super::volume_fixture::{
    BUFFER, DEPTH, Device, ample_io, arena_with, attach_sized, read_back, settle, step,
};
use super::writable_tests::{RESERVED_BIT, admit, bytes, charge, receive_plain, whole};
use super::{
    Admitted, FillAttempt, FillPublishError, PlacingFill, ReadStatus, ReceiveError, WorkBudget,
    WritableFill,
};
use crate::index::{IndexConfig, Key, ShardIndex};

const METADATA: usize = 24;
/// The one shard of [`storage`]'s index.
const SHARD: ShardIndex = ShardIndex(0);

/// An indexed storage of 768 units and eight slots whose largest object has
/// three extents, with one sequence arena root and two fill records.
pub(super) fn storage() -> Storage<TestPlatform> {
    storage_with(1)
}

/// [`storage`] with `block_roots` sequence arena roots.
pub(super) fn storage_with(block_roots: usize) -> Storage<TestPlatform> {
    storage_filling(2, |volume| volume.block_roots = block_roots)
}

fn storage_filling(
    fills: usize,
    change: impl FnOnce(&mut super::VolumeConfig),
) -> Storage<TestPlatform> {
    let fills = [fills];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&[8], (1, 1), 1)
    };
    let units = 768;
    let mut volume = crate::storage::test_volume(units * IO_UNIT, 8);
    volume.alloc_search_words = crate::storage::work_bound(units as u64, 8, 64);
    volume.block_roots = 1;
    change(&mut volume);
    let config = StorageConfig {
        body_cap: 2 * EXTENT_PAYLOAD as usize + 4096,
        metadata_cap: Some(METADATA),
        object_rights: 8,
        volume,
        ..storage_config(8)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

fn key(n: u8) -> Key {
    [n; 32]
}

/// A payload of `extents` extents: full extents and a last one of 3,000
/// bytes.
pub(super) fn payload(extents: usize, seed: u64) -> Vec<u8> {
    bytes((extents - 1) * EXTENT_PAYLOAD as usize + 3000, seed)
}

/// A fill reserved for `payload` under `key`, `METADATA` bytes of it metadata.
pub(super) fn reserve<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    key: &Key,
    payload: &[u8],
) -> WritableFill<'s, 'a, TestPlatform> {
    reserve_at(storage, key, CacheVersion(0), payload)
}

fn reserve_at<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    key: &Key,
    version: CacheVersion,
    payload: &[u8],
) -> WritableFill<'s, 'a, TestPlatform> {
    let body = payload.len() - METADATA;
    super::writable_tests::reserve_at(storage, key, version, METADATA, body).unwrap()
}

/// The write tokens the device accepted, newest last; the log keeps the
/// newest events.
fn writes(dev: &Device<'_, '_>) -> Vec<CommandToken> {
    dev.control
        .events()
        .iter()
        .filter_map(|event| match event {
            Event::Submitted(token, Operation::Write) => Some(*token),
            _ => None,
        })
        .collect()
}

/// Streams `payload` into `fill` a buffer at a time, ticking between calls,
/// and calls `submitted` with each write token as its receive returns, before
/// the device executes it; then submits every staged segment and settles.
pub(super) fn stream<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    payload: &[u8],
    submitted: impl FnMut(&Device<'s, 'a>, usize, CommandToken),
) {
    submit(dev, fill, payload, submitted);
    settle(&mut dev.volume, &dev.control);
}

fn submit<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    payload: &[u8],
    mut submitted: impl FnMut(&Device<'s, 'a>, usize, CommandToken),
) {
    let mut out = Vec::with_capacity(16);
    let (mut taken, mut count) = (0, 0);
    for _ in 0..4096 {
        let piece = &payload[taken..(taken + BUFFER as usize).min(payload.len())];
        let before = dev.volume.report().writes_submitted;
        match fill.receive(&mut dev.volume, piece, &mut ample_io()) {
            Ok(n) => taken += n,
            Err(ReceiveError::TableFull | ReceiveError::PoolExhausted) => {}
            Err(error) => panic!("receive refused {error:?}"),
        }
        let new = (dev.volume.report().writes_submitted - before) as usize;
        let tokens = writes(dev);
        for token in &tokens[tokens.len() - new..] {
            submitted(dev, count, *token);
            count += 1;
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
        let progress = fill.progress(&dev.volume);
        if taken == payload.len() && progress.submitted_units == progress.len_units {
            return;
        }
    }
    panic!("the stream never completed");
}

/// Two- and three-extent PUTs publish once and read back exactly, by the
/// publisher's lease and by a lookup. After each publish the slot holds the
/// whole payload, and the raw-byte ledger counts zero reserved bytes and every
/// published payload as resident.
#[test]
fn a_multi_extent_put_publishes_once_and_reads_back_exactly() {
    let storage = storage();
    let buffers = arena_with(4, 4);
    let mut dev = Device::new(&storage, &buffers);
    let mut resident = 0;
    for (n, extents) in [(1, 2), (2, 3)] {
        let payload = payload(extents, n as u64);
        let version = 0x5EED_0000 + u64::from(n);
        let mut fill = reserve_at(&storage, &key(n), CacheVersion(version), &payload);
        stream(&mut dev, &mut fill, &payload, |_, _, _| {});
        assert!(fill.is_ready(&dev.volume), "{extents} extents");
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        resident += payload.len();
        let live = storage.live_pool().unwrap();
        assert_eq!(
            live.versions()[lease.id().slot_index()].load(std::sync::atomic::Ordering::Relaxed),
            version,
            "{extents} extents: the index names the fill's cache version"
        );
        let mut access = live.lock().unwrap();
        let mut tables = access.tables();
        let held = live.held_charge(&mut tables, lease.id().slot().0).0;
        let ledger = tables.extents().ledger();
        access.release();
        assert_eq!(held, payload.len(), "{extents} extents: held payload");
        assert_eq!(
            (ledger.reserved, ledger.resident),
            (0, resident),
            "{extents} extents: resident payload"
        );
        let delivered = read_back(&mut dev.volume, &dev.control, &lease);
        assert_eq!(delivered.status, ReadStatus::Complete);
        assert!(delivered.bytes == payload, "{extents} extents: exact bytes");
        let mut reader = storage.register().unwrap();
        let hit = lookup(&mut reader, &key(n), RETRIES).unwrap();
        assert!(
            dev.read(&hit) == payload,
            "{extents} extents: exact bytes by lookup"
        );
        drop((hit, lease, reader));
    }
}

/// When a verified input crosses an extent's end, each extent's record holds the chunk checksums of its own bytes, so the object reads back exactly.
#[test]
fn a_verified_input_across_an_extent_end_reads_back_exactly() {
    let storage = storage();
    let buffers = arena_with(4, 4);
    let mut dev = Device::new(&storage, &buffers);
    let end = EXTENT_PAYLOAD as usize;
    for (n, (before, after)) in [(4000, 2000), (2000, 4000)].into_iter().enumerate() {
        let payload = bytes(end + 6000, 30 + n as u64);
        // The volume's count of submitted writes once the first extent's record is submitted whole.
        let first_extent =
            dev.volume.report().writes_submitted + extent_writes(&storage, payload.len())[0] as u64;
        let mut fill = reserve(&storage, &key(n as u8 + 1), &payload);
        receive_plain(&mut dev, &mut fill, &payload[..end - before]);
        settle(&mut dev.volume, &dev.control);
        assert!(
            dev.volume.report().writes_submitted < first_extent,
            "the first extent's record waits for its last bytes"
        );
        let input = &payload[end - before..end + after];
        assert_eq!(
            fill.receive_verified(&mut dev.volume, input, whole(input), &mut ample_io()),
            Ok(input.len())
        );
        assert_eq!(
            dev.volume.report().writes_submitted,
            first_extent,
            "the call submitted the rest of the first extent's commands"
        );
        stream(&mut dev, &mut fill, &payload[end + after..], |_, _, _| {});
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        let delivered = read_back(&mut dev.volume, &dev.control, &lease);
        assert_eq!(delivered.status, ReadStatus::Complete);
        assert!(
            delivered.bytes == payload,
            "{before} bytes before the extent end, {after} after"
        );
        drop(lease);
    }
}

/// A fill's `len_units` is the sum of every extent record's
/// `record_units`, before the first `receive` and in the write set that
/// `receive` begins; for an object of one extent the sum equals
/// `layout().units()`. `is_ready` compares `completed_units` with this
/// count, so publication waits for every extent from the reservation on.
#[test]
fn a_fill_counts_every_unit_of_its_object_from_its_reservation() {
    let buffers = arena_with(4, 4);
    for extents in 1..=3 {
        let storage = storage();
        let mut dev = Device::new(&storage, &buffers);
        let payload = payload(extents, extents as u64);
        let (m, b) = (METADATA as u32, (payload.len() - METADATA) as u32);
        let units: u64 = (0..extents as u64)
            .map(|index| {
                let start = index * EXTENT_PAYLOAD;
                let coverage = (payload.len() as u64 - start).min(EXTENT_PAYLOAD);
                storage.record.extent_layout(m, b, coverage).record_units()
            })
            .sum();
        let mut fill = reserve(&storage, &key(extents as u8), &payload);
        if extents == 1 {
            assert_eq!(fill.layout().units() as u64, units);
        }
        let before = fill.progress(&dev.volume);
        assert_eq!(u64::from(before.len_units), units, "{extents} extents");
        assert_eq!(before.submitted_units, 0);
        // 1,000 bytes complete no extent and fill no later segment, so the
        // call submits nothing and only begins the write set.
        let piece = &payload[..1000];
        assert_eq!(
            fill.receive(&mut dev.volume, piece, &mut ample_io()),
            Ok(piece.len())
        );
        let staged = fill.progress(&dev.volume);
        assert_eq!(
            u64::from(staged.len_units),
            units,
            "{extents} extents: write set"
        );
        assert_eq!(staged.submitted_units, 0);
        fill.abort();
    }
}

#[test]
fn a_stale_header_landed_on_a_later_extent_ends_the_read_behind_the_extents_ahead_of_it() {
    let storage = storage();
    let buffers = arena_with(4, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.control.record_attempts();
    let near = payload(1, 9);
    let mut fill = reserve(&storage, &key(2), &near);
    stream(&mut dev, &mut fill, &near, |_, _, _| {});
    let neighbour = (fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())).unwrap();

    let stale = payload(3, 10);
    let counts = extent_writes(&storage, stale.len());
    let mut fill = reserve(&storage, &key(1), &stale);
    let ended = fill.id();
    let extents = extents_of(&storage, ended.slot_index());
    assert_eq!(extents.len(), 3, "premise: the fill holds three extents");
    let mut held = None;
    submit(&mut dev, &mut fill, &stale, |dev, count, token| {
        if count == counts[0] + counts[1] - 1 {
            dev.control.hold(token);
            held = Some(token);
        }
    });
    fill.abort();
    let mut out = Vec::with_capacity(16);
    for _ in 0..64 {
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    assert_eq!(
        dev.control.outstanding(),
        1,
        "premise: the second extent's header write is the one command left at the device"
    );
    assert_eq!(serviced(&storage), 0);
    assert_eq!(
        extents_of(&storage, ended.slot_index()),
        extents,
        "the ended fill's slot keeps its three extents while one write is at the device"
    );

    let recorded = dev.control.attempts().len();
    dev.control
        .release(held.expect("premise: the write was submitted"));
    settle(&mut dev.volume, &dev.control);
    let [attempt] = &dev.control.attempts()[recorded..] else {
        panic!("premise: the released write records one attempt");
    };
    let attempt = attempt.clone();
    let second = super::volume_fixture::device_byte(
        &storage,
        super::extent::ExtentLocator::new(extents[1].0, extents[1].1 as u32).unwrap(),
    );
    assert_eq!(
        attempt.start as usize, second,
        "premise: the attempt starts at the second extent's first byte"
    );
    serviced(&storage);

    let refilled = payload(3, 11);
    let mut fill = reserve(&storage, &key(1), &refilled);
    stream(&mut dev, &mut fill, &refilled, |_, _, _| {});
    let lease = (fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())).unwrap();
    assert_eq!(
        extents_of(&storage, lease.id().slot_index()),
        extents,
        "premise: the refill takes the ended fill's extents in their order"
    );
    let own = read_back(&mut dev.volume, &dev.control, &lease);
    assert_eq!(own.status, ReadStatus::Complete);
    assert!(own.bytes == refilled, "the refill reads back its own bytes");

    dev.control.land_attempt(&attempt);
    let mut reader = storage.register().unwrap();
    let hit = lookup(&mut reader, &key(1), RETRIES).unwrap();
    for lease in [&hit, &lease] {
        let read = read_back(&mut dev.volume, &dev.control, lease);
        assert_eq!(
            read.status,
            ReadStatus::HeaderMismatch(HeaderMismatch::Allocation {
                expected: lease.id().record_tag(),
                found: ended.record_tag(),
            })
        );
        assert!(
            read.bytes == refilled[..EXTENT_PAYLOAD as usize],
            "the read delivers the refill's first extent and no byte behind it, not {} bytes",
            read.bytes.len()
        );
    }
    let near_read = read_back(&mut dev.volume, &dev.control, &neighbour);
    assert_eq!(near_read.status, ReadStatus::Complete);
    assert!(near_read.bytes == near, "the neighbour's own bytes");
}

/// Each pair gives the first unit and unit count of an extent held by `slot`.
fn extents_of(storage: &Storage<TestPlatform>, slot: usize) -> Vec<(u64, u64)> {
    let mut holdings = super::conservation::Holdings::default();
    storage.holdings_into(&mut holdings);
    (holdings.extents.iter())
        .filter(|extent| extent.slot as usize == slot)
        .map(|extent| (extent.start, extent.len))
        .collect()
}

/// Write commands each extent's record takes, for a payload of `len` bytes.
fn extent_writes(storage: &Storage<TestPlatform>, len: usize) -> Vec<usize> {
    let (m, b) = (METADATA as u32, (len - METADATA) as u32);
    (0..len.div_ceil(EXTENT_PAYLOAD as usize))
        .map(|index| {
            let start = index as u64 * EXTENT_PAYLOAD;
            let coverage = (len as u64 - start).min(EXTENT_PAYLOAD);
            let units = storage.record.extent_layout(m, b, coverage).record_units();
            (units as usize * IO_UNIT).div_ceil(BUFFER as usize)
        })
        .collect()
}

/// Replaces an object of two extents by one of three for each extent of `failing`, whose middle write ends with `status`,
/// and judges the replacement as one whose write failed.
fn a_replacement_whose_write_ends(failing: std::ops::Range<usize>, status: DeviceStatus) {
    for failed in failing {
        let storage = storage();
        let buffers = arena_with(4, 4);
        let mut dev = Device::new(&storage, &buffers);
        let incumbent = payload(2, 9);
        let mut fill = reserve(&storage, &key(1), &incumbent);
        stream(&mut dev, &mut fill, &incumbent, |_, _, _| {});
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        let free = pool(&storage).0.free / IO_UNIT;
        let replacement = payload(3, 10);
        let counts = extent_writes(&storage, replacement.len());
        let target: usize = counts[..failed].iter().sum::<usize>() + counts[failed] / 2;
        let mut fill = reserve(&storage, &key(1), &replacement);
        stream(&mut dev, &mut fill, &replacement, |dev, count, token| {
            if count == target {
                dev.control.fault(token, Fault::Status(status));
            }
        });
        assert!(
            !fill.is_ready(&dev.volume),
            "extent {failed}: a fill with a failed write is ready to publish"
        );
        assert!(
            fill.progress(&dev.volume).failed,
            "extent {failed}: the set failed"
        );
        let extents = extents_of(&storage, fill.id().slot_index());
        let cap = hold_unit_limit(768);
        assert!(
            extents.len() == 3 && extents[2].1 <= cap && extents[..2].iter().all(|e| e.1 > cap),
            "premise: the unit cap admits the last extent and refuses each full one: {extents:?}"
        );
        assert_eq!(
            fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .err(),
            Some(FillPublishError::Incomplete),
            "extent {failed}"
        );
        assert!(
            dev.read(&lease) == incumbent,
            "extent {failed}: the incumbent's bytes"
        );
        let mut reader = storage.register().unwrap();
        let hit = lookup(&mut reader, &key(1), RETRIES).unwrap();
        assert_eq!(
            hit.id(),
            lease.id(),
            "extent {failed}: the incumbent is current"
        );
        drop((hit, reader));
        settle(&mut dev.volume, &dev.control);
        for _ in 0..8 {
            service(&storage);
            let _ = storage.service(&mut budget());
        }
        let taken = extents[failed];
        let (held, kept) = if failed == 2 {
            ((vec![taken], taken.1), 0)
        } else {
            ((Vec::new(), 0), taken.1)
        };
        assert_eq!(
            (write_holds(&storage), storage.kept_units()),
            (held, kept),
            "extent {failed}: the hold set holds the extent the failed command wrote where the unit cap admits it, \
             and past the cap the extent is kept"
        );
        assert_eq!(
            pool(&storage).0.free / IO_UNIT,
            free - taken.1 as usize,
            "extent {failed}: every unit of the replacement's other extents is free again"
        );
        for (index, extent) in extents.iter().enumerate() {
            assert_eq!(
                units_free(&storage, (extent.0, extent.1 as u32)),
                index != failed,
                "extent {failed}: extent {index}"
            );
        }
        assert_eq!(judged(&storage), Ok(()), "extent {failed}");
        drop(lease);
    }
}

/// A replacement of three extents whose write at the first, middle or final
/// extent fails publishes nothing: publication refuses `Incomplete`, the
/// incumbent's bytes still read back.
#[test]
fn a_failed_write_at_any_extent_publishes_nothing_and_keeps_the_incumbent() {
    a_replacement_whose_write_ends(0..3, DeviceStatus::Kernel(-5));
}

/// The planted terminal reads as a success where the write moved no byte, as one would in a volume that credits a failed
/// write.
#[test]
#[should_panic(expected = "extent 0: a fill with a failed write is ready to publish")]
fn negative_control_a_failed_write_credited_as_written_makes_the_fill_ready() {
    a_replacement_whose_write_ends(0..1, DeviceStatus::Kernel(BUFFER as i32));
}

#[test]
fn a_failed_sequence_at_the_hold_cap_holds_the_failed_extent_it_pops_first_and_keeps_the_other_failed_one()
 {
    let units = 2304;
    let storage = storage_admitting(units, 3);
    let buffers = arena_with(4, 4);
    let (volume, control) = attach_sized(&storage, &buffers, DEPTH, BUFFER, 16 << 20)
        .expect("premise: the device holds the volume");
    let mut dev = Device { volume, control };
    fill_holds(&storage, HOLD_LIMIT - 1);
    let free = pool(&storage).0.free / IO_UNIT;
    let replacement = payload(3, 10);
    let counts = extent_writes(&storage, replacement.len());
    let last = counts[0] + counts[1];
    let mut fill = reserve(&storage, &key(1), &replacement);
    let extents = extents_of(&storage, fill.id().slot_index());
    assert!(
        extents.len() == 3 && extents[0].1 <= hold_unit_limit(units as u64),
        "premise: the unit cap admits each of the three extents: {extents:?}"
    );
    stream(&mut dev, &mut fill, &replacement, |dev, count, token| {
        if count == 0 || count == last {
            dev.control
                .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
        }
    });
    assert!(fill.progress(&dev.volume).failed, "premise: the set failed");
    fill.abort();
    settle(&mut dev.volume, &dev.control);
    for _ in 0..8 {
        service(&storage);
        let _ = storage.service(&mut budget());
    }
    let (holds, held) = write_holds(&storage);
    assert_eq!(
        (holds.len(), holds[HOLD_LIMIT - 1], held),
        (HOLD_LIMIT, extents[2], extents[2].1),
        "the last extent, popped first, takes the last entry, and the full set refuses the first extent"
    );
    assert_eq!(
        (storage.pool_report()).map(|report| (report.holds_refused, report.kept_units)),
        Some((1, extents[0].1)),
        "the pool counts the first extent's refused hold alone: no command of the second extent failed"
    );
    assert_eq!(
        pool(&storage).0.free / IO_UNIT,
        free - (held + extents[0].1) as usize,
        "the extent that no failed command wrote is free again, and no other"
    );
    assert!(
        units_free(&storage, (extents[1].0, extents[1].1 as u32))
            && !units_free(&storage, (extents[0].0, 1)),
        "the second extent returns alone, beside the kept first one"
    );
}

/// Service reports as reclaimed the bytes of the units that rejoin the free
/// set.
#[test]
fn service_reports_as_reclaimed_only_the_units_that_rejoin_the_free_set() {
    for (extents, full) in [(3, false), (1, false), (3, true), (1, true)] {
        let storage = storage();
        let buffers = arena_with(4, 4);
        let mut dev = Device::new(&storage, &buffers);
        if full {
            fill_holds(&storage, HOLD_LIMIT);
        }
        let free = pool(&storage).0.free / IO_UNIT;
        let failing = payload(extents, 10);
        let mut fill = reserve(&storage, &key(1), &failing);
        let total = free - pool(&storage).0.free / IO_UNIT;
        let counts = extent_writes(&storage, failing.len());
        let last = extents - 1;
        let target: usize = counts[..last].iter().sum::<usize>() + counts[last] / 2;
        stream(&mut dev, &mut fill, &failing, |dev, count, token| {
            if count == target {
                dev.control
                    .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
            }
        });
        assert!(fill.progress(&dev.volume).failed, "premise: the set failed");
        fill.abort();
        settle(&mut dev.volume, &dev.control);
        let (mut reclaimed, mut returns) = (0, 0);
        for _ in 0..8 {
            service(&storage);
            let report = storage.service(&mut budget()).expect("service runs");
            reclaimed += report.reclaimed_bytes;
            returns += report.partial + report.serviced;
        }
        let case = format!("{extents} extents, full {full}");
        assert_eq!(
            returns, extents,
            "{case}: premise: service returned each extent, the first with its slot"
        );
        let (held, kept) = (write_holds(&storage).1, storage.kept_units());
        assert_eq!(
            (held > 0, kept > 0),
            (!full, full),
            "{case}: premise: the hold set takes the last extent, and planted full it leaves it kept"
        );
        let held = (held + kept) as usize;
        assert!(
            held < total || extents == 1,
            "{case}: premise: no failed command wrote a full extent"
        );
        assert_eq!(
            pool(&storage).0.free / IO_UNIT,
            free - held,
            "{case}: premise: every other unit is free again"
        );
        assert_eq!(
            reclaimed,
            (total - held) * IO_UNIT,
            "{case}: the report counts the units that rejoined the free set"
        );
    }
}

#[test]
fn a_builder_promised_ahead_of_the_stop_places_nothing_behind_it_and_a_promise_is_refused() {
    use super::builder::PromiseError;
    use super::reserve::ReserveError;
    let storage = storage();
    let buffers = arena_with(4, 4);
    let mut dev = Device::new(&storage, &buffers);
    let len = payload(3, 1).len() - METADATA;
    let promise = || storage.promise(Some(METADATA), Some(len), &mut budget());
    let free = pool(&storage).0.free;
    let mut builder = promise().expect("premise: the pool promises the object");
    fill_holds(&storage, HOLD_LIMIT);
    let failed = ended_sequence(&storage, &mut dev, 1, Some(0));
    serviced(&storage);
    assert_eq!(storage.kept_units(), failed[0].1, "premise: the stop");
    let stopped = PromiseError::Reserve(ReserveError::WritesFailed);
    let before = pool(&storage);
    assert_eq!(builder.place(&mut budget()), Err(stopped));
    assert_eq!(builder.placed(), 0);
    assert_eq!(promise().err(), Some(stopped));
    assert_eq!(pool(&storage), before, "a refusal moves no unit");
    assert!(builder.cancel());
    assert_eq!(
        pool(&storage).0.free,
        free - failed[0].1 as usize * IO_UNIT,
        "the kept extent alone stays taken"
    );
}

#[test]
fn a_failed_sequence_under_the_hold_caps_holds_the_extent_its_failed_command_wrote() {
    for failed in 0..3 {
        failed_sequence(failed, Dropped::No);
    }
}

#[test]
fn a_failed_sequence_whose_range_was_dropped_holds_each_of_its_extents() {
    for failed in 0..3 {
        failed_sequence(failed, Dropped::Full);
    }
}

#[test]
fn a_dropped_range_holds_each_extent_of_its_sequence_behind_an_entry_that_reopens_ahead_of_service()
{
    for failed in 0..3 {
        failed_sequence(failed, Dropped::Reopened);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dropped {
    No,
    Full,
    Reopened,
}

fn sequence_device<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
) -> Device<'s, 'a> {
    let (volume, control) = attach_sized(storage, buffers, DEPTH, BUFFER, 32 << 20)
        .expect("premise: the device holds the volume");
    Device { volume, control }
}

fn planted_range(units: usize, at: u64) -> super::extent::ExtentLocator {
    super::extent::ExtentLocator::new(units as u64 - at, 1).expect("a locator")
}

fn plant_ranges(storage: &Storage<TestPlatform>, units: usize) {
    let ranges = &storage.live_pool().expect("a live storage").failed_writes;
    for at in 1..=super::failed_writes::FAILED_WRITE_LIMIT as u64 {
        assert!(
            ranges.record(planted_range(units, at)),
            "premise: a range on a free unit takes entry {at}"
        );
    }
}

fn reopen_entry(storage: &Storage<TestPlatform>, units: usize) {
    let ranges = &storage.live_pool().expect("a live storage").failed_writes;
    assert!(
        ranges.take(planted_range(units, 1)),
        "premise: the take clears one planted range"
    );
}

fn ended_sequence<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
    failed: Option<usize>,
) -> Vec<(u64, u64)> {
    let replacement = payload(3, 10 + u64::from(n));
    let counts = extent_writes(storage, replacement.len());
    let target = failed.map(|at| counts[..at].iter().sum::<usize>() + counts[at] / 2);
    let mut fill = reserve(storage, &key(n), &replacement);
    let extents = extents_of(storage, fill.id().slot_index());
    assert_eq!(extents.len(), 3, "premise: fill {n} holds three extents");
    stream(dev, &mut fill, &replacement, |dev, count, token| {
        if Some(count) == target {
            dev.control
                .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
        }
    });
    assert_eq!(
        fill.progress(&dev.volume).failed,
        failed.is_some(),
        "premise: fill {n} failed exactly where a command was faulted"
    );
    fill.abort();
    settle(&mut dev.volume, &dev.control);
    extents
}

fn serviced(storage: &Storage<TestPlatform>) -> usize {
    let mut reclaimed = 0;
    for _ in 0..8 {
        service(storage);
        reclaimed += storage
            .service(&mut budget())
            .map_or(0, |report| report.reclaimed_bytes);
    }
    reclaimed
}

fn held_exactly(
    storage: &Storage<TestPlatform>,
    mut held: Vec<(u64, u64)>,
    all: &[(u64, u64)],
    free: usize,
    case: &str,
) -> u64 {
    held.sort_unstable();
    let held_units: u64 = held.iter().map(|extent| extent.1).sum();
    let (mut holds, units_held) = write_holds(storage);
    holds.sort_unstable();
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for &(start, len) in &held {
        match runs.last_mut() {
            Some(run) if run.0 + run.1 == start => run.1 += len,
            _ => runs.push((start, len)),
        }
    }
    assert_eq!(
        (holds, units_held),
        (runs, held_units),
        "{case}: the hold set's entries and units"
    );
    assert_eq!(
        pool(storage).0.free / IO_UNIT,
        free - held_units as usize,
        "{case}: every unit the hold set leaves is free again"
    );
    for (index, extent) in all.iter().enumerate() {
        assert_eq!(
            units_free(storage, (extent.0, extent.1 as u32)),
            !held.contains(extent),
            "{case}: extent {index} is free exactly when the hold set left it"
        );
    }
    assert_eq!(
        judged(storage),
        Ok(()),
        "{case}: the holdings behind service"
    );
    held_units
}

fn failed_sequence(failed: usize, dropped: Dropped) {
    let units = 2304;
    let storage = storage_admitting(units, 3);
    let buffers = arena_with(4, 4);
    let mut dev = sequence_device(&storage, &buffers);
    let free = pool(&storage).0.free / IO_UNIT;
    if dropped != Dropped::No {
        plant_ranges(&storage, units);
    }
    let extents = ended_sequence(&storage, &mut dev, 1, Some(failed));
    let total: u64 = extents.iter().map(|extent| extent.1).sum();
    assert!(
        total <= hold_unit_limit(units as u64),
        "premise: the caps admit each of the three extents: {extents:?}"
    );
    if dropped == Dropped::Reopened {
        reopen_entry(&storage, units);
    }
    let reclaimed = serviced(&storage);
    let case = format!("extent {failed}, dropped {dropped:?}");
    let held = match dropped {
        Dropped::No => vec![extents[failed]],
        Dropped::Full | Dropped::Reopened => extents.clone(),
    };
    let held_units = held_exactly(&storage, held, &extents, free, &case);
    assert_eq!(
        reclaimed,
        (total - held_units) as usize * IO_UNIT,
        "{case}: service reports the bytes it freed and none of a held extent"
    );
}

#[test]
fn an_unmarked_sequence_returned_behind_a_dropped_range_is_held_nowhere() {
    let units = 2304;
    let storage = storage_admitting(units, 3);
    let buffers = arena_with(4, 4);
    let mut dev = sequence_device(&storage, &buffers);
    let free = pool(&storage).0.free / IO_UNIT;
    plant_ranges(&storage, units);
    let dropped = ended_sequence(&storage, &mut dev, 1, Some(1));
    let total: u64 = dropped.iter().map(|extent| extent.1).sum();
    assert!(
        total <= hold_unit_limit(units as u64),
        "premise: the caps admit each extent of the failed fill: {dropped:?}"
    );
    let unmarked = ended_sequence(&storage, &mut dev, 2, None);
    serviced(&storage);
    let all = [dropped.clone(), unmarked].concat();
    held_exactly(&storage, dropped, &all, free, "an unmarked sequence");
}

#[test]
fn a_marked_sequence_with_each_range_recorded_behind_another_s_dropped_range_holds_its_failed_extent_alone()
 {
    for failed in 0..3 {
        let units = 4608;
        let storage = storage_admitting(units, 3);
        let buffers = arena_with(4, 4);
        let mut dev = sequence_device(&storage, &buffers);
        let free = pool(&storage).0.free / IO_UNIT;
        plant_ranges(&storage, units);
        let dropped = ended_sequence(&storage, &mut dev, 1, Some(1));
        reopen_entry(&storage, units);
        let recorded = ended_sequence(&storage, &mut dev, 2, Some(failed));
        let ranges = &storage.live_pool().expect("a live storage").failed_writes;
        assert!(
            !ranges.record(planted_range(units, 1)),
            "premise: extent {failed}: the second fill's range took the reopened entry"
        );
        let held = [dropped.clone(), vec![recorded[failed]]].concat();
        let total: u64 = [&dropped[..], &recorded[..]]
            .concat()
            .iter()
            .map(|extent| extent.1)
            .sum();
        assert!(
            total <= hold_unit_limit(units as u64),
            "premise: extent {failed}: the caps admit every extent of both fills"
        );
        serviced(&storage);
        let all = [dropped, recorded].concat();
        let case = format!("extent {failed}");
        held_exactly(&storage, held, &all, free, &case);
    }
}

#[test]
fn a_sequence_with_a_recorded_and_a_dropped_range_holds_each_extent_and_its_return_clears_the_recorded_range()
 {
    for recorded_first in [true, false] {
        let units = 2304;
        let storage = storage_admitting(units, 3);
        let buffers = arena_with(4, 4);
        let mut dev = sequence_device(&storage, &buffers);
        let free = pool(&storage).0.free / IO_UNIT;
        plant_ranges(&storage, units);
        if recorded_first {
            reopen_entry(&storage, units);
        }
        let replacement = payload(3, 10);
        let counts = extent_writes(&storage, replacement.len());
        let (first, last) = (counts[0] / 2, counts[0] + counts[1] + counts[2] / 2);
        let mut fill = reserve(&storage, &key(1), &replacement);
        let extents = extents_of(&storage, fill.id().slot_index());
        let total: u64 = extents.iter().map(|extent| extent.1).sum();
        assert!(
            extents.len() == 3 && total <= hold_unit_limit(units as u64),
            "premise: the caps admit each of the three extents: {extents:?}"
        );
        stream(&mut dev, &mut fill, &replacement, |dev, count, token| {
            if count == last && !recorded_first {
                reopen_entry(&storage, units);
            }
            if count == first || count == last {
                dev.control
                    .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
            }
        });
        assert!(fill.progress(&dev.volume).failed, "premise: the set failed");
        fill.abort();
        settle(&mut dev.volume, &dev.control);
        let case = format!("recorded first {recorded_first}");
        let ranges = &storage.live_pool().expect("a live storage").failed_writes;
        let (probe, next) = (planted_range(units, 65), planted_range(units, 66));
        assert!(
            !ranges.record(probe),
            "premise: {case}: one of the two failed commands recorded its range, so the table is full"
        );
        serviced(&storage);
        held_exactly(&storage, extents.clone(), &extents, free, &case);
        assert!(
            ranges.record(probe),
            "{case}: the return cleared the range the sequence recorded"
        );
        assert!(
            !ranges.record(next),
            "{case}: the return cleared that one range alone"
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Landed {
    New,
    Old,
    Damage,
}

/// The device holds a three-extent replacement's writes until the pending count reaches
/// `write_share() + storage.metadata_commands + 1`. The write that reaches this threshold occupies the lent read slot,
/// and the device completes it normally, tears it after eight sectors, or reports success despite corruption. A torn
/// write leaves the incumbent current; after `Fault::CorruptSuccess`, `fill.publish` succeeds, and the replacement
/// read stops at the damaged chunk.
#[test]
fn a_fill_write_in_a_lent_read_slot_lands_new_old_or_its_damage_row() {
    for (fault, landed) in [
        (None, Landed::New),
        (Some(Fault::TornWrite { sectors: 8 }), Landed::Old),
        (Some(Fault::CorruptSuccess), Landed::Damage),
    ] {
        let storage = storage();
        let buffers = arena_with(4, 12);
        let mut dev = Device::new(&storage, &buffers);
        let incumbent = payload(2, 9);
        let mut fill = reserve(&storage, &key(1), &incumbent);
        stream(&mut dev, &mut fill, &incumbent, |_, _, _| {});
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        service(&storage);
        let shares = dev.volume.write_share() + storage.metadata_commands;
        assert_eq!(
            dev.volume.write_room(),
            shares + 1,
            "{landed:?}: the idle room lends one read slot beside the kept one"
        );
        let replacement = payload(3, 10);
        let mut fill = reserve(&storage, &key(1), &replacement);
        let (mut held, mut lent) = (Vec::new(), None);
        stream(&mut dev, &mut fill, &replacement, |dev, count, token| {
            if lent.is_some() {
                return;
            }
            dev.control.hold(token);
            held.push(token);
            if count == shares as usize {
                lent = Some(dev.volume.table_report().pending);
                if let Some(fault) = fault {
                    dev.control.fault(token, fault);
                }
                for token in held.drain(..) {
                    dev.control.release(token);
                }
            }
        });
        assert_eq!(
            lent,
            Some(shares + 1),
            "{landed:?}: the write took a read slot above both shares"
        );
        let mut reader = storage.register().unwrap();
        match landed {
            Landed::New => {
                let fresh = fill
                    .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                    .unwrap();
                let delivered = read_back(&mut dev.volume, &dev.control, &fresh);
                assert_eq!(delivered.status, ReadStatus::Complete);
                assert!(delivered.bytes == replacement, "the new bytes");
                let hit = lookup(&mut reader, &key(1), RETRIES).unwrap();
                assert_eq!(hit.id(), fresh.id(), "the replacement is current");
                assert!(dev.read(&hit) == replacement, "the new bytes by lookup");
                drop((hit, fresh));
            }
            Landed::Old => {
                assert!(fill.progress(&dev.volume).failed, "the set failed");
                assert_eq!(
                    fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                        .err(),
                    Some(FillPublishError::Incomplete)
                );
                assert!(dev.read(&lease) == incumbent, "the incumbent's bytes");
                let hit = lookup(&mut reader, &key(1), RETRIES).unwrap();
                assert_eq!(hit.id(), lease.id(), "the incumbent is current");
                drop(hit);
            }
            Landed::Damage => {
                let fresh = fill
                    .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                    .unwrap();
                let delivered = read_back(&mut dev.volume, &dev.control, &fresh);
                assert!(
                    matches!(delivered.status, ReadStatus::ChunkMismatch { .. }),
                    "{:?}",
                    delivered.status
                );
                let verified = delivered.bytes.len();
                assert!(
                    verified < replacement.len() && delivered.bytes == replacement[..verified],
                    "only the verified chunks ahead of the damage, {verified} bytes"
                );
                drop(fresh);
            }
        }
        settle(&mut dev.volume, &dev.control);
        drop((reader, lease));
    }
}

/// The table gets the first write's terminal four times and no terminal for the last write. `last_bytes` is the payload of
/// the final extent. Where `counted`, its write is as long as the first, and applying the first terminal again after the
/// three stale picks makes the fill ready.
fn a_fill_whose_final_write_never_completes(last_bytes: usize, counted: bool) {
    let storage = storage();
    let buffers = arena_with(4, 4);
    let mut dev = Device::new(&storage, &buffers);
    // The final record takes one unit at 3,000 payload bytes and a whole buffer at 15,000.
    let payload = bytes(EXTENT_PAYLOAD as usize + last_bytes, 3);
    let total: usize = extent_writes(&storage, payload.len()).iter().sum();
    let (mut first, mut last) = (None, None);
    let mut fill = reserve(&storage, &key(1), &payload);
    let mut out = Vec::with_capacity(16);
    let mut taken = 0;
    for _ in 0..4096 {
        if taken == payload.len() {
            break;
        }
        let piece = &payload[taken..(taken + BUFFER as usize).min(payload.len())];
        let before = dev.volume.report().writes_submitted;
        if let Ok(n) = fill.receive(&mut dev.volume, piece, &mut ample_io()) {
            taken += n;
        }
        let new = (dev.volume.report().writes_submitted - before) as usize;
        let tokens = writes(&dev);
        for (at, token) in tokens[tokens.len() - new..].iter().enumerate() {
            let count = dev.volume.report().writes_submitted as usize - new + at;
            if count == 0 {
                first = Some(*token);
            }
            if count == total - 1 {
                dev.control.fault(*token, Fault::DropCompletion);
                last = Some(*token);
            }
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    let _ = fill.receive(&mut dev.volume, &[], &mut ample_io());
    for _ in 0..4 {
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    let stale = dev.volume.report().stale;
    let completed = fill.progress(&dev.volume).completed_units;
    for _ in 0..3 {
        dev.control.inject(
            Completion {
                token: first.unwrap(),
                status: DeviceStatus::Kernel(BUFFER as i32),
            },
            Injection::Duplicate,
        );
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    assert!(
        dev.volume.table_tokens().contains(&(last.unwrap(), true)),
        "premise: the final write has no terminal"
    );
    if counted {
        dev.volume
            .count_again(first.unwrap(), BUFFER / IO_UNIT as u32);
        assert!(
            fill.is_ready(&dev.volume),
            "premise: the second count makes the fill ready: {:?}",
            fill.progress(&dev.volume)
        );
    }
    assert!(
        dev.volume.report().stale >= stale + 3,
        "{:?}",
        dev.volume.report()
    );
    let progress = fill.progress(&dev.volume);
    assert_eq!(
        progress.completed_units, completed,
        "a duplicate stands in for no missing write: {progress:?}"
    );
    assert_eq!(
        fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .err(),
        Some(FillPublishError::Incomplete)
    );
}

/// Duplicate terminals of the first write cannot replace a missing final terminal. The final write is a full buffer or
/// one unit; in both cases the volume counts the repeats stale and publication refuses `Incomplete`.
#[test]
fn duplicate_first_completions_never_stand_in_for_a_missing_final_write() {
    a_fill_whose_final_write_never_completes(15_000, false);
    a_fill_whose_final_write_never_completes(3_000, false);
}

/// After the three stale picks, the planted volume credits the first write once more while the final terminal is missing.
#[test]
#[should_panic(expected = "a duplicate stands in for no missing write")]
fn negative_control_a_first_write_counted_twice_completes_the_fill() {
    a_fill_whose_final_write_never_completes(15_000, true);
}

/// Offers `fill` the buffer of `payload` from byte `at`.
fn next_piece<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    payload: &[u8],
    at: usize,
) -> Result<usize, ReceiveError> {
    let piece = &payload[at..(at + BUFFER as usize).min(payload.len())];
    fill.receive(&mut dev.volume, piece, &mut ample_io())
}

/// Two fills whose writes the device holds fill the write share,
/// `depth - read_commands - metadata_commands`, the idle metadata slot
/// and one idle read slot. Further write submissions return `TableFull`; a read still submits into
/// the read share. Aborting a fill with its writes held returns none of
/// those slots: the other fill stays refused until the held writes reach
/// their terminals.
#[test]
fn fills_share_the_write_share_and_a_read_keeps_its_own() {
    let storage = storage();
    // Buffers to spare beyond the share, so only the share refuses.
    let buffers = arena_with(4, 12);
    let mut dev = Device::new(&storage, &buffers);
    let small = payload(1, 1);
    let mut fill = reserve(&storage, &key(9), &small);
    stream(&mut dev, &mut fill, &small, |_, _, _| {});
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    // The published fill's record frees for the next attempts.
    service(&storage);
    let payloads = [payload(2, 2), payload(2, 3)];
    let mut fills = [
        reserve(&storage, &key(1), &payloads[0]),
        reserve(&storage, &key(2), &payloads[1]),
    ];
    let mut taken = [0usize; 2];
    let mut held = Vec::new();
    for _ in 0..64 {
        for (at, fill) in fills.iter_mut().enumerate() {
            let payload = &payloads[at];
            let piece = &payload[taken[at]..(taken[at] + BUFFER as usize).min(payload.len())];
            let before = dev.volume.report().writes_submitted;
            if let Ok(n) = fill.receive(&mut dev.volume, piece, &mut ample_io()) {
                taken[at] += n;
            }
            let new = (dev.volume.report().writes_submitted - before) as usize;
            let tokens = writes(&dev);
            for token in &tokens[tokens.len() - new..] {
                dev.control.hold(*token);
                held.push(*token);
            }
        }
    }
    // Writes borrow the idle metadata slot and one idle read slot; the volume keeps the other read slot for reads.
    let share = usize::from(DEPTH) - 1;
    assert_eq!(
        held.len(),
        share,
        "the writes hold the write share, the metadata slot and the lent read slot"
    );
    let table = dev.volume.table_report();
    assert_eq!(table.pending as usize, share);
    assert_eq!(
        next_piece(&mut dev, &mut fills[1], &payloads[1], taken[1]),
        Err(ReceiveError::TableFull),
        "the writes' room is full"
    );
    let [first, mut second] = fills;
    first.abort();
    assert_eq!(
        (
            dev.volume.write_room(),
            dev.volume.table_report().free_slots
        ),
        (0, 1),
        "an aborted fill's held writes keep their slots, the kept read slot stays free"
    );
    assert_eq!(
        next_piece(&mut dev, &mut second, &payloads[1], taken[1]),
        Err(ReceiveError::TableFull),
        "the volume's room refuses the other fill beside a free table slot"
    );
    let reads = dev.volume.report().reads_submitted;
    let op = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    assert_eq!(
        dev.volume.report().reads_submitted,
        reads + 1,
        "the read submits into the kept read slot"
    );
    for token in held {
        dev.control.release(token);
    }
    settle(&mut dev.volume, &dev.control);
    stream(
        &mut dev,
        &mut second,
        &payloads[1][taken[1]..],
        |_, _, _| {},
    );
    assert!(second.is_ready(&dev.volume));
    let _ = op;
    drop((second, lease));
}

/// The pool's raw and slot partitions and its escrow units.
fn pool(storage: &Storage<TestPlatform>) -> (RawPartition, SlotPartition, u64) {
    let report = storage.pool_report().unwrap();
    let ledger = report.ledger.unwrap();
    (ledger.raw, ledger.slots, report.escrow_units)
}

/// Begins a fill under `key(1)` on `storage`, whose tables carry a sequence
/// arena only when `has_arena`, and admits the two-extent object for it.
/// The attempt holds the first fill record, and no slot is filling and no
/// unit promised. Returns the attempt, the admission and the body length.
fn two_extent_fill(
    storage: &Storage<TestPlatform>,
    has_arena: bool,
) -> (FillAttempt<'_, TestPlatform>, Admitted, usize) {
    assert_eq!(
        storage.live_pool().unwrap().image.tables.has_arena(),
        has_arena
    );
    let payload = payload(2, 1);
    assert_eq!(payload.len(), EXTENT_PAYLOAD as usize + 3000);
    let body = payload.len() - METADATA;
    let attempt = begin(storage, &key(1)).unwrap();
    let admitted = admit(storage, METADATA, body);
    assert_eq!(admitted.extents(), 2);
    assert_eq!(records(storage), [live(1), Record::Free]);
    let (_, slots, escrow) = pool(storage);
    assert_eq!((slots.filling, escrow), (0, 0));
    (attempt, admitted, body)
}

/// A volume without a sequence arena admits an object of several extents
/// and refuses its fill reservation `MultipleExtents`, claiming nothing:
/// the attempt's record departs, and the pool's partitions and escrow are
/// what they were before the reservation.
#[test]
fn a_volume_without_an_arena_refuses_a_multi_extent_fill() {
    let storage = storage_with(0);
    let (attempt, admitted, body) = two_extent_fill(&storage, false);
    let before = pool(&storage);
    let refused = attempt
        .reserve_storage(admitted, Some(METADATA), Some(body), TRIES, &mut budget())
        .err();
    assert_eq!(
        refused,
        Some(super::FillReserveError::Layout(
            super::layout::LayoutError::MultipleExtents { extents: 2 }
        ))
    );
    assert_eq!(records(&storage), [departed(1, false), Record::Free]);
    assert_eq!(pool(&storage), before);
    assert_eq!(before.1.filling, 0);
}

/// The same configuration with one sequence arena root reserves the same
/// object, and the reservation holds one filling slot.
#[test]
fn a_volume_with_an_arena_reserves_the_same_two_extent_object() {
    let storage = storage_with(1);
    let (attempt, admitted, body) = two_extent_fill(&storage, true);
    let reserved =
        attempt.reserve_storage(admitted, Some(METADATA), Some(body), TRIES, &mut budget());
    assert_eq!(reserved.as_ref().err(), None);
    assert_eq!(pool(&storage).1.filling, 1);
    drop(reserved);
}

/// A fill's progress counts its outstanding write commands: at an extent
/// boundary, with the first extent's short final segment and the second
/// extent's one-unit record both in flight, the count equals the volume's
/// in-flight writes, which the outstanding units rounded up to whole
/// segments understate by one.
#[test]
fn outstanding_commands_count_each_partial_segment_across_an_extent_boundary() {
    let storage = storage();
    let buffers = arena_with(4, 4);
    let mut dev = Device::new(&storage, &buffers);
    let payload = payload(2, 5);
    let counts = extent_writes(&storage, payload.len());
    assert_eq!(counts[1], 1, "the last extent is one short command");
    // The first extent's segments submit in order, the short final one
    // second to last and the header's last; the second extent's one command
    // follows.
    let held_at = [counts[0] - 2, counts[0]];
    let mut fill = reserve(&storage, &key(1), &payload);
    let mut held = Vec::new();
    let mut out = Vec::with_capacity(16);
    let mut taken = 0;
    for _ in 0..4096 {
        let piece = &payload[taken..(taken + BUFFER as usize).min(payload.len())];
        let before = dev.volume.report().writes_submitted as usize;
        if let Ok(n) = fill.receive(&mut dev.volume, piece, &mut ample_io()) {
            taken += n;
        }
        let tokens = writes(&dev);
        let new = dev.volume.report().writes_submitted as usize - before;
        for (at, token) in tokens[tokens.len() - new..].iter().enumerate() {
            if held_at.contains(&(before + at)) {
                dev.control.hold(*token);
                held.push(*token);
            }
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
        let progress = fill.progress(&dev.volume);
        if taken == payload.len() && progress.submitted_units == progress.len_units {
            break;
        }
    }
    for _ in 0..4 {
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    assert_eq!(held.len(), 2, "both short segments are held");
    let report = dev.volume.report();
    let inflight = report.writes_submitted - report.writes_done - report.writes_failed;
    assert_eq!(inflight, 2, "{report:?}");
    let progress = fill.progress(&dev.volume);
    let segment_units = BUFFER / IO_UNIT as u32;
    assert_eq!(
        progress.outstanding_units.div_ceil(segment_units),
        1,
        "the two short segments fit one segment's units: {progress:?}"
    );
    assert_eq!(
        u64::from(progress.outstanding_commands),
        inflight,
        "{progress:?}"
    );
    for token in held {
        dev.control.release(token);
    }
    settle(&mut dev.volume, &dev.control);
    assert!(fill.is_ready(&dev.volume));
    fill.abort();
}

/// A storage of `units` units and eight slots with one sequence arena root,
/// whose caps admit an object of `extents` extents.
pub(super) fn storage_admitting(units: usize, extents: usize) -> Storage<TestPlatform> {
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&[8], (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(units * IO_UNIT, 8);
    volume.block_roots = 1;
    let config = StorageConfig {
        body_cap: extents * EXTENT_PAYLOAD as usize,
        metadata_cap: Some(METADATA),
        object_rights: 8,
        volume,
        ..storage_config(8)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// A placement spans calls, each funded with one extent's `place_steps`
/// and two steps over: every call places exactly one extent, the escrow
/// falls to zero with the last, and the complete placement reserves a fill
/// that streams and publishes every extent. The one-call `reserve_storage`
/// under the first promise's cost plus that budget promises again for fewer
/// steps, so its first placement hold funds more than one extent; it places
/// at least two and fewer than all, then refuses `BudgetExhausted`, and
/// service returns what it placed. The refusal parks its slot as `Filling`
/// with `ABANDONED`; the tables pass the conservation judge before and after
/// one service pass, which returns part of the placement and leaves the
/// slot parked.
#[test]
fn a_placement_spans_calls_each_within_one_extents_work() {
    let extents = 5usize;
    let storage = storage_admitting(64 * 16 - 16, extents);
    let buffers = arena_with(4, 4);
    let mut dev = Device::new(&storage, &buffers);
    let payload = payload(extents, 7);
    let body = payload.len() - METADATA;
    let admitted = admit(&storage, METADATA, body);
    assert_eq!(admitted.extents() as usize, extents);
    let before = storage.pool_report().unwrap().ledger.unwrap().raw;
    let mut promise = budget();
    let mut placing = begin(&storage, &key(1))
        .unwrap()
        .promise_storage(admitted, Some(METADATA), Some(body), &mut promise)
        .unwrap();
    let promise_cost = budget().remaining() - promise.remaining();
    let steps = placing.place_steps();
    // One pass: the preflight passes, the pass debits at least one step, and
    // the budget left is below another pass's.
    let per_call = steps + 2;
    assert_eq!(
        storage.pool_report().unwrap().escrow_units,
        charge(&storage, METADATA, body)
    );
    for call in 1..=extents {
        let mut funds = WorkBudget::new(per_call);
        let complete = placing.place(&mut funds).unwrap();
        assert_eq!(placing.placed() as usize, call, "call {call}");
        assert_eq!(complete, call == extents, "call {call}");
    }
    assert_eq!(storage.pool_report().unwrap().escrow_units, 0);
    let mut fill = placing.reserve_storage(TRIES, &mut budget()).unwrap();
    stream(&mut dev, &mut fill, &payload, |_, _, _| {});
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let held = live
        .held_charge(&mut access.tables(), lease.id().slot().0)
        .0;
    access.release();
    assert_eq!(held, payload.len(), "the slot holds every extent's payload");
    drop(lease);

    // The same per-call budget in one call funds the promise and a first
    // hold of more than one extent, then refuses, with every placed extent
    // returned by service.
    let slot = storage.live_pool().unwrap().claim_order(None, 1)[0];
    let refused = begin(&storage, &key(2))
        .unwrap()
        .reserve_storage(
            admit(&storage, METADATA, body),
            Some(METADATA),
            Some(body),
            TRIES,
            &mut WorkBudget::new(promise_cost + per_call),
        )
        .err();
    assert_eq!(refused, Some(super::FillReserveError::BudgetExhausted));
    assert_eq!(storage.pool_report().unwrap().escrow_units, 0);
    conserved_at(&storage, slot, PARKED);
    let held = placed(&storage, slot);
    assert!(
        (2..extents).contains(&held),
        "premise: the refusal placed part of the object, more than one extent: {held}"
    );
    let free = storage.pool_report().unwrap().ledger.unwrap().raw.free;
    conserved_after_service(&storage, slot, PARKED);
    assert!(
        storage.pool_report().unwrap().ledger.unwrap().raw.free > free,
        "the service pass returned an extent"
    );
    for _ in 0..4 {
        service(&storage);
        let _ = storage.service(&mut budget());
    }
    let after = storage.pool_report().unwrap().ledger.unwrap().raw;
    assert_eq!(
        after.free,
        before.free
            - payload.len()
            - (charge(&storage, METADATA, body) as usize * IO_UNIT - payload.len()),
        "only the published object holds units"
    );
}

/// The extents slot `slot`'s sequence block holds, read under the pool gate.
fn placed(storage: &Storage<TestPlatform>, slot: usize) -> usize {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let (block, count, owner) = tables.sequence(slot).unwrap();
    tables.blocks().prefix(block, owner, count).unwrap().len()
}

/// Promises a three-extent object for `key(1)` and places it within three
/// calls, and returns the slot the promise claimed, `Filling` with the
/// tables passing the conservation judge, and the complete placement.
fn placed_whole(storage: &Storage<TestPlatform>) -> (usize, PlacingFill<'_, TestPlatform>) {
    let payload = payload(3, 9);
    let body = payload.len() - METADATA;
    let admitted = admit(storage, METADATA, body);
    assert_eq!(admitted.extents(), 3);
    let slot = storage.live_pool().unwrap().claim_order(None, 1)[0];
    let mut placing = begin(storage, &key(1))
        .unwrap()
        .promise_storage(admitted, Some(METADATA), Some(body), &mut budget())
        .unwrap();
    assert!(
        (0..3).any(|_| placing.place(&mut budget()).unwrap()),
        "premise: three calls complete the placement"
    );
    conserved_at(storage, slot, FILLING);
    (slot, placing)
}

/// A complete placement whose attempt was revoked before it takes the shard
/// hold refuses `Superseded` at its revalidation. With the pool gate free
/// the refusal returns the placed extents and the slot in one hold: the
/// tables pass the conservation judge and the slot is `Free` before any
/// service pass, and again after one.
#[test]
fn a_complete_placement_refused_at_its_revalidation_returns_every_extent_and_its_slot() {
    let storage = storage();
    let (slot, placing) = placed_whole(&storage);
    let revoked = super::attempt_tests::invalidate(&storage, &key(1)).unwrap();
    assert!(revoked.revoked.is_some(), "premise: the attempt is revoked");
    assert_eq!(
        placing.reserve_storage(TRIES, &mut budget()).err(),
        Some(super::FillReserveError::Superseded)
    );
    conserved_at(&storage, slot, FREE);
    conserved_after_service(&storage, slot, FREE);
}

/// A complete placement's revalidation spends a budget the caller passes
/// after the placement, with nothing preflighted for it. The revalidation
/// costs six steps, one each for the route's hash, the shard gate try, the
/// record visit, the key comparison, the credit attempt and the chain walk,
/// so each budget of zero to five steps refuses `BudgetExhausted` at a
/// different step. Each refusal returns the placed extents and the slot:
/// the tables pass the conservation judge and the slot is `Free`.
#[test]
fn a_complete_placement_refused_for_budget_at_each_revalidation_step_returns_its_slot() {
    let storage = storage();
    // The hashes, coordination attempts, visits and comparisons each budget
    // pays before its next step refuses: the route's hash, the shard gate
    // try, the record visit, the key comparison, the credit attempt, and
    // the chain walk's visit.
    let paid = [
        (0, 0, 0, 0),
        (1, 0, 0, 0),
        (1, 1, 0, 0),
        (1, 1, 1, 0),
        (1, 1, 1, 1),
        (1, 2, 1, 1),
    ];
    for (steps, paid) in paid.into_iter().enumerate() {
        let (slot, placing) = placed_whole(&storage);
        let mut short = WorkBudget::new(steps);
        assert_eq!(
            placing.reserve_storage(TRIES, &mut short).err(),
            Some(super::FillReserveError::BudgetExhausted),
            "budget of {steps}"
        );
        let spent = short.counters();
        assert_eq!(
            (
                (
                    spent.hashes,
                    spent.coordination_attempts,
                    spent.visits,
                    spent.comparisons
                ),
                short.remaining()
            ),
            (paid, 0),
            "premise: the budget of {steps} refused at its own step"
        );
        conserved_at(&storage, slot, FREE);
        assert_eq!(service(&storage).released, 1, "budget of {steps}");
    }
    let (_, placing) = placed_whole(&storage);
    let mut funds = WorkBudget::new(6);
    let fill = placing.reserve_storage(TRIES, &mut funds).unwrap();
    let spent = funds.counters();
    assert_eq!(
        (
            spent.hashes,
            spent.coordination_attempts,
            spent.visits,
            spent.comparisons,
            funds.remaining()
        ),
        (1, 2, 2, 1, 0),
        "premise: the revalidation's six steps"
    );
    fill.abort();
}

/// What a shard hold claims for its fill.
#[derive(Debug, PartialEq)]
struct HoldClaims {
    /// Every lease credit in use, a registered lookup's among them. The fixture
    /// is fresh, so none but its one fill can hold a credit.
    credits: usize,
    /// The place that each fill record's place word names.
    places: Vec<Option<Claimed>>,
    /// The shard's additional-key claims.
    reserved: usize,
}

/// Runs `with` on the fill table's hold under the shard gate. The caller
/// chooses the words it reads or writes, so the reading and a hand-written
/// place word each name the place words themselves.
fn with_fill_hold<R>(
    storage: &Storage<TestPlatform>,
    with: impl FnOnce(FillHold<'_, '_>) -> R,
) -> R {
    let table = storage.fill_table(SHARD).unwrap();
    let _held = gate(storage).try_lock().expect("the shard gate is free");
    // SAFETY: `fill_table` returned `table`, so the storage is live and
    // `table` is one of its root image's fill tables; `SHARD` is shard zero,
    // whose gate `_held` holds until `with` returns, so the `&mut`s formed
    // here are the only references into the keys, fingerprints and place words.
    with(unsafe { storage.fill_hold(table) })
}

/// Beside a held shard gate the helper ends the test and borrows nothing: the
/// contract of `fill_hold` asks for that gate for the whole borrow.
#[test]
#[should_panic(expected = "the shard gate is free")]
fn a_fill_hold_borrow_beside_a_held_shard_gate_ends_the_test() {
    let storage = storage();
    let _held = gate(&storage).try_lock().unwrap();
    with_fill_hold(&storage, |_| ());
}

fn hold_claims(storage: &Storage<TestPlatform>) -> HoldClaims {
    HoldClaims {
        credits: storage.lease_report().unwrap().reserved,
        places: with_fill_hold(storage, |hold| {
            hold.places.iter().map(|&word| Claimed::of(word)).collect()
        }),
        reserved: storage.shard_report(SHARD).unwrap().reserved,
    }
}

/// Completes a placement on the fresh, open `storage`, reads the claims,
/// closes the storage and has the placement's shard hold refused `Closed` by
/// the check under the shard gate. Returns the claims read ahead of the
/// close, which are none.
fn refuse_hold_closed(storage: &Storage<TestPlatform>) -> HoldClaims {
    assert!(!storage.is_closed(), "premise: the admission is open");
    let (_, placing) = placed_whole(storage);
    let ahead = hold_claims(storage);
    assert_eq!(
        ahead,
        HoldClaims {
            credits: 0,
            places: vec![None; 2],
            reserved: 0
        },
        "premise: nothing is claimed ahead of the hold"
    );
    storage.close();
    assert!(storage.is_closed(), "premise: the admission is closed");
    let taken = super::probe::counts().gate_taken;
    assert_eq!(
        placing.reserve_storage(TRIES, &mut budget()).err(),
        Some(super::FillReserveError::Closed),
        "premise: the closed storage refuses the hold"
    );
    assert!(
        super::probe::counts().gate_taken > taken,
        "premise: the hold took the shard gate ahead of its refusal"
    );
    ahead
}

/// Names every reading that differs between `ahead` and `behind`.
fn moved_claims(ahead: &HoldClaims, behind: &HoldClaims) -> Vec<&'static str> {
    [
        ("the credit count", ahead.credits != behind.credits),
        ("a place word", ahead.places != behind.places),
        (
            "the shard's reserved count",
            ahead.reserved != behind.reserved,
        ),
    ]
    .into_iter()
    .filter_map(|(reading, moved)| moved.then_some(reading))
    .collect()
}

/// Fails with the name of every reading that a refused hold moved.
fn judge_refused_hold(ahead: &HoldClaims, behind: &HoldClaims) {
    let moved = moved_claims(ahead, behind);
    assert!(
        moved.is_empty(),
        "the refused hold moved {}: {ahead:?} ahead of it, {behind:?} behind it",
        moved.join(", ")
    );
}

/// A complete placement's shard hold claims two `Shared` lease credits and an
/// index place only behind its check, whose first read is the cutoff that
/// `Storage::close` stores. The credits belong to the fill's owner, and a
/// refused hold builds none. Behind a hold refused `Closed` the credit count,
/// the place words and the shard's `reserved` count read as they did ahead of
/// the close.
#[test]
fn a_complete_placement_refused_closed_takes_no_credit_and_names_no_place() {
    let storage = storage();
    let ahead = refuse_hold_closed(&storage);
    judge_refused_hold(&ahead, &hold_claims(&storage));
}

/// Two credits, a place word that names a pair and one additional-key claim,
/// each written by hand behind the refusal, are what a hold that claims ahead
/// of its check leaves beside its pending pair. Each write moves its own
/// reading and no other, and the judgment names all three. Each write names
/// its word apart from the reading: the lease controls' count, the hold's
/// place words and the shard control's count. A reading that takes another
/// word stays as it was behind that write and fails the check there.
#[test]
#[should_panic(
    expected = "the refused hold moved the credit count, a place word, the shard's reserved count:"
)]
fn negative_control_claims_left_behind_a_refused_hold_fail_by_the_name_of_each_reading() {
    use std::sync::atomic::Ordering::Relaxed;
    let storage = storage();
    let ahead = refuse_hold_closed(&storage);
    storage.leases().reserved.fetch_add(2, Relaxed);
    let credited = hold_claims(&storage);
    assert_eq!(moved_claims(&ahead, &credited), ["the credit count"]);
    let named = Claimed { bucket: 0, pair: 0 };
    with_fill_hold(&storage, |hold| hold.places[0] = named.word());
    let placed = hold_claims(&storage);
    assert_eq!(moved_claims(&credited, &placed), ["a place word"]);
    shard_control(&storage).reserved.fetch_add(1, Relaxed);
    let counted = hold_claims(&storage);
    assert_eq!(
        moved_claims(&placed, &counted),
        ["the shard's reserved count"]
    );
    judge_refused_hold(&ahead, &counted);
}

/// Aborting a placement with extents placed refunds the unplaced charge at
/// once and returns the placed extents, the block and the slot through
/// service, and the attempt's record departs.
#[test]
fn an_aborted_placement_returns_its_extents_and_departs() {
    let extents = 6usize;
    let storage = storage_admitting(64 * 8, extents);
    let payload = payload(extents, 8);
    let body = payload.len() - METADATA;
    let admitted = admit(&storage, METADATA, body);
    let before = storage.pool_report().unwrap().ledger.unwrap();
    let mut placing = begin(&storage, &key(3))
        .unwrap()
        .promise_storage(admitted, Some(METADATA), Some(body), &mut budget())
        .unwrap();
    let steps = placing.place_steps();
    assert!(
        !placing
            .place(&mut WorkBudget::new(steps + steps / 2))
            .unwrap()
    );
    let placed = placing.placed();
    assert!(placed > 0 && (placed as usize) < extents, "{placed} placed");
    let report = storage.pool_report().unwrap();
    assert_eq!(report.ledger.unwrap().slots.filling, 1);
    assert!(report.escrow_units > 0 && report.escrow_units < charge(&storage, METADATA, body));
    placing.abort();
    assert_eq!(storage.pool_report().unwrap().escrow_units, 0);
    for _ in 0..4 {
        service(&storage);
        let _ = storage.service(&mut budget());
    }
    let after = storage.pool_report().unwrap().ledger.unwrap();
    assert_eq!((after.raw, after.slots), (before.raw, before.slots));
    assert!(
        begin(&storage, &key(3)).is_ok(),
        "the key's record departed, so a new attempt begins"
    );
}

#[test]
fn ending_a_placement_returns_an_unplaced_one_at_once_and_a_placed_one_through_service() {
    let extents = 6usize;
    let storage = storage_admitting(64 * 8, extents);
    let payload = payload(extents, 8);
    let body = payload.len() - METADATA;
    let admitted = admit(&storage, METADATA, body);
    let before = storage.pool_report().unwrap().ledger.unwrap();
    let arena = || {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        let free = access.tables().blocks().free_bytes();
        access.release();
        free
    };
    let blocks = arena();
    let promise = |name: u8| {
        begin(&storage, &key(name))
            .unwrap()
            .promise_storage(admitted, Some(METADATA), Some(body), &mut budget())
            .unwrap()
    };
    let unplaced = promise(3);
    let promised = storage.pool_report().unwrap();
    assert_eq!(
        (
            promised.ledger.unwrap().slots.filling,
            promised.escrow_units
        ),
        (1, charge(&storage, METADATA, body))
    );
    assert!(arena() < blocks, "the promise holds a sequence block");
    unplaced.end();
    let ended = storage.pool_report().unwrap();
    let ledger = ended.ledger.unwrap();
    assert_eq!(
        (ledger.raw, ledger.slots, ended.escrow_units, arena()),
        (before.raw, before.slots, 0, blocks),
        "the unplaced placement returned its block and slot in its own hold"
    );
    service(&storage);
    let _ = storage.service(&mut budget());
    let serviced = storage.pool_report().unwrap().ledger.unwrap();
    assert_eq!(
        (serviced.raw, serviced.slots),
        (before.raw, before.slots),
        "service found nothing of it to return"
    );
    assert!(
        begin(&storage, &key(3)).is_ok(),
        "the key's record departed, so a new attempt begins"
    );
    let mut placed = promise(4);
    let steps = placed.place_steps();
    assert!(
        !placed
            .place(&mut WorkBudget::new(steps + steps / 2))
            .unwrap()
    );
    assert!(placed.placed() > 0);
    placed.end();
    let ended = storage.pool_report().unwrap();
    let ledger = ended.ledger.unwrap();
    assert_eq!(ended.escrow_units, 0);
    assert_eq!(
        ledger.slots.filling, 1,
        "the placed extents wait for service"
    );
    assert!(ledger.raw.free < before.raw.free);
    for _ in 0..4 {
        service(&storage);
        let _ = storage.service(&mut budget());
    }
    let serviced = storage.pool_report().unwrap().ledger.unwrap();
    assert_eq!((serviced.raw, serviced.slots), (before.raw, before.slots));
}

/// A reserved bit on an unplaced placement's slot makes `end`'s cancel panic under the pool gate. The record stays
/// occupied and undeparted, so service releases nothing, the key's next attempt is refused, and finalization returns
/// `Poisoned`: the record does not free while its slot's fate is unknown.
#[test]
fn a_panicking_end_of_an_unplaced_placement_keeps_its_record_occupied() {
    use super::attempt_tests::live;
    let extents = 6usize;
    let mut storage = storage_admitting(64 * 8, extents);
    let payload = payload(extents, 8);
    let body = payload.len() - METADATA;
    let admitted = admit(&storage, METADATA, body);
    let placing = begin(&storage, &key(3))
        .unwrap()
        .promise_storage(admitted, Some(METADATA), Some(body), &mut budget())
        .unwrap();
    assert_eq!(placing.placed(), 0);
    let live_pool = storage.live_pool().unwrap();
    let slot = (0..live_pool.records().len())
        .find(|&slot| live_pool.gate_state(slot).0 == super::tables::SlotState::Filling)
        .expect("the promise holds one filling slot");
    live_pool.edit_word(slot, |word| word | super::word::RESERVED);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| placing.end()));
    assert!(outcome.is_err(), "the cancel panics under the pool gate");
    drop(outcome);
    assert!(live_pool.try_lock_quiet().is_err());
    let occupied = live(1);
    assert_eq!(records(&storage)[0], occupied);
    assert_eq!(service(&storage).released, 0);
    assert_eq!(records(&storage)[0], occupied);
    assert_eq!(
        begin(&storage, &key(3)).err(),
        Some(super::BeginError::InProgress)
    );
    assert_eq!(
        storage.finalize(&mut budget()),
        Err(super::FinalizeError::Poisoned)
    );
}

/// A reserved bit planted on every free slot makes the promise's slot take
/// panic under the pool gate: the attempt's record stays occupied, the gate
/// stays poisoned and the fill service releases nothing.
#[test]
fn a_panicking_promise_keeps_the_attempts_record_occupied() {
    let extents = 6usize;
    let storage = storage_admitting(64 * 8, extents);
    let payload = payload(extents, 8);
    let body = payload.len() - METADATA;
    let admitted = admit(&storage, METADATA, body);
    let attempt = begin(&storage, &key(3)).unwrap();
    let occupied = records(&storage);
    let live_pool = storage.live_pool().unwrap();
    for slot in 0..live_pool.records().len() {
        live_pool.edit_word(slot, |word| word | RESERVED_BIT);
    }
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        attempt.promise_storage(admitted, Some(METADATA), Some(body), &mut budget())
    }));
    assert!(outcome.is_err());
    drop(outcome);
    assert!(live_pool.try_lock_quiet().is_err());
    assert_eq!(records(&storage), occupied);
    assert_eq!(service(&storage).released, 0);
    assert_eq!(records(&storage), occupied);
}

/// `Pool::sequence_extent` promises that a lookup outside its contract
/// panics and "the panic poisons the gate". A destructor of a thread that is
/// already unwinding makes that lookup, for a one-extent fill's slot, inside
/// `catch_unwind`: afterwards the gate is poisoned.
#[test]
fn a_sequence_extent_lookup_outside_its_contract_during_unwinding_poisons_the_gate() {
    let storage = storage();
    let live = storage.live_pool().unwrap();
    let fill = reserve(&storage, &key(1), &payload(1, 7));
    struct LooksUpOnDrop<'a>(&'a Storage<TestPlatform>, super::allocation::AllocationId);
    impl Drop for LooksUpOnDrop<'_> {
        fn drop(&mut self) {
            let live = self.0.live_pool().unwrap();
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = live.sequence_extent(self.1, 0);
            }));
            assert!(caught.is_err(), "premise: the lookup panicked");
        }
    }
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _lookup = LooksUpOnDrop(&storage, fill.id());
        panic!("an unrelated panic with a live lookup");
    }));
    assert!(outcome.is_err());
    assert!(
        matches!(live.try_lock_quiet(), Err(super::gate::GateError::Poisoned)),
        "the panic left the gate unpoisoned"
    );
    assert!(live.lock().is_none(), "a waiting hold passed the poison");
    drop(fill);
}

/// A placement whose run reservation panics under the pool gate (a ledger
/// whose free term holds no byte refuses the promised extent through
/// `Ledger`) unwinds through the placement, a local here as in the PREPARE:
/// the attempt's record stays occupied and undeparted, the gate stays
/// poisoned and the fill service releases nothing.
#[test]
fn a_panicking_placement_keeps_the_attempts_record_occupied() {
    let extents = 6usize;
    let storage = storage_admitting(64 * 8, extents);
    let payload = payload(extents, 8);
    let body = payload.len() - METADATA;
    let admitted = admit(&storage, METADATA, body);
    let mut placing = begin(&storage, &key(3))
        .unwrap()
        .promise_storage(admitted, Some(METADATA), Some(body), &mut budget())
        .unwrap();
    let occupied = records(&storage);
    let live_pool = storage.live_pool().unwrap();
    let mut access = live_pool.lock().unwrap();
    access.tables().extents().plant_ledger_free(0);
    access.release();
    let steps = placing.place_steps();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        placing.place(&mut WorkBudget::new(steps + steps / 2))
    }));
    assert!(outcome.is_err(), "premise: the placement panics");
    drop(outcome);
    assert!(live_pool.try_lock_quiet().is_err());
    assert_eq!(records(&storage), occupied);
    assert_eq!(service(&storage).released, 0);
    assert_eq!(records(&storage), occupied);
}

const GRANT: u32 = 131_072;

#[test]
fn a_full_extent_fill_over_a_131_072_grant_writes_131_072_and_126_976_bytes_the_header_segment_last()
 {
    let storage = storage();
    let arena = super::volume_fixture::pools_on(
        TestPlatform::heap(4096),
        (4, GRANT),
        (4, GRANT),
        super::volume_fixture::maintenance_len(),
    );
    let mut dev = Device::granting(&storage, &arena, (GRANT, 8));
    let payload = bytes(EXTENT_PAYLOAD as usize, 0x3131);
    let mut fill = reserve(&storage, &key(0x31), &payload);
    dev.control.set_capture_bound(1 << 16);
    dev.control.clear_capture();
    let mut data: Vec<CommandToken> = Vec::new();
    stream(&mut dev, &mut fill, &payload, |_, _, token| {
        data.push(token)
    });
    let ready = fill.is_ready(&dev.volume);
    let lease = (fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget()))
        .expect("the ready fill publishes");
    let delivered = read_back(&mut dev.volume, &dev.control, &lease);
    let events = dev.control.events();
    let executed = |wanted: &dyn Fn(&CommandToken) -> bool| -> Vec<usize> {
        (events.iter())
            .filter_map(|event| match event {
                Event::Executed { token, len, .. } if wanted(token) => Some(*len),
                _ => None,
            })
            .collect()
    };
    let segments: Vec<usize> = (data.iter())
        .map(|token| executed(&|seen| seen == token))
        .map(|lens| lens.iter().sum())
        .collect();
    let (read, bytes) = (delivered.status, delivered.bytes == payload);
    drop(lease);
    drop(dev);
    assert!(ready, "premise: the fill was ready before its publish");
    assert_eq!(
        segments,
        [126_976, 131_072],
        "the record's 258,048 bytes go as the tail segment, then the header segment"
    );
    assert_eq!(63 * IO_UNIT, 126_976 + 131_072);
    assert_eq!((read, bytes), (ReadStatus::Complete, true));
}

#[test]
fn a_full_extent_fill_cut_between_its_two_commands_over_a_131_072_grant_publishes_nothing() {
    let storage = storage();
    let arena = super::volume_fixture::pools_on(
        TestPlatform::heap(4096),
        (4, GRANT),
        (4, GRANT),
        super::volume_fixture::maintenance_len(),
    );
    let mut dev = Device::granting(&storage, &arena, (GRANT, 8));
    let payload = bytes(EXTENT_PAYLOAD as usize, 0x3232);
    let mut fill = reserve(&storage, &key(0x32), &payload);
    dev.control.set_capture_bound(1 << 16);
    dev.control.clear_capture();
    let mut out = Vec::with_capacity(16);
    let (mut taken, mut submitted) = (0, Vec::new());
    for _ in 0..4096 {
        if taken == payload.len() {
            break;
        }
        let piece = &payload[taken..(taken + BUFFER as usize).min(payload.len())];
        let before = dev.volume.report().writes_submitted;
        match fill.receive(&mut dev.volume, piece, &mut ample_io()) {
            Ok(n) => taken += n,
            Err(ReceiveError::TableFull | ReceiveError::PoolExhausted) => {}
            Err(error) => panic!("receive refused {error:?}"),
        }
        let new = (dev.volume.report().writes_submitted - before) as usize;
        let tokens = writes(&dev);
        for token in &tokens[tokens.len() - new..] {
            if submitted.len() == 1 {
                dev.control.hold(*token);
            }
            submitted.push(*token);
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    for _ in 0..8 {
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    let events = dev.control.events();
    let moved = |wanted: CommandToken| -> usize {
        (events.iter())
            .filter_map(|event| match event {
                Event::Executed { token, len, .. } if *token == wanted => Some(*len),
                _ => None,
            })
            .sum()
    };
    let [tail, header] = submitted[..] else {
        panic!("premise: the fill submitted two commands: {submitted:?}");
    };
    let executed = (moved(tail), moved(header));
    let ready = fill.is_ready(&dev.volume);
    let published = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .map(|_| ());
    let media = dev.control.shared_media();
    let _cut = dev.control.cut(0x32);
    std::mem::forget(dev);
    let reopened = storage_with(1);
    let buffers = arena_with(4, 4);
    let again = Device::over(&reopened, &buffers, media);
    let mut reader = reopened.register().unwrap();
    let found = lookup(&mut reader, &key(0x32), RETRIES).map(|_| ());
    drop(reader);
    drop(again);
    assert_eq!(
        executed,
        (126_976, 0),
        "the tail segment landed and the header segment did not"
    );
    assert!(!ready, "a fill short of its header segment is not ready");
    assert_eq!(published, Err(FillPublishError::Incomplete));
    assert_eq!(found, Err(super::lookup::LookupError::Missing));
}

const JOIN: u32 = 262_144;

fn joining_arena() -> super::BufferArena<TestPlatform> {
    super::volume_fixture::pools_on(
        TestPlatform::heap(PAGE),
        (72, JOIN),
        (12, JOIN),
        super::volume_fixture::maintenance_len(),
    )
}

#[test]
fn an_object_in_pieces_as_long_as_its_last_extent_of_which_one_spans_two_extents_reads_back() {
    for last in [500, 1_000, 3_000, 3_900] {
        let storage = storage_filling(2, |volume| volume.write_join = JOIN);
        let buffers = joining_arena();
        let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
        let payload = bytes(EXTENT_PAYLOAD as usize + last, 0x6B);
        let mut fill = reserve(&storage, &key(1), &payload);
        for piece in payload.chunks(last) {
            let taken = fill.receive(&mut dev.volume, piece, &mut ample_io());
            assert_eq!(taken, Ok(piece.len()), "pieces of {last} bytes");
        }
        dev.volume.flush_writes();
        settle(&mut dev.volume, &dev.control);
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        let read = dev.read(&lease);
        let differs = read
            .iter()
            .zip(&payload)
            .position(|(read, sent)| read != sent);
        assert_eq!((read.len(), differs), (payload.len(), None), "{last}");
    }
}

#[test]
fn on_a_volume_that_joins_pages_an_object_whose_last_page_follows_an_open_run_reads_back() {
    let _nvme = super::failed_read_leaves_tests::held(crate::bind::DeviceKind::Nvme);
    let storage = storage_filling(4, |volume| {
        (volume.write_join, volume.best_fit, volume.pages_out) = (JOIN, true, 3);
        volume.slot_count = 16;
        volume.alloc_search_words = crate::storage::work_bound(768, 16, 64);
    });
    let buffers = joining_arena();
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
    let page = bytes(900, 0x11);
    let [mut ahead, hole, _behind] = [1, 2, 3].map(|n| reserve(&storage, &key(n), &page));
    let start = |slot: usize| storage.pool().records()[slot].locator().start_unit();
    let place = start(hole.id().slot_index());
    assert_eq!(place, start(ahead.id().slot_index()) + 1, "premise");
    hole.abort();
    let payload = bytes(EXTENT_PAYLOAD as usize + 1_000, 0x22);
    let mut long = reserve(&storage, &key(4), &payload);
    let last = storage.pool().sequence_extent(long.id(), 1).unwrap();
    assert_eq!((last.start_unit(), last.len_units()), (place, 1), "premise");
    let taken = ahead.receive(&mut dev.volume, &page, &mut ample_io());
    assert_eq!((taken, dev.volume.waiting_runs()), (Ok(900), 1), "premise");
    let (first, last) = payload.split_at(EXTENT_PAYLOAD as usize);
    for piece in [first, last] {
        let taken = long.receive(&mut dev.volume, piece, &mut ample_io());
        assert_eq!(taken, Ok(piece.len()));
    }
    dev.volume.flush_writes();
    settle(&mut dev.volume, &dev.control);
    let lease = long
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert!(dev.read(&lease) == payload);
}

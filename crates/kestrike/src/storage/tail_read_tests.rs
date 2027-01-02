use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;

use super::allocation::AllocationId;
use super::attempt_tests::{invalidate, service};
use super::device::sim::{Captured, Fault, SimControl};
use super::device::{CommandToken, DeviceStatus, IO_UNIT, Operation, PoolKind};
use super::extent::ExtentLocator;
use super::failed_read_leaves_tests::{UNRECOVERED, held, run};
use super::failed_writes::ReadFault;
use super::hit_tests::{drain, last_read, published};
use super::kept::KeptBytes;

const PLACE_WORDS: usize = KeptBytes::of(128).words();
use super::lease::ExtentLease;
use super::lookup::LookupError;
use super::lookup_tests::lookup;
use super::maintain::Maintained;
use super::maintain_tests::{generous, watermarks};
use super::owner::Storage;
use super::publish_tests::key;
use super::record::compact_header_tests::laid_as;
use super::record::{
    Crc32c, ExtentPosition, HeaderMismatch, RecordConfig, RecordIdentity, encode_header,
};
use super::tail_page::{TailPlace, page_identity, settle_tail_unit};
use super::test_platform::TestPlatform;
use super::volume_fixture::{
    BUFFER, DEPTH, Delivered, Device, arena, arena_sized, arena_with, device_byte, drive, place,
    read_back, settle, step,
};
use super::writable_tests::{bytes, wide_config, wide_from};
use super::{EngineBudget, ReadEvent, ReadOp, ReadRefusal, ReadStatus, StorageConfig};
use crate::bind::DeviceKind;

const UNIT: usize = IO_UNIT;
const CHUNK: u32 = 8192;
const KINDS: [DeviceKind; 3] = [DeviceKind::Nvme, DeviceKind::Ebs, DeviceKind::Hdd];

fn sharing(kept: usize) -> StorageConfig {
    let mut config = wide_config(8, 128);
    config.volume.kept_tails = kept;
    config.volume.shared_tails = true;
    config.volume.read_ops = 4;
    config.volume.read_commands = 4;
    config.volume.maintenance = Some(watermarks(64, 1));
    config
}

fn storage_sharing(kept: usize) -> Storage<TestPlatform> {
    wide_from(2, &sharing(kept))
}

struct Member<'s> {
    lease: ExtentLease<'s, TestPlatform>,
    payload: Vec<u8>,
    tail: Vec<u8>,
}

impl Member<'_> {
    fn id(&self) -> AllocationId {
        self.lease.id()
    }

    fn row(&self) -> (u64, &[u8]) {
        (self.id().record_tag(), &self.tail)
    }
}

fn member<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    n: u8,
    payload: Vec<u8>,
) -> Member<'s> {
    let units = (payload.len() + 88) / UNIT;
    let whole = bytes(units * UNIT - 200, 90 + u64::from(n));
    let lease = published(storage, dev, &key(n), 0, &whole);
    service(storage);
    let identity = RecordIdentity {
        key: key(n),
        allocation: lease.id().record_tag(),
        session: dev.volume.session(),
        version: 0,
    };
    let (record, header) = laid_as(&identity, 0, &payload, CHUNK);
    let end = header + payload.len();
    assert!((1..=128).contains(&(end - units * UNIT)), "premise: {end}");
    let locator = locator(storage, lease.id());
    assert_eq!(locator.len_units() as usize, units, "premise");
    place(storage, &dev.control, locator, &record[..units * UNIT]);
    let tail = record[units * UNIT..end].to_vec();
    Member {
        lease,
        payload,
        tail,
    }
}

fn locator(storage: &Storage<TestPlatform>, id: AllocationId) -> ExtentLocator {
    storage.live_pool().unwrap().records()[id.slot_index()].locator()
}

pub(super) fn page_of(place: TailPlace, session: u64, rows: &[(u64, &[u8])]) -> Vec<u8> {
    let mut payload = (rows.len() as u16).to_le_bytes().to_vec();
    for (word, tail) in rows {
        payload.extend_from_slice(&word.to_le_bytes());
        payload.extend_from_slice(&(tail.len() as u16).to_le_bytes());
        payload.extend_from_slice(tail);
    }
    let config = RecordConfig {
        chunk_len: UNIT as u32,
    };
    let layout = config.validate().unwrap().layout(0, payload.len() as u32);
    let mut page = vec![0; UNIT];
    page[layout.header_bytes()..][..payload.len()].copy_from_slice(&payload);
    let identity = page_identity(place, session);
    let first = ExtentPosition::FIRST;
    encode_header(Crc32c::detect(), &layout, &identity, first, &mut page).unwrap();
    page
}

struct Page(TailPlace);

fn paged(storage: &Storage<TestPlatform>, dev: &Device<'_, '_>, members: &[&Member<'_>]) -> Page {
    let rows: Vec<_> = members.iter().map(|member| member.row()).collect();
    let mut budget = super::publish_tests::budget();
    let opened = storage.open_tail_unit(rows.len() as u8, &mut None, &mut budget);
    let page = Page(opened.expect("a free unit for the page"));
    page.write(storage, dev, &page_of(page.0, dev.volume.session(), &rows));
    let pool = storage.live_pool().unwrap();
    for member in members {
        pool.tail_places().join(member.id(), page.0);
    }
    let mut access = pool.lock().unwrap();
    settle_tail_unit(&mut access.tables(), pool, page.0, 0, false);
    access.release();
    page
}

impl Page {
    fn range(&self) -> ExtentLocator {
        ExtentLocator::new(self.0.unit(), 1).unwrap()
    }

    fn write(&self, storage: &Storage<TestPlatform>, dev: &Device<'_, '_>, bytes: &[u8]) {
        place(storage, &dev.control, self.range(), bytes);
    }

    fn at(&self, storage: &Storage<TestPlatform>) -> usize {
        device_byte(storage, self.range())
    }
}

fn at(storage: &Storage<TestPlatform>, member: &Member<'_>) -> usize {
    device_byte(storage, locator(storage, member.id()))
}

fn reads_from(control: &SimControl, from: usize) -> Vec<(usize, usize)> {
    spans_of(control, Operation::Read)[from..].to_vec()
}

fn spans_of(control: &SimControl, of: Operation) -> Vec<(usize, usize)> {
    let capture = control.capture();
    assert!(!capture.overflow);
    let spans = capture.events.iter().filter_map(|event| match event {
        Captured::Submitted {
            operation, device, ..
        } if *operation == of => Some((device.start() as usize, device.byte_len() as usize)),
        _ => None,
    });
    spans.collect()
}

fn hit<'s>(dev: &mut Device<'s, '_>, member: &Member<'s>) -> (Delivered, Vec<(usize, usize)>) {
    let from = spans_of(&dev.control, Operation::Read).len();
    let delivered = read_back(&mut dev.volume, &dev.control, &member.lease);
    settle(&mut dev.volume, &dev.control);
    (delivered, reads_from(&dev.control, from))
}

fn maintain(storage: &Storage<TestPlatform>) -> usize {
    match storage.maintain(&mut generous()) {
        Ok(Maintained::Open(report)) => report.evicted,
        other => panic!("expected an open report, got {other:?}"),
    }
}

fn missing(storage: &Storage<TestPlatform>, n: u8) -> bool {
    let mut reader = storage.register().unwrap();
    matches!(lookup(&mut reader, &key(n), 3), Err(LookupError::Missing))
}

#[test]
fn a_row_of_another_allocation_ends_the_read_with_no_byte_and_its_second_read_removes_that_member_alone()
 {
    for kind in KINDS {
        let storage = storage_sharing(8);
        let buffers = arena();
        let _kind = held(kind);
        let mut dev = Device::new(&storage, &buffers);
        let first = member(&storage, &mut dev, 1, bytes(4_096, 1));
        let other = member(&storage, &mut dev, 2, bytes(4_096, 2));
        let page = paged(&storage, &dev, &[&first, &other]);
        let (word, tail) = first.row();
        let rows = [(word + 1, tail), other.row()];
        let session = dev.volume.session();
        page.write(&storage, &dev, &page_of(page.0, session, &rows));
        let (delivered, reads) = hit(&mut dev, &first);
        assert_eq!(
            (delivered.status, delivered.bytes.len()),
            (ReadStatus::ChunkMismatch { index: 0 }, 0),
            "{kind}"
        );
        let (extent, shared) = (at(&storage, &first), page.at(&storage));
        assert_eq!(
            reads,
            [(extent, UNIT), (shared, UNIT), (shared, UNIT)],
            "{kind}: the record's unit, the page, and the page once more"
        );
        let pool = storage.live_pool().unwrap();
        assert_eq!(pool.kept().len(first.id()), None, "{kind}: nothing is kept");
        let range = page.range();
        assert!(
            pool.failed_writes.take_read(range).is_some(),
            "{kind}: the page's unit is recorded"
        );
        drop(first);
        assert_eq!(maintain(&storage), 1, "{kind}");
        assert_eq!(
            (missing(&storage, 1), missing(&storage, 2)),
            (true, false),
            "{kind}"
        );
        let (delivered, _) = hit(&mut dev, &other);
        assert_eq!(delivered.status, ReadStatus::Complete, "{kind}");
        assert!(delivered.bytes == other.payload, "{kind}");
    }
}

#[test]
fn a_member_s_first_hit_sends_its_units_and_its_page_at_once_and_its_second_hit_its_units_alone() {
    for (kind, len) in KINDS.into_iter().flat_map(|kind| {
        [4_096usize, 4_009, 4_136, 8_192, 12_288]
            .into_iter()
            .map(move |len| (kind, len))
    }) {
        let storage = storage_sharing(8);
        let buffers = arena();
        let _kind = held(kind);
        let mut dev = Device::new(&storage, &buffers);
        let member = member(&storage, &mut dev, 1, bytes(len, len as u64));
        let page = paged(&storage, &dev, &[&member]);
        let (extent, shared) = (at(&storage, &member), page.at(&storage));
        let whole = locator(&storage, member.id()).len_units() as usize * UNIT;
        assert_eq!(shared, extent + whole, "premise: the page adjoins");
        let from = spans_of(&dev.control, Operation::Read).len();
        let op = dev.volume.read(member.lease.duplicate(), u64::MAX).unwrap();
        assert_eq!(
            reads_from(&dev.control, from),
            [(extent, whole), (shared, UNIT)],
            "{kind} {len}: both commands leave in the read's own call"
        );
        let first = drive(&mut dev.volume, &dev.control, op);
        assert_eq!(first.status, ReadStatus::Complete, "{kind} {len}");
        assert!(first.bytes == member.payload, "{kind} {len}");
        let (second, spans) = hit(&mut dev, &member);
        assert_eq!(second.status, ReadStatus::Complete, "{kind} {len}");
        assert!(second.bytes == member.payload, "{kind} {len}");
        assert_eq!(spans, [(extent, whole)], "{kind} {len}: one command");
        let report = dev.volume.report();
        assert_eq!(
            (report.pages_read, report.reads_kept, report.kept_refused),
            (1, 1, 0),
            "{kind} {len}"
        );
        assert_eq!(report.reads_ahead, 0, "{kind} {len}");
        let filler = bytes(UNIT - 116, 7);
        let plain = published(&storage, &mut dev, &key(3), 0, &filler);
        let from = spans_of(&dev.control, Operation::Read).len();
        assert!(dev.read(&plain) == filler, "{kind} {len}");
        assert_eq!(
            reads_from(&dev.control, from).len(),
            1,
            "{kind} {len}: a record that fills its units has no page"
        );
    }
}

#[test]
fn a_member_invalidated_ahead_of_its_page_s_end_answers_its_own_bytes() {
    let storage = storage_sharing(8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let member = member(&storage, &mut dev, 1, bytes(4_096, 1));
    let _page = paged(&storage, &dev, &[&member]);
    let id = member.id();
    let op = dev.volume.read(member.lease.duplicate(), u64::MAX).unwrap();
    let page = last_read(&dev.control);
    dev.control.hold(page);
    let mut out = Vec::with_capacity(8);
    for _ in 0..4 {
        step(&mut dev.volume, &dev.control, &mut out);
        assert!(out.is_empty(), "no byte is answered ahead of the page");
    }
    let payload = member.payload;
    drop(member.lease);
    invalidate(&storage, &key(1)).unwrap();
    drain(&storage);
    assert_eq!(
        locator(&storage, id).len_units(),
        1,
        "the read's right keeps the extent and its page's hold"
    );
    dev.control.release(page);
    let delivered = drive(&mut dev.volume, &dev.control, op);
    assert_eq!(delivered.status, ReadStatus::Complete);
    assert!(delivered.bytes == payload);
    assert!(missing(&storage, 1));
}

#[test]
fn a_header_of_version_4_on_a_record_with_no_page_is_refused_by_its_version_and_removes_that_record()
 {
    const WORD: u32 = 4 | (CHUNK / UNIT as u32) << 16;
    for (kind, shares, len) in KINDS.into_iter().flat_map(|kind| {
        [
            (kind, true, 3_990),
            (kind, true, 4_096),
            (kind, false, 3_990),
        ]
    }) {
        let mut config = sharing(8);
        config.volume.shared_tails = shares;
        let storage = wide_from(2, &config);
        let buffers = arena();
        let _kind = held(kind);
        let mut dev = Device::new(&storage, &buffers);
        let lease = published(&storage, &mut dev, &key(1), 0, &bytes(3_000, 1));
        let other = bytes(3_000, 2);
        let beside = published(&storage, &mut dev, &key(2), 0, &other);
        service(&storage);
        let identity = RecordIdentity {
            key: key(1),
            allocation: lease.id().record_tag(),
            session: dev.volume.session(),
            version: 0,
        };
        let (record, _) = laid_as(&identity, 0, &bytes(len, 3), CHUNK);
        let own = locator(&storage, lease.id());
        place(&storage, &dev.control, own, &record[..UNIT]);
        let from = spans_of(&dev.control, Operation::Read).len();
        let delivered = read_back(&mut dev.volume, &dev.control, &lease);
        settle(&mut dev.volume, &dev.control);
        let case = format!("{kind}, tables {shares}, {len} bytes");
        let refused = ReadStatus::HeaderMismatch(HeaderMismatch::Version { found: WORD });
        assert_eq!(
            (delivered.status, delivered.bytes.len()),
            (refused, 0),
            "{case}"
        );
        let reads = reads_from(&dev.control, from);
        let starts: Vec<_> = reads.iter().map(|read| read.0).collect();
        assert_eq!(starts, [device_byte(&storage, own); 2], "{case}");
        drop(lease);
        assert_eq!(maintain(&storage), 1, "{case}");
        assert_eq!(
            (missing(&storage, 1), dev.read(&beside) == other),
            (true, true),
            "{case}"
        );
    }
}

#[test]
fn a_page_of_another_session_unit_or_allocation_never_answers_for_a_member() {
    for wrong in 0..5 {
        let storage = storage_sharing(8);
        let buffers = arena();
        let mut dev = Device::new(&storage, &buffers);
        let member = member(&storage, &mut dev, 1, bytes(4_096, 1));
        let page = paged(&storage, &dev, &[&member]);
        let (word, tail) = member.row();
        let session = dev.volume.session();
        let slot = 1 << 32;
        let stale = match wrong {
            0 => page_of(page.0, session - 2, &[(word, tail)]),
            1 => page_of(page.0, session + 2, &[(word, tail)]),
            2 => page_of(
                TailPlace::new(page.0.unit() + 1).unwrap(),
                session,
                &[(word, tail)],
            ),
            3 => page_of(page.0, session, &[(word - 1, tail), (word + slot, tail)]),
            _ => page_of(page.0, session, &[(word, &tail[1..])]),
        };
        page.write(&storage, &dev, &stale);
        let (delivered, _) = hit(&mut dev, &member);
        assert_eq!(
            (delivered.status, delivered.bytes.len()),
            (ReadStatus::ChunkMismatch { index: 0 }, 0),
            "{wrong}"
        );
        let kept = storage.live_pool().unwrap().kept();
        assert_eq!(kept.len(member.id()), None, "{wrong}");
    }
}

/// A slot whose word says that its record ends apart and names no page leaves the record's last bytes without a range,
/// so the lens names none of the record and a recorder that asks it stops. Once the word names the page, the lens names
/// the slot's own units and the page's unit.
#[test]
fn a_record_that_ends_apart_has_no_device_ranges_until_its_slot_names_the_page() {
    let storage = storage_sharing(8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let member = member(&storage, &mut dev, 1, bytes(4_096, 1));
    let unit = |at: usize| at as u64..(at + UNIT) as u64;
    let own = unit(at(&storage, &member));
    let recorded = || {
        let evidence = || super::lenses::with_extent(&storage, &key(1), Vec::new()).extent;
        catch_unwind(AssertUnwindSafe(evidence)).ok()
    };
    assert_eq!(
        recorded(),
        Some(vec![own.clone()]),
        "premise: a record of one unit in the slot's own extent"
    );
    let places = storage.live_pool().unwrap().tail_places();
    places.begin(member.id().slot_index());
    assert_eq!((storage.record_extent(&key(1)), recorded()), (None, None));
    let page = paged(&storage, &dev, &[&member]);
    assert_eq!(recorded(), Some(vec![own, unit(page.at(&storage))]));
}

#[test]
fn a_member_in_a_slot_past_the_kept_places_sends_two_commands_at_every_hit() {
    let storage = storage_sharing(4);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let members: Vec<_> = (1..=6)
        .map(|n| member(&storage, &mut dev, n, bytes(4_096, u64::from(n))))
        .collect();
    let _page = paged(&storage, &dev, &members.iter().collect::<Vec<_>>());
    let mut placed = 0;
    for hits in 1..=3 {
        for (n, member) in members.iter().enumerate() {
            let place = member.id().slot_index() < 4;
            placed += usize::from(place && hits == 1);
            let (delivered, spans) = hit(&mut dev, member);
            assert_eq!(delivered.status, ReadStatus::Complete, "{n} {hits}");
            assert!(delivered.bytes == member.payload, "{n} {hits}");
            let expected = if place && hits > 1 { 1 } else { 2 };
            assert_eq!(spans.len(), expected, "{n} {hits}");
        }
    }
    assert!(
        (2..=4).contains(&placed),
        "premise: {placed} of six have a place"
    );
    let report = dev.volume.report();
    assert_eq!(
        (report.pages_read, report.reads_kept),
        (6 * 3 - 2 * placed as u64, 2 * placed as u64)
    );
}

fn torn(page: &[u8]) -> Vec<u8> {
    let mut torn = page.to_vec();
    torn[150..].fill(0);
    torn
}

#[test]
fn a_failed_page_takes_the_member_s_one_second_read_and_removes_it_where_the_page_fails_again() {
    const ABORTED: DeviceStatus = DeviceStatus::Nvme(0x07 << 1);
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Wrong {
        Torn,
        Short(usize),
        Unread(usize),
        Path,
    }
    use Wrong::{Path, Short, Torn, Unread};
    let one_copy = |kind| kind != DeviceKind::Ebs;
    for (kind, wrong) in KINDS.into_iter().flat_map(|kind| {
        [Torn, Short(1), Short(2), Unread(1), Unread(2), Path]
            .into_iter()
            .map(move |wrong| (kind, wrong))
    }) {
        let storage = storage_sharing(8);
        let buffers = arena();
        let _kind = held(kind);
        let mut dev = Device::new(&storage, &buffers);
        let member = member(&storage, &mut dev, 1, bytes(4_096, 1));
        let page = paged(&storage, &dev, &[&member]);
        let good = page_of(page.0, dev.volume.session(), &[member.row()]);
        if wrong == Torn {
            page.write(&storage, &dev, &torn(&good));
        }
        let from = spans_of(&dev.control, Operation::Read).len();
        let lease = member.lease.duplicate();
        dev.volume.read(lease, u64::MAX).unwrap();
        let ends = run(&mut dev, from, |at| match wrong {
            Short(times) if (1..=times).contains(&at) => Some(Fault::Short { units: 0 }),
            Unread(times) if (1..=times).contains(&at) => Some(Fault::Status(UNRECOVERED)),
            Path if at >= 1 => Some(Fault::Status(ABORTED)),
            _ => None,
        });
        let status = match wrong {
            Torn => ReadStatus::ChunkMismatch { index: 0 },
            Short(_) => ReadStatus::Short,
            Unread(_) | Path => ReadStatus::DeviceError,
        };
        assert_eq!(ends, [status], "{kind} {wrong:?}");
        let (extent, shared) = (at(&storage, &member), page.at(&storage));
        let second = wrong == Torn || (one_copy(kind) && wrong != Path);
        let mut spans = vec![(extent, UNIT), (shared, UNIT)];
        spans.extend(second.then_some((shared, UNIT)));
        assert_eq!(reads_from(&dev.control, from), spans, "{kind} {wrong:?}");
        let pool = storage.live_pool().unwrap();
        assert_eq!(pool.kept().len(member.id()), None, "{kind} {wrong:?}");
        let fault = match wrong {
            Torn => Some(ReadFault::Check),
            Unread(2) if one_copy(kind) => Some(ReadFault::Place),
            _ => None,
        };
        let own = locator(&storage, member.id());
        assert_eq!(
            pool.failed_writes.take_read(own),
            None,
            "{kind} {wrong:?}: the member's extent is not recorded"
        );
        let range = page.range();
        assert_eq!(
            pool.failed_writes.take_read(range),
            fault,
            "{kind} {wrong:?}: the page's unit"
        );
        drop(member);
        maintain(&storage);
        assert_eq!(missing(&storage, 1), fault.is_some(), "{kind} {wrong:?}");
    }
}

#[test]
fn a_flipped_kept_byte_or_kept_length_reads_the_units_and_the_page_again_and_keeps_the_member() {
    for (word, bit) in [(3, 9), (0, 32), (0, 33)] {
        let storage = storage_sharing(8);
        let buffers = arena();
        let mut dev = Device::new(&storage, &buffers);
        let member = member(&storage, &mut dev, 1, bytes(4_096, 1));
        let page = paged(&storage, &dev, &[&member]);
        let (first, _) = hit(&mut dev, &member);
        assert_eq!(first.status, ReadStatus::Complete, "premise");
        let kept = storage.live_pool().unwrap().kept();
        kept.0[member.id().slot_index() * PLACE_WORDS + word]
            .fetch_xor(1 << bit, Ordering::Relaxed);
        assert!(kept.len(member.id()).is_some(), "premise: a valid tag");
        let (extent, shared) = (at(&storage, &member), page.at(&storage));
        let pair = [(extent, UNIT), (shared, UNIT)];
        let (second, spans) = hit(&mut dev, &member);
        assert_eq!(second.status, ReadStatus::Complete, "{word} {bit}");
        assert!(second.bytes == member.payload, "{word} {bit}");
        assert_eq!(spans, [pair[0], pair[0], pair[1]], "{word} {bit}");
        let (third, spans) = hit(&mut dev, &member);
        assert!(third.bytes == member.payload, "{word} {bit}");
        assert_eq!(spans, pair, "{word} {bit}: a refused place keeps nothing");
        let report = dev.volume.report();
        assert_eq!(
            (
                report.kept_refused,
                report.chunk_mismatch,
                report.header_mismatch
            ),
            (1, 0, 0),
            "{word} {bit}"
        );
        maintain(&storage);
        assert!(!missing(&storage, 1), "{word} {bit}: the member stays");
    }
}

#[test]
fn a_changed_byte_of_a_member_s_own_unit_takes_the_second_read_of_its_extent_and_not_of_its_page() {
    let storage = storage_sharing(8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let member = member(&storage, &mut dev, 1, bytes(4_096, 1));
    let page = paged(&storage, &dev, &[&member]);
    let own = locator(&storage, member.id());
    let mut unit = super::volume_fixture::extent(&storage, &dev.control, own);
    unit[2_000] ^= 1;
    place(&storage, &dev.control, own, &unit);
    let (delivered, spans) = hit(&mut dev, &member);
    assert_eq!(
        (delivered.status, delivered.bytes.len()),
        (ReadStatus::ChunkMismatch { index: 0 }, 0)
    );
    let (extent, shared) = (at(&storage, &member), page.at(&storage));
    assert_eq!(spans, [(extent, UNIT), (shared, UNIT), (extent, UNIT)]);
    let pool = storage.live_pool().unwrap();
    let range = page.range();
    assert_eq!(pool.failed_writes.take_read(range), None);
    assert_eq!(
        pool.failed_writes.take_read(own),
        Some(ReadFault::Check),
        "the member's own unit is recorded"
    );
}

fn answers<'s>(dev: &mut Device<'s, '_>, ops: &[ReadOp], ticks: usize) -> Vec<(ReadOp, Vec<u8>)> {
    let mut out = Vec::with_capacity(16);
    let mut read: Vec<_> = ops.iter().map(|op| (*op, Vec::new())).collect();
    let mut done = 0;
    for _ in 0..ticks {
        step(&mut dev.volume, &dev.control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { op, chunk, .. } => {
                    let entry = read.iter_mut().find(|(of, _)| *of == op).unwrap();
                    entry.1.extend_from_slice(chunk.bytes());
                }
                ReadEvent::Done { status, .. } => {
                    assert_eq!(status, ReadStatus::Complete);
                    done += 1;
                }
            }
        }
        if done == ops.len() {
            return read;
        }
    }
    panic!("{done} of {} reads ended", ops.len());
}

#[test]
fn a_first_hit_that_finds_one_buffer_of_two_holds_none_and_a_burst_of_first_hits_ends() {
    let storage = storage_sharing(0);
    let buffers = arena_with(5, 4);
    let mut dev = Device::new(&storage, &buffers);
    let members: Vec<_> = (1..=4)
        .map(|n| member(&storage, &mut dev, n, bytes(4_096, u64::from(n))))
        .collect();
    let _page = paged(&storage, &dev, &members.iter().collect::<Vec<_>>());
    let other = bytes(3_000, 9);
    let plain = published(&storage, &mut dev, &key(6), 0, &other);
    let pools = buffers.pools();
    let mut taken: Vec<_> = (0..4)
        .map(|_| pools.acquire_unclaimed(PoolKind::ReadResponse).unwrap())
        .collect();
    let from = spans_of(&dev.control, Operation::Read).len();
    let lease = members[0].lease.duplicate();
    let op = dev.volume.read(lease, u64::MAX).unwrap();
    let mut out = Vec::with_capacity(8);
    for _ in 0..4 {
        step(&mut dev.volume, &dev.control, &mut out);
        assert!(out.is_empty());
        assert_eq!(
            buffers.report(PoolKind::ReadResponse).free,
            1,
            "the read that waits for two buffers holds none"
        );
        assert_eq!(reads_from(&dev.control, from), []);
    }
    assert!(
        dev.read(&plain) == other,
        "the free buffer serves another read"
    );
    drop(taken.pop());
    let read = answers(&mut dev, &[op], 8);
    assert!(read[0].1 == members[0].payload);
    drop(taken);
    let ops: Vec<_> = members
        .iter()
        .map(|member| dev.volume.read(member.lease.duplicate(), u64::MAX).unwrap())
        .collect();
    for ((_, bytes), member) in answers(&mut dev, &ops, 32).iter().zip(&members) {
        assert!(*bytes == member.payload);
    }
    settle(&mut dev.volume, &dev.control);
    assert_eq!(free(&buffers), 5);
}

struct Owed<'s> {
    member: Member<'s>,
    spans: [(usize, usize); 2],
    held: Vec<CommandToken>,
    own: CommandToken,
    op: ReadOp,
    from: usize,
}

fn storage_of_three_reads() -> Storage<TestPlatform> {
    let mut config = sharing(8);
    config.volume.read_commands = 3;
    wide_from(2, &config)
}

fn owed<'s>(storage: &'s Storage<TestPlatform>, dev: &mut Device<'s, '_>, by: u64) -> Owed<'s> {
    let member = member(storage, dev, 1, bytes(4_096, 1));
    let page = paged(storage, dev, &[&member]);
    let plain = published(storage, dev, &key(3), 0, &bytes(3_000, 3));
    let mut held = Vec::new();
    for _ in 0..2 {
        dev.volume.read(plain.duplicate(), u64::MAX).unwrap();
        held.push(last_read(&dev.control));
        dev.control.hold(held[held.len() - 1]);
    }
    let from = spans_of(&dev.control, Operation::Read).len();
    let op = dev.volume.read(member.lease.duplicate(), by).unwrap();
    let own = last_read(&dev.control);
    let spans = [(at(storage, &member), UNIT), (page.at(storage), UNIT)];
    assert_eq!(
        reads_from(&dev.control, from),
        spans[..1],
        "the units take the share's last slot"
    );
    Owed {
        member,
        spans,
        held,
        own,
        op,
        from,
    }
}

fn free(buffers: &super::BufferArena<TestPlatform>) -> u32 {
    buffers.report(PoolKind::ReadResponse).free
}

#[test]
fn a_page_whose_command_finds_the_share_or_the_queue_full_keeps_its_buffer_and_leaves_later() {
    use super::device::{RefusalReason, SubmitRefusal};
    let storage = storage_of_three_reads();
    let buffers = arena_with(5, 4);
    let mut dev = Device::new(&storage, &buffers);
    let owed = owed(&storage, &mut dev, u64::MAX);
    assert_eq!(free(&buffers), 1, "the page's buffer stays with the read");
    dev.control.refuse_next(SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    });
    let mut out = Vec::with_capacity(8);
    step(&mut dev.volume, &dev.control, &mut out);
    assert!(out.is_empty());
    assert_eq!(
        reads_from(&dev.control, owed.from),
        owed.spans[..1],
        "the queue refuses the page's command"
    );
    assert_eq!(free(&buffers), 1);
    let read = answers(&mut dev, &[owed.op], 8);
    assert!(read[0].1 == owed.member.payload);
    assert_eq!(reads_from(&dev.control, owed.from), owed.spans);
    for token in owed.held {
        dev.control.release(token);
    }
    settle(&mut dev.volume, &dev.control);
    assert_eq!(free(&buffers), 5);
}

#[test]
fn a_read_that_ends_while_its_page_waits_or_is_out_gives_both_buffers_back() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum End {
        Close,
        Cancel,
        Deadline,
    }
    for (end, asked) in [End::Close, End::Cancel, End::Deadline]
        .into_iter()
        .flat_map(|end| [(end, false), (end, true)])
    {
        let storage = storage_of_three_reads();
        let buffers = arena_with(5, 4);
        let mut dev = Device::new(&storage, &buffers);
        let mut owed = owed(&storage, &mut dev, 5);
        let mut out = Vec::with_capacity(8);
        if asked {
            step(&mut dev.volume, &dev.control, &mut out);
            assert_eq!(reads_from(&dev.control, owed.from), owed.spans, "{end:?}");
            owed.held.push(last_read(&dev.control));
        } else {
            owed.held.push(owed.own);
        }
        assert!(out.is_empty(), "{end:?} {asked}");
        dev.control.hold(owed.held[2]);
        let status = match end {
            End::Close => {
                let _ = dev.volume.close();
                match asked {
                    true => ReadStatus::Complete,
                    false => ReadStatus::Quiesced,
                }
            }
            End::Cancel => {
                dev.volume.cancel_read(owed.op).unwrap();
                ReadStatus::Cancelled
            }
            End::Deadline => ReadStatus::TimedOut,
        };
        let now = if end == End::Deadline { 5 } else { 0 };
        let mut ends = Vec::new();
        for round in 0..16 {
            dev.volume.poll_storage(now, &mut out);
            ends.extend(out.drain(..).filter_map(|event| match event {
                ReadEvent::Done { op, status, .. } if op == owed.op => Some(status),
                ReadEvent::Done { .. } => None,
                ReadEvent::Chunk { op, chunk, .. } => {
                    let own = op == owed.op;
                    assert!(!own || status == ReadStatus::Complete, "{end:?} {asked}");
                    assert!(!own || chunk.bytes() == owed.member.payload);
                    None
                }
            }));
            if round == 4 {
                let expected: &[_] = if end == End::Close { &[] } else { &[status] };
                assert_eq!(ends, expected, "{end:?} {asked}: ahead of the terminal");
                if !asked && end != End::Close {
                    assert_eq!(free(&buffers), 2, "{end:?}: the page's buffer is back");
                }
                for token in owed.held.drain(..) {
                    dev.control.release(token);
                }
            }
            dev.control.tick(64);
        }
        assert_eq!(ends, [status], "{end:?} {asked}");
        assert!(dev.volume.read_drained(owed.op), "{end:?} {asked}");
        assert_eq!(free(&buffers), 5, "{end:?} {asked}");
        let sent = reads_from(&dev.control, owed.from);
        assert_eq!(sent.len(), 1 + usize::from(asked), "{end:?} {asked}");
    }
}

#[test]
fn a_member_s_chunks_are_summed_apart_behind_its_page_and_over_its_kept_bytes() {
    let storage = storage_sharing(8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let mut budget = EngineBudget::new(1 << 24);
    let mut takers = dev.volume.check_hits_apart(1, &mut budget).unwrap();
    let member = member(&storage, &mut dev, 1, bytes(8_192, 1));
    let _page = paged(&storage, &dev, &[&member]);
    for commands in [2, 1] {
        let from = spans_of(&dev.control, Operation::Read).len();
        let lease = member.lease.duplicate();
        dev.volume.read(lease, u64::MAX).unwrap();
        let mut out = Vec::with_capacity(8);
        let (mut answered, mut jobs, mut ended) = (Vec::new(), 0, false);
        for _ in 0..32 {
            step(&mut dev.volume, &dev.control, &mut out);
            for event in out.drain(..) {
                match event {
                    ReadEvent::Chunk { chunk, .. } => answered.extend_from_slice(chunk.bytes()),
                    ReadEvent::Done { status, .. } => {
                        assert_eq!(status, ReadStatus::Complete, "{commands}");
                        ended = true;
                    }
                }
            }
            while takers[0].take_one() {
                jobs += 1;
            }
        }
        assert!(ended && answered == member.payload, "{commands}");
        assert!(
            jobs >= 1,
            "{commands}: the checking thread summed the chunks"
        );
        assert_eq!(reads_from(&dev.control, from).len(), commands);
    }
    assert_eq!(dev.volume.hit_jobs_out(), 0);
}

#[test]
fn a_member_of_15_units_is_read_in_one_command_and_its_page_and_one_of_16_is_refused() {
    const WIDE: u32 = 131_072;
    for (len, served) in [(15 * UNIT, true), (16 * UNIT, false)] {
        let mut config = sharing(8);
        config.body_cap = 17 * UNIT;
        config.volume.alloc_search_words = 1 << 12;
        let storage = wide_from(2, &config);
        let buffers = arena_sized(4, WIDE, 8);
        let mut dev = Device::granting(&storage, &buffers, (WIDE, u32::from(DEPTH)));
        let member = member(&storage, &mut dev, 1, bytes(len, 1));
        let page = paged(&storage, &dev, &[&member]);
        let from = spans_of(&dev.control, Operation::Read).len();
        let begun = dev.volume.read(member.lease.duplicate(), u64::MAX);
        if served {
            let delivered = drive(&mut dev.volume, &dev.control, begun.unwrap());
            assert_eq!(delivered.status, ReadStatus::Complete);
            assert!(delivered.bytes == member.payload);
            let spans = [(at(&storage, &member), len), (page.at(&storage), UNIT)];
            assert_eq!(reads_from(&dev.control, from), spans);
        } else {
            let refused = begun.expect_err("a member of 16 units");
            assert_eq!(refused.refusal, ReadRefusal::Layout);
            assert_eq!(reads_from(&dev.control, from), []);
        }
        assert_eq!(free(&buffers), 4);
    }
    const { assert!(WIDE > 4 * BUFFER) };
}

#[test]
fn a_member_s_admission_is_asked_with_at_least_its_payload_with_and_without_a_look() {
    for (len, look) in [(4_009, true), (4_096, true), (4_136, true), (4_136, false)] {
        let storage = storage_sharing(8);
        let buffers = arena();
        let mut dev = Device::new(&storage, &buffers);
        let member = member(&storage, &mut dev, 1, bytes(len, 1));
        let _page = paged(&storage, &dev, &[&member]);
        let mut reader = storage.register().unwrap();
        let prepared = super::prepare::Preparation::new(&storage).scalar(&key(1));
        let mut asked = 0;
        let mut budget = super::publish_tests::budget();
        let read = dev.volume.read_key_prepared(
            &mut reader,
            &prepared,
            None,
            3,
            &mut budget,
            u64::MAX,
            |bound| {
                asked = bound.bytes(look);
                true
            },
        );
        let delivered = drive(&mut dev.volume, &dev.control, read.unwrap());
        assert!(delivered.bytes == member.payload, "{len}");
        assert!(asked >= len as u64, "{len}: {asked} bytes were asked");
        assert_eq!(asked, 4_096 + 128, "{len}");
    }
}

#[test]
fn a_volume_that_reads_ahead_asks_a_member_s_page_once_and_no_command_behind_it() {
    let mut config = sharing(8);
    config.volume.read_ahead = 2;
    let storage = wide_from(2, &config);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    let member = member(&storage, &mut dev, 1, bytes(12_288, 1));
    let page = paged(&storage, &dev, &[&member]);
    let from = spans_of(&dev.control, Operation::Read).len();
    let lease = member.lease.duplicate();
    let op = dev.volume.read(lease, u64::MAX).unwrap();
    assert_eq!(dev.volume.grant_read(op), Ok(super::Grant::Exhausted));
    let delivered = drive(&mut dev.volume, &dev.control, op);
    assert!(delivered.bytes == member.payload);
    let spans = [(at(&storage, &member), 3 * UNIT), (page.at(&storage), UNIT)];
    assert_eq!(reads_from(&dev.control, from), spans);
    assert_eq!(dev.volume.report().reads_ahead, 0);
}

#[test]
fn a_page_that_waits_leaves_at_the_next_free_slot_while_its_units_are_still_out() {
    for waited in [false, true] {
        let storage = storage_of_three_reads();
        let buffers = arena_with(8, 4);
        let mut dev = Device::new(&storage, &buffers);
        let member = member(&storage, &mut dev, 1, bytes(4_096, 1));
        let page = paged(&storage, &dev, &[&member]);
        let plain = published(&storage, &mut dev, &key(3), 0, &bytes(3_000, 3));
        let mut held = Vec::new();
        for _ in 0..2 + usize::from(waited) {
            dev.volume.read(plain.duplicate(), u64::MAX).unwrap();
            held.push(last_read(&dev.control));
            dev.control.hold(held[held.len() - 1]);
        }
        let from = spans_of(&dev.control, Operation::Read).len();
        let lease = member.lease.duplicate();
        dev.volume.read(lease, u64::MAX).unwrap();
        let spans = [(at(&storage, &member), UNIT), (page.at(&storage), UNIT)];
        let mut out = Vec::with_capacity(8);
        if waited {
            assert_eq!(reads_from(&dev.control, from), [], "the share is full");
            dev.control.release(held.pop().unwrap());
            step(&mut dev.volume, &dev.control, &mut out);
        }
        assert_eq!(reads_from(&dev.control, from), spans[..1], "{waited}");
        dev.control.hold(last_read(&dev.control));
        dev.control.release(held.pop().unwrap());
        step(&mut dev.volume, &dev.control, &mut out);
        assert_eq!(reads_from(&dev.control, from), spans, "{waited}");
    }
}

#[test]
fn a_member_is_written_again_over_its_own_units_alone_once_in_fourteen_reads_a_unit() {
    for kept in [8, 0] {
        let storage = storage_sharing(kept);
        let buffers = arena();
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        let turned = dev
            .volume
            .rewrite_in_place(true, &mut EngineBudget::unlimited());
        assert_eq!(turned, Ok(true));
        let member = member(&storage, &mut dev, 1, bytes(12_288, 1));
        let page = paged(&storage, &dev, &[&member]);
        let (extent, shared) = (at(&storage, &member), page.at(&storage));
        let laid = dev.control.device(extent, 3 * UNIT);
        let rows = dev.control.device(shared, UNIT);
        let from = spans_of(&dev.control, Operation::Write).len();
        let mut until = |rewrites: u64| {
            (1..=64).find(|_| {
                let (delivered, _) = hit(&mut dev, &member);
                assert_eq!(delivered.status, ReadStatus::Complete, "{kept}");
                assert!(delivered.bytes == member.payload, "{kept}");
                dev.volume.read_count().unwrap().rewrites == rewrites
            })
        };
        assert!(until(1).is_some(), "{kept}: premise: the first bar");
        assert_eq!(
            until(2),
            Some(3 * 14),
            "{kept}: a page's read is no read of the units"
        );
        let writes = spans_of(&dev.control, Operation::Write);
        assert_eq!(writes[from..], [(extent, 3 * UNIT); 2], "{kept}");
        assert!(dev.control.device(extent, 3 * UNIT) == laid, "{kept}");
        assert!(dev.control.device(shared, UNIT) == rows, "{kept}");
    }
}

#[test]
fn a_page_that_waits_leaves_while_another_read_of_its_record_holds_it_for_a_rewrite() {
    let mut config = sharing(0);
    config.volume.read_commands = 3;
    let storage = wide_from(2, &config);
    let buffers = arena_with(8, 4);
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    let turned = dev
        .volume
        .rewrite_in_place(true, &mut EngineBudget::unlimited());
    assert_eq!(turned, Ok(true));
    let member = member(&storage, &mut dev, 1, bytes(12_288, 1));
    let page = paged(&storage, &dev, &[&member]);
    let first = (1..=64).any(|_| {
        hit(&mut dev, &member);
        dev.volume.read_count().unwrap().rewrites == 1
    });
    assert!(first, "premise: the first bar");
    for _ in 1..3 * 14 {
        hit(&mut dev, &member);
    }
    assert_eq!(dev.volume.read_count().unwrap().rewrites, 1, "premise");
    let writes = dev.control.accepted(Operation::Write);
    let from = spans_of(&dev.control, Operation::Read).len();
    let mut begin = || {
        let lease = member.lease.duplicate();
        dev.volume.read(lease, u64::MAX).unwrap()
    };
    let ops = [begin(), begin()];
    let units = last_read(&dev.control);
    dev.control.hold(units);
    let pair = [(at(&storage, &member), 3 * UNIT), (page.at(&storage), UNIT)];
    let asked = [pair[0], pair[1], pair[0]];
    assert_eq!(reads_from(&dev.control, from), asked, "one page waits");
    let mut out = Vec::with_capacity(8);
    step(&mut dev.volume, &dev.control, &mut out);
    assert!(
        out.is_empty(),
        "the first read holds its bytes for the rewrite"
    );
    let asked = [pair[0], pair[1], pair[0], pair[1]];
    assert_eq!(reads_from(&dev.control, from), asked);
    assert_eq!(dev.control.accepted(Operation::Write), writes);
    dev.control.release(units);
    for (_, bytes) in answers(&mut dev, &ops, 16) {
        assert!(bytes == member.payload);
    }
    assert_eq!(dev.volume.read_count().unwrap().rewrites, 2);
    assert_eq!(dev.control.accepted(Operation::Write), writes + 1);
}

mod sealed {
    crate::storage::volume_fixture::sealed_too! {
        a_row_of_another_allocation_ends_the_read_with_no_byte_and_its_second_read_removes_that_member_alone,
        a_member_s_first_hit_sends_its_units_and_its_page_at_once_and_its_second_hit_its_units_alone,
        a_member_invalidated_ahead_of_its_page_s_end_answers_its_own_bytes,
        a_header_of_version_4_on_a_record_with_no_page_is_refused_by_its_version_and_removes_that_record,
        a_page_of_another_session_unit_or_allocation_never_answers_for_a_member,
        a_member_in_a_slot_past_the_kept_places_sends_two_commands_at_every_hit,
        a_failed_page_takes_the_member_s_one_second_read_and_removes_it_where_the_page_fails_again,
        a_flipped_kept_byte_or_kept_length_reads_the_units_and_the_page_again_and_keeps_the_member,
        a_changed_byte_of_a_member_s_own_unit_takes_the_second_read_of_its_extent_and_not_of_its_page,
        a_first_hit_that_finds_one_buffer_of_two_holds_none_and_a_burst_of_first_hits_ends,
        a_page_whose_command_finds_the_share_or_the_queue_full_keeps_its_buffer_and_leaves_later,
        a_read_that_ends_while_its_page_waits_or_is_out_gives_both_buffers_back,
        a_member_s_chunks_are_summed_apart_behind_its_page_and_over_its_kept_bytes,
        a_member_of_15_units_is_read_in_one_command_and_its_page_and_one_of_16_is_refused,
        a_member_s_admission_is_asked_with_at_least_its_payload_with_and_without_a_look,
        a_volume_that_reads_ahead_asks_a_member_s_page_once_and_no_command_behind_it,
        a_page_that_waits_leaves_at_the_next_free_slot_while_its_units_are_still_out,
        a_member_is_written_again_over_its_own_units_alone_once_in_fourteen_reads_a_unit,
        a_page_that_waits_leaves_while_another_read_of_its_record_holds_it_for_a_rewrite,
    }
}

//! A hit on a multi-unit record with a stored tail of 1 to 128 bytes reads the preceding units from the device and
//! copies the tail from the kept-bytes table.

use std::sync::atomic::Ordering;

use super::attempt_tests::{invalidate, service};
use super::device::sim::{Event, SimControl};
use super::device::{CommandToken, IO_UNIT, Operation};
use super::hit_tests::{drain, last_read, published};
use super::kept::{KeptBytes, KeptTail, kept_len};
use super::lease::ExtentLease;
use super::lookup_tests::lookup;
use super::maintain_tests::{generous, watermarks};
use super::owner::Storage;
use super::placed_claim_hint_tests::logged;
use super::prepare_tests::place_lines;
use super::publication::{FillPublishError, Kept};
use super::publication_tests::filled;
use super::publish_tests::{RETRIES, TRIES, budget, key};
use super::test_platform::TestPlatform;
use super::volume_fixture::{
    BUFFER, DEPTH, Delivered, Device, arena, arena_sized, arena_with, drive, extent, place,
    read_back, receive_all, settle, step,
};
use super::writable_tests::{bytes, lend_frames, reserve, wide_config, wide_from};
use super::{AllocationId, ConfigError, EngineBudget, HitTaker, ReadEvent, ReadStatus};

const UNIT: usize = IO_UNIT;
const HEADER: usize = 116;
const LOCAL: KeptBytes = KeptBytes::of(128);
const PLACE_WORDS: usize = LOCAL.words();

fn storage_keeping(places: usize) -> Storage<TestPlatform> {
    let mut config = wide_config(8, 128);
    config.volume.kept_tails = places;
    wide_from(2, &config)
}

fn ebs_keeping() -> (Storage<TestPlatform>, super::BufferArena<TestPlatform>) {
    let mut config = wide_config(8, 128);
    config.volume.kept_tails = 8;
    config.volume.kept_bytes = super::AttachShape::facts(crate::bind::DeviceKind::Ebs).kept_bytes;
    config.body_cap = 4 * BUFFER as usize;
    (wide_from(2, &config), arena_sized(4, 4 * BUFFER, 4))
}

fn read_lens(control: &SimControl, from: usize) -> Vec<usize> {
    let events = control.events();
    let reads: Vec<CommandToken> = (events.iter())
        .filter_map(|event| match event {
            Event::Submitted(token, Operation::Read) => Some(*token),
            _ => None,
        })
        .collect();
    (events[from..].iter())
        .filter_map(|event| match event {
            Event::Executed { token, len, .. } if reads.contains(token) => Some(*len),
            _ => None,
        })
        .collect()
}

fn hit<'s>(
    dev: &mut Device<'s, '_>,
    lease: &ExtentLease<'s, TestPlatform>,
) -> (Delivered, Vec<usize>) {
    let from = dev.control.events().len();
    let delivered = read_back(&mut dev.volume, &dev.control, lease);
    (delivered, read_lens(&dev.control, from))
}

fn units_of(payload: usize) -> usize {
    (HEADER + payload).div_ceil(UNIT)
}

/// `taker` drives chunk checks between volume steps so the test can count check jobs independently of device reads.
fn hit_apart<'s>(
    dev: &mut Device<'s, '_>,
    taker: &mut HitTaker,
    lease: &ExtentLease<'s, TestPlatform>,
) -> (ReadStatus, Vec<u8>, Vec<usize>, u32) {
    let from = dev.control.events().len();
    dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let mut out = Vec::with_capacity(8);
    let (mut bytes, mut jobs) = (Vec::new(), 0);
    for _ in 0..64 {
        step(&mut dev.volume, &dev.control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { chunk, .. } => bytes.extend_from_slice(chunk.bytes()),
                ReadEvent::Done { status, .. } => {
                    return (status, bytes, read_lens(&dev.control, from), jobs);
                }
            }
        }
        while taker.take_one() {
            jobs += 1;
        }
    }
    panic!("no Done");
}

#[test]
fn the_kept_length_follows_the_record_s_last_unit() {
    assert_eq!(kept_len(4_212, 2, LOCAL), Some(116));
    assert_eq!(kept_len(8_308, 3, LOCAL), Some(116));
    assert_eq!(kept_len(16_504, 5, LOCAL), Some(120));
    assert_eq!(kept_len(4_097, 2, LOCAL), Some(1));
    assert_eq!(kept_len(4_224, 2, LOCAL), Some(128));
    assert_eq!(kept_len(4_225, 2, LOCAL), None);
    assert_eq!(kept_len(8_192, 2, LOCAL), None);
    assert_eq!(
        kept_len(120, 1, LOCAL),
        None,
        "a record of one unit has no unit ahead"
    );
    assert_eq!(
        kept_len(4_096, 2, LOCAL),
        None,
        "the last unit holds no record byte"
    );
    assert_eq!(kept_len(0, 0, LOCAL), None);
    assert_eq!((LOCAL.most(), PLACE_WORDS), (128, 17));
}

#[test]
fn a_fill_s_pieces_gather_the_record_s_last_bytes_whatever_their_cuts() {
    let record: Vec<u8> = (0..4_212u32).map(|at| (at % 251) as u8).collect();
    for cut in [1, 7, 116, 117, 3_980, 3_981, 4_095, 4_096] {
        let mut tail = KeptTail::of(4_212, 2, LOCAL);
        let (head, rest) = record[HEADER..].split_at(cut - 1);
        tail.take(HEADER as u64, head);
        tail.take((HEADER + head.len()) as u64, rest);
        assert_eq!(tail.bytes(), Some(&record[4_096..]), "cut at {cut}");
    }
    assert_eq!(KeptTail::of(4_225, 2, LOCAL).bytes(), None);
}

#[test]
fn a_tail_with_a_byte_of_its_range_left_out_answers_no_bytes() {
    let record: Vec<u8> = (0..4_212u32).map(|at| (at % 251) as u8).collect();
    let mut tail = KeptTail::of(4_212, 2, LOCAL);
    assert_eq!(tail.bytes(), None, "no byte taken");
    tail.take(HEADER as u64, &record[HEADER..4_096]);
    assert_eq!(tail.bytes(), None, "the bytes ahead of the range");
    tail.take(4_096, &record[4_096..4_211]);
    assert_eq!(tail.bytes(), None, "the range without its last byte");
    tail.take(4_211, &record[4_211..]);
    assert_eq!(tail.bytes(), Some(&record[4_096..]));
    let mut holed = KeptTail::of(4_212, 2, LOCAL);
    holed.take(4_096, &record[4_096..4_100]);
    holed.take(4_101, &record[4_101..]);
    assert_eq!(holed.bytes(), None, "the range without its fifth byte");
    let mut twice = KeptTail::of(4_212, 2, LOCAL);
    twice.take(4_096, &record[4_096..4_154]);
    twice.take(4_096, &record[4_096..4_154]);
    assert_eq!(twice.bytes(), None, "the range's first half, taken twice");
    twice.take(4_154, &record[4_154..]);
    assert_eq!(twice.bytes(), Some(&record[4_096..]));
}

#[test]
fn a_lent_fill_s_first_hit_reads_the_units_ahead_of_its_last_unit() {
    for (len, fragments) in [(4_096usize, 1), (8_192, 2)] {
        let storage = storage_keeping(8);
        let buffers = arena_with(8, 4);
        let mut dev = Device::new(&storage, &buffers);
        let payload = bytes(len, 21);
        let mut fill = reserve(&storage, &key(1), 0, len).unwrap();
        let packets = lend_frames(&mut dev, &buffers, &mut fill, &payload, 0xEE);
        assert_eq!(
            packets.len(),
            fragments,
            "{len}: premise: the fill copies a lone fragment and reads each of several in place, the last of them the record's last 116 bytes"
        );
        settle(&mut dev.volume, &dev.control);
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        drop(packets);
        let kept = storage.live_pool().unwrap().kept();
        assert_eq!(kept.len(lease.id()), Some(116), "{len}");
        let (delivered, lens) = hit(&mut dev, &lease);
        assert_eq!(delivered.status, ReadStatus::Complete, "{len}");
        assert_eq!(
            (delivered.bytes == payload, lens),
            (true, vec![(units_of(len) - 1) * UNIT]),
            "{len}"
        );
        let report = dev.volume.report();
        assert_eq!((report.reads_kept, report.kept_refused), (1, 0), "{len}");
    }
}

#[test]
fn a_place_holds_one_incarnation_s_bytes_until_a_refusal_or_the_return() {
    let storage = storage_keeping(2);
    let kept = storage.live_pool().unwrap().kept();
    let id = |slot, incarnation| AllocationId::new(super::tables::SlotIndex(slot), incarnation);
    let bytes: Vec<u8> = (1..=120).collect();
    let mut out = [0; 120];
    assert_eq!(kept.len(id(1, 7)), None);
    assert!(kept.store(id(1, 7), &bytes));
    assert!(
        !kept.store(id(1, 7), &[9; 4]),
        "a kept place takes no store"
    );
    assert_eq!(kept.len(id(1, 7)), Some(120));
    assert_eq!(kept.len(id(1, 8)), None, "another incarnation");
    assert_eq!(kept.len(id(0, 7)), None, "another slot");
    assert!(kept.copy(id(1, 7), 120, &mut out) && out[..] == bytes[..]);
    assert!(!kept.copy(id(1, 8), 120, &mut out));
    assert!(!kept.copy(id(1, 7), 119, &mut out[..119]));
    assert!(!kept.store(id(2, 1), &bytes), "a slot past the places");
    kept.refuse(id(1, 8));
    assert_eq!(
        kept.len(id(1, 7)),
        Some(120),
        "another incarnation refuses nothing"
    );
    kept.refuse(id(1, 7));
    assert_eq!(kept.len(id(1, 7)), None);
    assert!(
        !kept.store(id(1, 7), &bytes),
        "a refused place takes no store"
    );
    kept.clear(1);
    assert!(kept.store(id(1, 8), &bytes[..1]) && kept.len(id(1, 8)) == Some(1));
    assert!(!kept.store(id(0, 1), &[]) && !kept.store(id(0, 1), &[0; 129]));
}

#[test]
fn a_place_count_above_the_slots_is_refused() {
    let mut config = wide_config(8, 128);
    config.volume.kept_tails = 9;
    let refused = config.validate().err();
    let expected = ConfigError::KeptTails {
        kept_tails: 9,
        slot_count: 8,
    };
    assert_eq!(refused, Some(expected));
    config.volume.kept_tails = 8;
    assert!(config.validate().is_ok());
}

#[test]
fn a_hit_reads_the_units_ahead_of_a_kept_last_unit_and_answers_byte_for_byte() {
    for len in [4_096usize, 8_192, 4_097, 4_108] {
        let storage = storage_keeping(8);
        let buffers = arena();
        let mut dev = Device::new(&storage, &buffers);
        let payload = bytes(len, len as u64);
        let lease = published(&storage, &mut dev, &key(1), 0, &payload);
        let (delivered, lens) = hit(&mut dev, &lease);
        assert_eq!(delivered.status, ReadStatus::Complete, "{len}");
        assert_eq!(delivered.bytes, payload, "{len}");
        assert_eq!(lens, [(units_of(len) - 1) * UNIT], "{len}");
        assert_eq!(dev.volume.report().reads_kept, 1, "{len}");
    }
}

#[test]
fn a_hit_of_16_384_bytes_reads_four_units_of_its_five() {
    let storage = storage_keeping(8);
    let buffers = arena_sized(4, 2 * BUFFER, 4);
    let mut dev = Device::granting(&storage, &buffers, (2 * BUFFER, u32::from(DEPTH)));
    let payload = bytes(16_384, 16);
    let lease = published(&storage, &mut dev, &key(1), 0, &payload);
    let (delivered, lens) = hit(&mut dev, &lease);
    assert_eq!(delivered.status, ReadStatus::Complete);
    assert_eq!(delivered.bytes, payload);
    assert_eq!(lens, [4 * UNIT]);
}

#[test]
fn a_hit_on_ebs_of_a_body_of_whole_units_with_48_bytes_of_metadata_reads_the_units_its_body_fills()
{
    let (storage, buffers) = ebs_keeping();
    let mut dev = Device::granting(&storage, &buffers, (4 * BUFFER, u32::from(DEPTH)));
    for (name, units, last) in [
        (1, 1, 164),
        (2, 2, 168),
        (3, 3, 168),
        (4, 4, 172),
        (5, 7, 176),
    ] {
        let payload = bytes(48 + units * UNIT, u64::from(name));
        let lease = published(&storage, &mut dev, &key(name), 48, &payload);
        service(&storage);
        let kept = storage.live_pool().unwrap().kept().len(lease.id());
        assert_eq!(
            kept,
            Some(last),
            "{units}: the header, the metadata and no more"
        );
        let (delivered, lens) = hit(&mut dev, &lease);
        assert_eq!(delivered.status, ReadStatus::Complete, "{units}");
        assert_eq!(delivered.bytes, payload, "{units}");
        assert_eq!(lens, [units * UNIT], "{units}");
    }
}

#[test]
fn a_hit_whose_record_ends_past_the_first_sector_of_its_last_unit_never_looks_at_its_place() {
    let (storage, buffers) = ebs_keeping();
    let mut dev = Device::granting(&storage, &buffers, (4 * BUFFER, u32::from(DEPTH)));
    for (name, metadata, body) in [(1, 48, 1_000), (2, 0, 8_076), (3, 48, 15_743)] {
        let payload = bytes(metadata + body, u64::from(name));
        let lease = published(&storage, &mut dev, &key(name), metadata, &payload);
        service(&storage);
        let kept = storage.live_pool().unwrap().kept();
        assert!(
            kept.store(lease.id(), &[0xA5; 100]),
            "{body}: the fill left its place empty"
        );
        let (delivered, lens) = hit(&mut dev, &lease);
        assert_eq!(delivered.status, ReadStatus::Complete, "{body}");
        assert_eq!(delivered.bytes, payload, "{body}");
        assert_eq!(lens.len(), 1, "{body}");
        let report = dev.volume.report();
        assert_eq!(
            (report.reads_kept, report.kept_refused),
            (0, 0),
            "{body}: a look would take the planted bytes"
        );
    }
}

#[test]
fn a_last_unit_of_129_bytes_and_a_storage_of_no_places_read_every_unit() {
    for (places, len) in [(8, 4_109usize), (0, 4_096), (0, 4_108)] {
        let storage = storage_keeping(places);
        let buffers = arena();
        let mut dev = Device::new(&storage, &buffers);
        let payload = bytes(len, 9);
        let lease = published(&storage, &mut dev, &key(1), 0, &payload);
        let (delivered, lens) = hit(&mut dev, &lease);
        assert_eq!(delivered.status, ReadStatus::Complete, "{places} {len}");
        assert_eq!(delivered.bytes, payload, "{places} {len}");
        assert_eq!(
            lens,
            [UNIT + 512],
            "{places} {len}: to the record's last block"
        );
        assert_eq!(dev.volume.report().reads_kept, 0, "{places} {len}");
    }
}

#[test]
fn a_slot_past_the_table_s_places_reads_every_unit() {
    let storage = storage_keeping(4);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let mut seen = [0; 2];
    for n in 1..=7 {
        let payload = bytes(4_096, u64::from(n));
        let lease = published(&storage, &mut dev, &key(n), 0, &payload);
        service(&storage);
        let kept = lease.id().slot_index() < 4;
        let (delivered, lens) = hit(&mut dev, &lease);
        assert_eq!(delivered.status, ReadStatus::Complete, "{n}");
        assert_eq!(delivered.bytes, payload, "{n}");
        assert_eq!(lens, [if kept { UNIT } else { UNIT + 512 }], "{n}");
        seen[usize::from(kept)] += 1;
    }
    assert!(
        seen[0] >= 3 && seen[1] >= 3,
        "seven of eight slots: {seen:?}"
    );
}

#[test]
fn a_hit_whose_chunk_the_checking_thread_sums_answers_over_its_kept_bytes_and_refuses_a_flipped_place()
 {
    let storage = storage_keeping(8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let mut taker = (dev.volume)
        .check_hits_apart(1, &mut EngineBudget::new(1 << 24))
        .unwrap()
        .remove(0);
    let payload = bytes(4_096, 31);
    let lease = published(&storage, &mut dev, &key(1), 0, &payload);
    let (status, answered, lens, jobs) = hit_apart(&mut dev, &mut taker, &lease);
    assert_eq!(status, ReadStatus::Complete);
    assert_eq!(
        (answered == payload, lens, jobs),
        (true, vec![UNIT], 1),
        "one unit from the device, and the chunk's one sum from the checking thread"
    );
    let slot = lease.id().slot_index();
    let kept = storage.live_pool().unwrap().kept();
    kept.0[slot * PLACE_WORDS + 3].fetch_xor(1 << 9, Ordering::Relaxed);
    let (status, answered, lens, jobs) = hit_apart(&mut dev, &mut taker, &lease);
    assert_eq!(status, ReadStatus::Complete);
    assert_eq!(
        (answered == payload, lens, jobs),
        (true, vec![UNIT, UNIT + 512], 2),
        "the unit ahead, then every unit once, each command's chunk summed apart"
    );
    let report = dev.volume.report();
    let counted = (report.kept_refused, report.chunk_mismatch, report.complete);
    assert_eq!(counted, (1, 0, 2));
    assert_eq!(kept.len(lease.id()), None, "the place is refused");
    assert_eq!(dev.volume.hit_jobs_out(), 0);
}

#[test]
fn a_flipped_bit_in_memory_costs_one_more_read_and_keeps_the_object() {
    hits_over_a_flipped_bit(false);
}

#[test]
fn a_flipped_bit_in_memory_on_a_volume_with_maintenance_keeps_the_object_behind_it() {
    hits_over_a_flipped_bit(true);
}

fn hits_over_a_flipped_bit(maintained: bool) {
    let mut config = wide_config(8, 128);
    config.volume.maintenance = maintained.then(|| watermarks(64, 1));
    config.volume.kept_tails = 8;
    let storage = wide_from(2, &config);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(4_096, 3);
    let k = key(1);
    let lease = published(&storage, &mut dev, &k, 0, &payload);
    let slot = lease.id().slot_index();
    let kept = storage.live_pool().unwrap().kept();
    kept.0[slot * PLACE_WORDS + 3].fetch_xor(1 << 9, Ordering::Relaxed);
    let (delivered, lens) = hit(&mut dev, &lease);
    assert_eq!(delivered.status, ReadStatus::Complete);
    assert_eq!(delivered.bytes, payload);
    assert_eq!(
        lens,
        [UNIT, UNIT + 512],
        "the unit ahead, then every unit once"
    );
    let report = dev.volume.report();
    let counted = (report.kept_refused, report.chunk_mismatch, report.complete);
    assert_eq!(
        counted,
        (1, 0, 1),
        "a failed check over kept bytes is no read defect"
    );
    let mut reader = storage.register().unwrap();
    assert!(lookup(&mut reader, &k, RETRIES).is_ok(), "the object stays");
    let (again, lens) = hit(&mut dev, &lease);
    assert_eq!(again.status, ReadStatus::Complete);
    assert_eq!(again.bytes, payload);
    assert_eq!(
        lens,
        [UNIT + 512],
        "a refused place leaves every unit to the device"
    );
    assert_eq!(
        kept.len(lease.id()),
        None,
        "a verified read stores nothing in a refused place"
    );
    let (third, lens) = hit(&mut dev, &lease);
    assert_eq!((third.bytes == payload, lens), (true, vec![UNIT + 512]));
    assert_eq!(dev.volume.report().kept_refused, 1);
    if !maintained {
        return;
    }
    drop(lease);
    for _ in 0..8 {
        assert!(storage.maintain(&mut generous()).is_ok());
        settle(&mut dev.volume, &dev.control);
    }
    assert!(
        lookup(&mut reader, &k, RETRIES).is_ok(),
        "no maintenance behind the failed check takes the object out"
    );
}

#[test]
fn a_flipped_bit_in_the_device_s_last_unit_fails_the_first_hit_of_an_empty_place() {
    let storage = storage_keeping(8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(4_096, 4);
    let lease = published(&storage, &mut dev, &key(1), 0, &payload);
    let slot = lease.id().slot_index();
    let pool = storage.live_pool().unwrap();
    let locator = pool.records()[slot].locator();
    let mut stored = extent(&storage, &dev.control, locator);
    stored[UNIT + 7] ^= 0x20;
    place(&storage, &dev.control, locator, &stored);
    let (ahead, lens) = hit(&mut dev, &lease);
    assert_eq!(ahead.status, ReadStatus::Complete);
    assert_eq!((ahead.bytes == payload, lens), (true, vec![UNIT]));
    pool.kept().clear(slot);
    let (first, lens) = hit(&mut dev, &lease);
    assert_eq!(first.status, ReadStatus::ChunkMismatch { index: 0 });
    assert_eq!((first.bytes.len(), lens), (0, vec![UNIT + 512]));
    let report = dev.volume.report();
    assert_eq!((report.chunk_mismatch, report.kept_refused), (1, 0));
    assert_eq!(
        pool.kept().len(lease.id()),
        None,
        "a failed read keeps nothing"
    );
}

/// A publication requests each line of its key's bucket once, and each line of its record's kept place once where the record keeps a tail and never where it keeps none. A publication that the held pool gate refuses at its bind has requested the same lines, so the requests stand ahead of the bind.
#[test]
fn a_publication_requests_its_kept_place_and_its_bucket_once_and_ahead_of_the_bind() {
    for (len, keeps) in [(4_096, 1), (100, 0)] {
        let storage = storage_keeping(8);
        let buffers = arena();
        let mut dev = Device::new(&storage, &buffers);
        let mut fill = filled(&storage, &mut dev, &key(1), &bytes(len, 4));
        let pool = storage.live_pool().unwrap();
        let ((), place) = logged(|| pool.kept().hint(fill.id().slot_index()));
        let fingerprint = fill.record().fingerprint;
        let ((), bucket) = logged(|| storage.prefetch_bucket(fingerprint, true));
        assert_eq!((place.is_empty(), bucket.len()), (false, 3));
        let mut publish = || {
            let (budget, kept) = (&mut budget(), &mut Kept::Nothing);
            fill.publish_keeping(&mut dev.volume, (u64::MAX, None), TRIES, budget, kept)
        };
        let held = pool.lock().unwrap();
        let (refused, ahead) = logged(&mut publish);
        drop(held);
        let (lease, whole) = logged(&mut publish);
        assert_eq!(refused.err(), Some(FillPublishError::Contended));
        let lease = lease.unwrap();
        assert_eq!(pool.kept().len(lease.id()).is_some(), keeps == 1);
        for asked in [ahead, whole] {
            let at = |line| asked.iter().filter(|hint| *hint == line).count();
            assert!(place.iter().all(|line| at(line) == keeps), "{len}");
            assert!(bucket.iter().all(|line| at(line) == 1), "{len}");
        }
    }
}

#[test]
fn the_first_hit_of_an_empty_place_reads_every_unit_and_the_next_reads_the_units_ahead() {
    let storage = storage_keeping(8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(8_192, 5);
    let lease = published(&storage, &mut dev, &key(1), 0, &payload);
    let pool = storage.live_pool().unwrap();
    pool.kept().clear(lease.id().slot_index());
    let from = dev.control.events().len();
    let first = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let second = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let mut out = Vec::with_capacity(8);
    let mut done = Vec::new();
    for _ in 0..16 {
        step(&mut dev.volume, &dev.control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { op, chunk, .. } => done.push((op, chunk.bytes().to_vec())),
                ReadEvent::Done { status, .. } => assert_eq!(status, ReadStatus::Complete),
            }
        }
    }
    let whole = |op| -> Vec<u8> {
        let parts = done.iter().filter(|(of, _)| *of == op);
        parts.flat_map(|(_, bytes)| bytes.clone()).collect()
    };
    assert_eq!(
        (whole(first) == payload, whole(second) == payload),
        (true, true)
    );
    let every = 2 * UNIT + 512;
    assert_eq!(read_lens(&dev.control, from), [every, every]);
    assert_eq!(pool.kept().len(lease.id()), Some(116));
    let (third, lens) = hit(&mut dev, &lease);
    assert_eq!(third.status, ReadStatus::Complete);
    assert_eq!((third.bytes == payload, lens), (true, vec![2 * UNIT]));
}

#[test]
fn a_hit_holds_its_kept_bytes_from_its_submit_and_a_place_turned_in_flight_costs_the_next_hit() {
    let storage = storage_keeping(8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(4_096, 8);
    let lease = published(&storage, &mut dev, &key(1), 0, &payload);
    let slot = lease.id().slot_index();
    let kept = storage.live_pool().unwrap().kept();
    let from = dev.control.events().len();
    let op = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let token = last_read(&dev.control);
    dev.control.hold(token);
    kept.0[slot * PLACE_WORDS + 3].fetch_xor(1 << 9, Ordering::Relaxed);
    dev.control.release(token);
    let delivered = drive(&mut dev.volume, &dev.control, op);
    assert_eq!(delivered.status, ReadStatus::Complete);
    assert_eq!(
        (delivered.bytes == payload, read_lens(&dev.control, from)),
        (true, vec![UNIT]),
        "the bytes the read took at its submit pass their check"
    );
    let report = dev.volume.report();
    assert_eq!((report.reads_kept, report.kept_refused), (1, 0));
    let (next, lens) = hit(&mut dev, &lease);
    assert_eq!(next.status, ReadStatus::Complete);
    assert_eq!(
        (next.bytes == payload, lens),
        (true, vec![UNIT, UNIT + 512]),
        "the next hit takes the turned bytes, fails its check over them and reads every unit"
    );
    let report = dev.volume.report();
    assert_eq!((report.kept_refused, report.chunk_mismatch), (1, 0));
}

#[test]
fn a_hit_in_flight_copies_its_own_bytes_behind_an_invalidation_and_a_replacement() {
    let storage = storage_keeping(8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let k = key(1);
    let old = bytes(4_096, 6);
    let lease = published(&storage, &mut dev, &k, 0, &old);
    let id = lease.id();
    let kept = storage.live_pool().unwrap().kept();
    let from = dev.control.events().len();
    let op = dev.volume.read(lease, u64::MAX).unwrap();
    let token = last_read(&dev.control);
    dev.control.hold(token);
    invalidate(&storage, &k).unwrap();
    let new = bytes(4_096, 7);
    let mut fill = reserve(&storage, &k, 0, new.len()).unwrap();
    receive_all(&mut fill, &mut dev.volume, &dev.control, &new, 4_096);
    let mut out = Vec::with_capacity(8);
    for _ in 0..64 {
        if fill.is_ready(&dev.volume) {
            break;
        }
        step(&mut dev.volume, &dev.control, &mut out);
        assert!(out.is_empty(), "the held read ends behind its release");
    }
    let replacement = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert_ne!(replacement.id().slot_index(), id.slot_index());
    service(&storage);
    drain(&storage);
    assert_eq!(kept.len(id), Some(116), "the read's right keeps the place");
    dev.control.release(token);
    let delivered = drive(&mut dev.volume, &dev.control, op);
    assert_eq!(delivered.status, ReadStatus::Complete);
    assert_eq!(delivered.bytes, old);
    assert_eq!(
        read_lens(&dev.control, from),
        [UNIT],
        "one command of one unit"
    );
    drain(&storage);
    assert_eq!(
        kept.len(id),
        None,
        "the return behind the last right empties the place"
    );
    let (hit_new, lens) = hit(&mut dev, &replacement);
    assert_eq!((hit_new.bytes == new, lens), (true, vec![UNIT]));
    let mut reused = 0;
    for n in 2..=8 {
        let payload = bytes(4_096, 10 + u64::from(n));
        let next = published(&storage, &mut dev, &key(n), 0, &payload);
        service(&storage);
        let (delivered, lens) = hit(&mut dev, &next);
        assert_eq!(delivered.status, ReadStatus::Complete, "{n}");
        assert_eq!(
            (delivered.bytes == payload, lens),
            (true, vec![UNIT]),
            "{n}"
        );
        reused += usize::from(next.id().slot_index() == id.slot_index());
    }
    assert_eq!(reused, 1, "the returned slot holds another object's bytes");
}

#[test]
fn a_read_asks_for_its_place_s_lines_where_its_record_ends_in_the_first_sector_of_its_last_unit() {
    for (len, looks, kept) in [
        (4_096usize, true, 1),
        (8_192, true, 1),
        (4_109, true, 0),
        (1_000, false, 0),
        (4_493, false, 0),
    ] {
        let storage = storage_keeping(8);
        let buffers = arena();
        let mut dev = Device::new(&storage, &buffers);
        let lease = published(&storage, &mut dev, &key(1), 0, &bytes(len, len as u64));
        let place = place_lines(&storage, lease.id().slot_index());
        assert_eq!(place.len(), 3, "premise: the slot has a place");
        let span = place[0].0..place[0].0 + 136;
        let (op, hinted) = logged(|| dev.volume.read(lease.duplicate(), u64::MAX));
        assert!(op.is_ok(), "{len}: the read begins");
        assert_eq!(
            dev.volume.report().reads_kept,
            kept,
            "premise, {len}: the first submit copies the kept bytes of a record whose last unit holds 128 \
             bytes or fewer, and of no other"
        );
        let asked: Vec<_> = (hinted.iter().copied())
            .filter(|(line, _)| span.contains(line))
            .collect();
        let expected = if looks { place } else { Vec::new() };
        assert_eq!(
            asked, expected,
            "{len}: a read requests the three lines of its place once, for loading, where its first submit looks \
             at the place: a record of two units or more that ends within a sector of its last unit's start; the \
             wrong forms request none, one line of the three, or the lines of every slot"
        );
    }
}

#[test]
fn a_read_on_ebs_asks_for_each_line_that_its_longer_place_lies_on() {
    let (storage, buffers) = ebs_keeping();
    let mut dev = Device::granting(&storage, &buffers, (4 * BUFFER, u32::from(DEPTH)));
    let mut most = 0;
    for name in 1..=4 {
        let payload = bytes(48 + 2 * UNIT, u64::from(name));
        let lease = published(&storage, &mut dev, &key(name), 48, &payload);
        service(&storage);
        let table = storage.live_pool().unwrap().kept().0.as_ptr().addr();
        let place = table + 184 * lease.id().slot_index();
        let (op, hinted) = logged(|| dev.volume.read(lease.duplicate(), u64::MAX));
        let delivered = drive(&mut dev.volume, &dev.control, op.expect("the read begins"));
        assert_eq!(delivered.bytes, payload, "{name}");
        let asked = (hinted.iter()).filter(|(at, _)| (place..place + 184).contains(at));
        let mut asked: Vec<usize> = asked.map(|(at, _)| at / 64).collect();
        asked.dedup();
        let lies: Vec<usize> = (place / 64..=(place + 183) / 64).collect();
        assert_eq!(
            asked, lies,
            "{name}: three hints leave out a line of a place on four"
        );
        most = most.max(lies.len());
    }
    assert_eq!(most, 4, "premise: one of the places lies on four lines");
}

#[test]
fn a_place_taken_between_a_read_s_admission_and_its_submit_is_refused_at_the_copy() {
    let mut config = wide_config(8, 128);
    config.volume.kept_tails = 8;
    config.volume.read_commands = 1;
    let storage = wide_from(2, &config);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let (ahead, own) = (bytes(4_096, 3), bytes(4_096, 4));
    let first = published(&storage, &mut dev, &key(1), 0, &ahead);
    let second = published(&storage, &mut dev, &key(2), 0, &own);
    let id = second.id();
    let kept = storage.live_pool().unwrap().kept();
    assert_eq!(kept.len(id), Some(116), "premise: the place is the read's");
    let from = dev.control.events().len();
    let holds_the_share = dev.volume.read(first, u64::MAX).unwrap();
    let token = last_read(&dev.control);
    dev.control.hold(token);
    let waits = dev.volume.read(second, u64::MAX).unwrap();
    let report = dev.volume.report();
    assert_eq!(
        (report.reads_submitted, report.reads_waited),
        (1, 1),
        "premise: the second read is admitted and its submit is still to come"
    );
    let other = AllocationId::new(id.slot(), id.incarnation() + 1);
    kept.clear(id.slot_index());
    assert!(kept.store(other, &[0xA5; 116]));
    dev.control.release(token);
    let delivered = drive(&mut dev.volume, &dev.control, holds_the_share);
    assert_eq!(delivered.status, ReadStatus::Complete);
    assert_eq!(delivered.bytes, ahead);
    let delivered = drive(&mut dev.volume, &dev.control, waits);
    assert_eq!(delivered.status, ReadStatus::Complete);
    assert_eq!(delivered.bytes, own);
    assert_eq!(
        read_lens(&dev.control, from),
        [UNIT, UNIT + 512],
        "the second read's one command brings its last unit from the device; a tag trusted from the admission \
         copies the other object's bytes, fails its check and reads twice"
    );
    let report = dev.volume.report();
    assert_eq!((report.reads_kept, report.kept_refused), (1, 0));
    assert_eq!(
        kept.len(other),
        Some(116),
        "the other object's place stands"
    );
}

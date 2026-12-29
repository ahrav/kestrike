//! The cases of the `refresh` module: which bytes a refresh writes and where, the right it holds, and what a stream of reads leaves standing on a simulated device with and without it.

use super::super::attempt_tests::{invalidate, service};
use super::super::device::sim::{Captured, media};
use super::super::device::{CommandToken, IO_UNIT, Operation};
use super::super::hit_tests::{drain, published};
use super::super::owner::Storage;
use super::super::publish_tests::{PAGE, RETRIES, budget, index_config, storage_from};
use super::super::seeded::SplitMix64;
use super::super::tables::{SlotIndex, SlotState};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    BUFFER, Device, MEDIA, arena, device_byte, drive, read_back, settle, step,
};
use super::super::writable_tests::{bytes, reserve_until_refused, wide_config, wide_over};
use super::{ReadEvent, ReadStatus};
use crate::index::{IndexConfig, Key};
use crate::storage::StorageConfig;

/// Bytes of a payload whose record one read command carries with room to spare: a whole read.
const PAYLOAD: usize = 6_000;

fn refs(storage: &Storage<TestPlatform>, slot: usize) -> usize {
    storage.live_pool().unwrap().refs(slot)
}

/// The payload commands the device accepted since the capture was last cleared, in order: the operation, the token, the first device byte and the length.
fn commands(dev: &Device<'_, '_>) -> Vec<(Operation, CommandToken, u64, u32)> {
    let capture = dev.control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    (capture.events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                token,
                operation,
                device,
                ..
            } => Some((operation, token, device.start(), device.byte_len())),
            Captured::Delivered { .. } => None,
        })
        .collect()
}

/// One whole read with a refresh drawn at every read: the device takes one write behind the read's command, of the bytes that command read at the place it read them from, and the media holds the bytes it held. A refresh that wrote another range, other bytes or a part of the command fails the range, the length or the media's comparison; a volume that never took the switch sends no write, as the second half holds.
#[test]
fn a_whole_read_the_draw_picks_writes_the_bytes_it_verified_back_where_it_read_them() {
    for every in [1, 0] {
        let storage = wide_over(2, 8, 64);
        let buffers = arena();
        let store = media(MEDIA);
        let mut dev = Device::over(&storage, &buffers, store.clone());
        let payload = bytes(PAYLOAD, 1);
        let lease = published(
            &storage,
            &mut dev,
            &super::super::publish_tests::key(1),
            5,
            &payload,
        );
        let slot = lease.id().slot_index();
        let locator = storage.live_pool().unwrap().records()[slot].locator();
        let at = device_byte(&storage, locator);
        dev.volume.refresh_every(every);
        let before = store.borrow().clone();
        dev.control.clear_capture();
        let held = refs(&storage, slot);
        let fills = dev.volume.report().writes_submitted;

        assert_eq!(dev.read(&lease), payload, "every {every}");
        settle(&mut dev.volume, &dev.control);

        let sent = commands(&dev);
        let report = dev.volume.report();
        let reads: Vec<_> = (sent.iter())
            .filter(|command| command.0 == Operation::Read)
            .collect();
        let writes: Vec<_> = (sent.iter())
            .filter(|command| command.0 == Operation::Write)
            .collect();
        let [read] = reads.as_slice() else {
            panic!("premise: the object reads with one command: {sent:?}");
        };
        assert_eq!(read.2, at as u64, "premise: the read starts at the record");
        assert!(
            u64::from(read.3) >= PAYLOAD as u64 && read.3 <= BUFFER,
            "premise: one command carries the record: {read:?}"
        );
        if every == 0 {
            assert!(writes.is_empty(), "no switch, no write: {sent:?}");
            assert_eq!(
                (
                    report.refresh_sent,
                    report.refresh_ended,
                    report.refresh_skipped
                ),
                (0, 0, 0)
            );
        } else {
            let [write] = writes.as_slice() else {
                panic!("one refresh write behind the read: {sent:?}");
            };
            assert_eq!(
                (write.2, write.3),
                (read.2, read.3),
                "the write covers the bytes the read's command read"
            );
            assert_eq!(
                (
                    report.refresh_sent,
                    report.refresh_ended,
                    report.refresh_failed
                ),
                (1, 1, 0)
            );
        }
        assert_eq!(
            *store.borrow(),
            before,
            "every {every}: the media holds the bytes it held"
        );
        assert_eq!(
            refs(&storage, slot),
            held,
            "every {every}: the read's right and the refresh's are both back"
        );
        assert_eq!(report.writes_submitted, fills, "no fill's counter moved");
        assert_eq!(
            dev.read(&lease),
            payload,
            "every {every}: the object reads on"
        );
        settle(&mut dev.volume, &dev.control);
        drop(lease);
    }
}

/// REFRESH-RIGHT: with the refresh write held at the device, its read ended and its object invalidated, the refresh's right alone keeps the retired slot held through grace and service, so no reservation takes a unit of the extent under the write; the write's terminal releases the right, and service then returns the slot. A refresh that took no right leaves the count at zero behind the read's end, and the slot `Free` with the write still at the device.
#[test]
fn a_refresh_keeps_its_object_s_extent_until_its_write_ends() {
    let storage = wide_over(2, 8, 16);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(PAYLOAD, 2);
    let k: Key = super::super::publish_tests::key(2);
    let lease = published(&storage, &mut dev, &k, 5, &payload);
    let slot = lease.id().slot_index();
    let locator = storage.live_pool().unwrap().records()[slot].locator();
    dev.volume.refresh_every(1);
    dev.control.clear_capture();
    assert_eq!(refs(&storage, slot), 2, "anchor and the publisher's right");

    // The read takes over the lease's right. Its `Done` and the refresh's submit come in one poll, so the write is held ahead of the device's next turn.
    let op = dev.volume.read(lease, u64::MAX).unwrap();
    let mut out = Vec::with_capacity(8);
    let mut status = None;
    for _ in 0..8 {
        step(&mut dev.volume, &dev.control, &mut out);
        for event in out.drain(..) {
            if let ReadEvent::Done {
                op: of,
                status: ended,
                ..
            } = event
            {
                assert_eq!(of, op);
                status = Some(ended);
            }
        }
        if status.is_some() {
            break;
        }
    }
    assert_eq!(status, Some(ReadStatus::Complete));
    let sent = commands(&dev);
    let Some(&(_, write, _, _)) = (sent.iter()).find(|command| command.0 == Operation::Write)
    else {
        panic!("premise: the read's poll submitted the refresh: {sent:?}");
    };
    assert!(
        dev.control.try_hold(write).is_ok(),
        "premise: the refresh write is still at the device"
    );
    assert_eq!(
        refs(&storage, slot),
        2,
        "the anchor and the refresh's right, with the read's released at its end"
    );
    // A read of the same units beside the outstanding write verifies and delivers the object's bytes; the switch goes off first, so this read sends no second write, and the write that is out keeps its right.
    dev.volume.refresh_every(0);
    let mut reader = storage.register().unwrap();
    let beside = dev
        .volume
        .read_key(&mut reader, &k, RETRIES, &mut budget(), u64::MAX)
        .unwrap();
    let delivered = drive(&mut dev.volume, &dev.control, beside);
    assert_eq!(delivered.status, ReadStatus::Complete);
    assert_eq!(delivered.bytes, payload);
    drop(reader);
    assert_eq!(dev.volume.report().refresh_sent, 1);
    assert_eq!(
        refs(&storage, slot),
        2,
        "the anchor and the refresh's right"
    );

    invalidate(&storage, &k).unwrap();
    drain(&storage);
    assert_eq!(
        refs(&storage, slot),
        1,
        "the anchor is released; the refresh's right remains"
    );
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).unwrap().0,
        SlotState::Retired
    );
    let (others, _) = reserve_until_refused(&storage);
    assert!(!others.is_empty(), "the overlap check saw a reservation");
    for other in &others {
        let at = other.locator();
        let overlap = at.start_unit() < locator.start_unit() + u64::from(locator.len_units())
            && locator.start_unit() < at.start_unit() + u64::from(at.len_units());
        assert!(
            !overlap,
            "a reservation reused the extent under a refresh write"
        );
    }
    drop(others);

    dev.control.release(write);
    settle(&mut dev.volume, &dev.control);
    let report = dev.volume.report();
    assert_eq!((report.refresh_sent, report.refresh_ended), (1, 1));
    assert_eq!(refs(&storage, slot), 0, "released at the write's terminal");
    drain(&storage);
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).unwrap().0,
        SlotState::Free
    );
}

/// REFRESH-VERIFIED: a read whose second chunk fails its checksum hands off its first chunk, ends `ChunkMismatch` and sends no write, though the volume picked it and took its buffer at the command's terminal: the device keeps the bytes it held, the damaged one among them. The buffer is back in its pool: with all but one of the pool's buffers held, the next object's read still sends its refresh. A refresh sent for every picked read that handed off a chunk writes the damaged command back and counts one refresh at the first reading.
#[test]
fn a_read_that_fails_its_check_sends_no_refresh() {
    /// Bytes of a payload whose record fills two chunks of one command.
    const TWO_CHUNKS: usize = 12_000;
    let storage = wide_over(2, 8, 64);
    let buffers = arena();
    let store = media(MEDIA);
    let mut dev = Device::over(&storage, &buffers, store.clone());
    let payload = bytes(TWO_CHUNKS, 3);
    let k = super::super::publish_tests::key(3);
    let lease = published(&storage, &mut dev, &k, 5, &payload);
    let slot = lease.id().slot_index();
    let locator = storage.live_pool().unwrap().records()[slot].locator();
    let at = device_byte(&storage, locator);
    store.borrow_mut()[at + 10_000] ^= 1;
    let damaged = store.borrow().clone();
    dev.volume.refresh_every(1);
    dev.control.clear_capture();

    let delivered = read_back(&mut dev.volume, &dev.control, &lease);
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        delivered.status,
        ReadStatus::ChunkMismatch { index: 1 },
        "premise: the damaged byte fails the second chunk"
    );
    assert!(
        !delivered.bytes.is_empty() && payload.starts_with(&delivered.bytes),
        "premise: the first chunk was handed off"
    );
    let sent = commands(&dev);
    assert_eq!(
        sent.len(),
        1,
        "premise: one command carries the record: {sent:?}"
    );
    assert!(
        sent.iter().all(|command| command.0 == Operation::Read),
        "no write behind a read that failed its check: {sent:?}"
    );
    let report = dev.volume.report();
    assert_eq!((report.refresh_sent, report.refresh_skipped), (0, 0));
    assert_eq!(
        *store.borrow(),
        damaged,
        "the media holds the bytes it held"
    );

    let sound = bytes(PAYLOAD, 4);
    let other = published(
        &storage,
        &mut dev,
        &super::super::publish_tests::key(4),
        5,
        &sound,
    );
    let held: Vec<_> = (0..3)
        .map(|_| dev.volume.acquire_write_buffer().unwrap())
        .collect();
    assert_eq!(dev.read(&other), sound);
    settle(&mut dev.volume, &dev.control);
    assert_eq!(dev.volume.report().refresh_sent, 1);
    drop(held);
}

/// Under the count, a slot's reads are those of the object it holds: two reads of one object and then two of the object that takes its slot send no write at a count of three, and the second object's third read sends one. A count kept by the slot alone picks the second object's first read.
#[test]
fn a_slot_s_count_starts_again_with_its_next_object() {
    let storage = wide_over(2, 8, 64);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    dev.volume.refresh_counted(3);
    let first = bytes(PAYLOAD, 5);
    let k: Key = super::super::publish_tests::key(5);
    let lease = published(&storage, &mut dev, &k, 5, &first);
    let slot = lease.id().slot_index();
    for _ in 0..2 {
        assert_eq!(dev.read(&lease), first);
        settle(&mut dev.volume, &dev.control);
    }
    assert_eq!(dev.volume.report().refresh_sent, 0, "two reads of three");
    drop(lease);
    invalidate(&storage, &k).unwrap();
    drain(&storage);
    service(&storage);
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).unwrap().0,
        SlotState::Free,
        "premise: the first object's slot returned"
    );

    // Objects published until one takes the first object's slot: the others stay resident, so the slot is the last one free at the latest.
    let second = bytes(PAYLOAD, 6);
    let mut n = 6;
    let lease = loop {
        let k = super::super::publish_tests::key(n);
        let lease = published(&storage, &mut dev, &k, 5, &second);
        service(&storage);
        if lease.id().slot_index() == slot {
            break lease;
        }
        n += 1;
        assert!(n < 14, "premise: an object takes the first one's slot");
    };
    for read in 1..=3 {
        assert_eq!(dev.read(&lease), second);
        settle(&mut dev.volume, &dev.control);
        assert_eq!(
            dev.volume.report().refresh_sent,
            u64::from(read == 3),
            "read {read} of the second object"
        );
    }
}

/// Reads of one place past which the sizing guide's drives began to read more slowly: "50 to 60 reads of the entire volume" on the first of them.
const LIMIT: u32 = 50;

const OBJECTS: usize = 96;

const READS: usize = 48_000;

/// A storage of `objects` object slots over `units` payload units, with `wide_config`'s caps.
fn storage_of(objects: usize, units: usize) -> Storage<TestPlatform> {
    let config = StorageConfig {
        volume: crate::storage::test_volume(units * IO_UNIT, objects),
        ..wide_config(8, units)
    };
    let (fill_records, limits) = ([2], [objects]);
    let index = IndexConfig {
        fills: &fill_records,
        ..index_config(&limits, (1, 1), 1)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

fn key_of(object: usize) -> Key {
    let mut key = [0u8; 32];
    key[..8].copy_from_slice(&(object as u64 + 1).to_le_bytes());
    key[31] = (object as u8).wrapping_mul(7);
    key
}

/// The order a stream reads its objects in.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stream {
    /// Every object in turn, again and again: the whole volume read over and over, as the sizing guide's drives were.
    Scan,
    /// Each read of an object drawn evenly.
    Even,
    /// Each read of the object of rank `r` with weight `1 / (r + 1)`.
    Zipf,
}

impl Stream {
    fn object(self, at: usize, words: &mut SplitMix64, cumulative: &[f64]) -> usize {
        match self {
            Self::Scan => at % OBJECTS,
            Self::Even => (words.next_u64() % OBJECTS as u64) as usize,
            Self::Zipf => {
                let total = cumulative[OBJECTS - 1];
                let draw = (words.next_u64() >> 11) as f64 / (1u64 << 53) as f64 * total;
                cumulative
                    .partition_point(|sum| *sum <= draw)
                    .min(OBJECTS - 1)
            }
        }
    }
}

/// What the device's own commands leave standing: for each unit of the device, the read commands that covered it since a write command last did.
struct Places {
    since: Vec<u32>,
    reads: u64,
    /// Read commands that covered a unit which [`LIMIT`] reads or more had covered since its last write.
    past: u64,
    read_bytes: u64,
    writes: u64,
    written_bytes: u64,
}

impl Places {
    fn new() -> Self {
        Self {
            since: vec![0; MEDIA as usize / IO_UNIT],
            reads: 0,
            past: 0,
            read_bytes: 0,
            writes: 0,
            written_bytes: 0,
        }
    }

    /// Counts the commands the device accepted since the last call and empties its capture.
    fn take(&mut self, dev: &Device<'_, '_>) {
        for (operation, _, start, len) in commands(dev) {
            let first = (start / IO_UNIT as u64) as usize;
            let end = (start + u64::from(len)).div_ceil(IO_UNIT as u64) as usize;
            match operation {
                Operation::Read => {
                    let most = self.since[first..end].iter().copied().max().unwrap_or(0);
                    self.reads += 1;
                    self.read_bytes += u64::from(len);
                    self.past += u64::from(most >= LIMIT);
                    for count in &mut self.since[first..end] {
                        *count += 1;
                    }
                }
                Operation::Write => {
                    self.writes += 1;
                    self.written_bytes += u64::from(len);
                    self.since[first..end].fill(0);
                }
            }
        }
        dev.control.clear_capture();
    }
}

/// Which whole reads a run refreshes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Rule {
    Off,
    /// [`Volume::refresh_every`](super::Volume::refresh_every).
    Draw(u32),
    /// [`Volume::refresh_counted`](super::Volume::refresh_counted).
    Count(u32),
}

/// One run: [`OBJECTS`] objects published, then [`READS`] key reads in `stream`'s order under `seed`, each held to its object's bytes, refreshed by `rule`. Returns the places' counts.
fn run(stream: Stream, seed: u64, rule: Rule) -> Places {
    let storage = storage_of(OBJECTS, 3 * OBJECTS);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payloads: Vec<Vec<u8>> = (0..OBJECTS)
        .map(|object| bytes(PAYLOAD, 100 + object as u64))
        .collect();
    for (object, payload) in payloads.iter().enumerate() {
        drop(published(&storage, &mut dev, &key_of(object), 5, payload));
        service(&storage);
    }
    settle(&mut dev.volume, &dev.control);
    let cumulative: Vec<f64> = (0..OBJECTS)
        .scan(0.0, |sum, rank| {
            *sum += 1.0 / (rank + 1) as f64;
            Some(*sum)
        })
        .collect();
    let mut words = SplitMix64::new(seed);
    let mut places = Places::new();
    let mut reader = storage.register().unwrap();
    match rule {
        Rule::Off => {}
        Rule::Draw(every) => dev.volume.refresh_every(every),
        Rule::Count(every) => dev.volume.refresh_counted(every),
    }
    dev.control.clear_capture();
    let fills = dev.volume.report().writes_submitted;
    for at in 0..READS {
        let object = stream.object(at, &mut words, &cumulative);
        let op = dev
            .volume
            .read_key(
                &mut reader,
                &key_of(object),
                RETRIES,
                &mut budget(),
                u64::MAX,
            )
            .unwrap();
        let delivered = drive(&mut dev.volume, &dev.control, op);
        assert_eq!(delivered.status, ReadStatus::Complete, "read {at}");
        assert!(delivered.bytes == payloads[object], "read {at} of {object}");
        places.take(&dev);
    }
    settle(&mut dev.volume, &dev.control);
    places.take(&dev);
    let report = dev.volume.report();
    assert_eq!(places.reads, READS as u64, "premise: one command a read");
    assert_eq!(
        (
            report.refresh_sent,
            report.refresh_ended,
            report.refresh_failed
        ),
        (places.writes, places.writes, 0),
        "every write of the run is a refresh that ended"
    );
    assert_eq!(report.writes_submitted, fills, "no fill's counter moved");
    places
}

/// What a stream of reads leaves standing with and without the refresh, on the simulated device: the share of read commands that land on a unit read [`LIMIT`] times or more since it was written, and the write bytes the refresh adds for each read byte. Without the switch every read behind an object's first fifty lands past the limit and the device takes no write. A draw of one read in 16 leaves under a twelfth of the reads past it for a sixteenth of the read bytes written again, and a count of 50 leaves none for a fiftieth. A refresh that picked by a fixed period of the volume's reads would leave the scan's objects that the period skips unwritten, and one that wrote elsewhere would lower no count.
#[test]
fn a_stream_s_reads_land_on_units_written_since_their_last_fifty_reads() {
    let rules = [
        Rule::Off,
        Rule::Draw(16),
        Rule::Draw(21),
        Rule::Draw(32),
        Rule::Count(50),
        Rule::Count(32),
    ];
    for stream in [Stream::Scan, Stream::Even, Stream::Zipf] {
        for seed in 1..=3 {
            let mut line = format!("{stream:?} seed {seed}:");
            for rule in rules {
                let places = run(stream, seed, rule);
                let past = places.past as f64 / places.reads as f64;
                let written = places.written_bytes as f64 / places.read_bytes as f64;
                line += &format!(
                    " | {rule:?}: past {past:.4} written {written:.4} writes {}",
                    places.writes
                );
                let at = format!("{stream:?} seed {seed} {rule:?}: past {past} written {written}");
                match rule {
                    Rule::Off => {
                        assert_eq!(places.writes, 0, "{at}");
                        assert_eq!(
                            places.past,
                            (READS - OBJECTS * LIMIT as usize) as u64,
                            "premise: every object is read past the limit: {at}"
                        );
                    }
                    Rule::Draw(16) => {
                        assert!(past < 1.0 / 12.0, "{at}");
                        assert!((written - 1.0 / 16.0).abs() < 1.0 / 64.0, "{at}");
                    }
                    Rule::Draw(every) => {
                        assert!(past < 0.3 && written < 1.25 / f64::from(every), "{at}");
                    }
                    Rule::Count(every) => {
                        assert_eq!(places.past, 0, "{at}");
                        assert!(
                            written <= 1.0 / f64::from(every) && written > 0.8 / f64::from(every),
                            "{at}"
                        );
                    }
                }
            }
            println!("{line}");
        }
    }
}

use super::budget::WorkBudget;
use super::device::identify_fixture::{EBS, Fields, facts_sized};
use super::device::sim::{Captured, Fault, SimControl};
use super::device::{AttachFacts, AttachShape, CommandToken, DeviceStatus, Operation};
use super::hit_tests::published;
use super::lookup::LookupError;
use super::lookup_tests::lookup;
use super::maintain::{MaintainDue, MaintainReport, Maintained};
use super::maintain_tests::{generous, storage_arena, watermarks};
use super::owner::Storage;
use super::owner_fixture::{held_units, invalidate, write_holds};
use super::publish_tests::{TRIES, budget, key};
use super::record::HeaderMismatch;
use super::seeded::SplitMix64;
use super::test_platform::TestPlatform;
use super::volume_fixture::{
    BUFFER, DEPTH, Device, MEDIA, OfKind, arena, attach_sized, device_byte, settle, step,
};
use super::writable_tests::{bytes, try_reserve_at, wide_config, wide_from};
use super::{ReadEvent, ReadStatus};
use crate::bind::DeviceKind;
use crate::sim::round::{Act, Actor, round};

const PAYLOAD: usize = 3 * 8192 + 100;

pub(crate) const UNRECOVERED: DeviceStatus = DeviceStatus::Nvme((2 << 9) | (0x81 << 1));

fn of_kind(facts: &mut AttachFacts, kind: DeviceKind) {
    (facts.kind, facts.read_share) = (kind, AttachShape::facts(kind).read_share);
}

pub(crate) fn held(kind: DeviceKind) -> Option<OfKind> {
    let set: Option<fn(&mut AttachFacts)> = match kind {
        DeviceKind::Ebs => None,
        DeviceKind::Nvme => Some(|facts| of_kind(facts, DeviceKind::Nvme)),
        DeviceKind::Hdd => Some(|facts| of_kind(facts, DeviceKind::Hdd)),
    };
    set.map(OfKind::hold)
}

pub(super) fn storage() -> Storage<TestPlatform> {
    let mut config = wide_config(8, 128);
    config.volume.maintenance = Some(watermarks(64, 1));
    wide_from(2, &config)
}

fn maintain(storage: &Storage<TestPlatform>) -> MaintainReport {
    match storage.maintain(&mut generous()) {
        Ok(Maintained::Open(report)) => report,
        other => panic!("expected an open report, got {other:?}"),
    }
}

pub(crate) fn reads(control: &SimControl) -> Vec<CommandToken> {
    use super::device::sim::Event;
    (control.events().iter())
        .filter_map(|event| match event {
            Event::Submitted(token, Operation::Read) => Some(*token),
            _ => None,
        })
        .collect()
}

pub(crate) fn run(
    dev: &mut Device<'_, '_>,
    from: usize,
    fault: impl Fn(usize) -> Option<Fault>,
) -> Vec<ReadStatus> {
    run_apart(dev, from, fault, None).0
}

fn run_at(
    dev: &mut Device<'_, '_>,
    from: usize,
    fault: impl Fn(usize) -> Option<Fault>,
    now: u64,
) -> Vec<ReadStatus> {
    run_from(dev, from, fault, None, now).0
}

fn apart(dev: &mut Device<'_, '_>) -> super::HitTaker {
    let mut budget = super::EngineBudget::new(1 << 20);
    let takers = dev.volume.check_hits_apart(1, &mut budget);
    (takers.expect("the volume gives its takers").pop()).expect("one thread's taker")
}

fn run_apart(
    dev: &mut Device<'_, '_>,
    from: usize,
    fault: impl Fn(usize) -> Option<Fault>,
    taker: Option<&mut super::HitTaker>,
) -> (Vec<ReadStatus>, usize) {
    run_from(dev, from, fault, taker, 0)
}

fn run_from(
    dev: &mut Device<'_, '_>,
    from: usize,
    fault: impl Fn(usize) -> Option<Fault>,
    mut taker: Option<&mut super::HitTaker>,
    now: u64,
) -> (Vec<ReadStatus>, usize) {
    let mut out = Vec::with_capacity(16);
    let mut ends = Vec::new();
    let mut seen = from;
    let mut taken = 0;
    for _ in 0..64 {
        let tokens = reads(&dev.control);
        for (at, token) in tokens.iter().enumerate().skip(seen) {
            if let Some(fault) = fault(at - from) {
                dev.control.fault(*token, fault);
            }
        }
        seen = tokens.len();
        let mut tick = || dev.control.tick(64);
        let mut poll = || {
            let _ = dev.volume.poll_storage(now, &mut out);
        };
        round(&mut [
            Act::new(Actor::Disk(0), &mut tick),
            Act::new(Actor::Volume(0), &mut poll),
        ]);
        if let Some(taker) = taker.as_deref_mut() {
            while taker.take_one() {
                taken += 1;
            }
        }
        ends.extend(out.drain(..).filter_map(|event| match event {
            ReadEvent::Done { status, .. } => Some(status),
            ReadEvent::Chunk { .. } => None,
        }));
        let quiet = dev.control.outstanding() == 0 && dev.volume.hit_jobs_out() == 0;
        if quiet && reads(&dev.control).len() == seen {
            break;
        }
    }
    (ends, taken)
}

fn missing(storage: &Storage<TestPlatform>, n: u8) -> bool {
    let mut reader = storage.register().unwrap();
    matches!(lookup(&mut reader, &key(n), 3), Err(LookupError::Missing))
}

pub(crate) fn start(storage: &Storage<TestPlatform>, slot: usize) -> u64 {
    device_byte(
        storage,
        storage.live_pool().unwrap().records()[slot].locator(),
    ) as u64
}

#[test]
fn an_object_whose_command_fails_twice_on_a_one_copy_kind_leaves_and_its_units_are_held() {
    let kinds = [DeviceKind::Nvme, DeviceKind::Hdd];
    for (kind, thread) in kinds
        .into_iter()
        .flat_map(|kind| [(kind, false), (kind, true)])
    {
        for failures in [2, 1] {
            let storage = storage();
            let buffers = arena();
            let _kind = held(kind);
            let mut dev = Device::new(&storage, &buffers);
            let mut taker = thread.then(|| apart(&mut dev));
            let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
            let other = published(&storage, &mut dev, &key(2), 0, &bytes(PAYLOAD, 2));
            let extent = held_units(&storage, lease.id());
            let from = reads(&dev.control).len();
            dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
            let failing = |at| (at < failures).then_some(Fault::Status(UNRECOVERED));
            let (ends, _) = run_apart(&mut dev, from, failing, taker.as_mut());
            assert_eq!(
                ends,
                [ReadStatus::DeviceError],
                "{kind} {failures} {thread}"
            );
            assert_eq!(
                reads(&dev.control).len() - from,
                2,
                "{kind} {failures} {thread}"
            );
            assert_eq!(dev.volume.report().read_errors, failures as u64);
            drop(lease);
            let report = maintain(&storage);
            let left = failures == 2;
            assert_eq!(
                report.evicted,
                usize::from(left),
                "{kind} {failures} {thread}"
            );
            assert_eq!(missing(&storage, 1), left, "{kind} {failures} {thread}");
            assert!(!missing(&storage, 2), "{kind} {failures} {thread}");
            if !thread {
                assert_eq!(dev.read(&other), bytes(PAYLOAD, 2), "{kind} {failures}");
            }
            settle(&mut dev.volume, &dev.control);
            for _ in 0..8 {
                maintain(&storage);
            }
            let (holds, units) = write_holds(&storage);
            if left {
                assert_eq!(holds.len(), 1, "{kind}");
                let (start, len) = holds[0];
                assert!(
                    extent.0 <= start && start + len <= extent.0 + u64::from(extent.1),
                    "{kind}: the hold {holds:?} lies in the extent {extent:?}"
                );
                assert_eq!(units, len);
            } else {
                assert_eq!((holds, units), (Vec::new(), 0), "{kind}");
            }
            drop(other);
            settle(&mut dev.volume, &dev.control);
        }
    }
}

#[test]
fn a_place_the_device_named_unreadable_twice_stays_taken_behind_a_full_hold_set_and_stops_no_fill()
{
    use super::extent::HOLD_LIMIT;
    use super::owner_fixture::fill_holds;
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    let free = storage
        .domain_report()
        .expect("a watched storage")
        .free_units;
    let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
    let extent = held_units(&storage, lease.id());
    fill_holds(&storage, HOLD_LIMIT);
    let from = reads(&dev.control).len();
    dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let ends = run(&mut dev, from, |at| {
        (at < 2).then_some(Fault::Status(UNRECOVERED))
    });
    assert_eq!(ends, [ReadStatus::DeviceError], "premise");
    drop(lease);
    for _ in 0..8 {
        maintain(&storage);
        settle(&mut dev.volume, &dev.control);
    }
    assert!(missing(&storage, 1), "premise: the object left");
    let report = storage.pool_report().expect("a live storage");
    assert_eq!((report.holds_refused, report.kept_units), (0, 0));
    let read = storage.domain_report().expect("a watched storage");
    assert_eq!(
        read.free_units,
        free - u64::from(extent.1),
        "the place stays taken"
    );
    let next = published(&storage, &mut dev, &key(2), 0, &bytes(PAYLOAD, 2));
    let (start, len) = held_units(&storage, next.id());
    assert!(
        start + u64::from(len) <= extent.0 || extent.0 + u64::from(extent.1) <= start,
        "the next fill at {start} of {len} units lies apart from the place {extent:?}"
    );
    assert_eq!(dev.read(&next), bytes(PAYLOAD, 2));
}

/// The NVMe generic statuses Data Transfer Error (0x04) and Namespace Not Ready (0x82).
const OF_THE_PATH: [DeviceStatus; 2] =
    [DeviceStatus::Nvme(0x04 << 1), DeviceStatus::Nvme(0x82 << 1)];

const TICK: u64 = 1 << 20;

#[test]
fn a_place_that_fails_gets_with_a_status_of_the_path_four_ticks_apart_loses_its_object() {
    for status in OF_THE_PATH {
        let storage = storage();
        let buffers = arena();
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        let extent = {
            let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
            held_units(&storage, lease.id())
        };
        let free = storage
            .domain_report()
            .expect("a watched storage")
            .free_units;
        let mut reader = storage.register().unwrap();
        let mut commands = 0;
        for (get, now) in [0, 4 * TICK - 1, 4 * TICK].into_iter().enumerate() {
            let lease = lookup(&mut reader, &key(1), 3).unwrap_or_else(|refused| {
                panic!("{status:?}: the GET at {now} finds the object: {refused:?}")
            });
            let from = reads(&dev.control).len();
            dev.volume.read(lease, u64::MAX).unwrap();
            let ends = run_at(&mut dev, from, |_| Some(Fault::Status(status)), now);
            assert_eq!(ends, [ReadStatus::DeviceError], "{status:?}: {now}");
            commands += reads(&dev.control).len() - from;
            let mut evicted = 0;
            for _ in 0..8 {
                evicted += maintain(&storage).evicted;
                settle(&mut dev.volume, &dev.control);
            }
            assert_eq!(evicted, usize::from(get == 2), "{status:?}: {now}");
        }
        assert_eq!(commands, 6, "{status:?}: two commands a GET");
        assert!(missing(&storage, 1), "{status:?}: the object left");
        assert_eq!(write_holds(&storage), (Vec::new(), 0), "{status:?}");
        let report = storage.pool_report().expect("a live storage");
        assert_eq!(
            (report.holds_refused, report.kept_units),
            (0, 0),
            "{status:?}"
        );
        let read = storage.domain_report().expect("a watched storage");
        assert_eq!(
            read.free_units,
            free + u64::from(extent.1),
            "{status:?}: the place is free again"
        );
    }
}

#[test]
fn an_object_read_thirty_times_inside_four_ticks_of_a_fault_of_the_path_stays_in_its_place() {
    for status in OF_THE_PATH {
        let storage = storage();
        let buffers = arena();
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        let extent = {
            let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
            held_units(&storage, lease.id())
        };
        let mut reader = storage.register().unwrap();
        let before = reads(&dev.control).len();
        for get in 0..30 {
            let now = get * (4 * TICK - 1) / 29;
            let lease = lookup(&mut reader, &key(1), 3).unwrap_or_else(|refused| {
                panic!("{status:?}: the GET at {now} finds the object: {refused:?}")
            });
            let from = reads(&dev.control).len();
            dev.volume.read(lease, u64::MAX).unwrap();
            let ends = run_at(&mut dev, from, |_| Some(Fault::Status(status)), now);
            assert_eq!(ends, [ReadStatus::DeviceError], "{status:?}: {now}");
            for _ in 0..8 {
                assert_eq!(maintain(&storage).evicted, 0, "{status:?}: {now}");
                settle(&mut dev.volume, &dev.control);
            }
        }
        assert_eq!(
            reads(&dev.control).len() - before,
            60,
            "{status:?}: two commands a GET"
        );
        assert_eq!(dev.volume.report().read_errors, 60, "{status:?}");
        assert_eq!(write_holds(&storage), (Vec::new(), 0), "{status:?}");
        let lease = lookup(&mut reader, &key(1), 3).expect("the object stays");
        assert_eq!(held_units(&storage, lease.id()), extent, "{status:?}");
        assert_eq!(
            dev.read(&lease),
            bytes(PAYLOAD, 1),
            "{status:?}: read whole behind the fault, with no fill"
        );
    }
}

#[test]
fn unreadable_places_past_a_sixteenth_of_the_payload_count_as_refused_holds_and_fills_go_on() {
    use super::extent::HOLD_LIMIT;
    use super::owner_fixture::fill_holds;
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    let free = storage
        .domain_report()
        .expect("a watched storage")
        .free_units;
    assert_eq!(free, 128, "premise: a sixteenth of the payload is 8 units");
    fill_holds(&storage, HOLD_LIMIT);
    for n in 1..=10_u8 {
        let refused = u64::from(n.saturating_sub(8));
        let lease = published(&storage, &mut dev, &key(n), 0, &bytes(100, u64::from(n)));
        let units = held_units(&storage, lease.id()).1;
        assert_eq!(units, 1, "premise: place {n} is one unit");
        let from = reads(&dev.control).len();
        dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let ends = run(&mut dev, from, |at| {
            (at < 2).then_some(Fault::Status(UNRECOVERED))
        });
        assert_eq!(ends, [ReadStatus::DeviceError], "premise");
        drop(lease);
        for _ in 0..8 {
            maintain(&storage);
            settle(&mut dev.volume, &dev.control);
        }
        assert!(missing(&storage, n), "premise: object {n} left");
        let report = storage.pool_report().expect("a live storage");
        assert_eq!(
            (report.holds_refused, report.kept_units),
            (refused, 0),
            "{n} kept units"
        );
        let read = storage.domain_report().expect("a watched storage");
        assert_eq!(read.free_units, free - u64::from(n), "{n}");
    }
    let next = published(&storage, &mut dev, &key(11), 0, &bytes(PAYLOAD, 11));
    assert_eq!(dev.read(&next), bytes(PAYLOAD, 11), "fills go on");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrong {
    Chunk,
    Header,
    Once,
    OtherKey,
}

#[test]
fn a_mismatch_that_a_second_read_repeats_removes_the_object_and_one_it_does_not_repeat_keeps_it() {
    let kinds = [DeviceKind::Nvme, DeviceKind::Hdd, DeviceKind::Ebs];
    let wrongs = [Wrong::Chunk, Wrong::Header, Wrong::Once, Wrong::OtherKey];
    for (kind, wrong, thread) in kinds.into_iter().flat_map(|kind| {
        wrongs
            .into_iter()
            .flat_map(move |wrong| [(kind, wrong, false), (kind, wrong, true)])
    }) {
        let storage = storage();
        let buffers = arena();
        let _kind = held(kind);
        let mut dev = Device::new(&storage, &buffers);
        let mut taker = thread.then(|| apart(&mut dev));
        let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
        let other = published(&storage, &mut dev, &key(2), 0, &bytes(PAYLOAD, 2));
        let base = start(&storage, lease.id().slot_index());
        let source = start(&storage, other.id().slot_index());
        let layout = storage.record.layout(0, PAYLOAD as u32);
        let second = layout.chunk(1).unwrap();
        match wrong {
            Wrong::Chunk => {
                dev.control.damage(
                    base + layout.header_bytes() as u64 + second.start + 512,
                    512,
                );
            }
            Wrong::Header => {
                dev.control.damage(base, 512);
            }
            Wrong::Once | Wrong::OtherKey => {}
        }
        let from = reads(&dev.control).len();
        dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let faulted = |at| match wrong {
            Wrong::Once if at == 0 => Some(Fault::CorruptSuccess),
            Wrong::OtherKey => Some(Fault::MisdirectedRead { source }),
            _ => None,
        };
        let (ends, taken) = run_apart(&mut dev, from, faulted, taker.as_mut());
        let (commands, left) = match wrong {
            Wrong::Chunk => {
                assert_eq!(ends, [ReadStatus::ChunkMismatch { index: 1 }], "{thread}");
                assert_eq!(
                    taken > 0,
                    thread,
                    "the checking thread made the sums of the first read's chunks: {taken}"
                );
                (2, true)
            }
            Wrong::Header | Wrong::Once => {
                assert!(
                    matches!(ends[..], [ReadStatus::HeaderMismatch(found)] if found != HeaderMismatch::Key),
                    "{wrong:?}: {ends:?}"
                );
                (2, wrong == Wrong::Header)
            }
            Wrong::OtherKey => {
                assert_eq!(ends, [ReadStatus::HeaderMismatch(HeaderMismatch::Key)]);
                (1, false)
            }
        };
        assert_eq!(
            reads(&dev.control).len() - from,
            commands,
            "{kind} {wrong:?} {thread}"
        );
        assert_eq!(
            dev.volume.report().read_errors,
            0,
            "{kind} {wrong:?} {thread}"
        );
        drop(lease);
        let evicted = maintain(&storage).evicted;
        assert_eq!(evicted, usize::from(left), "{kind} {wrong:?} {thread}");
        assert_eq!(missing(&storage, 1), left, "{kind} {wrong:?} {thread}");
        assert!(!missing(&storage, 2), "{kind} {wrong:?} {thread}");
        drop(other);
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn on_ebs_a_spell_of_failed_reads_removes_nothing_and_a_damaged_read_behind_it_is_read_twice() {
    let storage = storage();
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
    let from = reads(&dev.control).len();
    for spell in 1..=4 {
        let before = reads(&dev.control).len();
        dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let ends = run(&mut dev, before, |_| Some(Fault::Status(UNRECOVERED)));
        assert_eq!(ends, [ReadStatus::DeviceError], "{spell}");
        assert_eq!(maintain(&storage).evicted, 0, "{spell}");
    }
    dev.control
        .damage(start(&storage, lease.id().slot_index()), 512);
    let before = reads(&dev.control).len();
    dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let ends = run(&mut dev, before, |_| None);
    assert!(
        matches!(ends[..], [ReadStatus::HeaderMismatch(_)]),
        "{ends:?}"
    );
    assert_eq!(reads(&dev.control).len() - from, 6);
    assert_eq!(dev.volume.report().read_errors, 4);
    drop(lease);
    assert_eq!(maintain(&storage).evicted, 1);
    assert!(missing(&storage, 1));
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn an_older_versions_second_failed_read_leaves_the_newer_fill_of_its_key_in_place() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    let older = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
    let extent = held_units(&storage, older.id());
    let from = reads(&dev.control).len();
    dev.volume.read(older.duplicate(), u64::MAX).unwrap();
    let ends = run(&mut dev, from, |_| Some(Fault::Status(UNRECOVERED)));
    assert_eq!(ends, [ReadStatus::DeviceError]);
    let pending = storage.live_pool().unwrap().failed_writes.leaving(0);
    let named = (older.id().slot_index(), older.id().incarnation());
    assert_eq!(pending.map(|(_, _, slot, low)| (slot, low)), Some(named));
    let newer = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 9));
    assert_ne!(newer.id(), older.id());
    drop(older);
    assert_eq!(maintain(&storage).evicted, 0);
    assert_eq!(storage.live_pool().unwrap().failed_writes.leaving(0), None);
    let mut reader = storage.register().unwrap();
    let found = lookup(&mut reader, &key(1), 3).unwrap();
    assert_eq!(found.id(), newer.id());
    assert_eq!(dev.read(&found), bytes(PAYLOAD, 9));
    drop((found, newer));
    settle(&mut dev.volume, &dev.control);
    for _ in 0..8 {
        maintain(&storage);
    }
    let (holds, _) = write_holds(&storage);
    assert_eq!(holds.len(), 1);
    assert!(extent.0 <= holds[0].0 && holds[0].0 + holds[0].1 <= extent.0 + u64::from(extent.1));
    assert!(!missing(&storage, 1));
}

struct Pool {
    gets: u64,
    hits: u64,
    failed: Vec<u64>,
}

fn pool_key(n: u64) -> [u8; 32] {
    let mut key = [0x33; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key
}

fn afflict(control: &SimControl, sectors: &[u64], struck: &mut Vec<usize>) {
    let capture = control.capture();
    assert!(!capture.overflow);
    for event in &capture.events {
        let Captured::Submitted {
            token,
            operation: Operation::Read,
            device,
            ..
        } = *event
        else {
            continue;
        };
        let covered = |sector: &u64| device.start() <= *sector && *sector < device.end();
        let before = struck.len();
        struck.extend((0..sectors.len()).filter(|at| covered(&sectors[*at])));
        if struck.len() > before {
            control.fault(token, Fault::Status(UNRECOVERED));
        }
    }
    control.clear_capture();
}

#[derive(Clone, Copy)]
struct Shape {
    payload_units: usize,
    slots: usize,
    keys: u64,
    warming_requests: u64,
    counted_requests: u64,
    device_bytes: u64,
}

const SMALL: Shape = Shape {
    payload_units: 128,
    slots: 120,
    keys: 100,
    warming_requests: 1000,
    counted_requests: 6000,
    device_bytes: MEDIA,
};

const WIDE: Shape = Shape {
    payload_units: 2048,
    slots: 1800,
    keys: 1500,
    warming_requests: 15_000,
    counted_requests: 90_000,
    device_bytes: 64 << 20,
};

fn pool(kind: DeviceKind, planted: usize, changed: bool) -> Pool {
    pool_of(SMALL, kind, planted, changed)
}

fn pool_of(shape: Shape, kind: DeviceKind, planted: usize, changed: bool) -> Pool {
    let warm = shape.warming_requests;
    let marks = Some(watermarks(8, 2));
    let storage = storage_arena(shape.payload_units, marks, 200, 1, 0, shape.slots);
    let buffers = arena();
    let _kind = held(kind);
    let (volume, control) = attach_sized(&storage, &buffers, DEPTH, BUFFER, shape.device_bytes)
        .expect("the device holds the volume");
    let mut dev = Device { volume, control };
    let mut reader = storage.register().unwrap();
    let mut draws = SplitMix64::new(7);
    let mut sectors = Vec::new();
    let mut failed = vec![0; planted];
    let (mut gets, mut hits) = (0, 0);
    let mut out = Vec::with_capacity(16);
    for request in 0..warm + shape.counted_requests {
        if request == warm {
            for n in 0..shape.keys {
                if sectors.len() == planted {
                    break;
                }
                if let Ok(lease) = lookup(&mut reader, &pool_key(n), 3) {
                    sectors.push(start(&storage, lease.id().slot_index()));
                }
            }
            assert_eq!(sectors.len(), planted);
            for sector in sectors.iter().filter(|_| changed) {
                dev.control.damage(*sector, 512);
            }
            dev.control.clear_capture();
        }
        let n = draws.next_u64() % shape.keys;
        let counted = u64::from(request >= warm);
        gets += counted;
        match lookup(&mut reader, &pool_key(n), 3) {
            Ok(lease) => {
                let record = start(&storage, lease.id().slot_index());
                dev.volume.read(lease, u64::MAX).unwrap();
                let (mut struck, mut end) = (Vec::new(), None);
                for _ in 0..64 {
                    if !changed {
                        afflict(&dev.control, &sectors, &mut struck);
                    }
                    step(&mut dev.volume, &dev.control, &mut out);
                    for event in out.drain(..) {
                        if let ReadEvent::Done { status, .. } = event {
                            end = Some(status);
                        }
                    }
                    if end.is_some() && dev.control.outstanding() == 0 {
                        break;
                    }
                }
                match end.expect("the read ends") {
                    ReadStatus::Complete => hits += counted,
                    ReadStatus::DeviceError => {
                        struck.sort_unstable();
                        struck.dedup();
                        struck.iter().for_each(|at| failed[*at] += 1);
                    }
                    ReadStatus::HeaderMismatch(found)
                        if changed && found != HeaderMismatch::Key =>
                    {
                        let at = sectors.iter().position(|sector| *sector == record);
                        failed[at.expect("a changed sector")] += 1;
                    }
                    other => panic!("request {request}: {other:?}"),
                }
            }
            Err(LookupError::Missing) => {
                if let Some(mut fill) = try_reserve_at(&storage, &pool_key(n), 0, 100) {
                    dev.fill(&mut fill, &bytes(100, n));
                    drop(fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget()));
                }
                dev.control.clear_capture();
            }
            Err(other) => panic!("request {request}: {other:?}"),
        }
        maintain(&storage);
        maintain(&storage);
    }
    Pool { gets, hits, failed }
}

#[test]
fn each_planted_sector_fails_one_get_and_the_hit_share_stays_within_four_thousandths() {
    let clean = pool(DeviceKind::Nvme, 0, false);
    let planted = pool(DeviceKind::Nvme, 4, false);
    assert_eq!(planted.failed, [1; 4]);
    assert_eq!((clean.gets, planted.gets), (6000, 6000));
    let share = |pool: &Pool| pool.hits as f64 / pool.gets as f64;
    assert!(
        (share(&clean) - share(&planted)).abs() <= 0.004,
        "{} hits of an unplanted pool, {} of a planted one",
        clean.hits,
        planted.hits
    );
    assert!(clean.hits - planted.hits >= 4);
    let kept = pool(DeviceKind::Ebs, 4, false);
    assert!(
        kept.failed.iter().all(|failed| *failed > 1) && share(&clean) - share(&kept) > 0.004,
        "on ebs the object stays: {:?} failed GETs a sector, {} hits",
        kept.failed,
        kept.hits
    );
}

#[test]
fn each_planted_sector_fails_one_get_where_the_hold_set_ends_at_eight_units() {
    let planted = pool(DeviceKind::Nvme, 9, false);
    assert_eq!(planted.failed, [1; 9]);
}

#[test]
fn each_planted_sector_fails_one_get_where_the_hold_set_ends_at_64_entries() {
    let planted = pool_of(WIDE, DeviceKind::Nvme, 65, false);
    assert_eq!(planted.failed, [1; 65]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Header,
    Chunk(u32),
    Padding,
}

fn change(storage: &Storage<TestPlatform>, control: &SimControl, slot: usize, place: Place) {
    let layout = storage.record.layout(0, PAYLOAD as u32);
    let header = layout.header_bytes() as u64;
    let at = match place {
        Place::Header => 0,
        Place::Chunk(index) => {
            let chunk = layout.chunk(index).unwrap();
            let at = (header + chunk.start).next_multiple_of(512);
            assert!(at < header + chunk.end, "{place:?}");
            at
        }
        Place::Padding => {
            let at = layout.record_len().next_multiple_of(512);
            assert!(at + 512 <= layout.record_units() * 4096, "{place:?}");
            at
        }
    };
    control.damage(start(storage, slot) + at, 512);
}

fn defects(dev: &Device<'_, '_>) -> u64 {
    let report = dev.volume.report();
    report.header_mismatch + report.chunk_mismatch
}

fn granted(dev: &mut Device<'_, '_>) -> Vec<ReadStatus> {
    let mut out = Vec::with_capacity(16);
    let mut ends = Vec::new();
    for _ in 0..64 {
        let seen = reads(&dev.control).len();
        step(&mut dev.volume, &dev.control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { op, .. } => {
                    let _ = dev.volume.grant_read(op);
                }
                ReadEvent::Done { status, .. } => ends.push(status),
            }
        }
        if dev.control.outstanding() == 0 && reads(&dev.control).len() == seen {
            break;
        }
    }
    ends
}

fn first_end(dev: &mut Device<'_, '_>) -> ReadStatus {
    let mut out = Vec::with_capacity(16);
    for _ in 0..64 {
        step(&mut dev.volume, &dev.control, &mut out);
        let end = out.drain(..).find_map(|event| match event {
            ReadEvent::Done { status, .. } => Some(status),
            ReadEvent::Chunk { .. } => None,
        });
        if let Some(status) = end {
            return status;
        }
    }
    panic!("the read ends");
}

#[test]
fn a_changed_sector_at_rest_fails_one_get_and_the_object_leaves_on_every_kind() {
    for kind in [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd] {
        for place in [
            Place::Header,
            Place::Chunk(0),
            Place::Chunk(1),
            Place::Chunk(3),
        ] {
            let storage = storage();
            let buffers = arena();
            let _kind = held(kind);
            let mut dev = Device::new(&storage, &buffers);
            let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
            let other = published(&storage, &mut dev, &key(2), 0, &bytes(PAYLOAD, 2));
            let extent = held_units(&storage, lease.id());
            change(&storage, &dev.control, lease.id().slot_index(), place);
            drop(lease);
            let mut failed = 0;
            for _ in 0..4 {
                let mut reader = storage.register().unwrap();
                let Ok(lease) = lookup(&mut reader, &key(1), 3) else {
                    break;
                };
                dev.volume.read(lease, u64::MAX).unwrap();
                let ends = granted(&mut dev);
                match place {
                    Place::Chunk(index) => {
                        assert_eq!(ends, [ReadStatus::ChunkMismatch { index }], "{kind}");
                    }
                    _ => assert!(
                        matches!(ends[..], [ReadStatus::HeaderMismatch(found)] if found != HeaderMismatch::Key),
                        "{kind} {place:?}: {ends:?}"
                    ),
                }
                failed += 1;
                maintain(&storage);
            }
            assert_eq!(
                failed, 1,
                "{kind} {place:?}: GETs the changed sector failed"
            );
            assert_eq!(defects(&dev), 1, "{kind} {place:?}");
            assert_eq!(dev.volume.report().read_errors, 0, "{kind} {place:?}");
            assert!(missing(&storage, 1), "{kind} {place:?}");
            assert_eq!(dev.read(&other), bytes(PAYLOAD, 2), "{kind} {place:?}");
            settle(&mut dev.volume, &dev.control);
            for _ in 0..8 {
                maintain(&storage);
            }
            let (holds, units) = write_holds(&storage);
            assert_eq!(holds.len(), 1, "{kind} {place:?}");
            let (held, len) = holds[0];
            assert!(
                extent.0 <= held && held + len <= extent.0 + u64::from(extent.1),
                "{kind} {place:?}: the hold {holds:?} lies in the extent {extent:?}"
            );
            assert_eq!(units, len);
            let again = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 7));
            let refill = held_units(&storage, again.id());
            assert!(
                refill.0 + u64::from(refill.1) <= held || held + len <= refill.0,
                "{kind} {place:?}: the refill {refill:?} lies off the hold {holds:?}"
            );
            assert_eq!(dev.read(&again), bytes(PAYLOAD, 7), "{kind} {place:?}");
            drop((other, again));
            settle(&mut dev.volume, &dev.control);
        }
    }
}

/// The bytes a record of 8,192 payload bytes takes from the device where its last 116 bytes stand in memory.
const FRONT: u32 = 8_192;

/// The facts of a drive of kind `nvme` whose logical block is one unit.
fn nvme_with_blocks_of_a_unit(facts: &mut AttachFacts) {
    let fields = Fields {
        lbads: 12,
        awupf: 0,
        nsfeat: 0,
        nawupf: 0,
        nabo: 0,
        nabspf: 0,
        vendor: None,
        limits: facts.identify.transfer(),
        ..EBS
    };
    *facts = facts_sized(fields, facts.identity.capacity / 512);
    of_kind(facts, DeviceKind::Nvme);
}

/// The first byte and the length of each read command the device took since the capture was last cleared.
fn read_ranges(control: &SimControl) -> Vec<(u64, u32)> {
    let capture = control.capture();
    assert!(!capture.overflow);
    (capture.events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                operation: Operation::Read,
                device,
                ..
            } => Some((device.start(), device.byte_len())),
            _ => None,
        })
        .collect()
}

/// A hit that takes its record's last bytes from memory leaves the bytes of its buffer's last use behind them. The
/// longer object, read ahead of each GET, puts its own there. The rows of no places read every unit from the device.
/// A command ends at a whole block, so blocks of a unit put more old bytes behind the record than blocks of 512 bytes.
#[test]
fn a_changed_sector_at_rest_fails_one_get_of_an_object_whose_last_bytes_stand_in_memory() {
    const BODY: usize = 8_192;
    const LONGER: usize = 12_000;
    for (kind, block, whole) in [
        (DeviceKind::Ebs, 512, 8_704),
        (DeviceKind::Nvme, 512, 8_704),
        (DeviceKind::Nvme, 4_096, 12_288),
    ] {
        for (places, place) in [
            (0, Place::Header),
            (0, Place::Chunk(0)),
            (8, Place::Header),
            (8, Place::Chunk(0)),
        ] {
            let row = format!("{kind} {block} {places} {place:?}");
            let mut config = wide_config(8, 128);
            config.volume.maintenance = Some(watermarks(64, 1));
            config.volume.kept_tails = places;
            let storage = wide_from(2, &config);
            let buffers = arena();
            let _kind = match block {
                512 => held(kind),
                _ => Some(OfKind::hold(nvme_with_blocks_of_a_unit)),
            };
            let mut dev = Device::new(&storage, &buffers);
            let lease = published(&storage, &mut dev, &key(1), 0, &bytes(BODY, 1));
            let first = start(&storage, lease.id().slot_index());
            let longer = published(&storage, &mut dev, &key(2), 0, &bytes(LONGER, 2));
            let extent = held_units(&storage, lease.id());
            let kept = storage.live_pool().unwrap().kept().len(lease.id());
            assert_eq!(kept, (places > 0).then_some(116), "{row}: premise");
            change(&storage, &dev.control, lease.id().slot_index(), place);
            drop(lease);
            let (mut failed, mut commands) = (0, 0);
            for _ in 0..4 {
                assert_eq!(dev.read(&longer), bytes(LONGER, 2), "{row}");
                let mut reader = storage.register().unwrap();
                let Ok(lease) = lookup(&mut reader, &key(1), 3) else {
                    break;
                };
                let before = (reads(&dev.control).len(), dev.volume.report().reads_kept);
                dev.control.clear_capture();
                dev.volume.read(lease, u64::MAX).unwrap();
                let ends = granted(&mut dev);
                let asked = if places > 0 { FRONT } else { whole };
                assert_eq!(
                    read_ranges(&dev.control),
                    [(first, asked), (first, whole)],
                    "{row}: the second read asks for the whole command"
                );
                match place {
                    Place::Chunk(index) => {
                        assert_eq!(ends, [ReadStatus::ChunkMismatch { index }], "{row}");
                    }
                    _ => assert!(
                        matches!(ends[..], [ReadStatus::HeaderMismatch(found)] if found != HeaderMismatch::Key),
                        "{row}: {ends:?}"
                    ),
                }
                failed += 1;
                commands += reads(&dev.control).len() - before.0;
                assert_eq!(
                    dev.volume.report().reads_kept - before.1,
                    u64::from(places > 0),
                    "{row}: premise: the source of the record's last bytes"
                );
                maintain(&storage);
            }
            assert_eq!(
                (failed, commands),
                (1, 2),
                "{row}: GETs the changed sector failed, and their commands"
            );
            assert!(missing(&storage, 1), "{row}");
            settle(&mut dev.volume, &dev.control);
            for _ in 0..8 {
                maintain(&storage);
            }
            let (holds, units) = write_holds(&storage);
            assert_eq!(
                (holds, units),
                (vec![(extent.0, u64::from(extent.1))], u64::from(extent.1)),
                "{row}: the object's place stays out of the pool"
            );
            drop(longer);
            settle(&mut dev.volume, &dev.control);
        }
    }
}

/// A command that the device failed gives no sum to compare, so its second read asks for the last unit as well and
/// meets the sector there that the device cannot read.
#[test]
fn an_unreadable_sector_under_kept_last_bytes_is_found_by_the_second_read_of_a_failed_command() {
    for (fault, status) in [
        (Fault::Status(OF_THE_PATH[0]), ReadStatus::DeviceError),
        (Fault::Short { units: 1 }, ReadStatus::Short),
    ] {
        let mut config = wide_config(8, 128);
        config.volume.maintenance = Some(watermarks(64, 1));
        config.volume.kept_tails = 8;
        let storage = wide_from(2, &config);
        let buffers = arena();
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        let lease = published(&storage, &mut dev, &key(1), 0, &bytes(8_192, 1));
        let extent = held_units(&storage, lease.id());
        let first = start(&storage, lease.id().slot_index());
        let sector = first + 8_192;
        dev.control.clear_capture();
        dev.volume.read(lease, u64::MAX).unwrap();
        let (mut struck, mut out) = (Vec::new(), Vec::with_capacity(16));
        let mut ranges = read_ranges(&dev.control);
        afflict(&dev.control, &[sector], &mut struck);
        assert!(
            struck.is_empty(),
            "premise: the hit leaves its last unit out"
        );
        let command = *reads(&dev.control).last().unwrap();
        dev.control.fault(command, fault);
        for _ in 0..8 {
            step(&mut dev.volume, &dev.control, &mut out);
            ranges.extend(read_ranges(&dev.control));
            afflict(&dev.control, &[sector], &mut struck);
        }
        assert!(
            matches!(out[..], [ReadEvent::Done { status: end, .. }] if end == status),
            "{status:?}: {out:?}"
        );
        assert_eq!(struck, [0], "the second read covers the last unit");
        assert_eq!(
            ranges,
            [(first, FRONT), (first, 8_704)],
            "{status:?}: the second read asks for the whole command"
        );
        for _ in 0..8 {
            maintain(&storage);
        }
        assert!(missing(&storage, 1));
        let units = u64::from(extent.1);
        assert_eq!(write_holds(&storage), (vec![(extent.0, units)], units));
    }
}

/// The second read of a failed check is longer than a first read that left its last unit out. A fault of the path that
/// strikes reads of the first one's length alone repeats no damage over sound bytes, and hides none from the second.
#[test]
fn a_fault_of_the_first_reads_length_alone_removes_no_sound_object_and_hides_no_damage() {
    for kind in [DeviceKind::Ebs, DeviceKind::Nvme] {
        for damaged in [false, true] {
            let row = format!("{kind} {damaged}");
            let mut config = wide_config(8, 128);
            config.volume.maintenance = Some(watermarks(64, 1));
            config.volume.kept_tails = 8;
            let storage = wide_from(2, &config);
            let buffers = arena();
            let _kind = held(kind);
            let mut dev = Device::new(&storage, &buffers);
            let lease = published(&storage, &mut dev, &key(1), 0, &bytes(8_192, 1));
            let extent = held_units(&storage, lease.id());
            let first = start(&storage, lease.id().slot_index());
            if damaged {
                change(
                    &storage,
                    &dev.control,
                    lease.id().slot_index(),
                    Place::Header,
                );
            }
            let (from, control) = (reads(&dev.control).len(), dev.control.clone());
            control.clear_capture();
            dev.volume.read(lease, u64::MAX).unwrap();
            let ends = run(&mut dev, from, |at| {
                let struck = read_ranges(&control)[at].1 == FRONT;
                match damaged {
                    false => struck.then_some(Fault::CorruptSuccess),
                    true => (struck && at > 0).then_some(Fault::Status(OF_THE_PATH[0])),
                }
            });
            assert!(
                matches!(ends[..], [ReadStatus::HeaderMismatch(found)] if found != HeaderMismatch::Key),
                "{row}: {ends:?}"
            );
            let ranges = read_ranges(&control);
            for _ in 0..8 {
                maintain(&storage);
                settle(&mut dev.volume, &dev.control);
            }
            assert_eq!(missing(&storage, 1), damaged, "{row}: the object left");
            let units = u64::from(extent.1);
            let held = match damaged {
                true => (vec![(extent.0, units)], units),
                false => (Vec::new(), 0),
            };
            assert_eq!(write_holds(&storage), held, "{row}");
            assert_eq!(ranges, [(first, FRONT), (first, 8_704)], "{row}");
            if !damaged {
                let mut reader = storage.register().unwrap();
                let lease = lookup(&mut reader, &key(1), 3).expect("the object stays");
                assert_eq!(dev.read(&lease), bytes(8_192, 1), "{row}");
            }
            settle(&mut dev.volume, &dev.control);
        }
    }
}

/// The header of a record of four units fails its check at rest, and the record's last 120 bytes stand in memory. One
/// more bit is flipped on the device. In the last byte the first read asks for, and for that read alone, it makes other
/// bytes come the second time. In the byte behind that one, and for good, it makes the kept byte in memory another than
/// the device's, and the same bytes come twice.
#[test]
fn the_sums_of_a_failed_check_end_with_the_last_byte_the_first_read_took_from_the_device() {
    const AHEAD: u32 = 12_288;
    for (at, leaves) in [(AHEAD - 1, false), (AHEAD, true)] {
        let mut config = wide_config(8, 128);
        config.volume.maintenance = Some(watermarks(64, 1));
        config.volume.kept_tails = 8;
        let storage = wide_from(2, &config);
        let buffers = arena();
        let mut dev = Device::new(&storage, &buffers);
        let lease = published(&storage, &mut dev, &key(1), 0, &bytes(AHEAD as usize, 1));
        let extent = held_units(&storage, lease.id());
        let slot = lease.id().slot_index();
        let first = start(&storage, slot);
        change(&storage, &dev.control, slot, Place::Header);
        let control = dev.control.clone();
        let flip = || {
            let at = (first + u64::from(at)) as usize;
            control.write_device(at, &[control.device(at, 1)[0] ^ 1]);
        };
        flip();
        control.clear_capture();
        dev.volume.read(lease, u64::MAX).unwrap();
        control.execute(*reads(&control).last().unwrap());
        if !leaves {
            flip();
        }
        let ends = granted(&mut dev);
        assert!(
            matches!(ends[..], [ReadStatus::HeaderMismatch(found)] if found != HeaderMismatch::Key),
            "{at}: {ends:?}"
        );
        assert_eq!(
            read_ranges(&control),
            [(first, AHEAD), (first, AHEAD + 512)],
            "{at}: premise: the first read leaves the last unit out"
        );
        for _ in 0..8 {
            maintain(&storage);
            settle(&mut dev.volume, &dev.control);
        }
        assert_eq!(missing(&storage, 1), leaves, "{at}: the object left");
        let units = u64::from(extent.1);
        let held = match leaves {
            true => (vec![(extent.0, units)], units),
            false => (Vec::new(), 0),
        };
        assert_eq!(write_holds(&storage), held, "{at}: the places held");
    }
}

#[test]
fn a_changed_sector_in_a_records_padding_fails_no_check_and_removes_nothing() {
    for kind in [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd] {
        let storage = storage();
        let buffers = arena();
        let _kind = held(kind);
        let mut dev = Device::new(&storage, &buffers);
        let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
        let before = reads(&dev.control).len();
        assert_eq!(dev.read(&lease), bytes(PAYLOAD, 1), "{kind}");
        let whole = reads(&dev.control).len() - before;
        change(
            &storage,
            &dev.control,
            lease.id().slot_index(),
            Place::Padding,
        );
        let before = reads(&dev.control).len();
        assert_eq!(dev.read(&lease), bytes(PAYLOAD, 1), "{kind}");
        assert_eq!(reads(&dev.control).len() - before, whole, "{kind}");
        assert_eq!(defects(&dev), 0, "{kind}");
        drop(lease);
        assert_eq!(maintain(&storage).evicted, 0, "{kind}");
        assert!(!missing(&storage, 1), "{kind}");
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn a_wrong_body_and_then_a_failed_command_keep_the_object_on_every_kind() {
    for kind in [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd] {
        let storage = storage();
        let buffers = arena();
        let _kind = held(kind);
        let mut dev = Device::new(&storage, &buffers);
        let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
        change(
            &storage,
            &dev.control,
            lease.id().slot_index(),
            Place::Chunk(1),
        );
        let from = reads(&dev.control).len();
        dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let ends = run(&mut dev, from, |at| {
            (at == 1).then_some(Fault::Status(UNRECOVERED))
        });
        assert_eq!(ends, [ReadStatus::ChunkMismatch { index: 1 }], "{kind}");
        assert_eq!(reads(&dev.control).len() - from, 2, "{kind}");
        assert_eq!(dev.volume.report().read_errors, 1, "{kind}");
        drop(lease);
        assert_eq!(maintain(&storage).evicted, 0, "{kind}");
        assert!(!missing(&storage, 1), "{kind}");
        wrong_twice(&storage, &mut dev, kind);
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn a_fill_published_between_the_two_reads_stays_and_reads_whole() {
    let storage = storage();
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let older = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
    change(
        &storage,
        &dev.control,
        older.id().slot_index(),
        Place::Chunk(1),
    );
    let mut fill = try_reserve_at(&storage, &key(1), 0, PAYLOAD).unwrap();
    dev.fill(&mut fill, &bytes(PAYLOAD, 9));
    let from = reads(&dev.control).len();
    dev.volume.read(older.duplicate(), u64::MAX).unwrap();
    assert_eq!(first_end(&mut dev), ReadStatus::ChunkMismatch { index: 1 });
    let commands = reads(&dev.control);
    assert_eq!(commands.len() - from, 2);
    dev.control.hold(commands[from + 1]);
    let newer = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    assert_ne!(newer.id(), older.id());
    dev.control.release(commands[from + 1]);
    settle(&mut dev.volume, &dev.control);
    let pending = storage.live_pool().unwrap().failed_writes.leaving(0);
    let named = (older.id().slot_index(), older.id().incarnation());
    assert_eq!(pending.map(|(_, _, slot, low)| (slot, low)), Some(named));
    drop(older);
    assert_eq!(maintain(&storage).evicted, 0);
    assert_eq!(storage.live_pool().unwrap().failed_writes.leaving(0), None);
    let mut reader = storage.register().unwrap();
    let found = lookup(&mut reader, &key(1), 3).unwrap();
    assert_eq!(found.id(), newer.id());
    assert_eq!(dev.read(&found), bytes(PAYLOAD, 9));
    drop((found, newer));
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn an_invalidate_between_the_two_reads_removes_the_key_and_the_removal_step_finds_nothing() {
    let storage = storage();
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
    let other = published(&storage, &mut dev, &key(2), 0, &bytes(PAYLOAD, 2));
    let extent = held_units(&storage, lease.id());
    change(
        &storage,
        &dev.control,
        lease.id().slot_index(),
        Place::Chunk(1),
    );
    let from = reads(&dev.control).len();
    dev.volume.read(lease, u64::MAX).unwrap();
    assert_eq!(first_end(&mut dev), ReadStatus::ChunkMismatch { index: 1 });
    let commands = reads(&dev.control);
    assert_eq!(commands.len() - from, 2);
    dev.control.hold(commands[from + 1]);
    invalidate(&storage, &key(1)).unwrap();
    assert!(missing(&storage, 1));
    dev.control.release(commands[from + 1]);
    settle(&mut dev.volume, &dev.control);
    let report = maintain(&storage);
    assert_eq!((report.evicted, report.contended), (0, 0), "{report:?}");
    assert_eq!(storage.live_pool().unwrap().failed_writes.leaving(0), None);
    assert!(missing(&storage, 1));
    assert_eq!(dev.read(&other), bytes(PAYLOAD, 2));
    settle(&mut dev.volume, &dev.control);
    for _ in 0..8 {
        maintain(&storage);
    }
    let (holds, _) = write_holds(&storage);
    assert_eq!(holds.len(), 1);
    let (held, len) = holds[0];
    assert!(
        extent.0 <= held && held + len <= extent.0 + u64::from(extent.1),
        "the hold {holds:?} lies in the extent {extent:?}"
    );
    drop(other);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn another_keys_get_is_served_between_the_two_reads_which_stand_a_turn_apart() {
    use super::device::sim::Event;
    let storage = storage();
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let wrong = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
    let other = published(&storage, &mut dev, &key(2), 0, &bytes(PAYLOAD, 2));
    change(
        &storage,
        &dev.control,
        wrong.id().slot_index(),
        Place::Chunk(1),
    );
    let from = reads(&dev.control).len();
    dev.volume.read(wrong.duplicate(), u64::MAX).unwrap();
    let served = dev.volume.read(other.duplicate(), u64::MAX).unwrap();
    assert_eq!(reads(&dev.control).len() - from, 2);
    let mut out = Vec::with_capacity(16);
    let (mut second, mut ends, mut body) = (None, Vec::new(), Vec::new());
    for _ in 0..64 {
        step(&mut dev.volume, &dev.control, &mut out);
        let commands = reads(&dev.control);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { op, chunk, .. } if op == served => {
                    body.extend_from_slice(chunk.bytes());
                    let _ = dev.volume.grant_read(op);
                }
                ReadEvent::Chunk { .. } => {}
                ReadEvent::Done { op, status, .. } => {
                    if op != served {
                        assert_eq!(commands.len() - from, 3, "one command behind the `Done`");
                        second = commands.last().copied();
                    }
                    ends.push((op == served, status));
                }
            }
        }
        if ends.len() == 2 {
            break;
        }
    }
    let mismatch = ReadStatus::ChunkMismatch { index: 1 };
    assert_eq!(ends, [(false, mismatch), (true, ReadStatus::Complete)]);
    assert_eq!(body, bytes(PAYLOAD, 2));
    let second = second.expect("the second command");
    let commands = reads(&dev.control);
    let events = dev.control.events();
    let at = |event: Event| events.iter().position(|seen| *seen == event).unwrap();
    let delivered = at(Event::Delivered(commands[from + 1]));
    let submitted = at(Event::Submitted(second, Operation::Read));
    assert!(
        at(Event::Delivered(commands[from])) < submitted && delivered < submitted,
        "the second command follows both first commands' completions"
    );
    settle(&mut dev.volume, &dev.control);
    drop((wrong, other));
    assert_eq!(maintain(&storage).evicted, 1);
    assert!(missing(&storage, 1) && !missing(&storage, 2));
}

#[test]
fn each_changed_sector_fails_one_get_on_ebs_and_the_hit_share_stays_within_four_thousandths() {
    let clean = pool(DeviceKind::Ebs, 0, false);
    let changed = pool(DeviceKind::Ebs, 4, true);
    assert_eq!(changed.failed, [1; 4]);
    assert_eq!((clean.gets, changed.gets), (6000, 6000));
    let share = |pool: &Pool| pool.hits as f64 / pool.gets as f64;
    assert!(
        (share(&clean) - share(&changed)).abs() <= 0.004,
        "{} hits of an unchanged pool, {} of a changed one",
        clean.hits,
        changed.hits
    );
    assert!(clean.hits - changed.hits >= 4);
}

#[test]
fn a_record_of_another_chunk_length_or_header_version_is_read_once_and_stays_on_every_kind() {
    const VERSION: usize = 8;
    const CHUNK_LEN: usize = 80;
    for kind in [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd] {
        let storage = storage();
        let other = [
            (CHUNK_LEN, 2 * storage.record.chunk_len()),
            (VERSION, crate::storage::RECORD_HEADER_VERSION + 1),
        ];
        for (field, value) in other {
            let buffers = arena();
            let _kind = held(kind);
            let storage = self::storage();
            let mut dev = Device::new(&storage, &buffers);
            let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
            let at = start(&storage, lease.id().slot_index()) as usize + field;
            let written = dev.control.device(at, 4);
            dev.control.write_device(at, &value.to_le_bytes());
            for get in 0..2 {
                let from = reads(&dev.control).len();
                dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
                let ends = granted(&mut dev);
                assert!(
                    matches!(ends[..], [ReadStatus::HeaderMismatch(found)] if found != HeaderMismatch::Key),
                    "{kind} {field} {get}: {ends:?}"
                );
                assert_eq!(reads(&dev.control).len() - from, 1, "{kind} {field} {get}");
                assert_eq!(maintain(&storage).evicted, 0, "{kind} {field} {get}");
                assert!(!missing(&storage, 1), "{kind} {field} {get}");
            }
            assert_eq!(defects(&dev), 2, "{kind} {field}");
            dev.control.write_device(at, &written);
            assert_eq!(dev.read(&lease), bytes(PAYLOAD, 1), "{kind} {field}");
            assert_eq!(write_holds(&storage), (Vec::new(), 0), "{kind} {field}");
            drop(lease);
            settle(&mut dev.volume, &dev.control);
        }
    }
}

#[test]
fn a_lease_held_across_the_removal_keeps_the_extent_until_it_drops() {
    let storage = storage();
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
    let extent = held_units(&storage, lease.id());
    change(
        &storage,
        &dev.control,
        lease.id().slot_index(),
        Place::Chunk(1),
    );
    dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    assert_eq!(granted(&mut dev), [ReadStatus::ChunkMismatch { index: 1 }]);
    assert_eq!(maintain(&storage).evicted, 1);
    assert!(missing(&storage, 1));
    settle(&mut dev.volume, &dev.control);
    for _ in 0..8 {
        maintain(&storage);
    }
    assert_eq!(held_units(&storage, lease.id()), extent);
    assert_eq!(write_holds(&storage), (Vec::new(), 0));
    drop(lease);
    settle(&mut dev.volume, &dev.control);
    for _ in 0..8 {
        maintain(&storage);
    }
    let (holds, _) = write_holds(&storage);
    assert_eq!(holds.len(), 1);
    let (held, len) = holds[0];
    assert!(
        extent.0 <= held && held + len <= extent.0 + u64::from(extent.1),
        "the hold {holds:?} lies in the extent {extent:?}"
    );
}

#[test]
fn an_extent_whose_bytes_failed_their_check_twice_is_free_again_behind_a_full_hold_set() {
    use super::extent::HOLD_LIMIT;
    use super::owner_fixture::fill_holds;
    let storage = storage();
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let free = storage
        .domain_report()
        .expect("a watched storage")
        .free_units;
    let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
    let extent = held_units(&storage, lease.id());
    change(
        &storage,
        &dev.control,
        lease.id().slot_index(),
        Place::Chunk(1),
    );
    fill_holds(&storage, HOLD_LIMIT);
    dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    assert_eq!(
        granted(&mut dev),
        [ReadStatus::ChunkMismatch { index: 1 }],
        "premise"
    );
    drop(lease);
    for _ in 0..8 {
        maintain(&storage);
        settle(&mut dev.volume, &dev.control);
    }
    assert!(missing(&storage, 1), "premise: the object left");
    let report = storage.pool_report().expect("a live storage");
    assert_eq!((report.holds_refused, report.kept_units), (0, 0));
    let read = storage.domain_report().expect("a watched storage");
    assert_eq!(read.free_units, free, "the place is free again");
    let next = published(&storage, &mut dev, &key(2), 0, &bytes(PAYLOAD, 2));
    assert_eq!(
        held_units(&storage, next.id()),
        extent,
        "the next fill takes the place"
    );
    assert_eq!(dev.read(&next), bytes(PAYLOAD, 2));
}

fn wrong_twice<'s>(storage: &'s Storage<TestPlatform>, dev: &mut Device<'s, '_>, kind: DeviceKind) {
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(1), 3).unwrap();
    let from = reads(&dev.control).len();
    dev.volume.read(lease, u64::MAX).unwrap();
    let ends = run(dev, from, |_| None);
    assert_eq!(ends, [ReadStatus::ChunkMismatch { index: 1 }], "{kind}");
    assert_eq!(reads(&dev.control).len() - from, 2, "{kind}");
    assert_eq!(maintain(storage).evicted, 1, "{kind}");
    assert!(missing(storage, 1), "{kind}");
}

#[test]
fn a_failed_command_and_then_a_wrong_body_keep_the_object_on_a_one_copy_kind() {
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let storage = storage();
        let buffers = arena();
        let _kind = held(kind);
        let mut dev = Device::new(&storage, &buffers);
        let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
        change(
            &storage,
            &dev.control,
            lease.id().slot_index(),
            Place::Chunk(1),
        );
        let from = reads(&dev.control).len();
        dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let ends = run(&mut dev, from, |at| {
            (at == 0).then_some(Fault::Status(UNRECOVERED))
        });
        assert_eq!(ends, [ReadStatus::DeviceError], "{kind}");
        assert_eq!(reads(&dev.control).len() - from, 2, "{kind}");
        assert_eq!((dev.volume.report().read_errors, defects(&dev)), (1, 0));
        drop(lease);
        assert_eq!(maintain(&storage).evicted, 0, "{kind}");
        assert!(!missing(&storage, 1), "{kind}");
        wrong_twice(&storage, &mut dev, kind);
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn the_tick_that_submits_the_second_command_counts_it() {
    let storage = storage();
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
    change(
        &storage,
        &dev.control,
        lease.id().slot_index(),
        Place::Chunk(1),
    );
    dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let mut out = Vec::with_capacity(16);
    let (mut sent, mut counted, mut ended) = (0, 0, false);
    for _ in 0..64 {
        dev.control.tick(64);
        let before = reads(&dev.control).len();
        let report = dev.volume.poll_storage(0, &mut out);
        sent += reads(&dev.control).len() - before;
        counted += report.submitted as usize;
        ended |= out
            .drain(..)
            .any(|event| matches!(event, ReadEvent::Done { .. }));
        if ended && dev.control.outstanding() == 0 {
            break;
        }
    }
    assert!(ended);
    assert_eq!((sent, counted), (1, 1));
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

fn fails_twice<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    n: u8,
    len: usize,
) {
    let lease = published(storage, dev, &key(n), 0, &bytes(len, u64::from(n)));
    let from = reads(&dev.control).len();
    dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let ends = run(dev, from, |_| Some(Fault::Status(UNRECOVERED)));
    assert_eq!(ends, [ReadStatus::DeviceError]);
    assert!(
        storage
            .live_pool()
            .unwrap()
            .failed_writes
            .leaving(0)
            .is_some()
    );
}

fn least(storage: &Storage<TestPlatform>) -> MaintainReport {
    let mut budget = WorkBudget::new(storage.maintain_minimum());
    match storage.maintain(&mut budget) {
        Ok(Maintained::Open(report)) => report,
        other => panic!("expected an open report, got {other:?}"),
    }
}

#[test]
fn ten_least_calls_run_each_stage_while_a_held_shard_gate_refuses_the_pending_eviction() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    fails_twice(&storage, &mut dev, 1, PAYLOAD);
    let gate = super::attempt_tests::gate(&storage).try_lock().unwrap();
    let mut ran = [false; 5];
    for call in 0..10 {
        let report = least(&storage);
        assert_eq!(report.evicted, 0, "{call}: {report:?}");
        assert!(report.more_work, "{call}: {report:?}");
        let stages = [
            report.fills,
            report.certify,
            report.reclaim,
            report.expiry,
            report.headroom,
        ];
        for (at, stage) in stages.iter().enumerate() {
            ran[at] |= stage.ran;
        }
    }
    drop(gate);
    assert_eq!(ran, [true; 5], "Fills, Certify, Reclaim, Expiry, Headroom");
    assert_eq!(least(&storage).evicted + least(&storage).evicted, 1);
    assert!(missing(&storage, 1));
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_replacement_that_aborts_leaves_the_unreadable_object_to_the_next_tries() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    fails_twice(&storage, &mut dev, 1, PAYLOAD);
    let attempt = super::attempt_tests::begin(&storage, &key(1)).unwrap();
    let report = maintain(&storage);
    assert_eq!((report.evicted, report.replacing), (0, 1), "{report:?}");
    assert!(report.more_work, "{report:?}");
    assert!(!missing(&storage, 1));
    attempt.abort();
    let evicted: usize = (0..3).map(|_| maintain(&storage).evicted).sum();
    assert_eq!(evicted, 1);
    assert!(missing(&storage, 1));
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_maintenance_call_is_due_while_an_eviction_behind_a_failed_read_waits() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
    let settles = (0..16).any(|_| {
        let _ = maintain(&storage);
        matches!(storage.maintain_due(), MaintainDue::Settled { .. })
    });
    assert!(settles, "premise: a call settles behind the publication");
    let from = reads(&dev.control).len();
    dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let ends = run(&mut dev, from, |_| Some(Fault::Status(UNRECOVERED)));
    assert_eq!(ends, [ReadStatus::DeviceError]);
    drop(lease);
    let waits = || {
        let pool = storage.live_pool().unwrap();
        pool.failed_writes.leaving(0).is_some()
    };
    assert!(waits(), "premise: the second failed read left an eviction");
    let mut due = vec![storage.maintain_due()];
    let gate = super::attempt_tests::gate(&storage).try_lock().unwrap();
    for call in 0..6 {
        let report = least(&storage);
        assert_eq!(report.evicted, 0, "{call}: {report:?}");
        assert!(waits(), "{call}: the held shard gate refused the try");
        due.push(storage.maintain_due());
    }
    drop(gate);
    assert_eq!(
        due,
        [MaintainDue::Now; 7],
        "the word behind the second failed read and behind each of six calls under the held shard gate. A word \
         that reads the call's snapshot alone answers `Settled` behind a call that made no try, and an owner that \
         asks the word then leaves the unreadable object in the index"
    );
    assert_eq!(least(&storage).evicted + least(&storage).evicted, 1);
    assert!(missing(&storage, 1));
    settle(&mut dev.volume, &dev.control);
}

/// An upload that replaces an unreadable object's key refuses its eviction, and the storage settles behind that try,
/// so its owner takes a timed rest between tries. Another object's second failed read makes a call due at once.
#[test]
fn an_eviction_that_a_replacing_upload_refuses_is_tried_again_behind_a_timed_rest() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    fails_twice(&storage, &mut dev, 1, PAYLOAD);
    let attempt = super::attempt_tests::begin(&storage, &key(1)).unwrap();
    let settled = |calls: usize| {
        (0..calls).position(|_| {
            assert_eq!(maintain(&storage).evicted, 0);
            matches!(storage.maintain_due(), MaintainDue::Settled { .. })
        })
    };
    assert!(
        settled(16).is_some(),
        "sixteen calls behind the refused eviction settle: an owner that never rests calls maintenance at each turn"
    );
    assert!(!missing(&storage, 1));
    fails_twice(&storage, &mut dev, 2, PAYLOAD);
    assert_eq!(storage.maintain_due(), MaintainDue::Now);
    let evicted: usize = (0..3).map(|_| maintain(&storage).evicted).sum();
    assert_eq!(evicted, 1);
    assert!(missing(&storage, 2));
    assert!(settled(16).is_some());
    attempt.abort();
    assert_eq!(
        storage.maintain_due(),
        MaintainDue::Settled { more_work: false },
        "the owner takes a timed rest and calls again"
    );
    let evicted: usize = (0..3).map(|_| maintain(&storage).evicted).sum();
    assert_eq!(evicted, 1);
    assert!(missing(&storage, 1));
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn ten_least_calls_run_each_stage_while_a_read_fails_twice_ahead_of_each_call() {
    let storage = storage_arena(128, Some(watermarks(8, 2)), 200, 1, 0, 120);
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    let mut ran = [false; 5];
    let mut evicted = 0;
    for n in 1..=10 {
        super::attempt_tests::service(&storage);
        fails_twice(&storage, &mut dev, n, 100);
        let report = least(&storage);
        evicted += report.evicted;
        let stages = [
            report.fills,
            report.certify,
            report.reclaim,
            report.expiry,
            report.headroom,
        ];
        for (at, stage) in stages.iter().enumerate() {
            ran[at] |= stage.ran;
        }
    }
    assert_eq!(ran, [true; 5], "Fills, Certify, Reclaim, Expiry, Headroom");
    evicted += maintain(&storage).evicted + maintain(&storage).evicted;
    assert_eq!(evicted, 10);
    assert!((1..=10).all(|n| missing(&storage, n)));
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_second_failure_that_finds_one_entry_free_is_counted_and_the_object_leaves_at_its_next() {
    use super::extent::ExtentLocator;
    use super::failed_writes::FAILED_WRITE_LIMIT;
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
    let extent = held_units(&storage, lease.id());
    let table = &storage.live_pool().unwrap().failed_writes;
    let far = |n: u64| ExtentLocator::new((1 << 20) + n, 1).unwrap();
    for n in 1..FAILED_WRITE_LIMIT as u64 {
        assert!(table.record(far(n)), "premise: entry {n}");
    }
    for (refused, room) in [(1, false), (1, true)] {
        if room {
            assert!(table.take(far(0)) && table.take(far(1)));
        }
        let from = reads(&dev.control).len();
        dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
        let ends = run(&mut dev, from, |_| Some(Fault::Status(UNRECOVERED)));
        assert_eq!(ends, [ReadStatus::DeviceError], "{room}");
        assert_eq!(dev.volume.report().pairs_refused, refused, "{room}");
        assert_eq!(table.leaving(0).is_some(), room, "{room}");
        if !room {
            assert!(
                table.record(far(0)),
                "the free entry takes a failed write's range: a table that keeps the read's range alone drops it"
            );
            assert_eq!(maintain(&storage).evicted, 0);
            assert!(!missing(&storage, 1), "the object stays");
        }
    }
    drop(lease);
    assert_eq!(maintain(&storage).evicted, 1);
    assert!(missing(&storage, 1));
    settle(&mut dev.volume, &dev.control);
    for _ in 0..8 {
        maintain(&storage);
    }
    let (holds, units) = write_holds(&storage);
    assert_eq!(holds.len(), 1);
    let (start, len) = holds[0];
    assert!(
        extent.0 <= start && start + len <= extent.0 + u64::from(extent.1),
        "the hold {holds:?} lies in the extent {extent:?}"
    );
    assert_eq!(units, len);
}

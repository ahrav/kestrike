use super::budget::WorkBudget;
use super::device::sim::{Captured, Fault, SimControl};
use super::device::{AttachFacts, AttachShape, CommandToken, DeviceStatus, Operation};
use super::hit_tests::published;
use super::lookup::LookupError;
use super::lookup_tests::lookup;
use super::maintain::{MaintainReport, Maintained};
use super::maintain_tests::{generous, storage_arena, watermarks};
use super::owner::Storage;
use super::owner_fixture::{held_units, write_holds};
use super::publish_tests::{TRIES, budget, key};
use super::record::HeaderMismatch;
use super::seeded::SplitMix64;
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, OfKind, arena, device_byte, settle, step};
use super::writable_tests::{bytes, try_reserve_at, wide_config, wide_from};
use super::{ReadEvent, ReadStatus};
use crate::bind::DeviceKind;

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

fn storage() -> Storage<TestPlatform> {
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
    let mut out = Vec::with_capacity(16);
    let mut ends = Vec::new();
    let mut seen = from;
    for _ in 0..64 {
        let tokens = reads(&dev.control);
        for (at, token) in tokens.iter().enumerate().skip(seen) {
            if let Some(fault) = fault(at - from) {
                dev.control.fault(*token, fault);
            }
        }
        seen = tokens.len();
        step(&mut dev.volume, &dev.control, &mut out);
        ends.extend(out.drain(..).filter_map(|event| match event {
            ReadEvent::Done { status, .. } => Some(status),
            ReadEvent::Chunk { .. } => None,
        }));
        if dev.control.outstanding() == 0 && reads(&dev.control).len() == seen {
            break;
        }
    }
    ends
}

fn missing(storage: &Storage<TestPlatform>, n: u8) -> bool {
    let mut reader = storage.register().unwrap();
    matches!(lookup(&mut reader, &key(n), 3), Err(LookupError::Missing))
}

fn start(storage: &Storage<TestPlatform>, slot: usize) -> u64 {
    device_byte(
        storage,
        storage.live_pool().unwrap().records()[slot].locator(),
    ) as u64
}

#[test]
fn an_object_whose_command_fails_twice_on_a_one_copy_kind_leaves_and_its_units_are_held() {
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        for failures in [2, 1] {
            let storage = storage();
            let buffers = arena();
            let _kind = held(kind);
            let mut dev = Device::new(&storage, &buffers);
            let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 1));
            let other = published(&storage, &mut dev, &key(2), 0, &bytes(PAYLOAD, 2));
            let extent = held_units(&storage, lease.id());
            let from = reads(&dev.control).len();
            dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
            let ends = run(&mut dev, from, |at| {
                (at < failures).then_some(Fault::Status(UNRECOVERED))
            });
            assert_eq!(ends, [ReadStatus::DeviceError], "{kind} {failures}");
            assert_eq!(reads(&dev.control).len() - from, 2, "{kind} {failures}");
            assert_eq!(dev.volume.report().read_errors, failures as u64);
            drop(lease);
            let report = maintain(&storage);
            let left = failures == 2;
            assert_eq!(report.evicted, usize::from(left), "{kind} {failures}");
            assert_eq!(missing(&storage, 1), left, "{kind} {failures}");
            assert!(!missing(&storage, 2), "{kind} {failures}");
            assert_eq!(dev.read(&other), bytes(PAYLOAD, 2), "{kind} {failures}");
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrong {
    Chunk,
    Header,
    Once,
    OtherKey,
}

#[test]
fn a_mismatch_that_a_second_read_repeats_removes_the_object_and_one_it_does_not_repeat_keeps_it() {
    for wrong in [Wrong::Chunk, Wrong::Header, Wrong::Once, Wrong::OtherKey] {
        let storage = storage();
        let buffers = arena();
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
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
        let ends = run(&mut dev, from, |at| match wrong {
            Wrong::Once if at == 0 => Some(Fault::CorruptSuccess),
            Wrong::OtherKey => Some(Fault::MisdirectedRead { source }),
            _ => None,
        });
        let (commands, left) = match wrong {
            Wrong::Chunk => {
                assert_eq!(ends, [ReadStatus::ChunkMismatch { index: 1 }]);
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
        assert_eq!(reads(&dev.control).len() - from, commands, "{wrong:?}");
        assert_eq!(dev.volume.report().read_errors, 0, "{wrong:?}");
        drop(lease);
        assert_eq!(maintain(&storage).evicted, usize::from(left), "{wrong:?}");
        assert_eq!(missing(&storage, 1), left, "{wrong:?}");
        assert!(!missing(&storage, 2), "{wrong:?}");
        drop(other);
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn a_spell_of_failed_and_damaged_reads_on_ebs_reads_nothing_twice_and_removes_nothing() {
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
    assert_eq!(reads(&dev.control).len() - from, 5);
    assert_eq!(dev.volume.report().read_errors, 4);
    drop(lease);
    for _ in 0..8 {
        assert_eq!(maintain(&storage).evicted, 0);
    }
    assert!(!missing(&storage, 1));
    assert_eq!(write_holds(&storage), (Vec::new(), 0));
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

fn pool(kind: DeviceKind, planted: usize) -> Pool {
    const KEYS: u64 = 100;
    const WARM: u64 = 1000;
    const REQUESTS: u64 = 7000;
    let storage = storage_arena(128, Some(watermarks(8, 2)), 200, 1, 0, 120);
    let buffers = arena();
    let _kind = held(kind);
    let mut dev = Device::new(&storage, &buffers);
    let mut reader = storage.register().unwrap();
    let mut draws = SplitMix64::new(7);
    let mut sectors = Vec::new();
    let mut failed = vec![0; planted];
    let (mut gets, mut hits) = (0, 0);
    let mut out = Vec::with_capacity(16);
    for request in 0..REQUESTS {
        if request == WARM {
            for n in 0..KEYS {
                if sectors.len() == planted {
                    break;
                }
                if let Ok(lease) = lookup(&mut reader, &pool_key(n), 3) {
                    sectors.push(start(&storage, lease.id().slot_index()));
                }
            }
            assert_eq!(sectors.len(), planted);
            dev.control.clear_capture();
        }
        let n = draws.next_u64() % KEYS;
        let counted = u64::from(request >= WARM);
        gets += counted;
        match lookup(&mut reader, &pool_key(n), 3) {
            Ok(lease) => {
                dev.volume.read(lease, u64::MAX).unwrap();
                let (mut struck, mut end) = (Vec::new(), None);
                for _ in 0..64 {
                    afflict(&dev.control, &sectors, &mut struck);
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
    let clean = pool(DeviceKind::Nvme, 0);
    let planted = pool(DeviceKind::Nvme, 4);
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
    let kept = pool(DeviceKind::Ebs, 4);
    assert!(
        kept.failed.iter().all(|failed| *failed > 1) && share(&clean) - share(&kept) > 0.004,
        "on ebs the object stays: {:?} failed GETs a sector, {} hits",
        kept.failed,
        kept.hits
    );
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
    let (mut ran, mut more) = ([false; 5], 0);
    for call in 0..10 {
        let report = least(&storage);
        assert_eq!(report.evicted, 0, "{call}: {report:?}");
        more += usize::from(report.more_work);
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
    assert!(more >= 5, "{more} of ten calls report more work");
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
    let reports: Vec<_> = (0..6).map(|_| maintain(&storage)).collect();
    let tried: Vec<_> = reports
        .iter()
        .map(|report| (report.evicted, report.replacing))
        .collect();
    assert_eq!(tried, [(0, 1), (0, 0), (0, 1), (0, 0), (0, 1), (0, 0)]);
    assert!(
        reports[1..].iter().all(|report| !report.more_work),
        "{reports:?}"
    );
    assert!(!missing(&storage, 1));
    attempt.abort();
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

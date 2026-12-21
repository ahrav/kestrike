//! The warm-attach tests inject a device read error or zero one media unit across a multi-unit checkpoint and a
//! three-block suffix.

use super::*;
use crate::host::fallback::{Account, Verdict, decide};
use crate::storage::device::{BlockWrite, DeviceStatus};
use crate::storage::recovery::Labeled;
use crate::storage::volume_fixture::OneBlock;

const SLOTS: usize = 256;
const PREFIX: u64 = 40;
const SLOT_UNITS: u32 = 6;
const COUNT: u8 = 200;
const REMOVED: [u8; 3] = [7, 11, 13];
const CERTIFIED: u64 = 2;

/// The completion status word encodes an unrecovered read error with status code type 2 and status code 0x81.
const UNRECOVERED_READ: u16 = (2 << 9) | (0x81 << 1);

fn roomy(commands: u32) -> Storage<TestPlatform> {
    use crate::storage::publish_tests::{PAGE, index_config, storage_config, storage_from};
    let fills = [2];
    let index = crate::index::IndexConfig {
        fills: &fills,
        ..index_config(&[SLOTS], (1, 1), 1)
    };
    let mut volume = crate::storage::volume::test_volume_with((SLOTS + 1) * IO_UNIT, PREFIX, SLOTS);
    volume.metadata_commands = commands;
    volume.recovery.jobs = (crate::storage::checkpoint::WINDOWS + 1) as u32;
    volume.recovery.adopt = volume.recovery.jobs;
    let config = crate::storage::StorageConfig {
        lease_limit: 16,
        volume,
        ..storage_config(SLOTS)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

struct Scene {
    store: Media,
    named: NamedCheckpoint,
    layout: Layout,
    suffix: Suffix,
    format: crate::storage::recovery::FormatId,
}

fn written() -> Scene {
    let store = media(crate::storage::volume_fixture::MEDIA);
    let storage = roomy(2);
    let buffers = arena_maintaining(2, crate::storage::volume_fixture::maintenance_len());
    let mut dev = Device::over(&storage, &buffers, Rc::clone(&store));
    for n in 1..=COUNT {
        drop(
            crate::storage::publication_tests::publish(&storage, &mut dev, &key(n), &[n; 40])
                .unwrap(),
        );
        let mut budget = crate::storage::budget::WorkBudget::new(1 << 20);
        storage
            .service_fills(crate::index::ShardIndex(0), 8, &mut budget)
            .unwrap();
    }
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    assert_eq!(entries.len(), usize::from(COUNT));
    let session = dev.volume.authority.session().get();
    let layout = Layout {
        units: PREFIX,
        slots: 3,
        slot_units: SLOT_UNITS,
        entries: (SLOT_UNITS - 1) * crate::failover::records::UNIT_ENTRIES as u32,
    };
    storage.set_attached_layout(layout).unwrap();
    let mut possible = PossiblyNamed::new((shard(), session), layout, None);
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: 9,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), dev.volume.metadata.area.block_write()),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    assert_eq!(stage.units().len() as u32, SLOT_UNITS);
    for unit in 0..SLOT_UNITS {
        dev.volume
            .stage_unit_write(&possible, &mut stage, unit)
            .unwrap();
        let mut out = Vec::with_capacity(16);
        let done = (0..1000)
            .find_map(|_| {
                crate::storage::volume_fixture::step(&mut dev.volume, &dev.control, &mut out);
                dev.volume.take_unit()
            })
            .expect("the unit write ends");
        assert_eq!(
            done,
            crate::storage::volume::checkpoint::UnitDone::Written {
                slot: stage.slot(),
                unit
            }
        );
    }
    let named = stage.named();
    let area = dev.volume.metadata.area.block_write();
    for (lsn, n) in (0u64..).zip(REMOVED) {
        let gone = entries
            .iter()
            .find(|entry| entry.key == key(n))
            .expect("the key was captured");
        let block = Block {
            shard: shard(),
            session,
            lsn,
        };
        let record = remove(gone, Cause::Invalidate);
        let packed = match area {
            BlockWrite::Sealed => packed_sectored_at(block, lsn, std::slice::from_ref(&record)),
            BlockWrite::Atomic => packed_at(block, [(lsn, &record)]),
        };
        plant_suffix(&store, &layout, lsn, &packed);
    }
    let suffix = Suffix {
        session,
        start: 0,
        certified: CERTIFIED,
        end: REMOVED.len() as u64,
    };
    let blocks = crate::storage::recovery::Layout {
        unit: IO_UNIT as u32,
        metadata_units: PREFIX,
    };
    let roots = crate::storage::volume_fixture::decoded_roots(&store, blocks);
    let format = roots
        .into_iter()
        .flatten()
        .next()
        .expect("a root decodes")
        .0;
    Scene {
        store,
        named,
        layout,
        suffix,
        format,
    }
}

/// One place of the prefix that a warm attach reads: a unit of the named slot or a block of the suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Unit(u32),
    Block(u64),
}

impl Place {
    fn start(self, scene: &Scene) -> u64 {
        match self {
            Self::Unit(unit) => {
                (crate::failover::records::FIRST_SLOT_UNIT
                    + u64::from(scene.named.slot) * u64::from(scene.layout.slot_units)
                    + u64::from(unit))
                    * IO_UNIT as u64
            }
            Self::Block(lsn) => block_start(&scene.layout, lsn) as u64,
        }
    }
}

fn places() -> Vec<Place> {
    let units = (0..SLOT_UNITS).map(Place::Unit);
    units
        .chain((0..REMOVED.len() as u64).map(Place::Block))
        .collect()
}

/// What one attach showed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    outcome: MetadataOutcome,
    installed: u64,
    resident: usize,
    hits: Vec<u8>,
    writes: usize,
    faulted: bool,
    warm: WarmReport,
    droppable: bool,
    verdict: Verdict,
}

const ATTEMPTS: [u32; 3] = [400, 402, 404];

/// Attaches warm over `store` under `label` at the session of `attempt`, plants `fault`'s status on the read that
/// starts at its place, ticks the load to its end, and looks every published key up when the load opened.
fn attach(
    scene: &Scene,
    store: &Media,
    under: (u32, Labeled),
    fault: Option<(Place, DeviceStatus)>,
) -> Shown {
    attach_reading(scene, store, under, fault, IO_UNIT as u32)
}

/// [`attach`] whose slot reads span `window` bytes.
fn attach_reading(
    scene: &Scene,
    store: &Media,
    (attempt, label): (u32, Labeled),
    fault: Option<(Place, DeviceStatus)>,
    window: u32,
) -> Shown {
    let storage = roomy(1);
    let buffers = match window as usize {
        IO_UNIT => arena_with(4, 9),
        _ => arena_maintaining(1, window),
    };
    let session = crate::storage::recovery::session_at(1, attempt);
    let mut authority = crate::storage::ServingAuthority::fixture_under(session).labeled(label);
    let source = naming(scene.named, scene.layout, vec![scene.suffix]);
    authority.warm = source(&authority.session).map(Box::new);
    let (mut volume, control) =
        crate::storage::volume_fixture::attach_under(&storage, &buffers, store, authority)
            .expect("attach");
    PARK.with(|park| park.set(true));
    to_the_root_gate(&mut volume, &control);
    let mut faulted = false;
    for _ in 0..512 {
        if !volume.readiness().initializing() {
            break;
        }
        if !faulted && let Some((place, status)) = fault {
            let at = place.start(scene);
            let read = slot_submitted(&control)
                .into_iter()
                .find(|(_, start)| *start == at);
            if let Some((token, _)) = read {
                control.fault(token, Fault::Status(status));
                faulted = true;
            }
        }
        super::super::tests::tick(&mut volume, &control);
    }
    let outcome = volume.metadata_outcome();
    let warm = volume.recovery_report().warm;
    let droppable = volume.recovery.warm_droppable();
    let verdict = decide(&Account {
        outcome,
        cause: warm.cause,
        unread_units: warm.unread_units,
        unread_blocks: warm.suffix_missed,
        authority: crate::failover::serving::State::Recovering,
        identity: true,
        covered: true,
        cold_root: warm.cold_root,
    });
    let mut hits = Vec::new();
    if outcome == MetadataOutcome::Open {
        live(&storage, &mut volume);
        let mut reader = storage.register().unwrap();
        for n in 1..=COUNT {
            match lookup(&mut reader, &key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(&mut volume, &control, &lease);
                    assert_eq!(delivered.status, ReadStatus::Complete, "key {n}");
                    assert_eq!(
                        delivered.bytes,
                        [&key(n)[..4], &[n; 40][..]].concat(),
                        "key {n}"
                    );
                    hits.push(n);
                }
                Err(LookupError::Missing) => {}
                Err(other) => panic!("key {n}: {other:?}"),
            }
        }
    }
    let shown = Shown {
        outcome,
        installed: warm.installed,
        resident: resident(&storage),
        hits,
        writes: writes(&control),
        faulted,
        warm,
        droppable,
        verdict,
    };
    PARK.with(|park| park.set(false));
    shown
}

/// A copy of the scene's media with the 4096 bytes at `place` zeroed.
fn zeroed(scene: &Scene, place: Place) -> Media {
    let copy: Media = Rc::new(std::cell::RefCell::new(scene.store.borrow().clone()));
    let start = place.start(scene) as usize;
    copy.borrow_mut()[start..start + IO_UNIT].fill(0);
    copy
}

fn kept() -> Vec<u8> {
    (1..=COUNT).filter(|n| !REMOVED.contains(n)).collect()
}

fn areas() -> [BlockWrite; 2] {
    [BlockWrite::Atomic, BlockWrite::Sealed]
}

const INVALID_FIELD: u16 = 0x02 << 1;
const WRITE_FAULT: u16 = (2 << 9) | (0x80 << 1);
const DEALLOCATED_BLOCK: u16 = (2 << 9) | (0x87 << 1);

fn statuses() -> [DeviceStatus; 7] {
    [
        DeviceStatus::Kernel(-5),
        DeviceStatus::Nvme(INVALID_FIELD),
        DeviceStatus::Nvme(WRITE_FAULT),
        DeviceStatus::Nvme(DEALLOCATED_BLOCK),
        DeviceStatus::Nvme(UNRECOVERED_READ),
        DeviceStatus::Nvme(UNRECOVERED_READ | 0x8000),
        DeviceStatus::Nvme(UNRECOVERED_READ | 0x0001),
    ]
}

/// Whether `word` holds status code 0x81 in bits 8:1 and status code type 2 in bits 11:9.
fn names_an_unrecovered_read(word: u16) -> bool {
    (word >> 1) & 0xFF == 0x81 && (word >> 9) & 0x7 == 2
}

fn reads_lost(label: Labeled, place: Place, status: DeviceStatus) -> bool {
    matches!(label, Labeled::Committed(_))
        && matches!(place, Place::Unit(_))
        && matches!(status, DeviceStatus::Nvme(word) if names_an_unrecovered_read(word))
}

/// Bit 0 and bits 15:12 lie outside the two status fields, so 32 words encode the same unrecovered read error.
#[test]
fn the_status_words_of_code_0x81_and_type_2_alone_read_as_an_unrecovered_read_error() {
    let mut held = 0;
    for word in 0..=u16::MAX {
        let reads = DeviceStatus::Nvme(word).unrecovered_read();
        assert_eq!(reads, names_an_unrecovered_read(word), "{word:#06x}");
        held += u32::from(reads);
    }
    assert_eq!(held, 32);
    for result in [-61, -5, 0, 0x502, 4096, i32::MIN, i32::MAX] {
        assert!(!DeviceStatus::Kernel(result).unrecovered_read(), "{result}");
    }
}

fn line(tag: &str, shown: &Shown) -> String {
    format!(
        "{tag} outcome={:?} installed={} resident={} hits={} writes={} failed_units={} unread_units={} \
         suffix_damage={} suffix_tails={} suffix_unread={} suffix_missed={} first_damage={:?} cause={:?} \
         cold_root={} droppable={} verdict={:?}",
        shown.outcome,
        shown.installed,
        shown.resident,
        shown.hits.len(),
        shown.writes,
        shown.warm.failed_units,
        shown.warm.unread_units,
        shown.warm.suffix_damage,
        shown.warm.suffix_tails,
        shown.warm.suffix_unread,
        shown.warm.suffix_missed,
        shown.warm.first_damage,
        shown.warm.cause,
        shown.warm.cold_root,
        shown.droppable,
        shown.verdict,
    )
}

/// With `OUTSIDE_PROBE` set, prints one line for each area, label, place and form of damage.
#[test]
fn outside_probe_prints_each_place_under_each_form() {
    if std::env::var_os("OUTSIDE_PROBE").is_none() {
        return;
    }
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = written();
        for label in [Labeled::Shared, Labeled::Committed(scene.format)] {
            let name = match label {
                Labeled::Shared => "shared",
                _ => "committed",
            };
            let under = (ATTEMPTS[0], label);
            let clean = attach(&scene, &scene.store, under, None);
            println!(
                "{}",
                line(&format!("OUTSIDE {area:?} {name} clean -"), &clean)
            );
            for place in places() {
                for status in statuses() {
                    let shown = attach(&scene, &scene.store, under, Some((place, status)));
                    let tag = format!("OUTSIDE {area:?} {name} {place:?} unread:{status:?}");
                    println!("{}", line(&tag, &shown));
                }
                let shown = attach(&scene, &zeroed(&scene, place), under, None);
                let tag = format!("OUTSIDE {area:?} {name} {place:?} zeroed");
                println!("{}", line(&tag, &shown));
            }
            if matches!(label, Labeled::Committed(_)) {
                for units in wide_reads(&scene) {
                    let fault = (
                        Place::Unit(units.start),
                        DeviceStatus::Nvme(UNRECOVERED_READ),
                    );
                    let shown = attach_reading(&scene, &scene.store, under, Some(fault), WIDE);
                    let tag = format!(
                        "OUTSIDE {area:?} {name} Units({units:?}) wide:{:?}",
                        fault.1
                    );
                    println!("{}", line(&tag, &shown));
                }
            }
        }
    }
}

fn held(shown: &Shown) -> bool {
    shown.outcome == MetadataOutcome::Unloadable(LoadRefusal::Unreadable)
        && (shown.installed, shown.resident, shown.writes) == (0, 0, 0)
        && !shown.droppable
        && matches!(shown.verdict, Verdict::Hold(_))
}

/// A failed read of one slot unit or one suffix block holds the load at each of three attaches over the same media,
/// under both block writes. The test covers all seven statuses for suffix blocks and shared-label slot units. For
/// committed-label slot units, it covers statuses for which `status.unrecovered_read()` returns `false`.
#[test]
fn a_read_the_device_fails_at_one_unit_or_block_holds_the_load_at_every_attach() {
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = written();
        let before = scene.store.borrow().clone();
        for label in [Labeled::Shared, Labeled::Committed(scene.format)] {
            let clean = attach(&scene, &scene.store, (ATTEMPTS[0], label), None);
            assert_eq!(clean.outcome, MetadataOutcome::Open, "{area:?} {label:?}");
            assert_eq!(clean.hits, kept(), "{area:?} {label:?}");
            for place in places() {
                let mut shows = Vec::new();
                for status in statuses() {
                    if reads_lost(label, place, status) {
                        continue;
                    }
                    for attempt in ATTEMPTS {
                        let fault = Some((place, status));
                        let shown = attach(&scene, &scene.store, (attempt, label), fault);
                        let case = format!("{area:?} {label:?} {place:?} {status:?} {attempt}");
                        assert!(shown.faulted, "{case}: the read is submitted and faulted");
                        assert!(held(&shown), "{case}: {shown:?}");
                        let unread = match place {
                            Place::Unit(_) => (1, 0),
                            Place::Block(_) => (0, 1),
                        };
                        assert_eq!(
                            (shown.warm.unread_units, shown.warm.suffix_missed),
                            unread,
                            "{case}"
                        );
                        assert!(*scene.store.borrow() == before, "{case}: the media");
                        shows.push(shown);
                    }
                }
                assert!(
                    shows.iter().all(|shown| *shown == shows[0]),
                    "{area:?} {label:?} {place:?}: every status and attach shows the same"
                );
            }
        }
    }
}

/// The same places with their 4096 bytes zeroed on the media: unit 0 loses no entry, a data unit loses the entries
/// with a row on it and the five data units lose each kept key once between them, a suffix block below the certified
/// end refuses `StaleWrite` with a verdict of drop, and the block at the certified end is the suffix's tail.
#[test]
fn a_unit_whose_bytes_fail_their_checks_costs_its_rows_and_a_block_below_the_certified_end_drops() {
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = written();
        for label in [Labeled::Shared, Labeled::Committed(scene.format)] {
            let under = (ATTEMPTS[0], label);
            let mut lost = Vec::new();
            for place in places() {
                let shown = attach(&scene, &zeroed(&scene, place), under, None);
                let case = format!("{area:?} {label:?} {place:?}: {shown:?}");
                match place {
                    Place::Unit(0) => {
                        assert_eq!(shown.outcome, MetadataOutcome::Open, "{case}");
                        assert_eq!(shown.hits, kept(), "{case}");
                        assert_eq!(shown.warm.failed_units, 1, "{case}");
                    }
                    Place::Unit(_) => {
                        assert_eq!(shown.outcome, MetadataOutcome::Open, "{case}");
                        assert_eq!(
                            (shown.warm.failed_units, shown.warm.unread_units),
                            (1, 0),
                            "{case}"
                        );
                        assert_eq!(shown.installed, shown.hits.len() as u64, "{case}");
                        let gone = kept().into_iter().filter(|n| !shown.hits.contains(n));
                        let gone: Vec<u8> = gone.collect();
                        assert_eq!(shown.hits.len() + gone.len(), kept().len(), "{case}");
                        assert!(
                            (1..=crate::failover::records::UNIT_ENTRIES as usize)
                                .contains(&gone.len()),
                            "{case}"
                        );
                        lost.extend(gone);
                    }
                    Place::Block(lsn) if lsn < CERTIFIED => {
                        let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
                        assert_eq!(shown.outcome, stale, "{case}");
                        assert_eq!((shown.installed, shown.resident), (0, 0), "{case}");
                        assert_eq!(shown.warm.cause, Some(LoadCause::Saved), "{case}");
                        assert!(shown.droppable, "{case}");
                        assert_eq!(shown.verdict, Verdict::Drop, "{case}");
                    }
                    Place::Block(_) => {
                        assert_eq!(shown.outcome, MetadataOutcome::Open, "{case}");
                        let mut with_tail = kept();
                        with_tail.push(REMOVED[2]);
                        with_tail.sort_unstable();
                        assert_eq!(shown.hits, with_tail, "{case}");
                    }
                }
            }
            lost.sort_unstable();
            assert_eq!(
                lost,
                kept(),
                "{area:?} {label:?}: each kept key is lost by one unit"
            );
        }
    }
}

/// Under a committed label, a slot unit whose read the device ends with an unrecovered read error loads as the same
/// unit with zeroed bytes does, at each of three attaches and under both block writes, and the media stay as written.
#[test]
fn under_a_committed_label_a_slot_unit_with_an_unrecovered_read_error_loads_as_its_zeroed_bytes_do()
{
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = written();
        let before = scene.store.borrow().clone();
        let label = Labeled::Committed(scene.format);
        let mut lost = Vec::new();
        for unit in 0..SLOT_UNITS {
            let place = Place::Unit(unit);
            let zero = attach(&scene, &zeroed(&scene, place), (ATTEMPTS[0], label), None);
            assert_eq!(zero.outcome, MetadataOutcome::Open, "{area:?} {place:?}");
            lost.extend(kept().into_iter().filter(|n| !zero.hits.contains(n)));
            let statuses = statuses().into_iter();
            for status in statuses.filter(|status| reads_lost(label, place, *status)) {
                for attempt in ATTEMPTS {
                    let fault = Some((place, status));
                    let shown = attach(&scene, &scene.store, (attempt, label), fault);
                    let case = format!("{area:?} {place:?} {status:?} {attempt}");
                    assert!(shown.faulted, "{case}: the read is submitted and faulted");
                    let unfaulted = Shown {
                        faulted: false,
                        ..shown
                    };
                    assert_eq!(unfaulted, zero, "{case}");
                    assert!(*scene.store.borrow() == before, "{case}: the media");
                }
            }
        }
        lost.sort_unstable();
        assert_eq!(lost, kept(), "{area:?}: each kept key is lost by one unit");
    }
}

/// Under a committed label with slot reads of up to 16,384 bytes, an unrecovered read error on a read loads as the
/// units of that read with zeroed bytes do. A read ends at a multiple of 16,384 device bytes or at the slot's end.
#[test]
fn under_a_committed_label_an_unrecovered_read_error_costs_the_rows_of_every_unit_of_its_read() {
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = written();
        let label = Labeled::Committed(scene.format);
        let under = (ATTEMPTS[0], label);
        let clean = attach_reading(&scene, &scene.store, under, None, WIDE);
        assert_eq!(clean.hits, kept(), "{area:?}");
        let mut lost = Vec::new();
        let reads = wide_reads(&scene);
        assert!(reads.iter().any(|units| units.len() > 1), "{reads:?}");
        for units in reads {
            let copy = zeroed(&scene, Place::Unit(units.start));
            for unit in units.clone().skip(1) {
                let start = Place::Unit(unit).start(&scene) as usize;
                copy.borrow_mut()[start..start + IO_UNIT].fill(0);
            }
            let zero = attach_reading(&scene, &copy, under, None, WIDE);
            assert_eq!(zero.outcome, MetadataOutcome::Open, "{area:?} {units:?}");
            let data = units.clone().filter(|&unit| unit > 0).count() as u32;
            assert_eq!(
                zero.warm.failed_units,
                units.len() as u32,
                "{area:?} {units:?}"
            );
            let gone: Vec<u8> = kept()
                .into_iter()
                .filter(|n| !zero.hits.contains(n))
                .collect();
            let rows = data as usize * crate::failover::records::UNIT_ENTRIES as usize;
            assert!(
                gone.len() <= rows,
                "{area:?} {units:?}: {} keys lost",
                gone.len()
            );
            lost.extend(gone);
            let fault = Some((
                Place::Unit(units.start),
                DeviceStatus::Nvme(UNRECOVERED_READ),
            ));
            let shown = attach_reading(&scene, &scene.store, under, fault, WIDE);
            assert!(
                shown.faulted,
                "{area:?} {units:?}: the read is submitted and faulted"
            );
            let unfaulted = Shown {
                faulted: false,
                ..shown
            };
            assert_eq!(unfaulted, zero, "{area:?} {units:?}");
        }
        lost.sort_unstable();
        assert_eq!(lost, kept(), "{area:?}: each kept key is lost by one read");
    }
}

const WIDE: u32 = 4 * IO_UNIT as u32;

/// The slot units each read of up to [`WIDE`] bytes holds: a read ends at a multiple of [`WIDE`] device bytes or at
/// the slot's end.
fn wide_reads(scene: &Scene) -> Vec<std::ops::Range<u32>> {
    let base = (Place::Unit(0).start(scene) / IO_UNIT as u64) as u32;
    let mut reads = Vec::new();
    let mut first = 0;
    while first < SLOT_UNITS {
        let end = (first + 4 - (base + first) % 4).min(SLOT_UNITS);
        reads.push(first..end);
        first = end;
    }
    reads
}

#[path = "outside_label_tests.rs"]
mod outside_label_tests;

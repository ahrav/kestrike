//! The tests check label handling after a foreign write to a single-reach device.
//!
//! Each case plants one writer's bytes on a copy of the scene's media and tests three opens: warm with the committed
//! label, warm with the shared label, and cold with the committed label.

use super::*;
use crate::failover::loss::{Evidence, single_reach};
use crate::failover::records::{
    ACTIVATION_UNIT, FIRST_SLOT_UNIT, Label, LabelState, ROOT_UNITS, Reach, ShardRecord,
};
use crate::failover::retire::Target;
use crate::storage::volume::activation::Activation;

type Loss = crate::failover::loss::Decision;

/// The pool's device bytes: the prefix and the payload.
const POOL: usize = (PREFIX as usize + SLOTS + 1) * IO_UNIT;
const SECTOR: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Writer {
    /// One sector at block 0: a master boot record or a disk signature.
    Sector,
    /// 1,024 bytes at byte 4,096: a software array's superblock.
    Array,
    /// A GUID partition table: the first 34 sectors and the pool's last 33.
    Table,
    /// A volume manager's label: four zeroed sectors with the label in the second, and a metadata header at byte
    /// 4,096.
    Manager,
    Area,
    /// The root area, the activation unit and the first two units of the first checkpoint slot.
    Head,
    Megabyte,
    Whole,
}

const WRITERS: [Writer; 8] = [
    Writer::Sector,
    Writer::Array,
    Writer::Table,
    Writer::Manager,
    Writer::Area,
    Writer::Head,
    Writer::Megabyte,
    Writer::Whole,
];

fn put(bytes: &mut [u8], at: usize, text: &[u8]) {
    bytes[at..at + text.len()].copy_from_slice(text);
}

impl Writer {
    /// Returns the count of bytes the writer covered.
    fn write(self, bytes: &mut [u8]) -> usize {
        let none = 0..0;
        let spans: [std::ops::Range<usize>; 2] = match self {
            Self::Sector => [0..SECTOR, none],
            Self::Array => [IO_UNIT..IO_UNIT + 2 * SECTOR, none],
            Self::Table => [0..34 * SECTOR, POOL - 33 * SECTOR..POOL],
            Self::Manager => [0..4 * SECTOR, IO_UNIT..IO_UNIT + SECTOR],
            Self::Area => [0..ROOT_UNITS as usize * IO_UNIT, none],
            Self::Head => [0..(FIRST_SLOT_UNIT as usize + 2) * IO_UNIT, none],
            Self::Megabyte => [0..1 << 20, none],
            Self::Whole => [0..bytes.len(), none],
        };
        for span in &spans {
            bytes[span.clone()].fill(0);
        }
        match self {
            Self::Sector => put(bytes, 510, &[0x55, 0xAA]),
            Self::Array => put(bytes, IO_UNIT, &[0xFC, 0x4E, 0x2B, 0xA9]),
            Self::Table => {
                put(bytes, 510, &[0x55, 0xAA]);
                put(bytes, SECTOR, b"EFI PART");
                put(bytes, POOL - SECTOR, b"EFI PART");
            }
            Self::Manager => {
                put(bytes, SECTOR, b"LABELONE");
                put(bytes, IO_UNIT + 4, b" LVM2 x[5A%r0N*>");
            }
            Self::Area | Self::Head | Self::Megabyte | Self::Whole => {}
        }
        spans.iter().map(std::ops::Range::len).sum()
    }
}

/// Rebuilds the writing tenure's session from its number `g * 2^32 + 2n + 2`.
fn written_under(scene: &Scene) -> crate::storage::Session {
    let session = scene.suffix.session;
    let attempt = ((session & u64::from(u32::MAX)) - 2) / 2;
    let rebuilt = crate::storage::recovery::session_at(session >> 32, attempt as u32);
    assert_eq!(rebuilt.get(), session, "premise: the session rebuilds");
    rebuilt
}

/// The opening tenure's shard record: single reach and a committed label of the scene's format ID.
fn held_record(scene: &Scene) -> ShardRecord {
    ShardRecord {
        reach: Reach::Instance,
        spare: None,
        standby: None,
        generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
        attempts: ATTEMPTS[0],
        label: Some(Label {
            state: LabelState::Committed,
            id: scene.format,
        }),
        ..record()
    }
}

/// The scene contains the writing tenure's activation record at `ACTIVATION_UNIT`.
fn activated() -> Scene {
    let scene = written();
    let mut unit = [0; IO_UNIT];
    Activation::of(held_record(&scene).active, &written_under(&scene))
        .encode(Crc32c::detect(), &mut unit);
    let at = ACTIVATION_UNIT as usize * IO_UNIT;
    scene.store.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&unit);
    scene
}

fn copy_of(store: &Media) -> Media {
    Rc::new(std::cell::RefCell::new(store.borrow().clone()))
}

fn planted(scene: &Scene, writer: Writer) -> (Media, usize) {
    let copy = copy_of(&scene.store);
    let covered = writer.write(&mut copy.borrow_mut());
    (copy, covered)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Beyond {
    /// The activation unit decodes as the record the writing tenure wrote for the shard record's volume.
    activation: bool,
    /// Unit 0 of the named slot verifies its header under the shard's checkpoint key at the record's generation.
    unit: bool,
    last: bool,
}

impl Beyond {
    fn recorded(self) -> bool {
        self.activation || self.unit || self.last
    }
}

fn beyond(scene: &Scene, store: &Media, area: BlockWrite) -> Beyond {
    use crate::storage::recovery::checkpoint::{key, sectored_key};
    let held = held_record(scene);
    let bytes = store.borrow();
    let at = ACTIVATION_UNIT as usize * IO_UNIT;
    let wrote = Activation::of(held.active, &written_under(scene));
    let activation = Activation::decode(Crc32c::detect(), &bytes[at..at + IO_UNIT]) == Ok(wrote);
    let config = RecordConfig {
        chunk_len: UNIT_LEN as u32,
    };
    let config = config.validate().expect("a unit is a valid chunk length");
    let named = match area {
        BlockWrite::Atomic => key(shard()),
        BlockWrite::Sealed => sectored_key(shard()),
    };
    let verifies = |unit: u32| {
        let at = Place::Unit(unit).start(scene) as usize;
        claim_header(Crc32c::detect(), &config, &bytes[at..at + IO_UNIT]).is_ok_and(|claimed| {
            claimed.identity.key == named && claimed.identity.session >> 32 == held.generation.get()
        })
    };
    Beyond {
        activation,
        unit: verifies(0),
        last: verifies(SLOT_UNITS - 1),
    }
}

/// Opens `store` cold under `label` and returns the outcome with the count of device writes.
fn cold(store: &Media, label: Labeled) -> (MetadataOutcome, usize) {
    let storage = roomy(1);
    let buffers = arena_with(4, 9);
    let session = crate::storage::recovery::session_at(1, ATTEMPTS[0]);
    let authority = crate::storage::ServingAuthority::fixture_under(session).labeled(label);
    let (mut volume, control) =
        crate::storage::volume_fixture::attach_under(&storage, &buffers, store, authority)
            .expect("attach");
    for _ in 0..512 {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        super::super::super::tests::tick(&mut volume, &control);
    }
    (volume.metadata_outcome(), writes(&control))
}

/// The loss decision for a committed-label open that ended `outcome`, or `None` where the outcome is no evidence.
fn judged(scene: &Scene, outcome: MetadataOutcome) -> Option<Loss> {
    let held = held_record(scene);
    let evidence = Evidence::opened(outcome, held.label, Target::of(&held))?;
    Some(single_reach(&held, &evidence))
}

struct Seen {
    covered: usize,
    roots: [bool; 2],
    committed: Shown,
    shared: Shown,
    cold: (MetadataOutcome, usize),
    loss: Option<Loss>,
    beyond: Beyond,
    records: usize,
}

fn seen(scene: &Scene, writer: Writer, area: BlockWrite) -> Seen {
    let (store, covered) = planted(scene, writer);
    let before = store.borrow().clone();
    let blocks = crate::storage::recovery::Layout {
        unit: IO_UNIT as u32,
        metadata_units: PREFIX,
    };
    let roots =
        crate::storage::volume_fixture::decoded_roots(&store, blocks).map(|root| root.is_some());
    let label = Labeled::Committed(scene.format);
    let committed = attach(scene, &store, (ATTEMPTS[0], label), None);
    assert!(
        *store.borrow() == before,
        "{writer:?}: a warm open writes nothing"
    );
    let shared = attach(scene, &store, (ATTEMPTS[0], Labeled::Shared), None);
    assert!(
        *store.borrow() == before,
        "{writer:?}: a warm open writes nothing"
    );
    let first = PREFIX * IO_UNIT as u64;
    let records = crate::storage::outside_scan::read(&store.borrow(), first, 8192)
        .found
        .len();
    Seen {
        covered,
        roots,
        loss: judged(scene, committed.outcome),
        committed,
        shared,
        cold: cold(&copy_of(&store), label),
        beyond: beyond(scene, &store, area),
        records,
    }
}

fn row(tag: &str, seen: &Seen) -> String {
    let warm = |shown: &Shown| {
        format!(
            "{:?} installed={} hits={} writes={} verdict={:?}",
            shown.outcome,
            shown.installed,
            shown.hits.len(),
            shown.writes,
            shown.verdict
        )
    };
    format!(
        "{tag} covered={} roots={:?} committed=[{}] shared=[{}] cold={:?} loss={} activation={} unit0={} \
         last={} records={}",
        seen.covered,
        seen.roots,
        warm(&seen.committed),
        warm(&seen.shared),
        seen.cold,
        match seen.loss {
            None => "none".to_owned(),
            Some(Loss::Provision(request)) => format!("provision:g{}", request.generation.get()),
            Some(other) => format!("{other:?}"),
        },
        seen.beyond.activation,
        seen.beyond.unit,
        seen.beyond.last,
        seen.records,
    )
}

/// With `OUTSIDE_PROBE` set, prints one line for each area and writer, and one for the scene as written.
#[test]
fn outside_probe_prints_each_writer_under_each_label() {
    if std::env::var_os("OUTSIDE_PROBE").is_none() {
        return;
    }
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = activated();
        println!(
            "OUTSIDE {area:?} scene slot={} pool={POOL} media={}",
            scene.named.slot,
            scene.store.borrow().len()
        );
        let label = Labeled::Committed(scene.format);
        let clean = attach(&scene, &scene.store, (ATTEMPTS[0], label), None);
        println!("OUTSIDE {area:?} clean {}", line("committed", &clean));
        for writer in WRITERS {
            let seen = seen(&scene, writer, area);
            println!("{}", row(&format!("OUTSIDE {area:?} {writer:?}"), &seen));
        }
    }
}

fn names_generation_two(loss: Option<Loss>) -> bool {
    matches!(loss, Some(Loss::Provision(request)) if request.generation.get() == 2)
}

/// Under a committed label a write over both root blocks ends the warm and the cold open `BlankDevice` with no device
/// write, and the loss decision names generation 2. Under the shared label the same bytes load every kept key.
#[test]
fn a_write_over_both_root_blocks_reads_blank_under_a_committed_label_and_loads_under_the_shared_label()
 {
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = activated();
        for writer in [Writer::Table, Writer::Manager, Writer::Area] {
            let seen = seen(&scene, writer, area);
            let case = format!("{area:?} {writer:?}");
            assert_eq!(seen.roots, [false, false], "{case}");
            let committed = &seen.committed;
            assert_eq!(committed.outcome, MetadataOutcome::BlankDevice, "{case}");
            assert_eq!((committed.installed, committed.writes), (0, 0), "{case}");
            assert_eq!(seen.cold, (MetadataOutcome::BlankDevice, 0), "{case}");
            assert!(names_generation_two(seen.loss), "{case}: {:?}", seen.loss);
            assert_eq!(seen.shared.outcome, MetadataOutcome::Open, "{case}");
            assert_eq!(seen.shared.hits, kept(), "{case}");
            assert_eq!(seen.shared.writes, 0, "{case}");
            assert_eq!(seen.records, usize::from(COUNT), "{case}");
            let whole = Beyond {
                activation: true,
                unit: true,
                last: true,
            };
            assert_eq!(seen.beyond, whole, "{case}");
        }
    }
}

/// A write over one root block leaves the other root: both labels open warm with every kept key, and the open's
/// outcome is no loss evidence.
#[test]
fn a_write_over_one_root_block_opens_warm_under_both_labels() {
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = activated();
        for (writer, roots) in [
            (Writer::Sector, [false, true]),
            (Writer::Array, [true, false]),
        ] {
            let seen = seen(&scene, writer, area);
            let case = format!("{area:?} {writer:?}");
            assert_eq!(seen.roots, roots, "{case}");
            for shown in [&seen.committed, &seen.shared] {
                assert_eq!(shown.outcome, MetadataOutcome::Open, "{case}");
                assert_eq!(shown.hits, kept(), "{case}");
                assert_eq!(shown.writes, 0, "{case}");
            }
            assert_eq!(seen.loss, None, "{case}");
        }
    }
}

/// A write through the first two units of the named slot reads blank under a committed label. Under the shared
/// label it loads every kept key but the rows of one unit, and the slot's last unit still verifies.
#[test]
fn a_write_into_the_named_slot_reads_blank_where_the_shared_label_loads_the_other_units() {
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = activated();
        assert_eq!(scene.named.slot, 0, "premise: the named slot is the first");
        let seen = seen(&scene, Writer::Head, area);
        assert_eq!(
            seen.committed.outcome,
            MetadataOutcome::BlankDevice,
            "{area:?}"
        );
        assert!(names_generation_two(seen.loss), "{area:?}: {:?}", seen.loss);
        assert_eq!(seen.shared.outcome, MetadataOutcome::Open, "{area:?}");
        let lost = kept().len() - seen.shared.hits.len();
        let rows = crate::failover::records::UNIT_ENTRIES as usize;
        assert!((1..=rows).contains(&lost), "{area:?}: {lost} keys lost");
        let tail = Beyond {
            activation: false,
            unit: false,
            last: true,
        };
        assert_eq!(seen.beyond, tail, "{area:?}");
        assert_eq!(seen.records, usize::from(COUNT), "{area:?}");
    }
}

/// A device that lost its pool's bytes reads blank by its roots, and nothing past them verifies.
#[test]
fn a_device_without_its_pool_reads_blank_by_its_roots_and_past_them() {
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = activated();
        for writer in [Writer::Megabyte, Writer::Whole] {
            let seen = seen(&scene, writer, area);
            let case = format!("{area:?} {writer:?}");
            assert_eq!(
                seen.committed.outcome,
                MetadataOutcome::BlankDevice,
                "{case}"
            );
            assert!(names_generation_two(seen.loss), "{case}: {:?}", seen.loss);
            assert_ne!(seen.shared.outcome, MetadataOutcome::Open, "{case}");
            assert_eq!(seen.shared.installed, 0, "{case}");
            assert!(!seen.beyond.recorded(), "{case}: {:?}", seen.beyond);
            assert_eq!(seen.records, 0, "{case}");
        }
    }
}

/// Opens `store` cold under `label` on a device that ends every read with an unrecovered read error.
fn cold_unread(store: &Media, label: Labeled) -> (MetadataOutcome, usize, usize) {
    let storage = roomy(1);
    let buffers = arena_with(4, 9);
    let session = crate::storage::recovery::session_at(1, ATTEMPTS[0]);
    let authority = crate::storage::ServingAuthority::fixture_under(session).labeled(label);
    let (mut volume, control) =
        crate::storage::volume_fixture::attach_under(&storage, &buffers, store, authority)
            .expect("attach");
    let mut failed = 0;
    for _ in 0..512 {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        let reads = submitted(&control, Operation::Read);
        for (token, _) in reads.iter().skip(failed) {
            control.fault(*token, Fault::Status(DeviceStatus::Nvme(UNRECOVERED_READ)));
        }
        failed = reads.len();
        super::super::super::tests::tick(&mut volume, &control);
    }
    (volume.metadata_outcome(), failed, writes(&control))
}

/// A disk that fails every read ends the cold open `SlotUnreadable` at slot A with no write, and that outcome, like
/// every outcome but `OtherDevice` and `BlankDevice`, forms no loss evidence.
#[test]
fn a_disk_that_fails_every_read_forms_no_loss_evidence() {
    use crate::storage::recovery::Slot;
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = activated();
        let label = Labeled::Committed(scene.format);
        let (outcome, failed, writes) = cold_unread(&copy_of(&scene.store), label);
        assert_eq!(
            outcome,
            MetadataOutcome::SlotUnreadable { slot: Slot::A },
            "{area:?}"
        );
        assert!(failed >= 1, "{area:?}: a read met the fault");
        assert_eq!(writes, 0, "{area:?}");
        assert_eq!(judged(&scene, outcome), None, "{area:?}");
        for other in [
            MetadataOutcome::Unformatted,
            MetadataOutcome::Open,
            MetadataOutcome::SlotUnreadable { slot: Slot::B },
            MetadataOutcome::FormatMismatch,
            MetadataOutcome::StaleSession,
            MetadataOutcome::MetadataFailed,
            MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
            MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
        ] {
            assert_eq!(judged(&scene, other), None, "{area:?} {other:?}");
        }
        for lost in [MetadataOutcome::OtherDevice, MetadataOutcome::BlankDevice] {
            assert!(
                names_generation_two(judged(&scene, lost)),
                "{area:?} {lost:?}"
            );
        }
    }
}

/// What a warm open showed, with each published key's read counted and none asserted.
struct Opened {
    outcome: MetadataOutcome,
    installed: u64,
    served: usize,
    /// Keys the lookup found whose read ended incomplete or with other bytes.
    refused: usize,
    writes: usize,
}

fn opened(scene: &Scene, store: &Media, label: Labeled) -> Opened {
    let storage = roomy(1);
    let buffers = arena_with(4, 9);
    let session = crate::storage::recovery::session_at(1, ATTEMPTS[0]);
    let mut authority = crate::storage::ServingAuthority::fixture_under(session).labeled(label);
    let source = naming(scene.named, scene.layout, vec![scene.suffix]);
    authority.warm = source(&authority.session).map(Box::new);
    let (mut volume, control) =
        crate::storage::volume_fixture::attach_under(&storage, &buffers, store, authority)
            .expect("attach");
    PARK.with(|park| park.set(true));
    to_the_root_gate(&mut volume, &control);
    for _ in 0..512 {
        if !volume.readiness().initializing() {
            break;
        }
        super::super::super::tests::tick(&mut volume, &control);
    }
    let outcome = volume.metadata_outcome();
    let installed = volume.recovery_report().warm.installed;
    let (mut served, mut refused) = (0, 0);
    if outcome == MetadataOutcome::Open {
        live(&storage, &mut volume);
        let mut reader = storage.register().unwrap();
        for n in 1..=COUNT {
            if let Ok(lease) = lookup(&mut reader, &key(n), 4) {
                let delivered = read_back(&mut volume, &control, &lease);
                let whole = delivered.status == ReadStatus::Complete
                    && delivered.bytes == [&key(n)[..4], &[n; 40][..]].concat();
                match whole {
                    true => served += 1,
                    false => refused += 1,
                }
            }
        }
    }
    let writes = writes(&control);
    PARK.with(|park| park.set(false));
    Opened {
        outcome,
        installed,
        served,
        refused,
        writes,
    }
}

fn area_name(area: BlockWrite) -> &'static str {
    match area {
        BlockWrite::Atomic => "atomic",
        BlockWrite::Sealed => "sealed",
    }
}

/// With `OUTSIDE_LABEL_DUMP` naming a directory, writes each area's media there as a new file.
#[test]
fn outside_probe_writes_each_areas_media() {
    use std::io::Write;
    let Some(directory) = std::env::var_os("OUTSIDE_LABEL_DUMP") else {
        return;
    };
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let scene = activated();
        let path = std::path::Path::new(&directory).join(format!("{}.img", area_name(area)));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .expect("a new image file");
        file.write_all(&scene.store.borrow()).expect("the image");
        println!("OUTSIDE wrote {}.img", area_name(area));
    }
}

fn counted(opened: &Opened) -> String {
    format!(
        "{:?} installed={} served={} refused={} writes={}",
        opened.outcome, opened.installed, opened.served, opened.refused, opened.writes
    )
}

fn named_loss(loss: Option<Loss>) -> String {
    match loss {
        None => "none".to_owned(),
        Some(Loss::Provision(request)) => format!("provision:g{}", request.generation.get()),
        Some(other) => format!("{other:?}"),
    }
}

/// With `OUTSIDE_LABEL_IMAGES` naming the dump's directory, prints one line for each file there whose name is an
/// area's name, a hyphen, a tool's name and `.img`: a copy of that area's media that the tool wrote over.
#[test]
fn outside_probe_prints_each_tools_image() {
    let Some(directory) = std::env::var_os("OUTSIDE_LABEL_IMAGES") else {
        return;
    };
    let directory = std::path::Path::new(&directory);
    let blocks = crate::storage::recovery::Layout {
        unit: IO_UNIT as u32,
        metadata_units: PREFIX,
    };
    for area in areas() {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let name = area_name(area);
        let base = std::fs::read(directory.join(format!("{name}.img"))).expect("the area's media");
        let store: Media = Rc::new(std::cell::RefCell::new(base.clone()));
        let format = crate::storage::volume_fixture::decoded_roots(&store, blocks)
            .into_iter()
            .flatten()
            .next()
            .expect("a root decodes")
            .0;
        let scene = Scene {
            store,
            format,
            ..activated()
        };
        let label = Labeled::Committed(scene.format);
        let clean = opened(&scene, &scene.store, label);
        assert_eq!(
            clean.outcome,
            MetadataOutcome::Open,
            "{name}: the dump opens"
        );
        assert_eq!(clean.served, kept().len(), "{name}: the dump serves");
        let mut files: Vec<String> = std::fs::read_dir(directory)
            .expect("the directory")
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|file| file.starts_with(&format!("{name}-")) && file.ends_with(".img"))
            .collect();
        files.sort();
        for file in files {
            let bytes = std::fs::read(directory.join(&file)).expect("an image");
            if bytes.len() != base.len() {
                println!("OUTSIDE {file} skipped: {} bytes", bytes.len());
                continue;
            }
            let differs: Vec<usize> = (0..bytes.len())
                .filter(|&at| bytes[at] != base[at])
                .collect();
            let span = match (differs.first(), differs.last()) {
                (Some(first), Some(last)) => format!("{first}..={last}"),
                _ => "none".to_owned(),
            };
            let store: Media = Rc::new(std::cell::RefCell::new(bytes));
            let roots = crate::storage::volume_fixture::decoded_roots(&store, blocks)
                .map(|root| root.is_some());
            let committed = opened(&scene, &store, label);
            let shared = opened(&scene, &store, Labeled::Shared);
            let cold_open = cold(&copy_of(&store), label);
            let past = beyond(&scene, &store, area);
            let first = PREFIX * IO_UNIT as u64;
            let records = crate::storage::outside_scan::read(&store.borrow(), first, 8192)
                .found
                .len();
            println!(
                "OUTSIDE {file} changed={} span={span} roots={roots:?} committed=[{}] shared=[{}] \
                 cold={cold_open:?} loss={} activation={} unit0={} last={} records={records}",
                differs.len(),
                counted(&committed),
                counted(&shared),
                named_loss(judged(&scene, committed.outcome)),
                past.activation,
                past.unit,
                past.last,
            );
        }
    }
}

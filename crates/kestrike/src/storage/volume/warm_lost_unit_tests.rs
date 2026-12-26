use super::*;
use crate::storage::device::DeviceStatus;
use crate::storage::device::sim::Captured;
use crate::storage::recovery::Labeled;

const UNREADABLE: Fault = Fault::Status(DeviceStatus::Nvme((2 << 9) | (0x81 << 1)));
const ABORTED: Fault = Fault::Status(DeviceStatus::Nvme(0x07 << 1));
const FAILED: Fault = Fault::Status(DeviceStatus::Kernel(-5));

const UNIT: u64 = IO_UNIT as u64;

/// `ROWS` counts rows per checkpoint data unit.
const ROWS: usize = crate::failover::records::UNIT_ENTRIES as usize;

type Checkpointed = (Media, Vec<CaptureEntry>, NamedCheckpoint, Layout);

fn wide_checkpoint() -> Checkpointed {
    let objects = (1..=WIDE as u16).map(|n| (wide_key(n), vec![n as u8; 40]));
    let (store, entries, named, layout, ..) = checkpointed_on(&wide(|_| {}), WIDE_LAYOUT, objects);
    assert_eq!(
        (entries.len(), named.units),
        (WIDE, 11),
        "premise: 400 one-row entries fill nine data units and leave 31 rows on the tenth"
    );
    (store, entries, named, layout)
}

struct Attached {
    outcome: MetadataOutcome,
    readiness: State,
    resident: usize,
    writes: usize,
    replacing: bool,
    warm: WarmReport,
    reads: Vec<(u64, u32)>,
}

impl Attached {
    fn reads_of(&self, unit_start: u64) -> usize {
        let covers =
            |&&(start, len): &&(u64, u32)| (start..start + u64::from(len)).contains(&unit_start);
        self.reads.iter().filter(covers).count()
    }
}

fn attached(
    storage: Storage<TestPlatform>,
    (store, named, layout): (&Media, NamedCheckpoint, Layout),
    (buffer_len, captures, ancestry): (u32, bool, &[Suffix]),
    mut plant: impl FnMut(u64, u32) -> Option<Fault>,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl),
) -> Attached {
    let buffers = arena_maintaining(4, buffer_len);
    let mut authority = crate::storage::ServingAuthority::fixture().labeled(Labeled::Shared);
    let record = manifest(named, 0, ancestry, authority.session.generation().get());
    let source = WarmSource::new(&record, layout, &authority.session, &fenced(&[]));
    authority.warm = source.map(Box::new);
    authority.capturing(captures);
    let (mut volume, control) = super::super::super::super::volume_fixture::attach_under(
        &storage, &buffers, store, authority,
    )
    .expect("attach");
    PARK.with(|park| park.set(true));
    to_the_root_gate(&mut volume, &control);
    let slot_reads = |control: &SimControl| {
        let events = control.capture().events;
        let reads = events.into_iter().filter_map(|event| match event {
            Captured::Submitted {
                token,
                operation: Operation::Read,
                device,
                ..
            } if device.start() >= root_area() => Some((token, device.start(), device.byte_len())),
            _ => None,
        });
        reads.collect::<Vec<_>>()
    };
    let (mut out, mut asked) = (Vec::with_capacity(16), 0);
    for _ in 0..2048 {
        if !volume.readiness().initializing() {
            break;
        }
        let reads = slot_reads(&control);
        for &(token, start, len) in reads.iter().skip(asked) {
            if let Some(fault) = plant(start, len) {
                control.fault(token, fault);
            }
        }
        asked = reads.len();
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        let helpers = volume.metadata.helpers.as_mut();
        if let Some((ran, released)) = helpers.and_then(|helpers| helpers.parked()) {
            released.extend(ran.drain(..));
        }
    }
    let report = volume.recovery_report();
    let ended = Attached {
        outcome: volume.metadata_outcome(),
        readiness: volume.readiness(),
        resident: resident(&storage),
        writes: writes(&control),
        replacing: volume.replacing(),
        warm: report.warm,
        reads: (slot_reads(&control).into_iter())
            .map(|(_, start, len)| (start, len))
            .collect(),
    };
    body(&storage, &mut volume, &control);
    PARK.with(|park| park.set(false));
    ended
}

fn slot_start(named: NamedCheckpoint, layout: &Layout) -> u64 {
    layout.prefix_unit(named.slot, 0).expect("a named slot") * UNIT
}

fn covering(at: u64, fault: Fault) -> impl FnMut(u64, u32) -> Option<Fault> {
    move |start, len| {
        (start..start + u64::from(len))
            .contains(&at)
            .then_some(fault)
    }
}

fn untouched(_: &Storage<TestPlatform>, _: &mut TestVolume<'_, '_>, _: &SimControl) {}

#[test]
fn a_data_unit_the_device_cannot_read_costs_its_rows_alone_and_no_restored_slot_grants_until_the_slot_is_replaced()
 {
    let (store, entries, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let at = slot_start(named, &layout) + 3 * UNIT;
    let (kept, gone) = (entries[0].key, entries[2 * ROWS].key);
    for (buffer_len, windows) in [(4096, 0), (16_384, 1)] {
        let storage = wide(|_| {});
        let retries = storage.metadata_retries as usize;
        let ended = attached(
            storage,
            (&store, named, layout),
            (buffer_len, true, &[]),
            covering(at, UNREADABLE),
            |storage, volume, _| {
                live(storage, volume);
                let mut reader = storage.register().unwrap();
                assert!(
                    matches!(lookup(&mut reader, &kept, 4), Err(LookupError::Contended)),
                    "a restored slot grants nothing while the slot waits for its replacement"
                );
                assert!(
                    matches!(lookup(&mut reader, &gone, 4), Err(LookupError::Missing)),
                    "a key with its row on the lost unit misses"
                );
                volume.replaced();
                assert!(
                    lookup(&mut reader, &kept, 4).is_ok(),
                    "the restored slot grants behind the replacement"
                );
                assert!(matches!(
                    lookup(&mut reader, &gone, 4),
                    Err(LookupError::Missing)
                ));
            },
        );
        assert_eq!(
            (ended.outcome, ended.resident, ended.writes, ended.replacing),
            (MetadataOutcome::Open, WIDE - ROWS, 0, true),
            "reads of {buffer_len} bytes: the 359 entries off the lost unit install with no device write"
        );
        let warm = ended.warm;
        assert_eq!(
            (warm.installed, warm.failed_units, warm.unread_units),
            ((WIDE - ROWS) as u64, 0, 1),
            "reads of {buffer_len} bytes: the lost unit counts as unread in the loss record"
        );
        assert_eq!(warm.first_damage, Some(UnitDamage::Unread { unit: 3 }));
        assert_eq!(
            ended.reads_of(at),
            windows + retries + 1,
            "reads of {buffer_len} bytes: the unit is read alone once and once for each retry"
        );
        assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
    }
}

fn held(ended: &Attached, what: &str) {
    assert_eq!(
        (ended.outcome, ended.readiness, ended.resident),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
            State::Withheld,
            0
        ),
        "{what}"
    );
    assert_eq!(
        (ended.writes, ended.replacing, ended.warm.unread_units),
        (0, false, 1),
        "{what}"
    );
}

#[test]
fn a_unit_stays_unread_and_holds_the_load_unless_each_read_of_its_budget_ended_in_an_unrecovered_read_error()
 {
    let (store, _, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let slot = slot_start(named, &layout);
    let at = slot + 3 * UNIT;
    let retries = wide(|_| {}).metadata_retries as usize;
    let open = |captures: bool, plant: &mut dyn FnMut(u64, u32) -> Option<Fault>| {
        let media = (&store, named, layout);
        attached(wide(|_| {}), media, (4096, captures, &[]), plant, untouched)
    };
    let uncaptured = open(false, &mut covering(at, UNREADABLE));
    held(&uncaptured, "a tenure that runs no capture pass");
    assert_eq!(uncaptured.reads_of(at), 1, "no read is issued again");
    let mut failures = 1;
    let once = open(true, &mut |start, len| {
        let fault = covering(at, UNREADABLE)(start, len)?;
        (std::mem::take(&mut failures) > 0).then_some(fault)
    });
    held(
        &once,
        "one unrecovered read error followed by a read that returns the unit",
    );
    assert_eq!(once.reads_of(at), 2);
    for (fault, what) in [
        (FAILED, "a read the device fails with another status"),
        (
            ABORTED,
            "a read that completes aborted, as a timed-out command does",
        ),
        (Fault::Short { units: 0 }, "a read that comes back short"),
    ] {
        let other = open(true, &mut covering(at, fault));
        held(&other, what);
        assert_eq!(other.reads_of(at), 1, "{what}: no read is issued again");
    }
    let counts = open(true, &mut covering(slot, UNREADABLE));
    held(&counts, "unit 0, which holds the counts");
    assert_eq!(counts.reads_of(slot), retries + 1);
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
}

#[test]
fn a_slot_whose_one_data_unit_the_device_cannot_read_holds_the_load() {
    let (store, _, named, layout, ..) = checkpointed(3);
    assert_eq!(named.units, 2, "premise: unit 0 and one data unit");
    let at = slot_start(named, &layout) + UNIT;
    let alone = attached(
        sourced(),
        (&store, named, layout),
        (4096, true, &[]),
        covering(at, UNREADABLE),
        untouched,
    );
    held(&alone, "no other data unit holds a whole entry");
}

#[test]
fn a_lost_unit_beside_an_unread_suffix_block_holds_the_load() {
    let (store, named, suffix, _) = wide_tenure();
    let at = slot_start(named, &WIDE_LAYOUT) + 3 * UNIT;
    let block = block_start(&WIDE_LAYOUT, suffix.start) as u64;
    let beside = attached(
        wide(|_| {}),
        (&store, named, WIDE_LAYOUT),
        (4096, true, &[suffix]),
        |start, len| covering(at, UNREADABLE)(start, len).or(covering(block, FAILED)(start, len)),
        untouched,
    );
    held(&beside, "a suffix block that no read returned");
    assert_eq!(beside.warm.suffix_unread, 1);
}

#[test]
fn a_tenure_that_runs_capture_passes_reads_a_clean_slot_as_one_that_runs_none() {
    let (store, _, named, layout) = wide_checkpoint();
    for buffer_len in [4096, 16_384] {
        let [plain, capturing] = [false, true].map(|captures| {
            let media = (&store, named, layout);
            attached(
                wide(|_| {}),
                media,
                (buffer_len, captures, &[]),
                |_, _| None,
                untouched,
            )
        });
        assert_eq!(
            (plain.outcome, plain.resident, plain.replacing),
            (MetadataOutcome::Open, WIDE, false)
        );
        assert_eq!(
            (capturing.outcome, capturing.resident, capturing.replacing),
            (MetadataOutcome::Open, WIDE, false)
        );
        assert_eq!(capturing.reads, plain.reads, "reads of {buffer_len} bytes");
    }
}

use super::*;
use crate::storage::FillReserveError;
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
    media: (&Media, NamedCheckpoint, Layout),
    shape: (u32, bool, &[Suffix]),
    plant: impl FnMut(u64, u32) -> Option<Fault>,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl),
) -> Attached {
    attached_with(storage, media, shape, (|_| {}, plant), body)
}

fn attached_with(
    storage: Storage<TestPlatform>,
    (store, named, layout): (&Media, NamedCheckpoint, Layout),
    (buffer_len, captures, ancestry): (u32, bool, &[Suffix]),
    (prepare, mut plant): (
        impl FnOnce(&mut TestVolume<'_, '_>),
        impl FnMut(u64, u32) -> Option<Fault>,
    ),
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
    prepare(&mut volume);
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
                let fill = |key| crate::storage::owner_fixture::reserve(storage, key, 0, 40);
                assert!(
                    matches!(fill(&gone), Err(FillReserveError::Bootstrapping)),
                    "no fill is taken while the slot waits for its replacement"
                );
                volume.replaced();
                fill(&entries[2 * ROWS + 1].key)
                    .expect("a fill of a lost key is taken behind the replacement")
                    .abort();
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
            (warm.first_unread_unit, warm.second_reads),
            (Some(3), 0),
            "reads of {buffer_len} bytes: the loss record names the lost unit, and the reads of it alone are no second reads of the decode"
        );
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

fn each_of(units: &[u64], fault: Fault) -> impl FnMut(u64, u32) -> Option<Fault> {
    let units = units.to_vec();
    move |start, len| {
        let read = start..start + u64::from(len);
        units.iter().any(|at| read.contains(at)).then_some(fault)
    }
}

#[test]
fn a_load_loses_at_most_the_lesser_of_four_units_and_one_read_window_and_holds_above_that() {
    let (store, _, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let slot = slot_start(named, &layout);
    let open = |buffer_len: u32, units: &[u64]| {
        let at: Vec<u64> = units.iter().map(|unit| slot + unit * UNIT).collect();
        let media = (&store, named, layout);
        let plant = each_of(&at, UNREADABLE);
        attached(
            wide(|_| {}),
            media,
            (buffer_len, true, &[]),
            plant,
            untouched,
        )
    };
    let two = open(16_384, &[3, 7]);
    assert_eq!(
        (two.outcome, two.resident, two.writes, two.replacing),
        (MetadataOutcome::Open, WIDE - 2 * ROWS, 0, true),
        "reads of four units: two lost units cost their 82 rows alone"
    );
    assert_eq!(
        (two.warm.installed, two.warm.unread_units),
        ((WIDE - 2 * ROWS) as u64, 2)
    );
    assert_eq!(two.warm.first_damage, Some(UnitDamage::Unread { unit: 3 }));
    let four = open(32_768, &[1, 2, 3, 5]);
    assert_eq!(
        (four.outcome, four.resident, four.writes, four.replacing),
        (MetadataOutcome::Open, WIDE - 4 * ROWS, 0, true),
        "reads of eight units: four lost units cost their 164 rows alone"
    );
    for (buffer_len, units, what) in [
        (
            16_384,
            &[1, 2, 3, 5, 6][..],
            "reads of four units, five units",
        ),
        (
            32_768,
            &[1, 2, 3, 5, 6][..],
            "reads of eight units, five units",
        ),
        (4096, &[3, 7][..], "reads of one unit, two units"),
    ] {
        let above = open(buffer_len, units);
        assert_eq!(
            (above.outcome, above.readiness, above.resident),
            (
                MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
                State::Withheld,
                0
            ),
            "{what}: more units than the lesser of four and one read window end unreadable, and the load holds"
        );
        assert_eq!(
            (
                above.writes,
                above.replacing,
                above.warm.unread_units as usize
            ),
            (0, false, units.len()),
            "{what}"
        );
        assert_eq!(
            above.warm.first_unread_unit,
            Some(units[0] as u32),
            "{what}: the lowest unread unit is a lost one"
        );
    }
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
}

#[test]
fn a_failed_read_of_several_units_whose_units_each_read_alone_loads_the_whole_slot() {
    let (store, _, named, layout) = wide_checkpoint();
    let at = slot_start(named, &layout) + 3 * UNIT;
    let whole = attached(
        wide(|_| {}),
        (&store, named, layout),
        (16_384, true, &[]),
        |start, len| covering(at, UNREADABLE)(start, len).filter(|_| len > IO_UNIT as u32),
        untouched,
    );
    assert_eq!(
        (whole.outcome, whole.resident, whole.writes, whole.replacing),
        (MetadataOutcome::Open, WIDE, 0, false),
        "every entry installs, and no restored slot waits for a replacement"
    );
    let warm = whole.warm;
    assert_eq!(
        (warm.installed, warm.failed_units, warm.unread_units),
        (WIDE as u64, 0, 0)
    );
    assert_eq!(warm.first_damage, None);
    assert_eq!(
        whole.reads_of(at),
        2,
        "the read of several units, then one read of the unit alone"
    );
}

#[test]
fn the_last_data_unit_of_a_slot_the_device_cannot_read_costs_its_rows_alone() {
    let (store, entries, named, layout) = wide_checkpoint();
    let last = u64::from(named.units) - 1;
    let at = slot_start(named, &layout) + last * UNIT;
    let rows = WIDE - 9 * ROWS;
    let (kept, gone) = (entries[9 * ROWS - 1].key, entries[9 * ROWS].key);
    for buffer_len in [4096, 16_384] {
        let ended = attached(
            wide(|_| {}),
            (&store, named, layout),
            (buffer_len, true, &[]),
            covering(at, UNREADABLE),
            |storage, volume, _| {
                live(storage, volume);
                volume.replaced();
                let mut reader = storage.register().unwrap();
                assert!(lookup(&mut reader, &kept, 4).is_ok());
                assert!(matches!(
                    lookup(&mut reader, &gone, 4),
                    Err(LookupError::Missing)
                ));
            },
        );
        assert_eq!(
            (ended.outcome, ended.resident, ended.writes, ended.replacing),
            (MetadataOutcome::Open, WIDE - rows, 0, true),
            "reads of {buffer_len} bytes: the 31 rows of the last unit are lost alone"
        );
        let warm = ended.warm;
        assert_eq!(
            (warm.installed, warm.failed_units, warm.unread_units),
            ((WIDE - rows) as u64, 0, 1)
        );
        assert_eq!(
            warm.first_damage,
            Some(UnitDamage::Unread { unit: last as u32 })
        );
    }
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

#[test]
fn a_load_with_a_lost_unit_and_an_untrusted_clock_holds_and_its_line_prints_the_clock_s_reason_then_the_lost_unit()
 {
    let (store, _, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let at = slot_start(named, &layout) + 3 * UNIT;
    let mut line = String::new();
    let ended = attached_with(
        wide(|_| {}),
        (&store, named, layout),
        (4096, true, &[]),
        (
            |volume: &mut TestVolume<'_, '_>| {
                volume.clock = super::super::super::clock::Clock::new(ScriptedClock::untrusted());
            },
            covering(at, UNREADABLE),
        ),
        |_, volume, _| line = volume.open_reason().to_string(),
    );
    assert_eq!(
        (ended.outcome, ended.readiness, ended.resident),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
            State::Withheld,
            0
        )
    );
    assert_eq!(
        (ended.writes, ended.replacing, ended.warm.unread_units),
        (0, false, 1)
    );
    assert_eq!(
        line,
        "LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=NoSnapshot unread_units=1 \
         first_unread_unit=3 unread_blocks=0 first_unread_lsn=- disputed_units=0 disputed_blocks=0 second_reads=0 \
         first_unit_read=Nvme(1282) first_lsn_read=-"
    );
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
}

/// The open line of a refused load with at least one unit or block unread ends in `first_unit_read` and
/// `first_lsn_read`: how the read that left the lowest unread unit, and the lowest unread LSN, unread ended. A device
/// status prints as the driver returned it, a short transfer as `Short` with its byte count, and a field reads `-`
/// where no failed read left a unit or a block unread. A line that carries the counts alone prints neither field,
/// and a carry that took one read's end for both fields would print the unit's status for the block.
#[test]
fn a_held_load_s_open_line_names_how_the_read_of_its_lowest_unread_unit_and_of_its_lowest_unread_lsn_ended()
 {
    let (store, named, suffix, _) = wide_tenure();
    let before = store.borrow().clone();
    let at = slot_start(named, &WIDE_LAYOUT) + 3 * UNIT;
    let block = block_start(&WIDE_LAYOUT, suffix.start) as u64;
    let mut line = String::new();
    let failed = attached(
        wide(|_| {}),
        (&store, named, WIDE_LAYOUT),
        (4096, false, &[suffix]),
        |start, len| covering(at, UNREADABLE)(start, len).or(covering(block, FAILED)(start, len)),
        |_, volume, _| line = volume.open_reason().to_string(),
    );
    held(&failed, "a unit and a block whose reads the device failed");
    assert_eq!(
        line,
        format!(
            "LoadRefusal::Unreadable unread_units=1 first_unread_unit=3 unread_blocks=1 first_unread_lsn={} \
             disputed_units=0 disputed_blocks=0 second_reads={} first_unit_read=Nvme(1282) \
             first_lsn_read=Kernel(-5)",
            suffix.start, failed.warm.second_reads
        ),
        "the unit's read ended in the NVMe status word 0x0502 and the block's in the kernel result -5"
    );
    let short = attached(
        wide(|_| {}),
        (&store, named, WIDE_LAYOUT),
        (16_384, false, &[suffix]),
        covering(at, Fault::Short { units: 1 }),
        |_, volume, _| line = volume.open_reason().to_string(),
    );
    let covers = |&&(start, len): &&(u64, u32)| (start..start + u64::from(len)).contains(&at);
    let &(start, len) = short.reads.iter().find(covers).expect("a read of the unit");
    assert!(
        u64::from(len) > UNIT,
        "premise: the read spans more than the unit it returned"
    );
    let first = (start - slot_start(named, &WIDE_LAYOUT)) / UNIT;
    assert_eq!(
        (short.outcome, short.warm.unread_units),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
            len / UNIT as u32
        ),
        "each unit of a read that came back short is unread"
    );
    assert_eq!(
        line,
        format!(
            "LoadRefusal::Unreadable unread_units={} first_unread_unit={first} unread_blocks=0 \
             first_unread_lsn=- disputed_units=0 disputed_blocks=0 second_reads={} first_unit_read=Short(4096) \
             first_lsn_read=-",
            short.warm.unread_units, short.warm.second_reads
        ),
        "the read returned one unit of 4,096 bytes, and no block of the suffix went unread"
    );
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
}

fn misread_alone(at: u64, mut times: usize) -> impl FnMut(u64, u32) -> Option<Fault> {
    move |start, len| {
        let wrong = start == at && len == UNIT as u32 && times > 0;
        times -= usize::from(wrong);
        wrong.then_some(Fault::CorruptSuccess)
    }
}

#[test]
fn a_lost_unit_beside_a_misread_one_in_one_read_window_costs_its_rows_and_no_start() {
    let (store, _, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let slot = slot_start(named, &layout);
    let (lost, misread) = (slot + 5 * UNIT, slot + 6 * UNIT);
    let retries = wide(|_| {}).metadata_retries as usize;
    let open = |times: usize| {
        let mut wrong = misread_alone(misread, times);
        let plant =
            |start, len| covering(lost, UNREADABLE)(start, len).or_else(|| wrong(start, len));
        let media = (&store, named, layout);
        let ended = attached(wide(|_| {}), media, (16_384, true, &[]), plant, untouched);
        let both = |&(start, len): &(u64, u32)| start <= lost && misread < start + u64::from(len);
        assert!(
            ended.reads.iter().any(both),
            "premise: one read window holds both units"
        );
        assert_eq!(
            (ended.reads_of(lost), ended.reads_of(misread)),
            (retries + 3, 4),
            "the lost unit takes the window's two reads and its budget of reads alone, and the misread one the \
             window's two reads and a read alone behind each"
        );
        assert_eq!(
            (ended.warm.first_unread_unit, ended.warm.second_reads),
            (Some(5), 1)
        );
        ended
    };
    let for_good = open(usize::MAX);
    assert_eq!(
        (
            for_good.outcome,
            for_good.resident,
            for_good.writes,
            for_good.replacing
        ),
        (MetadataOutcome::Open, WIDE - 2 * ROWS, 0, true),
        "a unit misread alike twice: the entries off the two units install with no device write"
    );
    let warm = for_good.warm;
    assert_eq!(
        (warm.installed, warm.failed_units, warm.unread_units),
        ((WIDE - 2 * ROWS) as u64, 1, 1),
        "a unit misread alike twice fails its check, and the lost unit counts as unread in the loss record"
    );
    assert_eq!(warm.disputed_units, 0);
    let once = open(1);
    assert_eq!(
        (once.outcome, once.readiness, once.resident),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
            State::Withheld,
            0
        ),
        "a unit misread once: its two reads alone differ, and the load holds as it does with no lost unit"
    );
    assert_eq!((once.writes, once.replacing), (0, false));
    let warm = once.warm;
    assert_eq!(
        (warm.failed_units, warm.unread_units, warm.disputed_units),
        (0, 2, 1),
        "a unit misread once: the loss record counts the lost unit and the disputed one, and no other unit of \
         their window"
    );
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
}

fn keyed_wide_checkpoint(pair: crate::index::KeyPair) -> Checkpointed {
    use crate::storage::device::BlockWrite;
    use crate::storage::recovery::key_pair_tests::keyed;
    let objects = (1..=WIDE as u16).map(|n| (wide_key(n), vec![n as u8; 40]));
    let (store, entries, named, layout, session, _) =
        checkpointed_on(&wide(|_| {}), WIDE_LAYOUT, objects);
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: named.capture,
    };
    let units = keyed(BlockWrite::Atomic, checkpoint, &entries, pair);
    let slot = slot_start(named, &layout) as usize;
    {
        let mut media = store.borrow_mut();
        assert_eq!(
            media[slot + IO_UNIT..][..IO_UNIT],
            units[1][..],
            "premise: the keyed encoding holds the written slot's data units"
        );
        assert_ne!(
            media[slot..][..IO_UNIT],
            units[0][..],
            "premise: the written unit 0 states no key pair"
        );
        media[slot..][..IO_UNIT].copy_from_slice(&units[0][..]);
    }
    (store, entries, named, layout)
}

#[test]
fn unit_0_read_alone_behind_its_failed_window_states_the_index_s_pair_and_a_unit_0_that_fails_once_alone_holds_the_load()
 {
    use crate::storage::volume::helpers::Charge;
    let stated = crate::index::KeyPair::new(0x4b45_5945_445f_5030, 0x4b45_5945_445f_5031);
    let (store, _, named, layout) = keyed_wide_checkpoint(stated);
    let before = store.borrow().clone();
    let slot = slot_start(named, &layout);
    let funded = || {
        let storage = wide(|limits| {
            let window = Charge::decode(16_384);
            (limits.input_bytes, limits.output_bytes) = (2 * window.input, 2 * window.output);
        });
        assert_eq!(
            storage.recovery.decodes(16_384),
            2,
            "premise: the recovery limits fund two read windows"
        );
        storage
    };
    let drawn = funded().index_key_pair();
    assert!(
        drawn.is_some() && drawn != Some(stated),
        "premise: the storage draws another pair than the slot states"
    );
    let open = |mut alone: usize| {
        let mut pair = None;
        let plant = |start: u64, len: u32| {
            let fault = covering(slot, UNREADABLE)(start, len)?;
            let fails = len > UNIT as u32 || alone > 0;
            alone -= usize::from(len == UNIT as u32 && alone > 0);
            fails.then_some(fault)
        };
        let media = (&store, named, layout);
        let ended = attached(
            funded(),
            media,
            (16_384, true, &[]),
            plant,
            |storage, _, _| pair = storage.index_key_pair(),
        );
        assert!(
            ended
                .reads
                .iter()
                .any(|&(start, len)| start == slot && len > UNIT as u32),
            "premise: unit 0's window holds several units"
        );
        (ended, pair)
    };
    let (read, pair) = open(0);
    assert_eq!(
        (read.outcome, read.resident, read.writes, read.replacing),
        (MetadataOutcome::Open, WIDE, 0, false),
        "unit 0 reads alone behind its window's failed read: every entry installs"
    );
    assert_eq!(
        (
            read.warm.installed,
            read.warm.unread_units,
            read.reads_of(slot)
        ),
        (WIDE as u64, 0, 2)
    );
    assert_eq!(
        pair,
        Some(stated),
        "the index hashes under the pair that unit 0 states on its first read alone"
    );
    let (failed, pair) = open(1);
    held(&failed, "unit 0 fails one read alone and then reads");
    assert_eq!(failed.reads_of(slot), 3);
    assert_eq!(
        pair, drawn,
        "the index keeps the pair it drew where unit 0's read alone follows a failure of it"
    );
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
}

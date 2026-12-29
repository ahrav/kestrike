use super::*;
use crate::storage::device::sim::Captured;
use crate::storage::device::{BlockWrite, DeviceStatus};
use crate::storage::recovery::Labeled;
use crate::storage::recovery::checkpoint::Units;
use crate::storage::{FillReserveError, word};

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
    authority.capturing(captures.then_some(u64::MAX));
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
                replayed(storage, volume);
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

#[test]
fn a_data_unit_that_fails_its_check_costs_its_rows_alone_and_no_fill_is_taken_until_the_slot_is_replaced()
 {
    let (store, entries, named, layout) = wide_checkpoint();
    let at = (slot_start(named, &layout) + 3 * UNIT) as usize;
    store.borrow_mut()[at + IO_UNIT / 2] ^= 0xff;
    let (kept, gone) = (entries[0].key, entries[2 * ROWS].key);
    let ended = attached(
        wide(|_| {}),
        (&store, named, layout),
        (4096, true, &[]),
        |_, _| None,
        |storage, volume, _| {
            replayed(storage, volume);
            let mut reader = storage.register().unwrap();
            assert!(
                lookup(&mut reader, &kept, 4).is_ok(),
                "a restored slot grants while the fills are held"
            );
            assert!(
                matches!(lookup(&mut reader, &gone, 4), Err(LookupError::Missing)),
                "a key with its row on the failed unit misses"
            );
            let fill = |key| crate::storage::owner_fixture::reserve(storage, key, 0, 40);
            let held = |cause| {
                Some(crate::storage::FillHold {
                    cause,
                    units: units(storage).0,
                })
            };
            assert_eq!(
                volume.fills_held(),
                held(crate::storage::HeldCause::Unit),
                "the volume reports every unit outside the restored entries held for the failed unit"
            );
            storage.readiness.opened();
            assert!(
                matches!(fill(&gone), Err(FillReserveError::Bootstrapping)),
                "no fill is taken while the record names the checkpoint whose unit failed, and the log's open leaves that hold standing"
            );
            assert_eq!(volume.fills_held(), held(crate::storage::HeldCause::Unit));
            volume.replaced();
            assert_eq!(volume.fills_held(), None, "the first Publish ends the hold");
            fill(&entries[2 * ROWS + 1].key)
                .expect("a fill of a lost key is taken behind the replacement")
                .abort();
        },
    );
    assert_eq!(
        (ended.outcome, ended.resident, ended.writes, ended.replacing),
        (MetadataOutcome::Open, WIDE - ROWS, 0, false),
        "the 359 entries off the failed unit install with no device write"
    );
    assert_eq!(
        (
            ended.warm.installed,
            ended.warm.failed_units,
            ended.warm.unread_units
        ),
        ((WIDE - ROWS) as u64, 1, 0),
        "the failed unit counts as failed in the loss record"
    );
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
    let both = attached(
        sourced(),
        (&store, named, layout),
        (16_384, true, &[]),
        |start, len| covering(at, UNREADABLE)(start, len).filter(|_| len > UNIT as u32),
        untouched,
    );
    assert_eq!(
        (both.outcome, both.resident, both.warm.unread_units),
        (MetadataOutcome::Unloadable(LoadRefusal::Unreadable), 0, 2),
        "a failed command over unit 0 and the one data unit leaves both unread"
    );
    assert_eq!(both.reads_of(at), 1, "no unit is read alone");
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
fn a_refused_load_with_a_failed_slot_read_is_not_droppable_where_each_of_its_units_then_read_alone()
{
    let (store, named, suffix, _) = wide_tenure();
    let at = slot_start(named, &WIDE_LAYOUT) + 3 * UNIT;
    let block = block_start(&WIDE_LAYOUT, suffix.start);
    store.borrow_mut()[block..block + IO_UNIT].fill(0x5a);
    for failing in [false, true] {
        let mut droppable = None;
        let ended = attached(
            wide(|_| {}),
            (&store, named, WIDE_LAYOUT),
            (16_384, true, &[suffix]),
            |start, len| {
                covering(at, UNREADABLE)(start, len).filter(|_| failing && len > UNIT as u32)
            },
            |_, volume, _| droppable = Some(volume.recovery.warm_droppable()),
        );
        assert_eq!(
            (ended.outcome, ended.resident, ended.writes),
            (MetadataOutcome::Unloadable(LoadRefusal::StaleWrite), 0, 0),
            "a failed slot read {failing}: the damaged block refuses the load"
        );
        assert_eq!(
            (ended.warm.unread_units, ended.warm.failed_reads.count()),
            (0, u32::from(failing))
        );
        assert_eq!(droppable, Some(!failing), "a failed slot read {failing}");
    }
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
    assert_eq!(warm.failed_reads.count(), 1, "{:?}", warm.failed_reads);
    let first = warm.failed_reads.first_units[0].expect("the failed read's first unit");
    assert!((first..first + 4).contains(&3), "{first}");
}

fn every_window_fails(
    media: (&Media, NamedCheckpoint, Layout),
    buffer_len: u32,
    mut alone: impl FnMut(u64) -> Option<Fault>,
) -> (Attached, Vec<u32>, usize) {
    let slot = slot_start(media.1, &media.2);
    let ended = attached(
        wide(|_| {}),
        media,
        (buffer_len, true, &[]),
        |start, len| match len > UNIT as u32 {
            true => Some(UNREADABLE),
            false => alone(start),
        },
        untouched,
    );
    let (windows, alone): (Vec<_>, Vec<_>) =
        (ended.reads.iter()).partition(|(_, len)| *len > UNIT as u32);
    let first = |(start, _): &&(u64, u32)| ((start - slot) / UNIT) as u32;
    let firsts: std::collections::BTreeSet<u32> = windows.iter().map(first).collect();
    let alone = alone.len();
    (ended, firsts.into_iter().collect(), alone)
}

#[test]
fn a_slot_whose_every_window_fails_reads_the_units_of_four_windows_alone_and_holds_at_the_fifth() {
    let (store, _, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let units = named.units as usize;
    let names = |warm: &WarmReport| {
        let mut names: Vec<u32> = warm
            .failed_reads
            .first_units
            .into_iter()
            .flatten()
            .collect();
        names.sort_unstable();
        names
    };
    let (whole, windows, alone) = every_window_fails((&store, named, layout), 16_384, |_| None);
    assert!(
        (2..=4).contains(&windows.len()),
        "premise: windows of four units: {windows:?}"
    );
    assert_eq!(
        (whole.outcome, whole.resident, whole.writes, whole.replacing),
        (MetadataOutcome::Open, WIDE, 0, false),
        "each unit reads alone, and every entry installs"
    );
    assert_eq!((alone, whole.warm.first_damage), (units, None));
    assert_eq!(names(&whole.warm), windows);

    let damaged = slot_start(named, &layout) + 6 * UNIT;
    for confirms in [true, false] {
        let mut read = 0;
        let (twice, _, alone) = every_window_fails((&store, named, layout), 16_384, |start| {
            let own = start == damaged;
            read += usize::from(own);
            own.then_some(match confirms || read == 1 {
                true => Fault::CorruptSuccess,
                false => UNREADABLE,
            })
        });
        assert_eq!(
            (read, twice.replacing, twice.writes),
            (2, false, 0),
            "the unit that failed its check is read again by one command over it alone: {confirms}"
        );
        let ends = (twice.outcome, twice.resident, twice.warm.failed_units);
        if confirms {
            assert_eq!(ends, (MetadataOutcome::Open, WIDE - ROWS, 1));
            assert_eq!((alone, twice.warm.unread_units), (units + 1, 0));
        } else {
            let held = MetadataOutcome::Unloadable(LoadRefusal::Unreadable);
            assert_eq!(ends, (held, 0, 0), "a failed confirming command holds");
            assert!(twice.warm.unread_units >= 1, "{:?}", twice.warm);
            assert!(alone <= units + 1, "{:?}", twice.reads);
        }
    }

    let (above, windows, alone) = every_window_fails((&store, named, layout), 8192, |_| None);
    assert!(
        windows.len() > 4,
        "premise: windows of two units: {windows:?}"
    );
    assert_eq!(
        (above.outcome, above.readiness, above.resident),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
            State::Withheld,
            0
        ),
        "a fifth window whose read fails stays unread, and the load holds"
    );
    assert_eq!((above.writes, above.replacing), (0, false));
    assert!(alone <= 2 * 4 + 1, "{:?}", above.reads);
    assert!(above.warm.unread_units >= 2, "{:?}", above.warm);
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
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

/// The open line of a refused load with at least one unit or block unread carries `first_unit_read` and
/// `first_lsn_read`: what left the lowest unread unit, and the lowest unread LSN, unread. A device status prints as
/// the driver returned it, a short transfer as `Short` with its byte count, and a unit that failed its check and was
/// read no second time as `Unconfirmed`. A field reads `-` where no unit or no block is unread. A line that carries
/// the counts alone prints neither field, and a carry that took one read's end for both fields would print the unit's
/// status for the block.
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
    let (checked, twice) = (at + 2 * UNIT, at + 3 * UNIT);
    let (mut failures, mut wrong) = (2, misread_alone(checked, 1));
    let unconfirmed = attached(
        wide(|_| {}),
        (&store, named, WIDE_LAYOUT),
        (16_384, true, &[suffix]),
        |start, len| {
            let failed = covering(twice, UNREADABLE)(start, len).filter(|_| failures > 0);
            failures -= usize::from(failed.is_some());
            failed.or_else(|| wrong(start, len))
        },
        |_, volume, _| line = volume.open_reason().to_string(),
    );
    let both = |&&(start, len): &&(u64, u32)| start <= checked && twice < start + u64::from(len);
    assert_eq!(
        unconfirmed.reads.iter().filter(both).count(),
        1,
        "premise: one read window holds both units"
    );
    assert_eq!(unconfirmed.reads_of(checked), 2);
    assert_eq!(
        line,
        "LoadRefusal::Unreadable unread_units=2 first_unread_unit=5 unread_blocks=0 first_unread_lsn=- \
         disputed_units=0 disputed_blocks=0 second_reads=1 first_unit_read=Unconfirmed first_lsn_read=-",
        "unit 6 failed in the window's command and once alone, and unit 5 failed its check in its one read alone"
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
fn a_lost_unit_beside_a_damaged_one_in_one_read_window_costs_the_rows_of_both_and_beside_a_misread_one_holds()
 {
    let (store, _, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let slot = slot_start(named, &layout);
    let (lost, checked) = (slot + 5 * UNIT, slot + 6 * UNIT);
    let retries = wide(|_| {}).metadata_retries as usize;
    for (times, ends) in [
        (usize::MAX, (MetadataOutcome::Open, WIDE - 2 * ROWS, true)),
        (
            1,
            (
                MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
                0,
                false,
            ),
        ),
    ] {
        let mut wrong = misread_alone(checked, times);
        let plant =
            |start, len| covering(lost, UNREADABLE)(start, len).or_else(|| wrong(start, len));
        let media = (&store, named, layout);
        let ended = attached(wide(|_| {}), media, (16_384, true, &[]), plant, untouched);
        let both = |&&(start, len): &&(u64, u32)| start <= lost && checked < start + u64::from(len);
        let windows = ended.reads.iter().filter(both).count();
        assert_eq!(windows, 1, "premise: one read window holds both units");
        let own = |unit: u64| {
            let alone = |read: &&(u64, u32)| **read == (unit, UNIT as u32);
            ended.reads.iter().filter(alone).count()
        };
        assert_eq!(
            (own(lost), own(checked)),
            (retries + 1, 2),
            "misread {times} times: the lost unit takes its budget of reads alone, and the confirming command covers \
             the unit that failed its check"
        );
        assert_eq!(
            (ended.outcome, ended.resident, ended.replacing),
            ends,
            "misread {times} times"
        );
        assert_eq!(ended.writes, 0);
        let warm = ended.warm;
        let damaged = u32::from(times > 1);
        assert_eq!(
            (warm.failed_units, warm.unread_units, warm.disputed_units),
            (damaged, 2 - damaged, 1 - damaged),
            "misread {times} times"
        );
        assert_eq!(
            warm.first_damage,
            Some(UnitDamage::Unread { unit: 5 }),
            "misread {times} times: the lost unit is the first damage"
        );
        assert_eq!(warm.second_reads, 1);
    }
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
}

/// The second return value lists the zero-based units of the slot whose stored bytes `encode` changed.
fn encoded_wide_checkpoint(
    encode: impl FnOnce(Checkpoint, &[CaptureEntry]) -> Units,
) -> (Checkpointed, Vec<usize>) {
    let objects = (1..=WIDE as u16).map(|n| (wide_key(n), vec![n as u8; 40]));
    let (store, entries, named, layout, session, _) =
        checkpointed_on(&wide(|_| {}), WIDE_LAYOUT, objects);
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: named.capture,
    };
    let units = encode(checkpoint, &entries);
    assert_eq!(
        units.len(),
        named.units as usize,
        "premise: the slot's units"
    );
    let slot = slot_start(named, &layout) as usize;
    let mut changed = Vec::new();
    {
        let mut media = store.borrow_mut();
        for (at, unit) in units.iter().enumerate() {
            let held = &mut media[slot + at * IO_UNIT..][..IO_UNIT];
            if held[..] != unit[..] {
                held.copy_from_slice(&unit[..]);
                changed.push(at);
            }
        }
    }
    ((store, entries, named, layout), changed)
}

fn keyed_wide_checkpoint(pair: crate::index::KeyPair) -> Checkpointed {
    use crate::storage::recovery::key_pair_tests::keyed;
    let (checkpointed, changed) = encoded_wide_checkpoint(|checkpoint, entries| {
        keyed(BlockWrite::Atomic, checkpoint, entries, pair)
    });
    assert_eq!(
        changed,
        [0],
        "premise: the written slot holds the keyed encoding's data units and a unit 0 that states no key pair"
    );
    checkpointed
}

#[test]
fn a_lost_data_unit_of_a_slot_that_states_the_hand_costs_its_rows_alone_and_its_lost_unit_0_holds_the_load()
 {
    use crate::storage::policy::PolicySlot;
    use crate::storage::recovery::read_mark_tests::{encoded, third};
    let (k0, k1) = WIDE_HASH;
    let pair = crate::index::KeyPair::new(k0, k1);
    let ((store, entries, named, layout), changed) =
        encoded_wide_checkpoint(|checkpoint, entries| {
            encoded(BlockWrite::Atomic, checkpoint, entries, (Some(pair), true))
        });
    assert_eq!(
        changed,
        (0..named.units as usize).collect::<Vec<_>>(),
        "premise: unit 0 states the pair and the hand, and each data unit holds a marked row"
    );
    let before = store.borrow().clone();
    let slot = slot_start(named, &layout);
    let at = slot + 3 * UNIT;
    let lost = 2 * ROWS..3 * ROWS;
    let slots_of = |marked: bool| {
        let rows = entries.iter().enumerate();
        let kept = rows.filter(|(row, _)| !lost.contains(row) && (!marked || third(*row)));
        let mut slots: Vec<usize> = kept.map(|(_, entry)| entry.slot()).collect();
        slots.sort_unstable();
        slots
    };
    let (every, marked) = (slots_of(false), slots_of(true));
    for (buffer_len, windows) in [(4096, 0), (16_384, 1)] {
        let storage = wide(|_| {});
        let retries = storage.metadata_retries as usize;
        let ended = attached(
            storage,
            (&store, named, layout),
            (buffer_len, true, &[]),
            covering(at, UNREADABLE),
            |storage, volume, _| {
                replayed(storage, volume);
                let pool = storage.live_pool().unwrap();
                let mut access = pool.lock().unwrap();
                let mut order = access.tables().queue().members();
                access.release();
                order.reverse();
                let split = every.partition_point(|&slot| slot < order[0]);
                assert_eq!(
                    order,
                    [&every[split..], &every[..split]].concat(),
                    "the list holds each installed slot, in slot order from its first"
                );
                let visited =
                    |&slot: &usize| word::checked(pool.records()[slot].word()) & word::VISITED != 0;
                let marks: Vec<usize> = every.iter().copied().filter(visited).collect();
                assert_eq!(marks, marked, "each installed entry keeps its read mark");
                let mut reader = storage.register().unwrap();
                assert!(
                    matches!(
                        lookup(&mut reader, &entries[0].key, 4),
                        Err(LookupError::Contended)
                    ),
                    "a restored slot grants nothing while the slot waits for its replacement"
                );
            },
        );
        assert_eq!(
            (ended.outcome, ended.resident, ended.writes, ended.replacing),
            (MetadataOutcome::Open, WIDE - ROWS, 0, true),
            "reads of {buffer_len} bytes: the 359 entries off the lost unit install with no device write"
        );
        let warm = ended.warm;
        assert_eq!(
            (warm.failed_units, warm.unread_units, warm.first_damage),
            (0, 1, Some(UnitDamage::Unread { unit: 3 })),
            "reads of {buffer_len} bytes"
        );
        assert_eq!(ended.reads_of(at), windows + retries + 1);
    }
    let counts = attached(
        wide(|_| {}),
        (&store, named, layout),
        (4096, true, &[]),
        covering(slot, UNREADABLE),
        untouched,
    );
    held(&counts, "unit 0, which states the hand");
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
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

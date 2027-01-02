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
    warm: WarmReport,
    reads: Vec<(u64, u32)>,
    unreturned: Vec<u32>,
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
    let mut returned = std::collections::BTreeSet::new();
    for _ in 0..2048 {
        if !volume.readiness().initializing() {
            break;
        }
        let reads = slot_reads(&control);
        for &(token, start, len) in reads.iter().skip(asked) {
            match plant(start, len) {
                Some(fault) => control.fault(token, fault),
                None => returned.extend((start..start + u64::from(len)).step_by(IO_UNIT)),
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
    let slot = slot_start(named, &layout);
    let unreturned =
        (0..named.units).filter(|unit| !returned.contains(&(slot + u64::from(*unit) * UNIT)));
    let report = volume.recovery_report();
    let ended = Attached {
        outcome: volume.metadata_outcome(),
        readiness: volume.readiness(),
        resident: resident(&storage),
        writes: writes(&control),
        warm: report.warm,
        reads: (slot_reads(&control).into_iter())
            .map(|(_, start, len)| (start, len))
            .collect(),
        unreturned: unreturned.collect(),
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
fn a_data_unit_the_device_cannot_read_holds_each_load_behind_one_read_of_it_alone_and_the_load_that_reads_it_is_whole()
 {
    let (store, _, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let at = slot_start(named, &layout) + 3 * UNIT;
    for (buffer_len, windows) in [(4096, 0), (16_384, 1)] {
        for load in 1..=3 {
            let what = format!("reads of {buffer_len} bytes, load {load}");
            let ended = attached(
                wide(|_| {}),
                (&store, named, layout),
                (buffer_len, true, &[]),
                covering(at, UNREADABLE),
                untouched,
            );
            held(&ended, &what);
            let warm = ended.warm;
            assert_eq!(
                (warm.installed, warm.failed_units, warm.first_unread_unit),
                (0, 0, Some(3)),
                "{what}"
            );
            assert_eq!(
                warm.first_damage,
                Some(UnitDamage::Unread { unit: 3 }),
                "{what}"
            );
            assert_eq!(
                ended.reads_of(at),
                windows + 1,
                "{what}: the unit is read alone once"
            );
            assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
        }
        let whole = attached(
            wide(|_| {}),
            (&store, named, layout),
            (buffer_len, true, &[]),
            |_, _| None,
            untouched,
        );
        assert_eq!(
            (whole.outcome, whole.resident, whole.warm.first_damage),
            (MetadataOutcome::Open, WIDE, None),
            "reads of {buffer_len} bytes: every entry installs once the unit reads"
        );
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
    assert_eq!(ended.writes, 0, "{what}");
    assert_eq!(
        (
            ended.warm.unread_units as usize,
            ended.warm.first_unread_unit
        ),
        (ended.unreturned.len(), ended.unreturned.first().copied()),
        "{what}: the units that no read returned are {:?}: {:?}",
        ended.unreturned,
        ended.warm
    );
}

#[test]
fn a_unit_that_its_one_read_alone_does_not_return_holds_the_load_however_that_read_ended() {
    let (store, _, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let slot = slot_start(named, &layout);
    let at = slot + 3 * UNIT;
    let open = |captures: bool, plant: &mut dyn FnMut(u64, u32) -> Option<Fault>| {
        let media = (&store, named, layout);
        attached(wide(|_| {}), media, (4096, captures, &[]), plant, untouched)
    };
    for (unit, fault, what) in [
        (at, UNREADABLE, "a data unit's unrecovered read error"),
        (slot, UNREADABLE, "unit 0's unrecovered read error"),
        (at, FAILED, "a read the device fails with another status"),
        (
            at,
            ABORTED,
            "a read that completes aborted, as a timed-out command does",
        ),
        (
            at,
            Fault::Short { units: 0 },
            "a read that comes back short",
        ),
    ] {
        for captures in [true, false] {
            let mut failures = 1;
            let ended = open(captures, &mut |start, len| {
                let fault = covering(unit, fault)(start, len)?;
                (std::mem::take(&mut failures) > 0).then_some(fault)
            });
            held(&ended, what);
            assert_eq!(ended.warm.unread_units, 1, "{what}, captures {captures}");
            assert_eq!(
                ended.reads_of(unit),
                1,
                "{what}, captures {captures}: no read is issued again, though the next would return the unit"
            );
        }
    }
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
}

#[test]
fn a_load_holds_for_one_unit_the_device_cannot_read_as_for_many() {
    let (store, _, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let slot = slot_start(named, &layout);
    for buffer_len in [4096, 16_384, 32_768] {
        for units in [
            &[3][..],
            &[10][..],
            &[3, 7][..],
            &[1, 2, 3, 5][..],
            &[1, 2, 3, 5, 6][..],
        ] {
            let what = format!("reads of {buffer_len} bytes, units {units:?}");
            let at: Vec<u64> = units.iter().map(|unit| slot + unit * UNIT).collect();
            let ended = attached(
                wide(|_| {}),
                (&store, named, layout),
                (buffer_len, true, &[]),
                each_of(&at, UNREADABLE),
                untouched,
            );
            held(&ended, &what);
            if buffer_len == UNIT as u32 {
                assert_eq!(
                    (
                        ended.warm.unread_units as usize,
                        ended.warm.first_unread_unit.map(u64::from)
                    ),
                    (units.len(), Some(units[0])),
                    "{what}: each read of one unit names its own unit alone"
                );
            }
            for &unit in &at {
                let alone = |read: &&(u64, u32)| **read == (unit, UNIT as u32);
                let alone = ended.reads.iter().filter(alone).count();
                let least = usize::from(buffer_len == UNIT as u32 || unit == at[0]);
                assert!(
                    (least..=1).contains(&alone),
                    "{what}: {alone} reads of the unit at {unit} alone"
                );
            }
        }
    }
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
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
        (ended.outcome, ended.resident, ended.writes),
        (MetadataOutcome::Open, WIDE - ROWS, 0),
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

#[test]
fn an_unread_unit_beside_an_unread_suffix_block_holds_the_load() {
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
    let warm = beside.warm;
    assert_eq!(
        (
            warm.unread_units,
            warm.first_unread_unit,
            warm.suffix_unread,
            warm.suffix_missed
        ),
        (1, Some(3), 1, 1),
        "each read of one unit or of one block names its own alone: {warm:?}"
    );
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

#[test]
fn a_unit_0_that_contradicts_the_named_count_beside_an_unread_unit_refuses_stale_and_is_not_droppable()
 {
    let (store, _, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let at = slot_start(named, &layout) + 3 * UNIT;
    let fewer = NamedCheckpoint {
        units: named.units - 1,
        ..named
    };
    for (what, times, fault) in [
        ("each unit read", 0, UNREADABLE),
        ("a unit that no read returns", usize::MAX, UNREADABLE),
        ("a unit whose two reads differ", 1, Fault::CorruptSuccess),
    ] {
        let (unread, disputed) = (times > 0, u32::from(times == 1));
        let mut left = times;
        let mut droppable = None;
        let ended = attached(
            wide(|_| {}),
            (&store, fewer, layout),
            (4096, true, &[]),
            |start, len| {
                let fault = covering(at, fault)(start, len).filter(|_| left > 0)?;
                left -= 1;
                Some(fault)
            },
            |_, volume, _| droppable = Some(volume.recovery.warm_droppable()),
        );
        assert_eq!(
            (ended.outcome, ended.readiness, ended.resident, ended.writes),
            (
                MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
                State::Withheld,
                0,
                0
            ),
            "{what}: the slot's verdict comes ahead of the unread unit"
        );
        let warm = ended.warm;
        assert_eq!(
            (
                warm.cause,
                warm.unread_units,
                warm.first_unread_unit,
                warm.disputed_units
            ),
            (
                Some(LoadCause::Saved),
                u32::from(unread),
                unread.then_some(3),
                disputed
            ),
            "{what}"
        );
        assert_eq!(
            droppable,
            Some(!unread),
            "{what}: the refusal clears the checkpoint only where each read returned"
        );
    }
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
}

fn each_of(units: &[u64], fault: Fault) -> impl FnMut(u64, u32) -> Option<Fault> {
    let units = units.to_vec();
    move |start, len| {
        let read = start..start + u64::from(len);
        units.iter().any(|at| read.contains(at)).then_some(fault)
    }
}

#[test]
fn a_failed_read_of_several_units_whose_units_each_read_alone_loads_the_whole_slot() {
    let (store, _, named, layout) = wide_checkpoint();
    let at = slot_start(named, &layout) + 3 * UNIT;
    let open = |captures: bool| {
        attached(
            wide(|_| {}),
            (&store, named, layout),
            (16_384, captures, &[]),
            |start, len| covering(at, UNREADABLE)(start, len).filter(|_| len > IO_UNIT as u32),
            untouched,
        )
    };
    let whole = open(true);
    assert_eq!(
        (whole.outcome, whole.resident, whole.writes),
        (MetadataOutcome::Open, WIDE, 0),
        "every entry installs"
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
    let plain = open(false);
    held(&plain, "a tenure that runs no capture passes");
    assert_eq!(
        (plain.warm.unread_units, plain.reads_of(at)),
        (4, 1),
        "each unit of the failed read is unread, and none is read alone"
    );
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
        (4096, true, &[suffix]),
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
        (16_384, true, &[suffix]),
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
        (read.outcome, read.resident, read.writes),
        (MetadataOutcome::Open, WIDE, 0),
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
    assert_eq!(
        failed.reads_of(slot),
        2,
        "the window's read, then one of unit 0 alone"
    );
    assert_eq!(
        pair, drawn,
        "the index keeps the pair it drew where unit 0's read alone follows a failure of it"
    );
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
}

/// A load that no read left a unit unread in and whose clock is untrusted names the clock, with the failed command
/// beside it; an unread unit outranks the clock. Each line is held whole.
#[test]
fn an_unread_unit_outranks_an_untrusted_clock_and_a_clock_s_line_prints_the_failed_reads() {
    let (store, _, named, layout) = wide_checkpoint();
    let before = store.borrow().clone();
    let slot = slot_start(named, &layout);
    let at = slot + 3 * UNIT;
    for (unread, refusal) in [
        (true, LoadRefusal::Unreadable),
        (false, LoadRefusal::Unrestorable),
    ] {
        let mut line = String::new();
        let buffer_len = if unread { 4096 } else { 16_384 };
        let ended = attached_with(
            wide(|_| {}),
            (&store, named, layout),
            (buffer_len, true, &[]),
            (
                |volume: &mut TestVolume<'_, '_>| {
                    let clock = ScriptedClock::untrusted();
                    volume.clock = super::super::super::clock::Clock::new(clock);
                },
                |start, len| {
                    let fault = covering(at, UNREADABLE)(start, len)?;
                    (unread || len > UNIT as u32).then_some(fault)
                },
            ),
            |_, volume, _| line = volume.open_reason().to_string(),
        );
        assert_eq!(
            (ended.outcome, ended.readiness, ended.resident, ended.writes),
            (MetadataOutcome::Unloadable(refusal), State::Withheld, 0, 0)
        );
        let none =
            "unread_blocks=0 first_unread_lsn=- disputed_units=0 disputed_blocks=0 second_reads=0";
        let several = ended.reads.iter().find(|(start, len)| {
            *len > UNIT as u32 && (*start..*start + u64::from(*len)).contains(&at)
        });
        let expected = match several {
            None => format!(
                "LoadRefusal::Unreadable unread_units=1 first_unread_unit=3 {none} first_unit_read=Nvme(1282) \
                 first_lsn_read=-"
            ),
            Some((start, _)) => format!(
                "LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=NoSnapshot unread_units=0 \
                 first_unread_unit=- {none} first_unit_read=- first_lsn_read=- failed_reads=1 \
                 failed_read_units={}",
                start.saturating_sub(slot) / UNIT
            ),
        };
        assert_eq!(line, expected);
    }
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
}

#[test]
fn a_damaged_data_unit_of_a_slot_that_states_the_hand_costs_its_rows_alone_and_its_unread_unit_0_holds_the_load()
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
    let slot = slot_start(named, &layout);
    let at = slot + 3 * UNIT;
    store.borrow_mut()[at as usize + IO_UNIT / 2] ^= 0xff;
    let before = store.borrow().clone();
    let damaged = 2 * ROWS..3 * ROWS;
    let slots_of = |marked: bool| {
        let rows = entries.iter().enumerate();
        let kept = rows.filter(|(row, _)| !damaged.contains(row) && (!marked || third(*row)));
        let mut slots: Vec<usize> = kept.map(|(_, entry)| entry.slot()).collect();
        slots.sort_unstable();
        slots
    };
    let (every, marked) = (slots_of(false), slots_of(true));
    for buffer_len in [4096, 16_384] {
        let ended = attached(
            wide(|_| {}),
            (&store, named, layout),
            (buffer_len, true, &[]),
            |_, _| None,
            |storage, volume, _| {
                replayed(storage, volume);
                let pool = storage.live_pool().unwrap();
                let mut access = pool.lock().unwrap();
                let mut order = access.tables().queue().members();
                access.release();
                order.sort_unstable();
                assert_eq!(order, every, "the list holds each installed slot once");
                let visited =
                    |&slot: &usize| word::checked(pool.records()[slot].word()) & word::VISITED != 0;
                let marks: Vec<usize> = every.iter().copied().filter(visited).collect();
                assert_eq!(marks, marked, "each installed entry keeps its read mark");
            },
        );
        assert_eq!(
            (ended.outcome, ended.resident, ended.writes),
            (MetadataOutcome::Open, WIDE - ROWS, 0),
            "reads of {buffer_len} bytes: the 359 entries off the damaged unit install with no device write"
        );
        let warm = ended.warm;
        assert_eq!(
            (warm.failed_units, warm.unread_units),
            (1, 0),
            "reads of {buffer_len} bytes"
        );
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
        (whole.outcome, whole.resident, whole.writes),
        (MetadataOutcome::Open, WIDE, 0),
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
            (read, twice.writes),
            (2, 0),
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
    assert_eq!(above.writes, 0);
    assert!(alone <= 2 * 4 + 1, "{:?}", above.reads);
    assert!(above.warm.unread_units >= 2, "{:?}", above.warm);
    assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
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
            (plain.outcome, plain.resident),
            (MetadataOutcome::Open, WIDE)
        );
        assert_eq!(
            (capturing.outcome, capturing.resident),
            (MetadataOutcome::Open, WIDE)
        );
        assert_eq!(capturing.reads, plain.reads, "reads of {buffer_len} bytes");
    }
}

//! [`Volume::stage_unit_run`] submits one simulated-device command per run.

use super::super::checkpoint::tests::{Inline, SESSION, entry, load_limits};
use super::super::checkpoint::{
    Checkpoint, PossiblyNamed, READ_LEN, SlotReader, StagedCheckpoint, WINDOWS, publish,
};
use super::super::device::sim::{Captured, Event, Fault, QuiesceMode, media};
use super::super::device::{
    AttachFacts, BlockWrite, Classification, DeviceStatus, Operation, QuiesceProgress,
};
use super::super::owner::Storage;
use super::super::record::Crc32c;
use super::super::recovery::checkpoint::UNIT_LEN;
use super::super::recovery::checkpoint_tests::{loaded, routing};
use super::super::recovery::{Capture, CaptureEntry, CaptureEpoch, GuardedLoad, SideCap};
use super::super::store::Key;
use super::super::store_tests::{OWNER, client, record, shard, stored};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    BUFFER, DEPTH, Device, LONG_READ, LONG_WRITE, MEDIA, OfKind, OneBlock, attach_shaped,
    attach_under, step,
};
use super::AttachError;
use super::bootstrap_tests::{arena_maintaining, submitted};
use super::checkpoint::{UnitDone, UnitRefused};
use super::journal_tests::{poll, prefixed_storage_with, published};
use super::metadata::JOURNAL;
use super::placement_tests::{finish, finish_for, tenure_volume, test_layout};
use crate::bind::DeviceKind;
use crate::failover::records::{FIRST_SLOT_UNIT, Host, ShardRecord, UNIT_ENTRIES};
use crate::failover::retire::Target;
use crate::storage::{EngineBudget, HostShare, IO_UNIT, ServingAuthority};

const JOIN: u32 = 16384;
const RUN: u32 = JOIN / UNIT_LEN as u32;
const SEEDS: [u64; 6] = [1, 2, 3, 5, 0x9E37_79B9_7F4A_7C15, 0x5EA1_ED00];
const TORN: usize = 20 * 512;

fn storage(join: u32) -> Storage<TestPlatform> {
    prefixed_storage_with(|volume| {
        volume.metadata_commands = 2;
        volume.write_join = join;
    })
}

/// Entries that encode into a count unit and three data units, filling one slot of [`test_layout`].
fn entries() -> Vec<CaptureEntry> {
    let rows = UNIT_ENTRIES as usize;
    (0..2 * rows + 1)
        .map(|at| entry(at, 2, 8 * at as u64))
        .collect()
}

fn staged(
    possible: &mut PossiblyNamed,
    (write, capture): (BlockWrite, u32),
    entries: &[CaptureEntry],
) -> StagedCheckpoint {
    let (shard, session) = super::super::checkpoint::tests::tenure_of(possible);
    let checkpoint = Checkpoint {
        shard,
        session,
        capture,
    };
    StagedCheckpoint::new(
        (Crc32c::detect(), write),
        possible,
        (checkpoint, entries),
        &EngineBudget::unlimited(),
    )
    .expect("premise: the stage reserves a slot")
}

fn slot_start(slot: u32) -> u64 {
    let layout = test_layout();
    (FIRST_SLOT_UNIT + u64::from(slot) * u64::from(layout.slot_units)) * IO_UNIT as u64
}

/// The device range of every write the device accepted inside slot `slot` since the capture was cleared.
fn slot_writes(dev: &Device<'_, '_>, slot: u32) -> Vec<(u64, u32)> {
    let slot_bytes = u64::from(test_layout().slot_units) * IO_UNIT as u64;
    let slot = slot_start(slot)..slot_start(slot) + slot_bytes;
    let capture = dev.control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    (capture.events.iter())
        .filter_map(|event| match event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } if slot.contains(&device.start()) => Some((device.start(), device.byte_len())),
            _ => None,
        })
        .collect()
}

fn joined(stage: &StagedCheckpoint, units: std::ops::Range<usize>) -> Vec<u8> {
    (stage.units()[units].iter())
        .flat_map(|unit| unit.iter().copied())
        .collect()
}

/// One device write places the four staged units in order in the slot's first 16 KiB. While it is outstanding a
/// second run and a read-back each return `Err(UnitRefused::Busy)`.
#[test]
fn a_run_writes_the_slot_s_contiguous_range_with_the_stage_s_bytes_in_order() {
    let storage = storage(JOIN);
    let buffers = arena_maintaining(2, JOIN);
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    assert_eq!(dev.volume.checkpoint_run(), RUN, "premise: the run");
    let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
    let mut stage = staged(&mut possible, (BlockWrite::Atomic, 2), &entries());
    let slot = stage.slot();
    assert_eq!(stage.units().len(), RUN as usize, "premise: four units");
    dev.control.clear_capture();
    dev.volume
        .stage_unit_run(&possible, &mut stage, (0, RUN))
        .unwrap();
    poll(&mut dev);
    assert_eq!(
        dev.volume.stage_unit_run(&possible, &mut stage, (0, 1)),
        Err(UnitRefused::Busy)
    );
    assert_eq!(
        dev.volume.stage_unit_read(&possible, (slot, 0)),
        Err(UnitRefused::Busy)
    );
    assert_eq!(
        finish(&mut dev),
        UnitDone::Written {
            slot,
            unit: 0,
            count: RUN
        }
    );
    assert_eq!(slot_writes(&dev, slot), [(slot_start(slot), JOIN)]);
    let start = slot_start(slot) as usize;
    assert!(dev.control.device(start, JOIN as usize) == joined(&stage, 0..4));
    for unit in 0..RUN {
        dev.volume.stage_unit_read(&possible, (slot, unit)).unwrap();
        assert_eq!(
            finish_for(&mut dev, &mut stage),
            UnitDone::Read {
                slot,
                unit,
                count: 1
            }
        );
    }
    assert!(stage.verified(), "every unit of the run reads back equal");
    dev.volume.stage_unit_read(&possible, (slot, 0)).unwrap();
    assert_eq!(
        dev.volume
            .stage_unit_run(&possible, &mut stage, (1, RUN - 1)),
        Err(UnitRefused::Busy)
    );
    assert_eq!(
        finish_for(&mut dev, &mut stage),
        UnitDone::Read {
            slot,
            unit: 0,
            count: 1
        }
    );
    assert!(
        stage.verified(),
        "a run refused Busy records no unit written"
    );
    assert_eq!(slot_writes(&dev, slot), [(slot_start(slot), JOIN)]);
}

#[test]
fn a_run_of_checkpoint_units_counts_in_the_rate_that_sets_the_hold_and_its_read_back_does_not() {
    use super::pace::{HOLD_EASY, HOLD_NEAR_FULL, HOLD_WRITES, Pace};
    // The run's 16,384 bytes are 49,152 of work, 114,688 with one filled part of an upload. Twenty-two fifteenths of 78,196 and of 78,197 are 114,687.5 and 114,688.9.
    for (counted, hold) in [
        (JOIN, HOLD_NEAR_FULL),
        (JOIN + 1, HOLD_WRITES),
        (78_196, HOLD_WRITES),
        (78_197, HOLD_EASY),
    ] {
        let storage = storage(JOIN);
        let buffers = arena_maintaining(2, JOIN);
        let mut dev = Device::laid_out(&storage, &buffers, test_layout());
        published(&storage, &mut dev, 1..=3);
        let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
        let mut stage = staged(&mut possible, (BlockWrite::Atomic, 2), &entries());
        let slot = stage.slot();
        dev.control.clear_capture();
        dev.volume.pace = Pace::at(Some(4 * u64::from(counted)));
        dev.volume.begin_write_turn(8, 0);
        dev.volume.pace.took_segment(65_536);
        dev.volume
            .stage_unit_run(&possible, &mut stage, (0, RUN))
            .unwrap();
        finish(&mut dev);
        dev.volume.stage_unit_read(&possible, (slot, 0)).unwrap();
        finish_for(&mut dev, &mut stage);
        assert_eq!(
            (
                submitted(&dev.control, Operation::Write).len(),
                submitted(&dev.control, Operation::Read).len()
            ),
            (1, 1),
            "premise: one run and one read-back"
        );
        dev.volume.begin_write_turn(8, Pace::WINDOW_US);
        assert_eq!(dev.volume.pace.hold(), hold, "{counted} bytes a window");
    }
}

/// With `write_join` set to 0 and a maintenance buffer of one unit, a two-unit run returns
/// `Err(UnitRefused::Range)`. A one-unit run and a unit write each write one unit.
#[test]
fn a_run_of_one_at_join_size_zero_is_the_unit_command() {
    for control in [false, true] {
        let storage = storage(0);
        let buffers = arena_maintaining(2, UNIT_LEN as u32);
        let mut dev = Device::laid_out(&storage, &buffers, test_layout());
        published(&storage, &mut dev, 1..=3);
        assert_eq!(dev.volume.checkpoint_run(), 1);
        let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
        let mut stage = staged(&mut possible, (BlockWrite::Atomic, 2), &entries());
        let slot = stage.slot();
        dev.control.clear_capture();
        assert_eq!(
            dev.volume.stage_unit_run(&possible, &mut stage, (0, 2)),
            Err(UnitRefused::Range)
        );
        assert!(dev.volume.metadata.commands[JOURNAL].is_none());
        let staging: &[(u32, bool)] = if control {
            &[(0, true), (1, false)]
        } else {
            &[]
        };
        for &(unit, staging) in staging {
            match staging {
                true => dev.volume.stage_unit_run(&possible, &mut stage, (unit, 1)),
                false => dev.volume.stage_unit_write(&possible, &mut stage, unit),
            }
            .unwrap();
            assert_eq!(
                finish(&mut dev),
                UnitDone::Written {
                    slot,
                    unit,
                    count: 1
                }
            );
        }
        for _ in 0..8 {
            poll(&mut dev);
        }
        let start = slot_start(slot);
        let unit = UNIT_LEN as u32;
        let expected: &[(u64, u32)] = if control {
            &[(start, unit), (start + u64::from(unit), unit)]
        } else {
            &[]
        };
        assert_eq!(slot_writes(&dev, slot), expected, "control {control}");
        stage.abandon(&mut possible);
        let quarantined: &[u32] = if control { &[slot] } else { &[] };
        assert_eq!(
            possible.quarantined(),
            quarantined,
            "control {control}: a written unit's abandon quarantines the slot and a refused run's leaves it free"
        );
    }
}

/// The pool holds one maintenance buffer, so the read-back takes the buffer that the run's write returned. The
/// status-only fault tests whether stale write bytes in the reused buffer can falsely verify a unit.
#[test]
fn a_read_back_of_a_run_sets_each_unit_s_flag_from_that_unit_s_own_bytes() {
    let storage = prefixed_storage_with(|volume| volume.metadata_commands = 1);
    let buffers = arena_maintaining(1, JOIN);
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    assert_eq!(dev.volume.pass_run(), RUN, "premise: the run");
    let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
    let mut stage = staged(&mut possible, (BlockWrite::Atomic, 2), &entries());
    let slot = stage.slot();
    assert_eq!(stage.units().len(), RUN as usize, "premise: four units");
    let flags = |stage: &StagedCheckpoint| -> Vec<bool> {
        (0..RUN).map(|unit| stage.unit_verified(unit)).collect()
    };
    for count in [0, RUN + 1] {
        let refused = dev.volume.stage_unit_read_run(&possible, (slot, 0), count);
        assert_eq!(refused, Err(UnitRefused::Range), "a read-back of {count}");
        assert!(dev.volume.metadata.commands[JOURNAL].is_none());
    }
    dev.volume
        .stage_unit_run(&possible, &mut stage, (0, RUN))
        .unwrap();
    let written = UnitDone::Written {
        slot,
        unit: 0,
        count: RUN,
    };
    assert_eq!(finish(&mut dev), written);
    let read = UnitDone::Read {
        slot,
        unit: 0,
        count: RUN,
    };
    dev.control.clear_capture();
    dev.volume
        .stage_unit_read_run(&possible, (slot, 0), RUN)
        .unwrap();
    poll(&mut dev);
    let (token, start) = *submitted(&dev.control, Operation::Read).last().unwrap();
    assert_eq!(start, slot_start(slot), "premise: the read-back of the run");
    let whole = Fault::Status(DeviceStatus::Kernel(JOIN as i32));
    dev.control.fault(token, whole);
    assert_eq!(finish_for(&mut dev, &mut stage), read);
    assert_eq!(
        flags(&stage),
        [false; RUN as usize],
        "a read that moved no byte verifies no unit of its run"
    );
    let torn = slot_start(slot) as usize + 2 * UNIT_LEN + UNIT_LEN / 2;
    dev.control.write_device(torn, &[0xA5; UNIT_LEN / 2]);
    dev.volume
        .stage_unit_read_run(&possible, (slot, 0), RUN)
        .unwrap();
    assert_eq!(finish_for(&mut dev, &mut stage), read);
    assert_eq!(
        flags(&stage),
        [true, true, false, true],
        "the unit whose second half differs on the device stays unverified and every other unit verifies"
    );
    dev.control.clear_capture();
    dev.volume
        .stage_unit_run(&possible, &mut stage, (2, 1))
        .unwrap();
    let rewritten = UnitDone::Written {
        slot,
        unit: 2,
        count: 1,
    };
    assert_eq!(finish(&mut dev), rewritten);
    assert_eq!(
        flags(&stage),
        [true, true, false, true],
        "a write of one unit keeps the other units' flags"
    );
    let unit = UNIT_LEN as u32;
    let third = slot_start(slot) + 2 * u64::from(unit);
    assert_eq!(slot_writes(&dev, slot), [(third, unit)]);
    dev.volume
        .stage_unit_read_run(&possible, (slot, 2), 2)
        .unwrap();
    let reread = UnitDone::Read {
        slot,
        unit: 2,
        count: 2,
    };
    assert_eq!(finish_for(&mut dev, &mut stage), reread);
    assert!(
        stage.verified(),
        "a read-back from the rewritten unit to the run's end verifies the stage"
    );
}

/// The fifth unit belongs to the stage but lies beyond the four-unit slot. A run past the slot or the stage, with a
/// count above `RUN`, a count of zero, or an exclusive end above `u32::MAX` returns `Err(UnitRefused::Range)` and
/// stages no command, and the stage's abandon then leaves slot 0 outside quarantine. The control stages a run inside
/// the slot; abandoning the stage after the write quarantines slot 0.
#[test]
fn a_run_past_the_slot_the_stage_or_the_run_is_refused_with_nothing_staged() {
    for control in [false, true] {
        let storage = storage(JOIN);
        let buffers = arena_maintaining(2, JOIN);
        let mut dev = Device::laid_out(&storage, &buffers, test_layout());
        published(&storage, &mut dev, 1..=3);
        let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
        let (shard, session) = dev.pair();
        let checkpoint = Checkpoint {
            shard,
            session,
            capture: 2,
        };
        let units = vec![Box::new([0x5A; UNIT_LEN]); 5];
        let mut stage = StagedCheckpoint::reserved_at(&mut possible, checkpoint, 0, units);
        dev.control.clear_capture();
        let runs = [(3, 2), (4, 1), (5, 1), (1, RUN + 1), (0, 0), (u32::MAX, 1)];
        for run in runs {
            assert_eq!(
                dev.volume.stage_unit_run(&possible, &mut stage, run),
                Err(UnitRefused::Range),
                "{run:?}"
            );
            assert!(dev.volume.metadata.commands[JOURNAL].is_none(), "{run:?}");
        }
        if control {
            dev.volume
                .stage_unit_run(&possible, &mut stage, (0, RUN))
                .unwrap();
            assert_eq!(
                finish(&mut dev),
                UnitDone::Written {
                    slot: 0,
                    unit: 0,
                    count: RUN
                }
            );
        }
        for _ in 0..8 {
            poll(&mut dev);
        }
        let written = slot_writes(&dev, 0).len();
        assert_eq!(written, usize::from(control), "control {control}");
        stage.abandon(&mut possible);
        let quarantined: &[u32] = if control { &[0] } else { &[] };
        assert_eq!(
            possible.quarantined(),
            quarantined,
            "control {control}: a staged run's abandon quarantines the slot and a refused run's leaves it free"
        );
    }
}

#[test]
fn a_failed_run_fails_whole_and_its_retry_rewrites_every_unit() {
    let storage = storage(JOIN);
    let buffers = arena_maintaining(2, JOIN);
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
    let mut stage = staged(&mut possible, (BlockWrite::Atomic, 2), &entries());
    let slot = stage.slot();
    let start = slot_start(slot) as usize;
    let before = dev.control.device(start, JOIN as usize);
    assert!(
        before[8192..] != joined(&stage, 2..4),
        "premise: the slot's last two units hold other bytes"
    );
    dev.volume
        .stage_unit_run(&possible, &mut stage, (0, RUN))
        .unwrap();
    poll(&mut dev);
    let (token, at) = *submitted(&dev.control, Operation::Write).last().unwrap();
    assert_eq!(at, start as u64, "premise: the run's write");
    dev.control.fault(token, Fault::Short { units: 2 });
    let failed = UnitDone::Failed {
        slot,
        unit: 0,
        count: RUN,
    };
    assert_eq!(finish(&mut dev), failed);
    let landed = dev.control.device(start, JOIN as usize);
    assert!(landed[..8192] == joined(&stage, 0..2) && landed[8192..] == before[8192..]);
    dev.control.clear_capture();
    dev.volume
        .stage_unit_run(&possible, &mut stage, (0, RUN))
        .unwrap();
    let written = UnitDone::Written {
        slot,
        unit: 0,
        count: RUN,
    };
    assert_eq!(finish(&mut dev), written);
    assert_eq!(slot_writes(&dev, slot), [(start as u64, JOIN)]);
    assert!(dev.control.device(start, JOIN as usize) == joined(&stage, 0..4));
    for unit in 0..RUN {
        dev.volume.stage_unit_read(&possible, (slot, unit)).unwrap();
        finish_for(&mut dev, &mut stage);
    }
    assert!(stage.verified(), "premise: every unit reads back equal");
    dev.volume
        .stage_unit_run(&possible, &mut stage, (1, RUN - 1))
        .unwrap();
    let verified: Vec<bool> = (0..RUN).map(|unit| stage.unit_verified(unit)).collect();
    assert_eq!(verified, [true, false, false, false]);
    let later = UnitDone::Written {
        slot,
        unit: 1,
        count: RUN - 1,
    };
    assert_eq!(finish(&mut dev), later);
}

/// An `InvalidRange` refusal produces one `UnitDone::Failed` for all four units and leaves the slot unchanged. The retry writes all four units together.
#[test]
fn a_run_whose_submit_the_device_refuses_fails_whole_with_no_write_and_its_retry_writes_every_unit()
{
    use crate::storage::{RefusalReason, SubmitRefusal};
    let storage = storage(JOIN);
    let buffers = arena_maintaining(2, JOIN);
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
    let mut stage = staged(&mut possible, (BlockWrite::Atomic, 2), &entries());
    let slot = stage.slot();
    let start = slot_start(slot) as usize;
    let before = dev.control.device(start, JOIN as usize);
    dev.control.clear_capture();
    dev.volume
        .stage_unit_run(&possible, &mut stage, (0, RUN))
        .unwrap();
    dev.control.refuse_next(SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    });
    let failed = UnitDone::Failed {
        slot,
        unit: 0,
        count: RUN,
    };
    assert_eq!(finish(&mut dev), failed);
    assert_eq!(slot_writes(&dev, slot), [], "the refused run");
    assert!(dev.control.device(start, JOIN as usize) == before);
    assert!(
        !dev.volume.is_lost(),
        "premise: the refusal leaves the device live"
    );
    dev.volume
        .stage_unit_run(&possible, &mut stage, (0, RUN))
        .unwrap();
    let written = UnitDone::Written {
        slot,
        unit: 0,
        count: RUN,
    };
    assert_eq!(finish(&mut dev), written);
    assert_eq!(slot_writes(&dev, slot), [(start as u64, JOIN)]);
    assert!(dev.control.device(start, JOIN as usize) == joined(&stage, 0..4));
}

/// When driver submission of a run unwinds, closing the volume with `QuiesceMode::Reset` yields one
/// `UnitDone::Failed` covering all four units, and abandoning the stage quarantines its slot.
#[test]
fn an_unwound_run_fails_whole_once() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::super::device::sim::Unwind;

    let storage = storage(JOIN);
    let buffers = arena_maintaining(2, JOIN);
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
    let mut stage = staged(&mut possible, (BlockWrite::Atomic, 2), &entries());
    let slot = stage.slot();
    dev.volume
        .stage_unit_run(&possible, &mut stage, (0, RUN))
        .unwrap();
    dev.control.unwind_next(Some(Unwind::Submit));
    let mut out = Vec::with_capacity(16);
    let unwound = catch_unwind(AssertUnwindSafe(|| dev.volume.poll_storage(0, &mut out)));
    dev.control.unwind_next(None);
    assert!(unwound.is_err(), "premise: the submit unwinds");
    let mut ended = Vec::new();
    dev.control.set_quiesce(QuiesceMode::Reset);
    let mut progress = dev.volume.close();
    for _ in 0..4 {
        poll(&mut dev);
        ended.extend(dev.volume.take_unit());
        progress = dev.volume.close();
    }
    assert!(
        matches!(progress, QuiesceProgress::Quiesced(_)),
        "{progress:?}"
    );
    let failed = UnitDone::Failed {
        slot,
        unit: 0,
        count: RUN,
    };
    assert_eq!(ended, [failed]);
    stage.abandon(&mut possible);
    assert_eq!(possible.quarantined(), [slot]);
}

/// `outside_units` keeps an entry only if all its rows lie outside `damaged`. Row `r` lies in unit
/// `1 + r / UNIT_ENTRIES`.
fn outside_units(entries: &[CaptureEntry], damaged: &[u32]) -> Vec<CaptureEntry> {
    let rows = UNIT_ENTRIES as usize;
    let mut first = 0;
    let mut kept = Vec::new();
    for entry in entries {
        let last = first + entry.extents.len() - 1;
        let units = 1 + first / rows..=1 + last / rows;
        if !damaged.iter().any(|&unit| units.contains(&(unit as usize))) {
            kept.push(entry.clone());
        }
        first = last + 1;
    }
    kept
}

fn read_slot(
    write: BlockWrite,
    prefix: &[u8],
    named: crate::failover::records::NamedCheckpoint,
    entries: usize,
    unreadable: Option<u32>,
) -> super::super::checkpoint::SlotLoad {
    let layout = test_layout();
    let mut reader = SlotReader::with_read_len(
        (Crc32c::detect(), write),
        &layout,
        shard(),
        (named, 0, &[]),
        SESSION,
        (load_limits(entries), &EngineBudget::unlimited()),
        routing(4),
        (READ_LEN, WINDOWS),
    )
    .unwrap()
    .reading_units(2, u64::MAX);
    let at = |unit: u32| slot_start(named.slot) + u64::from(unit) * UNIT_LEN as u64;
    while let Some(range) = reader.next_read() {
        let start = range.start() as usize;
        match unreadable.is_some_and(|unit| (range.start()..range.end()).contains(&at(unit))) {
            true => reader.unread(range),
            false => reader.complete(range, &prefix[start..start + range.byte_len() as usize]),
        }
    }
    reader.load()
}

/// Returns the units of capture 2 whose device bytes differ from its retained bytes.
fn torn_run(write: BlockWrite, landing: Option<u64>) -> Vec<u32> {
    let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(BlockWrite::Sealed));
    let storage = storage(JOIN);
    let buffers = arena_maintaining(2, JOIN);
    let mut dev = tenure_volume(&storage, &buffers);
    assert_eq!(
        dev.volume.metadata.area.block_write(),
        write,
        "premise: the verdict"
    );
    published(&storage, &mut dev, 1..=3);
    let layout = test_layout();
    let store = super::super::store::sim::Shared::new();
    let seeded = ShardRecord {
        attempts: 1,
        ..record()
    };
    client(&store).create_shard(seeded).unwrap();
    let mut host = client(&store);
    let own = Target {
        generation: seeded.generation,
        owner: Host::new(OWNER).unwrap(),
        attempts: 1,
    };
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
    let entries = entries();
    let mut first = staged(&mut possible, (write, 1), &entries);
    let slot = first.slot();
    dev.volume
        .stage_unit_run(&possible, &mut first, (0, RUN))
        .unwrap();
    let written = UnitDone::Written {
        slot,
        unit: 0,
        count: RUN,
    };
    assert_eq!(finish(&mut dev), written, "{write:?} {landing:?}");
    for unit in 0..RUN {
        dev.volume.stage_unit_read(&possible, (slot, unit)).unwrap();
        finish_for(&mut dev, &mut first);
    }
    let named_bytes = joined(&first, 0..4);
    let mut pass = Capture::at_counter(0);
    let cap = SideCap {
        entries: 1,
        words: 1,
    };
    pass.start((1, CaptureEpoch::default()), 1, 0, 1, true, cap)
        .unwrap();
    pass.advance(1).unwrap();
    let proof = pass
        .intact((shard(), SESSION), CaptureEpoch::default())
        .unwrap();
    let current = host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let epoch = CaptureEpoch::default();
    let held = (own, None);
    publish(
        &mut host,
        &mut possible,
        &current,
        held,
        (&proof, epoch),
        &mut first,
    )
    .unwrap();
    let (named, recorded) = (first.named(), stored(&store));

    let mut next = staged(&mut possible, (write, 2), &entries);
    let exposed = next.slot();
    assert_ne!(
        exposed, slot,
        "the next stage reserves around the named slot"
    );
    let mut other = PossiblyNamed::new((shard(), SESSION), layout, None);
    let others: Vec<CaptureEntry> = (0..entries.len())
        .map(|at| entry(at, 3, 8 * at as u64 + 4))
        .collect();
    let older = joined(&staged(&mut other, (write, 7), &others), 0..4);
    let tail = 2 * UNIT_LEN + 2048..3 * UNIT_LEN;
    assert!(
        older[tail.clone()] != joined(&next, 2..3)[2048..]
            && older[3 * UNIT_LEN..] != joined(&next, 3..4)[..],
        "premise: unit 2's last four sectors and unit 3 differ from the device's bytes"
    );
    let image = joined(&next, 0..4);
    assert!(
        older[TORN - 512..TORN] != image[TORN - 512..TORN]
            && older[TORN..TORN + 512] != image[TORN..TORN + 512],
        "premise: the run's image differs from the device's bytes in the last sector ahead of the tear and \
         in the first behind it, both in unit 2"
    );
    if landing.is_none() {
        dev.control
            .write_device(slot_start(exposed) as usize, &older);
    }
    let before = (dev.control).device(0, layout.units as usize * IO_UNIT);
    dev.control.clear_capture();
    dev.volume
        .stage_unit_run(&possible, &mut next, (0, RUN))
        .unwrap();
    poll(&mut dev);
    let (token, at) = *submitted(&dev.control, Operation::Write).last().unwrap();
    assert_eq!(at, slot_start(exposed), "premise: the run's write");
    let mut ended = Vec::new();
    match landing {
        Some(seed) => {
            dev.control.fault(token, Fault::UnqualifiedLanding { seed });
            for _ in 0..64 {
                step(&mut dev.volume, &dev.control, &mut Vec::with_capacity(16));
                assert_eq!(dev.volume.take_unit_for(&mut next), None);
            }
            let landed = Event::Landed { token, seed };
            assert!(dev.control.events().contains(&landed));
        }
        None => {
            dev.control.fault(token, Fault::TornWrite { sectors: 20 });
            ended.push(finish(&mut dev));
        }
    }
    dev.control.set_quiesce(QuiesceMode::Reset);
    let mut progress = dev.volume.close();
    for _ in 0..4 {
        poll(&mut dev);
        ended.extend(dev.volume.take_unit_for(&mut next));
        progress = dev.volume.close();
    }
    assert!(
        matches!(progress, QuiesceProgress::Quiesced(_)),
        "{progress:?}"
    );
    let failed = UnitDone::Failed {
        slot: exposed,
        unit: 0,
        count: RUN,
    };
    assert_eq!(ended, [failed], "{write:?} {landing:?}");
    let torn = next.named();
    let retained: Vec<Vec<u8>> = (next.units().iter()).map(|unit| unit.to_vec()).collect();
    next.abandon(&mut possible);
    assert_eq!(possible.slots(), [slot]);
    assert_eq!(possible.quarantined(), [exposed]);
    assert_eq!(stored(&store), recorded, "the cut wrote no record");

    let prefix = (dev.control).device(0, layout.units as usize * IO_UNIT);
    let named_start = slot_start(slot) as usize;
    assert!(prefix[named_start..named_start + JOIN as usize] == named_bytes);
    let run = slot_start(exposed) as usize..slot_start(exposed) as usize + JOIN as usize;
    assert!(
        prefix[..run.start] == before[..run.start] && prefix[run.end..] == before[run.end..],
        "{write:?} {landing:?}: the prefix keeps its bytes below the run and above it"
    );
    if landing.is_none() {
        assert!(
            prefix[run.start..run.start + TORN] == image[..TORN]
                && prefix[run.start + TORN..run.end] == older[TORN..],
            "{write:?}: the run's first 20 sectors hold its image and each sector behind them the bytes the \
             device held before the run"
        );
    }
    let capture = dev.control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    let writes: Vec<(u64, u32)> = (capture.events.iter())
        .filter_map(|event| match event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } if (device.start() as usize) < prefix.len() => {
                Some((device.start(), device.byte_len()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        writes,
        [(run.start as u64, JOIN)],
        "{write:?} {landing:?}: the run's write is the one write the device accepted in the prefix"
    );
    let load = read_slot(write, &prefix, named, entries.len(), None);
    assert_eq!(load.damage, None, "{write:?} {landing:?}: the named slot");
    assert_eq!(load.load(), GuardedLoad::Warm(entries.clone()));
    let start = slot_start(exposed) as usize;
    let damaged: Vec<u32> = (0..RUN)
        .filter(|&unit| {
            let at = start + unit as usize * UNIT_LEN;
            prefix[at..at + UNIT_LEN] != retained[unit as usize][..]
        })
        .collect();
    for unit in 1..RUN {
        let load = read_slot(write, &prefix, named, entries.len(), Some(unit));
        assert_eq!(load.lost, [unit], "{write:?}: a unit of the joined run");
        assert_eq!(loaded(load.load()), outside_units(&entries, &[unit]));

        let what = format!("{write:?} {landing:?}: unit {unit} of the torn run");
        let load = read_slot(write, &prefix, torn, entries.len(), Some(unit));
        let damage = load.damage.as_ref().expect("the unread unit");
        let others: Vec<u32> = (damaged.iter().copied()).filter(|&at| at != unit).collect();
        let gone: Vec<u32> = others.iter().copied().chain([unit]).collect();
        let kept = outside_units(&entries, &gone);
        assert_eq!(damage.failed, others, "{what}");
        match kept.is_empty() {
            true => {
                assert_eq!((&load.lost[..], &damage.unread[..]), (&[][..], &[unit][..]));
                assert!(!load.installable(), "{what}: no whole entry is left");
            }
            false => {
                assert_eq!((&load.lost[..], &damage.unread[..]), (&[unit][..], &[][..]));
                assert_eq!(loaded(load.load()), kept, "{what}");
            }
        }
    }
    let load = read_slot(write, &prefix, torn, entries.len(), None);
    let failed = (load.damage.as_ref()).map_or(Vec::new(), |damage| damage.failed.clone());
    let unread = (load.damage.as_ref()).map_or(Vec::new(), |damage| damage.unread.clone());
    assert_eq!(
        (failed, unread),
        (damaged.clone(), Vec::new()),
        "{write:?} {landing:?}"
    );
    assert_eq!(loaded(load.load()), outside_units(&entries, &damaged));
    damaged
}

#[test]
fn a_torn_run_leaves_the_named_checkpoint_whole_and_its_own_damaged_units_refused_one_by_one() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let torn = SEEDS
            .iter()
            .filter(|&&seed| !torn_run(write, Some(seed)).is_empty())
            .count();
        assert!(torn > 0, "{write:?}: some landing damages a unit");
        assert_eq!(
            torn_run(write, None),
            [2, 3],
            "{write:?}: a run torn at sector 20"
        );
    }
}

fn attached_runs(
    storage: &Storage<TestPlatform>,
    maintenance: u32,
    transfer: u32,
) -> Result<(u32, u32), AttachError> {
    let buffers = arena_maintaining(2, maintenance);
    attach_shaped(storage, &buffers, DEPTH, transfer)
        .map(|(volume, _)| (volume.checkpoint_run(), volume.pass_run()))
}

#[test]
fn attach_refuses_a_write_join_off_the_unit_or_above_write_max_with_its_reason() {
    for transfer in [JOIN, JOIN / 2] {
        for join in [1, 4095, 6144, transfer + 4096, 2 * JOIN, u32::MAX] {
            let refused = AttachError::WriteJoin {
                write_join: join,
                write_max: transfer,
            };
            assert_eq!(attached_runs(&storage(join), JOIN, transfer), Err(refused));
        }
        for join in [0, 4096, transfer] {
            assert!(
                attached_runs(&storage(join), JOIN, transfer).is_ok(),
                "{join}"
            );
        }
    }
    let refused = AttachError::WriteJoin {
        write_join: 2 * JOIN,
        write_max: JOIN,
    };
    assert_eq!(
        attached_runs(&storage(2 * JOIN), 2 * JOIN, 2 * JOIN),
        Err(refused)
    );
}

#[test]
fn the_pass_run_is_the_least_of_the_buffer_the_transfer_and_the_share_and_the_checkpoint_run_is_the_join_under_it()
 {
    let geometries = [
        (JOIN, JOIN, JOIN, (RUN, RUN)),
        (JOIN / 2, JOIN, JOIN, (2, RUN)),
        (0, JOIN, JOIN, (1, RUN)),
        (JOIN, JOIN / 2, JOIN, (2, 2)),
        (0, JOIN / 2, JOIN, (1, 2)),
        (JOIN / 2, JOIN, JOIN / 2, (2, 2)),
        (JOIN / 4, JOIN, JOIN / 2, (1, 2)),
        (0, JOIN, JOIN / 2, (1, 2)),
        (0, JOIN / 4, JOIN, (1, 1)),
    ];
    for (join, maintenance, transfer, runs) in geometries {
        let attached = attached_runs(&storage(join), maintenance, transfer);
        assert_eq!(attached, Ok(runs), "{join} {maintenance} {transfer}");
    }
    let share = HostShare {
        bytes: 1 << 18,
        interval: 1 << 20,
        owners: 1,
    };
    let small = || {
        prefixed_storage_with(|volume| {
            volume.metadata_commands = 2;
            volume.write_join = JOIN;
            volume.recovery.io = share;
        })
    };
    assert_eq!(attached_runs(&small(), JOIN, JOIN), Ok((2, 2)));
    let small = small();
    let buffers = arena_maintaining(2, JOIN);
    let mut dev = Device::laid_out(&small, &buffers, test_layout());
    published(&small, &mut dev, 1..=3);
    let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
    let mut stage = staged(&mut possible, (BlockWrite::Atomic, 2), &entries());
    let slot = stage.slot();
    let before = dev.volume.recovery_report().io_peak_bytes;
    assert!(
        before < 2 * UNIT_LEN as u64,
        "premise: the share's peak {before}"
    );
    dev.volume
        .stage_unit_run(&possible, &mut stage, (0, 2))
        .unwrap();
    let written = UnitDone::Written {
        slot,
        unit: 0,
        count: 2,
    };
    assert_eq!(finish(&mut dev), written);
    let peak = dev.volume.recovery_report().io_peak_bytes;
    assert_eq!(
        peak,
        2 * UNIT_LEN as u64,
        "the share charges the run's bytes"
    );
}

/// A share too small for two runs would hold the read-back and the write behind it back for good.
#[test]
fn a_rotating_disk_joins_two_runs_where_its_share_admits_both_at_once_and_no_other_kind_joins() {
    let joined = |kind: fn(&mut AttachFacts), bytes: u64| {
        let share = HostShare {
            bytes,
            interval: 1 << 20,
            owners: 1,
        };
        let storage = prefixed_storage_with(|volume| {
            volume.metadata_commands = 2;
            volume.write_join = JOIN;
            volume.recovery.io = share;
        });
        let buffers = arena_maintaining(2, JOIN);
        let _kind = OfKind::hold(kind);
        let (mut volume, _) = attach_shaped(&storage, &buffers, DEPTH, JOIN).expect("it attaches");
        let run = volume.pass_run();
        (run, volume.joins_runs(), volume.unit_share_holds(2 * run))
    };
    let hdd: fn(&mut AttachFacts) = |facts| facts.kind = DeviceKind::Hdd;
    let ebs: fn(&mut AttachFacts) = |facts| facts.kind = DeviceKind::Ebs;
    let two = 2 * u64::from(JOIN) + UNIT_LEN as u64;
    assert_eq!(joined(hdd, two), (RUN, true, true));
    assert!(
        !joined(hdd, two - 1).1,
        "one byte short of two runs and a block"
    );
    assert!(!joined(ebs, 1 << 30).1);
}

/// A pass writes a run and reads it back, so a driver that takes the one length for writes alone holds a run to a
/// transfer.
#[test]
fn the_pass_run_is_longer_than_a_transfer_where_the_driver_takes_such_a_write_and_such_a_read() {
    let run = |write, read| {
        let storage = storage(JOIN);
        let buffers = arena_maintaining(2, 4 * BUFFER);
        LONG_WRITE.set(write);
        LONG_READ.set(read);
        let authority = ServingAuthority::fixture();
        let attached = attach_under(&storage, &buffers, &media(MEDIA), authority);
        LONG_WRITE.set(0);
        LONG_READ.set(0);
        let (volume, _) = attached.expect("the volume attaches");
        volume.pass_run()
    };
    let transfer = BUFFER / UNIT_LEN as u32;
    let runs = [
        run(0, 0),
        run(4 * BUFFER, 0),
        run(0, 4 * BUFFER),
        run(4 * BUFFER, 2 * BUFFER),
        run(8 * BUFFER, 8 * BUFFER),
    ];
    assert_eq!(runs, [1, 1, 1, 2, 4].map(|transfers| transfers * transfer));
}

#[test]
fn a_run_past_a_shorter_stage_inside_its_slot_is_refused_with_nothing_staged() {
    for control in [false, true] {
        let storage = storage(JOIN);
        let buffers = arena_maintaining(2, JOIN);
        let mut dev = Device::laid_out(&storage, &buffers, test_layout());
        published(&storage, &mut dev, 1..=3);
        let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
        let (shard, session) = dev.pair();
        let checkpoint = Checkpoint {
            shard,
            session,
            capture: 2,
        };
        let units = vec![Box::new([0x5A; UNIT_LEN]); 3];
        let mut stage = StagedCheckpoint::reserved_at(&mut possible, checkpoint, 0, units);
        dev.control.clear_capture();
        for run in [(2, 2), (3, 1)] {
            assert_eq!(
                dev.volume.stage_unit_run(&possible, &mut stage, run),
                Err(UnitRefused::Range),
                "{run:?}"
            );
            assert!(dev.volume.metadata.commands[JOURNAL].is_none(), "{run:?}");
        }
        for _ in 0..8 {
            poll(&mut dev);
        }
        assert_eq!(slot_writes(&dev, 0), []);
        let runs: &[((u32, u32), u64)] = if control {
            &[((2, 1), 2), ((0, 3), 0)]
        } else {
            &[]
        };
        for &(run, at) in runs {
            dev.volume
                .stage_unit_run(&possible, &mut stage, run)
                .unwrap();
            let written = UnitDone::Written {
                slot: 0,
                unit: run.0,
                count: run.1,
            };
            assert_eq!(finish(&mut dev), written);
            let last = slot_writes(&dev, 0).last().copied();
            let range = (
                slot_start(0) + at * UNIT_LEN as u64,
                run.1 * UNIT_LEN as u32,
            );
            assert_eq!(last, Some(range), "{run:?}");
        }
        stage.abandon(&mut possible);
        let quarantined: &[u32] = if control { &[0] } else { &[] };
        assert_eq!(
            possible.quarantined(),
            quarantined,
            "control {control}: a staged run of the short stage exposes its slot and a refused run's leaves it free"
        );
    }
}

/// The maintenance buffer can limit `checkpoint_run` below the join size.
#[test]
fn a_run_above_a_nonzero_join_inside_the_stage_and_the_slot_is_refused_and_a_later_run_lands_at_its_units()
 {
    let storage = storage(JOIN);
    let buffers = arena_maintaining(2, JOIN / 2);
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    assert_eq!(dev.volume.checkpoint_run(), 2, "premise: a run of two");
    let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
    let mut stage = staged(&mut possible, (BlockWrite::Atomic, 2), &entries());
    let slot = stage.slot();
    assert_eq!(stage.units().len(), RUN as usize, "premise: four units");
    let start = slot_start(slot);
    let before = dev.control.device(start as usize, JOIN as usize);
    assert!(
        before[UNIT_LEN..3 * UNIT_LEN] != joined(&stage, 1..3),
        "premise: units 1 and 2 of the slot hold other bytes"
    );
    dev.control.clear_capture();
    for run in [(0, 3), (1, 3)] {
        assert_eq!(
            dev.volume.stage_unit_run(&possible, &mut stage, run),
            Err(UnitRefused::Range),
            "{run:?}"
        );
        assert!(dev.volume.metadata.commands[JOURNAL].is_none(), "{run:?}");
    }
    assert_eq!(slot_writes(&dev, slot), []);
    let unit = u64::from(UNIT_LEN as u32);
    for (run, at) in [
        ((0, 1), start),
        ((1, 2), start + unit),
        ((3, 1), start + 3 * unit),
    ] {
        dev.volume
            .stage_unit_run(&possible, &mut stage, run)
            .unwrap();
        let written = UnitDone::Written {
            slot,
            unit: run.0,
            count: run.1,
        };
        assert_eq!(finish(&mut dev), written, "{run:?}");
        let last = slot_writes(&dev, slot).last().copied();
        assert_eq!(last, Some((at, run.1 * UNIT_LEN as u32)), "{run:?}");
        let (from, to) = (run.0 as usize, (run.0 + run.1) as usize);
        let landed = dev.control.device(at as usize, (to - from) * UNIT_LEN);
        assert!(
            landed == joined(&stage, from..to),
            "{run:?}: the run's bytes in order"
        );
    }
    assert_eq!(slot_writes(&dev, slot).len(), 3);
    assert!(dev.control.device(start as usize, JOIN as usize) == joined(&stage, 0..4));
}

/// A run's write, or a read-back of one unit, whose success lands after a planned withdrawal, a storage withdrawal, a loss, a close or the serving window's expiry ends `Failed`. The serving control ends `Written` for a write and `Read` for a read-back.
#[test]
fn a_unit_command_whose_success_lands_after_the_volume_withdrew_closed_or_was_lost_fails_whole() {
    use crate::failover::serving::{Cause, Event as Serving};
    for read in [false, true] {
        for case in [
            "serving",
            "withdrawn",
            "storage withdrawn",
            "lost",
            "lost at pick",
            "closed",
            "window expired",
            "expired ahead",
        ] {
            let storage = storage(JOIN);
            let buffers = arena_maintaining(2, JOIN);
            let mut dev = Device::laid_out(&storage, &buffers, test_layout());
            published(&storage, &mut dev, 1..=3);
            let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
            let mut stage = staged(&mut possible, (BlockWrite::Atomic, 2), &entries());
            let slot = stage.slot();
            dev.volume
                .stage_unit_run(&possible, &mut stage, (0, RUN))
                .unwrap();
            let operation = if read {
                assert_eq!(
                    finish(&mut dev),
                    UnitDone::Written {
                        slot,
                        unit: 0,
                        count: RUN
                    },
                    "{case}: premise: the run is written"
                );
                dev.volume.stage_unit_read(&possible, (slot, 0)).unwrap();
                Operation::Read
            } else {
                Operation::Write
            };
            poll(&mut dev);
            let (token, at) = *submitted(&dev.control, operation).last().unwrap();
            assert_eq!(at, slot_start(slot), "{case}: premise: the held command");
            dev.control.hold(token);
            match case {
                "withdrawn" => {
                    let _ = (dev.volume).authority_event(Serving::Withdraw(Cause::Planned));
                }
                "storage withdrawn" => {
                    let _ = storage.withdraw();
                    poll(&mut dev);
                }
                "lost" => {
                    dev.control.set_gone();
                    poll(&mut dev);
                    assert!(
                        dev.volume.is_lost(),
                        "{case}: premise: the volume latched the loss"
                    );
                }
                "closed" => {
                    let _ = dev.volume.close();
                }
                "lost at pick" => dev.control.latch_gone_at_pick(),
                "window expired" => {
                    let _ = (dev.volume).authority_event(Serving::Expire { now: 0 });
                    assert_eq!(
                        (dev.volume.authority_state(), dev.volume.is_lost()),
                        (crate::failover::serving::State::Serving, false),
                        "{case}: premise: the expiry leaves the volume serving and present"
                    );
                }
                "expired ahead" => {
                    let own = dev.volume.serving_sample();
                    let (start, end, _) = dev.volume.serving_window();
                    assert!(
                        end.is_some_and(|end| own + 1 < end),
                        "{case}: premise: the stamp lies inside the open window {start:?} to {end:?}"
                    );
                    let _ = (dev.volume).authority_event(Serving::Expire { now: own + 1 });
                    assert_eq!(
                        (
                            dev.volume.window_basis(),
                            dev.volume.serving_window().2,
                            dev.volume.serving_sample(),
                            dev.volume.authority_state(),
                            dev.volume.is_lost()
                        ),
                        (
                            Some(crate::storage::Basis::Report),
                            Some(own + 1),
                            own,
                            crate::failover::serving::State::Serving,
                            false
                        ),
                        "{case}: premise: a Report-basis close is recorded one tick ahead of the sample, which stays"
                    );
                }
                _ => {}
            }
            assert_eq!(
                dev.volume.take_unit(),
                None,
                "{case}: premise: the command is outstanding"
            );
            dev.control.release(token);
            let mut ended = Vec::new();
            let present = !dev.control.gone();
            dev.control.clear_capture();
            for turn in 0..16 {
                step(&mut dev.volume, &dev.control, &mut Vec::with_capacity(16));
                ended.extend(dev.volume.take_unit());
                if case == "closed" {
                    let _ = dev.volume.close();
                }
                if case == "lost at pick" && turn == 0 {
                    let len = if read { UNIT_LEN as u32 } else { JOIN };
                    let delivered = (dev.control.capture().events.iter()).any(|event| {
                        matches!(event, Captured::Delivered { token: at, status }
                            if *at == token && status.classify(len) == Classification::Success)
                    });
                    let witnessed = (present, delivered, dev.control.gone());
                    assert_eq!(
                        witnessed,
                        (true, true, true),
                        "{case}, read {read}: the device was present ahead of the turn, and the turn delivered the held command's success and latched the loss"
                    );
                    let behind = (
                        ended.len(),
                        dev.volume.metadata.commands[JOURNAL].is_none(),
                        dev.volume.lost,
                        storage.readiness.state().stops_metadata(),
                    );
                    assert_eq!(
                        behind,
                        (1, true, true, true),
                        "{case}, read {read}: the turn that picked the success ended it, emptied the journal cell, latched the loss and withdrew readiness"
                    );
                }
            }
            if case == "expired ahead" {
                let len = if read { UNIT_LEN as u32 } else { JOIN };
                let delivered = (dev.control.capture().events.iter()).any(|event| {
                    matches!(event, Captured::Delivered { token: at, status }
                        if *at == token && status.classify(len) == Classification::Success)
                });
                assert!(
                    delivered,
                    "{case}, read {read}: the device delivered the held command's success"
                );
            }
            let expected = match (case, read) {
                ("serving", false) => UnitDone::Written {
                    slot,
                    unit: 0,
                    count: RUN,
                },
                ("serving", true) => UnitDone::Read {
                    slot,
                    unit: 0,
                    count: 1,
                },
                (_, false) => UnitDone::Failed {
                    slot,
                    unit: 0,
                    count: RUN,
                },
                (_, true) => UnitDone::Failed {
                    slot,
                    unit: 0,
                    count: 1,
                },
            };
            assert_eq!(
                ended,
                [expected],
                "{case}, read {read}: a late success of a unit command"
            );
        }
    }
}

/// If the device latches loss at the deadline sample after delivering a successful run write or one-unit read-back
/// but before the volume applies the completion, the volume reports `Failed` exactly once.
/// The same failure rule applies to both `poll_terminals` and `poll_storage`.
/// If the driver's loss query unwinds while the volume processes the successful completion, the volume reports `Failed` exactly once.
/// When `act` is `None`, the volume reports `Written` for a write and `Read` for a read-back.
#[test]
fn a_unit_success_whose_loss_the_driver_latches_at_the_deadline_sample_after_its_pickup_fails_whole()
 {
    use super::super::device::sim::{AtSample, Unwind};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    for read in [false, true] {
        for terminals in [false, true] {
            for (act, status_failed) in [
                (None, false),
                (Some(AtSample::Gone), false),
                (Some(AtSample::UnwindLossQuery), false),
                (Some(AtSample::UnwindLossQuery), true),
            ] {
                let case = format!(
                    "read {read}, poll_terminals {terminals}, act {act:?}, failed status {status_failed}"
                );
                let storage = storage(JOIN);
                let buffers = arena_maintaining(2, JOIN);
                let mut dev = Device::laid_out(&storage, &buffers, test_layout());
                published(&storage, &mut dev, 1..=3);
                let mut possible = PossiblyNamed::new(dev.pair(), test_layout(), None);
                let mut stage = staged(&mut possible, (BlockWrite::Atomic, 2), &entries());
                let slot = stage.slot();
                dev.volume
                    .stage_unit_run(&possible, &mut stage, (0, RUN))
                    .unwrap();
                let operation = if read {
                    assert_eq!(
                        finish(&mut dev),
                        UnitDone::Written {
                            slot,
                            unit: 0,
                            count: RUN
                        },
                        "{case}: premise: the run is written"
                    );
                    dev.volume.stage_unit_read(&possible, (slot, 0)).unwrap();
                    Operation::Read
                } else {
                    Operation::Write
                };
                poll(&mut dev);
                let (token, at) = *submitted(&dev.control, operation).last().unwrap();
                assert_eq!(at, slot_start(slot), "{case}: premise: the held command");
                dev.control.hold(token);
                if status_failed {
                    let status = Fault::Status(DeviceStatus::Kernel(-libc::EIO));
                    dev.control.fault(token, status);
                }
                let clock = std::mem::replace(
                    &mut dev.volume.authority.clock,
                    Box::new(super::gate_fixture::ZeroClock),
                );
                dev.volume
                    .set_serving_clock(Box::new(dev.control.sampled(clock)));
                if let Some(act) = act {
                    dev.control.at_sample(act);
                }
                assert_eq!(
                    dev.volume.take_unit(),
                    None,
                    "{case}: premise: the command is outstanding"
                );
                dev.control.clear_capture();
                dev.control.release(token);
                dev.control.tick(64);
                let (done, failed) = (
                    dev.volume.report.metadata_done,
                    dev.volume.report.metadata_failed,
                );
                let mut out = Vec::with_capacity(16);
                let unwound = catch_unwind(AssertUnwindSafe(|| {
                    if terminals {
                        dev.volume.poll_terminals(0, &out);
                    } else {
                        let _ = dev.volume.poll_storage(0, &mut out);
                    }
                }))
                .is_err();
                assert_eq!(
                    (unwound, dev.control.gone()),
                    (
                        act == Some(AtSample::UnwindLossQuery) && !status_failed,
                        act == Some(AtSample::Gone)
                    ),
                    "{case}: premise: the act the sample took"
                );
                assert!(
                    !dev.volume.table.recorded_loss(),
                    "{case}: premise: the table's poll recorded no loss"
                );
                let len = if read { UNIT_LEN as u32 } else { JOIN };
                let delivered = (dev.control.capture().events.iter()).any(|event| {
                    matches!(event, Captured::Delivered { token: at, status }
                        if *at == token
                            && (status.classify(len) == Classification::Success) != status_failed)
                });
                assert!(
                    delivered,
                    "{case}: premise: the device delivered the held command's status"
                );
                assert_eq!(
                    (
                        dev.volume.report.metadata_done - done,
                        dev.volume.report.metadata_failed - failed
                    ),
                    if status_failed { (0, 1) } else { (1, 0) },
                    "{case}: premise: the poll applied that terminal alone"
                );
                if status_failed {
                    assert_eq!(
                        dev.control.scripted_unwind(),
                        (Some(Unwind::LossQuery), 0),
                        "{case}: premise: the sample armed the loss query's unwind, and no loss query took it"
                    );
                    dev.control.unwind_next(None);
                }
                let lost = act.is_some() && !status_failed;
                let behind = (
                    dev.volume.metadata.commands[JOURNAL].is_none(),
                    (dev.volume.lost, dev.volume.armed.get()),
                    storage.readiness.state().stops_metadata(),
                );
                assert_eq!(
                    behind,
                    (true, (act == Some(AtSample::Gone), unwound), lost),
                    "{case}: behind the poll, the journal cell, the volume's own loss record and the readiness"
                );
                let mut ended: Vec<UnitDone> =
                    dev.volume.take_unit_for(&mut stage).into_iter().collect();
                assert_eq!(
                    ended.len(),
                    1,
                    "{case}: the poll that picked the success ends it"
                );
                for _ in 0..16 {
                    step(&mut dev.volume, &dev.control, &mut Vec::with_capacity(16));
                    ended.extend(dev.volume.take_unit_for(&mut stage));
                }
                assert_eq!(
                    stage.unit_verified(0),
                    read && act.is_none(),
                    "{case}: the read-back's verification of the unit"
                );
                let expected = match (act, read) {
                    (None, false) => UnitDone::Written {
                        slot,
                        unit: 0,
                        count: RUN,
                    },
                    (None, true) => UnitDone::Read {
                        slot,
                        unit: 0,
                        count: 1,
                    },
                    (Some(_), false) => UnitDone::Failed {
                        slot,
                        unit: 0,
                        count: RUN,
                    },
                    (Some(_), true) => UnitDone::Failed {
                        slot,
                        unit: 0,
                        count: 1,
                    },
                };
                assert_eq!(
                    ended,
                    [expected],
                    "{case}: a unit success behind a loss latched at the deadline sample"
                );
            }
        }
    }
}

#[test]
fn an_encode_whose_input_is_above_its_budget_refuses_memory_with_its_reservation() {
    use super::super::checkpoint::{Cut, StageRefusal};
    use super::checkpoint::Encode;

    const LIMIT: usize = 1 << 20;
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 2,
    };
    let mut seen = Vec::new();
    for (case, input) in [("an input above the budget", LIMIT + 1), ("control", 0)] {
        let mut possible = PossiblyNamed::new((shard(), SESSION), test_layout(), None);
        let mut cut = Cut::new();
        for entry in &entries() {
            cut.push(entry, &EngineBudget::unlimited()).unwrap();
        }
        let reservation = possible.reserve_stage(checkpoint, &cut).unwrap();
        let encode = Encode {
            reservation,
            cut,
            input,
            budget: EngineBudget::new(LIMIT),
            kept: vec![Box::new([0; UNIT_LEN])],
        };
        let encoded = encode.run((Crc32c::detect(), BlockWrite::Atomic));
        let staged = match encoded.staged {
            Ok(stage) => Ok(stage.units().len()),
            Err((refusal, reservation)) => {
                possible.release(reservation);
                Err(refusal)
            }
        };
        seen.push((
            case,
            staged,
            encoded.kept.len(),
            encoded.cut.is_empty(),
            possible.free_slot().is_some(),
        ));
    }
    assert_eq!(
        seen,
        [
            (
                "an input above the budget",
                Err(StageRefusal::Memory),
                0,
                true,
                true
            ),
            ("control", Ok(RUN as usize), 0, true, false),
        ],
        "each case: the stage's units or its refusal, the kept buffers left, whether the cut came back \
         empty, and whether the set holds a free slot once a returned reservation is released"
    );
}

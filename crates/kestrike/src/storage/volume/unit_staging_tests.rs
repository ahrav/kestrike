//! A checkpoint-unit command is not staged, and the call returns `UnitRefused::Unadmitted`,
//! when the volume is not open, is closed or lost, or its readiness stops metadata, or the
//! serving table refuses the checkpoint-unit kind: no clock sample, no serving token, or a
//! state other than Serving.
//!
//! Each test attaches a volume to the simulated device, publishes three objects, settles the
//! journal and reserves a checkpoint stage of fifty entries. The tenure then leaves Serving by
//! an authority event alone, and the premises check that no other reason for `Unadmitted`
//! holds: the volume is neither lost nor closed, its readiness does not stop metadata and its
//! metadata is open. Premises are named `premise:` in their messages.

use super::super::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint};
use super::super::device::BufferArena;
use super::super::device::sim::Captured;
use super::super::owner::Storage;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{Device, step};
use super::checkpoint::{UnitDone, UnitRefused};
use super::journal_tests::{prefixed_storage_with, published};
use super::placement_tests::{finish_for, test_layout};
use crate::failover::serving::{Cause, Event, State};
use crate::net::ownership::Shard;

const CAPTURE: u32 = 2;
/// Ticks after the refusal, enough for any staged command to reach the device.
const TICKS: usize = 32;

/// A storage whose metadata prefix holds the units of [`test_layout`], the layout each case's attach binds.
fn storage() -> Storage<TestPlatform> {
    prefixed_storage_with(|volume| volume.metadata_commands = 2)
}

#[unit_fixture]
fn buffers() -> BufferArena<TestPlatform> {
    super::bootstrap_tests::arena_maintaining(2, 4096)
}

/// The set of a tenure that names no checkpoint, and a stage of fifty one-extent entries reserved in it.
fn reserved((shard, session): (Shard, u64)) -> (PossiblyNamed, StagedCheckpoint) {
    let mut possible = PossiblyNamed::new((shard, session), test_layout(), None);
    let entries: Vec<crate::storage::recovery::CaptureEntry> = (0..50)
        .map(|at| crate::storage::recovery::capture_tests::entry(at, 2, 8 * at as u64))
        .collect();
    let checkpoint = Checkpoint {
        shard,
        session,
        capture: CAPTURE,
    };
    let stage = StagedCheckpoint::new(
        (
            super::super::record::Crc32c::detect(),
            crate::storage::device::BlockWrite::Atomic,
        ),
        &mut possible,
        (checkpoint, &entries),
        &crate::storage::EngineBudget::unlimited(),
    )
    .expect("premise: the stage reserves a slot");
    assert!(
        !stage.units().is_empty(),
        "premise: the stage holds at least one unit"
    );
    (possible, stage)
}

/// Settles the journal and clears the device's capture, so every command the capture holds afterwards was
/// submitted after this point.
fn settle(dev: &mut Device<'_, '_>) {
    dev.persist_journal();
    assert_eq!(
        dev.control.outstanding(),
        0,
        "premise: the device holds no command before the test's calls"
    );
    dev.control.clear_capture();
}

#[unit_fixture]
/// Device ranges of the commands the device accepted inside the metadata prefix since the capture was cleared.
fn metadata_submissions(dev: &Device<'_, '_>) -> Vec<u64> {
    let metadata = test_layout().units * super::super::IO_UNIT as u64;
    let capture = dev.control.capture();
    assert!(
        !capture.overflow,
        "premise: the capture holds every device event"
    );
    capture
        .events
        .iter()
        .filter_map(|event| match event {
            Captured::Submitted { device, .. } if device.start() < metadata => Some(device.start()),
            _ => None,
        })
        .collect()
}

#[unit_fixture]
/// The premises that leave the serving table as the only reason for a refusal: the tenure's state is `state`, and
/// the volume is neither lost nor closed, its readiness does not stop metadata, and its metadata is open.
fn premises(dev: &Device<'_, '_>, state: State, when: &str) {
    assert_eq!(
        dev.volume.authority_report().state,
        state,
        "premise: {when}: the tenure's state"
    );
    assert!(!dev.volume.lost, "premise: {when}: the volume is not lost");
    assert!(
        !dev.volume.closed,
        "premise: {when}: the volume is not closed"
    );
    assert!(
        !dev.volume.readiness().stops_metadata(),
        "premise: {when}: the readiness does not stop metadata"
    );
    assert!(
        dev.volume.metadata.is_open(),
        "premise: {when}: the metadata is open"
    );
}

#[unit_fixture]
/// Ticks the volume and the device `TICKS` times and returns the unit result the ticks left, if any.
fn ticks(dev: &mut Device<'_, '_>) -> Option<UnitDone> {
    let mut out = Vec::with_capacity(16);
    for _ in 0..TICKS {
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    dev.volume.take_unit()
}

#[unit_fixture]
/// The checks after a refused staging: the stage recorded no written unit, so abandoning it frees its slot
/// instead of quarantining it, and later ticks submit no metadata command and end no unit command.
fn judge_nothing_staged(
    dev: &mut Device<'_, '_>,
    mut possible: PossiblyNamed,
    stage: StagedCheckpoint,
) {
    let slot = stage.slot();
    assert_eq!(
        (ticks(dev), metadata_submissions(dev)),
        (None, Vec::new()),
        "a refused unit command is not staged: later ticks end no unit command and submit no metadata \
         command to the device"
    );
    stage.abandon(&mut possible);
    assert_eq!(
        (possible.quarantined(), possible.free_slot()),
        (&[][..], Some(slot)),
        "the refused write recorded no written unit in the stage: its slot is free again, not quarantined"
    );
}

/// While the tenure is Serving, the write of a reserved stage's unit and its read-back are staged,
/// reach the device and end, and the stage's slot is quarantined once the stage is abandoned.
#[test]
fn a_serving_tenure_stages_the_unit_write_and_the_read_back() {
    let storage = storage();
    let buffers = buffers();
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    settle(&mut dev);
    let (mut possible, mut stage) = reserved(dev.pair());
    let slot = stage.slot();
    premises(&dev, State::Serving, "before the calls");

    assert_eq!(
        dev.volume.stage_unit_write(&possible, &mut stage, 0),
        Ok(()),
        "a Serving tenure on an open, live volume admits the unit write"
    );
    assert_eq!(
        finish_for(&mut dev, &mut stage),
        UnitDone::Written {
            slot,
            unit: 0,
            count: 1
        },
        "premise: the staged write reaches the device and ends written"
    );
    assert_eq!(
        dev.volume.stage_unit_read(&possible, (slot, 0)),
        Ok(()),
        "a Serving tenure on an open, live volume admits the unit read"
    );
    assert_eq!(
        finish_for(&mut dev, &mut stage),
        UnitDone::Read { slot, unit: 0 },
        "premise: the staged read reaches the device and ends read"
    );
    assert_eq!(
        metadata_submissions(&dev).len(),
        2,
        "premise: the write and the read are the two metadata commands the device accepted"
    );
    stage.abandon(&mut possible);
    assert_eq!(
        possible.quarantined(),
        &[slot][..],
        "premise: a stage whose unit write was staged leaves its slot quarantined"
    );
}

/// After a planned withdrawal alone, before any further tick, the write of the reserved stage's unit is refused
/// `Unadmitted`, the stage records no written unit, and later ticks submit no metadata command.
#[test]
fn a_withdrawn_tenure_refuses_the_unit_write_unadmitted() {
    let storage = storage();
    let buffers = buffers();
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    settle(&mut dev);
    let (possible, mut stage) = reserved(dev.pair());
    premises(&dev, State::Serving, "before the withdrawal");

    dev.volume.authority_event(Event::Withdraw(Cause::Planned));
    premises(&dev, State::Withdrawn, "after the withdrawal");

    assert_eq!(
        dev.volume.stage_unit_write(&possible, &mut stage, 0),
        Err(UnitRefused::Unadmitted),
        "a tenure in a state other than Serving refuses the checkpoint-unit write Unadmitted"
    );
    judge_nothing_staged(&mut dev, possible, stage);
}

/// After a planned withdrawal alone, before any further tick, the read-back of a unit is refused `Unadmitted` and
/// later ticks submit no metadata command.
#[test]
fn a_withdrawn_tenure_refuses_the_unit_read_unadmitted() {
    let storage = storage();
    let buffers = buffers();
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    settle(&mut dev);
    let (possible, stage) = reserved(dev.pair());
    let slot = stage.slot();
    premises(&dev, State::Serving, "before the withdrawal");

    dev.volume.authority_event(Event::Withdraw(Cause::Planned));
    premises(&dev, State::Withdrawn, "after the withdrawal");

    assert_eq!(
        dev.volume.stage_unit_read(&possible, (slot, 0)),
        Err(UnitRefused::Unadmitted),
        "a tenure in a state other than Serving refuses the checkpoint-unit read Unadmitted"
    );
    judge_nothing_staged(&mut dev, possible, stage);
}

/// The refusal follows the tenure, not the call order: a unit the Serving tenure wrote is refused its read-back
/// once the tenure is withdrawn, and the next unit's write is refused too.
#[test]
fn a_withdrawal_between_the_write_and_the_read_back_refuses_the_read_back() {
    let storage = storage();
    let buffers = buffers();
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    settle(&mut dev);
    let (possible, mut stage) = reserved(dev.pair());
    let slot = stage.slot();
    premises(&dev, State::Serving, "before the write");
    assert_eq!(
        dev.volume.stage_unit_write(&possible, &mut stage, 0),
        Ok(()),
        "a Serving tenure on an open, live volume admits the unit write"
    );
    assert_eq!(
        finish_for(&mut dev, &mut stage),
        UnitDone::Written {
            slot,
            unit: 0,
            count: 1
        },
        "premise: the staged write reaches the device and ends written"
    );
    dev.control.clear_capture();

    dev.volume.authority_event(Event::Withdraw(Cause::Planned));
    premises(&dev, State::Withdrawn, "after the withdrawal");

    assert_eq!(
        dev.volume.stage_unit_read(&possible, (slot, 0)),
        Err(UnitRefused::Unadmitted),
        "a tenure in a state other than Serving refuses the read-back of a unit it wrote while Serving"
    );
    assert_eq!(
        dev.volume.stage_unit_write(&possible, &mut stage, 0),
        Err(UnitRefused::Unadmitted),
        "a tenure in a state other than Serving refuses the rewrite of that unit"
    );
    assert_eq!(
        (ticks(&mut dev), metadata_submissions(&dev)),
        (None, Vec::new()),
        "the refused commands are not staged: later ticks end no unit command and submit no metadata \
         command to the device"
    );
}

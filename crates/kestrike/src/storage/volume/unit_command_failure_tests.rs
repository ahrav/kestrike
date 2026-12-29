//! A checkpoint-unit command that the device fails or the volume's close ends.
//!
//! A checkpoint-unit command runs once: its failed terminal, a refusal for good, or the volume's end, stop,
//! close, loss or withdrawal yields `UnitDone::Failed`; a failed terminal and a refusal for good leave the metadata
//! open.
//!
//! These tests judge two of those endings: a command the device accepted and then ended with a failed status, and a
//! unit write still outstanding when the volume closes and the device proves its stop. Each scenario stages one unit
//! command on a serving volume over the simulated device, lets the device accept it, and then collects every result
//! `take_unit` gives over a fixed number of controller rounds, so a command that never reports ends the wait as an
//! empty list and not as a hang. Each scenario returns what it saw as a value and drops its fixtures before the
//! test asserts. The expected slot and unit are the ones the scenario
//! staged.

use super::super::MetadataOutcome;
use super::super::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint};
use super::super::device::sim::{Fault, QuiesceMode};
use super::super::device::{DeviceStatus, Operation, QuiesceProgress};
use super::super::recovery::checkpoint::UNIT_LEN;
use super::super::volume_fixture::{Device, step};
use super::bootstrap_tests::{arena_maintaining, submitted};
use super::checkpoint::{UnitDone, UnitRefused};
use super::journal_tests::{poll, prefixed_storage_with, published};
use super::placement_tests::test_layout;
use crate::failover::planned::Writes;

/// Controller rounds a scenario waits for a unit command's result: one disk tick and one volume poll each.
const ROUNDS: usize = 64;
/// The slot the stage reserves and the unit each scenario's first command names.
const SLOT: u32 = 0;
const UNIT: u32 = 0;
/// The unit the scenario writes after the first command ended.
const NEXT_UNIT: u32 = 1;

/// The possibly-named set and a stage of five units that reserves [`SLOT`].
fn reserved(
    (shard, session): (crate::net::ownership::Shard, u64),
) -> (PossiblyNamed, StagedCheckpoint) {
    let mut possible = PossiblyNamed::new((shard, session), test_layout(), None);
    let stage = StagedCheckpoint::reserved_at(
        &mut possible,
        Checkpoint {
            shard,
            session,
            capture: 2,
        },
        SLOT,
        vec![Box::new([0x5A; UNIT_LEN]); 5],
    );
    (possible, stage)
}

/// Every result `take_unit` gives over [`ROUNDS`] controller rounds, in order.
fn results(dev: &mut Device<'_, '_>) -> Vec<UnitDone> {
    let mut ended = Vec::new();
    for _ in 0..ROUNDS {
        step(&mut dev.volume, &dev.control, &mut Vec::with_capacity(16));
        ended.extend(dev.volume.take_unit());
    }
    ended
}

/// What one unit command and the unit write after it showed.
#[derive(Debug)]
struct Seen {
    /// Every result of the first command, over the whole wait.
    ended: Vec<UnitDone>,
    /// Commands of the first command's kind the device accepted from its staging to the end of the wait.
    submissions: usize,
    /// The metadata outcome after the wait.
    outcome: MetadataOutcome,
    /// Whether the next unit's write staged.
    next_staged: Result<(), UnitRefused>,
    /// Every result of the next unit's write.
    next: Vec<UnitDone>,
    writes: [Writes; 3],
}

/// Stages a write of unit [`UNIT`], or its read-back with `read`, lets the device accept it, ends it with a failed
/// status when `fail`, and then stages a write of [`NEXT_UNIT`]. An `Err` names a premise that did not form.
fn unit_command(read: bool, fail: bool) -> Result<Seen, String> {
    let storage = prefixed_storage_with(|volume| volume.metadata_commands = 2);
    let buffers = arena_maintaining(2, 4096);
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    let (possible, mut stage) = reserved(dev.pair());
    let operation = if read {
        Operation::Read
    } else {
        Operation::Write
    };
    let before = submitted(&dev.control, operation).len();
    let staged = if read {
        dev.volume.stage_unit_read(&possible, (SLOT, UNIT))
    } else {
        dev.volume.stage_unit_write(&possible, &mut stage, UNIT)
    };
    staged.map_err(|refusal| format!("premise: the unit command stages: {refusal:?}"))?;
    let staged = dev.volume.tenure_writes();
    poll(&mut dev);
    let at_the_device = dev.volume.tenure_writes();
    let accepted = submitted(&dev.control, operation);
    if accepted.len() != before + 1 {
        return Err(format!(
            "premise: the device accepts the unit command once: {} of the kind before, {} after",
            before,
            accepted.len()
        ));
    }
    if fail {
        let (token, _) = accepted[before];
        dev.control
            .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
    }
    let ended = results(&mut dev);
    let writes = [staged, at_the_device, dev.volume.tenure_writes()];
    let submissions = submitted(&dev.control, operation).len() - before;
    let outcome = dev.volume.metadata_outcome();
    let next_staged = dev
        .volume
        .stage_unit_write(&possible, &mut stage, NEXT_UNIT);
    let next = results(&mut dev);
    Ok(Seen {
        ended,
        submissions,
        outcome,
        next_staged,
        next,
        writes,
    })
}

/// Judges a command the device failed: one `Failed` result naming the staged slot and unit, one submission, the
/// metadata open, and the next unit written.
fn judge_failed(seen: &Seen, kind: &str) {
    assert_eq!(
        seen.ended,
        [UnitDone::Failed {
            slot: SLOT,
            unit: UNIT,
            count: 1
        }],
        "a {kind} the device ended with a failed status yields UnitDone::Failed exactly once"
    );
    assert_eq!(
        seen.submissions, 1,
        "a failed {kind} runs once and is not submitted again"
    );
    assert_eq!(
        seen.outcome,
        MetadataOutcome::Open,
        "a failed {kind} leaves the metadata open"
    );
    assert_eq!(
        seen.next_staged,
        Ok(()),
        "after a failed {kind} the next unit stages"
    );
    assert_eq!(
        seen.next,
        [UnitDone::Written {
            slot: SLOT,
            unit: NEXT_UNIT,
            count: 1
        }],
        "after a failed {kind} the next unit ends Written"
    );
}

#[test]
fn a_unit_write_the_device_fails_ends_once_as_failed_and_leaves_the_metadata_open() {
    let seen = unit_command(false, true);
    let seen = seen.unwrap_or_else(|premise| panic!("{premise}"));
    judge_failed(&seen, "unit write");
}

#[test]
fn a_unit_read_back_the_device_fails_ends_once_as_failed_and_leaves_the_metadata_open() {
    let seen = unit_command(true, true);
    let seen = seen.unwrap_or_else(|premise| panic!("{premise}"));
    judge_failed(&seen, "unit read-back");
}

/// The sibling: the same steps without the fault. Each command ends once with its own success, and nothing ends
/// `Failed`.
#[test]
fn the_same_unit_commands_without_the_fault_end_once_as_written_and_read() {
    for (read, done) in [
        (
            false,
            UnitDone::Written {
                slot: SLOT,
                unit: UNIT,
                count: 1,
            },
        ),
        (
            true,
            UnitDone::Read {
                slot: SLOT,
                unit: UNIT,
                count: 1,
            },
        ),
    ] {
        let seen = unit_command(read, false);
        let seen = seen.unwrap_or_else(|premise| panic!("{premise}"));
        assert_eq!(
            seen.ended,
            [done],
            "sibling, read-back {read}: an unfaulted unit command ends once with its success"
        );
        assert_eq!(seen.submissions, 1, "sibling, read-back {read}");
        assert_eq!(
            seen.outcome,
            MetadataOutcome::Open,
            "sibling, read-back {read}"
        );
        assert_eq!(seen.next_staged, Ok(()), "sibling, read-back {read}");
        assert_eq!(
            seen.next,
            [UnitDone::Written {
                slot: SLOT,
                unit: NEXT_UNIT,
                count: 1
            }],
            "sibling, read-back {read}"
        );
    }
}

/// What a unit write showed before and through the volume's close.
#[derive(Debug)]
struct Closed {
    /// Every result before the close began, over the whole wait.
    before: Vec<UnitDone>,
    /// Every result from the first close call to the last.
    through: Vec<UnitDone>,
    /// The last close call's progress, and whether it was `Quiesced`.
    progress: String,
    quiesced: bool,
}

/// Stages a write of unit [`UNIT`], lets the device accept it, drops its completion when `outstanding`, waits, and
/// then closes the volume over a device that proves its stop by a reset. An `Err` names a premise that did not
/// form.
fn closed_volume(outstanding: bool) -> Result<Closed, String> {
    let storage = prefixed_storage_with(|volume| volume.metadata_commands = 2);
    let buffers = arena_maintaining(2, 4096);
    let mut dev = Device::laid_out(&storage, &buffers, test_layout());
    published(&storage, &mut dev, 1..=3);
    let (possible, mut stage) = reserved(dev.pair());
    let before = submitted(&dev.control, Operation::Write).len();
    dev.volume
        .stage_unit_write(&possible, &mut stage, UNIT)
        .map_err(|refusal| format!("premise: the unit write stages: {refusal:?}"))?;
    poll(&mut dev);
    let accepted = submitted(&dev.control, Operation::Write);
    if accepted.len() != before + 1 {
        return Err(format!(
            "premise: the device accepts the unit write once: {} writes before, {} after",
            before,
            accepted.len()
        ));
    }
    if outstanding {
        let (token, _) = accepted[before];
        dev.control.fault(token, Fault::DropCompletion);
    }
    let before = results(&mut dev);
    dev.control.set_quiesce(QuiesceMode::Reset);
    let mut through = Vec::new();
    let mut progress = dev.volume.close();
    for _ in 0..4 {
        poll(&mut dev);
        through.extend(dev.volume.take_unit());
        progress = dev.volume.close();
    }
    through.extend(dev.volume.take_unit());
    Ok(Closed {
        before,
        through,
        quiesced: matches!(progress, QuiesceProgress::Quiesced(_)),
        progress: format!("{progress:?}"),
    })
}

#[test]
fn a_unit_write_outstanding_at_the_volumes_close_ends_once_as_failed() {
    let closed = closed_volume(true);
    let closed = closed.unwrap_or_else(|premise| panic!("{premise}"));
    assert!(
        closed.before.is_empty(),
        "premise: a unit write whose completion the device dropped has no result before the close: {:?}",
        closed.before
    );
    assert!(
        closed.quiesced,
        "premise: the close ends with the device's stop proven: {}",
        closed.progress
    );
    assert_eq!(
        closed.through,
        [UnitDone::Failed {
            slot: SLOT,
            unit: UNIT,
            count: 1
        }],
        "a unit write outstanding at the volume's close yields UnitDone::Failed exactly once"
    );
}

/// The sibling: the same steps with the completion delivered. The write ends `Written` before the close, and the
/// close yields no further result.
#[test]
fn a_unit_write_that_ended_before_the_close_yields_nothing_at_the_close() {
    let closed = closed_volume(false);
    let closed = closed.unwrap_or_else(|premise| panic!("{premise}"));
    assert_eq!(
        closed.before,
        [UnitDone::Written {
            slot: SLOT,
            unit: UNIT,
            count: 1
        }],
        "sibling: an unfaulted unit write ends once as Written before the close"
    );
    assert!(closed.quiesced, "sibling: {}", closed.progress);
    assert!(
        closed.through.is_empty(),
        "sibling: a unit write that already ended yields nothing at the close: {:?}",
        closed.through
    );
}

#[test]
fn a_unit_write_reads_open_from_its_staging_and_a_failed_one_leaves_the_tenure_strayed() {
    use Writes::{Ended, Open, Strayed};
    let rows = [
        ((false, false), [Open, Open, Ended]),
        ((false, true), [Open, Open, Strayed]),
        ((true, false), [Ended; 3]),
        ((true, true), [Ended; 3]),
    ];
    for ((read, fail), writes) in rows {
        let seen = unit_command(read, fail).unwrap_or_else(|premise| panic!("{premise}"));
        assert_eq!(seen.writes, writes, "read {read}, failed {fail}");
    }
}

//! With a four-unit maintenance buffer, the capture pass writes the three-unit stage in one run and reads it back
//! in one run. The pass restages the run after a write failure and rewrites only the mismatched unit after a
//! read-back mismatch.

use std::cell::{Cell, RefCell};

use super::super::capture::{Pass, Unit};
use super::{capture_duties_under, policy_run, unit_zero_of};
use crate::failover::records::{NamedCheckpoint, UNIT_ENTRIES};
use crate::host::Exit;
use crate::host::duties::read_fault_tests::span::with_reads;
use crate::host::recover_tests::own_holds;
use crate::host::serve::loop_tests::staged_over_on;
use crate::host::serve::tests::warm_volume_certified;
use crate::storage::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint, UNIT_LEN};
use crate::storage::device::sim::{Captured, Fault};
use crate::storage::device::{BlockWrite, DeviceStatus, Operation};
use crate::storage::store_tests::shard;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{layout, storage, storage_shared};
use crate::storage::{CaptureEntry, Crc32c, EngineBudget, ExtentLocator, HostShare, Storage};

/// Unit 0 and two data units fill one slot in the fixture's layout.
const UNITS: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Plant {
    Nothing,
    /// The device fails the first write of the slot.
    FailedWrite,
    /// The device fails the first read-back of the slot.
    FailedRead,
    /// On the first read-back, the second half of data unit 1 differs from the staged bytes.
    TornOnce,
    /// On every read-back, the second half of data unit 1 differs from the staged bytes.
    TornAlways,
}

#[derive(Debug, PartialEq, Eq)]
struct Ran {
    commands: Vec<(Operation, u32, u32)>,
    proved: bool,
    abandoned: u64,
    whole: bool,
}

fn reserved_run(named: NamedCheckpoint, session: u64) -> (PossiblyNamed, StagedCheckpoint) {
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: named.capture,
    };
    let member = |at: u64| {
        let mut key = [0x52_u8; 32];
        key[..8].copy_from_slice(&at.to_le_bytes());
        CaptureEntry {
            key,
            allocation: at + 1,
            session,
            extents: vec![ExtentLocator::new(at, 1).unwrap().bits()],
            ..CaptureEntry::default()
        }
    };
    let members: Vec<CaptureEntry> = (0..=UNIT_ENTRIES).map(member).collect();
    let mut scratch = PossiblyNamed::new((shard(), session), layout(), None);
    let mut encoded = StagedCheckpoint::new(
        (Crc32c::detect(), BlockWrite::Atomic),
        &mut scratch,
        (checkpoint, &members),
        &EngineBudget::unlimited(),
    )
    .expect("one row more than a unit holds encodes");
    let units = encoded.take_units();
    assert_eq!(units.len(), UNITS as usize, "unit 0 and two data units");
    let mut set = PossiblyNamed::new((shard(), session), layout(), None);
    let staged = StagedCheckpoint::reserved_at(&mut set, checkpoint, named.slot, units);
    (set, staged)
}

fn pass_under(plant: Plant) -> Ran {
    pass_over(|| storage(1), plant).0
}

fn pass_over(make: fn() -> Storage<TestPlatform>, plant: Plant) -> (Ran, Vec<u64>, u64) {
    with_reads(4, || {
        staged_over_on(warm_volume_certified(0), own_holds(), make, |mut stage| {
            let mut duties = capture_duties_under(&stage, policy_run(4));
            duties.step_at = u64::MAX;
            let slot_start = Cell::new(None::<u64>);
            let commands = RefCell::new(Vec::new());
            let planted = Cell::new(false);
            let mut bytes = Vec::new();
            let mut ended = None;
            let round = Cell::new(0_u64);
            let (mut staged_at, mut staging) = (Vec::new(), false);
            let accepted_at = RefCell::new(Vec::new());
            let mut saturated = 0;
            let (served, _) = stage.serve_until(
                |rounds, turn, _| {
                    round.set(turn);
                    let Some(start) = slot_start.get() else {
                        rounds.control.clear_capture();
                        return;
                    };
                    let slot = start..start + u64::from(UNITS) * UNIT_LEN as u64;
                    for event in &rounds.control.capture().events {
                        let Captured::Submitted {
                            token,
                            operation,
                            device,
                            ..
                        } = *event
                        else {
                            continue;
                        };
                        if !slot.contains(&device.start()) {
                            continue;
                        }
                        let unit = ((device.start() - start) / UNIT_LEN as u64) as u32;
                        let units = device.byte_len() / UNIT_LEN as u32;
                        commands.borrow_mut().push((operation, unit, units));
                        accepted_at.borrow_mut().push(turn);
                        let half = start as usize + UNIT_LEN + UNIT_LEN / 2;
                        match (plant, operation) {
                            (Plant::FailedWrite, Operation::Write)
                            | (Plant::FailedRead, Operation::Read)
                                if !planted.get() =>
                            {
                                let failed = Fault::Status(DeviceStatus::Kernel(-5));
                                rounds.control.fault(token, failed);
                                planted.set(true);
                            }
                            (Plant::TornOnce, Operation::Read) if !planted.get() => {
                                rounds.control.write_device(half, &[0xA5; UNIT_LEN / 2]);
                                planted.set(true);
                            }
                            (Plant::TornAlways, Operation::Read) => {
                                rounds.control.write_device(half, &[0xA5; UNIT_LEN / 2]);
                            }
                            _ => {}
                        }
                    }
                    rounds.control.clear_capture();
                },
                |owner, now| {
                    let exit = duties.turn(owner, now);
                    let capture = duties.capture.as_mut().unwrap();
                    if slot_start.get().is_some() {
                        saturated = owner.recovery_report().io_saturated_windows;
                        let staged = matches!(
                            capture.pass,
                            Pass::Writing {
                                unit: Unit::Written(_) | Unit::Rewritten(..) | Unit::Reading(..),
                                ..
                            }
                        );
                        if staged && !staging {
                            staged_at.push(round.get());
                        }
                        staging = staged;
                        return match &capture.pass {
                            Pass::Writing { .. } => exit,
                            Pass::Proving { staged, .. } => {
                                ended = Some((staged.verified(), capture.abandoned));
                                Some(Exit::Stopped)
                            }
                            _ => {
                                ended = Some((false, capture.abandoned));
                                Some(Exit::Stopped)
                            }
                        };
                    }
                    let counter = match capture.pass {
                        Pass::Writing {
                            counter,
                            unit: Unit::Write(0),
                            retries: 0,
                            ..
                        } => counter,
                        _ => return exit,
                    };
                    let Pass::Writing { staged, .. } =
                        std::mem::replace(&mut capture.pass, Pass::Finishing { counter })
                    else {
                        unreachable!("the pass writes unit 0")
                    };
                    let named = staged.named();
                    let (set, staged) = reserved_run(named, owner.tenure().get());
                    bytes = (staged.units().iter())
                        .flat_map(|unit| unit.iter().copied())
                        .collect();
                    duties.returned(set);
                    assert!(
                        duties.here().admits(&staged),
                        "premise: the set reserved it"
                    );
                    assert_eq!(owner.checkpoint_run(), 4, "premise: a run of four units");
                    duties.capture.as_mut().unwrap().pass = Pass::Writing {
                        counter,
                        staged,
                        unit: Unit::Write(0),
                        retries: 0,
                    };
                    slot_start.set(Some(unit_zero_of(named.slot).start()));
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped);
            let (proved, abandoned) = ended.expect("the pass left its unit commands");
            let start = slot_start
                .get()
                .expect("the pass reached its first unit write") as usize;
            let whole = stage.media.borrow()[start..start + bytes.len()] == bytes[..];
            let ran = Ran {
                commands: commands.into_inner(),
                proved,
                abandoned,
                whole,
            };
            let accepted_at = accepted_at.into_inner();
            let waits =
                (staged_at.iter().zip(&accepted_at)).map(|(staged, accepted)| accepted - staged);
            (ran, waits.collect(), saturated)
        })
    })
}

const WRITE: Operation = Operation::Write;
const READ: Operation = Operation::Read;

#[test]
fn a_pass_writes_its_stage_as_one_run_and_reads_it_back_as_one_run() {
    let ran = pass_under(Plant::Nothing);
    let commands = vec![(WRITE, 0, UNITS), (READ, 0, UNITS)];
    let expected = Ran {
        commands,
        proved: true,
        abandoned: 0,
        whole: true,
    };
    assert_eq!(ran, expected);
}

#[test]
fn a_failed_write_of_a_run_is_staged_again_whole() {
    let ran = pass_under(Plant::FailedWrite);
    let commands = vec![(WRITE, 0, UNITS), (WRITE, 0, UNITS), (READ, 0, UNITS)];
    let expected = Ran {
        commands,
        proved: true,
        abandoned: 0,
        whole: true,
    };
    assert_eq!(ran, expected);
}

#[test]
fn a_failed_read_back_of_a_run_is_staged_again_whole_with_no_second_write() {
    let ran = pass_under(Plant::FailedRead);
    let commands = vec![(WRITE, 0, UNITS), (READ, 0, UNITS), (READ, 0, UNITS)];
    let expected = Ran {
        commands,
        proved: true,
        abandoned: 0,
        whole: true,
    };
    assert_eq!(ran, expected);
}

#[test]
fn a_unit_that_reads_back_unequal_is_written_again_alone_and_read_back_to_the_run_s_end() {
    let ran = pass_under(Plant::TornOnce);
    let commands = vec![
        (WRITE, 0, UNITS),
        (READ, 0, UNITS),
        (WRITE, 1, 1),
        (READ, 1, UNITS - 1),
    ];
    let expected = Ran {
        commands,
        proved: true,
        abandoned: 0,
        whole: true,
    };
    assert_eq!(ran, expected);
}

#[test]
fn a_unit_that_reads_back_unequal_four_times_in_a_row_ends_the_pass_abandoned() {
    let ran = pass_under(Plant::TornAlways);
    let repair = [(WRITE, 1, 1), (READ, 1, UNITS - 1)];
    let mut commands = vec![(WRITE, 0, UNITS), (READ, 0, UNITS)];
    for _ in 0..3 {
        commands.extend(repair);
    }
    let expected = Ran {
        commands,
        proved: false,
        abandoned: 1,
        whole: false,
    };
    assert_eq!(ran, expected);
}

fn short_share() -> Storage<TestPlatform> {
    let io = HostShare {
        bytes: 32_768,
        interval: 4_000,
        owners: 1,
    };
    storage_shared(1, io)
}

#[test]
fn a_unit_command_that_waits_for_the_recovery_io_share_waits_outside_the_journal_cell() {
    let (ran, waits, saturated) = pass_over(short_share, Plant::Nothing);
    let commands = vec![(WRITE, 0, UNITS), (READ, 0, UNITS)];
    let expected = Ran {
        commands,
        proved: true,
        abandoned: 0,
        whole: true,
    };
    assert_eq!(ran, expected);
    assert!(
        saturated > 0,
        "premise: the share refused the read-back's bytes behind the write's"
    );
    assert_eq!(
        waits,
        [2, 2],
        "the device accepts each command at the poll behind its staging"
    );
}

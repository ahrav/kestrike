//! With a four-unit maintenance buffer, the capture pass writes the three-unit stage in one run and reads it back
//! in one run. The pass restages the run after a write failure and rewrites only the mismatched unit after a
//! read-back mismatch.

use std::cell::{Cell, RefCell};

use super::super::capture::{Behind, Pass, Unit, nanos};
use super::{capture_duties_under, policy_run, unit_zero_of};
use crate::failover::records::{NamedCheckpoint, UNIT_ENTRIES};
use crate::host::Exit;
use crate::host::duties::read_fault_tests::span::with_pool;
use crate::host::recover_tests::own_holds;
use crate::host::serve::loop_tests::staged_over_on;
use crate::host::serve::tests::warm_volume_certified;
use crate::storage::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint, UNIT_LEN};
use crate::storage::device::sim::{Captured, Fault};
use crate::storage::device::{BlockWrite, DeviceStatus, Operation};
use crate::storage::store_tests::shard;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{layout, storage, storage_shared};
use crate::storage::{
    CaptureConfig, CaptureEntry, CapturePolicy, Crc32c, EngineBudget, ExtentLocator, HostShare,
    Storage,
};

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
    /// The device fails the first write of data unit 1.
    FailedBehind,
    /// Unit 0 reads back unequal once, and the write of unit 1 stays out until the second read-back of unit 0.
    TornAhead,
    /// Unit 0 reads back unequal once, and its second write stays out behind the end of the write of unit 1.
    TornCrossed,
}

/// The pass writes one unit a command under a policy whose fast interval is a tenth of its paced one, pressed or
/// paced.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Graded {
    Paced,
    Pressed,
}

#[derive(Debug, PartialEq, Eq)]
struct Ran {
    commands: Vec<(Operation, u32, u32)>,
    proved: bool,
    abandoned: u64,
    whole: bool,
}

fn graded() -> CapturePolicy {
    let config = CaptureConfig {
        n_max: 1 << 12,
        slot_bound: 1 << 12,
        byte_trigger: u64::MAX,
        time_ceiling_ns: 1_000_000,
        paced_unit_ns: 100_000,
        fast_unit_ns: 10_000,
        decision_ns: 1,
        max_removals_per_second: 1,
        q_cap: 1 << 12,
        extent_words: 1 << 12,
    };
    CapturePolicy::new(config, 0, &mut EngineBudget::unlimited()).unwrap()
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
    pass_over(|| storage(1), None, plant).0
}

/// Runs one pass of a stage of [`UNITS`] units, as one run or, with `graded`, a unit a command. Returns what ran, the
/// polls from each staging to its acceptance, the saturated windows of the share, and the most unit commands that the
/// device held at a round's start.
fn pass_over(
    make: fn() -> Storage<TestPlatform>,
    graded_by: Option<Graded>,
    plant: Plant,
) -> (Ran, Vec<u64>, u64, usize) {
    with_pool((graded_by.map_or(1, |_| 3), 4), || {
        staged_over_on(warm_volume_certified(0), own_holds(), make, |mut stage| {
            let policy = graded_by.map_or_else(|| policy_run(4), |_| graded());
            let mut duties = capture_duties_under(&stage, policy);
            duties.step_at = u64::MAX;
            let slot_start = Cell::new(None::<u64>);
            let commands = RefCell::new(Vec::new());
            let planted = Cell::new(false);
            let (held, tokens) = (Cell::new(None), RefCell::new(Vec::new()));
            let most_out = Cell::new(0);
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
                        tokens.borrow_mut().push(token);
                        let nth = |at: usize| commands.borrow().len() == at;
                        accepted_at.borrow_mut().push(turn);
                        let half = start as usize + UNIT_LEN + UNIT_LEN / 2;
                        match (plant, operation) {
                            (Plant::FailedBehind, Operation::Write)
                                if unit == 1 && !planted.get() =>
                            {
                                let failed = Fault::Status(DeviceStatus::Kernel(-5));
                                rounds.control.fault(token, failed);
                                planted.set(true);
                            }
                            (Plant::TornAhead | Plant::TornCrossed, Operation::Read) if nth(2) => {
                                let half = start as usize + UNIT_LEN / 2;
                                rounds.control.write_device(half, &[0xA5; UNIT_LEN / 2]);
                            }
                            (Plant::TornAhead, Operation::Write) if nth(3) => {
                                rounds.control.hold(token);
                                held.set(Some((token, u64::MAX)));
                            }
                            (Plant::TornAhead, Operation::Read) if nth(5) => {
                                held.set(held.get().map(|(token, _)| (token, turn + 3)));
                            }
                            (Plant::TornCrossed, Operation::Write) if nth(3) => {
                                rounds.control.hold(token);
                                held.set(Some((token, u64::MAX)));
                            }
                            (Plant::TornCrossed, Operation::Write) if nth(4) => {
                                if let Some((behind, _)) = held.get() {
                                    rounds.control.release(behind);
                                }
                                rounds.control.hold(token);
                                held.set(Some((token, turn + 5)));
                            }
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
                    if let Some((token, _)) = held.get().filter(|(_, until)| turn >= *until) {
                        rounds.control.release(token);
                        held.set(None);
                    }
                    let out = rounds.control.held();
                    let out = out
                        .iter()
                        .filter(|out| tokens.borrow().contains(&out.token));
                    most_out.set(most_out.get().max(out.count()));
                    rounds.control.clear_capture();
                },
                |owner, now| {
                    if graded_by == Some(Graded::Pressed) {
                        duties.capture.as_mut().unwrap().policy.press(nanos(now));
                    }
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
                    assert_eq!(owner.pass_run(), 4, "premise: a run of four units");
                    duties.capture.as_mut().unwrap().pass = Pass::Writing {
                        counter,
                        staged,
                        unit: Unit::Write(0),
                        retries: 0,
                        behind: Behind::None,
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
            let waits = (staged_at.iter().zip(&accepted_at))
                .filter(|_| graded_by.is_none())
                .map(|(staged, accepted)| accepted - staged);
            (ran, waits.collect(), saturated, most_out.get())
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

/// A pass of three runs of one unit each: what it sent, in the order of the device's acceptance, and the most of it
/// that the device held at once.
fn graded_pass(by: Graded, plant: Plant) -> (Vec<(Operation, u32)>, usize) {
    let (ran, _, _, most_out) = pass_over(|| storage(1), Some(by), plant);
    assert!(
        ran.proved && ran.whole && ran.abandoned == 0,
        "every unit of the stage reads back equal and stands on the device: {ran:?}"
    );
    let commands = ran.commands.iter();
    let commands = commands.map(|&(operation, unit, units)| {
        assert_eq!(units, 1, "premise: a unit a command");
        (operation, unit)
    });
    (commands.collect(), most_out)
}

#[test]
fn a_pressed_pass_writes_each_run_beside_the_read_back_of_the_run_ahead_and_a_paced_pass_sends_one_command_at_a_time()
 {
    let commands = [
        (WRITE, 0),
        (READ, 0),
        (WRITE, 1),
        (READ, 1),
        (WRITE, 2),
        (READ, 2),
    ];
    assert_eq!(
        graded_pass(Graded::Pressed, Plant::Nothing),
        (commands.to_vec(), 2)
    );
    assert_eq!(
        graded_pass(Graded::Paced, Plant::Nothing),
        (commands.to_vec(), 1)
    );
}

#[test]
fn a_failed_command_of_a_pressed_pass_goes_again_and_the_command_beside_it_goes_once() {
    let behind = [
        (WRITE, 0),
        (READ, 0),
        (WRITE, 1),
        (WRITE, 1),
        (READ, 1),
        (WRITE, 2),
        (READ, 2),
    ];
    assert_eq!(
        graded_pass(Graded::Pressed, Plant::FailedBehind),
        (behind.to_vec(), 2),
        "the write behind fails, and the pass writes its run again once the run ahead has read back"
    );
    let ahead = [
        (WRITE, 0),
        (READ, 0),
        (WRITE, 1),
        (READ, 0),
        (READ, 1),
        (WRITE, 2),
        (READ, 2),
    ];
    assert_eq!(
        graded_pass(Graded::Pressed, Plant::FailedRead),
        (ahead.to_vec(), 2),
        "the read-back fails, and the write beside it stands for its own read-back"
    );
}

#[test]
fn a_unit_that_reads_back_unequal_is_repaired_ahead_of_the_read_back_of_the_run_whose_write_is_out()
{
    let commands = [
        (WRITE, 0),
        (READ, 0),
        (WRITE, 1),
        (WRITE, 0),
        (READ, 0),
        (READ, 1),
        (WRITE, 2),
        (READ, 2),
    ];
    for plant in [Plant::TornAhead, Plant::TornCrossed] {
        assert_eq!(
            graded_pass(Graded::Pressed, plant),
            (commands.to_vec(), 2),
            "each write is taken by its own unit's result, whichever of the two ends first"
        );
    }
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
    let (ran, waits, saturated, _) = pass_over(short_share, None, Plant::Nothing);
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

/// What the device accepted of the passes around one that gives up: the unit commands of a slot, each with its round.
#[derive(Debug, Default)]
struct Given {
    accepted: Vec<(u64, Operation, u64)>,
    gave_up: Option<u64>,
    released: Option<u64>,
    ended: Option<u64>,
}

/// A pressed pass reads unit 0 back unequal four times while the write of unit 1 stays out. A build that ends the
/// pass there starts the next one, whose units go out beside a write of the ended stage.
#[test]
fn a_pressed_pass_that_gives_up_ends_behind_its_write_that_is_out_and_the_next_pass_writes_behind_that_end()
 {
    const HELD: u64 = 2_000;
    let given = with_pool((3, 4), || {
        staged_over_on(
            warm_volume_certified(0),
            own_holds(),
            || storage(1),
            |mut stage| {
                let mut duties = capture_duties_under(&stage, graded());
                duties.step_at = u64::MAX;
                let first = unit_zero_of(0).start();
                let slots = first
                    ..first
                        + u64::from(layout().slots)
                            * u64::from(layout().slot_units)
                            * UNIT_LEN as u64;
                let start = Cell::new(None::<u64>);
                let given = RefCell::new(Given::default());
                let held = Cell::new(None);
                let round = Cell::new(0_u64);
                let (served, _) = stage.serve_until(
                    |rounds, turn, _| {
                        round.set(turn);
                        let mut given = given.borrow_mut();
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
                            let Some(start) =
                                start.get().filter(|_| slots.contains(&device.start()))
                            else {
                                continue;
                            };
                            given.accepted.push((turn, operation, device.start()));
                            let unit = device.start().wrapping_sub(start) / UNIT_LEN as u64;
                            if operation == Operation::Read && unit == 0 && given.gave_up.is_none()
                            {
                                let half = start as usize + UNIT_LEN / 2;
                                rounds.control.write_device(half, &[0xA5; UNIT_LEN / 2]);
                            }
                            if operation == Operation::Write && unit == 1 && held.get().is_none() {
                                rounds.control.hold(token);
                                held.set(Some(token));
                            }
                        }
                        if given.released.is_none()
                            && given.gave_up.is_some_and(|at| turn >= at + HELD)
                            && let Some(token) = held.get()
                        {
                            rounds.control.release(token);
                            given.released = Some(turn);
                        }
                        rounds.control.clear_capture();
                    },
                    |owner, now| {
                        duties.capture.as_mut().unwrap().policy.press(nanos(now));
                        let exit = duties.turn(owner, now);
                        let mut given = given.borrow_mut();
                        let capture = duties.capture.as_mut().unwrap();
                        if start.get().is_some() {
                            let up = matches!(
                                capture.pass,
                                Pass::Writing {
                                    unit: Unit::Ended,
                                    ..
                                }
                            );
                            if up || capture.abandoned > 0 {
                                given.gave_up.get_or_insert(round.get());
                            }
                            if capture.abandoned > 0 {
                                given.ended.get_or_insert(round.get());
                            }
                            let next =
                                given.ended.is_some() && capture.abandoned + capture.published > 1;
                            return exit.or(next.then_some(Exit::Stopped));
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
                        duties.returned(set);
                        duties.capture.as_mut().unwrap().pass = Pass::Writing {
                            counter,
                            staged,
                            unit: Unit::Write(0),
                            retries: 0,
                            behind: Behind::None,
                        };
                        start.set(Some(unit_zero_of(named.slot).start()));
                        exit
                    },
                );
                assert_eq!(served.exit, Exit::Stopped);
                given.into_inner()
            },
        )
    });
    let [gave_up, released, ended] = [given.gave_up, given.released, given.ended].map(|at| {
        at.unwrap_or_else(|| panic!("premise: the pass gives up and the write ends: {given:?}"))
    });
    let behind: Vec<_> = given
        .accepted
        .iter()
        .filter(|(at, ..)| *at > gave_up)
        .collect();
    assert!(
        gave_up + HELD <= released && released <= ended,
        "the pass stands until its last write has ended: {given:?}"
    );
    assert!(
        !behind.is_empty() && behind.iter().all(|(at, ..)| *at > ended),
        "the next pass sends its units, each behind the end of the ended stage's write: {given:?}"
    );
}

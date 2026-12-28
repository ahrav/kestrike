use super::*;
use crate::failover::records::{FIRST_SLOT_UNIT, Reach};
use crate::host::duties::Set;
use crate::storage::IO_UNIT;
use crate::storage::device::sim::{Captured, Fault};
use crate::storage::device::{DeviceStatus, Operation};

#[derive(Debug, Default)]
struct Passes {
    staged: Vec<(u32, u32)>,
    published: u64,
    abandoned: u64,
    refused: u64,
    roll_due: bool,
    /// Turns of the duties, and writes of the metadata area's slot units and delta region that were submitted, while
    /// the device held a unit write's completion.
    held: (u32, u32),
    /// The last sampled value of `log.turning()`.
    turning: Option<u64>,
}

/// `Unit` selects the write fault or delay for the designated pass.
#[derive(Clone, Copy)]
enum Unit {
    /// The device returns `DeviceStatus::Kernel(-5)` for slot-unit writes while the selected pass is faulting.
    Failed,
    /// The device holds the completion of one slot-unit write of the selected pass through this many turns of the
    /// duties.
    Held(u32),
    /// The device returns `DeviceStatus::Kernel(-5)` for the first delta-block write submitted after `passes`
    /// appends a record during the selected pass.
    Block,
}

fn slot_unit(start: u64) -> bool {
    let unit = start / IO_UNIT as u64;
    (FIRST_SLOT_UNIT..layout().units - region()).contains(&unit)
}

fn metadata_unit(start: u64) -> bool {
    (FIRST_SLOT_UNIT..layout().units).contains(&(start / IO_UNIT as u64))
}

fn passes(reach: Reach, failing: Option<(u32, Unit)>, ended: impl Fn(&Passes) -> bool) -> Passes {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(NEVER));
        let (mut seen, mut reached) = (Passes::default(), false);
        let (faulting, done) = (Cell::new(false), Cell::new(false));
        let (held, release, behind) = (Cell::new(None), Cell::new(false), Cell::new(0_u32));
        let (appended, failed) = (Cell::new(false), Cell::new(false));
        let storage = stage.storage;
        let mut turns = 0_u32;
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                for event in &rounds.control.capture().events {
                    if let Captured::Submitted {
                        token,
                        operation: Operation::Write,
                        device,
                        ..
                    } = *event
                        && metadata_unit(device.start())
                    {
                        behind.set(behind.get() + u32::from(held.get().is_some()));
                        match failing {
                            Some((_, Unit::Block))
                                if appended.get()
                                    && !slot_unit(device.start())
                                    && !failed.replace(true) =>
                            {
                                let status = Fault::Status(DeviceStatus::Kernel(-5));
                                rounds.control.try_fault(token, status).unwrap();
                            }
                            Some((_, unit)) if faulting.get() && slot_unit(device.start()) => {
                                match unit {
                                    Unit::Failed => {
                                        let status = Fault::Status(DeviceStatus::Kernel(-5));
                                        rounds.control.try_fault(token, status).unwrap();
                                    }
                                    Unit::Held(_) if held.get().is_none() && !release.get() => {
                                        rounds.control.try_hold(token).unwrap();
                                        held.set(Some(token));
                                    }
                                    Unit::Held(_) | Unit::Block => {}
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if release.get()
                    && let Some(token) = held.take()
                {
                    rounds.control.release(token);
                }
                rounds.control.clear_capture();
                if done.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turns += 1;
                let exit = duties.turn(owner, now);
                if !reached && matches!(duties.possible, Set::Here(_)) {
                    let Set::Here(set) = std::mem::replace(&mut duties.possible, Set::Away) else {
                        unreachable!()
                    };
                    duties.possible = Set::Here(set.drained(reach != Reach::Shared));
                    reached = true;
                }
                if let Some(stage) = pass_stage(&duties)
                    && seen.staged.last() != Some(&stage)
                {
                    seen.staged.push(stage);
                }
                let counter = pass_stage(&duties).map(|(counter, _)| counter);
                faulting.set(counter.is_some() && counter == failing.map(|(pass, _)| pass));
                if faulting.get() && matches!(failing, Some((_, Unit::Block))) && !appended.get() {
                    appended.set(matches!(storage.probe_append(now * 1_000), Some(Ok(_))));
                }
                seen.turning = storage.with_suffix(|log| log.turning()).ok().flatten();
                seen.held = (seen.held.0 + u32::from(held.get().is_some()), behind.get());
                if let Some((_, Unit::Held(turns))) = failing {
                    release.set(seen.held.0 >= turns);
                }
                seen.roll_due = duties.roll_due();
                let capture = duties.capture.as_mut().unwrap();
                (seen.published, seen.abandoned) = (capture.published, capture.abandoned);
                seen.refused = capture.refused;
                if reached && duties.open == Open::Opened && matches!(capture.pass, Pass::Idle) {
                    capture.publish_due = true;
                }
                done.set(ended(&seen) || turns > 20_000);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        seen
    })
}

fn slots(seen: &Passes) -> Vec<u32> {
    seen.staged.iter().map(|&(_, slot)| slot).collect()
}

#[test]
fn a_tenure_of_single_reach_stages_a_slot_it_left_and_one_of_shared_reach_stages_each_slot_once() {
    assert_eq!(layout().slots, 3, "premise: the fixture's layout");
    let single = passes(Reach::Instance, None, |seen| seen.published == 8);
    assert_eq!(slots(&single), [1, 0, 1, 0, 1, 0, 1, 0], "{single:?}");
    assert_eq!(
        (single.published, single.refused, single.roll_due),
        (8, 0, false),
        "{single:?}"
    );
    assert!(single.turning.is_some(), "{single:?}");
    let shared = passes(Reach::Shared, None, |seen| seen.roll_due);
    assert_eq!(slots(&shared), [1, 0, 2], "{shared:?}");
    assert_eq!((shared.published, shared.roll_due), (3, true), "{shared:?}");
}

#[test]
fn a_pass_abandoned_behind_a_failed_unit_write_leaves_each_slot_one_stage_for_the_rest_of_the_tenure()
 {
    let seen = passes(Reach::Instance, Some((3, Unit::Failed)), |seen| {
        seen.roll_due
    });
    assert_eq!(
        slots(&seen),
        [1, 0, 1, 2],
        "the third pass takes slot 1 again, and behind its failed write each pass takes a slot that no earlier \
         pass of the tenure staged: {seen:?}"
    );
    assert_eq!(
        (seen.published, seen.abandoned, seen.roll_due),
        (3, 1, true),
        "{seen:?}"
    );
    assert!(seen.refused >= 1, "{seen:?}");
}

#[test]
fn a_delta_block_s_failed_write_leaves_each_slot_one_stage_and_ends_the_log_s_ring_for_the_rest_of_the_tenure()
 {
    let seen = passes(Reach::Instance, Some((3, Unit::Block)), |seen| {
        seen.roll_due
    });
    assert_eq!(
        slots(&seen),
        [1, 0, 1, 2],
        "the third pass takes slot 1 again, and behind the block's failed write each pass takes a slot that no \
         earlier pass of the tenure staged: {seen:?}"
    );
    assert_eq!(
        (seen.turning, seen.roll_due),
        (None, true),
        "the log turns no more and the tenure asks its roll: {seen:?}"
    );
    assert_eq!(seen.published + seen.abandoned, 4, "{seen:?}");
}

#[test]
fn a_tenure_stages_no_slot_and_writes_no_unit_or_block_while_a_unit_write_s_completion_is_out() {
    let held = Some((3, Unit::Held(5_000)));
    let seen = passes(Reach::Instance, held, |seen| seen.published == 3);
    assert_eq!(
        slots(&seen),
        [1, 0, 1],
        "the third pass takes slot 1 again, and no pass stages a slot while its write is out: {seen:?}"
    );
    assert_eq!(
        (seen.published, seen.abandoned, seen.held),
        (3, 0, (5_000, 0)),
        "through 5,000 turns with the completion out the pass holds its stage and the tenure submits no write \
         of a slot unit or a delta block; the pass publishes behind the completion: {seen:?}"
    );
}

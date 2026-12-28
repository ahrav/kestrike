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
}

fn slot_unit(start: u64) -> bool {
    let unit = start / IO_UNIT as u64;
    (FIRST_SLOT_UNIT..layout().units - region()).contains(&unit)
}

fn passes(reach: Reach, failing: Option<u32>, ended: impl Fn(&Passes) -> bool) -> Passes {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(NEVER));
        let (mut seen, mut reached) = (Passes::default(), false);
        let (faulting, done) = (Cell::new(false), Cell::new(false));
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
                        && faulting.get()
                        && slot_unit(device.start())
                    {
                        let status = Fault::Status(DeviceStatus::Kernel(-5));
                        rounds.control.try_fault(token, status).unwrap();
                    }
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
                faulting.set(counter.is_some() && counter == failing);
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
    let shared = passes(Reach::Shared, None, |seen| seen.roll_due);
    assert_eq!(slots(&shared), [1, 0, 2], "{shared:?}");
    assert_eq!((shared.published, shared.roll_due), (3, true), "{shared:?}");
}

#[test]
fn a_pass_abandoned_behind_a_failed_unit_write_leaves_each_slot_one_stage_for_the_rest_of_the_tenure()
 {
    let seen = passes(Reach::Instance, Some(3), |seen| seen.roll_due);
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

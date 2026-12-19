//! These tests check the second capture pass on a warm volume: each unit's write and readback proceed in order, with at most one unit command outstanding at each turn boundary.

use std::cell::Cell;
use std::sync::atomic::Ordering;

use super::capture::{Pass, Unit};
use super::capture_tests::{capture_duties_under, policy_every, published};
use crate::host::Exit;
use crate::host::serve::loop_tests::staged_over;
use crate::host::serve::tests::warm_volume_certified;
use crate::storage::device::Operation;

#[derive(Debug, Default)]
struct Counted {
    walk_turns: u64,
    cut_bytes: usize,
    units: usize,
    states: Vec<Unit>,
    writing_turns: u64,
    writes: usize,
    reads: usize,
    most_out: usize,
    most_staged_a_turn: usize,
    pass_turns: u64,
}

fn second_pass() -> Counted {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(1_000_000));
        let control = stage.rounds.control.clone();
        let mut counted = Counted::default();
        let mut base = None::<(usize, usize)>;
        let mut last = (0, 0);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let passes = published(&duties);
                let pass = &duties.capture.as_ref().unwrap().pass;
                if passes != 1 || matches!(pass, Pass::Idle) {
                    ended.set(passes >= 2);
                    return exit;
                }
                counted.pass_turns += 1;
                let accepted = (
                    control.accepted(Operation::Write),
                    control.accepted(Operation::Read),
                );
                match pass {
                    Pass::Walking { .. } => counted.walk_turns += 1,
                    Pass::Walked { input, .. } => counted.cut_bytes = *input,
                    Pass::Writing { staged, unit, .. } => {
                        let (writes, reads) = *base.get_or_insert_with(|| {
                            assert_eq!(
                                *unit,
                                Unit::Write(0),
                                "the pass enters its writes unstaged"
                            );
                            last = accepted;
                            accepted
                        });
                        counted.units = staged.units().len();
                        counted.writing_turns += 1;
                        if counted.states.last() != Some(unit) {
                            counted.states.push(*unit);
                        }
                        counted.writes = accepted.0 - writes;
                        counted.reads = accepted.1 - reads;
                        let staged_now = accepted.0 + accepted.1 - last.0 - last.1;
                        counted.most_staged_a_turn = counted.most_staged_a_turn.max(staged_now);
                        counted.most_out = counted.most_out.max(control.outstanding());
                        last = accepted;
                    }
                    Pass::Proving { .. } => {
                        if let Some((writes, reads)) = base {
                            counted.writes = accepted.0 - writes;
                            counted.reads = accepted.1 - reads;
                        }
                    }
                    _ => {}
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        counted
    })
}

#[test]
fn a_pass_writes_and_reads_back_each_unit_in_turn_with_one_unit_command_out() {
    let counted = second_pass();
    assert_eq!(counted.units, 2, "unit 0 and one data unit: {counted:?}");
    let in_turn: Vec<Unit> = (0..counted.units as u32)
        .flat_map(|at| {
            [
                Unit::Write(at),
                Unit::Written(at),
                Unit::Read(at),
                Unit::Reading(at),
            ]
        })
        .collect();
    assert_eq!(counted.states, in_turn);
    assert_eq!(
        (counted.writes, counted.reads),
        (counted.units, counted.units),
        "a write and a read-back a unit: {counted:?}"
    );
    assert_eq!(counted.most_staged_a_turn, 1, "{counted:?}");
    assert_eq!(counted.most_out, 1, "{counted:?}");
    assert!(
        counted.walk_turns > 0 && counted.cut_bytes > 0,
        "{counted:?}"
    );
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        println!("CAPTURE pass {counted:?}");
    }
}

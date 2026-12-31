//! The planned handoff tests vary the shard's object count to check the transfer's release, and the follow-up
//! request count to check for planned owner restarts.

use super::handoff_deadline::Armed;
use super::hosts::HANDED;
use super::*;
use crate::failover::rollout::State;
use crate::host::{Exit, Rerun};

/// `rounds` sets the request deadline in rounds; `again` counts follow-up requests.
fn handed_off(objects: u8, rounds: u32, again: u32) -> Report {
    let _case = Armed::deadline(rounds, again);
    let mut config = Config::planned_handoff(1);
    config.shape.objects = objects;
    run(&config).expect("a run inside the limits")
}

fn gate_end(report: &Report) -> (State, Option<String>, usize) {
    let last = report.waves.states.last().expect("the gate's states");
    (last.2, last.3.clone(), report.waves.released.len())
}

fn checkpoint_units(report: &Report) -> Option<u32> {
    let record = report.evidence.histories[HANDED].1.last();
    record.and_then(|record| record.checkpoint.map(|named| named.units))
}

fn restarted_in_place(report: &Report) -> Vec<Tenure> {
    let shard = report.evidence.histories[HANDED].0.get();
    let planned = Exit::Rerun(Rerun::Planned);
    (report.duties.exits.iter())
        .filter(|row| row.0 == shard && row.2 == planned)
        .map(|row| row.1)
        .collect()
}

#[test]
fn control_a_deadline_of_thirty_rounds_moves_a_shard_of_forty_one_objects() {
    let report = handed_off(41, 30, 0);
    assert_eq!(checkpoint_units(&report), Some(2));
    let released = (State::Idle, Some("NoWave".to_owned()), 1);
    assert_eq!(gate_end(&report), released);
}

#[test]
fn a_deadline_of_thirty_rounds_moves_a_shard_of_forty_two_objects() {
    let report = handed_off(42, 30, 0);
    assert_eq!(checkpoint_units(&report), Some(3));
    let released = (State::Idle, Some("NoWave".to_owned()), 1);
    assert_eq!(gate_end(&report), released);
}

#[test]
fn control_a_handoff_tried_twice_below_its_drain_restarts_no_owner() {
    let report = handed_off(8, 20, 0);
    assert_eq!(restarted_in_place(&report), Vec::<Tenure>::new());
}

#[test]
fn a_handoff_sent_again_below_its_drain_restarts_no_owner() {
    let report = handed_off(8, 20, 2);
    assert_eq!(restarted_in_place(&report), Vec::<Tenure>::new());
}

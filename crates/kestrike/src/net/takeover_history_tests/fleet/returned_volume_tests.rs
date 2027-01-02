//! A volume that reads lost, loses its attachments to the loss fence, and then lists healthy, or lost again.
//!
//! The zone double lists s3's volume in state `error` while every command on it stalls, and its bytes stand
//! throughout. No host's process finds a device on it again until the loop has fenced the owner for the host that
//! takes the shard over, since the loss fence has detached every other instance by then.

use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::hosted_unstarted;
use super::*;
use crate::failover::zone_loop::actuate::{Reason, Verdict as Stepped};
use crate::failover::zone_loop::plan::Step;

const AT: usize = hosts::FAULTED;
const LOST_AT: u64 = 40;
/// The rounds behind the loss by which each history has ended: three settle times of the loss stage, two of the
/// fence behind it, a takeover and its load fit in them twice.
const ROUNDS: u64 = 400;

/// The round of the step that sent the loss fence's detaches.
fn detached_at(fleet: &Fleet<'_>) -> Option<u64> {
    let shard = fleet.cells[AT].placement.shard;
    let mut steps = fleet.recon.outcomes.iter();
    let sent = steps.find(|row| {
        let replaces = matches!(row.step, Step::Replace { shard: of, .. } if of == shard);
        replaces && row.verdict == Stepped::Wait(Reason::Settling)
    });
    sent.map(|row| row.round)
}

fn detached(fleet: &Fleet<'_>) -> bool {
    detached_at(fleet).is_some()
}

/// A settle time of the fence has begun and has not ended.
fn amid_the_fence(fleet: &Fleet<'_>) -> bool {
    let round = fleet.round - fleet.host_start;
    detached_at(fleet).is_some_and(|at| round >= at + 20)
}

fn withdrawn(fleet: &Fleet<'_>) -> bool {
    fleet.receipt_now(AT).is_some_and(|held| held.attempt == 2)
}

fn owner_fenced(fleet: &Fleet<'_>) -> bool {
    let record = fleet.record_now(AT);
    let held = fleet.volume_record(record.active);
    held.is_some_and(|held| held.deposed(record.owner).is_some())
}

fn when(trigger: Trigger, action: Action) -> Episode {
    Episode {
        trigger,
        scope: Vec::new(),
        action,
        heal: None,
    }
}

fn lists(trigger: fn(&Fleet<'_>) -> bool, error: bool) -> Episode {
    let action = Action::ErrorState { at: AT, on: error };
    when(Trigger::When(trigger), action)
}

/// The run of a loss at [`LOST_AT`] with `behind` after it, to its horizon: the loop's step over the pending receipt of
/// a shard that goes on without it keeps the run from its settle.
fn played(behind: Vec<Episode>) -> Report {
    let config = Config::lost_alone(1);
    let _guards = super::guards(&config);
    let (mut fleet, draws) = hosted_unstarted(&config);
    let lost = Action::ErrorState { at: AT, on: true };
    let mut script = vec![when(Trigger::AtTime(LOST_AT), lost)];
    script.extend(behind);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    fleet.held_rerun_rounds = Some(hosts::HELD_RERUN_ROUNDS);
    fleet.horizon = LOST_AT + ROUNDS;
    let played = fleet.play_script_with(draws, |fleet, live, slots| {
        match fleet.run_hosts(live, slots) {
            Err(Stopped::Stalled(_)) => Ok(()),
            ended => ended,
        }
    });
    played.expect("a run inside the limits")
}

/// How often the shard's generation rose, whether its record names the volume it had, the attempt of its receipt,
/// and the objects that its last tenure was asked for and those it had.
fn ended(report: &Report) -> (u64, bool, u32, Option<(u32, u32)>) {
    let versions = &report.evidence.histories[AT].1;
    let (first, last) = (versions[0], *versions.last().unwrap());
    let receipt = report.evidence.receipts[AT].as_ref().expect("a receipt");
    let served = report.shards[AT].recoveries.last().expect("a tenure");
    assert_eq!(served.host, last.owner, "the record's owner serves");
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
    (
        last.generation.get() - first.generation.get(),
        last.active == first.active,
        receipt.attempt,
        served.sweep,
    )
}

/// s3's volume lists healthy from the loss fence's detach on, beside one loop that runs on and beside one that stops
/// there and starts again. Either way the shard keeps its volume and its generation: the loop withdraws the attempt,
/// names a standby, and that standby serves every object the volume held. A loop that flipped on the loss its fence
/// had once read would move the shard to an empty volume, and each object would be a miss.
#[test]
fn a_volume_that_lists_healthy_behind_the_loss_fence_s_detach_keeps_its_shard_and_its_objects() {
    for restarts in [false, true] {
        let mut behind = vec![
            lists(detached, false),
            when(Trigger::When(owner_fenced), Action::Rerun(AT)),
        ];
        if restarts {
            behind.push(when(Trigger::When(detached), Action::ReconcilerCrash(0)));
        }
        let report = played(behind);
        assert_eq!(
            ended(&report),
            (0, true, 2, Some((7, 7))),
            "the loop restarts: {restarts}"
        );
        assert_eq!(report.verdicts.retained, Verdict::Pass, "{restarts}");
    }
}

/// s3's volume lists lost on the surveys the flip rests on: throughout, again amid the fence, and again behind the
/// withdrawal that a healthy span brought. Each time the shard moves once, to the empty volume of the attempt that
/// stands then.
#[test]
fn a_volume_that_lists_lost_at_the_flip_is_replaced_once_whatever_it_listed_between() {
    let histories = [
        (Vec::new(), 1),
        (vec![lists(detached, false), lists(amid_the_fence, true)], 1),
        (vec![lists(detached, false), lists(withdrawn, true)], 2),
    ];
    for (behind, attempt) in histories {
        let report = played(behind);
        assert_eq!(ended(&report), (1, false, attempt, Some((0, 0))));
    }
}

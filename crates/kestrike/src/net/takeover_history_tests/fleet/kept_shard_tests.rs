use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::hosted_unstarted;
use super::*;
use crate::failover::zone_loop::actuate::Verdict as StepVerdict;
use crate::failover::zone_loop::plan::Step;

/// Host 1001, member 0, owns cells 0, 1 and 2. Host 1004, member 3, is the named standby of cells 0 and 1,
/// and host 1006 of cell 2.
const KEPT: usize = 0;
const FAILED: usize = 2;
const OWNER: usize = 0;
const STANDBY: usize = 3;

fn ep(round: u64, scope: Vec<usize>, action: Action, heal: Option<u64>) -> Episode {
    Episode {
        trigger: Trigger::AtTime(round),
        scope,
        action,
        heal,
    }
}

/// The volume of cell `FAILED` stalls from round 31, so host 1001 declares itself failed.
fn declared() -> Episode {
    ep(31, vec![OWNER], Action::Stall(FAILED), None)
}

/// The standby self-drop keeps the script open for 300 rounds.
fn stay() -> Episode {
    ep(31, vec![STANDBY], Action::Drop(vec![STANDBY]), Some(300))
}

fn restart() -> Episode {
    ep(45, Vec::new(), Action::Kill(KEPT), None)
}

fn cut() -> Episode {
    ep(45, vec![OWNER], Action::Drop(vec![STANDBY]), Some(20))
}

fn ends(script: Vec<Episode>) -> (Vec<u64>, Vec<u64>) {
    let config = Config::impaired_reread(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let mut seen = None;
    let report = fleet.play_script_with(draws, |fleet, live, slots| {
        let before = (fleet.record_now(KEPT), fleet.record_now(FAILED));
        let ended = fleet.run_hosts(live, slots);
        seen = Some(before);
        ended
    });
    let (kept, failed) = seen.expect("the run");
    let report = report.expect("the run's report");
    let of = |shard, owner| -> Vec<u64> {
        let rows = report.recon.outcomes.iter().filter(|row| {
            let ends =
                matches!(row.step, Step::End { shard: of, host, .. } if (of, host) == (shard, owner));
            ends && row.verdict == StepVerdict::Advance
        });
        rows.map(|row| row.round).collect()
    };
    (of(kept.shard, kept.owner), of(failed.shard, failed.owner))
}

#[test]
fn a_kept_shard_that_meets_no_second_event_keeps_its_attach() {
    let (kept, failed) = ends(vec![declared(), stay()]);
    assert_eq!(failed.len(), 1, "the failed shard's attach is ended once");
    assert_eq!(kept, Vec::<u64>::new());
}

#[test]
fn a_kept_shard_whose_process_restarts_keeps_its_attach() {
    let (kept, failed) = ends(vec![declared(), restart(), stay()]);
    assert_eq!(failed.len(), 1, "the failed shard's attach is ended once");
    assert_eq!(kept, Vec::<u64>::new());
}

#[test]
fn a_shard_of_a_healthy_host_whose_process_restarts_keeps_its_attach() {
    let (kept, failed) = ends(vec![restart(), stay()]);
    assert_eq!((kept, failed), (Vec::new(), Vec::new()));
}

#[test]
fn a_kept_shard_whose_standby_misses_twenty_rounds_of_its_owner_keeps_its_attach() {
    let (kept, failed) = ends(vec![declared(), cut(), stay()]);
    assert_eq!(failed.len(), 1, "the failed shard's attach is ended once");
    assert_eq!(kept, Vec::<u64>::new());
}

#[test]
fn a_shard_of_a_healthy_host_whose_standby_misses_twenty_rounds_of_its_owner_keeps_its_attach() {
    let (kept, failed) = ends(vec![cut(), stay()]);
    assert_eq!((kept, failed), (Vec::new(), Vec::new()));
}

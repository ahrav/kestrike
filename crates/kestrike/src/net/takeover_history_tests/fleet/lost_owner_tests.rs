use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::{hosted_unstarted, taken};
use super::*;
use crate::failover::report::alarm_tests::Input;
use crate::failover::zone_loop::status::Blocker;

const H1: u64 = 1002;
const CRASHED: u64 = 131;
const SILENT_ROUNDS: u64 = 30;
const DUE_ROUNDS: u64 = 2 * SILENT_ROUNDS + 20;

fn at(round: u64, member: usize, action: Action, heal: Option<u64>) -> Episode {
    Episode {
        trigger: Trigger::AtTime(round),
        scope: vec![member],
        action,
        heal,
    }
}

fn played(script: Vec<Episode>) -> Report {
    let config = Config::impaired_reread(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let played = fleet.play_script_with(draws, |fleet, live, slots| fleet.run_hosts(live, slots));
    played.expect("a run inside the limits")
}

fn named(report: &Report, shard: u32, by: Blocker) -> Vec<(u64, Option<u64>)> {
    let runs = report.recon.runs.iter();
    let of = runs.filter(|(of, blocker, ..)| (*of, *blocker) == (shard, by));
    of.map(|&(_, _, from, to)| (from, to)).collect()
}

#[test]
fn a_lost_owner_whose_live_standby_cannot_nominate_reads_standby_stalled_and_the_fleet_settles() {
    let due = CRASHED + SILENT_ROUNDS + DUE_ROUNDS;
    let cut = at(31, 4, Action::Partition, None);
    let mute = at(31, 1, Action::Mute, None);
    let (unreachable, stalled) = (Blocker::QuorumUnreachable, Blocker::StandbyStalled);
    let rows = [
        ("a prober cut off", cut, 0, 3, unreachable, CRASHED),
        ("a mute standby", mute, 4, 6, stalled, due),
    ];
    for (name, fault, owner, shard, blocker, earliest) in rows {
        let report = played(vec![fault, at(CRASHED, owner, Action::Crash, None)]);
        let [(from, None)] = named(&report, shard, blocker)[..] else {
            panic!("{name}: {:?}", report.recon.runs)
        };
        assert!(from >= earliest, "{name}: {from}");
        assert_eq!(report.verdicts.settles, Verdict::Pass, "{name}");
        assert!(taken(&report).iter().all(|(of, _)| *of != shard), "{name}");
    }
}

#[test]
fn a_standby_that_is_heard_again_inside_the_bound_takes_its_shard_with_no_blocker() {
    let mute = at(31, 1, Action::Mute, Some(190));
    let report = played(vec![mute, at(CRASHED, 4, Action::Crash, None)]);
    assert_eq!(named(&report, 6, Blocker::StandbyStalled), []);
    assert!(taken(&report).contains(&(6, H1)), "{:?}", taken(&report));
    assert_eq!(report.verdicts.settles, Verdict::Pass);
}

fn blocked(report: &Report) -> (usize, Vec<(usize, u64, u64)>) {
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "the readers accept every sealed record");
    let (mut statuses, mut blocked) = (0, Vec::new());
    for input in &inputs {
        let Input::Record { source, view, .. } = input else {
            continue;
        };
        if *source != "status" {
            continue;
        }
        statuses += 1;
        for part in view["zones"].as_array().expect("a status's zones") {
            let zone = part["zone"].as_u64().expect("a zone");
            let count = part["classes"]["blocked"].as_u64().expect("a count");
            if count > 0 {
                blocked.push((statuses, zone, count));
            }
        }
    }
    (statuses, blocked)
}

#[test]
fn no_status_of_a_healthy_wave_a_lone_owner_loss_or_a_zone_s_return_reads_a_shard_blocked() {
    type Make = fn(u64) -> Config;
    let histories: [(&str, Make); 3] = [
        ("a healthy wave", Config::wave),
        ("an owner loss beside a live standby", Config::reenroll),
        ("a zone's return", Config::zone_loss),
    ];
    for (name, config) in histories {
        for root in [1, 2, 3] {
            let report = run_shared(&config(root)).expect("a run inside the limits");
            assert_eq!(report.credit(), Verdict::Pass, "{name}, root {root}");
            let (statuses, blocked) = blocked(&report);
            assert!(statuses > 0, "{name}, root {root}");
            assert_eq!(blocked, [], "{name}, root {root}: of {statuses} statuses");
        }
    }
}

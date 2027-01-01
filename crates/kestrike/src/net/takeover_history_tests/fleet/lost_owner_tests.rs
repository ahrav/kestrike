use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::{hosted_unstarted, taken};
use super::*;
use crate::failover::report::alarm_tests::Input;
use crate::failover::zone_loop::status::Blocker;

const H1: u64 = 1002;
const CRASHED: u64 = 131;
pub(super) const SILENT_ROUNDS: u64 = 30;
pub(super) const DUE_ROUNDS: u64 = 2 * SILENT_ROUNDS + 20;

fn at(round: u64, member: usize, action: Action, heal: Option<u64>) -> Episode {
    Episode {
        trigger: Trigger::AtTime(round),
        scope: vec![member],
        action,
        heal,
    }
}

fn played(script: Vec<Episode>) -> Report {
    played_on(&Config::impaired_reread(1), script)
}

fn played_on(config: &Config, script: Vec<Episode>) -> Report {
    let (mut fleet, draws) = hosted_unstarted(config);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(config);
    let played = fleet.play_script_with(draws, |fleet, live, slots| fleet.run_hosts(live, slots));
    played.expect("a run inside the limits")
}

fn sound(report: &Report) -> bool {
    let verdicts = &report.verdicts;
    let judged = [
        &verdicts.one_owner,
        &verdicts.keeps_volume,
        &verdicts.retained,
        &verdicts.settles,
        &verdicts.within_share,
    ];
    judged.iter().all(|verdict| **verdict == Verdict::Pass)
}

fn succeeded(report: &Report, shard: u32) -> Vec<u64> {
    let fresh = super::reconcile::Repair::Need(crate::failover::standbys::Need::Fresh);
    let named = report.recon.designations.iter();
    let named = named.filter(|named| (named.shard, named.repair) == (shard, fresh));
    named.map(|named| named.host).collect()
}

fn named(report: &Report, shard: u32, by: Blocker) -> Vec<(u64, Option<u64>)> {
    let runs = report.recon.runs.iter();
    let of = runs.filter(|(of, blocker, ..)| (*of, *blocker) == (shard, by));
    of.map(|&(_, _, from, to)| (from, to)).collect()
}

#[test]
fn a_lost_owner_whose_live_standby_cannot_nominate_reads_standby_stalled_and_the_fleet_settles() {
    let cut = at(31, 4, Action::Partition, None);
    let report = played(vec![cut, at(CRASHED, 0, Action::Crash, None)]);
    let [(from, None)] = named(&report, 3, Blocker::QuorumUnreachable)[..] else {
        panic!("a prober cut off: {:?}", report.recon.runs)
    };
    assert!(from >= CRASHED, "a prober cut off: {from}");
    assert_eq!(report.verdicts.settles, Verdict::Pass);
    assert!(taken(&report).iter().all(|(of, _)| *of != 3));
    let small = Config::impaired_reread(1);
    let mut trio = Config::impaired_reread(1);
    trio.shape = Shape {
        reconcilers: 1,
        ..Config::trio(1).shape
    };
    let restarted = at(200, 0, Action::ReconcilerCrash(0), None);
    let lost = |owner: usize| at(CRASHED, owner, Action::Crash, None);
    let mute = |standby: usize| at(31, standby, Action::Mute, None);
    let rows = [
        ("a mute standby", &small, vec![mute(1), lost(4)], 6, CRASHED),
        (
            "a new loop",
            &small,
            vec![mute(1), lost(4), restarted],
            6,
            200,
        ),
        ("a second layout", &trio, vec![mute(2), lost(4)], 3, CRASHED),
    ];
    for (name, config, script, shard, since) in rows {
        let report = played_on(config, script);
        let [(from, Some(to))] = named(&report, shard, Blocker::StandbyStalled)[..] else {
            panic!("{name}: {:?}", report.recon.runs)
        };
        assert!(from >= since + SILENT_ROUNDS + DUE_ROUNDS, "{name}: {from}");
        let [successor] = succeeded(&report, shard)[..] else {
            panic!("{name}: {:?}", succeeded(&report, shard))
        };
        let took: Vec<u64> = (taken(&report).iter())
            .filter(|(of, _)| *of == shard)
            .map(|&(_, host)| host)
            .collect();
        assert_eq!(took, [successor], "{name}: behind round {to}");
        assert!(sound(&report), "{name}: {}", report.summary());
    }
}

#[test]
fn a_standby_heard_again_behind_the_reservation_takes_its_shard_and_a_replaced_one_takes_nothing() {
    for (heal, takes) in [(220, H1), (264, 1003), (300, 1003)] {
        let mute = at(31, 1, Action::Mute, Some(heal));
        let report = played(vec![mute, at(CRASHED, 4, Action::Crash, None)]);
        let [(244, Some(_))] = named(&report, 6, Blocker::StandbyStalled)[..] else {
            panic!("{heal}: {:?}", report.recon.runs)
        };
        let successors: &[u64] = if takes == H1 { &[] } else { &[1003] };
        assert_eq!(succeeded(&report, 6), successors, "{heal}");
        assert_eq!(taken(&report), [(6, takes)], "{heal}");
        assert!(sound(&report), "{heal}: {}", report.summary());
    }
}

#[test]
fn a_successor_that_cannot_nominate_leaves_the_blocker_standing_and_no_host_is_named_twice() {
    let restarted = at(500, 0, Action::ReconcilerCrash(0), None);
    for restart in [None, Some(restarted)] {
        let mute = at(31, 5, Action::Mute, None);
        let mut script = vec![mute, at(CRASHED, 2, Action::Crash, None)];
        script.extend(restart.clone());
        let report = played(script);
        let name = restart.is_some();
        assert_eq!(succeeded(&report, 5), [1005], "{name}");
        let designated = report.recon.designations.iter();
        let designations = designated.filter(|named| named.shard == 5).count();
        assert_eq!(designations, 1, "{name}");
        assert!(taken(&report).iter().all(|(of, _)| *of != 5), "{name}");
        let runs = named(&report, 5, Blocker::StandbyStalled);
        assert_eq!(runs.last().map(|run| run.1), Some(None), "{name}: {runs:?}");
        assert!(sound(&report), "{name}: {}", report.summary());
    }
}

#[test]
fn a_standby_lost_inside_its_takeover_is_replaced_and_the_new_standby_takes_the_shard() {
    const LOST: [u64; 2] = [1001, 1004];
    for behind in [10, 60] {
        let standby = at(31 + behind, 0, Action::Crash, None);
        let report = played(vec![at(31, 3, Action::Crash, None), standby]);
        let took: Vec<u64> = (taken(&report).iter())
            .filter(|(of, _)| *of == 4)
            .map(|&(_, host)| host)
            .collect();
        assert!(
            matches!(took[..], [host] if !LOST.contains(&host)),
            "{behind}: {took:?}: {}",
            report.summary()
        );
        assert_eq!(succeeded(&report, 4), took, "{behind}");
        assert!(sound(&report), "{behind}: {}", report.summary());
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

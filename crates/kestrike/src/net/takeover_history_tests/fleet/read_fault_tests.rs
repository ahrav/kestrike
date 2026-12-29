//! The fleet tests check whether the recovered tenure serves the exact bytes of every retained entry when device
//! reads fail during a restart, takeover, or sweep.

use super::super::cycles::Verdict as Credit;
use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::{hosted_unstarted, taken};
use super::*;

const LOST: u64 = 31;
const H0: u64 = 1001;
const AT: usize = 3;
const S4: u32 = 4;

fn episode(at: u64, action: Action, rounds: u64) -> Episode {
    Episode {
        trigger: Trigger::AtTime(at),
        scope: match action {
            Action::Crash => vec![AT],
            _ => Vec::new(),
        },
        action,
        heal: Some(rounds),
    }
}

fn played((from, rounds): (u64, u64), change: impl FnOnce(&mut Fleet<'_>)) -> Report {
    let config = Config::impaired_reread(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    let script = vec![
        episode(LOST, Action::Crash, 2),
        episode(from, Action::DeviceError(AT), rounds),
    ];
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    change(&mut fleet);
    let _guards = super::guards(&config);
    let ran = fleet.play_script_with(draws, |fleet, live, slots| fleet.run_hosts(live, slots));
    ran.expect("a run inside the limits")
}

fn sweeps(report: &Report) -> Vec<Option<(u32, u32)>> {
    let row = &report.shards[AT];
    assert_eq!(row.placement.shard.get(), S4);
    row.recoveries.iter().map(|of| of.sweep).collect()
}

#[test]
fn a_restart_refused_on_a_failed_read_leaves_the_standby_every_retained_entry() {
    let mut report = played((LOST, 16), |_| {});
    assert_eq!(taken(&report), [(S4, H0)]);
    assert_eq!(sweeps(&report).last(), Some(&Some((7, 7))));
    assert_eq!(oracles::retained_set(&report), Credit::Pass);
    let takeover = report.shards[AT].recoveries.pop().expect("the takeover");
    (report.duties.lines).retain(|&(_, tenure)| tenure != takeover.tenure);
    let mut crashed = report.clone();
    let entry = crashed.evidence.activations.last_mut().expect("its entry");
    assert_eq!((entry.0.get(), entry.1), (S4, takeover.tenure));
    entry.3 = BringUp::Crashed;
    let host = entry.2;
    crashed.evidence.losses.hosts.push((S4, host));
    let verdict = oracles::retained_set(&crashed);
    assert!(matches!(verdict, Credit::Unrun(_)), "{verdict:?}");
    report.evidence.activations.pop();
    let last = report.evidence.activations.last().expect("the restart");
    assert_eq!((last.0.get(), last.3), (S4, BringUp::Unread));
    let verdict = oracles::retained_set(&report);
    assert!(matches!(verdict, Credit::Unrun(_)), "{verdict:?}");
}

#[test]
fn a_window_over_a_sweep_that_is_gone_at_the_next_serves_every_retained_entry() {
    let report = played((53, 6), |_| {});
    assert_eq!(taken(&report), []);
    assert!(report.volumes.errored > 0, "the window failed a command");
    assert_eq!(sweeps(&report).last(), Some(&Some((7, 7))));
    assert_eq!(oracles::retained_set(&report), Credit::Pass);
}

#[test]
fn a_sweep_s_get_that_ends_by_its_client_s_wait_in_a_window_of_errors_is_not_sent_again() {
    const LONG_US: u64 = 30_000_000;
    const SHORT_US: u64 = 200;
    let report = played((53, 6), |fleet| {
        let boots = fleet.cells.len();
        fleet.sweep_waits = vec![(3, LONG_US); boots];
        fleet.sweep_waits.push((3, SHORT_US));
    });
    assert!(report.volumes.errored > 0, "the window failed a command");
    assert_eq!(sweeps(&report).last(), Some(&Some((7, 6))));
    let verdict = oracles::retained_set(&report);
    assert!(matches!(verdict, Credit::Fail(..)), "{verdict:?}");
}

#[test]
fn a_load_that_opens_one_entry_short_beside_a_failed_read_fails_the_retained_set() {
    let report = played((LOST, 16), |fleet| fleet.opens_short = true);
    crate::storage::checkpoint::PLANT.set(None);
    assert_eq!(taken(&report), [(S4, H0)]);
    assert_eq!(report.shards[AT].blockers, ["Unloadable(Unreadable)"]);
    assert_eq!(sweeps(&report).last(), Some(&Some((7, 6))));
    let lost = Judged::Violated("a retained entry outside every damage set was lost on host loss");
    assert_eq!(report.shards[AT].judged, lost);
    let verdict = oracles::retained_set(&report);
    assert!(matches!(verdict, Credit::Fail(..)), "{verdict:?}");
}

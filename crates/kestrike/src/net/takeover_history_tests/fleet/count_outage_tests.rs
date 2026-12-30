//! The fleet tests exercise the `host::agent` HOST-HEALTH count of unserved starts during store outages.
//!
//! H3 of the `small` layout owns s4, and H0 is s4's named standby. H3 crashes at round [`LOST`] and returns
//! [`DOWN`] rounds later. While H3's record reads fail, each start of s4 publishes `Starting` and ends
//! `Rerun::Records`. Every agent's restart grace is [`GRACE`] rounds, and every running host reads its zone's
//! shard records each round (`Scenario::ImpairedReread`).

use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::{hosted_unstarted, taken};
use super::*;

const LOST: u64 = 31;
const DOWN: u64 = 2;
const GRACE: u64 = 60;
const H0: u64 = 1001;
const H3: u64 = 1004;
const S4: u32 = 4;
/// H3 starts once per round after its return. `TURNED` is the round of its first start more than `GRACE` rounds
/// after its initial start.
const TURNED: u64 = LOST + DOWN + GRACE + 1;

fn restart(member: usize) -> Episode {
    Episode {
        trigger: Trigger::AtTime(LOST),
        scope: vec![member],
        action: Action::Crash,
        heal: Some(DOWN),
    }
}

fn outage(scope: Vec<usize>, rounds: u64) -> Episode {
    Episode {
        trigger: Trigger::AtTime(LOST),
        scope,
        action: Action::Outage,
        heal: Some(rounds),
    }
}

fn played(script: Vec<Episode>) -> Report {
    played_under(script, None)
}

fn played_under(script: Vec<Episode>, plant: Option<&'static str>) -> Report {
    let config = Config::impaired_reread(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    fleet.grace_us = Some(GRACE * super::super::ROUND_US);
    let _guards = super::guards(&config);
    let play = || fleet.play_script_with(draws, |fleet, live, slots| fleet.run_hosts(live, slots));
    let played = match plant {
        Some(plant) => crate::host::agent::tests::planted(plant, play),
        None => play(),
    };
    let report = played.expect("a run inside the limits");
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
    for (name, verdict) in report.verdicts.named() {
        assert_eq!(verdict.rule(), None, "{name}: {verdict:?}");
    }
    report
}

fn owner_of(report: &Report, at: usize) -> u64 {
    let (_, versions) = &report.evidence.histories[at];
    versions.last().expect("a version").owner.get()
}

/// The requests of H3's owner process fail for 160 rounds. H0 takes s4 over during the outage, at or after
/// round [`TURNED`].
#[test]
fn an_outage_of_one_host_s_owner_process_past_the_grace_of_its_first_start_moves_its_shard() {
    let owner = restarting::owner_actor(hosts::FAULTED) as usize;
    let report = played(vec![restart(hosts::FAULTED), outage(vec![owner], 160)]);
    assert_eq!(taken(&report), [(S4, H0)]);
    let acquired = (report.hosts.takeovers.iter()).find(|of| of.refused.is_none());
    let round = acquired.expect("the takeover").round;
    assert!((TURNED..LOST + 160).contains(&round), "round {round}");
    assert_eq!(owner_of(&report, hosts::FAULTED), H0);
}

/// Every store request fails from round [`LOST`] until round `end`.
#[test]
fn a_host_that_returns_inside_a_whole_store_outage_keeps_its_shard_with_the_hold_and_without_it() {
    for end in [TURNED - 1, TURNED, LOST + 100, LOST + 160, LOST + 300] {
        for plant in [None, Some("unheld")] {
            let script = vec![restart(hosts::FAULTED), outage(Vec::new(), end - LOST)];
            let report = played_under(script, plant);
            let moved = (taken(&report), owner_of(&report, hosts::FAULTED));
            assert_eq!(moved, (vec![], H3), "to round {end}, {plant:?}");
        }
    }
}

fn killed(cell: usize) -> Episode {
    Episode {
        trigger: Trigger::AtTime(LOST),
        scope: Vec::new(),
        action: Action::Kill(cell),
        heal: None,
    }
}

fn killed_through(cells: &[usize], rounds: u64, plant: Option<&'static str>) -> Vec<(u32, u64)> {
    let mut script: Vec<Episode> = cells.iter().map(|&cell| killed(cell)).collect();
    script.push(outage(Vec::new(), rounds));
    taken(&played_under(script, plant))
}

type Moved = &'static [(u32, u64)];

const KILLED: [(&[usize], Moved); 5] = [
    (&[3], &[(S4, H0)]),
    (&[0], &[(1, H3)]),
    (&[2], &[(3, 1006)]),
    (&[4, 5], &[(5, 1006), (6, 1002)]),
    (&[0, 1, 2, 3], &[(3, 1006)]),
];

#[test]
fn a_whole_store_outage_moves_no_shard_of_an_owner_process_that_restarts_through_it() {
    for (cells, _) in KILLED {
        for rounds in [100, 160] {
            assert_eq!(
                killed_through(cells, rounds, None),
                [],
                "{cells:?}, {rounds}"
            );
        }
    }
    for rounds in [62, 63, 200] {
        assert_eq!(killed_through(&[3], rounds, None), [], "{rounds} rounds");
    }
}

#[test]
fn the_control_that_holds_no_nomination_moves_those_shards_behind_the_whole_store_outage() {
    for (cells, moved) in KILLED {
        for rounds in [100, 160] {
            let taken = killed_through(cells, rounds, Some("unheld"));
            assert_eq!(
                taken, moved,
                "the shards move with the hold off: {cells:?}, {rounds}"
            );
        }
    }
    assert_eq!(killed_through(&[3], 50, Some("unheld")), []);
    for rounds in [62, 63, 200] {
        let taken = killed_through(&[3], rounds, Some("unheld"));
        assert_eq!(taken, [(S4, H0)], "{rounds} rounds");
    }
}

#[test]
fn three_hosts_whose_owner_processes_restart_through_a_whole_store_outage_keep_their_shards_by_the_brake_alone()
 {
    for cells in [[0, 3, 5], [3, 4, 5]] {
        for plant in [None, Some("unheld")] {
            assert_eq!(
                killed_through(&cells, 120, plant),
                [],
                "{cells:?}, {plant:?}"
            );
        }
    }
}

fn acquired(report: &Report) -> u64 {
    let acquired = (report.hosts.takeovers.iter()).find(|of| of.refused.is_none());
    acquired.expect("the takeover").round
}

#[test]
fn a_nomination_published_ahead_of_a_whole_store_outage_passes_one_grace_later_than_with_no_hold() {
    let owner = restarting::owner_actor(hosts::FAULTED) as usize;
    for rounds in [60, 100, 150] {
        let script = || {
            let whole = Episode {
                trigger: Trigger::After(super::faults::Pattern::Nominated, 1),
                ..outage(Vec::new(), rounds)
            };
            vec![killed(hosts::FAULTED), outage(vec![owner], 500), whole]
        };
        let twin = played_under(script(), Some("unheld"));
        let report = played(script());
        assert_eq!(taken(&twin), [(S4, H0)], "{rounds} rounds");
        assert_eq!(taken(&report), [(S4, H0)], "{rounds} rounds");
        let (alone, round) = (acquired(&twin), acquired(&report));
        assert_eq!(round, alone + GRACE, "{rounds} rounds");
    }
}

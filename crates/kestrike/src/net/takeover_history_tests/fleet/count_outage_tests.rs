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
    let config = Config::impaired_reread(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    fleet.grace_us = Some(GRACE * super::super::ROUND_US);
    let _guards = super::guards(&config);
    let played = fleet.play_script_with(draws, |fleet, live, slots| fleet.run_hosts(live, slots));
    played.expect("a run inside the limits")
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
fn a_whole_store_outage_moves_a_restarting_owner_s_shard_only_past_the_grace_of_its_first_start() {
    let through = |end: u64| {
        let script = vec![restart(hosts::FAULTED), outage(Vec::new(), end - LOST)];
        let report = played(script);
        (taken(&report), owner_of(&report, hosts::FAULTED))
    };
    assert_eq!(through(TURNED - 1), (vec![], H3));
    assert_eq!(through(TURNED), (vec![(S4, H0)], H0));
}

/// H0, H3 and H4 restart while every store request fails for 120 rounds. Each standby reads three hosts
/// declared and holds its nominations (DECLARED-BRAKE in `host::agent`).
#[test]
fn three_hosts_that_restart_through_a_whole_store_outage_keep_their_shards() {
    let script = vec![restart(0), restart(3), restart(4), outage(Vec::new(), 120)];
    let report = played(script);
    assert_eq!(taken(&report), []);
    assert_eq!(owner_of(&report, hosts::FAULTED), H3);
}

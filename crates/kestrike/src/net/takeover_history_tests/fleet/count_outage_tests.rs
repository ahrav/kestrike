//! The fleet tests exercise the `host::agent` HOST-HEALTH count of unserved starts during store outages.
//!
//! H3 of the `small` layout owns s4, and H0 is s4's named standby. H3 crashes at round [`LOST`] and returns
//! [`DOWN`] rounds later. While H3's record reads fail, each start of s4 publishes `Starting` and ends
//! `Rerun::Records`. Every agent's restart grace is [`GRACE`] rounds, and every running host reads its zone's
//! shard records each round (`Scenario::ImpairedReread`).

use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::hosted_unstarted;
use super::*;
use crate::host::agent::UNSERVED_STARTS;

const LOST: u64 = 31;
const DOWN: u64 = 2;
const GRACE: u64 = 60;
const H0: u64 = 1001;
const H3: u64 = 1004;
const S4: u32 = 4;
/// H3's health bit reads true through this round: the eighth start's status, at one start a round from H3's
/// return, plus one restart grace.
const SPENT: u64 = LOST + DOWN + (UNSERVED_STARTS as u64 - 1) + GRACE;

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

/// An attempt qualifies if the takeover or its next incarnation acquired a tenure. `round` marks the end of
/// the logged attempt's period.
fn taken(report: &Report) -> Vec<(u32, u64, u64)> {
    let acquired = (report.hosts.takeovers.iter()).filter(|of| of.refused.is_none());
    acquired.map(|of| (of.shard, of.host, of.round)).collect()
}

/// The requests of H3's owner process fail for 160 rounds. H0 takes s4 over during the outage, at or after
/// round [`SPENT`].
#[test]
fn an_outage_of_one_host_s_owner_process_past_the_count_moves_its_shard_to_the_standby() {
    let owner = restarting::owner_actor(hosts::FAULTED) as usize;
    let report = played(vec![restart(hosts::FAULTED), outage(vec![owner], 160)]);
    let taken = taken(&report);
    assert_eq!(taken.len(), 1, "{taken:?}");
    let (shard, host, round) = taken[0];
    assert_eq!((shard, host), (S4, H0), "{taken:?}");
    assert!((SPENT..LOST + 160).contains(&round), "{taken:?}");
    assert_eq!(owner_of(&report, hosts::FAULTED), H0);
}

/// Every store request fails for 40 rounds, which ends before round [`SPENT`].
#[test]
fn a_whole_store_outage_inside_the_count_leaves_a_restarting_owner_its_shard() {
    let report = played(vec![restart(hosts::FAULTED), outage(Vec::new(), 40)]);
    assert_eq!(taken(&report), []);
    assert_eq!(owner_of(&report, hosts::FAULTED), H3);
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

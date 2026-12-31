use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::hosted_unstarted;
use super::*;
use crate::failover::zone_loop::actuate::Verdict as StepVerdict;
use crate::failover::zone_loop::plan::Step;

const KEPT: usize = 0;
const BESIDE: usize = 1;
const FAILED: usize = 2;
const OWNER: usize = 0;
const STANDBY: usize = 3;
const STALE_ROUNDS: u64 = 3;
const GRACE_ROUNDS: u64 = 60;

#[derive(Debug, PartialEq, Eq)]
struct Seen {
    ended: [Vec<u64>; 3],
    nominated: Vec<u32>,
    taken: Vec<(u64, u32, u64)>,
    untouched: Verdict,
}

fn at(round: u64, scope: Vec<usize>, action: Action, heal: Option<u64>) -> Episode {
    Episode {
        trigger: Trigger::AtTime(round),
        scope,
        action,
        heal,
    }
}

fn open() -> Episode {
    at(31, vec![STANDBY], Action::Drop(vec![STANDBY]), Some(400))
}

fn declared() -> Vec<Episode> {
    vec![
        at(31, vec![OWNER], Action::Stall(FAILED), None),
        at(32, Vec::new(), Action::Kill(FAILED), None),
        open(),
    ]
}

fn and(mut script: Vec<Episode>, event: Episode) -> Vec<Episode> {
    script.push(event);
    script
}

fn kill(round: u64) -> Episode {
    at(round, Vec::new(), Action::Kill(KEPT), None)
}

fn cut(round: u64, rounds: u64) -> Episode {
    at(
        round,
        vec![OWNER],
        Action::Drop(vec![STANDBY]),
        Some(rounds),
    )
}

fn crash(round: u64) -> Episode {
    at(round, vec![OWNER], Action::Crash, None)
}

fn seen(script: Vec<Episode>) -> Seen {
    seen_under(&Config::impaired_reread(1), script)
}

fn seen_under(config: &Config, script: Vec<Episode>) -> Seen {
    let (mut fleet, draws) = hosted_unstarted(config);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    fleet.reread = Some(1);
    let _guards = super::guards(config);
    let mut before = None;
    let report = fleet.play_script_with(draws, |fleet, live, slots| {
        before = Some([KEPT, BESIDE, FAILED].map(|cell| fleet.record_now(cell)));
        for host in &mut fleet.hosts {
            let agent = host.agent.as_mut().expect("a started host's agent");
            agent.set_stale(STALE_ROUNDS * ROUND_US);
            agent.set_restart_grace(GRACE_ROUNDS * ROUND_US);
        }
        fleet.run_hosts(live, slots)
    });
    let records = before.expect("the run");
    let report = report.expect("a run inside the limits");
    let ended = records.map(|record| {
        let rows = report.recon.outcomes.iter().filter(|row| {
            let ends = matches!(row.step, Step::End { shard, host, .. }
                if (shard, host) == (record.shard, record.owner));
            ends && row.verdict == StepVerdict::Advance
        });
        rows.map(|row| row.round).collect()
    });
    let served = [records[0].shard.get(), records[1].shard.get()];
    let mut nominated: Vec<u32> = (report.hosts.addressed_witnesses.iter())
        .map(|&(_, _, shard, _)| shard)
        .filter(|shard| served.contains(shard))
        .collect();
    nominated.sort_unstable();
    nominated.dedup();
    let taken = (report.hosts.takeovers.iter())
        .filter(|row| row.refused.is_none() && served.contains(&row.shard))
        .map(|row| (row.round, row.shard, row.host))
        .collect();
    Seen {
        ended,
        nominated,
        taken,
        untouched: report.verdicts.untouched,
    }
}

fn alone() -> Seen {
    let alone = seen(declared());
    assert!(
        alone.ended[KEPT].is_empty() && alone.ended[BESIDE].is_empty(),
        "{alone:?}"
    );
    assert_eq!(alone.ended[FAILED].len(), 1, "the host declares: {alone:?}");
    assert!(
        alone.nominated.is_empty() && alone.taken.is_empty(),
        "{alone:?}"
    );
    assert_eq!(alone.untouched, Verdict::Pass);
    alone
}

#[test]
fn a_shard_of_a_declared_host_whose_process_starts_again_keeps_its_attach() {
    let alone = alone();
    for round in [95, 110, 130] {
        assert_eq!(
            seen(and(declared(), kill(round))),
            alone,
            "the served shard's process is killed at round {round}"
        );
    }
    let healthy = seen(vec![open(), kill(110)]);
    assert!(healthy.ended.iter().all(Vec::is_empty), "{healthy:?}");
}

#[test]
fn a_standby_that_stops_hearing_a_declared_host_ends_no_attach_of_a_shard_the_host_serves() {
    let alone = alone();
    assert_eq!(
        seen(and(declared(), cut(100, 20))),
        alone,
        "twenty rounds inside the declaration"
    );
    assert_eq!(
        seen(and(declared(), cut(20, 360))),
        alone,
        "a cut that stands from ahead of the declaration to the run's end"
    );
}

#[test]
fn a_declared_host_that_stops_whole_loses_its_served_shards_at_the_rounds_of_a_healthy_host_that_stops()
 {
    for round in [100, 107] {
        let declared = seen(and(declared(), crash(round)));
        let healthy = seen(vec![open(), crash(round)]);
        assert_eq!(declared.taken.len(), 2, "round {round}: {declared:?}");
        assert_eq!(declared.taken, healthy.taken, "round {round}");
        assert_eq!(declared.ended[..FAILED], healthy.ended[..FAILED]);
    }
}

#[test]
fn a_planned_restart_on_a_host_that_declares_itself_failed_keeps_the_restarted_shard() {
    let config = Config::wave(1);
    for stalled in [13, 37, 69] {
        let script = vec![
            at(stalled, vec![OWNER], Action::Stall(FAILED), Some(400)),
            at(stalled + 1, Vec::new(), Action::Kill(FAILED), None),
        ];
        let seen = seen_under(&config, script);
        assert!(
            seen.ended[KEPT].is_empty() && seen.ended[BESIDE].is_empty(),
            "the stall of round {stalled}: {seen:?}"
        );
        assert_eq!(seen.ended[FAILED].len(), 1, "{seen:?}");
        assert!(
            seen.nominated.is_empty() && seen.taken.is_empty(),
            "{seen:?}"
        );
    }
}

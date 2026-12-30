use super::*;
use crate::failover::report::alarm_tests::Input;
use crate::failover::rollout::{Reason, State};

const H0: u64 = 1001;
const H5: u64 = 1006;
const S3: u32 = hosts::HANDED as u32 + 1;

fn played(config: &Config, draining: &[u64], held: Option<(u64, Option<u64>)>) -> Report {
    traced(config, draining, held).0
}

fn traced(
    config: &Config,
    draining: &[u64],
    held: Option<(u64, Option<u64>)>,
) -> (Report, Vec<waves::RefusedCommand>) {
    refuse_armed_controls();
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
    fleet.draining = draining.to_vec();
    fleet.zone_hold = held;
    fleet.alarms.scripted = true;
    let refused = fleet.waves.refused.clone();
    let _guards = super::guards(config);
    let report = fleet.play_script(draws).expect("a run inside the limits");
    let refused = refused.take();
    let log = &report.alarm_log;
    let sealed = (log.unsealed, log.unsealable);
    assert_eq!(sealed, (0, 0), "the writers seal every record");
    let unread = alarms::inputs(log).1;
    assert_eq!(unread, 0, "the readers accept every sealed record");
    (report, refused)
}

fn failed_rules(report: &Report) -> Vec<&'static str> {
    report.failures().filter_map(Verdict::rule).collect()
}

fn first_admission(report: &Report, zone: u16) -> Option<u64> {
    let mut admitted = report.waves.admitted.iter();
    let first = admitted.find(|(_, of, ..)| *of == zone);
    first.map(|&(round, ..)| round)
}

#[derive(Debug)]
struct Published {
    gate: (String, String),
    operator: bool,
    needs_standby: u64,
    rows: Vec<(u64, String)>,
}

fn published(report: &Report) -> Vec<Published> {
    let (inputs, _) = alarms::inputs(&report.alarm_log);
    let text = |value: &serde_json::Value| value.as_str().expect("a label").to_owned();
    let mut statuses = Vec::new();
    for input in &inputs {
        let Input::Record { source, view, .. } = input else {
            continue;
        };
        if *source != "status" {
            continue;
        }
        let zones = view["zones"].as_array().expect("a status's zones");
        for zone in zones.iter().filter(|zone| zone["zone"] == 1) {
            let rows = zone["rows"].as_array().expect("the exception rows");
            statuses.push(Published {
                gate: (text(&zone["gate"]["state"]), text(&zone["gate"]["reason"])),
                operator: zone["flags"]["operator"].as_bool().expect("a flag"),
                needs_standby: zone["needs"]["standby"].as_u64().expect("a count"),
                rows: (rows.iter())
                    .map(|row| {
                        (
                            row["shard"].as_u64().expect("a shard"),
                            text(&row["standby"]),
                        )
                    })
                    .collect(),
            });
        }
    }
    statuses
}

fn gate_of(status: &Published) -> (&str, &str) {
    (status.gate.0.as_str(), status.gate.1.as_str())
}

fn last_state(report: &Report, zone: u16) -> Option<(State, Option<&str>)> {
    let last = (report.waves.states.iter()).rfind(|(_, of, ..)| *of == zone);
    last.map(|(_, _, state, reason)| (*state, reason.as_deref()))
}

fn handed_record(report: &Report) -> (u64, Option<u64>) {
    let (_, versions) = &report.evidence.histories[hosts::HANDED];
    let last = versions
        .last()
        .expect("a version of the handed shard's record");
    (last.owner.get(), last.standby.map(|host| host.get()))
}

#[test]
fn a_handoff_from_a_draining_host_is_refused_under_the_operator_s_hold_and_admitted_once_it_clears()
{
    for root in [1, 2, 3] {
        let config = Config::planned_handoff(root);
        let (report, refused) = traced(&config, &[H0], Some((5, Some(150))));
        let plain = played(&config, &[H0], None);
        assert_eq!(plain.credit(), Verdict::Pass, "root {root}");
        assert_eq!(report.credit(), plain.credit(), "root {root}");
        assert_eq!(failed_rules(&report), failed_rules(&plain), "root {root}");
        assert_eq!(waves::checked(&report), None, "root {root}");
        let log = &report.waves;
        assert_eq!(log.admitted, [(150, 1, H0, S3)], "root {root}");
        let under_hold = (State::Held, Some(Reason::OperatorHold));
        let refusals: Vec<Reason> = (refused.iter())
            .filter(|row| row.zone == 1 && row.round < 150 && row.outcome == under_hold)
            .map(|row| row.reason)
            .collect();
        assert!(
            !refusals.is_empty()
                && refusals
                    .iter()
                    .all(|reason| *reason == Reason::OperatorHold),
            "root {root}: {refused:?}"
        );
        let held = (log.states.iter()).any(|(round, zone, state, reason)| {
            let named = reason.as_deref() == Some("OperatorHold");
            *zone == 1 && *round < 150 && *state == State::Held && named
        });
        assert!(held, "root {root}: {:?}", log.states);
        let named = (published(&report).iter())
            .any(|status| gate_of(status) == ("held", "operator-hold") && status.operator);
        assert!(
            named,
            "root {root}: a status names the hold as the gate's reason"
        );
        let (owner, standby) = handed_record(&report);
        assert_eq!(owner, H5, "root {root}");
        assert!(
            standby.is_some_and(|host| host != H0),
            "root {root}: {standby:?}"
        );
        assert_eq!(last_state(&report, 1), Some((State::Idle, Some("NoWave"))));
    }
}

#[test]
fn control_a_write_planted_behind_the_settle_fails_the_plain_handoff_from_a_draining_host() {
    let config = Config::planned_handoff(1).hostile(Plant::SettledWrite, 0);
    let plain = played(&config, &[H0], None);
    assert!(plain.planted, "the plant's write committed");
    let fixpoint = "a settled zone's loop made a store write or a mutating call";
    let failed = Verdict::Fail(fixpoint, "1 writes, 0 calls".into());
    assert_eq!(plain.credit(), failed, "{}", plain.summary());
}

#[test]
fn a_wave_admits_no_restart_under_the_operator_s_hold_and_runs_to_done_once_it_clears() {
    let plain = run_shared(&Config::wave(1)).expect("a run inside the limits");
    let held = played(&Config::wave(1), &[], Some((5, Some(200))));
    assert_eq!(held.credit(), Verdict::Pass, "{}", held.summary());
    let restarts = |report: &Report, zone: u16| -> Vec<(u64, u32)> {
        let admitted = (report.waves.admitted.iter()).filter(|(_, of, ..)| *of == zone);
        admitted.map(|&(_, _, host, shard)| (host, shard)).collect()
    };
    for zone in [1, 2] {
        assert!(!restarts(&plain, zone).is_empty(), "zone {zone}");
        assert_eq!(restarts(&held, zone), restarts(&plain, zone), "zone {zone}");
        let started = |report: &Report| {
            let mut colors = report.waves.colors.iter();
            let first = colors.find(|(_, of, _)| *of == zone);
            first.map(|&(round, ..)| round)
        };
        assert_eq!(started(&held), started(&plain), "zone {zone}");
        let before = first_admission(&plain, zone);
        assert!(before.is_some_and(|round| round < 200), "zone {zone}");
        assert_eq!(first_admission(&held, zone), Some(200), "zone {zone}");
        let held_by_operator = (held.waves.states.iter()).any(|(round, of, state, reason)| {
            let named = reason.as_deref() == Some("OperatorHold");
            *of == zone && *round < 200 && *state == State::Held && named
        });
        assert!(held_by_operator, "zone {zone}: {:?}", held.waves.states);
    }
    let sealed = (published(&held).iter())
        .any(|status| gate_of(status) == ("held", "operator-hold") && status.operator);
    assert!(
        sealed,
        "a sealed status names the hold as the gate's reason"
    );
    assert_eq!(waves::checked(&held), None);
    assert_eq!(held.waves.admitted.len(), plain.waves.admitted.len());
    let rounds = |report: &Report| -> Vec<u64> {
        (report.waves.admitted.iter())
            .map(|&(round, ..)| round)
            .collect()
    };
    assert!(
        rounds(&plain)[0] < 200,
        "the plain wave admits inside the span"
    );
    assert!(
        rounds(&held).iter().all(|round| *round >= 200),
        "{:?}",
        rounds(&held)
    );
    for zone in [1, 2] {
        assert_eq!(
            last_state(&held, zone),
            Some((State::Done, Some("HitsUnread"))),
            "zone {zone}"
        );
    }
}

#[test]
fn a_hold_set_behind_a_sent_handoff_leaves_its_shard_without_a_standby_and_the_status_names_it() {
    let report = played(&Config::planned_handoff(1), &[H0], Some((23, Some(300))));
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let [transfer] = report.waves.transfers[..] else {
        panic!("one admitted transfer: {:?}", report.waves);
    };
    assert!(
        transfer.handed.is_some_and(|round| round < 23),
        "{transfer:?}"
    );
    assert!(transfer.stopped.is_some(), "{transfer:?}");
    let residual = |status: &Published, label: &str| {
        let row = (S3 as u64, label.to_owned());
        status.operator && status.needs_standby == 1 && status.rows.contains(&row)
    };
    let statuses = published(&report);
    let named = (statuses.iter())
        .any(|status| gate_of(status) == ("held", "operator-hold") && residual(status, "within"));
    assert!(named, "{statuses:?}");
    let (owner, standby) = handed_record(&report);
    assert_eq!(owner, H5);
    assert!(standby.is_some_and(|host| host != H0), "{standby:?}");
    let cleared = 300..=300 + 4 * reconcile::TICK_ROUNDS;
    let named: Vec<(u64, u64)> = (report.recon.designations.iter())
        .filter(|named| named.shard == S3)
        .map(|named| (named.host, named.round))
        .collect();
    let [(host, round)] = named[..] else {
        panic!("one designation of the moved shard: {named:?}");
    };
    assert_eq!(Some(host), standby);
    assert!(
        cleared.contains(&round),
        "a designation within four ticks of the clear: {named:?}"
    );
    assert_eq!(last_state(&report, 1), Some((State::Idle, Some("NoWave"))));

    let kept = played(&Config::planned_handoff(1), &[H0], Some((23, None)));
    assert_eq!(kept.credit().rule(), Some(oracles::UNSETTLED));
    assert_eq!(
        failed_rules(&kept),
        [oracles::UNSETTLED],
        "{}",
        kept.summary()
    );
    assert_eq!(waves::checked(&kept), None);
    assert_eq!(handed_record(&kept), (H5, None));
    let halted = Some((State::Halted, Some("ProgressUnverified")));
    assert_eq!(last_state(&kept, 1), halted);
    let statuses = published(&kept);
    let last = statuses.last().expect("a published status");
    assert_eq!(gate_of(last), ("halted", "progress-unverified"));
    assert!(residual(last, "past"), "{last:?}");
}

#[test]
fn a_zone_whose_hosts_stop_and_return_under_the_operator_s_hold_restarts_each_shard_in_place() {
    let plain = run_shared(&Config::zone_loss(1)).expect("a run inside the limits");
    let held = played(&Config::zone_loss(1), &[], Some((1, None)));
    assert_eq!(held.credit(), Verdict::Pass, "{}", held.summary());
    let recovered = |report: &Report| -> Vec<Vec<(u64, crate::oracle::Tenure)>> {
        let of = |shard: &ShardReport| {
            let recoveries = shard.recoveries.iter();
            recoveries
                .map(|recovery| (recovery.host.get(), recovery.tenure))
                .collect()
        };
        report.shards.iter().map(of).collect()
    };
    assert_eq!(recovered(&held), recovered(&plain));
    assert_eq!((held.takeovers, held.crashes), (0, 6));
    for (shard, recoveries) in recovered(&held).iter().take(6).enumerate() {
        let [(boot, _), (again, _)] = recoveries[..] else {
            panic!("shard {}: {recoveries:?}", shard + 1);
        };
        assert_eq!(boot, again, "shard {}", shard + 1);
    }
    let statuses = published(&held);
    assert!(statuses.len() > 2 && statuses[1..].iter().all(|status| status.operator));
}

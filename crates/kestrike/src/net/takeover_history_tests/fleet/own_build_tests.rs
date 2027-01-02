use super::*;
use crate::failover::report::alarm_tests::Input;
use crate::failover::rollout::tests::{Plant as GatePlant, with_plant};
use crate::failover::rollout::{Detail, Family, Reason, State};

const READ: u16 = crate::failover::report::READS.1;
const UNREAD: u16 = READ + 1;
const ROOTS: [u64; 3] = [1, 2, 3];
const ZONES: [u16; 2] = [1, 2];

const RESTARTED: &str =
    "a host was restarted onto a build whose reports the reconciler cannot read";
const UNREAD_REPORTS: &str = "the loop refused a restarted host's reports for their schema";
const HALTED: &str = "the wave halted with its canary unverified";

/// A hand-built run of `config` whose hosts seal reports of schema `sealing`. A `plant` of the rollout gate is armed
/// around the played script alone: behind the two reads that the guard makes of the calling thread, as a run arms a
/// listed plant from its configuration.
fn played(config: &Config, sealing: u16, plant: Option<GatePlant>) -> Report {
    refuse_armed_controls();
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
    fleet.sealing = Some(sealing);
    fleet.alarms.scripted = true;
    let _guards = super::guards(config);
    let play = || fleet.play_script(draws).expect("a run inside the limits");
    match plant {
        Some(plant) => with_plant(plant, play),
        None => play(),
    }
}

fn schema_refusals(report: &Report, zone: u16) -> u64 {
    let (inputs, _) = alarms::inputs(&report.alarm_log);
    let mut last = None;
    for input in &inputs {
        let Input::Record { source, view, .. } = input else {
            continue;
        };
        if *source != "status" {
            continue;
        }
        let zones = view["zones"].as_array().expect("a status's zones");
        for part in zones.iter().filter(|part| part["zone"] == zone) {
            last = part["events"]["refused"]["schema"].as_u64();
        }
    }
    last.expect("a sealed status of the zone")
}

fn last_state(report: &Report, zone: u16) -> (State, Option<&str>) {
    let last = (report.waves.states.iter()).rfind(|(_, of, ..)| *of == zone);
    let (_, _, state, reason) = last.expect("a state of the zone's gate");
    (*state, reason.as_deref())
}

fn unread_wave_failures(root: u64, plant: Option<GatePlant>) -> Vec<&'static str> {
    let report = played(&Config::wave(root), UNREAD, plant);
    let mut failures = Vec::new();
    if !report.waves.restarted.is_empty() || report.waves.resealed > 0 {
        failures.push(RESTARTED);
    }
    if ZONES.iter().any(|zone| schema_refusals(&report, *zone) > 0) {
        failures.push(UNREAD_REPORTS);
    }
    let halted = (State::Halted, Some("ProgressUnverified"));
    if ZONES
        .iter()
        .any(|zone| last_state(&report, *zone) == halted)
    {
        failures.push(HALTED);
    }
    failures
}

#[test]
fn a_wave_toward_a_target_whose_reports_the_reconciler_cannot_read_restarts_no_host() {
    for root in ROOTS {
        assert_eq!(unread_wave_failures(root, None), [""; 0], "root {root}");
        let report = played(&Config::wave(root), UNREAD, None);
        let log = &report.waves;
        assert_eq!(log.admitted, [], "root {root}");
        let family = Family::Report;
        let detail = Some(Detail::OwnReads { family });
        let mut refused: Vec<_> = (log.refusals.iter())
            .map(|&(_, zone, reason, detail)| (zone, reason, detail))
            .collect();
        refused.sort_by_key(|&(zone, ..)| zone);
        let expected = ZONES.map(|zone| (zone, Reason::Incompatible, detail));
        assert_eq!(refused, expected, "root {root}");
        for zone in ZONES {
            let idle = (State::Idle, Some("NoWave"));
            assert_eq!(last_state(&report, zone), idle, "root {root}");
        }
        assert_eq!(report.credit().rule(), None, "{}", report.summary());
    }
}

#[test]
fn control_own_build_unread_restarts_a_canary_whose_reports_the_loop_refuses_until_the_wave_halts()
{
    for root in ROOTS {
        let failures = unread_wave_failures(root, Some(GatePlant::OwnBuildUnread));
        assert_eq!(failures, [RESTARTED, UNREAD_REPORTS, HALTED], "root {root}");
    }
}

/// The control's run with the same plant armed by the caller around it, where [`played`] arms it behind its guard
/// call: the guard refuses the caller by the words of the rollout gate's entry, and the run plays no script.
#[test]
fn a_caller_that_arms_the_own_build_plant_around_the_run_is_refused_by_the_guard() {
    let run = || unread_wave_failures(ROOTS[0], None);
    let refused = with_plant(GatePlant::OwnBuildUnread, || std::panic::catch_unwind(run))
        .map_err(|refusal| refusal.downcast_ref::<String>().cloned());
    let named = Err(Some("a rollout gate plant is armed: true".to_owned()));
    assert_eq!(refused, named);
}

#[test]
fn a_wave_toward_a_target_that_seals_the_higher_schema_the_reconciler_reads_runs_to_done() {
    for root in ROOTS {
        let config = Config::wave(root);
        let plain = run_shared(&config).expect("a run inside the limits");
        let report = played(&config, READ, None);
        assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
        let log = &report.waves;
        assert!(log.resealed > 0, "root {root}");
        assert_eq!(log.refusals, [], "root {root}");
        let restarts = |report: &Report| -> Vec<(u16, u64, u32)> {
            let restarted = report.waves.restarted.iter();
            restarted
                .map(|&(zone, host, shard, _)| (zone, host, shard))
                .collect()
        };
        assert!(!restarts(&plain).is_empty(), "root {root}");
        assert_eq!(restarts(&report), restarts(&plain), "root {root}");
        for &(zone, host, ..) in &log.restarted {
            let held = log.schemas.contains(&(zone, host, READ));
            assert!(
                held,
                "root {root}: host {host} of zone {zone}: {:?}",
                log.schemas
            );
        }
        let plainly = &plain.waves.schemas;
        let sealed = crate::failover::report::SCHEMA;
        assert!(plainly.iter().all(|row| row.2 == sealed), "{plainly:?}");
        for zone in ZONES {
            assert_eq!(schema_refusals(&report, zone), 0, "root {root}");
            assert_eq!(
                last_state(&report, zone),
                (State::Done, Some("HitsUnread")),
                "root {root}"
            );
        }
    }
}

use std::cell::Cell;
use std::collections::BTreeMap;

use super::alarms;
use super::faults::{Action, Episode, Faults, Trigger};
use super::hosts;
use super::*;
use crate::failover::report::alarm_tests::Input;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeCondition, VolumeStatus};

thread_local! {
    static LISTED: Cell<bool> = const { Cell::new(false) };
    static UNREPORTED: Cell<Option<usize>> = const { Cell::new(None) };
    static PLANE_ANSWERS: Cell<bool> = const { Cell::new(false) };
    static PEERS: Cell<bool> = const { Cell::new(false) };
}

/// Whether the case withholds `member`'s sealed reports from the alarm log and the zone double.
pub(super) fn unreported(member: usize) -> bool {
    UNREPORTED.with(Cell::get) == Some(member)
}

/// Whether a listing call answers inside its holder's outage window.
pub(super) fn plane_answers() -> bool {
    PLANE_ANSWERS.with(Cell::get)
}

/// Whether the fleet hands a peer read time of a host's agent to the serving tenure it addresses.
pub(super) fn peers_delivered() -> bool {
    PEERS.with(Cell::get)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Store {
    Answered,
    OutAtListing,
    OutAtNaming,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Case {
    store: Store,
    reported: bool,
    plane: bool,
    peers: bool,
    idle: u64,
    rounds: u64,
    /// The rounds after which the listing reads `in-use` and `ok` again.
    flap: Option<u64>,
    arm: Option<u32>,
}

const BASE: Case = Case {
    store: Store::Answered,
    reported: true,
    plane: false,
    peers: false,
    idle: 0,
    rounds: 600,
    flap: None,
    arm: None,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Get {
    sent: u64,
    settled: u64,
    outcome: &'static str,
}

#[derive(Debug, Default)]
struct Run {
    since: u64,
    generation: u64,
    opened: Option<u64>,
    created: Option<u64>,
    named: Option<u64>,
    flip: Option<u64>,
    gets: Vec<Get>,
    withheld: Option<u64>,
    ended: Option<(u64, String, String)>,
    torn: Option<u64>,
    displaced: String,
    serving_at_end: bool,
}

fn run(case: Case) -> (Run, Report) {
    LISTED.with(|listed| listed.set(false));
    PLANE_ANSWERS.with(|answers| answers.set(case.plane));
    PEERS.with(|peers| peers.set(case.peers));
    crate::host::duties::listed_loss::arm(case.arm);
    let config = Config::lost_alone(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let members = fleet.topology.members.len();
    let at = hosts::FAULTED;
    let member = fleet.cells[at].holder;
    UNREPORTED.with(|unreported| unreported.set((!case.reported).then_some(member)));
    let trigger: Option<fn(&Fleet<'_>) -> bool> = match case.store {
        Store::Answered => None,
        Store::OutAtListing => Some(|_| LISTED.with(Cell::get)),
        Store::OutAtNaming => {
            Some(|fleet| LISTED.with(Cell::get) && fleet.record_now(hosts::FAULTED).spare.is_some())
        }
    };
    let episodes = trigger.map(|trigger| Episode {
        trigger: Trigger::When(trigger),
        scope: vec![member],
        action: Action::Outage,
        heal: None,
    });
    fleet.faults = Faults::new(episodes.into_iter().collect(), members);
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut out = Run::default();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        assert_eq!(fleet.cells[at].holder, member);
        for _ in 0..case.idle {
            fleet.episodes(live, slots)?;
            fleet.turn(live);
        }
        let listing = |state, status| VolumeCondition { state, status };
        let (zone, volume) = (fleet.zone_of(at), fleet.cells[at].placement.volume);
        let double = fleet.double(zone).expect("the zone's double");
        double.volume(
            volume,
            listing(ListedVolumeState::Error, VolumeStatus::Impaired),
        );
        LISTED.with(|listed| listed.set(true));
        let since = fleet.round;
        out.since = since;
        out.generation = fleet.record_now(at).generation.get();
        let n = (fleet.cells[at].world.objects.first()).map(|object| object.n);
        let n = n.expect("a seeded object");
        let mut sent = None;
        for _ in 0..case.rounds {
            if case.flap == Some(fleet.round - since) {
                let double = fleet.double(zone).expect("the zone's double");
                double.volume(volume, listing(ListedVolumeState::InUse, VolumeStatus::Ok));
            }
            fleet.episodes(live, slots)?;
            let flying = fleet.flights.iter().any(|flight| flight.at == at);
            let ended = live[at].as_ref().is_none_or(super::awaits_teardown);
            if !flying && !ended {
                fleet.send(live, at, n, Purpose::Sweep);
                sent = Some(fleet.round - since);
            }
            let before = (fleet.swept, fleet.swept_missing);
            fleet.turn(live);
            let round = fleet.round - since;
            let flying = fleet.flights.iter().any(|flight| flight.at == at);
            if let Some(sent_at) = sent.filter(|_| !flying) {
                let outcome = match (fleet.swept > before.0, fleet.swept_missing > before.1) {
                    (true, _) => "bytes",
                    (false, true) => "missing",
                    (false, false) => "other",
                };
                out.gets.push(Get {
                    sent: sent_at,
                    settled: round,
                    outcome,
                });
                sent = None;
            }
            let record = fleet.record_now(at);
            let phase = fleet.receipt_now(at).map(|receipt| receipt.phase);
            if phase.is_some() {
                out.opened.get_or_insert(round);
            }
            if matches!(phase, Some(crate::failover::loss::Phase::Created(_))) {
                out.created.get_or_insert(round);
            }
            if record.spare.is_some() {
                out.named.get_or_insert(round);
            }
            if !fleet.store.0.borrow().flips.is_empty() {
                out.flip.get_or_insert(round);
            }
            match live[at].as_ref() {
                Some(serving) => {
                    let report = serving.owner.authority_report();
                    if report.withheld {
                        out.withheld.get_or_insert(round);
                    }
                    if let Some(exit) = &serving.duty_exit
                        && out.ended.is_none()
                    {
                        let cause = format!("{:?}", report.withdrawal);
                        out.ended = Some((round, format!("{exit:?}"), cause));
                    }
                }
                None => {
                    out.torn.get_or_insert(round);
                }
            }
        }
        let record = fleet.volume_record(volume);
        let record = record.expect("the listed volume's record");
        out.displaced = format!("{:?}", record.state);
        out.serving_at_end = live[at].as_ref().is_some_and(|serving| {
            serving.owner.authority_report().state == crate::failover::serving::State::Serving
        });
        Ok(())
    });
    crate::host::duties::listed_loss::arm(None);
    (out, ran.expect("a run inside the limits"))
}

/// One case's readings. A round field counts rounds from the flip's commit, or from the listing where the case has
/// no flip; a `us` field counts microseconds the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    /// The rounds from the listing to the receipt, the created volume, the named spare and the flip.
    steps: [Option<u64>; 4],
    /// GETs sent before the flip that returned the object's bytes.
    hits_before: usize,
    /// GETs sent at or after the flip that returned the object's bytes, and the round the last settled.
    hits: usize,
    last_hit: Option<i64>,
    misses: usize,
    first_miss: Option<i64>,
    others: usize,
    withheld: Option<i64>,
    ended: Option<(i64, String, String)>,
    serving_at_end: bool,
    displaced: String,
    /// The first sealed status whose zone part counts a stale pair: its time and the pair's age.
    stale_us: Option<(i64, u64)>,
    /// Each fired row with its severity and the time of its first firing.
    fired: BTreeMap<String, i64>,
    /// The owner host's reports the evaluator received at or after the flip.
    reports: u32,
    /// Those of its reports, from the listing to the flip and from the flip on, whose entry of the shard at the
    /// listed volume's generation reads serving with no refusal.
    serving_reports: (u32, u32),
    failed: Vec<&'static str>,
}

fn row(case: Case) -> Row {
    let (run, report) = run(case);
    let origin = run.flip.unwrap_or(0);
    let rel = |round: u64| round as i64 - origin as i64;
    let origin_us = (run.since + origin) * ROUND_US;
    let rel_us = |at_us: u64| at_us as i64 - origin_us as i64;
    let bytes = |get: &&Get| get.outcome == "bytes";
    let behind = |get: &&Get| get.sent >= origin;
    let hits: Vec<&Get> = run.gets.iter().filter(behind).filter(bytes).collect();
    let misses: Vec<&Get> = (run.gets.iter().filter(behind))
        .filter(|get| get.outcome == "missing")
        .collect();
    let catalog = crate::failover::report::alarm_tests::catalog();
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "{case:?}: a reader refused a sealed record");
    let mut fired: BTreeMap<String, i64> = BTreeMap::new();
    for one in alarms::fired(&catalog, &inputs) {
        let at = rel_us(one.at_us);
        let first = fired.entry(format!("{}/{}", one.row, one.severity));
        let first = first.or_insert(at);
        *first = (*first).min(at);
    }
    let owner = report.evidence.histories[hosts::FAULTED].1.last();
    let owner = owner.map(|record| record.owner.get());
    let (mut stale_us, mut reports, mut serving_reports) = (None, 0, (0, 0));
    let shard = u64::from(report.evidence.histories[hosts::FAULTED].0.get());
    let listed_us = run.since * ROUND_US;
    for input in &inputs {
        let Input::Record {
            at_us,
            source,
            view,
        } = input
        else {
            continue;
        };
        if *source == "report" {
            let own = view["writer"]["host"].as_u64() == owner;
            reports += u32::from(own && *at_us >= origin_us);
            let serves = |entry: &serde_json::Value| {
                entry["shard"].as_u64() == Some(shard)
                    && entry["tenure"]["g"].as_u64() == Some(run.generation)
                    && entry["serving"] == "serving"
                    && entry["refusal"].is_null()
            };
            let serving = own
                && view["entries"]
                    .as_array()
                    .is_some_and(|entries| entries.iter().any(serves));
            let flipped = run.flip.is_some() && *at_us >= origin_us;
            serving_reports.0 += u32::from(serving && !flipped && *at_us >= listed_us);
            serving_reports.1 += u32::from(serving && flipped);
            continue;
        }
        let zone = &view["zones"][0];
        if zone["stale_serving"].as_u64().unwrap_or(0) > 0 && stale_us.is_none() {
            let oldest = zone["stale_oldest_us"].as_u64().unwrap_or(0);
            stale_us = Some((rel_us(*at_us), oldest));
        }
    }
    let failed = (report.verdicts.named().into_iter())
        .filter(|(_, verdict)| matches!(verdict, Verdict::Fail(..)))
        .map(|(name, _)| name);
    Row {
        steps: [run.opened, run.created, run.named, run.flip],
        hits_before: run
            .gets
            .iter()
            .filter(|get| !behind(get))
            .filter(bytes)
            .count(),
        hits: hits.len(),
        last_hit: hits.last().map(|get| rel(get.settled)),
        misses: misses.len(),
        first_miss: misses.first().map(|get| rel(get.settled)),
        others: (run.gets.iter().filter(behind))
            .filter(|get| get.outcome == "other")
            .count(),
        withheld: run.withheld.map(rel),
        ended: run
            .ended
            .map(|(round, exit, cause)| (rel(round), exit, cause)),
        serving_at_end: run.serving_at_end,
        displaced: run.displaced,
        stale_us,
        fired,
        reports,
        serving_reports,
        failed: failed.collect(),
    }
}

fn printed(case: Case) -> Row {
    let row = row(case);
    println!("ROW {case:?} {row:?}");
    row
}

const OUT: Case = Case {
    store: Store::OutAtNaming,
    ..BASE
};

/// The fleet's fresh window: two report periods.
const FRESH_US: i64 = 2 * hosts::REPORT_ROUNDS as i64 * ROUND_US as i64;

#[test]
fn the_zone_loop_flips_a_listed_loss_beside_a_serving_tenure() {
    for idle in [0, 40] {
        let answered = printed(Case { idle, ..BASE });
        assert!(answered.steps[3].is_some(), "the loop flipped");
        assert!(answered.hits_before > 0, "the tenure served up to the flip");
        assert!(
            answered.serving_reports.0 > 0,
            "its host reported it serving up to the flip"
        );
        assert_eq!(answered.hits, 0);
        let (ended, exit, cause) = answered.ended.clone().expect("the displaced tenure's exit");
        assert_eq!(
            (exit.as_str(), cause.as_str()),
            ("Deposed", "Some(Flipped)")
        );
        assert!(
            (0..=3).contains(&ended),
            "{ended}: one view period is three rounds"
        );
        assert_eq!(answered.displaced, "Retired");
        assert!(!answered.fired.contains_key("stale-serving/page"));
        assert_eq!(answered.failed, ["volume kept", "settle or blocker"]);
    }
}

#[test]
fn a_tenure_whose_host_reads_no_record_serves_the_retired_volume_to_the_horizon() {
    let cases = [
        Case {
            store: Store::OutAtListing,
            ..BASE
        },
        OUT,
        Case { idle: 40, ..OUT },
        Case { plane: true, ..OUT },
    ];
    for case in cases {
        let row = printed(case);
        assert!(row.steps[3].is_some(), "{case:?}: the loop flipped");
        assert!(row.serving_at_end && row.ended.is_none(), "{case:?}");
        assert_eq!(row.serving_reports.1, row.reports, "{case:?}");
        assert!(
            row.hits >= 140 && row.misses == 0 && row.others == 0,
            "{case:?}"
        );
        assert_eq!(row.displaced, "Retired", "{case:?}");
        let (counted, oldest) = row.stale_us.expect("a counted stale pair");
        assert!(
            oldest as i64 > FRESH_US && counted <= FRESH_US + 400,
            "{case:?}"
        );
        assert_eq!(
            row.fired.get("stale-serving/page"),
            Some(&counted),
            "{case:?}"
        );
        assert!(row.fired["volume-lost/page"] < 0, "{case:?}");
        assert!(row.failed.contains(&"volume kept"), "{case:?}");
    }
}

#[test]
fn with_the_host_s_reports_withheld_no_row_names_the_serving_tenure() {
    let row = printed(Case {
        reported: false,
        ..OUT
    });
    assert!(row.steps[3].is_some() && row.serving_at_end && row.hits >= 140);
    assert_eq!(
        (row.stale_us, row.reports, row.serving_reports.1),
        (None, 0, 0)
    );
    let fired: Vec<&str> = row.fired.keys().map(String::as_str).collect();
    assert_eq!(fired, ["host-silent/ticket", "volume-lost/page"]);
}

#[test]
fn the_withhold_needs_a_peer_read_the_fleet_hands_to_no_tenure() {
    let long = Case {
        rounds: 56_000,
        ..OUT
    };
    let dropped = printed(long);
    assert!(dropped.serving_at_end && dropped.withheld.is_none() && dropped.misses == 0);
    let handed = printed(Case {
        peers: true,
        ..long
    });
    let withheld = handed.withheld.expect("a withheld tenure");
    let w = (crate::failover::withhold::W_US / ROUND_US) as i64;
    assert!((w - 100..w + 100).contains(&withheld), "{withheld}");
    assert!(
        handed.serving_at_end && handed.ended.is_none(),
        "{:?}",
        handed.ended
    );
    assert!(handed.misses > 0 && handed.hits < dropped.hits);
}

#[test]
fn a_run_of_error_listings_withdraws_the_tenure_where_its_listing_answers() {
    for run in [2, 1] {
        for idle in [0, 40] {
            let armed = Case {
                arm: Some(run),
                idle,
                ..BASE
            };
            let (present, answered) = (printed(Case { idle, ..BASE }), printed(armed));
            assert_eq!(answered.steps, present.steps, "run {run} idle {idle}");
            assert_eq!(answered.hits, 0, "run {run} idle {idle}");
            let through = Case {
                plane: true,
                arm: Some(run),
                idle,
                ..OUT
            };
            let (present, out) = (
                printed(Case {
                    arm: None,
                    ..through
                }),
                printed(through),
            );
            assert_eq!(out.steps, present.steps, "run {run} idle {idle}");
            let (ended, exit, cause) = out.ended.clone().expect("the tenure's exit");
            assert_eq!(
                (exit.as_str(), cause.as_str()),
                ("Rerun(Withdrawn)", "Some(Unheld)")
            );
            // One listing period is five views of three rounds.
            assert!(
                ended <= 15 * i64::from(run),
                "run {run} idle {idle}: {ended}"
            );
            assert!(
                out.hits <= 8 && out.hits < present.hits,
                "run {run} idle {idle}"
            );
            assert!(!out.serving_at_end && !out.fired.contains_key("stale-serving/page"));
        }
    }
}

#[test]
fn the_armed_run_changes_no_row_whose_listing_fails_or_flaps() {
    let unlisted = Case {
        store: Store::OutAtListing,
        ..BASE
    };
    assert_eq!(
        printed(Case {
            arm: Some(1),
            ..unlisted
        }),
        printed(unlisted)
    );
    for arm in [None, Some(2)] {
        let flapped = printed(Case {
            flap: Some(8),
            idle: 40,
            arm,
            ..BASE
        });
        assert_eq!(
            flapped.steps[3], None,
            "{arm:?}: no flip behind a listing that recovered"
        );
        assert!(flapped.serving_at_end && flapped.ended.is_none(), "{arm:?}");
    }
    let once = printed(Case {
        flap: Some(8),
        idle: 40,
        arm: Some(1),
        ..BASE
    });
    assert_eq!(once.steps[3], None);
    assert!(
        !once.serving_at_end,
        "one `error` listing withdraws under a run of one"
    );
}

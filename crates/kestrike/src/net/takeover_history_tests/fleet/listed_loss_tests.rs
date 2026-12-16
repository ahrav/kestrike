use std::cell::Cell;
use std::collections::BTreeMap;

use super::alarms;
use super::faults::{Action, Episode, Faults, Trigger};
use super::hosts;
use super::*;
use crate::failover::report::alarm_tests::Input;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeCondition, VolumeStatus};
use crate::failover::zone_loop::observe::{CONTEST_LOSS, CONTESTED, Contest};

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

/// What the case does to the faulted shard's volume at the listing's round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loss {
    /// The zone double lists the volume in state `error`; the device serves and the tenure stays live.
    Listed,
    /// The fleet's own loss (`Fleet::fail_volume`): the listing reads `error`, the device answers no command and
    /// the tenure drops.
    Device,
    /// That loss, and the owner's host crashes in the same round.
    Host,
    /// The listing reads `error` and the live tenure's device completes no further command; the tenure stays.
    Halted,
    /// The listing reads `error` and the live tenure's device refuses every further submit; the tenure stays.
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Case {
    loss: Loss,
    store: Store,
    reported: bool,
    plane: bool,
    peers: bool,
    idle: u64,
    /// Whether the tenure takes one GET at a time through the idle rounds as well, so the listing meets a tenure
    /// whose reads have completed all along.
    busy: bool,
    rounds: u64,
    /// The rounds after which the listing reads `in-use` and `ok` again.
    flap: Option<u64>,
    /// The rounds from the listing in which the case sends the tenure no GET.
    quiet: u64,
    /// The arm of the loop's LOSS-CONTESTED rule for the case.
    contest: Contest,
}

const BASE: Case = Case {
    loss: Loss::Listed,
    store: Store::Answered,
    reported: true,
    plane: false,
    peers: false,
    idle: 0,
    busy: false,
    rounds: 600,
    flap: None,
    quiet: 0,
    contest: Contest::Clear,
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
    contested: [u32; 4],
    /// The shard record's owner at the listing.
    owner: u64,
}

fn run(case: Case) -> (Run, Report) {
    LISTED.with(|listed| listed.set(false));
    PLANE_ANSWERS.with(|answers| answers.set(case.plane));
    PEERS.with(|peers| peers.set(case.peers));
    CONTEST_LOSS.set(case.contest);
    CONTESTED.set([0; 4]);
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
    let episode = |trigger, action| Episode {
        trigger: Trigger::When(trigger),
        scope: vec![member],
        action,
        heal: None,
    };
    let outage = trigger.map(|trigger| episode(trigger, Action::Outage));
    let crash = (case.loss == Loss::Host).then(|| {
        let listed: fn(&Fleet<'_>) -> bool = |_| LISTED.with(Cell::get);
        episode(listed, Action::Crash)
    });
    fleet.faults = Faults::new(outage.into_iter().chain(crash).collect(), members);
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut out = Run::default();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        assert_eq!(fleet.cells[at].holder, member);
        let n = (fleet.cells[at].world.objects.first()).map(|object| object.n);
        let n = n.expect("a seeded object");
        for _ in 0..case.idle {
            fleet.episodes(live, slots)?;
            let flying = fleet.flights.iter().any(|flight| flight.at == at);
            if case.busy && !flying {
                fleet.send(live, at, n, Purpose::Sweep);
            }
            fleet.turn(live);
        }
        let listing = |state, status| VolumeCondition { state, status };
        let (zone, volume) = (fleet.zone_of(at), fleet.cells[at].placement.volume);
        match case.loss {
            Loss::Listed => {
                let double = fleet.double(zone).expect("the zone's double");
                double.volume(
                    volume,
                    listing(ListedVolumeState::Error, VolumeStatus::Impaired),
                );
            }
            Loss::Device | Loss::Host => {
                fleet.fail_volume(live, slots, at, super::volumes::Device::Lost)?;
            }
            Loss::Halted | Loss::Gone => {
                let double = fleet.double(zone).expect("the zone's double");
                double.volume(
                    volume,
                    listing(ListedVolumeState::Error, VolumeStatus::Impaired),
                );
                let serving = live[at].as_ref().expect("a live tenure");
                match case.loss {
                    Loss::Halted => serving.control.set_halted(true),
                    _ => serving.control.set_gone(),
                }
            }
        }
        LISTED.with(|listed| listed.set(true));
        let since = fleet.round;
        out.since = since;
        out.owner = fleet.record_now(at).owner.get();
        let mut sent = None;
        for _ in 0..case.rounds {
            if case.flap == Some(fleet.round - since) {
                let double = fleet.double(zone).expect("the zone's double");
                double.volume(volume, listing(ListedVolumeState::InUse, VolumeStatus::Ok));
            }
            fleet.episodes(live, slots)?;
            let flying = fleet.flights.iter().any(|flight| flight.at == at);
            let ended = live[at].as_ref().is_none_or(super::awaits_teardown);
            if !flying && !ended && fleet.round - since >= case.quiet {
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
        out.contested = CONTESTED.get();
        CONTEST_LOSS.set(Contest::Clear);
        Ok(())
    });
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
    /// The loop's complete judgements of the lost volume: those the plan admitted with LOSS-CONTESTED clear, those
    /// of them beside the owner's fresh report that read the shard served, those of them behind a rise of the
    /// owner's completed reads within the fresh window, and those the armed rule restarted.
    contested: [u32; 4],
    /// Whether the shard record at the horizon names another owner host than at the listing.
    moved: bool,
    /// The run's last sealed status: the class of the faulted shard's exception row, `served` with no row, and
    /// each blocker the zone part counts.
    status: (String, Vec<String>),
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
    let shard = u64::from(report.evidence.histories[hosts::FAULTED].0.get());
    let (mut stale_us, mut reports) = (None, 0);
    let mut status = (String::new(), Vec::new());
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
            continue;
        }
        let zone = &view["zones"][0];
        let rows = zone["rows"].as_array().into_iter().flatten();
        let class = rows
            .filter(|row| row["shard"].as_u64() == Some(shard))
            .find_map(|row| row["class"].as_str());
        let blockers = zone["blockers"].as_object().into_iter().flatten();
        status = (
            class.unwrap_or("served").to_owned(),
            blockers
                .filter(|(_, count)| count.as_u64().unwrap_or(0) > 0)
                .map(|(name, _)| name.clone())
                .collect(),
        );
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
        contested: run.contested,
        moved: owner != Some(run.owner),
        status,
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
    assert_eq!((row.stale_us, row.reports), (None, 0));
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

const ARMS: [Contest; 3] = [Contest::Served, Contest::Reading, Contest::Known];

/// A warmed loop beside a tenure whose reads completed through the 40 rounds before the listing.
const BUSY: Case = Case {
    idle: 40,
    busy: true,
    ..BASE
};

/// LOSS-CONTESTED on the rows above, under each arm: while the owner's fresh report reads the shard served, and
/// under the reading arm its completed reads rise, the loop opens no receipt and flips nothing, the one tenure
/// serves the active volume, and the status reads the loss unconfirmed.
#[test]
fn a_contested_loss_admits_no_replacement_step_while_the_owner_reports_the_shard_served() {
    let out = Case {
        store: Store::OutAtListing,
        ..BUSY
    };
    let cases = [BUSY, out, Case { plane: true, ..out }];
    for case in cases {
        let present = printed(case);
        assert_eq!(present.steps[3], Some(13), "{case:?}");
        assert!(
            !present.moved,
            "{case:?}: the flip keeps the shard on its host"
        );
        assert_eq!(
            present.contested,
            [6, 6, 6, 0],
            "{case:?}: every admitted judgement stood beside a serving owner whose reads rose"
        );
        for contest in ARMS {
            let case = Case { contest, ..case };
            let row = printed(case);
            assert_eq!(row.steps, [None; 4], "{case:?}");
            assert!(row.contested[0] == 0 && row.contested[3] > 290, "{case:?}");
            assert!(row.serving_at_end && row.ended.is_none(), "{case:?}");
            assert!(row.hits == 150 && row.misses + row.others == 0, "{case:?}");
            assert_eq!(row.displaced, "Active", "{case:?}");
            assert_eq!(row.status.0, "blocked", "{case:?}");
            assert_eq!(row.status.1, ["loss-unconfirmed"], "{case:?}");
            assert!(row.fired.contains_key("volume-lost/page"), "{case:?}");
            assert!(row.fired.contains_key("shard-blocked/ticket"), "{case:?}");
            assert!(!row.fired.contains_key("stale-serving/page"), "{case:?}");
            assert_eq!(row.failed, ["settle or blocker"], "{case:?}");
        }
    }
}

/// The same rule on a loop still in its warm-up, whose listing meets a tenure that took no GET before it. Of the
/// 15 judgements of the present form whose run reached the loss run, 11 stand beside the owner's fresh report.
/// Under each arm no step follows.
#[test]
fn a_contested_loss_holds_through_a_loop_s_warm_up() {
    for store in [Store::Answered, Store::OutAtListing] {
        let case = Case { store, ..BASE };
        let present = printed(case);
        assert_eq!(present.steps[3], Some(31), "{case:?}");
        assert_eq!(present.contested, [15, 11, 11, 0], "{case:?}");
        for contest in ARMS {
            let row = printed(Case { contest, ..case });
            assert_eq!(row.steps, [None; 4], "{case:?} {contest:?}");
            assert!(
                row.serving_at_end && row.hits == 150,
                "{case:?} {contest:?}"
            );
        }
    }
}

/// The rule reads reports. With the owner host's reports withheld from the listing on, the present form in a
/// warmed loop starts the replacement on the owner's host while that host reads live and then waits for it. In a
/// loop in warm-up the run completes once the host reads other than live, and the present form replaces through
/// another host and flips beside the serving tenure. The served and the reading arm hold while the host reads
/// live and then take that second course. The known arm holds while the host reads other than lost.
#[test]
fn a_contested_loss_reads_the_reports_the_loop_holds() {
    let silent = Case {
        store: Store::OutAtListing,
        reported: false,
        ..BASE
    };
    let cold = printed(silent);
    assert_eq!(cold.steps[3], Some(31));
    assert!(
        cold.contested[0] > 0 && cold.contested[1] == 0,
        "no admitted judgement held a fresh report"
    );
    assert!(cold.moved && cold.serving_at_end && cold.hits > 100);
    let case = Case {
        idle: 40,
        busy: true,
        ..silent
    };
    let present = printed(Case {
        rounds: 3_000,
        ..case
    });
    assert_eq!(present.steps, [Some(3), Some(5), Some(11), None]);
    assert!(present.serving_at_end && present.hits == 750 && !present.moved);
    for contest in [Contest::Served, Contest::Reading] {
        let row = printed(Case { contest, ..case });
        assert_eq!(row.steps[3], Some(25), "{contest:?}");
        assert!(
            row.moved && row.serving_at_end && row.hits > 100,
            "{contest:?}"
        );
        assert_eq!(row.displaced, "Retired", "{contest:?}");
    }
    let known = printed(Case {
        contest: Contest::Known,
        ..case
    });
    assert_eq!(known.steps, [None; 4]);
    assert!(known.serving_at_end && known.hits == 150 && !known.moved);
    assert_eq!(known.displaced, "Active");
}

/// The rule's cost on a loss the fleet injects: the device answers no command and the tenure drops, with the
/// owner's host up or crashed in the same round. With the host up the flip waits for the first report sealed
/// behind the loss. A crashed host reads in conflict, which the served and the reading arm do not contest; the
/// known arm holds until that host reads lost.
#[test]
fn a_contested_loss_delays_a_true_loss_s_flip_until_the_owner_s_report_changes() {
    for (loss, delay) in [(Loss::Device, 6), (Loss::Host, 0)] {
        for idle in [0, 40] {
            let case = Case { loss, idle, ..BASE };
            let was = printed(case).steps[3].expect("the present form's flip");
            for contest in [Contest::Served, Contest::Reading] {
                let row = printed(Case { contest, ..case });
                let flip = row.steps[3].expect("the armed form's flip");
                assert_eq!(flip, was + delay, "{case:?} {contest:?}");
                assert_eq!(row.displaced, "Retired", "{case:?} {contest:?}");
            }
            let known = printed(Case {
                contest: Contest::Known,
                rounds: 3_000,
                ..case
            });
            let flip = known.steps[3].expect("the known arm's flip");
            assert!(flip >= was + delay, "{case:?}: {flip} against {was}");
        }
    }
}

/// A listing that reads `error` for 8 rounds and recovers: the present form opens a receipt and creates a volume
/// for a shard it never flips, and the armed forms open none.
#[test]
fn a_contested_loss_opens_no_receipt_on_a_listing_that_recovers() {
    let case = Case {
        flap: Some(8),
        ..BUSY
    };
    let present = printed(case);
    assert!(present.steps[1].is_some() && present.steps[3].is_none());
    assert_eq!(present.failed, ["volume kept"]);
    for contest in ARMS {
        let row = printed(Case { contest, ..case });
        assert_eq!(row.steps, [None; 4], "{contest:?}");
        assert!(row.serving_at_end && row.hits == 150, "{contest:?}");
        assert_eq!(row.failed, [""; 0], "{contest:?}");
    }
}

/// A device that stops under a tenure the harness leaves alive. A halted device completes no command while the
/// tenure's Reports certify, so the tenure's report reads the shard served with no refusal to the horizon: the
/// served arm never flips, and the reading arm flips once the last rise of the completed reads is older than the
/// fresh window. A device that refuses every submit ends the tenure in its next turn under every form.
#[test]
fn a_contested_loss_reads_a_stopped_device_by_the_owner_s_completed_reads() {
    let fresh = 2 * hosts::REPORT_ROUNDS;
    for loss in [Loss::Halted, Loss::Gone] {
        let case = Case { loss, ..BUSY };
        let present = printed(case);
        let was = present.steps[3].expect("the present form's flip");
        assert_eq!(present.hits, 0, "{loss:?}");
        let served = printed(Case {
            contest: Contest::Served,
            ..case
        });
        let reading = printed(Case {
            contest: Contest::Reading,
            ..case
        });
        let known = printed(Case {
            contest: Contest::Known,
            ..case
        });
        match loss {
            Loss::Halted => {
                for row in [served, known] {
                    assert_eq!(row.steps, [None; 4]);
                    assert!(row.serving_at_end && row.hits == 0);
                    assert_eq!(row.status.1, ["loss-unconfirmed"]);
                }
                let flip = reading.steps[3].expect("the reading arm's flip");
                assert!(
                    (was + fresh..=was + fresh + hosts::REPORT_ROUNDS).contains(&flip),
                    "{flip} against {was}"
                );
            }
            _ => {
                for row in [served, reading, known] {
                    let flip = row.steps[3].expect("an armed form's flip");
                    assert!((was..=was + fresh).contains(&flip), "{flip} against {was}");
                }
            }
        }
    }
}

/// A tenure that takes no GET shows no completed read. The served arm holds its loss; the reading arm contests
/// nothing for it, and the flip commits beside it as in the present form.
#[test]
fn a_contested_loss_of_a_tenure_with_no_reads_flips_under_the_reading_arm() {
    for store in [Store::Answered, Store::OutAtListing] {
        let case = Case {
            store,
            idle: 40,
            quiet: 100,
            ..BASE
        };
        let present = printed(case);
        assert_eq!(present.steps[3], Some(13), "{store:?}");
        let served = printed(Case {
            contest: Contest::Served,
            ..case
        });
        assert_eq!(served.steps, [None; 4], "{store:?}");
        let known = printed(Case {
            contest: Contest::Known,
            ..case
        });
        assert_eq!(known.steps, [None; 4], "{store:?}");
        let reading = printed(Case {
            contest: Contest::Reading,
            ..case
        });
        assert_eq!(reading.steps, present.steps, "{store:?}");
        assert_eq!(reading.hits, present.hits, "{store:?}");
        if store == Store::OutAtListing {
            assert!(reading.serving_at_end && reading.hits > 100);
            assert_eq!(reading.displaced, "Retired");
        }
    }
}

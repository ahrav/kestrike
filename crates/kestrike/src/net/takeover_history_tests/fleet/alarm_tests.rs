//! The fleet's alarm oracle on its scenarios and its controls: a clean and two fault scenarios fire their expected
//! rows, a catalog without an expected row fails the oracle by its rule text, and every status the oracle reads is a
//! reconciler tick's sealed part. A run that sealed nothing reads not run, a scenario with no stated set reads not
//! judged, and the fleet verdict over such a scenario reads incomplete. The scheduled case judges every scenario.

use super::super::cycles::Verdict;
use super::alarms::{self, AlarmLog, Expected, Source};
use super::hosts::{self, Scenario};
use super::*;
use crate::failover::report::alarm_tests::{Input, at, catalog, window_of};
use crate::failover::report::{Gauge, VolumeEntry};
use std::collections::BTreeSet;

/// The shipped catalog with row `id` removed.
fn without(id: &str) -> serde_json::Value {
    let mut catalog = catalog();
    let rows = catalog["rows"].as_array_mut().expect("the catalog's rows");
    let before = rows.len();
    rows.retain(|row| row["id"] != id);
    assert_eq!(rows.len() + 1, before, "the catalog holds {id}");
    catalog
}

/// A clean settle states no row; a full census fires its census rows and the lost hosts' silence; the attach-closed
/// layout fires `attach-closed` with the self-suspicion three lost hosts bring. Each run's alarm verdict passes, and
/// every status the oracle reads is one of the reconciler actors' ticks: the statuses sealed equal the loops' ticks,
/// and no writer refused a tick. With `census-refused-full` or `attach-closed` removed from the evaluated catalog
/// the oracle fails its scenario by `ALARM_SET` ("the fired alarm rows differ from the scenario's expected set"),
/// naming the row missing; judged against the empty set under the shipped catalog the same run fails with every
/// row of its set extra; and the clean run passes under a catalog without `host-silent`, a row it never fires.
/// Every judged run also fires `owner-stalled`, which the oracle joins to each stated set ([`alarms::IDLE`]): the
/// clean run fails under a catalog without that row, which reads it missing, and under the shipped catalog it
/// fails the same way over its own records cut ahead of the row's first firing, so the pass rests on a firing the
/// run's records give and not on the join.
#[test]
fn each_scenario_fires_its_named_rows_and_a_removed_row_fails_by_the_rule_text() {
    let cases = [
        (Config::settle(1), None),
        (Config::census_full(1), Some("census-refused-full")),
        (Config::attach_closed(1), Some("attach-closed")),
    ];
    for (config, named) in cases {
        let scenario = config.scenario;
        let report = run_shared(&config).expect("a run that ends");
        assert_eq!(
            report.alarms(),
            Verdict::Pass,
            "{scenario:?}: {}",
            report.summary()
        );
        let log = &report.alarm_log;
        let statuses = (log.sealed.iter())
            .filter(|s| s.source == Source::Status)
            .count();
        assert_eq!(statuses as u32, report.recon.calls, "{scenario:?}");
        assert_eq!((log.unsealed, log.unsealable), (0, 0), "{scenario:?}");
        assert!(statuses > 0, "{scenario:?}: the loops sealed statuses");
        let expected = alarms::expected(&config);
        let Expected::Rows(rows) = expected else {
            panic!("{scenario:?} states its set");
        };
        assert_eq!(rows.is_empty(), named.is_none(), "{scenario:?}");
        let Some(removed) = named else {
            let judged = alarms::judged(log, &without("host-silent"), expected, true);
            assert_eq!(
                judged,
                Verdict::Pass,
                "{scenario:?} without a row it never fires"
            );
            let idle = alarms::judged(log, &without("owner-stalled"), expected, true);
            let text = "the fired alarm rows differ from the scenario's expected set";
            let missing = "missing [\"owner-stalled\"] extra []".to_owned();
            assert_eq!(
                idle,
                Verdict::Fail(text, missing.clone()),
                "{scenario:?} without the row every judged run fires"
            );
            let shipped = catalog();
            let (inputs, _) = alarms::inputs(log);
            let first = (alarms::fired(&shipped, &inputs).iter())
                .filter(|fired| fired.row == "owner-stalled")
                .map(|fired| fired.at_us)
                .min()
                .expect("the settle fires owner-stalled");
            let mut short = log.clone();
            short.sealed.retain(|sealed| sealed.at_us < first);
            let held = |source| short.sealed.iter().any(|sealed| sealed.source == source);
            assert!(held(Source::Report) && held(Source::Status), "{scenario:?}");
            assert_eq!(
                alarms::judged(&short, &shipped, expected, true),
                Verdict::Fail(text, missing),
                "{scenario:?} cut ahead of the row's first firing"
            );
            continue;
        };
        {
            assert!(rows.contains(&removed), "{scenario:?} names {removed}");
            let judged = alarms::judged(log, &without(removed), expected, true);
            let Verdict::Fail(rule, at) = &judged else {
                panic!("{scenario:?} without {removed}: {judged:?}");
            };
            let text = "the fired alarm rows differ from the scenario's expected set";
            assert_eq!(*rule, text, "{scenario:?}: the rule is ALARM_SET");
            assert!(at.starts_with(&format!("missing [\"{removed}\"]")), "{at}");
            let empty = alarms::judged(log, &catalog(), Expected::Rows(&[]), true);
            let extra = format!("missing [] extra {rows:?}");
            assert_eq!(empty, Verdict::Fail(text, extra), "{scenario:?}");
        }
    }
}

/// A run with no sealed record, with statuses and no report, or with reports and no status while its reconcilers
/// run, reads `Unrun(NO_RECORDS)` whatever its expected set, since the records are read ahead of the set; a sealed
/// report or status the readers refuse fails `UNREAD`. A seal a writer refused for a reason other than its pacing
/// fails a run with an expected set by `UNSEALED` whatever records it holds, the run with no report and the run
/// with reports and no status included, and changes no reading of a run with no expected set. An early tick fails
/// a run that would pass by `UNSEALED`, under the settle and under the two-reconciler race, whose run counts none.
/// A configuration off its fixture's census cap and a run under a test's own fault script read
/// `Unrun(NOT_JUDGED)`, and a run under a hostile configuration reads `Unrun(PLANTED)`. The fleet verdict over any
/// scenario that did not pass, and over no scenario, reads `Unrun(INCOMPLETE)`, while one failure reads that
/// failure. The status requirement follows the configuration, and a configuration whose reconcilers run off its
/// fixture's census cap has no expected set, while the two-zone restarts, which run none, state theirs under
/// their own cap.
#[test]
fn a_run_with_no_sealed_record_is_not_run_and_a_scenario_with_no_set_makes_the_fleet_verdict_incomplete()
 {
    let shipped = catalog();
    let (none, unstated) = (Expected::Rows(&[]), Expected::NotJudged);
    let not_run = Verdict::Unrun(alarms::NO_RECORDS);
    let empty = AlarmLog::default();
    let report = run_shared(&Config::settle(1)).expect("a run that ends");
    let only = |source: Source| {
        let mut log = report.alarm_log.clone();
        log.sealed.retain(|sealed| sealed.source == source);
        assert!(
            !log.sealed.is_empty(),
            "premise: the settle seals a {source:?}"
        );
        log
    };
    let (reports, statuses) = (only(Source::Report), only(Source::Status));
    // The records are read ahead of the expected set: with a set or with none, a run reads not run with no record,
    // with reports and no status while its reconcilers run, and with statuses and no report whether they run or not.
    for expected in [none, unstated] {
        let judged = |log, required| alarms::judged(log, &shipped, expected, required);
        assert_eq!(judged(&empty, false), not_run, "{expected:?}");
        assert_eq!(judged(&reports, true), not_run, "{expected:?}");
        assert_eq!(judged(&statuses, true), not_run, "{expected:?}");
        assert_eq!(judged(&statuses, false), not_run, "{expected:?}");
    }
    assert_eq!(
        alarms::judged(&reports, &shipped, none, false),
        Verdict::Pass
    );
    // A record the readers refuse fails the run, a report and a status alike: the log's first of each again, with
    // its tag altered, the report on the reports alone and the status on the whole log.
    let unread = Verdict::Fail(alarms::UNREAD, "1 records".into());
    let whole = &report.alarm_log;
    for (log, source, required) in [
        (&reports, Source::Report, false),
        (whole, Source::Status, true),
    ] {
        let mut forged = log.clone();
        let first = (forged.sealed.iter()).find(|sealed| sealed.source == source);
        let mut bytes = first.expect("a sealed record").bytes.clone();
        *bytes.last_mut().expect("a tag") ^= 1;
        forged.receive(source, 0, &bytes);
        let refused = alarms::judged(&forged, &shipped, none, required);
        assert_eq!(refused, unread, "{source:?}");
    }
    let mut off_fixture = Config::reenroll(1);
    off_fixture.shape.cap = 5;
    let not_judged = alarms::judged(
        &report.alarm_log,
        &shipped,
        alarms::expected(&off_fixture),
        true,
    );
    let mut scripted = report.alarm_log.clone();
    scripted.scripted = true;
    assert_eq!(
        alarms::verdict(&scripted, &Config::settle(1)),
        Verdict::Unrun(alarms::NOT_JUDGED)
    );
    let mut unsealable = report.alarm_log.clone();
    unsealable.unsealable = 1;
    // The count holds refused statuses and refused reports, and the failure's detail names it so.
    let refused = alarms::verdict(&unsealable, &Config::settle(1));
    let counted = Verdict::Fail(alarms::UNSEALED, "1 refused seals".into());
    assert_eq!(refused, counted);
    // A refused seal adds no record, so a run whose every seal of a required source was refused holds no record of
    // that source. With an expected set it fails by the refusal: with no report, and with reports and no status.
    let unreported = AlarmLog {
        unsealable: 1,
        ..AlarmLog::default()
    };
    assert_eq!(alarms::judged(&unreported, &shipped, none, false), counted);
    let mut statusless = reports.clone();
    statusless.unsealable = 1;
    assert_eq!(alarms::judged(&statusless, &shipped, none, true), counted);
    // With no expected set the refused seal changes nothing: the run reads not run without its records and not
    // judged with them.
    assert_eq!(
        alarms::judged(&unreported, &shipped, unstated, false),
        not_run
    );
    assert_eq!(
        alarms::judged(&unsealable, &shipped, unstated, true),
        Verdict::Unrun(alarms::NOT_JUDGED)
    );
    // One early tick fails a run that would pass: under the settle, and under the two-reconciler race, whose
    // loops each tick once on a tick round, so its run counts no early tick and passes.
    let racing = run_shared(&Config::racing(1)).expect("a run that ends");
    assert_eq!(racing.alarm_log.unsealed, 0, "{}", racing.summary());
    assert_eq!(racing.alarms(), Verdict::Pass, "{}", racing.summary());
    for (log, config) in [
        (&report.alarm_log, Config::settle(1)),
        (&racing.alarm_log, Config::racing(1)),
    ] {
        let mut early = log.clone();
        early.unsealed = 1;
        let ticked = Verdict::Fail(alarms::UNSEALED, "1 early ticks".into());
        assert_eq!(
            alarms::verdict(&early, &config),
            ticked,
            "{:?}",
            config.scenario
        );
    }
    // The status requirement follows the configuration: the settle's reports alone read not run under the settle,
    // whose reconciler runs, and pass under the host loss, which runs none and states the same empty set.
    assert_eq!(alarms::verdict(&reports, &Config::settle(1)), not_run);
    assert_eq!(
        alarms::verdict(&reports, &Config::host_loss(1)),
        Verdict::Pass
    );
    // A configuration off its fixture's census cap has no expected set.
    let capped = |mut config: Config, cap: u16| {
        config.shape.cap = cap;
        alarms::expected(&config)
    };
    let stated = |expected: Expected| matches!(expected, Expected::Rows(_));
    assert_eq!(capped(Config::reenroll(1), 5), Expected::NotJudged);
    assert!(stated(alarms::expected(&Config::reenroll(1))));
    assert_eq!(capped(Config::az_settle(1), 5), Expected::NotJudged);
    assert_eq!(capped(Config::zone_loss(1), 5), Expected::NotJudged);
    assert_eq!(alarms::expected(&Config::az_settle(1)), Expected::Rows(&[]));
    // The restarts on two zones run no reconciler, so their cap of four, which is not the `az` fixture's, withholds
    // no set.
    assert_eq!(alarms::expected(&Config::dense(1)), Expected::Rows(&[]));
    assert_eq!(capped(Config::census_full(1), 6), Expected::NotJudged);
    assert!(stated(alarms::expected(&Config::census_full(1))));
    assert_eq!(capped(Config::past_target(1), 6), Expected::NotJudged);
    assert!(stated(alarms::expected(&Config::past_target(1))));
    assert!(stated(capped(Config::settle(1), 5)) && stated(capped(Config::host_loss(1), 5)));
    assert_eq!(not_judged, Verdict::Unrun(alarms::NOT_JUDGED));
    let planted = Config::settle(1).hostile(Plant::DropNeed, 0);
    assert_eq!(
        alarms::verdict(&report.alarm_log, &planted),
        Verdict::Unrun(alarms::PLANTED)
    );
    let failed = Verdict::Fail(alarms::ALARM_SET, "missing [] extra [\"x\"]".into());
    let fleet = alarms::fleet_verdict;
    assert_eq!(fleet(&[Verdict::Pass, Verdict::Pass]), Verdict::Pass);
    let incomplete = Verdict::Unrun(alarms::INCOMPLETE);
    assert_eq!(fleet(&[Verdict::Pass, not_judged.clone()]), incomplete);
    assert_eq!(fleet(&[Verdict::Unrun(alarms::NO_RECORDS)]), incomplete);
    assert_eq!(fleet(&[]), incomplete);
    assert_eq!(fleet(&[not_judged, failed.clone(), Verdict::Pass]), failed);
}

/// Every scenario's configuration on root 1, by the name its scheduled line prints.
fn scenarios() -> Vec<(String, Config)> {
    use super::hosts::Unknown;
    use super::hosts::WaveCase;
    use super::reconcile::CrashCell;
    use super::volumes::ReplaceCell;
    let named: [(&str, Config); 54] = [
        ("restarts", Config::six(1)),
        ("host-loss", Config::host_loss(1)),
        ("partition-loss", Config::partition_loss(1)),
        ("partition-loss-at", Config::partition_loss_at(1)),
        ("false-suspicion", Config::false_suspicion(1)),
        ("owner-pause", Config::owner_pause(1)),
        ("owner-isolation", Config::owner_isolation(1)),
        ("page-regressed", Config::page_regressed(1)),
        ("record-regressed", Config::record_regressed(1)),
        ("record-namespace", Config::record_namespace(1)),
        ("settle", Config::settle(1)),
        ("forged", Config::forged(1)),
        ("reconciler-namespace", Config::reconciler_read(1, true)),
        ("reconciler-regressed", Config::reconciler_read(1, false)),
        ("tiny-settle", Config::tiny_settle(1)),
        ("az-settle", Config::az_settle(1)),
        ("reenroll", Config::reenroll(1)),
        ("unheld-loss", Config::unheld_loss(1)),
        ("standby-loss", Config::standby_loss(1)),
        ("standby-silent", Config::standby_silent(1)),
        ("double-loss", Config::double_loss(1)),
        ("quorum-loss", Config::quorum_loss(1)),
        ("unknown-bump", Config::unknown_bump(1)),
        ("held-ring", Config::held_ring(1)),
        ("partition-repair", Config::partition_repair(1)),
        ("partition-repair-at", Config::partition_repair_at(1)),
        ("census-full", Config::census_full(1)),
        ("past-target", Config::past_target(1)),
        ("attach-survivor", Config::attach_survivor(1)),
        ("attach-closed", Config::attach_closed(1)),
        ("foreign", Config::foreign(1)),
        ("foreign-attach", Config::foreign_attach(1)),
        ("racing", Config::racing(1)),
        ("slot-moved", Config::slot_moved(1)),
        ("handoff", Config::handoff(1)),
        ("handoff-ended", Config::handoff_ended(1)),
        ("zone-loss", Config::zone_loss(1)),
        ("zone-impaired", Config::zone_impaired(1)),
        ("zone-deposed", Config::zone_deposed(1)),
        ("impaired", Config::impaired(1)),
        ("impaired-brief", Config::impaired_brief(1)),
        ("stall", Config::stall(1)),
        ("lost-alone", Config::lost_alone(1)),
        ("correlated", Config::correlated(1)),
        ("correlated-late", Config::correlated_late(1)),
        ("shared-stall", Config::shared_stall(1)),
        ("wave", Config::wave(1)),
        ("wave-wide", Config::wave_wide(1)),
        ("wave-apart", Config::wave_case(1, WaveCase::Apart)),
        (
            "wave-unenrolled",
            Config::wave_case(1, WaveCase::Unenrolled),
        ),
        ("wave-refused", Config::wave_case(1, WaveCase::Refused)),
        ("wave-retried", Config::wave_case(1, WaveCase::Retried)),
        ("planned-handoff", Config::planned_handoff(1)),
        ("planned-handoff-ended", Config::planned_handoff_ended(1)),
    ];
    let mut all: Vec<(String, Config)> = (named.into_iter())
        .map(|(name, config)| (name.to_owned(), config))
        .collect();
    all.extend(
        (Unknown::all().into_iter()).map(|cell| (cell.name(), Config::store_unknown(1, cell))),
    );
    all.extend((CrashCell::all().into_iter()).map(|cell| (cell.name(), Config::crash(1, cell))));
    all.extend(
        (ReplaceCell::all().into_iter()).map(|cell| (cell.name(), Config::replace(1, cell))),
    );
    all.extend(
        (super::handoff_faults::HandoffFault::all().into_iter()).map(|fault| {
            let name = format!("handoff-{}", fault.name());
            (name, Config::handoff_fault(1, fault))
        }),
    );
    // The dependency-fault scenarios, which state no set.
    let faulted: [(&str, Config); 7] = [
        ("plane-outage", Config::plane_outage(1)),
        ("store-outage", Config::store_outage(1)),
        ("store-latency", Config::store_latency(1)),
        ("enroll-outage", Config::enroll_outage(1)),
        ("serving-outage", Config::serving_outage(1)),
        ("serving-latency", Config::serving_latency(1)),
        ("serving-unknown", Config::serving_unknown(1)),
    ];
    all.extend(faulted.map(|(name, config)| (name.to_owned(), config)));
    let restarts = super::restarting::Cell::ALL.into_iter();
    all.extend(restarts.map(|cell| (cell.name().to_owned(), Config::restart(1, cell))));
    let takeovers = super::restarting::Takeover::ALL.into_iter();
    all.extend(takeovers.map(|cell| (cell.name().to_owned(), Config::takeover(1, cell))));
    let successive = super::successive::Cell::ALL.into_iter();
    all.extend(successive.map(|cell| (cell.name().to_owned(), Config::successive(1, cell))));
    all
}

/// The controls of the scheduled alarm case, by the name each one's line prints after `alarms-control-`.
const CONTROLS: [&str; 4] = [
    "missing-row",
    "extra-row",
    "past-target-row",
    "quorum-unreachable-row",
];

/// The scheduled row's `alarms-` members are exactly the lines the scheduled alarm case prints: one for each
/// scenario of [`scenarios`] that states a set and seals records, which is each that states a set but the restart
/// run, whose hosts seal no report, and one for each of [`CONTROLS`]. A member that leaves the inventory, and a
/// scenario that enters the list with a stated set and no member, fail here with no run.
#[test]
fn the_scheduled_row_lists_each_scenario_that_states_a_set_and_each_control() {
    let members = super::tests::inventory_members("search-nightly", "fleet-scheduled-roots");
    let mut listed: Vec<&str> = (members.iter().map(String::as_str))
        .filter(|member| member.starts_with("alarms-"))
        .collect();
    let judged = scenarios().into_iter().filter(|(_, config)| {
        config.scenario != Scenario::Restarts && alarms::expected(config) != Expected::NotJudged
    });
    let mut printed: Vec<String> = judged
        .map(|(name, config)| format!("alarms-{name} root {}", config.root))
        .collect();
    printed.extend(CONTROLS.map(|control| format!("alarms-control-{control} root 1")));
    listed.sort_unstable();
    printed.sort_unstable();
    assert_eq!(listed, printed);
}

/// A scheduled scenario's verdict beside its alarm set: its required outcome and witnesses ([`hosts::expected`]),
/// then, for the standby-target scenario, F5 judged from the same report's evidence ([`Report::judged`]), since its
/// stop condition and its witnesses read no blocker's refusal.
fn member(report: &Report) -> Verdict {
    match (hosts::expected(report), report.config.scenario) {
        (Verdict::Pass, Scenario::PastTarget) => report.judged().settles,
        (reached, _) => reached,
    }
}

/// The takeover fence orders the loop's read of the restart tenure between the two reads that
/// `target-takeover-unread-by-the-loop` compares.
fn stated(config: &Config) -> Verdict {
    use super::handoff_faults::HandoffFault;
    match config.scenario {
        Scenario::HandoffFault(HandoffFault::UnreadTakeover) => {
            Verdict::Unrun(hosts::TAKEOVER_UNREAD)
        }
        _ => Verdict::Pass,
    }
}

/// Whether `report`'s credit ([`Report::credit`]) is the one its scenario states on root 1. The credit reads what
/// [`member`] leaves out: a serving-duty exit the scenario does not script, every named verdict, and each verdict
/// the scenario judges that is still open. A scenario's credit passes, but for nine: the handoff fault
/// `UnreadTakeover` earns none for its missing witness ([`stated`]), the foreign registrant and the foreign
/// attachment fail by the flip request with no volume lost, which their withdrawal makes, the host loss that ends
/// the lost host's registrations fails by [`oracles::UNSETTLED`], and the five scenarios whose store read returns a
/// record regressed or under another namespace run under the store-kill profile, which earns none. A failed credit
/// is the first failed verdict and reads none behind it, so the credit of these three scenarios counts only as their
/// run's one failure: every failed verdict the credit reads ([`Report::failures`]) fails by the scenario's rule. The
/// verdicts that a run of the two foreign scenarios leaves open are not compared here. The host loss's settle verdict
/// is the one verdict that fails, and with it passed the report's credit passes, so no other verdict that the
/// scenario judges is open behind the failure.
fn credited(report: &Report) -> bool {
    let credit = report.credit();
    let alone = |rule| {
        let by = |failed: &Verdict| failed.rule() == Some(rule);
        by(&credit) && report.failures().all(by)
    };
    match report.config.scenario {
        Scenario::Foreign | Scenario::ForeignAttach => alone(oracles::FLIP_REQUEST),
        Scenario::UnheldLoss => {
            let mut settled = report.clone();
            settled.verdicts.settles = Verdict::Pass;
            alone(oracles::UNSETTLED)
                && report.failures().count() == 1
                && settled.credit() == Verdict::Pass
        }
        Scenario::PageRegressed
        | Scenario::RecordRegressed
        | Scenario::RecordNamespace
        | Scenario::ReconcilerNamespace
        | Scenario::ReconcilerRegressed => credit == Verdict::Unrun(super::HOSTILE),
        Scenario::HandoffFault(super::handoff_faults::HandoffFault::UnreadTakeover) => {
            credit == stated(&report.config)
        }
        _ => credit == Verdict::Pass,
    }
}

/// A scheduled member counts only with the credit its scenario states ([`credited`]): the clean settle's passes,
/// the foreign attachment's fails by the flip request, and the store-instance read's, a store-kill run, earns none.
/// Controls on the settle's report, each of which keeps the outcome and witnesses [`member`] reads: with its
/// volume verdict failed by the flip request its credit is that failure, and under the store-kill profile it is
/// `Unrun(HOSTILE)`; neither is the settle's stated credit, though each is another scenario's.
#[test]
fn a_scheduled_member_counts_only_with_the_credit_its_scenario_states() {
    let run = |config: Config| run_shared(&config).expect("a run that ends");
    let settle = run(Config::settle(1));
    for report in [
        &settle,
        &run(Config::foreign_attach(1)),
        &run(Config::record_namespace(1)),
    ] {
        assert_eq!(member(report), Verdict::Pass, "{}", report.summary());
        assert!(credited(report), "{}", report.summary());
    }
    let flip = Verdict::Fail(oracles::FLIP_REQUEST, "1 requests".into());
    let mut failed = settle.clone();
    failed.verdicts.keeps_volume = flip.clone();
    let mut hostile = settle;
    hostile.config.profile = Profile::Arm(super::faults::Hostile::StoreKill);
    for (report, credit) in [(failed, flip), (hostile, Verdict::Unrun(super::HOSTILE))] {
        assert_eq!(member(&report), Verdict::Pass, "{credit:?}");
        assert_eq!(report.credit(), credit);
        assert!(!credited(&report), "{credit:?}");
    }
}

/// A failed credit names one verdict, so the verdicts of the two foreign scenarios are read here, each by
/// its value. On root 1 the foreign attachment's run and the foreign registrant's fail the volume verdict by the
/// flip request, at their one request, and no other: one owner, the retained set, the settle and the host share
/// pass, no request reached an untouched shard, the census reads no reservation, and a one-zone run judges no
/// fence. Controls on the foreign attachment's report, each of which keeps the outcome and witnesses [`member`]
/// reads: with its settle verdict failed its credit is still the flip request's failure, and with its volume
/// verdict passed no verdict fails and its credit passes, since its scenario judges neither verdict the run leaves
/// unrun; [`credited`] refuses both.
#[test]
fn a_foreign_scenario_s_flip_request_is_the_only_verdict_its_run_fails() {
    let flip = Verdict::Fail(oracles::FLIP_REQUEST, "1 requests".into());
    let stated = Verdicts {
        one_owner: Verdict::Pass,
        keeps_volume: flip.clone(),
        retained: Verdict::Pass,
        settles: Verdict::Pass,
        within_share: Verdict::Pass,
        untouched: Verdict::Unrun(oracles::NO_NEIGHBOUR),
        census: Some(Verdict::Unrun(oracles::NO_RESERVATION)),
        fenced: None,
    };
    let run = |config: Config| run_shared(&config).expect("a run that ends");
    let attached = run(Config::foreign_attach(1));
    for report in [&attached, &run(Config::foreign(1))] {
        assert_eq!(report.verdicts, stated, "{}", report.summary());
        assert_eq!(member(report), Verdict::Pass, "{}", report.summary());
        assert!(credited(report), "{}", report.summary());
    }
    let mut unsettled = attached.clone();
    unsettled.verdicts.settles = Verdict::Fail(oracles::UNSETTLED, "shard 1".into());
    let mut kept = attached;
    kept.verdicts.keeps_volume = Verdict::Pass;
    for (report, credit) in [(unsettled, flip), (kept, Verdict::Pass)] {
        assert_eq!(member(&report), Verdict::Pass, "{credit:?}");
        assert_eq!(report.credit(), credit);
        assert!(!credited(&report), "{credit:?}");
    }
}

/// The standby-target witness counts a tick by s5's own exception row past the target. On the seeded standby-target
/// fleet, whose one cell seeded with no standby is cell 5, three status parts read in turn. The part whose one row is
/// another shard's `Past` row, with a zone-wide `Past` count of 1, leaves `ReconLog::past_target` at zero. So does
/// that part with s5's row added while the row reads `Silent` with its standby `Within` the target, a row
/// [`ExceptionRow::admits`] gives every shard outside the served class. The part counts one tick once that row's
/// standby reads `Past`.
#[test]
fn the_standby_target_witness_reads_the_exception_row_of_s5() {
    use crate::failover::report::status::{Class, ExceptionRow, Standby, ZonePart};
    let config = Config::past_target(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let bare = |at: &usize| !config.scenario.seed(*at).standby;
    let bare: Vec<usize> = (0..fleet.cells.len()).filter(bare).collect();
    assert_eq!(bare, [5]);
    let (s5, other) = (fleet.cells[5].placement, fleet.cells[2].placement);
    assert_eq!(s5.zone, other.zone);
    let row = |shard, class, standby| ExceptionRow {
        shard,
        class,
        standby,
        age_us: 0,
    };
    let mut part = ZonePart::blank(s5.zone);
    part.standby[Standby::Past as usize] = 1;
    part.rows
        .push(row(other.shard, Class::Served, Standby::Past));
    fleet.count_past_target(&part);
    assert_eq!(fleet.recon.past_target, 0, "another shard's Past row");
    assert!(ExceptionRow::admits(Class::Silent, Standby::Within));
    part.rows
        .push(row(s5.shard, Class::Silent, Standby::Within));
    fleet.count_past_target(&part);
    assert_eq!(fleet.recon.past_target, 0, "s5's Within row");
    part.rows[1].standby = Standby::Past;
    fleet.count_past_target(&part);
    assert_eq!(fleet.recon.past_target, 1, "s5's Past row");
}

/// Every scenario of the fleet on root 1, each run once: a scenario that states its set fires exactly it joined with
/// the rows of [`alarms::IDLE`], holds its
/// required outcome and witnesses, but for the handoff fault `UnreadTakeover`, which reads its one stated missing
/// witness ([`stated`]), and for the standby-target scenario F5, on the same report ([`member`]), earns
/// the credit it states there ([`credited`]), and prints one line; the restart scenario, whose hosts run no agent and seal no report, reads not run; the
/// dependency-fault scenarios and the owner-path cells, which state no set, read not judged. The fleet verdict over all of them reads
/// incomplete, and over the scenarios that state a set and sealed records it passes. Four controls then fail by `ALARM_SET`: the double loss judged
/// against its set widened by `volume-lost` reads that row missing, and a settle under a census cap of five read
/// through `Report::alarms` under the clean settle's configuration, whose set is empty, reads its two census rows
/// extra; the standby-target scenario judged under a catalog without `no-standby-past-target` reads that row
/// missing; and the quorum loss under `LostProbersCounted` (code 99) reads `quorum-unreachable` missing, with the
/// plant counted as planted and the planted run's credit reading the scenario's blocker witness missing. A fifth
/// control fails the standby-target member by F5: its report with the refusal link of s5's logged blockers dropped
/// fires its set and holds its outcome and witnesses, and `member` reads "a blocker was recorded with no typed
/// refusal behind it". The scenarios' names and configuration identities are distinct. The last line counts the
/// three kinds and the four `ALARM_SET` controls. Each scenario of a volume loss is held to the ground of
/// `shard-silent` beside its set ([`holds_shard_silent_to_its_ground`]).
#[test]
#[ignore = "every fleet scenario's alarm set on root 1; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn every_scenario_fires_its_expected_alarm_set_on_its_scheduled_root() {
    let (mut verdicts, mut passed, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    let (mut not_run, mut not_judged) = (0, 0);
    let listed = scenarios();
    let names: BTreeSet<&str> = listed.iter().map(|(name, _)| name.as_str()).collect();
    let identities: BTreeSet<String> =
        (listed.iter().map(|(_, config)| config.identity())).collect();
    assert_eq!(
        (names.len(), identities.len()),
        (listed.len(), listed.len())
    );
    for (name, config) in listed {
        let root = config.root;
        let report = run_shared(&config).expect("a run that ends");
        assert_eq!(report.config, config, "{name}");
        let verdict = report.alarms();
        match &verdict {
            Verdict::Pass => {
                // The member counts only when the scenario's own outcome and witnesses read on the same report as
                // `stated` gives them, a pass but for the one cell held to its stated missing witness, and when no
                // verdict or unscripted exit moved its credit off the one the scenario states.
                let reached = member(&report);
                assert_eq!(reached, stated(&config), "{name}: {}", report.summary());
                assert!(credited(&report), "{name}: {}", report.summary());
                if loses_a_volume(config.scenario) {
                    holds_shard_silent_to_its_ground(&name, &config, &report);
                }
                println!("fleet: scheduled alarms-{name} root {root}: pass");
                passed.push(verdict.clone());
            }
            Verdict::Unrun(why) if *why == alarms::NO_RECORDS => {
                assert_eq!(config.scenario, Scenario::Restarts, "{name}");
                not_run += 1;
            }
            Verdict::Unrun(why) if *why == alarms::NOT_JUDGED => {
                let stated = alarms::expected(&config);
                assert_eq!(stated, Expected::NotJudged, "{name}");
                not_judged += 1;
            }
            other => failed.push(format!("{name}: {}\n{}", other.word(), report.summary())),
        }
        verdicts.push(verdict);
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert_eq!(
        alarms::fleet_verdict(&verdicts),
        Verdict::Unrun(alarms::INCOMPLETE)
    );
    assert_eq!(alarms::fleet_verdict(&passed), Verdict::Pass);
    assert_eq!((passed.len(), not_run, not_judged), (125, 1, 24));
    // A wrong expected set fails by the rule text: a fault scenario's set with a row its run does not fire, and the
    // clean scenario's empty set over a settle whose census cap lies below its shard count.
    let text = "the fired alarm rows differ from the scenario's expected set";
    let shipped = catalog();
    let lost = run_shared(&Config::double_loss(1)).expect("a run that ends");
    let wider = Expected::Rows(&[
        "host-silent",
        "need-fresh",
        "owner-attach-ended",
        "shard-silent",
        "volume-lost",
    ]);
    let missing = alarms::judged(&lost.alarm_log, &shipped, wider, true);
    let at = "missing [\"volume-lost\"] extra []".to_owned();
    assert_eq!(missing, Verdict::Fail(text, at));
    println!(
        "fleet: scheduled alarms-control-{} root 1: pass",
        CONTROLS[0]
    );
    let mut capped = Config::settle(1);
    capped.shape.cap = 5;
    let settled = run_shared(&capped).expect("a run that ends");
    assert_eq!(
        settled.alarms(),
        Verdict::Pass,
        "the capped settle fires its census rows"
    );
    // The same records under the clean settle's configuration, whose set is empty, read through `Report::alarms`.
    assert_eq!(alarms::expected(&Config::settle(1)), Expected::Rows(&[]));
    let mut relabelled = settled;
    relabelled.config = Config::settle(1);
    let at = "missing [] extra [\"census-cap-below-shards\", \"census-near-cap\"]".to_owned();
    assert_eq!(relabelled.alarms(), Verdict::Fail(text, at));
    println!(
        "fleet: scheduled alarms-control-{} root 1: pass",
        CONTROLS[1]
    );
    // The standby-target scenario judged under a catalog without `no-standby-past-target` reads that row missing.
    let past = run_shared(&Config::past_target(1)).expect("a run that ends");
    let expected = alarms::expected(&Config::past_target(1));
    let judged = alarms::judged(
        &past.alarm_log,
        &without("no-standby-past-target"),
        expected,
        true,
    );
    let at = "missing [\"no-standby-past-target\"] extra []".to_owned();
    assert_eq!(judged, Verdict::Fail(text, at));
    println!(
        "fleet: scheduled alarms-control-{} root 1: pass",
        CONTROLS[2]
    );
    // The standby-target member reads F5: the same report with the refusal link of each of s5's logged blockers
    // dropped fires the scenario's set and holds its outcome and witnesses, and its member fails by F5's rule.
    let mut unlinked = past;
    let s5 = (unlinked.recon.blockers.iter_mut()).filter(|(_, shard, ..)| *shard == 6);
    s5.for_each(|entered| entered.3 = None);
    assert_eq!(unlinked.alarms(), Verdict::Pass);
    assert_eq!(hosts::expected(&unlinked), Verdict::Pass);
    let unbacked = "a blocker was recorded with no typed refusal behind it";
    let at = "shard 6 CensusFull".to_owned();
    assert_eq!(member(&unlinked), Verdict::Fail(unbacked, at));
    quorum_unreachable_control_on(1);
    println!(
        "fleet: scheduled alarms-control-{} root 1: pass",
        CONTROLS[3]
    );
    println!(
        "fleet: scheduled alarms: {} sets passed, {not_run} not run, {not_judged} not judged, {} controls failed by the rule",
        passed.len(),
        CONTROLS.len()
    );
}

/// The quorum-loss scenario under `LostProbersCounted` (code 99): the zone loop counts the lost H4 among s2's
/// possible probers, so its status names no `quorum-unreachable` blocker, and the run's records judged against the
/// scenario's set read that row missing. The plant counts as planted on the run's report, and the run's credit
/// reads the scenario's blocker witness missing (`hosts::QUORUM_UNREACHABLE`): no fleet verdict and no outcome
/// check fails ahead of that witness.
fn quorum_unreachable_control_on(root: u64) {
    let config = Config::quorum_loss(root);
    let at = planted_set(config, Plant::LostProbersCounted, 0);
    assert_eq!(at, "missing [\"quorum-unreachable\"] extra []");
    let plant = config.hostile(Plant::LostProbersCounted, 0);
    let planted = run_shared(&plant).expect("a run that ends");
    assert_eq!(
        planted.credit(),
        Verdict::Unrun(hosts::QUORUM_UNREACHABLE),
        "{}",
        planted.summary()
    );
}

/// The quorum-loss scenario fires its stated set, `quorum-unreachable` among it, and earns its credit, which holds
/// its outcome and witnesses, on root 1. Control: the same run's records judged under a catalog without
/// `quorum-unreachable` fail by `ALARM_SET` with that row missing and no row extra. Its live control,
/// `quorum_unreachable_control_on`, runs in the scheduled alarm case.
#[test]
fn the_quorum_loss_scenario_fires_its_set_with_quorum_unreachable() {
    let config = Config::quorum_loss(1);
    fires_its_set_with(config, "quorum-unreachable");
    let report = run_shared(&config).expect("a run that ends");
    let removed = without("quorum-unreachable");
    let judged = alarms::judged(&report.alarm_log, &removed, alarms::expected(&config), true);
    let text = "the fired alarm rows differ from the scenario's expected set";
    let at = "missing [\"quorum-unreachable\"] extra []".to_owned();
    assert_eq!(judged, Verdict::Fail(text, at));
}

/// Judges the records of `config` run under `plant` at cell `at` against the unplanted scenario's expected set, and
/// returns the failure's detail; the plant must change the run.
fn planted_set(config: Config, plant: Plant, at: usize) -> String {
    let planted = run_shared(&config.hostile(plant, at as u32)).expect("a run that ends");
    assert!(planted.planted, "{plant:?} changed the run");
    let expected = alarms::expected(&config);
    let judged = alarms::judged(
        &planted.alarm_log,
        &catalog(),
        expected,
        config.scenario.repairs(),
    );
    let text = "the fired alarm rows differ from the scenario's expected set";
    let Verdict::Fail(rule, at) = judged else {
        panic!("{plant:?}: {judged:?}");
    };
    assert_eq!(rule, text);
    at
}

/// The production `Reader` determines which `Held` entries the test observes for `host` and `shard`. Rows are
/// distinct by `(entry, health, producer_missing)`.
fn sealed_holds(report: &Report, host: u64, shard: u32) -> Vec<SealedHold> {
    let mut held: Vec<SealedHold> = Vec::new();
    for row in sealed_rows(report, host, shard) {
        if !held.contains(&row) {
            held.push(row);
        }
    }
    held
}

/// `sealed_rows` preserves seal order and returns one row per matching `Held` entry, including duplicates across
/// reports.
fn sealed_rows(report: &Report, host: u64, shard: u32) -> Vec<SealedHold> {
    use crate::failover::report::{Phase, Reader, ReportKey};
    let mut reader = Reader::default();
    let mut held: Vec<SealedHold> = Vec::new();
    let reports = |sealed: &&alarms::Sealed| sealed.source == Source::Report;
    for sealed in report.alarm_log.sealed.iter().filter(reports) {
        let key = |host: Host| Some(ReportKey::derive(&hosts::host_key(host)));
        let read = reader.accept(&sealed.bytes, key);
        let read = read.expect("a sealed report the reader accepts");
        let holds =
            |entry: &&VolumeEntry| entry.shard.get() == shard && entry.phase == Some(Phase::Held);
        for entry in read.entries.iter().filter(holds) {
            if read.writer.host.get() == host {
                held.push((*entry, read.host.health, read.host.producer_missing));
            }
        }
    }
    held
}

#[test]
fn a_held_entry_keeps_its_sealed_recovery_age_across_its_host_s_reports() {
    let report = run_shared(&Config::lost_alone(1)).expect("a run that ends");
    let rows = sealed_rows(&report, HOLDER, hosts::FAULTED as u32 + 1);
    let mut ages: Vec<(Option<u32>, Option<u64>)> = (rows.iter())
        .map(|(entry, ..)| (entry.recovery.attempts, entry.recovery.age_us))
        .collect();
    assert!(ages.len() >= 3, "three reports or more: {ages:?}");
    assert!(ages.iter().all(|(_, age)| age.is_some()), "{ages:?}");
    let attempts: BTreeSet<Option<u32>> = ages.iter().map(|&(attempt, _)| attempt).collect();
    ages.sort_unstable();
    ages.dedup();
    assert_eq!(ages.len(), attempts.len(), "one age an attempt: {ages:?}");
}

type SealedHold = (
    VolumeEntry,
    Option<crate::failover::report::Health>,
    crate::failover::report::Members,
);

/// `unrecorded` models `HeldNoRecovery` by setting each entry's `recovery` field to `Recovery::UNAVAILABLE`.
fn unrecorded(legal: &[SealedHold]) -> Vec<SealedHold> {
    let mut bare: Vec<SealedHold> = Vec::new();
    for &(entry, health, missing) in legal {
        let entry = VolumeEntry {
            recovery: crate::failover::report::Recovery::UNAVAILABLE,
            ..entry
        };
        if !bare.contains(&(entry, health, missing)) {
            bare.push((entry, health, missing));
        }
    }
    bare
}

/// `HeldNoRecovery` counts as planted only when it changes a sealed `Held` entry's `recovery` field. H3's
/// kept-command restart holds the recovery slot, but its sealed `Held` rows for s3 are empty, so that run under the
/// plant at s3's cell reads unplanted. The unknown-bump run publishes its refusal and reads planted.
#[test]
fn the_no_recovery_plant_counts_only_a_run_whose_sealed_held_entry_it_changed() {
    use super::faults::{Action, Episode, Trigger};
    fn slot_held(fleet: &Fleet<'_>) -> bool {
        let last = (fleet.log.headrooms.iter()).rfind(|(_, of, _)| *of == HOLDER);
        fleet.cells[3].held.iter().any(|(of, _)| *of == 3)
            && last.is_some_and(|(.., gauges)| gauges[2] == Gauge::known(1, 1))
    }
    let mut script = Scenario::HostLoss.episodes(false);
    script[0].scope = vec![3];
    script[0].heal = Some(2);
    script.push(Episode {
        scope: Vec::new(),
        action: Action::KeepCommand(3),
        heal: None,
        ..script[0].clone()
    });
    script.push(Episode {
        trigger: Trigger::When(slot_held),
        scope: Vec::new(),
        action: Action::Rerun(3),
        heal: None,
    });
    let plant = Config::host_loss(1).hostile(Plant::HeldNoRecovery, 3);
    let kept = super::host_tests::scripted(&plant, script);
    let blockers = &kept.shards[3].blockers;
    assert!(
        blockers.iter().any(|check| check.starts_with("Held")),
        "H3's restart of s3 ends held: {blockers:?}"
    );
    let slot = |&(_, host, gauges): &(u64, u64, [Gauge; 3])| {
        host == HOLDER && gauges[2] == Gauge::known(1, 1)
    };
    assert!(kept.hosts.headrooms.iter().any(slot), "H3's slot is held");
    assert_eq!(sealed_holds(&kept, HOLDER, 4), []);
    assert!(!kept.planted, "the plant changed a kept-command hold");
    let plant = Config::unknown_bump(1).hostile(Plant::HeldNoRecovery, 3);
    let refused = run_shared(&plant).expect("a run that ends");
    assert!(refused.planted, "the plant changed the published refusal");
}

/// Runs `config`, asserts that its alarm set, its credit and its scenario's outcome pass, and that its stated set
/// holds `row`.
fn fires_its_set_with(config: Config, row: &str) {
    let report = run_shared(&config).expect("a run that ends");
    assert_eq!(report.alarms(), Verdict::Pass, "{}", report.summary());
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let stated = alarms::expected(&config);
    assert!(
        matches!(stated, Expected::Rows(rows) if rows.contains(&row)),
        "{row}"
    );
}

/// On root 1 the host loss that ends the lost host's registrations fires its stated set, `hold-no-holder` among it.
/// Its credit is the failure it states, by the check the scheduled case makes of it ([`credited`]), which refuses a
/// copy of the report whose settle verdict passes, one with a second verdict failed beside the settle, and one with
/// another verdict open behind it. A failed credit reads no witness, so [`member`] holds them: for each of the lost
/// host's three shards its named standby's one refused takeover, the one park of that takeover's own successor, begun
/// in the same round, and an end with no serving owner and no blocker. Control: with the parks' publication taken out
/// (`Case::silent`) the same configuration reads `hold-no-holder` missing. The case ends that fleet by a count of
/// rounds, behind more rounds than the scenario's run takes, so the set is a longer run's: a row that the oracle does
/// not permit beside the set, as `report-forged`, counts as extra however late it first fires in that run.
#[test]
fn the_unheld_loss_scenario_fires_hold_no_holder_and_a_silent_park_reads_it_missing() {
    use super::ended_tests::{armed, case_of};
    let config = Config::unheld_loss(1);
    let report = run_shared(&config).expect("a run that ends");
    assert_eq!(report.alarms(), Verdict::Pass, "{}", report.summary());
    assert!(
        matches!(alarms::expected(&config), Expected::Rows(rows) if rows.contains(&"hold-no-holder"))
    );
    assert_eq!(member(&report), Verdict::Pass, "{}", report.summary());
    assert!(credited(&report), "{}", report.summary());
    let rounds = report.rounds;
    let mut settled = report.clone();
    settled.verdicts.settles = Verdict::Pass;
    let mut shared = report.clone();
    shared.verdicts.within_share = Verdict::Fail(oracles::ROLES, "host 1004".into());
    let mut open = report;
    open.verdicts.within_share = Verdict::Unrun(oracles::UNCHARGED);
    for behind in [&shared, &open] {
        assert_eq!(behind.credit().rule(), Some(oracles::UNSETTLED));
    }
    assert!(!credited(&settled) && !credited(&shared));
    assert!(!credited(&open), "{}", open.summary());
    let silent = super::ended::Case {
        silent: true,
        observe: rounds,
        ..case_of(None, None)
    };
    let silent = armed(&config, silent).report;
    assert!(silent.rounds > rounds, "{} of {rounds}", silent.rounds);
    let at = "missing [\"hold-no-holder\"] extra [\"moved-unserved\", \"no-standby-past-target\", \"producer-missing\"]";
    let missing = Verdict::Fail(alarms::ALARM_SET, at.to_owned());
    assert_eq!(silent.alarms(), missing, "{}", silent.summary());
}

/// The unknown-bump scenario fires its stated set, `unknown-recovery-write`: H3's restart of s3 holds at a bump
/// whose reply is unknown, and H3's reports carry s3's `Held` entry with that store outcome. Under `HeldNoRecovery`
/// (code 100) the held entry carries no recovery attempt: the run's records judged against the scenario's set read
/// that row missing, and its scenario's witness reads missing. The witness reads the whole refusal of the held
/// entry the host log kept: a restart, refused at its bump, that holds, with the store class of an unknown reply.
/// The legal run's report with one of the five altered reads the witness missing: every store error refuses the
/// bump as a held restart, so without the class the witness would pass a bump the store refused or never reached.
#[test]
fn the_unknown_bump_scenario_fires_unknown_recovery_write_and_its_control_fails_it() {
    let rule = "the fired alarm rows differ from the scenario's expected set";
    assert_eq!(alarms::ALARM_SET, rule);
    assert_eq!(hosts::HELD_UNKNOWN, "witness held-at-unknown-bump missing");
    fires_its_set_with(Config::unknown_bump(1), "unknown-recovery-write");
    let at = planted_set(Config::unknown_bump(1), Plant::HeldNoRecovery, 3);
    assert_eq!(at, "missing [\"unknown-recovery-write\"] extra []");
    let plant = Config::unknown_bump(1).hostile(Plant::HeldNoRecovery, 3);
    let unrecorded = run_shared(&plant).expect("a run that ends");
    assert_eq!(
        hosts::expected(&unrecorded),
        Verdict::Unrun(hosts::HELD_UNKNOWN),
        "{}",
        unrecorded.summary()
    );
    use crate::failover::report::{
        RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryOutcome, StoreClass,
    };
    let legal = run_shared(&Config::unknown_bump(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&legal), Verdict::Pass);
    let sealed = sealed_holds(&legal, hosts::UNKNOWN_HOST, 4);
    assert!(!sealed.is_empty(), "H3 seals s3's held entry");
    for (entry, ..) in &sealed {
        assert!(entry.recovery.unknown_bump_hold(), "{entry:?}");
    }
    assert_eq!(
        sealed_holds(&unrecorded, hosts::UNKNOWN_HOST, 4),
        self::unrecorded(&sealed),
        "the planted run delivers the legal run's held entry with its recovery part alone unavailable"
    );
    let held = |&(_, host, shard): &(u64, u64, u32)| (host, shard) == (hosts::UNKNOWN_HOST, 4);
    let rows: Vec<usize> = (legal.hosts.held.iter().enumerate())
        .filter(|(_, start)| held(start))
        .map(|(row, _)| row)
        .collect();
    let refused = (
        Some(RecoveryKind::Restart),
        Some(RecoveryOutcome::Refused),
        Some(RecoveryCheck::Bump),
        Some(RecoveryNext::Hold),
        Some(StoreClass::Unknown),
    );
    assert!(!rows.is_empty());
    for &row in &rows {
        assert_eq!(legal.hosts.held_recovery[row], refused);
    }
    type Edit = fn(&mut hosts::HeldRecovery);
    let edits: [(&str, Edit); 6] = [
        ("a takeover", |held| held.0 = Some(RecoveryKind::Takeover)),
        ("a running attempt", |held| {
            held.1 = Some(RecoveryOutcome::Running);
        }),
        ("another check", |held| {
            held.2 = Some(RecoveryCheck::Records)
        }),
        ("a flip request", |held| held.3 = Some(RecoveryNext::Flip)),
        ("another store class", |held| {
            held.4 = Some(StoreClass::Unavailable);
        }),
        ("no store class", |held| held.4 = None),
    ];
    let mut passed = Vec::new();
    for (part, edit) in edits {
        let mut altered = legal.clone();
        for &row in &rows {
            edit(&mut altered.hosts.held_recovery[row]);
        }
        if hosts::expected(&altered) != Verdict::Unrun(hosts::HELD_UNKNOWN) {
            passed.push((part, hosts::expected(&altered)));
        }
    }
    assert_eq!(passed, []);
}

/// The host whose restart holds s3 on the lost volume in the loss scenarios of `small`, and the shards whose records
/// name it as standby.
const HOLDER: u64 = 1004;
const STOOD_FOR: [u64; 2] = [1, 2];

/// `HOLDER` holds s3 and keeps its standby roles. Each of its reports that holds s3's entry in phase `held` reads
/// health healthy and names it standby of the shards of `STOOD_FOR`. No status counts `standby-silent`, and the
/// loop names no host standby of those shards.
fn the_holder_keeps_its_standby_roles(name: &str, report: &Report) {
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "{name}: a reader refused a sealed record");
    let s3 = hosts::FAULTED as u32 + 1;
    let holds = |&(_, host, shard): &(u64, u64, u32)| (host, shard) == (HOLDER, s3);
    assert!(report.hosts.held.iter().any(holds), "{name}: H3 holds s3");
    let (mut held, mut counting) = (Vec::new(), Vec::new());
    for input in &inputs {
        let Input::Record {
            at_us,
            source,
            view,
        } = input
        else {
            continue;
        };
        if *source == "status" {
            let parts = view["zones"].as_array().expect("a status's zone parts");
            let counts = parts
                .iter()
                .filter_map(|part| part["blockers"][alarms::CAUSED].as_u64());
            let count: u64 = counts.sum();
            counting.extend((count > 0).then_some((*at_us, count)));
        } else if view["writer"]["host"] == HOLDER {
            let entries = view["entries"].as_array().expect("a report's entries");
            let holding =
                |entry: &serde_json::Value| entry["shard"] == s3 && entry["phase"] == "held";
            if !entries.iter().any(holding) {
                continue;
            }
            let waits = |entry: &&serde_json::Value| {
                entry["phase"] == "standby" && entry["role"] == "standby" && entry["named"] == true
            };
            let named: Vec<u64> = (entries.iter().filter(waits))
                .filter_map(|entry| entry["shard"].as_u64())
                .collect();
            held.push((*at_us, view["health"] == "healthy", named));
        }
    }
    assert!(
        held.len() >= 3
            && held
                .iter()
                .all(|(_, healthy, named)| *healthy && named == &STOOD_FOR),
        "{name}: three reports of H3 or more hold s3's held entry, and each reads healthy and names H3 standby \
         of shards {STOOD_FOR:?}: {held:?}"
    );
    assert_eq!(counting, [], "{name}: no status counts standby-silent");
    let named: Vec<(u32, u64)> = (report.recon.designations.iter())
        .filter(|designation| STOOD_FOR.contains(&u64::from(designation.shard)))
        .map(|designation| (designation.shard, designation.host))
        .collect();
    assert_eq!(
        named,
        [],
        "{name}: the loop names no other host standby of the shards H3 stands by for"
    );
}

fn holders_unhealthy(inputs: &mut [Input]) -> Vec<&mut serde_json::Value> {
    let mut views = Vec::new();
    for input in inputs {
        if let Input::Record { source, view, .. } = input
            && *source == "report"
            && view["writer"]["host"] == HOLDER
            && view["health"] == "unhealthy"
        {
            views.push(view);
        }
    }
    views
}

#[test]
fn standby_silent_is_permitted_only_behind_three_unhealthy_reports_of_one_boot_of_a_named_standby()
{
    use super::ended_tests::{armed, case_of};
    let detached = super::ended::Case {
        rerun: Some(hosts::HELD_RERUN_ROUNDS),
        ..case_of(None, Some((hosts::FAULTED, 20)))
    };
    let row = armed(&Config::settle(1), detached);
    let (inputs, refused) = alarms::inputs(&row.report.alarm_log);
    assert_eq!(refused, 0, "a reader refused a sealed record");
    let fired = alarms::rows(&alarms::fired(&catalog(), &inputs));
    assert!(fired.contains(alarms::CAUSED), "{fired:?}");
    let stated: Vec<&'static str> = (fired.iter())
        .filter(|row| row.as_str() != alarms::CAUSED)
        .map(|row| &*Box::leak(row.clone().into_boxed_str()))
        .collect();
    let stated = Expected::Rows(Box::leak(stated.into_boxed_slice()));
    let judged = alarms::judged(&row.report.alarm_log, &catalog(), stated, true);
    assert_eq!(
        judged,
        Verdict::Pass,
        "the one row fired beside the stated set"
    );
    assert!(alarms::yielded(&inputs));
    let mut two = inputs.clone();
    holders_unhealthy(&mut two)[1]["health"] = "healthy".into();
    assert!(!alarms::yielded(&two), "H3's second report reads healthy");
    let mut rebooted = inputs.clone();
    holders_unhealthy(&mut rebooted)[1]["writer"]["boot"] = "another".into();
    assert!(
        !alarms::yielded(&rebooted),
        "H3's second report carries another boot"
    );
    let mut unnamed = inputs.clone();
    for view in holders_unhealthy(&mut unnamed) {
        let entries = view["entries"].as_array_mut().expect("a report's entries");
        for entry in entries
            .iter_mut()
            .filter(|entry| entry["role"] == "standby")
        {
            entry["named"] = false.into();
        }
    }
    assert!(
        !alarms::yielded(&unnamed),
        "H3's reports name it standby of no shard"
    );
    let mut wider = inputs.clone();
    for input in &mut wider {
        if let Input::Record { source, view, .. } = input
            && *source == "status"
        {
            let count = &mut view["zones"][0]["blockers"][alarms::CAUSED];
            if count.as_u64() > Some(0) {
                *count = 3.into();
            }
        }
    }
    assert!(!alarms::yielded(&wider), "a status counts three shards");
}

#[test]
fn the_lone_volume_loss_fires_hold_device_and_volume_lost_and_their_controls_fail_them() {
    let rule = "the fired alarm rows differ from the scenario's expected set";
    assert_eq!(alarms::ALARM_SET, rule);
    let config = Config::lost_alone(1);
    fires_its_set_with(config, "hold-device");
    fires_its_set_with(config, "volume-lost");
    let unrecorded = planted_set(config, Plant::HeldNoRecovery, hosts::FAULTED);
    assert_eq!(unrecorded, "missing [\"hold-device\"] extra []");
    let listed = planted_set(config, Plant::LostListedHealthy, hosts::FAULTED);
    assert_eq!(
        listed, "missing [\"shard-silent\", \"volume-lost\"] extra [\"shard-blocked\"]",
        "the zone lists the lost volume healthy, so the loop replaces nothing: H3's restart holds on the lost \
         device for the rest of the run, H3 reads healthy, and the status reads s3 blocked past three statuses"
    );
    let report = run_shared(&config).expect("a run that ends");
    let sealed = sealed_holds(&report, HOLDER, hosts::FAULTED as u32 + 1);
    assert!(!sealed.is_empty(), "H3 seals s3's held entry");
    for (entry, ..) in &sealed {
        let hold = Some(crate::failover::report::RecoveryNext::Hold);
        assert_eq!(entry.recovery.next, hold, "{entry:?}");
        assert!(entry.recovery.check.is_some(), "{entry:?}");
    }
    let plant = config.hostile(Plant::HeldNoRecovery, hosts::FAULTED as u32);
    let planted = run_shared(&plant).expect("a run that ends");
    assert_eq!(
        sealed_holds(&planted, HOLDER, hosts::FAULTED as u32 + 1),
        self::unrecorded(&sealed),
        "the planted run delivers the legal run's held entry with its recovery part alone unavailable"
    );
    the_holder_keeps_its_standby_roles("lost-alone", &report);
    let silent = crate::failover::zone_loop::status::Blocker::StandbySilent;
    let runs: Vec<_> = (report.recon.runs.iter())
        .filter(|run| run.1 == silent)
        .collect();
    assert!(
        runs.is_empty(),
        "H3's hold of s3 on the lost volume moves no health bit, so no row of the run reads StandbySilent: \
         {runs:?}"
    );
    let narrower = Expected::Rows(&["hold-device", "producer-missing", "volume-lost"]);
    let judged = alarms::judged(
        &report.alarm_log,
        &catalog(),
        narrower,
        config.scenario.repairs(),
    );
    let extra = "missing [] extra [\"shard-silent\"]";
    assert_eq!(judged, Verdict::Fail(rule, extra.to_owned()));
}

#[test]
fn the_correlated_loss_fires_replacement_held_and_its_control_fails_it() {
    let rule = "the fired alarm rows differ from the scenario's expected set";
    assert_eq!(alarms::ALARM_SET, rule);
    let config = Config::correlated(1);
    fires_its_set_with(config, "replacement-held");
    let listed = planted_set(config, Plant::LostListedHealthy, hosts::FAULTED);
    assert_eq!(
        listed,
        "missing [\"replacement-held\", \"shard-silent\", \"volume-lost\"] extra []"
    );
    let report = run_shared(&config).expect("a run that ends");
    the_holder_keeps_its_standby_roles("correlated", &report);
}

#[test]
fn the_late_correlated_loss_fires_shard_silent_and_its_control_fails_it() {
    let rule = "the fired alarm rows differ from the scenario's expected set";
    assert_eq!(alarms::ALARM_SET, rule);
    let config = Config::correlated_late(1);
    let report = run_shared(&config).expect("a run that ends");
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "a reader refused a sealed record");
    let statuses = statuses_outside_warm_up(&inputs, &report.shards[hosts::FAULTED].placement)
        .unwrap_or_else(|defect| panic!("correlated-late: {defect:?}"));
    let run = silent_run(&statuses).unwrap_or_else(|defect| panic!("correlated-late: {defect:?}"));
    let window = window_of("shard-silent");
    assert_eq!(
        report.alarms(),
        Verdict::Pass,
        "{} statuses read s3 silent, of a window of {window}: {}",
        run.len(),
        report.summary()
    );
    fires_its_set_with(config, "shard-silent");
    the_holder_keeps_its_standby_roles("correlated-late", &report);
    let shipped = catalog();
    let Expected::Rows(stated) = alarms::expected(&config) else {
        panic!("the late correlated loss states its set");
    };
    let narrower = toggled(stated, "shard-silent");
    let judged = alarms::judged(&report.alarm_log, &shipped, narrower, true);
    let at = "missing [] extra [\"shard-silent\"]".to_owned();
    assert_eq!(judged, Verdict::Fail(rule, at));
    assert!(
        run.start > 0 && statuses[run.start - 1].row_class == Some("cold"),
        "the run follows a cold status of s3: {statuses:?}"
    );
    assert_eq!(
        statuses.get(run.end).map(|status| status.row_class),
        Some(None),
        "the status behind the run holds no row of s3"
    );
    assert!(
        (statuses[run.clone()].iter()).all(|status| status.silent_shards == 1),
        "s3 is the one silent shard on each status of the run: {statuses:?}"
    );
    assert!(
        run.len() >= window,
        "the run of {} statuses fills the row's window of {window}",
        run.len()
    );
    assert_eq!(
        firings(&shipped, &inputs, "shard-silent"),
        [statuses[run.start + window - 1].at_us],
        "the row fires once, on the status that fills its window"
    );
}

#[test]
fn each_replace_cell_fires_shard_silent_exactly_where_s0_reads_silent_for_the_rows_window() {
    let rule = "the fired alarm rows differ from the scenario's expected set";
    assert_eq!(alarms::ALARM_SET, rule);
    let window = window_of("shard-silent");
    let (mut unsilent, mut filled, mut wrong) = (0, 0, Vec::new());
    for cell in super::volumes::ReplaceCell::all() {
        let name = cell.name();
        let config = Config::replace(1, cell);
        let report = run_shared(&config).unwrap_or_else(|stopped| panic!("{name}: {stopped:?}"));
        let (inputs, refused) = alarms::inputs(&report.alarm_log);
        let read = cell_reading(&report, &inputs, refused);
        match read.silent {
            Some(silent) if silent >= window => filled += 1,
            Some(0) => unsilent += 1,
            _ => {}
        }
        if !read.defects.is_empty() {
            wrong.push((name, read));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} cells differ, each with the count of statuses that read s0 silent, of a window of {window}: {wrong:#?}",
        wrong.len()
    );
    assert!(
        unsilent > 0 && filled > 0,
        "{unsilent} cells read s0 silent on no status and {filled} for the window"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Defect {
    Set,
    Credit,
    Unread,
    Writers,
    Zones,
    Split,
    Run,
    Unobserved,
    Count,
    Stated,
    Firing,
    Control,
}

#[derive(Debug)]
struct Reading {
    silent: Option<usize>,
    defects: Vec<(Defect, String)>,
}

impl Reading {
    fn kinds(&self) -> Vec<Defect> {
        self.defects.iter().map(|(kind, _)| *kind).collect()
    }
}

fn cell_reading(report: &Report, inputs: &[Input], refused: u32) -> Reading {
    let Scenario::Replace(cell) = report.config.scenario else {
        panic!("{:?} is a replace cell", report.config.scenario);
    };
    let Expected::Rows(stated) = alarms::expected(&report.config) else {
        panic!("{} states its set", cell.name());
    };
    let shipped = catalog();
    let window = window_of("shard-silent");
    let mut defects = Vec::new();
    let set = report.alarms();
    if set != Verdict::Pass {
        defects.push((Defect::Set, format!("{set:?}")));
    }
    let credit = report.credit();
    if credit != Verdict::Pass {
        defects.push((Defect::Credit, format!("{credit:?}")));
    }
    if refused > 0 {
        let detail = format!("a reader refused {refused} sealed records");
        defects.push((Defect::Unread, detail));
    }
    let placed = &report.shards[0].placement;
    let read = statuses_outside_warm_up(inputs, placed).and_then(|statuses| {
        let run = silent_run(&statuses)?;
        Ok((statuses, run))
    });
    let (statuses, run) = match read {
        Ok(read) => read,
        Err(defect) => {
            defects.push(defect);
            let silent = None;
            return Reading { silent, defects };
        }
    };
    if run.is_empty() != cell.strands() {
        let detail = format!("{} statuses read s0 silent", run.len());
        defects.push((Defect::Run, detail));
    }
    if run.is_empty() {
        let cold = |status: &Status<'_>| status.row_class == Some("cold");
        let last = statuses.iter().rposition(cold);
        let behind = last.map(|last| &statuses[last + 1..]);
        let settled = |status: &Status<'_>| status.row_class.is_none();
        if !behind.is_some_and(|behind| behind.iter().any(settled)) {
            let detail = "no status outside warm-up reads s0 cold ahead of one with no row of s0";
            defects.push((Defect::Unobserved, detail.to_owned()));
        }
    }
    let counts = statuses[run.clone()].iter();
    let counts: Vec<u64> = counts.map(|status| status.silent_shards).collect();
    if counts.iter().any(|&count| count != 1) {
        let detail = format!("the zone counts {counts:?} silent shards on the run");
        defects.push((Defect::Count, detail));
    }
    let fills = run.len() >= window;
    if stated.contains(&"shard-silent") != fills {
        defects.push((Defect::Stated, format!("the set states {stated:?}")));
    }
    let due = Vec::from_iter(fills.then(|| statuses[run.start + window - 1].at_us));
    let fired = firings(&shipped, inputs, "shard-silent");
    if fired != due {
        defects.push((Defect::Firing, firing_detail(&fired, &due)));
    }
    if !fills && !run.is_empty() && !stated.contains(&"shard-silent") {
        let wider = toggled(stated, "shard-silent");
        let judged = alarms::judged(&report.alarm_log, &shipped, wider, true);
        let at = "missing [\"shard-silent\"] extra []".to_owned();
        if judged != Verdict::Fail(alarms::ALARM_SET, at) {
            defects.push((Defect::Control, format!("{judged:?}")));
        }
    }
    let silent = Some(run.len());
    Reading { silent, defects }
}

fn firing_detail(fired: &[u64], due: &[u64]) -> String {
    format!("the row fired at {fired:?}, and the run fills its window at {due:?}")
}

fn legal_replace_cell(name: &str) -> (Report, Vec<Input>) {
    let cells = super::volumes::ReplaceCell::all();
    let cell = cells.into_iter().find(|cell| cell.name() == name);
    let config = Config::replace(1, cell.expect("a replace cell of that name"));
    let report = run_shared(&config).unwrap_or_else(|stopped| panic!("{name}: {stopped:?}"));
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    let legal = cell_reading(&report, &inputs, refused);
    assert_eq!(legal.kinds(), [], "{name}: {legal:?}");
    (report, inputs)
}

fn silent_inputs(report: &Report, inputs: &[Input]) -> (Vec<usize>, Option<usize>) {
    let placed = &report.shards[0].placement;
    let statuses = statuses_outside_warm_up(inputs, placed).expect("one writer's statuses");
    let run = silent_run(&statuses).expect("one silent run");
    let behind = statuses.get(run.end).map(|status| status.input);
    let silent = statuses[run].iter().map(|status| status.input);
    (silent.collect(), behind)
}

fn status_view(inputs: &mut [Input], input: usize) -> &mut serde_json::Value {
    match &mut inputs[input] {
        Input::Record { view, .. } => view,
        Input::Tick { .. } => panic!("input {input} is a status"),
    }
}

fn inputs_without(inputs: &[Input], removed: &[usize]) -> Vec<Input> {
    let kept = inputs.iter().enumerate();
    let kept = kept.filter(|(input, _)| !removed.contains(input));
    kept.map(|(_, input)| input.clone()).collect()
}

#[test]
fn a_replace_cell_whose_report_holds_no_crash_fails_its_reading_by_the_crash_witness() {
    let (mut report, inputs) = legal_replace_cell("replace-replacement-acknowledged");
    assert!(!report.volumes.crashed.is_empty());
    report.volumes.crashed.clear();
    let read = cell_reading(&report, &inputs, 0);
    let missing = format!("{:?}", Verdict::Unrun(hosts::CRASH_CELL));
    assert_eq!(read.defects, [(Defect::Credit, missing)]);
}

#[test]
fn a_replace_cell_whose_statuses_two_writers_seal_fails_its_reading_ahead_of_its_run() {
    let (report, mut inputs) = legal_replace_cell("replace-replacement-acknowledged");
    let (silent, _) = silent_inputs(&report, &inputs);
    let writer = &mut status_view(&mut inputs, silent[silent.len() / 2])["writer"]["host"];
    let host = writer.as_u64().expect("a status's writer");
    *writer = (host + 1).into();
    let read = cell_reading(&report, &inputs, 0);
    let detail = format!("reconcilers {host} and {} seal the statuses", host + 1);
    assert_eq!(read.defects, [(Defect::Writers, detail)]);
    assert_eq!(read.silent, None);
}

#[test]
fn a_replace_cell_fails_its_reading_with_its_silent_statuses_removed_uncounted_or_one_short() {
    let (report, inputs) = legal_replace_cell("replace-replacement-acknowledged");
    let (silent, _) = silent_inputs(&report, &inputs);
    let window = window_of("shard-silent");
    assert!(silent.len() >= window);
    let removed = inputs_without(&inputs, &silent);
    assert_eq!(removed.len(), inputs.len() - silent.len());
    let read = cell_reading(&report, &removed, 0);
    let wanted = (Some(0), vec![Defect::Run, Defect::Stated]);
    assert_eq!((read.silent, read.kinds()), wanted);
    let shipped = catalog();
    for (kept, fires) in [(window - 1, 0), (window, 1)] {
        let cut = inputs_without(&inputs, &silent[kept..]);
        assert_eq!(
            firings(&shipped, &cut, "shard-silent").len(),
            fires,
            "{kept}"
        );
        let read = cell_reading(&report, &cut, 0);
        assert_eq!(read.silent, Some(kept));
        assert_eq!(read.kinds().contains(&Defect::Stated), fires == 0, "{kept}");
    }
    let mut uncounted = inputs.clone();
    for &input in &silent {
        status_view(&mut uncounted, input)["zones"][0]["classes"]["silent"] = 0.into();
    }
    let read = cell_reading(&report, &uncounted, 0);
    let wanted = (Some(silent.len()), vec![Defect::Count, Defect::Firing]);
    assert_eq!((read.silent, read.kinds()), wanted);
}

#[test]
fn a_filled_replace_cell_fails_its_reading_by_the_firing_with_the_zone_count_one_status_late() {
    let (report, mut inputs) = legal_replace_cell("replace-flip-lost");
    let window = window_of("shard-silent");
    let (silent, behind) = silent_inputs(&report, &inputs);
    assert!(silent.len() >= window);
    let behind = behind.expect("a status behind the run");
    status_view(&mut inputs, silent[0])["zones"][0]["classes"]["silent"] = 0.into();
    status_view(&mut inputs, behind)["zones"][0]["classes"]["silent"] = 1.into();
    let (kept, _) = silent_inputs(&report, &inputs);
    assert_eq!(kept, silent, "the rows of s0 stand as the run sealed them");
    let read = cell_reading(&report, &inputs, 0);
    let due = at(&inputs[silent[window - 1]]);
    let late = at(&inputs[*silent.get(window).unwrap_or(&behind)]);
    let firing = (Defect::Firing, firing_detail(&[late], &[due]));
    assert!(read.defects.contains(&firing), "{read:?}");
    assert_eq!(read.kinds(), [Defect::Count, Defect::Firing]);
}

#[test]
fn a_filled_replace_cell_whose_statuses_name_another_zone_fails_its_reading_ahead_of_its_run() {
    let (report, mut inputs) = legal_replace_cell("replace-flip-lost");
    let shipped = catalog();
    let fired = firings(&shipped, &inputs, "shard-silent");
    assert_eq!(fired.len(), 1);
    let zone = report.shards[0].placement.zone.0;
    for record in &mut inputs {
        if let Input::Record {
            source: "status",
            view,
            ..
        } = record
        {
            view["zones"][0]["zone"] = (zone + 1).into();
        }
    }
    assert_eq!(
        firings(&shipped, &inputs, "shard-silent"),
        fired,
        "the row fires at the same time in the series of the other zone"
    );
    let read = cell_reading(&report, &inputs, 0);
    let other = zone + 1;
    let detail =
        format!("a status holds the part of zone {other}, and the shard stands in zone {zone}");
    assert_eq!(read.defects, [(Defect::Zones, detail)]);
    assert_eq!(read.silent, None);
}

#[test]
fn a_landed_flip_cell_fails_its_reading_with_its_cold_or_its_settled_statuses_removed() {
    let (report, inputs) = legal_replace_cell("replace-flip-acknowledged");
    let placed = &report.shards[0].placement;
    let statuses = statuses_outside_warm_up(&inputs, placed).expect("one writer's statuses");
    let cold = |status: &Status<'_>| status.row_class == Some("cold");
    let last = statuses.iter().rposition(cold).expect("a cold status");
    let behind = statuses[last + 1..].iter();
    let settled = behind.filter(|status| status.row_class.is_none());
    let settled: Vec<usize> = settled.map(|status| status.input).collect();
    let cold = statuses.iter().filter(|status| cold(status));
    let cold: Vec<usize> = cold.map(|status| status.input).collect();
    assert!(!settled.is_empty() && settled.len() < statuses.len() - cold.len());
    for removed in [cold, settled] {
        let read = cell_reading(&report, &inputs_without(&inputs, &removed), 0);
        let wanted = (Some(0), vec![Defect::Unobserved]);
        assert_eq!((read.silent, read.kinds()), wanted, "{read:?}");
    }
}

fn toggled(stated: &[&'static str], row: &'static str) -> Expected {
    let mut rows: Vec<&'static str> = stated.to_vec();
    rows.retain(|held| *held != row);
    if rows.len() == stated.len() {
        rows.push(row);
    }
    Expected::Rows(Vec::leak(rows))
}

fn firings(catalog: &serde_json::Value, inputs: &[Input], row: &str) -> Vec<u64> {
    let fired = alarms::fired(catalog, inputs);
    let fired = fired.iter().filter(|fired| fired.row == row);
    fired.map(|fired| fired.at_us).collect()
}

#[derive(Debug)]
struct Status<'a> {
    input: usize,
    at_us: u64,
    row_class: Option<&'a str>,
    silent_shards: u64,
}

fn statuses_outside_warm_up<'a>(
    inputs: &'a [Input],
    placed: &topology::Placement,
) -> Result<Vec<Status<'a>>, (Defect, String)> {
    let shard = placed.shard.get();
    let mut statuses = Vec::new();
    let mut writer = None;
    for (input, record) in inputs.iter().enumerate() {
        let Input::Record {
            at_us,
            source,
            view,
        } = record
        else {
            continue;
        };
        if *source != "status" {
            continue;
        }
        let host = view["writer"]["host"].as_u64().expect("a status's writer");
        let first = *writer.get_or_insert(host);
        if first != host {
            let detail = format!("reconcilers {first} and {host} seal the statuses");
            return Err((Defect::Writers, detail));
        }
        let zones = view["zones"].as_array().expect("a status's zone parts");
        let [zone] = zones.as_slice() else {
            let detail = format!("a status holds {} zone parts", zones.len());
            return Err((Defect::Zones, detail));
        };
        if zone["zone"] != placed.zone.0 {
            let (other, own) = (&zone["zone"], placed.zone.0);
            let detail = format!(
                "a status holds the part of zone {other}, and the shard stands in zone {own}"
            );
            return Err((Defect::Zones, detail));
        }
        let warm_up = zone["flags"]["warm-up"].as_bool();
        if warm_up.expect("the warm-up flag") {
            continue;
        }
        let rows = zone["rows"].as_array().expect("a part's rows");
        let row = rows.iter().find(|row| row["shard"] == shard);
        let silent_shards = zone["classes"]["silent"].as_u64();
        statuses.push(Status {
            input,
            at_us: *at_us,
            row_class: row.map(|row| row["class"].as_str().expect("a row's class")),
            silent_shards: silent_shards.expect("the silent count"),
        });
    }
    Ok(statuses)
}

fn silent_run(statuses: &[Status<'_>]) -> Result<std::ops::Range<usize>, (Defect, String)> {
    let silent = |status: &Status<'_>| status.row_class == Some("silent");
    let Some(first) = statuses.iter().position(silent) else {
        return Ok(0..0);
    };
    let count = statuses.iter().filter(|status| silent(status)).count();
    let span = first..first + count;
    if !statuses[span.clone()].iter().all(silent) {
        let classes: Vec<_> = statuses.iter().map(|status| status.row_class).collect();
        let detail = format!("the silent statuses of the shard form several runs: {classes:?}");
        return Err((Defect::Split, detail));
    }
    Ok(span)
}

/// The two figures of a loss run's silent span, from `log`'s sealed statuses in receive order. The first is the
/// series the row `shard-silent` evaluates: over each writer host and zone, the longest run of that host's statuses
/// on which the zone's count of silent shards is positive. The second is the longest run, in one writer host's
/// statuses, on which the exception row of the shard `lost` of zone `zone` reads `Silent`. A series is its writer
/// host's and holds through that host's boots, as the row's is: a restarted loop's statuses go on with the run its
/// earlier boot left. A status whose zone part reads warm-up neither counts nor ends a run: the row's guard holds on
/// it, and a held record leaves the row's series as it stands. A status of the host that holds no part of the zone
/// ends both runs, as the row reads a missing part quiet.
fn silent_runs(
    log: &AlarmLog,
    (zone, lost): (
        crate::failover::standbys::Zone,
        crate::net::ownership::Shard,
    ),
) -> (usize, usize) {
    use crate::failover::report::status::{CLASSES, Class, StatusReader, tests as status};
    let silent = CLASSES.iter().position(|class| *class == Class::Silent);
    let silent = silent.expect("the table lists the silent class");
    let mut reader = StatusReader::default();
    let mut series: Vec<(
        (
            crate::failover::records::Host,
            crate::failover::standbys::Zone,
        ),
        (usize, usize),
    )> = Vec::new();
    let mut longest = (0, 0);
    for sealed in (log.sealed.iter()).filter(|sealed| sealed.source == Source::Status) {
        let accepted = reader.accept(&sealed.bytes, status::key_of);
        let accepted = accepted.expect("a sealed status the reader accepts");
        let host = accepted.writer.host;
        for part in &accepted.zones {
            let key = (host, part.zone);
            if series.iter().all(|(of, _)| *of != key) {
                series.push((key, (0, 0)));
            }
        }
        let own = series.iter_mut().filter(|(key, _)| key.0 == host);
        for ((_, of), run) in own {
            match accepted.zones.iter().find(|part| part.zone == *of) {
                Some(part) if part.flags.warm_up => {}
                Some(part) => {
                    let row = part.rows.iter().find(|row| row.shard == lost);
                    let cell = *of == zone && row.is_some_and(|row| row.class == Class::Silent);
                    run.0 = if part.classes[silent] > 0 {
                        run.0 + 1
                    } else {
                        0
                    };
                    run.1 = if cell { run.1 + 1 } else { 0 };
                }
                None => *run = (0, 0),
            }
            longest = (longest.0.max(run.0), longest.1.max(run.1));
        }
    }
    longest
}

/// Whether `scenario` loses a volume: the lone loss, the two correlated losses and the replacement crash cells.
fn loses_a_volume(scenario: Scenario) -> bool {
    let correlated = matches!(scenario, Scenario::Correlated | Scenario::CorrelatedLate);
    correlated || matches!(scenario, Scenario::LostAlone | Scenario::Replace(_))
}

/// Holds the run `report` of the loss scenario `config`, named `name`, to the ground of `shard-silent`. Behind the
/// flip to the replacement, which waits for the lost volume's detach to settle, the lost volume's shard has no live
/// owner's entry until its owner's cold start reports. The check counts that span from the run's sealed statuses as
/// the row counts it ([`silent_runs`]) and reads the row's window from the shipped catalog: the scenario's stated set
/// holds the row where the count reaches the window and lacks it where the count stays under it; where the set holds
/// the row, the lost volume's own shard reads `Silent` for the window; and the run fires its stated set and holds its
/// scenario's outcome and credit.
///
/// The span follows where the flip's round lands in the hosts' report period, so a change that moves the flip can
/// move a scenario across the window. The first assertion then fails with the scenario's name and its figures: where
/// the two figures agree, the lost volume's shard is the one silent and the scenario's stated set is the side to
/// change; where they part, another shard or another writer's series carries the count, and the run is the side to
/// read.
fn holds_shard_silent_to_its_ground(name: &str, config: &Config, report: &Report) {
    let window = window_of("shard-silent");
    // The cell whose volume the scenario loses: the faulted cell of `small`, and s0 of `tiny` for a replacement cell.
    let lost = match config.scenario {
        Scenario::Replace(_) => 0,
        _ => hosts::FAULTED,
    };
    let placement = report.shards[lost].placement;
    let (silent, cell) = silent_runs(&report.alarm_log, (placement.zone, placement.shard));
    let Expected::Rows(rows) = alarms::expected(config) else {
        panic!("{name} states its set");
    };
    let states = rows.contains(&"shard-silent");
    assert_eq!(
        states,
        silent >= window,
        "{name}: one writer's statuses count a silent shard of one zone on {silent} in a row at the most, and read \
         cell {lost} silent on {cell}, against the row's window of {window}; the scenario's stated set {} \
         shard-silent",
        if states { "holds" } else { "lacks" }
    );
    assert!(
        !states || cell >= window,
        "{name}: cell {lost}, whose volume is lost, reads silent on {cell} statuses in a row at the most, under the \
         row's window of {window}, while a zone's count reaches it on {silent}"
    );
    assert_eq!(
        report.alarms(),
        Verdict::Pass,
        "{name}: {}",
        report.summary()
    );
    assert_eq!(
        member(report),
        Verdict::Pass,
        "{name}: {}",
        report.summary()
    );
    assert!(credited(report), "{name}: {}", report.summary());
    let (inputs, _) = alarms::inputs(&report.alarm_log);
    let fires = alarms::rows(&alarms::fired(&catalog(), &inputs)).contains(alarms::CAUSED);
    assert!(
        !fires,
        "{name}: a hold on a lost volume moves no health bit, so no loss scenario fires standby-silent"
    );
    if !matches!(config.scenario, Scenario::Replace(_)) {
        the_holder_keeps_its_standby_roles(name, report);
    }
}

/// Whether the fast tier of the volume cases runs replacement cell `cell`: one ending of each boundary, the ending
/// turning with the boundary's place in the table, and the committed and the lost ending of the two boundaries at
/// the created volume.
fn on_the_fast_tier(cell: super::volumes::ReplaceCell) -> bool {
    use super::reconcile::Ending;
    use super::volumes::Boundary;
    let code = usize::from(cell.code());
    let turning = code % 3 == (code / 3) % 3;
    let created = matches!(
        cell.boundary,
        Boundary::CreateIssued | Boundary::CreateCreated
    );
    turning || (created && cell.ending != Ending::Acknowledged)
}

/// Each scenario of a volume loss that the fast tier runs states `shard-silent` exactly where the row has its
/// ground on the scenario's scheduled root ([`holds_shard_silent_to_its_ground`]): the lone loss, the two
/// correlated losses and the replacement crash cells of the fast tier. The scheduled case holds every loss
/// scenario, the other replacement cells among them, to the same check.
#[test]
fn each_loss_scenario_states_shard_silent_exactly_where_a_silent_run_reaches_the_rows_window() {
    let losses = scenarios()
        .into_iter()
        .filter(|(_, config)| match config.scenario {
            Scenario::Replace(cell) => on_the_fast_tier(cell),
            scenario => loses_a_volume(scenario),
        });
    let mut ran = 0;
    for (name, config) in losses {
        let report = run_shared(&config).expect("a run that ends");
        holds_shard_silent_to_its_ground(&name, &config, &report);
        ran += 1;
    }
    // The three losses of `small` and the ten replacement cells of the fast tier.
    assert_eq!(ran, 13);
}

/// The counter of the silent-run check over built series ([`silent_runs`]): seven statuses of one writer host, each
/// with one part of one zone that counts one silent shard and holds that shard's row. With the sixth in warm-up the
/// zone's count and the shard's row each read six in a row, since a warm-up status neither counts nor ends a run.
/// With the sixth quiet they read five. With the first three under one boot and the other four under the host's
/// next, the fourth in warm-up as a restarted loop's first is, the reference evaluator fires `shard-silent` over the
/// statuses, whose series is the host's through its boots, and the two figures read the row's window.
#[test]
fn a_warm_up_status_neither_counts_nor_ends_a_silent_run_and_a_quiet_status_ends_it() {
    use crate::failover::report::status::{CLASSES, Class, ZonePart, tests as status};
    let silent = CLASSES.iter().position(|class| *class == Class::Silent);
    let silent = silent.expect("the table lists the silent class");
    let part = || {
        let mut part = status::sample(1, 4);
        part.rows.retain(|row| row.class == Class::Silent);
        part.classes = [0; CLASSES.len()];
        part.classes[silent] = 1;
        (
            part.owners_lost_unfenced,
            part.owners_lost_unfenced_replaced,
        ) = (0, 0);
        part
    };
    let (zone, shard) = (part().zone, part().rows[0].shard);
    let log_of = |second: Option<u64>, altered: u64, alter: &dyn Fn(&mut ZonePart)| {
        let mut writer = status::writer();
        let mut log = AlarmLog::default();
        for at in 0..7u64 {
            if second == Some(at) {
                writer = status::writer_at([0x3D; 16]);
            }
            let mut part = part();
            if at == altered {
                alter(&mut part);
            }
            let (stamp, elapsed) = (1_750_000_000_000_000 + at, at * 1_000_000);
            let sealed = writer.seal(&[part], stamp, elapsed);
            log.receive(Source::Status, at, &sealed.expect("a sealed status"));
        }
        log
    };
    let runs = |log: &AlarmLog| silent_runs(log, (zone, shard));
    let warm_up = |part: &mut ZonePart| part.flags.warm_up = true;
    assert_eq!(runs(&log_of(None, 5, &warm_up)), (6, 6));
    let quiet = |part: &mut ZonePart| {
        part.classes[silent] = 0;
        part.rows.clear();
    };
    assert_eq!(runs(&log_of(None, 5, &quiet)), (5, 5));
    let restarted = log_of(Some(3), 3, &warm_up);
    let (inputs, refused) = alarms::inputs(&restarted);
    assert_eq!(refused, 0);
    let fired = alarms::rows(&alarms::fired(&catalog(), &inputs));
    assert!(fired.contains("shard-silent"), "{fired:?}");
    let window = window_of("shard-silent");
    assert_eq!(runs(&restarted), (window, window));
}

/// The forged-report scenario fires its stated set, `report-forged`: H2's first report after the boot reaches the
/// zone loop with its tag altered, the loop refuses it and counts the refused tag, and H2's next report reaches it
/// intact. The scenario's witness needs both halves: the altered report put before the loop, which the host log
/// counts, and the loop's refusal, which a sealed status counts. The run's report reads the witness missing with
/// the host log's count zeroed, and it reads it missing when it keeps the records sealed before the first status
/// that counts the refused tag and none after. Under `ForgeUndelivered` (code 102) the altered report never reaches
/// the loop: the run's records judged against the scenario's set read that row missing, its log counts no forged
/// report, its statuses count no refused tag, and its scenario's witness reads missing.
#[test]
fn the_forged_report_scenario_fires_report_forged_and_its_control_fails_it() {
    let rule = "the fired alarm rows differ from the scenario's expected set";
    assert_eq!(alarms::ALARM_SET, rule);
    assert_eq!(hosts::FORGED, "witness forged-report missing");
    fires_its_set_with(Config::forged(1), "report-forged");
    let report = run_shared(&Config::forged(1)).expect("a run that ends");
    assert_eq!(report.hosts.forged, 1);
    assert_eq!(alarms::refused_tags(&report.alarm_log), 1);
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let missing = Verdict::Unrun(hosts::FORGED);
    let mut uncounted = report.clone();
    uncounted.hosts.forged = 0;
    assert_eq!(hosts::expected(&uncounted), missing, "no altered report");
    // The records up to the first status that counts the refused tag, that status left out.
    let counted = |records: usize| {
        let mut log = report.alarm_log.clone();
        log.sealed.truncate(records);
        alarms::refused_tags(&log)
    };
    let records = report.alarm_log.sealed.len();
    let first = (1..=records).find(|&records| counted(records) == 1);
    let mut unrefused = report.clone();
    let before = first.expect("a status that counts the refused tag") - 1;
    unrefused.alarm_log.sealed.truncate(before);
    let kept = &unrefused.alarm_log.sealed;
    let statuses = kept.iter().filter(|sealed| sealed.source == Source::Status);
    assert!(statuses.count() > 0, "statuses sealed before the refusal");
    assert_eq!(alarms::refused_tags(&unrefused.alarm_log), 0);
    assert_eq!(hosts::expected(&unrefused), missing, "no refused tag");
    let at = planted_set(
        Config::forged(1),
        Plant::ForgeUndelivered,
        hosts::FORGED_MEMBER,
    );
    assert_eq!(at, "missing [\"report-forged\"] extra []");
    let plant = Config::forged(1).hostile(Plant::ForgeUndelivered, hosts::FORGED_MEMBER as u32);
    let undelivered = run_shared(&plant).expect("a run that ends");
    assert_eq!(undelivered.hosts.forged, 0, "{}", undelivered.summary());
    assert_eq!(alarms::refused_tags(&undelivered.alarm_log), 0);
    assert_eq!(
        hosts::expected(&undelivered),
        missing,
        "{}",
        undelivered.summary()
    );
}

/// The foreign-attachment scenario fires its stated set: s0's volume is listed attached to an instance no host runs,
/// s0's owner reads its listing foreign (`enumeration-foreign`) and withdraws with a flip request, so s0 carries
/// `RetirementRequested` (`retirement-requested`, `shard-blocked`). Its scenario's outcome and witnesses hold, and its
/// credit fails by the flip request with no volume lost, as the foreign registrant's does. Under `ForeignUnlisted`
/// (code 103) the zone double lists no foreign attachment, and the run's records judged against the scenario's set
/// read every row of it missing.
#[test]
fn the_foreign_attachment_scenario_fires_enumeration_foreign_and_its_control_fails_it() {
    let rule = "the fired alarm rows differ from the scenario's expected set";
    assert_eq!(alarms::ALARM_SET, rule);
    let config = Config::foreign_attach(1);
    let report = run_shared(&config).expect("a run that ends");
    assert_eq!(report.alarms(), Verdict::Pass, "{}", report.summary());
    assert_eq!(
        hosts::expected(&report),
        Verdict::Pass,
        "{}",
        report.summary()
    );
    assert_eq!(report.credit().rule(), Some(oracles::FLIP_REQUEST));
    let stated = alarms::expected(&config);
    assert!(matches!(stated, Expected::Rows(rows) if rows.contains(&"enumeration-foreign")));
    let at = planted_set(config, Plant::ForeignUnlisted, 0);
    let missing =
        "missing [\"enumeration-foreign\", \"retirement-requested\", \"shard-blocked\"] extra []";
    assert_eq!(at, missing);
}

/// The store-instance scenario fires its stated set, `store-instance-change`: the record view of s4's acknowledged
/// boot tenure reads its shard record under another namespace, the duties' store client withdraws for the change, and
/// s4's entry reports it; the tenure ends `Rerun(Withdrawn)` and its host recovers s4 again. Its outcome and witnesses
/// hold; as a store-kill run it earns no credit. Under `NamespaceUnserved` (code 104) the read returns the record
/// under the store's own namespace, and the run's records judged against the scenario's set read that row missing.
#[test]
fn the_store_instance_scenario_fires_store_instance_change_and_its_control_fails_it() {
    let rule = "the fired alarm rows differ from the scenario's expected set";
    assert_eq!(alarms::ALARM_SET, rule);
    assert_eq!(
        hosts::NAMESPACE_REPORTED,
        "witness namespace-alarm-reported missing"
    );
    assert_eq!(hosts::NAMESPACE_RERAN, "witness namespace-rerun missing");
    let config = Config::record_namespace(1);
    let report = run_shared(&config).expect("a run that ends");
    assert_eq!(report.alarms(), Verdict::Pass, "{}", report.summary());
    assert_eq!(
        hosts::expected(&report),
        Verdict::Pass,
        "{}",
        report.summary()
    );
    assert_eq!(report.credit(), Verdict::Unrun(super::HOSTILE));
    let stated = alarms::expected(&config);
    assert!(matches!(stated, Expected::Rows(rows) if rows.contains(&"store-instance-change")));
    let at = planted_set(config, Plant::NamespaceUnserved, hosts::DUTY_CELL);
    assert_eq!(at, "missing [\"store-instance-change\"] extra []");
    // The report whose sealed entries name a regression where the run named the namespace, and the report with the
    // withdrawn tenure's teardown removed, each read their witness missing.
    let mut regression = report.clone();
    for store in &mut regression.hosts.stores {
        if store.watermark == crate::failover::report::Watermark::Namespace {
            store.watermark = crate::failover::report::Watermark::Regression;
        }
    }
    assert_eq!(
        hosts::expected(&regression),
        Verdict::Unrun(hosts::NAMESPACE_REPORTED)
    );
    let mut untorn = report.clone();
    let shard = untorn.shards[hosts::DUTY_CELL].placement.shard.get();
    untorn.duties.torn.retain(|(at, ..)| *at != shard);
    assert_eq!(
        hosts::expected(&untorn),
        Verdict::Unrun(hosts::NAMESPACE_RERAN)
    );
}

/// The two reconciler-read scenarios fire their stated sets: the loop's next read of s0's shard record once every
/// shard booted returns it under another namespace, or at its version before the last; the loop's store client
/// withdraws, the tick's status names the alarm (`store-instance-change-reconciler`, `store-regression-reconciler`),
/// and the loop's incarnation ends as the service's run ends with exit 3; the operator's restart opens a new client
/// over the same watermark. Their outcomes and witnesses hold; as store-kill runs they earn no credit. Under
/// `ReconcilerReadUnaimed` (code 110) the script carries no aimed read and the loop reads the record as the store
/// holds it: each run's records judged against its scenario's set read its row missing, and its scenario's witness
/// reads missing, as it does for a withdrawn tick that named the other read's alarm.
#[test]
fn the_reconciler_read_scenarios_fire_the_reconciler_store_rows_and_their_control_fails_them() {
    let rule = "the fired alarm rows differ from the scenario's expected set";
    assert_eq!(alarms::ALARM_SET, rule);
    assert_eq!(
        hosts::RECONCILER_READ,
        "witness reconciler-aimed-read missing"
    );
    assert_eq!(
        hosts::LOOP_WITHDRAWN,
        "witness loop-withdrawn-and-restarted missing"
    );
    let rows = [
        (true, "store-instance-change-reconciler"),
        (false, "store-regression-reconciler"),
    ];
    for (namespace, row) in rows {
        let config = Config::reconciler_read(1, namespace);
        let report = run_shared(&config).expect("a run that ends");
        assert_eq!(report.alarms(), Verdict::Pass, "{}", report.summary());
        assert_eq!(
            hosts::expected(&report),
            Verdict::Pass,
            "{}",
            report.summary()
        );
        assert_eq!(report.credit(), Verdict::Unrun(super::HOSTILE), "{row}");
        let stated = alarms::expected(&config);
        assert!(
            matches!(stated, Expected::Rows(&[only]) if only == row),
            "{stated:?}"
        );
        let at = planted_set(config, Plant::ReconcilerReadUnaimed, 0);
        assert_eq!(at, format!("missing [{row:?}] extra []"));
        let plant = config.hostile(Plant::ReconcilerReadUnaimed, 0);
        let unaimed = run_shared(&plant).expect("a run that ends");
        assert_eq!(
            hosts::expected(&unaimed),
            Verdict::Unrun(hosts::RECONCILER_READ),
            "{row}"
        );
        // A withdrawn incarnation whose tick named the other read's alarm reads its witness missing.
        use crate::failover::report::status::StoreAlarm;
        let mut other = report.clone();
        other.recon.withdrawn_alarms = vec![match namespace {
            true => StoreAlarm::Regression,
            false => StoreAlarm::Namespace,
        }];
        assert_eq!(
            hosts::expected(&other),
            Verdict::Unrun(hosts::LOOP_WITHDRAWN),
            "{row}"
        );
    }
}

/// The quorum-loss witnesses bind to H4's outage. The run's `quorum-unreachable` run of s2 starts while H4 is down,
/// and H5's recovery of s2 became active after H4's return: it counts more than `QUORUM_DOWN_ROUNDS` rounds from the
/// crash. The report altered so that every such run of s2 starts at H4's return reads the blocker witness `Unrun`,
/// and the report altered so that H5's recovery of s2 counts `QUORUM_DOWN_ROUNDS` rounds, the count of a session
/// that read active in H4's last outage turn, reads the takeover witness `Unrun`, with the alarm rows and the
/// takeover log unchanged.
#[test]
fn the_quorum_loss_witnesses_read_unrun_outside_h4s_outage() {
    let report = run_shared(&Config::quorum_loss(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    // The takeover witness reads s2's seeded standby from the history row that names s2: a copy with that row in
    // another place among the rows is judged as the run is.
    let mut moved = report.clone();
    moved.evidence.histories.swap(0, hosts::QUORUM_CELL);
    assert_eq!(hosts::expected(&moved), Verdict::Pass);
    let down = report.hosts.fired[1].expect("H4's crash");
    assert_eq!(
        report.hosts.fired[0],
        Some(down),
        "H0 and H4 crash together"
    );
    let back = down + hosts::QUORUM_DOWN_ROUNDS;
    let s2 = hosts::QUORUM_CELL as u32 + 1;
    let quorum = crate::failover::zone_loop::status::Blocker::QuorumUnreachable;
    let runs: Vec<_> = (report.recon.runs.iter())
        .filter(|&&(shard, blocker, ..)| shard == s2 && blocker == quorum)
        .collect();
    assert!(
        runs.iter()
            .any(|&&(_, _, from, _)| (down..back).contains(&from)),
        "{runs:?}"
    );
    let mut late = report.clone();
    for run in &mut late.recon.runs {
        if (run.0, run.1) == (s2, quorum) {
            run.2 = back;
        }
    }
    assert_eq!(
        hosts::expected(&late),
        Verdict::Unrun(hosts::QUORUM_UNREACHABLE)
    );
    let standby = report.evidence.histories[hosts::QUORUM_CELL].1[0].standby;
    let mut early = report.clone();
    let recoveries = &mut early.shards[hosts::QUORUM_CELL].recoveries;
    let taken = (recoveries.iter_mut()).filter(|recovery| Some(recovery.host) == standby);
    let mut altered = 0;
    for recovery in taken {
        assert!(recovery.rounds > hosts::QUORUM_DOWN_ROUNDS, "{recovery:?}");
        recovery.rounds = hosts::QUORUM_DOWN_ROUNDS;
        altered += 1;
    }
    assert_eq!(altered, 1, "H5's one recovery of s2");
    assert_eq!(
        hosts::expected(&early),
        Verdict::Unrun("witness takeovers missing")
    );
}

/// The quorum-loss blocker witness bounds the shards that entered `quorum-unreachable` to s2. With H0 and H4 lost,
/// the possible probers of s2's standby H5 stand in one partition, and those of every other lost shard's standby in
/// two, so the run's rows name s2 alone. The report with one more `quorum-unreachable` row, for s0, reads the
/// witness `Unrun`, and so does the report whose rows of s2 name s0 in its place; the status-row runs, which the
/// witness's other clause reads, are unchanged in both.
#[test]
fn the_quorum_loss_blocker_witness_reads_unrun_unless_s2_alone_entered_quorum_unreachable() {
    let report = run_shared(&Config::quorum_loss(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let (s0, s2) = (1, hosts::QUORUM_CELL as u32 + 1);
    let quorum = crate::failover::zone_loop::status::Blocker::QuorumUnreachable;
    let rows = |report: &Report| -> Vec<u32> {
        (report.recon.blockers.iter())
            .filter(|(_, _, blocker, _)| *blocker == quorum)
            .map(|(_, shard, ..)| *shard)
            .collect()
    };
    let entered = rows(&report);
    assert!(
        !entered.is_empty() && entered.iter().all(|shard| *shard == s2),
        "{entered:?}"
    );
    let mut wider = report.clone();
    let (seq, .., refusal) = *(wider.recon.blockers.iter())
        .find(|(_, shard, blocker, _)| (*shard, *blocker) == (s2, quorum))
        .expect("s2's row");
    wider.recon.blockers.push((seq, s0, quorum, refusal));
    let mut moved = report.clone();
    for row in &mut moved.recon.blockers {
        if (row.1, row.2) == (s2, quorum) {
            row.1 = s0;
        }
    }
    assert_eq!((rows(&wider), rows(&moved)), (vec![s2, s0], vec![s0]));
    let unrun = Verdict::Unrun(hosts::QUORUM_UNREACHABLE);
    assert_eq!(
        [hosts::expected(&wider), hosts::expected(&moved)],
        [unrun.clone(), unrun]
    );
}

/// The quorum-loss takeover witness judges the takeover's own recovery, H5's first recovery of s2. Control: the
/// report altered so that this recovery counts `QUORUM_DOWN_ROUNDS` rounds, as a session that read active in H4's
/// last outage turn does, followed by a later recovery of s2 by H5 that counts more than `QUORUM_DOWN_ROUNDS` rounds
/// after a crash, reads the takeover witness `Unrun`, with the takeover log unchanged. The later recovery alone,
/// appended to the unaltered report, leaves the verdict `Pass`.
#[test]
fn control_an_early_takeover_with_a_later_recovery_of_h5_fails_the_quorum_loss_takeover_witness() {
    let report = run_shared(&Config::quorum_loss(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let standby = report.evidence.histories[hosts::QUORUM_CELL].1[0].standby;
    let recoveries = &report.shards[hosts::QUORUM_CELL].recoveries;
    let taken = (recoveries.iter()).position(|recovery| Some(recovery.host) == standby);
    let taken = taken.expect("H5's recovery of s2");
    let later = recoveries[taken];
    assert!(later.after_crash && later.rounds > hosts::QUORUM_DOWN_ROUNDS);
    let mut restarted = report.clone();
    restarted.shards[hosts::QUORUM_CELL].recoveries.push(later);
    assert_eq!(hosts::expected(&restarted), Verdict::Pass);
    let mut early = restarted;
    early.shards[hosts::QUORUM_CELL].recoveries[taken].rounds = hosts::QUORUM_DOWN_ROUNDS;
    assert_eq!(
        hosts::expected(&early),
        Verdict::Unrun("witness takeovers missing")
    );
}

/// The quorum-loss takeover witness reads H5's first recovery of s2 as the takeover's only when H5's takeover of s2
/// is logged, the recovery follows a crash, and the report dates H4's outage: H0's crash and H4's fired in one
/// round. Controls, each with H5's recovery and its count of rounds unchanged: the report with H5's takeover of s2
/// logged as refused, and the report whose recovery follows no crash, each read the takeover witness `Unrun`; the
/// report in which H0's crash fired a round after H4's dates no outage, so neither witness is reached.
#[test]
fn the_quorum_loss_takeover_witness_reads_unrun_without_its_takeover_its_crash_or_a_dated_outage() {
    let report = run_shared(&Config::quorum_loss(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let reached = |report: &Report| -> Vec<(bool, &'static str)> {
        let named = [hosts::QUORUM_UNREACHABLE, hosts::TAKEOVERS];
        let mut situations = hosts::situations(report);
        situations.retain(|(_, witness)| named.contains(witness));
        situations
    };
    let both = |blocked, taken| {
        vec![
            (blocked, hosts::QUORUM_UNREACHABLE),
            (taken, hosts::TAKEOVERS),
        ]
    };
    assert_eq!(reached(&report), both(true, true));
    let s2 = hosts::QUORUM_CELL as u32 + 1;
    let standby = report.evidence.histories[hosts::QUORUM_CELL].1[0].standby;
    let standby = standby.expect("s2's standby");
    let recoveries = &report.shards[hosts::QUORUM_CELL].recoveries;
    let taken = (recoveries.iter()).position(|recovery| recovery.host == standby);
    let taken = taken.expect("H5's recovery of s2");
    assert!(recoveries[taken].after_crash, "{:?}", recoveries[taken]);

    let mut refused = report.clone();
    let attempts = refused.hosts.takeovers.iter_mut();
    let logged = attempts.filter(|attempt| (attempt.shard, attempt.host) == (s2, standby.get()));
    let mut altered = 0;
    for attempt in logged.filter(|attempt| attempt.refused.is_none()) {
        attempt.refused = Some("TakeOver".to_owned());
        altered += 1;
    }
    assert_eq!(altered, 1, "H5's one takeover of s2");
    assert_eq!(reached(&refused), both(true, false));

    let mut uncrashed = report.clone();
    uncrashed.shards[hosts::QUORUM_CELL].recoveries[taken].after_crash = false;
    assert_eq!(reached(&uncrashed), both(true, false));
    assert_eq!(
        hosts::expected(&uncrashed),
        Verdict::Unrun(hosts::TAKEOVERS)
    );

    let mut undated = report.clone();
    let down = undated.hosts.fired[1].expect("H4's crash");
    assert_eq!(undated.hosts.fired[0], Some(down));
    undated.hosts.fired[0] = Some(down + 1);
    assert_eq!(reached(&undated), both(false, false));
}

/// The report's digest covers the alarm log: an edit of one sealed byte, of one record's receive time, of either
/// refused-seal count or of the scripted mark changes it, and so does a swap of the sources of one report and one
/// status. The swap keeps the count of records of each source, which the log's `Debug` form prints, so the change
/// comes from the sources the log's digest hashes.
#[test]
fn the_digest_of_a_run_changes_with_its_alarm_log() {
    let report = run_shared(&Config::settle(1)).expect("a run that ends");
    type Edit = (&'static str, fn(&mut AlarmLog));
    let edits: [Edit; 6] = [
        ("a sealed byte", |log| log.sealed[0].bytes[0] ^= 1),
        ("a receive time", |log| log.sealed[0].at_us += 1),
        ("two records' sources", |log| {
            let first = |source| (log.sealed.iter()).position(|sealed| sealed.source == source);
            let report = first(Source::Report).expect("a sealed report");
            let status = first(Source::Status).expect("a sealed status");
            log.sealed[report].source = Source::Status;
            log.sealed[status].source = Source::Report;
        }),
        ("the early ticks", |log| log.unsealed += 1),
        ("the refused seals", |log| log.unsealable += 1),
        ("the scripted mark", |log| log.scripted = true),
    ];
    for (name, edit) in edits {
        let mut edited = report.clone();
        edit(&mut edited.alarm_log);
        assert_ne!(edited.digest(), report.digest(), "{name}");
    }
}

/// A reconciler's sealer logs a tick it seals, counts a second tick inside the seal period as early and a tick its
/// writer refuses for another reason as refused, and neither refusal adds a record.
#[test]
fn a_sealer_counts_an_early_tick_apart_from_any_other_refusal() {
    use crate::failover::report::status::{StatusReader, tests::key_of};
    let report = run_shared(&Config::settle(1)).expect("a run that ends");
    let sealed = (report.alarm_log.sealed.iter()).find(|sealed| sealed.source == Source::Status);
    let bytes = &sealed.expect("a sealed status").bytes;
    let status = StatusReader::default().accept(bytes, key_of);
    let part = status.expect("an accepted status").zones.remove(0);
    let (mut sealers, mut log) = (alarms::Sealers::default(), AlarmLog::default());
    sealers.open(0, 200);
    sealers.seal(0, &part, 1_000, &mut log);
    assert_eq!((log.sealed.len(), log.unsealed, log.unsealable), (1, 0, 0));
    sealers.seal(0, &part, 1_000, &mut log);
    assert_eq!((log.sealed.len(), log.unsealed, log.unsealable), (1, 1, 0));
    let mut wide = part.clone();
    let row = wide.rows.first().copied();
    let rows = crate::failover::report::status::MAX_ROWS + 1;
    wide.rows = vec![row.expect("premise: the part holds a row"); rows];
    sealers.seal(0, &wide, 2_000, &mut log);
    assert_eq!((log.sealed.len(), log.unsealed, log.unsealable), (1, 1, 1));
}

/// A due report a host's writer refuses inside a run fails the run's alarm verdict. Under `SampleOverLimit`
/// (code 106) H2 of the host loss samples its recovery I/O above its limit, its agent's writer refuses the due
/// report over that sample, and the run counts the refusal; no reconciler runs, so the count is the host's alone.
/// The planted run's own verdict reads planted. Its log judged under the unplanted configuration fails `UNSEALED`
/// with the one refused seal, and the same log with the count cleared passes, so the count alone fails it. The
/// unplanted run counts none.
#[test]
fn a_due_report_a_hosts_writer_refuses_in_a_run_fails_the_alarm_verdict() {
    let rule = "a report or status writer refused a due record, or a status writer an early one";
    assert_eq!(alarms::UNSEALED, rule);
    let config = Config::host_loss(1);
    let clean = run_shared(&config).expect("a run that ends");
    assert_eq!(clean.alarm_log.unsealable, 0, "{}", clean.summary());
    let plant = config.hostile(Plant::SampleOverLimit, 2);
    let planted = run_shared(&plant).expect("a run that ends");
    assert!(planted.planted, "{}", planted.summary());
    assert_eq!(planted.alarm_log.unsealable, 1, "{}", planted.summary());
    assert_eq!(planted.alarms(), Verdict::Unrun(alarms::PLANTED));
    let refused = Verdict::Fail(rule, "1 refused seals".into());
    assert_eq!(alarms::verdict(&planted.alarm_log, &config), refused);
    let mut sealed = planted.alarm_log.clone();
    sealed.unsealable = 0;
    assert_eq!(alarms::verdict(&sealed, &config), Verdict::Pass);
}

/// The catalog rows, in catalog order, that no judged scenario's expected set holds and that [`alarms::IDLE`] does
/// not hold: the fleet's alarm oracle judges each of them by its absence alone, as an extra row of a run that fires
/// it.
const UNJUDGED: [&str; 76] = [
    "hold-recorded-holder",
    "hold-store",
    "suffix-only",
    "load-refused",
    "load-refused-clock",
    "retention-damage",
    "read-defect",
    "read-failed",
    "write-failed",
    "read-failed-byte",
    "write-failed-byte",
    "holds-refused",
    "command-unanswered",
    "volume-slot-bound",
    "owner-report-stale",
    "chain-at-cap",
    "handoff-due",
    "exit-restarting",
    "exit-stuck",
    "coverage-page-near-cap",
    "coverage-saturated",
    "first-hit-slow",
    "connect-slow",
    "recovery-stuck",
    "store-unknown-rate",
    "store-refused-rate",
    "mutation-backlog-full",
    "suffix-backlog-full",
    "suffix-flush-lag",
    "publication-stuck",
    "replacement-refused",
    "checkpoint-stale",
    "capture-side-list",
    "enumeration-unlisted",
    "replacement-issued",
    "replacement-exhausted",
    "volume-unjudged",
    "report-schema",
    "report-label",
    "stale-serving",
    "shard-recovering",
    "sources-unread",
    "attach-failed",
    "fence-foreign",
    "shard-unserved",
    "status-absent",
    "status-late",
    "surveys-late",
    "budget-attempts",
    "budget-generation",
    "budget-lsn",
    "store-unknown-rate-reconciler",
    "registrant-ended",
    "withdrawn-unverified",
    "wave-held",
    "fresh-held-operator",
    "instances-unread",
    "volumes-unread",
    "warm-up-unended",
    "enrolling-past-stuck-bound",
    "retirement-parked-fresh",
    "fresh-refused",
    "owner-ended-fault",
    "metadata-unsupported",
    "owner-lost-unfenced",
    "absent-pair",
    "unit-disputed",
    "block-disputed",
    "frames-other-version",
    "statuses-other-version",
    "first-format-held",
    "record-uncompletable",
    "owner-unstarted",
    "device-refused",
    "retirement-by-format",
    "hold-no-holder-serving",
];

/// The shipped catalog's rows, in catalog order, that the set of no scenario of `listed` holds, each stated set
/// joined with the rows of [`alarms::IDLE`] as the oracle joins it. A list in which no scenario states a set judges
/// no row, the rows of [`alarms::IDLE`] included.
fn unjudged(listed: &[(String, Config)]) -> Vec<String> {
    let stated: BTreeSet<&str> = (listed.iter())
        .filter_map(|(_, config)| match alarms::expected(config) {
            Expected::Rows(rows) => Some(rows.iter().chain(alarms::IDLE).copied()),
            Expected::NotJudged => None,
        })
        .flatten()
        .collect();
    let shipped = catalog();
    let rows = shipped["rows"].as_array().expect("the catalog's rows");
    (rows.iter())
        .map(|row| row["id"].as_str().expect("a row id"))
        .filter(|id| !stated.contains(id))
        .map(str::to_owned)
        .collect()
}

/// The catalog rows that no judged scenario's expected set holds, computed from `alarms::expected` over every
/// scenario's root-1 configuration, are the written list `UNJUDGED`, so a catalog row that enters or leaves the union
/// of the stated sets, a new row no set states included, changes the list by name. Each control drops the one scenario
/// whose set holds a row, the standby-target scenario for `no-standby-past-target` and the host loss that ends the
/// lost host's registrations for `hold-no-holder`, and the computed list gains exactly that row: a second scenario
/// that states the row keeps it off the list. Over no scenario at all the list is the whole catalog, `owner-stalled`
/// included: the rows of [`alarms::IDLE`] are judged only where a scenario states a set.
#[test]
fn the_catalog_rows_no_judged_scenario_expects_are_the_written_list() {
    let listed = scenarios();
    assert_eq!(unjudged(&listed), UNJUDGED);
    let every = unjudged(&[]);
    let shipped = catalog();
    assert_eq!(every.len(), shipped["rows"].as_array().unwrap().len());
    assert!(every.iter().any(|row| row == "owner-stalled"));
    let past = "the list gains exactly no-standby-past-target";
    let unheld = "the list gains exactly hold-no-holder";
    for (only, row, violation) in [
        (Scenario::PastTarget, "no-standby-past-target", past),
        (Scenario::UnheldLoss, "hold-no-holder", unheld),
    ] {
        let without: Vec<(String, Config)> = (listed.iter())
            .filter(|(_, config)| config.scenario != only)
            .cloned()
            .collect();
        let widened = unjudged(&without);
        let gained: Vec<&String> = (widened.iter())
            .filter(|row| !UNJUDGED.contains(&row.as_str()))
            .collect();
        assert_eq!(gained, [row], "{violation}");
        assert_eq!(widened.len(), UNJUDGED.len() + 1);
    }
}

/// Each statement of `source` that assigns a fault script, `<place>.faults = ..` with the place a path of names at
/// the start of its line and the value on that line or, where the line breaks behind the `=`, on the lines after it,
/// by its 1-based line and whether the mark of the same place's alarm log,
/// `<place>.alarms.scripted = true;`, is one of the two lines after the line that ends the statement. A comment or a
/// string literal that names such an assignment has other text before it and is no statement.
fn script_sites(source: &str) -> Vec<(usize, bool)> {
    let lines: Vec<&str> = source.lines().collect();
    let place = |line: &str| {
        let line = line.trim();
        let place = (line.split_once(".faults = ").map(|(place, _)| place))
            .or_else(|| line.strip_suffix(".faults ="))?;
        let named = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
        place.chars().all(named).then(|| place.to_owned())
    };
    let mut sites = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let Some(place) = place(line) else {
            continue;
        };
        let ends = |line: &&str| line.trim_end().ends_with(';');
        let after = (lines[at..].iter().position(ends)).map_or(lines.len(), |end| at + end + 1);
        let mark = format!("{place}.alarms.scripted = true;");
        let marked = (lines.iter().skip(after).take(2)).any(|line| line.trim() == mark);
        sites.push((at + 1, marked));
    }
    sites
}

/// [`script_sites`] on written sources. A site under any place is read, so an unmarked
/// `driven.fleet.faults = ..` is a site with no mark; the mark counts within two lines of the statement's last
/// line, so a statement wrapped over four lines is marked by the line after it, and so is one that breaks behind
/// its `=`, which is a site with no mark where no mark follows; the mark of another place marks nothing; and a
/// comment and a string literal that name an assignment are no sites.
#[test]
fn the_fault_script_guard_reads_any_place_and_counts_the_mark_from_the_statements_end() {
    let site = "    driven.fleet.faults = Faults::new(script, members);\n";
    let mark = "    driven.fleet.alarms.scripted = true;\n";
    let other = "    fleet.alarms.scripted = true;\n";
    let filler = "    let rounds = 4;\n";
    let wrapped = "    fleet.faults = Faults::new(\n        script,\n        members,\n    );\n";
    let broken = "    fleet.faults =\n        Faults::new(script, members);\n";
    let named = "    // fleet.faults = Faults::new(script, members);\n    let text = \"fleet.faults = x;\";\n";
    type Case = (&'static str, String, &'static [(usize, bool)]);
    let cases: [Case; 10] = [
        ("a marked site", [site, mark].concat(), &[(1, true)]),
        (
            "a site with no mark",
            [filler, site, filler].concat(),
            &[(2, false)],
        ),
        (
            "the mark on the second line after",
            [site, filler, mark].concat(),
            &[(1, true)],
        ),
        (
            "the mark on the third line after",
            [site, filler, filler, mark].concat(),
            &[(1, false)],
        ),
        (
            "the mark of another place",
            [site, other].concat(),
            &[(1, false)],
        ),
        (
            "a wrapped statement and its mark",
            [wrapped, other].concat(),
            &[(1, true)],
        ),
        (
            "a wrapped statement with no mark",
            [wrapped, filler].concat(),
            &[(1, false)],
        ),
        (
            "a statement broken behind its `=` and its mark",
            [broken, other].concat(),
            &[(1, true)],
        ),
        (
            "a statement broken behind its `=` with no mark",
            [broken, filler].concat(),
            &[(1, false)],
        ),
        ("a comment and a string literal", named.to_owned(), &[]),
    ];
    for (name, source, sites) in cases {
        assert_eq!(script_sites(&source), sites, "{name}");
    }
}

/// Every statement of the fleet's sources, `fleet.rs` and each file under `fleet/`, that assigns a fleet's fault
/// script is followed, within two lines of its end, by the statement that marks the same fleet's alarm log as
/// scripted ([`script_sites`]), so [`alarms::verdict`] reads the run as one with no expected set. Two statements
/// are exempt, and they are the only unmarked ones: the construction of the drawn cycles, which installs its
/// scenario's own script, and the statement that puts back the script `Fleet::episodes` took out to fire it. The
/// test reads the sources, so a test that arrives with a merge and installs its own script fails here until it sets
/// the mark.
#[test]
fn every_statement_that_replaces_the_fault_script_marks_the_alarm_log() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/net/takeover_history_tests");
    let module = std::fs::read_to_string(root.join("fleet.rs")).expect("the fleet's module");
    let mut sources = vec![("fleet.rs".to_owned(), module)];
    crate::oracle::guard_tests::sources(&root, &root.join("fleet"), &mut sources);
    sources.sort();
    let (mut marked, mut unmarked) = (0, Vec::new());
    for (name, source) in &sources {
        let lines: Vec<&str> = source.lines().collect();
        for (line, mark) in script_sites(source) {
            match mark {
                true => marked += 1,
                false => unmarked.push((name.as_str(), lines[line - 1].trim())),
            }
        }
    }
    assert!(marked > 0, "premise: a test replaces a script and marks it");
    let exempt = [
        ("fleet.rs", "fleet.faults = Faults::new(episodes, members);"),
        ("fleet/hosts.rs", "self.faults = faults;"),
    ];
    assert_eq!(unmarked, exempt, "statements that leave the log unmarked");
}

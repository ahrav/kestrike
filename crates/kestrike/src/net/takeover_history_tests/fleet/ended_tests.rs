use std::collections::{BTreeMap, BTreeSet};

use super::ended::{Boot, CASE, Case, Ended};
use super::*;
use crate::failover::restart::Check;
use crate::host::{Exit, Refusal};

const OBSERVE: u64 = 400;
const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;
const FORMS: [Ended; 2] = [Ended::Removed, Ended::Unheld];
const DONE: &[&str] = &["report", "register", "lineage", "report"];
const ONE_REPORT: &[&str] = &["report"];

struct Row {
    case: Case,
    report: Report,
}

fn armed(config: &Config, case: Case) -> Row {
    CASE.with(|armed| *armed.borrow_mut() = Some(case));
    let report = run(config);
    let case = CASE.with(|armed| armed.borrow_mut().take());
    let case = case.expect("the armed case");
    let report = report.unwrap_or_else(|stopped| panic!("{stopped:?}: {:?}", case.trace));
    Row { case, report }
}

fn case_of(ended: Option<Ended>, detach: Option<(usize, u64)>) -> Case {
    Case {
        ended,
        detach,
        observe: OBSERVE,
        ..Case::default()
    }
}

fn fired(report: &Report) -> BTreeSet<String> {
    let catalog = crate::failover::report::alarm_tests::catalog();
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "a sealed record the production readers refuse");
    alarms::rows(&alarms::fired(&catalog, &inputs))
}

fn rows_of(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

type Taken<'r> = (u32, u64, Option<&'r str>, &'r [&'static str]);

fn takeovers(report: &Report) -> Vec<Taken<'_>> {
    (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.as_deref() != Some("Stopped"))
        .map(|attempt| {
            let refused = attempt.refused.as_deref();
            (attempt.shard, attempt.host, refused, &attempt.commands[..])
        })
        .collect()
}

fn unheld() -> Exit {
    Exit::Refused(Refusal::Restart(Check::Unheld))
}

fn unheld_parks(row: &Row) -> Vec<(u32, u64)> {
    let trace = &row.case.trace;
    let mut parked = Vec::new();
    for park in &row.report.hosts.parks {
        if park.exit != unheld() {
            assert_eq!(park.published, 0, "{park:?}: {trace:?}");
            continue;
        }
        assert_eq!(park.commands, ONE_REPORT, "{trace:?}");
        assert!(park.in_periods.is_empty(), "{:?}", park.in_periods);
        assert!(park.periods > 0, "{park:?}");
        assert!(park.published >= park.periods, "{park:?}");
        assert_eq!(park.left, None, "{park:?}");
        parked.push((park.shard, park.host));
    }
    parked.sort_unstable();
    parked
}

fn judge(row: &Row, taken: &[Taken<'_>], parked: &[(u32, u64)], alarms: &[&str]) {
    let (case, report) = (&row.case, &row.report);
    assert_eq!(takeovers(report), taken, "{:?}", case.trace);
    assert_eq!(unheld_parks(row), parked, "{:?}", case.trace);
    assert_eq!(report.evidence.volumes.flip_requests, 0, "{:?}", case.trace);
    assert!(report.hosts.parked_published.is_empty());
    assert_eq!(fired(report), rows_of(alarms), "{:?}", case.trace);
    assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{:?}", case.trace);
    let keeps = match case.detach {
        None => Verdict::Pass,
        Some(_) => Verdict::Unrun(oracles::NO_CRASH),
    };
    assert_eq!(report.verdicts.keeps_volume, keeps, "{:?}", case.trace);
    if case.detach.is_some() {
        assert_eq!(report.recon.unordered, 0, "{:?}", report.recon.breaks);
    }
}

const LOSS_KEPT: [&str; 4] = [
    "host-silent",
    "owner-attach-ended",
    "owner-stalled",
    "shard-silent",
];

#[test]
fn a_lost_host_s_successors_park_on_their_refusal_and_page_where_its_registrations_end_with_it() {
    let held = |refusal, commands| {
        [
            (1, 1004, refusal, commands),
            (2, 1004, refusal, commands),
            (3, 1006, refusal, commands),
        ]
    };
    let paged = [&LOSS_KEPT[..], &["hold-no-holder"]].concat();
    for root in ROOTS {
        let kept = armed(&Config::reenroll(root), case_of(None, None));
        judge(&kept, &held(None, DONE), &[], &LOSS_KEPT);
        assert!(kept.case.removed.is_empty());
        for form in FORMS {
            let row = armed(&Config::reenroll(root), case_of(Some(form), None));
            let parked = [(1, 1004), (2, 1004), (3, 1006)];
            judge(&row, &held(Some("Holder"), ONE_REPORT), &parked, &paged);
            assert_eq!(row.case.removed, [(0, true), (1, true), (2, true)]);
            let table = match form {
                Ended::Removed => "-[]t0",
                Ended::Unheld => "-[0]t0",
            };
            let tables = &row.case.tables;
            assert!(tables[..3].iter().all(|shown| shown == table), "{tables:?}");
        }
    }
}

#[test]
fn a_detached_owner_s_successor_parks_on_its_refusal_and_pages_where_its_registration_ends() {
    let wide = |refusal, commands| {
        [
            (1, 1004, refusal, commands),
            (2, 1004, None, DONE),
            (3, 1006, None, DONE),
        ]
    };
    let narrow = [
        "hold-device",
        "owner-attach-ended",
        "owner-stalled",
        "shard-silent",
    ];
    for root in ROOTS {
        for lead in [20, 60] {
            for form in [None, Some(Ended::Removed), Some(Ended::Unheld)] {
                let ends = form.is_some();
                let refusal = ends.then_some("Holder");
                let commands = if ends { ONE_REPORT } else { DONE };
                let page: &[&str] = if ends { &["hold-no-holder"] } else { &[] };

                let row = armed(&Config::settle(root), case_of(form, Some((0, lead))));
                let parked: &[(u32, u64)] = if ends { &[(1, 1004)] } else { &[] };
                let alarms = [&narrow[..], &["producer-missing"], page].concat();
                judge(&row, &wide(refusal, commands), parked, &alarms);
                assert_eq!(row.case.removed.len(), usize::from(ends));

                let row = armed(&Config::settle(root), case_of(form, Some((3, lead))));
                let parked: &[(u32, u64)] = if ends { &[(4, 1001)] } else { &[] };
                let alarms = [&narrow[..], page].concat();
                judge(&row, &[(4, 1001, refusal, commands)], parked, &alarms);
                assert_eq!(row.case.removed.len(), usize::from(ends));
            }
        }
    }
}

#[test]
fn control_an_unheld_park_that_publishes_nothing_fails_the_host_rule_and_fires_no_page() {
    let silent = Case {
        silent: true,
        ..case_of(Some(Ended::Removed), None)
    };
    let row = armed(&Config::reenroll(1), silent);
    let published: Vec<u32> = (row.report.hosts.parks.iter())
        .map(|park| park.published)
        .collect();
    assert_eq!(published, [0, 0, 0]);
    let unpaged = [&LOSS_KEPT[..], &["producer-missing"]].concat();
    assert_eq!(fired(&row.report), rows_of(&unpaged));
    let first = &row.report.hosts.parks[0];
    let at = format!("shard {} host {}", first.shard, first.host);
    let rule = "a restart parked for want of a holder published no parked status";
    assert_eq!(hosts::UNHELD_SILENT, rule);
    assert_eq!(hosts::expected(&row.report), Verdict::Fail(rule, at));
    let standing = armed(&Config::reenroll(1), case_of(Some(Ended::Removed), None));
    let judged = hosts::expected(&standing.report);
    assert_eq!(judged, Verdict::Unrun(hosts::TAKEOVERS));
}

const PAGE: &str = "page";
const TICKET: &str = "ticket";
const PARKED_UNHELD: &str = "parked/-/false/unheld";
const HANDED_AT: usize = hosts::HANDED;
const H0: u64 = 1001;
const H3: u64 = 1004;
const H5: u64 = 1006;

type Fired = Vec<(&'static str, &'static str)>;

struct Pages {
    fired: BTreeMap<String, (&'static str, i64)>,
    reports: usize,
    checked: usize,
    entries: BTreeSet<String>,
}

impl Pages {
    fn rows(&self) -> Vec<(&str, &str)> {
        let fired = self.fired.iter();
        fired
            .map(|(row, (severity, _))| (row.as_str(), *severity))
            .collect()
    }

    fn first(&self, row: &str) -> Option<(&'static str, i64)> {
        self.fired.get(row).copied()
    }

    fn round(&self, row: &str) -> Option<i64> {
        self.first(row).map(|(_, round)| round)
    }
}

fn pages(row: &Row, cells: &[usize], host: u64) -> Pages {
    use crate::failover::report::alarm_tests::Input;
    let catalog = crate::failover::report::alarm_tests::catalog();
    let (inputs, refused) = alarms::inputs(&row.report.alarm_log);
    assert_eq!(refused, 0, "a sealed record the production readers refuse");
    let event = row.case.event.expect("the case's event");
    let event = i64::try_from(event).expect("the event's round");
    let from_event = |at_us: u64| i64::try_from(at_us / ROUND_US).expect("a round") - event;
    let mut fired = BTreeMap::new();
    for alarm in alarms::fired(&catalog, &inputs) {
        let first = fired
            .entry(alarm.row.clone())
            .or_insert((alarm.severity, i64::MAX));
        first.1 = first.1.min(from_event(alarm.at_us));
    }
    let shard_of = |cell: &usize| u64::try_from(*cell).expect("a cell") + 1;
    let shards: Vec<u64> = cells.iter().map(shard_of).collect();
    let label = |value: &serde_json::Value| value.as_str().unwrap_or("-").to_owned();
    let (mut reports, mut checked, mut entries) = (0, 0, BTreeSet::new());
    for input in &inputs {
        let Input::Record {
            at_us,
            source: "report",
            view,
        } = input
        else {
            continue;
        };
        if from_event(*at_us) < 0 || view["writer"]["host"].as_u64() != Some(host) {
            continue;
        }
        reports += 1;
        let listed = view["entries"].as_array().expect("the report's entries");
        let own = |entry: &&serde_json::Value| {
            let shard = entry["shard"].as_u64();
            shard.is_some_and(|shard| shards.contains(&shard))
        };
        let own: Vec<_> = listed.iter().filter(own).collect();
        let check = |entry: &&serde_json::Value| !entry["recovery"]["check"].is_null();
        checked += usize::from(own.iter().any(check));
        for entry in own {
            entries.insert(format!(
                "{}/{}/{}/{}",
                label(&entry["phase"]),
                label(&entry["withdrawal"]),
                entry["flip"],
                label(&entry["recovery"]["check"])
            ));
        }
    }
    Pages {
        fired,
        reports,
        checked,
        entries,
    }
}

fn with_row(rows: &[(&'static str, &'static str)], row: (&'static str, &'static str)) -> Fired {
    let mut rows = [rows, &[row]].concat();
    rows.sort_unstable();
    rows
}

fn moves(case: &Case) -> Vec<usize> {
    let owners = |cell: usize| case.owners.iter().filter(|seen| seen.0 == cell).count();
    let cells = 0..case.not_live.len();
    cells.map(|cell| owners(cell).saturating_sub(1)).collect()
}

fn still(row: &Row) {
    let (case, report) = (&row.case, &row.report);
    assert_eq!(takeovers(report), [], "{:?}", case.trace);
    assert!(
        moves(case).iter().all(|&moved| moved == 0),
        "{:?}",
        case.owners
    );
    assert!(
        case.flips.iter().all(|&flips| flips == 0),
        "{:?}",
        case.flips
    );
    assert_eq!(report.evidence.volumes.flip_requests, 0, "{:?}", case.trace);
    assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{:?}", case.trace);
}

fn paged_series(row: &Row) -> BTreeSet<String> {
    let catalog = crate::failover::report::alarm_tests::catalog();
    let (inputs, _) = alarms::inputs(&row.report.alarm_log);
    let fired = alarms::fired(&catalog, &inputs).into_iter();
    let paged = fired.filter(|fired| fired.row == "hold-no-holder");
    let hosted = |series: String| series.rsplit_once('/').map(|(shard, _)| shard.to_owned());
    paged.filter_map(|fired| hosted(fired.series)).collect()
}

fn parked_series(row: &Row) -> BTreeSet<String> {
    let parked = unheld_parks(row).into_iter();
    parked
        .map(|(shard, host)| format!("{host}/{shard}"))
        .collect()
}

fn gate_end(report: &Report) -> (crate::failover::rollout::State, Option<&str>) {
    let (_, _, state, reason) = report.waves.states.last().expect("a gate state");
    (*state, reason.as_deref())
}

fn rebooted(root: u64, member: Option<usize>, read: (Option<u64>, u64), form: (Boot, bool)) -> Row {
    let case = Case {
        boot: Some(form.0),
        down: Some(2),
        plain: true,
        member,
        grace: read.0,
        silent: form.1,
        observe: read.1,
        ..Case::default()
    };
    armed(&Config::restart(root, restarting::Cell::Latency), case)
}

fn handed_over(root: u64, grace: Option<u64>, silent: bool) -> Row {
    let case = Case {
        handed: true,
        grace,
        silent,
        observe: 600,
        ..Case::default()
    };
    armed(&Config::planned_handoff(root), case)
}

#[test]
fn a_rebooted_owner_s_parked_restart_pages_two_rounds_behind_the_crash() {
    let kept_rows = [("owner-stalled", TICKET)];
    for root in ROOTS {
        let kept = rebooted(root, None, (None, OBSERVE), (Boot::Kept, false));
        assert_eq!(pages(&kept, &[3], H3).rows(), kept_rows);
        assert_eq!(kept.case.not_live, [0, 0, 0, 20, 0, 0]);
        assert!(kept.case.removed.is_empty());
        assert!(kept.report.hosts.parks.is_empty());

        let paged = rebooted(root, None, (None, OBSERVE), (Boot::Crash, false));
        let read = pages(&paged, &[3], H3);
        let rows = with_row(&kept_rows, ("hold-no-holder", PAGE));
        assert_eq!(read.rows(), rows, "{:?}", paged.case.trace);
        assert_eq!(read.first("hold-no-holder"), Some((PAGE, 2)));
        assert_eq!((read.reports, read.checked), (40, 40));
        assert_eq!(read.entries, rows_of(&[PARKED_UNHELD]));
        assert_eq!(paged.case.removed, [(3, true)]);
        assert_eq!(paged.case.tables[3], "-[]t0");
        assert_eq!(paged.case.not_live, [0, 0, 0, 400, 0, 0]);
        assert_eq!(parked_series(&paged), paged_series(&paged));
        assert_eq!(unheld_parks(&paged), [(4, H3)]);
        still(&paged);

        let silent = rebooted(root, None, (None, OBSERVE), (Boot::Crash, true));
        let read = pages(&silent, &[3], H3);
        let rows = with_row(&kept_rows, ("producer-missing", TICKET));
        assert_eq!(read.rows(), rows, "{:?}", silent.case.trace);
        assert_eq!(read.first("producer-missing"), Some((TICKET, 22)));
        assert_eq!((read.reports, read.checked), (40, 0));
        assert!(read.entries.is_empty(), "{:?}", read.entries);
        assert_eq!(silent.case.not_live, paged.case.not_live);
        let at = "shard 4 host 1004".to_owned();
        let judged = hosts::expected(&silent.report);
        assert_eq!(judged, Verdict::Fail(hosts::UNHELD_SILENT, at));
    }
}

#[test]
fn past_the_restart_grace_a_parked_restart_keeps_its_record_and_a_silent_one_loses_it() {
    let read = (Some(100), 600);
    let refused = |shard, host| (shard, host, Some("Holder"), ONE_REPORT);
    let one = (None, vec![3], H3, vec![refused(4, H0)]);
    let taken = vec![refused(1, H3), refused(2, H3), refused(3, H5)];
    let three = (Some(0), vec![0, 1, 2], H0, taken);
    for root in ROOTS {
        for (member, cells, host, taken) in [&one, &three] {
            let dark = |cell: usize| if cells.contains(&cell) { 600 } else { 0 };
            let dark: Vec<u32> = (0..6).map(dark).collect();

            let paged = rebooted(root, *member, read, (Boot::Crash, false));
            let found = pages(&paged, cells, *host);
            assert_eq!(found.first("hold-no-holder"), Some((PAGE, 2)));
            assert_eq!((found.reports, found.checked), (60, 60));
            assert_eq!(found.entries, rows_of(&[PARKED_UNHELD]));
            assert_eq!(paged.case.not_live, dark, "{:?}", paged.case.trace);
            assert_eq!(parked_series(&paged), paged_series(&paged));
            still(&paged);

            let silent = rebooted(root, *member, read, (Boot::Crash, true));
            let found = pages(&silent, cells, *host);
            assert_eq!(found.first("hold-no-holder"), None);
            assert_eq!(found.first("producer-missing"), Some((TICKET, 22)));
            assert_eq!(found.checked, 0);
            assert_eq!(takeovers(&silent.report), *taken, "{:?}", silent.case.trace);
            let moved: Vec<usize> = (0..6)
                .map(|cell| usize::from(cells.contains(&cell)))
                .collect();
            assert_eq!(moves(&silent.case), moved, "{:?}", silent.case.owners);
            assert_eq!(silent.case.not_live, dark, "{:?}", silent.case.trace);
        }
    }
}

#[test]
fn a_handoff_target_parked_behind_the_outgoing_host_s_boot_pages_and_halts_the_gate_on_its_refusal()
{
    use crate::failover::rollout::State;
    let both = [
        ("owner-stalled", TICKET),
        ("shard-silent", TICKET),
        ("wave-halted", PAGE),
    ];
    for root in ROOTS {
        let paged = handed_over(root, None, false);
        let read = pages(&paged, &[HANDED_AT], H5);
        let rows = with_row(&both, ("hold-no-holder", PAGE));
        assert_eq!(read.rows(), rows, "{:?}", paged.case.trace);
        let page = read.round("hold-no-holder").expect("the page");
        assert!((10..=11).contains(&page), "the page fired at {page}");
        assert_eq!(read.round("wave-halted"), Some(page + 2));
        assert_eq!(read.checked + 1, read.reports);
        assert!(read.entries.contains(PARKED_UNHELD), "{:?}", read.entries);
        let halted = (State::Halted, Some("RestartRefused"));
        assert_eq!(gate_end(&paged.report), halted);
        assert_eq!(paged.case.removed, [(HANDED_AT, true)]);
        assert_eq!(paged.case.tables[HANDED_AT], "-[]t0");
        assert_eq!(paged.case.not_live, [0, 0, 600, 0, 0, 0]);
        assert_eq!(parked_series(&paged), paged_series(&paged));
        assert_eq!(unheld_parks(&paged), [(3, H5)]);
        still(&paged);

        let silent = handed_over(root, None, true);
        let read = pages(&silent, &[HANDED_AT], H5);
        let rows = with_row(&both, ("producer-missing", TICKET));
        assert_eq!(read.rows(), rows, "{:?}", silent.case.trace);
        let halt = read.round("wave-halted").expect("the gate's halt");
        assert!((574..=575).contains(&halt), "the gate halted at {halt}");
        assert_eq!(read.checked, 0);
        let halted = (State::Halted, Some("ProgressUnverified"));
        assert_eq!(gate_end(&silent.report), halted);
        assert_eq!(silent.case.not_live, paged.case.not_live);
        assert_eq!(takeovers(&silent.report), []);
    }
}

#[test]
fn past_the_restart_grace_a_parked_target_brings_no_takeover_and_a_silent_one_brings_six() {
    let refused = |host| (3, host, Some("Holder"), ONE_REPORT);
    let done = |shard, host| (shard, host, None, DONE);
    let taken = [
        refused(H0),
        refused(1003),
        done(1, H3),
        done(2, H3),
        refused(1005),
        done(5, H5),
    ];
    for root in ROOTS {
        let paged = handed_over(root, Some(100), false);
        let read = pages(&paged, &[HANDED_AT], H5);
        let severity = read.first("hold-no-holder").map(|(severity, _)| severity);
        assert_eq!(severity, Some(PAGE));
        assert_eq!(paged.case.not_live, [0, 0, 600, 0, 0, 0]);
        assert_eq!(parked_series(&paged), paged_series(&paged));
        assert_eq!(unheld_parks(&paged), [(3, H5)]);
        still(&paged);

        let silent = handed_over(root, Some(100), true);
        let read = pages(&silent, &[HANDED_AT], H5);
        assert_eq!(read.first("hold-no-holder"), None);
        assert_eq!(read.checked, 0);
        assert_eq!(takeovers(&silent.report), taken, "{:?}", silent.case.trace);
        assert_eq!(moves(&silent.case), [1, 1, 3, 0, 1, 0]);
        assert_eq!(silent.case.not_live[HANDED_AT], 600);
    }
}

#[test]
fn a_returned_zone_s_parked_restarts_page_on_each_of_its_six_volumes() {
    let zone = |boot, silent| Case {
        boot: Some(boot),
        silent,
        observe: OBSERVE,
        ..Case::default()
    };
    let tickets = [
        ("fresh-held-zone-host", TICKET),
        ("host-silent", TICKET),
        ("need-fresh", TICKET),
        ("owner-stalled", TICKET),
        ("shard-silent", TICKET),
    ];
    for root in ROOTS {
        let kept = armed(&Config::zone_loss(root), zone(Boot::Kept, false));
        assert_eq!(pages(&kept, &[0, 1, 2], H0).rows(), tickets);
        assert_eq!(kept.case.not_live, [78, 78, 78, 78, 78, 78, 0, 0]);
        assert!(kept.report.hosts.parks.is_empty());

        let paged = armed(&Config::zone_loss(root), zone(Boot::Crash, false));
        let read = pages(&paged, &[0, 1, 2], H0);
        let rows = with_row(&tickets, ("hold-no-holder", PAGE));
        assert_eq!(read.rows(), rows, "{:?}", paged.case.trace);
        assert_eq!(read.first("hold-no-holder"), Some((PAGE, 60)));
        assert!(read.reports > 0 && read.checked == read.reports);
        assert_eq!(read.entries, rows_of(&[PARKED_UNHELD]));
        assert_eq!(paged.case.removed.len(), 6);
        assert_eq!(paged.case.not_live, [400, 400, 400, 400, 400, 400, 0, 0]);
        let parked = parked_series(&paged);
        assert_eq!(parked.len(), 6, "{parked:?}");
        assert_eq!(parked, paged_series(&paged));
        still(&paged);

        let silent = armed(&Config::zone_loss(root), zone(Boot::Crash, true));
        let read = pages(&silent, &[0, 1, 2], H0);
        let rows = with_row(&tickets, ("producer-missing", TICKET));
        assert_eq!(read.rows(), rows, "{:?}", silent.case.trace);
        assert_eq!(read.checked, 0);
        assert_eq!(silent.case.not_live, paged.case.not_live);
    }
}

#[test]
fn a_serving_owner_whose_registration_ends_withdraws_with_a_ticket_and_no_page() {
    let rows = [("owner-stalled", TICKET), ("shard-blocked", TICKET)];
    for root in ROOTS {
        for form in FORMS {
            for silent in [false, true] {
                let case = Case {
                    live: true,
                    silent,
                    ..case_of(Some(form), Some((3, 20)))
                };
                let row = armed(&Config::settle(root), case);
                let name = format!("root {root} {form:?} silent {silent}");
                let read = pages(&row, &[3], H3);
                assert_eq!(read.rows(), rows, "{name}: {:?}", row.case.trace);
                assert_eq!(read.first("shard-blocked"), Some((TICKET, 14)), "{name}");
                assert_eq!(read.checked, 0, "{name}");
                let withdrawn = |entry: &&String| entry.starts_with("withdrawn/");
                let withdrawn: Vec<&String> = read.entries.iter().filter(withdrawn).collect();
                assert_eq!(withdrawn, ["withdrawn/unheld/false/-"], "{name}");
                assert_eq!(row.case.removed, [(3, true)], "{name}");
                assert_eq!(row.case.not_live, [0, 0, 0, 399, 0, 0], "{name}");
                assert!(row.report.hosts.parks.is_empty(), "{name}");
                still(&row);
            }
        }
    }
}

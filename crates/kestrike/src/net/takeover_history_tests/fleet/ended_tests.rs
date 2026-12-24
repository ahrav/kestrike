use std::collections::BTreeSet;

use super::ended::{CASE, Case, Ended};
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

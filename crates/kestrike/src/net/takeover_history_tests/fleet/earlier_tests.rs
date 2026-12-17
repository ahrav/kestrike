use std::collections::BTreeSet;

use super::earlier::{CASE, Case, Form, Reader, Seen};
use super::*;

const OBSERVE: u64 = 400;
const FORMS: [Form; 3] = [Form::Previous, Form::BeforeEnrollment, Form::BeforeAttach];

struct Row {
    case: Case,
    report: Result<Report, String>,
}

fn armed(config: &Config, case: Case) -> Row {
    CASE.with(|armed| *armed.borrow_mut() = Some(case));
    let report = run(config);
    let case = CASE.with(|armed| armed.borrow_mut().take());
    let case = case.expect("the armed case");
    let report = report.map_err(|stopped| format!("{stopped:?}"));
    Row { case, report }
}

fn case_of(aim: Option<(usize, u64, Reader)>, form: Form) -> Case {
    Case {
        aim,
        form,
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

/// `(cell, host, attempts, rounds from the event)`.
fn from_event(case: &Case, seen: &Seen) -> Vec<(usize, u64, u32, u64)> {
    let event = case.event.expect("the case's event");
    (seen.iter())
        .map(|&(cell, host, tries, round)| (cell, host, tries, round - event))
        .collect()
}

fn moves(case: &Case) -> Vec<usize> {
    let owners = |cell: usize| case.owners.iter().filter(|seen| seen.0 == cell).count();
    (0..case.not_live.len())
        .map(|cell| owners(cell).saturating_sub(1))
        .collect()
}

fn shown(root: u64, row: &Row) -> String {
    let case = &row.case;
    let later: Vec<_> = from_event(case, &case.lives)
        .into_iter()
        .filter(|seen| seen.3 > 0)
        .collect();
    let served = case
        .served
        .map(|(round, at, versions, pairs, held, events, all)| {
            let behind = round - case.event.expect("the case's event");
            format!("+{behind} v{at}of{versions} pairs {pairs}/{held} events {events}/{all}")
        });
    let report = match &row.report {
        Ok(report) => {
            let blockers: Vec<&Vec<String>> =
                report.shards.iter().map(|shard| &shard.blockers).collect();
            format!(
                "retired {}, blockers {blockers:?}, alarms {:?}, one owner {:?}, volume kept {:?}, credit {:?}",
                retired(report),
                fired(report),
                report.verdicts.one_owner.rule(),
                report.verdicts.keeps_volume.rule(),
                report.credit().rule(),
            )
        }
        Err(stopped) => format!("stopped {stopped}"),
    };
    format!(
        "ROW root {root} aim {:?} form {:?}: served {served:?}, exits {:?}, endpoints live behind the event \
         {later:?}, owner changes {:?}, rounds with no live endpoint {:?}, flip requests {:?}, {report}",
        case.aim,
        case.form,
        case.exits,
        moves(case),
        case.not_live,
        case.flips,
    )
}

const QUIET: [u32; 6] = [0; 6];
const FLIP: &str = "a recovery requested a flip with no volume lost";

fn alarms_of(row: &Row) -> BTreeSet<String> {
    let report = row.report.as_ref();
    fired(report.unwrap_or_else(|stopped| panic!("{stopped}: {:?}", row.case.trace)))
}

fn quiet(row: &Row) {
    let trace = &row.case.trace;
    assert_eq!(row.case.not_live, QUIET, "{trace:?}");
    assert_eq!(row.case.exits, [], "{trace:?}");
    assert!(row.case.served.is_some(), "{trace:?}");
    assert_eq!(alarms_of(row), rows_of(&["host-silent"]), "{trace:?}");
    let report = row.report.as_ref().expect("a report");
    assert_eq!(retired(report), 0, "{trace:?}");
    assert_eq!(report.verdicts.keeps_volume.rule(), None);
    assert_eq!(report.credit().rule(), None);
}

/// The count of `Exit::Retire` among the exits the run's serving duties took.
fn retired(report: &Report) -> usize {
    let exits = report.duties.exits.iter();
    exits
        .filter(|(_, _, exit, _)| matches!(exit, crate::host::Exit::Retire(_)))
        .count()
}

fn rows_of(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// The reenroll scenario loses member 0, whose three shards their standbys take over 21 rounds later, and the zone
/// loop attaches and enrolls a new standby for each. The aim is set `lead` rounds behind the loss for the volume
/// record of cell 0.
fn rows(root: u64) {
    let control = armed(&Config::reenroll(root), case_of(None, Form::Previous));
    println!("{}", shown(root, &control));
    assert_eq!(control.case.not_live, [21, 21, 21, 0, 0, 0]);
    assert_eq!(alarms_of(&control), rows_of(&["host-silent"]));
    for form in FORMS {
        for lead in [24, 28, 34, 60, 120] {
            let aim = Some((0, lead, Reader::Owner));
            let row = armed(&Config::reenroll(root), case_of(aim, form));
            println!("{}", shown(root, &row));
            let trace = &row.case.trace;
            assert_eq!(row.case.short, 0, "{trace:?}");
            assert_eq!(moves(&row.case), [0; 6], "{trace:?}");
            match (form, lead) {
                (Form::Previous | Form::BeforeEnrollment, _) | (Form::BeforeAttach, 24) => {
                    quiet(&row);
                }
                (Form::BeforeAttach, 28 | 34) => {
                    assert_eq!(row.case.exits, [(0, "retire")], "{trace:?}");
                    assert_eq!(row.case.not_live, [396, 0, 0, 0, 0, 0], "{trace:?}");
                    let stopped = row.report.as_ref().expect_err("a run that stalls");
                    assert!(stopped.contains("the host scenario's settle"), "{stopped}");
                }
                (Form::BeforeAttach, _) => {
                    assert_eq!(row.case.not_live, [398, 0, 0, 0, 0, 0], "{trace:?}");
                    let paged = [
                        "enumeration-foreign",
                        "host-silent",
                        "retirement-requested",
                        "shard-blocked",
                    ];
                    assert_eq!(alarms_of(&row), rows_of(&paged), "{trace:?}");
                    let report = row.report.as_ref().expect("a report");
                    assert_eq!(retired(report), 1, "{trace:?}");
                    assert_eq!(report.verdicts.keeps_volume.rule(), Some(FLIP));
                    assert_eq!(report.verdicts.one_owner.rule(), None);
                }
            }
        }
        let aim = Some((0, 60, Reader::Standby));
        let row = armed(&Config::reenroll(root), case_of(aim, form));
        println!("{}", shown(root, &row));
        quiet(&row);
    }
}

macro_rules! roots {
    ($($name:ident: $root:expr;)*) => {
        $(
            #[test]
            fn $name() {
                rows($root);
            }
        )*
    };
}

roots! {
    an_earlier_volume_record_at_the_owner_s_view_root_1: 1;
    an_earlier_volume_record_at_the_owner_s_view_root_2: 2;
    an_earlier_volume_record_at_the_owner_s_view_root_3: 3;
    an_earlier_volume_record_at_the_owner_s_view_root_4: 4;
    an_earlier_volume_record_at_the_owner_s_view_root_5: 5;
    an_earlier_volume_record_at_the_owner_s_view_root_6: 6;
    an_earlier_volume_record_at_the_owner_s_view_root_7: 7;
    an_earlier_volume_record_at_the_owner_s_view_root_8: 8;
}

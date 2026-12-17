use std::collections::BTreeSet;

use super::ended::{CASE, Case, Ended, Seen};
use super::*;

const OBSERVE: u64 = 400;
const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;
const FORMS: [Ended; 2] = [Ended::Removed, Ended::Unheld];
const TAKEOVER: [&str; 4] = ["report", "register", "lineage", "report"];
const ORDER: &str =
    "an attach request preceded its attach record or a detach preceded its pair's drop";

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
        .map(|cell| owners(cell) - 1)
        .collect()
}

/// `(shard, host, refusal, commands)` of each takeover.
fn takeovers(report: &Report) -> Vec<(u32, u64, Option<&str>, &[&'static str])> {
    (report.hosts.takeovers.iter())
        .map(|attempt| {
            let refused = attempt.refused.as_deref();
            (attempt.shard, attempt.host, refused, &attempt.commands[..])
        })
        .collect()
}

fn shown(name: &str, root: u64, row: &Row) -> String {
    let (case, report) = (&row.case, &row.report);
    let later: Vec<_> = from_event(case, &case.lives)
        .into_iter()
        .filter(|seen| seen.3 > 0)
        .collect();
    let blockers: Vec<&Vec<String>> = report.shards.iter().map(|shard| &shard.blockers).collect();
    format!(
        "row {name}: root {root} ended {:?} detach {:?}: removed {:?}, refused connects {}, takeovers {:?}, endpoints \
         live behind the event {later:?}, owner changes {:?}, rounds with no live endpoint {:?}, flip requests {:?}, \
         tables {:?}, end {:?}, blockers {blockers:?}, torn {}, alarms {:?}, one owner {:?}, volume kept {:?}, credit \
         {:?}",
        case.ended,
        case.detach,
        case.removed,
        case.refused,
        takeovers(report),
        moves(case),
        case.not_live,
        case.flips,
        case.tables,
        case.end,
        report.duties.torn.len(),
        fired(report),
        report.verdicts.one_owner.rule(),
        report.verdicts.keeps_volume.rule(),
        report.credit().rule(),
    )
}

type Taken = (u32, u64, Option<&'static str>, &'static [&'static str]);

const DONE: &[&str] = &TAKEOVER;
const ONE_REPORT: &[&str] = &["report"];
const UNSETTLED: &str = "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound";
const UNSCRIPTED: &str = "a tenure's serving duties ended at an exit its scenario does not script";

fn judge(row: &Row, taken: &[Taken], dark: [u32; 6], moved: [usize; 6], alarms: &[&str]) {
    let (case, report) = (&row.case, &row.report);
    let found = takeovers(report);
    let expected: Vec<_> = taken.iter().map(|&(s, h, r, c)| (s, h, r, c)).collect();
    assert_eq!(found, expected, "{:?}", case.trace);
    assert_eq!(case.not_live, dark, "{:?}", case.trace);
    assert_eq!(moves(case), moved);
    assert!(case.flips.iter().all(|&flips| flips == 0));
    assert_eq!(fired(report), rows_of(alarms));
    for verdict in [&report.verdicts.one_owner, &report.verdicts.keeps_volume] {
        assert!(!matches!(verdict, Verdict::Fail(..)), "{verdict:?}");
    }
}

/// The first host owns shards 1 to 3. `None` keeps its registrations at its loss and each standby's takeover
/// completes. Each [`Ended`] form leaves nobody holding, and each takeover refuses `Holder` after its Report #1.
#[test]
fn a_lost_host_s_shards_have_no_tenure_to_the_horizon_where_its_registrations_end_with_it() {
    let held = |refusal, commands| {
        [
            (1, 1004, refusal, commands),
            (2, 1004, refusal, commands),
            (3, 1006, refusal, commands),
        ]
    };
    for root in ROOTS {
        let kept = armed(&Config::reenroll(root), case_of(None, None));
        println!("{}", shown("loss", root, &kept));
        judge(
            &kept,
            &held(None, DONE),
            [21, 21, 21, 0, 0, 0],
            [1, 1, 1, 0, 0, 0],
            &["host-silent"],
        );
        assert!(kept.case.removed.is_empty());
        assert_eq!(kept.report.verdicts.one_owner, Verdict::Pass);
        assert_eq!(
            kept.report.credit(),
            Verdict::Pass,
            "{}",
            kept.report.summary()
        );
        for form in FORMS {
            let row = armed(&Config::reenroll(root), case_of(Some(form), None));
            println!("{}", shown("loss", root, &row));
            let alarms = ["host-silent", "producer-missing", "shard-silent"];
            judge(
                &row,
                &held(Some("Holder"), ONE_REPORT),
                [400, 400, 400, 0, 0, 0],
                [1, 1, 1, 0, 0, 0],
                &alarms,
            );
            let (case, report) = (&row.case, &row.report);
            assert_eq!(case.removed, [(0, true), (1, true), (2, true)]);
            assert_eq!(report.verdicts.one_owner, Verdict::Pass);
            assert_eq!(report.verdicts.keeps_volume, Verdict::Pass);
            let table = match form {
                Ended::Removed => "-[]t0",
                Ended::Unheld => "-[0]t0",
            };
            assert!(
                case.tables[..3].iter().all(|shown| shown == table),
                "{:?}",
                case.tables
            );
            for (at, shard) in report.shards.iter().enumerate() {
                let blockers: &[&str] = if at < 3 { &["Unheld"] } else { &[] };
                assert_eq!(shard.blockers, blockers);
            }
            assert_eq!(report.credit().rule(), Some(UNSETTLED));
        }
    }
}

/// The zone double stops listing the attachment of one serving owner, that tenure's device is gone and its host's
/// connects to the volume refuse. Cell 0's owner host owns three shards and cell 3's owns one.
#[test]
fn a_detached_owner_s_shard_has_no_tenure_to_the_horizon_where_its_registration_ends_with_the_attachment()
 {
    let wide = |refusal, commands| {
        [
            (1, 1004, refusal, commands),
            (2, 1004, None, DONE),
            (3, 1006, None, DONE),
        ]
    };
    for root in ROOTS {
        for lead in [20, 60] {
            for form in [None, Some(Ended::Removed), Some(Ended::Unheld)] {
                let ends = form.is_some();
                let refusal = ends.then_some("Holder");
                let commands = if ends { ONE_REPORT } else { DONE };
                let missing: &[&str] = if ends { &["producer-missing"] } else { &[] };
                let dark = if ends { 399 } else { 21 };

                let row = armed(&Config::settle(root), case_of(form, Some((0, lead))));
                println!("{}", shown("detach", root, &row));
                let alarms = [&["hold-device", "shard-silent"], missing].concat();
                judge(
                    &row,
                    &wide(refusal, commands),
                    [dark, 16, 16, 0, 0, 0],
                    [1, 1, 1, 0, 0, 0],
                    &alarms,
                );
                let end = "listed false entry Some(Attach) enrolled true standby Some(1001)";
                assert_eq!(row.case.end, end);
                detached(&row, ends);

                let row = armed(&Config::settle(root), case_of(form, Some((3, lead))));
                println!("{}", shown("detach", root, &row));
                let stuck: &[&str] = if ends {
                    &[]
                } else {
                    &["enrolling-past-stuck-bound"]
                };
                let alarms = [&["hold-device", "shard-silent"], missing, stuck].concat();
                let dark = if ends { 399 } else { 22 };
                judge(
                    &row,
                    &[(4, 1001, refusal, commands)],
                    [0, 0, 0, dark, 0, 0],
                    [0, 0, 0, 1, 0, 0],
                    &alarms,
                );
                let end = "listed false entry Some(Attach) enrolled true standby None";
                assert_eq!(row.case.end, end);
                detached(&row, ends);
            }
        }
    }
}

fn detached(row: &Row, ends: bool) {
    let (case, report) = (&row.case, &row.report);
    assert_eq!(
        (case.breaks.len(), case.refused),
        (1, 1),
        "{:?}",
        case.trace
    );
    assert_eq!(report.recon.breaks, case.breaks);
    assert_eq!(case.removed.len(), usize::from(ends));
    assert!(case.removed.iter().all(|&(_, held)| held));
    let rules = [Some(ORDER), Some(UNSCRIPTED), Some(UNSETTLED)];
    assert!(
        rules.contains(&report.credit().rule()),
        "{}",
        report.summary()
    );
}

/// The stand-in of `Fleet::ended_acquire` runs 30 or 60 rounds behind the event. Each restart behind it bumps `E`
/// from 6 to 7, and the endpoint is live 17 rounds behind the stand-in.
#[test]
fn a_restart_behind_a_stand_in_for_register_and_acquire_serves_17_rounds_later() {
    let stood = |form, detach, wait| Case {
        acquire: Some(wait),
        ..case_of(Some(form), detach)
    };
    for root in ROOTS {
        for form in FORMS {
            for wait in [30, 60] {
                let row = armed(&Config::reenroll(root), stood(form, None, wait));
                println!("{} {}", shown("exit", root, &row), stand_in(&row.case));
                let (case, report) = (&row.case, &row.report);
                assert_eq!(case.acquired, [(0, 1004), (1, 1004), (2, 1006)]);
                self_arm(case, form);
                let dark = u32::try_from(wait + 17).unwrap();
                assert_eq!(
                    case.not_live,
                    [dark, dark, dark, 0, 0, 0],
                    "{:?}",
                    case.trace
                );
                let lives = from_event(case, &case.lives);
                let later: Vec<_> = lives.iter().filter(|seen| seen.3 > 0).collect();
                let live = wait + 17;
                assert_eq!(
                    later,
                    [
                        &(0, 1004, 7, live),
                        &(1, 1004, 7, live),
                        &(2, 1006, 7, live)
                    ]
                );
                assert_eq!(moves(case), [2, 2, 2, 0, 0, 0]);
                let verdicts = &report.verdicts;
                for verdict in [
                    &verdicts.one_owner,
                    &verdicts.keeps_volume,
                    &verdicts.retained,
                ] {
                    assert_eq!(*verdict, Verdict::Pass, "{}", report.summary());
                }
                assert_eq!(verdicts.settles, Verdict::Pass, "{}", report.summary());
                assert_eq!(report.credit(), Verdict::Unrun(hosts::TAKEOVERS));

                let row = armed(&Config::settle(root), stood(form, Some((3, 20)), wait));
                println!("{} {}", shown("exit", root, &row), stand_in(&row.case));
                let case = &row.case;
                assert_eq!(case.acquired, [(3, 1001)]);
                self_arm(case, form);
                let dark = u32::try_from(wait + 16).unwrap();
                assert_eq!(case.not_live, [0, 0, 0, dark, 0, 0], "{:?}", case.trace);
                let lives = from_event(case, &case.lives);
                let later: Vec<_> = lives.iter().filter(|seen| seen.3 > 0).collect();
                assert_eq!(later, [&(3, 1001, 7, wait + 17)]);
                assert_eq!(moves(case), [0, 0, 0, 2, 0, 0]);
            }
        }
    }
}

fn stand_in(case: &Case) -> String {
    format!(
        "stand-in {:?} commands behind it {:?}",
        case.acquired, case.behind
    )
}

/// Each restart behind the stand-in issues Report #1, the self Preempt-and-Abort and Report #2. The owner's
/// ended-key Preempt follows only when `form` is [`Ended::Unheld`] and `case.detach` is `None`.
fn self_arm(case: &Case, form: Ended) {
    assert_eq!(case.behind.len(), case.acquired.len());
    for commands in &case.behind {
        assert_eq!(
            commands[..3],
            ["report", "preempt", "report"],
            "{:?}",
            case.trace
        );
        let reclaimed: &[&str] = match (form, case.detach) {
            (Ended::Unheld, None) => &["ended"],
            _ => &[],
        };
        assert_eq!(&commands[3..], reclaimed, "{:?}", case.trace);
    }
}

use std::collections::BTreeMap;

use super::unattached::{CASE, Case, Seen};
use super::*;

const OBSERVE: u64 = 400;
const WARM: [u64; 3] = [20, 40, 80];
const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;
const ORDER: &str =
    "an attach request preceded its attach record or a detach preceded its pair's drop";
const UNSCRIPTED: &str = "a tenure's serving duties ended at an exit its scenario does not script";
const SETTLED: [usize; 6] = [1, 1, 1, 0, 0, 0];
const MOVED: [usize; 6] = [2, 2, 1, 1, 0, 0];

struct Row {
    case: Case,
    report: Report,
}

fn armed(root: u64, case: Case) -> Row {
    CASE.with(|armed| *armed.borrow_mut() = Some(case));
    let report = run(&Config::reenroll(root));
    let case = CASE.with(|armed| armed.borrow_mut().take());
    let case = case.expect("the armed case");
    let report = report.unwrap_or_else(|stopped| panic!("{stopped:?}: {:?}", case.trace));
    Row { case, report }
}

fn case_of(cell: usize, member: usize, drops: bool, lead: u64) -> Case {
    Case {
        cell,
        member,
        drops,
        lead,
        observe: OBSERVE,
        ..Case::default()
    }
}

fn fired(report: &Report) -> BTreeMap<String, u32> {
    let catalog = crate::failover::report::alarm_tests::catalog();
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "a sealed record the production readers refuse");
    let mut counts = BTreeMap::new();
    for firing in alarms::fired(&catalog, &inputs) {
        *counts.entry(firing.row).or_insert(0) += 1;
    }
    counts
}

fn from_loss(case: &Case, seen: &Seen) -> Vec<(usize, u64, u32, u64)> {
    let lost = case.lost.expect("the owner host's crash");
    (seen.iter())
        .map(|&(cell, host, tries, round)| (cell, host, tries, round - lost))
        .collect()
}

/// The record's owners of each cell behind the loss, less the one the loss found.
fn moves(case: &Case) -> Vec<usize> {
    let owners = |cell: usize| case.owners.iter().filter(|seen| seen.0 == cell).count();
    (0..case.not_live.len())
        .map(|cell| owners(cell) - 1)
        .collect()
}

fn shown(name: &str, root: u64, row: &Row) -> String {
    let (case, report) = (&row.case, &row.report);
    let refused: Vec<(u32, u64, &str)> = (report.hosts.takeovers.iter())
        .filter_map(|attempt| Some((attempt.shard, attempt.host, attempt.refused.as_deref()?)))
        .collect();
    let owners = from_loss(case, &case.owners);
    let behind: Vec<_> = owners.iter().filter(|seen| seen.3 > 0).collect();
    format!(
        "row {name}: root {root} cell {} member {} drops {} lead {} cut {:?}: order breaks {}, refused connects {}, \
         refused takeovers {refused:?}, owners behind the loss {behind:?}, endpoints live {:?} (cell, host, E, rounds \
         from the loss), owner changes {:?}, rounds with no live endpoint {:?}, flip requests {:?}, closed with a \
         request {:?}, torn {}, alarms {:?}, volume kept {:?}, credit {:?}",
        case.cell,
        case.member,
        case.drops,
        case.lead,
        case.cut,
        case.breaks.len(),
        case.refused,
        from_loss(case, &case.lives),
        moves(case),
        case.not_live,
        case.flips,
        case.retired,
        report.duties.torn.len(),
        fired(report).keys().collect::<Vec<_>>(),
        report.verdicts.keeps_volume.rule(),
        report.credit().rule(),
    )
}

/// The control of `row`: the same root and lead with the attachment listed.
fn control(name: &str, root: u64, row: &Row) {
    let case = &row.case;
    let kept = armed(root, case_of(case.cell, case.member, false, case.lead));
    println!("{}", shown(name, root, &kept));
    let (case, report) = (&kept.case, &kept.report);
    assert_eq!((case.breaks.len(), case.refused), (0, 0));
    assert_eq!(moves(case), SETTLED);
    assert_eq!(case.not_live, [21, 21, 21, 0, 0, 0]);
    assert!(case.flips.iter().all(|&flips| flips == 0) && case.retired.is_empty());
    assert!(report.duties.torn.is_empty() && !fired(report).contains_key("hold-device"));
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

fn dropped(name: &str, root: u64, cell: usize, member: usize, lead: u64) -> Row {
    let row = armed(root, case_of(cell, member, true, lead));
    println!("{}", shown(name, root, &row));
    control(name, root, &row);
    let (case, report) = (&row.case, &row.report);
    assert_eq!(
        (case.breaks.len(), case.refused),
        (1, 2),
        "{:?}",
        case.trace
    );
    assert_eq!(report.recon.breaks, case.breaks);
    let host = report.shards[cell].standby.get();
    let shard = cell as u32 + 1;
    let refused: Vec<_> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.is_some())
        .collect();
    let [attempt] = refused[..] else {
        panic!("{refused:?}");
    };
    assert_eq!((attempt.shard, attempt.host), (shard, host));
    assert_eq!(attempt.refused.as_deref(), Some("Ready"));
    assert!(attempt.commands.is_empty(), "{attempt:?}");
    assert!(fired(report).contains_key("hold-device"));
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
    row
}

#[test]
fn a_lone_standby_with_no_attachment_takes_the_record_and_another_host_serves_14_rounds_later() {
    for root in ROOTS {
        for lead in WARM {
            let row = dropped("lone", root, 2, 5, lead);
            let (case, report) = (&row.case, &row.report);
            assert_eq!(moves(case), [1, 1, 2, 0, 0, 0]);
            assert_eq!(case.not_live, [21, 21, 35, 0, 0, 0]);
            assert!(case.flips.iter().all(|&flips| flips == 0) && case.retired.is_empty());
            assert!(report.duties.torn.is_empty());
            assert_eq!(report.verdicts.keeps_volume, Verdict::Pass);
            assert_eq!(report.verdicts.retained, Verdict::Pass);
            assert_eq!(report.credit().rule(), Some(ORDER));
        }
    }
}

#[test]
fn a_standby_host_with_other_shards_loses_each_of_them_behind_its_held_takeover() {
    for root in ROOTS {
        for lead in WARM {
            for cell in [0, 1] {
                let row = dropped("shared", root, cell, 3, lead);
                let (case, report) = (&row.case, &row.report);
                assert_eq!(moves(case), MOVED);
                assert_eq!(case.not_live, [34, 35, 21, 16, 0, 0]);
                // The request is the bring-up's of the tenure the host took beside the held shard.
                let mut flips = [0; 6];
                flips[1 - cell] = 1;
                assert_eq!(case.flips, flips);
                let [closed] = &case.retired[..] else {
                    panic!("{:?}", case.retired);
                };
                assert!(
                    closed.contains("ReportTrigger(ForeignHolder)")
                        && closed.contains("Short(Retire(")
                );
                assert_eq!(report.duties.torn.len(), 2);
                assert_eq!(
                    report.verdicts.keeps_volume.rule(),
                    Some(oracles::FLIP_REQUEST)
                );
                assert_eq!(report.credit().rule(), Some(oracles::FLIP_REQUEST));
            }
        }
    }
}

#[test]
fn inside_the_loop_s_warm_up_the_shard_waits_104_rounds_for_a_live_endpoint() {
    for root in ROOTS {
        let lone = dropped("warm-up", root, 2, 5, 0);
        assert_eq!(moves(&lone.case), [1, 1, 2, 0, 0, 0]);
        assert_eq!(lone.case.not_live, [21, 21, 104, 0, 0, 0]);
        assert_eq!(lone.report.credit().rule(), Some(ORDER));
        let shared = dropped("warm-up", root, 0, 3, 0);
        assert_eq!(moves(&shared.case), MOVED);
        assert_eq!(shared.case.not_live, [104, 39, 21, 16, 0, 0]);
        assert!(shared.case.retired.is_empty());
        assert_eq!(shared.report.credit().rule(), Some(ORDER));
    }
}

#[test]
fn a_host_cut_off_before_its_new_tenures_first_polls_ends_them_with_flip_requests() {
    for root in ROOTS {
        for after in [6, 8, 10, 12, 14, 16, 18, 20, 24] {
            let case = Case {
                cut: Some((3, after)),
                ..case_of(0, 3, false, 40)
            };
            let row = armed(root, case);
            println!("{}", shown("cut", root, &row));
            let (case, report) = (&row.case, &row.report);
            assert_eq!((case.breaks.len(), case.refused), (0, 0));
            assert_eq!(moves(case), MOVED);
            if after >= 18 {
                assert!(case.flips.iter().all(|&flips| flips == 0) && case.retired.is_empty());
                assert_eq!(report.verdicts.keeps_volume, Verdict::Pass);
                assert!(report.failures().next().is_none(), "{}", report.summary());
                continue;
            }
            assert_eq!(case.flips, [1, 1, 0, 0, 0, 0]);
            assert_eq!(case.retired.len(), 2);
            let risen = if after == 16 {
                "Some(Live)"
            } else {
                "Short(Retire("
            };
            for closed in &case.retired {
                assert!(closed.contains("ReportTrigger(ForeignHolder)") && closed.contains(risen));
            }
            assert_eq!(
                report.verdicts.keeps_volume.rule(),
                Some(oracles::FLIP_REQUEST)
            );
            let rule = if after == 16 {
                UNSCRIPTED
            } else {
                oracles::FLIP_REQUEST
            };
            assert_eq!(report.credit().rule(), Some(rule));
        }
    }
}

#[test]
fn with_no_case_armed_the_loss_keeps_its_credit() {
    let report = run(&Config::reenroll(1)).expect("a run that ends");
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    assert_eq!(report.alarms(), Verdict::Pass, "{}", report.summary());
}

#[test]
fn under_the_unrefreshed_hold_no_deposed_tenure_requests_a_flip() {
    use crate::storage::holder_plant::UNREFRESHED_HOLDS;
    UNREFRESHED_HOLDS.set(true);
    for root in ROOTS {
        for lead in WARM {
            for cell in [0, 1] {
                let row = armed(root, case_of(cell, 3, true, lead));
                println!("{}", shown("shared-hold", root, &row));
                let (case, report) = (&row.case, &row.report);
                assert_eq!(moves(case), MOVED);
                assert!(case.flips.iter().all(|&flips| flips == 0) && case.retired.is_empty());
                assert_eq!(report.verdicts.keeps_volume, Verdict::Pass);
            }
        }
        for after in [6, 8, 10, 12, 14, 16, 18, 20, 24] {
            let case = Case {
                cut: Some((3, after)),
                ..case_of(0, 3, false, 40)
            };
            let row = armed(root, case);
            println!("{}", shown("cut-hold", root, &row));
            let (case, report) = (&row.case, &row.report);
            assert_eq!(moves(case), MOVED);
            assert!(case.flips.iter().all(|&flips| flips == 0) && case.retired.is_empty());
            assert_eq!(report.verdicts.keeps_volume, Verdict::Pass);
        }
    }
    UNREFRESHED_HOLDS.set(false);
}

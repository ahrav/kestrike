use super::unattached::{CASE, Case};
use super::*;

const OBSERVE: u64 = 400;
const WARM: [u64; 3] = [20, 40, 80];
const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;
const ORDER: &str =
    "an attach request preceded its attach record or a detach preceded its pair's drop";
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

fn moves(case: &Case) -> Vec<usize> {
    let owners = |cell: usize| case.owners.iter().filter(|seen| seen.0 == cell).count();
    (0..case.not_live.len())
        .map(|cell| owners(cell) - 1)
        .collect()
}

fn requests_no_flip(name: &str, row: &Row) {
    let (case, report) = (&row.case, &row.report);
    assert_eq!(moves(case), MOVED, "{name}: {:?}", case.trace);
    assert!(
        case.flips.iter().all(|&flips| flips == 0),
        "{name}: flip requests {:?}, closed with a request {:?}",
        case.flips,
        case.retired
    );
    assert!(case.retired.is_empty(), "{name}: {:?}", case.retired);
    assert_eq!(report.verdicts.keeps_volume, Verdict::Pass, "{name}");
    assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{name}");
}

#[test]
fn a_standby_host_with_other_shards_loses_each_of_them_with_no_flip_request_behind_its_held_takeover()
 {
    for root in ROOTS {
        for lead in WARM {
            for cell in [0, 1] {
                let name = format!("dropped root {root} lead {lead} cell {cell}");
                let row = armed(root, case_of(cell, 3, true, lead));
                assert_eq!((row.case.breaks.len(), row.case.refused), (1, 2), "{name}");
                requests_no_flip(&name, &row);
                assert_eq!(row.report.credit().rule(), Some(ORDER), "{name}");
            }
        }
    }
}

#[test]
fn a_host_cut_off_before_its_new_tenures_first_polls_ends_them_with_no_flip_request() {
    for root in ROOTS {
        for after in [6, 8, 10, 12, 14, 16, 18] {
            let name = format!("cut root {root} after {after}");
            let case = Case {
                cut: Some((3, after)),
                ..case_of(0, 3, false, 40)
            };
            let row = armed(root, case);
            assert_eq!((row.case.breaks.len(), row.case.refused), (0, 0), "{name}");
            requests_no_flip(&name, &row);
            if after <= 16 {
                let failed: Vec<_> = row.report.failures().collect();
                assert!(failed.is_empty(), "{name}: {}", row.report.summary());
            }
        }
    }
}

#[test]
fn with_no_case_armed_the_loss_keeps_its_credit() {
    let report = run(&Config::reenroll(1)).expect("a run that ends");
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    assert_eq!(report.alarms(), Verdict::Pass, "{}", report.summary());
}

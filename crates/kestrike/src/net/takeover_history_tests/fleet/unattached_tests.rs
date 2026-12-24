//! The zone loop handles an owner's loss in two cases: a standby host loses a volume attachment, or the network
//! isolates that host.

use super::unattached::{CASE, Case};
use super::*;
use crate::failover::takeover::tests::Unfenced;

const OBSERVE: u64 = 400;
const WARM: [u64; 3] = [20, 40, 80];
const CUTS: [u64; 9] = [6, 8, 10, 12, 14, 16, 18, 20, 24];
const LAST_FLIPPING_CUT: u64 = 18;
const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;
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

fn dropped(cell: usize, lead: u64) -> Case {
    Case {
        cell,
        member: 3,
        drops: true,
        lead,
        observe: OBSERVE,
        ..Case::default()
    }
}

fn cut(after: u64) -> Case {
    Case {
        member: 3,
        cut: Some((3, after)),
        lead: 40,
        observe: OBSERVE,
        ..Case::default()
    }
}

fn owner_changes(case: &Case) -> Vec<usize> {
    let changes = |cell: usize| {
        let hosts: Vec<u64> = (case.owners.iter())
            .filter(|seen| seen.0 == cell)
            .map(|seen| seen.1)
            .collect();
        hosts.windows(2).filter(|pair| pair[0] != pair[1]).count()
    };
    (0..case.cells).map(changes).collect()
}

fn requests_no_flip(name: &str, row: &Row) {
    let (case, report) = (&row.case, &row.report);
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

fn requests(name: &str, row: &Row, flips: [usize; 6]) {
    use crate::failover::evidence::NotSole;
    use crate::failover::serving::{Cause, ReportTrigger};
    let (case, report) = (&row.case, &row.report);
    assert_eq!(case.flips, flips, "{name}: {:?}", case.trace);
    let asked: usize = flips.iter().sum();
    assert_eq!(case.retired.len(), asked, "{name}: {:?}", case.retired);
    let foreign = ReportTrigger::new(NotSole::ForeignHolder).map(Cause::Report);
    for (cause, detail) in &case.retired {
        assert_eq!(*cause, foreign, "{name}: {detail}");
    }
    let kept = report.verdicts.keeps_volume.rule();
    assert_eq!(kept, Some(oracles::FLIP_REQUEST), "{name}");
    assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{name}");
}

/// The standby loses a volume attachment before the fleet loses the owner host.
#[test]
fn a_standby_host_whose_attachment_was_dropped_ends_no_tenure_with_a_flip_request() {
    for root in ROOTS {
        for lead in WARM {
            for cell in [0, 1] {
                let name = format!("dropped root {root} lead {lead} cell {cell}");
                let row = armed(root, dropped(cell, lead));
                let met = (row.case.breaks.len(), row.case.refused);
                assert_eq!(met, (1, 0), "{name}: {:#?}", row.case.trace);
                let mut moved = [0, 0, 1, 0, 0, 0];
                moved[1 - cell] = 1;
                assert_eq!(
                    owner_changes(&row.case),
                    moved,
                    "{name}: {:?}",
                    row.case.trace
                );
                requests_no_flip(&name, &row);
            }
        }
    }
}

#[test]
fn a_standby_host_cut_off_behind_the_owner_s_loss_ends_its_tenures_with_no_flip_request() {
    for root in ROOTS {
        for after in CUTS {
            let name = format!("cut root {root} after {after}");
            let row = armed(root, cut(after));
            assert_eq!((row.case.breaks.len(), row.case.refused), (0, 0), "{name}");
            assert_eq!(
                owner_changes(&row.case),
                MOVED,
                "{name}: {:?}",
                row.case.trace
            );
            requests_no_flip(&name, &row);
            let failed = row.report.failures().next();
            assert!(failed.is_none(), "{name}: {}", row.report.summary());
        }
    }
}

/// The `Unfenced` control disables the takeover fence check in both cases.
#[test]
fn control_with_the_takeover_s_fence_check_planted_off_the_drops_and_the_early_cuts_end_tenures_with_flip_requests()
 {
    let _unfenced = Unfenced::set();
    for root in [1] {
        for lead in WARM {
            for cell in [0, 1] {
                let name = format!("unfenced dropped root {root} lead {lead} cell {cell}");
                let row = armed(root, dropped(cell, lead));
                let met = (row.case.breaks.len(), row.case.refused);
                assert_eq!(met, (1, 2), "{name}: {:#?}", row.case.trace);
                assert_eq!(
                    owner_changes(&row.case),
                    MOVED,
                    "{name}: {:?}",
                    row.case.trace
                );
                let mut flips = [0; 6];
                flips[1 - cell] = 1;
                requests(&name, &row, flips);
            }
        }
        for after in CUTS {
            let name = format!("unfenced cut root {root} after {after}");
            let row = armed(root, cut(after));
            assert_eq!(
                owner_changes(&row.case),
                MOVED,
                "{name}: {:?}",
                row.case.trace
            );
            match after <= LAST_FLIPPING_CUT {
                true => requests(&name, &row, [1, 1, 0, 0, 0, 0]),
                false => requests_no_flip(&name, &row),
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

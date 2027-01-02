use super::ended::Case;
use super::ended_tests::{Row, armed};
use super::unlisted_standby_tests::owner_changes;
use super::*;
use crate::failover::takeover::tests::{NoListing, Unfenced};

const OBSERVE: u64 = 400;
const LEAD: u64 = 40;
const CUTS: [u64; 9] = [6, 8, 10, 12, 14, 16, 18, 20, 24];
const LAST_FLIPPING_CUT: u64 = 18;
const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;
const MOVED: [usize; 6] = [2, 2, 1, 1, 0, 0];
const UNSEALED_CUT: u64 = 6;
const MOVED_ONCE: [usize; 6] = [1, 1, 1, 1, 0, 0];

fn cut(root: u64, after: u64) -> Row {
    let case = Case {
        cut: Some((3, LEAD, after)),
        observe: OBSERVE,
        ..Case::default()
    };
    armed(&Config::reenroll(root), case)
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

#[test]
fn a_standby_host_cut_off_behind_the_owner_s_loss_ends_its_tenures_with_no_flip_request() {
    for root in ROOTS {
        for after in CUTS {
            let name = format!("cut root {root} after {after}");
            let row = cut(root, after);
            let moved = match after {
                UNSEALED_CUT => MOVED_ONCE,
                _ => MOVED,
            };
            assert_eq!(
                owner_changes(&row.case),
                moved,
                "{name}: {:?}",
                row.case.trace
            );
            requests_no_flip(&name, &row);
            let failed = row.report.failures().next();
            assert!(failed.is_none(), "{name}: {}", row.report.summary());
        }
    }
}

/// The takeover asks the fence's marks and its own listing. Each one alone stops the flip requests of the early cuts,
/// and they come back with both away.
#[test]
fn control_with_the_takeover_s_marks_and_its_listing_both_away_the_early_cuts_request_flips() {
    for (marks, listing) in [(true, false), (false, true), (false, false)] {
        let _unfenced = (!marks).then(Unfenced::set);
        let _unlisted = (!listing).then(NoListing::set);
        for after in CUTS {
            let name = format!("marks {marks}, listing {listing}, cut root 1 after {after}");
            let row = cut(1, after);
            if marks || listing {
                requests_no_flip(&name, &row);
                continue;
            }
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

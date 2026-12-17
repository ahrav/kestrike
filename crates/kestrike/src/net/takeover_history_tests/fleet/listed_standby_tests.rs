//! LISTED-STANDBY, a prototype of `failover::zone_loop::plan`, on the rows of `unattached_tests`: the zone loop
//! reads a named standby whose attachment the listing omits as no protection and requests that attach again.

use super::unattached::Case;
use super::unattached_tests::{
    OBSERVE, ORDER, ROOTS, Row, SETTLED, VIEW, WARM, armed, case_of, moves, quiet, shown, synced,
};
use super::*;
use crate::failover::zone_loop::plan::LISTED_STANDBY;

/// One row with the prototype armed on this thread for the run.
fn listed(root: u64, case: Case) -> Row {
    LISTED_STANDBY.set(true);
    let row = armed(root, case);
    LISTED_STANDBY.set(false);
    row
}

/// The row reads as the control's: the standby's takeover meets its device and no other shard moves.
fn restored(row: &Row) {
    quiet(row, 0);
    assert_eq!(moves(&row.case), SETTLED);
    assert_eq!(row.case.not_live, [21, 21, 21, 0, 0, 0]);
    assert!(row.report.duties.torn.is_empty());
}

#[test]
fn an_attach_requested_again_20_rounds_ahead_of_the_loss_restores_the_standby_s_takeover() {
    for root in ROOTS {
        for lead in WARM {
            for (cell, member) in [(2, 5), (0, 3), (1, 3)] {
                let case = Case {
                    sync: Some(VIEW),
                    ..case_of(cell, member, true, lead)
                };
                let row = listed(root, case);
                println!("{}", shown("listed", root, &row));
                restored(&row);
            }
        }
    }
}

#[test]
fn the_restored_takeover_needs_no_zone_loop_at_the_loss() {
    for root in ROOTS {
        for (cell, member) in [(2, 5), (0, 3)] {
            let case = Case {
                loop_down: Some((0, 600)),
                ..synced(cell, member)
            };
            let row = listed(root, case);
            println!("{}", shown("listed-loop-down", root, &row));
            restored(&row);
            // The present form on the same row: no live endpoint to the horizon.
            let dark = armed(
                root,
                Case {
                    loop_down: Some((0, 600)),
                    ..synced(cell, member)
                },
            );
            assert_eq!(dark.case.not_live[cell], OBSERVE as u32);
        }
    }
}

#[test]
fn a_loss_inside_12_rounds_of_the_drop_finds_the_attach_unrequested_or_unlisted() {
    for root in ROOTS {
        for lead in [0, 4, 8, 12] {
            let case = Case {
                sync: Some(VIEW),
                ..case_of(2, 5, true, lead)
            };
            let row = listed(root, case);
            println!("{}", shown("listed-early", root, &row));
            assert_eq!((row.case.breaks.len(), row.case.refused), (1, 2));
            assert_eq!(moves(&row.case), [1, 1, 2, 0, 0, 0]);
            assert!(row.case.not_live[2] > 21, "{:?}", row.case.not_live);
            assert_eq!(row.report.credit().rule(), Some(ORDER));
        }
    }
}

#[test]
fn with_the_attachment_listed_the_rule_changes_no_row() {
    for root in ROOTS {
        for lead in WARM {
            let case = Case {
                sync: Some(VIEW),
                ..case_of(2, 5, false, lead)
            };
            let row = listed(root, case);
            println!("{}", shown("listed-control", root, &row));
            let (case, report) = (&row.case, &row.report);
            assert_eq!((case.breaks.len(), case.refused), (0, 0));
            assert_eq!(moves(case), SETTLED);
            assert_eq!(case.not_live, [21, 21, 21, 0, 0, 0]);
            assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
        }
    }
}

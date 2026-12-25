//! The saturation's row budget. The saturation admits at most its budget of requests, whatever
//! their outcome: where its span is still open as the loop asks for the request behind that
//! many, the run takes the decisions of the requests it has admitted and stops, with a row for
//! each of them and neither the phase's closing line nor a last line. A saturation that admits
//! exactly its budget closes. The driver's budget is the count one measure takes.

use super::support_tests::{CONCURRENCY, Case, File, Rig};
use super::{Stop, TURN_US, driver};
use crate::measure::bounds::COUNT_MAX;

/// The driver's own files name nothing of this crate, so the driver states the budget as a
/// number of its own: it is the most samples the judge of a measure and the reader of a
/// driver's file take in one row.
#[test]
fn the_saturation_s_row_budget_is_the_count_one_row_of_a_measure_takes() {
    assert_eq!(driver::SATURATION_ROWS_MAX, COUNT_MAX);
}

/// The run of the driver on a rig with no fault under `budget`: the rig, the file and how the
/// run ended.
fn runs(case: &Case, budget: u64) -> (Rig, File, Result<(), Stop>) {
    let mut rig = Rig::default();
    let (file, ended) = case.run(&mut rig, |rig, tape, out| {
        driver::drive_within(rig, tape, false, None, out, budget)
    });
    (rig, file, ended)
}

/// The count of turns `rig` took from `begin_us` on.
fn turns_from(rig: &Rig, begin_us: u64) -> usize {
    let turns = rig.turn_ends.iter();
    turns.filter(|end_us| **end_us > begin_us).count()
}

/// The stand-in decides each request a turn behind its admission, so the saturation of three
/// slots admits three requests a turn, 3,000 over its span of one second. Under a budget of 256
/// the run stops ahead of the 257th: the client admits 256 saturation GETs, the file holds the
/// clean run's lines through the row of the 256th and nothing behind it, so neither the
/// saturation's closing line nor a last line, and the driver takes the 86 turns that decide
/// those requests and no more. At the exact boundary, a budget of the 3,000 the span admits,
/// the run closes with the clean run's file, and one below it the run stops ahead of the
/// 3,000th. A driver that held no budget closes each run, and one that stopped at the budget
/// whether or not its span had passed stops the run of 3,000.
#[test]
fn a_saturation_stops_ahead_of_the_request_behind_its_budget_and_closes_at_exactly_its_budget() {
    let case = Case::new();
    let (unbounded, clean, ended) = runs(&case, u64::MAX);
    assert!(ended.is_ok(), "{ended:?}");
    let begin_us = clean.span("saturation").begin_us;
    let whole = CONCURRENCY as u64 * case.saturation_us / TURN_US;
    assert_eq!(clean.span("saturation").rows.len() as u64, whole);
    assert_eq!(whole, 3_000);
    for budget in [256, whole - 1] {
        let (rig, file, ended) = runs(&case, budget);
        assert!(
            matches!(ended, Err(Stop::Budget(rows)) if rows == budget),
            "{ended:?}"
        );
        let line = format!(
            "the run stopped in saturation: the phase admitted {budget} requests, its row \
             budget, with its span still open"
        );
        assert_eq!(ended.expect_err("the run stops").to_string(), line);
        // The rows of the clean run through the last request the budget admits.
        let last = clean.line_of("saturation", budget as usize - 1);
        assert_eq!(file.lines, clean.lines[..=last]);
        let saturation = file.span("saturation");
        assert_eq!(
            (saturation.rows.len() as u64, saturation.end_us),
            (budget, None)
        );
        let admitted = rig.gets.iter().filter(|(at_us, _)| *at_us >= begin_us);
        assert_eq!(admitted.count() as u64, budget);
        let turns = budget.div_ceil(CONCURRENCY as u64) as usize;
        assert_eq!(turns_from(&rig, begin_us), turns, "budget {budget}");
    }
    let (rig, file, ended) = runs(&case, whole);
    assert!(ended.is_ok(), "{ended:?}");
    assert_eq!(file.lines, clean.lines);
    assert_eq!(rig.gets, unbounded.gets);
}

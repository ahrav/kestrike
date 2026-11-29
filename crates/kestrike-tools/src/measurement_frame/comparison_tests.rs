use super::*;
use crate::measurement_frame::edits_support::{all_rows, assert_outcome, built, line_of, rows_at};
use crate::measurement_frame::records::RecordKind;
use crate::measurement_frame::records_support::committed;
use crate::measurement_frame::test_support::members;

const LINES: [u64; 8] = [936, 940, 943, 946, 949, 950, 951, 954];

fn parts(frame: &Value) -> (&Value, Object) {
    let frame = members(frame);
    let mut terms = Object::new();
    for section in ["fields", "stages"] {
        for (name, term) in members(frame.get(section).expect("the frame holds the section")).iter()
        {
            terms.insert(name.clone(), term.clone());
        }
    }
    (frame.get("comparison").expect("a comparison"), terms)
}

fn committed_pass() {
    let (comparison, terms) = parts(committed().0.get(RecordKind::Frame).document());
    check_comparison(comparison, &terms).expect("the committed comparison passes");
}

fn run(line: Option<u64>) -> usize {
    let rows = rows_at("comparison", line);
    for row in &rows {
        let (records, _) = built(row);
        let (comparison, terms) = parts(records.get(RecordKind::Frame).document());
        assert_outcome(row, &check_comparison(comparison, &terms), str::to_owned);
    }
    rows.len()
}

#[test]
fn the_recorded_passing_rows_pass() {
    committed_pass();
    assert!(run(None) >= 8);
}

#[test]
fn keys_other_than_the_comparison_keys_refuse_alone() {
    committed_pass();
    run(Some(936));
}

#[test]
fn contrasts_or_block_sets_off_their_names_and_order_refuse_alone() {
    committed_pass();
    run(Some(940));
}

#[test]
fn report_rows_off_the_terms_or_without_distinct_strata_refuse_alone() {
    committed_pass();
    run(Some(943));
}

#[test]
fn row_classes_off_the_rows_or_the_classes_refuse_alone() {
    committed_pass();
    run(Some(946));
}

#[test]
fn column_labels_off_their_constant_refuse_alone() {
    committed_pass();
    run(Some(949));
}

#[test]
fn verdicts_off_their_constant_refuse_alone() {
    committed_pass();
    run(Some(950));
}

#[test]
fn statement_lists_without_distinct_statements_refuse_alone() {
    committed_pass();
    run(Some(951));
}

#[test]
fn a_sizing_hand_off_off_its_owner_or_the_terms_refuses_alone() {
    committed_pass();
    run(Some(954));
}

#[test]
fn every_recorded_row_names_a_line_of_the_check() {
    for row in all_rows("comparison") {
        let line = line_of(row);
        assert!(line.is_none_or(|line| LINES.contains(&line)), "{line:?}");
    }
}

use super::super::case_tests::fields as recorded_fields;
use super::super::extent::tests::{cases_follow, member, refusals_follow, source};
use super::super::extent::witnesses;
use super::super::{DISPATCH, forms};
use super::*;
use crate::paths::tests::Scratch;

const DOCUMENT: &str = include_str!("visit_recorded.json");

#[test]
fn the_visit_cases_texts_and_commands_are_the_recorded_rows() {
    cases_follow("visit", DOCUMENT, 25, "8");
}

#[test]
fn the_visit_refusals_settings_and_reads_are_the_recorded_rows() {
    refusals_follow("visit", DOCUMENT);
}

#[test]
fn a_mutant_holds_bound_ahead_of_its_own_settings_as_recorded() {
    let made = member("visit", DOCUMENT, "made");
    let [row] = made.as_slice() else {
        panic!("one made mutant: {made:?}")
    };
    let table: [MutantRow; 1] = [(
        "Made",
        &["a"],
        ("x", "y"),
        &[("ZED", "1"), ("AAA", "2"), ("BOUND", "9")],
    )];
    let cases = generate(&table).unwrap();
    assert_eq!(
        cases.last(),
        Some(&Case::try_from(recorded_fields(row)).unwrap())
    );
    assert_eq!(cases.len(), 2 + WITNESSES.len() + 2 * RUNS.len() + 1);
}

#[test]
fn the_witness_table_is_the_models_declarations_in_file_order() {
    let model = std::fs::read_to_string(source().join("visit.qnt")).unwrap();
    assert_eq!(witnesses("visit", Some(&model)).unwrap(), WITNESSES);
}

#[test]
fn the_visit_cases_list_with_no_model_text_and_from_a_source_without_the_model() {
    let any = forms::safety("visit").unwrap();
    assert_eq!(DISPATCH.family_cases(&any, None).unwrap().len(), 25);
    let scratch = Scratch::new("visit-no-model");
    for model in ["extent.qnt", "pool.qnt"] {
        std::fs::copy(source().join(model), scratch.0.join(model)).unwrap();
    }
    let listed = DISPATCH.cases(&scratch.0).unwrap();
    let visits = listed.iter().filter(|case| case.fields().family == "visit");
    assert_eq!(visits.count(), 25);
}

#[test]
fn the_writer_reads_each_named_trace_from_the_run_of_that_name() {
    let recipe = |name: &str| recipes().into_iter().find(|(n, _)| *n == name).unwrap().1;
    let run = |name: &str| RUNS.iter().find(|(n, _, _)| *n == name).unwrap().1;
    assert_eq!(recipe("three_extents"), run("visit-run-three-extents"));
    assert_eq!(recipe("right_held"), run("visit-run-right-held"));
    assert_ne!(recipe("three_extents"), recipe("right_held"));
    let names: Vec<_> = recipes().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["three_extents", "right_held", "beside", "direct"]);
}

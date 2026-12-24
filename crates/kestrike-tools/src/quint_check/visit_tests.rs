//! `visit_recorded.json` records the expected cases, texts, commands and refusals from the visit family's Python module.

use super::super::dispatch::WitnessModel;
use super::super::extent::tests::{cases_follow, refusals_follow, source};
use super::super::{DISPATCH, forms};
use super::*;
use crate::paths::tests::Scratch;

const DOCUMENT: &str = include_str!("visit_recorded.json");

#[test]
fn the_visit_cases_texts_and_commands_follow_the_recorded_rows() {
    cases_follow("visit", DOCUMENT, 25, "8");
}

#[test]
fn the_visit_refusals_settings_and_reads_are_the_recorded_rows() {
    refusals_follow("visit", DOCUMENT);
}

#[test]
fn the_witness_table_is_the_models_declarations_in_file_order() {
    let model = crate::quint_check::sweep_tests::source_text(&source(), "visit.qnt");
    assert_eq!(forms::witnesses(&model).collect::<Vec<_>>(), WITNESSES);
}

#[test]
fn the_visit_cases_list_with_no_model_text_and_from_a_source_without_the_model() {
    let any = forms::safety("visit").unwrap();
    assert_eq!(DISPATCH.family_cases(&any, None).unwrap().len(), 25);
    let scratch = Scratch::new("visit-no-model");
    for (_, family) in DISPATCH.0 {
        if let Some(WitnessModel { file: model, .. }) = family.module.witness_model
            && model != "visit.qnt"
        {
            crate::quint_check::sweep_tests::staged(&source(), model, &scratch.0).unwrap();
        }
    }
    let listed = DISPATCH.cases(&scratch.0).unwrap();
    let visits = listed.iter().filter(|case| case.fields().family == "visit");
    assert_eq!(visits.count(), 25);
}

#[test]
fn the_writer_reads_each_named_trace_from_the_run_of_that_name() {
    let recipe = |name: &str| recipes().into_iter().find(|(n, _)| *n == name).unwrap().1;
    let cases = cases(None).unwrap();
    let run = |name: &str| {
        let case = cases.iter().find(|case| case.fields().name == name);
        case.unwrap().fields().recipe.clone()
    };
    assert_eq!(run("visit-run-three-extents"), recipe("three_extents"));
    assert_eq!(run("visit-run-right-held"), recipe("right_held"));
    assert_ne!(recipe("three_extents"), recipe("right_held"));
    let names: Vec<_> = recipes().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["three_extents", "right_held", "beside", "direct"]);
}

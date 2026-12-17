use super::super::extent::tests::source;
use super::super::{DISPATCH, Expected};
use super::*;
use crate::tools::starting_fixtures;

fn model() -> String {
    std::fs::read_to_string(source().join("starting.qnt")).unwrap()
}

fn listed() -> Vec<Case> {
    let any = forms::safety(FAMILY_NAME).unwrap();
    DISPATCH.family_cases(&any, None).unwrap()
}

#[test]
fn the_witness_table_is_the_models_declarations_in_file_order() {
    assert_eq!(forms::witnesses(&model()).collect::<Vec<_>>(), WITNESSES);
}

#[test]
fn the_family_lists_its_cases_with_no_model_text_and_the_named_mutant_ends_in_its_violation() {
    let cases = listed();
    assert_eq!(
        cases.len(),
        2 + WITNESSES.len() + 2 * RUNS.len() + MUTANTS.len()
    );
    assert_eq!(cases.len(), 33);
    let named = |name: &str| {
        let case = cases.iter().find(|case| case.fields().name == name);
        let fields = case.unwrap_or_else(|| panic!("no case {name}")).fields();
        (fields.expected, fields.invariant.clone())
    };
    assert_eq!(
        named("starting-mutant-hand-over-after-start"),
        (
            Expected::Violation,
            Some("finalNeverReplacesSuccessor".into())
        )
    );
    assert_eq!(
        named("starting-reach-witnessRestartBehindKill"),
        (Expected::Violation, Some("unreached".into()))
    );
    assert_eq!(
        named("starting-safety"),
        (Expected::Ok, Some("safety".into()))
    );
}

#[test]
fn each_mutant_replaces_one_place_of_the_model_and_is_judged_by_a_conjunct_of_safety() {
    let model = model();
    let safety = model
        .lines()
        .find(|line| line.starts_with("  val safety = "));
    let conjuncts: Vec<&str> = safety.unwrap()["  val safety = ".len()..]
        .split(" and ")
        .collect();
    let mut judged = Vec::new();
    for case in listed()
        .iter()
        .filter(|case| !case.fields().mutations.is_empty())
    {
        let fields = case.fields();
        let mutated = forms::mutate(case, model.clone()).unwrap();
        assert_ne!(mutated, model, "{}", fields.name);
        let texts = (FAMILY.inputs)(case, &source()).unwrap();
        assert_eq!(
            texts[0],
            ("starting.qnt".to_owned(), mutated),
            "{}",
            fields.name
        );
        let bound = format!("import starting(BOUND = {}).*", fields.recipe.len());
        assert!(
            texts[1].1.contains(&bound),
            "{}: {}",
            fields.name,
            texts[1].1
        );
        judged.push(fields.invariant.clone().unwrap());
    }
    judged.sort_unstable();
    judged.dedup();
    let mut conjuncts: Vec<String> = conjuncts.into_iter().map(str::to_owned).collect();
    conjuncts.sort_unstable();
    assert_eq!(judged, conjuncts);
}

#[test]
fn the_checked_runs_are_the_writer_s_first_recipes_under_their_names() {
    let cases = listed();
    for (at, name) in [
        "kill-restart",
        "hand-over-then-start",
        "abandoned-hand-over",
    ]
    .into_iter()
    .enumerate()
    {
        let (row, recipe) = starting_fixtures::RECIPES[at];
        assert_eq!(row.replace('_', "-"), name);
        for case in [
            format!("starting-run-{name}"),
            format!("starting-run-{name}-reached"),
        ] {
            let run = cases.iter().find(|listed| listed.fields().name == case);
            assert_eq!(run.unwrap().fields().recipe, recipe, "{case}");
        }
    }
    assert_eq!(starting_fixtures::RECIPES.len(), 6);
    assert_eq!(starting_fixtures::SEEDS.len(), 6);
    assert_eq!(BOUND, starting_fixtures::STEPS.to_string());
}

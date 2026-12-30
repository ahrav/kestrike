use std::collections::BTreeSet;

use super::super::extent::tests::source;
use super::super::{DISPATCH, Depth, Expected, Refused, SessionModel, judge};
use super::*;
use crate::json::{Integer, Value};

fn model() -> String {
    crate::quint_check::sweep_tests::source_text(&source(), "siblings.qnt")
}

fn listed() -> Vec<Case> {
    let any = forms::safety(FAMILY_NAME).unwrap();
    DISPATCH.family_cases(&any, None).unwrap()
}

fn case_named<'c>(cases: &'c [Case], name: &str) -> &'c Case {
    let case = cases.iter().find(|case| case.fields().name == name);
    case.unwrap_or_else(|| panic!("no case {name}"))
}

/// `conjuncts` treats the next indented doc comment as the end of `safety`.
fn conjuncts(model: &str) -> Vec<String> {
    let from = model
        .find("  val safety = ")
        .expect("the model defines safety");
    let text = &model[from + "  val safety = ".len()..];
    let text = &text[..text.find("\n  ///").expect("a doc comment follows safety")];
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").split(" and ").map(str::to_owned).collect()
}

/// `step_actions` returns the bare action names in `step`'s `any` block.
fn step_actions(model: &str) -> Vec<String> {
    let from = model
        .find("    any {")
        .expect("the model's step picks one action");
    let text = &model[from + "    any {".len()..];
    let text = &text[..text.find('}').expect("the pick closes")];
    let mut names = vec![String::new()];
    let mut depth = 0usize;
    for letter in text.chars() {
        match letter {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => names.push(String::new()),
            _ if depth == 0 && !letter.is_whitespace() => names.last_mut().unwrap().push(letter),
            _ => {}
        }
    }
    names
}

#[test]
fn the_witness_table_is_the_models_declarations_in_file_order() {
    assert_eq!(forms::witnesses(&model()).collect::<Vec<_>>(), WITNESSES);
}

/// The mutants' declared invariants must match the conjuncts of `safety` as a set.
#[test]
fn each_conjunct_of_safety_has_a_mutant_and_each_mutant_replaces_one_place_of_the_model() {
    let model = model();
    let mut judged = BTreeSet::new();
    let cases = listed();
    let mutants: Vec<&Case> = cases
        .iter()
        .filter(|case| !case.fields().mutations.is_empty())
        .collect();
    assert_eq!(mutants.len(), MUTANTS.len());
    for case in mutants {
        let fields = case.fields();
        assert_eq!(fields.expected, Expected::Violation, "{}", fields.name);
        let mutated = forms::mutate(case, model.clone()).unwrap();
        assert_ne!(mutated, model, "{}", fields.name);
        let texts = (FAMILY.inputs)(case, &source()).unwrap();
        let own = ("siblings.qnt".to_owned(), mutated);
        assert_eq!(texts[0], own, "{}", fields.name);
        let bound = format!("import siblings(BOUND = {}).*", fields.recipe.len());
        assert!(texts[1].1.contains(&bound), "{}", fields.name);
        judged.insert(fields.invariant.clone().unwrap());
    }
    let safety: BTreeSet<String> = conjuncts(&model).into_iter().collect();
    assert_eq!(safety.len(), 6);
    assert_eq!(judged, safety);
}

#[test]
fn each_recipe_stays_within_the_bound_on_actions_of_the_models_step_and_together_they_take_each_one()
 {
    let actions = step_actions(&model());
    assert_eq!(actions.len(), 14, "{actions:?}");
    let bound: usize = BOUND.parse().unwrap();
    let mut taken = BTreeSet::new();
    let cases = listed();
    let directed: Vec<&Case> = cases
        .iter()
        .filter(|case| !case.fields().recipe.is_empty())
        .collect();
    assert_eq!(directed.len(), 2 * RUNS.len() + MUTANTS.len());
    for case in directed {
        let fields = case.fields();
        assert!(fields.recipe.len() <= bound, "{}", fields.name);
        for action in &fields.recipe {
            let name = action.split('(').next().unwrap().to_owned();
            assert!(actions.contains(&name), "{}: {action}", fields.name);
            taken.insert(name);
        }
    }
    assert_eq!(taken, actions.into_iter().collect::<BTreeSet<_>>());
}

#[test]
fn the_safety_case_declares_the_bound_s_depth_and_each_reach_case_a_trace_within_it() {
    let cases = listed();
    assert_eq!(
        cases.len(),
        2 + WITNESSES.len() + 2 * RUNS.len() + MUTANTS.len()
    );
    for case in &cases {
        let fields = case.fields();
        let safety = fields.name == "siblings-safety";
        let reach = fields.name.starts_with("siblings-reach-");
        let depth = fields.depth.as_ref().map(Depth::as_str);
        assert_eq!(depth, safety.then_some("17"), "{}", fields.name);
        let after = reach.then(|| Integer::from(1u64));
        assert_eq!(fields.after, after, "{}", fields.name);
    }
    let judged = |case: &Case, log: &str, status: u64| {
        let status = Value::Integer(Integer::from(status));
        judge(&DISPATCH, case, log, &status, &SessionModel::no_session())
    };
    let searched = |depth: usize| {
        format!(
            "9 states generated, 7 distinct states found, 0 states left on queue.\nThe depth of the complete \
             state graph search is {depth}.\nModel checking completed. No error has been found.\n[ok] No \
             violation found\n"
        )
    };
    let safety = case_named(&cases, "siblings-safety");
    assert!(judged(safety, &searched(17), 0).is_ok());
    let refused = "siblings-safety: the search reached depth 16, not 17";
    assert_eq!(
        judged(safety, &searched(16), 0),
        Err(Refused::Mismatch(refused.into()))
    );
    let traced = |states: usize| {
        let states: String = (1..=states)
            .map(|at| format!("State {at}: made\n"))
            .collect();
        format!(
            "17 states generated, 7 distinct states found, 0 states left on queue.\nThe depth of the complete \
             state graph search is 5.\nError: Invariant q_inv is violated.\n[violation] Found an issue\n{states}"
        )
    };
    for witness in WITNESSES {
        let reach = case_named(&cases, &format!("siblings-reach-{witness}"));
        assert!(judged(reach, &traced(17), 1).is_ok(), "{witness}");
        let Err(Refused::Mismatch(past)) = judged(reach, &traced(18), 1) else {
            panic!("{witness}: a trace of 18 states passes");
        };
        assert!(past.ends_with(" with 1 < N <= 17"), "{past}");
    }
}

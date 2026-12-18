use super::super::extent::tests::source;
use super::super::{DISPATCH, Expected, Refused, SessionModel, judge};
use super::*;
use crate::json::{Object, Value};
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
    assert_eq!(BOUND, starting_fixtures::STEPS.to_string());
}

/// The judge credits a completed safety search at the depth of `BOUND` steps and a witness trace of two
/// states to `BOUND + 1`, and refuses a completed search of another depth and a trace of more states, each
/// with the counts and the end lines of a run it would credit. The depth is the one the line directly behind
/// the last state-count summary states whole: the bound's depth behind an earlier summary, in a later line
/// that quotes the sentence, and ahead of a fraction is no depth of the search. A trace's states are its
/// headers of the form `State <label>: `: a trace one state past the bound whose last header holds a tab
/// behind its colon, or ends at the colon, is refused by that header and not counted as one state shorter.
#[test]
fn the_judge_refuses_a_safety_search_off_the_bound_s_depth_and_a_witness_trace_off_the_bound() {
    let cases = listed();
    let named = |name: &str| {
        let case = cases.iter().find(|case| case.fields().name == name);
        case.unwrap_or_else(|| panic!("no case {name}"))
    };
    let session = SessionModel::no_session();
    let judged = |case: &Case, log: &str, status: u64| {
        let status = Value::Integer(Integer::from(status));
        judge(&DISPATCH, case, log, &status, &session)
    };
    let sentence = |refused: Result<Object, Refused>| match refused {
        Err(Refused::Mismatch(sentence)) => sentence,
        other => panic!("a mismatch: {other:?}"),
    };
    let searched = |depth: usize| {
        format!(
            "9 states generated, 7 distinct states found, 0 states left on queue.\nThe depth of the complete \
             state graph search is {depth}.\nModel checking completed. No error has been found.\n[ok] No \
             violation found\n"
        )
    };
    let safety = named("starting-safety");
    let deep: usize = BOUND.parse().unwrap();
    assert!(judged(safety, &searched(deep + 1), 0).is_ok());
    assert_eq!(
        sentence(judged(safety, &searched(5), 0)),
        "starting-safety: the search reached depth 5, not 17"
    );
    let summary = "9 states generated, 7 distinct states found, 0 states left on queue.\n";
    let depth = |depth: &str| format!("The depth of the complete state graph search is {depth}.\n");
    let end = "Model checking completed. No error has been found.\n[ok] No violation found\n";
    let bound = (deep + 1).to_string();
    for (log, shown) in [
        (format!("{summary}{}{summary}{end}", depth(&bound)), "None"),
        (
            format!("{summary}{}note: {}{end}", depth("5"), depth(&bound)),
            "5",
        ),
        (
            format!("{summary}{}{end}", depth(&format!("{bound}.5"))),
            "None",
        ),
    ] {
        assert_eq!(
            sentence(judged(safety, &log, 0)),
            format!("starting-safety: the search reached depth {shown}, not 17"),
            "{log}"
        );
    }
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
        let reach = named(&format!("starting-reach-{witness}"));
        for states in [2, deep + 1] {
            assert!(judged(reach, &traced(states), 1).is_ok(), "{witness}");
        }
        let past = sentence(judged(reach, &traced(deep + 2), 1));
        assert!(past.ends_with(" with 1 < N <= 17"), "{past}");
        for (last, shown) in [
            ("State 18:\tmade\n", r"'State 18:\t'"),
            ("State 18:\n", "'State 18:'"),
        ] {
            let log = format!("{}{last}", traced(deep + 1));
            assert_eq!(
                sentence(judged(reach, &log, 1)),
                format!(
                    "starting-reach-{witness}: the violation's trace holds the state header {shown}, not \
                     one of the form 'State <label>: '"
                )
            );
        }
    }
}

/// The bounds follow the cases' names. A listing in another order gives each case the bound it has in the
/// family's own order: the safety case the depth of `BOUND` steps, each witness's reach case a trace past
/// its first state, and no other case either. A listing that lacks a reach case or holds the safety case
/// twice is refused.
#[test]
fn the_bounds_stand_on_the_safety_case_and_each_reach_case_by_name_in_any_order() {
    let listed = forms::checked(FAMILY_NAME, WITNESSES, &RUNS).unwrap();
    let own = bounded(listed.clone()).unwrap();
    for case in &own {
        let fields = case.fields();
        let safety = fields.name == "starting-safety";
        let reach = fields.name.starts_with("starting-reach-");
        let depth = fields.depth.as_ref().map(Depth::as_str);
        assert_eq!(depth, safety.then_some("17"), "{}", fields.name);
        let after = reach.then(|| Integer::from(1u64));
        assert_eq!(fields.after, after, "{}", fields.name);
    }
    let mut turned = listed.clone();
    turned.reverse();
    let mut turned = bounded(turned).unwrap();
    turned.reverse();
    assert_eq!(turned, own);
    let mut short = listed.clone();
    short.retain(|case| case.fields().name != "starting-reach-witnessWake");
    assert_eq!(
        bounded(short).unwrap_err().to_string(),
        "starting: 21 cases take a bound, not the safety case and the reach case of each of the 21 \
         witnesses"
    );
    let mut twice = listed.clone();
    twice.push(listed[1].clone());
    assert_eq!(
        bounded(twice).unwrap_err().to_string(),
        "starting-safety: the case is listed twice"
    );
}

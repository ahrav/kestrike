use super::super::extent::tests::source;
use super::super::starting::tests::{case_named, judged, searched, sentence};
use super::super::{DISPATCH, Expected};
use super::*;

fn model() -> String {
    crate::quint_check::sweep_tests::source_text(&source(), "shell.qnt")
}

fn listed() -> Vec<Case> {
    let any = forms::safety(FAMILY_NAME).unwrap();
    DISPATCH.family_cases(&any, None).unwrap()
}

#[test]
fn the_witness_table_is_the_model_s_declarations_in_file_order() {
    assert_eq!(forms::witnesses(&model()).collect::<Vec<_>>(), WITNESSES);
}

#[test]
fn the_dispatch_lists_the_typecheck_the_safety_search_sixteen_reach_cases_and_the_mutant() {
    let cases = listed();
    let names: Vec<&str> = cases
        .iter()
        .map(|case| case.fields().name.as_str())
        .collect();
    assert_eq!(names.len(), 19);
    assert_eq!(names[..2], ["shell-typecheck", "shell-safety"]);
    let reached: Vec<String> = WITNESSES
        .iter()
        .map(|witness| format!("shell-reach-{witness}"))
        .collect();
    assert_eq!(names[2..18], reached);
    assert_eq!(names[18], "shell-mutant-stop-skips-the-waiters");
    let declared = |name: &str| {
        let fields = case_named(&cases, name).fields();
        (fields.expected, fields.invariant.clone())
    };
    assert_eq!(
        declared("shell-safety"),
        (Expected::Ok, Some("safety".into()))
    );
    for name in &reached {
        assert_eq!(
            declared(name),
            (Expected::Violation, Some("unreached".into())),
            "{name}"
        );
    }
    assert_eq!(
        declared("shell-mutant-stop-skips-the-waiters"),
        (Expected::Violation, Some("noWaiterAfterStop".into()))
    );
}

/// The mutant serves as a control of the safety case: its invariant is one of the three properties that
/// `safety` joins, and its model differs from the tracked one in one line.
#[test]
fn the_mutant_replaces_one_line_of_the_model_and_is_judged_by_a_conjunct_of_safety() {
    let model = model();
    let safety = model
        .lines()
        .find_map(|line| line.strip_prefix("  val safety = "));
    let conjuncts: Vec<&str> = safety.unwrap().split(" and ").collect();
    assert_eq!(
        conjuncts,
        ["oneTerminal", "noWaiterAfterStop", "deadlineEnabled"]
    );
    let cases = listed();
    let mutant = case_named(&cases, "shell-mutant-stop-skips-the-waiters");
    let mutated = forms::mutate(mutant, model.clone()).unwrap();
    assert_eq!(model.lines().count(), mutated.lines().count());
    let changed = model.lines().zip(mutated.lines());
    assert_eq!(changed.filter(|(was, is)| was != is).count(), 1);
    let texts = (FAMILY.inputs)(mutant, &source()).unwrap();
    assert_eq!(texts[0], ("shell.qnt".to_owned(), mutated));
    assert!(
        texts[1].1.contains("import shell(BOUND = 4).*"),
        "{}",
        texts[1].1
    );
    let invariant = mutant.fields().invariant.as_deref().unwrap();
    assert!(conjuncts.contains(&invariant), "{invariant}");
}

/// The model checker counts the initial state, so the longest schedule of 23 steps has depth 24. A search
/// of depth 25 holds a schedule of 24 steps, the most that `BOUND` admits.
#[test]
fn the_judge_refuses_a_safety_search_that_reaches_the_bound_or_ends_short_of_the_longest_schedule()
{
    let cases = listed();
    let safety = case_named(&cases, "shell-safety");
    assert!(judged(safety, &searched(24), 0).is_ok());
    for depth in [23, 25] {
        assert_eq!(
            sentence(judged(safety, &searched(depth), 0)),
            format!("shell-safety: the search reached depth {depth}, not 24")
        );
    }
    assert_eq!(BOUND, "24");
}

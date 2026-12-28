use super::super::extent::tests::source;
use super::super::{DISPATCH, Expected};
use super::*;

fn model() -> String {
    crate::quint_check::sweep_tests::source_text(&source(), "freed.qnt")
}

fn listed() -> Vec<Case> {
    let any = forms::safety(FAMILY_NAME).unwrap();
    DISPATCH.family_cases(&any, None).unwrap()
}

fn constants(case: &Case) -> Vec<(String, String)> {
    DISPATCH.constants(case).unwrap().entries().to_vec()
}

#[test]
fn the_witness_table_is_the_models_declarations_in_file_order() {
    assert_eq!(forms::witnesses(&model()).collect::<Vec<_>>(), WITNESSES);
}

#[test]
fn the_family_lists_59_cases_and_sixteen_of_them_run_at_a_share_of_two() {
    let cases = listed();
    assert_eq!(
        cases.len(),
        3 + 25 + 22 + 9,
        "one typecheck, two searches, 25 witnesses, eleven runs with their reached twins, nine mutants"
    );
    let at = |share: &str| -> Vec<(String, String)> {
        [("BOUND", "14"), ("SLOTS", "2"), ("SHARE", share)]
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .to_vec()
    };
    let named = |name: &str| {
        let case = cases.iter().find(|case| case.fields().name == name);
        case.unwrap_or_else(|| panic!("no case {name}"))
    };
    assert_eq!(constants(named("freed-safety")), at("1"));
    assert_eq!(constants(named("freed-safety-share-2")), at("2"));
    assert_eq!(
        constants(named("freed-reach-witnessRefusedCalm")),
        at("1"),
        "a share of two refuses no GET"
    );
    let mut even: Vec<&str> = cases
        .iter()
        .map(Case::fields)
        .filter(|f| f.settings.entries().iter().any(|(name, _)| name == "SHARE"))
        .map(|f| f.name.as_str())
        .collect();
    even.sort_unstable();
    assert_eq!(
        even,
        [
            "freed-mutant-an-ack-ahead-for-every-receipt",
            "freed-mutant-data-taken-by-wire-slot-alone",
            "freed-mutant-lowest-free-slot-first",
            "freed-mutant-no-lone-ack-behind-the-gap-wait",
            "freed-mutant-the-record-ended-by-a-doubled-get",
            "freed-run-earliest-receipt",
            "freed-run-earliest-receipt-reached",
            "freed-run-later-get",
            "freed-run-later-get-reached",
            "freed-run-lone-ack",
            "freed-run-lone-ack-reached",
            "freed-run-other-data",
            "freed-run-other-data-reached",
            "freed-run-receipt-alone",
            "freed-run-receipt-alone-reached",
            "freed-safety-share-2",
        ]
    );
    let mutant = named("freed-mutant-no-ack-ahead-for-a-held-slot").fields();
    assert_eq!(
        (mutant.expected, mutant.invariant.as_deref()),
        (Expected::Violation, Some("NoRefusalAtShare"))
    );
}

#[test]
fn each_mutant_replaces_its_places_of_the_model_and_the_mutants_name_every_conjunct_of_safety() {
    let model = model();
    let safety = model
        .lines()
        .find(|line| line.starts_with("  val safety = "));
    let mut conjuncts: Vec<String> = safety.unwrap()["  val safety = ".len()..]
        .split(" and ")
        .map(str::to_owned)
        .collect();
    conjuncts.sort_unstable();
    assert_eq!(conjuncts.len(), 5);
    let mut judged = Vec::new();
    for case in listed()
        .iter()
        .filter(|case| !case.fields().mutations.is_empty())
    {
        let fields = case.fields();
        let mutated = forms::mutate(case, model.clone()).unwrap();
        for (old, new) in &fields.mutations {
            assert_eq!(model.matches(old.as_str()).count(), 1, "{}", fields.name);
            assert!(!mutated.contains(old.as_str()), "{}", fields.name);
            assert!(mutated.contains(new.as_str()), "{}", fields.name);
        }
        let texts = (FAMILY.inputs)(case, &source()).unwrap();
        assert_eq!(
            texts[0],
            ("freed.qnt".to_owned(), mutated),
            "{}",
            fields.name
        );
        let share = forms::setting(case, "SHARE", "1");
        let bound = format!(
            "import freed(BOUND = {}, SLOTS = 2, SHARE = {share}).*",
            fields.recipe.len()
        );
        assert!(
            texts[1].1.contains(&bound),
            "{}: {}",
            fields.name,
            texts[1].1
        );
        judged.push(fields.invariant.clone().unwrap());
    }
    assert_eq!(judged.len(), 9);
    judged.sort_unstable();
    judged.dedup();
    assert_eq!(judged, conjuncts);
}

#[test]
fn the_mutant_of_the_poll_s_choice_replaces_the_admission_s_rule_and_the_poll_s() {
    let cases = listed();
    let name = "freed-mutant-the-ack-ahead-chosen-at-the-poll";
    let case = cases.iter().find(|case| case.fields().name == name);
    let mutated = forms::mutate(case.unwrap(), model()).unwrap();
    assert_eq!(mutated.matches("else if (false) k").count(), 1);
    assert_eq!(
        mutated
            .matches(r#"or (k.req != "free" and WIRES.exists(w => st.slots.get(w).req == "due"))"#)
            .count(),
        1
    );
    assert_eq!(
        case.unwrap().fields().recipe,
        [
            "ask",
            "poll",
            r#"arrive("lands")"#,
            r#"take("lands", true)"#,
            "ask",
            "retire(1)",
            "poll",
            r#"arrive("lands")"#
        ]
    );
}

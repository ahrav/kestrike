use std::collections::BTreeSet;

use super::super::extent::tests::source;
use super::*;

fn model() -> String {
    crate::quint_check::sweep_tests::source_text(&source(), "displaced.qnt")
}

fn conjuncts(model: &str, rule: &str) -> Vec<String> {
    let opening = format!("  val {rule} = ");
    let from = model.find(&opening).expect("the model declares the rule") + opening.len();
    let text = &model[from..];
    let end = text.find("\n  val ").into_iter().chain(text.find("\n\n"));
    let text = &text[..end.min().expect("a definition or a blank line follows")];
    let words = text
        .split(" and ")
        .flat_map(|part| part.split("\n    and "));
    words.map(|word| word.trim().to_owned()).collect()
}

#[test]
fn each_rule_of_the_model_s_safety_has_a_case_that_breaks_it() {
    let model = model();
    assert_eq!(conjuncts(&model, "safety"), ["writesEnd", "checksHold"]);
    let ended: BTreeSet<String> = conjuncts(&model, "writesEnd").into_iter().collect();
    let checked: BTreeSet<String> = conjuncts(&model, "checksHold").into_iter().collect();
    for held in [NO_END_FOREIGN, NO_DISABLE] {
        let rows = BROKEN.iter().filter(|row| row.2 == held);
        let broken: BTreeSet<String> = rows.map(|row| row.1.to_owned()).collect();
        assert_eq!(broken, ended, "{held:?}");
    }
    let broken: BTreeSet<String> = MUTANTS.iter().map(|row| row.1.to_owned()).collect();
    assert_eq!(&broken - &ended, checked);
}

#[test]
fn each_mutant_changes_one_place_and_each_other_case_runs_the_model_as_it_stands() {
    let model = model();
    let any = forms::safety(FAMILY_NAME).unwrap();
    let cases = crate::quint_check::DISPATCH
        .family_cases(&any, None)
        .unwrap();
    for case in &cases {
        let name = &case.fields().name;
        let texts = (FAMILY.inputs)(case, &source()).unwrap();
        let mutant = name.starts_with("displaced-mutant-");
        assert_eq!(texts[0].1 != model, mutant, "{name}");
    }
}

#[test]
fn a_case_binds_each_switch_and_bound_that_its_row_states() {
    let any = forms::safety(FAMILY_NAME).unwrap();
    let cases = crate::quint_check::DISPATCH
        .family_cases(&any, None)
        .unwrap();
    let import = |name: &str| {
        let case = cases.iter().find(|case| case.fields().name == name);
        let texts = (FAMILY.inputs)(case.expect(name), &source()).unwrap();
        let line = texts[1].1.lines().find(|line| line.contains("import "));
        line.expect("the case imports the model").trim().to_owned()
    };
    for (name, bound) in [
        (
            "displaced-safety",
            "END_SELF = false, END_FOREIGN = true, DETACH = true, DISABLE = true, STAYS_LANDED = true, \
             TENURES = 2, BLOCKS = 3, ENTRIES = 2, STAGES = 1, COUNTED = false",
        ),
        (
            "displaced-checks-hold-alone-three-tenures",
            "END_SELF = false, END_FOREIGN = false, DETACH = false, DISABLE = false, \
             STAYS_LANDED = false, TENURES = 3, BLOCKS = 2, ENTRIES = 1, STAGES = 1, COUNTED = false",
        ),
        (
            "displaced-no-disable-slot",
            "END_SELF = false, END_FOREIGN = true, DETACH = true, DISABLE = false, STAYS_LANDED = true, \
             TENURES = 4, BLOCKS = 9, ENTRIES = 5, STAGES = 4, COUNTED = true",
        ),
    ] {
        let wanted = format!("import displaced({bound}).* from \"./displaced\"");
        assert_eq!(import(name), wanted, "{name}");
    }
}

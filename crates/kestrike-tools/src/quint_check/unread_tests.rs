use std::collections::BTreeSet;

use super::super::DISPATCH;
use super::super::extent::tests::source;
use super::*;

fn model() -> String {
    crate::quint_check::sweep_tests::source_text(&source(), "unread.qnt")
}

#[test]
fn each_conjunct_of_safety_is_the_property_some_control_breaks_and_each_control_breaks_one() {
    let model = model();
    let opening = "  val safety = ";
    let from = model.find(opening).unwrap() + opening.len();
    let text = &model[from..from + model[from..].find("\n\n").unwrap()];
    let rules: BTreeSet<&str> = text
        .split(" and ")
        .flat_map(|part| part.split("\n    and "))
        .map(str::trim)
        .collect();
    let broken: BTreeSet<&str> = CONTROLS.iter().map(|row| row.1).collect();
    assert_eq!(broken, rules);
    assert_eq!(rules.len(), 5);
}

#[test]
fn each_control_changes_one_line_of_the_model_and_a_case_counts_its_steps_only_under_a_recipe() {
    let model = model();
    let any = forms::safety(FAMILY_NAME).unwrap();
    let cases = DISPATCH.family_cases(&any, None).unwrap();
    assert_eq!(
        cases.len(),
        1 + SEARCHES.len() + RUNS.len() + FALLS.len() + CONTROLS.len()
    );
    for case in cases {
        let fields = case.fields();
        if fields.name == "unread-typecheck" {
            continue;
        }
        let texts = (FAMILY.inputs)(&case, &source()).unwrap();
        let lines = model.lines().zip(texts[0].1.lines());
        let changed = lines.filter(|(was, is)| was != is).count();
        assert_eq!(changed, fields.mutations.len(), "{}", fields.name);
        let control = fields.name.starts_with("unread-control-");
        let other = [
            "unread-read-back-carries-the-cut-with-no-identity",
            "unread-with-the-last-unit-alone-written-again-a-lost-pass-costs-its-rows",
        ];
        let changes = control || other.contains(&fields.name.as_str());
        assert_eq!(changed, usize::from(changes), "{}", fields.name);
        assert_eq!(model.lines().count(), texts[0].1.lines().count());
        let bound = format!("import unread(BOUND = {}, ", fields.recipe.len());
        assert!(texts[1].1.contains(&bound), "{}", fields.name);
        let directed = !fields.recipe.is_empty();
        assert_eq!(fields.expected == Expected::Violation, directed);
    }
}

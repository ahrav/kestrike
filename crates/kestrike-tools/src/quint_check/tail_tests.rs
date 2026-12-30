use std::collections::BTreeSet;

use super::super::DISPATCH;
use super::super::extent::tests::source;
use super::*;

fn model() -> String {
    crate::quint_check::sweep_tests::source_text(&source(), "tail.qnt")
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
}

#[test]
fn each_control_and_the_search_of_the_names_alone_change_the_model_and_a_case_counts_its_steps_only_under_a_recipe()
 {
    let model = model();
    let any = forms::safety(FAMILY_NAME).unwrap();
    for case in DISPATCH.family_cases(&any, None).unwrap() {
        let fields = case.fields();
        if fields.name == "tail-typecheck" {
            continue;
        }
        let texts = (FAMILY.inputs)(&case, &source()).unwrap();
        let changed = fields.name.starts_with("tail-control-") || fields.name == "tail-names-alone";
        assert_eq!(texts[0].1 != model, changed, "{}", fields.name);
        let bound = format!("import tail(BOUND = {}, ", fields.recipe.len());
        assert!(texts[1].1.contains(&bound), "{}", fields.name);
    }
}

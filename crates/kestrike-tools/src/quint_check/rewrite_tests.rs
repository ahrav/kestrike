use std::collections::BTreeSet;

use super::super::DISPATCH;
use super::super::extent::tests::source;
use super::*;

fn model() -> String {
    crate::quint_check::sweep_tests::source_text(&source(), "rewrite.qnt")
}

fn conjuncts(model: &str, rule: &str) -> BTreeSet<String> {
    let opening = format!("  val {rule} = ");
    let from = model.find(&opening).expect("the model declares the rule") + opening.len();
    let text = &model[from..];
    let ends = ["\n  val ", "\n}"]
        .into_iter()
        .filter_map(|end| text.find(end));
    let text = &text[..ends
        .min()
        .expect("a definition or the module's end follows")];
    text.split(" and ")
        .flat_map(|part| part.split("\n    and "))
        .map(|word| word.trim().to_owned())
        .collect()
}

#[test]
fn each_rule_of_safety_is_broken_by_a_control_and_each_control_breaks_one() {
    let model = model();
    let mut rules = conjuncts(&model, "anyDrive");
    assert_eq!(
        conjuncts(&model, "safety"),
        [WHOLE, "anyDrive"].map(String::from).into()
    );
    rules.insert(WHOLE.into());
    let broken: BTreeSet<String> = CONTROLS.iter().map(|row| row.1.to_owned()).collect();
    assert_eq!(broken, rules);
}

#[test]
fn a_control_alone_changes_the_model_or_one_of_its_premises() {
    let model = model();
    let any = forms::safety(FAMILY_NAME).unwrap();
    for case in DISPATCH.family_cases(&any, None).unwrap() {
        let name = &case.fields().name;
        if name == "rewrite-typecheck" {
            continue;
        }
        let texts = (FAMILY.inputs)(&case, &source()).unwrap();
        let ruled = texts[0].1 == model
            && texts[1].1.contains(r#", CLOSES = "decision", DRIVE = ""#)
            && texts[1].1.contains(", DISABLE = true)");
        let premise = name.starts_with("rewrite-control-drive-");
        let control = name.starts_with("rewrite-control-");
        assert_eq!(!ruled, control && !premise, "{name}");
    }
}

#[test]
fn a_case_counts_its_steps_only_under_a_recipe() {
    let any = forms::safety(FAMILY_NAME).unwrap();
    for case in DISPATCH.family_cases(&any, None).unwrap() {
        let fields = case.fields();
        if fields.name == "rewrite-typecheck" {
            continue;
        }
        let texts = (FAMILY.inputs)(&case, &source()).unwrap();
        let bound = format!("import rewrite(BOUND = {}, ", fields.recipe.len());
        assert!(texts[1].1.contains(&bound), "{}", fields.name);
    }
}

use std::collections::BTreeSet;

use super::super::DISPATCH;
use super::super::extent::tests::source;
use super::*;

fn model() -> String {
    crate::quint_check::sweep_tests::source_text(&source(), "following.qnt")
}

fn listed() -> Vec<Case> {
    let any = forms::safety(FAMILY_NAME).unwrap();
    DISPATCH.family_cases(&any, None).unwrap()
}

#[test]
fn each_rule_of_safety_is_broken_by_a_control_and_each_control_breaks_one() {
    let model = model();
    let opening = "  val safety = ";
    let from = model.find(opening).expect("the model declares safety") + opening.len();
    let text = &model[from..];
    let text = &text[..text.find("\n\n").expect("a blank line follows safety")];
    let words: Vec<&str> = text.split_whitespace().collect();
    let rules: BTreeSet<String> = words.join(" ").split(" and ").map(String::from).collect();
    let broken: BTreeSet<String> = CONTROLS.iter().map(|row| row.1.to_owned()).collect();
    assert_eq!(rules.len(), 7);
    assert_eq!(broken, rules);
}

#[test]
fn the_recipes_take_each_action_of_the_model_s_step() {
    let model = model();
    let steps = &model[model
        .find("  action hostStep = {")
        .expect("the step's head")..];
    let steps = &steps[..steps.find("  action calmStep").expect("the step's end")];
    let declared: BTreeSet<&str> = model
        .lines()
        .filter_map(|line| line.strip_prefix("  action "))
        .filter_map(|line| line.split(['(', ':']).next())
        .filter(|name| {
            steps.contains(&format!("{name}(")) || *name == "transfer" || *name == "flip"
        })
        .collect();
    assert_eq!(declared.len(), 21, "{declared:?}");
    let cases = listed();
    let taken: BTreeSet<&str> = cases
        .iter()
        .flat_map(|case| &case.fields().recipe)
        .map(|action| action.split('(').next().unwrap())
        .collect();
    assert_eq!(taken, declared);
}

#[test]
fn a_control_alone_changes_the_model_or_brings_a_marked_host_back() {
    let model = model();
    for case in listed() {
        let name = &case.fields().name;
        if name == "following-typecheck" {
            continue;
        }
        let texts = (FAMILY.inputs)(&case, &source()).unwrap();
        let late = texts[1].1.contains(", RELISTS = true)");
        assert_eq!(late, name.contains("-late-attach-"), "{name}");
        let control = name.starts_with("following-control-");
        assert_eq!(texts[0].1 != model, control && !late, "{name}");
        let bound = format!("import following(BOUND = {}, ", case.fields().recipe.len());
        assert!(texts[1].1.contains(&bound), "{name}");
    }
}

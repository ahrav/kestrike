use std::collections::BTreeSet;

use super::super::DISPATCH;
use super::super::extent::tests::source;
use super::*;

fn model() -> String {
    crate::quint_check::sweep_tests::source_text(&source(), "writer.qnt")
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
    assert_eq!(rules.len(), 10);
    assert_eq!(broken, rules);
}

#[test]
fn the_runs_take_each_action_of_the_model_s_step() {
    let model = model();
    let from = model
        .find("  action threadStep = {")
        .expect("the step's head");
    let (actions, steps) = model.split_at(from);
    let steps = &steps[..steps.find("  temporal ").expect("the step's end")];
    let steps: BTreeSet<&str> = steps
        .split(|letter: char| !letter.is_alphanumeric())
        .collect();
    let declared: BTreeSet<&str> = actions
        .lines()
        .filter_map(|line| line.strip_prefix("  action "))
        .filter_map(|line| line.split(['(', ':', ' ']).next())
        .filter(|name| steps.contains(name))
        .collect();
    assert_eq!(declared.len(), 32, "{declared:?}");
    let runs = listed();
    let taken: BTreeSet<&str> = runs
        .iter()
        .filter(|case| case.fields().name.starts_with("writer-reach-"))
        .flat_map(|case| &case.fields().recipe)
        .map(|action| action.split('(').next().unwrap())
        .collect();
    assert_eq!(taken, declared);
}

#[test]
fn a_control_alone_changes_the_model() {
    let model = model();
    for case in listed() {
        let name = &case.fields().name;
        if name == "writer-typecheck" {
            continue;
        }
        let texts = (FAMILY.inputs)(&case, &source()).unwrap();
        assert_eq!(
            texts[0].1 != model,
            name.starts_with("writer-control-"),
            "{name}"
        );
        let bound = format!("import writer(BOUND = {}, ", case.fields().recipe.len());
        assert!(texts[1].1.contains(&bound), "{name}");
    }
}

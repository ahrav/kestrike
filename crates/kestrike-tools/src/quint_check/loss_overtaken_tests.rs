use std::path::PathBuf;

use super::super::super::DISPATCH;
use super::*;

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn frame(case: &Case) -> String {
    let inputs = DISPATCH.inputs(case, &source()).unwrap();
    let [(model, _), (name, frame)] = &inputs[..] else {
        panic!("{} inputs", inputs.len());
    };
    assert_eq!([model.as_str(), name.as_str()], [MODEL, "case.qnt"]);
    frame.clone()
}

#[test]
fn the_guard_is_the_instance_s_choice_and_each_control_takes_one_rule_away() {
    let cases = cases().unwrap();
    let imported = |guard, rule, named| {
        format!(
            "  import overtaken(GUARD = {guard}, RULE = {rule}, NAMED = {named}).* from \"./overtaken\"\n"
        )
    };
    for (name, instance, holds, edits) in [
        ("safety-named", imported(true, true, true), true, 0),
        ("safety-designated", imported(true, true, false), true, 0),
        (
            "safety-designated-unguarded",
            imported(false, true, false),
            true,
            0,
        ),
        (
            "mutant-seal-over-a-standby",
            imported(false, true, true),
            false,
            0,
        ),
        (
            "mutant-name-over-an-unfenced-page",
            imported(true, false, false),
            false,
            0,
        ),
        (
            "mutant-seal-ignores-version",
            imported(true, true, false),
            false,
            1,
        ),
    ] {
        let named = format!("{PREFIX}{name}");
        let case = cases
            .iter()
            .find(|case| case.fields().name == named)
            .unwrap();
        let f = case.fields();
        assert_eq!(f.invariant.as_deref(), Some("OwnerAboveSeal"), "{name}");
        assert_eq!(f.expected != Expected::Violation, holds, "{name}");
        assert_eq!(f.mutations.len(), edits, "{name}");
        assert_eq!(
            frame(case),
            format!("module lossCase {{\n{instance}}}\n"),
            "{name}"
        );
    }
}

#[test]
fn each_witness_of_the_model_has_a_search_and_the_family_lists_the_cases_last() {
    let model = std::fs::read_to_string(source().join(MODEL)).unwrap();
    let mut defined: Vec<&str> = forms::witnesses(&model).collect();
    let mut declared: Vec<&str> = WITNESSES.iter().map(|&(witness, _)| witness).collect();
    defined.sort_unstable();
    declared.sort_unstable();
    assert_eq!(declared, defined);
    let family = (super::super::LOSS.module.cases)(None).unwrap();
    assert!(family.ends_with(&cases().unwrap()));
}

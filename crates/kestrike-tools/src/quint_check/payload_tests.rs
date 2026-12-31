use std::collections::BTreeSet;

use super::super::DISPATCH;
use super::super::extent::tests::source;
use super::*;

fn model() -> String {
    crate::quint_check::sweep_tests::source_text(&source(), "payload.qnt")
}

fn listed() -> Vec<Case> {
    let any = forms::safety(FAMILY_NAME).unwrap();
    DISPATCH.family_cases(&any, None).unwrap()
}

fn instance(case: &Case) -> String {
    let mut texts = (FAMILY.inputs)(case, &source()).unwrap();
    texts.pop().unwrap().1
}

#[test]
fn the_witness_table_is_the_models_declarations_in_file_order() {
    assert_eq!(
        forms::witnesses(&model()).collect::<Vec<_>>(),
        WITNESSES.map(|(witness, _)| witness)
    );
}

#[test]
fn a_case_without_a_recipe_binds_no_bound_and_one_with_a_recipe_binds_its_length() {
    let cases = listed();
    for case in cases
        .iter()
        .filter(|case| case.fields().name != "payload-typecheck")
    {
        let fields = case.fields();
        let bound = format!("payload(BOUND = {}, ", fields.recipe.len());
        let text = instance(case);
        assert!(text.contains(&bound), "{}: {text}", fields.name);
    }
    let named = |name: &str| {
        let case = cases.iter().find(|case| case.fields().name == name);
        instance(case.unwrap_or_else(|| panic!("no case {name}")))
    };
    let whole = "LAYOUT = \"whole\", NAMED = \"row\", KEYED = false";
    let block = "LAYOUT = \"whole\", NAMED = \"block\", KEYED = false";
    let partial = "LAYOUT = \"partial\", NAMED = \"row\", KEYED = false";
    for (name, bindings, layout) in [
        (
            "payload-small-safety",
            "TENURES = 2, FILLS = 1, BESIDE = false",
            partial,
        ),
        (
            "payload-safety",
            "TENURES = 3, FILLS = 2, BESIDE = false",
            whole,
        ),
        (
            "payload-beside-safety",
            "TENURES = 2, FILLS = 2, BESIDE = true",
            whole,
        ),
        (
            "payload-inherited-beside-safety",
            "TENURES = 3, FILLS = 1, BESIDE = true",
            whole,
        ),
        (
            "payload-misread-block-safety",
            "TENURES = 3, FILLS = 1, BESIDE = false",
            block,
        ),
        (
            "payload-keyed-read-alone",
            "TENURES = 3, FILLS = 1, BESIDE = false",
            "LAYOUT = \"whole\", NAMED = \"block\", KEYED = true",
        ),
        (
            "payload-replace-safety",
            "TENURES = 2, FILLS = 2, BESIDE = false",
            "LAYOUT = \"replace\", NAMED = \"row\", KEYED = false",
        ),
        (
            "payload-reach-witnessPassOutlivesUpload",
            "TENURES = 2, FILLS = 2, BESIDE = false",
            whole,
        ),
        (
            "payload-run-beside-first-page-landed-at-a-crash-reached",
            "TENURES = 2, FILLS = 1, BESIDE = true",
            partial,
        ),
        (
            "payload-control-fill-ahead-of-the-closed-end",
            "TENURES = 3, FILLS = 1, BESIDE = false",
            block,
        ),
    ] {
        let bindings = format!("{bindings}, {layout}");
        assert!(named(name).contains(&bindings), "{name}");
    }
}

#[test]
fn the_search_of_every_reuse_alone_declares_a_deadline_of_its_own() {
    let own: Vec<(String, Option<Integer>)> = (listed().iter())
        .map(|case| (case.fields().name.clone(), case.fields().deadline.clone()))
        .filter(|(_, deadline)| deadline.is_some())
        .collect();
    assert_eq!(own, [("payload-safety".into(), Some(5400_u64.into()))]);
}

#[test]
fn each_conjunct_of_safety_is_the_property_some_control_breaks_and_each_control_breaks_one() {
    let model = model();
    let from = model.find("  val safety = ").unwrap() + "  val safety = ".len();
    let text = &model[from..from + model[from..].find("\n\n").unwrap()];
    let conjuncts: BTreeSet<&str> = text
        .split(" and ")
        .flat_map(|part| part.split("\n    and "))
        .map(str::trim)
        .collect();
    let mut broken = BTreeSet::new();
    for (name, invariant, _, _, mutations) in CONTROLS {
        assert!(conjuncts.contains(invariant), "{name}: {invariant}");
        broken.insert(invariant);
        let changed = forms::mutated(name, model.clone(), &owned(mutations)).unwrap();
        assert_eq!(changed == model, mutations.is_empty(), "{name}");
    }
    assert_eq!(broken, conjuncts);
}

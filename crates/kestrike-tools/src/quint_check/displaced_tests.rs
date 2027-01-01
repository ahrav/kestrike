use std::collections::BTreeSet;

use super::super::extent::tests::source;
use super::super::keyops::tests::bound;
use super::*;

fn model() -> String {
    crate::quint_check::sweep_tests::source_text(&source(), "displaced.qnt")
}

fn conjuncts(model: &str, rule: &str) -> Vec<String> {
    let opening = format!("  val {rule} = ");
    let from = model.find(&opening).expect("the model declares the rule") + opening.len();
    let text = &model[from..];
    let ends = ["\n  val ", "\n\n", "\n}"].into_iter();
    let end = ends.filter_map(|end| text.find(end)).min();
    let text = &text[..end.expect("a definition, a blank line or the module's end follows")];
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
    let on_a_road: BTreeSet<String> = FALLEN.iter().map(|row| row.1.to_owned()).collect();
    assert_eq!(on_a_road, ended);
    let whole = WRITES_END.iter().map(|&rule| rule.to_owned()).collect();
    assert_eq!(ended, whole);
    assert!(OPEN_ROADS.iter().any(|road| road.3 == WRITES_END));
    let later = BROKEN.iter().filter(|row| row.2 == LANDS_LATER);
    let later: BTreeSet<String> = later.map(|row| row.1.to_owned()).collect();
    assert_eq!(later, ended);
    let broken: BTreeSet<String> = MUTANTS.iter().map(|row| row.1.to_owned()).collect();
    assert_eq!(&broken - &ended, checked);
    for &(name, rule, root, ..) in MUTANTS {
        let search = SEARCHES.iter().find(|search| search.0 == root);
        let &(_, asked, _) = search.expect("a mutant names a search");
        let asks = asked == "safety" || conjuncts(&model, asked).iter().any(|part| part == rule);
        assert!(
            asks,
            "{name}: the search {root} asks {asked} and not {rule}"
        );
    }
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
    let deadline = |name: &str| {
        let case = cases.iter().find(|case| case.fields().name == name);
        case.expect(name).fields().deadline.clone()
    };
    assert_eq!(deadline("displaced-cleared-no-end"), Some(5400_u64.into()));
    assert_eq!(deadline("displaced-attempts-no-end"), None);
    let roads = r#"ROADS = Set("restart", "takeover", "attached")"#;
    for (name, ends, bounds) in [
        (
            "displaced-slot-across",
            "END_FOREIGN = true, DETACH = true, DISABLE = true, STAYS_LANDED = true",
            "TENURES = 3, BLOCKS = 1, FILLS = 1, STAGES = 3, INVALIDATES = 0, BAD_ENDS = 0, HIDDEN = 0, QUEUE = 1, \
             RETRIES = 0, SPLIT = false, HOLDS_GRANTED = true, EARLY_CUTS = false, COUNTED = false",
        ),
        (
            "displaced-payload-no-end",
            "END_FOREIGN = false, DETACH = false, DISABLE = false, STAYS_LANDED = false",
            "TENURES = 2, BLOCKS = 2, FILLS = 2, STAGES = 1, INVALIDATES = 0, BAD_ENDS = 1, HIDDEN = 1, QUEUE = 1, \
             RETRIES = 0, SPLIT = true, HOLDS_GRANTED = false, EARLY_CUTS = false, COUNTED = false",
        ),
        (
            "displaced-mutant-room-behind-the-bad-end-of-another-block",
            "END_FOREIGN = true, DETACH = true, DISABLE = true, STAYS_LANDED = true",
            "TENURES = 2, BLOCKS = 4, FILLS = 2, STAGES = 3, INVALIDATES = 0, BAD_ENDS = 1, HIDDEN = 0, QUEUE = 2, \
             RETRIES = 1, SPLIT = false, HOLDS_GRANTED = true, EARLY_CUTS = false, COUNTED = true",
        ),
        (
            "displaced-reach-bound-and-roll",
            "END_FOREIGN = true, DETACH = true, DISABLE = true, STAYS_LANDED = true",
            "TENURES = 2, BLOCKS = 4, FILLS = 2, STAGES = 3, INVALIDATES = 0, BAD_ENDS = 1, HIDDEN = 0, QUEUE = 2, \
             RETRIES = 1, SPLIT = false, HOLDS_GRANTED = true, EARLY_CUTS = false, COUNTED = true",
        ),
        (
            "displaced-attached-ends-nothing-slot",
            "END_FOREIGN = false, DETACH = true, DISABLE = true, STAYS_LANDED = true",
            "TENURES = 9, BLOCKS = 9, FILLS = 9, STAGES = 9, INVALIDATES = 9, BAD_ENDS = 9, HIDDEN = 9, QUEUE = 2, \
             RETRIES = 2, SPLIT = false, HOLDS_GRANTED = true, EARLY_CUTS = true, COUNTED = true",
        ),
    ] {
        let bound = format!("END_SELF = false, {ends}, {roads}, {bounds}");
        let wanted = format!("import displaced({bound}).* from \"./displaced\"");
        assert_eq!(import(name), wanted, "{name}");
    }
}

#[test]
fn the_replay_binds_its_committed_traces_to_runs_of_the_family() {
    let cases = cases(None).unwrap();
    let replay = cases.last().unwrap();
    assert_eq!(replay.fields().name, "displaced-replay");
    bound(
        replay,
        ("bound-and-roll", FAMILY_NAME, "displaced.qnt"),
        &["displaced.qnt", "case.qnt"],
    );
    let declared = declaration().unwrap();
    assert_eq!(declared.traces().len(), REPLAYED.len());
    for trace in declared.traces() {
        let name = format!("displaced-reach-{}", trace.name());
        let run = cases.iter().find(|case| case.fields().name == name);
        let run = run.unwrap_or_else(|| panic!("no case is named {name}"));
        let recipe = run.fields().recipe.iter();
        let recipe = recipe.map(|action| Value::String(action.as_str().into()));
        let constants = forms::bindings(CONSTANTS, run);
        let metadata = trace.metadata();
        assert_eq!(
            metadata.get("recipe"),
            Some(&Value::Array(recipe.collect()))
        );
        assert_eq!(
            metadata.get("constants"),
            Some(&Value::String(constants.as_str().into()))
        );
    }
}

//! The test compares `verification/quint/expected.json` with the library cases for every registered
//! family. For each registered family, the pin and the library must have identical sets of case names and
//! outcomes.

use std::collections::BTreeSet;
use std::path::Path;

use super::dispatch::{FAMILIES, SCRIPT_FAMILIES};
use super::dispatch_tests::recorded_names;
use super::session_tests::source;
use super::{Case, Command, Loaded};
use crate::json::{self, Value};

fn outcome(case: &Case) -> String {
    let expected = case.expected.as_str();
    match case.command {
        Command::Tlc => {
            let property = case.invariant().or(case.temporal()).unwrap_or("");
            format!("{expected} {property}")
        }
        _ => expected.to_owned(),
    }
}

fn pin() -> Vec<(String, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/quint/expected.json");
    let text = std::fs::read_to_string(path).expect("the pin reads");
    let Ok(Value::Object(pin)) = json::parse_unique(&text) else {
        panic!("the pin is a JSON object");
    };
    let Some(Value::Object(cases)) = pin.get("cases") else {
        panic!("the pin holds its cases");
    };
    cases
        .iter()
        .map(|(name, entry)| {
            let Value::Object(entry) = entry else {
                panic!("{name:?} has no entry");
            };
            let Some(Value::String(outcome)) = entry.get("outcome") else {
                panic!("{name:?} has no outcome");
            };
            let text = |value: &crate::text::Text| value.to_str().expect("UTF-8").to_owned();
            (text(name), text(outcome))
        })
        .collect()
}

/// `family_of` first looks up `name` in `names`, then checks `cases` for an exact name match. If both
/// lookups miss, `family_of` returns the longest member of `SCRIPT_FAMILIES` for which `name` starts with
/// `{family}-`, or `None` if none matches.
fn family_of(name: &str, names: &[(String, String)], cases: &[Case]) -> Option<String> {
    if let Some((_, family)) = names.iter().find(|(known, _)| known == name) {
        return Some(family.clone());
    }
    if let Some(case) = cases.iter().find(|case| case.name == name) {
        return Some(case.family.to_owned());
    }
    SCRIPT_FAMILIES
        .iter()
        .filter(|family| name.starts_with(&format!("{family}-")))
        .max_by_key(|family| family.len())
        .map(|family| (*family).to_owned())
}

fn differences(
    pin: &[(String, String)],
    names: &[(String, String)],
    cases: &[Case],
) -> (Vec<String>, Vec<String>) {
    let registered = |family: &str| FAMILIES.iter().any(|line| line.name == family);
    let mut unheld = Vec::new();
    let mut pinned = BTreeSet::new();
    for (name, outcome) in pin {
        match family_of(name, names, cases) {
            Some(family) if registered(&family) => {
                pinned.insert((family, name.clone(), outcome.clone()));
            }
            Some(_) => {}
            None => unheld.push(name.clone()),
        }
    }
    let given: BTreeSet<_> = cases
        .iter()
        .map(|case| (case.family.to_owned(), case.name.to_owned(), outcome(case)))
        .collect();
    let differ = pinned
        .symmetric_difference(&given)
        .map(|(family, name, outcome)| format!("{family} {name}: {outcome}"))
        .collect();
    (differ, unheld)
}

#[test]
fn every_registered_familys_names_and_outcomes_equal_the_trees_pin_and_a_changed_pin_differs() {
    let cases = Loaded::load(&source())
        .and_then(|loaded| loaded.cases())
        .expect("the registered families give their cases");
    let names = recorded_names();
    let pin = pin();
    assert_eq!(pin.len(), 2505);
    let (differ, unheld) = differences(&pin, &names, &cases);
    for name in &unheld {
        println!("{name}: the pin names it for no family");
    }
    assert_eq!(differ, Vec::<String>::new());
    let mut changed = pin.clone();
    let at = changed
        .iter()
        .position(|(name, _)| name == "safety")
        .expect("the pin names safety");
    changed[at].1 = "violation safety".to_owned();
    changed.push((
        "reach-witnessAdded".to_owned(),
        "violation unreached".to_owned(),
    ));
    let (differ, unheld) = differences(&changed, &names, &cases);
    assert_eq!(
        differ,
        vec![
            "session safety: ok safety".to_owned(),
            "session safety: violation safety".to_owned(),
        ]
    );
    assert_eq!(unheld, vec!["reach-witnessAdded".to_owned()]);
}

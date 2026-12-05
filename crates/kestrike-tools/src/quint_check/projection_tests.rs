//! These tests hold [`projection_cases`] to the recorded projection rows and to the self-test's synthetic
//! projection of two prefix actions at `BOUND` 3.

use super::projection::{Mutant, Projection};
use super::recorded_tests::{items, pairs, refusal, refusals, row, text, texts};
use super::{Case, projection_cases};
use crate::json::Value;

fn projection(value: &Value) -> Projection {
    let Value::Object(object) = value else {
        panic!("{value:?} is no projection");
    };
    let member = |key: &str| object.get(key).unwrap_or_else(|| panic!("no {key}"));
    let Value::Object(settings) = member("settings") else {
        panic!("the settings are no object");
    };
    let Value::Object(mutants) = member("mutants") else {
        panic!("the mutants are no object");
    };
    Projection {
        prefix: object.get("prefix").map(texts).unwrap_or_default(),
        step: text(member("step")),
        settings: settings
            .iter()
            .map(|(name, value)| (name.to_str().expect("UTF-8").to_owned(), text(value)))
            .collect(),
        witnesses: texts(member("witnesses")),
        mutants: mutants
            .iter()
            .map(|(name, mutant)| match items(mutant) {
                [property, witness, mutations] => Mutant {
                    name: name.to_str().expect("UTF-8").to_owned(),
                    property: text(property),
                    witness: text(witness),
                    mutations: pairs(mutations),
                },
                other => panic!("{other:?} is no mutant"),
            })
            .collect(),
    }
}

fn synthetic() -> Projection {
    Projection {
        prefix: vec!["fill(0)".to_owned(), "capture".to_owned()],
        step: "step".to_owned(),
        settings: vec![("BOUND".to_owned(), "3".to_owned())],
        witnesses: vec!["witnessWarm".to_owned()],
        mutants: Vec::new(),
    }
}

fn mutant(name: &str, witness: &str, mutations: &[(&str, &str)]) -> Mutant {
    Mutant {
        name: name.to_owned(),
        property: "Retained".to_owned(),
        witness: witness.to_owned(),
        mutations: mutations
            .iter()
            .map(|&(old, new)| (old.to_owned(), new.to_owned()))
            .collect(),
    }
}

/// The library refuses a `BOUND` that `int()` refuses in its own words, where the runner ends with the
/// error `int()` raises.
#[test]
fn each_projection_row_gives_the_recorded_cases_or_sentence() {
    let rows = refusals("projection");
    assert_eq!(rows.len(), 17);
    for (label, input, outcome) in rows {
        let [family, name, declared] = items(input) else {
            panic!("{input:?} is no projection input");
        };
        let found = projection_cases(&text(family), &text(name), &projection(declared))
            .map(|cases| {
                cases
                    .iter()
                    .map(|case| case.fields().clone())
                    .collect::<Vec<_>>()
            })
            .map_err(|error| error.to_string());
        match (label.as_str(), refusal(outcome)) {
            ("bound-int-refuses", Some(raised)) => {
                assert_eq!(raised, "invalid literal for int() with base 10: '7.0'");
                assert_eq!(
                    found,
                    Err("join-stray: BOUND '7.0' is no integer".to_owned())
                );
            }
            (_, Some(sentence)) => assert_eq!(found, Err(sentence), "{label}"),
            (_, None) => assert_eq!(
                found,
                Ok(items(outcome).iter().map(row).collect()),
                "{label}"
            ),
        }
    }
}

#[test]
fn a_synthetic_projection_pins_its_prefix_scheduler_depth_and_threshold() {
    let cases = projection_cases("join", "stray", &synthetic()).expect("the projection stands");
    let [safety, reach] = cases.as_slice() else {
        panic!("{cases:?} are not two cases");
    };
    let fields = |case: &Case| {
        let fields = case.fields();
        (fields.depth, fields.after)
    };
    assert_eq!(
        (fields(safety), fields(reach)),
        ((Some(4), None), (None, Some(3)))
    );
    for case in [safety, reach] {
        assert_eq!(case.step(), Some("component"));
        assert!(case.extra.contains(
            "  action component = any {\n    all { turn == 0, fill(0) },\n    all { turn == 1, capture },\n    \
             all { turn >= 2, step },\n  }\n"
        ));
    }
}

#[test]
fn a_projection_declaration_out_of_its_bounds_or_with_a_repeated_identity_refuses() {
    assert_eq!(
        projection_cases("join", "stray", &synthetic())
            .map(|cases| cases.len())
            .ok(),
        Some(2)
    );
    let repeated = vec![
        mutant("a", "witnessWarm", &[("x", "y")]),
        mutant("b", "witnessWarm", &[("x", "y")]),
    ];
    for (declared, message) in [
        (
            Projection {
                settings: vec![("BOUND".to_owned(), "2".to_owned())],
                ..synthetic()
            },
            "leaves no step",
        ),
        (
            Projection {
                mutants: vec![mutant("m", "witnessChain", &[])],
                ..synthetic()
            },
            "is not a witness",
        ),
        (
            Projection {
                mutants: repeated,
                ..synthetic()
            },
            "one property under one mutation list",
        ),
    ] {
        let found = projection_cases("join", "stray", &declared).map_err(|error| error.to_string());
        assert!(
            found
                .as_ref()
                .is_err_and(|sentence| sentence.contains(message)),
            "{found:?}"
        );
    }
}

#[test]
fn a_projection_without_bound_or_with_a_mutant_named_twice_refuses_in_the_librarys_words() {
    let found = |declared: &Projection| {
        projection_cases("join", "stray", declared)
            .err()
            .map(|error| error.to_string())
    };
    let unbounded = Projection {
        settings: Vec::new(),
        ..synthetic()
    };
    assert_eq!(
        found(&unbounded).as_deref(),
        Some("join-stray: the settings name no BOUND")
    );
    let twice = Projection {
        mutants: vec![
            mutant("m", "witnessWarm", &[("x", "y")]),
            mutant("m", "witnessWarm", &[("x", "z")]),
        ],
        ..synthetic()
    };
    assert_eq!(
        found(&twice).as_deref(),
        Some("join-stray: the mutant 'm' is named twice")
    );
    let distinct = Projection {
        mutants: vec![
            mutant("m", "witnessWarm", &[("x", "y")]),
            mutant("n", "witnessWarm", &[("x", "z")]),
        ],
        ..synthetic()
    };
    assert_eq!(found(&distinct), None);
}

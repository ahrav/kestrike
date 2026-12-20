//! Declared runs and the first refusal on each invalid declaration.

use std::sync::LazyLock;

use super::*;
use crate::json::{Integer, Object, Value};

static ROWS: LazyLock<Vec<Value>> =
    LazyLock::new(|| recorded_tests::rows(include_str!("case_recorded.json"), "refusals").unwrap());

pub(super) fn object(v: &Value) -> &Object {
    let Value::Object(o) = v else {
        panic!("expected object: {v:?}")
    };
    o
}
pub(super) fn array(v: &Value) -> &[Value] {
    let Value::Array(a) = v else {
        panic!("expected array: {v:?}")
    };
    a
}
pub(super) fn text(v: &Value) -> &str {
    let Value::String(t) = v else {
        panic!("expected text: {v:?}")
    };
    t.to_str().unwrap()
}
pub(super) fn texts(v: &Value) -> Vec<String> {
    array(v).iter().map(|v| text(v).into()).collect()
}
pub(super) fn pairs(v: &Value) -> Vec<(String, String)> {
    array(v)
        .iter()
        .map(|v| {
            let [a, b] = array(v) else {
                panic!("expected pair: {v:?}")
            };
            (text(a).into(), text(b).into())
        })
        .collect()
}
pub(super) fn settings(v: &Value) -> Settings {
    let mut result = Settings::default();
    for (key, v) in object(v).iter() {
        result.insert(key.to_str().unwrap().into(), text(v).into());
    }
    result
}
fn maybe_text(v: &Value) -> Option<String> {
    (v != &Value::Null).then(|| text(v).into())
}
pub(super) fn count(v: &Value) -> Option<Integer> {
    match v {
        Value::Null => None,
        Value::Integer(n) => Some(n.clone()),
        _ => panic!("bad count: {v:?}"),
    }
}
/// The log of a violated invariant whose trace holds `states` states, labelled 1 to `states` in order.
pub(super) fn violation(states: usize) -> String {
    let trace: String = (1..=states)
        .map(|at| format!("State {at}: <label>\nvalue = {at}\n\n"))
        .collect();
    format!(
        "[violation] Found an issue\nError: Invariant q_inv is violated.\nError: The behavior up to this \
         point is:\n{trace}64 states generated, 32 distinct states found, 0 states left on queue.\n"
    )
}
pub(super) fn fields(v: &Value) -> CaseFields {
    let mut f = CaseFields::new("stray");
    for (key, v) in object(v).iter() {
        match key.to_str().unwrap() {
            "name" => f.name = text(v).into(),
            "command" => {
                f.command = match text(v) {
                    "tlc" => Command::Tlc,
                    "typecheck" => Command::Typecheck,
                    "replay" => Command::Replay,
                    "simulate" => Command::Simulate,
                    other => panic!("unknown command: {other}"),
                }
            }
            "expected" => {
                f.expected = match text(v) {
                    "ok" => Expected::Ok,
                    "violation" => Expected::Violation,
                    other => panic!("unknown outcome: {other}"),
                }
            }
            "invariant" => f.invariant = maybe_text(v),
            "temporal" => f.temporal = maybe_text(v),
            "settings" => f.settings = settings(v),
            "extra" => f.extra = text(v).into(),
            "lasso" => {
                let Value::Bool(b) = v else {
                    panic!("bad lasso: {v:?}")
                };
                f.lasso = *b;
            }
            "family" => f.family = text(v).into(),
            "recipe" => f.recipe = texts(v),
            "mutations" => f.mutations = pairs(v),
            "step" => f.step = maybe_text(v),
            "trace" => f.trace = count(v),
            "depth" => f.depth = count(v).map(Depth::from),
            "after" => f.after = count(v),
            "deadline" => f.deadline = count(v),
            other => panic!("unknown field: {other}"),
        }
    }
    f
}
pub(super) fn projection(v: &Value) -> Projection {
    let obj = object(v);
    let get = |k| obj.get(k).unwrap();
    let constants = get("settings");
    Projection {
        settings: settings(constants)
            .with_bound(text(object(constants).get("BOUND").unwrap()).into()),
        prefix: texts(get("prefix")),
        step: text(get("step")).into(),
        witnesses: texts(get("witnesses")),
        mutants: object(get("mutants"))
            .iter()
            .map(|(name, v)| {
                let [prop, witness, changes] = array(v) else {
                    panic!("bad mutant: {v:?}")
                };
                Mutant {
                    name: name.to_str().unwrap().into(),
                    property: text(prop).into(),
                    witness: text(witness).into(),
                    mutations: pairs(changes),
                }
            })
            .collect(),
    }
}

fn check(label: &str, expected_count: usize) {
    let mut n = 0;
    for row in ROWS
        .iter()
        .map(object)
        .filter(|row| text(row.get("label").unwrap()) == label)
    {
        n += 1;
        let args = row.get("args").unwrap();
        let result = match text(row.get("kind").unwrap()) {
            "case" => Case::try_from(fields(args)).map(|case| vec![case]),
            "projection" => projection_cases(
                row.get("family").map_or("join", text),
                "stray",
                &projection(args),
            ),
            kind => panic!("unknown call {kind}"),
        };
        let expected = text(row.get("result").unwrap());
        match (row.get("difference").map(text), expected) {
            (None, "ok") => {
                let seen = result.unwrap_or_else(|e| panic!("{args:?}: {e}"));
                let want = array(row.get("cases").unwrap());
                assert_eq!(seen.len(), want.len(), "{args:?}");
                for (case, v) in seen.iter().zip(want) {
                    assert_eq!(object(v).len(), 16);
                    let f = case.fields();
                    assert_eq!(f, &fields(v), "{args:?}");
                    let recorded = object(v);
                    let depth = count(recorded.get("depth").unwrap()).map(|n| n.to_string());
                    assert_eq!(
                        f.depth.as_ref().map(Depth::as_str),
                        depth.as_deref(),
                        "{args:?}"
                    );
                    let settings: Vec<_> = object(recorded.get("settings").unwrap())
                        .iter()
                        .map(|(k, v)| (k.to_str().unwrap().to_owned(), text(v).to_owned()))
                        .collect();
                    assert_eq!(f.settings.entries(), settings, "{args:?}");
                }
            }
            (None, message) => assert_eq!(result.unwrap_err().to_string(), message, "{args:?}"),
            (Some("BOUND conversion"), message) => {
                assert!(message.starts_with("invalid literal for int()"));
                assert_eq!(
                    result.unwrap_err().to_string(),
                    "join-stray: BOUND is not a decimal integer within the digit limit"
                );
            }
            difference => panic!("unknown difference: {difference:?}"),
        }
    }
    assert_eq!(n, expected_count, "{label}");
}

#[test]
fn a_synthetic_projection_pins_its_prefix_scheduler_depth_and_threshold() {
    check("scheduler", 1);
}
#[test]
fn a_step_beside_a_recipe_or_on_a_session_case_refuses() {
    check("step", 2);
}
#[test]
fn a_case_that_declares_an_invariant_and_a_temporal_property_refuses() {
    check("two properties", 1);
}
#[test]
fn a_tlc_case_without_one_named_property_refuses() {
    check("property", 9);
}
#[test]
fn a_case_of_every_command_that_names_true_or_false_as_its_property_refuses() {
    let commands = [
        (
            Command::Tlc,
            "a tlc case names one property, a model definition, as its invariant or temporal property, not {}",
        ),
        (
            Command::Simulate,
            "the property {} of a simulate case holds only Boolean literals, no model definition",
        ),
        (
            Command::Typecheck,
            "the property {} of a typecheck case holds only Boolean literals, no model definition",
        ),
        (
            Command::Replay,
            "the property {} of a replay case holds only Boolean literals, no model definition",
        ),
    ];
    let declared = |command, invariant: Option<&str>, temporal: Option<&str>| {
        let mut f = CaseFields::new("stray");
        f.command = command;
        f.invariant = invariant.map(Into::into);
        f.temporal = temporal.map(Into::into);
        f
    };
    for (command, sentence) in commands {
        for word in ["true", "false"] {
            let expected = format!("stray: {}", sentence.replace("{}", &format!("'{word}'")));
            for f in [
                declared(command, Some(word), None),
                declared(command, None, Some(word)),
            ] {
                let seen = Case::try_from(f).unwrap_err().to_string();
                assert_eq!(seen, expected, "{command:?} {word}");
            }
        }
        for near in ["True", "FALSE", "true_", "trueish", "safety"] {
            let f = declared(command, Some(near), None);
            assert!(Case::try_from(f).is_ok(), "{command:?} {near}");
        }
        if command == Command::Tlc {
            continue;
        }
        for list in ["true,true", "true,false", "false,true", "false,false,true"] {
            let expected = format!("stray: {}", sentence.replace("{}", &format!("'{list}'")));
            for f in [
                declared(command, Some(list), None),
                declared(command, None, Some(list)),
            ] {
                let seen = Case::try_from(f).unwrap_err().to_string();
                assert_eq!(seen, expected, "{command:?} {list}");
            }
        }
        for list in ["safety,true", "true,safety", "true,safety,false"] {
            for f in [
                declared(command, Some(list), None),
                declared(command, None, Some(list)),
            ] {
                assert!(Case::try_from(f).is_ok(), "{command:?} {list}");
            }
        }
    }

    let mut recipe = declared(Command::Simulate, Some("true"), None);
    recipe.recipe = vec!["x".into()];
    assert_eq!(
        Case::try_from(recipe).unwrap_err().to_string(),
        "stray: a recipe applies only to a family case, whose command steps under it"
    );
    let mut family = declared(Command::Simulate, Some("true"), None);
    family.family = "burst".into();
    family.recipe = vec!["x".into()];
    assert_eq!(
        Case::try_from(family).unwrap_err().to_string(),
        "stray: the property 'true' of a simulate case holds only Boolean literals, no model definition"
    );
    let both = declared(Command::Simulate, Some("false"), Some("t"));
    assert_eq!(
        Case::try_from(both).unwrap_err().to_string(),
        "stray: a case checks one property, an invariant or a temporal property"
    );
}
#[test]
fn a_recipe_on_a_session_case_refuses() {
    check("session recipe", 1);
}
#[test]
fn a_projection_declaration_out_of_its_bounds_or_with_a_repeated_identity_refuses() {
    check("scheduler", 1);
    check("declaration", 3);
}
#[test]
fn a_depth_on_a_violation_or_a_trace_length_on_a_passing_check_refuses() {
    check("length", 3);
}

#[test]
fn every_recorded_call_has_its_declared_result() {
    let groups = [
        ("scheduler", 1),
        ("session recipe", 1),
        ("step", 2),
        ("length", 3),
        ("property", 9),
        ("two properties", 1),
        ("declaration", 3),
        ("word", 12),
        ("truth and order", 14),
        ("command gate", 4),
        ("trace requirements", 1),
        ("prefixed mutants", 1),
        ("short bound", 3),
        ("overlapping refusals", 6),
        ("conversion", 1),
        ("no prefix", 1),
        ("identity ignores witness", 1),
        ("wide bound", 1),
    ];
    assert_eq!(ROWS.len(), groups.iter().map(|(_, n)| n).sum());
    for (label, count) in groups {
        check(label, count);
    }
}

#[test]
fn overriding_the_bound_keeps_its_declaration_position() {
    let mut settings = Settings::default();
    settings.insert("CAP".into(), "9".into());
    settings.insert("BOUND".into(), "3".into());
    settings.insert("A".into(), "1".into());
    let settings = settings.with_bound("4".into());
    assert_eq!(settings.bound(), "4");
    assert_eq!(
        settings.settings().entries(),
        &[
            ("CAP".into(), "9".into()),
            ("BOUND".into(), "4".into()),
            ("A".into(), "1".into())
        ]
    );
}

#[test]
fn replacing_a_mutant_name_preserves_its_position_before_validation() {
    let mutant = |name: &str, property: &str, witness: &str| Mutant {
        name: name.into(),
        property: property.into(),
        witness: witness.into(),
        mutations: vec![],
    };
    let p = Projection {
        settings: Settings::default().with_bound("1".into()),
        prefix: vec![],
        step: "step".into(),
        witnesses: vec!["w".into()],
        mutants: [
            mutant("m", "nProp", "missing"),
            mutant("n", "nProp", "w"),
            mutant("m", "mProp", "w"),
        ]
        .into_iter()
        .collect(),
    };
    let cases = projection_cases("join", "root", &p).unwrap();
    let mutants: Vec<_> = cases[2..]
        .iter()
        .map(|case| {
            let f = case.fields();
            (f.name.as_str(), f.invariant.as_deref())
        })
        .collect();
    assert_eq!(
        mutants,
        [
            ("join-root-mutant-m", Some("mProp")),
            ("join-root-mutant-n", Some("nProp"))
        ]
    );
}

#[test]
fn the_largest_action_bound_includes_the_initial_state() {
    let mut p = projection(
        object(
            ROWS.iter()
                .find(|v| text(object(v).get("label").unwrap()) == "scheduler")
                .unwrap(),
        )
        .get("args")
        .unwrap(),
    );
    let nines = "9".repeat(crate::json::MAX_INTEGER_DIGITS);
    p.settings = Settings::default().with_bound(nines.clone());
    let cases = projection_cases("join", "wide", &p).unwrap();
    assert_eq!(
        cases[0].fields().depth.as_ref().unwrap().as_str(),
        format!("1{}", "0".repeat(4300))
    );
    p.settings = Settings::default().with_bound(nines + "9");
    assert_eq!(
        projection_cases("join", "wide", &p)
            .unwrap_err()
            .to_string(),
        "join-wide: BOUND is not a decimal integer within the digit limit"
    );
}

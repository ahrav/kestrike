use std::path::{Path, PathBuf};

use super::readers::read_json;
use super::registry::{Pinned, declared_cases};
use super::roster::{case_of, roster};
use crate::genmc::refusal::Error;
use crate::json::{self, Value};
use crate::quint_check::{Command, Expected};

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const LISTED: &str = r#"{"name": "made", "command": "tlc", "settings": {"BOUND": "3", "N": "2"},
    "invariant": "Safe", "temporal": null, "extra": "val x = 1", "expected": "violation",
    "lasso": true, "family": "tenure", "recipe": ["a", "b"], "mutations": [["old", "new"]],
    "step": null, "trace": 4, "depth": null, "after": 2, "deadline": 60,
    "inputs": {"made.qnt": "text"}, "module": null}"#;

fn listed() -> Value {
    json::parse_unique(LISTED).expect("the listed case parses")
}

#[test]
fn the_checkouts_roster_passes_the_registrys_checks_of_its_cases_map() {
    let cases = roster(&top()).expect("the roster");
    let (registry, _) =
        read_json(&top(), Path::new("verification/quint/expected.json")).expect("the registry");
    let declared = declared_cases(&registry, &cases, Pinned::Checked).expect("the declaration");
    assert_eq!(declared.as_slice().len(), cases.len());
    assert_eq!(cases[0].fields().name, "typecheck");
    let Some(Value::Array(tests)) = registry.get("tests") else {
        panic!("the registry lists no tests");
    };
    assert_eq!(tests.len(), cases.len());
}

#[test]
fn a_listed_case_gives_each_field_of_its_case() {
    let case = case_of(&listed()).expect("the case");
    let fields = case.fields();
    assert_eq!(fields.name, "made");
    assert_eq!(fields.command, Command::Tlc);
    assert_eq!(fields.expected, Expected::Violation);
    assert_eq!(
        fields.settings.entries(),
        [
            ("BOUND".to_owned(), "3".to_owned()),
            ("N".to_owned(), "2".to_owned())
        ]
    );
    assert_eq!(fields.invariant.as_deref(), Some("Safe"));
    assert_eq!(fields.temporal, None);
    assert_eq!(fields.extra, "val x = 1");
    assert!(fields.lasso);
    assert_eq!(fields.family, "tenure");
    assert_eq!(fields.recipe, ["a", "b"]);
    assert_eq!(fields.mutations, [("old".to_owned(), "new".to_owned())]);
    assert_eq!(fields.step, None);
    assert_eq!(
        fields.trace.as_ref().map(ToString::to_string).as_deref(),
        Some("4")
    );
    assert_eq!(fields.depth, None);
    assert_eq!(
        fields.after.as_ref().map(ToString::to_string).as_deref(),
        Some("2")
    );
    assert_eq!(
        fields.deadline.as_ref().map(ToString::to_string).as_deref(),
        Some("60")
    );
}

#[test]
fn a_member_of_another_form_is_a_type_error_and_a_refused_case_a_value_error() {
    for (member, value) in [
        ("command", "\"verify\""),
        ("expected", "\"pass\""),
        ("settings", "{\"N\": 2}"),
        ("lasso", "1"),
        ("recipe", "[1]"),
        ("mutations", "[[\"old\"]]"),
        ("trace", "\"4\""),
        ("name", "null"),
    ] {
        let Value::Object(mut case) = listed() else {
            panic!("the listed case is an object");
        };
        case.insert(member, json::parse_unique(value).expect("the value parses"));
        let found = case_of(&Value::Object(case));
        assert!(matches!(found, Err(Error::Type(_))), "{member}: {found:?}");
    }
    let Value::Object(mut case) = listed() else {
        panic!("the listed case is an object");
    };
    case.insert("temporal", Value::String("Live".into()));
    match case_of(&Value::Object(case)) {
        Err(Error::Value(sentence)) => assert!(sentence.starts_with("made: "), "{sentence}"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(case_of(&Value::Null), Err(Error::Type(_))));
}
